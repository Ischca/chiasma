pub mod acp;
pub mod adapters;
pub mod cli_update;
mod codex_subagents;
pub mod context_spine;
pub mod env_config;
pub mod harness2;
pub mod json;
pub mod mcp;
pub mod metrics;
pub mod models;
pub mod pipeline;
pub mod remote_models;
pub mod runner;
pub mod worktree;

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

pub(crate) fn terminate_pid_tree(pid: u32) {
    #[cfg(unix)]
    #[expect(
        unsafe_code,
        reason = "POSIX kill(2) で子プロセスグループへ SIGTERM を送信するため"
    )]
    unsafe {
        let pgid = -(pid as i32);
        let _ = kill(pgid, 15); // SIGTERM
    }
    #[cfg(not(unix))]
    let _ = pid;
}

pub(crate) fn force_kill_pid_tree(pid: u32) {
    #[cfg(unix)]
    #[expect(
        unsafe_code,
        reason = "POSIX kill(2) で子プロセスグループへ SIGKILL を送信するため"
    )]
    unsafe {
        let pgid = -(pid as i32);
        let _ = kill(pgid, 9); // SIGKILL
    }
    #[cfg(not(unix))]
    let _ = pid;
}

pub(crate) fn read_pipe_capped_with_flag<R: Read>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if cap == 0 {
                    truncated = true;
                    continue;
                }
                if n >= cap {
                    if n > cap || !out.is_empty() {
                        truncated = true;
                    }
                    out.clear();
                    out.extend_from_slice(&buf[n - cap..n]);
                } else {
                    if out.len() + n > cap {
                        truncated = true;
                        let excess = out.len() + n - cap;
                        out.drain(..excess);
                    }
                    out.extend_from_slice(&buf[..n]);
                }
            }
        }
    }
    (out, truncated)
}

pub(crate) fn read_pipe_capped<R: Read>(reader: R, cap: usize) -> Vec<u8> {
    read_pipe_capped_with_flag(reader, cap).0
}

/// Output of `run_command_bounded_checked`, including truncation flags when output exceeds the cap.
#[derive(Debug, Clone)]
pub struct BoundedCommandOutput {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

/// Runs a `std::process::Command` with bounded execution time and capped stdout/stderr buffers,
/// reporting whether stdout or stderr exceeded `max_output_bytes`.
pub fn run_command_bounded_checked(
    cmd: std::process::Command,
    timeout: std::time::Duration,
    max_output_bytes: usize,
) -> Result<BoundedCommandOutput, String> {
    run_command_bounded_checked_with_stdin(cmd, None, timeout, max_output_bytes)
}

/// Runs a `std::process::Command` with optional stdin payload, bounded execution time,
/// and capped stdout/stderr buffers.
pub fn run_command_bounded_checked_with_stdin(
    mut cmd: std::process::Command,
    stdin_bytes: Option<&[u8]>,
    timeout: std::time::Duration,
    max_output_bytes: usize,
) -> Result<BoundedCommandOutput, String> {
    if stdin_bytes.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    } else {
        cmd.stdin(std::process::Stdio::null());
    }
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("コマンドの起動に失敗しました: {}", e))?;
    if let Some(payload) = stdin_bytes {
        if let Some(mut child_stdin) = child.stdin.take() {
            let owned = payload.to_vec();
            std::thread::spawn(move || {
                use std::io::Write;
                let _ = child_stdin.write_all(&owned);
            });
        }
    }
    let pid = child.id();

    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            let _ = stdout_tx.send(read_pipe_capped_with_flag(out, max_output_bytes));
        });
    } else {
        drop(stdout_tx);
    }

    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    if let Some(err) = child.stderr.take() {
        std::thread::spawn(move || {
            let _ = stderr_tx.send(read_pipe_capped_with_flag(err, max_output_bytes));
        });
    } else {
        drop(stderr_tx);
    }

    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    terminate_pid_tree(pid);
                    let _ = child.kill();
                    force_kill_pid_tree(pid);
                    let _ = child.wait();
                    break Err(format!(
                        "コマンドが {}ms でタイムアウトしました",
                        timeout.as_millis()
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(e) => {
                terminate_pid_tree(pid);
                let _ = child.kill();
                force_kill_pid_tree(pid);
                let _ = child.wait();
                break Err(format!("コマンドの待機に失敗しました: {}", e));
            }
        }
    };

    let drain_wait = std::time::Duration::from_secs(2);
    let (stdout, stdout_truncated) = stdout_rx.recv_timeout(drain_wait).unwrap_or_default();
    let (stderr, stderr_truncated) = stderr_rx.recv_timeout(drain_wait).unwrap_or_default();
    let status = status?;
    Ok(BoundedCommandOutput {
        status,
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
    })
}

