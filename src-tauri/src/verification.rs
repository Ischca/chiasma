use agent_kanban_core::harness2::{
    HarnessComponentKind, HarnessProfile, HarnessWorktreeVerificationResult,
};
use agent_kanban_core::metrics::{self, Key as MetricKey};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};

const MAX_CONCURRENT_VERIFICATIONS: usize = 2;
const MAX_CACHED_RESULTS: usize = 32;
const MAX_UNTRACKED_HASH_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct VerificationInputKey {
    pub repo_root: String,
    pub worktree_path: String,
    pub head_oid: String,
    pub working_tree_hash: u64,
    pub scripts_hash: u64,
    pub scope: String,
}

impl VerificationInputKey {
    pub(crate) fn fingerprint_string(&self) -> String {
        format!(
            "{}:{:016x}:{:016x}:{}",
            self.head_oid, self.working_tree_hash, self.scripts_hash, self.scope
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GateKeyOutcome {
    Verified(VerificationInputKey),
    ChangedDuringRun,
    FingerprintUnavailable,
}

#[derive(Clone)]
enum GateJobState {
    Running {
        generation: u64,
    },
    Finished {
        generation: u64,
        outcome: GateKeyOutcome,
        result: Box<HarnessWorktreeVerificationResult>,
    },
}

enum InFlightState {
    Pending,
    Ready(Box<HarnessWorktreeVerificationResult>),
    Aborted,
}

type InFlightSlot = Arc<(Mutex<InFlightState>, Condvar)>;

pub(crate) struct VerificationCoordinator {
    concurrency: Arc<(Mutex<usize>, Condvar)>,
    in_flight: Arc<Mutex<HashMap<VerificationInputKey, InFlightSlot>>>,
    cache: Arc<Mutex<VecDeque<(VerificationInputKey, HarnessWorktreeVerificationResult)>>>,
    gate_jobs: Arc<Mutex<HashMap<(String, String), GateJobState>>>,
    gate_generations: Arc<Mutex<HashMap<(String, String), u64>>>,
    unavailable_attempts: Arc<Mutex<HashMap<(String, String), u32>>>,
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
        {
            let mut guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
            if guard.get(self.key).is_some_and(|s| Arc::ptr_eq(s, self.slot)) {
                guard.remove(self.key);
            }
        }
        if !self.completed {
            let mut slot_guard = self.slot.0.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*slot_guard, InFlightState::Pending) {
                *slot_guard = InFlightState::Aborted;
            }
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

fn hash_metadata_fingerprint(mut hash: u64, rel: &str, kind_tag: &[u8], meta: &fs::Metadata) -> u64 {
    hash = fnv1a_update(hash, kind_tag);
    hash = fnv1a_update(hash, rel.as_bytes());
    hash = fnv1a_update(hash, b"\0");
    hash = fnv1a_update(hash, &meta.len().to_le_bytes());
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0_u128, |d| d.as_nanos());
    hash = fnv1a_update(hash, &mtime_nanos.to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash = fnv1a_update(hash, &meta.ino().to_le_bytes());
        hash = fnv1a_update(hash, &meta.mode().to_le_bytes());
    }
    hash
}

fn hash_nested_git_dir(mut hash: u64, dir: &Path, rel: &str, meta: &fs::Metadata, depth: u8) -> u64 {
    if depth >= 1 {
        return hash_metadata_fingerprint(hash, rel, b"\0DIR\0", meta);
    }
    let dir_str = dir.to_string_lossy();
    let run_git = |args: &[&str]| {
        Command::new("git")
            .args(["-C", &dir_str])
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
    };
    let (Some(h), Some(s), Some(d), Some(cd)) = (
        run_git(&["rev-parse", "HEAD"]),
        run_git(&["status", "--porcelain=v1", "-z", "-uall"]),
        run_git(&["diff", "--binary", "HEAD"]),
        run_git(&["diff", "--binary", "--cached", "HEAD"]),
    ) else {
        return hash_metadata_fingerprint(hash, rel, b"\0DIR\0", meta);
    };
    hash = fnv1a_update(hash, b"\0NESTED_GIT\0");
    hash = fnv1a_update(hash, rel.as_bytes());
    hash = fnv1a_update(hash, b"\0");
    hash = fnv1a_update(hash, &h.stdout);
    hash = fnv1a_update(hash, b"\0");
    hash = fnv1a_update(hash, &s.stdout);
    hash = fnv1a_update(hash, b"\0DIFF\0");
    hash = fnv1a_update(hash, &d.stdout);
    hash = fnv1a_update(hash, b"\0CACHED\0");
    hash = fnv1a_update(hash, &cd.stdout);
    for entry in s.stdout.split(|&b| b == 0) {
        if entry.len() >= 4 && entry.starts_with(b"?? ") {
            if let Ok(sub_rel) = std::str::from_utf8(&entry[3..]) {
                if let Some(next_hash) = hash_untracked_entry(hash, dir, sub_rel, depth + 1) {
                    hash = next_hash;
                }
            }
        }
    }
    hash
}

fn hash_untracked_entry(mut hash: u64, wt: &Path, rel: &str, depth: u8) -> Option<u64> {
    let full = wt.join(rel);
    let meta = fs::symlink_metadata(&full).ok()?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(&full).ok()?;
        hash = fnv1a_update(hash, b"\0SYMLINK\0");
        hash = fnv1a_update(hash, rel.as_bytes());
        hash = fnv1a_update(hash, b"\0");
        return Some(fnv1a_update(hash, target.to_string_lossy().as_bytes()));
    }
    if meta.is_dir() {
        return Some(hash_nested_git_dir(hash, &full, rel, &meta, depth));
    }
    if !meta.is_file() {
        return Some(hash_metadata_fingerprint(hash, rel, b"\0SPECIAL\0", &meta));
    }
    if meta.len() > MAX_UNTRACKED_HASH_BYTES {
        return Some(hash_metadata_fingerprint(hash, rel, b"\0LARGE\0", &meta));
    }
    let mut file = fs::File::open(&full).ok()?;
    hash = fnv1a_update(hash, b"\0UNTRACKED\0");
    hash = fnv1a_update(hash, rel.as_bytes());
    hash = fnv1a_update(hash, b"\0");
    let mut buf = [0_u8; 16 * 1024];
    loop {
        let read_n = file.read(&mut buf).ok()?;
        if read_n == 0 {
            break;
        }
        hash = fnv1a_update(hash, &buf[..read_n]);
    }
    Some(hash)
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
        .args(["-C", &wt.to_string_lossy(), "diff", "--binary", "HEAD"])
        .output()
        .ok()?;
    if !diff_out.status.success() {
        return None;
    }

    let cached_diff_out = Command::new("git")
        .args([
            "-C",
            &wt.to_string_lossy(),
            "diff",
            "--binary",
            "--cached",
            "HEAD",
        ])
        .output()
        .ok()?;
    if !cached_diff_out.status.success() {
        return None;
    }

    let mut hash = 0xcbf29ce484222325_u64;
    hash = fnv1a_update(hash, &status_out.stdout);
    hash = fnv1a_update(hash, b"\0DIFF\0");
    hash = fnv1a_update(hash, &diff_out.stdout);
    hash = fnv1a_update(hash, b"\0CACHED\0");
    hash = fnv1a_update(hash, &cached_diff_out.stdout);

    for entry in status_out.stdout.split(|&b| b == 0) {
        if entry.len() < 4 || !entry.starts_with(b"?? ") {
            continue;
        }
        let rel = std::str::from_utf8(&entry[3..]).ok()?;
        hash = hash_untracked_entry(hash, wt, rel, 0)?;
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
            unavailable_attempts: Arc::new(Mutex::new(HashMap::new())),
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

    fn adapt_shared_result(
        mut res: HarnessWorktreeVerificationResult,
        caller_session_id: &str,
        caller_branch: &str,
        caller_worktree_path: &str,
    ) -> HarnessWorktreeVerificationResult {
        if !caller_session_id.is_empty() && res.session_id != caller_session_id {
            res.session_id = caller_session_id.to_string();
            res.lesson_recorded.id = format!("shared-{}", caller_session_id);
        }
        if !caller_branch.is_empty() {
            res.branch = caller_branch.to_string();
        }
        if !caller_worktree_path.is_empty() {
            res.worktree_path = caller_worktree_path.to_string();
        }
        res
    }

    #[expect(clippy::too_many_arguments, reason = "呼び出し元セッション識別とキャッシュ共有のため")]
    pub(crate) fn run_deduped(
        &self,
        repo_root: &str,
        worktree_path: &str,
        scope: &str,
        profile: &HarnessProfile,
        caller_session_id: &str,
        caller_branch: &str,
        exec: impl FnOnce() -> HarnessWorktreeVerificationResult,
    ) -> HarnessWorktreeVerificationResult {
        self.run_deduped_with_key(
            repo_root,
            worktree_path,
            scope,
            profile,
            caller_session_id,
            caller_branch,
            exec,
        )
        .0
    }

    #[expect(clippy::too_many_arguments, reason = "呼び出し元セッション識別と検証キー返却のため")]
    pub(crate) fn run_deduped_with_key(
        &self,
        repo_root: &str,
        worktree_path: &str,
        scope: &str,
        profile: &HarnessProfile,
        caller_session_id: &str,
        caller_branch: &str,
        exec: impl FnOnce() -> HarnessWorktreeVerificationResult,
    ) -> (HarnessWorktreeVerificationResult, GateKeyOutcome) {
        let mut span = metrics::span("verification.run");
        let (result, outcome, cache) = self.run_deduped_inner(
            repo_root,
            worktree_path,
            scope,
            profile,
            caller_session_id,
            caller_branch,
            exec,
        );
        span.label(MetricKey::Scope, &normalize_scope(scope));
        span.label(MetricKey::Cache, cache);
        span.set(MetricKey::Passed, result.passed);
        span.label(
            MetricKey::Outcome,
            match outcome {
                GateKeyOutcome::Verified(_) => "verified",
                GateKeyOutcome::ChangedDuringRun => "changed_during_run",
                GateKeyOutcome::FingerprintUnavailable => "fingerprint_unavailable",
            },
        );
        (result, outcome)
    }

    /// `cache` is `hit` (reused a cached pass), `shared` (waited for an identical in-flight run),
    /// `miss` (ran the scripts) or `unkeyed` (no fingerprint, so caching was impossible).
    #[expect(clippy::too_many_arguments, reason = "run_deduped_with_key の引数をそのまま受け渡す内部関数")]
    fn run_deduped_inner(
        &self,
        repo_root: &str,
        worktree_path: &str,
        scope: &str,
        profile: &HarnessProfile,
        caller_session_id: &str,
        caller_branch: &str,
        exec: impl FnOnce() -> HarnessWorktreeVerificationResult,
    ) -> (HarnessWorktreeVerificationResult, GateKeyOutcome, &'static str) {
        let Some(key) = compute_input_key(repo_root, worktree_path, profile, scope) else {
            let _permit = self.acquire_permit();
            return (exec(), GateKeyOutcome::FingerprintUnavailable, "unkeyed");
        };

        if let Some(cached) = self.cached_result(&key) {
            return (
                Self::adapt_shared_result(
                    cached,
                    caller_session_id,
                    caller_branch,
                    worktree_path,
                ),
                GateKeyOutcome::Verified(key),
                "hit",
            );
        }

        let existing_slot = {
            let mut in_flight = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = in_flight.get(&key) {
                Ok(Arc::clone(slot))
            } else {
                let slot = Arc::new((Mutex::new(InFlightState::Pending), Condvar::new()));
                in_flight.insert(key.clone(), Arc::clone(&slot));
                Err(slot)
            }
        };

        match existing_slot {
            Ok(slot) => {
                let (lock, cvar) = &*slot;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                while matches!(*guard, InFlightState::Pending) {
                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                if let InFlightState::Ready(res) = &*guard {
                    return (
                        Self::adapt_shared_result(
                            (**res).clone(),
                            caller_session_id,
                            caller_branch,
                            worktree_path,
                        ),
                        GateKeyOutcome::Verified(key),
                        "shared",
                    );
                }
                drop(guard);
                let (result, outcome) =
                    self.exec_and_verify_key(repo_root, worktree_path, scope, profile, exec);
                (result, outcome, "miss")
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
                let outcome = match compute_input_key(repo_root, worktree_path, profile, scope) {
                    None => GateKeyOutcome::FingerprintUnavailable,
                    Some(after) if after != key => GateKeyOutcome::ChangedDuringRun,
                    Some(after) => {
                        if result.passed {
                            self.insert_cache(after.clone(), result.clone());
                        }
                        {
                            let mut in_flight =
                                self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
                            if in_flight.get(&key).is_some_and(|s| Arc::ptr_eq(s, &slot)) {
                                in_flight.remove(&key);
                            }
                        }
                        let mut guard = slot.0.lock().unwrap_or_else(|e| e.into_inner());
                        *guard = InFlightState::Ready(Box::new(result.clone()));
                        slot.1.notify_all();
                        cleanup.completed = true;
                        GateKeyOutcome::Verified(after)
                    }
                };
                (result, outcome, "miss")
            }
        }
    }

    fn exec_and_verify_key(
        &self,
        repo_root: &str,
        worktree_path: &str,
        scope: &str,
        profile: &HarnessProfile,
        exec: impl FnOnce() -> HarnessWorktreeVerificationResult,
    ) -> (HarnessWorktreeVerificationResult, GateKeyOutcome) {
        let Some(before_key) = compute_input_key(repo_root, worktree_path, profile, scope) else {
            let _permit = self.acquire_permit();
            return (exec(), GateKeyOutcome::FingerprintUnavailable);
        };
        let result = {
            let _permit = self.acquire_permit();
            exec()
        };
        let outcome = match compute_input_key(repo_root, worktree_path, profile, scope) {
            None => GateKeyOutcome::FingerprintUnavailable,
            Some(after) if after != before_key => GateKeyOutcome::ChangedDuringRun,
            Some(after) => {
                if result.passed {
                    self.insert_cache(after.clone(), result.clone());
                }
                GateKeyOutcome::Verified(after)
            }
        };
        (result, outcome)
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
        self.unavailable_attempts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&k);
        let mut jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.remove(&k);
    }

    pub(crate) fn record_unavailable_attempt(&self, repo_root: &str, run_id: &str) -> u32 {
        let k = (repo_root.to_string(), run_id.to_string());
        let mut map = self
            .unavailable_attempts
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let next = map.get(&k).copied().unwrap_or(0).saturating_add(1);
        map.insert(k, next);
        next
    }

    pub(crate) fn reset_unavailable_attempts(&self, repo_root: &str, run_id: &str) {
        let k = (repo_root.to_string(), run_id.to_string());
        self.unavailable_attempts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&k);
    }

    pub(crate) fn has_running_gate(&self, repo_root: &str, run_id: &str, expected_gen: u64) -> bool {
        let k = (repo_root.to_string(), run_id.to_string());
        let jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
        matches!(
            jobs.get(&k),
            Some(GateJobState::Running { generation }) if *generation == expected_gen
        )
    }

    pub(crate) fn peek_finished_gates(
        &self,
        repo_root: &str,
    ) -> Vec<(
        String,
        u64,
        GateKeyOutcome,
        HarnessWorktreeVerificationResult,
    )> {
        let jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.iter()
            .filter_map(|((r, run_id), state)| match state {
                GateJobState::Finished {
                    generation,
                    outcome,
                    result,
                } if r == repo_root => Some((
                    run_id.clone(),
                    *generation,
                    outcome.clone(),
                    (**result).clone(),
                )),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn consume_finished_gate(&self, repo_root: &str, run_id: &str, expected_gen: u64) {
        let k = (repo_root.to_string(), run_id.to_string());
        let mut jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(
            jobs.get(&k),
            Some(GateJobState::Finished { generation, .. }) if *generation == expected_gen
        ) {
            jobs.remove(&k);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "バックグラウンド検証のコンテキスト引き渡し")]
    pub(crate) fn schedule_gate_async(
        self: &Arc<Self>,
        repo_root: &str,
        run_id: &str,
        expected_gen: u64,
        profile: &HarnessProfile,
        worktree_path: &str,
        caller_session_id: &str,
        caller_branch: &str,
        wakeup: Arc<(Mutex<bool>, Condvar)>,
        runner: impl FnOnce() -> HarnessWorktreeVerificationResult + Send + 'static,
    ) {
        let job_key = (repo_root.to_string(), run_id.to_string());
        {
            let mut jobs = self.gate_jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = jobs.get(&job_key) {
                match existing {
                    GateJobState::Running { generation }
                    | GateJobState::Finished { generation, .. }
                        if *generation == expected_gen =>
                    {
                        return;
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
        let sid_owned = caller_session_id.to_string();
        let branch_owned = caller_branch.to_string();
        std::thread::spawn(move || {
            let (result, verified_key) = coord.run_deduped_with_key(
                &repo_owned,
                &wt_owned,
                "full",
                &profile_owned,
                &sid_owned,
                &branch_owned,
                runner,
            );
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
                                outcome: verified_key,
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
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let entered_h1 = Arc::clone(&entered);
        let h1 = std::thread::spawn(move || {
            c1.run_deduped(&r1, &r1, "full", &p1, "s1", "main", || {
                e1.fetch_add(1, Ordering::SeqCst);
                entered_h1.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(80));
                dummy_result(true, "cargo test")
            })
        });
        let h2 = std::thread::spawn(move || {
            while !entered.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
            c2.run_deduped(&r2, &r2, "full", &p2, "s2", "feat/x", || {
                e2.fetch_add(1, Ordering::SeqCst);
                dummy_result(true, "cargo test")
            })
        });
        let res1 = h1.join().unwrap();
        let res2 = h2.join().unwrap();
        assert!(res1.passed);
        assert!(res2.passed);
        assert_eq!(res2.session_id, "s2");
        assert_eq!(res2.branch, "feat/x");
        assert_eq!(res2.lesson_recorded.id, "shared-s2");
        assert_eq!(exec_count.load(Ordering::SeqCst), 1);

        // 2. Subsequent identical call hits cache and adapts caller session_id/branch/lesson.
        let cached = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s3", "feat/y", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(cached.passed);
        assert_eq!(cached.session_id, "s3");
        assert_eq!(cached.branch, "feat/y");
        assert_eq!(cached.lesson_recorded.id, "shared-s3");
        assert_eq!(exec_count.load(Ordering::SeqCst), 1);

        // 3. Different scope ("fast" vs "full") does NOT share results.
        let fast = coord.run_deduped(&repo_str, &repo_str, "fast", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo check")
        });
        assert_eq!(fast.script_checked, "cargo check");
        assert_eq!(exec_count.load(Ordering::SeqCst), 2);

        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn untracked_and_staged_changes_invalidate_verification_cache() {
        let repo = temp_git_repo("untracked-staged");
        let repo_str = repo.to_string_lossy().into_owned();
        let profile = HarnessProfile::auto_profile_repo(&repo, "untracked-staged");
        let coord = VerificationCoordinator::new();
        let exec_count = AtomicUsize::new(0);

        let initial = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(initial.passed);

        fs::write(repo.join("untracked.txt"), "v1").unwrap();
        let after_untracked = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(after_untracked.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 2);

        let add_out = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["add", "untracked.txt"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(add_out.status.success());
        let after_stage = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(after_stage.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 3);

        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn failed_verification_is_not_cached_and_retries() {
        let repo = temp_git_repo("fail-retry");
        let repo_str = repo.to_string_lossy().into_owned();
        let profile = HarnessProfile::auto_profile_repo(&repo, "fail-retry");
        let coord = VerificationCoordinator::new();
        let exec_count = AtomicUsize::new(0);

        let first = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(false, "cargo test")
        });
        assert!(!first.passed);
        let retry = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(false, "cargo test")
        });
        assert!(!retry.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 2);

        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn mid_execution_edit_and_binary_diff_prevent_stale_cache_reuse() {
        let repo = temp_git_repo("mid-edit");
        let repo_str = repo.to_string_lossy().into_owned();
        let bin_path = repo.join("data.bin");
        fs::write(&bin_path, [0_u8, 1, 2, 3]).unwrap();
        for args in [
            vec!["add", "data.bin"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "-m", "add binary",
            ],
        ] {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success());
        }

        let profile = HarnessProfile::auto_profile_repo(&repo, "mid-edit");
        let coord = Arc::new(VerificationCoordinator::new());
        let exec_count = Arc::new(AtomicUsize::new(0));

        // Modify file mid-execution so after_key != before_key; result must NOT be cached.
        let res = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            fs::write(&bin_path, [0_u8, 1, 2, 99]).unwrap();
            dummy_result(true, "cargo test")
        });
        assert!(res.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 1);

        // Next call for the new binary state must execute again (not hit stale cache).
        let res2 = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(res2.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 2);

        // Another binary byte change invalidates the cached result via `git diff --binary HEAD`.
        fs::write(&bin_path, [0_u8, 1, 2, 100]).unwrap();
        let res3 = coord.run_deduped(&repo_str, &repo_str, "full", &profile, "s1", "main", || {
            exec_count.fetch_add(1, Ordering::SeqCst);
            dummy_result(true, "cargo test")
        });
        assert!(res3.passed);
        assert_eq!(exec_count.load(Ordering::SeqCst), 3);

        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn staged_index_only_change_and_async_gate_mid_edit_invalidate_verification() {
        let repo = temp_git_repo("staged-idx");
        let repo_str = repo.to_string_lossy().into_owned();
        let tracked = repo.join("tracked.txt");
        fs::write(&tracked, "base\n").unwrap();
        for args in [
            vec!["add", "tracked.txt"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "-m", "add tracked",
            ],
        ] {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success());
        }

        // Stage "staged-v1", keep worktree "wt-final" -> MM state.
        fs::write(&tracked, "staged-v1\n").unwrap();
        assert!(Command::new("git").args(["add", "tracked.txt"]).current_dir(&repo).output().unwrap().status.success());
        fs::write(&tracked, "wt-final\n").unwrap();

        let profile = HarnessProfile::auto_profile_repo(&repo, "staged-idx");
        let k1 = compute_input_key(&repo_str, &repo_str, &profile, "full").unwrap();

        // Change ONLY staged index to "staged-v2", restore worktree to the exact same "wt-final".
        fs::write(&tracked, "staged-v2\n").unwrap();
        assert!(Command::new("git").args(["add", "tracked.txt"]).current_dir(&repo).output().unwrap().status.success());
        fs::write(&tracked, "wt-final\n").unwrap();

        let k2 = compute_input_key(&repo_str, &repo_str, &profile, "full").unwrap();
        assert_ne!(k1, k2, "staged-only index change must produce a distinct input key");

        // Async gate: modifying file mid-run and even reverting later must NOT attach a verified key to the stale result.
        let coord = Arc::new(VerificationCoordinator::new());
        let wakeup = Arc::new((Mutex::new(false), Condvar::new()));
        let tracked_clone = tracked.clone();
        coord.schedule_gate_async(&repo_str, "r1", 0, &profile, &repo_str, "s1", "main", Arc::clone(&wakeup), move || {
            fs::write(&tracked_clone, "mid-change\n").unwrap();
            dummy_result(true, "cargo test")
        });
        let (lock, cvar) = &*wakeup;
        let mut pending = lock.lock().unwrap();
        while !*pending {
            pending = cvar.wait(pending).unwrap();
        }
        let finished = coord.peek_finished_gates(&repo_str);
        assert_eq!(finished.len(), 1);
        assert_eq!(
            finished[0].2,
            GateKeyOutcome::ChangedDuringRun,
            "mid-edit async gate must report ChangedDuringRun"
        );

        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn symlink_large_file_hash_and_inflight_abort_wakes_all_waiters_without_hang() {
        let repo = temp_git_repo("symlink-wakeup");
        let repo_str = repo.to_string_lossy().into_owned();
        let tracked = repo.join("base.txt");
        fs::write(&tracked, "v1\n").unwrap();
        for args in [
            vec!["add", "base.txt"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "-m", "add base",
            ],
        ] {
            assert!(Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").args(&args).current_dir(&repo).output().unwrap().status.success());
        }

        // 1. >4 MiB untracked file (5 MiB) + symlink are safely hashed.
        let large = repo.join("large.bin");
        fs::write(&large, vec![7_u8; 5 * 1024 * 1024]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("base.txt", repo.join("link.txt")).unwrap();

        let profile = HarnessProfile::auto_profile_repo(&repo, "symlink-wakeup");
        let k1 = compute_input_key(&repo_str, &repo_str, &profile, "full").unwrap();
        #[cfg(unix)]
        {
            fs::remove_file(repo.join("link.txt")).unwrap();
            std::os::unix::fs::symlink("other.txt", repo.join("link.txt")).unwrap();
            let k2 = compute_input_key(&repo_str, &repo_str, &profile, "full").unwrap();
            assert_ne!(k1, k2, "symlink target change must change key");
        }

        // 2. Multiple waiters wake up cleanly if leader aborts due to mid-run edit, and re-verify new input.
        let coord = Arc::new(VerificationCoordinator::new());
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let exec_calls = Arc::new(AtomicUsize::new(0));
        let c1 = Arc::clone(&coord);
        let c2 = Arc::clone(&coord);
        let c3 = Arc::clone(&coord);
        let e1 = Arc::clone(&entered);
        let ec1 = Arc::clone(&exec_calls);
        let ec2 = Arc::clone(&exec_calls);
        let ec3 = Arc::clone(&exec_calls);
        let r1 = repo_str.clone();
        let r2 = repo_str.clone();
        let r3 = repo_str.clone();
        let p1 = profile.clone();
        let p2 = profile.clone();
        let p3 = profile.clone();
        let tracked_bg = tracked.clone();

        let h1 = std::thread::spawn(move || {
            c1.run_deduped_with_key(&r1, &r1, "full", &p1, "s1", "main", || {
                ec1.fetch_add(1, Ordering::SeqCst);
                e1.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(150));
                fs::write(&tracked_bg, "v2\n").unwrap();
                dummy_result(true, "cargo test")
            })
        });
        while !entered.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let h2 = std::thread::spawn(move || {
            c2.run_deduped_with_key(&r2, &r2, "full", &p2, "s2", "main", || {
                ec2.fetch_add(1, Ordering::SeqCst);
                dummy_result(true, "cargo test")
            })
        });
        let h3 = std::thread::spawn(move || {
            c3.run_deduped_with_key(&r3, &r3, "full", &p3, "s3", "main", || {
                ec3.fetch_add(1, Ordering::SeqCst);
                dummy_result(true, "cargo test")
            })
        });

        let (res1, out1) = h1.join().unwrap();
        let (res2, out2) = h2.join().unwrap();
        let (res3, out3) = h3.join().unwrap();
        assert!(res1.passed && res2.passed && res3.passed);
        assert_eq!(out1, GateKeyOutcome::ChangedDuringRun);
        assert!(matches!(out2, GateKeyOutcome::Verified(_)));
        assert!(matches!(out3, GateKeyOutcome::Verified(_)));
        assert!(exec_calls.load(Ordering::SeqCst) >= 2);

        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn nested_git_repo_and_65mib_sparse_file_produce_valid_and_sensitive_keys() {
        let repo = temp_git_repo("nested-large");
        let repo_str = repo.to_string_lossy().into_owned();

        // Create an untracked nested git repository.
        let nested = repo.join("nested");
        fs::create_dir_all(&nested).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "--allow-empty", "-m", "nested init",
            ],
        ] {
            assert!(Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").args(&args).current_dir(&nested).output().unwrap().status.success());
        }

        // Create an untracked 65 MiB sparse file (> MAX_UNTRACKED_HASH_BYTES).
        let huge_path = repo.join("huge.bin");
        let huge = fs::File::create(&huge_path).unwrap();
        huge.set_len(65 * 1024 * 1024).unwrap();
        drop(huge);

        let profile = HarnessProfile::auto_profile_repo(&repo, "nested-large");
        let k1 = compute_input_key(&repo_str, &repo_str, &profile, "full")
            .expect("nested git repo and 65 MiB file must still produce a key");

        // Changing a file inside the nested git repo changes the key.
        fs::write(nested.join("inner.txt"), "changed\n").unwrap();
        let k2 = compute_input_key(&repo_str, &repo_str, &profile, "full")
            .expect("key after nested edit");
        assert_ne!(k1, k2, "nested git repo change must invalidate key");

        // Changing the >64 MiB file's size changes the key.
        let huge_edit = fs::OpenOptions::new().write(true).open(&huge_path).unwrap();
        huge_edit.set_len(66 * 1024 * 1024).unwrap();
        drop(huge_edit);
        let k3 = compute_input_key(&repo_str, &repo_str, &profile, "full")
            .expect("key after large file resize");
        assert_ne!(k2, k3, "65 MiB -> 66 MiB resize must invalidate key");

        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn nested_git_repo_tracked_file_subsequent_edits_change_key() {
        let repo = temp_git_repo("nested-tracked");
        let repo_str = repo.to_string_lossy().into_owned();
        let nested = repo.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let nested_tracked = nested.join("tracked.txt");
        fs::write(&nested_tracked, "base\n").unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["add", "tracked.txt"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "-m", "init nested tracked",
            ],
        ] {
            assert!(Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").args(&args).current_dir(&nested).output().unwrap().status.success());
        }

        let profile = HarnessProfile::auto_profile_repo(&repo, "nested-tracked");

        // First modification of tracked file (status is ` M tracked.txt`).
        fs::write(&nested_tracked, "edit-1\n").unwrap();
        let k1 = compute_input_key(&repo_str, &repo_str, &profile, "full").unwrap();

        // Second modification of the same tracked file (status is still ` M tracked.txt`, only diff changes).
        fs::write(&nested_tracked, "edit-2\n").unwrap();
        let k2 = compute_input_key(&repo_str, &repo_str, &profile, "full").unwrap();
        assert_ne!(k1, k2, "subsequent edit to already-modified nested tracked file must change key");

        let _ = fs::remove_dir_all(repo);
    }
}
