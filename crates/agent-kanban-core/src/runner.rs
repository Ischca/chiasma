use chiasma_agent_core::provider::Provider;
use crate::acp::{self, AcpIncomingMessage, AcpPendingPermission, AcpPromptConfig};
use crate::adapters::{
    antigravity::AntigravityAdapter,
    claude::ClaudeCodeAdapter,
    codex::{
        CodexAdapter, CodexAppServerLaunch, CodexApprovalRpcInfo, CodexLaunchPlan,
        CODEX_THREAD_ID_PLACEHOLDER,
    },
    AgentAdapter, AgentLaunchCommand,
};
use crate::json::JsonValue;
use crate::codex_subagents::CodexSubagentRollouts;
use crate::lock_or_recover;
use crate::metrics::{
    Attrs as MetricAttrs, Key as MetricKey, Label as MetricLabel, TurnTracker, UsageUpdate,
};
use crate::models::{AgentKind, HarnessMode, SessionStatus, StructuredSessionEvent};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

/// Status of an external CLI or IDE binary on the host machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainStatus {
    pub id: String,
    pub display_name: String,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub available: bool,
}

/// Where the probe searches for agent CLIs until the app allows a host search: nothing can be placed under
/// `/dev/null`, so it finds none.
const NO_AGENT_CLI_DIR: &str = "/dev/null";

/// Set by [`AgentToolchainProbe::allow_host_search`].
static HOST_SEARCH_ALLOWED: AtomicBool = AtomicBool::new(false);

/// Probes the local system for installed agent CLIs (`claude`, `codex`, `antigravity-ide`/`agy`) and `git`/`gh`.
pub struct AgentToolchainProbe;

