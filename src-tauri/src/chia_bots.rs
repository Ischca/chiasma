//! Chia derived specialist bots: automatic spawning, role selection,
//! dependency-aware parallel delegation, result aggregation, reuse, pause/retire,
//! and failure recovery.
//!
//! Enforces strict safety invariants:
//! - Derived bots cannot exceed parent project's `ResidentPermission`
//! - No unbounded recursive spawning (`MAX_DELEGATION_DEPTH = 1`)
//! - No duplicate active/queued work for the same `(project_id, session_id, role)`
//! - Strict project isolation and no full Karte transmission to derived bots

use crate::atomic_write_string;
use crate::projects::{ProjectRecord, ResidentPermission};
use crate::subagents::{supported_agent, ModelRole};
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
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
            updated_at_epoch: v
                .get("updatedAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ChiaBotTask {
    pub id: String,
    pub bot_id: String,
    pub project_id: String,
    pub session_id: String,
    pub role: ChiaBotRole,
    pub objective: String,
    pub depends_on: Vec<String>,
    pub status: String,
    pub retry_count: u32,
    pub result_summary: Option<String>,
    pub error_message: Option<String>,
    pub updated_at_epoch: u64,
}

impl ChiaBotTask {
    pub fn to_json_value(&self) -> JsonValue {
        let deps = self
            .depends_on
            .iter()
            .map(|d| JsonValue::Str(d.clone()))
            .collect();
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("botId", &self.bot_id)
            .str("projectId", &self.project_id)
            .str("sessionId", &self.session_id)
            .str("role", self.role.as_str())
            .str("objective", &self.objective)
            .val("dependsOn", JsonValue::Array(deps))
            .str("status", &self.status)
            .num_u64("retryCount", self.retry_count as u64)
            .num_u64("updatedAtEpoch", self.updated_at_epoch);
        if let Some(ref res) = self.result_summary {
            b = b.str("resultSummary", res);
        }
        if let Some(ref err) = self.error_message {
            b = b.str("errorMessage", err);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let bot_id = v.get("botId").and_then(JsonValue::as_str)?.to_string();
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        let session_id = v.get("sessionId").and_then(JsonValue::as_str)?.to_string();
        let role = v
            .get("role")
            .and_then(JsonValue::as_str)
            .and_then(ChiaBotRole::parse)?;
        let depends_on = v
            .get("dependsOn")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id,
            bot_id,
            project_id,
            session_id,
            role,
            objective: v
                .get("objective")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            depends_on,
            status: v
                .get("status")
                .and_then(JsonValue::as_str)
                .unwrap_or("queued")
                .to_string(),
            retry_count: v.get("retryCount").and_then(JsonValue::as_u64).unwrap_or(0) as u32,
            result_summary: v
                .get("resultSummary")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            error_message: v
                .get("errorMessage")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            updated_at_epoch: v
                .get("updatedAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChiaBotPool {
    pub bots: Vec<ChiaBotInstance>,
    pub tasks: Vec<ChiaBotTask>,
    pub next_seq: u64,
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
        let bots = v
            .get("bots")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ChiaBotInstance::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        let tasks = v
            .get("tasks")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ChiaBotTask::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        let next_seq = v.get("nextSeq").and_then(JsonValue::as_u64).unwrap_or(0);
        Self {
            bots,
            tasks,
            next_seq,
        }
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        let bots_arr = self.bots.iter().map(ChiaBotInstance::to_json_value).collect();
        let tasks_arr = self.tasks.iter().map(ChiaBotTask::to_json_value).collect();
        let payload = JsonObjectBuilder::new()
            .num_u64("schemaVersion", 1)
            .num_u64("nextSeq", self.next_seq)
            .val("bots", JsonValue::Array(bots_arr))
            .val("tasks", JsonValue::Array(tasks_arr))
            .build_string();
        atomic_write_string(&Self::file_path(chiasma_home), &payload)
            .map_err(|e| format!("chia-bots.json 保存エラー: {e}"))
    }

    /// Automatically selects roles and delegates tasks for a permitted project
    /// without requiring user bot creation or role configuration.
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
        if proj.archived || !proj.resident_agent.enabled {
            return Err("常駐監視が許可されていないプロジェクトには委任できません".to_string());
        }
        if parent_depth >= MAX_DELEGATION_DEPTH {
            return Err("派生Botの無制限な再帰生成は禁止されています".to_string());
        }
        let agent = agent_override
            .filter(|a| supported_agent(a))
            .or_else(|| proj.default_agent.as_deref().filter(|a| supported_agent(a)))
            .unwrap_or("codex");
        let plan_roles = select_roles_for_objective(objective, proj.resident_agent.permission);
        let mut created_tasks = Vec::new();
        let mut prev_task_id: Option<String> = None;

        for (role, role_objective, serial_after_prev) in plan_roles {
            let effective_perm = cap_permission_for_role(proj.resident_agent.permission, role);
            // Prevent duplicate active/queued task for same project/session/role.
            if self.tasks.iter().any(|t| {
                t.project_id == proj.id
                    && t.session_id == session_id
                    && t.role == role
                    && matches!(t.status.as_str(), "queued" | "running" | "paused")
            }) {
                continue;
            }
            let bot_id = self.acquire_or_spawn_bot(
                &proj.id,
                role,
                agent,
                effective_perm,
                worktree_path,
                engine_kind,
                now_epoch,
            );
            let deps = if serial_after_prev {
                prev_task_id.iter().cloned().collect()
            } else {
                Vec::new()
            };
            let initial_status = if deps.is_empty() { "running" } else { "queued" };
            self.next_seq += 1;
            let task = ChiaBotTask {
                id: format!("chiabot-task-{}", self.next_seq),
                bot_id,
                project_id: proj.id.clone(),
                session_id: session_id.to_string(),
                role,
                objective: role_objective,
                depends_on: deps,
                status: initial_status.to_string(),
                retry_count: 0,
                result_summary: None,
                error_message: None,
                updated_at_epoch: now_epoch,
            };
            prev_task_id = Some(task.id.clone());
            self.tasks.insert(0, task.clone());
            created_tasks.push(task);
        }

        if self.tasks.len() > MAX_BOT_TASKS_HISTORY {
            self.tasks.truncate(MAX_BOT_TASKS_HISTORY);
        }
        Ok(created_tasks)
    }

    fn acquire_or_spawn_bot(
        &mut self,
        project_id: &str,
        role: ChiaBotRole,
        agent: &str,
        effective_permission: ResidentPermission,
        worktree_path: Option<&str>,
        engine_kind: &str,
        now_epoch: u64,
    ) -> String {
        let _model_role = role.model_role();
        if let Some(existing) = self.bots.iter_mut().find(|b| {
            b.project_id == project_id
                && b.role == role
                && b.status == ChiaBotStatus::Idle
                && b.agent == agent
        }) {
            existing.status = ChiaBotStatus::Running;
            existing.reuse_count += 1;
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
            status: ChiaBotStatus::Running,
            depth: 1,
            reuse_count: 0,
            worktree_path: worktree_path.map(ToString::to_string),
            engine_kind: engine_kind.to_string(),
            updated_at_epoch: now_epoch,
        };
        let id = bot.id.clone();
        self.bots.insert(0, bot);
        id
    }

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
        let bot_id = self.tasks[idx].bot_id.clone();
        if success {
            self.tasks[idx].status = "completed".to_string();
            self.tasks[idx].result_summary = Some(summary_or_error.to_string());
            self.tasks[idx].error_message = None;
            self.tasks[idx].updated_at_epoch = now_epoch;
            self.unlock_dependent_tasks(task_id, now_epoch);
            self.release_bot_if_idle(&bot_id, now_epoch);
        } else {
            self.tasks[idx].retry_count += 1;
            self.tasks[idx].error_message = Some(summary_or_error.to_string());
            self.tasks[idx].updated_at_epoch = now_epoch;
            if self.tasks[idx].retry_count <= MAX_BOT_RETRIES {
                self.tasks[idx].status = "running".to_string();
            } else {
                self.tasks[idx].status = "failed".to_string();
                self.release_bot_if_idle(&bot_id, now_epoch);
            }
        }
        Ok(self.tasks[idx].clone())
    }

