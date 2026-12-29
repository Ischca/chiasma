use crate::provider_accounts::{
    self as accounts, AccountEnv, AccountKind, AccountRecord, DefaultDirs,
};
use crate::provider_accounts_api::{assemble_provider_status, AccountProbe, ProviderAccountsInfo};
use crate::DesktopAppState;
use chiasma_agent_core::provider::Provider;
use agent_kanban_core::{
    json::JsonValue as J,
    lock_or_recover,
    runner::ToolchainStatus,
};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime},
};

#[derive(Debug, Clone)]
pub struct ProviderAuthQuotaStatus {
    pub id: String,
    pub display_name: String,
    pub available: bool,
    pub logged_in: bool,
    pub auth_method: String,
    pub account_email: Option<String>,
    pub plan_label: Option<String>,
    pub remaining_percent: Option<u32>,
    pub used_percent: Option<u32>,
    pub quota_window_label: Option<String>,
    pub resets_at_epoch: Option<u64>,
    pub secondary_remaining_percent: Option<u32>,
    pub secondary_window_label: Option<String>,
    pub usage_summary: String,
    pub login_command_hint: String,
    pub cooldown_until_epoch: Option<u64>,
    pub cooldown_reason: Option<String>,
    pub exhausted_models: Vec<String>,
    pub status_level: String,
    /// アクティブなアカウントと、登録済みアカウントの一覧。
    pub accounts_info: ProviderAccountsInfo,
}

impl ProviderAuthQuotaStatus {
    pub fn json(&self) -> J {
        let opt_str = |v: &Option<String>| -> J {
            v.as_ref().map(|s| J::Str(s.clone())).unwrap_or(J::Null)
        };
        let opt_u64 = |v: Option<u64>| -> J {
            v.map(|n| J::Number(n as f64)).unwrap_or(J::Null)
        };
        let opt_u32 = |v: Option<u32>| -> J {
            v.map(|n| J::Number(n as f64)).unwrap_or(J::Null)
        };
        J::Object(
            vec![
                ("id", J::Str(self.id.clone())),
                ("display_name", J::Str(self.display_name.clone())),
                ("available", J::Bool(self.available)),
                ("logged_in", J::Bool(self.logged_in)),
                ("auth_method", J::Str(self.auth_method.clone())),
                ("account_email", opt_str(&self.account_email)),
                ("plan_label", opt_str(&self.plan_label)),
                ("remaining_percent", opt_u32(self.remaining_percent)),
                ("used_percent", opt_u32(self.used_percent)),
                ("quota_window_label", opt_str(&self.quota_window_label)),
                ("resets_at_epoch", opt_u64(self.resets_at_epoch)),
                (
                    "secondary_remaining_percent",
                    opt_u32(self.secondary_remaining_percent),
                ),
                (
                    "secondary_window_label",
                    opt_str(&self.secondary_window_label),
                ),
                ("usage_summary", J::Str(self.usage_summary.clone())),
                (
                    "login_command_hint",
                    J::Str(self.login_command_hint.clone()),
                ),
                ("cooldown_until_epoch", opt_u64(self.cooldown_until_epoch)),
                ("cooldown_reason", opt_str(&self.cooldown_reason)),
                (
                    "exhausted_models",
                    J::Array(
                        self.exhausted_models
                            .iter()
                            .map(|m| J::Str(m.clone()))
                            .collect(),
                    ),
                ),
                ("status_level", J::Str(self.status_level.clone())),
                (
                    "active_account_id",
                    J::Str(self.accounts_info.active_account_id.clone()),
                ),
                (
                    "multi_account_supported",
                    J::Bool(self.accounts_info.multi_account_supported),
                ),
                (
                    "multi_account_unsupported_reason",
                    opt_str(&self.accounts_info.multi_account_unsupported_reason),
                ),
                (
                    "accounts",
                    J::Array(
                        self.accounts_info
                            .accounts
                            .iter()
                            .map(crate::provider_accounts_api::AccountView::json)
                            .collect(),
                    ),
                ),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        )
    }
}

pub fn providers_to_json_string(items: &[ProviderAuthQuotaStatus]) -> String {
    J::Array(items.iter().map(ProviderAuthQuotaStatus::json).collect()).to_json_string()
}

pub const CODEX_LOGIN_COMMAND: &str = "codex login";
pub const CLAUDE_LOGIN_COMMAND: &str = "claude auth login";
pub const ANTIGRAVITY_LOGIN_COMMAND: &str = "agy";

/// Maps a provider id to its fixed login command, so the frontend never sends a shell string.
#[must_use]
pub fn login_command_for_agent(agent: &str) -> Option<&'static str> {
    Some(match Provider::from_key(agent)? {
        Provider::Codex => CODEX_LOGIN_COMMAND,
        Provider::ClaudeCode => CLAUDE_LOGIN_COMMAND,
        Provider::Antigravity => ANTIGRAVITY_LOGIN_COMMAND,
    })
}

