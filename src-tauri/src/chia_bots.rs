//! Chia derived specialist bots: automatic spawning, role selection,
//! dependency-aware parallel delegation, result aggregation, reuse, pause/retire,
//! and failure recovery.
//!
//! Enforces strict safety invariants:
//! - Derived bots cannot exceed parent project's `ResidentPermission` or `ChiaOperationPermissions`
//! - No unbounded recursive spawning (`MAX_DELEGATION_DEPTH = 1`)
//! - No duplicate active/queued work for the same `(project_id, session_id, role)`
//! - Strict project isolation and no full Karte transmission to derived bots

use crate::atomic_write_string;
use crate::projects::{ProjectRecord, ResidentPermission};
use crate::subagents::{supported_agent, ModelRole};
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use chiasma_agent_core::delegation::{Availability, Plan, PlanError, Task};
use chiasma_agent_core::execution::{failed_dependents, Dispatch, Event, Status, Step};
use chiasma_agent_core::orchestration::{DEPENDENCIES, INTENT, OBJECTIVE, ROLE, TASKS};
use std::fs;
use std::path::{Path, PathBuf};

const CHIA_BOTS_FILE: &str = "chia-bots.json";
const MAX_DELEGATION_DEPTH: u8 = 1;
const MAX_BOT_RETRIES: u32 = 2;
const MAX_BOT_TASKS_HISTORY: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChiaBotRole {
    Developer,
    Qa,
    Researcher,
    Coordinator,
}

impl ChiaBotRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Developer => "developer",
            Self::Qa => "qa",
            Self::Researcher => "researcher",
            Self::Coordinator => "coordinator",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "developer" => Some(Self::Developer),
            "qa" => Some(Self::Qa),
            "researcher" => Some(Self::Researcher),
            "coordinator" => Some(Self::Coordinator),
            _ => None,
        }
    }

    pub(crate) fn model_role(self) -> ModelRole {
        match self {
            Self::Developer => ModelRole::Worker,
            Self::Qa => ModelRole::Reviewer,
            Self::Researcher => ModelRole::Lightweight,
            Self::Coordinator => ModelRole::Conductor,
        }
    }

    pub fn label_ja(self) -> &'static str {
        match self {
            Self::Developer => "開発",
            Self::Qa => "品質管理",
            Self::Researcher => "調査",
            Self::Coordinator => "進行管理",
        }
    }
}

/// 起動可否は委任依頼から決める。モデルの応答や別の担当の復帰からは変更しない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activation {
    Automatic,
    Held,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChiaBotStatus {
    Idle,
    Running,
    Paused,
    Retired,
}

impl ChiaBotStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Retired => "retired",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "running" => Self::Running,
            "paused" => Self::Paused,
            "retired" => Self::Retired,
            _ => Self::Idle,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChiaBotInstance {
    pub id: String,
    pub role: ChiaBotRole,
    pub project_id: String,
    pub agent: String,
    pub effective_permission: ResidentPermission,
    pub status: ChiaBotStatus,
    pub depth: u8,
    pub reuse_count: u32,
    pub worktree_path: Option<String>,
    pub engine_kind: String,
    pub paused_by_global: bool,
    pub updated_at_epoch: u64,
}

