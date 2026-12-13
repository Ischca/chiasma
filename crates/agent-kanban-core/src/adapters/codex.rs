use crate::adapters::{AgentAdapter, AgentLaunchCommand, SessionLaunchOptions};
use crate::json::{escape_json_str, JsonValue};
use crate::models::{AgentKind, HarnessMode, SessionMode, StructuredSessionEvent};

const CODEX_DISPLAY_MODEL_ALIASES: &[(&str, &str)] = &[
    ("GPT-6.3-Astra", "gpt-6.3-astra"),
    ("GPT-6.3 Astra", "gpt-6.3-astra"),
    ("GPT-6.2-Astra", "gpt-6.2-astra"),
    ("GPT-6.2 Astra", "gpt-6.2-astra"),
    ("GPT-6.2-Sol", "gpt-6.2-sol"),
    ("GPT-6.2 Sol", "gpt-6.2-sol"),
    ("GPT-6-Astra", "gpt-6-astra"),
    ("GPT-6 Astra", "gpt-6-astra"),
    ("GPT-6.1-Sol", "gpt-6.1-sol"),
    ("GPT-6.1 Sol", "gpt-6.1-sol"),
    ("GPT-6.1-Terra", "gpt-6.1-terra"),
    ("GPT-6.1 Terra", "gpt-6.1-terra"),
    ("GPT-6-Sol", "gpt-6-sol"),
    ("GPT-6 Sol", "gpt-6-sol"),
    ("GPT-6-Luna", "gpt-6-luna"),
    ("GPT-6 Luna", "gpt-6-luna"),
    ("GPT-5.6-Sol", "gpt-5.6-sol"),
    ("GPT-5.6 Sol", "gpt-5.6-sol"),
    ("GPT-5.6-Terra", "gpt-5.6-terra"),
    ("GPT-5.6 Terra", "gpt-5.6-terra"),
    ("GPT-5.6-Luna", "gpt-5.6-luna"),
    ("GPT-5.6 Luna", "gpt-5.6-luna"),
    ("GPT-5.3 Codex", "gpt-5.3-codex"),
    ("GPT-5.3-Codex", "gpt-5.3-codex"),
    ("GPT-5.2 Codex", "gpt-5.2-codex"),
    ("GPT-5.2-Codex", "gpt-5.2-codex"),
    ("GPT-5.1 Codex Max", "gpt-5.1-codex-max"),
];

fn resolve_codex_cli_model(model_label: &str) -> Option<&str> {
    if model_label.is_empty() || model_label == "default" {
        return None;
    }
    if model_label.starts_with("gpt-") || model_label.starts_with("codex-") {
        return Some(model_label);
    }
    CODEX_DISPLAY_MODEL_ALIASES
        .iter()
        .find(|(alias, _)| model_label.contains(alias))
        .map(|(_, canonical)| *canonical)
        .or(Some(model_label))
}

/// Adapter for OpenAI Codex (`codex app-server` JSON-RPC 2.0 over stdio, `codex exec --json`, & PTY CLI).
/// Matches the protocol architecture of `codex-cli` (0.160+) and the OpenAI Codex Desktop App.
pub struct CodexAdapter;

