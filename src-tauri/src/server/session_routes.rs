use super::LocalBridgeServer;
use crate::{goals::agent, subagents::SubagentOverrides, DesktopAppState};
use agent_kanban_core::{
    json::{escape_json_str, JsonValue},
    lock_or_recover,
    models::{AgentKind, HarnessMode, SessionMode},
    now_iso8601_utc, truncate_utf8_bytes,
    runner::SessionOrigin,
};
use std::io::Read;
use std::time::Duration;

impl LocalBridgeServer {
    fn inspect_session_own_worktree(
        state: &DesktopAppState,
        session_id: &str,
        explicit_wt_path: Option<&str>,
    ) -> (
        u32,
        u32,
        Vec<String>,
        Vec<agent_kanban_core::models::WorktreeFileStat>,
        bool,
    ) {
        let mgr = state.current_worktree_mgr();
        if let Some(raw_p) = explicit_wt_path.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(resolved) = Self::resolve_confined_base_dir(state, raw_p) {
                let mut info = agent_kanban_core::models::WorktreeInfo {
                    path: resolved.clone(),
                    branch: String::new(),
                    base_branch: String::new(),
                    additions: 0,
                    deletions: 0,
                    modified_files: Vec::new(),
                    file_stats: Vec::new(),
                    is_clean: true,
                };
                if mgr.inspect_live_worktree(&mut info).is_ok() {
                    let hc = mgr.has_unmerged_conflicts(&info.path);
                    return (
                        info.additions,
                        info.deletions,
                        info.modified_files,
                        info.file_stats,
                        hc,
                    );
                }
            }
        }
        let short_id: String = session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(14)
            .collect();
        if short_id.is_empty() {
            return (0, 0, Vec::new(), Vec::new(), false);
        }
        let repo_dir = state.current_repo_path();
        let mut cmd = std::process::Command::new("git");
        cmd.args(["worktree", "list", "--porcelain"])
            .current_dir(&repo_dir);
        let Ok(out) = agent_kanban_core::run_command_bounded(cmd, Duration::from_secs(5), 256 * 1024)
        else {
            return (0, 0, Vec::new(), Vec::new(), false);
        };
        if !out.status.success() {
            return (0, 0, Vec::new(), Vec::new(), false);
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut cur_path = String::new();
        let mut cur_branch = String::new();
        let mut matched: Option<(String, String)> = None;
        for line in stdout.lines().chain(std::iter::once("")) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if !cur_path.is_empty()
                    && (cur_branch.contains(&short_id) || cur_path.contains(&short_id))
                {
                    matched = Some((cur_path.clone(), cur_branch.clone()));
                    break;
                }
                cur_path.clear();
                cur_branch.clear();
            } else if let Some(p) = trimmed.strip_prefix("worktree ") {
                cur_path = p.trim().to_string();
            } else if let Some(b) = trimmed.strip_prefix("branch refs/heads/") {
                cur_branch = b.trim().to_string();
            }
        }
        if let Some((wt_path, wt_branch)) = matched {
            let mut info = agent_kanban_core::models::WorktreeInfo {
                path: wt_path,
                branch: wt_branch,
                base_branch: String::new(),
                additions: 0,
                deletions: 0,
                modified_files: Vec::new(),
                file_stats: Vec::new(),
                is_clean: true,
            };
            if mgr.inspect_live_worktree(&mut info).is_ok() {
                let hc = mgr.has_unmerged_conflicts(&info.path);
                return (
                    info.additions,
                    info.deletions,
                    info.modified_files,
                    info.file_stats,
                    hc,
                );
            }
        }
        (0, 0, Vec::new(), Vec::new(), false)
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "HTTPルーター関数：段階的分割対象"
    )]
    pub(super) fn route_session(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("POST", "/api/session/run") => {
                let mgr = state.current_worktree_mgr();
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let session_id = parsed
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("sess-1");
                let request = parsed.get("turn_request_id").and_then(JsonValue::as_str).unwrap_or("");
                let slot = state.direct_turn_slot(session_id);
                let my_gen = {
                    let mut receipt = lock_or_recover(&slot);
                    if !request.is_empty() && receipt.request == request {
                        return Some(receipt.response.clone());
                    }
                    let busy_reason = if receipt.in_flight.is_some() {
                        Some(BUSY_REASON_STARTING)
                    } else if state.runner.session_busy(session_id) {
                        Some(BUSY_REASON_PROCESS)
                    } else if state.orchestrator.blocks_direct_turn(
                        session_id,
                        parsed.get("after_orchestrator").and_then(JsonValue::as_str),
                    ) {
                        Some(BUSY_REASON_ORCHESTRATOR)
                    } else if state.goals.has_active_run_in(Some(session_id)) {
                        Some(BUSY_REASON_GOAL)
                    } else {
                        None
                    };
                    if let Some(reason) = busy_reason {
                        return Some(busy_response_json(reason));
                    }
                    receipt.in_flight = Some(if request.is_empty() {
                        "__active__".to_string()
                    } else {
                        request.to_string()
                    });
                    receipt.generation
                };
                let title = parsed
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("session");
                let (_, _, default_br) = mgr.detect_git_metadata();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&default_br);
                let agent_str = parsed
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or("codex");
                let prompt = parsed
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Inspect worktree");
                let raw_model = parsed
                    .get("model_id")
                    .and_then(|v| v.as_str())
                    .or_else(|| parsed.get("model_variant").and_then(|v| v.as_str()));
                let effort = parsed
                    .get("effort")
                    .and_then(|v| v.as_str())
                    .or_else(|| parsed.get("reasoning_effort").and_then(|v| v.as_str()));
                let combined_model_spec = match (raw_model, effort) {
                    (Some(m), Some(e)) if !m.contains('@') && !e.is_empty() => {
                        Some(format!("{}@{}", m, e))
                    }
                    (Some(m), _) => Some(m.to_string()),
                    (None, Some(e)) if !e.is_empty() => Some(format!("default@{}", e)),
                    _ => None,
                };
                let approval_mode = parsed
                    .get("approval_mode")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or(Some("ask_permission"));
                let worktree_mode = parsed.get("worktree_mode").and_then(|v| v.as_str());
                let resume_external_session_id = parsed
                    .get("resume_external_session_id")
                    .and_then(|v| v.as_str());
                let worktree_dep_strategy = parsed
                    .get("worktree_dep_strategy")
                    .and_then(|v| v.as_str());
                let image_paths: Vec<String> = parsed
                    .get("image_paths")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                let harness_mode = HarnessMode::from_str_opt(
                    parsed.get("harness_mode").and_then(|v| v.as_str()),
                );

                let agent = match agent_str {
                    "claude_code" => AgentKind::ClaudeCode,
                    "antigravity" => AgentKind::Antigravity,
                    _ => AgentKind::Codex,
                };

                let subagent = SubagentOverrides::read(
                    &parsed,
                    "subagent_agent",
                    "subagent_model",
                    "subagent_effort",
                );
                if let Err(err) = subagent.validate() {
                    let mut receipt = lock_or_recover(&slot);
                    receipt.in_flight = None;
                    return Some(format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&err)
                    ));
                }

                let target_repo_path = parsed
                    .get("target_repo_path")
                    .or_else(|| parsed.get("repo_path"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let issue_number = parsed
                    .get("issue_number")
                    .and_then(|v| v.as_u64())
                    .filter(|&n| n > 0);
                let requested_worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                state.set_direct_turn_id(session_id, request);
                let spawn_res = state.spawn_direct_worktree_session_full(
                    session_id,
                    title,
                    base_branch,
                    agent,
                    prompt,
                    combined_model_spec.as_deref(),
                    approval_mode,
                    worktree_mode,
                    resume_external_session_id,
                    worktree_dep_strategy,
                    &image_paths,
                    harness_mode,
                    parsed.get("recovery_context").and_then(JsonValue::as_str).unwrap_or(""),
                    parsed.get("resume_handoff").and_then(JsonValue::as_str).unwrap_or(""),
                    Some(&subagent),
                    target_repo_path,
                    issue_number,
                    requested_worktree_path,
                );
                match spawn_res {
                    Ok((sid, pid, wt, cmd_preview, harness_gen)) => {
                        let stopped_mid_flight = {
                            let mut receipt = lock_or_recover(&slot);
                            receipt.in_flight = None;
                            receipt.generation != my_gen
                        };
                        if stopped_mid_flight {
                            let _ = state.stop_session(&sid);
                            return Some(r#"{"status":"error","error":"session stopped while starting"}"#.into());
                        }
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
                                    r#"{{"path":"{}","additions":{},"deletions":{},"status":"{}"}}"#,
                                    escape_json_str(&fs.path),
                                    fs.additions,
                                    fs.deletions,
                                    escape_json_str(&fs.status)
                                )
                            })
                            .collect();
                        let response = format!(
                            r#"{{"status":"ok","session_id":"{}","pid":{},"branch":"{}","path":"{}","worktree_path":"{}","command":"{}","model_spec":"{}","harness_mode":"{}","harness_generation":{},"additions":{},"deletions":{},"modified_files":[{}],"file_stats":[{}]}}"#,
                            escape_json_str(&sid),
                            pid,
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.path),
                            escape_json_str(&wt.path),
                            escape_json_str(&cmd_preview),
                            escape_json_str(combined_model_spec.as_deref().unwrap_or("default")),
                            escape_json_str(harness_mode.as_slug()),
                            harness_gen,
                            wt.additions,
                            wt.deletions,
                            files_json.join(","),
                            stats_json.join(",")
                        );
                        {
                            let mut receipt = lock_or_recover(&slot);
                            receipt.request = request.to_owned();
                            receipt.response = if request.is_empty() { String::new() } else { response.clone() };
                        }
                        response
                    }
                    Err(err) if err == agent_kanban_core::runner::SESSION_BUSY => {
                        let mut receipt = lock_or_recover(&slot);
                        receipt.in_flight = None;
                        busy_response_json(BUSY_REASON_PROCESS)
                    }
                    Err(err) => {
                        let mut receipt = lock_or_recover(&slot);
                        receipt.in_flight = None;
                        format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&err))
                    }
                }
            }
            ("POST", "/api/session/stop") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let session_id = parsed
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let last_started_request = {
                    let slot = state.direct_turn_slot(session_id);
                    let mut receipt = lock_or_recover(&slot);
                    receipt.generation = receipt.generation.wrapping_add(1);
                    receipt.in_flight = None;
                    receipt.request.clone()
                };
                state.goals.pause_session(state, session_id);
                let was_live = state.runner.snapshot(session_id).is_some();
                state.orchestrator.stop_session(state, session_id);
                state.stop_child_subagents(session_id);
                if was_live {
                    if let Err(err) = state.stop_session(session_id) {
                        if !err.contains("not found") {
                            return Some(format!(
                                r#"{{"status":"error","session_id":"{}","error":"{}"}}"#,
                                escape_json_str(session_id),
                                escape_json_str(&err)
                            ));
                        }
                    }
                }
                format!(
                    r#"{{"status":"ok","session_id":"{}","last_started_request":"{}"}}"#,
                    escape_json_str(session_id), escape_json_str(&last_started_request)
                )
            }
            ("GET", "/api/orchestrator") => {
                let session_id = Self::extract_query_param(raw_target, "session_id");
                match state.orchestrator.list(state, session_id.as_deref()) {
                    Ok(runs) => format!(r#"{{"status":"ok","runs":{}}}"#, runs.to_json_string()),
                    Err(err) => format!(
                        r#"{{"status":"error","error":"{}","message":"{}"}}"#,
                        escape_json_str(&err),
                        escape_json_str(&err)
                    ),
                }
            }
            ("POST", "/api/orchestrator") | ("POST", "/api/orchestrator/action") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let res = if path == "/api/orchestrator" {
                    state.orchestrator.create(state, &parsed)
                } else {
                    state.orchestrator.action(state, &parsed)
                };
                match res {
                    Ok(run_json) => {
                        state.notify_tick();
                        let latest = run_json
                            .get("id")
                            .and_then(|v| v.as_str())
                            .and_then(|id| state.orchestrator.get_json(id))
                            .unwrap_or(run_json);
                        format!(r#"{{"status":"ok","run":{}}}"#, latest.to_json_string())
                    }
                    Err(err) => format!(
                        r#"{{"status":"error","error":"{}","message":"{}"}}"#,
                        escape_json_str(&err),
                        escape_json_str(&err)
                    ),
                }
            }
            ("POST", "/api/orchestrator/tasks") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                match state.orchestrator.plan_tasks_from_direct(state, &parsed) {
                    Ok(run_json) => {
                        state.notify_tick();
                        format!(r#"{{"status":"ok","run":{}}}"#, run_json.to_json_string())
                    }
                    Err(err) => format!(
                        r#"{{"status":"error","error":"{}","message":"{}"}}"#,
                        escape_json_str(&err),
                        escape_json_str(&err)
                    ),
                }
            }
            ("POST", "/api/orchestrator/tasks/update") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                match state.orchestrator.update_task_from_direct(&parsed) {
                    Ok(run_json) => {
                        format!(r#"{{"status":"ok","run":{}}}"#, run_json.to_json_string())
                    }
                    Err(err) => format!(
                        r#"{{"status":"error","error":"{}","message":"{}"}}"#,
                        escape_json_str(&err),
                        escape_json_str(&err)
                    ),
                }
            }
            ("GET", "/api/goals") => {
                let session_id = Self::extract_query_param(raw_target, "session_id");
                match state.goals.list(state, session_id.as_deref()) {
                    Ok(goals) => format!(r#"{{"status":"ok","goals":{}}}"#, goals.to_json_string()),
                    Err(err) => format!(
                        r#"{{"status":"error","error":"{}","message":"{}"}}"#,
                        escape_json_str(&err),
                        escape_json_str(&err)
                    ),
                }
            }
            ("POST", "/api/goals") | ("POST", "/api/goals/action") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let res = if path == "/api/goals" {
                    state.goals.create(state, &parsed)
                } else {
                    state.goals.action(state, &parsed)
                };
                match res {
                    Ok(goal_json) => {
                        state.notify_tick();
                        let latest = goal_json
                            .get("id")
                            .and_then(|v| v.as_str())
                            .and_then(|id| state.goals.get_json(id))
                            .unwrap_or(goal_json);
                        format!(r#"{{"status":"ok","goal":{}}}"#, latest.to_json_string())
                    }
                    Err(err) => format!(
                        r#"{{"status":"error","error":"{}","message":"{}"}}"#,
                        escape_json_str(&err),
                        escape_json_str(&err)
                    ),
                }
            }
            ("POST", "/api/session/input") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let session_id = parsed
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let input = parsed
                    .get("input")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if state
                    .runner
                    .snapshot(session_id)
                    .is_some_and(|s| s.agent == AgentKind::Antigravity)
                {
                    return Some(r#"{"status":"error","error":"ACPセッションには生のstdin行を送信できません"}"#.to_string());
                }
                match state.send_session_input(session_id, input) {
                    Ok(()) => r#"{"status":"ok"}"#.to_string(),
                    Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
                }
            }
            ("POST", "/api/session/spawn") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let card_id = parsed
                    .get("card_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("issue-104");
                let agent_str = parsed
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or("codex");
                let prompt = parsed
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Inspect worktree");

                let agent = match agent_str {
                    "claude_code" => AgentKind::ClaudeCode,
                    "antigravity" => AgentKind::Antigravity,
                    _ => AgentKind::Codex,
                };

                match state.spawn_live_card_session(
                    card_id,
                    agent,
                    prompt,
                    SessionMode::StructuredStream,
                ) {
                    Ok((session_id, pid)) => format!(
                        r#"{{"status":"ok","session_id":"{}","pid":{}}}"#,
                        escape_json_str(&session_id),
                        pid
                    ),
                    Err(err) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&err)),
                }
            }
            ("POST", "/api/session/approval") => {
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let session_id = parsed
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let request_id = parsed
                    .get("request_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("req-1");
                let approved = parsed
                    .get("approved")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let persist_rule = parsed
                    .get("persist_rule_to_harness")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let command_or_tool = parsed
                    .get("command_or_tool")
                    .and_then(|v| v.as_str())
                    .unwrap_or("worktree command");

                let delivery = state.respond_session_approval_with_policy(
                    session_id,
                    request_id,
                    approved,
                    persist_rule,
                );

                let mut lesson_id = String::new();
                if persist_rule && approved {
                    let lesson = state.record_harness_reflection(
                        "permissions",
                        "interactive_approval",
                        &format!("都度確認承認から恒久ルール化: {}", command_or_tool),
                        &format!("Worktree内の `{}` 操作は自動承認境界 (Allowlist) として許可する", command_or_tool),
                    );
                    lesson_id = lesson.id;
                }

                match delivery {
                    Ok(()) => format!(
                        r#"{{"status":"ok","session_id":"{}","approved":{},"rpc_status":"delivered","lesson_id":"{}"}}"#,
                        escape_json_str(session_id),
                        approved,
                        escape_json_str(&lesson_id)
                    ),
                    Err(err) => format!(
                        r#"{{"status":"error","session_id":"{}","approved":{},"rpc_status":"failed","error":"{}","lesson_id":"{}"}}"#,
                        escape_json_str(session_id),
                        approved,
                        escape_json_str(&err),
                        escape_json_str(&lesson_id)
                    ),
                }
            }
            ("POST", "/api/pty/create") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let req_cwd = parsed
                    .get("cwd")
                    .or_else(|| parsed.get("worktree_path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let cols = parsed
                    .get("cols")
                    .and_then(|v| v.as_f64())
                    .map(|n| n.round().clamp(20.0, 500.0) as u16)
                    .unwrap_or(120);
                let rows = parsed
                    .get("rows")
                    .and_then(|v| v.as_f64())
                    .map(|n| n.round().clamp(5.0, 200.0) as u16)
                    .unwrap_or(32);
                let initial_cmd = parsed.get("initial_command").and_then(|v| v.as_str());
                let session_key = parsed
                    .get("session_key")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                let resolved_cwd = if !req_cwd.is_empty() {
                    match Self::resolve_confined_base_dir(state, req_cwd) {
                        Ok(p) => p,
                        Err(e) => {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        }
                    }
                } else if !branch.is_empty() {
                    let mgr = state.current_worktree_mgr();
                    mgr.inspect_worktree_by_branch_or_path(branch)
                        .map(|w| w.path)
                        .unwrap_or_else(|| state.current_repo_path())
                } else {
                    state.current_repo_path()
                };

                let scrollback_path = session_key.map(|sk| {
                    let safe_key: String = sk
                        .bytes()
                        .map(|b| {
                            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                                b as char
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    let mut cwd_hash: u64 = 0xcbf29ce484222325;
                    for b in resolved_cwd.as_bytes() {
                        cwd_hash ^= *b as u64;
                        cwd_hash = cwd_hash.wrapping_mul(0x100000001b3);
                    }
                    state
                        .chiasma_home_dir()
                        .join("pty-scrollback")
                        .join(format!("{}-{:016x}.log", safe_key, cwd_hash))
                });

                match state.pty_manager.create_session_with_scrollback(
                    &resolved_cwd,
                    cols,
                    rows,
                    initial_cmd,
                    scrollback_path,
                ) {
                    Ok((pty_id, pid)) => format!(
                        r#"{{"status":"ok","ptyId":"{}","pid":{},"cwd":"{}","cols":{},"rows":{}}}"#,
                        escape_json_str(&pty_id),
                        pid,
                        escape_json_str(&resolved_cwd),
                        cols,
                        rows
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/pty/write") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let pty_id = parsed
                    .get("pty_id")
                    .or_else(|| parsed.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let data = parsed
                    .get("data")
                    .or_else(|| parsed.get("input"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                match state.pty_manager.write_input(pty_id, data) {
                    Ok(()) => r#"{"status":"ok"}"#.to_string(),
                    Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
                }
            }
            ("POST", "/api/pty/resize") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let pty_id = parsed
                    .get("pty_id")
                    .or_else(|| parsed.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let cols = parsed
                    .get("cols")
                    .and_then(|v| v.as_f64())
                    .map(|n| n.round().clamp(20.0, 500.0) as u16)
                    .unwrap_or(120);
                let rows = parsed
                    .get("rows")
                    .and_then(|v| v.as_f64())
                    .map(|n| n.round().clamp(5.0, 200.0) as u16)
                    .unwrap_or(32);
                match state.pty_manager.resize(pty_id, cols, rows) {
                    Ok(()) => r#"{"status":"ok"}"#.to_string(),
                    Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
                }
            }
            ("POST", "/api/pty/close") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let pty_id = parsed
                    .get("pty_id")
                    .or_else(|| parsed.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                match state.pty_manager.close_session(pty_id) {
                    Ok(()) => r#"{"status":"ok"}"#.to_string(),
                    Err(e) => format!(r#"{{"status":"error","error":"{}"}}"#, escape_json_str(&e)),
                }
            }
            ("POST", "/api/pty/read-output") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let pty_id = parsed
                    .get("pty_id")
                    .or_else(|| parsed.get("id"))
                    .and_then(|v| v.as_str());
                let worktree_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("cwd"))
                    .and_then(|v| v.as_str());
                let max_lines = parsed
                    .get("max_lines")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(80) as usize;
                let snaps = state
                    .pty_manager
                    .read_recent_output(pty_id, worktree_path, max_lines);
                let panes_json: Vec<String> = snaps
                    .iter()
                    .map(|s| {
                        let lines_json: Vec<String> = s
                            .lines
                            .iter()
                            .map(|l| format!("\"{}\"", escape_json_str(l)))
                            .collect();
                        let exit_str = s
                            .exit_code
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "null".to_string());
                        format!(
                            r#"{{"ptyId":"{}","cwd":"{}","pid":{},"alive":{},"exitCode":{},"lines":[{}]}}"#,
                            escape_json_str(&s.pty_id),
                            escape_json_str(&s.cwd),
                            s.pid,
                            s.alive,
                            exit_str,
                            lines_json.join(",")
                        )
                    })
                    .collect();
                format!(
                    r#"{{"status":"ok","panes":[{}]}}"#,
                    panes_json.join(",")
                )
            }
            ("POST", "/api/subagent/spawn") => {
                static SUBAGENT_SEQ: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(1);
                let parsed = match JsonValue::parse(body) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"invalid_json: {}"}}"#,
                            escape_json_str(&err)
                        ));
                    }
                };
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(1);
                let seq = SUBAGENT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let default_sid = format!("subagent-{}-{}", now_ms, seq);
                let session_id = parsed
                    .get("session_id")
                    .or_else(|| parsed.get("card_id"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_sid);
                let parent_session_id = parsed
                    .get("parent_session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let subagent_name = parsed
                    .get("subagent_name")
                    .or_else(|| parsed.get("subagent_type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let raw_prompt = parsed
                    .get("prompt")
                    .or_else(|| parsed.get("task"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Execute delegated subagent task in isolated worktree");
                let prompt_excerpt: String = raw_prompt.trim().chars().take(42).collect();
                let default_title = if prompt_excerpt.is_empty() {
                    if subagent_name.is_empty() {
                        "並列サブエージェント".to_string()
                    } else {
                        subagent_name.to_string()
                    }
                } else {
                    prompt_excerpt
                };
                let title = parsed
                    .get("title")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_title);
                let (_, _, default_br) = state.current_worktree_mgr().detect_git_metadata();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_br);
                let mut overrides = SubagentOverrides::read(&parsed, "agent", "model_id", "effort");
                let aliases =
                    SubagentOverrides::read(&parsed, "agent", "model_variant", "reasoning_effort");
                if overrides.model.is_empty() {
                    overrides.model = aliases.model;
                }
                if overrides.effort.is_empty() {
                    overrides.effort = aliases.effort;
                }
                if let Err(err) = overrides.validate() {
                    return Some(format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&err)
                    ));
                }
                let child = state.resolve_subagent(&overrides, "codex");
                if !lock_or_recover(&state.toolchains)
                    .iter()
                    .any(|tool| tool.id == child.agent && tool.available)
                {
                    return Some(format!(
                        r#"{{"status":"error","error":"サブエージェントCLI ({}) が見つかりません"}}"#,
                        child.agent
                    ));
                }
                // The MCP tool has no approval_mode, so a full-auto parent must hand its mode down;
                // falling back to ask_permission turned every codex child command into a card.
                let resolved_approval = state.resolve_effective_approval_mode(
                    parsed.get("approval_mode").and_then(|v| v.as_str()),
                    (!parent_session_id.is_empty()).then_some(parent_session_id),
                    None,
                    None,
                );
                let approval_mode = Some(resolved_approval.as_str());

                // Check if a matching custom subagent definition (`agents/*.md`) exists in AgentToolRegistry
                let mut resolved_profile_md = String::new();
                let mut resolved_profile_source = String::new();
                if !subagent_name.is_empty() {
                    let mut reg = lock_or_recover(&state.tool_registry);
                    reg.rescan_workspace_skills(&state.current_repo_path());
                    let clean_key = subagent_name
                        .strip_prefix("subagent:")
                        .unwrap_or(subagent_name);
                    if let Some(entry) = reg.entries.iter().find(|e| {
                        e.category == "subagent"
                            && (e.id == subagent_name
                                || e.id == format!("subagent:{}", clean_key)
                                || e.id == format!("subagent:global:{}", clean_key)
                                || e.name.eq_ignore_ascii_case(clean_key))
                    }) {
                        if !entry.enabled {
                            return Some(format!(
                                r#"{{"status":"error","error":"subagent '{}' is currently opted out (disabled) in Agent Tool Registry"}}"#,
                                escape_json_str(subagent_name)
                            ));
                        }
                        resolved_profile_source = entry.source.clone();
                        if let Some(ref p) = entry.skill_path {
                            if let Ok(md_content) = std::fs::read_to_string(p) {
                                resolved_profile_md = md_content;
                            }
                        }
                    }
                }

                let effective_prompt = if !resolved_profile_md.is_empty() {
                    format!(
                        "[Subagent Profile: {} ({})]\n{}\n\n[Delegated Subagent Task]\n{}",
                        subagent_name, resolved_profile_source, resolved_profile_md, raw_prompt
                    )
                } else if !subagent_name.is_empty() {
                    format!(
                        "[Subagent Role: {}]\n{}",
                        subagent_name, raw_prompt
                    )
                } else {
                    raw_prompt.to_string()
                };

                // The parent sees attached images as saved paths; it hands them down here so the
                // child receives them through the same sanitized native + prompt-path route as Direct.
                let image_paths = crate::goals::parse_image_paths(&parsed);
                let agent = agent(&child.agent);
                match state.spawn_direct_worktree_session_with_options(
                    session_id,
                    title,
                    base_branch,
                    agent.clone(),
                    &effective_prompt,
                    (!child.model.is_empty()).then_some(child.model.as_str()),
                    approval_mode,
                    &image_paths,
                ) {
                    Ok((sid, pid, wt, cmd_preview, harness_gen)) => {
                        let execution_id = state
                            .track_subagent_execution(
                                &sid,
                                pid,
                                (!parent_session_id.is_empty()).then_some(parent_session_id),
                            )
                            .unwrap_or_default();
                        {
                            let mut board = lock_or_recover(&state.board);
                            if !board.cards.iter().any(|c| c.id == sid) {
                                board.cards.push(agent_kanban_core::models::TaskCard {
                                    id: sid.clone(),
                                    epic_id: None,
                                    title: title.to_string(),
                                    description: raw_prompt.to_string(),
                                    column: agent_kanban_core::models::ColumnId::InProgress,
                                    priority: agent_kanban_core::models::Priority::High,
                                    labels: vec!["subagent".to_string()],
                                    subtasks: Vec::new(),
                                    worktree: Some(wt.clone()),
                                    external_issue: None,
                                    assigned_agent: agent,
                                    review_agent: None,
                                    sessions: Vec::new(),
                                    pulse_digest: None,
                                    convergence_state:
                                        agent_kanban_core::models::ConvergenceState::RunningInWorktree,
                                    updated_at: now_iso8601_utc(),
                                });
                            }
                        }
                        state.record_mcp_board_mutation(
                            crate::McpBoardMutationKind::SpawnedSubagent {
                                session_id: sid.clone(),
                                parent_session_id: parent_session_id.to_string(),
                                title: title.to_string(),
                                prompt: raw_prompt.to_string(),
                                agent: child.agent.clone(),
                                model: child.model.clone(),
                                branch: wt.branch.clone(),
                                worktree_path: wt.path.clone(),
                            },
                        );
                        let files_json: Vec<String> = wt
                            .modified_files
                            .iter()
                            .map(|f| format!("\"{}\"", escape_json_str(f)))
                            .collect();
                        format!(
                            r#"{{"status":"ok","session_id":"{}","execution_id":"{}","parent_session_id":"{}","title":"{}","agent":"{}","model":"{}","subagent_name":"{}","profile_source":"{}","pid":{},"branch":"{}","path":"{}","worktree_path":"{}","command":"{}","harness_generation":{},"additions":{},"deletions":{},"modified_files":[{}]}}"#,
                            escape_json_str(&sid),
                            escape_json_str(&execution_id),
                            escape_json_str(parent_session_id),
                            escape_json_str(title),
                            escape_json_str(&child.agent),
                            escape_json_str(&child.model),
                            escape_json_str(subagent_name),
                            escape_json_str(&resolved_profile_source),
                            pid,
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.path),
                            escape_json_str(&wt.path),
                            escape_json_str(&cmd_preview),
                            harness_gen,
                            wt.additions,
                            wt.deletions,
                            files_json.join(",")
                        )
                    }
                    Err(err) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&err)
                    ),
                }
            }
            ("POST", "/api/session/compress") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let session_id = parsed
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("sess-compressed");
                let title = parsed
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Session");
                let epic_id = parsed
                    .get("epic_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let epic_name = parsed
                    .get("epic_name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let agent_str = parsed
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or("claude_code");
                let branch = parsed
                    .get("worktree_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main");
                let path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let reason = parsed
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("親ブランチ統合・完了のためAIスマート圧縮");
                let summary_line = parsed
                    .get("summary_line")
                    .and_then(|v| v.as_str())
                    .unwrap_or(title);
                let remove_wt = parsed
                    .get("remove_worktree")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);

                let agent = match agent_str {
                    "codex" => AgentKind::Codex,
                    "antigravity" => AgentKind::Antigravity,
                    _ => AgentKind::ClaudeCode,
                };

                let capsule = agent_kanban_core::harness2::CompressedSessionCapsule {
                    session_id: session_id.to_string(),
                    title: title.to_string(),
                    epic_id,
                    epic_name,
                    agent,
                    worktree_branch: branch.to_string(),
                    worktree_path: path.to_string(),
                    additions: 0,
                    deletions: 0,
                    compression_reason: reason.to_string(),
                    conclusion_lines: vec![summary_line.to_string()],
                    preserved_log_excerpt: vec![summary_line.to_string()],
                    external_session_id: None,
                    compressed_at: now_iso8601_utc(),
                };
                let saved = state.compress_session_to_capsule(capsule, remove_wt);
                format!(
                    r#"{{"status":"ok","sessionId":"{}","branch":"{}","reason":"{}"}}"#,
                    escape_json_str(&saved.session_id),
                    escape_json_str(&saved.worktree_branch),
                    escape_json_str(&saved.compression_reason),
                )
            }
            ("POST", "/api/session/hydrate") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let session_id = parsed
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main");

                if let Some((cap, wt)) = state.hydrate_session_from_capsule(session_id, base_branch) {
                    format!(
                        r#"{{"status":"ok","sessionId":"{}","branch":"{}","worktreePath":"{}"}}"#,
                        escape_json_str(&cap.session_id),
                        escape_json_str(&wt.branch),
                        escape_json_str(&wt.path)
                    )
                } else {
                    let mgr = state.current_worktree_mgr();
                    let spec = mgr.compute_worktree_spec(session_id, session_id, base_branch);
                    let wt = mgr.ensure_worktree(&spec).unwrap_or(spec);
                    format!(
                        r#"{{"status":"ok","sessionId":"{}","branch":"{}","worktreePath":"{}"}}"#,
                        escape_json_str(session_id),
                        escape_json_str(&wt.branch),
                        escape_json_str(&wt.path)
                    )
                }
            }
            ("POST", "/api/terminal/exec") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let cmd_str = parsed
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("git status --short")
                    .trim();
                let worktree_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("cwd"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();

                // Harness² Guardrails & Permissions check before running shell command
                let lower_cmd = cmd_str.to_lowercase();
                let is_destructive = lower_cmd.contains("rm -rf /")
                    || lower_cmd.contains("mkfs")
                    || lower_cmd.contains("dd if=")
                    || (lower_cmd.contains("git push") && lower_cmd.contains("--force") && lower_cmd.contains("main"));
                if is_destructive {
                    let lesson = state.record_harness_reflection(
                        "guardrails",
                        "terminal_guardrail_block",
                        &format!("ターミナル危険コマンド (`{}`) をGuardrailsで自動遮断", cmd_str),
                        &format!("破壊的シェルコマンド `{}` はWorktreeターミナルでも実行禁止", cmd_str),
                    );
                    return Some(format!(
                        r#"{{"status":"blocked","command":"{}","exitCode":126,"stdout":"","stderr":"[Harness² Guardrails] 破壊的コマンドのため実行をブロックしました (lesson: {})","durationMs":0}}"#,
                        escape_json_str(cmd_str),
                        escape_json_str(&lesson.id)
                    ));
                }

                let mgr = state.current_worktree_mgr();
                let resolved_cwd = if !worktree_path.is_empty() {
                    match Self::resolve_confined_base_dir(state, worktree_path) {
                        Ok(p) => p,
                        Err(e) => {
                            return Some(format!(
                                r#"{{"status":"error","command":"{}","exitCode":126,"stdout":"","stderr":"{}","durationMs":0}}"#,
                                escape_json_str(cmd_str),
                                escape_json_str(&e)
                            ));
                        }
                    }
                } else if !branch.is_empty() {
                    mgr.inspect_worktree_by_branch_or_path(branch)
                        .map(|w| w.path)
                        .unwrap_or_else(|| state.current_repo_path())
                } else {
                    state.current_repo_path()
                };

                let shell_bin = agent_kanban_core::env_config::read_env_non_empty("SHELL")
                    .filter(|s| std::path::Path::new(s).exists())
                    .unwrap_or_else(|| "/bin/zsh".to_string());
                let wrapped_script = format!(
                    "ll() {{ ls -laFG \"$@\"; }}\nla() {{ ls -AFG \"$@\"; }}\nl() {{ ls -CFG \"$@\"; }}\n[ -r \"$HOME/.zshrc\" ] && source \"$HOME/.zshrc\" >/dev/null 2>&1\n{}\n__ak_ec=$?\nprintf \"\\n__AGENT_KANBAN_CWD__:%s\" \"$PWD\"\nexit $__ak_ec",
                    cmd_str
                );

                let start_t = std::time::Instant::now();
                let mut cmd_builder = std::process::Command::new(&shell_bin);
                if shell_bin.ends_with("zsh") {
                    cmd_builder.arg("-o").arg("aliases");
                }
                cmd_builder
                    .arg("-c")
                    .arg(&wrapped_script)
                    .current_dir(&resolved_cwd)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                agent_kanban_core::worktree::WorktreeManager::apply_isolated_cargo_target_dir_if_unset(
                    &mut cmd_builder,
                    std::path::Path::new(&resolved_cwd),
                );
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    cmd_builder.process_group(0);
                }

                match cmd_builder.spawn() {
                    Ok(mut child) => {
                        let out_pipe = child.stdout.take();
                        let err_pipe = child.stderr.take();
                        let out_h = std::thread::spawn(move || {
                            let mut buf = Vec::new();
                            if let Some(mut s) = out_pipe {
                                let _ = s.read_to_end(&mut buf);
                            }
                            buf
                        });
                        let err_h = std::thread::spawn(move || {
                            let mut buf = Vec::new();
                            if let Some(mut s) = err_pipe {
                                let _ = s.read_to_end(&mut buf);
                            }
                            buf
                        });

                        let timeout = Duration::from_secs(60);
                        let mut timed_out = false;
                        let exit_code: i32 = loop {
                            match child.try_wait() {
                                Ok(Some(st)) => break st.code().unwrap_or(1),
                                Ok(None) => {
                                    if start_t.elapsed() >= timeout {
                                        timed_out = true;
                                        crate::kill_child_process_group(&mut child);
                                        break 124;
                                    }
                                    std::thread::sleep(Duration::from_millis(25));
                                }
                                Err(_) => {
                                    crate::kill_child_process_group(&mut child);
                                    break 1;
                                }
                            }
                        };
                        let duration_ms = start_t.elapsed().as_millis() as u64;
                        let (stdout_bytes, stderr_bytes) = if timed_out {
                            drop(out_h);
                            drop(err_h);
                            (Vec::new(), b"command timed out".to_vec())
                        } else {
                            (
                                out_h.join().unwrap_or_default(),
                                err_h.join().unwrap_or_default(),
                            )
                        };
                        let raw_stdout = String::from_utf8_lossy(&stdout_bytes).to_string();
                        let mut final_cwd = resolved_cwd.clone();
                        let parsed_stdout =
                            if let Some(marker_idx) = raw_stdout.rfind("\n__AGENT_KANBAN_CWD__:") {
                                let cwd_part = raw_stdout
                                    [marker_idx + "\n__AGENT_KANBAN_CWD__:".len()..]
                                    .trim();
                                if !cwd_part.is_empty() {
                                    final_cwd = cwd_part.to_string();
                                }
                                raw_stdout[..marker_idx].to_string()
                            } else if let Some(stripped) =
                                raw_stdout.strip_prefix("__AGENT_KANBAN_CWD__:")
                            {
                                let cwd_part = stripped.trim();
                                if !cwd_part.is_empty() {
                                    final_cwd = cwd_part.to_string();
                                }
                                String::new()
                            } else {
                                raw_stdout
                            };
                        let mut stdout_str = if parsed_stdout.len() > 24000 {
                            format!("{}\n...[truncated]", truncate_utf8_bytes(&parsed_stdout, 24000))
                        } else {
                            parsed_stdout
                        };
                        let raw_stderr = String::from_utf8_lossy(&stderr_bytes).to_string();
                        let mut stderr_str = if raw_stderr.len() > 12000 {
                            format!("{}\n...[truncated]", truncate_utf8_bytes(&raw_stderr, 12000))
                        } else {
                            raw_stderr
                        };
                        if timed_out {
                            if !stderr_str.is_empty() {
                                stderr_str.push('\n');
                            }
                            stderr_str.push_str("[Chiasma] 60秒のタイムアウトによりコマンドを終了しました");
                            let _ = &mut stdout_str;
                        }
                        format!(
                            r#"{{"status":"{}","command":"{}","cwd":"{}","exitCode":{},"exit_code":{},"timedOut":{},"stdout":"{}","stderr":"{}","durationMs":{}}}"#,
                            if timed_out { "error" } else { "ok" },
                            escape_json_str(cmd_str),
                            escape_json_str(&final_cwd),
                            exit_code,
                            exit_code,
                            timed_out,
                            escape_json_str(&stdout_str),
                            escape_json_str(&stderr_str),
                            duration_ms
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","command":"{}","cwd":"{}","exitCode":1,"exit_code":1,"stdout":"","stderr":"{}","durationMs":{}}}"#,
                        escape_json_str(cmd_str),
                        escape_json_str(&resolved_cwd),
                        escape_json_str(&e.to_string()),
                        start_t.elapsed().as_millis()
                    ),
                }
            }
            ("POST", "/api/session/summarize") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let mode = parsed
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("init");
                let raw_prompt = parsed
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let (default_lw_model, default_lw_effort) =
                    state.resolve_role_model(crate::subagents::ModelRole::Lightweight);
                let model_id = parsed
                    .get("model_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_lw_model);
                let effort = parsed
                    .get("effort")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_lw_effort);
                let recent_logs = parsed
                    .get("recent_logs")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let branch_in = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let additions = parsed
                    .get("additions")
                    .and_then(|v| v.as_f64())
                    .map(|n| n as u32)
                    .unwrap_or(0);
                let deletions = parsed
                    .get("deletions")
                    .and_then(|v| v.as_f64())
                    .map(|n| n as u32)
                    .unwrap_or(0);
                let use_live_llm = parsed
                    .get("use_live_llm")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let final_status = parsed
                    .get("final_status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                // Strip bracketed prefixes like [添付コンテキスト: ...] or [要確認モード]
                let mut clean_text = raw_prompt.trim().to_string();
                while clean_text.starts_with('[') {
                    if let Some(end_idx) = clean_text.find(']') {
                        clean_text = clean_text[end_idx + 1..].trim().to_string();
                    } else {
                        break;
                    }
                }
                for (suffix, replacement) in [
                    ("を実装してください", "の実装"),
                    ("を実装して", "の実装"),
                    ("を修正してください", "の修正"),
                    ("を修正して", "の修正"),
                    ("を追加してください", "の追加"),
                    ("を追加して", "の追加"),
                    ("を統合してください", "の統合"),
                    ("を検証してください", "の検証"),
                ] {
                    if clean_text.ends_with(suffix) {
                        clean_text = format!("{}{}", &clean_text[..clean_text.len() - suffix.len()], replacement);
                    }
                }
                for noise in [
                    "とにかく",
                    "まずは",
                    "先に",
                    "について教えて",
                    "を教えて",
                    "してほしい",
                    "して欲しい",
                    "をお願い",
                    "お願いします",
                    "してください",
                ] {
                    clean_text = clean_text.replace(noise, "");
                }
                let clean_text = clean_text
                    .trim_matches(|c: char| {
                        c.is_whitespace() || c == '。' || c == '、' || c == '・' || c == '!' || c == '？' || c == '?'
                    })
                    .trim();

                let base_chars: String = if clean_text.is_empty() {
                    "ワークスペース解析・実装".to_string()
                } else if clean_text.chars().count() <= 36 {
                    clean_text.to_string()
                } else {
                    clean_text.chars().take(34).collect()
                };
                let mut semantic_title = if mode == "init" {
                    fallback_init_title(raw_prompt, &base_chars)
                } else if !clean_text.contains("実装")
                    && !clean_text.contains("検証")
                    && !clean_text.contains("修正")
                    && !clean_text.contains("統合")
                    && !clean_text.contains("設計")
                    && base_chars.chars().count() <= 18
                {
                    format!("{}の設計・実装", base_chars)
                } else {
                    base_chars
                };

                let lower = raw_prompt.to_lowercase();
                let prefix = if lower.contains("fix")
                    || lower.contains("bug")
                    || raw_prompt.contains("修正")
                    || raw_prompt.contains("バグ")
                    || raw_prompt.contains("エラー")
                {
                    "fix"
                } else if lower.contains("refactor") || raw_prompt.contains("整理") || raw_prompt.contains("リファクタ") {
                    "refactor"
                } else {
                    "feat"
                };

                let mut slug_tokens: Vec<&str> = Vec::new();
                for (kw, tok) in [
                    ("jwt", "jwt-auth"),
                    ("認証", "auth"),
                    ("トークン", "token"),
                    ("model", "model"),
                    ("モデル", "model"),
                    ("effort", "effort"),
                    ("エフォート", "effort"),
                    ("summary", "summary"),
                    ("サマリ", "summary"),
                    ("タイトル", "title"),
                    ("browser", "browser-use"),
                    ("ブラウザ", "browser-use"),
                    ("computer", "computer-use"),
                    ("コンピュータ", "computer-use"),
                    ("cua", "cua-driver"),
                    ("worktree", "worktree"),
                    ("テスト", "unit-test"),
                    ("test", "unit-test"),
                    ("diff", "diff"),
                    ("差分", "diff"),
                    ("変更", "changes"),
                    ("file", "files"),
                    ("ファイル", "files"),
                    ("terminal", "terminal"),
                    ("ターミナル", "terminal"),
                    ("chat", "side-chat"),
                    ("チャット", "side-chat"),
                    ("harness", "harness2"),
                    ("ハーネス", "harness2"),
                    ("github", "github-sync"),
                    ("pr", "pr-flow"),
                    ("設定", "settings"),
                    ("ui", "ui"),
                ] {
                    if (lower.contains(kw) || raw_prompt.contains(kw)) && !slug_tokens.contains(&tok) {
                        slug_tokens.push(tok);
                        if slug_tokens.len() >= 3 {
                            break;
                        }
                    }
                }
                if slug_tokens.is_empty() {
                    slug_tokens.push("session-task");
                }
                let mut branch_slug = if !branch_in.is_empty()
                    && !branch_in.contains("session-")
                    && !branch_in.contains("quick-")
                    && !branch_in.contains("task-")
                    && branch_in != "main"
                    && branch_in != "master"
                {
                    branch_in.to_string()
                } else {
                    format!("{}/{}", prefix, slug_tokens.join("-"))
                };

                let model_badge = match model_id {
                    "claude-opus-5-5" => format!("Opus 5.5 · {}", effort),
                    "claude-sonnet-5-5" => format!("Sonnet 5.5 · {}", effort),
                    "claude-fable-5-1" => format!("Fable 5.1 · {}", effort),
                    "claude-haiku-5-5" => format!("Haiku 5.5 · {}", effort),
                    "claude-opus-5" => format!("Opus 5 · {}", effort),
                    "claude-sonnet-5" => format!("Sonnet 5 · {}", effort),
                    "claude-opus-4-8" => format!("Opus 4.8 · {}", effort),
                    "claude-opus-4-7" => format!("Opus 4.7 · {}", effort),
                    "claude-sonnet-4-6" => format!("Sonnet 4.6 · {}", effort),
                    "claude-haiku-4-5" => format!("Haiku 4.5 · {}", effort),
                    "gpt-6.3-astra" => format!("GPT-6.3-Astra · {}", effort),
                    "gpt-6.2-astra" => format!("GPT-6.2-Astra · {}", effort),
                    "gpt-6.2-sol" => format!("GPT-6.2-Sol · {}", effort),
                    "gpt-6-astra" => format!("GPT-6-Astra · {}", effort),
                    "gpt-6.1-sol" => format!("GPT-6.1-Sol · {}", effort),
                    "gpt-6.1-terra" => format!("GPT-6.1-Terra · {}", effort),
                    "gpt-6-sol" => format!("GPT-6-Sol · {}", effort),
                    "gpt-6-luna" => format!("GPT-6-Luna · {}", effort),
                    "gpt-5.6-sol" => format!("GPT-5.6-Sol · {}", effort),
                    "gpt-5.6-terra" => format!("GPT-5.6-Terra · {}", effort),
                    "gpt-5.6-luna" => format!("GPT-5.6-Luna · {}", effort),
                    "gemini-4-neon" => format!("Gemini 4 Neon · {}", effort),
                    "gemini-4-argon" => format!("Gemini 4 Argon · {}", effort),
                    "gemini-4-hydrogen" => format!("Gemini 4 Hydrogen · {}", effort),
                    "gemini-3.8-flash" => format!("Gemini 3.8 Flash · {}", effort),
                    "gemini-pro-orchestrator-neon" => {
                        format!("Orchestrator (Neon) · {}", effort)
                    }
                    "gemini-pro-orchestrator-g1-pro" => {
                        format!("Orchestrator (Argon) · {}", effort)
                    }
                    "gemini-3.1-pro" => format!("Gemini 3.1 Pro · {}", effort),
                    "gemini-3.6-flash" => format!("Gemini 3.6 Flash · {}", effort),
                    "gemini-3.5-flash" => format!("Gemini 3.5 Flash · {}", effort),
                    "gemini-3.1-flash-lite" => format!("Gemini 3.1 Flash Lite · {}", effort),
                    other => format!("{} · {}", other, effort),
                };

                let mut out = build_deterministic_summarize_result(
                    mode,
                    &semantic_title,
                    &branch_slug,
                    recent_logs,
                    additions,
                    deletions,
                    &model_badge,
                    final_status,
                );

                let mut summarized_by = "ローカル";
                let repo_dir = state.current_repo_path();
                if !cfg!(test) && use_live_llm && !raw_prompt.trim().is_empty() {
                    if mode == "init" {
                        let prompt = build_init_title_prompt(raw_prompt);
                        if let Some(llm_title) = state
                            .invoke_cli_llm_oneshot(model_id, effort, &prompt, &repo_dir)
                            .and_then(|raw_out| sanitize_init_title(&raw_out))
                        {
                            out.title = llm_title;
                            out.summary_line = format!("進行中: {} ({})", out.title, out.branch_slug);
                            out.conclusion_lines[0] = format!("目的: {}", out.title);
                            summarized_by = &model_badge;
                        }
                    } else {
                        let mut recent_start = recent_logs.len().saturating_sub(8192);
                        while !recent_logs.is_char_boundary(recent_start) {
                            recent_start += 1;
                        }
                        let llm_instruction = format!(
                            "以下のタスク入力と実行ログから、簡潔なJSONのみを1行で出力してください（マークダウンや説明不要）。\n注意: ログにテストやビルドの成功証跡が無い場合は「未検証」と明記し、実施していない検証を完了と書かないこと。\nスキーマ: {{\"title\":\"24文字以内の日本語タスク名\",\"branch_slug\":\"feat/またはfix/で始まる英語ブランチ名\",\"summary_line\":\"1行要約\",\"conclusion_lines\":[\"結論1\",\"結論2\",\"結論3\"],\"state\":\"ready_for_review|needs_decision\",\"blocker\":\"止まっている理由(なければ空文字)\",\"next_action\":\"次の一手\",\"needs_human\":false,\"question\":\"人間への質問の要点(なければ空文字)\"}}\nモード: {}\n終了状態: {}\nプロンプト: {}\n直近ログ: {}\n差分: +{} -{}",
                            mode, final_status, raw_prompt, &recent_logs[recent_start..], additions, deletions
                        );
                        if let Some(raw_out) = state.invoke_cli_llm_oneshot(model_id, effort, &llm_instruction, &repo_dir) {
                            if apply_llm_summarize_json(&raw_out, &mut out) {
                                summarized_by = &model_badge;
                            }
                        }
                    }
                }

                let needs_human_json = match out.needs_human {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "null",
                };

                format!(
                    r#"{{"status":"ok","mode":"{}","title":"{}","branch_slug":"{}","summary_line":"{}","summarized_by":"{}","conclusion_lines":["{}","{}","{}"],"state":"{}","blocker":"{}","next_action":"{}","needs_human":{},"question":"{}"}}"#,
                    escape_json_str(mode),
                    escape_json_str(&out.title),
                    escape_json_str(&out.branch_slug),
                    escape_json_str(&out.summary_line),
                    escape_json_str(summarized_by),
                    escape_json_str(&out.conclusion_lines[0]),
                    escape_json_str(&out.conclusion_lines[1]),
                    escape_json_str(&out.conclusion_lines[2]),
                    escape_json_str(&out.state),
                    escape_json_str(&out.blocker),
                    escape_json_str(&out.next_action),
                    needs_human_json,
                    escape_json_str(&out.question)
                )
            }
            ("POST", "/api/sidechat/ask") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let question = parsed
                    .get("question")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let (default_lw_model, default_lw_effort) =
                    state.resolve_role_model(crate::subagents::ModelRole::Lightweight);
                let model_id = parsed
                    .get("model_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_lw_model);
                let effort = parsed
                    .get("effort")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_lw_effort);
                let active_file = parsed
                    .get("active_file")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let worktree_branch = parsed
                    .get("worktree_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("master");
                let req_worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                let repo_dir = state.current_repo_path();
                let active_dir = if !req_worktree_path.trim().is_empty() {
                    Self::resolve_confined_base_dir(state, req_worktree_path)
                        .unwrap_or_else(|_| repo_dir.clone())
                } else {
                    repo_dir.clone()
                };
                let mut file_context_note = String::new();
                let mut file_excerpt = String::new();
                if !active_file.is_empty() {
                    if let Ok(full_p) = Self::resolve_confined_path(&active_dir, active_file, false)
                    {
                        if let Ok(content) = std::fs::read_to_string(&full_p) {
                            let line_cnt = content.lines().count();
                            let fn_cnt = content
                                .lines()
                                .filter(|l| {
                                    let t = l.trim();
                                    t.starts_with("pub fn ")
                                        || t.starts_with("fn ")
                                        || t.starts_with("const ")
                                        || t.starts_with("export function ")
                                        || t.starts_with("export interface ")
                                })
                                .count();
                            file_context_note = format!(
                                "参照ファイル `{}` (全{}行・主要定義{}箇所)",
                                active_file, line_cnt, fn_cnt
                            );
                            file_excerpt = content.chars().take(6000).collect();
                        }
                    }
                }

                let wt_mgr = state.current_worktree_mgr();
                let mut diff_excerpt = String::new();
                let target_wt_path = if !req_worktree_path.trim().is_empty() {
                    Some(active_dir.clone())
                } else {
                    wt_mgr
                        .inspect_worktree_by_branch_or_path(worktree_branch)
                        .map(|w| w.path)
                };
                if let Some(ref wt_p) = target_wt_path {
                    diff_excerpt = wt_mgr.capture_unified_diff(wt_p, 4096).unwrap_or_default();
                    if file_context_note.is_empty() {
                        file_context_note = format!(
                            "Worktree `{}` ({})",
                            worktree_branch,
                            wt_p
                        );
                    }
                }

                let mut answer = String::new();
                if !cfg!(test) && !question.is_empty() {
                    let qa_prompt = format!(
                        "あなたはChiasmaの右パネルSide-Chatアシスタントです。メインの実装セッションを中断せずにユーザーの質問に簡潔・正確に日本語で回答してください。選択肢・比較表・入力フォームなどの構造化UIが有効な場合は ```a2ui フェンスブロック（JSONL surfaceUpdate/dataModelUpdate/beginRendering または単一JSON）を併用できます。\n対象ブランチ: {}\nコンテキスト: {}\n--- ファイル抜粋 ---\n{}\n--- Worktree Diff抜粋 ---\n{}\n\nユーザーの質問: {}",
                        worktree_branch, file_context_note, file_excerpt, diff_excerpt, question
                    );
                    if let Some(live_ans) =
                        state.invoke_cli_llm_oneshot(model_id, effort, &qa_prompt, &active_dir)
                    {
                        answer = live_ans;
                    }
                }

                if answer.is_empty() {
                    let diff_summary = if diff_excerpt.trim().is_empty() {
                        "現在未コミットの差分はありません。".to_string()
                    } else {
                        let first_diff_lines: Vec<&str> = diff_excerpt.lines().take(8).collect();
                        format!("差分プレビュー:\n{}", first_diff_lines.join("\n"))
                    };
                    answer = format!(
                        "[{} · Effort: {}]\n{}\n{}\n質問「{}」については、上記コンテキストを参照してください（CLIオフライン時のローカル診断応答）。",
                        model_id,
                        effort,
                        file_context_note,
                        diff_summary,
                        question
                    );
                }

                format!(
                    r#"{{"status":"ok","model_id":"{}","effort":"{}","answer":"{}"}}"#,
                    escape_json_str(model_id),
                    escape_json_str(effort),
                    escape_json_str(&answer)
                )
            }
            _ if method == "GET" => {
                if let Some(execution_id) = path.strip_prefix("/api/subagent/execution/") {
                    return Some(state.read_subagent_execution(execution_id).unwrap_or_else(||
                        r#"{"status":"error","error":"サブエージェントの実行記録が見つかりません"}"#.into()
                    ));
                }
                if let Some(raw_pid) = path.strip_prefix("/api/pty/poll/") {
                    let pty_id = Self::percent_decode(raw_pid);
                    let offset = Self::extract_query_param(raw_target, "offset")
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(0);
                    if let Some(res) = state.pty_manager.poll(&pty_id, offset) {
                        return Some(format!(
                            r#"{{"status":"ok","ptyId":"{}","cwd":"{}","pid":{},"alive":{},"exitCode":{},"output":"{}","nextOffset":{}}}"#,
                            escape_json_str(&res.pty_id),
                            escape_json_str(&res.cwd),
                            res.pid,
                            res.alive,
                            res.exit_code
                                .map(|c| c.to_string())
                                .unwrap_or_else(|| "null".to_string()),
                            escape_json_str(&res.output),
                            res.next_offset
                        ));
                    }
                }
                if let Some(raw_sid) = path.strip_prefix("/api/session/stream/") {
                    let session_id = Self::percent_decode(raw_sid);
                    let since = Self::extract_query_param(raw_target, "since")
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    let include_git = Self::extract_query_param(raw_target, "include_git")
                        .map(|v| v != "0" && v != "false")
                        .unwrap_or(true);
                    let include_raw = Self::extract_query_param(raw_target, "include_raw")
                        .map(|v| v == "1" || v == "true")
                        .unwrap_or(false);
                    let explicit_wt_path = Self::extract_query_param(raw_target, "worktree_path");

                    if let Some(snap_seq) = state.get_session_stream_with_seq(&session_id) {
                        let snap = snap_seq.snapshot;
                        let base_event_seq = snap_seq.base_event_seq;
                        let base_raw_line_seq = snap_seq.base_raw_line_seq;
                        let proc_status = match snap.status {
                            agent_kanban_core::models::SessionStatus::Idle => "idle",
                            agent_kanban_core::models::SessionStatus::Running => "running",
                            agent_kanban_core::models::SessionStatus::AwaitingApproval => {
                                "awaiting_approval"
                            }
                            agent_kanban_core::models::SessionStatus::Completed => "completed",
                            agent_kanban_core::models::SessionStatus::Failed => "failed",
                        };
                        if snap.origin == SessionOrigin::Direct
                            && matches!(
                                snap.status,
                                agent_kanban_core::models::SessionStatus::Completed
                                    | agent_kanban_core::models::SessionStatus::Failed
                            )
                        {
                            state.orchestrator.reconcile_direct_turn_finished(&session_id);
                            state.reconcile_direct_turn_spine(
                                &session_id,
                                &snap,
                                base_event_seq,
                            );
                        }
                        let raw_lines: Vec<String> = if include_raw {
                            let raw_start = since
                                .saturating_sub(base_raw_line_seq)
                                .min(snap.raw_lines.len() as u64)
                                as usize;
                            snap.raw_lines[raw_start..]
                                .iter()
                                .map(|l| format!("\"{}\"", escape_json_str(l)))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        let start_idx = since
                            .saturating_sub(base_event_seq)
                            .min(snap.events.len() as u64) as usize;
                        let next_cursor = base_event_seq.saturating_add(snap.events.len() as u64);
                        let events_json: Vec<String> = snap.events[start_idx..]
                            .iter()
                            .map(Self::serialize_event)
                            .collect();

                        let (wt_add, wt_del, wt_files, wt_stats, wt_conflict) = if include_git {
                            Self::inspect_session_own_worktree(
                                state,
                                &session_id,
                                explicit_wt_path.as_deref(),
                            )
                        } else {
                            (0, 0, Vec::new(), Vec::new(), false)
                        };
                        let wt_files_json: Vec<String> = wt_files
                            .iter()
                            .map(|f| format!("\"{}\"", escape_json_str(f)))
                            .collect();
                        let wt_stats_json: Vec<String> = wt_stats
                            .iter()
                            .map(|fs| {
                                format!(
                                    r#"{{"path":"{}","additions":{},"deletions":{},"status":"{}"}}"#,
                                    escape_json_str(&fs.path),
                                    fs.additions,
                                    fs.deletions,
                                    escape_json_str(&fs.status)
                                )
                            })
                            .collect();
                        let ext_id_json = snap
                            .external_session_id
                            .as_ref()
                            .map(|s| format!("\"{}\"", escape_json_str(s)))
                            .unwrap_or_else(|| "null".to_string());

                        return Some(format!(
                            r#"{{"status":"ok","session_id":"{}","externalSessionId":{},"process_status":"{}","pid":{},"direct":{},"orchestratorWorker":{},"nextCursor":{},"worktree_additions":{},"worktree_deletions":{},"modified_files":[{}],"fileStats":[{}],"has_conflicts":{},"events":[{}],"raw_lines":[{}]}}"#,
                            escape_json_str(&snap.session_id),
                            ext_id_json,
                            proc_status,
                            snap.pid.unwrap_or(0),
                            snap.origin == SessionOrigin::Direct,
                            snap.origin == SessionOrigin::OrchestratorWorker,
                            next_cursor,
                            wt_add,
                            wt_del,
                            wt_files_json.join(","),
                            wt_stats_json.join(","),
                            wt_conflict,
                            events_json.join(","),
                            raw_lines.join(",")
                        ));
                    }
                }
                return None;
            }
            _ => return None,
        })
    }
}
fn fallback_init_title(raw_prompt: &str, base_chars: &str) -> String {
    raw_prompt
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().chars().take(32).collect())
        .unwrap_or_else(|| base_chars.to_string())
}

