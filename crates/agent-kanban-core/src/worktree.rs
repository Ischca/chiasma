use crate::models::{WorktreeFileStat, WorktreeInfo};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod branch_diff;
mod reclaim;
pub use reclaim::ReclaimOutcome;

#[derive(Debug)]
pub enum WorktreeError {
    GitCommandFailed(String),
    Io(std::io::Error),
}

impl fmt::Display for WorktreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GitCommandFailed(msg) => write!(f, "git command failed: {}", msg),
            Self::Io(err) => write!(f, "io error: {}", err),
        }
    }
}

impl std::error::Error for WorktreeError {}

impl From<std::io::Error> for WorktreeError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

fn fnv1a_6hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:06x}", (hash & 0xff_ffff) as u32)
}

fn normalize_renamed_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    // Handle `dir/{old.rs => new.rs}/file` or `old.rs => new.rs` from numstat
    if let (Some(open), Some(arrow), Some(close)) =
        (trimmed.find('{'), trimmed.find(" => "), trimmed.find('}'))
    {
        if open < arrow && arrow < close {
            let prefix = &trimmed[..open];
            let new_mid = &trimmed[arrow + 4..close];
            let suffix = &trimmed[close + 1..];
            return format!("{}{}{}", prefix, new_mid, suffix)
                .replace("//", "/");
        }
    }
    if let Some((_, rhs)) = trimmed.split_once(" => ") {
        return rhs.trim().trim_matches('"').to_string();
    }
    if let Some((_, rhs)) = trimmed.split_once(" -> ") {
        return rhs.trim().trim_matches('"').to_string();
    }
    trimmed.to_string()
}

/// Result of a successful `WorktreeManager::push_branch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Pushed,
    UpToDate,
}

/// Failure of `WorktreeManager::push_branch`; `NonFastForward` means the remote has commits we lack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    NonFastForward(String),
    Failed(String),
}

impl fmt::Display for PushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFastForward(msg) | Self::Failed(msg) => {
                write!(f, "git push に失敗しました: {}", msg)
            }
        }
    }
}

/// Manages isolated Git worktrees per Kanban card so multiple agents (Claude, Codex, Antigravity)
/// can work in parallel on separate tasks without branch or file collisions.
pub struct WorktreeManager {
    repo_root: PathBuf,
    worktrees_base_dir: PathBuf,
}

impl WorktreeManager {
    pub fn new(repo_root: impl Into<PathBuf>, worktrees_base_dir: impl Into<PathBuf>) -> Self {
        Self {
            repo_root: repo_root.into(),
            worktrees_base_dir: worktrees_base_dir.into(),
        }
    }

    /// Runs `git` bounded (30s, 8MB) with prompts disabled; used by PR-watch bridge routes.
    pub fn run_git_bounded(dir: &Path, args: &[&str]) -> Result<std::process::Output, String> {
        Self::run_git(dir, args).map_err(|e| e.to_string())
    }