/// Runs a `std::process::Command` with bounded execution time and capped stdout/stderr buffers.
///
/// Detaches stdin (`Stdio::null()`), places the child in its own Unix process group so the
/// entire process tree can be terminated on timeout, drains stdout/stderr concurrently to avoid
/// pipe deadlocks, and waits up to 2s for pipe readers to finish after process exit.
pub fn run_command_bounded(
    cmd: std::process::Command,
    timeout: std::time::Duration,
    max_output_bytes: usize,
) -> Result<std::process::Output, String> {
    let out = run_command_bounded_checked(cmd, timeout, max_output_bytes)?;
    Ok(std::process::Output {
        status: out.status,
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

use models::{
    AgentKind, AgentSession, ColumnId, ColumnPipelineRule, ConvergenceState, DecisionOption,
    EpicRoom, ExternalIssueLink, KanbanBoard, MentalContextSnapshot, Priority, PulseDigest,
    SessionMode, SessionStatus, StructuredSessionEvent, SubtaskItem, TaskCard, WorktreeInfo,
    WorkspaceAgentSettings,
};

/// Acquires a mutex guard, recovering cleanly from poison instead of panicking.
pub fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Safely truncates a UTF-8 string slice so its byte length is at most `max_bytes`,
/// snapping back to the nearest UTF-8 char boundary.
pub fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Safely takes the trailing UTF-8 string slice whose byte length is at most `max_bytes`,
/// snapping forward to the nearest UTF-8 char boundary.
pub fn tail_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

/// Returns the current UTC timestamp in ISO 8601 (`YYYY-MM-DDTHH:MM:SSZ`) without external crates.
pub fn now_iso8601_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_unix_secs_iso8601_utc(secs)
}

pub fn format_unix_secs_iso8601_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hour, minute, second
    )
}

/// Returns the default `$HOME/.claude` directory when `CLAUDE_CONFIG_DIR` is unset and
/// `$HOME/.claude/.claude.json` exists so Keychain credentials bound to that path stay accessible.
pub fn resolve_default_claude_config_dir() -> Option<std::path::PathBuf> {
    if std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(|v| !v.is_empty())
        .unwrap_or(false)
    {
        return None;
    }
    let home = crate::env_config::home_dir()?;
    let trimmed = home.trim();
    if trimmed.is_empty() {
        return None;
    }
    let claude_dir = Path::new(trimmed).join(".claude");
    if claude_dir.join(".claude.json").exists() {
        Some(claude_dir)
    } else {
        None
    }
}

/// Ensures spawned `claude` CLI commands inherit `CLAUDE_CONFIG_DIR=$HOME/.claude` when unset.
pub fn apply_claude_config_dir_if_needed(cmd: &mut std::process::Command, program: &str) {
    let is_claude = Path::new(program)
        .file_stem()
        .and_then(|s| s.to_str())
        == Some("claude");
    if is_claude {
        if let Some(dir) = resolve_default_claude_config_dir() {
            cmd.env("CLAUDE_CONFIG_DIR", dir);
        }
    }
}

