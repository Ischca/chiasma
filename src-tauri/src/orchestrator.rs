use crate::goals::{
    collect_assistant_texts, launch_agent_turn, launch_agent_turn_with_harness, live, n, now,
    LaunchApproval,
    number, obj, parse_image_paths, process_alive_since, report_from_messages,
    result_from_messages, result_json, s, text, worker_failure, worker_report,
};
use crate::session_proposals::{title_key, MAX_PROPOSALS_PER_REVIEW, MAX_PROPOSALS_PER_RUN};
use crate::subagents::{native_model, SubagentOverrides};
use crate::{server::LocalBridgeServer, DesktopAppState};
use agent_kanban_core::{
    acp,
    atomic_write_string,
    json::JsonValue as J,
    lock_or_recover,
    metrics::{self, Key as MetricKey},
    models::{HarnessMode, SessionStatus, StructuredSessionEvent},
    runner::{SessionOrigin, SessionStreamSnapshot},
    truncate_utf8_bytes,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

static ORCH_RUN_SEQ: AtomicU64 = AtomicU64::new(1);
static ORCH_REV_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_rev() -> u64 {
    ORCH_REV_SEQ.fetch_add(1, Ordering::Relaxed)
}

fn sync_rev_seq(records: &[OrchestratorRun]) {
    let max_rev = records.iter().map(|r| r.updated_at).max().unwrap_or(0);
    let target = max_rev.saturating_add(1).max(1);
    ORCH_REV_SEQ.fetch_max(target, Ordering::Relaxed);
}
const LEGACY_REVIEW_LIMIT_ERROR: &str = "追加作業の上限に達しました。残作業の進め方を確認してください。";
const ADDITIONAL_INSTRUCTION: &str = "\n追加指示:\n";
const MAX_ACTIVITY_EVENTS: usize = 256;
const MAX_RUN_ACTIVITIES: usize = 32;
const MAX_STORED_RUNS: usize = 40;
const MAX_REVIEW_ROUNDS: u64 = 12;
const REVIEW_SKIP_MAX_CHANGED_FILES: usize = 8;
const REVIEW_SKIP_MAX_CHANGED_LINES: u32 = 400;

fn compact_persisted_event(mut parsed: J) -> J {
    if let J::Object(ref mut fields) = parsed {
        let kind = fields.get("kind").and_then(J::as_str).unwrap_or("");
        match kind {
            "tool_result" => {
                if let Some(output) = fields.get("output").and_then(J::as_str) {
                    if output.len() > 2048 {
                        let truncated = truncate_utf8_bytes(output, 2048).to_string();
                        fields.insert("output".into(), s(&truncated));
                    }
                }
            }
            "file_diff" => {
                if let Some(diff) = fields.get("diff").and_then(J::as_str) {
                    if diff.len() > 2048 {
                        let truncated = truncate_utf8_bytes(diff, 2048).to_string();
                        fields.insert("diff".into(), s(&truncated));
                    }
                }
            }
            _ => {}
        }
    }
    parsed
}

#[derive(Clone, Debug)]
pub(crate) struct Activity {
    phase: String,
    task_id: String,
    after_log_id: String,
    external_session_id: Option<String>,
    pub(crate) pid: u32,
    status: String,
    agent: String,
    model: String,
    events: Vec<J>,
    processed_event_seq: u64,
    pub(crate) last_progress_at: u64,
    answer_len: Option<u64>,
    reported_tasks: Vec<String>,
    /// Wall-clock start, persisted so a phase that spans an app restart still gets a duration.
    started_at_ms: u64,
    /// Owning run id for metrics only (hashed when recorded); not persisted.
    metrics_run: String,
}

impl Activity {
    pub(crate) fn json(&self) -> J {
        obj(vec![
            ("phase", s(&self.phase)),
            ("task_id", s(&self.task_id)),
            ("after_log_id", s(&self.after_log_id)),
            ("external_session_id", self.external_session_id.as_deref().map_or(J::Null, s)),
            ("pid", n(self.pid as u64)),
            ("status", s(&self.status)),
            ("agent", s(&self.agent)),
            ("model", s(&self.model)),
            ("events", J::Array(self.events.clone())),
            ("processed_event_seq", n(self.processed_event_seq)),
            ("last_progress_at", n(self.last_progress_at)),
            ("answer_len", self.answer_len.map_or(J::Null, n)),
            ("started_at_ms", n(self.started_at_ms)),
            (
                "reported_tasks",
                J::Array(self.reported_tasks.iter().map(|id| s(id)).collect()),
            ),
        ])
    }

    pub(crate) fn read(value: &J) -> Self {
        let events = value
            .get("events")
            .and_then(J::as_array)
            .unwrap_or(&[])
            .to_vec();
        let processed_event_seq = value
            .get("processed_event_seq")
            .and_then(J::as_u64)
            .unwrap_or(events.len() as u64);
        Self {
            phase: text(value, "phase").into(),
            task_id: text(value, "task_id").into(),
            after_log_id: text(value, "after_log_id").into(),
            external_session_id: value.get("external_session_id").and_then(J::as_str).map(str::to_owned),
            pid: number(value, "pid") as u32,
            status: text(value, "status").into(),
            agent: text(value, "agent").into(),
            model: text(value, "model").into(),
            events,
            processed_event_seq,
            last_progress_at: number(value, "last_progress_at"),
            answer_len: value.get("answer_len").and_then(J::as_u64),
            started_at_ms: number(value, "started_at_ms"),
            metrics_run: String::new(),
            reported_tasks: value
                .get("reported_tasks")
                .and_then(J::as_array)
                .unwrap_or(&[])
                .iter()
                .filter_map(J::as_str)
                .map(str::to_owned)
                .collect(),
        }
    }

    pub(crate) fn new(phase: &str, task_id: String, pid: u32) -> Self {
        Self {
            phase: phase.into(),
            task_id,
            after_log_id: String::new(),
            external_session_id: None,
            pid,
            status: "running".into(),
            agent: String::new(),
            model: String::new(),
            events: vec![],
            processed_event_seq: 0,
            last_progress_at: now(),
            answer_len: None,
            reported_tasks: vec![],
            started_at_ms: metrics::unix_ms(),
            metrics_run: String::new(),
        }
    }

    /// Updates the status and records an `orchestrator.phase` span when a live phase ends.
    fn set_status(&mut self, status: &str) {
        let was_live = self.is_live();
        status.clone_into(&mut self.status);
        if !was_live || self.is_live() || self.started_at_ms == 0 || !metrics::enabled() {
            return;
        }
        let (model, effort) = metrics::model_spec_labels(&self.model);
        let attrs = metrics::Attrs::new()
            .label(MetricKey::Phase, &self.phase)
            .label(MetricKey::Agent, &self.agent)
            .opt(MetricKey::Model, model)
            .opt(MetricKey::Effort, effort)
            .label(MetricKey::Outcome, status)
            .with(MetricKey::Pid, self.pid)
            .opt(
                MetricKey::Run,
                (!self.metrics_run.is_empty()).then(|| metrics::Label::hashed(&self.metrics_run)),
            );
        let elapsed = metrics::unix_ms().saturating_sub(self.started_at_ms);
        metrics::record_span("orchestrator.phase", std::time::Duration::from_millis(elapsed), attrs);
    }

    pub(crate) fn mark_interrupted(&mut self) {
        self.set_status("interrupted");
    }

    fn messages(&self) -> Vec<String> {
        collect_assistant_texts(self.events.iter().map(|e| (text(e, "kind"), text(e, "text"))))
    }

    pub(crate) fn is_worker(&self) -> bool {
        self.phase == "worker"
    }

    pub(crate) fn is_live(&self) -> bool {
        matches!(self.status.as_str(), "running" | "awaiting_approval")
    }

    pub(crate) fn task_id(&self) -> &str {
        &self.task_id
    }

    pub(crate) fn capture(
        &mut self,
        snapshot: Option<&SessionStreamSnapshot>,
        origin: SessionOrigin,
    ) -> bool {
        if let Some(snapshot) =
            snapshot.filter(|snap| snap.pid == Some(self.pid) && snap.origin == origin)
        {
            self.record(snapshot)
        } else {
            self.set_status("interrupted");
            true
        }
    }

    pub(crate) fn capture_with_seq(
        &mut self,
        snapshot_seq: Option<&agent_kanban_core::runner::SessionStreamSnapshotWithSeq>,
        origin: SessionOrigin,
    ) -> bool {
        if let Some(ss) = snapshot_seq
            .filter(|ss| ss.snapshot.pid == Some(self.pid) && ss.snapshot.origin == origin)
        {
            self.record_with_seq(&ss.snapshot, ss.base_event_seq)
        } else {
            self.set_status("interrupted");
            true
        }
    }

    pub(crate) fn record(&mut self, snapshot: &SessionStreamSnapshot) -> bool {
        self.record_with_seq(snapshot, 0)
    }

    pub(crate) fn record_with_seq(
        &mut self,
        snapshot: &SessionStreamSnapshot,
        base_event_seq: u64,
    ) -> bool {
        let status = match snapshot.status {
            SessionStatus::Idle => "interrupted",
            SessionStatus::Running => "running",
            SessionStatus::AwaitingApproval => "awaiting_approval",
            SessionStatus::Completed => "completed",
            SessionStatus::Failed => "failed",
        };
        let external_session_id = snapshot.external_session_id.as_ref().or(self.external_session_id.as_ref());
        let total_seq = base_event_seq.saturating_add(snapshot.events.len() as u64);
        if total_seq < self.processed_event_seq {
            self.events.clear();
            self.processed_event_seq = 0;
        }
        let has_new_events = self.processed_event_seq < total_seq;
        if !has_new_events
            && self.status == status
            && self.external_session_id.as_ref() == external_session_id
        {
            return false;
        }
        let start_idx = self
            .processed_event_seq
            .saturating_sub(base_event_seq)
            .min(snapshot.events.len() as u64) as usize;
        for event in snapshot.events[start_idx..]
            .iter()
            .filter(|event| !matches!(event, StructuredSessionEvent::SystemInit { .. }))
        {
            let Ok(parsed) = J::parse(&LocalBridgeServer::serialize_event(event)) else {
                continue;
            };
            let parsed = compact_persisted_event(parsed);
            if text(&parsed, "kind") == "agent_delta" {
                if let Some(prev) = self.events.last_mut().filter(|e| text(e, "kind") == "agent_delta") {
                    let appended = text(&parsed, "text");
                    if let J::Object(fields) = prev {
                        let existing = fields.get("text").and_then(J::as_str).unwrap_or("");
                        let combined = format!("{existing}{appended}");
                        fields.insert("text".into(), s(&combined));
                        continue;
                    }
                }
            } else if text(&parsed, "kind") == "agent_message" {
                let incoming_trimmed = text(&parsed, "text").trim().to_string();
                if !incoming_trimmed.is_empty() {
                    if let Some(prev) = self.events.last_mut() {
                        let prev_kind = text(prev, "kind");
                        let prev_trimmed = text(prev, "text").trim();
                        if prev_kind == "agent_delta" && incoming_trimmed.starts_with(prev_trimmed) {
                            *prev = parsed;
                            continue;
                        }
                        if prev_kind == "agent_message" && prev_trimmed == incoming_trimmed {
                            continue;
                        }
                    }
                }
            }
            self.events.push(parsed);
        }
        if self.events.len() > MAX_ACTIVITY_EVENTS {
            let excess = self.events.len() - MAX_ACTIVITY_EVENTS;
            self.events.drain(0..excess);
        }
        self.processed_event_seq = total_seq;
        self.last_progress_at = now();
        self.external_session_id = external_session_id.cloned();
        self.set_status(status);
        true
    }
}

#[derive(Clone, Debug)]
pub struct OrchestratorSubtask {
    pub id: String,
    pub title: String,
    pub role: String,
    pub prompt: String,
    pub status: String,
    pub summary: String,
    source: Option<SubtaskSource>,
    context_from: Option<Vec<u64>>,
    writes: Vec<String>,
    reads: Vec<String>,
    shared_resources: Vec<String>,
    has_side_effects: bool,
}

#[derive(Clone, Debug)]
struct ParallelWorktreeInfo {
    path: String,
    branch: String,
    repo: String,
}

impl ParallelWorktreeInfo {
    fn json(&self) -> J {
        obj(vec![
            ("path", s(&self.path)),
            ("branch", s(&self.branch)),
            ("repo", s(&self.repo)),
        ])
    }

    fn read(v: &J) -> Option<Self> {
        let path = text(v, "path").trim();
        let branch = text(v, "branch").trim();
        let repo = text(v, "repo").trim();
        (!path.is_empty() && !branch.is_empty()).then(|| Self {
            path: path.into(),
            branch: branch.into(),
            repo: repo.into(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubtaskSource {
    Plan,
    Review,
}

impl OrchestratorSubtask {
    fn json(&self) -> J {
        obj(vec![
            ("id", s(&self.id)),
            ("title", s(&self.title)),
            ("role", s(&self.role)),
            ("prompt", s(&self.prompt)),
            ("status", s(&self.status)),
            ("summary", s(&self.summary)),
            (
                "source",
                match self.source {
                    Some(SubtaskSource::Plan) => s("orchestrator_plan"),
                    Some(SubtaskSource::Review) => s("orchestrator_review"),
                    None => J::Null,
                },
            ),
            (
                "after",
                self.context_from.as_ref().map_or(J::Null, |items| {
                    J::Array(items.iter().copied().map(n).collect())
                }),
            ),
            ("writes", J::Array(self.writes.iter().map(|p| s(p)).collect())),
            ("reads", J::Array(self.reads.iter().map(|p| s(p)).collect())),
            (
                "shared_resources",
                J::Array(self.shared_resources.iter().map(|r| s(r)).collect()),
            ),
            ("has_side_effects", J::Bool(self.has_side_effects)),
        ])
    }

    fn read_str_list(v: &J, key: &str) -> Vec<String> {
        v.get(key)
            .and_then(J::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(J::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn read(v: &J) -> Self {
        Self {
            id: text(v, "id").into(),
            title: text(v, "title").into(),
            role: text(v, "role").into(),
            prompt: text(v, "prompt").into(),
            status: text(v, "status").into(),
            summary: text(v, "summary").into(),
            source: match text(v, "source") {
                "orchestrator_plan" => Some(SubtaskSource::Plan),
                "orchestrator_review" => Some(SubtaskSource::Review),
                _ => None,
            },
            context_from: read_context_from(v).ok().flatten(),
            writes: Self::read_str_list(v, "writes"),
            reads: Self::read_str_list(v, "reads"),
            shared_resources: Self::read_str_list(v, "shared_resources"),
            has_side_effects: v.get("has_side_effects") == Some(&J::Bool(true)),
        }
    }
}

#[derive(Clone, Debug)]
pub struct OrchestratorRun {
    pub id: String,
    pub session_id: String,
    pub trigger_log_id: String,
    pub title: String,
    pub objective: String,
    pub repo: String,
    pub cwd: String,
    pub branch: String,
    pub orchestrator_agent: String,
    pub orchestrator_model: String,
    pub worker_agent: String,
    pub worker_model: String,
    pub approval: String,
    pub status: String,
    paused_status: String,
    pub plan_summary: String,
    pub subtasks: Vec<OrchestratorSubtask>,
    pub active_subtask_idx: usize,
    pub review_summary: String,
    pub question: String,
    pub answer: String,
    last_answer_start: Option<usize>,
    pub last_error: String,
    requires_user_decision: bool,
    pub rounds: u64,
    pub worker_pid: u64,
    pub started_at: u64,
    pub updated_at: u64,
    pub managed_by: String,
    pub harness_mode: String,
    pub limit_policy: String,
    pub verifier_agent: String,
    pub verifier_model: String,
    pub verification_gate_summary: String,
    pub verification_gate_fingerprint: String,
    pub review_baseline_head: String,
    pub skip_review_on_pass: bool,
    pub skip_plan_when_simple: bool,
    plan_replaced_during_worker: bool,
    manual_review_requested: bool,
    pub image_paths: Vec<String>,
    activity: Vec<Activity>,
    submissions: Vec<J>,
    conversation_history: String,
    wait_for_direct_turn: bool,
    parallel_workers: Vec<(usize, String, u64)>,
    parallel_worktrees: std::collections::HashMap<String, ParallelWorktreeInfo>,
    recorded_spine_status: String,
    last_failure_prefix: String,
    consecutive_same_failures: u32,
    /// `separate_sessions` of the latest review verdict, recorded as proposals after the store lock
    /// is released. Not persisted: a proposal lives on the owner session once recorded.
    pending_separate_sessions: Vec<J>,
    /// Titles of every `separate_sessions` entry accepted in this run. Review rounds re-propose
    /// the same work in new words, so the run-wide set and cap are the deterministic stop.
    proposed_session_titles: Vec<String>,
}

impl OrchestratorRun {
    pub fn json(&self) -> J {
        let images: Vec<J> = self.image_paths.iter().map(|p| s(p)).collect();
        obj(vec![
            ("id", s(&self.id)),
            ("session_id", s(&self.session_id)),
            ("trigger_log_id", s(&self.trigger_log_id)),
            ("title", s(&self.title)),
            ("objective", s(&self.objective)),
            ("repo", s(&self.repo)),
            ("worktree_path", s(&self.cwd)),
            ("branch", s(&self.branch)),
            ("orchestrator_agent", s(&self.orchestrator_agent)),
            ("orchestrator_model", s(&self.orchestrator_model)),
            ("worker_agent", s(&self.worker_agent)),
            ("worker_model", s(&self.worker_model)),
            ("approval", s(&self.approval)),
            ("status", s(&self.status)),
            ("paused_status", s(&self.paused_status)),
            ("resume_requires_answer", J::Bool(self.requires_answer())),
            ("plan_summary", s(&self.plan_summary)),
            (
                "subtasks",
                J::Array(self.subtasks.iter().map(OrchestratorSubtask::json).collect()),
            ),
            ("active_subtask_idx", n(self.active_subtask_idx as u64)),
            ("review_summary", s(&self.review_summary)),
            ("question", s(&self.question)),
            ("answer", s(&self.answer)),
            (
                "last_answer_start",
                self.last_answer_start.map_or(J::Null, |start| n(start as u64)),
            ),
            ("last_error", s(&self.last_error)),
            ("requires_user_decision", J::Bool(self.requires_user_decision)),
            ("rounds", n(self.rounds)),
            ("worker_pid", n(self.worker_pid)),
            ("started_at", n(self.started_at)),
            ("updated_at", n(self.updated_at)),
            ("managed_by", s(&self.managed_by)),
            ("harness_mode", s(&self.harness_mode)),
            ("limit_policy", s(&self.limit_policy)),
            ("verifier_agent", s(&self.verifier_agent)),
            ("verifier_model", s(&self.verifier_model)),
            ("verification_gate_summary", s(&self.verification_gate_summary)),
            ("verification_gate_fingerprint", s(&self.verification_gate_fingerprint)),
            ("review_baseline_head", s(&self.review_baseline_head)),
            ("skip_review_on_pass", J::Bool(self.skip_review_on_pass)),
            ("skip_plan_when_simple", J::Bool(self.skip_plan_when_simple)),
            ("plan_replaced_during_worker", J::Bool(self.plan_replaced_during_worker)),
            ("manual_review_requested", J::Bool(self.manual_review_requested)),
            ("planner_session_id", s(&self.planner_sid())),
            ("image_paths", J::Array(images)),
            ("submissions", J::Array(self.submissions.clone())),
            ("conversation_history", s(&self.conversation_history)),
            ("wait_for_direct_turn", J::Bool(self.wait_for_direct_turn)),
            (
                "proposed_session_titles",
                J::Array(self.proposed_session_titles.iter().map(|k| s(k)).collect()),
            ),
            (
                "activity",
                J::Array(self.activity.iter().map(Activity::json).collect()),
            ),
            (
                "parallel_worktrees",
                obj(self
                    .parallel_worktrees
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.json()))
                    .collect()),
            ),
            (
                "parallel_workers",
                J::Array(
                    self.parallel_workers
                        .iter()
                        .map(|(task_idx, sid, pid)| {
                            obj(vec![
                                ("task_idx", n(*task_idx as u64)),
                                ("sid", s(sid)),
                                ("pid", n(*pid)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }

    fn read(v: &J) -> Result<Self, String> {
        if text(v, "id").is_empty()
            || text(v, "session_id").is_empty()
            || text(v, "objective").is_empty()
        {
            return Err("保存されたオーケストレーター実行データが不正です".into());
        }
        Ok(Self {
            id: text(v, "id").into(),
            session_id: text(v, "session_id").into(),
            trigger_log_id: text(v, "trigger_log_id").into(),
            title: text(v, "title").into(),
            objective: text(v, "objective").into(),
            repo: text(v, "repo").into(),
            cwd: text(v, "worktree_path").into(),
            branch: text(v, "branch").into(),
            orchestrator_agent: text(v, "orchestrator_agent").into(),
            orchestrator_model: text(v, "orchestrator_model").into(),
            worker_agent: text(v, "worker_agent").into(),
            worker_model: text(v, "worker_model").into(),
            approval: text(v, "approval").into(),
            status: text(v, "status").into(),
            paused_status: text(v, "paused_status").into(),
            plan_summary: text(v, "plan_summary").into(),
            subtasks: v
                .get("subtasks")
                .and_then(J::as_array)
                .unwrap_or(&[])
                .iter()
                .map(OrchestratorSubtask::read)
                .collect(),
            active_subtask_idx: number(v, "active_subtask_idx") as usize,
            review_summary: text(v, "review_summary").into(),
            question: text(v, "question").into(),
            answer: text(v, "answer").into(),
            last_answer_start: v
                .get("last_answer_start")
                .and_then(J::as_u64)
                .and_then(|start| usize::try_from(start).ok()),
            last_error: text(v, "last_error").into(),
            requires_user_decision: v
                .get("requires_user_decision")
                .and_then(J::as_bool)
                .unwrap_or_else(|| {
                    text(v, "status") == "needs_input"
                        && text(v, "last_error").is_empty()
                        && !text(v, "question").is_empty()
                }),
            rounds: number(v, "rounds"),
            worker_pid: number(v, "worker_pid"),
            started_at: number(v, "started_at"),
            updated_at: number(v, "updated_at"),
            managed_by: {
                let raw = text(v, "managed_by");
                if raw.is_empty() { "orchestrator".into() } else { raw.into() }
            },
            harness_mode: {
                let raw = text(v, "harness_mode");
                if raw.is_empty() { "native_first".into() } else { raw.into() }
            },
            limit_policy: {
                let raw = text(v, "limit_policy");
                if raw.is_empty() { "manual".into() } else { raw.into() }
            },
            verifier_agent: text(v, "verifier_agent").into(),
            verifier_model: text(v, "verifier_model").into(),
            verification_gate_summary: text(v, "verification_gate_summary").into(),
            verification_gate_fingerprint: text(v, "verification_gate_fingerprint").into(),
            review_baseline_head: text(v, "review_baseline_head").into(),
            skip_review_on_pass: v.get("skip_review_on_pass").and_then(J::as_bool).unwrap_or(true),
            skip_plan_when_simple: v.get("skip_plan_when_simple").and_then(J::as_bool).unwrap_or(true),
            plan_replaced_during_worker: v.get("plan_replaced_during_worker") == Some(&J::Bool(true)),
            manual_review_requested: v.get("manual_review_requested") == Some(&J::Bool(true)),
            image_paths: parse_image_paths(v),
            submissions: v
                .get("submissions")
                .and_then(J::as_array)
                .unwrap_or(&[])
                .to_vec(),
            conversation_history: text(v, "conversation_history").into(),
            wait_for_direct_turn: v.get("wait_for_direct_turn") == Some(&J::Bool(true)),
            parallel_workers: v
                .get("parallel_workers")
                .and_then(J::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|entry| {
                            let sid = text(entry, "sid").trim();
                            let pid = number(entry, "pid");
                            let task_idx = number(entry, "task_idx") as usize;
                            (!sid.is_empty() && pid > 0).then(|| (task_idx, sid.to_string(), pid))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            parallel_worktrees: v
                .get("parallel_worktrees")
                .and_then(J::as_object)
                .map(|map| {
                    map.iter()
                        .filter_map(|(k, val)| ParallelWorktreeInfo::read(val).map(|info| (k.clone(), info)))
                        .collect()
                })
                .unwrap_or_default(),
            recorded_spine_status: {
                let st = text(v, "status");
                if matches!(st, "complete" | "needs_input" | "failed") {
                    st.into()
                } else {
                    String::new()
                }
            },
            last_failure_prefix: String::new(),
            consecutive_same_failures: 0,
            pending_separate_sessions: Vec::new(),
            proposed_session_titles: v
                .get("proposed_session_titles")
                .and_then(J::as_array)
                .unwrap_or(&[])
                .iter()
                .filter_map(|k| k.as_str().map(str::to_string))
                .collect(),
            activity: v
                .get("activity")
                .and_then(J::as_array)
                .unwrap_or(&[])
                .iter()
                .map(Activity::read)
                .collect(),
        })
    }

    fn question_sid(&self) -> String {
        format!("{}-orch-question", self.id)
    }

    fn planner_sid(&self) -> String {
        format!("{}-orch-plan", self.id)
    }

    fn pause(&mut self) {
        if self.status == "queued" && !self.paused_status.is_empty() {
            self.status = "paused".into();
        } else if self.status != "paused" {
            self.paused_status = std::mem::replace(&mut self.status, "paused".into());
        }
    }

    fn interrupt_pending_questions(&mut self, sids_to_kill: &mut Vec<String>) {
        if !self.submissions.iter().any(pending_question) {
            return;
        }
        sids_to_kill.push(self.question_sid());
        for entry in self.submissions.iter_mut().filter(|entry| pending_question(entry)) {
            if let J::Object(fields) = entry {
                fields.insert("reply".into(), s("回答を停止しました。"));
            }
        }
    }

    fn interrupt_parallel_workers(
        &mut self,
        state: &DesktopAppState,
        sids_to_kill: &mut Vec<String>,
    ) -> Vec<(usize, String, u64, bool)> {
        let mut stopped = Vec::new();
        for (task_idx, pw_sid, pw_pid) in std::mem::take(&mut self.parallel_workers) {
            let had_snapshot = state.runner.snapshot(&pw_sid).is_some();
            if let Some(task) = self.subtasks.get_mut(task_idx) {
                if task.status == "running" {
                    task.status = "pending".into();
                }
                let task_id = task.id.clone();
                if let Some(activity) = self.activity.iter_mut().rev().find(|a| a.task_id == task_id && a.is_live()) {
                    activity.mark_interrupted();
                }
            }
            sids_to_kill.push(pw_sid.clone());
            stopped.push((task_idx, pw_sid, pw_pid, had_snapshot));
        }
        stopped
    }

    fn reconcile_parallel_worktrees_for_stopped(
        &mut self,
        state: &DesktopAppState,
        stopped_workers: &[(usize, String, u64, bool)],
    ) -> bool {
        let mut changed = false;
        for &(task_idx, ref pw_sid, pw_pid, had_snapshot) in stopped_workers {
            if self.parallel_workers.iter().any(|(_, active_sid, _)| active_sid == pw_sid) {
                continue;
            }
            let Some(info) = self.parallel_worktrees.get(pw_sid).cloned() else {
                continue;
            };
            let runner_live = state.runner.snapshot(pw_sid).is_some_and(|s| live(&s));
            let os_live_or_unknown = !had_snapshot
                && (pw_pid == 0
                    || self.started_at == 0
                    || process_alive_since(pw_pid, self.started_at));
            let has_changes = worktree_has_unintegrated_changes(&self.cwd, &info);
            if runner_live || os_live_or_unknown || has_changes {
                let reason = if runner_live || os_live_or_unknown {
                    "再起動または停止処理後にプロセス終了を確認できないため、未統合の並列作業を保全しました"
                } else {
                    "未統合の並列作業を保全しました"
                };
                let notice = format!("{reason}（ブランチ: {}, パス: {}）", info.branch, info.path);
                let target_task = self
                    .subtasks
                    .get_mut(task_idx)
                    .filter(|t| {
                        pw_sid == &format!("{}-w-{}", self.id, t.id)
                            || pw_sid.starts_with(&format!("{}-w-{}-", self.id, t.id))
                    });
                if let Some(task) = target_task {
                    if task.summary.is_empty() {
                        task.summary = notice;
                        changed = true;
                    } else if !task.summary.contains(&notice) {
                        task.summary = format!("{notice}\n{}", task.summary);
                        changed = true;
                    }
                }
            } else {
                self.parallel_worktrees.remove(pw_sid);
                cleanup_parallel_worktree(state, &info);
                changed = true;
            }
        }
        changed
    }

    fn clear_paused_needs_input(&mut self) -> bool {
        if self.paused_status != "needs_input" {
            return false;
        }
        self.question.clear();
        self.last_error.clear();
        self.requires_user_decision = false;
        self.paused_status = if self.subtasks.is_empty() {
            "planning".into()
        } else if self.subtasks.iter().any(|task| task.status == "pending") {
            "ready_subtask".into()
        } else {
            "ready_review".into()
        };
        true
    }

    fn interrupt_live_work(
        &mut self,
        state: &DesktopAppState,
        sids_to_kill: &mut Vec<String>,
    ) -> Vec<(usize, String, u64, bool)> {
        self.interrupt_pending_questions(sids_to_kill);
        self.capture_activity(state);
        self.pause();
        let stopped_pw = self.interrupt_parallel_workers(state, sids_to_kill);
        if self.clear_paused_needs_input() {
            return stopped_pw;
        }
        let retry_phase = match self.paused_status.as_str() {
            "executing_subtask"
                if state.runner.snapshot(&self.session_id).is_some_and(|snapshot| {
                    snapshot.pid.map(u64::from) == Some(self.worker_pid)
                        && snapshot.origin == SessionOrigin::OrchestratorWorker
                        && live(&snapshot)
                }) =>
            {
                if let Some(task) = self.subtasks.get_mut(self.active_subtask_idx) {
                    task.status = "pending".into();
                }
                self.worker_pid = 0;
                sids_to_kill.push(self.session_id.clone());
                Some("ready_subtask")
            }
            phase @ ("planning_active" | "reviewing")
                if state.runner.snapshot(&self.planner_sid()).as_ref().is_some_and(live) =>
            {
                sids_to_kill.push(self.planner_sid());
                Some(if phase == "planning_active" { "planning" } else { "ready_review" })
            }
            _ => None,
        };
        if let Some(phase) = retry_phase {
            self.paused_status = phase.into();
            if let Some(activity) = self.activity.last_mut().filter(|activity| activity.is_live()) {
                activity.mark_interrupted();
            }
        }
        if !sids_to_kill.iter().any(|sid| sid == &self.planner_sid()) {
            sids_to_kill.push(self.planner_sid());
        }
        stopped_pw
    }

    fn add_answer(&mut self, answer: &str, distinct_message: bool) {
        let previous = if self.answer.is_empty() {
            self.objective.rsplit(ADDITIONAL_INSTRUCTION).next().unwrap_or("")
        } else {
            self.answer.get(self.last_answer_start.unwrap_or(0)..).unwrap_or(&self.answer)
        };
        if answer.is_empty() || (!distinct_message && answer == previous.trim()) {
            return;
        }
        if !self.answer.is_empty() {
            self.answer.push('\n');
        }
        self.last_answer_start = Some(self.answer.len());
        self.answer.push_str(answer);
    }

    fn resume(&mut self) {
        self.question.clear();
        self.last_error.clear();
        self.requires_user_decision = false;
        self.status = match std::mem::take(&mut self.paused_status).as_str() {
            status @ ("planning" | "planning_active" | "ready_subtask" | "executing_subtask"
                | "ready_review" | "reviewing") => status.into(),
            _ if self.subtasks.is_empty() => "planning".into(),
            _ if self.subtasks.iter().any(|task| task.status == "running") => {
                "executing_subtask".into()
            }
            _ if self.subtasks.iter().any(|task| task.status == "pending") => "ready_subtask".into(),
            _ => "ready_review".into(),
        };
    }

    fn waiting_for_answer(&self) -> bool {
        self.status == "needs_input"
            || (self.status == "paused" && self.paused_status == "needs_input")
    }

    fn waiting_on_direct_turn(&self, state: &DesktopAppState) -> bool {
        (self.status == "ready_subtask" || (self.status == "planning" && self.wait_for_direct_turn))
            && state.runner.busy_origin(&self.session_id) == Some(SessionOrigin::Direct)
    }

    fn stop_on_launch_failure(&mut self, error: &str, failover_to: Option<&str>) {
        self.last_error = error.into();
        self.question = launch_failure_question(error, failover_to);
        self.requires_user_decision = false;
        self.status = "needs_input".into();
    }

    fn requires_answer(&self) -> bool {
        self.waiting_for_answer()
            && self.last_error != LEGACY_REVIEW_LIMIT_ERROR
            && (self.requires_user_decision || self.last_error.is_empty())
    }

    fn is_direct_managed(&self) -> bool {
        self.managed_by == "direct"
    }

    /// Full-auto runs still narrow planner/researcher/reviewer turns to `plan_only`; this keeps
    /// the run's own choice so those read-only turns do not wait on approval cards.
    fn runs_unattended(&self) -> bool {
        acp::is_unattended_approval(&self.approval)
    }

    fn blocks_session_queue(&self) -> bool {
        !self.is_direct_managed()
            && matches!(
                self.status.as_str(),
                "planning" | "planning_active" | "ready_subtask" | "executing_subtask" | "ready_review" | "reviewing"
            )
    }

    fn task_ran_for_current_answer(&self, task_id: &str) -> bool {
        let current_answer_len = self.answer.len() as u64;
        self.activity
            .iter()
            .rev()
            .find(|a| a.is_worker() && a.task_id == task_id)
            .map_or(self.answer.is_empty(), |a| a.answer_len == Some(current_answer_len))
    }

    fn has_worker_progress_since(&self, task_id: &str) -> bool {
        let Some(last_pos) = self
            .activity
            .iter()
            .rposition(|a| a.is_worker() && a.task_id == task_id)
        else {
            return false;
        };
        self.activity[last_pos + 1..]
            .iter()
            .any(|a| a.is_worker() && a.task_id != task_id && a.status == "completed")
    }

    fn same_review_intent(a: &OrchestratorSubtask, b: &OrchestratorSubtask) -> bool {
        let p_a = title_key(&a.prompt);
        let p_b = title_key(&b.prompt);
        !p_a.is_empty()
            && p_a == p_b
            && a.role == b.role
            && norm_scope_list(&a.writes) == norm_scope_list(&b.writes)
    }

    fn find_redundant_review_target(
        &self,
        task: &OrchestratorSubtask,
        seen: &[OrchestratorSubtask],
    ) -> Option<RedundantTarget> {
        if let Some(pos) = seen.iter().position(|other| Self::same_review_intent(task, other)) {
            return Some(RedundantTarget::KeptNew(pos));
        }
        let pos = self.subtasks.iter().position(|existing| {
            if !Self::same_review_intent(task, existing) {
                return false;
            }
            let same_answer_no_progress = self.task_ran_for_current_answer(&existing.id)
                && !self.has_worker_progress_since(&existing.id);
            match existing.status.as_str() {
                "pending" | "running" => true,
                "completed" => same_answer_no_progress,
                "failed" => {
                    same_answer_no_progress
                        && (self.consecutive_same_failures >= 2
                            || existing.source == Some(SubtaskSource::Review))
                }
                _ => false,
            }
        })?;
        Some(RedundantTarget::Existing(pos))
    }

    fn add_review_tasks(&mut self, review: &J) -> Result<(), String> {
        if self.rounds >= MAX_REVIEW_ROUNDS {
            return Err(LEGACY_REVIEW_LIMIT_ERROR.into());
        }
        let parsed = parse_plan(self, review, SubtaskSource::Review)?;
        let orig_len = self.subtasks.len();
        let mut tasks = Vec::with_capacity(parsed.len());
        let mut orig_to_target: Vec<Option<RedundantTarget>> = Vec::with_capacity(parsed.len());
        for task in parsed {
            if let Some(target) = self.find_redundant_review_target(&task, &tasks) {
                orig_to_target.push(Some(target));
            } else {
                orig_to_target.push(Some(RedundantTarget::KeptNew(tasks.len())));
                tasks.push(task);
            }
        }
        if tasks.is_empty() {
            if self.subtasks.iter().any(|t| t.status == "pending") {
                self.rounds = self.rounds.saturating_add(1);
                self.status = "ready_subtask".into();
                return Ok(());
            }
            return Err("重複または進展のない追加作業が提案されたため、続行方針を確認してください。".into());
        }
        let insert_pos = self
            .subtasks
            .iter()
            .position(|t| t.status == "pending")
            .unwrap_or(orig_len);
        let remap = build_review_remap(orig_len, insert_pos, tasks.len(), &orig_to_target);
        for (k, task) in tasks.iter_mut().enumerate() {
            task.id = format!("subtask-{}", orig_len + k + 1);
        }
        let mut merged = self.subtasks.clone();
        remap_subtask_deps(&mut merged, &remap);
        remap_subtask_deps(&mut tasks, &remap);
        merged.splice(insert_pos..insert_pos, tasks);
        if has_dependency_cycle(&merged) {
            return Err("循環する依存関係(after)が指定されました".into());
        }
        self.subtasks = merged;
        self.rounds = self.rounds.saturating_add(1);
        self.status = "ready_subtask".into();
        Ok(())
    }

    fn continue_on_request(&mut self, use_proposed_work: bool) {
        let saved_review = if use_proposed_work && self.last_error == LEGACY_REVIEW_LIMIT_ERROR {
            self.saved_planner_result("review", "verdict").and_then(Result::ok)
        } else {
            None
        };
        self.resume();
        if self.status == "ready_review" {
            if let Some(review) = saved_review.filter(|v| text(v, "verdict") == "continue") {
                // Older bridges saved the proposed work before stopping at their
                // round limit. If it cannot be read, ask the reviewer again.
                let _ = self.add_review_tasks(&review);
            }
        }
    }

    fn queue_continuation(&mut self, use_proposed_work: bool) {
        self.continue_on_request(use_proposed_work);
        self.paused_status = std::mem::replace(&mut self.status, "queued".into());
    }

    fn has_submission(&self, id: &str) -> bool {
        !id.is_empty()
            && (self.trigger_log_id == id
                || self.submissions.iter().any(|entry| text(entry, "id") == id))
    }

    fn progress_reply(&self, waiting_on_direct: bool) -> String {
        let completed = self.subtasks.iter().filter(|task| task.status == "completed").count();
        let next = self.subtasks.iter().find(|task| task.status == "pending");
        let active = self.subtasks.get(self.active_subtask_idx).filter(|task| task.status == "running");
        let mut reply = match self.status.as_str() {
            "queued" => "先行する作業の完了を待っています。".into(),
            "planning" if waiting_on_direct => "通常会話の終了後に計画の作成を始めます。".into(),
            "planning" | "planning_active" => "実行計画を作成しています。".into(),
            "ready_subtask" => next.map_or_else(
                || "未着手のサブタスクはありません。".into(),
                |task| if waiting_on_direct {
                    format!("通常会話の終了後に「{}」を開始します。", task.title)
                } else {
                    format!("次は「{}」です。", task.title)
                },
            ),
            "executing_subtask" => active.map_or_else(
                || "実行中のサブタスク名を取得できませんでした。".into(),
                |task| format!("「{}」を実行しています。", task.title),
            ),
            "ready_review" => "全体レビューの開始待ちです。".into(),
            "reviewing" => "全体レビュー中です。".into(),
            "needs_input" => "判断を待っています。".into(),
            "paused" => active.map_or_else(
                || "実行は一時停止中です。".into(),
                |task| format!("実行は「{}」の段階で一時停止中です。", task.title),
            ),
            "complete" => "実行は完了しています。".into(),
            _ => format!("保存されている実行状態は「{}」です。", self.status),
        };
        if !self.subtasks.is_empty() {
            reply.push_str(&format!(" サブタスクは{}件中{completed}件が完了しました。", self.subtasks.len()));
        }
        if matches!(self.status.as_str(), "planning_active" | "executing_subtask" | "reviewing")
            && self.activity.last().is_some_and(|activity| activity.status == "awaiting_approval")
        {
            reply.push_str(" 承認待ちです。");
        }
        if matches!(self.status.as_str(), "needs_input" | "paused") {
            let reason = if self.question.trim().is_empty() { &self.last_error } else { &self.question };
            if !reason.trim().is_empty() {
                reply.push_str(&format!("\n\n{}", reason.trim()));
            } else {
                reply.push_str(" 停止理由は記録されていません。");
            }
        }
        let has_result = |task: &OrchestratorSubtask| {
            matches!(task.status.as_str(), "completed" | "failed") && !task.summary.trim().is_empty()
        };
        let latest_task = self.activity.iter().rev()
            .filter(|activity| activity.is_worker())
            .find_map(|activity| self.subtasks.iter().find(|task| task.id == activity.task_id && has_result(task)))
            .or_else(|| self.subtasks.iter().rev().find(|task| has_result(task)));
        let has_current_review = self.status == "complete"
            || (self.waiting_for_answer() && self.activity.last().is_none_or(|activity| {
                activity.phase == "review" && activity.status == "completed"
            }));
        let result = if has_current_review && !self.review_summary.trim().is_empty() {
            format!("全体レビューの結果\n{}", self.review_summary.trim())
        } else if let Some(task) = latest_task {
            let outcome = if task.status == "completed" { "完了" } else { "失敗" };
            format!("「{}」の{}時の報告\n{}", task.title, outcome, task.summary.trim())
        } else if !self.plan_summary.trim().is_empty() {
            format!("保存済みの実行方針\n{}", self.plan_summary.trim())
        } else {
            String::new()
        };
        if !result.is_empty() {
            reply.push_str("\n\n");
            reply.push_str(truncate_utf8_bytes(&result, 1500));
        }
        reply
    }

    fn review_agent_and_model(&self) -> (String, String) {
        let agent = if !self.verifier_agent.is_empty() {
            self.verifier_agent.clone()
        } else {
            self.orchestrator_agent.clone()
        };
        let model = if !self.verifier_model.is_empty() {
            self.verifier_model.clone()
        } else if !self.verifier_agent.is_empty() && self.verifier_agent != self.orchestrator_agent {
            String::new()
        } else {
            self.orchestrator_model.clone()
        };
        (agent, model)
    }

    fn start_activity(&mut self, phase: &str, task_id: String, pid: u32, reported_tasks: Vec<String>) {
        let mut activity = Activity::new(phase, task_id, pid);
        let (agent, model) = match phase {
            "worker" => (self.worker_agent.clone(), self.worker_model.clone()),
            "review" => self.review_agent_and_model(),
            _ => (self.orchestrator_agent.clone(), self.orchestrator_model.clone()),
        };
        activity.agent = agent;
        activity.model = model;
        activity.after_log_id = self.submissions.iter().rev()
            .find(|entry| text(entry, "question").is_empty() && text(entry, "reply").is_empty())
            .map_or(self.trigger_log_id.as_str(), |entry| text(entry, "id")).into();
        activity.answer_len = Some(self.answer.len() as u64);
        activity.reported_tasks = reported_tasks;
        activity.metrics_run.clone_from(&self.id);
        self.activity.push(activity);
        if self.activity.len() > MAX_RUN_ACTIVITIES {
            let excess = self.activity.len() - MAX_RUN_ACTIVITIES;
            self.activity.drain(0..excess);
        }
    }

    fn planner_context_changed(&self) -> bool {
        self.activity
            .iter()
            .rev()
            .find(|activity| matches!(activity.phase.as_str(), "plan" | "review"))
            .and_then(|activity| activity.answer_len)
            .is_some_and(|len| len != self.answer.len() as u64)
    }

    fn capture_activity(&mut self, state: &DesktopAppState) -> bool {
        let mut changed = false;
        for (_, pw_sid, pw_pid) in &self.parallel_workers {
            if let Some(activity) = self
                .activity
                .iter_mut()
                .rev()
                .find(|a| a.is_worker() && u64::from(a.pid) == *pw_pid && a.is_live())
            {
                changed |= activity.capture_with_seq(
                    state.runner.snapshot_with_seq(pw_sid).as_ref(),
                    SessionOrigin::OrchestratorWorker,
                );
            }
        }
        let has_parallel = !self.parallel_workers.is_empty();
        let planner_sid = self.planner_sid();
        let Some(activity) = self.activity.last_mut() else {
            return changed;
        };
        if !activity.is_live() || (has_parallel && activity.is_worker()) {
            return changed;
        }
        let (sid, origin) = if activity.is_worker() {
            (&self.session_id, SessionOrigin::OrchestratorWorker)
        } else {
            (&planner_sid, SessionOrigin::Managed)
        };
        changed | activity.capture_with_seq(state.runner.snapshot_with_seq(sid).as_ref(), origin)
    }

    fn record_finished_activity(&mut self, snapshot: &SessionStreamSnapshot) {
        if let Some(activity) = self
            .activity
            .iter_mut()
            .rev()
            .find(|activity| snapshot.pid == Some(activity.pid))
        {
            activity.record(snapshot);
        }
    }

    fn normalize_error_prefix(err: &str) -> String {
        err.trim().chars().take(120).collect()
    }

    fn record_failure_for_antithrash(&mut self, err: &str) {
        let prefix = Self::normalize_error_prefix(err);
        if prefix.is_empty() {
            return;
        }
        if self.last_failure_prefix == prefix {
            self.consecutive_same_failures = self.consecutive_same_failures.saturating_add(1);
        } else {
            self.last_failure_prefix = prefix;
            self.consecutive_same_failures = 1;
        }
    }

    fn reset_antithrash(&mut self) {
        self.last_failure_prefix.clear();
        self.consecutive_same_failures = 0;
    }

    fn finish_subtask(&mut self, succeeded: bool, summary: String) {
        if let Some(task) = self.subtasks.get_mut(self.active_subtask_idx) {
            task.status = if succeeded { "completed" } else { "failed" }.into();
            task.summary = if summary.trim().is_empty() {
                if succeeded { "完了" } else { "実行エラーで中断" }.into()
            } else {
                summary
            };
        }
        let next = if succeeded && self.subtasks.iter().any(|task| task.status == "pending") {
            "ready_subtask"
        } else {
            "ready_review"
        };
        if self.status == "paused" {
            self.paused_status = next.into();
        } else {
            self.status = next.into();
        }
        self.updated_at = next_rev();
    }

    fn phase_idle_timeout(&self, snapshot: &SessionStreamSnapshot, limit: u64) -> bool {
        if snapshot.status == SessionStatus::AwaitingApproval {
            return false;
        }
        let last_progress = self
            .activity
            .iter()
            .rev()
            .find(|activity| Some(activity.pid) == snapshot.pid)
            .map(|activity| activity.last_progress_at)
            .filter(|&ts| ts > 0)
            .unwrap_or(self.started_at);
        last_progress > 0 && now().saturating_sub(last_progress) >= limit
    }

    fn saved_planner_result(&self, phase: &str, key: &str) -> Option<Result<J, String>> {
        let activity = self.activity.last().filter(|a| a.phase == phase && a.status == "completed")?;
        Some(result_from_messages(activity.messages().iter().rev().map(String::as_str), key))
    }

    fn apply_config_overrides(&mut self, state: &DesktopAppState, body: &J) {
        let orch_agent = text(body, "orchestrator_agent");
        if matches!(orch_agent, "codex" | "claude_code" | "antigravity") {
            self.orchestrator_agent = orch_agent.into();
        }
        let orch_model = text(body, "orchestrator_model");
        if !orch_model.is_empty() {
            self.orchestrator_model = bound_planner_model(orch_model);
        }
        let overrides =
            SubagentOverrides::read(body, "worker_agent", "worker_model", "worker_effort");
        if !overrides.is_empty() && overrides.validate().is_ok() {
            let child = state.resolve_subagent(&overrides, &self.orchestrator_agent);
            if matches!(child.agent.as_str(), "codex" | "claude_code" | "antigravity") {
                self.worker_agent = child.agent;
                self.worker_model = child.model;
            }
        }
        let approval = text(body, "approval_mode");
        if !approval.is_empty() {
            self.approval = approval.into();
        }
        let harness = text(body, "harness_mode");
        if !harness.is_empty() {
            self.harness_mode = harness.into();
        }
        let policy = text(body, "limit_policy");
        if !policy.is_empty() {
            self.limit_policy = policy.into();
        }
        let ver_agent = text(body, "verifier_agent");
        if matches!(ver_agent, "codex" | "claude_code" | "antigravity") {
            self.verifier_agent = ver_agent.into();
        }
        if body.get("verifier_model").is_some() {
            self.verifier_model = bound_planner_model(text(body, "verifier_model"));
        }
        let model_spec = text(body, "model_spec");
        if !model_spec.is_empty() {
            self.worker_model = model_spec.into();
        }
        self.skip_review_on_pass = body
            .get("skip_review_on_pass")
            .and_then(J::as_bool)
            .unwrap_or(self.skip_review_on_pass);
        self.skip_plan_when_simple = body
            .get("skip_plan_when_simple")
            .and_then(J::as_bool)
            .unwrap_or(self.skip_plan_when_simple);
    }

    fn recover_finished_subtask(&mut self) -> bool {
        let Some(task) = self.subtasks.get(self.active_subtask_idx) else {
            return false;
        };
        let Some(activity) = self.activity.last().filter(|activity| {
            task.status == "running"
                && activity.is_worker()
                && activity.task_id == task.id
                && u64::from(activity.pid) == self.worker_pid
                && matches!(activity.status.as_str(), "completed" | "failed")
        }) else {
            return false;
        };
        let succeeded = activity.status == "completed";
        let mut summary = report_from_messages(&activity.messages());
        if !succeeded {
            if let Some(event) = activity.events.iter().rev().find(|e| text(e, "kind") == "turn_failed") {
                let error = truncate_utf8_bytes(text(event, "error"), 1_000);
                summary = format!("{error}\n{summary}").trim().to_owned();
            }
        }
        self.finish_subtask(succeeded, summary);
        true
    }
}

fn load_from_repo(repo: &str) -> (Vec<OrchestratorRun>, Option<String>) {
    let path = PathBuf::from(repo).join(".chiasma/orchestrator.json");
    let loaded = if path.exists() {
        fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| J::parse(&raw))
            .and_then(|v| {
                v.as_array()
                    .ok_or_else(|| "オーケストレーターの保存形式が不正です".to_string())
                    .map(|items| {
                        let mut records = Vec::with_capacity(items.len());
                        for item in items {
                            match OrchestratorRun::read(item) {
                                Ok(rec) => records.push(rec),
                                Err(err) => {
                                    eprintln!("[chiasma][orchestrator] skipping corrupt run record: {err}");
                                }
                            }
                        }
                        records
                    })
            })
    } else {
        Ok(vec![])
    };
    match loaded {
        Ok(records) => (records, None),
        Err(error) => (vec![], Some(error)),
    }
}

struct OrchestratorInner {
    repo: String,
    records: Vec<OrchestratorRun>,
    load_error: Option<String>,
    dirty_save: bool,
}

pub struct OrchestratorStore {
    inner: Mutex<OrchestratorInner>,
    tick_lock: Mutex<()>,
    save_lock: Mutex<()>,
    /// Time spent in each run status (planning, needs_input, queued, ...), including waits.
    status_clock: Mutex<metrics::StatusClock>,
}

fn is_progress_question(prompt: &str) -> bool {
    let normalized = prompt
        .trim()
        .trim_end_matches(['?', '？', '。', '！', '!'])
        .to_lowercase();
    let normalized = normalized.trim_end();
    if ["未着手", "サブエージェント", "サブタスク"].iter().any(|term| normalized.contains(term))
        && ["どうなってるの", "どうなってる", "どうなっていますか", "進んでいますか"]
            .iter().any(|ending| normalized.ends_with(ending))
    {
        return true;
    }
    matches!(
        normalized,
        "進捗" | "進捗は" | "進捗どう" | "進捗はどう" | "進捗報告"
            | "進捗を教えて" | "進捗を教えてください" | "進捗を報告して"
            | "現在の進捗を教えて" | "現在の進捗を教えてください"
            | "進捗はどうですか" | "進捗どうですか" | "進捗状況を教えてください"
            | "進捗はどうなっていますか" | "進捗どうなってる" | "進捗を報告してください"
            | "どうなってる" | "どうなってますか" | "今どうなってる" | "今どうなっていますか" | "今どこまで進んだ"
            | "いまどうなっていますか" | "今どんな状況" | "今の状況を教えてください"
            | "どこまで進んだ" | "どこまで進んでる" | "どこまで進みましたか"
            | "今どこまで進んでいますか" | "まだ作業中ですか"
            | "止まってる" | "止まっていますか" | "まだ動いてる" | "まだ動いていますか"
            | "status" | "progress" | "any updates" | "what's the status"
            | "how's it going" | "how is it going" | "how is progress"
    )
}

fn composer_message(message: &str) -> &str {
    message
        .strip_prefix("[添付コンテキスト: ")
        .and_then(|rest| rest.split_once("] "))
        .map_or(message, |(_, message)| message)
}

fn starts_separate_task(message: &str) -> bool {
    let Some((label, objective)) = message.split_once([':', '：']) else {
        return false;
    };
    !objective.trim().is_empty() && matches!(
        label.trim().to_ascii_lowercase().as_str(),
        "別件" | "新しいタスク" | "新規タスク" | "new task" | "separate task" | "unrelated"
    )
}

// Question punctuation can follow a direct request in the same message.
// Check the user's own clauses, excluding quoted examples such as 「再開して」.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ExecutionRequest {
    Work,
    Resume,
    ResumeAll,
}

fn execution_request(message: &str) -> Option<ExecutionRequest> {
    let mut visible = String::new();
    let mut until = None;
    for ch in message.chars() {
        if let Some(end) = until {
            if ch == end { until = None; }
        } else {
            until = match ch {
                '「' => Some('」'), '『' => Some('』'), '“' => Some('”'),
                '"' | '`' => Some(ch), _ => None,
            };
            visible.push(if until.is_some() { ' ' } else { ch });
        }
    }
    let mut result = None;
    for clause in visible.to_lowercase().split(['。', '.', '！', '!', '？', '?', '、', '\n', ';', '；']) {
        let clause = clause.trim();
        // Match a request attached to the verb. A polite question about how to
        // resume ("再開の方法を教えてください") must leave the original pause intact.
        let request_ending = |tail: &str| {
            tail.is_empty() || (["ください", "下さい", "ほしい", "欲しい", "もらえ", "もらいた",
                "くれる", "くれません", "いただけ", "いって", "おいて"]
                .iter().any(|form| tail.starts_with(form))
                && !["わけではな", "訳ではな", "とは言", "という意味", "とはどういう"]
                    .iter().any(|qualification| tail.contains(qualification)))
        };
        let requests_verb = |verb: &str| clause.match_indices(verb).any(|(pos, _)| {
            let rest = clause[pos + verb.len()..].trim_start();
            let rest = rest.strip_prefix('を').unwrap_or(rest).trim_start();
            let rest = ["そちらで", "順次", "順番に", "まず", "こちらで"]
                .iter().find_map(|prefix| rest.strip_prefix(prefix)).unwrap_or(rest).trim_start();
            let request = if verb.ends_with('て') { Some(rest) } else { rest.strip_prefix("して") };
            request.is_some_and(request_ending)
                || ["お願い", "頼みます"].iter().any(|form| rest.starts_with(form))
                || clause == verb
        });
        let english = ["could you please ", "can you please ", "would you please ", "could you ",
            "would you ", "can you ", "please "].iter().find_map(|p| clause.strip_prefix(p))
            .unwrap_or(clause).split_whitespace().next().unwrap_or("");
        let recovering_tasks = requests_verb("復旧") && ["タスク", "計画", "エージェント"]
            .iter().any(|subject| clause.contains(subject));
        if recovering_tasks || ["再開", "続行", "再実行", "再試行", "続けて"].into_iter().any(requests_verb)
            || matches!(english, "resume" | "continue" | "retry" | "restart")
        {
            if ["順次", "順番に", "まとめて", "全部", "すべて", "全て", "resume all", "resume the remaining",
                "continue all", "continue the remaining"].iter().any(|scope| clause.contains(scope))
                || (recovering_tasks && clause.contains("これまでの")) {
                return Some(ExecutionRequest::ResumeAll);
            }
            result = Some(ExecutionRequest::Resume);
        } else if result.is_none() && (["実行", "修正", "追加", "変更", "実装", "削除", "対応", "復旧",
            "直して", "進めて", "動かして", "調べて"].into_iter().any(requests_verb)
            || (clause.rsplit_once("して").is_some_and(|(verb, tail)| {
                request_ending(tail) && !["どう", "説明", "解説", "報告", "回答", "返答", "に関", "に対"]
                    .iter().any(|question| verb.ends_with(question))
            }))
            || matches!(english, "run" | "fix" | "add" | "change" | "update" | "implement")) {
            result = Some(ExecutionRequest::Work);
        }
    }
    result
}

const LAUNCH_FAILURE_PREFIX: &str = "オーケストレーターが停止しました: ";
const RESUME_REASON_MAX_CHARS: usize = 120;

fn is_auth_error(error: &str) -> bool {
    let lower = error.to_lowercase();
    [
        "authentication",
        "unauthorized",
        "not authenticated",
        "login required",
        "invalid api key",
        "invalid_api_key",
        "token expired",
        "expired token",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
        || error.contains("ログインが必要")
}

fn launch_failure_question(error: &str, failover_to: Option<&str>) -> String {
    let mut question = format!("{LAUNCH_FAILURE_PREFIX}{error}");
    if is_auth_error(error) {
        question.push_str("\nエージェントの認証が切れている可能性があります。設定の「エージェント & CLI」で再ログインするか、ワーカーを別のエージェントに切り替えてから「続けて」と送ってください。");
    }
    match failover_to {
        Some(agent) => format!("{question}\n同じ失敗が続いたため、ワーカーを {agent} に切り替えました。「続けて」と送ると {agent} で再開します。"),
        None => question,
    }
}

/// Reduces a stored stop reason to one short line so it can be quoted inside the resume reply.
fn summarize_stop_reason(reason: &str) -> String {
    let line = reason.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let line = line.strip_prefix(LAUNCH_FAILURE_PREFIX).unwrap_or(line);
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.trim_end_matches(['。', '.']);
    if line.chars().count() <= RESUME_REASON_MAX_CHARS {
        return line.into();
    }
    let mut short: String = line.chars().take(RESUME_REASON_MAX_CHARS).collect();
    short.push('…');
    short
}

fn resume_reply(last_error: &str, question: &str, queued: bool) -> String {
    let action = if queued { "先行作業の後に元の計画を再開します。" } else { "元の計画から再開します。" };
    match [last_error, question].into_iter().map(summarize_stop_reason).find(|reason| !reason.is_empty()) {
        Some(reason) => format!("前回は「{reason}」で停止しました。{action}"),
        None => action.into(),
    }
}

fn asks_about_work(message: &str) -> bool {
    let message = message.trim_end_matches(['。', '！', '!']).to_lowercase();
    message.ends_with(['?', '？'])
        || [
            "教えて",
            "教えてください",
            "説明して",
            "説明してください",
            "回答して",
            "回答してください",
            "どこまで進んだ",
            "ですか",
            "ましたか",
        ]
        .iter()
        .any(|ending| message.ends_with(ending))
        || [
            "why ",
            "what ",
            "which ",
            "how did ",
            "how does ",
            "explain ",
        ]
        .iter()
        .any(|prefix| message.starts_with(prefix))
}

fn checked_image_paths(body: &J) -> Result<Vec<String>, String> {
    let paths = parse_image_paths(body);
    for path in &paths {
        if !Path::new(path).is_file() {
            return Err(format!("添付画像が見つかりません: {path}"));
        }
    }
    Ok(paths)
}

fn latest_run_approval_in_records(records: &[OrchestratorRun], session_id: &str) -> Option<String> {
    records
        .iter()
        .rev()
        .find(|run| run.session_id == session_id && !run.approval.trim().is_empty())
        .map(|run| run.approval.trim().to_string())
}

impl OrchestratorStore {
    pub fn parallel_worker_sids_for_session(&self, session_id: &str) -> Vec<String> {
        let inner = lock_or_recover(&self.inner);
        inner
            .records
            .iter()
            .filter(|run| run.session_id == session_id)
            .flat_map(|run| run.parallel_workers.iter().map(|(_, sid, _)| sid.clone()))
            .collect()
    }

    pub(crate) fn latest_run_approval_for_session(&self, session_id: &str) -> Option<String> {
        let inner = lock_or_recover(&self.inner);
        latest_run_approval_in_records(&inner.records, session_id)
    }

    pub fn blocks_direct_turn(&self, session: &str, after: Option<&str>) -> bool {
        let inner = lock_or_recover(&self.inner);
        let runs = &inner.records;
        if let Some(previous) = after.and_then(|id| {
            runs.iter().find(|run| run.session_id == session && run.id == id)
        }) {
            if previous.blocks_session_queue() {
                return true;
            }
        }
        runs.iter().any(|run| run.session_id == session && run.blocks_session_queue())
    }

    pub fn has_active_run_in(&self, session: Option<&str>) -> bool {
        lock_or_recover(&self.inner).records.iter().any(|run| {
            session.is_none_or(|id| id == run.session_id)
                && (run.blocks_session_queue()
                    || run.status == "queued"
                    || run.submissions.iter().any(pending_question))
        })
    }

    pub fn new(repo: &str) -> Self {
        let (records, load_error) = load_from_repo(repo);
        sync_rev_seq(&records);
        Self {
            inner: Mutex::new(OrchestratorInner {
                repo: repo.to_string(),
                records,
                load_error,
                dirty_save: false,
            }),
            tick_lock: Mutex::new(()),
            save_lock: Mutex::new(()),
            status_clock: Mutex::new(metrics::StatusClock::new("orchestrator.status")),
        }
    }

    pub fn switch_repo(&self, new_repo: &str) {
        let _tick_guard = lock_or_recover(&self.tick_lock);
        let _save_guard = lock_or_recover(&self.save_lock);
        let (records, load_error) = load_from_repo(new_repo);
        sync_rev_seq(&records);
        let mut inner = lock_or_recover(&self.inner);
        inner.repo = new_repo.to_string();
        inner.records = records;
        inner.load_error = load_error;
        inner.dirty_save = false;
    }

    fn ready_inner(inner: &OrchestratorInner) -> Result<(), String> {
        if let Some(error) = inner.load_error.as_ref() {
            Err(format!("オーケストレーターを読み込めません: {}", error))
        } else {
            Ok(())
        }
    }

    pub fn ready(&self) -> Result<(), String> {
        Self::ready_inner(&lock_or_recover(&self.inner))
    }

    pub fn has_records(&self) -> bool {
        !lock_or_recover(&self.inner).records.is_empty()
    }

    fn save_payload(inner: &OrchestratorInner) -> Result<(String, String), String> {
        Self::ready_inner(inner)?;
        let payload = J::Array(inner.records.iter().map(OrchestratorRun::json).collect()).to_json_string();
        Ok((inner.repo.clone(), payload))
    }

    fn write_payload(&self, repo: &str, payload: &str) -> Result<(), String> {
        let _save_guard = lock_or_recover(&self.save_lock);
        let path = PathBuf::from(repo).join(".chiasma/orchestrator.json");
        atomic_write_string(&path, payload).map_err(|e| e.to_string())
    }

    fn observe_status_metrics(&self, inner: &OrchestratorInner) {
        lock_or_recover(&self.status_clock)
            .observe_and_emit(inner.records.iter().map(|run| (run.id.as_str(), run.status.as_str())));
    }

    fn save_inner(&self, inner: &OrchestratorInner) -> Result<(), String> {
        self.observe_status_metrics(inner);
        let (repo, payload) = Self::save_payload(inner)?;
        self.write_payload(&repo, &payload)
    }

    pub fn get_json(&self, id_or_session: &str) -> Option<J> {
        lock_or_recover(&self.inner)
            .records
            .iter()
            .find(|r| r.id == id_or_session || r.session_id == id_or_session)
            .map(OrchestratorRun::json)
    }

    pub fn list(&self, state: &DesktopAppState, session_id: Option<&str>) -> Result<J, String> {
        let inner = lock_or_recover(&self.inner);
        Self::ready_inner(&inner)?;
        Ok(J::Array(
            inner
                .records
                .iter()
                .filter(|run| session_id.is_none_or(|id| run.session_id == id))
                .map(|run| {
                    let mut json = run.json();
                    if run.waiting_on_direct_turn(state) {
                        if let J::Object(fields) = &mut json {
                            fields.insert("waiting_on_direct_turn".into(), J::Bool(true));
                        }
                    }
                    json
                })
                .collect(),
        ))
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn create(&self, state: &DesktopAppState, body: &J) -> Result<J, String> {
        let sid = text(body, "session_id");
        let prompt = text(body, "prompt");
        let message = body
            .get("message")
            .and_then(J::as_str)
            .unwrap_or(prompt)
            .trim();
        if sid.is_empty()
            || prompt.trim().is_empty()
            || prompt.len() > 64000
            || message.is_empty()
            || message.len() > 64000
        {
            return Err("オーケストレーターへの指示を入力してください".into());
        }
        let trigger_log_id = text(body, "trigger_log_id");
        let mut inner = lock_or_recover(&self.inner);
        Self::ready_inner(&inner)?;
        if let Some(run) = inner
            .records
            .iter()
            .find(|run| run.session_id == sid && run.has_submission(trigger_log_id))
        {
            return Ok(run.json());
        }
        let image_paths = checked_image_paths(body)?;
        let intent = composer_message(message);
        let separate = starts_separate_task(intent);
        let history = truncate_utf8_bytes(text(body, "conversation_history"), 24_000);
        let latest = inner.records.iter().rposition(|run| run.session_id == sid);
        let execution = execution_request(intent);
        let resume = matches!(execution, Some(ExecutionRequest::Resume | ExecutionRequest::ResumeAll));
        let active = inner.records.iter().rposition(|r| r.session_id == sid && r.blocks_session_queue());
        let resumable = |r: &OrchestratorRun| r.session_id == sid
            && matches!(r.status.as_str(), "paused" | "needs_input") && !r.requires_answer();
        if execution == Some(ExecutionRequest::ResumeAll) && !separate {
            // Change only the explicitly requested session. Decisions requiring a
            // user's answer remain attached to their own plan.
            let indices: Vec<_> = inner.records.iter().enumerate().filter(|(_, r)| resumable(r))
                .map(|(i, _)| i).collect();
            if let Some(index) = indices.first().copied().or(active)
                .or_else(|| inner.records.iter().position(|r| r.session_id == sid && r.status == "queued")).or(latest) {
                let mut original: Vec<_> = indices.iter().map(|&i| (i, inner.records[i].clone())).collect();
                if indices.is_empty() { original.push((index, inner.records[index].clone())); }
                for &i in &indices { inner.records[i].queue_continuation(true); }
                let queued = inner.records.iter().filter(|r| r.session_id == sid && r.status == "queued").count();
                let decisions = inner.records.iter().filter(|r| r.session_id == sid && r.requires_answer()).count();
                let run = &mut inner.records[index];
                let mut reply = format!("再開待ちの計画は{queued}件です。");
                if decisions > 0 { reply.push_str(&format!(" {decisions}件の計画で回答を待っています。")); }
                if !indices.is_empty() || active.is_some() {
                    run.add_answer(message, !trigger_log_id.is_empty());
                    run.image_paths.extend(image_paths);
                    if !history.is_empty() { run.conversation_history = history.into(); }
                }
                if !trigger_log_id.is_empty() {
                    run.submissions.push(obj(vec![("id", s(trigger_log_id)), ("reply", s(&reply))]));
                }
                let json = run.json();
                if let Err(error) = self.save_inner(&inner) {
                    for (i, previous) in original { inner.records[i] = previous; }
                    return Err(error);
                }
                inner.dirty_save = false;
                return Ok(json);
            }
        }
        let requested_pause = if resume { inner.records.iter().rposition(resumable) } else { None };
        let current = requested_pause.or(active)
            .or_else(|| inner.records.iter().rposition(|r| r.session_id == sid && r.status == "needs_input"))
            .or_else(|| inner.records.iter().position(|r| r.session_id == sid && r.status == "queued"));
        let progress_check = execution.is_none() && image_paths.is_empty() && is_progress_question(intent);
        let after_direct_turn = body.get("after_direct_turn") == Some(&J::Bool(true));
        let start_fresh_after_complete = !progress_check
            && !separate
            && current.is_none()
            && latest.is_some_and(|idx| {
                let r = &inner.records[idx];
                let is_discussion_only = r.subtasks.is_empty()
                    && r.activity.is_empty()
                    && r.submissions.first().is_some_and(|e| !text(e, "question").is_empty());
                r.status == "complete"
                    && !is_discussion_only
                    && (after_direct_turn || r.subtasks.is_empty() || r.is_direct_managed())
            });
        if let Some(index) = current
            .or(latest.filter(|_| !start_fresh_after_complete))
            .filter(|_| !separate)
        {
            let progress = progress_check;
            let mut other_plans = String::new();
            if progress {
                for (status, label) in [("paused", "一時停止"), ("queued", "順番待ち"), ("needs_input", "判断待ち")] {
                    let count = inner.records.iter().enumerate().filter(|(i, r)| *i != index && r.session_id == sid && r.status == status).count();
                    if count > 0 { other_plans.push_str(&format!(" 別の計画{count}件が{label}です。")); }
                }
            }
            let run = &mut inner.records[index];
            let previous = run.clone();
            if !progress {
                run.apply_config_overrides(state, body);
                run.updated_at = next_rev();
            }
            let discussion_only = run.status == "complete" && run.subtasks.is_empty()
                && run.activity.is_empty() && run.submissions.first().is_some_and(|e| !text(e, "question").is_empty());
            let progress_question = progress && !discussion_only;
            let question = execution.is_none() && !progress_question && (progress || asks_about_work(intent));
            if !progress_question && !history.is_empty() {
                run.conversation_history = history.into();
            }
            let reply = if progress_question {
                let mut reply = run.progress_reply(run.waiting_on_direct_turn(state));
                reply.push_str(&other_plans);
                reply
            } else if resume && run.requires_answer()
                && matches!(intent.trim_end_matches(['。', '！', '!']).trim(),
                    "再開" | "再開して" | "再開してください" | "続けて" | "続行" | "resume" | "continue") {
                run.question.clone()
            } else if question {
                String::new()
            } else {
                run.image_paths.extend(image_paths.iter().cloned());
                if discussion_only {
                    run.objective = prompt.into();
                    run.status = "planning".into();
                } else {
                    run.add_answer(message, !trigger_log_id.is_empty());
                }
                if run.status == "complete" {
                    run.rounds = 0;
                    run.status = "ready_review".into();
                } else if run.status == "needs_input" || (run.status == "paused" && !run.requires_answer()) || (run.status == "paused" && (execution.is_some() || run.requires_answer())) {
                    if active.is_some_and(|i| i != index) {
                        run.queue_continuation(resume);
                    } else {
                        run.continue_on_request(resume);
                    }
                }
                if resume && matches!(previous.status.as_str(), "paused" | "needs_input") {
                    resume_reply(&previous.last_error, &previous.question, run.status == "queued")
                } else {
                    String::new()
                }
            };
            if !trigger_log_id.is_empty() || question {
                let id = if trigger_log_id.is_empty() {
                    format!("{}-question-{}", run.id, run.submissions.len())
                } else {
                    trigger_log_id.into()
                };
                let mut submission = vec![("id", s(&id)), ("reply", s(&reply))];
                if question {
                    submission.extend([
                        ("question", s(message)),
                        (
                            "image_paths",
                            J::Array(image_paths.iter().map(|path| s(path)).collect()),
                        ),
                    ]);
                }
                run.submissions.push(obj(submission));
            }
            let json = run.json();
            if let Err(error) = self.save_inner(&inner) {
                inner.records[index] = previous;
                return Err(error);
            }
            inner.dirty_save = false;
            return Ok(json);
        }

        let orch_agent = text(body, "orchestrator_agent");
        let orch_model = text(body, "orchestrator_model");
        let overrides =
            SubagentOverrides::read(body, "worker_agent", "worker_model", "worker_effort");
        overrides.validate()?;
        let child = state.resolve_subagent(&overrides, orch_agent);
        let worker_agent = child.agent.as_str();
        if !matches!(orch_agent, "codex" | "claude_code" | "antigravity")
            || !matches!(worker_agent, "codex" | "claude_code" | "antigravity")
        {
            return Err("Codex / Claude Code / Antigravity のいずれかを選択してください".into());
        }
        {
            let tc = lock_or_recover(&state.toolchains);
            if !tc.iter().any(|t| t.id == orch_agent && t.available) {
                return Err(format!(
                    "オーケストレーターCLI ({}) が見つかりません",
                    orch_agent
                ));
            }
            if !tc.iter().any(|t| t.id == worker_agent && t.available) {
                return Err(format!(
                    "サブエージェントCLI ({}) が見つかりません",
                    worker_agent
                ));
            }
        }
        let manager = state.current_worktree_mgr();
        let worker = state.runner.snapshot(sid);
        let worker_cwd = worker.as_ref().and_then(|snapshot| {
            snapshot.events.iter().rev().find_map(|ev| match ev {
                StructuredSessionEvent::SystemInit { cwd, .. } if !cwd.is_empty() => {
                    Some(cwd.as_str())
                }
                _ => None,
            })
        });
        let existing = [
            worker_cwd,
            Some(text(body, "worktree_path")),
            latest.map(|index| inner.records[index].cwd.as_str()),
        ]
        .into_iter()
        .flatten()
        .filter(|path| !path.is_empty())
        .find_map(|path| {
            manager.inspect_worktree_by_branch_or_path(path).filter(|worktree| {
                worker.is_some() || latest.is_some() || !history.is_empty()
                    || fs::canonicalize(&worktree.path).ok()
                        != fs::canonicalize(manager.repo_root()).ok()
            })
        });
        let wait_for_direct_turn = !separate
            && worker
                .as_ref()
                .is_some_and(|snapshot| snapshot.origin == SessionOrigin::Direct);
        let queued = inner.records.iter().any(|run| {
            run.session_id == sid && (run.blocks_session_queue() || run.status == "queued")
        });
        let wt = if let Some(existing) = existing {
            existing
        } else if text(body, "worktree_mode") == "current_branch" || !manager.is_git_work_tree() {
            let (_, _, detected_branch) = manager.detect_git_metadata();
            let base_branch = text(body, "base_branch");
            let branch = if !detected_branch.is_empty() && detected_branch != "HEAD" {
                detected_branch
            } else if !base_branch.is_empty() {
                base_branch.to_string()
            } else {
                "main".to_string()
            };
            agent_kanban_core::models::WorktreeInfo {
                branch: branch.clone(),
                base_branch: if base_branch.is_empty() { branch } else { base_branch.to_string() },
                path: state.current_repo_path(),
                additions: 0,
                deletions: 0,
                modified_files: Vec::new(),
                file_stats: Vec::new(),
                is_clean: true,
            }
        } else {
            let issue_number = body.get("issue_number").and_then(J::as_u64).filter(|&n| n > 0);
            let spec = manager.compute_worktree_spec_with_issue(
                sid,
                text(body, "title"),
                text(body, "base_branch"),
                issue_number,
            );
            let created = manager
                .ensure_worktree(&spec)
                .map_err(|e| format!("Worktreeを準備できません: {:?}", e))?;
            let dep_strategy = {
                let raw = text(body, "worktree_dep_strategy");
                if raw.trim().is_empty() { "auto" } else { raw.trim() }
            };
            DesktopAppState::provision_worktree_skills_and_deps(
                Path::new(&inner.repo),
                Path::new(&created.path),
                &manager,
                dep_strategy,
            );
            created
        };

        let seq = ORCH_RUN_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("orch-{}-{}-{}", now(), seq, sid);
        // A question about the preceding direct turn can use the read-only question lane
        // before this conversation has its first orchestration plan.
        let discussion_only = execution.is_none() && !separate && (wait_for_direct_turn || !history.is_empty())
            && (is_progress_question(intent) || asks_about_work(intent));
        let mut submissions = Vec::new();
        if discussion_only {
            let question_id = if trigger_log_id.is_empty() { format!("{id}-question-0") } else { trigger_log_id.into() };
            submissions.push(obj(vec![
                ("id", s(&question_id)), ("question", s(message)), ("reply", s("")),
                ("image_paths", J::Array(image_paths.iter().map(|path| s(path)).collect())),
            ]));
        }
        let latest_run_approval = latest_run_approval_in_records(&inner.records, sid);
        let resolved_approval = state.resolve_effective_approval_mode(
            Some(text(body, "approval_mode")),
            Some(sid),
            Some(&wt.path),
            latest_run_approval.as_deref(),
        );
        let run = OrchestratorRun {
            id,
            session_id: sid.into(),
            trigger_log_id: trigger_log_id.into(),
            title: text(body, "title").into(),
            objective: prompt.into(),
            repo: inner.repo.clone(),
            cwd: wt.path,
            branch: wt.branch,
            orchestrator_agent: orch_agent.into(),
            orchestrator_model: bound_planner_model(orch_model),
            worker_agent: worker_agent.into(),
            worker_model: child.model,
            approval: resolved_approval,
            status: if discussion_only { "complete" } else if queued { "queued" } else { "planning" }.into(),
            paused_status: String::new(),
            plan_summary: String::new(),
            subtasks: Vec::new(),
            active_subtask_idx: 0,
            review_summary: String::new(),
            question: String::new(),
            answer: String::new(),
            last_answer_start: None,
            last_error: String::new(),
            requires_user_decision: false,
            rounds: 0,
            worker_pid: 0,
            started_at: 0,
            updated_at: next_rev(),
            managed_by: "orchestrator".into(),
            harness_mode: {
                let raw = text(body, "harness_mode");
                if raw.is_empty() {
                    "native_first".into()
                } else {
                    raw.into()
                }
            },
            limit_policy: {
                let raw = text(body, "limit_policy");
                if raw.is_empty() { "manual".into() } else { raw.into() }
            },
            verifier_agent: {
                let raw = text(body, "verifier_agent");
                if matches!(raw, "codex" | "claude_code" | "antigravity") {
                    raw.into()
                } else {
                    String::new()
                }
            },
            verifier_model: bound_planner_model(text(body, "verifier_model")),
            verification_gate_summary: String::new(),
            verification_gate_fingerprint: String::new(),
            review_baseline_head: String::new(),
            skip_review_on_pass: body.get("skip_review_on_pass").and_then(J::as_bool).unwrap_or(true),
            skip_plan_when_simple: body.get("skip_plan_when_simple").and_then(J::as_bool).unwrap_or(true),
            plan_replaced_during_worker: false,
            manual_review_requested: false,
            image_paths: if discussion_only { Vec::new() } else { image_paths },
            activity: Vec::new(),
            submissions,
            conversation_history: if separate {
                String::new()
            } else {
                history.into()
            },
            wait_for_direct_turn,
            parallel_workers: Vec::new(),
            parallel_worktrees: std::collections::HashMap::new(),
            recorded_spine_status: String::new(),
            last_failure_prefix: String::new(),
            consecutive_same_failures: 0,
            pending_separate_sessions: Vec::new(),
            proposed_session_titles: Vec::new(),
        };
        let json = run.json();
        inner.records.push(run);
        while inner.records.len() > MAX_STORED_RUNS {
            if let Some(old_idx) = inner.records.iter().position(|r| r.status == "complete") {
                inner.records.remove(old_idx);
            } else {
                break;
            }
        }
        if let Err(err) = self.save_inner(&inner) {
            inner.records.pop();
            return Err(err);
        }
        inner.dirty_save = false;
        drop(inner);
        state.notify_tick();
        Ok(json)
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn action(&self, state: &DesktopAppState, body: &J) -> Result<J, String> {
        let mut sids_to_kill = Vec::new();
        let mut stopped_pw = Vec::new();
        let json = {
            let mut inner = lock_or_recover(&self.inner);
            Self::ready_inner(&inner)?;
            let index = inner
                .records
                .iter()
                .position(|run| run.id == text(body, "id"))
                .ok_or("オーケストレーター実行が見つかりません")?;
            let action = text(body, "action");
            let answer = text(body, "answer").trim();
            let run = &inner.records[index];
            if matches!(action, "resume" | "review")
                && run.status == "complete"
                && inner.records[index + 1..]
                    .iter()
                    .any(|later| later.session_id == run.session_id && later.status != "queued")
            {
                return Err("この会話には新しいオーケストレーター実行があります".into());
            }
            let sibling_active = inner.records.iter().enumerate().any(|(i, other)| {
                i != index && other.session_id == run.session_id && other.blocks_session_queue()
            });
            let run = &mut inner.records[index];
            if action == "resume" && (run.status == "queued"
                || (answer.is_empty() && !matches!(run.status.as_str(), "paused" | "needs_input" | "complete"))) {
                return Ok(run.json());
            }
            if run.status == "queued" && action != "pause" {
                return Err("先行する作業の完了を待っています".into());
            }
            if run.requires_answer() && action == "resume" && answer.is_empty() {
                return Err("判断や補足を入力してください".into());
            }
            let previous = run.clone();
            match action {
                "pause" if run.status == "complete" => return Ok(run.json()),
                "pause" => {
                    state.verification_coordinator.invalidate_gate(&run.repo, &run.id);
                    stopped_pw = run.interrupt_live_work(state, &mut sids_to_kill);
                }
                "resume" | "review" | "switch_model" => {
                    if action == "review" {
                        run.manual_review_requested = true;
                    }
                    run.add_answer(answer, false);
                    run.apply_config_overrides(state, body);
                    run.updated_at = next_rev();
                    let force_switch = action == "switch_model"
                        || (action == "resume"
                            && (!text(body, "worker_agent").is_empty()
                                || !text(body, "worker_model").is_empty()
                                || !text(body, "orchestrator_agent").is_empty()
                                || !text(body, "orchestrator_model").is_empty()
                                || !text(body, "verifier_agent").is_empty()
                                || !text(body, "model_spec").is_empty()));
                    if !matches!(
                        run.status.as_str(),
                        "planning_active" | "executing_subtask" | "reviewing"
                    ) && (!(run.status == "complete"
                        && action == "resume"
                        && run.answer == previous.answer)
                        || force_switch)
                    {
                        let accept_proposal = answer.is_empty()
                            || matches!(execution_request(answer), Some(ExecutionRequest::Resume | ExecutionRequest::ResumeAll));
                        if sibling_active {
                            run.queue_continuation(accept_proposal);
                        } else {
                            run.continue_on_request(accept_proposal);
                        }
                    }
                }
                "handoff" => {
                    run.managed_by = "orchestrator".into();
                    run.apply_config_overrides(state, body);
                    run.updated_at = next_rev();
                    for task in &mut run.subtasks {
                        if task.status == "running" {
                            task.status = "pending".into();
                        }
                    }
                    run.worker_pid = 0;
                    run.question.clear();
                    run.last_error.clear();
                    run.requires_user_decision = false;
                    let next_status = if run.subtasks.is_empty() {
                        "planning"
                    } else if run.subtasks.iter().any(|t| t.status == "pending") {
                        "ready_subtask"
                    } else {
                        "ready_review"
                    };
                    if sibling_active {
                        run.paused_status = next_status.into();
                        run.status = "queued".into();
                    } else {
                        run.status = next_status.into();
                    }
                }
                _ => return Err("オーケストレーター操作が不正です".into()),
            }
            let json = run.json();
            if let Err(error) = self.save_inner(&inner) {
                inner.records[index] = previous;
                return Err(error);
            }
            inner.dirty_save = false;
            json
        };
        if !sids_to_kill.is_empty() {
            for kill_sid in &sids_to_kill {
                let _ = state.stop_session(kill_sid);
            }
            if !stopped_pw.is_empty() {
                let mut inner = lock_or_recover(&self.inner);
                let mut updated = false;
                for run in inner.records.iter_mut() {
                    updated |= run.reconcile_parallel_worktrees_for_stopped(state, &stopped_pw);
                }
                if updated && self.save_inner(&inner).is_ok() {
                    inner.dirty_save = false;
                }
            }
        }
        state.notify_tick();
        Ok(json)
    }

    pub fn stop_session(&self, state: &DesktopAppState, sid: &str) {
        let mut sids_to_kill = Vec::new();
        let mut stopped_pw = Vec::new();
        {
            let mut inner = lock_or_recover(&self.inner);
            for run in inner.records.iter_mut().filter(|run| run.session_id == sid) {
                state.verification_coordinator.invalidate_gate(&run.repo, &run.id);
                if run.submissions.iter().any(pending_question) {
                    sids_to_kill.push(run.question_sid());
                    for entry in run.submissions.iter_mut().filter(|entry| pending_question(entry)) {
                        if let J::Object(fields) = entry {
                            fields.insert("reply".into(), s("回答を停止しました。"));
                        }
                    }
                }
                if run.status == "complete" {
                    continue;
                }
                stopped_pw.extend(run.interrupt_live_work(state, &mut sids_to_kill));
            }
            if self.save_inner(&inner).is_ok() {
                inner.dirty_save = false;
            }
        }
        for kill_sid in &sids_to_kill {
            let _ = state.stop_session(kill_sid);
        }
        let _ = state.stop_session(sid);
        if !stopped_pw.is_empty() {
            let mut inner = lock_or_recover(&self.inner);
            let mut updated = false;
            for run in inner.records.iter_mut().filter(|run| run.session_id == sid) {
                updated |= run.reconcile_parallel_worktrees_for_stopped(state, &stopped_pw);
            }
            if updated && self.save_inner(&inner).is_ok() {
                inner.dirty_save = false;
            }
        }
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn tick(&self, state: &DesktopAppState) {
        let _tick_guard = lock_or_recover(&self.tick_lock);
        let (repo_snapshot, orphan_checks, mut changed) = {
            let mut inner = lock_or_recover(&self.inner);
            if Self::ready_inner(&inner).is_err() {
                return;
            }
            let mut changed = inner.dirty_save;
            let mut orphan_checks = Vec::new();
            let mut busy_sessions: std::collections::HashSet<_> = inner
                .records
                .iter()
                .filter(|run| run.blocks_session_queue())
                .map(|run| run.session_id.clone())
                .collect();
            for run in inner.records.iter_mut() {
                if run.is_direct_managed() {
                    continue;
                }
                changed |= check_question_status(state, run);
                changed |= run.capture_activity(state);
                if run.status == "queued" {
                    if !busy_sessions.insert(run.session_id.clone()) {
                        continue;
                    }
                    // A queued run may already have a saved plan and completed workers.
                    run.resume();
                    changed = true;
                }
                if run.status == "paused" && run.paused_status == "executing_subtask" {
                    changed |= run.recover_finished_subtask();
                }
                if matches!(run.status.as_str(), "paused" | "complete" | "needs_input") {
                    continue;
                }
                match run.status.as_str() {
                    "planning_active" | "reviewing" => {
                        let phase = if run.status == "planning_active" { "plan" } else { "review" };
                        let sid = run.planner_sid();
                        let last_pid = run.activity.last().filter(|a| a.phase == phase).map(|a| u64::from(a.pid));
                        if state.runner.snapshot(&sid).filter(|s| {
                            s.origin == SessionOrigin::Managed && last_pid.is_none_or(|p| Some(p as u32) == s.pid)
                        }).is_none() {
                            if let Some(pid) = last_pid {
                                orphan_checks.push((run.id.clone(), pid, run.started_at));
                            }
                        }
                    }
                    "executing_subtask"
                        if run.worker_pid > 0
                            && state
                                .runner
                                .snapshot(&run.session_id)
                                .filter(|snap| {
                                    snap.origin == SessionOrigin::OrchestratorWorker
                                        && snap.pid.map(u64::from) == Some(run.worker_pid)
                                })
                                .is_none() =>
                    {
                        orphan_checks.push((run.id.clone(), run.worker_pid, run.started_at));
                    }
                    _ => {}
                }
            }
            (inner.repo.clone(), orphan_checks, changed)
        };

        let mut orphan_results = std::collections::HashMap::new();
        for (run_id, pid, started_at) in orphan_checks {
            orphan_results.insert(run_id, process_alive_since(pid, started_at));
        }

        let profile_snapshot = lock_or_recover(&state.harness_profile).clone();
        let has_scripts = profile_snapshot
            .get_component(&agent_kanban_core::harness2::HarnessComponentKind::Scripts)
            .is_some_and(|c| !c.content.trim().is_empty());

        // Validate finished background gates, saved gate fingerprints, baseline HEADs, and review
        // diff sizes OUTSIDE self.inner lock so heavy git/hashing checks never block other runs,
        // GoalStore, or UI requests.
        let mut ready_gate_checks: Vec<(String, String, String)> = Vec::new();
        let mut baseline_checks: Vec<(String, String)> = Vec::new();
        let mut review_diff_checks: Vec<(String, String, String)> = Vec::new();
        let mut run_cwds: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        {
            let inner = lock_or_recover(&self.inner);
            if inner.repo != repo_snapshot {
                return;
            }
            for run in &inner.records {
                run_cwds.insert(run.id.clone(), run.cwd.clone());
                if !run.is_direct_managed()
                    && !matches!(run.status.as_str(), "paused" | "complete" | "needs_input" | "queued")
                    && run.review_baseline_head.is_empty()
                    && !run.activity.iter().any(|a| a.is_worker())
                    && Path::new(&run.cwd).join(".git").exists()
                {
                    baseline_checks.push((run.id.clone(), run.cwd.clone()));
                }
                if has_scripts
                    && !run.is_direct_managed()
                    && run.status == "ready_review"
                    && !run.verification_gate_summary.is_empty()
                    && run
                        .subtasks
                        .iter()
                        .any(|t| t.role == "implementer" && t.status == "completed")
                    && Path::new(&run.cwd).join(".git").exists()
                {
                    ready_gate_checks.push((
                        run.id.clone(),
                        run.cwd.clone(),
                        run.verification_gate_fingerprint.clone(),
                    ));
                }
                if has_scripts
                    && !run.is_direct_managed()
                    && run.status == "ready_review"
                    && run.skip_review_on_pass
                    && !run.manual_review_requested
                    && !run.review_baseline_head.is_empty()
                {
                    review_diff_checks.push((
                        run.id.clone(),
                        run.cwd.clone(),
                        run.review_baseline_head.clone(),
                    ));
                }
            }
        }
        let mut baseline_heads: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for (run_id, cwd) in baseline_checks {
            if let Some(head) = resolve_git_head(&cwd) {
                baseline_heads.insert(run_id, head);
            }
        }
        let mut invalidated_saved_gates: Vec<String> = Vec::new();
        let mut fp_verified_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (run_id, cwd, saved_fp) in ready_gate_checks {
            if saved_fp.is_empty() {
                invalidated_saved_gates.push(run_id);
                continue;
            }
            let current_fp = crate::verification::compute_input_key(
                &repo_snapshot,
                &cwd,
                &profile_snapshot,
                "full",
            )
            .map(|k| k.fingerprint_string());
            if current_fp.as_deref() == Some(saved_fp.as_str()) {
                fp_verified_ids.insert(run_id);
            } else {
                invalidated_saved_gates.push(run_id);
            }
        }
        let finished_gates = state.verification_coordinator.peek_finished_gates(&repo_snapshot);
        let mut validated_gates: Vec<(String, u64, String, String)> = Vec::new();
        let mut stale_finished_gates: Vec<(String, u64)> = Vec::new();
        let mut unavailable_stops: Vec<String> = Vec::new();
        for (run_id, gen, outcome, res) in finished_gates {
            let current_gen = state.verification_coordinator.gate_generation(&repo_snapshot, &run_id);
            if gen != current_gen {
                stale_finished_gates.push((run_id, gen));
                continue;
            }
            let Some(cwd) = run_cwds.get(&run_id) else {
                stale_finished_gates.push((run_id, gen));
                continue;
            };
            match outcome {
                crate::verification::GateKeyOutcome::Verified(gk) => {
                    state.verification_coordinator.reset_unavailable_attempts(&repo_snapshot, &run_id);
                    let current_key = crate::verification::compute_input_key(
                        &repo_snapshot,
                        cwd,
                        &profile_snapshot,
                        "full",
                    );
                    if current_key.as_ref() == Some(&gk) {
                        fp_verified_ids.insert(run_id.clone());
                        validated_gates.push((
                            run_id,
                            gen,
                            format_verification_gate_summary(&res),
                            gk.fingerprint_string(),
                        ));
                    } else {
                        stale_finished_gates.push((run_id, gen));
                    }
                }
                crate::verification::GateKeyOutcome::ChangedDuringRun => {
                    state.verification_coordinator.reset_unavailable_attempts(&repo_snapshot, &run_id);
                    stale_finished_gates.push((run_id, gen));
                }
                crate::verification::GateKeyOutcome::FingerprintUnavailable => {
                    let attempts = state
                        .verification_coordinator
                        .record_unavailable_attempt(&repo_snapshot, &run_id);
                    if attempts >= 2 {
                        unavailable_stops.push(run_id.clone());
                    }
                    stale_finished_gates.push((run_id, gen));
                }
            }
        }
        let mut review_diff_stats: std::collections::HashMap<String, (usize, u32)> =
            std::collections::HashMap::new();
        for (run_id, cwd, baseline_head) in review_diff_checks {
            if !fp_verified_ids.contains(&run_id) {
                continue;
            }
            if let Some(stats) = measure_run_diff_against_baseline(&cwd, &baseline_head) {
                review_diff_stats.insert(run_id, stats);
            }
        }
        let review_skip_precheck = ReviewSkipPrecheck {
            fp_verified_ids,
            diff_stats: review_diff_stats,
        };

        let (question_launches, run_launches, separate_proposals, wake_next_tick) = {
            let mut inner = lock_or_recover(&self.inner);
            if inner.repo != repo_snapshot {
                return;
            }
            for (run_id, head) in baseline_heads {
                if let Some(run) = inner.records.iter_mut().find(|r| r.id == run_id) {
                    if run.review_baseline_head.is_empty() && !run.activity.iter().any(|a| a.is_worker()) {
                        run.review_baseline_head = head;
                    }
                }
            }
            for run_id in invalidated_saved_gates {
                if let Some(run) = inner.records.iter_mut().find(|r| r.id == run_id) {
                    if matches!(
                        run.status.as_str(),
                        "ready_review" | "ready_subtask" | "executing_subtask"
                    ) {
                        run.verification_gate_summary.clear();
                        run.verification_gate_fingerprint.clear();
                        state.verification_coordinator.invalidate_gate(&repo_snapshot, &run.id);
                        changed = true;
                    }
                }
            }
            for (run_id, gen) in stale_finished_gates {
                state.verification_coordinator.consume_finished_gate(&repo_snapshot, &run_id, gen);
            }
            for run_id in unavailable_stops {
                if let Some(run) = inner.records.iter_mut().find(|r| r.id == run_id) {
                    if !matches!(run.status.as_str(), "paused" | "complete" | "needs_input") {
                        let msg = "検証対象の入力指紋を継続的に取得できないため検証を確定できません（巨大ファイルやアクセス不能なファイルを確認してください）。".to_string();
                        run.last_error = msg.clone();
                        run.question = msg;
                        run.requires_user_decision = true;
                        run.status = "needs_input".into();
                        run.updated_at = next_rev();
                        state.verification_coordinator.invalidate_gate(&repo_snapshot, &run.id);
                        changed = true;
                    }
                }
            }
            for (run_id, gen, summary, fp) in validated_gates {
                state.verification_coordinator.consume_finished_gate(&repo_snapshot, &run_id, gen);
                if let Some(run) = inner.records.iter_mut().find(|r| r.id == run_id) {
                    let current_gen = state.verification_coordinator.gate_generation(&repo_snapshot, &run.id);
                    if gen == current_gen
                        && !matches!(run.status.as_str(), "paused" | "complete" | "needs_input")
                        && run.verification_gate_summary.is_empty()
                        && no_running_write_tasks(run)
                    {
                        run.verification_gate_summary = summary;
                        run.verification_gate_fingerprint = fp;
                        run.updated_at = next_rev();
                        changed = true;
                    }
                }
            }
            let mut q_launches = Vec::new();
            let mut r_launches = Vec::new();
            let mut separate = Vec::new();
            let mut wake_next = false;
            for run in inner.records.iter_mut() {
                if run.is_direct_managed() {
                    continue;
                }
                if let Some(q_plan) = prepare_question_launch(state, run) {
                    q_launches.push(q_plan);
                }
                if matches!(run.status.as_str(), "paused" | "complete" | "needs_input") {
                    continue;
                }
                let orphan_alive = orphan_results.get(&run.id).copied().unwrap_or(false);
                let before = run.status.clone();
                match advance_or_plan_with_precheck(state, run, orphan_alive, Some(&review_skip_precheck)) {
                    Ok(plans) => {
                        let launched_now = !plans.is_empty();
                        r_launches.extend(plans);
                        if !launched_now
                            && before != run.status
                            && matches!(run.status.as_str(), "planning" | "ready_subtask" | "ready_review")
                        {
                            wake_next = true;
                        }
                    }
                    Err(err) => {
                        run.record_failure_for_antithrash(&err);
                        let previous_worker = run.worker_agent.clone();
                        if run.consecutive_same_failures >= 2 && run.limit_policy == "auto_failover" {
                            if let Some(fb) = state.get_toolchains().into_iter().find(|t| {
                                t.available
                                    && matches!(t.id.as_str(), "claude_code" | "codex" | "antigravity")
                                    && t.id != run.worker_agent
                                    && state.is_model_in_cooldown(&t.id, "").is_none()
                            }) {
                                run.worker_agent = fb.id;
                                run.worker_model.clear();
                            }
                        }
                        let failover_to = (run.worker_agent != previous_worker).then(|| run.worker_agent.clone());
                        run.stop_on_launch_failure(&err, failover_to.as_deref());
                    }
                }
                changed |= before != run.status;
                if before != run.status {
                    run.updated_at = next_rev();
                }
                if !run.pending_separate_sessions.is_empty() {
                    let entries = std::mem::take(&mut run.pending_separate_sessions);
                    separate.push((run.id.clone(), run.session_id.clone(), entries));
                }
            }
            if has_scripts {
                for run in inner.records.iter() {
                    if matches!(run.status.as_str(), "paused" | "complete" | "needs_input")
                        || !needs_verification_gate(state, run)
                    {
                        continue;
                    }
                    let ready_for_gate = matches!(
                        run.status.as_str(),
                        "ready_review" | "ready_subtask" | "executing_subtask"
                    ) && no_active_write_tasks(run);
                    if !ready_for_gate {
                        continue;
                    }
                    let gen = state.verification_coordinator.gate_generation(&repo_snapshot, &run.id);
                    if state.verification_coordinator.has_running_gate(&repo_snapshot, &run.id, gen) {
                        continue;
                    }
                    let mgr = state.worktree_mgr_for_repo(Some(&repo_snapshot));
                    let mut bg_profile = profile_snapshot.clone();
                    let sess_id = run.session_id.clone();
                    let title = run.title.clone();
                    let branch = run.branch.clone();
                    let cwd = run.cwd.clone();
                    state.verification_coordinator.schedule_gate_async(
                        &repo_snapshot,
                        &run.id,
                        gen,
                        &profile_snapshot,
                        &run.cwd,
                        &run.session_id,
                        &run.branch,
                        std::sync::Arc::clone(&state.tick_wakeup),
                        move || {
                            let ts = agent_kanban_core::now_iso8601_utc();
                            agent_kanban_core::harness2::Harness2Engine::verify_worktree_with_harness(
                                &mut bg_profile,
                                &sess_id,
                                &title,
                                &branch,
                                &cwd,
                                &mgr,
                                &ts,
                            )
                        },
                    );
                }
            }
            (q_launches, r_launches, separate, wake_next)
        };
        // Recorded outside the store lock: recording reads and patches the workspace state.
        for (run_id, session_id, entries) in &separate_proposals {
            state.record_orchestrator_proposals(run_id, session_id, entries);
        }

        let mut q_outcomes = Vec::with_capacity(question_launches.len());
        for q_plan in question_launches {
            if state.current_repo_path() != repo_snapshot {
                break;
            }
            let res = launch_agent_turn(
                state,
                &q_plan.agent,
                &q_plan.model,
                &q_plan.cwd,
                &q_plan.sid,
                &q_plan.prompt,
                LaunchApproval { mode: "plan_only", unattended: q_plan.unattended },
                None,
                &q_plan.image_paths,
                None,
                SessionOrigin::Managed,
                None,
            );
            q_outcomes.push((q_plan, res));
        }

        let mut r_outcomes = Vec::with_capacity(run_launches.len());
        for mut plan in run_launches {
            if state.current_repo_path() != repo_snapshot {
                break;
            }
            let spine_sync = if matches!(
                plan.kind,
                OrchLaunchKind::Planner
                    | OrchLaunchKind::Worker { .. }
                    | OrchLaunchKind::ParallelWorker { .. }
            ) {
                // Two-phase replacement for consume_spine_delta_capsule: commit only after spawn succeeds.
                let is_resume_turn = plan.resume_id.is_some() || plan.resident_prompt.is_some();
                let (capsule, spine_seq, spine_rev) = state.peek_spine_delta_capsule(
                    &plan.session_id,
                    &plan.agent,
                    is_resume_turn,
                    &plan.cwd,
                );
                if !capsule.is_empty() {
                    plan.prompt = format!("{capsule}\n\n{}", plan.prompt);
                }
                Some((plan.session_id.clone(), plan.agent.clone(), spine_seq, spine_rev))
            } else {
                None
            };
            let resident_codex = matches!(
                plan.kind,
                OrchLaunchKind::Planner | OrchLaunchKind::Reviewer { .. }
            );
            let res = launch_agent_turn_with_harness(
                state,
                &plan.agent,
                &plan.model,
                &plan.cwd,
                &plan.sid,
                &plan.prompt,
                LaunchApproval { mode: &plan.approval, unattended: plan.unattended },
                plan.resume_id.clone(),
                &plan.image_paths,
                plan.subagent_model.as_deref(),
                plan.origin,
                plan.resident_prompt.as_ref().map(|(pid, p)| (*pid, p.as_str())),
                plan.harness_mode,
                plan.chiasma_mcp_only,
                resident_codex,
            );
            if res.is_ok() {
                if let Some((sess_id, agent_slug, spine_seq, spine_rev)) = spine_sync {
                    state.commit_spine_provider_sync(&sess_id, &agent_slug, spine_seq, spine_rev);
                }
            }
            r_outcomes.push((plan, res));
        }

        let save_target = {
            let mut inner = lock_or_recover(&self.inner);
            if inner.repo != repo_snapshot {
                drop(inner);
                for (q, res) in q_outcomes {
                    if res.is_ok() {
                        let _ = state.stop_session(&q.sid);
                    }
                }
                for (p, res) in r_outcomes {
                    if res.is_ok() {
                        let _ = state.stop_session(&p.sid);
                    }
                }
                return;
            }
            let mut stale_sids = Vec::new();
            let mut stale_pw: Vec<(usize, String, u64, bool)> = Vec::new();
            for (q_plan, res) in q_outcomes {
                let Some(run) = inner.records.iter_mut().find(|r| r.id == q_plan.run_id) else {
                    if res.is_ok() {
                        stale_sids.push(q_plan.sid);
                    }
                    continue;
                };
                let Some(entry) = run.submissions.get_mut(q_plan.submission_idx) else {
                    if res.is_ok() {
                        stale_sids.push(q_plan.sid);
                    }
                    continue;
                };
                if !pending_question(entry) || number(entry, "pid") != 0 {
                    if res.is_ok() {
                        stale_sids.push(q_plan.sid);
                    }
                    continue;
                }
                changed = true;
                if let J::Object(fields) = entry {
                    match res {
                        Ok(pid) => {
                            fields.insert("pid".into(), n(pid as u64));
                            fields.insert("started_at".into(), n(now()));
                        }
                        Err(error) => {
                            fields.insert("reply".into(), s(&format!("質問への回答エラー: {error}")));
                        }
                    }
                }
            }
            for (plan, res) in r_outcomes {
                let Some(run) = inner.records.iter_mut().find(|r| r.id == plan.run_id) else {
                    if let OrchLaunchKind::ParallelWorker { isolated_wt: Some(info), .. } = plan.kind {
                        if !worktree_has_unintegrated_changes(&info.repo, &info) {
                            cleanup_parallel_worktree(state, &info);
                        }
                    }
                    if res.is_ok() {
                        stale_sids.push(plan.sid);
                    }
                    continue;
                };
                if run.status != plan.expected_status || run.answer.len() != plan.answer_len {
                    if let OrchLaunchKind::ParallelWorker { task_idx, isolated_wt: Some(info) } = plan.kind {
                        run.parallel_worktrees.insert(plan.sid.clone(), info);
                        stale_pw.push((task_idx, plan.sid.clone(), res.as_ref().ok().copied().map_or(0, u64::from), res.is_ok()));
                        changed = true;
                    }
                    stale_sids.push(plan.sid);
                    continue;
                }
                match (plan.kind, res) {
                    (OrchLaunchKind::Planner, Ok(pid)) => {
                        changed = true;
                        run.start_activity("plan", String::new(), pid, Vec::new());
                        if let Some(last) = run.activity.last_mut() {
                            last.model = plan.model;
                        }
                        run.status = "planning_active".into();
                        run.started_at = now();
                    }
                    (OrchLaunchKind::Worker { task_idx }, Ok(pid)) => {
                        changed = true;
                        let task_id = run.subtasks[task_idx].id.clone();
                        if is_write_task(&run.subtasks[task_idx]) {
                            run.verification_gate_summary.clear();
                            run.verification_gate_fingerprint.clear();
                            state.verification_coordinator.invalidate_gate(&repo_snapshot, &run.id);
                        }
                        run.start_activity("worker", task_id, pid, Vec::new());
                        run.subtasks[task_idx].status = "running".into();
                        run.active_subtask_idx = task_idx;
                        run.worker_pid = pid as u64;
                        run.started_at = now();
                        run.status = "executing_subtask".into();
                    }
                    (OrchLaunchKind::ParallelWorker { task_idx, isolated_wt }, Ok(pid)) => {
                        changed = true;
                        let task_id = run.subtasks[task_idx].id.clone();
                        if is_write_task(&run.subtasks[task_idx]) {
                            run.verification_gate_summary.clear();
                            run.verification_gate_fingerprint.clear();
                            state.verification_coordinator.invalidate_gate(&repo_snapshot, &run.id);
                        }
                        if let Some(info) = isolated_wt {
                            run.parallel_worktrees.insert(plan.sid.clone(), info);
                        }
                        run.start_activity("worker", task_id, pid, Vec::new());
                        run.subtasks[task_idx].status = "running".into();
                        run.parallel_workers.push((task_idx, plan.sid.clone(), pid as u64));
                        run.started_at = now();
                    }
                    (OrchLaunchKind::Worker { .. }, Err(error))
                        if error == agent_kanban_core::runner::SESSION_BUSY => {}
                    (OrchLaunchKind::ParallelWorker { isolated_wt, .. }, Err(error))
                        if error == agent_kanban_core::runner::SESSION_BUSY => {
                        if let Some(info) = isolated_wt {
                            cleanup_parallel_worktree(state, &info);
                        }
                    }
                    (OrchLaunchKind::Reviewer { reported_tasks }, Ok(pid)) => {
                        changed = true;
                        run.manual_review_requested = false;
                        run.start_activity("review", String::new(), pid, reported_tasks);
                        if let Some(last) = run.activity.last_mut() {
                            last.model = plan.model;
                        }
                        run.status = "reviewing".into();
                        run.started_at = now();
                    }
                    (OrchLaunchKind::ParallelWorker { isolated_wt, .. }, Err(err)) => {
                        if let Some(info) = isolated_wt {
                            if worktree_has_unintegrated_changes(&run.cwd, &info) {
                                run.parallel_worktrees.insert(plan.sid.clone(), info);
                            } else {
                                cleanup_parallel_worktree(state, &info);
                            }
                        }
                        // If sibling parallel workers already launched in this tick, stop them cleanly
                        // so no orphaned workers keep running while the run is stopped in needs_input.
                        stale_pw.extend(run.interrupt_parallel_workers(state, &mut stale_sids));
                        changed = true;
                        run.stop_on_launch_failure(&err, None);
                    }
                    (_, Err(err)) => {
                        changed = true;
                        run.stop_on_launch_failure(&err, None);
                    }
                }
            }
            if !stale_sids.is_empty() {
                drop(inner);
                for sid in &stale_sids {
                    let _ = state.stop_session(sid);
                }
                inner = lock_or_recover(&self.inner);
                if !stale_pw.is_empty() {
                    for run in inner.records.iter_mut() {
                        changed |= run.reconcile_parallel_worktrees_for_stopped(state, &stale_pw);
                    }
                }
            }
            let mut pending_spine_digests = Vec::new();
            let mut finished_planner_sids = Vec::new();
            for run in inner.records.iter_mut() {
                if matches!(run.status.as_str(), "complete" | "needs_input" | "failed") {
                    if run.recorded_spine_status != run.status {
                        finished_planner_sids.push(run.planner_sid());
                        run.recorded_spine_status = run.status.clone();
                        let outcome = if !run.review_summary.trim().is_empty() {
                            run.review_summary.clone()
                        } else if !run.last_error.trim().is_empty() {
                            run.last_error.clone()
                        } else if !run.question.trim().is_empty() {
                            run.question.clone()
                        } else {
                            run.plan_summary.clone()
                        };
                        let open_state = match run.status.as_str() {
                            "complete" => "completed",
                            "needs_input" => "needs_input",
                            _ => "failed",
                        };
                        pending_spine_digests.push((
                            run.session_id.clone(),
                            run.worker_agent.clone(),
                            run.worker_model.clone(),
                            run.objective.clone(),
                            outcome,
                            open_state.to_string(),
                        ));
                    }
                } else if !run.recorded_spine_status.is_empty() {
                    run.recorded_spine_status.clear();
                }
            }
            let save_payload = if changed {
                self.observe_status_metrics(&inner);
                Self::save_payload(&inner).ok()
            } else {
                None
            };
            (save_payload, pending_spine_digests, finished_planner_sids)
        };

        for planner_sid in save_target.2 {
            let _ = state.runner.kill_session(&planner_sid);
        }
        for (session_id, agent_slug, model_id, intent, outcome, open_state) in save_target.1 {
            state.record_managed_turn_digest(
                &session_id,
                &agent_slug,
                &model_id,
                "orchestrator",
                &intent,
                &outcome,
                Vec::new(),
                &open_state,
            );
        }

        if let Some((repo, payload)) = save_target.0 {
            match self.write_payload(&repo, &payload) {
                Ok(()) => {
                    let mut inner = lock_or_recover(&self.inner);
                    if inner.repo == repo {
                        inner.dirty_save = false;
                    }
                }
                Err(error) => {
                    eprintln!("[chiasma][orchestrator] failed to persist orchestrator.json: {error}");
                    let mut inner = lock_or_recover(&self.inner);
                    if inner.repo == repo {
                        inner.dirty_save = true;
                    }
                }
            }
        }
        if wake_next_tick {
            state.notify_tick();
        }
    }

    pub fn build_handoff_context_for_direct_turn(
        &self,
        session_id: &str,
        last_seen_rev: u64,
    ) -> (String, u64) {
        let inner = lock_or_recover(&self.inner);
        let relevant: Vec<&OrchestratorRun> = inner
            .records
            .iter()
            .rev()
            .filter(|run| {
                run.session_id == session_id
                    && (last_seen_rev == 0 || run.updated_at == 0 || run.updated_at > last_seen_rev)
            })
            .take(2)
            .collect();
        if relevant.is_empty() {
            return (String::new(), last_seen_rev);
        }
        let max_rev = relevant
            .iter()
            .map(|r| r.updated_at)
            .max()
            .unwrap_or(last_seen_rev)
            .max(last_seen_rev);
        let mut out = String::from("[オーケストレーター・タスク計画からの引き継ぎ]\n");
        for run in relevant.into_iter().rev() {
            out.push_str(&format!(
                "- Run `{}` [{}]: {}\n",
                run.id,
                run.status,
                truncate_utf8_bytes(run.objective.trim(), 300)
            ));
            if !run.plan_summary.trim().is_empty() {
                out.push_str(&format!(
                    "  方針: {}\n",
                    truncate_utf8_bytes(run.plan_summary.trim(), 300)
                ));
            }
            for task in &run.subtasks {
                let sum = task.summary.trim();
                if sum.is_empty() {
                    out.push_str(&format!("  * [{}] {} ({})\n", task.status, task.title, task.role));
                } else {
                    out.push_str(&format!(
                        "  * [{}] {}: {}\n",
                        task.status,
                        task.title,
                        truncate_utf8_bytes(sum, 240)
                    ));
                }
            }
            if !run.review_summary.trim().is_empty() {
                out.push_str(&format!(
                    "  結果・レビュー: {}\n",
                    truncate_utf8_bytes(run.review_summary.trim(), 400)
                ));
            }
            if !run.question.trim().is_empty() && run.status == "needs_input" {
                out.push_str(&format!(
                    "  確認待ち事項: {}\n",
                    truncate_utf8_bytes(run.question.trim(), 240)
                ));
            }
        }
        out.push('\n');
        (truncate_utf8_bytes(&out, 3500).to_string(), max_rev)
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn plan_tasks_from_direct(&self, state: &DesktopAppState, body: &J) -> Result<J, String> {
        let sid = text(body, "session_id").trim();
        if sid.is_empty() {
            return Err("session_id が必要です".into());
        }
        let auto_execute = body.get("auto_execute") == Some(&J::Bool(true));
        let trigger_log_id = text(body, "trigger_log_id").trim().to_string();
        let summary = text(body, "summary").trim().to_string();
        let mut inner = lock_or_recover(&self.inner);
        Self::ready_inner(&inner)?;

        let existing_idx = if !trigger_log_id.is_empty() {
            inner
                .records
                .iter()
                .rposition(|r| r.session_id == sid && r.trigger_log_id == trigger_log_id)
        } else {
            None
        };
        let replan_worker_idx = if existing_idx.is_none() {
            inner.records.iter().rposition(|r| {
                r.session_id == sid
                    && r.managed_by == "orchestrator"
                    && r.status == "executing_subtask"
            })
        } else {
            None
        };
        if let Some(idx) = existing_idx.or(replan_worker_idx) {
            let is_active_worker_replan = replan_worker_idx == Some(idx);
            let previous = inner.records[idx].clone();
            let planned = parse_plan(&mut inner.records[idx], body, SubtaskSource::Plan)?;
            let run = &mut inner.records[idx];
            run.subtasks = planned;
            run.active_subtask_idx = 0;
            if !summary.is_empty() {
                run.plan_summary = summary;
            }
            if is_active_worker_replan {
                run.plan_replaced_during_worker = true;
            } else {
                run.managed_by = if auto_execute { "orchestrator" } else { "direct" }.into();
                run.status = if auto_execute { "ready_subtask" } else { "executing_subtask" }.into();
                run.wait_for_direct_turn = auto_execute;
            }
            run.updated_at = next_rev();
            let json = run.json();
            if let Err(err) = self.save_inner(&inner) {
                inner.records[idx] = previous;
                return Err(err);
            }
            inner.dirty_save = false;
            return Ok(json);
        }

        let latest_run = inner.records.iter().rev().find(|r| r.session_id == sid);
        let mgr = state.current_worktree_mgr();
        let snap = state.runner.snapshot(sid);
        let snap_cwd = snap.as_ref().and_then(|s| {
            s.events.iter().rev().find_map(|ev| match ev {
                StructuredSessionEvent::SystemInit { cwd, .. } if !cwd.is_empty() => Some(cwd.as_str()),
                _ => None,
            })
        });
        let cwd = snap_cwd
            .or_else(|| {
                let p = text(body, "worktree_path");
                (!p.is_empty()).then_some(p)
            })
            .or_else(|| latest_run.map(|r| r.cwd.as_str()))
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| state.current_repo_path());
        let branch = mgr
            .inspect_worktree_by_branch_or_path(&cwd)
            .map(|wt| wt.branch)
            .or_else(|| latest_run.map(|r| r.branch.clone()))
            .unwrap_or_else(|| {
                let (_, _, br) = mgr.detect_git_metadata();
                if br.is_empty() { "main".into() } else { br }
            });

        let session_agent = snap.as_ref().map(|s| match s.agent {
            agent_kanban_core::models::AgentKind::ClaudeCode => "claude_code",
            agent_kanban_core::models::AgentKind::Codex => "codex",
            agent_kanban_core::models::AgentKind::Antigravity
            | agent_kanban_core::models::AgentKind::Custom(_) => "antigravity",
        });
        let (orch_agent, orch_model) = direct_plan_planner(state, sid, body, session_agent);
        let (worker_agent, worker_model) = direct_plan_worker(state, sid, body, &orch_agent);

        let seq = ORCH_RUN_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("orch-{}-{}-{}", now(), seq, sid);
        let objective = {
            let obj_text = text(body, "objective").trim();
            if !obj_text.is_empty() {
                obj_text.to_string()
            } else if !summary.is_empty() {
                summary.clone()
            } else {
                "タスク計画".to_string()
            }
        };
        let latest_run_approval = latest_run_approval_in_records(&inner.records, sid);
        let resolved_approval = state.resolve_effective_approval_mode(
            Some(text(body, "approval_mode")),
            Some(sid),
            Some(&cwd),
            latest_run_approval.as_deref(),
        );
        let mut run = OrchestratorRun {
            id,
            session_id: sid.into(),
            trigger_log_id,
            title: {
                let t = text(body, "title").trim();
                if t.is_empty() {
                    truncate_utf8_bytes(&objective, 48).into()
                } else {
                    t.into()
                }
            },
            objective,
            repo: inner.repo.clone(),
            cwd,
            branch,
            orchestrator_agent: orch_agent,
            orchestrator_model: bound_planner_model(&orch_model),
            worker_agent,
            worker_model,
            approval: resolved_approval,
            status: if auto_execute { "ready_subtask" } else { "executing_subtask" }.into(),
            paused_status: String::new(),
            plan_summary: summary,
            subtasks: Vec::new(),
            active_subtask_idx: 0,
            review_summary: String::new(),
            question: String::new(),
            answer: String::new(),
            last_answer_start: None,
            last_error: String::new(),
            requires_user_decision: false,
            rounds: 0,
            worker_pid: 0,
            started_at: now(),
            updated_at: next_rev(),
            managed_by: if auto_execute { "orchestrator" } else { "direct" }.into(),
            harness_mode: "native_first".into(),
            limit_policy: "manual".into(),
            verifier_agent: String::new(),
            verifier_model: String::new(),
            verification_gate_summary: String::new(),
            verification_gate_fingerprint: String::new(),
            review_baseline_head: String::new(),
            skip_review_on_pass: body.get("skip_review_on_pass").and_then(J::as_bool).unwrap_or(true),
            skip_plan_when_simple: body.get("skip_plan_when_simple").and_then(J::as_bool).unwrap_or(true),
            plan_replaced_during_worker: false,
            manual_review_requested: false,
            image_paths: Vec::new(),
            activity: Vec::new(),
            submissions: Vec::new(),
            conversation_history: String::new(),
            wait_for_direct_turn: auto_execute,
            parallel_workers: Vec::new(),
            parallel_worktrees: std::collections::HashMap::new(),
            recorded_spine_status: String::new(),
            last_failure_prefix: String::new(),
            consecutive_same_failures: 0,
            pending_separate_sessions: Vec::new(),
            proposed_session_titles: Vec::new(),
        };
        run.subtasks = parse_plan(&mut run, body, SubtaskSource::Plan)?;
        let json = run.json();
        inner.records.push(run);
        while inner.records.len() > MAX_STORED_RUNS {
            if let Some(old_idx) = inner.records.iter().position(|r| r.status == "complete") {
                inner.records.remove(old_idx);
            } else {
                break;
            }
        }
        if let Err(err) = self.save_inner(&inner) {
            inner.records.pop();
            return Err(err);
        }
        inner.dirty_save = false;
        drop(inner);
        state.notify_tick();
        Ok(json)
    }

    pub fn update_task_from_direct(&self, body: &J) -> Result<J, String> {
        let run_id = text(body, "run_id").trim();
        let sid = text(body, "session_id").trim();
        if run_id.is_empty() && sid.is_empty() {
            return Err("run_id または session_id が必要です".into());
        }
        let mut inner = lock_or_recover(&self.inner);
        Self::ready_inner(&inner)?;
        let idx = if !run_id.is_empty() {
            inner.records.iter().position(|r| r.id == run_id)
        } else {
            inner.records.iter().rposition(|r| r.session_id == sid)
        }
        .ok_or("対象のタスク計画が見つかりません")?;
        let previous = inner.records[idx].clone();

        let task_id = text(body, "task_id").trim();
        let task_status = text(body, "status").trim();
        let task_summary = text(body, "summary").trim();
        if !task_id.is_empty() {
            let task = inner.records[idx]
                .subtasks
                .iter_mut()
                .find(|t| t.id == task_id)
                .ok_or("指定された task_id が見つかりません")?;
            if matches!(task_status, "pending" | "running" | "completed" | "failed") {
                task.status = task_status.into();
            }
            if !task_summary.is_empty() {
                task.summary = task_summary.into();
            }
        }
        if body.get("follow_up_subtasks").is_some() {
            let follow_ups = parse_plan(&mut inner.records[idx], body, SubtaskSource::Review)?;
            inner.records[idx].subtasks.extend(follow_ups);
        }
        let run = &mut inner.records[idx];
        let run_status = text(body, "run_status").trim();
        if !run_status.is_empty() {
            match run_status {
                "complete" => {
                    run.status = "complete".into();
                    if !task_summary.is_empty() && task_id.is_empty() {
                        run.review_summary = task_summary.into();
                    }
                }
                "needs_input" => {
                    let q = text(body, "question").trim();
                    run.question = if q.is_empty() {
                        "確認が必要です。続行方針を入力してください。".into()
                    } else {
                        q.into()
                    };
                    run.requires_user_decision = true;
                    run.status = "needs_input".into();
                }
                _ => {}
            }
        } else if !run.subtasks.is_empty()
            && run.subtasks.iter().all(|t| matches!(t.status.as_str(), "completed" | "failed"))
            && run.is_direct_managed()
        {
            run.status = "complete".into();
        }
        run.updated_at = next_rev();
        let json = run.json();
        if let Err(err) = self.save_inner(&inner) {
            inner.records[idx] = previous;
            return Err(err);
        }
        inner.dirty_save = false;
        Ok(json)
    }

    pub fn reconcile_direct_turn_finished(&self, session_id: &str) {
        let mut inner = lock_or_recover(&self.inner);
        let mut changed = false;
        for run in inner.records.iter_mut().filter(|r| {
            r.session_id == session_id && r.is_direct_managed() && r.status == "executing_subtask"
        }) {
            for task in &mut run.subtasks {
                if task.status == "running" {
                    task.status = "completed".into();
                }
            }
            if run.subtasks.iter().any(|t| t.status == "pending") {
                run.paused_status = "ready_subtask".into();
                run.status = "paused".into();
            } else {
                run.status = "complete".into();
            }
            run.updated_at = next_rev();
            changed = true;
        }
        if changed && self.save_inner(&inner).is_ok() {
            inner.dirty_save = false;
        }
    }
}

struct PendingQuestionLaunch {
    run_id: String,
    submission_idx: usize,
    agent: String,
    model: String,
    cwd: String,
    sid: String,
    prompt: String,
    image_paths: Vec<String>,
    unattended: bool,
}

enum OrchLaunchKind {
    Planner,
    Worker { task_idx: usize },
    ParallelWorker {
        task_idx: usize,
        isolated_wt: Option<ParallelWorktreeInfo>,
    },
    Reviewer { reported_tasks: Vec<String> },
}

struct PendingOrchLaunch {
    run_id: String,
    session_id: String,
    expected_status: String,
    answer_len: usize,
    agent: String,
    model: String,
    cwd: String,
    sid: String,
    prompt: String,
    approval: String,
    unattended: bool,
    resume_id: Option<String>,
    image_paths: Vec<String>,
    subagent_model: Option<String>,
    origin: SessionOrigin,
    resident_prompt: Option<(u32, String)>,
    harness_mode: HarnessMode,
    chiasma_mcp_only: bool,
    kind: OrchLaunchKind,
}

#[derive(Clone, Copy)]
enum RedundantTarget {
    Existing(usize),
    KeptNew(usize),
}

fn build_review_remap(
    orig_len: usize,
    insert_pos: usize,
    kept_len: usize,
    orig_to_target: &[Option<RedundantTarget>],
) -> std::collections::HashMap<u64, u64> {
    let mut remap = std::collections::HashMap::new();
    for j in 0..orig_len {
        let new_num = if j < insert_pos {
            j + 1
        } else {
            j + kept_len + 1
        };
        remap.insert((j + 1) as u64, new_num as u64);
    }
    for (i, target) in orig_to_target.iter().enumerate() {
        let old_num = (orig_len + i + 1) as u64;
        if let Some(t) = target {
            let new_num = match t {
                RedundantTarget::Existing(e) => {
                    if *e < insert_pos {
                        *e + 1
                    } else {
                        *e + kept_len + 1
                    }
                }
                RedundantTarget::KeptNew(k) => insert_pos + *k + 1,
            };
            remap.insert(old_num, new_num as u64);
        }
    }
    remap
}

fn remap_subtask_deps(
    subtasks: &mut [OrchestratorSubtask],
    remap: &std::collections::HashMap<u64, u64>,
) {
    for task in subtasks.iter_mut() {
        if let Some(indices) = &mut task.context_from {
            let mut updated = Vec::with_capacity(indices.len());
            for idx in indices.iter() {
                if let Some(&mapped) = remap.get(idx) {
                    if !updated.contains(&mapped) {
                        updated.push(mapped);
                    }
                }
            }
            *indices = updated;
        }
    }
}

fn norm_scope_list(xs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = xs
        .iter()
        .map(|s| norm_scope_path(s))
        .filter(|s| !s.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

fn dep_dfs_has_cycle(
    subtasks: &[OrchestratorSubtask],
    idx: usize,
    state: &mut [u8],
) -> bool {
    match state.get(idx).copied() {
        Some(1) => return true,
        Some(2) | None => return false,
        Some(_) => {}
    }
    state[idx] = 1;
    if let Some(indices) = &subtasks[idx].context_from {
        for &dep_num in indices {
            if dep_num == 0 || dep_num as usize > subtasks.len() {
                continue;
            }
            if dep_dfs_has_cycle(subtasks, dep_num as usize - 1, state) {
                return true;
            }
        }
    }
    state[idx] = 2;
    false
}

fn has_dependency_cycle(subtasks: &[OrchestratorSubtask]) -> bool {
    let mut state = vec![0_u8; subtasks.len()];
    (0..subtasks.len()).any(|i| dep_dfs_has_cycle(subtasks, i, &mut state))
}

fn read_context_from(task: &J) -> Result<Option<Vec<u64>>, String> {
    let Some(raw) = task.get("after") else {
        return Ok(None);
    };
    if matches!(raw, J::Null) {
        return Ok(None);
    }
    let Some(arr) = raw.as_array() else {
        return Err("不正な依存関係(after)が指定されました".into());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(num) = item.as_u64() else {
            return Err("不正な依存関係(after)が指定されました".into());
        };
        out.push(num);
    }
    Ok(Some(out))
}

fn parse_plan(
    run: &mut OrchestratorRun,
    value: &J,
    source: SubtaskSource,
) -> Result<Vec<OrchestratorSubtask>, String> {
    let base_idx = match source {
        SubtaskSource::Plan => 0,
        SubtaskSource::Review => run.subtasks.len(),
    };
    let items = value
        .get("subtasks")
        .or_else(|| value.get("follow_up_subtasks"))
        .and_then(J::as_array)
        .ok_or("サブタスク一覧を取得できませんでした")?;
    if items.is_empty() || items.len() > 8 {
        return Err("サブタスク数は1〜8件の範囲で指定してください".into());
    }
    let max_valid = (base_idx + items.len()) as u64;
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let title = text(item, "title").trim();
        let prompt = text(item, "prompt").trim();
        if title.is_empty() || prompt.is_empty() {
            return Err("サブタスクのタイトルまたは指示が空です".into());
        }
        let role = match text(item, "role").trim() {
            "researcher" | "implementer" | "verifier" => text(item, "role").trim().to_string(),
            _ => "implementer".to_string(),
        };
        let writes = OrchestratorSubtask::read_str_list(item, "writes");
        if role == "researcher" && !writes.is_empty() {
            return Err("researcher には writes を指定できません".into());
        }
        let has_side_effects = match item.get("has_side_effects") {
            Some(J::Bool(v)) => *v,
            _ => !writes.is_empty(),
        };
        let context_from = match read_context_from(item)? {
            Some(indices) => {
                let self_idx = (base_idx + i + 1) as u64;
                if indices.iter().any(|&idx| idx == 0 || idx == self_idx || idx > max_valid) {
                    return Err("不正な依存関係(after)が指定されました".into());
                }
                Some(indices)
            }
            None => None,
        };
        out.push(OrchestratorSubtask {
            id: format!("subtask-{}", base_idx + i + 1),
            title: title.into(),
            role,
            prompt: prompt.into(),
            status: "pending".into(),
            summary: String::new(),
            source: Some(source),
            context_from,
            writes,
            reads: OrchestratorSubtask::read_str_list(item, "reads"),
            shared_resources: OrchestratorSubtask::read_str_list(item, "shared_resources"),
            has_side_effects,
        });
    }
    let has_cycle = match source {
        SubtaskSource::Plan => has_dependency_cycle(&out),
        SubtaskSource::Review => {
            let mut combined = run.subtasks.clone();
            combined.extend(out.iter().cloned());
            has_dependency_cycle(&combined)
        }
    };
    if has_cycle {
        return Err("循環する依存関係(after)が指定されました".into());
    }
    if base_idx == 0 {
        let summary = text(value, "summary").trim();
        if !summary.is_empty() {
            run.plan_summary = summary.into();
        }
    }
    Ok(out)
}

fn append_user_context(prompt: &mut String, run: &OrchestratorRun, previous: Option<&Activity>) {
    if previous.is_none() {
        if !run.conversation_history.is_empty() {
            prompt.push_str("\nこの会話の履歴（背景資料）:\n");
            prompt.push_str(&run.conversation_history);
        }
        prompt.push_str("\n目的:\n");
        let mut sections = run.objective.split(ADDITIONAL_INSTRUCTION);
        let mut previous = sections.next().unwrap_or("");
        prompt.push_str(previous);
        for section in sections {
            // Keep a repeated instruction after a different one: it may reverse a correction.
            if section.trim() != previous.trim() {
                prompt.push_str(ADDITIONAL_INSTRUCTION);
                prompt.push_str(section);
            }
            previous = section;
        }
    }
    let answer = previous
        .and_then(|activity| activity.answer_len)
        .and_then(|len| usize::try_from(len).ok())
        .and_then(|start| run.answer.get(start..))
        .unwrap_or(&run.answer)
        .trim_start_matches('\n');
    if !answer.is_empty() {
        prompt.push_str("\nユーザー補足:\n");
        prompt.push_str(answer);
    }
}

fn group_task_results<'a>(
    tasks: impl Iterator<Item = &'a OrchestratorSubtask>,
) -> Vec<(&'a str, Vec<&'a OrchestratorSubtask>)> {
    let mut results: Vec<(&str, Vec<&OrchestratorSubtask>)> = Vec::new();
    for task in tasks {
        let summary = task.summary.trim();
        if let Some((_, members)) = results.iter_mut().find(|(result, _)| *result == summary) {
            members.push(task);
        } else {
            results.push((summary, vec![task]));
        }
    }
    results
}

fn append_recent_answers(prompt: &mut String, run: &OrchestratorRun) {
    let answers = run.submissions.iter().rev().filter(|entry| {
        !text(entry, "question").is_empty() && !text(entry, "reply").is_empty()
    }).take(2).collect::<Vec<_>>();
    for entry in answers.into_iter().rev() {
        prompt.push_str(&format!("\n以前の質問: {}\n回答: {}",
            truncate_utf8_bytes(text(entry, "question"), 1_000),
            truncate_utf8_bytes(text(entry, "reply"), 2_000)));
    }
}

fn worker_prompt(run: &OrchestratorRun, task: &OrchestratorSubtask) -> String {
    let mut prompt = String::new();
    if run.consecutive_same_failures >= 2 {
        prompt.push_str("[反復失敗ガード: 同一エラーが連続しています。前回と同じ変更を繰り返さず、最小再現と原因箇所の特定を先に行ってください]\n");
    }
    prompt.push_str("最新のユーザー指示を優先し、担当タスクだけを実行して、判断・検証結果・未解決事項を簡潔に報告してください。");
    append_user_context(&mut prompt, run, None);
    append_recent_answers(&mut prompt, run);
    if let Some(attempt) = run.activity.iter().rev().find(|a| a.is_worker() && a.task_id == task.id)
        .filter(|a| a.status == "interrupted") {
        prompt.push_str("\nこのサブタスクは中断後の再開です。worktreeの差分と既存の成果を確認し、残りの作業を進めてください。");
        if let Some(message) = attempt.messages().last() {
            prompt.push_str("\n中断前の作業報告: ");
            prompt.push_str(truncate_utf8_bytes(message, 1_500));
        }
    }
    if !run.plan_summary.is_empty() {
        prompt.push_str(&format!("\n方針: {}", run.plan_summary));
    }

    let results = group_task_results(run.subtasks.iter().enumerate().filter_map(|(index, prior)| {
        let selected = task
            .context_from
            .as_ref()
            .is_none_or(|indices| indices.contains(&(index as u64 + 1)));
        (selected && matches!(prior.status.as_str(), "completed" | "failed")
            && !prior.summary.trim().is_empty())
        .then_some(prior)
    }));
    if !results.is_empty() {
        prompt.push_str("\n先行結果:");
        for (summary, tasks) in results {
            let titles: Vec<_> = tasks
                .iter()
                .map(|prior| {
                    if prior.status == "failed" {
                        format!("{}（失敗）", prior.title)
                    } else {
                        prior.title.clone()
                    }
                })
                .collect();
            prompt.push_str(&format!("\n- {}: {}", titles.join("、"), summary));
        }
    }
    prompt.push_str(&format!(
        "\n担当 [{}] {}:\n{}",
        task.role, task.title, task.prompt
    ));
    if run.plan_summary.is_empty()
        && run.subtasks.len() == 1
        && run.rounds == 0
        && !run.is_direct_managed()
    {
        prompt.push_str("\n単一タスクとして直接開始しています。複数工程への分割や計画が必要な場合は chiasma_plan_tasks を呼び出してください。");
    }
    prompt
}

/// Keeps the `separate_sessions` entries not yet proposed in this run, within the run-wide cap, and
/// remembers their title keys right away so a `continue` round cannot re-propose them.
fn accept_separate_sessions(run: &mut OrchestratorRun, verdict: &J) -> Vec<J> {
    let mut accepted = Vec::new();
    let entries = verdict.get("separate_sessions").and_then(J::as_array).unwrap_or(&[]);
    for entry in entries.iter().take(MAX_PROPOSALS_PER_REVIEW) {
        if run.proposed_session_titles.len() >= MAX_PROPOSALS_PER_RUN {
            break;
        }
        let title = text(entry, "title").trim();
        let key = title_key(title);
        if key.is_empty() || run.proposed_session_titles.iter().any(|t| title_key(t) == key) {
            continue;
        }
        run.proposed_session_titles.push(truncate_utf8_bytes(title, 190).to_string());
        accepted.push(entry.clone());
    }
    accepted
}

/// Lists up to three already-proposed titles (about 600 bytes) so the reviewer stops repeating them.
fn append_proposed_titles(prompt: &mut String, run: &OrchestratorRun) {
    if run.proposed_session_titles.is_empty() {
        return;
    }
    prompt.push_str("\n次はすでに別セッションとして提案済みなので、同じ内容や言い換えをseparate_sessionsに入れないこと:");
    for title in run.proposed_session_titles.iter().take(MAX_PROPOSALS_PER_RUN) {
        prompt.push_str("\n- ");
        prompt.push_str(title);
    }
}

fn review_prompt(run: &OrchestratorRun, previous: Option<&Activity>) -> String {
    let mut prompt = "全要件を読み取り専用で検証し、最終判定をJSONのみで返してください。afterは参照する先行タスク番号配列（独立なら[]）。形式: {\"verdict\":\"complete|continue|needs_input\",\"summary\":\"根拠\",\"follow_up_subtasks\":[{\"title\":\"...\",\"role\":\"implementer|verifier\",\"prompt\":\"指示\",\"after\":[1],\"reads\":[\"参照/\"],\"writes\":[\"変更範囲/\"],\"shared_resources\":[\"資源名\"],\"has_side_effects\":false}],\"question\":\"判断が必要な場合の質問\",\"separate_sessions\":[{\"title\":\"...\",\"prompt\":\"自己完結した指示\",\"reason\":\"...\"}]}".to_string();
    prompt.push_str("\n目的と関心の違う作業はfollow_up_subtasksでなくseparate_sessionsへ（別セッション化はユーザーが判断）。");
    prompt.push_str("\n通常の質問や補足を受けても作業を続けてください。ユーザーの判断がなければ進めない場合だけ verdict を needs_input とし、question に理由と質問を記載してください。");
    prompt.push_str("\n補足と既存の結果を照合し、continue には未達要件を進める作業だけを挙げ、既存・完了・保留タスクと重複する作業や進展のない再実行は追加しないでください。関連する修正と確認は1件にまとめてください。独立並列化する場合のみ reads/writes（曖昧なら省略で直列）、shared_resources（競合資源）、has_side_effects（隔離不可ならtrue）を明示してください。質問には summary で答えてください。");
    prompt.push_str("\nsummary/questionはMarkdownで記述(改行\\n、段落\\n\\n、箇条書き- 、要点**太字**、ファイルpath:line)。");
    if previous.is_some() {
        prompt.push_str("\n既出の結果も踏まえて判定してください。");
    } else if !run.review_summary.is_empty() {
        prompt.push_str("\n前回のレビュー結果:\n");
        prompt.push_str(&run.review_summary);
    }
    append_proposed_titles(&mut prompt, run);
    append_user_context(&mut prompt, run, previous);
    append_recent_answers(&mut prompt, run);
    if !run.verification_gate_summary.is_empty() {
        prompt.push_str("\n決定論的検証ゲート結果:\n");
        prompt.push_str(&run.verification_gate_summary);
    }
    prompt.push_str("\nサブタスク結果:");
    for (summary, tasks) in group_task_results(run.subtasks.iter().filter(|task| {
        !previous.is_some_and(|activity| activity.reported_tasks.contains(&task.id))
    })) {
        let labels: Vec<_> = tasks
            .iter()
            .map(|task| format!("{} {} [{}]", task.id, task.title, task.status))
            .collect();
        prompt.push_str(&format!("\n- {}", labels.join("、")));
        if !summary.is_empty() {
            prompt.push_str(&format!(": {summary}"));
        }
    }
    prompt
}

fn plan_prompt(run: &OrchestratorRun, previous: Option<&Activity>) -> String {
    let mut prompt = format!(
        "読み取り専用で確認しJSONのみで返してください。質問・説明のみで編集不要なら{{\"mode\":\"direct\",\"summary\":\"回答\",\"subtasks\":[]}}、事前確認が必要なら{{\"mode\":\"needs_input\",\"summary\":\"背景\",\"question\":\"質問\",\"subtasks\":[]}}、作業が必要なら関連する変更と局所テストを1件にまとめ、実質的な独立性や依存関係がある場合だけ2〜4件のサブタスクへ分解{{\"mode\":\"delegate\",\"summary\":\"方針\",\"subtasks\":[{{\"title\":\"名称\",\"role\":\"researcher|implementer|verifier\",\"prompt\":\"対象・要件・検証方法\",\"after\":[],\"reads\":[\"参照/\"],\"writes\":[\"変更範囲/\"],\"shared_resources\":[\"資源名\"],\"has_side_effects\":false}}]}}\n注意: researcherは読み取り専用のためwrites不可。並列実行はreads/writesが明示され重複せず、shared_resources非競合かつhas_side_effects=falseのときのみ有効（曖昧なら省略で直列）。\nsummary/questionはMarkdownで記述(改行\\n、段落\\n\\n、箇条書き- 、要点**太字**、ファイルpath:line)。\nWorktree: {}",
        run.cwd
    );
    append_user_context(&mut prompt, run, previous);
    append_recent_answers(&mut prompt, run);
    prompt
}

/// Planner and reviewer turns must end; `persistent` (up to 24h) is only meant for workers.
/// `{agent, modelId, effort}` as a provider and `model@effort`; an effort-only setting keeps its effort.
fn composer_selection(value: &J) -> Option<(String, String)> {
    let agent = text(value, "agent");
    if !crate::subagents::supported_agent(agent) {
        return None;
    }
    let (model, effort) = (text(value, "modelId").trim(), text(value, "effort").trim());
    let spec = match (model.is_empty(), effort.is_empty()) {
        (_, true) => model.to_string(),
        (true, false) => format!("default@{effort}"),
        (false, false) => format!("{model}@{effort}"),
    };
    Some((agent.to_string(), spec))
}

/// Planner for a plan handed over by a direct session: the request, then the session's own planner,
/// then the new-session planner, then the Conductor role, and last the session's own provider.
fn direct_plan_planner(
    state: &DesktopAppState,
    sid: &str,
    body: &J,
    session_agent: Option<&str>,
) -> (String, String) {
    const PLANNER: &str = "/executionConfig/orchestrator/planner";
    let requested = text(body, "orchestrator_agent");
    if crate::subagents::supported_agent(requested) {
        return (requested.to_string(), text(body, "orchestrator_model").to_string());
    }
    let composer = state
        .session_composer_value(sid, PLANNER)
        .or_else(|| state.global_composer_value(PLANNER))
        .and_then(|value| composer_selection(&value));
    let role = || {
        state
            .saved_role_selection(crate::subagents::ModelRole::Conductor)
            .map(|role| (role.agent.clone(), role.model_spec()))
    };
    composer
        .or_else(role)
        .unwrap_or_else(|| (session_agent.unwrap_or("claude_code").to_string(), String::new()))
}

/// Worker: the request, then the session's own subagent, then the workspace/global subagent.
fn direct_plan_worker(state: &DesktopAppState, sid: &str, body: &J, orch_agent: &str) -> (String, String) {
    let requested = SubagentOverrides::read(body, "worker_agent", "worker_model", "worker_effort");
    let overrides = if requested.is_empty() {
        state
            .session_composer_value(sid, "/executionConfig/subagent")
            .map(|value| SubagentOverrides::read(&value, "agent", "modelId", "effort"))
            .filter(|session| crate::subagents::supported_agent(&session.agent))
            .unwrap_or_default()
    } else {
        requested
    };
    let child = state.resolve_subagent(&overrides, orch_agent);
    (child.agent, child.model)
}

fn bound_planner_model(spec: &str) -> String {
    agent_kanban_core::runner::bound_model_spec_for_short_turn(spec, false)
}

fn verification_gate_failed(summary: &str) -> bool {
    summary
        .trim()
        .lines()
        .next()
        .is_some_and(|first| first.starts_with("status=FAIL"))
}

fn should_escalate_planner(run: &OrchestratorRun) -> bool {
    !run.last_error.is_empty()
        || run.consecutive_same_failures > 0
        || run.subtasks.iter().any(|t| t.status == "failed")
        || run
            .activity
            .iter()
            .rev()
            .find(|a| a.phase == "plan")
            .is_some_and(|a| matches!(a.status.as_str(), "failed" | "interrupted"))
        || run.rounds >= 2
        || run.subtasks.len() >= 4
        || (run.objective.len() + run.answer.len()) > 4000
}

fn should_escalate_reviewer(run: &OrchestratorRun) -> bool {
    !run.last_error.is_empty()
        || run.consecutive_same_failures > 0
        || run.subtasks.iter().any(|t| t.status == "failed")
        || run.rounds >= 2
        || verification_gate_failed(&run.verification_gate_summary)
}

fn resolve_turn_model(
    state: &DesktopAppState,
    agent: &str,
    configured_model: &str,
    lightweight: bool,
) -> String {
    let cached = lock_or_recover(&state.cached_model_catalog);
    let fallback;
    let catalog = if cached.0.is_empty() {
        fallback = agent_kanban_core::runner::AgentToolchainProbe::master_model_catalog();
        fallback.as_slice()
    } else {
        cached.0.as_slice()
    };
    agent_kanban_core::runner::resolve_orchestrator_turn_model_spec(
        configured_model,
        agent,
        catalog,
        lightweight,
    )
}

fn resolve_planner_session_reuse(
    state: &DesktopAppState,
    run: &OrchestratorRun,
    target_agent: &str,
    target_model: &str,
    build_prompt: impl Fn(&OrchestratorRun, Option<&Activity>) -> String,
) -> (String, Option<String>, Option<(u32, String)>) {
    let full_prompt = build_prompt(run, None);
    let candidate = run
        .activity
        .iter()
        .rev()
        .find(|activity| matches!(activity.phase.as_str(), "plan" | "review"))
        .filter(|activity| {
            matches!(activity.status.as_str(), "completed" | "superseded")
                && (activity.agent.is_empty() || activity.agent == target_agent)
                && (activity.model.is_empty()
                    || agent_kanban_core::runner::same_base_model(&activity.model, target_model))
        });
    let Some(activity) = candidate else {
        return (full_prompt, None, None);
    };
    let delta_prompt = build_prompt(run, Some(activity));
    if target_agent == "codex" {
        let ext_id = activity
            .external_session_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        if let Some(resident_pid) = state
            .runner
            .can_reuse_codex_resident(&run.planner_sid(), &run.cwd, "plan_only", true)
            .filter(|pid| *pid == activity.pid)
        {
            let turn_prompt = if delta_prompt.len() < full_prompt.len() {
                delta_prompt
            } else {
                full_prompt.clone()
            };
            return (
                full_prompt,
                ext_id.map(str::to_string),
                Some((resident_pid, turn_prompt)),
            );
        }
    }
    if delta_prompt.len() >= full_prompt.len() {
        return (full_prompt, None, None);
    }
    if target_agent == "antigravity" {
        let resident_ok = state
            .runner
            .snapshot(&run.planner_sid())
            .is_some_and(|snap| snap.status == SessionStatus::Completed && snap.pid == Some(activity.pid));
        if resident_ok {
            return (full_prompt, None, Some((activity.pid, delta_prompt)));
        }
        return (full_prompt, None, None);
    }
    let ext_id = activity
        .external_session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    match ext_id {
        Some(id) => (delta_prompt, Some(id.to_string()), None),
        None => (full_prompt, None, None),
    }
}

fn pending_question(entry: &J) -> bool {
    !text(entry, "question").is_empty() && text(entry, "reply").is_empty()
}

fn check_question_status(state: &DesktopAppState, run: &mut OrchestratorRun) -> bool {
    let Some(index) = run.submissions.iter().position(pending_question) else {
        return false;
    };
    let pid = number(&run.submissions[index], "pid");
    if pid == 0 {
        return false;
    }
    let sid = run.question_sid();
    let snapshot = state
        .runner
        .snapshot(&sid)
        .filter(|snapshot| snapshot.pid.map(u64::from) == Some(pid));
    let outcome: Result<String, String> = match snapshot {
        Some(snapshot)
            if live(&snapshot) && now().saturating_sub(number(&run.submissions[index], "started_at")) < 900 =>
        {
            return false;
        }
        Some(snapshot) if live(&snapshot) => {
            let _ = state.runner.kill_session(&sid);
            Err("回答がタイムアウトしました".into())
        }
        Some(snapshot) if snapshot.status == SessionStatus::Completed => {
            let reply = worker_report(&snapshot);
            if reply.is_empty() {
                Err("回答を取得できませんでした".into())
            } else {
                Ok(reply)
            }
        }
        Some(snapshot) => Err(worker_failure(&snapshot)
            .unwrap_or("回答が中断されました")
            .into()),
        None => Err("回答が中断されました".into()),
    };
    if let J::Object(fields) = &mut run.submissions[index] {
        let reply = outcome.unwrap_or_else(|error| format!("質問への回答エラー: {error}"));
        fields.insert("reply".into(), s(&reply));
    }
    true
}

fn prepare_question_launch(state: &DesktopAppState, run: &OrchestratorRun) -> Option<PendingQuestionLaunch> {
    let index = run.submissions.iter().position(pending_question)?;
    let entry = &run.submissions[index];
    if number(entry, "pid") != 0 {
        return None;
    }
    let sid = run.question_sid();
    let mut prompt = "オーケストレーターの質問への回答を担当します。ユーザーと同じ言語で、会話、保存済みの進捗、作業結果に基づいて答えてください。必要に応じてworktreeを読み取り、元の計画で実際にできたことと、続行を待っている理由を伝えてください。".to_string();
    append_user_context(&mut prompt, run, None);
    prompt.push_str(&format!(
        "\n現在の実行状態: {}\n方針: {}\n直前のレビュー結果: {}",
        run.status, run.plan_summary, run.review_summary
    ));
    if run.waiting_for_answer() {
        prompt.push_str(&format!("\n判断待ちの確認事項: {}", run.question));
    }
    for task in run.subtasks.iter().filter(|task| !task.summary.is_empty()) {
        prompt.push_str(&format!(
            "\n{} [{}]: {}",
            task.title, task.status, task.summary
        ));
    }
    if run.status == "executing_subtask" || run.wait_for_direct_turn {
        if let Some(snapshot) = state
            .runner
            .snapshot(&run.session_id)
            .filter(|snapshot| match snapshot.origin {
                SessionOrigin::Direct => run.wait_for_direct_turn,
                SessionOrigin::OrchestratorWorker => snapshot.pid.map(u64::from) == Some(run.worker_pid),
                _ => false,
            })
        {
            let report = worker_report(&snapshot);
            if !report.is_empty() {
                prompt.push_str("\n実行中の報告:\n");
                prompt.push_str(&report);
            }
        }
    }
    let earlier_questions = run.submissions[..index]
        .iter()
        .rev()
        .filter(|earlier| !text(earlier, "question").is_empty())
        .take(2)
        .collect::<Vec<_>>();
    for earlier in earlier_questions.into_iter().rev() {
        prompt.push_str(&format!(
            "\n以前の質問: {}\n回答: {}",
            text(earlier, "question"),
            text(earlier, "reply")
        ));
    }
    prompt.push_str("\n今回の質問:\n");
    prompt.push_str(text(entry, "question"));

    let question_model = resolve_turn_model(
        state,
        &run.orchestrator_agent,
        &run.orchestrator_model,
        run.last_error.is_empty() && run.consecutive_same_failures == 0,
    );
    Some(PendingQuestionLaunch {
        run_id: run.id.clone(),
        submission_idx: index,
        agent: run.orchestrator_agent.clone(),
        model: question_model,
        cwd: run.cwd.clone(),
        sid,
        prompt,
        image_paths: parse_image_paths(entry),
        unattended: run.runs_unattended(),
    })
}

// The runner is in memory, while the phase result and its events survive a bridge restart.
fn planner_result(
    state: &DesktopAppState,
    run: &mut OrchestratorRun,
    phase: &str,
    key: &str,
    retry_phase: &str,
    orphan_alive: bool,
) -> Result<Option<J>, String> {
    let sid = run.planner_sid();
    let last = run.activity.last().filter(|a| a.phase == phase);
    let result = if let Some(snap) = state.runner.snapshot(&sid).filter(|s| {
        s.origin == SessionOrigin::Managed && last.is_none_or(|a| Some(a.pid) == s.pid)
    }) {
        if live(&snap) {
            if run.phase_idle_timeout(&snap, 900) {
                let _ = state.runner.kill_session(&sid);
                return Err("オーケストレーターがタイムアウトしました".into());
            }
            return Ok(None);
        }
        run.record_finished_activity(&snap);
        Some(result_json(&snap, key))
    } else if let Some(result) = run.saved_planner_result(phase, key) {
        Some(result)
    } else {
        if last.is_some() && orphan_alive {
            if run.started_at == 0 || now().saturating_sub(run.started_at) >= 900 {
                return Err("再起動前の計画・レビュープロセスの終了を確認できません。状態を確認して再開してください。".into());
            }
            return Ok(None);
        }
        None
    };
    if matches!(phase, "plan" | "review") && run.planner_context_changed() {
        if let Some(activity) = run.activity.last_mut() {
            activity.status = "superseded".into();
        }
    } else if let Some(result) = result {
        return result.map(Some);
    }
    run.status = retry_phase.into();
    Ok(None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DepState {
    Satisfied,
    Pending,
    Failed,
    Invalid,
}

fn subtask_dep_state(subtasks: &[OrchestratorSubtask], idx: usize) -> DepState {
    let Some(indices) = &subtasks[idx].context_from else {
        return DepState::Satisfied;
    };
    let mut cycle_state = vec![0_u8; subtasks.len()];
    if dep_dfs_has_cycle(subtasks, idx, &mut cycle_state) {
        return DepState::Invalid;
    }
    let mut has_pending = false;
    for &dep_num in indices {
        if dep_num == 0 || dep_num as usize > subtasks.len() || dep_num as usize == idx + 1 {
            return DepState::Invalid;
        }
        match subtasks[dep_num as usize - 1].status.as_str() {
            "completed" => {}
            "failed" => return DepState::Failed,
            _ => has_pending = true,
        }
    }
    if has_pending {
        DepState::Pending
    } else {
        DepState::Satisfied
    }
}

const MAX_PARALLEL_WORKERS: usize = 3;

fn norm_scope_path(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string()
}

fn is_ambiguous_scope_path(raw: &str) -> bool {
    let norm = norm_scope_path(raw);
    norm.is_empty()
        || norm == "."
        || norm.split('/').any(|seg| seg == ".." || seg == ".")
        || norm.contains(['*', '?', '[', ']'])
}

fn has_clear_scope(paths: &[String]) -> bool {
    !paths.is_empty() && paths.iter().all(|p| !is_ambiguous_scope_path(p))
}

fn paths_overlap(a: &str, b: &str) -> bool {
    let a = norm_scope_path(a);
    let b = norm_scope_path(b);
    a.is_empty()
        || b.is_empty()
        || a == "."
        || b == "."
        || a == b
        || a.starts_with(&format!("{b}/"))
        || b.starts_with(&format!("{a}/"))
}

fn any_paths_overlap(xs: &[String], ys: &[String]) -> bool {
    xs.iter().any(|x| ys.iter().any(|y| paths_overlap(x, y)))
}

fn is_read_only_task(task: &OrchestratorSubtask) -> bool {
    matches!(task.role.as_str(), "researcher" | "verifier")
        && task.writes.is_empty()
        && !task.has_side_effects
}

fn is_write_task(task: &OrchestratorSubtask) -> bool {
    !is_read_only_task(task) && task.role != "researcher"
}

fn no_running_write_tasks(run: &OrchestratorRun) -> bool {
    !run.subtasks
        .iter()
        .any(|t| t.status == "running" && is_write_task(t))
        && !run
            .parallel_workers
            .iter()
            .any(|(idx, _, _)| run.subtasks.get(*idx).is_some_and(is_write_task))
}

fn no_active_write_tasks(run: &OrchestratorRun) -> bool {
    !run.subtasks
        .iter()
        .any(|t| matches!(t.status.as_str(), "pending" | "running") && is_write_task(t))
        && !run
            .parallel_workers
            .iter()
            .any(|(idx, _, _)| run.subtasks.get(*idx).is_some_and(is_write_task))
}

fn tasks_compatible(
    a: &OrchestratorSubtask,
    b: &OrchestratorSubtask,
    can_isolate_writes: bool,
) -> bool {
    if a.has_side_effects
        || b.has_side_effects
        || (a.role == "researcher" && !a.writes.is_empty())
        || (b.role == "researcher" && !b.writes.is_empty())
    {
        return false;
    }
    if a.shared_resources
        .iter()
        .any(|r| b.shared_resources.iter().any(|r2| r.trim() == r2.trim()))
    {
        return false;
    }
    match (is_read_only_task(a), is_read_only_task(b)) {
        (true, true) => true,
        (true, false) => {
            can_isolate_writes
                && has_clear_scope(&b.writes)
                && has_clear_scope(&a.reads)
                && has_clear_scope(&b.reads)
                && !any_paths_overlap(&a.reads, &b.writes)
        }
        (false, true) => {
            can_isolate_writes
                && has_clear_scope(&a.writes)
                && has_clear_scope(&b.reads)
                && has_clear_scope(&a.reads)
                && !any_paths_overlap(&b.reads, &a.writes)
        }
        (false, false) => {
            can_isolate_writes
                && has_clear_scope(&a.writes)
                && has_clear_scope(&b.writes)
                && has_clear_scope(&a.reads)
                && has_clear_scope(&b.reads)
                && !any_paths_overlap(&a.writes, &b.writes)
                && !any_paths_overlap(&a.writes, &b.reads)
                && !any_paths_overlap(&b.writes, &a.reads)
        }
    }
}

fn is_git_worktree_clean(cwd: &str) -> bool {
    let Ok(out) = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-C", cwd, "status", "--porcelain", "-z"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    out.stdout
        .split(|&b| b == 0)
        .filter(|entry| entry.len() >= 4)
        .all(|entry| {
            let path = &entry[3..];
            path.starts_with(b".chiasma/") || path == b".chiasma"
        })
}

fn create_parallel_implementer_worktree(
    state: &DesktopAppState,
    run: &OrchestratorRun,
    pw_sid: &str,
    title: &str,
) -> Result<ParallelWorktreeInfo, String> {
    let mgr = state.worktree_mgr_for_repo(Some(&run.repo));
    if !mgr.is_git_work_tree() || !mgr.branch_exists(&run.branch) {
        return Err("並列実装用のGitワークツリーを準備できません".into());
    }
    let spec = mgr.compute_worktree_spec(pw_sid, title, &run.branch);
    let wt = mgr
        .ensure_worktree(&spec)
        .map_err(|e| format!("並列ワークツリーを作成できません: {e:?}"))?;
    DesktopAppState::provision_worktree_skills_and_deps(
        Path::new(&run.repo),
        Path::new(&wt.path),
        &mgr,
        "auto",
    );
    Ok(ParallelWorktreeInfo {
        path: wt.path,
        branch: wt.branch,
        repo: run.repo.clone(),
    })
}

fn cleanup_parallel_worktree(state: &DesktopAppState, info: &ParallelWorktreeInfo) {
    let mgr = state.worktree_mgr_for_repo(Some(&info.repo));
    let _ = mgr.remove_worktree(&info.path, true);
    let _ = agent_kanban_core::worktree::WorktreeManager::run_git(
        mgr.repo_root(),
        &["branch", "-D", &info.branch],
    );
}

fn path_within_scope(changed_file: &str, scope: &str) -> bool {
    let f = norm_scope_path(changed_file);
    let s = norm_scope_path(scope);
    !f.is_empty() && (s.is_empty() || s == "." || f == s || f.starts_with(&format!("{s}/")))
}

fn parent_matches_run_branch(parent_cwd: &str, expected_branch: &str) -> Result<(), String> {
    if expected_branch.trim().is_empty() {
        return Err("親ブランチ名が空のため並列統合できません。".into());
    }
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-C", parent_cwd, "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .map_err(|e| format!("親ブランチの確認に失敗しました: {e}"))?;
    if !out.status.success() {
        return Err("親ブランチの確認に失敗しました。".into());
    }
    let actual = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if actual != expected_branch.trim() {
        return Err(format!(
            "親worktreeのブランチが一致しないため統合を中止しました (expected={expected_branch}, actual={actual})"
        ));
    }
    Ok(())
}

fn isolated_matches_expected_branch(info: &ParallelWorktreeInfo) -> Result<(), String> {
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-C", &info.path, "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .map_err(|e| format!("隔離worktreeのHEADブランチ確認に失敗しました: {e}"))?;
    if !out.status.success() {
        return Err("隔離worktreeのHEADブランチ確認に失敗しました。".into());
    }
    let actual = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if actual == "HEAD" {
        return Err(format!(
            "隔離worktreeがdetached HEADになっているため統合を中止しました（予定ブランチ: {}, パス: {}）",
            info.branch, info.path
        ));
    }
    if actual != info.branch {
        return Err(format!(
            "隔離worktreeのブランチが一致しないため統合を中止しました (expected={}, actual={actual}, パス: {})",
            info.branch, info.path
        ));
    }
    Ok(())
}

fn worktree_has_unintegrated_changes(parent_cwd: &str, info: &ParallelWorktreeInfo) -> bool {
    if !Path::new(&info.path).exists() {
        return false;
    }
    if isolated_matches_expected_branch(info).is_err() || !is_git_worktree_clean(&info.path) {
        return true;
    }
    let ahead = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-C", parent_cwd, "rev-list", "--count", &format!("HEAD..{}", info.branch)])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok());
    // Treat git query failure conservatively as true so unverified work is never force-deleted.
    ahead.is_none_or(|count| count > 0)
}

fn parse_diff_name_status_z(stdout: &[u8]) -> Result<Vec<String>, String> {
    let parts: Vec<&[u8]> = stdout.split(|&b| b == 0).filter(|p| !p.is_empty()).collect();
    let mut files = Vec::new();
    let mut idx = 0;
    while idx < parts.len() {
        let status = std::str::from_utf8(parts[idx])
            .map_err(|_| "並列変更範囲のステータス解析に失敗しました。".to_string())?;
        idx += 1;
        let path1 = parts
            .get(idx)
            .ok_or_else(|| "並列変更範囲のパス解析に失敗しました。".to_string())?;
        files.push(String::from_utf8_lossy(path1).into_owned());
        idx += 1;
        if status.starts_with('R') || status.starts_with('C') {
            let path2 = parts
                .get(idx)
                .ok_or_else(|| "並列変更範囲の移動先パス解析に失敗しました。".to_string())?;
            files.push(String::from_utf8_lossy(path2).into_owned());
            idx += 1;
        }
    }
    Ok(files)
}

fn integrate_parallel_worktree(
    state: &DesktopAppState,
    parent_cwd: &str,
    expected_branch: &str,
    info: &ParallelWorktreeInfo,
    task_title: &str,
    expected_writes: &[String],
    succeeded: bool,
) -> Result<(), String> {
    if !succeeded {
        if !worktree_has_unintegrated_changes(parent_cwd, info) {
            cleanup_parallel_worktree(state, info);
        }
        return Ok(());
    }
    let run_git = |cwd: &str, args: &[&str]| {
        std::process::Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-C", cwd])
            .args(args)
            .output()
    };
    parent_matches_run_branch(parent_cwd, expected_branch)?;
    isolated_matches_expected_branch(info)?;

    let status_out = run_git(&info.path, &["status", "--porcelain", "-z"])
        .map_err(|e| format!("並列worktreeの状態確認に失敗しました: {e}"))?;
    if !status_out.status.success() {
        return Err("並列worktreeの状態確認に失敗しました。".into());
    }
    let dirty = status_out
        .stdout
        .split(|&b| b == 0)
        .filter(|entry| entry.len() >= 4)
        .any(|entry| {
            let path = &entry[3..];
            !(path.starts_with(b".chiasma/") || path == b".chiasma")
        });
    if dirty {
        let add_ok = run_git(&info.path, &["add", "-A", "--", ".", ":!.chiasma"])
            .is_ok_and(|o| o.status.success());
        let commit_msg = format!("chiasma: {}", task_title.trim());
        let commit_ok = add_ok
            && run_git(
                &info.path,
                &[
                    "-c",
                    "user.name=Chiasma",
                    "-c",
                    "user.email=chiasma@local",
                    "commit",
                    "-m",
                    &commit_msg,
                ],
            )
            .is_ok_and(|o| o.status.success());
        if !commit_ok {
            return Err(format!(
                "並列サブタスクの変更をコミットできませんでした（ブランチ: {}, パス: {}）。",
                info.branch, info.path
            ));
        }
    }
    let ahead_out = run_git(
        parent_cwd,
        &["rev-list", "--count", &format!("HEAD..{}", info.branch)],
    )
    .map_err(|e| format!("並列ブランチの差分確認に失敗しました: {e}"))?;
    if !ahead_out.status.success() {
        return Err("並列ブランチの差分確認に失敗しました。".into());
    }
    let ahead = String::from_utf8_lossy(&ahead_out.stdout)
        .trim()
        .parse::<u64>()
        .map_err(|_| "並列ブランチのコミット数解析に失敗しました。".to_string())?;
    if ahead == 0 {
        cleanup_parallel_worktree(state, info);
        return Ok(());
    }
    if !expected_writes.is_empty() {
        let diff_out = run_git(
            parent_cwd,
            &[
                "-c",
                "core.quotePath=false",
                "diff",
                "--name-status",
                "-z",
                &format!("HEAD...{}", info.branch),
            ],
        )
        .map_err(|e| format!("並列変更範囲の確認に失敗しました: {e}"))?;
        if !diff_out.status.success() {
            return Err("並列変更範囲の確認に失敗しました。".into());
        }
        for file in parse_diff_name_status_z(&diff_out.stdout)? {
            if !expected_writes.iter().any(|w| path_within_scope(&file, w)) {
                return Err(format!(
                    "許可された変更範囲外のファイルが変更されたため統合を中止しました: {file}（ブランチ: {}, パス: {}）",
                    info.branch, info.path
                ));
            }
        }
    }
    if !is_git_worktree_clean(parent_cwd) {
        return Err(format!(
            "親worktreeに未コミットの変更があるため並列作業を安全に統合できません（ブランチ: {}, パス: {}）。",
            info.branch, info.path
        ));
    }
    let merge_ok = run_git(
        parent_cwd,
        &[
            "-c",
            "user.name=Chiasma",
            "-c",
            "user.email=chiasma@local",
            "merge",
            "--no-edit",
            &info.branch,
        ],
    )
    .is_ok_and(|o| o.status.success());
    if !merge_ok {
        let _ = run_git(parent_cwd, &["merge", "--abort"]);
        return Err(format!(
            "並列サブタスクの統合でコンフリクトが発生しました（ブランチ: {}, パス: {}）。",
            info.branch, info.path
        ));
    }
    cleanup_parallel_worktree(state, info);
    Ok(())
}

fn select_parallel_batch(
    run: &OrchestratorRun,
    ready_indices: &[usize],
    can_isolate_writes: bool,
) -> Vec<usize> {
    let active_indices: Vec<usize> = run.parallel_workers.iter().map(|(idx, _, _)| *idx).collect();
    let slots = MAX_PARALLEL_WORKERS.saturating_sub(active_indices.len());
    if slots == 0 {
        return Vec::new();
    }
    let mut selected: Vec<usize> = Vec::new();
    for &idx in ready_indices {
        if selected.len() >= slots {
            break;
        }
        let candidate = &run.subtasks[idx];
        let compatible_with_active = active_indices
            .iter()
            .filter_map(|&a_idx| run.subtasks.get(a_idx))
            .all(|active| tasks_compatible(candidate, active, can_isolate_writes));
        let compatible_with_selected = selected
            .iter()
            .all(|&s_idx| tasks_compatible(candidate, &run.subtasks[s_idx], can_isolate_writes));
        if compatible_with_active && compatible_with_selected {
            selected.push(idx);
        }
    }
    selected
}

fn format_verification_gate_summary(
    res: &agent_kanban_core::harness2::HarnessWorktreeVerificationResult,
) -> String {
    let status = if res.passed { "PASS" } else { "FAIL" };
    let header = format!("status={} cmd={}", status, res.script_checked);
    let tail_budget = if res.passed { 1200 } else { 1600 };
    let tail = agent_kanban_core::tail_utf8_bytes(res.output_tail.trim(), tail_budget);
    let mut parts = vec![header];
    if !res.passed {
        if let Some(reason) = res.findings.get(1).map(String::as_str).filter(|s| !s.trim().is_empty()) {
            let first_line = reason.lines().next().unwrap_or(reason).trim();
            if !first_line.is_empty() {
                parts.push(format!("reason={first_line}"));
            }
        }
        if res.has_conflicts {
            parts.push("conflicts=true".to_string());
        }
        let missing_diags: Vec<&str> = res
            .diagnostics
            .iter()
            .map(String::as_str)
            .filter(|diag| !tail.contains(*diag))
            .take(5)
            .collect();
        if !missing_diags.is_empty() {
            let joined = missing_diags.join("\n");
            let bounded_diags = agent_kanban_core::truncate_utf8_bytes(&joined, 600);
            parts.push(format!("diagnostics:\n{bounded_diags}"));
        }
    }
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    parts.join("\n")
}

fn compute_deterministic_verification_gate(
    state: &DesktopAppState,
    session_id: &str,
    title: &str,
    branch: &str,
    cwd: &str,
) -> Option<String> {
    let mgr = state.current_worktree_mgr();
    let ts = agent_kanban_core::now_iso8601_utc();
    let mut profile_snapshot = {
        let profile = lock_or_recover(&state.harness_profile);
        let has_scripts = profile
            .get_component(&agent_kanban_core::harness2::HarnessComponentKind::Scripts)
            .is_some_and(|c| !c.content.trim().is_empty());
        if !has_scripts {
            return None;
        }
        profile.clone()
    };
    let res = agent_kanban_core::harness2::Harness2Engine::verify_worktree_with_harness(
        &mut profile_snapshot,
        session_id,
        title,
        branch,
        cwd,
        &mgr,
        &ts,
    );
    Some(format_verification_gate_summary(&res))
}

fn has_verification_scripts(state: &DesktopAppState) -> bool {
    lock_or_recover(&state.harness_profile)
        .get_component(&agent_kanban_core::harness2::HarnessComponentKind::Scripts)
        .is_some_and(|c| !c.content.trim().is_empty())
}

fn needs_verification_gate(state: &DesktopAppState, run: &OrchestratorRun) -> bool {
    !run.is_direct_managed()
        && run.verification_gate_summary.is_empty()
        && run.subtasks.iter().any(|t| t.role == "implementer" && t.status == "completed")
        && std::path::Path::new(&run.cwd).join(".git").exists()
        && has_verification_scripts(state)
}

const REVIEW_SKIP_MAX_SUBTASK_SUMMARY_CHARS: usize = 4000;

fn append_formatted_subtask_summary(
    lines: &mut Vec<String>,
    title: &str,
    status: &str,
    raw_summary: &str,
) {
    let summary = raw_summary.trim();
    if summary.is_empty() {
        lines.push(format!("- **{title}** [{status}]"));
        return;
    }

    let bounded: std::borrow::Cow<'_, str> =
        if summary.chars().count() > REVIEW_SKIP_MAX_SUBTASK_SUMMARY_CHARS {
            let prefix: String = summary
                .chars()
                .take(REVIEW_SKIP_MAX_SUBTASK_SUMMARY_CHARS)
                .collect();
            std::borrow::Cow::Owned(format!("{}…（続きは個別ログ）", prefix.trim_end()))
        } else {
            std::borrow::Cow::Borrowed(summary)
        };

    let mut summary_lines = bounded.lines();
    if let Some(first_line) = summary_lines.next() {
        lines.push(format!("- **{title}** [{status}]: {first_line}"));
        for line in summary_lines {
            if line.is_empty() {
                lines.push(String::new());
            } else {
                lines.push(format!("  {line}"));
            }
        }
    }
}

fn format_review_skip_summary(
    run: &OrchestratorRun,
    changed_files: usize,
    changed_lines: u32,
) -> String {
    let gate_line = run
        .verification_gate_summary
        .trim()
        .lines()
        .next()
        .unwrap_or("status=PASS");
    let mut lines = vec![
        format!(
            "決定論的検証ゲートが通過し差分が小規模なため、全体レビューを省略して完了しました（{}、変更ファイル: {}件、変更行数: {}行）。",
            gate_line, changed_files, changed_lines
        ),
        String::new(),
        "### サブタスク結果".to_string(),
    ];
    for task in &run.subtasks {
        append_formatted_subtask_summary(&mut lines, &task.title, &task.status, &task.summary);
    }
    lines.join("\n")
}

struct ReviewSkipPrecheck {
    fp_verified_ids: std::collections::HashSet<String>,
    diff_stats: std::collections::HashMap<String, (usize, u32)>,
}

const REVIEW_SKIP_MAX_UNTRACKED_BYTES: u64 = 512 * 1024;

fn resolve_git_head(cwd: &str) -> Option<String> {
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-C", cwd, "rev-parse", "--verify", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!head.is_empty()).then_some(head)
}

fn is_ephemeral_diff_path(rel: &str) -> bool {
    rel.is_empty()
        || rel == ".chiasma"
        || rel.starts_with(".chiasma/")
        || rel == ".worktrees"
        || rel.starts_with(".worktrees/")
}

fn count_untracked_file_lines(path: &Path) -> Option<u32> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > REVIEW_SKIP_MAX_UNTRACKED_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    if bytes.is_empty() {
        return Some(0);
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count() as u32;
    Some(if bytes.last() == Some(&b'\n') { newlines } else { newlines.saturating_add(1) })
}

fn measure_run_diff_against_baseline(cwd: &str, baseline_head: &str) -> Option<(usize, u32)> {
    let baseline = baseline_head.trim();
    if baseline.is_empty() {
        return None;
    }
    let run_git = |args: &[&str]| {
        std::process::Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-C", cwd, "-c", "core.quotePath=false"])
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
    };
    let diff_out = run_git(&["diff", "--numstat", "-z", baseline])?;
    let mut files = std::collections::HashSet::new();
    let mut total_lines: u32 = 0;
    let mut tokens = diff_out.stdout.split(|&b| b == 0);
    while let Some(raw) = tokens.next() {
        if raw.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        let mut parts = line.splitn(3, '\t');
        let add_s = parts.next()?;
        let del_s = parts.next()?;
        let path_part = parts.next()?;
        let rel_path = if path_part.is_empty() {
            let _old = tokens.next()?;
            String::from_utf8_lossy(tokens.next()?).into_owned()
        } else {
            path_part.to_string()
        };
        if is_ephemeral_diff_path(&rel_path) {
            continue;
        }
        let add = add_s.parse::<u32>().ok()?;
        let del = del_s.parse::<u32>().ok()?;
        total_lines = total_lines.saturating_add(add).saturating_add(del);
        files.insert(rel_path);
    }

    let status_out = run_git(&["status", "--porcelain", "-z", "--untracked-files=all"])?;
    for entry in status_out.stdout.split(|&b| b == 0) {
        if entry.len() < 4 || !entry.starts_with(b"?? ") {
            continue;
        }
        let rel = String::from_utf8_lossy(&entry[3..]).into_owned();
        if is_ephemeral_diff_path(&rel) {
            continue;
        }
        let line_count = count_untracked_file_lines(&Path::new(cwd).join(&rel))?;
        total_lines = total_lines.saturating_add(line_count);
        files.insert(rel);
    }
    Some((files.len(), total_lines))
}

/// Returns a synthesized `review_summary` when the deterministic verification gate passed on a
/// small, single-round diff and no interactive decision or manual review is needed.
/// Runs strictly in-memory using precomputed fingerprint and diff stats from `tick()`.
fn compute_review_skip_summary(
    state: &DesktopAppState,
    run: &OrchestratorRun,
    precheck: Option<&ReviewSkipPrecheck>,
) -> Option<String> {
    let precheck = precheck?;
    if !run.skip_review_on_pass
        || run.manual_review_requested
        || run.is_direct_managed()
        || run.rounds > 0
        || !run.answer.trim().is_empty()
        || run.consecutive_same_failures > 0
        || !run.last_error.trim().is_empty()
        || run.requires_user_decision
        || !run.question.trim().is_empty()
        || run.submissions.iter().any(pending_question)
        || run.activity.iter().any(|a| a.phase == "review")
        || run.review_baseline_head.trim().is_empty()
    {
        return None;
    }
    if run.subtasks.is_empty() || !run.subtasks.iter().all(|t| t.status == "completed") {
        return None;
    }
    let gate_header = run
        .verification_gate_summary
        .trim_start()
        .lines()
        .next()
        .unwrap_or("");
    if !has_verification_scripts(state)
        || !gate_header.starts_with("status=PASS")
        || gate_header.contains("cmd=git diff --check")
        || run.verification_gate_fingerprint.is_empty()
        || !precheck.fp_verified_ids.contains(&run.id)
    {
        return None;
    }
    let &(changed_files, changed_lines) = precheck.diff_stats.get(&run.id)?;
    if changed_files > REVIEW_SKIP_MAX_CHANGED_FILES || changed_lines > REVIEW_SKIP_MAX_CHANGED_LINES {
        return None;
    }
    Some(format_review_skip_summary(run, changed_files, changed_lines))
}

const PLAN_SKIP_MAX_OBJECTIVE_CHARS: usize = 240;
const PLAN_SKIP_MAX_OBJECTIVE_LINES: usize = 4;

fn is_bullet_or_numbered_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || trimmed.starts_with("・")
    {
        return true;
    }
    if trimmed.chars().next().is_some_and(|first| ('①'..='⑳').contains(&first)) {
        return true;
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'(') {
        i = 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        return i > 1 && bytes.get(i) == Some(&b')');
    }
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    i > 0
        && matches!(bytes.get(i), Some(b'.' | b')'))
        && bytes.get(i + 1).is_some_and(u8::is_ascii_whitespace)
}

fn has_multiple_enumerated_tasks(text: &str) -> bool {
    if text.lines().filter(|l| is_bullet_or_numbered_line(l)).count() >= 2 {
        return true;
    }
    (text.contains("1. ") && text.contains("2. "))
        || (text.contains("1) ") && text.contains("2) "))
        || (text.contains("(1)") && text.contains("(2)"))
        || (text.contains('①') && text.contains('②'))
}

fn should_skip_plan_fast_path(run: &OrchestratorRun) -> bool {
    if !run.skip_plan_when_simple
        || run.is_direct_managed()
        || run.managed_by != "orchestrator"
        || run.rounds != 0
        || !run.subtasks.is_empty()
        || run
            .activity
            .iter()
            .any(|a| matches!(a.phase.as_str(), "plan" | "review"))
        || !run.image_paths.is_empty()
        || !run.answer.trim().is_empty()
        || !run.submissions.is_empty()
        || run.approval == "plan_only"
    {
        return false;
    }
    let trimmed = run.objective.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= PLAN_SKIP_MAX_OBJECTIVE_CHARS
        && trimmed.lines().count() <= PLAN_SKIP_MAX_OBJECTIVE_LINES
        && !has_multiple_enumerated_tasks(trimmed)
}

fn prepare_fast_path_subtask(run: &mut OrchestratorRun) {
    let trimmed = run.objective.trim();
    let title = if run.title.trim().is_empty() {
        truncate_utf8_bytes(trimmed, 48).to_string()
    } else {
        run.title.trim().to_string()
    };
    run.plan_summary.clear();
    run.subtasks = vec![OrchestratorSubtask {
        id: "subtask-1".into(),
        title,
        role: "implementer".into(),
        prompt: trimmed.to_string(),
        status: "pending".into(),
        summary: String::new(),
        source: Some(SubtaskSource::Plan),
        context_from: None,
        writes: Vec::new(),
        reads: Vec::new(),
        shared_resources: Vec::new(),
        has_side_effects: true,
    }];
    run.active_subtask_idx = 0;
    run.status = "ready_subtask".into();
    run.updated_at = next_rev();
}

#[expect(clippy::cognitive_complexity, reason = "ready_subtask 状態遷移の切り出し")]
fn advance_ready_subtask(
    state: &DesktopAppState,
    run: &mut OrchestratorRun,
) -> Result<Vec<PendingOrchLaunch>, String> {
    if !run.parallel_workers.is_empty() {
        let mut still_running = Vec::new();
        for (task_idx, pw_sid, pw_pid) in std::mem::take(&mut run.parallel_workers) {
            if let Some(snap) = state.runner.snapshot(&pw_sid).filter(|s| {
                s.origin == SessionOrigin::OrchestratorWorker
                    && s.pid.map(u64::from) == Some(pw_pid)
            }) {
                if live(&snap) {
                    if run.phase_idle_timeout(&snap, 1200) {
                        let _ = state.runner.kill_session(&pw_sid);
                        let mut summary = "タイムアウトしました".to_string();
                        if let Some(info) = run.parallel_worktrees.get(&pw_sid).cloned() {
                            if worktree_has_unintegrated_changes(&run.cwd, &info) {
                                summary = format!(
                                    "{summary}\n未統合の並列作業を保全しました（ブランチ: {}, パス: {}）",
                                    info.branch, info.path
                                );
                            } else {
                                run.parallel_worktrees.remove(&pw_sid);
                                cleanup_parallel_worktree(state, &info);
                            }
                        }
                        run.record_failure_for_antithrash(&summary);
                        if let Some(task) = run.subtasks.get_mut(task_idx) {
                            task.status = "failed".into();
                            task.summary = summary;
                        }
                    } else {
                        still_running.push((task_idx, pw_sid, pw_pid));
                    }
                } else {
                    run.record_finished_activity(&snap);
                    let mut summary = worker_report(&snap);
                    let mut succeeded = snap.status == SessionStatus::Completed;
                    if let Some(error) = worker_failure(&snap) {
                        state.record_model_cooldown_for_session(
                            &pw_sid,
                            &run.worker_agent,
                            &run.worker_model,
                            error,
                            "",
                        );
                        summary = if summary.is_empty() {
                            error.to_string()
                        } else {
                            format!("{error}\n{summary}")
                        };
                    }
                    if let Some(wt_info) = run.parallel_worktrees.get(&pw_sid).cloned() {
                        let (title, expected_writes) = run.subtasks.get(task_idx).map_or_else(
                            || (String::new(), Vec::new()),
                            |t| (t.title.clone(), t.writes.clone()),
                        );
                        match integrate_parallel_worktree(
                            state,
                            &run.cwd,
                            &run.branch,
                            &wt_info,
                            &title,
                            &expected_writes,
                            succeeded,
                        ) {
                            Ok(()) => {
                                if succeeded || !worktree_has_unintegrated_changes(&run.cwd, &wt_info) {
                                    run.parallel_worktrees.remove(&pw_sid);
                                }
                            }
                            Err(merge_err) => {
                                succeeded = false;
                                summary = if summary.is_empty() {
                                    merge_err
                                } else {
                                    format!("{merge_err}\n{summary}")
                                };
                            }
                        }
                    }
                    if succeeded {
                        run.reset_antithrash();
                    } else {
                        run.record_failure_for_antithrash(&summary);
                    }
                    if let Some(task) = run.subtasks.get_mut(task_idx) {
                        task.status = if succeeded { "completed" } else { "failed" }.into();
                        task.summary = summary;
                    }
                }
            } else if pw_pid == 0 || run.started_at == 0 {
                let mut preserved = None;
                if let Some(wt_info) = run.parallel_worktrees.get(&pw_sid).cloned() {
                    preserved = Some(format!(
                        "再起動後に並列ワーカーのプロセス終了を確認できないため、未統合の並列作業を保全しました（ブランチ: {}, パス: {}）",
                        wt_info.branch, wt_info.path
                    ));
                }
                if let Some(task) = run.subtasks.get_mut(task_idx) {
                    task.status = "failed".into();
                    if let Some(notice) = preserved {
                        task.summary = notice;
                    }
                }
            } else if process_alive_since(pw_pid, run.started_at) {
                still_running.push((task_idx, pw_sid, pw_pid));
            } else {
                let mut preserved = None;
                if let Some(wt_info) = run.parallel_worktrees.get(&pw_sid).cloned() {
                    if worktree_has_unintegrated_changes(&run.cwd, &wt_info) {
                        preserved = Some(format!(
                            "再起動前に中断された並列作業の未統合変更を保全しました（ブランチ: {}, パス: {}）",
                            wt_info.branch, wt_info.path
                        ));
                    } else {
                        run.parallel_worktrees.remove(&pw_sid);
                        cleanup_parallel_worktree(state, &wt_info);
                    }
                }
                if let Some(task) = run.subtasks.get_mut(task_idx) {
                    if let Some(notice) = preserved {
                        task.status = "failed".into();
                        task.summary = notice;
                    } else if task.status == "running" {
                        task.status = "pending".into();
                    }
                }
            }
        }
        run.parallel_workers = still_running;
    }
    if run.parallel_workers.is_empty() && !run.parallel_worktrees.is_empty() {
        let stale_keys: Vec<String> = run
            .parallel_worktrees
            .iter()
            .filter(|(_, info)| !worktree_has_unintegrated_changes(&run.cwd, info))
            .map(|(k, _)| k.clone())
            .collect();
        for k in stale_keys {
            if let Some(info) = run.parallel_worktrees.remove(&k) {
                cleanup_parallel_worktree(state, &info);
            }
        }
    }

    if state.runner.session_busy(&run.session_id)
        || state.goals.has_active_run_in(Some(&run.session_id))
    {
        return Ok(Vec::new());
    }

    // Propagate failed upstream dependencies without launching downstream tasks.
    loop {
        let mut cascaded = false;
        for idx in 0..run.subtasks.len() {
            if run.subtasks[idx].status != "pending" {
                continue;
            }
            match subtask_dep_state(&run.subtasks, idx) {
                DepState::Failed => {
                    run.subtasks[idx].status = "failed".into();
                    run.subtasks[idx].summary =
                        "先行タスクが失敗したためスキップされました。".into();
                    cascaded = true;
                }
                DepState::Invalid => {
                    return Err("不正な依存関係が指定されているため、サブタスクを開始できません。".into());
                }
                DepState::Satisfied | DepState::Pending => {}
            }
        }
        if !cascaded {
            break;
        }
    }

    let ready_indices: Vec<usize> = run
        .subtasks
        .iter()
        .enumerate()
        .filter(|(idx, st)| {
            st.status == "pending"
                && subtask_dep_state(&run.subtasks, *idx) == DepState::Satisfied
        })
        .map(|(i, _)| i)
        .collect();

    if ready_indices.is_empty() {
        if !run.parallel_workers.is_empty() {
            return Ok(Vec::new());
        }
        if run.subtasks.iter().any(|st| st.status == "pending") {
            return Err("サブタスクの依存関係が循環しているため開始できません。".into());
        }
        run.status = "ready_review".into();
        return Ok(Vec::new());
    }

    let mgr = state.worktree_mgr_for_repo(Some(&run.repo));
    let approval_allows_parallel = run.runs_unattended()
        || matches!(run.approval.as_str(), "auto_approve" | "full_auto");
    let can_isolate_writes = approval_allows_parallel
        && mgr.is_git_work_tree()
        && mgr.branch_exists(&run.branch)
        && parent_matches_run_branch(&run.cwd, &run.branch).is_ok()
        && is_git_worktree_clean(&run.cwd);
    let batch = {
        let selected = select_parallel_batch(run, &ready_indices, can_isolate_writes);
        if !approval_allows_parallel {
            selected.into_iter().take(1).collect()
        } else {
            selected
        }
    };

    if !run.parallel_workers.is_empty() || batch.len() > 1 {
        let mut launches: Vec<PendingOrchLaunch> = Vec::new();
        for idx in batch {
            let sub = &run.subtasks[idx];
            let pw_sid = if run.activity.iter().any(|a| a.task_id == sub.id) {
                format!("{}-w-{}-{}", run.id, sub.id, run.activity.len() + launches.len())
            } else {
                format!("{}-w-{}", run.id, sub.id)
            };
            let read_only = is_read_only_task(sub) || sub.role == "researcher";
            let appr = if sub.role == "researcher" {
                "plan_only".to_string()
            } else if run.approval.trim().is_empty() {
                "ask_permission".to_string()
            } else {
                run.approval.clone()
            };
            let (cwd, approval, isolated_wt) = if read_only {
                (run.cwd.clone(), appr, None)
            } else {
                let info = match create_parallel_implementer_worktree(state, run, &pw_sid, &sub.title) {
                    Ok(info) => info,
                    Err(err) => {
                        for prev in launches {
                            if let OrchLaunchKind::ParallelWorker {
                                isolated_wt: Some(prev_info),
                                ..
                            } = prev.kind
                            {
                                if worktree_has_unintegrated_changes(&run.cwd, &prev_info) {
                                    run.parallel_worktrees.insert(prev.sid, prev_info);
                                } else {
                                    cleanup_parallel_worktree(state, &prev_info);
                                }
                            }
                        }
                        return Err(err);
                    }
                };
                (info.path.clone(), appr, Some(info))
            };
            let prompt = worker_prompt(run, sub);
            launches.push(PendingOrchLaunch {
                run_id: run.id.clone(),
                session_id: run.session_id.clone(),
                expected_status: run.status.clone(),
                answer_len: run.answer.len(),
                agent: run.worker_agent.clone(),
                model: run.worker_model.clone(),
                cwd,
                sid: pw_sid,
                prompt,
                approval,
                unattended: run.runs_unattended(),
                resume_id: None,
                image_paths: run.image_paths.clone(),
                subagent_model: native_model(
                    state,
                    &run.worker_agent,
                    &run.worker_agent,
                    &run.worker_model,
                ),
                origin: SessionOrigin::OrchestratorWorker,
                resident_prompt: None,
                harness_mode: HarnessMode::from_str_opt(Some(&run.harness_mode)),
                chiasma_mcp_only: false,
                kind: OrchLaunchKind::ParallelWorker {
                    task_idx: idx,
                    isolated_wt,
                },
            });
        }
        return Ok(launches);
    }

    let next_idx = ready_indices[0];
    let sub = &run.subtasks[next_idx];
    let approval = if sub.role == "researcher" {
        "plan_only"
    } else if run.approval.trim().is_empty() {
        "ask_permission"
    } else {
        run.approval.as_str()
    };
    let prompt = worker_prompt(run, sub);
    Ok(vec![PendingOrchLaunch {
        run_id: run.id.clone(),
        session_id: run.session_id.clone(),
        expected_status: run.status.clone(),
        answer_len: run.answer.len(),
        agent: run.worker_agent.clone(),
        model: run.worker_model.clone(),
        cwd: run.cwd.clone(),
        sid: run.session_id.clone(),
        prompt,
        approval: approval.to_string(),
        unattended: run.runs_unattended(),
        resume_id: None,
        image_paths: run.image_paths.clone(),
        subagent_model: native_model(
            state,
            &run.worker_agent,
            &run.worker_agent,
            &run.worker_model,
        ),
        origin: SessionOrigin::OrchestratorWorker,
        resident_prompt: None,
        harness_mode: HarnessMode::from_str_opt(Some(&run.harness_mode)),
        chiasma_mcp_only: false,
        kind: OrchLaunchKind::Worker { task_idx: next_idx },
    }])
}

#[cfg(test)]
fn advance_or_plan(
    state: &DesktopAppState,
    run: &mut OrchestratorRun,
    orphan_alive: bool,
) -> Result<Vec<PendingOrchLaunch>, String> {
    advance_or_plan_with_precheck(state, run, orphan_alive, None)
}

#[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
fn advance_or_plan_with_precheck(
    state: &DesktopAppState,
    run: &mut OrchestratorRun,
    orphan_alive: bool,
    review_precheck: Option<&ReviewSkipPrecheck>,
) -> Result<Vec<PendingOrchLaunch>, String> {
    match run.status.as_str() {
        "planning" => {
            if run.submissions.iter().any(pending_question) {
                return Ok(Vec::new());
            }
            if run.wait_for_direct_turn {
                if let Some(snapshot) = state.runner.snapshot(&run.session_id)
                    .filter(|snapshot| snapshot.origin == SessionOrigin::Direct)
                {
                    if live(&snapshot) {
                        return Ok(Vec::new());
                    }
                    let report = worker_report(&snapshot);
                    if !report.is_empty() && !run.conversation_history.contains(&report) {
                        run.conversation_history.push_str("\n直前の通常会話の結果:\n");
                        run.conversation_history.push_str(&report);
                    }
                }
                run.wait_for_direct_turn = false;
            }
            if state
                .runner
                .snapshot(&run.planner_sid())
                .as_ref()
                .map(live)
                .unwrap_or(false)
            {
                return Ok(Vec::new());
            }
            if should_skip_plan_fast_path(run) {
                prepare_fast_path_subtask(run);
                return advance_ready_subtask(state, run);
            }
            let planner_model = resolve_turn_model(
                state,
                &run.orchestrator_agent,
                &run.orchestrator_model,
                !should_escalate_planner(run),
            );
            let (prompt, resume_id, resident_prompt) = resolve_planner_session_reuse(
                state,
                run,
                &run.orchestrator_agent,
                &planner_model,
                plan_prompt,
            );
            return Ok(vec![PendingOrchLaunch {
                run_id: run.id.clone(),
                session_id: run.session_id.clone(),
                expected_status: run.status.clone(),
                answer_len: run.answer.len(),
                agent: run.orchestrator_agent.clone(),
                model: planner_model,
                cwd: run.cwd.clone(),
                sid: run.planner_sid(),
                prompt,
                approval: "plan_only".into(),
                unattended: run.runs_unattended(),
                resume_id,
                image_paths: run.image_paths.clone(),
                subagent_model: native_model(
                    state,
                    &run.orchestrator_agent,
                    &run.worker_agent,
                    &run.worker_model,
                ),
                origin: SessionOrigin::Managed,
                resident_prompt,
                harness_mode: HarnessMode::from_str_opt(Some(&run.harness_mode)),
                chiasma_mcp_only: true,
                kind: OrchLaunchKind::Planner,
            }]);
        }
        "planning_active" => {
            let Some(json) = planner_result(state, run, "plan", "subtasks", "planning", orphan_alive)? else {
                return Ok(Vec::new());
            };
            let mode = text(&json, "mode").trim();
            let empty_subtasks = json
                .get("subtasks")
                .and_then(J::as_array)
                .is_none_or(|items| items.is_empty());
            let question = text(&json, "question").trim().to_string();
            let summary = text(&json, "summary").trim().to_string();
            if mode == "direct" || (mode.is_empty() && empty_subtasks && question.is_empty()) {
                run.plan_summary.clear();
                run.subtasks.clear();
                run.active_subtask_idx = 0;
                run.review_summary = if summary.is_empty() {
                    "確認が完了しました。".into()
                } else {
                    summary
                };
                run.status = "complete".into();
                run.updated_at = next_rev();
            } else if mode == "needs_input" || (empty_subtasks && !question.is_empty()) {
                run.subtasks.clear();
                run.active_subtask_idx = 0;
                if !summary.is_empty() {
                    run.plan_summary = summary;
                }
                run.question = if question.is_empty() {
                    "Orchestrator から確認が必要です。続行方針を入力してください。".into()
                } else {
                    question
                };
                run.requires_user_decision = true;
                run.status = "needs_input".into();
                run.updated_at = next_rev();
            } else {
                let planned = parse_plan(run, &json, SubtaskSource::Plan)?;
                run.subtasks = planned;
                run.active_subtask_idx = 0;
                run.status = "ready_subtask".into();
                run.updated_at = next_rev();
            }
        }
        "ready_subtask" => return advance_ready_subtask(state, run),
        "executing_subtask" => {
            let Some(snap) = state
                .runner
                .snapshot(&run.session_id)
                .filter(|snap| {
                    snap.origin == SessionOrigin::OrchestratorWorker
                        && snap.pid.map(u64::from) == Some(run.worker_pid)
                })
            else {
                if run.recover_finished_subtask() {
                    return Ok(Vec::new());
                }
                if orphan_alive {
                    if run.started_at == 0 || now().saturating_sub(run.started_at) >= 1200 {
                        return Err("再起動前の作業プロセスの終了を確認できません。状態を確認して再開してください。".into());
                    }
                    return Ok(Vec::new());
                }
                if run.plan_replaced_during_worker {
                    run.plan_replaced_during_worker = false;
                    run.worker_pid = 0;
                    run.active_subtask_idx = 0;
                    run.status = "ready_subtask".into();
                    return Ok(Vec::new());
                }
                let task = run.subtasks.get_mut(run.active_subtask_idx)
                    .filter(|task| task.status == "running")
                    .ok_or("再開するサブタスクを特定できませんでした")?;
                task.status = "pending".into();
                run.worker_pid = 0;
                run.status = "ready_subtask".into();
                return Ok(Vec::new());
            };
            if live(&snap) {
                if run.phase_idle_timeout(&snap, 1200) {
                    let _ = state.runner.kill_session(&run.session_id);
                    run.finish_subtask(false, "タイムアウトしました".into());
                }
                return Ok(Vec::new());
            }
            run.record_finished_activity(&snap);
            if run.plan_replaced_during_worker {
                run.plan_replaced_during_worker = false;
                run.worker_pid = 0;
                run.active_subtask_idx = 0;
                run.status = "ready_subtask".into();
                run.updated_at = next_rev();
                return advance_ready_subtask(state, run);
            }
            let mut summary = worker_report(&snap);
            let succeeded = snap.status == SessionStatus::Completed;
            if let Some(error) = worker_failure(&snap) {
                run.record_failure_for_antithrash(error);
                state.record_model_cooldown_for_session(
                    &run.session_id,
                    &run.worker_agent,
                    &run.worker_model,
                    error,
                    "",
                );
                let classified =
                    agent_kanban_core::context_spine::RateLimitClassifier::classify_failure(
                        error,
                        "",
                        crate::now_epoch_secs(),
                    );
                let is_limit = matches!(
                    classified,
                    agent_kanban_core::context_spine::ClassifiedFailure::QuotaExhausted { .. }
                        | agent_kanban_core::context_spine::ClassifiedFailure::RateLimited { .. }
                        | agent_kanban_core::context_spine::ClassifiedFailure::Overloaded
                );
                if (is_limit || run.consecutive_same_failures >= 2)
                    && run.limit_policy == "auto_failover"
                {
                    let fallback = state.get_toolchains().into_iter().find(|t| {
                        t.available
                            && matches!(t.id.as_str(), "claude_code" | "codex" | "antigravity")
                            && t.id != run.worker_agent
                            && state.is_model_in_cooldown(&t.id, "").is_none()
                    });
                    if let Some(fb) = fallback {
                        run.worker_agent = fb.id;
                        run.worker_model.clear();
                        if let Some(task) = run.subtasks.get_mut(run.active_subtask_idx) {
                            task.status = "pending".into();
                        }
                        run.worker_pid = 0;
                        run.status = "ready_subtask".into();
                        return Ok(Vec::new());
                    }
                }
                summary = if summary.is_empty() {
                    error.to_string()
                } else {
                    format!("{error}\n{summary}")
                };
            } else if succeeded {
                run.reset_antithrash();
            } else {
                run.record_failure_for_antithrash(&summary);
            }
            run.finish_subtask(succeeded, summary);
        }
        "ready_review" => {
            if needs_verification_gate(state, run) {
                return Ok(Vec::new());
            }
            if let Some(skip_summary) = compute_review_skip_summary(state, run, review_precheck) {
                metrics::event(
                    "orchestrator.review_skipped",
                    metrics::Attrs::new().with(MetricKey::Run, metrics::Label::hashed(&run.id)),
                );
                run.review_summary = skip_summary;
                run.manual_review_requested = false;
                run.status = "complete".into();
                run.updated_at = next_rev();
                return Ok(Vec::new());
            }
            let planner = state.runner.snapshot(&run.planner_sid());
            if planner.as_ref().is_some_and(live) {
                return Ok(Vec::new());
            }
            let (review_agent, configured_review_model) = run.review_agent_and_model();
            let review_model = resolve_turn_model(
                state,
                &review_agent,
                &configured_review_model,
                !should_escalate_reviewer(run),
            );
            let (prompt, resume_id, resident_prompt) = resolve_planner_session_reuse(
                state,
                run,
                &review_agent,
                &review_model,
                review_prompt,
            );
            let reported_tasks = run.subtasks.iter()
                .filter(|task| matches!(task.status.as_str(), "completed" | "failed"))
                .map(|task| task.id.clone())
                .collect();
            return Ok(vec![PendingOrchLaunch {
                run_id: run.id.clone(),
                session_id: run.session_id.clone(),
                expected_status: run.status.clone(),
                answer_len: run.answer.len(),
                agent: review_agent.clone(),
                model: review_model,
                cwd: run.cwd.clone(),
                sid: run.planner_sid(),
                prompt,
                approval: "plan_only".into(),
                unattended: run.runs_unattended(),
                resume_id,
                image_paths: run.image_paths.clone(),
                subagent_model: native_model(
                    state,
                    &review_agent,
                    &run.worker_agent,
                    &run.worker_model,
                ),
                origin: SessionOrigin::Managed,
                resident_prompt,
                harness_mode: HarnessMode::from_str_opt(Some(&run.harness_mode)),
                chiasma_mcp_only: true,
                kind: OrchLaunchKind::Reviewer { reported_tasks },
            }]);
        }
        "reviewing" => {
            let Some(json) = planner_result(state, run, "review", "verdict", "ready_review", orphan_alive)? else {
                return Ok(Vec::new());
            };
            let verdict = text(&json, "verdict");
            let summary = text(&json, "summary").trim().to_string();
            let question = text(&json, "question").trim().to_string();
            if !summary.is_empty() {
                run.review_summary = summary;
            }
            run.pending_separate_sessions = accept_separate_sessions(run, &json);
            if verdict == "needs_input" {
                run.question = if question.is_empty() {
                    "Orchestrator から確認が必要です。続行方針を入力してください。".into()
                } else {
                    question
                };
                run.requires_user_decision = true;
                run.status = "needs_input".into();
                return Ok(Vec::new());
            }
            match verdict {
                "complete" if run.subtasks.iter().any(|task| task.status == "pending") => {
                    run.status = "ready_subtask".into();
                }
                "complete" => run.status = "complete".into(),
                "continue" => run.add_review_tasks(&json)?,
                _ => return Err("レビューの最終判定を取得できませんでした".into()),
            }
        }
        _ => {}
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
        thread,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    static ORCH_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    fn wait_until<T>(timeout: Duration, label: &str, mut probe: impl FnMut() -> Option<T>) -> T {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(val) = probe() {
                return val;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out after {:?} waiting for {label}",
                timeout
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn fixture() -> (PathBuf, DesktopAppState) {
        fixture_with_git(true)
    }

    fn fixture_with_git(init_git: bool) -> (PathBuf, DesktopAppState) {
        use std::os::unix::fs::PermissionsExt;
        let seq = ORCH_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "chiasma-test-orch-{}-{}-{}",
            std::process::id(),
            seq,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec![
                "-c",
                "user.name=QA",
                "-c",
                "user.email=qa@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "fixture",
            ],
        ]
        .into_iter()
        .filter(|_| init_git)
        {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        let script = root.join("orch_peer.py");
        fs::write(
            &script,
            r##"#!/usr/bin/env python3
import json, sys, pathlib, time
args = sys.argv[1:]
app_server = len(args) >= 2 and args[0] == "app-server" and args[1] == "--stdio"
readonly = ("-s" in args and "read-only" in args)
model = ""
prompt = ""
resumed = False
if app_server:
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        msg = json.loads(line)
        method = msg.get("method", "")
        if method == "initialize":
            print(json.dumps({"id": msg["id"], "result": {"userAgent": "codex-fixture"}}), flush=True)
        elif method in ("thread/start", "thread/resume"):
            resumed = (method == "thread/resume")
            params = msg.get("params", {})
            if params.get("sandbox") == "read-only":
                readonly = True
            model = params.get("model") or model
            tid = params.get("threadId") or "sub-thread"
            print(json.dumps({"id": msg["id"], "result": {"thread": {"id": tid}}}), flush=True)
        elif method == "turn/start":
            params = msg.get("params", {})
            if params.get("sandboxPolicy", {}).get("type") == "readOnly":
                readonly = True
            model = params.get("model") or model
            inp = params.get("input", [])
            if inp and isinstance(inp[0], dict):
                prompt = inp[0].get("text", "")
            images = [item.get("path", "") for item in inp if isinstance(item, dict) and item.get("type") == "localImage"]
            break
else:
    if "-m" in args:
        idx = args.index("-m")
        if idx + 1 < len(args):
            model = args[idx + 1]
    prompt = args[-1] if args else ""
    resumed = any(a in args[:-1] for a in ("resume", "--resume", "--fixture-resident"))
log_path = pathlib.Path(".orch-calls.jsonl")
def record(reply):
    with log_path.open("a") as f:
        f.write(json.dumps({"readonly": readonly, "model": model, "args": args if app_server else args[:-1], "images": images if app_server else [], "cwd": str(pathlib.Path.cwd()), "prompt": prompt, "reply": reply, "resumed": resumed}) + "\n")

emit = lambda v: print(json.dumps(v, ensure_ascii=False), flush=True)
def emit_msg(item_id, text):
    if app_server:
        emit({"method": "item/completed", "params": {"item": {"id": item_id, "type": "agentMessage", "text": text}}})
    else:
        emit({"type": "item.completed", "item": {"id": item_id, "type": "agent_message", "text": text}})
progress = "成果物 artifacts/auth-check.txt。検証 cargo test auth は成功。"
prior = "成果物 artifacts/compat.json。検証は2件成功。失敗理由: 旧APIがタイムアウト。"
duplicate = f"実装完了。\n\n{progress}\n\n次の担当へ引き継ぐ。"
correction = "訂正: 検証は1件成功。旧APIの互換性は未確認。"
def worker_messages(previous, final):
    for item_id, text in [("progress", previous), ("final", final)]:
        emit_msg(item_id, text)
if not app_server:
    emit({"type": "thread.started", "thread_id": "orch-thread" if readonly else "sub-thread"})
review_count = pathlib.Path(".orch-reviews")
selective = pathlib.Path(".orch-selective").exists()
if "サブタスクへ分解" in prompt:
    assert readonly
    answer = {
        "summary": "調査した上で軽量サブエージェントに実装を委譲します",
        "subtasks": [
            {"title": "既存コード調査", "role": "researcher", "prompt": "影響範囲を確認"},
            {"title": "モジュール実装", "role": "implementer", "prompt": "機能を追加する"},
        ],
    }
    if selective:
        for task in answer["subtasks"]:
            task["after"] = []
    if pathlib.Path(".report-overlap").exists():
        answer["subtasks"][1]["after"] = [1]
elif "今回の質問:" in prompt:
    assert readonly
    answer = "既存APIとの互換性を保つためです。"
elif "最終判定をJSONのみで返してください" in prompt:
    assert readonly
    n = (int(review_count.read_text()) if review_count.exists() else 0) + 1
    review_count.write_text(str(n))
    if n == 1:
        answer = {
            "verdict": "continue",
            "summary": "テスト検証サブタスクを追加します",
            "follow_up_subtasks": [
                {"title": "テスト検証", "role": "verifier", "prompt": "回帰テストを実行"}
            ],
            "question": "追加の検証項目があれば教えてください",
        }
    else:
        answer = {
            "verdict": "complete",
            "summary": "全サブタスクおよび検証が完了しました",
            "follow_up_subtasks": [],
            "question": "",
        }
    if pathlib.Path(".orch-follow-up").exists() and n == 3:
        assert "その修正にもう一件追加して" in prompt
        assert ("全サブタスクおよび検証が完了しました" in prompt) or resumed
        answer = {
            "verdict": "continue",
            "summary": "追加の検証を行います",
            "follow_up_subtasks": [
                {"title": "追加検証", "role": "verifier", "prompt": "追加の一件を検証", "after": [2]}
            ],
        }
    if selective and n == 1:
        answer["follow_up_subtasks"][0]["after"] = [2]
    if pathlib.Path(".orch-four-rounds").exists() and n <= 4:
        answer = {"verdict": "continue", "follow_up_subtasks": [
            {"role": "verifier", "title": f"確認項目{n}", "prompt": f"要件{n}の結果を検証する"}
        ]}
    if pathlib.Path(".orch-decision").exists():
        answer = {"verdict": "needs_input", "question": "どの環境を使いますか？"}
    if pathlib.Path(".orch-missing-followup").exists():
        answer["follow_up_subtasks"] = []
else:
    hold = pathlib.Path(".orch-hold-worker")
    for _ in range(500):
        if not hold.exists():
            break
        time.sleep(0.01)
    fail_marker = pathlib.Path(".orch-fail-worker")
    if fail_marker.exists():
        fail_marker.unlink()
        text = "API互換性は未検証"
        record(text)
        emit({"type": "item.completed", "item": {"id": "w1", "type": "agent_message", "text": text}})
        emit({"type": "turn.failed", "error": {"message": "fixture: authentication expired"}})
        sys.exit(1)
    if pathlib.Path(".report-overlap").exists():
        if "担当 [researcher]" in prompt:
            record(progress + duplicate)
            worker_messages(progress, duplicate)
            sys.exit(0)
        if "担当 [implementer]" in prompt:
            record(prior + correction)
            worker_messages(prior, correction)
            sys.exit(0)
    text = f"完了: {pathlib.Path.cwd()}"
    if selective:
        text = "調査の成果物 AGENTS.md" if "影響範囲を確認" in prompt else (
            "実装の成果物 src/auth.rs" if "機能を追加する" in prompt else "回帰テスト通過"
        )
    record(text)
    emit_msg("w1", text)
    if app_server:
        emit({"method": "turn/completed", "params": {"turn": {"id": "t1", "status": "completed", "durationMs": 1}}})
    sys.exit(0)

reply = answer if isinstance(answer, str) else json.dumps(answer, ensure_ascii=False)
record(reply)
emit({"type": "item.completed", "item": {"id": "o1", "type": "agent_message", "text": reply}})
"##,
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let state = DesktopAppState::new(root.to_str().unwrap());
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.available = true;
                tc.binary_path = Some(script.to_string_lossy().into_owned());
            }
        }
        (root, state)
    }

    fn pump(state: &DesktopAppState, pred: impl Fn(&OrchestratorRun) -> bool) -> OrchestratorRun {
        for _ in 0..1000 {
            state.orchestrator.tick(state);
            let run = lock_or_recover(&state.orchestrator.inner).records[0].clone();
            if pred(&run) {
                return run;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "orchestrator timed out: {:?}",
            lock_or_recover(&state.orchestrator.inner).records[0]
        );
    }

    const SUPPLEMENT: &str = "既存APIとの互換性を維持してください。";
    const MEASUREMENT_OBJECTIVE: &str = "認証キャッシュを追加してテストを通して\n\n追加指示:\n本番の認証結果を保存しないでください。\n\n追加指示:\n本番の認証結果を保存しないでください。\n\n追加指示:\n訂正: テスト用の認証結果だけ保存してください。";
    const CORRECTION: &str = "訂正: 互換性は公開APIだけが対象です。";

    fn add_supplement(state: &DesktopAppState, planned: &OrchestratorRun) {
        submit_supplement(state, planned, SUPPLEMENT);
    }

    fn submit_supplement(state: &DesktopAppState, planned: &OrchestratorRun, answer: &str) {
        state
            .orchestrator
            .action(state, &obj(vec![
                ("id", s(&planned.id)),
                ("action", s("resume")),
                ("answer", s(answer)),
            ]))
            .unwrap();
    }

    fn recorded_calls(run: &OrchestratorRun) -> Vec<J> {
        fs::read_to_string(Path::new(&run.cwd).join(".orch-calls.jsonl"))
            .unwrap()
            .lines()
            .map(|line| J::parse(line).unwrap())
            .collect()
    }

    #[test]
    fn session_and_isolated_spawn_pass_subagent_settings_to_the_cli() {
        let (root, state) = fixture();
        state.save_workspace_state_json(
            r#"{"quickSessions":[],"uiSessionState":{"executionConfig":{"orchestrator":{"worker":{"agent":"codex","modelId":"gpt-6-luna","effort":"low"}}}}}"#,
        ).unwrap();
        let route = |path, body| {
            let json = J::parse(&LocalBridgeServer::route_request(
                &state, "POST", path, body,
            ))
            .unwrap();
            assert_eq!(text(&json, "status"), "ok", "{}", json.to_json_string());
            json
        };
        let launch = |path, body| {
            let json = route(path, body);
            let cwd = PathBuf::from(text(&json, "worktree_path"));
            let sid = text(&json, "session_id");
            let snapshot = wait_until(Duration::from_secs(15), "session snapshot completion", || {
                state.runner.snapshot(sid).filter(|s| !live(s))
            });
            assert_eq!(snapshot.status, SessionStatus::Completed);
            let log = fs::read_to_string(cwd.join(".orch-calls.jsonl")).unwrap();
            let call = J::parse(log.lines().last().unwrap()).unwrap();
            assert_eq!(
                Path::new(text(&call, "cwd")).canonicalize().unwrap(),
                cwd.canonicalize().unwrap()
            );
            let execution_id = text(&json, "execution_id");
            if path != "/api/session/run" {
                assert!(!execution_id.is_empty());
                let record = J::parse(&state.read_subagent_execution(execution_id).unwrap()).unwrap();
                assert_eq!(text(&record, "status"), "completed");
                assert_eq!(text(&record, "external_session_id"), "sub-thread");
                assert_eq!(text(&record, "task_id"), sid);
                assert_eq!(number(&record, "pid"), number(&json, "pid"));
                assert!(!record.get("events").and_then(J::as_array).unwrap().is_empty());
            }
            (cwd, call)
        };
        let (parent_cwd, parent) = launch(
            "/api/session/run",
            r#"{"session_id":"parent","agent":"codex","model_id":"gpt-6-astra","effort":"high","worktree_mode":"current_branch"}"#,
        );
        assert_eq!(parent_cwd, root);
        assert_eq!(text(&parent, "model"), "gpt-6-astra");
        let parent_args = parent.get("args").unwrap().to_json_string();
        assert!(parent_args.contains(r#"model_reasoning_effort=\"high\""#));
        assert!(parent_args.contains(r#"agents.default_subagent_model=\"gpt-6-luna\""#));
        assert!(parent_args.contains(r#"agents.default_subagent_reasoning_effort=\"low\""#));

        let (manual_cwd, manual) = launch(
            "/api/subagent/spawn",
            r#"{"session_id":"manual-child","parent_session_id":"parent","prompt":"manual","effort":"medium"}"#,
        );
        let (mcp_cwd, mcp) = launch(
            "/mcp",
            r#"{"tool":"kanban_spawn_subagent","arguments":{"session_id":"mcp-child","parent_session_id":"parent","prompt":"delegated","model_id":"gpt-6-sol","effort":"high"}}"#,
        );
        assert!(manual_cwd.starts_with(root.join(".worktrees")));
        assert!(mcp_cwd.starts_with(root.join(".worktrees")));
        assert_ne!(manual_cwd, mcp_cwd);
        assert_eq!(text(&manual, "model"), "gpt-6-luna");
        assert_eq!(text(&mcp, "model"), "gpt-6-sol");
        assert!(manual
            .get("args")
            .unwrap()
            .to_json_string()
            .contains(r#"model_reasoning_effort=\"medium\""#));
        assert!(mcp
            .get("args")
            .unwrap()
            .to_json_string()
            .contains(r#"model_reasoning_effort=\"high\""#));
        assert!(!mcp
            .get("args")
            .unwrap()
            .to_json_string()
            .contains(r#"approval_policy=\"never\""#));

        // The MCP tool carries no approval_mode: a child of a full-auto parent runs full auto
        // instead of falling back to per-command approval cards.
        launch(
            "/api/session/run",
            r#"{"session_id":"auto-parent","agent":"codex","model_id":"gpt-6-astra","approval_mode":"auto_approve","worktree_mode":"current_branch"}"#,
        );
        let (_, auto_child) = launch(
            "/mcp",
            r#"{"tool":"kanban_spawn_subagent","arguments":{"session_id":"auto-child","parent_session_id":"auto-parent","prompt":"delegated"}}"#,
        );
        assert!(auto_child
            .get("args")
            .unwrap()
            .to_json_string()
            .contains(r#"approval_policy=\"never\""#));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn deduplication_preserves_a_reassertion_after_a_correction() {
        let mut run = OrchestratorRun::read(&obj(vec![
            ("id", s("orch-legacy")),
            ("session_id", s("sess-legacy")),
            ("objective", s("目的\n追加指示:\nA\n追加指示:\nA\n追加指示:\nB\n追加指示:\nA")),
            ("answer", s("最初の補足\n詳細")),
        ])).unwrap();
        run.add_answer("最初の補足\n詳細", false);
        run.add_answer("訂正\n補足", false);
        let mut run = OrchestratorRun::read(&run.json()).unwrap();
        run.add_answer("訂正\n補足", false);
        run.add_answer("最初の補足\n詳細", false);
        assert_eq!(run.answer, "最初の補足\n詳細\n訂正\n補足\n最初の補足\n詳細");
        let mut prompt = String::new();
        append_user_context(&mut prompt, &run, None);
        assert!(prompt.contains("目的\n追加指示:\nA\n追加指示:\nB\n追加指示:\nA\n"));
    }

    fn enable_acp_fixture(root: &Path, state: &DesktopAppState) {
        use std::os::unix::fs::PermissionsExt;

        let path = root.join("mock-agy");
        fs::write(&path, r#"#!/usr/bin/env python3
import json, pathlib, subprocess, sys, time

emit = lambda **message: print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)
received_objective = False
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        result = {"protocolVersion": 1}
    elif method == "session/new":
        result = {"sessionId": "fixture-planner"}
    elif method == "session/prompt":
        prompt = msg["params"]["prompt"][0]["text"]
        args = [str(pathlib.Path(__file__).with_name("orch_peer.py")), "-s", "read-only"]
        if received_objective:
            args.append("--fixture-resident")
        else:
            assert "認証キャッシュを追加" in prompt
            received_objective = True
        response = subprocess.check_output([*args, "--", prompt], text=True)
        reply = json.loads(response.splitlines()[-1])["item"]["text"]
        emit(method="session/update", params={"sessionId": "fixture-planner", "update": {
            "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": reply}
        }})
        hold = pathlib.Path(".orch-hold-review")
        for _ in range(1000):
            if not hold.exists():
                break
            time.sleep(0.01)
        result = {"stopReason": "end_turn"}
    else:
        result = {}
    emit(id=msg["id"], result=result)
"#).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let mut toolchains = lock_or_recover(&state.toolchains);
        let tool = toolchains.iter_mut().find(|tool| tool.id == "antigravity").unwrap();
        tool.available = true;
        tool.binary_path = Some(path.to_string_lossy().into_owned());
    }

    #[test]
    fn direct_turns_resume_only_the_direct_provider_session_after_orchestration() {
        use std::os::unix::fs::PermissionsExt;

        let (root, state) = fixture();
        let script = r#"#!/bin/sh
session_id='direct-claude'
while [ "$#" -gt 0 ]; do
    case "$1" in
        *"担当 ["*)
            session_id='worker-only'
            reply='worker finished'
            break
            ;;
    esac
    if [ "$1" = '--resume' ]; then
        [ "$2" = 'direct-claude' ] || exit 1
        reply='continued direct conversation'
        break
    fi
    shift
done
printf '{"type":"system","subtype":"init","session_id":"%s"}\n' "$session_id"
printf '{"type":"assistant","message":{"content":[{"type":"text","text":"%s"}]}}\n' "${reply:-started direct conversation}"
printf '%s\n' '{"type":"result","subtype":"success","is_error":false}'
"#;
        {
            let path = root.join("claude.sh");
            fs::write(&path, script).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            let mut toolchains = lock_or_recover(&state.toolchains);
            let tool = toolchains.iter_mut().find(|t| t.id == "claude_code").unwrap();
            tool.available = true;
            tool.binary_path = Some(path.to_string_lossy().into_owned());
        }

        let sid = "sess-orch-to-direct";
        // Exercise the same bridge routes used by the composer and its stream fallback.
        let direct_turn = |session: &str, expected: &str, resume: Option<&str>| {
            let mut request = vec![
                ("session_id", s(session)),
                ("title", s("mode-switch")),
                ("prompt", s("Reply with test text")),
                ("agent", s("claude_code")),
                ("base_branch", s("main")),
                ("worktree_dep_strategy", s("skip")),
            ];
            if let Some(id) = resume {
                request.push(("resume_external_session_id", s(id)));
            }
            let response = crate::server::LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/session/run",
                &obj(request).to_json_string(),
            );
            assert!(response.contains(r#""status":"ok""#), "{response}");
            let response = wait_until(Duration::from_secs(15), "stream completion", || {
                let r = crate::server::LocalBridgeServer::route_request(
                    &state,
                    "GET",
                    &format!("/api/session/stream/{session}?include_git=0"),
                    "",
                );
                (r.contains(r#""process_status":"completed""#)
                    || r.contains(r#""process_status":"failed""#))
                    .then_some(r)
            });
            assert!(
                response.contains(r#""process_status":"completed""#),
                "{response}"
            );
            assert_eq!(response.matches(&format!(r#""text":"{expected}""#)).count(), 1, "{response}");
            assert_eq!(response.matches(r#""kind":"agent_message""#).count(), 1, "{response}");
            assert_eq!(response.matches(r#""kind":"turn_completed""#).count(), 1, "{response}");
            assert!(response.contains(r#""direct":true"#), "{response}");
            assert!(
                response.contains(r#""externalSessionId":"direct-claude""#),
                "{response}"
            );
        };
        direct_turn(sid, "started direct conversation", None);
        direct_turn(sid, "continued direct conversation", None);

        let request = obj(vec![
            ("session_id", s(sid)),
            ("title", s("mode-switch")),
            ("prompt", s("Test switching modes")),
            ("orchestrator_agent", s("codex")),
            ("worker_agent", s("claude_code")),
            ("base_branch", s("main")),
        ]);
        state.orchestrator.create(&state, &request).unwrap();
        pump(&state, |run| run.status == "complete");
        let worker_stream = crate::server::LocalBridgeServer::route_request(
            &state, "GET", &format!("/api/session/stream/{sid}?include_git=0"), "",
        );
        assert!(worker_stream.contains(r#""direct":false"#), "{worker_stream}");
        assert!(worker_stream.contains(r#""externalSessionId":"worker-only""#), "{worker_stream}");

        direct_turn(sid, "continued direct conversation", Some("direct-claude"));
        direct_turn(sid, "continued direct conversation", None);
        direct_turn(sid, "started direct conversation", Some(""));
        direct_turn("sess-new-direct", "started direct conversation", None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn orchestrator_runs_in_the_project_folder_when_it_is_not_a_git_repository() {
        for mode in [None, Some("isolated_worktree")] {
            let (root, state) = fixture_with_git(false);
            let mut items = vec![
                ("session_id", s("plain-folder")),
                ("prompt", s("実装して")),
                ("orchestrator_agent", s("codex")),
                ("worker_agent", s("codex")),
                ("base_branch", s("main")),
            ];
            if let Some(mode) = mode {
                items.push(("worktree_mode", s(mode)));
            }
            let created = state.orchestrator.create(&state, &obj(items)).unwrap();
            assert_eq!(
                fs::canonicalize(text(&created, "worktree_path")).unwrap(),
                fs::canonicalize(&root).unwrap()
            );
            assert!(!root.join(".worktrees").exists());
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn orchestrator_plans_dispatches_worker_subagents_in_same_worktree_and_reviews_to_completion() {
        measure_orchestrator_input("codex", false, false, false);
    }

    #[test]
    fn orchestrator_run_records_phase_status_and_turn_metrics() {
        let dir = std::env::temp_dir().join(format!("chiasma-orch-metrics-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(agent_kanban_core::metrics::init(&dir));
        measure_orchestrator_input("codex", false, false, false);
        assert!(agent_kanban_core::metrics::flush(std::time::Duration::from_secs(5)));
        let records = agent_kanban_core::metrics::report::read_records(&dir, 0);
        let mut phases_by_run: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for record in records.iter().filter(|r| r.name == "orchestrator.phase") {
            if let (Some(run), Some(phase)) = (record.text("run"), record.text("phase")) {
                phases_by_run.entry(run.to_string()).or_default().push(phase.to_string());
            }
        }
        assert!(
            phases_by_run.values().any(|phases| phases == &["plan", "worker", "worker", "review", "worker", "review"]),
            "{phases_by_run:?}"
        );
        let statuses: Vec<_> = records
            .iter()
            .filter(|r| r.name == "orchestrator.status")
            .filter_map(|r| r.text("status"))
            .collect();
        for status in ["ready_subtask", "executing_subtask", "ready_review"] {
            assert!(statuses.contains(&status), "{status} missing from {statuses:?}");
        }
        let turn_origins: Vec<_> = records
            .iter()
            .filter(|r| r.name == "llm.turn" && r.text("agent") == Some("codex"))
            .filter_map(|r| r.text("origin"))
            .collect();
        assert!(turn_origins.contains(&"managed") && turn_origins.contains(&"orchestrator_worker"), "{turn_origins:?}");
    }

    #[test]
    fn planner_and_reviewer_models_never_keep_persistent_effort() {
        assert_eq!(bound_planner_model("gpt-6.3-astra@persistent"), "gpt-6.3-astra@xhigh");
        assert_eq!(bound_planner_model("gpt-6.3-astra@high"), "gpt-6.3-astra@high");
        assert_eq!(bound_planner_model(""), "");
    }

    #[test]
    fn orchestrator_reuses_prior_objective_only_on_a_resident_acp_planner() {
        measure_orchestrator_input("antigravity", false, false, false);
    }

    #[test]
    fn orchestrator_selects_worker_context_and_recovers_full_context_after_acp_loss() {
        measure_orchestrator_input("antigravity", true, true, false);
    }

    #[test]
    fn report_overlap_dependent_worker() {
        measure_orchestrator_input("codex", true, false, true);
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    fn measure_orchestrator_input(
        planner: &str,
        selective: bool,
        lose_resident: bool,
        report_overlap: bool,
    ) {
        let (root, state) = fixture();
        let resident = planner == "antigravity";
        if resident {
            enable_acp_fixture(&root, &state);
        }
        let workspace_model = if selective { "gpt-6-luna" } else { "gpt-6-sol" };
        state.save_workspace_state_json(&format!(
            r#"{{"quickSessions":[],"uiSessionState":{{"executionConfig":{{"subagent":{{"agent":"codex","modelId":"{workspace_model}","effort":"low"}}}}}}}}"#
        )).unwrap();
        let req = obj(vec![
            ("session_id", s("sess-orch-1")),
            ("title", s("orch-task")),
            ("prompt", s(MEASUREMENT_OBJECTIVE)),
            ("orchestrator_agent", s(planner)),
            ("orchestrator_model", s("gpt-6-astra@xhigh")),
            (
                "worker_model",
                s(if selective { "" } else { "gpt-6-luna@low" }),
            ),
            ("base_branch", s("main")),
        ]);
        let created = state.orchestrator.create(&state, &req).unwrap();
        if selective {
            fs::write(Path::new(text(&created, "worktree_path")).join(".orch-selective"), "").unwrap();
        }
        if report_overlap {
            fs::write(Path::new(text(&created, "worktree_path")).join(".report-overlap"), "").unwrap();
        }
        let planned = pump(&state, |r| r.status == "ready_subtask");
        add_supplement(&state, &planned);
        add_supplement(&state, &planned);
        let correction_point = pump(&state, |run| {
            if selective {
                run.status == "executing_subtask" && run.active_subtask_idx == 1
            } else {
                run.status == "ready_review"
            }
        });
        submit_supplement(&state, &correction_point, CORRECTION);
        if lose_resident {
            let next_round = pump(&state, |r| r.rounds == 1);
            state.runner.kill_session(&next_round.planner_sid()).unwrap();
        }
        let done = pump(&state, |r| r.status == "complete");
        state.orchestrator.action(&state, &obj(vec![("id", s(&done.id)), ("action", s("resume"))])).unwrap();
        state.orchestrator.tick(&state);
        assert_eq!(done.subtasks.len(), 3);
        assert_eq!(done.rounds, 1);
        let restored = OrchestratorRun::read(&done.json()).unwrap();
        let sources: Vec<_> = restored.subtasks.iter().map(|task| task.json()).collect();
        assert_eq!(
            sources.iter().map(|task| text(task, "source")).collect::<Vec<_>>(),
            ["orchestrator_plan", "orchestrator_plan", "orchestrator_review"]
        );
        assert_eq!(done.review_summary, "全サブタスクおよび検証が完了しました");
        assert!(done.subtasks.iter().all(|st| st.status == "completed"));
        assert_eq!(
            done.activity.iter().map(|item| item.phase.as_str()).collect::<Vec<_>>(),
            ["plan", "worker", "worker", "review", "worker", "review"]
        );
        for (task, activity) in done.subtasks.iter().zip(
            done.activity.iter().filter(|item| item.phase == "worker")
        ) {
            assert_eq!(activity.task_id, task.id);
            assert_eq!(activity.status, "completed");
            let expected_messages = if report_overlap && task.id != "subtask-3" {
                2
            } else {
                1
            };
            assert_eq!(
                activity
                    .events
                    .iter()
                    .filter(|event| text(event, "kind") == "agent_message")
                    .count(),
                expected_messages
            );
        }

        let calls = recorded_calls(&done);
        // Plan (astra readonly) + Subtask1 (luna readonly because researcher) + Subtask2 (luna rw) + Review1 (astra readonly) + Subtask3 (luna rw) + Review2 (astra readonly)
        assert_eq!(calls.len(), 6);
        let fixture_cwd = "/fixture/chiasma/.worktrees/feat-orch-task";
        let canonical_cwd = fs::canonicalize(&done.cwd).unwrap();
        let sizes = |key| {
            calls.iter().map(|call| {
                text(call, key)
                    .replace(canonical_cwd.to_str().unwrap(), fixture_cwd)
                    .replace(&done.cwd, fixture_cwd)
                    .len()
            })
            .collect::<Vec<_>>()
        };
        let prompt_sizes = sizes("prompt");
        let total_bytes: usize = prompt_sizes.iter().sum();
        let output_sizes = sizes("reply");
        eprintln!("{planner}, selective={selective}, lose_resident={lose_resident}: {} calls, input {prompt_sizes:?} / {total_bytes}, output {output_sizes:?} / {}", calls.len(), output_sizes.iter().sum::<usize>());
        // Plan(codex時) + Worker 3回分に NativeFirst のシステム追記 (~2,320B × 最大4回) が含まれるため上限を更新
        // （応答の言語をユーザーにそろえる1文 ~170B × 4回 を含む）
        // （全体レビューの separate_sessions の形式と指示 ~224B × レビュー2回 を含む）
        assert!(report_overlap || total_bytes < 15_500);
        let worker_prompt = text(&calls[1], "prompt");
        assert!(worker_prompt.contains("[Chiasma Response Format]"));
        assert!(worker_prompt.contains("[Chiasma A2UI Protocol]"));
        for (i, call) in calls.iter().enumerate() {
            let prompt = text(call, "prompt");
            let reused = matches!(planner, "antigravity" | "codex" | "claude_code")
                && (i == 3 || (i == 5 && !lose_resident));
            assert_eq!(call.get("resumed").and_then(J::as_bool), Some(reused));
            assert_eq!(prompt.matches("本番の認証結果を保存しないでください。").count(), usize::from(!reused));
            assert_eq!(prompt.contains("訂正: テスト用の認証結果だけ保存してください。"), !reused);
            let prior_review_retained = i == 5 && reused;
            assert_eq!(prompt.matches(SUPPLEMENT).count(), usize::from(i > 0 && !prior_review_retained));
            assert_eq!(prompt.contains(CORRECTION), i >= 3 && !prior_review_retained);
        }
        let verifier_prompt = text(&calls[4], "prompt");
        assert!(verifier_prompt.contains("回帰テストを実行"));
        if report_overlap {
            let implementer = text(&calls[2], "prompt");
            assert!(implementer.contains("先行結果:\n- 既存コード調査:"));
            assert!(verifier_prompt.contains("先行結果:\n- モジュール実装:"));
            assert!(!verifier_prompt.contains("artifacts/auth-check.txt"));
            crate::goals::check_report_overlap(implementer, verifier_prompt);
            for i in [3, 5] {
                if i == 3 || lose_resident {
                    let review = text(&calls[i], "prompt");
                    crate::goals::check_report_overlap(review, review);
                }
            }
        } else if selective {
            let independent = text(&calls[2], "prompt");
            assert!(!independent.contains("調査の成果物 AGENTS.md"));
            assert!(!verifier_prompt.contains("調査の成果物 AGENTS.md"));
            assert!(verifier_prompt.contains("実装の成果物 src/auth.rs"));
            for i in [3, 5] {
                let review = text(&calls[i], "prompt");
                assert!(review.contains("調査の成果物 AGENTS.md"));
                assert!(review.contains("実装の成果物 src/auth.rs"));
            }
        } else {
            assert!(verifier_prompt.contains("既存コード調査、モジュール実装"));
            assert_eq!(verifier_prompt.matches("完了: ").count(), 1);
            for i in [3, 5] {
                let review = text(&calls[i], "prompt");
                assert_eq!(review.matches("完了: ").count(), 1);
                assert_eq!(
                    review.contains("既存コード調査 [completed]、subtask-2 モジュール実装 [completed]"),
                    i == 3 || lose_resident,
                );
                assert_eq!(review.contains("subtask-3 テスト検証 [completed]"), i == 5);
            }
        }
        for task in &done.subtasks {
            assert!(!text(&calls[5], "prompt").contains(&task.prompt));
        }
        if !resident {
            assert_eq!(calls[0].get("model").and_then(J::as_str), Some("gpt-6-astra"));
        } else {
            state.runner.kill_session(&done.planner_sid()).unwrap();
        }
        assert_eq!(calls[0].get("readonly").and_then(J::as_bool), Some(true));
        assert_eq!(
            calls[2].get("model").and_then(J::as_str),
            Some("gpt-6-luna")
        );
        assert!(calls[2]
            .get("args")
            .and_then(J::as_array)
            .unwrap()
            .iter()
            .any(|arg| arg.as_str() == Some(r#"model_reasoning_effort="low""#)));
        assert_eq!(calls[2].get("readonly").and_then(J::as_bool), Some(false));
        let unique_cwds: std::collections::HashSet<&str> = calls
            .iter()
            .filter_map(|c| c.get("cwd").and_then(J::as_str))
            .collect();
        assert_eq!(unique_cwds.len(), 1, "All subagents must share 1 worktree");

        let restored = OrchestratorStore::new(root.to_str().unwrap());
        let persisted = restored.get_json(&done.id).unwrap();
        assert_eq!(text(&persisted, "status"), "complete");
        assert_eq!(persisted.get("activity"), done.json().get("activity"));
        assert_eq!(persisted.get("subtasks"), done.json().get("subtasks"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn review_receives_worker_failure_reason_and_latest_supplement() {
        let (root, state) = fixture();
        state
            .orchestrator
            .create(&state, &obj(vec![
                ("session_id", s("sess-orch-failure")),
                ("title", s("orch-failure")),
                ("prompt", s("認証キャッシュを追加してテストを通して")),
                ("orchestrator_agent", s("codex")),
                ("worker_agent", s("codex")),
                ("skip_plan_when_simple", J::Bool(false)),
                ("base_branch", s("main")),
            ]))
            .unwrap();
        let planned = pump(&state, |run| run.status == "ready_subtask");
        fs::write(Path::new(&planned.cwd).join(".orch-fail-worker"), "").unwrap();
        add_supplement(&state, &planned);

        let reviewed = pump(&state, |run| run.rounds == 1);
        let calls = recorded_calls(&reviewed);
        assert_eq!(calls.len(), 3);
        let prompt = text(&calls[2], "prompt");
        assert!(prompt.contains(SUPPLEMENT));
        let (_, report) = prompt.split_once("\nサブタスク結果:").unwrap();
        assert!(report.contains("subtask-1 既存コード調査 [failed]: fixture: authentication expired\nAPI互換性は未検証"));
        assert!(report.contains("subtask-2 モジュール実装 [pending]"));
        assert!(reviewed.subtasks.iter().all(|task| !report.contains(&task.prompt)));

        let done = pump(&state, |run| run.status == "complete");
        let calls = recorded_calls(&done);
        let next_worker = text(&calls[3], "prompt");
        assert!(next_worker.contains("既存コード調査（失敗）: fixture: authentication expired"));
        assert!(next_worker.contains("API互換性は未検証"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn review_completion_keeps_the_remaining_planned_work() {
        let (root, state) = fixture();
        let created = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("premature-review")), ("prompt", s("実装して検証する")),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("base_branch", s("main")),
        ])).unwrap();
        let cwd = Path::new(text(&created, "worktree_path"));
        fs::write(cwd.join(".orch-fail-worker"), "").unwrap();
        fs::write(cwd.join(".orch-reviews"), "1").unwrap();
        let done = pump(&state, |run| run.status == "complete");
        assert_eq!(done.subtasks[0].status, "failed");
        assert_eq!(done.subtasks[1].status, "completed");
        assert_eq!(done.activity.iter().filter(|activity| activity.task_id == "subtask-2").count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn queued_direct_turn_runs_once_while_reviewer_waits_for_an_answer() {
        let (root, state) = fixture();
        let sid = "review-decision";
        let created = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s(sid)), ("prompt", s("実装して検証する")),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")),
            ("base_branch", s("main")),
        ])).unwrap();
        let marker = Path::new(text(&created, "worktree_path")).join(".orch-decision");
        assert!(state.orchestrator.blocks_direct_turn(sid, Some(text(&created, "id"))));
        fs::write(&marker, "").unwrap();
        let waiting = pump(&state, |run| run.status == "needs_input");
        assert_eq!(waiting.question, "どの環境を使いますか？");
        let queued = obj(vec![
            ("session_id", s(sid)), ("after_orchestrator", s(&waiting.id)),
            ("turn_request_id", s("queued-followup")), ("agent", s("codex")),
            ("prompt", s("待っている理由を教えて")), ("worktree_mode", s("current_branch")),
        ]).to_json_string();
        let send = || J::parse(&LocalBridgeServer::route_request(&state, "POST", "/api/session/run", &queued)).unwrap();
        let accepted = send();
        assert_eq!(text(&accepted, "status"), "ok");
        assert_eq!(send(), accepted);
        assert_eq!(text(&state.orchestrator.get_json(&waiting.id).unwrap(), "status"), "needs_input");
        assert!(!state.orchestrator.blocks_direct_turn(sid, None));
        fs::remove_file(marker).unwrap();
        state.orchestrator.action(&state, &obj(vec![
            ("id", s(&waiting.id)), ("action", s("resume")), ("answer", s("開発環境")),
        ])).unwrap();
        let done = pump(&state, |run| run.status == "complete");
        assert!(!state.orchestrator.blocks_direct_turn(sid, Some(&done.id)));
        let stop = LocalBridgeServer::route_request(&state, "POST", "/api/session/stop",
            &obj(vec![("session_id", s(sid))]).to_json_string());
        assert_eq!(text(&J::parse(&stop).unwrap(), "last_started_request"), "queued-followup");
        assert_eq!(send(), accepted);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn review_with_missing_followup_preserves_pending_work_and_requests_input() {
        let (root, state) = fixture();
        let created = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("sess-orch-invalid-followup")),
            ("title", s("orch-invalid-followup")),
            ("prompt", s("認証キャッシュを追加してテストを通して")),
            ("orchestrator_agent", s("codex")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("base_branch", s("main")),
        ])).unwrap();
        let cwd = Path::new(text(&created, "worktree_path"));
        fs::write(cwd.join(".orch-fail-worker"), "").unwrap();
        fs::write(cwd.join(".orch-missing-followup"), "").unwrap();
        let run = pump(&state, |run| run.status == "needs_input");
        assert_eq!(run.subtasks[0].status, "failed");
        assert_eq!(run.subtasks[1].status, "pending");
        assert_eq!(recorded_calls(&run).len(), 3);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn correction_during_resident_review_rechecks_with_only_new_context() {
        let (root, state) = fixture();
        enable_acp_fixture(&root, &state);
        state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("sess-orch-review-correction")),
            ("title", s("orch-review-correction")),
            ("prompt", s(MEASUREMENT_OBJECTIVE)),
            ("orchestrator_agent", s("antigravity")),
            ("worker_agent", s("codex")),
            ("base_branch", s("main")),
        ])).unwrap();
        let before_review = pump(&state, |run| run.status == "ready_review");
        add_supplement(&state, &before_review);
        let hold = Path::new(&before_review.cwd).join(".orch-hold-review");
        fs::write(&hold, "").unwrap();
        let reviewing = pump(&state, |run| run.status == "reviewing");
        for _ in 0..1000 {
            if fs::read_to_string(Path::new(&reviewing.cwd).join(".orch-calls.jsonl"))
                .is_ok_and(|s| s.lines().count() >= 4)
            {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        for action in ["pause", "resume"] {
            let updated = state.orchestrator.action(&state, &obj(vec![
                ("id", s(&reviewing.id)), ("action", s(action)),
            ])).unwrap();
            let expected = if action == "pause" { "paused" } else { "ready_review" };
            assert_eq!(text(&updated, "status"), expected);
        }
        let _ = fs::remove_file(&hold);
        let reviewing = pump(&state, |run| run.status == "reviewing");
        submit_supplement(&state, &reviewing, CORRECTION);
        submit_supplement(&state, &reviewing, CORRECTION);
        let done = pump(&state, |run| run.status == "complete");
        assert_eq!(done.rounds, 0, "the stale verdict must not launch a follow-up");
        let calls = recorded_calls(&done);
        assert_eq!(calls.len(), 6);
        assert!(text(&calls[3], "prompt").contains(SUPPLEMENT));
        assert!(!text(&calls[3], "prompt").contains(CORRECTION));
        let latest = text(&calls[5], "prompt");
        assert_eq!(latest.matches(CORRECTION).count(), 1);
        assert!(!latest.contains(SUPPLEMENT));
        assert!(!latest.contains("subtask-1"));
        state.runner.kill_session(&done.planner_sid()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn orchestrator_pause_resume_and_needs_input_handback() {
        let (root, state) = fixture();
        let req = obj(vec![
            ("session_id", s("sess-orch-2")),
            ("title", s("orch-pause")),
            ("prompt", s("設計と実装を進める")),
            ("orchestrator_agent", s("codex")),
            ("orchestrator_model", s("gpt-6-astra@high")),
            ("worker_agent", s("codex")),
            ("worker_model", s("gpt-6-luna@low")),
            ("base_branch", s("main")),
        ]);
        let created = state.orchestrator.create(&state, &req).unwrap();
        let id = text(&created, "id").to_string();
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            inner.records[0].status = "needs_input".into();
            inner.records[0].question = "本番と開発のどちらを優先しますか？".into();
        }
        assert!(state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&id)), ("action", s("resume"))]))
            .is_err());
        let progress = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("sess-orch-2")),
            ("trigger_log_id", s("question")),
            ("prompt", s("進捗は？")),
        ])).unwrap();
        assert_eq!(text(&progress, "status"), "needs_input");
        assert_eq!(text(&progress, "question"), "本番と開発のどちらを優先しますか？");
        for _ in 0..3 {
            state.orchestrator.tick(&state);
        }
        assert_eq!(state.orchestrator.get_json(&id), Some(progress));
        let resumed = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("sess-orch-2")),
            ("trigger_log_id", s("answer")),
            ("prompt", s("まず開発環境のみ対応する")),
        ])).unwrap();
        assert_eq!(text(&resumed, "id"), id);
        assert_eq!(text(&resumed, "status"), "planning");
        assert_eq!(text(&resumed, "answer"), "まず開発環境のみ対応する");
        assert!(text(&resumed, "question").is_empty());
        state.orchestrator.stop_session(&state, "sess-orch-2");
        assert_eq!(
            lock_or_recover(&state.orchestrator.inner).records[0].status,
            "paused"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn execution_requests_take_precedence_over_questions_in_the_same_message() {
        use ExecutionRequest::*;
        for (message, expected) in [
            ("止まってますじゃなくて、再開をそちらでしてほしいんだけど。なぜ指示を無視する？", Some(Resume)),
            ("今回はそちらで順次再開していってほしい。元のメッセージが見当たらないのはなぜ？", Some(ResumeAll)),
            ("なぜ止まったの？ ここまでの問題点を一通り修正してほしい。", Some(Work)),
            ("一覧をエクスポートして。何が変わった？", Some(Work)),
            ("これまでのオーケストレーターのタスクやサブエージェントの中断・未着手タスクについて復旧してほしい。", Some(ResumeAll)),
            ("Could you resume the remaining tasks? Why did they stop?", Some(ResumeAll)),
            ("再開の方法を教えてください", None),
            ("「再開して」とはどういう意味？", None),
            ("再開しないで。理由は？", None),
            ("再開してほしいわけではない。原因は？", None),
            ("修正できるか説明してください", None),
        ] {
            assert_eq!(execution_request(message), expected, "{message}");
        }
    }

    #[test]
    fn concrete_review_followups_continue_past_three_rounds_without_user_input() {
        let (root, state) = fixture();
        let created = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("four-rounds")), ("prompt", s("実装と検証を完了させる")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        fs::write(Path::new(text(&created, "worktree_path")).join(".orch-four-rounds"), "").unwrap();
        let done = pump(&state, |run| run.status == "complete" || run.status == "needs_input");
        assert_eq!(done.status, "complete");
        assert_eq!(done.rounds, 4);
        assert_eq!(done.subtasks.len(), 6);
        for task in &done.subtasks {
            assert_eq!(task.status, "completed");
            assert_eq!(done.activity.iter().filter(|a| a.is_worker() && a.task_id == task.id).count(), 1);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resume_reply_quotes_the_stop_reason_instead_of_concatenating_it() {
        assert_eq!(
            resume_reply("Authentication required", "", false),
            "前回は「Authentication required」で停止しました。元の計画から再開します。"
        );
        assert_eq!(
            resume_reply("", &launch_failure_question("Authentication required", None), true),
            "前回は「Authentication required」で停止しました。先行作業の後に元の計画を再開します。"
        );
        assert_eq!(resume_reply("", "", false), "元の計画から再開します。");
        assert_eq!(resume_reply("  \n ", "", true), "先行作業の後に元の計画を再開します。");
    }

    #[test]
    fn resume_reply_truncates_long_reasons_on_char_boundaries() {
        let long = "認証".repeat(RESUME_REASON_MAX_CHARS);
        let reply = resume_reply(&format!("{long}\nstack trace"), "", false);
        let quoted = format!("{}…", "認証".repeat(RESUME_REASON_MAX_CHARS / 2));
        assert_eq!(reply, format!("前回は「{quoted}」で停止しました。元の計画から再開します。"));
    }

    #[test]
    fn launch_failure_question_guides_reauth_and_failover() {
        let auth = launch_failure_question("Authentication required", None);
        assert!(auth.starts_with("オーケストレーターが停止しました: Authentication required\n"));
        assert!(auth.contains("再ログイン"));
        assert!(auth.contains("ワーカーを別のエージェントに切り替え"));
        let plain = launch_failure_question("spawn failed", None);
        assert_eq!(plain, "オーケストレーターが停止しました: spawn failed");
        let failover = launch_failure_question("spawn failed", Some("codex"));
        assert!(failover.contains("ワーカーを codex に切り替えました"));
    }

    #[test]
    fn launch_failure_moves_resumed_run_back_to_needs_input_with_latest_reason() {
        let (root, state) = fixture();
        let sid = "resume-auth";
        let send = |prompt: &str, id: &str| state.orchestrator.create(&state, &obj(vec![
            ("session_id", s(sid)), ("prompt", s(prompt)), ("trigger_log_id", s(id)),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        send("作業して結果を確認する", "start");
        pump(&state, |r| r.status == "ready_subtask");
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            inner.records[0].stop_on_launch_failure("Authentication required", None);
            state.orchestrator.save_inner(&inner).unwrap();
        }
        state.orchestrator.switch_repo(root.to_str().unwrap());
        let resumed = send("続けて", "resume");
        let receipt = resumed.get("submissions").unwrap().as_array().unwrap().last().unwrap().clone();
        assert_eq!(text(&receipt, "id"), "resume");
        assert_eq!(
            text(&receipt, "reply"),
            "前回は「Authentication required」で停止しました。元の計画から再開します。"
        );
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            inner.records[0].stop_on_launch_failure("Authentication required again", None);
            let run = &inner.records[0];
            assert_eq!(run.status, "needs_input");
            assert_eq!(run.last_error, "Authentication required again");
            assert!(run.question.contains("Authentication required again"));
            assert!(run.question.contains("再ログイン"));
            assert!(!run.requires_answer());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_resume_uses_capped_reviews_saved_followups_once() {
        let (root, state) = fixture();
        let sid = "resume-capped";
        let send = |prompt: &str, id: &str| state.orchestrator.create(&state, &obj(vec![
            ("session_id", s(sid)), ("prompt", s(prompt)), ("trigger_log_id", s(id)),
            ("skip_plan_when_simple", J::Bool(false)),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        send("作業して結果を確認する", "start");
        let planned = pump(&state, |r| r.status == "ready_subtask");
        fs::write(Path::new(&planned.cwd).join(".orch-reviews"), "1").unwrap();
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = &mut inner.records[0];
            for task in &mut run.subtasks { task.status = "completed".into(); }
            let mut review = Activity::new("review", String::new(), 42);
            review.status = "completed".into();
            review.events.push(obj(vec![("kind",s("agent_message")),("text",s(
                r#"{"verdict":"continue","follow_up_subtasks":[{"role":"verifier","title":"追加検証","prompt":"実行結果を確かめる","after":[1]}]}"#
            ))]));
            run.activity.push(review);
            run.status = "needs_input".into();
            run.last_error = LEGACY_REVIEW_LIMIT_ERROR.into();
            run.question = LEGACY_REVIEW_LIMIT_ERROR.into();
            run.rounds = 3;
            state.orchestrator.save_inner(&inner).unwrap();
        }
        state.orchestrator.switch_repo(root.to_str().unwrap());
        let instruction = "止まってますじゃなくて、再開をそちらでしてほしいんだけど。なぜ指示を無視する？";
        let resumed = send(instruction, "request");
        assert_eq!(text(&resumed, "id"), planned.id);
        assert_eq!(text(&resumed, "status"), "ready_subtask");
        assert_eq!(number(&resumed, "rounds"), 4);
        assert_eq!(text(&resumed, "answer"), instruction);
        let receipt = &resumed.get("submissions").unwrap().as_array().unwrap()[0];
        assert!(text(receipt, "question").is_empty());
        assert_eq!(
            text(receipt, "reply"),
            "前回は「追加作業の上限に達しました。残作業の進め方を確認してください」で停止しました。元の計画から再開します。"
        );
        assert_eq!(resumed, send(instruction, "request"));
        let done = pump(&state, |r| r.status == "complete");
        assert_eq!(done.subtasks.len(), planned.subtasks.len() + 1);
        assert_eq!(done.subtasks.last().unwrap().context_from, Some(vec![1]));
        let workers: Vec<_> = done.activity.iter().filter(|a| a.is_worker()).collect();
        assert_eq!(workers.len(), 1);
        assert_eq!(workers[0].task_id, done.subtasks.last().unwrap().id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn sequential_resume_releases_only_requested_plans_and_preserves_decisions() {
        let (root, state) = fixture();
        let sid = "sequential-resume";
        let send = |prompt: &str, id: &str| state.orchestrator.create(&state, &obj(vec![
            ("session_id", s(sid)), ("prompt", s(prompt)), ("trigger_log_id", s(id)),
            ("skip_plan_when_simple", J::Bool(false)),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        send("依頼を進める", "start");
        let planned = pump(&state, |r| r.status == "ready_subtask");
        fs::write(Path::new(&planned.cwd).join(".orch-reviews"), "1").unwrap();
        let original = {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            inner.records[0].pause();
            for name in ["also-paused", "decision", "other-session"] {
                let mut copy = inner.records[0].clone();
                copy.id = name.into();
                copy.trigger_log_id.clear();
                if name == "decision" {
                    copy.status = "needs_input".into();
                    copy.question = "使用する環境を選んでください".into();
                }
                if name == "other-session" { copy.session_id = name.into(); }
                inner.records.push(copy);
            }
            inner.records[0].subtasks[0].status = "completed".into();
            state.orchestrator.save_inner(&inner).unwrap();
            inner.records.clone()
        };
        let status = send("結局サブエージェント欄にある未着手のタスクが進んでないんだけどこれはどうなってるの？", "status");
        assert_eq!(text(&status,"id"), "decision");
        assert!(text(status.get("submissions").unwrap().as_array().unwrap().last().unwrap(), "reply").contains("2件が一時停止"));
        let instruction = "今回はそちらで順次再開していってほしい。再開が押せないのはなぜ？";
        let receipt = send(instruction, "request");
        assert_eq!(text(&receipt,"id"), planned.id);
        assert_eq!(send(instruction, "request"), receipt);
        assert_eq!(text(&send(instruction, "another-request"), "status"), "queued");
        state.orchestrator.switch_repo(root.to_str().unwrap());
        {
            let inner = lock_or_recover(&state.orchestrator.inner);
            let runs = &inner.records;
            for i in 0..2 {
                assert_eq!(runs[i].status, "queued");
                assert_eq!(runs[i].paused_status, "ready_subtask");
                assert_eq!(runs[i].json().get("subtasks"),original[i].json().get("subtasks"));
            }
            assert_eq!(runs[2].status, "needs_input");
            assert_eq!(runs[2].question, original[2].question);
            assert_eq!(runs[3].status, "paused");
        }
        let first = pump(&state, |r| r.status == "complete");
        assert_eq!(first.activity.iter().filter(|a| a.is_worker()).count(), 1);
        state.orchestrator.tick(&state);
        assert_eq!(text(&state.orchestrator.get_json("also-paused").unwrap(), "status"), "executing_subtask");
        state.orchestrator.stop_session(&state, sid);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn paused_run_recovers_completed_worker_and_resumes_after_newer_run() {
        let (root, state) = fixture();
        let create = |prompt: &str| {
            state.orchestrator.create(&state, &obj(vec![
                ("session_id", s("recover-paused")),
                ("prompt", s(prompt)),
                ("orchestrator_agent", s("codex")),
                ("worker_agent", s("codex")),
                ("skip_plan_when_simple", J::Bool(false)),
                ("base_branch", s("main")),
            ])).unwrap()
        };
        let first = create("サブタスクを順に実行する");
        let hold = Path::new(text(&first, "worktree_path")).join(".orch-hold-worker");
        fs::write(&hold, "").unwrap();
        let running = pump(&state, |run| run.status == "executing_subtask");
        let action = |action: &str| {
            state.orchestrator.action(&state, &obj(vec![
                ("id", s(&running.id)),
                ("action", s(action)),
            ]))
        };
        assert_eq!(text(&action("pause").unwrap(), "status"), "paused");
        fs::remove_file(&hold).unwrap();
        let paused = state.orchestrator.get_json(&running.id).unwrap();
        assert_eq!(text(&paused, "status"), "paused");
        assert_eq!(text(&paused, "paused_status"), "ready_subtask");
        assert_eq!(text(&paused.get("subtasks").unwrap().as_array().unwrap()[0], "status"), "pending");
        assert_eq!(text(&paused.get("subtasks").unwrap().as_array().unwrap()[1], "status"), "pending");

        let newer = create("別件: 独立した作業を実行する");
        let newer_id = text(&newer, "id");
        assert_ne!(newer_id, running.id);
        assert_eq!(text(&action("resume").unwrap(), "status"), "queued");
        assert_eq!(text(&action("resume").unwrap(), "status"), "queued");
        // An explicit pause cancels the queued continuation.
        assert_eq!(text(&action("pause").unwrap(), "status"), "paused");
        wait_until(Duration::from_secs(15), "newer run complete", || {
            state.orchestrator.tick(&state);
            (text(&state.orchestrator.get_json(newer_id).unwrap(), "status") == "complete")
                .then_some(())
        });
        assert_eq!(
            text(&state.orchestrator.get_json(newer_id).unwrap(), "status"),
            "complete"
        );

        // Reload the stored run after the newer run has replaced the old worker snapshot.
        state.orchestrator.switch_repo(root.to_str().unwrap());
        let restored = state.orchestrator.get_json(&running.id).unwrap();
        assert_eq!(text(&restored, "status"), "paused");
        assert_eq!(text(&action("resume").unwrap(), "status"), "ready_subtask");
        let queued = create("別件: 再開した作業の後に実行する");
        assert_eq!(text(&queued, "status"), "queued");
        fs::write(&hold, "").unwrap();
        let next = pump(&state, |run| run.status == "executing_subtask");
        assert_eq!(next.active_subtask_idx, 0);
        state.orchestrator.switch_repo(root.to_str().unwrap());
        for _ in 0..5 {
            let response = LocalBridgeServer::route_request(
                &state, "GET", "/api/orchestrator?session_id=recover-paused", "",
            );
            assert_eq!(text(&J::parse(&response).unwrap(), "status"), "ok");
        }
        let restored = state.orchestrator.get_json(&running.id).unwrap();
        assert_eq!(number(&restored, "worker_pid"), next.worker_pid);
        let queued = state.orchestrator.get_json(text(&queued, "id")).unwrap();
        assert_eq!(text(&queued, "status"), "queued");
        assert!(action("resume").is_ok());
        fs::remove_file(&hold).unwrap();
        let done = pump(&state, |run| run.status == "complete");
        let worker_attempts = |id: &str| {
            done.activity.iter().filter(|activity| {
                activity.is_worker() && activity.task_id == id
            }).count()
        };
        assert_eq!(worker_attempts("subtask-1"), 2);
        assert_eq!(worker_attempts("subtask-2"), 1);
        assert!(done.subtasks.iter().all(|task| task.status == "completed"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn active_run_uses_saved_worker_completion_when_snapshot_is_gone() {
        let (root, state) = fixture();
        state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("recover-active")),
            ("prompt", s("サブタスクを順に実行する")),
            ("orchestrator_agent", s("codex")),
            ("worker_agent", s("codex")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("base_branch", s("main")),
        ])).unwrap();
        let running = pump(&state, |run| run.status == "executing_subtask");
        // Store the activity before the same tick can advance the parent.
        wait_until(Duration::from_secs(15), "worker snapshot completed", || {
            state.runner.snapshot(&running.session_id)
                .filter(|snapshot| snapshot.status == SessionStatus::Completed)
                .map(|_| ())
        });
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            assert!(inner.records[0].capture_activity(&state));
            assert_eq!(inner.records[0].activity.last().unwrap().status, "completed");
            state.orchestrator.save_inner(&inner).unwrap();
        }
        drop(state);

        let restored = DesktopAppState::new(root.to_str().unwrap());
        assert!(restored.runner.snapshot(&running.session_id).is_none());
        restored.orchestrator.tick(&restored);
        let next = lock_or_recover(&restored.orchestrator.inner).records[0].clone();
        assert_eq!(next.status, "ready_subtask");
        assert_eq!(next.subtasks[0].status, "completed");
        assert!(next.subtasks[0].summary.starts_with("完了:"));
        assert_eq!(next.subtasks[1].status, "pending");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn queued_existing_plan_preserves_completed_workers_and_reaches_review() {
        let (root, state) = fixture();
        state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("queued-plan")), ("prompt", s("調査と実装")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("orchestrator_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        let planned = pump(&state, |run| run.status == "ready_subtask");
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = &mut inner.records[0];
            run.subtasks[0].status = "completed".into();
            run.subtasks[0].summary = "先行実行の検証済み結果".into();
            run.status = "queued".into();
            run.paused_status = "ready_subtask".into();
            state.orchestrator.save_inner(&inner).unwrap();
        }
        state.orchestrator.switch_repo(root.to_str().unwrap());
        let done = pump(&state, |run| run.status == "complete");
        assert_eq!(done.id, planned.id);
        assert_eq!(done.subtasks[0].summary, "先行実行の検証済み結果");
        assert_eq!(done.activity.iter().filter(|a| a.phase == "plan").count(), 1);
        assert_eq!(done.activity.iter().filter(|a| a.task_id == "subtask-2").count(), 1);
        assert!(done.subtasks.iter().all(|task| task.status == "completed"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn worker_timeout_uses_progress_and_excludes_approval_waits() {
        let (root, state) = fixture();
        let created = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("progress-timeout")), ("prompt", s("検証する")),
            ("orchestrator_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        let hold = Path::new(text(&created, "worktree_path")).join(".orch-hold-worker");
        fs::write(&hold, "").unwrap();
        let mut run = pump(&state, |run| run.status == "executing_subtask");
        let mut snap = state.runner.snapshot(&run.session_id).unwrap();
        run.started_at = now() - 3600;
        run.activity.last_mut().unwrap().last_progress_at = run.started_at;
        assert!(run.phase_idle_timeout(&snap, 1200));
        snap.events.push(StructuredSessionEvent::AgentMessage { text: "続行中".into() });
        run.record_finished_activity(&snap);
        let restored = OrchestratorRun::read(&run.json()).unwrap();
        assert!(!restored.phase_idle_timeout(&snap, 1200));
        let timestamp = run.activity.last().unwrap().last_progress_at;
        run.activity.last_mut().unwrap().last_progress_at = timestamp - 1300;
        run.record_finished_activity(&snap);
        assert!(run.phase_idle_timeout(&snap, 1200));
        snap.status = SessionStatus::AwaitingApproval;
        assert!(!run.phase_idle_timeout(&snap, 1200));
        fs::remove_file(hold).unwrap();
        pump(&state, |run| run.status == "complete");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restart_recovers_saved_plan_and_retries_only_the_interrupted_worker() {
        let (root, state) = fixture();
        state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("restart")), ("prompt", s("順に検証する")),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("base_branch", s("main")),
        ])).unwrap();
        let planned = pump(&state, |run| run.status == "ready_subtask");
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = &mut inner.records[0];
            run.status = "planning_active".into();
            run.subtasks.clear();
            state.orchestrator.save_inner(&inner).unwrap();
        }
        let restored = DesktopAppState::new(root.to_str().unwrap());
        *lock_or_recover(&restored.toolchains) = lock_or_recover(&state.toolchains).clone();
        drop(state);
        restored.orchestrator.tick(&restored);
        {
            let mut inner = lock_or_recover(&restored.orchestrator.inner);
            let run = &mut inner.records[0];
            assert_eq!(run.status, "ready_subtask");
            assert_eq!(run.subtasks.len(), 2);
            assert_eq!(run.plan_summary, planned.plan_summary);
            run.subtasks[0].status = "completed".into();
            run.subtasks[0].summary = "既に確認済み".into();
            let mut last = run.subtasks[1].clone();
            last.title = "後続検証".into();
            last.id = "subtask-3".into();
            run.subtasks.push(last);
            run.subtasks[1].status = "running".into();
            run.active_subtask_idx = 1;
            run.worker_pid = u32::MAX.into();
            run.start_activity("worker", "subtask-2".into(), u32::MAX, Vec::new());
            let activity = run.activity.last_mut().unwrap();
            activity.status = "interrupted".into();
            activity.events.push(obj(vec![("kind", s("agent_delta")), ("text", s("途中まで実装済み"))]));
            run.status = "executing_subtask".into();
            run.pause();
            restored.orchestrator.save_inner(&inner).unwrap();
        }
        restored.orchestrator.switch_repo(root.to_str().unwrap());
        for _ in 0..3 { restored.orchestrator.tick(&restored); }
        assert_eq!(recorded_calls(&planned).len(), 1);
        let resume = obj(vec![("id", s(&planned.id)), ("action", s("resume"))]);
        restored.orchestrator.action(&restored, &resume).unwrap();
        let done = pump(&restored, |run| run.status == "complete");
        assert_eq!(done.subtasks[0].summary, "既に確認済み");
        assert!(done.subtasks.iter().all(|task| task.status == "completed"));
        let calls = recorded_calls(&done);
        let prompts: Vec<_> = calls.iter().map(|call| text(call, "prompt")).collect();
        assert_eq!(prompts.iter().filter(|p| p.contains("サブタスクへ分解")).count(), 1);
        assert_eq!(prompts.iter().filter(|p| p.contains("担当 [implementer] モジュール実装")).count(), 1);
        assert_eq!(prompts.iter().filter(|p| p.contains("担当 [implementer] 後続検証")).count(), 1);
        assert!(prompts[1].contains("途中まで実装済み"));
        assert!(prompts[1].contains("既に確認済み"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn composer_messages_preserve_run_and_deliver_context_once() {
        let (root, state) = fixture();
        let send = |trigger: &str, prompt: &str, images: &[String]| {
            let body = obj(vec![
                ("session_id", s("sess-orch-multi")),
                ("trigger_log_id", s(trigger)),
                ("title", s("orch-multi")),
                ("prompt", s(prompt)),
                ("orchestrator_agent", s("codex")),
                ("worker_agent", s("codex")),
                ("approval_mode", s("full_auto")),
                ("skip_plan_when_simple", J::Bool(false)),
                ("base_branch", s("main")),
                ("image_paths", J::Array(images.iter().map(|path| s(path)).collect())),
            ]);
            let response = J::parse(&LocalBridgeServer::route_request(
                &state, "POST", "/api/orchestrator", &body.to_json_string(),
            )).unwrap();
            assert_eq!(text(&response, "status"), "ok", "{response:?}");
            response.get("run").unwrap().clone()
        };

        let initial = send("initial", "認証キャッシュを追加する", &[]);
        let cwd = Path::new(text(&initial, "worktree_path"));
        let hold = cwd.join(".orch-hold-worker");
        fs::write(&hold, "").unwrap();
        let running = pump(&state, |run| run.status == "executing_subtask");
        let progress = send("progress", "どうなってる？", &[]);
        let reply = &progress.get("submissions").unwrap().as_array().unwrap()[0];
        assert!(text(reply, "reply").contains("「既存コード調査」を実行しています"));
        assert!(text(reply, "reply").contains(&running.plan_summary));
        assert!(text(&progress, "answer").is_empty());

        let question = send("active-question", "別の機能を検証する場合もこの方針ですか？", &[]);
        assert_eq!(text(&question, "id"), running.id);
        assert_eq!(number(&question, "worker_pid"), running.worker_pid);
        let answered = pump(&state, |run| run.submissions.iter().any(|entry|
            text(entry, "id") == "active-question" && !text(entry, "reply").is_empty()));
        assert_eq!(answered.status, "executing_subtask");
        assert_eq!(answered.worker_pid, running.worker_pid);
        assert_eq!(answered.activity.last().unwrap().after_log_id, "initial");
        let question_call = recorded_calls(&answered).pop().unwrap();
        assert!(text(&question_call, "prompt").contains(&running.plan_summary));
        assert!(text(&question_call, "prompt").contains("別の機能を検証する場合もこの方針ですか？"));

        let image = cwd.join("requirements.png").to_string_lossy().into_owned();
        fs::write(&image, "").unwrap();
        let images = [image.clone()];
        let supplement = send("supplement", SUPPLEMENT, &images);
        let retried = send("supplement", SUPPLEMENT, &images);
        assert_eq!(retried.get("submissions"), supplement.get("submissions"));
        assert_eq!(text(&retried, "answer"), SUPPLEMENT);
        assert_eq!(parse_image_paths(&retried), images);
        assert_eq!(text(&supplement, "id"), running.id);
        assert_eq!(text(&supplement, "objective"), running.objective);
        assert_eq!(text(&supplement, "plan_summary"), running.plan_summary);
        assert_eq!(supplement.get("subtasks"), running.json().get("subtasks"));
        assert_eq!(number(&supplement, "worker_pid"), running.worker_pid);
        assert_eq!(text(&supplement, "status"), "executing_subtask");
        assert_eq!(text(&supplement, "answer"), SUPPLEMENT);
        assert_eq!(parse_image_paths(&supplement), images);
        assert!(state.runner.snapshot(&running.session_id).as_ref().is_some_and(live));

        state.orchestrator.action(&state, &obj(vec![("id", s(&running.id)), ("action", s("pause"))])).unwrap();
        let paused_progress = send("paused-progress", "止まってる？", &[]);
        assert_eq!(text(&paused_progress, "status"), "paused");
        let paused_reply = paused_progress.get("submissions").unwrap().as_array().unwrap().last().unwrap();
        assert!(text(paused_reply, "reply").contains("実行は一時停止中です"));
        let resumed = state.orchestrator.action(&state, &obj(vec![("id", s(&running.id)), ("action", s("resume"))])).unwrap();
        assert_eq!(text(&resumed, "status"), "ready_subtask");

        fs::remove_file(hold).unwrap();
        let done = pump(&state, |run| run.status == "complete");
        let calls = recorded_calls(&done);
        assert_eq!(calls.iter().filter(|call| text(call, "prompt").contains("サブタスクへ分解")).count(), 1);
        let calls: Vec<_> = calls.iter().filter(|call| !text(call, "prompt").contains("今回の質問:")).collect();
        assert_eq!(text(calls[1], "prompt").matches(SUPPLEMENT).count(), 1);
        for call in &calls[1..=2] {
            assert!(text(call, "prompt").contains("別の機能を検証する場合もこの方針ですか？"));
            assert!(text(call, "prompt").contains("既存APIとの互換性を保つためです。"));
        }
        assert!(calls[2].get("args").unwrap().to_json_string().contains(&image));
        assert!(calls[3].to_json_string().contains(&image));
        assert!(calls.iter().all(|call| !text(call, "prompt").contains("どうなってる？")));

        let restored = OrchestratorStore::new(root.to_str().unwrap());
        assert_eq!(restored.get_json(&running.id), Some(done.json()));
        assert_eq!(text(&send("supplement", SUPPLEMENT, &images), "id"), running.id);
        let finished_progress = send("finished-progress", "進捗は？", &[]);
        assert_eq!(text(&finished_progress, "id"), running.id);
        let finished_reply = finished_progress.get("submissions").unwrap().as_array().unwrap().last().unwrap();
        assert!(text(finished_reply, "reply").contains("実行は完了しています"));
        assert!(text(finished_reply, "reply").contains(&done.review_summary));
        let mut stopped = done.clone();
        stopped.status = "needs_input".into();
        stopped.question = "共有ファイルへの書き込み権限が必要です。".into();
        assert!(stopped.progress_reply(false).contains(&stopped.question));
        let question = send("why", "さっきの変更の理由は？", &[]);
        assert_eq!(text(&question, "status"), "complete");
        assert_eq!(text(&send("why", "さっきの変更の理由は？", &[]), "id"), running.id);
        let answered = pump(&state, |run| run.submissions.iter().any(|entry|
            text(entry, "id") == "why" && text(entry, "reply") == "既存APIとの互換性を保つためです。"));
        assert_eq!(answered.status, "complete");
        let calls = recorded_calls(&answered);
        let reason = calls.iter().filter(|call| text(call, "prompt").contains("さっきの変更の理由は？"));
        let reason_calls: Vec<_> = reason.collect();
        assert_eq!(reason_calls.len(), 1);
        let question_prompt = text(reason_calls[0], "prompt");
        assert!(question_prompt.contains("現在の実行状態: complete"));
        assert!(question_prompt.contains(&done.review_summary));
        assert!(question_prompt.contains(&done.subtasks[1].summary));

        fs::write(cwd.join(".orch-follow-up"), "").unwrap();
        let resumed = send("follow-up", "その修正にもう一件追加して", &[]);
        assert_eq!(text(&resumed, "id"), running.id);
        assert_eq!(text(&resumed, "status"), "ready_review");
        let retried = send("follow-up", "その修正にもう一件追加して", &[]);
        assert_eq!(retried.get("submissions"), resumed.get("submissions"));
        let follow_up = pump(&state, |run| run.status == "complete");
        assert_eq!(follow_up.subtasks.len(), done.subtasks.len() + 1);
        assert_eq!(follow_up.subtasks[..done.subtasks.len()].iter().map(|task| task.json()).collect::<Vec<_>>(),
            done.subtasks.iter().map(|task| task.json()).collect::<Vec<_>>());
        let calls = recorded_calls(&follow_up);
        assert_eq!(calls.iter().filter(|call| text(call, "prompt").contains("サブタスクへ分解")).count(), 1);
        assert_eq!(calls.iter().filter(|call| text(call, "prompt").contains("担当 [verifier] 追加検証")).count(), 1);

        let next = send("next", "別件：別の機能を実装する", &[]);
        assert_ne!(text(&next, "id"), running.id);
        assert_eq!(
            Path::new(text(&next, "worktree_path")).canonicalize().unwrap(),
            Path::new(&done.cwd).canonicalize().unwrap(),
        );
        assert_eq!(text(&next, "objective"), "別件：別の機能を実装する");
        assert_eq!(text(&state.orchestrator.get_json(&running.id).unwrap(), "status"), "complete");
        let _ = state.runner.kill_session(&format!("{}-orch-plan", text(&next, "id")));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn direct_turn_handoff_waits_and_keeps_history_and_worktree() {
        let (root, state) = fixture();
        let hold = root.join(".orch-hold-worker");
        fs::write(&hold, "").unwrap();
        let normal = J::parse(&LocalBridgeServer::route_request(
            &state, "POST", "/api/session/run",
            r#"{"session_id":"direct","agent":"codex","worktree_mode":"current_branch","prompt":"通常会話の依頼"}"#,
        )).unwrap();
        assert_eq!(text(&normal, "status"), "ok", "{normal:?}");
        let pid = number(&normal, "pid");
        let question = state.orchestrator.create(&state, &obj(vec![
            ("skip_plan_when_simple", J::Bool(false)),
            ("session_id", s("direct")), ("trigger_log_id", s("question")),
            ("prompt", s("進捗は？")), ("conversation_history", s("ユーザー: 通常会話の依頼")),
            ("worktree_path", s(root.to_str().unwrap())),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")),
        ])).unwrap();
        let answered = pump(&state, |run| !text(&run.submissions[0], "reply").is_empty());
        assert_eq!(answered.id, text(&question, "id"));
        assert!(answered.activity.is_empty());
        assert_eq!(recorded_calls(&answered).len(), 1);
        assert!(text(&recorded_calls(&answered)[0], "prompt").contains("ユーザー: 通常会話の依頼"));
        let body = obj(vec![
            ("session_id", s("direct")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("trigger_log_id", s("handoff")),
            ("prompt", s("その方針で進めて")),
            ("conversation_history", s("ユーザー: 通常会話の依頼")),
            ("worktree_path", s(root.to_str().unwrap())),
            ("orchestrator_agent", s("codex")),
            ("worker_agent", s("codex")),
        ]);
        let response = J::parse(&LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/orchestrator",
            &body.to_json_string(),
        ))
        .unwrap();
        let created = response.get("run").unwrap();
        assert_eq!(text(created, "status"), "planning");
        assert_eq!(text(created, "id"), answered.id);
        assert_eq!(recorded_calls(&answered).len(), 1);
        let separate = obj(vec![
            ("session_id", s("direct")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("trigger_log_id", s("separate")),
            ("prompt", s("別件: 独立したテストを実行する")),
            ("orchestrator_agent", s("codex")),
            ("worker_agent", s("codex")),
        ]);
        let queued = state.orchestrator.create(&state, &separate).unwrap();
        assert_eq!(text(&queued, "status"), "queued");
        assert_ne!(text(&queued, "id"), text(created, "id"));
        assert_eq!(
            state.orchestrator.create(&state, &separate).unwrap(),
            queued
        );
        state.orchestrator.tick(&state);
        assert_eq!(
            state.orchestrator.get_json(text(&queued, "id")),
            Some(queued.clone())
        );
        let listed = state.orchestrator.list(&state, Some("direct")).unwrap();
        let selected = listed.as_array().unwrap().iter().find(|r| text(r, "id") == text(created, "id")).unwrap();
        assert_eq!(selected.get("waiting_on_direct_turn"), Some(&J::Bool(true)));
        let direct = state.runner.snapshot("direct").unwrap();
        assert_eq!(direct.origin, SessionOrigin::Direct);
        assert_eq!(direct.pid.map(u64::from), Some(pid));
        assert!(live(&direct));

        fs::remove_file(hold).unwrap();
        let done = pump(&state, |run| run.status == "complete");
        assert_eq!(done.session_id, "direct");
        assert_eq!(
            Path::new(&done.cwd).canonicalize().unwrap(),
            root.canonicalize().unwrap()
        );
        let calls = recorded_calls(&done);
        let planner = calls
            .iter()
            .find(|call| text(call, "prompt").contains("サブタスクへ分解"))
            .unwrap();
        let prompt = text(planner, "prompt");
        assert!(prompt.contains("通常会話の依頼"));
        assert!(prompt.contains("直前の通常会話の結果:\n完了:"));
        assert!(prompt.contains("その方針で進めて"));
        assert!(prompt.contains("既存APIとの互換性を保つためです。"));
        assert!(text(&calls[0], "prompt").contains("今回の質問:"));
        assert!(text(&calls[1], "prompt").contains("通常会話の依頼"));
        let queued_id = text(&queued, "id");
        wait_until(Duration::from_secs(15), "queued run complete", || {
            state.orchestrator.tick(&state);
            (text(&state.orchestrator.get_json(queued_id).unwrap(), "status") == "complete")
                .then_some(())
        });
        assert_eq!(
            text(&state.orchestrator.get_json(queued_id).unwrap(), "status"),
            "complete"
        );
        let calls = recorded_calls(&done);
        let separate_plan = calls
            .iter()
            .find(|call| {
                let prompt = text(call, "prompt");
                prompt.contains("サブタスクへ分解")
                    && prompt.contains("別件: 独立したテストを実行する")
            })
            .unwrap();
        assert!(!text(separate_plan, "prompt").contains("通常会話の依頼"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn transient_worker_launch_failure_stays_retryable_on_resume() {
        let (root, state) = fixture();
        state.orchestrator.create(&state, &obj(vec![
            ("session_id", s("retry-launch")),
            ("prompt", s("サブタスクを順に実行する")),
            ("orchestrator_agent", s("codex")),
            ("worker_agent", s("codex")),
            ("skip_plan_when_simple", J::Bool(false)),
            ("base_branch", s("main")),
        ])).unwrap();
        let planned = pump(&state, |run| run.status == "ready_subtask");
        let saved_codex_bin = lock_or_recover(&state.toolchains)
            .iter()
            .find(|t| t.id == "codex")
            .and_then(|t| t.binary_path.clone());
        // Simulate transient unavailable worker CLI when ready_subtask tries to launch
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.available = false;
            }
        }
        state.orchestrator.tick(&state);
        {
            let inner = lock_or_recover(&state.orchestrator.inner);
            let run = &inner.records[0];
            assert_eq!(run.status, "needs_input");
            assert_eq!(
                run.subtasks[0].status, "pending",
                "transient launch failure must not mark subtask as failed"
            );
        }
        // Restore CLI and resume; subtask-1 must be retried and completed
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.available = true;
                tc.binary_path = saved_codex_bin.clone();
            }
        }
        let resumed = state
            .orchestrator
            .action(&state, &obj(vec![
                ("id", s(&planned.id)),
                ("action", s("resume")),
                ("answer", s("CLIを復旧しました。続行してください")),
            ]))
            .unwrap();
        assert_eq!(text(&resumed, "status"), "ready_subtask");
        let done = pump(&state, |run| run.status == "complete");
        assert!(done.subtasks.iter().all(|t| t.status == "completed"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn engine_p0_p1_pause_kill_retryable_needs_input_corrupt_store_and_review_order() {
        let (root, state) = fixture();
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-p0-fixes")),
                    ("title", s("p0-fixes")),
                    ("prompt", s("修正とテストを進める")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id = text(&created, "id").to_string();

        // 1. action("pause") must kill live worker/planner
        let hold = Path::new(text(&created, "worktree_path")).join(".orch-hold-worker");
        fs::write(&hold, "").unwrap();
        let running = pump(&state, |run| run.status == "executing_subtask");
        assert!(state.runner.snapshot(&running.session_id).as_ref().is_some_and(live));
        state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&id)), ("action", s("pause"))]))
            .unwrap();
        assert!(state.runner.snapshot(&running.session_id).is_none_or(|s| !live(&s)));
        let _ = fs::remove_file(&hold);

        // 2. Retryable error in needs_input must allow empty-answer resume
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = &mut inner.records[0];
            run.status = "needs_input".into();
            run.last_error = "timeout".into();
            run.question = "タイムアウトしました".into();
            run.requires_user_decision = false;
            assert!(!run.requires_answer());
            assert!(!run.blocks_session_queue());
        }
        let resumed = state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&id)), ("action", s("resume"))]))
            .unwrap();
        assert_ne!(text(&resumed, "status"), "needs_input");

        // 3. Legacy/unknown status ("failed") must not brick queue
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            inner.records[0].status = "failed".into();
            assert!(!inner.records[0].blocks_session_queue());
        }
        assert!(!state.orchestrator.blocks_direct_turn("sess-p0-fixes", None));

        // 4. add_review_tasks inserts followups before skipped pending tasks & caps rounds
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = &mut inner.records[0];
            run.subtasks.push(OrchestratorSubtask {
                id: "subtask-pending".into(),
                title: "残タスク".into(),
                role: "implementer".into(),
                prompt: "残りを進める".into(),
                status: "pending".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: Vec::new(),
                reads: Vec::new(),
                shared_resources: Vec::new(),
                has_side_effects: false,
            });
            let invalid_review_json = J::parse(r#"{"verdict":"continue","follow_up_subtasks":[{"title":"不正タスク","role":"implementer","prompt":"まず直す","after":[99]}]}"#).unwrap();
            assert!(run.add_review_tasks(&invalid_review_json).is_err());

            let review_json = J::parse(r#"{"verdict":"continue","follow_up_subtasks":[{"title":"修正タスク","role":"implementer","prompt":"まず直す","after":[]}]}"#).unwrap();
            run.add_review_tasks(&review_json).unwrap();
            let pending_titles: Vec<_> = run
                .subtasks
                .iter()
                .filter(|t| t.status == "pending")
                .map(|t| t.title.as_str())
                .collect();
            assert_eq!(
                pending_titles,
                vec!["修正タスク", "既存コード調査", "モジュール実装", "残タスク"]
            );
            let fix_task = run.subtasks.iter().find(|t| t.title == "修正タスク").unwrap();
            assert_eq!(fix_task.context_from, Some(vec![]));
            run.rounds = MAX_REVIEW_ROUNDS;
            assert!(run.add_review_tasks(&review_json).is_err());
        }

        // 5. Corrupt record in orchestrator.json must be skipped without bricking store
        let valid_json = {
            let inner = lock_or_recover(&state.orchestrator.inner);
            inner.records[0].json()
        };
        let mixed = J::Array(vec![valid_json, obj(vec![("bad", s("record"))])]).to_json_string();
        fs::write(root.join(".chiasma/orchestrator.json"), mixed).unwrap();
        let reloaded = OrchestratorStore::new(root.to_str().unwrap());
        assert!(reloaded.ready().is_ok());
        assert!(reloaded.get_json(&id).is_some());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn planner_direct_and_needs_input_modes_skip_subtasks() {
        use std::os::unix::fs::PermissionsExt;
        let (root, state) = fixture();
        let peer = root.join("smart_peer.py");
        fs::write(
            &peer,
            r##"#!/usr/bin/env python3
import json, pathlib, sys
emit = lambda v: print(json.dumps(v, ensure_ascii=False), flush=True)
emit({"type": "thread.started", "thread_id": "smart-thread"})
if pathlib.Path(".need-input").exists():
    msg = json.dumps({"mode": "needs_input", "summary": "確認背景", "question": "どちらにしますか？", "subtasks": []}, ensure_ascii=False)
else:
    msg = json.dumps({"mode": "direct", "summary": "直接の回答です", "subtasks": []}, ensure_ascii=False)
emit({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": msg}})
"##,
        )
        .unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
        {
            let mut tc = lock_or_recover(&state.toolchains);
            let codex = tc.iter_mut().find(|t| t.id == "codex").unwrap();
            codex.binary_path = Some(peer.to_string_lossy().into_owned());
        }

        let r1 = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-direct-mode")),
                    ("prompt", s("この設計の意図を教えて")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("worktree_mode", s("current_branch")),
                ]),
            )
            .unwrap();
        assert_eq!(
            fs::canonicalize(text(&r1, "worktree_path")).unwrap(),
            fs::canonicalize(&root).unwrap()
        );
        let done1 = pump(&state, |r| r.id == text(&r1, "id") && r.status == "complete");
        assert!(done1.subtasks.is_empty());
        assert_eq!(done1.review_summary, "直接の回答です");

        fs::write(root.join(".need-input"), "").unwrap();
        let r2 = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-needs-input-mode")),
                    ("prompt", s("認証方式を変更して")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("worktree_mode", s("current_branch")),
                ]),
            )
            .unwrap();
        let waiting = wait_until(Duration::from_secs(15), "needs_input run", || {
            state.orchestrator.tick(&state);
            let inner = lock_or_recover(&state.orchestrator.inner);
            inner
                .records
                .iter()
                .find(|r| r.id == text(&r2, "id") && r.status == "needs_input")
                .cloned()
        });
        assert!(waiting.subtasks.is_empty());
        assert_eq!(waiting.question, "どちらにしますか？");
        assert!(waiting.requires_user_decision);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn existing_run_applies_config_overrides_and_direct_task_roundtrip() {
        let (root, state) = fixture();
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-cfg-sync")),
                    ("trigger_log_id", s("t1")),
                    ("prompt", s("機能Aを実装して")),
                    ("orchestrator_agent", s("codex")),
                    ("orchestrator_model", s("gpt-6-astra@high")),
                    ("worker_agent", s("codex")),
                    ("worker_model", s("gpt-6-luna@low")),
                    ("approval_mode", s("auto_approve")),
                    ("worktree_mode", s("current_branch")),
                ]),
            )
            .unwrap();
        let id = text(&created, "id").to_string();
        state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&id)), ("action", s("pause"))]))
            .unwrap();
        let updated = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-cfg-sync")),
                    ("trigger_log_id", s("t2")),
                    ("prompt", s("再開して実装を進めて")),
                    ("orchestrator_agent", s("codex")),
                    ("orchestrator_model", s("gpt-6.2-sol@medium")),
                    ("worker_agent", s("codex")),
                    ("worker_model", s("gpt-6-sol@high")),
                    ("approval_mode", s("ask_permission")),
                ]),
            )
            .unwrap();
        assert_eq!(text(&updated, "id"), id);
        assert_eq!(text(&updated, "orchestrator_model"), "gpt-6.2-sol@medium");
        assert_eq!(text(&updated, "worker_model"), "gpt-6-sol@high");
        assert_eq!(text(&updated, "approval"), "ask_permission");

        // Direct task planning -> update -> handoff -> handoff context -> after_direct_turn new run
        let direct_plan = state
            .orchestrator
            .plan_tasks_from_direct(
                &state,
                &obj(vec![
                    ("session_id", s("sess-direct-tasks")),
                    ("trigger_log_id", s("u-direct-1")),
                    ("summary", s("通常モデルで2ステップ実行")),
                    ("auto_execute", J::Bool(false)),
                    (
                        "subtasks",
                        J::Array(vec![
                            obj(vec![
                                ("title", s("調査")),
                                ("role", s("researcher")),
                                ("prompt", s("対象ファイルを読む")),
                            ]),
                            obj(vec![
                                ("title", s("修正")),
                                ("role", s("implementer")),
                                ("prompt", s("バグを修正する")),
                            ]),
                        ]),
                    ),
                ]),
            )
            .unwrap();
        let direct_id = text(&direct_plan, "id").to_string();
        assert_eq!(text(&direct_plan, "managed_by"), "direct");
        assert_eq!(text(&direct_plan, "status"), "executing_subtask");
        assert!(!state.orchestrator.blocks_direct_turn("sess-direct-tasks", None));

        let after_update = state
            .orchestrator
            .update_task_from_direct(&obj(vec![
                ("run_id", s(&direct_id)),
                ("task_id", s("subtask-1")),
                ("status", s("completed")),
                ("summary", s("調査完了")),
            ]))
            .unwrap();
        assert_eq!(
            text(&after_update.get("subtasks").unwrap().as_array().unwrap()[0], "status"),
            "completed"
        );

        let handed_off = state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&direct_id)), ("action", s("handoff"))]))
            .unwrap();
        assert_eq!(text(&handed_off, "managed_by"), "orchestrator");
        assert_eq!(text(&handed_off, "status"), "ready_subtask");

        let (ctx, rev) = state
            .orchestrator
            .build_handoff_context_for_direct_turn("sess-direct-tasks", 0);
        assert!(ctx.contains("通常モデルで2ステップ実行"));
        assert!(ctx.contains("調査完了"));
        let (ctx2, _) = state
            .orchestrator
            .build_handoff_context_for_direct_turn("sess-direct-tasks", rev);
        assert!(ctx2.is_empty());

        // Complete the run and verify after_direct_turn starts a fresh run
        state
            .orchestrator
            .update_task_from_direct(&obj(vec![
                ("run_id", s(&direct_id)),
                ("run_status", s("complete")),
            ]))
            .unwrap();
        let fresh = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-direct-tasks")),
                    ("trigger_log_id", s("u-orch-next")),
                    ("prompt", s("次のタスクを始めて")),
                    ("after_direct_turn", J::Bool(true)),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                ]),
            )
            .unwrap();
        assert_ne!(text(&fresh, "id"), direct_id);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn orchestrator_dag_parallel_researchers_and_cross_model_verifier() {
        let (root, state) = fixture();
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            for tc in tcs.iter_mut() {
                if matches!(tc.id.as_str(), "codex" | "claude_code") {
                    tc.available = true;
                    tc.binary_path = Some("/usr/bin/true".to_string());
                }
            }
        }
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-dag")),
                    ("trigger_log_id", s("u-dag")),
                    ("prompt", s("Investigate and implement")),
                    ("worktree_mode", s("current_branch")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("verifier_agent", s("claude_code")),
                    ("verifier_model", s("claude-sonnet-4-5")),
                    ("approval_mode", s("auto_approve")),
                    ("limit_policy", s("auto_failover")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();
        assert_eq!(text(&created, "verifier_agent"), "claude_code");
        assert_eq!(text(&created, "verifier_model"), "claude-sonnet-4-5");
        assert_eq!(text(&created, "limit_policy"), "auto_failover");

        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            run.status = "ready_subtask".into();
            run.subtasks = vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "Research A".into(),
                    role: "researcher".into(),
                    prompt: "Read A".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: Some(vec![]),
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "Research B".into(),
                    role: "researcher".into(),
                    prompt: "Read B".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: Some(vec![]),
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-3".into(),
                    title: "Implement".into(),
                    role: "implementer".into(),
                    prompt: "Edit C".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: Some(vec![1, 2]),
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ];
            let launches = advance_or_plan(&state, run, false).unwrap();
            assert_eq!(launches.len(), 2, "expected 2 parallel researcher launches");
            assert_eq!(launches[0].sid, format!("{}-w-subtask-1", run_id));
            assert_eq!(launches[1].sid, format!("{}-w-subtask-2", run_id));

            // Mark researchers done and verify subtask-3 is now ready
            run.subtasks[0].status = "completed".into();
            run.subtasks[1].status = "completed".into();
            let next = advance_or_plan(&state, run, false).unwrap();
            assert_eq!(next.len(), 1);
            assert_eq!(next[0].sid, "sess-dag");

            // Mark implementer done and verify ready_review uses verifier_agent/verifier_model
            run.subtasks[2].status = "completed".into();
            run.verification_gate_summary = "status=PASS".into();
            run.status = "ready_review".into();
            let rev = advance_or_plan(&state, run, false).unwrap();
            assert_eq!(rev.len(), 1);
            assert_eq!(rev[0].agent, "claude_code");
            assert_eq!(rev[0].model, "claude-sonnet-4-5");
        }

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn read_only_phases_of_a_full_auto_run_do_not_wait_on_approval_cards() {
        let (root, state) = fixture();
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            tc.available = true;
            tc.binary_path = Some("/usr/bin/true".to_string());
        }
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-unattended")),
                    ("trigger_log_id", s("u-unattended")),
                    ("prompt", s("Investigate")),
                    ("worktree_mode", s("current_branch")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("antigravity")),
                    ("approval_mode", s("auto_approve")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();
        let mut inner = lock_or_recover(&state.orchestrator.inner);
        let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
        run.status = "ready_subtask".into();
        run.subtasks = vec![OrchestratorSubtask {
            id: "subtask-1".into(),
            title: "Research".into(),
            role: "researcher".into(),
            prompt: "Read A".into(),
            status: "pending".into(),
            summary: String::new(),
            source: Some(SubtaskSource::Plan),
            context_from: Some(vec![]),
            writes: Vec::new(),
            reads: Vec::new(),
            shared_resources: Vec::new(),
            has_side_effects: false,
        }];

        // The researcher stays read-only, yet nobody watches for its permission prompts.
        let launches = advance_or_plan(&state, run, false).unwrap();
        assert_eq!(launches[0].approval, "plan_only");
        assert!(launches[0].unattended);

        // With per-action approval, its prompts still reach the user as cards.
        run.approval = "ask_permission".into();
        let launches = advance_or_plan(&state, run, false).unwrap();
        assert!(!launches[0].unattended);
        drop(inner);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn pause_and_stop_clear_needs_input_and_interrupt_parallel_workers() {
        let (root, state) = fixture();
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-stop-sync")),
                    ("title", s("stop-sync")),
                    ("prompt", s("並列調査して修正する")),
                    ("orchestrator_agent", s("codex")),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id = text(&created, "id").to_string();

        // 1. Parallel workers must be killed & subtasks reset to pending on pause/stop
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = &mut inner.records[0];
            run.status = "executing_subtask".into();
            run.subtasks = vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "調査 A".into(),
                    role: "researcher".into(),
                    prompt: "A".into(),
                    status: "running".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "調査 B".into(),
                    role: "researcher".into(),
                    prompt: "B".into(),
                    status: "running".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ];
            run.parallel_workers = vec![
                (0, format!("{id}-w-subtask-1"), 999_001),
                (1, format!("{id}-w-subtask-2"), 999_002),
            ];
        }
        state.orchestrator.stop_session(&state, "sess-stop-sync");
        {
            let inner = lock_or_recover(&state.orchestrator.inner);
            let run = &inner.records[0];
            assert_eq!(run.status, "paused");
            assert!(run.parallel_workers.is_empty());
            assert_eq!(run.subtasks[0].status, "pending");
            assert_eq!(run.subtasks[1].status, "pending");
        }

        // 2. Explicit pause/stop from needs_input must exit waiting_for_answer cleanly
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = &mut inner.records[0];
            run.status = "needs_input".into();
            run.paused_status.clear();
            run.question = "続行方針を教えてください".into();
            run.last_error = "検証コマンドが 60 秒でタイムアウトしました".into();
            run.requires_user_decision = true;
            assert!(run.waiting_for_answer());
        }
        let paused = state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&id)), ("action", s("pause"))]))
            .unwrap();
        assert_eq!(text(&paused, "status"), "paused");
        assert_eq!(text(&paused, "paused_status"), "ready_subtask");
        assert!(text(&paused, "question").is_empty());
        assert!(text(&paused, "last_error").is_empty());
        {
            let inner = lock_or_recover(&state.orchestrator.inner);
            assert!(!inner.records[0].waiting_for_answer());
        }

        let _ = fs::remove_dir_all(root);
    }

    fn read_claude_orch_calls(cwd: &str) -> Vec<J> {
        fs::read_to_string(Path::new(cwd).join(".claude-orch-calls.jsonl"))
            .unwrap()
            .lines()
            .map(|line| J::parse(line).unwrap())
            .collect()
    }

    fn setup_claude_orch_fixture(root: &Path, state: &DesktopAppState) {
        use std::os::unix::fs::PermissionsExt;
        let claude_script = r##"#!/usr/bin/env python3
import json, sys, pathlib
args = sys.argv[1:]
prompt = args[-1] if args else ""
log_path = pathlib.Path(".claude-orch-calls.jsonl")
has_resume = "--resume" in args[:-1]
resume_id = args[args.index("--resume") + 1] if has_resume else ""
model = args[args.index("--model") + 1] if "--model" in args[:-1] else ""
strict_mcp = "--strict-mcp-config" in args[:-1]
with log_path.open("a") as f:
    f.write(json.dumps({"prompt": prompt, "has_resume": has_resume, "resume_id": resume_id, "model": model, "strict_mcp": strict_mcp}) + "\n")

emit = lambda v: print(json.dumps(v, ensure_ascii=False), flush=True)
emit({"type": "system", "subtype": "init", "session_id": "claude-orch-sess-1"})
if "サブタスクへ分解" in prompt:
    if not has_resume:
        reply = json.dumps({"mode": "needs_input", "summary": "確認が必要", "question": "対象環境は？", "subtasks": []}, ensure_ascii=False)
    else:
        reply = json.dumps({"mode": "delegate", "summary": "実装します", "subtasks": [{"title": "実装", "role": "implementer", "prompt": "機能を追加"}]}, ensure_ascii=False)
elif "最終判定をJSONのみで返してください" in prompt:
    reply = json.dumps({"verdict": "complete", "summary": "完了しました", "follow_up_subtasks": []}, ensure_ascii=False)
else:
    reply = "ワーカー完了"
emit({"type": "assistant", "message": {"content": [{"type": "text", "text": reply}]}})
emit({"type": "result", "subtype": "success", "is_error": False})
"##;
        let claude_bin = root.join("claude_orch.py");
        fs::write(&claude_bin, claude_script).unwrap();
        fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o700)).unwrap();
        let mut toolchains = lock_or_recover(&state.toolchains);
        let tool = toolchains.iter_mut().find(|t| t.id == "claude_code").unwrap();
        tool.available = true;
        tool.binary_path = Some(claude_bin.to_string_lossy().into_owned());
    }

    fn assert_claude_orch_call(
        call: &J,
        expected_resume: Option<&str>,
        expected_substr: &str,
        forbidden_substr: Option<&str>,
    ) {
        assert_eq!(call.get("has_resume").and_then(J::as_bool), Some(expected_resume.is_some()));
        assert_eq!(call.get("strict_mcp").and_then(J::as_bool), Some(true));
        if let Some(resume_id) = expected_resume {
            assert_eq!(text(call, "resume_id"), resume_id);
        }
        assert!(text(call, "prompt").contains(expected_substr));
        if let Some(forbidden) = forbidden_substr {
            assert!(!text(call, "prompt").contains(forbidden));
        }
    }

    #[test]
    fn planner_and_reviewer_resume_external_session_across_claude_and_codex_until_model_changes() {
        let (root, state) = fixture();
        setup_claude_orch_fixture(&root, &state);
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-claude-resume")),
                    ("title", s("claude-resume")),
                    ("prompt", s("認証キャッシュを実装してください")),
                    ("orchestrator_agent", s("claude_code")),
                    ("orchestrator_model", s("claude-opus-5-5@high")),
                    ("worker_agent", s("codex")),
                    ("worker_model", s("gpt-6.2-sol@low")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id = text(&created, "id").to_string();

        let waiting = pump(&state, |run| run.status == "needs_input");
        assert_eq!(waiting.activity[0].external_session_id.as_deref(), Some("claude-orch-sess-1"));

        state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&id)), ("action", s("resume")), ("answer", s("ステージング環境のみ"))]))
            .unwrap();
        let done = pump(&state, |run| run.status == "complete");
        let calls = read_claude_orch_calls(&done.cwd);
        assert_eq!(calls.len(), 3);
        assert_claude_orch_call(&calls[0], None, "目的:\n認証キャッシュを実装してください", None);
        assert_claude_orch_call(&calls[1], Some("claude-orch-sess-1"), "ステージング環境のみ", Some("目的:\n認証キャッシュを実装してください"));
        assert_claude_orch_call(&calls[2], Some("claude-orch-sess-1"), "最終判定", None);

        state
            .orchestrator
            .action(
                &state,
                &obj(vec![
                    ("id", s(&id)),
                    ("action", s("switch_model")),
                    ("orchestrator_agent", s("claude_code")),
                    ("orchestrator_model", s("claude-sonnet-5-5@medium")),
                    ("answer", s("追加で確認")),
                ]),
            )
            .unwrap();
        let done2 = pump(&state, |run| run.status == "complete");
        let calls2 = read_claude_orch_calls(&done2.cwd);
        assert_eq!(calls2.len(), 4);
        assert_claude_orch_call(&calls2[3], None, "認証キャッシュを実装してください", None);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn review_separate_sessions_become_user_gated_proposals_once() {
        let (root, state) = fixture();
        let sid = "quick-sep";
        let saved = format!(
            r#"{{"workspaceSaveVersion":1,"quickSessions":[{{"id":"{sid}","title":"q"}}],"epics":[]}}"#
        );
        assert_eq!(state.save_workspace_state_json(&saved), Ok(true));
        let created = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s(sid)), ("prompt", s("実装して検証する")), ("trigger_log_id", s("u-sep")),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        let run_id = text(&created, "id").to_string();
        let verdict = r#"{"verdict":"needs_input","question":"どちらにしますか","separate_sessions":[{"title":"別のバグ","prompt":"Xを直す","reason":"関心が違う","issues":[12]},{"title":"改善","prompt":"Yを整理"},{"title":"","prompt":"無効"},{"title":"上限超え","prompt":"捨てる"}]}"#;
        let pending = {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            for task in &mut run.subtasks { task.status = "completed".into(); }
            let mut review = Activity::new("review", String::new(), 42);
            review.status = "completed".into();
            review.answer_len = Some(run.answer.len() as u64);
            review.events.push(obj(vec![("kind", s("agent_message")), ("text", s(verdict))]));
            run.activity.push(review);
            run.status = "reviewing".into();
            advance_or_plan(&state, run, false).unwrap();
            assert_eq!(run.status, "needs_input", "needs_input still stops the run");
            std::mem::take(&mut run.pending_separate_sessions)
        };
        assert_eq!(pending.len(), 2, "the empty title is dropped before it uses a slot");
        assert!(review_prompt(&OrchestratorRun::read(&created).unwrap(), None).contains("separate_sessions"));

        state.record_orchestrator_proposals(&run_id, &format!("{run_id}-orch-plan"), &pending);
        let muts = LocalBridgeServer::route_request(&state, "GET", "/api/board/mutations?since_rev=0", "");
        assert_eq!(muts.matches(r#""kind":"session_proposal""#).count(), 2, "{muts}");
        assert!(muts.contains(&format!(r#""sessionId":"{sid}""#)), "{muts}");
        assert!(muts.contains(r#""origin":"orchestrator""#), "{muts}");
        assert!(muts.contains(r#""number":12"#), "{muts}");
        assert!(muts.contains("全体レビューで"), "default reason fills a missing one: {muts}");
        // A repeated verdict with the same suggestion is not shown again.
        state.record_orchestrator_proposals(&run_id, sid, &pending);
        let again = LocalBridgeServer::route_request(&state, "GET", "/api/board/mutations?since_rev=0", "");
        assert_eq!(again.matches(r#""kind":"session_proposal""#).count(), 2, "{again}");
        let _ = fs::remove_dir_all(root);
    }

    fn proposal_count(state: &DesktopAppState) -> usize {
        LocalBridgeServer::route_request(state, "GET", "/api/board/mutations?since_rev=0", "")
            .matches(r#""kind":"session_proposal""#)
            .count()
    }

    fn proposal_fixture(sid: &str) -> (PathBuf, DesktopAppState, String) {
        let (root, state) = fixture();
        let saved = format!(
            r#"{{"workspaceSaveVersion":1,"quickSessions":[{{"id":"{sid}","title":"q"}}],"epics":[]}}"#
        );
        assert_eq!(state.save_workspace_state_json(&saved), Ok(true));
        let created = state.orchestrator.create(&state, &obj(vec![
            ("session_id", s(sid)), ("prompt", s("実装して検証する")), ("trigger_log_id", s("u-dup")),
            ("orchestrator_agent", s("codex")), ("worker_agent", s("codex")), ("base_branch", s("main")),
        ])).unwrap();
        let run_id = text(&created, "id").to_string();
        (root, state, run_id)
    }

    /// Feeds one review verdict through the run and records what it accepted, like the tick does.
    fn review_round(state: &DesktopAppState, run_id: &str, verdict: &str) -> usize {
        let (session_id, pending) = {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            for task in &mut run.subtasks { task.status = "completed".into(); }
            let mut review = Activity::new("review", String::new(), 42);
            review.status = "completed".into();
            review.answer_len = Some(run.answer.len() as u64);
            review.events.push(obj(vec![("kind", s("agent_message")), ("text", s(verdict))]));
            run.activity.push(review);
            run.status = "reviewing".into();
            advance_or_plan(state, run, false).unwrap();
            (run.session_id.clone(), std::mem::take(&mut run.pending_separate_sessions))
        };
        state.record_orchestrator_proposals(run_id, &session_id, &pending);
        pending.len()
    }

    #[test]
    fn needs_input_verdict_keeps_multiline_markdown_question_for_the_answer_form() {
        let (root, state, run_id) = proposal_fixture("quick-question");
        let question = "**公開範囲**をどちらにしますか？\n\n- 社内のみ: `docs/internal.md:12` に追記する\n- 全体公開: README も更新する";
        let verdict = obj(vec![
            ("verdict", s("needs_input")),
            ("summary", s("公開範囲を決める必要があります。下の質問に回答してください。")),
            ("question", s(question)),
            ("follow_up_subtasks", J::Array(vec![])),
        ]);
        let reply = format!("確認しました。\n\n```json\n{}\n```", verdict.to_json_string());
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            // A stale stop reason must not turn the question into a plain retry.
            run.last_error = "検証に失敗しました".into();
        }
        review_round(&state, &run_id, &reply);

        let progress = state.orchestrator.get_json(&run_id).unwrap();
        assert_eq!(text(&progress, "status"), "needs_input");
        assert_eq!(text(&progress, "question"), question);
        assert_eq!(text(&progress, "review_summary"), "公開範囲を決める必要があります。下の質問に回答してください。");
        assert_eq!(progress.get("resume_requires_answer"), Some(&J::Bool(true)));

        let restored = OrchestratorRun::read(&progress).unwrap();
        assert_eq!(restored.question, question);
        assert!(restored.requires_answer(), "the answer form must survive a store round-trip");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rephrased_prompt_with_same_title_adds_no_proposal() {
        let (root, state, run_id) = proposal_fixture("quick-dup");
        review_round(&state, &run_id, r#"{"verdict":"needs_input","question":"q","separate_sessions":[{"title":"別のバグ","prompt":"Xを直す"}]}"#);
        assert_eq!(proposal_count(&state), 1);
        review_round(&state, &run_id, r#"{"verdict":"needs_input","question":"q","separate_sessions":[{"title":"別の　バグ","prompt":"Xを直してください"}]}"#);
        assert_eq!(proposal_count(&state), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn run_wide_cap_limits_proposals_across_rounds() {
        let (root, state, run_id) = proposal_fixture("quick-cap");
        for round in 0..4 {
            let verdict = format!(
                r#"{{"verdict":"needs_input","question":"q","separate_sessions":[{{"title":"案{round}a","prompt":"p"}},{{"title":"案{round}b","prompt":"p"}}]}}"#
            );
            review_round(&state, &run_id, &verdict);
        }
        assert_eq!(proposal_count(&state), MAX_PROPOSALS_PER_RUN);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn review_prompt_lists_proposed_titles_only_after_the_first() {
        let (root, state, run_id) = proposal_fixture("quick-prompt");
        let snapshot = |state: &DesktopAppState| {
            let inner = lock_or_recover(&state.orchestrator.inner);
            inner.records.iter().find(|r| r.id == run_id).unwrap().clone()
        };
        let before = review_prompt(&snapshot(&state), None);
        assert!(!before.contains("提案済み"), "{before}");
        review_round(&state, &run_id, r#"{"verdict":"needs_input","question":"q","separate_sessions":[{"title":"別のバグ","prompt":"Xを直す"}]}"#);
        let run = snapshot(&state);
        let after = review_prompt(&run, None);
        assert!(after.contains("提案済み") && after.contains("別のバグ"), "{after}");
        let reread = OrchestratorRun::read(&run.json()).unwrap();
        assert_eq!(reread.proposed_session_titles, run.proposed_session_titles, "persisted");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn agent_proposal_with_same_title_is_reported_as_duplicate() {
        let sid = "quick-agent";
        let (root, state, _) = proposal_fixture(sid);
        let call = |title: &str| {
            let args = J::parse(&format!(
                r#"{{"caller_session_id":"{sid}","title":"{title}","prompt":"p","reason":"r"}}"#
            ))
            .unwrap();
            state.call_session_propose_tool(&args)
        };
        let first = call("Fix X");
        assert!(!first.contains("duplicate_of"), "{first}");
        let second = call(" ｆｉｘ　x ");
        assert!(second.contains("duplicate_of"), "{second}");
        assert_eq!(proposal_count(&state), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn buffered_mutation_catches_duplicate_missing_from_saved_state() {
        let sid = "quick-buffer";
        let (root, state, _) = proposal_fixture(sid);
        let args = |t: &str| J::parse(&format!(
            r#"{{"caller_session_id":"{sid}","title":"{t}","prompt":"p","reason":"r"}}"#
        )).unwrap();
        state.call_session_propose_tool(&args("Same"));
        // An autosave from the UI replaces the saved state before the proposal is merged.
        let saved = format!(r#"{{"workspaceSaveVersion":1,"quickSessions":[{{"id":"{sid}","title":"q"}}],"epics":[]}}"#);
        assert_eq!(state.save_workspace_state_json(&saved), Ok(true));
        let second = state.call_session_propose_tool(&args("same"));
        assert!(second.contains("duplicate_of"), "{second}");
        assert_eq!(proposal_count(&state), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verification_gate_summary_preserves_failure_tail_and_reason() {
        let mut big_output = String::new();
        for idx in 0..120 {
            big_output.push_str(&format!("test suite::passing_case_{idx:03} ... ok\n"));
        }
        big_output.push_str("failures:\n    suite::broken_case\n");
        big_output.push_str("test result: FAILED. 120 passed; 1 failed\n");

        let res = agent_kanban_core::harness2::HarnessWorktreeVerificationResult {
            session_id: "sess-gate".into(),
            branch: "feat/gate".into(),
            worktree_path: "/tmp/wt".into(),
            scope: "full".into(),
            passed: false,
            script_checked: "cargo test --workspace".into(),
            additions: 1,
            deletions: 0,
            modified_files: vec!["src/lib.rs".into()],
            has_conflicts: false,
            findings: vec![
                "Harness² Scripts [full] (`cargo test --workspace`) 検証: 要確認".into(),
                "コマンド `cargo test --workspace` 失敗 (exit=101): error: test failed".into(),
            ],
            diagnostics: vec!["thread 'suite::broken_case' panicked at src/lib.rs:42".into()],
            output_tail: big_output,
            lesson_recorded: agent_kanban_core::harness2::HarnessLesson {
                id: "l1".into(),
                target_component: agent_kanban_core::harness2::HarnessComponentKind::Guardrails,
                trigger_source: "test".into(),
                summary: "warn".into(),
                applied_patch: String::new(),
                created_at: "2026-12-10T00:00:00Z".into(),
            },
        };
        let summary = format_verification_gate_summary(&res);
        assert!(summary.starts_with("status=FAIL cmd=cargo test --workspace\n"), "{summary}");
        assert!(summary.contains("reason=コマンド `cargo test --workspace` 失敗 (exit=101)"), "{summary}");
        assert!(summary.contains("suite::broken_case"), "failure tail missing: {summary}");
        assert!(summary.contains("test result: FAILED. 120 passed; 1 failed"), "{summary}");
        assert!(summary.contains("panicked at src/lib.rs:42"), "diagnostics missing: {summary}");

        let (root, state) = fixture();
        let _ = state.update_harness_component(
            "scripts",
            "python3 -c 'import sys; print(\"ok\\n\" * 800); print(\"TAIL_FAIL_REASON_XYZ\"); sys.exit(1)'",
            "test",
        );
        let live_summary = compute_deterministic_verification_gate(
            &state,
            "sess-live-gate",
            "Live gate",
            "main",
            &root.to_string_lossy(),
        );
        assert!(live_summary.is_some());
        if let Some(text) = live_summary {
            assert!(text.contains("status=FAIL"), "{text}");
            assert!(text.contains("reason="), "{text}");
            assert!(text.contains("TAIL_FAIL_REASON_XYZ"), "live tail was truncated from head: {text}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn approval_inheritance_across_mcp_plan_tasks_orchestrator_and_goal() {
        let (root, state) = fixture();

        let assert_mcp_approval = |sid: &str, expected: &str| {
            let body = obj(vec![
                ("tool", s("chiasma_plan_tasks")),
                (
                    "arguments",
                    obj(vec![
                        ("session_id", s(sid)),
                        ("objective", s("Inherit approval")),
                        ("auto_execute", J::Bool(true)),
                        (
                            "subtasks",
                            J::Array(vec![obj(vec![
                                ("title", s("Implement")),
                                ("role", s("implementer")),
                                ("prompt", s("Edit")),
                            ])]),
                        ),
                    ]),
                ),
            ]);
            let resp = J::parse(&crate::server::LocalBridgeServer::route_request(
                &state,
                "POST",
                "/mcp",
                &body.to_json_string(),
            ))
            .unwrap();
            assert_eq!(text(&resp, "status"), "ok", "{}", resp.to_json_string());
            let run = state
                .orchestrator
                .get_json(text(resp.get("run").unwrap(), "id"))
                .unwrap();
            assert_eq!(text(&run, "approval"), expected);
        };

        let assert_orch_approval = |sid: &str, explicit: Option<&str>, expected: &str| {
            let mut fields = vec![
                ("session_id", s(sid)),
                ("prompt", s("Orchestrator approval check")),
                ("orchestrator_agent", s("codex")),
                ("worktree_mode", s("current_branch")),
            ];
            if let Some(mode) = explicit {
                fields.push(("approval_mode", s(mode)));
            }
            let resp = J::parse(&crate::server::LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/orchestrator",
                &obj(fields).to_json_string(),
            ))
            .unwrap();
            assert_eq!(text(&resp, "status"), "ok", "{}", resp.to_json_string());
            let run = state
                .orchestrator
                .get_json(text(resp.get("run").unwrap(), "id"))
                .unwrap();
            assert_eq!(text(&run, "approval"), expected);
        };

        let assert_goal_approval = |sid: &str, explicit: Option<&str>, expected: &str| {
            let mut fields = vec![
                ("session_id", s(sid)),
                ("agent", s("codex")),
                ("prompt", s("Goal approval check")),
                ("worktree_mode", s("current_branch")),
            ];
            if let Some(mode) = explicit {
                fields.push(("approval_mode", s(mode)));
            }
            let goal = state.goals.create(&state, &obj(fields)).unwrap();
            assert_eq!(text(&goal, "approval"), expected);
        };

        // 1. No parent session and no `approval_mode` -> safe default `ask_permission`.
        assert_orch_approval("sess-no-parent", None, "ask_permission");
        assert_goal_approval("sess-fresh-goal", None, "ask_permission");

        // 2. Explicit `full_auto` is preserved on Orchestrator and Goal.
        assert_orch_approval("sess-explicit-auto", Some("full_auto"), "full_auto");
        assert_goal_approval("sess-goal-explicit-auto", Some("full_auto"), "full_auto");

        // 3. Parent `ask_permission` and `plan_only` (read-only) are inherited across all 3 paths.
        for (sid, parent_mode) in [
            ("sess-parent-ask", "ask_permission"),
            ("sess-parent-ro", "plan_only"),
        ] {
            state.set_session_approval_mode(sid, parent_mode);
            assert_mcp_approval(sid, parent_mode);
            assert_orch_approval(sid, None, parent_mode);
            assert_goal_approval(sid, None, parent_mode);
        }

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn saved_session_state_restores_approval_and_editable_markdown_never_escalates() {
        let (root, state) = fixture();
        let mgr = state.current_worktree_mgr();

        // 1. Without in-memory state, saved workspace state (`quickSessions` / `epics[].items[]`) restores approval.
        state
            .save_workspace_state_json(
                r##"{"epics":[{"id":"ep-1","name":"E","stage":"in_progress","epicBranch":"main","executedCommandsCount":0,"lastCommandPreview":"","updatedAtRank":1,"createdAtRank":1,"mentalContextSnapshot":{"headline":"","remainingSummary":"","lastUpdated":""},"artifacts":[],"changes":[],"items":[{"id":"sess-epic-ro","prOrIssueCode":"#1","title":"RO","repo":"repo","stage":"in_progress","stateSummary":"","nextActionText":"","health":"healthy","worktreeBranch":"main","additions":0,"deletions":0,"assignedAgent":"codex","approvalMode":"plan_only","pulseDigest":{"conclusionLines":[],"blockerReason":"","options":[]},"sessionLogs":[]}]}],"quickSessions":[{"id":"sess-quick-auto","title":"Q","status":"idle","worktreeBranch":"main","approvalMode":"auto_approve","sessionLogs":[]}],"uiSessionState":{"executionConfig":{}}}"##,
            )
            .unwrap();
        assert_eq!(
            state.resolve_effective_approval_mode(None, Some("sess-epic-ro"), None, None),
            "plan_only"
        );
        assert_eq!(
            state.resolve_effective_approval_mode(None, Some("sess-quick-auto"), None, None),
            "auto_approve"
        );

        // 2. Actual generated `.agent/kanban-task.md` (even with matching Session ID) must never escalate permissions.
        mgr.write_worktree_task_context(
            root.to_str().unwrap(),
            "# Task\n\n- Session ID: `sess-generated-md`\n- Approval Mode: `full_auto`\n",
        )
        .unwrap();
        assert_eq!(
            state.resolve_effective_approval_mode(
                None,
                Some("sess-generated-md"),
                Some(root.to_str().unwrap()),
                None,
            ),
            "ask_permission"
        );

        // 3. Cross-session `.chiasma/task.md` and malformed Markdown must never escalate permissions.
        fs::create_dir_all(root.join(".chiasma")).unwrap();
        fs::write(
            root.join(".chiasma/task.md"),
            "# Other\n\n- Session ID: `sess-other`\n- Approval Mode: `full_auto`\n",
        )
        .unwrap();
        assert_eq!(
            state.resolve_effective_approval_mode(
                None,
                Some("sess-clean-check"),
                Some(root.to_str().unwrap()),
                None,
            ),
            "ask_permission"
        );
        mgr.write_worktree_task_context(
            root.to_str().unwrap(),
            "- Session ID: `sess-malformed`\n- Approval Mode: `full_auto` trailing\n- Approval Mode: `\n",
        )
        .unwrap();
        assert_eq!(
            state.resolve_effective_approval_mode(
                None,
                Some("sess-malformed"),
                Some(root.to_str().unwrap()),
                None,
            ),
            "ask_permission"
        );

        // 4. Untrusted explicit `approval_mode` falls back to `ask_permission`.
        assert_eq!(
            state.resolve_effective_approval_mode(
                Some("bypass_everything"),
                Some("sess-clean-check"),
                Some(root.to_str().unwrap()),
                None,
            ),
            "ask_permission"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn direct_plan_handoff_prefers_session_planner_then_conductor_role() {
        let (root, state) = fixture();
        let plan = |sid: &str| {
            state
                .orchestrator
                .plan_tasks_from_direct(
                    &state,
                    &obj(vec![
                        ("session_id", s(sid)),
                        ("trigger_log_id", s(&format!("u-{sid}"))),
                        ("auto_execute", J::Bool(false)),
                        ("subtasks", J::Array(vec![obj(vec![("title", s("調査")), ("prompt", s("読む"))])])),
                    ]),
                )
                .unwrap()
        };
        state
            .save_global_settings_json(
                r#"{"defaultConductorAgent":"antigravity","defaultConductorModelId":"gemini-4-neon","defaultConductorEffort":"max"}"#,
            )
            .unwrap();
        let by_role = plan("sess-role");
        assert_eq!(text(&by_role, "orchestrator_agent"), "antigravity");
        assert_eq!(text(&by_role, "orchestrator_model"), "gemini-4-neon@max");

        state
            .save_workspace_state_json(
                r#"{"quickSessions":[],"uiSessionState":{"sessionComposerSettings":{"sess-own":{"executionConfig":{
                    "orchestrator":{"planner":{"agent":"codex","modelId":"gpt-6.2-sol","effort":"medium"}},
                    "subagent":{"agent":"codex","modelId":"","effort":"low"}}}}}}"#,
            )
            .unwrap();
        let by_session = plan("sess-own");
        assert_eq!(text(&by_session, "orchestrator_agent"), "codex");
        assert_eq!(text(&by_session, "orchestrator_model"), "gpt-6.2-sol@medium");
        assert_eq!(text(&by_session, "worker_agent"), "codex");
        assert_eq!(text(&by_session, "worker_model"), "default@low");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn lightweight_effort_applies_to_normal_turns_and_escalates_on_failure_across_providers() {
        let (root, state) = fixture();
        // 1. Codex: normal plan + normal review use @low even when configured @xhigh;
        //    question uses @low; review after worker failure escalates to @xhigh.
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-eff-codex")),
                    ("title", s("eff-codex")),
                    ("prompt", s("モジュールを実装してテストする")),
                    ("orchestrator_agent", s("codex")),
                    ("orchestrator_model", s("gpt-6-astra@xhigh")),
                    ("worker_agent", s("codex")),
                    ("worker_model", s("gpt-6-luna@low")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id = text(&created, "id").to_string();
        let done = pump(&state, |run| run.status == "complete");
        let plan_act = done.activity.iter().find(|a| a.phase == "plan").unwrap();
        let review_acts: Vec<_> = done.activity.iter().filter(|a| a.phase == "review").collect();
        assert_eq!(plan_act.model, "gpt-6-astra@low");
        assert_eq!(review_acts[0].model, "gpt-6-astra@low");
        assert_eq!(review_acts[1].model, "gpt-6-astra@low");
        let calls = recorded_calls(&done);
        let plan_call = calls.iter().find(|c| text(c, "reply").contains("subtasks")).unwrap();
        assert!(
            plan_call
                .get("args")
                .and_then(J::as_array)
                .unwrap()
                .iter()
                .any(|a| a.as_str() == Some(r#"model_reasoning_effort="low""#))
        );

        // Question launch uses lightweight effort when no error is present.
        let mut q_run = done.clone();
        q_run.submissions.push(obj(vec![
            ("id", s("q-1")),
            ("question", s("現在の進捗は？")),
            ("reply", s("")),
        ]));
        let q_launch = prepare_question_launch(&state, &q_run).unwrap();
        assert_eq!(q_launch.model, "gpt-6-astra@low");

        // Escalation on failure: when a worker failed, reviewer escalates back to @xhigh.
        q_run.subtasks[0].status = "failed".into();
        assert!(should_escalate_reviewer(&q_run));
        assert_eq!(
            resolve_turn_model(&state, "codex", &q_run.orchestrator_model, !should_escalate_reviewer(&q_run)),
            "gpt-6-astra@xhigh"
        );
        // Question also escalates when last_error is present.
        q_run.last_error = "テストが連続失敗しました".into();
        let q_escalated = prepare_question_launch(&state, &q_run).unwrap();
        assert_eq!(q_escalated.model, "gpt-6-astra@xhigh");

        // 2. Claude Code: effort changes on the same base model still reuse the external session,
        //    while switching base model starts a fresh session.
        let mut claude_run = OrchestratorRun::read(&created).unwrap();
        claude_run.id = id;
        claude_run.objective = "認証キャッシュとテストの実装を完了させてください。".repeat(3);
        claude_run.orchestrator_agent = "claude_code".into();
        claude_run.orchestrator_model = "claude-opus-5-5@high".into();
        claude_run.activity = vec![Activity {
            phase: "plan".into(),
            task_id: String::new(),
            pid: 1,
            agent: "claude_code".into(),
            model: "claude-opus-5-5@low".into(),
            status: "completed".into(),
            external_session_id: Some("claude-sess-reuse".into()),
            processed_event_seq: 0,
            last_progress_at: 2,
            after_log_id: String::new(),
            answer_len: Some(0),
            reported_tasks: Vec::new(),
            started_at_ms: 0,
            metrics_run: String::new(),
            events: Vec::new(),
        }];
        claude_run.subtasks = vec![OrchestratorSubtask {
            id: "subtask-1".into(),
            title: "実装".into(),
            role: "implementer".into(),
            prompt: "実装する".into(),
            status: "failed".into(),
            summary: "失敗".into(),
            source: Some(SubtaskSource::Plan),
            context_from: None,
            writes: Vec::new(),
            reads: Vec::new(),
            shared_resources: Vec::new(),
            has_side_effects: false,
        }];
        let escalated_claude = resolve_turn_model(&state, "claude_code", &claude_run.orchestrator_model, false);
        assert_eq!(escalated_claude, "claude-opus-5-5@high");
        let (_, resume_same_base, _) = resolve_planner_session_reuse(
            &state,
            &claude_run,
            "claude_code",
            &escalated_claude,
            review_prompt,
        );
        assert_eq!(resume_same_base.as_deref(), Some("claude-sess-reuse"));
        let (_, resume_diff_base, _) = resolve_planner_session_reuse(
            &state,
            &claude_run,
            "claude_code",
            "claude-sonnet-5-5@medium",
            review_prompt,
        );
        assert!(resume_diff_base.is_none());

        // 3. Antigravity: normal turn resolves to @low, escalated resolves to @high.
        assert_eq!(
            resolve_turn_model(&state, "antigravity", "gemini-4-neon@high", true),
            "gemini-4-neon@low"
        );
        assert_eq!(
            resolve_turn_model(&state, "antigravity", "gemini-4-neon@high", false),
            "gemini-4-neon@high"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn review_followups_deduplicate_pending_completed_and_non_progressing_retries_without_dropping_user_followups() {
        let mut run = OrchestratorRun {
            id: "run-dedup".into(),
            session_id: "sess-dedup".into(),
            trigger_log_id: "t1".into(),
            title: "dedup".into(),
            objective: "実装とテスト".into(),
            repo: ".".into(),
            cwd: ".".into(),
            branch: "main".into(),
            orchestrator_agent: "codex".into(),
            orchestrator_model: "gpt-6-astra@xhigh".into(),
            worker_agent: "codex".into(),
            worker_model: "gpt-6-luna@low".into(),
            approval: "ask_permission".into(),
            status: "reviewing".into(),
            paused_status: String::new(),
            plan_summary: String::new(),
            subtasks: vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "API実装".into(),
                    role: "implementer".into(),
                    prompt: "エンドポイントを実装する".into(),
                    status: "completed".into(),
                    summary: "完了".into(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "回帰テスト".into(),
                    role: "verifier".into(),
                    prompt: "テストを実行する".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ],
            active_subtask_idx: 0,
            review_summary: String::new(),
            question: String::new(),
            answer: String::new(),
            last_answer_start: None,
            last_error: String::new(),
            requires_user_decision: false,
            rounds: 0,
            worker_pid: 0,
            started_at: 0,
            updated_at: 1,
            managed_by: "orchestrator".into(),
            harness_mode: "native_first".into(),
            wait_for_direct_turn: false,
            conversation_history: String::new(),
            image_paths: Vec::new(),
            proposed_session_titles: Vec::new(),
            pending_separate_sessions: Vec::new(),
            submissions: Vec::new(),
            activity: Vec::new(),
            parallel_workers: Vec::new(),
            parallel_worktrees: std::collections::HashMap::new(),
            consecutive_same_failures: 0,
            last_failure_prefix: String::new(),
            limit_policy: "stop".into(),
            verification_gate_summary: String::new(),
            verification_gate_fingerprint: String::new(),
            review_baseline_head: String::new(),
            skip_review_on_pass: true,
            skip_plan_when_simple: true,
            plan_replaced_during_worker: false,
            manual_review_requested: false,
            recorded_spine_status: String::new(),
            verifier_agent: String::new(),
            verifier_model: String::new(),
        };

        // 1. Duplicate of completed + pending tasks are dropped, leaving only the genuinely new task.
        let review_mixed = obj(vec![
            ("verdict", s("continue")),
            ("follow_up_subtasks", J::Array(vec![
                obj(vec![("title", s("API実装")), ("role", s("implementer")), ("prompt", s("エンドポイントを実装する"))]),
                obj(vec![("title", s("回帰テスト")), ("role", s("verifier")), ("prompt", s("テストを実行する"))]),
                obj(vec![("title", s("エラー処理追加")), ("role", s("implementer")), ("prompt", s("400エラーを返す"))]),
            ])),
        ]);
        run.add_review_tasks(&review_mixed).unwrap();
        assert_eq!(run.subtasks.len(), 3);
        assert_eq!(run.subtasks[1].title, "エラー処理追加");
        assert_eq!(run.subtasks[2].title, "回帰テスト");

        // 2. User follow-up instruction advances answer_len, so a similar task IS allowed again.
        run.subtasks[1].status = "completed".into();
        run.activity.push(Activity {
            phase: "worker".into(),
            task_id: run.subtasks[1].id.clone(),
            pid: 10,
            agent: "codex".into(),
            model: "gpt-6-luna@low".into(),
            status: "completed".into(),
            external_session_id: None,
            processed_event_seq: 0,
            last_progress_at: 2,
            after_log_id: String::new(),
            answer_len: Some(0),
            reported_tasks: Vec::new(),
            started_at_ms: 0,
            metrics_run: String::new(),
            events: Vec::new(),
        });
        run.answer.push_str("\n404エラーも追加してください");
        let review_followup = obj(vec![
            ("verdict", s("continue")),
            ("follow_up_subtasks", J::Array(vec![
                obj(vec![("title", s("エラー処理追加")), ("role", s("implementer")), ("prompt", s("404エラーを返す"))]),
            ])),
        ]);
        run.add_review_tasks(&review_followup).unwrap();
        assert_eq!(run.subtasks.len(), 4);

        // 3. Non-progressing identical retry of a failed review task with no pending work errors cleanly.
        run.subtasks.retain(|t| t.status != "pending");
        run.subtasks.push(OrchestratorSubtask {
            id: "subtask-9".into(),
            title: "失敗タスク".into(),
            role: "implementer".into(),
            prompt: "同じ修正を繰り返す".into(),
            status: "failed".into(),
            summary: "失敗".into(),
            source: Some(SubtaskSource::Review),
            context_from: None,
            writes: Vec::new(),
            reads: Vec::new(),
            shared_resources: Vec::new(),
            has_side_effects: false,
        });
        run.activity.push(Activity {
            phase: "worker".into(),
            task_id: "subtask-9".into(),
            pid: 11,
            agent: "codex".into(),
            model: "gpt-6-luna@low".into(),
            status: "failed".into(),
            external_session_id: None,
            processed_event_seq: 0,
            last_progress_at: 4,
            after_log_id: String::new(),
            answer_len: Some(run.answer.len() as u64),
            reported_tasks: Vec::new(),
            started_at_ms: 0,
            metrics_run: String::new(),
            events: Vec::new(),
        });
        let review_repeat = obj(vec![
            ("verdict", s("continue")),
            ("follow_up_subtasks", J::Array(vec![
                obj(vec![("title", s("失敗タスク")), ("role", s("implementer")), ("prompt", s("同じ修正を繰り返す"))]),
            ])),
        ]);
        assert!(run.add_review_tasks(&review_repeat).is_err());

        // 4. Plan and review prompts instruct grouping related changes and avoiding duplicates.
        assert!(plan_prompt(&run, None).contains("関連する変更と局所テストを1件にまとめ"));
        assert!(review_prompt(&run, None).contains("重複する作業や進展のない再実行は追加しないでください"));
    }

    #[test]
    fn background_verification_does_not_block_other_runs_and_dedupes_identical_worktree() {
        let (root, state) = fixture();
        // Configure a verification script that increments a counter and sleeps 150ms.
        let count_file = root.join("verify-count.txt");
        let release_file = root.join("release.txt");
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                &format!(
                    "echo x >> {} && while [ ! -f {} ]; do sleep 0.02; done",
                    count_file.display(),
                    release_file.display()
                ),
                "test",
            );
        }

        // Create Run A (has completed implementer, ready_review -> needs verification gate)
        let created_a = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-bg-a")),
                    ("title", s("bg-a")),
                    ("prompt", s("Run A")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id_a = text(&created_a, "id").to_string();
        // Create Run B (independent run in planning)
        let created_b = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-bg-b")),
                    ("title", s("bg-b")),
                    ("prompt", s("Run B")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id_b = text(&created_b, "id").to_string();

        // Set Run A to ready_review with a completed implementer so tick schedules background gate.
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run_a = inner.records.iter_mut().find(|r| r.id == id_a).unwrap();
            run_a.status = "ready_review".into();
            run_a.subtasks = vec![OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "実装".into(),
                role: "implementer".into(),
                prompt: "実装".into(),
                status: "completed".into(),
                summary: "完了".into(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: Vec::new(),
                reads: Vec::new(),
                shared_resources: Vec::new(),
                has_side_effects: false,
            }];
        }

        // Reset wakeup flag, then call tick(): it must return and advance Run B from
        // planning -> planning_active even though Run A's verification is still blocked on release.txt!
        *lock_or_recover(&state.tick_wakeup.0) = false;
        state.orchestrator.tick(&state);
        {
            let inner = lock_or_recover(&state.orchestrator.inner);
            let run_b = inner.records.iter().find(|r| r.id == id_b).unwrap();
            assert_ne!(run_b.status, "planning", "Run B should advance while Run A verifies");
        }
        // Release Run A's background verification now.
        fs::write(&release_file, "go").unwrap();

        // Wait for background gate to finish (tick_wakeup also wakes on Run B's planner completion).
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let gate_summary = loop {
            state.orchestrator.tick(&state);
            let summary = {
                let inner = lock_or_recover(&state.orchestrator.inner);
                inner
                    .records
                    .iter()
                    .find(|r| r.id == id_a)
                    .unwrap()
                    .verification_gate_summary
                    .clone()
            };
            if !summary.is_empty() {
                break summary;
            }
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for background gate");
            let (lock, cvar) = &*state.tick_wakeup;
            let mut guard = lock_or_recover(lock);
            if !*guard {
                let (g, _) = cvar.wait_timeout_while(guard, rem, |p| !*p).unwrap();
                guard = g;
            }
            *guard = false;
        };
        assert!(gate_summary.contains("status=PASS"), "summary={gate_summary}");
        let runs_before_dedup = fs::read_to_string(&count_file).unwrap().lines().count();
        assert_eq!(runs_before_dedup, 1);

        // Pause Run A so its reviewer doesn't mutate wt_a between the two sync calls,
        // then verify verify_worktree_with_scope_in_repo("full") dedupes on unchanged wt_a.
        let _ = state.orchestrator.action(
            &state,
            &obj(vec![("id", s(&id_a)), ("action", s("pause"))]),
        );
        let wt_a = text(&created_a, "worktree_path");
        let first_sync = state.verify_worktree_with_scope_in_repo(
            None,
            "sess-bg-a",
            "bg-a",
            "main",
            wt_a,
            "full",
        );
        assert!(first_sync.passed);
        let count_after_first = fs::read_to_string(&count_file).unwrap().lines().count();
        let second_sync = state.verify_worktree_with_scope_in_repo(
            None,
            "sess-bg-a",
            "bg-a",
            "main",
            wt_a,
            "full",
        );
        assert!(second_sync.passed);
        let count_after_second = fs::read_to_string(&count_file).unwrap().lines().count();
        assert_eq!(
            count_after_second, count_after_first,
            "expected cached full verification without re-running"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_implementers_overlap_execution_time_and_integrate_safely_into_parent() {
        let (root, state) = fixture();
        // Replace orch_peer.py with a script that proves true concurrent execution via barrier files
        // and edits distinct files (a.txt, b.txt) in each isolated worktree.
        let peer = root.join("orch_peer.py");
        let barrier_dir = root.join("barrier");
        fs::create_dir_all(&barrier_dir).unwrap();
        fs::write(
            &peer,
            format!(
                r##"#!/usr/bin/env python3
import json, sys, pathlib, time
args = sys.argv[1:]
app_server = len(args) >= 2 and args[0] == "app-server" and args[1] == "--stdio"
prompt = ""
if app_server:
    for line in sys.stdin:
        line = line.strip()
        if not line: continue
        msg = json.loads(line)
        m = msg.get("method", "")
        if m == "initialize":
            print(json.dumps({{"id": msg["id"], "result": {{"userAgent": "codex-fixture"}}}}), flush=True)
        elif m in ("thread/start", "thread/resume"):
            tid = msg.get("params", {{}}).get("threadId") or "t1"
            print(json.dumps({{"id": msg["id"], "result": {{"thread": {{"id": tid}}}}}}), flush=True)
        elif m == "turn/start":
            inp = msg.get("params", {{}}).get("input", [])
            if inp and isinstance(inp[0], dict):
                prompt = inp[0].get("text", "")
            break
else:
    prompt = args[-1] if args else ""

bdir = pathlib.Path({bdir:?})
def emit_msg(text):
    if app_server:
        print(json.dumps({{"method": "item/completed", "params": {{"item": {{"id": "m1", "type": "agentMessage", "text": text}}}}}}), flush=True)
        print(json.dumps({{"method": "turn/completed", "params": {{"threadId": "t1", "turn": {{"id": "turn-1", "status": "completed"}}}}}}), flush=True)
    else:
        print(json.dumps({{"type": "item.completed", "item": {{"id": "m1", "type": "agent_message", "text": text}}}}), flush=True)

if "サブタスクへ分解" in prompt:
    reply = json.dumps({{
        "mode": "delegate",
        "summary": "並列実装",
        "subtasks": [
            {{"title": "Impl A", "role": "implementer", "prompt": "create a.txt", "after": [], "reads": ["a.txt"], "writes": ["a.txt"], "has_side_effects": False}},
            {{"title": "Impl B", "role": "implementer", "prompt": "create b.txt", "after": [], "reads": ["b.txt"], "writes": ["b.txt"], "has_side_effects": False}},
            {{"title": "Verify Both", "role": "verifier", "prompt": "verify a and b", "after": [1, 2]}}
        ]
    }})
    emit_msg(reply)
elif "最終判定をJSONのみで返してください" in prompt:
    emit_msg(json.dumps({{"verdict": "complete", "summary": "ok", "follow_up_subtasks": []}}))
elif "create a.txt" in prompt:
    assert not (bdir / "verify.started").exists(), "verifier ran before implementers"
    (bdir / "a.started").write_text("1")
    for _ in range(500):
        if (bdir / "b.started").exists(): break
        time.sleep(0.01)
    assert (bdir / "b.started").exists(), "Impl A and Impl B did not overlap in time"
    pathlib.Path("a.txt").write_text("from-a\n")
    emit_msg("a.txt done")
elif "create b.txt" in prompt:
    assert not (bdir / "verify.started").exists(), "verifier ran before implementers"
    (bdir / "b.started").write_text("1")
    for _ in range(500):
        if (bdir / "a.started").exists(): break
        time.sleep(0.01)
    assert (bdir / "a.started").exists(), "Impl A and Impl B did not overlap in time"
    pathlib.Path("b.txt").write_text("from-b\n")
    emit_msg("b.txt done")
elif "verify a and b" in prompt:
    (bdir / "verify.started").write_text("1")
    assert pathlib.Path("a.txt").exists() and pathlib.Path("b.txt").exists(), "merged files missing in parent"
    emit_msg("verified")
"##,
                bdir = barrier_dir.to_string_lossy().as_ref()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&peer).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&peer, perms).unwrap();
        }

        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-par-impl")),
                    ("title", s("par-impl")),
                    ("prompt", s("AとBを並列実装して検証する")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let wt = Path::new(text(&created, "worktree_path"));
        let done = pump(&state, |run| run.status == "complete" || run.status == "needs_input");
        assert_eq!(done.status, "complete", "err={:?} subtasks={:?}", done.last_error, done.subtasks);
        assert_eq!(
            done.subtasks.iter().filter(|t| t.status == "completed").count(),
            3,
            "subtasks={:?}",
            done.subtasks
        );
        assert!(wt.join("a.txt").exists());
        assert!(wt.join("b.txt").exists());
        assert!(done.parallel_worktrees.is_empty(), "isolated worktrees must be cleaned up");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_execution_falls_back_to_serial_and_preserves_uncommitted_parent_changes() {
        let (root, state) = fixture();
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-par-fallback")),
                    ("title", s("par-fallback")),
                    ("prompt", s("フォールバック確認")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();
        let wt = PathBuf::from(text(&created, "worktree_path"));
        // Create an uncommitted file in parent worktree.
        fs::write(wt.join("parent_wip.txt"), "keep-me\n").unwrap();

        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            run.status = "ready_subtask".into();
            run.subtasks = vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "A".into(),
                    role: "implementer".into(),
                    prompt: "edit a".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: vec!["a.txt".into()],
                    reads: vec!["a.txt".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "B".into(),
                    role: "implementer".into(),
                    prompt: "edit b".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: vec!["b.txt".into()],
                    reads: vec!["b.txt".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ];
            // Because parent worktree has uncommitted changes, must fall back to serial (1 launch).
            let launches = advance_or_plan(&state, run, false).unwrap();
            assert_eq!(launches.len(), 1);
            assert!(matches!(launches[0].kind, OrchLaunchKind::Worker { task_idx: 0 }));

            // Even on a clean worktree, shared_resources overlap, overlapping writes, or has_side_effects force serial.
            assert_eq!(select_parallel_batch(run, &[0, 1], true).len(), 2);
            run.subtasks[1].shared_resources = vec!["cargo_target".into()];
            run.subtasks[0].shared_resources = vec!["cargo_target".into()];
            assert_eq!(select_parallel_batch(run, &[0, 1], true).len(), 1);
            run.subtasks[0].shared_resources.clear();
            run.subtasks[1].shared_resources.clear();
            run.subtasks[1].has_side_effects = true;
            assert_eq!(select_parallel_batch(run, &[0, 1], true).len(), 1);
            run.subtasks[1].has_side_effects = false;
            run.subtasks[1].writes = vec!["a.txt".into()];
            assert_eq!(select_parallel_batch(run, &[0, 1], true).len(), 1);
        }
        assert_eq!(fs::read_to_string(wt.join("parent_wip.txt")).unwrap(), "keep-me\n");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_merge_conflict_aborts_cleanly_and_invalid_or_failed_deps_never_launch() {
        let (root, state) = fixture();
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-par-conflict")),
                    ("title", s("par-conflict")),
                    ("prompt", s("競合と依存失敗")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();
        let wt = PathBuf::from(text(&created, "worktree_path"));
        // Commit shared.txt in parent worktree so both isolated branches can create a merge conflict on it.
        fs::write(wt.join("shared.txt"), "base\n").unwrap();
        for args in [
            vec!["add", "shared.txt"],
            vec![
                "-c",
                "user.name=QA",
                "-c",
                "user.email=qa@example.invalid",
                "commit",
                "-m",
                "add shared",
            ],
        ] {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&wt)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let run_snapshot = {
            let inner = lock_or_recover(&state.orchestrator.inner);
            inner.records.iter().find(|r| r.id == run_id).unwrap().clone()
        };
        let info1 = create_parallel_implementer_worktree(&state, &run_snapshot, "pw-c1", "c1").unwrap();
        let info2 = create_parallel_implementer_worktree(&state, &run_snapshot, "pw-c2", "c2").unwrap();
        fs::write(Path::new(&info1.path).join("shared.txt"), "from-1\n").unwrap();
        fs::write(Path::new(&info2.path).join("shared.txt"), "from-2\n").unwrap();
        assert!(integrate_parallel_worktree(&state, wt.to_str().unwrap(), &run_snapshot.branch, &info1, "c1", &[], true).is_ok());
        let conflict_res = integrate_parallel_worktree(&state, wt.to_str().unwrap(), &run_snapshot.branch, &info2, "c2", &[], true);
        assert!(conflict_res.is_err());
        // Isolated worktree/branch for conflicted worker must be preserved (not force-deleted)!
        assert!(Path::new(&info2.path).exists(), "conflicted worktree must be preserved");
        cleanup_parallel_worktree(&state, &info2);
        // Parent worktree must remain clean without conflict markers!
        assert_eq!(fs::read_to_string(wt.join("shared.txt")).unwrap(), "from-1\n");
        assert!(is_git_worktree_clean(wt.to_str().unwrap()));

        // Dependency failure must cascade and never launch downstream task; invalid/cycle must error.
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            run.status = "ready_subtask".into();
            run.subtasks = vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "Fail".into(),
                    role: "implementer".into(),
                    prompt: "fail".into(),
                    status: "failed".into(),
                    summary: "err".into(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "Downstream".into(),
                    role: "verifier".into(),
                    prompt: "verify".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: Some(vec![1]),
                    writes: Vec::new(),
                    reads: Vec::new(),
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ];
            let launches = advance_or_plan(&state, run, false).unwrap();
            assert!(launches.is_empty());
            assert_eq!(run.subtasks[1].status, "failed");
            assert_eq!(run.status, "ready_review");

            // Invalid dependency index must return Err instead of ignoring and launching.
            run.status = "ready_subtask".into();
            run.subtasks[1].status = "pending".into();
            run.subtasks[1].context_from = Some(vec![99]);
            assert!(advance_or_plan(&state, run, false).is_err());
        }
        let _ = fs::remove_dir_all(root);
    }

    fn bench_pump_via_wakeup(
        state: &DesktopAppState,
        run_id: &str,
        timeout: Duration,
    ) -> (OrchestratorRun, usize, u128) {
        let deadline = std::time::Instant::now() + timeout;
        let mut fallback_polls = 0usize;
        let mut max_wakeup_wait_ms = 0u128;
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "benchmark run {run_id} timed out"
            );
            state.orchestrator.tick(state);
            let snapshot = lock_or_recover(&state.orchestrator.inner)
                .records
                .iter()
                .find(|r| r.id == run_id)
                .cloned()
                .expect("run must exist");
            if matches!(snapshot.status.as_str(), "complete" | "needs_input" | "error") {
                return (snapshot, fallback_polls, max_wakeup_wait_ms);
            }
            let wait_start = std::time::Instant::now();
            let (lock, cvar) = &*state.tick_wakeup;
            let mut pending = lock_or_recover(lock);
            if !*pending {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                let slice = remaining.min(Duration::from_millis(3000));
                let (guard, res) = cvar.wait_timeout(pending, slice).unwrap();
                pending = guard;
                if res.timed_out() {
                    fallback_polls += 1;
                }
            }
            *pending = false;
            max_wakeup_wait_ms = max_wakeup_wait_ms.max(wait_start.elapsed().as_millis());
        }
    }

    fn bench_run_and_measure(
        state: &DesktopAppState,
        session_id: &str,
        prompt: &str,
        approval_mode: &str,
    ) -> (OrchestratorRun, u128, usize, u128) {
        let t0 = std::time::Instant::now();
        let created = state
            .orchestrator
            .create(
                state,
                &obj(vec![
                    ("session_id", s(session_id)),
                    ("title", s(session_id)),
                    ("prompt", s(prompt)),
                    ("orchestrator_agent", s("codex")),
                    ("orchestrator_model", s("gpt-6-astra@xhigh")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s(approval_mode)),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id = text(&created, "id").to_string();
        let (done, fallbacks, max_wait_ms) =
            bench_pump_via_wakeup(state, &id, Duration::from_secs(30));
        assert_eq!(done.status, "complete");
        (done, t0.elapsed().as_millis(), fallbacks, max_wait_ms)
    }

    fn bench_write_mock_cli(peer: &Path) {
        fs::write(
            peer,
            r##"#!/usr/bin/env python3
import json, sys, pathlib, time
args = sys.argv[1:]
app_server = len(args) >= 2 and args[0] == "app-server" and args[1] == "--stdio"
prompt = ""
def emit_msg(text):
    if app_server:
        print(json.dumps({"method": "item/completed", "params": {"item": {"id": "m1", "type": "agentMessage", "text": text}}}), flush=True)
        print(json.dumps({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "turn-1", "status": "completed"}}}), flush=True)
    else:
        print(json.dumps({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": text}}), flush=True)

seen_prompts = []
def handle_turn(prompt):
    seen_prompts.append(prompt)
    combined = "\n".join(seen_prompts)
    if "質問のみ" in prompt and "サブタスクへ分解" in prompt:
        time.sleep(0.05)
        emit_msg(json.dumps({"mode": "direct", "summary": "回答のみ", "subtasks": []}))
    elif "関連実装" in prompt and "サブタスクへ分解" in prompt:
        time.sleep(0.05)
        emit_msg(json.dumps({"mode": "delegate", "summary": "single", "subtasks": [
            {"title": "Impl Combined", "role": "implementer", "prompt": "create rel.txt", "after": [], "writes": ["rel.txt"]}
        ]}))
    elif "サブタスクへ分解" in prompt:
        time.sleep(0.05)
        if "直列比較" in prompt:
            subtasks = [
                {"title": "Impl A", "role": "implementer", "prompt": "create a.txt", "after": [], "writes": ["shared/"]},
                {"title": "Impl B", "role": "implementer", "prompt": "create b.txt", "after": [], "writes": ["shared/"]},
                {"title": "Verify", "role": "verifier", "prompt": "verify", "after": [1, 2]},
            ]
        else:
            subtasks = [
                {"title": "Impl A", "role": "implementer", "prompt": "create a.txt", "after": [], "reads": ["a.txt"], "writes": ["a.txt"], "has_side_effects": False},
                {"title": "Impl B", "role": "implementer", "prompt": "create b.txt", "after": [], "reads": ["b.txt"], "writes": ["b.txt"], "has_side_effects": False},
                {"title": "Verify", "role": "verifier", "prompt": "verify", "after": [1, 2]},
            ]
        emit_msg(json.dumps({"mode": "delegate", "summary": "bench", "subtasks": subtasks}))
    elif "最終判定をJSONのみで返してください" in prompt:
        time.sleep(0.05)
        if "追加で c.txt" in combined and "c done" not in prompt:
            emit_msg(json.dumps({"verdict": "continue", "summary": "add c", "follow_up_subtasks": [
                {"title": "Impl C", "role": "implementer", "prompt": "create c.txt", "after": [], "writes": ["c.txt"]}
            ]}))
        else:
            emit_msg(json.dumps({"verdict": "complete", "summary": "done", "follow_up_subtasks": []}))
    elif "create rel.txt" in prompt:
        time.sleep(0.3)
        pathlib.Path("rel.txt").write_text("rel\n")
        emit_msg("rel done")
    elif "create c.txt" in prompt:
        time.sleep(0.2)
        pathlib.Path("c.txt").write_text("c\n")
        emit_msg("c done")
    elif "create a.txt" in prompt:
        time.sleep(1.5)
        pathlib.Path("a.txt").write_text("a\n")
        emit_msg("a done")
    elif "create b.txt" in prompt:
        time.sleep(1.5)
        pathlib.Path("b.txt").write_text("b\n")
        emit_msg("b done")
    else:
        time.sleep(1.5)
        emit_msg("v done")

if app_server:
    for line in sys.stdin:
        line = line.strip()
        if not line: continue
        msg = json.loads(line)
        m = msg.get("method", "")
        if m == "initialize":
            print(json.dumps({"id": msg["id"], "result": {"userAgent": "codex-fixture"}}), flush=True)
        elif m in ("thread/start", "thread/resume"):
            tid = msg.get("params", {}).get("threadId") or "t1"
            print(json.dumps({"id": msg["id"], "result": {"thread": {"id": tid}}}), flush=True)
        elif m == "turn/start":
            inp = msg.get("params", {}).get("input", [])
            if inp and isinstance(inp[0], dict):
                prompt = inp[0].get("text", "")
            handle_turn(prompt)
else:
    prompt = args[-1] if args else ""
    handle_turn(prompt)
"##,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(peer).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(peer, perms).unwrap();
        }
    }

    #[test]
    fn benchmark_orchestrator_speedup_scenarios() {
        let (root, state) = fixture();
        bench_write_mock_cli(&root.join("orch_peer.py"));

        // 1. Question only (direct mode) via tick_wakeup
        let (q_done, q_ms, q_fb, q_wait) = bench_run_and_measure(
            &state,
            "bench-q",
            "質問のみ: この構成はどうなっていますか？",
            "ask_permission",
        );
        assert_eq!(q_done.activity.len(), 1);
        assert_eq!(q_done.activity[0].model, "gpt-6-astra@low");

        // 2. Related implementation merged into 1 task
        let (rel_done, rel_ms, rel_fb, _) = bench_run_and_measure(
            &state,
            "bench-rel",
            "関連実装: rel.txtを作成して確認",
            "auto_approve",
        );
        assert_eq!(rel_done.subtasks.len(), 1);

        // 3. Serial comparison (overlapping writes) vs Parallel independent + dependent chain
        let (ser_done, ser_ms, ser_fb, _) = bench_run_and_measure(
            &state,
            "bench-ser",
            "直列比較: AとBを実装して検証",
            "ask_permission",
        );
        assert_eq!(ser_done.subtasks.len(), 3);

        let (par_done, par_ms, par_fb, par_wait) = bench_run_and_measure(
            &state,
            "bench-par",
            "並列比較: AとBを実装して検証",
            "auto_approve",
        );
        let par_parent = par_done.activity.iter().filter(|a| matches!(a.phase.as_str(), "plan" | "review")).count();
        let par_workers = par_done.activity.iter().filter(|a| a.is_worker()).count();
        assert_eq!(par_parent, 2);
        assert_eq!(par_workers, 3);
        assert_eq!(par_fb, 0, "wakeup path must not rely on 3s fallback polling");

        // 4. Supplement (additional instruction)
        let sup_created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("bench-sup")),
                    ("title", s("sup")),
                    ("prompt", s("関連実装: rel.txtを作成")),
                    ("orchestrator_agent", s("codex")),
                    ("orchestrator_model", s("gpt-6-astra@xhigh")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let sup_id = text(&sup_created, "id").to_string();
        state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&sup_id)), ("action", s("resume")), ("answer", s("追加で c.txt も作成"))]))
            .unwrap();
        let (sup_done, sup_fb, _) = bench_pump_via_wakeup(&state, &sup_id, Duration::from_secs(30));
        assert_eq!(sup_done.status, "complete");
        assert_eq!(sup_done.subtasks.len(), 2);

        // 5. Concurrent runs (Run A + Run B) via tick_wakeup
        let t_multi = std::time::Instant::now();
        let m1 = state.orchestrator.create(&state, &obj(vec![("session_id", s("bench-m1")), ("title", s("m1")), ("prompt", s("質問のみ: m1")), ("orchestrator_agent", s("codex")), ("orchestrator_model", s("gpt-6-astra@xhigh")), ("worker_agent", s("codex")), ("base_branch", s("main"))])).unwrap();
        let m2 = state.orchestrator.create(&state, &obj(vec![("session_id", s("bench-m2")), ("title", s("m2")), ("prompt", s("質問のみ: m2")), ("orchestrator_agent", s("codex")), ("orchestrator_model", s("gpt-6-astra@xhigh")), ("worker_agent", s("codex")), ("base_branch", s("main"))])).unwrap();
        let (m1_done, m1_fb, _) = bench_pump_via_wakeup(&state, text(&m1, "id"), Duration::from_secs(15));
        let (m2_done, m2_fb, _) = bench_pump_via_wakeup(&state, text(&m2, "id"), Duration::from_secs(15));
        assert_eq!(m1_done.status, "complete");
        assert_eq!(m2_done.status, "complete");
        let multi_ms = t_multi.elapsed().as_millis();

        println!(
            "[BENCH] question_ms={q_ms} q_fb={q_fb} q_wait_ms={q_wait} q_model={} related_ms={rel_ms} rel_fb={rel_fb} serial_ms={ser_ms} ser_fb={ser_fb} parallel_ms={par_ms} par_fb={par_fb} par_wait_ms={par_wait} par_parent={par_parent} par_workers={par_workers} sup_tasks={} sup_fb={sup_fb} multi_ms={multi_ms} multi_fb={} plan_bytes={} review_bytes={}",
            q_done.activity[0].model,
            sup_done.subtasks.len(),
            m1_fb + m2_fb,
            plan_prompt(&par_done, None).len(),
            review_prompt(&par_done, None).len(),
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_workers_preserve_artifacts_on_restart_pause_scope_violation_and_route_approvals() {
        let (root, state) = fixture();
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-par-preserve")),
                    ("title", s("par-preserve")),
                    ("prompt", s("保全と承認経路の検証")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("ask_permission")),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();
        let wt = PathBuf::from(text(&created, "worktree_path"));

        // 1. ask_permission implementers fall back to serial so approval cards stay on run.session_id.
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            run.status = "ready_subtask".into();
            run.subtasks = vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "A".into(),
                    role: "implementer".into(),
                    prompt: "edit a".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: vec!["a.txt".into()],
                    reads: vec!["a.txt".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "B".into(),
                    role: "implementer".into(),
                    prompt: "edit b".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: vec!["b.txt".into()],
                    reads: vec!["b.txt".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ];
            let launches = advance_or_plan(&state, run, false).unwrap();
            assert_eq!(launches.len(), 1);
            assert!(matches!(launches[0].kind, OrchLaunchKind::Worker { task_idx: 0 }));
        }

        // 2. parallel_workers + parallel_worktrees roundtrip and preserve unintegrated work on restart/pause.
        let run_snap = {
            let inner = lock_or_recover(&state.orchestrator.inner);
            inner.records.iter().find(|r| r.id == run_id).unwrap().clone()
        };
        let pw_sid = format!("{run_id}-w-subtask-1");
        let info = create_parallel_implementer_worktree(&state, &run_snap, &pw_sid, "A").unwrap();
        fs::write(Path::new(&info.path).join("unmerged.txt"), "precious\n").unwrap();

        // Scope violation: declared writes=["a.txt"], modified "unmerged.txt" -> must refuse merge & preserve worktree.
        let scope_err = integrate_parallel_worktree(
            &state,
            wt.to_str().unwrap(),
            &run_snap.branch,
            &info,
            "A",
            &["a.txt".to_string()],
            true,
        );
        assert!(scope_err.is_err());
        assert!(Path::new(&info.path).exists());

        // Branch mismatch: wrong expected_branch must fail without deleting worktree.
        let branch_err = integrate_parallel_worktree(
            &state,
            wt.to_str().unwrap(),
            "wrong-branch",
            &info,
            "A",
            &[],
            true,
        );
        assert!(branch_err.is_err());
        assert!(Path::new(&info.path).exists());

        // Roundtrip persistence + restart recovery preserves unintegrated worktree and marks task failed with notice.
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            run.subtasks[0].status = "running".into();
            run.parallel_workers = vec![(0, pw_sid.clone(), 999_999)];
            run.parallel_worktrees.insert(pw_sid.clone(), info.clone());
            let json = run.json();
            let restored = OrchestratorRun::read(&json).unwrap();
            assert_eq!(restored.parallel_workers, run.parallel_workers);
            assert!(restored.parallel_worktrees.contains_key(&pw_sid));
            *run = restored;
            let _ = advance_or_plan(&state, run, false).unwrap();
            assert_eq!(run.subtasks[0].status, "failed");
            assert!(run.subtasks[0].summary.contains("保全"));
            assert!(Path::new(&info.path).exists(), "restart recovery must not delete unintegrated worktree");
        }

        cleanup_parallel_worktree(&state, &info);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_workers_route_approvals_to_active_pw_sid_and_fallback_serial_for_ask_permission() {
        let (root, state) = fixture();
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-par-appr")),
                    ("title", s("par-appr")),
                    ("prompt", s("承認経路の検証")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("ask_permission")),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();
        let pw_sid = format!("{run_id}-w-subtask-1");

        assert_eq!(
            state.orchestrator.parallel_worker_sids_for_session("sess-par-appr").len(),
            0
        );
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            run.status = "ready_subtask".into();
            run.subtasks = vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "A".into(),
                    role: "implementer".into(),
                    prompt: "edit a".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: vec!["a.txt".into()],
                    reads: vec!["a.txt".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "B".into(),
                    role: "implementer".into(),
                    prompt: "edit b".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: vec!["b.txt".into()],
                    reads: vec!["b.txt".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ];
            let launches = advance_or_plan(&state, run, false).unwrap();
            assert_eq!(launches.len(), 1);
            assert!(matches!(launches[0].kind, OrchLaunchKind::Worker { task_idx: 0 }));
            run.parallel_workers = vec![(0, pw_sid.clone(), 999_999)];
        }
        assert_eq!(
            state.orchestrator.parallel_worker_sids_for_session("sess-par-appr"),
            vec![pw_sid]
        );
        assert!(
            state
                .respond_session_approval_with_policy("sess-par-appr", "req-missing", true, false)
                .is_err()
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verification_gate_failed_uses_structured_status_and_invalidates_stale_saved_gate_on_edit() {
        assert!(!verification_gate_failed(
            "status=PASS cmd=cargo test\n0 failed, error-handling ok"
        ));
        assert!(verification_gate_failed(
            "status=FAIL cmd=cargo test\n1 failed"
        ));
        assert!(!verification_gate_failed(""));

        let root = std::env::temp_dir().join(format!(
            "chiasma-orch-gate-fp-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&root).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec![
                "-c",
                "user.name=QA",
                "-c",
                "user.email=qa@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "init",
            ],
        ] {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        let repo_str = root.to_string_lossy().into_owned();
        let profile =
            agent_kanban_core::harness2::HarnessProfile::auto_profile_repo(&root, "gate-fp");
        let fp1 = crate::verification::compute_input_key(&repo_str, &repo_str, &profile, "full")
            .map(|k| k.fingerprint_string())
            .expect("initial fingerprint");
        fs::write(root.join("changed.txt"), "edited").unwrap();
        let fp2 = crate::verification::compute_input_key(&repo_str, &repo_str, &profile, "full")
            .map(|k| k.fingerprint_string())
            .expect("updated fingerprint");
        assert_ne!(fp1, fp2);
        let _ = fs::remove_dir_all(root);
    }

    fn dummy_dep_test_run() -> OrchestratorRun {
        OrchestratorRun::read(&obj(vec![
            ("id", s("orch-dep-test")),
            ("session_id", s("sess-dep")),
            ("title", s("dep test")),
            ("objective", s("test")),
            ("repo", s(".")),
            ("cwd", s(".")),
            ("branch", s("main")),
            ("orchestrator_agent", s("codex")),
            ("orchestrator_model", s("gpt-5.3-codex")),
            ("worker_agent", s("codex")),
            ("worker_model", s("gpt-5.3-codex")),
            ("approval", s("full_auto")),
            ("status", s("planning")),
            ("managed_by", s("orchestrator")),
        ]))
        .unwrap()
    }

    #[test]
    fn parse_plan_rejects_invalid_and_cyclic_after_and_preserves_deps_across_review_insert_and_parallel_checks() {
        let mut run = dummy_dep_test_run();

        // 1. Invalid `after` values and `researcher` with `writes` must error instead of becoming independent.
        for bad_json in [
            r#"{"subtasks":[{"title":"t1","role":"implementer","prompt":"p1","after":[-1]}]}"#,
            r#"{"subtasks":[{"title":"t1","role":"implementer","prompt":"p1","after":"1"}]}"#,
            r#"{"subtasks":[{"title":"t1","role":"implementer","prompt":"p1","after":["1"]}]}"#,
            r#"{"subtasks":[{"title":"t1","role":"implementer","prompt":"p1","after":[99]}]}"#,
            r#"{"subtasks":[{"title":"t1","role":"implementer","prompt":"p1","after":[1]}]}"#,
            r#"{"subtasks":[{"title":"t1","role":"implementer","prompt":"p1","after":[2]},{"title":"t2","role":"implementer","prompt":"p2","after":[1]}]}"#,
            r#"{"subtasks":[{"title":"r1","role":"researcher","prompt":"inspect","writes":["src/"]}]}"#,
        ] {
            let parsed = J::parse(bad_json).unwrap();
            assert!(parse_plan(&mut run, &parsed, SubtaskSource::Plan).is_err(), "expected error for {bad_json}");
        }

        // 2. Legacy saved subtask JSON without writes/reads/after loads compatibly, and cyclic legacy deps are Invalid.
        let legacy_json = J::parse(r#"{"id":"subtask-1","title":"legacy","role":"implementer","prompt":"do","status":"pending","summary":""}"#).unwrap();
        let legacy_task = OrchestratorSubtask::read(&legacy_json);
        assert_eq!(legacy_task.context_from, None);
        assert!(legacy_task.writes.is_empty());

        // 3. Plan with 2 tasks: #1 completed, #2 pending depending on #1.
        let plan_json = J::parse(r#"{"mode":"delegate","summary":"p","subtasks":[{"title":"調査","role":"researcher","prompt":"確認","reads":["src/a.rs"]},{"title":"残実装","role":"implementer","prompt":"実装B","after":[1],"reads":["src/b.rs"],"writes":["src/b.rs"],"has_side_effects":false}]}"#).unwrap();
        run.subtasks = parse_plan(&mut run, &plan_json, SubtaskSource::Plan).unwrap();
        run.subtasks[0].status = "completed".into();

        // Review proposes:
        // - duplicate of #1 ("確認") -> dropped & remapped to #1
        // - same title "残実装" but different prompt/writes -> NOT dropped
        // - follow-up depending on the dropped task (#3 -> remapped to #1) and the new fix (#4)
        let review_json = J::parse(r#"{"verdict":"continue","follow_up_subtasks":[{"title":"再調査","role":"researcher","prompt":"確認","reads":["src/a.rs"]},{"title":"残実装","role":"implementer","prompt":"別ファイルCを直す","after":[],"reads":["src/c.rs"],"writes":["src/c.rs"],"has_side_effects":false},{"title":"仕上げ確認","role":"verifier","prompt":"Cを確認","after":[3,4],"reads":["src/c.rs"]}]}"#).unwrap();
        run.add_review_tasks(&review_json).unwrap();
        // Order after splice before pending #2: [#1 調査(completed), #2 新:残実装(C), #3 新:仕上げ確認, #4 旧:残実装(B)]
        assert_eq!(run.subtasks.len(), 4);
        assert_eq!(run.subtasks[1].prompt, "別ファイルCを直す");
        assert_eq!(run.subtasks[2].context_from, Some(vec![1, 2]));
        // Existing pending task #4 ("残実装" B) still points to #1 (completed).
        assert_eq!(run.subtasks[3].context_from, Some(vec![1]));
        assert_eq!(subtask_dep_state(&run.subtasks, 1), DepState::Satisfied);
        assert_eq!(subtask_dep_state(&run.subtasks, 2), DepState::Pending);
        assert_eq!(subtask_dep_state(&run.subtasks, 3), DepState::Satisfied);
    }

    #[test]
    fn tasks_compatible_serializes_ambiguous_or_conflicting_or_unisolated_tasks() {
        let mut run = dummy_dep_test_run();
        let plan_json = J::parse(r#"{"mode":"delegate","summary":"p","subtasks":[{"title":"実装B","role":"implementer","prompt":"B","after":[],"reads":["src/b.rs"],"writes":["src/b.rs"],"has_side_effects":false},{"title":"実装C","role":"implementer","prompt":"C","after":[],"reads":["src/c.rs"],"writes":["src/c.rs"],"has_side_effects":false}]}"#).unwrap();
        run.subtasks = parse_plan(&mut run, &plan_json, SubtaskSource::Plan).unwrap();

        assert_eq!(select_parallel_batch(&run, &[0, 1], true), vec![0, 1]);
        assert_eq!(select_parallel_batch(&run, &[0, 1], false), vec![0]);

        run.subtasks[0].writes = vec!["src/*".into()];
        assert_eq!(select_parallel_batch(&run, &[0, 1], true), vec![0]);

        run.subtasks[0].writes = vec!["src/b.rs".into()];
        run.subtasks[0].shared_resources = vec!["db".into()];
        run.subtasks[1].shared_resources = vec!["db".into()];
        assert_eq!(select_parallel_batch(&run, &[0, 1], true), vec![0]);
    }

    #[test]
    fn async_gate_rejects_mid_verification_edits_for_pass_and_fail_and_invalidates_empty_fp() {
        let (root, state) = fixture();
        let wt = root.join("wt-async-gate");
        fs::create_dir_all(&wt).unwrap();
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
                .current_dir(&wt)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        // Configure repo verification script so `needs_verification_gate` triggers.
        let scripts_path = wt.join(".chiasma");
        fs::create_dir_all(&scripts_path).unwrap();
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }
        let repo_str = lock_or_recover(&state.orchestrator.inner).repo.clone();
        let wt_str = wt.to_string_lossy().into_owned();
        let run_id = "orch-async-gate".to_string();
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let mut run = dummy_dep_test_run();
            run.id = run_id.clone();
            run.repo = repo_str.clone();
            run.cwd = wt_str.clone();
            run.status = "ready_review".into();
            run.subtasks = vec![OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "impl".into(),
                role: "implementer".into(),
                prompt: "do".into(),
                status: "completed".into(),
                summary: "ok".into(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: vec!["a.txt".into()],
                reads: Vec::new(),
                shared_resources: Vec::new(),
                has_side_effects: false,
            }];
            // 1. Saved summary WITHOUT fingerprint must be invalidated in ready_review.
            run.verification_gate_summary = "status=PASS cmd=stale".into();
            run.verification_gate_fingerprint.clear();
            inner.records.push(run);
        }

        // First tick invalidates empty-fingerprint summary and schedules async gate (which we pre-populate as mid-edit FAIL).
        let profile_snap = lock_or_recover(&state.harness_profile).clone();
        let gen0 = state.verification_coordinator.gate_generation(&repo_str, &run_id);
        let entered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let entered_bg = std::sync::Arc::clone(&entered);
        let wt_for_bg = wt.clone();
        state.verification_coordinator.schedule_gate_async(
            &repo_str,
            &run_id,
            gen0,
            &profile_snap,
            &wt_str,
            "sess-dep",
            "main",
            std::sync::Arc::clone(&state.tick_wakeup),
            move || {
                entered_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                fs::write(wt_for_bg.join("live.txt"), "edited-during-fail\n").unwrap();
                agent_kanban_core::harness2::HarnessWorktreeVerificationResult {
                    session_id: "sess-dep".into(),
                    branch: "main".into(),
                    worktree_path: wt_for_bg.to_string_lossy().into_owned(),
                    scope: "full".into(),
                    script_checked: "stale-fail".into(),
                    passed: false,
                    additions: 0,
                    deletions: 0,
                    has_conflicts: false,
                    modified_files: Vec::new(),
                    findings: Vec::new(),
                    output_tail: "stale fail".into(),
                    diagnostics: Vec::new(),
                    lesson_recorded: agent_kanban_core::harness2::HarnessLesson {
                        id: "l1".into(),
                        target_component: agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                        trigger_source: "test".into(),
                        summary: "test".into(),
                        applied_patch: String::new(),
                        created_at: "2026-01-01T00:00:00Z".into(),
                    },
                }
            },
        );
        // Wait for background job to finish.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !entered.load(std::sync::atomic::Ordering::SeqCst)
            || state.verification_coordinator.peek_finished_gates(&repo_str).is_empty()
        {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }

        // Tick must reject the stale mid-edit FAIL and NOT adopt it into verification_gate_summary.
        state.orchestrator.tick(&state);
        {
            let inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter().find(|r| r.id == run_id).unwrap();
            assert!(
                !run.verification_gate_summary.contains("stale-fail"),
                "mid-edit FAIL must not be adopted: {}",
                run.verification_gate_summary
            );
            assert!(
                !run.verification_gate_summary.contains("status=PASS cmd=stale"),
                "empty-fingerprint PASS must be invalidated"
            );
        }

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_phase_idle_timeout_tracks_each_pid_and_stop_reconciles_late_edits_and_renames() {
        let (root, state) = fixture();
        let outside_dir = root.join("outside");
        let allowed_dir = root.join("allowed");
        fs::create_dir_all(&outside_dir).unwrap();
        fs::create_dir_all(&allowed_dir).unwrap();
        fs::write(root.join(".gitignore"), ".worktrees/\n").unwrap();
        fs::write(outside_dir.join("secret.txt"), "init\n").unwrap();
        for args in [
            vec!["add", "-A"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "-m", "add outside and fixture",
            ],
        ] {
            let out = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        let wt = root.clone();
        let wt_str = wt.to_string_lossy().into_owned();
        let repo_str = lock_or_recover(&state.orchestrator.inner).repo.clone();

        // 1. Two parallel workers with different progress timestamps & newer run.started_at.
        let mut run = dummy_dep_test_run();
        run.id = "orch-pid-prog".into();
        run.repo = repo_str.clone();
        run.cwd = wt_str.clone();
        run.started_at = now();
        let mut act1 = Activity::new("worker", "subtask-1".into(), 101);
        act1.last_progress_at = now().saturating_sub(1300);
        let mut act2 = Activity::new("worker", "subtask-2".into(), 102);
        act2.last_progress_at = now();
        run.activity = vec![act1, act2];

        let mut snap1 = SessionStreamSnapshot {
            session_id: "pw-1".into(),
            agent: agent_kanban_core::models::AgentKind::Codex,
            origin: SessionOrigin::OrchestratorWorker,
            pid: Some(101),
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Running,
            events: Vec::new(),
            raw_lines: Vec::new(),
            turn_seq: 0,
        };
        assert!(run.phase_idle_timeout(&snap1, 1200));
        snap1.pid = Some(102);
        assert!(!run.phase_idle_timeout(&snap1, 1200));

        // 2. Late edit before reconciliation keeps worktree preserved; rename from outside -> allowed is rejected.
        run.subtasks.push(OrchestratorSubtask {
            id: "subtask-late".into(),
            title: "late".into(),
            role: "implementer".into(),
            prompt: "late".into(),
            status: "pending".into(),
            summary: String::new(),
            source: Some(SubtaskSource::Plan),
            context_from: None,
            writes: vec!["allowed/".into()],
            reads: vec!["allowed/".into()],
            shared_resources: Vec::new(),
            has_side_effects: false,
        });
        let info = create_parallel_implementer_worktree(&state, &run, "orch-pid-prog-w-subtask-late", "late").unwrap();
        let info_path = PathBuf::from(&info.path);
        fs::write(info_path.join("late.txt"), "late-edit\n").unwrap();
        run.parallel_worktrees.insert("orch-pid-prog-w-subtask-late".into(), info.clone());
        assert!(run.reconcile_parallel_worktrees_for_stopped(
            &state,
            &[(0, "orch-pid-prog-w-subtask-late".to_string(), 0, true)],
        ));
        assert!(run.parallel_worktrees.contains_key("orch-pid-prog-w-subtask-late"));
        assert!(run.subtasks[0].summary.contains("未統合の並列作業を保全しました"));
        assert!(info_path.exists());

        // Rename outside/secret.txt -> allowed/移動.txt must be caught by source path check!
        fs::remove_file(info_path.join("late.txt")).unwrap();
        fs::create_dir_all(info_path.join("allowed")).unwrap();
        fs::rename(
            info_path.join("outside/secret.txt"),
            info_path.join("allowed/移動.txt"),
        )
        .unwrap();
        let err = integrate_parallel_worktree(
            &state,
            &wt_str,
            "main",
            &info,
            "rename",
            &["allowed/".to_string()],
            true,
        )
        .unwrap_err();
        assert!(err.contains("outside/secret.txt"), "unexpected err: {err}");
        cleanup_parallel_worktree(&state, &info);

        // Japanese filename inside allowed/ succeeds.
        let info_jp = create_parallel_implementer_worktree(&state, &run, "pw-jp", "jp").unwrap();
        fs::create_dir_all(Path::new(&info_jp.path).join("allowed")).unwrap();
        fs::write(Path::new(&info_jp.path).join("allowed/日本語.txt"), "ok\n").unwrap();
        integrate_parallel_worktree(
            &state,
            &wt_str,
            "main",
            &info_jp,
            "jp",
            &["allowed/".to_string()],
            true,
        )
        .unwrap();
        assert!(wt.join("allowed/日本語.txt").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_approval_routing_distinguishes_same_request_id_and_serializes_interactive_verifier() {
        let (root, state) = fixture();
        let peer = root.join("appr_peer.py");
        fs::write(
            &peer,
            r##"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    msg = json.loads(line)
    m = msg.get("method", "")
    if m == "initialize":
        print(json.dumps({"id": msg["id"], "result": {"userAgent": "codex-fixture"}}), flush=True)
    elif m in ("thread/start", "thread/resume"):
        print(json.dumps({"id": msg["id"], "result": {"thread": {"id": "t1"}}}), flush=True)
    elif m == "turn/start":
        print(json.dumps({"id": 99, "method": "item/commandExecution/requestApproval", "params": {"itemId": "req-1", "command": "ls"}}), flush=True)
    elif msg.get("id") == 99:
        decision = msg.get("result", {}).get("decision", "decline")
        print(json.dumps({"method": "item/completed", "params": {"item": {"id": "m1", "type": "agentMessage", "text": f"decision={decision}"}}}), flush=True)
        print(json.dumps({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "turn-1", "status": "completed"}}}), flush=True)
        break
"##,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&peer).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&peer, perms).unwrap();
        }
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.binary_path = Some(peer.to_string_lossy().into_owned());
            }
        }

        // Interactive verifier tasks under ask_permission must serialize (len 1).
        let mut run = dummy_dep_test_run();
        run.id = "orch-par-req".into();
        run.session_id = "sess-par-req".into();
        run.approval = "ask_permission".into();
        run.status = "ready_subtask".into();
        run.subtasks = vec![
            OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "V1".into(),
                role: "verifier".into(),
                prompt: "v1".into(),
                status: "pending".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: Vec::new(),
                reads: vec!["a.txt".into()],
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
            OrchestratorSubtask {
                id: "subtask-2".into(),
                title: "V2".into(),
                role: "verifier".into(),
                prompt: "v2".into(),
                status: "pending".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: Vec::new(),
                reads: vec!["b.txt".into()],
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
        ];
        let launches = advance_or_plan(&state, &mut run, false).unwrap();
        assert_eq!(launches.len(), 1);

        // When two parallel workers both await approval on the same request_id ("99"),
        // parent session_id routing must reject ambiguity, while explicit pw_sid approve/decline succeeds.
        run.parallel_workers = vec![
            (0, "pw-appr-1".into(), 1),
            (1, "pw-appr-2".into(), 2),
        ];
        lock_or_recover(&state.orchestrator.inner).records.push(run);
        for pw_sid in ["pw-appr-1", "pw-appr-2"] {
            launch_agent_turn_with_harness(
                &state,
                "codex",
                "",
                root.to_str().unwrap(),
                pw_sid,
                "test",
                LaunchApproval { mode: "ask_permission", unattended: false },
                None,
                &[],
                None,
                SessionOrigin::OrchestratorWorker,
                None,
                HarnessMode::NativeFirst,
                false,
                false,
            )
            .unwrap();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let ready = ["pw-appr-1", "pw-appr-2"].iter().all(|sid| {
                state
                    .runner
                    .snapshot(sid)
                    .is_some_and(|s| s.status == SessionStatus::AwaitingApproval)
            });
            if ready {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(20));
        }

        let ambig = state
            .respond_session_approval_with_policy("sess-par-req", "99", true, false)
            .unwrap_err();
        assert!(ambig.contains("複数の並列ワーカー"), "unexpected err: {ambig}");

        state
            .respond_session_approval_with_policy("pw-appr-1", "99", true, false)
            .unwrap();
        state
            .respond_session_approval_with_policy("pw-appr-2", "99", false, false)
            .unwrap();

        let deadline2 = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let s1 = state.runner.snapshot("pw-appr-1").unwrap();
            let s2 = state.runner.snapshot("pw-appr-2").unwrap();
            if s1.status == SessionStatus::Completed && s2.status == SessionStatus::Completed {
                break;
            }
            assert!(std::time::Instant::now() < deadline2);
            thread::sleep(Duration::from_millis(20));
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn async_gate_stops_boundedly_when_fingerprint_stays_unavailable_and_recovers_after_mid_edit() {
        let (root, state) = fixture();
        let wt = root.join("wt-unavail");
        fs::create_dir_all(&wt).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec![
                "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                "commit", "--allow-empty", "-m", "init",
            ],
        ] {
            assert!(Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").args(&args).current_dir(&wt).output().unwrap().status.success());
        }
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }
        let repo_str = lock_or_recover(&state.orchestrator.inner).repo.clone();
        let wt_str = wt.to_string_lossy().into_owned();
        let run_id = "orch-unavail".to_string();
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let mut run = dummy_dep_test_run();
            run.id = run_id.clone();
            run.repo = repo_str.clone();
            run.cwd = wt_str.clone();
            run.status = "ready_subtask".into();
            run.subtasks = vec![OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "impl".into(),
                role: "implementer".into(),
                prompt: "do".into(),
                status: "completed".into(),
                summary: "ok".into(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: vec!["a.txt".into()],
                reads: vec!["a.txt".into()],
                shared_resources: Vec::new(),
                has_side_effects: false,
            }];
            inner.records.push(run);
        }

        // 1. Truly unreadable untracked file (mode 0o000) makes fingerprint unavailable -> stops cleanly at needs_input after bounded retries.
        let unreadable = wt.join("unreadable.bin");
        fs::write(&unreadable, "secret\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&unreadable).unwrap().permissions();
            perms.set_mode(0o000);
            fs::set_permissions(&unreadable, perms).unwrap();
        }

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let stopped = loop {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for unavailable fingerprint stop");
            state.orchestrator.tick(&state);
            let run = lock_or_recover(&state.orchestrator.inner)
                .records
                .iter()
                .find(|r| r.id == run_id)
                .unwrap()
                .clone();
            if run.status == "needs_input" {
                break run;
            }
            thread::sleep(Duration::from_millis(20));
        };
        assert!(stopped.last_error.contains("入力指紋"), "unexpected err: {}", stopped.last_error);

        // 2. Restore permissions & remove unreadable file, resume, and verify mid-edit -> automatic re-verification completes with new input.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&unreadable).unwrap().permissions();
            perms.set_mode(0o644);
            fs::set_permissions(&unreadable, perms).unwrap();
        }
        fs::remove_file(&unreadable).unwrap();
        let profile_snap = lock_or_recover(&state.harness_profile).clone();
        {
            let mut inner = lock_or_recover(&state.orchestrator.inner);
            let run = inner.records.iter_mut().find(|r| r.id == run_id).unwrap();
            run.status = "ready_subtask".into();
            run.last_error.clear();
            run.question.clear();
            run.requires_user_decision = false;
            run.verification_gate_summary.clear();
        }
        state.verification_coordinator.invalidate_gate(&repo_str, &run_id);
        let gen = state.verification_coordinator.gate_generation(&repo_str, &run_id);
        let wt_bg = wt.clone();
        state.verification_coordinator.schedule_gate_async(
            &repo_str,
            &run_id,
            gen,
            &profile_snap,
            &wt_str,
            "sess-dep",
            "main",
            std::sync::Arc::clone(&state.tick_wakeup),
            move || {
                fs::write(wt_bg.join("new_input.txt"), "v2\n").unwrap();
                agent_kanban_core::harness2::HarnessWorktreeVerificationResult {
                    session_id: "sess-dep".into(),
                    branch: "main".into(),
                    worktree_path: wt_bg.to_string_lossy().into_owned(),
                    scope: "full".into(),
                    script_checked: "stale-mid-edit".into(),
                    passed: true,
                    additions: 0,
                    deletions: 0,
                    has_conflicts: false,
                    modified_files: Vec::new(),
                    findings: Vec::new(),
                    output_tail: "stale".into(),
                    diagnostics: Vec::new(),
                    lesson_recorded: agent_kanban_core::harness2::HarnessLesson {
                        id: "l1".into(),
                        target_component: agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                        trigger_source: "test".into(),
                        summary: "test".into(),
                        applied_patch: String::new(),
                        created_at: "2026-01-01T00:00:00Z".into(),
                    },
                }
            },
        );
        while state.verification_coordinator.peek_finished_gates(&repo_str).is_empty() {
            thread::sleep(Duration::from_millis(5));
        }
        // First tick rejects stale mid-edit PASS and schedules fresh verification; wait until summary populates.
        let deadline2 = std::time::Instant::now() + Duration::from_secs(10);
        let verified_run = loop {
            assert!(std::time::Instant::now() < deadline2, "timed out waiting for fresh gate");
            state.orchestrator.tick(&state);
            let run = lock_or_recover(&state.orchestrator.inner)
                .records
                .iter()
                .find(|r| r.id == run_id)
                .unwrap()
                .clone();
            if !run.verification_gate_summary.is_empty() {
                break run;
            }
            thread::sleep(Duration::from_millis(20));
        };
        assert!(!verified_run.verification_gate_summary.contains("stale-mid-edit"));
        assert!(!verified_run.verification_gate_fingerprint.is_empty());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_researcher_serializes_interactive_approvals_and_isolates_head_and_restart_stop() {
        let (root, state) = fixture();
        let wt = root.clone();
        let wt_str = wt.to_string_lossy().into_owned();
        let repo_str = lock_or_recover(&state.orchestrator.inner).repo.clone();

        // 1. Both ask_permission and non-unattended plan_only serialize parallel researchers (including antigravity).
        for mode in ["ask_permission", "plan_only"] {
            let mut run = dummy_dep_test_run();
            run.id = format!("orch-res-{mode}");
            run.session_id = format!("sess-res-{mode}");
            run.worker_agent = "antigravity".into();
            run.approval = mode.into();
            run.status = "ready_subtask".into();
            run.subtasks = vec![
                OrchestratorSubtask {
                    id: "subtask-1".into(),
                    title: "R1".into(),
                    role: "researcher".into(),
                    prompt: "r1".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: Vec::new(),
                    reads: vec!["a.rs".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
                OrchestratorSubtask {
                    id: "subtask-2".into(),
                    title: "R2".into(),
                    role: "researcher".into(),
                    prompt: "r2".into(),
                    status: "pending".into(),
                    summary: String::new(),
                    source: Some(SubtaskSource::Plan),
                    context_from: None,
                    writes: Vec::new(),
                    reads: vec!["b.rs".into()],
                    shared_resources: Vec::new(),
                    has_side_effects: false,
                },
            ];
            let launches = advance_or_plan(&state, &mut run, false).unwrap();
            assert_eq!(launches.len(), 1, "{mode} must serialize interactive researchers");
            assert_eq!(launches[0].sid, run.session_id);
        }

        // 2. Switched branch and detached HEAD in isolated worktree refuse integration & preserve worktree.
        let mut run = dummy_dep_test_run();
        run.id = "orch-head-chk".into();
        run.repo = repo_str;
        run.cwd = wt_str.clone();
        let info_other = create_parallel_implementer_worktree(&state, &run, "pw-other-br", "other").unwrap();
        assert!(
            Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(["-C", &info_other.path, "checkout", "-b", "rogue-branch"])
                .output()
                .unwrap()
                .status
                .success()
        );
        let err_branch = integrate_parallel_worktree(&state, &wt_str, "main", &info_other, "other", &[], true)
            .unwrap_err();
        assert!(err_branch.contains("ブランチが一致しない"), "unexpected err: {err_branch}");
        assert!(worktree_has_unintegrated_changes(&wt_str, &info_other));
        assert!(Path::new(&info_other.path).exists());
        cleanup_parallel_worktree(&state, &info_other);
        let _ = agent_kanban_core::worktree::WorktreeManager::run_git(&wt, &["branch", "-D", "rogue-branch"]);

        let info_det = create_parallel_implementer_worktree(&state, &run, "pw-detached", "det").unwrap();
        assert!(
            Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(["-C", &info_det.path, "checkout", "--detach"])
                .output()
                .unwrap()
                .status
                .success()
        );
        let err_det = integrate_parallel_worktree(&state, &wt_str, "main", &info_det, "det", &[], true)
            .unwrap_err();
        assert!(err_det.contains("detached HEAD"), "unexpected err: {err_det}");
        assert!(worktree_has_unintegrated_changes(&wt_str, &info_det));
        cleanup_parallel_worktree(&state, &info_det);

        // 3. Post-restart stop with unconfirmed process exit preserves worktree and notifies exact task (not prefix match).
        let info_rst = create_parallel_implementer_worktree(&state, &run, "orch-head-chk-w-subtask-1", "rst").unwrap();
        run.subtasks = vec![
            OrchestratorSubtask {
                id: "subtask-10".into(),
                title: "Ten".into(),
                role: "implementer".into(),
                prompt: "t10".into(),
                status: "pending".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: Vec::new(),
                reads: Vec::new(),
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
            OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "One".into(),
                role: "implementer".into(),
                prompt: "t1".into(),
                status: "pending".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: Vec::new(),
                reads: Vec::new(),
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
        ];
        run.parallel_worktrees.insert("orch-head-chk-w-subtask-1".into(), info_rst.clone());
        let stopped = vec![(1, "orch-head-chk-w-subtask-1".to_string(), 0, false)];
        assert!(run.reconcile_parallel_worktrees_for_stopped(&state, &stopped));
        assert!(run.parallel_worktrees.contains_key("orch-head-chk-w-subtask-1"));
        assert!(run.subtasks[0].summary.is_empty(), "must not mis-notify subtask-10");
        assert!(run.subtasks[1].summary.contains("プロセス終了を確認できない"));
        cleanup_parallel_worktree(&state, &info_rst);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unignored_nested_worktree_in_cwd_completes_verification_gate_without_stopping() {
        let (root, state) = fixture();
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }
        let repo_str = lock_or_recover(&state.orchestrator.inner).repo.clone();
        let wt_str = root.to_string_lossy().into_owned();
        let run_id = "orch-nested-wt".to_string();
        let mut run = dummy_dep_test_run();
        run.id = run_id.clone();
        run.repo = repo_str.clone();
        run.cwd = wt_str.clone();
        run.status = "ready_subtask".into();
        run.subtasks = vec![OrchestratorSubtask {
            id: "subtask-1".into(),
            title: "impl".into(),
            role: "implementer".into(),
            prompt: "do".into(),
            status: "completed".into(),
            summary: "ok".into(),
            source: Some(SubtaskSource::Plan),
            context_from: None,
            writes: vec!["a.txt".into()],
            reads: vec!["a.txt".into()],
            shared_resources: Vec::new(),
            has_side_effects: false,
        }];
        // Create an isolated worktree under <repo>/.worktrees without ignoring `.worktrees/` in .gitignore.
        let preserved = create_parallel_implementer_worktree(&state, &run, "pw-preserved", "preserved").unwrap();
        fs::write(Path::new(&preserved.path).join("wip.txt"), "wip\n").unwrap();
        run.parallel_worktrees.insert("pw-preserved".into(), preserved.clone());
        lock_or_recover(&state.orchestrator.inner).records.push(run);

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let verified_run = loop {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for gate with unignored .worktrees");
            state.orchestrator.tick(&state);
            let snapshot = lock_or_recover(&state.orchestrator.inner)
                .records
                .iter()
                .find(|r| r.id == run_id)
                .unwrap()
                .clone();
            assert_ne!(snapshot.status, "needs_input", "must not stop at needs_input: {}", snapshot.last_error);
            if !snapshot.verification_gate_summary.is_empty() {
                break snapshot;
            }
            thread::sleep(Duration::from_millis(20));
        };
        assert!(verified_run.verification_gate_summary.starts_with("status=PASS"));
        assert!(!verified_run.verification_gate_fingerprint.is_empty());

        cleanup_parallel_worktree(&state, &preserved);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn early_gate_starts_during_readonly_verifier_and_waits_for_write_tasks() {
        let (root, state) = fixture();
        let peer = root.join("early_gate_peer.py");
        let gate_started = root.join("gate.started");
        let gate_release = root.join("gate.release");
        let verifier_started = root.join("verifier.started");
        let verifier_release = root.join("verifier.release");
        fs::write(
            &peer,
            format!(
                r##"#!/usr/bin/env python3
import json, sys, pathlib, time
args = sys.argv[1:]
app_server = len(args) >= 2 and args[0] == "app-server" and args[1] == "--stdio"
prompt = ""
if app_server:
    for line in sys.stdin:
        line = line.strip()
        if not line: continue
        msg = json.loads(line)
        m = msg.get("method", "")
        if m == "initialize":
            print(json.dumps({{"id": msg["id"], "result": {{"userAgent": "codex-fixture"}}}}), flush=True)
        elif m in ("thread/start", "thread/resume"):
            print(json.dumps({{"id": msg["id"], "result": {{"thread": {{"id": "t1"}}}}}}), flush=True)
        elif m == "turn/start":
            inp = msg.get("params", {{}}).get("input", [])
            if inp and isinstance(inp[0], dict):
                prompt = inp[0].get("text", "")
            break
else:
    prompt = args[-1] if args else ""

def emit_msg(text):
    if app_server:
        print(json.dumps({{"method": "item/completed", "params": {{"item": {{"id": "m1", "type": "agentMessage", "text": text}}}}}}), flush=True)
        print(json.dumps({{"method": "turn/completed", "params": {{"threadId": "t1", "turn": {{"id": "turn-1", "status": "completed"}}}}}}), flush=True)
    else:
        print(json.dumps({{"type": "item.completed", "item": {{"id": "m1", "type": "agent_message", "text": text}}}}), flush=True)

if "サブタスクへ分解" in prompt:
    emit_msg(json.dumps({{"mode": "delegate", "summary": "early-gate", "subtasks": [
        {{"title": "Impl 1", "role": "implementer", "prompt": "impl 1", "after": [], "reads": ["a.txt"], "writes": ["a.txt"], "has_side_effects": False}},
        {{"title": "Verify 2", "role": "verifier", "prompt": "verify 2", "after": [1], "reads": ["a.txt"]}}
    ]}}))
elif "最終判定をJSONのみで返してください" in prompt:
    emit_msg(json.dumps({{"verdict": "complete", "summary": "ok", "follow_up_subtasks": []}}))
elif "verify 2" in prompt:
    pathlib.Path({vs:?}).write_text("1")
    for _ in range(500):
        if pathlib.Path({vr:?}).exists(): break
        time.sleep(0.01)
    emit_msg("verify 2 done")
elif "impl 1" in prompt:
    pathlib.Path("a.txt").write_text("done\n")
    emit_msg("impl 1 done")
"##,
                vs = verifier_started.to_string_lossy().as_ref(),
                vr = verifier_release.to_string_lossy().as_ref(),
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&peer).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&peer, perms).unwrap();
        }
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.binary_path = Some(peer.to_string_lossy().into_owned());
            }
        }
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                &format!(
                    "echo gate >> {} && while [ ! -f {} ]; do sleep 0.01; done",
                    gate_started.display(),
                    gate_release.display()
                ),
                "test",
            );
        }

        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-early-gate")),
                    ("title", s("early-gate")),
                    ("prompt", s("実装して検証")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();

        // Wait until verifier starts; gate must NOT have started while impl 1 was running,
        // and MUST start while verifier 2 is running.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !verifier_started.exists() || !gate_started.exists() {
            if std::time::Instant::now() >= deadline {
                let r = lock_or_recover(&state.orchestrator.inner)
                    .records
                    .iter()
                    .find(|r| r.id == run_id)
                    .cloned();
                panic!(
                    "gate did not overlap with running verifier: vs={} gs={} run={:?}",
                    verifier_started.exists(),
                    gate_started.exists(),
                    r.map(|x| (x.status, x.last_error, x.verification_gate_summary, x.subtasks.into_iter().map(|s| (s.id, s.status, s.summary)).collect::<Vec<_>>()))
                );
            }
            state.orchestrator.tick(&state);
            thread::sleep(Duration::from_millis(15));
        }

        // Release gate first while verifier is still running -> gate result must be adopted!
        fs::write(&gate_release, "").unwrap();
        let deadline2 = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            assert!(std::time::Instant::now() < deadline2);
            state.orchestrator.tick(&state);
            let run = lock_or_recover(&state.orchestrator.inner)
                .records
                .iter()
                .find(|r| r.id == run_id)
                .unwrap()
                .clone();
            if !run.verification_gate_summary.is_empty() {
                assert_eq!(run.subtasks[1].status, "running");
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }

        // Now release verifier -> review starts immediately and run completes!
        fs::write(&verifier_release, "").unwrap();
        let done = pump(&state, |r| r.id == run_id && r.status == "complete");
        assert_eq!(done.subtasks.iter().filter(|t| t.status == "completed").count(), 2);
        assert!(done.verification_gate_summary.starts_with("status=PASS"));

        // Verify write-task guard: if another pending write task exists, gate must NOT start.
        let mut guard_run = dummy_dep_test_run();
        guard_run.id = "orch-write-guard".into();
        guard_run.subtasks = vec![
            OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "impl1".into(),
                role: "implementer".into(),
                prompt: "p1".into(),
                status: "completed".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: vec!["a.txt".into()],
                reads: vec!["a.txt".into()],
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
            OrchestratorSubtask {
                id: "subtask-2".into(),
                title: "impl2".into(),
                role: "implementer".into(),
                prompt: "p2".into(),
                status: "pending".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: vec!["b.txt".into()],
                reads: vec!["b.txt".into()],
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
        ];
        assert!(!no_active_write_tasks(&guard_run));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn early_gate_adopted_during_readonly_task_is_invalidated_if_worktree_changes() {
        let (root, state) = fixture();
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }
        let repo_str = lock_or_recover(&state.orchestrator.inner).repo.clone();
        let wt_str = root.to_string_lossy().into_owned();
        let run_id = "orch-ro-mutate".to_string();
        let mut run = dummy_dep_test_run();
        run.id = run_id.clone();
        run.repo = repo_str.clone();
        run.cwd = wt_str.clone();
        run.status = "ready_subtask".into();
        run.subtasks = vec![
            OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "impl".into(),
                role: "implementer".into(),
                prompt: "p1".into(),
                status: "completed".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: vec!["a.txt".into()],
                reads: vec!["a.txt".into()],
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
            OrchestratorSubtask {
                id: "subtask-2".into(),
                title: "ro".into(),
                role: "verifier".into(),
                prompt: "p2".into(),
                status: "pending".into(),
                summary: String::new(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: Vec::new(),
                reads: vec!["a.txt".into()],
                shared_resources: Vec::new(),
                has_side_effects: false,
            },
        ];
        let profile_snap = lock_or_recover(&state.harness_profile).clone();
        let old_fp = crate::verification::compute_input_key(&repo_str, &wt_str, &profile_snap, "full")
            .unwrap()
            .fingerprint_string();
        run.verification_gate_summary = "status=PASS cmd=old".into();
        run.verification_gate_fingerprint = old_fp;
        lock_or_recover(&state.orchestrator.inner).records.push(run);

        // Mutate worktree while read-only verifier is running -> tick must invalidate stale gate & re-verify!
        fs::write(root.join("mutated_by_ro.txt"), "dirty\n").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let refreshed = loop {
            if std::time::Instant::now() >= deadline {
                let r = lock_or_recover(&state.orchestrator.inner)
                    .records
                    .iter()
                    .find(|r| r.id == run_id)
                    .cloned();
                panic!(
                    "timed out waiting for refreshed gate: {:?}",
                    r.map(|x| (x.status, x.last_error, x.verification_gate_summary, x.verification_gate_fingerprint, x.subtasks.into_iter().map(|s| (s.id, s.status)).collect::<Vec<_>>()))
                );
            }
            state.orchestrator.tick(&state);
            let r = lock_or_recover(&state.orchestrator.inner)
                .records
                .iter()
                .find(|r| r.id == run_id)
                .unwrap()
                .clone();
            if !r.verification_gate_summary.is_empty() && !r.verification_gate_summary.contains("cmd=old") {
                break r;
            }
            thread::sleep(Duration::from_millis(20));
        };
        assert!(refreshed.verification_gate_summary.starts_with("status=PASS"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "benchmark"]
    fn benchmark_early_verification_gate_with_3s_script() {
        let (root, state) = fixture();
        let peer = root.join("orch_peer.py");
        bench_write_mock_cli(&peer);
        let v_start = root.join("v.start");
        let v_end = root.join("v.end");
        let peer_src = fs::read_to_string(&peer).unwrap().replace(
            "else:\n    time.sleep(1.5)\n    emit_msg(\"v done\")",
            &format!(
                "else:\n    pathlib.Path({vs:?}).write_text(str(time.time()))\n    time.sleep(1.5)\n    pathlib.Path({ve:?}).write_text(str(time.time()))\n    emit_msg(\"v done\")",
                vs = v_start.to_string_lossy(),
                ve = v_end.to_string_lossy(),
            ),
        );
        fs::write(&peer, peer_src).unwrap();
        let gate_start = root.join("gate.start");
        let gate_end = root.join("gate.end");
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                &format!(
                    "python3 -c 'import time, pathlib; pathlib.Path({gs:?}).write_text(str(time.time())); time.sleep(3); pathlib.Path({ge:?}).write_text(str(time.time()))'",
                    gs = gate_start.to_string_lossy(),
                    ge = gate_end.to_string_lossy(),
                ),
                "bench",
            );
        }

        // Scenario A: 2 independent implementers (1.5s) + 1 dependent verifier (1.5s) + 3s gate
        let (par_done, par_ms, par_fb, _) = bench_run_and_measure(
            &state,
            "bench-early-par",
            "並列比較: AとBを実装して検証",
            "auto_approve",
        );
        assert!(par_done.verification_gate_summary.starts_with("status=PASS"));
        let gs: f64 = fs::read_to_string(&gate_start).unwrap().trim().parse().unwrap();
        let ge: f64 = fs::read_to_string(&gate_end).unwrap().trim().parse().unwrap();
        let vs: f64 = fs::read_to_string(&v_start).unwrap().trim().parse().unwrap();
        let ve: f64 = fs::read_to_string(&v_end).unwrap().trim().parse().unwrap();
        let overlap_ms = ((ge.min(ve) - gs.max(vs)).max(0.0) * 1000.0).round() as u128;
        assert!(
            overlap_ms >= 1000,
            "expected >= 1000ms gate/verifier overlap, got {overlap_ms}ms (vs={vs:.3}, ve={ve:.3}, gs={gs:.3}, ge={ge:.3}, par_ms={par_ms})"
        );

        // Scenario B: 1 related implementer (0.3s) + 3s gate
        let _ = fs::remove_file(&gate_start);
        let _ = fs::remove_file(&gate_end);
        let (rel_done, rel_ms, rel_fb, _) = bench_run_and_measure(
            &state,
            "bench-early-rel",
            "関連実装: rel.txtを作成して確認",
            "auto_approve",
        );
        assert!(rel_done.verification_gate_summary.starts_with("status=PASS"));
        eprintln!(
            "EARLY_GATE_BENCH par_ms={par_ms} par_fb={par_fb} overlap_ms={overlap_ms} rel_ms={rel_ms} rel_fb={rel_fb} gate_dur_ms={}",
            ((ge - gs) * 1000.0).round() as u128
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn conditional_review_skip_completes_without_reviewer_and_supports_manual_review() {
        let (root, state) = fixture();
        bench_write_mock_cli(&root.join("orch_peer.py"));
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }
        let (done, _, _, _) = bench_run_and_measure(
            &state,
            "skip-review-ok",
            "関連実装: rel.txtを作成",
            "auto_approve",
        );
        assert_eq!(done.status, "complete");
        assert!(done.verification_gate_summary.starts_with("status=PASS"));
        assert!(!done.activity.iter().any(|a| a.phase == "review"), "Reviewer must be skipped");
        assert_eq!(
            done.activity.iter().filter(|a| matches!(a.phase.as_str(), "plan" | "review")).count(),
            1
        );
        assert!(done.review_summary.contains("status=PASS"));
        assert!(done.review_summary.contains("変更ファイル: 1件"));
        assert!(done.review_summary.contains("Impl Combined"));

        // Explicit manual action("review") must still launch Reviewer on the completed run.
        state
            .orchestrator
            .action(&state, &obj(vec![("id", s(&done.id)), ("action", s("review"))]))
            .unwrap();
        let (reviewed, _, _) = bench_pump_via_wakeup(&state, &done.id, Duration::from_secs(15));
        assert_eq!(reviewed.status, "complete");
        assert!(reviewed.activity.iter().any(|a| a.phase == "review"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn conditional_review_skip_falls_back_to_reviewer_on_any_disqualifying_condition() {
        let (root, state) = fixture();
        let wt_dir = root.join("wt-fallback");
        fs::create_dir_all(&wt_dir).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec![
                "-c",
                "user.name=QA",
                "-c",
                "user.email=qa@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "init",
            ],
        ] {
            assert!(Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&wt_dir)
                .output()
                .unwrap()
                .status
                .success());
        }
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }
        let wt_str = wt_dir.to_string_lossy().into_owned();
        // Simulate a large commit from an earlier run on the same branch BEFORE this run's baseline.
        let prior_big: String = (0..600).map(|i| format!("prior line {i}\n")).collect();
        fs::write(wt_dir.join("prior-big.txt"), prior_big).unwrap();
        for args in [
            vec!["add", "prior-big.txt"],
            vec![
                "-c",
                "user.name=QA",
                "-c",
                "user.email=qa@example.invalid",
                "commit",
                "-m",
                "prior run",
            ],
        ] {
            assert!(Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(&args)
                .current_dir(&wt_dir)
                .output()
                .unwrap()
                .status
                .success());
        }
        let baseline_head = resolve_git_head(&wt_str).unwrap();

        let profile_snap = lock_or_recover(&state.harness_profile).clone();
        fs::write(wt_dir.join("small.txt"), "hello\n").unwrap();
        let valid_fp = crate::verification::compute_input_key(&wt_str, &wt_str, &profile_snap, "full")
            .unwrap()
            .fingerprint_string();

        let make_run = |id: &str| -> OrchestratorRun {
            let mut r = dummy_dep_test_run();
            r.id = id.into();
            r.repo = wt_str.clone();
            r.cwd = wt_str.clone();
            r.status = "ready_review".into();
            r.review_baseline_head = baseline_head.clone();
            r.verification_gate_summary = "status=PASS cmd=echo ok".into();
            r.verification_gate_fingerprint = valid_fp.clone();
            r.subtasks = vec![OrchestratorSubtask {
                id: "subtask-1".into(),
                title: "impl".into(),
                role: "implementer".into(),
                prompt: "p".into(),
                status: "completed".into(),
                summary: "done".into(),
                source: Some(SubtaskSource::Plan),
                context_from: None,
                writes: vec!["small.txt".into()],
                reads: Vec::new(),
                shared_resources: Vec::new(),
                has_side_effects: false,
            }];
            r
        };

        let make_precheck = |id: &str| -> ReviewSkipPrecheck {
            let mut fp_verified_ids = std::collections::HashSet::new();
            fp_verified_ids.insert(id.to_string());
            let mut diff_stats = std::collections::HashMap::new();
            if let Some(stats) = measure_run_diff_against_baseline(&wt_str, &baseline_head) {
                diff_stats.insert(id.to_string(), stats);
            }
            ReviewSkipPrecheck { fp_verified_ids, diff_stats }
        };

        let assert_falls_back = |id: &str, mutate: &dyn Fn(&mut OrchestratorRun), use_empty_pc: bool| {
            let mut run = make_run(id);
            mutate(&mut run);
            let pc = if use_empty_pc {
                ReviewSkipPrecheck {
                    fp_verified_ids: std::collections::HashSet::new(),
                    diff_stats: std::collections::HashMap::new(),
                }
            } else {
                make_precheck(id)
            };
            assert_eq!(
                advance_or_plan_with_precheck(&state, &mut run, false, Some(&pc))
                    .unwrap()
                    .len(),
                1,
                "expected Reviewer launch for {id}"
            );
        };

        // Baseline: prior run's 600-line commit is ignored; current run has 1 untracked 1-line file -> skips review.
        let mut base = make_run("ok");
        let base_pc = make_precheck("ok");
        assert!(advance_or_plan_with_precheck(&state, &mut base, false, Some(&base_pc)).unwrap().is_empty());
        assert_eq!(base.status, "complete");

        assert_falls_back("no-baseline", &|r| r.review_baseline_head.clear(), false);
        assert_falls_back("gate-fail", &|r| r.verification_gate_summary = "status=FAIL cmd=test".into(), false);
        assert_falls_back("task-fail", &|r| r.subtasks[0].status = "failed".into(), false);
        assert_falls_back("round-2", &|r| r.rounds = 1, false);
        assert_falls_back("answer", &|r| r.answer = "追加でこれも確認".into(), false);
        assert_falls_back("bad-fp", &|r| r.verification_gate_fingerprint = "stale-fp".into(), true);
        assert_falls_back("disabled", &|r| r.skip_review_on_pass = false, false);
        assert_falls_back(
            "fallback-gate",
            &|r| r.verification_gate_summary = "status=PASS cmd=git diff --check".into(),
            false,
        );

        // 7. Large untracked new file (> REVIEW_SKIP_MAX_CHANGED_LINES) -> launches Reviewer
        let big_untracked: String = (0..=REVIEW_SKIP_MAX_CHANGED_LINES).map(|i| format!("line {i}\n")).collect();
        fs::write(wt_dir.join("big-untracked.txt"), big_untracked).unwrap();
        let refreshed_fp = crate::verification::compute_input_key(&wt_str, &wt_str, &profile_snap, "full")
            .unwrap()
            .fingerprint_string();
        assert_falls_back(
            "large-untracked",
            &|r| r.verification_gate_fingerprint = refreshed_fp.clone(),
            false,
        );
        let _ = fs::remove_file(wt_dir.join("big-untracked.txt"));

        // 8. Large diff (exceeds REVIEW_SKIP_MAX_CHANGED_FILES) -> launches Reviewer
        for i in 0..=REVIEW_SKIP_MAX_CHANGED_FILES {
            fs::write(wt_dir.join(format!("extra-{i}.txt")), "x\n").unwrap();
        }
        let refreshed_fp2 = crate::verification::compute_input_key(&wt_str, &wt_str, &profile_snap, "full")
            .unwrap()
            .fingerprint_string();
        assert_falls_back(
            "large-diff",
            &|r| r.verification_gate_fingerprint = refreshed_fp2.clone(),
            false,
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "benchmark"]
    fn benchmark_conditional_review_skip_scenarios() {
        let (root, state) = fixture();
        let peer = root.join("orch_peer.py");
        bench_write_mock_cli(&peer);
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "python3 -c 'import time; time.sleep(3)'",
                "bench",
            );
        }

        let run_case = |sid: &str, prompt: &str, skip: bool| -> (u128, usize) {
            let t0 = std::time::Instant::now();
            let created = state
                .orchestrator
                .create(
                    &state,
                    &obj(vec![
                        ("session_id", s(sid)),
                        ("title", s(sid)),
                        ("prompt", s(prompt)),
                        ("orchestrator_agent", s("codex")),
                        ("orchestrator_model", s("gpt-6-astra@xhigh")),
                        ("worker_agent", s("codex")),
                        ("approval_mode", s("auto_approve")),
                        ("base_branch", s("main")),
                        ("skip_review_on_pass", J::Bool(skip)),
                        ("skip_plan_when_simple", J::Bool(false)),
                    ]),
                )
                .unwrap();
            let id = text(&created, "id").to_string();
            let (done, _, _) = bench_pump_via_wakeup(&state, &id, Duration::from_secs(30));
            assert_eq!(done.status, "complete");
            let parent_turns = done
                .activity
                .iter()
                .filter(|a| matches!(a.phase.as_str(), "plan" | "review"))
                .count();
            (t0.elapsed().as_millis(), parent_turns)
        };

        let (base_rel_ms, base_rel_parent) =
            run_case("bench-base-rel", "関連実装: rel.txtを作成", false);
        let (skip_rel_ms, skip_rel_parent) =
            run_case("bench-skip-rel", "関連実装: rel.txtを作成", true);
        let (base_par_ms, base_par_parent) =
            run_case("bench-base-par", "並列比較: AとBを実装して検証", false);
        let (skip_par_ms, skip_par_parent) =
            run_case("bench-skip-par", "並列比較: AとBを実装して検証", true);

        assert_eq!(base_rel_parent, 2);
        assert_eq!(skip_rel_parent, 1);
        assert_eq!(base_par_parent, 2);
        assert_eq!(skip_par_parent, 1);

        eprintln!(
            "REVIEW_SKIP_BENCH rel_base_ms={base_rel_ms} rel_base_parent={base_rel_parent} rel_skip_ms={skip_rel_ms} rel_skip_parent={skip_rel_parent} par_base_ms={base_par_ms} par_base_parent={base_par_parent} par_skip_ms={skip_par_ms} par_skip_parent={skip_par_parent}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn plan_fast_path_skips_planner_and_runs_worker_across_providers() {
        let (root, state) = fixture();
        bench_write_mock_cli(&root.join("orch_peer.py"));
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }

        // 1. All 3 providers launch Worker directly without Planner, including interactive approval.
        for (provider, approval) in [
            ("claude_code", "auto_approve"),
            ("codex", "ask_permission"),
            ("antigravity", "auto_approve"),
        ] {
            let mut run = dummy_dep_test_run();
            run.id = format!("orch-fast-{provider}");
            run.session_id = format!("sess-fast-{provider}");
            run.objective = "READMEに1行追加して".into();
            run.orchestrator_agent = provider.into();
            run.worker_agent = provider.into();
            run.approval = approval.into();
            run.status = "planning".into();
            run.subtasks.clear();
            run.skip_plan_when_simple = true;

            let launches = advance_or_plan(&state, &mut run, false).unwrap();
            assert_eq!(launches.len(), 1, "expected 1 worker launch for {provider}");
            assert!(
                matches!(launches[0].kind, OrchLaunchKind::Worker { task_idx: 0 }),
                "expected Worker launch without Planner for {provider}"
            );
            assert_eq!(run.status, "ready_subtask");
            assert_eq!(run.subtasks.len(), 1);
            assert_eq!(run.subtasks[0].role, "implementer");
            assert!(
                launches[0].prompt.contains("chiasma_plan_tasks"),
                "worker prompt should mention chiasma_plan_tasks escalation"
            );
        }

        // 2. End-to-end with skip_review_on_pass completes with 0 parent LLM turns (plan=0, review=0).
        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-fast-e2e")),
                    ("title", s("fast-e2e")),
                    ("prompt", s("関連実装: rel.txtを作成")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("base_branch", s("main")),
                ]),
            )
            .unwrap();
        let id = text(&created, "id").to_string();
        let (done, _, _) = bench_pump_via_wakeup(&state, &id, Duration::from_secs(15));
        assert_eq!(done.status, "complete");
        let parent_turns = done
            .activity
            .iter()
            .filter(|a| matches!(a.phase.as_str(), "plan" | "review"))
            .count();
        assert_eq!(parent_turns, 0, "expected 0 parent turns (plan=0, review=0)");
        assert_eq!(
            done.activity.iter().filter(|a| a.phase == "worker").count(),
            1
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn plan_fast_path_falls_back_to_planner_when_disqualified_or_disabled() {
        let (root, state) = fixture();

        let make_planning_run = |id: &str| -> OrchestratorRun {
            let mut r = dummy_dep_test_run();
            r.id = id.into();
            r.session_id = format!("sess-{id}");
            r.objective = "小さな修正をして".into();
            r.status = "planning".into();
            r.subtasks.clear();
            r.approval = "auto_approve".into();
            r.skip_plan_when_simple = true;
            r
        };

        let assert_launches_planner = |label: &str, mutate: &dyn Fn(&mut OrchestratorRun)| {
            let mut run = make_planning_run(label);
            mutate(&mut run);
            let launches = advance_or_plan(&state, &mut run, false).unwrap();
            assert_eq!(launches.len(), 1, "expected 1 launch for {label}");
            assert!(
                matches!(launches[0].kind, OrchLaunchKind::Planner),
                "expected Planner fallback for {label}"
            );
            assert_eq!(run.status, "planning");
        };

        let long_prompt = "あ".repeat(PLAN_SKIP_MAX_OBJECTIVE_CHARS + 1);
        let many_lines = (0..=PLAN_SKIP_MAX_OBJECTIVE_LINES)
            .map(|i| format!("行{i}"))
            .collect::<Vec<_>>()
            .join("\n");

        assert_launches_planner("long-objective", &|r| r.objective = long_prompt.clone());
        assert_launches_planner("many-lines", &|r| r.objective = many_lines.clone());
        assert_launches_planner("numbered-list", &|r| {
            r.objective = "1. APIを作る\n2. テストを書く".into();
        });
        assert_launches_planner("inline-numbered", &|r| {
            r.objective = "1. APIを作る 2. テストを書く".into();
        });
        assert_launches_planner("bullet-list", &|r| {
            r.objective = "- Aを直す\n- Bを直す".into();
        });
        assert_launches_planner("has-images", &|r| r.image_paths = vec!["/tmp/a.png".into()]);
        assert_launches_planner("has-answer", &|r| r.answer = "追加でこれも直して".into());
        assert_launches_planner("round-2", &|r| r.rounds = 1);
        assert_launches_planner("direct-managed", &|r| r.managed_by = "direct".into());
        assert_launches_planner("goal-managed", &|r| r.managed_by = "goal".into());
        assert_launches_planner("plan-only-approval", &|r| r.approval = "plan_only".into());
        assert_launches_planner("disabled-flag", &|r| r.skip_plan_when_simple = false);

        // Saved JSON without skip_plan_when_simple must default to true for backward compatibility.
        let mut legacy_json = make_planning_run("legacy").json();
        if let J::Object(ref mut map) = legacy_json {
            map.remove("skip_plan_when_simple");
        }
        let restored = OrchestratorRun::read(&legacy_json).unwrap();
        assert!(restored.skip_plan_when_simple);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn worker_can_escalate_back_to_plan_via_chiasma_plan_tasks() {
        let (root, state) = fixture();
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "test",
            );
        }
        let hold = root.join(".orch-hold-worker");
        fs::write(&hold, "").unwrap();

        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-worker-replan")),
                    ("title", s("worker-replan")),
                    ("prompt", s("簡単な変更をして")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("worktree_mode", s("current_branch")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();

        // Fast-path launches the Worker directly without a Planner turn.
        let running = pump(&state, |r| r.id == run_id && r.status == "executing_subtask");
        assert!(
            !running.activity.iter().any(|a| a.phase == "plan"),
            "fast-path should not launch Planner"
        );
        assert_eq!(running.subtasks.len(), 1);

        // While Worker is running, it escalates back to a multi-step plan via chiasma_plan_tasks.
        let replanned = state
            .orchestrator
            .plan_tasks_from_direct(
                &state,
                &obj(vec![
                    ("session_id", s("sess-worker-replan")),
                    ("summary", s("2段階計画へ切り替え")),
                    ("auto_execute", J::Bool(true)),
                    (
                        "subtasks",
                        J::Array(vec![
                            obj(vec![
                                ("title", s("Step1 実装")),
                                ("role", s("implementer")),
                                ("prompt", s("step1")),
                            ]),
                            obj(vec![
                                ("title", s("Step2 検証")),
                                ("role", s("verifier")),
                                ("prompt", s("step2")),
                                ("after", J::Array(vec![n(1)])),
                            ]),
                        ]),
                    ),
                ]),
            )
            .unwrap();
        assert_eq!(text(&replanned, "id"), run_id);
        assert_eq!(lock_or_recover(&state.orchestrator.inner).records.len(), 1);

        // Release Worker so its turn ends; orchestrator must execute the new 2-step plan.
        fs::remove_file(&hold).unwrap();
        let done = pump(&state, |r| r.id == run_id && r.status == "complete");
        assert_eq!(done.subtasks.len(), 2);
        assert_eq!(done.subtasks[0].title, "Step1 実装");
        assert_eq!(done.subtasks[0].status, "completed");
        assert_eq!(done.subtasks[1].title, "Step2 検証");
        assert_eq!(done.subtasks[1].status, "completed");
        assert_eq!(done.plan_summary, "2段階計画へ切り替え");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "benchmark"]
    fn benchmark_plan_fast_path_scenarios() {
        use std::os::unix::fs::PermissionsExt;
        let (root, state) = fixture();
        let peer = root.join("orch_peer.py");
        bench_write_mock_cli(&peer);
        // Add a realistic 500ms per-turn delay so parent LLM turn savings are not masked by tick jitter.
        let script = fs::read_to_string(&peer)
            .unwrap()
            .replace("time.sleep(0.05)", "time.sleep(0.5)")
            .replace(
                "elif \"create rel.txt\" in prompt:",
                "elif \"create rel.txt\" in prompt or \"rel.txtを作成\" in prompt:",
            );
        fs::write(&peer, script).unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
        {
            let mut profile = lock_or_recover(&state.harness_profile);
            profile.update_component(
                agent_kanban_core::harness2::HarnessComponentKind::Scripts,
                "echo ok",
                "bench",
            );
        }

        let run_case = |sid: &str, skip_plan: bool, skip_review: bool| -> (u128, usize) {
            let t0 = std::time::Instant::now();
            let created = state
                .orchestrator
                .create(
                    &state,
                    &obj(vec![
                        ("session_id", s(sid)),
                        ("title", s(sid)),
                        ("prompt", s("関連実装: rel.txtを作成")),
                        ("orchestrator_agent", s("codex")),
                        ("orchestrator_model", s("gpt-6-astra@xhigh")),
                        ("worker_agent", s("codex")),
                        ("approval_mode", s("auto_approve")),
                        ("base_branch", s("main")),
                        ("skip_plan_when_simple", J::Bool(skip_plan)),
                        ("skip_review_on_pass", J::Bool(skip_review)),
                    ]),
                )
                .unwrap();
            let id = text(&created, "id").to_string();
            let (done, _, _) = bench_pump_via_wakeup(&state, &id, Duration::from_secs(30));
            assert_eq!(done.status, "complete");
            let parent_turns = done
                .activity
                .iter()
                .filter(|a| matches!(a.phase.as_str(), "plan" | "review"))
                .count();
            (t0.elapsed().as_millis(), parent_turns)
        };

        let (full_ms, full_parent) = run_case("bench-fp-full", false, false);
        let (main_ms, main_parent) = run_case("bench-fp-main", false, true);
        let (fast_ms, fast_parent) = run_case("bench-fp-fast", true, true);

        assert_eq!(full_parent, 2);
        assert_eq!(main_parent, 1);
        assert_eq!(fast_parent, 0);

        eprintln!(
            "PLAN_FAST_PATH_BENCH full_ms={full_ms} full_parent={full_parent} origin_main_ms={main_ms} origin_main_parent={main_parent} fast_path_ms={fast_ms} fast_path_parent={fast_parent}"
        );
        let _ = fs::remove_dir_all(root);
    }

    fn write_resident_codex_mock(peer: &Path, spawn_log: &Path, turn_log: &Path, cold_start_secs: f64) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(
            peer,
            format!(
                r##"#!/usr/bin/env python3
import json, os, sys, time
args = sys.argv[1:]
app_server = len(args) >= 2 and args[0] == "app-server" and args[1] == "--stdio"
spawn_log = {spawn_log:?}
turn_log = {turn_log:?}
pid = os.getpid()
if app_server:
    time.sleep({cold_start_secs})
    with open(spawn_log, "a") as f:
        f.write(json.dumps({{"pid": pid, "args": args}}) + "\n")
    sandbox = ""
    approval_policy = ""
    reviews = 0
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        msg = json.loads(line)
        m = msg.get("method", "")
        if m == "initialize":
            print(json.dumps({{"id": msg["id"], "result": {{"userAgent": "codex-resident-mock"}}}}), flush=True)
        elif m in ("thread/start", "thread/resume"):
            p = msg.get("params", {{}})
            sandbox = p.get("sandbox", "")
            approval_policy = p.get("approvalPolicy", "")
            tid = p.get("threadId") or "resident-thread-1"
            print(json.dumps({{"id": msg["id"], "result": {{"thread": {{"id": tid}}}}}}), flush=True)
        elif m == "turn/start":
            p = msg.get("params", {{}})
            prompt = p.get("input", [{{}}])[0].get("text", "")
            sp = p.get("sandboxPolicy", {{}}).get("type", "")
            ap = p.get("approvalPolicy", "")
            with open(turn_log, "a") as f:
                f.write(json.dumps({{
                    "pid": pid,
                    "rpc_id": msg["id"],
                    "sandbox": sandbox,
                    "sandboxPolicy": sp,
                    "approvalPolicy": ap,
                    "has_chiasma_only_mcp": ("mcp_servers={{}}" in args),
                }}) + "\n")
            time.sleep(0.03)
            if "サブタスクへ分解" in prompt:
                reply = json.dumps({{"mode": "delegate", "summary": "resident-plan", "subtasks": [
                    {{"title": "Impl 1", "role": "implementer", "prompt": "do work 1"}}
                ]}})
            elif "最終判定をJSONのみで返してください" in prompt:
                reviews += 1
                if reviews == 1 and "follow-up-round" in prompt:
                    reply = json.dumps({{"verdict": "continue", "summary": "need 2nd", "follow_up_subtasks": [
                        {{"title": "Impl 2", "role": "implementer", "prompt": "do work 2"}}
                    ]}})
                else:
                    reply = json.dumps({{"verdict": "complete", "summary": "all done", "follow_up_subtasks": []}})
            else:
                reply = "worker ok"
            print(json.dumps({{"method": "item/completed", "params": {{"item": {{"id": "m1", "type": "agentMessage", "text": reply}}}}}}), flush=True)
            print(json.dumps({{"method": "turn/completed", "params": {{"threadId": "resident-thread-1", "turn": {{"id": "turn-1", "status": "completed"}}}}}}), flush=True)
else:
    time.sleep({cold_start_secs})
    with open(spawn_log, "a") as f:
        f.write(json.dumps({{"pid": pid, "args": args}}) + "\n")
    prompt = args[-1] if args else ""
    time.sleep(0.03)
    print(json.dumps({{"type": "thread.started", "thread_id": "exec-thread-1"}}), flush=True)
    print(json.dumps({{"type": "item.completed", "item": {{"id": "w1", "type": "agent_message", "text": "worker done"}}}}), flush=True)
"##,
                spawn_log = spawn_log.to_string_lossy().as_ref(),
                turn_log = turn_log.to_string_lossy().as_ref(),
                cold_start_secs = cold_start_secs,
            ),
        )
        .unwrap();
        fs::set_permissions(peer, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn codex_resident_planner_reuses_process_across_rounds_and_cleans_up() {
        let (root, state) = fixture();
        let peer = root.join("resident_codex.py");
        let spawn_log = root.join("spawns.jsonl");
        let turn_log = root.join("turns.jsonl");
        write_resident_codex_mock(&peer, &spawn_log, &turn_log, 0.0);
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.binary_path = Some(peer.to_string_lossy().into_owned());
            }
        }

        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-codex-resident")),
                    ("title", s("codex-resident")),
                    ("prompt", s("follow-up-round を実装して")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("worktree_mode", s("current_branch")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();
        let (done, _, _) = bench_pump_via_wakeup(&state, &run_id, Duration::from_secs(20));
        assert_eq!(done.status, "complete");

        let parent_activities: Vec<_> = done
            .activity
            .iter()
            .filter(|a| matches!(a.phase.as_str(), "plan" | "review"))
            .collect();
        assert_eq!(parent_activities.len(), 3, "expected plan + review1 + review2");
        let first_pid = parent_activities[0].pid;
        assert!(
            parent_activities.iter().all(|a| a.pid == first_pid),
            "all parent turns must reuse the same resident PID: {parent_activities:?}"
        );

        let spawns: Vec<J> = fs::read_to_string(&spawn_log)
            .unwrap()
            .lines()
            .map(|l| J::parse(l).unwrap())
            .collect();
        let parent_spawns: Vec<_> = spawns
            .iter()
            .filter(|s| s.get("args").and_then(J::as_array).is_some_and(|a| a.iter().any(|x| x.as_str() == Some("app-server"))))
            .collect();
        assert_eq!(parent_spawns.len(), 1, "app-server must spawn only once across 3 rounds");

        let turns: Vec<J> = fs::read_to_string(&turn_log)
            .unwrap()
            .lines()
            .map(|l| J::parse(l).unwrap())
            .collect();
        assert_eq!(turns.len(), 3);
        for (idx, t) in turns.iter().enumerate() {
            assert_eq!(text(t, "sandbox"), "read-only");
            assert_eq!(text(t, "sandboxPolicy"), "readOnly");
            assert_eq!(text(t, "approvalPolicy"), "never");
            assert_eq!(t.get("has_chiasma_only_mcp").and_then(J::as_bool), Some(true));
            assert_eq!(number(t, "rpc_id"), (idx as u64) + 3);
        }

        // Resident process must be terminated on completion (no orphan process).
        assert!(
            state
                .runner
                .can_reuse_codex_resident(&done.planner_sid(), &done.cwd, "plan_only", true)
                .is_none(),
            "resident planner process must be cleaned up when run completes"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn codex_resident_planner_cleans_up_on_stop_and_falls_back_on_process_failure() {
        let (root, state) = fixture();
        let peer = root.join("resident_codex_fb.py");
        let spawn_log = root.join("spawns_fb.jsonl");
        let turn_log = root.join("turns_fb.jsonl");
        write_resident_codex_mock(&peer, &spawn_log, &turn_log, 0.0);
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.binary_path = Some(peer.to_string_lossy().into_owned());
            }
        }

        let created = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-codex-fb")),
                    ("title", s("codex-fb")),
                    ("prompt", s("follow-up-round を実装して")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("worktree_mode", s("current_branch")),
                ]),
            )
            .unwrap();
        let run_id = text(&created, "id").to_string();

        // Wait until plan completes and worker starts, then kill the resident planner process.
        let planned = pump(&state, |r| r.id == run_id && r.status == "executing_subtask");
        let planner_pid_1 = planned.activity[0].pid;
        assert!(
            state
                .runner
                .can_reuse_codex_resident(&planned.planner_sid(), &planned.cwd, "plan_only", true)
                == Some(planner_pid_1)
        );
        state.runner.kill_session(&planned.planner_sid()).unwrap();
        assert!(
            state
                .runner
                .can_reuse_codex_resident(&planned.planner_sid(), &planned.cwd, "plan_only", true)
                .is_none()
        );

        // Run must fall back cleanly to spawning a fresh planner process (via thread/resume) and complete.
        let (done, _, _) = bench_pump_via_wakeup(&state, &run_id, Duration::from_secs(20));
        assert_eq!(done.status, "complete");
        let review1 = done
            .activity
            .iter()
            .find(|a| a.phase == "review")
            .expect("review activity must exist");
        assert_ne!(review1.pid, planner_pid_1, "must respawn after resident crash/kill");

        // Also verify stop_session cleans up any resident planner process.
        let created2 = state
            .orchestrator
            .create(
                &state,
                &obj(vec![
                    ("session_id", s("sess-codex-stop")),
                    ("title", s("codex-stop")),
                    ("prompt", s("停止テスト")),
                    ("orchestrator_agent", s("codex")),
                    ("worker_agent", s("codex")),
                    ("approval_mode", s("auto_approve")),
                    ("skip_plan_when_simple", J::Bool(false)),
                    ("worktree_mode", s("current_branch")),
                ]),
            )
            .unwrap();
        let id2 = text(&created2, "id").to_string();
        let _ = wait_until(Duration::from_secs(10), "run 2 activity", || {
            state.orchestrator.tick(&state);
            let inner = lock_or_recover(&state.orchestrator.inner);
            inner
                .records
                .iter()
                .find(|r| r.id == id2 && !r.activity.is_empty())
                .cloned()
        });
        state.orchestrator.stop_session(&state, "sess-codex-stop");
        let stopped = state.orchestrator.get_json(&id2).unwrap();
        let planner_sid2 = text(&stopped, "planner_session_id").to_string();
        assert!(
            state
                .runner
                .can_reuse_codex_resident(&planner_sid2, &root.to_string_lossy(), "plan_only", true)
                .is_none()
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "benchmark"]
    fn benchmark_codex_resident_planner_vs_oneshot() {
        let (root, state) = fixture();
        let peer = root.join("bench_resident_codex.py");
        let spawn_log = root.join("bench_spawns.jsonl");
        let turn_log = root.join("bench_turns.jsonl");
        write_resident_codex_mock(&peer, &spawn_log, &turn_log, 0.35);

        let opts = agent_kanban_core::adapters::SessionLaunchOptions {
            approval_mode: Some("plan_only"),
            chiasma_mcp_only: true,
            ..Default::default()
        };
        let cwd_str = root.to_string_lossy().to_string();
        let peer_str = peer.to_string_lossy().to_string();

        // Helper to wait for a session to reach Completed.
        let wait_done = |sid: &str| {
            wait_until(Duration::from_secs(10), "turn completed", || {
                state
                    .runner
                    .snapshot(sid)
                    .filter(|s| s.status == SessionStatus::Completed)
            })
        };

        // 1. Resident mode (this PR): 3 parent turns on 1 app-server process.
        let t0 = std::time::Instant::now();
        let res_sid = "bench-codex-res";
        let pid0 = state
            .runner
            .run_codex_resident_turn_with_prompt(
                res_sid,
                &peer_str,
                &cwd_str,
                "サブタスクへ分解: round 1",
                &opts,
                SessionOrigin::Managed,
                None,
                &[],
            )
            .unwrap();
        wait_done(res_sid);
        for round in 2..=3 {
            let pid = state
                .runner
                .run_codex_resident_turn_with_prompt(
                    res_sid,
                    &peer_str,
                    &cwd_str,
                    &format!("最終判定をJSONのみで返してください: round {round}"),
                    &opts,
                    SessionOrigin::Managed,
                    Some((pid0, &format!("最終判定をJSONのみで返してください: round {round}"))),
                    &[],
                )
                .unwrap();
            assert_eq!(pid, pid0);
            wait_done(res_sid);
        }
        let resident_ms = t0.elapsed().as_millis();
        let resident_spawns = fs::read_to_string(&spawn_log).unwrap().lines().count();
        let _ = state.runner.kill_session(res_sid);
        assert_eq!(resident_spawns, 1);

        // 2. Non-resident mode (origin/main): 3 parent turns spawning 3 processes.
        let _ = fs::remove_file(&spawn_log);
        let t1 = std::time::Instant::now();
        for round in 1..=3 {
            let sid = "bench-codex-oneshot";
            let mut plan = agent_kanban_core::adapters::codex::CodexAdapter::build_launch_plan_with_options(
                &cwd_str,
                &format!("round {round}"),
                &opts,
            );
            plan.set_program(peer_str.clone());
            state
                .runner
                .spawn_codex_launch_plan(sid, &plan, SessionOrigin::Managed, &[])
                .unwrap();
            wait_done(sid);
        }
        let oneshot_ms = t1.elapsed().as_millis();
        let oneshot_spawns = fs::read_to_string(&spawn_log).unwrap().lines().count();
        assert_eq!(oneshot_spawns, 3);

        eprintln!(
            "CODEX_RESIDENT_BENCH resident_spawns={resident_spawns} resident_3_turns_ms={resident_ms} oneshot_spawns={oneshot_spawns} oneshot_3_turns_ms={oneshot_ms}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn format_review_skip_summary_preserves_long_japanese_preserves_multiline_and_caps_huge_summaries() {
        let long_ja_summary = format!(
            "{}。最後に、バックエンドの環境スキャンで拾った未知モデルを捨てずに動的登録する仕組みと、任意モデルIDを指定できる入力欄を併せて実装しました。",
            "日本語の長い要約文をテストします。".repeat(25)
        );
        assert!(long_ja_summary.chars().count() >= 300);

        let multiline_summary = "1行目の要約です。\n- 箇条書きA\n- 箇条書きB\n\n補足段落です。";
        let huge_summary = "あ".repeat(REVIEW_SKIP_MAX_SUBTASK_SUMMARY_CHARS + 250);

        let make_subtask = |id: &str, title: &str, summary: &str| OrchestratorSubtask {
            id: id.into(),
            title: title.into(),
            role: "implementer".into(),
            prompt: "テスト".into(),
            status: "completed".into(),
            summary: summary.into(),
            source: Some(SubtaskSource::Plan),
            context_from: None,
            writes: Vec::new(),
            reads: Vec::new(),
            shared_resources: Vec::new(),
            has_side_effects: false,
        };

        let run = OrchestratorRun {
            id: "run-skip-report".into(),
            session_id: "sess-skip-report".into(),
            trigger_log_id: "t1".into(),
            title: "skip report".into(),
            objective: "要約表示".into(),
            repo: ".".into(),
            cwd: ".".into(),
            branch: "main".into(),
            orchestrator_agent: "codex".into(),
            orchestrator_model: "gpt-6-astra@xhigh".into(),
            worker_agent: "codex".into(),
            worker_model: "gpt-6-luna@low".into(),
            approval: "ask_permission".into(),
            status: "complete".into(),
            paused_status: String::new(),
            plan_summary: String::new(),
            subtasks: vec![
                make_subtask("sub-1", "長い日本語要約", &long_ja_summary),
                make_subtask("sub-2", "複数行要約", multiline_summary),
                make_subtask("sub-3", "超長文要約", &huge_summary),
                make_subtask("sub-4", "空要約", "   "),
            ],
            active_subtask_idx: 0,
            review_summary: String::new(),
            question: String::new(),
            answer: String::new(),
            last_answer_start: None,
            last_error: String::new(),
            requires_user_decision: false,
            rounds: 0,
            worker_pid: 0,
            started_at: 0,
            updated_at: 1,
            managed_by: "orchestrator".into(),
            harness_mode: "native_first".into(),
            wait_for_direct_turn: false,
            conversation_history: String::new(),
            image_paths: Vec::new(),
            proposed_session_titles: Vec::new(),
            pending_separate_sessions: Vec::new(),
            submissions: Vec::new(),
            activity: Vec::new(),
            parallel_workers: Vec::new(),
            parallel_worktrees: std::collections::HashMap::new(),
            consecutive_same_failures: 0,
            last_failure_prefix: String::new(),
            limit_policy: "stop".into(),
            verification_gate_summary: "status=PASS cmd=cargo test".into(),
            verification_gate_fingerprint: String::new(),
            review_baseline_head: String::new(),
            skip_review_on_pass: true,
            skip_plan_when_simple: true,
            plan_replaced_during_worker: false,
            manual_review_requested: false,
            recorded_spine_status: String::new(),
            verifier_agent: String::new(),
            verifier_model: String::new(),
        };

        let report = format_review_skip_summary(&run, 2, 18);
        assert!(report.contains("### サブタスク結果"));
        assert!(report.contains(&format!("- **長い日本語要約** [completed]: {long_ja_summary}")));
        assert!(report.contains(
            "- **複数行要約** [completed]: 1行目の要約です。\n  - 箇条書きA\n  - 箇条書きB\n\n  補足段落です。"
        ));
        assert!(report.contains(&format!(
            "- **超長文要約** [completed]: {}…（続きは個別ログ）",
            "あ".repeat(REVIEW_SKIP_MAX_SUBTASK_SUMMARY_CHARS)
        )));
        assert!(!report.contains(&"あ".repeat(REVIEW_SKIP_MAX_SUBTASK_SUMMARY_CHARS + 1)));
        assert!(report.contains("- **空要約** [completed]"));
    }
}
