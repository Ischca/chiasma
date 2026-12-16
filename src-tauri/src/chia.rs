//! Built-in single Chia cross-project orchestrator & decision foundation.
//!
//! Chia evaluates all permitted (enabled, non-archived) projects across Chiasma
//! without requiring user-created bots or role configuration. It scores work by
//! progress, stall/interruption, dependencies, and near-completion, decides the
//! next action with transparent rationale, and persists state & history.

use crate::atomic_write_string;
use crate::projects::{ProjectRecord, ResidentPermission};
use crate::resident_agent::{ResidentAttentionItem, ResidentProjectPersisted};
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const CHIA_STATE_FILE: &str = "chia-state.json";
const MAX_HISTORY_ENTRIES: usize = 50;
const MAX_CANDIDATES_IN_STATUS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChiaLifecycleState {
    Disabled,
    Paused,
    Idle,
    Monitoring,
    Acting,
    WaitingHuman,
}

impl ChiaLifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Paused => "paused",
            Self::Idle => "idle",
            Self::Monitoring => "monitoring",
            Self::Acting => "acting",
            Self::WaitingHuman => "waiting_human",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "paused" => Self::Paused,
            "idle" => Self::Idle,
            "monitoring" => Self::Monitoring,
            "acting" => Self::Acting,
            "waiting_human" => Self::WaitingHuman,
            _ => Self::Disabled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChiaActionKind {
    AutoFixPr,
    AutoResume,
    ConfirmNearCompletion,
    EscalateAttention,
    Monitor,
    None,
}

impl ChiaActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoFixPr => "auto_fix_pr",
            Self::AutoResume => "auto_resume",
            Self::ConfirmNearCompletion => "confirm_near_completion",
            Self::EscalateAttention => "escalate_attention",
            Self::Monitor => "monitor",
            Self::None => "none",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "auto_fix_pr" => Self::AutoFixPr,
            "auto_resume" => Self::AutoResume,
            "confirm_near_completion" => Self::ConfirmNearCompletion,
            "escalate_attention" => Self::EscalateAttention,
            "monitor" => Self::Monitor,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChiaPriorityFactors {
    pub progress_score: u64,
    pub stall_score: u64,
    pub dependency_score: u64,
    pub near_completion_score: u64,
    pub total_score: u64,
}