/// Atomically writes `content` to `path` via a sibling temp file, `sync_all`, and `rename`.
pub fn atomic_write_string(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("state");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_path = path.with_file_name(format!(".{}.tmp.{}.{}.{}", file_name, pid, nanos, seq));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

/// Creates a clean, empty production board for the target repository with default pipeline handoff rules.
pub fn create_empty_board(repo_path: &str) -> KanbanBoard {
    let wt_mgr = worktree::WorktreeManager::new(repo_path, format!("{}/.worktrees", repo_path));
    let (_, repo_name, current_branch) = wt_mgr.detect_git_metadata();
    KanbanBoard {
        project_id: format!("proj-{}", repo_name),
        project_name: repo_name,
        repo_path: repo_path.to_string(),
        default_branch: current_branch,
        github_repo: None,
        agent_settings: WorkspaceAgentSettings::default(),
        epics: Vec::new(),
        pipeline_rules: vec![
            ColumnPipelineRule {
                column: ColumnId::InProgress,
                auto_create_worktree: true,
                trigger_agent: Some(AgentKind::ClaudeCode),
                session_mode: SessionMode::StructuredStream,
                role_prompt_template: "Create or enter the isolated Git worktree, implement all subtasks on this card, and run tests.".to_string(),
                sync_github_label: Some("status:in-progress".to_string()),
            },
            ColumnPipelineRule {
                column: ColumnId::InReview,
                auto_create_worktree: true,
                trigger_agent: Some(AgentKind::Codex),
                session_mode: SessionMode::StructuredStream,
                role_prompt_template: "Review the git diff produced by the implementer agent, check for edge cases or security issues, and run verification checks.".to_string(),
                sync_github_label: Some("status:in-review".to_string()),
            },
        ],
        cards: Vec::new(),
    }
}

/// Creates a test board used by unit tests.
pub fn create_demo_board(repo_path: &str) -> KanbanBoard {
    let now = now_iso8601_utc();
    KanbanBoard {
        project_id: "proj-agent-kanban".to_string(),
        project_name: "agent-kanban".to_string(),
        repo_path: repo_path.to_string(),
        default_branch: "main".to_string(),
        github_repo: Some("agent-kanban/agent-kanban".to_string()),
        agent_settings: WorkspaceAgentSettings::default(),
        epics: vec![EpicRoom {
            id: "epic-worktree-core".to_string(),
            title: "Git Worktree Lifecycle & Multi-Agent Runner".to_string(),
            epic_branch: "epic/worktree-core".to_string(),
            github_epic_number: Some(100),
            context_snapshot: MentalContextSnapshot {
                last_decision_summary: "WorktreeManager and LiveProcessRunner initialized.".to_string(),
                background_progress_summary: "Ready for parallel worktree sessions.".to_string(),
                next_single_focus: "Run tests or dispatch next worktree task.".to_string(),
                updated_at: now.clone(),
            },
            child_card_ids: vec!["issue-104".to_string()],
        }],
        pipeline_rules: vec![
            ColumnPipelineRule {
                column: ColumnId::InProgress,
                auto_create_worktree: true,
                trigger_agent: Some(AgentKind::ClaudeCode),
                session_mode: SessionMode::StructuredStream,
                role_prompt_template: "Create or enter the isolated Git worktree, implement all subtasks on this card, and run tests.".to_string(),
                sync_github_label: Some("status:in-progress".to_string()),
            },
            ColumnPipelineRule {
                column: ColumnId::InReview,
                auto_create_worktree: true,
                trigger_agent: Some(AgentKind::Codex),
                session_mode: SessionMode::StructuredStream,
                role_prompt_template: "Review the git diff produced by the implementer agent, check for edge cases or security issues, and run verification checks.".to_string(),
                sync_github_label: Some("status:in-review".to_string()),
            },
        ],
        cards: vec![TaskCard {
            id: "issue-104".to_string(),
            epic_id: Some("epic-worktree-core".to_string()),
            title: "Implement Git Worktree lifecycle manager & auto-branching".to_string(),
            description: "Each task moved to In Progress automatically creates an isolated Git worktree so parallel Claude and Codex sessions never conflict.".to_string(),
            column: ColumnId::InProgress,
            priority: Priority::Urgent,
            labels: vec!["core:worktree".to_string(), "rust".to_string()],
            subtasks: vec![
                SubtaskItem {
                    id: "sub-1".to_string(),
                    title: "Generate deterministic branch & worktree directory per card".to_string(),
                    completed: true,
                    completed_by: Some(AgentKind::ClaudeCode),
                },
                SubtaskItem {
                    id: "sub-2".to_string(),
                    title: "Parse `git diff --numstat` for real-time diff badges".to_string(),
                    completed: true,
                    completed_by: Some(AgentKind::ClaudeCode),
                },
            ],
            worktree: Some(WorktreeInfo {
                branch: "feat/issue-104-worktree-lifecycle".to_string(),
                base_branch: "main".to_string(),
                path: format!("{}/.worktrees/issue-104-worktree-lifecycle", repo_path),
                additions: 148,
                deletions: 19,
                modified_files: vec![
                    "crates/agent-kanban-core/src/worktree.rs".to_string(),
                    "src-tauri/src/lib.rs".to_string(),
                ],
                file_stats: Vec::new(),
                is_clean: false,
            }),
            external_issue: Some(ExternalIssueLink {
                provider: "github".to_string(),
                repo: "agent-kanban/agent-kanban".to_string(),
                number: 104,
                url: "https://github.com/agent-kanban/agent-kanban/issues/104".to_string(),
                remote_state: "open".to_string(),
                linked_pr_number: Some(112),
                last_synced_at: now.clone(),
            }),
            assigned_agent: AgentKind::ClaudeCode,
            review_agent: Some(AgentKind::Codex),
            sessions: vec![AgentSession {
                id: "session-claude-104".to_string(),
                card_id: "issue-104".to_string(),
                role: "implementer".to_string(),
                agent: AgentKind::ClaudeCode,
                mode: SessionMode::StructuredStream,
                status: SessionStatus::Running,
                external_session_id: Some("claude-sess-98a1f".to_string()),
                worktree_path: format!("{}/.worktrees/issue-104-worktree-lifecycle", repo_path),
                started_at: now.clone(),
                events: vec![
                    StructuredSessionEvent::SystemInit {
                        session_id: "claude-sess-98a1f".to_string(),
                        model: "claude-sonnet-4-5".to_string(),
                        cwd: format!("{}/.worktrees/issue-104-worktree-lifecycle", repo_path),
                    },
                    StructuredSessionEvent::AgentMessage {
                        text: "Implemented `WorktreeManager` with isolated branch creation and `git diff --numstat` parsing. Ready to hand off to OpenAI Codex in `In Review`.".to_string(),
                    },
                ],
            }],
            pulse_digest: Some(PulseDigest {
                conclusion_lines: vec![
                    "Worktree自動分離と diff --numstat 解析の実装が完了 (+148 -19)".to_string(),
                    "全ユニットテスト通過済み".to_string(),
                    "Codex によるレビュー引き継ぎ待ち".to_string(),
                ],
                blocker_reason: Some("In Review への引き継ぎ承認待ち".to_string()),
                decision_options: vec![DecisionOption {
                    id: "opt-review".to_string(),
                    label: "Codex レビューへ引き継ぐ".to_string(),
                    action_prompt: "Run adversarial diff review with Codex".to_string(),
                    recommended: true,
                }],
            }),
            convergence_state: ConvergenceState::ReadyToMerge,
            updated_at: now,
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_truncate_utf8_bytes_multibyte_safe() {
        let s = "abc日本語テスト";
        for max_b in 0..=s.len() + 2 {
            let sliced = truncate_utf8_bytes(s, max_b);
            assert!(sliced.len() <= max_b);
            assert!(s.is_char_boundary(sliced.len()));
        }
        assert_eq!(truncate_utf8_bytes(s, 4), "abc");
        assert_eq!(truncate_utf8_bytes(s, 6), "abc日");
    }

    #[test]
    fn test_format_iso8601_utc() {
        assert_eq!(format_unix_secs_iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_unix_secs_iso8601_utc(1_795_092_602),
            "2026-11-19T12:50:02Z"
        );
    }

    #[test]
    fn test_read_pipe_capped_with_flag_reports_truncation() {
        let exact = std::io::Cursor::new(b"12345");
        let (buf_exact, trunc_exact) = read_pipe_capped_with_flag(exact, 5);
        assert_eq!(buf_exact, b"12345");
        assert!(!trunc_exact);

        let over = std::io::Cursor::new(b"1234567890");
        let (buf_over, trunc_over) = read_pipe_capped_with_flag(over, 5);
        assert_eq!(buf_over, b"67890");
        assert!(trunc_over);
    }
}
