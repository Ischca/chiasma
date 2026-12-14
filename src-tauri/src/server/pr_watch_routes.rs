//! Bridge routes for per-session PR auto-handling: snapshot, fetch-base, push, update-branch.
//! The session's own agent edits code; fetch / push / update-branch run here (the Codex
//! `workspace-write` sandbox is assumed to have no network).

use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::adapters::github_actions as ga;
use agent_kanban_core::adapters::github_pr_watch as pw;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use agent_kanban_core::worktree::{PushError, PushOutcome, WorktreeManager};
use agent_kanban_core::{lock_or_recover, BoundedCommandOutput};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const GH_TIMEOUT: Duration = Duration::from_secs(20);
const GH_MAX_OUTPUT: usize = 2 * 1024 * 1024;
const LOG_TIMEOUT: Duration = Duration::from_secs(25);
const LOG_MAX_OUTPUT: usize = 512 * 1024;
const MERGE_METHODS_TTL: Duration = Duration::from_secs(600);
const MAX_LOG_RUNS_PER_SNAPSHOT: usize = 3;
const MAX_CACHE_ENTRIES: usize = 64;

type CmdError = (bool, String);

fn merge_methods_cache() -> &'static Mutex<HashMap<String, (Instant, Vec<&'static str>)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Vec<&'static str>)>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Failed-run log tails keyed by `<repo>#<run id>`; a finished run's log never changes.
fn log_tail_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn error_json(error: &str, retryable: bool) -> String {
    JsonObjectBuilder::new()
        .str("status", "error")
        .str("error", error)
        .bool_val("retryable", retryable)
        .build_string()
}

fn coded_error_json(code: &str, error: &str) -> String {
    JsonObjectBuilder::new()
        .str("status", "error")
        .str("code", code)
        .str("error", error)
        .bool_val("retryable", false)
        .build_string()
}

/// Runs `gh`/`git` bounded in `dir` with interactive prompts disabled.
fn run_bounded(
    program: &str,
    args: &[String],
    dir: &Path,
    timeout: Duration,
    max_output: usize,
) -> Result<BoundedCommandOutput, CmdError> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    agent_kanban_core::run_command_bounded_checked(cmd, timeout, max_output)
        .map_err(|e| (true, format!("{program} の実行に失敗しました: {e}")))
}

/// Runs `gh` and returns stdout; non-zero exit or truncated output is an error.
fn run_gh(dir: &Path, args: &[String], timeout: Duration, max_output: usize) -> Result<String, CmdError> {
    let out = run_bounded("gh", args, dir, timeout, max_output)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(ga::classify_gh_action_error(&stderr, "gh コマンドが失敗しました"));
    }
    if out.stdout_truncated {
        return Err((false, "gh の出力が上限を超えました".to_string()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn run_git_in(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = WorktreeManager::run_git_bounded(dir, args)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// `repo_path` must be the active repository or one of the active project's repositories.
fn repo_dir_from(state: &DesktopAppState, parsed: &JsonValue) -> Result<PathBuf, String> {
    let requested = parsed
        .get("repo_path")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("repo_path を指定してください")?;
    LocalBridgeServer::validate_allowed_repo_dir(state, requested)
        .map(PathBuf::from)
        .ok_or_else(|| "repo_path は許可されたリポジトリではありません".to_string())
}

/// `worktree_path` must exist and be the repository itself or live under `<repo>/.worktrees/`.
/// A worktree that `WorktreeManager::reclaim_worktree` emptied is checked out there again first.
fn worktree_dir_from(repo_dir: &Path, parsed: &JsonValue) -> Result<PathBuf, String> {
    let requested = parsed
        .get("worktree_path")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("worktree_path を指定してください")?;
    if !Path::new(requested).exists() {
        let mgr = WorktreeManager::new(repo_dir, repo_dir.join(".worktrees"));
        if let Some(Err(err)) = mgr.restore_reclaimed_worktree(requested) {
            return Err(format!("片付けたワークツリーを戻せませんでした: {err}"));
        }
    }
    let dir = std::fs::canonicalize(requested)
        .ok()
        .filter(|p| p.is_dir())
        .ok_or("worktree_path が存在しません")?;
    let repo = std::fs::canonicalize(repo_dir).map_err(|e| e.to_string())?;
    if dir == repo || dir.starts_with(repo.join(".worktrees")) {
        Ok(dir)
    } else {
        Err("worktree_path がリポジトリの worktree ではありません".to_string())
    }
}

fn valid_ref_name(raw: Option<&str>, field: &str) -> Result<String, String> {
    let val = raw.map(str::trim).unwrap_or("");
    if val.is_empty()
        || val.starts_with('-')
        || val.contains("..")
        || val.chars().any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c))
    {
        return Err(format!("{field} が不正です"));
    }
    Ok(val.to_string())
}

fn allowed_merge_methods(repo_dir: &Path) -> Result<Vec<&'static str>, CmdError> {
    let key = repo_dir.to_string_lossy().to_string();
    if let Some((at, methods)) = lock_or_recover(merge_methods_cache()).get(&key) {
        if at.elapsed() < MERGE_METHODS_TTL {
            return Ok(methods.clone());
        }
    }
    let raw = run_gh(repo_dir, &pw::build_repo_merge_methods_args(), GH_TIMEOUT, GH_MAX_OUTPUT)?;
    let methods = pw::parse_allowed_merge_methods(&raw).map_err(|e| (false, e))?;
    let mut cache = lock_or_recover(merge_methods_cache());
    if cache.len() >= MAX_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key, (Instant::now(), methods.clone()));
    Ok(methods)
}

