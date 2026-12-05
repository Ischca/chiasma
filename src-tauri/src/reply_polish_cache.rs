//! Small disk cache for validated reply-polish results (`reply-polish-cache.json`).

use agent_kanban_core::{
    atomic_write_string,
    json::{escape_json_str, JsonValue},
    lock_or_recover,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

pub const CACHE_FILE_NAME: &str = "reply-polish-cache.json";
pub const MAX_ENTRIES: usize = 400;
pub const MAX_TEXT_BYTES: usize = 65_536;
const MAX_META_BYTES: usize = 64;

static CACHE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolishEntry {
    pub text: String,
    pub mode: String,
    pub lang: String,
    pub model_id: String,
    pub saved_at: u64,
}

pub type EntryMap = BTreeMap<String, PolishEntry>;

pub fn is_valid_key(key: &str) -> bool {
    (8..=96).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || matches!(b, b':' | b'_' | b'-'))
}

pub fn is_valid_entry(key: &str, e: &PolishEntry) -> bool {
    is_valid_key(key)
        && !e.text.is_empty()
        && e.text.len() <= MAX_TEXT_BYTES
        && e.mode.len() <= MAX_META_BYTES
        && e.lang.len() <= MAX_META_BYTES
        && e.model_id.len() <= MAX_META_BYTES
}

fn parse_entry(v: &JsonValue) -> Option<PolishEntry> {
    let field = |k: &str| v.get(k).and_then(JsonValue::as_str).map(str::to_string);
    Some(PolishEntry {
        text: field("text")?,
        mode: field("mode").unwrap_or_default(),
        lang: field("lang").unwrap_or_default(),
        model_id: field("model_id").unwrap_or_default(),
        saved_at: v.get("saved_at").and_then(JsonValue::as_u64).unwrap_or(0),
    })
}

/// Reads the cache; a missing or corrupt file yields an empty map.
fn load(path: &Path) -> EntryMap {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return EntryMap::new();
    };
    let Ok(root) = JsonValue::parse(&raw) else {
        return EntryMap::new();
    };
    root.get("entries")
        .and_then(JsonValue::as_object)
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| parse_entry(v).map(|e| (k.clone(), e)))
                .collect()
        })
        .unwrap_or_default()
}

pub fn entry_json(e: &PolishEntry) -> String {
    format!(
        r#"{{"text":"{}","mode":"{}","lang":"{}","model_id":"{}","saved_at":{}}}"#,
        escape_json_str(&e.text),
        escape_json_str(&e.mode),
        escape_json_str(&e.lang),
        escape_json_str(&e.model_id),
        e.saved_at
    )
}

fn save(path: &Path, entries: &EntryMap) -> std::io::Result<()> {
    let body: Vec<String> = entries
        .iter()
        .map(|(k, e)| format!(r#""{}":{}"#, escape_json_str(k), entry_json(e)))
        .collect();
    let json = format!(r#"{{"version":1,"entries":{{{}}}}}"#, body.join(","));
    atomic_write_string(path, &json)
}

fn evict_oldest(entries: &mut EntryMap) {
    while entries.len() > MAX_ENTRIES {
        let oldest = entries
            .iter()
            .min_by(|a, b| a.1.saved_at.cmp(&b.1.saved_at).then_with(|| a.0.cmp(b.0)))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => entries.remove(&k),
            None => break,
        };
    }
}

pub fn lookup(path: &Path, keys: &[String]) -> EntryMap {
    let _guard = lock_or_recover(&CACHE_LOCK);
    let all = load(path);
    keys.iter()
        .filter_map(|k| all.get(k).map(|e| (k.clone(), e.clone())))
        .collect()
}

/// Stores one entry. Returns false when the entry is invalid or the write fails.
pub fn store(path: &Path, key: &str, entry: PolishEntry) -> bool {
    if !is_valid_entry(key, &entry) {
        return false;
    }
    let _guard = lock_or_recover(&CACHE_LOCK);
    let mut all = load(path);
    all.insert(key.to_string(), entry);
    evict_oldest(&mut all);
    save(path, &all).is_ok()
}

/// Removes every entry and returns how many were removed.
pub fn clear(path: &Path) -> usize {
    let _guard = lock_or_recover(&CACHE_LOCK);
    let removed = load(path).len();
    let _ = std::fs::remove_file(path);
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_path(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "chiasma-reply-cache-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir.join(CACHE_FILE_NAME)
    }

    fn entry(text: &str, saved_at: u64) -> PolishEntry {
        PolishEntry {
            text: text.to_string(),
            mode: "translate".into(),
            lang: "ja".into(),
            model_id: "haiku".into(),
            saved_at,
        }
    }

    #[test]
    fn reply_cache_round_trip_and_unknown_keys() {
        let p = tmp_path("rt");
        assert!(store(&p, "abcdefgh:1", entry("こんにちは \"q\"\n", 5)));
        let got = lookup(&p, &["abcdefgh:1".into(), "missing-key-1".into()]);
        assert_eq!(got.len(), 1);
        assert_eq!(got["abcdefgh:1"].text, "こんにちは \"q\"\n");
        assert_eq!(got["abcdefgh:1"].saved_at, 5);
    }

    #[test]
    fn reply_cache_evicts_oldest() {
        let p = tmp_path("evict");
        for i in 0..(MAX_ENTRIES as u64 + 20) {
            assert!(store(&p, &format!("key-{i:06}"), entry("t", i + 1)));
        }
        let all = load(&p);
        assert_eq!(all.len(), MAX_ENTRIES);
        assert!(!all.contains_key("key-000000"));
        assert!(all.contains_key(&format!("key-{:06}", MAX_ENTRIES + 19)));
    }

    #[test]
    fn reply_cache_clear_and_corrupt() {
        let p = tmp_path("clear");
        assert!(store(&p, "key-aaaaaa", entry("a", 1)));
        assert!(store(&p, "key-bbbbbb", entry("b", 2)));
        assert_eq!(clear(&p), 2);
        assert_eq!(clear(&p), 0);
        std::fs::write(&p, "{not json").unwrap();
        assert!(lookup(&p, &["key-aaaaaa".into()]).is_empty());
        assert!(store(&p, "key-cccccc", entry("c", 3)));
        assert_eq!(load(&p).len(), 1);
    }

    #[test]
    fn reply_cache_rejects_invalid() {
        let p = tmp_path("inv");
        assert!(!store(&p, "short", entry("a", 1)));
        assert!(!store(&p, "UPPERCASE-key", entry("a", 1)));
        assert!(!store(&p, "key-aaaaaa", entry("", 1)));
        assert!(!store(&p, "key-aaaaaa", entry(&"x".repeat(MAX_TEXT_BYTES + 1), 1)));
        assert!(!is_valid_key(&"a".repeat(97)));
        assert!(!p.exists());
    }
}