impl AgentToolchainProbe {
    fn resolve_on_path(cmd_name: &str) -> Option<String> {
        if cmd_name.contains('/') {
            let p = Path::new(cmd_name);
            return if p.is_file() {
                Some(cmd_name.to_string())
            } else {
                None
            };
        }
        let path_var = crate::env_config::path_env();
        for dir in path_var.split(':').filter(|d| !d.is_empty()) {
            let cand = Path::new(dir).join(cmd_name);
            if cand.is_file() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
        None
    }

    fn run_command_with_timeout(mut cmd: Command, timeout: Duration) -> Option<std::process::Output> {
        const PIPE_CAPTURE_CAP: usize = 2 * 1024 * 1024;
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().ok()?;
        let pid = child.id();
        let stdout_handle = child
            .stdout
            .take()
            .map(|out| thread::spawn(move || crate::read_pipe_capped(out, PIPE_CAPTURE_CAP)));
        let stderr_handle = child
            .stderr
            .take()
            .map(|err| thread::spawn(move || crate::read_pipe_capped(err, PIPE_CAPTURE_CAP)));

        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        crate::terminate_pid_tree(pid);
                        let _ = child.kill();
                        crate::force_kill_pid_tree(pid);
                        let _ = child.wait();
                        break None;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(_) => {
                    crate::terminate_pid_tree(pid);
                    let _ = child.kill();
                    crate::force_kill_pid_tree(pid);
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let stdout = stdout_handle.and_then(|h| h.join().ok()).unwrap_or_default();
        let stderr = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
        status.map(|status| std::process::Output {
            status,
            stdout,
            stderr,
        })
    }

    /// Lets this process find the user's agent CLIs in the host's install paths. Only the app's `main` calls it.
    ///
    /// Tests never run `main`, so their probes find no agent CLI instead of launching the user's real ones.
    /// Tests build the app state dozens of times per run, every probe launches the CLIs it finds, and `agy`
    /// signs in to the user's Google account on each launch. Never call it from a test.
    pub fn allow_host_search() {
        HOST_SEARCH_ALLOWED.store(true, Ordering::Relaxed);
    }

    /// Probes git, gh, and the agent CLIs (`claude`, `codex`, `agy`). Agent CLIs are searched in
    /// `CHIASMA_AGENT_BIN_DIR` when it is set, else on the host once [`Self::allow_host_search`] has run,
    /// else nowhere.
    pub fn detect_all() -> Vec<ToolchainStatus> {
        let pinned_dir = crate::env_config::agent_bin_dir().or_else(|| {
            (!HOST_SEARCH_ALLOWED.load(Ordering::Relaxed)).then(|| PathBuf::from(NO_AGENT_CLI_DIR))
        });
        Self::detect_all_with_agent_bin_dir(pinned_dir.as_deref())
    }

    pub fn detect_all_with_agent_bin_dir(agent_bin_dir: Option<&Path>) -> Vec<ToolchainStatus> {
        let home = crate::env_config::home_dir().unwrap_or_default();
        let home_local_claude = format!("{}/.local/bin/claude", home);
        let home_claude_local = format!("{}/.claude/local/claude", home);
        let home_local_agy = format!("{}/.local/bin/agy", home);
        let home_local_cua_driver = format!("{}/.local/bin/cua-driver", home);
        let (claude_tc, codex_tc, agy_tc) = if let Some(bin_dir) = agent_bin_dir {
            (
                Self::probe_pinned_agent_binary(Provider::ClaudeCode, "Claude Code CLI", bin_dir),
                Self::probe_pinned_agent_binary(Provider::Codex, "OpenAI Codex CLI", bin_dir),
                Self::probe_pinned_agent_binary(Provider::Antigravity, "Antigravity IDE", bin_dir),
            )
        } else {
            (
                Self::probe_binary(
                    Provider::ClaudeCode.key(),
                    "Claude Code CLI",
                    &[
                        &home_local_claude,
                        &home_claude_local,
                        "/opt/homebrew/bin/claude",
                        "/usr/local/bin/claude",
                        Provider::ClaudeCode.executable(),
                    ],
                    "--version",
                ),
                Self::probe_codex(),
                Self::probe_binary(
                    Provider::Antigravity.key(),
                    "Antigravity IDE",
                    &[
                        &home_local_agy,
                        "/opt/homebrew/bin/agy",
                        "/usr/local/bin/agy",
                        Provider::Antigravity.executable(),
                        "/Applications/Antigravity IDE.app/Contents/Resources/app/bin/antigravity-ide",
                    ],
                    "--version",
                ),
            )
        };
        vec![
            Self::probe_binary(
                "git",
                "Git (Worktree Engine)",
                &["git", "/opt/homebrew/bin/git", "/usr/bin/git"],
                "--version",
            ),
            claude_tc,
            codex_tc,
            agy_tc,
            Self::probe_binary(
                "gh",
                "GitHub CLI (Issue Sync)",
                &["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "gh"],
                "--version",
            ),
            Self::probe_binary(
                "cua_driver",
                "Cua Driver (trycua/cua Computer & Browser Use MCP)",
                &[
                    &home_local_cua_driver,
                    "/Applications/CuaDriver.app/Contents/MacOS/cua-driver",
                    "/opt/homebrew/bin/cua-driver",
                    "/usr/local/bin/cua-driver",
                    "cua-driver",
                ],
                "--version",
            ),
        ]
    }

    fn probe_pinned_agent_binary(
        provider: Provider,
        display_name: &str,
        bin_dir: &Path,
    ) -> ToolchainStatus {
        let id = provider.key();
        let candidate = bin_dir.join(provider.executable());
        if candidate.is_file() {
            let resolved = candidate.to_string_lossy().into_owned();
            let mut cmd = Command::new(&resolved);
            cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .arg("--version");
            if let Some(output) = Self::run_command_with_timeout(cmd, Duration::from_secs(3)) {
                if output.status.success() || !output.stdout.is_empty() {
                    let raw_ver = String::from_utf8_lossy(&output.stdout);
                    let first_line = raw_ver
                        .lines()
                        .next()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("installed")
                        .to_string();
                    return ToolchainStatus {
                        id: id.to_string(),
                        display_name: display_name.to_string(),
                        binary_path: Some(resolved),
                        version: Some(first_line),
                        available: true,
                    };
                }
            }
        }
        ToolchainStatus {
            id: id.to_string(),
            display_name: display_name.to_string(),
            binary_path: None,
            version: None,
            available: false,
        }
    }

    fn codex_version_key(version: &str) -> (u64, u64, u64, bool) {
        let release = version.split_whitespace().last().unwrap_or_default();
        let mut parts = release.split(['.', '-']);
        let major = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        let minor = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        let patch = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        (major, minor, patch, !release.contains('-'))
    }

    fn probe_codex() -> ToolchainStatus {
        let candidates = [
            Provider::Codex.executable(),
            "/opt/homebrew/bin/codex",
            "/usr/local/bin/codex",
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
            "/Applications/Codex.app/Contents/Resources/codex",
        ];
        let mut seen = std::collections::HashSet::new();
        let mut best = None;
        for candidate in candidates {
            let Some(path) = Self::resolve_on_path(candidate) else { continue };
            if !seen.insert(path.clone()) { continue; }
            let status = Self::probe_binary(Provider::Codex.key(), "OpenAI Codex CLI", &[&path], "--version");
            if !status.available { continue; }
            let version = Self::codex_version_key(status.version.as_deref().unwrap_or_default());
            if best.as_ref().is_none_or(|(current, _)| version > *current) {
                best = Some((version, status));
            }
        }
        best.map(|(_, status)| status).unwrap_or_else(||
            Self::probe_binary(Provider::Codex.key(), "OpenAI Codex CLI", &[Provider::Codex.executable()], "--version")
        )
    }

    pub fn probe_binary(
        id: &str,
        display_name: &str,
        candidates: &[&str],
        version_flag: &str,
    ) -> ToolchainStatus {
        for &candidate in candidates {
            if candidate.starts_with('/') && !Path::new(candidate).exists() {
                continue;
            }
            let resolved_bin = Self::resolve_on_path(candidate);
            let exec_target = resolved_bin.as_deref().unwrap_or(candidate);
            let mut cmd = Command::new(exec_target);
            cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .arg(version_flag);
            if let Some(output) = Self::run_command_with_timeout(cmd, Duration::from_secs(3)) {
                if output.status.success() || !output.stdout.is_empty() {
                    let raw_ver = String::from_utf8_lossy(&output.stdout);
                    let first_line = raw_ver.lines().next().unwrap_or("installed").trim().to_string();
                    return ToolchainStatus {
                        id: id.to_string(),
                        display_name: display_name.to_string(),
                        binary_path: Some(exec_target.to_string()),
                        version: Some(first_line),
                        available: true,
                    };
                }
            }
        }

        // Special check for macOS app bundles even if `--version` isn't supported without GUI
        for &candidate in candidates {
            if candidate.starts_with('/') && Path::new(candidate).exists() {
                return ToolchainStatus {
                    id: id.to_string(),
                    display_name: display_name.to_string(),
                    binary_path: Some(candidate.to_string()),
                    version: Some("macOS App Bundle".to_string()),
                    available: true,
                };
            }
        }

        ToolchainStatus {
            id: id.to_string(),
            display_name: display_name.to_string(),
            binary_path: None,
            version: None,
            available: false,
        }
    }

    /// Returns Chiasma's authoritative Master Model Catalog.
    /// Each entry includes known CLI aliases to absorb version/naming differences across user environments.
    pub fn master_model_catalog() -> Vec<MasterModelCatalogEntry> {
        let efforts = vec![
            "low".to_string(),
            "medium".to_string(),
            "high".to_string(),
            "xhigh".to_string(),
            "max".to_string(),
        ];
        let codex_efforts = vec![
            "low".to_string(),
            "medium".to_string(),
            "high".to_string(),
            "xhigh".to_string(),
            "max".to_string(),
            "ultra".to_string(),
        ];
        // `persistent` is exclusive to GPT-6.3 Astra; do not add it to the shared `codex_efforts`.
        let mut astra_efforts = codex_efforts.clone();
        astra_efforts.push("persistent".to_string());
        vec![
            MasterModelCatalogEntry {
                id: "gpt-6.3-astra".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6.3 Astra".to_string(),
                short_label: "GPT-6.3 Astra".to_string(),
                tier: "flagship".to_string(),
                default_effort: "xhigh".to_string(),
                supported_efforts: astra_efforts,
                description: "Latest frontier intelligence for the most demanding work".to_string(),
                aliases: vec!["gpt-6.3-astra".to_string()],
                resolved_cli_model: "gpt-6.3-astra".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-6.2-astra".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6.2 Astra".to_string(),
                short_label: "GPT-6.2 Astra".to_string(),
                tier: "flagship".to_string(),
                default_effort: "xhigh".to_string(),
                supported_efforts: codex_efforts.clone(),
                description: "Previous generation frontier model for complex coding and professional work".to_string(),
                aliases: vec!["gpt-6.2-astra".to_string()],
                resolved_cli_model: "gpt-6.2-astra".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-6.2-sol".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6.2 Sol".to_string(),
                short_label: "GPT-6.2 Sol".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: codex_efforts.clone(),
                description: "Latest workhorse model for coding and everyday work".to_string(),
                aliases: vec!["gpt-6.2-sol".to_string()],
                resolved_cli_model: "gpt-6.2-sol".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-6.1-sol".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6.1 Sol".to_string(),
                short_label: "GPT-6.1 Sol".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: efforts.clone(),
                description: "Latest workhorse model for coding and everyday work (872k max ctx)".to_string(),
                aliases: vec!["gpt-6.1-sol".to_string()],
                resolved_cli_model: "gpt-6.1-sol".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-6.1-terra".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6.1 Terra".to_string(),
                short_label: "GPT-6.1 Terra".to_string(),
                tier: "balanced".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: codex_efforts,
                description: "Efficient model that excels at visual understanding and computer use".to_string(),
                aliases: vec!["gpt-6.1-terra".to_string()],
                resolved_cli_model: "gpt-6.1-terra".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-6-astra".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6 Astra".to_string(),
                short_label: "GPT-6 Astra".to_string(),
                tier: "flagship".to_string(),
                default_effort: "xhigh".to_string(),
                supported_efforts: efforts.clone(),
                description: "Frontier intelligence for the most demanding work".to_string(),
                aliases: vec!["gpt-6-astra".to_string()],
                resolved_cli_model: "gpt-6-astra".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-6-sol".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6 Sol".to_string(),
                short_label: "GPT-6 Sol".to_string(),
                tier: "balanced".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: efforts.clone(),
                description: "Previous generation workhorse model".to_string(),
                aliases: vec!["gpt-6-sol".to_string()],
                resolved_cli_model: "gpt-6-sol".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-6-luna".to_string(),
                agent: "codex".to_string(),
                label: "GPT-6 Luna".to_string(),
                short_label: "GPT-6 Luna".to_string(),
                tier: "lightweight".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: efforts.clone(),
                description: "Fast and affordable model for easier tasks".to_string(),
                aliases: vec!["gpt-6-luna".to_string()],
                resolved_cli_model: "gpt-6-luna".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-5.6-sol".to_string(),
                agent: "codex".to_string(),
                label: "GPT-5.6 Sol".to_string(),
                short_label: "GPT-5.6 Sol".to_string(),
                tier: "balanced".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: efforts.clone(),
                description: "Older generation workhorse model".to_string(),
                aliases: vec!["gpt-5.6-sol".to_string(), "gpt-5.3-codex".to_string()],
                resolved_cli_model: "gpt-5.6-sol".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-5.6-terra".to_string(),
                agent: "codex".to_string(),
                label: "GPT-5.6 Terra".to_string(),
                short_label: "GPT-5.6 Terra".to_string(),
                tier: "balanced".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: efforts.clone(),
                description: "Older balanced model for straightforward work".to_string(),
                aliases: vec!["gpt-5.6-terra".to_string(), "gpt-5.2-codex".to_string()],
                resolved_cli_model: "gpt-5.6-terra".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gpt-5.6-luna".to_string(),
                agent: "codex".to_string(),
                label: "GPT-5.6 Luna".to_string(),
                short_label: "GPT-5.6 Luna".to_string(),
                tier: "lightweight".to_string(),
                default_effort: "low".to_string(),
                supported_efforts: efforts.clone(),
                description: "Older fast and efficient model".to_string(),
                aliases: vec!["gpt-5.6-luna".to_string()],
                resolved_cli_model: "gpt-5.6-luna".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-opus-5-5".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Opus 5.5".to_string(),
                short_label: "Opus 5.5".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 1M ctx フラッグシップモデル".to_string(),
                aliases: vec![
                    "claude-opus-5-5".to_string(),
                    "claude-opus-5-5-2026".to_string(),
                    "opus".to_string(),
                ],
                resolved_cli_model: "claude-opus-5-5".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-sonnet-5-5".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Sonnet 5.5".to_string(),
                short_label: "Sonnet 5.5".to_string(),
                tier: "balanced".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 1M ctx ワークホースコーディングモデル".to_string(),
                aliases: vec![
                    "claude-sonnet-5-5".to_string(),
                    "claude-sonnet-5-5-2026".to_string(),
                    "sonnet".to_string(),
                ],
                resolved_cli_model: "claude-sonnet-5-5".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-fable-5-1".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Fable 5.1".to_string(),
                short_label: "Fable 5.1".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic Fable 5.1 1M ctx エージェントモデル".to_string(),
                aliases: vec![
                    "claude-fable-5-1".to_string(),
                    "claude-fable-5".to_string(),
                    "fable".to_string(),
                ],
                resolved_cli_model: "claude-fable-5-1".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-haiku-5-5".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Haiku 5.5".to_string(),
                short_label: "Haiku 5.5".to_string(),
                tier: "lightweight".to_string(),
                default_effort: "low".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 1M ctx 高速モデル（セッション命名・3行サマリ・圧縮要約）".to_string(),
                aliases: vec![
                    "claude-haiku-5-5".to_string(),
                    "claude-haiku-5-5-2026".to_string(),
                    "haiku".to_string(),
                ],
                resolved_cli_model: "claude-haiku-5-5".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-opus-5".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Opus 5".to_string(),
                short_label: "Opus 5".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 世代フラッグシップモデル".to_string(),
                aliases: vec!["claude-opus-5".to_string(), "claude-opus-5-0".to_string()],
                resolved_cli_model: "claude-opus-5".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-opus-4-8".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Opus 4.8".to_string(),
                short_label: "Opus 4.8".to_string(),
                tier: "balanced".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 前世代モデル".to_string(),
                aliases: vec!["claude-opus-4-8".to_string()],
                resolved_cli_model: "claude-opus-4-8".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-opus-4-7".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Opus 4.7".to_string(),
                short_label: "Opus 4.7".to_string(),
                tier: "balanced".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 旧世代モデル".to_string(),
                aliases: vec!["claude-opus-4-7".to_string()],
                resolved_cli_model: "claude-opus-4-7".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-sonnet-4-6".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Sonnet 4.6".to_string(),
                short_label: "Sonnet 4.6".to_string(),
                tier: "balanced".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 旧世代バランスモデル".to_string(),
                aliases: vec!["claude-sonnet-4-6".to_string()],
                resolved_cli_model: "claude-sonnet-4-6".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "claude-haiku-4-5".to_string(),
                agent: "claude_code".to_string(),
                label: "Claude Haiku 4.5".to_string(),
                short_label: "Haiku 4.5".to_string(),
                tier: "lightweight".to_string(),
                default_effort: "low".to_string(),
                supported_efforts: efforts.clone(),
                description: "Anthropic 旧世代軽量モデル".to_string(),
                aliases: vec![
                    "claude-haiku-4-5".to_string(),
                    "claude-haiku-4-5-20251001".to_string(),
                ],
                resolved_cli_model: "claude-haiku-4-5".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gemini-4-neon".to_string(),
                agent: "antigravity".to_string(),
                label: "Gemini 4 Neon".to_string(),
                short_label: "Neon".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                    "xhigh".to_string(),
                ],
                description: "Antigravity フラッグシップモデル".to_string(),
                aliases: vec![
                    "gemini-4-neon-high".to_string(),
                    "gemini-4-neon-medium".to_string(),
                    "gemini-4-neon-low".to_string(),
                    "gemini-4-neon-xhigh".to_string(),
                    "gemini-4-neon".to_string(),
                ],
                resolved_cli_model: "gemini-4-neon-high".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gemini-4-argon".to_string(),
                agent: "antigravity".to_string(),
                label: "Gemini 4 Argon".to_string(),
                short_label: "Argon".to_string(),
                tier: "balanced".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                ],
                description: "Antigravity バランスモデル".to_string(),
                aliases: vec![
                    "gemini-4-argon-medium".to_string(),
                    "gemini-4-argon-low".to_string(),
                    "gemini-4-argon-high".to_string(),
                    "gemini-4-argon".to_string(),
                ],
                resolved_cli_model: "gemini-4-argon-medium".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gemini-4-hydrogen".to_string(),
                agent: "antigravity".to_string(),
                label: "Gemini 4 Hydrogen".to_string(),
                short_label: "Hydrogen".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                    "xhigh".to_string(),
                ],
                description: "Antigravity 高難度推論モデル".to_string(),
                aliases: vec![
                    "gemini-4-hydrogen-high".to_string(),
                    "gemini-4-hydrogen-medium".to_string(),
                    "gemini-4-hydrogen-low".to_string(),
                    "gemini-4-hydrogen-xhigh".to_string(),
                    "gemini-4-hydrogen".to_string(),
                ],
                resolved_cli_model: "gemini-4-hydrogen-high".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gemini-3.8-flash".to_string(),
                agent: "antigravity".to_string(),
                label: "Gemini 3.8 Flash".to_string(),
                short_label: "3.8 Flash".to_string(),
                tier: "lightweight".to_string(),
                default_effort: "medium".to_string(),
                supported_efforts: vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                ],
                description: "Antigravity 高速モデル".to_string(),
                aliases: vec![
                    "gemini-3.8-flash-medium".to_string(),
                    "gemini-3.8-flash-low".to_string(),
                    "gemini-3.8-flash-high".to_string(),
                    "gemini-3.8-flash".to_string(),
                ],
                resolved_cli_model: "gemini-3.8-flash-medium".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gemini-pro-orchestrator-neon".to_string(),
                agent: "antigravity".to_string(),
                label: "Orchestrator (Neon)".to_string(),
                short_label: "Orch Neon".to_string(),
                tier: "flagship".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                    "xhigh".to_string(),
                ],
                description: "Antigravity 自律オーケストレーター (Neon)".to_string(),
                aliases: vec!["gemini-pro-orchestrator-neon".to_string()],
                resolved_cli_model: "gemini-pro-orchestrator-neon".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
            MasterModelCatalogEntry {
                id: "gemini-pro-orchestrator-g1-pro".to_string(),
                agent: "antigravity".to_string(),
                label: "Orchestrator (Argon)".to_string(),
                short_label: "Orch Argon".to_string(),
                tier: "balanced".to_string(),
                default_effort: "high".to_string(),
                supported_efforts: vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                ],
                description: "Antigravity 自律オーケストレーター (Argon)".to_string(),
                aliases: vec!["gemini-pro-orchestrator-g1-pro".to_string()],
                resolved_cli_model: "gemini-pro-orchestrator-g1-pro".to_string(),
                supported_in_env: true,
                detected_source: "master".to_string(),
                source: "master".to_string(),
                requires_cli_update: false,
            },
        ]
    }

    /// Extracts candidate model identifier tokens (`gpt-*` or `claude-*`) from a file in bounded chunks.
    fn extract_model_tokens_from_file(path: &Path, prefix: &str) -> std::collections::HashSet<String> {
        use std::io::Read;
        let mut found = std::collections::HashSet::new();
        let target_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let Ok(meta) = std::fs::metadata(&target_path) else {
            return found;
        };
        // Skip scanning huge >128MB GUI binaries; smaller CLIs/caches are read in bounded chunks
        if !meta.is_file() || meta.len() > 128 * 1024 * 1024 {
            return found;
        }
        let Ok(mut file) = std::fs::File::open(&target_path) else {
            return found;
        };
        let p_bytes = prefix.as_bytes();
        let mut buf = vec![0u8; 1024 * 1024];
        let mut carry: Vec<u8> = Vec::new();
        while let Ok(n) = file.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut slice_buf = Vec::with_capacity(carry.len() + n);
            slice_buf.extend_from_slice(&carry);
            slice_buf.extend_from_slice(&buf[..n]);
            let bytes = &slice_buf;
            let safe_limit = if n == buf.len() && bytes.len() > 64 {
                bytes.len() - 64
            } else {
                bytes.len()
            };
            let mut i = 0;
            while i + p_bytes.len() <= safe_limit {
                if &bytes[i..i + p_bytes.len()] == p_bytes {
                    let prev_ok = i == 0
                        || !(bytes[i - 1].is_ascii_alphanumeric()
                            || bytes[i - 1] == b'-'
                            || bytes[i - 1] == b'_');
                    if prev_ok {
                        let mut end = i + p_bytes.len();
                        while end < bytes.len()
                            && (end - i) < 42
                            && (bytes[end].is_ascii_lowercase()
                                || bytes[end].is_ascii_digit()
                                || bytes[end] == b'-'
                                || bytes[end] == b'.')
                        {
                            end += 1;
                        }
                        if let Ok(token) = std::str::from_utf8(&bytes[i..end]) {
                            let clean = token.trim_end_matches(['-', '.']);
                            if clean.len() > p_bytes.len() + 1 {
                                found.insert(clean.to_string());
                            }
                        }
                        i = end;
                        continue;
                    }
                }
                i += 1;
            }
            if safe_limit < bytes.len() {
                carry = bytes[safe_limit..].to_vec();
            } else {
                carry.clear();
            }
        }
        found
    }

    /// Probes the user's installed `codex`, `claude`, and `agy` CLIs and config files against Chiasma's Master Model Catalog.
    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn resolve_environment_model_catalog(
        toolchains: &[ToolchainStatus],
    ) -> (Vec<MasterModelCatalogEntry>, Vec<String>) {
        let home = crate::env_config::home_dir().unwrap_or_default();

        // 1. Probe Codex environment tokens (prefer lightweight models_cache.json before binary scan)
        let mut codex_tokens = std::collections::HashSet::new();
        let mut codex_source_label = "codex-cli".to_string();
        if let Some(tc) = toolchains.iter().find(|t| t.id == "codex") {
            if let Some(ref ver) = tc.version {
                codex_source_label = ver.clone();
            }
        }
        if !home.is_empty() {
            for rel in [".codex/models_cache.json", ".codex/config.toml"] {
                let p = Path::new(&home).join(rel);
                if p.exists() {
                    codex_tokens.extend(Self::extract_model_tokens_from_file(&p, "gpt-"));
                }
            }
        }
        if codex_tokens.is_empty() {
            if let Some(tc) = toolchains.iter().find(|t| t.id == "codex") {
                if let Some(ref bin) = tc.binary_path {
                    codex_tokens
                        .extend(Self::extract_model_tokens_from_file(Path::new(bin), "gpt-"));
                }
            }
        }

        // 2. Probe Claude Code environment tokens
        let mut claude_tokens = std::collections::HashSet::new();
        let mut claude_source_label = "claude-code".to_string();
        if let Some(tc) = toolchains.iter().find(|t| t.id == "claude_code") {
            if let Some(ref ver) = tc.version {
                claude_source_label = ver.clone();
            }
            if let Some(ref bin) = tc.binary_path {
                claude_tokens.extend(Self::extract_model_tokens_from_file(
                    Path::new(bin),
                    "claude-",
                ));
            }
        }
        if !home.is_empty() {
            for rel in [".claude/settings.json", ".claude.json"] {
                let p = Path::new(&home).join(rel);
                if p.exists() {
                    claude_tokens.extend(Self::extract_model_tokens_from_file(&p, "claude-"));
                }
            }
        }

        // 3. Probe Antigravity (`agy models`) if available
        let mut agy_tokens = std::collections::HashSet::new();
        let mut agy_source_label = "agy".to_string();
        if let Some(tc) = toolchains.iter().find(|t| t.id == "antigravity" && t.available) {
            if let Some(ref ver) = tc.version {
                agy_source_label = format!("agy {}", ver);
            }
            if let Some(ref bin) = tc.binary_path {
                if !bin.ends_with("antigravity-ide") {
                    let mut cmd = Command::new(bin);
                    cmd.arg("models");
                    if let Some(out) = Self::run_command_with_timeout(cmd, Duration::from_secs(10)) {
                        if out.status.success() {
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            for line in stdout.lines() {
                                if let Some(tok) = line.split_whitespace().next() {
                                    if tok.contains('-')
                                        && !tok.eq_ignore_ascii_case("fetching")
                                    {
                                        agy_tokens.insert(tok.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let (mut catalog, ignored) = Self::resolve_catalog_with_probed_tokens(
            &codex_tokens,
            &codex_source_label,
            &claude_tokens,
            &claude_source_label,
            &agy_tokens,
            &agy_source_label,
        );
        let remote = crate::remote_models::get_cached_remote_snapshot();
        merge_remote_models_into_catalog(&mut catalog, &remote);
        (catalog, ignored)
    }

    /// Resolves the model catalog from already-probed provider tokens, promoting valid unknown
    /// tokens (`claude-(opus|sonnet|haiku|fable)-\d+(-\d+)?`, `gpt-*`, `agy models`) to `local` entries.
    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn resolve_catalog_with_probed_tokens(
        codex_tokens: &std::collections::HashSet<String>,
        codex_source_label: &str,
        claude_tokens: &std::collections::HashSet<String>,
        claude_source_label: &str,
        agy_tokens: &std::collections::HashSet<String>,
        agy_source_label: &str,
    ) -> (Vec<MasterModelCatalogEntry>, Vec<String>) {
        let mut catalog = Self::master_model_catalog();
        let mut matched_env_tokens = std::collections::HashSet::new();
        for entry in &mut catalog {
            if entry.agent == "codex" {
                if codex_tokens.is_empty() {
                    entry.supported_in_env = true;
                    entry.detected_source = format!("{} (master fallback)", codex_source_label);
                } else {
                    let mut matched: Option<String> = None;
                    for alias in &entry.aliases {
                        if codex_tokens.contains(alias) {
                            matched = Some(alias.clone());
                            matched_env_tokens.insert(alias.clone());
                            break;
                        }
                        if let Some(found) = codex_tokens
                            .iter()
                            .find(|t| t.starts_with(alias) && t.len() <= alias.len() + 6)
                        {
                            matched = Some(alias.clone());
                            matched_env_tokens.insert(found.clone());
                            break;
                        }
                    }
                    if let Some(resolved) = matched {
                        entry.supported_in_env = true;
                        entry.resolved_cli_model = resolved;
                        entry.detected_source = codex_source_label.to_string();
                    } else {
                        entry.supported_in_env = false;
                        entry.detected_source = format!("unsupported in {}", codex_source_label);
                    }
                }
            } else if entry.agent == "claude_code" {
                if claude_tokens.is_empty() {
                    entry.supported_in_env = true;
                    entry.detected_source = format!("{} (master fallback)", claude_source_label);
                } else {
                    let mut matched: Option<String> = None;
                    for alias in &entry.aliases {
                        if claude_tokens.contains(alias) {
                            matched = Some(alias.clone());
                            matched_env_tokens.insert(alias.clone());
                            break;
                        }
                        if alias.starts_with("claude-") {
                            if let Some(found) = claude_tokens
                                .iter()
                                .find(|t| is_claude_dated_variant_of(t, alias))
                            {
                                matched = Some(found.clone());
                                matched_env_tokens.insert(found.clone());
                                break;
                            }
                        }
                    }
                    if let Some(resolved) = matched {
                        entry.supported_in_env = true;
                        entry.resolved_cli_model = resolved;
                        entry.detected_source = claude_source_label.to_string();
                    } else {
                        entry.supported_in_env = false;
                        entry.detected_source = format!("unsupported in {}", claude_source_label);
                    }
                }
            } else if entry.agent == "antigravity" {
                if agy_tokens.is_empty() {
                    entry.supported_in_env = true;
                    entry.detected_source = format!("{} (master fallback)", agy_source_label);
                } else {
                    let mut matched: Option<String> = None;
                    for alias in &entry.aliases {
                        if agy_tokens.contains(alias) {
                            matched.get_or_insert_with(|| alias.clone());
                            matched_env_tokens.insert(alias.clone());
                        }
                        for found in agy_tokens.iter().filter(|t| t.starts_with(alias)) {
                            matched.get_or_insert_with(|| found.clone());
                            matched_env_tokens.insert(found.clone());
                        }
                    }
                    if let Some(resolved) = matched {
                        entry.supported_in_env = true;
                        entry.resolved_cli_model = resolved;
                        entry.detected_source = agy_source_label.to_string();
                    } else {
                        entry.supported_in_env = false;
                        entry.detected_source = format!("unsupported in {}", agy_source_label);
                    }
                }
            }
        }

        for entry in &catalog {
            let tokens = match entry.agent.as_str() {
                "codex" => codex_tokens,
                "claude_code" => claude_tokens,
                _ => agy_tokens,
            };
            matched_env_tokens.extend(entry.aliases.iter().filter(|a| tokens.contains(*a)).cloned());
        }

        let mut existing_ids: std::collections::HashSet<String> =
            catalog.iter().map(|e| e.id.clone()).collect();
        let mut ignored_unknown: Vec<String> = Vec::new();

        promote_provider_tokens(
            codex_tokens,
            "codex",
            codex_source_label,
            is_valid_dynamic_codex_model,
            &matched_env_tokens,
            &mut existing_ids,
            &mut catalog,
            &mut ignored_unknown,
        );
        promote_provider_tokens(
            claude_tokens,
            "claude_code",
            claude_source_label,
            is_valid_dynamic_claude_model,
            &matched_env_tokens,
            &mut existing_ids,
            &mut catalog,
            &mut ignored_unknown,
        );
        let agy_ungrouped_tokens = promote_agy_effort_families(
            agy_tokens,
            agy_source_label,
            &matched_env_tokens,
            &mut existing_ids,
            &mut catalog,
        );
        promote_provider_tokens(
            &agy_ungrouped_tokens,
            "antigravity",
            agy_source_label,
            is_valid_dynamic_agy_model,
            &matched_env_tokens,
            &mut existing_ids,
            &mut catalog,
            &mut ignored_unknown,
        );

        ignored_unknown.sort();
        ignored_unknown.truncate(24);

        (catalog, ignored_unknown)
    }
}

/// Splits an `agy models` ID such as `gemini-helium-high` into its base model and effort.
fn split_agy_effort_suffix(token: &str) -> Option<(&str, &str)> {
    let (base, effort) = token.rsplit_once('-')?;
    (!base.is_empty() && matches!(effort, "low" | "medium" | "high" | "xhigh"))
        .then_some((base, effort))
}

/// `agy models` lists one ID per effort of the same model, so register each model once and
/// return the tokens that carry no effort suffix.
///
/// The entry ID is a real variant (`claude-opus-5-5-high`) rather than the bare base name because
/// catalog IDs are looked up without the agent, and the base name belongs to Claude Code's own entry.
fn promote_agy_effort_families(
    tokens: &std::collections::HashSet<String>,
    source_label: &str,
    matched_env_tokens: &std::collections::HashSet<String>,
    existing_ids: &mut std::collections::HashSet<String>,
    catalog: &mut Vec<MasterModelCatalogEntry>,
) -> std::collections::HashSet<String> {
    let mut families: std::collections::BTreeMap<&str, Vec<&str>> =
        std::collections::BTreeMap::new();
    let mut ungrouped = std::collections::HashSet::new();
    for token in tokens.iter().filter(|t| !matched_env_tokens.contains(*t)) {
        match split_agy_effort_suffix(token) {
            Some((base, effort)) if is_valid_dynamic_agy_model(token) => {
                families.entry(base).or_default().push(effort);
            }
            _ => {
                ungrouped.insert(token.clone());
            }
        }
    }
    for (base, mut efforts) in families {
        efforts.sort_by_key(|effort| effort_rank(effort));
        let mut entry = build_dynamic_model_entry(base, "antigravity", source_label, "local");
        let default_effort = [entry.default_effort.as_str(), "high", "medium"]
            .into_iter()
            .find(|effort| efforts.contains(effort))
            .unwrap_or(efforts[0])
            .to_string();
        entry.id = format!("{base}-{default_effort}");
        entry.resolved_cli_model = entry.id.clone();
        entry.aliases = efforts.iter().map(|effort| format!("{base}-{effort}")).collect();
        if ungrouped.remove(base) {
            entry.aliases.push(base.to_string());
        }
        entry.supported_efforts = efforts.into_iter().map(str::to_string).collect();
        entry.default_effort = default_effort;
        if existing_ids.insert(entry.id.clone()) {
            catalog.push(entry);
        }
    }
    ungrouped
}

fn promote_provider_tokens(
    tokens: &std::collections::HashSet<String>,
    agent: &str,
    source_label: &str,
    validator: fn(&str) -> bool,
    matched_env_tokens: &std::collections::HashSet<String>,
    existing_ids: &mut std::collections::HashSet<String>,
    catalog: &mut Vec<MasterModelCatalogEntry>,
    ignored_unknown: &mut Vec<String>,
) {
    let mut sorted: Vec<&String> = tokens
        .iter()
        .filter(|t| !matched_env_tokens.contains(*t))
        .collect();
    sorted.sort();
    for token in sorted {
        if validator(token) {
            if existing_ids.insert(token.clone()) {
                catalog.push(build_dynamic_model_entry(token, agent, source_label, "local"));
            }
        } else {
            ignored_unknown.push(token.clone());
        }
    }
}

/// Matches `claude-(opus|sonnet|haiku|fable)-\d+(-\d+)?`.
fn is_claude_dated_variant_of(token: &str, alias: &str) -> bool {
    let Some(rest) = token.strip_prefix(alias) else {
        return false;
    };
    let Some(after_dash) = rest.strip_prefix('-') else {
        return false;
    };
    after_dash.len() >= 4 && after_dash.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_dynamic_claude_model(token: &str) -> bool {
    let Some(rest) = token.strip_prefix("claude-") else {
        return false;
    };
    let Some(ver) = ["opus-", "sonnet-", "haiku-", "fable-"]
        .iter()
        .find_map(|prefix| rest.strip_prefix(prefix))
    else {
        return false;
    };
    let mut parts = ver.split('-');
    let Some(major) = parts.next() else {
        return false;
    };
    if major.is_empty() || !major.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(minor) => {
            !minor.is_empty()
                && minor.bytes().all(|b| b.is_ascii_digit())
                && parts.next().is_none()
        }
    }
}

/// Matches `gpt-*` with at least one digit and valid model identifier characters.
fn is_valid_dynamic_codex_model(token: &str) -> bool {
    let Some(rest) = token.strip_prefix("gpt-") else {
        return false;
    };
    !rest.is_empty()
        && !rest.ends_with(['-', '.'])
        && rest.bytes().any(|b| b.is_ascii_digit())
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

/// Validates tokens returned from `agy models`.
fn is_valid_dynamic_agy_model(token: &str) -> bool {
    !token.is_empty()
        && token.contains('-')
        && !token.ends_with(['-', '.'])
        && token
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

fn title_case_segment(seg: &str) -> String {
    let mut chars = seg.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn infer_claude_label_and_tier(id: &str) -> (String, String, &'static str) {
    let rest = id.strip_prefix("claude-").unwrap_or(id);
    let mut parts = rest.splitn(2, '-');
    let family = parts.next().unwrap_or("model");
    let version = parts.next().unwrap_or("").replace('-', ".");
    let family_title = title_case_segment(family);
    let label = if version.is_empty() {
        family_title
    } else {
        format!("{family_title} {version}")
    };
    let tier = match family {
        "opus" => "flagship",
        "haiku" => "lightweight",
        _ => "balanced",
    };
    (label.clone(), label, tier)
}

fn infer_codex_label_and_tier(id: &str) -> (String, String, &'static str) {
    let rest = id.strip_prefix("gpt-").unwrap_or(id);
    let mut segments = rest.split('-');
    let version = segments.next().unwrap_or("");
    let suffix: Vec<String> = segments.map(title_case_segment).collect();
    let label = if suffix.is_empty() {
        format!("GPT-{version}")
    } else {
        format!("GPT-{version} {}", suffix.join(" "))
    };
    let lower = id.to_ascii_lowercase();
    let tier = if lower.contains("mini") || lower.contains("nano") || lower.contains("luna") {
        "lightweight"
    } else if lower.contains("astra") || lower.contains("pro") || lower.contains("max") {
        "flagship"
    } else {
        "balanced"
    };
    (label.clone(), label, tier)
}

fn infer_agy_label_and_tier(id: &str) -> (String, String, &'static str) {
    if id.starts_with("claude-") {
        let (name, _, tier) = infer_claude_label_and_tier(id);
        // Claude Code lists the same model, so the name alone cannot tell the two rows apart.
        return (format!("Claude {name} (Antigravity)"), format!("{name} (Antigravity)"), tier);
    }
    let words: Vec<String> = id.split('-').map(title_case_segment).collect();
    let label = words.join(" ");
    let lower = id.to_ascii_lowercase();
    let tier = if lower.contains("lite") || lower.contains("flash") {
        "lightweight"
    } else if lower.contains("pro") || lower.contains("ultra") || lower.contains("opus") {
        "flagship"
    } else {
        "balanced"
    };
    (label.clone(), label, tier)
}

/// Builds a `MasterModelCatalogEntry` for a dynamically discovered model ID, inferring display label,
/// family/tier, and supported reasoning efforts from the ID.
pub fn build_dynamic_model_entry(
    id: &str,
    agent: &str,
    detected_source: &str,
    source: &str,
) -> MasterModelCatalogEntry {
    let (label, short_label, tier) = match agent {
        "claude_code" => infer_claude_label_and_tier(id),
        "codex" => infer_codex_label_and_tier(id),
        _ => infer_agy_label_and_tier(id),
    };
    let supported_efforts: Vec<String> = match agent {
        "codex" => vec!["low", "medium", "high", "xhigh", "max", "ultra"],
        "claude_code" => vec!["low", "medium", "high", "xhigh", "max"],
        _ if tier == "flagship" => vec!["low", "medium", "high", "xhigh"],
        _ => vec!["low", "medium", "high"],
    }
    .into_iter()
    .map(str::to_string)
    .collect();
    let default_effort = match (agent, tier) {
        ("codex", "flagship") => "xhigh",
        (_, "lightweight") => "medium",
        _ => "high",
    }
    .to_string();

    MasterModelCatalogEntry {
        id: id.to_string(),
        agent: agent.to_string(),
        label,
        short_label,
        tier: tier.to_string(),
        default_effort,
        supported_efforts,
        description: format!("Detected dynamically from {detected_source}"),
        aliases: vec![id.to_string()],
        resolved_cli_model: id.to_string(),
        supported_in_env: true,
        detected_source: detected_source.to_string(),
        source: source.to_string(),
        requires_cli_update: source == "remote",
    }
}

/// Merges remote provider models (`source = "remote"`) into the catalog.
/// Models that are absent from the local CLI are marked with `requires_cli_update = true`.
pub fn merge_remote_models_into_catalog(
    catalog: &mut Vec<MasterModelCatalogEntry>,
    remote: &crate::remote_models::RemoteModelSnapshot,
) {
    merge_remote_provider_set(
        catalog,
        &remote.anthropic_models,
        "claude_code",
        "anthropic /v1/models",
        is_valid_dynamic_claude_model,
    );
    merge_remote_provider_set(
        catalog,
        &remote.openai_models,
        "codex",
        "openai /v1/models",
        is_valid_dynamic_codex_model,
    );
}

fn merge_remote_provider_set(
    catalog: &mut Vec<MasterModelCatalogEntry>,
    remote_ids: &std::collections::HashSet<String>,
    agent: &str,
    detected_source: &str,
    validator: fn(&str) -> bool,
) {
    let mut sorted: Vec<&String> = remote_ids.iter().filter(|id| validator(id)).collect();
    sorted.sort();
    for id in sorted {
        if let Some(existing) = catalog.iter_mut().find(|e| e.id == *id) {
            if !existing.supported_in_env {
                existing.supported_in_env = true;
                existing.source = "remote".to_string();
                existing.detected_source = detected_source.to_string();
                existing.requires_cli_update = true;
            }
        } else if !catalog.iter().any(|e| e.agent == agent && e.aliases.contains(id)) {
            catalog.push(build_dynamic_model_entry(id, agent, detected_source, "remote"));
        }
    }
}

/// Computes a lightweight fingerprint `(toolchain_id, version, binary_mtime_secs)` for agent CLIs
/// so callers can detect binary upgrades or replacements without re-spawning `--version`.
#[must_use]
pub fn compute_cli_fingerprint(
    toolchains: &[ToolchainStatus],
) -> Vec<(String, Option<String>, Option<u64>)> {
    let mut out = Vec::new();
    for tc in toolchains {
        if !matches!(tc.id.as_str(), "claude_code" | "codex" | "antigravity") {
            continue;
        }
        let mtime_secs = tc.binary_path.as_deref().and_then(|p| {
            std::fs::metadata(p)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
        });
        out.push((tc.id.clone(), tc.version.clone(), mtime_secs));
    }
    out
}

/// Entry in Chiasma's Master Model Catalog, with known CLI aliases to absorb version/naming differences
/// and environment-probed availability (`supported_in_env`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterModelCatalogEntry {
    pub id: String,
    pub agent: String,
    pub label: String,
    pub short_label: String,
    pub tier: String,
    pub default_effort: String,
    pub supported_efforts: Vec<String>,
    pub description: String,
    pub aliases: Vec<String>,
    pub resolved_cli_model: String,
    pub supported_in_env: bool,
    pub detected_source: String,
    pub source: String,
    pub requires_cli_update: bool,
}

const MAX_EVENTS_PER_SESSION: usize = 4000;
const MAX_RAW_LINES_PER_SESSION: usize = 4000;
const MAX_RETAINED_FINISHED_SESSIONS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionOrigin {
    Direct,
    Managed,
    OrchestratorWorker,
}

/// Maximum bytes retained per single NDJSON/stderr line before draining excess bytes to `\n`.
const MAX_STREAM_LINE_BYTES: usize = 512 * 1024;

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<usize> {
    buf.clear();
    let mut total_read = 0usize;
    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            return Ok(total_read);
        }
        let newline_pos = available.iter().position(|&b| b == b'\n');
        let take_len = match newline_pos {
            Some(pos) => pos + 1,
            None => available.len(),
        };
        if buf.len() < max_bytes {
            let remaining = max_bytes - buf.len();
            let copy_len = take_len.min(remaining);
            buf.extend_from_slice(&available[..copy_len]);
        }
        total_read = total_read.saturating_add(take_len);
        reader.consume(take_len);
        if newline_pos.is_some() {
            return Ok(total_read);
        }
    }
}

/// Live state snapshot of a spawned agent subprocess.
#[derive(Debug, Clone)]
pub struct SessionStreamSnapshot {
    pub session_id: String,
    pub agent: AgentKind,
    pub origin: SessionOrigin,
    pub pid: Option<u32>,
    pub external_session_id: Option<String>,
    pub system_model: Option<String>,
    pub status: SessionStatus,
    pub events: Vec<StructuredSessionEvent>,
    pub raw_lines: Vec<String>,
    pub turn_seq: u64,
}

/// Snapshot bundled with monotonic base sequence numbers for ring-buffered `events` and `raw_lines`.
#[derive(Debug, Clone)]
pub struct SessionStreamSnapshotWithSeq {
    pub snapshot: SessionStreamSnapshot,
    pub base_event_seq: u64,
    pub base_raw_line_seq: u64,
}

struct AcpRuntimeState {
    cwd: String,
    harness_mode: HarnessMode,
    acp_session_id: String,
    next_rpc_id: u64,
    active_prompt_req_id: Option<u64>,
    active_prompt_started_at: Option<Instant>,
    cancel_requested: bool,
    last_model_id: Option<String>,
    last_thought_level: Option<String>,
    last_mode: Option<String>,
    /// Set when the turn was requested in auto mode; permission requests are answered
    /// without surfacing to the user even if agy ignored or rejected `mode=auto`.
    auto_allow_permissions: bool,
    pending_permissions: HashMap<String, AcpPendingPermission>,
    pending_sync_rpc: HashMap<u64, mpsc::Sender<Result<JsonValue, String>>>,
}

#[derive(Clone, Debug)]
struct CodexResidentState {
    thread_id: String,
    next_rpc_id: i64,
    cwd: String,
    approval_mode: String,
    chiasma_mcp_only: bool,
    keep_alive: bool,
}

struct ManagedProcess {
    pid: u32,
    agent: AgentKind,
    origin: SessionOrigin,
    external_session_id: Option<String>,
    system_model: Option<String>,
    status: SessionStatus,
    events: VecDeque<StructuredSessionEvent>,
    raw_lines: VecDeque<String>,
    base_event_seq: u64,
    base_raw_line_seq: u64,
    seen_tool_call_ids: std::collections::HashSet<String>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    child: Option<Child>,
    group_terminated: bool,
    finished_seq: u64,
    turn_seq: u64,
    acp: Option<AcpRuntimeState>,
    codex_children: Option<Arc<Mutex<CodexSubagentRollouts>>>,
    codex_resident: Option<CodexResidentState>,
    pending_codex_rpc_ids: HashMap<String, CodexApprovalRpcInfo>,
    change_notifier: Arc<(Mutex<u64>, Condvar)>,
    finish_wakeup: Option<Arc<(Mutex<bool>, Condvar)>>,
    /// Timing and token usage of the current turn, recorded once as `llm.turn` when it ends.
    turn_metrics: TurnTracker,
    metrics_session: MetricLabel,
}

/// Stable provider id used in metrics labels (`claude_code`, `codex`, `antigravity`).
#[must_use]
pub fn agent_metric_name(agent: &AgentKind) -> &str {
    match agent {
        AgentKind::ClaudeCode => "claude_code",
        AgentKind::Codex => "codex",
        AgentKind::Antigravity => "antigravity",
        AgentKind::Custom(name) => name.as_str(),
    }
}

fn origin_metric_name(origin: SessionOrigin) -> &'static str {
    match origin {
        SessionOrigin::Direct => "direct",
        SessionOrigin::Managed => "managed",
        SessionOrigin::OrchestratorWorker => "orchestrator_worker",
    }
}

/// Model and effort named on the CLI command line (`--model`/`-m`, `--effort`, `-c model_reasoning_effort="x"`).
fn launch_metric_labels(args: &[String]) -> (Option<MetricLabel>, Option<MetricLabel>) {
    let mut model = None;
    let mut effort = None;
    for pair in args.windows(2) {
        let [flag, value] = pair else { continue };
        match flag.as_str() {
            "--model" | "-m" => model = Some(MetricLabel::new(value)),
            "--effort" => effort = Some(MetricLabel::new(value)),
            "-c" | "--config" => {
                if let Some(raw) = value.strip_prefix("model_reasoning_effort=") {
                    effort = Some(MetricLabel::new(raw.trim_matches('"')));
                }
            }
            _ => {}
        }
    }
    (model, effort)
}

enum CodexHandshakeStage {
    AwaitingInitialize,
    AwaitingThread,
    ActiveTurn,
}

struct CodexAppServerHandshake {
    stage: CodexHandshakeStage,
    launch: CodexAppServerLaunch,
    thread_id: Option<String>,
}

impl CodexAppServerHandshake {
    fn new(launch: CodexAppServerLaunch) -> Self {
        Self {
            stage: CodexHandshakeStage::AwaitingInitialize,
            launch,
            thread_id: None,
        }
    }

    /// Advances the `codex app-server` JSON-RPC 2.0 handshake when `initialize` (`id: 1`)
    /// or `thread/start` / `thread/resume` (`id: 2`) completes, returning lines to write to `stdin`.
    fn on_stdout_line(&mut self, trimmed: &str) -> Vec<String> {
        if matches!(self.stage, CodexHandshakeStage::ActiveTurn) {
            return Vec::new();
        }
        let Ok(val) = JsonValue::parse(trimmed) else {
            return Vec::new();
        };
        if val.get("method").is_some() || val.get("error").is_some() {
            return Vec::new();
        }
        let Some(id) = val.get("id").and_then(JsonValue::as_i64) else {
            return Vec::new();
        };
        match (&self.stage, id) {
            (CodexHandshakeStage::AwaitingInitialize, 1) => {
                self.stage = CodexHandshakeStage::AwaitingThread;
                vec![
                    self.launch.initialized_notification.clone(),
                    self.launch.thread_request.clone(),
                ]
            }
            (CodexHandshakeStage::AwaitingThread, 2) => {
                let Some(tid) = val
                    .pointer("/result/thread/id")
                    .or_else(|| val.pointer("/result/threadId"))
                    .and_then(JsonValue::as_str)
                else {
                    return Vec::new();
                };
                self.stage = CodexHandshakeStage::ActiveTurn;
                self.thread_id = Some(tid.to_string());
                let turn_req = self.launch.turn_request_template.replace(
                    CODEX_THREAD_ID_PLACEHOLDER,
                    &crate::json::escape_json_str(tid),
                );
                vec![turn_req]
            }
            _ => Vec::new(),
        }
    }
}

impl ManagedProcess {
    fn finish_turn_metrics(&mut self) {
        let outcome = match self.status {
            SessionStatus::Completed => "completed",
            SessionStatus::Failed => "failed",
            _ => return,
        };
        if self.turn_metrics.finished() || !crate::metrics::enabled() {
            return;
        }
        let base = MetricAttrs::new()
            .label(MetricKey::Agent, agent_metric_name(&self.agent))
            .label(MetricKey::Origin, origin_metric_name(self.origin))
            .with(MetricKey::Session, self.metrics_session.clone())
            .with(MetricKey::Pid, self.pid);
        if let Some(record) = self.turn_metrics.finish(base, outcome, self.system_model.as_deref()) {
            crate::metrics::emit(record);
        }
    }

    fn notify_change(&mut self) {
        self.finish_turn_metrics();
        let (ref lock, ref cvar) = *self.change_notifier;
        let mut gen = lock_or_recover(lock);
        *gen = gen.saturating_add(1);
        cvar.notify_all();
        if matches!(self.status, SessionStatus::Completed | SessionStatus::Failed) {
            if let Some(ref wakeup) = self.finish_wakeup {
                let (ref wlock, ref wcvar) = **wakeup;
                let mut pending = lock_or_recover(wlock);
                *pending = true;
                wcvar.notify_one();
            }
        }
    }

    fn push_event(&mut self, ev: StructuredSessionEvent) {
        if let StructuredSessionEvent::ToolCall { ref id, .. } = ev {
            if !id.is_empty() {
                if self.seen_tool_call_ids.contains(id) {
                    return;
                }
                if self.seen_tool_call_ids.len() >= 4096 {
                    self.seen_tool_call_ids.clear();
                }
                self.seen_tool_call_ids.insert(id.clone());
            }
        }
        if let StructuredSessionEvent::AgentMessage { ref text } = ev {
            let trimmed = text.trim();
            if !trimmed.is_empty()
                && matches!(
                    self.events.back(),
                    Some(StructuredSessionEvent::AgentMessage { text: prev }) if prev.trim() == trimmed
                )
            {
                return;
            }
        }
        if self.events.len() >= MAX_EVENTS_PER_SESSION {
            self.events.pop_front();
            self.base_event_seq = self.base_event_seq.saturating_add(1);
        }
        self.events.push_back(ev);
        self.notify_change();
    }

    fn push_raw_line(&mut self, line: String) {
        if self.raw_lines.len() >= MAX_RAW_LINES_PER_SESSION {
            self.raw_lines.pop_front();
            self.base_raw_line_seq = self.base_raw_line_seq.saturating_add(1);
        }
        self.raw_lines.push_back(line);
        self.notify_change();
    }
}

fn write_stdin_line(stdin_arc: &Arc<Mutex<Option<ChildStdin>>>, line: &str) -> Result<(), String> {
    let mut guard = lock_or_recover(stdin_arc);
    let stdin = guard
        .as_mut()
        .ok_or_else(|| "stdin is closed for this session".to_string())?;
    writeln!(stdin, "{}", line).map_err(|e| format!("stdin write error: {}", e))?;
    stdin
        .flush()
        .map_err(|e| format!("stdin flush error: {}", e))
}

fn write_stdin_lines(stdin_arc: &Arc<Mutex<Option<ChildStdin>>>, lines: &[String]) {
    let mut guard = lock_or_recover(stdin_arc);
    if let Some(ref mut stdin) = *guard {
        for line in lines {
            let _ = writeln!(stdin, "{}", line);
        }
        let _ = stdin.flush();
    }
}

/// Spawns and manages real background processes (`claude`, `codex app-server`, `codex exec --json`, `agy`)
/// inside isolated Git worktrees, streaming NDJSON / JSON-RPC 2.0 events and forwarding `stdin`.
pub const SESSION_BUSY: &str = "この会話の実行が完了するのを待っています";

struct LiveProcessRunnerInner {
    instance_id: String,
    launch_lock: Mutex<()>,
    processes: Mutex<HashMap<String, Arc<Mutex<ManagedProcess>>>>,
    seq_counter: Arc<std::sync::atomic::AtomicU64>,
    /// `(session_id, agent)` ごとに、直近の起動で使ったプロバイダーアカウント。メモリ上のみ。
    launch_accounts: Mutex<HashMap<(String, String), String>>,
    /// 別アカウントで再開 ID を付けて起動した `(session_id, agent)`。結果が出るまで残す。メモリ上のみ。
    switched_resumes: Mutex<HashSet<(String, String)>>,
    wakeup_notifier: Mutex<Option<Arc<(Mutex<bool>, Condvar)>>>,
}

impl Default for LiveProcessRunnerInner {
    fn default() -> Self {
        static RUNNER_INSTANCE_SEQ: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let seq = RUNNER_INSTANCE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let instance_id = format!("r-{}-{nanos}-{seq}", std::process::id());
        Self {
            instance_id,
            launch_lock: Mutex::new(()),
            processes: Mutex::new(HashMap::new()),
            seq_counter: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            launch_accounts: Mutex::new(HashMap::new()),
            switched_resumes: Mutex::new(HashSet::new()),
            wakeup_notifier: Mutex::new(None),
        }
    }
}

impl Drop for LiveProcessRunnerInner {
    fn drop(&mut self) {
        let procs: Vec<Arc<Mutex<ManagedProcess>>> = {
            let map = lock_or_recover(&self.processes);
            map.values().cloned().collect()
        };
        for p_arc in procs {
            LiveProcessRunner::terminate_managed_process(&p_arc);
        }
    }
}

#[derive(Clone, Default)]
pub struct LiveProcessRunner {
    inner: Arc<LiveProcessRunnerInner>,
}

impl LiveProcessRunner {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(LiveProcessRunnerInner::default()),
        }
    }

    pub fn instance_id(&self) -> &str {
        &self.inner.instance_id
    }

    pub fn set_wakeup_notifier(&self, wakeup: Arc<(Mutex<bool>, Condvar)>) {
        let mut guard = lock_or_recover(&self.inner.wakeup_notifier);
        *guard = Some(wakeup);
    }

    pub fn session_busy(&self, id: &str) -> bool {
        self.busy_origin(id).is_some()
    }

    /// 起動に使ったアカウントを `(session_id, agent)` に記録する（ファイルには保存しない）。
    pub fn record_launch_account(&self, session_id: &str, agent: &str, account_id: &str) {
        lock_or_recover(&self.inner.launch_accounts).insert(
            (session_id.to_string(), agent.to_string()),
            account_id.to_string(),
        );
    }

    /// 別アカウントでの再開として起動したことを記録する（`mark`）／消す（`!mark`）。
    pub fn set_switched_resume(&self, session_id: &str, agent: &str, mark: bool) {
        let key = (session_id.to_string(), agent.to_string());
        let mut set = lock_or_recover(&self.inner.switched_resumes);
        if mark {
            set.insert(key);
        } else {
            set.remove(&key);
        }
    }

    pub fn has_switched_resume(&self, session_id: &str, agent: &str) -> bool {
        lock_or_recover(&self.inner.switched_resumes)
            .contains(&(session_id.to_string(), agent.to_string()))
    }

    /// 直近の起動で使ったアカウント。未記録なら `None`。
    pub fn last_launch_account(&self, session_id: &str, agent: &str) -> Option<String> {
        lock_or_recover(&self.inner.launch_accounts)
            .get(&(session_id.to_string(), agent.to_string()))
            .cloned()
    }

    pub fn busy_origin(&self, id: &str) -> Option<SessionOrigin> {
        let process = lock_or_recover(&self.inner.processes).get(id).cloned()?;
        let guard = lock_or_recover(&process);
        matches!(guard.status, SessionStatus::Running | SessionStatus::AwaitingApproval)
            .then_some(guard.origin)
    }

    fn terminate_managed_process(proc_arc: &Arc<Mutex<ManagedProcess>>) {
        let (pid, stdin_arc, mut child_opt, should_terminate_group, waiters) = {
            let mut guard = lock_or_recover(proc_arc);
            let was_active = matches!(
                guard.status,
                SessionStatus::Running | SessionStatus::AwaitingApproval
            );
            if was_active {
                guard.status = SessionStatus::Failed;
            }
            let mut waiters = Vec::new();
            if let Some(ref mut acp) = guard.acp {
                acp.active_prompt_req_id = None;
                acp.pending_permissions.clear();
                for (_, tx) in acp.pending_sync_rpc.drain() {
                    waiters.push(tx);
                }
            }
            let child_opt = guard.child.take();
            let should_terminate_group = !guard.group_terminated && child_opt.is_some();
            guard.group_terminated = true;
            if was_active {
                guard.notify_change();
            }
            (
                guard.pid,
                Arc::clone(&guard.stdin),
                child_opt,
                should_terminate_group,
                waiters,
            )
        };
        *lock_or_recover(&stdin_arc) = None;
        for tx in waiters {
            let _ = tx.send(Err("ACP process terminated".to_string()));
        }
        if should_terminate_group {
            crate::terminate_pid_tree(pid);
        }
        if let Some(ref mut child) = child_opt {
            let start = Instant::now();
            let mut exited = false;
            while start.elapsed() < Duration::from_millis(300) {
                if let Ok(Some(_)) = child.try_wait() {
                    exited = true;
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            if !exited {
                if should_terminate_group {
                    crate::force_kill_pid_tree(pid);
                }
                let _ = child.kill();
                let _ = child.wait();
            }
        } else if should_terminate_group {
            thread::sleep(Duration::from_millis(50));
            crate::force_kill_pid_tree(pid);
        }
    }

    fn prune_finished_sessions(&self) {
        let entries: Vec<(String, Arc<Mutex<ManagedProcess>>)> = {
            let map = lock_or_recover(&self.inner.processes);
            map.iter().map(|(k, v)| (k.clone(), Arc::clone(v))).collect()
        };
        let mut finished: Vec<(String, u64)> = Vec::new();
        for (k, v) in entries {
            let g = lock_or_recover(&v);
            let is_live_resident_acp = g.acp.is_some()
                && !g.group_terminated
                && g.child.is_some()
                && lock_or_recover(&g.stdin).is_some();
            let is_live_resident_codex = g
                .codex_resident
                .as_ref()
                .is_some_and(|r| r.keep_alive && !r.thread_id.is_empty())
                && !g.group_terminated
                && g.child.is_some()
                && lock_or_recover(&g.stdin).is_some();
            if matches!(g.status, SessionStatus::Completed | SessionStatus::Failed)
                && !is_live_resident_acp
                && !is_live_resident_codex
            {
                finished.push((k, g.finished_seq));
            }
        }
        let evicted: Vec<Arc<Mutex<ManagedProcess>>> = if finished.len() > MAX_RETAINED_FINISHED_SESSIONS {
            finished.sort_by_key(|(_, seq)| *seq);
            let remove_cnt = finished.len() - MAX_RETAINED_FINISHED_SESSIONS;
            let mut map = lock_or_recover(&self.inner.processes);
            let mut evicted = Vec::new();
            for (k, _) in finished.into_iter().take(remove_cnt) {
                if let Some(p) = map.remove(&k) {
                    evicted.push(p);
                }
            }
            evicted
        } else {
            Vec::new()
        };
        for p_arc in evicted {
            Self::terminate_managed_process(&p_arc);
        }
    }

    /// Spawns an agent process keeping stdin open (for interactive JSON-RPC / tests).
    pub fn spawn_session_process(
        &self,
        session_id: &str,
        agent: AgentKind,
        launch_cmd: &AgentLaunchCommand,
        initial_stdin_lines: &[String],
    ) -> Result<u32, String> {
        self.spawn_session_process_with_stdin_mode(
            session_id,
            agent,
            launch_cmd,
            initial_stdin_lines,
            true,
        )
    }

    fn spawn_piped_child(
        launch_cmd: &AgentLaunchCommand,
        cwd_path: &Path,
        extra_env: &[(String, String)],
    ) -> Result<Child, String> {
        crate::env_config::ensure_agent_binary_allowed(&launch_cmd.program)?;
        let mut cmd = Command::new(&launch_cmd.program);
        cmd.args(&launch_cmd.args)
            .current_dir(cwd_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::worktree::WorktreeManager::apply_isolated_cargo_target_dir_if_unset(
            &mut cmd,
            cwd_path,
        );
        crate::apply_claude_config_dir_if_needed(&mut cmd, &launch_cmd.program);
        if Path::new(&launch_cmd.program).file_name().is_some_and(|name| name == "codex") {
            for key in ["CODEX_THREAD_ID", "CODEX_SESSION_ID", "CODEX_TOOL_CALL_ID"] {
                cmd.env_remove(key);
            }
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }

        #[cfg(unix)]
        {
            cmd.process_group(0);
        }

        cmd.spawn()
            .map_err(|e| format!("failed to spawn '{}': {}", launch_cmd.program, e))
    }

    fn spawn_stderr_reader(
        proc_ref: Arc<Mutex<ManagedProcess>>,
        stderr_handle: Option<std::process::ChildStderr>,
    ) -> Option<mpsc::Receiver<()>> {
        stderr_handle.map(|stderr| {
            let (done, receiver) = mpsc::channel();
            thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut buf = Vec::with_capacity(2048);
                loop {
                    match read_bounded_line(&mut reader, &mut buf, MAX_STREAM_LINE_BYTES) {
                        Ok(0) => break,
                        Ok(total_read) => {
                            if total_read > MAX_STREAM_LINE_BYTES {
                                let mut guard = lock_or_recover(&proc_ref);
                                guard.push_raw_line(format!(
                                    "[truncated stderr line: {} bytes > {} byte limit]",
                                    total_read, MAX_STREAM_LINE_BYTES
                                ));
                                continue;
                            }
                            let line_cow = String::from_utf8_lossy(&buf);
                            let trimmed = line_cow.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            let mut guard = lock_or_recover(&proc_ref);
                            guard.push_raw_line(format!("[stderr] {}", trimmed));
                            if !trimmed.starts_with(
                                "WARNING: proceeding, even though we could not create PATH aliases",
                            ) && !trimmed
                                .starts_with("warning: --mode auto is not available")
                            {
                                guard.push_event(StructuredSessionEvent::StderrLine {
                                    text: trimmed.to_string(),
                                });
                            }
                        }
                        Err(_) => break,
                    }
                }
                let _ = done.send(());
            });
            receiver
        })
    }

    /// Spawns an agent process with explicit stdin lifecycle:
    /// - `keep_stdin_open = false` closes stdin immediately after writing `initial_stdin_lines` (prevents `codex exec` / `claude -p` stdin EOF hangs).
    pub fn spawn_session_process_with_stdin_mode(
        &self,
        session_id: &str,
        agent: AgentKind,
        launch_cmd: &AgentLaunchCommand,
        initial_stdin_lines: &[String],
        keep_stdin_open: bool,
    ) -> Result<u32, String> {
        self.spawn_session_process_with_origin(
            session_id,
            agent,
            launch_cmd,
            initial_stdin_lines,
            keep_stdin_open,
            SessionOrigin::Direct,
        )
    }

    pub fn spawn_session_process_with_origin(
        &self,
        session_id: &str,
        agent: AgentKind,
        launch_cmd: &AgentLaunchCommand,
        initial_stdin_lines: &[String],
        keep_stdin_open: bool,
        origin: SessionOrigin,
    ) -> Result<u32, String> {
        self.spawn_session_process_with_origin_and_env(
            session_id,
            agent,
            launch_cmd,
            initial_stdin_lines,
            keep_stdin_open,
            origin,
            &[],
        )
    }

    /// Spawns either `codex exec --json` or `codex app-server --stdio` according to `CodexLaunchPlan`.
    pub fn spawn_codex_launch_plan(
        &self,
        session_id: &str,
        plan: &CodexLaunchPlan,
        origin: SessionOrigin,
        extra_env: &[(String, String)],
    ) -> Result<u32, String> {
        match plan {
            CodexLaunchPlan::Exec(cmd) => self.spawn_session_process_with_origin_and_env(
                session_id,
                AgentKind::Codex,
                cmd,
                &[],
                false,
                origin,
                extra_env,
            ),
            CodexLaunchPlan::AppServer(launch) => self.spawn_session_process_internal(
                session_id,
                AgentKind::Codex,
                &launch.command,
                std::slice::from_ref(&launch.initialize_request),
                true,
                origin,
                extra_env,
                Some((launch.clone(), None)),
            ),
        }
    }

    /// Returns the PID of an idle resident `codex app-server` process if it can accept another turn.
    pub fn can_reuse_codex_resident(
        &self,
        session_id: &str,
        cwd: &str,
        approval_mode: &str,
        chiasma_mcp_only: bool,
    ) -> Option<u32> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id).cloned()
        }?;
        let mut guard = lock_or_recover(&proc_arc);
        let stdin_open = lock_or_recover(&guard.stdin).is_some();
        let alive = guard
            .child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        let res_ok = guard.codex_resident.as_ref().is_some_and(|r| {
            r.keep_alive
                && !r.thread_id.is_empty()
                && r.cwd == cwd
                && r.approval_mode == approval_mode
                && r.chiasma_mcp_only == chiasma_mcp_only
        });
        if !matches!(
            guard.status,
            SessionStatus::Running | SessionStatus::AwaitingApproval
        ) && stdin_open
            && alive
            && res_ok
        {
            Some(guard.pid)
        } else {
            None
        }
    }

    /// Runs a Codex turn on a resident `codex app-server --stdio` process, reusing an existing
    /// idle process when `resident_prompt` matches or falling back to a fresh spawn on failure.
    #[expect(
        clippy::too_many_arguments,
        reason = "resident_prompt による既存プロセス再利用とフォールバック起動を統一するため"
    )]
    pub fn run_codex_resident_turn_with_prompt(
        &self,
        session_id: &str,
        binary: &str,
        cwd: &str,
        full_prompt: &str,
        opts: &crate::adapters::SessionLaunchOptions,
        origin: SessionOrigin,
        resident_prompt: Option<(u32, &str)>,
        extra_env: &[(String, String)],
    ) -> Result<u32, String> {
        let approval_mode = opts
            .approval_mode
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("ask_permission");

        if let Some((expected_pid, delta_prompt)) = resident_prompt {
            let launch_guard = lock_or_recover(&self.inner.launch_lock);
            if self.session_busy(session_id) {
                return Err(SESSION_BUSY.into());
            }
            let existing = {
                let map = lock_or_recover(&self.inner.processes);
                map.get(session_id).cloned()
            };
            if let Some(proc_arc) = existing {
                let reuse_write = {
                    let mut guard = lock_or_recover(&proc_arc);
                    let stdin_open = lock_or_recover(&guard.stdin).is_some();
                    let alive = guard
                        .child
                        .as_mut()
                        .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                    let compatible = !matches!(
                        guard.status,
                        SessionStatus::Running | SessionStatus::AwaitingApproval
                    ) && guard.pid == expected_pid
                        && guard.origin == origin
                        && stdin_open
                        && alive
                        && guard.codex_resident.as_ref().is_some_and(|r| {
                            r.keep_alive
                                && !r.thread_id.is_empty()
                                && r.cwd == cwd
                                && r.approval_mode == approval_mode
                                && r.chiasma_mcp_only == opts.chiasma_mcp_only
                        });
                    if compatible {
                        let (rpc_id, tid) = {
                            let res = guard
                                .codex_resident
                                .as_mut()
                                .ok_or_else(|| "missing codex resident state".to_string())?;
                            let id = res.next_rpc_id;
                            res.next_rpc_id += 1;
                            (id, res.thread_id.clone())
                        };
                        let req = CodexAdapter::build_app_server_turn_request_with_options(
                            rpc_id,
                            &tid,
                            cwd,
                            delta_prompt,
                            opts,
                        );
                        guard.events.clear();
                        guard.base_event_seq = 0;
                        guard.seen_tool_call_ids.clear();
                        guard.pending_codex_rpc_ids.clear();
                        guard.status = SessionStatus::Running;
                        guard.turn_seq = self
                            .inner
                            .seq_counter
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        guard.push_event(StructuredSessionEvent::SystemInit {
                            session_id: tid,
                            model: opts.model_variant.unwrap_or("codex").to_string(),
                            cwd: cwd.to_string(),
                        });
                        guard.push_raw_line(format!(
                            "-> {}",
                            crate::truncate_utf8_bytes(&req, 400)
                        ));
                        Some((Arc::clone(&guard.stdin), req))
                    } else {
                        None
                    }
                };
                drop(launch_guard);
                if let Some((stdin_arc, req)) = reuse_write {
                    if write_stdin_line(&stdin_arc, &req).is_ok() {
                        return Ok(expected_pid);
                    }
                    Self::terminate_managed_process(&proc_arc);
                }
            } else {
                drop(launch_guard);
            }
        }

        let mut launch = CodexAdapter::build_resident_app_server_launch(cwd, full_prompt, opts);
        launch.command.program = binary.to_string();
        let resident_state = CodexResidentState {
            thread_id: String::new(),
            next_rpc_id: 4,
            cwd: cwd.to_string(),
            approval_mode: approval_mode.to_string(),
            chiasma_mcp_only: opts.chiasma_mcp_only,
            keep_alive: true,
        };
        let cmd = launch.command.clone();
        let init_req = launch.initialize_request.clone();
        self.spawn_session_process_internal(
            session_id,
            AgentKind::Codex,
            &cmd,
            std::slice::from_ref(&init_req),
            true,
            origin,
            extra_env,
            Some((launch, Some(resident_state))),
        )
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn spawn_session_process_with_origin_and_env(
        &self,
        session_id: &str,
        agent: AgentKind,
        launch_cmd: &AgentLaunchCommand,
        initial_stdin_lines: &[String],
        keep_stdin_open: bool,
        origin: SessionOrigin,
        extra_env: &[(String, String)],
    ) -> Result<u32, String> {
        self.spawn_session_process_internal(
            session_id,
            agent,
            launch_cmd,
            initial_stdin_lines,
            keep_stdin_open,
            origin,
            extra_env,
            None,
        )
    }

    #[expect(
        clippy::cognitive_complexity,
        clippy::too_many_arguments,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    fn spawn_session_process_internal(
        &self,
        session_id: &str,
        agent: AgentKind,
        launch_cmd: &AgentLaunchCommand,
        initial_stdin_lines: &[String],
        keep_stdin_open: bool,
        origin: SessionOrigin,
        extra_env: &[(String, String)],
        codex_app_server_launch: Option<(CodexAppServerLaunch, Option<CodexResidentState>)>,
    ) -> Result<u32, String> {
        let cwd_path = Path::new(&launch_cmd.cwd);
        if !cwd_path.exists() || !cwd_path.is_dir() {
            return Err(format!(
                "working directory '{}' does not exist",
                launch_cmd.cwd
            ));
        }

        let launch = lock_or_recover(&self.inner.launch_lock);
        if self.session_busy(session_id) {
            return Err(SESSION_BUSY.into());
        }
        // An idle resident process can be replaced after its turn finishes.
        let prev_proc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id).cloned()
        };
        if let Some(prev) = prev_proc {
            Self::terminate_managed_process(&prev);
        }

        let is_oneshot_codex = agent == AgentKind::Codex && !keep_stdin_open;
        let codex_children = if is_oneshot_codex {
            CodexSubagentRollouts::for_launch_env(extra_env).map(|r| Arc::new(Mutex::new(r)))
        } else {
            None
        };
        let (launch_model, launch_effort) = launch_metric_labels(&launch_cmd.args);
        let (codex_app_server_launch, codex_resident_state) = match codex_app_server_launch {
            Some((launch_cfg, resident_cfg)) => (Some(launch_cfg), resident_cfg),
            None => (None, None),
        };
        let mut child = Self::spawn_piped_child(launch_cmd, cwd_path, extra_env)?;

        let pid = child.id();
        let stdin_arc = Arc::new(Mutex::new(child.stdin.take()));
        let stdout_handle = child.stdout.take();
        let stderr_handle = child.stderr.take();
        let turn_seq = self
            .inner
            .seq_counter
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        let managed = Arc::new(Mutex::new(ManagedProcess {
            pid,
            agent: agent.clone(),
            origin,
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Running,
            events: VecDeque::new(),
            raw_lines: VecDeque::from([format!(
                "$ {} {} (pid={})",
                launch_cmd.program,
                launch_cmd.args.join(" "),
                pid
            )]),
            base_event_seq: 0,
            base_raw_line_seq: 0,
            seen_tool_call_ids: std::collections::HashSet::new(),
            stdin: Arc::clone(&stdin_arc),
            child: Some(child),
            group_terminated: false,
            finished_seq: 0,
            turn_seq,
            acp: None,
            codex_children,
            codex_resident: codex_resident_state,
            pending_codex_rpc_ids: HashMap::new(),
            change_notifier: Arc::new((Mutex::new(1), Condvar::new())),
            finish_wakeup: lock_or_recover(&self.inner.wakeup_notifier).clone(),
            turn_metrics: TurnTracker::start(false, launch_model, launch_effort),
            metrics_session: MetricLabel::hashed(session_id),
        }));

        {
            let mut map = lock_or_recover(&self.inner.processes);
            map.insert(session_id.to_string(), Arc::clone(&managed));
        }
        drop(launch);
        self.prune_finished_sessions();

        let stderr_done = Self::spawn_stderr_reader(Arc::clone(&managed), stderr_handle);
        // Spawn stdout NDJSON / JSON-RPC stream reader thread (lossy UTF-8 safe, lock-free child.wait)
        if let Some(stdout) = stdout_handle {
            let proc_ref = Arc::clone(&managed);
            let agent_clone = agent.clone();
            let launch_cwd = launch_cmd.cwd.clone();
            let seq_ref = Arc::clone(&self.inner.seq_counter);
            let stdin_for_handshake = Arc::clone(&stdin_arc);
            let mut codex_handshake = codex_app_server_launch.map(CodexAppServerHandshake::new);
            let has_codex_handshake = codex_handshake.is_some();
            thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut buf = Vec::with_capacity(4096);
                let mut deferred_failure = None;
                let mut spawned_exit_watcher = false;
                loop {
                    match read_bounded_line(&mut reader, &mut buf, MAX_STREAM_LINE_BYTES) {
                        Ok(0) => break,
                        Ok(total_read) => {
                            if total_read > MAX_STREAM_LINE_BYTES {
                                let mut guard = lock_or_recover(&proc_ref);
                                guard.push_raw_line(format!(
                                    "[truncated stdout line: {} bytes > {} byte limit]",
                                    total_read, MAX_STREAM_LINE_BYTES
                                ));
                                continue;
                            }
                            let line_cow = String::from_utf8_lossy(&buf);
                            let trimmed = line_cow.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            let parsed_events = Self::parse_events_for_agent(&agent_clone, trimmed);
                            let usage_update = Self::parse_usage_for_agent(&agent_clone, trimmed);
                            let codex_rpc_info = if agent_clone == AgentKind::Codex {
                                CodexAdapter::extract_approval_rpc_info(trimmed)
                            } else {
                                None
                            };
                            let handshake_writes = codex_handshake
                                .as_mut()
                                .map(|hs| hs.on_stdout_line(trimmed))
                                .unwrap_or_default();
                            let mut start_oneshot_watcher = false;
                            let mut close_app_server_stdin = false;
                            {
                                let mut guard = lock_or_recover(&proc_ref);
                                guard.turn_metrics.on_output();
                                if let Some(update) = usage_update {
                                    guard.turn_metrics.on_usage(update);
                                }
                                guard.push_raw_line(trimmed.to_string());
                                if let Some(tid) =
                                    codex_handshake.as_ref().and_then(|hs| hs.thread_id.as_deref())
                                {
                                    if let Some(ref mut res) = guard.codex_resident {
                                        if res.thread_id.is_empty() {
                                            res.thread_id = tid.to_string();
                                        }
                                    }
                                    if guard.external_session_id.is_none() {
                                        guard.external_session_id = Some(tid.to_string());
                                    }
                                }
                                if let Some(info) = codex_rpc_info {
                                    guard.pending_codex_rpc_ids.insert(info.request_id.clone(), info);
                                }
                                for req in &handshake_writes {
                                    guard.push_raw_line(format!("-> {}", req));
                                }

                                if parsed_events.is_empty() {
                                    // Do not leak unparsed internal JSON control frames as chat messages
                                    if !(trimmed.starts_with('{') && trimmed.ends_with('}')) {
                                        guard.push_event(StructuredSessionEvent::AgentMessage {
                                            text: trimmed.to_string(),
                                        });
                                    }
                                } else {
                                    for mut evt in parsed_events {
                                        match &mut evt {
                                            StructuredSessionEvent::SystemInit { session_id: ext_id, model, cwd, .. } => {
                                                if !ext_id.trim().is_empty() {
                                                    guard.external_session_id = Some(ext_id.trim().to_string());
                                                }
                                                if !model.trim().is_empty() {
                                                    guard.system_model = Some(model.trim().to_string());
                                                }
                                                if cwd.is_empty() || cwd == "." {
                                                    cwd.clone_from(&launch_cwd);
                                                }
                                            }
                                            StructuredSessionEvent::ApprovalRequest { .. } => {
                                                guard.status = SessionStatus::AwaitingApproval;
                                            }
                                            StructuredSessionEvent::TurnCompleted { .. } => {
                                                // The one-shot Codex process can still be flushing child rollouts.
                                                if is_oneshot_codex {
                                                    if !spawned_exit_watcher {
                                                        spawned_exit_watcher = true;
                                                        start_oneshot_watcher = true;
                                                    }
                                                } else {
                                                    guard.status = SessionStatus::Completed;
                                                    guard.finished_seq =
                                                        seq_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                                    if has_codex_handshake
                                                        && !guard
                                                            .codex_resident
                                                            .as_ref()
                                                            .is_some_and(|r| r.keep_alive)
                                                    {
                                                        close_app_server_stdin = true;
                                                    }
                                                }
                                            }
                                            StructuredSessionEvent::TurnFailed { .. } => {
                                                // A one-shot CLI may report the cause on stderr after this event.
                                                if !keep_stdin_open {
                                                    deferred_failure = Some(evt);
                                                    continue;
                                                }
                                                guard.status = SessionStatus::Failed;
                                                guard.finished_seq =
                                                    seq_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                                if has_codex_handshake {
                                                    close_app_server_stdin = true;
                                                }
                                            }
                                            _ => {}
                                        }
                                        guard.push_event(evt);
                                    }
                                }
                            }
                            if !handshake_writes.is_empty() {
                                write_stdin_lines(&stdin_for_handshake, &handshake_writes);
                            }
                            if close_app_server_stdin {
                                *lock_or_recover(&stdin_for_handshake) = None;
                            }
                            if start_oneshot_watcher {
                                let proc_watch = Arc::clone(&proc_ref);
                                let seq_watch = Arc::clone(&seq_ref);
                                thread::spawn(move || loop {
                                    thread::sleep(Duration::from_millis(50));
                                    let exited_status = {
                                        let mut guard = lock_or_recover(&proc_watch);
                                        if matches!(guard.status, SessionStatus::Completed | SessionStatus::Failed) {
                                            break;
                                        }
                                        let exited = guard
                                            .child
                                            .as_mut()
                                            .and_then(|c| c.try_wait().ok().flatten());
                                        if let Some(status) = exited {
                                            guard.child.take();
                                            guard.group_terminated = true;
                                            Some(status)
                                        } else if guard.child.is_none() {
                                            break;
                                        } else {
                                            None
                                        }
                                    };
                                    if let Some(status) = exited_status {
                                        let has_rollouts = lock_or_recover(&proc_watch).codex_children.is_some();
                                        if has_rollouts {
                                            thread::sleep(Duration::from_millis(150));
                                        }
                                        let (parent_opt, rollouts_opt, already_done) = {
                                            let guard = lock_or_recover(&proc_watch);
                                            (
                                                guard.external_session_id.clone(),
                                                guard.codex_children.clone(),
                                                matches!(guard.status, SessionStatus::Completed | SessionStatus::Failed),
                                            )
                                        };
                                        if already_done {
                                            break;
                                        }
                                        let rollout_events = if let (Some(parent), Some(rollouts_arc)) = (parent_opt, rollouts_opt) {
                                            lock_or_recover(&rollouts_arc).poll(&parent, true)
                                        } else {
                                            Vec::new()
                                        };
                                        let mut guard = lock_or_recover(&proc_watch);
                                        if matches!(guard.status, SessionStatus::Completed | SessionStatus::Failed) {
                                            break;
                                        }
                                        for ev in rollout_events {
                                            guard.push_event(ev);
                                        }
                                        guard.group_terminated = true;
                                        guard.finished_seq = seq_watch.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                        if status.success() {
                                            guard.status = SessionStatus::Completed;
                                            guard.notify_change();
                                        } else {
                                            guard.status = SessionStatus::Failed;
                                            if !guard.events.iter().any(|e| matches!(e, StructuredSessionEvent::TurnFailed { .. })) {
                                                guard.push_event(StructuredSessionEvent::TurnFailed {
                                                    error: format!(
                                                        "プロセスが終了コード {} で終了しました",
                                                        status.code().unwrap_or(-1)
                                                    ),
                                                });
                                            } else {
                                                guard.notify_change();
                                            }
                                        }
                                        break;
                                    }
                                });
                            }
                        }
                        Err(_) => break,
                    }
                }

                // Terminate any remaining background members of `-pgid` and mark `group_terminated`
                // BEFORE reaping `child.wait()` to prevent OS PID-reuse races.
                let (pid, child_opt, should_terminate_group) = {
                    let mut guard = lock_or_recover(&proc_ref);
                    let child_opt = guard.child.take();
                    let should_terminate_group = !guard.group_terminated && child_opt.is_some();
                    if child_opt.is_some() {
                        guard.group_terminated = true;
                    }
                    (guard.pid, child_opt, should_terminate_group)
                };
                if let Some(mut child_proc) = child_opt {
                    if should_terminate_group {
                        crate::terminate_pid_tree(pid);
                    }
                    if let Ok(status) = child_proc.wait() {
                        let failed_turn = deferred_failure.is_some() || !status.success();
                        if failed_turn {
                            if let Some(done) = stderr_done {
                                // Drain the cause before publishing the exit code, even if a descendant holds stderr open.
                                let _ = done.recv_timeout(Duration::from_millis(250));
                            }
                        }
                        let rollout_events = if is_oneshot_codex {
                            let (parent_opt, rollouts_opt) = {
                                let guard = lock_or_recover(&proc_ref);
                                (guard.external_session_id.clone(), guard.codex_children.clone())
                            };
                            if let (Some(parent), Some(rollouts_arc)) = (parent_opt, rollouts_opt) {
                                thread::sleep(Duration::from_millis(150));
                                lock_or_recover(&rollouts_arc).poll(&parent, true)
                            } else {
                                Vec::new()
                            }
                        } else {
                            Vec::new()
                        };
                        let mut guard = lock_or_recover(&proc_ref);
                        for ev in rollout_events {
                            guard.push_event(ev);
                        }
                        guard.group_terminated = true;
                        if let Some(event) = deferred_failure.take() {
                            guard.push_event(event);
                        }
                        guard.finished_seq =
                            seq_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if failed_turn {
                            if guard.status != SessionStatus::Failed {
                                guard.status = SessionStatus::Failed;
                                let already_failed = guard
                                    .events
                                    .iter()
                                    .any(|e| matches!(e, StructuredSessionEvent::TurnFailed { .. }));
                                if !already_failed {
                                    guard.push_event(StructuredSessionEvent::TurnFailed {
                                        error: format!(
                                            "プロセスが終了コード {} で終了しました",
                                            status.code().unwrap_or(-1)
                                        ),
                                    });
                                }
                            }
                        } else if matches!(
                            guard.status,
                            SessionStatus::Running | SessionStatus::AwaitingApproval
                        ) {
                            guard.status = SessionStatus::Completed;
                        }
                        guard.notify_change();
                    }
                } else if let Some(event) = deferred_failure.take() {
                    let rollout_events = if is_oneshot_codex {
                        let (parent_opt, rollouts_opt) = {
                            let guard = lock_or_recover(&proc_ref);
                            (guard.external_session_id.clone(), guard.codex_children.clone())
                        };
                        if let (Some(parent), Some(rollouts_arc)) = (parent_opt, rollouts_opt) {
                            thread::sleep(Duration::from_millis(150));
                            lock_or_recover(&rollouts_arc).poll(&parent, true)
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    };
                    let mut guard = lock_or_recover(&proc_ref);
                    for ev in rollout_events {
                        guard.push_event(ev);
                    }
                    guard.push_event(event);
                    guard.status = SessionStatus::Failed;
                    guard.finished_seq =
                        seq_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    guard.finish_turn_metrics();
                }
            });
        }

        if !initial_stdin_lines.is_empty() {
            write_stdin_lines(&stdin_arc, initial_stdin_lines);
        }
        if !keep_stdin_open {
            *lock_or_recover(&stdin_arc) = None;
        }

        Ok(pid)
    }

    /// Writes a raw line (e.g., JSON-RPC 2.0 `turn/start` or interactive input) to a running session's `stdin`.
    pub fn send_stdin_line(&self, session_id: &str, line: &str) -> Result<(), String> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id)
                .cloned()
                .ok_or_else(|| format!("session '{}' is not running", session_id))?
        };
        let stdin_arc = {
            let mut guard = lock_or_recover(&proc_arc);
            guard.push_raw_line(format!("-> {}", line));
            Arc::clone(&guard.stdin)
        };
        write_stdin_line(&stdin_arc, line)
    }

    /// Sends a JSON-RPC 2.0 approval response to a live `codex app-server` session and updates the event state.
    pub fn respond_codex_approval(
        &self,
        session_id: &str,
        request_id: &str,
        approved: bool,
    ) -> Result<(), String> {
        self.respond_codex_approval_with_policy(session_id, request_id, approved, false)
    }

    /// Sends a JSON-RPC 2.0 approval response (with optional session-wide allow) to a live `codex app-server` session.
    pub fn respond_codex_approval_with_policy(
        &self,
        session_id: &str,
        request_id: &str,
        approved: bool,
        allow_always: bool,
    ) -> Result<(), String> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id)
                .cloned()
                .ok_or_else(|| format!("session '{}' is not running", session_id))?
        };

        let (rpc_line, stdin_arc) = {
            let guard = lock_or_recover(&proc_arc);
            let has_pending = guard.events.iter().any(|ev| {
                matches!(
                    ev,
                    StructuredSessionEvent::ApprovalRequest {
                        request_id: rid,
                        resolved: false,
                        ..
                    } if rid == request_id
                )
            });
            if !has_pending {
                return Err(format!("no pending Codex approval '{}'", request_id));
            }
            let rpc_line = match guard.pending_codex_rpc_ids.get(request_id) {
                Some(info) => CodexAdapter::build_jsonrpc_approval_response_with_policy(
                    &info.method,
                    &info.rpc_id_raw,
                    info.permissions_json.as_deref(),
                    approved,
                    allow_always,
                ),
                None => CodexAdapter::build_approval_response(request_id, approved),
            };
            (rpc_line, Arc::clone(&guard.stdin))
        };

        write_stdin_line(&stdin_arc, &rpc_line)?;

        let mut guard = lock_or_recover(&proc_arc);
        guard.pending_codex_rpc_ids.remove(request_id);
        guard.push_raw_line(format!("-> {}", rpc_line));
        let mut any_unresolved = false;
        for ev in &mut guard.events {
            if let StructuredSessionEvent::ApprovalRequest {
                request_id: ref rid,
                ref mut resolved,
                ..
            } = ev
            {
                if rid == request_id {
                    *resolved = true;
                } else if !*resolved {
                    any_unresolved = true;
                }
            }
        }
        if !any_unresolved && guard.status == SessionStatus::AwaitingApproval {
            guard.status = SessionStatus::Running;
        }
        Ok(())
    }

    /// Returns a snapshot of the session's live streamed events, raw terminal lines, and process status.
    pub fn snapshot(&self, session_id: &str) -> Option<SessionStreamSnapshot> {
        self.snapshot_with_seq(session_id).map(|s| s.snapshot)
    }

    /// Returns a snapshot bundled with monotonic `base_event_seq` and `base_raw_line_seq`.
    pub fn snapshot_with_seq(&self, session_id: &str) -> Option<SessionStreamSnapshotWithSeq> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id).cloned()?
        };
        let (parent_opt, finished, rollouts_opt) = {
            let guard = lock_or_recover(&proc_arc);
            let finished = matches!(guard.status, SessionStatus::Completed | SessionStatus::Failed);
            (
                guard.external_session_id.clone(),
                finished,
                guard.codex_children.clone(),
            )
        };
        let rollout_events = if let (Some(parent), Some(rollouts_arc)) = (parent_opt, rollouts_opt) {
            lock_or_recover(&rollouts_arc).poll(&parent, finished)
        } else {
            Vec::new()
        };
        let mut guard = lock_or_recover(&proc_arc);
        for event in rollout_events {
            guard.push_event(event);
        }
        Some(SessionStreamSnapshotWithSeq {
            snapshot: SessionStreamSnapshot {
                session_id: session_id.to_string(),
                agent: guard.agent.clone(),
                origin: guard.origin,
                pid: Some(guard.pid),
                external_session_id: guard.external_session_id.clone(),
                system_model: guard.system_model.clone(),
                status: guard.status.clone(),
                events: guard.events.iter().cloned().collect(),
                raw_lines: guard.raw_lines.iter().cloned().collect(),
                turn_seq: guard.turn_seq,
            },
            base_event_seq: guard.base_event_seq,
            base_raw_line_seq: guard.base_raw_line_seq,
        })
    }

    /// Returns only the delta of events with `seq >= since_event_seq` along with current status,
    /// pid, external session id, the next event sequence number, and raw line count.
    pub fn snapshot_delta_since(
        &self,
        session_id: &str,
        since_event_seq: u64,
    ) -> Option<(
        SessionStatus,
        Option<u32>,
        Option<String>,
        u64,
        Vec<StructuredSessionEvent>,
        usize,
    )> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id).cloned()?
        };
        let (parent_opt, finished, rollouts_opt) = {
            let guard = lock_or_recover(&proc_arc);
            let finished = matches!(guard.status, SessionStatus::Completed | SessionStatus::Failed);
            (
                guard.external_session_id.clone(),
                finished,
                guard.codex_children.clone(),
            )
        };
        let rollout_events = if let (Some(parent), Some(rollouts_arc)) = (parent_opt, rollouts_opt) {
            lock_or_recover(&rollouts_arc).poll(&parent, finished)
        } else {
            Vec::new()
        };
        let mut guard = lock_or_recover(&proc_arc);
        for event in rollout_events {
            guard.push_event(event);
        }
        let next_event_seq = guard.base_event_seq.saturating_add(guard.events.len() as u64);
        let skip = if since_event_seq <= guard.base_event_seq {
            0
        } else {
            (since_event_seq - guard.base_event_seq) as usize
        };
        let delta_events: Vec<StructuredSessionEvent> =
            guard.events.iter().skip(skip).cloned().collect();
        Some((
            guard.status.clone(),
            Some(guard.pid),
            guard.external_session_id.clone(),
            next_event_seq,
            delta_events,
            guard.raw_lines.len(),
        ))
    }

    /// Blocks until the session's change generation advances beyond `seen_gen` or `timeout` elapses,
    /// returning the latest observed generation counter.
    pub fn wait_for_session_change(
        &self,
        session_id: &str,
        seen_gen: u64,
        timeout: Duration,
    ) -> u64 {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            match map.get(session_id).cloned() {
                Some(p) => p,
                None => return seen_gen,
            }
        };
        let notifier = {
            let guard = lock_or_recover(&proc_arc);
            Arc::clone(&guard.change_notifier)
        };
        let (ref lock, ref cvar) = *notifier;
        let mut gen = lock_or_recover(lock);
        let start = Instant::now();
        while *gen == seen_gen {
            let elapsed = start.elapsed();
            if elapsed >= timeout {
                break;
            }
            let remaining = timeout.saturating_sub(elapsed);
            let (next_gen, wait_res) = cvar
                .wait_timeout(gen, remaining)
                .unwrap_or_else(|e| e.into_inner());
            gen = next_gen;
            if wait_res.timed_out() {
                break;
            }
        }
        *gen
    }

    /// Terminates a running agent child process tree cleanly.
    pub fn kill_session(&self, session_id: &str) -> Result<(), String> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id)
                .cloned()
                .ok_or_else(|| format!("session '{}' not found", session_id))?
        };
        Self::terminate_managed_process(&proc_arc);
        Ok(())
    }

    /// Lists all known session IDs currently tracked by this runner.
    pub fn list_session_ids(&self) -> Vec<String> {
        lock_or_recover(&self.inner.processes)
            .keys()
            .cloned()
            .collect()
    }

    /// Returns the number of currently active (Running or AwaitingApproval) agent sessions.
    pub fn running_session_count(&self) -> usize {
        let proc_arcs: Vec<Arc<Mutex<ManagedProcess>>> = {
            let map = lock_or_recover(&self.inner.processes);
            map.values().cloned().collect()
        };
        proc_arcs
            .into_iter()
            .filter(|proc_arc| {
                let guard = lock_or_recover(proc_arc);
                matches!(
                    guard.status,
                    SessionStatus::Running | SessionStatus::AwaitingApproval
                )
            })
            .count()
    }

    fn send_acp_rpc_sync<F>(
        proc_arc: &Arc<Mutex<ManagedProcess>>,
        timeout: Duration,
        build_req: F,
    ) -> Result<JsonValue, String>
    where
        F: FnOnce(u64) -> String,
    {
        let (req_id, req_line, rx, stdin_arc) = {
            let mut guard = lock_or_recover(proc_arc);
            let acp = guard
                .acp
                .as_mut()
                .ok_or_else(|| "session is not an ACP runtime".to_string())?;
            let id = acp.next_rpc_id;
            acp.next_rpc_id += 1;
            let (tx, rx) = mpsc::channel();
            acp.pending_sync_rpc.insert(id, tx);
            let req_line = build_req(id);
            let log_preview = crate::truncate_utf8_bytes(&req_line, 400).to_string();
            guard.push_raw_line(format!("-> {}", log_preview));
            (id, req_line, rx, Arc::clone(&guard.stdin))
        };

        if let Err(e) = write_stdin_line(&stdin_arc, &req_line) {
            let mut guard = lock_or_recover(proc_arc);
            if let Some(ref mut acp_mut) = guard.acp {
                acp_mut.pending_sync_rpc.remove(&req_id);
            }
            return Err(format!("ACP {}", e));
        }

        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(err) => {
                let mut guard = lock_or_recover(proc_arc);
                if let Some(ref mut acp) = guard.acp {
                    acp.pending_sync_rpc.remove(&req_id);
                }
                Err(format!("ACP RPC id={} timed out or closed: {}", req_id, err))
            }
        }
    }

    fn apply_acp_config_options(
        proc_arc: &Arc<Mutex<ManagedProcess>>,
        acp_session_id: &str,
        model_id: Option<&str>,
        thought_level: Option<&str>,
        mode_val: &str,
        force_all: bool,
    ) {
        let (need_model, need_thought, need_mode) = {
            let guard = lock_or_recover(proc_arc);
            let Some(ref acp) = guard.acp else {
                return;
            };
            let m = model_id
                .filter(|v| !v.is_empty() && (force_all || acp.last_model_id.as_deref() != Some(*v)))
                .map(|v| v.to_string());
            let t = thought_level
                .filter(|v| {
                    !v.is_empty() && (force_all || acp.last_thought_level.as_deref() != Some(*v))
                })
                .map(|v| v.to_string());
            let md = if force_all || acp.last_mode.as_deref() != Some(mode_val) {
                Some(mode_val.to_string())
            } else {
                None
            };
            (m, t, md)
        };

        for (config_id, opt_val) in [
            ("model", need_model),
            ("thought_level", need_thought),
            ("mode", need_mode),
        ] {
            let Some(val) = opt_val else {
                continue;
            };
            let rpc_res = Self::send_acp_rpc_sync(proc_arc, Duration::from_secs(10), |id| {
                acp::build_set_config_option_request(id, acp_session_id, config_id, &val)
            });
            let mut guard = lock_or_recover(proc_arc);
            match rpc_res {
                Ok(_) => {
                    if let Some(ref mut acp) = guard.acp {
                        match config_id {
                            "model" => acp.last_model_id = Some(val),
                            "thought_level" => acp.last_thought_level = Some(val),
                            "mode" => acp.last_mode = Some(val),
                            _ => {}
                        }
                    }
                }
                Err(e) => {
                    guard.push_raw_line(format!(
                        "[acp] set_config_option {}={} skipped: {}",
                        config_id, val, e
                    ));
                }
            }
        }
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    fn spawn_acp_stdout_reader(
        proc_ref: Arc<Mutex<ManagedProcess>>,
        stdout_handle: std::process::ChildStdout,
        seq_ref: Arc<std::sync::atomic::AtomicU64>,
    ) {
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout_handle);
            let mut buf = Vec::with_capacity(4096);
            loop {
                match read_bounded_line(&mut reader, &mut buf, MAX_STREAM_LINE_BYTES) {
                    Ok(0) => break,
                    Ok(total_read) => {
                        if total_read > MAX_STREAM_LINE_BYTES {
                            let mut guard = lock_or_recover(&proc_ref);
                            guard.push_raw_line(format!(
                                "[truncated ACP stdout line: {} bytes > {} byte limit]",
                                total_read, MAX_STREAM_LINE_BYTES
                            ));
                            continue;
                        }
                        let line_cow = String::from_utf8_lossy(&buf);
                        let trimmed = line_cow.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let msg = acp::parse_acp_incoming_line(trimmed);
                        let mut outgoing_reply: Option<(Arc<Mutex<Option<ChildStdin>>>, String)> = None;
                        let sync_reply = {
                            let mut guard = lock_or_recover(&proc_ref);
                            if matches!(msg, AcpIncomingMessage::SessionUpdate { .. }) {
                                guard.turn_metrics.on_output();
                            }
                            guard.push_raw_line(trimmed.to_string());
                            let mut pending_send = None;
                            match msg {
                                AcpIncomingMessage::RpcResponse { id, result, error } => {
                                    let sync_tx = guard
                                        .acp
                                        .as_mut()
                                        .and_then(|a| a.pending_sync_rpc.remove(&id));
                                    if let Some(tx) = sync_tx {
                                        let res = match error {
                                            Some(e) => Err(e),
                                            None => Ok(result.unwrap_or(JsonValue::Null)),
                                        };
                                        pending_send = Some((tx, res));
                                    } else {
                                        let is_active_prompt = guard
                                            .acp
                                            .as_ref()
                                            .is_some_and(|a| a.active_prompt_req_id == Some(id));
                                        if is_active_prompt {
                                            let duration_ms = guard
                                                .acp
                                                .as_mut()
                                                .and_then(|a| {
                                                    a.active_prompt_req_id = None;
                                                    a.pending_permissions.clear();
                                                    a.active_prompt_started_at
                                                        .take()
                                                        .map(|t| t.elapsed().as_millis() as u64)
                                                })
                                                .unwrap_or(0);
                                            let was_cancelled = guard
                                                .acp
                                                .as_mut()
                                                .map(|a| std::mem::take(&mut a.cancel_requested))
                                                .unwrap_or(false);
                                            if let Some(err_msg) = error {
                                                guard.status = SessionStatus::Failed;
                                                guard.finished_seq = seq_ref.fetch_add(
                                                    1,
                                                    std::sync::atomic::Ordering::Relaxed,
                                                );
                                                guard.push_event(
                                                    StructuredSessionEvent::TurnFailed {
                                                        error: err_msg,
                                                    },
                                                );
                                            } else if was_cancelled {
                                                guard.status = SessionStatus::Failed;
                                                guard.finished_seq = seq_ref.fetch_add(
                                                    1,
                                                    std::sync::atomic::Ordering::Relaxed,
                                                );
                                                guard.push_event(
                                                    StructuredSessionEvent::TurnFailed {
                                                        error: "cancelled".to_string(),
                                                    },
                                                );
                                            } else {
                                                guard.status = SessionStatus::Completed;
                                                guard.finished_seq = seq_ref.fetch_add(
                                                    1,
                                                    std::sync::atomic::Ordering::Relaxed,
                                                );
                                                guard.push_event(
                                                    StructuredSessionEvent::TurnCompleted {
                                                        duration_ms,
                                                        cost_usd_micros: None,
                                                    },
                                                );
                                            }
                                        }
                                    }
                                }
                                AcpIncomingMessage::SessionUpdate { events, .. } => {
                                    for ev in events {
                                        guard.push_event(ev);
                                    }
                                }
                                AcpIncomingMessage::PermissionRequest { pending, event } => {
                                    let auto_allow = guard
                                        .acp
                                        .as_ref()
                                        .is_some_and(|a| a.auto_allow_permissions);
                                    if auto_allow {
                                        let reply =
                                            acp::build_permission_response(&pending, true, false);
                                        guard.push_raw_line(format!("-> {}", reply));
                                        outgoing_reply = Some((Arc::clone(&guard.stdin), reply));
                                    } else {
                                        if let Some(ref mut acp) = guard.acp {
                                            acp.pending_permissions
                                                .insert(pending.request_id.clone(), pending);
                                        }
                                        guard.status = SessionStatus::AwaitingApproval;
                                        guard.push_event(event);
                                    }
                                }
                                AcpIncomingMessage::UnsupportedServerRequest {
                                    rpc_id_raw,
                                    method,
                                } => {
                                    let reply = acp::build_method_not_found_response(
                                        &rpc_id_raw,
                                        &method,
                                    );
                                    guard.push_raw_line(format!("-> {}", reply));
                                    outgoing_reply = Some((Arc::clone(&guard.stdin), reply));
                                }
                                AcpIncomingMessage::Ignored => {}
                            }
                            pending_send
                        };
                        if let Some((stdin_arc, reply)) = outgoing_reply {
                            let _ = write_stdin_line(&stdin_arc, &reply);
                        }
                        if let Some((tx, res)) = sync_reply {
                            let _ = tx.send(res);
                        }
                    }
                    Err(_) => break,
                }
            }

            let (pid, stdin_arc, child_opt, should_terminate_group, waiters, was_turn_active) = {
                let mut guard = lock_or_recover(&proc_ref);
                let mut waiters = Vec::new();
                let mut was_turn_active =
                    matches!(guard.status, SessionStatus::Running | SessionStatus::AwaitingApproval);
                if let Some(ref mut acp) = guard.acp {
                    if acp.active_prompt_req_id.is_some() {
                        was_turn_active = true;
                    }
                    acp.active_prompt_req_id = None;
                    acp.pending_permissions.clear();
                    for (_, tx) in acp.pending_sync_rpc.drain() {
                        waiters.push(tx);
                    }
                }
                let child_opt = guard.child.take();
                let should_terminate_group = !guard.group_terminated && child_opt.is_some();
                if child_opt.is_some() {
                    guard.group_terminated = true;
                }
                (
                    guard.pid,
                    Arc::clone(&guard.stdin),
                    child_opt,
                    should_terminate_group,
                    waiters,
                    was_turn_active,
                )
            };
            *lock_or_recover(&stdin_arc) = None;
            for tx in waiters {
                let _ = tx.send(Err("ACP process closed stdout before responding".to_string()));
            }
            if let Some(mut child_proc) = child_opt {
                if should_terminate_group {
                    crate::terminate_pid_tree(pid);
                }
                if let Ok(exit_status) = child_proc.wait() {
                    let mut guard = lock_or_recover(&proc_ref);
                    guard.group_terminated = true;
                    if was_turn_active && !matches!(guard.status, SessionStatus::Completed | SessionStatus::Failed) {
                        guard.finished_seq =
                            seq_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        guard.status = SessionStatus::Failed;
                        let already_failed = guard
                            .events
                            .iter()
                            .any(|e| matches!(e, StructuredSessionEvent::TurnFailed { .. }));
                        if !already_failed {
                            let reason = if exit_status.success() {
                                "ACP サーバーが応答完了前に終了しました".to_string()
                            } else {
                                format!(
                                    "ACP プロセスが終了コード {} で終了しました",
                                    exit_status.code().unwrap_or(-1)
                                )
                            };
                            guard.push_event(StructuredSessionEvent::TurnFailed { error: reason });
                        } else {
                            guard.notify_change();
                        }
                    } else {
                        guard.notify_change();
                    }
                }
            }
        });
    }

    /// Runs an ACP prompt turn (`agy acp`), keeping the child process resident across turns.
    /// Returns `(pid, external_acp_session_id, reused_resident)`.
    pub fn run_acp_turn(
        &self,
        session_id: &str,
        launch_cmd: &AgentLaunchCommand,
        config: &AcpPromptConfig,
    ) -> Result<(u32, String, bool), String> {
        self.run_acp_turn_with_origin(session_id, launch_cmd, config, SessionOrigin::Direct)
    }

    pub fn run_acp_turn_with_origin(
        &self,
        session_id: &str,
        launch_cmd: &AgentLaunchCommand,
        config: &AcpPromptConfig,
        origin: SessionOrigin,
    ) -> Result<(u32, String, bool), String> {
        self.run_acp_turn_with_resident_prompt(session_id, launch_cmd, config, origin, None)
    }

    /// Use the shorter prompt only if the process that received the prior context is reused.
    pub fn run_acp_turn_with_resident_prompt(
        &self,
        session_id: &str,
        launch_cmd: &AgentLaunchCommand,
        config: &AcpPromptConfig,
        origin: SessionOrigin,
        resident_prompt: Option<(u32, &str)>,
    ) -> Result<(u32, String, bool), String> {
        crate::env_config::ensure_agent_binary_allowed(&launch_cmd.program)?;
        let cwd_path = Path::new(&config.cwd);
        if !cwd_path.exists() || !cwd_path.is_dir() {
            return Err(format!(
                "working directory '{}' does not exist",
                config.cwd
            ));
        }
        let target_mode = acp::map_approval_mode_to_acp(config.approval_mode.as_deref());
        let model_label = config
            .model_id
            .clone()
            .unwrap_or_else(|| "antigravity-acp".to_string());

        let launch = lock_or_recover(&self.inner.launch_lock);
        if self.session_busy(session_id) {
            return Err(SESSION_BUSY.into());
        }
        // 1. Reuse existing idle resident ACP process for this session_id when compatible
        let reuse_candidate: Option<(Arc<Mutex<ManagedProcess>>, u32, String)> = {
            let existing = {
                let map = lock_or_recover(&self.inner.processes);
                map.get(session_id).cloned()
            };
            if let Some(proc_arc) = existing {
                let mut guard = lock_or_recover(&proc_arc);
                let stdin_open = lock_or_recover(&guard.stdin).is_some();
                let alive = guard
                    .child
                    .as_mut()
                    .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                let normalized_resume = config
                    .resume_session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let compatible = !matches!(
                    guard.status,
                    SessionStatus::Running | SessionStatus::AwaitingApproval
                ) && guard.origin == origin
                    && stdin_open
                    && alive
                    && guard.acp.as_ref().is_some_and(|a| {
                        a.cwd == config.cwd
                            && a.harness_mode == config.harness_mode
                            && a.active_prompt_req_id.is_none()
                            && !a.acp_session_id.is_empty()
                            && match normalized_resume {
                                Some(r) => r == a.acp_session_id,
                                None => config.resume_session_id.is_none(),
                            }
                    });
                if compatible {
                    let ext_id = guard
                        .acp
                        .as_ref()
                        .map(|a| a.acp_session_id.clone())
                        .unwrap_or_default();
                    let pid = guard.pid;
                    // Clear previous turn events so SSE (which starts at cursor=0) streams only the new turn
                    guard.events.clear();
                    guard.base_event_seq = 0;
                    guard.seen_tool_call_ids.clear();
                    if let Some(ref mut acp) = guard.acp {
                        acp.pending_permissions.clear();
                        acp.cancel_requested = false;
                        acp.auto_allow_permissions =
                            acp::auto_allows_permissions(target_mode, config.unattended);
                    }
                    guard.status = SessionStatus::Running;
                    guard.turn_metrics = TurnTracker::start(
                        true,
                        config.model_id.as_deref().map(MetricLabel::new),
                        config.thought_level.as_deref().map(MetricLabel::new),
                    );
                    guard.turn_seq = self
                        .inner
                        .seq_counter
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    guard.push_event(StructuredSessionEvent::SystemInit {
                        session_id: ext_id.clone(),
                        model: model_label.clone(),
                        cwd: config.cwd.clone(),
                    });
                    Some((Arc::clone(&proc_arc), pid, ext_id))
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some((proc_arc, pid, acp_session_id)) = reuse_candidate {
            drop(launch);
            Self::apply_acp_config_options(
                &proc_arc,
                &acp_session_id,
                config.model_id.as_deref(),
                config.thought_level.as_deref(),
                target_mode,
                false,
            );
            let req_id = {
                let mut guard = lock_or_recover(&proc_arc);
                let acp = guard
                    .acp
                    .as_mut()
                    .ok_or_else(|| "missing ACP state during reuse".to_string())?;
                let id = acp.next_rpc_id;
                acp.next_rpc_id += 1;
                acp.active_prompt_req_id = Some(id);
                acp.active_prompt_started_at = Some(Instant::now());
                id
            };
            // Build prompt (image fs::read + base64) outside ManagedProcess lock
            let prompt_line = acp::build_session_prompt_request(
                req_id,
                &acp_session_id,
                resident_prompt
                    .filter(|(previous_pid, _)| *previous_pid == pid)
                    .map_or(config.prompt.as_str(), |(_, prompt)| prompt),
                &config.image_paths,
            );
            let stdin_arc = {
                let mut guard = lock_or_recover(&proc_arc);
                let log_preview = crate::truncate_utf8_bytes(&prompt_line, 400).to_string();
                guard.push_raw_line(format!("-> {}", log_preview));
                Arc::clone(&guard.stdin)
            };
            if let Err(err) = write_stdin_line(&stdin_arc, &prompt_line).map_err(|e| format!("ACP prompt {}", e)) {
                let mut guard = lock_or_recover(&proc_arc);
                if let Some(ref mut acp) = guard.acp {
                    acp.active_prompt_req_id = None;
                }
                guard.status = SessionStatus::Failed;
                guard.push_event(StructuredSessionEvent::TurnFailed { error: err.clone() });
                return Err(err);
            }
            return Ok((pid, acp_session_id, true));
        }

        // 2. Cold start: terminate any prior incompatible process and spawn resident ACP server
        let prev_proc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id).cloned()
        };
        if let Some(prev) = prev_proc {
            Self::terminate_managed_process(&prev);
        }

        let acp_env = config
            .mcp_servers
            .first()
            .map(|m| m.env.as_slice())
            .unwrap_or(&[]);
        let mut child = Self::spawn_piped_child(launch_cmd, cwd_path, acp_env)?;
        let pid = child.id();
        let stdin_arc = Arc::new(Mutex::new(child.stdin.take()));
        let stdout_handle = child
            .stdout
            .take()
            .ok_or_else(|| "failed to capture ACP stdout".to_string())?;
        let stderr_handle = child.stderr.take();

        let managed = Arc::new(Mutex::new(ManagedProcess {
            pid,
            agent: AgentKind::Antigravity,
            origin,
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Running,
            events: VecDeque::new(),
            raw_lines: VecDeque::from([format!(
                "$ {} {} (pid={})",
                launch_cmd.program,
                launch_cmd.args.join(" "),
                pid
            )]),
            base_event_seq: 0,
            base_raw_line_seq: 0,
            seen_tool_call_ids: std::collections::HashSet::new(),
            stdin: stdin_arc,
            child: Some(child),
            group_terminated: false,
            finished_seq: 0,
            turn_seq: self
                .inner
                .seq_counter
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            codex_children: None,
            codex_resident: None,
            pending_codex_rpc_ids: HashMap::new(),
            change_notifier: Arc::new((Mutex::new(1), Condvar::new())),
            finish_wakeup: lock_or_recover(&self.inner.wakeup_notifier).clone(),
            turn_metrics: TurnTracker::start(
                false,
                config.model_id.as_deref().map(MetricLabel::new),
                config.thought_level.as_deref().map(MetricLabel::new),
            ),
            metrics_session: MetricLabel::hashed(session_id),
            acp: Some(AcpRuntimeState {
                cwd: config.cwd.clone(),
                harness_mode: config.harness_mode,
                acp_session_id: String::new(),
                next_rpc_id: 1,
                active_prompt_req_id: None,
                active_prompt_started_at: None,
                cancel_requested: false,
                last_model_id: None,
                last_thought_level: None,
                last_mode: None,
                auto_allow_permissions: acp::auto_allows_permissions(target_mode, config.unattended),
                pending_permissions: HashMap::new(),
                pending_sync_rpc: HashMap::new(),
            }),
        }));

        {
            let mut map = lock_or_recover(&self.inner.processes);
            map.insert(session_id.to_string(), Arc::clone(&managed));
        }
        drop(launch);
        self.prune_finished_sessions();

        Self::spawn_acp_stdout_reader(
            Arc::clone(&managed),
            stdout_handle,
            Arc::clone(&self.inner.seq_counter),
        );
        let _ = Self::spawn_stderr_reader(Arc::clone(&managed), stderr_handle);

        let handshake_res: Result<String, String> = (|| {
            // 2a. initialize
            let _init = Self::send_acp_rpc_sync(&managed, Duration::from_secs(15), |id| {
                acp::build_initialize_request(id)
            })?;

            // 2b. session/resume (with fallback to session/new) or session/new
            let mut prompt = config.prompt.as_str();
            let mut resumed_ext_id: Option<&str> = None;
            let sess_result = if let Some(ext_id) = config
                .resume_session_id
                .as_deref()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                match Self::send_acp_rpc_sync(&managed, Duration::from_secs(15), |id| {
                    acp::build_session_resume_request(id, ext_id, &config.cwd, &config.mcp_servers)
                }) {
                    Ok(val) => {
                        resumed_ext_id = Some(ext_id);
                        val
                    }
                    Err(resume_err) => {
                        prompt = config.resume_recovery_prompt.as_deref().unwrap_or(prompt);
                        {
                            let mut guard = lock_or_recover(&managed);
                            guard.push_raw_line(format!(
                                "[acp] session/resume failed ({}), falling back to session/new",
                                resume_err
                            ));
                        }
                        Self::send_acp_rpc_sync(&managed, Duration::from_secs(15), |id| {
                            acp::build_session_new_request(
                                id,
                                &config.cwd,
                                &config.mcp_servers,
                                config.system_prompt_append.as_deref(),
                            )
                        })?
                    }
                }
            } else {
                Self::send_acp_rpc_sync(&managed, Duration::from_secs(15), |id| {
                    acp::build_session_new_request(
                        id,
                        &config.cwd,
                        &config.mcp_servers,
                        config.system_prompt_append.as_deref(),
                    )
                })?
            };

            let acp_session_id = sess_result
                .get("sessionId")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| resumed_ext_id.map(|s| s.to_string()))
                .ok_or_else(|| "ACP session/new returned missing sessionId".to_string())?;

            {
                let mut guard = lock_or_recover(&managed);
                guard.external_session_id = Some(acp_session_id.clone());
                if let Some(ref mut acp) = guard.acp {
                    acp.acp_session_id = acp_session_id.clone();
                }
                guard.push_event(StructuredSessionEvent::SystemInit {
                    session_id: acp_session_id.clone(),
                    model: model_label,
                    cwd: config.cwd.clone(),
                });
            }

            // 2c. Apply initial model, thought_level, mode options
            Self::apply_acp_config_options(
                &managed,
                &acp_session_id,
                config.model_id.as_deref(),
                config.thought_level.as_deref(),
                target_mode,
                true,
            );

            // 2d. Start first prompt turn (async streaming until RpcResponse resolves active_prompt_req_id)
            let req_id = {
                let mut guard = lock_or_recover(&managed);
                let acp = guard
                    .acp
                    .as_mut()
                    .ok_or_else(|| "missing ACP state".to_string())?;
                if acp.cancel_requested {
                    return Err("ACP session cancelled".to_string());
                }
                let id = acp.next_rpc_id;
                acp.next_rpc_id += 1;
                acp.active_prompt_req_id = Some(id);
                acp.active_prompt_started_at = Some(Instant::now());
                id
            };
            // Build prompt (image fs::read + base64) outside ManagedProcess lock
            let prompt_line = acp::build_session_prompt_request(
                req_id,
                &acp_session_id,
                prompt,
                &config.image_paths,
            );
            let stdin_arc = {
                let mut guard = lock_or_recover(&managed);
                let log_preview = crate::truncate_utf8_bytes(&prompt_line, 400).to_string();
                guard.push_raw_line(format!("-> {}", log_preview));
                Arc::clone(&guard.stdin)
            };
            write_stdin_line(&stdin_arc, &prompt_line)
                .map_err(|e| format!("ACP prompt {}", e))?;

            Ok(acp_session_id)
        })();

        match handshake_res {
            Ok(acp_session_id) => Ok((pid, acp_session_id, false)),
            Err(err) => {
                {
                    let mut guard = lock_or_recover(&managed);
                    guard.finished_seq = self
                        .inner
                        .seq_counter
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    guard.status = SessionStatus::Failed;
                    guard.push_event(StructuredSessionEvent::TurnFailed { error: err.clone() });
                }
                Self::terminate_managed_process(&managed);
                Err(err)
            }
        }
    }

    /// Responds to a pending approval request for either an ACP session or a Codex app-server session.
    pub fn respond_approval(
        &self,
        session_id: &str,
        request_id: &str,
        approved: bool,
        allow_always: bool,
    ) -> Result<(), String> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id)
                .cloned()
                .ok_or_else(|| format!("session '{}' is not running", session_id))?
        };
        let is_acp = lock_or_recover(&proc_arc).acp.is_some();
        if !is_acp {
            return self.respond_codex_approval_with_policy(
                session_id,
                request_id,
                approved,
                allow_always,
            );
        }

        let (reply, stdin_arc, pending) = {
            let mut guard = lock_or_recover(&proc_arc);
            let pending = guard
                .acp
                .as_mut()
                .and_then(|a| a.pending_permissions.remove(request_id))
                .ok_or_else(|| format!("no pending ACP approval '{}'", request_id))?;

            let reply = acp::build_permission_response(&pending, approved, allow_always);
            guard.push_raw_line(format!("-> {}", reply));
            (reply, Arc::clone(&guard.stdin), pending)
        };

        if let Err(err) = write_stdin_line(&stdin_arc, &reply) {
            let mut guard = lock_or_recover(&proc_arc);
            if let Some(ref mut acp) = guard.acp {
                acp.pending_permissions.insert(request_id.to_string(), pending);
            }
            return Err(format!("ACP approval {}", err));
        }

        let mut guard = lock_or_recover(&proc_arc);
        for ev in &mut guard.events {
            if let StructuredSessionEvent::ApprovalRequest {
                request_id: ref rid,
                ref mut resolved,
                ..
            } = ev
            {
                if rid == request_id {
                    *resolved = true;
                }
            }
        }
        let no_pending = guard
            .acp
            .as_ref()
            .is_some_and(|a| a.pending_permissions.is_empty());
        if no_pending && guard.status == SessionStatus::AwaitingApproval {
            guard.status = SessionStatus::Running;
        }
        Ok(())
    }

    /// Gracefully cancels an active ACP turn via `session/cancel` (keeping the resident process alive
    /// if it settles within 800ms), or falls back to terminating the process tree.
    pub fn cancel_or_kill_session(&self, session_id: &str) -> Result<(), String> {
        let proc_arc = {
            let map = lock_or_recover(&self.inner.processes);
            map.get(session_id)
                .cloned()
                .ok_or_else(|| format!("session '{}' not found", session_id))?
        };

        let (sent_cancel, stdin_arc, cancel_lines, sync_waiters) = {
            let mut guard = lock_or_recover(&proc_arc);
            let mut sync_waiters = Vec::new();
            if let Some(ref mut acp_mut) = guard.acp {
                acp_mut.cancel_requested = true;
            }
            let should_cancel = guard.acp.as_ref().is_some_and(|a| {
                a.active_prompt_req_id.is_some() || !a.pending_permissions.is_empty()
            });
            if should_cancel {
                let mut cancel_lines = Vec::new();
                let ext_sid = if let Some(ref mut acp_mut) = guard.acp {
                    for (_, perm) in acp_mut.pending_permissions.drain() {
                        cancel_lines.push(acp::build_permission_cancelled_response(
                            &perm.rpc_id_raw,
                        ));
                    }
                    acp_mut.acp_session_id.clone()
                } else {
                    String::new()
                };
                if !ext_sid.is_empty() {
                    cancel_lines.push(acp::build_session_cancel_notification(&ext_sid));
                }
                for line in &cancel_lines {
                    guard.push_raw_line(format!("-> {}", line));
                }
                (true, Some(Arc::clone(&guard.stdin)), cancel_lines, sync_waiters)
            } else {
                if let Some(ref mut acp_mut) = guard.acp {
                    for (_, tx) in acp_mut.pending_sync_rpc.drain() {
                        sync_waiters.push(tx);
                    }
                }
                (false, None, Vec::new(), sync_waiters)
            }
        };
        for tx in sync_waiters {
            let _ = tx.send(Err("ACP session cancelled".to_string()));
        }
        if let Some(stdin_arc) = stdin_arc {
            if !cancel_lines.is_empty() {
                write_stdin_lines(&stdin_arc, &cancel_lines);
            }
        }

        if sent_cancel {
            for _ in 0..20 {
                let active = {
                    let guard = lock_or_recover(&proc_arc);
                    guard
                        .acp
                        .as_ref()
                        .is_some_and(|a| a.active_prompt_req_id.is_some())
                };
                if !active {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(40));
            }
        }

        Self::terminate_managed_process(&proc_arc);
        Ok(())
    }

    fn parse_usage_for_agent(agent: &AgentKind, line: &str) -> Option<UsageUpdate> {
        if !crate::metrics::enabled() {
            return None;
        }
        match agent {
            AgentKind::ClaudeCode => ClaudeCodeAdapter.parse_usage(line),
            AgentKind::Codex => CodexAdapter.parse_usage(line),
            AgentKind::Antigravity | AgentKind::Custom(_) => AntigravityAdapter.parse_usage(line),
        }
    }

    fn parse_events_for_agent(agent: &AgentKind, line: &str) -> Vec<StructuredSessionEvent> {
        match agent {
            AgentKind::ClaudeCode => ClaudeCodeAdapter.parse_stream_events(line),
            AgentKind::Codex => CodexAdapter.parse_stream_events(line),
            AgentKind::Antigravity | AgentKind::Custom(_) => {
                AntigravityAdapter.parse_stream_events(line)
            }
        }
    }
}