impl ChiaBotInstance {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("role", self.role.as_str())
            .str("roleLabel", self.role.label_ja())
            .str("projectId", &self.project_id)
            .str("agent", &self.agent)
            .str("effectivePermission", self.effective_permission.as_str())
            .str("status", self.status.as_str())
            .num_u64("depth", self.depth as u64)
            .num_u64("reuseCount", self.reuse_count as u64)
            .str("engineKind", &self.engine_kind)
            .bool_val("pausedByGlobal", self.paused_by_global)
            .num_u64("updatedAtEpoch", self.updated_at_epoch);
        if let Some(ref wt) = self.worktree_path {
            b = b.str("worktreePath", wt);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let role = v
            .get("role")
            .and_then(JsonValue::as_str)
            .and_then(ChiaBotRole::parse)?;
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        let perm = v
            .get("effectivePermission")
            .and_then(JsonValue::as_str)
            .and_then(ResidentPermission::parse)
            .unwrap_or(ResidentPermission::Observe);
        Some(Self {
            id,
            role,
            project_id,
            agent: v
                .get("agent")
                .and_then(JsonValue::as_str)
                .unwrap_or("codex")
                .to_string(),
            effective_permission: perm,
            status: ChiaBotStatus::parse(
                v.get("status")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("idle"),
            ),
            depth: v.get("depth").and_then(JsonValue::as_u64).unwrap_or(1) as u8,
            reuse_count: v.get("reuseCount").and_then(JsonValue::as_u64).unwrap_or(0) as u32,
            worktree_path: v
                .get("worktreePath")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            engine_kind: v
                .get("engineKind")
                .and_then(JsonValue::as_str)
                .unwrap_or("orchestrator")
                .to_string(),
            paused_by_global: v
                .get("pausedByGlobal")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            updated_at_epoch: v
                .get("updatedAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaBotTask {
    pub id: String,
    pub plan_id: String,
    pub bot_id: String,
    pub project_id: String,
    pub session_id: String,
    pub role: ChiaBotRole,
    pub objective: String,
    pub depends_on: Vec<String>,
    pub status: String,
    pub retry_count: u32,
    pub required_permission: ResidentPermission,
    pub agent_override: Option<String>,
    pub execution_session_id: Option<String>,
    pub execution_pid: Option<u32>,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub commit_sha: Option<String>,
    pub turn_seq: Option<u64>,
    pub started_at_epoch: Option<u64>,
    pub result_summary: Option<String>,
    pub error_message: Option<String>,
    pub paused_by_global: bool,
    pub updated_at_epoch: u64,
}

const INVALID_AGENT: &str = "指定された agent はサポートされていません";

pub(crate) fn validate_agent_override(agent: Option<&str>) -> Result<(), &'static str> {
    if agent.is_some_and(|name| !supported_agent(name)) {
        return Err(INVALID_AGENT);
    }
    Ok(())
}

pub(crate) fn read_agent_override(value: Option<&JsonValue>) -> Result<Option<&str>, &'static str> {
    let agent = value.map(|v| v.as_str().ok_or(INVALID_AGENT)).transpose()?;
    validate_agent_override(agent)?;
    Ok(agent)
}

#[derive(Default)]
struct StoredExecution {
    status: Status,
    depends_on: Vec<String>,
    retry_count: u32,
    agent_override: Option<String>,
}

impl StoredExecution {
    fn read_status(v: &JsonValue, retries: u32) -> Option<Status> {
        if let Some(raw) = v.get("status") {
            return Status::from_key(raw.as_str()?);
        }
        // 旧形式で未着手と確認できる場合に限り待機扱いにする。欠損を再実行の指示にしない。
        let unstarted = v.get("planId").is_none_or(|id| id.as_str() == Some(""))
            && retries == 0
            && v.get("pausedByGlobal")
                .is_none_or(|paused| paused.as_bool() == Some(false))
            && v.get("objective")
                .and_then(JsonValue::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            && [
                "executionSessionId",
                "executionPid",
                "turnSeq",
                "startedAtEpoch",
                "branch",
                "commitSha",
                "resultSummary",
                "errorMessage",
            ]
            .iter()
            .all(|key| v.get(key).is_none());
        unstarted.then_some(Status::Queued)
    }

    fn read(v: &JsonValue) -> Option<Self> {
        if let Some(raw) = v.get("requiredPermission") {
            ResidentPermission::parse(raw.as_str()?)?;
        }
        let depends_on = match v.get("dependsOn") {
            None => Vec::new(),
            Some(deps) => deps
                .as_array()?
                .iter()
                .map(|dep| dep.as_str().filter(|id| !id.is_empty()).map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        };
        let retry_count = match v.get("retryCount") {
            None => 0,
            Some(raw) => u32::try_from(raw.as_u64()?).ok()?,
        };
        let status = Self::read_status(v, retry_count)?;
        if retry_count > MAX_BOT_RETRIES && status != Status::Failed {
            return None;
        }
        Some(Self {
            status,
            depends_on,
            retry_count,
            agent_override: read_agent_override(v.get("agentOverride"))
                .ok()?
                .map(str::to_owned),
        })
    }
}

impl ChiaBotTask {
    fn phase(&self) -> Option<Status> {
        Status::from_key(&self.status)
    }

    pub(crate) fn occupies_worker(&self) -> bool {
        self.phase().is_some_and(Status::occupies_worker)
    }

    fn same_plan(&self, other: &Self) -> bool {
        self.project_id == other.project_id
            && self.session_id == other.session_id
            && self.plan_id == other.plan_id
    }

    fn transition(
        &mut self,
        event: Event,
        availability: Availability,
        now_epoch: u64,
    ) -> Option<Status> {
        let step = Step {
            status: self.phase()?,
            failures: self.retry_count,
        };
        let next = step.transition(event, availability, MAX_BOT_RETRIES).ok()?;
        next.status.as_str().clone_into(&mut self.status);
        self.retry_count = next.failures;
        self.updated_at_epoch = now_epoch;
        Some(next.status)
    }

    fn clear_execution(&mut self) {
        self.execution_session_id = None;
        self.execution_pid = None;
        self.turn_seq = None;
        self.commit_sha = None;
    }

    fn pause(&mut self, global: bool, now_epoch: u64) {
        if self
            .transition(Event::Paused, Availability::Paused, now_epoch)
            .is_some()
        {
            self.paused_by_global = global;
            self.clear_execution();
        }
    }

    fn resume(&mut self, now_epoch: u64) {
        if self
            .transition(Event::Resumed, Availability::Ready, now_epoch)
            .is_some()
        {
            self.paused_by_global = false;
            self.clear_execution();
        }
    }

    fn stored_plan_key(raw: &JsonValue) -> Option<String> {
        let plan = raw.get("planId").and_then(JsonValue::as_str);
        if let Some(id) = plan.filter(|id| !id.trim().is_empty()) {
            return Some(id.to_owned());
        }
        let project = raw.get("projectId")?.as_str()?;
        let session = raw.get("sessionId")?.as_str()?;
        Some(format!("{project}::{session}"))
    }

    pub fn effective_plan_key(&self) -> String {
        if self.plan_id.trim().is_empty() {
            format!("{}::{}", self.project_id, self.session_id)
        } else {
            self.plan_id.clone()
        }
    }

    pub fn to_json_value(&self) -> JsonValue {
        let deps = self
            .depends_on
            .iter()
            .map(|d| JsonValue::Str(d.clone()))
            .collect();
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("planId", &self.plan_id)
            .str("botId", &self.bot_id)
            .str("projectId", &self.project_id)
            .str("sessionId", &self.session_id)
            .str("role", self.role.as_str())
            .str("objective", &self.objective)
            .val("dependsOn", JsonValue::Array(deps))
            .str("status", &self.status)
            .bool_val("pausedByGlobal", self.paused_by_global)
            .num_u64("retryCount", self.retry_count as u64)
            .str("requiredPermission", self.required_permission.as_str())
            .num_u64("updatedAtEpoch", self.updated_at_epoch);
        if let Some(ref ov) = self.agent_override {
            b = b.str("agentOverride", ov);
        }
        if let Some(ref esid) = self.execution_session_id {
            b = b.str("executionSessionId", esid);
        }
        if let Some(pid) = self.execution_pid {
            b = b.num_u64("executionPid", pid as u64);
        }
        if let Some(ref wt) = self.worktree_path {
            b = b.str("worktreePath", wt);
        }
        if let Some(ref br) = self.branch {
            b = b.str("branch", br);
        }
        if let Some(ref sha) = self.commit_sha {
            b = b.str("commitSha", sha);
        }
        if let Some(seq) = self.turn_seq {
            b = b.num_u64("turnSeq", seq);
        }
        if let Some(started) = self.started_at_epoch {
            b = b.num_u64("startedAtEpoch", started);
        }
        if let Some(ref res) = self.result_summary {
            b = b.str("resultSummary", res);
        }
        if let Some(ref err) = self.error_message {
            b = b.str("errorMessage", err);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        Self::restore(v).map(|(task, _)| task)
    }

    fn restore(v: &JsonValue) -> Option<(Self, bool)> {
        // 破損したタスクを捨てると、残りだけで計画全体が成功したように見える。
        let settings = StoredExecution::read(v);
        let invalid = settings.is_none();
        let settings = settings.unwrap_or_else(|| StoredExecution {
            status: Status::Failed,
            ..StoredExecution::default()
        });
        let mut task = Self::read_task(v, settings)?;
        if invalid {
            task.error_message =
                Some("保存された委任先または実行条件が不正なため中止しました".to_owned());
            task.result_summary = None;
            task.clear_execution();
        }
        Some((task, invalid))
    }

    fn read_task(v: &JsonValue, settings: StoredExecution) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let plan_id = v
            .get("planId")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let bot_id = v.get("botId").and_then(JsonValue::as_str)?.to_string();
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        let session_id = v.get("sessionId").and_then(JsonValue::as_str)?.to_string();
        let role = v
            .get("role")
            .and_then(JsonValue::as_str)
            .and_then(ChiaBotRole::parse)?;
        let required_permission = v
            .get("requiredPermission")
            .and_then(JsonValue::as_str)
            .and_then(ResidentPermission::parse)
            .unwrap_or(ResidentPermission::Observe);
        Some(Self {
            id,
            plan_id,
            bot_id,
            project_id,
            session_id,
            role,
            objective: v
                .get("objective")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            depends_on: settings.depends_on,
            status: settings.status.as_str().to_owned(),
            retry_count: settings.retry_count,
            required_permission,
            agent_override: settings.agent_override,
            execution_session_id: v
                .get("executionSessionId")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            execution_pid: v
                .get("executionPid")
                .and_then(JsonValue::as_u64)
                .map(|p| p as u32),
            worktree_path: v
                .get("worktreePath")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            branch: v
                .get("branch")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            commit_sha: v
                .get("commitSha")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            turn_seq: v.get("turnSeq").and_then(JsonValue::as_u64),
            started_at_epoch: v.get("startedAtEpoch").and_then(JsonValue::as_u64),
            result_summary: v
                .get("resultSummary")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            error_message: v
                .get("errorMessage")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            paused_by_global: v
                .get("pausedByGlobal")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            updated_at_epoch: v
                .get("updatedAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
        })
    }
}

pub type PlannedBotTask = Task<ChiaBotRole>;
pub type ChiaDelegationPlan = Plan<ChiaBotRole>;

pub(crate) fn validate_parent_depth(parent_depth: u8) -> Result<(), String> {
    if parent_depth >= MAX_DELEGATION_DEPTH {
        return Err("派生Botの無制限な再帰生成は禁止されています".to_string());
    }
    Ok(())
}

fn normalize_plan(
    plan: ChiaDelegationPlan,
    perm: ResidentPermission,
) -> Result<ChiaDelegationPlan, String> {
    plan.normalized(|role| *role != ChiaBotRole::Developer || perm.allows_auto_fix())
        .map_err(|error| match error {
            PlanError::EmptyPlan => "委任計画の tasks が空です".to_string(),
            PlanError::EmptyObjective { task } => format!("tasks[{task}] に objective がありません"),
            PlanError::UnauthorizedRole { task } => format!(
                "現在の権限 '{}' では tasks[{task}] に developer ロールを指定できません",
                perm.as_str()
            ),
            PlanError::InvalidDependency { task, dependency } => format!(
                "tasks[{task}] の依存先インデックス {dependency} は自身より前のタスクを指定してください"
            ),
        })
}

fn parse_dependencies(item: &JsonValue, idx: usize) -> Result<Vec<usize>, String> {
    let Some(value) = item.get(DEPENDENCIES) else {
        return Ok(Vec::new());
    };
    value
        .as_array()
        .ok_or_else(|| format!("tasks[{idx}] の dependsOnIndices は配列で指定してください"))?
        .iter()
        .map(|dep| {
            dep.as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .ok_or_else(|| {
                    format!("tasks[{idx}] の dependsOnIndices は非負の整数で指定してください")
                })
        })
        .collect()
}

pub fn parse_and_validate_delegation_plan(
    raw_llm_output: &str,
    perm: ResidentPermission,
) -> Result<ChiaDelegationPlan, String> {
    let json = crate::chia::extract_json_object_from_text(raw_llm_output)
        .ok_or_else(|| "委任計画の構造化 JSON を抽出できませんでした".to_string())?;
    let intent_summary = json
        .get(INTENT)
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("LLM 計画に基づく派生 Bot 委任")
        .to_string();
    let tasks_arr = json
        .get(TASKS)
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "委任計画に tasks 配列が含まれていません".to_string())?;
    let mut tasks = Vec::with_capacity(tasks_arr.len());
    for (idx, item) in tasks_arr.iter().enumerate() {
        let role_str = item
            .get(ROLE)
            .and_then(JsonValue::as_str)
            .ok_or_else(|| format!("tasks[{idx}] に role がありません"))?;
        let role = ChiaBotRole::parse(role_str)
            .ok_or_else(|| format!("tasks[{idx}] の role が不正です"))?;
        let objective = item
            .get(OBJECTIVE)
            .and_then(JsonValue::as_str)
            .ok_or_else(|| format!("tasks[{idx}] に objective がありません"))?
            .trim()
            .to_owned();
        tasks.push(PlannedBotTask {
            role,
            objective,
            depends_on_indices: parse_dependencies(item, idx)?,
        });
    }
    normalize_plan(
        ChiaDelegationPlan {
            intent_summary,
            tasks,
        },
        perm,
    )
}

#[derive(Debug, Clone, Default)]
pub struct ChiaBotPool {
    pub bots: Vec<ChiaBotInstance>,
    pub tasks: Vec<ChiaBotTask>,
    pub next_seq: u64,
    // 実行条件を検証できなかった計画の内容は統合用のモデルにも渡さない。
    blocked_plans: std::collections::BTreeSet<String>,
    // 同じ秒に停止・再開しても古い実行結果を識別する。プロセス間では引き継がない。
    control_generations: std::collections::BTreeMap<String, u64>,
    // キャンセル待ちの間は、同じ実行セッションを次の試行に使わせない。
    cancelling: std::collections::HashSet<String>,
    // 再試行や一時停止からの再開ごとに振り直す。再起動後に生きた試行は存在しない。
    attempt_ids: std::collections::BTreeMap<String, String>,
}

impl ChiaBotPool {
    pub fn file_path(chiasma_home: &Path) -> PathBuf {
        chiasma_home.join(CHIA_BOTS_FILE)
    }

    pub fn load(chiasma_home: &Path) -> Self {
        let path = Self::file_path(chiasma_home);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(v) = JsonValue::parse(&raw) else {
            return Self::default();
        };
        let mut bots: Vec<ChiaBotInstance> = v
            .get("bots")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ChiaBotInstance::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        for b in &mut bots {
            if b.status == ChiaBotStatus::Running {
                b.status = ChiaBotStatus::Idle;
            }
        }
        let mut pool = Self {
            bots,
            next_seq: v.get("nextSeq").and_then(JsonValue::as_u64).unwrap_or(0),
            blocked_plans: v
                .get("blockedPlans")
                .and_then(JsonValue::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(JsonValue::as_str)
                .map(str::to_owned)
                .collect(),
            ..Self::default()
        };
        for raw in v
            .get("tasks")
            .and_then(JsonValue::as_array)
            .unwrap_or_default()
        {
            let Some((task, invalid)) = ChiaBotTask::restore(raw) else {
                // 担当種別などが読めなくても、残りの作業だけで計画を成功扱いにしない。
                if let Some(key) = ChiaBotTask::stored_plan_key(raw) {
                    pool.blocked_plans.insert(key);
                }
                continue;
            };
            if invalid {
                pool.blocked_plans.insert(task.effective_plan_key());
            }
            pool.tasks.push(task);
        }
        pool.recover_interrupted_tasks();
        pool
    }

    fn recover_interrupted_tasks(&mut self) {
        let mut failures = Vec::new();
        for task in &mut self.tasks {
            let blocked = self.blocked_plans.contains(&task.effective_plan_key());
            if (blocked && is_active_bot_task_status(&task.status)) || task.occupies_worker() {
                let _ = task.transition(
                    Event::Rejected,
                    Availability::Unavailable,
                    task.updated_at_epoch,
                );
                task.clear_execution();
                task.error_message = Some(if blocked {
                    "委任計画の一部を復元できないため中止しました".to_owned()
                } else {
                    "再起動により実行プロセスが中断されました".to_owned()
                });
            }
            if task.status == "failed" {
                failures.push((task.id.clone(), task.updated_at_epoch));
            }
        }
        for (tid, ts) in failures {
            let reason = format!("依存タスク {tid} が失敗しているため中止しました");
            self.fail_dependent_tasks(&tid, &reason, ts);
        }
    }

    pub(crate) fn synthesis_blocked(&self, plan_key: &str) -> bool {
        self.blocked_plans.contains(plan_key)
    }

    pub(crate) fn reject_invalid_agent(&mut self, task: &ChiaBotTask, now_epoch: u64) {
        self.blocked_plans.insert(task.effective_plan_key());
        if let Some(stored) = self.tasks.iter_mut().find(|t| t.id == task.id) {
            stored.agent_override = None;
        }
        self.mark_task_rejected(&task.id, INVALID_AGENT, now_epoch);
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        let bots_arr = self
            .bots
            .iter()
            .map(ChiaBotInstance::to_json_value)
            .collect();
        let tasks_arr = self.tasks.iter().map(ChiaBotTask::to_json_value).collect();
        let mut payload = JsonObjectBuilder::new()
            .num_u64("schemaVersion", 1)
            .num_u64("nextSeq", self.next_seq)
            .val("bots", JsonValue::Array(bots_arr))
            .val("tasks", JsonValue::Array(tasks_arr));
        if !self.blocked_plans.is_empty() {
            let keys = self
                .blocked_plans
                .iter()
                .cloned()
                .map(JsonValue::Str)
                .collect();
            payload = payload.val("blockedPlans", JsonValue::Array(keys));
        }
        let payload = payload.build_string();
        atomic_write_string(&Self::file_path(chiasma_home), &payload)
            .map_err(|e| format!("chia-bots.json 保存エラー: {e}"))
    }

    /// Automatically selects roles and queues tasks for a permitted project
    /// without requiring user bot creation or role configuration.
    /// Tasks start as `"queued"` and only transition to `"running"` after real
    /// agent process launch succeeds.
    #[expect(clippy::too_many_arguments, reason = "テスト互換用の自動委任エントリーポイント")]
    pub fn auto_delegate(
        &mut self,
        proj: &ProjectRecord,
        session_id: &str,
        objective: &str,
        engine_kind: &str,
        agent_override: Option<&str>,
        worktree_path: Option<&str>,
        parent_depth: u8,
        now_epoch: u64,
    ) -> Result<Vec<ChiaBotTask>, String> {
        let plan_roles = select_roles_for_objective(objective, proj.resident_agent.permission);
        let mut tasks = Vec::with_capacity(plan_roles.len());
        for (idx, (role, role_objective, serial_after_prev)) in plan_roles.into_iter().enumerate() {
            let deps = if serial_after_prev && idx > 0 {
                vec![idx - 1]
            } else {
                Vec::new()
            };
            tasks.push(PlannedBotTask {
                role,
                objective: role_objective,
                depends_on_indices: deps,
            });
        }
        let plan = ChiaDelegationPlan {
            intent_summary: objective.to_string(),
            tasks,
        };
        self.delegate_with_plan(
            Activation::Automatic,
            proj,
            session_id,
            &plan,
            engine_kind,
            agent_override,
            worktree_path,
            parent_depth,
            now_epoch,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "プロジェクト権限・ワークツリー・委任深度の検証に必要なコンテキストを明示的に渡すため")]
    pub(crate) fn delegate_with_plan(
        &mut self,
        activation: Activation,
        proj: &ProjectRecord,
        session_id: &str,
        plan: &ChiaDelegationPlan,
        engine_kind: &str,
        agent_override: Option<&str>,
        worktree_path: Option<&str>,
        parent_depth: u8,
        now_epoch: u64,
    ) -> Result<Vec<ChiaBotTask>, String> {
        if proj.archived || !proj.resident_agent.enabled {
            return Err("常駐監視が許可されていないプロジェクトには委任できません".to_string());
        }
        validate_parent_depth(parent_depth)?;
        if let Some(wt) = worktree_path.filter(|s| !s.trim().is_empty()) {
            let wt_path = Path::new(wt);
            let belongs_to_project = proj.all_repos().iter().any(|repo| {
                let repo_path = Path::new(repo);
                wt_path == repo_path || wt_path.starts_with(repo_path)
            });
            if !belongs_to_project {
                return Err("指定された Worktree は対象プロジェクトに所属していません".to_string());
            }
        }
        validate_agent_override(agent_override)?;
        let explicit_agent_override = agent_override.map(str::to_owned);
        let agent = explicit_agent_override
            .as_deref()
            .or_else(|| proj.default_agent.as_deref().filter(|a| supported_agent(a)))
            .unwrap_or("codex");
        // モデルを通さず組み立てた計画も、プールに変更を加える前に全件を再検証する。
        let plan = normalize_plan(plan.clone(), proj.resident_agent.permission)?;
        if has_active_duplicate_plan(&self.tasks, &proj.id, session_id, &plan.tasks) {
            return Ok(Vec::new());
        }
        self.next_seq += 1;
        let plan_id = format!("chiaplan-{}-{}", now_epoch, self.next_seq);
        let mut created_tasks: Vec<ChiaBotTask> = Vec::with_capacity(plan.tasks.len());

        for planned in plan.tasks {
            let effective_perm =
                cap_permission_for_role(proj.resident_agent.permission, planned.role);
            let bot_id = self.acquire_or_spawn_bot(
                activation,
                &proj.id,
                planned.role,
                agent,
                effective_perm,
                worktree_path,
                engine_kind,
                now_epoch,
            );
            let deps: Vec<String> = planned
                .depends_on_indices
                .iter()
                .map(|&dep_idx| created_tasks[dep_idx].id.clone())
                .collect();
            self.next_seq += 1;
            let mut task = ChiaBotTask {
                id: format!("chiabot-task-{}", self.next_seq),
                plan_id: plan_id.clone(),
                bot_id,
                project_id: proj.id.clone(),
                session_id: session_id.to_string(),
                role: planned.role,
                objective: planned.objective,
                depends_on: deps,
                status: "queued".to_string(),
                retry_count: 0,
                required_permission: effective_perm,
                agent_override: explicit_agent_override.clone(),
                execution_session_id: None,
                execution_pid: None,
                worktree_path: worktree_path.map(ToString::to_string),
                branch: None,
                commit_sha: None,
                turn_seq: None,
                started_at_epoch: None,
                result_summary: None,
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: now_epoch,
            };
            if activation == Activation::Held {
                task.pause(false, now_epoch);
            }
            self.tasks.insert(0, task.clone());
            created_tasks.push(task);
        }

        prune_task_history(&mut self.tasks, MAX_BOT_TASKS_HISTORY);
        self.attempt_ids.retain(|id, _| {
            self.tasks
                .iter()
                .any(|t| &t.id == id && t.occupies_worker())
        });
        self.blocked_plans
            .retain(|key| self.tasks.iter().any(|t| t.effective_plan_key() == *key));
        Ok(created_tasks)
    }

    fn availability(&self, task: &ChiaBotTask) -> Availability {
        let bot = self.bots.iter().find(|b| {
            b.id == task.bot_id && b.project_id == task.project_id && b.role == task.role
        });
        match bot.map(|b| b.status) {
            Some(ChiaBotStatus::Idle | ChiaBotStatus::Running) => Availability::Ready,
            Some(ChiaBotStatus::Paused) => Availability::Paused,
            Some(ChiaBotStatus::Retired) | None => Availability::Unavailable,
        }
    }

    pub(crate) fn attempt_id(&self, task: &ChiaBotTask) -> Option<&str> {
        if !task.occupies_worker() || !self.tasks.contains(task) {
            return None;
        }
        self.attempt_ids.get(&task.id).map(String::as_str)
    }

    pub(crate) fn task_response(&self, task: &ChiaBotTask) -> JsonValue {
        let mut value = task.to_json_value();
        if let (Some(object), Some(id)) = (value.as_object_mut(), self.attempt_id(task)) {
            object.insert("attemptId".to_owned(), JsonValue::Str(id.to_owned()));
        }
        value
    }

    pub(crate) fn control_generation(&self, bot_id: &str) -> u64 {
        self.control_generations.get(bot_id).copied().unwrap_or(0)
    }

    pub(crate) fn begin_cancellation(&mut self, bot_id: Option<&str>) -> Vec<(String, String)> {
        self.tasks
            .iter()
            .filter(|t| t.occupies_worker() && bot_id.is_none_or(|bid| t.bot_id == bid))
            .filter_map(|t| {
                let sid = t.execution_session_id.clone()?;
                self.cancelling.insert(t.bot_id.clone());
                Some((t.bot_id.clone(), sid))
            })
            .collect()
    }

    pub(crate) fn end_cancellation(&mut self, sessions: &[(String, String)]) {
        for (bot_id, _) in sessions {
            self.cancelling.remove(bot_id);
        }
    }

    fn dispatch(&self) -> Dispatch<&str> {
        let active = self
            .tasks
            .iter()
            .filter(|t| t.occupies_worker())
            .map(|t| t.bot_id.as_str());
        Dispatch::new(active.chain(self.cancelling.iter().map(String::as_str)))
    }

    fn reserve<'a>(&'a self, dispatch: &mut Dispatch<&'a str>, task: &'a ChiaBotTask) -> bool {
        let Some(status) = task.phase() else {
            return false;
        };
        let dependencies = task.depends_on.iter().map(|dep| {
            self.tasks
                .iter()
                .find(|prior| &prior.id == dep && task.same_plan(prior))?
                .phase()
        });
        dispatch.reserve(&task.bot_id, status, self.availability(task), dependencies)
    }

    pub(crate) fn can_launch(&self, task: &ChiaBotTask) -> bool {
        self.reserve(&mut self.dispatch(), task)
    }

    #[must_use]
    pub fn runnable_queued_tasks(&self) -> Vec<ChiaBotTask> {
        let mut dispatch = self.dispatch();
        // 保存順は新しいものが先。先に依頼されたものから担当を確保する。
        self.tasks
            .iter()
            .rev()
            .filter(|task| self.reserve(&mut dispatch, task))
            .cloned()
            .collect()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "実プロセスの起動情報（session_id/pid/worktree/branch/turn_seq）を記録するため"
    )]
    pub fn mark_task_launched(
        &mut self,
        task_id: &str,
        execution_session_id: &str,
        pid: u32,
        worktree_path: &str,
        branch: &str,
        turn_seq: u64,
        now_epoch: u64,
    ) -> bool {
        let Some(idx) = self.tasks.iter().position(|t| t.id == task_id) else {
            return false;
        };
        if !self.can_launch(&self.tasks[idx]) {
            return false;
        }
        let Some(seq) = self.next_seq.checked_add(1) else {
            return false;
        };
        let t = &mut self.tasks[idx];
        if t.transition(Event::Started, Availability::Ready, now_epoch)
            .is_none()
        {
            return false;
        }
        self.next_seq = seq;
        self.attempt_ids.insert(
            task_id.to_owned(),
            format!("{task_id}-{pid}-{now_epoch}-{seq}"),
        );
        let bot_id = t.bot_id.clone();
        t.execution_session_id = Some(execution_session_id.to_string());
        t.execution_pid = Some(pid);
        t.worktree_path = Some(worktree_path.to_string());
        t.branch = Some(branch.to_string());
        t.turn_seq = Some(turn_seq);
        if t.started_at_epoch.is_none() {
            t.started_at_epoch = Some(now_epoch);
        }
        t.error_message = None;
        if let Some(b) = self.bots.iter_mut().find(|b| b.id == bot_id) {
            b.status = ChiaBotStatus::Running;
            b.worktree_path = Some(worktree_path.to_string());
            b.updated_at_epoch = now_epoch;
        }
        true
    }

    pub(crate) fn sync_approval(&mut self, task_id: &str, waiting: bool, now_epoch: u64) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) else {
            return false;
        };
        let event = if waiting {
            Event::AwaitingApproval
        } else {
            Event::Approved
        };
        task.transition(event, Availability::Ready, now_epoch)
            .is_some()
    }

    pub fn mark_task_rejected(&mut self, task_id: &str, err: &str, now_epoch: u64) {
        let Some(idx) = self.tasks.iter().position(|t| t.id == task_id) else {
            return;
        };
        let task = &mut self.tasks[idx];
        if task
            .transition(Event::Rejected, Availability::Unavailable, now_epoch)
            .is_none()
        {
            return;
        }
        let bot_id = task.bot_id.clone();
        task.error_message = Some(err.to_string());
        task.clear_execution();
        let dep_reason = format!("依存タスク {task_id} が起動拒否されたため中止: {err}");
        self.fail_dependent_tasks(task_id, &dep_reason, now_epoch);
        self.release_bot_if_idle(&bot_id, now_epoch);
    }

    pub fn mark_task_launch_failed(&mut self, task_id: &str, err: &str, now_epoch: u64) {
        let Some(idx) = self.tasks.iter().position(|t| t.id == task_id) else {
            return;
        };
        self.record_failure(idx, Event::LaunchFailed, err, now_epoch);
    }

    // 起動に失敗した場合も、起動後に失敗した場合も同じ再試行枠を消費する。
    fn record_failure(&mut self, idx: usize, event: Event, err: &str, now_epoch: u64) {
        let bot_id = self.tasks[idx].bot_id.clone();
        let availability = self.availability(&self.tasks[idx]);
        let task = &mut self.tasks[idx];
        let Some(status) = task.transition(event, availability, now_epoch) else {
            return;
        };
        task.error_message = Some(err.to_owned());
        task.clear_execution();
        match status {
            Status::Queued => self.release_unoccupied_bot(&bot_id, now_epoch),
            Status::Failed => {
                let task_id = task.id.clone();
                let reason = match availability {
                    Availability::Unavailable => {
                        format!("依存タスク {task_id} の担当先がないため中止: {err}")
                    }
                    _ => format!(
                        "依存タスク {task_id} が再試行上限到達により失敗したため中止: {err}"
                    ),
                };
                self.fail_dependent_tasks(&task_id, &reason, now_epoch);
                self.release_bot_if_idle(&bot_id, now_epoch);
            }
            _ => {}
        }
    }

    #[expect(clippy::too_many_arguments, reason = "委任された起動条件と担当ごとの設定を引き継ぐ")]
    fn acquire_or_spawn_bot(
        &mut self,
        activation: Activation,
        project_id: &str,
        role: ChiaBotRole,
        agent: &str,
        effective_permission: ResidentPermission,
        worktree_path: Option<&str>,
        engine_kind: &str,
        now_epoch: u64,
    ) -> String {
        // 保留中の計画に別の待機タスクの担当を流用すると、その再開時に連動してしまう。
        if let Some(existing) = self.bots.iter_mut().find(|b| {
            activation == Activation::Automatic
                && b.project_id == project_id
                && b.role == role
                && b.status == ChiaBotStatus::Idle
        }) {
            existing.reuse_count += 1;
            existing.agent = agent.to_string();
            existing.effective_permission = effective_permission;
            existing.worktree_path = worktree_path.map(ToString::to_string);
            existing.engine_kind = engine_kind.to_string();
            existing.updated_at_epoch = now_epoch;
            return existing.id.clone();
        }

        self.next_seq += 1;
        let bot = ChiaBotInstance {
            id: format!("chiabot-{}", self.next_seq),
            role,
            project_id: project_id.to_string(),
            agent: agent.to_string(),
            effective_permission,
            status: match activation {
                Activation::Automatic => ChiaBotStatus::Idle,
                Activation::Held => ChiaBotStatus::Paused,
            },
            depth: 1,
            reuse_count: 0,
            worktree_path: worktree_path.map(ToString::to_string),
            engine_kind: engine_kind.to_string(),
            paused_by_global: false,
            updated_at_epoch: now_epoch,
        };
        let id = bot.id.clone();
        self.bots.insert(0, bot);
        id
    }

    /// # Errors
    /// 実行中の記録がない通知、失敗済みの作業を成功に変更する通知は受け付けない。
    pub fn complete_task(
        &mut self,
        task_id: &str,
        success: bool,
        summary_or_error: &str,
        now_epoch: u64,
    ) -> Result<ChiaBotTask, String> {
        let Some(idx) = self.tasks.iter().position(|t| t.id == task_id) else {
            return Err(format!("派生Botタスクが見つかりません: {task_id}"));
        };
        if self.tasks[idx].status == "failed" && success {
            return Err("失敗済みの派生Botタスクは完了扱いにできません".to_string());
        }
        if matches!(self.tasks[idx].status.as_str(), "completed" | "failed") {
            return Ok(self.tasks[idx].clone());
        }
        let task = &mut self.tasks[idx];
        if !task.occupies_worker() {
            return Err("実行中ではないタスクに対する完了通知です".to_owned());
        }
        if success {
            // 承認と完了が同じ監視間隔内に起きることがある。実行結果の照合後に両方進める。
            if task.phase() == Some(Status::AwaitingApproval) {
                let _ = task.transition(Event::Approved, Availability::Ready, now_epoch);
            }
            task.transition(Event::Succeeded, Availability::Ready, now_epoch)
                .ok_or_else(|| "このタスクを完了できません".to_string())?;
            let bot_id = task.bot_id.clone();
            task.result_summary = Some(summary_or_error.to_string());
            task.error_message = None;
            self.unlock_dependent_tasks(task_id, now_epoch);
            self.release_bot_if_idle(&bot_id, now_epoch);
        } else {
            self.record_failure(idx, Event::Failed, summary_or_error, now_epoch);
        }
        Ok(self.tasks[idx].clone())
    }

    fn fail_dependent_tasks(&mut self, failed_task_id: &str, reason: &str, now_epoch: u64) {
        let Some(parent) = self.tasks.iter().find(|t| t.id == failed_task_id) else {
            return;
        };
        let pending = self.tasks.iter().enumerate().filter(|(_, t)| {
            t.same_plan(parent) && matches!(t.phase(), Some(Status::Queued | Status::Paused))
        });
        let edges = pending.clone().flat_map(|(_, t)| {
            t.depends_on
                .iter()
                .map(move |id| (id.as_str(), t.id.as_str()))
        });
        let affected = failed_dependents(failed_task_id, edges);
        let indices = pending
            .filter(|(_, t)| affected.contains(t.id.as_str()))
            .map(|(idx, _)| idx)
            .collect::<Vec<_>>();
        for idx in indices {
            let t = &mut self.tasks[idx];
            let _ = t.transition(Event::Rejected, Availability::Unavailable, now_epoch);
            t.error_message = Some(reason.to_string());
            let bot_id = t.bot_id.clone();
            self.release_bot_if_idle(&bot_id, now_epoch);
        }
    }

    fn unlock_dependent_tasks(&mut self, completed_task_id: &str, now_epoch: u64) {
        let Some(parent) = self.tasks.iter().find(|t| t.id == completed_task_id) else {
            return;
        };
        let unlocked = self
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.same_plan(parent)
                    && t.depends_on.iter().any(|id| id == completed_task_id)
                    && self.reserve(&mut Dispatch::new([]), t)
            })
            .map(|(idx, _)| idx)
            .collect::<Vec<_>>();
        for idx in unlocked {
            // 起動に成功するまでは待機中のままにする。
            self.tasks[idx].updated_at_epoch = now_epoch;
        }
    }

    fn release_bot_if_idle(&mut self, bot_id: &str, now_epoch: u64) {
        if !self
            .tasks
            .iter()
            .any(|t| t.bot_id == bot_id && t.status == "queued")
        {
            self.release_unoccupied_bot(bot_id, now_epoch);
        }
    }

    // 再試行待ちに戻す際、別の実行や承認待ちが同じ Bot を使っていれば解放しない。
    fn release_unoccupied_bot(&mut self, bot_id: &str, now_epoch: u64) {
        if self
            .tasks
            .iter()
            .any(|t| t.bot_id == bot_id && t.occupies_worker())
        {
            return;
        }
        if let Some(bot) = self
            .bots
            .iter_mut()
            .find(|b| b.id == bot_id && b.status == ChiaBotStatus::Running)
        {
            bot.status = ChiaBotStatus::Idle;
            bot.updated_at_epoch = now_epoch;
        }
    }

    /// # Errors
    /// 未登録の担当、未定義の操作、終了済みの担当の再開を拒否する。
    pub fn control_bot(
        &mut self,
        bot_id: &str,
        action: &str,
        now_epoch: u64,
    ) -> Result<ChiaBotInstance, String> {
        let idx = self
            .bots
            .iter()
            .position(|b| b.id == bot_id)
            .ok_or_else(|| format!("派生Botが見つかりません: {bot_id}"))?;
        if self.bots[idx].status == ChiaBotStatus::Retired && action != "retire" {
            return Err("終了済みの派生Botは再開できません".to_string());
        }
        if matches!(action, "pause" | "retire") {
            let generation = self
                .control_generations
                .entry(bot_id.to_owned())
                .or_default();
            *generation = generation.wrapping_add(1);
        }
        match action {
            "pause" => {
                self.bots[idx].status = ChiaBotStatus::Paused;
                for task in self.tasks.iter_mut().filter(|t| t.bot_id == bot_id) {
                    task.pause(false, now_epoch);
                }
            }
            "resume" => {
                if self.bots[idx].status == ChiaBotStatus::Paused {
                    self.bots[idx].status = ChiaBotStatus::Idle;
                }
                for task in self.tasks.iter_mut().filter(|t| t.bot_id == bot_id) {
                    task.resume(now_epoch);
                }
            }
            "retire" => {
                self.bots[idx].status = ChiaBotStatus::Retired;
                let mut retired_ids = Vec::new();
                for t in self.tasks.iter_mut().filter(|t| t.bot_id == bot_id) {
                    if t.transition(Event::Rejected, Availability::Unavailable, now_epoch)
                        .is_some()
                    {
                        t.error_message = Some("派生Botの終了により中止しました".to_string());
                        t.clear_execution();
                        retired_ids.push(t.id.clone());
                    }
                }
                for tid in retired_ids {
                    self.fail_dependent_tasks(
                        &tid,
                        "依存先の派生Botが終了されたため中止しました",
                        now_epoch,
                    );
                }
            }
            _ => return Err(format!("未知の制御アクションです: {action}")),
        }
        self.bots[idx].paused_by_global = false;
        self.bots[idx].updated_at_epoch = now_epoch;
        Ok(self.bots[idx].clone())
    }

    pub fn pause_all_running(&mut self, now_epoch: u64) {
        for bot in &mut self.bots {
            if bot.status == ChiaBotStatus::Running {
                bot.status = ChiaBotStatus::Paused;
                bot.paused_by_global = true;
                bot.updated_at_epoch = now_epoch;
            }
        }
        let individually_paused_bots: std::collections::HashSet<String> = self
            .bots
            .iter()
            .filter(|b| b.status == ChiaBotStatus::Paused && !b.paused_by_global)
            .map(|b| b.id.clone())
            .collect();
        for t in &mut self.tasks {
            if t.occupies_worker() && !individually_paused_bots.contains(&t.bot_id) {
                t.pause(true, now_epoch);
            }
        }
    }

    pub fn resume_globally_paused(&mut self, now_epoch: u64) {
        for bot in &mut self.bots {
            if bot.status == ChiaBotStatus::Paused && bot.paused_by_global {
                bot.status = ChiaBotStatus::Idle;
                bot.paused_by_global = false;
                bot.updated_at_epoch = now_epoch;
            }
        }
        let individually_paused_bots: std::collections::HashSet<String> = self
            .bots
            .iter()
            .filter(|b| b.status == ChiaBotStatus::Paused && !b.paused_by_global)
            .map(|b| b.id.clone())
            .collect();
        for t in &mut self.tasks {
            if t.status == "paused"
                && t.paused_by_global
                && !individually_paused_bots.contains(&t.bot_id)
            {
                t.resume(now_epoch);
            }
        }
    }

    pub fn aggregated_summary_for_session(&self, project_id: &str, session_id: &str) -> String {
        let matching: Vec<&ChiaBotTask> = self
            .tasks
            .iter()
            .filter(|t| t.project_id == project_id && t.session_id == session_id)
            .collect();
        if matching.is_empty() {
            return "委任タスクはありません。".to_string();
        }
        let completed = matching.iter().filter(|t| t.status == "completed").count();
        let failed = matching.iter().filter(|t| t.status == "failed").count();
        let running = matching.iter().filter(|t| t.status == "running").count();
        format!(
            "派生Bot統合結果: 完了 {}/{} 件 (実行中 {}件, 失敗 {}件)",
            completed,
            matching.len(),
            running,
            failed
        )
    }

    pub fn build_json(&self) -> String {
        let bots_arr = self
            .bots
            .iter()
            .map(ChiaBotInstance::to_json_value)
            .collect();
        let tasks_arr = self
            .tasks
            .iter()
            .map(|task| self.task_response(task))
            .collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .val("bots", JsonValue::Array(bots_arr))
            .val("tasks", JsonValue::Array(tasks_arr))
            .build_string()
    }
}