impl CodexAdapter {
    /// Builds the initial JSON-RPC 2.0 `initialize` handshake message for `codex app-server`.
    pub fn build_initialize_request(request_id: u64) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"initialize","params":{{"clientInfo":{{"name":"agent-kanban","version":"0.1.0"}}}}}}"#,
            request_id
        )
    }

    /// Builds a JSON-RPC 2.0 request to start or continue a turn in `codex app-server`.
    pub fn build_app_server_turn_request(
        request_id: u64,
        thread_id: Option<&str>,
        worktree_path: &str,
        prompt: &str,
    ) -> String {
        let cwd = escape_json_str(worktree_path);
        let text = escape_json_str(prompt);
        match thread_id {
            Some(tid) => format!(
                r#"{{"jsonrpc":"2.0","id":{},"method":"turn/start","params":{{"threadId":"{}","cwd":"{}","input":[{{"type":"text","text":"{}"}}]}}}}"#,
                request_id,
                escape_json_str(tid),
                cwd,
                text
            ),
            None => format!(
                r#"{{"jsonrpc":"2.0","id":{},"method":"thread/start","params":{{"cwd":"{}","prompt":"{}"}}}}"#,
                request_id, cwd, text
            ),
        }
    }

    /// Builds a JSON-RPC 2.0 approval response sent over `stdin` when the user approves or denies
    /// an `item/commandExecution/requestApproval` event in the GUI.
    pub fn build_approval_response(request_id: &str, approved: bool) -> String {
        let decision = if approved { "accept" } else { "decline" };
        format!(
            r#"{{"jsonrpc":"2.0","method":"item/commandExecution/respondApproval","params":{{"requestId":"{}","decision":"{}"}}}}"#,
            escape_json_str(request_id),
            decision
        )
    }

    /// Builds a JSON-RPC 2.0 response for a server-initiated `item/commandExecution/requestApproval` request with `id`.
    pub fn build_jsonrpc_approval_response(rpc_id_raw: &str, approved: bool) -> String {
        let decision = if approved { "accept" } else { "decline" };
        format!(
            r#"{{"jsonrpc":"2.0","id":{},"result":{{"decision":"{}"}}}}"#,
            rpc_id_raw, decision
        )
    }

    /// Extracts `(request_id, raw_jsonrpc_id)` if a `codex app-server` approval line is a JSON-RPC request with `id`.
    pub fn extract_approval_rpc_id(line: &str) -> Option<(String, String)> {
        let val = JsonValue::parse(line.trim()).ok()?;
        if val.get("method").and_then(|v| v.as_str()) != Some("item/commandExecution/requestApproval") {
            return None;
        }
        let id_val = val.get("id").filter(|v| !matches!(v, JsonValue::Null))?;
        let rpc_id_raw = match id_val {
            JsonValue::Number(_) | JsonValue::Uint(_) | JsonValue::Int(_) => {
                id_val.as_i64().map(|n| n.to_string())?
            }
            JsonValue::Str(s) => format!("\"{}\"", escape_json_str(s)),
            _ => return None,
        };
        let request_id = val
            .pointer("/params/requestId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| match id_val {
                JsonValue::Str(s) => s.clone(),
                JsonValue::Number(_) | JsonValue::Uint(_) | JsonValue::Int(_) => id_val
                    .as_i64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "req-1".to_string()),
                _ => "req-1".to_string(),
            });
        Some((request_id, rpc_id_raw))
    }

    /// Builds a `codex exec --json -C <worktree_path> "<prompt>"` command for one-shot JSONL streaming.
    pub fn build_exec_json_command(
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
    ) -> AgentLaunchCommand {
        Self::build_exec_json_command_with_options(
            worktree_path,
            prompt,
            resume_session_id,
            None,
            None,
        )
    }

    /// Builds a `codex exec --json` command with explicit model (`-m`), reasoning effort (`-c model_reasoning_effort`), and sandbox/approval mode flags.
    pub fn build_exec_json_command_with_options(
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
    ) -> AgentLaunchCommand {
        Self::build_exec_json_command_with_images(
            worktree_path,
            prompt,
            resume_session_id,
            model_variant,
            approval_mode,
            &[],
        )
    }

    /// Builds a `codex exec --json` command with optional attached image paths (`-i <FILE>`).
    pub fn build_exec_json_command_with_images(
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        image_paths: &[String],
    ) -> AgentLaunchCommand {
        Self::build_exec_json_command_with_launch_options(
            worktree_path,
            prompt,
            &SessionLaunchOptions {
                resume_session_id,
                model_variant,
                approval_mode,
                image_paths,
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: None,
                subagent_model: None,
                chiasma_mcp_only: false,
            },
        )
    }

    pub fn subagent_config_args(spec: &str) -> Vec<String> {
        let (model, effort) = spec.split_once('@').unwrap_or((spec, ""));
        let mut args = Vec::new();
        let model = model.trim();
        if !model.is_empty() && model != "default" {
            let model = crate::json::escape_json_str(model).replace('\u{007f}', "\\u007f");
            args.extend([
                "-c".into(),
                format!("agents.default_subagent_model=\"{model}\""),
            ]);
        }
        if let Some(effort) = Self::cli_effort(effort.trim()) {
            args.extend([
                "-c".into(),
                format!("agents.default_subagent_reasoning_effort=\"{effort}\""),
            ]);
        }
        args
    }

    fn cli_effort(eff: &str) -> Option<&'static str> {
        match eff {
            "minimal" => Some("minimal"),
            "low" | "低" => Some("low"),
            "medium" | "中" => Some("medium"),
            "high" | "高" => Some("high"),
            "xhigh" | "極高" => Some("xhigh"),
            "max" => Some("max"),
            "ultra" => Some("ultra"),
            "persistent" => Some("persistent"),
            _ => None,
        }
    }

    fn format_toml_key(raw: &str) -> String {
        if !raw.is_empty()
            && raw
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            raw.to_string()
        } else {
            format!("\"{}\"", escape_json_str(raw))
        }
    }

    fn append_single_mcp_server_args(args: &mut Vec<String>, key: &str, srv: &JsonValue) {
        if srv.get("disabled").and_then(JsonValue::as_bool) == Some(true)
            || srv.get("enabled").and_then(JsonValue::as_bool) == Some(false)
        {
            return;
        }
        let tkey = Self::format_toml_key(key);
        let url = srv
            .get("url")
            .or_else(|| srv.get("serverUrl"))
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(url_str) = url {
            args.push("-c".into());
            args.push(format!("mcp_servers.{tkey}.url=\"{}\"", escape_json_str(url_str)));
        } else if let Some(cmd) = srv
            .get("command")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            args.push("-c".into());
            args.push(format!("mcp_servers.{tkey}.command=\"{}\"", escape_json_str(cmd)));
            if let Some(arr) = srv.get("args").and_then(JsonValue::as_array) {
                let items: Vec<String> = arr
                    .iter()
                    .filter_map(JsonValue::as_str)
                    .map(|s| format!("\"{}\"", escape_json_str(s)))
                    .collect();
                if !items.is_empty() {
                    args.push("-c".into());
                    args.push(format!("mcp_servers.{tkey}.args=[{}]", items.join(", ")));
                }
            }
        }
        if let Some(env_obj) = srv.get("env").and_then(JsonValue::as_object) {
            for (ek, ev) in env_obj {
                if let Some(ev_str) = ev.as_str() {
                    args.push("-c".into());
                    args.push(format!(
                        "mcp_servers.{tkey}.env.{}=\"{}\"",
                        Self::format_toml_key(ek),
                        escape_json_str(ev_str)
                    ));
                }
            }
        }
    }

    fn mcp_config_args_from_json_path(
        worktree_path: &str,
        mcp_json_path: &std::path::Path,
        skip_project_toml_dedup: bool,
    ) -> Vec<String> {
        let wt = std::path::Path::new(worktree_path);
        let Ok(raw_mcp) = std::fs::read_to_string(mcp_json_path) else {
            return Vec::new();
        };
        let Ok(parsed) = JsonValue::parse(&raw_mcp) else {
            return Vec::new();
        };
        let Some(servers) = parsed.get("mcpServers").and_then(JsonValue::as_object) else {
            return Vec::new();
        };
        let existing_toml = if skip_project_toml_dedup {
            String::new()
        } else {
            std::fs::read_to_string(wt.join(".codex/config.toml")).unwrap_or_default()
        };
        let mut out = Vec::new();
        for (key, srv) in servers {
            let tkey = Self::format_toml_key(key);
            if !skip_project_toml_dedup
                && (existing_toml.contains(&format!("[mcp_servers.{tkey}]"))
                    || existing_toml.contains(&format!("[mcp_servers.{key}]")))
            {
                continue;
            }
            Self::append_single_mcp_server_args(&mut out, key, srv);
        }
        out
    }

    /// Reads `<worktree_path>/.chiasma/mcp.json` and emits `-c mcp_servers.<key>...` flags
    /// for servers not already defined in `<worktree_path>/.codex/config.toml`.
    pub fn mcp_config_args_from_worktree(worktree_path: &str) -> Vec<String> {
        let wt = std::path::Path::new(worktree_path);
        Self::mcp_config_args_from_json_path(worktree_path, &wt.join(".chiasma/mcp.json"), false)
    }

    /// Builds a `codex exec --json` command honoring `SessionLaunchOptions`, appending
    /// Chiasma's outer workspace context only on the initial turn (`resume_session_id.is_none()`).
    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn build_exec_json_command_with_launch_options(
        worktree_path: &str,
        prompt: &str,
        opts: &SessionLaunchOptions,
    ) -> AgentLaunchCommand {
        let mut args = vec!["exec".to_string()];
        let resume_session_id = opts
            .resume_session_id
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let model_variant = opts.model_variant;
        let approval_mode = opts.approval_mode;
        let image_paths = opts.image_paths;

        // Top-level `codex exec` options (`-C`, `--add-dir`, `-s`, `--approve-for-me`) must precede `resume` subcommand in codex-cli 0.160+
        args.push("-C".to_string());
        args.push(worktree_path.to_string());

        if opts.harness_mode == HarnessMode::Strict {
            args.push("--ignore-user-config".to_string());
            args.push("--ignore-rules".to_string());
        }

        if let Some((repo_root, _)) = worktree_path.split_once("/.worktrees/") {
            let git_dir = format!("{}/.git", repo_root);
            if std::path::Path::new(&git_dir).exists() {
                args.push("--add-dir".to_string());
                args.push(git_dir);
            }
            let target_dir = format!("{}/target", repo_root);
            if std::path::Path::new(&target_dir).exists() {
                args.push("--add-dir".to_string());
                args.push(target_dir);
            }
        }

        if let Some(approval) = approval_mode {
            match approval {
                "auto_approve" | "full_auto" => {
                    // `--approve-for-me` automatically routes approvals through the `workspace-write` sandbox
                    // and conflicts with `-s` (`--sandbox`) in codex-cli 0.160+.
                    args.push("--approve-for-me".to_string());
                }
                "danger_full_access" => {
                    args.push("--dangerously-bypass-approvals-and-sandbox".to_string());
                }
                "plan_only" | "read_only" => {
                    args.push("-s".to_string());
                    args.push("read-only".to_string());
                }
                "ask_permission" | "auto_edit" => {
                    args.push("-s".to_string());
                    args.push("workspace-write".to_string());
                }
                _ => {}
            }
        }

        if let Some(sid) = resume_session_id {
            args.push("resume".to_string());
            args.push(sid.to_string());
        }

        for img in image_paths {
            let trimmed = img.trim();
            if !trimmed.is_empty() && std::path::Path::new(trimmed).exists() {
                args.push("-i".to_string());
                args.push(trimmed.to_string());
            }
        }

        args.push("--json".to_string());

        if let Some(raw_spec) = model_variant {
            let (model_label, effort_opt) = match raw_spec.split_once('@') {
                Some((m, eff)) => (m.trim(), Some(eff.trim())),
                None => (raw_spec.trim(), None),
            };
            let cli_model = resolve_codex_cli_model(model_label);
            if let Some(m) = cli_model {
                args.push("-m".to_string());
                args.push(m.to_string());
            }
            if let Some(eff) = effort_opt {
                if let Some(e) = Self::cli_effort(eff) {
                    args.push("-c".to_string());
                    args.push(format!("model_reasoning_effort=\"{}\"", e));
                }
            }
        }

        if let Some(spec) = opts.subagent_model {
            args.extend(Self::subagent_config_args(spec));
        }

        if opts.chiasma_mcp_only {
            args.push("-c".to_string());
            args.push("mcp_servers={}".to_string());
            let wt = std::path::Path::new(worktree_path);
            let chiasma_only = wt.join(".chiasma/chiasma-only-mcp.json");
            let mcp_path = if chiasma_only.exists() {
                chiasma_only
            } else {
                wt.join(".chiasma/mcp.json")
            };
            args.extend(Self::mcp_config_args_from_json_path(
                worktree_path,
                &mcp_path,
                true,
            ));
        } else {
            args.extend(Self::mcp_config_args_from_worktree(worktree_path));
        }

        let effective_prompt = if resume_session_id.is_none() {
            match opts
                .append_system_prompt
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                Some(ctx) if prompt.is_empty() => ctx.to_string(),
                Some(ctx) => format!("{}\n\n{}", ctx, prompt),
                None => prompt.to_string(),
            }
        } else {
            prompt.to_string()
        };

        args.push("--".to_string());
        args.push(effective_prompt);

        AgentLaunchCommand {
            program: "codex".to_string(),
            args,
            cwd: worktree_path.to_string(),
            mode: SessionMode::StructuredStream,
        }
    }
}