/// `persistent` keeps a Codex turn running for up to 24 hours. Roles whose turns must end quickly
/// (planner, reviewer, one-shot inference, lightweight helpers) cannot wait that long, so they get
/// the closest bounded effort instead. Worker-style runs (Direct / Orchestrator / Goal / Subagent) are untouched.
pub fn bound_effort_for_short_turn(effort: &str, lightweight: bool) -> &str {
    if effort.trim() != "persistent" {
        return effort;
    }
    if lightweight { "low" } else { "xhigh" }
}

/// Same as [`bound_effort_for_short_turn`], for a `model@effort` spec. Specs without `@` pass through.
pub fn bound_model_spec_for_short_turn(spec: &str, lightweight: bool) -> String {
    match spec.split_once('@') {
        Some((model, effort)) => {
            format!("{model}@{}", bound_effort_for_short_turn(effort, lightweight))
        }
        None => spec.to_string(),
    }
}

fn effort_rank(effort: &str) -> u8 {
    match effort.trim() {
        "minimal" => 0,
        "low" | "低" => 1,
        "medium" | "中" => 2,
        "high" | "高" => 3,
        "xhigh" | "極高" => 4,
        "max" | "最大" => 5,
        "ultra" => 6,
        "persistent" => 7,
        _ => u8::MAX,
    }
}

