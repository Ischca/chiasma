//! Foundation for opt-in anonymous telemetry. **Nothing is sent**: [`send`] is a disabled stub until
//! the destination and the consent wording are decided.
//!
//! Flow: local JSONL → [`super::report::Summary`] → [`build_export`] (allow-listed fields only,
//! hashed values and small groups removed) → [`preview`] for the user → [`send`] (stub).

use super::report::{Dist, Summary};
use crate::json::{JsonObjectBuilder, JsonValue};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub const EXPORT_SCHEMA_VERSION: u64 = 1;

/// Groups with fewer samples than this are left out so rare combinations cannot single out a user.
pub const MIN_GROUP_SIZE: u64 = 3;

/// The complete list of what an export may contain: span names and the dimensions kept for each.
/// Measures are always `count`, `p50_ms`, `p90_ms`. Session / run ids, pids, routes with ids,
/// timestamps finer than a day, paths and any text never appear.
pub const EXPORT_SCHEMA: &[(&str, &[&str])] = &[
    ("llm.turn", &["origin", "agent", "model", "effort"]),
    ("orchestrator.phase", &["phase", "agent", "effort"]),
    ("orchestrator.status", &["status"]),
    ("goal.status", &["status"]),
    ("verification.run", &["cache"]),
    ("goal.check_commands", &[]),
    ("direct.launch", &[]),
];

const CONSENT_FILE: &str = "telemetry.json";

/// Opt-in state. Disabled unless the user turns it on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Consent {
    pub enabled: bool,
    /// Random per-install id (not derived from user, host or paths), for de-duplicating uploads.
    pub install_id: String,
    pub updated_ms: u64,
}

fn consent_path(dir: &Path) -> PathBuf {
    dir.join(CONSENT_FILE)
}

fn random_install_id() -> String {
    let mut bytes = [0u8; 16];
    let from_os = fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes))
        .is_ok();
    if !from_os {
        let seed = format!("{}-{}-{:?}", super::unix_ms(), std::process::id(), std::thread::current().id());
        let h = super::record::fnv1a64(seed.as_bytes());
        bytes[..8].copy_from_slice(&h.to_le_bytes());
        bytes[8..].copy_from_slice(&h.rotate_left(29).to_le_bytes());
    }
    bytes.iter().fold(String::with_capacity(32), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Reads the consent file; a missing or unreadable file means "disabled" (the default).
#[must_use]
pub fn load_consent(dir: &Path) -> Consent {
    let parsed = fs::read_to_string(consent_path(dir))
        .ok()
        .and_then(|text| JsonValue::parse(&text).ok());
    let field = |key: &str| parsed.as_ref().and_then(|v| v.get(key).cloned());
    Consent {
        enabled: field("enabled").and_then(|v| v.as_bool()) == Some(true),
        install_id: field("install_id")
            .and_then(|v| v.as_str().map(str::to_owned))
            .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or_default(),
        updated_ms: field("updated_ms").and_then(|v| v.as_u64()).unwrap_or(0),
    }
}

/// Turns telemetry on or off. Turning it off also forgets the install id.
///
/// # Errors
/// Returns an error when the consent file cannot be written.
pub fn set_consent(dir: &Path, enabled: bool) -> Result<Consent, String> {
    let previous = load_consent(dir);
    let install_id = match (enabled, previous.install_id.is_empty()) {
        (false, _) => String::new(),
        (true, true) => random_install_id(),
        (true, false) => previous.install_id,
    };
    let consent = Consent {
        enabled,
        install_id,
        updated_ms: super::unix_ms(),
    };
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let body = JsonObjectBuilder::new()
        .bool_val("enabled", consent.enabled)
        .str("install_id", &consent.install_id)
        .num_u64("updated_ms", consent.updated_ms)
        .build_string();
    crate::atomic_write_string(&consent_path(dir), &body).map_err(|e| e.to_string())?;
    Ok(consent)
}

fn allowed_dims(name: &str) -> Option<&'static [&'static str]> {
    EXPORT_SCHEMA
        .iter()
        .find(|(schema_name, _)| *schema_name == name)
        .map(|(_, dims)| *dims)
}

