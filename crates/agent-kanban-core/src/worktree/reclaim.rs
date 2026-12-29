//! Disk-only cleanup of finished session worktrees.
//!
//! A reclaimed worktree loses its directory, and the build output inside it, but keeps its
//! branch. The branch remembers where it was checked out (`branch.<name>.chiasmaReclaimedWorktree`),
//! so the next `ensure_worktree` for that path checks the same branch out there again.

use super::{normalize_renamed_path, WorktreeError, WorktreeManager};
use crate::models::WorktreeInfo;
use std::fs;
use std::path::{Path, PathBuf};

const RECLAIMED_WORKTREE_KEY: &str = "chiasmaReclaimedWorktree";

/// Files git keeps in a worktree's git dir while an operation is half done.
const IN_PROGRESS_MARKERS: [&str; 6] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "rebase-merge",
    "rebase-apply",
    "BISECT_LOG",
];

/// `origin`'s default branch when `refs/remotes/origin/HEAD` is not set.
const REMOTE_DEFAULT_FALLBACKS: [&str; 2] =
    ["refs/remotes/origin/main", "refs/remotes/origin/master"];

/// How many commits of `origin`'s default branch since HEAD forked from it, oldest first among
/// those that touch a file HEAD changes, are looked at for one that took HEAD's changes in.
const MERGED_COMMIT_SCAN_LIMIT: usize = 32;

/// What `WorktreeManager::reclaim_worktree` did with a worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReclaimOutcome {
    /// The directory was removed. The branch, if one was checked out, is kept.
    Reclaimed { branch: Option<String> },
    /// No worktree of this repository at that path inside the worktrees directory.
    NotFound,
    /// Kept: uncommitted changes, or a merge, rebase, cherry-pick, revert or bisect in progress.
    KeptUncommitted,
    /// Kept: HEAD has commits that no remote-tracking branch contains, and no commit of `origin`'s
    /// default branch was found to have all their changes either.
    KeptUnpushed { commits: u32 },
}

impl ReclaimOutcome {
    /// Stable identifier for bridge responses.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Reclaimed { .. } => "reclaimed",
            Self::NotFound => "not_found",
            Self::KeptUncommitted => "kept_uncommitted",
            Self::KeptUnpushed { .. } => "kept_unpushed",
        }
    }
}

/// One entry of `git worktree list --porcelain`.
struct RegisteredWorktree {
    path: PathBuf,
    branch: Option<String>,
}

fn parse_worktree_porcelain(text: &str) -> Vec<RegisteredWorktree> {
    let mut entries: Vec<RegisteredWorktree> = Vec::new();
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            entries.push(RegisteredWorktree {
                path: PathBuf::from(path),
                branch: None,
            });
        } else if let (Some(entry), Some(branch_ref)) =
            (entries.last_mut(), line.strip_prefix("branch "))
        {
            let short = branch_ref.strip_prefix("refs/heads/").unwrap_or(branch_ref);
            entry.branch = Some(short.to_string());
        }
    }
    entries
}

/// Canonical form of `path`, resolving only the parent when the path itself no longer exists.
fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            fs::canonicalize(parent).map_or_else(|_| path.to_path_buf(), |p| p.join(name))
        }
        _ => path.to_path_buf(),
    }
}

fn git_failure(out: &std::process::Output) -> WorktreeError {
    WorktreeError::GitCommandFailed(String::from_utf8_lossy(&out.stderr).trim().to_string())
}

