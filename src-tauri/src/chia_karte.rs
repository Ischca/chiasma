//! Chia-dedicated Karte (カルテ) store and continuous characteristic learning.
//!
//! Stores only allowlisted, abstracted work preferences, strengths, growth areas,
//! decision tendencies, and habits in `chiasma_home/chia-karte.json`.
//! Strictly rejects PII, secrets, raw conversations, and code bodies, and is
//! kept separate from Harness² and never sent in full to derived bots or external providers.

use crate::atomic_write_string;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use std::fs;
use std::path::{Path, PathBuf};

const CHIA_KARTE_FILE: &str = "chia-karte.json";
const MAX_KARTE_ENTRIES: usize = 64;
const MAX_TEXT_LEN: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KarteCategory {
    WorkPreference,
    Strength,
    GrowthArea,
    DecisionTendency,
    GoodHabit,
    ImprovableHabit,
}

impl KarteCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WorkPreference => "work_preference",
            Self::Strength => "strength",
            Self::GrowthArea => "growth_area",
            Self::DecisionTendency => "decision_tendency",
            Self::GoodHabit => "good_habit",
            Self::ImprovableHabit => "improvable_habit",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "work_preference" => Some(Self::WorkPreference),
            "strength" => Some(Self::Strength),
            "growth_area" => Some(Self::GrowthArea),
            "decision_tendency" => Some(Self::DecisionTendency),
            "good_habit" => Some(Self::GoodHabit),
            "improvable_habit" => Some(Self::ImprovableHabit),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KarteSource {
    Inferred,
    ExplicitUser,
}

impl KarteSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inferred => "inferred",
            Self::ExplicitUser => "explicit_user",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "explicit_user" => Self::ExplicitUser,
            _ => Self::Inferred,
        }
    }
}

#[derive(Debug, Clone)]
pub struct KarteEntry {
    pub id: String,
    pub category: KarteCategory,
    pub topic: String,
    pub observation: String,
    pub evidence_summary: String,
    pub guidance_strategy: String,
    pub source: KarteSource,
    pub confidence: f64,
    pub evidence_count: u32,
    pub counter_evidence_count: u32,
    pub last_counter_evidence_summary: Option<String>,
    pub user_corrected: bool,
    pub created_at_epoch: u64,
    pub updated_at_epoch: u64,
}

