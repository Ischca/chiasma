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

/// Launch plan for OpenAI Codex: either non-interactive `codex exec --json`
/// or bidirectional `codex app-server --stdio` for interactive card approvals (`ask_permission`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexLaunchPlan {
    Exec(AgentLaunchCommand),
    AppServer(CodexAppServerLaunch),
}

impl CodexLaunchPlan {
    pub fn set_program(&mut self, program: String) {
        match self {
            Self::Exec(cmd) => cmd.program = program,
            Self::AppServer(launch) => launch.command.program = program,
        }
    }

    pub fn command(&self) -> &AgentLaunchCommand {
        match self {
            Self::Exec(cmd) => cmd,
            Self::AppServer(launch) => &launch.command,
        }
    }
}

/// Handshake and turn payload for `codex app-server --stdio`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexAppServerLaunch {
    pub command: AgentLaunchCommand,
    pub initialize_request: String,
    pub initialized_notification: String,
    pub thread_request: String,
    pub turn_request_template: String,
}

/// Metadata extracted from a server-initiated JSON-RPC approval request in `codex app-server`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexApprovalRpcInfo {
    pub request_id: String,
    pub rpc_id_raw: String,
    pub method: String,
    pub permissions_json: Option<String>,
}

pub const CODEX_THREAD_ID_PLACEHOLDER: &str = "__CHIASMA_CODEX_THREAD_ID__";

/// Adapter for OpenAI Codex (`codex app-server` JSON-RPC 2.0 over stdio, `codex exec --json`, & PTY CLI).
/// Matches the protocol architecture of `codex-cli` (0.160+) and the OpenAI Codex Desktop App.
pub struct CodexAdapter;

