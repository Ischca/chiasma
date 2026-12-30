//! One-shot lightweight CLI inference (`claude -p`, `codex exec`, `agy -p`) with optional isolation.

use crate::{kill_child_process_group, subagents, DesktopAppState};
use agent_kanban_core::{
    adapters::{antigravity::AntigravityAdapter, claude::claude_cli_effort},
    json::JsonValue,
    lock_or_recover,
    worktree::WorktreeManager,
};
use chiasma_agent_core::failure::MAX_FAILURE_CAPTURE_BYTES;
pub use chiasma_agent_core::failure::{classify_cli_failure, ExitFailureKind};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct CliLlmRequest<'a> {
    pub model_id: &'a str,
    pub effort: &'a str,
    pub prompt: &'a str,
    pub system_prompt: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub timeout: Duration,
    /// Optional idle watchdog timeout: kills the child if no stdout/stderr bytes arrive for this duration.
    pub idle_timeout: Option<Duration>,
    /// Optional cancellation token: kills the child immediately when set to `true`.
    pub cancel_token: Option<&'a AtomicBool>,
    /// Enable NDJSON streaming flags so thinking/progress emits stdout activity for idle watchdogs.
    pub stream_activity: bool,
    /// Strip tools, MCP, session persistence, slash commands and settings; run in a sandbox dir.
    pub isolated: bool,
}

const MAX_STDOUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliLlmError {
    UnavailableToolchain,
    SpawnFailed,
    Timeout,
    Cancelled,
    ExitFailure(ExitFailureKind),
    EmptyOutput,
    MissingCwd,
}

impl CliLlmError {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnavailableToolchain => "unavailable_toolchain",
            Self::SpawnFailed => "spawn_failed",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::ExitFailure(ExitFailureKind::OAuthExpired) => "oauth_expired",
            Self::ExitFailure(ExitFailureKind::NotLoggedIn) => "not_logged_in",
            Self::ExitFailure(ExitFailureKind::RateLimited) => "rate_limited",
            Self::ExitFailure(ExitFailureKind::InvalidModel) => "invalid_model",
            Self::ExitFailure(ExitFailureKind::Other) => "exit_failure",
            Self::EmptyOutput => "empty_output",
            Self::MissingCwd => "missing_cwd",
        }
    }

    pub fn is_auth_required(self) -> bool {
        matches!(
            self,
            Self::ExitFailure(ExitFailureKind::OAuthExpired | ExitFailureKind::NotLoggedIn)
        )
    }
}

fn combined_prompt(system_prompt: Option<&str>, prompt: &str) -> String {
    match system_prompt.filter(|s| !s.is_empty()) {
        Some(sp) => format!("{sp}\n\n{prompt}"),
        None => prompt.to_string(),
    }
}

fn build_codex_args(
    model: &str,
    effort: &str,
    system_prompt: Option<&str>,
    prompt: &str,
    isolated: bool,
    stream_activity: bool,
) -> Vec<String> {
    let mut args = vec!["exec".to_string(), "--skip-git-repo-check".to_string()];
    if stream_activity {
        args.push("--json".to_string());
    }
    if isolated {
        args.extend(
            ["--sandbox", "read-only", "--ephemeral"]
                .into_iter()
                .map(String::from),
        );
    }
    args.push("-m".to_string());
    args.push(model.to_string());
    if !effort.is_empty() {
        args.push("-c".to_string());
        args.push(format!("model_reasoning_effort=\"{effort}\""));
    }
    args.push("--".to_string());
    args.push(combined_prompt(system_prompt, prompt));
    args
}