/// Failed-job log tail for an Actions check URL; empty when unavailable (non-Actions check, fetch error).
fn failed_log_tail(repo_dir: &Path, details_url: &str, fetched_runs: &mut usize) -> String {
    let Some(run_id) = pw::parse_actions_run_id(details_url) else {
        return String::new();
    };
    let key = format!("{}#{run_id}", repo_dir.display());
    if let Some(hit) = lock_or_recover(log_tail_cache()).get(&key) {
        return hit.clone();
    }
    if *fetched_runs >= MAX_LOG_RUNS_PER_SNAPSHOT {
        return String::new();
    }
    *fetched_runs += 1;
    let Ok(out) = run_bounded(
        "gh",
        &pw::build_run_log_failed_args(run_id),
        repo_dir,
        LOG_TIMEOUT,
        LOG_MAX_OUTPUT,
    ) else {
        return String::new();
    };
    if !out.status.success() {
        return String::new();
    }
    let log = String::from_utf8_lossy(&out.stdout);
    let tail = pw::tail_utf8_bytes(&log, pw::MAX_LOG_TAIL_BYTES).to_string();
    let mut cache = lock_or_recover(log_tail_cache());
    if cache.len() >= MAX_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key, tail.clone());
    tail
}

pub(crate) fn fetch_pr_snapshot_for_repo(
    repo_dir: &Path,
    number: u64,
) -> Result<JsonValue, (bool, String)> {
    snapshot(repo_dir, number)
}

pub(crate) fn fetch_issue_snapshot_for_repo(
    repo_dir: &Path,
    number: u64,
) -> Result<JsonValue, (bool, String)> {
    let args = [
        "issue".to_string(),
        "view".to_string(),
        number.to_string(),
        "--json".to_string(),
        "number,state,url,title".to_string(),
    ];
    let raw = run_gh(repo_dir, &args, GH_TIMEOUT, GH_MAX_OUTPUT)?;
    JsonValue::parse(&raw).map_err(|e| (false, format!("Issue JSON 解析失敗: {e}")))
}

fn snapshot(repo_dir: &Path, number: u64) -> Result<JsonValue, CmdError> {
    let view = run_gh(repo_dir, &pw::build_snapshot_view_args(number), GH_TIMEOUT, GH_MAX_OUTPUT)?;
    let threads = run_gh(repo_dir, &pw::build_review_threads_args(number), GH_TIMEOUT, GH_MAX_OUTPUT)?;
    let methods = allowed_merge_methods(repo_dir)?;
    let mut fetched_runs = 0usize;
    pw::build_snapshot_pr(&view, &threads, &methods, &mut |url| {
        failed_log_tail(repo_dir, url, &mut fetched_runs)
    })
    .map_err(|e| (false, e))
}

