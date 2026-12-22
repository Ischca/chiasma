//! Chia self-growth, efficiency intervention policies, and quality-preserving rollback.
//!
//! Integrates abstracted signals from Chia's Karte, Harness² experience count,
//! and derived bot execution outcomes to improve intervention strategies over time
//! without ever expanding `ResidentPermission` or `ChiaOperationPermissions`.

use crate::atomic_write_string;
use crate::chia_bots::ChiaBotTask;
use crate::chia_karte::{ChiaKarteStore, KarteCategory};
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use std::fs;
use std::path::{Path, PathBuf};

const CHIA_GROWTH_FILE: &str = "chia-growth.json";
const MAX_POLICY_HISTORY: usize = 40;
const MAX_NEAR_COMPLETION_BOOST: u64 = 40;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChiaOutcomeMetrics {
    pub avg_completion_secs: u64,
    pub completion_samples: u64,
    pub avg_wait_ms: u64,
    pub max_wait_ms: u64,
    pub human_prompt_count: u64,
    pub stalled_count: u64,
    pub rework_rate_pct: u64,
    pub failure_rate_pct: u64,
    pub quality_score_pct: u64,
}

impl ChiaOutcomeMetrics {
    pub fn to_json_value(&self) -> JsonValue {
        JsonObjectBuilder::new()
            .num_u64("avgCompletionSecs", self.avg_completion_secs)
            .num_u64("completionSamples", self.completion_samples)
            .num_u64("avgWaitMs", self.avg_wait_ms)
            .num_u64("maxWaitMs", self.max_wait_ms)
            .num_u64("humanPromptCount", self.human_prompt_count)
            .num_u64("stalledCount", self.stalled_count)
            .num_u64("reworkRatePct", self.rework_rate_pct)
            .num_u64("failureRatePct", self.failure_rate_pct)
            .num_u64("qualityScorePct", self.quality_score_pct)
            .build()
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        Self {
            avg_completion_secs: v
                .get("avgCompletionSecs")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            completion_samples: v
                .get("completionSamples")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            avg_wait_ms: v.get("avgWaitMs").and_then(JsonValue::as_u64).unwrap_or(0),
            max_wait_ms: v.get("maxWaitMs").and_then(JsonValue::as_u64).unwrap_or(0),
            human_prompt_count: v
                .get("humanPromptCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            stalled_count: v
                .get("stalledCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            rework_rate_pct: v
                .get("reworkRatePct")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            failure_rate_pct: v
                .get("failureRatePct")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            quality_score_pct: v
                .get("qualityScorePct")
                .and_then(JsonValue::as_u64)
                .unwrap_or(100),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChiaPolicyAdjustment {
    pub id: String,
    pub policy_key: String,
    pub description: String,
    pub rationale: String,
    pub active: bool,
    pub rolled_back: bool,
    pub rollback_reason: Option<String>,
    pub baseline_quality_pct: u64,
    pub baseline_failure_rate_pct: u64,
    pub baseline_rework_rate_pct: u64,
    pub near_completion_boost: u64,
    pub parallel_research_enabled: bool,
    pub created_at_epoch: u64,
    pub updated_at_epoch: u64,
}

impl ChiaPolicyAdjustment {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("policyKey", &self.policy_key)
            .str("description", &self.description)
            .str("rationale", &self.rationale)
            .bool_val("active", self.active)
            .bool_val("rolledBack", self.rolled_back)
            .num_u64("baselineQualityPct", self.baseline_quality_pct)
            .num_u64("baselineFailureRatePct", self.baseline_failure_rate_pct)
            .num_u64("baselineReworkRatePct", self.baseline_rework_rate_pct)
            .num_u64("nearCompletionBoost", self.near_completion_boost)
            .bool_val("parallelResearchEnabled", self.parallel_research_enabled)
            .num_u64("createdAtEpoch", self.created_at_epoch)
            .num_u64("updatedAtEpoch", self.updated_at_epoch);
        if let Some(ref reason) = self.rollback_reason {
            b = b.str("rollbackReason", reason);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let policy_key = v.get("policyKey").and_then(JsonValue::as_str)?.to_string();
        Some(Self {
            id,
            policy_key,
            description: v
                .get("description")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            rationale: v
                .get("rationale")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            active: v.get("active").and_then(JsonValue::as_bool).unwrap_or(false),
            rolled_back: v
                .get("rolledBack")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            rollback_reason: v
                .get("rollbackReason")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            baseline_quality_pct: v
                .get("baselineQualityPct")
                .and_then(JsonValue::as_u64)
                .unwrap_or(100),
            baseline_failure_rate_pct: v
                .get("baselineFailureRatePct")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            baseline_rework_rate_pct: v
                .get("baselineReworkRatePct")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            near_completion_boost: v
                .get("nearCompletionBoost")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0)
                .min(MAX_NEAR_COMPLETION_BOOST),
            parallel_research_enabled: v
                .get("parallelResearchEnabled")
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
pub struct ChiaGrowthStore {
    pub metrics: ChiaOutcomeMetrics,
    pub policies: Vec<ChiaPolicyAdjustment>,
    pub sampled_completion_ids: Vec<String>,
    pub recorded_prompt_keys: Vec<String>,
    pub recorded_outcome_keys: Vec<String>,
    pub observed_outcome_total: u64,
    pub observed_rework_count: u64,
    pub observed_failure_count: u64,
    pub next_seq: u64,
}

impl Default for ChiaGrowthStore {
    fn default() -> Self {
        Self {
            metrics: ChiaOutcomeMetrics {
                quality_score_pct: 100,
                ..Default::default()
            },
            policies: Vec::new(),
            sampled_completion_ids: Vec::new(),
            recorded_prompt_keys: Vec::new(),
            recorded_outcome_keys: Vec::new(),
            observed_outcome_total: 0,
            observed_rework_count: 0,
            observed_failure_count: 0,
            next_seq: 0,
        }
    }
}

impl ChiaGrowthStore {
    pub fn file_path(chiasma_home: &Path) -> PathBuf {
        chiasma_home.join(CHIA_GROWTH_FILE)
    }

    pub fn load(chiasma_home: &Path) -> Self {
        let path = Self::file_path(chiasma_home);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(v) = JsonValue::parse(&raw) else {
            return Self::default();
        };
        let metrics = v
            .get("metrics")
            .map(ChiaOutcomeMetrics::from_json_value)
            .unwrap_or_default();
        let policies = v
            .get("policies")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ChiaPolicyAdjustment::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        let sampled_completion_ids = v
            .get("sampledCompletionIds")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let recorded_prompt_keys = v
            .get("recordedPromptKeys")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let recorded_outcome_keys = v
            .get("recordedOutcomeKeys")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let observed_outcome_total = v
            .get("observedOutcomeTotal")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let observed_rework_count = v
            .get("observedReworkCount")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let observed_failure_count = v
            .get("observedFailureCount")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let next_seq = v.get("nextSeq").and_then(JsonValue::as_u64).unwrap_or(0);
        Self {
            metrics,
            policies,
            sampled_completion_ids,
            recorded_prompt_keys,
            recorded_outcome_keys,
            observed_outcome_total,
            observed_rework_count,
            observed_failure_count,
            next_seq,
        }
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        let policies_arr = self
            .policies
            .iter()
            .map(ChiaPolicyAdjustment::to_json_value)
            .collect();
        let sampled_arr = self
            .sampled_completion_ids
            .iter()
            .map(|id| JsonValue::Str(id.clone()))
            .collect();
        let prompt_keys_arr = self
            .recorded_prompt_keys
            .iter()
            .map(|id| JsonValue::Str(id.clone()))
            .collect();
        let outcome_keys_arr = self
            .recorded_outcome_keys
            .iter()
            .map(|id| JsonValue::Str(id.clone()))
            .collect();
        let payload = JsonObjectBuilder::new()
            .num_u64("schemaVersion", 3)
            .num_u64("nextSeq", self.next_seq)
            .val("metrics", self.metrics.to_json_value())
            .val("policies", JsonValue::Array(policies_arr))
            .val("sampledCompletionIds", JsonValue::Array(sampled_arr))
            .val("recordedPromptKeys", JsonValue::Array(prompt_keys_arr))
            .val("recordedOutcomeKeys", JsonValue::Array(outcome_keys_arr))
            .num_u64("observedOutcomeTotal", self.observed_outcome_total)
            .num_u64("observedReworkCount", self.observed_rework_count)
            .num_u64("observedFailureCount", self.observed_failure_count)
            .build_string();
        atomic_write_string(&Self::file_path(chiasma_home), &payload)
            .map_err(|e| format!("chia-growth.json 保存エラー: {e}"))
    }

    pub fn update_wait_metrics(&mut self, wait_ms_samples: &[u64]) {
        if wait_ms_samples.is_empty() {
            self.metrics.avg_wait_ms = 0;
            self.metrics.max_wait_ms = 0;
            return;
        }
        let sum: u64 = wait_ms_samples.iter().copied().sum();
        self.metrics.avg_wait_ms = sum / (wait_ms_samples.len() as u64);
        self.metrics.max_wait_ms = wait_ms_samples.iter().copied().max().unwrap_or(0);
    }

    pub fn update_metrics_from_observations(
        &mut self,
        bot_tasks: &[ChiaBotTask],
        human_prompt_count: u64,
        stalled_count: u64,
        completion_secs_sample: Option<u64>,
    ) {
        self.metrics.human_prompt_count = human_prompt_count;
        self.metrics.stalled_count = stalled_count;

        for t in bot_tasks {
            if t.status == "completed"
                && !self.sampled_completion_ids.iter().any(|id| id == &t.id)
            {
                if let Some(started) = t.started_at_epoch {
                    let elapsed = t.updated_at_epoch.saturating_sub(started);
                    let total = self
                        .metrics
                        .avg_completion_secs
                        .saturating_mul(self.metrics.completion_samples)
                        .saturating_add(elapsed);
                    self.metrics.completion_samples += 1;
                    self.metrics.avg_completion_secs = total / self.metrics.completion_samples;
                    self.sampled_completion_ids.insert(0, t.id.clone());
                    if self.sampled_completion_ids.len() > 100 {
                        self.sampled_completion_ids.truncate(100);
                    }
                }
            }
        }

        if let Some(secs) = completion_secs_sample {
            let total = self
                .metrics
                .avg_completion_secs
                .saturating_mul(self.metrics.completion_samples)
                .saturating_add(secs);
            self.metrics.completion_samples += 1;
            self.metrics.avg_completion_secs = total / self.metrics.completion_samples;
        }

        let finished_tasks = bot_tasks
            .iter()
            .filter(|t| t.status == "completed" || t.status == "failed")
            .count() as u64;
        let total_tasks = finished_tasks.saturating_add(self.observed_outcome_total);
        let retried = (bot_tasks
            .iter()
            .filter(|t| (t.status == "completed" || t.status == "failed") && t.retry_count > 0)
            .count() as u64)
            .saturating_add(self.observed_rework_count);
        let failed = (bot_tasks.iter().filter(|t| t.status == "failed").count() as u64)
            .saturating_add(self.observed_failure_count);
        if let (Some(rework), Some(fail)) = (
            (retried * 100).checked_div(total_tasks),
            (failed * 100).checked_div(total_tasks),
        ) {
            self.metrics.rework_rate_pct = rework.min(100);
            self.metrics.failure_rate_pct = fail.min(100);
            let penalty = (self.metrics.failure_rate_pct * 2 + self.metrics.rework_rate_pct) / 2;
            self.metrics.quality_score_pct = 100u64.saturating_sub(penalty);
        }
    }

    /// Records unique human-prompt events without double-counting recurring ticks for the same event.
    pub fn record_unique_human_prompts(&mut self, event_keys: &[String]) {
        for key in event_keys {
            if key.is_empty() || self.recorded_prompt_keys.iter().any(|k| k == key) {
                continue;
            }
            self.recorded_prompt_keys.insert(0, key.clone());
            if self.recorded_prompt_keys.len() > 200 {
                self.recorded_prompt_keys.truncate(200);
            }
            self.metrics.human_prompt_count = self.metrics.human_prompt_count.saturating_add(1);
        }
    }

    /// Records a unique session/task completion duration sample without double-counting.
    pub fn record_completion_sample(&mut self, completion_key: &str, elapsed_secs: u64) {
        if completion_key.is_empty()
            || self.sampled_completion_ids.iter().any(|id| id == completion_key)
        {
            return;
        }
        let total = self
            .metrics
            .avg_completion_secs
            .saturating_mul(self.metrics.completion_samples)
            .saturating_add(elapsed_secs);
        self.metrics.completion_samples = self.metrics.completion_samples.saturating_add(1);
        self.metrics.avg_completion_secs = total / self.metrics.completion_samples;
        self.sampled_completion_ids
            .insert(0, completion_key.to_string());
        if self.sampled_completion_ids.len() > 200 {
            self.sampled_completion_ids.truncate(200);
        }
    }

    /// Records a unique real execution/rework/failure outcome without double-counting.
    pub fn record_outcome_observation(
        &mut self,
        outcome_key: &str,
        is_rework: bool,
        is_failure: bool,
    ) {
        if outcome_key.is_empty()
            || self.recorded_outcome_keys.iter().any(|k| k == outcome_key)
        {
            return;
        }
        self.recorded_outcome_keys
            .insert(0, outcome_key.to_string());
        if self.recorded_outcome_keys.len() > 200 {
            self.recorded_outcome_keys.truncate(200);
        }
        self.observed_outcome_total = self.observed_outcome_total.saturating_add(1);
        if is_rework {
            self.observed_rework_count = self.observed_rework_count.saturating_add(1);
        }
        if is_failure {
            self.observed_failure_count = self.observed_failure_count.saturating_add(1);
        }
    }

    pub fn format_summary_for_llm(&self) -> String {
        let active_policies: Vec<&str> = self
            .policies
            .iter()
            .filter(|p| p.active)
            .map(|p| p.description.as_str())
            .collect();
        let policy_text = if active_policies.is_empty() {
            "なし".to_string()
        } else {
            active_policies.join(" / ")
        };
        format!(
            "平均待機={}秒 最大待機={}秒 平均完了={}秒(標本{}) 判断要求={}件 滞留={}件 手戻り率={}% 失敗率={}% 品質={}% 有効方針=[{}]",
            self.metrics.avg_wait_ms / 1000,
            self.metrics.max_wait_ms / 1000,
            self.metrics.avg_completion_secs,
            self.metrics.completion_samples,
            self.metrics.human_prompt_count,
            self.metrics.stalled_count,
            self.metrics.rework_rate_pct,
            self.metrics.failure_rate_pct,
            self.metrics.quality_score_pct,
            policy_text
        )
    }

    /// Evaluates active policies against current metrics and rolls back any policy
    /// that degraded quality (higher failure or rework rate), even if prompt count dropped.
    pub fn rollback_if_degraded(&mut self, now_epoch: u64) -> Vec<String> {
        let mut rolled_back_keys = Vec::new();
        for p in &mut self.policies {
            if !p.active {
                continue;
            }
            let failure_worsened =
                self.metrics.failure_rate_pct > p.baseline_failure_rate_pct.saturating_add(10);
            let rework_worsened =
                self.metrics.rework_rate_pct > p.baseline_rework_rate_pct.saturating_add(15);
            let quality_dropped =
                self.metrics.quality_score_pct < p.baseline_quality_pct.saturating_sub(10);
            if failure_worsened || rework_worsened || quality_dropped {
                p.active = false;
                p.rolled_back = true;
                p.rollback_reason = Some(format!(
                    "品質悪化を検知し自動撤回 (品質 {}%->{ }%, 失敗率 {}%->{}%, 手戻り率 {}%->{}%)",
                    p.baseline_quality_pct,
                    self.metrics.quality_score_pct,
                    p.baseline_failure_rate_pct,
                    self.metrics.failure_rate_pct,
                    p.baseline_rework_rate_pct,
                    self.metrics.rework_rate_pct
                ));
                p.updated_at_epoch = now_epoch;
                rolled_back_keys.push(p.policy_key.clone());
            }
        }
        rolled_back_keys
    }

    pub fn manual_rollback(&mut self, policy_id: &str, reason: &str, now_epoch: u64) -> bool {
        let Some(p) = self.policies.iter_mut().find(|p| p.id == policy_id) else {
            return false;
        };
        p.active = false;
        p.rolled_back = true;
        p.rollback_reason = Some(reason.to_string());
        p.updated_at_epoch = now_epoch;
        true
    }

    pub fn synthesize_policy_from_signals(
        &mut self,
        karte: &ChiaKarteStore,
        harness_lesson_count: usize,
        now_epoch: u64,
    ) {
        let has_parallel_habit = karte.entries.iter().any(|e| {
            e.category == KarteCategory::ImprovableHabit
                && e.topic == "parallel_task_load"
                && e.confidence >= 0.4
        });
        let should_activate = (has_parallel_habit
            || self.metrics.stalled_count >= 2
            || self.metrics.max_wait_ms >= 180_000
            || self.metrics.avg_wait_ms >= 120_000)
            && harness_lesson_count > 0
            && self.metrics.failure_rate_pct < 50
            && self.metrics.quality_score_pct >= 60;
        if !should_activate {
            return;
        }
        let policy_key = "prioritize_near_completion_with_parallel_research";
        if self
            .policies
            .iter()
            .any(|p| p.policy_key == policy_key && (p.active || p.rolled_back))
        {
            return;
        }
        self.next_seq += 1;
        let policy = ChiaPolicyAdjustment {
            id: format!("chia-policy-{}", self.next_seq),
            policy_key: policy_key.to_string(),
            description: "完了間近の作業を優先しつつ、独立した調査タスクを並行委任する".to_string(),
            rationale: format!(
                "カルテの作業傾向・滞留 {}件・最大待機 {}秒・Harness²経験 {}件・品質 {}% を統合して効率化方針を適用",
                self.metrics.stalled_count,
                self.metrics.max_wait_ms / 1000,
                harness_lesson_count,
                self.metrics.quality_score_pct
            ),
            active: true,
            rolled_back: false,
            rollback_reason: None,
            baseline_quality_pct: self.metrics.quality_score_pct,
            baseline_failure_rate_pct: self.metrics.failure_rate_pct,
            baseline_rework_rate_pct: self.metrics.rework_rate_pct,
            near_completion_boost: 30,
            parallel_research_enabled: true,
            created_at_epoch: now_epoch,
            updated_at_epoch: now_epoch,
        };
        self.policies.insert(0, policy);
        if self.policies.len() > MAX_POLICY_HISTORY {
            self.policies.truncate(MAX_POLICY_HISTORY);
        }
    }

    pub fn active_near_completion_boost(&self) -> u64 {
        self.policies
            .iter()
            .filter(|p| p.active)
            .map(|p| p.near_completion_boost)
            .sum::<u64>()
            .min(MAX_NEAR_COMPLETION_BOOST)
    }

    pub fn is_parallel_research_enabled(&self) -> bool {
        self.policies
            .iter()
            .any(|p| p.active && p.parallel_research_enabled)
    }

    pub fn build_json(&self) -> String {
        let policies_arr = self
            .policies
            .iter()
            .map(ChiaPolicyAdjustment::to_json_value)
            .collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .num_u64("activeNearCompletionBoost", self.active_near_completion_boost())
            .bool_val("parallelResearchEnabled", self.is_parallel_research_enabled())
            .val("metrics", self.metrics.to_json_value())
            .val("policies", JsonValue::Array(policies_arr))
            .build_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chia_bots::ChiaBotRole;
    use crate::lock_or_recover;
    use crate::projects::{ProjectRecord, ResidentAgentConfig, ResidentPermission};
    use crate::resident_agent::{ResidentAgentManager, ResidentAttentionItem};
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
    fn test_chia_growth_rolls_back_when_quality_degrades_despite_fewer_prompts() {
        let mut growth = ChiaGrowthStore::default();
        let mut karte = ChiaKarteStore::default();
        karte.learn_inferred_observation(
            KarteCategory::ImprovableHabit,
            "parallel_task_load",
            "同時進行タスクが増えやすい傾向",
            "複数の停滞タスクから抽象化",
            "終わりかけを先に片付ける",
            1000,
        );

        // Initial healthy state: 5 prompts, 0% failure, 100% quality
        growth.update_metrics_from_observations(&[], 5, 2, Some(120));
        growth.synthesize_policy_from_signals(&karte, 2, 1000);
        assert_eq!(growth.policies.len(), 1);
        assert!(growth.policies[0].active);
        assert_eq!(growth.active_near_completion_boost(), 30);

        // Next state: fewer human prompts (1 instead of 5!), BUT bot tasks failed/retried -> quality degraded!
        let degraded_tasks = vec![
            ChiaBotTask {
                id: "t1".to_string(),
                plan_id: String::new(),
                bot_id: "b1".to_string(),
                project_id: "p1".to_string(),
                session_id: "s1".to_string(),
                role: ChiaBotRole::Developer,
                objective: "fix".to_string(),
                depends_on: Vec::new(),
                status: "failed".to_string(),
                retry_count: 2,
                required_permission: ResidentPermission::AutoFix,
                agent_override: None,
                execution_session_id: None,
                execution_pid: None,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: None,
                result_summary: None,
                error_message: Some("err".to_string()),
                paused_by_global: false,
                updated_at_epoch: 2000,
            },
            ChiaBotTask {
                id: "t2".to_string(),
                plan_id: String::new(),
                bot_id: "b2".to_string(),
                project_id: "p1".to_string(),
                session_id: "s2".to_string(),
                role: ChiaBotRole::Qa,
                objective: "qa".to_string(),
                depends_on: Vec::new(),
                status: "completed".to_string(),
                retry_count: 1,
                required_permission: ResidentPermission::AutoFix,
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
                updated_at_epoch: 2000,
            },
        ];
        growth.update_metrics_from_observations(&degraded_tasks, 1, 0, Some(60));
        assert!(growth.metrics.failure_rate_pct > 10);
        assert!(growth.metrics.quality_score_pct < 90);

        let rolled = growth.rollback_if_degraded(2000);
        assert_eq!(rolled.len(), 1);
        assert!(!growth.policies[0].active);
        assert!(growth.policies[0].rolled_back);
        assert!(growth.policies[0].rollback_reason.is_some());
        assert_eq!(growth.active_near_completion_boost(), 0);
    }

    #[test]
    fn test_chia_growth_integrates_signals_without_permission_expansion() {
        let repo = make_temp_dir("chiagrowth-perm");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let _mock_llm = crate::chia_bots::tests::install_mock_chia_llm_for_test(&state, "chia-growth-llm");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(ProjectRecord {
                id: "proj-obs".to_string(),
                space_id: "work".to_string(),
                name: "Observe Repo".to_string(),
                accent_color: "#60a5fa".to_string(),
                primary_repo_path: Some(repo.to_string_lossy().to_string()),
                linked_repo_paths: Vec::new(),
                instructions: "Verify before merge".to_string(),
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
                    enabled: true,
                    permission: ResidentPermission::Observe,
                    auto_worktree_reclaim: false,
                    ..Default::default()
                },
            });
        }
        {
            let mut hp = lock_or_recover(&state.harness_profile);
            hp.lessons.push(agent_kanban_core::harness2::HarnessLesson {
                id: "lesson-real-1".to_string(),
                target_component: agent_kanban_core::harness2::HarnessComponentKind::Guardrails,
                trigger_source: "test".to_string(),
                summary: "Verify before merge".to_string(),
                applied_patch: String::new(),
                created_at: "2026-12-16T00:00:00Z".to_string(),
            });
        }
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            for ts in [100, 110] {
                mgr.chia.karte.learn_inferred_observation(
                    KarteCategory::ImprovableHabit,
                    "parallel_task_load",
                    "同時進行が増えやすい傾向",
                    "抽象化根拠",
                    "完了間近を先に片付ける",
                    ts,
                );
            }
            mgr.attention_by_project.insert(
                "proj-obs".to_string(),
                vec![ResidentAttentionItem {
                    project_id: "proj-obs".to_string(),
                    project_name: "Observe Repo".to_string(),
                    session_id: "sess-merged".to_string(),
                    kind: "quick_session".to_string(),
                    epic_id: None,
                    epic_name: None,
                    title: "Near Done PR".to_string(),
                    agent: "codex".to_string(),
                    stop_reason: "pr_merged".to_string(),
                    reason_label: "PR マージ済み".to_string(),
                    question_summary: "完了確認待ち".to_string(),
                    last_action_text: None,
                    pr_number: Some(99),
                    pr_url: None,
                    waiting_ms: 60_000,
                    blocked_work_count: 1,
                    priority_score: 80,
                }],
            );
        }

        let eval_raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/evaluate", "{}");
        let eval_json = JsonValue::parse(&eval_raw).expect("eval json");
        // Policy activated and boosted near-completion, yet executableAutonomously MUST stay false!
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
        assert!(eval_json
            .pointer("/decision/summary")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .contains("完了間近を優先"));

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_chia_growth_manual_rollback_and_restart_persistence() {
        let repo = make_temp_dir("chiagrowth-restart");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state1 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state1.chiasma_home_dir();
        {
            let mut mgr = lock_or_recover(&state1.resident_agent);
            mgr.chia.growth.metrics.stalled_count = 3;
            let karte_snapshot = mgr.chia.karte.clone();
            mgr.chia
                .growth
                .synthesize_policy_from_signals(&karte_snapshot, 1, 500);
            let _ = mgr.chia.save(&chiasma_home);
        }

        let growth_raw = LocalBridgeServer::route_request(&state1, "GET", "/api/chia/growth", "");
        let growth_json = JsonValue::parse(&growth_raw).expect("growth json");
        let pid = growth_json
            .pointer("/policies/0/id")
            .and_then(JsonValue::as_str)
            .expect("policy id")
            .to_string();

        let rb_body = JsonObjectBuilder::new()
            .str("policyId", &pid)
            .str("reason", "ユーザーが手動で撤回")
            .build_string();
        let rb_raw =
            LocalBridgeServer::route_request(&state1, "POST", "/api/chia/growth/rollback", &rb_body);
        let rb_json = JsonValue::parse(&rb_raw).expect("rb json");
        assert_eq!(
            rb_json
                .pointer("/policies/0/rolledBack")
                .and_then(JsonValue::as_bool),
            Some(true)
        );
        drop(state1);

        let reloaded = ResidentAgentManager::load(&chiasma_home);
        assert_eq!(reloaded.chia.growth.policies.len(), 1);
        assert!(!reloaded.chia.growth.policies[0].active);
        assert!(reloaded.chia.growth.policies[0].rolled_back);

        let _ = fs::remove_dir_all(&repo);
    }
}
