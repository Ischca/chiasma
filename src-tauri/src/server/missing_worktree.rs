//! Worktree requests for a session whose worktree directory is gone, most often because
//! `WorktreeManager::reclaim_worktree` freed it. They never fall back to the repository itself:
//! the diff is that of the session's branch, changes to files are refused, and removing the
//! worktree deletes what is left of it.

use super::LocalBridgeServer;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use agent_kanban_core::models::WorktreeInfo;
use agent_kanban_core::worktree::WorktreeManager;
use std::path::Path;

/// `max_bytes` of `/api/worktree/diff`: default and bounds, as for a live worktree.
const DEFAULT_DIFF_MAX_BYTES: usize = 262_144;
const MIN_DIFF_MAX_BYTES: usize = 1024;
const MAX_DIFF_MAX_BYTES: usize = 1024 * 1024;

impl LocalBridgeServer {
    /// The worktree path a request names under the first of `keys` that is set, when it is an
    /// absolute path that no longer exists.
    pub(super) fn missing_worktree_path<'a>(
        parsed: &'a JsonValue,
        keys: &[&str],
    ) -> Option<&'a str> {
        let requested = keys.iter().find_map(|key| {
            parsed
                .get(key)
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })?;
        let path = Path::new(requested);
        (path.is_absolute() && !path.exists()).then_some(requested)
    }

    /// Refuses a request for a worktree path that no longer exists, instead of running it in the
    /// repository itself.
    pub(super) fn missing_worktree_error(mgr: &WorktreeManager, worktree_path: &str) -> String {
        let error = if mgr.branch_for_missing_worktree(worktree_path, "").is_some() {
            format!(
                "このワークツリーは片付け済みです。セッションを再開すると {worktree_path} に戻ります。"
            )
        } else {
            format!("ワークツリーが見つかりません: {worktree_path}")
        };
        JsonObjectBuilder::new()
            .str("status", "error")
            .str("error", &error)
            .build_string()
    }

    /// `/api/worktree/remove` for a worktree `reclaim_worktree` freed: there is no directory left
    /// to remove, so it deletes the branch that was checked out there when `delete_branch` is set,
    /// and the record of where it was. `None` when nothing reclaimed is recorded at that path.
    pub(super) fn reclaimed_worktree_removal(
        mgr: &WorktreeManager,
        worktree_path: &str,
        delete_branch: bool,
    ) -> Option<String> {
        let removed = match mgr.remove_reclaimed_worktree(worktree_path, delete_branch)? {
            Ok(branch) => JsonObjectBuilder::new()
                .str("status", "ok")
                .str("branch", &branch)
                .bool_val("worktree_missing", true),
            Err(err) => JsonObjectBuilder::new()
                .str("status", "error")
                .str("error", &err.to_string()),
        };
        Some(removed.build_string())
    }

    /// `/api/worktree/diff` for a worktree path that no longer exists: the diff of the branch
    /// that was checked out there, or of the requested branch, read from the repository.
    pub(super) fn missing_worktree_diff(
        mgr: &WorktreeManager,
        worktree_path: &str,
        parsed: &JsonValue,
    ) -> String {
        let requested_branch = parsed
            .get("branch")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        let Some(branch) = mgr.branch_for_missing_worktree(worktree_path, requested_branch) else {
            return Self::missing_worktree_error(mgr, worktree_path);
        };
        let rel_file = parsed
            .get("file_path")
            .or_else(|| parsed.get("path_rel"))
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let max_bytes = parsed
            .get("max_bytes")
            .and_then(JsonValue::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .map_or(DEFAULT_DIFF_MAX_BYTES, |n| {
                n.clamp(MIN_DIFF_MAX_BYTES, MAX_DIFF_MAX_BYTES)
            });
        let diff = mgr
            .inspect_branch_without_worktree(&branch, worktree_path)
            .map_err(|err| err.to_string())
            .and_then(|info| {
                mgr.capture_branch_unified_diff(&branch, &info.base_branch, rel_file, max_bytes)
                    .map(|diff| (info, diff))
            });
        match diff {
            Ok((info, diff)) => Self::branch_diff_json(&info, &diff),
            Err(err) => JsonObjectBuilder::new()
                .str("status", "error")
                .str("error", &err)
                .build_string(),
        }
    }

    /// The `/api/worktree/diff` response for `info`, marked as read without its worktree.
    fn branch_diff_json(info: &WorktreeInfo, diff: &str) -> String {
        let files = info
            .modified_files
            .iter()
            .map(|file| JsonValue::Str(file.clone()))
            .collect();
        let stats = info
            .file_stats
            .iter()
            .map(|stat| {
                JsonObjectBuilder::new()
                    .str("path", &stat.path)
                    .num_u64("additions", u64::from(stat.additions))
                    .num_u64("deletions", u64::from(stat.deletions))
                    .str("status", &stat.status)
                    .bool_val("uncommitted", stat.uncommitted)
                    .bool_val("staged", stat.staged)
                    .build()
            })
            .collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .str("branch", &info.branch)
            .str("path", &info.path)
            .str("worktree_path", &info.path)
            .str("diff", diff)
            .str("unified_diff", diff)
            .num_u64("additions", u64::from(info.additions))
            .num_u64("deletions", u64::from(info.deletions))
            .val("modified_files", JsonValue::Array(files))
            .val("file_stats", JsonValue::Array(stats))
            .bool_val("worktree_missing", true)
            .build_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DesktopAppState;
    use agent_kanban_core::json::escape_json_str;
    use agent_kanban_core::worktree::ReclaimOutcome;
    use std::path::PathBuf;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    struct Fixture {
        base: PathBuf,
        repo: PathBuf,
        state: DesktopAppState,
        wt: WorktreeInfo,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    impl Fixture {
        fn post(&self, route: &str, body: &str) -> JsonValue {
            let resp = LocalBridgeServer::route_request(&self.state, "POST", route, body);
            JsonValue::parse(&resp).unwrap()
        }

        fn worktree_json(&self) -> String {
            escape_json_str(&self.wt.path)
        }
    }

    fn str_field<'a>(value: &'a JsonValue, key: &str) -> &'a str {
        value.get(key).and_then(JsonValue::as_str).unwrap_or_default()
    }

    /// A reclaimed session worktree whose pushed branch adds `feature.txt`, next to uncommitted
    /// work of the main checkout's own in `README.md` and `main-wip.txt`.
    fn reclaimed_session(tag: &str) -> Fixture {
        let base = std::env::temp_dir().join(format!(
            "chiasma-missing-worktree-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = base.join("repo");
        let origin = base.join("origin.git");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "--bare", "-b", "main"]);
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@chiasma.dev"]);
        git(&repo, &["config", "user.name", "Chiasma Test"]);
        git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        std::fs::write(repo.join("README.md"), "one\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);
        git(&repo, &["push", "-u", "origin", "main"]);

        let state = DesktopAppState::new(&repo.to_string_lossy());
        let mgr = state.current_worktree_mgr();
        let wt = mgr
            .ensure_worktree(&mgr.compute_worktree_spec(
                "session-1797300000001",
                "Reclaimed diff",
                "main",
            ))
            .unwrap();
        let wt_path = Path::new(&wt.path);
        std::fs::write(wt_path.join("feature.txt"), "feature\n").unwrap();
        git(wt_path, &["add", "."]);
        git(wt_path, &["commit", "-m", "feature"]);
        git(wt_path, &["push", "-u", "origin", &wt.branch]);
        assert!(matches!(
            mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::Reclaimed { .. }
        ));
        std::fs::write(repo.join("README.md"), "one\nmain checkout edit\n").unwrap();
        std::fs::write(repo.join("main-wip.txt"), "wip\n").unwrap();
        Fixture {
            base,
            repo,
            state,
            wt,
        }
    }

    fn assert_shows_branch_diff(fx: &Fixture, route: &str) {
        let body = format!(
            r#"{{"worktree_path":"{}","branch":"{}"}}"#,
            fx.worktree_json(),
            fx.wt.branch
        );
        let diff = fx.post(route, &body);
        assert_eq!(str_field(&diff, "status"), "ok", "{route}");
        assert_eq!(str_field(&diff, "branch"), fx.wt.branch, "{route}");
        assert_eq!(str_field(&diff, "worktree_path"), fx.wt.path, "{route}");
        let files: Vec<&str> = diff
            .get("modified_files")
            .and_then(JsonValue::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(JsonValue::as_str)
            .collect();
        assert_eq!(files, ["feature.txt"], "{route}");
        let unified = str_field(&diff, "unified_diff");
        assert!(unified.contains("+feature"), "{route}: {unified}");
        assert!(!unified.contains("main checkout edit"), "{route}: {unified}");
    }

    #[test]
    fn test_diff_of_a_reclaimed_worktree_shows_its_branch_not_the_main_checkout() {
        let fx = reclaimed_session("diff");
        assert_shows_branch_diff(&fx, "/api/worktree/diff");
        assert_shows_branch_diff(&fx, "/api/git/worktree-diff");
        let one_file = fx.post(
            "/api/worktree/diff",
            &format!(
                r#"{{"worktree_path":"{}","file_path":"feature.txt"}}"#,
                fx.worktree_json()
            ),
        );
        assert!(str_field(&one_file, "diff").contains("+feature"));
    }

    #[test]
    fn test_writes_to_a_reclaimed_worktree_are_refused_and_leave_the_main_checkout_alone() {
        let fx = reclaimed_session("writes");
        let head = git(&fx.repo, &["rev-parse", "HEAD"]);
        let wt_json = fx.worktree_json();
        let requests = [
            (
                "/api/worktree/discard-file",
                format!(r#"{{"worktree_path":"{wt_json}","file_path":"README.md"}}"#),
            ),
            (
                "/api/worktree/stage",
                format!(r#"{{"worktree_path":"{wt_json}","paths":["main-wip.txt"],"stage":true}}"#),
            ),
            (
                "/api/worktree/commit",
                format!(r#"{{"worktree_path":"{wt_json}","message":"must not land on main"}}"#),
            ),
        ];
        for (route, body) in &requests {
            let refused = fx.post(route, body);
            assert_eq!(str_field(&refused, "status"), "error", "{route}");
            assert!(str_field(&refused, "error").contains("片付け済み"), "{route}");
        }
        assert_eq!(
            std::fs::read_to_string(fx.repo.join("README.md")).unwrap(),
            "one\nmain checkout edit\n"
        );
        assert_eq!(git(&fx.repo, &["diff", "--cached", "--name-only"]), "");
        assert_eq!(git(&fx.repo, &["rev-parse", "HEAD"]), head);
    }

    #[test]
    fn test_diff_of_a_path_that_never_held_a_worktree_is_an_error() {
        let fx = reclaimed_session("unknown");
        let never = escape_json_str(&fx.repo.join(".worktrees/never-created").to_string_lossy());
        let unknown = fx.post(
            "/api/worktree/diff",
            &format!(r#"{{"worktree_path":"{never}"}}"#),
        );
        assert_eq!(str_field(&unknown, "status"), "error");
        assert!(str_field(&unknown, "error").contains("見つかりません"));
    }

    /// The `branch.<name>.chiasmaReclaimedWorktree` records left in the repository.
    fn reclaim_records(repo: &Path) -> String {
        let out = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(repo)
            .args(["config", "--get-regexp", "chiasmareclaimedworktree"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A session worktree whose branch adds `file`, pushed to `origin` when `push` is set.
    fn session_worktree(fx: &Fixture, card_id: &str, file: &str, push: bool) -> WorktreeInfo {
        let mgr = fx.state.current_worktree_mgr();
        let wt = mgr
            .ensure_worktree(&mgr.compute_worktree_spec(card_id, file, "main"))
            .unwrap();
        let wt_path = Path::new(&wt.path);
        std::fs::write(wt_path.join(file), "session work\n").unwrap();
        git(wt_path, &["add", "."]);
        git(wt_path, &["commit", "-m", file]);
        if push {
            git(wt_path, &["push", "-u", "origin", &wt.branch]);
        }
        wt
    }

    /// What "baseへマージ" sends for `wt` while merged worktrees are cleaned up. The worktree path
    /// is left out when the board has no such session, as for a quick session while an Epic exists.
    fn merge_and_clean_up(
        fx: &Fixture,
        wt: &WorktreeInfo,
        card_id: &str,
        send_path: bool,
    ) -> JsonValue {
        let branch = format!(r#"{{"branch":"{}","base_branch":"main"}}"#, wt.branch);
        let checked = fx.post("/api/worktree/merge-check", &branch);
        assert_eq!(str_field(&checked, "status"), "ok", "{checked:?}");
        let merged = fx.post("/api/worktree/merge", &branch);
        assert_eq!(str_field(&merged, "status"), "ok", "{merged:?}");
        let mut remove = JsonObjectBuilder::new()
            .str("branch", &wt.branch)
            .str("card_id", card_id)
            .bool_val("delete_branch", true);
        if send_path {
            remove = remove.str("worktree_path", &wt.path);
        }
        fx.post("/api/worktree/remove", &remove.build_string())
    }

    #[test]
    fn test_merging_a_reclaimed_worktree_deletes_its_branch_and_record_like_a_live_one() {
        let fx = reclaimed_session("merge");
        let live = session_worktree(&fx, "session-1797300000002", "live.txt", false);
        let by_branch = session_worktree(&fx, "session-1797300000003", "by-branch.txt", true);
        assert!(matches!(
            fx.state
                .current_worktree_mgr()
                .reclaim_worktree(&by_branch.path)
                .unwrap(),
            ReclaimOutcome::Reclaimed { .. }
        ));

        for (wt, card_id, send_path) in [
            (&live, "session-1797300000002", true),
            (&fx.wt, "session-1797300000001", true),
            (&by_branch, "session-1797300000003", false),
        ] {
            let removed = merge_and_clean_up(&fx, wt, card_id, send_path);
            assert_eq!(str_field(&removed, "status"), "ok", "{}: {removed:?}", wt.branch);
            assert!(!Path::new(&wt.path).exists(), "{}", wt.path);
            assert_eq!(git(&fx.repo, &["branch", "--list", &wt.branch]), "", "{}", wt.branch);
        }
        assert_eq!(reclaim_records(&fx.repo), "");
        let worktrees = git(&fx.repo, &["worktree", "list", "--porcelain"]);
        assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
        for file in ["feature.txt", "live.txt", "by-branch.txt"] {
            assert!(fx.repo.join(file).exists(), "{file} is merged");
        }
        assert_eq!(
            std::fs::read_to_string(fx.repo.join("README.md")).unwrap(),
            "one\nmain checkout edit\n"
        );
    }

    #[test]
    fn test_removing_a_reclaimed_worktree_keeps_the_branch_when_asked() {
        let fx = reclaimed_session("keep-branch");
        let kept = fx.post(
            "/api/worktree/remove",
            &format!(
                r#"{{"worktree_path":"{}","branch":"{}","keep_branch":true}}"#,
                fx.worktree_json(),
                fx.wt.branch
            ),
        );
        assert_eq!(str_field(&kept, "status"), "ok", "{kept:?}");
        assert_ne!(git(&fx.repo, &["branch", "--list", &fx.wt.branch]), "");
        assert_eq!(reclaim_records(&fx.repo), "");
    }

    #[test]
    fn test_removing_a_reclaimed_worktree_reports_a_branch_it_cannot_delete() {
        let fx = reclaimed_session("in-use");
        let elsewhere = fx.repo.join(".worktrees/checked-out-by-hand");
        git(
            &fx.repo,
            &["worktree", "add", elsewhere.to_str().unwrap(), &fx.wt.branch],
        );
        let refused = fx.post(
            "/api/worktree/remove",
            &format!(
                r#"{{"worktree_path":"{}","branch":"{}","delete_branch":true}}"#,
                fx.worktree_json(),
                fx.wt.branch
            ),
        );
        assert_eq!(str_field(&refused, "status"), "error", "{refused:?}");
        assert!(!str_field(&refused, "error").is_empty());
        assert!(elsewhere.join("feature.txt").exists(), "the other worktree stays");
        assert_ne!(git(&fx.repo, &["branch", "--list", &fx.wt.branch]), "");
    }
}
