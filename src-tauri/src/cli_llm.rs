//! One-shot lightweight CLI inference (`claude -p`, `codex exec`, `agy -p`) with optional isolation.

use crate::{kill_child_process_group, subagents, DesktopAppState};
use agent_kanban_core::{
    adapters::antigravity::AntigravityAdapter, lock_or_recover, worktree::WorktreeManager,
};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

pub struct CliLlmRequest<'a> {
    pub model_id: &'a str,
    pub effort: &'a str,
    pub prompt: &'a str,
    pub system_prompt: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub timeout: Duration,
    /// Strip tools, MCP, session persistence, slash commands and settings; run in a sandbox dir.
    pub isolated: bool,
}

const MAX_FAILURE_CAPTURE_BYTES: usize = 64 * 1024;
const MAX_STDOUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitFailureKind {
    OAuthExpired,
    NotLoggedIn,
    RateLimited,
    InvalidModel,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliLlmError {
    UnavailableToolchain,
    SpawnFailed,
    Timeout,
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

/// Classifies CLI failure output into a safe category without retaining raw stdout/stderr.
pub fn classify_cli_failure(stdout: &str, stderr: &str) -> ExitFailureKind {
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    if is_oauth_expired_text(&combined) {
        ExitFailureKind::OAuthExpired
    } else if is_not_logged_in_text(&combined) {
        ExitFailureKind::NotLoggedIn
    } else if is_rate_limited_text(&combined) {
        ExitFailureKind::RateLimited
    } else if is_invalid_model_text(&combined) {
        ExitFailureKind::InvalidModel
    } else {
        ExitFailureKind::Other
    }
}

fn is_oauth_expired_text(lower: &str) -> bool {
    [
        "oauth token has expired",
        "oauth_expired",
        "token has expired",
        "token_expired",
        "expired_token",
        "token expired",
        "session expired",
        "invalid_grant",
        "token revoked",
        "invalid_token",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || (lower.contains("refresh token")
            && (lower.contains("expired") || lower.contains("invalid") || lower.contains("revoked")))
        || (lower.contains("oauth")
            && (lower.contains("expired")
                || lower.contains("revoked")
                || lower.contains("re-authenticate")
                || lower.contains("reauthenticate")))
        || ((contains_http_status_code(lower, "401") || lower.contains("authentication_error"))
            && lower.contains("expired"))
}

fn is_not_logged_in_text(lower: &str) -> bool {
    [
        "not logged in",
        "claude auth login",
        "codex login",
        "agy auth login",
        "login required",
        "auth_required",
        "authentication required",
        "unauthenticated",
        "unauthorized",
        "no credentials",
        "missing api key",
        "invalid api key",
        "authentication_error",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || (lower.contains("please run") && lower.contains("login"))
        || (lower.contains("api key") && lower.contains("required"))
        || contains_http_status_code(lower, "401")
}

fn is_rate_limited_text(lower: &str) -> bool {
    [
        "rate limit",
        "rate_limit",
        "ratelimit",
        "too many requests",
        "quota exceeded",
        "insufficient_quota",
        "usage limit",
        "credit balance",
        "overloaded",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || contains_http_status_code(lower, "429")
        || contains_http_status_code(lower, "529")
        || (lower.contains("quota")
            && (lower.contains("limit") || lower.contains("exceeded") || lower.contains("exhausted")))
}

/// Matches an HTTP status code only when bounded as a standalone numeric token in an HTTP/status/error context,
/// avoiding false positives from request IDs or model names (e.g. `req_40123`, `gpt-429-preview`, `trace-529-1`).
fn contains_http_status_code(lower: &str, code: &str) -> bool {
    let bytes = lower.as_bytes();
    let code_bytes = code.as_bytes();
    let mut start = 0;
    while let Some(rel) = lower[start..].find(code) {
        let idx = start + rel;
        let end = idx + code_bytes.len();
        let prev_ok = idx == 0 || !is_id_char(bytes[idx - 1]);
        let next_ok = end == bytes.len() || !is_id_char(bytes[end]);
        if prev_ok && next_ok && has_http_error_context(lower, idx, end) {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn is_id_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn has_http_error_context(lower: &str, idx: usize, end: usize) -> bool {
    let prefix_raw = &lower[..idx];
    let prefix_trimmed = prefix_raw.trim_end_matches([' ', '\t', ':', '=', '"', '\'']);
    let has_http_prefix = [
        "http",
        "http/1.0",
        "http/1.1",
        "http/2",
        "http/3",
        "status",
        "status_code",
        "statuscode",
        "status-code",
        "http_status",
        "httpstatus",
        "http_code",
        "error_code",
        "err_code",
        "error",
        "err",
    ]
    .iter()
    .any(|kw| {
        prefix_trimmed.ends_with(kw) && {
            let before = prefix_trimmed.len() - kw.len();
            before == 0 || !is_id_char(prefix_trimmed.as_bytes()[before - 1])
        }
    });
    if has_http_prefix {
        return true;
    }
    let preceded_by_kv = prefix_raw.trim_end().ends_with(['=', ':']);
    if preceded_by_kv {
        return false;
    }
    let suffix_trimmed = lower[end..].trim_start();
    [
        "unauthorized",
        "too many requests",
        "overloaded",
    ]
    .iter()
    .any(|kw| suffix_trimmed.starts_with(kw))
}

fn is_invalid_model_text(lower: &str) -> bool {
    [
        "model_not_found",
        "model not found",
        "invalid_model",
        "invalid model",
        "unknown model",
        "unsupported model",
        "no such model",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || (lower.contains("model")
            && (lower.contains("does not exist")
                || lower.contains("not available")
                || lower.contains("not supported")
                || lower.contains("not found")))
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
) -> Vec<String> {
    let mut args = vec!["exec".to_string(), "--skip-git-repo-check".to_string()];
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

fn build_agy_args(model: &str, effort: &str, system_prompt: Option<&str>, prompt: &str) -> Vec<String> {
    let spec = if effort.is_empty() {
        model.to_string()
    } else {
        format!("{model}@{effort}")
    };
    let (resolved_model, resolved_effort) = AntigravityAdapter::resolve_cli_model_and_effort(&spec);
    let mut args = vec!["--output-format".to_string(), "text".to_string()];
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
    args.push(format!("-p={}", combined_prompt(system_prompt, prompt)));
    args
}

fn build_claude_args(
    model: &str,
    effort: &str,
    system_prompt: Option<&str>,
    prompt: &str,
    isolated: bool,
) -> Vec<String> {
    let mut args = vec!["-p".to_string(), "--model".to_string(), model.to_string()];
    if !effort.is_empty() {
        args.push("--effort".to_string());
        args.push(effort.to_string());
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
) -> Vec<String> {
    match toolchain_id {
        "codex" => build_codex_args(normalized_model, effort, system_prompt, prompt, isolated),
        "antigravity" => build_agy_args(normalized_model, effort, system_prompt, prompt),
        _ => build_claude_args(normalized_model, effort, system_prompt, prompt, isolated),
    }
}

/// Waits for the child with a deadline; kills the process group on timeout.
fn wait_with_timeout(child: &mut std::process::Child, timeout: Duration) -> Result<bool, CliLlmError> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) if start.elapsed() >= timeout => {
                kill_child_process_group(child);
                return Err(CliLlmError::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                kill_child_process_group(child);
                return Ok(false);
            }
        }
    }
}

fn read_bounded_and_drain<R: Read>(mut reader: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut truncated = false;
    while let Ok(n) = reader.read(&mut chunk) {
        if n == 0 {
            break;
        }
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

fn failure_stdout_slice(stdout_text: &str) -> &str {
    if stdout_text.len() <= MAX_FAILURE_CAPTURE_BYTES {
        stdout_text
    } else {
        &stdout_text[..floor_char_boundary(stdout_text, MAX_FAILURE_CAPTURE_BYTES)]
    }
}

fn run_child(mut cmd: std::process::Command, timeout: Duration) -> Result<String, CliLlmError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|_| CliLlmError::SpawnFailed)?;
    let stdout_handle = child
        .stdout
        .take()
        .map(|s| std::thread::spawn(move || read_bounded_and_drain(s, MAX_STDOUT_BYTES)));
    let stderr_handle = child
        .stderr
        .take()
        .map(|s| std::thread::spawn(move || read_bounded_and_drain(s, MAX_FAILURE_CAPTURE_BYTES).0));
    let success = wait_with_timeout(&mut child, timeout)?;
    let (stdout_bytes, stdout_truncated) = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or((Vec::new(), false));
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stdout_text = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
    let stderr_text = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
    if !success {
        let kind = classify_cli_failure(failure_stdout_slice(&stdout_text), &stderr_text);
        return Err(CliLlmError::ExitFailure(kind));
    }
    if stdout_truncated {
        return Err(CliLlmError::ExitFailure(ExitFailureKind::Other));
    }
    if stdout_text.is_empty() {
        let kind = classify_cli_failure("", &stderr_text);
        if kind != ExitFailureKind::Other {
            Err(CliLlmError::ExitFailure(kind))
        } else {
            Err(CliLlmError::EmptyOutput)
        }
    } else {
        Ok(stdout_text)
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
        ));
        run_child(cmd, req.timeout)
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
        let args = build_cli_llm_args("claude_code", "haiku", "low", None, "hi", false);
        assert_eq!(args, s(&["-p", "--model", "haiku", "--effort", "low", "--", "hi"]));
        let no_effort = build_cli_llm_args("claude_code", "haiku", "", None, "hi", false);
        assert_eq!(no_effort, s(&["-p", "--model", "haiku", "--", "hi"]));
    }

    #[test]
    fn non_isolated_codex_args_unchanged() {
        let args = build_cli_llm_args("codex", "gpt-5", "low", None, "hi", false);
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
        let args = build_cli_llm_args("claude_code", "haiku", "low", Some("SP"), "hi", true);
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
        let args = build_cli_llm_args("codex", "gpt-5", "", Some("SP"), "hi", true);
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
        let args = build_cli_llm_args("antigravity", "gemini-3-pro", "", Some("SP"), "hi", true);
        assert_eq!(args.last().map(String::as_str), Some("-p=SP\n\nhi"));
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
        let err = run_child(cmd, Duration::from_secs(5)).expect_err("must fail");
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
        let out = run_child(cmd, Duration::from_secs(5)).expect("must return full >64KiB stdout");
        assert_eq!(out.len(), 98304);
    }
}