impl AgentAdapter for CodexAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }

    fn build_launch_command(
        &self,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
    ) -> AgentLaunchCommand {
        let resume_id = resume_session_id.map(str::trim).filter(|s| !s.is_empty());
        let args = match mode {
            SessionMode::StructuredStream => {
                vec!["app-server".to_string(), "--stdio".to_string()]
            }
            SessionMode::PtyTerminal | SessionMode::WorktreeMcpBridge => {
                let mut pty_args = vec![
                    "--no-alt-screen".to_string(),
                    "-C".to_string(),
                    worktree_path.to_string(),
                ];
                if let Some(sid) = resume_id {
                    pty_args.push("resume".to_string());
                    pty_args.push(sid.to_string());
                }
                if !prompt.is_empty() {
                    pty_args.push("--".to_string());
                    pty_args.push(prompt.to_string());
                }
                pty_args
            }
        };

        AgentLaunchCommand {
            program: "codex".to_string(),
            args,
            cwd: worktree_path.to_string(),
            mode,
        }
    }

    fn parse_stream_line(&self, line: &str) -> Option<StructuredSessionEvent> {
        self.parse_stream_events(line).into_iter().next()
    }

    fn parse_stream_events(&self, line: &str) -> Vec<StructuredSessionEvent> {
        let Ok(val) = JsonValue::parse(line.trim()) else {
            return Vec::new();
        };

        // 0. Handle JSON-RPC 2.0 responses (`id` + `error`/`result`) from `codex app-server`
        if val.get("method").is_none() && val.get("id").is_some() {
            if let Some(err_obj) = val.get("error") {
                let msg = err_obj
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Codex JSON-RPC error")
                    .to_string();
                return vec![StructuredSessionEvent::TurnFailed { error: msg }];
            }
            if let Some(tid) = val
                .pointer("/result/thread/id")
                .or_else(|| val.pointer("/result/threadId"))
                .and_then(|v| v.as_str())
            {
                return vec![StructuredSessionEvent::SystemInit {
                    session_id: tid.to_string(),
                    model: "codex-app-server".to_string(),
                    cwd: ".".to_string(),
                }];
            }
            return Vec::new();
        }

        // 1. Handle `codex app-server` JSON-RPC 2.0 notifications (`method` + `params`)
        if let Some(method) = val.get("method").and_then(|v| v.as_str()) {
            let Some(params) = val.get("params") else {
                return Vec::new();
            };
            match method {
                "thread/started" => {
                    let session_id = params
                        .get("threadId")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if session_id.is_empty() {
                        return Vec::new();
                    }
                    let model = params
                        .get("model")
                        .and_then(|v| v.as_str())
                        .unwrap_or("codex-1")
                        .to_string();
                    let cwd = params
                        .get("cwd")
                        .and_then(|v| v.as_str())
                        .unwrap_or(".")
                        .to_string();
                    return vec![StructuredSessionEvent::SystemInit {
                        session_id,
                        model,
                        cwd,
                    }];
                }
                "item/agentMessage/completed" => {
                    if let Some(text) = params.get("text").and_then(|v| v.as_str()) {
                        return vec![StructuredSessionEvent::AgentMessage {
                            text: text.to_string(),
                        }];
                    }
                    return Vec::new();
                }
                "item/commandExecution/requestApproval" => {
                    let request_id = params
                        .get("requestId")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .or_else(|| {
                            val.get("id").and_then(|v| {
                                v.as_str()
                                    .map(|s| s.to_string())
                                    .or_else(|| v.as_i64().map(|n| n.to_string()))
                            })
                        })
                        .unwrap_or_else(|| "req-1".to_string());
                    let command = params
                        .get("command")
                        .and_then(|v| v.as_str())
                        .unwrap_or("cargo test")
                        .to_string();
                    let reason = params
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Execute verification command in worktree")
                        .to_string();
                    return vec![StructuredSessionEvent::ApprovalRequest {
                        request_id,
                        command_or_tool: command,
                        reason,
                        resolved: false,
                    }];
                }
                "turn/diff/updated" => {
                    let file_path = params
                        .get("filePath")
                        .and_then(|v| v.as_str())
                        .unwrap_or("modified_file")
                        .to_string();
                    let additions = params
                        .get("additions")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32;
                    let deletions = params
                        .get("deletions")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32;
                    let unified_diff = params
                        .get("diff")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    return vec![StructuredSessionEvent::FileDiff {
                        file_path,
                        additions,
                        deletions,
                        unified_diff: crate::truncate_utf8_bytes(&unified_diff, 16384).to_string(),
                    }];
                }
                "item/subagent/started" | "subagent/spawned" => {
                    let id = params
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("subagent-1")
                        .to_string();
                    let name = params
                        .get("name")
                        .or_else(|| params.get("agent"))
                        .or_else(|| params.get("subagent_type"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("codex-worker");
                    let prompt = params
                        .get("prompt")
                        .or_else(|| params.get("description"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Subagent task")
                        .to_string();
                    return vec![StructuredSessionEvent::ToolCall {
                        id,
                        tool_name: format!("Subagent:{}", name),
                        input_summary: crate::truncate_utf8_bytes(&prompt, 400).to_string(),
                    }];
                }
                "turn/completed" => {
                    let duration_ms = params
                        .get("durationMs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    return vec![StructuredSessionEvent::TurnCompleted {
                        duration_ms,
                        cost_usd_micros: None,
                    }];
                }
                "turn/failed" => {
                    let error = params
                        .pointer("/error/message")
                        .or_else(|| params.get("message"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Codex turn failed")
                        .to_string();
                    return vec![StructuredSessionEvent::TurnFailed { error }];
                }
                _ => return Vec::new(),
            }
        }

        // 2. Handle `codex exec --json` JSONL events (`type` field)
        if let Some(event_type) = val.get("type").and_then(|v| v.as_str()) {
            match event_type {
                "thread.started" => {
                    let session_id = val
                        .get("thread_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if session_id.is_empty() {
                        return Vec::new();
                    }
                    return vec![StructuredSessionEvent::SystemInit {
                        session_id,
                        model: "codex-exec".to_string(),
                        cwd: ".".to_string(),
                    }];
                }
                "item.started" | "item.updated" | "item.completed" => {
                    let Some(item) = val.get("item") else {
                        return Vec::new();
                    };
                    let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if event_type == "item.updated" && item_type != "collab_tool_call" {
                        return Vec::new();
                    }
                    match item_type {
                        "agent_message" if event_type == "item.completed" => {
                            if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                                return vec![StructuredSessionEvent::AgentMessage {
                                    text: text.to_string(),
                                }];
                            }
                        }
                        "reasoning" if event_type == "item.completed" => {
                            if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                                if !text.trim().is_empty() {
                                    return vec![StructuredSessionEvent::Thinking {
                                        text: text.to_string(),
                                    }];
                                }
                            }
                        }
                        "command_execution" => {
                            let id = item
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("cmd-1")
                                .to_string();
                            let cmd = item
                                .get("command")
                                .and_then(|v| v.as_str())
                                .unwrap_or("shell")
                                .to_string();
                            if event_type == "item.started" {
                                return vec![StructuredSessionEvent::ToolCall {
                                    id,
                                    tool_name: "command_execution".to_string(),
                                    input_summary: crate::truncate_utf8_bytes(&cmd, 400).to_string(),
                                }];
                            } else {
                                let status = item
                                    .get("status")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let exit_code = item
                                    .get("exit_code")
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(0);
                                let output = item
                                    .get("aggregated_output")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                return vec![StructuredSessionEvent::ToolResult {
                                    tool_use_id: id,
                                    output: crate::truncate_utf8_bytes(output, 16384).to_string(),
                                    is_error: matches!(status, "failed" | "declined")
                                        || exit_code != 0,
                                }];
                            }
                        }
                        "file_change" if event_type == "item.completed" => {
                            if let Some(changes) = item.get("changes").and_then(|v| v.as_array()) {
                                return changes
                                    .iter()
                                    .filter_map(|c| {
                                        let fp = c.get("path").and_then(|v| v.as_str())?;
                                        let kind = c
                                            .get("kind")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("update");
                                        let diff_str = format!("({}) {}", kind, fp);
                                        Some(StructuredSessionEvent::FileDiff {
                                            file_path: fp.to_string(),
                                            additions: 0,
                                            deletions: 0,
                                            unified_diff: crate::truncate_utf8_bytes(
                                                &diff_str, 16384,
                                            )
                                            .to_string(),
                                        })
                                    })
                                    .collect();
                            }
                        }
                        "error" => {
                            return vec![StructuredSessionEvent::StderrLine {
                                text: item.get("message").and_then(|value| value.as_str()).unwrap_or("Codex diagnostic").to_string(),
                            }];
                        }
                        "mcp_tool_call" => {
                            let id = item
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("mcp-1")
                                .to_string();
                            let server = item.get("server").and_then(|v| v.as_str()).unwrap_or("mcp");
                            let tool = item.get("tool").and_then(|v| v.as_str()).unwrap_or("call");
                            if event_type == "item.started" {
                                let args_json = item
                                    .get("arguments")
                                    .map(|v| v.to_json_string())
                                    .unwrap_or_default();
                                return vec![StructuredSessionEvent::ToolCall {
                                    id,
                                    tool_name: format!("MCP:{}:{}", server, tool),
                                    input_summary: crate::truncate_utf8_bytes(&args_json, 400)
                                        .to_string(),
                                }];
                            } else {
                                let has_err = item.get("error").map(|v| !matches!(v, JsonValue::Null)).unwrap_or(false);
                                let out_str = item
                                    .get("error")
                                    .filter(|v| !matches!(v, JsonValue::Null))
                                    .or_else(|| item.get("result"))
                                    .map(|v| v.to_json_string())
                                    .unwrap_or_default();
                                return vec![StructuredSessionEvent::ToolResult {
                                    tool_use_id: id,
                                    output: crate::truncate_utf8_bytes(&out_str, 16384)
                                        .to_string(),
                                    is_error: has_err,
                                }];
                            }
                        }
                        "collab_tool_call" => {
                            let field = |key| item.get(key).and_then(JsonValue::as_str).unwrap_or("");
                            let spawn = field("tool") == "spawn_agent";
                            let call_id = if spawn { field("id") } else { "" };
                            let prompt = if spawn { field("prompt") } else { "" };
                            let states = item.get("agents_states");
                            let ids = item.get("receiver_thread_ids").and_then(JsonValue::as_array)
                                .unwrap_or(&[]).iter().filter_map(JsonValue::as_str);
                            let mut updates = Vec::new();
                            for id in ids {
                                let state = states.and_then(|states| states.get(id));
                                let status = state.and_then(|state| state.get("status")).and_then(JsonValue::as_str);
                                let result = state.and_then(|state| state.get("message")).and_then(JsonValue::as_str);
                                updates.push(StructuredSessionEvent::SubagentUpdate {
                                    id: id.into(), call_id: call_id.into(),
                                    status: status.unwrap_or(if spawn { "running" } else { "" }).into(),
                                    prompt: prompt.into(), result: result.unwrap_or_default().into(), log: None,
                                });
                            }
                            if updates.is_empty() && spawn {
                                updates.push(StructuredSessionEvent::SubagentUpdate {
                                    id: String::new(), call_id: call_id.into(),
                                    status: if field("status") == "failed" { "failed" } else { "running" }.into(),
                                    prompt: prompt.into(), result: String::new(), log: None,
                                });
                            }
                            return updates;
                        }
                        "subagent" | "agent_call" | "spawn_agent" => {
                            let id = item
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("subagent-1")
                                .to_string();
                            let name = item
                                .get("name")
                                .or_else(|| item.get("agent"))
                                .or_else(|| item.get("subagent_type"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("codex-subagent");
                            let summary = item
                                .get("description")
                                .or_else(|| item.get("prompt"))
                                .or_else(|| item.get("command"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("Subagent execution")
                                .to_string();
                            return vec![StructuredSessionEvent::ToolCall {
                                id,
                                tool_name: format!("Subagent:{}", name),
                                input_summary: crate::truncate_utf8_bytes(&summary, 400)
                                    .to_string(),
                            }];
                        }
                        _ => {}
                    }
                }
                "error" => {
                    let text = val.pointer("/error/message")
                        .or_else(|| val.get("message"))
                        .and_then(|value| value.as_str())
                        .unwrap_or("Codex diagnostic")
                        .to_string();
                    return vec![StructuredSessionEvent::StderrLine { text }];
                }
                "turn.failed" => {
                    let error = val
                        .pointer("/error/message")
                        .or_else(|| val.get("message"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Codex execution failed")
                        .to_string();
                    return vec![StructuredSessionEvent::TurnFailed { error }];
                }
                "turn.completed" => {
                    return vec![StructuredSessionEvent::TurnCompleted {
                        duration_ms: 0,
                        cost_usd_micros: None,
                    }];
                }
                _ => {}
            }
        }

        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpt_6_3_astra_display_name_and_variant_resolve_to_cli_args() {
        assert_eq!(resolve_codex_cli_model("GPT-6.3 Astra"), Some("gpt-6.3-astra"));
        assert_eq!(resolve_codex_cli_model("GPT-6.3-Astra"), Some("gpt-6.3-astra"));

        let cmd = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "hi",
            &SessionLaunchOptions {
                model_variant: Some("gpt-6.3-astra@xhigh"),
                ..Default::default()
            },
        );
        let m = cmd.args.iter().position(|a| a == "-m").expect("-m flag");
        assert_eq!(cmd.args[m + 1], "gpt-6.3-astra");
        assert!(cmd.args.iter().any(|a| a == "model_reasoning_effort=\"xhigh\""));
    }

    #[test]
    fn persistent_effort_reaches_cli_and_native_subagent_config_unchanged() {
        let cmd = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "hi",
            &SessionLaunchOptions {
                model_variant: Some("gpt-6.3-astra@persistent"),
                ..Default::default()
            },
        );
        assert!(cmd.args.iter().any(|a| a == "model_reasoning_effort=\"persistent\""));
        // Native subagents are worker-style runs, so persistent is passed through, not rounded down.
        let child = CodexAdapter::subagent_config_args("gpt-6.3-astra@persistent");
        assert!(child
            .iter()
            .any(|a| a == "agents.default_subagent_reasoning_effort=\"persistent\""));
    }

    #[test]
    fn gpt_6_1_terra_display_name_and_variant_resolve_to_cli_args() {
        assert_eq!(resolve_codex_cli_model("GPT-6.1 Terra"), Some("gpt-6.1-terra"));
        assert_eq!(resolve_codex_cli_model("GPT-6.1-Terra"), Some("gpt-6.1-terra"));

        let cmd = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "hi",
            &SessionLaunchOptions {
                model_variant: Some("gpt-6.1-terra@medium"),
                ..Default::default()
            },
        );
        let m = cmd.args.iter().position(|a| a == "-m").expect("-m flag");
        assert_eq!(cmd.args[m + 1], "gpt-6.1-terra");
        assert!(cmd.args.iter().any(|a| a == "model_reasoning_effort=\"medium\""));
    }

    #[test]
    fn test_diagnostics_do_not_terminate_a_turn() {
        for line in [
            r#"{"type":"error","message":"Reconnecting"}"#,
            r#"{"type":"item.completed","item":{"type":"error","message":"Invalid optional setting"}}"#,
        ] {
            assert!(matches!(CodexAdapter.parse_stream_line(line), Some(StructuredSessionEvent::StderrLine { .. })));
        }
        assert!(matches!(
            CodexAdapter.parse_stream_line(r#"{"type":"turn.failed","error":{"message":"model_not_found"}}"#),
            Some(StructuredSessionEvent::TurnFailed { .. })
        ));
    }

    #[test]
    fn test_codex_app_server_jsonrpc_and_exec_jsonl_parsing() {
        let adapter = CodexAdapter;
        let line = r#"{"jsonrpc":"2.0","method":"item/commandExecution/requestApproval","params":{"requestId":"apr-9","command":"cargo test --workspace","reason":"Run unit test suite"}}"#;
        let event = adapter
            .parse_stream_line(line)
            .expect("should parse codex approval event");

        assert_eq!(
            event,
            StructuredSessionEvent::ApprovalRequest {
                request_id: "apr-9".to_string(),
                command_or_tool: "cargo test --workspace".to_string(),
                reason: "Run unit test suite".to_string(),
                resolved: false,
            }
        );

        let exec_line = r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"Diff review passed with 0 warnings."}}"#;
        let exec_event = adapter
            .parse_stream_line(exec_line)
            .expect("should parse codex exec jsonl event");
        assert_eq!(
            exec_event,
            StructuredSessionEvent::AgentMessage {
                text: "Diff review passed with 0 warnings.".to_string()
            }
        );

        let subagent_line = r#"{"type":"item.started","item":{"id":"sub_42","type":"subagent","name":"test-runner","description":"Run integration tests in parallel"}}"#;
        let sub_event = adapter
            .parse_stream_line(subagent_line)
            .expect("should parse codex subagent event");
        assert_eq!(
            sub_event,
            StructuredSessionEvent::ToolCall {
                id: "sub_42".to_string(),
                tool_name: "Subagent:test-runner".to_string(),
                input_summary: "Run integration tests in parallel".to_string(),
            }
        );

        let turn1 = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "Inspect bug",
            &SessionLaunchOptions {
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: Some("[Chiasma Workspace Context]"),
                ..Default::default()
            },
        );
        assert!(turn1
            .args
            .last()
            .unwrap()
            .contains("[Chiasma Workspace Context]"));

        let turn2 = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "Follow up",
            &SessionLaunchOptions {
                resume_session_id: Some("thr_1"),
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: Some("[Chiasma Workspace Context]"),
                ..Default::default()
            },
        );
        assert_eq!(turn2.args.last().unwrap(), "Follow up");

        let full_auto = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "Auto fix",
            &SessionLaunchOptions {
                approval_mode: Some("full_auto"),
                harness_mode: HarnessMode::NativeFirst,
                ..Default::default()
            },
        );
        assert!(full_auto.args.contains(&"--approve-for-me".to_string()));
        assert!(!full_auto.args.contains(&"-s".to_string()));

        let blank_resume = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "Fresh prompt",
            &SessionLaunchOptions {
                resume_session_id: Some("   "),
                append_system_prompt: Some("CTX"),
                ..Default::default()
            },
        );
        assert!(!blank_resume.args.contains(&"resume".to_string()));
        assert!(blank_resume.args.last().unwrap().contains("CTX"));

        assert_eq!(
            CodexAdapter::extract_approval_rpc_id(
                r#"{"jsonrpc":"2.0","id":42,"method":"item/commandExecution/requestApproval","params":{"command":"ls"}}"#
            ),
            Some(("42".to_string(), "42".to_string()))
        );

        let failed_cmd = CodexAdapter.parse_stream_events(
            r#"{"type":"item.completed","item":{"type":"command_execution","id":"cmd-null-exit","command":"false","status":"failed","exit_code":null,"aggregated_output":"boom"}}"#,
        );
        assert_eq!(
            failed_cmd,
            vec![StructuredSessionEvent::ToolResult {
                tool_use_id: "cmd-null-exit".to_string(),
                output: "boom".to_string(),
                is_error: true,
            }]
        );

        let tmp_wt = std::env::temp_dir().join(format!("chiasma-codex-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_wt);
        std::fs::create_dir_all(tmp_wt.join(".chiasma")).unwrap();
        std::fs::create_dir_all(tmp_wt.join(".codex")).unwrap();
        std::fs::write(
            tmp_wt.join(".chiasma/mcp.json"),
            r#"{"mcpServers":{"chiasma-mcp":{"command":"/usr/local/bin/chiasma","args":["--mcp-stdio"]},"already-in-toml":{"command":"/bin/true"}}}"#,
        )
        .unwrap();
        std::fs::write(
            tmp_wt.join(".codex/config.toml"),
            "[mcp_servers.already-in-toml]\ncommand = \"/bin/true\"\n",
        )
        .unwrap();
        let mcp_args = CodexAdapter::mcp_config_args_from_worktree(tmp_wt.to_str().unwrap());
        let joined = mcp_args.join(" ");
        assert!(joined.contains(r#"mcp_servers.chiasma-mcp.command="/usr/local/bin/chiasma""#));
        assert!(joined.contains(r#"mcp_servers.chiasma-mcp.args=["--mcp-stdio"]"#));
        assert!(!joined.contains("already-in-toml"));
        let _ = std::fs::remove_dir_all(&tmp_wt);
    }

    #[test]
    fn test_codex_chiasma_mcp_only_resets_global_mcp_servers() {
        let mcp_only = CodexAdapter::build_exec_json_command_with_launch_options(
            "/tmp/wt",
            "Plan JSON",
            &SessionLaunchOptions {
                approval_mode: Some("plan_only"),
                chiasma_mcp_only: true,
                ..Default::default()
            },
        );
        assert!(mcp_only
            .args
            .windows(2)
            .any(|pair| pair == ["-c", "mcp_servers={}"]));
    }
}
