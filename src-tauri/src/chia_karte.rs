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
const MAX_SEEN_EVIDENCE_KEYS: usize = 200;
const SUPPRESSION_COOLDOWN_SECS: u64 = 86_400;
const MAX_TEXT_LEN: usize = 240;

fn hash_evidence_key(raw: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in raw.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("ev-{hash:016x}")
}

#[derive(Debug, Clone)]
pub struct SuppressedTopic {
    pub topic: String,
    pub last_evidence_key: Option<String>,
    pub deleted_at_epoch: u64,
}

impl SuppressedTopic {
    fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("topic", &self.topic)
            .num_u64("deletedAtEpoch", self.deleted_at_epoch);
        if let Some(ref k) = self.last_evidence_key {
            b = b.str("lastEvidenceKey", k);
        }
        b.build()
    }

    fn from_json_value(v: &JsonValue) -> Option<Self> {
        let topic = v.get("topic").and_then(JsonValue::as_str)?;
        Some(Self {
            topic: canonical_suppression_key(topic),
            last_evidence_key: v
                .get("lastEvidenceKey")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            deleted_at_epoch: v
                .get("deletedAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
        })
    }
}

struct CanonicalTraitTemplate {
    topic: &'static str,
    category: KarteCategory,
    observation: &'static str,
    evidence_summary: &'static str,
    guidance_strategy: &'static str,
    allowed_observations: &'static [&'static str],
    allowed_guidance_strategies: &'static [&'static str],
}

const CANONICAL_TRAITS: &[CanonicalTraitTemplate] = &[
    CanonicalTraitTemplate {
        topic: "parallel_task_load",
        category: KarteCategory::ImprovableHabit,
        observation: "同時進行中の未完了作業が増えると停滞が生じやすい傾向",
        evidence_summary: "複数の停滞タスクが重なった作業状態から抽象化",
        guidance_strategy: "終わりかけの作業を優先して完了させながら進める",
        allowed_observations: &[
            "同時進行中の未完了作業が増えると停滞が生じやすい傾向",
            "同時進行タスクが多いと停滞しやすい傾向",
            "複数タスクの並行進行でも停滞しにくい傾向",
        ],
        allowed_guidance_strategies: &[
            "終わりかけの作業を優先して完了させながら進める",
            "広げすぎず完了間近の作業を先に片付ける",
            "終わりかけの作業を先に完了させる",
            "並行作業の優先順位を保ちつつ進める",
        ],
    },
    CanonicalTraitTemplate {
        topic: "steady_completion",
        category: KarteCategory::GoodHabit,
        observation: "完了間近の作業を滞りなく収束させる傾向",
        evidence_summary: "停滞なしで完了確認段階へ到達した作業状態から抽象化",
        guidance_strategy: "現在の完了ペースを維持しつつ次の優先作業へ進む",
        allowed_observations: &[
            "完了間近の作業を滞りなく収束させる傾向",
            "完了間近の作業は状況により収束に時間を要する傾向",
        ],
        allowed_guidance_strategies: &[
            "現在の完了ペースを維持しつつ次の優先作業へ進む",
            "完了間近の作業を優先して区切りをつける",
        ],
    },
    CanonicalTraitTemplate {
        topic: "verification_first",
        category: KarteCategory::Strength,
        observation: "検証・品質確認を伴って着実に完了へ導く強み",
        evidence_summary: "手戻りなく検証工程を通過した成果実績から抽象化",
        guidance_strategy: "検証済み工程を活かして独立調査を並行させる",
        allowed_observations: &[
            "検証・品質確認を伴って着実に完了へ導く強み",
            "迅速な実装を優先し検証は後段に回す傾向",
        ],
        allowed_guidance_strategies: &[
            "検証済み工程を活かして独立調査を並行させる",
            "実装後に集中して検証工程を確保する",
        ],
    },
    CanonicalTraitTemplate {
        topic: "careful_triage",
        category: KarteCategory::GrowthArea,
        observation: "着手前の切り分けを丁寧に行うことで手戻りを減らせる余地",
        evidence_summary: "再試行や手戻りが発生した成果実績から抽象化",
        guidance_strategy: "修正着手前に調査役で論点を整理してから進める",
        allowed_observations: &[
            "着手前の切り分けを丁寧に行うことで手戻りを減らせる余地",
            "着手前の論点整理を十分に行ってから進める傾向",
        ],
        allowed_guidance_strategies: &[
            "修正着手前に調査役で論点を整理してから進める",
            "小単位の試行と確認を繰り返しながら進める",
        ],
    },
    CanonicalTraitTemplate {
        topic: "small_pr",
        category: KarteCategory::GoodHabit,
        observation: "小さなPRに分割して進める習慣",
        evidence_summary: "作業粒度の傾向から抽象化",
        guidance_strategy: "小単位での分割維持を支援する",
        allowed_observations: &[
            "小さなPRに分割して進める習慣",
            "検証完了後に小単位でPR化する習慣",
            "関連変更をまとめて大きめの単位で進める傾向",
        ],
        allowed_guidance_strategies: &[
            "小単位での分割維持を支援する",
            "分割維持を支援",
            "変更範囲のまとまりを意識して区切りを提案する",
        ],
    },
    CanonicalTraitTemplate {
        topic: "review_granularity",
        category: KarteCategory::DecisionTendency,
        observation: "小さな単位での確認を好む傾向",
        evidence_summary: "確認粒度の傾向から抽象化",
        guidance_strategy: "完了間近の小単位から提示する",
        allowed_observations: &[
            "小さな単位での確認を好む傾向",
            "小さな単位での確認を好む",
            "全体が揃った段階での一括確認を好む傾向",
        ],
        allowed_guidance_strategies: &[
            "完了間近の小単位から提示する",
            "全体像と主要変更点をまとめて提示する",
        ],
    },
    CanonicalTraitTemplate {
        topic: "e2e_habit",
        category: KarteCategory::GoodHabit,
        observation: "小単位で検証する習慣",
        evidence_summary: "検証粒度の傾向から抽象化",
        guidance_strategy: "小単位の検証を優先して進める",
        allowed_observations: &[
            "小単位で検証する習慣",
            "統合段階でまとめて検証する傾向",
        ],
        allowed_guidance_strategies: &[
            "小単位の検証を優先して進める",
            "主要フローの統合検証を重点的に支援する",
        ],
    },
    CanonicalTraitTemplate {
        topic: "focus_single_task",
        category: KarteCategory::WorkPreference,
        observation: "単一タスクに集中して完了させる進め方を好む傾向",
        evidence_summary: "作業切替の傾向から抽象化",
        guidance_strategy: "現在進行中の作業を完了させてから次の課題へ進む",
        allowed_observations: &[
            "単一タスクに集中して完了させる進め方を好む傾向",
            "複数タスクを切り替えながら並行して進める傾向",
        ],
        allowed_guidance_strategies: &[
            "現在進行中の作業を完了させてから次の課題へ進む",
            "並行タスク間の切り替え負荷を抑える整理を提案する",
        ],
    },
    CanonicalTraitTemplate {
        topic: "concise_updates",
        category: KarteCategory::WorkPreference,
        observation: "要点を絞った簡潔な進捗共有を好む傾向",
        evidence_summary: "確認やり取りの傾向から抽象化",
        guidance_strategy: "結論と次の一手を簡潔に提示する",
        allowed_observations: &[
            "要点を絞った簡潔な進捗共有を好む傾向",
            "背景や判断根拠を含めた丁寧な進捗共有を好む傾向",
        ],
        allowed_guidance_strategies: &[
            "結論と次の一手を簡潔に提示する",
            "判断根拠と選択肢を整理して提示する",
        ],
    },
];

