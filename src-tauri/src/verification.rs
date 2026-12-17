use agent_kanban_core::harness2::{
    HarnessComponentKind, HarnessProfile, HarnessWorktreeVerificationResult,
};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};

const MAX_CONCURRENT_VERIFICATIONS: usize = 2;
const MAX_CACHED_RESULTS: usize = 32;
const MAX_UNTRACKED_HASH_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct VerificationInputKey {
    pub repo_root: String,
    pub worktree_path: String,
    pub head_oid: String,
    pub working_tree_hash: u64,
    pub scripts_hash: u64,
    pub scope: String,
}

#[derive(Clone)]
enum GateJobState {
    Running {
        generation: u64,
    },
    Finished {
        generation: u64,
        key: Option<VerificationInputKey>,
        result: Box<HarnessWorktreeVerificationResult>,
    },
}

type InFlightSlot = Arc<(Mutex<Option<HarnessWorktreeVerificationResult>>, Condvar)>;

pub(crate) struct VerificationCoordinator {
    concurrency: Arc<(Mutex<usize>, Condvar)>,
    in_flight: Arc<Mutex<HashMap<VerificationInputKey, InFlightSlot>>>,
    cache: Arc<Mutex<VecDeque<(VerificationInputKey, HarnessWorktreeVerificationResult)>>>,
    gate_jobs: Arc<Mutex<HashMap<(String, String), GateJobState>>>,
    gate_generations: Arc<Mutex<HashMap<(String, String), u64>>>,
}

impl Default for VerificationCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

struct PermitGuard {
    concurrency: Arc<(Mutex<usize>, Condvar)>,
}

impl Drop for PermitGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.concurrency;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        cvar.notify_one();
    }
}

struct InFlightCleanup<'a> {
    map: &'a Mutex<HashMap<VerificationInputKey, InFlightSlot>>,
    key: &'a VerificationInputKey,
    slot: &'a InFlightSlot,
    completed: bool,
}