fn build_init_title_prompt(raw_prompt: &str) -> String {
    format!(
        "次の依頼文から、セッション一覧に表示する短い日本語タイトルを1つだけ出力してください。\n条件:\n- 24文字程度以内の体言止め\n- 「〜してほしい」「〜してください」などの依頼表現や指示文のそのままの切り抜きは禁止\n- タイトル文字列のみを1行で出力し、引用符・バッククォート・括弧・説明・Markdownは付けない\n\n依頼文:\n{}",
        raw_prompt.trim()
    )
}

fn is_title_wrapper_char(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\''
                | '`'
                | '「'
                | '」'
                | '『'
                | '』'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '('
                | ')'
                | '（'
                | '）'
                | '['
                | ']'
                | '【'
                | '】'
        )
}

fn sanitize_init_title(raw_output: &str) -> Option<String> {
    let first_line = raw_output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    if first_line.starts_with('{')
        || first_line.starts_with('[')
        || first_line.starts_with("```")
    {
        return None;
    }
    let unwrapped = first_line.trim_matches(is_title_wrapper_char);
    let collapsed = unwrapped.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = collapsed.trim_matches(is_title_wrapper_char);
    let truncated: String = cleaned.chars().take(32).collect();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    }
}

struct SummarizeResult {
    title: String,
    branch_slug: String,
    summary_line: String,
    conclusion_lines: [String; 3],
    state: String,
    blocker: String,
    next_action: String,
    needs_human: Option<bool>,
    question: String,
}