/// Resolves an orchestrator turn's `model[@effort]` spec.
/// Lightweight turns (light questions, normal planning/reviews) use the lightest effort
/// supported by the model without raising an already-lighter explicit effort.
/// Escalated turns (`lightweight = false`) keep the configured effort (with `persistent` bounded).
pub fn resolve_orchestrator_turn_model_spec(
    spec: &str,
    agent: &str,
    catalog: &[MasterModelCatalogEntry],
    lightweight: bool,
) -> String {
    let bounded = bound_model_spec_for_short_turn(spec.trim(), lightweight);
    if !lightweight || bounded.is_empty() {
        return bounded;
    }
    let (raw_model, effort_opt) = match bounded.split_once('@') {
        Some((m, e)) => (m.trim(), Some(e.trim()).filter(|s| !s.is_empty())),
        None => (bounded.as_str(), None),
    };
    if raw_model.is_empty() {
        return String::new();
    }
    let entry = catalog.iter().find(|e| {
        e.agent == agent
            && (e.id.eq_ignore_ascii_case(raw_model)
                || e.label.eq_ignore_ascii_case(raw_model)
                || e.short_label.eq_ignore_ascii_case(raw_model)
                || e.aliases.iter().any(|a| a.eq_ignore_ascii_case(raw_model)))
    });
    let lightest_supported = match entry {
        Some(e) => e
            .supported_efforts
            .iter()
            .filter(|eff| eff.as_str() != "persistent")
            .min_by_key(|eff| effort_rank(eff))
            .map(String::as_str),
        None => None,
    };
    let Some(target) = lightest_supported else {
        return bounded;
    };
    let chosen = match effort_opt {
        Some(explicit) if effort_rank(explicit) <= effort_rank(target) => explicit,
        _ => target,
    };
    format!("{raw_model}@{chosen}")
}