fn canonical_inferred_trait(topic: &str) -> Option<&'static CanonicalTraitTemplate> {
    CANONICAL_TRAITS.iter().find(|t| t.topic == topic)
}

fn canonical_suppression_key(topic: &str) -> String {
    if let Some(tpl) = canonical_inferred_trait(topic) {
        tpl.topic.to_string()
    } else {
        hash_evidence_key(topic)
    }
}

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
    pub const ALL: [Self; 6] = [
        Self::WorkPreference,
        Self::Strength,
        Self::GrowthArea,
        Self::DecisionTendency,
        Self::GoodHabit,
        Self::ImprovableHabit,
    ];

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

    pub fn label(self) -> &'static str {
        match self {
            Self::WorkPreference => "作業傾向",
            Self::Strength => "強み",
            Self::GrowthArea => "伸ばせる余地",
            Self::DecisionTendency => "判断傾向",
            Self::GoodHabit => "良い習慣",
            Self::ImprovableHabit => "改善できる習慣",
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
    pub last_evidence_key: Option<String>,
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
        if let Some(ref ek) = self.last_evidence_key {
            b = b.str("lastEvidenceKey", ek);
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
        let tpl = canonical_inferred_trait(&topic)?;
        let allowed_obs = tpl
            .allowed_observations
            .iter()
            .copied()
            .find(|o| *o == observation)?;
        let allowed_ev = if evidence_summary.is_empty() {
            ""
        } else if evidence_summary == tpl.evidence_summary {
            tpl.evidence_summary
        } else {
            "本人による明示的な登録"
        };
        let allowed_guide = if guidance_strategy.is_empty() {
            ""
        } else {
            tpl.allowed_guidance_strategies
                .iter()
                .copied()
                .find(|g| *g == guidance_strategy)
                .unwrap_or(tpl.guidance_strategy)
        };
        let conf_pct = v
            .get("confidencePercent")
            .and_then(JsonValue::as_u64)
            .unwrap_or(50);
        Some(Self {
            id,
            category,
            topic: tpl.topic.to_string(),
            observation: allowed_obs.to_string(),
            evidence_summary: allowed_ev.to_string(),
            guidance_strategy: allowed_guide.to_string(),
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
            last_evidence_key: v
                .get("lastEvidenceKey")
                .and_then(JsonValue::as_str)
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
    pub seen_evidence_keys: Vec<String>,
    pub suppressed_topics: Vec<SuppressedTopic>,
    pub next_seq: u64,
    pub updated_at_epoch: u64,
}

impl Default for ChiaKarteStore {
    fn default() -> Self {
        Self {
            learning_enabled: true,
            entries: Vec::new(),
            seen_evidence_keys: Vec::new(),
            suppressed_topics: Vec::new(),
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
        let seen_evidence_keys = v
            .get("seenEvidenceKeys")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let suppressed_topics = v
            .get("suppressedTopics")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(SuppressedTopic::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        let next_seq = v.get("nextSeq").and_then(JsonValue::as_u64).unwrap_or(0);
        let updated_at_epoch = v
            .get("updatedAtEpoch")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        Self {
            learning_enabled,
            entries,
            seen_evidence_keys,
            suppressed_topics,
            next_seq,
            updated_at_epoch,
        }
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        let arr = self.entries.iter().map(KarteEntry::to_json_value).collect();
        let seen_arr = self
            .seen_evidence_keys
            .iter()
            .map(|s| JsonValue::Str(s.clone()))
            .collect();
        let supp_arr = self
            .suppressed_topics
            .iter()
            .map(SuppressedTopic::to_json_value)
            .collect();
        let payload = JsonObjectBuilder::new()
            .num_u64("schemaVersion", 2)
            .bool_val("learningEnabled", self.learning_enabled)
            .num_u64("nextSeq", self.next_seq)
            .num_u64("updatedAtEpoch", self.updated_at_epoch)
            .val("entries", JsonValue::Array(arr))
            .val("seenEvidenceKeys", JsonValue::Array(seen_arr))
            .val("suppressedTopics", JsonValue::Array(supp_arr))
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
        let Some(tpl) = canonical_inferred_trait(&clean_topic) else {
            return Err("許可された抽象特性トピックのみ登録できます".to_string());
        };
        let Some(canonical_obs) = tpl
            .allowed_observations
            .iter()
            .copied()
            .find(|o| *o == clean_obs)
        else {
            return Err(
                "カルテには個人・固有名詞を含まない定型の抽象特性のみ登録できます".to_string(),
            );
        };
        let canonical_ev = if clean_ev == tpl.evidence_summary {
            tpl.evidence_summary
        } else {
            "本人による明示的な登録"
        };
        let canonical_guide = if clean_guide.is_empty() {
            tpl.guidance_strategy
        } else {
            let Some(matched) = tpl
                .allowed_guidance_strategies
                .iter()
                .copied()
                .find(|g| *g == clean_guide)
            else {
                return Err(
                    "指導方針は個人・固有名詞を含まない定型方針のみ指定できます".to_string(),
                );
            };
            matched
        };

        let suppression_key = canonical_suppression_key(tpl.topic);
        self.suppressed_topics
            .retain(|s| s.topic != suppression_key);

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.category == category && e.topic == tpl.topic)
        {
            existing.observation = canonical_obs.to_string();
            existing.evidence_summary = canonical_ev.to_string();
            existing.guidance_strategy = canonical_guide.to_string();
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
            topic: tpl.topic.to_string(),
            observation: canonical_obs.to_string(),
            evidence_summary: canonical_ev.to_string(),
            guidance_strategy: canonical_guide.to_string(),
            source: KarteSource::ExplicitUser,
            confidence: 0.9,
            evidence_count: 1,
            counter_evidence_count: 0,
            last_counter_evidence_summary: None,
            last_evidence_key: None,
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
        let Some(tpl) = canonical_inferred_trait(&entry.topic) else {
            return Err("許可された抽象特性トピックのみ修正できます".to_string());
        };
        let canonical_obs = match clean_obs.as_deref() {
            Some(obs) if !obs.is_empty() => {
                let Some(matched) = tpl.allowed_observations.iter().copied().find(|o| *o == obs)
                else {
                    return Err(
                        "カルテには個人・固有名詞を含まない定型の抽象特性のみ登録できます"
                            .to_string(),
                    );
                };
                Some(matched)
            }
            _ => None,
        };
        let canonical_guide = match clean_guide.as_deref() {
            Some(guide) if !guide.is_empty() => {
                let Some(matched) = tpl
                    .allowed_guidance_strategies
                    .iter()
                    .copied()
                    .find(|g| *g == guide)
                else {
                    return Err(
                        "指導方針は個人・固有名詞を含まない定型方針のみ指定できます".to_string(),
                    );
                };
                Some(matched)
            }
            _ => None,
        };
        if let Some(cat) = category {
            entry.category = cat;
        }
        if let Some(obs) = canonical_obs {
            entry.observation = obs.to_string();
        }
        if let Some(guide) = canonical_guide {
            entry.guidance_strategy = guide.to_string();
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
        if let Some(pos) = self.entries.iter().position(|e| e.id == id) {
            let removed = self.entries.remove(pos);
            let suppression_key = canonical_suppression_key(&removed.topic);
            self.suppressed_topics
                .retain(|s| s.topic != suppression_key);
            self.suppressed_topics.insert(
                0,
                SuppressedTopic {
                    topic: suppression_key,
                    last_evidence_key: removed.last_evidence_key,
                    deleted_at_epoch: now_epoch,
                },
            );
            if self.suppressed_topics.len() > MAX_KARTE_ENTRIES {
                self.suppressed_topics.truncate(MAX_KARTE_ENTRIES);
            }
            self.updated_at_epoch = now_epoch;
            true
        } else {
            false
        }
    }

    pub fn clear_all(&mut self, now_epoch: u64) {
        for e in &self.entries {
            let suppression_key = canonical_suppression_key(&e.topic);
            self.suppressed_topics
                .retain(|s| s.topic != suppression_key);
            self.suppressed_topics.insert(
                0,
                SuppressedTopic {
                    topic: suppression_key,
                    last_evidence_key: e.last_evidence_key.clone(),
                    deleted_at_epoch: now_epoch,
                },
            );
        }
        if self.suppressed_topics.len() > MAX_KARTE_ENTRIES {
            self.suppressed_topics.truncate(MAX_KARTE_ENTRIES);
        }
        self.entries.clear();
        self.updated_at_epoch = now_epoch;
    }

    fn mark_evidence_seen(&mut self, hashed_key: &str) -> bool {
        if self.seen_evidence_keys.iter().any(|k| k == hashed_key) {
            return false;
        }
        self.seen_evidence_keys.insert(0, hashed_key.to_string());
        if self.seen_evidence_keys.len() > MAX_SEEN_EVIDENCE_KEYS {
            self.seen_evidence_keys.truncate(MAX_SEEN_EVIDENCE_KEYS);
        }
        true
    }

    fn is_suppressed_for(&self, topic: &str, hashed_key: &str, now_epoch: u64) -> bool {
        let suppression_key = canonical_suppression_key(topic);
        self.suppressed_topics.iter().any(|s| {
            s.topic == suppression_key
                && (s.last_evidence_key.as_deref() == Some(hashed_key)
                    || now_epoch.saturating_sub(s.deleted_at_epoch) < SUPPRESSION_COOLDOWN_SECS)
        })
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
        let fallback_key = format!("compat:{}:{}:{}", category.as_str(), topic, now_epoch);
        self.learn_inferred_with_key(
            category,
            topic,
            observation,
            evidence_summary,
            guidance_strategy,
            &fallback_key,
            now_epoch,
        );
    }

    #[expect(clippy::too_many_arguments, reason = "重複根拠排除キー付きの構造化カルテ学習のため")]
    pub fn learn_inferred_with_key(
        &mut self,
        category: KarteCategory,
        topic: &str,
        observation: &str,
        evidence_summary: &str,
        guidance_strategy: &str,
        raw_evidence_key: &str,
        now_epoch: u64,
    ) {
        if !self.learning_enabled {
            return;
        }
        // Only allowlisted canonical traits or sanitized abstracted traits are persisted.
        let (eff_cat, clean_topic, clean_obs, clean_ev, clean_guide) =
            if let Some(tpl) = canonical_inferred_trait(topic) {
                (
                    tpl.category,
                    topic.to_string(),
                    tpl.observation.to_string(),
                    tpl.evidence_summary.to_string(),
                    tpl.guidance_strategy.to_string(),
                )
            } else {
                let Ok(ct) = sanitize_karte_text(topic) else {
                    return;
                };
                let Ok(co) = sanitize_karte_text(observation) else {
                    return;
                };
                let Ok(ce) = sanitize_karte_text(evidence_summary) else {
                    return;
                };
                let Ok(cg) = sanitize_karte_text(guidance_strategy) else {
                    return;
                };
                (category, ct, co, ce, cg)
            };
        if clean_topic.is_empty() || clean_obs.is_empty() {
            return;
        }

        let hashed_key = hash_evidence_key(&format!("{clean_topic}:{raw_evidence_key}"));
        if self.is_suppressed_for(&clean_topic, &hashed_key, now_epoch) {
            return;
        }
        if !self.mark_evidence_seen(&hashed_key) {
            return;
        }

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.category == eff_cat && e.topic == clean_topic)
        {
            if existing.user_corrected {
                return;
            }
            existing.evidence_count += 1;
            existing.confidence = (existing.confidence + 0.08).min(0.85);
            existing.evidence_summary = clean_ev;
            existing.last_evidence_key = Some(hashed_key);
            existing.updated_at_epoch = now_epoch;
            self.updated_at_epoch = now_epoch;
            return;
        }

        self.next_seq += 1;
        let entry = KarteEntry {
            id: format!("karte-{}", self.next_seq),
            category: eff_cat,
            topic: clean_topic,
            observation: clean_obs,
            evidence_summary: clean_ev,
            guidance_strategy: clean_guide,
            source: KarteSource::Inferred,
            confidence: 0.45,
            evidence_count: 1,
            counter_evidence_count: 0,
            last_counter_evidence_summary: None,
            last_evidence_key: Some(hashed_key),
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
        let fallback_key = format!("counter-compat:{}:{}:{}", category.as_str(), topic, now_epoch);
        self.record_counter_evidence_with_key(
            category,
            topic,
            counter_summary,
            &fallback_key,
            now_epoch,
        );
    }

    pub fn record_counter_evidence_with_key(
        &mut self,
        category: KarteCategory,
        topic: &str,
        counter_summary: &str,
        raw_evidence_key: &str,
        now_epoch: u64,
    ) {
        if !self.learning_enabled {
            return;
        }
        let Ok(clean_counter) = sanitize_karte_text(counter_summary) else {
            return;
        };
        let hashed_key = hash_evidence_key(&format!("counter:{topic}:{raw_evidence_key}"));
        if !self.mark_evidence_seen(&hashed_key) {
            return;
        }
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

    pub fn learn_from_real_outcomes(
        &mut self,
        bot_tasks: &[crate::chia_bots::ChiaBotTask],
        rework_rate_pct: u64,
        now_epoch: u64,
    ) {
        if !self.learning_enabled || bot_tasks.is_empty() {
            return;
        }
        for t in bot_tasks {
            // Bot's own clean completion must NOT fabricate a human user's Strength ("verification_first").
            // Instead, sustained low-rework clean completions provide counter-evidence against "careful_triage".
            if t.status == "completed" && t.retry_count == 0 && rework_rate_pct < 20 {
                let key = format!("outcome:clean:{}", t.id);
                self.record_counter_evidence_with_key(
                    KarteCategory::GrowthArea,
                    "careful_triage",
                    "手戻りなく完了した実績により課題傾向を下方修正",
                    &key,
                    now_epoch,
                );
            } else if rework_rate_pct >= 30 && (t.status == "failed" || t.retry_count > 0) {
                let key = format!("outcome:rework:{}", t.id);
                self.learn_inferred_with_key(
                    KarteCategory::GrowthArea,
                    "careful_triage",
                    "",
                    "",
                    "",
                    &key,
                    now_epoch,
                );
            }
        }
    }

    fn allowlisted_guidance_for_entry(entry: &KarteEntry) -> Option<(&'static str, &'static str)> {
        let tpl = canonical_inferred_trait(&entry.topic)?;
        let strategy = tpl
            .allowed_guidance_strategies
            .iter()
            .copied()
            .find(|g| *g == entry.guidance_strategy)
            .unwrap_or(tpl.guidance_strategy);
        Some((tpl.topic, strategy))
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
            .and_then(|e| Self::allowlisted_guidance_for_entry(e).map(|(_, g)| g.to_string()))
    }

    /// Returns abstracted, allowlisted guidance strategies only (never raw observations,
    /// evidence summaries, PII, or arbitrary user-entered topic/guidance strings)
    /// for LLM decision prompts.
    pub fn abstracted_guidance_for_llm(&self, max_items: usize) -> Vec<String> {
        let mut eligible: Vec<&KarteEntry> = self
            .entries
            .iter()
            .filter(|e| e.confidence >= 0.4 && !e.guidance_strategy.is_empty())
            .collect();
        eligible.sort_by(|a, b| {
            b.confidence
                .partial_cmp(&a.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.updated_at_epoch.cmp(&a.updated_at_epoch))
        });
        let mut out = Vec::new();
        for e in eligible {
            if out.len() >= max_items {
                break;
            }
            let Some((canonical_topic, canonical_guide)) = Self::allowlisted_guidance_for_entry(e)
            else {
                continue;
            };
            out.push(format!(
                "[{} / {}] {}",
                e.category.as_str(),
                canonical_topic,
                canonical_guide
            ));
        }
        out
    }

    pub fn build_json(&self) -> String {
        let arr = self.entries.iter().map(KarteEntry::to_json_value).collect();
        let categories = KarteCategory::ALL
            .iter()
            .map(|cat| {
                JsonObjectBuilder::new()
                    .str("value", cat.as_str())
                    .str("label", cat.label())
                    .build()
            })
            .collect();
        let traits = CANONICAL_TRAITS
            .iter()
            .map(|tpl| {
                let obs = tpl
                    .allowed_observations
                    .iter()
                    .map(|s| JsonValue::Str((*s).to_string()))
                    .collect();
                let guides = tpl
                    .allowed_guidance_strategies
                    .iter()
                    .map(|s| JsonValue::Str((*s).to_string()))
                    .collect();
                JsonObjectBuilder::new()
                    .str("topic", tpl.topic)
                    .str("defaultCategory", tpl.category.as_str())
                    .val("allowedObservations", JsonValue::Array(obs))
                    .val("allowedGuidanceStrategies", JsonValue::Array(guides))
                    .build()
            })
            .collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .bool_val("learningEnabled", self.learning_enabled)
            .num_u64("updatedAtEpoch", self.updated_at_epoch)
            .val("entries", JsonValue::Array(arr))
            .val("allowedCategories", JsonValue::Array(categories))
            .val("allowedTraits", JsonValue::Array(traits))
            .build_string()
    }
}

/// Validates and rejects PII (names, addresses, affiliations, emails, phones),
/// identifiers, secrets, raw conversations, and code snippets.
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
        "http://",
        "https://",
        "user:",
        "assistant:",
        "fn ",
        "function ",
        "const ",
        "import ",
        "sess-",
        "proj-",
        "epic-",
        "chiabot-",
        "pr #",
        "issue #",
        "id:",
        "id=",
        "name:",
        "name=",
        "author:",
        "address:",
        "company:",
        "org:",
        "氏名",
        "本名",
        "住所",
        "〒",
        "所属",
        "株式会社",
        "有限会社",
        "合同会社",
        "東京都",
        "大阪府",
        "丁目",
        "番地",
        "様",
        "さん",
    ];
    for pat in forbidden_tokens {
        if lower.contains(pat) {
            return Err("個人情報・識別情報・秘密情報・会話原文・コード本文はカルテに保存できません".to_string());
        }
    }
    if trimmed.contains('{') || trimmed.contains('}') || trimmed.contains('`') {
        return Err("コードや識別子を含む記述はカルテに保存できません".to_string());
    }
    if looks_like_email(trimmed) || looks_like_phone(trimmed) || looks_like_identifier_token(trimmed) {
        return Err("メールアドレス・電話番号・識別子などの個人情報はカルテに保存できません".to_string());
    }
    Ok(trimmed.to_string())
}

fn looks_like_identifier_token(s: &str) -> bool {
    for word in s.split_whitespace() {
        let w = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '-');
        if w.starts_with('@') && w.len() > 1 {
            return true;
        }
        if w.starts_with('#') && w[1..].chars().all(|c| c.is_ascii_digit()) && w.len() > 1 {
            return true;
        }
        if w.len() >= 8 && w.chars().all(|c| c.is_ascii_hexdigit()) {
            return true;
        }
    }
    false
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
            "氏名 山田太郎の作業傾向",
            "住所 東京都渋谷区1-2-3",
            "所属 株式会社テスト",
            "sess-12345 の作業内容",
            "担当 @alice_dev のPR #42",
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

    #[test]
    fn test_karte_deduplicates_polling_prevents_resurrection_after_delete_and_learns_from_outcomes() {
        let home = make_temp_dir("karte-dedup-suppress");
        let mut store = ChiaKarteStore::default();

        // 1. Repeated polling with the SAME evidence key must NOT inflate evidenceCount or confidence
        store.learn_inferred_with_key(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "",
            "",
            "",
            "proj-a:s1:auto_resume|proj-a:s2:escalate_attention|proj-a:s3:auto_resume",
            1000,
        );
        assert_eq!(store.entries.len(), 1);
        assert_eq!(store.entries[0].evidence_count, 1);
        let conf_1 = store.entries[0].confidence;

        // Poll again with the exact same case
        store.learn_inferred_with_key(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "",
            "",
            "",
            "proj-a:s1:auto_resume|proj-a:s2:escalate_attention|proj-a:s3:auto_resume",
            1030,
        );
        assert_eq!(store.entries[0].evidence_count, 1);
        assert!((store.entries[0].confidence - conf_1).abs() < f64::EPSILON);

        // Verify persisted JSON does NOT contain raw project/session identifiers
        store.save(&home).expect("save");
        let raw_json = fs::read_to_string(ChiaKarteStore::file_path(&home)).expect("read");
        assert!(!raw_json.contains("proj-a"));
        assert!(!raw_json.contains("s1"));

        // 2. Deleting the entry suppresses resurrection by the same evidence even across restart
        let id = store.entries[0].id.clone();
        assert!(store.delete_entry(&id, 1100));
        store.save(&home).expect("save after delete");

        let mut reloaded = ChiaKarteStore::load(&home);
        reloaded.learn_inferred_with_key(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "",
            "",
            "",
            "proj-a:s1:auto_resume|proj-a:s2:escalate_attention|proj-a:s3:auto_resume",
            1130,
        );
        assert!(reloaded.entries.is_empty(), "deleted entry must not resurrect on same evidence");

        // 3. Bot's own retry-free completion must NOT assert user Strength ("verification_first")
        let clean_task = crate::chia_bots::ChiaBotTask {
            id: "chiabot-task-1".to_string(),
            plan_id: String::new(),
            bot_id: "chiabot-1".to_string(),
            project_id: "p1".to_string(),
            session_id: "s1".to_string(),
            role: crate::chia_bots::ChiaBotRole::Qa,
            objective: "検証".to_string(),
            depends_on: Vec::new(),
            status: "completed".to_string(),
            retry_count: 0,
            required_permission: crate::projects::ResidentPermission::Observe,
            agent_override: None,
            execution_session_id: None,
            execution_pid: None,
            worktree_path: None,
            branch: None,
            commit_sha: None,
            turn_seq: None,
            started_at_epoch: None,
            result_summary: Some("ok".to_string()),
            error_message: None,
            paused_by_global: false,
            updated_at_epoch: 1200,
        };
        reloaded.learn_from_real_outcomes(&[clean_task], 0, 1200);
        assert!(!reloaded
            .entries
            .iter()
            .any(|e| e.category == KarteCategory::Strength && e.topic == "verification_first"));

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn test_karte_blocks_fictional_names_affiliations_and_identifiers_from_disk_and_llm() {
        let repo = make_temp_dir("karte-fictional-pii");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state.chiasma_home_dir();

        // 1. Fictional names, affiliations, and identifiers WITHOUT forbidden keywords must be rejected
        let fictional_inputs = [
            ("small_pr", "佐藤健太 AcmeLab team-alpha", "分割維持を支援"),
            ("small_pr", "小さなPRに分割して進める習慣", "田中太郎はFoo社向けに進行"),
            ("custom_fictional_topic", "小さなPRに分割して進める習慣", "分割維持を支援"),
            ("parallel_task_load", "Alice Smith works at Contoso", "終わりかけの作業を優先して完了させながら進める"),
        ];
        for (topic, obs, guide) in fictional_inputs {
            let body = JsonObjectBuilder::new()
                .str("category", "good_habit")
                .str("topic", topic)
                .str("observation", obs)
                .str("evidenceSummary", "佐藤健太 AcmeLab team-alpha の記録")
                .str("guidanceStrategy", guide)
                .build_string();
            let resp = LocalBridgeServer::route_request(&state, "POST", "/api/chia/karte/entry", &body);
            let parsed = JsonValue::parse(&resp).expect("json");
            assert_eq!(
                parsed.get("status").and_then(JsonValue::as_str),
                Some("error"),
                "must reject unallowlisted fictional input: {topic} / {obs} / {guide}"
            );
        }

        // 2. Valid canonical entry succeeds, and correction with fictional names is rejected
        let ok_body = JsonObjectBuilder::new()
            .str("category", "good_habit")
            .str("topic", "small_pr")
            .str("observation", "小さなPRに分割して進める習慣")
            .str("evidenceSummary", "鈴木一郎 BarCorp の観察")
            .str("guidanceStrategy", "小単位での分割維持を支援する")
            .build_string();
        let ok_resp =
            LocalBridgeServer::route_request(&state, "POST", "/api/chia/karte/entry", &ok_body);
        let ok_json = JsonValue::parse(&ok_resp).expect("ok json");
        assert_eq!(ok_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        let entry_id = ok_json
            .pointer("/entry/id")
            .and_then(JsonValue::as_str)
            .expect("id")
            .to_string();

        let bad_corr = JsonObjectBuilder::new()
            .str("id", &entry_id)
            .str("observation", "高橋美咲 BazInc 担当")
            .build_string();
        let bad_corr_resp =
            LocalBridgeServer::route_request(&state, "POST", "/api/chia/karte/correct", &bad_corr);
        assert_eq!(
            JsonValue::parse(&bad_corr_resp)
                .expect("corr err")
                .get("status")
                .and_then(JsonValue::as_str),
            Some("error")
        );

        let raw_disk = fs::read_to_string(ChiaKarteStore::file_path(&chiasma_home)).expect("disk");
        for forbidden in [
            "佐藤健太",
            "AcmeLab",
            "team-alpha",
            "田中太郎",
            "Foo社",
            "Alice Smith",
            "Contoso",
            "鈴木一郎",
            "BarCorp",
            "高橋美咲",
            "BazInc",
            "custom_fictional_topic",
        ] {
            assert!(
                !raw_disk.contains(forbidden),
                "chia-karte.json must not contain {forbidden}"
            );
        }

        // 3. Even if an in-memory/legacy entry has raw fictional text, abstracted_guidance_for_llm
        //    never emits raw topic or raw guidanceStrategy, and delete_entry hashes unknown topics.
        let mut tampered = ChiaKarteStore::default();
        tampered.entries.push(KarteEntry {
            id: "legacy-1".to_string(),
            category: KarteCategory::WorkPreference,
            topic: "fictional_topic_AcmeLab".to_string(),
            observation: "佐藤健太の癖".to_string(),
            evidence_summary: "Foo社".to_string(),
            guidance_strategy: "佐藤健太 AcmeLab 向けに調整".to_string(),
            source: KarteSource::ExplicitUser,
            confidence: 0.95,
            evidence_count: 1,
            counter_evidence_count: 0,
            last_counter_evidence_summary: None,
            last_evidence_key: None,
            user_corrected: false,
            created_at_epoch: 100,
            updated_at_epoch: 100,
        });
        assert!(tampered.abstracted_guidance_for_llm(5).is_empty());
        assert!(tampered.active_efficiency_hint().is_none());
        assert!(tampered.delete_entry("legacy-1", 200));
        assert!(tampered
            .suppressed_topics
            .iter()
            .all(|s| !s.topic.contains("AcmeLab")));

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_karte_contract_allows_substantive_correction_for_all_traits() {
        let mut store = ChiaKarteStore::default();
        let json_str = store.build_json();
        let parsed = JsonValue::parse(&json_str).expect("karte contract json");
        let categories = parsed
            .get("allowedCategories")
            .and_then(JsonValue::as_array)
            .expect("allowedCategories");
        assert_eq!(categories.len(), 6);
        let traits = parsed
            .get("allowedTraits")
            .and_then(JsonValue::as_array)
            .expect("allowedTraits");
        assert_eq!(traits.len(), CANONICAL_TRAITS.len());
        for t in traits {
            let obs = t
                .get("allowedObservations")
                .and_then(JsonValue::as_array)
                .expect("obs");
            let guides = t
                .get("allowedGuidanceStrategies")
                .and_then(JsonValue::as_array)
                .expect("guides");
            assert!(obs.len() >= 2, "each trait must offer >= 2 allowedObservations");
            assert!(guides.len() >= 2, "each trait must offer >= 2 allowedGuidanceStrategies");
        }

        let entry = store
            .upsert_explicit_entry(
                KarteCategory::GoodHabit,
                "steady_completion",
                "完了間近の作業を滞りなく収束させる傾向",
                "",
                "",
                100,
            )
            .expect("upsert");
        let corrected = store
            .correct_entry(
                &entry.id,
                Some(KarteCategory::ImprovableHabit),
                Some("完了間近の作業は状況により収束に時間を要する傾向"),
                Some("完了間近の作業を優先して区切りをつける"),
                None,
                200,
            )
            .expect("correct");
        assert_eq!(corrected.category, KarteCategory::ImprovableHabit);
        assert_eq!(corrected.observation, "完了間近の作業は状況により収束に時間を要する傾向");
        assert_eq!(corrected.guidance_strategy, "完了間近の作業を優先して区切りをつける");
        assert!(corrected.user_corrected);
    }
}