impl Drop for InFlightCleanup<'_> {
    fn drop(&mut self) {
        let mut guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(self.key);
        if !self.completed {
            self.slot.1.notify_all();
        }
    }
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn canonical_or_raw(path: &str) -> String {
    fs::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

fn normalize_scope(scope: &str) -> String {
    if scope.trim().eq_ignore_ascii_case("fast") {
        "fast".to_string()
    } else {
        "full".to_string()
    }
}

fn hash_scripts(profile: &HarnessProfile, scope: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    hash = fnv1a_update(hash, scope.as_bytes());
    hash = fnv1a_update(hash, b"\0");
    if let Some(scripts) = profile.get_component(&HarnessComponentKind::Scripts) {
        hash = fnv1a_update(hash, scripts.content.as_bytes());
    }
    hash = fnv1a_update(hash, b"\0");
    if scope == "full" {
        if let Some(guardrails) = profile.get_component(&HarnessComponentKind::Guardrails) {
            hash = fnv1a_update(hash, guardrails.content.as_bytes());
        }
    }
    hash
}

fn hash_working_tree(wt: &Path) -> Option<(String, u64)> {
    let head_out = Command::new("git")
        .args(["-C", &wt.to_string_lossy(), "rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !head_out.status.success() {
        return None;
    }
    let head_oid = String::from_utf8_lossy(&head_out.stdout).trim().to_string();
    if head_oid.is_empty() {
        return None;
    }

    let status_out = Command::new("git")
        .args([
            "-C",
            &wt.to_string_lossy(),
            "status",
            "--porcelain=v1",
            "-z",
            "-uall",
        ])
        .output()
        .ok()?;
    if !status_out.status.success() {
        return None;
    }

    let diff_out = Command::new("git")
        .args(["-C", &wt.to_string_lossy(), "diff", "HEAD"])
        .output()
        .ok()?;
    if !diff_out.status.success() {
        return None;
    }

    let mut hash = 0xcbf29ce484222325_u64;
    hash = fnv1a_update(hash, &status_out.stdout);
    hash = fnv1a_update(hash, b"\0DIFF\0");
    hash = fnv1a_update(hash, &diff_out.stdout);

    for entry in status_out.stdout.split(|&b| b == 0) {
        if entry.len() < 4 || !entry.starts_with(b"?? ") {
            continue;
        }
        let rel = std::str::from_utf8(&entry[3..]).ok()?;
        let full = wt.join(rel);
        let meta = fs::symlink_metadata(&full).ok()?;
        if !meta.is_file() || meta.len() > MAX_UNTRACKED_HASH_BYTES {
            return None;
        }
        let bytes = fs::read(&full).ok()?;
        hash = fnv1a_update(hash, b"\0UNTRACKED\0");
        hash = fnv1a_update(hash, rel.as_bytes());
        hash = fnv1a_update(hash, b"\0");
        hash = fnv1a_update(hash, &bytes);
    }

    Some((head_oid, hash))
}

pub(crate) fn compute_input_key(
    repo_root: &str,
    worktree_path: &str,
    profile: &HarnessProfile,
    scope: &str,
) -> Option<VerificationInputKey> {
    let wt = Path::new(worktree_path);
    if worktree_path.is_empty() || !wt.exists() {
        return None;
    }
    let normalized_scope = normalize_scope(scope);
    let (head_oid, working_tree_hash) = hash_working_tree(wt)?;
    Some(VerificationInputKey {
        repo_root: canonical_or_raw(repo_root),
        worktree_path: canonical_or_raw(worktree_path),
        head_oid,
        working_tree_hash,
        scripts_hash: hash_scripts(profile, &normalized_scope),
        scope: normalized_scope,
    })
}

impl VerificationCoordinator {
    pub(crate) fn new() -> Self {
        Self {
            concurrency: Arc::new((Mutex::new(0), Condvar::new())),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            cache: Arc::new(Mutex::new(VecDeque::new())),
            gate_jobs: Arc::new(Mutex::new(HashMap::new())),
            gate_generations: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn acquire_permit(&self) -> PermitGuard {
        let (lock, cvar) = &*self.concurrency;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= MAX_CONCURRENT_VERIFICATIONS {
            active = cvar.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        *active += 1;
        PermitGuard {
            concurrency: Arc::clone(&self.concurrency),
        }
    }

    pub(crate) fn cached_result(
        &self,
        key: &VerificationInputKey,
    ) -> Option<HarnessWorktreeVerificationResult> {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }

    fn insert_cache(&self, key: VerificationInputKey, result: HarnessWorktreeVerificationResult) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|(k, _)| k != &key);
        if cache.len() >= MAX_CACHED_RESULTS {
            cache.pop_front();
        }
        cache.push_back((key, result));
    }

    pub(crate) fn run_deduped(
        &self,
        repo_root: &str,
        worktree_path: &str,
        scope: &str,
        profile: &HarnessProfile,
        exec: impl FnOnce() -> HarnessWorktreeVerificationResult,
    ) -> HarnessWorktreeVerificationResult {
        let Some(key) = compute_input_key(repo_root, worktree_path, profile, scope) else {
            let _permit = self.acquire_permit();
            return exec();
        };

        if let Some(cached) = self.cached_result(&key) {
            return cached;
        }

        let existing_slot = {
            let mut in_flight = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = in_flight.get(&key) {
                Ok(Arc::clone(slot))
            } else {
                let slot = Arc::new((Mutex::new(None), Condvar::new()));
                in_flight.insert(key.clone(), Arc::clone(&slot));
                Err(slot)
            }
        };

        match existing_slot {
            Ok(slot) => {
                let (lock, cvar) = &*slot;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                while guard.is_none() {
                    let still_listed = self
                        .in_flight
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains_key(&key);
                    if !still_listed {
                        break;
                    }
                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                if let Some(res) = guard.clone() {
                    return res;
                }
                drop(guard);
                let _permit = self.acquire_permit();
                exec()
            }
            Err(slot) => {
                let mut cleanup = InFlightCleanup {
                    map: &self.in_flight,
                    key: &key,
                    slot: &slot,
                    completed: false,
                };
                let result = {
                    let _permit = self.acquire_permit();
                    exec()
                };
                self.insert_cache(key.clone(), result.clone());
                {
                    let mut guard = slot.0.lock().unwrap_or_else(|e| e.into_inner());
                    *guard = Some(result.clone());
                    slot.1.notify_all();
                }
                cleanup.completed = true;
                result
            }
        }
    }

    pub(crate) fn gate_generation(&self, repo_root: &str, run_id: &str) -> u64 {
        let gens = self
            .gate_generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        gens.get(&(repo_root.to_string(), run_id.to_string()))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn invalidate_gate(&self, repo_root: &str, run_id: &str) {
        let k = (repo_root.to_string(), run_id.to_string());
        {
            let mut gens = self
                .gate_generations
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let next = gens.get(&k).copied().unwrap_or(0).saturating_add(1);
            gens.insert(k.clone(), next);
        }
        let mut jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.remove(&k);
    }

    pub(crate) fn has_running_gate(&self, repo_root: &str, run_id: &str, expected_gen: u64) -> bool {
        let k = (repo_root.to_string(), run_id.to_string());
        let jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
        matches!(
            jobs.get(&k),
            Some(GateJobState::Running { generation }) if *generation == expected_gen
        )
    }

    pub(crate) fn take_finished_gate(
        &self,
        repo_root: &str,
        run_id: &str,
        expected_gen: u64,
        profile: &HarnessProfile,
        worktree_path: &str,
    ) -> Option<HarnessWorktreeVerificationResult> {
        let k = (repo_root.to_string(), run_id.to_string());
        let finished = {
            let mut jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
            match jobs.get(&k) {
                Some(GateJobState::Finished { generation, .. }) if *generation == expected_gen => {
                    jobs.remove(&k)
                }
                _ => None,
            }
        }?;
        let GateJobState::Finished { key, result, .. } = finished else {
            return None;
        };
        if let Some(gate_key) = key {
            let current_key = compute_input_key(repo_root, worktree_path, profile, "full");
            if current_key.as_ref() != Some(&gate_key) {
                return None;
            }
        }
        Some(*result)
    }

    #[expect(clippy::too_many_arguments, reason = "バックグラウンド検証のコンテキスト引き渡し")]
    pub(crate) fn try_schedule_gate(
        self: &Arc<Self>,
        repo_root: &str,
        run_id: &str,
        expected_gen: u64,
        profile: &HarnessProfile,
        worktree_path: &str,
        wakeup: Arc<(Mutex<bool>, Condvar)>,
        runner: impl FnOnce() -> HarnessWorktreeVerificationResult + Send + 'static,
    ) -> Option<HarnessWorktreeVerificationResult> {
        let key = compute_input_key(repo_root, worktree_path, profile, "full");
        if let Some(ref k) = key {
            if let Some(cached) = self.cached_result(k) {
                return Some(cached);
            }
        }
        let job_key = (repo_root.to_string(), run_id.to_string());
        {
            let mut jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = jobs.get(&job_key) {
                match existing {
                    GateJobState::Running { generation } if *generation == expected_gen => {
                        return None;
                    }
                    GateJobState::Finished { generation, .. } if *generation == expected_gen => {
                        return None;
                    }
                    _ => {}
                }
            }
            jobs.insert(
                job_key.clone(),
                GateJobState::Running {
                    generation: expected_gen,
                },
            );
        }

        let coord = Arc::clone(self);
        let repo_owned = repo_root.to_string();
        let wt_owned = worktree_path.to_string();
        let profile_owned = profile.clone();
        std::thread::spawn(move || {
            let result = coord.run_deduped(&repo_owned, &wt_owned, "full", &profile_owned, runner);
            {
                let current_gen = coord.gate_generation(&repo_owned, &job_key.1);
                if current_gen == expected_gen {
                    let mut jobs = coord.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
                    if matches!(
                        jobs.get(&job_key),
                        Some(GateJobState::Running { generation }) if *generation == expected_gen
                    ) {
                        jobs.insert(
                            job_key,
                            GateJobState::Finished {
                                generation: expected_gen,
                                key,
                                result: Box::new(result),
                            },
                        );
                    }
                }
            }
            let (lock, cvar) = &*wakeup;
            let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
            *pending = true;
            cvar.notify_one();
        });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn temp_git_repo(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("chiasma-verif-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "--allow-empty", "-m", "init",
            ],
        ] {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        dir
    }

    fn dummy_result(passed: bool, checked: &str) -> HarnessWorktreeVerificationResult {
        HarnessWorktreeVerificationResult {
            session_id: "s1".into(),
            branch: "main".into(),
            worktree_path: ".".into(),
            scope: "full".into(),
            script_checked: checked.into(),
            passed,
            additions: 0,
            deletions: 0,
            has_conflicts: false,
            modified_files: Vec::new(),
            findings: Vec::new(),
            output_tail: if passed { "ok".into() } else { "fail".into() },
            diagnostics: Vec::new(),
            lesson_recorded: agent_kanban_core::harness2::HarnessLesson {
                id: "l1".into(),
                target_component: HarnessComponentKind::Scripts,
                trigger_source: "test".into(),
                summary: "test".into(),
                applied_patch: String::new(),
                created_at: "2026-01-01T00:00:00Z".into(),
            },
        }
    }

    #[test]
    fn dedupes_inflight_and_cached_verifications_and_invalidates_on_untracked_staged_or_scope_change() {
        let repo = temp_git_repo("dedup");
        let repo_str = repo.to_string_lossy().into_owned();
        let profile = HarnessProfile::auto_profile_repo(&repo, "dedup");
        let coord = Arc::new(VerificationCoordinator::new());
        let exec_count = Arc::new(AtomicUsize::new(0));

        // 1. Two concurrent callers for the same full input execute only once (in-flight sharing).
        let c1 = Arc::clone(&coord);
        let c2 = Arc::clone(&coord);
        let e1 = Arc::clone(&exec_count);
        let e2 = Arc::clone(&exec_count);
        let r1 = repo_str.clone();
        let r2 = repo_str.clone();
        let p1 = profile.clone();
        let p2 = profile.clone();
        let h1 = std::thread::spawn(move || {
            c1.run_deduped(&r1, &r1, "full", &p1, || {
                e1.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(60));
                dummy_result(true, "cargo test")
            })
        });
        let h2 = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            c2.run_deduped(&r2, &r2, "full", &p2, || {
                e2.fetch_add(1, Ordering::SeqCst);
                dummy_result(true, "cargo test")
            })
        });
        assert!(h1.join().unwrap().passed);
        assert!(h2.join().unwrap().passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 1);

        // 2. Subsequent identical call hits cache.
        let cached = coord.run_deduped(&repo_str, &repo_str, "full", &profile, || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(cached.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 1);

        // 3. Different scope ("fast" vs "full") does NOT share results.
        let fast = coord.run_deduped(&repo_str, &repo_str, "fast", &profile, || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo check")
        });
        assert_eq!(fast.script_checked, "cargo check");
        assert_eq!(exec_count.load(Ordering::SeqCst), 2);

        // 4. Untracked file invalidates fingerprint and triggers re-verification.
        fs::write(repo.join("untracked.txt"), "v1").unwrap();
        let after_untracked = coord.run_deduped(&repo_str, &repo_str, "full", &profile, || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(false, "cargo test")
        });
        assert!(!after_untracked.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 3);

        // 5. Staging the file changes git status/diff representation and triggers re-verification.
        let add_out = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["add", "untracked.txt"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(add_out.status.success());
        let after_stage = coord.run_deduped(&repo_str, &repo_str, "full", &profile, || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(after_stage.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 4);

        let _ = fs::remove_dir_all(repo);
    }
}