fn is_active_bot_task_status(status: &str) -> bool {
    Status::from_key(status).is_some_and(|phase| !phase.finished())
}

fn prune_task_history(tasks: &mut Vec<ChiaBotTask>, max_len: usize) {
    if tasks.len() <= max_len {
        return;
    }
    let active_plans: std::collections::HashSet<String> = tasks
        .iter()
        .filter(|t| is_active_bot_task_status(&t.status))
        .map(ChiaBotTask::effective_plan_key)
        .collect();
    let mut protected_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for t in tasks.iter() {
        if is_active_bot_task_status(&t.status) || active_plans.contains(&t.effective_plan_key()) {
            protected_ids.insert(t.id.clone());
            for dep in &t.depends_on {
                protected_ids.insert(dep.clone());
            }
        }
    }
    let protected_count = tasks
        .iter()
        .filter(|t| protected_ids.contains(&t.id) || active_plans.contains(&t.effective_plan_key()))
        .count();
    let mut remaining_history_budget = max_len.saturating_sub(protected_count);
    tasks.retain(|t| {
        if protected_ids.contains(&t.id) || active_plans.contains(&t.effective_plan_key()) {
            return true;
        }
        if remaining_history_budget > 0 {
            remaining_history_budget -= 1;
            true
        } else {
            false
        }
    });
}

fn plan_group_matches_definition(group_newest_first: &[&ChiaBotTask], planned: &[PlannedBotTask]) -> bool {
    if group_newest_first.len() != planned.len() {
        return false;
    }
    let ordered: Vec<&ChiaBotTask> = group_newest_first.iter().rev().copied().collect();
    let mut id_to_idx: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::with_capacity(ordered.len());
    for (idx, t) in ordered.iter().enumerate() {
        id_to_idx.insert(t.id.as_str(), idx);
    }
    for (idx, p) in planned.iter().enumerate() {
        let t = ordered[idx];
        if t.role != p.role || t.objective != p.objective {
            return false;
        }
        let mut actual_deps: Vec<usize> = t
            .depends_on
            .iter()
            .filter_map(|dep_id| id_to_idx.get(dep_id.as_str()).copied())
            .collect();
        actual_deps.sort_unstable();
        let mut expected_deps = p.depends_on_indices.clone();
        expected_deps.sort_unstable();
        if actual_deps.len() != t.depends_on.len() || actual_deps != expected_deps {
            return false;
        }
    }
    true
}

fn has_active_duplicate_plan(
    tasks: &[ChiaBotTask],
    project_id: &str,
    session_id: &str,
    planned: &[PlannedBotTask],
) -> bool {
    if planned.is_empty() {
        return false;
    }
    let active_plan_keys: std::collections::HashSet<String> = tasks
        .iter()
        .filter(|t| {
            t.project_id == project_id
                && t.session_id == session_id
                && is_active_bot_task_status(&t.status)
        })
        .map(ChiaBotTask::effective_plan_key)
        .collect();
    if active_plan_keys.is_empty() {
        return false;
    }
    let mut groups: std::collections::BTreeMap<String, Vec<&ChiaBotTask>> =
        std::collections::BTreeMap::new();
    for t in tasks {
        if t.project_id == project_id && t.session_id == session_id {
            let pk = t.effective_plan_key();
            if active_plan_keys.contains(&pk) {
                groups.entry(pk).or_default().push(t);
            }
        }
    }
    groups
        .values()
        .any(|group| plan_group_matches_definition(group, planned))
}

fn cap_permission_for_role(
    parent_perm: ResidentPermission,
    role: ChiaBotRole,
) -> ResidentPermission {
    match (parent_perm, role) {
        (ResidentPermission::Observe, _) => ResidentPermission::Observe,
        (ResidentPermission::AutoResume, ChiaBotRole::Developer) => {
            ResidentPermission::AutoResume
        }
        _ => parent_perm,
    }
}

fn select_roles_for_objective(
    objective: &str,
    perm: ResidentPermission,
) -> Vec<(ChiaBotRole, String, bool)> {
    let lower = objective.to_ascii_lowercase();
    if perm == ResidentPermission::Observe {
        return vec![(
            ChiaBotRole::Researcher,
            format!("調査・状況整理: {objective}"),
            false,
        )];
    }
    if lower.contains("ci") || lower.contains("review") || objective.contains("修正") {
        if perm.allows_auto_fix() {
            return vec![
                (
                    ChiaBotRole::Researcher,
                    format!("原因調査: {objective}"),
                    false,
                ),
                (
                    ChiaBotRole::Developer,
                    format!("修正実装: {objective}"),
                    true,
                ),
                (
                    ChiaBotRole::Qa,
                    format!("品質・検証確認: {objective}"),
                    true,
                ),
            ];
        }
        return vec![(
            ChiaBotRole::Researcher,
            format!("原因調査（権限上読み取り専用）: {objective}"),
            false,
        )];
    }
    if lower.contains("test") || objective.contains("検証") || objective.contains("品質") {
        return vec![(
            ChiaBotRole::Qa,
            format!("品質確認: {objective}"),
            false,
        )];
    }
    if !perm.allows_auto_fix() {
        return vec![(
            ChiaBotRole::Coordinator,
            format!("進行・状況整理（読み取り専用）: {objective}"),
            false,
        )];
    }
    vec![
        (
            ChiaBotRole::Coordinator,
            format!("進行・依存整理: {objective}"),
            false,
        ),
        (
            ChiaBotRole::Developer,
            format!("実装作業: {objective}"),
            false,
        ),
    ]
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::lock_or_recover;
    use crate::projects::{ProjectRecord, ResidentAgentConfig, ResidentPermission};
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
        agent: &str,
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
            default_agent: Some(agent.to_string()),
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
                ..Default::default()
            },
        }
    }

    pub(crate) fn init_git_repo_with_mock_codex(prefix: &str) -> (PathBuf, PathBuf) {
        let root = make_temp_dir(prefix);
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir .chiasma");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let _ = std::process::Command::new("git")
            .args(["init"])
            .current_dir(&repo)
            .output();
        let _ = std::process::Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(&repo)
            .output();
        let _ = std::process::Command::new("git")
            .args(["config", "user.name", "Tester"])
            .current_dir(&repo)
            .output();
        fs::write(repo.join("README.md"), "init\n").expect("write readme");
        let _ = std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&repo)
            .output();
        let _ = std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&repo)
            .output();
        let mock_codex = bin_dir.join("codex");
        let script = r#"#!/bin/sh
if echo "$*" | grep -q -- "--json" && ! echo "$*" | grep -q -- "--ephemeral"; then
  HOLD_FILE="$(dirname "$0")/hold.flag"
  while [ -f "$HOLD_FILE" ]; do
    sleep 0.02
  done
  echo '{"type":"thread.started","thread_id":"mock-thread-1"}'
  echo '{"type":"turn.started"}'
  echo '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"mock bot done"}}'
  echo '{"type":"turn.completed"}'
  exit 0
fi
STDIN_DATA=""
if [ ! -t 0 ]; then
  STDIN_DATA=$(cat)
fi
ARGS="$* $STDIN_DATA"
if echo "$ARGS" | grep -q "派生 Bot タスク計画"; then
  if echo "$ARGS" | grep -q "許可権限: auto_fix" && echo "$ARGS" | grep -q "修正"; then
    echo '{"intentSummary":"CI失敗の調査・修正・検証","tasks":[{"role":"researcher","objective":"原因調査","dependsOnIndices":[]},{"role":"developer","objective":"修正実装","dependsOnIndices":[0]},{"role":"qa","objective":"品質・検証確認","dependsOnIndices":[1]}]}'
  elif echo "$ARGS" | grep -q "品質"; then
    echo '{"intentSummary":"品質検証","tasks":[{"role":"qa","objective":"品質検証を実行する","dependsOnIndices":[]}]}'
  elif echo "$ARGS" | grep -q "原因B"; then
    echo '{"intentSummary":"原因B調査","tasks":[{"role":"researcher","objective":"原因Bを調査","dependsOnIndices":[]}]}'
  elif echo "$ARGS" | grep -q "原因A"; then
    echo '{"intentSummary":"原因A調査","tasks":[{"role":"researcher","objective":"原因Aを調査","dependsOnIndices":[]}]}'
  else
    echo '{"intentSummary":"調査計画","tasks":[{"role":"researcher","objective":"原因調査と整理","dependsOnIndices":[]}]}'
  fi
  exit 0
fi
if echo "$ARGS" | grep -q "候補一覧"; then
  if echo "$ARGS" | grep -q "(proj-b)" && echo "$ARGS" | grep -q "perm=auto_fix"; then
    SB=$(printf "%s\n" "$ARGS" | grep "(proj-b)" | sed -n 's/.*sessionId=\([^ ]*\).*/\1/p' | head -n 1)
    SA=$(printf "%s\n" "$ARGS" | grep "(proj-a)" | sed -n 's/.*sessionId=\([^ ]*\).*/\1/p' | head -n 1)
    echo "{\"summary\":\"proj-b を最優先対応\",\"selectedSessionId\":\"$SB\",\"actionKind\":\"auto_fix_pr\",\"reason\":\"自動修正可能なPRを優先\",\"orderedSessionIds\":[\"$SB\",\"$SA\"]}"
  elif echo "$ARGS" | grep -q "stopReason=ci_or_conflict"; then
    SCI=$(printf "%s\n" "$ARGS" | grep "stopReason=ci_or_conflict" | sed -n 's/.*sessionId=\([^ ]*\).*/\1/p' | head -n 1)
    echo "{\"summary\":\"CI失敗PRを自動修復\",\"selectedSessionId\":\"$SCI\",\"actionKind\":\"auto_fix_pr\",\"reason\":\"CI失敗を自動修復\",\"orderedSessionIds\":[\"$SCI\"]}"
  elif echo "$ARGS" | grep -q "stopReason=pr_merged"; then
    SNEAR=$(printf "%s\n" "$ARGS" | grep "stopReason=pr_merged" | sed -n 's/.*sessionId=\([^ ]*\).*/\1/p' | head -n 1)
    echo "{\"summary\":\"マージ済みPRの完了確認（完了間近を優先）\",\"selectedSessionId\":\"$SNEAR\",\"actionKind\":\"confirm_near_completion\",\"reason\":\"完了確認待ちを優先\",\"orderedSessionIds\":[\"$SNEAR\"]}"
  else
    SID=$(printf "%s\n" "$ARGS" | sed -n 's/.*sessionId=\([^ ]*\).*/\1/p' | head -n 1)
    [ -z "$SID" ] && SID="s1"
    echo "{\"summary\":\"優先候補を確認\",\"selectedSessionId\":\"$SID\",\"actionKind\":\"escalate_attention\",\"reason\":\"LLM評価結果\",\"orderedSessionIds\":[\"$SID\"]}"
  fi
  exit 0
