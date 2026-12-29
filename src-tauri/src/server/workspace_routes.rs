use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::{
    atomic_write_string,
    json::{escape_json_str, JsonValue},
    truncate_utf8_bytes,
};
use std::path::{Component, Path, PathBuf};

impl LocalBridgeServer {
    fn handle_toolchain_update(state: &DesktopAppState, body: &str) -> String {
        let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
        let toolchain_id = parsed
            .get("toolchainId")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .trim();
        let force = parsed
            .get("force")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        if toolchain_id.is_empty() {
            return r#"{"status":"error","error":"toolchainId is required"}"#.to_string();
        }
        let toolchains = state.get_toolchains();
        let tc = toolchains.iter().find(|t| t.id == toolchain_id);
        let plan = agent_kanban_core::cli_update::build_cli_update_plan(
            toolchain_id,
            tc.and_then(|t| t.binary_path.as_deref()),
        );
        if plan.command.is_empty() {
            return format!(
                r#"{{"status":"error","error":"{}"}}"#,
                escape_json_str(&plan.reason)
            );
        }
        let active_sessions: usize = state
            .get_board()
            .cards
            .iter()
            .flat_map(|c| c.sessions.iter())
            .filter(|s| {
                let agent_id = match s.agent {
                    agent_kanban_core::models::AgentKind::ClaudeCode => "claude_code",
                    agent_kanban_core::models::AgentKind::Codex => "codex",
                    agent_kanban_core::models::AgentKind::Antigravity => "antigravity",
                    agent_kanban_core::models::AgentKind::Custom(ref name) => name.as_str(),
                };
                agent_id == toolchain_id
                    && matches!(
                        s.status,
                        agent_kanban_core::models::SessionStatus::Running
                            | agent_kanban_core::models::SessionStatus::AwaitingApproval
                    )
            })
            .count();
        if active_sessions > 0 && !force {
            return format!(
                r#"{{"status":"warning","warning":"active_sessions","activeSessionCount":{},"command":"{}","installMethod":"{}","requiresSudo":{}}}"#,
                active_sessions,
                escape_json_str(&plan.command),
                escape_json_str(plan.install_method.as_str()),
                plan.requires_sudo
            );
        }
        if plan.requires_sudo {
            return format!(
                r#"{{"status":"requires_sudo","requiresSudo":true,"command":"{}","installMethod":"{}","reason":"{}"}}"#,
                escape_json_str(&plan.command),
                escape_json_str(plan.install_method.as_str()),
                escape_json_str(&plan.reason)
            );
        }
        let cwd = state.current_repo_path();
        let pty_cwd = if Path::new(&cwd).is_dir() {
            cwd
        } else {
            "/tmp".to_string()
        };
        match state
            .pty_manager
            .create_session(&pty_cwd, 120, 32, Some(&plan.command))
        {
            Ok((pty_id, _pid)) => format!(
                r#"{{"status":"ok","ptyId":"{}","command":"{}","installMethod":"{}","reason":"{}"}}"#,
                escape_json_str(&pty_id),
                escape_json_str(&plan.command),
                escape_json_str(plan.install_method.as_str()),
                escape_json_str(&plan.reason)
            ),
            Err(err) => format!(
                r#"{{"status":"error","error":"{}"}}"#,
                escape_json_str(&err)
            ),
        }
    }

