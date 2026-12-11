use crate::{read_bridge_auth_token, read_bridge_port};
use agent_kanban_desktop_lib::{server::LocalBridgeServer, DesktopAppState};
use std::sync::Arc;

fn forward_mcp_to_live_bridge(
    tool_name: &str,
    tool_args_json: &str,
    repo_dir: Option<&str>,
) -> Option<String> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    let port = read_bridge_port();
    let host_port = format!("127.0.0.1:{}", port);
    let addr: SocketAddr = host_port.parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(250)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(65)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let body = format!(
        r#"{{"tool":"{}","arguments":{}}}"#,
        agent_kanban_core::json::escape_json_str(tool_name),
        if tool_args_json.trim().is_empty() {
            "{}"
        } else {
            tool_args_json
        }
    );
    let auth_header = read_bridge_auth_token(repo_dir)
        .map(|t| format!("X-Chiasma-Token: {}\r\n", t))
        .unwrap_or_default();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {}\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        host_port,
        auth_header,
        body.len(),
        body
    );
    stream.write_all(req.as_bytes()).ok()?;
    stream.flush().ok()?;

    let mut raw_resp = String::new();
    stream.read_to_string(&mut raw_resp).ok()?;
    let (resp_head, resp_body) = raw_resp.split_once("\r\n\r\n")?;
    let status_line = resp_head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.contains(" 201 ") {
        return None;
    }
    let trimmed = resp_body.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn is_session_link_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "chiasma_session_links_read"
            | "chiasma_session_link_add"
            | "chiasma_session_link_remove"
            | "chiasma_session_propose"
    )
}

/// The session-link and session-propose tools may only touch the calling agent's own session. The caller comes from
/// the launch environment, never from tool arguments, so any agent-supplied value is replaced.
fn pin_caller_session(
    map: &mut std::collections::BTreeMap<String, agent_kanban_core::json::JsonValue>,
    env_session: Option<String>,
) {
    use agent_kanban_core::json::JsonValue;
    match env_session {
        Some(val) => {
            map.insert("caller_session_id".to_string(), JsonValue::Str(val));
        }
        None => {
            map.remove("caller_session_id");
        }
    }
}

fn enrich_mcp_tool_args(tool_name: &str, tool_args: &agent_kanban_core::json::JsonValue) -> String {
    use agent_kanban_core::json::JsonValue;
    let mut enriched = match tool_args {
        JsonValue::Object(_) => tool_args.clone(),
        _ => JsonValue::Object(std::collections::BTreeMap::new()),
    };
    if let JsonValue::Object(ref mut map) = enriched {
        let insert_env = |map: &mut std::collections::BTreeMap<String, JsonValue>, key: &str, env_k: &str| {
            let missing_or_blank = map
                .get(key)
                .and_then(JsonValue::as_str)
                .map(|s| s.trim().is_empty())
                .unwrap_or(!map.contains_key(key));
            if missing_or_blank {
                if let Some(val) = agent_kanban_core::env_config::read_env_non_empty(env_k) {
                    map.insert(key.to_string(), JsonValue::Str(val));
                }
            }
        };
        if matches!(
            tool_name,
            "chiasma_plan_tasks"
                | "chiasma_update_task"
                | "chiasma_read_turn_context"
                | "chiasma_epic_read"
                | "chiasma_epic_upsert"
                | "chiasma_session_links_read"
                | "chiasma_session_link_add"
                | "chiasma_session_link_remove"
                | "chiasma_session_propose"
                | "gh_pr_create"
                | "kanban_get_task"
                | "kanban_toggle_subtask"
                | "kanban_move_card"
                | "harness_verify_worktree"
                | "chiasma_context_brief"
                | "chiasma_read_terminal_output"
                | "chiasma_worktree_status"
        ) {
            insert_env(map, "session_id", "CHIASMA_SESSION_ID");
            if tool_name == "chiasma_plan_tasks" {
                insert_env(map, "trigger_log_id", "CHIASMA_TURN_ID");
            }
        }
        if matches!(
            tool_name,
            "gh_pr_create"
                | "gh_pr_checks"
                | "chiasma_context_brief"
                | "chiasma_read_terminal_output"
                | "chiasma_worktree_status"
        ) {
            insert_env(map, "worktree_path", "CHIASMA_WORKTREE_PATH");
        }
        if tool_name == "harness_verify_worktree" {
            let has_explicit_target = ["branch", "worktree_path", "path"].iter().any(|k| {
                map.get(*k)
                    .and_then(JsonValue::as_str)
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
            });
            if !has_explicit_target {
                insert_env(map, "worktree_path", "CHIASMA_WORKTREE_PATH");
            }
        }
        if is_session_link_tool(tool_name) {
            pin_caller_session(
                map,
                agent_kanban_core::env_config::read_env_non_empty("CHIASMA_SESSION_ID"),
            );
        }
        if tool_name == "kanban_spawn_subagent" {
            insert_env(map, "parent_session_id", "CHIASMA_SESSION_ID");
        } else if matches!(
            tool_name,
            "chiasma_project_read" | "chiasma_project_knowledge_upsert" | "chiasma_context_brief"
        ) {
            insert_env(map, "project_id", "CHIASMA_PROJECT_ID");
        }
    }
    enriched.to_json_string()
}