fn handle_snapshot(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let repo_dir = match repo_dir_from(state, &parsed) {
        Ok(d) => d,
        Err(e) => return error_json(&e, false),
    };
    let number = match ga::validate_positive_number(parsed.get("number").and_then(JsonValue::as_u64), "PR") {
        Ok(n) => n,
        Err(e) => return error_json(&e, false),
    };
    match snapshot(&repo_dir, number) {
        Ok(pr) => JsonObjectBuilder::new()
            .str("status", "ok")
            .val("pr", pr)
            .build_string(),
        Err((retryable, msg)) => error_json(&msg, retryable),
    }
}

fn fetch_base(repo_dir: &Path, parsed: &JsonValue) -> Result<String, String> {
    let wt = worktree_dir_from(repo_dir, parsed)?;
    let base = valid_ref_name(parsed.get("base_branch").and_then(JsonValue::as_str), "base_branch")?;
    let refspec = format!("+refs/heads/{base}:refs/remotes/origin/{base}");
    run_git_in(&wt, &["fetch", "origin", &refspec]).map_err(|e| format!("git fetch に失敗しました: {e}"))?;
    let base_ref = format!("origin/{base}");
    let sha = run_git_in(&wt, &["rev-parse", "--verify", &base_ref])?;
    Ok(JsonObjectBuilder::new()
        .str("status", "ok")
        .str("baseRef", &base_ref)
        .str("baseSha", &sha)
        .build_string())
}

fn handle_fetch_base(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let res = repo_dir_from(state, &parsed).and_then(|repo| fetch_base(&repo, &parsed));
    res.unwrap_or_else(|e| error_json(&e, true))
}

/// Checks the PR still belongs to `branch` on this repository (same-repo only).
fn verify_pr_head(repo_dir: &Path, number: u64, branch: &str) -> Result<(), String> {
    let raw = run_gh(repo_dir, &ga::build_pr_head_info_args(number), GH_TIMEOUT, GH_MAX_OUTPUT)
        .map_err(|(_, e)| e)?;
    let info = JsonValue::parse(&raw)?;
    if info.get("isCrossRepository").and_then(JsonValue::as_bool) != Some(false) {
        return Err("フォークからの PR には push しません".to_string());
    }
    let head = info.get("headRefName").and_then(JsonValue::as_str).unwrap_or("");
    if head != branch {
        return Err(format!("PR の head ブランチ ({head}) が指定のブランチと一致しません"));
    }
    Ok(())
}

fn push(repo_dir: &Path, parsed: &JsonValue) -> Result<String, (String, String)> {
    let pre = |e: String| ("precondition_failed".to_string(), e);
    let wt = worktree_dir_from(repo_dir, parsed).map_err(pre)?;
    let branch = valid_ref_name(parsed.get("branch").and_then(JsonValue::as_str), "branch").map_err(pre)?;
    let number = ga::validate_positive_number(parsed.get("number").and_then(JsonValue::as_u64), "PR").map_err(pre)?;
    let current = run_git_in(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]).map_err(pre)?;
    if current != branch {
        return Err(pre(format!("worktree の現在のブランチ ({current}) が {branch} ではありません")));
    }
    verify_pr_head(repo_dir, number, &branch).map_err(pre)?;
    let outcome = WorktreeManager::push_branch(&wt, &branch, false).map_err(|e| match e {
        PushError::NonFastForward(msg) => ("non_fast_forward".to_string(), msg),
        PushError::Failed(msg) => ("push_failed".to_string(), msg),
    })?;
    let b = JsonObjectBuilder::new().str("status", "ok");
    Ok(match outcome {
        PushOutcome::UpToDate => b.bool_val("pushed", false).str("reason", "up_to_date"),
        PushOutcome::Pushed => {
            let head = run_git_in(&wt, &["rev-parse", "HEAD"]).unwrap_or_default();
            b.bool_val("pushed", true).str("localHead", &head)
        }
    }
    .build_string())
}

fn handle_push(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let repo = match repo_dir_from(state, &parsed) {
        Ok(d) => d,
        Err(e) => return coded_error_json("precondition_failed", &e),
    };
    push(&repo, &parsed).unwrap_or_else(|(code, msg)| coded_error_json(&code, &msg))
}