    fn unlock_dependent_tasks(&mut self, completed_task_id: &str, now_epoch: u64) {
        let completed_ids: Vec<String> = self
            .tasks
            .iter()
            .filter(|t| t.status == "completed")
            .map(|t| t.id.clone())
            .collect();
        for t in &mut self.tasks {
            if t.status == "queued"
                && t.depends_on.iter().any(|d| d == completed_task_id)
                && t.depends_on.iter().all(|d| completed_ids.contains(d))
            {
                t.status = "running".to_string();
                t.updated_at_epoch = now_epoch;
            }
        }
    }

    fn release_bot_if_idle(&mut self, bot_id: &str, now_epoch: u64) {
        let has_active = self.tasks.iter().any(|t| {
            t.bot_id == bot_id && matches!(t.status.as_str(), "running" | "queued")
        });
        if !has_active {
            if let Some(bot) = self.bots.iter_mut().find(|b| b.id == bot_id) {
                if bot.status == ChiaBotStatus::Running {
                    bot.status = ChiaBotStatus::Idle;
                    bot.updated_at_epoch = now_epoch;
                }
            }
        }
    }

    pub fn control_bot(
        &mut self,
        bot_id: &str,
        action: &str,
        now_epoch: u64,
    ) -> Result<ChiaBotInstance, String> {
        let Some(bot) = self.bots.iter_mut().find(|b| b.id == bot_id) else {
            return Err(format!("派生Botが見つかりません: {bot_id}"));
        };
        match action {
            "pause" => {
                bot.status = ChiaBotStatus::Paused;
                bot.updated_at_epoch = now_epoch;
                for t in &mut self.tasks {
                    if t.bot_id == bot_id && t.status == "running" {
                        t.status = "paused".to_string();
                        t.updated_at_epoch = now_epoch;
                    }
                }
            }
            "resume" => {
                if bot.status == ChiaBotStatus::Retired {
                    return Err("終了済みの派生Botは再開できません".to_string());
                }
                bot.status = ChiaBotStatus::Running;
                bot.updated_at_epoch = now_epoch;
                for t in &mut self.tasks {
                    if t.bot_id == bot_id && t.status == "paused" {
                        t.status = "running".to_string();
                        t.updated_at_epoch = now_epoch;
                    }
                }
            }
            "retire" => {
                bot.status = ChiaBotStatus::Retired;
                bot.updated_at_epoch = now_epoch;
            }
            _ => return Err(format!("未知の制御アクションです: {action}")),
        }
        Ok(bot.clone())
    }

