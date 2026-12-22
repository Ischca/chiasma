use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::{
    json::escape_json_str,
    lock_or_recover,
    models::{AgentKind, StructuredSessionEvent},
    truncate_utf8_bytes,
};
use std::path::Path;

impl LocalBridgeServer {
    pub(super) fn search_files_fallback(
        root: &Path,
        dir: &Path,
        query: &str,
        case_sensitive: bool,
        max_results: usize,
        out: &mut Vec<(String, usize, String)>,
    ) {
        if out.len() >= max_results {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let q_lower = if case_sensitive {
            String::new()
        } else {
            query.to_lowercase()
        };
        for entry in entries.flatten() {
            if out.len() >= max_results {
                break;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ".git" || name == "node_modules" || name == "target" || name == ".worktrees" {
                continue;
            }
            if path.is_dir() {
                Self::search_files_fallback(root, &path, query, case_sensitive, max_results, out);
            } else if path.is_file() {
                let Ok(meta) = entry.metadata() else { continue };
                if meta.len() > 256 * 1024 {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else { continue };
                if bytes[..bytes.len().min(4096)].contains(&0) {
                    continue;
                }
                let content = String::from_utf8_lossy(&bytes);
                let rel = path
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| path.to_string_lossy().to_string());
                let mut file_hits = 0usize;
                for (idx, line) in content.lines().enumerate() {
                    let matched = if case_sensitive {
                        line.contains(query)
                    } else {
                        line.to_lowercase().contains(&q_lower)
                    };
                    if matched {
                        out.push((
                            rel.clone(),
                            idx + 1,
                            truncate_utf8_bytes(line.trim(), 220).to_string(),
                        ));
                        file_hits += 1;
                        if file_hits >= 5 || out.len() >= max_results {
                            break;
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn serialize_event(ev: &StructuredSessionEvent) -> String {
        match ev {
            StructuredSessionEvent::SystemInit {
                session_id,
                model,
                cwd,
            } => format!(
                r#"{{"kind":"system_init","session_id":"{}","model":"{}","cwd":"{}"}}"#,
                escape_json_str(session_id),
                escape_json_str(model),
                escape_json_str(cwd)
            ),
            StructuredSessionEvent::Thinking { text } => format!(
                r#"{{"kind":"thinking","text":"{}"}}"#,
                escape_json_str(text)
            ),
            StructuredSessionEvent::AgentMessage { text } => format!(
                r#"{{"kind":"agent_message","text":"{}","content":"{}"}}"#,
                escape_json_str(text),
                escape_json_str(text)
            ),
            StructuredSessionEvent::AgentDelta { text } => format!(
                r#"{{"kind":"agent_delta","text":"{}","content":"{}"}}"#,
                escape_json_str(text),
                escape_json_str(text)
            ),
            StructuredSessionEvent::ToolCall {
                id,
                tool_name,
                input_summary,
            } => format!(
                r#"{{"kind":"tool_call","id":"{}","tool_name":"{}","input_summary":"{}"}}"#,
                escape_json_str(id),
                escape_json_str(tool_name),
                escape_json_str(input_summary)
            ),
            StructuredSessionEvent::ToolResult {
                tool_use_id,
                output,
                is_error,
            } => format!(
                r#"{{"kind":"tool_result","tool_use_id":"{}","output":"{}","is_error":{}}}"#,
                escape_json_str(tool_use_id),
                escape_json_str(output),
                is_error
            ),
            StructuredSessionEvent::SubagentUpdate { id, call_id, status, prompt, result, log } => format!(
                r#"{{"kind":"subagent_update","id":"{}","call_id":"{}","status":"{}","prompt":"{}","result":"{}","log":{}}}"#,
                escape_json_str(id),
                escape_json_str(call_id),
                escape_json_str(status),
                escape_json_str(prompt),
                escape_json_str(result),
                log.as_deref().map_or_else(|| "null".to_string(), Self::serialize_event),
            ),
            StructuredSessionEvent::FileDiff {
                file_path,
                additions,
                deletions,
                unified_diff,
            } => format!(
                r#"{{"kind":"file_diff","file_path":"{}","additions":{},"deletions":{},"unified_diff":"{}"}}"#,
                escape_json_str(file_path),
                additions,
                deletions,
                escape_json_str(unified_diff)
            ),
            StructuredSessionEvent::ApprovalRequest {
                request_id,
                command_or_tool,
                reason,
                resolved,
            } => format!(
                r#"{{"kind":"approval_request","request_id":"{}","command_or_tool":"{}","reason":"{}","resolved":{}}}"#,
                escape_json_str(request_id),
                escape_json_str(command_or_tool),
                escape_json_str(reason),
                resolved
            ),
            StructuredSessionEvent::HandoffSummary {
                from_agent,
                to_agent,
                summary,
                diff_stat,
            } => format!(
                r#"{{"kind":"handoff_summary","from_agent":"{}","to_agent":"{}","summary":"{}","diff_stat":"{}"}}"#,
                escape_json_str(from_agent.display_name()),
                escape_json_str(to_agent.display_name()),
                escape_json_str(summary),
                escape_json_str(diff_stat)
            ),
            StructuredSessionEvent::StderrLine { text } => format!(
                r#"{{"kind":"stderr_line","text":"{}"}}"#,
                escape_json_str(text)
            ),
            StructuredSessionEvent::TurnCompleted {
                duration_ms,
                cost_usd_micros,
            } => format!(
                r#"{{"kind":"turn_completed","duration_ms":{},"cost_usd_micros":{}}}"#,
                duration_ms,
                cost_usd_micros.unwrap_or(0)
            ),
            StructuredSessionEvent::TurnFailed { error } => format!(
                r#"{{"kind":"turn_failed","error":"{}"}}"#,
                escape_json_str(error)
            ),
        }
    }

    pub(super) fn serialize_ppc_result_json(
        ppc: &agent_kanban_core::harness2::ProposeProbeComposeResult,
    ) -> String {
        let cands_json: Vec<String> = ppc
            .candidates
            .iter()
            .map(|c| {
                format!(
                    r#"{{"id":"{}","candidateId":"{}","label":"{}","agent":"{}","mutatedComponent":"{}","proposedMutation":"{}","worktreeBranch":"{}","worktreePath":"{}","additions":{},"deletions":{},"verificationPassed":{},"behavioralContrastNote":"{}","score":{}}}"#,
                    escape_json_str(&c.candidate_id),
                    escape_json_str(&c.candidate_id),
                    escape_json_str(&c.label),
                    escape_json_str(c.agent.display_name()),
                    escape_json_str(c.mutated_component.as_slug()),
                    escape_json_str(&c.proposed_mutation),
                    escape_json_str(&c.worktree_branch),
                    escape_json_str(&c.worktree_path),
                    c.additions,
                    c.deletions,
                    c.verification_passed,
                    escape_json_str(&c.behavioral_contrast_note),
                    c.score
                )
            })
            .collect();
        let conclusions_json: Vec<String> = ppc
            .synthesized_digest
            .conclusion_lines
            .iter()
            .map(|l| format!("\"{}\"", escape_json_str(l)))
            .collect();
        format!(
            r#"{{"status":"ok","runId":"{}","taskTitle":"{}","winningCandidateId":"{}","composedSummary":"{}","candidates":[{}],"conclusionLines":[{}],"lesson":{{"id":"{}","targetComponent":"{}","triggerSource":"{}","summary":"{}","appliedPatch":"{}","createdAt":"{}"}}}}"#,
            escape_json_str(&ppc.run_id),
            escape_json_str(&ppc.task_title),
            escape_json_str(&ppc.winning_candidate_id),
            escape_json_str(&ppc.composed_summary),
            cands_json.join(","),
            conclusions_json.join(","),
            escape_json_str(&ppc.composed_lesson.id),
            escape_json_str(ppc.composed_lesson.target_component.as_slug()),
            escape_json_str(&ppc.composed_lesson.trigger_source),
            escape_json_str(&ppc.composed_lesson.summary),
            escape_json_str(&ppc.composed_lesson.applied_patch),
            escape_json_str(&ppc.composed_lesson.created_at),
        )
    }

    pub(super) fn build_model_catalog_json(state: &DesktopAppState) -> String {
        let (entries, ignored) = state.get_environment_model_catalog();
        let items: Vec<String> = entries
            .iter()
            .map(|e| {
                let efforts: Vec<String> = e
                    .supported_efforts
                    .iter()
                    .map(|eff| format!("\"{}\"", escape_json_str(eff)))
                    .collect();
                let aliases: Vec<String> = e
                    .aliases
                    .iter()
                    .map(|al| format!("\"{}\"", escape_json_str(al)))
                    .collect();
                format!(
                    r#"{{"id":"{}","label":"{}","shortLabel":"{}","agent":"{}","providerBadge":"{}","resolvedCliModel":"{}","aliases":[{}],"efforts":[{}],"defaultEffort":"{}","supportedInEnv":{},"detectionSource":"{}","source":"{}","requiresCliUpdate":{}}}"#,
                    escape_json_str(&e.id),
                    escape_json_str(&e.label),
                    escape_json_str(&e.short_label),
                    escape_json_str(&e.agent),
                    escape_json_str(&e.tier),
                    escape_json_str(&e.resolved_cli_model),
                    aliases.join(","),
                    efforts.join(","),
                    escape_json_str(&e.default_effort),
                    e.supported_in_env,
                    escape_json_str(&e.detected_source),
                    escape_json_str(&e.source),
                    e.requires_cli_update
                )
            })
            .collect();
        let ignored_json: Vec<String> = ignored
            .iter()
            .map(|m| format!("\"{}\"", escape_json_str(m)))
            .collect();
        let remote = agent_kanban_core::remote_models::get_cached_remote_snapshot();
        let tc_json: Vec<String> = state
            .get_toolchains()
            .iter()
            .map(|tc| Self::serialize_toolchain_status_json(tc, &remote))
            .collect();
        format!(
            r#"{{"status":"ok","models":[{}],"ignoredUnknownModels":[{}],"toolchains":[{}]}}"#,
            items.join(","),
            ignored_json.join(","),
            tc_json.join(",")
        )
    }

    pub(super) fn serialize_toolchain_status_json(
        tc: &agent_kanban_core::runner::ToolchainStatus,
        remote: &agent_kanban_core::remote_models::RemoteModelSnapshot,
    ) -> String {
        let plan = agent_kanban_core::cli_update::build_cli_update_plan(
            &tc.id,
            tc.binary_path.as_deref(),
        );
        let latest_version: Option<&str> = match tc.id.as_str() {
            "claude_code" => remote.latest_claude_cli_version.as_deref(),
            "codex" => remote.latest_codex_cli_version.as_deref(),
            _ => None,
        };
        let update_available = agent_kanban_core::cli_update::is_cli_version_outdated(
            tc.version.as_deref(),
            latest_version,
        );
        let latest_json = latest_version
            .map(|v| format!("\"{}\"", escape_json_str(v)))
            .unwrap_or_else(|| "null".to_string());
        format!(
            r#"{{"id":"{}","display_name":"{}","available":{},"binaryPath":"{}","binary_path":"{}","version":"{}","latestVersion":{},"updateAvailable":{},"installMethod":"{}","updateCommand":"{}","requiresSudo":{}}}"#,
            escape_json_str(&tc.id),
            escape_json_str(&tc.display_name),
            tc.available,
            escape_json_str(tc.binary_path.as_deref().unwrap_or("")),
            escape_json_str(tc.binary_path.as_deref().unwrap_or("")),
            escape_json_str(tc.version.as_deref().unwrap_or("")),
            latest_json,
            update_available,
            escape_json_str(plan.install_method.as_str()),
            escape_json_str(&plan.command),
            plan.requires_sudo
        )
    }

    pub(super) fn build_workspace_info_json(state: &DesktopAppState) -> String {
        let active_repo = state.current_repo_path();
        Self::build_workspace_metadata_json(state, &active_repo, true)
    }

    pub(super) fn build_workspace_metadata_json(
        state: &DesktopAppState,
        active_repo: &str,
        include_details: bool,
    ) -> String {
        let mgr =
            agent_kanban_core::worktree::WorktreeManager::new(active_repo, format!("{active_repo}/.worktrees"));
        let (user_name, repo_name, current_branch) = mgr.detect_git_metadata();
        let pkg_mgr = mgr.detect_package_manager(Path::new(active_repo));
        let worktrees = if include_details {
            mgr.list_worktrees()
        } else {
            Vec::new()
        };
        let wt_items: Vec<String> = worktrees
            .iter()
            .map(|wt| {
                let files_json: Vec<String> = wt
                    .modified_files
                    .iter()
                    .map(|f| format!("\"{}\"", escape_json_str(f)))
                    .collect();
                let stats_json: Vec<String> = wt
                    .file_stats
                    .iter()
                    .map(|fs| {
                        format!(
                            r#"{{"path":"{}","additions":{},"deletions":{},"status":"{}","uncommitted":{},"staged":{}}}"#,
                            escape_json_str(&fs.path),
                            fs.additions,
                            fs.deletions,
                            escape_json_str(&fs.status),
                            fs.uncommitted,
                            fs.staged
                        )
                    })
                    .collect();
                let has_conflicts = mgr.has_unmerged_conflicts(&wt.path);
                format!(
                    r#"{{"branch":"{}","path":"{}","additions":{},"deletions":{},"modified_files":[{}],"file_stats":[{}],"is_clean":{},"has_conflicts":{}}}"#,
                    escape_json_str(&wt.branch),
                    escape_json_str(&wt.path),
                    wt.additions,
                    wt.deletions,
                    files_json.join(","),
                    stats_json.join(","),
                    wt.is_clean,
                    has_conflicts
                )
            })
            .collect();
        let repos = if include_details {
            mgr.discover_local_repositories()
        } else {
            Vec::new()
        };
        let repo_items: Vec<String> = repos
            .iter()
            .map(|(name, path, br)| {
                format!(
                    r#"{{"name":"{}","path":"{}","currentBranch":"{}"}}"#,
                    escape_json_str(name),
                    escape_json_str(path),
                    escape_json_str(br)
                )
            })
            .collect();
        let (model_entries, ignored_models) = state.get_environment_model_catalog();
        let model_items: Vec<String> = model_entries
            .iter()
            .map(|e| {
                let efforts: Vec<String> = e
                    .supported_efforts
                    .iter()
                    .map(|eff| format!("\"{}\"", escape_json_str(eff)))
                    .collect();
                format!(
                    r#"{{"id":"{}","label":"{}","shortLabel":"{}","agent":"{}","providerBadge":"{}","resolvedCliModel":"{}","efforts":[{}],"defaultEffort":"{}","supportedInEnv":{},"detectionSource":"{}","source":"{}","requiresCliUpdate":{}}}"#,
                    escape_json_str(&e.id),
                    escape_json_str(&e.label),
                    escape_json_str(&e.short_label),
                    escape_json_str(&e.agent),
                    escape_json_str(&e.tier),
                    escape_json_str(&e.resolved_cli_model),
                    efforts.join(","),
                    escape_json_str(&e.default_effort),
                    e.supported_in_env,
                    escape_json_str(&e.detected_source),
                    escape_json_str(&e.source),
                    e.requires_cli_update
                )
            })
            .collect();
        let ignored_json: Vec<String> = ignored_models
            .iter()
            .map(|m| format!("\"{}\"", escape_json_str(m)))
            .collect();
        let tc_json: Vec<String> = state
            .get_toolchains()
            .iter()
            .map(|tc| {
                format!(
                    r#"{{"id":"{}","available":{},"binaryPath":"{}","version":"{}"}}"#,
                    escape_json_str(&tc.id),
                    tc.available,
                    escape_json_str(tc.binary_path.as_deref().unwrap_or("")),
                    escape_json_str(tc.version.as_deref().unwrap_or(""))
                )
            })
            .collect();
        let (active_project_id, active_space_id, project_name, primary_repo_json, linked_repos_json) = {
            let reg = lock_or_recover(&state.project_registry);
            let active = reg.active_project();
            let pid = reg.active_project_id.clone();
            let sid = reg.active_space_id.clone();
            let pname = active
                .map(|p| p.name.clone())
                .unwrap_or_else(|| repo_name.clone());
            let primary = active
                .and_then(|p| p.primary_repo_path.as_ref())
                .map(|p| format!("\"{}\"", escape_json_str(p)))
                .unwrap_or_else(|| "null".to_string());
            let linked = active
                .map(|p| {
                    p.linked_repo_paths
                        .iter()
                        .map(|r| format!("\"{}\"", escape_json_str(r)))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            (pid, sid, pname, primary, linked)
        };
        format!(
            r#"{{"userName":"{}","repoName":"{}","currentBranch":"{}","baseBranch":"{}","repoPath":"{}","packageManager":"{}","activeProjectId":"{}","activeSpaceId":"{}","projectName":"{}","primaryRepoPath":{},"linkedRepoPaths":[{}],"worktrees":[{}],"repositories":[{}],"modelCatalog":[{}],"ignoredUnknownModels":[{}],"toolchains":[{}]}}"#,
            escape_json_str(&user_name),
            escape_json_str(&repo_name),
            escape_json_str(&current_branch),
            escape_json_str(&current_branch),
            escape_json_str(active_repo),
            escape_json_str(pkg_mgr),
            escape_json_str(&active_project_id),
            escape_json_str(&active_space_id),
            escape_json_str(&project_name),
            primary_repo_json,
            linked_repos_json,
            wt_items.join(","),
            repo_items.join(","),
            model_items.join(","),
            ignored_json.join(","),
            tc_json.join(",")
        )
    }

    pub(super) fn build_harness_state_json(state: &DesktopAppState) -> String {
        let profile = lock_or_recover(&state.harness_profile);
        let capsules = lock_or_recover(&state.compressed_capsules);

        let comps_json: Vec<String> = profile
            .components
            .iter()
            .map(|c| {
                format!(
                    r#"{{"kind":"{}","displayName":"{}","content":"{}","version":{},"updatedBy":"{}"}}"#,
                    escape_json_str(c.kind.as_slug()),
                    escape_json_str(c.kind.display_name()),
                    escape_json_str(&c.content),
                    c.version,
                    escape_json_str(&c.updated_by)
                )
            })
            .collect();

        let lessons_json: Vec<String> = profile
            .lessons
            .iter()
            .map(|l| {
                format!(
                    r#"{{"id":"{}","targetComponent":"{}","triggerSource":"{}","summary":"{}","appliedPatch":"{}","createdAt":"{}"}}"#,
                    escape_json_str(&l.id),
                    escape_json_str(l.target_component.as_slug()),
                    escape_json_str(&l.trigger_source),
                    escape_json_str(&l.summary),
                    escape_json_str(&l.applied_patch),
                    escape_json_str(&l.created_at)
                )
            })
            .collect();

        let caps_json: Vec<String> = capsules
            .iter()
            .map(|c| {
                let agent_slug = match c.agent {
                    AgentKind::ClaudeCode => "claude_code",
                    AgentKind::Codex => "codex",
                    AgentKind::Antigravity | AgentKind::Custom(_) => "antigravity",
                };
                let conc: Vec<String> = c
                    .conclusion_lines
                    .iter()
                    .map(|line| format!("\"{}\"", escape_json_str(line)))
                    .collect();
                format!(
                    r#"{{"sessionId":"{}","title":"{}","epicId":{},"epicName":{},"agent":"{}","worktreeBranch":"{}","worktreePath":"{}","compressionReason":"{}","conclusionLines":[{}],"compressedAt":"{}"}}"#,
                    escape_json_str(&c.session_id),
                    escape_json_str(&c.title),
                    c.epic_id
                        .as_ref()
                        .map(|s| format!("\"{}\"", escape_json_str(s)))
                        .unwrap_or_else(|| "null".to_string()),
                    c.epic_name
                        .as_ref()
                        .map(|s| format!("\"{}\"", escape_json_str(s)))
                        .unwrap_or_else(|| "null".to_string()),
                    agent_slug,
                    escape_json_str(&c.worktree_branch),
                    escape_json_str(&c.worktree_path),
                    escape_json_str(&c.compression_reason),
                    conc.join(","),
                    escape_json_str(&c.compressed_at),
                )
            })
            .collect();

        let repo_path = state.current_repo_path();
        let native_rules_json: Vec<String> =
            agent_kanban_core::harness2::HarnessProfile::discover_repo_instruction_files(
                Path::new(&repo_path),
            )
            .into_iter()
            .map(|p| format!("\"{}\"", escape_json_str(&p)))
            .collect();

        format!(
            r#"{{"status":"ok","repoName":"{}","components":[{}],"lessons":[{}],"compressedCapsules":[{}],"nativeRuleFiles":[{}]}}"#,
            escape_json_str(&profile.repo_name),
            comps_json.join(","),
            lessons_json.join(","),
            caps_json.join(","),
            native_rules_json.join(",")
        )
    }

    pub(super) fn build_tool_registry_json(state: &DesktopAppState) -> String {
        let cua_bin = state.cua_binary_path();
        let reg = lock_or_recover(&state.tool_registry);
        let manifest = reg.build_prompt_manifest(&cua_bin);
        let (mcp_json, codex_toml) = reg.build_mcp_configs(&cua_bin);
        let entries_json: Vec<String> = reg
            .entries
            .iter()
            .map(|e| {
                let tools_arr: Vec<String> = e
                    .tools
                    .iter()
                    .map(|t| format!(r#""{}""#, escape_json_str(t)))
                    .collect();
                let args_arr: Vec<String> = e
                    .mcp_args
                    .iter()
                    .map(|a| format!(r#""{}""#, escape_json_str(a)))
                    .collect();
                format!(
                    r#"{{"id":"{}","name":"{}","category":"{}","description":"{}","enabled":{},"defaultEnabled":{},"source":"{}","tools":[{}],"mcpServerKey":"{}","mcpCommand":"{}","mcpArgs":[{}],"skillPath":"{}","settingsTab":"{}","removable":{}}}"#,
                    escape_json_str(&e.id),
                    escape_json_str(&e.name),
                    escape_json_str(&e.category),
                    escape_json_str(&e.description),
                    e.enabled,
                    e.default_enabled,
                    escape_json_str(&e.source),
                    tools_arr.join(","),
                    escape_json_str(e.mcp_server_key.as_deref().unwrap_or("")),
                    escape_json_str(e.mcp_command.as_deref().unwrap_or("")),
                    args_arr.join(","),
                    escape_json_str(e.skill_path.as_deref().unwrap_or("")),
                    escape_json_str(e.settings_tab.as_deref().unwrap_or("")),
                    e.removable
                )
            })
            .collect();

        format!(
            r#"{{"status":"ok","entries":[{}],"promptManifest":"{}","mcpJsonPreview":"{}","codexTomlPreview":"{}"}}"#,
            entries_json.join(","),
            escape_json_str(&manifest),
            escape_json_str(&mcp_json),
            escape_json_str(&codex_toml)
        )
    }
}