fn build_agy_args(
    model: &str,
    effort: &str,
    system_prompt: Option<&str>,
    prompt: &str,
    isolated: bool,
    stream_activity: bool,
) -> Vec<String> {
    let spec = if effort.is_empty() {
        model.to_string()
    } else {
        format!("{model}@{effort}")
    };
    let (resolved_model, resolved_effort) = AntigravityAdapter::resolve_cli_model_and_effort(&spec);
    let format = if stream_activity { "stream-json" } else { "text" };
    let mut args = vec!["--output-format".to_string(), format.to_string()];
    if let Some(m) = resolved_model {
        args.push("--model".to_string());
        args.push(m);
    }
    if let Some(e) = resolved_effort {
        args.push("--effort".to_string());
        args.push(e.to_string());
    }
    args.push("--mode".to_string());
    args.push("plan".to_string());
    if isolated {
        args.push("--disable-slash-commands".to_string());
        args.push("--sandbox".to_string());
    }
    args.push(format!("-p={}", combined_prompt(system_prompt, prompt)));
    args
}

fn build_claude_args(
    model: &str,
    effort: &str,
    system_prompt: Option<&str>,
    prompt: &str,
    isolated: bool,
    stream_activity: bool,
) -> Vec<String> {
    let mut args = vec!["-p".to_string()];
    if stream_activity {
        args.extend(
            ["--output-format", "stream-json", "--verbose"]
                .into_iter()
                .map(String::from),
        );
    }
    args.push("--model".to_string());
    args.push(model.to_string());
    if let Some(cli_effort) = claude_cli_effort(effort) {
        args.push("--effort".to_string());
        args.push(cli_effort.to_string());
    }
    if isolated {
        args.extend(
            [
                "--tools",
                "",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--disable-slash-commands",
                "--setting-sources",
                "",
            ]
            .into_iter()
            .map(String::from),
        );
    }
    if let Some(sp) = system_prompt.filter(|s| !s.is_empty()) {
        args.push("--system-prompt".to_string());
        args.push(sp.to_string());
    }
    args.push("--".to_string());
    args.push(prompt.to_string());
    args
}

/// Builds the CLI argv for a one-shot call. Pure so it can be unit-tested.
#[expect(clippy::too_many_arguments, reason = "flat pure argv builder mirroring the request fields")]
pub fn build_cli_llm_args(
    toolchain_id: &str,
    normalized_model: &str,
    effort: &str,
    system_prompt: Option<&str>,
    prompt: &str,
    isolated: bool,
    stream_activity: bool,
) -> Vec<String> {
    match toolchain_id {
        "codex" => build_codex_args(
            normalized_model,
            effort,
            system_prompt,
            prompt,
            isolated,
            stream_activity,
        ),
        "antigravity" => build_agy_args(
            normalized_model,
            effort,
            system_prompt,
            prompt,
            isolated,
            stream_activity,
        ),
        _ => build_claude_args(
            normalized_model,
            effort,
            system_prompt,
            prompt,
            isolated,
            stream_activity,
        ),
    }
}