impl WorktreeManager {
    /// Removes a worktree directory to free disk space while keeping its branch, so the session
    /// can check it out again later. Only touches worktrees of this repository inside
    /// `worktrees_base_dir`, and keeps any that still hold work nobody else has: uncommitted
    /// changes (chiasma's own runtime files aside, as in `inspect_live_worktree`), an operation in
    /// progress, or commits no remote-tracking branch contains. Such commits do not count when
    /// `origin`'s default branch took all their changes in, even if later commits there changed
    /// the same lines again: a squash- or rebase-merged PR whose branch was deleted, then pruned
    /// from the remote-tracking branches, leaves them behind.
    ///
    /// # Errors
    /// Returns an error when git cannot list, inspect or remove the worktree.
    pub fn reclaim_worktree(&self, worktree_path: &str) -> Result<ReclaimOutcome, WorktreeError> {
        let Some(registered) = self.registered_worktree_in_base(worktree_path)? else {
            return Ok(ReclaimOutcome::NotFound);
        };
        let wt_path = registered.path.as_path();
        if Self::has_uncommitted_work(wt_path)? {
            return Ok(ReclaimOutcome::KeptUncommitted);
        }
        let commits = Self::count_unpushed_commits(wt_path)?;
        if commits > 0 && !Self::is_merged_into_remote_default(wt_path) {
            return Ok(ReclaimOutcome::KeptUnpushed { commits });
        }
        if let Some(branch) = registered.branch.as_deref() {
            self.remember_reclaimed_branch(branch, wt_path)?;
        }
        if let Err(err) = self.remove_worktree(&wt_path.to_string_lossy(), true) {
            if let Some(branch) = registered.branch.as_deref() {
                self.forget_reclaimed_branch(branch);
            }
            return Err(err);
        }
        Ok(ReclaimOutcome::Reclaimed {
            branch: registered.branch,
        })
    }

