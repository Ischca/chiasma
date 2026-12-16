use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::{
    context_spine::EpicSharedBoardRecord,
    harness2::HarnessComponentKind,
    json::{escape_json_str, JsonObjectBuilder, JsonValue},
    lock_or_recover,
    mcp::{AgentCapabilityEntry, KanbanMcpServer},
    models::{AgentKind, StructuredSessionEvent, WorktreeInfo},
    worktree::WorktreeManager,
};

struct ResolvedVerifyTarget {
    session_id: String,
    title: String,
    branch: String,
    worktree_path: String,
    repo_root: Option<String>,
}

fn non_empty_trimmed(val: Option<&JsonValue>) -> Option<&str> {
    val.and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_session_worktree_hint_from_entry(
    entry: &JsonValue,
) -> (Option<String>, Option<String>, Option<String>) {
    let wt_path = non_empty_trimmed(entry.get("worktreePath"))
        .filter(|p| *p != ".")
        .map(str::to_string);
    let branch = non_empty_trimmed(entry.get("worktreeBranch")).map(str::to_string);
    let title = non_empty_trimmed(entry.get("title")).map(str::to_string);
    (wt_path, branch, title)
}

fn find_workspace_session_worktree_hint(
    state: &DesktopAppState,
    session_id: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    let io_guard = lock_or_recover(&state.state_io_lock);
    let repo = state.current_repo_path();
    let Ok(Some((_, parsed))) = state.read_workspace_state_for_repo_cached(&io_guard, &repo) else {
        return (None, None, None);
    };
    let matches_id = |v: &JsonValue| v.get("id").and_then(JsonValue::as_str) == Some(session_id);
    if let Some(entry) = parsed
        .get("quickSessions")
        .and_then(JsonValue::as_array)
        .and_then(|list| list.iter().find(|v| matches_id(v)))
    {
        return extract_session_worktree_hint_from_entry(entry);
    }
    if let Some(epics) = parsed.get("epics").and_then(JsonValue::as_array) {
        for epic in epics {
            for key in ["items", "subItems"] {
                if let Some(entry) = epic
                    .get(key)
                    .and_then(JsonValue::as_array)
                    .and_then(|list| list.iter().find(|v| matches_id(v)))
                {
                    return extract_session_worktree_hint_from_entry(entry);
                }
            }
        }
    }
    (None, None, None)
}

fn resolve_session_worktree_hint(
    state: &DesktopAppState,
    session_id: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    let runner_cwd = state.runner.snapshot(session_id).and_then(|snap| {
        snap.events.iter().rev().find_map(|ev| match ev {
            StructuredSessionEvent::SystemInit { cwd, .. } if !cwd.trim().is_empty() => {
                Some(cwd.trim().to_string())
            }
            _ => None,
        })
    });
    let (ws_path, ws_branch, ws_title) = find_workspace_session_worktree_hint(state, session_id);
    let (board_path, board_branch, board_title) = {
        let board = lock_or_recover(&state.board);
        board
            .cards
            .iter()
            .find(|c| c.id == session_id)
            .map(|card| {
                let title = (!card.title.trim().is_empty()).then(|| card.title.clone());
                let (wt_path, wt_branch) = card
                    .worktree
                    .as_ref()
                    .filter(|wt| {
                        let p = wt.path.trim();
                        !p.is_empty() && p != "."
                    })
                    .map(|wt| {
                        (
                            Some(wt.path.trim().to_string()),
                            (!wt.branch.trim().is_empty()).then(|| wt.branch.trim().to_string()),
                        )
                    })
                    .unwrap_or((None, None));
                (wt_path, wt_branch, title)
            })
            .unwrap_or((None, None, None))
    };
    (
        runner_cwd.or(ws_path).or(board_path),
        ws_branch.or(board_branch),
        ws_title.or(board_title),
    )
}

fn inspect_worktree_exact_path(mgr: &WorktreeManager, wt_path: &str) -> Option<WorktreeInfo> {
    let req_canon = std::fs::canonicalize(wt_path).ok();
    mgr.inspect_worktree_by_branch_or_path(wt_path)
        .filter(|w| {
            w.path == wt_path
                || req_canon
                    .as_ref()
                    .and_then(|rc| std::fs::canonicalize(&w.path).ok().map(|wc| wc == *rc))
                    .unwrap_or(false)
        })
}

fn session_origin_repo_path(state: &DesktopAppState, session_id: Option<&str>) -> Option<String> {
    let sid = session_id?;
    let origins = lock_or_recover(&state.session_project_origins);
    origins
        .get(sid)
        .map(|o| o.repo_path.trim().to_string())
        .filter(|p| !p.is_empty())
}

fn inspect_worktree_for_path(
    state: &DesktopAppState,
    wt_path: &str,
    session_id: Option<&str>,
) -> Option<(WorktreeInfo, Option<String>)> {
    let active_mgr = state.current_worktree_mgr();
    if let Some(wt) = inspect_worktree_exact_path(&active_mgr, wt_path) {
        return Some((wt, None));
    }
    if let Some(origin_repo) = session_origin_repo_path(state, session_id) {
        let origin_mgr = state.worktree_mgr_for_repo(Some(&origin_repo));
        if let Some(wt) = inspect_worktree_exact_path(&origin_mgr, wt_path) {
            return Some((wt, Some(origin_repo)));
        }
    }
    if std::path::Path::new(wt_path).is_dir() {
        let candidate_root = crate::projects::resolve_project_repo_root(wt_path);
        if !candidate_root.is_empty() && candidate_root != state.current_repo_path() {
            let candidate_mgr = state.worktree_mgr_for_repo(Some(&candidate_root));
            if let Some(wt) = inspect_worktree_exact_path(&candidate_mgr, wt_path) {
                return Some((wt, Some(candidate_root)));
            }
        }
    }
    None
}

fn inspect_worktree_for_branch(
    state: &DesktopAppState,
    branch: &str,
    session_id: Option<&str>,
) -> Option<(WorktreeInfo, Option<String>)> {
    let active_mgr = state.current_worktree_mgr();
    if let Some(wt) = active_mgr.inspect_worktree_by_branch_or_path(branch) {
        return Some((wt, None));
    }
    if let Some(origin_repo) = session_origin_repo_path(state, session_id) {
        let origin_mgr = state.worktree_mgr_for_repo(Some(&origin_repo));
        if let Some(wt) = origin_mgr.inspect_worktree_by_branch_or_path(branch) {
            return Some((wt, Some(origin_repo)));
        }
    }
    None
}

fn resolve_verify_worktree_target(
    state: &DesktopAppState,
    parsed: &JsonValue,
) -> Result<ResolvedVerifyTarget, String> {
    let req_session_id = non_empty_trimmed(parsed.get("session_id"));
    let req_title = non_empty_trimmed(parsed.get("title"));
    let req_branch = non_empty_trimmed(parsed.get("branch"));
    let req_worktree_path =
        non_empty_trimmed(parsed.get("worktree_path").or_else(|| parsed.get("path")));
    let session_hint = req_session_id.map(|sid| resolve_session_worktree_hint(state, sid));
    let hint_title = session_hint.as_ref().and_then(|(_, _, t)| t.as_deref());
    let resolved_session_id = req_session_id.unwrap_or("sess-verify").to_string();
    let resolved_title = req_title.or(hint_title).unwrap_or("Session").to_string();

    if let Some(wt_path) = req_worktree_path {
        let Some((wt, repo_root)) = inspect_worktree_for_path(state, wt_path, req_session_id)
        else {
            return Err(format!(
                "Cannot resolve target worktree for worktree_path '{}': directory does not belong to an active Git worktree",
                wt_path
            ));
        };
        return Ok(ResolvedVerifyTarget {
            session_id: resolved_session_id,
            title: resolved_title,
            branch: wt.branch,
            worktree_path: wt.path,
            repo_root,
        });
    }

    if let Some(branch) = req_branch {
        if let Some((wt, repo_root)) = inspect_worktree_for_branch(state, branch, req_session_id) {
            return Ok(ResolvedVerifyTarget {
                session_id: resolved_session_id,
                title: resolved_title,
                branch: wt.branch,
                worktree_path: wt.path,
                repo_root,
            });
        }
        return Ok(ResolvedVerifyTarget {
            session_id: resolved_session_id,
            title: resolved_title,
            branch: branch.to_string(),
            worktree_path: String::new(),
            repo_root: None,
        });
    }

    let Some(sid) = req_session_id else {
        return Err(
            "Cannot resolve target worktree: pass worktree_path or branch, or invoke from a Chiasma session with CHIASMA_WORKTREE_PATH / CHIASMA_SESSION_ID set"
                .to_string(),
        );
    };
    let (hint_path, hint_branch, _) = session_hint.unwrap_or((None, None, None));
    let resolved = hint_path
        .as_deref()
        .and_then(|p| inspect_worktree_for_path(state, p, Some(sid)))
        .or_else(|| {
            hint_branch
                .as_deref()
                .and_then(|b| inspect_worktree_for_branch(state, b, Some(sid)))
        });
    let Some((wt, repo_root)) = resolved else {
        return Err(format!(
            "Cannot resolve target worktree for session '{}': pass worktree_path or branch explicitly, or ensure the session has an active Git worktree",
            sid
        ));
    };
    Ok(ResolvedVerifyTarget {
        session_id: resolved_session_id,
        title: resolved_title,
        branch: wt.branch,
        worktree_path: wt.path,
        repo_root,
    })
}

fn percent_encode_query_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

fn resolve_mcp_epic_id(state: &DesktopAppState, args: &JsonValue) -> Option<String> {
    let explicit = args
        .get("epic_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(eid) = explicit {
        return Some(eid.to_string());
    }
    let sid = args
        .get("session_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(
        state
            .resolve_linked_epic_id(sid)
            .unwrap_or_else(|| sid.to_string()),
    )
}

fn inject_epic_id_into_args(args: &JsonValue, epic_id: &str) -> String {
    let mut cloned = match args {
        JsonValue::Object(_) => args.clone(),
        _ => JsonValue::Object(std::collections::BTreeMap::new()),
    };
    if let JsonValue::Object(ref mut map) = cloned {
        map.insert("epic_id".to_string(), JsonValue::Str(epic_id.to_string()));
    }
    cloned.to_json_string()
}

fn build_context_brief_json(state: &DesktopAppState, args: &JsonValue) -> String {
    let session_id = args
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let epic_id = resolve_mcp_epic_id(state, args).unwrap_or_default();
    let project_id = args
        .get("project_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| state.active_project_id());
    let wt_arg = args
        .get("worktree_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let mgr = state.current_worktree_mgr();
    let (_, _, base_branch) = mgr.detect_git_metadata();
    let wt_target = if wt_arg.is_empty() {
        state.current_repo_path()
    } else {
        wt_arg.clone()
    };
    let wt_info = mgr.inspect_worktree_by_branch_or_path(&wt_target);
    let branch = wt_info
        .as_ref()
        .map(|w| w.branch.clone())
        .unwrap_or_else(|| base_branch.clone());
    let wt_path = wt_info
        .as_ref()
        .map(|w| w.path.clone())
        .unwrap_or(wt_target);
    let additions = wt_info.as_ref().map(|w| w.additions).unwrap_or(0);
    let deletions = wt_info.as_ref().map(|w| w.deletions).unwrap_or(0);
    let modified_count = wt_info
        .as_ref()
        .map(|w| w.modified_files.len())
        .unwrap_or(0);

    let fast_script = agent_kanban_core::harness2::HarnessProfile::detect_fast_script(
        std::path::Path::new(&wt_path),
    );
    let full_script = {
        let profile = lock_or_recover(&state.harness_profile);
        profile
            .get_component(&HarnessComponentKind::Scripts)
            .map(|c| c.content.clone())
            .unwrap_or_else(|| "git diff --check".to_string())
    };

    let (epic_rev, epic_intent, epic_entries_json) = {
        let spine = lock_or_recover(&state.context_spine);
        if let Some(board) = spine.epics.get(&epic_id) {
            let entries: Vec<JsonValue> = board
                .entries
                .iter()
                .take(16)
                .map(|e| e.to_json_value())
                .collect();
            (
                board.rev,
                board.intent.clone(),
                JsonValue::Array(entries).to_json_string(),
            )
        } else {
            (0, String::new(), "[]".to_string())
        }
    };
    let turn_seq = {
        let spine = lock_or_recover(&state.context_spine);
        spine
            .sessions
            .get(&session_id)
            .map(|l| l.seq)
            .unwrap_or(0)
    };

    format!(
        r#"{{"status":"ok","sessionId":"{}","epicId":"{}","projectId":"{}","branch":"{}","baseBranch":"{}","worktreePath":"{}","additions":{},"deletions":{},"modifiedFileCount":{},"turnSeq":{},"epicBoardRev":{},"epicIntent":"{}","epicEntries":{},"verification":{{"fast":"{}","full":"{}"}}}}"#,
        escape_json_str(&session_id),
        escape_json_str(&epic_id),
        escape_json_str(&project_id),
        escape_json_str(&branch),
        escape_json_str(&base_branch),
        escape_json_str(&wt_path),
        additions,
        deletions,
        modified_count,
        turn_seq,
        epic_rev,
        escape_json_str(&epic_intent),
        epic_entries_json,
        escape_json_str(&fast_script),
        escape_json_str(&full_script),
    )
}

fn build_board_mutations_json(state: &DesktopAppState, since_rev: u64) -> String {
    let (current_rev, items) = {
        let guard = lock_or_recover(&state.mcp_board_mutations);
        let list: Vec<JsonValue> = guard
            .1
            .iter()
            .filter(|m| m.rev > since_rev)
            .map(|m| match &m.kind {
                crate::McpBoardMutationKind::MoveCard { card_id, column } => {
                    JsonObjectBuilder::new()
                        .num_u64("rev", m.rev)
                        .str("kind", "move_card")
                        .str("cardId", card_id)
                        .str("column", column)
                        .build()
                }
                crate::McpBoardMutationKind::ToggleSubtask {
                    card_id,
                    subtask_id,
                    completed,
                } => JsonObjectBuilder::new()
                    .num_u64("rev", m.rev)
                    .str("kind", "toggle_subtask")
                    .str("cardId", card_id)
                    .str("subtaskId", subtask_id)
                    .bool_val("completed", *completed)
                    .build(),
                crate::McpBoardMutationKind::SpawnedSubagent {
                    session_id,
                    parent_session_id,
                    title,
                    prompt,
                    agent,
                    model,
                    branch,
                    worktree_path,
                } => JsonObjectBuilder::new()
                    .num_u64("rev", m.rev)
                    .str("kind", "spawned_subagent")
                    .str("sessionId", session_id)
                    .str("parentSessionId", parent_session_id)
                    .str("title", title)
                    .str("prompt", prompt)
                    .str("agent", agent)
                    .str("model", model)
                    .str("branch", branch)
                    .str("worktreePath", worktree_path)
                    .build(),
                crate::McpBoardMutationKind::SessionLink(change) => change.to_mutation_json(m.rev),
                crate::McpBoardMutationKind::SessionProposal(p) => p.to_mutation_json(m.rev),
                crate::McpBoardMutationKind::ChiaActivityUpdated { phase } => JsonObjectBuilder::new()
                    .num_u64("rev", m.rev)
                    .str("kind", "chia_activity_updated")
                    .str("phase", phase)
                    .build(),
            })
            .collect();
        (guard.0, list)
    };
    JsonObjectBuilder::new()
        .str("status", "ok")
        .num_u64("rev", current_rev)
        .val("mutations", JsonValue::Array(items))
        .build_string()
}

/// Links a PR created through `gh_pr_create` to the calling session and reports the outcome in
/// the tool result. The PR creation result is returned unchanged when there is nothing to link.
fn attach_pr_session_link(state: &DesktopAppState, args: &JsonValue, result_json: String) -> String {
    let Ok(mut parsed) = JsonValue::parse(&result_json) else {
        return result_json;
    };
    let number = parsed.get("number").and_then(JsonValue::as_u64).filter(|n| *n > 0);
    let session_id = args
        .get("session_id")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (true, Some(number), Some(session_id)) = (
        parsed.get("status").and_then(JsonValue::as_str) == Some("ok"),
        number,
        session_id,
    ) else {
        return result_json;
    };
    let url = parsed.get("url").and_then(JsonValue::as_str).unwrap_or_default().to_string();
    let title = args.get("title").and_then(JsonValue::as_str).unwrap_or_default();
    let outcome = state.auto_link_created_pr(session_id, number, &url, title);
    if let Some(map) = parsed.as_object_mut() {
        map.insert("sessionLink".to_string(), JsonValue::Str(outcome));
    }
    parsed.to_json_string()
}

fn record_kanban_mcp_mutation(
    state: &DesktopAppState,
    tool: &str,
    args: &JsonValue,
    result_json: &str,
) {
    if !matches!(tool, "kanban_move_card" | "kanban_toggle_subtask") {
        return;
    }
    let Ok(parsed) = JsonValue::parse(result_json) else {
        return;
    };
    if parsed.get("status").and_then(JsonValue::as_str) != Some("ok") {
        return;
    }
    let card_id = parsed
        .get("card_id")
        .or_else(|| args.get("card_id"))
        .or_else(|| args.get("session_id"))
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_string();
    if card_id.is_empty() {
        return;
    }
    if tool == "kanban_move_card" {
        let column = parsed
            .get("new_column")
            .or_else(|| args.get("target_column"))
            .and_then(JsonValue::as_str)
            .unwrap_or("in_progress")
            .to_string();
        state.record_mcp_board_mutation(crate::McpBoardMutationKind::MoveCard { card_id, column });
    } else {
        let subtask_id = parsed
            .get("subtask_id")
            .or_else(|| args.get("subtask_id"))
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_string();
        let completed = parsed
            .get("completed")
            .or_else(|| args.get("completed"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(true);
        state.record_mcp_board_mutation(crate::McpBoardMutationKind::ToggleSubtask {
            card_id,
            subtask_id,
            completed,
        });
    }
}

impl LocalBridgeServer {
    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub(super) fn route_harness(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("POST", "/mcp") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let tool = parsed
                    .get("tool")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let args = parsed.get("arguments").cloned().unwrap_or(JsonValue::Null);
                let is_tool_enabled = |cap_id: &str| -> bool {
                    lock_or_recover(&state.tool_registry).is_enabled(cap_id)
                };
                match tool {
                    "kanban_spawn_subagent" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"kanban_spawn_subagent"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/subagent/spawn", &args.to_json_string())
                    }
                    "chiasma_plan_tasks" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_plan_tasks"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/orchestrator/tasks", &args.to_json_string())
                    }
                    "chiasma_update_task" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_update_task"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/orchestrator/tasks/update", &args.to_json_string())
                    }
                    "chiasma_epic_read" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_epic_read"}"#.to_string());
                        }
                        let Some(epic_id) = resolve_mcp_epic_id(state, &args) else {
                            return Some(r#"{"status":"error","error":"missing epic_id"}"#.to_string());
                        };
                        let since_rev = args.get("since_rev").and_then(|v| v.as_u64()).unwrap_or(0);
                        let target = format!(
                            "/api/epic/board?epic_id={}&since_rev={}",
                            percent_encode_query_component(&epic_id),
                            since_rev
                        );
                        Self::route_request(state, "GET", &target, "")
                    }
                    "chiasma_epic_upsert" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_epic_upsert"}"#.to_string());
                        }
                        let Some(epic_id) = resolve_mcp_epic_id(state, &args) else {
                            return Some(r#"{"status":"error","error":"missing epic_id"}"#.to_string());
                        };
                        let payload = inject_epic_id_into_args(&args, &epic_id);
                        Self::route_request(state, "POST", "/api/epic/board/upsert", &payload)
                    }
                    "chiasma_session_links_read"
                    | "chiasma_session_link_add"
                    | "chiasma_session_link_remove" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(
                                JsonObjectBuilder::new()
                                    .str("status", "error")
                                    .str("error", "capability 'kanban_mcp' is opted out")
                                    .str("tool", tool)
                                    .build_string(),
                            );
                        }
                        state.call_session_link_tool(tool, &args)
                    }
                    "chiasma_session_propose" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(
                                JsonObjectBuilder::new()
                                    .str("status", "error")
                                    .str("error", "capability 'kanban_mcp' is opted out")
                                    .str("tool", tool)
                                    .build_string(),
                            );
                        }
                        state.call_session_propose_tool(&args)
                    }
                    "chiasma_context_brief" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_context_brief"}"#.to_string());
                        }
                        build_context_brief_json(state, &args)
                    }
                    "chiasma_worktree_status" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_worktree_status"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/worktree/status", &args.to_json_string())
                    }
                    "chiasma_read_terminal_output" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_read_terminal_output"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/pty/read-output", &args.to_json_string())
                    }
                    "chiasma_read_browser_console" => {
                        if !is_tool_enabled("browser_use") {
                            return Some(r#"{"status":"error","error":"capability 'browser_use' is opted out","tool":"chiasma_read_browser_console"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/browser/console", &args.to_json_string())
                    }
                    "chiasma_project_read" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_project_read"}"#.to_string());
                        }
                        let req_pid = args.get("project_id").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let req_key = args.get("knowledge_key").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let registry = lock_or_recover(&state.project_registry);
                        let target_id = if req_pid.is_empty() {
                            registry.active_project_id.as_str()
                        } else {
                            req_pid
                        };
                        let Some(proj) = registry.find_by_id(target_id) else {
                            return Some(r#"{"status":"error","error":"project not found"}"#.to_string());
                        };
                        let knowledge_items: Vec<JsonValue> = proj
                            .knowledge
                            .iter()
                            .filter(|k| req_key.is_empty() || k.key == req_key)
                            .map(|k| k.to_json_value())
                            .collect();
                        format!(
                            r#"{{"status":"ok","projectId":"{}","spaceId":"{}","name":"{}","instructions":"{}","linkedRepos":{},"knowledge":{}}}"#,
                            escape_json_str(&proj.id),
                            escape_json_str(&proj.space_id),
                            escape_json_str(&proj.name),
                            escape_json_str(&proj.instructions),
                            JsonValue::Array(proj.all_repos().into_iter().map(JsonValue::Str).collect()).to_json_string(),
                            JsonValue::Array(knowledge_items).to_json_string()
                        )
                    }
                    "chiasma_project_knowledge_upsert" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_project_knowledge_upsert"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/projects/knowledge/upsert", &args.to_json_string())
                    }
                    "chiasma_emit_a2ui" => {
                        let surface_id = args
                            .get("surface_id")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or("surface-1");
                        let root = args
                            .get("root")
                            .and_then(|v| v.as_str())
                            .unwrap_or("root");
                        let components_json = args
                            .get("components")
                            .map(JsonValue::to_json_string)
                            .unwrap_or_else(|| "[]".to_string());
                        let data_model_json = args
                            .get("data_model")
                            .map(JsonValue::to_json_string)
                            .unwrap_or_else(|| "{}".to_string());
                        format!(
                            r#"{{"status":"ok","tool":"chiasma_emit_a2ui","surface":{{"surfaceId":"{}","root":"{}","components":{},"dataModel":{}}}}}"#,
                            escape_json_str(surface_id),
                            escape_json_str(root),
                            components_json,
                            data_model_json
                        )
                    }
                    "chiasma_read_turn_context" => {
                        if !is_tool_enabled("kanban_mcp") {
                            return Some(r#"{"status":"error","error":"capability 'kanban_mcp' is opted out","tool":"chiasma_read_turn_context"}"#.to_string());
                        }
                        let session_id = args
                            .get("session_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .trim();
                        if session_id.is_empty() {
                            return Some(r#"{"status":"error","error":"missing session_id"}"#.to_string());
                        }
                        let seq_from = args.get("seq_from").and_then(|v| v.as_u64()).unwrap_or(0);
                        let seq_to = args.get("seq_to").and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
                        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).min(100) as usize;
                        let ledger_json = {
                            let spine = lock_or_recover(&state.context_spine);
                            if let Some(ledger) = spine.sessions.get(session_id) {
                                let digests: Vec<JsonValue> = ledger
                                    .digests
                                    .iter()
                                    .filter(|d| d.seq >= seq_from && d.seq <= seq_to)
                                    .take(limit)
                                    .map(|d| d.to_json_value())
                                    .collect();
                                format!(
                                    r#"{{"seq":{},"rolling_checkpoint":"{}","digests":{}}}"#,
                                    ledger.seq,
                                    escape_json_str(&ledger.rolling_checkpoint),
                                    JsonValue::Array(digests).to_json_string()
                                )
                            } else {
                                r#"{"seq":0,"rolling_checkpoint":"","digests":[]}"#.to_string()
                            }
                        };
                        let raw_tail: Vec<String> = state
                            .runner
                            .snapshot(session_id)
                            .map(|snap| {
                                snap.raw_lines
                                    .into_iter()
                                    .rev()
                                    .take(limit)
                                    .collect::<Vec<_>>()
                                    .into_iter()
                                    .rev()
                                    .map(|l| format!("\"{}\"", escape_json_str(&l)))
                                    .collect()
                            })
                            .unwrap_or_default();
                        format!(
                            r#"{{"status":"ok","session_id":"{}","ledger":{},"raw_tail":[{}]}}"#,
                            escape_json_str(session_id),
                            ledger_json,
                            raw_tail.join(",")
                        )
                    }
                    "gh_issue_sync" => {
                        if !is_tool_enabled("github_workflow") {
                            return Some(r#"{"status":"error","error":"capability 'github_workflow' is opted out","tool":"gh_issue_sync"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/github/sync", "{}")
                    }
                    "gh_pr_checks" => {
                        if !is_tool_enabled("github_workflow") {
                            return Some(r#"{"status":"error","error":"capability 'github_workflow' is opted out","tool":"gh_pr_checks"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/github/pr-checks", &args.to_json_string())
                    }
                    "gh_pr_create" => {
                        if !is_tool_enabled("github_workflow") {
                            return Some(r#"{"status":"error","error":"capability 'github_workflow' is opted out","tool":"gh_pr_create"}"#.to_string());
                        }
                        let res = Self::route_request(state, "POST", "/api/worktree/create-pr", &args.to_json_string());
                        attach_pr_session_link(state, &args, res)
                    }
                    "harness_verify_worktree" => {
                        if !is_tool_enabled("harness_verifier") {
                            return Some(r#"{"status":"error","error":"capability 'harness_verifier' is opted out","tool":"harness_verify_worktree"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/harness/verify-worktree", &args.to_json_string())
                    }
                    "harness_record_lesson" => {
                        if !is_tool_enabled("harness_verifier") {
                            return Some(r#"{"status":"error","error":"capability 'harness_verifier' is opted out","tool":"harness_record_lesson"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/harness/reflect", &args.to_json_string())
                    }
                    "skill_browser_use_navigate" => {
                        if !is_tool_enabled("browser_use") {
                            return Some(r#"{"status":"error","error":"capability 'browser_use' is opted out","tool":"skill_browser_use_navigate"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/browser/navigate", &args.to_json_string())
                    }
                    "skill_browser_use_act" => {
                        if !is_tool_enabled("browser_use") {
                            return Some(r#"{"status":"error","error":"capability 'browser_use' is opted out","tool":"skill_browser_use_act"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/browser/action", &args.to_json_string())
                    }
                    "skill_computer_use_inspect" => {
                        if !is_tool_enabled("computer_use") {
                            return Some(r#"{"status":"error","error":"capability 'computer_use' is opted out","tool":"skill_computer_use_inspect"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/computer/state", "{}")
                    }
                    "skill_computer_use_act" => {
                        if !is_tool_enabled("computer_use") {
                            return Some(r#"{"status":"error","error":"capability 'computer_use' is opted out","tool":"skill_computer_use_act"}"#.to_string());
                        }
                        Self::route_request(state, "POST", "/api/computer/action", &args.to_json_string())
                    }
                    _ => {
                        let out = {
                            let mut board = lock_or_recover(&state.board);
                            let reg = lock_or_recover(&state.tool_registry);
                            KanbanMcpServer::handle_tool_call_with_registry(
                                &mut board,
                                Some(&*reg),
                                tool,
                                &args,
                            )
                        };
                        record_kanban_mcp_mutation(state, tool, &args, &out);
                        out
                    }
                }
            }
            ("GET", "/api/tools/registry") => {
                if let Ok(mut reg) = state.tool_registry.lock() {
                    reg.rescan_workspace_skills(&state.current_repo_path());
                }
                Self::build_tool_registry_json(state)
            }
            ("POST", "/api/tools/toggle") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                let enabled = parsed.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                if let Ok(mut reg) = state.tool_registry.lock() {
                    let _ = reg.set_enabled(id, enabled);
                }
                state.persist_repo_tiers();
                Self::build_tool_registry_json(state)
            }
            ("POST", "/api/tools/register") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let raw_id = parsed.get("id").and_then(|v| v.as_str()).unwrap_or_default().trim();
                let name = parsed
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Custom Tool")
                    .trim()
                    .to_string();
                let category = parsed
                    .get("category")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mcp_server")
                    .to_string();
                let description = parsed
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let source = parsed
                    .get("source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("custom")
                    .to_string();
                let tools = parsed
                    .get("tools")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| t.as_str().map(|s| s.to_string()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let mcp_server_key = parsed
                    .get("mcpServerKey")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let mcp_command = parsed
                    .get("mcpCommand")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let mcp_args = parsed
                    .get("mcpArgs")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| t.as_str().map(|s| s.to_string()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let skill_path = parsed
                    .get("skillPath")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let mcp_url = parsed
                    .get("mcpUrl")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let mut mcp_env_map = std::collections::BTreeMap::new();
                if let Some(env_val) = parsed.get("mcpEnv") {
                    if let Some(env_obj) = env_val.as_object() {
                        for (k, v) in env_obj {
                            if let Some(s) = v.as_str() {
                                mcp_env_map.insert(k.clone(), s.to_string());
                            }
                        }
                    } else if let Some(env_str) = env_val.as_str() {
                        for line in env_str.lines() {
                            if let Some((k, v)) = line.split_once('=') {
                                let key = k.trim();
                                let val = v.trim().trim_matches('"').trim_matches('\'');
                                if !key.is_empty() {
                                    mcp_env_map.insert(key.to_string(), val.to_string());
                                }
                            }
                        }
                    }
                }
                let id = if raw_id.is_empty() {
                    format!(
                        "custom:{}",
                        name.to_lowercase()
                            .chars()
                            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                            .collect::<String>()
                    )
                } else {
                    raw_id.to_string()
                };

                if let Ok(mut reg) = state.tool_registry.lock() {
                    if let Some(ref key) = mcp_server_key {
                        let is_remote = mcp_url.is_some()
                            || mcp_command
                                .as_deref()
                                .map(|c| c.starts_with("http://") || c.starts_with("https://"))
                                .unwrap_or(false);
                        reg.mcp_extra.insert(
                            key.clone(),
                            agent_kanban_core::mcp::McpServerExtraConfig {
                                env: mcp_env_map,
                                url: mcp_url.clone(),
                                transport_type: Some(if is_remote {
                                    "http".to_string()
                                } else {
                                    "stdio".to_string()
                                }),
                            },
                        );
                    }
                    reg.upsert_custom_entry(AgentCapabilityEntry {
                        id,
                        name,
                        category,
                        description,
                        enabled: true,
                        default_enabled: true,
                        source,
                        tools,
                        mcp_server_key,
                        mcp_command: mcp_command.or(mcp_url),
                        mcp_args,
                        skill_path,
                        settings_tab: None,
                        removable: true,
                    });
                }
                state.persist_repo_tiers();
                Self::build_tool_registry_json(state)
            }
            ("POST", "/api/tools/remove") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                if let Ok(mut reg) = state.tool_registry.lock() {
                    let _ = reg.remove_custom_entry(id);
                }
                state.persist_repo_tiers();
                Self::build_tool_registry_json(state)
            }
            ("GET", "/api/harness/state") => Self::build_harness_state_json(state),
            ("POST", "/api/harness/propose-probe-compose") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let task_id = parsed
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("task-ppc");
                let task_title = parsed
                    .get("task_title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Target Task");
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main");

                let ppc = state.run_harness_propose_probe_compose(task_id, task_title, base_branch);
                Self::serialize_ppc_result_json(&ppc)
            }
            ("POST", "/api/harness/ppc-start") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let task_id = parsed
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("task-ppc");
                let task_title = parsed
                    .get("task_title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Target Task");
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main");
                let prepared = state.start_ppc_parallel_run(task_id, task_title, base_branch);
                let cands_json: Vec<String> = prepared
                    .candidates
                    .iter()
                    .map(|c| {
                        let agent_slug = match c.agent {
                            AgentKind::ClaudeCode => "claude_code",
                            AgentKind::Codex => "codex",
                            AgentKind::Antigravity | AgentKind::Custom(_) => "antigravity",
                        };
                        format!(
                            r#"{{"candidateId":"{}","label":"{}","agent":"{}","mutatedComponent":"{}","proposedMutation":"{}","worktreeBranch":"{}","worktreePath":"{}","prompt":"{}"}}"#,
                            escape_json_str(&c.candidate_id),
                            escape_json_str(&c.label),
                            agent_slug,
                            escape_json_str(c.mutated_component.as_slug()),
                            escape_json_str(&c.proposed_mutation),
                            escape_json_str(&c.worktree_branch),
                            escape_json_str(&c.worktree_path),
                            escape_json_str(&c.prompt)
                        )
                    })
                    .collect();
                format!(
                    r#"{{"status":"ok","runId":"{}","taskTitle":"{}","candidates":[{}]}}"#,
                    escape_json_str(&prepared.run_id),
                    escape_json_str(&prepared.task_title),
                    cands_json.join(",")
                )
            }
            ("POST", "/api/harness/ppc-evaluate") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let run_id = parsed
                    .get("run_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ppc-run");
                let task_title = parsed
                    .get("task_title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Target Task");
                let cleanup_loser = parsed
                    .get("cleanup_loser")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let cands_input: Vec<(
                    String,
                    String,
                    AgentKind,
                    agent_kanban_core::harness2::HarnessComponentKind,
                    String,
                    String,
                    String,
                )> = parsed
                    .get("candidates")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .enumerate()
                            .map(|(idx, item)| {
                                let cid = item
                                    .get("candidate_id")
                                    .or_else(|| item.get("candidateId"))
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("probe-{}", idx + 1));
                                let label = item
                                    .get("label")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(&cid)
                                    .to_string();
                                let agent = match item
                                    .get("agent")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("codex")
                                {
                                    "claude_code" => AgentKind::ClaudeCode,
                                    "antigravity" => AgentKind::Antigravity,
                                    _ => AgentKind::Codex,
                                };
                                let comp_slug = item
                                    .get("mutated_component")
                                    .or_else(|| item.get("mutatedComponent"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("skills");
                                let comp =
                                    agent_kanban_core::harness2::HarnessComponentKind::from_slug(
                                        comp_slug,
                                    )
                                    .unwrap_or(
                                        agent_kanban_core::harness2::HarnessComponentKind::Skills,
                                    );
                                let mutation = item
                                    .get("proposed_mutation")
                                    .or_else(|| item.get("proposedMutation"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let branch = item
                                    .get("worktree_branch")
                                    .or_else(|| item.get("worktreeBranch"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("main")
                                    .to_string();
                                let wt_path = item
                                    .get("worktree_path")
                                    .or_else(|| item.get("worktreePath"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                (cid, label, agent, comp, mutation, branch, wt_path)
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let ppc = state.evaluate_ppc_run(run_id, task_title, &cands_input, cleanup_loser);
                Self::serialize_ppc_result_json(&ppc)
            }
            ("POST", "/api/harness/reflect") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let mut component = parsed
                    .get("component")
                    .and_then(|v| v.as_str())
                    .unwrap_or("memory")
                    .to_string();
                let trigger_source = parsed
                    .get("trigger_source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("decision_choice");
                let mut summary = parsed
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("人間の意思決定から抽出")
                    .to_string();
                let mut patch_rule = parsed
                    .get("patch_rule")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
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

                if trigger_source == "delta_reflection" && !patch_rule.is_empty() {
                    let repo_dir = state.current_repo_path();
                    let mut distilled = false;
                    if !cfg!(test) {
                        let llm_prompt = format!(
                            "以下の開発者の修正指示から、今後の全セッションで再利用できる簡潔なコーディング規約・ガードレールを1行のJSONのみで抽出してください（説明不要）。\nスキーマ: {{\"component\":\"guardrailsまたはmemoryまたはskills\",\"summary\":\"20文字以内の要約\",\"patch_rule\":\"45文字以内の一般化されたルール文\"}}\n開発者の指示: {}",
                            patch_rule
                        );
                        if let Some(raw_out) =
                            state.invoke_cli_llm_oneshot(model_id, effort, &llm_prompt, &repo_dir)
                        {
                            let json_slice = if let (Some(s), Some(e)) =
                                (raw_out.find('{'), raw_out.rfind('}'))
                            {
                                &raw_out[s..=e]
                            } else {
                                raw_out.as_str()
                            };
                            if let Ok(j) = JsonValue::parse(json_slice) {
                                if let Some(c) = j
                                    .get("component")
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                {
                                    component = c.to_string();
                                }
                                if let Some(sm) = j
                                    .get("summary")
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                {
                                    summary = sm.to_string();
                                }
                                if let Some(pr) = j
                                    .get("patch_rule")
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                {
                                    patch_rule = pr.to_string();
                                    distilled = true;
                                }
                            }
                        }
                    }
                    if !distilled {
                        for (suf, rep) in [
                            ("してください", "を徹底する"),
                            ("ないでください", "ない"),
                            ("ようにして", "ように統一する"),
                            ("にしてください", "に統一する"),
                            ("直して", "修正方針を適用する"),
                        ] {
                            if patch_rule.ends_with(suf) {
                                patch_rule = format!(
                                    "{}{}",
                                    &patch_rule[..patch_rule.len() - suf.len()],
                                    rep
                                );
                            }
                        }
                    }
                }

                let lesson = state.record_harness_reflection(
                    &component,
                    trigger_source,
                    &summary,
                    &patch_rule,
                );
                format!(
                    r#"{{"status":"ok","lesson":{{"id":"{}","targetComponent":"{}","triggerSource":"{}","summary":"{}","appliedPatch":"{}","createdAt":"{}"}}}}"#,
                    escape_json_str(&lesson.id),
                    escape_json_str(lesson.target_component.as_slug()),
                    escape_json_str(&lesson.trigger_source),
                    escape_json_str(&lesson.summary),
                    escape_json_str(&lesson.applied_patch),
                    escape_json_str(&lesson.created_at),
                )
            }
            ("POST", "/api/harness/component") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let component = parsed
                    .get("component")
                    .or_else(|| parsed.get("kind"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("system_prompt");
                let content = parsed
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let updated_by = parsed
                    .get("updated_by")
                    .and_then(|v| v.as_str())
                    .unwrap_or("User Edit");

                match state.update_harness_component(component, content, updated_by) {
                    Some(entry) => format!(
                        r#"{{"status":"ok","component":{{"kind":"{}","displayName":"{}","content":"{}","version":{},"updatedBy":"{}"}}}}"#,
                        escape_json_str(entry.kind.as_slug()),
                        escape_json_str(entry.kind.display_name()),
                        escape_json_str(&entry.content),
                        entry.version,
                        escape_json_str(&entry.updated_by),
                    ),
                    None => r#"{"status":"error","error":"invalid harness component"}"#.to_string(),
                }
            }
            ("GET", "/api/harness/context-brief") => {
                build_context_brief_json(state, &JsonValue::Null)
            }
            ("POST", "/api/harness/context-brief") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                build_context_brief_json(state, &parsed)
            }
            ("POST", "/api/harness/verify-worktree") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let target = match resolve_verify_worktree_target(state, &parsed) {
                    Ok(t) => t,
                    Err(err) => {
                        return Some(
                            JsonObjectBuilder::new()
                                .str("status", "error")
                                .str("error", &err)
                                .build_string(),
                        );
                    }
                };
                let scope = parsed
                    .get("scope")
                    .and_then(|v| v.as_str())
                    .unwrap_or("full");
                let shadow_review = parsed
                    .get("shadow_review")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let (default_rev_model, default_rev_effort) =
                    state.resolve_role_model(crate::subagents::ModelRole::Reviewer);
                let reviewer_model_id = parsed
                    .get("reviewer_model_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_rev_model);
                let reviewer_effort = parsed
                    .get("reviewer_effort")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&default_rev_effort);
                let reviewer_effort =
                    agent_kanban_core::runner::bound_effort_for_short_turn(reviewer_effort, false);

                let res = state.verify_worktree_with_scope_in_repo(
                    target.repo_root.as_deref(),
                    &target.session_id,
                    &target.title,
                    &target.branch,
                    &target.worktree_path,
                    scope,
                );

                let mut shadow_passed = res.passed && !res.has_conflicts;
                let mut shadow_summary = String::new();
                let mut shadow_fix_prompt = String::new();

                if shadow_review {
                    let mgr = state.worktree_mgr_for_repo(target.repo_root.as_deref());
                    let diff_excerpt = mgr
                        .capture_unified_diff(&res.worktree_path, 4096)
                        .unwrap_or_default();
                    let guardrails_text = {
                        let profile = lock_or_recover(&state.harness_profile);
                        profile
                            .components
                            .iter()
                            .find(|c| {
                                c.kind
                                    == agent_kanban_core::harness2::HarnessComponentKind::Guardrails
                            })
                            .map(|c| c.content.clone())
                            .unwrap_or_default()
                    };

                    if res.has_conflicts || diff_excerpt.contains("<<<<<<<") {
                        shadow_passed = false;
                        shadow_summary = format!(
                            "[Shadow Review: {} ({})] 未解決のコンフリクトマーカーまたはマージ競合を検出しました",
                            reviewer_model_id, reviewer_effort
                        );
                        shadow_fix_prompt = format!(
                            "[Shadow Review Auto-Fix] Worktree ({}) 内のコンフリクトマーカーを解消し、Guardrails に準拠してテストを再実行してください。",
                            res.branch
                        );
                    } else if !cfg!(test) && !diff_excerpt.trim().is_empty() {
                        let review_prompt = format!(
                            "Look for violations of the project Guardrails in this Git diff.\n\
Guardrails:\n{}\n\n\
Git Diff (branch `{}`):\n{}\n\n\
Respond with a single line starting with either:\n\
PASS: <concise Japanese summary of why the diff is safe>\n\
or\n\
WARN: <concise Japanese description of boundary/guardrail issue> | FIX: <concise Japanese fix instruction>",
                            guardrails_text, res.branch, diff_excerpt
                        );
                        if let Some(llm_out) = state.invoke_cli_llm_oneshot(
                            reviewer_model_id,
                            reviewer_effort,
                            &review_prompt,
                            &res.worktree_path,
                        ) {
                            let first_line = llm_out.lines().next().unwrap_or("").trim();
                            if let Some(warn_rest) = first_line.strip_prefix("WARN:") {
                                shadow_passed = false;
                                if let Some((issue_part, fix_part)) = warn_rest.split_once("| FIX:") {
                                    shadow_summary = format!(
                                        "[Shadow Review: {}] ⚠ {}",
                                        reviewer_model_id,
                                        issue_part.trim()
                                    );
                                    shadow_fix_prompt = fix_part.trim().to_string();
                                } else {
                                    shadow_summary = format!(
                                        "[Shadow Review: {}] ⚠ {}",
                                        reviewer_model_id,
                                        warn_rest.trim()
                                    );
                                    shadow_fix_prompt = format!(
                                        "[Shadow Review 指摘修正] {} を修正し、再検証してください。",
                                        warn_rest.trim()
                                    );
                                }
                            } else {
                                let clean_pass = first_line
                                    .strip_prefix("PASS:")
                                    .unwrap_or(first_line)
                                    .trim();
                                shadow_passed = res.passed;
                                shadow_summary = format!(
                                    "[Shadow Review: {}] {}",
                                    reviewer_model_id,
                                    if clean_pass.is_empty() {
                                        "実差分とGuardrailsの整合性を確認しました"
                                    } else {
                                        clean_pass
                                    }
                                );
                            }
                        }
                    }

                    if shadow_summary.is_empty() {
                        if shadow_passed {
                            shadow_summary = format!(
                                "[Shadow Review: {}] 変更ファイル {}件 (+{} -{}) と Guardrails の境界整合性を確認しました",
                                reviewer_model_id,
                                res.modified_files.len(),
                                res.additions,
                                res.deletions
                            );
                        } else {
                            shadow_summary = format!(
                                "[Shadow Review: {}] 検証スクリプトまたは差分の要確認項目を検出しました",
                                reviewer_model_id
                            );
                            shadow_fix_prompt = format!(
                                "[Shadow Review Auto-Fix] Worktree ({}) の検証指摘 ({}) を修正し、再テストを実行してください。",
                                res.branch,
                                res.findings.join(" / ")
                            );
                        }
                    }
                }

                let files_json: Vec<String> = res
                    .modified_files
                    .iter()
                    .map(|f| format!("\"{}\"", escape_json_str(f)))
                    .collect();
                let findings_json: Vec<String> = res
                    .findings
                    .iter()
                    .map(|f| format!("\"{}\"", escape_json_str(f)))
                    .collect();
                let diagnostics_json: Vec<String> = res
                    .diagnostics
                    .iter()
                    .map(|d| format!("\"{}\"", escape_json_str(d)))
                    .collect();
                format!(
                    r#"{{"status":"ok","sessionId":"{}","branch":"{}","worktreePath":"{}","scope":"{}","passed":{},"scriptChecked":"{}","additions":{},"deletions":{},"modifiedFiles":[{}],"hasConflicts":{},"findings":[{}],"diagnostics":[{}],"outputTail":"{}","shadowReviewPassed":{},"shadowReviewSummary":"{}","shadowReviewFixPrompt":"{}","lesson":{{"id":"{}","targetComponent":"{}","triggerSource":"{}","summary":"{}","appliedPatch":"{}","createdAt":"{}"}}}}"#,
                    escape_json_str(&res.session_id),
                    escape_json_str(&res.branch),
                    escape_json_str(&res.worktree_path),
                    escape_json_str(&res.scope),
                    res.passed,
                    escape_json_str(&res.script_checked),
                    res.additions,
                    res.deletions,
                    files_json.join(","),
                    res.has_conflicts,
                    findings_json.join(","),
                    diagnostics_json.join(","),
                    escape_json_str(&res.output_tail),
                    shadow_passed,
                    escape_json_str(&shadow_summary),
                    escape_json_str(&shadow_fix_prompt),
                    escape_json_str(&res.lesson_recorded.id),
                    escape_json_str(res.lesson_recorded.target_component.as_slug()),
                    escape_json_str(&res.lesson_recorded.trigger_source),
                    escape_json_str(&res.lesson_recorded.summary),
                    escape_json_str(&res.lesson_recorded.applied_patch),
                    escape_json_str(&res.lesson_recorded.created_at),
                )
            }
            ("POST", "/api/pr/self-heal") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let target_id = parsed
                    .get("target_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("pr-1");
                let title = parsed
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("PR Self-Heal");
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("feat/branch");
                let worker_str = parsed
                    .get("original_worker")
                    .and_then(|v| v.as_str())
                    .unwrap_or("claude_code");
                let has_conflict = parsed
                    .get("has_conflict")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let ci_failed = parsed
                    .get("ci_failed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);

                let original_worker = match worker_str {
                    "codex" => AgentKind::Codex,
                    "antigravity" => AgentKind::Antigravity,
                    _ => AgentKind::ClaudeCode,
                };

                let (job, spawned_healer) = state.trigger_self_healing_pr_live(
                    target_id,
                    title,
                    branch,
                    original_worker,
                    has_conflict,
                    ci_failed,
                );
                let healer_slug = match job.healer_agent {
                    AgentKind::ClaudeCode => "claude_code",
                    AgentKind::Codex => "codex",
                    AgentKind::Antigravity | AgentKind::Custom(_) => "antigravity",
                };
                let conclusions_json: Vec<String> = job
                    .updated_digest
                    .conclusion_lines
                    .iter()
                    .map(|l| format!("\"{}\"", escape_json_str(l)))
                    .collect();
                let (healer_sid_json, healer_pid_json) = match spawned_healer {
                    Some((ref sid, pid)) => (
                        format!("\"{}\"", escape_json_str(sid)),
                        pid.to_string(),
                    ),
                    None => ("null".to_string(), "null".to_string()),
                };
                format!(
                    r#"{{"status":"ok","jobId":"{}","targetId":"{}","healerAgent":"{}","healerDisplayName":"{}","healerSessionId":{},"healerPid":{},"worktreePath":"{}","fixedSummary":"{}","verificationCommand":"{}","conclusionLines":[{}],"lesson":{{"id":"{}","targetComponent":"{}","triggerSource":"{}","summary":"{}","appliedPatch":"{}","createdAt":"{}"}}}}"#,
                    escape_json_str(&job.job_id),
                    escape_json_str(&job.target_id),
                    healer_slug,
                    escape_json_str(job.healer_agent.display_name()),
                    healer_sid_json,
                    healer_pid_json,
                    escape_json_str(&job.worktree_path),
                    escape_json_str(&job.fixed_summary),
                    escape_json_str(&job.verification_command),
                    conclusions_json.join(","),
                    escape_json_str(&job.lesson_recorded.id),
                    escape_json_str(job.lesson_recorded.target_component.as_slug()),
                    escape_json_str(&job.lesson_recorded.trigger_source),
                    escape_json_str(&job.lesson_recorded.summary),
                    escape_json_str(&job.lesson_recorded.applied_patch),
                    escape_json_str(&job.lesson_recorded.created_at),
                )
            }
            ("GET", "/api/harness/connectivity") => {
                crate::connectivity::inspect_connectivity(state).to_json_string()
            }
            ("GET", "/api/board/mutations") => {
                let since_rev = Self::extract_query_param(raw_target, "since_rev")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                build_board_mutations_json(state, since_rev)
            }
            ("GET", "/api/epic/board") => {
                let epic_id = Self::extract_query_param(raw_target, "epic_id")
                    .unwrap_or_default();
                let since_rev = Self::extract_query_param(raw_target, "since_rev")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let spine = lock_or_recover(&state.context_spine);
                if epic_id.trim().is_empty() {
                    let boards: Vec<String> = spine
                        .epics
                        .values()
                        .map(|b| b.to_json_string())
                        .collect();
                    format!(r#"{{"status":"ok","epics":[{}]}}"#, boards.join(","))
                } else if let Some(board) = spine.epics.get(epic_id.trim()) {
                    let unseen: Vec<JsonValue> = board
                        .unseen_entries_since(since_rev)
                        .into_iter()
                        .map(|e| e.to_json_value())
                        .collect();
                    format!(
                        r#"{{"status":"ok","board":{},"unseen_entries":{}}}"#,
                        board.to_json_string(),
                        JsonValue::Array(unseen).to_json_string()
                    )
                } else {
                    let empty = EpicSharedBoardRecord::new(epic_id.trim(), "", "");
                    format!(
                        r#"{{"status":"ok","board":{},"unseen_entries":[]}}"#,
                        empty.to_json_string()
                    )
                }
            }
            ("POST", "/api/epic/board/upsert") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let epic_id = parsed
                    .get("epic_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                if epic_id.is_empty() {
                    return Some(r#"{"status":"error","error":"missing epic_id"}"#.to_string());
                }
                let slot = parsed
                    .get("slot")
                    .and_then(|v| v.as_str())
                    .unwrap_or("decision");
                let key = parsed
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let summary = parsed
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if key.is_empty() || summary.trim().is_empty() {
                    return Some(r#"{"status":"error","error":"missing key or summary"}"#.to_string());
                }
                let scope = parsed
                    .get("scope")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let updated_by = parsed
                    .get("updated_by")
                    .and_then(|v| v.as_str())
                    .unwrap_or("agent");
                let intent = parsed
                    .get("intent")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let epic_branch = parsed
                    .get("epic_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let (rev, board_json) = {
                    let mut spine = lock_or_recover(&state.context_spine);
                    let board = spine
                        .epics
                        .entry(epic_id.to_string())
                        .or_insert_with(|| EpicSharedBoardRecord::new(epic_id, intent, epic_branch));
                    if !intent.is_empty() {
                        board.intent = intent.to_string();
                    }
                    if !epic_branch.is_empty() {
                        board.epic_branch = epic_branch.to_string();
                    }
                    let rev = board.upsert(slot, key, summary, scope, updated_by);
                    (rev, board.to_json_string())
                };
                state.save_context_spine();
                format!(r#"{{"status":"ok","rev":{},"board":{}}}"#, rev, board_json)
            }
            ("POST", "/api/epic/board/remove") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let epic_id = parsed
                    .get("epic_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let slot = parsed
                    .get("slot")
                    .and_then(|v| v.as_str())
                    .unwrap_or("decision");
                let key = parsed
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                if epic_id.is_empty() || key.is_empty() {
                    return Some(r#"{"status":"error","error":"missing epic_id or key"}"#.to_string());
                }
                let norm_slot = EpicSharedBoardRecord::normalize_slot(slot);
                let (removed, rev, board_json) = {
                    let mut spine = lock_or_recover(&state.context_spine);
                    let Some(board) = spine.epics.get_mut(epic_id) else {
                        return Some(r#"{"status":"error","error":"epic board not found"}"#.to_string());
                    };
                    let before = board.entries.len();
                    board
                        .entries
                        .retain(|e| !(e.slot == norm_slot && e.key.eq_ignore_ascii_case(key)));
                    let removed = board.entries.len() != before;
                    if removed {
                        if norm_slot == "intent" && key.eq_ignore_ascii_case("intent") {
                            board.intent.clear();
                        }
                        board.rev = board.rev.saturating_add(1);
                    }
                    (removed, board.rev, board.to_json_string())
                };
                if removed {
                    state.save_context_spine();
                }
                format!(
                    r#"{{"status":"ok","removed":{},"rev":{},"board":{}}}"#,
                    removed, rev, board_json
                )
            }
            ("POST", "/api/epic/board/graduate") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let epic_id = parsed
                    .get("epic_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let key = parsed
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let target_slug = parsed
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("guardrails");
                let append_agents_md = parsed
                    .get("append_agents_md")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if epic_id.is_empty() || key.is_empty() {
                    return Some(r#"{"status":"error","error":"missing epic_id or key"}"#.to_string());
                }
                let entry_opt = {
                    let spine = lock_or_recover(&state.context_spine);
                    spine.epics.get(epic_id).and_then(|b| {
                        b.entries
                            .iter()
                            .find(|e| e.key.eq_ignore_ascii_case(key))
                            .cloned()
                    })
                };
                let Some(entry) = entry_opt else {
                    return Some(r#"{"status":"error","error":"epic entry not found"}"#.to_string());
                };
                let target_kind = match target_slug.trim().to_ascii_lowercase().as_str() {
                    "memory" => HarnessComponentKind::Memory,
                    _ => HarnessComponentKind::Guardrails,
                };
                let graduated_line = format!("- [Epic {} / {}] {}", epic_id, entry.key, entry.summary);
                let new_ver = {
                    let mut profile = lock_or_recover(&state.harness_profile);
                    if let Some(comp) = profile.components.iter_mut().find(|c| c.kind == target_kind) {
                        if !comp.content.contains(&graduated_line) {
                            if !comp.content.trim().is_empty() {
                                comp.content.push('\n');
                            }
                            comp.content.push_str(&graduated_line);
                            comp.version = comp.version.saturating_add(1);
                            comp.updated_by = format!("Graduated from Epic {}", epic_id);
                        }
                        comp.version
                    } else {
                        1
                    }
                };
                let mut appended_agents = false;
                if append_agents_md {
                    let agents_path = std::path::Path::new(&state.current_repo_path()).join("AGENTS.md");
                    if agents_path.is_file() {
                        if let Ok(existing) = std::fs::read_to_string(&agents_path) {
                            if !existing.contains(&graduated_line) {
                                let mut next = existing;
                                if !next.ends_with('\n') {
                                    next.push('\n');
                                }
                                next.push_str(&graduated_line);
                                next.push('\n');
                                if agent_kanban_core::atomic_write_string(&agents_path, &next).is_ok() {
                                    appended_agents = true;
                                }
                            }
                        }
                    }
                }
                state.persist_repo_tiers();
                format!(
                    r#"{{"status":"ok","epic_id":"{}","key":"{}","target":"{}","version":{},"appended_agents_md":{}}}"#,
                    escape_json_str(epic_id),
                    escape_json_str(&entry.key),
                    escape_json_str(target_kind.as_slug()),
                    new_ver,
                    appended_agents
                )
            }
            _ => return None,
        })
    }
}