/// Waits for the child with a total deadline, optional idle watchdog, and optional cancel token.
fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
    idle_timeout: Option<Duration>,
    last_activity: &Mutex<Instant>,
    cancel_token: Option<&AtomicBool>,
) -> Result<bool, CliLlmError> {
    let start = Instant::now();
    loop {
        if cancel_token.is_some_and(|t| t.load(Ordering::Acquire)) {
            kill_child_process_group(child);
            return Err(CliLlmError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) => {
                let idle_expired = idle_timeout
                    .is_some_and(|idle| lock_or_recover(last_activity).elapsed() >= idle);
                if start.elapsed() >= timeout || idle_expired {
                    kill_child_process_group(child);
                    return Err(CliLlmError::Timeout);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                kill_child_process_group(child);
                return Ok(false);
            }
        }
    }
}

fn read_bounded_and_drain<R: Read>(
    mut reader: R,
    max_bytes: usize,
    last_activity: Arc<Mutex<Instant>>,
) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut truncated = false;
    while let Ok(n) = reader.read(&mut chunk) {
        if n == 0 {
            break;
        }
        *lock_or_recover(&last_activity) = Instant::now();
        if buf.len() < max_bytes {
            let remaining = max_bytes - buf.len();
            let take = n.min(remaining);
            buf.extend_from_slice(&chunk[..take]);
            if take < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    (buf, truncated)
}

fn extract_claude_stream_line(
    val: &JsonValue,
    assistant_texts: &mut Vec<String>,
    result_text: &mut Option<String>,
) {
    match val.get("type").and_then(JsonValue::as_str) {
        Some("assistant") => {
            if val
                .get("parent_tool_use_id")
                .and_then(JsonValue::as_str)
                .is_some()
            {
                return;
            }
            let Some(content) = val.pointer("/message/content").and_then(JsonValue::as_array) else {
                return;
            };
            for item in content {
                if item.get("type").and_then(JsonValue::as_str) == Some("text") {
                    if let Some(t) = item.get("text").and_then(JsonValue::as_str) {
                        if !t.is_empty() {
                            assistant_texts.push(t.to_string());
                        }
                    }
                }
            }
        }
        Some("result") => {
            let is_error = val
                .get("is_error")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);
            if !is_error {
                if let Some(t) = val
                    .get("result")
                    .and_then(JsonValue::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    *result_text = Some(t.to_string());
                }
            }
        }
        _ => {}
    }
}

fn extract_codex_stream_line(val: &JsonValue, messages: &mut Vec<String>) {
    let item = if val.get("type").and_then(JsonValue::as_str) == Some("item.completed") {
        val.get("item")
            .filter(|i| i.get("type").and_then(JsonValue::as_str) == Some("agent_message"))
    } else if val.get("method").and_then(JsonValue::as_str) == Some("item/completed") {
        val.pointer("/params/item")
            .filter(|i| i.get("type").and_then(JsonValue::as_str) == Some("agentMessage"))
    } else {
        None
    };
    if let Some(t) = item
        .and_then(|i| i.get("text"))
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
    {
        messages.push(t.to_string());
    }
}

fn extract_antigravity_stream_line(
    val: &JsonValue,
    deltas: &mut String,
    result_response: &mut Option<String>,
) {
    match val.get("event").and_then(JsonValue::as_str) {
        Some("step_update") => {
            if val
                .get("parent_tool_use_id")
                .and_then(JsonValue::as_str)
                .is_some()
            {
                return;
            }
            let step = val.get("step_update").unwrap_or(val);
            let step_type = step
                .get("step_type")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            if matches!(step_type, "" | "agent_response" | "assistant") {
                if let Some(delta) = step.get("text_delta").and_then(JsonValue::as_str) {
                    deltas.push_str(delta);
                }
            }
        }
        Some("result") => {
            let res = val.get("result").unwrap_or(val);
            let status = res
                .get("status")
                .and_then(JsonValue::as_str)
                .unwrap_or("SUCCESS");
            let is_error = status.eq_ignore_ascii_case("ERROR")
                || res.get("is_error").and_then(JsonValue::as_bool).unwrap_or(false);
            if !is_error {
                if let Some(resp) = res
                    .get("response")
                    .and_then(JsonValue::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    *result_response = Some(resp.to_string());
                }
            }
        }
        _ => {}
    }
}

/// Extracts final assistant text from NDJSON stream-json output across Claude, Codex, and Antigravity.
/// Falls back to `raw` trimmed when no stream-json events are present (e.g. plain text or mock JSON).
pub fn extract_stream_json_text(raw: &str) -> String {
    let mut claude_assistant_texts = Vec::new();
    let mut claude_result: Option<String> = None;
    let mut codex_messages = Vec::new();
    let mut agy_deltas = String::new();
    let mut agy_result: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = JsonValue::parse(trimmed) else {
            continue;
        };
        extract_claude_stream_line(&val, &mut claude_assistant_texts, &mut claude_result);
        extract_codex_stream_line(&val, &mut codex_messages);
        extract_antigravity_stream_line(&val, &mut agy_deltas, &mut agy_result);
    }

    if let Some(res) = claude_result {
        return res.trim().to_string();
    }
    if let Some(res) = agy_result {
        return res.trim().to_string();
    }
    if !codex_messages.is_empty() {
        return codex_messages.join("\n").trim().to_string();
    }
    if !claude_assistant_texts.is_empty() {
        return claude_assistant_texts.join("\n").trim().to_string();
    }
    if !agy_deltas.trim().is_empty() {
        return agy_deltas.trim().to_string();
    }
    raw.trim().to_string()
}