    /// Checks out again the branch `reclaim_worktree` removed from `worktree_path`, at that path.
    /// `None` when nothing reclaimed is waiting there.
    #[must_use]
    pub fn restore_reclaimed_worktree(
        &self,
        worktree_path: &str,
    ) -> Option<Result<WorktreeInfo, WorktreeError>> {
        let path = worktree_path.trim();
        let branch = self.reclaimed_branch_at(path)?;
        let (_, _, base_branch) = self.detect_git_metadata();
        let restored = WorktreeInfo {
            branch,
            base_branch,
            path: path.to_string(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        };
        Some(self.restore_reclaimed_spec(&restored))
    }

    /// Finishes removing the worktree `reclaim_worktree` freed at `worktree_path`, to the end
    /// `remove_worktree_with_options` brings a live one to. Its directory is gone already, so this
    /// deletes the branch that was checked out there when `delete_branch` is set, and the record of
    /// where it was. Returns that branch, or `None` when nothing reclaimed is recorded there. When
    /// git cannot delete the branch, as when another worktree has it checked out, the result is an
    /// error and the record stays.
    #[must_use]
    pub fn remove_reclaimed_worktree(
        &self,
        worktree_path: &str,
        delete_branch: bool,
    ) -> Option<Result<String, WorktreeError>> {
        let branch = self.recorded_reclaimed_branch(worktree_path)?;
        Some(
            self.drop_reclaimed_branch(&branch, delete_branch)
                .map(|()| branch),
        )
    }

    /// Where `reclaim_worktree` removed `branch`'s worktree from, while that path is still free.
    #[must_use]
    pub fn reclaimed_worktree_path(&self, branch: &str) -> Option<String> {
        if !self.branch_exists(branch) {
            return None;
        }
        let key = format!("branch.{branch}.{RECLAIMED_WORKTREE_KEY}");
        Self::git_stdout(&self.repo_root, &["config", "--get", &key])
            .filter(|path| !Path::new(path).exists())
    }

    fn drop_reclaimed_branch(&self, branch: &str, delete_branch: bool) -> Result<(), WorktreeError> {
        if delete_branch && !matches!(branch, "main" | "master") {
            let out = Self::run_git(&self.repo_root, &["branch", "-D", branch])?;
            if !out.status.success() {
                return Err(git_failure(&out));
            }
        }
        self.forget_reclaimed_branch(branch);
        Ok(())
    }

    /// `spec` pointed at the branch `reclaim_worktree` removed from `spec.path`, when that path is
    /// free again and the branch still exists without being checked out anywhere else.
    pub(super) fn reclaimed_spec(&self, spec: &WorktreeInfo) -> Option<WorktreeInfo> {
        let branch = self.reclaimed_branch_at(&spec.path)?;
        Some(WorktreeInfo {
            branch,
            ..spec.clone()
        })
    }

    pub(super) fn restore_reclaimed_spec(
        &self,
        restored: &WorktreeInfo,
    ) -> Result<WorktreeInfo, WorktreeError> {
        let live = self.ensure_worktree_at(restored)?;
        self.forget_reclaimed_branch(&restored.branch);
        Ok(live)
    }

    fn registered_worktrees(&self) -> Result<Vec<RegisteredWorktree>, WorktreeError> {
        let out = Self::run_git(&self.repo_root, &["worktree", "list", "--porcelain"])?;
        if !out.status.success() {
            return Err(git_failure(&out));
        }
        Ok(parse_worktree_porcelain(&String::from_utf8_lossy(
            &out.stdout,
        )))
    }

    fn registered_worktree_in_base(
        &self,
        worktree_path: &str,
    ) -> Result<Option<RegisteredWorktree>, WorktreeError> {
        let trimmed = worktree_path.trim();
        let (Ok(target), Ok(base)) = (
            fs::canonicalize(trimmed),
            fs::canonicalize(&self.worktrees_base_dir),
        ) else {
            return Ok(None);
        };
        if trimmed.is_empty() || target == base || !target.starts_with(&base) {
            return Ok(None);
        }
        Ok(self
            .registered_worktrees()?
            .into_iter()
            .find(|wt| normalize_path(&wt.path) == target))
    }

    fn has_uncommitted_work(wt_path: &Path) -> Result<bool, WorktreeError> {
        let status = Self::run_git(wt_path, &["status", "--porcelain", "-uall"])?;
        if !status.status.success() {
            return Err(git_failure(&status));
        }
        let dirty = String::from_utf8_lossy(&status.stdout)
            .lines()
            .filter_map(|line| line.get(3..))
            .map(normalize_renamed_path)
            .any(|path| !path.is_empty() && !Self::is_ephemeral_or_runtime_symlink(wt_path, &path));
        if dirty {
            return Ok(true);
        }
        let git_dir = Self::run_git(wt_path, &["rev-parse", "--absolute-git-dir"])?;
        if !git_dir.status.success() {
            return Err(git_failure(&git_dir));
        }
        let git_dir = PathBuf::from(String::from_utf8_lossy(&git_dir.stdout).trim());
        Ok(IN_PROGRESS_MARKERS
            .iter()
            .any(|marker| git_dir.join(marker).exists()))
    }

    fn count_unpushed_commits(wt_path: &Path) -> Result<u32, WorktreeError> {
        let out = Self::run_git(
            wt_path,
            &["rev-list", "--count", "HEAD", "--not", "--remotes"],
        )?;
        if !out.status.success() {
            return Err(git_failure(&out));
        }
        let count = String::from_utf8_lossy(&out.stdout);
        count.trim().parse::<u32>().map_err(|err| {
            WorktreeError::GitCommandFailed(format!(
                "unexpected rev-list count '{}': {}",
                count.trim(),
                err
            ))
        })
    }

    /// Whether `origin`'s default branch took in every change HEAD makes: merging HEAD into its
    /// tip, or into one of its commits since HEAD forked from it, leaves that commit's tree as it
    /// is. Once later commits change the same lines again, merging into the tip conflicts or
    /// changes the tree, and only the commit a squash or rebase merge left tells. `false` when
    /// that branch is unknown, git predates `merge-tree --write-tree` (2.38), or no commit looked
    /// at has all the changes.
    fn is_merged_into_remote_default(wt_path: &Path) -> bool {
        let Some(default_ref) = Self::remote_default_ref(wt_path) else {
            return false;
        };
        let tip_tree =
            Self::git_stdout(wt_path, &["rev-parse", &format!("{default_ref}^{{tree}}")]);
        tip_tree.is_some_and(|tree| Self::has_every_change_of_head(wt_path, &default_ref, &tree))
            || Self::merged_since_fork(wt_path, &default_ref)
    }

    /// Whether merging HEAD into `commit` leaves `tree`, the tree of `commit`, as it is: `commit`
    /// already has every change HEAD makes. `false` when the merge conflicts.
    fn has_every_change_of_head(wt_path: &Path, commit: &str, tree: &str) -> bool {
        Self::git_stdout(wt_path, &["merge-tree", "--write-tree", commit, "HEAD"])
            .is_some_and(|merged| merged.lines().next() == Some(tree))
    }

    /// Whether a commit of `default_ref` since HEAD forked from it has every change HEAD makes, as
    /// the commit a squash merge leaves, or the last one a rebase merge leaves, does. Such a commit
    /// touches a file HEAD changes, so only those commits are looked at, the oldest
    /// `MERGED_COMMIT_SCAN_LIMIT` of them.
    fn merged_since_fork(wt_path: &Path, default_ref: &str) -> bool {
        let Some(fork) = Self::git_stdout(wt_path, &["merge-base", "HEAD", default_ref]) else {
            return false;
        };
        let paths = Self::paths_changed_since(wt_path, &fork);
        if paths.is_empty() {
            return false;
        }
        let range = format!("{fork}..{default_ref}");
        let mut args = vec![
            "--literal-pathspecs",
            "log",
            "--no-merges",
            "--no-show-signature",
            "--format=%H %T",
            range.as_str(),
            "--",
        ];
        args.extend(paths.iter().map(String::as_str));
        let Some(log) = Self::git_stdout(wt_path, &args) else {
            return false;
        };
        log.lines()
            .rev()
            .take(MERGED_COMMIT_SCAN_LIMIT)
            .filter_map(|line| line.split_once(' '))
            .any(|(commit, tree)| Self::has_every_change_of_head(wt_path, commit, tree))
    }

    /// Paths HEAD changes since `fork`, a rename counting as both its old and its new path.
    fn paths_changed_since(wt_path: &Path, fork: &str) -> Vec<String> {
        let args = ["diff", "--name-only", "--no-renames", "-z", fork, "HEAD"];
        let Some(out) = Self::run_git(wt_path, &args)
            .ok()
            .filter(|out| out.status.success())
        else {
            return Vec::new();
        };
        String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// `origin`'s default branch as a remote-tracking ref, such as `refs/remotes/origin/main`.
    fn remote_default_ref(wt_path: &Path) -> Option<String> {
        Self::git_stdout(
            wt_path,
            &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        )
        .into_iter()
        .chain(REMOTE_DEFAULT_FALLBACKS.map(String::from))
        .find(|candidate| {
            let commit = format!("{candidate}^{{commit}}");
            Self::git_stdout(wt_path, &["rev-parse", "--verify", "--quiet", &commit]).is_some()
        })
    }

    /// Trimmed output of a git command that succeeded and printed something.
    fn git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
        let out = Self::run_git(dir, args)
            .ok()
            .filter(|out| out.status.success())?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    fn remember_reclaimed_branch(&self, branch: &str, wt_path: &Path) -> Result<(), WorktreeError> {
        let key = format!("branch.{branch}.{RECLAIMED_WORKTREE_KEY}");
        let value = normalize_path(wt_path).to_string_lossy().into_owned();
        let out = Self::run_git(&self.repo_root, &["config", &key, &value])?;
        if !out.status.success() {
            return Err(git_failure(&out));
        }
        Ok(())
    }

    fn forget_reclaimed_branch(&self, branch: &str) {
        let key = format!("branch.{branch}.{RECLAIMED_WORKTREE_KEY}");
        let _ = Self::run_git(&self.repo_root, &["config", "--unset-all", &key]);
    }

    /// The branch checked out again when `worktree_path` is restored: the recorded one, unless
    /// another worktree has it checked out.
    fn reclaimed_branch_at(&self, worktree_path: &str) -> Option<String> {
        let branch = self.recorded_reclaimed_branch(worktree_path)?;
        let checked_out = self
            .registered_worktrees()
            .ok()?
            .iter()
            .any(|wt| wt.branch.as_deref() == Some(branch.as_str()));
        (!checked_out).then_some(branch)
    }

    /// The branch `reclaim_worktree` removed from `worktree_path`, while that path is gone and the
    /// branch still exists.
    pub(super) fn recorded_reclaimed_branch(&self, worktree_path: &str) -> Option<String> {
        let trimmed = worktree_path.trim();
        if trimmed.is_empty() || Path::new(trimmed).exists() {
            return None;
        }
        let target = normalize_path(Path::new(trimmed));
        let variable = RECLAIMED_WORKTREE_KEY.to_ascii_lowercase();
        let pattern = format!(r"^branch\..+\.{variable}$");
        let out =
            Self::run_git(&self.repo_root, &["config", "-z", "--get-regexp", &pattern]).ok()?;
        if !out.status.success() {
            return None;
        }
        let records = String::from_utf8_lossy(&out.stdout).into_owned();
        let suffix = format!(".{variable}");
        let branch = records
            .split('\0')
            .filter_map(|record| record.split_once('\n'))
            .find(|(_, recorded)| normalize_path(Path::new(recorded)) == target)
            .and_then(|(key, _)| key.strip_prefix("branch.")?.strip_suffix(suffix.as_str()))?
            .to_string();
        self.branch_exists(&branch).then_some(branch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    fn commit_file(dir: &Path, name: &str, body: &str) {
        fs::write(dir.join(name), body).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-m", &format!("add {name}")]);
    }

    struct Fixture {
        base: PathBuf,
        repo: PathBuf,
        mgr: WorktreeManager,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    /// Repo on `main` pushed to a local bare `origin`, with worktrees under `repo/.worktrees`.
    fn fixture(tag: &str) -> Fixture {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("chiasma-reclaim-{tag}-{nanos}"));
        let repo = base.join("repo");
        let origin = base.join("origin.git");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "--bare", "-b", "main"]);
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@chiasma.dev"]);
        git(&repo, &["config", "user.name", "Chiasma Test"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        git(
            &repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        fs::write(repo.join(".gitignore"), "target/\n").unwrap();
        commit_file(&repo, "a.txt", "a\n");
        git(&repo, &["push", "-u", "origin", "main"]);
        let mgr = WorktreeManager::new(&repo, repo.join(".worktrees"));
        Fixture { base, repo, mgr }
    }

    /// A session worktree whose branch carries one commit pushed to `origin`.
    fn pushed_session_worktree(fx: &Fixture, card_id: &str) -> WorktreeInfo {
        let spec = fx.mgr.compute_worktree_spec(card_id, "Fix reclaim", "main");
        let wt = fx.mgr.ensure_worktree(&spec).unwrap();
        let wt_path = Path::new(&wt.path);
        commit_file(wt_path, "b.txt", "b\n");
        git(wt_path, &["push", "-u", "origin", &wt.branch]);
        wt
    }

    #[test]
    fn test_reclaim_removes_finished_worktree_and_restores_same_branch() {
        let fx = fixture("restore");
        let wt = pushed_session_worktree(&fx, "session-1797000000001");
        let wt_path = Path::new(&wt.path);
        fs::create_dir_all(wt_path.join("target/debug")).unwrap();
        fs::write(wt_path.join("target/debug/app"), "build output").unwrap();
        fs::create_dir_all(wt_path.join(".agent")).unwrap();
        fs::write(wt_path.join(".agent/kanban-task.md"), "# Task").unwrap();
        // The agent moved the session onto a branch of its own choosing.
        git(wt_path, &["switch", "-c", "fix/renamed-by-agent"]);
        git(wt_path, &["push", "-u", "origin", "fix/renamed-by-agent"]);
        let head = git(wt_path, &["rev-parse", "HEAD"]);

        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::Reclaimed {
                branch: Some("fix/renamed-by-agent".to_string())
            }
        );
        assert!(!wt_path.exists());
        assert_eq!(git(&fx.repo, &["rev-parse", "fix/renamed-by-agent"]), head);
        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::NotFound
        );

        // A session re-sending into the same path gets its branch back, not a fresh one.
        let restored = fx
            .mgr
            .ensure_worktree(&fx.mgr.compute_worktree_spec(
                "session-1797000000001",
                "Fix reclaim",
                "main",
            ))
            .unwrap();
        assert_eq!(restored.path, wt.path);
        assert_eq!(restored.branch, "fix/renamed-by-agent");
        assert_eq!(git(wt_path, &["rev-parse", "HEAD"]), head);
        let records = Command::new("git")
            .current_dir(&fx.repo)
            .args(["config", "--get-regexp", "chiasmareclaimedworktree"])
            .output()
            .unwrap();
        assert!(records.stdout.is_empty(), "the restore record is consumed");
    }

    #[test]
    fn test_restore_reclaimed_worktree_by_path_only() {
        let fx = fixture("by-path");
        let wt = pushed_session_worktree(&fx, "quick-1797000000002");
        assert!(fx.mgr.restore_reclaimed_worktree(&wt.path).is_none());
        assert!(matches!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::Reclaimed { .. }
        ));
        let restored = fx
            .mgr
            .restore_reclaimed_worktree(&wt.path)
            .unwrap()
            .unwrap();
        assert_eq!(restored.branch, wt.branch);
        assert!(Path::new(&restored.path).join("b.txt").exists());
    }

    #[test]
    fn test_reclaim_keeps_uncommitted_and_unpushed_work() {
        let fx = fixture("keep");
        let wt = pushed_session_worktree(&fx, "session-1797000000003");
        let wt_path = Path::new(&wt.path);

        fs::write(wt_path.join("b.txt"), "edited\n").unwrap();
        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::KeptUncommitted
        );
        git(wt_path, &["checkout", "--", "b.txt"]);

        fs::write(wt_path.join("new.txt"), "untracked\n").unwrap();
        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::KeptUncommitted
        );
        fs::remove_file(wt_path.join("new.txt")).unwrap();

        commit_file(wt_path, "c.txt", "c\n");
        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::KeptUnpushed { commits: 1 }
        );
        assert!(wt_path.join("c.txt").exists());
        assert!(fx.mgr.reclaimed_branch_at(&wt.path).is_none());
    }

    /// Merges `branch` into `main` as one squash commit and pushes it, as a PR merge on GitHub does.
    fn squash_merge_into_main(fx: &Fixture, branch: &str) {
        git(&fx.repo, &["merge", "--squash", branch]);
        git(&fx.repo, &["commit", "-m", "squash merge"]);
        git(&fx.repo, &["push", "origin", "main"]);
    }

    #[test]
    fn test_reclaim_frees_squash_merged_worktree_whose_branch_was_pruned() {
        let fx = fixture("squash");
        let wt = pushed_session_worktree(&fx, "session-1797000000006");
        let wt_path = Path::new(&wt.path);
        commit_file(wt_path, "c.txt", "c\n");
        git(wt_path, &["push"]);
        squash_merge_into_main(&fx, &wt.branch);
        commit_file(&fx.repo, "d.txt", "d\n");
        git(&fx.repo, &["push", "origin", "main"]);
        // The PR branch is deleted on merge, which drops its remote-tracking branch too.
        git(&fx.repo, &["push", "origin", "--delete", &wt.branch]);
        git(&fx.repo, &["remote", "set-head", "origin", "main"]);
        let head = git(wt_path, &["rev-parse", "HEAD"]);

        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::Reclaimed {
                branch: Some(wt.branch.clone())
            }
        );
        assert!(!wt_path.exists());
        assert_eq!(git(&fx.repo, &["rev-parse", &wt.branch]), head);
    }

    #[test]
    fn test_reclaim_keeps_commits_made_after_the_squash_merge() {
        let fx = fixture("after-squash");
        let wt = pushed_session_worktree(&fx, "session-1797000000007");
        let wt_path = Path::new(&wt.path);
        squash_merge_into_main(&fx, &wt.branch);
        commit_file(wt_path, "c.txt", "c\n");
        git(&fx.repo, &["push", "origin", "--delete", &wt.branch]);

        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::KeptUnpushed { commits: 2 }
        );
        assert!(wt_path.join("c.txt").exists());
    }

    /// Commits `body` as `name` on `main` and pushes it. Stages only that file, so the session
    /// worktrees under `repo/.worktrees` stay out of `main`.
    fn commit_on_main(fx: &Fixture, name: &str, body: &str) {
        fs::write(fx.repo.join(name), body).unwrap();
        git(&fx.repo, &["add", "--", name]);
        git(&fx.repo, &["commit", "-m", &format!("write {name} on main")]);
        git(&fx.repo, &["push", "origin", "main"]);
    }

    /// Whether merging the worktree's HEAD into the tip of `origin/main` conflicts, so the tip
    /// alone cannot tell that the session's work was merged.
    fn merging_into_tip_conflicts(wt_path: &Path) -> bool {
        !Command::new("git")
            .current_dir(wt_path)
            .args(["merge-tree", "--write-tree", "origin/main", "HEAD"])
            .output()
            .unwrap()
            .status
            .success()
    }

    #[test]
    fn test_reclaim_frees_squash_merged_worktree_after_main_rewrote_its_lines() {
        let fx = fixture("squash-rewritten");
        let wt = pushed_session_worktree(&fx, "session-1797000000010");
        let wt_path = Path::new(&wt.path);
        commit_file(wt_path, "c.txt", "c\n");
        git(wt_path, &["push"]);
        squash_merge_into_main(&fx, &wt.branch);
        // A later commit on main changes the very line the session added.
        commit_on_main(&fx, "c.txt", "c, rewritten on main\n");
        git(&fx.repo, &["push", "origin", "--delete", &wt.branch]);
        git(&fx.repo, &["remote", "set-head", "origin", "main"]);
        let head = git(wt_path, &["rev-parse", "HEAD"]);
        assert!(merging_into_tip_conflicts(wt_path));

        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::Reclaimed {
                branch: Some(wt.branch.clone())
            }
        );
        assert!(!wt_path.exists());
        assert_eq!(git(&fx.repo, &["rev-parse", &wt.branch]), head);
    }

    #[test]
    fn test_reclaim_frees_rebase_merged_worktree_after_main_rewrote_its_lines() {
        let fx = fixture("rebase-rewritten");
        let wt = pushed_session_worktree(&fx, "session-1797000000011");
        let wt_path = Path::new(&wt.path);
        commit_file(wt_path, "c.txt", "c\n");
        git(wt_path, &["push"]);
        // A rebase merge replays both session commits onto a main that moved on meanwhile.
        commit_on_main(&fx, "d.txt", "d\n");
        git(&fx.repo, &["cherry-pick", &format!("main..{}", wt.branch)]);
        git(&fx.repo, &["push", "origin", "main"]);
        commit_on_main(&fx, "c.txt", "c, rewritten on main\n");
        git(&fx.repo, &["push", "origin", "--delete", &wt.branch]);
        git(&fx.repo, &["remote", "set-head", "origin", "main"]);
        assert!(merging_into_tip_conflicts(wt_path));

        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::Reclaimed {
                branch: Some(wt.branch.clone())
            }
        );
        assert!(!wt_path.exists());
    }

    #[test]
    fn test_reclaim_keeps_work_main_never_took_even_when_main_edits_the_same_file() {
        let fx = fixture("same-file-unmerged");
        commit_on_main(&fx, "notes.txt", "1\n2\n3\n4\n5\n");
        let wt = pushed_session_worktree(&fx, "session-1797000000012");
        let wt_path = Path::new(&wt.path);
        squash_merge_into_main(&fx, &wt.branch);
        git(&fx.repo, &["push", "origin", "--delete", &wt.branch]);
        // The session goes on to edit the first line, which never reaches main.
        fs::write(wt_path.join("notes.txt"), "1, from the session\n2\n3\n4\n5\n").unwrap();
        git(wt_path, &["commit", "-am", "edit notes.txt in the session"]);
        // Main edits another line of the same file, so merging HEAD into it does not conflict.
        commit_on_main(&fx, "notes.txt", "1\n2\n3\n4\n5, from main\n");
        git(&fx.repo, &["remote", "set-head", "origin", "main"]);
        assert!(!merging_into_tip_conflicts(wt_path));

        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::KeptUnpushed { commits: 2 }
        );
        assert!(wt_path.exists());
    }

    #[test]
    fn test_reclaim_keeps_worktree_with_operation_in_progress() {
        let fx = fixture("in-progress");
        let wt = pushed_session_worktree(&fx, "session-1797000000004");
        let wt_path = Path::new(&wt.path);
        let git_dir = git(wt_path, &["rev-parse", "--absolute-git-dir"]);
        let head = git(wt_path, &["rev-parse", "HEAD"]);
        fs::write(Path::new(&git_dir).join("MERGE_HEAD"), format!("{head}\n")).unwrap();
        assert_eq!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::KeptUncommitted
        );
        assert!(Path::new(&wt.path).exists());
    }

    #[test]
    fn test_reclaim_refuses_paths_outside_worktrees_dir() {
        let fx = fixture("confine");
        let repo = fx.repo.to_string_lossy().to_string();
        let base = fx.repo.join(".worktrees");
        fs::create_dir_all(&base).unwrap();
        let outside = fx.base.join("outside-wt");
        git(
            &fx.repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/outside",
                outside.to_str().unwrap(),
                "main",
            ],
        );

        assert_eq!(
            fx.mgr.reclaim_worktree(&repo).unwrap(),
            ReclaimOutcome::NotFound
        );
        assert_eq!(
            fx.mgr.reclaim_worktree(&base.to_string_lossy()).unwrap(),
            ReclaimOutcome::NotFound
        );
        assert_eq!(
            fx.mgr.reclaim_worktree(&outside.to_string_lossy()).unwrap(),
            ReclaimOutcome::NotFound
        );
        assert_eq!(
            fx.mgr.reclaim_worktree("").unwrap(),
            ReclaimOutcome::NotFound
        );
        let unregistered = base.join("plain-dir");
        fs::create_dir_all(&unregistered).unwrap();
        assert_eq!(
            fx.mgr
                .reclaim_worktree(&unregistered.to_string_lossy())
                .unwrap(),
            ReclaimOutcome::NotFound
        );
        assert!(outside.exists() && unregistered.exists() && fx.repo.join("a.txt").exists());
    }

    #[test]
    fn test_restore_skips_branch_checked_out_elsewhere() {
        let fx = fixture("elsewhere");
        let wt = pushed_session_worktree(&fx, "session-1797000000005");
        assert!(matches!(
            fx.mgr.reclaim_worktree(&wt.path).unwrap(),
            ReclaimOutcome::Reclaimed { .. }
        ));
        let elsewhere = fx.repo.join(".worktrees/manual");
        git(
            &fx.repo,
            &["worktree", "add", elsewhere.to_str().unwrap(), &wt.branch],
        );
        assert!(fx.mgr.restore_reclaimed_worktree(&wt.path).is_none());
    }

    #[test]
    fn test_remove_reclaimed_worktree_drops_the_record_and_the_branch_when_asked() {
        let fx = fixture("remove");
        let kept = pushed_session_worktree(&fx, "session-1797000000008");
        let dropped = pushed_session_worktree(&fx, "session-1797000000009");
        assert!(fx.mgr.remove_reclaimed_worktree(&kept.path, true).is_none());
        for wt in [&kept, &dropped] {
            assert!(matches!(
                fx.mgr.reclaim_worktree(&wt.path).unwrap(),
                ReclaimOutcome::Reclaimed { .. }
            ));
        }
        let dropped_dir = Path::new(&dropped.path).file_name().unwrap();
        assert!(fx
            .mgr
            .reclaimed_worktree_path(&dropped.branch)
            .is_some_and(|path| Path::new(&path).ends_with(dropped_dir)));

        let kept_branch = fx.mgr.remove_reclaimed_worktree(&kept.path, false);
        assert_eq!(kept_branch.unwrap().unwrap(), kept.branch);
        assert!(fx.mgr.branch_exists(&kept.branch));
        assert!(fx.mgr.restore_reclaimed_worktree(&kept.path).is_none());

        let dropped_branch = fx.mgr.remove_reclaimed_worktree(&dropped.path, true);
        assert_eq!(dropped_branch.unwrap().unwrap(), dropped.branch);
        assert!(!fx.mgr.branch_exists(&dropped.branch));
        assert!(fx.mgr.reclaimed_worktree_path(&dropped.branch).is_none());
        assert!(fx.mgr.remove_reclaimed_worktree(&dropped.path, true).is_none());
    }

    #[test]
    fn test_parse_worktree_porcelain_reads_branch_and_detached_entries() {
        let parsed = parse_worktree_porcelain(
            "worktree /repo\nHEAD 1111\nbranch refs/heads/main\n\nworktree /repo/.worktrees/a\nHEAD 2222\ndetached\n\nworktree /repo/.worktrees/b\nHEAD 3333\nbranch refs/heads/feat/b\nlocked\n",
        );
        let summary: Vec<(String, Option<String>)> = parsed
            .iter()
            .map(|wt| (wt.path.to_string_lossy().to_string(), wt.branch.clone()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("/repo".to_string(), Some("main".to_string())),
                ("/repo/.worktrees/a".to_string(), None),
                ("/repo/.worktrees/b".to_string(), Some("feat/b".to_string())),
            ]
        );
    }
}