impl KarteEntry {
    pub fn to_json_value(&self) -> JsonValue {
        let rounded_conf = (self.confidence.clamp(0.05, 1.0) * 100.0).round() as u64;
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("category", self.category.as_str())
            .str("topic", &self.topic)
            .str("observation", &self.observation)
            .str("evidenceSummary", &self.evidence_summary)
            .str("guidanceStrategy", &self.guidance_strategy)
            .str("source", self.source.as_str())
            .num_u64("confidencePercent", rounded_conf)
            .num_u64("evidenceCount", self.evidence_count as u64)
            .num_u64("counterEvidenceCount", self.counter_evidence_count as u64)
            .bool_val("userCorrected", self.user_corrected)
            .num_u64("createdAtEpoch", self.created_at_epoch)
            .num_u64("updatedAtEpoch", self.updated_at_epoch);
        if let Some(ref counter) = self.last_counter_evidence_summary {
            b = b.str("lastCounterEvidenceSummary", counter);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let category = v
            .get("category")
            .and_then(JsonValue::as_str)
            .and_then(KarteCategory::parse)?;
        let topic = v.get("topic").and_then(JsonValue::as_str)?.to_string();
        let observation = v
            .get("observation")
            .and_then(JsonValue::as_str)?
            .to_string();
        let evidence_summary = v
            .get("evidenceSummary")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let guidance_strategy = v
            .get("guidanceStrategy")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        if sanitize_karte_text(&topic).is_err()
            || sanitize_karte_text(&observation).is_err()
            || sanitize_karte_text(&evidence_summary).is_err()
            || sanitize_karte_text(&guidance_strategy).is_err()
        {
            return None;
        }
        let conf_pct = v
            .get("confidencePercent")
            .and_then(JsonValue::as_u64)
            .unwrap_or(50);
        Some(Self {
            id,
            category,
            topic,
            observation,
            evidence_summary,
            guidance_strategy,
            source: KarteSource::parse(
                v.get("source")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("inferred"),
            ),
            confidence: (conf_pct as f64 / 100.0).clamp(0.05, 1.0),
            evidence_count: v
                .get("evidenceCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(1) as u32,
            counter_evidence_count: v
                .get("counterEvidenceCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
            last_counter_evidence_summary: v
                .get("lastCounterEvidenceSummary")
                .and_then(JsonValue::as_str)
                .filter(|s| sanitize_karte_text(s).is_ok())
                .map(ToString::to_string),
            user_corrected: v
                .get("userCorrected")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            created_at_epoch: v
                .get("createdAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            updated_at_epoch: v
                .get("updatedAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ChiaKarteStore {
    pub learning_enabled: bool,
    pub entries: Vec<KarteEntry>,
    pub next_seq: u64,
    pub updated_at_epoch: u64,
}

impl Default for ChiaKarteStore {
    fn default() -> Self {
        Self {
            learning_enabled: true,
            entries: Vec::new(),
            next_seq: 0,
            updated_at_epoch: 0,
        }
    }
}

impl ChiaKarteStore {
    pub fn file_path(chiasma_home: &Path) -> PathBuf {
        chiasma_home.join(CHIA_KARTE_FILE)
    }

    pub fn load(chiasma_home: &Path) -> Self {
        let path = Self::file_path(chiasma_home);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(v) = JsonValue::parse(&raw) else {
            return Self::default();
        };
        let learning_enabled = v
            .get("learningEnabled")
            .and_then(JsonValue::as_bool)
            .unwrap_or(true);
        let entries = v
            .get("entries")
            .and_then(JsonValue::as_array)
            .map(|arr| arr.iter().filter_map(KarteEntry::from_json_value).collect())
            .unwrap_or_default();
        let next_seq = v.get("nextSeq").and_then(JsonValue::as_u64).unwrap_or(0);
        let updated_at_epoch = v
            .get("updatedAtEpoch")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        Self {
            learning_enabled,
            entries,
            next_seq,
            updated_at_epoch,
        }
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        let arr = self.entries.iter().map(KarteEntry::to_json_value).collect();
        let payload = JsonObjectBuilder::new()
            .num_u64("schemaVersion", 1)
            .bool_val("learningEnabled", self.learning_enabled)
            .num_u64("nextSeq", self.next_seq)
            .num_u64("updatedAtEpoch", self.updated_at_epoch)
            .val("entries", JsonValue::Array(arr))
            .build_string();
        atomic_write_string(&Self::file_path(chiasma_home), &payload)
            .map_err(|e| format!("chia-karte.json 保存エラー: {e}"))
    }

    pub fn upsert_explicit_entry(
        &mut self,
        category: KarteCategory,
        topic: &str,
        observation: &str,
        evidence_summary: &str,
        guidance_strategy: &str,
        now_epoch: u64,
    ) -> Result<KarteEntry, String> {
        let clean_topic = sanitize_karte_text(topic)?;
        let clean_obs = sanitize_karte_text(observation)?;
        let clean_ev = sanitize_karte_text(evidence_summary)?;
        let clean_guide = sanitize_karte_text(guidance_strategy)?;
        if clean_topic.is_empty() || clean_obs.is_empty() {
            return Err("topic と observation は必須です".to_string());
        }

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.category == category && e.topic == clean_topic)
        {
            existing.observation = clean_obs;
            if !clean_ev.is_empty() {
                existing.evidence_summary = clean_ev;
            }
            if !clean_guide.is_empty() {
                existing.guidance_strategy = clean_guide;
            }
            existing.source = KarteSource::ExplicitUser;
            existing.confidence = 0.9;
            existing.user_corrected = true;
            existing.updated_at_epoch = now_epoch;
            self.updated_at_epoch = now_epoch;
            return Ok(existing.clone());
        }

        self.next_seq += 1;
        let entry = KarteEntry {
            id: format!("karte-{}", self.next_seq),
            category,
            topic: clean_topic,
            observation: clean_obs,
            evidence_summary: clean_ev,
            guidance_strategy: clean_guide,
            source: KarteSource::ExplicitUser,
            confidence: 0.9,
            evidence_count: 1,
            counter_evidence_count: 0,
            last_counter_evidence_summary: None,
            user_corrected: false,
            created_at_epoch: now_epoch,
            updated_at_epoch: now_epoch,
        };
        self.entries.insert(0, entry.clone());
        if self.entries.len() > MAX_KARTE_ENTRIES {
            self.entries.truncate(MAX_KARTE_ENTRIES);
        }
        self.updated_at_epoch = now_epoch;
        Ok(entry)
    }

    pub fn correct_entry(
        &mut self,
        id: &str,
        category: Option<KarteCategory>,
        observation: Option<&str>,
        guidance_strategy: Option<&str>,
        confidence_percent: Option<u64>,
        now_epoch: u64,
    ) -> Result<KarteEntry, String> {
        let clean_obs = match observation {
            Some(raw) => Some(sanitize_karte_text(raw)?),
            None => None,
        };
        let clean_guide = match guidance_strategy {
            Some(raw) => Some(sanitize_karte_text(raw)?),
            None => None,
        };
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else {
            return Err(format!("カルテ項目が見つかりません: {id}"));
        };
        if let Some(cat) = category {
            entry.category = cat;
        }
        if let Some(obs) = clean_obs {
            if !obs.is_empty() {
                entry.observation = obs;
            }
        }
        if let Some(guide) = clean_guide {
            entry.guidance_strategy = guide;
        }
        if let Some(pct) = confidence_percent {
            entry.confidence = (pct as f64 / 100.0).clamp(0.05, 1.0);
        }
        entry.source = KarteSource::ExplicitUser;
        entry.user_corrected = true;
        entry.updated_at_epoch = now_epoch;
        self.updated_at_epoch = now_epoch;
        Ok(entry.clone())
    }

    pub fn delete_entry(&mut self, id: &str, now_epoch: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        if self.entries.len() != before {
            self.updated_at_epoch = now_epoch;
            true
        } else {
            false
        }
    }

    pub fn clear_all(&mut self, now_epoch: u64) {
        self.entries.clear();
        self.updated_at_epoch = now_epoch;
    }

    pub fn learn_inferred_observation(
        &mut self,
        category: KarteCategory,
        topic: &str,
        observation: &str,
        evidence_summary: &str,
        guidance_strategy: &str,
        now_epoch: u64,
    ) {
        if !self.learning_enabled {
            return;
        }
        let Ok(clean_topic) = sanitize_karte_text(topic) else {
            return;
        };
        let Ok(clean_obs) = sanitize_karte_text(observation) else {
            return;
        };
        let Ok(clean_ev) = sanitize_karte_text(evidence_summary) else {
            return;
        };
        let Ok(clean_guide) = sanitize_karte_text(guidance_strategy) else {
            return;
        };
        if clean_topic.is_empty() || clean_obs.is_empty() {
            return;
        }

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.category == category && e.topic == clean_topic)
        {
            if existing.user_corrected {
                return;
            }
            existing.evidence_count += 1;
            existing.confidence = (existing.confidence + 0.08).min(0.85);
            existing.evidence_summary = clean_ev;
            existing.updated_at_epoch = now_epoch;
            self.updated_at_epoch = now_epoch;
            return;
        }

        self.next_seq += 1;
        let entry = KarteEntry {
            id: format!("karte-{}", self.next_seq),
            category,
            topic: clean_topic,
            observation: clean_obs,
            evidence_summary: clean_ev,
            guidance_strategy: clean_guide,
            source: KarteSource::Inferred,
            confidence: 0.45,
            evidence_count: 1,
            counter_evidence_count: 0,
            last_counter_evidence_summary: None,
            user_corrected: false,
            created_at_epoch: now_epoch,
            updated_at_epoch: now_epoch,
        };
        self.entries.insert(0, entry);
        if self.entries.len() > MAX_KARTE_ENTRIES {
            self.entries.truncate(MAX_KARTE_ENTRIES);
        }
        self.updated_at_epoch = now_epoch;
    }

    pub fn record_counter_evidence(
        &mut self,
        category: KarteCategory,
        topic: &str,
        counter_summary: &str,
        now_epoch: u64,
    ) {
        if !self.learning_enabled {
            return;
        }
        let Ok(clean_counter) = sanitize_karte_text(counter_summary) else {
            return;
        };
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.category == category && e.topic == topic)
        {
            if existing.user_corrected {
                return;
            }
            existing.counter_evidence_count += 1;
            existing.confidence = (existing.confidence - 0.12).max(0.10);
            existing.last_counter_evidence_summary = Some(clean_counter);
            existing.updated_at_epoch = now_epoch;
            self.updated_at_epoch = now_epoch;
        }
    }

    pub fn active_efficiency_hint(&self) -> Option<String> {
        self.entries
            .iter()
            .filter(|e| e.confidence >= 0.4 && !e.guidance_strategy.is_empty())
            .max_by(|a, b| {
                a.confidence
                    .partial_cmp(&b.confidence)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|e| e.guidance_strategy.clone())
    }

    pub fn build_json(&self) -> String {
        let arr = self.entries.iter().map(KarteEntry::to_json_value).collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .bool_val("learningEnabled", self.learning_enabled)
            .num_u64("updatedAtEpoch", self.updated_at_epoch)
            .val("entries", JsonValue::Array(arr))
            .build_string()
    }
}

/// Validates and rejects PII, secrets, raw conversations, and code snippets.
pub fn sanitize_karte_text(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > MAX_TEXT_LEN {
        return Err("カルテ項目は240文字以内の要約のみ保存できます".to_string());
    }
    if trimmed.contains('\n') || trimmed.contains('\r') {
        return Err("複数行の原文・コード本文はカルテに保存できません".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let forbidden_tokens = [
        "```",
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "akia",
        "bearer ",
        "-----begin ",
        "password=",
        "secret=",
        "token=",
        "api_key=",
        "/users/",
        "c:\\users\\",
        "user:",
        "assistant:",
        "fn ",
        "function ",
        "const ",
        "import ",
    ];
    for pat in forbidden_tokens {
        if lower.contains(pat) {
            return Err("個人情報・秘密情報・会話原文・コード本文はカルテに保存できません".to_string());
        }
    }
    if looks_like_email(trimmed) || looks_like_phone(trimmed) {
        return Err("メールアドレスや電話番号などの個人情報はカルテに保存できません".to_string());
    }
    Ok(trimmed.to_string())
}

fn looks_like_email(s: &str) -> bool {
    for word in s.split_whitespace() {
        if let Some((local, domain)) = word.split_once('@') {
            if !local.is_empty() && domain.contains('.') && !domain.ends_with('.') {
                return true;
            }
        }
    }
    false
}

fn looks_like_phone(s: &str) -> bool {
    let mut run = 0usize;
    let mut digits = 0usize;
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            run += 1;
            digits += 1;
            if digits >= 10 && run >= 10 {
                return true;
            }
        } else if matches!(ch, '-' | ' ' | '(' | ')') && run > 0 {
            run += 1;
        } else {
            run = 0;
            digits = 0;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resident_agent::ResidentAgentManager;
    use crate::server::LocalBridgeServer;
    use crate::DesktopAppState;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn make_temp_dir(prefix: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn test_karte_rejects_pii_secrets_raw_conversations_and_code() {
        let repo = make_temp_dir("karte-privacy");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);

        let forbidden_samples = [
            "連絡先は alice@example.com です",
            "電話番号 090-1234-5678",
            "API key is sk-1234567890abcdef",
            "token=ghp_secret12345",
            "User: これを直して",
            "```rust\nfn main() {}\n```",
            "/Users/alice/workspace/secret",
        ];

        for sample in forbidden_samples {
            let body = JsonObjectBuilder::new()
                .str("category", "work_preference")
                .str("topic", "test_topic")
                .str("observation", sample)
                .build_string();
            let resp = LocalBridgeServer::route_request(&state, "POST", "/api/chia/karte/entry", &body);
            let parsed = JsonValue::parse(&resp).expect("json");
            assert_eq!(
                parsed.get("status").and_then(JsonValue::as_str),
                Some("error"),
                "must reject forbidden sample: {sample}"
            );
        }

        let karte_raw = LocalBridgeServer::route_request(&state, "GET", "/api/chia/karte", "");
        let karte_json = JsonValue::parse(&karte_raw).expect("karte json");
        let entries = karte_json
            .get("entries")
            .and_then(JsonValue::as_array)
            .expect("entries");
        assert!(entries.is_empty());

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_karte_distinguishes_inferred_vs_explicit_and_tracks_counter_evidence() {
        let mut store = ChiaKarteStore::default();
        store.learn_inferred_observation(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "同時進行タスクが多いと停滞しやすい傾向",
            "複数の停滞タスクから抽象化",
            "終わりかけの作業を先に完了させる",
            1000,
        );
        assert_eq!(store.entries.len(), 1);
        assert_eq!(store.entries[0].source, KarteSource::Inferred);
        let initial_conf = store.entries[0].confidence;

        store.record_counter_evidence(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "停滞なしで完了へ収束した",
            2000,
        );
        assert_eq!(store.entries[0].counter_evidence_count, 1);
        assert!(store.entries[0].confidence < initial_conf);

        let explicit = store
            .upsert_explicit_entry(
                KarteCategory::DecisionTendency,
                "review_granularity",
                "小さな単位での確認を好む",
                "本人による明示登録",
                "完了間近の小単位から提示する",
                3000,
            )
            .expect("explicit upsert");
        assert_eq!(explicit.source, KarteSource::ExplicitUser);
        assert!(explicit.confidence > initial_conf);
    }

    #[test]
    fn test_karte_api_correction_deletion_learning_stop_and_restart() {
        let repo = make_temp_dir("karte-restart");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state1 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state1.chiasma_home_dir();

        // 1. Add explicit entry
        let add_resp = LocalBridgeServer::route_request(
            &state1,
            "POST",
            "/api/chia/karte/entry",
            r#"{"category":"good_habit","topic":"small_pr","observation":"小さなPRに分割して進める習慣","guidanceStrategy":"分割維持を支援"}"#,
        );
        let add_json = JsonValue::parse(&add_resp).expect("add json");
        assert_eq!(add_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        let entry_id = add_json
            .pointer("/entry/id")
            .and_then(JsonValue::as_str)
            .expect("entry id")
            .to_string();

        // 2. Correct entry
        let correct_body = JsonObjectBuilder::new()
            .str("id", &entry_id)
            .str("observation", "検証完了後に小単位でPR化する習慣")
            .num_u64("confidencePercent", 95)
            .build_string();
        let corr_resp =
            LocalBridgeServer::route_request(&state1, "POST", "/api/chia/karte/correct", &correct_body);
        let corr_json = JsonValue::parse(&corr_resp).expect("corr json");
        assert_eq!(corr_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert_eq!(
            corr_json
                .pointer("/entry/userCorrected")
                .and_then(JsonValue::as_bool),
            Some(true)
        );
        assert_eq!(
            corr_json
                .pointer("/entry/confidencePercent")
                .and_then(JsonValue::as_u64),
            Some(95)
        );

        // 3. Stop learning
        let stop_resp = LocalBridgeServer::route_request(
            &state1,
            "POST",
            "/api/chia/karte/learning",
            r#"{"enabled":false}"#,
        );
        let stop_json = JsonValue::parse(&stop_resp).expect("stop json");
        assert_eq!(
            stop_json
                .get("learningEnabled")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        drop(state1);

        // 4. Verify persistence across restart & separate file from Harness² / workspace-state
        let karte_path = ChiaKarteStore::file_path(&chiasma_home);
        assert!(karte_path.exists());
        assert_ne!(
            karte_path.file_name().and_then(|n| n.to_str()),
            Some("workspace-state.json")
        );
        assert!(!chiasma_home.join("harness.json").exists());

        let reloaded = ResidentAgentManager::load(&chiasma_home);
        assert!(!reloaded.chia.karte.learning_enabled);
        assert_eq!(reloaded.chia.karte.entries.len(), 1);
        assert_eq!(
            reloaded.chia.karte.entries[0].observation,
            "検証完了後に小単位でPR化する習慣"
        );

        // 5. Delete entry via API on a fresh state pointing to same home
        let state2 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let del_body = JsonObjectBuilder::new().str("id", &entry_id).build_string();
        let del_resp =
            LocalBridgeServer::route_request(&state2, "POST", "/api/chia/karte/delete", &del_body);
        let del_json = JsonValue::parse(&del_resp).expect("del json");
        assert_eq!(del_json.get("status").and_then(JsonValue::as_str), Some("ok"));

        let after_raw = LocalBridgeServer::route_request(&state2, "GET", "/api/chia/karte", "");
        let after_json = JsonValue::parse(&after_raw).expect("after json");
        assert!(after_json
            .get("entries")
            .and_then(JsonValue::as_array)
            .expect("entries")
            .is_empty());

        let _ = fs::remove_dir_all(&repo);
    }
}