impl CodexAdapter {
    /// Builds the initial JSON-RPC 2.0 `initialize` handshake message for `codex app-server`.
    pub fn build_initialize_request(request_id: u64) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"initialize","params":{{"clientInfo":{{"name":"agent-kanban","version":"0.1.0"}},"capabilities":{{"experimentalApi":true}}}}}}"#,
            request_id
        )
    }

    /// Builds the JSON-RPC 2.0 `initialized` notification required after `initialize` succeeds.
    pub fn build_initialized_notification() -> String {
        r#"{"jsonrpc":"2.0","method":"initialized"}"#.to_string()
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

    /// Builds a JSON-RPC 2.0 response for a server-initiated `codex app-server` approval request with `id`.
    pub fn build_jsonrpc_approval_response(rpc_id_raw: &str, approved: bool) -> String {
        Self::build_jsonrpc_approval_response_with_policy(
            "item/commandExecution/requestApproval",
            rpc_id_raw,
            None,
            approved,
            false,
        )
    }

    /// Builds a method-aware JSON-RPC 2.0 response for a server-initiated `codex app-server` approval request.
    pub fn build_jsonrpc_approval_response_with_policy(
        method: &str,
        rpc_id_raw: &str,
        permissions_json: Option<&str>,
        approved: bool,
        allow_always: bool,
    ) -> String {
        match method {
            "item/permissions/requestApproval" => {
                let perms = if approved {
                    permissions_json.filter(|s| !s.trim().is_empty()).unwrap_or("{}")
                } else {
                    "{}"
                };
                let scope = if approved && allow_always { "session" } else { "turn" };
                format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"permissions":{},"scope":"{}"}}}}"#,
                    rpc_id_raw, perms, scope
                )
            }
            "mcpServer/elicitation/request" => {
                let action = if approved { "accept" } else { "decline" };
                format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"action":"{}","content":null,"_meta":null}}}}"#,
                    rpc_id_raw, action
                )
            }
            "execCommandApproval" | "applyPatchApproval" => {
                let decision = if approved {
                    if allow_always {
                        r#""approved_for_session""#
                    } else {
                        r#""approved""#
                    }
                } else {
                    r#"{"denied":{"rejection":"User declined in Chiasma"}}"#
                };
                format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"decision":{}}}}}"#,
                    rpc_id_raw, decision
                )
            }
            _ => {
                let decision = if approved {
                    if allow_always {
                        "acceptForSession"
                    } else {
                        "accept"
                    }
                } else {
                    "decline"
                };
                format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"decision":"{}"}}}}"#,
                    rpc_id_raw, decision
                )
            }
        }
    }

    fn is_approval_request_method(method: &str) -> bool {
        matches!(
            method,
            "item/commandExecution/requestApproval"
                | "item/fileChange/requestApproval"
                | "item/permissions/requestApproval"
                | "mcpServer/elicitation/request"
                | "execCommandApproval"
                | "applyPatchApproval"
        )
    }

    /// Extracts `(request_id, raw_jsonrpc_id)` if a `codex app-server` approval line is a JSON-RPC request with `id`.
    pub fn extract_approval_rpc_id(line: &str) -> Option<(String, String)> {
        Self::extract_approval_rpc_info(line).map(|info| (info.request_id, info.rpc_id_raw))
    }

    /// Extracts full approval RPC metadata if a `codex app-server` line is a server-initiated approval request with `id`.
    pub fn extract_approval_rpc_info(line: &str) -> Option<CodexApprovalRpcInfo> {
        let val = JsonValue::parse(line.trim()).ok()?;
        let method = val.get("method").and_then(|v| v.as_str())?;
        if !Self::is_approval_request_method(method) {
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
            .or_else(|| val.pointer("/params/approvalId"))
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
        let permissions_json = val.pointer("/params/permissions").map(JsonValue::to_json_string);
        Some(CodexApprovalRpcInfo {
            request_id,
            rpc_id_raw,
            method: method.to_string(),
            permissions_json,
        })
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
        chiasma_only: bool,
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
        let existing_toml = if chiasma_only {
            String::new()
        } else {
            std::fs::read_to_string(wt.join(".codex/config.toml")).unwrap_or_default()
        };
        let mut out = Vec::new();
        for (key, srv) in servers {
            if chiasma_only && key != "chiasma-mcp" {
                continue;
            }
            let tkey = Self::format_toml_key(key);
            if !chiasma_only
                && (existing_toml.contains(&format!("[mcp_servers.{tkey}]"))
                    || existing_toml.contains(&format!("[mcp_servers.{key}]")))
            {
                continue;
            }
            Self::append_single_mcp_server_args(&mut out, key, srv);
        }
        out
    }

    fn collect_toml_mcp_server_keys(toml_str: &str) -> Vec<String> {
        let mut keys = Vec::new();
        for raw_line in toml_str.lines() {
            let line = raw_line.trim();
            if let Some(rest) = line.strip_prefix("[mcp_servers.") {
                if let Some(end) = rest.find(']') {
                    let key_part = rest[..end].trim();
                    let base = key_part.split('.').next().unwrap_or("").trim();
                    let unquoted = base.trim_matches('"').trim_matches('\'');
                    if !unquoted.is_empty() && !keys.iter().any(|k| k == unquoted) {
                        keys.push(unquoted.to_string());
                    }
                }
            }
        }
        keys
    }

    fn append_disabled_external_mcp_args(
        args: &mut Vec<String>,
        worktree_path: &str,
        include_user_codex_home: bool,
    ) {
        let mut seen = std::collections::BTreeSet::new();
        let wt_toml = std::path::Path::new(worktree_path).join(".codex/config.toml");
        if let Ok(raw) = std::fs::read_to_string(wt_toml) {
            for k in Self::collect_toml_mcp_server_keys(&raw) {
                if k != "chiasma-mcp" {
                    seen.insert(k);
                }
            }
        }
        if include_user_codex_home {
            if let Some(codex_home) = crate::env_config::codex_home_dir() {
                let user_toml = codex_home.join("config.toml");
                if let Ok(raw) = std::fs::read_to_string(user_toml) {
                    for k in Self::collect_toml_mcp_server_keys(&raw) {
                        if k != "chiasma-mcp" {
                            seen.insert(k);
                        }
                    }
                }
            }
        }
        for key in seen {
            args.push("-c".to_string());
            args.push(format!("mcp_servers.{}.enabled=false", Self::format_toml_key(&key)));
        }
    }

    /// Reads `<worktree_path>/.chiasma/mcp.json` and emits `-c mcp_servers.<key>...` flags
    /// for servers not already defined in `<worktree_path>/.codex/config.toml`.
    pub fn mcp_config_args_from_worktree(worktree_path: &str) -> Vec<String> {
        let wt = std::path::Path::new(worktree_path);
        Self::mcp_config_args_from_json_path(worktree_path, &wt.join(".chiasma/mcp.json"), false)
    }

    fn worktree_writable_roots(worktree_path: &str) -> Vec<String> {
        let mut roots = Vec::new();
        if let Some((repo_root, _)) = worktree_path.split_once("/.worktrees/") {
            for suffix in [".git", "target"] {
                let dir = format!("{}/{}", repo_root, suffix);
                if std::path::Path::new(&dir).exists() {
                    roots.push(dir);
                }
            }
        }
        roots
    }

    fn resolve_model_and_effort(model_variant: Option<&str>) -> (Option<&str>, Option<&'static str>) {
        let Some(raw_spec) = model_variant else {
            return (None, None);
        };
        let (model_label, effort_opt) = match raw_spec.split_once('@') {
            Some((m, eff)) => (m.trim(), Some(eff.trim())),
            None => (raw_spec.trim(), None),
        };
        let cli_model = resolve_codex_cli_model(model_label);
        let cli_effort = effort_opt.and_then(Self::cli_effort);
        (cli_model, cli_effort)
    }

    fn append_disabled_user_mcp_args_for_strict(
        args: &mut Vec<String>,
        worktree_path: &str,
    ) {
        let Some(codex_home) = crate::env_config::codex_home_dir() else {
            return;
        };
        let Ok(raw_user) = std::fs::read_to_string(codex_home.join("config.toml")) else {
            return;
        };
        let wt = std::path::Path::new(worktree_path);
        let wt_toml = std::fs::read_to_string(wt.join(".codex/config.toml")).unwrap_or_default();
        let wt_toml_keys: std::collections::BTreeSet<String> =
            Self::collect_toml_mcp_server_keys(&wt_toml).into_iter().collect();
        let chiasma_mcp_keys: std::collections::BTreeSet<String> =
            std::fs::read_to_string(wt.join(".chiasma/mcp.json"))
                .ok()
                .and_then(|raw| JsonValue::parse(&raw).ok())
                .and_then(|v| v.get("mcpServers").and_then(JsonValue::as_object).cloned())
                .map(|obj| obj.keys().cloned().collect())
                .unwrap_or_default();
        for key in Self::collect_toml_mcp_server_keys(&raw_user) {
            if !wt_toml_keys.contains(&key) && !chiasma_mcp_keys.contains(&key) {
                args.push("-c".to_string());
                args.push(format!("mcp_servers.{}.enabled=false", Self::format_toml_key(&key)));
            }
        }
    }

    fn append_mcp_and_subagent_config_args(
        args: &mut Vec<String>,
        worktree_path: &str,
        opts: &SessionLaunchOptions,
        include_user_codex_home: bool,
    ) {
        if let Some(spec) = opts.subagent_model {
            args.extend(Self::subagent_config_args(spec));
        }

        if opts.chiasma_mcp_only {
            args.push("-c".to_string());
            args.push("mcp_servers={}".to_string());
            Self::append_disabled_external_mcp_args(args, worktree_path, include_user_codex_home);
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
            if opts.harness_mode == HarnessMode::Strict && include_user_codex_home {
                Self::append_disabled_user_mcp_args_for_strict(args, worktree_path);
            }
            args.extend(Self::mcp_config_args_from_worktree(worktree_path));
        }
    }

    /// Chooses the appropriate Codex launch mode for `opts.approval_mode`:
    /// - `auto_approve` / `plan_only` / `danger_full_access` -> non-interactive `codex exec --json`
    /// - `ask_permission` / `auto_edit` / unspecified / unrecognized -> bidirectional `codex app-server --stdio`
    pub fn build_launch_plan_with_options(
        worktree_path: &str,
        prompt: &str,
        opts: &SessionLaunchOptions,
    ) -> CodexLaunchPlan {
        let mode = opts
            .approval_mode
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("ask_permission");
        if matches!(
            mode,
            "auto_approve" | "full_auto" | "plan_only" | "read_only" | "danger_full_access"
        ) {
            CodexLaunchPlan::Exec(Self::build_exec_json_command_with_launch_options(
                worktree_path,
                prompt,
                opts,
            ))
        } else {
            CodexLaunchPlan::AppServer(Self::build_app_server_launch_with_options(
                worktree_path,
                prompt,
                opts,
            ))
        }
    }

    fn resolve_app_server_policies(approval_mode: Option<&str>) -> (&'static str, &'static str) {
        match approval_mode.map(str::trim) {
            Some("plan_only" | "read_only") => ("never", "read-only"),
            Some("auto_approve" | "full_auto") => ("never", "workspace-write"),
            Some("danger_full_access") => ("never", "danger-full-access"),
            Some("auto_edit") => ("on-request", "workspace-write"),
            _ => ("untrusted", "workspace-write"),
        }
    }

    fn build_app_server_turn_params_json(
        request_id: &str,
        thread_id_expr: &str,
        worktree_path: &str,
        prompt: &str,
        opts: &SessionLaunchOptions,
    ) -> String {
        let cwd_escaped = escape_json_str(worktree_path);
        let (cli_model, cli_effort) = Self::resolve_model_and_effort(opts.model_variant);
        let (approval_policy, sandbox_mode) = Self::resolve_app_server_policies(opts.approval_mode);
        let model_field = cli_model
            .map(|m| format!(r#","model":"{}""#, escape_json_str(m)))
            .unwrap_or_default();
        let effort_field = cli_effort
            .map(|e| format!(r#","effort":"{}""#, e))
            .unwrap_or_default();

        let sandbox_policy = match sandbox_mode {
            "read-only" => r#"{"type":"readOnly","networkAccess":false}"#.to_string(),
            "danger-full-access" => r#"{"type":"dangerFullAccess"}"#.to_string(),
            _ => {
                let mut writable_roots: Vec<String> = vec![format!("\"{}\"", cwd_escaped)];
                for root in Self::worktree_writable_roots(worktree_path) {
                    writable_roots.push(format!("\"{}\"", escape_json_str(&root)));
                }
                format!(
                    r#"{{"type":"workspaceWrite","writableRoots":[{}],"networkAccess":false,"excludeTmpdirEnvVar":false,"excludeSlashTmp":false}}"#,
                    writable_roots.join(",")
                )
            }
        };

        let mut input_items = vec![format!(
            r#"{{"type":"text","text":"{}","text_elements":[]}}"#,
            escape_json_str(prompt)
        )];
        for img in opts.image_paths {
            let trimmed = img.trim();
            if !trimmed.is_empty() && std::path::Path::new(trimmed).exists() {
                input_items.push(format!(
                    r#"{{"type":"localImage","path":"{}"}}"#,
                    escape_json_str(trimmed)
                ));
            }
        }

        format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"turn/start","params":{{"threadId":"{}","cwd":"{}","approvalPolicy":"{}","approvalsReviewer":"user","sandboxPolicy":{}{}{},"input":[{}]}}}}"#,
            request_id,
            thread_id_expr,
            cwd_escaped,
            approval_policy,
            sandbox_policy,
            model_field,
            effort_field,
            input_items.join(",")
        )
    }

    /// Builds a JSON-RPC 2.0 `turn/start` request for an already-open `codex app-server` thread.
    pub fn build_app_server_turn_request_with_options(
        request_id: i64,
        thread_id: &str,
        worktree_path: &str,
        prompt: &str,
        opts: &SessionLaunchOptions,
    ) -> String {
        Self::build_app_server_turn_params_json(
            &request_id.to_string(),
            &escape_json_str(thread_id),
            worktree_path,
            prompt,
            opts,
        )
    }

    /// Builds a resident `codex app-server --stdio` launch for planner/reviewer turns, honoring
    /// `plan_only` (`read-only` sandbox + `never` approval) and `chiasma_mcp_only`.
    pub fn build_resident_app_server_launch(
        worktree_path: &str,
        prompt: &str,
        opts: &SessionLaunchOptions,
    ) -> CodexAppServerLaunch {
        Self::build_app_server_launch_with_options(worktree_path, prompt, opts)
    }

    /// Builds a `codex app-server --stdio` launch & JSON-RPC 2.0 handshake for interactive approval modes.
    pub fn build_app_server_launch_with_options(
        worktree_path: &str,
        prompt: &str,
        opts: &SessionLaunchOptions,
    ) -> CodexAppServerLaunch {
        let mut args = vec!["app-server".to_string(), "--stdio".to_string()];
        let (cli_model, cli_effort) = Self::resolve_model_and_effort(opts.model_variant);
        if let Some(effort) = cli_effort {
            args.push("-c".to_string());
            args.push(format!("model_reasoning_effort=\"{}\"", effort));
        }
        Self::append_mcp_and_subagent_config_args(&mut args, worktree_path, opts, true);

        let (approval_policy, sandbox_mode) = Self::resolve_app_server_policies(opts.approval_mode);
        let resume_session_id = opts
            .resume_session_id
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let cwd_escaped = escape_json_str(worktree_path);
        let model_field = cli_model
            .map(|m| format!(r#","model":"{}""#, escape_json_str(m)))
            .unwrap_or_default();

        let thread_request = if let Some(sid) = resume_session_id {
            format!(
                r#"{{"jsonrpc":"2.0","id":2,"method":"thread/resume","params":{{"threadId":"{}","cwd":"{}","approvalPolicy":"{}","approvalsReviewer":"user","sandbox":"{}"{}}}}}"#,
                escape_json_str(sid),
                cwd_escaped,
                approval_policy,
                sandbox_mode,
                model_field
            )
        } else {
            let dev_instr_field = opts
                .append_system_prompt
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|ctx| format!(r#","developerInstructions":"{}""#, escape_json_str(ctx)))
                .unwrap_or_default();
            format!(
                r#"{{"jsonrpc":"2.0","id":2,"method":"thread/start","params":{{"cwd":"{}","approvalPolicy":"{}","approvalsReviewer":"user","sandbox":"{}"{}{}}}}}"#,
                cwd_escaped, approval_policy, sandbox_mode, model_field, dev_instr_field
            )
        };

        let turn_request_template = Self::build_app_server_turn_params_json(
            "3",
            CODEX_THREAD_ID_PLACEHOLDER,
            worktree_path,
            prompt,
            opts,
        );

        CodexAppServerLaunch {
            command: AgentLaunchCommand {
                program: "codex".to_string(),
                args,
                cwd: worktree_path.to_string(),
                mode: SessionMode::StructuredStream,
            },
            initialize_request: Self::build_initialize_request(1),
            initialized_notification: Self::build_initialized_notification(),
            thread_request,
            turn_request_template,
        }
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

        // Top-level `codex exec` options (`-C`, `--add-dir`, `-s`, `-c`) must precede `resume` subcommand in codex-cli 0.160+
        args.push("-C".to_string());
        args.push(worktree_path.to_string());

        if opts.harness_mode == HarnessMode::Strict {
            args.push("--ignore-user-config".to_string());
            args.push("--ignore-rules".to_string());
        } else if opts.chiasma_mcp_only {
            args.push("--ignore-user-config".to_string());
        }

        for dir in Self::worktree_writable_roots(worktree_path) {
            args.push("--add-dir".to_string());
            args.push(dir);
        }

        match approval_mode.map(str::trim).filter(|s| !s.is_empty()) {
            Some("auto_approve" | "full_auto") => {
                // Explicitly pin `workspace-write` + `approval_policy="never"` so user
                // `~/.codex/config.toml` interactive approval settings cannot block non-interactive `exec`.
                args.push("-s".to_string());
                args.push("workspace-write".to_string());
                args.push("-c".to_string());
                args.push("approval_policy=\"never\"".to_string());
            }
            Some("danger_full_access") => {
                args.push("--dangerously-bypass-approvals-and-sandbox".to_string());
            }
            Some("plan_only" | "read_only") => {
                // Maintain `read-only` sandbox while overriding interactive `approval_policy`
                // so read-only commands/MCP calls do not fail in non-interactive `exec`.
                args.push("-s".to_string());
                args.push("read-only".to_string());
                args.push("-c".to_string());
                args.push("approval_policy=\"never\"".to_string());
            }
            Some("ask_permission" | "auto_edit" | _) | None => {
                // Never silently downgrade unspecified/unrecognized approval modes to `approval_policy="never"`.
                args.push("-s".to_string());
                args.push("workspace-write".to_string());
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

        let (cli_model, cli_effort) = Self::resolve_model_and_effort(model_variant);
        if let Some(m) = cli_model {
            args.push("-m".to_string());
            args.push(m.to_string());
        }
        if let Some(e) = cli_effort {
            args.push("-c".to_string());
            args.push(format!("model_reasoning_effort=\"{}\"", e));
        }

        Self::append_mcp_and_subagent_config_args(&mut args, worktree_path, opts, false);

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

    fn extract_rpc_request_id(val: &JsonValue, params: &JsonValue) -> String {
        params
            .get("requestId")
            .or_else(|| params.get("approvalId"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                val.get("id").and_then(|v| {
                    v.as_str()
                        .map(|s| s.to_string())
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
            })
            .unwrap_or_else(|| "req-1".to_string())
    }

    fn parse_app_server_thread_item(
        item: &JsonValue,
        completed: bool,
    ) -> Vec<StructuredSessionEvent> {
        let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match item_type {
            "agentMessage" if completed => item
                .get("text")
                .and_then(|v| v.as_str())
                .map(|text| {
                    vec![StructuredSessionEvent::AgentMessage {
                        text: text.to_string(),
                    }]
                })
                .unwrap_or_default(),
            "reasoning" if completed => {
                let text = item
                    .get("content")
                    .or_else(|| item.get("summary"))
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(JsonValue::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                if text.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![StructuredSessionEvent::Thinking { text }]
                }
            }
            "commandExecution" => {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("cmd-1")
                    .to_string();
                let cmd = item
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("shell");
                if !completed {
                    vec![StructuredSessionEvent::ToolCall {
                        id,
                        tool_name: "command_execution".to_string(),
                        input_summary: crate::truncate_utf8_bytes(cmd, 400).to_string(),
                    }]
                } else {
                    let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("");
                    let exit_code = item.get("exitCode").and_then(|v| v.as_i64()).unwrap_or(0);
                    let output = item
                        .get("aggregatedOutput")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    vec![StructuredSessionEvent::ToolResult {
                        tool_use_id: id,
                        output: crate::truncate_utf8_bytes(output, 16384).to_string(),
                        is_error: matches!(status, "failed" | "declined") || exit_code != 0,
                    }]
                }
            }
            "fileChange" if completed => item
                .get("changes")
                .and_then(|v| v.as_array())
                .map(|changes| {
                    changes
                        .iter()
                        .filter_map(|c| {
                            let fp = c.get("path").and_then(|v| v.as_str())?;
                            let diff = c
                                .get("diff")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            Some(StructuredSessionEvent::FileDiff {
                                file_path: fp.to_string(),
                                additions: 0,
                                deletions: 0,
                                unified_diff: crate::truncate_utf8_bytes(diff, 16384).to_string(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            "mcpToolCall" => {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mcp-1")
                    .to_string();
                let server = item.get("server").and_then(|v| v.as_str()).unwrap_or("mcp");
                let tool = item.get("tool").and_then(|v| v.as_str()).unwrap_or("call");
                if !completed {
                    let args_json = item
                        .get("arguments")
                        .map(JsonValue::to_json_string)
                        .unwrap_or_default();
                    vec![StructuredSessionEvent::ToolCall {
                        id,
                        tool_name: format!("MCP:{}:{}", server, tool),
                        input_summary: crate::truncate_utf8_bytes(&args_json, 400).to_string(),
                    }]
                } else {
                    let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("");
                    let err_val = item.get("error").filter(|v| !matches!(v, JsonValue::Null));
                    let has_err = err_val.is_some() || status == "failed";
                    let out_str = err_val
                        .or_else(|| item.get("result"))
                        .map(JsonValue::to_json_string)
                        .unwrap_or_default();
                    vec![StructuredSessionEvent::ToolResult {
                        tool_use_id: id,
                        output: crate::truncate_utf8_bytes(&out_str, 16384).to_string(),
                        is_error: has_err,
                    }]
                }
            }
            _ => Vec::new(),
        }
    }

    fn parse_app_server_notification(
        val: &JsonValue,
        method: &str,
        params: &JsonValue,
    ) -> Vec<StructuredSessionEvent> {
        match method {
            "thread/started" => {
                let session_id = params
                    .pointer("/thread/id")
                    .or_else(|| params.get("threadId"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if session_id.is_empty() {
                    return Vec::new();
                }
                let model = params
                    .pointer("/thread/model")
                    .or_else(|| params.get("model"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("codex-1")
                    .to_string();
                let cwd = params
                    .pointer("/thread/cwd")
                    .or_else(|| params.get("cwd"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(".")
                    .to_string();
                vec![StructuredSessionEvent::SystemInit {
                    session_id,
                    model,
                    cwd,
                }]
            }
            "item/agentMessage/delta" => params
                .get("delta")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|delta| {
                    vec![StructuredSessionEvent::AgentDelta {
                        text: delta.to_string(),
                    }]
                })
                .unwrap_or_default(),
            "item/agentMessage/completed" => params
                .get("text")
                .and_then(|v| v.as_str())
                .map(|text| {
                    vec![StructuredSessionEvent::AgentMessage {
                        text: text.to_string(),
                    }]
                })
                .unwrap_or_default(),
            "item/started" => params
                .get("item")
                .map(|item| Self::parse_app_server_thread_item(item, false))
                .unwrap_or_default(),
            "item/completed" => params
                .get("item")
                .map(|item| Self::parse_app_server_thread_item(item, true))
                .unwrap_or_default(),
            "item/commandExecution/requestApproval" => {
                let request_id = Self::extract_rpc_request_id(val, params);
                let base_cmd = params
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("command");
                let kind = params.get("kind").and_then(|v| v.as_str()).unwrap_or("command");
                let command_or_tool = if kind == "writeStdin" {
                    format!("[stdin] {}", base_cmd)
                } else {
                    base_cmd.to_string()
                };
                let reason = params
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Execute command in worktree")
                    .to_string();
                vec![StructuredSessionEvent::ApprovalRequest {
                    request_id,
                    command_or_tool,
                    reason,
                    resolved: false,
                }]
            }
            "item/fileChange/requestApproval" => {
                let request_id = Self::extract_rpc_request_id(val, params);
                let command_or_tool = params
                    .get("grantRoot")
                    .and_then(|v| v.as_str())
                    .map(|root| format!("fileChange ({})", root))
                    .unwrap_or_else(|| "fileChange".to_string());
                let reason = params
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Apply file changes in worktree")
                    .to_string();
                vec![StructuredSessionEvent::ApprovalRequest {
                    request_id,
                    command_or_tool,
                    reason,
                    resolved: false,
                }]
            }
            "item/permissions/requestApproval" => {
                let request_id = Self::extract_rpc_request_id(val, params);
                let reason = params
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Additional permissions requested")
                    .to_string();
                vec![StructuredSessionEvent::ApprovalRequest {
                    request_id,
                    command_or_tool: "permissions".to_string(),
                    reason,
                    resolved: false,
                }]
            }
            "mcpServer/elicitation/request" => {
                let request_id = Self::extract_rpc_request_id(val, params);
                let server = params
                    .get("serverName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mcp");
                let reason = params
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("MCP server confirmation")
                    .to_string();
                vec![StructuredSessionEvent::ApprovalRequest {
                    request_id,
                    command_or_tool: format!("MCP:{}", server),
                    reason,
                    resolved: false,
                }]
            }
            "execCommandApproval" | "applyPatchApproval" => {
                let request_id = Self::extract_rpc_request_id(val, params);
                let command_or_tool = if method == "applyPatchApproval" {
                    "applyPatch".to_string()
                } else if let Some(arr) = params.get("command").and_then(|v| v.as_array()) {
                    arr.iter()
                        .filter_map(JsonValue::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    params
                        .get("command")
                        .and_then(|v| v.as_str())
                        .unwrap_or("execCommand")
                        .to_string()
                };
                let reason = params
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Approval required")
                    .to_string();
                vec![StructuredSessionEvent::ApprovalRequest {
                    request_id,
                    command_or_tool,
                    reason,
                    resolved: false,
                }]
            }
            "turn/diff/updated" => {
                let file_path = params
                    .get("filePath")
                    .and_then(|v| v.as_str())
                    .unwrap_or("modified_file")
                    .to_string();
                let additions = params.get("additions").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let deletions = params.get("deletions").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let unified_diff = params
                    .get("diff")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                vec![StructuredSessionEvent::FileDiff {
                    file_path,
                    additions,
                    deletions,
                    unified_diff: crate::truncate_utf8_bytes(&unified_diff, 16384).to_string(),
                }]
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
                vec![StructuredSessionEvent::ToolCall {
                    id,
                    tool_name: format!("Subagent:{}", name),
                    input_summary: crate::truncate_utf8_bytes(&prompt, 400).to_string(),
                }]
            }
            "turn/completed" => {
                let status = params
                    .pointer("/turn/status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("completed");
                if matches!(status, "failed" | "interrupted") {
                    let error = params
                        .pointer("/turn/error/message")
                        .and_then(|v| v.as_str())
                        .unwrap_or(if status == "interrupted" {
                            "Codex turn interrupted"
                        } else {
                            "Codex turn failed"
                        })
                        .to_string();
                    return vec![StructuredSessionEvent::TurnFailed { error }];
                }
                let duration_ms = params
                    .pointer("/turn/durationMs")
                    .or_else(|| params.get("durationMs"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                vec![StructuredSessionEvent::TurnCompleted {
                    duration_ms,
                    cost_usd_micros: None,
                }]
            }
            "turn/failed" => {
                let error = params
                    .pointer("/error/message")
                    .or_else(|| params.get("message"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Codex turn failed")
                    .to_string();
                vec![StructuredSessionEvent::TurnFailed { error }]
            }
            "error" | "warning" | "configWarning" | "deprecationNotice" => {
                let text = params
                    .pointer("/error/message")
                    .or_else(|| params.get("message"))
                    .or_else(|| params.get("summary"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Codex diagnostic")
                    .to_string();
                vec![StructuredSessionEvent::StderrLine { text }]
            }
            _ => Vec::new(),
        }
    }
}

impl AgentAdapter for CodexAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }

    fn parse_usage(&self, line: &str) -> Option<crate::metrics::UsageUpdate> {
        crate::adapters::usage::parse_codex_usage(line)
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
                let model = val
                    .pointer("/result/model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("codex-app-server")
                    .to_string();
                let cwd = val
                    .pointer("/result/cwd")
                    .and_then(|v| v.as_str())
                    .unwrap_or(".")
                    .to_string();
                return vec![StructuredSessionEvent::SystemInit {
                    session_id: tid.to_string(),
                    model,
                    cwd,
                }];
            }
            return Vec::new();
        }

        // 1. Handle `codex app-server` JSON-RPC 2.0 notifications & server requests (`method` + `params`)
        if let Some(method) = val.get("method").and_then(|v| v.as_str()) {
            let Some(params) = val.get("params") else {
                return Vec::new();
            };
            return Self::parse_app_server_notification(&val, method, params);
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
        assert!(full_auto.args.windows(2).any(|w| w == ["-s", "workspace-write"]));
        assert!(full_auto.args.windows(2).any(|w| w == ["-c", "approval_policy=\"never\""]));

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
        let tmp_wt = std::env::temp_dir().join(format!("chiasma-codex-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_wt);
        std::fs::create_dir_all(tmp_wt.join(".chiasma")).unwrap();
        std::fs::create_dir_all(tmp_wt.join(".codex")).unwrap();
        // Even if chiasma-only-mcp.json is missing and mcp.json + .codex/config.toml have external MCPs,
        // chiasma_mcp_only must include ONLY chiasma-mcp and explicitly disable external TOML servers.
        std::fs::write(
            tmp_wt.join(".chiasma/mcp.json"),
            r#"{"mcpServers":{"chiasma-mcp":{"command":"/usr/local/bin/chiasma","args":["--mcp-stdio"]},"notion":{"command":"npx","args":["-y","notion"]},"suno":{"command":"npx","args":["-y","suno"]}}}"#,
        )
        .unwrap();
        std::fs::write(
            tmp_wt.join(".codex/config.toml"),
            "[mcp_servers.unreal]\ncommand = \"/usr/local/bin/unreal-mcp\"\n",
        )
        .unwrap();

        let mcp_only = CodexAdapter::build_exec_json_command_with_launch_options(
            tmp_wt.to_str().unwrap(),
            "Plan JSON",
            &SessionLaunchOptions {
                approval_mode: Some("plan_only"),
                chiasma_mcp_only: true,
                ..Default::default()
            },
        );
        let joined = mcp_only.args.join(" ");
        assert!(mcp_only
            .args
            .windows(2)
            .any(|pair| pair == ["-c", "mcp_servers={}"]));
        assert!(mcp_only.args.contains(&"--ignore-user-config".to_string()));
        assert!(joined.contains("mcp_servers.unreal.enabled=false"), "{joined}");
        assert!(joined.contains("mcp_servers.chiasma-mcp.command="), "{joined}");
        assert!(!joined.contains("mcp_servers.notion.command"), "{joined}");
        assert!(!joined.contains("mcp_servers.suno.command"), "{joined}");
        assert!(mcp_only.args.windows(2).any(|w| w == ["-s", "read-only"]));
        assert!(mcp_only
            .args
            .windows(2)
            .any(|w| w == ["-c", "approval_policy=\"never\""]));

        // Normal mode keeps user-enabled external MCPs from .chiasma/mcp.json.
        let normal = CodexAdapter::build_exec_json_command_with_launch_options(
            tmp_wt.to_str().unwrap(),
            "Normal run",
            &SessionLaunchOptions {
                approval_mode: Some("auto_approve"),
                chiasma_mcp_only: false,
                ..Default::default()
            },
        );
        let normal_joined = normal.args.join(" ");
        assert!(normal_joined.contains("notion"), "{normal_joined}");
        assert!(normal_joined.contains("suno"), "{normal_joined}");
        assert!(!normal.args.contains(&"--ignore-user-config".to_string()));
        let _ = std::fs::remove_dir_all(&tmp_wt);
    }

    #[test]
    fn test_launch_plan_exec_modes_override_user_approval_and_keep_sandbox() {
        let auto_plan = CodexAdapter::build_launch_plan_with_options(
            "/tmp/wt",
            "Implement feature",
            &SessionLaunchOptions {
                approval_mode: Some("auto_approve"),
                ..Default::default()
            },
        );
        let CodexLaunchPlan::Exec(auto_cmd) = auto_plan else {
            panic!("auto_approve must use exec");
        };
        assert_eq!(auto_cmd.args[0], "exec");
        assert!(auto_cmd.args.windows(2).any(|w| w == ["-s", "workspace-write"]));
        assert!(auto_cmd
            .args
            .windows(2)
            .any(|w| w == ["-c", "approval_policy=\"never\""]));

        let plan_plan = CodexAdapter::build_launch_plan_with_options(
            "/tmp/wt",
            "Inspect codebase",
            &SessionLaunchOptions {
                approval_mode: Some("plan_only"),
                ..Default::default()
            },
        );
        let CodexLaunchPlan::Exec(plan_cmd) = plan_plan else {
            panic!("plan_only must use exec");
        };
        assert_eq!(plan_cmd.args[0], "exec");
        assert!(plan_cmd.args.windows(2).any(|w| w == ["-s", "read-only"]));
        assert!(plan_cmd
            .args
            .windows(2)
            .any(|w| w == ["-c", "approval_policy=\"never\""]));
        assert!(!plan_cmd.args.iter().any(|a| a.contains("dangerously-bypass")));
    }

    #[test]
    fn test_launch_plan_ask_permission_uses_app_server_for_new_and_resume() {
        let ask_new = CodexAdapter::build_launch_plan_with_options(
            "/tmp/wt",
            "Edit file",
            &SessionLaunchOptions {
                approval_mode: Some("ask_permission"),
                model_variant: Some("gpt-6.3-astra@high"),
                append_system_prompt: Some("SYSTEM CTX"),
                chiasma_mcp_only: true,
                ..Default::default()
            },
        );
        let CodexLaunchPlan::AppServer(launch) = ask_new else {
            panic!("ask_permission must use app-server");
        };
        assert_eq!(&launch.command.args[0..2], ["app-server", "--stdio"]);
        assert!(launch
            .command
            .args
            .windows(2)
            .any(|w| w == ["-c", "mcp_servers={}"]));
        assert!(launch
            .command
            .args
            .windows(2)
            .any(|w| w == ["-c", "model_reasoning_effort=\"high\""]));
        assert!(launch.thread_request.contains("\"method\":\"thread/start\""));
        assert!(launch.thread_request.contains("\"approvalPolicy\":\"untrusted\""));
        assert!(launch.thread_request.contains("\"approvalsReviewer\":\"user\""));
        assert!(launch.thread_request.contains("\"sandbox\":\"workspace-write\""));
        assert!(launch.thread_request.contains("\"developerInstructions\":\"SYSTEM CTX\""));
        assert!(launch.turn_request_template.contains("\"method\":\"turn/start\""));
        assert!(launch.turn_request_template.contains(CODEX_THREAD_ID_PLACEHOLDER));

        let ask_resume = CodexAdapter::build_launch_plan_with_options(
            "/tmp/wt",
            "Continue",
            &SessionLaunchOptions {
                approval_mode: Some("ask_permission"),
                resume_session_id: Some("thr-existing-1"),
                ..Default::default()
            },
        );
        let CodexLaunchPlan::AppServer(resume_launch) = ask_resume else {
            panic!("ask_permission resume must use app-server");
        };
        assert!(resume_launch.thread_request.contains("\"method\":\"thread/resume\""));
        assert!(resume_launch.thread_request.contains("\"threadId\":\"thr-existing-1\""));
        assert!(!resume_launch.thread_request.contains("developerInstructions"));
    }

    #[test]
    fn test_unspecified_or_invalid_approval_mode_never_drops_to_approval_never() {
        for mode in [None, Some(""), Some("   "), Some("unknown_invalid_mode")] {
            let plan = CodexAdapter::build_launch_plan_with_options(
                "/tmp/wt",
                "Safe default",
                &SessionLaunchOptions {
                    approval_mode: mode,
                    ..Default::default()
                },
            );
            let CodexLaunchPlan::AppServer(launch) = plan else {
                panic!("mode={mode:?} must safely default to AppServer");
            };
            assert!(launch.thread_request.contains("\"approvalPolicy\":\"untrusted\""));

            let exec_cmd = CodexAdapter::build_exec_json_command_with_launch_options(
                "/tmp/wt",
                "Safe exec",
                &SessionLaunchOptions {
                    approval_mode: mode,
                    ..Default::default()
                },
            );
            assert!(
                !exec_cmd.args.iter().any(|a| a.contains("approval_policy=\"never\"")),
                "mode={mode:?} must not emit approval_policy=\"never\""
            );
            assert!(exec_cmd.args.windows(2).any(|w| w == ["-s", "workspace-write"]));
        }
    }

    #[test]
    fn test_codex_app_server_v2_notifications_and_approval_responses() {
        let adapter = CodexAdapter;

        let started = adapter.parse_stream_events(
            r#"{"method":"thread/started","params":{"thread":{"id":"thr-v2-1","model":"gpt-6.3-astra","cwd":"/tmp/wt"}}}"#,
        );
        assert_eq!(
            started,
            vec![StructuredSessionEvent::SystemInit {
                session_id: "thr-v2-1".to_string(),
                model: "gpt-6.3-astra".to_string(),
                cwd: "/tmp/wt".to_string(),
            }]
        );

        let delta = adapter.parse_stream_events(
            r#"{"method":"item/agentMessage/delta","params":{"threadId":"thr-v2-1","turnId":"t1","itemId":"i1","delta":"Hello "}}"#,
        );
        assert_eq!(
            delta,
            vec![StructuredSessionEvent::AgentDelta {
                text: "Hello ".to_string(),
            }]
        );

        let cmd_done = adapter.parse_stream_events(
            r#"{"method":"item/completed","params":{"threadId":"thr-v2-1","turnId":"t1","completedAtMs":10,"item":{"type":"commandExecution","id":"c1","command":"ls","status":"completed","exitCode":0,"aggregatedOutput":"ok"}}}"#,
        );
        assert_eq!(
            cmd_done,
            vec![StructuredSessionEvent::ToolResult {
                tool_use_id: "c1".to_string(),
                output: "ok".to_string(),
                is_error: false,
            }]
        );

        let turn_failed = adapter.parse_stream_events(
            r#"{"method":"turn/completed","params":{"threadId":"thr-v2-1","turn":{"id":"t1","status":"failed","error":{"message":"sandbox denied"}}}}"#,
        );
        assert_eq!(
            turn_failed,
            vec![StructuredSessionEvent::TurnFailed {
                error: "sandbox denied".to_string(),
            }]
        );

        // FileChange approval request & response
        let fc_line = r#"{"id":77,"method":"item/fileChange/requestApproval","params":{"threadId":"thr-v2-1","turnId":"t1","itemId":"fc-1","startedAtMs":1,"reason":"Write src/main.rs"}}"#;
        let fc_ev = adapter.parse_stream_events(fc_line);
        assert_eq!(
            fc_ev,
            vec![StructuredSessionEvent::ApprovalRequest {
                request_id: "77".to_string(),
                command_or_tool: "fileChange".to_string(),
                reason: "Write src/main.rs".to_string(),
                resolved: false,
            }]
        );
        let fc_info = CodexAdapter::extract_approval_rpc_info(fc_line).expect("fileChange rpc info");
        assert_eq!(
            CodexAdapter::build_jsonrpc_approval_response_with_policy(
                &fc_info.method,
                &fc_info.rpc_id_raw,
                fc_info.permissions_json.as_deref(),
                true,
                true,
            ),
            r#"{"jsonrpc":"2.0","id":77,"result":{"decision":"acceptForSession"}}"#
        );

        // Permissions approval request & decline response
        let perm_line = r#"{"id":"perm-9","method":"item/permissions/requestApproval","params":{"threadId":"thr-v2-1","turnId":"t1","itemId":"p-1","startedAtMs":1,"reason":"Network access","permissions":{"network":true}}}"#;
        let perm_info =
            CodexAdapter::extract_approval_rpc_info(perm_line).expect("permissions rpc info");
        assert_eq!(
            CodexAdapter::build_jsonrpc_approval_response_with_policy(
                &perm_info.method,
                &perm_info.rpc_id_raw,
                perm_info.permissions_json.as_deref(),
                true,
                false,
            ),
            r#"{"jsonrpc":"2.0","id":"perm-9","result":{"permissions":{"network":true},"scope":"turn"}}"#
        );
        assert_eq!(
            CodexAdapter::build_jsonrpc_approval_response_with_policy(
                &perm_info.method,
                &perm_info.rpc_id_raw,
                perm_info.permissions_json.as_deref(),
                false,
                false,
            ),
            r#"{"jsonrpc":"2.0","id":"perm-9","result":{"permissions":{},"scope":"turn"}}"#
        );
    }

    #[test]
    fn test_resident_app_server_launch_and_turn_request_honor_plan_only_and_chiasma_mcp() {
        let tmp = std::env::temp_dir().join(format!(
            "chiasma-codex-resident-test-{}",
            std::process::id()
        ));
        let chiasma_dir = tmp.join(".chiasma");
        std::fs::create_dir_all(&chiasma_dir).unwrap();
        std::fs::write(
            chiasma_dir.join("chiasma-only-mcp.json"),
            r#"{"mcpServers":{"chiasma-mcp":{"command":"echo","args":["mcp"]}}}"#,
        )
        .unwrap();

        let opts = SessionLaunchOptions {
            approval_mode: Some("plan_only"),
            model_variant: Some("gpt-5.3-codex@low"),
            chiasma_mcp_only: true,
            ..Default::default()
        };
        let launch = CodexAdapter::build_resident_app_server_launch(
            tmp.to_str().unwrap(),
            "first plan",
            &opts,
        );
        assert_eq!(&launch.command.args[0..2], ["app-server", "--stdio"]);
        assert!(launch.command.args.contains(&"mcp_servers={}".to_string()));
        assert!(launch
            .command
            .args
            .iter()
            .any(|a| a.contains("mcp_servers.chiasma-mcp.command")));
        assert!(launch.thread_request.contains(r#""sandbox":"read-only""#));
        assert!(launch.thread_request.contains(r#""approvalPolicy":"never""#));
        assert!(launch
            .turn_request_template
            .contains(r#""sandboxPolicy":{"type":"readOnly","networkAccess":false}"#));
        assert!(launch
            .turn_request_template
            .contains(r#""approvalPolicy":"never""#));

        let next_turn = CodexAdapter::build_app_server_turn_request_with_options(
            4,
            "thr-resident-1",
            tmp.to_str().unwrap(),
            "second review",
            &opts,
        );
        assert!(next_turn.contains(r#""id":4"#));
        assert!(next_turn.contains(r#""threadId":"thr-resident-1""#));
        assert!(next_turn.contains(r#""sandboxPolicy":{"type":"readOnly","networkAccess":false}"#));
        assert!(next_turn.contains(r#""approvalPolicy":"never""#));

        let _ = std::fs::remove_dir_all(tmp);
    }
}