fn call_local_mcp_fallback(
    tool_name: &str,
    tool_args: &agent_kanban_core::json::JsonValue,
    tool_args_str: &str,
    repo_dir: &str,
    lazy_state: &mut Option<Arc<DesktopAppState>>,
) -> (String, bool) {
    if matches!(
        tool_name,
        "chiasma_epic_read"
            | "chiasma_epic_upsert"
            | "chiasma_session_links_read"
            | "chiasma_session_link_add"
            | "chiasma_session_link_remove"
            | "chiasma_session_propose"
            | "chiasma_read_turn_context"
            | "chiasma_project_read"
            | "chiasma_project_knowledge_upsert"
            | "chiasma_plan_tasks"
            | "chiasma_update_task"
            | "kanban_spawn_subagent"
            | "chiasma_context_brief"
            | "chiasma_read_terminal_output"
            | "chiasma_read_browser_console"
            | "chiasma_worktree_status"
    ) {
        let err = format!(
            r#"{{"status":"error","error":"Live Chiasma bridge is unreachable for stateful tool '{}'"}}"#,
            agent_kanban_core::json::escape_json_str(tool_name)
        );
        return (err, true);
    }
    let state = lazy_state.get_or_insert_with(|| Arc::new(DesktopAppState::new(repo_dir)));
    let res = match tool_name {
        "gh_issue_sync" => LocalBridgeServer::route_request(state, "POST", "/api/github/sync", "{}"),
        "harness_verify_worktree" => {
            let res = LocalBridgeServer::route_request(
                state,
                "POST",
                "/api/harness/verify-worktree",
                tool_args_str,
            );
            let err = is_error_json_response(&res);
            return (res, err);
        }
        "skill_browser_use_navigate" => {
            let default_nav = format!("http://127.0.0.1:{}", read_bridge_port());
            let url = tool_args.get("url").and_then(|v| v.as_str()).unwrap_or(&default_nav);
            let body = format!(r#"{{"url":"{}"}}"#, agent_kanban_core::json::escape_json_str(url));
            LocalBridgeServer::route_request(state, "POST", "/api/browser/navigate", &body)
        }
        "skill_browser_use_act" => {
            LocalBridgeServer::route_request(state, "POST", "/api/browser/action", tool_args_str)
        }
        "skill_computer_use_inspect" | "skill_computer_use_act" => {
            return (
                r#"{"status":"error","error":"No response from the Chiasma bridge. The computer-use request may already have run."}"#.to_string(),
                true,
            );
        }
        _ => {
            let _ = state.load_workspace_state_json();
            state.call_mcp_tool(tool_name, tool_args)
        }
    };
    (res, false)
}

fn handle_mcp_tools_list(id_raw: &str) -> String {
    let tools = agent_kanban_core::mcp::KanbanMcpServer::list_tools();
    let items: Vec<String> = tools
        .iter()
        .map(|t| {
            let schema = if t.input_schema_json.trim().is_empty() {
                r#"{"type":"object"}"#
            } else {
                t.input_schema_json.trim()
            };
            format!(
                r#"{{"name":"{}","description":"{}","inputSchema":{}}}"#,
                agent_kanban_core::json::escape_json_str(&t.name),
                agent_kanban_core::json::escape_json_str(&t.description),
                schema
            )
        })
        .collect();
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"result":{{"tools":[{}]}}}}"#,
        id_raw,
        items.join(",")
    )
}

