//! Sends a clipboard image through every engine (Direct, Subagent, Orchestrator, Goal) and every
//! provider (claude_code, codex, antigravity) and checks what each mock CLI actually received.
//!
//! Codex must get the image natively (`-i` / `localImage`), Antigravity ACP as a base64 image block,
//! and every provider must also see the saved path in its prompt, because Claude Code `-p` has no
//! image input and can only open the saved file.

#[cfg(test)]
mod tests {
    use crate::{server::LocalBridgeServer, DesktopAppState};
    use agent_kanban_core::{json::JsonValue as J, lock_or_recover};
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
        thread,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    static SEQ: AtomicU64 = AtomicU64::new(1);

    const PROVIDERS: [&str; 3] = ["claude_code", "codex", "antigravity"];

    /// One mock for the three CLIs. `__CLI__` and `__LOG__` are substituted per binary.
    const MOCK_CLI: &str = r##"#!/usr/bin/env python3
import json, pathlib, sys
CLI = "__CLI__"
LOG = pathlib.Path("__LOG__")
args = sys.argv[1:]
emit = lambda v: print(json.dumps(v, ensure_ascii=False), flush=True)

def reply_for(prompt):
    if "サブタスクへ分解" in prompt:
        answer = {"mode": "delegate", "summary": "画像の指摘を直します", "subtasks": [
            {"title": "画像の指摘を修正", "role": "implementer", "prompt": "添付画像の表示崩れを直す"}]}
    elif "最終判定をJSONのみで返してください" in prompt:
        answer = {"verdict": "complete", "summary": "画像の指摘は解消済み", "follow_up_subtasks": []}
    elif "条件チェックリストへ整理" in prompt:
        answer = {"criteria": [{"text": "画像の指摘が直っている", "verification": "画像と画面を比べる"}]}
    elif "達成条件を独立に確認" in prompt:
        answer = {"criteria": [{"id": "criterion-1", "status": "passed", "evidence": "画像と一致"}],
                  "next_action": "", "question": ""}
    else:
        return "対応しました"
    return json.dumps(answer, ensure_ascii=False)

def record(prompt, images, image_blocks, argv):
    with LOG.open("a") as f:
        f.write(json.dumps({"cli": CLI, "prompt": prompt, "images": images,
                            "image_blocks": image_blocks, "args": argv}, ensure_ascii=False) + "\n")

if CLI == "agy":
    # Antigravity ACP: images arrive as base64 `image` content blocks in session/prompt.
    rpc = lambda **m: emit({"jsonrpc": "2.0", **m})
    for line in sys.stdin:
        msg = json.loads(line)
        method = msg.get("method", "")
        if "id" not in msg:
            continue
        result = {}
        if method == "initialize":
            result = {"protocolVersion": 1}
        elif method == "session/new":
            result = {"sessionId": "agy-image-session"}
        elif method == "session/prompt":
            blocks = msg["params"]["prompt"]
            prompt = "".join(b.get("text", "") for b in blocks if b.get("type") == "text")
            image_blocks = sum(1 for b in blocks if b.get("type") == "image" and b.get("data"))
            record(prompt, [], image_blocks, args)
            rpc(method="session/update", params={"sessionId": msg["params"]["sessionId"], "update": {
                "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": reply_for(prompt)}}})
            result = {"stopReason": "end_turn"}
        rpc(id=msg["id"], result=result)
    sys.exit(0)

if CLI == "codex" and args[:2] == ["app-server", "--stdio"]:
    prompt, images = "", []
    for line in sys.stdin:
        msg = json.loads(line)
        method = msg.get("method", "")
        if method == "initialize":
            emit({"id": msg["id"], "result": {"userAgent": "codex-image-fixture"}})
        elif method in ("thread/start", "thread/resume"):
            emit({"id": msg["id"], "result": {"thread": {"id": "codex-image-thread"}}})
        elif method == "turn/start":
            for item in msg.get("params", {}).get("input", []):
                if item.get("type") == "text":
                    prompt = item.get("text", "")
                elif item.get("type") == "localImage":
                    images.append(item.get("path", ""))
            break
    record(prompt, images, 0, args)
    emit({"method": "item/completed", "params": {"item": {"id": "m1", "type": "agentMessage", "text": reply_for(prompt)}}})
    emit({"method": "turn/completed", "params": {"turn": {"id": "t1", "status": "completed", "durationMs": 1}}})
    sys.exit(0)