fn is_word_boundary(bytes: &[u8], idx: usize) -> bool {
    idx >= bytes.len() || !bytes[idx].is_ascii_alphanumeric()
}

fn has_count_before_words(lower: &str, words: &[&str], want_zero: bool) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_digit()) {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let num_val = lower[start..i].parse::<u64>().ok();
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j > i {
                if let Some(n) = num_val {
                    let matches_num = if want_zero { n == 0 } else { n > 0 };
                    if matches_num
                        && words.iter().any(|w| {
                            lower[j..].starts_with(w) && is_word_boundary(bytes, j + w.len())
                        })
                    {
                        return true;
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    false
}

fn has_uppercase_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let mut offset = 0;
    while let Some(pos) = text[offset..].find(word) {
        let abs = offset + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = is_word_boundary(bytes, abs + word.len());
        if left_ok && right_ok {
            return true;
        }
        offset = abs + word.len();
    }
    false
}

fn logs_show_verified_pass(recent_logs: &str) -> bool {
    let lower = recent_logs.to_lowercase();
    let has_test_pass = lower.contains("[harness² 検証")
        || lower.contains("test result: ok")
        || has_count_before_words(&lower, &["fail", "errors"], true);
    let has_failure = lower.contains("test result: failed")
        || has_uppercase_word(recent_logs, "FAIL")
        || has_count_before_words(&lower, &["fail", "failed", "error", "errors"], false);
    has_test_pass && !has_failure
}

#[expect(clippy::too_many_arguments, reason = "Deterministic summary builder takes explicit request parameters without extra wrapper struct")]
fn build_deterministic_summarize_result(
    mode: &str,
    semantic_title: &str,
    branch_slug: &str,
    recent_logs: &str,
    additions: u32,
    deletions: u32,
    model_badge: &str,
    final_status: &str,
) -> SummarizeResult {
    let verified = logs_show_verified_pass(recent_logs);
    let verify_note = if verified { "検証済み" } else { "未検証" };
    let log_excerpt: String = recent_logs
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("ログ出力なし")
        .chars()
        .take(64)
        .collect();
    let is_failed = final_status == "failed" || final_status == "disconnected";

    if is_failed {
        let blocker = if final_status == "disconnected" {
            "接続確認中"
        } else {
            "エラー停止"
        };
        return SummarizeResult {
            title: semantic_title.to_string(),
            branch_slug: branch_slug.to_string(),
            summary_line: format!("{} ({})", semantic_title, blocker),
            conclusion_lines: [
                format!("状況: 「{}」が{}のため停止しています ({})", semantic_title, blocker, log_excerpt),
                format!("変更影響: ブランチ `{}` にて +{} / -{} 行の差分", branch_slug, additions, deletions),
                "次アクション: ログを確認して原因を解消してください".to_string(),
            ],
            state: "needs_decision".to_string(),
            blocker: blocker.to_string(),
            next_action: "ログを確認して原因を解消".to_string(),
            needs_human: Some(true),
            question: String::new(),
        };
    }

    match mode {
        "turn_complete" => {
            let no_diff = additions == 0 && deletions == 0;
            let state = if no_diff { "needs_decision" } else { "ready_for_review" };
            let blocker = if no_diff { "差分なし・確認待ち" } else { "" };
            let next_action = if no_diff {
                "差分が無いため応答内容を確認"
            } else {
                "変更タブで差分を確認し、必要なら検証を実行"
            };
            SummarizeResult {
                title: semantic_title.to_string(),
                branch_slug: branch_slug.to_string(),
                summary_line: format!("{} (+{} -{} · {})", semantic_title, additions, deletions, verify_note),
                conclusion_lines: [
                    format!("状況: 「{}」のターンが終了しました（{}）", semantic_title, verify_note),
                    format!("変更影響: ブランチ `{}` にて +{} / -{} 行の差分", branch_slug, additions, deletions),
                    format!("次アクション: {}", next_action),
                ],
                state: state.to_string(),
                blocker: blocker.to_string(),
                next_action: next_action.to_string(),
                needs_human: None,
                question: String::new(),
            }
        }
        "compress" => SummarizeResult {
            title: semantic_title.to_string(),
            branch_slug: branch_slug.to_string(),
            summary_line: format!("スマート圧縮済み: {} (+{} -{})", semantic_title, additions, deletions),
            conclusion_lines: [
                format!("圧縮要旨: 「{}」の設計判断と実装パッチをカプセル化", semantic_title),
                format!("成果物統計: ブランチ `{}` (+{} / -{} lines) · {}", branch_slug, additions, deletions, verify_note),
                format!("復元保証: 軽量モデル ({}) で索引化済み・1クリックでWorktreeごと即復元可能", model_badge),
            ],
            state: "ready_for_review".to_string(),
            blocker: String::new(),
            next_action: "必要時にワンクリックで復元".to_string(),
            needs_human: None,
            question: String::new(),
        },
        _ => SummarizeResult {
            title: semantic_title.to_string(),
            branch_slug: branch_slug.to_string(),
            summary_line: format!("進行中: {} ({})", semantic_title, branch_slug),
            conclusion_lines: [
                format!("目的: {}", semantic_title),
                format!("作業ブランチ: `{}`", branch_slug),
                "状態: 実行開始".to_string(),
            ],
            state: "running_in_worktree".to_string(),
            blocker: String::new(),
            next_action: "実行完了待ち".to_string(),
            needs_human: None,
            question: String::new(),
        },
    }
}

fn apply_llm_summarize_json(raw_out: &str, out: &mut SummarizeResult) -> bool {
    let json_slice = if let (Some(s), Some(e)) = (raw_out.find('{'), raw_out.rfind('}')) {
        &raw_out[s..=e]
    } else {
        raw_out
    };
    let Ok(llm_json) = JsonValue::parse(json_slice) else {
        return false;
    };
    if let Some(t) = llm_json.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.title = t.to_string();
    }
    if let Some(b) = llm_json.get("branch_slug").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.branch_slug = b.to_string();
    }
    if let Some(sl) = llm_json.get("summary_line").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.summary_line = sl.to_string();
    }
    if let Some(arr) = llm_json.get("conclusion_lines").and_then(|v| v.as_array()) {
        for (idx, target) in out.conclusion_lines.iter_mut().enumerate() {
            if let Some(line) = arr.get(idx).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                *target = line.to_string();
            }
        }
    }
    if let Some(st) = llm_json.get("state").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.state = st.to_string();
    }
    if let Some(bl) = llm_json.get("blocker").and_then(|v| v.as_str()) {
        out.blocker = bl.to_string();
    }
    if let Some(na) = llm_json.get("next_action").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.next_action = na.to_string();
    }
    if let Some(nh) = llm_json.get("needs_human").and_then(|v| v.as_bool()) {
        out.needs_human = Some(nh);
    }
    if let Some(q) = llm_json.get("question").and_then(|v| v.as_str()) {
        out.question = q.to_string();
    }
    true
}