fn update_branch(repo_dir: &Path, parsed: &JsonValue) -> Result<(), CmdError> {
    let number = ga::validate_positive_number(parsed.get("number").and_then(JsonValue::as_u64), "PR")
        .map_err(|e| (false, e))?;
    let sha = parsed.get("expected_head_sha").and_then(JsonValue::as_str).unwrap_or("");
    let args = pw::build_update_branch_args(number, sha).map_err(|e| (false, e))?;
    run_gh(repo_dir, &args, GH_TIMEOUT, GH_MAX_OUTPUT).map(|_| ())
}

fn handle_update_branch(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let repo = match repo_dir_from(state, &parsed) {
        Ok(d) => d,
        Err(e) => return error_json(&e, false),
    };
    match update_branch(&repo, &parsed) {
        Ok(()) => r#"{"status":"ok"}"#.to_string(),
        Err((retryable, msg)) => error_json(&msg, retryable),
    }
}

impl LocalBridgeServer {
    pub(super) fn route_pr_watch(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        _raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("POST", "/api/session/pr-watch/snapshot") => handle_snapshot(state, body),
            ("POST", "/api/session/pr-watch/fetch-base") => handle_fetch_base(state, body),
            ("POST", "/api/session/pr-watch/push") => handle_push(state, body),
            ("POST", "/api/session/pr-watch/update-branch") => handle_update_branch(state, body),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_name_validation_rejects_option_like_and_unsafe_names() {
        assert_eq!(valid_ref_name(Some(" main "), "b").as_deref(), Ok("main"));
        assert_eq!(valid_ref_name(Some("feat/a-b"), "b").as_deref(), Ok("feat/a-b"));
        for bad in ["", "-x", "a..b", "a b", "a:b", "a\nb", "a~1"] {
            assert!(valid_ref_name(Some(bad), "b").is_err(), "{bad:?}");
        }
        assert!(valid_ref_name(None, "b").is_err());
    }

    #[test]
    fn worktree_dir_must_live_under_repo_worktrees() {
        let root = std::env::temp_dir().join(format!("pr-watch-{}", std::process::id()));
        let wt = root.join(".worktrees").join("s1");
        let other = std::env::temp_dir().join(format!("pr-watch-other-{}", std::process::id()));
        std::fs::create_dir_all(&wt).expect("mkdir wt");
        std::fs::create_dir_all(&other).expect("mkdir other");
        let body = |p: &Path| {
            JsonObjectBuilder::new()
                .str("worktree_path", &p.to_string_lossy())
                .build()
        };
        assert!(worktree_dir_from(&root, &body(&wt)).is_ok());
        assert!(worktree_dir_from(&root, &body(&root)).is_ok());
        assert!(worktree_dir_from(&root, &body(&other)).is_err());
        assert!(worktree_dir_from(&root, &body(&root.join("missing"))).is_err());
        assert!(worktree_dir_from(&root, &JsonValue::Null).is_err());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn worktree_dir_checks_out_a_reclaimed_worktree_again() {
        use agent_kanban_core::worktree::ReclaimOutcome;
        let git = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .current_dir(dir)
                .args(args)
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let root = std::env::temp_dir().join(format!("pr-watch-reclaimed-{}", std::process::id()));
        let repo = root.join("repo");
        let origin = root.join("origin.git");
        std::fs::create_dir_all(&repo).expect("mkdir repo");
        std::fs::create_dir_all(&origin).expect("mkdir origin");
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@chiasma.dev"]);
        git(&repo, &["config", "user.name", "Chiasma Test"]);
        git(&repo, &["remote", "add", "origin", &origin.to_string_lossy()]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&repo, &["push", "-q", "-u", "origin", "main"]);
        let mgr = WorktreeManager::new(&repo, repo.join(".worktrees"));
        let wt = mgr
            .ensure_worktree(&mgr.compute_worktree_spec("quick-1797200000001", "PR fix", "main"))
            .expect("worktree");
        assert!(matches!(mgr.reclaim_worktree(&wt.path), Ok(ReclaimOutcome::Reclaimed { .. })));
        assert!(!Path::new(&wt.path).exists());

        let body = JsonObjectBuilder::new().str("worktree_path", &wt.path).build();
        let dir = worktree_dir_from(&repo, &body).expect("restored worktree");
        assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), wt.branch);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_log_tail_skips_non_actions_urls_without_spawning() {
        let mut fetched = 0;
        assert_eq!(failed_log_tail(Path::new("."), "https://ci.example/build/1", &mut fetched), "");
        assert_eq!(fetched, 0);
    }
}
