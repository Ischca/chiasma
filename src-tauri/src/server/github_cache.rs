use agent_kanban_core::lock_or_recover;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_CACHE_ENTRIES: usize = 256;

pub(crate) const METADATA_TTL: Duration = Duration::from_secs(120);
pub(crate) const COUNTS_TTL: Duration = Duration::from_secs(45);
pub(crate) const LIST_TTL: Duration = Duration::from_secs(30);
pub(crate) const DETAIL_TTL: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct CacheEntry {
    repo_dir: String,
    value: String,
    expires_at: Instant,
}

#[derive(Clone)]
struct CountsEntry {
    counts: (u64, u64),
    expires_at: Instant,
}

#[derive(Default)]
struct GitHubCacheStore {
    entries: HashMap<String, CacheEntry>,
    counts: HashMap<String, CountsEntry>,
}

fn store() -> &'static Mutex<GitHubCacheStore> {
    static STORE: OnceLock<Mutex<GitHubCacheStore>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(GitHubCacheStore::default()))
}

fn evict_expired_or_oldest(map: &mut HashMap<String, CacheEntry>, now: Instant) {
    map.retain(|_, v| v.expires_at > now);
    if map.len() < MAX_CACHE_ENTRIES {
        return;
    }
    if let Some(oldest_key) = map
        .iter()
        .min_by_key(|(_, v)| v.expires_at)
        .map(|(k, _)| k.clone())
    {
        map.remove(&oldest_key);
    }
}

pub(crate) fn get_cached(key: &str) -> Option<String> {
    let now = Instant::now();
    let mut guard = lock_or_recover(store());
    if let Some(entry) = guard.entries.get(key) {
        if entry.expires_at > now {
            return Some(entry.value.clone());
        }
        guard.entries.remove(key);
    }
    None
}

pub(crate) fn put_cached(repo_dir: &str, key: String, value: String, ttl: Duration) {
    let now = Instant::now();
    let mut guard = lock_or_recover(store());
    evict_expired_or_oldest(&mut guard.entries, now);
    guard.entries.insert(
        key,
        CacheEntry {
            repo_dir: repo_dir.to_string(),
            value,
            expires_at: now + ttl,
        },
    );
}

pub(crate) fn get_cached_counts(repo_dir: &str) -> Option<(u64, u64)> {
    let now = Instant::now();
    let mut guard = lock_or_recover(store());
    if let Some(entry) = guard.counts.get(repo_dir) {
        if entry.expires_at > now {
            return Some(entry.counts);
        }
        guard.counts.remove(repo_dir);
    }
    None
}

pub(crate) fn put_cached_counts(repo_dir: &str, counts: (u64, u64)) {
    let now = Instant::now();
    let mut guard = lock_or_recover(store());
    guard.counts.retain(|_, v| v.expires_at > now);
    if guard.counts.len() >= MAX_CACHE_ENTRIES {
        if let Some(oldest_key) = guard
            .counts
            .iter()
            .min_by_key(|(_, v)| v.expires_at)
            .map(|(k, _)| k.clone())
        {
            guard.counts.remove(&oldest_key);
        }
    }
    guard.counts.insert(
        repo_dir.to_string(),
        CountsEntry {
            counts,
            expires_at: now + COUNTS_TTL,
        },
    );
}

pub(crate) fn invalidate_repo(repo_dir: &str) {
    let mut guard = lock_or_recover(store());
    guard.entries.retain(|_, v| v.repo_dir != repo_dir);
    guard.counts.remove(repo_dir);
}

#[cfg(test)]
pub(crate) fn get_cached_counts_expires_at_for_test(repo_dir: &str) -> Option<Instant> {
    let guard = lock_or_recover(store());
    guard.counts.get(repo_dir).map(|entry| entry.expires_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_stores_expires_and_invalidates_by_repo() {
        let repo_a = "/tmp/test-gh-cache-a";
        let repo_b = "/tmp/test-gh-cache-b";
        invalidate_repo(repo_a);
        invalidate_repo(repo_b);

        put_cached(
            repo_a,
            "test:a:1".to_string(),
            "{\"ok\":true}".to_string(),
            Duration::from_secs(30),
        );
        put_cached(
            repo_b,
            "test:b:1".to_string(),
            "{\"ok\":true}".to_string(),
            Duration::from_secs(30),
        );
        put_cached_counts(repo_a, (3, 7));

        assert_eq!(get_cached("test:a:1").as_deref(), Some("{\"ok\":true}"));
        assert_eq!(get_cached_counts(repo_a), Some((3, 7)));

        invalidate_repo(repo_a);
        assert_eq!(get_cached("test:a:1"), None);
        assert_eq!(get_cached_counts(repo_a), None);
        assert_eq!(get_cached("test:b:1").as_deref(), Some("{\"ok\":true}"));

        invalidate_repo(repo_b);
    }
}
