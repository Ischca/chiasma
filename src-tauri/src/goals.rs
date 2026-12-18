use crate::subagents::{native_model, normalize_model_spec, SubagentOverrides};
use crate::{orchestrator::Activity, DesktopAppState};
use agent_kanban_core::{
    acp::{self, AcpPromptConfig},
    adapters::{
        antigravity::AntigravityAdapter, attachments, claude::ClaudeCodeAdapter,
        codex::CodexAdapter, SessionLaunchOptions,
    },
    atomic_write_string,
    json::JsonValue as J,
    lock_or_recover,
    metrics::{self, Key as MetricKey},
    models::{AgentKind, HarnessMode, SessionMode, SessionStatus, StructuredSessionEvent},
    runner::{SessionOrigin, SessionStreamSnapshot},
    truncate_utf8_bytes,
};
use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn obj(items: Vec<(&str, J)>) -> J {
    J::Object(items.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

pub(crate) fn s(text: &str) -> J {
    J::Str(text.into())
}

pub(crate) fn n(value: u64) -> J {
    J::Number(value as f64)
}

pub(crate) fn text<'a>(v: &'a J, key: &str) -> &'a str {
    v.get(key).and_then(J::as_str).unwrap_or("")
}

pub(crate) fn number(v: &J, key: &str) -> u64 {
    v.get(key).and_then(J::as_u64).unwrap_or(0)
}

pub(crate) fn agent(key: &str) -> AgentKind {
    match key {
        "claude_code" => AgentKind::ClaudeCode,
        "antigravity" => AgentKind::Antigravity,
        _ => AgentKind::Codex,
    }
}

pub(crate) fn live(snapshot: &SessionStreamSnapshot) -> bool {
    matches!(
        snapshot.status,
        SessionStatus::Running | SessionStatus::AwaitingApproval
    )
}

fn parse_ps_etime_secs(raw: &str) -> Option<u64> {
    let (days, rest) = match raw.trim().split_once('-') {
        Some((d, r)) => (d.trim().parse::<u64>().ok()?, r),
        None => (0, raw.trim()),
    };
    let mut parts = rest.split(':').rev();
    let secs = parts.next()?.parse::<u64>().ok()?;
    let mins = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let hours = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    Some(days * 86400 + hours * 3600 + mins * 60 + secs)
}

pub(crate) fn process_alive_since(pid: u64, started_at: u64) -> bool {
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        if pid == 0 || started_at == 0 || pid > i32::MAX as u64 {
            return false;
        }
        #[expect(
            unsafe_code,
            reason = "POSIX kill(pid, 0) でプロセス生存確認を行うため"
        )]
        if unsafe { kill(pid as i32, 0) != 0 } {
            return false;
        }
        if let Ok(out) = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "stat=,etime="])
            .output()
        {
            if !out.status.success() {
                return false;
            }
            let line = String::from_utf8_lossy(&out.stdout);
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return false;
            }
            let mut parts = trimmed.split_whitespace();
            let stat = parts.next().unwrap_or("");
            if stat.starts_with('Z') {
                return false;
            }
            if started_at > 0 {
                if let Some(etime_str) = parts.next() {
                    if let Some(elapsed) = parse_ps_etime_secs(etime_str) {
                        let age = now().saturating_sub(started_at);
                        if elapsed.saturating_add(10) < age {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, started_at);
        false
    }
}

pub(crate) fn parse_image_paths(body: &J) -> Vec<String> {
    body.get("image_paths")
        .or_else(|| body.get("image_ids"))
        .and_then(J::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(J::as_str)
                .map(|raw| raw.trim().to_string())
                .filter(|raw| !raw.is_empty() && !raw.contains('\0'))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn extract_assistant_texts(snapshot: &SessionStreamSnapshot) -> Vec<String> {
    collect_assistant_texts(snapshot.events.iter().map(|event| match event {
        StructuredSessionEvent::AgentDelta { text } => ("agent_delta", text.as_str()),
        StructuredSessionEvent::AgentMessage { text } => ("agent_message", text.as_str()),
        _ => ("", ""),
    }))
}

pub(crate) fn collect_assistant_texts<'a>(events: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    let mut messages = Vec::new();
    let mut delta_buf = String::new();
    for (kind, text) in events {
        match kind {
            "agent_delta" => {
                delta_buf.push_str(text);
            }
            "agent_message" => {
                if !delta_buf.trim().is_empty() && !text.starts_with(delta_buf.as_str()) {
                    messages.push(std::mem::take(&mut delta_buf));
                }
                delta_buf.clear();
                if !text.trim().is_empty() {
                    messages.push(text.to_owned());
                }
            }
            _ => {
                if !delta_buf.trim().is_empty() {
                    messages.push(std::mem::take(&mut delta_buf));
                } else {
                    delta_buf.clear();
                }
            }
        }
    }
    if !delta_buf.trim().is_empty() {
        messages.push(delta_buf);
    }
    messages
}

fn contains_report_paragraphs(report: &str, previous: &str) -> bool {
    let mut remaining = report;
    let mut at_paragraph_start = true;
    loop {
        if at_paragraph_start
            && remaining.strip_prefix(previous).is_some_and(|after| {
                after.split('\n').take(2).all(|line| line.trim().is_empty())
            })
        {
            return true;
        }
        let Some((line, rest)) = remaining.split_once('\n') else {
            return false;
        };
        at_paragraph_start = line.trim().is_empty();
        remaining = rest;
    }
}

pub(crate) fn worker_report(snapshot: &SessionStreamSnapshot) -> String {
    report_from_messages(&extract_assistant_texts(snapshot))
}

pub(crate) fn report_from_messages(messages: &[String]) -> String {
    const MAX_BYTES: usize = 3_000;
    let Some(latest) = messages.last().map(|message| message.trim()) else {
        return String::new();
    };
    let mut report = truncate_utf8_bytes(latest, MAX_BYTES).to_string();
    if let Some(previous) = messages.iter().rev().nth(1).map(|message| message.trim()) {
        // A long status update must not crowd out the final report.
        // Keep unique evidence unless the final report reprints the whole update.
        if previous.len() + report.len() < MAX_BYTES
            && !contains_report_paragraphs(latest, previous)
        {
            report.insert(0, '\n');
            report.insert_str(0, previous);
        }
    }
    report
}

pub(crate) fn worker_failure(snapshot: &SessionStreamSnapshot) -> Option<&str> {
    (snapshot.status == SessionStatus::Failed).then(|| {
        snapshot
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                StructuredSessionEvent::TurnFailed { error } if !error.trim().is_empty() => {
                    Some(truncate_utf8_bytes(error.trim(), 1_000))
                }
                _ => None,
            })
            .unwrap_or("実行エラーで中断")
    })
}

fn worker_evidence(snapshot: &SessionStreamSnapshot) -> Option<(u32, u64)> {
    let pid = snapshot.pid?;
    let mut hash = DefaultHasher::new();
    for event in &snapshot.events {
        match event {
            StructuredSessionEvent::AgentMessage { text }
            | StructuredSessionEvent::AgentDelta { text } => (0, text).hash(&mut hash),
            StructuredSessionEvent::ToolResult { tool_use_id, output, is_error } => {
                (1, tool_use_id, output, is_error).hash(&mut hash);
            }
            StructuredSessionEvent::FileDiff { file_path, unified_diff, .. } => {
                (2, file_path, unified_diff).hash(&mut hash);
            }
            _ => {}
        }
    }
    Some((pid, hash.finish()))
}

#[derive(Clone, Debug)]
struct Criterion {
    id: String,
    text: String,
    verification: String,
    check_command: String,
    status: String,
    evidence: String,
}

impl Criterion {
    fn json(&self) -> J {
        obj(vec![
            ("id", s(&self.id)),
            ("text", s(&self.text)),
            ("verification", s(&self.verification)),
            ("check_command", s(&self.check_command)),
            ("status", s(&self.status)),
            ("evidence", s(&self.evidence)),
        ])
    }

    fn read(v: &J) -> Self {
        Self {
            id: text(v, "id").into(),
            text: text(v, "text").into(),
            verification: text(v, "verification").into(),
            check_command: text(v, "check_command").into(),
            status: text(v, "status").into(),
            evidence: text(v, "evidence").into(),
        }
    }

    fn for_worker(&self) -> J {
        if self.status == "passed" {
            obj(vec![
                ("id", s(&self.id)),
                ("text", s(&self.text)),
                ("status", s(&self.status)),
            ])
        } else {
            self.json()
        }
    }
}

#[derive(Clone, Debug)]
pub struct Goal {
    id: String,
    session_id: String,
    title: String,
    objective: String,
    repo: String,
    cwd: String,
    branch: String,
    agent: String,
    model: String,
    subagent: SubagentOverrides,
    approval: String,
    harness_mode: HarnessMode,
    limit_policy: String,
    instructions: String,
    status: String,
    criteria: Vec<Criterion>,
    question: String,
    answer: String,
    next_action: String,
    last_error: String,
    revision: u64,
    review_revision: u64,
    review_started_at: u64,
    // Process-local evidence from the last review launched while the worker was live.
    reviewed_worker_evidence: Option<(u32, u64)>,
    rounds: u64,
    last_check: u64,
    next_check: u64,
    interval: u64,
    worker_pid: u64,
    worker_thread_id: String,
    worker_failure: String,
    errors: u64,
    stalled: u64,
    review_kind: String,
    image_paths: Vec<String>,
    last_request_id: String,
    trigger_log_id: String,
    activity: Vec<Activity>,
    last_check_failures: BTreeMap<String, String>,
    recorded_spine_key: String,
    last_worker_failure_prefix: String,
    consecutive_worker_failures: u32,
}

impl Goal {
    pub fn json(&self) -> J {
        let images: Vec<J> = self.image_paths.iter().map(|p| s(p)).collect();
        obj(vec![
            ("id", s(&self.id)),
            ("session_id", s(&self.session_id)),
            ("title", s(&self.title)),
            ("objective", s(&self.objective)),
            ("repo", s(&self.repo)),
            ("worktree_path", s(&self.cwd)),
            ("branch", s(&self.branch)),
            ("agent", s(&self.agent)),
            ("model", s(&self.model)),
            ("subagent_agent", s(&self.subagent.agent)),
            ("subagent_model", s(&self.subagent.model)),
            ("subagent_effort", s(&self.subagent.effort)),
            ("approval", s(&self.approval)),
            ("harness_mode", s(self.harness_mode.as_slug())),
            ("limit_policy", s(&self.limit_policy)),
            ("instructions", s(&self.instructions)),
            ("status", s(&self.status)),
            (
                "criteria",
                J::Array(self.criteria.iter().map(Criterion::json).collect()),
            ),
            ("question", s(&self.question)),
            ("answer", s(&self.answer)),
            ("next_action", s(&self.next_action)),
            ("last_error", s(&self.last_error)),
            ("revision", n(self.revision)),
            ("review_revision", n(self.review_revision)),
            ("review_started_at", n(self.review_started_at)),
            ("rounds", n(self.rounds)),
            ("last_check", n(self.last_check)),
            ("next_check", n(self.next_check)),
            ("interval", n(self.interval)),
            ("worker_pid", n(self.worker_pid)),
            ("worker_thread_id", s(&self.worker_thread_id)),
            ("worker_failure", s(&self.worker_failure)),
            ("errors", n(self.errors)),
            ("stalled", n(self.stalled)),
            ("review_kind", s(&self.review_kind)),
            ("reviewer_session_id", s(&self.reviewer())),
            ("last_request_id", s(&self.last_request_id)),
            ("trigger_log_id", s(&self.trigger_log_id)),
            ("activity", J::Array(self.activity.iter().map(Activity::json).collect())),
            ("image_paths", J::Array(images.clone())),
            ("image_ids", J::Array(images)),
        ])
    }

    fn read(v: &J) -> Result<Self, String> {
        if text(v, "id").is_empty()
            || text(v, "session_id").is_empty()
            || text(v, "objective").is_empty()
        {
            return Err("保存されたゴールが不正です".into());
        }
        Ok(Self {
            id: text(v, "id").into(),
            session_id: text(v, "session_id").into(),
            title: text(v, "title").into(),
            objective: text(v, "objective").into(),
            repo: text(v, "repo").into(),
            cwd: text(v, "worktree_path").into(),
            branch: text(v, "branch").into(),
            agent: text(v, "agent").into(),
            model: text(v, "model").into(),
            subagent: SubagentOverrides::read(
                v,
                "subagent_agent",
                "subagent_model",
                "subagent_effort",
            ),
            approval: text(v, "approval").into(),
            harness_mode: HarnessMode::from_str_opt(Some(text(v, "harness_mode"))),
            limit_policy: {
                let p = text(v, "limit_policy").trim();
                if p.is_empty() { "manual".into() } else { p.into() }
            },
            instructions: text(v, "instructions").into(),
            status: text(v, "status").into(),
            criteria: v
                .get("criteria")
                .and_then(J::as_array)
                .unwrap_or(&[])
                .iter()
                .map(Criterion::read)
                .collect(),
            question: text(v, "question").into(),
            answer: text(v, "answer").into(),
            next_action: text(v, "next_action").into(),
            last_error: text(v, "last_error").into(),
            revision: number(v, "revision"),
            review_revision: number(v, "review_revision"),
            review_started_at: number(v, "review_started_at"),
            reviewed_worker_evidence: None,
            rounds: number(v, "rounds"),
            last_check: number(v, "last_check"),
            next_check: number(v, "next_check"),
            interval: number(v, "interval").clamp(60, 3600),
            worker_pid: number(v, "worker_pid"),
            worker_thread_id: text(v, "worker_thread_id").into(),
            worker_failure: text(v, "worker_failure").into(),
            errors: number(v, "errors"),
            stalled: number(v, "stalled"),
            review_kind: text(v, "review_kind").into(),
            image_paths: parse_image_paths(v),
            last_request_id: text(v, "last_request_id").into(),
            trigger_log_id: text(v, "trigger_log_id").into(),
            activity: v.get("activity").and_then(J::as_array).unwrap_or_default()
                .iter().map(Activity::read).collect(),
            last_check_failures: BTreeMap::new(),
            recorded_spine_key: {
                let st = text(v, "status");
                if matches!(st, "complete" | "needs_input") {
                    format!("{}:{}:{}", st, number(v, "rounds"), number(v, "last_check"))
                } else {
                    String::new()
                }
            },
            last_worker_failure_prefix: String::new(),
            consecutive_worker_failures: 0,
        })
    }