    pub fn pause_all_running(&mut self, now_epoch: u64) {
        for bot in &mut self.bots {
            if bot.status == ChiaBotStatus::Running {
                bot.status = ChiaBotStatus::Paused;
                bot.updated_at_epoch = now_epoch;
            }
        }
        for t in &mut self.tasks {
            if t.status == "running" {
                t.status = "paused".to_string();
                t.updated_at_epoch = now_epoch;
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
        let bots_arr = self.bots.iter().map(ChiaBotInstance::to_json_value).collect();
        let tasks_arr = self.tasks.iter().map(ChiaBotTask::to_json_value).collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .val("bots", JsonValue::Array(bots_arr))
            .val("tasks", JsonValue::Array(tasks_arr))
            .build_string()
    }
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
            },
        }
    }

    #[test]
    fn test_chia_bots_auto_delegate_dependencies_and_aggregation() {
        let repo = make_temp_dir("chiabots-delegate");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        {
            let mut reg = lock_or_recover(&state.project_registry);
            reg.projects.push(make_project(
                "proj-fix",
                "AutoFix Repo",
                &repo,
                true,
                ResidentPermission::AutoFix,
                "claude_code",
            ));
        }

        let resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-fix","sessionId":"sess-1","objective":"CI失敗を修正して検証する","engineKind":"orchestrator"}"#,
        );
        let json = JsonValue::parse(&resp).expect("delegate json");
        assert_eq!(json.get("status").and_then(JsonValue::as_str), Some("ok"));
        let tasks = json.get("tasks").and_then(JsonValue::as_array).expect("tasks");
        assert_eq!(tasks.len(), 3);
        let t_research = tasks[0].get("id").and_then(JsonValue::as_str).expect("id0");
        let t_dev = tasks[1].get("id").and_then(JsonValue::as_str).expect("id1");
        let t_qa = tasks[2].get("id").and_then(JsonValue::as_str).expect("id2");
        assert_eq!(tasks[0].get("status").and_then(JsonValue::as_str), Some("running"));
        assert_eq!(tasks[1].get("status").and_then(JsonValue::as_str), Some("queued"));
        assert_eq!(tasks[2].get("status").and_then(JsonValue::as_str), Some("queued"));

        // Completing researcher unlocks developer
        let c1_body = JsonObjectBuilder::new()
            .str("taskId", t_research)
            .bool_val("success", true)
            .str("summary", "原因特定完了")
            .build_string();
        let c1_raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/complete", &c1_body);
        let c1_json = JsonValue::parse(&c1_raw).expect("c1");
        assert_eq!(c1_json.get("status").and_then(JsonValue::as_str), Some("ok"));

        let bots_raw = LocalBridgeServer::route_request(&state, "GET", "/api/chia/bots", "");
        let bots_json = JsonValue::parse(&bots_raw).expect("bots json");
        let all_tasks = bots_json.get("tasks").and_then(JsonValue::as_array).expect("all tasks");
        let dev_task = all_tasks
            .iter()
            .find(|t| t.get("id").and_then(JsonValue::as_str) == Some(t_dev))
            .expect("dev task");
        assert_eq!(dev_task.get("status").and_then(JsonValue::as_str), Some("running"));

        // Complete developer & qa
        for (tid, msg) in [(t_dev, "修正完了"), (t_qa, "全テスト合格")] {
            let body = JsonObjectBuilder::new()
                .str("taskId", tid)
                .bool_val("success", true)
                .str("summary", msg)
                .build_string();
            let raw = LocalBridgeServer::route_request(&state, "POST", "/api/chia/bots/complete", &body);
            let parsed = JsonValue::parse(&raw).expect("complete");
            if tid == t_qa {
                assert!(parsed
                    .get("aggregatedSummary")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .contains("完了 3/3 件"));
            }
        }

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_chia_bots_enforce_permission_depth_and_dedup() {
        let repo = make_temp_dir("chiabots-safety");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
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

        // Duplicate delegation for same project/session/role is skipped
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

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_chia_bots_reuse_lifecycle_recovery_and_restart() {
        let repo = make_temp_dir("chiabots-lifecycle");
        fs::create_dir_all(repo.join(".chiasma")).expect("mkdir");
        let state1 = DesktopAppState::with_workspace_override(&repo.to_string_lossy(), true);
        let chiasma_home = state1.chiasma_home_dir();
        {
            let mut reg = lock_or_recover(&state1.project_registry);
            reg.projects.push(make_project(
                "proj-1",
                "Repo 1",
                &repo,
                true,
                ResidentPermission::AutoFix,
                "codex",
            ));
        }

        // Delegate QA task
        let d1 = LocalBridgeServer::route_request(
            &state1,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-1","sessionId":"s1","objective":"品質検証を実行"}"#,
        );
        let j1 = JsonValue::parse(&d1).expect("j1");
        let tasks1 = j1.get("tasks").and_then(JsonValue::as_array).expect("t1");
        let tid1 = tasks1[0].get("id").and_then(JsonValue::as_str).expect("tid1");
        let bid1 = tasks1[0].get("botId").and_then(JsonValue::as_str).expect("bid1");

        // Failure recovery: first failure retries (stays running), then succeeds
        let fail_body = JsonObjectBuilder::new()
            .str("taskId", tid1)
            .bool_val("success", false)
            .str("summary", "transient error")
            .build_string();
        let f1 = LocalBridgeServer::route_request(&state1, "POST", "/api/chia/bots/complete", &fail_body);
        let fj1 = JsonValue::parse(&f1).expect("fj1");
        assert_eq!(fj1.pointer("/task/status").and_then(JsonValue::as_str), Some("running"));
        assert_eq!(fj1.pointer("/task/retryCount").and_then(JsonValue::as_u64), Some(1));

        let ok_body = JsonObjectBuilder::new()
            .str("taskId", tid1)
            .bool_val("success", true)
            .str("summary", "recovered")
            .build_string();
        let _ = LocalBridgeServer::route_request(&state1, "POST", "/api/chia/bots/complete", &ok_body);

        // Second QA task on another session reuses the same idle bot
        let d2 = LocalBridgeServer::route_request(
            &state1,
            "POST",
            "/api/chia/bots/delegate",
            r#"{"projectId":"proj-1","sessionId":"s2","objective":"品質検証を実行"}"#,
        );
        let j2 = JsonValue::parse(&d2).expect("j2");
        let bid2 = j2
            .get("tasks")
            .and_then(JsonValue::as_array)
            .expect("t2")[0]
            .get("botId")
            .and_then(JsonValue::as_str)
            .expect("bid2");
        assert_eq!(bid1, bid2);

        // Pause and verify persistence across restart
        let pause_body = JsonObjectBuilder::new()
            .str("botId", bid1)
            .str("action", "pause")
            .build_string();
        let p_raw = LocalBridgeServer::route_request(&state1, "POST", "/api/chia/bots/control", &pause_body);
        let p_json = JsonValue::parse(&p_raw).expect("p_json");
        assert_eq!(p_json.pointer("/bot/status").and_then(JsonValue::as_str), Some("paused"));
        drop(state1);

        let reloaded = ResidentAgentManager::load(&chiasma_home);
        assert_eq!(reloaded.chia.bots.bots.len(), 1);
        assert_eq!(reloaded.chia.bots.bots[0].status, ChiaBotStatus::Paused);
        assert_eq!(reloaded.chia.bots.bots[0].reuse_count, 1);

        let _ = fs::remove_dir_all(&repo);
    }
}