fn applescript_string_literal(raw: &str) -> String {
    format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
}

fn build_terminal_login_script(command: &str) -> String {
    format!(
        "tell application \"Terminal\"\n  activate\n  do script {}\nend tell",
        applescript_string_literal(command)
    )
}

/// Opens Terminal.app and runs the account's login command there (macOS only).
/// `account_id` が `None` ならアクティブなアカウントを使う。
///
/// # Errors
/// Returns an error for an unknown agent id or account, or when `osascript` cannot open Terminal.app.
pub fn launch_login_in_external_terminal(
    chiasma_home: &Path,
    agent: &str,
    account_id: Option<&str>,
) -> Result<String, String> {
    let id = account_id
        .map(str::to_string)
        .unwrap_or_else(|| accounts::active_account_id(chiasma_home, agent));
    let command = accounts::login_command(chiasma_home, &DefaultDirs::detect(), agent, &id)?;
    let output = Command::new("osascript")
        .args(["-e", &build_terminal_login_script(&command)])
        .output()
        .map_err(|e| format!("外部ターミナルを起動できませんでした: {e}"))?;
    if output.status.success() {
        return Ok(command);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(if stderr.is_empty() {
        "外部ターミナルを起動できませんでした".to_string()
    } else {
        stderr
    })
}

fn format_window_mins(mins: u64) -> String {
    match mins {
        10080 => "7日間枠".to_string(),
        1440 => "24時間枠".to_string(),
        300 => "5時間枠".to_string(),
        60 => "1時間枠".to_string(),
        m if m > 0 && m % 1440 == 0 => format!("{}日間枠", m / 1440),
        m if m > 0 && m % 60 == 0 => format!("{}時間枠", m / 60),
        m if m > 0 => format!("{}分枠", m),
        _ => "利用枠".to_string(),
    }
}

fn format_codex_plan(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "prolite" => "ChatGPT Pro Lite".to_string(),
        "pro" => "ChatGPT Pro".to_string(),
        "plus" => "ChatGPT Plus".to_string(),
        "team" => "ChatGPT Team".to_string(),
        "enterprise" => "ChatGPT Enterprise".to_string(),
        "free" => "ChatGPT Free".to_string(),
        other if !other.is_empty() => format!("ChatGPT {}", other),
        _ => "ChatGPT".to_string(),
    }
}

fn format_claude_tier(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(match trimmed.to_ascii_lowercase().as_str() {
        "default_claude_max_5x" => "Claude Max 5x".to_string(),
        "default_claude_max_20x" => "Claude Max 20x".to_string(),
        "default_claude_pro" => "Claude Pro".to_string(),
        "team_tier_1" => "Claude Team".to_string(),
        _ if trimmed.contains("max_20x") => "Claude Max 20x".to_string(),
        _ if trimmed.contains("max_5x") => "Claude Max 5x".to_string(),
        _ if trimmed.contains("max") => "Claude Max".to_string(),
        _ if trimmed.contains("pro") => "Claude Pro".to_string(),
        _ => trimmed.to_string(),
    })
}

fn run_cmd_capture_with_env_timeout(
    program: &str,
    args: &[&str],
    extra_env: &[(&str, &str)],
    timeout: Duration,
) -> Option<(bool, String, String)> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    match agent_kanban_core::run_command_bounded(cmd, timeout, 512 * 1024) {
        Ok(out) => Some((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )),
        Err(err_msg) if err_msg.contains("タイムアウト") => {
            Some((false, String::new(), String::from("timed out")))
        }
        Err(_) => None,
    }
}