    fn reviewer(&self) -> String {
        format!("{}-review", self.id)
    }

    fn recoverable_error(&mut self, error: String) {
        self.errors += 1;
        self.last_error = error;
        self.next_check = now() + 60;
        self.status = if self.errors >= 3 {
            "needs_input"
        } else {
            "retrying"
        }
        .into();
        if self.errors >= 3 {
            self.question = format!("確認を続けられませんでした。{}", self.last_error);
        }
    }
}

const MAX_GOAL_ACTIVITIES: usize = 32;
const MAX_STORED_GOALS: usize = 40;

fn load_from_repo(repo: &str) -> (Vec<Goal>, Option<String>) {
    let path = PathBuf::from(repo).join(".chiasma/goals.json");
    let loaded = if path.exists() {
        fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| J::parse(&raw))
            .and_then(|v| {
                v.as_array()
                    .ok_or_else(|| "ゴールの保存形式が不正です".to_string())
                    .map(|items| {
                        let mut records = Vec::with_capacity(items.len());
                        for item in items {
                            match Goal::read(item) {
                                Ok(rec) => records.push(rec),
                                Err(err) => {
                                    eprintln!("[chiasma][goals] skipping corrupt goal record: {err}");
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

struct GoalStoreInner {
    repo: String,
    records: Vec<Goal>,
    load_error: Option<String>,
    dirty_save: bool,
}

pub struct GoalStore {
    inner: Mutex<GoalStoreInner>,
    tick_lock: Mutex<()>,
    save_lock: Mutex<()>,
    /// Time spent in each goal status, the Goal counterpart of `orchestrator.status`.
    status_clock: Mutex<metrics::StatusClock>,
}

enum GoalLaunchKind {
    Review { planning: bool, evidence: Option<(u32, u64)> },
    Worker,
}

struct PendingGoalLaunch {
    goal_id: String,
    expected_status: String,
    goal_snapshot: Goal,
    sid: String,
    prompt: String,
    review: bool,
    kind: GoalLaunchKind,
}

impl GoalStore {
    pub fn has_active_run_in(&self, session: Option<&str>) -> bool {
        lock_or_recover(&self.inner).records.iter().any(|run| {
            session.is_none_or(|id| id == run.session_id)
                && matches!(
                    run.status.as_str(),
                    "planning"
                        | "planning_review"
                        | "ready_work"
                        | "working"
                        | "approval_wait"
                        | "ready_check"
                        | "reviewing"
                        | "retrying"
                        | "finishing"
                )
        })
    }

    pub fn new(repo: &str) -> Self {
        let (records, load_error) = load_from_repo(repo);
        Self {
            inner: Mutex::new(GoalStoreInner {
                repo: repo.to_string(),
                records,
                load_error,
                dirty_save: false,
            }),
            tick_lock: Mutex::new(()),
            save_lock: Mutex::new(()),
            status_clock: Mutex::new(metrics::StatusClock::new("goal.status")),
        }
    }

    pub fn switch_repo(&self, new_repo: &str) {
        let _tick_guard = lock_or_recover(&self.tick_lock);
        let _save_guard = lock_or_recover(&self.save_lock);
        let (records, load_error) = load_from_repo(new_repo);
        let mut inner = lock_or_recover(&self.inner);
        inner.repo = new_repo.to_string();
        inner.records = records;
        inner.load_error = load_error;
        inner.dirty_save = false;
    }

    fn ready_inner(inner: &GoalStoreInner) -> Result<(), String> {
        if let Some(error) = inner.load_error.as_ref() {
            Err(format!("ゴールを読み込めません: {}", error))
        } else {
            Ok(())
        }
    }

    pub fn ready(&self) -> Result<(), String> {
        Self::ready_inner(&lock_or_recover(&self.inner))
    }

    fn save_payload(inner: &GoalStoreInner) -> Result<(String, String), String> {
        Self::ready_inner(inner)?;
        let payload = J::Array(inner.records.iter().map(Goal::json).collect()).to_json_string();
        Ok((inner.repo.clone(), payload))
    }

    fn write_payload(&self, repo: &str, payload: &str) -> Result<(), String> {
        let _save_guard = lock_or_recover(&self.save_lock);
        let path = PathBuf::from(repo).join(".chiasma/goals.json");
        atomic_write_string(&path, payload).map_err(|e| e.to_string())
    }

    fn observe_status_metrics(&self, inner: &GoalStoreInner) {
        lock_or_recover(&self.status_clock)
            .observe_and_emit(inner.records.iter().map(|goal| (goal.id.as_str(), goal.status.as_str())));
    }

    fn save_inner(&self, inner: &GoalStoreInner) -> Result<(), String> {
        self.observe_status_metrics(inner);
        let (repo, payload) = Self::save_payload(inner)?;
        self.write_payload(&repo, &payload)
    }

    pub fn get_json(&self, id_or_session: &str) -> Option<J> {
        lock_or_recover(&self.inner)
            .records
            .iter()
            .find(|g| g.id == id_or_session || g.session_id == id_or_session)
            .map(Goal::json)
    }

    pub fn list(&self, state: &DesktopAppState, session_id: Option<&str>) -> Result<J, String> {
        let inner = lock_or_recover(&self.inner);
        Self::ready_inner(&inner)?;
        Ok(J::Array(
            inner
                .records
                .iter()
                .filter(|goal| session_id.is_none_or(|id| id == goal.session_id))
                .map(|goal| {
                    let mut json = goal.json();
                    if let J::Object(ref mut values) = json {
                        let requests = state
                            .runner
                            .snapshot(&goal.reviewer())
                            .filter(live)
                            .map(|snapshot| {
                                snapshot
                                    .events
                                    .iter()
                                    .filter_map(|event| match event {
                                        StructuredSessionEvent::ApprovalRequest {
                                            request_id,
                                            command_or_tool,
                                            reason,
                                            resolved: false,
                                        } => Some(obj(vec![
                                            ("request_id", s(request_id)),
                                            ("command_or_tool", s(command_or_tool)),
                                            ("reason", s(reason)),
                                            ("resolved", J::Bool(false)),
                                        ])),
                                        _ => None,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        values.insert("pending_requests".into(), J::Array(requests));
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
        let kind = text(body, "agent");
        if sid.is_empty() || prompt.trim().is_empty() || prompt.len() > 64000 {
            return Err("ゴールと達成したい条件を入力してください".into());
        }
        if !matches!(kind, "codex" | "claude_code" | "antigravity") {
            return Err("継続ゴールにはCodex・Claude Code・Antigravityのいずれかを選んでください".into());
        }
        let toolchains_available = lock_or_recover(&state.toolchains)
            .iter()
            .any(|tool| tool.id == kind && tool.available);
        if !toolchains_available {
            return Err("選択したエージェントのCLIが見つかりません".into());
        }
        let image_paths = parse_image_paths(body);
        for p in &image_paths {
            if !Path::new(p).is_file() {
                return Err(format!("添付画像が見つかりません: {}", p));
            }
        }

        let subagent =
            SubagentOverrides::read(body, "subagent_agent", "subagent_model", "subagent_effort");
        subagent.validate()?;
        let orchestrator_approval = state.orchestrator.latest_run_approval_for_session(sid);
        let mut inner = lock_or_recover(&self.inner);
        Self::ready_inner(&inner)?;
        if let Some(goal) = inner.records.iter_mut().find(|goal| goal.session_id == sid) {
            let addition = format!("\n\n追加の要求:\n{}", prompt);
            // A lost HTTP response must be safe to retry without restarting
            // planning or appending the same requirements a second time.
            let request_id = text(body, "request_id");
            if (!request_id.is_empty() && request_id == goal.last_request_id)
                || (request_id.is_empty()
                    && (goal.objective == prompt || goal.objective.ends_with(&addition))
                    && goal.image_paths == image_paths)
            {
                return Ok(goal.json());
            }
            if body.get("update_existing").and_then(J::as_bool) != Some(true) {
                return Err(
                    "このセッションには既にゴールがあります。条件を編集するか再開してください"
                        .into(),
                );
            }
            if goal.objective.len() + addition.len() > 64000 {
                return Err("ゴールの要求が長すぎます。条件を編集してください".into());
            }
            let prev_goal = goal.clone();
            if goal.objective != prompt && !goal.objective.ends_with(&addition) {
                goal.objective.push_str(&addition);
            }
            if !subagent.is_empty() {
                goal.subagent = subagent;
            }
            goal.last_request_id = request_id.into();
            goal.trigger_log_id = text(body, "trigger_log_id").into();
            for p in image_paths {
                if !goal.image_paths.contains(&p) {
                    goal.image_paths.push(p);
                }
            }
            goal.criteria.clear();
            goal.question.clear();
            goal.next_action.clear();
            goal.last_error.clear();
            goal.errors = 0;
            goal.stalled = 0;
            goal.worker_failure.clear();
            if let Some(worker) = state.runner.snapshot(sid) {
                if !live(&worker) {
                    goal.worker_pid = 0;
                }
            }
            goal.status = "planning".into();
            goal.next_check = now();
            goal.revision += 1;
            let json = goal.json();
            if let Err(err) = self.save_inner(&inner) {
                if let Some(g) = inner.records.iter_mut().find(|g| g.session_id == sid) {
                    *g = prev_goal;
                }
                return Err(err);
            }
            inner.dirty_save = false;
            return Ok(json);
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
        let existing_path = worker_cwd
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| text(body, "worktree_path"));
        let existing = if existing_path.is_empty() {
            None
        } else {
            manager
                .inspect_worktree_by_branch_or_path(existing_path)
                .filter(|worktree| {
                    worker.is_some()
                        || fs::canonicalize(&worktree.path).ok()
                            != fs::canonicalize(manager.repo_root()).ok()
                })
        };
        let is_git = manager.is_git_work_tree();
        if worker.as_ref().map(live).unwrap_or(false) && existing.is_none() && is_git {
            return Err(
                "実行中の作業場所を確認できません。現在の作業が完了してから再送信してください"
                    .into(),
            );
        }
        let worktree_mode = text(body, "worktree_mode");
        let wt = if let Some(existing) = existing {
            existing
        } else if worktree_mode == "current_branch" || !is_git {
            let (branch, _, _) = manager.detect_git_metadata();
            let base_branch = text(body, "base_branch");
            agent_kanban_core::models::WorktreeInfo {
                branch: branch.clone(),
                base_branch: if base_branch.is_empty() {
                    branch
                } else {
                    base_branch.to_string()
                },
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
        let worker_thread_id = worker
            .as_ref()
            .and_then(|s| s.external_session_id.clone())
            .unwrap_or_default();

        let resolved_approval = state.resolve_effective_approval_mode(
            Some(text(body, "approval_mode")),
            Some(sid),
            Some(&wt.path),
            orchestrator_approval.as_deref(),
        );
        let goal = Goal {
            id: format!("goal-{}-{}", now(), sid),
            session_id: sid.into(),
            title: text(body, "title").into(),
            objective: prompt.into(),
            repo: inner.repo.clone(),
            cwd: wt.path,
            branch: wt.branch,
            agent: kind.into(),
            model: text(body, "model_spec").into(),
            subagent,
            approval: resolved_approval,
            harness_mode: HarnessMode::from_str_opt(Some(text(body, "harness_mode"))),
            limit_policy: {
                let p = text(body, "limit_policy").trim();
                if p.is_empty() { "manual".into() } else { p.into() }
            },
            instructions: String::new(),
            status: "planning".into(),
            criteria: vec![],
            question: String::new(),
            answer: String::new(),
            next_action: String::new(),
            last_error: String::new(),
            revision: 1,
            review_revision: 0,
            review_started_at: 0,
            reviewed_worker_evidence: None,
            rounds: 0,
            last_check: 0,
            next_check: now(),
            interval: number(body, "interval").clamp(300, 3600),
            worker_pid: worker.and_then(|w| w.pid).unwrap_or(0) as u64,
            worker_thread_id,
            worker_failure: String::new(),
            errors: 0,
            stalled: 0,
            review_kind: String::new(),
            image_paths,
            last_request_id: text(body, "request_id").into(),
            trigger_log_id: text(body, "trigger_log_id").into(),
            activity: vec![],
            last_check_failures: BTreeMap::new(),
            recorded_spine_key: String::new(),
            last_worker_failure_prefix: String::new(),
            consecutive_worker_failures: 0,
        };
        let json = goal.json();
        inner.records.push(goal);
        while inner.records.len() > MAX_STORED_GOALS {
            if let Some(old_idx) = inner.records.iter().position(|g| g.status == "complete") {
                inner.records.remove(old_idx);
            } else {
                break;
            }
        }
        if let Err(error) = self.save_inner(&inner) {
            inner.records.pop();
            return Err(error);
        }
        inner.dirty_save = false;
        Ok(json)
    }

    pub fn action(&self, state: &DesktopAppState, body: &J) -> Result<J, String> {
        let mut kill_reviewer_sid = None;
        let json = {
            let mut inner = lock_or_recover(&self.inner);
            Self::ready_inner(&inner)?;
            let goal = inner
                .records
                .iter_mut()
                .find(|g| g.id == text(body, "id"))
                .ok_or("ゴールが見つかりません")?;
            let action = text(body, "action");
            let answer = text(body, "answer").trim();
            if answer.is_empty()
                && matches!(goal.status.as_str(), "planning_review" | "reviewing")
                && matches!(action, "resume" | "check")
            {
                return Ok(goal.json());
            }
            if goal.status == "needs_input" && action == "resume" && answer.is_empty() {
                return Err("判断や補足を入力してください".into());
            }
            let prev_goal = goal.clone();
            let apply_model_overrides = |goal: &mut Goal| {
                let next_agent = text(body, "agent").trim();
                if !next_agent.is_empty() && next_agent != goal.agent {
                    goal.agent = crate::DesktopAppState::agent_kind_slug(&agent(next_agent)).to_string();
                    goal.worker_thread_id.clear();
                }
                let next_model = {
                    let m = text(body, "model_spec").trim();
                    if m.is_empty() { text(body, "model").trim() } else { m }
                };
                if body.get("model_spec").is_some() || body.get("model").is_some() {
                    goal.model = next_model.to_string();
                }
                let sa_agent = text(body, "subagent_agent").trim();
                if !sa_agent.is_empty() {
                    goal.subagent.agent = sa_agent.to_string();
                }
                if body.get("subagent_model").is_some() {
                    goal.subagent.model = text(body, "subagent_model").trim().to_string();
                }
                if body.get("subagent_effort").is_some() {
                    goal.subagent.effort = text(body, "subagent_effort").trim().to_string();
                }
                let next_policy = text(body, "limit_policy").trim();
                if !next_policy.is_empty() {
                    goal.limit_policy = next_policy.to_string();
                }
            };
            match action {
                "pause" => goal.status = "paused".into(),
                "resume" | "check" | "switch_model" => {
                    apply_model_overrides(goal);
                    if matches!(goal.status.as_str(), "paused" | "needs_input")
                        || action == "switch_model"
                    {
                        kill_reviewer_sid = Some(goal.reviewer());
                        goal.review_started_at = 0;
                    }
                    if !answer.is_empty() {
                        if !goal.answer.is_empty() {
                            goal.answer.push('\n');
                        }
                        goal.answer.push_str(answer);
                    }
                    goal.question.clear();
                    goal.errors = 0;
                    goal.last_error.clear();
                    goal.worker_failure.clear();
                    goal.status = if goal.criteria.is_empty() {
                        "planning"
                    } else {
                        "ready_check"
                    }
                    .into();
                    goal.next_check = now();
                }
                "edit" => {
                    let criterion = goal
                        .criteria
                        .iter_mut()
                        .find(|c| c.id == text(body, "criterion_id"))
                        .ok_or("条件が見つかりません")?;
                    let value = text(body, "text").trim();
                    if value.is_empty() {
                        return Err("条件を入力してください".into());
                    }
                    criterion.text = value.into();
                    criterion.status = "pending".into();
                    criterion.evidence.clear();
                    criterion.verification = "編集後の条件を、実際の成果物と検証結果で確認する".into();
                    if body.get("check_command").is_some() {
                        criterion.check_command = text(body, "check_command").trim().into();
                    }
                    goal.worker_failure.clear();
                    if goal.status != "paused" {
                        kill_reviewer_sid = Some(goal.reviewer());
                        goal.review_started_at = 0;
                        if goal.status != "working" {
                            goal.status = "ready_check".into();
                        }
                        goal.next_check = now();
                    }
                }
                _ => return Err("ゴールの操作が不正です".into()),
            }
            goal.revision += 1;
            let json = goal.json();
            if let Err(err) = self.save_inner(&inner) {
                if let Some(g) = inner.records.iter_mut().find(|g| g.id == prev_goal.id) {
                    *g = prev_goal;
                }
                return Err(err);
            }
            inner.dirty_save = false;
            json
        };
        if let Some(rev_sid) = kill_reviewer_sid {
            let _ = state.stop_session(&rev_sid);
        }
        Ok(json)
    }

    pub fn pause_session(&self, state: &DesktopAppState, sid: &str) {
        let mut reviewers_to_kill = Vec::new();
        {
            let mut inner = lock_or_recover(&self.inner);
            for goal in inner
                .records
                .iter_mut()
                .filter(|g| g.session_id == sid && g.status != "complete")
            {
                goal.status = "paused".into();
                goal.revision += 1;
                reviewers_to_kill.push(goal.reviewer());
            }
            if self.save_inner(&inner).is_ok() {
                inner.dirty_save = false;
            }
        }
        for rev_sid in reviewers_to_kill {
            let _ = state.stop_session(&rev_sid);
        }
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn tick(&self, state: &DesktopAppState) {
        let (repo_snapshot, mut changed, pending_launches) = {
            let _tick_guard = lock_or_recover(&self.tick_lock);
            let (repo_snapshot, orphan_checks, mut changed) = {
                let mut inner = lock_or_recover(&self.inner);
                if Self::ready_inner(&inner).is_err() {
                    return;
                }
                let mut changed = inner.dirty_save;
                let mut orphan_checks = Vec::new();
                for goal in inner.records.iter_mut() {
                    let reviewer = goal.reviewer();
                    for activity in goal.activity.iter_mut().filter(|activity| activity.is_live()) {
                        let sid = if activity.is_worker() { &goal.session_id } else { &reviewer };
                        changed |= activity.capture(state.runner.snapshot(sid).as_ref(), SessionOrigin::Managed);
                    }
                    if matches!(goal.status.as_str(), "paused" | "complete" | "needs_input") {
                        continue;
                    }
                    if goal.worker_pid > 0 && state.runner.snapshot(&goal.session_id).is_none() {
                        let started = goal
                            .activity
                            .iter()
                            .rev()
                            .find(|a| a.is_worker() && u64::from(a.pid) == goal.worker_pid)
                            .map_or(0, |a| a.last_progress_at);
                        orphan_checks.push((goal.id.clone(), goal.worker_pid, started));
                    }
                }
                (inner.repo.clone(), orphan_checks, changed)
            };

            let mut orphan_results = std::collections::HashMap::new();
            for (goal_id, pid, started_at) in orphan_checks {
                orphan_results.insert(goal_id, process_alive_since(pid, started_at));
            }

            let pending_launches = {
                let mut inner = lock_or_recover(&self.inner);
                if inner.repo != repo_snapshot {
                    return;
                }
                let mut launches = Vec::new();
                for goal in inner.records.iter_mut() {
                    if matches!(goal.status.as_str(), "paused" | "complete" | "needs_input") {
                        continue;
                    }
                    let orphan_alive = orphan_results.get(&goal.id).copied().unwrap_or(false);
                    let before_state = (
                        goal.status.clone(),
                        goal.worker_pid,
                        goal.worker_thread_id.clone(),
                        goal.worker_failure.clone(),
                        goal.last_error.clone(),
                        goal.errors,
                        goal.stalled,
                        goal.next_check,
                        goal.last_check,
                        goal.question.clone(),
                        goal.next_action.clone(),
                        goal.criteria.len(),
                    );
                    match advance_or_plan(state, goal, orphan_alive) {
                        Ok(Some(plan)) => launches.push(plan),
                        Ok(None) => {}
                        Err(error) => goal.recoverable_error(error),
                    }
                    let after_state = (
                        goal.status.clone(),
                        goal.worker_pid,
                        goal.worker_thread_id.clone(),
                        goal.worker_failure.clone(),
                        goal.last_error.clone(),
                        goal.errors,
                        goal.stalled,
                        goal.next_check,
                        goal.last_check,
                        goal.question.clone(),
                        goal.next_action.clone(),
                        goal.criteria.len(),
                    );
                    changed |= before_state != after_state;
                }
                launches
            };
            (repo_snapshot, changed, pending_launches)
        };

        let mut launch_outcomes = Vec::with_capacity(pending_launches.len());
        for mut plan in pending_launches {
            if state.current_repo_path() != repo_snapshot {
                break;
            }
            let check_failures = if matches!(plan.kind, GoalLaunchKind::Review { planning: false, .. }) {
                let mut check_span = metrics::span("goal.check_commands");
                let (check_log, failures) =
                    run_criterion_check_commands(&plan.goal_snapshot.cwd, &plan.goal_snapshot.criteria);
                check_span.set(MetricKey::Passed, failures.is_empty());
                check_span.set(
                    MetricKey::Count,
                    plan.goal_snapshot.criteria.iter().filter(|c| !c.check_command.trim().is_empty()).count() as u64,
                );
                drop(check_span);
                if !check_log.is_empty() {
                    plan.prompt = format!("{}\n\n{}", plan.prompt, check_log);
                }
                failures
            } else {
                BTreeMap::new()
            };
            let is_resume_turn = if matches!(plan.kind, GoalLaunchKind::Worker) {
                !plan.goal_snapshot.worker_thread_id.is_empty()
                    || state
                        .runner
                        .snapshot(&plan.goal_snapshot.session_id)
                        .and_then(|s| s.external_session_id)
                        .is_some_and(|id| !id.is_empty())
            } else {
                false
            };
            // Two-phase replacement for consume_spine_delta_capsule: commit only after spawn succeeds.
            let (capsule, spine_seq, spine_rev) = state.peek_spine_delta_capsule(
                &plan.goal_snapshot.session_id,
                &plan.goal_snapshot.agent,
                is_resume_turn,
                &plan.goal_snapshot.cwd,
            );
            if !capsule.is_empty() {
                plan.prompt = format!("{capsule}\n\n{}", plan.prompt);
            }
            let res = launch(state, &plan.goal_snapshot, &plan.sid, &plan.prompt, plan.review);
            if res.is_ok() {
                state.commit_spine_provider_sync(
                    &plan.goal_snapshot.session_id,
                    &plan.goal_snapshot.agent,
                    spine_seq,
                    spine_rev,
                );
            }
            launch_outcomes.push((plan, check_failures, res));
        }

        let save_target = {
            let mut inner = lock_or_recover(&self.inner);
            if inner.repo != repo_snapshot {
                drop(inner);
                for (plan, _, res) in launch_outcomes {
                    if res.is_ok() {
                        let _ = state.stop_session(&plan.sid);
                    }
                }
                return;
            }
            let mut stale_sids = Vec::new();
            for (plan, check_failures, res) in launch_outcomes {
                let Some(goal) = inner.records.iter_mut().find(|g| g.id == plan.goal_id) else {
                    if res.is_ok() {
                        stale_sids.push(plan.sid);
                    }
                    continue;
                };
                if goal.status != plan.expected_status || goal.revision != plan.goal_snapshot.revision {
                    if res.is_ok() {
                        stale_sids.push(plan.sid);
                    }
                    continue;
                }
                match res {
                    Ok(pid) => {
                        changed = true;
                        match plan.kind {
                            GoalLaunchKind::Review { planning, evidence } => {
                                goal.activity.push(Activity::new(
                                    if planning { "plan" } else { "review" },
                                    goal.trigger_log_id.clone(),
                                    pid,
                                ));
                                if goal.activity.len() > MAX_GOAL_ACTIVITIES {
                                    let excess = goal.activity.len() - MAX_GOAL_ACTIVITIES;
                                    goal.activity.drain(0..excess);
                                }
                                goal.last_check_failures = check_failures;
                                goal.review_kind = if planning { "plan" } else { "check" }.into();
                                goal.review_revision = plan.goal_snapshot.revision;
                                goal.review_started_at = now();
                                goal.reviewed_worker_evidence = evidence;
                                goal.status = if planning {
                                    "planning_review"
                                } else {
                                    "reviewing"
                                }
                                .into();
                            }
                            GoalLaunchKind::Worker => {
                                goal.activity.push(Activity::new(
                                    "worker",
                                    goal.trigger_log_id.clone(),
                                    pid,
                                ));
                                if goal.activity.len() > MAX_GOAL_ACTIVITIES {
                                    let excess = goal.activity.len() - MAX_GOAL_ACTIVITIES;
                                    goal.activity.drain(0..excess);
                                }
                                goal.worker_pid = pid as u64;
                                goal.rounds += 1;
                                goal.status = "working".into();
                                goal.next_check = now() + goal.interval;
                            }
                        }
                    }
                    Err(error) => {
                        changed = true;
                        goal.recoverable_error(error);
                    }
                }
            }
            if !stale_sids.is_empty() {
                drop(inner);
                for sid in stale_sids {
                    let _ = state.stop_session(&sid);
                }
                inner = lock_or_recover(&self.inner);
            }
            let mut pending_spine_digests = Vec::new();
            for goal in inner.records.iter_mut() {
                let is_digest_state = matches!(goal.status.as_str(), "complete" | "needs_input")
                    || (goal.status == "ready_work"
                        && (goal.last_check > 0
                            || !goal.worker_failure.is_empty()
                            || !goal.last_error.is_empty()));
                if is_digest_state {
                    let key = format!("{}:{}:{}", goal.status, goal.rounds, goal.last_check);
                    if goal.recorded_spine_key != key {
                        goal.recorded_spine_key = key;
                        let outcome = if !goal.worker_failure.trim().is_empty() {
                            goal.worker_failure.clone()
                        } else if !goal.last_error.trim().is_empty() {
                            goal.last_error.clone()
                        } else if !goal.question.trim().is_empty() {
                            goal.question.clone()
                        } else if !goal.next_action.trim().is_empty() {
                            goal.next_action.clone()
                        } else {
                            format!(
                                "criteria passed: {}/{}",
                                goal.criteria.iter().filter(|c| c.status == "passed").count(),
                                goal.criteria.len()
                            )
                        };
                        pending_spine_digests.push((
                            goal.session_id.clone(),
                            goal.agent.clone(),
                            goal.model.clone(),
                            goal.objective.clone(),
                            outcome,
                            goal.status.clone(),
                        ));
                    }
                } else if matches!(
                    goal.status.as_str(),
                    "working" | "planning" | "planning_review" | "reviewing"
                ) {
                    goal.recorded_spine_key.clear();
                }
            }
            let save_payload = if changed {
                self.observe_status_metrics(&inner);
                Self::save_payload(&inner).ok()
            } else {
                None
            };
            (save_payload, pending_spine_digests)
        };

        for (session_id, agent_slug, model_id, intent, outcome, open_state) in save_target.1 {
            state.record_managed_turn_digest(
                &session_id,
                &agent_slug,
                &model_id,
                "goal",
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
                    eprintln!("[chiasma][goals] failed to persist goals.json: {error}");
                    let mut inner = lock_or_recover(&self.inner);
                    if inner.repo == repo {
                        inner.dirty_save = true;
                    }
                }
            }
        }
    }
}

pub(crate) fn launch_agent_turn(
    state: &DesktopAppState,
    agent_id: &str,
    model_spec: &str,
    cwd: &str,
    sid: &str,
    prompt: &str,
    approval: LaunchApproval<'_>,
    resume_id: Option<String>,
    image_paths: &[String],
    subagent_model: Option<&str>,
    origin: SessionOrigin,
    resident_prompt: Option<(u32, &str)>,
) -> Result<u32, String> {
    launch_agent_turn_with_harness(
        state,
        agent_id,
        model_spec,
        cwd,
        sid,
        prompt,
        approval,
        resume_id,
        image_paths,
        subagent_model,
        origin,
        resident_prompt,
        HarnessMode::NativeFirst,
        false,
        false,
    )
}

/// Managed turns hand images over exactly like Direct turns: the sanitized paths go to the
/// provider's native image input and are also listed in the prompt, so providers without image
/// input (Claude Code `-p`, the non-ACP Antigravity CLI) can still open the saved files.
struct TurnImageInputs {
    paths: Vec<String>,
    prompt: String,
    resident_prompt: Option<(u32, String)>,
}

impl TurnImageInputs {
    fn new(
        state: &DesktopAppState,
        cwd: &str,
        image_paths: &[String],
        prompt: &str,
        resident_prompt: Option<(u32, &str)>,
    ) -> Self {
        let repo_path = state.current_repo_path();
        let paths = attachments::sanitize_turn_image_paths(image_paths, &[cwd, repo_path.as_str()]);
        let section = attachments::image_prompt_section(&paths);
        Self {
            prompt: format!("{prompt}{section}"),
            resident_prompt: resident_prompt.map(|(pid, text)| (pid, format!("{text}{section}"))),
            paths,
        }
    }

    fn resident(&self) -> Option<(u32, &str)> {
        self.resident_prompt.as_ref().map(|(pid, text)| (*pid, text.as_str()))
    }
}

/// Approval for one agent turn. `mode` may be narrowed for the phase (`plan_only` for planners,
/// researchers and reviewers), while `unattended` says the whole run is full auto, so a
/// permission prompt from that read-only phase has no one to answer it.
#[derive(Clone, Copy)]
pub(crate) struct LaunchApproval<'a> {
    pub(crate) mode: &'a str,
    pub(crate) unattended: bool,
}

#[expect(clippy::too_many_arguments, reason = "既存オーケストレーター・ゴール共通起動関数")]
pub(crate) fn launch_agent_turn_with_harness(
    state: &DesktopAppState,
    agent_id: &str,
    model_spec: &str,
    cwd: &str,
    sid: &str,
    prompt: &str,
    approval: LaunchApproval<'_>,
    resume_id: Option<String>,
    image_paths: &[String],
    subagent_model: Option<&str>,
    origin: SessionOrigin,
    resident_prompt: Option<(u32, &str)>,
    harness_mode: HarnessMode,
    chiasma_mcp_only: bool,
    resident_codex: bool,
) -> Result<u32, String> {
    let LaunchApproval { mode: approval, unattended } = approval;
    let images = TurnImageInputs::new(state, cwd, image_paths, prompt, resident_prompt);
    let (image_paths, prompt, resident_prompt) =
        (images.paths.as_slice(), images.prompt.as_str(), images.resident());
    let kind = agent(agent_id);
    let binary = lock_or_recover(&state.toolchains)
        .iter()
        .find(|t| t.id == agent_id && t.available)
        .and_then(|t| t.binary_path.clone())
        .ok_or_else(|| "エージェントのCLIが利用できません".to_string())?;

    let normalized_model = normalize_model_spec(state, agent_id, model_spec);
    let bridge_port = state.bridge_port_number();
    let bridge_url = format!("http://127.0.0.1:{}", bridge_port);
    // 切り替えは次の起動から効く。起動のたびにその時点のアクティブなアカウントを解決する。
    let launch_account = state.resolve_launch_account(agent_id);
    // 前回と違うアカウントで再開できないなら、再開せず引き継ぎ文脈つきの新しいセッションで続ける。
    let (resume_id, recovered_prompt) = match resume_id {
        Some(id) if !state.resume_allowed(sid, agent_id, &launch_account, &id) => {
            let context = state.account_switch_recovery_context(sid);
            (None, Some(format!("{context}{prompt}")))
        }
        other => (other, None),
    };
    let prompt = recovered_prompt.as_deref().unwrap_or(prompt);
    let launched_resume_id = resume_id.clone();
    let extra_env = launch_account.env_with(vec![
        ("CHIASMA_SESSION_ID".to_string(), sid.to_string()),
        ("CHIASMA_PROJECT_ID".to_string(), state.active_project_id()),
        ("CHIASMA_WORKTREE_PATH".to_string(), cwd.to_string()),
        ("CHIASMA_BRIDGE_URL".to_string(), bridge_url),
        ("CHIASMA_BRIDGE_TOKEN".to_string(), state.auth_token.clone()),
        ("CHIASMA_PORT".to_string(), bridge_port.to_string()),
    ]);
    let repo_path = state.current_repo_path();
    let cwd_path = Path::new(cwd);
    if cwd_path.exists() {
        let cua_bin = state.cua_binary_path();
        let repo_mcp_existing = fs::read_to_string(Path::new(&repo_path).join(".mcp.json")).ok();
        let wt_mcp_existing = fs::read_to_string(cwd_path.join(".mcp.json")).ok();
        let existing_mcp = wt_mcp_existing.as_deref().or(repo_mcp_existing.as_deref());
        let (kanban_mcp_enabled, merged_mcp_json, chiasma_only_mcp_json) = {
            let reg = lock_or_recover(&state.tool_registry);
            (
                reg.is_enabled("kanban_mcp"),
                reg.build_merged_mcp_json(existing_mcp, &cua_bin),
                chiasma_mcp_only.then(|| reg.build_chiasma_only_mcp_json()),
            )
        };
        if kanban_mcp_enabled || harness_mode != HarnessMode::NativeFirst || chiasma_mcp_only {
            let chiasma_dir = cwd_path.join(".chiasma");
            if fs::create_dir_all(&chiasma_dir).is_ok() {
                if kanban_mcp_enabled || harness_mode != HarnessMode::NativeFirst {
                    let _ = atomic_write_string(&chiasma_dir.join("mcp.json"), &merged_mcp_json);
                }
                if let Some(only_json) = chiasma_only_mcp_json.as_deref() {
                    let _ = atomic_write_string(&chiasma_dir.join("chiasma-only-mcp.json"), only_json);
                }
            }
        }
    }
    let system_prompt = {
        let project_ctx = state.active_project_prompt_context();
        let profile = lock_or_recover(&state.harness_profile);
        agent_kanban_core::context_spine::HarnessCrossCompiler::build_provider_system_append_with_project(
            std::path::Path::new(&repo_path),
            &kind,
            harness_mode,
            &profile,
            sid,
            "",
            cwd,
            Some(&project_ctx),
        )
    };
    let append_system_prompt = Some(system_prompt.as_str());
    let opts = SessionLaunchOptions {
        resume_session_id: resume_id.as_deref(),
        model_variant: normalized_model.as_deref(),
        approval_mode: Some(approval),
        image_paths,
        harness_mode,
        append_system_prompt,
        subagent_model,
        chiasma_mcp_only,
    };

    let spawn_res = match kind {
        AgentKind::Codex => {
            if resident_codex && origin == SessionOrigin::Managed && approval == "plan_only" && chiasma_mcp_only {
                state.runner.run_codex_resident_turn_with_prompt(
                    sid,
                    &binary,
                    cwd,
                    prompt,
                    &opts,
                    origin,
                    resident_prompt,
                    &extra_env,
                )
            } else {
                let mut plan = CodexAdapter::build_launch_plan_with_options(cwd, prompt, &opts);
                plan.set_program(binary);
                state
                    .runner
                    .spawn_codex_launch_plan(sid, &plan, origin, &extra_env)
            }
        }
        AgentKind::ClaudeCode => {
            let mut command = ClaudeCodeAdapter.build_launch_command_with_launch_options(
                cwd,
                prompt,
                SessionMode::StructuredStream,
                &opts,
            );
            command.program = binary;
            state.runner.spawn_session_process_with_origin_and_env(
                sid, kind, &command, &[], false, origin, &extra_env,
            )
        }
        AgentKind::Antigravity | AgentKind::Custom(_) => {
            if !binary.ends_with("antigravity-ide")
                && !binary.ends_with(".py")
                && !binary.ends_with(".sh")
            {
                let (acp_model_id, acp_thought_level) =
                    acp::split_antigravity_model_and_thought(opts.model_variant);
                let launch_cmd = acp::build_agy_acp_launch_command_with_mcp_scope(
                    &binary,
                    cwd,
                    harness_mode,
                    image_paths,
                    chiasma_mcp_only,
                );
                let cua_bin = state.cua_binary_path();
                let mut mcp_servers = if let Ok(exe_path) = std::env::current_exe() {
                    let exe_str = exe_path.to_string_lossy().to_string();
                    lock_or_recover(&state.tool_registry)
                        .build_acp_mcp_servers(&cua_bin, &exe_str, &extra_env)
                } else {
                    Vec::new()
                };
                if chiasma_mcp_only {
                    mcp_servers.retain(|srv| srv.name == "chiasma-mcp");
                }
                let acp_cfg = AcpPromptConfig {
                    cwd: cwd.to_string(),
                    prompt: prompt.to_string(),
                    image_paths: image_paths.to_vec(),
                    model_id: acp_model_id,
                    thought_level: acp_thought_level,
                    approval_mode: Some(approval.to_string()),
                    system_prompt_append: append_system_prompt.map(str::to_string),
                    mcp_servers,
                    resume_session_id: resume_id,
                    resume_recovery_prompt: None,
                    harness_mode,
                    unattended,
                };
                state
                    .runner
                    .run_acp_turn_with_resident_prompt(sid, &launch_cmd, &acp_cfg, origin, resident_prompt)
                    .map(|(pid, _, _)| pid)
            } else {
                let mut command = AntigravityAdapter.build_launch_command_with_launch_options(
                    cwd,
                    prompt,
                    SessionMode::StructuredStream,
                    &opts,
                );
                command.program = binary;
                state.runner.spawn_session_process_with_origin_and_env(
                    sid, kind, &command, &[], false, origin, &extra_env,
                )
            }
        }
    };
    if spawn_res.is_ok() {
        state.commit_launch_account(sid, agent_id, &launch_account, launched_resume_id.as_deref());
        state.register_session_project_origin(sid, cwd);
    }
    spawn_res
}

fn launch(
    state: &DesktopAppState,
    goal: &Goal,
    sid: &str,
    prompt: &str,
    review: bool,
) -> Result<u32, String> {
    let approval = if review {
        "plan_only"
    } else if goal.approval.trim().is_empty() {
        "ask_permission"
    } else {
        goal.approval.as_str()
    };

    let resume_id = if review {
        None
    } else {
        state
            .runner
            .snapshot(&goal.session_id)
            .and_then(|s| s.external_session_id)
            .filter(|id| !id.is_empty())
            .or_else(|| {
                if goal.worker_thread_id.is_empty() {
                    None
                } else {
                    Some(goal.worker_thread_id.clone())
                }
            })
    };

    let child = state.resolve_subagent(&goal.subagent, &goal.agent);
    let native_model = native_model(state, &goal.agent, &child.agent, &child.model);
    // 条件づくり・条件確認は 900 秒で打ち切られるため、24 時間動く persistent は渡さない。
    let model_spec = if review {
        agent_kanban_core::runner::bound_model_spec_for_short_turn(&goal.model, false)
    } else {
        goal.model.clone()
    };
    launch_agent_turn_with_harness(
        state,
        &goal.agent,
        &model_spec,
        &goal.cwd,
        sid,
        prompt,
        LaunchApproval {
            mode: approval,
            unattended: acp::is_unattended_approval(&goal.approval),
        },
        resume_id,
        &goal.image_paths,
        native_model.as_deref(),
        SessionOrigin::Managed,
        None,
        goal.harness_mode,
        review,
        false,
    )
}

pub(crate) fn result_json(snapshot: &SessionStreamSnapshot, required_key: &str) -> Result<J, String> {
    if snapshot.status != SessionStatus::Completed {
        return Err(
            "AIの条件確認が正常に完了しませんでした。CLIの接続・認証を確認してください".into(),
        );
    }
    let messages = extract_assistant_texts(snapshot);
    result_from_messages(messages.iter().rev().map(String::as_str), required_key)
}

pub(crate) fn result_from_messages<'a>(
    latest_first: impl Iterator<Item = &'a str>,
    required_key: &str,
) -> Result<J, String> {
    let matches_required = |json: &J| -> bool {
        json.get(required_key).is_some()
            || (required_key == "subtasks" && json.get("mode").and_then(J::as_str).is_some())
    };
    for value in latest_first {
        let mut search_end = value.len();
        while let Some(end) = value[..search_end].rfind("```") {
            let before_end = &value[..end];
            let Some(start_fence) = before_end.rfind("```json") else {
                break;
            };
            let block = before_end[start_fence + "```json".len()..].trim();
            if let Ok(json) = J::parse(block) {
                if matches_required(&json) {
                    return Ok(json);
                }
            }
            search_end = start_fence;
        }
        for (start, _) in value.match_indices('{').rev() {
            if let Ok(json) = J::parse_prefix(&value[start..]) {
                if matches_required(&json) {
                    return Ok(json);
                }
            }
        }
    }
    Err("AIから条件チェックの結果を取得できませんでした".into())
}

fn plan(goal: &mut Goal, value: &J) -> Result<(), String> {
    let items = value
        .get("criteria")
        .and_then(J::as_array)
        .ok_or("条件チェックリストがありません")?;
    if items.is_empty() || items.len() > 40 {
        return Err("達成条件は1〜40件に整理してください".into());
    }
    let mut criteria = vec![];
    for (i, item) in items.iter().enumerate() {
        if text(item, "text").trim().is_empty() || text(item, "verification").trim().is_empty() {
            return Err("達成条件と確認方法が不足しています".into());
        }
        criteria.push(Criterion {
            id: format!("criterion-{}", i + 1),
            text: text(item, "text").into(),
            verification: text(item, "verification").into(),
            check_command: text(item, "check_command").trim().into(),
            status: "pending".into(),
            evidence: String::new(),
        });
    }
    goal.criteria = criteria;
    goal.status = "ready_work".into();
    goal.errors = 0;
    Ok(())
}

fn review(goal: &mut Goal, value: &J, worker_live: bool) -> Result<(), String> {
    let items = value
        .get("criteria")
        .and_then(J::as_array)
        .ok_or("条件ごとの判定がありません")?;
    if items.len() != goal.criteria.len() {
        return Err("全ての条件について確認できていません".into());
    }
    let mut checked = BTreeMap::new();
    for item in items {
        let id = text(item, "id");
        let status = text(item, "status");
        let evidence = text(item, "evidence");
        if !goal.criteria.iter().any(|c| c.id == id)
            || checked.contains_key(id)
            || !matches!(status, "passed" | "pending" | "uncertain")
            || evidence.trim().is_empty()
        {
            return Err("条件の判定または根拠が不正です".into());
        }
        checked.insert(id.to_string(), (status.to_string(), evidence.to_string()));
    }
    let old = goal
        .criteria
        .iter()
        .map(Criterion::json)
        .collect::<Vec<_>>();
    for criterion in &mut goal.criteria {
        let Some((mut status, mut evidence)) = checked.remove(&criterion.id) else {
            return Err("未評価の完了条件が含まれています".into());
        };
        if let Some(cmd_err) = goal.last_check_failures.get(&criterion.id) {
            if status == "passed" {
                status = "pending".into();
            }
            if !evidence.contains("[決定論チェック失敗]") {
                evidence = format!("{evidence}\n[決定論チェック失敗] {cmd_err}");
            }
        }
        criterion.status = status;
        criterion.evidence = evidence;
    }
    goal.last_check_failures.clear();
    goal.stalled = if old
        == goal
            .criteria
            .iter()
            .map(Criterion::json)
            .collect::<Vec<_>>()
    {
        goal.stalled + 1
    } else {
        0
    };
    goal.question = text(value, "question").into();
    goal.next_action = text(value, "next_action").into();
    goal.last_check = now();
    goal.next_check = now() + goal.interval;
    goal.errors = 0;
    goal.last_error.clear();
    if goal.criteria.iter().any(|c| c.status == "uncertain") && goal.question.is_empty() {
        goal.question =
            "条件の達成を判断しきれません。必要な確認方法や期待する状態を教えてください。".into();
    }
    if goal.stalled >= 3 && !worker_live && goal.question.is_empty() {
        goal.question =
            "同じ条件が未達のままです。進め方や条件の見直しについて判断をお願いします。".into();
    }
    goal.status = if !goal.question.is_empty() {
        "needs_input"
    } else if goal.criteria.iter().all(|c| c.status == "passed") {
        if worker_live {
            "finishing"
        } else {
            "complete"
        }
    } else if worker_live {
        "working"
    } else {
        "ready_work"
    }
    .into();
    if goal.status == "ready_work" && goal.next_action.trim().is_empty() {
        return Err("未達条件に対する次の作業がありません".into());
    }
    if goal.status == "ready_work"
        && goal.stalled >= 2
        && !goal.next_action.contains("[反復失敗ガード:")
    {
        goal.next_action = format!(
            "[反復失敗ガード: 直前ラウンドと同じ未達状態が続いています。別アプローチまたは根本原因の検証に切り替えてください]\n{}",
            goal.next_action
        );
    }
    Ok(())
}

fn read_pipe_capped<R: std::io::Read>(mut reader: R, cap: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < cap {
                    let take = n.min(cap - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
        }
    }
    buf
}

fn run_criterion_check_commands(
    cwd: &str,
    criteria: &[Criterion],
) -> (String, BTreeMap<String, String>) {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const PIPE_CAPTURE_CAP: usize = 2 * 1024 * 1024;
    let mut lines = Vec::new();
    let mut failures = BTreeMap::new();
    for c in criteria {
        let cmd = c.check_command.trim();
        if cmd.is_empty() {
            continue;
        }
        let mut command = Command::new("sh");
        command
            .args(["-lc", cmd])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        agent_kanban_core::worktree::WorktreeManager::apply_isolated_cargo_target_dir(
            &mut command,
            Path::new(cwd),
        );
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = match command.spawn() {
            Ok(ch) => ch,
            Err(err) => {
                let msg = format!("コマンド起動失敗 ({cmd}): {err}");
                failures.insert(c.id.clone(), msg.clone());
                lines.push(format!("- {} `{}`: {}", c.id, cmd, msg));
                continue;
            }
        };
        let stdout_handle = child
            .stdout
            .take()
            .map(|out| std::thread::spawn(move || read_pipe_capped(out, PIPE_CAPTURE_CAP)));
        let stderr_handle = child
            .stderr
            .take()
            .map(|err| std::thread::spawn(move || read_pipe_capped(err, PIPE_CAPTURE_CAP)));

        let started = Instant::now();
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) => {
                    if started.elapsed() >= Duration::from_secs(15) {
                        crate::kill_child_process_group(&mut child);
                        let _ = child.wait();
                        timed_out = true;
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    crate::kill_child_process_group(&mut child);
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let stdout_buf = stdout_handle.and_then(|h| h.join().ok()).unwrap_or_default();
        let stderr_buf = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
        let stdout_str = String::from_utf8_lossy(&stdout_buf);
        let stderr_str = String::from_utf8_lossy(&stderr_buf);
        let combined = match (stdout_str.is_empty(), stderr_str.is_empty()) {
            (true, true) => String::new(),
            (false, true) => stdout_str.into_owned(),
            (true, false) => stderr_str.into_owned(),
            (false, false) => format!("{}\n{}", stdout_str, stderr_str),
        };
        let bounded = agent_kanban_core::tail_utf8_bytes(combined.trim(), 800);
        if timed_out {
            let msg = format!("タイムアウト(15秒超過): `{cmd}`\n{bounded}");
            failures.insert(c.id.clone(), msg);
            lines.push(format!("- {} `{}`: タイムアウト(15s) {}", c.id, cmd, bounded));
        } else if let Some(st) = status {
            if st.success() {
                lines.push(format!("- {} `{}`: 成功 (exit 0) {}", c.id, cmd, bounded));
            } else {
                let code = st.code().map_or("signal".to_string(), |c| c.to_string());
                let msg = format!("終了コード {code}: {bounded}");
                failures.insert(c.id.clone(), msg);
                lines.push(format!("- {} `{}`: 失敗 (exit {}) {}", c.id, cmd, code, bounded));
            }
        } else {
            let msg = format!("コマンド実行ステータス取得失敗: `{cmd}`");
            failures.insert(c.id.clone(), msg.clone());
            lines.push(format!("- {} `{}`: {}", c.id, cmd, msg));
        }
    }
    if lines.is_empty() {
        (String::new(), failures)
    } else {
        (format!("[決定論チェック結果]\n{}", lines.join("\n")), failures)
    }
}

#[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
fn advance_or_plan(
    state: &DesktopAppState,
    goal: &mut Goal,
    orphan_alive: bool,
) -> Result<Option<PendingGoalLaunch>, String> {
    let worker = state.runner.snapshot(&goal.session_id);
    if let Some(ext_id) = worker
        .as_ref()
        .and_then(|s| s.external_session_id.as_ref())
        .filter(|id| !id.is_empty())
    {
        if goal.worker_thread_id != *ext_id {
            goal.worker_thread_id = ext_id.clone();
        }
    }
    let worker_live = worker.as_ref().map(live).unwrap_or(false);
    if let Some(snapshot) = worker.as_ref().filter(|s| !live(s) && s.origin == SessionOrigin::Managed
        && s.pid.map(u64::from) == Some(goal.worker_pid)) {
        if let Some(activity) = goal.activity.iter_mut().rev().find(|a| a.is_worker() && a.is_live()) {
            activity.capture(Some(snapshot), SessionOrigin::Managed);
        }
    }
    if let Some(failure) = worker
        .as_ref()
        .filter(|snapshot| snapshot.pid.map(u64::from) == Some(goal.worker_pid))
        .filter(|_| matches!(goal.status.as_str(), "working" | "approval_wait" | "reviewing"))
        .and_then(worker_failure)
    {
        let prefix: String = failure.trim().chars().take(120).collect();
        if !prefix.is_empty() && goal.last_worker_failure_prefix == prefix {
            goal.consecutive_worker_failures = goal.consecutive_worker_failures.saturating_add(1);
        } else {
            goal.last_worker_failure_prefix = prefix;
            goal.consecutive_worker_failures = 1;
        }
        state.record_model_cooldown_for_session(&goal.session_id, &goal.agent, &goal.model, failure, "");
        let classified = agent_kanban_core::context_spine::RateLimitClassifier::classify_failure(
            failure,
            "",
            crate::now_epoch_secs(),
        );
        let is_limit = matches!(
            classified,
            agent_kanban_core::context_spine::ClassifiedFailure::QuotaExhausted { .. }
                | agent_kanban_core::context_spine::ClassifiedFailure::RateLimited { .. }
                | agent_kanban_core::context_spine::ClassifiedFailure::Overloaded
        );
        if is_limit && goal.limit_policy == "wait_for_reset" {
            let reset_epoch = match classified {
                agent_kanban_core::context_spine::ClassifiedFailure::QuotaExhausted {
                    resets_at_epoch: Some(ts),
                    ..
                }
                | agent_kanban_core::context_spine::ClassifiedFailure::RateLimited {
                    resets_at_epoch: Some(ts),
                } => ts,
                _ => now() + 60,
            };
            goal.worker_pid = 0;
            goal.worker_failure.clear();
            goal.errors = 0;
            goal.last_error = failure.into();
            goal.next_check = reset_epoch;
            goal.status = "ready_work".into();
            return Ok(None);
        }
        if (is_limit || goal.consecutive_worker_failures >= 2)
            && goal.limit_policy == "auto_failover"
        {
            let fallback = state.get_toolchains().into_iter().find(|t| {
                t.available
                    && matches!(t.id.as_str(), "claude_code" | "codex" | "antigravity")
                    && t.id != goal.agent
                    && state.is_model_in_cooldown(&t.id, "").is_none()
            });
            if let Some(fb) = fallback {
                goal.agent = fb.id;
                goal.model.clear();
                goal.worker_thread_id.clear();
                goal.worker_pid = 0;
                goal.worker_failure.clear();
                goal.errors = 0;
                goal.last_error = format!("Auto-failover from cooldown/thrash: {}", failure);
                goal.next_check = now();
                goal.status = if goal.criteria.is_empty() {
                    "planning"
                } else {
                    "ready_check"
                }
                .into();
                return Ok(None);
            }
        }
        goal.worker_failure = failure.into();
        goal.worker_pid = 0;
    } else if !worker_live && worker.is_some() && goal.worker_pid > 0 {
        goal.last_worker_failure_prefix.clear();
        goal.consecutive_worker_failures = 0;
    }
    if !worker_live && worker.is_some() && goal.worker_pid > 0 {
        goal.worker_pid = 0;
    }
    if worker.is_none() && orphan_alive {
        goal.status = "needs_input".into();
        goal.question = "再起動前の作業プロセスがまだ動いています。重複実行を避けるため、終了を確認してから再開してください。".into();
        return Ok(None);
    }
    if worker
        .as_ref()
        .map(|s| s.status == SessionStatus::AwaitingApproval)
        .unwrap_or(false)
    {
        if goal.status == "working" {
            goal.status = "approval_wait".into();
        }
        return Ok(None);
    }
    if goal.status == "approval_wait" {
        goal.status = if worker_live {
            "working"
        } else {
            "ready_check"
        }
        .into();
    }
    if goal.status == "finishing" {
        if worker_live {
            let _ = state.stop_session(&goal.session_id);
        }
        goal.status = "complete".into();
        return Ok(None);
    }
    if matches!(goal.status.as_str(), "reviewing" | "planning_review") {
        if let Some(snapshot) = state.runner.snapshot(&goal.reviewer()) {
            if live(&snapshot) {
                if goal.review_started_at == 0
                    || now().saturating_sub(goal.review_started_at) >= 900
                {
                    let _ = state.runner.kill_session(&goal.reviewer());
                    return Err("条件の確認プロセスが応答しないため、再試行します".into());
                }
                return Ok(None);
            }
            // This snapshot can finish between tick's activity poll and the phase transition.
            if let Some(activity) = goal.activity.last_mut().filter(|a| !a.is_worker() && a.is_live()) {
                activity.capture(Some(&snapshot), SessionOrigin::Managed);
            }
            if goal.review_revision != goal.revision {
                goal.status = "ready_check".into();
                return Ok(None);
            }
            if !worker_live
                && goal.review_kind == "check"
                && goal.reviewed_worker_evidence.is_some_and(|evidence| {
                    !goal.worker_failure.is_empty()
                        || worker.as_ref().and_then(worker_evidence) != Some(evidence)
                })
            {
                // The reviewer started before the worker's final report or failure was available.
                goal.status = "ready_check".into();
                return Ok(None);
            }
            let result = result_json(&snapshot, "criteria")?;
            if goal.review_kind == "plan" {
                plan(goal, &result)?;
            } else {
                review(goal, &result, worker_live)?;
                if goal.status == "finishing" {
                    let _ = state.stop_session(&goal.session_id);
                    goal.status = "complete".into();
                }
                if goal.status == "ready_work" && !goal.worker_failure.is_empty() {
                    goal.status = "needs_input".into();
                    goal.question = format!(
                        "作業プロセスが失敗し、達成できていない条件があります。続行方法を入力してください。\n{}",
                        goal.worker_failure
                    );
                }
            }
            return Ok(None);
        }
        // A daemon restart loses pipes, so recheck evidence before any new writes.
        goal.status = if goal.criteria.is_empty() {
            "planning"
        } else {
            "ready_check"
        }
        .into();
    }
    if goal.status == "working" && !worker_live {
        goal.worker_pid = 0;
        goal.status = "ready_check".into();
    }
    if goal.status == "retrying" {
        if now() < goal.next_check {
            return Ok(None);
        }
        goal.status = if goal.criteria.is_empty() {
            "planning"
        } else {
            "ready_check"
        }
        .into();
    }
    if goal.status == "working" && now() < goal.next_check {
        return Ok(None);
    }
    if matches!(goal.status.as_str(), "planning" | "ready_check" | "working") {
        if state
            .runner
            .snapshot(&goal.reviewer())
            .as_ref()
            .map(live)
            .unwrap_or(false)
        {
            if goal.review_started_at == 0
                || now().saturating_sub(goal.review_started_at) >= 900
            {
                let _ = state.runner.kill_session(&goal.reviewer());
                return Err("条件の確認プロセスが応答しないため、再試行します".into());
            }
            return Ok(None);
        }
        let planning = goal.criteria.is_empty();
        let evidence = worker
            .as_ref()
            .filter(|snapshot| !planning && live(snapshot))
            .and_then(worker_evidence);
        if goal.status == "working"
            && evidence.is_some()
            && goal.reviewed_worker_evidence == evidence
        {
            goal.next_check = now() + goal.interval;
            return Ok(None);
        }
        let prompt = if planning {
            let answer = if goal.answer.is_empty() {
                String::new()
            } else {
                format!("\nユーザー補足:{}", goal.answer)
            };
            format!(
                "ユーザーの指示を、完了を客観的に判定できる条件チェックリストへ整理してください（関連項目は統合して1〜12件程度、最大20件以内）。要求の省略や勝手な追加をしないでください。変更はせずJSONだけを返してください。形式: {{\"criteria\":[{{\"text\":\"達成条件\",\"verification\":\"確認方法\",\"check_command\":\"任意の検証コマンド(例: cargo test)、不要なら空文字\"}}]}}\n指示:\n{}{}",
                goal.objective,
                answer
            )
        } else {
            let mut logs = worker.as_ref().map(worker_report).unwrap_or_default();
            if !goal.worker_failure.is_empty() {
                logs = format!("作業エラー: {}\n{logs}", goal.worker_failure);
            }
            format!(
                "達成条件を独立に確認してください。ファイル・テスト結果・実画面等の根拠を調べ、作業者の完了宣言だけで達成にしないでください。変更はしないでください。未達なら具体的な次の作業を指定してください。困難、曖昧、根拠不足の場合だけユーザーへの質問を返してください。必ず全ての条件IDを1度ずつ含むJSONのみ返してください。形式: {{\"criteria\":[{{\"id\":\"criterion-1\",\"status\":\"passed|pending|uncertain\",\"evidence\":\"確認した具体的根拠\"}}],\"next_action\":\"未達を解消する作業\",\"question\":\"判断が必要な場合のみ質問、それ以外は空文字\"}}\n目的:{}\n条件:{}\nユーザー補足:{}\n直近の作業記録:{}",
                goal.objective,
                J::Array(goal.criteria.iter().map(Criterion::json).collect()).to_json_string(),
                goal.answer,
                logs
            )
        };
        return Ok(Some(PendingGoalLaunch {
            goal_id: goal.id.clone(),
            expected_status: goal.status.clone(),
            goal_snapshot: goal.clone(),
            sid: goal.reviewer(),
            prompt,
            review: true,
            kind: GoalLaunchKind::Review { planning, evidence },
        }));
    }
    if goal.status == "ready_work" {
        if worker_live {
            return Ok(None);
        }
        if (goal.stalled >= 2 || goal.consecutive_worker_failures >= 2)
            && goal.limit_policy == "auto_failover"
        {
            if let Some(fb) = state.get_toolchains().into_iter().find(|t| {
                t.available
                    && matches!(t.id.as_str(), "claude_code" | "codex" | "antigravity")
                    && t.id != goal.agent
                    && state.is_model_in_cooldown(&t.id, "").is_none()
            }) {
                goal.agent = fb.id;
                goal.model.clear();
                goal.worker_thread_id.clear();
            }
        }
        let guard_prefix = if goal.stalled >= 2 || goal.consecutive_worker_failures >= 2 {
            "[反復失敗ガード: 直前ラウンドと同じ未達状態が続いています。別アプローチまたは根本原因の検証に切り替えてください]\n"
        } else {
            ""
        };
        let prompt = format!(
            "{}次のゴールを満たすまで改善を続けてください。要求を勝手に緩めず、未達条件の作業・実際の検証を行ってください。ユーザーが条件を編集した場合は現在のチェックリストを優先してください。困難または判断不能の場合だけ質問してください。検証結果を .chiasma/goal-evidence.md に記録し、最終応答でも根拠を報告してください。\n目的:{}\nチェックリスト:{}\n次の作業:{}\nユーザー補足:{}\n{}",
            guard_prefix,
            goal.objective,
            J::Array(goal.criteria.iter().map(Criterion::for_worker).collect()).to_json_string(),
            goal.next_action,
            goal.answer,
            goal.instructions
        );
        return Ok(Some(PendingGoalLaunch {
            goal_id: goal.id.clone(),
            expected_status: goal.status.clone(),
            goal_snapshot: goal.clone(),
            sid: goal.session_id.clone(),
            prompt,
            review: false,
            kind: GoalLaunchKind::Worker,
        }));
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) fn check_report_overlap(reprinted: &str, corrected: &str) {
    let repeated = "成果物 artifacts/auth-check.txt。検証 cargo test auth は成功。";
    let prior = "成果物 artifacts/compat.json。検証は2件成功。失敗理由: 旧APIがタイムアウト。";
    let correction = "訂正: 検証は1件成功。旧APIの互換性は未確認。";
    assert_eq!(reprinted.matches(repeated).count(), 1, "{reprinted}");
    assert!(reprinted.contains(&format!("実装完了。\n\n{repeated}\n\n次の担当へ引き継ぐ。")));
    assert!(corrected.contains(&format!("{prior}\n{correction}")), "{corrected}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_kanban_core::adapters::AgentLaunchCommand;
    use std::{
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
        thread,
        time::Duration,
    };

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn goal_runs_in_the_project_folder_when_it_is_not_a_git_repository() {
        for mode in [None, Some("isolated_worktree")] {
            let (root, state) = fixture_with_git(false);
            let mut items = vec![
                ("session_id", s("plain-folder")),
                ("title", s("goal")),
                ("prompt", s("条件")),
                ("agent", s("codex")),
                ("base_branch", s("main")),
            ];
            if let Some(mode) = mode {
                items.push(("worktree_mode", s(mode)));
            }
            let created = state.goals.create(&state, &obj(items)).unwrap();
            assert_eq!(
                fs::canonicalize(text(&created, "worktree_path")).unwrap(),
                fs::canonicalize(&root).unwrap()
            );
            assert!(!root.join(".worktrees").exists());
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn goal_retries_are_idempotent_and_updates_preserve_the_existing_worktree() {
        let (root, state) = fixture();
        let manager = state.current_worktree_mgr();
        let location = manager
            .ensure_worktree(&manager.compute_worktree_spec(
                "existing-location",
                "existing",
                "main",
            ))
            .unwrap();
        let request = obj(vec![
            ("session_id", s("existing-session")),
            ("title", s("goal")),
            ("prompt", s("最初の条件")),
            ("agent", s("codex")),
            ("base_branch", s("main")),
            ("worktree_path", s(&location.path)),
            ("request_id", s("request-1")),
        ]);
        let first = state.goals.create(&state, &request).unwrap();
        assert_eq!(
            fs::canonicalize(text(&first, "worktree_path")).unwrap(),
            fs::canonicalize(&location.path).unwrap()
        );
        assert_eq!(state.goals.create(&state, &request).unwrap(), first);
        let update = obj(vec![
            ("session_id", s("existing-session")),
            ("title", s("goal")),
            ("prompt", s("追加の条件")),
            ("agent", s("codex")),
            ("request_id", s("request-2")),
            ("update_existing", J::Bool(true)),
        ]);
        let extended = state.goals.create(&state, &update).unwrap();
        assert!(text(&extended, "objective").contains("最初の条件"));
        assert!(text(&extended, "objective").contains("追加の条件"));
        assert_eq!(
            fs::canonicalize(text(&extended, "worktree_path")).unwrap(),
            fs::canonicalize(&location.path).unwrap()
        );
        assert_eq!(state.goals.create(&state, &update).unwrap(), extended);
        assert_eq!(lock_or_recover(&state.goals.inner).records.len(), 1);
        assert_eq!(manager.list_worktrees().len(), 2);
        let restored = GoalStore::new(root.to_str().unwrap());
        assert_eq!(
            lock_or_recover(&restored.inner).records[0].last_request_id,
            "request-2"
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn fixture() -> (PathBuf, DesktopAppState) {
        fixture_with_git(true)
    }

    fn fixture_with_git(init_git: bool) -> (PathBuf, DesktopAppState) {
        use std::os::unix::fs::PermissionsExt;
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "chiasma-test-goal-{}-{}-{}",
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
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let script = root.join("peer.py");
        fs::write(
            &script,
            r##"#!/usr/bin/env python3
import json, sys, pathlib
args = sys.argv[1:]
with pathlib.Path(".goal-launches.jsonl").open("a") as f:
    f.write(json.dumps(args[:-1]) + "\n")
readonly = ("-s" in args and "read-only" in args)
prompt = args[-1] if args else ""
count = pathlib.Path(".qa-round")
emit = lambda v: print(json.dumps(v, ensure_ascii=False), flush=True)
progress = "成果物 artifacts/auth-check.txt。検証 cargo test auth は成功。"
prior = "成果物 artifacts/compat.json。検証は2件成功。失敗理由: 旧APIがタイムアウト。"
duplicate = f"実装完了。\n\n{progress}\n\n次の担当へ引き継ぐ。"
correction = "訂正: 検証は1件成功。旧APIの互換性は未確認。"
def worker_messages(previous, final):
    for item_id, text in [("progress", previous), ("final", final)]:
        emit({"type": "item.completed", "item": {"id": item_id, "type": "agent_message", "text": text}})
emit({"type": "thread.started", "thread_id": "review-thread" if readonly else "worker-thread"})
if "条件チェックリストへ整理" in prompt:
    assert readonly
    answer = {"criteria": [
        {"text": "実装がある", "verification": "成果物を読む"},
        {"text": "検証が通る", "verification": "検証結果を確認"},
    ]}
elif "達成条件を独立に確認" in prompt:
    assert readonly
    passed = count.exists() and int(count.read_text()) >= 2
    answer = {
        "criteria": [
            {"id": "criterion-1", "status": "passed", "evidence": "成果物を確認した"},
            {"id": "criterion-2", "status": "passed" if passed else "pending", "evidence": "検証成功" if passed else "検証が未完了"},
        ],
        "next_action": "" if passed else "検証を実施する",
        "question": "",
    }
else:
    assert not readonly
    if pathlib.Path(".goal-fail-worker").exists():
        def reply_item(id, text):
            emit({"type": "item.completed", "item": {"id": id, "type": "agent_message", "text": text}})
        old = "調査中の経過" * 500
        report = "src/auth.rs に途中成果を保存。テストは未検証。"
        reply_item("progress", old)
        emit({"type": "item.completed", "item": {
            "id": "command", "type": "command_execution", "command": "fixture",
            "aggregated_output": "tool-output-only" * 1000, "exit_code": 1, "status": "failed"
        }})
        reply_item("final", report)
        with pathlib.Path(".goal-calls.jsonl").open("a") as f:
            f.write(json.dumps({"prompt": prompt, "reply": old + report}) + "\n")
        emit({"type": "turn.failed", "error": {"message": "fixture: authentication expired"}})
        sys.exit(1)
    count.write_text(str((int(count.read_text()) if count.exists() else 0) + 1))
    if pathlib.Path(".report-overlap").exists():
        previous, final = (progress, duplicate) if count.read_text() == "1" else (prior, correction)
        with pathlib.Path(".goal-calls.jsonl").open("a") as f:
            f.write(json.dumps({"prompt": prompt, "reply": previous + final}) + "\n")
        worker_messages(previous, final)
        sys.exit(0)
    answer = {"work": "implemented"}
reply = json.dumps(answer, ensure_ascii=False)
with pathlib.Path(".goal-calls.jsonl").open("a") as f:
    f.write(json.dumps({"prompt": prompt, "reply": reply}) + "\n")
emit({"type": "item.completed", "item": {"id": "answer", "type": "agent_message", "text": reply}})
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

    fn create(state: &DesktopAppState) -> Goal {
        let body = J::parse(
            r#"{"session_id":"qa-goal","title":"改善を続ける","prompt":"実装して検証が通るまで続ける","agent":"codex","model_spec":"default@high","approval_mode":"full_auto","base_branch":"main"}"#,
        )
        .unwrap();
        Goal::read(&state.goals.create(state, &body).unwrap()).unwrap()
    }

    fn pump(state: &DesktopAppState, predicate: impl Fn(&Goal) -> bool) -> Goal {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            state.goals.tick(state);
            let goal = lock_or_recover(&state.goals.inner).records[0].clone();
            if predicate(&goal) {
                return goal;
            }
            assert_ne!(goal.status, "needs_input", "{}", goal.question);
            assert!(
                std::time::Instant::now() < deadline,
                "goal did not reach expected state within 10s: {:?}",
                goal
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn recorded_calls(goal: &Goal) -> Vec<J> {
        fs::read_to_string(Path::new(&goal.cwd).join(".goal-calls.jsonl"))
            .unwrap()
            .lines()
            .map(|line| J::parse(line).unwrap())
            .collect()
    }

    #[test]
    fn report_overlap_requires_paragraph_boundaries() {
        let previous = "成果物: auth.rs\n検証: 成功";
        for final_report in [
            previous.to_string(),
            format!("{previous}\n\n追記"),
            format!("追記\n\n{previous}"),
            format!("追記\r\n \t\r\n{previous} \r\n\r\n追記"),
        ] {
            assert!(
                contains_report_paragraphs(&final_report, previous),
                "{final_report}"
            );
        }
        for final_report in [
            format!("途中報告\n{previous}\n\n追記"),
            format!("追記\n\n{previous}したか未確認"),
            format!("追記\n\n{previous}\n訂正: 未実施"),
            "追記\n\n成果物: auth.rs\n\n訂正: 未実施".to_string(),
        ] {
            assert!(
                !contains_report_paragraphs(&final_report, previous),
                "{final_report}"
            );
        }
        assert!(contains_report_paragraphs(
            "追記\n\n第一段落\n\n第二段落\n\n完了",
            "第一段落\n\n第二段落",
        ));
    }

    #[test]
    fn report_overlap_goal_review() {
        let (root, state) = fixture();
        let goal = create(&state);
        fs::write(Path::new(&goal.cwd).join(".report-overlap"), "").unwrap();
        let done = pump(&state, |goal| goal.status == "complete");
        assert_eq!(done.rounds, 2);
        assert!(done
            .criteria
            .iter()
            .all(|criterion| criterion.status == "passed" && !criterion.evidence.is_empty()));
        state.goals.tick(&state);
        let calls = recorded_calls(&done);
        assert_eq!(calls.len(), 5);
        let prompts: Vec<_> = calls.iter().map(|call| text(call, "prompt")).collect();
        crate::goals::check_report_overlap(prompts[2], prompts[4]);
        let prompt_sizes: Vec<_> = prompts.iter().map(|prompt| prompt.len()).collect();
        eprintln!(
            "Goal report_overlap: {} calls, input {prompt_sizes:?}, total {}",
            calls.len(),
            prompt_sizes.iter().sum::<usize>()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn goal_applies_explicit_child_settings_to_each_turn() {
        let (root, state) = fixture();
        state.save_workspace_state_json(
            r#"{"quickSessions":[],"uiSessionState":{"executionConfig":{"subagent":{"agent":"codex","modelId":"gpt-6-sol","effort":"medium"}}}}"#,
        ).unwrap();
        let request = J::parse(
            r#"{"session_id":"qa-goal","title":"Goal","prompt":"Work and verify","agent":"codex","model_spec":"gpt-6-astra@high","approval_mode":"full_auto","base_branch":"main","subagent_agent":"codex","subagent_model":"gpt-6-luna@low"}"#,
        ).unwrap();
        state.goals.create(&state, &request).unwrap();
        let done = pump(&state, |goal| goal.status == "complete");
        let log = fs::read_to_string(Path::new(&done.cwd).join(".goal-launches.jsonl")).unwrap();
        assert_eq!(log.lines().count(), 5);
        for line in log.lines() {
            let args = J::parse(line).unwrap();
            let args = args.as_array().unwrap();
            assert!(args
                .windows(2)
                .any(|pair| pair[0].as_str() == Some("-m")
                    && pair[1].as_str() == Some("gpt-6-astra")));
            for option in [
                r#"model_reasoning_effort="high""#,
                r#"agents.default_subagent_model="gpt-6-luna""#,
                r#"agents.default_subagent_reasoning_effort="low""#,
            ] {
                assert!(
                    args.iter().any(|arg| arg.as_str() == Some(option)),
                    "{line}"
                );
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn goal_bounds_persistent_effort_for_reviewer_only() {
        let (root, state) = fixture();
        let request = J::parse(
            r#"{"session_id":"qa-goal","title":"Goal","prompt":"Work and verify","agent":"codex","model_spec":"gpt-6.3-astra@persistent","base_branch":"main"}"#,
        ).unwrap();
        state.goals.create(&state, &request).unwrap();
        let done = pump(&state, |goal| goal.status == "complete");
        let log = fs::read_to_string(Path::new(&done.cwd).join(".goal-launches.jsonl")).unwrap();
        let (mut reviewers, mut workers) = (0, 0);
        for line in log.lines() {
            let args = J::parse(line).unwrap();
            let args = args.as_array().unwrap();
            let readonly = args.iter().any(|arg| arg.as_str() == Some("read-only"));
            let expected = if readonly {
                reviewers += 1;
                r#"model_reasoning_effort="xhigh""#
            } else {
                workers += 1;
                r#"model_reasoning_effort="persistent""#
            };
            assert!(args.iter().any(|arg| arg.as_str() == Some(expected)), "{line}");
        }
        assert!(reviewers > 0 && workers > 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn goal_plans_rechecks_continues_and_recovers_from_restart() {
        let (root, state) = fixture();
        create(&state);
        let first = pump(&state, |g| g.rounds == 1 && g.status == "ready_work");
        assert_eq!(first.criteria.len(), 2);
        assert_eq!(
            fs::read_to_string(PathBuf::from(&first.cwd).join(".qa-round")).unwrap(),
            "1"
        );
        thread::sleep(Duration::from_millis(50));
        let script = lock_or_recover(&state.toolchains)
            .iter()
            .find(|t| t.id == "codex")
            .unwrap()
            .binary_path
            .clone();
        drop(state);
        let restored = DesktopAppState::new(root.to_str().unwrap());
        for tc in lock_or_recover(&restored.toolchains).iter_mut() {
            if tc.id == "codex" {
                tc.available = true;
                tc.binary_path = script.clone();
            }
        }
        let done = pump(&restored, |g| g.status == "complete");
        assert_eq!(done.rounds, 2);
        assert!(done.criteria.iter().all(|c| c.status == "passed"));
        assert_eq!(
            done.worker_thread_id,
            "worker-thread",
            "reviewers must not replace the worker's resume thread"
        );
        restored.goals.tick(&restored);
        assert_eq!(lock_or_recover(&restored.goals.inner).records[0].rounds, 2);
        let first_json = first.json();
        let done_json = done.json();
        let first_activity = first_json.get("activity").and_then(J::as_array).unwrap();
        let done_activity = done_json.get("activity").and_then(J::as_array).unwrap();
        assert_eq!(done_activity.len(), 5);
        assert_eq!(&done_activity[..first_activity.len()], first_activity);
        assert!(done_activity.iter().all(|entry| text(entry, "status") == "completed"));
        let calls = recorded_calls(&done);
        assert_eq!(calls.len(), 5);
        eprintln!(
            "goal: {} calls, input {:?}, output {:?}",
            calls.len(),
            calls.iter().map(|call| text(call, "prompt").len()).collect::<Vec<_>>(),
            calls.iter().map(|call| text(call, "reply").len()).collect::<Vec<_>>(),
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_goal_worker_hands_off_evidence_once_and_waits_for_user() {
        let (root, state) = fixture();
        let goal = create(&state);
        fs::write(Path::new(&goal.cwd).join(".goal-fail-worker"), "").unwrap();
        let done = pump(&state, |goal| goal.status == "needs_input");
        assert!(done.question.contains("fixture: authentication expired"));
        assert_eq!(done.rounds, 1);
        state.goals.tick(&state);
        let calls = recorded_calls(&done);
        assert_eq!(calls.len(), 3);
        let review = text(&calls[2], "prompt");
        assert!(review.contains("fixture: authentication expired"));
        assert!(review.contains("src/auth.rs に途中成果を保存。テストは未検証。"));
        assert!(!review.contains("調査中の経過"));
        assert!(!review.contains("tool-output-only"));
        eprintln!(
            "goal failure: {} calls, input {:?}, output {:?}",
            calls.len(),
            calls.iter().map(|call| text(call, "prompt").len()).collect::<Vec<_>>(),
            calls.iter().map(|call| text(call, "reply").len()).collect::<Vec<_>>(),
        );

        fs::remove_file(Path::new(&goal.cwd).join(".goal-fail-worker")).unwrap();
        let answer = "再認証しました。公開APIの互換性も確認してください。";
        state
            .goals
            .action(&state, &obj(vec![
                ("id", s(&done.id)),
                ("action", s("resume")),
                ("answer", s(answer)),
            ]))
            .unwrap();
        let completed = pump(&state, |goal| goal.status == "complete");
        state.goals.tick(&state);
        let calls = recorded_calls(&completed);
        assert_eq!(calls.len(), 8);
        assert!(calls[3..].iter().all(|call| text(call, "prompt").contains(answer)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn uncertainty_pause_edits_and_incomplete_evidence_never_complete_a_goal() {
        let (root, state) = fixture();
        let mut goal = create(&state);
        plan(
            &mut goal,
            &J::parse(r#"{"criteria":[{"text":"動作が自然","verification":"実画面で確認"}]}"#)
                .unwrap(),
        )
        .unwrap();
        assert!(review(
            &mut goal,
            &J::parse(r#"{"criteria":[{"id":"criterion-1","status":"passed","evidence":""}]}"#)
                .unwrap(),
            false
        )
        .is_err());
        review(
            &mut goal,
            &J::parse(
                r#"{"criteria":[{"id":"criterion-1","status":"uncertain","evidence":"期待する挙動の定義が不足"}],"question":"期待する挙動を教えてください"}"#,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(goal.status, "needs_input");
        {
            lock_or_recover(&state.goals.inner).records[0] = goal.clone();
        }
        assert!(state
            .goals
            .action(&state, &obj(vec![("id", s(&goal.id)), ("action", s("resume"))]))
            .is_err());
        state
            .goals
            .action(&state, &obj(vec![
                ("id", s(&goal.id)),
                ("action", s("resume")),
                ("answer", s("操作後すぐに反応すること")),
            ]))
            .unwrap();
        state
            .goals
            .action(&state, &obj(vec![("id", s(&goal.id)), ("action", s("check"))]))
            .unwrap();
        assert!(lock_or_recover(&state.goals.inner).records[0]
            .answer
            .contains("操作後すぐに反応すること"));
        state.goals.pause_session(&state, &goal.session_id);
        state.goals.tick(&state);
        assert_eq!(lock_or_recover(&state.goals.inner).records[0].status, "paused");
        assert!(state.runner.snapshot(&goal.reviewer()).is_none());
        state
            .goals
            .action(&state, &obj(vec![
                ("id", s(&goal.id)),
                ("action", s("edit")),
                ("criterion_id", s("criterion-1")),
                ("text", s("操作後すぐに反応する")),
            ]))
            .unwrap();
        let saved = GoalStore::new(root.to_str().unwrap());
        let record = lock_or_recover(&saved.inner).records[0].clone();
        assert_eq!(record.status, "paused");
        assert_eq!(record.criteria[0].status, "pending");
        assert!(record.criteria[0].evidence.is_empty());
        fs::write(root.join(".chiasma/goals.json"), "corrupt").unwrap();
        assert!(GoalStore::new(root.to_str().unwrap()).ready().is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn periodic_review_waits_for_new_worker_evidence() {
        let (root, state) = fixture();
        let goal = create(&state);
        let awaiting_work = pump(&state, |goal| goal.status == "ready_work");
        // Keep the worker alive while advancing the periodic review deadline explicitly.
        let command = AgentLaunchCommand {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), r##"
while [ ! -f .goal-progress ]; do sleep 0.02; done
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"src/auth.rs に実装しました。"}}'
while [ ! -f .goal-finish ]; do sleep 0.02; done
printf 2 > .qa-round
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"src/auth.rs の検証が通りました。"}}'
"##.into()],
            cwd: goal.cwd.clone(),
            mode: SessionMode::StructuredStream,
        };
        let pid = state
            .runner
            .spawn_session_process_with_origin(
                &goal.session_id, AgentKind::Codex, &command, &[], false, SessionOrigin::Managed,
            )
            .unwrap();
        {
            let mut inner = lock_or_recover(&state.goals.inner);
            let goal = &mut inner.records[0];
            goal.worker_pid = pid as u64;
            goal.status = "working".into();
            goal.next_check = 0;
        }
        let review_count = |goal: &Goal| goal.activity.len() - awaiting_work.activity.len();
        let run_periodic_check = || {
            {
                lock_or_recover(&state.goals.inner).records[0].next_check = 0;
            }
            state.goals.tick(&state);
            pump(&state, |goal| goal.status == "working")
        };
        assert_eq!(review_count(&run_periodic_check()), 1);
        for _ in 0..3 {
            run_periodic_check();
        }
        let idle_review_count = review_count(&lock_or_recover(&state.goals.inner).records[0]);
        fs::write(Path::new(&goal.cwd).join(".goal-progress"), "").unwrap();
        for _ in 0..300 {
            if state.runner.snapshot(&goal.session_id).as_ref().is_some_and(|snapshot| {
                worker_report(snapshot).contains("src/auth.rs に実装")
            }) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let progressed = run_periodic_check();
        let correction = "訂正: 公開APIも確認してください。";
        state.goals.action(&state, &obj(vec![
            ("id", s(&goal.id)),
            ("action", s("check")),
            ("answer", s(correction)),
        ])).unwrap();
        let corrected = pump(&state, |goal| goal.status == "working");
        fs::write(Path::new(&goal.cwd).join(".goal-finish"), "").unwrap();
        let done = pump(&state, |goal| goal.status == "complete");
        let calls = recorded_calls(&done);
        let total = |key| calls.iter().map(|call| text(call, key).len()).sum::<usize>();
        eprintln!("goal periodic review: {} calls, input {} B, output {} B, complete={}",
            calls.len(), total("prompt"), total("reply"), done.status == "complete");
        assert_eq!(idle_review_count, 1);
        assert_eq!(review_count(&progressed), 2);
        assert_eq!(review_count(&corrected), 3);
        assert_eq!(calls.len(), 5);
        assert!(text(&calls[2], "prompt").contains("src/auth.rs に実装"));
        let final_prompt = text(calls.last().unwrap(), "prompt");
        assert!(final_prompt.contains(&goal.objective));
        assert!(final_prompt.contains(correction));
        assert!(final_prompt.contains("src/auth.rs の検証が通りました"));
        assert!(done.criteria.iter().all(|criterion| criterion.status == "passed"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn periodic_review_preserves_the_existing_worker_and_orphans_require_a_decision() {
        let (root, state) = fixture();
        let mut goal = create(&state);
        plan(
            &mut goal,
            &J::parse(
                r#"{"criteria":[{"text":"実装がある","verification":"成果物を読む"},{"text":"検証が通る","verification":"結果を確認"}]}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let command = AgentLaunchCommand {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "exec sleep 5".into()],
            cwd: goal.cwd.clone(),
            mode: SessionMode::StructuredStream,
        };
        let pid = state
            .runner
            .spawn_session_process(&goal.session_id, AgentKind::Codex, &command, &[])
            .unwrap();
        goal.status = "working".into();
        goal.worker_pid = pid as u64;
        goal.next_check = 0;
        lock_or_recover(&state.goals.inner).records[0] = goal.clone();
        let checked = pump(&state, |g| g.status == "working" && g.last_check > 0);
        assert_eq!(checked.worker_pid, pid as u64);
        assert_eq!(checked.rounds, 0);
        assert_eq!(
            state.runner.snapshot(&goal.session_id).unwrap().status,
            SessionStatus::Running
        );
        state.runner.kill_session(&goal.session_id).unwrap();
        goal.session_id = "lost-after-restart".into();
        goal.worker_pid = std::process::id() as u64;
        goal.activity.push(Activity::new("worker", "lost".into(), std::process::id()));
        lock_or_recover(&state.goals.inner).records[0] = goal;
        state.goals.tick(&state);
        assert_eq!(
            lock_or_recover(&state.goals.inner).records[0].status,
            "needs_input"
        );
        assert!(state.runner.snapshot("lost-after-restart").is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pause_session_kills_live_reviewer_and_zero_review_started_at_times_out() {
        let (root, state) = fixture();
        let goal = create(&state);
        let command = AgentLaunchCommand {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "exec sleep 30".into()],
            cwd: goal.cwd.clone(),
            mode: SessionMode::StructuredStream,
        };
        let reviewer_sid = goal.reviewer();
        state
            .runner
            .spawn_session_process_with_origin(
                &reviewer_sid,
                AgentKind::Codex,
                &command,
                &[],
                false,
                SessionOrigin::Managed,
            )
            .unwrap();
        {
            let mut inner = lock_or_recover(&state.goals.inner);
            inner.records[0].status = "ready_check".into();
            inner.records[0].review_started_at = 0;
        }
        // Even in ready_check (after pause+resume/edit), a live reviewer with review_started_at==0 must time out and be killed
        state.goals.tick(&state);
        assert!(
            state
                .runner
                .snapshot(&reviewer_sid)
                .is_none_or(|s| !live(&s)),
            "hung reviewer must be killed on timeout"
        );
        assert_eq!(
            lock_or_recover(&state.goals.inner).records[0].status,
            "retrying"
        );

        // Now verify pause_session kills a live reviewer
        state
            .runner
            .spawn_session_process_with_origin(
                &reviewer_sid,
                AgentKind::Codex,
                &command,
                &[],
                false,
                SessionOrigin::Managed,
            )
            .unwrap();
        state.goals.pause_session(&state, &goal.session_id);
        assert!(
            state
                .runner
                .snapshot(&reviewer_sid)
                .is_none_or(|s| !live(&s)),
            "pause_session must kill live reviewer"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn goal_p0_p1_stale_pid_corrupt_record_action_check_and_json_extraction() {
        assert!(!process_alive_since(std::process::id() as u64, 0));

        // Prefer fenced json or last valid object in latest message
        let msg = "例: {\"criteria\":[{\"text\":\"old\"}]}\n```json\n{\"criteria\":[{\"text\":\"actual\",\"verification\":\"run test\"}]}\n```";
        let extracted = result_from_messages([msg].into_iter(), "criteria").unwrap();
        let first_text = extracted.get("criteria").unwrap().as_array().unwrap()[0]
            .get("text")
            .unwrap()
            .as_str()
            .unwrap();
        assert_eq!(first_text, "actual");

        let (root, state) = fixture();
        let mut goal = create(&state);
        goal.worker_failure = "previous failure".into();
        goal.status = "failed".into();
        {
            let mut inner = lock_or_recover(&state.goals.inner);
            inner.records[0] = goal.clone();
        }
        // Legacy "failed" status must not block queue
        assert!(!state.goals.has_active_run_in(Some(&goal.session_id)));

        // action("check") must clear stale worker_failure
        let checked = state
            .goals
            .action(&state, &obj(vec![("id", s(&goal.id)), ("action", s("check"))]))
            .unwrap();
        assert_eq!(text(&checked, "worker_failure"), "");

        // Corrupt individual record in goals.json must not brick store
        let valid_json = {
            let inner = lock_or_recover(&state.goals.inner);
            inner.records[0].json()
        };
        let mixed = J::Array(vec![valid_json, obj(vec![("bad", s("goal"))])]).to_json_string();
        fs::write(root.join(".chiasma/goals.json"), mixed).unwrap();
        let reloaded = GoalStore::new(root.to_str().unwrap());
        assert!(reloaded.ready().is_ok());
        assert!(reloaded.get_json(&goal.id).is_some());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn goal_model_hotswap_auto_failover_and_wait_for_reset() {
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
        let mut goal = create(&state);
        goal.agent = "codex".into();
        goal.model = "gpt-5".into();
        goal.worker_thread_id = "codex-thread-123".into();
        goal.status = "needs_input".into();
        goal.criteria = vec![Criterion {
            id: "c1".into(),
            text: "Build passes".into(),
            verification: "cargo check".into(),
            check_command: String::new(),
            status: "pending".into(),
            evidence: String::new(),
        }];
        {
            let mut inner = lock_or_recover(&state.goals.inner);
            inner.records[0] = goal.clone();
        }

        // 1. action("switch_model") changes agent & model, clears stale worker_thread_id, sets limit_policy
        let swapped = state
            .goals
            .action(
                &state,
                &obj(vec![
                    ("id", s(&goal.id)),
                    ("action", s("switch_model")),
                    ("agent", s("claude_code")),
                    ("model_spec", s("claude-sonnet-4-5")),
                    ("limit_policy", s("wait_for_reset")),
                ]),
            )
            .unwrap();
        assert_eq!(text(&swapped, "agent"), "claude_code");
        assert_eq!(text(&swapped, "model"), "claude-sonnet-4-5");
        assert_eq!(text(&swapped, "worker_thread_id"), "");
        assert_eq!(text(&swapped, "limit_policy"), "wait_for_reset");
        assert_eq!(text(&swapped, "status"), "ready_check");

        // 2. wait_for_reset on QuotaExhausted schedules next_check at reset epoch
        let mut g_wait = lock_or_recover(&state.goals.inner).records[0].clone();
        let reset_ts = now() + 600;
        let fail_cmd = agent_kanban_core::adapters::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                format!(
                    r#"printf '%s\n' '{{"type":"result","is_error":true,"result":"usage limit reached|{}"}}'; exit 1"#,
                    reset_ts
                ),
            ],
            cwd: g_wait.cwd.clone(),
            mode: SessionMode::StructuredStream,
        };
        let pid = state
            .runner
            .spawn_session_process_with_origin(
                &g_wait.session_id,
                AgentKind::ClaudeCode,
                &fail_cmd,
                &[],
                false,
                SessionOrigin::Managed,
            )
            .unwrap();
        for _ in 0..100 {
            if state
                .runner
                .snapshot(&g_wait.session_id)
                .is_some_and(|s| !live(&s))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        g_wait.status = "working".into();
        g_wait.worker_pid = u64::from(pid);
        advance_or_plan(&state, &mut g_wait, false).unwrap();
        assert_eq!(g_wait.status, "ready_work");
        assert_eq!(g_wait.next_check, reset_ts);

        // 3. auto_failover switches to available non-cooled-down provider (codex)
        g_wait.limit_policy = "auto_failover".into();
        g_wait.status = "working".into();
        g_wait.worker_pid = u64::from(pid);
        g_wait.worker_thread_id = "claude-sess-1".into();
        advance_or_plan(&state, &mut g_wait, false).unwrap();
        assert_eq!(g_wait.agent, "codex");
        assert_eq!(g_wait.worker_thread_id, "");
        assert_eq!(g_wait.status, "ready_check");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn deterministic_check_command_blocks_false_passed_and_records_evidence() {
        let (root, state) = fixture();
        let mut goal = create(&state);
        goal.cwd = root.to_string_lossy().to_string();
        goal.criteria = vec![
            Criterion {
                id: "criterion-1".into(),
                text: "Passing check".into(),
                verification: "run echo".into(),
                check_command: "echo check-ok".into(),
                status: "pending".into(),
                evidence: String::new(),
            },
            Criterion {
                id: "criterion-2".into(),
                text: "Failing check".into(),
                verification: "run exit 1".into(),
                check_command: "echo boom >&2 && exit 1".into(),
                status: "pending".into(),
                evidence: String::new(),
            },
        ];

        let (check_log, failures) = run_criterion_check_commands(&goal.cwd, &goal.criteria);
        assert!(check_log.contains("[決定論チェック結果]"), "{check_log}");
        assert!(check_log.contains("成功 (exit 0)"), "{check_log}");
        assert!(check_log.contains("失敗 (exit 1)"), "{check_log}");
        assert!(!failures.contains_key("criterion-1"));
        assert!(failures.contains_key("criterion-2"));

        // >64KB stdout/stderr must not deadlock pipe reader
        let big_criteria = vec![Criterion {
            id: "criterion-big".into(),
            text: "Large output".into(),
            verification: "emit >64KB".into(),
            check_command: "python3 -c 'import sys; sys.stdout.write(\"A\"*80000); sys.stderr.write(\"B\"*80000)'".into(),
            status: "pending".into(),
            evidence: String::new(),
        }];
        let (big_log, big_failures) = run_criterion_check_commands(&goal.cwd, &big_criteria);
        assert!(big_failures.is_empty(), "{big_failures:?}");
        assert!(big_log.contains("成功 (exit 0)"), "{big_log}");

        goal.last_check_failures = failures;
        let reviewer_json = J::parse(
            r#"{
                "criteria": [
                    {"id": "criterion-1", "status": "passed", "evidence": "echo check-ok passed"},
                    {"id": "criterion-2", "status": "passed", "evidence": "LLM tried to mark passed"}
                ],
                "next_action": "Fix criterion-2",
                "question": ""
            }"#,
        )
        .unwrap();
        review(&mut goal, &reviewer_json, false).unwrap();

        assert_eq!(goal.criteria[0].status, "passed");
        assert_eq!(goal.criteria[0].evidence, "echo check-ok passed");
        assert_eq!(goal.criteria[1].status, "pending");
        assert!(
            goal.criteria[1].evidence.contains("[決定論チェック失敗]"),
            "{}",
            goal.criteria[1].evidence
        );
        assert_eq!(goal.status, "ready_work");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_first_goal_launch_injects_response_format_and_a2ui_guidance() {
        use std::os::unix::fs::PermissionsExt;

        let (root, state) = fixture();
        let cwd = state.current_repo_path();
        fs::write(Path::new(&cwd).join("AGENTS.md"), "# Native rules\n").unwrap();
        let captured = root.join("captured_prompt.txt");
        let captured_tmp = root.join("captured_prompt.txt.tmp");
        let mock_codex = root.join("mock_codex.py");
        let script = format!(
            "#!/usr/bin/env python3\nimport json, os, sys\nwith open({captured_tmp:?}, 'w') as f:\n    f.write(sys.argv[-1])\nos.replace({captured_tmp:?}, {captured:?})\nprint(json.dumps({{'type': 'thread.started', 'thread_id': 't-1'}}))\nprint(json.dumps({{'type': 'turn.completed'}}))\n"
        );
        fs::write(&mock_codex, script).unwrap();
        fs::set_permissions(&mock_codex, fs::Permissions::from_mode(0o700)).unwrap();

        {
            let mut toolchains = lock_or_recover(&state.toolchains);
            let codex_tool = toolchains.iter_mut().find(|t| t.id == "codex").unwrap();
            codex_tool.available = true;
            codex_tool.binary_path = Some(mock_codex.to_string_lossy().into_owned());
        }

        let pid = launch_agent_turn_with_harness(
            &state,
            "codex",
            "gpt-6.2-sol@low",
            &cwd,
            "goal-native-first-test",
            "実装を進めてください",
            LaunchApproval { mode: "full_auto", unattended: true },
            None,
            &[],
            None,
            SessionOrigin::Managed,
            None,
            HarnessMode::NativeFirst,
            false,
            false,
        )
        .unwrap();
        assert!(pid > 0);

        let prompt_sent = crate::tests::wait_for_non_empty_file(
            &captured,
            std::time::Duration::from_secs(10),
        );
        assert!(prompt_sent.contains("[Chiasma Response Format]"), "{prompt_sent}");
        assert!(prompt_sent.contains("[Chiasma A2UI Protocol]"), "{prompt_sent}");
        assert!(!prompt_sent.contains("Instruction bridge:"), "{prompt_sent}");

        let _ = fs::remove_dir_all(root);
    }
}