/// Returns `true` when two `model[@effort]` specs refer to the same base model ID.
/// Effort-only changes keep the same base model so resident/external sessions can be reused.
pub fn same_base_model(lhs: &str, rhs: &str) -> bool {
    let l = lhs.split('@').next().unwrap_or("").trim();
    let r = rhs.split('@').next().unwrap_or("").trim();
    l == r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SessionMode;
    use std::time::Duration;

    #[test]
    fn test_codex_version_order_prefers_newer_runtime() {
        let older = AgentToolchainProbe::codex_version_key("codex-cli 0.163.0");
        let newer = AgentToolchainProbe::codex_version_key("codex-cli 0.171.0-alpha.13");
        let stable = AgentToolchainProbe::codex_version_key("codex-cli 0.171.0");
        assert!(newer > older);
        assert!(stable > newer);
    }

    #[test]
    fn test_toolchain_probe_detects_git() {
        let toolchains = AgentToolchainProbe::detect_all();
        let git = toolchains.iter().find(|t| t.id == "git").unwrap();
        assert!(git.available);
        assert!(git.binary_path.is_some());
    }

    fn assert_catalog_entry(
        catalog: &[MasterModelCatalogEntry],
        id: &str,
        expected_agent: &str,
        expected_label: &str,
        expected_tier: &str,
        expected_source: &str,
    ) {
        let entry = catalog.iter().find(|e| e.id == id).unwrap();
        assert_eq!(entry.agent, expected_agent);
        assert_eq!(entry.label, expected_label);
        assert_eq!(entry.tier, expected_tier);
        assert_eq!(entry.source, expected_source);
        assert!(entry.supported_in_env);
    }

    #[test]
    fn test_resolve_catalog_promotes_valid_unknown_models_and_sets_source() {
        let codex_tokens: std::collections::HashSet<String> = [
            "gpt-6.3-astra".to_string(),
            "gpt-6.4-astra".to_string(),
            "gpt-noise".to_string(),
        ]
        .into_iter()
        .collect();
        let claude_tokens: std::collections::HashSet<String> = [
            "claude-opus-5-5".to_string(),
            "claude-opus-5-6".to_string(),
            "claude-sonnet-6".to_string(),
            "claude-code-cli".to_string(),
        ]
        .into_iter()
        .collect();
        let agy_tokens: std::collections::HashSet<String> =
            ["gemini-4-neon".to_string(), "gemini-4-pulse".to_string()]
                .into_iter()
                .collect();

        let (catalog, ignored) = AgentToolchainProbe::resolve_catalog_with_probed_tokens(
            &codex_tokens,
            "codex-test",
            &claude_tokens,
            "claude-test",
            &agy_tokens,
            "agy-test",
        );

        assert_catalog_entry(&catalog, "claude-opus-5-5", "claude_code", "Claude Opus 5.5", "flagship", "master");
        assert_catalog_entry(&catalog, "claude-opus-5-6", "claude_code", "Opus 5.6", "flagship", "local");
        assert_catalog_entry(&catalog, "claude-sonnet-6", "claude_code", "Sonnet 6", "balanced", "local");
        assert_catalog_entry(&catalog, "gpt-6.4-astra", "codex", "GPT-6.4 Astra", "flagship", "local");
        assert_catalog_entry(&catalog, "gemini-4-pulse", "antigravity", "Gemini 4 Pulse", "balanced", "local");

        assert!(ignored.contains(&"claude-code-cli".to_string()));
        assert!(ignored.contains(&"gpt-noise".to_string()));
        assert!(!ignored.contains(&"claude-opus-5-6".to_string()));
        assert!(!ignored.contains(&"gpt-6.4-astra".to_string()));
    }

    fn token_set(tokens: &[&str]) -> std::collections::HashSet<String> {
        tokens.iter().map(|t| (*t).to_string()).collect()
    }

    #[test]
    fn test_resolve_catalog_lists_each_model_once() {
        let claude_tokens = token_set(&["claude-opus-5-5", "claude-fable-5", "claude-fable-5-1"]);
        let codex_tokens = token_set(&["gpt-5.6-terra", "gpt-5.2-codex"]);
        let agy_tokens = token_set(&[
            "gemini-4-neon-high",
            "gemini-4-neon-low",
            "gemini-4-carbon-low",
            "gemini-4-carbon-medium",
            "gemini-4-carbon-high",
            "gemini-helium-low",
            "gemini-helium-medium",
            "gemini-helium-high",
            "gemini-helium-xhigh",
            "gemini-pro-orchestrator",
            "claude-opus-5-5-low",
            "claude-opus-5-5-medium",
            "claude-opus-5-5-high",
        ]);
        let (mut catalog, _) = AgentToolchainProbe::resolve_catalog_with_probed_tokens(
            &codex_tokens,
            "codex",
            &claude_tokens,
            "claude",
            &agy_tokens,
            "agy",
        );
        let remote = crate::remote_models::RemoteModelSnapshot {
            anthropic_models: token_set(&["claude-fable-5", "claude-opus-5-5"]),
            ..Default::default()
        };
        merge_remote_models_into_catalog(&mut catalog, &remote);

        let dynamic: Vec<&str> = catalog
            .iter()
            .filter(|e| e.source != "master")
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(
            dynamic,
            vec![
                "claude-opus-5-5-high",
                "gemini-4-carbon-high",
                "gemini-helium-high",
                "gemini-pro-orchestrator",
            ]
        );
        assert_catalog_entry(&catalog, "claude-opus-5-5", "claude_code", "Claude Opus 5.5", "flagship", "master");
        assert_catalog_entry(
            &catalog,
            "claude-opus-5-5-high",
            "antigravity",
            "Claude Opus 5.5 (Antigravity)",
            "flagship",
            "local",
        );
        let helium = catalog.iter().find(|e| e.id == "gemini-helium-high").unwrap();
        assert_eq!(helium.label, "Gemini Helium");
        assert_eq!(helium.supported_efforts, vec!["low", "medium", "high", "xhigh"]);
        assert!(helium.aliases.contains(&"gemini-helium-low".to_string()));

        let labels: std::collections::HashSet<&str> =
            catalog.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels.len(), catalog.len());
    }

    #[test]
    fn test_merge_remote_models_marks_missing_local_models_as_requires_cli_update() {
        let claude_tokens: std::collections::HashSet<String> =
            ["claude-opus-5-5".to_string()].into_iter().collect();
        let codex_tokens: std::collections::HashSet<String> =
            ["gpt-6.3-astra".to_string()].into_iter().collect();
        let agy_tokens = std::collections::HashSet::new();

        let (mut catalog, _) = AgentToolchainProbe::resolve_catalog_with_probed_tokens(
            &codex_tokens,
            "codex",
            &claude_tokens,
            "claude",
            &agy_tokens,
            "agy",
        );

        let remote = crate::remote_models::RemoteModelSnapshot {
            anthropic_models: [
                "claude-opus-5-5".to_string(),
                "claude-opus-5-6".to_string(),
                "claude-sonnet-5-5".to_string(),
            ]
            .into_iter()
            .collect(),
            openai_models: ["gpt-6.4-astra".to_string()].into_iter().collect(),
            latest_claude_cli_version: Some("2.2.0".to_string()),
            latest_codex_cli_version: None,
        };
        merge_remote_models_into_catalog(&mut catalog, &remote);

        let opus55 = catalog.iter().find(|e| e.id == "claude-opus-5-5").unwrap();
        assert_eq!(opus55.source, "master");
        assert!(!opus55.requires_cli_update);

        let opus56 = catalog.iter().find(|e| e.id == "claude-opus-5-6").unwrap();
        assert_eq!(opus56.source, "remote");
        assert!(opus56.requires_cli_update);
        assert!(opus56.supported_in_env);

        let sonnet55 = catalog.iter().find(|e| e.id == "claude-sonnet-5-5").unwrap();
        assert_eq!(sonnet55.source, "remote");
        assert!(sonnet55.requires_cli_update);

        let gpt64 = catalog.iter().find(|e| e.id == "gpt-6.4-astra").unwrap();
        assert_eq!(gpt64.source, "remote");
        assert!(gpt64.requires_cli_update);
    }

    #[test]
    fn test_compute_cli_fingerprint_detects_version_and_mtime_changes() {
        let dir = std::env::temp_dir().join(format!("chiasma-fp-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let bin = dir.join("claude");
        std::fs::write(&bin, "v1").unwrap();
        let tc1 = vec![ToolchainStatus {
            id: "claude_code".to_string(),
            display_name: "Claude".to_string(),
            binary_path: Some(bin.to_string_lossy().to_string()),
            version: Some("1.0.0".to_string()),
            available: true,
        }];
        let fp1 = compute_cli_fingerprint(&tc1);

        let mut tc2 = tc1.clone();
        tc2[0].version = Some("1.0.1".to_string());
        let fp2 = compute_cli_fingerprint(&tc2);
        assert_ne!(fp1, fp2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A probe launches every agent CLI it finds, and a real one signs in to the user's account:
    /// `agy` does so on every launch.
    #[test]
    fn test_probe_finds_no_host_agent_cli_in_tests() {
        let pinned = crate::env_config::agent_bin_dir();
        for tc in AgentToolchainProbe::detect_all() {
            let is_agent_cli = matches!(tc.id.as_str(), "claude_code" | "codex" | "antigravity");
            if let (true, Some(bin)) = (is_agent_cli, &tc.binary_path) {
                assert!(
                    pinned.as_deref().is_some_and(|dir| Path::new(bin).starts_with(dir)),
                    "a test found {} on the host: {bin}",
                    tc.id
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_pinned_agent_bin_dir_ignores_host_binaries_and_enforces_guard() {
        use std::os::unix::fs::PermissionsExt;
        let uniq = format!(
            "chiasma-pinned-tc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&dir).unwrap();
        let write_mock = |name: &str, version: &str| {
            let file = dir.join(name);
            std::fs::write(&file, format!("#!/bin/sh\necho \"{}\"\n", version)).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            file
        };
        // Intentionally low version so version comparison against host ChatGPT.app would lose if leaked.
        let mock_codex = write_mock("codex", "codex-cli 0.0.1-mock");
        let mock_claude = write_mock("claude", "0.0.1-mock");

        let toolchains = AgentToolchainProbe::detect_all_with_agent_bin_dir(Some(&dir));
        let codex = toolchains.iter().find(|t| t.id == "codex").unwrap();
        let claude = toolchains.iter().find(|t| t.id == "claude_code").unwrap();
        let agy = toolchains.iter().find(|t| t.id == "antigravity").unwrap();

        assert!(codex.available);
        assert_eq!(codex.binary_path.as_deref(), Some(mock_codex.to_string_lossy().as_ref()));
        assert_eq!(codex.version.as_deref(), Some("codex-cli 0.0.1-mock"));

        assert!(claude.available);
        assert_eq!(claude.binary_path.as_deref(), Some(mock_claude.to_string_lossy().as_ref()));

        // Missing mock must stay unavailable instead of falling back to host /Applications or /opt/homebrew.
        assert!(!agy.available);
        assert_eq!(agy.binary_path, None);

        assert!(crate::env_config::ensure_agent_binary_in_dir(
            mock_codex.to_string_lossy().as_ref(),
            &dir
        )
        .is_ok());
        assert!(crate::env_config::ensure_agent_binary_in_dir(
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
            &dir
        )
        .is_err());
        assert!(crate::env_config::ensure_agent_binary_in_dir("codex", &dir).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_live_process_runner_claude_and_codex_bidirectional_stream() {
        let runner = LiveProcessRunner::new();

        // 1. Test live Claude Code `stream-json` subprocess streaming
        let claude_cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"type":"system","session_id":"claude-live-1","model":"claude-sonnet-4-5","cwd":"/tmp"}';
                   echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Live stream-json message from subprocess."}]}}';
                   echo '{"type":"result","duration_ms":120,"total_cost_usd":0.0045}'"#
                    .to_string(),
            ],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };

        let pid = runner
            .spawn_session_process("sess-claude-test", AgentKind::ClaudeCode, &claude_cmd, &[])
            .expect("should spawn claude stream process");
        assert!(pid > 0);

        // Wait briefly for stdout reader thread to process all NDJSON lines
        for _ in 0..30 {
            if let Some(snap) = runner.snapshot("sess-claude-test") {
                if snap.status == SessionStatus::Completed && snap.events.len() >= 3 {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }

        let snap = runner
            .snapshot("sess-claude-test")
            .expect("snapshot should exist");
        assert_eq!(snap.status, SessionStatus::Completed);
        assert_eq!(snap.external_session_id.as_deref(), Some("claude-live-1"));
        assert!(snap.events.iter().any(|e| matches!(
            e,
            StructuredSessionEvent::AgentMessage { text }
            if text == "Live stream-json message from subprocess."
        )));

        // 2. Test live Codex `app-server` JSON-RPC 2.0 bidirectional stdin/stdout approval flow
        let codex_cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/commandExecution/requestApproval","params":{"requestId":"apr-42","command":"cargo test","reason":"Verify worktree"}}';
                   read line;
                   echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"Approval received over stdin! All tests passed."}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":85}}'"#
                    .to_string(),
            ],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };

        runner
            .spawn_session_process("sess-codex-test", AgentKind::Codex, &codex_cmd, &[])
            .expect("should spawn codex app-server mock process");

        // Wait until the process emits the ApprovalRequest and transitions to AwaitingApproval
        for _ in 0..30 {
            if let Some(s) = runner.snapshot("sess-codex-test") {
                if s.status == SessionStatus::AwaitingApproval {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }

        let awaiting = runner.snapshot("sess-codex-test").unwrap();
        assert_eq!(awaiting.status, SessionStatus::AwaitingApproval);

        // Send approval response over stdin to the live subprocess
        runner
            .respond_codex_approval("sess-codex-test", "apr-42", true)
            .expect("should write approval JSON-RPC over stdin");

        // Wait for subprocess to read stdin and emit completion
        for _ in 0..30 {
            if let Some(s) = runner.snapshot("sess-codex-test") {
                if s.status == SessionStatus::Completed {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }

        let final_snap = runner.snapshot("sess-codex-test").unwrap();
        assert_eq!(final_snap.status, SessionStatus::Completed);
        assert!(final_snap.events.iter().any(|e| matches!(
            e,
            StructuredSessionEvent::AgentMessage { text }
            if text.contains("Approval received over stdin!")
        )));
    }

    #[test]
    fn master_model_catalog_lists_gpt_6_3_astra_first_for_codex() {
        let catalog = AgentToolchainProbe::master_model_catalog();
        let entry = catalog
            .iter()
            .find(|e| e.id == "gpt-6.3-astra")
            .expect("gpt-6.3-astra in master catalog");
        assert_eq!(entry.agent, "codex");
        assert_eq!(entry.tier, "flagship");
        assert_eq!(entry.default_effort, "xhigh");
        assert!(entry.supported_efforts.iter().any(|e| e == "ultra"));
        let first_codex = catalog.iter().find(|e| e.agent == "codex").expect("codex entry");
        assert_eq!(first_codex.id, "gpt-6.3-astra");
    }

    #[test]
    fn only_gpt_6_3_astra_supports_persistent() {
        let catalog = AgentToolchainProbe::master_model_catalog();
        let with_persistent: Vec<&str> = catalog
            .iter()
            .filter(|e| e.supported_efforts.iter().any(|x| x == "persistent"))
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(with_persistent, vec!["gpt-6.3-astra"]);
    }

    #[test]
    fn finished_turn_is_recorded_once_with_usage_startup_and_launch_labels() {
        let dir = std::env::temp_dir().join(format!("chiasma-runner-metrics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(crate::metrics::init(&dir));
        let runner = LiveProcessRunner::new();
        let script = r#"echo '{"type":"system","subtype":"init","session_id":"ext-1","model":"claude-opus-5-5","cwd":"."}'; echo '{"type":"result","subtype":"success","result":"ok","usage":{"input_tokens":3,"cache_read_input_tokens":90,"cache_creation_input_tokens":7,"output_tokens":12}}'"#;
        let cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), script.to_string(), "--effort".to_string(), "low".to_string()],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };
        runner
            .spawn_session_process_with_stdin_mode("sess-metrics-turn", AgentKind::ClaudeCode, &cmd, &[], false)
            .expect("spawn");
        wait_for_snapshot(&runner, "sess-metrics-turn", |s| s.status == SessionStatus::Completed);
        thread::sleep(Duration::from_millis(100));
        assert!(crate::metrics::flush(Duration::from_secs(5)));
        let session = MetricLabel::hashed("sess-metrics-turn");
        let turns: Vec<JsonValue> = std::fs::read_to_string(dir.join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| JsonValue::parse(l).ok())
            .filter(|v| v.get("name").and_then(JsonValue::as_str) == Some("llm.turn"))
            .filter(|v| v.pointer("/attrs/session").and_then(JsonValue::as_str) == Some(session.as_str()))
            .collect();
        assert_eq!(turns.len(), 1, "{turns:?}");
        let turn = turns.first().unwrap();
        let attr = |k: &str| turn.pointer(&format!("/attrs/{k}")).cloned();
        assert_eq!(attr("agent").and_then(|v| v.as_str().map(str::to_owned)).as_deref(), Some("claude_code"));
        assert_eq!(attr("origin").and_then(|v| v.as_str().map(str::to_owned)).as_deref(), Some("direct"));
        assert_eq!(attr("outcome").and_then(|v| v.as_str().map(str::to_owned)).as_deref(), Some("completed"));
        assert_eq!(attr("model").and_then(|v| v.as_str().map(str::to_owned)).as_deref(), Some("claude-opus-5-5"));
        assert_eq!(attr("effort").and_then(|v| v.as_str().map(str::to_owned)).as_deref(), Some("low"));
        assert_eq!(attr("input_tokens").and_then(|v| v.as_u64()), Some(100));
        assert_eq!(attr("cached_input_tokens").and_then(|v| v.as_u64()), Some(90));
        assert!(attr("startup_ms").and_then(|v| v.as_u64()).is_some());
        let raw = std::fs::read_to_string(dir.join("events.jsonl")).unwrap_or_default();
        assert!(!raw.contains("result\":\"ok") && !raw.contains("/bin/sh"), "no stream text or paths");
    }

    #[test]
    fn launch_metric_labels_read_model_and_effort_flags_for_each_cli() {
        let to_args = |xs: &[&str]| xs.iter().map(ToString::to_string).collect::<Vec<_>>();
        let label = |l: Option<MetricLabel>| l.map(|l| l.as_str().to_string());
        let (m, e) = launch_metric_labels(&to_args(&["-p", "--model", "claude-opus-5-5", "--effort", "low"]));
        assert_eq!((label(m).as_deref(), label(e).as_deref()), (Some("claude-opus-5-5"), Some("low")));
        let (m, e) = launch_metric_labels(&to_args(&[
            "exec", "-m", "gpt-6.3-astra", "-c", "model_reasoning_effort=\"xhigh\"", "--json",
        ]));
        assert_eq!((label(m).as_deref(), label(e).as_deref()), (Some("gpt-6.3-astra"), Some("xhigh")));
        assert_eq!(launch_metric_labels(&to_args(&["-c", "sandbox=\"x\""])), (None, None));
    }

    #[test]
    fn short_turn_roles_round_persistent_down() {
        assert_eq!(bound_effort_for_short_turn("persistent", false), "xhigh");
        assert_eq!(bound_effort_for_short_turn("persistent", true), "low");
        assert_eq!(bound_effort_for_short_turn("ultra", false), "ultra");
        assert_eq!(bound_effort_for_short_turn("", true), "");
        assert_eq!(
            bound_model_spec_for_short_turn("gpt-6.3-astra@persistent", false),
            "gpt-6.3-astra@xhigh"
        );
        assert_eq!(
            bound_model_spec_for_short_turn("gpt-6.3-astra@persistent", true),
            "gpt-6.3-astra@low"
        );
        assert_eq!(bound_model_spec_for_short_turn("gpt-6.3-astra@high", false), "gpt-6.3-astra@high");
        assert_eq!(bound_model_spec_for_short_turn("gpt-6.3-astra", false), "gpt-6.3-astra");
    }

    #[test]
    fn orchestrator_turn_model_spec_lowers_lightweight_and_preserves_base_model() {
        let catalog = AgentToolchainProbe::master_model_catalog();
        assert_eq!(
            resolve_orchestrator_turn_model_spec("gpt-6-astra@xhigh", "codex", &catalog, true),
            "gpt-6-astra@low"
        );
        assert_eq!(
            resolve_orchestrator_turn_model_spec("gpt-6-astra@xhigh", "codex", &catalog, false),
            "gpt-6-astra@xhigh"
        );
        assert_eq!(
            resolve_orchestrator_turn_model_spec("gpt-6-astra@minimal", "codex", &catalog, true),
            "gpt-6-astra@minimal"
        );
        assert_eq!(
            resolve_orchestrator_turn_model_spec("claude-opus-5-5@high", "claude_code", &catalog, true),
            "claude-opus-5-5@low"
        );
        assert_eq!(
            resolve_orchestrator_turn_model_spec("gemini-4-neon@high", "antigravity", &catalog, true),
            "gemini-4-neon@low"
        );
        assert_eq!(
            resolve_orchestrator_turn_model_spec("custom-unlisted", "codex", &catalog, true),
            "custom-unlisted"
        );
        assert_eq!(
            resolve_orchestrator_turn_model_spec("custom-unlisted@high", "codex", &catalog, true),
            "custom-unlisted@high"
        );
        assert_eq!(resolve_orchestrator_turn_model_spec("", "codex", &catalog, true), "");
        assert!(same_base_model("claude-opus-5-5@low", "claude-opus-5-5@high"));
        assert!(!same_base_model("claude-opus-5-5@low", "claude-sonnet-5-5@medium"));
    }

    #[test]
    fn master_model_catalog_lists_gpt_6_1_terra_without_persistent() {
        let catalog = AgentToolchainProbe::master_model_catalog();
        let entry = catalog
            .iter()
            .find(|e| e.id == "gpt-6.1-terra")
            .expect("gpt-6.1-terra in master catalog");
        assert_eq!(entry.agent, "codex");
        assert_eq!(entry.tier, "balanced");
        assert_eq!(entry.default_effort, "medium");
        assert!(entry.supported_efforts.iter().any(|e| e == "ultra"));
        assert!(!entry.supported_efforts.iter().any(|e| e == "persistent"));
        assert_eq!(entry.resolved_cli_model, "gpt-6.1-terra");
    }

    #[test]
    fn test_master_model_catalog_and_environment_filter() {
        let toolchains = AgentToolchainProbe::detect_all();
        let (catalog, _ignored) =
            AgentToolchainProbe::resolve_environment_model_catalog(&toolchains);
        assert!(!catalog.is_empty());
        // Every returned model must belong to Chiasma's Master Catalog
        let master_ids: Vec<String> = AgentToolchainProbe::master_model_catalog()
            .into_iter()
            .map(|e| e.id)
            .collect();
        for entry in &catalog {
            if entry.source == "master" {
                assert!(master_ids.contains(&entry.id));
            } else {
                assert_eq!(entry.source, "local");
            }
            assert!(!entry.resolved_cli_model.is_empty());
        }
    }

    #[test]
    fn launch_env_reaches_child_and_launch_account_is_recorded_in_memory() {
        let runner = LiveProcessRunner::new();
        assert_eq!(runner.last_launch_account("s", "claude_code"), None);
        runner.record_launch_account("s", "claude_code", "work");
        runner.record_launch_account("s", "codex", "other");
        assert_eq!(runner.last_launch_account("s", "claude_code").as_deref(), Some("work"));
        runner.record_launch_account("s", "claude_code", "default");
        assert_eq!(runner.last_launch_account("s", "claude_code").as_deref(), Some("default"));
        assert_eq!(runner.last_launch_account("s", "codex").as_deref(), Some("other"));

        let cwd = std::env::temp_dir();
        let cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "echo \"home=$CODEX_HOME cfg=$CLAUDE_CONFIG_DIR\"".to_string()],
            cwd: cwd.to_string_lossy().into_owned(),
            mode: SessionMode::StructuredStream,
        };
        runner
            .spawn_session_process_with_origin_and_env(
                "env-sess",
                AgentKind::Codex,
                &cmd,
                &[],
                false,
                SessionOrigin::Direct,
                &[
                    ("CODEX_HOME".to_string(), "/acct/codex".to_string()),
                    ("CLAUDE_CONFIG_DIR".to_string(), "/acct/claude".to_string()),
                ],
            )
            .unwrap();
        for _ in 0..200 {
            if runner.snapshot("env-sess").is_some_and(|s| {
                s.raw_lines.iter().any(|l| l.contains("home=/acct/codex cfg=/acct/claude"))
            }) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("env did not reach the child process");
    }

    #[test]
    fn test_oneshot_closes_stdin_handles_non_utf8_and_rejects_missing_cwd() {
        let runner = LiveProcessRunner::new();

        let missing_cwd_cmd = AgentLaunchCommand {
            program: "/bin/echo".to_string(),
            args: vec!["hi".to_string()],
            cwd: "/definitely/missing/chiasma/worktree".to_string(),
            mode: SessionMode::StructuredStream,
        };
        assert!(runner
            .spawn_session_process_with_stdin_mode(
                "sess-missing",
                AgentKind::ClaudeCode,
                &missing_cwd_cmd,
                &[],
                false,
            )
            .is_err());

        // Process that reads stdin until EOF (`cat`) and emits invalid UTF-8 bytes + trailing line
        let cat_cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"cat >/dev/null; printf '\377\376bad-utf8\n'; echo '{"type":"assistant","message":{"content":[{"type":"text","text":"after-bad-utf8"}]}}'"#
                    .to_string(),
            ],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };
        runner
            .spawn_session_process_with_stdin_mode(
                "sess-eof-utf8",
                AgentKind::ClaudeCode,
                &cat_cmd,
                &[],
                false,
            )
            .expect("should spawn");

        for _ in 0..40 {
            if let Some(s) = runner.snapshot("sess-eof-utf8") {
                if s.status == SessionStatus::Completed {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }

        let snap = runner.snapshot("sess-eof-utf8").unwrap();
        assert_eq!(snap.status, SessionStatus::Completed);
        assert!(snap.events.iter().any(|e| matches!(
            e,
            StructuredSessionEvent::AgentMessage { text } if text == "after-bad-utf8"
        )));
    }

    fn wait_for_snapshot(
        runner: &LiveProcessRunner,
        session_id: &str,
        ready: impl Fn(&SessionStreamSnapshot) -> bool,
    ) -> SessionStreamSnapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let snapshot = runner.snapshot(session_id).unwrap();
            if ready(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {snapshot:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn test_codex_oneshot_collects_child_result_after_turn_completed() {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "chiasma-codex-oneshot-{}-{}",
            std::process::id(),
            started.as_nanos()
        ));
        let timestamp = crate::format_unix_secs_iso8601_utc(started.as_secs() as i64);
        let rollout_dir = root.join(timestamp[..10].replace('-', "/"));
        fs::create_dir_all(&rollout_dir).unwrap();
        let runner = LiveProcessRunner::new();
        let launch_cmd = AgentLaunchCommand {
            program: "/bin/sh".into(),
            args: vec![
                "-ec".into(),
                r#"
wait_for_file() {
    attempts=0
    until [ -f "$1" ]; do
        attempts=$((attempts + 1))
        [ "$attempts" -lt 250 ] || exit 99
        sleep 0.02
    done
}
wait_for_file start
printf '%s\n' \
    '{"type":"thread.started","thread_id":"01234567-89ab-cdef-0123-456789abcdef"}' \
    '{"type":"turn.completed"}'
wait_for_file finish
cat >> "$1" <<'EOF'
{"type":"event_msg","payload":{"type":"exec_command_end","turn_id":"child-turn","call_id":"late-command","aggregated_output":"first line\nsecond line\n","exit_code":0}}
{"type":"event_msg","payload":{"type":"task_complete","turn_id":"child-turn","last_agent_message":"late child result"}}
EOF
"#
                .into(),
                "mock-codex".into(),
                rollout_dir
                    .join("child.jsonl")
                    .to_string_lossy()
                    .into_owned(),
            ],
            cwd: root.to_string_lossy().into_owned(),
            mode: SessionMode::StructuredStream,
        };
        let session_id = "codex-late-child";
        runner
            .spawn_session_process_with_stdin_mode(
                session_id,
                AgentKind::Codex,
                &launch_cmd,
                &[],
                false,
            )
            .unwrap();
        let process = lock_or_recover(&runner.inner.processes)[session_id].clone();
        lock_or_recover(&process).codex_children = Some(Arc::new(Mutex::new(
            CodexSubagentRollouts::from_sessions_root(root.clone()),
        )));
        fs::write(
            rollout_dir.join("child.jsonl"),
            format!(
                r#"{{"type":"session_meta","payload":{{"id":"child-id","multi_agent_version":"v2","parent_thread_id":"01234567-89ab-cdef-0123-456789abcdef","timestamp":"{timestamp}"}}}}
{{"type":"event_msg","payload":{{"type":"task_started","turn_id":"child-turn","root_turn_id":"parent-turn"}}}}
{{"type":"event_msg","payload":{{"type":"exec_command_begin","turn_id":"child-turn","call_id":"late-command","command":["pwd"]}}}}
"#
            ),
        )
        .unwrap();
        fs::write(root.join("start"), b"").unwrap();
        let before_exit = wait_for_snapshot(&runner, session_id, |snapshot| {
            snapshot.events.iter().any(|event| matches!(event, StructuredSessionEvent::TurnCompleted { .. }))
                && snapshot.events.iter().any(|event| matches!(
                    event,
                    StructuredSessionEvent::SubagentUpdate { log: Some(log), .. }
                        if matches!(log.as_ref(), StructuredSessionEvent::ToolCall { id, .. } if id == "late-command")
                ))
        });
        fs::write(root.join("finish"), b"").unwrap();
        // Leave the appended rows unread until the first snapshot after exit.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(
            lock_or_recover(&process).status,
            SessionStatus::Completed | SessionStatus::Failed
        ) {
            assert!(Instant::now() < deadline, "mock Codex did not exit");
            thread::sleep(Duration::from_millis(10));
        }
        let completed = runner.snapshot(session_id).unwrap();
        fs::remove_dir_all(root).unwrap();

        assert_eq!(before_exit.status, SessionStatus::Running);
        assert_eq!(completed.status, SessionStatus::Completed);
        assert!(completed.events.iter().any(|event| matches!(
            event,
            StructuredSessionEvent::SubagentUpdate { id, log: Some(log), .. }
                if id == "child-id" && matches!(
                    log.as_ref(),
                    StructuredSessionEvent::ToolResult { tool_use_id, output, is_error: false }
                        if tool_use_id == "late-command" && output == "first line\nsecond line\n"
                )
        )));
        assert!(completed.events.iter().any(|event| matches!(
            event,
            StructuredSessionEvent::SubagentUpdate { id, status, result, .. }
                if id == "child-id" && status == "completed" && result == "late child result"
        )));
    }

    #[test]
    fn test_codex_oneshot_without_children_reports_exit_status() {
        let runner = LiveProcessRunner::new();
        for (session_id, code, expected) in [
            ("codex-success", "0", SessionStatus::Completed),
            ("codex-failure", "7", SessionStatus::Failed),
        ] {
            let launch_cmd = AgentLaunchCommand {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    r#"printf '%s\n' '{"type":"turn.completed"}'; exit "$1""#.into(),
                    "mock-codex".into(),
                    code.into(),
                ],
                cwd: ".".into(),
                mode: SessionMode::StructuredStream,
            };
            runner
                .spawn_session_process_with_stdin_mode(
                    session_id,
                    AgentKind::Codex,
                    &launch_cmd,
                    &[],
                    false,
                )
                .unwrap();
            let snapshot = wait_for_snapshot(&runner, session_id, |snapshot| {
                matches!(
                    snapshot.status,
                    SessionStatus::Completed | SessionStatus::Failed
                )
            });
            assert_eq!(snapshot.status, expected);
            assert!(!snapshot.events.iter().any(|event| matches!(
                event, StructuredSessionEvent::SubagentUpdate { .. }
            )));
            if code != "0" {
                assert!(snapshot.events.iter().any(|event| matches!(
                    event, StructuredSessionEvent::TurnFailed { error } if error.contains("7")
                )));
            }
        }
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_acp_resident_lifecycle_reuse_permission_and_cancel() {
        let runner = LiveProcessRunner::new();
        let py_script = r#"
import sys, json

active_prompt_id = None
while True:
    line = sys.stdin.readline()
    if not line:
        break
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    rpc_id = msg.get("id")
    if method == "initialize":
        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"protocolVersion":1}}) + "\n")
    elif method == "session/new":
        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"sessionId":"mock-acp-1"}}) + "\n")
    elif method == "session/resume":
        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":rpc_id,"error":{"code":-32000,"message":"session not found"}}) + "\n")
    elif method == "session/set_config_option":
        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"configOptions":[]}}) + "\n")
    elif method == "session/prompt":
        text = msg["params"]["prompt"][0]["text"]
        if text == "TURN1":
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"mock-acp-1","update":{"sessionUpdate":"tool_call","toolCallId":"tc-1","name":"run_command","title":"echo t1"}}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"mock-acp-1","update":{"sessionUpdate":"tool_call_update","toolCallId":"tc-1","status":"completed","rawOutput":{"output":"t1-out"}}}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"mock-acp-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"TURN1_OK"}}}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"stopReason":"end_turn"}}) + "\n")
        elif text == "TURN2":
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"mock-acp-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"TURN2_OK"}}}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"stopReason":"end_turn"}}) + "\n")
        elif text == "PERM":
            active_prompt_id = rpc_id
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"sessionId":"mock-acp-1","toolCall":{"title":"rm foo","kind":"execute"},"options":[{"optionId":"opt-once","kind":"allow_once"},{"optionId":"opt-always","kind":"allow_always"},{"optionId":"opt-no","kind":"reject_once"}]}}) + "\n")
        elif text == "CANCEL":
            active_prompt_id = rpc_id
    elif method == "session/cancel":
        if active_prompt_id is not None:
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":active_prompt_id,"result":{"stopReason":"cancelled"}}) + "\n")
            active_prompt_id = None
    elif rpc_id == 99 and "result" in msg:
        opt = msg["result"]["outcome"].get("optionId", "")
        sys.stdout.write(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"mock-acp-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"PERM:" + opt}}}}) + "\n")
        if active_prompt_id is not None:
            sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":active_prompt_id,"result":{"stopReason":"end_turn"}}) + "\n")
            active_prompt_id = None
    sys.stdout.flush()
"#;
        let launch_cmd = AgentLaunchCommand {
            program: "python3".to_string(),
            args: vec!["-u".to_string(), "-c".to_string(), py_script.to_string()],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };
        let cfg = |prompt: &str| AcpPromptConfig {
            cwd: ".".to_string(),
            prompt: prompt.to_string(),
            image_paths: Vec::new(),
            model_id: Some("gemini-3.8-flash".to_string()),
            thought_level: Some("low".to_string()),
            approval_mode: Some("ask_permission".to_string()),
            system_prompt_append: Some("sys context".to_string()),
            mcp_servers: Vec::new(),
            resume_session_id: None,
            resume_recovery_prompt: None,
            harness_mode: HarnessMode::NativeFirst,
            unattended: false,
        };

        // Cold Turn 1
        let (pid1, ext1, reused1) = runner
            .run_acp_turn("acp-test", &launch_cmd, &cfg("TURN1"))
            .expect("turn 1 should succeed");
        assert!(!reused1);
        assert_eq!(ext1, "mock-acp-1");

        for _ in 0..80 {
            if runner
                .snapshot("acp-test")
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let s1 = runner.snapshot("acp-test").unwrap();
        assert_eq!(s1.status, SessionStatus::Completed);
        assert!(s1
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::AgentDelta { text } if text == "TURN1_OK")));
        assert!(s1
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::ToolCall { tool_name, .. } if tool_name == "run_command")));
        assert!(s1
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::ToolResult { output, is_error: false, .. } if output == "t1-out")));

        // Warm Turn 2 (same session_id & PID, events cleared so TURN1_OK is not replayed)
        let (pid2, ext2, reused2) = runner
            .run_acp_turn_with_resident_prompt(
                "acp-test",
                &launch_cmd,
                &cfg("full context for turn 2"),
                SessionOrigin::Direct,
                Some((pid1, "TURN2")),
            )
            .expect("turn 2 should reuse resident");
        assert!(reused2);
        assert_eq!(pid1, pid2);
        assert_eq!(ext2, "mock-acp-1");

        for _ in 0..80 {
            if runner
                .snapshot("acp-test")
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let s2 = runner.snapshot("acp-test").unwrap();
        assert_eq!(s2.status, SessionStatus::Completed);
        assert!(s2
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::AgentDelta { text } if text == "TURN2_OK")));
        assert!(!s2
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::AgentDelta { text } if text == "TURN1_OK")));

        // Permission turn -> AwaitingApproval -> respond_approval(allow_always=true) -> Completed
        let (pid3, _, reused3) = runner
            .run_acp_turn("acp-test", &launch_cmd, &cfg("PERM"))
            .expect("perm turn should reuse");
        assert!(reused3);
        assert_eq!(pid3, pid1);

        let mut req_id = None;
        for _ in 0..80 {
            if let Some(s) = runner.snapshot("acp-test") {
                if s.status == SessionStatus::AwaitingApproval {
                    req_id = s.events.iter().find_map(|e| match e {
                        StructuredSessionEvent::ApprovalRequest { request_id, .. } => {
                            Some(request_id.clone())
                        }
                        _ => None,
                    });
                    if req_id.is_some() {
                        break;
                    }
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        let req_id = req_id.expect("permission request must arrive");
        runner
            .respond_approval("acp-test", &req_id, true, true)
            .expect("approval reply should succeed");

        for _ in 0..80 {
            if runner
                .snapshot("acp-test")
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let s3 = runner.snapshot("acp-test").unwrap();
        assert_eq!(s3.status, SessionStatus::Completed);
        assert!(s3.events.iter().any(|e| matches!(
            e,
            StructuredSessionEvent::AgentDelta { text } if text == "PERM:opt-always"
        )));

        // Auto mode: the permission request is answered (allow_once) without surfacing to the user
        let auto_cfg = AcpPromptConfig {
            approval_mode: Some("auto_approve".to_string()),
            ..cfg("PERM")
        };
        let (pid_auto, _, reused_auto) = runner
            .run_acp_turn("acp-test", &launch_cmd, &auto_cfg)
            .expect("auto perm turn should reuse");
        assert!(reused_auto);
        assert_eq!(pid_auto, pid1);
        for _ in 0..80 {
            if runner
                .snapshot("acp-test")
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let s_auto = runner.snapshot("acp-test").unwrap();
        assert_eq!(s_auto.status, SessionStatus::Completed);
        assert!(!s_auto
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::ApprovalRequest { .. })));
        assert!(s_auto.events.iter().any(|e| matches!(
            e,
            StructuredSessionEvent::AgentDelta { text } if text == "PERM:opt-once"
        )));

        // A full-auto run's read-only phase stays in `plan` mode but answers permission requests
        // the same way: no one watches for cards there, so a card would stall the run.
        let unattended_plan_cfg = AcpPromptConfig {
            approval_mode: Some("plan_only".to_string()),
            unattended: true,
            ..cfg("PERM")
        };
        runner
            .run_acp_turn("acp-test", &launch_cmd, &unattended_plan_cfg)
            .expect("unattended plan perm turn should reuse");
        for _ in 0..80 {
            if runner
                .snapshot("acp-test")
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let s_plan = runner.snapshot("acp-test").unwrap();
        assert_eq!(s_plan.status, SessionStatus::Completed);
        assert!(!s_plan
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::ApprovalRequest { .. })));
        assert!(s_plan.events.iter().any(|e| matches!(
            e,
            StructuredSessionEvent::AgentDelta { text } if text == "PERM:opt-once"
        )));

        // Cancel turn -> marks turn as Failed (cancelled) while keeping resident alive, then kills cleanly
        let _ = runner
            .run_acp_turn("acp-test", &launch_cmd, &cfg("CANCEL"))
            .expect("cancel turn should start");
        runner
            .cancel_or_kill_session("acp-test")
            .expect("cancel should settle cleanly");
        let s4 = runner.snapshot("acp-test").unwrap();
        assert_eq!(s4.status, SessionStatus::Failed);
        assert!(s4
            .events
            .iter()
            .any(|e| matches!(e, StructuredSessionEvent::TurnFailed { .. })));
        let (managed_pid, _, reused) = runner
            .run_acp_turn_with_resident_prompt(
                "acp-test",
                &launch_cmd,
                &cfg("TURN1"),
                SessionOrigin::Managed,
                Some((pid1, "TURN2")),
            )
            .expect("managed turn should start its own resident");
        assert!(!reused);
        assert_ne!(managed_pid, pid1);
        assert_eq!(
            runner.snapshot("acp-test").unwrap().origin,
            SessionOrigin::Managed
        );
        for _ in 0..80 {
            if runner
                .snapshot("acp-test")
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(runner.snapshot("acp-test").unwrap().events.iter().any(
            |event| matches!(event, StructuredSessionEvent::AgentDelta { text } if text == "TURN1_OK")
        ));

        let recovered = AcpPromptConfig {
            resume_session_id: Some("missing-session".to_string()),
            resume_recovery_prompt: Some("TURN2".to_string()),
            ..cfg("native resume prompt")
        };
        let (recovered_pid, _, reused) = runner
            .run_acp_turn("acp-test", &launch_cmd, &recovered)
            .expect("rejected resume should start a fresh session");
        assert!(!reused);
        for _ in 0..80 {
            if runner
                .snapshot("acp-test")
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let snapshot = runner.snapshot("acp-test").unwrap();
        assert_eq!(snapshot.status, SessionStatus::Completed);
        assert!(snapshot.events.iter().any(
            |event| matches!(event, StructuredSessionEvent::AgentDelta { text } if text == "TURN2_OK")
        ));

        let fresh = AcpPromptConfig {
            resume_session_id: Some(String::new()),
            ..cfg("TURN1")
        };
        let (fresh_pid, _, reused) = runner
            .run_acp_turn("acp-test", &launch_cmd, &fresh)
            .expect("explicit fresh start should bypass the resident session");
        assert!(!reused);
        assert_ne!(fresh_pid, recovered_pid);
        runner.kill_session("acp-test").expect("kill cleanup");

        // Probe run_command_with_timeout must drain >64KiB stdout+stderr without deadlock
        let mut probe_cmd = Command::new("python3");
        probe_cmd.args([
            "-c",
            "import sys; sys.stdout.write('X'*131072); sys.stderr.write('Y'*131072)",
        ]);
        let probe_out = AgentToolchainProbe::run_command_with_timeout(
            probe_cmd,
            Duration::from_secs(5),
        )
        .expect("large probe output should not deadlock");
        assert!(probe_out.status.success());
        assert_eq!(probe_out.stdout.len(), 131072);
    }

    #[test]
    fn test_base_event_seq_advances_and_tool_calls_deduplicate_and_acp_survives_prune() {
        let runner = LiveProcessRunner::new();
        let (stdin_tx, _stdin_rx) = mpsc::channel::<String>();
        drop(stdin_tx);

        // 1. Verify base_event_seq increments past MAX_EVENTS_PER_SESSION and ToolCall ids deduplicate
        let child = Command::new("/bin/sh")
            .args(["-c", "sleep 5"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let stdin_arc = Arc::new(Mutex::new(None));
        let proc_arc = Arc::new(Mutex::new(ManagedProcess {
            pid,
            agent: AgentKind::Antigravity,
            origin: SessionOrigin::Direct,
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Completed,
            events: VecDeque::new(),
            raw_lines: VecDeque::new(),
            base_event_seq: 0,
            base_raw_line_seq: 0,
            seen_tool_call_ids: std::collections::HashSet::new(),
            stdin: Arc::clone(&stdin_arc),
            child: Some(child),
            group_terminated: false,
            finished_seq: 1,
            turn_seq: 1,
            acp: Some(AcpRuntimeState {
                cwd: ".".into(),
                harness_mode: HarnessMode::NativeFirst,
                acp_session_id: "acp-live".into(),
                next_rpc_id: 1,
                active_prompt_req_id: None,
                active_prompt_started_at: None,
                cancel_requested: false,
                last_model_id: None,
                last_thought_level: None,
                last_mode: None,
                auto_allow_permissions: false,
                pending_permissions: HashMap::new(),
                pending_sync_rpc: HashMap::new(),
            }),
            codex_children: None,
            codex_resident: None,
            pending_codex_rpc_ids: HashMap::new(),
            change_notifier: Arc::new((Mutex::new(1), Condvar::new())),
            finish_wakeup: None,
            turn_metrics: TurnTracker::start(false, None, None),
            metrics_session: MetricLabel::hashed("test"),
        }));
        {
            let mut g = lock_or_recover(&proc_arc);
            g.push_event(StructuredSessionEvent::ToolCall {
                id: "dup-1".into(),
                tool_name: "run_command".into(),
                input_summary: "ls".into(),
            });
            g.push_event(StructuredSessionEvent::ToolCall {
                id: "dup-1".into(),
                tool_name: "run_command".into(),
                input_summary: "ls".into(),
            });
            assert_eq!(g.events.len(), 1);
            for i in 0..(MAX_EVENTS_PER_SESSION + 5) {
                g.push_event(StructuredSessionEvent::AgentMessage {
                    text: format!("msg-{}", i),
                });
            }
            assert_eq!(g.events.len(), MAX_EVENTS_PER_SESSION);
            assert_eq!(g.base_event_seq, 6);
        }

        // 2. Verify prune_finished_sessions does NOT evict live resident ACP even when >64 finished sessions exist
        let dummy_stdin = Command::new("/bin/sh")
            .args(["-c", "sleep 5"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut dummy_child = dummy_stdin;
        *lock_or_recover(&stdin_arc) = dummy_child.stdin.take();
        {
            let mut map = lock_or_recover(&runner.inner.processes);
            map.insert("live-acp".into(), Arc::clone(&proc_arc));
            for i in 0..70 {
                let p = Arc::new(Mutex::new(ManagedProcess {
                    pid: 10000 + i,
                    agent: AgentKind::Codex,
                    origin: SessionOrigin::Direct,
                    external_session_id: None,
                    system_model: None,
                    status: SessionStatus::Completed,
                    events: VecDeque::new(),
                    raw_lines: VecDeque::new(),
                    base_event_seq: 0,
                    base_raw_line_seq: 0,
                    seen_tool_call_ids: std::collections::HashSet::new(),
                    stdin: Arc::new(Mutex::new(None)),
                    child: None,
                    group_terminated: true,
                    finished_seq: (i + 10) as u64,
                    turn_seq: 1,
                    acp: None,
                    codex_children: None,
                    codex_resident: None,
                    pending_codex_rpc_ids: HashMap::new(),
                    change_notifier: Arc::new((Mutex::new(1), Condvar::new())),
                    finish_wakeup: None,
                    turn_metrics: TurnTracker::start(false, None, None),
                    metrics_session: MetricLabel::hashed("test"),
                }));
                map.insert(format!("done-{}", i), p);
            }
        }
        runner.prune_finished_sessions();
        assert!(runner.snapshot_with_seq("live-acp").is_some());
        assert_eq!(runner.snapshot_with_seq("live-acp").unwrap().base_event_seq, 6);

        LiveProcessRunner::terminate_managed_process(&proc_arc);
        let _ = dummy_child.kill();
        let _ = dummy_child.wait();
    }

    #[test]
    fn test_snapshot_delta_since_and_wait_for_session_change() {
        let runner = LiveProcessRunner::new();
        let proc_arc = Arc::new(Mutex::new(ManagedProcess {
            pid: 99999,
            agent: AgentKind::ClaudeCode,
            origin: SessionOrigin::Direct,
            external_session_id: Some("ext-1".into()),
            system_model: Some("claude-sonnet-4".into()),
            status: SessionStatus::Running,
            events: VecDeque::new(),
            raw_lines: VecDeque::new(),
            base_event_seq: 0,
            base_raw_line_seq: 0,
            seen_tool_call_ids: std::collections::HashSet::new(),
            stdin: Arc::new(Mutex::new(None)),
            child: None,
            group_terminated: true,
            finished_seq: 0,
            turn_seq: 1,
            acp: None,
            codex_children: None,
            codex_resident: None,
            pending_codex_rpc_ids: HashMap::new(),
            change_notifier: Arc::new((Mutex::new(1), Condvar::new())),
            finish_wakeup: None,
            turn_metrics: TurnTracker::start(false, None, None),
            metrics_session: MetricLabel::hashed("test"),
        }));
        {
            let mut map = lock_or_recover(&runner.inner.processes);
            map.insert("delta-sess".into(), Arc::clone(&proc_arc));
        }
        {
            let mut g = lock_or_recover(&proc_arc);
            g.push_event(StructuredSessionEvent::AgentMessage { text: "one".into() });
            g.push_event(StructuredSessionEvent::AgentMessage { text: "two".into() });
        }

        let (status, pid, ext_id, next_seq, evts, _) =
            runner.snapshot_delta_since("delta-sess", 1).unwrap();
        assert_eq!(status, SessionStatus::Running);
        assert_eq!(pid, Some(99999));
        assert_eq!(ext_id.as_deref(), Some("ext-1"));
        assert_eq!(next_seq, 2);
        assert_eq!(evts.len(), 1);
        assert!(matches!(&evts[0], StructuredSessionEvent::AgentMessage { text } if text == "two"));

        let snap = runner.snapshot("delta-sess").unwrap();
        assert_eq!(snap.system_model.as_deref(), Some("claude-sonnet-4"));

        // Verify wait_for_session_change wakes immediately when a new event is pushed
        let proc_bg = Arc::clone(&proc_arc);
        let gen_before = {
            let g = lock_or_recover(&proc_arc);
            let x = *lock_or_recover(&g.change_notifier.0);
            x
        };
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            let mut g = lock_or_recover(&proc_bg);
            g.push_event(StructuredSessionEvent::AgentMessage { text: "three".into() });
        });
        let gen_after = runner.wait_for_session_change(
            "delta-sess",
            gen_before,
            Duration::from_millis(1000),
        );
        handle.join().unwrap();
        assert!(gen_after > gen_before);
    }

    #[test]
    fn test_push_event_skips_consecutive_duplicate_agent_message() {
        let mut proc_state = ManagedProcess {
            pid: 1,
            agent: AgentKind::ClaudeCode,
            origin: SessionOrigin::Direct,
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Running,
            events: VecDeque::new(),
            raw_lines: VecDeque::new(),
            base_event_seq: 0,
            base_raw_line_seq: 0,
            seen_tool_call_ids: std::collections::HashSet::new(),
            stdin: Arc::new(Mutex::new(None)),
            child: None,
            group_terminated: true,
            finished_seq: 0,
            turn_seq: 1,
            acp: None,
            codex_children: None,
            codex_resident: None,
            pending_codex_rpc_ids: HashMap::new(),
            change_notifier: Arc::new((Mutex::new(0), Condvar::new())),
            finish_wakeup: None,
            turn_metrics: TurnTracker::start(false, None, None),
            metrics_session: MetricLabel::hashed("test"),
        };
        proc_state.push_event(StructuredSessionEvent::AgentMessage { text: "Hello".into() });
        proc_state.push_event(StructuredSessionEvent::AgentMessage { text: "Hello ".into() });
        proc_state.push_event(StructuredSessionEvent::ToolCall {
            id: "t1".into(),
            tool_name: "bash".into(),
            input_summary: "ls".into(),
        });
        proc_state.push_event(StructuredSessionEvent::AgentMessage { text: "Hello".into() });

        let msgs: Vec<&str> = proc_state
            .events
            .iter()
            .filter_map(|e| match e {
                StructuredSessionEvent::AgentMessage { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(msgs, vec!["Hello", "Hello"]);
    }

    #[test]
    fn test_read_bounded_line_truncation_does_not_leak_partial_json_into_agent_message() {
        let oversized_json = format!("{{\"type\":\"assistant\",\"text\":\"{}\"}}\n", "a".repeat(MAX_STREAM_LINE_BYTES + 128));
        let mut reader = BufReader::new(oversized_json.as_bytes());
        let mut buf = Vec::new();
        let total = read_bounded_line(&mut reader, &mut buf, MAX_STREAM_LINE_BYTES).unwrap();
        assert!(total > MAX_STREAM_LINE_BYTES);
        assert_eq!(buf.len(), MAX_STREAM_LINE_BYTES);

        // Verify spawning a real process emitting an oversized JSON line does NOT emit AgentMessage
        let runner = LiveProcessRunner::new();
        let cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                format!(
                    "printf '{{\"type\":\"assistant\",\"text\":\"%*s\"}}\\n' {} ''",
                    MAX_STREAM_LINE_BYTES + 64
                ),
            ],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };
        runner
            .spawn_session_process_with_stdin_mode("trunc-sess", AgentKind::ClaudeCode, &cmd, &[], false)
            .unwrap();
        let snap = wait_for_snapshot(&runner, "trunc-sess", |s| {
            matches!(s.status, SessionStatus::Completed | SessionStatus::Failed)
        });
        assert!(snap.turn_seq >= 1);
        assert!(
            !snap
                .events
                .iter()
                .any(|e| matches!(e, StructuredSessionEvent::AgentMessage { .. })),
            "truncated JSON fragment must not leak into AgentMessage"
        );
        assert!(
            snap.raw_lines
                .iter()
                .any(|l| l.contains("[truncated stdout line:")),
            "expected truncated diagnostic note in raw_lines"
        );
    }

    #[test]
    fn test_turn_seq_increments_across_respawns() {
        let runner = LiveProcessRunner::new();
        let cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "echo hello".to_string()],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };
        runner
            .spawn_session_process_with_stdin_mode("seq-sess", AgentKind::ClaudeCode, &cmd, &[], false)
            .unwrap();
        let snap1 = wait_for_snapshot(&runner, "seq-sess", |s| {
            matches!(s.status, SessionStatus::Completed | SessionStatus::Failed)
        });
        runner
            .spawn_session_process_with_stdin_mode("seq-sess", AgentKind::ClaudeCode, &cmd, &[], false)
            .unwrap();
        let snap2 = wait_for_snapshot(&runner, "seq-sess", |s| {
            matches!(s.status, SessionStatus::Completed | SessionStatus::Failed)
        });
        assert!(snap2.turn_seq > snap1.turn_seq);
    }

    #[test]
    fn test_codex_app_server_handshake_approval_and_decline() {
        let runner = LiveProcessRunner::new();
        let mut plan = CodexAdapter::build_launch_plan_with_options(
            ".",
            "Run tests and edit",
            &crate::adapters::SessionLaunchOptions {
                approval_mode: Some("ask_permission"),
                ..Default::default()
            },
        );
        let CodexLaunchPlan::AppServer(ref mut launch) = plan else {
            panic!("expected AppServer plan for ask_permission");
        };
        launch.command = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"read init_line
case "$init_line" in *'"method":"initialize"'*) ;; *) echo '{"type":"error","message":"missing initialize"}'; exit 1;; esac
echo '{"id":1,"result":{"userAgent":"codex/0.163.0"}}'
read inited_line
case "$inited_line" in *'"method":"initialized"'*) ;; *) echo '{"type":"error","message":"missing initialized"}'; exit 1;; esac
read thread_line
case "$thread_line" in *'"method":"thread/start"'*) ;; *) echo '{"type":"error","message":"missing thread/start"}'; exit 1;; esac
echo '{"id":2,"result":{"thread":{"id":"thr-hs-1"}}}'
read turn_line
case "$turn_line" in *'"method":"turn/start"'*'"threadId":"thr-hs-1"'*) ;; *) echo '{"type":"error","message":"missing turn/start with threadId"}'; exit 1;; esac
echo '{"id":101,"method":"item/commandExecution/requestApproval","params":{"threadId":"thr-hs-1","turnId":"turn-1","itemId":"cmd-1","kind":"command","command":"cargo test","reason":"Verify"}}'
read apr1
case "$apr1" in *'"id":101'*'"decision":"accept"'*) ;; *) echo '{"type":"error","message":"bad apr1"}'; exit 1;; esac
echo '{"id":102,"method":"item/fileChange/requestApproval","params":{"threadId":"thr-hs-1","turnId":"turn-1","itemId":"fc-1","reason":"Write file"}}'
read apr2
case "$apr2" in *'"id":102'*'"decision":"decline"'*) ;; *) echo '{"type":"error","message":"bad apr2"}'; exit 1;; esac
echo '{"method":"item/completed","params":{"threadId":"thr-hs-1","turnId":"turn-1","completedAtMs":1,"item":{"type":"agentMessage","id":"m1","text":"Done with approvals."}}}'
echo '{"method":"turn/completed","params":{"threadId":"thr-hs-1","turn":{"id":"turn-1","status":"completed","durationMs":42}}}'
cat >/dev/null"#
                    .to_string(),
            ],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };

        runner
            .spawn_codex_launch_plan("sess-codex-hs", &plan, SessionOrigin::Direct, &[])
            .expect("spawn codex app-server handshake");

        let awaiting1 = wait_for_snapshot(&runner, "sess-codex-hs", |s| {
            s.status == SessionStatus::AwaitingApproval
                && s.events.iter().any(|e| {
                    matches!(
                        e,
                        StructuredSessionEvent::ApprovalRequest { request_id, resolved: false, .. }
                        if request_id == "101"
                    )
                })
        });
        assert_eq!(awaiting1.external_session_id.as_deref(), Some("thr-hs-1"));

        runner
            .respond_approval("sess-codex-hs", "101", true, false)
            .expect("approve 101");

        let _awaiting2 = wait_for_snapshot(&runner, "sess-codex-hs", |s| {
            s.status == SessionStatus::AwaitingApproval
                && s.events.iter().any(|e| {
                    matches!(
                        e,
                        StructuredSessionEvent::ApprovalRequest { request_id, resolved: false, .. }
                        if request_id == "102"
                    )
                })
        });

        runner
            .respond_approval("sess-codex-hs", "102", false, false)
            .expect("decline 102");

        let completed = wait_for_snapshot(&runner, "sess-codex-hs", |s| {
            matches!(s.status, SessionStatus::Completed | SessionStatus::Failed)
        });
        assert_eq!(completed.status, SessionStatus::Completed, "raw={:?}", completed.raw_lines);
        assert!(completed.events.iter().any(|e| matches!(
            e,
            StructuredSessionEvent::AgentMessage { text } if text == "Done with approvals."
        )));
    }

    #[test]
    fn test_codex_approval_retry_preserves_rpc_id_on_stdin_failure() {
        let runner = LiveProcessRunner::new();
        let cmd = AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"id":303,"method":"item/commandExecution/requestApproval","params":{"command":"cargo test"}}'