fn run_child(
    mut cmd: std::process::Command,
    timeout: Duration,
    idle_timeout: Option<Duration>,
    cancel_token: Option<&AtomicBool>,
    stream_activity: bool,
) -> Result<String, CliLlmError> {
    if cancel_token.is_some_and(|t| t.load(Ordering::Acquire)) {
        return Err(CliLlmError::Cancelled);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|_| CliLlmError::SpawnFailed)?;
    let last_activity = Arc::new(Mutex::new(Instant::now()));
    let stdout_activity = Arc::clone(&last_activity);
    let stderr_activity = Arc::clone(&last_activity);
    let stdout_handle = child.stdout.take().map(|s| {
        std::thread::spawn(move || read_bounded_and_drain(s, MAX_STDOUT_BYTES, stdout_activity))
    });
    let stderr_handle = child.stderr.take().map(|s| {
        std::thread::spawn(move || {
            read_bounded_and_drain(s, MAX_FAILURE_CAPTURE_BYTES, stderr_activity).0
        })
    });
    let success = wait_with_timeout(
        &mut child,
        timeout,
        idle_timeout,
        &last_activity,
        cancel_token,
    )?;
    let (stdout_bytes, stdout_truncated) = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or((Vec::new(), false));
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stdout_text = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
    let stderr_text = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
    if !success {
        let kind = classify_cli_failure(&stdout_text, &stderr_text);
        return Err(CliLlmError::ExitFailure(kind));
    }
    if stdout_truncated {
        return Err(CliLlmError::ExitFailure(ExitFailureKind::Other));
    }
    let final_text = if stream_activity {
        extract_stream_json_text(&stdout_text)
    } else {
        stdout_text
    };
    if final_text.is_empty() {
        let kind = classify_cli_failure("", &stderr_text);
        if kind != ExitFailureKind::Other {
            Err(CliLlmError::ExitFailure(kind))
        } else {
            Err(CliLlmError::EmptyOutput)
        }
    } else {
        Ok(final_text)
    }
}

impl DesktopAppState {
    fn cli_llm_cwd(&self, req: &CliLlmRequest) -> Result<String, CliLlmError> {
        if req.isolated {
            let dir = self.chiasma_home_dir().join("reply-polish-sandbox");
            std::fs::create_dir_all(&dir).map_err(|_| CliLlmError::MissingCwd)?;
            return Ok(dir.to_string_lossy().to_string());
        }
        let requested = req.cwd.filter(|c| Path::new(c).exists());
        let effective = requested
            .map(str::to_string)
            .unwrap_or_else(|| self.current_repo_path());
        if Path::new(&effective).exists() {
            Ok(effective)
        } else {
            Err(CliLlmError::MissingCwd)
        }
    }