impl ChiaPriorityFactors {
    pub fn to_json_value(&self) -> JsonValue {
        JsonObjectBuilder::new()
            .num_u64("progressScore", self.progress_score)
            .num_u64("stallScore", self.stall_score)
            .num_u64("dependencyScore", self.dependency_score)
            .num_u64("nearCompletionScore", self.near_completion_score)
            .num_u64("totalScore", self.total_score)
            .build()
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        Self {
            progress_score: v.get("progressScore").and_then(JsonValue::as_u64).unwrap_or(0),
            stall_score: v.get("stallScore").and_then(JsonValue::as_u64).unwrap_or(0),
            dependency_score: v
                .get("dependencyScore")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            near_completion_score: v
                .get("nearCompletionScore")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            total_score: v.get("totalScore").and_then(JsonValue::as_u64).unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChiaCandidate {
    pub project_id: String,
    pub project_name: String,
    pub session_id: String,
    pub kind: String,
    pub epic_id: Option<String>,
    pub epic_name: Option<String>,
    pub title: String,
    pub permission: String,
    pub action_kind: ChiaActionKind,
    pub executable_autonomously: bool,
    pub reason: String,
    pub factors: ChiaPriorityFactors,
    pub pr_number: Option<u64>,
    pub pr_url: Option<String>,
    pub stop_reason: String,
    pub waiting_ms: u64,
    pub blocked_work_count: u32,
}

impl ChiaCandidate {
    pub fn candidate_key(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.project_id,
            self.session_id,
            self.pr_number.unwrap_or(0),
            self.stop_reason
        )
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("candidateKey", &self.candidate_key())
            .str("projectId", &self.project_id)
            .str("projectName", &self.project_name)
            .str("sessionId", &self.session_id)
            .str("kind", &self.kind)
            .str("title", &self.title)
            .str("permission", &self.permission)
            .str("actionKind", self.action_kind.as_str())
            .bool_val("executableAutonomously", self.executable_autonomously)
            .str("reason", &self.reason)
            .val("factors", self.factors.to_json_value())
            .str("stopReason", &self.stop_reason)
            .num_u64("waitingMs", self.waiting_ms)
            .num_u64("blockedWorkCount", self.blocked_work_count as u64);
        if let Some(ref eid) = self.epic_id {
            b = b.str("epicId", eid);
        }
        if let Some(ref ename) = self.epic_name {
            b = b.str("epicName", ename);
        }
        if let Some(num) = self.pr_number {
            b = b.num_u64("prNumber", num);
        }
        if let Some(ref url) = self.pr_url {
            b = b.str("prUrl", url);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        let session_id = v.get("sessionId").and_then(JsonValue::as_str)?.to_string();
        Some(Self {
            project_id: project_id.clone(),
            project_name: v
                .get("projectName")
                .and_then(JsonValue::as_str)
                .unwrap_or(&project_id)
                .to_string(),
            session_id: session_id.clone(),
            kind: v
                .get("kind")
                .and_then(JsonValue::as_str)
                .unwrap_or("quick_session")
                .to_string(),
            epic_id: v
                .get("epicId")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            epic_name: v
                .get("epicName")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            title: v
                .get("title")
                .and_then(JsonValue::as_str)
                .unwrap_or(&session_id)
                .to_string(),
            permission: v
                .get("permission")
                .and_then(JsonValue::as_str)
                .unwrap_or("observe")
                .to_string(),
            action_kind: ChiaActionKind::parse(
                v.get("actionKind")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("none"),
            ),
            executable_autonomously: v
                .get("executableAutonomously")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            reason: v
                .get("reason")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            factors: v
                .get("factors")
                .map(ChiaPriorityFactors::from_json_value)
                .unwrap_or_default(),
            pr_number: v.get("prNumber").and_then(JsonValue::as_u64),
            pr_url: v
                .get("prUrl")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            stop_reason: v
                .get("stopReason")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            waiting_ms: v.get("waitingMs").and_then(JsonValue::as_u64).unwrap_or(0),
            blocked_work_count: v
                .get("blockedWorkCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ChiaDecision {
    pub evaluated_at_epoch: u64,
    pub state: ChiaLifecycleState,
    pub summary: String,
    pub top_candidate: Option<ChiaCandidate>,
    pub candidate_count: usize,
    pub permitted_project_count: usize,
}

impl Default for ChiaDecision {
    fn default() -> Self {
        Self {
            evaluated_at_epoch: 0,
            state: ChiaLifecycleState::Disabled,
            summary: "常駐監視が有効なプロジェクトがありません。".to_string(),
            top_candidate: None,
            candidate_count: 0,
            permitted_project_count: 0,
        }
    }
}

impl ChiaDecision {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .num_u64("evaluatedAtEpoch", self.evaluated_at_epoch)
            .str("state", self.state.as_str())
            .str("summary", &self.summary)
            .num_u64("candidateCount", self.candidate_count as u64)
            .num_u64("permittedProjectCount", self.permitted_project_count as u64);
        if let Some(ref top) = self.top_candidate {
            b = b.val("topCandidate", top.to_json_value());
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        Self {
            evaluated_at_epoch: v
                .get("evaluatedAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            state: ChiaLifecycleState::parse(
                v.get("state")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("disabled"),
            ),
            summary: v
                .get("summary")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            top_candidate: v
                .get("topCandidate")
                .and_then(ChiaCandidate::from_json_value),
            candidate_count: v
                .get("candidateCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as usize,
            permitted_project_count: v
                .get("permittedProjectCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as usize,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChiaHistoryEntry {
    pub id: String,
    pub timestamp_epoch: u64,
    pub event_type: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub session_id: Option<String>,
    pub action_kind: String,
    pub summary: String,
    pub reason: String,
    pub outcome: String,
}

impl ChiaHistoryEntry {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .num_u64("timestampEpoch", self.timestamp_epoch)
            .str("eventType", &self.event_type)
            .str("actionKind", &self.action_kind)
            .str("summary", &self.summary)
            .str("reason", &self.reason)
            .str("outcome", &self.outcome);
        if let Some(ref pid) = self.project_id {
            b = b.str("projectId", pid);
        }
        if let Some(ref pname) = self.project_name {
            b = b.str("projectName", pname);
        }
        if let Some(ref sid) = self.session_id {
            b = b.str("sessionId", sid);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        Some(Self {
            id,
            timestamp_epoch: v
                .get("timestampEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            event_type: v
                .get("eventType")
                .and_then(JsonValue::as_str)
                .unwrap_or("decision")
                .to_string(),
            project_id: v
                .get("projectId")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            project_name: v
                .get("projectName")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            session_id: v
                .get("sessionId")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            action_kind: v
                .get("actionKind")
                .and_then(JsonValue::as_str)
                .unwrap_or("none")
                .to_string(),
            summary: v
                .get("summary")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            reason: v
                .get("reason")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            outcome: v
                .get("outcome")
                .and_then(JsonValue::as_str)
                .unwrap_or("ok")
                .to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaAppearanceConfig {
    pub base_shape: String,
    pub bg_color: String,
    pub outfit: String,
    pub accessory: String,
}

impl Default for ChiaAppearanceConfig {
    fn default() -> Self {
        Self {
            base_shape: "prism".to_string(),
            bg_color: "indigo".to_string(),
            outfit: "collar".to_string(),
            accessory: "antenna".to_string(),
        }
    }
}

impl ChiaAppearanceConfig {
    pub fn to_json_value(&self) -> JsonValue {
        JsonObjectBuilder::new()
            .str("baseShape", &self.base_shape)
            .str("bgColor", &self.bg_color)
            .str("outfit", &self.outfit)
            .str("accessory", &self.accessory)
            .build()
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        let def = Self::default();
        let base_shape = v
            .get("baseShape")
            .and_then(JsonValue::as_str)
            .filter(|s| matches!(*s, "prism" | "sprout" | "cloud" | "star"))
            .unwrap_or(&def.base_shape)
            .to_string();
        let bg_color = v
            .get("bgColor")
            .and_then(JsonValue::as_str)
            .filter(|s| matches!(*s, "indigo" | "mint" | "peach" | "sky" | "lavender" | "amber"))
            .unwrap_or(&def.bg_color)
            .to_string();
        let outfit = v
            .get("outfit")
            .and_then(JsonValue::as_str)
            .filter(|s| matches!(*s, "collar" | "hoodie" | "cape" | "vest" | "scarf"))
            .unwrap_or(&def.outfit)
            .to_string();
        let accessory = v
            .get("accessory")
            .and_then(JsonValue::as_str)
            .filter(|s| {
                matches!(
                    *s,
                    "none" | "antenna" | "glasses" | "headphones" | "beret" | "magnifier" | "wrench" | "clipboard" | "crown"
                )
            })
            .unwrap_or(&def.accessory)
            .to_string();
        Self {
            base_shape,
            bg_color,
            outfit,
            accessory,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChiaActiveRunSummary {
    pub project_id: String,
    pub project_name: String,
    pub session_id: String,
    pub action_kind: String,
    pub summary: String,
    pub status: String,
    pub started_at_epoch: u64,
}

impl ChiaActiveRunSummary {
    pub fn to_json_value(&self) -> JsonValue {
        JsonObjectBuilder::new()
            .str("projectId", &self.project_id)
            .str("projectName", &self.project_name)
            .str("sessionId", &self.session_id)
            .str("actionKind", &self.action_kind)
            .str("summary", &self.summary)
            .str("status", &self.status)
            .num_u64("startedAtEpoch", self.started_at_epoch)
            .build()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaActiveDelegation {
    pub id: u64,
    pub project_id: String,
    pub project_name: Option<String>,
    pub session_id: String,
    pub title: Option<String>,
    pub rationale: Option<String>,
    pub work_summary: String,
}

struct ActivityTargetResolved {
    project_id: Option<String>,
    project_name: Option<String>,
    session_id: Option<String>,
    title: Option<String>,
    rationale: Option<String>,
    work_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaLlmErrorInfo {
    pub code: String,
    pub kind_label: String,
    pub provider: String,
    pub provider_label: String,
    pub account_id: String,
    pub model_id: String,
    pub reason: String,
    pub recovery_action: String,
    pub auth_required: bool,
    pub occurred_at_epoch: u64,
    pub source: String,
    pub target_project_id: Option<String>,
    pub target_project_name: Option<String>,
    pub target_session_id: Option<String>,
    pub target_title: Option<String>,
}

impl ChiaLlmErrorInfo {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("code", &self.code)
            .str("kindLabel", &self.kind_label)
            .str("provider", &self.provider)
            .str("providerLabel", &self.provider_label)
            .str("accountId", &self.account_id)
            .str("modelId", &self.model_id)
            .str("reason", &self.reason)
            .str("recoveryAction", &self.recovery_action)
            .bool_val("authRequired", self.auth_required)
            .num_u64("occurredAtEpoch", self.occurred_at_epoch);
        if !self.source.is_empty() {
            b = b.str("source", &self.source);
        }
        for (k, val) in [
            ("targetProjectId", self.target_project_id.as_deref()),
            ("targetProjectName", self.target_project_name.as_deref()),
            ("targetSessionId", self.target_session_id.as_deref()),
            ("targetTitle", self.target_title.as_deref()),
        ] {
            if let Some(s) = val.filter(|v| !v.is_empty()) {
                b = b.str(k, s);
            }
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let code = v.get("code").and_then(JsonValue::as_str)?.trim().to_string();
        if code.is_empty() {
            return None;
        }
        let opt_str = |key: &str| {
            v.get(key)
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };
        Some(Self {
            code,
            kind_label: v
                .get("kindLabel")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            provider: v
                .get("provider")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            provider_label: v
                .get("providerLabel")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            account_id: v
                .get("accountId")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            model_id: v
                .get("modelId")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            reason: v
                .get("reason")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            recovery_action: v
                .get("recoveryAction")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            auth_required: v
                .get("authRequired")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            occurred_at_epoch: v
                .get("occurredAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            source: v
                .get("source")
                .and_then(JsonValue::as_str)
                .unwrap_or("evaluation")
                .to_string(),
            target_project_id: opt_str("targetProjectId"),
            target_project_name: opt_str("targetProjectName"),
            target_session_id: opt_str("targetSessionId"),
            target_title: opt_str("targetTitle"),
        })
    }
}

struct LatestOutcomeInfo {
    summary: String,
    reason: String,
    outcome: String,
    timestamp_epoch: u64,
    project_id: Option<String>,
    project_name: Option<String>,
    session_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ChiaCoordinator {
    pub decision: ChiaDecision,
    pub candidates: Vec<ChiaCandidate>,
    pub history: Vec<ChiaHistoryEntry>,
    pub karte: crate::chia_karte::ChiaKarteStore,
    pub bots: crate::chia_bots::ChiaBotPool,
    pub growth: crate::chia_growth::ChiaGrowthStore,
    pub appearance: ChiaAppearanceConfig,
    pub next_seq: u64,
    pub last_recorded_signature: Option<String>,
    pub last_llm_fingerprint: Option<String>,
    pub last_llm_error: Option<ChiaLlmErrorInfo>,
    pub integrated_session_keys: HashSet<String>,
    pub active_prompt_episodes: BTreeMap<String, u64>,
    pub next_prompt_episode_seq: u64,
    pub recorded_history_keys: Vec<String>,
}

impl ChiaCoordinator {
    pub fn file_path(chiasma_home: &Path) -> PathBuf {
        chiasma_home.join(CHIA_STATE_FILE)
    }

    pub fn load(chiasma_home: &Path) -> Self {
        let karte = crate::chia_karte::ChiaKarteStore::load(chiasma_home);
        let bots = crate::chia_bots::ChiaBotPool::load(chiasma_home);
        let growth = crate::chia_growth::ChiaGrowthStore::load(chiasma_home);
        let path = Self::file_path(chiasma_home);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self {
                karte,
                bots,
                growth,
                ..Default::default()
            };
        };
        let Ok(v) = JsonValue::parse(&raw) else {
            return Self {
                karte,
                bots,
                growth,
                ..Default::default()
            };
        };
        let decision = v
            .get("decision")
            .map(ChiaDecision::from_json_value)
            .unwrap_or_default();
        let candidates = v
            .get("candidates")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ChiaCandidate::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        let history = v
            .get("history")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ChiaHistoryEntry::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        let appearance = v
            .get("appearance")
            .map(ChiaAppearanceConfig::from_json_value)
            .unwrap_or_default();
        let next_seq = v.get("nextSeq").and_then(JsonValue::as_u64).unwrap_or(0);
        let last_recorded_signature = v
            .get("lastRecordedSignature")
            .and_then(JsonValue::as_str)
            .map(ToString::to_string);
        let last_llm_error = v
            .get("lastLlmError")
            .and_then(ChiaLlmErrorInfo::from_json_value);
        let integrated_session_keys = v
            .get("integratedPlanKeys")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let next_prompt_episode_seq = v
            .get("nextPromptEpisodeSeq")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let active_prompt_episodes = v
            .get("activePromptEpisodes")
            .and_then(JsonValue::as_object)
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, val)| val.as_u64().map(|seq| (k.clone(), seq)))
                    .collect()
            })
            .unwrap_or_default();
        let recorded_history_keys = v
            .get("recordedHistoryKeys")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            decision,
            candidates,
            history,
            karte,
            bots,
            growth,
            appearance,
            next_seq,
            last_recorded_signature,
            last_llm_fingerprint: None,
            last_llm_error,
            integrated_session_keys,
            active_prompt_episodes,
            next_prompt_episode_seq,
            recorded_history_keys,
        }
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        self.karte.save(chiasma_home)?;
        self.bots.save(chiasma_home)?;
        self.growth.save(chiasma_home)?;
        let candidates_arr = self
            .candidates
            .iter()
            .take(MAX_CANDIDATES_IN_STATUS)
            .map(ChiaCandidate::to_json_value)
            .collect();
        let history_arr = self
            .history
            .iter()
            .map(ChiaHistoryEntry::to_json_value)
            .collect();
        let integrated_arr: Vec<JsonValue> = self
            .integrated_session_keys
            .iter()
            .map(|k| JsonValue::Str(k.clone()))
            .collect();
        let recorded_history_arr: Vec<JsonValue> = self
            .recorded_history_keys
            .iter()
            .map(|k| JsonValue::Str(k.clone()))
            .collect();
        let mut episodes_builder = JsonObjectBuilder::new();
        for (k, seq) in &self.active_prompt_episodes {
            episodes_builder = episodes_builder.num_u64(k, *seq);
        }
        let mut b = JsonObjectBuilder::new()
            .num_u64("schemaVersion", 1)
            .num_u64("nextSeq", self.next_seq)
            .num_u64("nextPromptEpisodeSeq", self.next_prompt_episode_seq)
            .val("activePromptEpisodes", episodes_builder.build())
            .val("appearance", self.appearance.to_json_value())
            .val("decision", self.decision.to_json_value())
            .val("candidates", JsonValue::Array(candidates_arr))
            .val("history", JsonValue::Array(history_arr))
            .val("integratedPlanKeys", JsonValue::Array(integrated_arr))
            .val("recordedHistoryKeys", JsonValue::Array(recorded_history_arr));
        if let Some(ref sig) = self.last_recorded_signature {
            b = b.str("lastRecordedSignature", sig);
        }
        if let Some(ref err) = self.last_llm_error {
            b = b.val("lastLlmError", err.to_json_value());
        }
        atomic_write_string(&Self::file_path(chiasma_home), &b.build_string())
            .map_err(|e| format!("chia-state.json 保存エラー: {e}"))
    }

    pub fn push_history(
        &mut self,
        timestamp_epoch: u64,
        event_type: &str,
        project_id: Option<&str>,
        project_name: Option<&str>,
        session_id: Option<&str>,
        action_kind: &str,
        summary: &str,
        reason: &str,
        outcome: &str,
    ) {
        self.next_seq += 1;
        let entry = ChiaHistoryEntry {
            id: format!("chia-{}-{}", timestamp_epoch, self.next_seq),
            timestamp_epoch,
            event_type: event_type.to_string(),
            project_id: project_id.map(ToString::to_string),
            project_name: project_name.map(ToString::to_string),
            session_id: session_id.map(ToString::to_string),
            action_kind: action_kind.to_string(),
            summary: summary.to_string(),
            reason: reason.to_string(),
            outcome: outcome.to_string(),
        };
        self.history.insert(0, entry);
        if self.history.len() > MAX_HISTORY_ENTRIES {
            self.history.truncate(MAX_HISTORY_ENTRIES);
        }
    }

    pub fn record_pause_change(&mut self, paused: bool, now_epoch: u64) {
        if paused {
            self.bots.pause_all_running(now_epoch);
            self.decision.state = ChiaLifecycleState::Paused;
            self.decision.summary = "Chia は手動で一時停止中です。".to_string();
            self.push_history(
                now_epoch,
                "paused",
                None,
                None,
                None,
                "none",
                "Chia を一時停止しました",
                "ユーザーによる一時停止操作",
                "paused",
            );
        } else {
            self.bots.resume_globally_paused(now_epoch);
            self.push_history(
                now_epoch,
                "resumed",
                None,
                None,
                None,
                "none",
                "Chia の監視を再開しました",
                "ユーザーによる再開操作",
                "ok",
            );
        }
    }

    pub fn collect_llm_evaluation_snapshot(
        &mut self,
        projects: &[ProjectRecord],
        runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
        attention_by_project: &BTreeMap<String, Vec<ResidentAttentionItem>>,
        in_flight_projects: &HashSet<String>,
        real_harness_lesson_count: usize,
        global_paused: bool,
        now_epoch: u64,
    ) -> Option<(String, Vec<ChiaCandidate>)> {
        if global_paused {
            for c in &mut self.candidates {
                c.executable_autonomously = false;
            }
            self.decision.state = ChiaLifecycleState::Paused;
            self.decision.evaluated_at_epoch = now_epoch;
            return None;
        }
        let permitted: Vec<&ProjectRecord> = projects
            .iter()
            .filter(|p| !p.archived && p.resident_agent.enabled)
            .collect();
        if permitted.is_empty() {
            self.candidates.clear();
            self.decision = ChiaDecision {
                evaluated_at_epoch: now_epoch,
                state: ChiaLifecycleState::Disabled,
                summary: "常駐監視が有効なプロジェクトがありません。".to_string(),
                top_candidate: None,
                candidate_count: 0,
                permitted_project_count: 0,
            };
            self.last_llm_fingerprint = None;
            return None;
        }
        let mut candidates = Vec::new();
        for proj in &permitted {
            let rt = runtime_projects.get(&proj.id);
            let items = attention_by_project
                .get(&proj.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            for item in items {
                candidates.push(score_attention_candidate(proj, item, rt));
            }
            if items.is_empty() {
                if let Some(proj_candidate) = score_project_momentum_candidate(proj, rt) {
                    candidates.push(proj_candidate);
                }
            }
        }
        if candidates.is_empty() {
            if !global_paused {
                self.record_human_prompt_episodes(&[]);
            }
            let state = determine_lifecycle_state(
                global_paused,
                &permitted,
                runtime_projects,
                in_flight_projects,
                &candidates,
            );
            let summary = build_decision_summary(state, &permitted, &candidates, runtime_projects);
            self.candidates.clear();
            self.decision = ChiaDecision {
                evaluated_at_epoch: now_epoch,
                state,
                summary,
                top_candidate: None,
                candidate_count: 0,
                permitted_project_count: permitted.len(),
            };
            self.last_llm_fingerprint = None;
            return None;
        }
        if !global_paused {
            observe_karte_from_evaluation(&mut self.karte, &candidates, now_epoch);
            self.apply_growth_and_boost(&mut candidates, real_harness_lesson_count, now_epoch);
        }
        let mut parts: Vec<String> = candidates
            .iter()
            .map(|c| {
                format!(
                    "{}:{}:{}:{}:{}:{}:{}",
                    c.project_id,
                    c.session_id,
                    c.kind,
                    c.stop_reason,
                    c.permission,
                    c.pr_number.unwrap_or(0),
                    c.waiting_ms / 60_000
                )
            })
            .collect();
        parts.sort();
        let active_policies = self.growth.policies.iter().filter(|p| p.active).count();
        let fp = format!(
            "paused={}|karte={}|wait={}|pol={}|{}",
            global_paused,
            self.karte.updated_at_epoch,
            self.growth.metrics.max_wait_ms / 60_000,
            active_policies,
            parts.join(";")
        );
        Some((fp, candidates))
    }

    #[expect(clippy::too_many_arguments, reason = "LLM評価結果・実績成長・安全検証文脈を受け取るため")]
    pub fn apply_llm_evaluation(
        &mut self,
        raw_llm_output: &str,
        projects: &[ProjectRecord],
        runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
        in_flight_projects: &HashSet<String>,
        mut candidates: Vec<ChiaCandidate>,
        fp: String,
        real_harness_lesson_count: usize,
        global_paused: bool,
        now_epoch: u64,
    ) -> Result<(), String> {
        let json = extract_json_object_from_text(raw_llm_output)
            .ok_or_else(|| "Chia 評価の構造化 JSON を抽出できませんでした".to_string())?;
        let summary = json
            .get("summary")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Chia 評価に summary が含まれていません".to_string())?
            .to_string();
        let selected_key = json
            .get("selectedCandidateKey")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let selected_sid = json
            .get("selectedSessionId")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Chia 評価に selectedSessionId が含まれていません".to_string())?;
        let action_str = json
            .get("actionKind")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .ok_or_else(|| "Chia 評価に actionKind が含まれていません".to_string())?;
        let action_kind = parse_action_kind(action_str)
            .ok_or_else(|| "Chia 評価に不正な actionKind が指定されました".to_string())?;
        let reason = json
            .get("reason")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Chia 評価に reason が含まれていません".to_string())?
            .to_string();

        for c in &mut candidates {
            c.executable_autonomously = false;
        }
        let selected_idx = resolve_candidate_index(&candidates, selected_key, selected_sid)?;
        let chosen_key = candidates[selected_idx].candidate_key();
        validate_action_for_candidate(&candidates[selected_idx], action_kind)?;

        let explicit_actions =
            parse_explicit_actions(&json, &candidates, &chosen_key, action_kind)?;
        apply_candidate_order_and_actions(
            &mut candidates,
            &json,
            selected_idx,
            &chosen_key,
            action_kind,
            &reason,
            &explicit_actions,
        );

        if !global_paused {
            self.record_human_prompt_episodes(&candidates);
            observe_karte_from_evaluation(&mut self.karte, &candidates, now_epoch);
            self.apply_growth_and_boost_inner(
                &mut candidates,
                real_harness_lesson_count,
                now_epoch,
                false,
            );
        }

        let permitted: Vec<&ProjectRecord> = projects
            .iter()
            .filter(|p| !p.archived && p.resident_agent.enabled)
            .collect();
        let top = candidates.first().cloned();
        let state = determine_lifecycle_state(
            global_paused,
            &permitted,
            runtime_projects,
            in_flight_projects,
            &candidates,
        );
        self.decision = ChiaDecision {
            evaluated_at_epoch: now_epoch,
            state,
            summary: summary.clone(),
            top_candidate: top.clone(),
            candidate_count: candidates.len(),
            permitted_project_count: permitted.len(),
        };
        self.candidates = candidates;
        self.last_llm_fingerprint = Some(fp);
        self.last_llm_error = None;

        let sig = format!(
            "{}:{}:{}:{}",
            state.as_str(),
            top.as_ref().map(|c| c.project_id.as_str()).unwrap_or(""),
            top.as_ref().map(|c| c.session_id.as_str()).unwrap_or(""),
            top.as_ref().map(|c| c.action_kind.as_str()).unwrap_or("")
        );
        if !global_paused && self.last_recorded_signature.as_deref() != Some(sig.as_str()) {
            self.last_recorded_signature = Some(sig);
            if let Some(ref c) = top {
                let outcome = if c.executable_autonomously {
                    "planned"
                } else {
                    "waiting_human"
                };
                self.push_history(
                    now_epoch,
                    "decision",
                    Some(&c.project_id),
                    Some(&c.project_name),
                    Some(&c.session_id),
                    c.action_kind.as_str(),
                    &summary,
                    &reason,
                    outcome,
                );
            }
        }
        Ok(())
    }

    pub fn apply_llm_evaluation_failure(
        &mut self,
        projects: &[ProjectRecord],
        candidates: Vec<ChiaCandidate>,
        err: &str,
        global_paused: bool,
        now_epoch: u64,
    ) {
        let info = ChiaLlmErrorInfo {
            code: "exit_failure".to_string(),
            kind_label: "CLI 推論エラー".to_string(),
            provider: String::new(),
            provider_label: String::new(),
            account_id: String::new(),
            model_id: String::new(),
            reason: err.to_string(),
            recovery_action: "プロバイダー状態または Chia 設定を確認して「再試行」してください"
                .to_string(),
            auth_required: false,
            occurred_at_epoch: now_epoch,
            source: "evaluation".to_string(),
            target_project_id: None,
            target_project_name: None,
            target_session_id: None,
            target_title: None,
        };
        self.apply_llm_evaluation_failure_with_info(
            projects,
            candidates,
            info,
            global_paused,
            now_epoch,
        );
    }

    pub fn format_llm_error_summary(info: &ChiaLlmErrorInfo) -> String {
        if info.auth_required && !info.provider_label.is_empty() {
            format!(
                "{} の{}のため認証待ち ({})",
                info.provider_label, info.kind_label, info.code
            )
        } else if !info.provider_label.is_empty() {
            format!(
                "{} の{}のため自動判断を保留中 ({})",
                info.provider_label, info.kind_label, info.code
            )
        } else {
            format!("LLM 推論失敗のため自動判断を保留中 ({})", info.reason)
        }
    }

    pub fn format_llm_error_reason(info: &ChiaLlmErrorInfo) -> String {
        if info.recovery_action.is_empty() {
            format!(
                "Chia の LLM 推論に失敗したためルール判定での自動実行を保留しました: {}",
                info.reason
            )
        } else {
            format!("{}（復旧: {}）", info.reason, info.recovery_action)
        }
    }

    fn is_duplicate_llm_error(&self, info: &ChiaLlmErrorInfo, event_type: &str) -> bool {
        self.last_llm_error.as_ref().is_some_and(|prev| {
            prev.code == info.code
                && prev.provider == info.provider
                && prev.account_id == info.account_id
                && prev.model_id == info.model_id
        }) && self
            .history
            .first()
            .is_some_and(|h| h.event_type == event_type)
    }

    #[expect(clippy::too_many_arguments, reason = "共通のLLM失敗記録・重複抑止・状態遷移を行うため")]
    pub fn record_llm_error_transition(
        &mut self,
        mut info: ChiaLlmErrorInfo,
        event_type: &str,
        project_id: Option<&str>,
        project_name: Option<&str>,
        session_id: Option<&str>,
        action_kind: &str,
        global_paused: bool,
        now_epoch: u64,
    ) {
        for c in &mut self.candidates {
            c.executable_autonomously = false;
            c.action_kind = ChiaActionKind::EscalateAttention;
        }
        if let Some(ref mut top) = self.decision.top_candidate {
            top.executable_autonomously = false;
            top.action_kind = ChiaActionKind::EscalateAttention;
        }
        if info.source.is_empty() {
            info.source = match event_type {
                "delegation_failed" => "delegation",
                "synthesis_failed" => "synthesis",
                _ => "evaluation",
            }
            .to_string();
        }
        if info.target_project_id.is_none() {
            info.target_project_id = project_id.filter(|s| !s.is_empty()).map(ToString::to_string);
        }
        if info.target_project_name.is_none() {
            info.target_project_name = project_name
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .or_else(|| {
                    info.target_project_id
                        .as_deref()
                        .and_then(|id| self.resolve_project_name_for_id(id))
                });
        }
        if info.target_session_id.is_none() {
            info.target_session_id = session_id.filter(|s| !s.is_empty()).map(ToString::to_string);
        }
        if info.target_title.is_none() {
            if let (Some(pid), Some(sid)) = (
                info.target_project_id.as_deref(),
                info.target_session_id.as_deref(),
            ) {
                info.target_title = self
                    .candidates
                    .iter()
                    .find(|c| c.project_id == pid && c.session_id == sid)
                    .map(|c| c.title.clone());
            }
        }
        let summary = Self::format_llm_error_summary(&info);
        let reason = Self::format_llm_error_reason(&info);
        let is_dup = self.is_duplicate_llm_error(&info, event_type);
        self.decision.evaluated_at_epoch = now_epoch;
        self.decision.state = if global_paused {
            ChiaLifecycleState::Paused
        } else {
            ChiaLifecycleState::WaitingHuman
        };
        self.decision.summary = summary.clone();
        self.last_llm_fingerprint = None;
        self.last_recorded_signature = None;
        self.last_llm_error = Some(info);
        if !is_dup {
            self.push_history(
                now_epoch,
                event_type,
                project_id,
                project_name,
                session_id,
                action_kind,
                &summary,
                &reason,
                "failed",
            );
        }
    }

    pub fn apply_llm_evaluation_failure_with_info(
        &mut self,
        projects: &[ProjectRecord],
        mut candidates: Vec<ChiaCandidate>,
        info: ChiaLlmErrorInfo,
        global_paused: bool,
        now_epoch: u64,
    ) {
        let permitted_count = projects
            .iter()
            .filter(|p| !p.archived && p.resident_agent.enabled)
            .count();
        for c in &mut candidates {
            c.executable_autonomously = false;
            c.action_kind = ChiaActionKind::EscalateAttention;
        }
        if !global_paused {
            self.record_human_prompt_episodes(&candidates);
        }
        let reason = Self::format_llm_error_reason(&info);
        // 候補が1件だけのときのみ対象を特定でき、複数候補の評価失敗時は未選択の先頭候補へ帰属させない。
        let single_target = if candidates.len() == 1 {
            if let Some(only) = candidates.first_mut() {
                only.reason = reason;
            }
            candidates.first().cloned()
        } else {
            None
        };
        self.decision.top_candidate = single_target.clone();
        self.decision.candidate_count = candidates.len();
        self.decision.permitted_project_count = permitted_count;
        self.candidates = candidates;
        self.record_llm_error_transition(
            info,
            "evaluation_failed",
            single_target.as_ref().map(|c| c.project_id.as_str()),
            single_target.as_ref().map(|c| c.project_name.as_str()),
            single_target.as_ref().map(|c| c.session_id.as_str()),
            "escalate_attention",
            global_paused,
            now_epoch,
        );
    }

    pub fn evaluate_cross_project(
        &mut self,
        projects: &[ProjectRecord],
        runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
        attention_by_project: &BTreeMap<String, Vec<ResidentAttentionItem>>,
        in_flight_projects: &HashSet<String>,
        global_paused: bool,
        now_epoch: u64,
    ) {
        self.evaluate_cross_project_with_lessons(
            projects,
            runtime_projects,
            attention_by_project,
            in_flight_projects,
            0,
            global_paused,
            now_epoch,
        );
    }

    fn preserve_llm_error_candidates(
        &mut self,
        mut candidates: Vec<ChiaCandidate>,
        permitted_count: usize,
        global_paused: bool,
    ) {
        for c in &mut candidates {
            c.executable_autonomously = false;
            c.action_kind = ChiaActionKind::EscalateAttention;
        }
        self.decision.state = if global_paused {
            ChiaLifecycleState::Paused
        } else {
            ChiaLifecycleState::WaitingHuman
        };
        self.decision.candidate_count = candidates.len();
        self.decision.permitted_project_count = permitted_count;
        // 失敗元が特定済みのときのみ一致候補を top_candidate に残し、未特定時は None を維持する。
        self.decision.top_candidate = self.last_llm_error.as_ref().and_then(|err| {
            if err.target_project_id.is_none() && err.target_session_id.is_none() {
                return None;
            }
            candidates
                .iter()
                .find(|c| {
                    err.target_project_id
                        .as_deref()
                        .is_none_or(|pid| c.project_id == pid)
                        && err
                            .target_session_id
                            .as_deref()
                            .is_none_or(|sid| c.session_id == sid)
                })
                .cloned()
        });
        self.candidates = candidates;
    }

    #[expect(clippy::too_many_arguments, reason = "プロジェクト横断評価と実Harness²教訓件数を明示的に受け取るため")]
    pub fn evaluate_cross_project_with_lessons(
        &mut self,
        projects: &[ProjectRecord],
        runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
        attention_by_project: &BTreeMap<String, Vec<ResidentAttentionItem>>,
        in_flight_projects: &HashSet<String>,
        real_harness_lesson_count: usize,
        global_paused: bool,
        now_epoch: u64,
    ) {
        let permitted: Vec<&ProjectRecord> = projects
            .iter()
            .filter(|p| !p.archived && p.resident_agent.enabled)
            .collect();

        if permitted.is_empty() {
            self.candidates.clear();
            self.decision = ChiaDecision {
                evaluated_at_epoch: now_epoch,
                state: ChiaLifecycleState::Disabled,
                summary: "常駐監視が有効なプロジェクトがありません。".to_string(),
                top_candidate: None,
                candidate_count: 0,
                permitted_project_count: 0,
            };
            return;
        }

        let mut candidates = Vec::new();
        for proj in &permitted {
            let rt = runtime_projects.get(&proj.id);
            let items = attention_by_project
                .get(&proj.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            for item in items {
                candidates.push(score_attention_candidate(proj, item, rt));
            }
            if items.is_empty() {
                if let Some(proj_candidate) = score_project_momentum_candidate(proj, rt) {
                    candidates.push(proj_candidate);
                }
            }
        }

        if self.last_llm_error.is_some() {
            self.preserve_llm_error_candidates(candidates, permitted.len(), global_paused);
            return;
        }

        if self.last_llm_fingerprint.is_some()
            && self.decision.top_candidate.is_some()
            && !self.candidates.is_empty()
        {
            self.sync_candidates_preserving_llm_order(
                candidates,
                &permitted,
                real_harness_lesson_count,
                global_paused,
                now_epoch,
            );
            return;
        }

        candidates.sort_by(|a, b| {
            b.factors
                .total_score
                .cmp(&a.factors.total_score)
                .then_with(|| a.project_id.cmp(&b.project_id))
                .then_with(|| a.session_id.cmp(&b.session_id))
        });

        if !global_paused {
            observe_karte_from_evaluation(&mut self.karte, &candidates, now_epoch);
            self.apply_growth_and_boost(&mut candidates, real_harness_lesson_count, now_epoch);
        }
        let top = candidates.first().cloned();
        let state = determine_lifecycle_state(
            global_paused,
            &permitted,
            runtime_projects,
            in_flight_projects,
            &candidates,
        );
        let mut summary = build_decision_summary(state, &permitted, &candidates, runtime_projects);
        if matches!(
            state,
            ChiaLifecycleState::WaitingHuman | ChiaLifecycleState::Acting
        ) {
            if self.growth.is_parallel_research_enabled()
                && candidates
                    .iter()
                    .any(|c| c.action_kind == ChiaActionKind::ConfirmNearCompletion)
            {
                summary = format!("{summary} [完了間近を優先・独立調査を並行可能]");
            }
            if let Some(hint) = self.karte.active_efficiency_hint() {
                summary = format!("{summary} (効率化指針: {hint})");
            }
        }

        self.decision = ChiaDecision {
            evaluated_at_epoch: now_epoch,
            state,
            summary: summary.clone(),
            top_candidate: top.clone(),
            candidate_count: candidates.len(),
            permitted_project_count: permitted.len(),
        };
        self.candidates = candidates;

        let sig = format!(
            "{}:{}:{}",
            state.as_str(),
            top.as_ref().map(|c| c.project_id.as_str()).unwrap_or(""),
            top.as_ref().map(|c| c.session_id.as_str()).unwrap_or("")
        );
        if !global_paused && self.last_recorded_signature.as_deref() != Some(sig.as_str()) {
            self.last_recorded_signature = Some(sig);
            if let Some(ref c) = top {
                // Pre-execution decisions are recorded as "planned" or "waiting_human", never "acted".
                let outcome = if c.executable_autonomously {
                    "planned"
                } else {
                    "waiting_human"
                };
                self.push_history(
                    now_epoch,
                    "decision",
                    Some(&c.project_id),
                    Some(&c.project_name),
                    Some(&c.session_id),
                    c.action_kind.as_str(),
                    &summary,
                    &c.reason,
                    outcome,
                );
            }
        }
    }

    fn sync_candidates_preserving_llm_order(
        &mut self,
        mut candidates: Vec<ChiaCandidate>,
        permitted: &[&ProjectRecord],
        real_harness_lesson_count: usize,
        global_paused: bool,
        now_epoch: u64,
    ) {
        let prev_order = self.candidates.clone();
        candidates.sort_by_key(|c| {
            let ck = c.candidate_key();
            prev_order
                .iter()
                .position(|p| p.candidate_key() == ck)
                .unwrap_or(usize::MAX)
        });
        for c in &mut candidates {
            let ck = c.candidate_key();
            if let Some(prev) = prev_order
                .iter()
                .find(|p| p.candidate_key() == ck && p.permission == c.permission && p.stop_reason == c.stop_reason)
            {
                c.action_kind = prev.action_kind;
                c.executable_autonomously = prev.executable_autonomously;
                c.reason = prev.reason.clone();
            }
        }
        if !global_paused {
            if candidates.is_empty() {
                self.record_human_prompt_episodes(&[]);
            }
            observe_karte_from_evaluation(&mut self.karte, &candidates, now_epoch);
            self.apply_growth_and_boost_inner(&mut candidates, real_harness_lesson_count, now_epoch, false);
        }
        self.candidates = candidates;
        self.decision.candidate_count = self.candidates.len();
        self.decision.permitted_project_count = permitted.len();
        self.decision.evaluated_at_epoch = now_epoch;
        if global_paused {
            self.decision.state = ChiaLifecycleState::Paused;
        }
    }

    fn apply_growth_and_boost(
        &mut self,
        candidates: &mut [ChiaCandidate],
        real_harness_lesson_count: usize,
        now_epoch: u64,
    ) {
        self.apply_growth_and_boost_inner(candidates, real_harness_lesson_count, now_epoch, true);
    }

    pub(crate) fn record_human_prompt_episodes(&mut self, candidates: &[ChiaCandidate]) {
        let mut active_base_keys = HashSet::new();
        let mut prompt_keys = Vec::new();
        for c in candidates.iter().filter(|c| {
            !c.executable_autonomously
                && matches!(
                    c.action_kind,
                    ChiaActionKind::ConfirmNearCompletion | ChiaActionKind::EscalateAttention
                )
        }) {
            let base_key = format!(
                "{}:{}:{}:pr{}",
                c.project_id,
                c.session_id,
                c.stop_reason,
                c.pr_number.unwrap_or(0)
            );
            active_base_keys.insert(base_key.clone());
            let ep_seq = if let Some(&existing_seq) = self.active_prompt_episodes.get(&base_key) {
                existing_seq
            } else {
                self.next_prompt_episode_seq = self.next_prompt_episode_seq.saturating_add(1);
                let seq = self.next_prompt_episode_seq;
                self.active_prompt_episodes.insert(base_key.clone(), seq);
                seq
            };
            prompt_keys.push(format!("prompt:{base_key}:ep{ep_seq}"));
        }
        self.active_prompt_episodes
            .retain(|k, _| active_base_keys.contains(k));
        self.growth.record_unique_human_prompts(&prompt_keys);
    }

    fn apply_growth_and_boost_inner(
        &mut self,
        candidates: &mut [ChiaCandidate],
        real_harness_lesson_count: usize,
        now_epoch: u64,
        resort: bool,
    ) {
        let human_prompt_count = self.growth.metrics.human_prompt_count;
        let stalled_count = candidates
            .iter()
            .filter(|c| {
                matches!(
                    c.action_kind,
                    ChiaActionKind::EscalateAttention | ChiaActionKind::AutoResume
                )
            })
            .count() as u64;
        let wait_samples: Vec<u64> = candidates
            .iter()
            .filter(|c| c.waiting_ms > 0)
            .map(|c| c.waiting_ms)
            .collect();
        self.growth.update_wait_metrics(&wait_samples);
        self.growth.update_metrics_from_observations(
            &self.bots.tasks,
            human_prompt_count,
            stalled_count,
            None,
        );
        self.karte.learn_from_real_outcomes(
            &self.bots.tasks,
            self.growth.metrics.rework_rate_pct,
            now_epoch,
        );
        for rolled_key in self.growth.rollback_if_degraded(now_epoch) {
            self.push_history(
                now_epoch,
                "policy_rollback",
                None,
                None,
                None,
                "rollback",
                &format!("品質悪化検知により方針 {rolled_key} を自動撤回しました"),
                "失敗率または手戻り率の悪化を検出",
                "rolled_back",
            );
        }
        self.growth
            .synthesize_policy_from_signals(&self.karte, real_harness_lesson_count, now_epoch);
        let boost = self.growth.active_near_completion_boost();
        if boost == 0 {
            return;
        }
        for c in candidates.iter_mut() {
            if c.action_kind == ChiaActionKind::ConfirmNearCompletion {
                c.factors.near_completion_score += boost;
                c.factors.total_score += boost;
            }
        }
        if resort {
            candidates.sort_by(|a, b| {
                b.factors
                    .total_score
                    .cmp(&a.factors.total_score)
                    .then_with(|| a.project_id.cmp(&b.project_id))
                    .then_with(|| a.session_id.cmp(&b.session_id))
            });
        }
    }

    pub fn project_priority_order(&self, project_id: &str) -> u64 {
        let total = self.candidates.len();
        self.candidates
            .iter()
            .position(|c| c.project_id == project_id)
            .map(|idx| (total - idx) as u64)
            .unwrap_or(0)
    }

    pub fn build_status_json(&self, paused: bool) -> String {
        let candidates_arr = self
            .candidates
            .iter()
            .take(MAX_CANDIDATES_IN_STATUS)
            .map(ChiaCandidate::to_json_value)
            .collect();
        let history_arr = self
            .history
            .iter()
            .take(20)
            .map(ChiaHistoryEntry::to_json_value)
            .collect();
        let mut ob = JsonObjectBuilder::new()
            .str("status", "ok")
            .str("name", "Chia")
            .bool_val("builtIn", true)
            .bool_val("paused", paused)
            .val("appearance", self.appearance.to_json_value())
            .val("decision", self.decision.to_json_value())
            .val("candidates", JsonValue::Array(candidates_arr))
            .val("history", JsonValue::Array(history_arr));
        if let Some(ref err) = self.last_llm_error {
            ob = ob.val("llmError", err.to_json_value());
        }
        ob.build_string()
    }

    fn is_completion_outcome_history(h: &ChiaHistoryEntry) -> bool {
        h.event_type == "outcome"
            || h.event_type == "synthesis"
            || matches!(h.outcome.as_str(), "completed" | "failed" | "partial_failure" | "interrupted")
    }

    fn is_failure_outcome(outcome: &str) -> bool {
        matches!(outcome, "failed" | "partial_failure" | "interrupted")
    }

    fn resolve_project_name_for_id(&self, project_id: &str) -> Option<String> {
        if project_id.is_empty() {
            return None;
        }
        if let Some(c) = self.decision.top_candidate.as_ref() {
            if c.project_id == project_id && !c.project_name.trim().is_empty() {
                return Some(c.project_name.clone());
            }
        }
        if let Some(c) = self
            .candidates
            .iter()
            .find(|c| c.project_id == project_id && !c.project_name.trim().is_empty())
        {
            return Some(c.project_name.clone());
        }
        self.history.iter().find_map(|h| {
            if h.project_id.as_deref() == Some(project_id) {
                h.project_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            } else {
                None
            }
        })
    }

    #[expect(clippy::too_many_arguments, reason = "活動フェーズと実行中・承認待ちラン・委任コンテキストを統合して表示対象を解決するため")]
    fn resolve_activity_target_and_summary(
        &self,
        phase: &str,
        running_bot: Option<&crate::chia_bots::ChiaBotTask>,
        approval_bot: Option<&crate::chia_bots::ChiaBotTask>,
        active_runs: &[ChiaActiveRunSummary],
        active_delegation: Option<&ChiaActiveDelegation>,
        queued_count: usize,
        in_flight_projects: &HashSet<String>,
        latest_outcome: Option<&LatestOutcomeInfo>,
    ) -> ActivityTargetResolved {
        let top_cand = self
            .decision
            .top_candidate
            .as_ref()
            .or_else(|| self.candidates.first());
        match phase {
            "paused" => ActivityTargetResolved {
                project_id: top_cand.map(|c| c.project_id.clone()),
                project_name: top_cand.map(|c| c.project_name.clone()),
                session_id: top_cand.map(|c| c.session_id.clone()),
                title: top_cand.map(|c| c.title.clone()),
                rationale: top_cand.map(|c| c.reason.clone()),
                work_summary: "一時停止中です".to_string(),
            },
            "disabled" => ActivityTargetResolved {
                project_id: None,
                project_name: None,
                session_id: None,
                title: None,
                rationale: None,
                work_summary: "常駐監視が有効なプロジェクトがありません".to_string(),
            },
            "judging" => ActivityTargetResolved {
                project_id: top_cand.map(|c| c.project_id.clone()),
                project_name: top_cand.map(|c| c.project_name.clone()),
                session_id: top_cand.map(|c| c.session_id.clone()),
                title: top_cand.map(|c| c.title.clone()),
                rationale: top_cand.map(|c| c.reason.clone()),
                work_summary: "候補の優先順位と次の一手を LLM で評価中".to_string(),
            },
            "delegating" => {
                if let Some(d) = active_delegation {
                    let pname = d
                        .project_name
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| self.resolve_project_name_for_id(&d.project_id));
                    ActivityTargetResolved {
                        project_id: Some(d.project_id.clone()),
                        project_name: pname,
                        session_id: Some(d.session_id.clone()),
                        title: d.title.clone(),
                        rationale: d.rationale.clone(),
                        work_summary: d.work_summary.clone(),
                    }
                } else {
                    ActivityTargetResolved {
                        project_id: None,
                        project_name: None,
                        session_id: None,
                        title: None,
                        rationale: None,
                        work_summary: "派生 Bot の計画・結果統合を実行中".to_string(),
                    }
                }
            }
            "executing" => {
                if let Some(b) = running_bot {
                    let msg = format!("{} ({})", b.objective, b.role.as_str());
                    return ActivityTargetResolved {
                        project_id: Some(b.project_id.clone()),
                        project_name: self.resolve_project_name_for_id(&b.project_id),
                        session_id: Some(b.session_id.clone()),
                        title: Some(b.objective.clone()),
                        rationale: Some(msg.clone()),
                        work_summary: msg,
                    };
                }
                if let Some(r) = active_runs.iter().find(|r| r.status == "running") {
                    let exact_cand = self
                        .candidates
                        .iter()
                        .find(|c| c.project_id == r.project_id && c.session_id == r.session_id);
                    let pname = (!r.project_name.is_empty())
                        .then(|| r.project_name.clone())
                        .or_else(|| self.resolve_project_name_for_id(&r.project_id));
                    let title = exact_cand
                        .map(|c| c.title.clone())
                        .unwrap_or_else(|| r.summary.clone());
                    let rationale = exact_cand
                        .map(|c| c.reason.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| r.summary.clone());
                    return ActivityTargetResolved {
                        project_id: Some(r.project_id.clone()),
                        project_name: pname,
                        session_id: Some(r.session_id.clone()),
                        title: Some(title),
                        rationale: Some(rationale),
                        work_summary: r.summary.clone(),
                    };
                }
                let mut sorted_flight: Vec<&String> = in_flight_projects.iter().collect();
                sorted_flight.sort();
                let pid = top_cand
                    .filter(|c| in_flight_projects.contains(&c.project_id) && c.executable_autonomously)
                    .map(|c| c.project_id.clone())
                    .or_else(|| sorted_flight.first().map(|s| (*s).clone()));
                let pname = pid
                    .as_deref()
                    .and_then(|id| self.resolve_project_name_for_id(id));
                let exec_cand = pid.as_deref().and_then(|id| {
                    self.candidates
                        .iter()
                        .find(|c| c.project_id == id && c.executable_autonomously)
                });
                let summary = exec_cand
                    .map(|c| c.title.clone())
                    .unwrap_or_else(|| "自律実行中".to_string());
                ActivityTargetResolved {
                    project_id: pid,
                    project_name: pname,
                    session_id: exec_cand.map(|c| c.session_id.clone()),
                    title: exec_cand.map(|c| c.title.clone()),
                    rationale: exec_cand.map(|c| c.reason.clone()),
                    work_summary: summary,
                }
            }
            "waiting_human" => {
                if let Some(ref err) = self.last_llm_error {
                    let work_summary = if err.auth_required && !err.provider_label.is_empty() {
                        format!("{} の認証待ち ({})", err.provider_label, err.kind_label)
                    } else if !err.provider_label.is_empty() {
                        format!("{} の{}のため停止中", err.provider_label, err.kind_label)
                    } else {
                        self.decision.summary.clone()
                    };
                    let rationale = if err.recovery_action.is_empty() {
                        err.reason.clone()
                    } else {
                        format!("{} / 復旧: {}", err.reason, err.recovery_action)
                    };
                    let err_pid = err.target_project_id.clone();
                    let err_pname = err.target_project_name.clone().or_else(|| {
                        err_pid
                            .as_deref()
                            .and_then(|id| self.resolve_project_name_for_id(id))
                    });
                    let err_sid = err.target_session_id.clone();
                    let err_title = err.target_title.clone().or_else(|| {
                        match (err_pid.as_deref(), err_sid.as_deref()) {
                            (Some(pid), Some(sid)) => self
                                .candidates
                                .iter()
                                .find(|c| c.project_id == pid && c.session_id == sid)
                                .map(|c| c.title.clone()),
                            _ => None,
                        }
                    });
                    return ActivityTargetResolved {
                        project_id: err_pid,
                        project_name: err_pname,
                        session_id: err_sid,
                        title: err_title,
                        rationale: Some(rationale),
                        work_summary,
                    };
                }
                if let Some(b) = approval_bot {
                    let msg = format!("承認待ち: {} ({})", b.objective, b.role.as_str());
                    return ActivityTargetResolved {
                        project_id: Some(b.project_id.clone()),
                        project_name: self.resolve_project_name_for_id(&b.project_id),
                        session_id: Some(b.session_id.clone()),
                        title: Some(b.objective.clone()),
                        rationale: Some(msg.clone()),
                        work_summary: msg,
                    };
                }
                if let Some(r) = active_runs.iter().find(|r| r.status == "awaiting_approval") {
                    let exact_cand = self
                        .candidates
                        .iter()
                        .find(|c| c.project_id == r.project_id && c.session_id == r.session_id);
                    let pname = (!r.project_name.is_empty())
                        .then(|| r.project_name.clone())
                        .or_else(|| self.resolve_project_name_for_id(&r.project_id));
                    let work_summary = format!("承認待ち: {}", r.summary);
                    let rationale = exact_cand
                        .map(|c| c.reason.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| work_summary.clone());
                    return ActivityTargetResolved {
                        project_id: Some(r.project_id.clone()),
                        project_name: pname,
                        session_id: Some(r.session_id.clone()),
                        title: Some(
                            exact_cand
                                .map(|c| c.title.clone())
                                .unwrap_or_else(|| r.summary.clone()),
                        ),
                        rationale: Some(rationale),
                        work_summary,
                    };
                }
                let wait_cand = self
                    .candidates
                    .iter()
                    .find(|c| {
                        matches!(
                            c.action_kind,
                            ChiaActionKind::ConfirmNearCompletion
                                | ChiaActionKind::EscalateAttention
                        )
                    })
                    .or(top_cand);
                if let Some(lo) = latest_outcome {
                    if Self::is_failure_outcome(&lo.outcome) && wait_cand.is_none() {
                        return ActivityTargetResolved {
                            project_id: lo.project_id.clone(),
                            project_name: lo.project_name.clone(),
                            session_id: lo.session_id.clone(),
                            title: Some(lo.summary.clone()),
                            rationale: Some(if lo.reason.is_empty() {
                                lo.summary.clone()
                            } else {
                                lo.reason.clone()
                            }),
                            work_summary: lo.summary.clone(),
                        };
                    }
                }
                let summary = wait_cand
                    .map(|c| c.reason.clone())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        latest_outcome
                            .filter(|lo| Self::is_failure_outcome(&lo.outcome))
                            .map(|lo| lo.summary.clone())
                    })
                    .unwrap_or_else(|| self.decision.summary.clone());
                ActivityTargetResolved {
                    project_id: wait_cand.map(|c| c.project_id.clone()),
                    project_name: wait_cand.map(|c| c.project_name.clone()),
                    session_id: wait_cand.map(|c| c.session_id.clone()),
                    title: wait_cand.map(|c| c.title.clone()),
                    rationale: Some(summary.clone()),
                    work_summary: summary,
                }
            }
            "completed" => {
                if let Some(lo) = latest_outcome {
                    return ActivityTargetResolved {
                        project_id: lo.project_id.clone(),
                        project_name: lo.project_name.clone(),
                        session_id: lo.session_id.clone(),
                        title: Some(lo.summary.clone()),
                        rationale: Some(if lo.reason.is_empty() {
                            lo.summary.clone()
                        } else {
                            lo.reason.clone()
                        }),
                        work_summary: lo.summary.clone(),
                    };
                }
                ActivityTargetResolved {
                    project_id: None,
                    project_name: None,
                    session_id: None,
                    title: None,
                    rationale: None,
                    work_summary: "直近の作業を完了しました".to_string(),
                }
            }
            _ => {
                let summary = if queued_count > 0 {
                    format!("依存待ち・起動待機中の派生 Bot が {queued_count} 件あります")
                } else if self.decision.summary.is_empty() {
                    "許可済みプロジェクトを監視中".to_string()
                } else {
                    self.decision.summary.clone()
                };
                ActivityTargetResolved {
                    project_id: top_cand.map(|c| c.project_id.clone()),
                    project_name: top_cand.map(|c| c.project_name.clone()),
                    session_id: top_cand.map(|c| c.session_id.clone()),
                    title: top_cand.map(|c| c.title.clone()),
                    rationale: top_cand.map(|c| c.reason.clone()),
                    work_summary: summary,
                }
            }
        }
    }

    pub fn build_activity_json_value(
        &self,
        paused: bool,
        evaluating: bool,
        delegating: bool,
        in_flight_projects: &HashSet<String>,
        now_epoch: u64,
    ) -> JsonValue {
        self.build_activity_json_value_with_runs(
            paused,
            evaluating,
            delegating,
            in_flight_projects,
            &[],
            now_epoch,
        )
    }

    fn latest_outcome_info(&self) -> Option<LatestOutcomeInfo> {
        self.history
            .iter()
            .find(|h| Self::is_completion_outcome_history(h))
            .map(|h| {
                let pname = h.project_name.clone().or_else(|| {
                    h.project_id
                        .as_deref()
                        .and_then(|id| self.resolve_project_name_for_id(id))
                });
                LatestOutcomeInfo {
                    summary: h.summary.clone(),
                    reason: h.reason.clone(),
                    outcome: h.outcome.clone(),
                    timestamp_epoch: h.timestamp_epoch,
                    project_id: h.project_id.clone(),
                    project_name: pname,
                    session_id: h.session_id.clone(),
                }
            })
    }

    fn build_latest_outcome_json(lo: &LatestOutcomeInfo, latest_is_recent: bool) -> JsonValue {
        let mut ob = JsonObjectBuilder::new()
            .str("summary", &lo.summary)
            .str("outcome", &lo.outcome)
            .num_u64("timestampEpoch", lo.timestamp_epoch)
            .bool_val("isRecent", latest_is_recent);
        if let Some(ref p) = lo.project_name {
            ob = ob.str("projectName", p);
        }
        if let Some(ref sid) = lo.session_id {
            ob = ob.str("sessionId", sid);
        }
        if !lo.reason.is_empty() {
            ob = ob.str("reason", &lo.reason);
        }
        ob.build()
    }

    pub fn build_activity_json_value_with_runs(
        &self,
        paused: bool,
        evaluating: bool,
        delegating: bool,
        in_flight_projects: &HashSet<String>,
        active_runs: &[ChiaActiveRunSummary],
        now_epoch: u64,
    ) -> JsonValue {
        self.build_activity_json_value_with_runs_and_delegation(
            paused,
            evaluating,
            delegating,
            in_flight_projects,
            active_runs,
            None,
            now_epoch,
        )
    }

    fn waiting_human_activity_label(&self) -> &'static str {
        if self
            .last_llm_error
            .as_ref()
            .is_some_and(|e| e.auth_required)
        {
            "認証待ち"
        } else {
            "判断待ち"
        }
    }

    fn build_parallel_approval_wait_json(
        &self,
        approval_bot: Option<&crate::chia_bots::ChiaBotTask>,
        active_runs: &[ChiaActiveRunSummary],
    ) -> Option<JsonValue> {
        if let Some(b) = approval_bot {
            let summary = format!("承認待ち: {} ({})", b.objective, b.role.as_str());
            let mut obj = JsonObjectBuilder::new()
                .str("source", "bot")
                .str("projectId", &b.project_id)
                .str("sessionId", &b.session_id)
                .str("title", &b.objective)
                .str("summary", &summary);
            if let Some(pname) = self.resolve_project_name_for_id(&b.project_id) {
                obj = obj.str("projectName", &pname);
            }
            return Some(obj.build());
        }
        if let Some(r) = active_runs.iter().find(|r| r.status == "awaiting_approval") {
            let exact_cand = self
                .candidates
                .iter()
                .find(|c| c.project_id == r.project_id && c.session_id == r.session_id);
            let pname = (!r.project_name.is_empty())
                .then(|| r.project_name.clone())
                .or_else(|| self.resolve_project_name_for_id(&r.project_id));
            let title = exact_cand
                .map(|c| c.title.clone())
                .unwrap_or_else(|| r.summary.clone());
            let summary = format!("承認待ち: {}", r.summary);
            let mut obj = JsonObjectBuilder::new()
                .str("source", "run")
                .str("projectId", &r.project_id)
                .str("sessionId", &r.session_id)
                .str("title", &title)
                .str("summary", &summary);
            if let Some(name) = pname {
                obj = obj.str("projectName", &name);
            }
            return Some(obj.build());
        }
        None
    }

    fn append_activity_error_and_approval(
        &self,
        mut b: JsonObjectBuilder,
        paused: bool,
        disabled: bool,
        approval_bot: Option<&crate::chia_bots::ChiaBotTask>,
        effective_runs: &[ChiaActiveRunSummary],
    ) -> JsonObjectBuilder {
        if paused || disabled {
            return b;
        }
        if let Some(ref err) = self.last_llm_error {
            b = b.val("llmError", err.to_json_value());
        }
        if let Some(approval_json) =
            self.build_parallel_approval_wait_json(approval_bot, effective_runs)
        {
            b = b.val("approvalWait", approval_json);
        }
        b
    }

    #[expect(clippy::too_many_arguments, reason = "活動スナップショット構築に必要な状態と委任対象コンテキストを受け取るため")]
    pub fn build_activity_json_value_with_runs_and_delegation(
        &self,
        paused: bool,
        evaluating: bool,
        delegating: bool,
        in_flight_projects: &HashSet<String>,
        active_runs: &[ChiaActiveRunSummary],
        active_delegation: Option<&ChiaActiveDelegation>,
        now_epoch: u64,
    ) -> JsonValue {
        const RECENT_COMPLETION_WINDOW_SECS: u64 = 120;
        let disabled = self.decision.state == ChiaLifecycleState::Disabled
            || self.decision.permitted_project_count == 0;

        let active_bots: Vec<&crate::chia_bots::ChiaBotTask> = if paused || disabled {
            Vec::new()
        } else {
            self.bots
                .tasks
                .iter()
                .filter(|t| {
                    matches!(
                        t.status.as_str(),
                        "running" | "queued" | "awaiting_approval" | "approval_wait"
                    )
                })
                .collect()
        };
        let effective_runs: &[ChiaActiveRunSummary] = if paused || disabled { &[] } else { active_runs };
        let running_bot = active_bots.iter().copied().find(|t| t.status == "running");
        let approval_bot = active_bots
            .iter()
            .copied()
            .find(|t| matches!(t.status.as_str(), "awaiting_approval" | "approval_wait"));
        let has_running_run = effective_runs.iter().any(|r| r.status == "running");
        let has_approval_run = effective_runs
            .iter()
            .any(|r| r.status == "awaiting_approval");
        let queued_count = active_bots.iter().filter(|t| t.status == "queued").count();
        let waiting_candidate = self.candidates.iter().any(|c| {
            matches!(
                c.action_kind,
                ChiaActionKind::ConfirmNearCompletion | ChiaActionKind::EscalateAttention
            )
        });

        let latest_outcome = self.latest_outcome_info();
        let latest_is_recent = latest_outcome.as_ref().is_some_and(|lo| {
            lo.timestamp_epoch > 0 && now_epoch.saturating_sub(lo.timestamp_epoch) <= RECENT_COMPLETION_WINDOW_SECS
        });
        let latest_is_failure = latest_is_recent
            && latest_outcome
                .as_ref()
                .is_some_and(|lo| Self::is_failure_outcome(&lo.outcome));

        let (phase, label, is_active) = if paused {
            ("paused", "一時停止", false)
        } else if disabled {
            ("disabled", "無効", false)
        } else if evaluating {
            ("judging", "LLM判断中", true)
        } else if delegating {
            ("delegating", "委任中", true)
        } else if !in_flight_projects.is_empty() || running_bot.is_some() || has_running_run {
            ("executing", "実行中", true)
        } else if self.decision.state == ChiaLifecycleState::WaitingHuman
            || self.last_llm_error.is_some()
            || approval_bot.is_some()
            || has_approval_run
            || waiting_candidate
            || latest_is_failure
        {
            ("waiting_human", self.waiting_human_activity_label(), false)
        } else if latest_is_recent {
            ("completed", "完了", false)
        } else {
            ("monitoring", "監視中", false)
        };

        let resolved = self.resolve_activity_target_and_summary(
            phase,
            running_bot,
            approval_bot,
            effective_runs,
            active_delegation,
            queued_count,
            in_flight_projects,
            latest_outcome.as_ref(),
        );

        let active_bots_json: Vec<JsonValue> = active_bots
            .iter()
            .map(|b| {
                JsonObjectBuilder::new()
                    .str("id", &b.id)
                    .str("role", b.role.as_str())
                    .str("objective", &b.objective)
                    .str("status", &b.status)
                    .str("sessionId", &b.session_id)
                    .str("projectId", &b.project_id)
                    .build()
            })
            .collect();
        let active_runs_json: Vec<JsonValue> = effective_runs
            .iter()
            .map(ChiaActiveRunSummary::to_json_value)
            .collect();

        let mut b = JsonObjectBuilder::new()
            .str("phase", phase)
            .str("label", label)
            .bool_val("isActive", is_active)
            .str("workSummary", &resolved.work_summary)
            .num_u64("activeBotCount", active_bots_json.len() as u64)
            .val("activeBots", JsonValue::Array(active_bots_json))
            .val("activeRuns", JsonValue::Array(active_runs_json))
            .num_u64("updatedAtEpoch", now_epoch);
        for (key, val_opt) in [
            ("targetProjectId", resolved.project_id.as_deref()),
            ("targetProjectName", resolved.project_name.as_deref()),
            ("targetSessionId", resolved.session_id.as_deref()),
            ("targetTitle", resolved.title.as_deref()),
            ("rationale", resolved.rationale.as_deref()),
        ] {
            if let Some(val) = val_opt {
                b = b.str(key, val);
            }
        }
        if let Some(ref lo) = latest_outcome {
            b = b.val("latestOutcome", Self::build_latest_outcome_json(lo, latest_is_recent));
        }
        b = self.append_activity_error_and_approval(
            b,
            paused,
            disabled,
            approval_bot,
            effective_runs,
        );
        b.build()
    }

    pub fn build_history_json(&self) -> String {
        let arr = self
            .history
            .iter()
            .map(ChiaHistoryEntry::to_json_value)
            .collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .val("history", JsonValue::Array(arr))
            .build_string()
    }
}

fn observe_karte_from_evaluation(
    karte: &mut crate::chia_karte::ChiaKarteStore,
    candidates: &[ChiaCandidate],
    now_epoch: u64,
) {
    use crate::chia_karte::KarteCategory;
    let mut keys: Vec<String> = candidates
        .iter()
        .map(|c| {
            format!(
                "{}:{}:{}:pr{}:{}",
                c.project_id,
                c.session_id,
                c.action_kind.as_str(),
                c.pr_number.unwrap_or(0),
                c.stop_reason
            )
        })
        .collect();
    keys.sort();
    let evidence_key = keys.join("|");
    let stalled_count = candidates
        .iter()
        .filter(|c| {
            matches!(
                c.action_kind,
                ChiaActionKind::EscalateAttention | ChiaActionKind::AutoResume
            )
        })
        .count();
    let long_wait_stalled = candidates
        .iter()
        .any(|c| c.waiting_ms >= 180_000 && c.action_kind != ChiaActionKind::Monitor);
    if stalled_count >= 3 || (stalled_count >= 1 && long_wait_stalled) {
        karte.learn_inferred_with_key(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "",
            "",
            "",
            &evidence_key,
            now_epoch,
        );
    } else if stalled_count == 0
        && candidates
            .iter()
            .any(|c| c.action_kind == ChiaActionKind::ConfirmNearCompletion)
    {
        karte.record_counter_evidence_with_key(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "停滞を増やさず完了間近の作業へ収束できた",
            &evidence_key,
            now_epoch,
        );
        karte.learn_inferred_with_key(
            KarteCategory::GoodHabit,
            "steady_completion",
            "",
            "",
            "",
            &evidence_key,
            now_epoch,
        );
    }
}

fn parse_json_object_slice(s: &str) -> Option<JsonValue> {
    JsonValue::parse(s).ok().filter(|v| matches!(v, JsonValue::Object(_)))
}

pub fn extract_json_object_from_text(raw: &str) -> Option<JsonValue> {
    let trimmed = raw.trim();
    if let Some(v) = parse_json_object_slice(trimmed) {
        return Some(v);
    }
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if start < end {
            if let Some(v) = parse_json_object_slice(&trimmed[start..=end]) {
                return Some(v);
            }
        }
    }
    for (start, _) in trimmed.match_indices('{') {
        let mut depth = 0usize;
        for (offset, ch) in trimmed[start..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        if let Some(v) = parse_json_object_slice(&trimmed[start..=start + offset]) {
                            return Some(v);
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    None
}

pub fn parse_action_kind(s: &str) -> Option<ChiaActionKind> {
    match s.trim() {
        "auto_fix_pr" => Some(ChiaActionKind::AutoFixPr),
        "auto_resume" => Some(ChiaActionKind::AutoResume),
        "confirm_near_completion" => Some(ChiaActionKind::ConfirmNearCompletion),
        "escalate_attention" => Some(ChiaActionKind::EscalateAttention),
        "monitor" => Some(ChiaActionKind::Monitor),
        "none" => Some(ChiaActionKind::None),
        _ => None,
    }
}

fn score_attention_candidate(
    proj: &ProjectRecord,
    item: &ResidentAttentionItem,
    rt: Option<&ResidentProjectPersisted>,
) -> ChiaCandidate {
    let perm = proj.resident_agent.permission;
    let is_merged_pr = item.stop_reason == "pr_merged";
    let is_near_completion_confirm =
        matches!(item.stop_reason.as_str(), "pr_merged" | "no_diff_confirm");
    let is_fixable_pr = matches!(
        item.stop_reason.as_str(),
        "ci_or_conflict" | "ci_failed" | "review_requested" | "pr_ci_failed" | "pr_review_comments"
    );
    let is_resumable = matches!(item.stop_reason.as_str(), "disconnected" | "rate_limit");

    let (action_kind, rule_suggests_autonomous) = if is_near_completion_confirm {
        (ChiaActionKind::ConfirmNearCompletion, false)
    } else if is_fixable_pr && perm.allows_auto_fix() {
        (ChiaActionKind::AutoFixPr, true)
    } else if is_resumable && perm.allows_auto_resume() {
        (ChiaActionKind::AutoResume, true)
    } else {
        (ChiaActionKind::EscalateAttention, false)
    };

    let progress_score = if item.pr_number.is_some() { 30 } else { 15 }
        + rt.map(|r| (r.watched_pr_count as u64) * 5).unwrap_or(0);
    let wait_mins = item.waiting_ms / 60_000;
    let stall_score = wait_mins.min(120)
        + if matches!(
            item.stop_reason.as_str(),
            "needs_input"
                | "auth_required"
                | "disconnected"
                | "ci_or_conflict"
                | "ci_failed"
                | "pr_ci_failed"
        ) {
            40
        } else {
            15
        }
        + rt.map(|r| (r.consecutive_failures as u64).min(5) * 10)
            .unwrap_or(0);
    let dependency_score = (item.blocked_work_count as u64).min(20) * 15;
    let near_completion_score = if is_merged_pr {
        120
    } else if item.stop_reason == "no_diff_confirm" {
        105
    } else if item.pr_number.is_some() {
        60
    } else {
        10
    };
    let total_score =
        progress_score + stall_score + dependency_score + near_completion_score;

    let reason = build_candidate_reason(
        proj,
        item,
        action_kind,
        rule_suggests_autonomous,
        near_completion_score,
    );

    ChiaCandidate {
        project_id: proj.id.clone(),
        project_name: proj.name.clone(),
        session_id: item.session_id.clone(),
        kind: item.kind.clone(),
        epic_id: item.epic_id.clone(),
        epic_name: item.epic_name.clone(),
        title: item.title.clone(),
        permission: perm.as_str().to_string(),
        action_kind,
        executable_autonomously: false,
        reason,
        factors: ChiaPriorityFactors {
            progress_score,
            stall_score,
            dependency_score,
            near_completion_score,
            total_score,
        },
        pr_number: item.pr_number,
        pr_url: item.pr_url.clone(),
        stop_reason: item.stop_reason.clone(),
        waiting_ms: item.waiting_ms,
        blocked_work_count: item.blocked_work_count,
    }
}

fn score_project_momentum_candidate(
    proj: &ProjectRecord,
    rt: Option<&ResidentProjectPersisted>,
) -> Option<ChiaCandidate> {
    let rt = rt?;
    if rt.watched_pr_count == 0
        && rt.watched_issue_count == 0
        && rt.incomplete_count == 0
        && rt.interrupted_count == 0
    {
        return None;
    }
    let progress_score =
        (rt.watched_pr_count as u64) * 20 + (rt.watched_issue_count as u64) * 10;
    let stall_score = (rt.interrupted_count as u64) * 25
        + (rt.consecutive_failures as u64).min(5) * 10;
    let dependency_score = (rt.incomplete_count as u64).min(10) * 5;
    let near_completion_score = if rt.watched_pr_count > 0 { 40 } else { 5 };
    let total_score =
        progress_score + stall_score + dependency_score + near_completion_score;
    let reason = format!(
        "{}: 監視PR {}件 / 監視Issue {}件 / 未完了 {}件 を継続監視中",
        proj.name, rt.watched_pr_count, rt.watched_issue_count, rt.incomplete_count
    );
    Some(ChiaCandidate {
        project_id: proj.id.clone(),
        project_name: proj.name.clone(),
        session_id: format!("project:{}", proj.id),
        kind: "project".to_string(),
        epic_id: None,
        epic_name: None,
        title: proj.name.clone(),
        permission: proj.resident_agent.permission.as_str().to_string(),
        action_kind: ChiaActionKind::Monitor,
        executable_autonomously: false,
        reason,
        factors: ChiaPriorityFactors {
            progress_score,
            stall_score,
            dependency_score,
            near_completion_score,
            total_score,
        },
        pr_number: None,
        pr_url: None,
        stop_reason: "none".to_string(),
        waiting_ms: 0,
        blocked_work_count: rt.incomplete_count,
    })
}

fn build_candidate_reason(
    proj: &ProjectRecord,
    item: &ResidentAttentionItem,
    action_kind: ChiaActionKind,
    executable_autonomously: bool,
    near_completion_score: u64,
) -> String {
    let scope = match item.pr_number {
        Some(n) => format!("{} (PR #{n})", item.title),
        None => item.title.clone(),
    };
    let perm_note = if executable_autonomously {
        "権限内で自動対応可"
    } else if proj.resident_agent.permission == ResidentPermission::Observe {
        "監視専用のため判断待ち"
    } else {
        "人間の確認・判断が必要"
    };
    match action_kind {
        ChiaActionKind::ConfirmNearCompletion => format!(
            "[{}] {} — マージ済み完了間近 (近接度+{}) / {}",
            proj.name, scope, near_completion_score, perm_note
        ),
        ChiaActionKind::AutoFixPr => format!(
            "[{}] {} — {} を自動修正対象として優先",
            proj.name, scope, item.reason_label
        ),
        ChiaActionKind::AutoResume => format!(
            "[{}] {} — {} のため自動再開対象として優先",
            proj.name, scope, item.reason_label
        ),
        _ => format!(
            "[{}] {} — {} (依存ブロック {}件 / {})",
            proj.name, scope, item.reason_label, item.blocked_work_count, perm_note
        ),
    }
}

struct ExplicitPlannedAction {
    candidate_key: String,
    action_kind: ChiaActionKind,
    reason: String,
}

fn resolve_candidate_index(
    candidates: &[ChiaCandidate],
    key: Option<&str>,
    sid: &str,
) -> Result<usize, String> {
    if let Some(k) = key {
        let idx = candidates
            .iter()
            .position(|c| c.candidate_key() == k)
            .ok_or_else(|| "実在しない候補キーが指定されました".to_string())?;
        if candidates[idx].session_id != sid {
            return Err("指定された候補キーと selectedSessionId が矛盾しています".to_string());
        }
        return Ok(idx);
    }
    let mut matched = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.session_id == sid)
        .map(|(i, _)| i);
    let Some(first) = matched.next() else {
        return Err("実在しない候補セッションが指定されました".to_string());
    };
    if matched.next().is_some() {
        return Err("複数候補が存在するため candidateKey の指定が必要です".to_string());
    }
    Ok(first)
}

fn validate_action_for_candidate(
    cand: &ChiaCandidate,
    action_kind: ChiaActionKind,
) -> Result<(), String> {
    let perm = cand.permission.as_str();
    let stop = cand.stop_reason.as_str();
    match action_kind {
        ChiaActionKind::AutoFixPr => {
            if perm != "auto_fix" {
                return Err(format!(
                    "権限 '{perm}' に対して許可されない行動 'auto_fix_pr' が指定されました"
                ));
            }
            let fixable = cand.pr_number.is_some()
                && matches!(
                    stop,
                    "ci_or_conflict"
                        | "ci_failed"
                        | "review_requested"
                        | "pr_ci_failed"
                        | "pr_review_comments"
                );
            if !fixable {
                return Err(format!(
                    "対象状態 '{stop}' (pr={:?}) に対して 'auto_fix_pr' は実行できません",
                    cand.pr_number
                ));
            }
        }
        ChiaActionKind::AutoResume => {
            if !matches!(perm, "auto_resume" | "auto_fix") {
                return Err(format!(
                    "権限 '{perm}' に対して許可されない行動 'auto_resume' が指定されました"
                ));
            }
            if !matches!(stop, "disconnected" | "rate_limit") {
                return Err(format!(
                    "対象状態 '{stop}' に対して 'auto_resume' は実行できません"
                ));
            }
        }
        ChiaActionKind::ConfirmNearCompletion => {
            if !matches!(stop, "pr_merged" | "no_diff_confirm") {
                return Err(format!(
                    "対象状態 '{stop}' に対して 'confirm_near_completion' は適合しません"
                ));
            }
        }
        ChiaActionKind::EscalateAttention | ChiaActionKind::Monitor => {}
        ChiaActionKind::None => {
            return Err("actionKind 'none' は指定できません".to_string());
        }
    }
    Ok(())
}

fn parse_explicit_actions(
    json: &JsonValue,
    candidates: &[ChiaCandidate],
    chosen_key: &str,
    top_action_kind: ChiaActionKind,
) -> Result<Vec<ExplicitPlannedAction>, String> {
    let Some(raw_actions) = json.get("actions").or_else(|| json.get("plannedActions")) else {
        return Ok(Vec::new());
    };
    if matches!(raw_actions, JsonValue::Null) {
        return Ok(Vec::new());
    }
    let items = raw_actions
        .as_array()
        .ok_or_else(|| "Chia 評価の actions は配列である必要があります".to_string())?;
    let mut out = Vec::new();
    let mut seen_keys = HashSet::new();
    for item in items {
        let key = item
            .get("candidateKey")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let sid = item
            .get("sessionId")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "actions 要素に sessionId が必要です".to_string())?;
        let action_raw = item
            .get("actionKind")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .ok_or_else(|| "actions 要素に actionKind が必要です".to_string())?;
        let action_kind = parse_action_kind(action_raw)
            .ok_or_else(|| "actions 要素に不正な actionKind が指定されました".to_string())?;
        let idx = resolve_candidate_index(candidates, key, sid)?;
        validate_action_for_candidate(&candidates[idx], action_kind)?;
        let ck = candidates[idx].candidate_key();
        if ck == chosen_key && action_kind != top_action_kind {
            return Err(format!(
                "selectedCandidateKey ({chosen_key}) の actionKind ({}) と actions 内の actionKind ({}) が矛盾しています",
                top_action_kind.as_str(),
                action_kind.as_str()
            ));
        }
        if !seen_keys.insert(ck.clone()) {
            return Err(format!("actions に重複した candidateKey があります: {ck}"));
        }
        let reason = item
            .get("reason")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        out.push(ExplicitPlannedAction {
            candidate_key: ck,
            action_kind,
            reason,
        });
    }
    Ok(out)
}

fn apply_candidate_order_and_actions(
    candidates: &mut Vec<ChiaCandidate>,
    json: &JsonValue,
    selected_idx: usize,
    chosen_key: &str,
    action_kind: ChiaActionKind,
    reason: &str,
    explicit_actions: &[ExplicitPlannedAction],
) {
    if !explicit_actions.is_empty() {
        candidates.sort_by_key(|c| {
            let ck = c.candidate_key();
            explicit_actions
                .iter()
                .position(|a| a.candidate_key == ck)
                .map_or(usize::MAX, |i| i + 1)
        });
        for c in candidates.iter_mut() {
            let ck = c.candidate_key();
            if let Some(act) = explicit_actions.iter().find(|a| a.candidate_key == ck) {
                c.action_kind = act.action_kind;
                if !act.reason.is_empty() {
                    c.reason = act.reason.clone();
                }
                c.executable_autonomously = matches!(
                    act.action_kind,
                    ChiaActionKind::AutoFixPr | ChiaActionKind::AutoResume
                );
            }
        }
        return;
    }

    if let Some(order_keys) = json
        .get("orderedCandidateKeys")
        .and_then(JsonValue::as_array)
    {
        let ordered: Vec<&str> = order_keys.iter().filter_map(JsonValue::as_str).collect();
        candidates.sort_by_key(|c| {
            let ck = c.candidate_key();
            if ck == chosen_key {
                0
            } else {
                ordered
                    .iter()
                    .position(|k| *k == ck)
                    .map_or(usize::MAX, |i| i + 1)
            }
        });
    } else if let Some(order_arr) = json.get("orderedSessionIds").and_then(JsonValue::as_array) {
        let ordered_ids: Vec<&str> = order_arr.iter().filter_map(JsonValue::as_str).collect();
        candidates.sort_by_key(|c| {
            if c.candidate_key() == chosen_key {
                0
            } else {
                ordered_ids
                    .iter()
                    .position(|id| *id == c.session_id)
                    .map_or(usize::MAX, |i| i + 1)
            }
        });
    } else if selected_idx > 0 {
        let chosen = candidates.remove(selected_idx);
        candidates.insert(0, chosen);
    }

    if let Some(top) = candidates.first_mut() {
        top.action_kind = action_kind;
        top.reason = reason.to_string();
        top.executable_autonomously = matches!(
            action_kind,
            ChiaActionKind::AutoFixPr | ChiaActionKind::AutoResume
        );
    }
}

fn determine_lifecycle_state(
    global_paused: bool,
    permitted: &[&ProjectRecord],
    runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
    in_flight_projects: &HashSet<String>,
    candidates: &[ChiaCandidate],
) -> ChiaLifecycleState {
    if global_paused {
        return ChiaLifecycleState::Paused;
    }
    if permitted.is_empty() {
        return ChiaLifecycleState::Disabled;
    }
    if !in_flight_projects.is_empty() || candidates.iter().any(|c| c.executable_autonomously) {
        return ChiaLifecycleState::Acting;
    }
    if candidates
        .iter()
        .any(|c| matches!(c.action_kind, ChiaActionKind::ConfirmNearCompletion | ChiaActionKind::EscalateAttention))
    {
        return ChiaLifecycleState::WaitingHuman;
    }
    let has_activity = !candidates.is_empty()
        || permitted.iter().any(|p| {
            runtime_projects
                .get(&p.id)
                .map(|r| {
                    r.watched_pr_count > 0
                        || r.watched_issue_count > 0
                        || r.incomplete_count > 0
                })
                .unwrap_or(false)
        });
    if has_activity {
        ChiaLifecycleState::Monitoring
    } else {
        ChiaLifecycleState::Idle
    }
}

fn build_decision_summary(
    state: ChiaLifecycleState,
    permitted: &[&ProjectRecord],
    candidates: &[ChiaCandidate],
    runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
) -> String {
    match state {
        ChiaLifecycleState::Paused => "Chia は一時停止中です。".to_string(),
        ChiaLifecycleState::Disabled => "常駐監視が有効なプロジェクトがありません。".to_string(),
        ChiaLifecycleState::Idle => format!(
            "許可済み {} プロジェクトを監視中（対応待ちタスクなし）。",
            permitted.len()
        ),
        ChiaLifecycleState::Acting => {
            if let Some(top) = candidates.first() {
                format!("{} を優先実行中: {}", top.project_name, top.reason)
            } else {
                format!("許可済み {} プロジェクトを評価・実行中。", permitted.len())
            }
        }
        ChiaLifecycleState::WaitingHuman | ChiaLifecycleState::Monitoring => {
            if let Some(top) = candidates.first() {
                format!(
                    "最優先 ({}件中): {}",
                    candidates.len(),
                    top.reason
                )
            } else {
                let total_pr: u32 = permitted
                    .iter()
                    .filter_map(|p| runtime_projects.get(&p.id))
                    .map(|r| r.watched_pr_count)
                    .sum();
                format!(
                    "許可済み {} プロジェクトを横断監視中 (監視PR {}件)。",
                    permitted.len(),
                    total_pr
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock_or_recover;
    use crate::projects::{ProjectRecord, ResidentAgentConfig, ResidentPermission};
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

    fn make_project(
        id: &str,
        name: &str,
        repo_path: &Path,
        enabled: bool,
        permission: ResidentPermission,
    ) -> ProjectRecord {
        ProjectRecord {
            id: id.to_string(),
            space_id: "work".to_string(),
            name: name.to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(repo_path.to_string_lossy().to_string()),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
            knowledge: Vec::new(),
            default_agent: Some("codex".to_string()),
            default_model: None,
            default_approval_mode: Some("ask".to_string()),
            pinned: false,
            archived: false,
            archived_at_epoch: None,
            last_opened_at_epoch: 100,
            active_epic_count: 0,
            active_session_count: 0,
            archived_item_count: 0,
            resident_agent: ResidentAgentConfig {
                enabled,
                permission,
                auto_worktree_reclaim: false,
            },
        }
    }

    #[test]
    fn test_chia_persists_state_pause_and_history_across_restart() {
        let repo = make_temp_dir("chia-restart-repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state1 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state1.chiasma_home_dir();
        {
            let mut reg = lock_or_recover(&state1.project_registry);
            reg.projects.push(make_project(
                "proj-1",
                "Project One",
                &repo,
                true,
                ResidentPermission::Observe,
            ));
        }

        let pause_resp = LocalBridgeServer::route_request(
            &state1,
            "POST",
            "/api/chia/pause",
            r#"{"paused":true}"#,
        );
        let pause_json = JsonValue::parse(&pause_resp).expect("pause json");
        assert_eq!(pause_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert_eq!(pause_json.get("paused").and_then(JsonValue::as_bool), Some(true));
        drop(state1);

        let reloaded_mgr = ResidentAgentManager::load(&chiasma_home);
        assert!(reloaded_mgr.runtime.global_paused);
        let status_raw = reloaded_mgr
            .chia
            .build_status_json(reloaded_mgr.runtime.global_paused);
        let status_json = JsonValue::parse(&status_raw).expect("status json");
        assert_eq!(status_json.get("name").and_then(JsonValue::as_str), Some("Chia"));
        assert_eq!(status_json.get("builtIn").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(status_json.get("paused").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(
            status_json
                .pointer("/decision/state")
                .and_then(JsonValue::as_str),
            Some("paused")
        );

        let history_raw = reloaded_mgr.chia.build_history_json();
        let history_json = JsonValue::parse(&history_raw).expect("history json");
        let history = history_json
            .get("history")
            .and_then(JsonValue::as_array)
            .expect("history array");
        assert!(!history.is_empty());
        assert_eq!(
            history[0].get("eventType").and_then(JsonValue::as_str),
            Some("paused")
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_chia_cross_project_prioritization_and_isolation() {
        let home = make_temp_dir("chia-multi");
        let repo_a = make_temp_dir("chia-repo-a");
        let repo_b = make_temp_dir("chia-repo-b");
        let repo_c = make_temp_dir("chia-repo-c");

        let state_a = r#"{
            "quickSessions": [{
                "id": "sess-a",
                "title": "Interrupted A",
                "status": "failed",
                "assignedAgent": "codex",
                "externalSessionId": "ext-a",
                "stateSummary": "stream disconnected"
            }]
        }"#;
        let state_b = r#"{
            "epics": [{
                "id": "epic-b",
                "name": "Epic B",
                "items": [{
                    "id": "sess-b",
                    "title": "Merged PR B",
                    "status": "completed",
                    "assignedAgent": "codex",
                    "linkedPrs": [{ "number": 88, "url": "https://github.com/org/repo/pull/88", "state": "merged" }]
                }, {
                    "id": "sess-b-2",
                    "title": "Followup B2",
                    "status": "running",
                    "assignedAgent": "codex"
                }]
            }]
        }"#;
        let state_c = r#"{
            "quickSessions": [{
                "id": "sess-c",
                "title": "Disabled C",
                "status": "failed",
                "assignedAgent": "codex",
                "stateSummary": "stream disconnected"
            }]
        }"#;
        fs::create_dir_all(repo_a.join(".chiasma")).expect("dir a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("dir b");
        fs::create_dir_all(repo_c.join(".chiasma")).expect("dir c");
        fs::write(repo_a.join(".chiasma/workspace-state.json"), state_a).expect("write a");
        fs::write(repo_b.join(".chiasma/workspace-state.json"), state_b).expect("write b");
        fs::write(repo_c.join(".chiasma/workspace-state.json"), state_c).expect("write c");

        let state = DesktopAppState::with_workspace_override(&repo_a.to_string_lossy(), true);
        let _mock_llm = crate::chia_bots::tests::install_mock_chia_llm_for_test(&state, "chia-prio-llm");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-a",
                "Alpha",
                &repo_a,
                true,
                ResidentPermission::AutoResume,
            ));
            reg.projects.push(make_project(
                "proj-b",
                "Beta",
                &repo_b,
                true,
                ResidentPermission::Observe,
            ));
            reg.projects.push(make_project(
                "proj-c",
                "Gamma (Disabled)",
                &repo_c,
                false,
                ResidentPermission::AutoFix,
            ));
        }

        // Inject merged PR attention for Beta and interrupted attention for Alpha to test cross-project ranking
        // without spawning external CLIs, then run headless evaluation.
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.attention_by_project.insert(
                "proj-a".to_string(),
                vec![ResidentAttentionItem {
                    project_id: "proj-a".to_string(),
                    project_name: "Alpha".to_string(),
                    session_id: "sess-a".to_string(),
                    kind: "quick_session".to_string(),
                    epic_id: None,
                    epic_name: None,
                    title: "Interrupted A".to_string(),
                    agent: "codex".to_string(),
                    stop_reason: "disconnected".to_string(),
                    reason_label: "接続断".to_string(),
                    question_summary: "stream disconnected".to_string(),
                    last_action_text: None,
                    pr_number: None,
                    pr_url: None,
                    waiting_ms: 120_000,
                    blocked_work_count: 1,
                    priority_score: 50,
                }],
            );
            mgr.attention_by_project.insert(
                "proj-b".to_string(),
                vec![ResidentAttentionItem {
                    project_id: "proj-b".to_string(),
                    project_name: "Beta".to_string(),
                    session_id: "sess-b".to_string(),
                    kind: "epic_sub_item".to_string(),
                    epic_id: Some("epic-b".to_string()),
                    epic_name: Some("Epic B".to_string()),
                    title: "Merged PR B".to_string(),
                    agent: "codex".to_string(),
                    stop_reason: "pr_merged".to_string(),
                    reason_label: "PR マージ済み".to_string(),
                    question_summary: "完了確認待ち".to_string(),
                    last_action_text: None,
                    pr_number: Some(88),
                    pr_url: Some("https://github.com/org/repo/pull/88".to_string()),
                    waiting_ms: 60_000,
                    blocked_work_count: 2,
                    priority_score: 90,
                }],
            );
            mgr.attention_by_project.insert(
                "proj-c".to_string(),
                vec![ResidentAttentionItem {
                    project_id: "proj-c".to_string(),
                    project_name: "Gamma (Disabled)".to_string(),
                    session_id: "sess-c".to_string(),
                    kind: "quick_session".to_string(),
                    epic_id: None,
                    epic_name: None,
                    title: "Disabled C".to_string(),
                    agent: "codex".to_string(),
                    stop_reason: "disconnected".to_string(),
                    reason_label: "接続断".to_string(),
                    question_summary: "stream disconnected".to_string(),
                    last_action_text: None,
                    pr_number: None,
                    pr_url: None,
                    waiting_ms: 999_000,
                    blocked_work_count: 5,
                    priority_score: 999,
                }],
            );
        }

        let eval_raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/evaluate", "{}");
        let eval_json = JsonValue::parse(&eval_raw).expect("eval json");
        assert_eq!(
            eval_json
                .pointer("/decision/permittedProjectCount")
                .and_then(JsonValue::as_u64),
            Some(2)
        );
        assert_eq!(
            eval_json
                .pointer("/decision/topCandidate/projectId")
                .and_then(JsonValue::as_str),
            Some("proj-b")
        );
        assert_eq!(
            eval_json
                .pointer("/decision/topCandidate/actionKind")
                .and_then(JsonValue::as_str),
            Some("confirm_near_completion")
        );
        assert_eq!(
            eval_json
                .pointer("/decision/topCandidate/executableAutonomously")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        let candidates = eval_json
            .get("candidates")
            .and_then(JsonValue::as_array)
            .expect("candidates");
        assert_eq!(candidates.len(), 2);
        assert!(candidates
            .iter()
            .all(|c| c.get("projectId").and_then(JsonValue::as_str) != Some("proj-c")));
        assert_eq!(
            candidates[1].get("actionKind").and_then(JsonValue::as_str),
            Some("auto_resume")
        );
        assert_eq!(
            candidates[1]
                .get("executableAutonomously")
                .and_then(JsonValue::as_bool),
            Some(false)
        );

        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&repo_a);
        let _ = fs::remove_dir_all(&repo_b);
        let _ = fs::remove_dir_all(&repo_c);
    }

    #[test]
    fn test_chia_respects_permissions_and_deduplicates_history() {
        let home = make_temp_dir("chia-perm");
        let repo = make_temp_dir("chia-perm-repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let _mock_llm = crate::chia_bots::tests::install_mock_chia_llm_for_test(&state, "chia-dedup-llm");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-obs",
                "Observe Only",
                &repo,
                true,
                ResidentPermission::Observe,
            ));
        }
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.attention_by_project.insert(
                "proj-obs".to_string(),
                vec![ResidentAttentionItem {
                    project_id: "proj-obs".to_string(),
                    project_name: "Observe Only".to_string(),
                    session_id: "sess-obs".to_string(),
                    kind: "quick_session".to_string(),
                    epic_id: None,
                    epic_name: None,
                    title: "Needs Human".to_string(),
                    agent: "codex".to_string(),
                    stop_reason: "disconnected".to_string(),
                    reason_label: "接続断".to_string(),
                    question_summary: "disconnected".to_string(),
                    last_action_text: None,
                    pr_number: None,
                    pr_url: None,
                    waiting_ms: 30_000,
                    blocked_work_count: 1,
                    priority_score: 40,
                }],
            );
        }

        let r1 = LocalBridgeServer::route_request(&state, "POST", "/api/chia/evaluate", "{}");
        let j1 = JsonValue::parse(&r1).expect("j1");
        assert_eq!(
            j1.pointer("/decision/topCandidate/actionKind")
                .and_then(JsonValue::as_str),
            Some("escalate_attention")
        );
        assert_eq!(
            j1.pointer("/decision/topCandidate/executableAutonomously")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            j1.pointer("/decision/state").and_then(JsonValue::as_str),
            Some("waiting_human")
        );

        let _ = LocalBridgeServer::route_request(&state, "POST", "/api/chia/evaluate", "{}");
        let hist_raw = LocalBridgeServer::route_request(&state, "GET", "/api/chia/history", "");
        let hist_json = JsonValue::parse(&hist_raw).expect("hist json");
        let hist = hist_json
            .get("history")
            .and_then(JsonValue::as_array)
            .expect("history array");
        assert_eq!(hist.len(), 1);

        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_chia_runs_headlessly_without_ui_on_empty_workspace() {
        let repo = make_temp_dir("chia-headless");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        state.tick_resident_agents();

        let status_raw = LocalBridgeServer::route_request(&state, "GET", "/api/chia/status", "");
        let status_json = JsonValue::parse(&status_raw).expect("status json");
        assert_eq!(status_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert_eq!(
            status_json
                .pointer("/decision/state")
                .and_then(JsonValue::as_str),
            Some("disabled")
        );
        assert_eq!(
            status_json
                .pointer("/decision/permittedProjectCount")
                .and_then(JsonValue::as_u64),
            Some(0)
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_chia_e2e_autonomous_delegation_karte_growth_and_boundaries() {
        let repo_a = make_temp_dir("chia-e2e-a");
        let repo_b = make_temp_dir("chia-e2e-b");
        fs::create_dir_all(repo_a.join(".chiasma")).expect("mkdir a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("mkdir b");

        let state = DesktopAppState::with_workspace_override(&repo_a.to_string_lossy(), true);
        let _mock_llm = crate::chia_bots::tests::install_mock_chia_llm_for_test(&state, "chia-e2e-llm");
        let hold_flag = _mock_llm.join("bin/hold.flag");
        fs::write(&hold_flag, "hold").expect("hold");
        let chiasma_home = state.chiasma_home_dir();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut pa = make_project(
                "e2e-a",
                "Project A",
                &repo_a,
                true,
                ResidentPermission::AutoFix,
            );
            pa.instructions = "Run tests before PR".to_string();
            reg.projects.push(pa);
            reg.projects.push(make_project(
                "e2e-b",
                "Project B (Observe)",
                &repo_b,
                true,
                ResidentPermission::Observe,
            ));
        }

        fs::write(
            repo_a.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"s-e2e-1","title":"E2E Session","agent":"codex","status":"idle"},{"id":"s-e2e-2","title":"E2E Session 2","agent":"codex","status":"idle"}]}"#,
        )
        .expect("write ws");

        // 1. UI-disconnected tick + objective intake -> auto role assignment (researcher -> developer -> qa)
        state.tick_resident_agents();
        let d_raw = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"e2e-a","sessionId":"s-e2e-1","objective":"CI失敗を修正する"}"#,
        );
        let d_json = JsonValue::parse(&d_raw).expect("delegate");
        let tasks = d_json.get("tasks").and_then(JsonValue::as_array).expect("tasks");
        assert_eq!(tasks.len(), 3);

        // 2. Duplicate delegation is prevented
        let d_dup = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"e2e-a","sessionId":"s-e2e-1","objective":"CI失敗を修正する"}"#,
        );
        assert_eq!(
            JsonValue::parse(&d_dup)
                .expect("dup")
                .get("tasks")
                .and_then(JsonValue::as_array)
                .expect("arr")
                .len(),
            0
        );

        // 3. Unverified complete without real process completion is rejected; aborting with success:false is allowed
        for t in tasks {
            let tid = t.get("id").and_then(JsonValue::as_str).expect("tid");
            let fake_ok = JsonObjectBuilder::new()
                .str("taskId", tid)
                .bool_val("success", true)
                .str("summary", "完了")
                .build_string();
            let fc_raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/complete", &fake_ok);
            assert_eq!(
                JsonValue::parse(&fc_raw)
                    .expect("fc")
                    .get("status")
                    .and_then(JsonValue::as_str),
                Some("error"),
                "tid={tid}, fc_raw={fc_raw}"
            );
            let abort_body = JsonObjectBuilder::new()
                .str("taskId", tid)
                .bool_val("success", false)
                .str("summary", "中断")
                .build_string();
            let c_raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/complete", &abort_body);
            assert_eq!(
                JsonValue::parse(&c_raw)
                    .expect("c")
                    .get("status")
                    .and_then(JsonValue::as_str),
                Some("ok")
            );
        }
        let _ = fs::remove_file(&hold_flag);

        // 4. Permission downgrade on Project A (AutoFix -> Observe) restricts new delegation to read-only Researcher
        {
            let mut reg = lock_or_recover(&state.project_registry);
            if let Some(pa) = reg.projects.iter_mut().find(|p| p.id == "e2e-a") {
                pa.resident_agent.permission = ResidentPermission::Observe;
            }
        }
        let d_down = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"e2e-a","sessionId":"s-e2e-2","objective":"CI失敗を修正する"}"#,
        );
        let down_json = JsonValue::parse(&d_down).expect("down");
        let down_tasks = down_json
            .get("tasks")
            .and_then(JsonValue::as_array)
            .expect("arr");
        assert_eq!(down_tasks.len(), 1);
        assert_eq!(
            down_tasks[0].get("role").and_then(JsonValue::as_str),
            Some("researcher")
        );

        // 5. Karte update, learning stop, deletion, and growth policy evaluation
        let k_raw = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/karte/entry",
            r#"{"category":"good_habit","topic":"e2e_habit","observation":"小単位で検証する習慣"}"#,
        );
        let kid = JsonValue::parse(&k_raw)
            .expect("k")
            .pointer("/entry/id")
            .and_then(JsonValue::as_str)
            .expect("kid")
            .to_string();
        let _ = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/karte/learning",
            r#"{"enabled":false}"#,
        );
        let del_body = JsonObjectBuilder::new().str("id", &kid).build_string();
        let _ = LocalBridgeServer::route_request(&state, "POST", "/api/chia/karte/delete", &del_body);

        let _ = LocalBridgeServer::route_request(&state, "POST", "/api/chia/pause", r#"{"paused":true}"#);
        drop(state);

        // 6. Restart persistence check
        let reloaded = crate::resident_agent::ResidentAgentManager::load(&chiasma_home);
        assert!(reloaded.runtime.global_paused);
        assert!(!reloaded.chia.karte.learning_enabled);
        assert!(reloaded.chia.karte.entries.is_empty());
        assert!(!reloaded.chia.bots.tasks.is_empty());

        let _ = fs::remove_dir_all(&repo_a);
        let _ = fs::remove_dir_all(&repo_b);
    }

    #[test]
    fn test_chia_real_resident_signals_unify_stop_reasons_and_drive_growth() {
        let repo = make_temp_dir("chia-real-signals");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let _mock_llm = crate::chia_bots::tests::install_mock_chia_llm_for_test(&state, "chia-signals-llm");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut proj = make_project(
                "proj-real",
                "Real Signals",
                &repo,
                true,
                ResidentPermission::AutoFix,
            );
            // Even with project knowledge present, growth must NOT treat knowledge.len() as Harness² lessons.
            proj.knowledge.push(crate::projects::ProjectKnowledgeItem {
                id: "pk-1".to_string(),
                key: "k1".to_string(),
                title: "t1".to_string(),
                kind: "memo".to_string(),
                content: "c1".to_string(),
                source_epic_id: None,
                updated_at_epoch: 10,
            });
            reg.projects.push(proj);
        }
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            for ts in [100, 110] {
                mgr.chia.karte.learn_inferred_with_key(
                    crate::chia_karte::KarteCategory::ImprovableHabit,
                    "parallel_task_load",
                    "",
                    "",
                    "",
                    &format!("k-{ts}"),
                    ts,
                );
            }
            mgr.attention_by_project.insert(
                "proj-real".to_string(),
                vec![
                    ResidentAttentionItem {
                        project_id: "proj-real".to_string(),
                        project_name: "Real Signals".to_string(),
                        session_id: "sess-ci-conflict".to_string(),
                        kind: "quick_session".to_string(),
                        epic_id: None,
                        epic_name: None,
                        title: "PR Conflict".to_string(),
                        agent: "codex".to_string(),
                        stop_reason: "ci_or_conflict".to_string(),
                        reason_label: "CI失敗/競合".to_string(),
                        question_summary: "自動修正可".to_string(),
                        last_action_text: None,
                        pr_number: Some(55),
                        pr_url: None,
                        waiting_ms: 180_000,
                        blocked_work_count: 1,
                        priority_score: 70,
                    },
                    ResidentAttentionItem {
                        project_id: "proj-real".to_string(),
                        project_name: "Real Signals".to_string(),
                        session_id: "sess-nodiff".to_string(),
                        kind: "quick_session".to_string(),
                        epic_id: None,
                        epic_name: None,
                        title: "No Diff Confirm".to_string(),
                        agent: "codex".to_string(),
                        stop_reason: "no_diff_confirm".to_string(),
                        reason_label: "差分なし確認".to_string(),
                        question_summary: "完了確認待ち".to_string(),
                        last_action_text: None,
                        pr_number: None,
                        pr_url: None,
                        waiting_ms: 120_000,
                        blocked_work_count: 1,
                        priority_score: 60,
                    },
                ],
            );
        }

        // First evaluation: 0 real Harness² lessons -> policy must NOT activate yet
        let e1_raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/evaluate", "{}");
        let e1 = JsonValue::parse(&e1_raw).expect("e1");
        let cands1 = e1.get("candidates").and_then(JsonValue::as_array).expect("cands1");
        assert!(cands1.iter().any(|c| {
            c.get("stopReason").and_then(JsonValue::as_str) == Some("ci_or_conflict")
                && c.get("actionKind").and_then(JsonValue::as_str) == Some("auto_fix_pr")
        }));
        assert!(cands1.iter().any(|c| {
            c.get("stopReason").and_then(JsonValue::as_str) == Some("no_diff_confirm")
                && c.get("actionKind").and_then(JsonValue::as_str) == Some("confirm_near_completion")
        }));
        // Pre-execution decision must NOT be recorded as "acted"
        let hist_raw = LocalBridgeServer::route_request(&state, "GET", "/api/chia/history", "");
        let hist = JsonValue::parse(&hist_raw).expect("hist");
        let first_outcome = hist
            .pointer("/history/0/outcome")
            .and_then(JsonValue::as_str);
        assert_ne!(first_outcome, Some("acted"));

        let g1 = JsonValue::parse(&LocalBridgeServer::route_request(&state, "GET", "/api/chia/growth", ""))
            .expect("g1");
        assert_eq!(g1.pointer("/metrics/maxWaitMs").and_then(JsonValue::as_u64), Some(180_000));
        assert_eq!(g1.get("policies").and_then(JsonValue::as_array).expect("p").len(), 0);

        // Now add a real Harness² lesson and re-evaluate -> growth policy activates!
        {
            let mut hp = lock_or_recover(&state.harness_profile);
            hp.lessons.push(agent_kanban_core::harness2::HarnessLesson {
                id: "lesson-real-e2e".to_string(),
                target_component: agent_kanban_core::harness2::HarnessComponentKind::Guardrails,
                trigger_source: "test".to_string(),
                summary: "Verify before merge".to_string(),
                applied_patch: String::new(),
                created_at: "2026-12-16T00:00:00Z".to_string(),
            });
        }
        let _ = LocalBridgeServer::route_request(&state, "POST", "/api/chia/evaluate", "{}");
        let g2 = JsonValue::parse(&LocalBridgeServer::route_request(&state, "GET", "/api/chia/growth", ""))
            .expect("g2");
        assert_eq!(g2.get("policies").and_then(JsonValue::as_array).expect("p").len(), 1);
        assert_eq!(g2.get("activeNearCompletionBoost").and_then(JsonValue::as_u64), Some(30));

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_apply_llm_evaluation_rejects_mismatches_same_pr_collision_and_invalid_state_actions() {
        let mut coord = ChiaCoordinator::default();
        let proj = make_project("p1", "P1", Path::new("/tmp/p1"), true, ResidentPermission::AutoFix);
        let rt = BTreeMap::new();
        let inf = HashSet::new();

        let make_cand = |sid: &str, pr: Option<u64>, stop: &str, perm: &str| ChiaCandidate {
            project_id: "p1".to_string(),
            project_name: "P1".to_string(),
            session_id: sid.to_string(),
            kind: "quick_session".to_string(),
            epic_id: None,
            epic_name: None,
            title: sid.to_string(),
            permission: perm.to_string(),
            action_kind: ChiaActionKind::EscalateAttention,
            executable_autonomously: false,
            reason: String::new(),
            factors: ChiaPriorityFactors::default(),
            pr_number: pr,
            pr_url: None,
            stop_reason: stop.to_string(),
            waiting_ms: 1000,
            blocked_work_count: 1,
        };

        let c_ci = make_cand("s1", Some(42), "ci_or_conflict", "auto_fix");
        let c_confirm = make_cand("s1", Some(42), "no_diff_confirm", "auto_fix");
        let c_disc = make_cand("s2", None, "disconnected", "auto_resume");
        let c_obs = make_cand("s3", None, "disconnected", "observe");

        // Same PR with different stop reasons must have distinct candidate_key()
        assert_ne!(c_ci.candidate_key(), c_confirm.candidate_key());
        let cands = vec![c_ci.clone(), c_confirm.clone(), c_disc.clone(), c_obs.clone()];

        // 1. Key/sessionId mismatch rejected
        let bad_mismatch = format!(
            r#"{{"summary":"s","selectedCandidateKey":"{}","selectedSessionId":"s2","actionKind":"auto_fix_pr","reason":"r"}}"#,
            c_ci.candidate_key()
        );
        assert!(coord
            .apply_llm_evaluation(&bad_mismatch, std::slice::from_ref(&proj), &rt, &inf, cands.clone(), "fp".to_string(), 0, false, 100)
            .is_err());

        // 2. Non-existent candidate rejected
        let bad_missing = r#"{"summary":"s","selectedCandidateKey":"p1:missing:0:disconnected","selectedSessionId":"missing","actionKind":"auto_resume","reason":"r"}"#;
        assert!(coord
            .apply_llm_evaluation(bad_missing, std::slice::from_ref(&proj), &rt, &inf, cands.clone(), "fp".to_string(), 0, false, 100)
            .is_err());

        // 3. State-incompatible action rejected (auto_fix_pr on disconnected, auto_resume on no_diff_confirm)
        let bad_state_fix = format!(
            r#"{{"summary":"s","selectedCandidateKey":"{}","selectedSessionId":"s2","actionKind":"auto_fix_pr","reason":"r"}}"#,
            c_disc.candidate_key()
        );
        assert!(coord
            .apply_llm_evaluation(&bad_state_fix, std::slice::from_ref(&proj), &rt, &inf, cands.clone(), "fp".to_string(), 0, false, 100)
            .is_err());

        let bad_state_resume = format!(
            r#"{{"summary":"s","selectedCandidateKey":"{}","selectedSessionId":"s1","actionKind":"auto_resume","reason":"r"}}"#,
            c_confirm.candidate_key()
        );
        assert!(coord
            .apply_llm_evaluation(&bad_state_resume, std::slice::from_ref(&proj), &rt, &inf, cands.clone(), "fp".to_string(), 0, false, 100)
            .is_err());

        // 4. Permission-incompatible action rejected (auto_resume on observe)
        let bad_perm = format!(
            r#"{{"summary":"s","selectedCandidateKey":"{}","selectedSessionId":"s3","actionKind":"auto_resume","reason":"r"}}"#,
            c_obs.candidate_key()
        );
        assert!(coord
            .apply_llm_evaluation(&bad_perm, std::slice::from_ref(&proj), &rt, &inf, cands.clone(), "fp".to_string(), 0, false, 100)
            .is_err());

        // 5. Monitor keeps executable_autonomously = false across all candidates
        let monitor_ok = format!(
            r#"{{"summary":"監視のみ","selectedCandidateKey":"{}","selectedSessionId":"s2","actionKind":"monitor","reason":"r"}}"#,
            c_disc.candidate_key()
        );
        coord
            .apply_llm_evaluation(&monitor_ok, &[proj], &rt, &inf, vec![c_disc], "fp".to_string(), 0, false, 100)
            .expect("monitor ok");
        assert_eq!(coord.decision.state, ChiaLifecycleState::Monitoring);
        assert!(coord.candidates.iter().all(|c| !c.executable_autonomously));
    }

    #[test]
    fn test_rejects_contradictory_actions_and_invalid_actions_type() {
        let proj = make_project("p1", "P1", Path::new("/tmp/p1"), true, ResidentPermission::AutoFix);
        let item = ResidentAttentionItem {
            project_id: "p1".to_string(),
            project_name: "P1".to_string(),
            session_id: "s1".to_string(),
            kind: "quick".to_string(),
            title: "T1".to_string(),
            agent: "codex".to_string(),
            epic_id: None,
            epic_name: None,
            stop_reason: "disconnected".to_string(),
            reason_label: "切断".to_string(),
            question_summary: "再開".to_string(),
            last_action_text: None,
            pr_number: None,
            pr_url: None,
            waiting_ms: 1000,
            blocked_work_count: 0,
            priority_score: 100,
        };
        let cand = score_attention_candidate(&proj, &item, None);
        let key = cand.candidate_key();
        let rt = BTreeMap::new();
        let inf = HashSet::new();
        let mut coord = ChiaCoordinator::default();

        // 1. Contradiction: top-level monitor vs actions auto_resume for the same candidate
        let contradictory = format!(
            r#"{{"summary":"s","selectedCandidateKey":"{key}","selectedSessionId":"s1","actionKind":"monitor","reason":"r","actions":[{{"candidateKey":"{key}","sessionId":"s1","actionKind":"auto_resume","reason":"r2"}}]}}"#
        );
        let err = coord
            .apply_llm_evaluation(
                &contradictory,
                std::slice::from_ref(&proj),
                &rt,
                &inf,
                vec![cand.clone()],
                "fp1".to_string(),
                0,
                false,
                100,
            )
            .expect_err("contradictory actions must be rejected");
        assert!(err.contains("矛盾"), "err={err}");

        // 2. Invalid actions type (string instead of array)
        let bad_type = format!(
            r#"{{"summary":"s","selectedCandidateKey":"{key}","selectedSessionId":"s1","actionKind":"auto_resume","reason":"r","actions":"auto_resume"}}"#
        );
        let err2 = coord
            .apply_llm_evaluation(
                &bad_type,
                &[proj],
                &rt,
                &inf,
                vec![cand],
                "fp2".to_string(),
                0,
                false,
                101,
            )
            .expect_err("non-array actions must be rejected");
        assert!(err2.contains("配列"), "err2={err2}");
    }

    #[test]
    fn test_human_prompt_episodes_exclude_unselected_autonomous_candidates_and_dedup_across_restart() {
        let proj = make_project("p1", "P1", Path::new("/tmp/p1"), true, ResidentPermission::AutoFix);
        let mk_item = |sid: &str, stop_reason: &str, pr_number: Option<u64>| ResidentAttentionItem {
            project_id: "p1".to_string(),
            project_name: "P1".to_string(),
            session_id: sid.to_string(),
            kind: "quick".to_string(),
            title: format!("T-{sid}"),
            agent: "codex".to_string(),
            epic_id: None,
            epic_name: None,
            stop_reason: stop_reason.to_string(),
            reason_label: "状態".to_string(),
            question_summary: "対応".to_string(),
            last_action_text: None,
            pr_number,
            pr_url: None,
            waiting_ms: 1000,
            blocked_work_count: 0,
            priority_score: 100,
        };

        // 1. 9 autonomous-eligible candidates, LLM selects only 2 -> 0 human prompts
        let nine_cands: Vec<ChiaCandidate> = (1..=9)
            .map(|i| {
                let item = mk_item(&format!("s{i}"), "ci_or_conflict", Some(100 + i));
                score_attention_candidate(&proj, &item, None)
            })
            .collect();
        let c1 = &nine_cands[0];
        let c2 = &nine_cands[1];
        let eval_two_of_nine = format!(
            r#"{{"summary":"2件を実行","selectedCandidateKey":"{}","selectedSessionId":"{}","actionKind":"auto_fix_pr","reason":"r1","actions":[{{"candidateKey":"{}","sessionId":"{}","actionKind":"auto_fix_pr","reason":"r1"}},{{"candidateKey":"{}","sessionId":"{}","actionKind":"auto_fix_pr","reason":"r2"}}]}}"#,
            c1.candidate_key(),
            c1.session_id,
            c1.candidate_key(),
            c1.session_id,
            c2.candidate_key(),
            c2.session_id,
        );
        let rt = BTreeMap::new();
        let inf = HashSet::new();
        let mut coord = ChiaCoordinator::default();
        coord
            .apply_llm_evaluation(
                &eval_two_of_nine,
                std::slice::from_ref(&proj),
                &rt,
                &inf,
                nine_cands,
                "fp-9of2".to_string(),
                0,
                false,
                100,
            )
            .expect("9中2件の選択は成功するはず");
        assert_eq!(coord.growth.metrics.human_prompt_count, 0);
        assert_eq!(
            coord.candidates.iter().filter(|c| c.executable_autonomously).count(),
            2
        );

        // 2. Actual human-waiting (ConfirmNearCompletion + EscalateAttention) ARE counted once
        let c_confirm = score_attention_candidate(&proj, &mk_item("s-confirm", "pr_merged", Some(201)), None);
        let c_wait = score_attention_candidate(&proj, &mk_item("s-wait", "needs_input", None), None);
        let c_auto_held = score_attention_candidate(&proj, &mk_item("s-auto", "disconnected", None), None);
        let mixed = vec![c_confirm.clone(), c_wait.clone(), c_auto_held.clone()];
        let eval_mixed = format!(
            r#"{{"summary":"確認待ち","selectedCandidateKey":"{}","selectedSessionId":"s-confirm","actionKind":"confirm_near_completion","reason":"merged"}}"#,
            c_confirm.candidate_key()
        );
        coord
            .apply_llm_evaluation(
                &eval_mixed,
                std::slice::from_ref(&proj),
                &rt,
                &inf,
                mixed.clone(),
                "fp-mixed".to_string(),
                0,
                false,
                105,
            )
            .expect("mixed ok");
        assert_eq!(coord.growth.metrics.human_prompt_count, 2);

        // 3. Simulated restart: same episodes are NOT double-counted
        let restart_dir = std::env::temp_dir().join(format!(
            "chia-prompt-restart-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&restart_dir).expect("mkdir");
        coord.save(&restart_dir).expect("save");
        let mut restored = ChiaCoordinator::load(&restart_dir);
        let _ = std::fs::remove_dir_all(&restart_dir);
        restored
            .apply_llm_evaluation(
                &eval_mixed,
                std::slice::from_ref(&proj),
                &rt,
                &inf,
                mixed,
                "fp-mixed-2".to_string(),
                0,
                false,
                110,
            )
            .expect("restored ok");
        assert_eq!(restored.growth.metrics.human_prompt_count, 2);

        // 4. LLM inference failure escalates autonomous candidates -> counted once per episode
        restored.apply_llm_evaluation_failure(
            std::slice::from_ref(&proj),
            vec![c_auto_held],
            "timeout",
            false,
            120,
        );
        assert_eq!(restored.growth.metrics.human_prompt_count, 3);
    }

    fn assert_activity_phase(
        val: &JsonValue,
        expected_phase: &str,
        expected_active: bool,
        expected_bot_count: u64,
    ) {
        assert_eq!(val.get("phase").and_then(JsonValue::as_str), Some(expected_phase));
        assert_eq!(val.get("isActive").and_then(JsonValue::as_bool), Some(expected_active));
        assert_eq!(val.get("activeBotCount").and_then(JsonValue::as_u64), Some(expected_bot_count));
    }

    #[test]
    fn test_chia_activity_snapshot_phases_and_safety_precedence() {
        let mut coord = ChiaCoordinator::default();
        let inf = HashSet::new();

        coord.decision.state = ChiaLifecycleState::Disabled;
        coord.decision.permitted_project_count = 0;
        let disabled = coord.build_activity_json_value(false, true, true, &inf, 1000);
        assert_activity_phase(&disabled, "disabled", false, 0);

        coord.decision.state = ChiaLifecycleState::Monitoring;
        coord.decision.permitted_project_count = 1;
        assert_activity_phase(&coord.build_activity_json_value(false, false, false, &inf, 1000), "monitoring", false, 0);
        assert_activity_phase(&coord.build_activity_json_value(false, true, false, &inf, 1000), "judging", true, 0);
        assert_activity_phase(&coord.build_activity_json_value(false, false, true, &inf, 1000), "delegating", true, 0);

        let mut inf_active = HashSet::new();
        inf_active.insert("p1".to_string());
        coord.bots.tasks.push(crate::chia_bots::ChiaBotTask {
            id: "b1".to_string(),
            plan_id: "plan1".to_string(),
            bot_id: "bot1".to_string(),
            project_id: "p1".to_string(),
            session_id: "s1".to_string(),
            role: crate::chia_bots::ChiaBotRole::Developer,
            objective: "テスト修正".to_string(),
            required_permission: crate::projects::ResidentPermission::AutoFix,
            agent_override: None,
            depends_on: Vec::new(),
            status: "running".to_string(),
            paused_by_global: false,
            retry_count: 0,
            worktree_path: None,
            branch: None,
            commit_sha: None,
            execution_session_id: None,
            execution_pid: None,
            turn_seq: None,
            started_at_epoch: Some(990),
            result_summary: None,
            error_message: None,
            updated_at_epoch: 990,
        });
        let executing = coord.build_activity_json_value(false, false, false, &inf_active, 1000);
        assert_activity_phase(&executing, "executing", true, 1);
        assert_eq!(executing.get("targetProjectId").and_then(JsonValue::as_str), Some("p1"));

        let paused = coord.build_activity_json_value(true, true, true, &inf_active, 1000);
        assert_activity_phase(&paused, "paused", false, 0);
    }

    #[test]
    fn test_chia_activity_snapshot_completion_recency() {
        let mut coord = ChiaCoordinator::default();
        let inf = HashSet::new();
        coord.decision.state = ChiaLifecycleState::Monitoring;
        coord.decision.permitted_project_count = 1;
        coord.push_history(
            950,
            "outcome",
            Some("p1"),
            Some("P1"),
            Some("s1"),
            "auto_fix_pr",
            "PR修正を完了",
            "完了",
            "acted",
        );

        let recent = coord.build_activity_json_value(false, false, false, &inf, 1020);
        assert_activity_phase(&recent, "completed", false, 0);
        assert_eq!(
            recent.get("latestOutcome").and_then(|v| v.get("isRecent")).and_then(JsonValue::as_bool),
            Some(true)
        );

        let stale = coord.build_activity_json_value(false, false, false, &inf, 1200);
        assert_activity_phase(&stale, "monitoring", false, 0);
        assert_eq!(
            stale.get("latestOutcome").and_then(|v| v.get("isRecent")).and_then(JsonValue::as_bool),
            Some(false)
        );
    }

    fn make_test_bot_task(
        id: &str,
        project_id: &str,
        status: &str,
        objective: &str,
    ) -> crate::chia_bots::ChiaBotTask {
        crate::chia_bots::ChiaBotTask {
            id: id.to_string(),
            plan_id: "plan-1".to_string(),
            bot_id: format!("bot-{id}"),
            project_id: project_id.to_string(),
            session_id: format!("s-{project_id}"),
            role: crate::chia_bots::ChiaBotRole::Developer,
            objective: objective.to_string(),
            required_permission: crate::projects::ResidentPermission::AutoFix,
            agent_override: None,
            depends_on: Vec::new(),
            status: status.to_string(),
            paused_by_global: false,
            retry_count: 0,
            worktree_path: None,
            branch: None,
            commit_sha: None,
            execution_session_id: None,
            execution_pid: None,
            turn_seq: None,
            started_at_epoch: Some(990),
            result_summary: None,
            error_message: None,
            updated_at_epoch: 990,
        }
    }

    #[test]
    fn test_chia_activity_distinguishes_queued_awaiting_approval_and_ignores_plan_launch_history() {
        let mut coord = ChiaCoordinator::default();
        let inf = HashSet::new();
        coord.decision.state = ChiaLifecycleState::Monitoring;
        coord.decision.permitted_project_count = 1;

        // 1. Delegation plan & launch notifications must NOT be treated as latestOutcome / completed
        coord.push_history(
            995,
            "bot_delegated",
            Some("p1"),
            Some("Project 1"),
            Some("s1"),
            "delegate_bots",
            "Chia が 2 件の派生Botタスクを計画しました",
            "委任",
            "acted",
        );
        coord.push_history(
            996,
            "action_executed",
            Some("p1"),
            Some("Project 1"),
            Some("s1"),
            "resident_tick",
            "自動実行を起動",
            "許可済みプロジェクトでの自動実行を起動",
            "acted",
        );

        // 2. Queued (dependency-waiting) bot must NOT be reported as executing
        coord.bots.tasks.push(make_test_bot_task("t-queued", "p1", "queued", "依存待ちタスク"));
        let queued_act = coord.build_activity_json_value(false, false, false, &inf, 1000);
        assert_activity_phase(&queued_act, "monitoring", false, 1);
        assert!(queued_act.get("latestOutcome").is_none());

        // 3. awaiting_approval bot must surface as waiting_human
        coord.bots.tasks.push(make_test_bot_task("t-wait", "p1", "awaiting_approval", "破壊的操作の承認待ち"));
        let wait_act = coord.build_activity_json_value(false, false, false, &inf, 1000);
        assert_activity_phase(&wait_act, "waiting_human", false, 2);

        // 4. Synthesis completion DOES count as latestOutcome / completed when bots finish
        coord.bots.tasks.clear();
        coord.push_history(
            1005,
            "synthesis",
            Some("p1"),
            Some("Project 1"),
            Some("s1"),
            "synthesize_bots",
            "全派生Botの結果を統合しました",
            "完了",
            "ok",
        );
        let synth_act = coord.build_activity_json_value(false, false, false, &inf, 1010);
        assert_activity_phase(&synth_act, "completed", false, 0);
        assert_eq!(
            synth_act
                .get("latestOutcome")
                .and_then(|v| v.get("summary"))
                .and_then(JsonValue::as_str),
            Some("全派生Botの結果を統合しました")
        );
    }

    #[test]
    fn test_chia_activity_multi_project_target_consistency() {
        let mut coord = ChiaCoordinator::default();
        let inf = HashSet::new();
        coord.decision.state = ChiaLifecycleState::Monitoring;
        coord.decision.permitted_project_count = 2;
        coord.candidates.push(ChiaCandidate {
            project_id: "p1".to_string(),
            project_name: "Project One".to_string(),
            session_id: "s1".to_string(),
            kind: "quick".to_string(),
            epic_id: None,
            epic_name: None,
            title: "P1 Task".to_string(),
            permission: "auto_fix".to_string(),
            action_kind: ChiaActionKind::Monitor,
            executable_autonomously: true,
            reason: "監視中".to_string(),
            factors: ChiaPriorityFactors::default(),
            pr_number: None,
            pr_url: None,
            stop_reason: "needs_input".to_string(),
            waiting_ms: 0,
            blocked_work_count: 0,
        });
        coord.candidates.push(ChiaCandidate {
            project_id: "p2".to_string(),
            project_name: "Project Two".to_string(),
            session_id: "s2".to_string(),
            kind: "quick".to_string(),
            epic_id: None,
            epic_name: None,
            title: "P2 Task".to_string(),
            permission: "auto_fix".to_string(),
            action_kind: ChiaActionKind::Monitor,
            executable_autonomously: false,
            reason: "".to_string(),
            factors: ChiaPriorityFactors::default(),
            pr_number: None,
            pr_url: None,
            stop_reason: "".to_string(),
            waiting_ms: 0,
            blocked_work_count: 0,
        });
        coord.decision.top_candidate = coord.candidates.first().cloned();

        // Unstarted executable_autonomously candidate must NOT force executing
        let idle_act = coord.build_activity_json_value(false, false, false, &inf, 1000);
        assert_activity_phase(&idle_act, "monitoring", false, 0);

        // Running bot on p2 must resolve targetProjectId="p2" AND targetProjectName="Project Two"
        coord.bots.tasks.push(make_test_bot_task("t-p2", "p2", "running", "P2のバグ修正"));
        let exec_act = coord.build_activity_json_value(false, false, false, &inf, 1000);
        assert_activity_phase(&exec_act, "executing", true, 1);
        assert_eq!(exec_act.get("targetProjectId").and_then(JsonValue::as_str), Some("p2"));
        assert_eq!(exec_act.get("targetProjectName").and_then(JsonValue::as_str), Some("Project Two"));
        assert_eq!(exec_act.get("workSummary").and_then(JsonValue::as_str), Some("P2のバグ修正 (developer)"));
    }

    #[test]
    fn test_chia_activity_partial_or_full_failure_never_reports_completed() {
        let mut coord = ChiaCoordinator::default();
        let inf = HashSet::new();
        coord.decision.state = ChiaLifecycleState::Monitoring;
        coord.decision.permitted_project_count = 1;

        coord.push_history(
            1000,
            "synthesis",
            Some("p1"),
            Some("Project One"),
            Some("s1"),
            "synthesize_bots",
            "派生Bot 1/2件が失敗: 統合結果",
            "失敗あり",
            "partial_failure",
        );
        let partial = coord.build_activity_json_value(false, false, false, &inf, 1010);
        assert_activity_phase(&partial, "waiting_human", false, 0);
        assert_eq!(
            partial.get("latestOutcome").and_then(|v| v.get("outcome")).and_then(JsonValue::as_str),
            Some("partial_failure")
        );

        coord.push_history(
            1015,
            "synthesis",
            Some("p1"),
            Some("Project One"),
            Some("s1"),
            "synthesize_bots",
            "派生Bot全2件が失敗",
            "全失敗",
            "failed",
        );
        let failed = coord.build_activity_json_value(false, false, false, &inf, 1020);
        assert_activity_phase(&failed, "waiting_human", false, 0);
        assert_eq!(
            failed.get("latestOutcome").and_then(|v| v.get("outcome")).and_then(JsonValue::as_str),
            Some("failed")
        );
    }

    #[test]
    fn test_chia_activity_delegating_targets_active_delegation_and_never_leaks_top_candidate() {
        let mut coord = ChiaCoordinator::default();
        let inf = HashSet::new();
        coord.decision.state = ChiaLifecycleState::Monitoring;
        coord.decision.permitted_project_count = 2;
        coord.candidates.push(ChiaCandidate {
            project_id: "p1".to_string(),
            project_name: "Project One".to_string(),
            session_id: "s-top".to_string(),
            kind: "quick".to_string(),
            epic_id: None,
            epic_name: None,
            title: "無関係な最優先候補".to_string(),
            permission: "auto_fix".to_string(),
            action_kind: ChiaActionKind::Monitor,
            executable_autonomously: true,
            reason: "最優先候補の理由".to_string(),
            factors: ChiaPriorityFactors::default(),
            pr_number: None,
            pr_url: None,
            stop_reason: "needs_input".to_string(),
            waiting_ms: 0,
            blocked_work_count: 0,
        });
        coord.decision.top_candidate = coord.candidates.first().cloned();

        // 1) Same project, different session
        let same_proj_other_sess = ChiaActiveDelegation {
            id: 1,
            project_id: "p1".to_string(),
            project_name: None,
            session_id: "s-delegate".to_string(),
            title: Some("別セッションの依頼".to_string()),
            rationale: Some("委任計画を作成中: 別セッションの依頼".to_string()),
            work_summary: "別セッションの依頼 の委任計画を作成中".to_string(),
        };
        let act1 = coord.build_activity_json_value_with_runs_and_delegation(
            false,
            false,
            true,
            &inf,
            &[],
            Some(&same_proj_other_sess),
            1000,
        );
        assert_activity_phase(&act1, "delegating", true, 0);
        assert_eq!(act1.get("targetProjectId").and_then(JsonValue::as_str), Some("p1"));
        assert_eq!(act1.get("targetProjectName").and_then(JsonValue::as_str), Some("Project One"));
        assert_eq!(act1.get("targetSessionId").and_then(JsonValue::as_str), Some("s-delegate"));
        assert_eq!(act1.get("targetTitle").and_then(JsonValue::as_str), Some("別セッションの依頼"));
        assert_eq!(act1.get("rationale").and_then(JsonValue::as_str), Some("委任計画を作成中: 別セッションの依頼"));
        assert_eq!(act1.get("workSummary").and_then(JsonValue::as_str), Some("別セッションの依頼 の委任計画を作成中"));

        // 2) Different project
        let other_proj = ChiaActiveDelegation {
            id: 2,
            project_id: "p2".to_string(),
            project_name: Some("Project Two".to_string()),
            session_id: "s-p2".to_string(),
            title: Some("他プロジェクト成果統合".to_string()),
            rationale: Some("派生 Bot 2 件の実行結果を統合中".to_string()),
            work_summary: "派生 Bot の実行結果を統合中 (2件)".to_string(),
        };
        let act2 = coord.build_activity_json_value_with_runs_and_delegation(
            false,
            false,
            true,
            &inf,
            &[],
            Some(&other_proj),
            1005,
        );
        assert_activity_phase(&act2, "delegating", true, 0);
        assert_eq!(act2.get("targetProjectId").and_then(JsonValue::as_str), Some("p2"));
        assert_eq!(act2.get("targetProjectName").and_then(JsonValue::as_str), Some("Project Two"));
        assert_eq!(act2.get("targetSessionId").and_then(JsonValue::as_str), Some("s-p2"));

        // 3) No active_delegation: never fall back to unrelated top_candidate
        let act_none = coord.build_activity_json_value_with_runs_and_delegation(
            false,
            false,
            true,
            &inf,
            &[],
            None,
            1010,
        );
        assert_activity_phase(&act_none, "delegating", true, 0);
        assert_eq!(act_none.get("targetProjectId"), None);
        assert_eq!(act_none.get("targetSessionId"), None);
        assert_eq!(act_none.get("targetTitle"), None);
        assert_eq!(act_none.get("rationale"), None);
    }
}

