//! Project-scoped resident monitoring & background execution engine (#94, #133).
//!
//! Runs inside the Rust background tick loop independently of UI visibility,
//! focus, React component mounts, or the currently selected project.

use crate::projects::{ProjectRecord, ProjectRegistryStore, ResidentPermission};
use crate::resident_pr::{
    execute_resident_pr_push_if_current, plan_resident_pr_action, FixTurnOutcome, PrAutopilotStateDoc,
    ResidentPrPlan,
};
use crate::{atomic_write_string, DesktopAppState};
use agent_kanban_core::harness2::{Harness2Engine, HarnessProfile};
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use agent_kanban_core::lock_or_recover;
use agent_kanban_core::models::{AgentKind, HarnessMode, SessionStatus, StructuredSessionEvent};
use agent_kanban_core::worktree::WorktreeManager;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const RESIDENT_RUNTIME_FILE: &str = "resident-agent.json";
const DEFAULT_TICK_INTERVAL_SECS: u64 = 30;
const PR_POLL_INTERVAL_SECS: u64 = 90;
use chiasma_agent_core::cycle::backoff_secs;
#[cfg(test)]
use chiasma_agent_core::cycle::MAX_BACKOFF_SECS;
const MAX_AUTO_RESUMES_PER_DAY: u64 = 3;

#[derive(Debug, Clone, Default)]
pub struct ResidentProjectPersisted {
    pub last_tick_epoch: u64,
    pub last_pr_poll_epoch: u64,
    pub last_outcome: String,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub next_allowed_tick_epoch: u64,
    pub watched_pr_count: u32,
    pub watched_issue_count: u32,
    pub interrupted_count: u32,
    pub incomplete_count: u32,
    pub last_action_summary: Option<String>,
}

impl ResidentProjectPersisted {
    fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .num_u64("lastTickEpoch", self.last_tick_epoch)
            .num_u64("lastPrPollEpoch", self.last_pr_poll_epoch)
            .str("lastOutcome", &self.last_outcome)
            .num_u64("consecutiveFailures", self.consecutive_failures as u64)
            .num_u64("nextAllowedTickEpoch", self.next_allowed_tick_epoch)
            .num_u64("watchedPrCount", self.watched_pr_count as u64)
            .num_u64("watchedIssueCount", self.watched_issue_count as u64)
            .num_u64("interruptedCount", self.interrupted_count as u64)
            .num_u64("incompleteCount", self.incomplete_count as u64);
        if let Some(ref err) = self.last_error {
            b = b.str("lastError", err);
        }
        if let Some(ref act) = self.last_action_summary {
            b = b.str("lastActionSummary", act);
        }
        b.build()
    }

    fn from_json_value(v: &JsonValue) -> Self {
        Self {
            last_tick_epoch: v.get("lastTickEpoch").and_then(JsonValue::as_u64).unwrap_or(0),
            last_pr_poll_epoch: v.get("lastPrPollEpoch").and_then(JsonValue::as_u64).unwrap_or(0),
            last_outcome: v
                .get("lastOutcome")
                .and_then(JsonValue::as_str)
                .unwrap_or("idle")
                .to_string(),
            last_error: v
                .get("lastError")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            consecutive_failures: v
                .get("consecutiveFailures")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
            next_allowed_tick_epoch: v
                .get("nextAllowedTickEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            watched_pr_count: v
                .get("watchedPrCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
            watched_issue_count: v
                .get("watchedIssueCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
            interrupted_count: v
                .get("interruptedCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
            incomplete_count: v
                .get("incompleteCount")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
            last_action_summary: v
                .get("lastActionSummary")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResidentRuntimeStore {
    pub global_paused: bool,
    pub projects: BTreeMap<String, ResidentProjectPersisted>,
    pub attention_wait_started_at: BTreeMap<String, u64>,
    pub tracked_autonomous_runs: Vec<TrackedAutonomousRun>,
}

impl ResidentRuntimeStore {
    pub fn file_path(chiasma_home: &Path) -> PathBuf {
        chiasma_home.join(RESIDENT_RUNTIME_FILE)
    }

    pub fn load(chiasma_home: &Path) -> Self {
        let path = Self::file_path(chiasma_home);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(v) = JsonValue::parse(&raw) else {
            return Self::default();
        };
        let global_paused = v
            .get("globalPaused")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let mut projects = BTreeMap::new();
        if let Some(obj) = v.get("projects").and_then(JsonValue::as_object) {
            for (pid, pval) in obj {
                projects.insert(pid.clone(), ResidentProjectPersisted::from_json_value(pval));
            }
        }
        let mut attention_wait_started_at = BTreeMap::new();
        if let Some(obj) = v.get("attentionWaitStartedAt").and_then(JsonValue::as_object) {
            for (k, val) in obj {
                if let Some(ts) = val.as_u64() {
                    attention_wait_started_at.insert(k.clone(), ts);
                }
            }
        }
        let tracked_autonomous_runs = v
            .get("trackedAutonomousRuns")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(TrackedAutonomousRun::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            global_paused,
            projects,
            attention_wait_started_at,
            tracked_autonomous_runs,
        }
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        let mut proj_map = BTreeMap::new();
        for (pid, p) in &self.projects {
            proj_map.insert(pid.clone(), p.to_json_value());
        }
        let mut wait_map = BTreeMap::new();
        for (k, ts) in &self.attention_wait_started_at {
            wait_map.insert(k.clone(), JsonValue::Number((*ts) as f64));
        }
        let runs_arr: Vec<JsonValue> = self
            .tracked_autonomous_runs
            .iter()
            .map(TrackedAutonomousRun::to_json_value)
            .collect();
        let payload = JsonObjectBuilder::new()
            .num_u64("schemaVersion", 1)
            .bool_val("globalPaused", self.global_paused)
            .val("projects", JsonValue::Object(proj_map))
            .val("attentionWaitStartedAt", JsonValue::Object(wait_map))
            .val("trackedAutonomousRuns", JsonValue::Array(runs_arr))
            .build_string();
        atomic_write_string(&Self::file_path(chiasma_home), &payload)
            .map_err(|e| format!("常駐エージェント状態の保存に失敗しました: {e}"))
    }
}

#[derive(Debug, Clone)]
pub struct ResidentAttentionItem {
    pub project_id: String,
    pub project_name: String,
    pub session_id: String,
    pub kind: String,
    pub epic_id: Option<String>,
    pub epic_name: Option<String>,
    pub title: String,
    pub agent: String,
    pub stop_reason: String,
    pub reason_label: String,
    pub question_summary: String,
    pub last_action_text: Option<String>,
    pub pr_number: Option<u64>,
    pub pr_url: Option<String>,
    pub waiting_ms: u64,
    pub blocked_work_count: u32,
    pub priority_score: u64,
}

impl ResidentAttentionItem {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("projectId", &self.project_id)
            .str("projectName", &self.project_name)
            .str("id", &self.session_id)
            .str("kind", &self.kind)
            .str("title", &self.title)
            .str("agent", &self.agent)
            .str("stopReason", &self.stop_reason)
            .str("reasonLabel", &self.reason_label)
            .str("questionSummary", &self.question_summary)
            .num_u64("waitingMs", self.waiting_ms)
            .num_u64("blockedWorkCount", self.blocked_work_count as u64)
            .num_u64("priorityScore", self.priority_score);
        if let Some(ref eid) = self.epic_id {
            b = b.str("epicId", eid);
        }
        if let Some(ref ename) = self.epic_name {
            b = b.str("epicName", ename);
        }
        if let Some(ref act) = self.last_action_text {
            b = b.str("lastActionText", act);
        }
        if let Some(num) = self.pr_number {
            b = b.num_u64("prNumber", num);
        }
        if let Some(ref url) = self.pr_url {
            b = b.str("prUrl", url);
        }
        b.build()
    }
}

#[derive(Debug, Clone)]
pub struct TrackedAutonomousRun {
    pub run_key: String,
    pub growth_key: String,
    pub is_rework: bool,
    pub project_id: String,
    pub project_name: String,
    pub session_id: String,
    pub action_kind: String,
    pub summary: String,
    pub expected_turn_seq: u64,
    pub runner_instance_id: String,
    pub started_at_epoch: u64,
}

impl TrackedAutonomousRun {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("runKey", &self.run_key)
            .str("growthKey", &self.growth_key)
            .bool_val("isRework", self.is_rework)
            .str("projectId", &self.project_id)
            .str("projectName", &self.project_name)
            .str("sessionId", &self.session_id)
            .str("actionKind", &self.action_kind)
            .str("summary", &self.summary)
            .num_u64("expectedTurnSeq", self.expected_turn_seq)
            .num_u64("startedAtEpoch", self.started_at_epoch);
        if !self.runner_instance_id.is_empty() {
            b = b.str("runnerInstanceId", &self.runner_instance_id);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let run_key = v.get("runKey").and_then(JsonValue::as_str)?.to_string();
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        let session_id = v.get("sessionId").and_then(JsonValue::as_str)?.to_string();
        let growth_key = v
            .get("growthKey")
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&run_key)
            .to_string();
        let is_rework = v.get("isRework").and_then(JsonValue::as_bool).unwrap_or(false);
        let project_name = v
            .get("projectName")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let action_kind = v
            .get("actionKind")
            .and_then(JsonValue::as_str)
            .unwrap_or("auto_resume")
            .to_string();
        let summary = v
            .get("summary")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let expected_turn_seq = v.get("expectedTurnSeq").and_then(JsonValue::as_u64).unwrap_or(1);
        let runner_instance_id = v
            .get("runnerInstanceId")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let started_at_epoch = v.get("startedAtEpoch").and_then(JsonValue::as_u64).unwrap_or(0);
        Some(Self {
            run_key,
            growth_key,
            is_rework,
            project_id,
            project_name,
            session_id,
            action_kind,
            summary,
            expected_turn_seq,
            runner_instance_id,
            started_at_epoch,
        })
    }
}

#[cfg(test)]
#[derive(Debug)]
pub struct TestReconcileSync {
    pub arrived: std::sync::Arc<std::sync::Barrier>,
    pub proceed: std::sync::Arc<std::sync::Barrier>,
}

/// プロバイダー、利用アカウント、モデル、推論設定。評価時の照合用で、保存しない。
pub(crate) type ChiaProviderContext = (String, String, String, String);

#[derive(Debug, Default)]
pub struct ResidentAgentManager {
    pub runtime: ResidentRuntimeStore,
    pub chia: crate::chia::ChiaCoordinator,
    pub coordinator_tick_active: bool,
    pub collecting_projects: HashSet<String>,
    pub in_flight_projects: HashSet<String>,
    pub in_flight_sessions: HashSet<String>,
    pub tracked_autonomous_runs: Vec<TrackedAutonomousRun>,
    pub dispatching_chia_bots: bool,
    // 進行中の問い合わせはプロセス内限定。完了した計画だけを永続化する。
    synthesizing_plan_keys: HashSet<String>,
    pub chia_evaluating: bool,
    pub chia_delegating: bool,
    pub active_delegations: Vec<crate::chia::ChiaActiveDelegation>,
    pub next_delegation_token: u64,
    pub(crate) active_chia_llm_cancels: Vec<(u64, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    pub(crate) next_chia_llm_cancel_id: u64,
    pub chia_pause_generation: u64,
    pub(crate) chia_evaluation_generation: u64,
    pub(crate) chia_evaluation_context: Option<ChiaProviderContext>,
    pub attention_by_project: BTreeMap<String, Vec<ResidentAttentionItem>>,
    pub pr_attention_by_project: BTreeMap<String, Vec<ResidentAttentionItem>>,
    pub notified_keys: HashSet<String>,
    #[cfg(test)]
    pub test_reconcile_sync: Option<std::sync::Arc<TestReconcileSync>>,
    #[cfg(all(test, unix))]
    test_launch_probe: Option<std::sync::Arc<tests::planned_launch::Probe>>,
}

impl ResidentAgentManager {
    pub fn load(chiasma_home: &Path) -> Self {
        let runtime = ResidentRuntimeStore::load(chiasma_home);
        let tracked_autonomous_runs = runtime.tracked_autonomous_runs.clone();
        Self {
            runtime,
            chia: crate::chia::ChiaCoordinator::load(chiasma_home),
            tracked_autonomous_runs,
            ..Default::default()
        }
    }

    pub(crate) fn register_chia_llm_cancel(
        &mut self,
    ) -> (u64, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.next_chia_llm_cancel_id = self.next_chia_llm_cancel_id.wrapping_add(1);
        let id = self.next_chia_llm_cancel_id;
        let token = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.active_chia_llm_cancels
            .push((id, std::sync::Arc::clone(&token)));
        (id, token)
    }

    pub(crate) fn unregister_chia_llm_cancel(&mut self, id: u64) {
        self.active_chia_llm_cancels.retain(|(entry_id, _)| *entry_id != id);
    }

    pub(crate) fn cancel_all_chia_llm_calls(&mut self) {
        for (_, token) in &self.active_chia_llm_cancels {
            token.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    fn invalidate_chia_evaluation(&mut self) {
        self.chia_evaluation_generation = self.chia_evaluation_generation.wrapping_add(1);
        self.chia_evaluation_context = None;
        self.chia_evaluating = false;
        self.chia.revoke_cached_evaluation();
        self.cancel_all_chia_llm_calls();
    }

    #[expect(clippy::too_many_arguments, reason = "Chia LLM 評価結果の状態反映を分離したヘルパー")]
    pub(crate) fn apply_chia_llm_eval_outcome(
        &mut self,
        llm_res: Result<String, Box<crate::chia::ChiaLlmErrorInfo>>,
        all_projects: &[ProjectRecord],
        runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
        in_flight_snapshot: &HashSet<String>,
        candidates: Vec<crate::chia::ChiaCandidate>,
        fp: String,
        real_harness_lessons: usize,
        live_paused: bool,
        now_epoch: u64,
        effective_provider: &str,
        effective_account: &str,
        effective_model: &str,
    ) -> bool {
        let raw = match llm_res {
            Ok(raw) => raw,
            Err(info) => {
                if info.code == "cancelled" {
                    return false;
                }
                let mut info = *info;
                info.source = "evaluation".to_string();
                self.chia.apply_llm_evaluation_failure_with_info(
                    all_projects,
                    candidates,
                    info,
                    live_paused,
                    now_epoch,
                );
                return true;
            }
        };
        if let Err(err) = self.chia.apply_llm_evaluation(
            &raw,
            all_projects,
            runtime_projects,
            in_flight_snapshot,
            candidates.clone(),
            fp,
            real_harness_lessons,
            live_paused,
            now_epoch,
        ) {
            let info = crate::chia::ChiaLlmErrorInfo {
                code: "exit_failure".to_string(),
                kind_label: "LLM 出力解析エラー".to_string(),
                provider: effective_provider.to_string(),
                provider_label: provider_display_label(effective_provider).to_string(),
                account_id: effective_account.to_string(),
                model_id: effective_model.to_string(),
                reason: err,
                recovery_action: "Chia の設定またはプロバイダー状態を確認して「再試行」してください"
                    .to_string(),
                auth_required: false,
                occurred_at_epoch: now_epoch,
                source: "evaluation".to_string(),
                target_project_id: None,
                target_project_name: None,
                target_session_id: None,
                target_title: None,
            };
            self.chia.apply_llm_evaluation_failure_with_info(
                all_projects,
                candidates,
                info,
                live_paused,
                now_epoch,
            );
        }
        true
    }

    /// 評価を始めた時点で旧世代に基づく実行を禁止する。
    fn begin_chia_evaluation(&mut self, context: &ChiaProviderContext) -> u64 {
        self.invalidate_chia_evaluation();
        self.chia_evaluation_context = Some(context.clone());
        self.chia_evaluating = true;
        self.chia_evaluation_generation
    }

    pub(crate) fn chia_evaluation_current(
        &self,
        generation: u64,
        context: &ChiaProviderContext,
    ) -> bool {
        self.chia_evaluation_generation == generation
            && self.chia_evaluation_context.as_ref() == Some(context)
            && self.chia.last_llm_fingerprint.is_some()
            && !self.chia_evaluating
            && !self.runtime.global_paused
    }

    pub fn set_global_paused(&mut self, paused: bool) -> bool {
        let changed = self.runtime.global_paused != paused;
        self.runtime.global_paused = paused;
        if paused && changed {
            self.chia_pause_generation = self.chia_pause_generation.wrapping_add(1);
            self.invalidate_chia_evaluation();
        }
        changed
    }

    pub fn is_chia_delegating(&self) -> bool {
        self.chia_delegating || !self.active_delegations.is_empty()
    }

    pub fn active_delegation(&self) -> Option<&crate::chia::ChiaActiveDelegation> {
        self.active_delegations.last()
    }

    pub fn build_status_json(&self, projects: &[ProjectRecord]) -> String {
        let mut arr = Vec::new();
        for proj in projects {
            if proj.archived {
                continue;
            }
            let rt = self.runtime.projects.get(&proj.id).cloned().unwrap_or_default();
            let att_count = self
                .attention_by_project
                .get(&proj.id)
                .map(|v| v.len() as u64)
                .unwrap_or(0)
                + self
                    .chia
                    .operations
                    .pending_approvals()
                    .into_iter()
                    .filter(|a| a.project_id == proj.id)
                    .count() as u64;
            let mut b = JsonObjectBuilder::new()
                .str("projectId", &proj.id)
                .str("projectName", &proj.name)
                .bool_val("enabled", proj.resident_agent.enabled)
                .str("permission", proj.resident_agent.permission.as_str())
                .bool_val("autoWorktreeReclaim", proj.resident_agent.auto_worktree_reclaim)
                .val(
                    "operationPermissions",
                    proj.resident_agent.operation_permissions.to_json_value(),
                )
                .num_u64(
                    "maxConcurrentAutoStarts",
                    proj.resident_agent.max_concurrent_auto_starts as u64,
                )
                .bool_val("inFlight", self.in_flight_projects.contains(&proj.id))
                .num_u64("lastTickEpoch", rt.last_tick_epoch)
                .str("lastOutcome", if proj.resident_agent.enabled { &rt.last_outcome } else { "disabled" })
                .num_u64("consecutiveFailures", rt.consecutive_failures as u64)
                .num_u64("nextAllowedTickEpoch", rt.next_allowed_tick_epoch)
                .num_u64("watchedPrCount", rt.watched_pr_count as u64)
                .num_u64("watchedIssueCount", rt.watched_issue_count as u64)
                .num_u64("interruptedCount", rt.interrupted_count as u64)
                .num_u64("incompleteCount", rt.incomplete_count as u64)
                .num_u64("attentionCount", att_count);
            if let Some(ref cmd) = proj.resident_agent.production_deploy_command {
                b = b.str("productionDeployCommand", cmd);
            }
            if let Some(ref err) = rt.last_error {
                b = b.str("lastError", err);
            }
            if let Some(ref act) = rt.last_action_summary {
                b = b.str("lastActionSummary", act);
            }
            arr.push(b.build());
        }
        JsonObjectBuilder::new()
            .str("status", "ok")
            .bool_val("paused", self.runtime.global_paused)
            .val("projects", JsonValue::Array(arr))
            .build_string()
    }

    pub fn build_attention_json(&self) -> String {
        let mut all: Vec<ResidentAttentionItem> = self
            .attention_by_project
            .values()
            .flat_map(|v| v.iter().cloned())
            .collect();
        for approval in self.chia.operations.pending_approvals() {
            all.push(approval.to_attention_item());
        }
        for failed in &self.chia.operations.failed_deploy_attentions {
            all.push(failed.clone());
        }
        all.sort_by_key(|item| std::cmp::Reverse(item.priority_score));
        let arr = all.iter().map(ResidentAttentionItem::to_json_value).collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .val("items", JsonValue::Array(arr))
            .build_string()
    }
}

#[derive(Debug, Clone)]
struct SessionScanTarget {
    session_id: String,
    kind: String,
    epic_id: Option<String>,
    epic_name: Option<String>,
    title: String,
    agent_slug: String,
    model_variant: Option<String>,
    approval_mode: Option<String>,
    external_session_id: Option<String>,
    worktree_path: Option<String>,
    worktree_branch: Option<String>,
    worktree_mode: Option<String>,
    base_branch: String,
    pr_number: Option<u64>,
    pr_url: Option<String>,
    open_prs: Vec<(u64, Option<String>)>,
    merged_prs: Vec<(u64, Option<String>)>,
    open_issue_numbers: Vec<u64>,
    pr_autopilot_mode: String,
    pr_autopilot_state_json: Option<JsonValue>,
    stop_reason: String,
    manually_stopped: bool,
    has_pending_approval: bool,
    question_summary: String,
    has_queued_turn: bool,
    auto_resume_count_today: u64,
    auto_resume_date_key: String,
    auto_resume_last_reason: String,
    auto_resume_last_attempt_ms: u64,
    auto_resume_escalated: bool,
    blocked_work_count: u32,
}

#[derive(Debug, Default)]
struct ProjectScanResult {
    watched_pr_count: u32,
    watched_issue_count: u32,
    interrupted_count: u32,
    incomplete_count: u32,
    targets: Vec<SessionScanTarget>,
    attention_items: Vec<ResidentAttentionItem>,
}

fn is_session_done(session: &JsonValue) -> bool {
    let stage = session
        .get("stage")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_lowercase();
    let status = session
        .get("status")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_lowercase();
    let health = session
        .get("health")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_lowercase();
    stage == "done"
        || matches!(status.as_str(), "done" | "completed" | "archived")
        || matches!(
            health.as_str(),
            "done" | "completed" | "merged" | "merged_unreleased" | "archived"
        )
}

fn merged_prs_from_session(session: &JsonValue) -> Vec<(u64, Option<String>)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_pr = |pr: &JsonValue| {
        let state = pr.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
        if !state.eq_ignore_ascii_case("MERGED") {
            return;
        }
        if let Some(num) = pr.get("number").and_then(JsonValue::as_u64).filter(|&n| n > 0) {
            if seen.insert(num) {
                let url = pr
                    .get("url")
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                out.push((num, url));
            }
        }
    };
    if let Some(arr) = session.get("linkedPrs").and_then(JsonValue::as_array) {
        for pr in arr {
            push_pr(pr);
        }
    }
    if let Some(pr) = session.get("linkedPr") {
        push_pr(pr);
    }
    out
}

fn open_prs_from_session(session: &JsonValue) -> Vec<(u64, Option<String>)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_pr = |pr: &JsonValue| {
        let state = pr.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
        if state.eq_ignore_ascii_case("MERGED") || state.eq_ignore_ascii_case("CLOSED") {
            return;
        }
        if let Some(num) = pr.get("number").and_then(JsonValue::as_u64).filter(|&n| n > 0) {
            if seen.insert(num) {
                let url = pr
                    .get("url")
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                out.push((num, url));
            }
        }
    };
    if let Some(arr) = session.get("linkedPrs").and_then(JsonValue::as_array) {
        for pr in arr {
            push_pr(pr);
        }
    }
    if let Some(pr) = session.get("linkedPr") {
        push_pr(pr);
    }
    out
}

fn open_issue_numbers_from_session(session: &JsonValue) -> Vec<u64> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_issue = |iss: &JsonValue| {
        let state = iss.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
        if state.eq_ignore_ascii_case("closed") {
            return;
        }
        if let Some(num) = iss.get("number").and_then(JsonValue::as_u64).filter(|&n| n > 0) {
            if seen.insert(num) {
                out.push(num);
            }
        }
    };
    if let Some(arr) = session.get("linkedIssues").and_then(JsonValue::as_array) {
        for iss in arr {
            push_issue(iss);
        }
    }
    if let Some(iss) = session.get("linkedIssue") {
        push_issue(iss);
    }
    if let Some(num) = session
        .get("linkedIssueNumber")
        .and_then(JsonValue::as_u64)
        .filter(|&n| n > 0)
    {
        if seen.insert(num) {
            out.push(num);
        }
    }
    out
}

pub(crate) fn is_manual_stop_session(session: &JsonValue) -> bool {
    if session
        .get("manuallyStopped")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
    {
        return true;
    }
    let blocker = session
        .get("pulseDigest")
        .and_then(|d| d.get("blockerReason"))
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let summary = session
        .get("stateSummary")
        .or_else(|| session.get("summary"))
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if blocker == "手動停止済み" || summary.contains("実行停止") {
        return true;
    }
    let stop = session
        .get("stopReason")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    matches!(stop, "stopped" | "cancelled")
}

fn classify_error_log_tail(session: &JsonValue) -> Option<(&'static str, &'static str)> {
    let logs = session.get("sessionLogs").and_then(JsonValue::as_array)?;
    for entry in logs.iter().rev().take(6) {
        let kind = entry.get("eventKind").and_then(JsonValue::as_str).unwrap_or("");
        let role = entry.get("role").and_then(JsonValue::as_str).unwrap_or("");
        let is_err = entry.get("isError").and_then(JsonValue::as_bool).unwrap_or(false);
        if !is_err && (kind == "turn_completed" || role == "assistant") {
            return None;
        }
        if kind != "turn_failed" && !is_err {
            continue;
        }
        let lower = entry
            .get("content")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_lowercase();
        if lower.contains("rate limit")
            || lower.contains("429")
            || lower.contains("quota")
            || lower.contains("overloaded")
            || lower.contains("usage limit")
        {
            return Some(("rate_limit", "レート制限・クォータ"));
        }
        if lower.contains("auth") || lower.contains("login") || lower.contains("unauthorized") {
            return Some(("auth_required", "認証待ち"));
        }
        return Some(("cli_error", "CLIエラー"));
    }
    None
}

fn classify_session_stop(session: &JsonValue) -> (&'static str, &'static str) {
    if is_manual_stop_session(session) {
        return ("stopped", "手動停止済み");
    }
    if let Some(pa) = session.get("pendingApproval") {
        if !pa.get("resolved").and_then(JsonValue::as_bool).unwrap_or(false)
            && !matches!(pa, JsonValue::Null)
        {
            return ("approval_wait", "承認待ち");
        }
    }
    let health = session.get("health").and_then(JsonValue::as_str).unwrap_or("");
    let status = session.get("status").and_then(JsonValue::as_str).unwrap_or("");
    if matches!(health, "draft_conflict") {
        return ("ci_or_conflict", "コンフリクト");
    }
    if matches!(health, "draft_ci_failed") {
        return ("ci_or_conflict", "CI失敗");
    }
    let final_status = session.get("finalStatus").and_then(JsonValue::as_str).unwrap_or("");
    let summary = session
        .get("stateSummary")
        .or_else(|| session.get("summary"))
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let blocker = session
        .get("pulseDigest")
        .and_then(|d| d.get("blockerReason"))
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if matches!(final_status, "disconnected" | "not_found")
        || summary.contains("接続を確認")
        || summary.contains("接続確認")
        || blocker == "接続切れ"
    {
        return ("disconnected", "接続切れ");
    }
    let stop = session
        .get("stopReason")
        .and_then(JsonValue::as_str)
        .or_else(|| session.get("pulseDigest").and_then(|d| d.get("stopReason")).and_then(JsonValue::as_str))
        .unwrap_or("");
    match stop {
        "disconnected" => return ("disconnected", "接続切れ"),
        "rate_limit" | "quota" | "overloaded" => return ("rate_limit", "レート制限・クォータ"),
        "auth_required" => return ("auth_required", "認証待ち"),
        "needs_input" => return ("needs_input", "返答待ち"),
        "approval_wait" => return ("approval_wait", "承認待ち"),
        "no_diff_confirm" => return ("no_diff_confirm", "完了確認待ち"),
        "error" => return ("cli_error", "CLIエラー"),
        _ => {}
    }
    if final_status == "completed" {
        return ("none", "");
    }
    if let Some(err) = classify_error_log_tail(session) {
        return err;
    }
    if final_status == "failed" {
        return ("cli_error", "CLIエラー");
    }
    if health == "needs_decision" || status == "needs_decision" {
        return ("needs_input", "要確認");
    }
    ("none", "")
}

fn has_pending_queued_turn(session: &JsonValue) -> bool {
    session
        .get("sessionLogs")
        .and_then(JsonValue::as_array)
        .is_some_and(|logs| {
            logs.iter().any(|l| {
                l.get("queuedTurn").is_some_and(|q| !matches!(q, JsonValue::Null))
                    && !l.get("cancelledBeforeStart").and_then(JsonValue::as_bool).unwrap_or(false)
            })
        })
}

fn is_broken_resume_log(logs: &[JsonValue], ext_id: &str) -> bool {
    if logs.is_empty() || ext_id.is_empty() {
        return false;
    }
    let start = logs.len().saturating_sub(24);
    let recent = &logs[start..];
    for (idx, entry) in recent.iter().enumerate() {
        if entry.get("managedRun").and_then(JsonValue::as_bool).unwrap_or(false) {
            continue;
        }
        let kind = entry.get("eventKind").and_then(JsonValue::as_str).unwrap_or("");
        let is_err = entry.get("isError").and_then(JsonValue::as_bool).unwrap_or(false)
            || matches!(kind, "stderr_line" | "turn_failed");
        if !is_err {
            continue;
        }
        let content = entry.get("content").and_then(JsonValue::as_str).unwrap_or("");
        let lower = content.to_lowercase();
        let not_found = lower.contains("no conversation found with session id")
            || lower.contains("no rollout found for thread id")
            || lower.contains("no session found")
            || lower.contains("thread/resume failed")
            || lower.contains("session not found");
        if !not_found {
            continue;
        }
        if content.contains(ext_id) {
            return true;
        }
        let prev_cmd_match = recent[..idx]
            .iter()
            .rev()
            .take_while(|p| p.get("role").and_then(JsonValue::as_str) != Some("user"))
            .any(|p| {
                p.get("eventKind").and_then(JsonValue::as_str) == Some("tool_call")
                    && p.get("toolCommand")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|c| c.contains(ext_id))
            });
        if prev_cmd_match {
            return true;
        }
    }
    false
}

fn resolve_external_session_id_for_agent(session: &JsonValue, target_agent: &str) -> Option<String> {
    let logs = session
        .get("sessionLogs")
        .and_then(JsonValue::as_array)
        .unwrap_or(&[]);
    let last_user_turn = logs
        .iter()
        .rev()
        .find(|e| e.get("role").and_then(JsonValue::as_str) == Some("user"));
    let after_managed = last_user_turn.is_some_and(|e| {
        let managed_run = e.get("managedRun").and_then(JsonValue::as_bool).unwrap_or(false);
        let id = e.get("id").and_then(JsonValue::as_str).unwrap_or("");
        managed_run || id.contains("-orch-") || id.contains("-goal-")
    });
    if after_managed
        && !last_user_turn
            .and_then(|e| e.get("managedRun"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false)
    {
        return None;
    }
    if let Some(scoped) = session
        .get("externalSessionIds")
        .and_then(|m| m.get(target_agent))
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (!is_broken_resume_log(logs, scoped)).then(|| scoped.to_string());
    }
    if after_managed {
        return None;
    }
    let legacy = session
        .get("externalSessionId")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let owner = session
        .get("externalSessionAgent")
        .or_else(|| session.get("agent"))
        .or_else(|| session.get("assignedAgent"))
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .unwrap_or("");
    if owner != target_agent || is_broken_resume_log(logs, legacy) {
        None
    } else {
        Some(legacy.to_string())
    }
}

fn scan_one_session(
    proj: &ProjectRecord,
    session: &JsonValue,
    kind: &str,
    epic_id: Option<&str>,
    epic_name: Option<&str>,
    blocked_work_count: u32,
    scan: &mut ProjectScanResult,
) {
    let Some(sid) = session.get("id").and_then(JsonValue::as_str).filter(|s| !s.is_empty()) else {
        return;
    };
    if is_session_done(session) {
        return;
    }
    scan.incomplete_count += 1;
    let open_prs = open_prs_from_session(session);
    let merged_prs = merged_prs_from_session(session);
    let pr_number = open_prs
        .first()
        .or_else(|| merged_prs.first())
        .map(|(n, _)| *n);
    let pr_url = open_prs
        .first()
        .or_else(|| merged_prs.first())
        .and_then(|(_, u)| u.clone());
    scan.watched_pr_count += open_prs.len() as u32;
    let open_issue_numbers = open_issue_numbers_from_session(session);
    let issue_count = open_issue_numbers.len() as u32;
    scan.watched_issue_count += issue_count;

    let (stop_reason, reason_label) = classify_session_stop(session);
    if stop_reason != "none" {
        scan.interrupted_count += 1;
    }

    if open_prs.is_empty() && merged_prs.is_empty() && issue_count == 0 && stop_reason == "none" {
        return;
    }

    let title = session
        .get("title")
        .and_then(JsonValue::as_str)
        .unwrap_or(sid)
        .to_string();
    let agent_slug = session
        .get("assignedAgent")
        .or_else(|| session.get("agent"))
        .and_then(JsonValue::as_str)
        .unwrap_or("codex")
        .to_string();
    let question_summary = session
        .get("pulseDigest")
        .and_then(|d| d.get("blockerReason"))
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| session.get("stateSummary").and_then(JsonValue::as_str))
        .unwrap_or(reason_label)
        .to_string();

    let ar = session.get("autoResumeState");
    let ar_count_today = ar
        .and_then(|x| x.get("countToday"))
        .and_then(JsonValue::as_u64)
        .unwrap_or(0);
    if stop_reason != "none" {
        let last_action_text = if ar_count_today > 0 {
            Some(format!("自動再開を {ar_count_today} 回試行済み"))
        } else if proj.resident_agent.permission.allows_auto_resume()
            && matches!(stop_reason, "disconnected" | "rate_limit")
        {
            Some("自動再開候補（LLM判断待ち）".to_string())
        } else {
            None
        };
        scan.attention_items.push(ResidentAttentionItem {
            project_id: proj.id.clone(),
            project_name: proj.name.clone(),
            session_id: sid.to_string(),
            kind: kind.to_string(),
            epic_id: epic_id.map(ToString::to_string),
            epic_name: epic_name.map(ToString::to_string),
            title: title.clone(),
            agent: agent_slug.clone(),
            stop_reason: stop_reason.to_string(),
            reason_label: reason_label.to_string(),
            question_summary: question_summary.clone(),
            last_action_text,
            pr_number,
            pr_url: pr_url.clone(),
            waiting_ms: 0,
            blocked_work_count,
            priority_score: (blocked_work_count as u64) * 300_000,
        });
    }

    for (m_num, m_url) in &merged_prs {
        scan.attention_items.push(ResidentAttentionItem {
            project_id: proj.id.clone(),
            project_name: proj.name.clone(),
            session_id: sid.to_string(),
            kind: kind.to_string(),
            epic_id: epic_id.map(ToString::to_string),
            epic_name: epic_name.map(ToString::to_string),
            title: title.clone(),
            agent: agent_slug.clone(),
            stop_reason: "no_diff_confirm".to_string(),
            reason_label: "PR マージ済み（確認待ち）".to_string(),
            question_summary: format!(
                "PR #{m_num} がマージされました。完了処理・後続確認を行ってください"
            ),
            last_action_text: Some(format!("PR #{m_num} のマージを検出")),
            pr_number: Some(*m_num),
            pr_url: m_url.clone(),
            waiting_ms: 0,
            blocked_work_count,
            priority_score: (blocked_work_count as u64) * 300_000 + 8_000,
        });
    }

    let pa_cfg = session.get("prAutopilot");
    let pa_mode = pa_cfg
        .and_then(|c| c.get("mode"))
        .and_then(JsonValue::as_str)
        .unwrap_or("off")
        .to_string();
    let pa_state_json = pa_cfg.and_then(|c| c.get("state")).cloned();
    let manually_stopped = is_manual_stop_session(session);
    let has_pending_approval = session.get("pendingApproval").is_some_and(|pa| {
        !matches!(pa, JsonValue::Null)
            && !pa.get("resolved").and_then(JsonValue::as_bool).unwrap_or(false)
    });
    let model_id = session
        .get("modelId")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let effort = session
        .get("effort")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let model_variant = model_id.map(|m| match effort {
        Some(e) if !m.contains('@') => format!("{m}@{e}"),
        _ => m.to_string(),
    });
    let approval_mode = session
        .get("approvalMode")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let external_session_id = resolve_external_session_id_for_agent(session, &agent_slug);

    scan.targets.push(SessionScanTarget {
        session_id: sid.to_string(),
        kind: kind.to_string(),
        epic_id: epic_id.map(ToString::to_string),
        epic_name: epic_name.map(ToString::to_string),
        title,
        agent_slug,
        model_variant,
        approval_mode,
        external_session_id,
        worktree_path: session.get("worktreePath").and_then(JsonValue::as_str).map(ToString::to_string),
        worktree_branch: session.get("worktreeBranch").and_then(JsonValue::as_str).map(ToString::to_string),
        worktree_mode: session.get("worktreeMode").and_then(JsonValue::as_str).map(ToString::to_string),
        base_branch: session
            .get("baseBranch")
            .and_then(JsonValue::as_str)
            .unwrap_or("main")
            .to_string(),
        pr_number,
        pr_url,
        open_prs,
        merged_prs,
        open_issue_numbers,
        pr_autopilot_mode: pa_mode,
        pr_autopilot_state_json: pa_state_json,
        stop_reason: stop_reason.to_string(),
        manually_stopped,
        has_pending_approval,
        question_summary,
        has_queued_turn: has_pending_queued_turn(session),
        auto_resume_count_today: ar.and_then(|x| x.get("countToday")).and_then(JsonValue::as_u64).unwrap_or(0),
        auto_resume_date_key: ar
            .and_then(|x| x.get("dateKey"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        auto_resume_last_reason: ar
            .and_then(|x| x.get("lastStopReason"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        auto_resume_last_attempt_ms: ar
            .and_then(|x| x.get("lastAttemptAt"))
            .and_then(JsonValue::as_u64)
            .unwrap_or(0),
        auto_resume_escalated: ar
            .and_then(|x| x.get("escalatedToHuman"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        blocked_work_count,
    });
}

fn scan_project_workspace_state(proj: &ProjectRecord, parsed: &JsonValue) -> ProjectScanResult {
    let mut scan = ProjectScanResult::default();
    if let Some(epics) = parsed.get("epics").and_then(JsonValue::as_array) {
        for ep in epics {
            let epic_id = ep.get("id").and_then(JsonValue::as_str);
            let epic_name = ep.get("name").and_then(JsonValue::as_str);
            if let Some(items) = ep.get("items").and_then(JsonValue::as_array) {
                let incomplete_in_epic = items.iter().filter(|i| !is_session_done(i)).count().max(1) as u32;
                for item in items {
                    scan_one_session(
                        proj,
                        item,
                        "epic_sub_item",
                        epic_id,
                        epic_name,
                        incomplete_in_epic,
                        &mut scan,
                    );
                }
            }
        }
    }
    if let Some(quicks) = parsed.get("quickSessions").and_then(JsonValue::as_array) {
        for qs in quicks {
            scan_one_session(proj, qs, "quick_session", None, None, 1, &mut scan);
        }
    }
    scan
}

fn utc_date_key(epoch_secs: u64) -> String {
    let iso = agent_kanban_core::format_unix_secs_iso8601_utc(
        i64::try_from(epoch_secs).unwrap_or(i64::MAX),
    );
    iso.get(..10).unwrap_or(&iso).to_string()
}

fn has_active_orch_run(
    orch: &crate::orchestrator::OrchestratorStore,
    state: &DesktopAppState,
    session_id: &str,
) -> bool {
    let Ok(runs) = orch.list(state, Some(session_id)) else {
        return false;
    };
    runs.as_array().is_some_and(|arr| {
        arr.iter().any(|r| {
            let st = r.get("status").and_then(JsonValue::as_str).unwrap_or("");
            !matches!(st, "completed" | "complete" | "failed" | "stopped" | "cancelled")
        })
    })
}

fn is_session_busy_in_app(state: &DesktopAppState, session_id: &str) -> bool {
    if let Some(snap) = state.runner.snapshot(session_id) {
        if matches!(snap.status, SessionStatus::Running | SessionStatus::AwaitingApproval) {
            return true;
        }
    }
    if state.goals.has_active_run_in(Some(session_id)) {
        return true;
    }
    let bg_goals: Vec<std::sync::Arc<crate::goals::GoalStore>> = lock_or_recover(&state.background_goals)
        .values()
        .cloned()
        .collect();
    if bg_goals.iter().any(|g| g.has_active_run_in(Some(session_id))) {
        return true;
    }
    if has_active_orch_run(&state.orchestrator, state, session_id) {
        return true;
    }
    let bg_orchs: Vec<std::sync::Arc<crate::orchestrator::OrchestratorStore>> =
        lock_or_recover(&state.background_orchestrators)
            .values()
            .cloned()
            .collect();
    bg_orchs
        .iter()
        .any(|o| has_active_orch_run(o, state, session_id))
}

fn resident_model_variant(state: &DesktopAppState, target: &SessionScanTarget) -> Option<String> {
    pick_resident_model_variant(
        target.model_variant.as_deref(),
        &target.agent_slug,
        state.saved_role_selection(crate::subagents::ModelRole::Worker),
    )
}

/// The session's saved model wins; a session without one uses the Worker role when it is the same provider.
fn pick_resident_model_variant(
    saved: Option<&str>,
    agent_slug: &str,
    worker_role: Option<crate::subagents::RoleSelection>,
) -> Option<String> {
    saved.map(str::to_string).or_else(|| {
        worker_role
            .filter(|role| role.agent == agent_slug)
            .map(|role| role.model_spec())
    })
}

fn parse_agent_kind(slug: &str) -> AgentKind {
    match slug {
        "claude_code" => AgentKind::ClaudeCode,
        "antigravity" => AgentKind::Antigravity,
        _ => AgentKind::Codex,
    }
}

fn is_provider_in_cooldown(state: &DesktopAppState, agent_slug: &str, now_epoch: u64) -> bool {
    let cooldowns = lock_or_recover(&state.model_cooldowns);
    cooldowns
        .values()
        .any(|c| c.agent == agent_slug && !c.model_scoped && c.until_epoch > now_epoch)
}

fn last_turn_failed_reason(events: &[StructuredSessionEvent]) -> Option<String> {
    for ev in events.iter().rev() {
        match ev {
            StructuredSessionEvent::TurnFailed { error } => return Some(error.clone()),
            StructuredSessionEvent::TurnCompleted { .. } => return None,
            _ => {}
        }
    }
    None
}

fn permission_allows(current: ResidentPermission, required: ResidentPermission) -> bool {
    matches!(
        (current, required),
        (ResidentPermission::AutoFix, _)
            | (
                ResidentPermission::AutoResume,
                ResidentPermission::Observe | ResidentPermission::AutoResume
            )
            | (ResidentPermission::Observe, ResidentPermission::Observe)
    )
}

fn extract_last_reply_summary(events: &[StructuredSessionEvent]) -> String {
    for ev in events.iter().rev() {
        match ev {
            StructuredSessionEvent::AgentMessage { text }
            | StructuredSessionEvent::AgentDelta { text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return trimmed.chars().take(160).collect();
                }
            }
            _ => {}
        }
    }
    "完了".to_string()
}

fn evaluate_fix_turn_outcome(
    state: &DesktopAppState,
    primary_repo: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    pr_head_sha: &str,
    last_action: &crate::resident_pr::PrLastAction,
) -> FixTurnOutcome {
    if last_action.pr_number.is_some_and(|n| n != pr_num) {
        return FixTurnOutcome::Interrupted {
            reason: "対象 PR が修正開始時と一致しないため push を中止しました".to_string(),
        };
    }
    if last_action
        .repo_path
        .as_deref()
        .is_some_and(|rp| rp != primary_repo)
    {
        return FixTurnOutcome::Interrupted {
            reason: "対象リポジトリが修正開始時と一致しないため push を中止しました".to_string(),
        };
    }
    let Some(ref expected_rid) = last_action.runner_instance_id else {
        return FixTurnOutcome::Interrupted {
            reason: "修正ターンの実行元識別子が未記録のため push を中止しました".to_string(),
        };
    };
    if expected_rid != state.runner.instance_id() {
        return FixTurnOutcome::Interrupted {
            reason: "再起動により修正ターンのランナーが切り替わったため push を中止しました".to_string(),
        };
    }
    let Some(snap) = state.runner.snapshot(&target.session_id) else {
        return FixTurnOutcome::Interrupted {
            reason: "再起動等により修正ターンの実行履歴が失われたため push を中止しました".to_string(),
        };
    };
    let Some(expected_seq) = last_action.turn_seq else {
        return FixTurnOutcome::Interrupted {
            reason: "修正ターンの識別子が未記録のため push を中止しました".to_string(),
        };
    };
    if snap.turn_seq != expected_seq {
        return FixTurnOutcome::Interrupted {
            reason: format!(
                "修正ターン後に別ターンが実行されたため push を中止しました (expected={expected_seq}, actual={})",
                snap.turn_seq
            ),
        };
    }
    match snap.status {
        SessionStatus::Running | SessionStatus::AwaitingApproval => return FixTurnOutcome::InProgress,
        SessionStatus::Failed => {
            let reason = last_turn_failed_reason(&snap.events)
                .unwrap_or_else(|| "修正ターンが失敗しました".to_string());
            return FixTurnOutcome::Failed { reason };
        }
        SessionStatus::Idle => {
            return FixTurnOutcome::Interrupted {
                reason: "修正ターンが中断されたため push を中止しました".to_string(),
            };
        }
        SessionStatus::Completed => {}
    }
    if let Some(err) = last_turn_failed_reason(&snap.events) {
        return FixTurnOutcome::Failed { reason: err };
    }
    if target.manually_stopped || target.has_pending_approval {
        return FixTurnOutcome::Interrupted {
            reason: "手動停止または承認待ちのため push を中止しました".to_string(),
        };
    }
    if !target.stop_reason.is_empty()
        && !matches!(
            target.stop_reason.as_str(),
            "none" | "completed" | "ci_or_conflict"
        )
    {
        return FixTurnOutcome::Failed {
            reason: target.stop_reason.clone(),
        };
    }
    let Some(ref wt_path) = target.worktree_path else {
        return FixTurnOutcome::Interrupted {
            reason: "ワークツリー経路が不明のため push を中止しました".to_string(),
        };
    };
    let Some(ref wt_branch) = target.worktree_branch else {
        return FixTurnOutcome::Interrupted {
            reason: "ワークツリーブランチが不明のため push を中止しました".to_string(),
        };
    };
    let wt = Path::new(wt_path);
    let Ok(head_out) = WorktreeManager::run_git(wt, &["rev-parse", "HEAD"]) else {
        return FixTurnOutcome::Interrupted {
            reason: "ローカル HEAD を取得できないため push を中止しました".to_string(),
        };
    };
    if !head_out.status.success() {
        return FixTurnOutcome::Interrupted {
            reason: "ローカル HEAD を取得できないため push を中止しました".to_string(),
        };
    }
    let local_head = String::from_utf8_lossy(&head_out.stdout).trim().to_string();
    if local_head == pr_head_sha {
        return FixTurnOutcome::NoChanges;
    }
    let Some(base_sha) = last_action
        .local_head_sha
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return FixTurnOutcome::Interrupted {
            reason: "修正開始時のローカル HEAD が未記録のため push を中止しました".to_string(),
        };
    };
    if local_head == base_sha {
        return FixTurnOutcome::Interrupted {
            reason: "この修正ターンで新規コミットが生成されなかったため（既存の未Pushコミットのみ）push を中止しました".to_string(),
        };
    }
    if !pr_head_sha.trim().is_empty() && base_sha != pr_head_sha.trim() {
        return FixTurnOutcome::Interrupted {
            reason: "修正開始時のローカル HEAD と PR head が一致しないため（既存の未Pushコミットを含む可能性）push を中止しました".to_string(),
        };
    }
    let anc_ok = WorktreeManager::run_git(
        wt,
        &["merge-base", "--is-ancestor", base_sha, "HEAD"],
    )
    .is_ok_and(|o| o.status.success());
    if !anc_ok {
        return FixTurnOutcome::Interrupted {
            reason: "修正開始時 HEAD からの派生コミットが確認できないため push を中止しました".to_string(),
        };
    }
    let mgr = WorktreeManager::new(primary_repo, format!("{primary_repo}/.worktrees"));
    let repo_name = Path::new(primary_repo)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project");
    let mut profile = HarnessProfile::auto_profile_repo(Path::new(primary_repo), repo_name);
    let verify = Harness2Engine::verify_worktree_with_scope(
        &mut profile,
        &target.session_id,
        &target.title,
        wt_branch,
        wt_path,
        "fast",
        &mgr,
        &crate::now_iso8601_utc(),
    );
    if !verify.passed || verify.has_conflicts {
        let detail = verify
            .findings
            .first()
            .cloned()
            .or_else(|| verify.diagnostics.first().cloned())
            .unwrap_or_else(|| "ワークツリー検証に失敗しました".to_string());
        return FixTurnOutcome::Failed { reason: detail };
    }
    FixTurnOutcome::Succeeded {
        verified_head_sha: local_head,
    }
}

fn patch_session_json_in_workspace_with_kind<F>(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
    mut mutate: F,
) -> Result<bool, String>
where
    F: FnMut(&mut BTreeMap<String, JsonValue>, bool) -> bool,
{
    let io_guard = lock_or_recover(&state.state_io_lock);
    let Some((_, mut parsed)) = state.read_workspace_state_for_repo_cached(&io_guard, storage_root)? else {
        return Err("workspace-state.json が見つかりません".to_string());
    };
    let mut updated = false;
    let mut patch_arr = |arr: &mut Vec<JsonValue>, is_epic_item: bool| {
        for item in arr.iter_mut() {
            if item.get("id").and_then(JsonValue::as_str) == Some(session_id) {
                if let JsonValue::Object(ref mut obj) = item {
                    let before = JsonValue::Object(obj.clone()).to_json_string();
                    if mutate(obj, is_epic_item) {
                        let after = JsonValue::Object(obj.clone()).to_json_string();
                        if before != after {
                            updated = true;
                        }
                    }
                }
            }
        }
    };
    if let JsonValue::Object(ref mut root) = parsed {
        if let Some(JsonValue::Array(ref mut quicks)) = root.get_mut("quickSessions") {
            patch_arr(quicks, false);
        }
        if let Some(JsonValue::Array(ref mut epics)) = root.get_mut("epics") {
            for ep in epics.iter_mut() {
                if let JsonValue::Object(ref mut ep_obj) = ep {
                    if let Some(JsonValue::Array(ref mut items)) = ep_obj.get_mut("items") {
                        patch_arr(items, true);
                    }
                }
            }
        }
        if updated {
            let next_ver = root
                .get("workspaceSaveVersion")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0)
                + 1;
            root.insert("workspaceSaveVersion".to_string(), JsonValue::Uint(next_ver));
        }
    }
    if !updated {
        return Ok(false);
    }
    let serialized = parsed.to_json_string();
    let path_str = DesktopAppState::state_file_path_for_repo(storage_root);
    atomic_write_string(Path::new(&path_str), &serialized).map_err(|e| e.to_string())?;
    state.store_workspace_state_cache_locked(storage_root, &serialized, &parsed);
    state.update_workspace_metadata_locked(storage_root, Some(&parsed), None);
    if storage_root == state.current_repo_path() {
        state.sync_harness_from_parsed(&parsed);
    }
    Ok(true)
}

fn patch_session_json_in_workspace<F>(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
    mut mutate: F,
) -> Result<bool, String>
where
    F: FnMut(&mut BTreeMap<String, JsonValue>) -> bool,
{
    patch_session_json_in_workspace_with_kind(state, storage_root, session_id, |obj, _| mutate(obj))
}

fn sync_linked_pr_in_workspace(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
    pr_number: u64,
    pr_state: &str,
    pr_url: Option<&str>,
) -> Result<bool, String> {
    let update_entry = |obj: &mut BTreeMap<String, JsonValue>| {
        obj.insert("state".to_string(), JsonValue::Str(pr_state.to_string()));
        if let Some(url) = pr_url.filter(|u| !u.trim().is_empty()) {
            obj.insert("url".to_string(), JsonValue::Str(url.to_string()));
        }
    };
    patch_session_json_in_workspace(state, storage_root, session_id, |sess| {
        let mut changed = false;
        if let Some(JsonValue::Array(ref mut prs)) = sess.get_mut("linkedPrs") {
            for pr in prs.iter_mut() {
                if pr.get("number").and_then(JsonValue::as_u64) == Some(pr_number) {
                    if let JsonValue::Object(ref mut obj) = pr {
                        update_entry(obj);
                        changed = true;
                    }
                }
            }
        }
        if let Some(JsonValue::Object(ref mut pr_obj)) = sess.get_mut("linkedPr") {
            if pr_obj.get("number").and_then(JsonValue::as_u64) == Some(pr_number) {
                update_entry(pr_obj);
                changed = true;
            }
        }
        changed
    })
}

fn sync_linked_issue_in_workspace(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
    issue_number: u64,
    issue_state: &str,
    issue_url: Option<&str>,
) -> Result<bool, String> {
    let update_entry = |obj: &mut BTreeMap<String, JsonValue>| {
        obj.insert("state".to_string(), JsonValue::Str(issue_state.to_string()));
        if let Some(url) = issue_url.filter(|u| !u.trim().is_empty()) {
            obj.insert("url".to_string(), JsonValue::Str(url.to_string()));
        }
    };
    patch_session_json_in_workspace(state, storage_root, session_id, |sess| {
        let mut changed = false;
        if let Some(JsonValue::Array(ref mut issues)) = sess.get_mut("linkedIssues") {
            for iss in issues.iter_mut() {
                if iss.get("number").and_then(JsonValue::as_u64) == Some(issue_number) {
                    if let JsonValue::Object(ref mut obj) = iss {
                        update_entry(obj);
                        changed = true;
                    }
                }
            }
        }
        if let Some(JsonValue::Object(ref mut iss_obj)) = sess.get_mut("linkedIssue") {
            if iss_obj.get("number").and_then(JsonValue::as_u64) == Some(issue_number) {
                update_entry(iss_obj);
                changed = true;
            }
        }
        changed
    })
}

/// 起動前の永続化と準備の間に取消が入った場合だけ、自分が書いた記録を戻す。
/// 更新された別ターンの記録やユーザーによる設定変更は上書きしない。
struct LaunchMarker {
    field: &'static str,
    previous: Option<JsonValue>,
    written: String,
}

impl LaunchMarker {
    fn set(obj: &mut BTreeMap<String, JsonValue>, field: &'static str, written: JsonValue) -> Self {
        // 保存後に Uint が Number として再読されても、同じ JSON なら自分の記録。
        let serialized = written.to_json_string();
        let previous = obj.insert(field.to_owned(), written);
        Self {
            field,
            previous,
            written: serialized,
        }
    }

    fn matches(&self, session: &BTreeMap<String, JsonValue>) -> bool {
        session
            .get(self.field)
            .is_some_and(|v| v.to_json_string() == self.written)
    }

    fn restore(&self, state: &DesktopAppState, storage_root: &str, session_id: &str) -> Result<(), String> {
        patch_session_json_in_workspace(state, storage_root, session_id, |obj| {
            if !self.matches(obj) {
                return false;
            }
            if let Some(ref previous) = self.previous {
                obj.insert(self.field.to_owned(), previous.clone());
            } else {
                obj.remove(self.field);
            }
            true
        })?;
        Ok(())
    }
}

#[expect(clippy::too_many_arguments, reason = "autoResumeState の各フィールドを明示して永続化するため")]
fn patch_auto_resume_state(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
    date_key: &str,
    count_today: u64,
    stop_reason: &str,
    escalated: bool,
    now_epoch: u64,
    pending_turn_seq: Option<u64>,
    pending_runner_instance_id: Option<&str>,
) -> Result<LaunchMarker, String> {
    let mut b = JsonObjectBuilder::new()
        .str("dateKey", date_key)
        .num_u64("countToday", count_today)
        .num_u64("lastAttemptAt", now_epoch.saturating_mul(1000))
        .str("lastStopReason", stop_reason)
        .bool_val("escalatedToHuman", escalated);
    if let Some(seq) = pending_turn_seq {
        b = b.num_u64("pendingTurnSeq", seq);
    }
    if let Some(rid) = pending_runner_instance_id.filter(|s| !s.is_empty()) {
        b = b.str("pendingRunnerInstanceId", rid);
    }
    let ar_val = b.build();
    let mut marker = None;
    let saved = patch_session_json_in_workspace(state, storage_root, session_id, |obj| {
        marker = Some(LaunchMarker::set(obj, "autoResumeState", ar_val.clone()));
        true
    })?;
    marker.filter(|_| saved)
        .ok_or_else(|| format!("セッション {session_id} の autoResumeState 保存先が見つかりません"))
}

fn classify_failure_reason(err: &str) -> (&'static str, &'static str) {
    let lower = err.to_lowercase();
    if lower.contains("rate limit")
        || lower.contains("429")
        || lower.contains("quota")
        || lower.contains("overloaded")
        || lower.contains("usage limit")
    {
        ("rate_limit", "レート制限・クォータ")
    } else if lower.contains("auth") || lower.contains("login") || lower.contains("unauthorized") {
        ("auth_required", "認証待ち")
    } else if lower.contains("disconnect") || lower.contains("network") || lower.contains("timeout") {
        ("disconnected", "接続切れ")
    } else {
        ("cli_error", "CLIエラー")
    }
}

fn collect_pending_auto_resume_sessions(parsed: &JsonValue) -> Vec<(String, u64, Option<String>)> {
    let mut out = Vec::new();
    let mut push_from = |s: &JsonValue| {
        let Some(sid) = s.get("id").and_then(JsonValue::as_str) else {
            return;
        };
        let Some(ar) = s.get("autoResumeState") else {
            return;
        };
        if let Some(seq) = ar
            .get("pendingTurnSeq")
            .and_then(JsonValue::as_u64)
            .filter(|&n| n > 0)
        {
            let rid = ar
                .get("pendingRunnerInstanceId")
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(ToString::to_string);
            out.push((sid.to_string(), seq, rid));
        }
    };
    if let Some(quicks) = parsed.get("quickSessions").and_then(JsonValue::as_array) {
        for q in quicks {
            push_from(q);
        }
    }
    if let Some(epics) = parsed.get("epics").and_then(JsonValue::as_array) {
        for ep in epics {
            if let Some(items) = ep.get("items").and_then(JsonValue::as_array) {
                for item in items {
                    push_from(item);
                }
            }
        }
    }
    out
}

fn is_protected_reconcile_state(obj: &BTreeMap<String, JsonValue>) -> bool {
    let sess_val = JsonValue::Object(obj.clone());
    let has_pending_approval = sess_val.get("pendingApproval").is_some_and(|pa| {
        !matches!(pa, JsonValue::Null)
            && !pa.get("resolved").and_then(JsonValue::as_bool).unwrap_or(false)
    });
    is_manual_stop_session(&sess_val)
        || has_pending_approval
        || obj.get("stopReason").and_then(JsonValue::as_str) == Some("approval_wait")
}

fn set_session_summary_field(
    obj: &mut BTreeMap<String, JsonValue>,
    is_epic_item: bool,
    text: &str,
) {
    if is_epic_item {
        obj.insert("stateSummary".to_string(), JsonValue::Str(text.to_string()));
    } else {
        obj.remove("stateSummary");
        obj.insert("summary".to_string(), JsonValue::Str(text.to_string()));
    }
}

fn apply_auto_resume_success(
    obj: &mut BTreeMap<String, JsonValue>,
    is_epic_item: bool,
) {
    obj.insert("finalStatus".to_string(), JsonValue::Str("completed".to_string()));
    obj.remove("stopReason");
    if is_epic_item {
        let health = obj.get("health").and_then(JsonValue::as_str).unwrap_or("");
        if matches!(health, "needs_decision" | "blocked" | "in_progress" | "") {
            obj.insert("health".to_string(), JsonValue::Str("ready_for_review".to_string()));
        }
    } else {
        let status = obj.get("status").and_then(JsonValue::as_str).unwrap_or("");
        if status != "done" {
            obj.insert("status".to_string(), JsonValue::Str("idle".to_string()));
        }
    }
    set_session_summary_field(obj, is_epic_item, "自動再開で完了");
    if let Some(JsonValue::Object(ref mut pd)) = obj.get_mut("pulseDigest") {
        pd.remove("stopReason");
        pd.insert(
            "blockerReason".to_string(),
            JsonValue::Str("実行完了（レビュー可能）".to_string()),
        );
    }
}

fn apply_auto_resume_failure(
    obj: &mut BTreeMap<String, JsonValue>,
    is_epic_item: bool,
    err: &str,
) {
    let (new_stop, _) = classify_failure_reason(err);
    obj.insert("finalStatus".to_string(), JsonValue::Str("failed".to_string()));
    obj.insert("stopReason".to_string(), JsonValue::Str(new_stop.to_string()));
    if is_epic_item {
        obj.insert("health".to_string(), JsonValue::Str("needs_decision".to_string()));
    } else {
        obj.insert("status".to_string(), JsonValue::Str("needs_decision".to_string()));
    }
    set_session_summary_field(obj, is_epic_item, err);
    if let Some(JsonValue::Object(ref mut pd)) = obj.get_mut("pulseDigest") {
        pd.insert("blockerReason".to_string(), JsonValue::Str(err.to_string()));
        pd.insert("stopReason".to_string(), JsonValue::Str(new_stop.to_string()));
    }
}

fn apply_auto_resume_reconcile_to_session(
    obj: &mut BTreeMap<String, JsonValue>,
    is_epic_item: bool,
    succeeded: bool,
    err_reason: Option<&str>,
    ext_id: Option<&str>,
    restarted_lost: bool,
) -> bool {
    if let Some(eid) = ext_id.filter(|s| !s.trim().is_empty()) {
        obj.insert("externalSessionId".to_string(), JsonValue::Str(eid.to_string()));
    }
    let protected = is_protected_reconcile_state(obj);
    if let Some(JsonValue::Object(ref mut ar)) = obj.get_mut("autoResumeState") {
        ar.remove("pendingTurnSeq");
        ar.remove("pendingRunnerInstanceId");
        if !protected && succeeded {
            ar.insert("lastStopReason".to_string(), JsonValue::Str(String::new()));
            ar.insert("escalatedToHuman".to_string(), JsonValue::Bool(false));
        } else if restarted_lost {
            ar.insert("escalatedToHuman".to_string(), JsonValue::Bool(true));
        }
    }
    if protected {
        return true;
    }
    if succeeded {
        apply_auto_resume_success(obj, is_epic_item);
        return true;
    }
    if restarted_lost {
        let final_status = obj.get("finalStatus").and_then(JsonValue::as_str).unwrap_or("");
        if !matches!(final_status, "failed" | "completed") {
            set_session_summary_field(obj, is_epic_item, "再起動により自動再開の結果が未確認");
        }
        return true;
    }
    if let Some(err) = err_reason {
        apply_auto_resume_failure(obj, is_epic_item, err);
    }
    true
}

fn reconcile_pending_auto_resumes_for_project(
    state: &DesktopAppState,
    storage_root: &str,
    parsed: &JsonValue,
) -> bool {
    let mut ignored = Vec::new();
    reconcile_pending_auto_resumes_for_project_with_outcomes(
        state,
        "reconcile",
        storage_root,
        parsed,
        &mut ignored,
    )
}

fn session_auto_resume_is_retry(parsed: &JsonValue, sid: &str) -> bool {
    find_session_in_workspace(parsed, sid)
        .and_then(|s| s.get("autoResumeState"))
        .and_then(|ar| ar.get("countToday"))
        .and_then(JsonValue::as_u64)
        .unwrap_or(0)
        > 1
}

fn reconcile_pending_auto_resumes_for_project_with_outcomes(
    state: &DesktopAppState,
    project_id: &str,
    storage_root: &str,
    parsed: &JsonValue,
    outcome_samples: &mut Vec<ResidentOutcomeSample>,
) -> bool {
    let pending = collect_pending_auto_resume_sessions(parsed);
    if pending.is_empty() {
        return false;
    }
    let current_runner_id = state.runner.instance_id();
    let mut any_updated = false;
    for (sid, expected_seq, expected_runner_id) in pending {
        let outcome_key = match expected_runner_id.as_deref() {
            Some(rid) => format!("auto-resume-outcome:{project_id}:{sid}:{rid}:seq{expected_seq}"),
            None => format!("auto-resume-outcome:{project_id}:{sid}:seq{expected_seq}"),
        };
        let is_rework = session_auto_resume_is_retry(parsed, &sid);
        let runner_unverified = expected_runner_id
            .as_deref()
            .is_none_or(|rid| rid != current_runner_id);
        let snap_seq_opt = if runner_unverified {
            None
        } else {
            state.runner.snapshot_with_seq(&sid)
        };
        let Some(snap_seq) = snap_seq_opt else {
            let _ = patch_session_json_in_workspace_with_kind(
                state,
                storage_root,
                &sid,
                |obj, is_epic| apply_auto_resume_reconcile_to_session(obj, is_epic, false, None, None, true),
            );
            outcome_samples.push(ResidentOutcomeSample {
                key: outcome_key,
                is_rework,
                is_failure: true,
            });
            any_updated = true;
            continue;
        };
        let snap = &snap_seq.snapshot;
        if snap.turn_seq == expected_seq
            && matches!(snap.status, SessionStatus::Running | SessionStatus::AwaitingApproval)
        {
            continue;
        }
        state.reconcile_direct_turn_spine(&sid, snap, snap_seq.base_event_seq);
        if snap.turn_seq != expected_seq {
            let _ = patch_session_json_in_workspace_with_kind(
                state,
                storage_root,
                &sid,
                |obj, is_epic| {
                    apply_auto_resume_reconcile_to_session(
                        obj,
                        is_epic,
                        false,
                        None,
                        snap.external_session_id.as_deref(),
                        true,
                    )
                },
            );
            outcome_samples.push(ResidentOutcomeSample {
                key: outcome_key,
                is_rework,
                is_failure: true,
            });
            any_updated = true;
            continue;
        }
        let failed_reason = if snap.status == SessionStatus::Failed {
            Some(
                last_turn_failed_reason(&snap.events)
                    .unwrap_or_else(|| "自動再開ターンが失敗しました".to_string()),
            )
        } else {
            last_turn_failed_reason(&snap.events)
        };
        let succeeded = snap.status == SessionStatus::Completed && failed_reason.is_none();
        let ext_id = snap.external_session_id.clone();
        let _ = patch_session_json_in_workspace_with_kind(state, storage_root, &sid, |obj, is_epic| {
            apply_auto_resume_reconcile_to_session(
                obj,
                is_epic,
                succeeded,
                failed_reason.as_deref(),
                ext_id.as_deref(),
                false,
            )
        });
        outcome_samples.push(ResidentOutcomeSample {
            key: outcome_key,
            is_rework,
            is_failure: !succeeded,
        });
        any_updated = true;
    }
    any_updated
}

fn patch_pr_autopilot_state(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
    next_state: &PrAutopilotStateDoc,
) -> Result<bool, String> {
    Ok(stage_pr_state(state, storage_root, session_id, next_state)?.is_some())
}

fn stage_pr_state(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
    next_state: &PrAutopilotStateDoc,
) -> Result<Option<LaunchMarker>, String> {
    let state_val = next_state.to_json_value();
    let mut marker = None;
    let saved = patch_session_json_in_workspace(state, storage_root, session_id, |obj| {
        let Some(mut pa_obj) = obj.get("prAutopilot").and_then(JsonValue::as_object).cloned() else {
            return false;
        };
        let mode = pa_obj.get("mode").and_then(JsonValue::as_str).unwrap_or("off");
        if !matches!(mode, "auto_fix" | "auto_fix_merge") {
            return false;
        }
        pa_obj.insert("state".to_string(), state_val.clone());
        marker = Some(LaunchMarker::set(obj, "prAutopilot", JsonValue::Object(pa_obj)));
        true
    })?;
    Ok(marker.filter(|_| saved))
}

fn clear_pr_last_action_in_workspace(
    state: &DesktopAppState,
    storage_root: &str,
    session_id: &str,
) -> Result<bool, String> {
    patch_session_json_in_workspace(state, storage_root, session_id, |obj| {
        let Some(mut pa_obj) = obj
            .get("prAutopilot")
            .and_then(JsonValue::as_object)
            .cloned()
        else {
            return false;
        };
        let Some(mut st_obj) = pa_obj
            .get("state")
            .and_then(JsonValue::as_object)
            .cloned()
        else {
            return false;
        };
        if st_obj.remove("lastAction").is_none() {
            return false;
        }
        pa_obj.insert("state".to_string(), JsonValue::Object(st_obj));
        obj.insert("prAutopilot".to_string(), JsonValue::Object(pa_obj));
        true
    })
}

fn find_session_in_workspace<'a>(parsed: &'a JsonValue, session_id: &str) -> Option<&'a JsonValue> {
    if let Some(quicks) = parsed.get("quickSessions").and_then(JsonValue::as_array) {
        if let Some(found) = quicks
            .iter()
            .find(|s| s.get("id").and_then(JsonValue::as_str) == Some(session_id))
        {
            return Some(found);
        }
    }
    if let Some(epics) = parsed.get("epics").and_then(JsonValue::as_array) {
        for ep in epics {
            if let Some(items) = ep.get("items").and_then(JsonValue::as_array) {
                if let Some(found) = items
                    .iter()
                    .find(|s| s.get("id").and_then(JsonValue::as_str) == Some(session_id))
                {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn confirm_execution_allowed(
    state: &DesktopAppState,
    project_id: &str,
    storage_root: &str,
    session_id: &str,
    required_perm: ResidentPermission,
) -> Option<ProjectRecord> {
    if lock_or_recover(&state.resident_agent).runtime.global_paused {
        return None;
    }
    let proj = {
        let registry = lock_or_recover(&state.project_registry);
        registry.find_by_id(project_id).cloned()?
    };
    if proj.archived || !proj.resident_agent.enabled {
        return None;
    }
    let perm_ok = match required_perm {
        ResidentPermission::Observe => true,
        ResidentPermission::AutoResume => proj.resident_agent.permission.allows_auto_resume(),
        ResidentPermission::AutoFix => proj.resident_agent.permission.allows_auto_fix(),
    };
    if !perm_ok {
        return None;
    }
    if let Some(ref primary) = proj.primary_repo_path {
        if !Path::new(primary).is_dir() {
            return None;
        }
    }
    if is_session_busy_in_app(state, session_id) {
        return None;
    }
    let mut parsed = {
        let io_guard = lock_or_recover(&state.state_io_lock);
        let Ok(Some((_, v))) = state.read_workspace_state_for_repo_cached(&io_guard, storage_root)
        else {
            return None;
        };
        v
    };
    DesktopAppState::hydrate_session_logs_value(storage_root, &mut parsed, false);
    let sess = find_session_in_workspace(&parsed, session_id)?;
    if is_session_done(sess) || has_pending_queued_turn(sess) {
        return None;
    }
    let manually_stopped = sess
        .get("manuallyStopped")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let (stop_reason, _) = classify_session_stop(sess);
    if manually_stopped
        || matches!(
            stop_reason,
            "stopped" | "cancelled" | "approval_wait" | "needs_input" | "auth_required"
        )
    {
        return None;
    }
    if required_perm == ResidentPermission::AutoFix {
        let pa_mode = sess
            .get("prAutopilot")
            .and_then(|c| c.get("mode"))
            .and_then(JsonValue::as_str)
            .unwrap_or("off");
        let wt_mode = sess.get("worktreeMode").and_then(JsonValue::as_str);
        let wt_path = sess
            .get("worktreePath")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if !matches!(pa_mode, "auto_fix" | "auto_fix_merge")
            || wt_mode == Some("current_branch")
            || wt_path.is_none()
        {
            return None;
        }
    }
    Some(proj)
}

fn carry_forward_session_pr_attention(
    session_id: &str,
    prev_pr_attention: &[ResidentAttentionItem],
    pr_attention_out: &mut Vec<ResidentAttentionItem>,
) {
    for item in prev_pr_attention {
        if item.session_id == session_id {
            pr_attention_out.push(item.clone());
        }
    }
}

fn merge_pr_attention_items(
    attention_items: &mut Vec<ResidentAttentionItem>,
    pr_attention_items: &[ResidentAttentionItem],
) {
    for pr_item in pr_attention_items {
        if !attention_items.iter().any(|a| {
            a.session_id == pr_item.session_id
                && a.pr_number == pr_item.pr_number
                && a.stop_reason == pr_item.stop_reason
        }) {
            attention_items.push(pr_item.clone());
        }
    }
}

struct ResidentOutcomeSample {
    key: String,
    is_rework: bool,
    is_failure: bool,
}

#[derive(Debug, Clone)]
struct FinalizedOutcomeRecord {
    key: String,
    session_id: String,
    action_kind: String,
    summary: String,
    outcome_str: String,
}

/// 同じ候補が再評価されても、前の判断の実行権は持ち越さない。
#[derive(Clone, Copy)]
struct SelectedAction<'a> {
    candidate: &'a crate::chia::ChiaCandidate,
    fingerprint: &'a str,
    evaluation: u64,
}

impl SelectedAction<'_> {
    fn current(self, mgr: &ResidentAgentManager, context: &ChiaProviderContext) -> bool {
        let selected = self.candidate;
        mgr.chia_evaluation_current(self.evaluation, context)
            && mgr.chia.last_llm_fingerprint.as_deref() == Some(self.fingerprint)
            && mgr.chia.decision.state == crate::chia::ChiaLifecycleState::Acting
            && mgr.chia.candidates.iter().any(|live| {
                live.executable_autonomously
                    && live.action_kind == selected.action_kind
                    && live.project_id == selected.project_id
                    && live.session_id == selected.session_id
                    && live.kind == selected.kind
                    && live.epic_id == selected.epic_id
                    && live.permission == selected.permission
                    && live.pr_number == selected.pr_number
                    && live.stop_reason == selected.stop_reason
            })
    }
}

/// 収集中の検証済み修正の push にも、監視を開始した世代を引き継ぐ。
#[derive(Clone, Copy, Default)]
struct LaunchPermit<'a> {
    generation: u64,
    now_epoch: u64,
    selected: Option<SelectedAction<'a>>,
}

impl LaunchPermit<'_> {
    fn current(self, state: &DesktopAppState, proj: &ProjectRecord) -> bool {
        let evaluation = self
            .selected
            .map(|s| (s, state.chia_effective_provider_context()));
        let same_project = lock_or_recover(&state.project_registry)
            .find_by_id(&proj.id)
            .is_some_and(|p| {
                !p.archived
                    && p.resident_agent.enabled
                    && p.resident_agent.permission == proj.resident_agent.permission
                    && p.space_id == proj.space_id
                    && p.primary_repo_path == proj.primary_repo_path
                    && p.linked_repo_paths == proj.linked_repo_paths
                    && p.default_agent == proj.default_agent
                    && p.default_model == proj.default_model
                    && p.default_approval_mode == proj.default_approval_mode
            });
        let mgr = lock_or_recover(&state.resident_agent);
        same_project
            && !mgr.runtime.global_paused
            && self.generation == mgr.chia_pause_generation
            && mgr
                .runtime
                .projects
                .get(&proj.id)
                .is_none_or(|rt| self.now_epoch >= rt.next_allowed_tick_epoch)
            && evaluation.is_none_or(|(s, context)| {
                s.candidate.project_id == proj.id
                    && s.candidate.permission == proj.resident_agent.permission.as_str()
                    && s.current(&mgr, &context)
            })
    }
}

/// ワークツリーやプロバイダーの準備も I/O を伴う。ランナーに渡す直前にも
/// 同じセッション・作業先・権限であることを読み直す。
struct ResidentLaunch<'a> {
    state: &'a DesktopAppState,
    project: &'a ProjectRecord,
    storage: &'a str,
    target: &'a SessionScanTarget,
    permit: LaunchPermit<'a>,
    required: ResidentPermission,
}

impl ResidentLaunch<'_> {
    fn current(&self, marker: &LaunchMarker) -> bool {
        let expected = self.target;
        let sid = &expected.session_id;
        if confirm_execution_allowed(self.state, &self.project.id, self.storage, sid, self.required)
            .is_none()
        {
            return false;
        }
        let Some(actual) =
            find_scan_target_for_session(self.state, self.project, self.storage, sid, Some(marker))
        else {
            return false;
        };
        let same_session = actual.kind == expected.kind
            && actual.epic_id == expected.epic_id
            && actual.agent_slug == expected.agent_slug
            && actual.approval_mode == expected.approval_mode
            && actual.model_variant == expected.model_variant
            && actual.external_session_id == expected.external_session_id;
        let same_worktree = actual.worktree_path == expected.worktree_path
            && actual.worktree_mode == expected.worktree_mode
            && actual.worktree_branch == expected.worktree_branch
            && actual.base_branch == expected.base_branch;
        let same_pr = self.permit.selected.is_none_or(|s| {
            s.candidate.action_kind != crate::chia::ChiaActionKind::AutoFixPr
                || actual
                    .open_prs
                    .iter()
                    .any(|(n, _)| Some(*n) == s.candidate.pr_number)
        });
        same_session
            && same_worktree
            && same_pr
            && actual.stop_reason == expected.stop_reason
            && self.permit.current(self.state, self.project)
    }

    fn start(&self, prompt: &str, marker: &LaunchMarker) -> Result<bool, String> {
        let target = self.target;
        if !self.current(marker) {
            marker.restore(self.state, self.storage, &target.session_id)?;
            return Ok(false);
        }
        let mut cancelled = false;
        let model_variant = resident_model_variant(self.state, target);
        let result = self.state.spawn_direct_worktree_session_for_project(
            self.storage,
            self.project,
            &target.session_id,
            target.epic_id.as_deref(),
            &target.title,
            &target.base_branch,
            parse_agent_kind(&target.agent_slug),
            prompt,
            model_variant.as_deref(),
            target.approval_mode.as_deref(),
            target.external_session_id.as_deref(),
            HarnessMode::NativeFirst,
            target.worktree_mode.as_deref(),
            target.worktree_path.as_deref(),
            || {
                #[cfg(all(test, unix))]
                tests::planned_launch::before_runner(self.state);
                cancelled = !self.current(marker);
                !cancelled
            },
        );
        if cancelled || (result.is_err() && !self.permit.current(self.state, self.project)) {
            marker.restore(self.state, self.storage, &target.session_id)?;
            return Ok(false);
        }
        result.map(|_| true)
    }
}

#[derive(Default)]
struct ProjectTickContext<'a> {
    permit: LaunchPermit<'a>,
    action_summary: Option<String>,
    outcome_samples: Vec<ResidentOutcomeSample>,
    launched_run: Option<TrackedAutonomousRun>,
    finalized_outcomes: Vec<FinalizedOutcomeRecord>,
}

#[cfg(test)]
fn evaluate_single_project(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    now_epoch: u64,
    prev_runtime: &ResidentProjectPersisted,
    prev_pr_attention: &[ResidentAttentionItem],
) -> (ResidentProjectPersisted, Vec<ResidentAttentionItem>, Vec<ResidentAttentionItem>) {
    let (rt, att, pr_att, _, _) = evaluate_single_project_with_mode(
        state,
        proj,
        storage_root,
        now_epoch,
        prev_runtime,
        prev_pr_attention,
        None,
    );
    (rt, att, pr_att)
}

fn collect_all_workspace_sessions(parsed: &JsonValue) -> Vec<&JsonValue> {
    let mut out = Vec::new();
    if let Some(epics) = parsed.get("epics").and_then(JsonValue::as_array) {
        for epic in epics {
            if let Some(items) = epic.get("items").and_then(JsonValue::as_array) {
                for item in items {
                    out.push(item);
                }
            }
        }
    }
    if let Some(quicks) = parsed.get("quickSessions").and_then(JsonValue::as_array) {
        for q in quicks {
            out.push(q);
        }
    }
    out
}

fn collect_session_issue_numbers(session: &JsonValue) -> Vec<u64> {
    let mut nums = Vec::new();
    if let Some(n) = session
        .get("linkedIssueNumber")
        .and_then(JsonValue::as_u64)
        .filter(|&n| n > 0)
    {
        nums.push(n);
    }
    if let Some(arr) = session.get("linkedIssues").and_then(JsonValue::as_array) {
        for item in arr {
            if let Some(n) = item
                .get("number")
                .and_then(JsonValue::as_u64)
                .filter(|&n| n > 0)
            {
                if !nums.contains(&n) {
                    nums.push(n);
                }
            }
        }
    }
    nums
}

/// 完了済みセッションの `active_auto_starts` を解除し、未完了セッションの紐付け Issue 集合を返す。
/// また、`production_deploy == Deny` の間に観測された既存 `MERGED` PR をベースライン登録する。
fn reconcile_workspace_auto_starts_and_merged_baseline(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    parsed: &JsonValue,
) -> HashSet<String> {
    use crate::chia_operations::ChiaOperationStore;
    use crate::projects::{ChiaActionPermission, ChiaOperationKind};

    let mut active_dedup_keys = HashSet::new();
    let mut done_dedup_keys = Vec::new();
    let mut merged_pr_nums = Vec::new();

    for session in collect_all_workspace_sessions(parsed) {
        for (pr_num, _) in merged_prs_from_session(session) {
            if !merged_pr_nums.contains(&pr_num) {
                merged_pr_nums.push(pr_num);
            }
        }
        let issue_nums = collect_session_issue_numbers(session);
        if is_session_done(session) {
            for n in issue_nums {
                done_dedup_keys.push(format!("issue:{n}"));
            }
        } else {
            for n in issue_nums {
                active_dedup_keys.insert(format!("issue:{n}"));
            }
        }
    }

    let deploy_denied = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::ProductionDeploy)
        == ChiaActionPermission::Deny;
    let chiasma_home = state.chiasma_home_dir();
    let mut changed = false;
    {
        let mut mgr = lock_or_recover(&state.resident_agent);
        for k in &done_dedup_keys {
            let before = mgr
                .chia
                .operations
                .active_auto_starts
                .get(&proj.id)
                .map_or(0, Vec::len);
            mgr.chia.operations.release_completed_auto_start(&proj.id, k);
            let after = mgr
                .chia
                .operations
                .active_auto_starts
                .get(&proj.id)
                .map_or(0, Vec::len);
            if before != after {
                changed = true;
            }
        }
        if deploy_denied {
            for pr_num in merged_pr_nums {
                let bk = ChiaOperationStore::baseline_merged_pr_key(&proj.id, pr_num);
                if mgr.chia.operations.baseline_merged_pr_keys.insert(bk) {
                    changed = true;
                }
            }
        }
        if changed {
            let _ = mgr.chia.save(&chiasma_home);
        }
    }
    active_dedup_keys
}

/// 設定変更で `production_deploy` を有効化する際、既にマージ済みの PR をさかのぼり対象から除外する。
pub(crate) fn record_merged_prs_baseline_for_project(state: &DesktopAppState, proj: &ProjectRecord) {
    use crate::chia_operations::ChiaOperationStore;
    let chiasma_home = state.chiasma_home_dir();
    let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj);
    let parsed = {
        let io_guard = lock_or_recover(&state.state_io_lock);
        match state.read_workspace_state_for_repo_cached(&io_guard, &storage_root) {
            Ok(Some((_, v))) => v,
            _ => return,
        }
    };
    let mut changed = false;
    let mut mgr = lock_or_recover(&state.resident_agent);
    for session in collect_all_workspace_sessions(&parsed) {
        for (pr_num, _) in merged_prs_from_session(session) {
            let bk = ChiaOperationStore::baseline_merged_pr_key(&proj.id, pr_num);
            if mgr.chia.operations.baseline_merged_pr_keys.insert(bk) {
                changed = true;
            }
        }
    }
    if changed {
        let _ = mgr.chia.save(&chiasma_home);
    }
}

#[expect(clippy::too_many_arguments, reason = "単一未着手Issue候補の提案・承認・自動着手判定に必要")]
fn process_single_new_task_issue(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    num: u64,
    title: &str,
    evidence: &str,
    existing_dedup_keys: &HashSet<String>,
    collect_only: bool,
    now_epoch: u64,
    propose_perm: crate::projects::ChiaActionPermission,
    start_perm: crate::projects::ChiaActionPermission,
) -> bool {
    use crate::chia_operations::{
        handle_new_task_candidate, ChiaApprovalItem, ChiaApprovalStatus,
        ChiaAutoOperationCandidate, ChiaTaskProposal,
    };
    use crate::projects::{ChiaActionPermission, ChiaOperationKind};

    let dedup_key = format!("issue:{num}");
    if !collect_only {
        let mut store = {
            let mgr = lock_or_recover(&state.resident_agent);
            if mgr.runtime.global_paused {
                return false;
            }
            mgr.chia.operations.clone()
        };
        let _ = handle_new_task_candidate(
            &mut store,
            proj,
            Some(num),
            title,
            evidence,
            existing_dedup_keys,
            false,
            now_epoch,
            |t, inum, ev| state.start_chia_new_task_session(proj, t, inum, ev, now_epoch, None),
        );
        lock_or_recover(&state.resident_agent).chia.operations = store;
        return true;
    }

    let mut mgr = lock_or_recover(&state.resident_agent);
    if mgr.runtime.global_paused {
        return false;
    }
    let mut changed = false;
    if propose_perm == ChiaActionPermission::Auto
        && !mgr
            .chia
            .operations
            .proposals
            .iter()
            .any(|p| p.project_id == proj.id && p.dedup_key == dedup_key)
    {
        mgr.chia.operations.proposals.insert(
            0,
            ChiaTaskProposal {
                id: format!("chia-prop-{}-{now_epoch}-{num}", proj.id),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                issue_number: Some(num),
                title: title.to_string(),
                evidence: evidence.to_string(),
                dedup_key: dedup_key.clone(),
                status: "proposed".to_string(),
                session_id: None,
                created_at_epoch: now_epoch,
            },
        );
        mgr.chia.operations.push_record(
            now_epoch,
            &proj.id,
            &proj.name,
            ChiaOperationKind::ProposeNewTask,
            &dedup_key,
            "executed",
            &format!("新規タスクを提案しました: {title}"),
            Some(evidence),
        );
        changed = true;
    } else if propose_perm == ChiaActionPermission::Ask {
        let res = mgr.chia.operations.enqueue_or_refresh_approval(
            ChiaApprovalItem {
                id: format!("chia-op:{}:propose:{dedup_key}", proj.id),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                operation: ChiaOperationKind::ProposeNewTask,
                target_id: dedup_key.clone(),
                title: format!("新規タスク提案: {title}"),
                summary: format!("未着手タスク「{title}」を提案します"),
                evidence: evidence.to_string(),
                snapshot_fingerprint: format!("propose:{dedup_key}:{title}"),
                pr_number: None,
                issue_number: Some(num),
                session_id: None,
                deploy_command: None,
                status: ChiaApprovalStatus::Pending,
                created_at_epoch: now_epoch,
                resolved_at_epoch: None,
                resolution_reason: None,
            },
            now_epoch,
        );
        changed |= res.is_some();
    }
    if start_perm == ChiaActionPermission::Ask {
        let already_active = mgr
            .chia
            .operations
            .active_auto_starts
            .get(&proj.id)
            .is_some_and(|keys| keys.iter().any(|k| k == &dedup_key));
        if !already_active {
            let res = mgr.chia.operations.enqueue_or_refresh_approval(
                ChiaApprovalItem {
                    id: format!("chia-op:{}:autostart:{dedup_key}", proj.id),
                    project_id: proj.id.clone(),
                    project_name: proj.name.clone(),
                    operation: ChiaOperationKind::AutoStartNewTask,
                    target_id: dedup_key.clone(),
                    title: format!("新規タスク自動着手: {title}"),
                    summary: format!("未着手タスク「{title}」のセッションを起動します"),
                    evidence: evidence.to_string(),
                    snapshot_fingerprint: format!("autostart:{dedup_key}:{title}"),
                    pr_number: None,
                    issue_number: Some(num),
                    session_id: None,
                    deploy_command: None,
                    status: ChiaApprovalStatus::Pending,
                    created_at_epoch: now_epoch,
                    resolved_at_epoch: None,
                    resolution_reason: None,
                },
                now_epoch,
            );
            changed |= res.is_some();
        }
    } else if start_perm == ChiaActionPermission::Auto {
        let cand = ChiaAutoOperationCandidate::NewTask {
            project_id: proj.id.clone(),
            issue_number: Some(num),
            title: title.to_string(),
            evidence: evidence.to_string(),
            existing_dedup_keys: existing_dedup_keys.clone(),
        };
        if !mgr.chia.operations.pending_auto_candidates.contains(&cand) {
            mgr.chia.operations.pending_auto_candidates.push(cand);
        }
    }
    changed
}

pub(crate) fn collect_new_task_candidates_with_runner(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    existing_dedup_keys: &HashSet<String>,
    collect_only: bool,
    now_epoch: u64,
    runner: &dyn crate::chia_operations::ChiaCommandRunner,
) {
    use crate::projects::{ChiaActionPermission, ChiaOperationKind};

    let propose_perm = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::ProposeNewTask);
    let start_perm = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::AutoStartNewTask);
    if propose_perm == ChiaActionPermission::Deny && start_perm == ChiaActionPermission::Deny {
        return;
    }
    let Some(ref primary) = proj.primary_repo_path else {
        return;
    };
    if primary.trim().is_empty() {
        return;
    }
    let args = vec![
        "issue".into(),
        "list".into(),
        "--state".into(),
        "open".into(),
        "--json".into(),
        "number,title,url".into(),
        "--limit".into(),
        "20".into(),
    ];
    let Ok(raw) = runner.run_gh(primary, &args) else {
        return;
    };
    let Ok(JsonValue::Array(issues)) = JsonValue::parse(&raw) else {
        return;
    };
    let chiasma_home = state.chiasma_home_dir();
    let mut changed = false;

    for issue in issues {
        let Some(num) = issue.get("number").and_then(JsonValue::as_u64).filter(|&n| n > 0) else {
            continue;
        };
        let title = issue
            .get("title")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if title.is_empty() || existing_dedup_keys.contains(&format!("issue:{num}")) {
            continue;
        }
        let url = issue.get("url").and_then(JsonValue::as_str).unwrap_or("");
        let evidence = if url.is_empty() {
            format!("未着手 Issue #{num}")
        } else {
            format!("未着手 Issue #{num} ({url})")
        };
        changed |= process_single_new_task_issue(
            state,
            proj,
            num,
            &title,
            &evidence,
            existing_dedup_keys,
            collect_only,
            now_epoch,
            propose_perm,
            start_perm,
        );
    }
    if changed {
        let mgr = lock_or_recover(&state.resident_agent);
        let _ = mgr.chia.save(&chiasma_home);
    }
}

fn evaluate_single_project_with_mode(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    now_epoch: u64,
    prev_runtime: &ResidentProjectPersisted,
    prev_pr_attention: &[ResidentAttentionItem],
    collection_generation: Option<u64>,
) -> (
    ResidentProjectPersisted,
    Vec<ResidentAttentionItem>,
    Vec<ResidentAttentionItem>,
    Vec<ResidentOutcomeSample>,
    Vec<FinalizedOutcomeRecord>,
) {
    let collect_only = collection_generation.is_some();
    let generation = collection_generation.unwrap_or_else(|| {
        lock_or_recover(&state.resident_agent).chia_pause_generation
    });
    let mut next_rt = prev_runtime.clone();
    next_rt.last_tick_epoch = now_epoch;

    let mut parsed = {
        let io_guard = lock_or_recover(&state.state_io_lock);
        match state.read_workspace_state_for_repo_cached(&io_guard, storage_root) {
            Ok(Some((_, v))) => v,
            Ok(None) => {
                next_rt.last_outcome = "idle_no_state".to_string();
                next_rt.last_error = None;
                next_rt.consecutive_failures = 0;
                return (next_rt, Vec::new(), Vec::new(), Vec::new(), Vec::new());
            }
            Err(e) => {
                next_rt.consecutive_failures += 1;
                next_rt.next_allowed_tick_epoch = now_epoch + backoff_secs(next_rt.consecutive_failures);
                next_rt.last_outcome = "error".to_string();
                next_rt.last_error = Some(e);
                return (
                    next_rt,
                    prev_pr_attention.to_vec(),
                    prev_pr_attention.to_vec(),
                    Vec::new(),
                    Vec::new(),
                );
            }
        }
    };
    let mut reconcile_samples = Vec::new();
    if reconcile_pending_auto_resumes_for_project_with_outcomes(
        state,
        &proj.id,
        storage_root,
        &parsed,
        &mut reconcile_samples,
    ) {
        let io_guard = lock_or_recover(&state.state_io_lock);
        if let Ok(Some((_, fresh))) =
            state.read_workspace_state_for_repo_cached(&io_guard, storage_root)
        {
            parsed = fresh;
        }
    }
    DesktopAppState::hydrate_session_logs_value(storage_root, &mut parsed, false);

    let mut scan = scan_project_workspace_state(proj, &parsed);
    next_rt.watched_pr_count = scan.watched_pr_count;
    next_rt.watched_issue_count = scan.watched_issue_count;
    next_rt.interrupted_count = scan.interrupted_count;
    next_rt.incomplete_count = scan.incomplete_count;

    let existing_dedup_keys = reconcile_workspace_auto_starts_and_merged_baseline(state, proj, &parsed);
    if !collect_only || collection_generation.is_some() {
        let runner = crate::chia_operations::RealChiaCommandRunner;
        collect_new_task_candidates_with_runner(
            state,
            proj,
            &existing_dedup_keys,
            collect_only,
            now_epoch,
            &runner,
        );
    }

    if scan.targets.is_empty() {
        next_rt.last_outcome = "idle_no_targets".to_string();
        next_rt.last_error = None;
        next_rt.consecutive_failures = 0;
        return (next_rt, scan.attention_items, Vec::new(), reconcile_samples, Vec::new());
    }

    let today = utc_date_key(now_epoch);
    let mut had_error = false;
    let mut last_err_msg: Option<String> = None;
    let mut tick_ctx = ProjectTickContext {
        permit: LaunchPermit { generation, now_epoch, selected: None },
        outcome_samples: reconcile_samples,
        ..ProjectTickContext::default()
    };
    let should_poll_pr = now_epoch.saturating_sub(prev_runtime.last_pr_poll_epoch) >= PR_POLL_INTERVAL_SECS;
    let mut next_pr_attention: Vec<ResidentAttentionItem> = Vec::new();

    for target in &scan.targets {
        if target.has_queued_turn || is_session_busy_in_app(state, &target.session_id) {
            carry_forward_session_pr_attention(
                &target.session_id,
                prev_pr_attention,
                &mut next_pr_attention,
            );
            continue;
        }
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            if !mgr.in_flight_sessions.insert(target.session_id.clone()) {
                carry_forward_session_pr_attention(
                    &target.session_id,
                    prev_pr_attention,
                    &mut next_pr_attention,
                );
                continue;
            }
        }
        let mut session_pr_att = Vec::new();
        let session_result = process_target_session(
            state,
            proj,
            storage_root,
            target,
            &today,
            now_epoch,
            should_poll_pr,
            collect_only,
            &mut scan.attention_items,
            &mut session_pr_att,
            &mut tick_ctx,
        );
        lock_or_recover(&state.resident_agent)
            .in_flight_sessions
            .remove(&target.session_id);
        match session_result {
            Ok(()) => {
                if should_poll_pr {
                    next_pr_attention.extend(session_pr_att);
                } else {
                    carry_forward_session_pr_attention(
                        &target.session_id,
                        prev_pr_attention,
                        &mut next_pr_attention,
                    );
                }
            }
            Err(err) => {
                had_error = true;
                last_err_msg = Some(err);
                carry_forward_session_pr_attention(
                    &target.session_id,
                    prev_pr_attention,
                    &mut next_pr_attention,
                );
            }
        }
    }

    merge_pr_attention_items(&mut scan.attention_items, &next_pr_attention);

    if should_poll_pr && !had_error && (scan.watched_pr_count > 0 || scan.watched_issue_count > 0) {
        next_rt.last_pr_poll_epoch = now_epoch;
    }

    if had_error {
        next_rt.consecutive_failures += 1;
        next_rt.next_allowed_tick_epoch = now_epoch + backoff_secs(next_rt.consecutive_failures);
        next_rt.last_outcome = "error_backoff".to_string();
        next_rt.last_error = last_err_msg;
    } else {
        next_rt.consecutive_failures = 0;
        next_rt.next_allowed_tick_epoch = 0;
        next_rt.last_outcome = if tick_ctx.action_summary.is_some() {
            "acted".to_string()
        } else {
            "ok".to_string()
        };
        next_rt.last_error = None;
        if tick_ctx.action_summary.is_some() {
            next_rt.last_action_summary = tick_ctx.action_summary;
        }
    }
    (
        next_rt,
        scan.attention_items,
        next_pr_attention,
        tick_ctx.outcome_samples,
        tick_ctx.finalized_outcomes,
    )
}

#[expect(clippy::too_many_arguments, reason = "要対応項目の構築に必要なセッションメタデータを明示的に渡すため")]
fn make_pr_attention_item(
    proj: &ProjectRecord,
    target: &SessionScanTarget,
    pr_num: u64,
    pr_url: Option<String>,
    stop_reason: &str,
    reason_label: String,
    question_summary: String,
    last_action_text: Option<String>,
    priority_bonus: u64,
) -> ResidentAttentionItem {
    ResidentAttentionItem {
        project_id: proj.id.clone(),
        project_name: proj.name.clone(),
        session_id: target.session_id.clone(),
        kind: target.kind.clone(),
        epic_id: target.epic_id.clone(),
        epic_name: target.epic_name.clone(),
        title: target.title.clone(),
        agent: target.agent_slug.clone(),
        stop_reason: stop_reason.to_string(),
        reason_label,
        question_summary,
        last_action_text,
        pr_number: Some(pr_num),
        pr_url,
        waiting_ms: 0,
        blocked_work_count: target.blocked_work_count,
        priority_score: (target.blocked_work_count as u64) * 300_000 + priority_bonus,
    }
}

fn sync_target_issues(
    state: &DesktopAppState,
    storage_root: &str,
    primary: &str,
    target: &SessionScanTarget,
) -> Result<(), String> {
    for &issue_num in &target.open_issue_numbers {
        let iss_json = crate::server::pr_watch_routes::fetch_issue_snapshot_for_repo(
            Path::new(primary),
            issue_num,
        )
        .map_err(|(_, msg)| msg)?;
        let iss_state = iss_json
            .get("state")
            .and_then(JsonValue::as_str)
            .unwrap_or("OPEN");
        let iss_url = iss_json.get("url").and_then(JsonValue::as_str);
        sync_linked_issue_in_workspace(
            state,
            storage_root,
            &target.session_id,
            issue_num,
            iss_state,
            iss_url,
        )?;
    }
    Ok(())
}

#[expect(clippy::too_many_arguments, reason = "セッション評価の文脈を明示的に渡すため")]
fn process_target_session(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    target: &SessionScanTarget,
    today: &str,
    now_epoch: u64,
    should_poll_pr: bool,
    collect_only: bool,
    attention_items: &mut Vec<ResidentAttentionItem>,
    pr_attention_items: &mut Vec<ResidentAttentionItem>,
    tick_ctx: &mut ProjectTickContext,
) -> Result<(), String> {
    if let Some(ref primary) = proj.primary_repo_path {
        for (pr_num, _) in &target.merged_prs {
            handle_merged_pr_chia_operations(state, proj, primary, target, *pr_num, collect_only, now_epoch);
        }
    }

    if target.manually_stopped
        || target.has_pending_approval
        || matches!(target.stop_reason.as_str(), "needs_input" | "auth_required")
    {
        return Ok(());
    }

    if matches!(target.stop_reason.as_str(), "disconnected" | "rate_limit")
        && proj.resident_agent.permission.allows_auto_resume()
    {
        if target.stop_reason == "rate_limit"
            && is_provider_in_cooldown(state, &target.agent_slug, now_epoch)
        {
            attention_items.retain(|a| {
                !(a.session_id == target.session_id && a.stop_reason == target.stop_reason)
            });
            return Ok(());
        }
        let count_today = if target.auto_resume_date_key == today {
            target.auto_resume_count_today
        } else {
            0
        };
        let backoff_ms = 15_000u64.saturating_mul(1u64 << count_today.min(10));
        let now_ms = now_epoch.saturating_mul(1000);
        if target.auto_resume_last_attempt_ms > 0
            && now_ms.saturating_sub(target.auto_resume_last_attempt_ms) < backoff_ms
        {
            attention_items.retain(|a| {
                !(a.session_id == target.session_id && a.stop_reason == target.stop_reason)
            });
            return Ok(());
        }
        let same_reason =
            !target.auto_resume_last_reason.is_empty() && target.auto_resume_last_reason == target.stop_reason;
        if target.auto_resume_escalated || count_today >= MAX_AUTO_RESUMES_PER_DAY || same_reason {
            if !tick_ctx.permit.current(state, proj) {
                return Ok(());
            }
            patch_auto_resume_state(
                state,
                storage_root,
                &target.session_id,
                today,
                count_today,
                &target.stop_reason,
                true,
                now_epoch,
                None,
                None,
            )?;
            attention_items.retain(|a| {
                !(a.session_id == target.session_id && a.stop_reason == target.stop_reason)
            });
            attention_items.push(ResidentAttentionItem {
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                session_id: target.session_id.clone(),
                kind: target.kind.clone(),
                epic_id: target.epic_id.clone(),
                epic_name: target.epic_name.clone(),
                title: target.title.clone(),
                agent: target.agent_slug.clone(),
                stop_reason: target.stop_reason.clone(),
                reason_label: "自動再開上限到達（要確認）".to_string(),
                question_summary: target.question_summary.clone(),
                last_action_text: Some(format!("自動再開を {count_today} 回試行済み")),
                pr_number: target.pr_number,
                pr_url: target.pr_url.clone(),
                waiting_ms: 0,
                blocked_work_count: target.blocked_work_count,
                priority_score: (target.blocked_work_count as u64) * 300_000,
            });
            tick_ctx.outcome_samples.push(ResidentOutcomeSample {
                key: format!(
                    "auto-resume-escalated:{}:{}:{today}:{count_today}",
                    proj.id, target.session_id
                ),
                is_rework: true,
                is_failure: true,
            });
            return Ok(());
        }
        if collect_only {
            return Ok(());
        }
        let Some(fresh_proj) = confirm_execution_allowed(
            state,
            &proj.id,
            storage_root,
            &target.session_id,
            ResidentPermission::AutoResume,
        ) else {
            return Ok(());
        };
        let pre_turn_seq = state
            .runner
            .snapshot(&target.session_id)
            .map_or(0, |s| s.turn_seq);
        let runner_id = state.runner.instance_id().to_string();
        if !tick_ctx.permit.current(state, proj) {
            return Ok(());
        }
        let marker = patch_auto_resume_state(
            state,
            storage_root,
            &target.session_id,
            today,
            count_today + 1,
            &target.stop_reason,
            false,
            now_epoch,
            Some(pre_turn_seq + 1),
            Some(&runner_id),
        )?;
        let prompt = if target.stop_reason == "disconnected" {
            "接続が切断されたため、前回の作業の続きから再開してください。"
        } else {
            "レート制限解除後に自動再開しました。前回の続きから作業を進めてください。"
        };
        let launch = ResidentLaunch {
            state,
            project: &fresh_proj,
            storage: storage_root,
            target,
            permit: tick_ctx.permit,
            required: ResidentPermission::AutoResume,
        };
        let result = launch.start(prompt, &marker);
        if matches!(result, Ok(false)) {
            return Ok(());
        }
        if let Err(err) = result {
            let _ = patch_auto_resume_state(
                state,
                storage_root,
                &target.session_id,
                today,
                count_today + 1,
                &target.stop_reason,
                false,
                now_epoch,
                None,
                None,
            );
            if err.contains("利用できない") || err.contains("モックが見つからない") {
                attention_items.push(ResidentAttentionItem {
                    project_id: proj.id.clone(),
                    project_name: proj.name.clone(),
                    session_id: target.session_id.clone(),
                    kind: target.kind.clone(),
                    epic_id: target.epic_id.clone(),
                    epic_name: target.epic_name.clone(),
                    title: target.title.clone(),
                    agent: target.agent_slug.clone(),
                    stop_reason: "cli_error".to_string(),
                    reason_label: "エージェント CLI 未検出".to_string(),
                    question_summary: err.clone(),
                    last_action_text: None,
                    pr_number: target.pr_number,
                    pr_url: target.pr_url.clone(),
                    waiting_ms: 0,
                    blocked_work_count: target.blocked_work_count,
                    priority_score: (target.blocked_work_count as u64) * 300_000 + 20_000,
                });
            }
            return Err(err);
        }
        let seq_for_track = state
            .runner
            .snapshot(&target.session_id)
            .map(|s| s.turn_seq)
            .unwrap_or(pre_turn_seq + 1);
        if seq_for_track != pre_turn_seq + 1 {
            let _ = patch_auto_resume_state(
                state,
                storage_root,
                &target.session_id,
                today,
                count_today + 1,
                &target.stop_reason,
                false,
                now_epoch,
                Some(seq_for_track),
                Some(&runner_id),
            );
        }
        tick_ctx.launched_run = Some(TrackedAutonomousRun {
            run_key: format!(
                "auto_resume:{}:{}:{}:{}",
                proj.id, target.session_id, runner_id, seq_for_track
            ),
            growth_key: format!(
                "auto-resume-outcome:{}:{}:{}:seq{}",
                proj.id, target.session_id, runner_id, seq_for_track
            ),
            is_rework: count_today >= 1,
            project_id: proj.id.clone(),
            project_name: proj.name.clone(),
            session_id: target.session_id.clone(),
            action_kind: "auto_resume".to_string(),
            summary: format!("自動再開: {}", target.title),
            expected_turn_seq: seq_for_track,
            runner_instance_id: runner_id,
            started_at_epoch: now_epoch,
        });
        tick_ctx.action_summary = Some(format!("自動再開: {}", target.title));
        return Ok(());
    }

    if should_poll_pr {
        if let Some(ref primary) = proj.primary_repo_path {
            for (pr_num, pr_url_hint) in &target.open_prs {
                sync_single_pr_for_target(
                    state,
                    proj,
                    storage_root,
                    primary,
                    target,
                    *pr_num,
                    pr_url_hint.as_deref(),
                    today,
                    now_epoch,
                    collect_only,
                    pr_attention_items,
                    tick_ctx,
                )?;
            }
            if !target.open_issue_numbers.is_empty() {
                sync_target_issues(state, storage_root, primary, target)?;
            }
        }
    }
    Ok(())
}

#[expect(clippy::too_many_arguments, reason = "オープンPRに対する操作別マージ判定・承認登録に必要")]
fn handle_open_pr_merge_operation(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    primary: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    pr_json: &JsonValue,
    pr_head_sha: &str,
    collect_only: bool,
    now_epoch: u64,
) {
    use crate::chia_operations::{
        execute_pr_merge_external, flight_key_for_operation, verify_pr_ready_for_merge,
        ChiaApprovalItem, ChiaApprovalStatus, ChiaAutoOperationCandidate, RealChiaCommandRunner,
    };
    use crate::projects::{ChiaActionPermission, ChiaOperationKind};

    let perm = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::PrMerge);
    if perm == ChiaActionPermission::Deny {
        return;
    }
    if verify_pr_ready_for_merge(pr_json, pr_head_sha, Some(&target.pr_autopilot_mode)).is_err() {
        return;
    }
    let chiasma_home = state.chiasma_home_dir();
    if perm == ChiaActionPermission::Ask {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if mgr.runtime.global_paused {
            return;
        }
        mgr.chia.operations.enqueue_or_refresh_approval(
            ChiaApprovalItem {
                id: format!("chia-op:{}:pr_merge:{pr_num}", proj.id),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                operation: ChiaOperationKind::PrMerge,
                target_id: format!("pr:{pr_num}"),
                title: format!("PR #{pr_num} をマージ"),
                summary: format!("CI成功・競合なし・レビュー完了を確認した PR #{pr_num} をマージします"),
                evidence: format!("PR #{pr_num} (head: {pr_head_sha})"),
                snapshot_fingerprint: format!("pr_merge:{pr_num}:{pr_head_sha}"),
                pr_number: Some(pr_num),
                issue_number: target.open_issue_numbers.first().copied(),
                session_id: Some(target.session_id.clone()),
                deploy_command: None,
                status: ChiaApprovalStatus::Pending,
                created_at_epoch: now_epoch,
                resolved_at_epoch: None,
                resolution_reason: None,
            },
            now_epoch,
        );
        let _ = mgr.chia.save(&chiasma_home);
        return;
    }
    if collect_only {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if mgr.runtime.global_paused {
            return;
        }
        let cand = ChiaAutoOperationCandidate::PrMerge {
            project_id: proj.id.clone(),
            session_id: target.session_id.clone(),
            pr_number: pr_num,
            head_sha: pr_head_sha.to_string(),
            pr_autopilot_mode: target.pr_autopilot_mode.clone(),
        };
        if !mgr.chia.operations.pending_auto_candidates.contains(&cand) {
            mgr.chia.operations.pending_auto_candidates.push(cand);
        }
        return;
    }
    let target_id = format!("pr:{pr_num}");
    let flight_key = flight_key_for_operation(&proj.id, ChiaOperationKind::PrMerge, &target_id);
    {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if mgr.runtime.global_paused || !mgr.chia.operations.try_reserve_in_flight(&flight_key) {
            return;
        }
    }
    let runner = RealChiaCommandRunner;
    let res = execute_pr_merge_external(
        primary,
        pr_num,
        pr_head_sha,
        Some(&target.pr_autopilot_mode),
        &runner,
    );
    let mut mgr = lock_or_recover(&state.resident_agent);
    mgr.chia.operations.release_in_flight(&flight_key);
    match res {
        Ok(success) => {
            mgr.chia.operations.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::PrMerge,
                &target_id,
                "executed",
                &format!("PR #{pr_num} をマージしました"),
                success.merge_commit_sha.as_deref(),
            );
        }
        Err(reason) => {
            mgr.chia.operations.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::PrMerge,
                &target_id,
                "failed",
                &reason,
                None,
            );
        }
    }
    let _ = mgr.chia.save(&chiasma_home);
}

fn handle_merged_pr_issue_close(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    primary: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    collect_only: bool,
    now_epoch: u64,
) {
    use crate::chia_operations::{
        execute_issue_close_external, flight_key_for_operation, ChiaApprovalItem,
        ChiaApprovalStatus, ChiaAutoOperationCandidate, ChiaOperationStore, RealChiaCommandRunner,
    };
    use crate::projects::{ChiaActionPermission, ChiaOperationKind};

    let issue_perm = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::IssueClose);
    if issue_perm == ChiaActionPermission::Deny {
        return;
    }
    let chiasma_home = state.chiasma_home_dir();
    for &issue_num in &target.open_issue_numbers {
        let processed_key = ChiaOperationStore::post_merge_issue_key(&proj.id, pr_num, issue_num);
        if lock_or_recover(&state.resident_agent)
            .chia
            .operations
            .processed_post_merge_keys
            .contains(&processed_key)
        {
            continue;
        }
        if issue_perm == ChiaActionPermission::Ask {
            let mut mgr = lock_or_recover(&state.resident_agent);
            if !mgr.runtime.global_paused {
                mgr.chia.operations.enqueue_or_refresh_approval(
                    ChiaApprovalItem {
                        id: format!("chia-op:{}:issue_close:{issue_num}", proj.id),
                        project_id: proj.id.clone(),
                        project_name: proj.name.clone(),
                        operation: ChiaOperationKind::IssueClose,
                        target_id: format!("issue:{issue_num}"),
                        title: format!("Issue #{issue_num} をクローズ"),
                        summary: format!("PR #{pr_num} のマージに伴い Issue #{issue_num} をクローズします"),
                        evidence: format!("PR #{pr_num} MERGED -> Issue #{issue_num}"),
                        snapshot_fingerprint: format!("issue_close:{issue_num}:pr:{pr_num}:MERGED"),
                        pr_number: Some(pr_num),
                        issue_number: Some(issue_num),
                        session_id: Some(target.session_id.clone()),
                        deploy_command: None,
                        status: ChiaApprovalStatus::Pending,
                        created_at_epoch: now_epoch,
                        resolved_at_epoch: None,
                        resolution_reason: None,
                    },
                    now_epoch,
                );
                let _ = mgr.chia.save(&chiasma_home);
            }
            continue;
        }
        if collect_only {
            let mut mgr = lock_or_recover(&state.resident_agent);
            if !mgr.runtime.global_paused {
                let cand = ChiaAutoOperationCandidate::IssueClose {
                    project_id: proj.id.clone(),
                    session_id: target.session_id.clone(),
                    pr_number: pr_num,
                    issue_number: issue_num,
                };
                if !mgr.chia.operations.pending_auto_candidates.contains(&cand) {
                    mgr.chia.operations.pending_auto_candidates.push(cand);
                }
            }
            continue;
        }
        let target_id = format!("issue:{issue_num}");
        let flight_key = flight_key_for_operation(&proj.id, ChiaOperationKind::IssueClose, &target_id);
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            if mgr.runtime.global_paused || !mgr.chia.operations.try_reserve_in_flight(&flight_key) {
                continue;
            }
        }
        let runner = RealChiaCommandRunner;
        let res = execute_issue_close_external(primary, pr_num, issue_num, true, &runner);
        let mut mgr = lock_or_recover(&state.resident_agent);
        mgr.chia.operations.release_in_flight(&flight_key);
        match res {
            Ok(()) => {
                mgr.chia.operations.processed_post_merge_keys.insert(processed_key);
                mgr.chia.operations.push_record(
                    now_epoch,
                    &proj.id,
                    &proj.name,
                    ChiaOperationKind::IssueClose,
                    &target_id,
                    "executed",
                    &format!("PR #{pr_num} のマージ確認後に Issue #{issue_num} をクローズしました"),
                    None,
                );
            }
            Err(reason) => {
                mgr.chia.operations.push_record(
                    now_epoch,
                    &proj.id,
                    &proj.name,
                    ChiaOperationKind::IssueClose,
                    &target_id,
                    "failed",
                    &reason,
                    None,
                );
            }
        }
        let _ = mgr.chia.save(&chiasma_home);
    }
}

fn handle_merged_pr_production_deploy(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    primary: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    baseline_key: &str,
    collect_only: bool,
    now_epoch: u64,
) {
    use crate::chia_operations::{
        execute_production_deploy_external, flight_key_for_operation,
        record_failed_deploy_attention, verify_production_deploy_command, ChiaApprovalItem,
        ChiaApprovalStatus, ChiaAutoOperationCandidate, ChiaOperationStore, RealChiaCommandRunner,
    };
    use crate::projects::{ChiaActionPermission, ChiaOperationKind};

    let chiasma_home = state.chiasma_home_dir();
    let deploy_perm = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::ProductionDeploy);
    if deploy_perm == ChiaActionPermission::Deny {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if mgr.chia.operations.baseline_merged_pr_keys.insert(baseline_key.to_string()) {
            let _ = mgr.chia.save(&chiasma_home);
        }
        return;
    }
    let deploy_key = ChiaOperationStore::post_merge_deploy_key(&proj.id, pr_num);
    {
        let mgr = lock_or_recover(&state.resident_agent);
        if mgr.chia.operations.baseline_merged_pr_keys.contains(baseline_key)
            || mgr.chia.operations.processed_post_merge_keys.contains(&deploy_key)
        {
            return;
        }
    }
    let Ok(cmd) = verify_production_deploy_command(proj) else {
        return;
    };
    if deploy_perm == ChiaActionPermission::Ask {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if !mgr.runtime.global_paused {
            mgr.chia.operations.enqueue_or_refresh_approval(
                ChiaApprovalItem {
                    id: format!("chia-op:{}:production_deploy:pr:{pr_num}", proj.id),
                    project_id: proj.id.clone(),
                    project_name: proj.name.clone(),
                    operation: ChiaOperationKind::ProductionDeploy,
                    target_id: "deploy".to_string(),
                    title: "本番反映コマンドを実行".to_string(),
                    summary: format!("PR #{pr_num} マージ後に登録済みコマンドを実行します: {cmd}"),
                    evidence: format!("PR #{pr_num} MERGED / コマンド: {cmd}"),
                    snapshot_fingerprint: format!("deploy:{cmd}:pr:{pr_num}"),
                    pr_number: Some(pr_num),
                    issue_number: None,
                    session_id: Some(target.session_id.clone()),
                    deploy_command: Some(cmd),
                    status: ChiaApprovalStatus::Pending,
                    created_at_epoch: now_epoch,
                    resolved_at_epoch: None,
                    resolution_reason: None,
                },
                now_epoch,
            );
            let _ = mgr.chia.save(&chiasma_home);
        }
        return;
    }
    if collect_only {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if !mgr.runtime.global_paused {
            let cand = ChiaAutoOperationCandidate::ProductionDeploy {
                project_id: proj.id.clone(),
                session_id: target.session_id.clone(),
                pr_number: pr_num,
            };
            if !mgr.chia.operations.pending_auto_candidates.contains(&cand) {
                mgr.chia.operations.pending_auto_candidates.push(cand);
            }
        }
        return;
    }
    let flight_key = flight_key_for_operation(&proj.id, ChiaOperationKind::ProductionDeploy, "deploy");
    {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if mgr.runtime.global_paused || !mgr.chia.operations.try_reserve_in_flight(&flight_key) {
            return;
        }
    }
    let runner = RealChiaCommandRunner;
    let res = execute_production_deploy_external(primary, &cmd, &runner);
    let mut mgr = lock_or_recover(&state.resident_agent);
    mgr.chia.operations.release_in_flight(&flight_key);
    mgr.chia.operations.processed_post_merge_keys.insert(deploy_key);
    match res {
        Ok(out) => {
            mgr.chia.operations.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::ProductionDeploy,
                "deploy",
                "executed",
                &format!("登録済み本番反映コマンドを実行しました: {cmd}"),
                Some(out.trim()),
            );
        }
        Err(reason) => {
            record_failed_deploy_attention(&mut mgr.chia.operations, proj, Some(pr_num), &reason);
            mgr.chia.operations.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::ProductionDeploy,
                "deploy",
                "failed",
                &reason,
                None,
            );
        }
    }
    let _ = mgr.chia.save(&chiasma_home);
}

fn handle_merged_pr_chia_operations(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    primary: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    collect_only: bool,
    now_epoch: u64,
) {
    let baseline_key = crate::chia_operations::ChiaOperationStore::baseline_merged_pr_key(&proj.id, pr_num);
    handle_merged_pr_issue_close(state, proj, primary, target, pr_num, collect_only, now_epoch);
    handle_merged_pr_production_deploy(
        state,
        proj,
        primary,
        target,
        pr_num,
        &baseline_key,
        collect_only,
        now_epoch,
    );
}

fn resident_pr_snapshot(state: &DesktopAppState, primary: &Path, pr_num: u64) -> Result<JsonValue, String> {
    #[cfg(not(all(test, unix)))]
    let _ = state;
    #[cfg(all(test, unix))]
    if let Some(snapshot) = tests::planned_launch::snapshot(state) {
        return Ok(snapshot);
    }
    crate::server::pr_watch_routes::fetch_pr_snapshot_for_repo(primary, pr_num).map_err(|(_, msg)| msg)
}

#[expect(clippy::too_many_arguments, reason = "単一PRの同期・自動対応・要対応項目生成に全コンテキストが必要なため")]
fn sync_single_pr_for_target(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    primary: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    pr_url_hint: Option<&str>,
    today: &str,
    now_epoch: u64,
    collect_only: bool,
    pr_attention_items: &mut Vec<ResidentAttentionItem>,
    tick_ctx: &mut ProjectTickContext,
) -> Result<(), String> {
    let snapshot = resident_pr_snapshot(state, Path::new(primary), pr_num);
    // GitHub 待ちの間に停止・判断変更が入ればエラーも結果も取り込まない。
    if !tick_ctx.permit.current(state, proj) {
        return Ok(());
    }
    let pr_json = snapshot?;
    let pr_state = pr_json.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
    let pr_url = pr_json
        .get("url")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| pr_url_hint.map(ToString::to_string));
    sync_linked_pr_in_workspace(
        state,
        storage_root,
        &target.session_id,
        pr_num,
        pr_state,
        pr_url.as_deref(),
    )?;
    if pr_state.eq_ignore_ascii_case("MERGED") {
        handle_merged_pr_chia_operations(state, proj, primary, target, pr_num, collect_only, now_epoch);
        pr_attention_items.push(make_pr_attention_item(
            proj,
            target,
            pr_num,
            pr_url,
            "no_diff_confirm",
            "PR マージ済み（確認待ち）".to_string(),
            format!("PR #{pr_num} がマージされました。完了処理・後続確認を行ってください"),
            Some(format!("PR #{pr_num} のマージを検出")),
            8_000,
        ));
        return Ok(());
    }
    if pr_state.eq_ignore_ascii_case("CLOSED") {
        return Ok(());
    }
    let head_ref = pr_json
        .get("headRefName")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let pr_head_sha = pr_json
        .get("headRefOid")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    handle_open_pr_merge_operation(
        state,
        proj,
        primary,
        target,
        pr_num,
        &pr_json,
        pr_head_sha,
        collect_only,
        now_epoch,
    );
    let is_cross_repo = pr_json
        .get("isCrossRepository")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let own_branch = target.worktree_branch.as_deref() == Some(head_ref) && !head_ref.is_empty();
    let session_allows_fix =
        matches!(target.pr_autopilot_mode.as_str(), "auto_fix" | "auto_fix_merge");
    let has_worktree = target
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let can_act = proj.resident_agent.permission.allows_auto_fix()
        && session_allows_fix
        && target.worktree_mode.as_deref() != Some("current_branch")
        && has_worktree
        && !is_cross_repo
        && own_branch;
    let prev_pa = PrAutopilotStateDoc::from_json(
        target.pr_autopilot_state_json.as_ref(),
        today,
    );
    let fix_outcome = match prev_pa.last_action.as_ref() {
        Some(la) if la.kind == "enqueue_fix" && la.head_sha == pr_head_sha => {
            evaluate_fix_turn_outcome(state, primary, target, pr_num, pr_head_sha, la)
        }
        _ => FixTurnOutcome::Interrupted {
            reason: "修正ターンの記録が見つからないため push を中止しました".to_string(),
        },
    };
    let plan = plan_resident_pr_action(
        &pr_json,
        &prev_pa,
        can_act,
        now_epoch,
        &[],
        &fix_outcome,
    );
    if collect_only {
        if let ResidentPrPlan::Fix { summary, .. } = plan {
            pr_attention_items.push(make_pr_attention_item(
                proj,
                target,
                pr_num,
                pr_url,
                "ci_or_conflict",
                "PR 自動修正候補（LLM判断待ち）".to_string(),
                format!("PR #{pr_num}: {summary}"),
                Some("LLM による優先度・実行判断待ち".to_string()),
                12_000,
            ));
            return Ok(());
        }
    }
    execute_resident_pr_plan(
        state,
        proj,
        storage_root,
        primary,
        target,
        pr_num,
        pr_url,
        &pr_json,
        &prev_pa,
        can_act,
        plan,
        pr_attention_items,
        tick_ctx,
    )
}

#[expect(clippy::too_many_arguments, reason = "PRアクション計画の実行に必要なコンテキストを明示的に渡すため")]
fn execute_resident_pr_plan(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    primary: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    pr_url: Option<String>,
    pr_json: &JsonValue,
    prev_pa: &PrAutopilotStateDoc,
    can_act: bool,
    plan: ResidentPrPlan,
    pr_attention_items: &mut Vec<ResidentAttentionItem>,
    tick_ctx: &mut ProjectTickContext,
) -> Result<(), String> {
    if !tick_ctx.permit.current(state, proj) {
        return Ok(());
    }
    match plan {
        ResidentPrPlan::None { next_state, .. } => {
            if can_act {
                let _ = patch_pr_autopilot_state(
                    state,
                    storage_root,
                    &target.session_id,
                    &next_state,
                )?;
            } else if prev_pa.last_action.is_some() && next_state.last_action.is_none() {
                let _ = clear_pr_last_action_in_workspace(state, storage_root, &target.session_id);
            }
            let merge_state = pr_json
                .get("mergeStateStatus")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            let review_decision = pr_json
                .get("reviewDecision")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            if matches!(merge_state, "BLOCKED" | "BEHIND" | "UNSTABLE")
                || review_decision == "CHANGES_REQUESTED"
            {
                let label = if review_decision == "CHANGES_REQUESTED" {
                    "変更要求あり（確認待ち）"
                } else {
                    "PR 停滞（確認待ち）"
                };
                pr_attention_items.push(make_pr_attention_item(
                    proj,
                    target,
                    pr_num,
                    pr_url,
                    "ci_or_conflict",
                    label.to_string(),
                    format!("PR #{pr_num} が {merge_state} 状態です。状態を確認してください"),
                    (!next_state.status.is_empty()).then_some(next_state.status),
                    6_000,
                ));
            }
        }
        ResidentPrPlan::Push {
            head_sha,
            verified_head_sha,
            next_state,
        } => {
            if confirm_execution_allowed(
                state,
                &proj.id,
                storage_root,
                &target.session_id,
                ResidentPermission::AutoFix,
            )
            .is_none()
            {
                if !tick_ctx.permit.current(state, proj) {
                    return Ok(());
                }
                let _ = clear_pr_last_action_in_workspace(state, storage_root, &target.session_id);
                pr_attention_items.push(make_pr_attention_item(
                    proj,
                    target,
                    pr_num,
                    pr_url,
                    "ci_or_conflict",
                    "実行直前確認で push を中止".to_string(),
                    format!("PR #{pr_num}: 権限・停止状態・未消化ターン確認により push を中止しました"),
                    Some("自動 push 中止".to_string()),
                    10_000,
                ));
                return Ok(());
            }
            if !tick_ctx.permit.current(state, proj) {
                return Ok(());
            }
            let Some(marker) = stage_pr_state(state, storage_root, &target.session_id, &next_state)? else {
                return Ok(());
            };
            if let (Some(wt), Some(br)) = (&target.worktree_path, &target.worktree_branch) {
                let local_base = prev_pa
                    .last_action
                    .as_ref()
                    .and_then(|la| la.local_head_sha.as_deref());
                let Some(after) = execute_resident_pr_push_if_current(
                    Some(Path::new(primary)),
                    Path::new(wt),
                    br,
                    &head_sha,
                    local_base,
                    Some(verified_head_sha.as_str()),
                    &next_state,
                    || {
                        #[cfg(all(test, unix))]
                        tests::planned_launch::before_push(state);
                        confirm_execution_allowed(
                            state,
                            &proj.id,
                            storage_root,
                            &target.session_id,
                            ResidentPermission::AutoFix,
                        )
                        .is_some() && tick_ctx.permit.current(state, proj)
                    },
                ) else {
                    marker.restore(state, storage_root, &target.session_id)?;
                    return Ok(());
                };
                let _ = patch_pr_autopilot_state(
                    state,
                    storage_root,
                    &target.session_id,
                    &after,
                )?;
                let trigger = next_state
                    .last_action
                    .as_ref()
                    .or(prev_pa.last_action.as_ref())
                    .map(|la| la.trigger.as_str())
                    .unwrap_or("");
                let (_, _, pr_is_rework) = pr_event_attempt_info(prev_pa, trigger, &head_sha);
                if after.status.contains("push 済み") {
                    let msg = format!("PR #{pr_num} 修正を push");
                    tick_ctx.action_summary = Some(msg.clone());
                    tick_ctx.finalized_outcomes.push(FinalizedOutcomeRecord {
                        key: format!("pr-push-ok:{}:pr{pr_num}:{head_sha}", proj.id),
                        session_id: target.session_id.clone(),
                        action_kind: "auto_fix_pr".to_string(),
                        summary: msg,
                        outcome_str: "completed".to_string(),
                    });
                    tick_ctx.outcome_samples.push(ResidentOutcomeSample {
                        key: format!("pr-push-ok:{}:pr{pr_num}:{head_sha}", proj.id),
                        is_rework: pr_is_rework,
                        is_failure: false,
                    });
                } else {
                    let msg = format!("PR #{pr_num} の push に失敗: {}", after.status);
                    tick_ctx.finalized_outcomes.push(FinalizedOutcomeRecord {
                        key: format!("pr-push-fail:{}:pr{pr_num}:{head_sha}", proj.id),
                        session_id: target.session_id.clone(),
                        action_kind: "auto_fix_pr".to_string(),
                        summary: msg,
                        outcome_str: "failed".to_string(),
                    });
                    tick_ctx.outcome_samples.push(ResidentOutcomeSample {
                        key: format!("pr-push-fail:{}:pr{pr_num}:{head_sha}", proj.id),
                        is_rework: pr_is_rework,
                        is_failure: true,
                    });
                    pr_attention_items.push(make_pr_attention_item(
                        proj,
                        target,
                        pr_num,
                        pr_url,
                        "ci_or_conflict",
                        after.status.clone(),
                        format!("PR #{pr_num}: {}", after.status),
                        Some("自動 push 中止".to_string()),
                        10_000,
                    ));
                }
            }
        }
        ResidentPrPlan::Fix {
            prompt,
            summary,
            next_state,
            ..
        } => {
            execute_resident_pr_fix_plan(
                state,
                proj,
                storage_root,
                primary,
                target,
                pr_num,
                pr_url,
                pr_json,
                prev_pa,
                &prompt,
                summary,
                next_state,
                pr_attention_items,
                tick_ctx,
            )?;
        }
        ResidentPrPlan::Escalate {
            trigger,
            reason,
            next_state,
        } => {
            if can_act {
                let _ = patch_pr_autopilot_state(
                    state,
                    storage_root,
                    &target.session_id,
                    &next_state,
                )?;
                if let Some(ref la) = prev_pa.last_action {
                    let event_trigger = if la.trigger.is_empty() {
                        trigger.as_str()
                    } else {
                        la.trigger.as_str()
                    };
                    let event_head = if la.head_sha.is_empty() {
                        next_state.last_head_sha.as_str()
                    } else {
                        la.head_sha.as_str()
                    };
                    let (event_key, event_attempts, is_rework) =
                        pr_event_attempt_info(prev_pa, event_trigger, event_head);
                    tick_ctx.outcome_samples.push(ResidentOutcomeSample {
                        key: format!(
                            "pr-fix-escalated:{}:pr{pr_num}:{event_key}:{event_attempts}",
                            proj.id
                        ),
                        is_rework,
                        is_failure: true,
                    });
                }
            } else if prev_pa.last_action.is_some() && next_state.last_action.is_none() {
                let _ = clear_pr_last_action_in_workspace(state, storage_root, &target.session_id);
            }
            let last_action_text = (!prev_pa.status.is_empty()).then_some(prev_pa.status.clone());
            pr_attention_items.push(make_pr_attention_item(
                proj,
                target,
                pr_num,
                pr_url,
                "ci_or_conflict",
                reason.clone(),
                format!("PR #{pr_num}: {reason}"),
                last_action_text,
                10_000,
            ));
        }
    }
    Ok(())
}

fn pr_event_attempt_info(
    prev_pa: &PrAutopilotStateDoc,
    trigger: &str,
    head_sha: &str,
) -> (String, u64, bool) {
    let event_key = format!("{trigger}@{head_sha}");
    let attempts = prev_pa.attempts_by_key.get(&event_key).copied().unwrap_or(0);
    (event_key, attempts, attempts > 1)
}

#[expect(clippy::too_many_arguments, reason = "PR修正プランの開始前検証と起動に必要なコンテキストを渡すため")]
fn execute_resident_pr_fix_plan(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    primary: &str,
    target: &SessionScanTarget,
    pr_num: u64,
    pr_url: Option<String>,
    pr_json: &JsonValue,
    prev_pa: &PrAutopilotStateDoc,
    prompt: &str,
    summary: String,
    mut next_state: PrAutopilotStateDoc,
    pr_attention_items: &mut Vec<ResidentAttentionItem>,
    tick_ctx: &mut ProjectTickContext,
) -> Result<(), String> {
    let Some(fresh_proj) = confirm_execution_allowed(
        state,
        &proj.id,
        storage_root,
        &target.session_id,
        ResidentPermission::AutoFix,
    ) else {
        return Ok(());
    };
    let pr_head_sha = pr_json
        .get("headRefOid")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .unwrap_or("");
    let pre_local_head = target.worktree_path.as_deref().and_then(|wt| {
        let out = WorktreeManager::run_git(Path::new(wt), &["rev-parse", "HEAD"]).ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    });
    if !tick_ctx.permit.current(state, proj) {
        return Ok(());
    }
    let abort_reason = match pre_local_head.as_deref() {
        None => Some("ローカル HEAD を取得できないため自動修正・push を中止しました".to_string()),
        Some(_) if pr_head_sha.is_empty() => {
            Some("PR の head SHA を取得できないため自動修正・push を中止しました".to_string())
        }
        Some(local_head) if local_head != pr_head_sha => Some(
            "修正開始時のローカル HEAD と PR head が一致しないため（既存の未Pushコミットを含む可能性）自動修正・push を中止しました"
                .to_string(),
        ),
        _ => None,
    };
    if let Some(reason) = abort_reason {
        let mut paused = prev_pa.clone();
        paused.last_action = None;
        paused.status = reason.clone();
        let _ = patch_pr_autopilot_state(state, storage_root, &target.session_id, &paused)?;
        pr_attention_items.push(make_pr_attention_item(
            proj,
            target,
            pr_num,
            pr_url,
            "ci_or_conflict",
            "自動修正・push を中止".to_string(),
            format!("PR #{pr_num}: {reason}"),
            Some("要手動確認".to_string()),
            10_000,
        ));
        return Ok(());
    }
    let pre_turn_seq = state
        .runner
        .snapshot(&target.session_id)
        .map_or(0, |s| s.turn_seq);
    let runner_id = state.runner.instance_id().to_string();
    if let Some(ref mut la) = next_state.last_action {
        la.local_head_sha = pre_local_head;
        la.pr_number = Some(pr_num);
        la.repo_path = Some(primary.to_string());
        la.turn_seq = Some(pre_turn_seq + 1);
        la.runner_instance_id = Some(runner_id.clone());
    }
    if !tick_ctx.permit.current(state, proj) {
        return Ok(());
    }
    let Some(marker) = stage_pr_state(state, storage_root, &target.session_id, &next_state)? else {
        return Err("prAutopilot 状態の永続化に失敗したため修正起動を中止しました".to_string());
    };
    let launch = ResidentLaunch {
        state,
        project: &fresh_proj,
        storage: storage_root,
        target,
        permit: tick_ctx.permit,
        required: ResidentPermission::AutoFix,
    };
    let result = launch.start(prompt, &marker);
    if matches!(result, Ok(false)) {
        return Ok(());
    }
    if let Err(err) = result {
        let mut rollback = next_state;
        rollback.last_action = None;
        rollback.status = format!("修正起動失敗: {err}");
        let _ = patch_pr_autopilot_state(state, storage_root, &target.session_id, &rollback);
        if err.contains("利用できない") || err.contains("モックが見つからない") {
            pr_attention_items.push(make_pr_attention_item(
                proj,
                target,
                pr_num,
                pr_url,
                "cli_error",
                "エージェント CLI 未検出".to_string(),
                err.clone(),
                None,
                20_000,
            ));
        }
        return Err(err);
    }
    let seq_for_track = state
        .runner
        .snapshot(&target.session_id)
        .map(|s| s.turn_seq)
        .unwrap_or(pre_turn_seq + 1);
    if seq_for_track != pre_turn_seq + 1 {
        if let Some(ref mut la) = next_state.last_action {
            la.turn_seq = Some(seq_for_track);
        }
        let _ = patch_pr_autopilot_state(state, storage_root, &target.session_id, &next_state);
    }
    let run_key = format!(
        "auto_fix_pr:{}:{}:{}:{}",
        proj.id, target.session_id, runner_id, seq_for_track
    );
    tick_ctx.launched_run = Some(TrackedAutonomousRun {
        run_key: run_key.clone(),
        growth_key: run_key,
        is_rework: false,
        project_id: proj.id.clone(),
        project_name: proj.name.clone(),
        session_id: target.session_id.clone(),
        action_kind: "auto_fix_pr".to_string(),
        summary: summary.clone(),
        expected_turn_seq: seq_for_track,
        runner_instance_id: runner_id,
        started_at_epoch: crate::now_epoch_secs(),
    });
    tick_ctx.action_summary = Some(summary);
    Ok(())
}

fn update_attention_wait_timings(
    wait_started: &mut BTreeMap<String, u64>,
    project_id: &str,
    items: &mut [ResidentAttentionItem],
    pr_items: &mut [ResidentAttentionItem],
    now_epoch: u64,
) -> Vec<(String, u64, u64)> {
    let mut active_keys = HashSet::new();
    for item in items.iter_mut().chain(pr_items.iter_mut()) {
        let key = if let Some(pr) = item.pr_number {
            format!(
                "{}:{}:{}:pr{}",
                item.project_id, item.session_id, item.stop_reason, pr
            )
        } else {
            format!("{}:{}:{}", item.project_id, item.session_id, item.stop_reason)
        };
        active_keys.insert(key.clone());
        let initial_started = if item.waiting_ms > 0 {
            now_epoch.saturating_sub(item.waiting_ms / 1000)
        } else {
            now_epoch
        };
        let started = *wait_started.entry(key).or_insert(initial_started);
        item.waiting_ms = now_epoch.saturating_sub(started).saturating_mul(1000);
    }
    let prefix = format!("{project_id}:");
    let resolved_keys: Vec<String> = wait_started
        .keys()
        .filter(|k| k.starts_with(&prefix) && !active_keys.contains(*k))
        .cloned()
        .collect();
    let mut resolved = Vec::new();
    for key in resolved_keys {
        if let Some(started) = wait_started.remove(&key) {
            let elapsed = now_epoch.saturating_sub(started);
            resolved.push((key, started, elapsed));
        }
    }
    resolved
}

#[cfg(test)]
fn run_resident_project_tick(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    chiasma_home: &Path,
    now_epoch: u64,
    prev_rt: &ResidentProjectPersisted,
    prev_pr_att: &[ResidentAttentionItem],
) {
    run_resident_project_tick_with_mode(
        state,
        proj,
        storage_root,
        chiasma_home,
        now_epoch,
        prev_rt,
        prev_pr_att,
        None,
    );
}

fn record_finalized_outcomes(
    mgr: &mut ResidentAgentManager,
    proj: &ProjectRecord,
    outcomes: &[FinalizedOutcomeRecord],
    now_epoch: u64,
) {
    for item in outcomes {
        if DesktopAppState::insert_recorded_history_key(
            &mut mgr.chia.recorded_history_keys,
            item.key.clone(),
        ) {
            mgr.chia.push_history(
                now_epoch,
                "outcome",
                Some(&proj.id),
                Some(&proj.name),
                Some(&item.session_id),
                &item.action_kind,
                &item.summary,
                "確定した自律実行結果",
                &item.outcome_str,
            );
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "プロジェクト単位の監視ティック実行に必要なコンテキストを受け取るため")]
fn run_resident_project_tick_with_mode(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    chiasma_home: &Path,
    now_epoch: u64,
    prev_rt: &ResidentProjectPersisted,
    prev_pr_att: &[ResidentAttentionItem],
    collection_generation: Option<u64>,
) -> bool {
    let (next_rt, mut attention, mut next_pr_att, outcome_samples, finalized_outcomes) =
        evaluate_single_project_with_mode(
            state,
            proj,
            storage_root,
            now_epoch,
            prev_rt,
            prev_pr_att,
            collection_generation,
        );
    let collected = next_rt.last_error.is_none() && now_epoch >= next_rt.next_allowed_tick_epoch;
    let all_projects = lock_or_recover(&state.project_registry).projects.clone();
    let real_harness_lessons = state.count_real_harness_lessons(&all_projects);
    let mut mgr = lock_or_recover(&state.resident_agent);
    mgr.collecting_projects.remove(&proj.id);
    if collection_generation.is_some_and(|g| mgr.runtime.global_paused || mgr.chia_pause_generation != g) {
        // 既に開始済みの push の結果だけは破棄しない。古い候補や実行権は渡さない。
        if !finalized_outcomes.is_empty() {
            record_finalized_outcomes(&mut mgr, proj, &finalized_outcomes, now_epoch);
            apply_outcome_samples_to_growth(&mut mgr.chia.growth, &outcome_samples);
            let _ = mgr.chia.save(chiasma_home);
        }
        return false;
    }
    let resolved_waits = update_attention_wait_timings(
        &mut mgr.runtime.attention_wait_started_at,
        &proj.id,
        &mut attention,
        &mut next_pr_att,
        now_epoch,
    );
    for (key, started, elapsed_secs) in resolved_waits {
        mgr.chia
            .growth
            .record_completion_sample(&format!("wait-resolved:{key}:{started}"), elapsed_secs);
    }
    apply_outcome_samples_to_growth(&mut mgr.chia.growth, &outcome_samples);
    record_finalized_outcomes(&mut mgr, proj, &finalized_outcomes, now_epoch);
    if next_rt.last_outcome == "acted" {
        if let Some(ref summary) = next_rt.last_action_summary {
            if prev_rt.last_action_summary.as_deref() != Some(summary.as_str()) {
                mgr.chia.push_history(
                    now_epoch,
                    "action_executed",
                    Some(&proj.id),
                    Some(&proj.name),
                    None,
                    "resident_tick",
                    summary,
                    "許可済みプロジェクトでの自動実行を起動",
                    "acted",
                );
            }
        }
    } else if matches!(next_rt.last_outcome.as_str(), "error" | "error_backoff") {
        mgr.chia.growth.record_outcome_observation(
            &format!("tick-error:{}:{now_epoch}", proj.id),
            false,
            true,
        );
        mgr.chia.push_history(
            now_epoch,
            "error",
            Some(&proj.id),
            Some(&proj.name),
            None,
            "resident_tick",
            &format!("{} の巡回でエラーが発生しました", proj.name),
            next_rt.last_error.as_deref().unwrap_or("巡回エラー"),
            &next_rt.last_outcome,
        );
    } else if attention.is_empty()
        && next_pr_att.is_empty()
        && finalized_outcomes.is_empty()
        && mgr
            .chia
            .history
            .first()
            .is_none_or(|h| {
                h.event_type == "patrol" || now_epoch.saturating_sub(h.timestamp_epoch) > 2
            })
    {
        mgr.chia.push_or_aggregate_patrol(
            now_epoch,
            Some(&proj.id),
            Some(&proj.name),
            &format!("{} を巡回（変化なし）", proj.name),
            "監視対象に要対応・異常はありません",
            &next_rt.last_outcome,
        );
    }
    let runtime_projects = {
        mgr.runtime.projects.insert(proj.id.clone(), next_rt);
        mgr.attention_by_project.insert(proj.id.clone(), attention);
        mgr.pr_attention_by_project
            .insert(proj.id.clone(), next_pr_att);
        mgr.runtime.projects.clone()
    };
    let attention_snapshot = mgr.attention_by_project.clone();
    let in_flight_snapshot = mgr.in_flight_projects.clone();
    let paused = mgr.runtime.global_paused;
    mgr.chia.evaluate_cross_project_with_lessons(
        &all_projects,
        &runtime_projects,
        &attention_snapshot,
        &in_flight_snapshot,
        real_harness_lessons,
        paused,
        now_epoch,
    );
    if collection_generation.is_none() && !paused {
        let cands = mgr.chia.candidates.clone();
        mgr.chia.record_human_prompt_episodes(&cands);
    }
    let _ = mgr.runtime.save(chiasma_home);
    let _ = mgr.chia.save(chiasma_home);
    collected
}

#[derive(Debug, Clone)]
struct ChiaDelegationContext {
    project_id: String,
    project_name: Option<String>,
    session_id: String,
    title: Option<String>,
    rationale: Option<String>,
    work_summary: String,
}

enum ChiaActivityFlag {
    Evaluating(u64),
    Delegating(ChiaDelegationContext),
}

/// 一度ロックを離した後は、全体停止・個別停止と実行記録をすべて照合する。
pub(crate) struct ChiaTaskTurn {
    pub(crate) task: crate::chia_bots::ChiaBotTask,
    turn: chiasma_agent_core::orchestration::Turn,
    worker_generation: u64,
    attempt_id: Option<String>,
}

impl ChiaTaskTurn {
    pub(crate) fn capture(
        mgr: &ResidentAgentManager,
        task: crate::chia_bots::ChiaBotTask,
    ) -> Option<Self> {
        let turn = chiasma_agent_core::orchestration::Turn::begin(
            mgr.chia_pause_generation,
            mgr.runtime.global_paused,
            true,
        )
        .ok()?;
        Some(Self {
            worker_generation: mgr.chia.bots.control_generation(&task.bot_id),
            attempt_id: mgr.chia.bots.attempt_id(&task).map(str::to_owned),
            turn,
            task,
        })
    }

    pub(crate) fn current(&self, mgr: &ResidentAgentManager) -> bool {
        self.turn.accepts(
            mgr.chia_pause_generation,
            mgr.runtime.global_paused,
            self.worker_generation == mgr.chia.bots.control_generation(&self.task.bot_id),
        ) && mgr.chia.bots.tasks.contains(&self.task)
            && self.attempt_id.as_deref() == mgr.chia.bots.attempt_id(&self.task)
    }

    fn can_write(&self, project: &ProjectRecord) -> bool {
        // 待機中に対象の権限が昇格しても、委任時の権限を上限とする。
        self.task.required_permission.allows_auto_fix()
            && project.resident_agent.permission.allows_auto_fix()
    }

    fn permitted(&self, project: &ProjectRecord) -> bool {
        let permission = project.resident_agent.permission;
        !project.archived
            && project.resident_agent.enabled
            && permission_allows(permission, self.task.required_permission)
            && (self.task.role != crate::chia_bots::ChiaBotRole::Developer
                || self.can_write(project))
    }

    fn matches_execution(&self, snap: &agent_kanban_core::runner::SessionStreamSnapshot) -> bool {
        self.task.execution_session_id.as_ref() == Some(&snap.session_id)
            && self.task.turn_seq == Some(snap.turn_seq)
            && self.task.execution_pid == snap.pid
    }
}

struct ChiaActivityFlagGuard<'a> {
    state: &'a DesktopAppState,
    flag: ChiaActivityFlag,
    delegation_id: Option<u64>,
}

impl<'a> ChiaActivityFlagGuard<'a> {
    fn enter(state: &'a DesktopAppState, flag: ChiaActivityFlag) -> Self {
        let mut delegation_id = None;
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            match &flag {
                ChiaActivityFlag::Evaluating(generation) => {
                    if mgr.chia_evaluation_generation != *generation {
                        return Self {
                            state,
                            flag,
                            delegation_id,
                        };
                    }
                }
                ChiaActivityFlag::Delegating(ctx) => {
                    mgr.next_delegation_token = mgr.next_delegation_token.wrapping_add(1).max(1);
                    let id = mgr.next_delegation_token;
                    mgr.active_delegations.push(crate::chia::ChiaActiveDelegation {
                        id,
                        project_id: ctx.project_id.clone(),
                        project_name: ctx.project_name.clone(),
                        session_id: ctx.session_id.clone(),
                        title: ctx.title.clone(),
                        rationale: ctx.rationale.clone(),
                        work_summary: ctx.work_summary.clone(),
                    });
                    mgr.chia_delegating = true;
                    delegation_id = Some(id);
                }
            }
        }
        let phase = match flag {
            ChiaActivityFlag::Evaluating(_) => "judging",
            ChiaActivityFlag::Delegating(_) => "delegating",
        };
        state.emit_chia_activity_update(phase);
        Self {
            state,
            flag,
            delegation_id,
        }
    }
}

impl Drop for ChiaActivityFlagGuard<'_> {
    fn drop(&mut self) {
        let emit_phase = {
            let mut mgr = lock_or_recover(&self.state.resident_agent);
            match self.flag {
                ChiaActivityFlag::Evaluating(generation) => {
                    if mgr.chia_evaluation_generation != generation {
                        return;
                    }
                    mgr.chia_evaluating = false;
                    "settled"
                }
                ChiaActivityFlag::Delegating(_) => {
                    if let Some(id) = self.delegation_id {
                        mgr.active_delegations.retain(|d| d.id != id);
                    }
                    let still_delegating = !mgr.active_delegations.is_empty();
                    mgr.chia_delegating = still_delegating;
                    if still_delegating {
                        "delegating"
                    } else {
                        "settled"
                    }
                }
            }
        };
        self.state.emit_chia_activity_update(emit_phase);
    }
}

impl DesktopAppState {
    pub(crate) fn emit_chia_activity_update(&self, phase: &str) {
        self.record_mcp_board_mutation(crate::McpBoardMutationKind::ChiaActivityUpdated {
            phase: phase.to_string(),
        });
    }

    pub fn tick_resident_agents(&self) {
        self.tick_resident_agents_inner(None);
    }

    pub fn tick_resident_agents_async(state: &std::sync::Arc<Self>) {
        state.tick_resident_agents_inner(Some(std::sync::Arc::clone(state)));
    }

    pub(crate) fn count_real_harness_lessons(&self, projects: &[ProjectRecord]) -> usize {
        let mut total = lock_or_recover(&self.harness_profile).lessons.len();
        let chiasma_home = self.chiasma_home_dir();
        let io_guard = lock_or_recover(&self.state_io_lock);
        for proj in projects {
            if proj.archived || !proj.resident_agent.enabled {
                continue;
            }
            let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj);
            if let Ok(Some((_, parsed))) =
                self.read_workspace_state_for_repo_cached(&io_guard, &storage_root)
            {
                if let Some(arr) = parsed.get("harnessLessons").and_then(JsonValue::as_array) {
                    total += arr.len();
                }
            }
        }
        total
    }

    fn chia_effective_model_and_effort(&self) -> (String, String) {
        let spec = self.resolve_chia_model_spec(None);
        let model = if spec.model.trim().is_empty() || spec.model.trim() == "default" {
            match spec.agent.as_str() {
                "claude_code" => "claude-opus-5.5".to_string(),
                "antigravity" => "gemini-4-hydrogen".to_string(),
                _ => "gpt-6.3-astra".to_string(),
            }
        } else {
            spec.model
        };
        let effort = if spec.effort.trim().is_empty() {
            "high".to_string()
        } else {
            spec.effort
        };
        (model, effort)
    }

    pub(crate) fn chia_effective_provider_context(&self) -> ChiaProviderContext {
        let (model_id, effort) = self.chia_effective_model_and_effort();
        let raw_model = model_id.split('@').next().unwrap_or(&model_id).trim();
        let provider = Self::oneshot_toolchain_id(raw_model).to_string();
        let account_id = self.active_provider_account_id(&provider);
        (provider, account_id, model_id, effort)
    }

    fn chia_effective_effort(provider: &str, model_id: &str, effort: &str) -> String {
        let trimmed_model = model_id.trim();
        let trimmed_effort = effort.trim();
        if provider == "antigravity" {
            let spec = if trimmed_effort.is_empty() {
                trimmed_model.to_string()
            } else {
                format!("{trimmed_model}@{trimmed_effort}")
            };
            agent_kanban_core::adapters::antigravity::AntigravityAdapter::resolve_cli_model_and_effort(&spec)
                .1
                .unwrap_or(trimmed_effort)
                .to_string()
        } else if !trimmed_effort.is_empty() {
            trimmed_effort.to_string()
        } else {
            trimmed_model
                .split_once('@')
                .map(|(_, e)| e.trim())
                .unwrap_or("")
                .to_string()
        }
    }

    #[cfg(test)]
    pub(crate) fn chia_llm_timeout_for_effort(
        provider: &str,
        model_id: &str,
        effort: &str,
    ) -> std::time::Duration {
        let effective_effort = Self::chia_effective_effort(provider, model_id, effort);
        match effective_effort.to_ascii_lowercase().as_str() {
            "low" | "minimal" | "none" => std::time::Duration::from_secs(60),
            "medium" => std::time::Duration::from_secs(120),
            "high" => std::time::Duration::from_secs(180),
            _ => std::time::Duration::from_secs(240),
        }
    }

    pub(crate) fn chia_llm_idle_timeout_for_effort(
        provider: &str,
        model_id: &str,
        effort: &str,
    ) -> std::time::Duration {
        let effective_effort = Self::chia_effective_effort(provider, model_id, effort);
        match effective_effort.to_ascii_lowercase().as_str() {
            "low" | "minimal" | "none" => std::time::Duration::from_secs(60),
            "medium" => std::time::Duration::from_secs(90),
            "high" => std::time::Duration::from_secs(120),
            _ => std::time::Duration::from_secs(120),
        }
    }

    pub(crate) fn chia_timeout_fallback_spec(
        provider: &str,
        model_id: &str,
        effort: &str,
    ) -> Option<(String, String)> {
        let effective_effort = Self::chia_effective_effort(provider, model_id, effort);
        if matches!(
            effective_effort.to_ascii_lowercase().as_str(),
            "low" | "minimal" | "none"
        ) {
            return None;
        }
        let raw_model = model_id
            .trim()
            .split('@')
            .next()
            .unwrap_or(model_id.trim())
            .trim();
        if raw_model.is_empty() {
            return None;
        }
        if provider == "antigravity" {
            let spec = format!("{raw_model}@low");
            let (resolved_model, resolved_effort) =
                agent_kanban_core::adapters::antigravity::AntigravityAdapter::resolve_cli_model_and_effort(&spec);
            Some((
                resolved_model.unwrap_or_else(|| raw_model.to_string()),
                resolved_effort.unwrap_or("low").to_string(),
            ))
        } else {
            Some((raw_model.to_string(), "low".to_string()))
        }
    }

    pub(crate) fn invoke_chia_llm_detailed(
        &self,
        prompt: &str,
        system_prompt: &str,
    ) -> Result<String, Box<crate::chia::ChiaLlmErrorInfo>> {
        struct CancelGuard<'a> {
            state: &'a DesktopAppState,
            id: u64,
            token: std::sync::Arc<std::sync::atomic::AtomicBool>,
        }
        impl Drop for CancelGuard<'_> {
            fn drop(&mut self) {
                lock_or_recover(&self.state.resident_agent).unregister_chia_llm_cancel(self.id);
            }
        }

        let (cancel_id, cancel_token) =
            lock_or_recover(&self.resident_agent).register_chia_llm_cancel();
        let cancel_guard = CancelGuard {
            state: self,
            id: cancel_id,
            token: cancel_token,
        };
        let (provider, account_id, model_id, effort) = self.chia_effective_provider_context();
        let total_timeout = std::time::Duration::from_secs(600);
        let idle_timeout = Self::chia_llm_idle_timeout_for_effort(&provider, &model_id, &effort);
        let sys_opt = if system_prompt.trim().is_empty() {
            None
        } else {
            Some(system_prompt)
        };
        let first_res = self.invoke_cli_llm(&crate::cli_llm::CliLlmRequest {
            model_id: &model_id,
            effort: &effort,
            prompt,
            system_prompt: sys_opt,
            cwd: None,
            timeout: total_timeout,
            idle_timeout: Some(idle_timeout),
            cancel_token: Some(cancel_guard.token.as_ref()),
            stream_activity: true,
            isolated: true,
        });
        let res = match first_res {
            Err(crate::cli_llm::CliLlmError::Cancelled) => {
                Err(crate::cli_llm::CliLlmError::Cancelled)
            }
            Err(crate::cli_llm::CliLlmError::Timeout) => {
                if let Some((fb_model, fb_effort)) =
                    Self::chia_timeout_fallback_spec(&provider, &model_id, &effort)
                {
                    let fb_idle_timeout = Self::chia_llm_idle_timeout_for_effort(
                        &provider,
                        &fb_model,
                        &fb_effort,
                    );
                    self.invoke_cli_llm(&crate::cli_llm::CliLlmRequest {
                        model_id: &fb_model,
                        effort: &fb_effort,
                        prompt,
                        system_prompt: sys_opt,
                        cwd: None,
                        timeout: total_timeout,
                        idle_timeout: Some(fb_idle_timeout),
                        cancel_token: Some(cancel_guard.token.as_ref()),
                        stream_activity: true,
                        isolated: true,
                    })
                } else {
                    Err(crate::cli_llm::CliLlmError::Timeout)
                }
            }
            other => other,
        };
        res.map_err(|e| {
            if e.is_auth_required() {
                self.invalidate_provider_status_cache();
            }
            Box::new(build_chia_llm_error_info(
                e,
                &provider,
                &account_id,
                &model_id,
                crate::now_epoch_secs(),
            ))
        })
    }

    pub(crate) fn invoke_chia_llm(
        &self,
        prompt: &str,
        system_prompt: &str,
    ) -> Result<String, String> {
        self.invoke_chia_llm_detailed(prompt, system_prompt)
            .map_err(|info| info.reason)
    }

    fn is_stale_chia_llm_error(
        err: &crate::chia::ChiaLlmErrorInfo,
        effective_provider: &str,
        effective_account: &str,
        effective_model: &str,
    ) -> bool {
        err.provider != effective_provider
            || err.account_id != effective_account
            || (!err.auth_required && err.model_id != effective_model)
    }

    pub(crate) fn clear_stale_chia_llm_error_if_context_changed(&self) -> bool {
        let (effective_provider, effective_account, effective_model, _) =
            self.chia_effective_provider_context();
        let mut mgr = lock_or_recover(&self.resident_agent);
        let Some(ref prev_err) = mgr.chia.last_llm_error else {
            return false;
        };
        if !Self::is_stale_chia_llm_error(
            prev_err,
            &effective_provider,
            &effective_account,
            &effective_model,
        ) {
            return false;
        }
        mgr.chia.last_llm_error = None;
        mgr.chia.last_llm_fingerprint = None;
        true
    }

    /// 現在の有効プロバイダー・アカウント・モデルに対する認証待ち／レート制限ブロックを判定し、
    /// プロバイダー・アカウント（または非認証エラー時のモデル）が切り替わった場合は古いブロックを解除する。
    fn check_or_clear_chia_llm_block(
        &self,
        force: bool,
        now_epoch: u64,
    ) -> Option<crate::chia::ChiaLlmErrorInfo> {
        let (effective_provider, effective_account, effective_model, _) =
            self.chia_effective_provider_context();
        let mut mgr = lock_or_recover(&self.resident_agent);
        let prev_err = mgr.chia.last_llm_error.clone()?;
        if Self::is_stale_chia_llm_error(
            &prev_err,
            &effective_provider,
            &effective_account,
            &effective_model,
        ) {
            mgr.chia.last_llm_error = None;
            mgr.chia.last_llm_fingerprint = None;
            return None;
        }
        if !force
            && (prev_err.auth_required
                || (prev_err.code == "rate_limited"
                    && now_epoch.saturating_sub(prev_err.occurred_at_epoch) < 60))
        {
            return Some(prev_err);
        }
        None
    }

    /// 認証復旧やアカウント切替が観測されたとき、認証待ちブロックを解除して LLM 判断を再開可能にする。
    pub(crate) fn notify_chia_provider_statuses_updated(
        &self,
        providers: &[crate::providers::ProviderAuthQuotaStatus],
    ) -> bool {
        let chiasma_home = self.chiasma_home_dir();
        let cleared = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            let Some(ref err) = mgr.chia.last_llm_error else {
                return false;
            };
            if !err.auth_required {
                return false;
            }
            let matched = providers.iter().find(|p| p.id == err.provider);
            let recovered = matched.is_some_and(|p| {
                p.logged_in || (!err.account_id.is_empty() && p.accounts_info.active_account_id != err.account_id)
            });
            if !recovered {
                return false;
            }
            mgr.chia.last_llm_error = None;
            mgr.chia.last_llm_fingerprint = None;
            let _ = mgr.chia.save(&chiasma_home);
            true
        };
        if cleared {
            self.emit_chia_activity_update("auth_recovered");
        }
        cleared
    }

    #[expect(clippy::too_many_arguments, reason = "API委任パラメータと安全検証コンテキストを受け取るため")]
    pub(crate) fn plan_and_delegate_chia_bots(
        &self,
        activation: crate::chia_bots::Activation,
        proj: &ProjectRecord,
        session_id: &str,
        objective: &str,
        engine_kind: &str,
        agent_override: Option<&str>,
        worktree_path: Option<&str>,
        parent_depth: u8,
    ) -> Result<(String, Vec<crate::chia_bots::ChiaBotTask>), String> {
        use chiasma_agent_core::orchestration::{check_plan, planning_prompt, Turn};

        // 再帰委任や不明な明示指定は依頼内容をモデルへ渡す前に打ち切る。
        crate::chia_bots::validate_parent_depth(parent_depth)?;
        crate::chia_bots::validate_agent_override(agent_override)?;
        self.validate_chia_delegation_target(proj, session_id)?;
        let (karte_hint, growth_desc) = {
            let mgr = lock_or_recover(&self.resident_agent);
            let guides = mgr.chia.karte.abstracted_guidance_for_llm(5);
            let kh = if guides.is_empty() {
                "なし".to_string()
            } else {
                guides.join(" / ")
            };
            let gd = mgr
                .chia
                .growth
                .policies
                .iter()
                .filter(|p| p.active)
                .map(|p| p.description.clone())
                .collect::<Vec<_>>()
                .join(" / ");
            (kh, gd)
        };
        let system_prompt =
            "あなたは Chiasma の統括 Bot Chia です。必ず指定された JSON 形式のみを出力してください。";
        let context = format!(
            "プロジェクト: {}\n許可権限: {}\n対象セッション: {}\nカルテ指針: {}\n成長ポリシー: {}",
            proj.name,
            proj.resident_agent.permission.as_str(),
            session_id,
            karte_hint,
            growth_desc
        );
        let roles: &[&str] = if proj.resident_agent.permission.allows_auto_fix() {
            &["researcher", "developer", "qa", "coordinator"]
        } else {
            &["researcher", "qa", "coordinator"]
        };
        let prompt = planning_prompt(objective, &context, roles, "担当の権限を超える作業は禁止です。")
            .map_err(|_| "委任する目標と担当の設定を確認してください".to_owned())?;
        let authorized = || {
            lock_or_recover(&self.project_registry).projects.iter().any(|p| {
                p.id == proj.id
                    && p.space_id == proj.space_id
                    && p.primary_repo_path == proj.primary_repo_path
                    && p.linked_repo_paths == proj.linked_repo_paths
                    && !p.archived
                    && p.resident_agent.enabled
                    && p.resident_agent.permission == proj.resident_agent.permission
            })
        };
        let provider = self.chia_effective_provider_context();
        let turn = {
            let permitted = authorized();
            let mgr = lock_or_recover(&self.resident_agent);
            Turn::begin(mgr.chia_pause_generation, mgr.runtime.global_paused, permitted)
                .map_err(|_| "一時停止または権限変更のため委任できません".to_owned())?
        };
        let now_epoch = crate::now_epoch_secs();
        if let Some(blocked) = self.check_or_clear_chia_llm_block(false, now_epoch) {
            return Err(crate::chia::ChiaCoordinator::format_llm_error_reason(&blocked));
        }
        let _delegating_guard = ChiaActivityFlagGuard::enter(
            self,
            ChiaActivityFlag::Delegating(ChiaDelegationContext {
                project_id: proj.id.clone(),
                project_name: Some(proj.name.clone()),
                session_id: session_id.to_string(),
                title: Some(objective.to_string()),
                rationale: Some(format!("委任計画を作成中: {objective}")),
                work_summary: format!("{objective} の委任計画を作成中"),
            }),
        );
        let chiasma_home = self.chiasma_home_dir();
        let still_authorized = || authorized() && provider == self.chia_effective_provider_context();
        let stale = "一時停止または対象の変更により委任を破棄しました";
        let ensure_current = || {
            let permitted = still_authorized();
            let mgr = lock_or_recover(&self.resident_agent);
            if turn.accepts(mgr.chia_pause_generation, mgr.runtime.global_paused, permitted) {
                Ok(())
            } else {
                Err(stale.to_owned())
            }
        };
        ensure_current()?;
        let raw = match self.invoke_chia_llm_detailed(&prompt, system_prompt) {
            Ok(raw) => {
                ensure_current()?;
                raw
            }
            Err(info) => {
                if info.code == "cancelled" {
                    return Err("Chia の委任計画作成をキャンセルしました".to_owned());
                }
                let err_msg = crate::chia::ChiaCoordinator::format_llm_error_reason(&info);
                {
                    let permitted = still_authorized();
                    let mut mgr = lock_or_recover(&self.resident_agent);
                    if !turn.accepts(mgr.chia_pause_generation, mgr.runtime.global_paused, permitted) {
                        return Err(stale.to_owned());
                    }
                    mgr.chia.record_llm_error_transition(
                        *info,
                        "delegation_failed",
                        Some(&proj.id),
                        Some(&proj.name),
                        Some(session_id),
                        "delegate_bots",
                        false,
                        now_epoch,
                    );
                    let _ = mgr.chia.save(&chiasma_home);
                }
                self.emit_chia_activity_update("delegation_failed");
                return Err(err_msg);
            }
        };
        let plan =
            crate::chia_bots::parse_and_validate_delegation_plan(&raw, proj.resident_agent.permission)?;
        check_plan(&plan, roles, |role| role.as_str())
            .map_err(|_| "現在の権限ではこの委任計画を実行できません".to_owned())?;
        self.validate_chia_delegation_target(proj, session_id)?;
        let created_ids: Vec<String> = {
            let permitted = still_authorized();
            let mut mgr = lock_or_recover(&self.resident_agent);
            if !turn.accepts(mgr.chia_pause_generation, mgr.runtime.global_paused, permitted) {
                return Err(stale.to_owned());
            }
            mgr.chia.last_llm_error = None;
            let tasks = mgr.chia.bots.delegate_with_plan(
                activation,
                proj,
                session_id,
                &plan,
                engine_kind,
                agent_override,
                worktree_path,
                parent_depth,
                now_epoch,
            )?;
            if !tasks.is_empty() {
                mgr.chia.push_history(
                    now_epoch,
                    "bot_delegated",
                    Some(&proj.id),
                    Some(&proj.name),
                    Some(session_id),
                    "delegate_bots",
                    &format!(
                        "Chia が {} 件の派生Botタスクを計画しました: {}",
                        tasks.len(),
                        plan.intent_summary
                    ),
                    objective,
                    "acted",
                );
            }
            mgr.chia.save(&chiasma_home)?;
            tasks.into_iter().map(|t| t.id).collect()
        };
        if activation == crate::chia_bots::Activation::Automatic {
            self.reconcile_and_dispatch_chia_bots();
        }
        let mgr = lock_or_recover(&self.resident_agent);
        let tasks = created_ids
            .iter()
            .filter_map(|id| mgr.chia.bots.tasks.iter().find(|t| &t.id == id).cloned())
            .collect();
        Ok((plan.intent_summary, tasks))
    }

    pub fn evaluate_chia_now(&self) -> String {
        self.evaluate_chia_with_llm(true)
    }

    pub fn cancel_chia_evaluation(&self) -> String {
        let status_json = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            mgr.invalidate_chia_evaluation();
            mgr.chia.build_status_json(mgr.runtime.global_paused)
        };
        self.emit_chia_activity_update("cancelled");
        status_json
    }

    pub fn evaluate_chia_with_llm(&self, force: bool) -> String {
        use chiasma_agent_core::orchestration::Turn;

        self.reconcile_and_dispatch_chia_bots();
        let now_epoch = crate::now_epoch_secs();
        let chiasma_home = self.chiasma_home_dir();
        let all_projects = lock_or_recover(&self.project_registry).projects.clone();
        let real_harness_lessons = self.count_real_harness_lessons(&all_projects);
        let environment = self.chia_effective_provider_context();
        if let Some(blocked) = self.check_or_clear_chia_llm_block(force, now_epoch) {
            let mut mgr = lock_or_recover(&self.resident_agent);
            let paused = mgr.runtime.global_paused;
            if mgr.chia.last_llm_error.as_ref() != Some(&blocked)
                || (mgr.chia_evaluating && !paused)
            {
                return mgr.chia.build_status_json(paused);
            }
            mgr.invalidate_chia_evaluation();
            let chia = &mut mgr.chia;
            if paused {
                chia.decision.state = crate::chia::ChiaLifecycleState::Paused;
            } else if blocked.auth_required {
                for c in chia
                    .candidates
                    .iter_mut()
                    .chain(chia.decision.top_candidate.iter_mut())
                {
                    c.action_kind = crate::chia::ChiaActionKind::EscalateAttention;
                }
                chia.decision.state = crate::chia::ChiaLifecycleState::WaitingHuman;
            }
            let _ = chia.save(&chiasma_home);
            return chia.build_status_json(paused);
        }
        let (generation, turn, fp, candidates, karte_guides, growth_summary) = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            // 定期評価から手動評価を追い越さない。手動の再評価は前の応答を失効させる。
            if !force
                && mgr.chia_evaluating
                && !mgr.runtime.global_paused
                && mgr.chia_evaluation_context.as_ref() == Some(&environment)
            {
                return mgr.chia.build_status_json(false);
            }
            let rt = mgr.runtime.projects.clone();
            let att = mgr.attention_by_project.clone();
            let inf = mgr.in_flight_projects.clone();
            let paused = mgr.runtime.global_paused;
            let snap = mgr.chia.collect_llm_evaluation_snapshot(
                &all_projects,
                &rt,
                &att,
                &inf,
                real_harness_lessons,
                paused,
                now_epoch,
            );
            let Some((fp, candidates)) = snap else {
                let mut cleared = false;
                if !paused
                    && force
                    && mgr
                        .chia
                        .last_llm_error
                        .as_ref()
                        .is_some_and(|err| !err.auth_required)
                {
                    mgr.chia.last_llm_error = None;
                    cleared = true;
                }
                mgr.invalidate_chia_evaluation();
                let _ = mgr.chia.save(&chiasma_home);
                let json = mgr.chia.build_status_json(paused);
                drop(mgr);
                if cleared {
                    self.emit_chia_activity_update("error_cleared");
                }
                return json;
            };
            if !force
                && mgr.chia_evaluation_current(mgr.chia_evaluation_generation, &environment)
                && mgr.chia.last_llm_fingerprint.as_deref() == Some(fp.as_str())
            {
                return mgr.chia.build_status_json(paused);
            }
            let Ok(turn) = Turn::begin(mgr.chia_pause_generation, paused, !candidates.is_empty())
            else {
                mgr.invalidate_chia_evaluation();
                return mgr.chia.build_status_json(paused);
            };
            let guides = mgr.chia.karte.abstracted_guidance_for_llm(5);
            let kh = if guides.is_empty() {
                "なし".to_string()
            } else {
                guides.join(" / ")
            };
            let gs = mgr.chia.growth.format_summary_for_llm();
            let generation = mgr.begin_chia_evaluation(&environment);
            (generation, turn, fp, candidates, kh, gs)
        };
        let evaluating =
            ChiaActivityFlagGuard::enter(self, ChiaActivityFlag::Evaluating(generation));
        let cand_lines: Vec<String> = candidates
            .iter()
            .map(|c| {
                format!(
                    "- candidateKey={} sessionId={} project={}({}) pr={} perm={} kind={} stopReason={} waitingMs={} blocked={} nearScore={} title={}",
                    c.candidate_key(),
                    c.session_id,
                    c.project_name,
                    c.project_id,
                    c.pr_number.unwrap_or(0),
                    c.permission,
                    c.kind,
                    c.stop_reason,
                    c.waiting_ms,
                    c.blocked_work_count,
                    c.factors.near_completion_score,
                    c.title
                )
            })
            .collect();
        let system_prompt = "あなたは Chiasma の統括 Bot Chia です。必ず指定された JSON 形式のみを出力してください。";
        let prompt = format!(
            "以下の候補一覧を評価し、最優先候補と次の行動を JSON のみで返してください。\n\
             カルテ支援方針（抽象化済み）: {karte_guides}\n\
             実績・成長サマリー: {growth_summary}\n\
             候補一覧:\n{}\n\n\
             制約:\n\
             - カルテの支援方針と実績を踏まえ、悪い習慣（同時並行の広げすぎ・未完了放置）を助長せず、待機時間が長い案件や完了間近の案件を優先して完了促進・業務効率化を導くこと\n\
             - selectedCandidateKey / selectedSessionId は候補一覧に存在するものを一意に指定すること\n\
             - actionKind は auto_fix_pr / auto_resume / confirm_near_completion / escalate_attention / monitor のいずれか（observe 権限では auto_fix_pr と auto_resume 禁止）\n\
             - 複数候補を同時に自律実行する場合は \"actions\": [{{\"candidateKey\":\"...\",\"sessionId\":\"...\",\"actionKind\":\"...\",\"reason\":\"...\"}}] で候補ごとの行動を明示すること\n\
             出力JSON例:\n\
             {{\"summary\":\"要約\",\"selectedCandidateKey\":\"proj:s1:0:disconnected\",\"selectedSessionId\":\"s1\",\"actionKind\":\"escalate_attention\",\"reason\":\"判断理由\",\"orderedCandidateKeys\":[\"proj:s1:0:disconnected\"],\"orderedSessionIds\":[\"s1\"]}}",
            cand_lines.join("\n")
        );
        // 送信直前と応答時に権限、アカウント、候補一覧、停止と再開の有無を照合する。
        let accepts =
            |mgr: &ResidentAgentManager, projects: &[ProjectRecord], same_context: bool| {
                let authorized = same_context
                    && crate::chia::evaluation_is_current(
                        projects,
                        &mgr.runtime.projects,
                        &mgr.attention_by_project,
                        &candidates,
                    );
                turn.accepts(
                    mgr.chia_pause_generation,
                    mgr.runtime.global_paused,
                    authorized,
                )
            };
        {
            let projects = lock_or_recover(&self.project_registry).projects.clone();
            let same_context = environment == self.chia_effective_provider_context();
            let mut mgr = lock_or_recover(&self.resident_agent);
            if mgr.chia_evaluation_generation != generation {
                return mgr.chia.build_status_json(mgr.runtime.global_paused);
            }
            if !accepts(&mgr, &projects, same_context) {
                mgr.chia.revoke_cached_evaluation();
                if mgr.runtime.global_paused {
                    mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Paused;
                }
                let _ = mgr.chia.save(&chiasma_home);
                return mgr.chia.build_status_json(mgr.runtime.global_paused);
            }
        }
        let llm_res = self.invoke_chia_llm_detailed(&prompt, system_prompt);
        // 推論の応答を待つ間に停止・権限変更・対象の解消があり得る。
        // プロジェクトのロックを解放してから監視状態を取得する。
        let all_projects = lock_or_recover(&self.project_registry).projects.clone();
        let same_context = environment == self.chia_effective_provider_context();
        let (effective_provider, effective_account, effective_model, _) = environment;
        let mut mgr = lock_or_recover(&self.resident_agent);
        let live_paused = mgr.runtime.global_paused;
        // 旧応答は成功・失敗や権限照合の結果にかかわらず、新しい判断を変更しない。
        if mgr.chia_evaluation_generation != generation {
            return mgr.chia.build_status_json(live_paused);
        }
        let runtime_projects = mgr.runtime.projects.clone();
        let in_flight_snapshot = mgr.in_flight_projects.clone();
        if !accepts(&mgr, &all_projects, same_context) {
            mgr.chia.revoke_cached_evaluation();
            if live_paused {
                mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Paused;
                mgr.chia.decision.evaluated_at_epoch = now_epoch;
            } else if turn.accepts(mgr.chia_pause_generation, live_paused, same_context) {
                let attention = mgr.attention_by_project.clone();
                mgr.chia.evaluate_cross_project_with_lessons(
                    &all_projects,
                    &runtime_projects,
                    &attention,
                    &in_flight_snapshot,
                    real_harness_lessons,
                    false,
                    now_epoch,
                );
            }
            let _ = mgr.chia.save(&chiasma_home);
            return mgr.chia.build_status_json(live_paused);
        }
        if !mgr.apply_chia_llm_eval_outcome(
            llm_res,
            &all_projects,
            &runtime_projects,
            &in_flight_snapshot,
            candidates,
            fp,
            real_harness_lessons,
            live_paused,
            now_epoch,
            &effective_provider,
            &effective_account,
            &effective_model,
        ) {
            return mgr.chia.build_status_json(live_paused);
        }
        let _ = mgr.chia.save(&chiasma_home);
        drop(mgr);
        drop(evaluating);
        self.emit_chia_activity_update("evaluated");
        let mgr = lock_or_recover(&self.resident_agent);
        mgr.chia.build_status_json(live_paused)
    }

    pub(crate) fn try_synthesize_completed_chia_plan(
        &self,
        project_id: &str,
        session_id: &str,
        plan_key: &str,
    ) {
        use chiasma_agent_core::execution::Status;
        use chiasma_agent_core::orchestration::{
            synthesis_prompt, synthesize, Report, Turn, REASON, SUMMARY,
        };

        struct InFlight<'a> {
            state: &'a DesktopAppState,
            key: &'a str,
        }

        impl Drop for InFlight<'_> {
            fn drop(&mut self) {
                lock_or_recover(&self.state.resident_agent)
                    .synthesizing_plan_keys
                    .remove(self.key);
            }
        }

        #[derive(PartialEq, Eq)]
        struct Part {
            id: String,
            role: &'static str,
            objective: String,
            output: String,
            success: bool,
        }

        let live_project = || {
            lock_or_recover(&self.project_registry)
                .projects
                .iter()
                .find(|p| p.id == project_id && !p.archived && p.resident_agent.enabled)
                .map(|p| {
                    (
                        p.name.clone(),
                        p.resident_agent.permission,
                        p.space_id.clone(),
                        p.primary_repo_path.clone(),
                        p.linked_repo_paths.clone(),
                    )
                })
        };
        let Some(project) = live_project() else {
            return;
        };
        let (ref name, permission, ..) = project;
        let snapshot = |mgr: &ResidentAgentManager| {
            if mgr.chia.integrated_session_keys.contains(plan_key)
                || mgr.chia.bots.synthesis_blocked(plan_key)
            {
                return None;
            }
            mgr.chia
                .bots
                .tasks
                .iter()
                .filter(|t| {
                    t.project_id == project_id
                        && t.session_id == session_id
                        && t.effective_plan_key() == plan_key
                })
                .map(|t| {
                    let status = Status::from_key(&t.status)?;
                    if !status.finished() || !permission_allows(permission, t.required_permission) {
                        return None;
                    }
                    let output = t
                        .result_summary
                        .as_deref()
                        .or(t.error_message.as_deref())
                        .filter(|text| !text.trim().is_empty())
                        .unwrap_or("(要約なし)");
                    Some(Part {
                        id: t.id.clone(),
                        role: t.role.as_str(),
                        objective: t.objective.clone(),
                        output: output.to_owned(),
                        success: status == Status::Completed,
                    })
                })
                .collect::<Option<Vec<_>>>()
        };
        let (turn, tasks, _reservation) = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            let Some(tasks) = snapshot(&mgr) else {
                return;
            };
            let Ok(turn) = Turn::begin(
                mgr.chia_pause_generation,
                mgr.runtime.global_paused,
                !tasks.is_empty(),
            ) else {
                return;
            };
            if !mgr.synthesizing_plan_keys.insert(plan_key.to_owned()) {
                return;
            }
            (
                turn,
                tasks,
                InFlight {
                    state: self,
                    key: plan_key,
                },
            )
        };
        let reports: Vec<_> = tasks
            .iter()
            .map(|task| Report {
                role: task.role,
                objective: &task.objective,
                output: &task.output,
                success: task.success,
            })
            .collect();
        let context = format!("対象セッション: {session_id} (計画ID: {plan_key})");
        let Ok(prompt) = synthesis_prompt(&context, &reports) else {
            return;
        };
        if self
            .check_or_clear_chia_llm_block(false, crate::now_epoch_secs())
            .is_some()
        {
            return;
        }
        let total_count = tasks.len();
        let first_objective = tasks.first().map(|t| t.objective.clone());
        let project_name = Some(name.clone());
        let provider = self.chia_effective_provider_context();
        let _delegating_guard = ChiaActivityFlagGuard::enter(
            self,
            ChiaActivityFlag::Delegating(ChiaDelegationContext {
                project_id: project_id.to_string(),
                project_name: project_name.clone(),
                session_id: session_id.to_string(),
                title: first_objective.clone(),
                rationale: Some(format!("派生 Bot {total_count} 件の実行結果を統合中")),
                work_summary: format!("派生 Bot の実行結果を統合中 ({total_count}件)"),
            }),
        );
        let still_authorized = || {
            live_project().as_ref() == Some(&project) && self.chia_effective_provider_context() == provider
        };
        let current = |mgr: &ResidentAgentManager, permitted| {
            turn.accepts(mgr.chia_pause_generation, mgr.runtime.global_paused, permitted)
                && snapshot(mgr).as_ref() == Some(&tasks)
        };
        let permitted = still_authorized();
        if !current(&lock_or_recover(&self.resident_agent), permitted) {
            return;
        }
        let llm_res = self.invoke_chia_llm_detailed(
            &prompt,
            "あなたは Chiasma の統括 Bot Chia です。必ず JSON のみを出力してください。",
        );
        let now_epoch = crate::now_epoch_secs();
        let chiasma_home = self.chiasma_home_dir();
        let parsed_res = llm_res.and_then(|raw| {
            let (effective_provider, effective_account, effective_model, _) = &provider;
            let parse_error = |reason: &str| {
                Box::new(crate::chia::ChiaLlmErrorInfo {
                    code: "exit_failure".to_string(),
                    kind_label: "LLM 出力解析エラー".to_string(),
                    provider: effective_provider.clone(),
                    provider_label: provider_display_label(effective_provider).to_string(),
                    account_id: effective_account.clone(),
                    model_id: effective_model.clone(),
                    reason: reason.to_owned(),
                    recovery_action: "Chia の設定またはプロバイダー状態を確認して「再試行」してください"
                        .to_string(),
                    auth_required: false,
                    occurred_at_epoch: now_epoch,
                    source: "synthesis".to_string(),
                    target_project_id: Some(project_id.to_string()),
                    target_project_name: project_name.clone(),
                    target_session_id: Some(session_id.to_string()),
                    target_title: first_objective.clone(),
                })
            };
            let json = crate::chia::extract_json_object_from_text(&raw)
                .ok_or_else(|| parse_error("統合判断 JSON を抽出できませんでした"))?;
            let summary = json.get(SUMMARY).and_then(JsonValue::as_str).unwrap_or("");
            let reason = json.get(REASON).and_then(JsonValue::as_str).unwrap_or("");
            synthesize(&reports, summary, reason)
                .map_err(|_| parse_error("統合判断に有効な summary がありません"))
        });
        // モデル応答中に権限や対象が変わった場合と、同じ計画が先に統合された場合は破棄する。
        let permitted = still_authorized();
        let emit_phase = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            if !current(&mgr, permitted) {
                return;
            }
            match parsed_res {
                Ok(result) => {
                    // 解析失敗は再試行可能なままにし、統合済みの計画だけを再起動後も除外する。
                    mgr.chia.integrated_session_keys.insert(plan_key.to_owned());
                    mgr.chia.last_llm_error = None;
                    let plan_outcome = result.outcome.as_str();
                    let effective_summary = result.summary;
                    let reason = result.reason;
                    mgr.chia.decision.summary.clone_from(&effective_summary);
                    mgr.chia.push_history(
                        now_epoch,
                        "synthesis",
                        Some(project_id),
                        project_name.as_deref(),
                        Some(session_id),
                        "synthesize_bots",
                        &effective_summary,
                        &reason,
                        plan_outcome,
                    );
                    "synthesized"
                }
                Err(info) => {
                    if info.code == "cancelled" {
                        return;
                    }
                    let mut info = *info;
                    info.source = "synthesis".to_string();
                    info.target_title.clone_from(&first_objective);
                    let live_paused = mgr.runtime.global_paused;
                    mgr.chia.record_llm_error_transition(
                        info,
                        "synthesis_failed",
                        Some(project_id),
                        project_name.as_deref(),
                        Some(session_id),
                        "synthesize_bots",
                        live_paused,
                        now_epoch,
                    );
                    "synthesis_failed"
                }
            }
        };
        {
            let mgr = lock_or_recover(&self.resident_agent);
            let _ = mgr.chia.save(&chiasma_home);
        }
        self.emit_chia_activity_update(emit_phase);
    }

    fn check_workspace_session_delegatable(sess: &JsonValue) -> Result<(), String> {
        if is_manual_stop_session(sess) {
            return Err("手動停止中のセッションには自動委任できません".to_string());
        }
        if sess.get("pendingApproval").is_some_and(|v| {
            !matches!(v, JsonValue::Null)
                && !v.get("resolved").and_then(JsonValue::as_bool).unwrap_or(false)
        }) {
            return Err("承認待ちのセッションには自動委任できません".to_string());
        }
        let raw_status = sess.get("status").and_then(JsonValue::as_str).unwrap_or("");
        let raw_health = sess.get("health").and_then(JsonValue::as_str).unwrap_or("");
        if matches!(raw_status, "running" | "awaiting_approval")
            || matches!(raw_health, "running_in_worktree" | "running" | "awaiting_approval")
        {
            return Err("対象セッションが実行中または承認待ちのため委任できません".to_string());
        }
        let (stop_reason, _) = classify_session_stop(sess);
        let raw_stop = sess
            .get("stopReason")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        let pulse_stop = sess
            .pointer("/pulseDigest/stopReason")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        if matches!(stop_reason, "needs_input" | "auth_required" | "approval_wait")
            || raw_stop == "approval_wait"
            || pulse_stop == "approval_wait"
        {
            return Err("承認待ちまたは入力待ちのセッションには自動委任できません".to_string());
        }
        Ok(())
    }

    pub(crate) fn validate_chia_delegation_target(
        &self,
        proj: &ProjectRecord,
        session_id: &str,
    ) -> Result<(), String> {
        if lock_or_recover(&self.resident_agent).runtime.global_paused {
            return Err("Chia が一時停止中のため委任できません".to_string());
        }
        if proj.archived || !proj.resident_agent.enabled {
            return Err("常駐監視が無効またはアーカイブ済みのため委任できません".to_string());
        }
        let all_projects = lock_or_recover(&self.project_registry).projects.clone();
        if !session_id.starts_with("chia-task-") {
            if let Some(suffix) = session_id.strip_prefix("chia-") {
                let expected = format!("chia-{}", proj.id);
                let expected_chat = format!("chia-chat-{}", proj.id);
                let bare_suffix = suffix.strip_prefix("chat-").unwrap_or(suffix);
                if all_projects
                    .iter()
                    .any(|p| p.id != proj.id && p.id == bare_suffix)
                {
                    return Err("指定された Chia 依頼は別のプロジェクトに所属しています".to_string());
                }
                if session_id != expected && session_id != expected_chat {
                    return Err("正規の Chia 専用依頼のみ受け付けます".to_string());
                }
                return Ok(());
            }
        }
        let wrong_origin = lock_or_recover(&self.session_project_origins)
            .get(session_id)
            .is_some_and(|o| !o.project_id.is_empty() && o.project_id != proj.id);
        if wrong_origin {
            return Err("指定されたセッションは別のプロジェクトに所属しています".to_string());
        }
        if is_session_busy_in_app(self, session_id) {
            return Err("対象セッションが実行中または承認待ちのため委任できません".to_string());
        }
        let chiasma_home = self.chiasma_home_dir();
        let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj);
        let io_guard = lock_or_recover(&self.state_io_lock);
        if let Ok(Some((_, parsed))) =
            self.read_workspace_state_for_repo_cached(&io_guard, &storage_root)
        {
            if let Some(sess) = find_session_in_workspace(&parsed, session_id) {
                return Self::check_workspace_session_delegatable(sess);
            }
        }
        for other in all_projects.iter().filter(|p| p.id != proj.id) {
            let other_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, other);
            if let Ok(Some((_, other_parsed))) =
                self.read_workspace_state_for_repo_cached(&io_guard, &other_root)
            {
                if find_session_in_workspace(&other_parsed, session_id).is_some() {
                    return Err("指定されたセッションは別のプロジェクトに所属しています".to_string());
                }
            }
        }
        Err("指定されたセッションが対象プロジェクト内に見つかりません".to_string())
    }

    pub(crate) fn cancel_chia_bot_processes(&self, sessions: &[(String, String)]) {
        if sessions.is_empty() {
            return;
        }
        for (_, sid) in sessions {
            let _ = self.runner.cancel_or_kill_session(sid);
        }
        lock_or_recover(&self.resident_agent)
            .chia
            .bots
            .end_cancellation(sessions);
    }

    pub(crate) fn verify_real_completion_allowed(
        &self,
        run: &ChiaTaskTurn,
    ) -> Result<String, String> {
        let Some(ref exec_sid) = run.task.execution_session_id else {
            return Err("実プロセスの起動記録がないため完了扱いにできません".to_string());
        };
        let Some(snap) = self.runner.snapshot(exec_sid) else {
            return Err("実行スナップショットが見つからないため完了扱いにできません".to_string());
        };
        if !run.matches_execution(&snap) {
            return Err("現在の実行と一致しないため完了扱いにできません".to_string());
        }
        if snap.status != SessionStatus::Completed {
            return Err("実行中のプロセスがまだ完了していません".to_string());
        }
        if let Some(err) = last_turn_failed_reason(&snap.events) {
            return Err(format!(
                "実行ターンが失敗したため完了扱いにできません: {err}"
            ));
        }
        Ok(extract_last_reply_summary(&snap.events))
    }

    // プロジェクト一覧と実行状態は別のロックで管理している。外部操作中はどちらも保持しない。
    pub(crate) fn guard_chia_task(
        &self,
        run: &ChiaTaskTurn,
        expected: Option<&ProjectRecord>,
        now_epoch: u64,
    ) -> Option<std::sync::MutexGuard<'_, ResidentAgentManager>> {
        let permitted = lock_or_recover(&self.project_registry)
            .find_by_id(&run.task.project_id)
            .is_some_and(|project| {
                run.permitted(project)
                    && expected.is_none_or(|start| {
                        start.primary_repo_path == project.primary_repo_path
                            && start.linked_repo_paths == project.linked_repo_paths
                            && start.default_agent == project.default_agent
                            && start.default_model == project.default_model
                            && start.default_approval_mode == project.default_approval_mode
                            && start.resident_agent.permission == project.resident_agent.permission
                    })
            });
        let mut mgr = lock_or_recover(&self.resident_agent);
        if !run.current(&mgr) {
            return None;
        }
        if permitted {
            return Some(mgr);
        }
        let sessions = if run.task.occupies_worker() {
            mgr.chia.bots.begin_cancellation(Some(&run.task.bot_id))
        } else {
            Vec::new()
        };
        mgr.chia.bots.mark_task_rejected(
            &run.task.id,
            "対象プロジェクトの変更・無効化または権限不足により停止しました",
            now_epoch,
        );
        drop(mgr);
        self.cancel_chia_bot_processes(&sessions);
        None
    }

    pub(crate) fn reconcile_and_dispatch_chia_bots(&self) {
        {
            let mut mgr = lock_or_recover(&self.resident_agent);
            if mgr.dispatching_chia_bots {
                return;
            }
            mgr.dispatching_chia_bots = true;
        }
        struct DispatchGuard<'a>(&'a DesktopAppState);
        impl Drop for DispatchGuard<'_> {
            fn drop(&mut self) {
                lock_or_recover(&self.0.resident_agent).dispatching_chia_bots = false;
            }
        }
        let _guard = DispatchGuard(self);

        let now_epoch = crate::now_epoch_secs();
        let chiasma_home = self.chiasma_home_dir();
        self.reconcile_running_chia_tasks(now_epoch);
        self.dispatch_runnable_chia_tasks(&chiasma_home, now_epoch);
        let mgr = lock_or_recover(&self.resident_agent);
        let _ = mgr.chia.save(&chiasma_home);
    }

    fn reconcile_running_chia_tasks(&self, now_epoch: u64) {
        let active = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            if mgr.runtime.global_paused {
                let sessions = mgr.chia.bots.begin_cancellation(None);
                mgr.chia.bots.pause_all_running(now_epoch);
                drop(mgr);
                self.cancel_chia_bot_processes(&sessions);
                return;
            }
            mgr.chia
                .bots
                .tasks
                .iter()
                .filter(|task| task.occupies_worker())
                .filter_map(|task| ChiaTaskTurn::capture(&mgr, task.clone()))
                .collect::<Vec<_>>()
        };
        for run in active {
            self.reconcile_chia_task(&run, now_epoch);
        }
        // 起動失敗や再起動時の中断も含め、未報告の計画を毎回照合する。
        self.synthesize_finished_chia_plans(Vec::new());
    }

    fn reconcile_chia_task(&self, run: &ChiaTaskTurn, now_epoch: u64) {
        let task = &run.task;
        let snapshot = task
            .execution_session_id
            .as_deref()
            .and_then(|sid| self.runner.snapshot(sid));
        let outcome = match snapshot {
            Some(snap) if !run.matches_execution(&snap) => {
                if let Some(mut mgr) = self.guard_chia_task(run, None, now_epoch) {
                    mgr.chia.bots.mark_task_rejected(
                        &task.id,
                        "実行記録が一致しないため処理を中止しました",
                        now_epoch,
                    );
                }
                return;
            }
            Some(snap) if snap.status == SessionStatus::Running => {
                return self.sync_chia_task_status(run, false, now_epoch);
            }
            Some(snap) if snap.status == SessionStatus::AwaitingApproval => {
                return self.sync_chia_task_status(run, true, now_epoch);
            }
            Some(snap) if snap.status == SessionStatus::Completed => {
                if let Some(err) = last_turn_failed_reason(&snap.events) {
                    Err(err)
                } else {
                    Ok(extract_last_reply_summary(&snap.events))
                }
            }
            Some(_) => Err("実行プロセスが失敗またはキャンセルされました".to_owned()),
            None => Err("実行プロセスが存在しないため終了しました".to_owned()),
        };
        let head_sha = task
            .worktree_path
            .as_deref()
            .filter(|_| outcome.is_ok())
            .and_then(|wt| {
                let out = WorktreeManager::run_git(Path::new(wt), &["rev-parse", "HEAD"]).ok()?;
                out.status
                    .success()
                    .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
                    .filter(|s| !s.is_empty())
            });
        let Some(mut mgr) = self.guard_chia_task(run, None, now_epoch) else {
            return;
        };
        match outcome {
            Ok(summary) => {
                if let Some(t) = mgr.chia.bots.tasks.iter_mut().find(|t| t.id == task.id) {
                    t.commit_sha = head_sha;
                }
                let _ = mgr
                    .chia
                    .bots
                    .complete_task(&task.id, true, &summary, now_epoch);
            }
            Err(err) => {
                let _ = mgr
                    .chia
                    .bots
                    .complete_task(&task.id, false, &err, now_epoch);
            }
        }
    }

    fn synthesize_finished_chia_plans(
        &self,
        mut finished_plans: Vec<(String, String, String)>,
    ) {
        let global_paused_after = {
            let mgr = lock_or_recover(&self.resident_agent);
            if mgr.runtime.global_paused {
                true
            } else {
                for t in &mgr.chia.bots.tasks {
                    let pk = t.effective_plan_key();
                    if !mgr.chia.integrated_session_keys.contains(&pk)
                        && !finished_plans.iter().any(|(_, _, k)| k == &pk)
                    {
                        finished_plans.push((t.project_id.clone(), t.session_id.clone(), pk));
                    }
                }
                false
            }
        };
        if global_paused_after {
            return;
        }
        for (pid, sid, plan_key) in finished_plans {
            self.try_synthesize_completed_chia_plan(&pid, &sid, &plan_key);
        }
    }

    fn sync_chia_task_status(&self, run: &ChiaTaskTurn, waiting: bool, now_epoch: u64) {
        let Some(mut mgr) = self.guard_chia_task(run, None, now_epoch) else {
            return;
        };
        if mgr
            .chia
            .bots
            .sync_approval(&run.task.id, waiting, now_epoch)
        {
            let _ = mgr.chia.save(&self.chiasma_home_dir());
            drop(mgr);
            self.emit_chia_activity_update(if waiting {
                "bot_awaiting_approval"
            } else {
                "bot_resumed"
            });
        }
    }

    fn collect_task_handoff_context(
        &self,
        plan_key: &str,
        depends_on: &[String],
    ) -> (Vec<String>, Option<String>, Option<String>) {
        let mgr = lock_or_recover(&self.resident_agent);
        let mut notes = Vec::new();
        let mut wt_out: Option<String> = None;
        let mut br_out: Option<String> = None;
        for dep_id in depends_on {
            let Some(dep) = mgr.chia.bots.tasks.iter().find(|t| &t.id == dep_id) else {
                continue;
            };
            if dep.effective_plan_key() != plan_key {
                continue;
            }
            if let Some(ref wt) = dep.worktree_path {
                if wt_out.is_none() || dep.role == crate::chia_bots::ChiaBotRole::Developer {
                    wt_out = Some(wt.clone());
                    br_out = dep.branch.clone();
                }
            }
            let summary = dep.result_summary.as_deref().unwrap_or("(要約なし)");
            let artifact_info = match (&dep.worktree_path, &dep.branch, &dep.commit_sha) {
                (Some(wt), Some(br), Some(sha)) => {
                    format!(" [worktree={wt} branch={br} commit={sha}]")
                }
                (Some(wt), Some(br), None) => format!(" [worktree={wt} branch={br}]"),
                (Some(wt), None, _) => format!(" [worktree={wt}]"),
                _ => String::new(),
            };
            notes.push(format!(
                "- [{}] {}: {}{}",
                dep.role.label_ja(),
                dep.objective,
                summary,
                artifact_info
            ));
        }
        (notes, wt_out, br_out)
    }

    fn dispatch_runnable_chia_tasks(&self, chiasma_home: &Path, now_epoch: u64) {
        let runnable = {
            let mgr = lock_or_recover(&self.resident_agent);
            if mgr.runtime.global_paused {
                return;
            }
            mgr.chia
                .bots
                .runnable_queued_tasks()
                .into_iter()
                .filter_map(|task| ChiaTaskTurn::capture(&mgr, task))
                .collect::<Vec<_>>()
        };
        for run in runnable {
            if let Some(project) = self.chia_launch_target(&run, now_epoch) {
                self.dispatch_single_chia_task(&run, &project, chiasma_home, now_epoch);
            }
        }
    }

    fn chia_launch_target(&self, run: &ChiaTaskTurn, now_epoch: u64) -> Option<ProjectRecord> {
        let task = &run.task;
        let project = lock_or_recover(&self.project_registry)
            .find_by_id(&task.project_id)
            .cloned();
        {
            let mut mgr = self.guard_chia_task(run, project.as_ref(), now_epoch)?;
            if !mgr.chia.bots.can_launch(task) {
                return None;
            }
            if crate::chia_bots::validate_agent_override(task.agent_override.as_deref()).is_err() {
                mgr.chia.bots.reject_invalid_agent(task, now_epoch);
                return None;
            }
        }
        let project = project?;
        if let Err(err) = self.validate_chia_delegation_target(&project, &task.session_id) {
            let mut mgr = self.guard_chia_task(run, Some(&project), now_epoch)?;
            mgr.chia.bots.mark_task_rejected(&task.id, &err, now_epoch);
            return None;
        }
        Some(project)
    }

    fn chia_task_agent(
        &self,
        task: &crate::chia_bots::ChiaBotTask,
        proj: &ProjectRecord,
    ) -> (String, Option<String>) {
        let resolved_role =
            self.resolve_role_spec(task.role.model_role(), proj.default_agent.as_deref());
        match task.agent_override.as_deref() {
            Some(ov) => {
                let mv = if ov == resolved_role.agent {
                    resolved_role.model_variant()
                } else {
                    proj.default_model.clone()
                };
                (ov.to_string(), mv)
            }
            None => (resolved_role.agent.clone(), resolved_role.model_variant()),
        }
    }

    fn dispatch_single_chia_task(
        &self,
        run: &ChiaTaskTurn,
        proj: &ProjectRecord,
        chiasma_home: &Path,
        now_epoch: u64,
    ) {
        let task = &run.task;
        let (agent_slug, effective_model_variant) = self.chia_task_agent(task, proj);
        let agent = parse_agent_kind(&agent_slug);
        let storage_root = ProjectRegistryStore::storage_root_for_project(chiasma_home, proj);
        let exec_sid = format!("{}--{}", task.session_id, task.id);
        let is_read_only = !run.can_write(proj);
        let (handoff_notes, inherited_wt, inherited_branch) =
            self.collect_task_handoff_context(&task.effective_plan_key(), &task.depends_on);
        let effective_wt = task.worktree_path.as_deref().or(inherited_wt.as_deref());
        let wt_mode = (effective_wt.is_none() && is_read_only).then_some("current_branch");
        let approval_mode = if is_read_only {
            Some("plan_only")
        } else {
            proj.default_approval_mode.as_deref()
        };
        let handoff_section = if handoff_notes.is_empty() {
            String::new()
        } else {
            format!(
                "\n【先行Botからの引き継ぎ成果】\n{}\n",
                handoff_notes.join("\n")
            )
        };
        let _delegating_guard = ChiaActivityFlagGuard::enter(
            self,
            ChiaActivityFlag::Delegating(ChiaDelegationContext {
                project_id: proj.id.clone(),
                project_name: Some(proj.name.clone()),
                session_id: task.session_id.clone(),
                title: Some(task.objective.clone()),
                rationale: Some(format!(
                    "{} Bot を起動中: {}",
                    task.role.label_ja(),
                    task.objective
                )),
                work_summary: format!("{} Bot を起動中: {}", task.role.label_ja(), task.objective),
            }),
        );
        let prompt = format!(
            "あなたは Chia から委任された {} 担当 Bot です。\n対象プロジェクト: {}\n目的: {}{}\n安全境界に従い、完了条件を満たす結果を簡潔に報告してください。",
            task.role.label_ja(),
            proj.name,
            task.objective,
            handoff_section
        );
        {
            let Some(mut mgr) = self.guard_chia_task(run, Some(proj), now_epoch) else {
                return;
            };
            if !mgr.chia.bots.can_launch(task) {
                return;
            }
            if let Some(bot) = mgr.chia.bots.bots.iter_mut().find(|b| b.id == task.bot_id) {
                bot.agent = agent_slug;
            }
        }
        let result = self.spawn_direct_worktree_session_for_project(
            &storage_root,
            proj,
            &exec_sid,
            None,
            &format!("Chia/{}: {}", task.role.label_ja(), task.objective),
            inherited_branch.as_deref().unwrap_or("HEAD"),
            agent,
            &prompt,
            effective_model_variant.as_deref(),
            approval_mode,
            None,
            HarnessMode::NativeFirst,
            wt_mode,
            effective_wt,
            || self.guard_chia_task(run, Some(proj), now_epoch)
                .is_some_and(|mgr| mgr.chia.bots.can_launch(task)),
        );
        self.record_chia_launch(run, proj, result, now_epoch);
    }

    fn record_chia_launch(
        &self,
        run: &ChiaTaskTurn,
        proj: &ProjectRecord,
        result: Result<(String, u32, agent_kanban_core::models::WorktreeInfo), String>,
        now_epoch: u64,
    ) {
        let task = &run.task;
        match result {
            Ok((sid, pid, wt)) => {
                let Some(snap) = self.runner.snapshot(&sid).filter(|s| s.pid == Some(pid)) else {
                    if let Some(mut mgr) = self.guard_chia_task(run, Some(proj), now_epoch) {
                        mgr.chia.bots.mark_task_rejected(
                            &task.id,
                            "起動後の実行記録を確認できないため中止しました",
                            now_epoch,
                        );
                    }
                    return;
                };
                let turn_seq = snap.turn_seq;
                let accepted = self
                    .guard_chia_task(run, Some(proj), now_epoch)
                    .is_some_and(|mut mgr| {
                        mgr.chia.bots.mark_task_launched(
                            &task.id, &sid, pid, &wt.path, &wt.branch, turn_seq, now_epoch,
                        )
                    });
                if !accepted {
                    // 起動中に停止・再開された場合は、古い実プロセスだけを終了する。
                    let _ = self.runner.cancel_or_kill_session(&sid);
                }
            }
            Err(err) => {
                if let Some(mut mgr) = self.guard_chia_task(run, Some(proj), now_epoch) {
                    mgr.chia
                        .bots
                        .mark_task_launch_failed(&task.id, &err, now_epoch);
                }
            }
        }
    }

    pub(crate) fn collect_active_run_summaries(
        &self,
        runs: &[TrackedAutonomousRun],
    ) -> Vec<crate::chia::ChiaActiveRunSummary> {
        let current_runner_id = self.runner.instance_id();
        let mut out = Vec::new();
        for run in runs {
            if run.runner_instance_id.is_empty() || run.runner_instance_id != current_runner_id {
                continue;
            }
            let Some(snap) = self.runner.snapshot(&run.session_id) else {
                continue;
            };
            if snap.turn_seq != run.expected_turn_seq {
                continue;
            }
            let status = match snap.status {
                SessionStatus::Running => "running",
                SessionStatus::AwaitingApproval => "awaiting_approval",
                _ => continue,
            };
            out.push(crate::chia::ChiaActiveRunSummary {
                project_id: run.project_id.clone(),
                project_name: run.project_name.clone(),
                session_id: run.session_id.clone(),
                action_kind: run.action_kind.clone(),
                summary: run.summary.clone(),
                status: status.to_string(),
                started_at_epoch: run.started_at_epoch,
            });
        }
        out
    }

    fn reconcile_single_tracked_run(
        &self,
        run: &TrackedAutonomousRun,
        current_runner_id: &str,
        now_epoch: u64,
        active_projects: &mut HashSet<String>,
    ) -> bool {
        if run.runner_instance_id.is_empty() || run.runner_instance_id != current_runner_id {
            let mut mgr = lock_or_recover(&self.resident_agent);
            let msg = if run.runner_instance_id.is_empty() {
                format!("{} の実行元識別子が未記録のため安全に中断確定しました", run.summary)
            } else {
                format!("{} は再起動により中断されました", run.summary)
            };
            Self::finalize_tracked_run(&mut mgr, run, "interrupted", &msg, true, now_epoch);
            return true;
        }
        match self.runner.snapshot_with_seq(&run.session_id) {
            Some(snap_seq) if snap_seq.snapshot.turn_seq != run.expected_turn_seq => {
                let mut mgr = lock_or_recover(&self.resident_agent);
                let msg = format!(
                    "{} が別ターンにより中断されました (expected seq={}, actual seq={})",
                    run.summary, run.expected_turn_seq, snap_seq.snapshot.turn_seq
                );
                Self::finalize_tracked_run(&mut mgr, run, "interrupted", &msg, true, now_epoch);
                true
            }
            Some(snap_seq) if snap_seq.snapshot.status == SessionStatus::Running => {
                active_projects.insert(run.project_id.clone());
                false
            }
            Some(snap_seq) if snap_seq.snapshot.status == SessionStatus::AwaitingApproval => false,
            Some(snap_seq) if snap_seq.snapshot.status == SessionStatus::Completed => {
                let snap = &snap_seq.snapshot;
                self.reconcile_direct_turn_spine(&run.session_id, snap, snap_seq.base_event_seq);
                let mut mgr = lock_or_recover(&self.resident_agent);
                let (outcome, msg, is_fail) = if let Some(err) = last_turn_failed_reason(&snap.events) {
                    ("failed", format!("{} 失敗: {err}", run.summary), true)
                } else {
                    let reply = extract_last_reply_summary(&snap.events);
                    let m = if reply.trim().is_empty() { run.summary.clone() } else { reply };
                    ("completed", m, false)
                };
                Self::finalize_tracked_run(&mut mgr, run, outcome, &msg, is_fail, now_epoch);
                true
            }
            Some(snap_seq) if snap_seq.snapshot.status == SessionStatus::Failed => {
                let snap = &snap_seq.snapshot;
                self.reconcile_direct_turn_spine(&run.session_id, snap, snap_seq.base_event_seq);
                let err = last_turn_failed_reason(&snap.events)
                    .unwrap_or_else(|| "ターン実行に失敗しました".to_string());
                let msg = format!("{} 失敗: {err}", run.summary);
                let mut mgr = lock_or_recover(&self.resident_agent);
                Self::finalize_tracked_run(&mut mgr, run, "failed", &msg, true, now_epoch);
                true
            }
            Some(_) | None => {
                let mut mgr = lock_or_recover(&self.resident_agent);
                let msg = format!("{} が中断されました", run.summary);
                Self::finalize_tracked_run(&mut mgr, run, "interrupted", &msg, true, now_epoch);
                true
            }
        }
    }

    pub(crate) fn reconcile_tracked_autonomous_runs(&self) {
        let now_epoch = crate::now_epoch_secs();
        let chiasma_home = self.chiasma_home_dir();
        let runs_snapshot = {
            let mgr = lock_or_recover(&self.resident_agent);
            mgr.tracked_autonomous_runs.clone()
        };
        if runs_snapshot.is_empty() {
            return;
        }
        let snapshot_keys: HashSet<String> = runs_snapshot.iter().map(|r| r.run_key.clone()).collect();
        let mut finalized_keys: HashSet<String> = HashSet::new();
        let mut active_projects = HashSet::new();
        let current_runner_id = self.runner.instance_id().to_string();
        for run in &runs_snapshot {
            if self.reconcile_single_tracked_run(run, &current_runner_id, now_epoch, &mut active_projects) {
                finalized_keys.insert(run.run_key.clone());
            }
        }
        let any_finalized = !finalized_keys.is_empty();
        #[cfg(test)]
        {
            let sync_opt = lock_or_recover(&self.resident_agent).test_reconcile_sync.clone();
            if let Some(sync) = sync_opt {
                sync.arrived.wait();
                sync.proceed.wait();
            }
        }
        let prev_in_flight = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            let prev = mgr.in_flight_projects.clone();
            let before_len = mgr.tracked_autonomous_runs.len();
            mgr.tracked_autonomous_runs
                .retain(|r| !finalized_keys.contains(&r.run_key));
            let runs_changed = mgr.tracked_autonomous_runs.len() != before_len;
            mgr.runtime.tracked_autonomous_runs = mgr.tracked_autonomous_runs.clone();
            for r in &mgr.tracked_autonomous_runs {
                if !snapshot_keys.contains(&r.run_key) {
                    active_projects.insert(r.project_id.clone());
                }
            }
            mgr.in_flight_projects = active_projects;
            if any_finalized || runs_changed {
                let _ = mgr.runtime.save(&chiasma_home);
                let _ = mgr.chia.save(&chiasma_home);
            }
            prev
        };
        let now_in_flight = lock_or_recover(&self.resident_agent).in_flight_projects.clone();
        if any_finalized || prev_in_flight != now_in_flight {
            self.emit_chia_activity_update("autonomous_run_reconciled");
        }
    }

    fn insert_recorded_history_key(keys: &mut Vec<String>, key: String) -> bool {
        if keys.iter().any(|k| k == &key) {
            return false;
        }
        keys.push(key);
        if keys.len() > 256 {
            let excess = keys.len() - 256;
            keys.drain(0..excess);
        }
        true
    }

    fn finalize_tracked_run(
        mgr: &mut ResidentAgentManager,
        run: &TrackedAutonomousRun,
        outcome_str: &str,
        summary: &str,
        is_failure: bool,
        now_epoch: u64,
    ) {
        if Self::insert_recorded_history_key(
            &mut mgr.chia.recorded_history_keys,
            run.run_key.clone(),
        ) {
            mgr.chia.push_history(
                now_epoch,
                "outcome",
                Some(&run.project_id),
                Some(&run.project_name),
                Some(&run.session_id),
                &run.action_kind,
                summary,
                "実ターンの実行結果",
                outcome_str,
            );
            if let Some(rt) = mgr.runtime.projects.get_mut(&run.project_id) {
                rt.last_outcome = outcome_str.to_string();
                rt.last_action_summary = Some(summary.to_string());
                if is_failure {
                    rt.last_error = Some(summary.to_string());
                } else {
                    rt.last_error = None;
                }
            }
        }
        let growth_key = if run.growth_key.is_empty() {
            run.run_key.as_str()
        } else {
            run.growth_key.as_str()
        };
        mgr.chia
            .growth
            .record_outcome_observation(growth_key, run.is_rework, is_failure);
        let human_prompts = mgr.chia.growth.metrics.human_prompt_count;
        let stalled = mgr.chia.growth.metrics.stalled_count;
        let tasks_snapshot = mgr.chia.bots.tasks.clone();
        mgr.chia
            .growth
            .update_metrics_from_observations(&tasks_snapshot, human_prompts, stalled, None);
    }

    fn tick_resident_agents_inner(&self, async_arc: Option<std::sync::Arc<Self>>) {
        self.reconcile_tracked_autonomous_runs();
        self.reconcile_and_dispatch_chia_bots();
        if let Some(bg_arc) = async_arc {
            {
                let mut mgr = lock_or_recover(&self.resident_agent);
                if mgr.coordinator_tick_active {
                    return;
                }
                mgr.coordinator_tick_active = true;
            }
            if std::thread::Builder::new()
                .name("chiasma-resident-coordinator".to_string())
                .spawn(move || {
                    bg_arc.tick_resident_agents_pipeline();
                    lock_or_recover(&bg_arc.resident_agent).coordinator_tick_active = false;
                })
                .is_err()
            {
                lock_or_recover(&self.resident_agent).coordinator_tick_active = false;
            }
        } else {
            self.tick_resident_agents_pipeline();
        }
    }

    fn tick_resident_agents_pipeline(&self) {
        let now_epoch = crate::now_epoch_secs();
        let chiasma_home = self.chiasma_home_dir();
        let all_projects = lock_or_recover(&self.project_registry).projects.clone();
        let real_harness_lessons = self.count_real_harness_lessons(&all_projects);
        let mut enabled_projects: Vec<(ProjectRecord, String)> = all_projects
            .iter()
            .filter(|p| !p.archived && p.resident_agent.enabled)
            .map(|p| {
                let sr = ProjectRegistryStore::storage_root_for_project(&chiasma_home, p);
                (p.clone(), sr)
            })
            .collect();
        let enabled_ids: HashSet<String> =
            enabled_projects.iter().map(|(p, _)| p.id.clone()).collect();
        let generation = {
            let mut mgr = lock_or_recover(&self.resident_agent);
            mgr.attention_by_project
                .retain(|pid, _| enabled_ids.contains(pid));
            mgr.pr_attention_by_project
                .retain(|pid, _| enabled_ids.contains(pid));
            enabled_projects.sort_by(|(a, _), (b, _)| {
                mgr.chia
                    .project_priority_order(&b.id)
                    .cmp(&mgr.chia.project_priority_order(&a.id))
            });
            if enabled_projects.is_empty() || mgr.runtime.global_paused {
                let runtime_projects = mgr.runtime.projects.clone();
                let attention_snapshot = mgr.attention_by_project.clone();
                let in_flight_snapshot = mgr.in_flight_projects.clone();
                let paused = mgr.runtime.global_paused;
                mgr.chia.evaluate_cross_project_with_lessons(
                    &all_projects,
                    &runtime_projects,
                    &attention_snapshot,
                    &in_flight_snapshot,
                    real_harness_lessons,
                    paused,
                    now_epoch,
                );
                let _ = mgr.chia.save(&chiasma_home);
                return;
            }
            mgr.chia_pause_generation
        };

        // Phase 1: Candidate collection only (no autonomous launches yet)
        let mut collected = HashSet::new();
        for (proj, storage_root) in &enabled_projects {
            let (prev_rt, prev_pr_att) = {
                let mut mgr = lock_or_recover(&self.resident_agent);
                let rt = mgr.runtime.projects.get(&proj.id).cloned().unwrap_or_default();
                if mgr.runtime.global_paused || mgr.chia_pause_generation != generation {
                    return;
                }
                if !chiasma_agent_core::cycle::due(
                    now_epoch,
                    rt.last_tick_epoch,
                    DEFAULT_TICK_INTERVAL_SECS,
                    rt.next_allowed_tick_epoch,
                ) {
                    continue;
                }
                if !mgr.collecting_projects.insert(proj.id.clone()) {
                    continue;
                }
                let pr_att = mgr
                    .pr_attention_by_project
                    .get(&proj.id)
                    .cloned()
                    .unwrap_or_default();
                (rt, pr_att)
            };
            if run_resident_project_tick_with_mode(
                self,
                proj,
                storage_root,
                &chiasma_home,
                now_epoch,
                &prev_rt,
                &prev_pr_att,
                Some(generation),
            ) {
                collected.insert(proj.id.clone());
            }
        }

        if collected.is_empty() {
            let should_retry_eval = {
                let mgr = lock_or_recover(&self.resident_agent);
                !mgr.runtime.global_paused
                    && mgr.chia.last_llm_error.as_ref().is_some_and(|err| {
                        err.source == "evaluation"
                            && !err.auth_required
                            && now_epoch.saturating_sub(err.occurred_at_epoch) >= 60
                    })
            };
            if should_retry_eval {
                let _ = self.evaluate_chia_with_llm(false);
            }
            return;
        }

        // Phase 2: Unified LLM decision (skips LLM if fingerprint unchanged)
        let _ = self.evaluate_chia_with_llm(false);

        // Phase 3 & 4: Re-verify permissions and execute in exact LLM-selected order
        execute_chia_planned_actions(self, &chiasma_home, now_epoch, generation, &collected);
        let runner = crate::chia_operations::RealChiaCommandRunner;
        execute_chia_operation_candidates_with_runner(
            self,
            &chiasma_home,
            now_epoch,
            generation,
            &collected,
            &runner,
            None,
        );
    }
}

pub(crate) type ChiaNewTaskLauncher<'a> =
    &'a dyn Fn(&ProjectRecord, &str, &str, Option<u64>, &str) -> Result<(), String>;

impl DesktopAppState {
    fn mutate_quick_sessions_in_storage(
        &self,
        storage_root: &str,
        mutator: impl FnOnce(&mut Vec<JsonValue>),
    ) {
        let io_guard = lock_or_recover(&self.state_io_lock);
        if let Ok(Some((_, mut root))) =
            self.read_workspace_state_for_repo_cached(&io_guard, storage_root)
        {
            if let JsonValue::Object(ref mut map) = root {
                if let Some(JsonValue::Array(ref mut quicks)) = map.get_mut("quickSessions") {
                    mutator(quicks);
                }
            }
            let ws_path_str = Self::state_file_path_for_repo(storage_root);
            let _ = atomic_write_string(Path::new(&ws_path_str), &root.to_json_string());
            self.invalidate_workspace_state_cache(storage_root);
        }
    }

    /// Creates a QuickSession in the project's workspace state and starts it via Chia delegation (or mock launcher).
    pub(crate) fn start_chia_new_task_session(
        &self,
        proj: &ProjectRecord,
        title: &str,
        issue_number: Option<u64>,
        evidence: &str,
        now_epoch: u64,
        launcher: Option<ChiaNewTaskLauncher<'_>>,
    ) -> Result<String, String> {
        let chiasma_home = self.chiasma_home_dir();
        let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj);
        let session_id = match issue_number {
            Some(n) => format!("chia-task-issue-{n}"),
            None => format!("chia-task-{now_epoch}"),
        };
        let agent = proj
            .default_agent
            .clone()
            .unwrap_or_else(|| "codex".to_string());
        let mut created_session = false;
        {
            let io_guard = lock_or_recover(&self.state_io_lock);
            let mut root = match self.read_workspace_state_for_repo_cached(&io_guard, &storage_root) {
                Ok(Some((_, v))) => v,
                _ => JsonValue::parse(Self::EMPTY_WORKSPACE_STATE)
                    .unwrap_or_else(|_| JsonValue::Object(BTreeMap::new())),
            };
            if let JsonValue::Object(ref mut map) = root {
                let quicks_entry = map
                    .entry("quickSessions".to_string())
                    .or_insert_with(|| JsonValue::Array(Vec::new()));
                if let JsonValue::Array(ref mut quicks) = quicks_entry {
                    let exists = quicks
                        .iter()
                        .any(|q| q.get("id").and_then(JsonValue::as_str) == Some(&session_id));
                    if !exists {
                        let mut sess = JsonObjectBuilder::new()
                            .str("id", &session_id)
                            .str("title", title)
                            .str("agent", &agent)
                            .str("status", "todo")
                            .num_u64("createdAtEpoch", now_epoch);
                        if let Some(n) = issue_number {
                            sess = sess.num_u64("linkedIssueNumber", n);
                        }
                        quicks.push(sess.build());
                        created_session = true;
                    }
                }
            }
            if created_session {
                let payload = root.to_json_string();
                let ws_path_str = Self::state_file_path_for_repo(&storage_root);
                let ws_path = Path::new(&ws_path_str);
                if let Some(parent) = ws_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                atomic_write_string(ws_path, &payload)
                    .map_err(|e| format!("新規タスクセッションの保存に失敗しました: {e}"))?;
                self.invalidate_workspace_state_cache(&storage_root);
            }
        }

        let launch_res = if let Some(custom_launcher) = launcher {
            custom_launcher(proj, &session_id, title, issue_number, evidence)
        } else {
            let objective = format!("{title}\n根拠: {evidence}");
            self.plan_and_delegate_chia_bots(
                crate::chia_bots::Activation::Automatic,
                proj,
                &session_id,
                &objective,
                "orchestrator",
                None,
                proj.primary_repo_path.as_deref(),
                0,
            )
            .map(|_| ())
        };

        if let Err(err) = launch_res {
            if created_session {
                self.mutate_quick_sessions_in_storage(&storage_root, |quicks| {
                    quicks.retain(|q| q.get("id").and_then(JsonValue::as_str) != Some(&session_id));
                });
            }
            return Err(err);
        }
        if created_session {
            self.mutate_quick_sessions_in_storage(&storage_root, |quicks| {
                for q in quicks.iter_mut() {
                    if q.get("id").and_then(JsonValue::as_str) == Some(&session_id) {
                        if let JsonValue::Object(ref mut qmap) = q {
                            qmap.insert("status".to_string(), JsonValue::Str("running".to_string()));
                        }
                    }
                }
            });
        }
        Ok(session_id)
    }
}

/// Executes collected `Auto` operation candidates after re-checking latest permissions, pause, and generation.
pub(crate) fn execute_chia_operation_candidates_with_runner(
    state: &DesktopAppState,
    chiasma_home: &Path,
    now_epoch: u64,
    generation: u64,
    collected: &HashSet<String>,
    runner: &dyn crate::chia_operations::ChiaCommandRunner,
    launcher: Option<ChiaNewTaskLauncher<'_>>,
) {
    use crate::chia_operations::{
        check_operation_gate, execute_issue_close_external, execute_pr_merge_external,
        execute_production_deploy_external, flight_key_for_operation, record_failed_deploy_attention,
        verify_production_deploy_command, ChiaAutoOperationCandidate, ChiaOperationStore,
    };
    use crate::projects::ChiaOperationKind;

    let candidates = {
        let mut mgr = lock_or_recover(&state.resident_agent);
        if mgr.runtime.global_paused || mgr.chia_pause_generation != generation {
            mgr.chia.operations.pending_auto_candidates.clear();
            return;
        }
        let all = std::mem::take(&mut mgr.chia.operations.pending_auto_candidates);
        all.into_iter()
            .filter(|c| collected.contains(c.project_id()))
            .collect::<Vec<_>>()
    };

    for cand in candidates {
        let Some(proj) = lock_or_recover(&state.project_registry)
            .find_by_id(cand.project_id())
            .cloned()
        else {
            continue;
        };
        let Some(ref primary) = proj.primary_repo_path else {
            continue;
        };
        match cand {
            ChiaAutoOperationCandidate::PrMerge {
                project_id,
                pr_number,
                head_sha,
                pr_autopilot_mode,
                ..
            } => {
                let target_id = format!("pr:{pr_number}");
                let fk = flight_key_for_operation(&project_id, ChiaOperationKind::PrMerge, &target_id);
                {
                    let mut mgr = lock_or_recover(&state.resident_agent);
                    if mgr.chia_pause_generation != generation
                        || check_operation_gate(&proj, ChiaOperationKind::PrMerge, mgr.runtime.global_paused, false).is_err()
                        || !mgr.chia.operations.try_reserve_in_flight(&fk)
                    {
                        continue;
                    }
                }
                let res = execute_pr_merge_external(
                    primary,
                    pr_number,
                    &head_sha,
                    Some(&pr_autopilot_mode),
                    runner,
                );
                let mut mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.operations.release_in_flight(&fk);
                match res {
                    Ok(s) => mgr.chia.operations.push_record(
                        now_epoch,
                        &proj.id,
                        &proj.name,
                        ChiaOperationKind::PrMerge,
                        &target_id,
                        "executed",
                        &format!("PR #{pr_number} をマージしました"),
                        s.merge_commit_sha.as_deref(),
                    ),
                    Err(e) => mgr.chia.operations.push_record(
                        now_epoch,
                        &proj.id,
                        &proj.name,
                        ChiaOperationKind::PrMerge,
                        &target_id,
                        "failed",
                        &e,
                        None,
                    ),
                }
                let _ = mgr.chia.save(chiasma_home);
            }
            ChiaAutoOperationCandidate::IssueClose {
                project_id,
                pr_number,
                issue_number,
                ..
            } => {
                let target_id = format!("issue:{issue_number}");
                let processed_key = ChiaOperationStore::post_merge_issue_key(&project_id, pr_number, issue_number);
                let fk = flight_key_for_operation(&project_id, ChiaOperationKind::IssueClose, &target_id);
                {
                    let mut mgr = lock_or_recover(&state.resident_agent);
                    if mgr.chia_pause_generation != generation
                        || mgr.chia.operations.processed_post_merge_keys.contains(&processed_key)
                        || check_operation_gate(&proj, ChiaOperationKind::IssueClose, mgr.runtime.global_paused, false).is_err()
                        || !mgr.chia.operations.try_reserve_in_flight(&fk)
                    {
                        continue;
                    }
                }
                let res = execute_issue_close_external(primary, pr_number, issue_number, true, runner);
                let mut mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.operations.release_in_flight(&fk);
                match res {
                    Ok(()) => {
                        mgr.chia.operations.processed_post_merge_keys.insert(processed_key);
                        mgr.chia.operations.push_record(
                            now_epoch,
                            &proj.id,
                            &proj.name,
                            ChiaOperationKind::IssueClose,
                            &target_id,
                            "executed",
                            &format!("PR #{pr_number} のマージ確認後に Issue #{issue_number} をクローズしました"),
                            None,
                        );
                    }
                    Err(e) => mgr.chia.operations.push_record(
                        now_epoch,
                        &proj.id,
                        &proj.name,
                        ChiaOperationKind::IssueClose,
                        &target_id,
                        "failed",
                        &e,
                        None,
                    ),
                }
                let _ = mgr.chia.save(chiasma_home);
            }
            ChiaAutoOperationCandidate::ProductionDeploy {
                project_id,
                pr_number,
                ..
            } => {
                let deploy_key = ChiaOperationStore::post_merge_deploy_key(&project_id, pr_number);
                let baseline_key = ChiaOperationStore::baseline_merged_pr_key(&project_id, pr_number);
                let fk = flight_key_for_operation(&project_id, ChiaOperationKind::ProductionDeploy, "deploy");
                let Ok(cmd) = verify_production_deploy_command(&proj) else {
                    continue;
                };
                {
                    let mut mgr = lock_or_recover(&state.resident_agent);
                    if mgr.chia_pause_generation != generation
                        || mgr.chia.operations.baseline_merged_pr_keys.contains(&baseline_key)
                        || mgr.chia.operations.processed_post_merge_keys.contains(&deploy_key)
                        || check_operation_gate(&proj, ChiaOperationKind::ProductionDeploy, mgr.runtime.global_paused, false).is_err()
                        || !mgr.chia.operations.try_reserve_in_flight(&fk)
                    {
                        continue;
                    }
                }
                let res = execute_production_deploy_external(primary, &cmd, runner);
                let mut mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.operations.release_in_flight(&fk);
                mgr.chia.operations.processed_post_merge_keys.insert(deploy_key);
                match res {
                    Ok(out) => mgr.chia.operations.push_record(
                        now_epoch,
                        &proj.id,
                        &proj.name,
                        ChiaOperationKind::ProductionDeploy,
                        "deploy",
                        "executed",
                        &format!("登録済み本番反映コマンドを実行しました: {cmd}"),
                        Some(out.trim()),
                    ),
                    Err(e) => {
                        record_failed_deploy_attention(&mut mgr.chia.operations, &proj, Some(pr_number), &e);
                        mgr.chia.operations.push_record(
                            now_epoch,
                            &proj.id,
                            &proj.name,
                            ChiaOperationKind::ProductionDeploy,
                            "deploy",
                            "failed",
                            &e,
                            None,
                        );
                    }
                }
                let _ = mgr.chia.save(chiasma_home);
            }
            ChiaAutoOperationCandidate::NewTask {
                project_id,
                issue_number,
                title,
                evidence,
                existing_dedup_keys,
            } => {
                let dedup_key = match issue_number {
                    Some(n) => format!("issue:{n}"),
                    None => format!("title:{}", title.trim().to_ascii_lowercase()),
                };
                let fk = flight_key_for_operation(&project_id, ChiaOperationKind::AutoStartNewTask, &dedup_key);
                {
                    let mut mgr = lock_or_recover(&state.resident_agent);
                    let active_count = mgr
                        .chia
                        .operations
                        .active_auto_starts
                        .get(&project_id)
                        .map_or(0, Vec::len);
                    let already = existing_dedup_keys.contains(&dedup_key)
                        || mgr
                            .chia
                            .operations
                            .active_auto_starts
                            .get(&project_id)
                            .is_some_and(|keys| keys.iter().any(|k| k == &dedup_key));
                    if mgr.chia_pause_generation != generation
                        || already
                        || mgr.chia.operations.auto_start_retry_blocked(&project_id, &dedup_key, now_epoch)
                        || active_count >= proj.resident_agent.max_concurrent_auto_starts as usize
                        || check_operation_gate(&proj, ChiaOperationKind::AutoStartNewTask, mgr.runtime.global_paused, false).is_err()
                        || !mgr.chia.operations.try_reserve_in_flight(&fk)
                    {
                        continue;
                    }
                }
                let res = state.start_chia_new_task_session(
                    &proj,
                    &title,
                    issue_number,
                    &evidence,
                    now_epoch,
                    launcher,
                );
                let mut mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.operations.release_in_flight(&fk);
                match res {
                    Ok(sid) => {
                        mgr.chia
                            .operations
                            .active_auto_starts
                            .entry(proj.id.clone())
                            .or_default()
                            .push(dedup_key.clone());
                        mgr.chia.operations.push_record(
                            now_epoch,
                            &proj.id,
                            &proj.name,
                            ChiaOperationKind::AutoStartNewTask,
                            &dedup_key,
                            "executed",
                            &format!("新規タスクに着手しました: {title}"),
                            Some(&sid),
                        );
                    }
                    Err(e) => {
                        mgr.chia.operations.push_record(
                            now_epoch,
                            &proj.id,
                            &proj.name,
                            ChiaOperationKind::AutoStartNewTask,
                            &dedup_key,
                            "failed",
                            &e,
                            None,
                        );
                        mgr.chia.push_history(
                            now_epoch,
                            "failed",
                            Some(&proj.id),
                            Some(&proj.name),
                            None,
                            "auto_start_new_task",
                            &format!("新規タスクの着手に失敗しました: {title}"),
                            &e,
                            "failed",
                        );
                    }
                }
                let _ = mgr.chia.save(chiasma_home);
            }
        }
    }
}

fn read_session_pr_autopilot_mode(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    session_id: Option<&str>,
) -> Option<String> {
    let sid = session_id?;
    let chiasma_home = state.chiasma_home_dir();
    let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj);
    let parsed = {
        let io_guard = lock_or_recover(&state.state_io_lock);
        match state.read_workspace_state_for_repo_cached(&io_guard, &storage_root) {
            Ok(Some((_, v))) => v,
            _ => return None,
        }
    };
    for s in collect_all_workspace_sessions(&parsed) {
        if s.get("id").and_then(JsonValue::as_str) == Some(sid) {
            if let Some(mode) = s.get("prAutopilotMode").and_then(JsonValue::as_str) {
                return Some(mode.to_string());
            }
            if let Some(mode) = s
                .get("prAutopilot")
                .and_then(|p| p.get("mode"))
                .and_then(JsonValue::as_str)
            {
                return Some(mode.to_string());
            }
        }
    }
    None
}

/// Approves and executes a pending Chia operation using lock-free external I/O and diff-only store updates.
pub(crate) fn approve_chia_operation_with_runner(
    state: &DesktopAppState,
    approval_id: &str,
    now_epoch: u64,
    runner: &dyn crate::chia_operations::ChiaCommandRunner,
    launcher: Option<ChiaNewTaskLauncher<'_>>,
) -> Result<crate::chia_operations::ChiaApprovalItem, String> {
    use crate::chia_operations::{
        apply_approval_execution_diff, check_operation_gate, compute_current_snapshot_fingerprint,
        execute_issue_close_external, execute_pr_merge_external,
        execute_production_deploy_external, flight_key_for_operation, validate_approval_snapshot,
        verify_production_deploy_command, ChiaApprovalStatus,
    };
    use crate::projects::ChiaOperationKind;

    let chiasma_home = state.chiasma_home_dir();
    let (pending, proj, flight_key) = {
        let mut mgr = lock_or_recover(&state.resident_agent);
        let item = mgr
            .chia
            .operations
            .approvals
            .iter()
            .find(|a| a.id == approval_id && a.status == ChiaApprovalStatus::Pending)
            .cloned()
            .ok_or_else(|| "対象の承認待ち項目が見つかりません".to_string())?;
        let proj = lock_or_recover(&state.project_registry)
            .find_by_id(&item.project_id)
            .cloned()
            .ok_or_else(|| "対象プロジェクトが見つかりません".to_string())?;
        check_operation_gate(&proj, item.operation, mgr.runtime.global_paused, true)?;
        let fk = flight_key_for_operation(&item.project_id, item.operation, &item.target_id);
        if !mgr.chia.operations.try_reserve_in_flight(&fk) {
            return Err("同じ対象の操作が既に実行中です".to_string());
        }
        (item, proj, fk)
    };

    let repo_dir = proj
        .primary_repo_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            lock_or_recover(&state.resident_agent)
                .chia
                .operations
                .release_in_flight(&flight_key);
            "対象プロジェクトのプライマリリポジトリが未設定です".to_string()
        })?
        .to_string();

    let current_fp = match compute_current_snapshot_fingerprint(&pending, &proj, &repo_dir, runner) {
        Ok(fp) => fp,
        Err(e) => {
            lock_or_recover(&state.resident_agent)
                .chia
                .operations
                .release_in_flight(&flight_key);
            return Err(e);
        }
    };

    if current_fp != pending.snapshot_fingerprint {
        let mut mgr = lock_or_recover(&state.resident_agent);
        mgr.chia.operations.release_in_flight(&flight_key);
        let err = validate_approval_snapshot(&mut mgr.chia.operations, approval_id, &current_fp, now_epoch)
            .err()
            .unwrap_or_else(|| "承認後に対象の内容が変更されたため承認を無効化しました".to_string());
        let _ = mgr.chia.save(&chiasma_home);
        return Err(err);
    }

    let outcome: Result<(String, Option<String>, Option<String>), String> = match pending.operation {
        ChiaOperationKind::PrMerge => {
            let pr_num = pending
                .pr_number
                .ok_or_else(|| "PR 番号が記録されていません".to_string())?;
            let expected_sha = pending
                .snapshot_fingerprint
                .rsplit(':')
                .next()
                .unwrap_or("");
            let pa_mode = read_session_pr_autopilot_mode(state, &proj, pending.session_id.as_deref());
            execute_pr_merge_external(
                &repo_dir,
                pr_num,
                expected_sha,
                pa_mode.as_deref(),
                runner,
            )
            .map(|s| (format!("PR #{pr_num} をマージしました"), s.merge_commit_sha, None))
        }
        ChiaOperationKind::IssueClose => {
            let pr_num = pending
                .pr_number
                .ok_or_else(|| "PR 番号が記録されていません".to_string())?;
            let issue_num = pending
                .issue_number
                .ok_or_else(|| "Issue 番号が記録されていません".to_string())?;
            execute_issue_close_external(&repo_dir, pr_num, issue_num, true, runner)
                .map(|()| (format!("Issue #{issue_num} をクローズしました"), None, None))
        }
        ChiaOperationKind::ProductionDeploy => match verify_production_deploy_command(&proj) {
            Ok(cmd) => execute_production_deploy_external(&repo_dir, &cmd, runner)
                .map(|out| ("本番反映コマンドを実行しました".to_string(), Some(out), None)),
            Err(e) => Err(e),
        },
        ChiaOperationKind::ProposeNewTask => Ok((
            format!("承認された新規タスク提案を確定しました: {}", pending.title),
            Some(pending.evidence.clone()),
            None,
        )),
        ChiaOperationKind::AutoStartNewTask => state
            .start_chia_new_task_session(
                &proj,
                &pending.title,
                pending.issue_number,
                &pending.evidence,
                now_epoch,
                launcher,
            )
            .map(|sid| {
                (
                    format!("承認された新規タスクに着手しました: {}", pending.title),
                    Some(sid.clone()),
                    Some(sid),
                )
            }),
    };

    let mut mgr = lock_or_recover(&state.resident_agent);
    mgr.chia.operations.release_in_flight(&flight_key);
    let res = apply_approval_execution_diff(&mut mgr.chia.operations, &proj, &pending, outcome, now_epoch);
    let _ = mgr.chia.save(&chiasma_home);
    res
}

/// Starts a proposed Chia task as an explicit user action, enforcing pause, enabled,
/// `autoStartNewTask` permission (Ask/Auto allowed, Deny blocked), dedup, and concurrency limits.
pub(crate) fn start_chia_proposal_with_launcher(
    state: &DesktopAppState,
    proposal_id: &str,
    now_epoch: u64,
    launcher: Option<ChiaNewTaskLauncher<'_>>,
) -> Result<crate::chia_operations::ChiaTaskProposal, String> {
    use crate::chia_operations::{check_operation_gate, flight_key_for_operation};
    use crate::projects::ChiaOperationKind;

    let chiasma_home = state.chiasma_home_dir();
    let proposal = {
        let mgr = lock_or_recover(&state.resident_agent);
        mgr.chia
            .operations
            .proposals
            .iter()
            .find(|p| p.id == proposal_id)
            .cloned()
    }
    .ok_or_else(|| "対象の提案が見つかりません".to_string())?;

    if proposal.status == "started" {
        return Err("この提案はすでに着手済みです".to_string());
    }
    if proposal.status == "dismissed" {
        return Err("見送られた提案は着手できません".to_string());
    }

    let proj = lock_or_recover(&state.project_registry)
        .find_by_id(&proposal.project_id)
        .cloned()
        .ok_or_else(|| "対象プロジェクトが見つかりません".to_string())?;

    let existing_dedup_keys = {
        let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, &proj);
        let parsed_opt = {
            let io_guard = lock_or_recover(&state.state_io_lock);
            state
                .read_workspace_state_for_repo_cached(&io_guard, &storage_root)
                .ok()
                .flatten()
                .map(|(_, parsed)| parsed)
        };
        match parsed_opt {
            Some(parsed) => reconcile_workspace_auto_starts_and_merged_baseline(state, &proj, &parsed),
            None => HashSet::new(),
        }
    };

    let fk = flight_key_for_operation(
        &proj.id,
        ChiaOperationKind::AutoStartNewTask,
        &proposal.dedup_key,
    );
    {
        let mut mgr = lock_or_recover(&state.resident_agent);
        check_operation_gate(
            &proj,
            ChiaOperationKind::AutoStartNewTask,
            mgr.runtime.global_paused,
            true,
        )?;
        if existing_dedup_keys.contains(&proposal.dedup_key)
            || mgr
                .chia
                .operations
                .active_auto_starts
                .get(&proj.id)
                .is_some_and(|keys| keys.iter().any(|k| k == &proposal.dedup_key))
        {
            return Err("同じタスクがすでに進行中または着手済みです".to_string());
        }
        let active_count = mgr
            .chia
            .operations
            .active_auto_starts
            .get(&proj.id)
            .map_or(0, Vec::len);
        if active_count >= proj.resident_agent.max_concurrent_auto_starts as usize {
            return Err(format!(
                "同時実行数の上限（{}件）に達しています",
                proj.resident_agent.max_concurrent_auto_starts
            ));
        }
        if !mgr.chia.operations.try_reserve_in_flight(&fk) {
            return Err("同じ提案が現在着手処理中です".to_string());
        }
    }

    let launch_res = state.start_chia_new_task_session(
        &proj,
        &proposal.title,
        proposal.issue_number,
        &proposal.evidence,
        now_epoch,
        launcher,
    );

    let mut mgr = lock_or_recover(&state.resident_agent);
    mgr.chia.operations.release_in_flight(&fk);
    match launch_res {
        Ok(sid) => {
            mgr.chia
                .operations
                .active_auto_starts
                .entry(proj.id.clone())
                .or_default()
                .push(proposal.dedup_key.clone());
            let updated = if let Some(p) = mgr
                .chia
                .operations
                .proposals
                .iter_mut()
                .find(|p| p.id == proposal_id)
            {
                p.status = "started".to_string();
                p.session_id = Some(sid.clone());
                p.clone()
            } else {
                proposal
            };
            mgr.chia.operations.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::AutoStartNewTask,
                &updated.dedup_key,
                "executed",
                &format!("提案タスクに着手しました: {}", updated.title),
                Some(&sid),
            );
            mgr.chia.push_history(
                now_epoch,
                "executed",
                Some(&proj.id),
                Some(&proj.name),
                Some(&sid),
                "auto_start_new_task",
                &format!("提案タスクに着手しました: {}", updated.title),
                &updated.evidence,
                "executed",
            );
            let _ = mgr.chia.save(&chiasma_home);
            Ok(updated)
        }
        Err(err) => {
            mgr.chia.operations.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::AutoStartNewTask,
                &proposal.dedup_key,
                "failed",
                &err,
                None,
            );
            mgr.chia.push_history(
                now_epoch,
                "failed",
                Some(&proj.id),
                Some(&proj.name),
                None,
                "auto_start_new_task",
                &format!("提案タスクの着手に失敗しました: {}", proposal.title),
                &err,
                "failed",
            );
            let _ = mgr.chia.save(&chiasma_home);
            Err(err)
        }
    }
}

/// Dismisses a proposed Chia task so it is not re-proposed on future patrols.
pub(crate) fn dismiss_chia_proposal(
    state: &DesktopAppState,
    proposal_id: &str,
    reason: &str,
    now_epoch: u64,
) -> Result<crate::chia_operations::ChiaTaskProposal, String> {
    use crate::projects::ChiaOperationKind;

    let chiasma_home = state.chiasma_home_dir();
    let mut mgr = lock_or_recover(&state.resident_agent);
    let updated = {
        let Some(p) = mgr
            .chia
            .operations
            .proposals
            .iter_mut()
            .find(|p| p.id == proposal_id)
        else {
            return Err("対象の提案が見つかりません".to_string());
        };
        if p.status == "started" {
            return Err("すでに着手済みの提案は見送れません".to_string());
        }
        p.status = "dismissed".to_string();
        p.clone()
    };
    let why = if reason.trim().is_empty() {
        "ユーザーが見送りを選択"
    } else {
        reason.trim()
    };
    mgr.chia.operations.push_record(
        now_epoch,
        &updated.project_id,
        &updated.project_name,
        ChiaOperationKind::ProposeNewTask,
        &updated.dedup_key,
        "rejected",
        &format!("提案を見送りました（{why}）: {}", updated.title),
        None,
    );
    mgr.chia.push_history(
        now_epoch,
        "skipped",
        Some(&updated.project_id),
        Some(&updated.project_name),
        None,
        "propose_new_task",
        &format!("提案を見送りました: {}", updated.title),
        why,
        "skipped",
    );
    mgr.chia.save(&chiasma_home)?;
    Ok(updated)
}

fn execute_chia_planned_actions(
    state: &DesktopAppState,
    chiasma_home: &Path,
    now_epoch: u64,
    generation: u64,
    collected: &HashSet<String>,
) {
    use chiasma_agent_core::cycle::{Cycle, Selected};
    use chiasma_agent_core::decision::Disposition;

    let (cycle, fingerprint, actions, evaluation) = {
        let mgr = lock_or_recover(&state.resident_agent);
        let Some(fingerprint) = mgr.chia.last_llm_fingerprint.clone() else {
            return;
        };
        let Some(cycle) = Cycle::begin(
            generation,
            mgr.chia.decision.state,
            !mgr.runtime.global_paused && generation == mgr.chia_pause_generation,
            mgr.chia.candidates.len(),
        ) else {
            return;
        };
        (
            cycle,
            fingerprint,
            mgr.chia.candidates.clone(),
            mgr.chia_evaluation_generation,
        )
    };

    // 別のプロジェクトが監視時刻を迎えても、前回の候補には起動権を与えない。
    let selected = actions
        .iter()
        .filter(|c| collected.contains(&c.project_id))
        .map(|candidate| Selected {
            key: (&candidate.project_id, &candidate.session_id),
            disposition: if candidate.executable_autonomously {
                Disposition::Run
            } else {
                Disposition::Suggest
            },
            action: SelectedAction {
                candidate,
                fingerprint: &fingerprint,
                evaluation,
            },
        });
    cycle.dispatch(
        selected,
        |action| refresh_chia_launch(state, chiasma_home, *action, generation, now_epoch),
        |action, (proj, storage_root)| {
            let permit = LaunchPermit {
                generation,
                now_epoch,
                selected: Some(action),
            };
            execute_planned_action(state, &proj, &storage_root, chiasma_home, permit);
        },
    );
}

fn refresh_chia_launch(
    state: &DesktopAppState,
    home: &Path,
    action: SelectedAction<'_>,
    generation: u64,
    now_epoch: u64,
) -> Option<chiasma_agent_core::cycle::Current<(ProjectRecord, String)>> {
    let cand = action.candidate;
    let required = match cand.action_kind {
        crate::chia::ChiaActionKind::AutoResume => ResidentPermission::AutoResume,
        crate::chia::ChiaActionKind::AutoFixPr if cand.pr_number.is_some() => ResidentPermission::AutoFix,
        _ => return None,
    };
    let storage = {
        let registry = lock_or_recover(&state.project_registry);
        let project = registry.find_by_id(&cand.project_id)?;
        ProjectRegistryStore::storage_root_for_project(home, project)
    };
    let current = confirm_execution_allowed(state, &cand.project_id, &storage, &cand.session_id, required)?;
    if ProjectRegistryStore::storage_root_for_project(home, &current) != storage {
        return None;
    }
    let permit = LaunchPermit {
        generation,
        now_epoch,
        selected: Some(action),
    };
    if !permit.current(state, &current) {
        return None;
    }
    let mgr = lock_or_recover(&state.resident_agent);
    Some(chiasma_agent_core::cycle::Current {
        generation: mgr.chia_pause_generation,
        paused: mgr.runtime.global_paused,
        permit: (current, storage),
    })
}

fn find_scan_target_for_session(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    session_id: &str,
    marker: Option<&LaunchMarker>,
) -> Option<SessionScanTarget> {
    let mut parsed = {
        let io_guard = lock_or_recover(&state.state_io_lock);
        state
            .read_workspace_state_for_repo_cached(&io_guard, storage_root)
            .ok()??
            .1
    };
    if let Some(staged) = marker {
        let session = find_session_in_workspace(&parsed, session_id)?.as_object()?;
        if !staged.matches(session) {
            return None;
        }
    }
    DesktopAppState::hydrate_session_logs_value(storage_root, &mut parsed, false);
    let scan = scan_project_workspace_state(proj, &parsed);
    scan.targets.into_iter().find(|t| t.session_id == session_id)
}

fn apply_outcome_samples_to_growth(
    growth: &mut crate::chia_growth::ChiaGrowthStore,
    samples: &[ResidentOutcomeSample],
) {
    for sample in samples {
        growth.record_outcome_observation(&sample.key, sample.is_rework, sample.is_failure);
    }
}

#[expect(clippy::too_many_arguments, reason = "LLM判断後の実行結果と成長サンプルを同一ロックで整合記録するため")]
fn record_planned_execution_outcome(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    chiasma_home: &Path,
    session_id: &str,
    action_kind: &str,
    summary: Option<&str>,
    outcome_samples: &[ResidentOutcomeSample],
    launched_run: Option<TrackedAutonomousRun>,
    finalized_outcomes: &[FinalizedOutcomeRecord],
    now_epoch: u64,
    is_error: bool,
) {
    let mut mgr = lock_or_recover(&state.resident_agent);
    apply_outcome_samples_to_growth(&mut mgr.chia.growth, outcome_samples);
    if is_error {
        let err_sample = ResidentOutcomeSample {
            key: format!("planned-exec-error:{}:{}:{}:{now_epoch}", proj.id, session_id, action_kind),
            is_rework: false,
            is_failure: true,
        };
        apply_outcome_samples_to_growth(&mut mgr.chia.growth, &[err_sample]);
    }
    let human_prompts = mgr.chia.growth.metrics.human_prompt_count;
    let stalled = mgr.chia.growth.metrics.stalled_count;
    let tasks_snapshot = mgr.chia.bots.tasks.clone();
    mgr.chia
        .growth
        .update_metrics_from_observations(&tasks_snapshot, human_prompts, stalled, None);

    if is_error {
        let err_text = summary.unwrap_or("自律実行に失敗しました");
        let rt = mgr.runtime.projects.entry(proj.id.clone()).or_default();
        rt.consecutive_failures += 1;
        rt.next_allowed_tick_epoch = now_epoch + backoff_secs(rt.consecutive_failures);
        rt.last_outcome = "error_backoff".to_string();
        rt.last_error = Some(err_text.to_string());
        if DesktopAppState::insert_recorded_history_key(
            &mut mgr.chia.recorded_history_keys,
            format!("launch-err:{}:{}:{}:{now_epoch}", proj.id, session_id, action_kind),
        ) {
            mgr.chia.push_history(
                now_epoch,
                "outcome",
                Some(&proj.id),
                Some(&proj.name),
                Some(session_id),
                action_kind,
                err_text,
                "自律実行起動エラー",
                "failed",
            );
        }
    } else {
        if let Some(run) = launched_run {
            let already = mgr
                .tracked_autonomous_runs
                .iter()
                .any(|r| r.run_key == run.run_key || r.session_id == run.session_id);
            if !already {
                mgr.in_flight_projects.insert(run.project_id.clone());
                mgr.tracked_autonomous_runs.push(run);
                mgr.runtime.tracked_autonomous_runs = mgr.tracked_autonomous_runs.clone();
            }
        }
        record_finalized_outcomes(&mut mgr, proj, finalized_outcomes, now_epoch);
        if let Some(sum) = summary {
            let rt = mgr.runtime.projects.entry(proj.id.clone()).or_default();
            rt.consecutive_failures = 0;
            rt.next_allowed_tick_epoch = 0;
            rt.last_outcome = "acted".to_string();
            rt.last_error = None;
            rt.last_action_summary = Some(sum.to_string());
        }
    }
    let _ = mgr.runtime.save(chiasma_home);
    let _ = mgr.chia.save(chiasma_home);
}

fn execute_planned_action(
    state: &DesktopAppState,
    proj: &ProjectRecord,
    storage_root: &str,
    chiasma_home: &Path,
    permit: LaunchPermit<'_>,
) {
    let Some(SelectedAction { candidate, .. }) = permit.selected else {
        return;
    };
    let session_id = &candidate.session_id;
    let now_epoch = permit.now_epoch;
    let Some(target) = find_scan_target_for_session(state, proj, storage_root, session_id, None) else {
        return;
    };
    if target.kind != candidate.kind
        || target.epic_id != candidate.epic_id
        || target.has_queued_turn
        || is_session_busy_in_app(state, session_id)
        || !permit.current(state, proj)
    {
        return;
    }
    let mut attention = Vec::new();
    let mut pr_attention = Vec::new();
    let mut tick = ProjectTickContext {
        permit,
        ..ProjectTickContext::default()
    };
    let today = utc_date_key(now_epoch);
    let result = match candidate.action_kind {
        crate::chia::ChiaActionKind::AutoResume if target.stop_reason == candidate.stop_reason => {
            process_target_session(
                state,
                proj,
                storage_root,
                &target,
                &today,
                now_epoch,
                false,
                false,
                &mut attention,
                &mut pr_attention,
                &mut tick,
            )
        }
        crate::chia::ChiaActionKind::AutoFixPr => {
            let (Some(primary), Some(pr_num)) = (&proj.primary_repo_path, candidate.pr_number) else {
                return;
            };
            let Some((_, url)) = target.open_prs.iter().find(|(n, _)| *n == pr_num) else {
                return;
            };
            sync_single_pr_for_target(
                state,
                proj,
                storage_root,
                primary,
                &target,
                pr_num,
                url.as_deref(),
                &today,
                now_epoch,
                false,
                &mut pr_attention,
                &mut tick,
            )
        }
        _ => return,
    };
    if result.is_err() {
        if !permit.current(state, proj) {
            return;
        }
        if !attention.is_empty() {
            lock_or_recover(&state.resident_agent)
                .attention_by_project
                .entry(proj.id.clone())
                .or_default()
                .extend(attention);
        }
    }
    tick.record_action(state, proj, chiasma_home, result.err().as_deref());
}

impl ProjectTickContext<'_> {
    fn record_action(self, state: &DesktopAppState, proj: &ProjectRecord, home: &Path, error: Option<&str>) {
        let Some(action) = self.permit.selected else {
            return;
        };
        if error.is_none()
            && self.action_summary.is_none()
            && self.outcome_samples.is_empty()
            && self.launched_run.is_none()
            && self.finalized_outcomes.is_empty()
        {
            return;
        }
        record_planned_execution_outcome(
            state,
            proj,
            home,
            &action.candidate.session_id,
            action.candidate.action_kind.as_str(),
            error.or(self.action_summary.as_deref()),
            &self.outcome_samples,
            self.launched_run,
            &self.finalized_outcomes,
            self.permit.now_epoch,
            error.is_some(),
        );
    }
}

fn provider_display_label(provider: &str) -> &str {
    match provider {
        "claude_code" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => other,
    }
}

fn build_chia_llm_error_info(
    err: crate::cli_llm::CliLlmError,
    provider: &str,
    account_id: &str,
    model_id: &str,
    occurred_at_epoch: u64,
) -> crate::chia::ChiaLlmErrorInfo {
    use crate::cli_llm::{CliLlmError, ExitFailureKind};
    let provider_label = provider_display_label(provider).to_string();
    let (kind_label, reason, recovery_action) = match err {
        CliLlmError::ExitFailure(ExitFailureKind::OAuthExpired) => (
            "OAuth 期限切れ",
            format!("{provider_label} の OAuth トークンが期限切れのため Chia の LLM 判断を実行できません (model={model_id})"),
            format!("設定の「アカウント別ログイン」から {provider_label} に再ログインしてください"),
        ),
        CliLlmError::ExitFailure(ExitFailureKind::NotLoggedIn) => (
            "未ログイン",
            format!("{provider_label} にログインしていないため Chia の LLM 判断を実行できません (model={model_id})"),
            format!("設定の「アカウント別ログイン」から {provider_label} にログインしてください"),
        ),
        CliLlmError::ExitFailure(ExitFailureKind::RateLimited) => (
            "利用制限・クォータ超過",
            format!("{provider_label} の利用制限に達したため Chia の LLM 判断を一時保留しています (model={model_id})"),
            "時間をおいて「再試行」するか、Chia 設定で使用モデル・プロバイダーを切り替えてください".to_string(),
        ),
        CliLlmError::ExitFailure(ExitFailureKind::InvalidModel) => (
            "モデル指定エラー",
            format!("{provider_label} でモデル `{model_id}` を利用できないため Chia の LLM 判断を実行できません"),
            "Chia 設定または統括モデル設定で有効なモデルを選択してください".to_string(),
        ),
        CliLlmError::UnavailableToolchain => (
            "CLI 未検出",
            format!("{provider_label} CLI が見つからないか利用できないため Chia の LLM 判断を実行できません"),
            format!("{provider_label} CLI をインストールするか、Chia 設定で別のプロバイダーを選択してください"),
        ),
        CliLlmError::Timeout => (
            "推論タイムアウト",
            format!("{provider_label} の応答がタイムアウトしたため Chia の LLM 判断を保留しました (model={model_id})"),
            "ネットワークやプロバイダー状態を確認して「再評価」するか、Chia 設定でより軽量なモデル・effort または別プロバイダーへ切り替えてください".to_string(),
        ),
        CliLlmError::Cancelled => (
            "キャンセル済み",
            format!("{provider_label} の推論がキャンセルされました (model={model_id})"),
            String::new(),
        ),
        CliLlmError::SpawnFailed
        | CliLlmError::EmptyOutput
        | CliLlmError::MissingCwd
        | CliLlmError::ExitFailure(ExitFailureKind::Other) => (
            "CLI 推論エラー",
            format!("{provider_label} の CLI 推論に失敗しました ({}) (model={model_id})", err.code()),
            "プロバイダー状態または Chia 設定を確認して「再試行」してください".to_string(),
        ),
    };
    crate::chia::ChiaLlmErrorInfo {
        code: err.code().to_string(),
        kind_label: kind_label.to_string(),
        provider: provider.to_string(),
        provider_label,
        account_id: account_id.to_string(),
        model_id: model_id.to_string(),
        reason,
        recovery_action,
        auth_required: err.is_auth_required(),
        occurred_at_epoch,
        source: String::new(),
        target_project_id: None,
        target_project_name: None,
        target_session_id: None,
        target_title: None,
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    pub(super) mod planned_launch;
    use super::*;
    use crate::projects::{ProjectRecord, ResidentAgentConfig, ResidentPermission};
    use crate::server::LocalBridgeServer;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn make_temp_dir(prefix: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn resident_relaunch_keeps_session_model_and_falls_back_to_same_provider_worker_role() {
        let worker = |agent: &str| crate::subagents::RoleSelection {
            agent: agent.to_string(),
            model: "gpt-6.2-sol".to_string(),
            effort: "xhigh".to_string(),
        };
        assert_eq!(
            pick_resident_model_variant(Some("claude-opus-5-5@high"), "claude_code", Some(worker("claude_code"))),
            Some("claude-opus-5-5@high".to_string())
        );
        assert_eq!(
            pick_resident_model_variant(None, "codex", Some(worker("codex"))),
            Some("gpt-6.2-sol@xhigh".to_string())
        );
        assert_eq!(pick_resident_model_variant(None, "claude_code", Some(worker("codex"))), None);
        assert_eq!(pick_resident_model_variant(None, "codex", None), None);
    }

    #[test]
    fn chia_discard_old_dispatch_and_runner_notifications_after_resume() {
        let root = make_temp_dir("chia-stale-dispatch");
        let state = DesktopAppState::with_workspace_override(&root.to_string_lossy(), true);
        let pid = state.active_project_id();
        let project = {
            let mut reg = lock_or_recover(&state.project_registry);
            let project = reg.find_by_id_mut(&pid).expect("プロジェクト");
            project.resident_agent.enabled = true;
            project.resident_agent.permission = ResidentPermission::Observe;
            project.clone()
        };
        let mut mgr = lock_or_recover(&state.resident_agent);
        let tasks = mgr
            .chia
            .bots
            .auto_delegate(&project, "s", "調査", "direct", None, None, 0, 1)
            .expect("委任");
        let task = &tasks[0];
        let queued = ChiaTaskTurn::capture(&mgr, task.clone()).expect("起動前");
        mgr.set_global_paused(true);
        mgr.set_global_paused(false);
        drop(mgr);
        let stale_failure = JsonObjectBuilder::new()
            .str("taskId", &task.id)
            .bool_val("success", false)
            .build_string();
        let response = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/complete",
            &stale_failure,
        );
        let response = JsonValue::parse(&response).expect("完了通知への応答");
        assert_eq!(
            response.get("status").and_then(JsonValue::as_str),
            Some("error")
        );
        assert!(state.chia_launch_target(&queued, 1).is_none());
        state.record_chia_launch(&queued, &project, Err("古い起動失敗".to_string()), 1);
        let mut mgr = lock_or_recover(&state.resident_agent);
        assert_eq!(mgr.chia.bots.tasks[0], *task);
        assert!(mgr
            .chia
            .bots
            .mark_task_launched(&task.id, "sid", 123, "wt", "main", 1, 1));
        let active = ChiaTaskTurn::capture(&mgr, mgr.chia.bots.tasks[0].clone()).expect("実行中");
        mgr.chia
            .bots
            .control_bot(&task.bot_id, "pause", 1)
            .expect("停止");
        mgr.chia
            .bots
            .control_bot(&task.bot_id, "resume", 1)
            .expect("再開");
        assert!(mgr
            .chia
            .bots
            .mark_task_launched(&task.id, "sid", 123, "wt", "main", 1, 1));
        let fresh = ChiaTaskTurn::capture(&mgr, mgr.chia.bots.tasks[0].clone()).expect("再起動後");
        drop(mgr);
        state.sync_chia_task_status(&active, true, 1);
        state.reconcile_chia_task(&active, 1);
        assert!(fresh.current(&lock_or_recover(&state.resident_agent)));
        lock_or_recover(&state.project_registry)
            .find_by_id_mut(&pid)
            .expect("プロジェクト")
            .resident_agent
            .enabled = false;
        state.sync_chia_task_status(&fresh, true, 2);
        let rejected = lock_or_recover(&state.resident_agent).chia.bots.tasks[0].clone();
        assert_eq!(rejected.status, "failed");
        assert_eq!(rejected.retry_count, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_legacy_project_json_migrates_to_resident_disabled() {
        let legacy_json = JsonValue::parse(
            r##"{
                "id": "legacy-proj",
                "spaceId": "work",
                "name": "Legacy",
                "accentColor": "#60a5fa",
                "primaryRepoPath": null,
                "linkedRepoPaths": [],
                "instructions": "",
                "knowledge": [],
                "pinned": false,
                "archived": false,
                "lastOpenedAtEpoch": 100
            }"##,
        )
        .expect("valid json");
        let rec = ProjectRecord::from_json_value(&legacy_json).expect("project record");
        assert!(!rec.resident_agent.enabled);
        assert_eq!(rec.resident_agent.permission, ResidentPermission::Observe);
        assert!(!rec.resident_agent.auto_worktree_reclaim);
    }

    #[test]
    fn test_disabled_project_is_never_evaluated() {
        let root = make_temp_dir("chiasma-resident-disabled");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"q-1","title":"Q1","agent":"codex","status":"needs_decision","stopReason":"disconnected","linkedPrs":[{"number":42,"state":"OPEN"}]}]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        state.tick_resident_agents();

        let status_raw = LocalBridgeServer::route_request(&state, "GET", "/api/resident/status", "");
        let status = JsonValue::parse(&status_raw).expect("status json");
        let projects = status.get("projects").and_then(JsonValue::as_array).expect("projects");
        assert!(!projects.is_empty());
        assert_eq!(projects[0].get("enabled").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(projects[0].get("lastOutcome").and_then(JsonValue::as_str), Some("disabled"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_idle_project_without_targets_sets_idle_no_targets() {
        let root = make_temp_dir("chiasma-resident-idle");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"q-done","title":"Done","agent":"codex","status":"done"}]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let active_id = state.active_project_id();
        let update_body = format!(
            r#"{{"id":"{}","residentAgent":{{"enabled":true,"permission":"observe"}}}}"#,
            active_id
        );
        let _ = LocalBridgeServer::route_request(&state, "POST", "/api/projects/update", &update_body);
        state.tick_resident_agents();

        let status_raw = LocalBridgeServer::route_request(&state, "GET", "/api/resident/status", "");
        let status = JsonValue::parse(&status_raw).expect("status json");
        let projects = status.get("projects").and_then(JsonValue::as_array).expect("projects");
        let target = projects
            .iter()
            .find(|p| p.get("projectId").and_then(JsonValue::as_str) == Some(active_id.as_str()))
            .expect("active proj");
        assert_eq!(target.get("lastOutcome").and_then(JsonValue::as_str), Some("idle_no_targets"));
        assert_eq!(target.get("watchedPrCount").and_then(JsonValue::as_u64), Some(0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_multi_project_isolation_and_attention_aggregation() {
        let root = make_temp_dir("chiasma-resident-multi");
        let repo_a = root.join("repo-a");
        let repo_b = root.join("repo-b");
        fs::create_dir_all(repo_a.join(".chiasma")).expect("mkdir a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("mkdir b");
        fs::write(
            repo_a.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"qa-1","title":"Task A","agent":"codex","status":"needs_decision","stopReason":"auth_required"}]}"#,
        )
        .expect("write a");
        fs::write(
            repo_b.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"qb-1","title":"Task B","agent":"claude_code","status":"needs_decision","stopReason":"approval_wait"}]}"#,
        )
        .expect("write b");

        let state = DesktopAppState::with_workspace_override(&repo_a.to_string_lossy(), true);
        let proj_a_id = state.active_project_id();
        let proj_b_id = {
            let chiasma_home = state.chiasma_home_dir();
            let mut reg = lock_or_recover(&state.project_registry);
            let id = reg.ensure_project_for_repo(&repo_b.to_string_lossy());
            if let Some(pa) = reg.find_by_id_mut(&proj_a_id) {
                pa.resident_agent = ResidentAgentConfig {
                    enabled: true,
                    permission: ResidentPermission::Observe,
                    auto_worktree_reclaim: false,
                    ..Default::default()
                };
            }
            if let Some(pb) = reg.find_by_id_mut(&id) {
                pb.resident_agent = ResidentAgentConfig {
                    enabled: true,
                    permission: ResidentPermission::Observe,
                    auto_worktree_reclaim: false,
                    ..Default::default()
                };
            }
            reg.save(&chiasma_home).expect("save reg");
            id
        };
        assert_ne!(proj_a_id, proj_b_id);
        state.tick_resident_agents();

        let att_raw = LocalBridgeServer::route_request(&state, "GET", "/api/resident/attention", "");
        let att = JsonValue::parse(&att_raw).expect("att json");
        let items = att.get("items").and_then(JsonValue::as_array).expect("items");
        assert_eq!(items.len(), 2);
        let has_a = items.iter().any(|i| i.get("id").and_then(JsonValue::as_str) == Some("qa-1"));
        let has_b = items.iter().any(|i| i.get("id").and_then(JsonValue::as_str) == Some("qb-1"));
        assert!(has_a && has_b, "both inactive and active project attention items must be collected");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restart_preserves_pause_and_prevents_duplicate_resume() {
        let root = make_temp_dir("chiasma-resident-restart");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let today = utc_date_key(crate::now_epoch_secs());
        let ws = format!(
            r#"{{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{{"id":"q-dup","title":"Dup","agent":"codex","status":"needs_decision","stopReason":"disconnected","autoResumeState":{{"dateKey":"{}","countToday":1,"lastStopReason":"disconnected","escalatedToHuman":true}}}}]}}"#,
            today
        );
        fs::write(repo.join(".chiasma/workspace-state.json"), ws).expect("write state");

        let state1 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state1.chiasma_home_dir();
        let pause_resp = LocalBridgeServer::route_request(&state1, "POST", "/api/resident/pause", r#"{"paused":true}"#);
        assert!(pause_resp.contains(r#""paused":true"#));
        drop(state1);

        let loaded_rt = ResidentRuntimeStore::load(&chiasma_home);
        assert!(loaded_rt.global_paused);

        let proj = ProjectRecord {
            id: "p1".to_string(),
            space_id: "work".to_string(),
            name: "P1".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(repo.to_string_lossy().to_string()),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
            knowledge: Vec::new(),
            default_agent: None,
            default_model: None,
            default_approval_mode: None,
            pinned: false,
            archived: false,
            archived_at_epoch: None,
            last_opened_at_epoch: 0,
            active_epic_count: 0,
            active_session_count: 1,
            archived_item_count: 0,
            resident_agent: ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoResume,
                auto_worktree_reclaim: false,
                ..Default::default()
            },
        };
        let state2 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let (rt2, attention, _) = evaluate_single_project(
            &state2,
            &proj,
            &repo.to_string_lossy(),
            crate::now_epoch_secs(),
            &ResidentProjectPersisted::default(),
            &[],
        );
        assert_eq!(rt2.last_outcome, "ok");
        assert_eq!(attention.len(), 1);
        assert_eq!(attention[0].session_id, "q-dup");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_backoff_secs_scales_and_caps() {
        assert_eq!(backoff_secs(1), 30);
        assert_eq!(backoff_secs(2), 60);
        assert_eq!(backoff_secs(3), 120);
        assert_eq!(backoff_secs(10), MAX_BACKOFF_SECS);
    }

    #[test]
    fn test_manual_stop_approval_wait_and_cooldown_are_protected() {
        let root = make_temp_dir("chiasma-resident-protections");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-manual","title":"Manual","agent":"codex","status":"needs_decision","stopReason":"disconnected","manuallyStopped":true},
                {"id":"q-approval","title":"Approval","agent":"codex","status":"needs_decision","stopReason":"disconnected","pendingApproval":{"id":"a1","resolved":false}},
                {"id":"q-cooldown","title":"Cooldown","agent":"claude_code","status":"needs_decision","stopReason":"rate_limit"}
            ]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let now = crate::now_epoch_secs();
        {
            let mut cooldowns = lock_or_recover(&state.model_cooldowns);
            cooldowns.insert(
                "claude_code:default".to_string(),
                crate::ModelCooldownEntry {
                    key: "claude_code:default".to_string(),
                    agent: "claude_code".to_string(),
                    model: String::new(),
                    until_epoch: now + 600,
                    reason: "rate_limit".to_string(),
                    model_scoped: false,
                    account_id: "default".to_string(),
                },
            );
        }

        let proj = ProjectRecord {
            id: "p-prot".to_string(),
            space_id: "work".to_string(),
            name: "Prot".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(repo.to_string_lossy().to_string()),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
            knowledge: Vec::new(),
            default_agent: None,
            default_model: None,
            default_approval_mode: None,
            pinned: false,
            archived: false,
            archived_at_epoch: None,
            last_opened_at_epoch: 0,
            active_epic_count: 0,
            active_session_count: 3,
            archived_item_count: 0,
            resident_agent: ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoResume,
                auto_worktree_reclaim: false,
                ..Default::default()
            },
        };
        let (rt, _, _) = evaluate_single_project(
            &state,
            &proj,
            &repo.to_string_lossy(),
            now,
            &ResidentProjectPersisted::default(),
            &[],
        );
        // いずれも保護されて自動再開が起動しない（last_action_summary が None）
        assert_eq!(rt.last_outcome, "ok");
        assert!(rt.last_action_summary.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_pr_autopilot_mode_watch_off_unset_and_observe_immutability() {
        let root = make_temp_dir("chiasma-resident-pr-immutability");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-unset","title":"Unset","agent":"codex","status":"needs_decision","worktreeMode":"worktree","worktreePath":"/tmp/wt","worktreeBranch":"feat/a","linkedPrs":[{"number":1,"state":"OPEN"}]},
                {"id":"q-watch","title":"Watch","agent":"codex","status":"needs_decision","worktreeMode":"worktree","worktreePath":"/tmp/wt","worktreeBranch":"feat/b","linkedPrs":[{"number":2,"state":"OPEN"}],"prAutopilot":{"mode":"watch","state":{"status":"監視中"}}},
                {"id":"q-off","title":"Off","agent":"codex","status":"needs_decision","worktreeMode":"worktree","worktreePath":"/tmp/wt","worktreeBranch":"feat/c","linkedPrs":[{"number":3,"state":"OPEN"}],"prAutopilot":{"mode":"off","state":{"status":"オフ"}}}
            ]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let next_pa = PrAutopilotStateDoc {
            status: "書き換えテスト".to_string(),
            ..Default::default()
        };
        let _ = patch_pr_autopilot_state(&state, &repo.to_string_lossy(), "q-unset", &next_pa);
        let _ = patch_pr_autopilot_state(&state, &repo.to_string_lossy(), "q-watch", &next_pa);
        let _ = patch_pr_autopilot_state(&state, &repo.to_string_lossy(), "q-off", &next_pa);

        let after_raw = fs::read_to_string(repo.join(".chiasma/workspace-state.json")).expect("read");
        let after = JsonValue::parse(&after_raw).expect("parse");
        let quicks = after.get("quickSessions").and_then(JsonValue::as_array).expect("quicks");
        assert!(quicks[0].get("prAutopilot").is_none(), "unset prAutopilot must not be created");
        assert_eq!(
            quicks[1].get("prAutopilot").and_then(|p| p.get("mode")).and_then(JsonValue::as_str),
            Some("watch")
        );
        assert_eq!(
            quicks[1].get("prAutopilot").and_then(|p| p.get("state")).and_then(|s| s.get("status")).and_then(JsonValue::as_str),
            Some("監視中")
        );
        assert_eq!(
            quicks[2].get("prAutopilot").and_then(|p| p.get("state")).and_then(|s| s.get("status")).and_then(JsonValue::as_str),
            Some("オフ")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_confirm_execution_allowed_blocks_mid_watch_pause_disable_and_states() {
        let root = make_temp_dir("chiasma-resident-recheck");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-ok","title":"OK","agent":"codex","status":"in_progress","worktreeMode":"worktree","worktreePath":"/tmp/wt","worktreeBranch":"feat/ok","prAutopilot":{"mode":"auto_fix","state":{}}},
                {"id":"q-reply","title":"Reply","agent":"codex","status":"needs_decision","stopReason":"needs_input","worktreeMode":"worktree","worktreePath":"/tmp/wt","worktreeBranch":"feat/r","prAutopilot":{"mode":"auto_fix","state":{}}},
                {"id":"q-done","title":"Done","agent":"codex","status":"done","worktreeMode":"worktree","worktreePath":"/tmp/wt","worktreeBranch":"feat/d","prAutopilot":{"mode":"auto_fix","state":{}}}
            ]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoFix,
                auto_worktree_reclaim: false,
                ..Default::default()
            };
        }

        // 許可状態なら q-ok のみ通過し、返答待ち(q-reply)・完了済み(q-done)は拒否される
        assert!(confirm_execution_allowed(&state, &pid, &repo.to_string_lossy(), "q-ok", ResidentPermission::AutoFix).is_some());
        assert!(confirm_execution_allowed(&state, &pid, &repo.to_string_lossy(), "q-reply", ResidentPermission::AutoFix).is_none());
        assert!(confirm_execution_allowed(&state, &pid, &repo.to_string_lossy(), "q-done", ResidentPermission::AutoFix).is_none());

        // 監視途中の停止(global_paused = true)でブロック
        lock_or_recover(&state.resident_agent).runtime.global_paused = true;
        assert!(confirm_execution_allowed(&state, &pid, &repo.to_string_lossy(), "q-ok", ResidentPermission::AutoFix).is_none());
        lock_or_recover(&state.resident_agent).runtime.global_paused = false;

        // 監視途中の権限引き下げ(Observe)で AutoFix がブロック
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.find_by_id_mut(&pid).expect("proj").resident_agent.permission = ResidentPermission::Observe;
        }
        assert!(confirm_execution_allowed(&state, &pid, &repo.to_string_lossy(), "q-ok", ResidentPermission::AutoFix).is_none());

        // 監視途中のプロジェクト無効化(enabled = false)でブロック
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent.permission = ResidentPermission::AutoFix;
            p.resident_agent.enabled = false;
        }
        assert!(confirm_execution_allowed(&state, &pid, &repo.to_string_lossy(), "q-ok", ResidentPermission::AutoFix).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_real_saved_format_external_logs_and_manual_stop_classification() {
        let root = make_temp_dir("chiasma-resident-real-format");
        let repo = root.join("repo");
        let ext_log_path = DesktopAppState::session_logs_file_path(&repo.to_string_lossy(), "q-ext-rate");
        fs::create_dir_all(ext_log_path.parent().expect("parent")).expect("mkdir logs");
        fs::write(
            &ext_log_path,
            r#"[{"id":"l1","role":"assistant","eventKind":"turn_failed","isError":true,"content":"API error: 429 rate limit exceeded"}]"#,
        )
        .expect("write external log");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[{"id":"ep1","name":"E1","items":[
                {"id":"ep-disc","title":"Disc","assignedAgent":"claude_code","stage":"in_progress","health":"needs_decision","finalStatus":"disconnected","stateSummary":"接続を確認中"},
                {"id":"ep-manual","title":"Manual","assignedAgent":"antigravity","stage":"in_progress","health":"ready_for_review","stateSummary":"実行停止 — 再開または指示待ち","pulseDigest":{"blockerReason":"手動停止済み"}}
            ]}],"quickSessions":[
                {"id":"q-ext-rate","title":"Rate","agent":"codex","status":"needs_decision","externalizedLogCount":1,"logsLoaded":false,"sessionLogs":[]}
            ]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let io_guard = lock_or_recover(&state.state_io_lock);
        let (_, mut parsed) = state
            .read_workspace_state_for_repo_cached(&io_guard, &repo.to_string_lossy())
            .expect("read")
            .expect("some");
        drop(io_guard);
        DesktopAppState::hydrate_session_logs_value(&repo.to_string_lossy(), &mut parsed, false);

        let proj = ProjectRecord {
            id: "p1".to_string(),
            space_id: "work".to_string(),
            name: "P1".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(repo.to_string_lossy().to_string()),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
            knowledge: Vec::new(),
            default_agent: None,
            default_model: None,
            default_approval_mode: None,
            pinned: false,
            archived: false,
            archived_at_epoch: None,
            last_opened_at_epoch: 0,
            active_epic_count: 1,
            active_session_count: 1,
            archived_item_count: 0,
            resident_agent: ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoResume,
                auto_worktree_reclaim: false,
                ..Default::default()
            },
        };
        let scan = scan_project_workspace_state(&proj, &parsed);
        let ep_disc = scan.targets.iter().find(|t| t.session_id == "ep-disc").expect("ep-disc");
        let ep_manual = scan.targets.iter().find(|t| t.session_id == "ep-manual").expect("ep-manual");
        let q_rate = scan.targets.iter().find(|t| t.session_id == "q-ext-rate").expect("q-ext-rate");

        assert_eq!(ep_disc.stop_reason, "disconnected");
        assert_eq!(ep_manual.stop_reason, "stopped");
        assert!(ep_manual.manually_stopped);
        assert_eq!(q_rate.stop_reason, "rate_limit");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_unavailable_cli_escalates_to_attention_without_pseudo_success() {
        let root = make_temp_dir("chiasma-resident-no-cli");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-nocli","title":"NoCLI","agent":"claude_code","status":"needs_decision","finalStatus":"disconnected","worktreeMode":"current_branch"}
            ]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            for tc in tcs.iter_mut() {
                tc.available = false;
                tc.binary_path = None;
            }
        }
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoResume,
                auto_worktree_reclaim: false,
                ..Default::default()
            };
        }
        let proj = lock_or_recover(&state.project_registry)
            .find_by_id(&pid)
            .expect("proj")
            .clone();
        let (rt, attention, _) = evaluate_single_project(
            &state,
            &proj,
            &repo.to_string_lossy(),
            crate::now_epoch_secs(),
            &ResidentProjectPersisted::default(),
            &[],
        );
        assert_eq!(rt.last_outcome, "error_backoff");
        assert!(attention.iter().any(|a| a.session_id == "q-nocli" && a.stop_reason == "cli_error"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_background_spine_isolation_across_projects_and_providers() {
        let root = make_temp_dir("chiasma-resident-spine-iso");
        let repo_a = root.join("repo-a");
        let repo_b = root.join("repo-b");
        fs::create_dir_all(repo_a.join(".chiasma")).expect("mkdir a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("mkdir b");

        // repo_a（非アクティブ側）の ContextSpine に EpicSharedBoard と TurnDigest を保存
        let mut spine_a = crate::ContextSpineStore::load_from_repo(&repo_a.to_string_lossy());
        let mut board_a = agent_kanban_core::context_spine::EpicSharedBoardRecord::new("ep-a", "", "");
        board_a.upsert("intent", "k1", "A-only-intent", "", "s-a");
        spine_a.epics.insert("ep-a".to_string(), board_a);
        let mut ledger_a = agent_kanban_core::context_spine::SessionContextLedger::new();
        ledger_a.append_digest("codex", "", "turn", "A intent", "A digest", Vec::new(), "completed");
        spine_a.sessions.insert("s-a".to_string(), ledger_a);
        spine_a.save_to_repo(&repo_a.to_string_lossy()).expect("save a");

        // repo_b をアクティブとして起動
        let state = DesktopAppState::with_workspace_override(&repo_b.to_string_lossy(), true);

        for provider in ["claude_code", "codex", "antigravity"] {
            let (cap, seq, rev) = state.peek_spine_delta_capsule_for_storage(
                &repo_a.to_string_lossy(),
                &repo_a.to_string_lossy(),
                Some("ep-a"),
                "s-a",
                provider,
                false,
                "",
            );
            assert!(cap.contains("A-only-intent"), "provider {provider} must see inactive project's L3 intent");
            assert!(rev > 0);
            state.commit_spine_provider_sync_for_storage(
                &repo_a.to_string_lossy(),
                "s-a",
                provider,
                seq,
                rev,
            );
        }

        // アクティブ側の repo_b には repo_a の情報が混入していないこと
        let (cap_b, _, _) = state.peek_spine_delta_capsule("s-a", "claude_code", false, "");
        assert!(!cap_b.contains("A-only-intent"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_utc_date_key_and_persistence_failure_propagation() {
        assert_eq!(utc_date_key(0), "1970-01-01");
        assert_eq!(utc_date_key(1_765_670_400), "2025-12-14");

        let root = make_temp_dir("chiasma-resident-persist-err");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        // workspace-state.json が存在しない場合は Err を返し、失敗を握りつぶさない
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pa = PrAutopilotStateDoc::from_json(None, &utc_date_key(1_765_670_400));
        assert!(patch_pr_autopilot_state(&state, &repo.to_string_lossy(), "missing", &pa).is_err());
        assert!(patch_auto_resume_state(
            &state,
            &repo.to_string_lossy(),
            "missing",
            "2025-12-14",
            1,
            "disconnected",
            false,
            1_765_670_400,
            None,
            None,
        )
        .is_err());

        // 壊れた JSON でも Err を返す
        fs::write(repo.join(".chiasma/workspace-state.json"), "{invalid-json").expect("write");
        assert!(patch_pr_autopilot_state(&state, &repo.to_string_lossy(), "q1", &pa).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_evaluate_fix_turn_outcome_blocks_unverified_or_restarted_turns() {
        let root = make_temp_dir("chiasma-resident-fix-outcome");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        assert!(WorktreeManager::run_git(&repo, &["init", "-b", "feat/fix"]).expect("init").status.success());
        assert!(WorktreeManager::run_git(&repo, &["config", "user.name", "Test"]).expect("cfg").status.success());
        assert!(WorktreeManager::run_git(&repo, &["config", "user.email", "t@example.com"]).expect("cfg").status.success());
        fs::write(repo.join("f.txt"), "v1\n").expect("write");
        assert!(WorktreeManager::run_git(&repo, &["add", "."]).expect("add").status.success());
        assert!(WorktreeManager::run_git(&repo, &["commit", "-m", "init"]).expect("commit").status.success());
        let sha1 = String::from_utf8_lossy(
            &WorktreeManager::run_git(&repo, &["rev-parse", "HEAD"]).expect("sha1").stdout,
        )
        .trim()
        .to_string();

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let target = SessionScanTarget {
            session_id: "s-fix".to_string(),
            kind: "quick".to_string(),
            epic_id: None,
            epic_name: None,
            title: "Fix".to_string(),
            agent_slug: "codex".to_string(),
            model_variant: None,
            approval_mode: None,
            external_session_id: None,
            worktree_path: Some(repo.to_string_lossy().to_string()),
            worktree_branch: Some("feat/fix".to_string()),
            worktree_mode: Some("worktree".to_string()),
            base_branch: "main".to_string(),
            pr_number: Some(10),
            pr_url: None,
            open_prs: vec![(10, None)],
            merged_prs: Vec::new(),
            open_issue_numbers: Vec::new(),
            pr_autopilot_mode: "auto_fix".to_string(),
            pr_autopilot_state_json: None,
            stop_reason: String::new(),
            manually_stopped: false,
            has_pending_approval: false,
            question_summary: String::new(),
            has_queued_turn: false,
            auto_resume_count_today: 0,
            auto_resume_date_key: String::new(),
            auto_resume_last_reason: String::new(),
            auto_resume_last_attempt_ms: 0,
            auto_resume_escalated: false,
            blocked_work_count: 0,
        };

        let la = crate::resident_pr::PrLastAction {
            kind: "enqueue_fix".to_string(),
            trigger: "ci_failure".to_string(),
            head_sha: sha1.clone(),
            at_epoch: 1000,
            local_head_sha: Some(sha1.clone()),
            pr_number: Some(10),
            repo_path: Some(repo.to_string_lossy().to_string()),
            turn_seq: Some(1),
            runner_instance_id: None,
        };

        // 1. ランナー履歴なし（再起動後など）は Interrupted として扱い push しない
        assert!(matches!(
            evaluate_fix_turn_outcome(&state, &repo.to_string_lossy(), &target, 10, &sha1, &la),
            FixTurnOutcome::Interrupted { .. }
        ));

        // 2. 既存の未Pushコミットがある場合も、修正ターンで新規コミットが増えていなければ Interrupted
        fs::write(repo.join("f.txt"), "preexisting\n").expect("write");
        assert!(WorktreeManager::run_git(&repo, &["add", "."]).expect("add").status.success());
        assert!(WorktreeManager::run_git(&repo, &["commit", "-m", "preexisting"]).expect("commit").status.success());
        let sha_pre = String::from_utf8_lossy(
            &WorktreeManager::run_git(&repo, &["rev-parse", "HEAD"]).expect("sha_pre").stdout,
        )
        .trim()
        .to_string();
        let mut la_pre = la.clone();
        la_pre.local_head_sha = Some(sha_pre.clone());
        let mut target_pre = target.clone();
        target_pre.stop_reason = "ci_or_conflict".to_string(); // draft_ci_failed / draft_conflict 残存ケース

        // ランナーに同一ターン完了がなければ Interrupted
        assert!(matches!(
            evaluate_fix_turn_outcome(&state, &repo.to_string_lossy(), &target_pre, 10, &sha1, &la_pre),
            FixTurnOutcome::Interrupted { .. }
        ));

        // 3. clear_pr_last_action_in_workspace は watch モードでも lastAction を破棄し、再有効化で復活しない
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-fix","title":"Fix","agent":"codex","status":"in_progress","prAutopilot":{"mode":"watch","state":{"status":"監視中","lastAction":{"kind":"enqueue_fix","trigger":"ci_failure","headSha":"sha1","at":1000}}}}
            ]}"#,
        )
        .expect("write");
        let state2 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        assert!(clear_pr_last_action_in_workspace(&state2, &repo.to_string_lossy(), "s-fix").expect("clear"));
        let raw_after = fs::read_to_string(repo.join(".chiasma/workspace-state.json")).expect("read");
        let parsed_after = JsonValue::parse(&raw_after).expect("parse");
        let pa_after = parsed_after
            .pointer("/quickSessions/0/prAutopilot")
            .expect("pa");
        assert_eq!(pa_after.get("mode").and_then(JsonValue::as_str), Some("watch"));
        assert!(pa_after.get("state").and_then(|s| s.get("lastAction")).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_auto_resume_reconcile_clears_stale_state_and_handles_failure_reoccurrence() {
        let root = make_temp_dir("chiasma-resident-ar-reconcile");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-ok","title":"OK","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","stateSummary":"接続を確認中","pulseDigest":{"blockerReason":"接続切れ","stopReason":"disconnected"},"sessionLogs":[{"id":"e1","role":"assistant","eventKind":"turn_failed","isError":true,"content":"429 rate limit exceeded"}],"autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastStopReason":"disconnected","escalatedToHuman":false,"pendingTurnSeq":1}},
                {"id":"q-fail","title":"Fail","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastStopReason":"disconnected","escalatedToHuman":false,"pendingTurnSeq":1}}
            ]}"#,
        )
        .expect("write");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let io_guard = lock_or_recover(&state.state_io_lock);
        let (_, parsed) = state
            .read_workspace_state_for_repo_cached(&io_guard, &repo.to_string_lossy())
            .expect("read")
            .expect("some");
        drop(io_guard);

        // 1. ランナー履歴なし（再起動等）の場合は pendingTurnSeq をクリアし escalatedToHuman = true
        assert!(reconcile_pending_auto_resumes_for_project(
            &state,
            &repo.to_string_lossy(),
            &parsed
        ));
        let raw_after_lost = fs::read_to_string(repo.join(".chiasma/workspace-state.json")).expect("read");
        let parsed_lost = JsonValue::parse(&raw_after_lost).expect("parse");
        let q_ok_lost = find_session_in_workspace(&parsed_lost, "q-ok").expect("q-ok");
        assert!(q_ok_lost
            .pointer("/autoResumeState/pendingTurnSeq")
            .is_none());
        assert_eq!(
            q_ok_lost
                .pointer("/autoResumeState/escalatedToHuman")
                .and_then(JsonValue::as_bool),
            Some(true)
        );

        // 2. apply_auto_resume_reconcile_to_session の成功・失敗判定（Quick / Epic 契約統一）と保護状態を検証
        let mut ok_obj = parsed
            .pointer("/quickSessions/0")
            .and_then(JsonValue::as_object)
            .expect("obj")
            .clone();
        assert!(apply_auto_resume_reconcile_to_session(
            &mut ok_obj,
            false,
            true,
            None,
            Some("ext-2"),
            false
        ));
        let ok_val = JsonValue::Object(ok_obj);
        assert_eq!(ok_val.get("finalStatus").and_then(JsonValue::as_str), Some("completed"));
        assert_eq!(ok_val.get("status").and_then(JsonValue::as_str), Some("idle"));
        assert_eq!(ok_val.get("summary").and_then(JsonValue::as_str), Some("自動再開で完了"));
        assert!(ok_val.get("health").is_none());
        assert_eq!(
            ok_val.pointer("/pulseDigest/blockerReason").and_then(JsonValue::as_str),
            Some("実行完了（レビュー可能）")
        );
        assert!(ok_val.pointer("/autoResumeState/pendingTurnSeq").is_none());
        assert_eq!(
            ok_val
                .pointer("/autoResumeState/lastStopReason")
                .and_then(JsonValue::as_str),
            Some("")
        );
        assert_eq!(classify_session_stop(&ok_val).0, "none");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_auto_resume_reconcile_failure_reoccurrence_and_new_failure_protection() {
        let mut fail_val = JsonObjectBuilder::new()
            .str("id", "q-fail")
            .str("title", "Fail")
            .str("agent", "codex")
            .str("status", "needs_decision")
            .str("finalStatus", "disconnected")
            .str("stopReason", "disconnected")
            .val(
                "autoResumeState",
                JsonObjectBuilder::new()
                    .str("dateKey", "2026-12-14")
                    .num_u64("countToday", 1)
                    .str("lastStopReason", "disconnected")
                    .bool_val("escalatedToHuman", false)
                    .num_u64("pendingTurnSeq", 1)
                    .build(),
            )
            .build();
        let JsonValue::Object(ref mut fail_obj) = fail_val else {
            panic!("object");
        };
        assert!(apply_auto_resume_reconcile_to_session(
            fail_obj,
            false,
            false,
            Some("network disconnect timeout"),
            None,
            false
        ));
        assert!(apply_auto_resume_reconcile_to_session(
            fail_obj,
            false,
            false,
            None,
            None,
            true
        ));
        assert_eq!(fail_val.get("status").and_then(JsonValue::as_str), Some("needs_decision"));
        assert_eq!(fail_val.get("summary").and_then(JsonValue::as_str), Some("network disconnect timeout"));
        assert_eq!(fail_val.get("stopReason").and_then(JsonValue::as_str), Some("disconnected"));
        assert_eq!(classify_session_stop(&fail_val).0, "disconnected");
    }

    #[test]
    fn test_auto_resume_reconcile_epic_and_protected_states() {
        let mut epic_obj = JsonObjectBuilder::new()
            .str("id", "ep-item-1")
            .str("title", "Epic Item")
            .str("health", "needs_decision")
            .str("stateSummary", "接続を確認中")
            .str("finalStatus", "disconnected")
            .str("stopReason", "disconnected")
            .val(
                "pulseDigest",
                JsonObjectBuilder::new()
                    .str("blockerReason", "接続切れ")
                    .str("stopReason", "disconnected")
                    .build(),
            )
            .val(
                "autoResumeState",
                JsonObjectBuilder::new().num_u64("pendingTurnSeq", 2).build(),
            )
            .build();
        let JsonValue::Object(ref mut epic_map) = epic_obj else {
            panic!("object");
        };
        assert!(apply_auto_resume_reconcile_to_session(
            epic_map,
            true,
            true,
            None,
            Some("ext-ep"),
            false
        ));
        assert_eq!(epic_obj.get("health").and_then(JsonValue::as_str), Some("ready_for_review"));
        assert_eq!(epic_obj.get("stateSummary").and_then(JsonValue::as_str), Some("自動再開で完了"));
        assert!(epic_obj.get("status").is_none());
        assert_eq!(classify_session_stop(&epic_obj).0, "none");

        // 手動停止・承認待ちを上書きしない
        let mut manual_map = BTreeMap::new();
        manual_map.insert("id".to_string(), JsonValue::Str("q-man".to_string()));
        manual_map.insert("manuallyStopped".to_string(), JsonValue::Bool(true));
        manual_map.insert("status".to_string(), JsonValue::Str("needs_decision".to_string()));
        manual_map.insert("summary".to_string(), JsonValue::Str("手動停止".to_string()));
        assert!(apply_auto_resume_reconcile_to_session(&mut manual_map, false, true, None, None, false));
        assert_eq!(manual_map.get("status").and_then(JsonValue::as_str), Some("needs_decision"));
        assert_eq!(manual_map.get("summary").and_then(JsonValue::as_str), Some("手動停止"));

        let mut approval_map = epic_obj.as_object().expect("map").clone();
        approval_map.insert("health".to_string(), JsonValue::Str("needs_decision".to_string()));
        approval_map.insert(
            "pendingApproval".to_string(),
            JsonObjectBuilder::new().bool_val("resolved", false).build(),
        );
        assert!(apply_auto_resume_reconcile_to_session(&mut approval_map, true, true, None, None, false));
        assert_eq!(approval_map.get("health").and_then(JsonValue::as_str), Some("needs_decision"));
    }

    #[test]
    fn test_merged_pr_persists_across_ticks_restart_and_clears_when_done_and_multi_pr_distinct() {
        let root = make_temp_dir("chiasma-resident-merged-multi");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-merged-only","title":"Merged Only","agent":"codex","status":"ready_for_review","linkedPrs":[{"number":91,"state":"MERGED","url":"https://github.com/o/r/pull/91"}]},
                {"id":"q-two-prs","title":"Two PRs","agent":"codex","status":"in_progress","linkedPrs":[{"number":92,"state":"OPEN","url":"https://github.com/o/r/pull/92"},{"number":93,"state":"OPEN","url":"https://github.com/o/r/pull/93"}]}
            ]}"#,
        )
        .expect("write");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: false,
                ..Default::default()
            };
        }
        let proj = lock_or_recover(&state.project_registry)
            .find_by_id(&pid)
            .expect("proj")
            .clone();

        let now = crate::now_epoch_secs();
        let (_, att1, _) = evaluate_single_project(
            &state,
            &proj,
            &repo.to_string_lossy(),
            now,
            &ResidentProjectPersisted {
                last_pr_poll_epoch: now - 10,
                ..Default::default()
            },
            &[],
        );
        assert!(att1
            .iter()
            .any(|a| a.session_id == "q-merged-only" && a.pr_number == Some(91) && a.stop_reason == "no_diff_confirm"));

        let state_restarted = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let (_, att_restart, _) = evaluate_single_project(
            &state_restarted,
            &proj,
            &repo.to_string_lossy(),
            now + 30,
            &ResidentProjectPersisted::default(),
            &[],
        );
        assert!(att_restart
            .iter()
            .any(|a| a.session_id == "q-merged-only" && a.pr_number == Some(91)));

        let mut att_multi = att1.clone();
        let pr92_item = ResidentAttentionItem {
            project_id: pid.clone(),
            project_name: proj.name.clone(),
            session_id: "q-two-prs".to_string(),
            kind: "quick_session".to_string(),
            epic_id: None,
            epic_name: None,
            title: "Two PRs".to_string(),
            agent: "codex".to_string(),
            stop_reason: "ci_or_conflict".to_string(),
            reason_label: "CI 失敗".to_string(),
            question_summary: "PR #92: CI 失敗".to_string(),
            last_action_text: None,
            pr_number: Some(92),
            pr_url: Some("https://github.com/o/r/pull/92".to_string()),
            waiting_ms: 0,
            blocked_work_count: 1,
            priority_score: 310_000,
        };
        let pr93_item = ResidentAttentionItem {
            pr_number: Some(93),
            pr_url: Some("https://github.com/o/r/pull/93".to_string()),
            reason_label: "PR 停滞（確認待ち）".to_string(),
            question_summary: "PR #93: BLOCKED".to_string(),
            ..pr92_item.clone()
        };
        merge_pr_attention_items(&mut att_multi, &[pr92_item, pr93_item]);
        assert!(att_multi.iter().any(|a| a.session_id == "q-two-prs" && a.pr_number == Some(92)));
        assert!(att_multi.iter().any(|a| a.session_id == "q-two-prs" && a.pr_number == Some(93)));

        assert!(patch_session_json_in_workspace(&state, &repo.to_string_lossy(), "q-merged-only", |obj| {
            obj.insert("status".to_string(), JsonValue::Str("done".to_string()));
            true
        })
        .expect("mark done"));
        let (_, att_done, _) = evaluate_single_project(
            &state,
            &proj,
            &repo.to_string_lossy(),
            now + 60,
            &ResidentProjectPersisted {
                last_pr_poll_epoch: now,
                ..Default::default()
            },
            &[],
        );
        assert!(!att_done.iter().any(|a| a.session_id == "q-merged-only"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_multi_pr_issue_sync_noop_write_prevention_and_attention_carry_forward() {
        let root = make_temp_dir("chiasma-resident-gh-sync");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":5,"epics":[],"quickSessions":[
                {"id":"q-multi","title":"Multi PR","agent":"codex","status":"in_progress",
                 "linkedPrs":[{"number":10,"state":"OPEN"},{"number":11,"state":"OPEN"}],
                 "linkedIssues":[{"number":20,"state":"OPEN"},{"number":21,"state":"CLOSED"}]}
            ]}"#,
        )
        .expect("write state");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: false,
                ..Default::default()
            };
        }
        let proj = lock_or_recover(&state.project_registry)
            .find_by_id(&pid)
            .expect("proj")
            .clone();

        // 1. 複数 PR / Issue の抽出と状態同期
        let io_guard = lock_or_recover(&state.state_io_lock);
        let (_, parsed) = state
            .read_workspace_state_for_repo_cached(&io_guard, &repo.to_string_lossy())
            .expect("read")
            .expect("some");
        drop(io_guard);
        let scan = scan_project_workspace_state(&proj, &parsed);
        assert_eq!(scan.watched_pr_count, 2);
        assert_eq!(scan.watched_issue_count, 1);
        assert_eq!(scan.targets[0].open_prs.len(), 2);
        assert_eq!(scan.targets[0].open_issue_numbers, vec![20]);

        assert!(sync_linked_pr_in_workspace(
            &state,
            &repo.to_string_lossy(),
            "q-multi",
            11,
            "MERGED",
            Some("https://github.com/o/r/pull/11"),
        )
        .expect("sync pr"));
        assert!(sync_linked_issue_in_workspace(
            &state,
            &repo.to_string_lossy(),
            "q-multi",
            20,
            "CLOSED",
            Some("https://github.com/o/r/issues/20"),
        )
        .expect("sync issue"));
        let after_sync_raw =
            fs::read_to_string(repo.join(".chiasma/workspace-state.json")).expect("read");
        let after_sync = JsonValue::parse(&after_sync_raw).expect("parse");
        let ver_after_sync = after_sync
            .get("workspaceSaveVersion")
            .and_then(JsonValue::as_u64)
            .expect("ver");
        assert_eq!(ver_after_sync, 7);

        // 変更がない同一値の同期では workspaceSaveVersion を増やさない（反復書き込み防止）
        assert!(!sync_linked_pr_in_workspace(
            &state,
            &repo.to_string_lossy(),
            "q-multi",
            11,
            "MERGED",
            Some("https://github.com/o/r/pull/11"),
        )
        .expect("noop sync pr"));
        let after_noop_raw =
            fs::read_to_string(repo.join(".chiasma/workspace-state.json")).expect("read");
        let after_noop = JsonValue::parse(&after_noop_raw).expect("parse");
        assert_eq!(
            after_noop.get("workspaceSaveVersion").and_then(JsonValue::as_u64),
            Some(7)
        );

        // 2. PR 監視周期外（should_poll_pr = false）でも要対応項目が消滅しない
        let pr_att = ResidentAttentionItem {
            project_id: pid.clone(),
            project_name: proj.name.clone(),
            session_id: "q-multi".to_string(),
            kind: "quick_session".to_string(),
            epic_id: None,
            epic_name: None,
            title: "Multi PR".to_string(),
            agent: "codex".to_string(),
            stop_reason: "ci_or_conflict".to_string(),
            reason_label: "CI 失敗".to_string(),
            question_summary: "PR #10: CI 失敗".to_string(),
            last_action_text: Some("CI 失敗を検出".to_string()),
            pr_number: Some(10),
            pr_url: Some("https://github.com/o/r/pull/10".to_string()),
            waiting_ms: 0,
            blocked_work_count: 1,
            priority_score: 310_000,
        };
        let now = crate::now_epoch_secs();
        let prev_rt = ResidentProjectPersisted {
            last_pr_poll_epoch: now - 10,
            ..Default::default()
        };
        let (_, total_att, carried_pr_att) = evaluate_single_project(
            &state,
            &proj,
            &repo.to_string_lossy(),
            now,
            &prev_rt,
            &[pr_att],
        );
        assert_eq!(carried_pr_att.len(), 1);
        assert!(total_att.iter().any(|a| a.pr_number == Some(10) && a.pr_url.is_some()));

        // 3. プロジェクト無効化で要対応項目がクリアされる
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.find_by_id_mut(&pid).expect("proj").resident_agent.enabled = false;
        }
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.attention_by_project.insert(pid.clone(), total_att);
        }
        state.tick_resident_agents();
        let att_after_disable = LocalBridgeServer::route_request(&state, "GET", "/api/resident/attention", "");
        let att_json = JsonValue::parse(&att_after_disable).expect("att json");
        assert_eq!(
            att_json
                .get("items")
                .and_then(JsonValue::as_array)
                .map(<[JsonValue]>::len),
            Some(0)
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn commit_test_file_and_sha(dir: &Path, file: &str, content: &str, msg: &str) -> String {
        fs::write(dir.join(file), content).expect("write");
        assert!(WorktreeManager::run_git(dir, &["add", file]).expect("add").status.success());
        assert!(WorktreeManager::run_git(dir, &["commit", "-m", msg]).expect("commit").status.success());
        String::from_utf8_lossy(&WorktreeManager::run_git(dir, &["rev-parse", "HEAD"]).expect("sha").stdout)
            .trim()
            .to_string()
    }

    fn git_ref_sha(dir: &Path, rev: &str) -> String {
        String::from_utf8_lossy(&WorktreeManager::run_git(dir, &["rev-parse", rev]).expect("rev-parse").stdout)
            .trim()
            .to_string()
    }

    fn setup_abc_pr_fixture(
        name: &str,
    ) -> (PathBuf, PathBuf, PathBuf, String, String, DesktopAppState, ProjectRecord, SessionScanTarget) {
        let root = make_temp_dir(name);
        let bare = root.join("bare.git");
        let repo = root.join("repo");
        fs::create_dir_all(&bare).expect("mkdir bare");
        assert!(WorktreeManager::run_git(&bare, &["init", "--bare"]).expect("bare init").status.success());
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir repo");
        assert!(WorktreeManager::run_git(&repo, &["init", "-b", "feat/abc"]).expect("init").status.success());
        assert!(WorktreeManager::run_git(&repo, &["config", "user.name", "Test"]).expect("cfg").status.success());
        assert!(WorktreeManager::run_git(&repo, &["config", "user.email", "t@example.com"]).expect("cfg").status.success());
        let sha_a = commit_test_file_and_sha(&repo, "a.txt", "A\n", "commit A");
        assert!(WorktreeManager::run_git(&repo, &["remote", "add", "origin", &bare.to_string_lossy()]).expect("remote").status.success());
        assert!(WorktreeManager::run_git(&repo, &["push", "-u", "origin", "feat/abc"]).expect("push A").status.success());
        let sha_b = commit_test_file_and_sha(&repo, "b.txt", "B\n", "unpushed B");
        let repo_esc = repo.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            format!(
                r#"{{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                    {{"id":"q-abc","title":"ABC","agent":"codex","status":"in_progress","worktreeMode":"worktree","worktreeBranch":"feat/abc","worktreePath":"{repo_esc}","prAutopilot":{{"mode":"auto_fix","state":{{"status":"監視中"}}}}}}
                ]}}"#
            ),
        )
        .expect("write ws");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let entry = reg.find_by_id_mut(&pid).expect("entry");
            entry.resident_agent.enabled = true;
            entry.resident_agent.permission = ResidentPermission::AutoFix;
        }
        let proj = lock_or_recover(&state.project_registry)
            .find_by_id(&pid)
            .expect("proj")
            .clone();
        let target = SessionScanTarget {
            session_id: "q-abc".to_string(),
            kind: "quick".to_string(),
            epic_id: None,
            epic_name: None,
            title: "ABC".to_string(),
            agent_slug: "codex".to_string(),
            model_variant: None,
            approval_mode: None,
            external_session_id: None,
            worktree_path: Some(repo.to_string_lossy().to_string()),
            worktree_branch: Some("feat/abc".to_string()),
            worktree_mode: Some("worktree".to_string()),
            base_branch: "main".to_string(),
            pr_number: Some(42),
            pr_url: Some("https://github.com/o/r/pull/42".to_string()),
            open_prs: vec![(42, Some("https://github.com/o/r/pull/42".to_string()))],
            merged_prs: Vec::new(),
            open_issue_numbers: Vec::new(),
            pr_autopilot_mode: "auto_fix".to_string(),
            pr_autopilot_state_json: None,
            stop_reason: String::new(),
            manually_stopped: false,
            has_pending_approval: false,
            question_summary: String::new(),
            has_queued_turn: false,
            auto_resume_count_today: 0,
            auto_resume_date_key: String::new(),
            auto_resume_last_reason: String::new(),
            auto_resume_last_attempt_ms: 0,
            auto_resume_escalated: false,
            blocked_work_count: 0,
        };
        (root, bare, repo, sha_a, sha_b, state, proj, target)
    }

    #[test]
    fn test_resident_pr_plan_prevents_preexisting_unpushed_commits_and_allows_clean_a_to_c() {
        let (root, bare, repo, sha_a, sha_b, state, proj, target) =
            setup_abc_pr_fixture("chiasma-resident-unpushed-abc");
        let pr_json = JsonObjectBuilder::new()
            .num_u64("number", 42)
            .str("state", "OPEN")
            .str("headRefOid", &sha_a)
            .str("headRefName", "feat/abc")
            .build();
        let prev_pa = PrAutopilotStateDoc::from_json(None, "2026-12-14");

        // 1. PR head A に対しローカル HEAD が B のまま ResidentPrPlan::Fix を実行すると中止され要対応キューに入る
        let mut att_fix = Vec::new();
        let mut ctx_fix = ProjectTickContext::default();
        execute_resident_pr_plan(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &repo.to_string_lossy(),
            &target,
            42,
            Some("https://github.com/o/r/pull/42".to_string()),
            &pr_json,
            &prev_pa,
            true,
            ResidentPrPlan::Fix {
                trigger: "ci_failure".to_string(),
                prompt: "fix".to_string(),
                summary: "fix".to_string(),
                next_state: prev_pa.clone(),
            },
            &mut att_fix,
            &mut ctx_fix,
        )
        .expect("abort fix");
        assert!(ctx_fix.action_summary.is_none());
        assert_eq!(att_fix.len(), 1);
        assert!(att_fix[0].question_summary.contains("既存の未Pushコミット"));
        assert_eq!(git_ref_sha(&bare, "refs/heads/feat/abc"), sha_a);

        // 2. Bot 修正 C を積んだ状態で ResidentPrPlan::Push が呼ばれても、開始時 HEAD が B (!= A) なら B/C は push されない
        let sha_c = commit_test_file_and_sha(&repo, "c.txt", "C\n", "bot fix C");
        let mut prev_mismatch = prev_pa.clone();
        prev_mismatch.last_action = Some(crate::resident_pr::PrLastAction {
            kind: "enqueue_fix".to_string(),
            trigger: "ci_failure".to_string(),
            head_sha: sha_a.clone(),
            at_epoch: 1000,
            local_head_sha: Some(sha_b),
            pr_number: Some(42),
            repo_path: Some(repo.to_string_lossy().to_string()),
            turn_seq: Some(1),
            runner_instance_id: None,
        });
        let mut att_push_block = Vec::new();
        let mut ctx_push_block = ProjectTickContext::default();
        execute_resident_pr_plan(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &repo.to_string_lossy(),
            &target,
            42,
            Some("https://github.com/o/r/pull/42".to_string()),
            &pr_json,
            &prev_mismatch,
            true,
            ResidentPrPlan::Push {
                head_sha: sha_a.clone(),
                verified_head_sha: sha_c,
                next_state: prev_mismatch.clone(),
            },
            &mut att_push_block,
            &mut ctx_push_block,
        )
        .expect("block push");
        assert!(ctx_push_block.action_summary.is_none());
        assert_eq!(att_push_block.len(), 1);
        assert!(att_push_block[0].question_summary.contains("一致しない"));
        assert_eq!(git_ref_sha(&bare, "refs/heads/feat/abc"), sha_a);

        // 3. 通常の A -> C は成功して bare リモートが C に更新される
        assert!(WorktreeManager::run_git(&repo, &["reset", "--hard", &sha_a]).expect("reset A").status.success());
        let sha_c_clean = commit_test_file_and_sha(&repo, "c_clean.txt", "C_CLEAN\n", "bot fix C clean");
        let mut prev_clean = prev_pa;
        prev_clean.last_action = Some(crate::resident_pr::PrLastAction {
            kind: "enqueue_fix".to_string(),
            trigger: "ci_failure".to_string(),
            head_sha: sha_a.clone(),
            at_epoch: 1000,
            local_head_sha: Some(sha_a.clone()),
            pr_number: Some(42),
            repo_path: Some(repo.to_string_lossy().to_string()),
            turn_seq: Some(1),
            runner_instance_id: None,
        });
        let mut att_ok = Vec::new();
        let mut ctx_ok = ProjectTickContext::default();
        execute_resident_pr_plan(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &repo.to_string_lossy(),
            &target,
            42,
            Some("https://github.com/o/r/pull/42".to_string()),
            &pr_json,
            &prev_clean,
            true,
            ResidentPrPlan::Push {
                head_sha: sha_a,
                verified_head_sha: sha_c_clean.clone(),
                next_state: prev_clean.clone(),
            },
            &mut att_ok,
            &mut ctx_ok,
        )
        .expect("ok push");
        assert!(att_ok.is_empty(), "att_ok={att_ok:?}");
        assert!(ctx_ok.action_summary.as_deref().is_some_and(|s| s.contains("push")));
        assert_eq!(git_ref_sha(&bare, "refs/heads/feat/abc"), sha_c_clean);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_save_workspace_state_preserves_backend_last_action_and_pending_turn() {
        let root = make_temp_dir("chiasma-resident-ws-conflict");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-keep","title":"Keep","agent":"codex","status":"needs_decision","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":1000,"lastStopReason":"disconnected","pendingTurnSeq":2},"prAutopilot":{"mode":"auto_fix","state":{"handledCommentIds":[],"attemptsByKey":{},"streakByTrigger":{},"dailyDateKey":"2026-12-14","dailyCountByTrigger":{},"status":"修正中","lastAction":{"kind":"enqueue_fix","trigger":"ci_failure","headSha":"sha_a","at":2000,"localHeadSha":"sha_a","prNumber":42,"repoPath":"/tmp/r","turnSeq":3}}}}
            ]}"#,
        )
        .expect("write");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        // UI 側が古いスナップショット（lastAction なし、pendingTurnSeq なし、workspaceSaveVersion が大きい）で保存しても保護される
        let stale_ui_save = r#"{"workspaceSaveVersion":999999999999,"epics":[],"quickSessions":[
            {"id":"q-keep","title":"Keep","agent":"codex","status":"needs_decision","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":1000,"lastStopReason":"disconnected"},"prAutopilot":{"mode":"auto_fix","state":{"handledCommentIds":[],"attemptsByKey":{},"streakByTrigger":{},"dailyDateKey":"2026-12-14","dailyCountByTrigger":{},"status":"監視中"}}}
        ]}"#;
        assert!(state.save_workspace_state_json(stale_ui_save).expect("save"));

        let reloaded = state.load_workspace_state_json().expect("reload");
        let parsed = JsonValue::parse(&reloaded).expect("parse");
        let qs = find_session_in_workspace(&parsed, "q-keep").expect("q-keep");
        let pa = PrAutopilotStateDoc::from_json(qs.pointer("/prAutopilot/state"), "2026-12-14");
        let la = pa.last_action.expect("lastAction preserved");
        assert_eq!(la.local_head_sha.as_deref(), Some("sha_a"));
        assert_eq!(la.pr_number, Some(42));
        assert_eq!(la.repo_path.as_deref(), Some("/tmp/r"));
        assert_eq!(la.turn_seq, Some(3));
        assert_eq!(
            qs.pointer("/autoResumeState/pendingTurnSeq").and_then(JsonValue::as_u64),
            Some(2)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_save_workspace_state_protects_auto_resume_across_quick_and_epic() {
        let root = make_temp_dir("chiasma-resident-ar-protect");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[{"id":"ep1","title":"E","items":[
                {"id":"e-unset","title":"EU","assignedAgent":"codex","health":"needs_decision","autoResumeState":{"dateKey":"2026-12-14","countToday":2,"lastAttemptAt":2000,"lastStopReason":"rate_limit","pendingTurnSeq":4}},
                {"id":"e-done","title":"ED","assignedAgent":"codex","health":"ready_for_review","finalStatus":"completed","stateSummary":"自動再開で完了","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":2000,"lastStopReason":"","escalatedToHuman":false}}
            ]}],"quickSessions":[
                {"id":"q-prev","title":"QP","agent":"codex","status":"needs_decision","autoResumeState":{"dateKey":"2026-12-14","countToday":2,"lastAttemptAt":2000,"lastStopReason":"rate_limit","pendingTurnSeq":3}},
                {"id":"q-done","title":"QD","agent":"codex","status":"idle","finalStatus":"completed","summary":"自動再開で完了","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":2000,"lastStopReason":"","escalatedToHuman":false}},
                {"id":"q-man","title":"QM","agent":"codex","status":"needs_decision","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":2000,"pendingTurnSeq":5}}
            ]}"#,
        )
        .expect("write");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let stale_ui_save = r#"{"workspaceSaveVersion":999999999999,"epics":[{"id":"ep1","title":"E","items":[
            {"id":"e-unset","title":"EU","assignedAgent":"codex","health":"needs_decision"},
            {"id":"e-done","title":"ED","assignedAgent":"codex","health":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","stateSummary":"接続を確認中","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":2000,"lastStopReason":"disconnected","pendingTurnSeq":2}}
        ]}],"quickSessions":[
            {"id":"q-prev","title":"QP","agent":"codex","status":"needs_decision","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":1000,"lastStopReason":"disconnected"}},
            {"id":"q-done","title":"QD","assignedAgent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続を確認中","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":2000,"lastStopReason":"disconnected","pendingTurnSeq":3}},
            {"id":"q-man","title":"QM","assignedAgent":"codex","status":"needs_decision","manuallyStopped":true,"stopReason":"stopped"}
        ]}"#;
        assert!(state.save_workspace_state_json(stale_ui_save).expect("save"));

        let parsed = JsonValue::parse(&state.load_workspace_state_json().expect("reload")).expect("parse");
        let e_unset = find_session_in_workspace(&parsed, "e-unset").expect("e-unset");
        assert_eq!(e_unset.pointer("/autoResumeState/pendingTurnSeq").and_then(JsonValue::as_u64), Some(4));
        assert_eq!(e_unset.pointer("/autoResumeState/countToday").and_then(JsonValue::as_u64), Some(2));

        let q_prev = find_session_in_workspace(&parsed, "q-prev").expect("q-prev");
        assert_eq!(q_prev.pointer("/autoResumeState/pendingTurnSeq").and_then(JsonValue::as_u64), Some(3));
        assert_eq!(q_prev.pointer("/autoResumeState/lastStopReason").and_then(JsonValue::as_str), Some("rate_limit"));

        let e_done = find_session_in_workspace(&parsed, "e-done").expect("e-done");
        assert!(e_done.pointer("/autoResumeState/pendingTurnSeq").is_none());
        assert_eq!(e_done.get("health").and_then(JsonValue::as_str), Some("ready_for_review"));

        let q_done = find_session_in_workspace(&parsed, "q-done").expect("q-done");
        assert!(q_done.pointer("/autoResumeState/pendingTurnSeq").is_none());
        assert_eq!(q_done.get("status").and_then(JsonValue::as_str), Some("idle"));

        let q_man = find_session_in_workspace(&parsed, "q-man").expect("q-man");
        assert_eq!(q_man.get("manuallyStopped").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(q_man.get("stopReason").and_then(JsonValue::as_str), Some("stopped"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_save_workspace_state_respects_real_ui_manual_stop_and_epic_running_in_worktree() {
        let root = make_temp_dir("chiasma-resident-ui-stop-run");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[{"id":"ep1","title":"E","items":[
                {"id":"e-stop","title":"ES","assignedAgent":"codex","health":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","stateSummary":"接続を確認中","autoResumeState":{"dateKey":"2026-12-14","countToday":2,"lastAttemptAt":2000,"lastStopReason":"disconnected","pendingTurnSeq":4}},
                {"id":"e-run","title":"ER","assignedAgent":"codex","health":"ready_for_review","finalStatus":"completed","stateSummary":"自動再開で完了","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":2000,"lastStopReason":""}}
            ]}],"quickSessions":[
                {"id":"q-stop","title":"QS","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続を確認中","autoResumeState":{"dateKey":"2026-12-14","countToday":2,"lastAttemptAt":2000,"lastStopReason":"disconnected","pendingTurnSeq":3}}
            ]}"#,
        )
        .expect("write");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        // App.tsx:7338-7380 の実際の手動停止形式と App.tsx:5917 の Epic running_in_worktree 形式を保存
        let ui_save = r#"{"workspaceSaveVersion":999999999999,"epics":[{"id":"ep1","title":"E","items":[
            {"id":"e-stop","title":"ES","assignedAgent":"codex","health":"ready_for_review","stateSummary":"実行停止 — 再開または指示待ち","pulseDigest":{"blockerReason":"手動停止済み"},"autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":1000,"pendingTurnSeq":1}},
            {"id":"e-run","title":"ER","assignedAgent":"codex","health":"running_in_worktree","stateSummary":"実行中","autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":2000}}
        ]}],"quickSessions":[
            {"id":"q-stop","title":"QS","agent":"codex","status":"idle","summary":"実行停止 — 再開または指示待ち","pulseDigest":{"blockerReason":"手動停止済み"},"autoResumeState":{"dateKey":"2026-12-14","countToday":1,"lastAttemptAt":1000,"pendingTurnSeq":1}}
        ]}"#;
        assert!(state.save_workspace_state_json(ui_save).expect("save"));

        let parsed = JsonValue::parse(&state.load_workspace_state_json().expect("reload")).expect("parse");
        let e_stop = find_session_in_workspace(&parsed, "e-stop").expect("e-stop");
        assert_eq!(e_stop.get("stateSummary").and_then(JsonValue::as_str), Some("実行停止 — 再開または指示待ち"));
        assert_eq!(e_stop.pointer("/pulseDigest/blockerReason").and_then(JsonValue::as_str), Some("手動停止済み"));
        assert!(e_stop.pointer("/autoResumeState/pendingTurnSeq").is_none());

        let q_stop = find_session_in_workspace(&parsed, "q-stop").expect("q-stop");
        assert_eq!(q_stop.get("summary").and_then(JsonValue::as_str), Some("実行停止 — 再開または指示待ち"));
        assert_eq!(q_stop.pointer("/pulseDigest/blockerReason").and_then(JsonValue::as_str), Some("手動停止済み"));
        assert!(q_stop.pointer("/autoResumeState/pendingTurnSeq").is_none());

        let e_run = find_session_in_workspace(&parsed, "e-run").expect("e-run");
        assert_eq!(e_run.get("health").and_then(JsonValue::as_str), Some("running_in_worktree"));
        assert_eq!(e_run.get("stateSummary").and_then(JsonValue::as_str), Some("実行中"));

        let _ = fs::remove_dir_all(&root);
    }

    fn setup_wait_growth_test_fixture(
        root: &Path,
        repo: &Path,
        prompt_log: &Path,
    ) -> (DesktopAppState, ProjectRecord) {
        use std::os::unix::fs::PermissionsExt;
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let _ = std::process::Command::new("git")
            .args(["init"])
            .current_dir(repo)
            .output();
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"q-wait","title":"Wait Target","agent":"codex","status":"needs_decision","finalStatus":"no_diff_confirm","stopReason":"no_diff_confirm","summary":"完了確認待ち"}
            ]}"#,
        )
        .expect("write ws");

        let mock_codex = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nprintf '%s\\n---\\n' \"$ARGS\" >> \"{}\"\nif echo \"$ARGS\" | grep -q \"waitingMs=240000\"; then\n  echo '{{\"summary\":\"待機増とカルテ方針により完了確認を最優先\",\"selectedSessionId\":\"q-wait\",\"actionKind\":\"confirm_near_completion\",\"reason\":\"240秒待機のため完了促進\",\"orderedSessionIds\":[\"q-wait\"]}}'\nelse\n  echo '{{\"summary\":\"初回監視で要確認をエスカレート\",\"selectedSessionId\":\"q-wait\",\"actionKind\":\"escalate_attention\",\"reason\":\"初回検出\",\"orderedSessionIds\":[\"q-wait\"]}}'\nfi\n",
            prompt_log.display()
        );
        fs::write(&mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        let proj = ProjectRecord {
            id: "proj-wait".to_string(),
            space_id: "work".to_string(),
            name: "Wait Repo".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(repo.to_string_lossy().to_string()),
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
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: false,
                ..Default::default()
            },
        };
        lock_or_recover(&state.project_registry)
            .projects
            .push(proj.clone());
        lock_or_recover(&state.harness_profile)
            .lessons
            .push(agent_kanban_core::harness2::HarnessLesson {
                id: "lesson-wait-1".to_string(),
                target_component: agent_kanban_core::harness2::HarnessComponentKind::Guardrails,
                trigger_source: "test".to_string(),
                summary: "完了間近を先に片付ける".to_string(),
                applied_patch: String::new(),
                created_at: "2026-12-16T00:00:00Z".to_string(),
            });
        lock_or_recover(&state.resident_agent)
            .chia
            .karte
            .upsert_explicit_entry(
                crate::chia_karte::KarteCategory::ImprovableHabit,
                "parallel_task_load",
                "同時進行中の未完了作業が増えると停滞が生じやすい傾向",
                "複数の停滞タスクが重なった作業状態から抽象化",
                "広げすぎず完了間近の作業を先に片付ける",
                900,
            )
            .expect("upsert");
        (state, proj)
    }

    fn assert_wait_growth_phase2_and_prompts(
        state: &DesktopAppState,
        prompt_log: &Path,
    ) {
        {
            let mgr = lock_or_recover(&state.resident_agent);
            let att = mgr.attention_by_project.get("proj-wait").expect("att");
            assert_eq!(att[0].waiting_ms, 240_000);
            assert_eq!(mgr.chia.growth.metrics.avg_wait_ms, 240_000);
            assert_eq!(mgr.chia.growth.metrics.max_wait_ms, 240_000);
            assert_eq!(mgr.chia.growth.metrics.human_prompt_count, 1);
            assert_eq!(mgr.chia.growth.policies.len(), 1);
            assert!(mgr.chia.growth.policies[0].active);
        }
        let eval2 = JsonValue::parse(&state.evaluate_chia_with_llm(false)).expect("eval2");
        assert_eq!(
            eval2
                .pointer("/decision/topCandidate/actionKind")
                .and_then(JsonValue::as_str),
            Some("confirm_near_completion")
        );
        let logged_prompts = fs::read_to_string(prompt_log).expect("prompt log");
        assert!(logged_prompts.contains("waitingMs=240000"));
        assert!(logged_prompts.contains("最大待機=240秒"));
        assert!(logged_prompts.contains("広げすぎず完了間近の作業を先に片付ける"));
        assert!(!logged_prompts.contains("同時進行中の未完了作業が増えると停滞が生じやすい傾向"));
        assert!(!logged_prompts.contains("複数の停滞タスクが重なった作業状態から抽象化"));
    }

    #[test]
    fn test_real_monitoring_wait_growth_dedup_and_karte_llm_reflection() {
        let root = make_temp_dir("chiasma-resident-wait-growth");
        let repo = root.join("repo");
        let prompt_log = root.join("prompts.log");
        let (state, proj) = setup_wait_growth_test_fixture(&root, &repo, &prompt_log);
        let chiasma_home = state.chiasma_home_dir();

        // Tick 1 at t=1000: records initial wait_started=1000 (waiting_ms=0)
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            1000,
            &ResidentProjectPersisted::default(),
            &[],
        );
        let eval1 = JsonValue::parse(&state.evaluate_chia_with_llm(false)).expect("eval1");
        assert_eq!(
            eval1
                .pointer("/decision/topCandidate/actionKind")
                .and_then(JsonValue::as_str),
            Some("escalate_attention")
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.chia.growth.metrics.human_prompt_count, 1);
            assert_eq!(
                mgr.runtime
                    .attention_wait_started_at
                    .get("proj-wait:q-wait:no_diff_confirm")
                    .copied(),
                Some(1000)
            );
        }

        // Tick 2 at t=1240: real wait grows to 240_000ms, no duplicate human_prompt_count, policy activates, LLM re-evaluates!
        let prev_rt = lock_or_recover(&state.resident_agent)
            .runtime
            .projects
            .get("proj-wait")
            .cloned()
            .unwrap_or_default();
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            1240,
            &prev_rt,
            &[],
        );
        assert_wait_growth_phase2_and_prompts(&state, &prompt_log);

        // Tick 3 at t=1300: session completes -> wait resolves and completion_samples=1, avg_completion_secs=300
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":2,"epics":[],"quickSessions":[
                {"id":"q-wait","title":"Wait Target","agent":"codex","status":"completed","finalStatus":"completed","summary":"完了"}
            ]}"#,
        )
        .expect("write completed ws");
        let prev_rt2 = lock_or_recover(&state.resident_agent)
            .runtime
            .projects
            .get("proj-wait")
            .cloned()
            .unwrap_or_default();
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            1300,
            &prev_rt2,
            &[],
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(!mgr
                .runtime
                .attention_wait_started_at
                .contains_key("proj-wait:q-wait:needs_input"));
            assert_eq!(mgr.chia.growth.metrics.completion_samples, 1);
            assert_eq!(mgr.chia.growth.metrics.avg_completion_secs, 300);
        }

        let _ = fs::remove_dir_all(&root);
    }

    fn setup_unified_loop_fixture(
        root: &Path,
        repo_a: &Path,
        repo_b: &Path,
    ) -> (DesktopAppState, String, String, PathBuf, PathBuf, PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo_a.join(".chiasma")).expect("mkdir a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("mkdir b");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        for (repo, sid, title) in [
            (repo_a, "q-first", "First Resume"),
            (repo_b, "q-second", "Second Resume"),
        ] {
            let _ = std::process::Command::new("git")
                .args(["init"])
                .current_dir(repo)
                .output();
            let ws = format!(
                r#"{{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{{"id":"{sid}","title":"{title}","agent":"codex","status":"needs_decision","stopReason":"disconnected","worktreeMode":"current_branch"}}]}}"#
            );
            fs::write(repo.join(".chiasma/workspace-state.json"), ws).expect("write ws");
        }

        let llm_log = root.join("llm.log");
        let launch_log = root.join("launch.log");
        let fail_flag = root.join("llm-fail.flag");
        let bad_flag = root.join("llm-bad.flag");
        let mock_codex = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nif echo \"$ARGS\" | grep -q \"候補一覧\"; then\n  echo \"llm_call\" >> \"{}\"\n  if [ -f \"{}\" ]; then exit 1; fi\n  if [ -f \"{}\" ]; then echo 'NOT_JSON'; exit 0; fi\n  K1=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=q-first\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n  K2=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=q-second\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n  if echo \"$ARGS\" | grep -q \"perm=observe\"; then\n    echo \"{{\\\"summary\\\":\\\"observe監視\\\",\\\"selectedCandidateKey\\\":\\\"$K2\\\",\\\"selectedSessionId\\\":\\\"q-second\\\",\\\"actionKind\\\":\\\"escalate_attention\\\",\\\"reason\\\":\\\"Observe待機\\\",\\\"orderedCandidateKeys\\\":[\\\"$K2\\\",\\\"$K1\\\"]}}\"\n  else\n    echo \"{{\\\"summary\\\":\\\"q-secondを最優先再開\\\",\\\"selectedCandidateKey\\\":\\\"$K2\\\",\\\"selectedSessionId\\\":\\\"q-second\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"LLM判断順で再開\\\",\\\"orderedCandidateKeys\\\":[\\\"$K2\\\",\\\"$K1\\\"],\\\"actions\\\":[{{\\\"candidateKey\\\":\\\"$K2\\\",\\\"sessionId\\\":\\\"q-second\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"q-second優先\\\"}},{{\\\"candidateKey\\\":\\\"$K1\\\",\\\"sessionId\\\":\\\"q-first\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"q-first続行\\\"}}]}}\"\n  fi\n  exit 0\nfi\necho \"$CHIASMA_SESSION_ID\" >> \"{}\"\necho '{{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}'\necho '{{\"type\":\"turn.completed\"}}'\n",
            llm_log.display(),
            fail_flag.display(),
            bad_flag.display(),
            launch_log.display()
        );
        fs::write(&mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo_a.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        let pid_a = state.active_project_id();
        let chiasma_home = state.chiasma_home_dir();
        let pid_b = {
            let mut reg = lock_or_recover(&state.project_registry);
            let id_b = reg.ensure_project_for_repo(&repo_b.to_string_lossy());
            for pid in [&pid_a, &id_b] {
                if let Some(p) = reg.find_by_id_mut(pid) {
                    p.resident_agent = ResidentAgentConfig {
                        enabled: true,
                        permission: ResidentPermission::AutoResume,
                        auto_worktree_reclaim: false,
                        ..Default::default()
                    };
                }
            }
            reg.save(&chiasma_home).expect("save reg");
            id_b
        };
        (state, pid_a, pid_b, llm_log, launch_log, fail_flag, bad_flag)
    }

    fn reset_resident_tick_timers(state: &DesktopAppState) {
        let mut mgr = lock_or_recover(&state.resident_agent);
        for rt in mgr.runtime.projects.values_mut() {
            rt.last_tick_epoch = 0;
            rt.next_allowed_tick_epoch = 0;
        }
    }

    #[test]
    fn test_resident_loop_unifies_llm_decision_order_and_guards_without_eval_api() {
        let root = make_temp_dir("chiasma-resident-unified-loop");
        let repo_a = root.join("repo-a");
        let repo_b = root.join("repo-b");
        let (state, pid_a, pid_b, llm_log, launch_log, fail_flag, bad_flag) =
            setup_unified_loop_fixture(&root, &repo_a, &repo_b);

        // 1. LLM failure blocks any new execution
        fs::write(&fail_flag, "1").expect("flag");
        state.tick_resident_agents();
        let _ = fs::remove_file(&fail_flag);
        assert!(!launch_log.exists(), "LLM failure must block execution");

        // 2. Malformed structured output blocks any new execution
        reset_resident_tick_timers(&state);
        fs::write(&bad_flag, "1").expect("flag");
        state.tick_resident_agents();
        let _ = fs::remove_file(&bad_flag);
        assert!(!launch_log.exists(), "Malformed LLM output must block execution");

        // 3. Global pause blocks execution
        reset_resident_tick_timers(&state);
        lock_or_recover(&state.resident_agent).runtime.global_paused = true;
        state.tick_resident_agents();
        assert!(!launch_log.exists(), "Paused state must block execution");
        lock_or_recover(&state.resident_agent).runtime.global_paused = false;

        // 4. Observe permission blocks execution AND unchanged-state re-tick does NOT repeat LLM inference
        reset_resident_tick_timers(&state);
        let _ = fs::remove_file(&llm_log);
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.find_by_id_mut(&pid_a).expect("a").resident_agent.permission = ResidentPermission::Observe;
            reg.find_by_id_mut(&pid_b).expect("b").resident_agent.permission = ResidentPermission::Observe;
        }
        state.tick_resident_agents();
        assert!(!launch_log.exists(), "Observe permission must block auto_resume");
        reset_resident_tick_timers(&state);
        state.tick_resident_agents();
        let llm_calls_observe = fs::read_to_string(&llm_log)
            .map(|s| s.lines().count())
            .unwrap_or(0);
        assert_eq!(
            llm_calls_observe, 1,
            "Unchanged state must not repeat LLM inference"
        );

        // 5. Restore AutoResume -> tick_resident_agents() runs LLM and launches in exact LLM order (q-second then q-first)
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.find_by_id_mut(&pid_a).expect("a").resident_agent.permission = ResidentPermission::AutoResume;
            reg.find_by_id_mut(&pid_b).expect("b").resident_agent.permission = ResidentPermission::AutoResume;
        }
        reset_resident_tick_timers(&state);
        let _ = fs::remove_file(&llm_log);
        state.tick_resident_agents();

        let llm_calls_after_run = fs::read_to_string(&llm_log)
            .map(|s| s.lines().count())
            .unwrap_or(0);
        assert_eq!(llm_calls_after_run, 1, "LLM should run once for changed state");

        let mut launches: Vec<String> = Vec::new();
        for _ in 0..60 {
            launches = fs::read_to_string(&launch_log)
                .unwrap_or_default()
                .lines()
                .map(ToString::to_string)
                .collect();
            if launches.len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(launches, vec!["q-second".to_string(), "q-first".to_string()]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_resident_tick_tracks_real_outcomes_pr_episodes_counter_evidence_and_rollback() {
        let root = make_temp_dir("chiasma-resident-accurate-growth");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state.chiasma_home_dir();

        let proj = ProjectRecord {
            id: "proj-acc".to_string(),
            space_id: "work".to_string(),
            name: "AccurateProj".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(repo.to_string_lossy().to_string()),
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
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: false,
                ..Default::default()
            },
        };
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.clear();
            reg.projects.push(proj.clone());
        }
        lock_or_recover(&state.harness_profile)
            .lessons
            .push(agent_kanban_core::harness2::HarnessLesson {
                id: "lesson-acc-1".to_string(),
                target_component: agent_kanban_core::harness2::HarnessComponentKind::Guardrails,
                trigger_source: "test".to_string(),
                summary: "完了間近を優先".to_string(),
                applied_patch: String::new(),
                created_at: "2026-12-16T00:00:00Z".to_string(),
            });

        // 1. Episode 1 on s1 (PR #10) at t=1000, repeated at t=1240 -> must count once, activate policy
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"quickSessions":[
                {"id":"s1","title":"Fix A","agent":"claude_code","status":"needs_decision","stopReason":"needs_input","linkedPrNumber":10,"summary":"確認待ち"}
            ]}"#,
        )
        .expect("write");
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            1000,
            &ResidentProjectPersisted::default(),
            &[],
        );
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            1240,
            &ResidentProjectPersisted::default(),
            &[],
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.chia.growth.metrics.human_prompt_count, 1);
            assert_eq!(mgr.chia.growth.policies.len(), 1);
            assert!(mgr.chia.growth.policies[0].active);
            assert!(mgr.chia.karte.entries.iter().any(|e| {
                e.category == crate::chia_karte::KarteCategory::ImprovableHabit
                    && e.topic == "parallel_task_load"
            }));
        }

        // 2. Episode 1 resolves at t=1300; then Episode 2 on same session with PR #11 at t=2000 -> must NOT be dropped
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":2,"quickSessions":[
                {"id":"s1","title":"Fix A","agent":"claude_code","status":"completed","finalStatus":"completed"}
            ]}"#,
        )
        .expect("write");
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            1300,
            &ResidentProjectPersisted::default(),
            &[],
        );
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":3,"quickSessions":[
                {"id":"s1","title":"Fix A","agent":"claude_code","status":"needs_decision","stopReason":"needs_input","linkedPrNumber":11,"summary":"別の確認待ち"}
            ]}"#,
        )
        .expect("write");
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            2000,
            &ResidentProjectPersisted::default(),
            &[],
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.chia.growth.metrics.human_prompt_count, 2);
        }

        // 3. Bot clean completion must NOT fabricate user Strength ("verification_first"),
        //    while counter-evidence on parallel_task_load lowers its confidence when converged cleanly.
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let before_conf = mgr
                .chia
                .karte
                .entries
                .iter()
                .find(|e| e.topic == "parallel_task_load")
                .map(|e| e.confidence)
                .unwrap_or(0.0);
            mgr.chia.bots.tasks.push(crate::chia_bots::ChiaBotTask {
                id: "bot-clean-1".to_string(),
                plan_id: String::new(),
                bot_id: "bot-1".to_string(),
                project_id: proj.id.clone(),
                session_id: "s1".to_string(),
                role: crate::chia_bots::ChiaBotRole::Qa,
                objective: "確認".to_string(),
                depends_on: Vec::new(),
                status: "completed".to_string(),
                retry_count: 0,
                required_permission: ResidentPermission::Observe,
                agent_override: None,
                execution_session_id: None,
                execution_pid: None,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: Some(2050),
                result_summary: Some("ok".to_string()),
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: 2100,
            });
            drop(mgr);

            fs::write(
                repo.join(".chiasma/workspace-state.json"),
                r#"{"workspaceSaveVersion":4,"quickSessions":[
                    {"id":"s2","title":"Near done","agent":"claude_code","status":"needs_decision","finalStatus":"no_diff_confirm","stopReason":"no_diff_confirm","summary":"マージ待ち"}
                ]}"#,
            )
            .expect("write");
            run_resident_project_tick(
                &state,
                &proj,
                &repo.to_string_lossy(),
                &chiasma_home,
                2200,
                &ResidentProjectPersisted::default(),
                &[],
            );
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(!mgr.chia.karte.entries.iter().any(|e| {
                e.category == crate::chia_karte::KarteCategory::Strength
                    && e.topic == "verification_first"
            }));
            let after_conf = mgr
                .chia
                .karte
                .entries
                .iter()
                .find(|e| e.topic == "parallel_task_load")
                .map(|e| e.confidence)
                .unwrap_or(0.0);
            assert!(
                after_conf < before_conf,
                "before={before_conf}, after={after_conf}, candidates={:?}, entries={:?}",
                mgr.chia.candidates.iter().map(|c| (&c.session_id, c.action_kind.as_str(), &c.stop_reason)).collect::<Vec<_>>(),
                mgr.chia.karte.entries
            );
        }

        // 4. Resident tick error_backoff is measured as execution failure and triggers policy rollback
        fs::write(repo.join(".chiasma").join("workspace-state.json"), "{invalid json").expect("corrupt");
        run_resident_project_tick(
            &state,
            &proj,
            &repo.to_string_lossy(),
            &chiasma_home,
            2300,
            &ResidentProjectPersisted::default(),
            &[],
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(
                mgr.runtime.projects.get(&proj.id).map(|r| r.last_outcome.as_str()),
                Some("error")
            );
            assert!(mgr.chia.growth.metrics.failure_rate_pct > 10);
            assert!(mgr.chia.growth.metrics.quality_score_pct < 90);
            assert!(mgr.chia.growth.policies[0].rolled_back);
            assert!(!mgr.chia.growth.policies[0].active);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_nine_plus_candidates_multi_permission_runs_only_llm_explicit_actions_in_order() {
        use std::os::unix::fs::PermissionsExt;
        let root = make_temp_dir("chiasma-resident-9plus-strict");
        let repo_obs = root.join("repo-obs");
        let repo_res = root.join("repo-res");
        let repo_fix = root.join("repo-fix");
        for r in [&repo_obs, &repo_res, &repo_fix] {
            fs::create_dir_all(r.join(".chiasma")).expect("mkdir");
            assert!(WorktreeManager::run_git(r, &["init"]).expect("git init").status.success());
            assert!(WorktreeManager::run_git(r, &["-c", "user.name=T", "-c", "user.email=t@e.com", "commit", "--allow-empty", "-m", "init"]).expect("commit").status.success());
        }
        let launch_log = root.join("launches.log");
        let prompt_log = root.join("prompts.log");
        let mock_bin = root.join("mock-bin");
        fs::create_dir_all(&mock_bin).expect("mock-bin");
        let mock_codex = mock_bin.join("codex");
        let script = format!(
            "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nif echo \"$ARGS\" | grep -q \"候補一覧\"; then\n  printf '%s\\n' \"$ARGS\" > \"{}\"\n  K9=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=s-9\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n  K3=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=s-3\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n  echo \"{{\\\"summary\\\":\\\"9番目と3番目のみ実行\\\",\\\"selectedCandidateKey\\\":\\\"$K9\\\",\\\"selectedSessionId\\\":\\\"s-9\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"s-9優先\\\",\\\"actions\\\":[{{\\\"candidateKey\\\":\\\"$K9\\\",\\\"sessionId\\\":\\\"s-9\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"9番目\\\"}},{{\\\"candidateKey\\\":\\\"$K3\\\",\\\"sessionId\\\":\\\"s-3\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"3番目\\\"}}]}}\"\n  exit 0\nfi\necho \"$CHIASMA_SESSION_ID\" >> \"{}\"\necho '{{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}'\necho '{{\"type\":\"turn.completed\"}}'\n",
            prompt_log.display(),
            launch_log.display()
        );
        fs::write(&mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");

        // 1 observe candidate + 4 auto_resume candidates + 4 auto_fix (disconnected) candidates = 9 candidates
        fs::write(
            repo_obs.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"quickSessions":[{"id":"s-1","title":"Obs1","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"}]}"#,
        ).expect("w1");
        fs::write(
            repo_res.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"quickSessions":[
                {"id":"s-2","title":"Res2","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"},
                {"id":"s-3","title":"Res3","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"},
                {"id":"s-4","title":"Res4","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"},
                {"id":"s-5","title":"Res5","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"}
            ]}"#,
        ).expect("w2");
        fs::write(
            repo_fix.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"quickSessions":[
                {"id":"s-6","title":"Fix6","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"},
                {"id":"s-7","title":"Fix7","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"},
                {"id":"s-8","title":"Fix8","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"},
                {"id":"s-9","title":"Fix9","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","summary":"接続確認中","worktreeMode":"current_branch"}
            ]}"#,
        ).expect("w3");

        let state = DesktopAppState::with_workspace_override(&repo_res.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.clear();
            for (pid, name, repo, perm) in [
                ("p-obs", "Obs", &repo_obs, ResidentPermission::Observe),
                ("p-res", "Res", &repo_res, ResidentPermission::AutoResume),
                ("p-fix", "Fix", &repo_fix, ResidentPermission::AutoFix),
            ] {
                reg.projects.push(ProjectRecord {
                    id: pid.to_string(),
                    space_id: "work".to_string(),
                    name: name.to_string(),
                    accent_color: "#60a5fa".to_string(),
                    primary_repo_path: Some(repo.to_string_lossy().to_string()),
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
                        enabled: true,
                        permission: perm,
                        auto_worktree_reclaim: false,
                        ..Default::default()
                    },
                });
            }
        }

        state.tick_resident_agents();

        let prompt_seen = fs::read_to_string(&prompt_log).expect("prompt log");
        for sid in ["s-1", "s-2", "s-3", "s-4", "s-5", "s-6", "s-7", "s-8", "s-9"] {
            assert!(prompt_seen.contains(&format!("sessionId={sid}")), "LLM must see {sid}");
        }

        let mut launches: Vec<String>;
        for _ in 0..60 {
            launches = fs::read_to_string(&launch_log)
                .unwrap_or_default()
                .lines()
                .map(ToString::to_string)
                .collect();
            if launches.len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        launches = fs::read_to_string(&launch_log)
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            launches,
            vec!["s-9".to_string(), "s-3".to_string()],
            "decision={:?}",
            lock_or_recover(&state.resident_agent).chia.decision
        );

        let _ = fs::remove_dir_all(&root);
    }

    fn setup_growth_outcome_test_env(
        name: &str,
    ) -> (PathBuf, PathBuf, PathBuf, PathBuf, DesktopAppState) {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir(name);
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        let fail_flag = root.join("fail.flag");
        let exec_log = root.join("exec.log");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::write(repo.join("README.md"), "init\n").expect("readme");
        assert!(crate::WorktreeManager::run_git(&repo, &["init", "-b", "main"]).expect("init").status.success());
        assert!(crate::WorktreeManager::run_git(&repo, &["add", "."]).expect("add").status.success());
        assert!(crate::WorktreeManager::run_git(
            &repo,
            &["-c", "user.name=T", "-c", "user.email=t@e.com", "commit", "-m", "init"]
        )
        .expect("commit")
        .status
        .success());

        let mock_codex = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nif echo \"$ARGS\" | grep -q \"候補一覧\"; then\n  if echo \"$ARGS\" | grep -q \"sessionId=s-fail\"; then\n    KF=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=s-fail\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n    echo \"{{\\\"summary\\\":\\\"plan\\\",\\\"selectedCandidateKey\\\":\\\"$KF\\\",\\\"selectedSessionId\\\":\\\"s-fail\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"retry\\\",\\\"actions\\\":[{{\\\"candidateKey\\\":\\\"$KF\\\",\\\"sessionId\\\":\\\"s-fail\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"retry\\\"}}]}}\"\n  elif echo \"$ARGS\" | grep -q \"sessionId=s-ok\"; then\n    KO=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=s-ok\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n    echo \"{{\\\"summary\\\":\\\"plan\\\",\\\"selectedCandidateKey\\\":\\\"$KO\\\",\\\"selectedSessionId\\\":\\\"s-ok\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"resume\\\",\\\"actions\\\":[{{\\\"candidateKey\\\":\\\"$KO\\\",\\\"sessionId\\\":\\\"s-ok\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"resume\\\"}}]}}\"\n  elif echo \"$ARGS\" | grep -q \"sessionId=s-prompt\"; then\n    KP=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=s-prompt\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n    echo \"{{\\\"summary\\\":\\\"prompt\\\",\\\"selectedCandidateKey\\\":\\\"$KP\\\",\\\"selectedSessionId\\\":\\\"s-prompt\\\",\\\"actionKind\\\":\\\"escalate_attention\\\",\\\"reason\\\":\\\"human decision\\\"}}\"\n  else\n    K0=$(printf '%s\\n' \"$ARGS\" | grep \"candidateKey=\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n    S0=$(printf '%s\\n' \"$ARGS\" | grep \"candidateKey=\" | sed -n 's/.*sessionId=\\([^ ]*\\).*/\\1/p' | head -n 1)\n    echo \"{{\\\"summary\\\":\\\"monitor\\\",\\\"selectedCandidateKey\\\":\\\"$K0\\\",\\\"selectedSessionId\\\":\\\"$S0\\\",\\\"actionKind\\\":\\\"monitor\\\",\\\"reason\\\":\\\"monitor\\\"}}\"\n  fi\n  exit 0\nfi\necho \"$CHIASMA_SESSION_ID\" >> \"{log}\"\nif [ -f \"{flag}\" ]; then\n  echo '{{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}'\n  echo '{{\"type\":\"turn.failed\",\"error\":{{\"message\":\"mock failure\"}}}}'\n  exit 1\nfi\necho '{{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}'\necho '{{\"type\":\"turn.completed\"}}'\n",
            log = exec_log.display(),
            flag = fail_flag.display(),
        );
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        fs::write(&mock_codex, script.replace("__PID__", &pid)).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        {
            let chiasma_home = state.chiasma_home_dir();
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("p");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoResume;
            let _ = reg.save(&chiasma_home);
        }
        (root, repo, fail_flag, exec_log, state)
    }

    fn wait_for_turn_settled(state: &DesktopAppState, sid: &str, expected_seq: u64) {
        for _ in 0..80 {
            if let Some(snap) = state.runner.snapshot(sid) {
                if snap.turn_seq >= expected_seq
                    && !matches!(snap.status, SessionStatus::Running | SessionStatus::AwaitingApproval)
                {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("turn {sid} seq {expected_seq} did not settle");
    }

    fn reset_tick_throttle(state: &DesktopAppState) {
        let mut mgr = lock_or_recover(&state.resident_agent);
        for rt in mgr.runtime.projects.values_mut() {
            rt.last_tick_epoch = 0;
        }
    }

    fn assert_auto_ok_zero_prompts(state: &DesktopAppState, repo: &Path) {
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-ok","title":"OK","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","worktreeMode":"current_branch","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"run"}]}
            ]}"#,
        )
        .expect("ws1");
        state.tick_resident_agents();
        wait_for_turn_settled(state, "s-ok", 1);
        reset_tick_throttle(state);
        state.tick_resident_agents();
        let mut mgr = lock_or_recover(&state.resident_agent);
        assert_eq!(mgr.chia.growth.observed_outcome_total, 1);
        assert_eq!(mgr.chia.growth.observed_rework_count, 0);
        assert_eq!(mgr.chia.growth.observed_failure_count, 0);
        assert_eq!(mgr.chia.growth.metrics.failure_rate_pct, 0);
        assert_eq!(mgr.chia.growth.metrics.rework_rate_pct, 0);
        assert_eq!(mgr.chia.growth.metrics.human_prompt_count, 0);
        mgr.chia.growth.policies.push(crate::chia_growth::ChiaPolicyAdjustment {
            id: "pol-test".to_string(),
            policy_key: "near_completion_boost".to_string(),
            description: "完了間近を優先".to_string(),
            rationale: "test".to_string(),
            active: true,
            rolled_back: false,
            rollback_reason: None,
            baseline_failure_rate_pct: 0,
            baseline_rework_rate_pct: 0,
            baseline_quality_pct: 100,
            near_completion_boost: 100,
            parallel_research_enabled: false,
            created_at_epoch: 100,
            updated_at_epoch: 100,
        });
    }

    fn assert_retry_fail_and_policy_rollback(
        state: &DesktopAppState,
        repo: &Path,
        fail_flag: &Path,
        exec_log: &Path,
    ) {
        fs::write(fail_flag, "1").expect("fail flag");
        let today = utc_date_key(crate::now_epoch_secs());
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            format!(
                r#"{{"workspaceSaveVersion":2,"epics":[],"quickSessions":[
                    {{"id":"s-fail","title":"Fail","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","worktreeMode":"current_branch","autoResumeState":{{"dateKey":"{today}","countToday":1,"lastStopReason":"rate_limit"}},"sessionLogs":[{{"id":"u2","role":"user","timestamp":"","content":"retry"}}]}}
                ]}}"#
            ),
        )
        .expect("ws2");
        reset_tick_throttle(state);
        state.tick_resident_agents();
        wait_for_turn_settled(state, "s-fail", 1);
        reset_tick_throttle(state);
        state.tick_resident_agents();
        reset_tick_throttle(state);
        state.tick_resident_agents();
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.chia.growth.observed_outcome_total, 2);
            assert_eq!(mgr.chia.growth.observed_rework_count, 1);
            assert_eq!(mgr.chia.growth.observed_failure_count, 1);
            assert_eq!(mgr.chia.growth.metrics.rework_rate_pct, 50);
            assert_eq!(mgr.chia.growth.metrics.failure_rate_pct, 50);
            assert_eq!(mgr.chia.growth.metrics.quality_score_pct, 25);
            let pol = mgr
                .chia
                .growth
                .policies
                .iter()
                .find(|p| p.policy_key == "near_completion_boost")
                .expect("pol");
            assert!(!pol.active && pol.rolled_back);
        }
        assert_eq!(fs::read_to_string(exec_log).expect("log").lines().count(), 2);
    }

    fn assert_prompt_episodes_across_restart(state: DesktopAppState, root: &Path, repo: &Path) {
        let before_prompt_count =
            lock_or_recover(&state.resident_agent).chia.growth.metrics.human_prompt_count;
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":3,"epics":[],"quickSessions":[
                {"id":"s-prompt","title":"Prompt","agent":"codex","stage":"needs_decision","status":"needs_decision","sessionLogs":[{"id":"u3","role":"user","timestamp":"","content":"decide"}]}
            ]}"#,
        )
        .expect("ws3");
        reset_tick_throttle(&state);
        state.tick_resident_agents();
        assert_eq!(
            lock_or_recover(&state.resident_agent).chia.growth.metrics.human_prompt_count,
            before_prompt_count + 1
        );
        reset_tick_throttle(&state);
        state.tick_resident_agents();
        assert_eq!(
            lock_or_recover(&state.resident_agent).chia.growth.metrics.human_prompt_count,
            before_prompt_count + 1
        );

        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":4,"epics":[],"quickSessions":[
                {"id":"s-prompt","title":"Prompt","agent":"codex","stage":"completed","status":"completed","sessionLogs":[{"id":"u3","role":"user","timestamp":"","content":"decide"}]}
            ]}"#,
        )
        .expect("ws4");
        reset_tick_throttle(&state);
        state.tick_resident_agents();
        drop(state);

        let restarted = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let mock_codex = root.join("bin/codex");
        if let Some(tc) = lock_or_recover(&restarted.toolchains).iter_mut().find(|t| t.id == "codex") {
            tc.available = true;
            tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
        }
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":5,"epics":[],"quickSessions":[
                {"id":"s-prompt","title":"Prompt","agent":"codex","stage":"needs_decision","status":"needs_decision","sessionLogs":[{"id":"u4","role":"user","timestamp":"","content":"decide again"}]}
            ]}"#,
        )
        .expect("ws5");
        reset_tick_throttle(&restarted);
        restarted.tick_resident_agents();
        assert_eq!(
            lock_or_recover(&restarted.resident_agent).chia.growth.metrics.human_prompt_count,
            before_prompt_count + 2
        );
    }

    #[test]
    fn test_tick_resident_agents_records_outcomes_retries_and_restart_prompt_episodes() {
        let (root, repo, fail_flag, exec_log, state) =
            setup_growth_outcome_test_env("chia-growth-outcomes-restart");
        assert_auto_ok_zero_prompts(&state, &repo);
        assert_retry_fail_and_policy_rollback(&state, &repo, &fail_flag, &exec_log);
        assert_prompt_episodes_across_restart(state, &root, &repo);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_paused_blocks_manual_evaluate_and_in_flight_pause_discards_llm_and_blocks_contradiction() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chia-pause-and-contradiction");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        let llm_log = root.join("llm.log");
        let exec_log = root.join("exec.log");
        let sleep_flag = root.join("sleep.flag");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::write(repo.join("README.md"), "init\n").expect("readme");
        assert!(crate::WorktreeManager::run_git(&repo, &["init", "-b", "main"]).expect("init").status.success());
        assert!(crate::WorktreeManager::run_git(&repo, &["add", "."]).expect("add").status.success());
        assert!(crate::WorktreeManager::run_git(
            &repo,
            &["-c", "user.name=T", "-c", "user.email=t@e.com", "commit", "-m", "init"]
        )
        .expect("commit")
        .status
        .success());
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-1","title":"S1","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","worktreeMode":"current_branch","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"run"}]}
            ]}"#,
        )
        .expect("ws");

        let mock_codex = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nif echo \"$ARGS\" | grep -q \"候補一覧\"; then\n  echo \"llm\" >> \"{llm}\"\n  if [ -f \"{sflag}\" ]; then\n    sleep 0.4\n  fi\n  K=$(printf '%s\\n' \"$ARGS\" | grep \"sessionId=s-1\" | sed -n 's/.*candidateKey=\\([^ ]*\\).*/\\1/p' | head -n 1)\n  echo \"{{\\\"summary\\\":\\\"contradict\\\",\\\"selectedCandidateKey\\\":\\\"$K\\\",\\\"selectedSessionId\\\":\\\"s-1\\\",\\\"actionKind\\\":\\\"monitor\\\",\\\"reason\\\":\\\"r\\\",\\\"actions\\\":[{{\\\"candidateKey\\\":\\\"$K\\\",\\\"sessionId\\\":\\\"s-1\\\",\\\"actionKind\\\":\\\"auto_resume\\\",\\\"reason\\\":\\\"r2\\\"}}]}}\"\n  exit 0\nfi\necho \"$CHIASMA_SESSION_ID\" >> \"{exec}\"\necho '{{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}'\necho '{{\"type\":\"turn.completed\"}}'\n",
            llm = llm_log.display(),
            sflag = sleep_flag.display(),
            exec = exec_log.display(),
        );
        fs::write(&mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");

        let state = std::sync::Arc::new(DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true));
        let pid = state.active_project_id();
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("p");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoResume;
        }

        // Seed candidate into attention queue via collect_only, then pause globally
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.attention_by_project.insert(
                pid.clone(),
                vec![ResidentAttentionItem {
                    project_id: pid.clone(),
                    project_name: "Repo".to_string(),
                    session_id: "s-1".to_string(),
                    kind: "quick".to_string(),
                    title: "S1".to_string(),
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
                }],
            );
            mgr.runtime.global_paused = true;
        }

        // 1. Manual evaluate_chia_now (POST /api/chia/evaluate) while globally paused -> 0 LLM calls
        let eval_paused = LocalBridgeServer::route_request(&state, "POST", "/api/chia/evaluate", "{}");
        assert!(eval_paused.contains(r#""state":"paused""#), "eval_paused={eval_paused}");
        assert_eq!(fs::read_to_string(&llm_log).unwrap_or_default().lines().count(), 0);

        // 2. Unpause, start LLM evaluation, and pause DURING inference -> result discarded & 0 execution
        lock_or_recover(&state.resident_agent).runtime.global_paused = false;
        fs::write(&sleep_flag, "1").expect("sleep flag");
        let st_bg = std::sync::Arc::clone(&state);
        let handle = std::thread::spawn(move || st_bg.evaluate_chia_now());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while fs::read_to_string(&llm_log).unwrap_or_default().lines().count() == 0
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        lock_or_recover(&state.resident_agent).runtime.global_paused = true;
        let in_flight_res = handle.join().expect("join");
        assert!(in_flight_res.contains(r#""state":"paused""#), "in_flight_res={in_flight_res}");
        assert!(lock_or_recover(&state.resident_agent).chia.candidates.iter().all(|c| !c.executable_autonomously));
        assert_eq!(fs::read_to_string(&llm_log).unwrap_or_default().lines().count(), 1);
        assert_eq!(fs::read_to_string(&exec_log).unwrap_or_default().lines().count(), 0);

        // 3. Unpause without sleep -> contradictory monitor vs auto_resume response is rejected & held
        let _ = fs::remove_file(&sleep_flag);
        lock_or_recover(&state.resident_agent).runtime.global_paused = false;
        reset_tick_throttle(&state);
        state.tick_resident_agents();
        assert_eq!(fs::read_to_string(&llm_log).unwrap_or_default().lines().count(), 2);
        assert_eq!(fs::read_to_string(&exec_log).unwrap_or_default().lines().count(), 0);
        assert!(lock_or_recover(&state.resident_agent).chia.candidates.iter().all(|c| !c.executable_autonomously));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_pr_rework_detection_is_scoped_to_target_event_and_deduped_across_restart() {
        let mut prev_pa = PrAutopilotStateDoc::default();
        prev_pa.attempts_by_key.insert("ci_failure@sha1".to_string(), 1);
        prev_pa.attempts_by_key.insert("review@sha1".to_string(), 2);
        prev_pa.attempts_by_key.insert("ci_failure@sha2".to_string(), 1);
        prev_pa.attempts_by_key.insert("review@sha2".to_string(), 1);

        // 1. Different trigger or different HEAD first attempt -> NOT rework (even though total attempts = 5)
        let (_, _, ci_sha2_rework) = pr_event_attempt_info(&prev_pa, "ci_failure", "sha2");
        let (_, _, review_sha2_rework) = pr_event_attempt_info(&prev_pa, "review", "sha2");
        assert!(!ci_sha2_rework, "別HEADの初回修正は手戻り扱いにならない");
        assert!(!review_sha2_rework, "別契機・別HEADの初回修正は手戻り扱いにならない");

        // 2. Retry on the SAME trigger + HEAD -> IS rework
        prev_pa.attempts_by_key.insert("ci_failure@sha2".to_string(), 2);
        let (event_key, event_attempts, ci_sha2_retry_rework) =
            pr_event_attempt_info(&prev_pa, "ci_failure", "sha2");
        assert_eq!(event_key, "ci_failure@sha2");
        assert_eq!(event_attempts, 2);
        assert!(ci_sha2_retry_rework, "同一修正の再試行は手戻りとして計上される");

        // 3. Growth outcome recording + restart deduplication
        let mut growth = crate::chia_growth::ChiaGrowthStore::default();
        let samples = vec![
            ResidentOutcomeSample {
                key: "pr-push-ok:p1:pr10:sha2".to_string(),
                is_rework: false,
                is_failure: false,
            },
            ResidentOutcomeSample {
                key: format!("pr-fix-escalated:p1:pr10:{event_key}:{event_attempts}"),
                is_rework: ci_sha2_retry_rework,
                is_failure: true,
            },
        ];
        apply_outcome_samples_to_growth(&mut growth, &samples);
        assert_eq!(growth.observed_outcome_total, 2);
        assert_eq!(growth.observed_rework_count, 1);
        assert_eq!(growth.observed_failure_count, 1);

        let restart_dir = make_temp_dir("chia-pr-rework-restart");
        growth.save(&restart_dir).expect("save growth");
        let mut restored = crate::chia_growth::ChiaGrowthStore::load(&restart_dir);
        let _ = fs::remove_dir_all(&restart_dir);
        apply_outcome_samples_to_growth(&mut restored, &samples);
        assert_eq!(restored.observed_outcome_total, 2);
        assert_eq!(restored.observed_rework_count, 1);
        assert_eq!(restored.observed_failure_count, 1);
    }

    #[test]
    fn test_chia_display_routes_never_invoke_llm_or_dispatch_tasks_and_emit_sync_mutations() {
        let root = make_temp_dir("chia-display-readonly");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        assert!(crate::WorktreeManager::run_git(&repo, &["init", "-b", "main"]).expect("init").status.success());

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoFix;
        }
        // Seed a queued bot task
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.bots.tasks.push(crate::chia_bots::ChiaBotTask {
                id: "t-ro-1".to_string(),
                plan_id: "plan-ro".to_string(),
                bot_id: "bot-ro".to_string(),
                project_id: pid.clone(),
                session_id: "s-ro".to_string(),
                role: crate::chia_bots::ChiaBotRole::Researcher,
                objective: "調査".to_string(),
                required_permission: crate::projects::ResidentPermission::AutoFix,
                agent_override: None,
                depends_on: Vec::new(),
                status: "queued".to_string(),
                paused_by_global: false,
                retry_count: 0,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                execution_session_id: None,
                execution_pid: None,
                turn_seq: None,
                started_at_epoch: None,
                result_summary: None,
                error_message: None,
                updated_at_epoch: 100,
            });
        }

        // Read-only display routes must NOT dispatch queued task or invoke LLM
        let status_raw = crate::server::LocalBridgeServer::route_request(&state, "GET", "/api/chia/status", "");
        let status_json = JsonValue::parse(&status_raw).expect("status json");
        assert_eq!(status_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert!(status_json.get("activity").is_some(), "activity field must be present");

        let bots_ro_raw = crate::server::LocalBridgeServer::route_request(
            &state,
            "GET",
            "/api/chia/bots?read_only=1",
            "",
        );
        let bots_ro_json = JsonValue::parse(&bots_ro_raw).expect("bots json");
        let task_status = bots_ro_json
            .get("tasks")
            .and_then(JsonValue::as_array)
            .and_then(|arr| arr.first())
            .and_then(|t| t.get("status"))
            .and_then(JsonValue::as_str);
        assert_eq!(task_status, Some("queued"), "read_only=1 must not dispatch queued tasks");

        // Pause toggle emits chia_activity_updated mutation for prompt UI sync
        let _ = crate::server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/pause",
            r#"{"paused":true}"#,
        );
        let mutations_raw = crate::server::LocalBridgeServer::route_request(
            &state,
            "GET",
            "/api/board/mutations?since_rev=0",
            "",
        );
        assert!(
            mutations_raw.contains("chia_activity_updated"),
            "mutations={mutations_raw}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_autonomous_run_tracking_separates_collection_from_execution_and_dedups_across_restart() {
        let root = make_temp_dir("chia-auto-track");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        assert!(crate::WorktreeManager::run_git(&repo, &["init", "-b", "main"]).expect("init").status.success());

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoFix;
        }

        // 1. Candidate-collection-only lock (`collecting_projects` / `coordinator_tick_active`) MUST NOT report executing
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.permitted_project_count = 1;
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
            mgr.coordinator_tick_active = true;
            mgr.collecting_projects.insert(pid.clone());
            let act = mgr.chia.build_activity_json_value(
                false,
                false,
                false,
                &mgr.in_flight_projects,
                1000,
            );
            assert_eq!(act.get("phase").and_then(JsonValue::as_str), Some("monitoring"));
            assert_eq!(act.get("isActive").and_then(JsonValue::as_bool), Some(false));
            mgr.collecting_projects.remove(&pid);
            mgr.coordinator_tick_active = false;
        }

        // 2. Real launched autonomous run -> in_flight_projects marks executing, then finalizes without duplication
        let run_ok = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:s-run-1:1"),
            growth_key: format!("auto-resume-outcome:{pid}:s-run-1:seq1"),
            is_rework: false,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "s-run-1".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "自動再開: テスト".to_string(),
            expected_turn_seq: 1,
            runner_instance_id: state.runner.instance_id().to_string(),
            started_at_epoch: 1000,
        };
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.in_flight_projects.insert(pid.clone());
            mgr.tracked_autonomous_runs.push(run_ok.clone());
            let act = mgr.chia.build_activity_json_value(
                false,
                false,
                false,
                &mgr.in_flight_projects,
                1005,
            );
            assert_eq!(act.get("phase").and_then(JsonValue::as_str), Some("executing"));

            DesktopAppState::finalize_tracked_run(
                &mut mgr,
                &run_ok,
                "completed",
                "自動再開が完了",
                false,
                1010,
            );
            mgr.tracked_autonomous_runs.clear();
            mgr.in_flight_projects.clear();
            let _ = mgr.chia.save(&state.chiasma_home_dir());
            assert_eq!(mgr.chia.history.len(), 1);
            assert_eq!(mgr.chia.history[0].outcome, "completed");
        }

        // 3. Simulated restart: re-finalizing same run_key must NOT duplicate history or growth observations
        let chiasma_home = state.chiasma_home_dir();
        let mut reloaded = ResidentAgentManager::load(&chiasma_home);
        DesktopAppState::finalize_tracked_run(
            &mut reloaded,
            &run_ok,
            "completed",
            "自動再開が完了",
            false,
            1020,
        );
        assert_eq!(reloaded.chia.history.len(), 1);

        // 4. Failed autonomous run surfaces waiting_human, NOT completed/success
        let run_fail = TrackedAutonomousRun {
            run_key: format!("auto_fix_pr:{pid}:s-run-2:2"),
            growth_key: format!("auto_fix_pr:{pid}:s-run-2:2"),
            is_rework: false,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "s-run-2".to_string(),
            action_kind: "auto_fix_pr".to_string(),
            summary: "PR #12 修正".to_string(),
            expected_turn_seq: 2,
            runner_instance_id: state.runner.instance_id().to_string(),
            started_at_epoch: 1030,
        };
        DesktopAppState::finalize_tracked_run(
            &mut reloaded,
            &run_fail,
            "failed",
            "PR #12 修正に失敗",
            true,
            1035,
        );
        let fail_act = reloaded.chia.build_activity_json_value(
            false,
            false,
            false,
            &reloaded.in_flight_projects,
            1040,
        );
        assert_eq!(fail_act.get("phase").and_then(JsonValue::as_str), Some("waiting_human"));
        assert_eq!(fail_act.get("isActive").and_then(JsonValue::as_bool), Some(false));

        let _ = fs::remove_dir_all(&root);
    }

    fn wait_runner_snapshot<F>(
        runner: &crate::LiveProcessRunner,
        session_id: &str,
        pred: F,
    ) -> agent_kanban_core::runner::SessionStreamSnapshot
    where
        F: Fn(&agent_kanban_core::runner::SessionStreamSnapshot) -> bool,
    {
        for _ in 0..100 {
            if let Some(snap) = runner.snapshot(session_id) {
                if pred(&snap) {
                    return snap;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("timed out waiting for runner snapshot for {session_id}");
    }

    fn setup_resident_test_state(prefix: &str) -> (PathBuf, PathBuf, DesktopAppState, String) {
        let root = make_temp_dir(prefix);
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        assert!(crate::WorktreeManager::run_git(&repo, &["init", "-b", "main"]).expect("init").status.success());
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("proj");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoFix;
        }
        (root, repo, state, pid)
    }

    #[test]
    fn test_reconcile_tracked_runs_approval_resume_and_auto_resume_dedup() {
        let (root, repo, state, pid) = setup_resident_test_state("chia-reconcile-apr");

        let approval_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/commandExecution/requestApproval","params":{"requestId":"apr-1","command":"cargo test","reason":"Verify"}}';
                   read line;
                   echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"APPROVAL_FLOW_OK"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":10}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process("sess-apr", crate::AgentKind::Codex, &approval_cmd, &[])
            .expect("spawn approval mock");
        let apr_snap = wait_runner_snapshot(&state.runner, "sess-apr", |s| {
            s.status == SessionStatus::AwaitingApproval
        });
        let run_apr = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:sess-apr:{}", apr_snap.turn_seq),
            growth_key: format!("auto-resume-outcome:{pid}:sess-apr:seq{}", apr_snap.turn_seq),
            is_rework: false,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "sess-apr".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "自動再開: 承認フロー".to_string(),
            expected_turn_seq: apr_snap.turn_seq,
            runner_instance_id: state.runner.instance_id().to_string(),
            started_at_epoch: 1000,
        };
        lock_or_recover(&state.resident_agent)
            .tracked_autonomous_runs
            .push(run_apr.clone());
        state.reconcile_tracked_autonomous_runs();
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.tracked_autonomous_runs.len(), 1);
            assert!(!mgr.in_flight_projects.contains(&pid));
            assert_eq!(mgr.chia.history.len(), 0);
            assert_eq!(mgr.chia.growth.observed_outcome_total, 0);
        }

        state
            .runner
            .respond_codex_approval("sess-apr", "apr-1", true)
            .expect("approve");
        wait_runner_snapshot(&state.runner, "sess-apr", |s| {
            s.status == SessionStatus::Completed
        });
        state.reconcile_tracked_autonomous_runs();
        state.reconcile_tracked_autonomous_runs();
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.tracked_autonomous_runs.is_empty());
            assert_eq!(mgr.chia.history.len(), 1);
            assert_eq!(mgr.chia.history[0].outcome, "completed");
            assert_eq!(mgr.chia.history[0].summary, "APPROVAL_FLOW_OK");
            assert_eq!(mgr.chia.growth.observed_outcome_total, 1);
            assert_eq!(mgr.chia.growth.observed_failure_count, 0);

            apply_outcome_samples_to_growth(
                &mut mgr.chia.growth,
                &[ResidentOutcomeSample {
                    key: run_apr.growth_key,
                    is_rework: false,
                    is_failure: false,
                }],
            );
            assert_eq!(mgr.chia.growth.observed_outcome_total, 1);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_reconcile_tracked_runs_rejects_mismatched_turn_seq_and_identifies_failure() {
        let (root, repo, state, pid) = setup_resident_test_state("chia-reconcile-seq");

        let ok_cmd_1 = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"TURN1_REPLY"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        let ok_cmd_2 = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"TURN2_OTHER_REPLY"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process("sess-seq", crate::AgentKind::Codex, &ok_cmd_1, &[])
            .expect("spawn turn 1");
        let seq1_snap = wait_runner_snapshot(&state.runner, "sess-seq", |s| {
            s.status == SessionStatus::Completed
        });
        state
            .runner
            .spawn_session_process("sess-seq", crate::AgentKind::Codex, &ok_cmd_2, &[])
            .expect("spawn turn 2");
        let seq2_snap = wait_runner_snapshot(&state.runner, "sess-seq", |s| {
            s.turn_seq > seq1_snap.turn_seq && s.status == SessionStatus::Completed
        });
        assert!(seq2_snap.turn_seq > seq1_snap.turn_seq);

        lock_or_recover(&state.resident_agent)
            .tracked_autonomous_runs
            .push(TrackedAutonomousRun {
                run_key: format!("auto_fix_pr:{pid}:sess-seq:{}", seq1_snap.turn_seq),
                growth_key: format!("auto_fix_pr:{pid}:sess-seq:{}", seq1_snap.turn_seq),
                is_rework: false,
                project_id: pid.clone(),
                project_name: "repo".to_string(),
                session_id: "sess-seq".to_string(),
                action_kind: "auto_fix_pr".to_string(),
                summary: "PR #55 修正".to_string(),
                expected_turn_seq: seq1_snap.turn_seq,
                runner_instance_id: state.runner.instance_id().to_string(),
                started_at_epoch: 1010,
            });
        state.reconcile_tracked_autonomous_runs();
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.chia.history.len(), 1);
            assert_eq!(mgr.chia.history[0].outcome, "interrupted");
            assert!(!mgr.chia.history[0].summary.contains("TURN2_OTHER_REPLY"));
            assert_eq!(mgr.chia.growth.observed_outcome_total, 1);
            assert_eq!(mgr.chia.growth.observed_failure_count, 1);
        }

        let fail_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"turn/failed","params":{"message":"lint failed"}}'; exit 1"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process("sess-fail", crate::AgentKind::Codex, &fail_cmd, &[])
            .expect("spawn fail");
        let fail_snap = wait_runner_snapshot(&state.runner, "sess-fail", |s| {
            matches!(s.status, SessionStatus::Failed | SessionStatus::Completed)
        });
        assert_eq!(fail_snap.status, SessionStatus::Failed);
        lock_or_recover(&state.resident_agent)
            .tracked_autonomous_runs
            .push(TrackedAutonomousRun {
                run_key: format!("auto_fix_pr:{pid}:sess-fail:{}", fail_snap.turn_seq),
                growth_key: format!("auto_fix_pr:{pid}:sess-fail:{}", fail_snap.turn_seq),
                is_rework: false,
                project_id: pid,
                project_name: "repo".to_string(),
                session_id: "sess-fail".to_string(),
                action_kind: "auto_fix_pr".to_string(),
                summary: "PR #56 修正".to_string(),
                expected_turn_seq: fail_snap.turn_seq,
                runner_instance_id: state.runner.instance_id().to_string(),
                started_at_epoch: 1020,
            });
        state.reconcile_tracked_autonomous_runs();
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.chia.history.len(), 2);
            let latest = mgr.chia.history.first().expect("latest");
            assert_eq!(latest.outcome, "failed");
            assert_eq!(mgr.chia.growth.observed_outcome_total, 2);
            assert_eq!(mgr.chia.growth.observed_failure_count, 2);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_reconcile_tracked_runs_restores_across_restart_and_finalizes_lost_run() {
        let (root, repo, state, pid) = setup_resident_test_state("chia-reconcile-restart");
        let chiasma_home = state.chiasma_home_dir();
        let proj = lock_or_recover(&state.project_registry)
            .find_by_id(&pid)
            .expect("proj")
            .clone();
        let restart_run = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:sess-lost:4"),
            growth_key: format!("auto-resume-outcome:{pid}:sess-lost:seq4"),
            is_rework: true,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "sess-lost".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "自動再開: 再起動テスト".to_string(),
            expected_turn_seq: 4,
            runner_instance_id: state.runner.instance_id().to_string(),
            started_at_epoch: 1030,
        };
        record_planned_execution_outcome(
            &state,
            &proj,
            &chiasma_home,
            "sess-lost",
            "auto_resume",
            Some("自動再開: 再起動テスト"),
            &[],
            Some(restart_run),
            &[],
            1030,
            false,
        );

        let state_restarted = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut reg = lock_or_recover(&state_restarted.project_registry);
            if let Some(p) = reg.find_by_id_mut(&pid) {
                p.resident_agent.enabled = true;
                p.resident_agent.permission = ResidentPermission::AutoFix;
            }
        }
        {
            let mgr = lock_or_recover(&state_restarted.resident_agent);
            assert_eq!(mgr.tracked_autonomous_runs.len(), 1);
            assert_eq!(mgr.tracked_autonomous_runs[0].session_id, "sess-lost");
        }
        state_restarted.tick_resident_agents_inner(None);
        {
            let mgr = lock_or_recover(&state_restarted.resident_agent);
            assert!(mgr.tracked_autonomous_runs.is_empty());
            assert_eq!(mgr.chia.history.len(), 1);
            assert_eq!(mgr.chia.history[0].outcome, "interrupted");
            assert_eq!(mgr.chia.growth.observed_outcome_total, 1);
            assert_eq!(mgr.chia.growth.observed_failure_count, 1);
            assert_eq!(mgr.chia.growth.observed_rework_count, 1);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_multi_pr_push_outcomes_propagate_without_dropping_or_key_collision() {
        let root = make_temp_dir("chia-multi-pr-push");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        assert!(crate::WorktreeManager::run_git(&repo, &["init", "-b", "main"]).expect("init").status.success());

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let pid = state.active_project_id();
        let chiasma_home = state.chiasma_home_dir();
        let proj = lock_or_recover(&state.project_registry)
            .find_by_id(&pid)
            .expect("proj")
            .clone();

        let mut tick_ctx = ProjectTickContext::default();
        tick_ctx.finalized_outcomes.push(FinalizedOutcomeRecord {
            key: format!("pr-push-ok:{pid}:pr201:sha201"),
            session_id: "sess-multi".to_string(),
            action_kind: "auto_fix_pr".to_string(),
            summary: "PR #201 修正を push".to_string(),
            outcome_str: "completed".to_string(),
        });
        tick_ctx.outcome_samples.push(ResidentOutcomeSample {
            key: format!("pr-push-ok:{pid}:pr201:sha201"),
            is_rework: false,
            is_failure: false,
        });
        tick_ctx.finalized_outcomes.push(FinalizedOutcomeRecord {
            key: format!("pr-push-fail:{pid}:pr202:sha202"),
            session_id: "sess-multi".to_string(),
            action_kind: "auto_fix_pr".to_string(),
            summary: "PR #202 の push に失敗: rejected".to_string(),
            outcome_str: "failed".to_string(),
        });
        tick_ctx.outcome_samples.push(ResidentOutcomeSample {
            key: format!("pr-push-fail:{pid}:pr202:sha202"),
            is_rework: true,
            is_failure: true,
        });

        // Simulate candidate-collection path recording both growth samples and all finalized outcomes
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            apply_outcome_samples_to_growth(&mut mgr.chia.growth, &tick_ctx.outcome_samples);
            record_finalized_outcomes(&mut mgr, &proj, &tick_ctx.finalized_outcomes, 2000);
            assert_eq!(mgr.chia.history.len(), 2);
            assert_eq!(mgr.chia.growth.observed_outcome_total, 2);
            assert_eq!(mgr.chia.growth.observed_failure_count, 1);
            assert_eq!(mgr.chia.growth.observed_rework_count, 1);
            let _ = mgr.chia.save(&chiasma_home);
        }

        // Across restart, re-recording the exact same keys must remain deduplicated
        let mut reloaded = ResidentAgentManager::load(&chiasma_home);
        apply_outcome_samples_to_growth(&mut reloaded.chia.growth, &tick_ctx.outcome_samples);
        record_finalized_outcomes(&mut reloaded, &proj, &tick_ctx.finalized_outcomes, 2010);
        assert_eq!(reloaded.chia.history.len(), 2);
        assert_eq!(reloaded.chia.growth.observed_outcome_total, 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restart_reused_turn_seq_records_separately_and_isolates_old_tracking() {
        let (root, repo, state1, pid) = setup_resident_test_state("chia-restart-seq-reuse");
        let chiasma_home = state1.chiasma_home_dir();
        let rid1 = state1.runner.instance_id().to_string();

        let cmd1 = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"BOOT1_TURN1_OK"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state1
            .runner
            .spawn_session_process("sess-reused", crate::AgentKind::Codex, &cmd1, &[])
            .expect("spawn boot1");
        let snap1 = wait_runner_snapshot(&state1.runner, "sess-reused", |s| {
            s.status == SessionStatus::Completed
        });
        assert_eq!(snap1.turn_seq, 1);

        let run_boot1 = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:sess-reused:{rid1}:{}", snap1.turn_seq),
            growth_key: format!("auto-resume-outcome:{pid}:sess-reused:{rid1}:seq{}", snap1.turn_seq),
            is_rework: false,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "sess-reused".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "自動再開: Boot1".to_string(),
            expected_turn_seq: snap1.turn_seq,
            runner_instance_id: rid1.clone(),
            started_at_epoch: 2000,
        };
        lock_or_recover(&state1.resident_agent)
            .tracked_autonomous_runs
            .push(run_boot1.clone());
        state1.reconcile_tracked_autonomous_runs();
        // Duplicate notification on same execution must still be ignored
        {
            let mut mgr = lock_or_recover(&state1.resident_agent);
            DesktopAppState::finalize_tracked_run(
                &mut mgr,
                &run_boot1,
                "completed",
                "BOOT1_TURN1_OK",
                false,
                2005,
            );
            apply_outcome_samples_to_growth(
                &mut mgr.chia.growth,
                &[ResidentOutcomeSample {
                    key: run_boot1.growth_key.clone(),
                    is_rework: false,
                    is_failure: false,
                }],
            );
            assert_eq!(mgr.chia.history.len(), 1);
            assert_eq!(mgr.chia.growth.observed_outcome_total, 1);
            let _ = mgr.chia.save(&chiasma_home);
        }

        // Simulate restart: new LiveProcessRunner (turn_seq resets to 1, new runner_instance_id)
        let state2 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let rid2 = state2.runner.instance_id().to_string();
        assert_ne!(rid1, rid2);

        let cmd2 = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"BOOT2_TURN1_OK"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state2
            .runner
            .spawn_session_process("sess-reused", crate::AgentKind::Codex, &cmd2, &[])
            .expect("spawn boot2");
        let snap2 = wait_runner_snapshot(&state2.runner, "sess-reused", |s| {
            s.status == SessionStatus::Completed
        });
        assert_eq!(snap2.turn_seq, 1);

        let run_boot2 = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:sess-reused:{rid2}:{}", snap2.turn_seq),
            growth_key: format!("auto-resume-outcome:{pid}:sess-reused:{rid2}:seq{}", snap2.turn_seq),
            is_rework: false,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "sess-reused".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "自動再開: Boot2".to_string(),
            expected_turn_seq: snap2.turn_seq,
            runner_instance_id: rid2,
            started_at_epoch: 2010,
        };
        lock_or_recover(&state2.resident_agent)
            .tracked_autonomous_runs
            .push(run_boot2);
        state2.reconcile_tracked_autonomous_runs();
        {
            let mgr = lock_or_recover(&state2.resident_agent);
            assert_eq!(mgr.chia.history.len(), 2);
            assert_eq!(mgr.chia.history[0].summary, "BOOT2_TURN1_OK");
            assert_eq!(mgr.chia.growth.observed_outcome_total, 2);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restart_isolates_old_tracking_and_pr_last_action_from_new_turn_seq() {
        let (root, repo, state1, pid) = setup_resident_test_state("chia-restart-isolate");
        let rid1 = state1.runner.instance_id().to_string();

        let state3 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let cmd2 = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"BOOT2_TURN1_OK"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state3
            .runner
            .spawn_session_process("sess-stale", crate::AgentKind::Codex, &cmd2, &[])
            .expect("spawn boot3 stale");
        let stale_snap = wait_runner_snapshot(&state3.runner, "sess-stale", |s| {
            s.status == SessionStatus::Completed
        });
        assert_eq!(stale_snap.turn_seq, 1);
        lock_or_recover(&state3.resident_agent)
            .tracked_autonomous_runs
            .push(TrackedAutonomousRun {
                run_key: format!("auto_fix_pr:{pid}:sess-stale:{rid1}:1"),
                growth_key: format!("auto_fix_pr:{pid}:sess-stale:{rid1}:1"),
                is_rework: false,
                project_id: pid,
                project_name: "repo".to_string(),
                session_id: "sess-stale".to_string(),
                action_kind: "auto_fix_pr".to_string(),
                summary: "PR #99 修正".to_string(),
                expected_turn_seq: 1,
                runner_instance_id: rid1.clone(),
                started_at_epoch: 2001,
            });
        state3.reconcile_tracked_autonomous_runs();
        {
            let mgr = lock_or_recover(&state3.resident_agent);
            assert_eq!(mgr.chia.history.len(), 1);
            assert_eq!(mgr.chia.history[0].outcome, "interrupted");
            assert!(!mgr.chia.history[0].summary.contains("BOOT2_TURN1_OK"));
            assert_eq!(mgr.chia.growth.observed_outcome_total, 1);
        }

        // Old PrLastAction from Boot1 must also be rejected as Interrupted on Boot3
        let scan_target = SessionScanTarget {
            session_id: "sess-stale".to_string(),
            kind: "quick".to_string(),
            epic_id: None,
            epic_name: None,
            title: "t".to_string(),
            agent_slug: "codex".to_string(),
            model_variant: None,
            approval_mode: None,
            external_session_id: None,
            worktree_path: Some(repo.to_string_lossy().to_string()),
            worktree_branch: Some("main".to_string()),
            worktree_mode: None,
            base_branch: "main".to_string(),
            pr_number: None,
            pr_url: None,
            open_prs: Vec::new(),
            merged_prs: Vec::new(),
            open_issue_numbers: Vec::new(),
            pr_autopilot_mode: "auto_fix".to_string(),
            pr_autopilot_state_json: None,
            stop_reason: String::new(),
            manually_stopped: false,
            has_pending_approval: false,
            question_summary: String::new(),
            has_queued_turn: false,
            auto_resume_count_today: 0,
            auto_resume_date_key: String::new(),
            auto_resume_last_reason: String::new(),
            auto_resume_last_attempt_ms: 0,
            auto_resume_escalated: false,
            blocked_work_count: 0,
        };
        let old_la = crate::resident_pr::PrLastAction {
            kind: "enqueue_fix".to_string(),
            trigger: "ci_failure".to_string(),
            head_sha: "sha-old".to_string(),
            at_epoch: 2000,
            local_head_sha: None,
            pr_number: Some(99),
            repo_path: Some(repo.to_string_lossy().to_string()),
            turn_seq: Some(1),
            runner_instance_id: Some(rid1),
        };
        let outcome = evaluate_fix_turn_outcome(
            &state3,
            &repo.to_string_lossy(),
            &scan_target,
            99,
            "sha-old",
            &old_la,
        );
        assert!(matches!(outcome, FixTurnOutcome::Interrupted { .. }));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_activity_targets_actual_running_and_approval_runs_over_monitoring_top_candidate() {
        let (root, repo, state, pid) = setup_resident_test_state("chia-activity-target-sync");
        let rid = state.runner.instance_id().to_string();

        // Spawn sess-b (running) and sess-b2 (awaiting_approval)
        let running_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "sleep 2".to_string()],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        let apr_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/commandExecution/requestApproval","params":{"requestId":"apr-b2","command":"cargo test","reason":"Verify"}}'; read line"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process("sess-b", crate::AgentKind::Codex, &running_cmd, &[])
            .expect("spawn sess-b");
        state
            .runner
            .spawn_session_process("sess-b2", crate::AgentKind::Codex, &apr_cmd, &[])
            .expect("spawn sess-b2");
        let snap_b = wait_runner_snapshot(&state.runner, "sess-b", |s| s.status == SessionStatus::Running);
        let snap_b2 = wait_runner_snapshot(&state.runner, "sess-b2", |s| {
            s.status == SessionStatus::AwaitingApproval
        });

        let run_b = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:sess-b:{rid}:{}", snap_b.turn_seq),
            growth_key: format!("auto-resume-outcome:{pid}:sess-b:{rid}:seq{}", snap_b.turn_seq),
            is_rework: false,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "sess-b".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "自動再開: セッションB".to_string(),
            expected_turn_seq: snap_b.turn_seq,
            runner_instance_id: rid.clone(),
            started_at_epoch: 3000,
        };
        let run_b2 = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:sess-b2:{rid}:{}", snap_b2.turn_seq),
            growth_key: format!("auto-resume-outcome:{pid}:sess-b2:{rid}:seq{}", snap_b2.turn_seq),
            is_rework: false,
            project_id: pid.clone(),
            project_name: "repo".to_string(),
            session_id: "sess-b2".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "自動再開: セッションB2".to_string(),
            expected_turn_seq: snap_b2.turn_seq,
            runner_instance_id: rid,
            started_at_epoch: 3001,
        };

        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.permitted_project_count = 1;
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Acting;
            let cand_a = crate::chia::ChiaCandidate {
                project_id: pid.clone(),
                project_name: "repo".to_string(),
                session_id: "sess-a".to_string(),
                kind: "quick".to_string(),
                epic_id: None,
                epic_name: None,
                title: "セッションA (監視のみ)".to_string(),
                permission: "observe".to_string(),
                action_kind: crate::chia::ChiaActionKind::Monitor,
                executable_autonomously: false,
                reason: "セッションAは監視のみ".to_string(),
                factors: crate::chia::ChiaPriorityFactors::default(),
                pr_number: None,
                pr_url: None,
                stop_reason: "needs_input".to_string(),
                blocked_work_count: 1,
                waiting_ms: 0,
            };
            let cand_b = crate::chia::ChiaCandidate {
                project_id: pid.clone(),
                project_name: "repo".to_string(),
                session_id: "sess-b".to_string(),
                kind: "quick".to_string(),
                epic_id: None,
                epic_name: None,
                title: "セッションBタイトル".to_string(),
                permission: "auto_resume".to_string(),
                action_kind: crate::chia::ChiaActionKind::AutoResume,
                executable_autonomously: true,
                reason: "セッションBを再開中".to_string(),
                factors: crate::chia::ChiaPriorityFactors::default(),
                pr_number: None,
                pr_url: None,
                stop_reason: "disconnected".to_string(),
                blocked_work_count: 1,
                waiting_ms: 0,
            };
            mgr.chia.decision.top_candidate = Some(cand_a.clone());
            mgr.chia.candidates = vec![cand_a, cand_b];
            mgr.in_flight_projects.insert(pid.clone());
            mgr.tracked_autonomous_runs = vec![run_b, run_b2.clone()];
        }

        let runs_snap = lock_or_recover(&state.resident_agent).tracked_autonomous_runs.clone();
        let active_runs = state.collect_active_run_summaries(&runs_snap);
        assert_eq!(active_runs.len(), 2);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            let act = mgr.chia.build_activity_json_value_with_runs(
                false,
                false,
                false,
                &mgr.in_flight_projects,
                &active_runs,
                3005,
            );
            assert_eq!(act.get("phase").and_then(JsonValue::as_str), Some("executing"));
            assert_eq!(act.get("targetSessionId").and_then(JsonValue::as_str), Some("sess-b"));
            assert_eq!(act.get("targetTitle").and_then(JsonValue::as_str), Some("セッションBタイトル"));
            assert_eq!(act.get("rationale").and_then(JsonValue::as_str), Some("セッションBを再開中"));
        }

        // Now sess-b completes while sess-b2 remains awaiting_approval
        let _ = state.runner.kill_session("sess-b");
        wait_runner_snapshot(&state.runner, "sess-b", |s| s.status != SessionStatus::Running);
        state.reconcile_tracked_autonomous_runs();

        let runs_after = lock_or_recover(&state.resident_agent).tracked_autonomous_runs.clone();
        let active_after = state.collect_active_run_summaries(&runs_after);
        assert_eq!(active_after.len(), 1);
        assert_eq!(active_after[0].session_id, "sess-b2");
        assert_eq!(active_after[0].status, "awaiting_approval");
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
            let act_wait = mgr.chia.build_activity_json_value_with_runs(
                false,
                false,
                false,
                &mgr.in_flight_projects,
                &active_after,
                3010,
            );
            assert_eq!(act_wait.get("phase").and_then(JsonValue::as_str), Some("waiting_human"));
            assert_eq!(act_wait.get("targetSessionId").and_then(JsonValue::as_str), Some("sess-b2"));
        }

        let _ = state.runner.kill_session("sess-b2");
        let _ = fs::remove_dir_all(&root);
    }

    fn spawn_completed_codex_mock(state: &DesktopAppState, repo: &Path, session_id: &str) {
        let ok_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"NEW_BOOT_COMPLETED"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process(session_id, crate::AgentKind::Codex, &ok_cmd, &[])
            .expect("spawn mock");
        let snap = wait_runner_snapshot(&state.runner, session_id, |s| {
            s.status == SessionStatus::Completed
        });
        assert_eq!(snap.turn_seq, 1);
    }

    #[test]
    fn test_legacy_unidentified_tracked_run_and_auto_resume_interrupted() {
        let (root, repo, state, pid) = setup_resident_test_state("chia-legacy-unid-run");
        let chiasma_home = state.chiasma_home_dir();
        let rid = state.runner.instance_id().to_string();
        spawn_completed_codex_mock(&state, &repo, "sess-legacy");

        // 1. Legacy TrackedAutonomousRun JSON without runnerInstanceId -> must be interrupted, NOT completed
        let legacy_runtime = format!(
            r#"{{"schemaVersion":1,"globalPaused":false,"projects":{{}},"attentionWaitStartedAt":{{}},"trackedAutonomousRuns":[{{"runKey":"auto_resume:{pid}:sess-legacy:1","growthKey":"auto-resume-outcome:{pid}:sess-legacy:seq1","isRework":false,"projectId":"{pid}","projectName":"repo","sessionId":"sess-legacy","actionKind":"auto_resume","summary":"旧版再開","expectedTurnSeq":1,"startedAtEpoch":1000}}]}}"#
        );
        fs::write(ResidentRuntimeStore::file_path(&chiasma_home), legacy_runtime).expect("write runtime");
        let loaded_rt = ResidentRuntimeStore::load(&chiasma_home);
        assert_eq!(loaded_rt.tracked_autonomous_runs.len(), 1);
        assert!(loaded_rt.tracked_autonomous_runs[0].runner_instance_id.is_empty());
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.tracked_autonomous_runs = loaded_rt.tracked_autonomous_runs;
        }
        state.reconcile_tracked_autonomous_runs();
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.tracked_autonomous_runs.is_empty());
            assert_eq!(mgr.chia.history.len(), 1);
            assert_eq!(mgr.chia.history[0].outcome, "interrupted");
            assert!(!mgr.chia.history[0].summary.contains("NEW_BOOT_COMPLETED"));
        }

        // 2. Legacy autoResumeState without pendingRunnerInstanceId -> safely clears and marks failure
        let ws_legacy = r#"{"workspaceSaveVersion":1,"quickSessions":[{"id":"sess-legacy","title":"Legacy","agent":"codex","status":"needs_decision","finalStatus":"disconnected","stopReason":"disconnected","autoResumeState":{"dateKey":"2026-12-16","countToday":1,"lastStopReason":"disconnected","escalatedToHuman":false,"pendingTurnSeq":1}}],"epics":[]}"#;
        fs::write(repo.join(".chiasma/workspace-state.json"), ws_legacy).expect("write ws");
        let parsed_ws = JsonValue::parse(ws_legacy).expect("parse ws");
        let mut samples = Vec::new();
        assert!(reconcile_pending_auto_resumes_for_project_with_outcomes(
            &state,
            &pid,
            &repo.to_string_lossy(),
            &parsed_ws,
            &mut samples,
        ));
        assert_eq!(samples.len(), 1);
        assert!(samples[0].is_failure);
        let after_ws = JsonValue::parse(
            &fs::read_to_string(repo.join(".chiasma/workspace-state.json")).expect("read ws"),
        )
        .expect("parse after");
        assert!(after_ws.pointer("/quickSessions/0/autoResumeState/pendingTurnSeq").is_none());
        assert_eq!(
            after_ws.pointer("/quickSessions/0/autoResumeState/escalatedToHuman").and_then(JsonValue::as_bool),
            Some(true)
        );

        // 3. Identified regular run records once and deduplicates repeat observations
        let reg_run = TrackedAutonomousRun {
            run_key: format!("auto_resume:{pid}:sess-legacy:{rid}:1"),
            growth_key: format!("auto-resume-outcome:{pid}:sess-legacy:{rid}:seq1"),
            is_rework: false,
            project_id: pid,
            project_name: "repo".to_string(),
            session_id: "sess-legacy".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "正規再開".to_string(),
            expected_turn_seq: 1,
            runner_instance_id: rid,
            started_at_epoch: 1050,
        };
        lock_or_recover(&state.resident_agent)
            .tracked_autonomous_runs
            .push(reg_run.clone());
        state.reconcile_tracked_autonomous_runs();
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            DesktopAppState::finalize_tracked_run(&mut mgr, &reg_run, "completed", "NEW_BOOT_COMPLETED", false, 1055);
            assert_eq!(mgr.chia.history.len(), 2);
            assert_eq!(mgr.chia.history[0].outcome, "completed");
            assert_eq!(mgr.chia.growth.observed_outcome_total, 2);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_legacy_unidentified_pr_last_action_blocks_push_and_allows_verified() {
        let (root, repo, state, _pid) = setup_resident_test_state("chia-legacy-unid-pr");
        let rid = state.runner.instance_id().to_string();

        assert!(WorktreeManager::run_git(&repo, &["config", "user.name", "Test"]).expect("cfg").status.success());
        assert!(WorktreeManager::run_git(&repo, &["config", "user.email", "t@example.com"]).expect("cfg").status.success());
        fs::write(repo.join("a.txt"), "v1\n").expect("write");
        assert!(WorktreeManager::run_git(&repo, &["add", "."]).expect("add").status.success());
        assert!(WorktreeManager::run_git(&repo, &["commit", "-m", "v1"]).expect("commit").status.success());
        let sha1 = String::from_utf8_lossy(
            &WorktreeManager::run_git(&repo, &["rev-parse", "HEAD"]).expect("sha1").stdout,
        )
        .trim()
        .to_string();
        fs::write(repo.join("a.txt"), "v2\n").expect("write");
        assert!(WorktreeManager::run_git(&repo, &["add", "."]).expect("add").status.success());
        assert!(WorktreeManager::run_git(&repo, &["commit", "-m", "v2"]).expect("commit").status.success());

        let ok_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"NEW_BOOT_COMPLETED"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process("sess-legacy", crate::AgentKind::Codex, &ok_cmd, &[])
            .expect("spawn sess-legacy");
        let snap = wait_runner_snapshot(&state.runner, "sess-legacy", |s| {
            s.status == SessionStatus::Completed
        });
        assert_eq!(snap.turn_seq, 1);

        let legacy_pa_json = JsonValue::parse(&format!(
            r#"{{"handledCommentIds":[],"attemptsByKey":{{}},"streakByTrigger":{{}},"dailyDateKey":"2026-12-16","dailyCountByTrigger":{{}},"lastHeadSha":"{sha1}","status":"修正中","lastAction":{{"kind":"enqueue_fix","trigger":"ci_failure","headSha":"{sha1}","at":1000,"localHeadSha":"{sha1}","prNumber":77,"repoPath":"{}","turnSeq":1}}}}"#,
            repo.to_string_lossy()
        ))
        .expect("parse legacy pa");
        let legacy_pa = crate::resident_pr::PrAutopilotStateDoc::from_json(Some(&legacy_pa_json), "2026-12-16");
        let legacy_la = legacy_pa.last_action.expect("last_action");
        assert!(legacy_la.runner_instance_id.is_none());
        let scan_target = SessionScanTarget {
            session_id: "sess-legacy".to_string(),
            kind: "quick".to_string(),
            epic_id: None,
            epic_name: None,
            title: "Legacy".to_string(),
            agent_slug: "codex".to_string(),
            model_variant: None,
            approval_mode: None,
            external_session_id: None,
            worktree_path: Some(repo.to_string_lossy().to_string()),
            worktree_branch: Some("main".to_string()),
            worktree_mode: Some("worktree".to_string()),
            base_branch: "main".to_string(),
            pr_number: Some(77),
            pr_url: None,
            open_prs: Vec::new(),
            merged_prs: Vec::new(),
            open_issue_numbers: Vec::new(),
            pr_autopilot_mode: "auto_fix".to_string(),
            pr_autopilot_state_json: None,
            stop_reason: String::new(),
            manually_stopped: false,
            has_pending_approval: false,
            question_summary: String::new(),
            has_queued_turn: false,
            auto_resume_count_today: 0,
            auto_resume_date_key: String::new(),
            auto_resume_last_reason: String::new(),
            auto_resume_last_attempt_ms: 0,
            auto_resume_escalated: false,
            blocked_work_count: 0,
        };
        assert!(matches!(
            evaluate_fix_turn_outcome(&state, &repo.to_string_lossy(), &scan_target, 77, &sha1, &legacy_la),
            FixTurnOutcome::Interrupted { .. }
        ));

        let verified_la = crate::resident_pr::PrLastAction {
            runner_instance_id: Some(rid),
            ..legacy_la
        };
        assert!(matches!(
            evaluate_fix_turn_outcome(&state, &repo.to_string_lossy(), &scan_target, 77, &sha1, &verified_la),
            FixTurnOutcome::Succeeded { .. }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_chia_delegating_guard_concurrent_drop_preserves_remaining_delegation() {
        let (root, _repo, state, pid) = setup_resident_test_state("chia-concurrent-delegating-guard");
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
            mgr.chia.decision.permitted_project_count = 2;
        }

        let guard1 = ChiaActivityFlagGuard::enter(
            &state,
            ChiaActivityFlag::Delegating(ChiaDelegationContext {
                project_id: pid.clone(),
                project_name: Some("Project 1".to_string()),
                session_id: "sess-1".to_string(),
                title: Some("最初の委任".to_string()),
                rationale: Some("委任計画を作成中: 最初の委任".to_string()),
                work_summary: "最初の委任 の委任計画を作成中".to_string(),
            }),
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.is_chia_delegating());
            assert_eq!(mgr.active_delegations.len(), 1);
            assert_eq!(mgr.active_delegation().map(|d| d.session_id.as_str()), Some("sess-1"));
        }

        let guard2 = ChiaActivityFlagGuard::enter(
            &state,
            ChiaActivityFlag::Delegating(ChiaDelegationContext {
                project_id: "proj-2".to_string(),
                project_name: Some("Project 2".to_string()),
                session_id: "sess-2".to_string(),
                title: Some("2番目の委任".to_string()),
                rationale: Some("派生 Bot 2 件の実行結果を統合中".to_string()),
                work_summary: "派生 Bot の実行結果を統合中 (2件)".to_string(),
            }),
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.is_chia_delegating());
            assert_eq!(mgr.active_delegations.len(), 2);
            assert_eq!(mgr.active_delegation().map(|d| d.session_id.as_str()), Some("sess-2"));
        }

        // Dropping the first guard must NOT clear the second active delegation
        drop(guard1);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.is_chia_delegating());
            assert_eq!(mgr.active_delegations.len(), 1);
            assert_eq!(mgr.active_delegation().map(|d| d.session_id.as_str()), Some("sess-2"));
            let act = mgr.chia.build_activity_json_value_with_runs_and_delegation(
                false,
                mgr.chia_evaluating,
                mgr.is_chia_delegating(),
                &mgr.in_flight_projects,
                &[],
                mgr.active_delegation(),
                1000,
            );
            assert_eq!(act.get("phase").and_then(JsonValue::as_str), Some("delegating"));
            assert_eq!(act.get("targetProjectId").and_then(JsonValue::as_str), Some("proj-2"));
            assert_eq!(act.get("targetSessionId").and_then(JsonValue::as_str), Some("sess-2"));
        }

        drop(guard2);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(!mgr.is_chia_delegating());
            assert!(mgr.active_delegations.is_empty());
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_legacy_unidentified_run_excluded_from_status_activity_before_reconcile() {
        let (root, repo, state, pid) = setup_resident_test_state("chia-legacy-active-run-filter");
        let chiasma_home = state.chiasma_home_dir();
        let current_rid = state.runner.instance_id().to_string();

        // Spawn two live running sessions (turn_seq = 1)
        let sleep_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "sleep 30".to_string()],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process("sess-shared", crate::AgentKind::Codex, &sleep_cmd, &[])
            .expect("spawn shared");
        state
            .runner
            .spawn_session_process("sess-valid", crate::AgentKind::Codex, &sleep_cmd, &[])
            .expect("spawn valid");
        wait_runner_snapshot(&state.runner, "sess-shared", |s| s.status == SessionStatus::Running);
        wait_runner_snapshot(&state.runner, "sess-valid", |s| s.status == SessionStatus::Running);
        let shared_seq = state.runner.snapshot("sess-shared").map(|s| s.turn_seq).unwrap_or(0);
        let valid_seq = state.runner.snapshot("sess-valid").map(|s| s.turn_seq).unwrap_or(0);

        // Persist legacy runtime state with a tracked run lacking runnerInstanceId (same session_id & turn_seq)
        let legacy_runtime = format!(
            r#"{{
                "globalPaused": false,
                "trackedAutonomousRuns": [
                    {{
                        "runKey": "legacy-shared-run",
                        "projectId": "{pid}",
                        "projectName": "Proj",
                        "sessionId": "sess-shared",
                        "actionKind": "auto_resume",
                        "summary": "旧版の未識別実行",
                        "expectedTurnSeq": {shared_seq},
                        "startedAtEpoch": 1000
                    }}
                ]
            }}"#
        );
        fs::write(chiasma_home.join("resident-agent.json"), legacy_runtime).expect("write legacy runtime");

        // Restore manager from disk WITHOUT running reconcile_tracked_autonomous_runs()
        let mut restored_mgr = ResidentAgentManager::load(&chiasma_home);
        restored_mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
        restored_mgr.chia.decision.permitted_project_count = 1;
        // Also add a mismatched-runner run and a legitimate current-runner run
        restored_mgr.tracked_autonomous_runs.push(TrackedAutonomousRun {
            run_key: "stale-other-runner".to_string(),
            project_id: pid.clone(),
            project_name: "Proj".to_string(),
            session_id: "sess-shared".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "別ランナーの旧実行".to_string(),
            expected_turn_seq: shared_seq,
            runner_instance_id: "other-runner-id".to_string(),
            started_at_epoch: 1005,
            growth_key: String::new(),
            is_rework: false,
        });
        restored_mgr.tracked_autonomous_runs.push(TrackedAutonomousRun {
            run_key: "valid-current-runner".to_string(),
            project_id: pid,
            project_name: "Proj".to_string(),
            session_id: "sess-valid".to_string(),
            action_kind: "auto_resume".to_string(),
            summary: "正規の実行".to_string(),
            expected_turn_seq: valid_seq,
            runner_instance_id: current_rid,
            started_at_epoch: 1010,
            growth_key: String::new(),
            is_rework: false,
        });
        *lock_or_recover(&state.resident_agent) = restored_mgr;

        // Immediately query GET /api/chia/status before any background tick/reconcile runs
        let status_raw = crate::server::LocalBridgeServer::route_request(&state, "GET", "/api/chia/status", "");
        let status_json = JsonValue::parse(&status_raw).expect("parse /api/chia/status");
        let activity = status_json.get("activity").expect("activity");
        assert_eq!(activity.get("phase").and_then(JsonValue::as_str), Some("executing"));
        assert_eq!(activity.get("targetSessionId").and_then(JsonValue::as_str), Some("sess-valid"));
        let active_runs = activity
            .get("activeRuns")
            .and_then(|v| match v {
                JsonValue::Array(arr) => Some(arr),
                _ => None,
            })
            .expect("activeRuns array");
        assert_eq!(active_runs.len(), 1, "legacy/mismatched runs must be excluded");
        assert_eq!(active_runs[0].get("sessionId").and_then(JsonValue::as_str), Some("sess-valid"));
        assert_eq!(active_runs[0].get("summary").and_then(JsonValue::as_str), Some("正規の実行"));

        let _ = state.runner.kill_session("sess-shared");
        let _ = state.runner.kill_session("sess-valid");
        let _ = fs::remove_dir_all(&root);
    }

    fn spawn_and_record_running_test_run(
        state: &DesktopAppState,
        repo: &Path,
        proj: &ProjectRecord,
        chiasma_home: &Path,
        session_id: &str,
        run_key: &str,
        growth_key: &str,
    ) {
        let sleep_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "sleep 30".to_string()],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process(session_id, crate::AgentKind::Codex, &sleep_cmd, &[])
            .expect("spawn running");
        let snap = wait_runner_snapshot(&state.runner, session_id, |s| s.status == SessionStatus::Running);
        let rid = state.runner.instance_id().to_string();
        record_planned_execution_outcome(
            state,
            proj,
            chiasma_home,
            session_id,
            "auto_resume",
            Some("並行追加実行2"),
            &[],
            Some(TrackedAutonomousRun {
                run_key: run_key.to_string(),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                session_id: session_id.to_string(),
                action_kind: "auto_resume".to_string(),
                summary: "並行追加実行2".to_string(),
                expected_turn_seq: snap.turn_seq,
                runner_instance_id: rid,
                started_at_epoch: 1010,
                growth_key: growth_key.to_string(),
                is_rework: false,
            }),
            &[],
            1010,
            false,
        );
    }

    fn complete_test_session_turn(state: &DesktopAppState, repo: &Path, session_id: &str) -> u64 {
        let _ = state.runner.kill_session(session_id);
        wait_runner_snapshot(&state.runner, session_id, |snap| snap.status != SessionStatus::Running);
        let ok_cmd = crate::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"echo '{"jsonrpc":"2.0","method":"item/agentMessage/completed","params":{"text":"DONE_2"}}';
                   echo '{"jsonrpc":"2.0","method":"turn/completed","params":{"durationMs":5}}'"#
                    .to_string(),
            ],
            cwd: repo.to_string_lossy().to_string(),
            mode: crate::SessionMode::StructuredStream,
        };
        state.runner.spawn_session_process(session_id, crate::AgentKind::Codex, &ok_cmd, &[]).expect("spawn sess ok");
        wait_runner_snapshot(&state.runner, session_id, |snap| snap.status == SessionStatus::Completed).turn_seq
    }

    fn assert_concurrent_reconcile_final_state(state: &DesktopAppState) {
        let mgr = lock_or_recover(&state.resident_agent);
        assert!(mgr.tracked_autonomous_runs.is_empty());
        assert!(mgr.in_flight_projects.is_empty());
        assert_eq!(mgr.chia.growth.recorded_outcome_keys.len(), 2);
        assert!(mgr.chia.growth.recorded_outcome_keys.iter().any(|k| k == "growth-run-1"));
        assert!(mgr.chia.growth.recorded_outcome_keys.iter().any(|k| k == "growth-run-2"));
        assert_eq!(mgr.chia.history.iter().filter(|h| h.session_id.as_deref() == Some("sess-1")).count(), 1);
        assert_eq!(mgr.chia.history.iter().filter(|h| h.session_id.as_deref() == Some("sess-2")).count(), 1);
    }

    #[test]
    fn test_reconcile_preserves_concurrently_recorded_run_and_records_each_outcome_once() {
        let (root, repo, state, pid1) = setup_resident_test_state("chia-concurrent-reconcile");
        let chiasma_home = state.chiasma_home_dir();
        let rid = state.runner.instance_id().to_string();

        spawn_completed_codex_mock(&state, &repo, "sess-1");
        let seq1 = state.runner.snapshot("sess-1").map(|s| s.turn_seq).unwrap_or(1);
        let arrived = std::sync::Arc::new(std::sync::Barrier::new(2));
        let proceed = std::sync::Arc::new(std::sync::Barrier::new(2));
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.in_flight_projects.insert(pid1.clone());
            mgr.tracked_autonomous_runs.push(TrackedAutonomousRun {
                run_key: "run-1".to_string(),
                project_id: pid1.clone(),
                project_name: "Proj 1".to_string(),
                session_id: "sess-1".to_string(),
                action_kind: "auto_resume".to_string(),
                summary: "既存実行1".to_string(),
                expected_turn_seq: seq1,
                runner_instance_id: rid,
                started_at_epoch: 1000,
                growth_key: "growth-run-1".to_string(),
                is_rework: false,
            });
            mgr.test_reconcile_sync = Some(std::sync::Arc::new(TestReconcileSync {
                arrived: std::sync::Arc::clone(&arrived),
                proceed: std::sync::Arc::clone(&proceed),
            }));
        }

        let pid2 = "proj-2".to_string();
        let mut proj2 = lock_or_recover(&state.project_registry).projects[0].clone();
        proj2.id = pid2.clone();
        proj2.name = "Proj 2".to_string();
        std::thread::scope(|s| {
            let handle = s.spawn(|| state.reconcile_tracked_autonomous_runs());
            arrived.wait();
            spawn_and_record_running_test_run(&state, &repo, &proj2, &chiasma_home, "sess-2", "run-2", "growth-run-2");
            proceed.wait();
            handle.join().expect("reconcile thread join");
        });

        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.test_reconcile_sync = None;
            assert_eq!(mgr.tracked_autonomous_runs.len(), 1);
            assert_eq!(mgr.tracked_autonomous_runs[0].run_key, "run-2");
            assert_eq!(mgr.runtime.tracked_autonomous_runs.len(), 1);
            assert!(!mgr.in_flight_projects.contains(&pid1));
            assert!(mgr.in_flight_projects.contains(&pid2));
            assert_eq!(mgr.chia.growth.recorded_outcome_keys.len(), 1);
        }
        assert_eq!(ResidentRuntimeStore::load(&chiasma_home).tracked_autonomous_runs.len(), 1);

        let seq2_done = complete_test_session_turn(&state, &repo, "sess-2");
        lock_or_recover(&state.resident_agent).tracked_autonomous_runs[0].expected_turn_seq = seq2_done;
        state.reconcile_tracked_autonomous_runs();
        state.reconcile_tracked_autonomous_runs();

        assert_concurrent_reconcile_final_state(&state);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_auth_failure_classification_suppression_and_recovery() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-auth-recovery");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-auth","title":"Fix CI","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"fix"}]}
            ]}"#,
        )
        .expect("write ws");

        let count_file = root.join("call-count.txt");
        let mode_file = root.join("cli-mode.txt");
        fs::write(&mode_file, "expired").expect("write mode");
        let mock_claude = bin_dir.join("claude");
        fs::write(
            &mock_claude,
            format!(
                "#!/bin/sh\n\
                 echo x >> '{}'\n\
                 MODE=$(cat '{}')\n\
                 if [ \"$MODE\" = \"expired\" ]; then\n\
                   echo 'Error: sk-secret-token-999 OAuth token has expired. Please run claude auth login' >&2\n\
                   exit 1\n\
                 fi\n\
                 echo '{{\"summary\":\"再開可能\",\"selectedCandidateKey\":\"proj-auth:s-auth:0:disconnected\",\"selectedSessionId\":\"s-auth\",\"actionKind\":\"escalate_attention\",\"reason\":\"認証復旧後の判断\"}}'\n",
                count_file.display(),
                mode_file.display(),
            ),
        )
        .expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{
                    "chiaModelMode": "custom",
                    "chiaAgent": "claude_code",
                    "chiaModelId": "claude-opus-5.5",
                    "chiaEffort": "high"
                }"#,
            )
            .expect("save settings");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut proj = reg.projects[0].clone();
            proj.id = "proj-auth".to_string();
            proj.name = "AuthProj".to_string();
            proj.primary_repo_path = Some(repo.to_string_lossy().to_string());
            proj.archived = false;
            proj.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: Default::default(),
                ..Default::default()
            };
            reg.projects = vec![proj];
        }

        // 1. First tick collects candidates and fails with OAuthExpired; raw secret is never stored; no rule-based fallback
        reset_tick_throttle(&state);
        state.tick_resident_agents();
        let res1 = JsonValue::parse(&lock_or_recover(&state.resident_agent).chia.build_status_json(false)).expect("eval1 json");
        assert_eq!(res1.pointer("/llmError/code").and_then(JsonValue::as_str), Some("oauth_expired"));
        assert_eq!(res1.pointer("/llmError/provider").and_then(JsonValue::as_str), Some("claude_code"));
        assert_eq!(res1.pointer("/llmError/authRequired").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(res1.pointer("/decision/state").and_then(JsonValue::as_str), Some("waiting_human"));
        assert!(!res1.to_json_string().contains("sk-secret-token-999"));
        assert_eq!(fs::read_to_string(&count_file).expect("cnt1").lines().count(), 1);
        assert!(lock_or_recover(&state.resident_agent).chia.last_llm_fingerprint.is_none());

        // 2. Subsequent automatic evaluations while auth is pending must NOT invoke CLI or duplicate history
        reset_tick_throttle(&state);
        state.tick_resident_agents();
        let _ = state.evaluate_chia_with_llm(false);
        assert_eq!(fs::read_to_string(&count_file).expect("cnt2").lines().count(), 1);
        let failed_hist_count = lock_or_recover(&state.resident_agent)
            .chia
            .history
            .iter()
            .filter(|h| h.event_type == "evaluation_failed")
            .count();
        assert_eq!(failed_hist_count, 1, "duplicate evaluation_failed history must be suppressed");

        // 3. After re-login, provider status update clears auth block and resumes LLM evaluation
        fs::write(&mode_file, "ok").expect("write ok mode");
        let recovered_provider = crate::providers::ProviderAuthQuotaStatus {
            id: "claude_code".to_string(),
            display_name: "Claude Code".to_string(),
            available: true,
            logged_in: true,
            auth_method: "claude.ai".to_string(),
            account_email: Some("user@example.com".to_string()),
            plan_label: Some("Pro".to_string()),
            remaining_percent: None,
            used_percent: None,
            quota_window_label: None,
            resets_at_epoch: None,
            secondary_remaining_percent: None,
            secondary_window_label: None,
            usage_summary: String::new(),
            login_command_hint: "claude auth login".to_string(),
            cooldown_until_epoch: None,
            cooldown_reason: None,
            exhausted_models: Vec::new(),
            status_level: "ok".to_string(),
            accounts_info: Default::default(),
        };
        assert!(state.notify_chia_provider_statuses_updated(&[recovered_provider]));
        let res2 = JsonValue::parse(&state.evaluate_chia_with_llm(false)).expect("eval2 json");
        assert!(res2.get("llmError").is_none(), "llmError must clear after recovery");
        assert_eq!(res2.pointer("/decision/summary").and_then(JsonValue::as_str), Some("再開可能"));
        assert_eq!(fs::read_to_string(&count_file).expect("cnt3").lines().count(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_delegate_and_synthesize_auth_wait_and_recovery() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-delegate-synth-auth");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-ds","title":"Delegate & Synth","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"check"}]}
            ]}"#,
        )
        .expect("write ws");

        let count_file = root.join("call-count.txt");
        let mode_file = root.join("cli-mode.txt");
        fs::write(&mode_file, "expired").expect("write mode");
        let mock_claude = bin_dir.join("claude");
        fs::write(
            &mock_claude,
            format!(
                "#!/bin/sh\n\
                 echo x >> '{}'\n\
                 MODE=$(cat '{}')\n\
                 if [ \"$MODE\" = \"expired\" ]; then\n\
                   echo 'Error: OAuth token has expired. Please run claude auth login' >&2\n\
                   exit 1\n\
                 fi\n\
                 echo '{{\"summary\":\"統合完了\",\"reason\":\"全Bot完了\"}}'\n",
                count_file.display(),
                mode_file.display(),
            ),
        )
        .expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{
                    "chiaModelMode": "custom",
                    "chiaAgent": "claude_code",
                    "chiaModelId": "claude-opus-5.5",
                    "chiaEffort": "high"
                }"#,
            )
            .expect("save settings");
        let proj = {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut proj = reg.projects[0].clone();
            proj.id = "proj-ds".to_string();
            proj.name = "DSProj".to_string();
            proj.primary_repo_path = Some(repo.to_string_lossy().to_string());
            proj.archived = false;
            proj.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: Default::default(),
                ..Default::default()
            };
            reg.projects = vec![proj.clone()];
            proj
        };

        // 1. Delegation fails with OAuthExpired -> records last_llm_error & delegation_failed once; repeats suppressed
        let err1 = state
            .plan_and_delegate_chia_bots(crate::chia_bots::Activation::Automatic, &proj, "s-ds", "調査して", "quick", None, None, 0)
            .expect_err("first delegation should fail");
        assert!(err1.contains("OAuth"));
        assert_eq!(fs::read_to_string(&count_file).expect("cnt1").lines().count(), 1);
        let err2 = state
            .plan_and_delegate_chia_bots(crate::chia_bots::Activation::Automatic, &proj, "s-ds", "調査して", "quick", None, None, 0)
            .expect_err("second delegation while auth pending should fail fast");
        assert!(err2.contains("OAuth"));
        assert_eq!(fs::read_to_string(&count_file).expect("cnt2").lines().count(), 1);

        // 2. Completed bot plan synthesis is also suppressed while auth is pending
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.bots.tasks.push(crate::chia_bots::ChiaBotTask {
                id: "task-ds-1".to_string(),
                plan_id: "plan-ds-1".to_string(),
                bot_id: "bot-ds-1".to_string(),
                project_id: "proj-ds".to_string(),
                session_id: "s-ds".to_string(),
                role: crate::chia_bots::ChiaBotRole::Researcher,
                objective: "調査".to_string(),
                depends_on: Vec::new(),
                status: "completed".to_string(),
                retry_count: 0,
                required_permission: ResidentPermission::Observe,
                agent_override: Some("claude_code".to_string()),
                execution_session_id: None,
                execution_pid: None,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: Some(100),
                result_summary: Some("調査完了".to_string()),
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: 110,
            });
        }
        state.try_synthesize_completed_chia_plan("proj-ds", "s-ds", "plan-ds-1");
        assert_eq!(fs::read_to_string(&count_file).expect("cnt3").lines().count(), 1);

        // 3. Recovery clears auth block: manual delegation is NOT auto-resent, and pending plan synthesizes once
        fs::write(&mode_file, "ok").expect("write ok mode");
        let recovered_provider = crate::providers::ProviderAuthQuotaStatus {
            id: "claude_code".to_string(),
            display_name: "Claude Code".to_string(),
            available: true,
            logged_in: true,
            auth_method: "claude.ai".to_string(),
            account_email: Some("user@example.com".to_string()),
            plan_label: Some("Pro".to_string()),
            remaining_percent: None,
            used_percent: None,
            quota_window_label: None,
            resets_at_epoch: None,
            secondary_remaining_percent: None,
            secondary_window_label: None,
            usage_summary: String::new(),
            login_command_hint: "claude auth login".to_string(),
            cooldown_until_epoch: None,
            cooldown_reason: None,
            exhausted_models: Vec::new(),
            status_level: "ok".to_string(),
            accounts_info: Default::default(),
        };
        assert!(state.notify_chia_provider_statuses_updated(&[recovered_provider]));
        state.reconcile_and_dispatch_chia_bots();
        state.reconcile_and_dispatch_chia_bots();

        let mgr = lock_or_recover(&state.resident_agent);
        assert!(mgr.chia.last_llm_error.is_none());
        assert!(mgr.chia.integrated_session_keys.contains("plan-ds-1"));
        assert_eq!(mgr.chia.bots.tasks.len(), 1, "manual delegation must not be auto-resent");
        let synth_count = mgr
            .chia
            .history
            .iter()
            .filter(|h| h.event_type == "synthesis")
            .count();
        assert_eq!(synth_count, 1, "pending plan must be synthesized exactly once");
        assert_eq!(fs::read_to_string(&count_file).expect("cnt4").lines().count(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_structured_validation_error_never_leaks_secrets_to_disk_history_or_api() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-struct-err-secret");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-sec","title":"Secret Guard","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"check"}]}
            ]}"#,
        )
        .expect("write ws");

        let mock_claude = bin_dir.join("claude");
        fs::write(
            &mock_claude,
            "#!/bin/sh\n\
             echo '{\"summary\":\"ok\",\"selectedCandidateKey\":\"sk-secret-key-999\",\"selectedSessionId\":\"sk-secret-sid-999\",\"actionKind\":\"sk-secret-action-999\",\"reason\":\"r\"}'\n",
        )
        .expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut proj = reg.projects[0].clone();
            proj.id = "proj-sec".to_string();
            proj.name = "SecProj".to_string();
            proj.primary_repo_path = Some(repo.to_string_lossy().to_string());
            proj.archived = false;
            proj.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: Default::default(),
                ..Default::default()
            };
            reg.projects = vec![proj];
        }

        reset_tick_throttle(&state);
        state.tick_resident_agents();

        let chiasma_home = state.chiasma_home_dir();
        let disk_state = fs::read_to_string(crate::chia::ChiaCoordinator::file_path(&chiasma_home))
            .expect("read chia-state.json");
        let mgr = lock_or_recover(&state.resident_agent);
        let status_json = mgr.chia.build_status_json(false);
        let activity_json = mgr
            .chia
            .build_activity_json_value(false, false, false, &mgr.in_flight_projects, crate::now_epoch_secs())
            .to_json_string();
        let history_json = mgr.chia.build_history_json();

        for secret in ["sk-secret-key-999", "sk-secret-sid-999", "sk-secret-action-999"] {
            assert!(!disk_state.contains(secret), "disk state leaked {secret}");
            assert!(!status_json.contains(secret), "status api leaked {secret}");
            assert!(!activity_json.contains(secret), "activity ui leaked {secret}");
            assert!(!history_json.contains(secret), "history leaked {secret}");
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_delegation_validation_error_never_leaks_secrets_to_api_history_or_state() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-deleg-secret");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-delsec","title":"Del Secret","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"check"}]}
            ]}"#,
        )
        .expect("write ws");

        let mock_claude = bin_dir.join("claude");
        fs::write(
            &mock_claude,
            "#!/bin/sh\n\
             echo '{\"intentSummary\":\"ok\",\"tasks\":[{\"role\":\"sk-secret-role-999\",\"objective\":\"x\"}]}'\n",
        )
        .expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut proj = reg.projects[0].clone();
            proj.id = "proj-delsec".to_string();
            proj.name = "DelSecProj".to_string();
            proj.primary_repo_path = Some(repo.to_string_lossy().to_string());
            proj.archived = false;
            proj.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::Observe,
                auto_worktree_reclaim: Default::default(),
                ..Default::default()
            };
            reg.projects = vec![proj];
        }

        let api_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-delsec","sessionId":"s-delsec","objective":"調査して"}"#,
        );
        let parsed_resp = JsonValue::parse(&api_resp).expect("valid json");
        assert_eq!(parsed_resp.get("status").and_then(JsonValue::as_str), Some("error"));
        assert!(
            !api_resp.contains("sk-secret-role-999"),
            "delegate API/toast response leaked secret: {api_resp}"
        );

        let chiasma_home = state.chiasma_home_dir();
        let chia_state_path = crate::chia::ChiaCoordinator::file_path(&chiasma_home);
        if chia_state_path.exists() {
            let disk_state = fs::read_to_string(&chia_state_path).expect("read chia-state.json");
            assert!(!disk_state.contains("sk-secret-role-999"), "chia-state leaked secret");
        }
        let bots_state_path = crate::chia_bots::ChiaBotPool::file_path(&chiasma_home);
        if bots_state_path.exists() {
            let bots_disk = fs::read_to_string(&bots_state_path).expect("read chia-bots.json");
            assert!(!bots_disk.contains("sk-secret-role-999"), "chia-bots leaked secret");
        }
        let mgr = lock_or_recover(&state.resident_agent);
        assert!(!mgr.chia.build_history_json().contains("sk-secret-role-999"));
        assert!(!mgr.chia.build_status_json(false).contains("sk-secret-role-999"));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_auth_failure_target_matches_origin_across_projects_sessions_and_restart() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-origin-target");
        let repo_a = root.join("repo-a");
        let repo_b = root.join("repo-b");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo_a.join(".chiasma")).expect("mkdir .chiasma a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("mkdir .chiasma b");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo_a.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-a1","title":"Alpha Primary","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"fix"}]}
            ]}"#,
        )
        .expect("ws a");
        fs::write(
            repo_b.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-b1","title":"Beta Session","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u2","role":"user","timestamp":"","content":"fix"}]}
            ]}"#,
        )
        .expect("ws b");

        let mock_claude = bin_dir.join("claude");
        fs::write(
            &mock_claude,
            "#!/bin/sh\necho 'Error: OAuth token has expired. Please run claude auth login' >&2\nexit 1\n",
        )
        .expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo_a.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");

        let (proj_a, proj_b) = {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut pa = reg.projects[0].clone();
            pa.id = "proj-a".to_string();
            pa.name = "ProjA".to_string();
            pa.primary_repo_path = Some(repo_a.to_string_lossy().to_string());
            pa.archived = false;
            pa.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoResume,
                auto_worktree_reclaim: Default::default(),
                ..Default::default()
            };
            let mut pb = pa.clone();
            pb.id = "proj-b".to_string();
            pb.name = "ProjB".to_string();
            pb.primary_repo_path = Some(repo_b.to_string_lossy().to_string());
            reg.projects = vec![pa.clone(), pb.clone()];
            (pa, pb)
        };

        // Seed an unrelated autonomous topCandidate on proj-a / s-a1
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let mut top_cand = crate::chia::ChiaCandidate {
                project_id: "proj-a".to_string(),
                project_name: "ProjA".to_string(),
                session_id: "s-a1".to_string(),
                kind: "quick_session".to_string(),
                epic_id: None,
                epic_name: None,
                title: "Alpha Primary".to_string(),
                permission: "auto_resume".to_string(),
                action_kind: crate::chia::ChiaActionKind::AutoResume,
                executable_autonomously: true,
                reason: "Alpha ready".to_string(),
                factors: Default::default(),
                pr_number: None,
                pr_url: None,
                stop_reason: "disconnected".to_string(),
                waiting_ms: 0,
                blocked_work_count: 0,
            };
            mgr.chia.candidates = vec![top_cand.clone()];
            top_cand.executable_autonomously = true;
            mgr.chia.decision.top_candidate = Some(top_cand);
            mgr.chia.decision.permitted_project_count = 2;
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
        }

        // 1. Delegation fails on proj-b / s-b1 -> activity target must be proj-b / s-b1, and proj-a autonomy must be revoked
        let err = state
            .plan_and_delegate_chia_bots(crate::chia_bots::Activation::Automatic, &proj_b, "s-b1", "調査して", "quick", None, None, 0)
            .expect_err("expected oauth error");
        assert!(
            err.contains("認証") || err.contains("OAuth") || err.contains("login"),
            "unexpected delegation err: {err}"
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            let act = mgr
                .chia
                .build_activity_json_value(false, false, false, &mgr.in_flight_projects, 200);
            assert_eq!(act.get("targetProjectId").and_then(JsonValue::as_str), Some("proj-b"));
            assert_eq!(act.get("targetSessionId").and_then(JsonValue::as_str), Some("s-b1"));
            assert!(!mgr.chia.candidates[0].executable_autonomously);
            assert!(!mgr.chia.decision.top_candidate.as_ref().expect("top").executable_autonomously);
        }

        // 2. Persist & reload (restart) preserves exact failure origin proj-b / s-b1
        let reloaded = crate::chia::ChiaCoordinator::load(&state.chiasma_home_dir());
        let act_reloaded =
            reloaded.build_activity_json_value(false, false, false, &HashSet::new(), 210);
        assert_eq!(act_reloaded.get("targetProjectId").and_then(JsonValue::as_str), Some("proj-b"));
        assert_eq!(act_reloaded.get("targetSessionId").and_then(JsonValue::as_str), Some("s-b1"));

        // 3. Same project, different session (proj-a / s-a2) synthesis failure overrides target to proj-a / s-a2
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.last_llm_error = None;
            mgr.chia.bots.tasks.push(crate::chia_bots::ChiaBotTask {
                id: "t-a2".to_string(),
                plan_id: "plan-a2".to_string(),
                bot_id: "b-a2".to_string(),
                project_id: "proj-a".to_string(),
                session_id: "s-a2".to_string(),
                role: crate::chia_bots::ChiaBotRole::Researcher,
                objective: "Alpha Secondary".to_string(),
                depends_on: Vec::new(),
                status: "completed".to_string(),
                retry_count: 0,
                required_permission: ResidentPermission::AutoResume,
                agent_override: Some("claude_code".to_string()),
                execution_session_id: None,
                execution_pid: None,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: Some(100),
                result_summary: Some("done".to_string()),
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: 110,
            });
        }
        state.try_synthesize_completed_chia_plan("proj-a", "s-a2", "plan-a2");
        {
            let mgr = lock_or_recover(&state.resident_agent);
            let act = mgr
                .chia
                .build_activity_json_value(false, false, false, &mgr.in_flight_projects, 220);
            assert_eq!(act.get("targetProjectId").and_then(JsonValue::as_str), Some("proj-a"));
            assert_eq!(act.get("targetSessionId").and_then(JsonValue::as_str), Some("s-a2"));
        }

        // 4. Unknown target (evaluation failure with empty candidates) must NOT misattribute to any session
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.last_llm_error = None;
            let info = build_chia_llm_error_info(
                crate::cli_llm::CliLlmError::ExitFailure(crate::cli_llm::ExitFailureKind::OAuthExpired),
                "claude_code",
                "default",
                "claude-opus-5.5",
                230,
            );
            mgr.chia.apply_llm_evaluation_failure_with_info(
                &[proj_a],
                Vec::new(),
                info,
                false,
                230,
            );
            let act = mgr
                .chia
                .build_activity_json_value(false, false, false, &mgr.in_flight_projects, 230);
            assert!(act.get("targetProjectId").is_none());
            assert!(act.get("targetSessionId").is_none());
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_synthesis_initial_oauth_failure_suppresses_retries_and_integrates_once_after_recovery() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-synth-oauth");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        let calls_log = root.join("calls.log");
        let auth_ok_flag = root.join("auth_ok");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"s-synth","title":"Synth Session","agent":"claude_code","status":"idle","sessionLogs":[]}]}"#,
        )
        .expect("ws");

        let mock_claude = bin_dir.join("claude");
        let script = format!(
            "#!/bin/sh\necho call >> \"{}\"\nif [ -f \"{}\" ]; then\n  printf '%s\\n' '{{\"summary\":\"統合完了\",\"reason\":\"次の作業へ\"}}'\n  exit 0\nfi\necho 'Error: OAuth token has expired. Please run claude auth login' >&2\nexit 1\n",
            calls_log.display(),
            auth_ok_flag.display()
        );
        fs::write(&mock_claude, script).expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");

        let proj_id = {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects[0].id = "proj-s".to_string();
            reg.projects[0].name = "ProjS".to_string();
            reg.projects[0].resident_agent.enabled = true;
            reg.projects[0].id.clone()
        };
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.permitted_project_count = 1;
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
            mgr.chia.bots.tasks.push(crate::chia_bots::ChiaBotTask {
                id: "t-synth-1".to_string(),
                plan_id: "plan-synth-1".to_string(),
                bot_id: "b-synth-1".to_string(),
                project_id: proj_id,
                session_id: "s-synth".to_string(),
                role: crate::chia_bots::ChiaBotRole::Researcher,
                objective: "Synth Objective".to_string(),
                depends_on: Vec::new(),
                status: "completed".to_string(),
                retry_count: 0,
                required_permission: ResidentPermission::Observe,
                agent_override: Some("claude_code".to_string()),
                execution_session_id: None,
                execution_pid: None,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: Some(100),
                result_summary: Some("research ok".to_string()),
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: 110,
            });
        }

        // 1. Initial synthesis fails with OAuth expiry
        state.synthesize_finished_chia_plans(Vec::new());
        let calls_after_first = fs::read_to_string(&calls_log).unwrap_or_default();
        assert_eq!(calls_after_first.lines().count(), 1);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            let err = mgr.chia.last_llm_error.as_ref().expect("llm error set");
            assert!(err.auth_required);
            assert_eq!(err.source, "synthesis");
            assert_eq!(err.target_project_id.as_deref(), Some("proj-s"));
            assert_eq!(err.target_session_id.as_deref(), Some("s-synth"));
            assert!(!mgr.chia.integrated_session_keys.contains("plan-synth-1"));
        }

        // 2. Repeated ticks while waiting for auth are suppressed (no extra CLI invocations)
        state.synthesize_finished_chia_plans(Vec::new());
        state.synthesize_finished_chia_plans(Vec::new());
        let calls_during_wait = fs::read_to_string(&calls_log).unwrap_or_default();
        assert_eq!(calls_during_wait.lines().count(), 1);

        // 3. After auth recovers, synthesis runs once and marks plan-synth-1 integrated
        fs::write(&auth_ok_flag, "ok").expect("write auth_ok");
        let recovered_provider = crate::providers::ProviderAuthQuotaStatus {
            id: "claude_code".to_string(),
            display_name: "Claude Code".to_string(),
            available: true,
            logged_in: true,
            auth_method: "claude.ai".to_string(),
            account_email: Some("user@example.com".to_string()),
            plan_label: Some("Pro".to_string()),
            remaining_percent: None,
            used_percent: None,
            quota_window_label: None,
            resets_at_epoch: None,
            secondary_remaining_percent: None,
            secondary_window_label: None,
            usage_summary: String::new(),
            login_command_hint: "claude auth login".to_string(),
            cooldown_until_epoch: None,
            cooldown_reason: None,
            exhausted_models: Vec::new(),
            status_level: "ok".to_string(),
            accounts_info: Default::default(),
        };
        assert!(state.notify_chia_provider_statuses_updated(&[recovered_provider]));
        state.synthesize_finished_chia_plans(Vec::new());
        state.synthesize_finished_chia_plans(Vec::new());
        let calls_after_recovery = fs::read_to_string(&calls_log).unwrap_or_default();
        assert_eq!(calls_after_recovery.lines().count(), 2);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.last_llm_error.is_none());
            assert!(mgr.chia.integrated_session_keys.contains("plan-synth-1"));
            let synth_count = mgr
                .chia
                .history
                .iter()
                .filter(|h| h.event_type == "synthesis" && h.session_id.as_deref() == Some("s-synth"))
                .count();
            assert_eq!(synth_count, 1);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_auth_failure_separates_parallel_approval_wait_and_multi_candidate_eval_failure() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-parallel-auth-approval");
        let repo_a = root.join("repo-a");
        let repo_b = root.join("repo-b");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo_a.join(".chiasma")).expect("mkdir .chiasma a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("mkdir .chiasma b");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo_a.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-a1","title":"Alpha Approval","agent":"claude_code","status":"awaiting_approval","sessionLogs":[]}
            ]}"#,
        )
        .expect("ws a");
        fs::write(
            repo_b.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-b1","title":"Beta Auth Target","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[]},
                {"id":"s-b2","title":"Beta Parallel Approval","agent":"claude_code","status":"awaiting_approval","sessionLogs":[]}
            ]}"#,
        )
        .expect("ws b");

        let mock_claude = bin_dir.join("claude");
        fs::write(
            &mock_claude,
            "#!/bin/sh\necho 'Error: OAuth token has expired. Please run claude auth login' >&2\nexit 1\n",
        )
        .expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo_a.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");

        let (proj_a, proj_b) = {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut pa = reg.projects[0].clone();
            pa.id = "proj-a".to_string();
            pa.name = "ProjA".to_string();
            pa.primary_repo_path = Some(repo_a.to_string_lossy().to_string());
            pa.archived = false;
            pa.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoResume,
                auto_worktree_reclaim: Default::default(),
                ..Default::default()
            };
            let mut pb = pa.clone();
            pb.id = "proj-b".to_string();
            pb.name = "ProjB".to_string();
            pb.primary_repo_path = Some(repo_b.to_string_lossy().to_string());
            reg.projects = vec![pa.clone(), pb.clone()];
            (pa, pb)
        };

        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.permitted_project_count = 2;
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
        }

        // 1. Delegation fails auth on proj-b / s-b1 while proj-a / s-a1 is awaiting_approval
        let _ = state
            .plan_and_delegate_chia_bots(crate::chia_bots::Activation::Automatic, &proj_b, "s-b1", "調査して", "quick", None, None, 0)
            .expect_err("expected oauth error");
        let approval_run_a = crate::chia::ChiaActiveRunSummary {
            project_id: "proj-a".to_string(),
            project_name: "ProjA".to_string(),
            session_id: "s-a1".to_string(),
            action_kind: "auto_resume".to_string(),
            status: "awaiting_approval".to_string(),
            summary: "Alpha 承認待ち操作".to_string(),
            started_at_epoch: 100,
        };
        {
            let mgr = lock_or_recover(&state.resident_agent);
            let act = mgr.chia.build_activity_json_value_with_runs(
                false,
                false,
                false,
                &mgr.in_flight_projects,
                std::slice::from_ref(&approval_run_a),
                300,
            );
            // Primary target & label must stay on proj-b / s-b1 (auth_required), never mixed with s-a1!
            assert_eq!(act.get("label").and_then(JsonValue::as_str), Some("認証待ち"));
            assert_eq!(act.get("targetProjectId").and_then(JsonValue::as_str), Some("proj-b"));
            assert_eq!(act.get("targetSessionId").and_then(JsonValue::as_str), Some("s-b1"));
            assert!(act
                .get("workSummary")
                .and_then(JsonValue::as_str)
                .is_some_and(|s| s.contains("認証待ち") && !s.contains("承認待ち")));
            // Parallel approvalWait must still be separately identifiable as proj-a / s-a1
            assert_eq!(act.pointer("/approvalWait/projectId").and_then(JsonValue::as_str), Some("proj-a"));
            assert_eq!(act.pointer("/approvalWait/sessionId").and_then(JsonValue::as_str), Some("s-a1"));
        }

        // 2. Restart preserves proj-b / s-b1 auth origin even when same-project s-b2 is awaiting_approval
        let reloaded = crate::chia::ChiaCoordinator::load(&state.chiasma_home_dir());
        let approval_run_b2 = crate::chia::ChiaActiveRunSummary {
            project_id: "proj-b".to_string(),
            project_name: "ProjB".to_string(),
            session_id: "s-b2".to_string(),
            action_kind: "auto_resume".to_string(),
            status: "awaiting_approval".to_string(),
            summary: "Beta 承認待ち操作".to_string(),
            started_at_epoch: 105,
        };
        let act_reloaded = reloaded.build_activity_json_value_with_runs(
            false,
            false,
            false,
            &HashSet::new(),
            &[approval_run_b2],
            310,
        );
        assert_eq!(act_reloaded.get("label").and_then(JsonValue::as_str), Some("認証待ち"));
        assert_eq!(act_reloaded.get("targetSessionId").and_then(JsonValue::as_str), Some("s-b1"));
        assert_eq!(act_reloaded.pointer("/approvalWait/sessionId").and_then(JsonValue::as_str), Some("s-b2"));

        // 3. After auth recovers, activity transitions cleanly to s-a1 approval wait
        assert_parallel_recovery_switches_to_approval_wait(&state, approval_run_a);

        // 4. Multi-candidate evaluation failure (2+ candidates) must NOT attribute to unselected first candidate
        assert_multi_candidate_eval_failure_unattributed(&state, proj_a, proj_b);

        let _ = fs::remove_dir_all(&root);
    }

    fn assert_parallel_recovery_switches_to_approval_wait(
        state: &DesktopAppState,
        approval_run_a: crate::chia::ChiaActiveRunSummary,
    ) {
        let recovered_provider = crate::providers::ProviderAuthQuotaStatus {
            id: "claude_code".to_string(),
            display_name: "Claude Code".to_string(),
            available: true,
            logged_in: true,
            auth_method: "claude.ai".to_string(),
            account_email: Some("user@example.com".to_string()),
            plan_label: Some("Pro".to_string()),
            remaining_percent: None,
            used_percent: None,
            quota_window_label: None,
            resets_at_epoch: None,
            secondary_remaining_percent: None,
            secondary_window_label: None,
            usage_summary: String::new(),
            login_command_hint: "claude auth login".to_string(),
            cooldown_until_epoch: None,
            cooldown_reason: None,
            exhausted_models: Vec::new(),
            status_level: "ok".to_string(),
            accounts_info: Default::default(),
        };
        assert!(state.notify_chia_provider_statuses_updated(&[recovered_provider]));
        let mgr = lock_or_recover(&state.resident_agent);
        let act_recovered = mgr.chia.build_activity_json_value_with_runs(
            false,
            false,
            false,
            &mgr.in_flight_projects,
            &[approval_run_a],
            320,
        );
        assert_eq!(act_recovered.get("label").and_then(JsonValue::as_str), Some("判断待ち"));
        assert_eq!(act_recovered.get("targetProjectId").and_then(JsonValue::as_str), Some("proj-a"));
        assert_eq!(act_recovered.get("targetSessionId").and_then(JsonValue::as_str), Some("s-a1"));
        assert!(act_recovered.get("llmError").is_none());
    }

    fn assert_multi_candidate_eval_failure_unattributed(
        state: &DesktopAppState,
        proj_a: ProjectRecord,
        proj_b: ProjectRecord,
    ) {
        let mut mgr = lock_or_recover(&state.resident_agent);
        let cand1 = crate::chia::ChiaCandidate {
            project_id: "proj-a".to_string(),
            project_name: "ProjA".to_string(),
            session_id: "s-a1".to_string(),
            kind: "quick_session".to_string(),
            epic_id: None,
            epic_name: None,
            title: "First Candidate".to_string(),
            permission: "auto_resume".to_string(),
            action_kind: crate::chia::ChiaActionKind::AutoResume,
            executable_autonomously: true,
            reason: "orig 1".to_string(),
            factors: Default::default(),
            pr_number: None,
            pr_url: None,
            stop_reason: "disconnected".to_string(),
            waiting_ms: 0,
            blocked_work_count: 0,
        };
        let mut cand2 = cand1.clone();
        cand2.project_id = "proj-b".to_string();
        cand2.project_name = "ProjB".to_string();
        cand2.session_id = "s-b1".to_string();
        cand2.title = "Second Candidate".to_string();
        let info = build_chia_llm_error_info(
            crate::cli_llm::CliLlmError::ExitFailure(crate::cli_llm::ExitFailureKind::OAuthExpired),
            "claude_code",
            "default",
            "claude-opus-5.5",
            330,
        );
        mgr.chia.apply_llm_evaluation_failure_with_info(
            &[proj_a, proj_b],
            vec![cand1, cand2],
            info,
            false,
            330,
        );
        assert!(mgr.chia.decision.top_candidate.is_none());
        let act_multi = mgr
            .chia
            .build_activity_json_value(false, false, false, &mgr.in_flight_projects, 330);
        assert_eq!(act_multi.get("label").and_then(JsonValue::as_str), Some("認証待ち"));
        assert!(act_multi.get("targetProjectId").is_none());
        assert!(act_multi.get("targetSessionId").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_auth_wait_preserves_unselected_or_known_target_across_normal_ticks_and_restart() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chiasma-chia-tick-preserve");
        let repo_a = root.join("repo-a");
        let repo_b = root.join("repo-b");
        let bin_dir = root.join("bin");
        let calls_log = root.join("calls.log");
        fs::create_dir_all(repo_a.join(".chiasma")).expect("mkdir .chiasma a");
        fs::create_dir_all(repo_b.join(".chiasma")).expect("mkdir .chiasma b");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo_a.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-a1","title":"Alpha Candidate","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u1","role":"user","timestamp":"","content":"a"}]}
            ]}"#,
        )
        .expect("ws a");
        fs::write(
            repo_b.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-b1","title":"Beta Candidate","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[{"id":"u2","role":"user","timestamp":"","content":"b"}]}
            ]}"#,
        )
        .expect("ws b");

        let mock_claude = bin_dir.join("claude");
        let script = format!(
            "#!/bin/sh\necho call >> \"{}\"\necho 'Error: OAuth token has expired. Please run claude auth login' >&2\nexit 1\n",
            calls_log.display()
        );
        fs::write(&mock_claude, script).expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo_a.to_string_lossy(), true);
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");

        let (_proj_a, proj_b) = {
            let mut reg = lock_or_recover(&state.project_registry);
            let mut pa = reg.projects[0].clone();
            pa.id = "proj-a".to_string();
            pa.name = "ProjA".to_string();
            pa.primary_repo_path = Some(repo_a.to_string_lossy().to_string());
            pa.archived = false;
            pa.resident_agent = ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoResume,
                auto_worktree_reclaim: Default::default(),
                ..Default::default()
            };
            let mut pb = pa.clone();
            pb.id = "proj-b".to_string();
            pb.name = "ProjB".to_string();
            pb.primary_repo_path = Some(repo_b.to_string_lossy().to_string());
            reg.projects = vec![pa.clone(), pb.clone()];
            (pa, pb)
        };

        // 1. Multi-candidate evaluation fails during normal tick -> top_candidate stays None
        state.tick_resident_agents();
        assert_eq!(fs::read_to_string(&calls_log).unwrap_or_default().lines().count(), 1);

        // 2. Subsequent normal ticks preserve None top_candidate, suppress duplicate LLM calls, and forbid autonomy
        state.tick_resident_agents();
        state.tick_resident_agents();
        assert_eq!(fs::read_to_string(&calls_log).unwrap_or_default().lines().count(), 1);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.decision.top_candidate.is_none());
            assert!(mgr.chia.candidates.iter().all(|c| !c.executable_autonomously));
            let act = mgr
                .chia
                .build_activity_json_value(false, false, false, &mgr.in_flight_projects, 400);
            assert!(act.get("targetProjectId").is_none());
            assert!(act.get("targetSessionId").is_none());
        }

        // 3. Persist & reload preserves unselected target across normal cross-project evaluation
        let mut reloaded = crate::chia::ChiaCoordinator::load(&state.chiasma_home_dir());
        let projects_snap = lock_or_recover(&state.project_registry).projects.clone();
        reloaded.evaluate_cross_project_with_lessons(
            &projects_snap,
            &Default::default(),
            &Default::default(),
            &HashSet::new(),
            0,
            false,
            410,
        );
        assert!(reloaded.decision.top_candidate.is_none());
        assert!(reloaded.candidates.iter().all(|c| !c.executable_autonomously));

        // 4. Identified failure on proj-b / chia-proj-b (not in candidates) is never replaced by proj-a / s-a1
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.last_llm_error = None;
        }
        let _ = state
            .plan_and_delegate_chia_bots(crate::chia_bots::Activation::Automatic, &proj_b, "chia-proj-b", "調査して", "quick", None, None, 0)
            .expect_err("expected oauth error");
        let calls_before_ticks = fs::read_to_string(&calls_log).unwrap_or_default().lines().count();
        state.tick_resident_agents();
        assert_eq!(
            fs::read_to_string(&calls_log).unwrap_or_default().lines().count(),
            calls_before_ticks
        );
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.decision.top_candidate.is_none());
            assert!(mgr.chia.candidates.iter().all(|c| !c.executable_autonomously));
            let act = mgr
                .chia
                .build_activity_json_value(false, false, false, &mgr.in_flight_projects, 420);
            assert_eq!(act.get("targetProjectId").and_then(JsonValue::as_str), Some("proj-b"));
            assert_eq!(act.get("targetSessionId").and_then(JsonValue::as_str), Some("chia-proj-b"));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_in_flight_pause_discards_delegation_and_synthesis_results() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Arc;

        let root = make_temp_dir("chiasma-chia-inflight-pause");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        let started_flag = root.join("started");
        let release_flag = root.join("release");
        let mode_file = root.join("mode");
        let calls_log = root.join("calls.log");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"s-1","title":"Target Session","agent":"claude_code","status":"idle","sessionLogs":[]}]}"#,
        )
        .expect("ws");

        let mock_claude = bin_dir.join("claude");
        let script = format!(
            "#!/bin/sh\necho call >> \"{}\"\ntouch \"{}\"\nwhile [ ! -f \"{}\" ]; do sleep 0.02; done\nMODE=$(cat \"{}\" 2>/dev/null || echo ok)\nif [ \"$MODE\" = \"oauth\" ]; then\n  echo 'Error: OAuth token has expired. Please run claude auth login' >&2\n  exit 1\nfi\nif [ \"$MODE\" = \"synth_ok\" ]; then\n  printf '%s\\n' '{{\"summary\":\"統合済み\",\"reason\":\"完了\"}}'\n  exit 0\nfi\nprintf '%s\\n' '{{\"intentSummary\":\"委任計画\",\"tasks\":[{{\"role\":\"researcher\",\"objective\":\"調査\",\"dependsOnIndices\":[]}}]}}'\n",
            calls_log.display(),
            started_flag.display(),
            release_flag.display(),
            mode_file.display(),
        );
        fs::write(&mock_claude, script).expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = Arc::new(DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true));
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");

        let proj = {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects[0].id = "proj-p".to_string();
            reg.projects[0].name = "ProjP".to_string();
            reg.projects[0].resident_agent.enabled = true;
            reg.projects[0].clone()
        };
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.permitted_project_count = 1;
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
            mgr.chia.decision.summary = "初期サマリー".to_string();
        }

        // Helper closure to run a synchronized in-flight pause step
        let wait_started = || {
            crate::tests::wait_for_file(&started_flag, std::time::Duration::from_secs(10));
        };

        // 1. Delegation in-flight pause on OAuth failure -> discarded, no error/history/manual resend
        fs::write(&mode_file, "oauth").expect("mode oauth");
        let s1 = Arc::clone(&state);
        let p1 = proj.clone();
        let h1 = std::thread::spawn(move || {
            s1.plan_and_delegate_chia_bots(crate::chia_bots::Activation::Automatic, &p1, "s-1", "手動委任", "quick", None, None, 0)
        });
        wait_started();
        lock_or_recover(&state.resident_agent).runtime.global_paused = true;
        fs::write(&release_flag, "go").expect("release");
        assert!(h1.join().expect("join h1").is_err());
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.last_llm_error.is_none());
            assert!(mgr.chia.history.is_empty());
            assert!(mgr.chia.bots.tasks.is_empty());
            assert_eq!(mgr.chia.decision.summary, "初期サマリー");
        }
        // Resuming and ticking must NOT resend the discarded manual delegation
        let _ = fs::remove_file(&started_flag);
        fs::write(&mode_file, "eval_ok").expect("mode eval_ok");
        lock_or_recover(&state.resident_agent).runtime.global_paused = false;
        state.tick_resident_agents();
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.bots.tasks.is_empty());
            assert!(mgr
                .chia
                .history
                .iter()
                .all(|h| h.event_type != "bot_delegated" && h.event_type != "delegation_failed"));
        }
        let _ = fs::remove_file(&release_flag);

        // 2. Synthesis in-flight pause on success & OAuth failure -> both discarded
        lock_or_recover(&state.resident_agent)
            .chia
            .bots
            .tasks
            .push(crate::chia_bots::ChiaBotTask {
                id: "t-sync-1".to_string(),
                plan_id: "plan-sync-1".to_string(),
                bot_id: "b-sync-1".to_string(),
                project_id: "proj-p".to_string(),
                session_id: "s-1".to_string(),
                role: crate::chia_bots::ChiaBotRole::Researcher,
                objective: "調査".to_string(),
                depends_on: Vec::new(),
                status: "completed".to_string(),
                retry_count: 0,
                required_permission: ResidentPermission::Observe,
                agent_override: Some("claude_code".to_string()),
                execution_session_id: None,
                execution_pid: None,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: Some(100),
                result_summary: Some("ok".to_string()),
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: 110,
            });
        for mode in ["synth_ok", "oauth"] {
            run_inflight_synthesis_cancel_case(&state, &root, mode, |s| {
                lock_or_recover(&s.resident_agent).runtime.global_paused = true;
            });
        }
        // 依頼後に監視が無効化された場合も、その時点の処理結果を反映しない。
        run_inflight_synthesis_cancel_case(&state, &root, "synth_ok", |s| {
            lock_or_recover(&s.project_registry).projects[0].resident_agent.enabled = false;
        });
        lock_or_recover(&state.project_registry).projects[0].resident_agent.enabled = true;

        // 3. Resume -> synthesis runs exactly once
        let _ = fs::remove_file(&started_flag);
        fs::write(&mode_file, "synth_ok").expect("mode synth_ok");
        lock_or_recover(&state.resident_agent).runtime.global_paused = false;
        assert_resumed_chia_plans(&state);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    fn assert_resumed_chia_plans(state: &DesktopAppState) {
        state.synthesize_finished_chia_plans(Vec::new());
        state.synthesize_finished_chia_plans(Vec::new());
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.integrated_session_keys.contains("plan-sync-1"));
            assert_eq!(mgr.chia.decision.summary, "統合済み");
            assert_eq!(
                mgr.chia
                    .history
                    .iter()
                    .filter(|h| h.event_type == "synthesis")
                    .count(),
                1
            );
        }

        // 同じセッションの別計画は独立して統合し、成功を返すモデルでも失敗を残す。
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let mut completed = mgr.chia.bots.tasks[0].clone();
            completed.plan_id = "plan-sync-2".to_owned();
            completed.id = "t-sync-2".to_owned();
            let mut failed = completed.clone();
            failed.id = "t-sync-3".to_owned();
            failed.status = "failed".to_owned();
            failed.result_summary = None;
            failed.error_message = Some("検証失敗".to_owned());
            mgr.chia.bots.tasks.extend([completed, failed]);
        }
        state.synthesize_finished_chia_plans(Vec::new());
        state.synthesize_finished_chia_plans(Vec::new());
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.integrated_session_keys.contains("plan-sync-2"));
            let history = &mgr.chia.history;
            assert_eq!(history.iter().filter(|h| h.event_type == "synthesis").count(), 2);
            assert_eq!(history[0].outcome, "partial_failure");
            assert_eq!(history[0].summary, "派生Bot 1/2件が失敗: 統合済み");
        }
    }

    #[cfg(unix)]
    fn run_inflight_synthesis_cancel_case(
        state: &std::sync::Arc<DesktopAppState>,
        root: &Path,
        mode: &str,
        cancel: impl FnOnce(&DesktopAppState),
    ) {
        let started_flag = root.join("started");
        let release_flag = root.join("release");
        let _ = fs::remove_file(&started_flag);
        let _ = fs::remove_file(&release_flag);
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.runtime.global_paused = false;
            mgr.chia.decision.summary = "初期サマリー".to_string();
            mgr.chia.last_llm_error = None;
            mgr.chia.history.clear();
        }
        fs::write(root.join("mode"), mode).expect("write mode");
        let s = std::sync::Arc::clone(state);
        let h = std::thread::spawn(move || {
            s.try_synthesize_completed_chia_plan("proj-p", "s-1", "plan-sync-1");
        });
        crate::tests::wait_for_file(&started_flag, std::time::Duration::from_secs(10));
        // タスク完了通知と定期監視が競合しても、同じ計画の二度目の問い合わせは待たずに抜ける。
        let log = root.join("calls.log");
        let count = fs::metadata(&log).expect("first invocation").len();
        let (tx, rx) = std::sync::mpsc::channel();
        let concurrent = std::sync::Arc::clone(state);
        let second = std::thread::spawn(move || {
            concurrent.synthesize_finished_chia_plans(Vec::new());
            let _ = tx.send(());
        });
        let skipped = rx.recv_timeout(std::time::Duration::from_secs(3));
        cancel(state);
        fs::write(release_flag, "go").expect("release");
        h.join().expect("join synthesis");
        second.join().expect("join concurrent synthesis");
        assert!(skipped.is_ok(), "duplicate synthesis waited for the provider");
        assert_eq!(fs::metadata(log).expect("invocations").len(), count);
        let mgr = lock_or_recover(&state.resident_agent);
        assert!(mgr.synthesizing_plan_keys.is_empty());
        assert!(!mgr.chia.integrated_session_keys.contains("plan-sync-1"));
        assert_eq!(mgr.chia.decision.summary, "初期サマリー");
        assert!(mgr.chia.last_llm_error.is_none());
        assert!(mgr.chia.history.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn test_chia_pause_then_resume_discards_stale_eval_delegation_and_synthesis() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Arc;

        let root = make_temp_dir("chiasma-chia-pause-resume-gen");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        let started_flag = root.join("started");
        let release_flag = root.join("release");
        let mode_file = root.join("mode");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"s-1","title":"Target","agent":"claude_code","status":"needs_decision","stopReason":"disconnected","sessionLogs":[]}]}"#,
        )
        .expect("ws");

        let mock_claude = bin_dir.join("claude");
        let script = format!(
            "#!/bin/sh\ntouch \"{}\"\nwhile [ ! -f \"{}\" ]; do sleep 0.02; done\nMODE=$(cat \"{}\" 2>/dev/null || echo eval_auto)\nif [ \"$MODE\" = \"oauth\" ]; then\n  echo 'Error: OAuth token has expired. Please run claude auth login' >&2\n  exit 1\nfi\nif [ \"$MODE\" = \"synth_ok\" ]; then\n  printf '%s\\n' '{{\"summary\":\"再開後統合\",\"reason\":\"完了\"}}'\n  exit 0\nfi\nif [ \"$MODE\" = \"del_ok\" ]; then\n  printf '%s\\n' '{{\"intentSummary\":\"古い委任\",\"tasks\":[{{\"role\":\"researcher\",\"objective\":\"古い調査\",\"dependsOnIndices\":[]}}]}}'\n  exit 0\nfi\nprintf '%s\\n' '{{\"summary\":\"古い評価\",\"selectedCandidateKey\":\"proj-g:s-1:0:disconnected\",\"selectedSessionId\":\"s-1\",\"actionKind\":\"auto_resume\",\"reason\":\"古い理由\",\"orderedCandidateKeys\":[\"proj-g:s-1:0:disconnected\"],\"orderedSessionIds\":[\"s-1\"]}}'\n",
            started_flag.display(),
            release_flag.display(),
            mode_file.display(),
        );
        fs::write(&mock_claude, script).expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = Arc::new(DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true));
        if let Some(tc) = lock_or_recover(&state.toolchains).iter_mut().find(|t| t.id == "claude_code") {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-opus-5.5","chiaEffort":"high"}"#,
            )
            .expect("save settings");

        let proj = {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects[0].id = "proj-g".to_string();
            reg.projects[0].name = "ProjG".to_string();
            reg.projects[0].resident_agent.enabled = true;
            reg.projects[0].resident_agent.permission = ResidentPermission::AutoResume;
            reg.projects[0].clone()
        };
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.decision.permitted_project_count = 1;
            mgr.chia.decision.state = crate::chia::ChiaLifecycleState::Monitoring;
            mgr.chia.decision.summary = "初期サマリー".to_string();
            let cand = crate::chia::ChiaCandidate {
                project_id: "proj-g".to_string(),
                project_name: "ProjG".to_string(),
                session_id: "s-1".to_string(),
                kind: "quick_session".to_string(),
                epic_id: None,
                epic_name: None,
                title: "Target".to_string(),
                permission: "auto_resume".to_string(),
                action_kind: crate::chia::ChiaActionKind::EscalateAttention,
                executable_autonomously: false,
                reason: "初期".to_string(),
                factors: Default::default(),
                pr_number: None,
                pr_url: None,
                stop_reason: "disconnected".to_string(),
                waiting_ms: 0,
                blocked_work_count: 0,
            };
            mgr.chia.candidates = vec![cand];
        }

        // 1. Evaluation starts -> pause -> resume -> stale OK response must NOT apply auto_resume
        fs::write(&mode_file, "eval_auto").expect("mode");
        let s1 = Arc::clone(&state);
        let h1 = std::thread::spawn(move || s1.tick_resident_agents());
        wait_flag_exists(&started_flag);
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.set_global_paused(true);
            mgr.set_global_paused(false);
        }
        fs::write(&release_flag, "go").expect("release");
        h1.join().expect("join h1");
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.candidates.iter().all(|c| !c.executable_autonomously));
            assert_ne!(mgr.chia.decision.summary, "古い評価");
            assert!(mgr.chia.history.iter().all(|h| h.summary != "古い評価"));
        }

        // 2. Delegation starts -> pause -> resume -> stale OK response must NOT create bots
        let _ = fs::remove_file(&started_flag);
        let _ = fs::remove_file(&release_flag);
        fs::write(&mode_file, "del_ok").expect("mode");
        let s2 = Arc::clone(&state);
        let p2 = proj;
        let h2 = std::thread::spawn(move || {
            s2.plan_and_delegate_chia_bots(crate::chia_bots::Activation::Automatic, &p2, "s-1", "手動委任", "quick", None, None, 0)
        });
        wait_flag_exists(&started_flag);
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.set_global_paused(true);
            mgr.set_global_paused(false);
        }
        fs::write(&release_flag, "go").expect("release");
        assert!(h2.join().expect("join h2").is_err());
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.bots.tasks.is_empty());
            assert!(mgr
                .chia
                .history
                .iter()
                .all(|h| h.event_type != "bot_delegated" && h.event_type != "delegation_failed"));
        }

        // 3. Synthesis starts -> pause -> resume -> stale OAuth & OK responses discarded; fresh synthesis runs once
        lock_or_recover(&state.resident_agent)
            .chia
            .bots
            .tasks
            .push(crate::chia_bots::ChiaBotTask {
                id: "t-gen-1".to_string(),
                plan_id: "plan-gen-1".to_string(),
                bot_id: "b-gen-1".to_string(),
                project_id: "proj-g".to_string(),
                session_id: "s-1".to_string(),
                role: crate::chia_bots::ChiaBotRole::Researcher,
                objective: "調査".to_string(),
                depends_on: Vec::new(),
                status: "completed".to_string(),
                retry_count: 0,
                required_permission: ResidentPermission::Observe,
                agent_override: Some("claude_code".to_string()),
                execution_session_id: None,
                execution_pid: None,
                worktree_path: None,
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: Some(100),
                result_summary: Some("ok".to_string()),
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: 110,
            });
        let _ = fs::remove_file(&started_flag);
        let _ = fs::remove_file(&release_flag);
        fs::write(&mode_file, "oauth").expect("mode");
        let s3 = Arc::clone(&state);
        let h3 = std::thread::spawn(move || {
            s3.try_synthesize_completed_chia_plan("proj-g", "s-1", "plan-gen-1");
        });
        wait_flag_exists(&started_flag);
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.set_global_paused(true);
            mgr.set_global_paused(false);
        }
        fs::write(&release_flag, "go").expect("release");
        h3.join().expect("join h3");
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(!mgr.chia.integrated_session_keys.contains("plan-gen-1"));
            assert!(mgr.chia.last_llm_error.is_none());
            assert!(mgr
                .chia
                .history
                .iter()
                .all(|h| h.event_type != "synthesis" && h.event_type != "synthesis_failed"));
        }

        // Fresh synthesis after resume runs once
        let _ = fs::remove_file(&started_flag);
        fs::write(&mode_file, "synth_ok").expect("mode");
        state.synthesize_finished_chia_plans(Vec::new());
        state.synthesize_finished_chia_plans(Vec::new());
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.integrated_session_keys.contains("plan-gen-1"));
            assert_eq!(mgr.chia.decision.summary, "再開後統合");
            assert_eq!(
                mgr.chia.history.iter().filter(|h| h.event_type == "synthesis").count(),
                1
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    fn wait_flag_exists(flag: &Path) {
        crate::tests::wait_for_file(flag, std::time::Duration::from_secs(10));
    }

    struct MockOpsRunner {
        gh_responses: std::sync::Mutex<Vec<Result<String, String>>>,
        gh_calls: std::sync::Mutex<Vec<Vec<String>>>,
        shell_calls: std::sync::Mutex<Vec<String>>,
        shell_result: Result<String, String>,
        on_gh_hook: Option<Box<dyn Fn() + Send + Sync>>,
    }

    impl MockOpsRunner {
        fn new(gh_responses: Vec<Result<String, String>>, shell_result: Result<String, String>) -> Self {
            Self {
                gh_responses: std::sync::Mutex::new(gh_responses),
                gh_calls: std::sync::Mutex::new(Vec::new()),
                shell_calls: std::sync::Mutex::new(Vec::new()),
                shell_result,
                on_gh_hook: None,
            }
        }
    }

    impl crate::chia_operations::ChiaCommandRunner for MockOpsRunner {
        fn run_gh(&self, _repo_dir: &str, args: &[String]) -> Result<String, String> {
            self.gh_calls.lock().expect("lock").push(args.to_vec());
            if let Some(ref hook) = self.on_gh_hook {
                hook();
            }
            let mut q = self.gh_responses.lock().expect("lock");
            if q.is_empty() {
                Err("no mock response".to_string())
            } else {
                q.remove(0)
            }
        }

        fn run_shell(&self, _repo_dir: &str, command: &str) -> Result<String, String> {
            self.shell_calls.lock().expect("lock").push(command.to_string());
            self.shell_result.clone()
        }
    }

    #[test]
    fn test_production_patrol_phase_executes_auto_operations_and_respects_deny_ask_pause() {
        use crate::chia_operations::ChiaOperationStore;
        use crate::projects::{ChiaActionPermission, ChiaOperationKind, ChiaOperationPermissions};

        let root = make_temp_dir("chiasma-chia-prod-patrol");
        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("repo");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state.chiasma_home_dir();
        let proj = {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = &mut reg.projects[0];
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoFix;
            p.resident_agent.production_deploy_command = Some("echo deploy".to_string());
            let mut ops = ChiaOperationPermissions::default();
            ops.set(ChiaOperationKind::IssueClose, ChiaActionPermission::Auto);
            ops.set(ChiaOperationKind::ProductionDeploy, ChiaActionPermission::Deny);
            p.resident_agent.operation_permissions = ops;
            p.clone()
        };
        let sr = ProjectRegistryStore::storage_root_for_project(&chiasma_home, &proj);
        let ws_path_str = DesktopAppState::state_file_path_for_repo(&sr);
        let ws_path = Path::new(&ws_path_str);
        fs::create_dir_all(ws_path.parent().expect("parent")).expect("mkdir");

        // PR #10 is already MERGED while production_deploy is Deny (baseline), PR #11 is also MERGED with Issue #201
        let ws = r#"{
            "workspaceSaveVersion": 1,
            "epics": [],
            "quickSessions": [
                {"id": "s-merged-old", "title": "Old", "agent": "codex", "status": "needs_decision", "linkedPrs": [{"number": 10, "state": "MERGED"}]},
                {"id": "s-merged-issue", "title": "IssuePR", "agent": "codex", "status": "needs_decision", "linkedIssueNumber": 201, "linkedPrs": [{"number": 11, "state": "MERGED"}]}
            ]
        }"#;
        fs::write(ws_path, ws).expect("write ws");

        // Phase 1 collection with Some(generation) -> collect_only = true, must not execute yet
        let gen = lock_or_recover(&state.resident_agent).chia_pause_generation;
        let prev_rt = ResidentProjectPersisted::default();
        assert!(run_resident_project_tick_with_mode(
            &state,
            &proj,
            &sr,
            &chiasma_home,
            1_000,
            &prev_rt,
            &[],
            Some(gen),
        ));
        {
            let mgr = lock_or_recover(&state.resident_agent);
            // Both PR #10 and #11 are recorded in baseline while deploy is Deny
            assert!(mgr.chia.operations.baseline_merged_pr_keys.contains(&ChiaOperationStore::baseline_merged_pr_key(&proj.id, 10)));
            // Issue #201 close candidate is queued for Phase 3 execution
            assert!(mgr.chia.operations.pending_auto_candidates.iter().any(|c| matches!(c, crate::chia_operations::ChiaAutoOperationCandidate::IssueClose { issue_number: 201, .. })));
            assert!(mgr.chia.operations.records.is_empty());
        }

        // Paused execution phase must NOT execute anything
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.set_global_paused(true);
        }
        let mut collected = HashSet::new();
        collected.insert(proj.id.clone());
        let runner_paused = MockOpsRunner::new(Vec::new(), Ok("ok".to_string()));
        execute_chia_operation_candidates_with_runner(&state, &chiasma_home, 1_005, gen, &collected, &runner_paused, None);
        assert!(runner_paused.gh_calls.lock().expect("lock").is_empty());

        // Resume and re-collect -> Phase 3 executes Issue #201 close once
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.set_global_paused(false);
        }
        let gen2 = lock_or_recover(&state.resident_agent).chia_pause_generation;
        run_resident_project_tick_with_mode(&state, &proj, &sr, &chiasma_home, 1_010, &prev_rt, &[], Some(gen2));
        let runner_issue = MockOpsRunner::new(
            vec![
                Ok(r#"{"state":"MERGED","closingIssuesReferences":[{"number":201}]}"#.to_string()),
                Ok(r#"{"state":"OPEN","number":201}"#.to_string()),
                Ok(String::new()),
            ],
            Ok("ok".to_string()),
        );
        execute_chia_operation_candidates_with_runner(&state, &chiasma_home, 1_015, gen2, &collected, &runner_issue, None);
        assert_eq!(runner_issue.gh_calls.lock().expect("lock").len(), 3);
        assert!(lock_or_recover(&state.resident_agent).chia.operations.processed_post_merge_keys.contains(&ChiaOperationStore::post_merge_issue_key(&proj.id, 11, 201)));

        // Enable production_deploy -> PR #10 and #11 are in baseline, so they must NOT be deployed retroactively!
        let proj_deploy = {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects[0].resident_agent.operation_permissions.set(ChiaOperationKind::ProductionDeploy, ChiaActionPermission::Auto);
            reg.projects[0].clone()
        };
        record_merged_prs_baseline_for_project(&state, &proj_deploy);

        // Add newly merged PR #12 after deploy was enabled -> this one triggers deploy (and fails -> goes to attention, no retry)
        let ws2 = r#"{
            "workspaceSaveVersion": 2,
            "epics": [],
            "quickSessions": [
                {"id": "s-merged-old", "title": "Old", "agent": "codex", "status": "needs_decision", "linkedPrs": [{"number": 10, "state": "MERGED"}]},
                {"id": "s-merged-new", "title": "NewPR", "agent": "codex", "status": "needs_decision", "linkedPrs": [{"number": 12, "state": "MERGED"}]}
            ]
        }"#;
        fs::write(ws_path, ws2).expect("write ws2");
        state.invalidate_workspace_state_cache(&sr);

        run_resident_project_tick_with_mode(&state, &proj_deploy, &sr, &chiasma_home, 1_020, &prev_rt, &[], Some(gen2));
        let runner_fail_deploy = MockOpsRunner::new(Vec::new(), Err("deploy boom".to_string()));
        execute_chia_operation_candidates_with_runner(&state, &chiasma_home, 1_025, gen2, &collected, &runner_fail_deploy, None);
        assert_eq!(runner_fail_deploy.shell_calls.lock().expect("lock").len(), 1);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            let att_json = mgr.build_attention_json();
            assert!(att_json.contains("chia_production_deploy_failed"));
            assert!(mgr.chia.operations.processed_post_merge_keys.contains(&ChiaOperationStore::post_merge_deploy_key(&proj.id, 12)));
        }

        // Restart & re-tick -> PR #12 failed deploy and PR #11 issue close must NOT repeat
        let state_restarted = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let gen3 = lock_or_recover(&state_restarted.resident_agent).chia_pause_generation;
        run_resident_project_tick_with_mode(&state_restarted, &proj_deploy, &sr, &chiasma_home, 1_030, &prev_rt, &[], Some(gen3));
        assert!(lock_or_recover(&state_restarted.resident_agent).chia.operations.pending_auto_candidates.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_ask_approval_no_reenqueue_and_concurrent_reject_and_real_session_launch() {
        use std::sync::Arc;
        use crate::chia_operations::{ChiaApprovalItem, ChiaApprovalStatus};
        use crate::projects::{ChiaActionPermission, ChiaOperationKind, ChiaOperationPermissions};

        let root = make_temp_dir("chiasma-chia-ask-concurrent");
        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("repo");
        let state = Arc::new(DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true));
        let chiasma_home = state.chiasma_home_dir();
        let proj = {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = &mut reg.projects[0];
            p.resident_agent.enabled = true;
            let mut ops = ChiaOperationPermissions::default();
            ops.set(ChiaOperationKind::PrMerge, ChiaActionPermission::Ask);
            ops.set(ChiaOperationKind::AutoStartNewTask, ChiaActionPermission::Ask);
            p.resident_agent.operation_permissions = ops;
            p.clone()
        };
        let sr = ProjectRegistryStore::storage_root_for_project(&chiasma_home, &proj);
        let ws_path_str = DesktopAppState::state_file_path_for_repo(&sr);
        let ws_path = Path::new(&ws_path_str);
        fs::create_dir_all(ws_path.parent().expect("parent")).expect("mkdir");
        fs::write(ws_path, r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"s-existing","title":"Existing","agent":"codex","status":"running","linkedIssueNumber":50}]}"#).expect("ws");

        // 1. Collect open issues -> #50 is excluded (linked to existing session), #51 is queued as Ask approval
        let issue_runner = MockOpsRunner::new(
            vec![Ok(r#"[{"number":50,"title":"Existing","url":"u50"},{"number":51,"title":"New Task 51","url":"u51"}]"#.to_string())],
            Ok(String::new()),
        );
        let mut existing = HashSet::new();
        existing.insert("issue:50".to_string());
        collect_new_task_candidates_with_runner(&state, &proj, &existing, true, 100, &issue_runner);
        let appr_id = {
            let mgr = lock_or_recover(&state.resident_agent);
            assert_eq!(mgr.chia.operations.approvals.len(), 1);
            assert_eq!(mgr.chia.operations.approvals[0].issue_number, Some(51));
            mgr.chia.operations.approvals[0].id.clone()
        };

        // Approve AutoStartNewTask -> launches real session entry in workspace-state.json via mock launcher
        let launched_ids = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let launched_clone = Arc::clone(&launched_ids);
        let launcher = move |_p: &ProjectRecord, sid: &str, _t: &str, _inum: Option<u64>, _ev: &str| -> Result<(), String> {
            launched_clone.lock().expect("lock").push(sid.to_string());
            Ok(())
        };
        let approved = approve_chia_operation_with_runner(&state, &appr_id, 110, &issue_runner, Some(&launcher)).expect("approved");
        assert_eq!(approved.status, ChiaApprovalStatus::Executed);
        assert_eq!(launched_ids.lock().expect("lock").as_slice(), &["chia-task-issue-51".to_string()]);
        let ws_raw = fs::read_to_string(ws_path).expect("read ws");
        assert!(ws_raw.contains("chia-task-issue-51"));

        // Re-running collection must NOT re-enqueue executed approval
        let issue_runner2 = MockOpsRunner::new(
            vec![Ok(r#"[{"number":51,"title":"New Task 51","url":"u51"}]"#.to_string())],
            Ok(String::new()),
        );
        collect_new_task_candidates_with_runner(&state, &proj, &HashSet::new(), true, 120, &issue_runner2);
        assert_eq!(lock_or_recover(&state.resident_agent).chia.operations.approvals.len(), 1);

        // 2. Concurrent rejection while approval external command is in flight must preserve Rejected status
        let merge_appr_id = {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .operations
                .enqueue_or_refresh_approval(
                    ChiaApprovalItem {
                        id: "appr-concurrent-merge".to_string(),
                        project_id: proj.id.clone(),
                        project_name: proj.name.clone(),
                        operation: ChiaOperationKind::PrMerge,
                        target_id: "pr:88".to_string(),
                        title: "PR #88".to_string(),
                        summary: "merge".to_string(),
                        evidence: "PR #88".to_string(),
                        snapshot_fingerprint: "pr_merge:88:1234567abcdef".to_string(),
                        pr_number: Some(88),
                        issue_number: None,
                        session_id: None,
                        deploy_command: None,
                        status: ChiaApprovalStatus::Pending,
                        created_at_epoch: 130,
                        resolved_at_epoch: None,
                        resolution_reason: None,
                    },
                    130,
                )
                .expect("enqueued")
        };
        let state_for_hook = Arc::clone(&state);
        let id_for_hook = merge_appr_id.clone();
        let rejected_once = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let rejected_clone = Arc::clone(&rejected_once);
        let concurrent_runner = MockOpsRunner {
            gh_responses: std::sync::Mutex::new(vec![
                Ok(r#"{"state":"OPEN","headRefOid":"1234567abcdef"}"#.to_string()),
                Ok(r#"{"state":"OPEN","headRefOid":"1234567abcdef","mergeable":"MERGEABLE","reviewDecision":"APPROVED","statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"}]}"#.to_string()),
                Ok(r#"{"merged":true,"sha":"m-88"}"#.to_string()),
            ]),
            gh_calls: std::sync::Mutex::new(Vec::new()),
            shell_calls: std::sync::Mutex::new(Vec::new()),
            shell_result: Ok(String::new()),
            on_gh_hook: Some(Box::new(move || {
                if !rejected_clone.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    let mut mgr = lock_or_recover(&state_for_hook.resident_agent);
                    let _ = mgr.chia.operations.reject_approval(&id_for_hook, "並行却下", 131);
                }
            })),
        };
        let final_item = approve_chia_operation_with_runner(&state, &merge_appr_id, 132, &concurrent_runner, None).expect("returns item");
        assert_eq!(final_item.status, ChiaApprovalStatus::Rejected);

        // 3. Completing the launched session clears active_auto_starts
        let ws_done = r#"{"workspaceSaveVersion":2,"epics":[],"quickSessions":[{"id":"chia-task-issue-51","title":"New Task 51","agent":"codex","status":"done","linkedIssueNumber":51}]}"#;
        let parsed_done = JsonValue::parse(ws_done).expect("json");
        reconcile_workspace_auto_starts_and_merged_baseline(&state, &proj, &parsed_done);
        assert!(!lock_or_recover(&state.resident_agent).chia.operations.active_auto_starts.contains_key(&proj.id));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_auto_start_and_approval_roll_back_new_session_and_respect_retry_cooldown() {
        use std::sync::Arc;
        use crate::chia_operations::{ChiaApprovalItem, ChiaApprovalStatus, ChiaAutoOperationCandidate};
        use crate::projects::{ChiaActionPermission, ChiaOperationKind, ChiaOperationPermissions};

        let root = make_temp_dir("chiasma-chia-rollback");
        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("repo");
        let state = Arc::new(DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true));
        let chiasma_home = state.chiasma_home_dir();
        let proj = {
            let mut reg = lock_or_recover(&state.project_registry);
            let p = &mut reg.projects[0];
            p.resident_agent.enabled = true;
            let mut perms = ChiaOperationPermissions::default();
            perms.set(ChiaOperationKind::AutoStartNewTask, ChiaActionPermission::Auto);
            p.resident_agent.operation_permissions = perms;
            p.resident_agent.max_concurrent_auto_starts = 2;
            p.clone()
        };
        let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, &proj);
        let ws_path = DesktopAppState::state_file_path_for_repo(&storage_root);
        fs::create_dir_all(Path::new(&ws_path).parent().expect("parent")).expect("dir");
        atomic_write_string(
            Path::new(&ws_path),
            r#"{"workspaceSaveVersion":2,"epics":[],"quickSessions":[{"id":"existing-1","title":"Keep Me","agent":"codex","status":"done"}]}"#,
        )
        .expect("write ws");

        let read_quicks = || -> Vec<String> {
            let raw = fs::read_to_string(&ws_path).expect("read");
            let parsed = JsonValue::parse(&raw).expect("parse");
            parsed
                .get("quickSessions")
                .and_then(JsonValue::as_array)
                .expect("quicks")
                .iter()
                .filter_map(|q| q.get("id").and_then(JsonValue::as_str).map(ToString::to_string))
                .collect()
        };

        // 1. Auto-start fails -> newly created session is rolled back, existing session kept, failure recorded
        let fail_launcher: ChiaNewTaskLauncher<'_> = &|_, _, _, _, _| Err("launcher boom".to_string());
        let ok_launcher: ChiaNewTaskLauncher<'_> = &|_, _, _, _, _| Ok(());
        let mut collected = HashSet::new();
        collected.insert(proj.id.clone());
        let runner = MockOpsRunner::new(Vec::new(), Ok(String::new()));

        let gen = {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .operations
                .pending_auto_candidates
                .push(ChiaAutoOperationCandidate::NewTask {
                    project_id: proj.id.clone(),
                    issue_number: Some(71),
                    title: "Task 71".to_string(),
                    evidence: "Issue #71".to_string(),
                    existing_dedup_keys: HashSet::new(),
                });
            mgr.chia_pause_generation
        };
        execute_chia_operation_candidates_with_runner(&state, &chiasma_home, 1_000, gen, &collected, &runner, Some(fail_launcher));
        assert_eq!(read_quicks(), vec!["existing-1".to_string()]);
        {
            let mgr = lock_or_recover(&state.resident_agent);
            assert!(mgr.chia.history.iter().any(|h| h.outcome == "failed" && h.reason.contains("launcher boom")));
            assert!(mgr.chia.operations.auto_start_retry_blocked(&proj.id, "issue:71", 1_100));
            assert!(!mgr.chia.operations.auto_start_retry_blocked(&proj.id, "issue:71", 1_301));
        }

        // 2. Within cooldown (1_100), auto-start does NOT retry even with ok_launcher
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .operations
                .pending_auto_candidates
                .push(ChiaAutoOperationCandidate::NewTask {
                    project_id: proj.id.clone(),
                    issue_number: Some(71),
                    title: "Task 71".to_string(),
                    evidence: "Issue #71".to_string(),
                    existing_dedup_keys: HashSet::new(),
                });
        }
        execute_chia_operation_candidates_with_runner(&state, &chiasma_home, 1_100, gen, &collected, &runner, Some(ok_launcher));
        assert_eq!(read_quicks(), vec!["existing-1".to_string()]);

        // 3. After cooldown (1_301), auto-start retries and succeeds
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .operations
                .pending_auto_candidates
                .push(ChiaAutoOperationCandidate::NewTask {
                    project_id: proj.id.clone(),
                    issue_number: Some(71),
                    title: "Task 71".to_string(),
                    evidence: "Issue #71".to_string(),
                    existing_dedup_keys: HashSet::new(),
                });
        }
        execute_chia_operation_candidates_with_runner(&state, &chiasma_home, 1_301, gen, &collected, &runner, Some(ok_launcher));
        assert_eq!(read_quicks(), vec!["existing-1".to_string(), "chia-task-issue-71".to_string()]);

        // 4. Approval start fails -> newly created session is rolled back; next approval succeeds
        let appr_fail = {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .operations
                .enqueue_or_refresh_approval(
                    ChiaApprovalItem {
                        id: "appr-start-fail".to_string(),
                        project_id: proj.id.clone(),
                        project_name: proj.name.clone(),
                        operation: ChiaOperationKind::AutoStartNewTask,
                        target_id: "issue:72".to_string(),
                        title: "Task 72".to_string(),
                        summary: "start".to_string(),
                        evidence: "Issue #72".to_string(),
                        snapshot_fingerprint: "auto_start:issue:72".to_string(),
                        pr_number: None,
                        issue_number: Some(72),
                        session_id: None,
                        deploy_command: None,
                        status: ChiaApprovalStatus::Pending,
                        created_at_epoch: 1_310,
                        resolved_at_epoch: None,
                        resolution_reason: None,
                    },
                    1_310,
                )
                .expect("enqueue")
        };
        let failed_res = approve_chia_operation_with_runner(&state, &appr_fail, 1_311, &runner, Some(fail_launcher));
        assert!(failed_res.is_err());
        assert_eq!(
            lock_or_recover(&state.resident_agent)
                .chia
                .operations
                .approvals
                .iter()
                .find(|a| a.id == appr_fail)
                .map(|a| a.status),
            Some(ChiaApprovalStatus::Failed)
        );
        assert_eq!(read_quicks(), vec!["existing-1".to_string(), "chia-task-issue-71".to_string()]);

        let appr_ok = {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.operations.approvals.push(ChiaApprovalItem {
                id: "appr-start-ok".to_string(),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                operation: ChiaOperationKind::AutoStartNewTask,
                target_id: "issue:72".to_string(),
                title: "Task 72".to_string(),
                summary: "start".to_string(),
                evidence: "Issue #72".to_string(),
                snapshot_fingerprint: "auto_start:issue:72".to_string(),
                pr_number: None,
                issue_number: Some(72),
                session_id: None,
                deploy_command: None,
                status: ChiaApprovalStatus::Pending,
                created_at_epoch: 1_320,
                resolved_at_epoch: None,
                resolution_reason: None,
            });
            "appr-start-ok".to_string()
        };
        let ok_item = approve_chia_operation_with_runner(&state, &appr_ok, 1_321, &runner, Some(ok_launcher)).expect("ok item");
        assert_eq!(ok_item.status, ChiaApprovalStatus::Executed);
        assert_eq!(
            read_quicks(),
            vec![
                "existing-1".to_string(),
                "chia-task-issue-71".to_string(),
                "chia-task-issue-72".to_string()
            ]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn chia_llm_timeout_for_effort_scales_with_effective_effort() {
        assert_eq!(
            DesktopAppState::chia_llm_timeout_for_effort("antigravity", "gemini-4-carbon-low", ""),
            std::time::Duration::from_secs(60)
        );
        assert_eq!(
            DesktopAppState::chia_llm_timeout_for_effort("antigravity", "gemini-4-carbon-medium", ""),
            std::time::Duration::from_secs(120)
        );
        assert_eq!(
            DesktopAppState::chia_llm_timeout_for_effort("antigravity", "gemini-4-carbon-high", "high"),
            std::time::Duration::from_secs(180)
        );
        assert_eq!(
            DesktopAppState::chia_llm_timeout_for_effort("antigravity", "gemini-4-carbon-xhigh", "xhigh"),
            std::time::Duration::from_secs(240)
        );
        assert_eq!(
            DesktopAppState::chia_llm_timeout_for_effort("claude_code", "claude-opus-5.5", "low"),
            std::time::Duration::from_secs(60)
        );
        assert_eq!(
            DesktopAppState::chia_llm_timeout_for_effort("codex", "gpt-6.3-astra", "medium"),
            std::time::Duration::from_secs(120)
        );
        assert_eq!(
            DesktopAppState::chia_llm_timeout_for_effort("codex", "gpt-6.3-astra", "xhigh"),
            std::time::Duration::from_secs(240)
        );
    }

    #[test]
    fn chia_timeout_fallback_spec_downgrades_heavy_effort_to_low() {
        assert_eq!(
            DesktopAppState::chia_timeout_fallback_spec("antigravity", "gemini-4-carbon-high", "high"),
            Some(("gemini-4-carbon-low".to_string(), "low".to_string()))
        );
        assert_eq!(
            DesktopAppState::chia_timeout_fallback_spec("antigravity", "gemini-4-carbon-medium", ""),
            Some(("gemini-4-carbon-low".to_string(), "low".to_string()))
        );
        assert_eq!(
            DesktopAppState::chia_timeout_fallback_spec("antigravity", "gemini-4-carbon-low", ""),
            None
        );
        assert_eq!(
            DesktopAppState::chia_timeout_fallback_spec("antigravity", "gemini-4-carbon-low", "low"),
            None
        );
        assert_eq!(
            DesktopAppState::chia_timeout_fallback_spec("claude_code", "claude-opus-5-5@high", "high"),
            Some(("claude-opus-5-5".to_string(), "low".to_string()))
        );
        assert_eq!(
            DesktopAppState::chia_timeout_fallback_spec("codex", "gpt-6.3-astra", "low"),
            None
        );
    }

    #[test]
    fn chia_save_global_settings_clears_non_auth_error_on_model_change_and_keeps_auth_error() {
        let root = make_temp_dir("chia-settings-clear-err");
        let state = DesktopAppState::with_workspace_override(&root.to_string_lossy(), true);
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"antigravity","chiaModelId":"gemini-4-carbon-high","chiaEffort":"high"}"#,
            )
            .expect("save initial settings");
        let account_id = state.active_provider_account_id("antigravity");
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.last_llm_error = Some(build_chia_llm_error_info(
                crate::cli_llm::CliLlmError::Timeout,
                "antigravity",
                &account_id,
                "gemini-4-carbon-high",
                1_000,
            ));
        }
        // モデル / effort 変更で非認証エラーはクリアされる
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"antigravity","chiaModelId":"gemini-4-carbon-low","chiaEffort":"low"}"#,
            )
            .expect("save updated model");
        assert!(lock_or_recover(&state.resident_agent).chia.last_llm_error.is_none());

        // 同一プロバイダー・アカウント内の認証エラーはモデル変更だけでは維持される
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.last_llm_error = Some(build_chia_llm_error_info(
                crate::cli_llm::CliLlmError::ExitFailure(crate::cli_llm::ExitFailureKind::OAuthExpired),
                "antigravity",
                &account_id,
                "gemini-4-carbon-low",
                1_010,
            ));
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"antigravity","chiaModelId":"gemini-4-hydrogen","chiaEffort":"medium"}"#,
            )
            .expect("save another antigravity model");
        assert!(lock_or_recover(&state.resident_agent).chia.last_llm_error.is_some());

        // プロバイダー変更で認証エラーもクリアされる
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"codex","chiaModelId":"gpt-6.3-astra","chiaEffort":"medium"}"#,
            )
            .expect("switch provider");
        assert!(lock_or_recover(&state.resident_agent).chia.last_llm_error.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn chia_manual_reevaluation_clears_non_auth_error_with_zero_candidates() {
        let root = make_temp_dir("chia-manual-reeval-zero");
        let state = DesktopAppState::with_workspace_override(&root.to_string_lossy(), true);
        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            if let Some(proj) = reg.find_by_id_mut(&pid) {
                proj.resident_agent.enabled = true;
            }
        }
        let (provider, account_id, model_id, _) = state.chia_effective_provider_context();
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let mut info = build_chia_llm_error_info(
                crate::cli_llm::CliLlmError::Timeout,
                &provider,
                &account_id,
                &model_id,
                1_000,
            );
            info.source = "delegation".to_string();
            mgr.chia.last_llm_error = Some(info);
        }
        let _ = state.evaluate_chia_with_llm(true);
        assert!(lock_or_recover(&state.resident_agent).chia.last_llm_error.is_none());

        // 認証エラーは手動再評価でも候補0件時には維持される
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.last_llm_error = Some(build_chia_llm_error_info(
                crate::cli_llm::CliLlmError::ExitFailure(crate::cli_llm::ExitFailureKind::NotLoggedIn),
                &provider,
                &account_id,
                &model_id,
                1_010,
            ));
        }
        let _ = state.evaluate_chia_with_llm(true);
        assert!(lock_or_recover(&state.resident_agent).chia.last_llm_error.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn chia_cancel_route_interrupts_evaluation_without_recording_error() {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chia-cancel-route");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let started_marker = root.join("mock_started");
        let mock_claude = bin_dir.join("claude");
        fs::write(
            &mock_claude,
            format!(
                "#!/bin/sh\ntouch \"{}\"\nsleep 10\n",
                started_marker.display()
            ),
        )
        .expect("write mock claude");
        let mut perms = fs::metadata(&mock_claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_claude, perms).expect("chmod");

        let state = std::sync::Arc::new(DesktopAppState::with_workspace_override(
            &root.to_string_lossy(),
            true,
        ));
        if let Some(tc) = lock_or_recover(&state.toolchains)
            .iter_mut()
            .find(|t| t.id == "claude_code")
        {
            tc.available = true;
            tc.binary_path = Some(mock_claude.to_string_lossy().to_string());
        }
        state
            .save_global_settings_json(
                r#"{"chiaModelMode":"custom","chiaAgent":"claude_code","chiaModelId":"claude-sonnet-4-6","chiaEffort":"medium"}"#,
            )
            .expect("save settings");

        let pid = state.active_project_id();
        {
            let mut reg = lock_or_recover(&state.project_registry);
            if let Some(proj) = reg.find_by_id_mut(&pid) {
                proj.resident_agent.enabled = true;
            }
        }
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.attention_by_project.insert(
                pid.clone(),
                vec![ResidentAttentionItem {
                    project_id: pid.clone(),
                    project_name: "Test".to_string(),
                    kind: "quick_session".to_string(),
                    session_id: "s-cancel-1".to_string(),
                    epic_id: None,
                    epic_name: None,
                    title: "Slow Eval".to_string(),
                    agent: "claude_code".to_string(),
                    stop_reason: "disconnected".to_string(),
                    reason_label: "停止中".to_string(),
                    question_summary: String::new(),
                    last_action_text: None,
                    pr_number: None,
                    pr_url: None,
                    waiting_ms: 15_000,
                    blocked_work_count: 0,
                    priority_score: 100,
                }],
            );
        }

        let state_bg = std::sync::Arc::clone(&state);
        let handle = std::thread::spawn(move || state_bg.evaluate_chia_with_llm(true));

        let wait_start = std::time::Instant::now();
        while !started_marker.exists() && wait_start.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(started_marker.exists(), "mock CLI did not start in time");

        let cancel_start = std::time::Instant::now();
        let cancel_resp = crate::server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/cancel",
            "{}",
        );
        let parsed = agent_kanban_core::json::JsonValue::parse(&cancel_resp).expect("valid status json");
        assert!(parsed.get("decision").is_some());

        let _eval_resp = handle.join().expect("evaluation thread join");
        assert!(
            cancel_start.elapsed() < std::time::Duration::from_secs(2),
            "cancel should interrupt sleeping CLI promptly"
        );
        let mgr = lock_or_recover(&state.resident_agent);
        assert!(!mgr.chia_evaluating);
        assert!(mgr.chia.last_llm_error.is_none());

        drop(mgr);
        let _ = fs::remove_dir_all(&root);
    }
}
