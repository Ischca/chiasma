//! Diffs of a session branch whose worktree directory is gone.
//!
//! `reclaim_worktree` removes a worktree only when nothing in it is uncommitted, so the branch
//! against its merge-base with the base branch is everything the worktree showed. These diffs are
//! read in the repository itself, without checking the branch out.

use super::{normalize_renamed_path, WorktreeError, WorktreeManager};
use crate::models::{WorktreeFileStat, WorktreeInfo};
use std::path::Path;

impl WorktreeManager {
    /// The branch to show for `worktree_path` once its directory is gone: the branch
    /// `reclaim_worktree` removed from there, else `fallback_branch` when it is a local branch.
    /// `None` while the path exists, or when neither branch is there.
    #[must_use]
    pub fn branch_for_missing_worktree(
        &self,
        worktree_path: &str,
        fallback_branch: &str,
    ) -> Option<String> {
        let path = worktree_path.trim();
        if path.is_empty() || Path::new(path).exists() {
            return None;
        }
        self.recorded_reclaimed_branch(path).or_else(|| {
            let branch = fallback_branch.trim();
            self.branch_exists(branch).then(|| branch.to_string())
        })
    }

    /// The diff stats of `branch` against its merge-base with the default branch, as
    /// `inspect_live_worktree` reports a clean worktree of that branch at `worktree_path`.
    ///
    /// # Errors
    /// Returns an error when git cannot compute the diff.
    pub fn inspect_branch_without_worktree(
        &self,
        branch: &str,
        worktree_path: &str,
    ) -> Result<WorktreeInfo, WorktreeError> {
        let (_, _, base_branch) = self.detect_git_metadata();
        let mut info = WorktreeInfo {
            branch: branch.to_string(),
            base_branch,
            path: worktree_path.to_string(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        };
        let Some(merge_base) = self.branch_merge_base(branch, &info.base_branch) else {
            return Ok(info);
        };
        let tip = branch_ref(branch);
        let out = Self::run_git(&self.repo_root, &["diff", "--numstat", &merge_base, &tip])?;
        if !out.status.success() {
            return Err(WorktreeError::GitCommandFailed(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut fields = line.splitn(3, '\t');
            let (Some(added), Some(deleted), Some(raw_path)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let path = normalize_renamed_path(raw_path);
            if path.is_empty()
                || Self::is_ephemeral_runtime_path(&path)
                || info.modified_files.contains(&path)
            {
                continue;
            }
            let additions = added.parse::<u32>().unwrap_or(0);
            let deletions = deleted.parse::<u32>().unwrap_or(0);
            info.additions = info.additions.saturating_add(additions);
            info.deletions = info.deletions.saturating_add(deletions);
            info.modified_files.push(path.clone());
            info.file_stats.push(WorktreeFileStat {
                path,
                additions,
                deletions,
                status: "M".to_string(),
                uncommitted: false,
                staged: false,
            });
        }
        Ok(info)
    }

    /// The unified diff of `branch` against its merge-base with `base_branch` (else `main` or
    /// `master`), limited to `rel_file` when given and capped at `max_bytes` as in
    /// `capture_unified_diff`.
    ///
    /// # Errors
    /// Returns an error when `rel_file` is not a plain relative path or git cannot compute the diff.
    pub fn capture_branch_unified_diff(
        &self,
        branch: &str,
        base_branch: &str,
        rel_file: Option<&str>,
        max_bytes: usize,
    ) -> Result<String, String> {
        let rel_file = rel_file
            .map(Self::validate_relative_path_syntax)
            .transpose()?;
        let Some(merge_base) = self.branch_merge_base(branch, base_branch) else {
            return Ok(String::new());
        };
        let tip = branch_ref(branch);
        let mut args = vec!["diff", merge_base.as_str(), tip.as_str()];
        if let Some(rel_file) = rel_file {
            args.extend(["--", rel_file]);
        }
        let out = Self::run_git(&self.repo_root, &args).map_err(|err| err.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let diff = String::from_utf8_lossy(&out.stdout).into_owned();
        if diff.len() <= max_bytes {
            return Ok(diff);
        }
        Ok(format!(
            "{}\n... [diff truncated]",
            crate::truncate_utf8_bytes(&diff, max_bytes)
        ))
    }

    /// The merge-base of `branch` with the first of `base_branch`, `main` and `master` that has one.
    fn branch_merge_base(&self, branch: &str, base_branch: &str) -> Option<String> {
        let tip = branch_ref(branch);
        [base_branch, "main", "master"]
            .into_iter()
            .filter(|base| !base.is_empty() && !base.starts_with('-') && *base != branch)
            .find_map(|base| {
                let out = Self::run_git(&self.repo_root, &["merge-base", base, &tip]).ok()?;
                let merge_base = String::from_utf8_lossy(&out.stdout).trim().to_string();
                (out.status.success() && !merge_base.is_empty()).then_some(merge_base)
            })
    }
}

fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::ReclaimOutcome;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git should start");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    struct Fixture {
        base: PathBuf,
        repo: PathBuf,
        mgr: WorktreeManager,
        wt: WorktreeInfo,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    /// Repo on `main` pushed to a local bare `origin`, with a session worktree whose pushed
    /// branch adds `feature.txt` and edits `README.md`.
    fn fixture(tag: &str) -> Fixture {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("chiasma-branch-diff-{tag}-{nanos}"));
        let repo = base.join("repo");
        let origin = base.join("origin.git");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "--bare", "-b", "main"]);
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@chiasma.dev"]);
        git(&repo, &["config", "user.name", "Chiasma Test"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        fs::write(repo.join("README.md"), "one\ntwo\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);
        git(&repo, &["push", "-u", "origin", "main"]);
        let mgr = WorktreeManager::new(&repo, repo.join(".worktrees"));
        let spec = mgr.compute_worktree_spec("session-1797200000001", "Show reclaimed diff", "main");
        let wt = mgr.ensure_worktree(&spec).unwrap();
        let wt_path = Path::new(&wt.path);
        fs::write(wt_path.join("feature.txt"), "a\nb\nc\n").unwrap();
        fs::write(wt_path.join("README.md"), "one\nTWO\n").unwrap();
        git(wt_path, &["add", "."]);
        git(wt_path, &["commit", "-m", "feature"]);
        git(wt_path, &["push", "-u", "origin", &wt.branch]);
        Fixture {
            base,
            repo,
            mgr,
            wt,
        }
    }

    #[test]
    fn test_reclaimed_worktree_diff_matches_what_the_worktree_showed() {
        let fx = fixture("same");
        let mut live = fx.wt.clone();
        fx.mgr.inspect_live_worktree(&mut live).unwrap();
        let live_diff = fx.mgr.capture_unified_diff(&fx.wt.path, 262_144).unwrap();
        assert!(live_diff.contains("feature.txt"), "{live_diff}");
        assert_eq!(
            fx.mgr.reclaim_worktree(&fx.wt.path).unwrap(),
            ReclaimOutcome::Reclaimed {
                branch: Some(fx.wt.branch.clone())
            }
        );
        // Work in the main checkout that the session's diff must not show.
        fs::write(fx.repo.join("README.md"), "one\ntwo\nmain checkout edit\n").unwrap();
        fs::write(fx.repo.join("main-wip.txt"), "wip\n").unwrap();

        let branch = fx.mgr.branch_for_missing_worktree(&fx.wt.path, "").unwrap();
        assert_eq!(branch, fx.wt.branch);
        let shown = fx
            .mgr
            .inspect_branch_without_worktree(&branch, &fx.wt.path)
            .unwrap();
        assert_eq!(shown.modified_files, live.modified_files);
        assert_eq!(
            (shown.additions, shown.deletions),
            (live.additions, live.deletions)
        );
        assert!(shown.file_stats.iter().all(|s| !s.uncommitted && !s.staged));
        let diff = fx
            .mgr
            .capture_branch_unified_diff(&branch, &shown.base_branch, None, 262_144)
            .unwrap();
        assert_eq!(diff, live_diff);
        let readme = fx
            .mgr
            .capture_branch_unified_diff(&branch, &shown.base_branch, Some("README.md"), 262_144)
            .unwrap();
        assert!(readme.contains("+TWO"), "{readme}");
        assert!(!readme.contains("feature.txt"), "{readme}");
        assert!(!readme.contains("main checkout edit"), "{readme}");
    }

    #[test]
    fn test_missing_worktree_without_record_falls_back_to_an_existing_branch() {
        let fx = fixture("fallback");
        let (path, branch) = (fx.wt.path.as_str(), fx.wt.branch.as_str());
        assert_eq!(fx.mgr.branch_for_missing_worktree(path, branch), None);

        // Removed without chiasma, so only a branch the caller names, while it exists, is shown.
        git(&fx.repo, &["worktree", "remove", "--force", path]);
        assert_eq!(fx.mgr.branch_for_missing_worktree(path, ""), None);
        assert_eq!(
            fx.mgr.branch_for_missing_worktree(path, branch).as_deref(),
            Some(branch)
        );
        assert_eq!(fx.mgr.branch_for_missing_worktree(path, "no-such-branch"), None);
        assert_eq!(fx.mgr.branch_for_missing_worktree(path, "--output=x"), None);

        assert!(fx
            .mgr
            .capture_branch_unified_diff(branch, "main", Some("../outside.txt"), 4096)
            .is_err());
        let capped = fx
            .mgr
            .capture_branch_unified_diff(branch, "main", None, 16)
            .unwrap();
        assert!(capped.ends_with("\n... [diff truncated]"), "{capped}");
        assert!(fx
            .mgr
            .inspect_branch_without_worktree("main", path)
            .unwrap()
            .modified_files
            .is_empty());
    }
}