fn is_error_json_response(raw: &str) -> bool {
    agent_kanban_core::json::JsonValue::parse(raw)
        .ok()
        .and_then(|v| v.get("status").and_then(|s| s.as_str()).map(|s| s == "error"))
        .unwrap_or(false)
}

fn handle_mcp_tools_call(
    id_raw: &str,
    parsed: &agent_kanban_core::json::JsonValue,
    repo_dir: &str,
    lazy_state: &mut Option<Arc<DesktopAppState>>,
) -> String {
    let params = parsed.get("params");
    let tool_name = params.and_then(|p| p.get("name")).and_then(|v| v.as_str()).unwrap_or("");
    let tool_args = params
        .and_then(|p| p.get("arguments"))
        .cloned()
        .unwrap_or(agent_kanban_core::json::JsonValue::Null);
    let tool_args_str = enrich_mcp_tool_args(tool_name, &tool_args);
    let (res_str, is_error) =
        if let Some(live_resp) = forward_mcp_to_live_bridge(tool_name, &tool_args_str, Some(repo_dir)) {
            let err = is_error_json_response(&live_resp);
            (live_resp, err)
        } else {
            call_local_mcp_fallback(tool_name, &tool_args, &tool_args_str, repo_dir, lazy_state)
        };
    let escaped = agent_kanban_core::json::escape_json_str(&res_str);
    if is_error {
        format!(
            r#"{{"jsonrpc":"2.0","id":{},"result":{{"isError":true,"content":[{{"type":"text","text":"{}"}}]}}}}"#,
            id_raw, escaped
        )
    } else {
        format!(
            r#"{{"jsonrpc":"2.0","id":{},"result":{{"content":[{{"type":"text","text":"{}"}}]}}}}"#,
            id_raw, escaped
        )
    }
}