fn env_refs(env: &[(String, String)]) -> Vec<(&str, &str)> {
    env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

fn run_jsonrpc_probe(
    program: &str,
    args: &[&str],
    cwd: Option<&str>,
    env: &[(String, String)],
    requests: &[&str],
    stop_id: u64,
    timeout: Duration,
) -> Vec<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    if let Some(dir) = cwd.filter(|d| Path::new(d).is_dir()) {
        cmd.current_dir(dir);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    };

    let (tx, rx) = mpsc::channel::<String>();
    let _reader = thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim().to_string();
            if !trimmed.is_empty() && tx.send(trimmed).is_err() {
                break;
            }
        }
    });

    for req in requests {
        if writeln!(stdin, "{}", req).is_err() {
            break;
        }
    }
    let _ = stdin.flush();

    let mut collected = Vec::new();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(line) => {
                let done = J::parse(&line)
                    .ok()
                    .and_then(|v| v.get("id").and_then(J::as_u64))
                    .map(|id| id == stop_id)
                    .unwrap_or(false);
                collected.push(line);
                if done {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    collected
}

fn parse_codex_rpc_lines(lines: &[String]) -> (Option<J>, Option<J>) {
    let mut account_res = None;
    let mut rate_res = None;
    for line in lines {
        let Ok(v) = J::parse(line) else { continue };
        let Some(id) = v.get("id").and_then(J::as_u64) else {
            continue;
        };
        if id == 2 {
            account_res = v.get("result").cloned();
        } else if id == 3 {
            rate_res = v.get("result").cloned();
        }
    }
    (account_res, rate_res)
}

fn build_codex_status_from_rpc(
    available: bool,
    account_res: Option<&J>,
    rate_res: Option<&J>,
    login_fallback_text: Option<&str>,
) -> ProviderAuthQuotaStatus {
    let acct = account_res.and_then(|r| r.get("account"));
    let auth_type = acct
        .and_then(|a| a.get("type"))
        .and_then(J::as_str)
        .unwrap_or("");
    let email = acct
        .and_then(|a| a.get("email"))
        .and_then(J::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string());
    let plan_raw = acct
        .and_then(|a| a.get("planType"))
        .and_then(J::as_str)
        .or_else(|| {
            rate_res
                .and_then(|r| r.get("rateLimits"))
                .and_then(|rl| rl.get("planType"))
                .and_then(J::as_str)
        })
        .unwrap_or("");
    let plan_label = if !plan_raw.is_empty() {
        Some(format_codex_plan(plan_raw))
    } else if auth_type == "chatgpt" {
        Some("ChatGPT".to_string())
    } else {
        None
    };

    let primary = rate_res
        .and_then(|r| r.get("rateLimits"))
        .and_then(|rl| rl.get("primary"));
    let used_percent = primary
        .and_then(|p| p.get("usedPercent"))
        .and_then(J::as_u64)
        .map(|u| (u as u32).min(100));
    let remaining_percent = used_percent.map(|u| 100u32.saturating_sub(u));
    let quota_window_label = primary
        .and_then(|p| p.get("windowDurationMins"))
        .and_then(J::as_u64)
        .map(format_window_mins);
    let resets_at_epoch = primary
        .and_then(|p| p.get("resetsAt"))
        .and_then(J::as_u64);

    let secondary = rate_res
        .and_then(|r| r.get("rateLimits"))
        .and_then(|rl| rl.get("secondary"));
    let secondary_remaining_percent = secondary
        .and_then(|s| s.get("usedPercent"))
        .and_then(J::as_u64)
        .map(|u| 100u32.saturating_sub((u as u32).min(100)));
    let secondary_window_label = secondary
        .and_then(|s| s.get("windowDurationMins"))
        .and_then(J::as_u64)
        .map(format_window_mins);

    let fallback_logged_in = login_fallback_text
        .map(|t| t.contains("Logged in"))
        .unwrap_or(false);
    let logged_in = available && (!auth_type.is_empty() || fallback_logged_in);

    let usage_summary = if !available {
        "CLI未検出 (`codex` をインストールしてください)".to_string()
    } else if !logged_in {
        "未ログイン (`codex login` を実行)".to_string()
    } else {
        let mut parts = Vec::new();
        if let Some(rem) = remaining_percent {
            let win = quota_window_label.as_deref().unwrap_or("利用枠");
            parts.push(format!("残り {}% ({})", rem, win));
        } else if let Some(ref p) = plan_label {
            parts.push(format!("{} · ログイン済", p));
        } else {
            parts.push("ログイン済".to_string());
        }
        if let Some(sec_rem) = secondary_remaining_percent {
            let sec_win = secondary_window_label.as_deref().unwrap_or("サブ枠");
            parts.push(format!("{}残り {}%", sec_win, sec_rem));
        }
        parts.join(" · ")
    };

    ProviderAuthQuotaStatus {
        id: "codex".to_string(),
        display_name: "OpenAI Codex".to_string(),
        available,
        logged_in,
        auth_method: if auth_type.is_empty() {
            if logged_in {
                "chatgpt".to_string()
            } else {
                "none".to_string()
            }
        } else {
            auth_type.to_string()
        },
        account_email: email,
        plan_label,
        remaining_percent,
        used_percent,
        quota_window_label,
        resets_at_epoch,
        secondary_remaining_percent,
        secondary_window_label,
        usage_summary,
        login_command_hint: CODEX_LOGIN_COMMAND.to_string(),
        cooldown_until_epoch: None,
        cooldown_reason: None,
        exhausted_models: Vec::new(),
        status_level: if !logged_in {
            "auth_required".to_string()
        } else if remaining_percent.is_some_and(|p| p <= 15) {
            "low".to_string()
        } else {
            "healthy".to_string()
        },
        accounts_info: ProviderAccountsInfo::default(),
    }
}

fn probe_codex(tc: Option<&ToolchainStatus>, acct: &AccountEnv) -> ProviderAuthQuotaStatus {
    let available = tc.map(|t| t.available).unwrap_or(false);
    let Some(bin) = tc.and_then(|t| t.binary_path.as_deref()).filter(|_| available) else {
        return build_codex_status_from_rpc(false, None, None, None);
    };

    let lines = run_jsonrpc_probe(
        bin,
        &["app-server", "--stdio"],
        None,
        &acct.env,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"chiasma","version":"0.1.0"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"account/read","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"account/rateLimits/read","params":{}}"#,
        ],
        3,
        Duration::from_millis(3500),
    );
    let (acct_res, rate_res) = parse_codex_rpc_lines(&lines);
    let fallback = if acct_res.is_none() {
        let env = env_refs(&acct.env);
        run_cmd_capture_with_env_timeout(bin, &["login", "status"], &env, Duration::from_millis(2000))
            .map(|(_, o, e)| format!("{}{}", o, e))
    } else {
        None
    };
    build_codex_status_from_rpc(
        available,
        acct_res.as_ref(),
        rate_res.as_ref(),
        fallback.as_deref(),
    )
}