    pub fn run_git(dir: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
        let mut full_args = Vec::with_capacity(args.len() + 2);
        full_args.push("-c");
        full_args.push("core.quotepath=false");
        full_args.extend_from_slice(args);

        let mut cmd = Command::new("git");
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .env(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o ConnectTimeout=10",
            )
            .current_dir(dir)
            .args(&full_args);
        let out = crate::run_command_bounded(
            cmd,
            std::time::Duration::from_secs(30),
            8 * 1024 * 1024,
        )
        .map_err(std::io::Error::other)?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stderr.contains("unable to access") || stderr.contains(".gitconfig") {
                let mut fallback_cmd = Command::new("git");
                fallback_cmd
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .env(
                        "GIT_SSH_COMMAND",
                        "ssh -o BatchMode=yes -o ConnectTimeout=10",
                    )
                    .current_dir(dir)
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .args(&full_args);
                return crate::run_command_bounded(
                    fallback_cmd,
                    std::time::Duration::from_secs(30),
                    8 * 1024 * 1024,
                )
                .map_err(std::io::Error::other);
            }
        }
        Ok(out)
    }

    fn validate_branch_name(branch: &str) -> Result<(), WorktreeError> {
        let trimmed = branch.trim();
        if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.contains("..") {
            return Err(WorktreeError::GitCommandFailed(format!(
                "invalid branch name '{}'",
                branch
            )));
        }
        let ok = Command::new("git")
            .args(["check-ref-format", "--branch", trimmed])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            return Err(WorktreeError::GitCommandFailed(format!(
                "invalid git branch ref '{}'",
                branch
            )));
        }
        Ok(())
    }

    /// Card-specific identifier used as the leading segment of worktree branch/dir names.
    fn card_clean_id(card_id: &str, slug_is_empty: bool) -> String {
        let short_id = card_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(14)
            .collect::<String>();
        let base_clean_id = if short_id.is_empty() {
            "session".to_string()
        } else {
            short_id.trim_matches('-').to_string()
        };
        if card_id.len() > 14 || slug_is_empty {
            format!("{}-{}", base_clean_id, fnv1a_6hex(card_id))
        } else {
            base_clean_id
        }
    }

    /// True when `name` (a branch name or worktree dir name) was generated for exactly this card.
    /// Matches on the full-id hash segment, never on a bare 14-char prefix shared by sibling cards.
    #[must_use]
    pub fn name_belongs_to_card(name: &str, card_id: &str) -> bool {
        if card_id.trim().is_empty() {
            return false;
        }
        let name = name.rsplit('/').next().unwrap_or(name);
        let short_id: String = card_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(14)
            .collect();
        let has_alnum_prefix = !short_id.trim_matches('-').is_empty();
        let candidates: &[bool] = if has_alnum_prefix {
            &[true, false]
        } else {
            &[true]
        };
        candidates.iter().copied().any(|empty| {
            let id = Self::card_clean_id(card_id, empty);
            !id.is_empty()
                && (name == id
                    || name
                        .strip_prefix(id.as_str())
                        .is_some_and(|rest| rest.starts_with('-')))
        })
    }

    /// Generates a deterministic, collision-resistant branch and directory name for a Kanban card.
    pub fn compute_worktree_spec(&self, card_id: &str, title: &str, base_branch: &str) -> WorktreeInfo {
        let slug = slugify(title);
        let clean_id = Self::card_clean_id(card_id, slug.is_empty());
        let suffix = if slug.is_empty() {
            clean_id
        } else {
            format!("{}-{}", clean_id, slug)
        };
        let branch = format!("feat/{}", suffix);
        let wt_path = self.worktrees_base_dir.join(&suffix);

        WorktreeInfo {
            branch,
            base_branch: base_branch.to_string(),
            path: wt_path.to_string_lossy().to_string(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        }
    }

    /// Generates a deterministic worktree spec, preferring `feat/issue-<N>` when linked to a GitHub issue.
    pub fn compute_worktree_spec_with_issue(
        &self,
        card_id: &str,
        title: &str,
        base_branch: &str,
        issue_number: Option<u64>,
    ) -> WorktreeInfo {
        let mut spec = self.compute_worktree_spec(card_id, title, base_branch);
        let resolved_issue = issue_number.filter(|&n| n > 0).or_else(|| {
            card_id
                .strip_prefix("gh-issue-")
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&n| n > 0)
        });
        if let Some(num) = resolved_issue {
            let preferred = format!("feat/issue-{}", num);
            let spec_canon = fs::canonicalize(&spec.path).ok();
            let occupied_by_other = self
                .inspect_worktree_by_branch_or_path(&preferred)
                .is_some_and(|existing| {
                    let existing_canon = fs::canonicalize(&existing.path).ok();
                    existing.path != spec.path
                        && !(spec_canon.is_some() && existing_canon == spec_canon)
                });
            spec.branch = if occupied_by_other {
                format!("feat/issue-{}-{}", num, fnv1a_6hex(card_id))
            } else {
                preferred
            };
        }
        spec
    }

    /// Builds the exact `git worktree add` arguments used to isolate a card's workspace.
    pub fn build_create_command_args(spec: &WorktreeInfo) -> Vec<String> {
        vec![
            "worktree".to_string(),
            "add".to_string(),
            "-b".to_string(),
            spec.branch.clone(),
            "--".to_string(),
            spec.path.clone(),
            spec.base_branch.clone(),
        ]
    }

    /// Checks whether a local branch already exists in the repository.
    pub fn branch_exists(&self, branch: &str) -> bool {
        if branch.trim().is_empty() || branch.starts_with('-') {
            return false;
        }
        Self::run_git(
            &self.repo_root,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{}", branch),
            ],
        )
        .map(|o| o.status.success())
        .unwrap_or(false)
    }

    /// Ensures the isolated Git worktree exists on disk, creating it via `git worktree add` if needed,
    /// and refreshes its live diff statistics. A path that `reclaim_worktree` emptied gets the branch
    /// it had back, even when `spec` names another one.
    pub fn ensure_worktree(&self, spec: &WorktreeInfo) -> Result<WorktreeInfo, WorktreeError> {
        match self.reclaimed_spec(spec) {
            Some(restored) => self.restore_reclaimed_spec(&restored),
            None => self.ensure_worktree_at(spec),
        }
    }

    fn ensure_worktree_at(&self, spec: &WorktreeInfo) -> Result<WorktreeInfo, WorktreeError> {
        Self::validate_branch_name(&spec.branch)?;
        let mut updated = spec.clone();
        let wt_path = Path::new(&spec.path);

        if wt_path.exists() && !wt_path.join(".git").exists() {
            let repo_canon = fs::canonicalize(&self.repo_root).ok();
            let wt_canon = fs::canonicalize(wt_path).ok();
            if wt_path == self.repo_root || (repo_canon.is_some() && wt_canon == repo_canon) {
                return Err(WorktreeError::GitCommandFailed(
                    "refusing to use main repository path as worktree".to_string(),
                ));
            }
            // Broken/empty directory left behind; prune stale metadata and remove if empty or safely inside worktrees_base_dir
            let _ = Self::run_git(&self.repo_root, &["worktree", "prune"]);
            if fs::remove_dir(wt_path).is_err() {
                let base_canon = fs::canonicalize(&self.worktrees_base_dir).ok();
                if let (Some(base_c), Some(wt_c)) = (base_canon, wt_canon) {
                    if wt_c.starts_with(&base_c) && wt_c != base_c {
                        fs::remove_dir_all(&wt_c)?;
                    } else {
                        return Err(WorktreeError::GitCommandFailed(format!(
                            "worktree path '{}' exists without .git metadata",
                            spec.path
                        )));
                    }
                } else {
                    return Err(WorktreeError::GitCommandFailed(format!(
                        "worktree path '{}' exists without .git metadata",
                        spec.path
                    )));
                }
            }
        }

        if !wt_path.exists() {
            if let Some(parent) = wt_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let _ = Self::run_git(&self.repo_root, &["worktree", "prune"]);

            let args = if self.branch_exists(&spec.branch) {
                vec![
                    "worktree".to_string(),
                    "add".to_string(),
                    "--".to_string(),
                    spec.path.clone(),
                    spec.branch.clone(),
                ]
            } else {
                let mut effective_spec = spec.clone();
                if !self.branch_exists(&effective_spec.base_branch) {
                    let (_, _, detected_default) = self.detect_git_metadata();
                    if !detected_default.is_empty() && self.branch_exists(&detected_default) {
                        effective_spec.base_branch = detected_default;
                    } else {
                        effective_spec.base_branch = "HEAD".to_string();
                    }
                }
                updated.base_branch = effective_spec.base_branch.clone();
                Self::build_create_command_args(&effective_spec)
            };

            let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            let output = Self::run_git(&self.repo_root, &arg_refs)?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(WorktreeError::GitCommandFailed(stderr));
            }
        }

        if !wt_path.join(".git").exists() {
            return Err(WorktreeError::GitCommandFailed(format!(
                "worktree path '{}' is missing .git metadata",
                spec.path
            )));
        }

        self.inspect_live_worktree(&mut updated)?;
        Ok(updated)
    }

    /// Executes `git worktree add` against the repository.
    pub fn create_worktree(&self, spec: &WorktreeInfo) -> Result<(), WorktreeError> {
        let _ = self.ensure_worktree(spec)?;
        Ok(())
    }

    fn is_ephemeral_runtime_path(path_part: &str) -> bool {
        let p = path_part.trim().trim_matches('"');
        p == ".mcp.json"
            || p.starts_with(".agent/")
            || p == ".agent"
            || p.starts_with(".agent-kanban/")
            || p == ".agent-kanban"
            || p.starts_with(".chiasma/")
            || p == ".chiasma"
            || p.starts_with(".codex/")
            || p == ".codex"
    }

    fn is_ephemeral_or_runtime_symlink(wt_path: &Path, rel_path: &str) -> bool {
        if Self::is_ephemeral_runtime_path(rel_path) {
            return true;
        }
        let clean = rel_path.trim().trim_matches('"').trim_end_matches('/');
        for prefix in [
            ".claude/skills",
            ".claude/agents",
            ".agents/skills",
            ".agents/agents",
            ".codex/skills",
            ".codex/agents",
        ] {
            if clean == prefix || clean.starts_with(&format!("{}/", prefix)) {
                let link_path = wt_path.join(prefix);
                if fs::symlink_metadata(&link_path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    return true;
                }
            }
        }
        false
    }

    fn count_untracked_text_lines(file_path: &Path) -> u32 {
        let Ok(meta) = fs::metadata(file_path) else {
            return 0;
        };
        if !meta.is_file() || meta.len() > 1_048_576 {
            return 0;
        }
        let Ok(bytes) = fs::read(file_path) else {
            return 0;
        };
        let check_len = bytes.len().min(8192);
        if bytes[..check_len].contains(&0) {
            return 0;
        }
        bytes.iter().filter(|&&b| b == b'\n').count().max(usize::from(!bytes.is_empty())) as u32
    }

    /// Inspects a live worktree directory on disk using `git diff HEAD --numstat` (falling back to base-branch diff if committed)
    /// and `git status --porcelain -uall` to update `additions`, `deletions`, `modified_files`, `file_stats`, and `is_clean`.
    pub fn inspect_live_worktree(&self, spec: &mut WorktreeInfo) -> Result<(), WorktreeError> {
        let (_, _, detected_default) = self.detect_git_metadata();
        Self::inspect_live_worktree_with_default(spec, &detected_default)
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    fn inspect_live_worktree_with_default(
        spec: &mut WorktreeInfo,
        detected_default: &str,
    ) -> Result<(), WorktreeError> {
        let wt_path = Path::new(&spec.path);
        if !wt_path.exists() {
            return Ok(());
        }
        if !wt_path.join(".git").exists() {
            return Err(WorktreeError::GitCommandFailed(format!(
                "worktree path '{}' is missing .git metadata",
                spec.path
            )));
        }

        let mut base_ref_for_diff: Option<String> = None;
        for base_candidate in [
            spec.base_branch.as_str(),
            detected_default,
            "main",
            "master",
        ] {
            if base_candidate.is_empty()
                || base_candidate == spec.branch
                || base_candidate.starts_with('-')
            {
                continue;
            }
            if let Ok(mb_out) = Self::run_git(wt_path, &["merge-base", base_candidate, "HEAD"]) {
                if mb_out.status.success() {
                    let mb = String::from_utf8_lossy(&mb_out.stdout).trim().to_string();
                    if !mb.is_empty() {
                        base_ref_for_diff = Some(mb);
                        break;
                    }
                }
            }
        }

        let numstat_out = if let Some(ref mb) = base_ref_for_diff {
            Self::run_git(wt_path, &["diff", mb, "--numstat"])?
        } else {
            Self::run_git(wt_path, &["diff", "HEAD", "--numstat"])?
        };
        let numstat_str = if numstat_out.status.success() {
            String::from_utf8_lossy(&numstat_out.stdout).to_string()
        } else {
            let fallback = Self::run_git(wt_path, &["diff", "--numstat"])?;
            String::from_utf8_lossy(&fallback.stdout).to_string()
        };

        let status_out = Self::run_git(wt_path, &["status", "--porcelain", "-uall"])?;
        if !status_out.status.success() {
            let stderr = String::from_utf8_lossy(&status_out.stderr).trim().to_string();
            return Err(WorktreeError::GitCommandFailed(stderr));
        }
        let status_str = String::from_utf8_lossy(&status_out.stdout);

        let mut status_map: BTreeMap<String, (String, bool)> = BTreeMap::new();
        let mut has_real_uncommitted = false;

        for line in status_str.lines() {
            let Some(raw_rest) = line.get(3..) else {
                continue;
            };
            let code = line.get(0..2).unwrap_or("  ");
            let path_part = normalize_renamed_path(raw_rest);
            if path_part.is_empty() || Self::is_ephemeral_or_runtime_symlink(wt_path, &path_part) {
                continue;
            }
            has_real_uncommitted = true;
            let index_char = code.as_bytes().first().copied().unwrap_or(b' ');
            let is_staged = !matches!(index_char, b' ' | b'?');
            let st_label = if code == "??" {
                "?"
            } else if code.contains('A') {
                "A"
            } else if code.contains('D') {
                "D"
            } else if code.contains('R') {
                "R"
            } else {
                "M"
            };
            status_map.insert(path_part, (st_label.to_string(), is_staged));
        }

        let mut additions = 0u32;
        let mut deletions = 0u32;
        let mut files: Vec<String> = Vec::new();
        let mut file_stats: Vec<WorktreeFileStat> = Vec::new();

        for line in numstat_str.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 3 {
                let norm_path = normalize_renamed_path(parts[2]);
                if norm_path.is_empty() || Self::is_ephemeral_or_runtime_symlink(wt_path, &norm_path)
                {
                    continue;
                }
                let add = parts[0].parse::<u32>().unwrap_or(0);
                let del = parts[1].parse::<u32>().unwrap_or(0);
                additions = additions.saturating_add(add);
                deletions = deletions.saturating_add(del);
                let (st, uncommitted, staged) = match status_map.get(&norm_path) {
                    Some((s, stg)) => (s.clone(), true, *stg),
                    None => ("M".to_string(), false, false),
                };
                if !files.contains(&norm_path) {
                    files.push(norm_path.clone());
                    file_stats.push(WorktreeFileStat {
                        path: norm_path,
                        additions: add,
                        deletions: del,
                        status: st,
                        uncommitted,
                        staged,
                    });
                }
            }
        }

        for (path_part, (st, staged)) in status_map {
            if !files.contains(&path_part) {
                let extra_add = if st == "?" {
                    Self::count_untracked_text_lines(&wt_path.join(&path_part))
                } else {
                    0
                };
                additions = additions.saturating_add(extra_add);
                files.push(path_part.clone());
                file_stats.push(WorktreeFileStat {
                    path: path_part,
                    additions: extra_add,
                    deletions: 0,
                    status: st,
                    uncommitted: true,
                    staged,
                });
            }
        }

        spec.additions = additions;
        spec.deletions = deletions;
        spec.modified_files = files;
        spec.file_stats = file_stats;
        spec.is_clean = !has_real_uncommitted;
        Ok(())
    }

    /// Captures the unified diff (`git diff HEAD` plus untracked text files, or committed branch diff against base)
    /// from a live worktree, truncating safely on a UTF-8 character boundary.
    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn capture_unified_diff(
        &self,
        worktree_path: &str,
        max_bytes: usize,
    ) -> Result<String, WorktreeError> {
        let wt_path = Path::new(worktree_path);
        if !wt_path.exists() {
            return Ok(String::new());
        }

        let (_, _, detected_default) = self.detect_git_metadata();
        let mut base_ref_for_diff: Option<String> = None;
        for base_candidate in [detected_default.as_str(), "main", "master"] {
            if base_candidate.is_empty() || base_candidate.starts_with('-') {
                continue;
            }
            if let Ok(mb_out) = Self::run_git(wt_path, &["merge-base", base_candidate, "HEAD"]) {
                if mb_out.status.success() {
                    let mb = String::from_utf8_lossy(&mb_out.stdout).trim().to_string();
                    if !mb.is_empty() {
                        base_ref_for_diff = Some(mb);
                        break;
                    }
                }
            }
        }

        let output = if let Some(ref mb) = base_ref_for_diff {
            Self::run_git(wt_path, &["diff", mb])?
        } else {
            Self::run_git(wt_path, &["diff", "HEAD"])?
        };
        let mut diff = if output.status.success() {
            String::from_utf8_lossy(&output.stdout).to_string()
        } else {
            let fallback = Self::run_git(wt_path, &["diff"])?;
            String::from_utf8_lossy(&fallback.stdout).to_string()
        };

        // Include untracked text files so newly created files appear in review diffs
        if diff.len() < max_bytes {
            if let Ok(untracked_out) =
                Self::run_git(wt_path, &["ls-files", "--others", "--exclude-standard"])
            {
                if untracked_out.status.success() {
                    let list_str = String::from_utf8_lossy(&untracked_out.stdout);
                    for rel in list_str.lines().take(100) {
                        let clean_rel = rel.trim();
                        if clean_rel.is_empty()
                            || Self::is_ephemeral_or_runtime_symlink(wt_path, clean_rel)
                        {
                            continue;
                        }
                        let full = wt_path.join(clean_rel);
                        let Ok(meta) = fs::metadata(&full) else {
                            continue;
                        };
                        if !meta.is_file() || meta.len() > 256 * 1024 {
                            continue;
                        }
                        let Ok(bytes) = fs::read(&full) else {
                            continue;
                        };
                        if bytes[..bytes.len().min(8192)].contains(&0) {
                            continue;
                        }
                        let text = String::from_utf8_lossy(&bytes);
                        let lines: Vec<&str> = text.lines().collect();
                        let line_cnt = lines.len();
                        diff.push_str(&format!(
                            "\ndiff --git a/{0} b/{0}\nnew file mode 100644\n--- /dev/null\n+++ b/{0}\n@@ -0,0 +1,{1} @@\n",
                            clean_rel, line_cnt
                        ));
                        for l in lines {
                            diff.push('+');
                            diff.push_str(l);
                            diff.push('\n');
                            if diff.len() >= max_bytes {
                                break;
                            }
                        }
                        if diff.len() >= max_bytes {
                            break;
                        }
                    }
                }
            }
        }

        if diff.len() > max_bytes {
            let safe_prefix = crate::truncate_utf8_bytes(&diff, max_bytes).to_string();
            diff = format!("{}\n... [diff truncated]", safe_prefix);
        }
        Ok(diff)
    }

    fn validate_relative_path_syntax(rel_path: &str) -> Result<&str, String> {
        let trimmed = rel_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err("empty or invalid file path".to_string());
        }
        let rel_p = Path::new(trimmed);
        if rel_p.is_absolute()
            || rel_p.components().any(|c| match c {
                std::path::Component::ParentDir
                | std::path::Component::CurDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_) => true,
                std::path::Component::Normal(seg) => {
                    seg.to_string_lossy().eq_ignore_ascii_case(".git")
                }
            })
            || trimmed
                .split(['/', '\\'])
                .any(|seg| seg == "." || seg == ".." || seg.eq_ignore_ascii_case(".git"))
        {
            return Err("invalid, traversal, or .git path is not allowed".to_string());
        }
        Ok(trimmed)
    }

    fn validate_worktree_relative_path(
        wt_canon: &Path,
        rel_path: &str,
        allow_missing: bool,
    ) -> Result<(String, PathBuf), String> {
        let trimmed = Self::validate_relative_path_syntax(rel_path)?;
        let target_candidate = wt_canon.join(trimmed);
        match fs::symlink_metadata(&target_candidate) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let resolved = fs::canonicalize(&target_candidate)
                        .map_err(|e| format!("invalid symlink target: {}", e))?;
                    if !resolved.starts_with(wt_canon) {
                        return Err("refusing to access symlink escaping worktree".to_string());
                    }
                } else if let Some(parent) = target_candidate.parent() {
                    let parent_canon = fs::canonicalize(parent)
                        .map_err(|e| format!("invalid parent directory: {}", e))?;
                    if !parent_canon.starts_with(wt_canon) {
                        return Err("target parent escapes worktree boundary".to_string());
                    }
                }
            }
            Err(e) => {
                if !allow_missing {
                    return Err(format!("target file not found: {}", e));
                }
                let mut ancestor = target_candidate.parent();
                while let Some(dir) = ancestor {
                    if dir.exists() {
                        let dir_canon = fs::canonicalize(dir)
                            .map_err(|err| format!("invalid parent directory: {}", err))?;
                        if !dir_canon.starts_with(wt_canon) {
                            return Err("target parent escapes worktree boundary".to_string());
                        }
                        break;
                    }
                    ancestor = dir.parent();
                }
            }
        }
        Ok((trimmed.to_string(), target_candidate))
    }

    /// Captures the unified diff for a single relative file path inside `worktree_path`
    /// (against `base_branch` or `HEAD`, including untracked text files), capped at `max_bytes`.
    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn capture_file_unified_diff(
        &self,
        worktree_path: &str,
        base_branch: &str,
        rel_file: &str,
        max_bytes: usize,
    ) -> Result<String, String> {
        let trimmed = Self::validate_relative_path_syntax(rel_file)?;

        let wt_path = Path::new(worktree_path);
        if !wt_path.exists() {
            return Ok(String::new());
        }
        let wt_canon = fs::canonicalize(wt_path)
            .map_err(|e| format!("invalid worktree path: {}", e))?;
        let (_, full_candidate) = Self::validate_worktree_relative_path(&wt_canon, trimmed, true)?;

        let (_, _, detected_default) = self.detect_git_metadata();
        let mut base_ref_for_diff: Option<String> = None;
        for base_candidate in [base_branch, detected_default.as_str(), "main", "master"] {
            if base_candidate.is_empty() || base_candidate.starts_with('-') {
                continue;
            }
            if let Ok(mb_out) = Self::run_git(wt_path, &["merge-base", base_candidate, "HEAD"]) {
                if mb_out.status.success() {
                    let mb = String::from_utf8_lossy(&mb_out.stdout).trim().to_string();
                    if !mb.is_empty() {
                        base_ref_for_diff = Some(mb);
                        break;
                    }
                }
            }
        }

        let output = if let Some(ref mb) = base_ref_for_diff {
            Self::run_git(wt_path, &["diff", mb, "--", trimmed])
        } else {
            Self::run_git(wt_path, &["diff", "HEAD", "--", trimmed])
        }
        .map_err(|e| e.to_string())?;

        let mut diff = if output.status.success() {
            String::from_utf8_lossy(&output.stdout).to_string()
        } else {
            let fallback = Self::run_git(wt_path, &["diff", "--", trimmed])
                .map_err(|e| e.to_string())?;
            String::from_utf8_lossy(&fallback.stdout).to_string()
        };

        if diff.trim().is_empty() {
            if let Ok(untracked_out) =
                Self::run_git(wt_path, &["ls-files", "--others", "--exclude-standard", "--", trimmed])
            {
                if untracked_out.status.success()
                    && !String::from_utf8_lossy(&untracked_out.stdout).trim().is_empty()
                {
                    let full = full_candidate;
                    if let Ok(meta) = fs::symlink_metadata(&full) {
                        if meta.is_file() && meta.len() <= 256 * 1024 {
                            if let Ok(bytes) = fs::read(&full) {
                                if !bytes[..bytes.len().min(8192)].contains(&0) {
                                    let text = String::from_utf8_lossy(&bytes);
                                    let lines: Vec<&str> = text.lines().collect();
                                    diff.push_str(&format!(
                                        "diff --git a/{0} b/{0}\nnew file mode 100644\n--- /dev/null\n+++ b/{0}\n@@ -0,0 +1,{1} @@\n",
                                        trimmed,
                                        lines.len()
                                    ));
                                    for l in lines {
                                        diff.push('+');
                                        diff.push_str(l);
                                        diff.push('\n');
                                        if diff.len() >= max_bytes {
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if diff.len() > max_bytes {
            let safe_prefix = crate::truncate_utf8_bytes(&diff, max_bytes).to_string();
            diff = format!("{}\n... [diff truncated]", safe_prefix);
        }
        Ok(diff)
    }

    /// Discards unstaged/staged edits on a tracked file (`git restore`) or removes an untracked file
    /// inside `worktree_path`, rejecting path traversal or `.git` modifications.
    pub fn discard_file_changes(
        &self,
        worktree_path: &str,
        rel_path: &str,
    ) -> Result<WorktreeInfo, String> {
        let trimmed = Self::validate_relative_path_syntax(rel_path)?;
        let wt_canon = fs::canonicalize(worktree_path)
            .map_err(|e| format!("invalid worktree path: {}", e))?;
        let is_tracked = Self::run_git(&wt_canon, &["ls-files", "--error-unmatch", "--", trimmed])
            .map(|o| o.status.success())
            .unwrap_or(false);
        let (_, target_candidate) =
            Self::validate_worktree_relative_path(&wt_canon, trimmed, is_tracked)?;

        if is_tracked {
            let restore_out = Self::run_git(
                &wt_canon,
                &["restore", "--staged", "--worktree", "--", trimmed],
            )
            .map_err(|e| e.to_string())?;
            if !restore_out.status.success() {
                let checkout_out = Self::run_git(&wt_canon, &["checkout", "HEAD", "--", trimmed])
                    .map_err(|e| e.to_string())?;
                if !checkout_out.status.success() {
                    let rm_out = Self::run_git(&wt_canon, &["rm", "-f", "--", trimmed])
                        .map_err(|e| e.to_string())?;
                    if !rm_out.status.success() {
                        let msg = String::from_utf8_lossy(&restore_out.stderr)
                            .trim()
                            .to_string();
                        return Err(if msg.is_empty() {
                            "failed to discard tracked file changes".to_string()
                        } else {
                            msg
                        });
                    }
                }
            }
        } else {
            let meta = fs::symlink_metadata(&target_candidate)
                .map_err(|e| format!("target file not found: {}", e))?;
            if meta.is_dir() {
                return Err("refusing to remove directory".to_string());
            }
            fs::remove_file(&target_candidate)
                .map_err(|e| format!("failed to remove untracked file: {}", e))?;
        }

        let current_branch = Self::run_git(&wt_canon, &["rev-parse", "--abbrev-ref", "HEAD"])
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "HEAD".to_string());
        let (_, _, default_br) = self.detect_git_metadata();
        let mut wt = WorktreeInfo {
            branch: current_branch,
            base_branch: default_br,
            path: wt_canon.to_string_lossy().to_string(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        };
        let _ = self.inspect_live_worktree(&mut wt);
        Ok(wt)
    }

    /// Writes `.agent/kanban-task.md` inside the worktree so Antigravity, Claude Code, and Codex
    /// can read the local task context directly from disk.
    pub fn write_worktree_task_context(
        &self,
        worktree_path: &str,
        markdown_content: &str,
    ) -> Result<PathBuf, WorktreeError> {
        let agent_dir = Path::new(worktree_path).join(".agent");
        fs::create_dir_all(&agent_dir)?;
        let file_path = agent_dir.join("kanban-task.md");
        fs::write(&file_path, markdown_content)?;
        Ok(file_path)
    }

    /// Removes an isolated worktree once a card is completed and merged.
    pub fn remove_worktree(&self, worktree_path: &str, force: bool) -> Result<(), WorktreeError> {
        let trimmed = worktree_path.trim();
        let is_repo_root = Path::new(trimmed) == self.repo_root
            || fs::canonicalize(trimmed)
                .ok()
                .is_some_and(|p| Some(p) == fs::canonicalize(&self.repo_root).ok());
        if trimmed.is_empty() || is_repo_root {
            return Err(WorktreeError::GitCommandFailed(
                "refusing to remove main repository worktree".to_string(),
            ));
        }
        let mut args = vec!["worktree".to_string(), "remove".to_string()];
        if force {
            args.push("--force".to_string());
        }
        args.push("--".to_string());
        args.push(worktree_path.to_string());

        let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let output = Self::run_git(&self.repo_root, &arg_refs)?;
        let _ = Self::run_git(&self.repo_root, &["worktree", "prune"]);

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(WorktreeError::GitCommandFailed(stderr));
        }
        Ok(())
    }

    /// Removes a worktree and optionally deletes its checked-out branch (`git branch -D`).
    pub fn remove_worktree_with_options(
        &self,
        path: &str,
        delete_branch: bool,
    ) -> Result<(), String> {
        let branch_to_delete = if delete_branch {
            let wt_path = Path::new(path);
            if wt_path.exists() {
                Self::run_git(wt_path, &["rev-parse", "--abbrev-ref", "HEAD"])
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|b| !b.is_empty() && b != "HEAD" && b != "main" && b != "master")
            } else {
                None
            }
        } else {
            None
        };

        self.remove_worktree(path, true).map_err(|e| e.to_string())?;

        if let Some(branch) = branch_to_delete {
            let del_out = Self::run_git(&self.repo_root, &["branch", "-D", &branch])
                .map_err(|e| e.to_string())?;
            if !del_out.status.success() {
                let stderr = String::from_utf8_lossy(&del_out.stderr).trim().to_string();
                if !stderr.contains("not found") {
                    return Err(stderr);
                }
            }
        }
        Ok(())
    }

    /// Parses `git diff --numstat` output into `(additions, deletions, modified_files)`.
    pub fn parse_numstat(numstat_output: &str) -> (u32, u32, Vec<String>) {
        let mut additions = 0u32;
        let mut deletions = 0u32;
        let mut files = Vec::new();

        for line in numstat_output.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 3 {
                if let Ok(add) = parts[0].parse::<u32>() {
                    additions = additions.saturating_add(add);
                }
                if let Ok(del) = parts[1].parse::<u32>() {
                    deletions = deletions.saturating_add(del);
                }
                files.push(normalize_renamed_path(parts[2]));
            }
        }

        (additions, deletions, files)
    }

    /// True when the repo root is inside a Git work tree. Callers use this to avoid
    /// `git worktree add` (which creates `.worktrees/` before failing) on plain folders.
    pub fn is_git_work_tree(&self) -> bool {
        Self::run_git(&self.repo_root, &["rev-parse", "--is-inside-work-tree"])
            .map(|out| String::from_utf8_lossy(&out.stdout).trim() == "true")
            .unwrap_or(false)
    }

    /// Lists all active Git worktrees in the repository via `git worktree list --porcelain`
    /// and inspects their live diff stats.
    pub fn list_worktrees(&self) -> Vec<WorktreeInfo> {
        if !self.repo_root.join(".git").exists() {
            return Vec::new();
        }
        let output = match Self::run_git(&self.repo_root, &["worktree", "list", "--porcelain"]) {
            Ok(out) if out.status.success() => out,
            _ => return Vec::new(),
        };

        let (_, _, default_br) = self.detect_git_metadata();
        let text = String::from_utf8_lossy(&output.stdout);
        let mut list = Vec::new();
        let mut cur_path: Option<String> = None;
        let mut cur_branch: Option<String> = None;

        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(p) = trimmed.strip_prefix("worktree ") {
                if let Some(prev_path) = cur_path.take() {
                    let mut wt = WorktreeInfo {
                        branch: cur_branch.take().unwrap_or_else(|| "HEAD".to_string()),
                        base_branch: default_br.clone(),
                        path: prev_path,
                        additions: 0,
                        deletions: 0,
                        modified_files: Vec::new(),
                        file_stats: Vec::new(),
                        is_clean: true,
                    };
                    let _ = Self::inspect_live_worktree_with_default(&mut wt, &default_br);
                    list.push(wt);
                }
                cur_path = Some(p.trim().to_string());
            } else if let Some(b) = trimmed.strip_prefix("branch ") {
                let short = b.strip_prefix("refs/heads/").unwrap_or(b).to_string();
                cur_branch = Some(short);
            }
        }

        if let Some(prev_path) = cur_path.take() {
            let mut wt = WorktreeInfo {
                branch: cur_branch.take().unwrap_or_else(|| "HEAD".to_string()),
                base_branch: default_br.clone(),
                path: prev_path,
                additions: 0,
                deletions: 0,
                modified_files: Vec::new(),
                file_stats: Vec::new(),
                is_clean: true,
            };
            let _ = Self::inspect_live_worktree_with_default(&mut wt, &default_br);
            list.push(wt);
        }

        list
    }

    /// Detects `(user_name, repo_name, current_branch)` from the live repository and environment.
    pub fn detect_git_metadata(&self) -> (String, String, String) {
        static CACHED_GIT_USER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let user_name = CACHED_GIT_USER
            .get_or_init(|| {
                Command::new("git")
                    .args(["config", "--global", "user.name"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(crate::env_config::user_name)
                    .unwrap_or_else(|| "developer".to_string())
            })
            .clone();

        let repo_name = self
            .repo_root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                fs::canonicalize(&self.repo_root)
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            })
            .unwrap_or_else(|| "workspace".to_string());

        let dot_git = self.repo_root.join(".git");
        if !dot_git.exists() {
            return (user_name, repo_name, "main".to_string());
        }

        let git_dir = if dot_git.is_dir() {
            Some(dot_git)
        } else if dot_git.is_file() {
            fs::read_to_string(&dot_git).ok().and_then(|raw| {
                raw.lines()
                    .find_map(|l| l.trim().strip_prefix("gitdir:"))
                    .map(|rest| {
                        let p = Path::new(rest.trim());
                        if p.is_absolute() {
                            p.to_path_buf()
                        } else {
                            self.repo_root.join(p)
                        }
                    })
            })
        } else {
            None
        };

        if let Some(ref gdir) = git_dir {
            if let Ok(head_raw) = fs::read_to_string(gdir.join("HEAD")) {
                let head_trim = head_raw.trim();
                if let Some(branch) = head_trim.strip_prefix("ref: refs/heads/") {
                    let b = branch.trim();
                    if !b.is_empty() {
                        return (user_name, repo_name, b.to_string());
                    }
                }
            }
        }

        let raw_branch = Self::run_git(&self.repo_root, &["rev-parse", "--abbrev-ref", "HEAD"])
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty() && s != "HEAD");

        let current_branch = raw_branch.unwrap_or_else(|| {
            Self::run_git(&self.repo_root, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
                .ok()
                .filter(|o| o.status.success())
                .map(|o| {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    s.strip_prefix("origin/").unwrap_or(&s).to_string()
                })
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    if self.branch_exists("main") {
                        Some("main".to_string())
                    } else if self.branch_exists("master") {
                        Some("master".to_string())
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| "main".to_string())
        });

        (user_name, repo_name, current_branch)
    }

    /// Discovers the current repository and any sibling Git repositories in its parent folder.
    /// Returns a list of `(repo_name, canonical_path, current_branch)`.
    pub fn discover_local_repositories(&self) -> Vec<(String, String, String)> {
        let mut results = Vec::new();
        let mut seen_paths = std::collections::HashSet::new();

        let add_candidate = |dir: &Path,
                             results: &mut Vec<(String, String, String)>,
                             seen: &mut std::collections::HashSet<String>| {
            if !dir.join(".git").exists() {
                return;
            }
            if let Ok(canon) = fs::canonicalize(dir) {
                let path_str = canon.to_string_lossy().to_string();
                if seen.contains(&path_str) {
                    return;
                }
                let name = canon
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "repo".to_string());
                let branch = Self::run_git(&canon, &["rev-parse", "--abbrev-ref", "HEAD"])
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "main".to_string());
                seen.insert(path_str.clone());
                results.push((name, path_str, branch));
            }
        };

        add_candidate(&self.repo_root, &mut results, &mut seen_paths);

        if let Ok(canon_root) = fs::canonicalize(&self.repo_root) {
            if let Some(parent) = canon_root.parent() {
                if let Ok(entries) = fs::read_dir(parent) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.is_dir() {
                            add_candidate(&p, &mut results, &mut seen_paths);
                        }
                    }
                }
            }
        }

        results
    }

    /// Opens a worktree or repository directory in an external IDE, Terminal, or Finder.
    pub fn open_in_external_app(&self, target_path: &str, app: &str) -> Result<String, String> {
        self.open_in_external_app_at(target_path, app, None, None)
    }

    /// Opens a worktree or repository directory (and optionally a file/line) in an external IDE, Terminal, or Finder.
    pub fn open_in_external_app_at(
        &self,
        worktree_path: &str,
        app: &str,
        rel_file: Option<&str>,
        line: Option<u32>,
    ) -> Result<String, String> {
        let resolved = if worktree_path.trim().is_empty() {
            self.repo_root.to_string_lossy().to_string()
        } else {
            worktree_path.to_string()
        };
        let path_obj = Path::new(&resolved);
        let dir_to_open = if path_obj.exists() {
            resolved
        } else {
            self.repo_root.to_string_lossy().to_string()
        };
        let dir_canon = fs::canonicalize(&dir_to_open)
            .map_err(|e| format!("invalid directory '{}': {}", dir_to_open, e))?;

        let target_arg = if let Some(rf) = rel_file.map(str::trim).filter(|s| !s.is_empty()) {
            if rf.contains('\0') {
                return Err("invalid file path".to_string());
            }
            let rel_p = Path::new(rf);
            if rel_p.is_absolute()
                || rel_p.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir
                            | std::path::Component::RootDir
                            | std::path::Component::Prefix(_)
                    )
                })
                || rf.split(['/', '\\']).any(|seg| seg == "..")
            {
                return Err(format!("invalid relative file path '{}'", rf));
            }
            let joined = dir_canon.join(rel_p);
            let file_canon = fs::canonicalize(&joined)
                .map_err(|e| format!("invalid target file '{}': {}", rf, e))?;
            if !file_canon.starts_with(&dir_canon) {
                return Err(format!(
                    "refusing to open file outside worktree: '{}'",
                    rf
                ));
            }
            if let Some(ln) = line.filter(|&l| l > 0) {
                if matches!(app, "cursor" | "vscode" | "zed" | "windsurf" | "antigravity") {
                    format!("{}:{}", file_canon.to_string_lossy(), ln)
                } else {
                    file_canon.to_string_lossy().to_string()
                }
            } else {
                file_canon.to_string_lossy().to_string()
            }
        } else {
            dir_canon.to_string_lossy().to_string()
        };

        let dir_str = dir_canon.to_string_lossy().to_string();

        #[cfg(target_os = "macos")]
        let label = {
            let run_open = |app_names: &[&str], target: &str| -> Result<String, String> {
                let mut last_err = String::new();
                for app_name in app_names {
                    let mut cmd = Command::new("open");
                    cmd.args(["-a", app_name, target]);
                    let out = crate::run_command_bounded(
                        cmd,
                        std::time::Duration::from_secs(10),
                        64 * 1024,
                    )?;
                    if out.status.success() {
                        return Ok((*app_name).to_string());
                    }
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    last_err = if stderr.is_empty() {
                        format!("{} の起動に失敗しました (exit {:?})", app_name, out.status.code())
                    } else {
                        stderr
                    };
                }
                Err(last_err)
            };

            match app {
                "antigravity" => run_open(&["Antigravity IDE", "Antigravity"], &target_arg)?,
                "cursor" => run_open(&["Cursor"], &target_arg)?,
                "vscode" => run_open(&["Visual Studio Code"], &target_arg)?,
                "zed" => run_open(&["Zed"], &target_arg)?,
                "windsurf" => run_open(&["Windsurf"], &target_arg)?,
                "ghostty" => run_open(&["Ghostty"], &dir_str)?,
                "iterm" => run_open(&["iTerm", "iTerm2"], &dir_str)?,
                "terminal" => run_open(&["Terminal"], &dir_str)?,
                _ => {
                    let mut cmd = Command::new("open");
                    cmd.arg(&dir_str);
                    let out = crate::run_command_bounded(
                        cmd,
                        std::time::Duration::from_secs(10),
                        64 * 1024,
                    )?;
                    if !out.status.success() {
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        return Err(if stderr.is_empty() {
                            "Finder の起動に失敗しました".to_string()
                        } else {
                            stderr
                        });
                    }
                    "Finder".to_string()
                }
            }
        };

        #[cfg(not(target_os = "macos"))]
        let label = {
            let run_cli = |bin: &str, args: &[&str], label: &str| -> Result<String, String> {
                let mut cmd = Command::new(bin);
                cmd.args(args);
                let out = crate::run_command_bounded(
                    cmd,
                    std::time::Duration::from_secs(10),
                    64 * 1024,
                )?;
                if out.status.success() {
                    return Ok(label.to_string());
                }
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                Err(if stderr.is_empty() {
                    format!("{} の起動に失敗しました (exit {:?})", label, out.status.code())
                } else {
                    stderr
                })
            };

            #[cfg(target_os = "windows")]
            {
                let target = if matches!(
                    app,
                    "cursor" | "vscode" | "zed" | "windsurf" | "antigravity"
                ) {
                    target_arg.as_str()
                } else {
                    dir_str.as_str()
                };
                match app {
                    "cursor" => run_cli("cursor", &["-g", target], "Cursor")?,
                    "vscode" => run_cli("code", &["-g", target], "Visual Studio Code")?,
                    "zed" => run_cli("zed", &[target], "Zed")?,
                    "windsurf" => run_cli("windsurf", &["-g", target], "Windsurf")?,
                    "antigravity" => run_cli("agy", &[target], "Antigravity")?,
                    _ => run_cli("cmd", &["/C", "start", "", &dir_str], "Explorer")?,
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                let target = if matches!(
                    app,
                    "cursor" | "vscode" | "zed" | "windsurf" | "antigravity"
                ) {
                    target_arg.as_str()
                } else {
                    dir_str.as_str()
                };
                match app {
                    "cursor" => run_cli("cursor", &["-g", target], "Cursor")?,
                    "vscode" => run_cli("code", &["-g", target], "Visual Studio Code")?,
                    "zed" => run_cli("zed", &[target], "Zed")?,
                    "windsurf" => run_cli("windsurf", &["-g", target], "Windsurf")?,
                    "antigravity" => run_cli("agy", &[target], "Antigravity")?,
                    _ => run_cli("xdg-open", &[&dir_str], "File Manager")?,
                }
            }
        };

        Ok(format!("{} で {} を開きました", label, target_arg))
    }

    /// Parses `git reflog` subjects (`checkout: moving from A to B`) into the distinct branch names,
    /// newest first, skipping detached SHAs and the given default branches.
    pub fn parse_reflog_checkout_branches(
        reflog_subjects: &str,
        exclude: &[&str],
        limit: usize,
    ) -> Vec<String> {
        let looks_like_sha = |name: &str| {
            name.len() >= 7 && name.len() <= 40 && name.chars().all(|c| c.is_ascii_hexdigit())
        };
        let mut out: Vec<String> = Vec::new();
        for line in reflog_subjects.lines() {
            let Some(rest) = line.trim().strip_prefix("checkout: moving from ") else {
                continue;
            };
            let Some((from, to)) = rest.split_once(" to ") else {
                continue;
            };
            for name in [to.trim(), from.trim()] {
                if name.is_empty()
                    || name == "HEAD"
                    || looks_like_sha(name)
                    || exclude.contains(&name)
                    || out.iter().any(|b| b == name)
                {
                    continue;
                }
                out.push(name.to_string());
            }
            if out.len() >= limit {
                break;
            }
        }
        out.truncate(limit);
        out
    }

    /// Branches this worktree's HEAD has recently been on (from its reflog), excluding default branches.
    pub fn recent_head_branches(&self, worktree_path: &str, limit: usize) -> Vec<String> {
        let wt_path = Path::new(worktree_path);
        if !wt_path.exists() {
            return Vec::new();
        }
        let out = match Self::run_git(wt_path, &["reflog", "show", "HEAD", "-n", "100", "--format=%gs"])
        {
            Ok(o) if o.status.success() => o,
            _ => return Vec::new(),
        };
        let default_branch = match Self::run_git(
            wt_path,
            &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        ) {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .trim()
                .trim_start_matches("origin/")
                .to_string(),
            _ => String::new(),
        };
        let exclude = ["main", "master", default_branch.as_str()];
        Self::parse_reflog_checkout_branches(&String::from_utf8_lossy(&out.stdout), &exclude, limit)
    }

    /// Checks whether a worktree currently has unmerged Git conflict markers (`UU`, `AA`, `DD`, etc.).
    pub fn has_unmerged_conflicts(&self, worktree_path: &str) -> bool {
        let wt_path = Path::new(worktree_path);
        if !wt_path.exists() {
            return false;
        }
        let status_out = match Self::run_git(wt_path, &["status", "--porcelain"]) {
            Ok(o) if o.status.success() => o,
            _ => return false,
        };
        let status_str = String::from_utf8_lossy(&status_out.stdout);
        status_str.lines().any(|line| {
            let prefix = line.get(0..2).unwrap_or("");
            matches!(prefix, "UU" | "AA" | "DD" | "AU" | "UA" | "DU" | "UD")
        })
    }

    /// Queries `gh pr list` for the repository, returning explicit error on CLI/auth failure.
    pub fn probe_github_prs_result(&self) -> Result<String, String> {
        let mut cmd = Command::new("gh");
        cmd.env("GH_PROMPT_DISABLED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .current_dir(&self.repo_root)
            .args([
                "pr",
                "list",
                "--state",
                "all",
                "--limit",
                "20",
                "--json",
                "number,title,headRefName,state,isDraft,mergeable,mergeStateStatus,statusCheckRollup,additions,deletions,url",
            ]);
        let out = crate::run_command_bounded(
            cmd,
            std::time::Duration::from_secs(30),
            2 * 1024 * 1024,
        )
        .map_err(|e| format!("failed to invoke gh: {}", e))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                "gh pr list failed".to_string()
            } else {
                stderr
            });
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.starts_with('[') {
            Ok(s)
        } else {
            Ok("[]".to_string())
        }
    }

    /// Queries `gh pr list` for the repository to synchronize live GitHub Pull Requests, CI status, and diff stats.
    pub fn probe_github_prs(&self) -> String {
        self.probe_github_prs_result()
            .unwrap_or_else(|_| "[]".to_string())
    }

    /// Finds an active worktree by its branch name or path and returns its refreshed live status.
    pub fn inspect_worktree_by_branch_or_path(&self, branch_or_path: &str) -> Option<WorktreeInfo> {
        let req_canon = fs::canonicalize(branch_or_path).ok();
        let worktrees = self.list_worktrees();
        worktrees.into_iter().find(|wt| {
            wt.branch == branch_or_path
                || wt.path == branch_or_path
                || req_canon
                    .as_ref()
                    .and_then(|rc| fs::canonicalize(&wt.path).ok().map(|wc| wc == *rc))
                    .unwrap_or(false)
        })
    }

    /// Lists tracked and untracked (non-ignored) files in the given worktree or repository directory
    /// via `git ls-files --cached --others --exclude-standard`, capped at 5000 files.
    pub fn list_tracked_files(&self, target_dir: &str, max_files: usize) -> Vec<String> {
        let candidate = Path::new(target_dir);
        let dir = if !target_dir.trim().is_empty() && candidate.exists() {
            candidate
        } else {
            &self.repo_root
        };
        let out = match Self::run_git(dir, &["ls-files", "--cached", "--others", "--exclude-standard"]) {
            Ok(o) if o.status.success() => o,
            _ => return Vec::new(),
        };
        let cap = max_files.min(5000);
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .lines()
            .map(|l| l.trim())
            .filter(|l| {
                !l.is_empty()
                    && !l.starts_with(".worktrees/")
                    && !l.starts_with("node_modules/")
                    && !l.starts_with("target/")
                    && !l.starts_with(".git/")
                    && !l.starts_with(".chiasma/")
            })
            .take(cap)
            .map(|s| s.to_string())
            .collect()
    }

    /// Detects the primary package manager / ecosystem of a repository or worktree from its lockfiles.
    pub fn detect_package_manager(&self, dir: &Path) -> &'static str {
        let check_dir = if dir.exists() { dir } else { &self.repo_root };
        if check_dir.join("pnpm-lock.yaml").exists() || check_dir.join("pnpm-workspace.yaml").exists() {
            "pnpm"
        } else if check_dir.join("bun.lockb").exists() || check_dir.join("bun.lock").exists() {
            "bun"
        } else if check_dir.join("yarn.lock").exists() {
            "yarn"
        } else if check_dir.join("package-lock.json").exists() || check_dir.join("package.json").exists() {
            "npm"
        } else if check_dir.join("Cargo.toml").exists() {
            "cargo"
        } else {
            "none"
        }
    }

    fn spawn_and_reap(mut cmd: Command) {
        if let Ok(mut child) = cmd.spawn() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }

    /// Provisions dependencies inside a newly created worktree according to the repository's package manager
    /// (`pnpm`, `bun`, `yarn`, `npm`, `cargo`) and configured strategy (`"auto"`, `"install"`, `"cow_clone"`, `"trust_hooks"`, `"none"`),
    /// avoiding naive `node_modules` symlinks that break `pnpm`/`bun`/realpath resolution.
    pub fn provision_worktree_dependencies(&self, wt_path: &Path, strategy: &str) -> String {
        if !wt_path.exists() || wt_path == self.repo_root || strategy == "none" {
            return "skipped".to_string();
        }

        // 1. Custom project setup script only runs when explicitly trusted
        if strategy == "trust_hooks" {
            for hook_rel in [".chiasma/setup-worktree.sh", ".agent/setup-worktree.sh"] {
                let hook_path = wt_path.join(hook_rel);
                let repo_hook = self.repo_root.join(hook_rel);
                let target_hook = if hook_path.is_file() {
                    Some(hook_path)
                } else if repo_hook.is_file() {
                    Some(repo_hook)
                } else {
                    None
                };
                if let Some(script) = target_hook {
                    let mut cmd = Command::new("/bin/sh");
                    cmd.arg(&script)
                        .current_dir(wt_path)
                        .env("CHIASMA_REPO_ROOT", &self.repo_root)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null());
                    Self::spawn_and_reap(cmd);
                    return format!("custom_script ({})", hook_rel);
                }
            }
        }

        let pm = self.detect_package_manager(wt_path);
        let wt_node_modules = wt_path.join("node_modules");
        if wt_node_modules.exists() {
            return format!("already_present ({})", pm);
        }

        match pm {
            "pnpm" => {
                let mut cmd = Command::new("pnpm");
                cmd.args(["install", "--prefer-offline", "--frozen-lockfile"])
                    .current_dir(wt_path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                Self::spawn_and_reap(cmd);
                "pnpm install --prefer-offline --frozen-lockfile".to_string()
            }
            "bun" => {
                let mut cmd = Command::new("bun");
                cmd.args(["install"])
                    .current_dir(wt_path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                Self::spawn_and_reap(cmd);
                "bun install".to_string()
            }
            "yarn" => {
                let mut cmd = Command::new("yarn");
                cmd.args(["install", "--prefer-offline"])
                    .current_dir(wt_path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                Self::spawn_and_reap(cmd);
                "yarn install --prefer-offline".to_string()
            }
            "npm" => {
                let repo_nm = self.repo_root.join("node_modules");
                if strategy != "install" && repo_nm.is_dir() {
                    let tmp_nm = wt_path.join(format!(".chiasma-nm-tmp-{}", std::process::id()));
                    let _ = fs::remove_dir_all(&tmp_nm);
                    let cloned = Command::new("cp")
                        .args([
                            "-cR",
                            &repo_nm.to_string_lossy(),
                            &tmp_nm.to_string_lossy(),
                        ])
                        .status()
                        .is_ok_and(|s| s.success());
                    if cloned && fs::rename(&tmp_nm, &wt_node_modules).is_ok() {
                        return "apfs_cow_clone (cp -cR node_modules)".to_string();
                    }
                    let _ = fs::remove_dir_all(&tmp_nm);
                }
                let mut cmd = Command::new("npm");
                cmd.args(["install", "--prefer-offline", "--no-audit", "--no-fund"])
                    .current_dir(wt_path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                Self::spawn_and_reap(cmd);
                "npm install --prefer-offline".to_string()
            }
            _ => format!("no_js_deps ({})", pm),
        }
    }

    /// Stages all changes (`git add -A`), unstages ephemeral runtime files & symlinks, and commits them inside the target worktree.
    /// Never silently falls back to `self.repo_root` when `worktree_path` does not exist.
    pub fn commit_worktree_changes(
        &self,
        worktree_path: &str,
        message: &str,
    ) -> Result<(String, WorktreeInfo), WorktreeError> {
        let trimmed_path = worktree_path.trim();
        if trimmed_path.is_empty() {
            return Err(WorktreeError::GitCommandFailed(
                "worktree path is empty; refusing implicit fallback to main repo".to_string(),
            ));
        }
        let dir = Path::new(trimmed_path);
        if !dir.exists() || !dir.is_dir() {
            return Err(WorktreeError::GitCommandFailed(format!(
                "worktree directory '{}' does not exist",
                trimmed_path
            )));
        }
        if !dir.join(".git").exists() {
            return Err(WorktreeError::GitCommandFailed(format!(
                "worktree directory '{}' is missing .git metadata",
                trimmed_path
            )));
        }

        let commit_msg = if message.trim().is_empty() {
            "chore: update worktree changes"
        } else {
            message.trim()
        };

        let add_out = Self::run_git(dir, &["add", "-A"])?;
        if !add_out.status.success() {
            let stderr = String::from_utf8_lossy(&add_out.stderr).trim().to_string();
            return Err(WorktreeError::GitCommandFailed(stderr));
        }

        // Unstage ephemeral runtime files & runtime-created skill/agent symlinks
        let mut unstage_paths = vec![
            ".agent",
            ".agent-kanban",
            ".chiasma",
            ".codex",
            ".mcp.json",
        ];
        for link_rel in [
            ".claude/skills",
            ".claude/agents",
            ".agents/skills",
            ".agents/agents",
            ".codex/skills",
            ".codex/agents",
        ] {
            if fs::symlink_metadata(dir.join(link_rel))
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                unstage_paths.push(link_rel);
            }
        }

        let has_head = Self::run_git(dir, &["rev-parse", "--verify", "HEAD"])
            .map(|o| o.status.success())
            .unwrap_or(false);
        if has_head {
            let mut reset_args = vec!["reset", "HEAD", "--"];
            reset_args.extend_from_slice(&unstage_paths);
            let reset_out = Self::run_git(dir, &reset_args)?;
            if !reset_out.status.success() {
                let stderr = String::from_utf8_lossy(&reset_out.stderr).trim().to_string();
                return Err(WorktreeError::GitCommandFailed(format!(
                    "failed to unstage ephemeral runtime paths: {}",
                    stderr
                )));
            }
        } else {
            let mut rm_args = vec!["rm", "-r", "--cached", "--ignore-unmatch", "--"];
            rm_args.extend_from_slice(&unstage_paths);
            let rm_out = Self::run_git(dir, &rm_args)?;
            if !rm_out.status.success() {
                let stderr = String::from_utf8_lossy(&rm_out.stderr).trim().to_string();
                return Err(WorktreeError::GitCommandFailed(format!(
                    "failed to unstage ephemeral runtime paths: {}",
                    stderr
                )));
            }
        }

        let staged_out = Self::run_git(dir, &["diff", "--cached", "--name-only"])?;
        let has_changes = !String::from_utf8_lossy(&staged_out.stdout).trim().is_empty();

        if !has_changes {
            return Err(WorktreeError::GitCommandFailed(
                "コミット対象の変更がありません".to_string(),
            ));
        }

        let commit_out = Self::run_git(dir, &["commit", "-m", commit_msg])?;
        if !commit_out.status.success() {
            let stderr = String::from_utf8_lossy(&commit_out.stderr).trim().to_string();
            return Err(WorktreeError::GitCommandFailed(stderr));
        }

        let hash_out = Self::run_git(dir, &["rev-parse", "--short", "HEAD"])?;
        let short_hash = String::from_utf8_lossy(&hash_out.stdout).trim().to_string();
        let branch_out = Self::run_git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?;
        let branch = String::from_utf8_lossy(&branch_out.stdout).trim().to_string();

        let mut info = WorktreeInfo {
            branch: if branch.is_empty() {
                "HEAD".to_string()
            } else {
                branch
            },
            base_branch: "main".to_string(),
            path: dir.to_string_lossy().to_string(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        };
        let _ = self.inspect_live_worktree(&mut info);

        Ok((short_hash, info))
    }

    /// Stages (`stage = true`) or unstages (`stage = false`) specific relative paths inside `worktree_path`.
    pub fn stage_worktree_files(
        &self,
        worktree_path: &str,
        paths: &[String],
        stage: bool,
    ) -> Result<(), String> {
        let trimmed_path = worktree_path.trim();
        if trimmed_path.is_empty() {
            return Err("worktree path is empty".to_string());
        }
        let dir = Path::new(trimmed_path);
        if !dir.exists() || !dir.is_dir() || !dir.join(".git").exists() {
            return Err(format!("invalid worktree directory '{}'", trimmed_path));
        }
        let wt_canon = fs::canonicalize(dir)
            .map_err(|e| format!("invalid worktree path '{}': {}", trimmed_path, e))?;
        let mut clean_paths: Vec<String> = Vec::with_capacity(paths.len());
        for p in paths {
            let (clean, _) = Self::validate_worktree_relative_path(&wt_canon, p, true)?;
            clean_paths.push(clean);
        }
        if clean_paths.is_empty() {
            return Ok(());
        }
        let clean_refs: Vec<&str> = clean_paths.iter().map(String::as_str).collect();

        if stage {
            let mut args = vec!["add", "--"];
            args.extend_from_slice(&clean_refs);
            let out = Self::run_git(&wt_canon, &args).map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
        } else {
            let has_head = Self::run_git(&wt_canon, &["rev-parse", "--verify", "HEAD"])
                .map(|o| o.status.success())
                .unwrap_or(false);
            let mut args = if has_head {
                vec!["reset", "HEAD", "--"]
            } else {
                vec!["rm", "-r", "--cached", "--ignore-unmatch", "--"]
            };
            args.extend_from_slice(&clean_refs);
            let out = Self::run_git(&wt_canon, &args).map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
        }
        Ok(())
    }

    /// Performs a dry-run merge conflict check using `git merge-tree --write-tree` without modifying
    /// the working tree or index, returning a list of conflicting file paths (empty if clean).
    pub fn check_merge_conflicts(
        &self,
        source_branch: &str,
        target_branch: &str,
    ) -> Result<Vec<String>, String> {
        let src = source_branch.trim();
        let tgt = target_branch.trim();
        Self::validate_branch_name(src).map_err(|e| e.to_string())?;
        Self::validate_branch_name(tgt).map_err(|e| e.to_string())?;

        let out = Self::run_git(
            &self.repo_root,
            &["merge-tree", "--write-tree", tgt, src],
        )
        .map_err(|e| e.to_string())?;

        if out.status.success() {
            return Ok(Vec::new());
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let mut conflicts: Vec<String> = Vec::new();
        for line in stdout.lines() {
            let trimmed = line.trim();
            if let Some(idx) = trimmed.find("Merge conflict in ") {
                let path = trimmed[idx + "Merge conflict in ".len()..].trim();
                if !path.is_empty() && !conflicts.contains(&path.to_string()) {
                    conflicts.push(path.to_string());
                }
            } else if let Some((_, path_part)) = trimmed.split_once('\t') {
                let path = path_part.trim();
                if !path.is_empty() && !conflicts.contains(&path.to_string()) {
                    conflicts.push(path.to_string());
                }
            }
        }
        if conflicts.is_empty() {
            let err_msg = stderr.trim();
            if !err_msg.is_empty() {
                return Err(err_msg.to_string());
            }
        }
        Ok(conflicts)
    }

    /// Merges `source_branch` into `target_branch`, ensuring `target_branch` is checked out in `self.repo_root`
    /// and committing any pending uncommitted edits in `source_branch`'s worktree first.
    pub fn merge_worktree_branch(
        &self,
        source_branch: &str,
        target_branch: &str,
    ) -> Result<String, WorktreeError> {
        let src = source_branch.trim();
        let tgt = target_branch.trim();
        if src.is_empty() || tgt.is_empty() {
            return Err(WorktreeError::GitCommandFailed(
                "source or target branch is empty".to_string(),
            ));
        }
        Self::validate_branch_name(src)?;
        Self::validate_branch_name(tgt)?;

        if src == tgt {
            return Ok(format!("ブランチ {} は既に {} と同期しています", src, tgt));
        }

        if !self.branch_exists(src) {
            return Err(WorktreeError::GitCommandFailed(format!(
                "マージ対象ブランチ '{}' が見つかりません",
                src
            )));
        }
        if !self.branch_exists(tgt) {
            return Err(WorktreeError::GitCommandFailed(format!(
                "統合先ブランチ '{}' が見つかりません",
                tgt
            )));
        }

        // If an active worktree for `source_branch` has uncommitted changes, commit them before merging
        if let Some(wt) = self.inspect_worktree_by_branch_or_path(src) {
            if !wt.is_clean && Path::new(&wt.path).exists() && Path::new(&wt.path) != self.repo_root {
                let auto_msg = format!("feat: complete worktree changes on {}", src);
                self.commit_worktree_changes(&wt.path, &auto_msg)?;
            }
        }

        // Ensure repo_root is on `target_branch` before merging
        let head_out = Self::run_git(&self.repo_root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
        let current_head = String::from_utf8_lossy(&head_out.stdout).trim().to_string();
        let mut switched_branch = false;
        if current_head != tgt {
            let repo_status = Self::run_git(&self.repo_root, &["status", "--porcelain"])?;
            let dirty = String::from_utf8_lossy(&repo_status.stdout)
                .lines()
                .any(|l| {
                    let p = l.get(3..).unwrap_or("").trim();
                    !p.is_empty() && !Self::is_ephemeral_or_runtime_symlink(&self.repo_root, p)
                });
            if dirty {
                return Err(WorktreeError::GitCommandFailed(format!(
                    "メインリポジトリ ({}) に未コミットの変更があるため '{}' へ切り替えられません",
                    current_head, tgt
                )));
            }
            let co_out = Self::run_git(&self.repo_root, &["checkout", tgt])?;
            if !co_out.status.success() {
                let stderr = String::from_utf8_lossy(&co_out.stderr).trim().to_string();
                return Err(WorktreeError::GitCommandFailed(format!(
                    "ブランチ '{}' への切り替えに失敗しました: {}",
                    tgt, stderr
                )));
            }
            switched_branch = true;
        }

        let merge_out = Self::run_git(&self.repo_root, &["merge", "--no-edit", src])?;
        if !merge_out.status.success() {
            let _ = Self::run_git(&self.repo_root, &["merge", "--abort"]);
        }
        if switched_branch && !current_head.is_empty() && current_head != "HEAD" {
            let _ = Self::run_git(&self.repo_root, &["checkout", &current_head]);
        }

        if merge_out.status.success() {
            Ok(format!("{} を {} にマージしました", src, tgt))
        } else {
            let stderr = String::from_utf8_lossy(&merge_out.stderr).trim().to_string();
            Err(WorktreeError::GitCommandFailed(stderr))
        }
    }

    fn run_git_push(dir: &Path, args: &[&str]) -> Result<PushOutcome, PushError> {
        let out = Self::run_git(dir, args)
            .map_err(|e| PushError::Failed(format!("git push 起動失敗: {}", e)))?;
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if out.status.success() {
            return Ok(if stderr.contains("Everything up-to-date") {
                PushOutcome::UpToDate
            } else {
                PushOutcome::Pushed
            });
        }
        if stderr.contains("non-fast-forward")
            || stderr.contains("fetch first")
            || stderr.contains("[rejected]")
        {
            return Err(PushError::NonFastForward(stderr));
        }
        Err(PushError::Failed(stderr))
    }

    /// Pushes `branch` to `origin` (never forced). With `set_upstream` it also sets the tracking branch.
    pub fn push_branch(
        dir: &Path,
        branch: &str,
        set_upstream: bool,
    ) -> Result<PushOutcome, PushError> {
        if branch.trim().is_empty() || branch.starts_with('-') {
            return Err(PushError::Failed("ブランチ名が不正です".to_string()));
        }
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        let mut args = vec!["push"];
        if set_upstream {
            args.push("-u");
        }
        args.extend(["origin", &refspec]);
        Self::run_git_push(dir, &args)
    }

    /// Pushes a specific verified commit SHA to `origin`'s `refs/heads/<branch>` (never forced).
    pub fn push_commit(
        dir: &Path,
        commit_sha: &str,
        branch: &str,
    ) -> Result<PushOutcome, PushError> {
        if commit_sha.trim().is_empty()
            || commit_sha.starts_with('-')
            || branch.trim().is_empty()
            || branch.starts_with('-')
        {
            return Err(PushError::Failed(
                "コミット SHA またはブランチ名が不正です".to_string(),
            ));
        }
        let refspec = format!("{commit_sha}:refs/heads/{branch}");
        Self::run_git_push(dir, &["push", "origin", &refspec])
    }

    /// Pushes `branch` to `origin` and creates a GitHub Pull Request via `gh pr create`.
    pub fn create_pull_request(
        &self,
        worktree_path: &str,
        branch: &str,
        base_branch: &str,
        title: &str,
        body: &str,
    ) -> Result<String, String> {
        let candidate = Path::new(worktree_path);
        let dir = if !worktree_path.trim().is_empty() && candidate.exists() {
            candidate
        } else {
            &self.repo_root
        };

        Self::push_branch(dir, branch, true).map_err(|e| e.to_string())?;

        let pr_body = if body.trim().is_empty() {
            format!("Worktree PR for `{}` -> `{}`", branch, base_branch)
        } else {
            body.trim().to_string()
        };

        let mut cmd = Command::new("gh");
        cmd.env("GH_PROMPT_DISABLED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .current_dir(dir)
            .args([
                "pr",
                "create",
                "--head",
                branch,
                "--base",
                base_branch,
                "--title",
                title,
                "--body",
                &pr_body,
            ]);
        let out = crate::run_command_bounded(
            cmd,
            std::time::Duration::from_secs(30),
            2 * 1024 * 1024,
        )
        .map_err(|e| format!("gh pr create 起動失敗: {}", e))?;

        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if stderr.is_empty() {
                "gh pr create failed".to_string()
            } else {
                stderr
            })
        }
    }

    /// Creates a GitHub Pull Request after pushing `branch` to `origin`.
    pub fn create_or_describe_pr(
        &self,
        worktree_path: &str,
        branch: &str,
        base_branch: &str,
        title: &str,
    ) -> (String, String) {
        match self.create_pull_request(worktree_path, branch, base_branch, title, "") {
            Ok(url) => ("created".to_string(), url),
            Err(err) => ("error".to_string(), err),
        }
    }

    pub fn repo_root(&self) -> &Path {
        &self.repo_root
    }

    /// Resolves `<checkout_root>/target` for a Cargo repository or worktree so deterministic
    /// verification never reuses test/build artifacts compiled from another checkout.
    pub fn isolated_cargo_target_dir_for(cwd: &Path) -> Option<PathBuf> {
        let mut cur = cwd;
        let mut found: Option<PathBuf> = None;
        loop {
            if cur.join("Cargo.toml").is_file() {
                found = Some(cur.join("target"));
            }
            if cur.join(".git").exists() {
                break;
            }
            match cur.parent() {
                Some(parent) if parent != cur => cur = parent,
                _ => break,
            }
        }
        found
    }

    /// Pins `CARGO_TARGET_DIR` to the target checkout's own `target/` (or removes any inherited
    /// `CARGO_TARGET_DIR` for non-Cargo checkouts) so verification only tests the target worktree.
    pub fn apply_isolated_cargo_target_dir(cmd: &mut Command, cwd: &Path) {
        if let Some(target_dir) = Self::isolated_cargo_target_dir_for(cwd) {
            cmd.env("CARGO_TARGET_DIR", target_dir);
        } else {
            cmd.env_remove("CARGO_TARGET_DIR");
        }
    }

    fn apply_isolated_cargo_target_dir_with_override(
        command: &mut Command,
        cwd: &Path,
        has_explicit_override: bool,
    ) {
        if has_explicit_override {
            return;
        }
        if let Some(target_dir) = Self::isolated_cargo_target_dir_for(cwd) {
            command.env("CARGO_TARGET_DIR", target_dir);
        }
    }

    /// Sets `CARGO_TARGET_DIR` to the target checkout's own `target/` unless the user explicitly
    /// set `CARGO_TARGET_DIR`, avoiding cross-checkout Cargo artifact reuse in agent/shell runs
    /// while respecting explicit user overrides.
    pub fn apply_isolated_cargo_target_dir_if_unset(command: &mut Command, cwd: &Path) {
        Self::apply_isolated_cargo_target_dir_with_override(
            command,
            cwd,
            crate::env_config::has_explicit_cargo_target_dir(),
        );
    }
}

pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 28 {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_name_belongs_to_card_distinguishes_siblings_sharing_prefix() {
        let mgr = WorktreeManager::new("/tmp/repo", "/tmp/repo-wt");
        let a = "session-1796130000001";
        let b = "session-1796130000002";
        let spec_a = mgr.compute_worktree_spec(a, "Fix bug", "main");
        let spec_b = mgr.compute_worktree_spec(b, "Other task", "main");
        assert!(WorktreeManager::name_belongs_to_card(&spec_a.branch, a));
        assert!(!WorktreeManager::name_belongs_to_card(&spec_a.branch, b));
        assert!(WorktreeManager::name_belongs_to_card(&spec_b.branch, b));
        assert!(!WorktreeManager::name_belongs_to_card(&spec_b.branch, a));

        let qa = "quick-1796130000001";
        let qb = "quick-1796130000002";
        let qspec_a = mgr.compute_worktree_spec(qa, "", "main");
        let qspec_b = mgr.compute_worktree_spec(qb, "", "main");
        assert!(WorktreeManager::name_belongs_to_card(&qspec_a.branch, qa));
        assert!(!WorktreeManager::name_belongs_to_card(&qspec_a.branch, qb));
        assert!(WorktreeManager::name_belongs_to_card(&qspec_b.branch, qb));
        assert!(!WorktreeManager::name_belongs_to_card(&qspec_b.branch, qa));

        assert!(!WorktreeManager::name_belongs_to_card(&spec_a.branch, ""));
        assert!(!WorktreeManager::name_belongs_to_card(&spec_a.branch, "!!!"));
        assert!(!WorktreeManager::name_belongs_to_card("feat/issue-42-fix", "issue-4"));
        assert!(WorktreeManager::name_belongs_to_card("feat/issue-42-fix", "issue-42"));
    }

    #[test]
    fn test_parse_reflog_checkout_branches_dedupes_and_skips_defaults() {
        let reflog = "commit: x\ncheckout: moving from feat/b to feat/c\ncheckout: moving from main to feat/b\ncheckout: moving from 1a2b3c4d5e to feat/b\ncheckout: moving from feat/a to main\n";
        let got = WorktreeManager::parse_reflog_checkout_branches(reflog, &["main", "master"], 10);
        assert_eq!(got, vec!["feat/c", "feat/b", "feat/a"]);
        let limited = WorktreeManager::parse_reflog_checkout_branches(reflog, &["main"], 1);
        assert_eq!(limited, vec!["feat/c"]);
    }

    #[test]
    fn test_compute_worktree_spec_and_numstat() {
        let mgr = WorktreeManager::new("/repo/app", "/repo/.worktrees");
        let spec = mgr.compute_worktree_spec("issue-42", "Implement OAuth2 PKCE Flow!", "main");

        assert_eq!(spec.branch, "feat/issue-42-implement-oauth2-pkce-flow");
        assert_eq!(
            spec.path,
            "/repo/.worktrees/issue-42-implement-oauth2-pkce-flow"
        );

        let sample_numstat = "45\t12\tsrc/auth/pkce.rs\n18\t0\tsrc/auth/mod.rs\n";
        let (add, del, files) = WorktreeManager::parse_numstat(sample_numstat);
        assert_eq!(add, 63);
        assert_eq!(del, 12);
        assert_eq!(files, vec!["src/auth/pkce.rs", "src/auth/mod.rs"]);
    }

    #[test]
    fn test_is_git_work_tree_distinguishes_plain_folder() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("agent-kanban-is-git-{}", nanos));
        fs::create_dir_all(&dir).unwrap();
        let mgr = WorktreeManager::new(&dir, dir.join(".worktrees"));
        assert!(!mgr.is_git_work_tree());
        assert!(Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&dir)
            .args(["init", "-b", "main"])
            .output()
            .unwrap()
            .status
            .success());
        assert!(mgr.is_git_work_tree());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_live_git_worktree_lifecycle() {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_base = std::env::temp_dir().join(format!("agent-kanban-wt-test-{}", nanos));
        let repo_dir = tmp_base.join("repo");
        let wt_base = tmp_base.join("worktrees");
        fs::create_dir_all(&repo_dir).unwrap();

        // Initialize a real temporary Git repository on "main"
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["init", "-b", "main"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.email", "test@agentkanban.dev"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.name", "AgentKanban Test"])
            .status()
            .unwrap()
            .success());

        fs::write(repo_dir.join("lib.rs"), "pub fn hello() -> i32 {\n    1\n}\n").unwrap();
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["add", "."])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["commit", "-m", "initial commit"])
            .status()
            .unwrap()
            .success());

        // Provision an isolated Git worktree for card "issue-77"
        let mgr = WorktreeManager::new(&repo_dir, &wt_base);
        let spec = mgr.compute_worktree_spec("issue-77", "Add live subprocess runner", "main");
        let mut live_wt = mgr.ensure_worktree(&spec).expect("should create real git worktree");
        assert!(Path::new(&live_wt.path).exists());
        assert!(live_wt.is_clean);

        // Modify a file inside the isolated worktree and inspect live diff stats
        let wt_lib = Path::new(&live_wt.path).join("lib.rs");
        fs::write(
            &wt_lib,
            "pub fn hello() -> i32 {\n    42\n}\npub fn added() {}\n",
        )
        .unwrap();

        mgr.inspect_live_worktree(&mut live_wt)
            .expect("should inspect live worktree");
        assert!(!live_wt.is_clean);
        assert_eq!(live_wt.additions, 2);
        assert_eq!(live_wt.deletions, 1);
        assert!(live_wt.modified_files.contains(&"lib.rs".to_string()));

        let unified = mgr
            .capture_unified_diff(&live_wt.path, 4096)
            .expect("should capture unified diff");
        assert!(unified.contains("+pub fn added() {}"));

        // Write .agent/kanban-task.md context file and remove worktree
        let ctx_path = mgr
            .write_worktree_task_context(&live_wt.path, "# Task Context")
            .expect("should write context file");
        assert!(ctx_path.exists());

        mgr.remove_worktree(&live_wt.path, true)
            .expect("should remove worktree cleanly");
        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_lockfile_package_manager_detection() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_dir = std::env::temp_dir().join(format!("chiasma-pkgmgr-test-{}", nanos));
        fs::create_dir_all(&tmp_dir).unwrap();
        let mgr = WorktreeManager::new(&tmp_dir, tmp_dir.join(".worktrees"));

        fs::write(tmp_dir.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
        assert_eq!(mgr.detect_package_manager(&tmp_dir), "pnpm");
        let _ = fs::remove_file(tmp_dir.join("pnpm-lock.yaml"));

        fs::write(tmp_dir.join("bun.lockb"), "").unwrap();
        assert_eq!(mgr.detect_package_manager(&tmp_dir), "bun");
        let _ = fs::remove_file(tmp_dir.join("bun.lockb"));

        fs::write(tmp_dir.join("yarn.lock"), "").unwrap();
        assert_eq!(mgr.detect_package_manager(&tmp_dir), "yarn");
        let _ = fs::remove_file(tmp_dir.join("yarn.lock"));

        fs::write(tmp_dir.join("package-lock.json"), "{}").unwrap();
        assert_eq!(mgr.detect_package_manager(&tmp_dir), "npm");

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_worktree_utf8_diff_untracked_and_safe_merge() {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_base = std::env::temp_dir().join(format!("chiasma-wt-safe-merge-{}", nanos));
        let repo_dir = tmp_base.join("repo");
        let wt_base = tmp_base.join("worktrees");
        fs::create_dir_all(&repo_dir).unwrap();

        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["init", "-b", "main"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.email", "test@chiasma.dev"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.name", "Chiasma Test"])
            .status()
            .unwrap()
            .success());
        fs::write(repo_dir.join("README.md"), "# Init\n").unwrap();
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["add", "."])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["commit", "-m", "init"])
            .status()
            .unwrap()
            .success());
        // Switch main repo onto a separate branch to prove merge_worktree_branch checks out target_branch
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["checkout", "-b", "other"])
            .status()
            .unwrap()
            .success());

        let mgr = WorktreeManager::new(&repo_dir, &wt_base);
        // Invalid worktree path must error instead of committing main repo
        assert!(mgr.commit_worktree_changes("/nonexistent/wt/path", "msg").is_err());

        let spec = mgr.compute_worktree_spec("qs-123456789012345678", "日本語機能実装", "main");
        let mut wt = mgr.ensure_worktree(&spec).unwrap();

        // Untracked Japanese file should be counted in file_stats & captured safely under small max_bytes
        fs::write(
            Path::new(&wt.path).join("notes.txt"),
            "日本語の仕様書ドキュメントテスト\n二行目の日本語テスト文字列\n",
        )
        .unwrap();
        mgr.inspect_live_worktree(&mut wt).unwrap();
        assert_eq!(wt.additions, 2);
        assert!(wt.file_stats.iter().any(|s| s.path == "notes.txt" && s.status == "?"));

        let small_diff = mgr.capture_unified_diff(&wt.path, 95).unwrap();
        assert!(small_diff.contains("... [diff truncated]"));

        // Merge should switch repo_dir from `other` to `main`, merge `wt.branch`, and restore `other`
        let msg = mgr.merge_worktree_branch(&wt.branch, "main").unwrap();
        assert!(msg.contains("マージしました"));
        let head_out = Command::new("git")
            .current_dir(&repo_dir)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&head_out.stdout).trim(), "other");
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["checkout", "main"])
            .status()
            .unwrap()
            .success());
        assert!(repo_dir.join("notes.txt").exists());

        // Nonexistent source branch must fail, not fake success
        assert!(mgr.merge_worktree_branch("feat/does-not-exist", "main").is_err());

        let _ = mgr.remove_worktree(&wt.path, true);
        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_discard_file_changes_tracked_untracked_and_traversal() {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_base = std::env::temp_dir().join(format!("chiasma-wt-discard-{}", nanos));
        let repo_dir = tmp_base.join("repo");
        let wt_base = tmp_base.join("worktrees");
        fs::create_dir_all(&repo_dir).unwrap();

        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["init", "-b", "main"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.email", "test@chiasma.dev"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.name", "Chiasma Test"])
            .status()
            .unwrap()
            .success());
        fs::write(repo_dir.join("main.txt"), "original\n").unwrap();
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["add", "."])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["commit", "-m", "init"])
            .status()
            .unwrap()
            .success());

        let mgr = WorktreeManager::new(&repo_dir, &wt_base);
        let repo_str = repo_dir.to_string_lossy().to_string();

        // Reject traversal & .git
        assert!(mgr.discard_file_changes(&repo_str, "../secret.txt").is_err());
        assert!(mgr.discard_file_changes(&repo_str, ".git/config").is_err());
        assert!(mgr.discard_file_changes(&repo_str, "./.git").is_err());
        assert!(mgr.discard_file_changes(&repo_str, ".GIT/HEAD").is_err());
        assert!(mgr.discard_file_changes(&repo_str, ".\\.git").is_err());

        // Inside a real git worktree, `.git` is a regular file: `./.git` must still be rejected
        let wt_spec = mgr.compute_worktree_spec("wt-git-guard", "guard", "main");
        let live_wt = mgr.ensure_worktree(&wt_spec).expect("create worktree");
        assert!(Path::new(&live_wt.path).join(".git").is_file());
        assert!(mgr.discard_file_changes(&live_wt.path, "./.git").is_err());
        assert!(Path::new(&live_wt.path).join(".git").is_file());
        let _ = mgr.remove_worktree(&live_wt.path, true);

        // Non-git directory must fail commit_worktree_changes instead of walking up to main repo
        let non_git_dir = tmp_base.join("not-a-worktree");
        fs::create_dir_all(&non_git_dir).unwrap();
        assert!(mgr
            .commit_worktree_changes(&non_git_dir.to_string_lossy(), "should fail")
            .is_err());

        // Tracked modification discard
        fs::write(repo_dir.join("main.txt"), "modified\nsecond line\n").unwrap();
        let after_tracked = mgr
            .discard_file_changes(&repo_str, "main.txt")
            .expect("should revert tracked file");
        assert!(after_tracked.is_clean);
        assert_eq!(fs::read_to_string(repo_dir.join("main.txt")).unwrap(), "original\n");

        // Untracked file discard
        fs::write(repo_dir.join("untracked.tmp"), "temp data\n").unwrap();
        let after_untracked = mgr
            .discard_file_changes(&repo_str, "untracked.tmp")
            .expect("should remove untracked file");
        assert!(after_untracked.is_clean);
        assert!(!repo_dir.join("untracked.tmp").exists());

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_apply_isolated_cargo_target_dir_if_unset_respects_explicit_override() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_base = std::env::temp_dir().join(format!("chiasma-cargo-target-opt-{nanos}"));
        let rust_repo = tmp_base.join("rust-repo");
        let rust_wt = rust_repo.join(".worktrees").join("feat-split");
        let js_wt = tmp_base.join("js-repo").join(".worktrees").join("feat-ui");
        fs::create_dir_all(&rust_wt).unwrap();
        fs::create_dir_all(&js_wt).unwrap();
        fs::write(rust_repo.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(rust_wt.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(rust_wt.join(".git"), "gitdir: ../../.git/worktrees/feat-split\n").unwrap();
        fs::write(js_wt.join(".git"), "gitdir: ../../.git/worktrees/feat-ui\n").unwrap();

        let probe_env = |cwd: &Path, inherited: Option<&Path>| -> String {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "printf '%s' \"${CARGO_TARGET_DIR:-}\""]);
            cmd.env_remove("CARGO_TARGET_DIR");
            if let Some(explicit) = inherited {
                cmd.env("CARGO_TARGET_DIR", explicit);
            }
            WorktreeManager::apply_isolated_cargo_target_dir_with_override(
                &mut cmd,
                cwd,
                inherited.is_some(),
            );
            let out = cmd.output().expect("probe shell should run");
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).into_owned()
        };

        assert_eq!(
            probe_env(&rust_wt, None),
            rust_wt.join("target").to_string_lossy()
        );
        assert_eq!(probe_env(&js_wt, None), "");

        let custom = tmp_base.join("custom-target");
        assert_eq!(
            probe_env(&rust_wt, Some(&custom)),
            custom.to_string_lossy()
        );
        assert_eq!(
            probe_env(&js_wt, Some(&custom)),
            custom.to_string_lossy()
        );

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_untracked_files_stage_unstage_file_stats_and_empty_commit_error() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-wt-stage-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = tmp_base.join("repo");
        let wt_base = tmp_base.join("wts");
        fs::create_dir_all(&repo_dir).unwrap();

        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["init", "-b", "main"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.name", "Test"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.email", "test@example.com"])
            .status()
            .unwrap()
            .success());
        fs::write(repo_dir.join("tracked.txt"), "hello\n").unwrap();
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["add", "-A"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["commit", "-m", "init"])
            .status()
            .unwrap()
            .success());

        let mgr = WorktreeManager::new(&repo_dir, &wt_base);
        let repo_str = repo_dir.to_string_lossy().to_string();

        // 1. Empty commit must return explicit error
        let empty_err = mgr
            .commit_worktree_changes(&repo_str, "empty")
            .expect_err("empty commit must fail");
        assert!(empty_err.to_string().contains("コミット対象の変更がありません"));

        // 2. Untracked file appears in list_tracked_files and WorktreeFileStat.{uncommitted, staged}
        fs::write(repo_dir.join("new_untracked.rs"), "fn main() {}\n").unwrap();
        let files = mgr.list_tracked_files(&repo_str, 5000);
        assert!(files.contains(&"tracked.txt".to_string()));
        assert!(files.contains(&"new_untracked.rs".to_string()));

        let mut wt = WorktreeInfo {
            branch: "main".to_string(),
            base_branch: "main".to_string(),
            path: repo_str.clone(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        };
        mgr.inspect_live_worktree(&mut wt).unwrap();
        let stat = wt
            .file_stats
            .iter()
            .find(|f| f.path == "new_untracked.rs")
            .unwrap();
        assert!(stat.uncommitted);
        assert!(!stat.staged);

        // 3. stage_worktree_files stages and unstages cleanly
        mgr.stage_worktree_files(&repo_str, &["new_untracked.rs".to_string()], true)
            .unwrap();
        mgr.inspect_live_worktree(&mut wt).unwrap();
        let stat_staged = wt
            .file_stats
            .iter()
            .find(|f| f.path == "new_untracked.rs")
            .unwrap();
        assert!(stat_staged.uncommitted);
        assert!(stat_staged.staged);

        mgr.stage_worktree_files(&repo_str, &["new_untracked.rs".to_string()], false)
            .unwrap();
        mgr.inspect_live_worktree(&mut wt).unwrap();
        let stat_unstaged = wt
            .file_stats
            .iter()
            .find(|f| f.path == "new_untracked.rs")
            .unwrap();
        assert!(stat_unstaged.uncommitted);
        assert!(!stat_unstaged.staged);

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_worktree_path_hardening_and_merge_conflicts() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-wt-hardening-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = tmp_base.join("repo");
        let outside_dir = tmp_base.join("outside");
        let wt_base = tmp_base.join("worktrees");
        fs::create_dir_all(&repo_dir).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("secret.txt"), "top-secret\n").unwrap();

        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["init", "-b", "main"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.name", "Test"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "user.email", "test@example.com"])
            .status()
            .unwrap()
            .success());
        fs::write(repo_dir.join("conflict.txt"), "base\n").unwrap();
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["add", "-A"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["commit", "-m", "base"])
            .status()
            .unwrap()
            .success());

        // Create a conflicting branch
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["checkout", "-b", "feat"])
            .status()
            .unwrap()
            .success());
        fs::write(repo_dir.join("conflict.txt"), "feat\n").unwrap();
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["commit", "-am", "feat"])
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["checkout", "main"])
            .status()
            .unwrap()
            .success());
        fs::write(repo_dir.join("conflict.txt"), "main\n").unwrap();
        assert!(Command::new("git")
            .current_dir(&repo_dir)
            .args(["commit", "-am", "main"])
            .status()
            .unwrap()
            .success());

        let mgr = WorktreeManager::new(&repo_dir, &wt_base);
        let repo_str = repo_dir.to_string_lossy().to_string();

        // 1. check_merge_conflicts returns only the path without CONFLICT (...) prose
        let conflicts = mgr.check_merge_conflicts("feat", "main").unwrap();
        assert_eq!(conflicts, vec!["conflict.txt".to_string()]);

        // 2. Symlink escaping worktree must be rejected by diff, stage, and open_in_external_app_at
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside_dir.join("secret.txt"),
                repo_dir.join("escape_link.txt"),
            )
            .unwrap();
            assert!(mgr
                .capture_file_unified_diff(&repo_str, "main", "escape_link.txt", 4096)
                .is_err());
            assert!(mgr
                .stage_worktree_files(&repo_str, &["escape_link.txt".to_string()], true)
                .is_err());
            assert!(mgr
                .open_in_external_app_at(&repo_str, "cursor", Some("escape_link.txt"), Some(1))
                .is_err());
        }

        // 3. Traversal, absolute, NUL, and .git variants must be rejected
        assert!(mgr
            .open_in_external_app_at(&repo_str, "cursor", Some("../outside/secret.txt"), None)
            .is_err());
        assert!(mgr
            .open_in_external_app_at(&repo_str, "cursor", Some("/etc/passwd"), None)
            .is_err());
        assert!(mgr
            .open_in_external_app_at(&repo_str, "cursor", Some("foo\0bar"), None)
            .is_err());
        assert!(mgr
            .capture_file_unified_diff(&repo_str, "main", ".GIT/HEAD", 4096)
            .is_err());
        assert!(mgr
            .stage_worktree_files(&repo_str, &[".\\.git".to_string()], true)
            .is_err());

        let _ = fs::remove_dir_all(&tmp_base);
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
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
        git_ok(dir, &["add", "."]);
        git_ok(dir, &["commit", "-m", &format!("add {name}")]);
    }

    /// Temp repo on `main` wired to a local bare `origin`; returns (base, repo, origin).
    fn repo_with_bare_origin(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("agent-kanban-push-{tag}-{nanos}"));
        let repo = base.join("repo");
        let origin = base.join("origin.git");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&origin).unwrap();
        git_ok(&origin, &["init", "--bare", "-b", "main"]);
        git_ok(&repo, &["init", "-b", "main"]);
        git_ok(&repo, &["config", "user.email", "test@agentkanban.dev"]);
        git_ok(&repo, &["config", "user.name", "AgentKanban Test"]);
        git_ok(&repo, &["config", "commit.gpgsign", "false"]);
        git_ok(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        commit_file(&repo, "a.txt", "a\n");
        (base, repo, origin)
    }

    #[test]
    fn test_push_branch_pushes_new_commit_then_reports_up_to_date() {
        let (base, repo, origin) = repo_with_bare_origin("ok");

        assert_eq!(
            WorktreeManager::push_branch(&repo, "main", false),
            Ok(PushOutcome::Pushed)
        );
        assert_eq!(
            git_ok(&origin, &["rev-parse", "main"]),
            git_ok(&repo, &["rev-parse", "main"])
        );

        assert_eq!(
            WorktreeManager::push_branch(&repo, "main", false),
            Ok(PushOutcome::UpToDate)
        );

        commit_file(&repo, "b.txt", "b\n");
        assert_eq!(
            WorktreeManager::push_branch(&repo, "main", false),
            Ok(PushOutcome::Pushed)
        );
        assert_eq!(
            git_ok(&origin, &["rev-parse", "main"]),
            git_ok(&repo, &["rev-parse", "main"])
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_push_branch_never_forces_when_origin_has_unseen_commits() {
        let (base, repo, origin) = repo_with_bare_origin("nff");
        WorktreeManager::push_branch(&repo, "main", false).unwrap();

        // Another clone advances origin so our local main is behind and diverges.
        let other = base.join("other");
        git_ok(
            &base,
            &["clone", origin.to_str().unwrap(), other.to_str().unwrap()],
        );
        git_ok(&other, &["config", "user.email", "other@agentkanban.dev"]);
        git_ok(&other, &["config", "user.name", "Other"]);
        git_ok(&other, &["config", "commit.gpgsign", "false"]);
        commit_file(&other, "remote.txt", "remote\n");
        git_ok(&other, &["push", "origin", "main"]);
        let origin_head = git_ok(&origin, &["rev-parse", "main"]);

        commit_file(&repo, "local.txt", "local\n");
        let result = WorktreeManager::push_branch(&repo, "main", false);
        assert!(
            matches!(result, Err(PushError::NonFastForward(_))),
            "expected NonFastForward, got {result:?}"
        );
        assert_eq!(git_ok(&origin, &["rev-parse", "main"]), origin_head);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_push_branch_set_upstream_records_tracking_config() {
        let (base, repo, _origin) = repo_with_bare_origin("upstream");
        git_ok(&repo, &["checkout", "-b", "feat/track"]);
        commit_file(&repo, "t.txt", "t\n");

        assert_eq!(
            WorktreeManager::push_branch(&repo, "feat/track", true),
            Ok(PushOutcome::Pushed)
        );
        assert_eq!(
            git_ok(&repo, &["config", "branch.feat/track.remote"]),
            "origin"
        );
        assert_eq!(
            git_ok(&repo, &["config", "branch.feat/track.merge"]),
            "refs/heads/feat/track"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_push_branch_rejects_invalid_branch_names() {
        let (base, repo, _origin) = repo_with_bare_origin("invalid");
        assert!(matches!(
            WorktreeManager::push_branch(&repo, "--force", false),
            Err(PushError::Failed(_))
        ));
        assert!(matches!(
            WorktreeManager::push_branch(&repo, "  ", false),
            Err(PushError::Failed(_))
        ));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_compute_worktree_spec_with_issue() {
        let mgr = WorktreeManager::new("/tmp/repo", "/tmp/repo/.worktrees");
        let explicit = mgr.compute_worktree_spec_with_issue("sess-123456", "Fix login", "main", Some(12));
        assert_eq!(explicit.branch, "feat/issue-12");
        assert!(explicit.path.contains("sess-123456"));

        let from_id = mgr.compute_worktree_spec_with_issue("gh-issue-42", "Add picker", "main", None);
        assert_eq!(from_id.branch, "feat/issue-42");
        assert!(from_id.path.contains("gh-issue-42"));

        let plain = mgr.compute_worktree_spec_with_issue("sess-999", "Regular task", "main", None);
        assert!(plain.branch.starts_with("feat/sess-999"));
    }

    #[test]
    fn test_isolated_cargo_target_dir_for_worktree_and_subdirs() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("chiasma-iso-target-{nanos}"));
        let repo = root.join("rust-repo");
        let wt = repo.join(".worktrees/wt-a");
        let sub = wt.join("crates/member");
        let js_wt = root.join("js-repo/.worktrees/wt-b");
        assert!(fs::create_dir_all(&sub).is_ok());
        assert!(fs::create_dir_all(&js_wt).is_ok());
        assert!(fs::write(repo.join("Cargo.toml"), "[workspace]\n").is_ok());
        assert!(fs::write(wt.join("Cargo.toml"), "[workspace]\n").is_ok());
        assert!(fs::write(wt.join(".git"), "gitdir: ../../.git/worktrees/wt-a\n").is_ok());
        assert!(fs::write(sub.join("Cargo.toml"), "[package]\nname = \"member\"\n").is_ok());
        assert!(fs::write(js_wt.join(".git"), "gitdir: ../../.git/worktrees/wt-b\n").is_ok());

        assert_eq!(
            WorktreeManager::isolated_cargo_target_dir_for(&wt),
            Some(wt.join("target"))
        );
        assert_eq!(
            WorktreeManager::isolated_cargo_target_dir_for(&sub),
            Some(wt.join("target"))
        );
        assert_eq!(
            WorktreeManager::isolated_cargo_target_dir_for(&js_wt),
            None
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_apply_isolated_cargo_target_dir_if_unset_prevents_cross_checkout_cargo_test() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("chiasma-agent-iso-repro-{nanos}"));
        let repo = root.join("repo");
        let wt_old = repo.join(".worktrees/wt-old");
        fs::create_dir_all(repo.join("src")).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .current_dir(dir)
                .args(args)
                .output()
                .expect("git should start");
            assert!(out.status.success(), "git {args:?} failed");
        };
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@chiasma.dev"]);
        git(&repo, &["config", "user.name", "Chiasma Test"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"agent-iso-repro\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/lib.rs"),
            "#[cfg(test)] mod tests { #[test] fn test_only_in_wt_old() { assert_eq!(1 + 1, 2); } }\n",
        )
        .unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "old commit"]);
        fs::create_dir_all(repo.join(".worktrees")).unwrap();
        git(&repo, &["worktree", "add", "-b", "feat/old", &wt_old.to_string_lossy(), "HEAD"]);

        std::thread::sleep(std::time::Duration::from_secs(1));
        fs::write(
            repo.join("src/lib.rs"),
            "#[cfg(test)] mod tests { #[test] fn test_only_in_newer_main() { assert_eq!(2 + 2, 4); } }\n",
        )
        .unwrap();
        git(&repo, &["add", "src/lib.rs"]);
        git(&repo, &["commit", "-m", "newer main"]);
        let build_main = Command::new("cargo")
            .current_dir(&repo)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .args(["test", "--no-run"])
            .status()
            .expect("cargo build on main should start");
        assert!(build_main.success());

        let mut agent_cmd = Command::new("cargo");
        agent_cmd
            .current_dir(&wt_old)
            .env_remove("CARGO_TARGET_DIR")
            .arg("test");
        WorktreeManager::apply_isolated_cargo_target_dir_with_override(&mut agent_cmd, &wt_old, false);
        let out = agent_cmd.output().expect("agent cargo test should run");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "cargo test failed: {stdout}");
        assert!(stdout.contains("test_only_in_wt_old"), "missing wt-old test: {stdout}");
        assert!(
            !stdout.contains("test_only_in_newer_main"),
            "ran test binary from main instead of wt-old: {stdout}"
        );
        assert!(wt_old.join("target").is_dir());

        let _ = fs::remove_dir_all(&root);
    }
}