/// `busy` 応答の待ち理由。フロントエンドが送信待ちの理由を表示するために使う。
const BUSY_REASON_STARTING: &str = "starting";
const BUSY_REASON_PROCESS: &str = "process";
const BUSY_REASON_ORCHESTRATOR: &str = "orchestrator";
const BUSY_REASON_GOAL: &str = "goal";

fn busy_response_json(reason: &str) -> String {
    format!(
        r#"{{"status":"busy","message":"先行する作業の完了待ち","reason":"{}"}}"#,
        escape_json_str(reason)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_response_carries_reason_and_legacy_fields() {
        for reason in [
            BUSY_REASON_STARTING,
            BUSY_REASON_PROCESS,
            BUSY_REASON_ORCHESTRATOR,
            BUSY_REASON_GOAL,
        ] {
            let parsed = JsonValue::parse(&busy_response_json(reason))
                .expect("busy response must be valid JSON");
            assert_eq!(parsed.get("status").and_then(JsonValue::as_str), Some("busy"));
            assert_eq!(
                parsed.get("message").and_then(JsonValue::as_str),
                Some("先行する作業の完了待ち")
            );
            assert_eq!(parsed.get("reason").and_then(JsonValue::as_str), Some(reason));
        }
    }

    #[test]
    fn turn_complete_template_marks_unverified_when_no_test_evidence() {
        let res = build_deterministic_summarize_result(
            "turn_complete",
            "ステータス修正",
            "feat/status-fix",
            "ファイル src/App.tsx を編集しました",
            25,
            10,
            "Haiku 4.5 · low",
            "completed",
        );
        assert!(!res.conclusion_lines[0].contains("検証が完了"));
        assert!(res.conclusion_lines[0].contains("未検証"));
        assert_eq!(res.state, "ready_for_review");
        assert_eq!(res.needs_human, None);

        let no_diff = build_deterministic_summarize_result(
            "turn_complete",
            "質問ターン",
            "feat/question",
            "どちらにしますか？",
            0,
            0,
            "Haiku 4.5 · low",
            "completed",
        );
        assert_eq!(no_diff.needs_human, None);
    }

    #[test]
    fn turn_complete_template_marks_verified_when_tests_passed() {
        let res = build_deterministic_summarize_result(
            "turn_complete",
            "ステータス修正",
            "feat/status-fix",
            "bun test scripts/ -> 42 pass, 0 fail",
            25,
            10,
            "Haiku 4.5 · low",
            "completed",
        );
        assert!(res.conclusion_lines[0].contains("検証済み"));
        assert_eq!(res.state, "ready_for_review");
    }

    #[test]
    fn compress_template_does_not_claim_harness_pass_without_evidence() {
        let res = build_deterministic_summarize_result(
            "compress",
            "圧縮テスト",
            "feat/compress",
            "編集のみ実施",
            5,
            2,
            "Haiku 4.5 · low",
            "",
        );
        assert!(!res.conclusion_lines[1].contains("Harness² 検証通過"));
        assert!(res.conclusion_lines[1].contains("未検証"));
    }

    #[test]
    fn failed_turn_sets_needs_decision_and_blocker() {
        let res = build_deterministic_summarize_result(
            "turn_complete",
            "ビルド修正",
            "feat/build",
            "error: compilation failed",
            0,
            0,
            "Haiku 4.5 · low",
            "failed",
        );
        assert_eq!(res.state, "needs_decision");
        assert_eq!(res.blocker, "エラー停止");
        assert_eq!(res.needs_human, Some(true));
    }

    #[test]
    fn apply_llm_summarize_json_parses_structured_fields_and_ignores_invalid() {
        let mut res = build_deterministic_summarize_result(
            "turn_complete",
            "初期タイトル",
            "feat/init",
            "",
            10,
            2,
            "Haiku 4.5 · low",
            "completed",
        );
        assert!(!apply_llm_summarize_json("not json", &mut res));

        let raw = r#"```json
{"title":"認証方式の確認","branch_slug":"feat/auth","summary_line":"認証方式の選択待ち","conclusion_lines":["JWT案を提示","差分なし","回答待ち"],"state":"needs_decision","blocker":"返答待ち","next_action":"認証方式を回答","needs_human":true,"question":"JWTとセッションのどちらにしますか？"}
```"#;
        assert!(apply_llm_summarize_json(raw, &mut res));
        assert_eq!(res.title, "認証方式の確認");
        assert_eq!(res.state, "needs_decision");
        assert_eq!(res.blocker, "返答待ち");
        assert_eq!(res.next_action, "認証方式を回答");
        assert_eq!(res.needs_human, Some(true));
        assert_eq!(res.question, "JWTとセッションのどちらにしますか？");

        let mut res_false = build_deterministic_summarize_result(
            "turn_complete",
            "初期タイトル",
            "feat/init",
            "",
            10,
            2,
            "Haiku 4.5 · low",
            "completed",
        );
        assert!(apply_llm_summarize_json(r#"{"needs_human":false}"#, &mut res_false));
        assert_eq!(res_false.needs_human, Some(false));

        let mut res_missing = build_deterministic_summarize_result(
            "turn_complete",
            "初期タイトル",
            "feat/init",
            "",
            10,
            2,
            "Haiku 4.5 · low",
            "completed",
        );
        assert!(apply_llm_summarize_json(r#"{"summary_line":"要約のみ"}"#, &mut res_missing));
        assert_eq!(res_missing.needs_human, None);
    }

    #[test]
    fn logs_show_verified_pass_handles_boundary_cases() {
        assert!(!logs_show_verified_pass(""));
        assert!(!logs_show_verified_pass("   \n  "));
        assert!(logs_show_verified_pass("bun test scripts/ -> 42 pass, 0 fail"));
        assert!(logs_show_verified_pass("eslint: 0 errors, 2 warnings"));
        assert!(logs_show_verified_pass("test result: ok. 12 passed; 0 failed; 0 ignored"));
        assert!(!logs_show_verified_pass("bun test scripts/ -> 2 pass, 10 fail"));
        assert!(!logs_show_verified_pass("eslint: 0 errors\nbun test: 2 fail"));
        assert!(!logs_show_verified_pass("0 errors\n1 error"));
        assert!(!logs_show_verified_pass("FAIL src/foo.test.ts"));
        assert!(!logs_show_verified_pass("test result: FAILED. 10 passed; 2 failed"));
    }

    #[test]
    fn sanitize_init_title_strips_quotes_brackets_and_picks_first_line() {
        assert_eq!(
            sanitize_init_title("\n  「セッションタイトル生成」  \n補足説明です"),
            Some("セッションタイトル生成".to_string())
        );
        assert_eq!(
            sanitize_init_title("`\"(  初回  タイトル   整形  )\"`"),
            Some("初回 タイトル 整形".to_string())
        );
    }

    #[test]
    fn sanitize_init_title_truncates_to_32_chars_and_rejects_empty() {
        let long = "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめも";
        let Some(sanitized) = sanitize_init_title(long) else {
            panic!("expected truncated title");
        };
        assert_eq!(sanitized.chars().count(), 32);
        assert_eq!(sanitize_init_title("  \n 「」  ` ` \n "), None);
    }

    #[test]
    fn sanitize_init_title_rejects_json_array_and_code_fence() {
        assert_eq!(sanitize_init_title(r#"{"title":"テスト"}"#), None);
        assert_eq!(sanitize_init_title(r#"  ["タイトル"]"#), None);
        assert_eq!(sanitize_init_title("```json\n{\"title\":\"テスト\"}\n```"), None);
        assert_eq!(sanitize_init_title("```\nタイトル\n```"), None);
    }
}
