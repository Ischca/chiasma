//! One-shot lightweight CLI inference (`claude -p`, `codex exec`, `agy -p`) with optional isolation.

use crate::{kill_child_process_group, subagents, DesktopAppState};
use agent_kanban_core::{
    adapters::{antigravity::AntigravityAdapter, claude::claude_cli_effort},
    lock_or_recover,
    worktree::WorktreeManager,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliLlmError {
    UnavailableToolchain,
    SpawnFailed,
    Timeout,
    ExitFailure,
    EmptyOutput,
    MissingCwd,
}

impl CliLlmError {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnavailableToolchain => "unavailable_toolchain",
            Self::SpawnFailed => "spawn_failed",
            Self::Timeout => "timeout",
            Self::ExitFailure => "exit_failure",
            Self::EmptyOutput => "empty_output",
            Self::MissingCwd => "missing_cwd",
        }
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

fn run_child(mut cmd: std::process::Command, timeout: Duration) -> Result<String, CliLlmError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|_| CliLlmError::SpawnFailed)?;
    let stdout_handle = child.stdout.take().map(|mut s| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut s| {
        std::thread::spawn(move || {
            let mut sink = [0u8; 4096];
            while let Ok(n) = s.read(&mut sink) {
                if n == 0 {
                    break;
                }
            }
        })
    });
    let success = wait_with_timeout(&mut child, timeout)?;
    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if let Some(h) = stderr_handle {
        let _ = h.join();
    }
    if !success {
        return Err(CliLlmError::ExitFailure);
    }
    let text = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
    if text.is_empty() {
        Err(CliLlmError::EmptyOutput)
    } else {
        Ok(text)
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
    fn claude_one_shot_effort_matches_session_launch_mapping() {
        let effort = |value: &str| build_cli_llm_args("claude_code", "haiku", value, None, "hi", false);
        assert_eq!(effort("xhigh"), s(&["-p", "--model", "haiku", "--effort", "xhigh", "--", "hi"]));
        assert_eq!(effort("ultra"), s(&["-p", "--model", "haiku", "--effort", "max", "--", "hi"]));
        assert_eq!(effort("persistent"), s(&["-p", "--model", "haiku", "--", "hi"]));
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
}