    fn path_contains_git_component(path: &Path) -> bool {
        path.components().any(|c| match c {
            Component::Normal(os) => os.to_string_lossy().eq_ignore_ascii_case(".git"),
            _ => false,
        })
    }
    #[expect(
        clippy::cognitive_complexity,
        reason = "HTTPルーター関数：段階的分割対象"
    )]
    pub(super) fn route_workspace(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("GET", "/api/toolchains") => {
                let remote = agent_kanban_core::remote_models::get_cached_remote_snapshot();
                let items: Vec<String> = state
                    .get_toolchains()
                    .iter()
                    .map(|t| Self::serialize_toolchain_status_json(t, &remote))
                    .collect();
                format!(r#"{{"toolchains":[{}]}}"#, items.join(","))
            }
            ("POST", "/api/toolchains/rescan") => {
                agent_kanban_core::remote_models::invalidate_remote_snapshot_cache();
                state.refresh_toolchains();
                Self::build_model_catalog_json(state)
            }
            ("POST", "/api/toolchains/update") => {
                Self::handle_toolchain_update(state, body)
            }
            ("GET", "/api/providers/status") => {
                let providers = state.get_provider_statuses(false);
                format!(
                    r#"{{"status":"ok","providers":{}}}"#,
                    crate::providers::providers_to_json_string(&providers)
                )
            }
            ("POST", "/api/providers/refresh") => {
                state.refresh_toolchains();
                let providers = state.get_provider_statuses(true);
                state.notify_chia_provider_statuses_updated(&providers);
                format!(
                    r#"{{"status":"ok","providers":{}}}"#,
                    crate::providers::providers_to_json_string(&providers)
                )
            }
            ("POST", "/api/providers/login-terminal") => {
                crate::provider_accounts_api::handle_login_terminal(state, body)
            }
            ("POST", "/api/providers/accounts/add") => {
                crate::provider_accounts_api::handle_add(state, body)
            }
            ("POST", "/api/providers/accounts/activate") => {
                crate::provider_accounts_api::handle_activate(state, body)
            }
            ("POST", "/api/providers/accounts/remove") => {
                crate::provider_accounts_api::handle_remove(state, body)
            }
            ("POST", "/api/providers/clear-cooldown") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let agent = parsed.get("agent").and_then(|v| v.as_str());
                let model = parsed.get("model").and_then(|v| v.as_str());
                let account_id = parsed.get("account_id").and_then(|v| v.as_str());
                let cleared = state.clear_model_cooldown_for_account(agent, model, account_id);
                let providers = state.get_provider_statuses(false);
                format!(
                    r#"{{"status":"ok","cleared":{},"providers":{}}}"#,
                    cleared,
                    crate::providers::providers_to_json_string(&providers)
                )
            }
            ("GET", "/api/models/catalog") => Self::build_model_catalog_json(state),
            ("GET", "/api/settings/global") => state.load_global_settings_json(),
            ("POST", "/api/settings/global") => match state.save_global_settings_json(body) {
                Ok(()) => r#"{"status":"ok"}"#.to_string(),
                Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
            },
            ("GET", "/api/remote/status") => state.detect_remote_status_json(true),
            ("POST", "/api/remote/config") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let enabled = parsed
                    .get("remoteAccessEnabled")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false);
                match state.set_configured_remote_access_enabled(enabled) {
                    Ok(()) => state.detect_remote_status_json(true),
                    Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
                }
            }
            ("GET", "/api/workspace/info") => Self::build_workspace_info_json(state),
            ("GET", "/api/workspace/restore") => match state.read_active_workspace_state() {
                Ok((repo, saved)) => format!(
                    r#"{{"info":{},"state":{},"hasSavedState":{}}}"#,
                    Self::build_workspace_metadata_json(state, &repo, false),
                    saved.as_deref().unwrap_or(DesktopAppState::EMPTY_WORKSPACE_STATE),
                    saved.is_some()
                ),
                Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
            },
            ("POST", "/api/workspace/switch-repo") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let pick_dialog = parsed
                    .get("pick_native_dialog")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let mut target_repo = parsed
                    .get("repo_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();

                if pick_dialog && target_repo.is_empty() {
                    if let Ok(out) = std::process::Command::new("osascript")
                        .args([
                            "-e",
                            "POSIX path of (choose folder with prompt \"対象Gitリポジトリを選択してください\")",
                        ])
                        .output()
                    {
                        if out.status.success() {
                            target_repo = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        }
                    }
                }

                if target_repo.is_empty() {
                    return Some(r#"{"status":"cancelled"}"#.to_string());
                }

                match state.switch_repository(&target_repo) {
                    Ok(_) => Self::build_workspace_info_json(state),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("GET", "/api/workspace/state") => match state.load_workspace_state_json() {
                Ok(json) => json,
                Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
            },
            ("GET", "/api/workspace/session-logs") => {
                let sid = Self::extract_query_param(raw_target, "session_id").unwrap_or_default();
                let repo_param = Self::extract_query_param(raw_target, "repo_path");
                match state.read_session_logs_json(&sid, repo_param.as_deref()) {
                    Ok(json) => json,
                    Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
                }
            }
            ("POST", "/api/workspace/state") => match state.save_workspace_state_json(body) {
                Ok(true) => r#"{"status":"ok"}"#.to_string(),
                Ok(false) => r#"{"status":"ok","workspaceSaved":false}"#.to_string(),
                Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
            },
            ("POST", "/api/workspace/execution-settings") => {
                match state.save_composer_execution_settings_json(body) {
                    Ok(()) => r#"{"status":"ok"}"#.to_string(),
                    Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
                }
            }
            ("GET", "/api/workspace/files") | ("POST", "/api/workspace/files") => {
                let parsed = if method == "POST" {
                    JsonValue::parse(body).unwrap_or(JsonValue::Null)
                } else {
                    JsonValue::Null
                };
                let req_wt = Self::extract_query_param(raw_target, "worktree_path")
                    .or_else(|| Self::extract_query_param(raw_target, "path"))
                    .or_else(|| {
                        parsed
                            .get("worktree_path")
                            .or_else(|| parsed.get("path"))
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_default();
                let target_dir = if !req_wt.trim().is_empty() {
                    match Self::resolve_confined_base_dir(state, &req_wt) {
                        Ok(p) => p,
                        Err(e) => {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        }
                    }
                } else {
                    state.current_repo_path()
                };
                let mgr = state.current_worktree_mgr();
                let files = mgr.list_tracked_files(&target_dir, 5000);
                let files_json: Vec<String> = files
                    .iter()
                    .map(|f| format!("\"{}\"", escape_json_str(f)))
                    .collect();
                format!(
                    r#"{{"status":"ok","worktree_path":"{}","files":[{}]}}"#,
                    escape_json_str(&target_dir),
                    files_json.join(",")
                )
            }
            ("GET", "/api/hot-reload/status") => {
                let running_count = state.running_session_count();
                let restart_blocked = running_count > 0 || state.orchestrator.has_active_run_in(None) || state.goals.has_active_run_in(None);
                let pid = std::process::id();
                format!(
                    r#"{{"status":"ok","serverPid":{},"runningSessionCount":{},"restartBlocked":{},"workspace":"{}"}}"#,
                    pid, running_count, restart_blocked, escape_json_str(&state.current_repo_path())
                )
            }
            ("POST", "/api/hot-reload/rebuild") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let target = parsed
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("frontend");
                let active_repo = state.current_repo_path();
                let repo_p = std::path::Path::new(&active_repo);
                let mut rebuilt_frontend = false;
                let mut rebuilt_rust = false;

                if (target == "frontend" || target == "all")
                    && repo_p.join("src/main.tsx").exists()
                {
                    let _ = std::fs::create_dir_all(repo_p.join("dist"));
                    let local_esbuild = repo_p.join("node_modules/.bin/esbuild");
                    let esbuild_bin = if local_esbuild.exists() {
                        local_esbuild.to_string_lossy().to_string()
                    } else if let Some(home) = agent_kanban_core::env_config::home_dir() {
                        let cached_esbuild = format!(
                            "{}/.bun/install/cache/@esbuild/darwin-arm64@0.25.12@@@1/bin/esbuild",
                            home
                        );
                        if std::path::Path::new(&cached_esbuild).exists() {
                            cached_esbuild
                        } else {
                            "esbuild".to_string()
                        }
                    } else {
                        "esbuild".to_string()
                    };
                    if let Ok(st) = std::process::Command::new(&esbuild_bin)
                        .current_dir(repo_p)
                        .args([
                            "src/main.tsx",
                            "--bundle",
                            "--outfile=dist/bundle.js",
                            "--jsx=automatic",
                        ])
                        .status()
                    {
                        if st.success() {
                            rebuilt_frontend = true;
                        }
                    }
                }

                if (target == "rust" || target == "all")
                    && repo_p.join("Cargo.toml").exists()
                {
                    if let Ok(st) = std::process::Command::new("cargo")
                        .current_dir(repo_p)
                        .args(["build", "-p", "agent-kanban-desktop"])
                        .status()
                    {
                        rebuilt_rust = st.success();
                    }
                }

                format!(
                    r#"{{"status":"ok","rebuiltFrontend":{},"rebuiltRust":{},"serverPid":{},"runningSessionCount":{}}}"#,
                    rebuilt_frontend,
                    rebuilt_rust,
                    std::process::id(),
                    state.running_session_count()
                )
            }
            ("POST", "/api/workspace/file-read") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let rel_path = parsed
                    .get("file_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("README.md");
                let worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();

                let base_dir = match Self::resolve_confined_base_dir(state, worktree_path) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","filePath":"{}","error":"{}"}}"#,
                            escape_json_str(rel_path),
                            escape_json_str(&e)
                        ));
                    }
                };
                let full_path = match Self::resolve_confined_path(&base_dir, rel_path, false) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","filePath":"{}","error":"{}"}}"#,
                            escape_json_str(rel_path),
                            escape_json_str(&e)
                        ));
                    }
                };

                match std::fs::read_to_string(&full_path) {
                    Ok(raw_content) => {
                        let byte_size = raw_content.len();
                        let line_count = raw_content.lines().count();
                        let truncated = byte_size > 64000;
                        let preview = if truncated {
                            truncate_utf8_bytes(&raw_content, 64000).to_string()
                        } else {
                            raw_content
                        };
                        format!(
                            r#"{{"status":"ok","filePath":"{}","absPath":"{}","lineCount":{},"byteSize":{},"truncated":{},"content":"{}"}}"#,
                            escape_json_str(rel_path),
                            escape_json_str(&full_path.to_string_lossy()),
                            line_count,
                            byte_size,
                            truncated,
                            escape_json_str(&preview)
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","filePath":"{}","error":"{}"}}"#,
                        escape_json_str(rel_path),
                        escape_json_str(&e.to_string())
                    ),
                }
            }
            ("POST", "/api/workspace/file-write") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let rel_path = parsed
                    .get("file_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let content = parsed
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();

                let base_dir = match Self::resolve_confined_base_dir(state, worktree_path) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                let full_path = match Self::resolve_confined_path(&base_dir, rel_path, true) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                if Self::path_contains_git_component(Path::new(rel_path))
                    || Self::path_contains_git_component(&full_path)
                {
                    return Some(
                        r#"{"status":"error","error":"refusing to write .git internals"}"#
                            .to_string(),
                    );
                }

                match atomic_write_string(&full_path, content) {
                    Ok(()) => format!(
                        r#"{{"status":"ok","saved":true,"filePath":"{}","byteSize":{},"bytes_written":{}}}"#,
                        escape_json_str(rel_path),
                        content.len(),
                        content.len()
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e.to_string())
                    ),
                }
            }
            ("POST", "/api/workspace/search") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let query = parsed
                    .get("query")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .unwrap_or_default();
                let worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let case_sensitive = parsed
                    .get("case_sensitive")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let max_results = parsed
                    .get("max_results")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(80)
                    .clamp(1, 200) as usize;
                if query.is_empty() || query.len() > 256 || query.contains('\0') {
                    return Some(r#"{"status":"error","error":"query must be 1..256 chars"}"#.to_string());
                }
                let base_dir = match Self::resolve_confined_base_dir(state, worktree_path) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                let mut matches: Vec<(String, usize, String)> = Vec::new();
                let mut rg_cmd = std::process::Command::new("rg");
                rg_cmd.current_dir(&base_dir).args([
                    "-n",
                    "--no-heading",
                    "--color",
                    "never",
                    "--max-count",
                    "5",
                    "--max-filesize",
                    "256K",
                    "--glob",
                    "!.git",
                    "--glob",
                    "!node_modules",
                    "--glob",
                    "!target",
                    "--glob",
                    "!.worktrees",
                    "--glob",
                    "!.chiasma",
                ]);
                if !case_sensitive {
                    rg_cmd.arg("-i");
                }
                rg_cmd.arg("--").arg(query).arg(".");
                match agent_kanban_core::run_command_bounded(
                    rg_cmd,
                    std::time::Duration::from_secs(5),
                    512 * 1024,
                ) {
                    Ok(out) => {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        for line in stdout.lines() {
                            if matches.len() >= max_results {
                                break;
                            }
                            let mut parts = line.splitn(3, ':');
                            let Some(raw_file) = parts.next() else { continue };
                            let Some(raw_ln) = parts.next() else { continue };
                            let text = parts.next().unwrap_or("");
                            let Ok(ln_num) = raw_ln.parse::<usize>() else { continue };
                            let clean_file = raw_file.strip_prefix("./").unwrap_or(raw_file);
                            matches.push((
                                clean_file.to_string(),
                                ln_num,
                                truncate_utf8_bytes(text.trim(), 220).to_string(),
                            ));
                        }
                    }
                    Err(_) => {
                        Self::search_files_fallback(
                            Path::new(&base_dir),
                            Path::new(&base_dir),
                            query,
                            case_sensitive,
                            max_results,
                            &mut matches,
                        );
                    }
                }
                let matches_json: Vec<String> = matches
                    .iter()
                    .map(|(f, ln, txt)| {
                        format!(
                            r#"{{"file":"{}","line":{},"text":"{}"}}"#,
                            escape_json_str(f),
                            ln,
                            escape_json_str(txt)
                        )
                    })
                    .collect();
                format!(
                    r#"{{"status":"ok","query":"{}","matches":[{}]}}"#,
                    escape_json_str(query),
                    matches_json.join(",")
                )
            }
            ("POST", "/api/workspace/file-delete") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let rel_path = parsed
                    .get("file_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if Self::path_contains_git_component(Path::new(rel_path)) {
                    return Some(r#"{"status":"error","error":"refusing to delete .git internals"}"#
                        .to_string());
                }
                let base_dir = match Self::resolve_confined_base_dir(state, worktree_path) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                let full_path = match Self::resolve_confined_path(&base_dir, rel_path, false) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                if Self::path_contains_git_component(&full_path) {
                    return Some(r#"{"status":"error","error":"refusing to delete .git internals"}"#
                        .to_string());
                }
                if full_path.is_dir() {
                    return Some(r#"{"status":"error","error":"refusing to delete directory"}"#
                        .to_string());
                }
                match std::fs::remove_file(&full_path) {
                    Ok(()) => format!(
                        r#"{{"status":"ok","deleted":true,"filePath":"{}"}}"#,
                        escape_json_str(rel_path)
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e.to_string())
                    ),
                }
            }
            ("POST", "/api/attachments/save") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let data_url = parsed
                    .get("data_url")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .unwrap_or_default();
                let raw_filename = parsed
                    .get("filename")
                    .and_then(|v| v.as_str())
                    .unwrap_or("screenshot");
                let worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();

                let Some((meta_hdr, b64_payload)) = data_url.split_once(";base64,") else {
                    return Some(r#"{"status":"error","error":"expected data:image/*;base64,... URL"}"#
                        .to_string());
                };
                let ext = match meta_hdr.to_ascii_lowercase().as_str() {
                    "data:image/png" => "png",
                    "data:image/jpeg" | "data:image/jpg" => "jpg",
                    "data:image/webp" => "webp",
                    "data:image/gif" => "gif",
                    _ => {
                        return Some(r#"{"status":"error","error":"unsupported image mime type"}"#
                            .to_string());
                    }
                };
                let decoded = match Self::decode_base64(b64_payload, 8 * 1024 * 1024) {
                    Ok(bytes) if !bytes.is_empty() => bytes,
                    Ok(_) => {
                        return Some(r#"{"status":"error","error":"empty image payload"}"#.to_string());
                    }
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };

                let base_dir = match Self::resolve_confined_base_dir(state, worktree_path) {
                    Ok(p) => p,
                    Err(_) => state.current_repo_path(),
                };
                let attach_dir = Path::new(&base_dir).join(".chiasma").join("attachments");
                if let Err(e) = std::fs::create_dir_all(&attach_dir) {
                    return Some(format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e.to_string())
                    ));
                }

                // Exclude `.chiasma/attachments/` in git's private info/exclude when in a git repo
                if let Ok(out) = std::process::Command::new("git")
                    .args(["-C", &base_dir, "rev-parse", "--git-common-dir"])
                    .output()
                {
                    if out.status.success() {
                        let raw_gd = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if !raw_gd.is_empty() {
                            let gd_path = if Path::new(&raw_gd).is_absolute() {
                                PathBuf::from(raw_gd)
                            } else {
                                Path::new(&base_dir).join(raw_gd)
                            };
                            let exclude_file = gd_path.join("info").join("exclude");
                            if let Some(parent) = exclude_file.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let existing = std::fs::read_to_string(&exclude_file).unwrap_or_default();
                            if !existing.lines().any(|l| l.trim() == ".chiasma/attachments/") {
                                let prefix = if existing.is_empty() || existing.ends_with('\n') {
                                    ""
                                } else {
                                    "\n"
                                };
                                let updated = format!(
                                    "{}{}.chiasma/\n.chiasma/attachments/\n",
                                    existing, prefix
                                );
                                let _ = std::fs::write(&exclude_file, updated);
                            }
                        }
                    }
                }

                let sanitized_stem: String = raw_filename
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                            c
                        } else {
                            '-'
                        }
                    })
                    .take(48)
                    .collect();
                let stem = sanitized_stem.trim_matches(|c| c == '.' || c == '-');
                let base_name = if stem.is_empty() { "image" } else { stem };
                let final_name = if base_name.to_ascii_lowercase().ends_with(&format!(".{}", ext))
                {
                    base_name.to_string()
                } else {
                    format!("{}.{}", base_name, ext)
                };
                let ts_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let disk_name = format!("{}-{}", ts_ms, final_name);
                let full_attach_path = attach_dir.join(&disk_name);
                let rel_path = format!(".chiasma/attachments/{}", disk_name);

                match std::fs::write(&full_attach_path, &decoded) {
                    Ok(()) => format!(
                        r#"{{"status":"ok","path":"{}","relPath":"{}","byteSize":{}}}"#,
                        escape_json_str(&full_attach_path.to_string_lossy()),
                        escape_json_str(&rel_path),
                        decoded.len()
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e.to_string())
                    ),
                }
            }
            ("POST", "/api/system/notify") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let title = parsed
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Chiasma");
                let message = parsed
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let subtitle = parsed
                    .get("subtitle")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !message.is_empty() {
                    let safe_msg = message.replace('\\', "\\\\").replace('"', "\\\"");
                    let safe_title = title.replace('\\', "\\\\").replace('"', "\\\"");
                    let safe_sub = subtitle.replace('\\', "\\\\").replace('"', "\\\"");
                    let script = if safe_sub.is_empty() {
                        format!(
                            r#"display notification "{}" with title "{}""#,
                            safe_msg, safe_title
                        )
                    } else {
                        format!(
                            r#"display notification "{}" with title "{}" subtitle "{}""#,
                            safe_msg, safe_title, safe_sub
                        )
                    };
                    let _ = std::process::Command::new("osascript")
                        .args(["-e", &script])
                        .output();
                }
                r#"{"status":"ok"}"#.to_string()
            }
            ("GET", "/api/models") => {
                // Dynamically probe installed Codex CLI (/opt/homebrew/bin/codex or ~/.codex/models_cache.json)
                // and Claude Desktop/Code (/Applications/Claude.app/Contents/Resources/app.asar)
                let codex_bin_exists = std::path::Path::new("/opt/homebrew/bin/codex").exists();
                let claude_app_exists =
                    std::path::Path::new("/Applications/Claude.app/Contents/Resources/app.asar").exists();
                let antigravity_exists = std::path::Path::new(
                    "/Applications/Antigravity IDE.app/Contents/Resources/app/extensions/antigravity/bin/language_server_macos_arm",
                )
                .exists()
                    || std::path::Path::new("/Applications/Antigravity.app").exists();

                format!(
                    r#"{{"status":"ok","source":"local_cli_probe","probes":{{"codex_cli":{},"claude_app":{},"antigravity_app":{}}},"models":["claude-opus-5-5","claude-sonnet-5-5","claude-fable-5-1","claude-haiku-5-5","gpt-6.3-astra","gpt-6.2-astra","gpt-6.2-sol","gpt-6-astra","gpt-6.1-sol","gpt-6.1-terra","gpt-6-sol","gpt-6-luna","gemini-3.1-pro","gemini-3.6-flash","gemini-3.5-flash","gemini-3.1-flash-lite"]}}"#,
                    codex_bin_exists, claude_app_exists, antigravity_exists
                )
            }
            _ => return None,
        })
    }
}