    /// Runs a one-shot CLI inference described by `req`.
    pub fn invoke_cli_llm(&self, req: &CliLlmRequest) -> Result<String, CliLlmError> {
        let effective_cwd = self.cli_llm_cwd(req)?;
        let (raw_model, inline_effort) = req
            .model_id
            .trim()
            .split_once('@')
            .map(|(m, e)| (m.trim(), e.trim()))
            .unwrap_or((req.model_id.trim(), ""));
        let effort = if req.effort.trim().is_empty() {
            inline_effort
        } else {
            req.effort.trim()
        };
        // One-shot calls are cut off after a short timeout; never let a 24h `persistent` through.
        let effort = agent_kanban_core::runner::bound_effort_for_short_turn(effort, false);
        let tc_id = Self::oneshot_toolchain_id(raw_model);
        let normalized_model = subagents::normalize_model_spec(self, tc_id, raw_model)
            .unwrap_or_else(|| raw_model.to_string());
        let bin_path = {
            let tcs = lock_or_recover(&self.toolchains);
            tcs.iter()
                .find(|t| t.id == tc_id && t.available)
                .and_then(|t| t.binary_path.clone())
                .ok_or(CliLlmError::UnavailableToolchain)?
        };
        if agent_kanban_core::env_config::ensure_agent_binary_allowed(&bin_path).is_err() {
            return Err(CliLlmError::UnavailableToolchain);
        }
        let mut cmd = std::process::Command::new(&bin_path);
        cmd.current_dir(&effective_cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if !req.isolated {
            WorktreeManager::apply_isolated_cargo_target_dir_if_unset(
                &mut cmd,
                Path::new(&effective_cwd),
            );
        }
        agent_kanban_core::apply_claude_config_dir_if_needed(&mut cmd, &bin_path);
        for (key, value) in self.resolve_launch_account(tc_id).env {
            cmd.env(key, value);
        }
        cmd.args(build_cli_llm_args(
            tc_id,
            &normalized_model,
            effort,
            req.system_prompt,
            req.prompt,
            req.isolated,
            req.stream_activity,
        ));
        run_child(
            cmd,
            req.timeout,
            req.idle_timeout,
            req.cancel_token,
            req.stream_activity,
        )
    }

    /// Invokes a lightweight one-shot CLI inference (`claude -p`, `codex exec`, or `agy -p`) with a 30s timeout.
    pub fn invoke_cli_llm_oneshot(
        &self,
        model_id: &str,
        effort: &str,
        prompt: &str,
        cwd: &str,
    ) -> Option<String> {
        self.invoke_cli_llm(&CliLlmRequest {
            model_id,
            effort,
            prompt,
            system_prompt: None,
            cwd: Some(cwd),
            timeout: Duration::from_secs(30),
            idle_timeout: None,
            cancel_token: None,
            stream_activity: false,
            isolated: false,
        })
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn non_isolated_claude_args_unchanged() {
        let args = build_cli_llm_args("claude_code", "haiku", "low", None, "hi", false, false);
        assert_eq!(args, s(&["-p", "--model", "haiku", "--effort", "low", "--", "hi"]));
        let no_effort = build_cli_llm_args("claude_code", "haiku", "", None, "hi", false, false);
        assert_eq!(no_effort, s(&["-p", "--model", "haiku", "--", "hi"]));
    }

    #[test]
    fn claude_one_shot_effort_matches_session_launch_mapping() {
        let effort = |value: &str| build_cli_llm_args("claude_code", "haiku", value, None, "hi", false, false);
        assert_eq!(effort("xhigh"), s(&["-p", "--model", "haiku", "--effort", "xhigh", "--", "hi"]));
        assert_eq!(effort("ultra"), s(&["-p", "--model", "haiku", "--effort", "max", "--", "hi"]));
        assert_eq!(effort("persistent"), s(&["-p", "--model", "haiku", "--", "hi"]));
    }

    #[test]
    fn non_isolated_codex_args_unchanged() {
        let args = build_cli_llm_args("codex", "gpt-5", "low", None, "hi", false, false);
        assert_eq!(
            args,
            s(&[
                "exec",
                "--skip-git-repo-check",
                "-m",
                "gpt-5",
                "-c",
                "model_reasoning_effort=\"low\"",
                "--",
                "hi"
            ])
        );
    }

    #[test]
    fn isolated_claude_args_strip_environment() {
        let args = build_cli_llm_args("claude_code", "haiku", "low", Some("SP"), "hi", true, false);
        assert_eq!(
            args,
            s(&[
                "-p", "--model", "haiku", "--effort", "low", "--tools", "",
                "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands",
                "--setting-sources", "", "--system-prompt", "SP", "--", "hi"
            ])
        );
    }

    #[test]
    fn isolated_codex_args_prepend_system_prompt() {
        let args = build_cli_llm_args("codex", "gpt-5", "", Some("SP"), "hi", true, false);
        assert_eq!(
            args,
            s(&[
                "exec", "--skip-git-repo-check", "--sandbox", "read-only", "--ephemeral", "-m",
                "gpt-5", "--", "SP\n\nhi"
            ])
        );
    }

    #[test]
    fn antigravity_prepends_system_prompt() {
        let args = build_cli_llm_args("antigravity", "gemini-3-pro", "", Some("SP"), "hi", false, false);
        assert_eq!(args.last().map(String::as_str), Some("-p=SP\n\nhi"));
        assert!(!args.iter().any(|a| a == "--disable-slash-commands" || a == "--sandbox"));
    }

    #[test]
    fn isolated_antigravity_args_add_sandbox_and_disable_slash_commands() {
        let args = build_cli_llm_args(
            "antigravity",
            "gemini-4-carbon-high",
            "high",
            Some("SP"),
            "hi",
            true,
            false,
        );
        assert_eq!(
            args,
            s(&[
                "--output-format",
                "text",
                "--model",
                "gemini-4-carbon-high",
                "--effort",
                "high",
                "--mode",
                "plan",
                "--disable-slash-commands",
                "--sandbox",
                "-p=SP\n\nhi",
            ])
        );
    }

    #[test]
    fn stream_activity_args_enable_ndjson_for_all_three_providers() {
        let claude = build_cli_llm_args("claude_code", "haiku", "low", None, "hi", true, true);
        assert!(claude.windows(3).any(|w| w == ["--output-format", "stream-json", "--verbose"]));

        let codex = build_cli_llm_args("codex", "gpt-5", "low", None, "hi", true, true);
        assert!(codex.contains(&"--json".to_string()));

        let agy = build_cli_llm_args("antigravity", "gemini-4-carbon-high", "high", None, "hi", true, true);
        assert!(agy.windows(2).any(|w| w == ["--output-format", "stream-json"]));
    }

    #[test]
    fn classify_cli_failure_distinguishes_all_categories() {
        assert_eq!(
            classify_cli_failure("", "Error: OAuth token has expired. Please run claude auth login"),
            ExitFailureKind::OAuthExpired
        );
        assert_eq!(
            classify_cli_failure(r#"{"error":"invalid_grant"}"#, ""),
            ExitFailureKind::OAuthExpired
        );
        assert_eq!(
            classify_cli_failure("", "Not logged in · Please run /login"),
            ExitFailureKind::NotLoggedIn
        );
        assert_eq!(
            classify_cli_failure("HTTP 401 Unauthorized: missing API key", ""),
            ExitFailureKind::NotLoggedIn
        );
        assert_eq!(
            classify_cli_failure("", "API error 429: rate limit exceeded"),
            ExitFailureKind::RateLimited
        );
        assert_eq!(
            classify_cli_failure("", "Error: model_not_found: claude-opus-5-5"),
            ExitFailureKind::InvalidModel
        );
        assert_eq!(
            classify_cli_failure("unexpected crash", "segfault"),
            ExitFailureKind::Other
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_child_classifies_stderr_and_drops_raw_secrets() {
        let mut cmd = std::process::Command::new("sh");
        cmd.args([
            "-c",
            "echo 'sk-secret-token-12345 OAuth token has expired' >&2; exit 1",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        let err = run_child(cmd, Duration::from_secs(5), None, None, false).expect_err("must fail");
        assert_eq!(err, CliLlmError::ExitFailure(ExitFailureKind::OAuthExpired));
        assert_eq!(err.code(), "oauth_expired");
        assert!(err.is_auth_required());
        assert!(!format!("{err:?}").contains("sk-secret-token-12345"));
    }

    #[test]
    fn classify_cli_failure_ignores_numeric_ids_and_model_names() {
        assert_eq!(
            classify_cli_failure("", "Error: request_id=req_40123 failed while calling gpt-429-preview"),
            ExitFailureKind::Other
        );
        assert_eq!(
            classify_cli_failure("", "trace-529-1 expired session metadata"),
            ExitFailureKind::Other
        );
        assert_eq!(
            classify_cli_failure("", "error: request_id=401"),
            ExitFailureKind::Other
        );
        assert_eq!(
            classify_cli_failure(r#"{"error":{"id":401,"request_id":429,"trace":529},"status":200}"#, ""),
            ExitFailureKind::Other
        );
        assert_eq!(
            classify_cli_failure("", "HTTP 429 request_id=401"),
            ExitFailureKind::RateLimited
        );
        assert_eq!(
            classify_cli_failure("", "HTTP/1.1 401 Unauthorized"),
            ExitFailureKind::NotLoggedIn
        );
        assert_eq!(
            classify_cli_failure("", "HTTP/1.1 401 token expired"),
            ExitFailureKind::OAuthExpired
        );
        assert_eq!(
            classify_cli_failure("", "API status: 429 too many requests"),
            ExitFailureKind::RateLimited
        );
        assert_eq!(
            classify_cli_failure("", "HTTP/2 529 overloaded"),
            ExitFailureKind::RateLimited
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_child_preserves_valid_stdout_larger_than_64kib() {
        let mut cmd = std::process::Command::new("sh");
        cmd.args([
            "-c",
            "python3 -c 'print(\"a\" * 98304)'",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        let out = run_child(cmd, Duration::from_secs(5), None, None, false)
            .expect("must return full >64KiB stdout");
        assert_eq!(out.len(), 98304);
    }

    #[cfg(unix)]
    #[test]
    fn run_child_keeps_alive_while_streaming_past_idle_timeout() {
        let mut cmd = std::process::Command::new("sh");
        cmd.args([
            "-c",
            "for i in 1 2 3 4 5; do echo \"chunk-$i\"; sleep 0.1; done",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        let out = run_child(
            cmd,
            Duration::from_secs(5),
            Some(Duration::from_millis(250)),
            None,
            false,
        )
        .expect("periodic output should reset idle watchdog");
        assert!(out.contains("chunk-5"));
    }

    #[cfg(unix)]
    #[test]
    fn run_child_kills_on_idle_timeout_when_output_stops() {
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "echo first; sleep 5"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let err = run_child(
            cmd,
            Duration::from_secs(5),
            Some(Duration::from_millis(150)),
            None,
            false,
        )
        .expect_err("must time out on silence");
        assert_eq!(err, CliLlmError::Timeout);
    }

    #[cfg(unix)]
    #[test]
    fn run_child_cancels_immediately_via_cancel_token() {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            cancel_bg.store(true, Ordering::Release);
        });
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "sleep 5"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let start = Instant::now();
        let err = run_child(
            cmd,
            Duration::from_secs(5),
            Some(Duration::from_secs(3)),
            Some(&cancel),
            false,
        )
        .expect_err("must cancel");
        assert_eq!(err, CliLlmError::Cancelled);
        assert_eq!(err.code(), "cancelled");
        assert!(!err.is_auth_required());
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn extract_stream_json_text_handles_all_providers_and_plain_fallback() {
        let claude = concat!(
            r#"{"type":"system","subtype":"init"}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"..."},{"type":"text","text":"draft"}]}}"#,
            "\n",
            r#"{"type":"result","is_error":false,"result":"{\"summary\":\"ok\"}"}"#
        );
        assert_eq!(extract_stream_json_text(claude), r#"{"summary":"ok"}"#);

        let codex = concat!(
            r#"{"type":"thread.started","thread_id":"t1"}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"codex answer"}}"#,
            "\n",
            r#"{"type":"turn.completed"}"#
        );
        assert_eq!(extract_stream_json_text(codex), "codex answer");

        let agy_result = concat!(
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"Hel"}}"#,
            "\n",
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"lo"}}"#,
            "\n",
            r#"{"event":"result","result":{"status":"SUCCESS","response":"Hello world"}}"#
        );
        assert_eq!(extract_stream_json_text(agy_result), "Hello world");

        let agy_deltas_only = concat!(
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"part1 "}}"#,
            "\n",
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"part2"}}"#
        );
        assert_eq!(extract_stream_json_text(agy_deltas_only), "part1 part2");

        let mock_json = r#"{"summary":"mock","selectedCandidateKey":"k1"}"#;
        assert_eq!(extract_stream_json_text(mock_json), mock_json);

        let plain = "plain text response";
        assert_eq!(extract_stream_json_text(plain), plain);
    }
}