prompt = args[-1] if args else ""
if CLI == "codex":
    images = [args[i + 1] for i, a in enumerate(args[:-1]) if a == "-i"]
    record(prompt, images, 0, args[:-1])
    emit({"type": "thread.started", "thread_id": "codex-image-thread"})
    emit({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": reply_for(prompt)}})
    sys.exit(0)

record(prompt, [], 0, args[:-1])
emit({"type": "system", "subtype": "init", "session_id": "claude-image-session"})
emit({"type": "assistant", "message": {"content": [{"type": "text", "text": reply_for(prompt)}]}})
emit({"type": "result", "subtype": "success", "is_error": False})
"##;

    struct Fixture {
        root: PathBuf,
        log: PathBuf,
        state: DesktopAppState,
        image: String,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn git(root: &Path, args: &[&str]) {
        let out = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn install_mock(root: &Path, log: &Path, state: &DesktopAppState, tool_id: &str, cli: &str) {
        use std::os::unix::fs::PermissionsExt;
        // No `.py` suffix: antigravity must take the default ACP route, as a real `agy` binary does.
        let path = root.join(format!("mock-{cli}"));
        let script = MOCK_CLI
            .replace("__CLI__", cli)
            .replace("__LOG__", &log.to_string_lossy());
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let mut toolchains = lock_or_recover(&state.toolchains);
        let tool = toolchains.iter_mut().find(|t| t.id == tool_id).unwrap();
        tool.available = true;
        tool.binary_path = Some(path.to_string_lossy().into_owned());
    }

    fn route(state: &DesktopAppState, method: &str, path: &str, body: &str) -> J {
        let json = J::parse(&LocalBridgeServer::route_request(state, method, path, body)).unwrap();
        assert_eq!(
            text(&json, "status"),
            "ok",
            "{path}: {}",
            json.to_json_string()
        );
        json
    }

    fn text<'a>(json: &'a J, key: &str) -> &'a str {
        json.get(key).and_then(J::as_str).unwrap_or("")
    }

    fn fixture() -> Fixture {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "chiasma-image-e2e-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "--initial-branch=main"]);
        git(
            &root,
            &[
                "-c",
                "user.name=QA",
                "-c",
                "user.email=qa@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "fixture",
            ],
        );
        let log = root.join("image-calls.jsonl");
        let state = DesktopAppState::new(root.to_str().unwrap());
        install_mock(&root, &log, &state, "claude_code", "claude");
        install_mock(&root, &log, &state, "codex", "codex");
        install_mock(&root, &log, &state, "antigravity", "agy");
        // Paste the clipboard image the way the composer does before sending.
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
        let saved = route(
            &state,
            "POST",
            "/api/attachments/save",
            &format!(r#"{{"data_url":"{png}","filename":"clipboard.png"}}"#),
        );
        let image = text(&saved, "path").to_string();
        assert!(Path::new(&image).is_file());
        Fixture {
            root,
            log,
            state,
            image,
        }
    }

    fn calls(fx: &Fixture, marker: &str) -> Vec<J> {
        fs::read_to_string(&fx.log)
            .unwrap_or_default()
            .lines()
            .map(|line| J::parse(line).unwrap())
            .filter(|call| text(call, "prompt").contains(marker))
            .collect()
    }

    fn wait_for_calls(fx: &Fixture, marker: &str) -> Vec<J> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let found = calls(fx, marker);
            if !found.is_empty() {
                return found;
            }
            assert!(Instant::now() < deadline, "no CLI call carried {marker}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn mock_cli(provider: &str) -> &'static str {
        match provider {
            "claude_code" => "claude",
            "codex" => "codex",
            _ => "agy",
        }
    }

    /// Every provider sees the saved path in its prompt; Codex and ACP also get the image natively,
    /// and Claude Code may read the attachment directory.
    fn assert_image_delivered(fx: &Fixture, provider: &str, call: &J) {
        let prompt_head: String = text(call, "prompt").chars().take(400).collect();
        let summary = format!("{provider}: {prompt_head}");
        assert_eq!(text(call, "cli"), mock_cli(provider), "{summary}");
        assert!(
            text(call, "prompt").contains("## Attached Screenshots / Images"),
            "{summary}"
        );
        assert!(text(call, "prompt").contains(&fx.image), "{summary}");
        let images: Vec<&str> = call
            .get("images")
            .and_then(J::as_array)
            .map(|items| items.iter().filter_map(J::as_str).collect())
            .unwrap_or_default();
        let image_blocks = call.get("image_blocks").and_then(J::as_u64).unwrap_or(0);
        match provider {
            "codex" => assert_eq!(images, vec![fx.image.as_str()], "{summary}"),
            "antigravity" => assert_eq!(image_blocks, 1, "{summary}"),
            _ => {
                let dir = Path::new(&fx.image)
                    .parent()
                    .unwrap()
                    .to_string_lossy()
                    .to_string();
                let args = call.get("args").map(J::to_json_string).unwrap_or_default();
                assert!(
                    args.contains(&format!(r#""--add-dir","{dir}""#)),
                    "{summary}"
                );
            }
        }
    }

    fn drive_until_complete(fx: &Fixture, goal: bool, sid: &str) -> J {
        let (target, key) = if goal {
            ("/api/goals", "goals")
        } else {
            ("/api/orchestrator", "runs")
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if goal {
                fx.state.goals.tick(&fx.state);
            } else {
                fx.state.orchestrator.tick(&fx.state);
            }
            let listed = route(&fx.state, "GET", &format!("{target}?session_id={sid}"), "");
            if let Some(item) = listed
                .get(key)
                .and_then(J::as_array)
                .and_then(|items| items.last())
            {
                let status = text(item, "status");
                if status == "complete" {
                    return item.clone();
                }
                assert!(
                    !matches!(status, "failed" | "needs_input" | "paused"),
                    "{}",
                    item.to_json_string()
                );
            }
            assert!(Instant::now() < deadline, "{sid} did not complete");
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn composer_message(marker: &str) -> String {
        format!("[添付コンテキスト: image:clipboard.png] {marker} 画像の表示崩れを直して")
    }

    #[test]
    fn direct_and_subagent_turns_receive_the_clipboard_image_on_every_provider() {
        for provider in PROVIDERS {
            let fx = fixture();
            let parent = format!("img-direct-{provider}");
            let direct_marker = format!("DIRECT-{provider}");
            let body = J::Object(
                vec![
                    ("session_id".into(), J::Str(parent.clone())),
                    ("title".into(), J::Str("画像確認".into())),
                    ("prompt".into(), J::Str(composer_message(&direct_marker))),
                    ("agent".into(), J::Str(provider.into())),
                    ("base_branch".into(), J::Str("main".into())),
                    ("worktree_mode".into(), J::Str("current_branch".into())),
                    ("worktree_dep_strategy".into(), J::Str("skip".into())),
                    (
                        "image_paths".into(),
                        J::Array(vec![J::Str(fx.image.clone())]),
                    ),
                ]
                .into_iter()
                .collect(),
            );
            route(
                &fx.state,
                "POST",
                "/api/session/run",
                &body.to_json_string(),
            );
            let direct = wait_for_calls(&fx, &direct_marker);
            assert_image_delivered(&fx, provider, &direct[0]);

            // The parent agent hands the attached image to an isolated subagent through MCP.
            let subagent_marker = format!("SUBAGENT-{provider}");
            let mcp = J::Object(
                vec![
                    ("tool".into(), J::Str("kanban_spawn_subagent".into())),
                    (
                        "arguments".into(),
                        J::Object(
                            vec![
                                ("session_id".into(), J::Str(format!("img-sub-{provider}"))),
                                ("parent_session_id".into(), J::Str(parent.clone())),
                                ("agent".into(), J::Str(provider.into())),
                                (
                                    "prompt".into(),
                                    J::Str(format!("{subagent_marker} 添付画像の崩れを調べて")),
                                ),
                                (
                                    "image_paths".into(),
                                    J::Array(vec![J::Str(fx.image.clone())]),
                                ),
                            ]
                            .into_iter()
                            .collect(),
                        ),
                    ),
                ]
                .into_iter()
                .collect(),
            );
            route(&fx.state, "POST", "/mcp", &mcp.to_json_string());
            let subagent = wait_for_calls(&fx, &subagent_marker);
            assert_image_delivered(&fx, provider, &subagent[0]);
            let _ = fx.state.stop_session(&parent);
            let _ = fx.state.stop_session(&format!("img-sub-{provider}"));
        }
    }

    #[test]
    fn orchestrator_planner_worker_and_judge_turns_receive_the_clipboard_image_on_every_provider() {
        for provider in PROVIDERS {
            let fx = fixture();
            let sid = format!("img-orch-{provider}");
            let marker = format!("ORCH-{provider}");
            let message = composer_message(&marker);
            let body = J::Object(
                vec![
                    ("session_id".into(), J::Str(sid.clone())),
                    ("title".into(), J::Str("画像確認".into())),
                    ("prompt".into(), J::Str(message.clone())),
                    ("message".into(), J::Str(message)),
                    ("orchestrator_agent".into(), J::Str(provider.into())),
                    ("orchestrator_model".into(), J::Str("default@low".into())),
                    ("worker_agent".into(), J::Str(provider.into())),
                    ("worker_model".into(), J::Str("default@low".into())),
                    ("base_branch".into(), J::Str("main".into())),
                    ("approval_mode".into(), J::Str("full_auto".into())),
                    // Keep the judge turn even though the deterministic gate passes on an empty diff.
                    ("skip_review_on_pass".into(), J::Bool(false)),
                    (
                        "image_paths".into(),
                        J::Array(vec![J::Str(fx.image.clone())]),
                    ),
                ]
                .into_iter()
                .collect(),
            );
            route(
                &fx.state,
                "POST",
                "/api/orchestrator",
                &body.to_json_string(),
            );
            drive_until_complete(&fx, false, &sid);

            // A resumed judge turn does not repeat the objective, so check every call this run made.
            let turns = calls(&fx, "");
            let phase = |needle: &str| {
                turns
                    .iter()
                    .filter(|c| text(c, "prompt").contains(needle))
                    .count()
            };
            let (planner, worker, judge) = (
                phase("サブタスクへ分解"),
                phase("添付画像の表示崩れを直す"),
                phase("最終判定をJSONのみで返してください"),
            );
            assert!(
                planner >= 1 && worker >= 1 && judge >= 1,
                "{provider}: planner={planner} worker={worker} judge={judge}"
            );
            assert!(turns.iter().any(|c| text(c, "prompt").contains(&marker)));
            for call in &turns {
                assert_image_delivered(&fx, provider, call);
            }
        }
    }

    #[test]
    fn goal_planning_work_and_review_turns_receive_the_clipboard_image_on_every_provider() {
        for provider in PROVIDERS {
            let fx = fixture();
            let sid = format!("img-goal-{provider}");
            let marker = format!("GOAL-{provider}");
            let body = J::Object(
                vec![
                    ("session_id".into(), J::Str(sid.clone())),
                    ("title".into(), J::Str("画像確認".into())),
                    ("prompt".into(), J::Str(composer_message(&marker))),
                    ("agent".into(), J::Str(provider.into())),
                    ("model_spec".into(), J::Str("default@low".into())),
                    ("approval_mode".into(), J::Str("full_auto".into())),
                    ("base_branch".into(), J::Str("main".into())),
                    (
                        "image_paths".into(),
                        J::Array(vec![J::Str(fx.image.clone())]),
                    ),
                ]
                .into_iter()
                .collect(),
            );
            route(&fx.state, "POST", "/api/goals", &body.to_json_string());
            drive_until_complete(&fx, true, &sid);

            let turns = calls(&fx, "");
            assert!(turns.iter().any(|c| text(c, "prompt").contains(&marker)));
            for phase in ["条件チェックリストへ整理", "達成条件を独立に確認"]
            {
                assert!(
                    turns.iter().any(|c| text(c, "prompt").contains(phase)),
                    "{provider}: {phase} turn missing"
                );
            }
            assert!(
                turns.len() >= 3,
                "{provider}: expected planning, work and review turns"
            );
            for call in &turns {
                assert_image_delivered(&fx, provider, call);
            }
        }
    }
}