fn count_recent_claude_sessions(home: &str) -> usize {
    if home.is_empty() {
        return 0;
    }
    let projects_dir = Path::new(home).join(".claude").join("projects");
    let Ok(entries) = fs::read_dir(projects_dir) else {
        return 0;
    };
    let now = SystemTime::now();
    let window = Duration::from_secs(5 * 3600);
    let mut count = 0usize;
    for proj in entries.flatten() {
        let p = proj.path();
        if !p.is_dir() {
            continue;
        }
        let Ok(files) = fs::read_dir(p) else {
            continue;
        };
        for file in files.flatten() {
            let fp = file.path();
            if fp.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if let Ok(meta) = file.metadata() {
                if let Ok(modified) = meta.modified() {
                    if now
                        .duration_since(modified)
                        .map(|d| d <= window)
                        .unwrap_or(false)
                    {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

fn build_claude_status_from_json(
    available: bool,
    auth_json: Option<&J>,
    claude_cfg_json: Option<&J>,
    recent_5h_sessions: usize,
) -> ProviderAuthQuotaStatus {
    let logged_in = available
        && auth_json
            .and_then(|v| v.get("loggedIn"))
            .and_then(J::as_bool)
            .unwrap_or(false);
    let auth_method = auth_json
        .and_then(|v| v.get("authMethod"))
        .and_then(J::as_str)
        .unwrap_or("none")
        .to_string();
    let oauth_acct = claude_cfg_json.and_then(|v| v.get("oauthAccount"));
    let account_email = auth_json
        .and_then(|v| v.get("email"))
        .and_then(J::as_str)
        .or_else(|| oauth_acct.and_then(|a| a.get("emailAddress")).and_then(J::as_str))
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string());

    let org_name = oauth_acct
        .and_then(|a| a.get("organizationName"))
        .and_then(J::as_str)
        .or_else(|| {
            auth_json
                .and_then(|v| v.get("orgName"))
                .and_then(J::as_str)
        })
        .filter(|s| !s.trim().is_empty());
    let rate_tier = oauth_acct
        .and_then(|a| a.get("userRateLimitTier"))
        .and_then(J::as_str)
        .and_then(format_claude_tier)
        .or_else(|| {
            oauth_acct
                .and_then(|a| a.get("seatTier"))
                .and_then(J::as_str)
                .and_then(format_claude_tier)
        });
    let plan_label = match (rate_tier, org_name) {
        (Some(tier), Some(org)) => Some(format!("{} ({})", tier, org)),
        (Some(tier), None) => Some(tier),
        (None, Some(org)) => Some(org.to_string()),
        (None, None) => None,
    };

    let usage_summary = if !available {
        "CLI未検出 (`claude` をインストールしてください)".to_string()
    } else if !logged_in {
        if let Some(ref p) = plan_label {
            format!("未ログイン ({}) · 再認証が必要", p)
        } else {
            "未ログイン (`claude auth login` が必要)".to_string()
        }
    } else {
        let base = plan_label.as_deref().unwrap_or("Claude OAuth");
        if recent_5h_sessions > 0 {
            format!("{} · 直近5h稼働 {}件", base, recent_5h_sessions)
        } else {
            format!("{} · ログイン済", base)
        }
    };

    ProviderAuthQuotaStatus {
        id: "claude_code".to_string(),
        display_name: "Anthropic Claude Code".to_string(),
        available,
        logged_in,
        auth_method,
        account_email,
        plan_label,
        remaining_percent: None,
        used_percent: None,
        quota_window_label: Some("直近5hローカル稼働".to_string()),
        resets_at_epoch: None,
        secondary_remaining_percent: None,
        secondary_window_label: None,
        usage_summary,
        login_command_hint: CLAUDE_LOGIN_COMMAND.to_string(),
        cooldown_until_epoch: None,
        cooldown_reason: None,
        exhausted_models: Vec::new(),
        status_level: if !logged_in {
            "auth_required".to_string()
        } else {
            "healthy".to_string()
        },        accounts_info: ProviderAccountsInfo::default(),
    }
}

fn parse_claude_auth_output(out: &str, err: &str) -> Option<J> {
    let combined = if out.trim().starts_with('{') {
        out
    } else {
        err
    };
    J::parse(combined.trim()).ok()
}

fn select_newer_claude_cfg(candidates: Vec<J>) -> Option<J> {
    candidates.into_iter().max_by_key(|cfg| {
        let oa = cfg.get("oauthAccount");
        let has_acct = u64::from(oa.is_some());
        let fetched_at = oa
            .and_then(|a| a.get("profileFetchedAt"))
            .and_then(J::as_u64)
            .unwrap_or(0);
        (has_acct, fetched_at)
    })
}

/// 設定ファイル（`.claude.json`）を読む。`include_fallbacks` が偽（管理アカウント）の場合は、
/// 他アカウントの情報が混ざらないよう `preferred_config_dir` のものだけを読む。
fn load_best_claude_oauth_cfg(
    home: &str,
    preferred_config_dir: Option<&Path>,
    include_fallbacks: bool,
) -> Option<J> {
    let mut paths = Vec::new();
    if let Some(dir) = preferred_config_dir {
        paths.push(dir.join(".claude.json"));
    }
    if include_fallbacks && !home.is_empty() {
        let home_path = Path::new(home);
        paths.push(home_path.join(".claude").join(".claude.json"));
        paths.push(home_path.join(".claude.json"));
    }

    let mut parsed = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for p in paths {
        if !seen.insert(p.clone()) {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(v) = J::parse(&raw) {
                parsed.push(v);
            }
        }
    }
    select_newer_claude_cfg(parsed)
}

/// 起動と同じ環境変数（`acct`）で `claude auth status` を確認する。
fn probe_claude(
    tc: Option<&ToolchainStatus>,
    acct: &AccountEnv,
    is_default: bool,
) -> ProviderAuthQuotaStatus {
    let available = tc.map(|t| t.available).unwrap_or(false);
    let home = agent_kanban_core::env_config::home_dir().unwrap_or_default();
    let recent = count_recent_claude_sessions(&home);
    let cfg_json = load_best_claude_oauth_cfg(&home, acct.config_dir.as_deref(), is_default);

    let Some(bin) = tc.and_then(|t| t.binary_path.as_deref()).filter(|_| available) else {
        return build_claude_status_from_json(false, None, cfg_json.as_ref(), recent);
    };
    let env = env_refs(&acct.env);
    let auth_json = run_cmd_capture_with_env_timeout(
        bin,
        &["auth", "status"],
        &env,
        Duration::from_millis(2500),
    )
    .and_then(|(_, out, err)| parse_claude_auth_output(&out, &err));
    build_claude_status_from_json(available, auth_json.as_ref(), cfg_json.as_ref(), recent)
}

fn build_antigravity_status_from_acp(
    available: bool,
    supports_acp: bool,
    session_new_res: Option<&J>,
) -> ProviderAuthQuotaStatus {
    let model_count = session_new_res
        .and_then(|r| r.pointer("/models/availableModels"))
        .and_then(J::as_array)
        .map(|arr| arr.len())
        .unwrap_or(0);
    let tier_name = session_new_res
        .and_then(|r| r.pointer("/_meta/antigravity/tier/name"))
        .and_then(J::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string());
    let logged_in = available && (model_count > 0 || !supports_acp);
    let usage_summary = if !available {
        "CLI未検出 (`agy` をインストールしてください)".to_string()
    } else if !supports_acp {
        "Antigravity IDE 検出済 (IDEブリッジ)".to_string()
    } else if !logged_in {
        "未ログイン (`agy` で Google 認証)".to_string()
    } else {
        format!(
            "{} · {}モデル利用可 (ACP)",
            tier_name.as_deref().unwrap_or("Googleアカウント"),
            model_count
        )
    };

    ProviderAuthQuotaStatus {
        id: "antigravity".to_string(),
        display_name: "Google Antigravity".to_string(),
        available,
        logged_in,
        auth_method: if supports_acp {
            if logged_in {
                "google_oauth_acp".to_string()
            } else {
                "none".to_string()
            }
        } else {
            "ide_bridge".to_string()
        },
        account_email: None,
        plan_label: tier_name,
        remaining_percent: None,
        used_percent: None,
        quota_window_label: Some("ACP モデル提供枠".to_string()),
        resets_at_epoch: None,
        secondary_remaining_percent: None,
        secondary_window_label: None,
        usage_summary,
        login_command_hint: ANTIGRAVITY_LOGIN_COMMAND.to_string(),
        cooldown_until_epoch: None,
        cooldown_reason: None,
        exhausted_models: Vec::new(),
        status_level: if !logged_in {
            "auth_required".to_string()
        } else {
            "healthy".to_string()
        },        accounts_info: ProviderAccountsInfo::default(),
    }
}

pub fn merge_cooldowns_into_statuses(
    mut statuses: Vec<ProviderAuthQuotaStatus>,
    cooldowns: &std::collections::BTreeMap<String, crate::ModelCooldownEntry>,
    active_accounts: &std::collections::BTreeMap<String, String>,
    now_epoch: u64,
) -> Vec<ProviderAuthQuotaStatus> {
    for status in &mut statuses {
        // これから使うアカウント（アクティブ）の分だけを反映する。
        let active = active_accounts
            .get(&status.id)
            .map_or(crate::provider_accounts::DEFAULT_ACCOUNT_ID, String::as_str);
        let mut max_until: Option<u64> = None;
        let mut provider_wide_until: Option<u64> = None;
        let mut reason: Option<String> = None;
        let mut exhausted: Vec<String> = Vec::new();
        for entry in cooldowns.values() {
            if entry.until_epoch <= now_epoch
                || entry.agent != status.id
                || entry.account_id != active
            {
                continue;
            }
            if max_until.is_none_or(|cur| entry.until_epoch > cur) {
                max_until = Some(entry.until_epoch);
                reason = Some(entry.reason.clone());
            }
            if !entry.model_scoped || entry.model.trim().is_empty() {
                if provider_wide_until.is_none_or(|cur| entry.until_epoch > cur) {
                    provider_wide_until = Some(entry.until_epoch);
                }
            } else if !exhausted.contains(&entry.model) {
                exhausted.push(entry.model.clone());
            }
        }
        status.cooldown_until_epoch = max_until;
        status.cooldown_reason = reason;
        status.exhausted_models = exhausted;
        status.status_level = if !status.logged_in {
            "auth_required".to_string()
        } else if provider_wide_until.is_some() {
            "cooldown".to_string()
        } else if max_until.is_some() {
            "degraded".to_string()
        } else if status.remaining_percent.is_some_and(|p| p <= 15) {
            "low".to_string()
        } else {
            "healthy".to_string()
        };
    }
    statuses
}

fn probe_antigravity(tc: Option<&ToolchainStatus>, repo_path: &str) -> ProviderAuthQuotaStatus {
    let available = tc.map(|t| t.available).unwrap_or(false);
    let Some(bin) = tc.and_then(|t| t.binary_path.as_deref()).filter(|_| available) else {
        return build_antigravity_status_from_acp(false, true, None);
    };
    if bin.ends_with("antigravity-ide") || bin.ends_with(".py") || bin.ends_with(".sh") {
        return build_antigravity_status_from_acp(available, false, None);
    }

    let req2 = format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"session/new","params":{{"cwd":"{}","mcpServers":[]}}}}"#,
        agent_kanban_core::json::escape_json_str(repo_path)
    );
    let lines = run_jsonrpc_probe(
        bin,
        &["acp"],
        Some(repo_path),
        &[],
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientInfo":{"name":"chiasma","version":"0.1.0"}}}"#,
            &req2,
        ],
        2,
        Duration::from_millis(3500),
    );
    let res = lines.iter().find_map(|line| {
        let v = J::parse(line).ok()?;
        if v.get("id").and_then(J::as_u64) == Some(2) {
            v.get("result").cloned()
        } else {
            None
        }
    });
    build_antigravity_status_from_acp(available, true, res.as_ref())
}

/// アカウントごとに（並列で）状態を確認し、プロバイダー1件にまとめる。
/// 起動と同じ [`accounts::resolve_account_env`] を使うので、表示と起動先がずれない。
fn probe_agent_accounts(
    home: &Path,
    dirs: &DefaultDirs,
    agent: &str,
    probe: &(dyn Fn(&AccountEnv, &AccountRecord) -> ProviderAuthQuotaStatus + Sync),
    blank: &(dyn Fn() -> ProviderAuthQuotaStatus + Sync),
) -> ProviderAuthQuotaStatus {
    let records = accounts::list_accounts(home, agent);
    let active_id = accounts::active_account_id(home, agent);
    let probes = thread::scope(|s| {
        let handles: Vec<_> = records
            .iter()
            .map(|record| {
                s.spawn(move || {
                    let login_command =
                        accounts::login_command(home, dirs, agent, &record.id).unwrap_or_default();
                    let status = match accounts::resolve_account_env(home, dirs, agent, &record.id) {
                        Ok(env) => probe(&env, record),
                        Err(e) => {
                            let mut st = blank();
                            st.usage_summary = e;
                            st
                        }
                    };
                    (status, login_command)
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(&records)
            .map(|(h, record)| {
                let (status, login_command) = h.join().unwrap_or_else(|_| (blank(), String::new()));
                AccountProbe {
                    record: record.clone(),
                    status,
                    login_command,
                }
            })
            .collect::<Vec<_>>()
    });
    assemble_provider_status(agent, probes, &active_id)
}

#[cfg(test)]
pub(crate) fn blank_status_for_tests(id: &str) -> ProviderAuthQuotaStatus {
    let mut st = build_codex_status_from_rpc(false, None, None, None);
    st.id = id.to_string();
    st
}

pub fn probe_all_providers(state: &DesktopAppState, force_live: bool) -> Vec<ProviderAuthQuotaStatus> {
    let toolchains = lock_or_recover(&state.toolchains).clone();
    let repo_path = state.current_repo_path();
    let home = state.chiasma_home_dir();
    let dirs = DefaultDirs::detect();

    let codex_tc = toolchains.iter().find(|t| t.id == "codex").cloned();
    let claude_tc = toolchains.iter().find(|t| t.id == "claude_code").cloned();
    let agy_tc = toolchains.iter().find(|t| t.id == "antigravity").cloned();
    let stub = cfg!(test) || (!force_live && crate::is_ephemeral_test_repo(&repo_path));
    let avail = |tc: &Option<ToolchainStatus>| tc.as_ref().map(|t| t.available).unwrap_or(false);

    let codex = || {
        probe_agent_accounts(
            &home,
            &dirs,
            "codex",
            &|env, _| {
                if stub {
                    build_codex_status_from_rpc(avail(&codex_tc), None, None, Some("Logged in using ChatGPT"))
                } else {
                    probe_codex(codex_tc.as_ref(), env)
                }
            },
            &|| build_codex_status_from_rpc(avail(&codex_tc), None, None, None),
        )
    };
    let claude = || {
        probe_agent_accounts(
            &home,
            &dirs,
            "claude_code",
            &|env, record| {
                if stub {
                    build_claude_status_from_json(avail(&claude_tc), None, None, 0)
                } else {
                    probe_claude(claude_tc.as_ref(), env, record.kind == AccountKind::Default)
                }
            },
            &|| build_claude_status_from_json(avail(&claude_tc), None, None, 0),
        )
    };
    // Antigravity は認証情報を分けられないため、既定アカウント1件のまま確認する。
    let antigravity = || {
        probe_agent_accounts(
            &home,
            &dirs,
            "antigravity",
            &|_, _| {
                if stub {
                    build_antigravity_status_from_acp(avail(&agy_tc), true, None)
                } else {
                    probe_antigravity(agy_tc.as_ref(), &repo_path)
                }
            },
            &|| build_antigravity_status_from_acp(avail(&agy_tc), true, None),
        )
    };

    thread::scope(|s| {
        let h1 = s.spawn(codex);
        let h2 = s.spawn(claude);
        let h3 = s.spawn(antigravity);
        [h1, h2, h3]
            .into_iter()
            .zip([
                build_codex_status_from_rpc(avail(&codex_tc), None, None, None),
                build_claude_status_from_json(avail(&claude_tc), None, None, 0),
                build_antigravity_status_from_acp(avail(&agy_tc), true, None),
            ])
            .map(|(h, fallback)| h.join().unwrap_or(fallback))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn login_command_is_fixed_per_agent() {
        assert_eq!(super::login_command_for_agent("claude_code"), Some("claude auth login"));
        assert_eq!(super::login_command_for_agent("codex"), Some("codex login"));
        assert_eq!(super::login_command_for_agent("antigravity"), Some("agy"));
        assert_eq!(super::login_command_for_agent("rm -rf /"), None);
    }

    #[test]
    fn terminal_login_script_quotes_command() {
        let script = super::build_terminal_login_script(r#"echo "a\b""#);
        assert!(script.contains(r#"do script "echo \"a\\b\"""#), "{script}");
        assert!(script.starts_with("tell application \"Terminal\""));
    }

    use super::*;

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn parses_codex_claude_and_antigravity_provider_quotas() {
        let codex_acct = J::parse(
            r#"{"account":{"type":"chatgpt","email":"dev@example.com","planType":"prolite"}}"#,
        )
        .unwrap();
        let codex_rate = J::parse(
            r#"{"rateLimits":{"primary":{"usedPercent":7,"windowDurationMins":10080,"resetsAt":1795761800},"secondary":{"usedPercent":20,"windowDurationMins":300}}}"#,
        )
        .unwrap();
        let codex = build_codex_status_from_rpc(true, Some(&codex_acct), Some(&codex_rate), None);
        assert!(codex.logged_in);
        assert_eq!(codex.remaining_percent, Some(93));
        assert_eq!(codex.secondary_remaining_percent, Some(80));
        assert_eq!(codex.plan_label.as_deref(), Some("ChatGPT Pro Lite"));
        assert!(codex.usage_summary.contains("残り 93% (7日間枠)"));

        let claude_auth = J::parse(r#"{"loggedIn":false,"authMethod":"none"}"#).unwrap();
        let claude_cfg = J::parse(
            r#"{"oauthAccount":{"emailAddress":"dev@example.com","organizationName":"Acme Corp","userRateLimitTier":"default_claude_max_5x"}}"#,
        )
        .unwrap();
        let claude =
            build_claude_status_from_json(true, Some(&claude_auth), Some(&claude_cfg), 2);
        assert!(!claude.logged_in);
        assert_eq!(claude.plan_label.as_deref(), Some("Claude Max 5x (Acme Corp)"));
        assert!(claude.usage_summary.contains("未ログイン"));

        let older_cfg = J::parse(
            r#"{"oauthAccount":{"emailAddress":"old@example.com","organizationName":"OldOrg","userRateLimitTier":"default_claude_pro","profileFetchedAt":1000}}"#,
        )
        .unwrap();
        let newer_cfg = J::parse(
            r#"{"oauthAccount":{"emailAddress":"dev@example.com","organizationName":"Acme Corp","userRateLimitTier":"default_claude_max_5x","profileFetchedAt":2000}}"#,
        )
        .unwrap();
        let best_cfg = select_newer_claude_cfg(vec![older_cfg, newer_cfg]).unwrap();
        let claude_ok_auth =
            J::parse(r#"{"loggedIn":true,"authMethod":"claude.ai","orgName":"Acme Corp"}"#)
                .unwrap();
        let claude_logged =
            build_claude_status_from_json(true, Some(&claude_ok_auth), Some(&best_cfg), 3);
        assert!(claude_logged.logged_in);
        assert_eq!(claude_logged.account_email.as_deref(), Some("dev@example.com"));
        assert_eq!(
            claude_logged.plan_label.as_deref(),
            Some("Claude Max 5x (Acme Corp)")
        );
        assert!(claude_logged.usage_summary.contains("直近5h稼働 3件"));

        let agy_res = J::parse(
            r#"{"models":{"availableModels":[{"modelId":"gemini-4-neon-high"},{"modelId":"gemini-pro-orchestrator-neon"}]},"_meta":{"antigravity":{"tier":{"name":"Google AI Pro"}}}}"#,
        )
        .unwrap();
        let agy = build_antigravity_status_from_acp(true, true, Some(&agy_res));
        assert!(agy.logged_in);
        assert_eq!(agy.plan_label.as_deref(), Some("Google AI Pro"));
        assert!(agy.usage_summary.contains("Google AI Pro · 2モデル利用可"));
    }
}