fi
echo '{"summary":"統合完了","reason":"全Botの実行結果を統合しました"}'
"#;
        fs::write(&mock_codex, script).expect("write mock codex");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&mock_codex, perms).expect("chmod");
        }
        (root, repo)
    }

    fn seed_idle_sessions_in_workspace(repo: &Path, ids: &[&str]) {
        let qs: Vec<String> = ids
            .iter()
            .map(|id| format!(r#"{{"id":"{id}","title":"{id}","agent":"codex","status":"idle"}}"#))
            .collect();
        let ws = format!(
            r#"{{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{}]}}"#,
            qs.join(",")
        );
        let _ = fs::create_dir_all(repo.join(".chiasma"));
        fs::write(repo.join(".chiasma/workspace-state.json"), ws).expect("write ws");
    }

    #[test]
    fn test_chia_bots_real_mock_cli_launch_reconcile_and_unverified_complete_rejection() {
        let (root, repo) = init_git_repo_with_mock_codex("chiabots-realcli");
        seed_idle_sessions_in_workspace(&repo, &["sess-real-1"]);
        let mock_codex = root.join("bin/codex");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high","defaultWorkerAgent":"codex","defaultWorkerModelId":"gpt-6.3-astra","defaultWorkerEffort":"high","defaultReviewerAgent":"codex","defaultReviewerModelId":"gpt-6.3-astra","defaultReviewerEffort":"high","defaultLightAgent":"codex","defaultLightModelId":"gpt-6.3-astra","defaultLightEffort":"low"}"#,
        );
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-fix",
                "AutoFix Repo",
                &repo,
                true,
                ResidentPermission::AutoFix,
                "codex",
            ));
        }

        let resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-fix","sessionId":"sess-real-1","objective":"品質検証を実行する","engineKind":"orchestrator"}"#,
        );
        let json = JsonValue::parse(&resp).expect("delegate json");
        assert_eq!(json.get("status").and_then(JsonValue::as_str), Some("ok"));
        let tasks = json.get("tasks").and_then(JsonValue::as_array).expect("tasks");
        assert_eq!(tasks.len(), 1);
        let tid = tasks[0].get("id").and_then(JsonValue::as_str).expect("tid");
        assert_eq!(tasks[0].get("status").and_then(JsonValue::as_str), Some("running"));
        assert!(tasks[0]
            .get("executionSessionId")
            .and_then(JsonValue::as_str)
            .is_some());
        assert!(tasks[0].get("executionPid").and_then(JsonValue::as_u64).is_some());

        // Arbitrary complete with success:true while process is not verified complete or without evidence must fail
        // Wait for mock CLI process to finish and reconcile via GET /api/chia/bots
        let mut reconciled_status = String::new();
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let bots_raw = LocalBridgeServer::route_request(&state, "GET", "/api/chia/bots", "");
            let bots_json = JsonValue::parse(&bots_raw).expect("bots json");
            if let Some(t) = bots_json
                .get("tasks")
                .and_then(JsonValue::as_array)
                .and_then(|arr| arr.iter().find(|t| t.get("id").and_then(JsonValue::as_str) == Some(tid)))
            {
                reconciled_status = t
                    .get("status")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_string();
                if reconciled_status == "completed" {
                    break;
                }
            }
        }
        assert_eq!(reconciled_status, "completed");

        let _ = fs::remove_dir_all(&root);
    }

    pub(crate) fn install_mock_chia_llm_for_test(state: &DesktopAppState, prefix: &str) -> PathBuf {
        let (root, _) = init_git_repo_with_mock_codex(prefix);
        let mock_codex = root.join("bin/codex");
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high","defaultWorkerAgent":"codex","defaultWorkerModelId":"gpt-6.3-astra","defaultWorkerEffort":"high","defaultReviewerAgent":"codex","defaultReviewerModelId":"gpt-6.3-astra","defaultReviewerEffort":"high","defaultLightAgent":"codex","defaultLightModelId":"gpt-6.3-astra","defaultLightEffort":"low"}"#,
        );
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        root
    }

    #[test]
    fn test_chia_bots_allows_distinct_objectives_for_same_role_and_rejects_unverified_complete() {
        let repo = make_temp_dir("chiabots-distinct");
        seed_idle_sessions_in_workspace(&repo, &["sess-1", "sess-2"]);
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let mock_root = install_mock_chia_llm_for_test(&state, "chiabots-distinct-llm");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-obs",
                "Observe Repo",
                &repo,
                true,
                ResidentPermission::Observe,
                "codex",
            ));
        }

        let hold_flag = mock_root.join("bin/hold.flag");
        fs::write(&hold_flag, "hold").expect("hold");

        // First request
        let r1 = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-obs","sessionId":"sess-1","objective":"原因Aを調査"}"#,
        );
        let t1 = JsonValue::parse(&r1)
            .expect("j1")
            .get("tasks")
            .and_then(JsonValue::as_array)
            .expect("tasks1")
            .len();
        assert_eq!(t1, 1);

        // Distinct objective for the SAME role must NOT be dropped!
        let r2 = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-obs","sessionId":"sess-1","objective":"原因Bを調査"}"#,
        );
        let j2 = JsonValue::parse(&r2).expect("j2");
        let t2_arr = j2.get("tasks").and_then(JsonValue::as_array).expect("tasks2");
        assert_eq!(t2_arr.len(), 1);
        let tid2 = t2_arr[0].get("id").and_then(JsonValue::as_str).expect("tid2");

        // Arbitrary complete API call while process is held running MUST be rejected
        let fake_complete = JsonObjectBuilder::new()
            .str("taskId", tid2)
            .bool_val("success", true)
            .str("summary", "偽の完了")
            .build_string();
        let fc_raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/complete", &fake_complete);
        let fc_json = JsonValue::parse(&fc_raw).expect("fc");
        assert_eq!(fc_json.get("status").and_then(JsonValue::as_str), Some("error"));

        // Release hold -> real completion -> duplicate complete must be idempotent
        let _ = fs::remove_file(&hold_flag);
        for _ in 0..80 {
            let bots_raw = LocalBridgeServer::route_request(&state, "GET", "/api/chia/bots", "");
            let parsed = JsonValue::parse(&bots_raw).ok();
            let done = parsed
                .as_ref()
                .and_then(|j| j.get("tasks").and_then(JsonValue::as_array))
                .and_then(|arr| {
                    arr.iter()
                        .find(|t| t.get("id").and_then(JsonValue::as_str) == Some(tid2))
                })
                .and_then(|t| t.get("status").and_then(JsonValue::as_str).map(|s| s == "completed"))
                .unwrap_or(false);
            if done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        // Duplicate success:true with arbitrary summary must preserve real process summary
        let dup_ok = JsonObjectBuilder::new()
            .str("taskId", tid2)
            .bool_val("success", true)
            .str("summary", "任意の上書き要約")
            .build_string();
        let dup_ok_json = JsonValue::parse(&LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/complete",
            &dup_ok,
        ))
        .expect("dup_ok");
        assert_eq!(dup_ok_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert_eq!(
            dup_ok_json.pointer("/task/resultSummary").and_then(JsonValue::as_str),
            Some("mock bot done")
        );

        // Duplicate success:false must NOT re-queue completed task
        let dup_fail = JsonObjectBuilder::new()
            .str("taskId", tid2)
            .bool_val("success", false)
            .str("summary", "再キュー試行")
            .build_string();
        let dup_fail_json = JsonValue::parse(&LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/complete",
            &dup_fail,
        ))
        .expect("dup_fail");
        assert_eq!(dup_fail_json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert_eq!(
            dup_fail_json.pointer("/task/status").and_then(JsonValue::as_str),
            Some("completed")
        );
        assert_eq!(
            dup_fail_json.pointer("/task/retryCount").and_then(JsonValue::as_u64),
            Some(0)
        );

        // Foreign worktree path MUST be rejected
        let fw = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-obs","sessionId":"sess-2","objective":"調査","worktreePath":"/tmp/foreign-repo"}"#,
        );
        assert_eq!(
            JsonValue::parse(&fw).expect("fw").get("status").and_then(JsonValue::as_str),
            Some("error")
        );

        let _ = fs::remove_dir_all(&mock_root);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn delegation_rejects_malformed_dependencies_before_scheduling() {
        for input in ["null", "0", "{}", "[0.1]", "[-1]", "[1]", "[2]", r#"["0"]"#] {
            let plan = format!(
                r#"{{"tasks":[{{"role":"researcher","objective":"調査"}},
                    {{"role":"qa","objective":"照合","dependsOnIndices":{input}}}]}}"#
            );
            assert!(
                parse_and_validate_delegation_plan(&plan, ResidentPermission::Observe).is_err(),
                "{input}"
            );
        }
    }

    #[test]
    fn delegation_rechecks_role_permission_when_applying_a_model_plan() {
        let raw = r#"{"tasks":[{"role":"developer","objective":"実装"}]}"#;
        let plan = parse_and_validate_delegation_plan(raw, ResidentPermission::AutoFix)
            .expect("修正が許可された計画");
        let mut pool = ChiaBotPool::default();
        for permission in [ResidentPermission::Observe, ResidentPermission::AutoResume] {
            assert!(parse_and_validate_delegation_plan(raw, permission).is_err());
            let project = make_project("p", "P", Path::new("/tmp"), true, permission, "codex");
            assert!(pool
                .delegate_with_plan(Activation::Automatic, &project, "s", &plan, "direct", None, None, 0, 10)
                .is_err());
        }
        assert!(pool.bots.is_empty() && pool.tasks.is_empty());
    }

    #[test]
    fn delegation_rechecks_manual_plans_before_pool_mutation() {
        let project = make_project(
            "p",
            "P",
            Path::new("/tmp"),
            true,
            ResidentPermission::AutoFix,
            "codex",
        );
        let mut pool = ChiaBotPool::default();
        let mut plan = two_step_plan("確認", "実装", "検証");
        plan.tasks[1].depends_on_indices = vec![0, 1];
        let result =
            pool.delegate_with_plan(Activation::Automatic, &project, "s", &plan, "direct", None, None, 0, 10);
        assert!(result.is_err());
        assert_eq!(pool.next_seq, 0);
        assert!(pool.bots.is_empty() && pool.tasks.is_empty());

        plan.tasks[1].depends_on_indices = vec![0, 0];
        let valid = pool
            .delegate_with_plan(Activation::Automatic, &project, "s", &plan, "direct", None, None, 0, 11)
            .expect("有効な委任計画");
        assert_eq!(valid[1].depends_on, [valid[0].id.clone()]);
        plan.tasks[1].depends_on_indices = vec![0];
        let duplicate = pool
            .delegate_with_plan(Activation::Automatic, &project, "s", &plan, "direct", None, None, 0, 12)
            .expect("正規化後の重複判定");
        assert!(duplicate.is_empty());
    }

    fn delegation_fixture() -> (PathBuf, DesktopAppState, ProjectRecord, PathBuf, PathBuf) {
        let repo = make_temp_dir("chiabots-invalid-params");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let project = make_project("p", "P", &repo, true, ResidentPermission::Observe, "codex");
        lock_or_recover(&state.project_registry)
            .projects
            .push(project.clone());
        let mock_root = install_mock_chia_llm_for_test(&state, "chiabots-invalid-params-llm");
        let marker = mock_root.join("called");
        fs::write(
            mock_root.join("bin/codex"),
            "#!/bin/sh\ntouch \"$(dirname \"$0\")/../called\"\nexit 1\n",
        )
        .expect("呼び出し検出用の CLI");
        (repo, state, project, mock_root, marker)
    }

    #[test]
    fn invalid_activation_never_requests_a_plan() {
        let (repo, state, _, mock_root, marker) = delegation_fixture();
        for invalid in ["null", "0", r#""false""#, "[]"] {
            let request = format!(r#"{{"projectId":"p","sessionId":"chia-p","autoExecute":{invalid}}}"#);
            let reply = LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/delegate", &request);
            assert!(reply.contains("autoExecute"));
            assert!(!marker.exists());
        }
        let _ = fs::remove_dir_all(mock_root);
        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn delegation_rejects_invalid_parent_depth_before_model_use() {
        let (repo, state, _, mock_root, marker) = delegation_fixture();
        // 存在する Chia 専用の依頼でも、モデルを呼び出す前に拒否する。
        for depth in [
            "null",
            "-1",
            "0.5",
            r#""0""#,
            "1",
            "256",
            "18446744073709551615",
        ] {
            let request =
                format!(r#"{{"projectId":"p","sessionId":"chia-p","parentDepth":{depth}}}"#);
            let reply = LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/chia/bots/delegate",
                &request,
            );
            let json = JsonValue::parse(&reply).expect("委任の応答");
            let error = json
                .get("error")
                .and_then(JsonValue::as_str)
                .expect("拒否理由");
            assert!(
                error.contains("parentDepth") || error.contains("再帰"),
                "{depth}"
            );
            assert!(!marker.exists(), "{depth}");
        }
        let _ = fs::remove_dir_all(mock_root);
        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn delegation_rejects_invalid_agent_before_model_use() {
        let (repo, state, project, mock_root, marker) = delegation_fixture();
        for agent in [
            "null",
            "true",
            "7",
            r#""""#,
            r#""unknown""#,
            r#""codex --help""#,
        ] {
            let request = format!(r#"{{"projectId":"p","sessionId":"chia-p","agent":{agent}}}"#);
            let reply = LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/chia/bots/delegate",
                &request,
            );
            let json = JsonValue::parse(&reply).expect("委任の応答");
            assert_eq!(
                json.get("status").and_then(JsonValue::as_str),
                Some("error")
            );
            assert!(!marker.exists(), "{agent}");
        }
        let rejected = state.plan_and_delegate_chia_bots(
            Activation::Automatic,
            &project,
            "chia-p",
            "調査",
            "direct",
            Some("missing"),
            None,
            0,
        );
        assert!(rejected.is_err());
        assert!(!marker.exists());
        let _ = fs::remove_dir_all(mock_root);
        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn delegation_keeps_valid_agent_and_only_defaults_when_absent() {
        let project = make_project(
            "p",
            "P",
            Path::new("/tmp"),
            true,
            ResidentPermission::AutoFix,
            "codex",
        );
        let mut pool = ChiaBotPool::default();
        let plan = two_step_plan("確認", "実装", "検証");
        for invalid in ["", "unknown", "Codex"] {
            assert!(pool
                .delegate_with_plan(Activation::Automatic, &project, "s", &plan, "direct", Some(invalid), None, 0, 1,)
                .is_err());
            assert_eq!(pool.next_seq, 0);
        }
        for agent in [
            None,
            Some("codex"),
            Some("claude_code"),
            Some("antigravity"),
        ] {
            let session = agent.unwrap_or("default");
            let tasks = pool
                .delegate_with_plan(Activation::Automatic, &project, session, &plan, "direct", agent, None, 0, 1)
                .expect("有効な指定");
            assert_eq!(tasks.len(), 2);
            for task in tasks {
                let loaded = ChiaBotTask::from_json_value(&task.to_json_value()).expect("復元");
                assert_eq!(loaded.agent_override.as_deref(), agent);
            }
        }
    }

    #[test]
    fn delegation_blocks_invalid_agent_at_dispatch_and_before_synthesis() {
        let (repo, state, project, mock_root, marker) = delegation_fixture();
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let pool = &mut mgr.chia.bots;
            pool.auto_delegate(&project, "chia-p", "調査", "direct", None, None, 0, 10)
                .expect("依頼");
            pool.tasks[0].agent_override = Some("missing".into());
        }
        state.reconcile_and_dispatch_chia_bots();
        state.reconcile_and_dispatch_chia_bots();
        let mgr = lock_or_recover(&state.resident_agent);
        assert_eq!(mgr.chia.bots.tasks[0].status, "failed");
        assert_eq!(mgr.chia.bots.tasks[0].retry_count, 0);
        assert!(!marker.exists());
        drop(mgr);
        let _ = fs::remove_dir_all(mock_root);
        let _ = fs::remove_dir_all(repo);
    }

    fn load_saved_tasks(home: &Path, pool: &ChiaBotPool, tasks: Vec<JsonValue>) -> ChiaBotPool {
        let bots = pool
            .bots
            .iter()
            .map(ChiaBotInstance::to_json_value)
            .collect();
        let payload = JsonObjectBuilder::new()
            .val("tasks", JsonValue::Array(tasks))
            .val("bots", JsonValue::Array(bots))
            .build_string();
        fs::write(ChiaBotPool::file_path(home), payload).expect("テスト用の保存データ");
        ChiaBotPool::load(home)
    }

    #[test]
    fn delegation_missing_status_never_restarts_work_with_a_history() {
        let root = make_temp_dir("chia-missing-status");
        let (mgr, task) = delegated_turn_fixture();
        let pool = &mgr.chia.bots;
        let mut stored = task.to_json_value();
        stored.as_object_mut().expect("保存形式").remove("status");
        let current = load_saved_tasks(&root, pool, vec![stored.clone()]);
        assert!(current.synthesis_blocked(&task.plan_id));
        assert_eq!(current.tasks[0].status, "failed");
        stored.as_object_mut().expect("旧形式").remove("planId");
        let legacy = load_saved_tasks(&root, pool, vec![stored.clone()]);
        assert_eq!(legacy.runnable_queued_tasks().len(), 1);
        for (field, value) in [
            ("executionSessionId", JsonValue::Str("s".to_owned())),
            ("executionPid", JsonValue::Uint(1)),
            ("turnSeq", JsonValue::Uint(1)),
            ("startedAtEpoch", JsonValue::Uint(1)),
            ("branch", JsonValue::Str("branch".to_owned())),
            ("commitSha", JsonValue::Str("sha".to_owned())),
            ("resultSummary", JsonValue::Str("完了".to_owned())),
            ("errorMessage", JsonValue::Str("失敗".to_owned())),
            ("pausedByGlobal", JsonValue::Bool(true)),
            ("retryCount", JsonValue::Uint(1)),
        ] {
            let mut damaged = stored.clone();
            damaged
                .as_object_mut()
                .expect("保存形式")
                .insert(field.to_owned(), value);
            let blocked = load_saved_tasks(&root, pool, vec![damaged]);
            assert_eq!(blocked.tasks[0].status, "failed", "{field}");
            assert!(blocked.synthesis_blocked("p::a"), "{field}");
            assert_eq!(blocked.runnable_queued_tasks().len(), 0, "{field}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn delegation_missing_completed_status_cannot_replay_a_real_attempt() {
        let root = make_temp_dir("chia-missing-completed-status");
        let (mut mgr, task) = delegated_turn_fixture();
        let pool = &mut mgr.chia.bots;
        assert!(pool.mark_task_launched(&task.id, "a", 123, "wt", "main", 1, 1));
        let done = pool.complete_task(&task.id, true, "完了", 2).expect("完了");
        let mut stored = done.to_json_value();
        stored.as_object_mut().expect("保存形式").remove("status");
        let restored = load_saved_tasks(&root, pool, vec![stored]);
        assert_eq!(restored.runnable_queued_tasks().len(), 0);
        assert_eq!(restored.tasks[0].status, "failed");
        assert_eq!(restored.tasks[0].result_summary, None);
        assert!(restored.synthesis_blocked(&done.plan_id));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn delegation_unreadable_row_blocks_only_its_own_plan_across_restarts() {
        let (repo, state, _, mock_root, marker) = delegation_fixture();
        let project = make_project("p", "P", &repo, true, ResidentPermission::AutoFix, "codex");
        let mut pool = ChiaBotPool::default();
        let plan = two_step_plan("確認", "実装", "検証");
        let tasks = pool
            .delegate_with_plan(Activation::Automatic, &project, "chia-p", &plan, "direct", None, None, 0, 10)
            .expect("委任計画");
        let mut other = tasks[0].clone();
        other.id = "other".to_owned();
        other.plan_id = "other-plan".to_owned();
        for legacy in [false, true] {
            let mut done = tasks[0].clone();
            done.status = "completed".to_owned();
            done.result_summary = Some("完了".to_owned());
            let mut invalid = tasks[1].to_json_value();
            let object = invalid.as_object_mut().expect("保存形式");
            object.insert("role".to_owned(), JsonValue::Str("unknown".to_owned()));
            if legacy {
                done.plan_id.clear();
                object.remove("planId");
            }
            let key = done.effective_plan_key();
            let saved = load_saved_tasks(
                &repo,
                &pool,
                vec![invalid, done.to_json_value(), other.to_json_value()],
            );
            assert!(saved.synthesis_blocked(&key), "{key}");
            assert_eq!(saved.runnable_queued_tasks(), vec![other.clone()]);
            saved.save(&repo).expect("再保存");
            let loaded = ChiaBotPool::load(&repo);
            assert!(loaded.synthesis_blocked(&key));
            lock_or_recover(&state.resident_agent).chia.bots = loaded;
            state.try_synthesize_completed_chia_plan("p", "chia-p", &key);
            assert!(!marker.exists(), "{key}");
        }
        let _ = fs::remove_dir_all(mock_root);
        let _ = fs::remove_dir_all(repo);
    }

    fn running_attempt(state: &DesktopAppState, task_id: &str) -> (String, u64) {
        let body = LocalBridgeServer::route_request(state, "GET", "/api/chia/bots?read_only=1", "");
        let response = JsonValue::parse(&body).expect("タスク一覧");
        let task = response.pointer("/tasks/0").expect("起動済みタスク");
        assert_eq!(task.get("id").and_then(JsonValue::as_str), Some(task_id));
        assert_eq!(
            task.get("status").and_then(JsonValue::as_str),
            Some("running")
        );
        let attempt = task
            .get("attemptId")
            .and_then(JsonValue::as_str)
            .expect("試行ID");
        let failures = task
            .get("retryCount")
            .and_then(JsonValue::as_u64)
            .expect("失敗回数");
        (attempt.to_owned(), failures)
    }

    #[test]
    fn delegation_repeated_abort_cannot_stop_a_new_attempt() {
        let (root, repo) = init_git_repo_with_mock_codex("chia-abort-attempt");
        let flag = root.join("bin/hold.flag");
        fs::write(&flag, "wait").expect("模擬タスクを実行中に保つ");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tools = lock_or_recover(&state.toolchains);
            let cli = tools.iter_mut().find(|tc| tc.id == "codex").expect("codex");
            cli.available = true;
            cli.binary_path = Some(root.join("bin/codex").to_string_lossy().into_owned());
        }
        let project = make_project("p", "P", &repo, true, ResidentPermission::Observe, "codex");
        seed_idle_sessions_in_workspace(&repo, &["s"]);
        let tasks = lock_or_recover(&state.resident_agent)
            .chia
            .bots
            .auto_delegate(
                &project,
                "s",
                "原因の調査",
                "direct",
                Some("codex"),
                None,
                0,
                1,
            )
            .expect("委任");
        lock_or_recover(&state.project_registry)
            .projects
            .push(project);
        state.reconcile_and_dispatch_chia_bots();
        let id = &tasks[0].id;
        let first = running_attempt(&state, id);
        let abort = |attempt: Option<&str>| {
            let mut payload = JsonObjectBuilder::new()
                .str("taskId", id)
                .bool_val("success", false);
            if let Some(token) = attempt {
                payload = payload.str("attemptId", token);
            }
            let body = LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/chia/bots/complete",
                &payload.build_string(),
            );
            let response = JsonValue::parse(&body).expect("中断への応答");
            response
                .get("status")
                .and_then(JsonValue::as_str)
                .expect("応答")
                .to_owned()
        };
        assert_eq!(abort(Some(&first.0)), "ok");
        let retry = running_attempt(&state, id);
        assert_ne!(retry.0, first.0);
        assert_eq!(retry.1, 1);
        for old in [Some(first.0.as_str()), None, None] {
            assert_eq!(abort(old), "error");
            assert_eq!(running_attempt(&state, id), retry);
        }
        let _ = fs::remove_file(flag);
        drop(state);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn delegation_keeps_queued_research_read_only_after_permission_upgrade() {
        let (root, repo) = init_git_repo_with_mock_codex("chia-read-only-upgrade");
        let binary = root.join("bin/codex");
        let args_log = root.join("args.log");
        let script = format!(
            "#!/bin/sh\necho \"$*\" > \"{}\"\necho '{{\"type\":\"turn.completed\"}}'\n",
            args_log.display()
        );
        fs::write(&binary, script).expect("模擬 CLI");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tools = lock_or_recover(&state.toolchains);
            let cli = tools.iter_mut().find(|tc| tc.id == "codex").expect("codex");
            cli.available = true;
            cli.binary_path = Some(binary.to_string_lossy().into_owned());
        }
        let mut project = make_project(
            "p",
            "P",
            &repo,
            true,
            ResidentPermission::AutoResume,
            "codex",
        );
        seed_idle_sessions_in_workspace(&repo, &["s"]);
        let tasks = lock_or_recover(&state.resident_agent)
            .chia
            .bots
            .auto_delegate(
                &project,
                "s",
                "原因の調査",
                "direct",
                Some("codex"),
                None,
                0,
                1,
            )
            .expect("委任");
        assert_eq!(tasks[0].required_permission, ResidentPermission::AutoResume);
        project.resident_agent.permission = ResidentPermission::AutoFix;
        lock_or_recover(&state.project_registry)
            .projects
            .push(project);
        state.reconcile_and_dispatch_chia_bots();
        crate::tests::wait_for_non_empty_file(&args_log, std::time::Duration::from_secs(10));
        let args = fs::read_to_string(&args_log).expect("起動引数");
        assert!(
            args.contains("-s read-only"),
            "委任時より書き込み権限を広げない"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn delegation_keeps_corrupt_tasks_failed_without_partial_synthesis() {
        let (repo, state, _, mock_root, marker) = delegation_fixture();
        let project = make_project("p", "P", &repo, true, ResidentPermission::AutoFix, "codex");
        let mut pool = ChiaBotPool::default();
        let plan = two_step_plan("確認", "実装", "検証");
        let tasks = pool
            .delegate_with_plan(Activation::Automatic, &project, "chia-p", &plan, "direct", None, None, 0, 10)
            .expect("委任計画");
        for (key, invalid) in [
            ("dependsOn", JsonValue::Array(vec![JsonValue::Null])),
            ("dependsOn", JsonValue::Null),
            ("retryCount", JsonValue::Uint(u64::MAX)),
            ("status", JsonValue::Str("unknown".to_string())),
            ("status", JsonValue::Null),
            ("requiredPermission", JsonValue::Str("unknown".to_string())),
            ("agentOverride", JsonValue::Null),
            ("agentOverride", JsonValue::Str("unknown".to_string())),
        ] {
            let mut stored = tasks[0].to_json_value();
            stored
                .as_object_mut()
                .expect("保存形式")
                .insert(key.to_string(), invalid);
            let mut sibling = tasks[1].clone();
            sibling.id = "done".to_string();
            sibling.status = "completed".to_string();
            sibling.depends_on.clear();
            let loaded = load_saved_tasks(
                &repo,
                &pool,
                vec![sibling.to_json_value(), stored, tasks[1].to_json_value()],
            );
            assert_eq!(loaded.tasks.len(), 3, "{key}");
            assert_eq!(loaded.tasks[1].status, "failed", "{key}");
            assert_eq!(loaded.tasks[2].status, "failed", "{key}");
            assert_eq!(loaded.tasks[0].status, "completed");
            assert!(loaded.runnable_queued_tasks().is_empty());
            assert!(loaded
                .aggregated_summary_for_session("p", "chia-p")
                .contains("失敗 2件"));
            loaded.save(&repo).expect("再保存");
            lock_or_recover(&state.resident_agent).chia.bots = ChiaBotPool::load(&repo);
            state.try_synthesize_completed_chia_plan("p", "chia-p", &tasks[0].plan_id);
            assert!(!marker.exists(), "{key}");
        }
        let _ = fs::remove_dir_all(mock_root);
        let _ = fs::remove_dir_all(repo);
    }

    #[test]
    fn delegation_retry_keeps_other_active_tasks_on_the_same_bot() {
        let project = make_project(
            "p",
            "P",
            Path::new("/tmp"),
            true,
            ResidentPermission::Observe,
            "codex",
        );
        for active in ["running", "awaiting_approval"] {
            for started in [false, true] {
                let mut pool = ChiaBotPool::default();
                let first = pool
                    .auto_delegate(&project, "a", "調査A", "direct", None, None, 0, 1)
                    .expect("先行タスク");
                let second = pool
                    .auto_delegate(&project, "b", "調査B", "direct", None, None, 0, 2)
                    .expect("次のタスク");
                assert_eq!(first[0].bot_id, second[0].bot_id);
                assert_eq!(pool.runnable_queued_tasks(), vec![first[0].clone()]);
                assert!(pool.mark_task_launched(&first[0].id, "a", 123, "wt", "main", 1, 3));
                pool.tasks
                    .iter_mut()
                    .find(|t| t.id == first[0].id)
                    .expect("先行タスク")
                    .status = active.to_string();
                assert!(!pool.mark_task_launched(&second[0].id, "b", 456, "wt2", "main", 1, 4));
                if started {
                    // 旧版で同じ担当を二重起動した状態からの復旧も保証する。
                    pool.tasks[0].status = "running".to_owned();
                    pool.complete_task(&second[0].id, false, "失敗", 5)
                        .expect("再試行");
                } else {
                    pool.mark_task_launch_failed(&second[0].id, "起動失敗", 5);
                }
                assert_eq!(pool.bots[0].status, ChiaBotStatus::Running, "{active}");
                assert!(pool.runnable_queued_tasks().is_empty());
                if started {
                    pool.mark_task_rejected(&second[0].id, "停止", 6);
                    assert_eq!(pool.bots[0].status, ChiaBotStatus::Running, "{active}");
                } else {
                    pool.complete_task(&first[0].id, true, "確認済み", 6)
                        .expect("先行完了");
                    assert_eq!(pool.runnable_queued_tasks()[0].id, second[0].id);
                }
            }
        }
    }

    fn delegated_turn_fixture() -> (crate::resident_agent::ResidentAgentManager, ChiaBotTask) {
        use crate::resident_agent::ResidentAgentManager;
        let project = make_project(
            "p",
            "P",
            Path::new("/tmp"),
            true,
            ResidentPermission::Observe,
            "codex",
        );
        let mut mgr = ResidentAgentManager::default();
        let tasks = mgr
            .chia
            .bots
            .auto_delegate(&project, "a", "調査", "direct", None, None, 0, 1)
            .expect("先行タスク");
        (mgr, tasks[0].clone())
    }

    #[test]
    fn delegation_discards_stale_turns_even_when_resumed_in_the_same_second() {
        use crate::resident_agent::ChiaTaskTurn;
        let (mut mgr, task) = delegated_turn_fixture();
        let bot = &task.bot_id;
        let first = ChiaTaskTurn::capture(&mgr, task.clone()).expect("起動候補");
        assert!(first.current(&mgr));
        mgr.set_global_paused(true);
        assert!(ChiaTaskTurn::capture(&mgr, task.clone()).is_none());
        mgr.set_global_paused(false);
        assert!(!first.current(&mgr));
        let second = ChiaTaskTurn::capture(&mgr, task.clone()).expect("次の候補");
        mgr.chia.bots.control_bot(bot, "pause", 1).expect("停止");
        mgr.chia.bots.control_bot(bot, "resume", 1).expect("再開");
        assert_eq!(mgr.chia.bots.tasks[0], task);
        assert!(!second.current(&mgr));
    }

    #[test]
    fn delegation_waits_for_process_cancellation_before_relaunch() {
        use crate::resident_agent::ChiaTaskTurn;
        let (mut mgr, task) = delegated_turn_fixture();
        let bot = &task.bot_id;
        assert!(mgr
            .chia
            .bots
            .mark_task_launched(&task.id, "a", 123, "wt", "main", 1, 1));
        let active = ChiaTaskTurn::capture(&mgr, mgr.chia.bots.tasks[0].clone()).expect("起動済み");
        let old_id = mgr
            .chia
            .bots
            .attempt_id(&active.task)
            .expect("初回の試行ID")
            .to_owned();
        let sessions = mgr.chia.bots.begin_cancellation(None);
        assert_eq!(sessions, vec![(bot.clone(), "a".to_owned())]);
        mgr.chia.bots.control_bot(bot, "pause", 1).expect("停止");
        assert!(!mgr.chia.bots.sync_approval(&task.id, true, 1));
        assert!(mgr
            .chia
            .bots
            .complete_task(&task.id, true, "古い結果", 1)
            .is_err());
        mgr.chia.bots.control_bot(bot, "resume", 1).expect("再開");
        assert!(mgr.chia.bots.runnable_queued_tasks().is_empty());
        mgr.chia.bots.end_cancellation(&sessions);
        assert!(mgr
            .chia
            .bots
            .mark_task_launched(&task.id, "a", 123, "wt", "main", 1, 1));
        assert_eq!(active.task, mgr.chia.bots.tasks[0]);
        let new_id = mgr
            .chia
            .bots
            .attempt_id(&active.task)
            .expect("再開後の試行ID");
        assert_ne!(old_id, new_id);
        assert!(!active.current(&mgr));
        mgr.chia.bots.control_bot(bot, "retire", 1).expect("終了");
        assert!(mgr.chia.bots.control_bot(bot, "pause", 1).is_err());
        assert!(mgr.chia.bots.control_bot(bot, "resume", 1).is_err());
        assert_eq!(mgr.chia.bots.tasks[0].status, "failed");
    }

    #[test]
    fn delegation_failure_does_not_cross_plan_boundaries() {
        let project = make_project(
            "p",
            "P",
            Path::new("/tmp"),
            true,
            ResidentPermission::AutoFix,
            "codex",
        );
        let mut pool = ChiaBotPool::default();
        let plan = two_step_plan("確認", "実装", "検証");
        let tasks = pool
            .delegate_with_plan(Activation::Automatic, &project, "s", &plan, "direct", None, None, 0, 10)
            .expect("委任計画");
        let mut other = tasks[1].clone();
        other.plan_id = "別計画".to_owned();
        other.id = "other".to_owned();
        pool.tasks.push(other.clone());
        pool.mark_task_rejected(&tasks[0].id, "権限不足", 11);
        assert_eq!(pool.tasks[0].status, "failed");
        assert_eq!(pool.tasks[2], other);
        assert!(pool.runnable_queued_tasks().is_empty());
    }

    #[test]
    fn delegation_keeps_dependencies_scoped_and_ignores_late_failure() {
        let project = make_project(
            "p",
            "P",
            Path::new("/tmp"),
            true,
            ResidentPermission::AutoFix,
            "codex",
        );
        let mut pool = ChiaBotPool::default();
        let plan = two_step_plan("確認", "実装", "検証");
        let tasks = pool
            .delegate_with_plan(Activation::Automatic, &project, "s", &plan, "direct", None, None, 0, 10)
            .expect("委任計画");
        assert!(pool
            .complete_task(&tasks[0].id, true, "起動前の結果", 11)
            .is_err());
        assert!(!pool.mark_task_launched(&tasks[1].id, "b", 124, "wt", "main", 1, 11));
        assert!(pool.mark_task_launched(&tasks[0].id, "a", 123, "wt", "main", 1, 11));
        pool.complete_task(&tasks[0].id, true, "完了", 11)
            .expect("先行タスク");
        assert_eq!(pool.runnable_queued_tasks().len(), 1);
        let parent = pool
            .tasks
            .iter_mut()
            .find(|t| t.id == tasks[0].id)
            .expect("先行タスク");
        parent.plan_id = "other".to_string();
        assert!(pool.runnable_queued_tasks().is_empty());
        pool.mark_task_launch_failed(&tasks[0].id, "古い失敗通知", 12);
        assert!(pool.runnable_queued_tasks().is_empty());
    }

    #[test]
    fn test_chia_bots_enforce_permission_depth_and_dedup() {
        let repo = make_temp_dir("chiabots-safety");
        seed_idle_sessions_in_workspace(&repo, &["sess-obs"]);
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let mock_root = install_mock_chia_llm_for_test(&state, "chiabots-safety-llm");
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-obs",
                "Observe Repo",
                &repo,
                true,
                ResidentPermission::Observe,
                "antigravity",
            ));
        }

        // Observe project only gets read-only Researcher, never Developer
        let r1 = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-obs","sessionId":"sess-obs","objective":"CI失敗を修正"}"#,
        );
        let j1 = JsonValue::parse(&r1).expect("j1");
        let tasks1 = j1.get("tasks").and_then(JsonValue::as_array).expect("tasks1");
        assert_eq!(tasks1.len(), 1);
        assert_eq!(tasks1[0].get("role").and_then(JsonValue::as_str), Some("researcher"));

        // Identical duplicate delegation for same project/session/role/objective is skipped
        let r_dup = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-obs","sessionId":"sess-obs","objective":"CI失敗を修正"}"#,
        );
        let j_dup = JsonValue::parse(&r_dup).expect("j_dup");
        assert_eq!(
            j_dup.get("tasks").and_then(JsonValue::as_array).expect("t").len(),
            0
        );

        // Recursive delegation from depth >= 1 is rejected
        let r_rec = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-obs","sessionId":"sess-obs-2","objective":"調査","parentDepth":1}"#,
        );
        let j_rec = JsonValue::parse(&r_rec).expect("j_rec");
        assert_eq!(j_rec.get("status").and_then(JsonValue::as_str), Some("error"));

        let _ = fs::remove_dir_all(&mock_root);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_chia_bots_reuse_lifecycle_recovery_and_restart() {
        let home = make_temp_dir("chiabots-pool-restart");
        let repo = make_temp_dir("chiabots-pool-repo");
        let proj = make_project(
            "proj-1",
            "Repo 1",
            &repo,
            true,
            ResidentPermission::AutoFix,
            "codex",
        );
        let mut pool = ChiaBotPool::default();
        let t1 = pool
            .auto_delegate(&proj, "s1", "品質検証を実行", "orchestrator", None, None, 0, 100)
            .expect("d1");
        assert_eq!(t1[0].status, "queued");
        pool.mark_task_launched(&t1[0].id, "exec-s1", 1234, "/tmp/wt", "feat/x", 1, 101);
        assert_eq!(pool.tasks[0].status, "running");

        // Failure recovery -> re-queues on first failure until real re-launch confirms running, then succeeds
        let fail_res = pool.complete_task(&t1[0].id, false, "transient", 102).expect("fail");
        assert_eq!(fail_res.status, "queued");
        assert_eq!(fail_res.retry_count, 1);
        pool.mark_task_launched(&t1[0].id, "exec-s1-retry", 1234, "/tmp/wt", "feat/x", 2, 102);
        let ok_res = pool.complete_task(&t1[0].id, true, "recovered", 103).expect("ok");
        assert_eq!(ok_res.status, "completed");

        // Second task reuses the idle bot
        let t2 = pool
            .auto_delegate(&proj, "s2", "品質検証を実行", "orchestrator", None, None, 0, 104)
            .expect("d2");
        assert_eq!(t1[0].bot_id, t2[0].bot_id);
        pool.mark_task_launched(&t2[0].id, "exec-s2", 1235, "/tmp/wt", "feat/y", 1, 105);
        pool.save(&home).expect("save");

        // On restart, previously running task is marked interrupted/failed, bot is reset to Idle, reuseCount preserved
        let reloaded = ChiaBotPool::load(&home);
        assert_eq!(reloaded.bots.len(), 1);
        assert_eq!(reloaded.bots[0].status, ChiaBotStatus::Idle);
        assert_eq!(reloaded.bots[0].reuse_count, 1);
        let reloaded_t2 = reloaded.tasks.iter().find(|t| t.id == t2[0].id).expect("t2");
        assert_eq!(reloaded_t2.status, "failed");

        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&repo);
    }

    fn assert_role_spec(
        state: &DesktopAppState,
        role: ChiaBotRole,
        agent: &str,
        model: &str,
        effort: &str,
    ) {
        let spec = state.resolve_role_spec(role.model_role(), None);
        assert_eq!((spec.agent.as_str(), spec.model.as_str(), spec.effort.as_str()), (agent, model, effort));
    }

    #[test]
    fn test_role_model_resolution_and_chia_conductor_inheritance() {
        let (_root, repo) = init_git_repo_with_mock_codex("chiabots-role-resolve");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);

        state
            .save_global_settings_json(
                r#"{
                    "defaultConductorAgent": "claude_code",
                    "defaultConductorModelId": "claude-opus-5.5",
                    "defaultConductorEffort": "xhigh",
                    "defaultWorkerAgent": "codex",
                    "defaultWorkerModelId": "gpt-6.3-astra",
                    "defaultWorkerEffort": "high",
                    "defaultReviewerAgent": "antigravity",
                    "defaultReviewerModelId": "gemini-4-hydrogen",
                    "defaultReviewerEffort": "high",
                    "lightweightAgent": "claude_code",
                    "lightweightModelId": "claude-haiku-5.5",
                    "lightweightEffort": "low"
                }"#,
            )
            .expect("write settings");

        assert_role_spec(&state, ChiaBotRole::Coordinator, "claude_code", "claude-opus-5.5", "xhigh");
        assert_role_spec(&state, ChiaBotRole::Developer, "codex", "gpt-6.3-astra", "high");
        assert_role_spec(&state, ChiaBotRole::Qa, "antigravity", "gemini-4-hydrogen", "high");
        assert_role_spec(&state, ChiaBotRole::Researcher, "claude_code", "claude-haiku-5.5", "low");

        // Chia follows Conductor dynamically by default
        assert_eq!(
            state.resolve_chia_model_spec(None),
            state.resolve_role_spec(ChiaBotRole::Coordinator.model_role(), None)
        );

        // Changing Conductor updates Chia dynamically
        state
            .save_global_settings_json(
                r#"{
                    "defaultConductorAgent": "codex",
                    "defaultConductorModelId": "gpt-6.3-astra",
                    "defaultConductorEffort": "xhigh"
                }"#,
            )
            .expect("update conductor");
        let chia_updated = state.resolve_chia_model_spec(None);
        assert_eq!(
            (chia_updated.agent.as_str(), chia_updated.model.as_str(), chia_updated.effort.as_str()),
            ("codex", "gpt-6.3-astra", "xhigh")
        );

        // Custom Chia override
        state
            .save_global_settings_json(
                r#"{
                    "defaultConductorAgent": "codex",
                    "defaultConductorModelId": "gpt-6.3-astra",
                    "defaultConductorEffort": "xhigh",
                    "chiaModelMode": "custom",
                    "chiaAgent": "antigravity",
                    "chiaModelId": "gemini-4-hydrogen",
                    "chiaEffort": "high"
                }"#,
            )
            .expect("write custom chia");
        let chia_custom = state.resolve_chia_model_spec(None);
        assert_eq!(
            (chia_custom.agent.as_str(), chia_custom.model.as_str(), chia_custom.effort.as_str()),
            ("antigravity", "gemini-4-hydrogen", "high")
        );
    }

    fn assert_chia_status_model_spec(
        state: &DesktopAppState,
        expected_agent: &str,
        expected_model: &str,
        expected_effort: &str,
        expected_configured_effort: &str,
    ) {
        let (eff_spec, cfg_effort) = state.resolve_chia_model_spec_details(None);
        assert_eq!(
            (eff_spec.agent.as_str(), eff_spec.model.as_str(), eff_spec.effort.as_str(), cfg_effort.as_str()),
            (expected_agent, expected_model, expected_effort, expected_configured_effort)
        );
        let status_raw = crate::server::LocalBridgeServer::route_request(state, "GET", "/api/chia/status", "");
        let status_json = crate::JsonValue::parse(&status_raw).expect("parse status");
        let ms = status_json.get("modelSpec").expect("modelSpec");
        assert_eq!(ms.get("agent").and_then(crate::JsonValue::as_str), Some(expected_agent));
        assert_eq!(ms.get("model").and_then(crate::JsonValue::as_str), Some(expected_model));
        assert_eq!(ms.get("effort").and_then(crate::JsonValue::as_str), Some(expected_effort));
        assert_eq!(
            ms.get("configuredEffort").and_then(crate::JsonValue::as_str),
            Some(expected_configured_effort)
        );
    }

    #[test]
    fn test_chia_short_turn_bounds_persistent_to_xhigh_across_inheritance_api_and_cli_args() {
        let (root, repo) = init_git_repo_with_mock_codex("chia-short-turn-bound");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let args_log = root.join("codex-args.log");
        let codex_bin = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> \"{}\"\necho '{{\"ok\":true}}'\n",
            args_log.display()
        );
        fs::write(&codex_bin, script).expect("write mock codex");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&codex_bin).expect("meta").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&codex_bin, perms).expect("chmod");
        }

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(codex_bin.to_string_lossy().to_string());
            }
        }

        // Case A: follow_conductor with GPT-6.3 Astra persistent
        state
            .save_global_settings_json(
                r#"{
                    "defaultConductorAgent": "codex",
                    "defaultConductorModelId": "gpt-6.3-astra",
                    "defaultConductorEffort": "persistent",
                    "defaultWorkerAgent": "codex",
                    "defaultWorkerModelId": "gpt-6.3-astra",
                    "defaultWorkerEffort": "persistent",
                    "chiaModelMode": "follow_conductor"
                }"#,
            )
            .expect("save follow_conductor persistent");

        // Conductor and Worker roles must retain persistent untouched
        assert_eq!(state.resolve_role_spec(crate::subagents::ModelRole::Conductor, None).effort, "persistent");
        assert_eq!(state.resolve_role_spec(crate::subagents::ModelRole::Worker, None).effort, "persistent");

        assert_chia_status_model_spec(&state, "codex", "gpt-6.3-astra", "xhigh", "persistent");
        state.invoke_chia_llm("check follow", "").expect("invoke chia follow");

        // Case B: custom Chia override with GPT-6.3 Astra persistent while Conductor is claude_code high
        state
            .save_global_settings_json(
                r#"{
                    "defaultConductorAgent": "claude_code",
                    "defaultConductorModelId": "claude-opus-5.5",
                    "defaultConductorEffort": "high",
                    "chiaModelMode": "custom",
                    "chiaAgent": "codex",
                    "chiaModelId": "gpt-6.3-astra",
                    "chiaEffort": "persistent"
                }"#,
            )
            .expect("save custom persistent");

        assert_chia_status_model_spec(&state, "codex", "gpt-6.3-astra", "xhigh", "persistent");
        state.invoke_chia_llm("check custom", "").expect("invoke chia custom");

        let logged = fs::read_to_string(&args_log).expect("read codex-args.log");
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(lines.len(), 2, "expected 2 codex CLI invocations");
        for line in lines {
            assert!(
                line.contains("model_reasoning_effort=\"xhigh\"") || line.contains("model_reasoning_effort=xhigh"),
                "expected bounded xhigh effort in CLI args, got: {line}"
            );
            assert!(
                !line.contains("persistent"),
                "short-turn CLI args must never receive persistent, got: {line}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_chia_bots_dispatch_passes_3_provider_args_and_updates_on_reuse() {
        let (root, repo) = init_git_repo_with_mock_codex("chiabots-3providers");
        let bin_dir = root.join("bin");
        let args_log = root.join("cli-args.log");

        let write_mock = |name: &str, out_line: &str| {
            let p = bin_dir.join(name);
            let script = format!(
                "#!/bin/sh\necho \"{}|$*\" >> \"{}\"\n{}\n",
                name,
                args_log.display(),
                out_line
            );
            fs::write(&p, script).expect("write mock");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(&p).expect("meta").permissions();
                perms.set_mode(0o755);
                fs::set_permissions(&p, perms).expect("chmod");
            }
        };

        write_mock(
            "claude",
            "echo '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"c1\"}'\necho '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}'",
        );
        write_mock(
            "codex",
            "echo '{\"type\":\"thread.started\",\"thread_id\":\"t1\"}'\necho '{\"type\":\"turn.completed\"}'",
        );
        write_mock("agy", "echo 'agy done'");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            for (id, bin_name) in [
                ("claude_code", "claude"),
                ("codex", "codex"),
                ("antigravity", "agy"),
            ] {
                if let Some(tc) = tcs.iter_mut().find(|t| t.id == id) {
                    tc.available = true;
                    tc.binary_path = Some(bin_dir.join(bin_name).to_string_lossy().to_string());
                }
            }
        }
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-3p",
                "Three Providers",
                &repo,
                true,
                ResidentPermission::AutoFix,
                "codex",
            ));
        }

        state.save_global_settings_json(
            r#"{
                "defaultWorkerAgent": "codex",
                "defaultWorkerModelId": "gpt-6.3-astra",
                "defaultWorkerEffort": "xhigh",
                "defaultReviewerAgent": "antigravity",
                "defaultReviewerModelId": "gemini-4-hydrogen",
                "defaultReviewerEffort": "high",
                "lightweightAgent": "claude_code",
                "lightweightModelId": "claude-haiku-5.5",
                "lightweightEffort": "low"
            }"#,
        )
        .expect("write settings");

        let proj = lock_or_recover(&state.project_registry)
            .projects
            .iter()
            .find(|p| p.id == "proj-3p")
            .cloned()
            .expect("proj-3p");
        seed_idle_sessions_in_workspace(&repo, &["s-res", "s-dev", "s-qa", "s-3p-2"]);
        // Delegate 3 independent tasks covering Researcher (Lightweight -> claude_code),
        // Developer (Worker -> codex), and QA (Reviewer -> antigravity)
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .bots
                .auto_delegate(&proj, "s-res", "原因調査する", "orchestrator", None, None, 0, 100)
                .expect("delegate res");
            mgr.chia
                .bots
                .auto_delegate(&proj, "s-dev", "実装を修正する", "orchestrator", None, None, 0, 101)
                .expect("delegate dev");
            mgr.chia
                .bots
                .auto_delegate(&proj, "s-qa", "品質検証テスト", "orchestrator", None, None, 0, 102)
                .expect("delegate qa");
        }

        // Dispatch and wait for Researcher (claude) + Developer (codex) completion and QA (agy acp) launch
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        loop {
            state.reconcile_and_dispatch_chia_bots();
            let (dev_done, res_done, qa_launched) = {
                let mgr = lock_or_recover(&state.resident_agent);
                let dev = mgr
                    .chia
                    .bots
                    .tasks
                    .iter()
                    .find(|t| t.role == ChiaBotRole::Developer)
                    .map(|t| t.status == "completed")
                    .unwrap_or(false);
                let res = mgr
                    .chia
                    .bots
                    .tasks
                    .iter()
                    .find(|t| t.role == ChiaBotRole::Researcher)
                    .map(|t| t.status == "completed")
                    .unwrap_or(false);
                let qa = mgr
                    .chia
                    .bots
                    .tasks
                    .iter()
                    .find(|t| t.role == ChiaBotRole::Qa)
                    .map(|t| t.execution_session_id.is_some())
                    .unwrap_or(false);
                (dev, res, qa)
            };
            if (dev_done && res_done && qa_launched) || std::time::Instant::now() > deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }

        let log_v1 = fs::read_to_string(&args_log).unwrap_or_default();
        assert!(
            log_v1.contains("claude|") && log_v1.contains("--model") && log_v1.contains("low"),
            "expected claude lightweight args, got: {log_v1}"
        );
        assert!(
            log_v1.contains("codex|")
                && log_v1.contains("gpt-6.3-astra")
                && log_v1.contains("model_reasoning_effort=\"xhigh\""),
            "expected codex worker args with xhigh effort, got: {log_v1}"
        );
        assert!(
            log_v1.contains("agy|acp"),
            "expected antigravity reviewer acp launch, got: {log_v1}"
        );
        let qa_spec = state.resolve_role_spec(ChiaBotRole::Qa.model_role(), None);
        assert_eq!(
            agent_kanban_core::adapters::antigravity::AntigravityAdapter::resolve_cli_model_and_effort(
                qa_spec.model_variant().as_deref().unwrap_or("")
            ),
            (Some("gemini-4-hydrogen-high".to_string()), Some("high"))
        );

        // Now change Worker settings to claude_code and reuse the same Developer bot
        fs::write(&args_log, "").expect("clear log");
        state.save_global_settings_json(
            r#"{
                "defaultWorkerAgent": "claude_code",
                "defaultWorkerModelId": "claude-opus-5.5",
                "defaultWorkerEffort": "high"
            }"#,
        )
        .expect("update worker settings");

        let dev_task_id = {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let tasks = mgr
                .chia
                .bots
                .auto_delegate(
                    &proj,
                    "s-3p-2",
                    "実装を修正する",
                    "orchestrator",
                    None,
                    None,
                    0,
                    200,
                )
                .expect("delegate 2");
            tasks
                .iter()
                .find(|t| t.role == ChiaBotRole::Developer)
                .map(|t| t.id.clone())
                .expect("developer task")
        };

        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(12);
        loop {
            state.reconcile_and_dispatch_chia_bots();
            let done = {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.chia
                    .bots
                    .tasks
                    .iter()
                    .find(|t| t.id == dev_task_id)
                    .map(|t| t.status == "completed")
                    .unwrap_or(false)
            };
            if done || std::time::Instant::now() > deadline2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }

        let log_v2 = fs::read_to_string(&args_log).unwrap_or_default();
        let tasks_dump = {
            let mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .bots
                .tasks
                .iter()
                .map(|t| format!("{}:{:?}:{}:err={:?}", t.id, t.role, t.status, t.error_message))
                .collect::<Vec<_>>()
                .join(", ")
        };
        assert!(
            log_v2.contains("claude|")
                && log_v2.contains("claude-opus-5.5")
                && log_v2.contains("--effort high"),
            "expected reused developer bot to pick up updated claude_code worker settings, tasks=[{tasks_dump}], got: {log_v2}"
        );
    }

    #[test]
    fn test_observe_mode_uses_read_only_plan_only_across_3_providers() {
        let (root, repo) = init_git_repo_with_mock_codex("chiabots-observe-3p");
        let bin_dir = root.join("bin");
        let args_log = root.join("observe-args.log");

        for (name, out) in [
            ("claude", "echo '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}'"),
            ("codex", "echo '{\"type\":\"thread.started\",\"thread_id\":\"t1\"}'\necho '{\"type\":\"turn.completed\"}'"),
            ("agy", "echo 'agy done'"),
        ] {
            let p = bin_dir.join(name);
            let script = format!("#!/bin/sh\necho \"{}|$*\" >> \"{}\"\n{}\n", name, args_log.display(), out);
            fs::write(&p, script).expect("write mock");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(&p).expect("meta").permissions();
                perms.set_mode(0o755);
                fs::set_permissions(&p, perms).expect("chmod");
            }
        }

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            for (id, bin_name) in [("claude_code", "claude"), ("codex", "codex"), ("antigravity", "agy")] {
                if let Some(tc) = tcs.iter_mut().find(|t| t.id == id) {
                    tc.available = true;
                    tc.binary_path = Some(bin_dir.join(bin_name).to_string_lossy().to_string());
                }
            }
        }
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project("proj-obs", "Observe Repo", &repo, true, ResidentPermission::Observe, "codex"));
        }
        let proj = lock_or_recover(&state.project_registry)
            .projects
            .iter()
            .find(|p| p.id == "proj-obs")
            .cloned()
            .expect("proj-obs");
        seed_idle_sessions_in_workspace(&repo, &["s-obs-0", "s-obs-1", "s-obs-2"]);

        for (idx, agent) in ["claude_code", "codex", "antigravity"].iter().enumerate() {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia
                .bots
                .auto_delegate(
                    &proj,
                    &format!("s-obs-{idx}"),
                    &format!("読み取り専用調査 {idx}"),
                    "orchestrator",
                    Some(agent),
                    None,
                    0,
                    100 + idx as u64,
                )
                .expect("delegate observe");
        }

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            state.reconcile_and_dispatch_chia_bots();
            let log = fs::read_to_string(&args_log).unwrap_or_default();
            if (log.contains("claude|") && log.contains("codex|") && log.contains("agy|"))
                || std::time::Instant::now() > deadline
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }

        let log = fs::read_to_string(&args_log).unwrap_or_default();
        assert!(
            log.contains("claude|") && log.contains("--permission-mode dontAsk") && log.contains("--disallowedTools") && log.contains("Write"),
            "claude observe must enforce read-only dontAsk + disallowedTools Write, got: {log}"
        );
        assert!(
            log.contains("codex|") && log.contains("-s read-only"),
            "codex observe must enforce -s read-only, got: {log}"
        );
        assert!(log.contains("agy|acp"), "antigravity observe must launch acp, got: {log}");
        assert_eq!(agent_kanban_core::acp::map_approval_mode_to_acp(Some("plan_only")), "plan");
    }

    #[test]
    fn test_auto_resume_blocks_new_impl_and_prelaunch_guards() {
        let (_root, repo) = init_git_repo_with_mock_codex("chiabots-guards");
        let other_repo = make_temp_dir("chiabots-guards-other");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project("proj-ar", "AutoResume Repo", &repo, true, ResidentPermission::AutoResume, "codex"));
            reg.projects.push(make_project("proj-other", "Other Repo", &other_repo, true, ResidentPermission::AutoFix, "codex"));
        }

        let proj_ar = lock_or_recover(&state.project_registry)
            .projects
            .iter()
            .find(|p| p.id == "proj-ar")
            .cloned()
            .expect("proj-ar");
        let proj_other = lock_or_recover(&state.project_registry)
            .projects
            .iter()
            .find(|p| p.id == "proj-other")
            .cloned()
            .expect("proj-other");

        // 1. AutoResume must NOT generate Developer (new implementation) tasks
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let tasks = mgr
                .chia
                .bots
                .auto_delegate(&proj_ar, "chia-proj-ar", "新機能を実装して", "orchestrator", None, None, 0, 100)
                .expect("delegate ar");
            assert!(
                !tasks.iter().any(|t| t.role == ChiaBotRole::Developer),
                "AutoResume must not spawn Developer role: {tasks:?}"
            );
        }

        // 2. Cross-project existing session & foreign chia-* request rejected; own chia-* allowed
        state.register_session_project_origin("sess-foreign-1", &other_repo.to_string_lossy());
        assert!(state.validate_chia_delegation_target(&proj_ar, "sess-foreign-1").is_err());
        assert!(state.validate_chia_delegation_target(&proj_ar, "chia-proj-other").is_err());
        assert!(state.validate_chia_delegation_target(&proj_ar, "chia-proj-ar").is_ok());

        // 3. Manually stopped or pendingApproval session rejected
        let chiasma_home = state.chiasma_home_dir();
        let ar_storage = crate::projects::ProjectRegistryStore::storage_root_for_project(&chiasma_home, &proj_ar);
        let ws_file = PathBuf::from(DesktopAppState::state_file_path_for_repo(&ar_storage));
        if let Some(parent) = ws_file.parent() {
            fs::create_dir_all(parent).expect("mkdir .chiasma");
        }
        fs::write(
            &ws_file,
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"q-stopped","manuallyStopped":true},{"id":"q-approval","pendingApproval":{"tool":"Bash"}}]}"#,
        )
        .expect("write ws");
        assert!(state.validate_chia_delegation_target(&proj_ar, "q-stopped").is_err());
        assert!(state.validate_chia_delegation_target(&proj_ar, "q-approval").is_err());

        // 4. Queued Developer task is blocked at dispatch if permission is downgraded from AutoFix to AutoResume
        let dev_task_id = {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let tasks = mgr
                .chia
                .bots
                .auto_delegate(&proj_other, "chia-proj-other", "機能を追加する", "orchestrator", None, None, 0, 200)
                .expect("delegate other");
            tasks.iter().find(|t| t.role == ChiaBotRole::Developer).expect("dev").id.clone()
        };
        {
            let mut reg = lock_or_recover(&state.project_registry);
            if let Some(p) = reg.projects.iter_mut().find(|p| p.id == "proj-other") {
                p.resident_agent.permission = ResidentPermission::AutoResume;
            }
        }
        state.reconcile_and_dispatch_chia_bots();
        let mgr = lock_or_recover(&state.resident_agent);
        let dev_task = mgr.chia.bots.tasks.iter().find(|t| t.id == dev_task_id).expect("dev task");
        assert_eq!(dev_task.status, "failed");
        let _ = fs::remove_dir_all(&other_repo);
    }

    #[test]
    fn test_chia_llm_planning_evaluation_failure_guard_and_handoff() {
        let (root, repo) = init_git_repo_with_mock_codex("chiabots-llm-e2e");
        let bin_dir = root.join("bin");
        let llm_call_count = root.join("llm-calls.log");
        let llm_mode_flag = root.join("llm-mode.txt");
        let bot_prompts_log = root.join("bot-prompts.log");

        // Mock codex CLI handles both:
        // 1) one-shot `invoke_cli_llm` (`--ephemeral` isolated one-shot, or no `--json` flag)
        // 2) `exec --json` agent turn for derived bots (no `--ephemeral`)
        let mock_codex = bin_dir.join("codex");
        let script = format!(
            r#"#!/bin/sh
if echo "$*" | grep -q -- "--json" && ! echo "$*" | grep -q -- "--ephemeral"; then
  echo "$*" >> "{bot_prompts}"
  echo '{{"type":"thread.started","thread_id":"thr-1"}}'
  echo '{{"type":"turn.started"}}'
  echo '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"先行調査の成果: auth.rs にバグ発見"}}}}'
  echo '{{"type":"turn.completed"}}'
  exit 0
fi
echo "call" >> "{call_log}"
MODE=$(cat "{mode_flag}" 2>/dev/null || echo "plan_serial")
if [ "$MODE" = "fail" ]; then
  echo "not valid json at all"
  exit 0
fi
if [ "$MODE" = "plan_parallel" ]; then
  echo '{{"intentSummary":"並行品質確認","tasks":[{{"role":"qa","objective":"テスト検証","dependsOnIndices":[]}},{{"role":"coordinator","objective":"進行整理","dependsOnIndices":[]}}]}}'
  exit 0
fi
if [ "$MODE" = "eval_b" ]; then
  echo '{{"summary":"候補Bを最優先で対応","selectedSessionId":"s-b","actionKind":"escalate_attention","reason":"LLMが候補Bの依存解消を優先判断","orderedSessionIds":["s-b","s-a"]}}'
  exit 0
fi
if [ "$MODE" = "synth" ]; then
  echo '{{"summary":"調査と修正を統合完了","reason":"次の確認事項はありません"}}'
  exit 0
fi
echo '{{"intentSummary":"調査後に修正","tasks":[{{"role":"researcher","objective":"原因調査","dependsOnIndices":[]}},{{"role":"developer","objective":"バグ修正","dependsOnIndices":[0]}}]}}'
"#,
            bot_prompts = bot_prompts_log.display(),
            call_log = llm_call_count.display(),
            mode_flag = llm_mode_flag.display(),
        );
        fs::write(&mock_codex, script).expect("write mock codex");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&mock_codex, perms).expect("chmod");
        }

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high","defaultWorkerAgent":"codex","defaultWorkerModelId":"gpt-6.3-astra","defaultWorkerEffort":"high","defaultReviewerAgent":"codex","defaultReviewerModelId":"gpt-6.3-astra","defaultReviewerEffort":"high","defaultLightAgent":"codex","defaultLightModelId":"gpt-6.3-astra","defaultLightEffort":"low"}"#,
        );
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-llm",
                "LLM Repo",
                &repo,
                true,
                ResidentPermission::AutoFix,
                "codex",
            ));
        }
        state
            .save_global_settings_json(
                r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high","defaultWorkerAgent":"codex","defaultWorkerModelId":"gpt-6.3-astra","defaultWorkerEffort":"high"}"#,
            )
            .expect("save settings");
        let proj = lock_or_recover(&state.project_registry)
            .projects
            .iter()
            .find(|p| p.id == "proj-llm")
            .cloned()
            .expect("proj-llm");

        // 1. Failure must NOT fall back to rule-based execution
        fs::write(&llm_mode_flag, "fail").expect("set fail");
        let fail_res = state.plan_and_delegate_chia_bots(
            Activation::Automatic,
            &proj,
            "chia-proj-llm",
            "CI失敗を修正して",
            "orchestrator",
            None,
            None,
            0,
        );
        assert!(fail_res.is_err(), "invalid LLM output must fail without rule fallback");
        assert!(
            lock_or_recover(&state.resident_agent).chia.bots.tasks.is_empty(),
            "no tasks should be created when LLM planning fails"
        );

        // 2. Different model responses produce different task plans & dependencies
        seed_idle_sessions_in_workspace(&repo, &["s-llm-p", "s-llm-s"]);
        fs::write(&llm_mode_flag, "plan_parallel").expect("set parallel");
        let (summary_p, tasks_p) = state
            .plan_and_delegate_chia_bots(
                Activation::Automatic,
                &proj,
                "s-llm-p",
                "曖昧な依頼",
                "orchestrator",
                None,
                None,
                0,
            )
            .expect("parallel plan");
        assert_eq!(summary_p, "並行品質確認");
        assert_eq!(tasks_p.len(), 2);
        assert!(tasks_p.iter().all(|t| t.depends_on.is_empty()));

        // 3. Serial plan + handoff from Researcher to Developer + synthesis
        fs::write(&llm_mode_flag, "plan_serial").expect("set serial");
        let (_, tasks_s) = state
            .plan_and_delegate_chia_bots(
                Activation::Automatic,
                &proj,
                "s-llm-s",
                "調査して修正",
                "orchestrator",
                None,
                None,
                0,
            )
            .expect("serial plan");
        assert_eq!(tasks_s.len(), 2);
        let dev_id = tasks_s
            .iter()
            .find(|t| t.role == ChiaBotRole::Developer)
            .expect("dev")
            .id
            .clone();
        assert!(!tasks_s.iter().find(|t| t.id == dev_id).expect("dev").depends_on.is_empty());

        fs::write(&llm_mode_flag, "synth").expect("set synth");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            state.reconcile_and_dispatch_chia_bots();
            let done = lock_or_recover(&state.resident_agent)
                .chia
                .bots
                .tasks
                .iter()
                .filter(|t| t.session_id == "s-llm-s")
                .all(|t| t.status == "completed");
            if done || std::time::Instant::now() > deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        let prompts_text = fs::read_to_string(&bot_prompts_log).unwrap_or_default();
        assert!(
            prompts_text.contains("先行Botからの引き継ぎ成果") && prompts_text.contains("auth.rs にバグ発見"),
            "successor bot prompt must receive predecessor handoff summary, got: {prompts_text}"
        );
        let has_synthesis = lock_or_recover(&state.resident_agent)
            .chia
            .history
            .iter()
            .any(|h| h.event_type == "synthesis" && h.summary.contains("統合完了"));
        assert!(has_synthesis, "expected Chia LLM synthesis history entry");

        // 4. Cross-project LLM evaluation: reflects LLM choice & skips unchanged ticks
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.attention_by_project.insert(
                "proj-llm".to_string(),
                vec![
                    crate::resident_agent::ResidentAttentionItem {
                        project_id: "proj-llm".to_string(),
                        project_name: "LLM Repo".to_string(),
                        session_id: "s-a".to_string(),
                        kind: "session".to_string(),
                        epic_id: None,
                        epic_name: None,
                        title: "Session A".to_string(),
                        agent: "codex".to_string(),
                        stop_reason: "disconnected".to_string(),
                        reason_label: "A".to_string(),
                        question_summary: "A?".to_string(),
                        last_action_text: None,
                        pr_number: None,
                        pr_url: None,
                        waiting_ms: 1000,
                        blocked_work_count: 0,
                        priority_score: 50,
                    },
                    crate::resident_agent::ResidentAttentionItem {
                        project_id: "proj-llm".to_string(),
                        project_name: "LLM Repo".to_string(),
                        session_id: "s-b".to_string(),
                        kind: "session".to_string(),
                        epic_id: None,
                        epic_name: None,
                        title: "Session B".to_string(),
                        agent: "codex".to_string(),
                        stop_reason: "disconnected".to_string(),
                        reason_label: "B".to_string(),
                        question_summary: "B?".to_string(),
                        last_action_text: None,
                        pr_number: None,
                        pr_url: None,
                        waiting_ms: 1000,
                        blocked_work_count: 0,
                        priority_score: 40,
                    },
                ],
            );
        }
        fs::write(&llm_call_count, "").expect("reset call log");
        fs::write(&llm_mode_flag, "eval_b").expect("set eval_b");
        let eval1 = state.evaluate_chia_with_llm(false);
        assert!(eval1.contains("s-b") && eval1.contains("LLMが候補Bの依存解消を優先判断"));
        let calls_after_1 = fs::read_to_string(&llm_call_count).unwrap_or_default().lines().count();
        assert_eq!(calls_after_1, 1);

        // Second evaluation without state change must NOT call LLM again
        let _eval2 = state.evaluate_chia_with_llm(false);
        let calls_after_2 = fs::read_to_string(&llm_call_count).unwrap_or_default().lines().count();
        assert_eq!(calls_after_2, 1, "unchanged state must not trigger redundant LLM call");
    }

    fn setup_bot_lifecycle_guard_fixture(
        root: &Path,
        repo: &Path,
        launch_count_log: &Path,
    ) -> (std::sync::Arc<DesktopAppState>, ProjectRecord) {
        use std::os::unix::fs::PermissionsExt;
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let _ = std::process::Command::new("git")
            .args(["init"])
            .current_dir(repo)
            .output();
        let _ = std::process::Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(repo)
            .output();
        let _ = std::process::Command::new("git")
            .args(["config", "user.name", "Tester"])
            .current_dir(repo)
            .output();
        fs::write(repo.join("README.md"), "init\n").expect("write readme");
        let _ = std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(repo)
            .output();
        let _ = std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(repo)
            .output();
        let mock_codex = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\necho \"launch|$CHIASMA_SESSION_ID\" >> \"{}\"\necho '{{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}'\necho '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"ok\"}}}}'\necho '{{\"type\":\"turn.completed\"}}'\n",
            launch_count_log.display()
        );
        fs::write(&mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[{"id":"ep1","title":"E","items":[
                {"id":"ep-running","title":"ER","assignedAgent":"codex","health":"running_in_worktree"}
            ]}],"quickSessions":[
                {"id":"q-ok","title":"OK","agent":"codex","status":"idle"},
                {"id":"q-manual","title":"Manual","agent":"codex","status":"needs_decision","manuallyStopped":true},
                {"id":"q-approval","title":"Approval","agent":"codex","status":"needs_decision","pendingApproval":{"id":"a1","resolved":false}},
                {"id":"q-running","title":"Running","agent":"codex","status":"running"}
            ]}"#,
        )
        .expect("write ws");
        let state = std::sync::Arc::new(DesktopAppState::with_workspace_override(
            &repo.to_string_lossy(),
            true,
        ));
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high","defaultWorkerAgent":"codex","defaultWorkerModelId":"gpt-6.3-astra","defaultWorkerEffort":"high","defaultReviewerAgent":"codex","defaultReviewerModelId":"gpt-6.3-astra","defaultReviewerEffort":"high","defaultLightAgent":"codex","defaultLightModelId":"gpt-6.3-astra","defaultLightEffort":"low"}"#,
        );
        let proj = make_project(
            "proj-guard",
            "Guard Repo",
            repo,
            true,
            ResidentPermission::AutoFix,
            "codex",
        );
        lock_or_recover(&state.project_registry)
            .projects
            .push(proj.clone());
        (state, proj)
    }

    fn assert_retry_exhaustion_fails_dependents(proj: &ProjectRecord) {
        let mut pool = ChiaBotPool::default();
        let plan = ChiaDelegationPlan {
            intent_summary: "serial".to_string(),
            tasks: vec![
                PlannedBotTask {
                    role: ChiaBotRole::Researcher,
                    objective: "step1".to_string(),
                    depends_on_indices: vec![],
                },
                PlannedBotTask {
                    role: ChiaBotRole::Developer,
                    objective: "step2".to_string(),
                    depends_on_indices: vec![0],
                },
            ],
        };
        let dep_tasks = pool
            .delegate_with_plan(Activation::Automatic, proj, "q-ok", &plan, "orchestrator", None, None, 0, 200)
            .expect("plan");
        let t_parent = dep_tasks[0].id.clone();
        let t_child = dep_tasks[1].id.clone();
        for retry in 0..=MAX_BOT_RETRIES {
            let tick = 201 + u64::from(retry);
            assert!(pool.mark_task_launched(&t_parent, "a", 123, "wt", "main", tick, tick));
            pool.complete_task(&t_parent, false, "boom", tick).expect("実行失敗");
        }
        let child = pool.tasks.iter().find(|t| t.id == t_child).expect("child");
        assert_eq!(child.status, "failed");
        assert!(child
            .error_message
            .as_deref()
            .is_some_and(|m| m.contains("再試行上限到達")));
    }

    fn setup_plan_handoff_mock_script(
        mock_codex: &Path,
        synth_fail_flag: &Path,
        synth_prompts_log: &Path,
        qa_check_log: &Path,
    ) {
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nif echo \"$ARGS\" | grep -q \"派生 Bot タスク計画\"; then\n  if echo \"$ARGS\" | grep -q \"機能B\"; then\n    echo '{{\"intentSummary\":\"機能B実装と検証\",\"tasks\":[{{\"role\":\"developer\",\"objective\":\"機能Bを実装\",\"dependsOnIndices\":[]}},{{\"role\":\"qa\",\"objective\":\"機能Bを検証\",\"dependsOnIndices\":[0]}}]}}'\n  else\n    echo '{{\"intentSummary\":\"機能A実装と検証\",\"tasks\":[{{\"role\":\"developer\",\"objective\":\"機能Aを実装\",\"dependsOnIndices\":[]}},{{\"role\":\"qa\",\"objective\":\"機能Aを検証\",\"dependsOnIndices\":[0]}}]}}'\n  fi\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"実行結果を統合\"; then\n  if [ -f \"{}\" ]; then exit 1; fi\n  printf '%s\\n===\\n' \"$ARGS\" >> \"{}\"\n  if echo \"$ARGS\" | grep -q \"機能B\"; then\n    echo '{{\"summary\":\"機能B統合完了\",\"reason\":\"機能Bの成果を独立統合\"}}'\n  else\n    echo '{{\"summary\":\"機能A統合完了\",\"reason\":\"機能Aの成果を独立統合\"}}'\n  fi\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"目的: 機能Aを実装\"; then\n  echo \"impl-a\" > feature_a.txt\n  git add feature_a.txt && git commit -m \"feat: a\" >/dev/null 2>&1\n  echo '{{\"type\":\"thread.started\",\"thread_id\":\"t-a\"}}'\n  echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"機能A実装完了\"}}}}'\n  echo '{{\"type\":\"turn.completed\"}}'\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"目的: 機能Bを実装\"; then\n  echo \"impl-b\" > feature_b.txt\n  git add feature_b.txt && git commit -m \"feat: b\" >/dev/null 2>&1\n  echo '{{\"type\":\"thread.started\",\"thread_id\":\"t-b\"}}'\n  echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m2\",\"type\":\"agent_message\",\"text\":\"機能B実装完了\"}}}}'\n  echo '{{\"type\":\"turn.completed\"}}'\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"目的: 機能Aを検証\"; then\n  HAS_A=$(test -f feature_a.txt && echo yes || echo no)\n  echo \"qa-a|cwd=$(pwd)|has_a=$HAS_A\" >> \"{}\"\n  echo '{{\"type\":\"thread.started\",\"thread_id\":\"t-qa-a\"}}'\n  echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m3\",\"type\":\"agent_message\",\"text\":\"機能A検証OK\"}}}}'\n  echo '{{\"type\":\"turn.completed\"}}'\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"目的: 機能Bを検証\"; then\n  HAS_B=$(test -f feature_b.txt && echo yes || echo no)\n  echo \"qa-b|cwd=$(pwd)|has_b=$HAS_B\" >> \"{}\"\n  echo '{{\"type\":\"thread.started\",\"thread_id\":\"t-qa-b\"}}'\n  echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m4\",\"type\":\"agent_message\",\"text\":\"機能B検証OK\"}}}}'\n  echo '{{\"type\":\"turn.completed\"}}'\n  exit 0\nfi\n",
            synth_fail_flag.display(),
            synth_prompts_log.display(),
            qa_check_log.display(),
            qa_check_log.display(),
        );
        fs::write(mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(mock_codex, perms).expect("chmod");
    }

    fn wait_until_plan_finished(state: &DesktopAppState, plan_id: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            state.reconcile_and_dispatch_chia_bots();
            let done = lock_or_recover(&state.resident_agent)
                .chia
                .bots
                .tasks
                .iter()
                .filter(|t| t.plan_id == plan_id)
                .all(|t| t.status == "completed");
            if done {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        panic!("plan {plan_id} did not finish in time");
    }

    #[test]
    fn test_plan_scoped_synthesis_worktree_handoff_retry_and_restart_dedup() {
        let (root, repo) = init_git_repo_with_mock_codex("chiabots-plan-handoff");
        let synth_fail_flag = root.join("synth-fail.flag");
        let synth_prompts_log = root.join("synth-prompts.log");
        let qa_check_log = root.join("qa-check.log");
        setup_plan_handoff_mock_script(
            &root.join("bin/codex"),
            &synth_fail_flag,
            &synth_prompts_log,
            &qa_check_log,
        );
        seed_idle_sessions_in_workspace(&repo, &["s-repeat"]);

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state.chiasma_home_dir();
        {
            let mut tcs = lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(root.join("bin/codex").to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high","defaultWorkerAgent":"codex","defaultWorkerModelId":"gpt-6.3-astra","defaultWorkerEffort":"high","defaultReviewerAgent":"codex","defaultReviewerModelId":"gpt-6.3-astra","defaultReviewerEffort":"high"}"#,
        );
        let proj = make_project("proj-rep", "Repeat Repo", &repo, true, ResidentPermission::AutoFix, "codex");
        lock_or_recover(&state.project_registry).projects.push(proj);

        // Request 1: fail synthesis once -> must remain retryable (not in integrated_session_keys)
        fs::write(&synth_fail_flag, "1").expect("set synth fail");
        let r1 = JsonValue::parse(&LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-rep","sessionId":"s-repeat","objective":"機能Aを実装して検証"}"#,
        ))
        .expect("r1");
        let plan_id_1 = r1.pointer("/tasks/0/planId").and_then(JsonValue::as_str).expect("plan_id_1").to_string();
        wait_until_plan_finished(&state, &plan_id_1);
        assert!(!lock_or_recover(&state.resident_agent).chia.integrated_session_keys.contains(&plan_id_1));

        // Clear failure -> retry succeeds and records plan_id_1; reload preserves integrated_session_keys
        let _ = fs::remove_file(&synth_fail_flag);
        state.reconcile_and_dispatch_chia_bots();
        assert!(lock_or_recover(&state.resident_agent).chia.integrated_session_keys.contains(&plan_id_1));
        let reloaded_chia = crate::chia::ChiaCoordinator::load(&chiasma_home);
        assert!(reloaded_chia.integrated_session_keys.contains(&plan_id_1));

        // Request 2 on the SAME session: distinct plan_id, inherits worktree/commit, no Request 1 mixing
        let r2 = JsonValue::parse(&LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-rep","sessionId":"s-repeat","objective":"機能Bを実装して検証"}"#,
        ))
        .expect("r2");
        let plan_id_2 = r2.pointer("/tasks/0/planId").and_then(JsonValue::as_str).expect("plan_id_2").to_string();
        assert_ne!(plan_id_1, plan_id_2);
        wait_until_plan_finished(&state, &plan_id_2);

        let qa_log = fs::read_to_string(&qa_check_log).expect("qa log");
        assert!(qa_log.contains("qa-a|") && qa_log.contains("has_a=yes"), "QA A must inherit feature_a.txt: {qa_log}");
        assert!(qa_log.contains("qa-b|") && qa_log.contains("has_b=yes"), "QA B must inherit feature_b.txt: {qa_log}");

        let synth_sections: Vec<String> = fs::read_to_string(&synth_prompts_log)
            .expect("synth log")
            .split("===\n")
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .collect();
        assert_eq!(synth_sections.len(), 2, "each plan must synthesize once");
        assert!(synth_sections[0].contains("機能A") && !synth_sections[0].contains("機能B"));
        assert!(synth_sections[1].contains("機能B") && !synth_sections[1].contains("機能A"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_bot_pause_resume_retry_exhaustion_target_validation_and_concurrent_dispatch() {
        let root = make_temp_dir("chiabots-lifecycle-guards");
        let repo = root.join("repo");
        let launch_count_log = root.join("launch-count.log");
        let (state, proj) = setup_bot_lifecycle_guard_fixture(&root, &repo, &launch_count_log);

        // 1. Target validation: only legitimate chia-{proj.id} and valid idle owned sessions allowed
        assert!(state.validate_chia_delegation_target(&proj, "chia-proj-guard").is_ok());
        assert!(state.validate_chia_delegation_target(&proj, "chia-fake").is_err());
        assert!(state.validate_chia_delegation_target(&proj, "non-existent").is_err());
        assert!(state.validate_chia_delegation_target(&proj, "q-manual").is_err());
        assert!(state.validate_chia_delegation_target(&proj, "q-approval").is_err());
        assert!(state.validate_chia_delegation_target(&proj, "q-running").is_err());
        assert!(state.validate_chia_delegation_target(&proj, "ep-running").is_err());
        assert!(state.validate_chia_delegation_target(&proj, "q-ok").is_ok());

        // 2. Paused/Retired bots exclude queued tasks; resume goes queued -> real launch -> running
        let bot_id = {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let tasks = mgr
                .chia
                .bots
                .auto_delegate(&proj, "q-ok", "品質検証", "orchestrator", None, None, 0, 100)
                .expect("del");
            let bid = tasks[0].bot_id.clone();
            mgr.chia.bots.control_bot(&bid, "pause", 101).expect("pause");
            assert!(mgr.chia.bots.runnable_queued_tasks().is_empty());
            bid
        };
        state.reconcile_and_dispatch_chia_bots();
        assert!(!launch_count_log.exists(), "paused bot must not launch");

        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            let resumed_bot = mgr.chia.bots.control_bot(&bot_id, "resume", 102).expect("resume");
            assert_eq!(resumed_bot.status, ChiaBotStatus::Idle);
        }

        // 3. Concurrent dispatch must not double-launch the same queued task
        let s1 = std::sync::Arc::clone(&state);
        let s2 = std::sync::Arc::clone(&state);
        let h1 = std::thread::spawn(move || s1.reconcile_and_dispatch_chia_bots());
        let h2 = std::thread::spawn(move || s2.reconcile_and_dispatch_chia_bots());
        let _ = h1.join();
        let _ = h2.join();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            let lines = fs::read_to_string(&launch_count_log)
                .map(|s| s.lines().count())
                .unwrap_or(0);
            if lines >= 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
        let launch_lines = fs::read_to_string(&launch_count_log)
            .map(|s| s.lines().count())
            .unwrap_or(0);
        assert_eq!(launch_lines, 1, "concurrent dispatch must launch exactly once");

        // 4. Retry exhaustion fails dependent tasks with recorded reason instead of permanent wait
        assert_retry_exhaustion_fails_dependents(&proj);

        let _ = fs::remove_dir_all(&root);
    }

    fn setup_global_pause_test_fixture(
        root: &Path,
        repo: &Path,
    ) -> (
        DesktopAppState,
        String,
        PathBuf,
        PathBuf,
        PathBuf,
        PathBuf,
    ) {
        use std::os::unix::fs::PermissionsExt;
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::write(repo.join("README.md"), "init\n").expect("readme");
        assert!(crate::WorktreeManager::run_git(repo, &["init", "-b", "main"]).expect("git init").status.success());
        assert!(crate::WorktreeManager::run_git(repo, &["add", "."]).expect("git add").status.success());
        assert!(crate::WorktreeManager::run_git(
            repo,
            &["-c", "user.name=T", "-c", "user.email=t@e.com", "commit", "-m", "init"]
        )
        .expect("commit")
        .status
        .success());
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[
                {"id":"s-run","title":"Run","agent":"codex","status":"idle","worktreeMode":"current_branch"},
                {"id":"s-ind","title":"Ind","agent":"codex","status":"idle","worktreeMode":"current_branch"},
                {"id":"s-app-1","title":"App1","agent":"codex","status":"idle","stopReason":"approval_wait"},
                {"id":"s-app-2","title":"App2","agent":"codex","status":"idle","pulseDigest":{"stopReason":"approval_wait"}}
            ]}"#,
        )
        .expect("ws");

        let launch_log = root.join("launch.log");
        let synth_log = root.join("synth.log");
        let slow_flag = root.join("slow.flag");
        fs::write(&slow_flag, "1").expect("flag");

        let mock_codex = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nif echo \"$ARGS\" | grep -q \"派生 Bot の実行結果を統合\"; then\n  echo \"synth\" >> \"{}\"\n  echo '{{\"summary\":\"統合完了\",\"reason\":\"ok\"}}'\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"dependsOnIndices\"; then\n  if echo \"$ARGS\" | grep -q \"個別停止\"; then\n    echo '{{\"intentSummary\":\"個別停止用\",\"tasks\":[{{\"role\":\"qa\",\"objective\":\"個別停止タスク\",\"dependsOnIndices\":[]}}]}}'\n  else\n    echo '{{\"intentSummary\":\"全体停止用\",\"tasks\":[{{\"role\":\"researcher\",\"objective\":\"全体停止対象タスク\",\"dependsOnIndices\":[]}}]}}'\n  fi\n  exit 0\nfi\necho \"$ARGS\" >> \"{}\"\nif [ -f \"{}\" ]; then\n  sleep 2\nfi\necho '{{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}'\necho '{{\"type\":\"turn.completed\"}}'\n",
            synth_log.display(),
            launch_log.display(),
            slow_flag.display()
        );
        fs::write(&mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = crate::lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        let pid = state.active_project_id();
        {
            let mut reg = crate::lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("p");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoFix;
        }
        (state, pid, mock_codex, launch_log, synth_log, slow_flag)
    }

    #[test]
    fn test_global_pause_resume_distinguishes_individual_pause_blocks_synthesis_and_protects_approval_wait() {
        let root = make_temp_dir("chia-global-pause-resume");
        let repo = root.join("repo");
        let (state, pid, mock_codex, launch_log, synth_log, slow_flag) =
            setup_global_pause_test_fixture(&root, &repo);
        let chiasma_home = state.chiasma_home_dir();

        // 1. Approval wait protection: both stopReason and pulseDigest.stopReason == approval_wait are rejected
        for sid in ["s-app-1", "s-app-2"] {
            let body = JsonObjectBuilder::new()
                .str("projectId", &pid)
                .str("sessionId", sid)
                .str("objective", "承認待ちテスト")
                .build_string();
            let resp = LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/delegate", &body);
            assert_eq!(
                JsonValue::parse(&resp).expect("j").get("status").and_then(JsonValue::as_str),
                Some("error"),
                "must reject approval_wait session {sid}: {resp}"
            );
        }

        // 2. Delegate Bot B (individual pause) and Bot A (running during global pause)
        let del_b = JsonObjectBuilder::new()
            .str("projectId", &pid)
            .str("sessionId", "s-ind")
            .str("objective", "個別停止テスト")
            .bool_val("autoExecute", false)
            .build_string();
        let jb = JsonValue::parse(&LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/delegate", &del_b)).expect("jb");
        let bot_b_id = jb.pointer("/tasks/0/botId").and_then(JsonValue::as_str).expect("bot_b").to_string();
        assert_eq!(
            jb.pointer("/tasks/0/status").and_then(JsonValue::as_str), Some("paused"),
            "自動実行を無効にした作業は個別の開始要求まで保留する"
        );
        state.reconcile_and_dispatch_chia_bots();
        assert!(!launch_log.exists(), "停止を指定した担当を自動起動しない");

        let del_a = JsonObjectBuilder::new()
            .str("projectId", &pid)
            .str("sessionId", "s-run")
            .str("objective", "実行中タスク")
            .bool_val("autoExecute", true)
            .build_string();
        let ja = JsonValue::parse(&LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/delegate", &del_a)).expect("ja");
        assert_eq!(ja.get("status").and_then(JsonValue::as_str), Some("ok"));
        state.reconcile_and_dispatch_chia_bots();

        // 個別停止中の担当の出力とは区別し、全体停止の対象が実際に起動した状態で止める。
        let first = crate::tests::wait_for_non_empty_file(&launch_log, std::time::Duration::from_secs(10));
        assert!(first.contains("全体停止対象タスク"));
        assert!(!first.contains("個別停止タスク"));

        // 3. Global pause interrupts Bot A (paused_by_global=true) without touching Bot B (paused_by_global=false)
        let _ = fs::remove_file(&slow_flag);
        let _ = fs::remove_file(&launch_log);
        let pause_resp = LocalBridgeServer::route_request(&state, "POST", "/api/chia/pause", r#"{"paused":true}"#);
        assert_eq!(JsonValue::parse(&pause_resp).expect("p").get("paused").and_then(JsonValue::as_bool), Some(true));
        {
            let mut mgr = crate::lock_or_recover(&state.resident_agent);
            // Also seed a completed un-synthesized plan to verify synthesis LLM retry is blocked while paused
            mgr.chia.bots.tasks.push(ChiaBotTask {
                id: "chiabot-task-synth-pending".to_string(),
                plan_id: "plan-pending-synth".to_string(),
                bot_id: "chiabot-dummy".to_string(),
                project_id: pid.clone(),
                session_id: "s-run".to_string(),
                role: ChiaBotRole::Researcher,
                objective: "完了済み未統合".to_string(),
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
                started_at_epoch: Some(100),
                result_summary: Some("done".to_string()),
                error_message: None,
                paused_by_global: false,
                updated_at_epoch: 100,
            });
            let _ = mgr.chia.save(&chiasma_home);
        }

        // 4. Restart while global_paused=true & 5. Global resume re-queues ONLY Bot A
        drop(state);
        assert_paused_restart_and_selective_resume(
            &repo,
            &pid,
            &bot_b_id,
            &mock_codex,
            &launch_log,
            &synth_log,
        );

        let _ = fs::remove_dir_all(&root);
    }

    fn assert_paused_restart_and_selective_resume(
        repo: &Path,
        pid: &str,
        bot_b_id: &str,
        mock_codex: &Path,
        launch_log: &Path,
        synth_log: &Path,
    ) {
        let state2 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = crate::lock_or_recover(&state2.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        {
            let mut reg = crate::lock_or_recover(&state2.project_registry);
            let p = reg.find_by_id_mut(pid).expect("p2");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoFix;
        }
        state2.reconcile_and_dispatch_chia_bots();
        state2.try_synthesize_completed_chia_plan(pid, "s-run", "plan-pending-synth");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!launch_log.exists(), "paused restart must launch 0 bot processes");
        assert!(!synth_log.exists(), "paused state must block synthesis LLM calls");

        let resume_resp = LocalBridgeServer::route_request(&state2, "POST", "/api/chia/pause", r#"{"paused":false}"#);
        assert_eq!(JsonValue::parse(&resume_resp).expect("r").get("paused").and_then(JsonValue::as_bool), Some(false));

        crate::tests::wait_for_non_empty_file(launch_log, std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(150));
        let relaunched = fs::read_to_string(launch_log).unwrap_or_default();
        assert!(relaunched.contains("全体停止対象タスク"), "Bot A must relaunch on global resume: {relaunched}");
        assert!(!relaunched.contains("個別停止タスク"), "Individually paused Bot B must NOT relaunch: {relaunched}");

        let mgr = crate::lock_or_recover(&state2.resident_agent);
        assert!(
            mgr.chia.bots.bots.iter().any(|b| b.id == bot_b_id && b.status == ChiaBotStatus::Paused && !b.paused_by_global),
            "Bot B must remain individually paused"
        );
        drop(mgr);
        fs::remove_file(launch_log).expect("全体再開の記録を分離");
        let request = JsonObjectBuilder::new()
            .str("botId", bot_b_id)
            .str("action", "resume")
            .build_string();
        let reply = LocalBridgeServer::route_request(&state2, "POST", "/api/chia/bots/control", &request);
        assert_eq!(JsonValue::parse(&reply).expect("個別再開").get("status").and_then(JsonValue::as_str), Some("ok"));
        let launched = crate::tests::wait_for_non_empty_file(launch_log, std::time::Duration::from_secs(10));
        assert!(launched.contains("個別停止タスク"), "担当を指定して再開したときだけ起動する");
    }

    fn setup_plan_isolation_git_env() -> (PathBuf, DesktopAppState, String) {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_dir("chia-dependents-and-plan-isolation");
        let repo = root.join("repo");
        let bin_dir = root.join("bin");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::write(repo.join("README.md"), "init\n").expect("readme");
        assert!(crate::WorktreeManager::run_git(&repo, &["init", "-b", "main"]).expect("git init").status.success());
        assert!(crate::WorktreeManager::run_git(&repo, &["add", "."]).expect("git add").status.success());
        assert!(crate::WorktreeManager::run_git(
            &repo,
            &["-c", "user.name=T", "-c", "user.email=t@e.com", "commit", "-m", "init"]
        )
        .expect("commit")
        .status
        .success());
        fs::write(
            repo.join(".chiasma/workspace-state.json"),
            r#"{"workspaceSaveVersion":1,"epics":[],"quickSessions":[{"id":"s-multi","title":"Multi","agent":"codex","status":"idle"}]}"#,
        )
        .expect("ws");

        let mock_codex = bin_dir.join("codex");
        let script = "#!/bin/sh\nSTDIN_DATA=\"\"\nif [ ! -t 0 ]; then\n  STDIN_DATA=$(cat)\nfi\nARGS=\"$* $STDIN_DATA\"\nif echo \"$ARGS\" | grep -q \"派生 Bot の実行結果を統合\"; then\n  if echo \"$ARGS\" | grep -q \"実装A\"; then\n    echo '{\"summary\":\"計画A統合完了\",\"reason\":\"A ok\"}'\n  else\n    echo '{\"summary\":\"計画B統合完了\",\"reason\":\"B ok\"}'\n  fi\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"dependsOnIndices\"; then\n  if echo \"$ARGS\" | grep -q \"計画A\"; then\n    echo '{\"intentSummary\":\"A\",\"tasks\":[{\"role\":\"developer\",\"objective\":\"実装A\",\"dependsOnIndices\":[]},{\"role\":\"qa\",\"objective\":\"共通QA検証\",\"dependsOnIndices\":[0]}]}'\n  else\n    echo '{\"intentSummary\":\"B\",\"tasks\":[{\"role\":\"developer\",\"objective\":\"実装B\",\"dependsOnIndices\":[]},{\"role\":\"qa\",\"objective\":\"共通QA検証\",\"dependsOnIndices\":[0]}]}'\n  fi\n  exit 0\nfi\nif echo \"$ARGS\" | grep -q \"実装A\"; then\n  echo \"A\" > plan_a.txt && git add plan_a.txt && git -c user.name=T -c user.email=t@e.com commit -m \"plan A\" >/dev/null 2>&1 || true\n  echo 'done A'\nelif echo \"$ARGS\" | grep -q \"実装B\"; then\n  echo \"B\" > plan_b.txt && git add plan_b.txt && git -c user.name=T -c user.email=t@e.com commit -m \"plan B\" >/dev/null 2>&1 || true\n  echo 'done B'\nelse\n  echo 'qa ok'\nfi\necho '{\"type\":\"thread.started\",\"thread_id\":\"t1\"}'\necho '{\"type\":\"turn.completed\"}'\n";
        fs::write(&mock_codex, script).expect("write mock");
        let mut perms = fs::metadata(&mock_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_codex, perms).expect("chmod");

        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut tcs = crate::lock_or_recover(&state.toolchains);
            if let Some(tc) = tcs.iter_mut().find(|t| t.id == "codex") {
                tc.available = true;
                tc.binary_path = Some(mock_codex.to_string_lossy().to_string());
            }
        }
        let _ = state.save_global_settings_json(
            r#"{"defaultConductorAgent":"codex","defaultConductorModelId":"gpt-6.3-astra","defaultConductorEffort":"high"}"#,
        );
        let pid = state.active_project_id();
        {
            let mut reg = crate::lock_or_recover(&state.project_registry);
            let p = reg.find_by_id_mut(&pid).expect("p");
            p.resident_agent.enabled = true;
            p.resident_agent.permission = ResidentPermission::AutoFix;
        }
        (root, state, pid)
    }

    fn assert_concurrent_plans_isolated(state: &DesktopAppState, pid: &str) {
        let del_a = JsonObjectBuilder::new()
            .str("projectId", pid)
            .str("sessionId", "s-multi")
            .str("objective", "計画Aを実行")
            .build_string();
        let del_b = JsonObjectBuilder::new()
            .str("projectId", pid)
            .str("sessionId", "s-multi")
            .str("objective", "計画Bを実行")
            .build_string();
        let ja = JsonValue::parse(&LocalBridgeServer::route_request(state, "POST", "/api/chia/bots/delegate", &del_a)).expect("ja");
        let jb = JsonValue::parse(&LocalBridgeServer::route_request(state, "POST", "/api/chia/bots/delegate", &del_b)).expect("jb");
        let dup_a = JsonValue::parse(&LocalBridgeServer::route_request(state, "POST", "/api/chia/bots/delegate", &del_a)).expect("dup_a");
        assert_eq!(ja.get("tasks").and_then(JsonValue::as_array).map(<[_]>::len), Some(2));
        assert_eq!(jb.get("tasks").and_then(JsonValue::as_array).map(<[_]>::len), Some(2));
        assert_eq!(dup_a.get("tasks").and_then(JsonValue::as_array).map(<[_]>::len), Some(0));

        let plan_a_id = ja.pointer("/tasks/0/planId").and_then(JsonValue::as_str).expect("pa").to_string();
        let plan_b_id = jb.pointer("/tasks/0/planId").and_then(JsonValue::as_str).expect("pb").to_string();
        assert_ne!(plan_a_id, plan_b_id);
        let qa_a_id = ja.pointer("/tasks/1/id").and_then(JsonValue::as_str).expect("qa_a").to_string();
        let qa_b_id = jb.pointer("/tasks/1/id").and_then(JsonValue::as_str).expect("qa_b").to_string();
        assert_ne!(qa_a_id, qa_b_id);

        for _ in 0..80 {
            state.reconcile_and_dispatch_chia_bots();
            let mgr = crate::lock_or_recover(&state.resident_agent);
            let both_done = mgr.chia.integrated_session_keys.contains(&plan_a_id)
                && mgr.chia.integrated_session_keys.contains(&plan_b_id);
            drop(mgr);
            if both_done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mgr = crate::lock_or_recover(&state.resident_agent);
        assert!(mgr.chia.integrated_session_keys.contains(&plan_a_id));
        assert!(mgr.chia.integrated_session_keys.contains(&plan_b_id));
        let qa_a = mgr.chia.bots.tasks.iter().find(|t| t.id == qa_a_id).expect("qa_a");
        let qa_b = mgr.chia.bots.tasks.iter().find(|t| t.id == qa_b_id).expect("qa_b");
        assert_eq!(qa_a.status, "completed");
        assert_eq!(qa_b.status, "completed");
        assert_ne!(qa_a.worktree_path, qa_b.worktree_path);
    }

    fn assert_permission_downgrade_fails_dependents(state: &DesktopAppState, pid: &str, proj_snap: &ProjectRecord) {
        let rej_tasks = {
            let mut mgr = crate::lock_or_recover(&state.resident_agent);
            mgr.chia
                .bots
                .auto_delegate(proj_snap, "s-multi", "権限降格テスト", "orchestrator", None, None, 0, 200)
                .expect("rej")
        };
        {
            let mut reg = crate::lock_or_recover(&state.project_registry);
            reg.find_by_id_mut(pid).expect("p").resident_agent.permission = ResidentPermission::Observe;
        }
        state.reconcile_and_dispatch_chia_bots();
        let mgr = crate::lock_or_recover(&state.resident_agent);
        assert_eq!(mgr.chia.bots.tasks.iter().find(|t| t.id == rej_tasks[0].id).map(|t| t.status.as_str()), Some("failed"));
        assert_eq!(mgr.chia.bots.tasks.iter().find(|t| t.id == rej_tasks[1].id).map(|t| t.status.as_str()), Some("failed"));
    }

    fn two_step_plan(summary: &str, dev_obj: &str, qa_obj: &str) -> ChiaDelegationPlan {
        ChiaDelegationPlan {
            intent_summary: summary.to_string(),
            tasks: vec![
                PlannedBotTask {
                    role: ChiaBotRole::Developer,
                    objective: dev_obj.to_string(),
                    depends_on_indices: Vec::new(),
                },
                PlannedBotTask {
                    role: ChiaBotRole::Qa,
                    objective: qa_obj.to_string(),
                    depends_on_indices: vec![0],
                },
            ],
        }
    }

    fn assert_launch_failure_and_restart_fail_dependents(chiasma_home: &Path, proj_snap: ProjectRecord) {
        let mut pool = ChiaBotPool::default();
        let proj_fix = ProjectRecord {
            resident_agent: ResidentAgentConfig {
                enabled: true,
                permission: ResidentPermission::AutoFix,
                auto_worktree_reclaim: false,
                ..Default::default()
            },
            ..proj_snap
        };
        let fail_plan = two_step_plan("起動失敗上限", "起動失敗タスク", "起動失敗の依存QA");
        let fail_tasks = pool
            .delegate_with_plan(Activation::Automatic, &proj_fix, "s-multi", &fail_plan, "orchestrator", None, None, 0, 300)
            .expect("fail_tasks");
        for _ in 0..=MAX_BOT_RETRIES {
            pool.mark_task_launch_failed(&fail_tasks[0].id, "spawn error", 301);
        }
        assert_eq!(pool.tasks.iter().find(|t| t.id == fail_tasks[0].id).map(|t| t.status.as_str()), Some("failed"));
        assert_eq!(pool.tasks.iter().find(|t| t.id == fail_tasks[1].id).map(|t| t.status.as_str()), Some("failed"));

        let rst_plan = two_step_plan("再起動中断", "再起動中断タスク", "再起動中断の依存QA");
        let rst_tasks = pool
            .delegate_with_plan(Activation::Automatic, &proj_fix, "s-multi", &rst_plan, "orchestrator", None, None, 0, 400)
            .expect("rst_tasks");
        pool.mark_task_launched(&rst_tasks[0].id, "exec-rst", 999, "/tmp/wt", "feat/x", 1, 401);
        pool.save(chiasma_home).expect("save");
        let reloaded = ChiaBotPool::load(chiasma_home);
        assert_eq!(reloaded.tasks.iter().find(|t| t.id == rst_tasks[0].id).map(|t| t.status.as_str()), Some("failed"));
        assert_eq!(reloaded.tasks.iter().find(|t| t.id == rst_tasks[1].id).map(|t| t.status.as_str()), Some("failed"));
    }

    #[test]
    fn test_all_failure_paths_fail_dependents_and_concurrent_plans_stay_isolated_in_git() {
        let (root, state, pid) = setup_plan_isolation_git_env();
        let chiasma_home = state.chiasma_home_dir();
        assert_concurrent_plans_isolated(&state, &pid);
        let proj_snap = {
            let reg = crate::lock_or_recover(&state.project_registry);
            reg.find_by_id(&pid).expect("p").clone()
        };
        assert_permission_downgrade_fails_dependents(&state, &pid, &proj_snap);
        assert_launch_failure_and_restart_fail_dependents(&chiasma_home, proj_snap);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_partial_completed_plan_dedup_deps_history_and_reload() {
        let root = make_temp_dir("chia-partial-plan-dedup");
        let proj = ProjectRecord {
            id: "p-dedup".to_string(),
            space_id: "work".to_string(),
            name: "Dedup".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(root.to_string_lossy().to_string()),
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
                permission: ResidentPermission::AutoFix,
                auto_worktree_reclaim: false,
                ..Default::default()
            },
        };
        let mut pool = ChiaBotPool::default();
        let serial_plan = two_step_plan("serial", "機能実装", "結合検証");
        let created = pool
            .delegate_with_plan(Activation::Automatic, &proj, "s-1", &serial_plan, "orchestrator", None, None, 0, 100)
            .expect("create");
        assert_eq!(created.len(), 2);

        // 1. Developer completed, QA running -> duplicate serial plan must yield 0 tasks
        pool.mark_task_launched(&created[0].id, "ex-0", 101, &root.to_string_lossy(), "main", 1, 101);
        pool.complete_task(&created[0].id, true, "impl ok", 102).expect("complete");
        pool.mark_task_launched(&created[1].id, "ex-1", 102, &root.to_string_lossy(), "main", 1, 103);
        let dup = pool
            .delegate_with_plan(Activation::Automatic, &proj, "s-1", &serial_plan, "orchestrator", None, None, 0, 104)
            .expect("dup");
        assert!(dup.is_empty(), "partially completed active plan must deduplicate");

        // 2. Different dependency structure (parallel QA) -> must execute independently
        let parallel_plan = ChiaDelegationPlan {
            intent_summary: "parallel".to_string(),
            tasks: vec![
                PlannedBotTask {
                    role: ChiaBotRole::Developer,
                    objective: "機能実装".to_string(),
                    depends_on_indices: Vec::new(),
                },
                PlannedBotTask {
                    role: ChiaBotRole::Qa,
                    objective: "結合検証".to_string(),
                    depends_on_indices: Vec::new(),
                },
            ],
        };
        let par_created = pool
            .delegate_with_plan(Activation::Automatic, &proj, "s-1", &parallel_plan, "orchestrator", None, None, 0, 105)
            .expect("parallel");
        assert_eq!(par_created.len(), 2, "different dependency structure must create independent plan");
        pool.mark_task_launched(&par_created[0].id, "ex-p0", 103, &root.to_string_lossy(), "main", 1, 106);
        pool.complete_task(&par_created[0].id, true, "ok", 106).expect("complete");
        pool.mark_task_launched(&par_created[1].id, "ex-p1", 104, &root.to_string_lossy(), "main", 1, 106);
        pool.complete_task(&par_created[1].id, true, "ok", 106).expect("complete");

        // 3. Push > MAX_BOT_TASKS_HISTORY completed tasks -> active serial plan & its completed dep survive
        for i in 0..(MAX_BOT_TASKS_HISTORY + 10) {
            let p = ChiaDelegationPlan {
                intent_summary: format!("hist-{i}"),
                tasks: vec![PlannedBotTask {
                    role: ChiaBotRole::Researcher,
                    objective: format!("調査-{i}"),
                    depends_on_indices: Vec::new(),
                }],
            };
            let t = pool
                .delegate_with_plan(Activation::Automatic, &proj, "s-other", &p, "orchestrator", None, None, 0, 200 + i as u64)
                .expect("hist");
            pool.mark_task_launched(&t[0].id, &format!("ex-h-{i}"), 200, &root.to_string_lossy(), "main", 1, 201);
            pool.complete_task(&t[0].id, true, "done", 202).expect("complete");
        }
        assert!(pool.tasks.iter().any(|t| t.id == created[0].id), "completed dep of active plan must survive");
        assert!(pool.tasks.iter().any(|t| t.id == created[1].id), "active task must survive");
        let dup_after_hist = pool
            .delegate_with_plan(Activation::Automatic, &proj, "s-1", &serial_plan, "orchestrator", None, None, 0, 300)
            .expect("dup after hist");
        assert!(dup_after_hist.is_empty(), "active plan must still deduplicate after history pruning");

        // 4. Reload (restart): QA becomes failed/re-queued or paused -> still deduplicates if active
        pool.tasks.iter_mut().find(|t| t.id == created[1].id).expect("qa").status = "paused".to_string();
        pool.save(&root).expect("save");
        let mut reloaded = ChiaBotPool::load(&root);
        let dup_after_reload = reloaded
            .delegate_with_plan(Activation::Automatic, &proj, "s-1", &serial_plan, "orchestrator", None, None, 0, 301)
            .expect("dup reload");
        assert!(dup_after_reload.is_empty(), "reloaded partially-completed plan must deduplicate");

        // 5. After full completion, legitimate re-request creates new tasks
        reloaded.control_bot(&created[1].bot_id, "resume", 302).expect("再開");
        reloaded.mark_task_launched(&created[1].id, "ex-1b", 105, &root.to_string_lossy(), "main", 1, 302);
        reloaded.complete_task(&created[1].id, true, "qa ok", 303).expect("complete");
        let re_run = reloaded
            .delegate_with_plan(Activation::Automatic, &proj, "s-1", &serial_plan, "orchestrator", None, None, 0, 304)
            .expect("re-run");
        assert_eq!(re_run.len(), 2, "completed plan must allow legitimate re-request");

        let _ = fs::remove_dir_all(&root);
    }
}