/// Rebuilds a `dim=value dim=value` group key keeping only allowed dims; hashed values become `other`.
fn anonymize_group(group: &str, dims: &[&str]) -> JsonValue {
    let mut obj = std::collections::BTreeMap::new();
    for part in group.split(' ') {
        let Some((dim, value)) = part.split_once('=') else { continue };
        if !dims.contains(&dim) {
            continue;
        }
        let kept = if value.starts_with("h:") || value.is_empty() { "other" } else { value };
        obj.insert(dim.to_string(), JsonValue::Str(kept.to_string()));
    }
    JsonValue::Object(obj)
}

fn dist_fields(builder: JsonObjectBuilder, dist: &Dist) -> JsonObjectBuilder {
    builder
        .num_u64("count", dist.count())
        .num_u64("p50_ms", dist.percentile(50).unwrap_or(0))
        .num_u64("p90_ms", dist.percentile(90).unwrap_or(0))
}

fn export_spans(summary: &Summary) -> Vec<JsonValue> {
    summary
        .spans
        .iter()
        .filter(|(_, dist)| dist.count() >= MIN_GROUP_SIZE)
        .filter_map(|((name, group), dist)| {
            let dims = allowed_dims(name)?;
            let b = JsonObjectBuilder::new()
                .str("name", name)
                .val("dims", anonymize_group(group, dims));
            Some(dist_fields(b, dist).build())
        })
        .collect()
}

fn export_turn_tokens(summary: &Summary) -> Vec<JsonValue> {
    let dims = allowed_dims("llm.turn").unwrap_or(&[]);
    summary
        .turns
        .iter()
        .filter(|(_, turn)| turn.tokens.turns_with_usage >= MIN_GROUP_SIZE)
        .map(|(group, turn)| {
            let mut b = JsonObjectBuilder::new()
                .val("dims", anonymize_group(group, dims))
                .num_u64("turns_with_usage", turn.tokens.turns_with_usage)
                .num_u64("reused", turn.reused);
            if let Some(cache) = turn.tokens.cache_permille() {
                b = b.num_u64("cache_permille", cache);
            }
            b.build()
        })
        .collect()
}

/// Builds the payload that *would* be sent. Contains only [`EXPORT_SCHEMA`] fields, aggregated.
#[must_use]
pub fn build_export(summary: &Summary, consent: &Consent) -> JsonValue {
    let day = |ms: Option<u64>| ms.map_or(0, |t| t / 86_400_000);
    let mut b = JsonObjectBuilder::new()
        .num_u64("schema_version", EXPORT_SCHEMA_VERSION)
        .str("app_version", env!("CARGO_PKG_VERSION"))
        .str("install_id", &consent.install_id)
        .num_u64("period_start_day", day(summary.first_ts_ms))
        .num_u64("period_days", day(summary.last_ts_ms).saturating_sub(day(summary.first_ts_ms)) + 1)
        .val("spans", JsonValue::Array(export_spans(summary)))
        .val("turn_tokens", JsonValue::Array(export_turn_tokens(summary)));
    if summary.phases_per_run.count() >= MIN_GROUP_SIZE {
        b = b.val("phases_per_run", dist_fields(JsonObjectBuilder::new(), &summary.phases_per_run).build());
    }
    if let Some(reuse) = summary.verification_reuse_permille() {
        b = b.num_u64("verification_reuse_permille", reuse);
    }
    b.build()
}

/// What the user sees before anything could be sent: the consent state and the exact payload.
#[must_use]
pub fn preview(summary: &Summary, consent: &Consent) -> String {
    let state = if consent.enabled { "on" } else { "off (default)" };
    format!(
        "Telemetry consent: {state}\nSending: not implemented (nothing leaves this machine)\nPayload that would be sent:\n{}\n",
        build_export(summary, consent).to_json_string()
    )
}

/// Disabled stub. Kept so callers can be wired later without sending anything today.
///
/// # Errors
/// Always returns an error: without consent, or because no destination is configured yet.
pub fn send(_payload: &JsonValue, consent: &Consent) -> Result<(), String> {
    if !consent.enabled {
        return Err("telemetry consent is off".into());
    }
    Err("telemetry sending is not implemented: no destination is configured".into())
}