read reply
case "$reply" in *'"id":303'*'"decision":"accept"'*) ;; *) echo '{"type":"error","message":"lost rpc id on retry"}'; exit 1;; esac
echo '{"method":"turn/completed","params":{"turn":{"id":"t1","status":"completed","durationMs":5}}}'
cat >/dev/null"#
                    .to_string(),
            ],
            cwd: ".".to_string(),
            mode: SessionMode::StructuredStream,
        };
        runner
            .spawn_session_process("sess-codex-retry", AgentKind::Codex, &cmd, &[])
            .unwrap();

        let _awaiting = wait_for_snapshot(&runner, "sess-codex-retry", |s| {
            s.status == SessionStatus::AwaitingApproval
        });

        // Simulate transient stdin unavailability.
        let saved_stdin = {
            let map = lock_or_recover(&runner.inner.processes);
            let proc_arc = map.get("sess-codex-retry").unwrap().clone();
            let guard = lock_or_recover(&proc_arc);
            let mut stdin_guard = lock_or_recover(&guard.stdin);
            stdin_guard.take()
        };
        let err = runner
            .respond_approval("sess-codex-retry", "303", true, false)
            .expect_err("closed stdin should fail");
        assert!(err.contains("stdin"));

        // Restore stdin and retry: RPC id 303 must still be preserved!
        {
            let map = lock_or_recover(&runner.inner.processes);
            let proc_arc = map.get("sess-codex-retry").unwrap().clone();
            let guard = lock_or_recover(&proc_arc);
            *lock_or_recover(&guard.stdin) = saved_stdin;
        }
        runner
            .respond_approval("sess-codex-retry", "303", true, false)
            .expect("retry after stdin restore should succeed with rpc id 303");

        let done = wait_for_snapshot(&runner, "sess-codex-retry", |s| {
            matches!(s.status, SessionStatus::Completed | SessionStatus::Failed)
        });
        assert_eq!(done.status, SessionStatus::Completed, "raw={:?}", done.raw_lines);
    }
}