pub(crate) fn process_mcp_stdio_line(
    trimmed: &str,
    repo_dir: &str,
    lazy_state: &mut Option<Arc<DesktopAppState>>,
) -> Option<String> {
    if trimmed.is_empty() {
        return None;
    }
    let parsed = agent_kanban_core::json::JsonValue::parse(trimmed)
        .unwrap_or(agent_kanban_core::json::JsonValue::Null);
    parsed.get("id")?;
    let id_raw = match parsed.get("id") {
        Some(agent_kanban_core::json::JsonValue::Number(n)) => format!("{}", n),
        Some(agent_kanban_core::json::JsonValue::Str(s)) => {
            format!("\"{}\"", agent_kanban_core::json::escape_json_str(s))
        }
        _ => "1".to_string(),
    };
    let method = parsed.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let response_json = match method {
        "initialize" => format!(
            r#"{{"jsonrpc":"2.0","id":{},"result":{{"protocolVersion":"2024-11-05","capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"chiasma-mcp","version":"0.1.0"}}}}}}"#,
            id_raw
        ),
        "notifications/initialized" => return None,
        "tools/list" => handle_mcp_tools_list(&id_raw),
        "tools/call" => handle_mcp_tools_call(&id_raw, &parsed, repo_dir, lazy_state),
        _ => format!(r#"{{"jsonrpc":"2.0","id":{},"result":{{}}}}"#, id_raw),
    };
    Some(response_json)
}

pub(crate) fn run_mcp_stdio_loop(repo_dir: &str) {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut lazy_state: Option<Arc<DesktopAppState>> = None;
    for line in stdin.lock().lines() {
        let Ok(raw) = line else { break };
        if let Some(response_json) = process_mcp_stdio_line(raw.trim(), repo_dir, &mut lazy_state) {
            let _ = writeln!(stdout, "{}", response_json);
            let _ = stdout.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn mcp_stdio_forwards_with_chiasma_bridge_token_and_url() {
        let _guard = ENV_LOCK.lock().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let resp_body = r#"{"status":"ok","board":{"epic_id":"epic-1"}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        let prev = (
            agent_kanban_core::env_config::read_env_raw("CHIASMA_BRIDGE_TOKEN"),
            agent_kanban_core::env_config::read_env_raw("CHIASMA_BRIDGE_URL"),
            agent_kanban_core::env_config::read_env_raw("CHIASMA_SESSION_ID"),
        );
        std::env::set_var("CHIASMA_BRIDGE_TOKEN", "tok-bridge-secret-123");
        std::env::set_var("CHIASMA_BRIDGE_URL", format!("http://127.0.0.1:{}", port));
        std::env::set_var("CHIASMA_SESSION_ID", "sess-auto-99");
        let mut lazy_state = None;
        assert!(process_mcp_stdio_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, ".", &mut lazy_state).is_none());
        let list_resp = process_mcp_stdio_line(r#"{"jsonrpc":"2.0","id":"req\"1","method":"tools/list"}"#, ".", &mut lazy_state).unwrap();
        assert!(list_resp.contains(r#""id":"req\"1""#));
        assert!(lazy_state.is_none());
        let call_resp = process_mcp_stdio_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"chiasma_read_turn_context","arguments":{}}}"#,
            ".",
            &mut lazy_state,
        ).unwrap();
        assert!(call_resp.contains("epic-1"));
        let captured = handle.join().unwrap();
        assert!(captured.contains("X-Chiasma-Token: tok-bridge-secret-123"));
        assert!(captured.contains(r#""session_id":"sess-auto-99""#));
        match prev.0 { Some(v) => std::env::set_var("CHIASMA_BRIDGE_TOKEN", v), None => std::env::remove_var("CHIASMA_BRIDGE_TOKEN") }
        match prev.1 { Some(v) => std::env::set_var("CHIASMA_BRIDGE_URL", v), None => std::env::remove_var("CHIASMA_BRIDGE_URL") }
        match prev.2 { Some(v) => std::env::set_var("CHIASMA_SESSION_ID", v), None => std::env::remove_var("CHIASMA_SESSION_ID") }
    }

    #[test]
    fn mcp_stdio_returns_is_error_when_bridge_unreachable_for_stateful_tools() {
        let _guard = ENV_LOCK.lock().unwrap();
        let prev_url = agent_kanban_core::env_config::read_env_raw("CHIASMA_BRIDGE_URL");
        let closed_port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        std::env::set_var("CHIASMA_BRIDGE_URL", format!("http://127.0.0.1:{}", closed_port));
        let mut lazy_state = None;
        let resp = process_mcp_stdio_line(
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"chiasma_epic_read","arguments":{"epic_id":"e1"}}}"#,
            ".",
            &mut lazy_state,
        ).unwrap();
        assert!(resp.contains(r#""isError":true"#));
        assert!(lazy_state.is_none());
        match prev_url { Some(v) => std::env::set_var("CHIASMA_BRIDGE_URL", v), None => std::env::remove_var("CHIASMA_BRIDGE_URL") }
    }

    #[test]
    fn mcp_stdio_session_link_tools_fail_loudly_without_a_bridge_and_inherit_session_env() {
        let _guard = ENV_LOCK.lock().unwrap();
        let prev_url = agent_kanban_core::env_config::read_env_raw("CHIASMA_BRIDGE_URL");
        let prev_sid = agent_kanban_core::env_config::read_env_raw("CHIASMA_SESSION_ID");
        let closed_port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        std::env::set_var("CHIASMA_BRIDGE_URL", format!("http://127.0.0.1:{}", closed_port));
        std::env::set_var("CHIASMA_SESSION_ID", "quick-env");
        for tool in [
            "chiasma_session_links_read",
            "chiasma_session_link_add",
            "chiasma_session_link_remove",
            "chiasma_session_propose",
        ] {
            let mut lazy_state = None;
            let line = format!(
                r#"{{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{{"name":"{tool}","arguments":{{"kind":"pr","number":3}}}}}}"#
            );
            let resp = process_mcp_stdio_line(&line, ".", &mut lazy_state).unwrap();
            assert!(resp.contains(r#""isError":true"#), "{tool}: {resp}");
            assert!(resp.contains("unreachable"), "{tool}: {resp}");
            assert!(lazy_state.is_none());
            let enriched = enrich_mcp_tool_args(
                tool,
                &agent_kanban_core::json::JsonValue::parse(r#"{"kind":"pr","number":3}"#).unwrap(),
            );
            assert!(enriched.contains(r#""session_id":"quick-env""#), "{enriched}");
        }
        let enriched_pr = enrich_mcp_tool_args("gh_pr_create", &agent_kanban_core::json::JsonValue::Null);
        assert!(enriched_pr.contains(r#""session_id":"quick-env""#), "{enriched_pr}");
        match prev_url { Some(v) => std::env::set_var("CHIASMA_BRIDGE_URL", v), None => std::env::remove_var("CHIASMA_BRIDGE_URL") }
        match prev_sid { Some(v) => std::env::set_var("CHIASMA_SESSION_ID", v), None => std::env::remove_var("CHIASMA_SESSION_ID") }
    }

    #[test]
    fn session_link_tools_pin_caller_to_env_and_ignore_agent_supplied_value() {
        use agent_kanban_core::json::JsonValue;
        let mut forged = JsonValue::parse(r#"{"caller_session_id":"victim","session_id":"victim"}"#).unwrap();
        let JsonValue::Object(ref mut map) = forged else { panic!("object") };
        pin_caller_session(map, Some("me".to_string()));
        assert_eq!(map.get("caller_session_id").and_then(JsonValue::as_str), Some("me"));
        // No env: the forged field is dropped so the backend refuses with caller_unknown.
        pin_caller_session(map, None);
        assert!(!map.contains_key("caller_session_id"));
        assert!(is_session_link_tool("chiasma_session_link_add"));
        assert!(is_session_link_tool("chiasma_session_propose"));
        assert!(!is_session_link_tool("chiasma_epic_read"));
    }

    #[test]
    fn enrich_overrides_forged_caller_with_env() {
        let _guard = ENV_LOCK.lock().unwrap();
        let prev = agent_kanban_core::env_config::read_env_raw("CHIASMA_SESSION_ID");
        std::env::set_var("CHIASMA_SESSION_ID", "real-me");
        let args = agent_kanban_core::json::JsonValue::parse(
            r#"{"caller_session_id":"victim","session_id":"victim","kind":"pr","number":3}"#,
        )
        .unwrap();
        let enriched = enrich_mcp_tool_args("chiasma_session_link_add", &args);
        assert!(enriched.contains(r#""caller_session_id":"real-me""#), "{enriched}");
        assert!(!enriched.contains(r#""caller_session_id":"victim""#), "{enriched}");
        std::env::remove_var("CHIASMA_SESSION_ID");
        let enriched = enrich_mcp_tool_args("chiasma_session_link_add", &args);
        assert!(!enriched.contains("caller_session_id"), "{enriched}");
        match prev { Some(v) => std::env::set_var("CHIASMA_SESSION_ID", v), None => std::env::remove_var("CHIASMA_SESSION_ID") }
    }

    fn setup_mcp_stdio_worktree_repo(
        tag: &str,
    ) -> (std::path::PathBuf, agent_kanban_core::models::WorktreeInfo) {
        let tmp_repo = std::env::temp_dir().join(format!(
            "chiasma-mcp-stdio-verify-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_repo);
        std::fs::create_dir_all(&tmp_repo).unwrap();

        let git_ok = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .current_dir(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git_ok(&tmp_repo, &["init", "-b", "main"]);
        git_ok(&tmp_repo, &["config", "user.email", "test@chiasma.dev"]);
        git_ok(&tmp_repo, &["config", "user.name", "Chiasma Test"]);
        std::fs::write(tmp_repo.join("README.md"), "init\n").unwrap();
        git_ok(&tmp_repo, &["add", "README.md"]);
        git_ok(&tmp_repo, &["commit", "-m", "init"]);

        let mgr = agent_kanban_core::worktree::WorktreeManager::new(
            &tmp_repo,
            tmp_repo.join(".worktrees"),
        );
        let spec = mgr.compute_worktree_spec("stdio-sess-1", "stdio-repro", "main");
        let wt = mgr.ensure_worktree(&spec).expect("worktree created");
        std::fs::write(std::path::Path::new(&wt.path).join("added.txt"), "hello\nworld\n").unwrap();
        git_ok(std::path::Path::new(&wt.path), &["add", "added.txt"]);
        git_ok(std::path::Path::new(&wt.path), &["commit", "-m", "Add file in worktree"]);
        (tmp_repo, wt)
    }

    fn restore_env(key: &str, prev: Option<String>) {
        match prev {
            Some(v) => std::env::set_var(key, v),
            None => std::env::remove_var(key),
        }
    }

    #[test]
    fn mcp_stdio_harness_verify_worktree_uses_env_in_local_fallback_and_errors_without_target() {
        let _guard = ENV_LOCK.lock().unwrap();
        let (tmp_repo, wt) = setup_mcp_stdio_worktree_repo("fallback");
        let prev_url = agent_kanban_core::env_config::read_env_raw("CHIASMA_BRIDGE_URL");
        let prev_sid = agent_kanban_core::env_config::read_env_raw("CHIASMA_SESSION_ID");
        let prev_wt = agent_kanban_core::env_config::read_env_raw("CHIASMA_WORKTREE_PATH");

        let closed_port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        std::env::set_var("CHIASMA_BRIDGE_URL", format!("http://127.0.0.1:{closed_port}"));
        std::env::set_var("CHIASMA_SESSION_ID", "stdio-sess-1");
        std::env::set_var("CHIASMA_WORKTREE_PATH", &wt.path);

        let mut lazy_state = None;
        let repo_str = tmp_repo.to_string_lossy().to_string();
        let resp = process_mcp_stdio_line(
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"harness_verify_worktree","arguments":{"scope":"fast"}}}"#,
            &repo_str,
            &mut lazy_state,
        )
        .unwrap();
        assert!(!resp.contains(r#""isError":true"#), "{resp}");
        assert!(resp.contains(&wt.branch), "must verify env worktree branch, not main: {resp}");
        assert!(!resp.contains(r#"\"branch\":\"main\""#), "{resp}");
        assert!(resp.contains(r#"\"scope\":\"fast\""#), "{resp}");
        assert!(resp.contains(r#"\"additions\":2"#), "{resp}");

        std::env::remove_var("CHIASMA_SESSION_ID");
        std::env::remove_var("CHIASMA_WORKTREE_PATH");
        let err_resp = process_mcp_stdio_line(
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"harness_verify_worktree","arguments":{}}}"#,
            &repo_str,
            &mut lazy_state,
        )
        .unwrap();
        assert!(err_resp.contains(r#""isError":true"#), "{err_resp}");
        assert!(err_resp.contains(r#"\"status\":\"error\""#), "{err_resp}");
        assert!(!err_resp.contains(r#"\"branch\":\"main\""#), "{err_resp}");

        restore_env("CHIASMA_BRIDGE_URL", prev_url);
        restore_env("CHIASMA_SESSION_ID", prev_sid);
        restore_env("CHIASMA_WORKTREE_PATH", prev_wt);
        let _ = std::fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    fn mcp_stdio_harness_verify_worktree_enriches_live_forward_and_keeps_explicit_branch() {
        let _guard = ENV_LOCK.lock().unwrap();
        let (tmp_repo, wt) = setup_mcp_stdio_worktree_repo("forward");
        let prev_url = agent_kanban_core::env_config::read_env_raw("CHIASMA_BRIDGE_URL");
        let prev_sid = agent_kanban_core::env_config::read_env_raw("CHIASMA_SESSION_ID");
        let prev_wt = agent_kanban_core::env_config::read_env_raw("CHIASMA_WORKTREE_PATH");

        std::env::set_var("CHIASMA_SESSION_ID", "stdio-live-1");
        std::env::set_var("CHIASMA_WORKTREE_PATH", &wt.path);

        let explicit_enriched = enrich_mcp_tool_args(
            "harness_verify_worktree",
            &agent_kanban_core::json::JsonValue::parse(r#"{"branch":"feat/explicit"}"#).unwrap(),
        );
        assert!(explicit_enriched.contains(r#""branch":"feat/explicit""#), "{explicit_enriched}");
        assert!(!explicit_enriched.contains("worktree_path"), "{explicit_enriched}");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let resp_body = r#"{"status":"ok","branch":"feat/forwarded"}"#;
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(http.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        std::env::set_var("CHIASMA_BRIDGE_URL", format!("http://127.0.0.1:{port}"));
        let mut lazy_state = None;
        let repo_str = tmp_repo.to_string_lossy().to_string();
        let fwd_resp = process_mcp_stdio_line(
            r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"harness_verify_worktree","arguments":{"scope":"fast"}}}"#,
            &repo_str,
            &mut lazy_state,
        )
        .unwrap();
        assert!(fwd_resp.contains("feat/forwarded"), "{fwd_resp}");
        let captured = handle.join().unwrap();
        assert!(captured.contains(r#""session_id":"stdio-live-1""#), "{captured}");
        assert!(
            captured.contains(&agent_kanban_core::json::escape_json_str(&wt.path)),
            "{captured}"
        );

        restore_env("CHIASMA_BRIDGE_URL", prev_url);
        restore_env("CHIASMA_SESSION_ID", prev_sid);
        restore_env("CHIASMA_WORKTREE_PATH", prev_wt);
        let _ = std::fs::remove_dir_all(&tmp_repo);
    }
}
