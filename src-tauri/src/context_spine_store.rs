use crate::{
    goals, now_epoch_secs, orchestrator, projects, subagents, DesktopAppState,
    ProjectActivitySnapshot, SessionProjectOrigin,
};
use agent_kanban_core::{
    atomic_write_string,
    context_spine::{
        build_token_safe_delta_capsule, ClassifiedFailure, EpicSharedBoardRecord,
        RateLimitClassifier, SessionContextLedger,
    },
    json::{escape_json_str, JsonValue},
    lock_or_recover,
    models::{AgentKind, SessionStatus, StructuredSessionEvent},
    runner::{SessionOrigin, SessionStreamSnapshot},
    worktree::WorktreeManager,
};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCooldownEntry {
    pub key: String,
    pub agent: String,
    pub model: String,
    pub until_epoch: u64,
    pub reason: String,
    pub model_scoped: bool,
    /// 制限を受けたプロバイダーアカウント。旧形式（記録なし）は `default`。
    pub account_id: String,
}

/// クールダウンのキー。`default` アカウントは従来の `agent::model` のまま、
/// それ以外は `agent#account::model` にして、アカウントごとに独立させる。
pub(crate) fn cooldown_key(agent: &str, account_id: &str, model: &str) -> String {
    let account = account_id.trim();
    if account.is_empty() || account == crate::provider_accounts::DEFAULT_ACCOUNT_ID {
        format!("{}::{}", agent.trim(), model)
    } else {
        format!("{}#{}::{}", agent.trim(), account, model)
    }
}

impl ModelCooldownEntry {
    pub fn to_json_value(&self) -> JsonValue {
        let mut map = std::collections::BTreeMap::new();
        map.insert("key".to_string(), JsonValue::Str(self.key.clone()));
        map.insert("agent".to_string(), JsonValue::Str(self.agent.clone()));
        map.insert("model".to_string(), JsonValue::Str(self.model.clone()));
        map.insert(
            "until_epoch".to_string(),
            JsonValue::Number(self.until_epoch as f64),
        );
        map.insert("reason".to_string(), JsonValue::Str(self.reason.clone()));
        map.insert("model_scoped".to_string(), JsonValue::Bool(self.model_scoped));
        map.insert("account_id".to_string(), JsonValue::Str(self.account_id.clone()));
        JsonValue::Object(map)
    }

    pub fn from_json_value(val: &JsonValue) -> Result<Self, String> {
        let key = val
            .get("key")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing ModelCooldownEntry.key".to_string())?
            .to_string();
        let agent = val
            .get("agent")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let model = val
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let until_epoch = val.get("until_epoch").and_then(|v| v.as_u64()).unwrap_or(0);
        let reason = val
            .get("reason")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let model_scoped = val
            .get("model_scoped")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let account_id = val
            .get("account_id")
            .and_then(|v| v.as_str())
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(crate::provider_accounts::DEFAULT_ACCOUNT_ID)
            .to_string();
        Ok(Self {
            key,
            agent,
            model,
            until_epoch,
            reason,
            model_scoped,
            account_id,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ContextSpineStore {
    pub epics: std::collections::BTreeMap<String, EpicSharedBoardRecord>,
    pub sessions: std::collections::BTreeMap<String, SessionContextLedger>,
    pub model_cooldowns: std::collections::BTreeMap<String, ModelCooldownEntry>,
    pub load_error: Option<String>,
}

impl ContextSpineStore {
    pub fn file_path_for_repo(repo_path: &str) -> PathBuf {
        Path::new(repo_path).join(".chiasma").join("context-spine.json")
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut root = std::collections::BTreeMap::new();
        let epics_map: std::collections::BTreeMap<String, JsonValue> = self
            .epics
            .iter()
            .map(|(k, v)| (k.clone(), v.to_json_value()))
            .collect();
        let sessions_map: std::collections::BTreeMap<String, JsonValue> = self
            .sessions
            .iter()
            .map(|(k, v)| (k.clone(), v.to_json_value()))
            .collect();
        let cooldowns_map: std::collections::BTreeMap<String, JsonValue> = self
            .model_cooldowns
            .iter()
            .map(|(k, v)| (k.clone(), v.to_json_value()))
            .collect();
        root.insert("epics".to_string(), JsonValue::Object(epics_map));
        root.insert("sessions".to_string(), JsonValue::Object(sessions_map));
        root.insert(
            "model_cooldowns".to_string(),
            JsonValue::Object(cooldowns_map),
        );
        JsonValue::Object(root)
    }

    pub fn from_json_value(val: &JsonValue) -> Self {
        let mut store = Self::default();
        if let Some(obj) = val.get("epics").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Ok(rec) = EpicSharedBoardRecord::from_json_value(v) {
                    store.epics.insert(k.clone(), rec);
                }
            }
        }
        if let Some(obj) = val.get("sessions").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Ok(rec) = SessionContextLedger::from_json_value(v) {
                    store.sessions.insert(k.clone(), rec);
                }
            }
        }
        if let Some(obj) = val.get("model_cooldowns").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Ok(rec) = ModelCooldownEntry::from_json_value(v) {
                    store.model_cooldowns.insert(k.clone(), rec);
                }
            }
        }
        store
    }

    pub fn load_from_repo(repo_path: &str) -> Self {
        let path = Self::file_path_for_repo(repo_path);
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                return Self {
                    load_error: Some(err.to_string()),
                    ..Default::default()
                };
            }
        };
        let parsed = match JsonValue::parse(&raw) {
            Ok(parsed) => parsed,
            Err(err) => {
                return Self {
                    load_error: Some(err),
                    ..Default::default()
                };
            }
        };
        Self::from_json_value(&parsed)
    }

    pub fn save_to_repo(&self, repo_path: &str) -> Result<(), String> {
        if let Some(err) = self.load_error.as_ref() {
            return Err(format!("context spine load_error: {}", err));
        }
        let path = Self::file_path_for_repo(repo_path);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        atomic_write_string(&path, &self.to_json_value().to_json_string())
            .map_err(|e| e.to_string())
    }
}

impl DesktopAppState {
    pub fn chiasma_home_dir(&self) -> PathBuf {
        let active = self.current_repo_path();
        projects::resolve_chiasma_home_dir(&self.boot_repo_path, &active)
    }

    pub(crate) fn cooldowns_file_path_for(boot_repo: &str, active_repo: &str) -> PathBuf {
        projects::resolve_chiasma_home_dir(boot_repo, active_repo).join("cooldowns.json")
    }

    pub fn cooldowns_file_path(&self) -> PathBuf {
        let active = self.current_repo_path();
        Self::cooldowns_file_path_for(&self.boot_repo_path, &active)
    }

    pub(crate) fn load_l1_cooldowns_from_path(
        path: &Path,
    ) -> std::collections::BTreeMap<String, ModelCooldownEntry> {
        let mut map = std::collections::BTreeMap::new();
        let Ok(raw) = fs::read_to_string(path) else {
            return map;
        };
        let Ok(val) = JsonValue::parse(&raw) else {
            return map;
        };
        let now = now_epoch_secs();
        if let Some(obj) = val.get("model_cooldowns").and_then(|v| v.as_object()) {
            for (k, entry) in obj {
                if let Ok(rec) = ModelCooldownEntry::from_json_value(entry) {
                    if rec.until_epoch > now {
                        map.insert(k.clone(), rec);
                    }
                }
            }
        }
        map
    }

    fn save_l1_cooldowns(&self) {
        let path = self.cooldowns_file_path();
        let now = now_epoch_secs();
        let _io_guard = lock_or_recover(&self.state_io_lock);
        let json_str = {
            let mut map = lock_or_recover(&self.model_cooldowns);
            map.retain(|_, v| v.until_epoch > now);
            let entries: Vec<String> = map
                .iter()
                .map(|(k, v)| {
                    format!(
                        "\"{}\":{}",
                        escape_json_str(k),
                        v.to_json_value().to_json_string()
                    )
                })
                .collect();
            format!(
                r#"{{"schemaVersion":1,"model_cooldowns":{{{}}}}}"#,
                entries.join(",")
            )
        };
        let _ = atomic_write_string(&path, &json_str);
    }

    pub fn save_context_spine(&self) {
        let _io_guard = lock_or_recover(&self.context_spine_io_lock);
        let repo = self.current_repo_path();
        let snapshot = lock_or_recover(&self.context_spine).clone();
        if snapshot.load_error.is_some() {
            return;
        }
        let _ = snapshot.save_to_repo(&repo);
    }

    fn normalize_cooldown_model(&self, agent: &str, model: &str) -> String {
        let base = model.trim().split('@').next().unwrap_or("").trim();
        if base.is_empty() {
            return String::new();
        }
        let normalized = subagents::normalize_model_spec(self, agent.trim(), base)
            .unwrap_or_else(|| base.to_string());
        normalized
            .split('@')
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    }

    /// 既定アカウントの失敗として記録する（アカウントを区別しない呼び出し元・テスト用）。
    pub fn record_model_cooldown(&self, agent: &str, model: &str, error: &str, stderr: &str) {
        self.record_model_cooldown_for_account(
            agent,
            crate::provider_accounts::DEFAULT_ACCOUNT_ID,
            model,
            error,
            stderr,
        );
    }

    /// セッションの直近の起動で使ったアカウントの失敗として記録する。
    /// 切り替え後も動いていた元アカウントのプロセスの失敗が、切り替え先を止めないようにする。
    pub fn record_model_cooldown_for_session(
        &self,
        session_id: &str,
        agent: &str,
        model: &str,
        error: &str,
        stderr: &str,
    ) {
        let account = self
            .runner
            .last_launch_account(session_id, agent)
            .unwrap_or_else(|| crate::provider_accounts::DEFAULT_ACCOUNT_ID.to_string());
        self.record_model_cooldown_for_account(agent, &account, model, error, stderr);
    }

    pub fn record_model_cooldown_for_account(
        &self,
        agent: &str,
        account_id: &str,
        model: &str,
        error: &str,
        stderr: &str,
    ) {
        let now = now_epoch_secs();
        let norm_model = self.normalize_cooldown_model(agent, model);
        let classified = RateLimitClassifier::classify_failure(error, stderr, now);
        let (until_epoch, reason, model_scoped) = match classified {
            ClassifiedFailure::QuotaExhausted {
                resets_at_epoch,
                model_scoped,
            } => (
                resets_at_epoch.unwrap_or_else(|| now.saturating_add(300)),
                "quota_exhausted".to_string(),
                model_scoped,
            ),
            ClassifiedFailure::RateLimited { resets_at_epoch } => (
                resets_at_epoch.unwrap_or_else(|| now.saturating_add(60)),
                "rate_limited".to_string(),
                !norm_model.is_empty(),
            ),
            ClassifiedFailure::Overloaded => (
                now.saturating_add(45),
                "overloaded".to_string(),
                !norm_model.is_empty(),
            ),
            _ => return,
        };
        if model_scoped && norm_model.is_empty() {
            return;
        }
        let clean_model = if model_scoped {
            norm_model
        } else {
            String::new()
        };
        let key = cooldown_key(agent, account_id, &clean_model);
        let account_id = if account_id.trim().is_empty() {
            crate::provider_accounts::DEFAULT_ACCOUNT_ID.to_string()
        } else {
            account_id.trim().to_string()
        };
        {
            let mut map = lock_or_recover(&self.model_cooldowns);
            map.retain(|_, v| v.until_epoch > now);
            map.insert(
                key.clone(),
                ModelCooldownEntry {
                    key,
                    agent: agent.trim().to_string(),
                    model: clean_model,
                    until_epoch,
                    reason,
                    model_scoped,
                    account_id,
                },
            );
        }
        self.save_l1_cooldowns();
    }

    /// これから使うアカウント（アクティブなアカウント）のクールダウンを判定する。
    pub fn is_model_in_cooldown(&self, agent: &str, model: &str) -> Option<ModelCooldownEntry> {
        let account = self.active_provider_account_id(agent);
        self.is_model_in_cooldown_for_account(agent, &account, model)
    }

    pub fn is_model_in_cooldown_for_account(
        &self,
        agent: &str,
        account_id: &str,
        model: &str,
    ) -> Option<ModelCooldownEntry> {
        let now = now_epoch_secs();
        let norm_model = self.normalize_cooldown_model(agent, model);
        let map = lock_or_recover(&self.model_cooldowns);
        if !norm_model.is_empty() {
            let exact_key = cooldown_key(agent, account_id, &norm_model);
            if let Some(entry) = map.get(&exact_key) {
                if entry.until_epoch > now {
                    return Some(entry.clone());
                }
            }
        }
        let provider_key = cooldown_key(agent, account_id, "");
        if let Some(entry) = map.get(&provider_key) {
            if entry.until_epoch > now {
                return Some(entry.clone());
            }
        }
        None
    }

    pub fn clear_model_cooldown(&self, agent: Option<&str>, model: Option<&str>) -> usize {
        self.clear_model_cooldown_for_account(agent, model, None)
    }

    /// `account_id` が `None` なら全アカウント、`Some` ならそのアカウントの分だけ消す。
    pub fn clear_model_cooldown_for_account(
        &self,
        agent: Option<&str>,
        model: Option<&str>,
        account_id: Option<&str>,
    ) -> usize {
        let removed = {
            let mut map = lock_or_recover(&self.model_cooldowns);
            let before = map.len();
            map.retain(|_, entry| {
                let agent_match = agent.is_none_or(|a| a.trim().is_empty() || entry.agent == a.trim());
                let model_match = model.is_none_or(|m| m.trim().is_empty() || entry.model == m.trim());
                let account_match =
                    account_id.is_none_or(|a| a.trim().is_empty() || entry.account_id == a.trim());
                !(agent_match && model_match && account_match)
            });
            before.saturating_sub(map.len())
        };
        if removed > 0 {
            self.save_l1_cooldowns();
        }
        removed
    }

    pub fn agent_kind_slug(agent: &AgentKind) -> &'static str {
        match agent {
            AgentKind::ClaudeCode => "claude_code",
            AgentKind::Codex => "codex",
            AgentKind::Antigravity | AgentKind::Custom(_) => "antigravity",
        }
    }

    pub fn resolve_linked_epic_id(&self, session_id: &str) -> Option<String> {
        let trimmed = session_id.trim();
        if trimmed.is_empty() {
            return None;
        }
        let parent_sid = lock_or_recover(&self.subagent_executions)
            .get(trimmed)
            .and_then(|e| e.parent_session_id.clone())
            .filter(|s| !s.trim().is_empty());
        {
            let board = lock_or_recover(&self.board);
            if let Some(eid) = board
                .cards
                .iter()
                .find(|c| c.id == trimmed || c.sessions.iter().any(|s| s.id == trimmed))
                .and_then(|c| c.epic_id.clone())
            {
                return Some(eid);
            }
            if let Some(ref psid) = parent_sid {
                if let Some(eid) = board
                    .cards
                    .iter()
                    .find(|c| c.id == *psid || c.sessions.iter().any(|s| s.id == *psid))
                    .and_then(|c| c.epic_id.clone())
                {
                    return Some(eid);
                }
            }
        }
        let spine = lock_or_recover(&self.context_spine);
        if spine.epics.contains_key(trimmed) {
            return Some(trimmed.to_string());
        }
        if let Some(ref psid) = parent_sid {
            if spine.epics.contains_key(psid.as_str()) {
                return Some(psid.clone());
            }
        }
        None
    }

    pub fn active_project_id(&self) -> String {
        lock_or_recover(&self.project_registry)
            .active_project_id
            .clone()
    }

    pub fn active_project_prompt_context(
        &self,
    ) -> agent_kanban_core::context_spine::ProjectPromptContext {
        let registry = lock_or_recover(&self.project_registry);
        registry
            .active_project()
            .map(projects::ProjectRecord::to_prompt_context)
            .unwrap_or_default()
    }

    pub fn register_session_project_origin(&self, session_id: &str, repo_path: &str) {
        let storage_root = self.current_repo_path();
        let (project_id, space_id) = {
            let registry = lock_or_recover(&self.project_registry);
            let active = registry.active_project();
            (
                active.map(|p| p.id.clone()).unwrap_or_default(),
                active
                    .map(|p| p.space_id.clone())
                    .unwrap_or_else(|| registry.active_space_id.clone()),
            )
        };
        self.register_session_project_origin_explicit(
            session_id,
            &project_id,
            &space_id,
            &storage_root,
            repo_path,
        );
    }

    pub fn register_session_project_origin_explicit(
        &self,
        session_id: &str,
        project_id: &str,
        space_id: &str,
        storage_root: &str,
        repo_path: &str,
    ) {
        let mut origins = lock_or_recover(&self.session_project_origins);
        origins.insert(
            session_id.to_string(),
            SessionProjectOrigin {
                project_id: project_id.to_string(),
                space_id: space_id.to_string(),
                storage_root: storage_root.to_string(),
                repo_path: repo_path.to_string(),
            },
        );
    }

    pub fn get_projects_activity(&self) -> Vec<ProjectActivitySnapshot> {
        let origins = lock_or_recover(&self.session_project_origins).clone();
        let registry = lock_or_recover(&self.project_registry);
        let active_proj_id = registry.active_project_id.clone();
        let active_space_id = registry.active_space_id.clone();

        let mut map: std::collections::BTreeMap<String, ProjectActivitySnapshot> =
            std::collections::BTreeMap::new();
        for p in &registry.projects {
            map.insert(
                p.id.clone(),
                ProjectActivitySnapshot {
                    project_id: p.id.clone(),
                    space_id: p.space_id.clone(),
                    running_count: 0,
                    awaiting_approval_count: 0,
                    running_session_ids: Vec::new(),
                },
            );
        }
        drop(registry);

        for sid in self.runner.list_session_ids() {
            let Some(snap) = self.runner.snapshot(&sid) else {
                continue;
            };
            if !matches!(
                snap.status,
                SessionStatus::Running | SessionStatus::AwaitingApproval
            ) {
                continue;
            }
            let (pid, sp_id) = origins
                .get(&sid)
                .map(|o| (o.project_id.clone(), o.space_id.clone()))
                .unwrap_or_else(|| (active_proj_id.clone(), active_space_id.clone()));
            if pid.is_empty() {
                continue;
            }
            let entry = map.entry(pid.clone()).or_insert_with(|| ProjectActivitySnapshot {
                project_id: pid,
                space_id: sp_id,
                running_count: 0,
                awaiting_approval_count: 0,
                running_session_ids: Vec::new(),
            });
            if snap.status == SessionStatus::AwaitingApproval {
                entry.awaiting_approval_count += 1;
            } else {
                entry.running_count += 1;
            }
            entry.running_session_ids.push(sid);
        }
        map.into_values().collect()
    }

    pub fn tick_background_engines(self: &std::sync::Arc<Self>) {
        let bg_goals: Vec<std::sync::Arc<goals::GoalStore>> = {
            lock_or_recover(&self.background_goals)
                .values()
                .cloned()
                .collect()
        };
        for store in bg_goals {
            store.tick(self);
        }
        let bg_orchs: Vec<std::sync::Arc<orchestrator::OrchestratorStore>> = {
            lock_or_recover(&self.background_orchestrators)
                .values()
                .cloned()
                .collect()
        };
        for store in bg_orchs {
            store.tick(self);
        }
        DesktopAppState::tick_resident_agents_async(self);
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn reconcile_direct_turn_spine(
        &self,
        session_id: &str,
        snap: &SessionStreamSnapshot,
        _base_event_seq: u64,
    ) {
        if snap.origin != SessionOrigin::Direct
            || !matches!(
                snap.status,
                SessionStatus::Completed | SessionStatus::Failed
            )
        {
            return;
        }
        let dedup_key = (snap.pid.unwrap_or(0), snap.turn_seq);
        {
            let mut rec = lock_or_recover(&self.recorded_direct_turns);
            if rec.get(session_id).copied() == Some(dedup_key) {
                return;
            }
            rec.insert(session_id.to_string(), dedup_key);
        }
        let agent_slug = Self::agent_kind_slug(&snap.agent);
        let mut last_error = String::new();
        let mut last_msg = String::new();
        let mut delta_acc = String::new();
        let mut touched_files: Vec<String> = Vec::new();
        for ev in &snap.events {
            match ev {
                StructuredSessionEvent::TurnFailed { error } if !error.trim().is_empty() => {
                    last_error = error.clone();
                }
                StructuredSessionEvent::AgentMessage { text } if !text.trim().is_empty() => {
                    last_msg = text.clone();
                }
                StructuredSessionEvent::AgentDelta { text } if !text.is_empty() => {
                    if delta_acc.len() < 4096 {
                        delta_acc.push_str(text);
                    }
                }
                StructuredSessionEvent::FileDiff { file_path, .. }
                    if !file_path.trim().is_empty()
                        && touched_files.len() < 12
                        && !touched_files.iter().any(|p| p == file_path) =>
                {
                    touched_files.push(file_path.clone());
                }
                _ => {}
            }
        }
        if last_msg.trim().is_empty() && !delta_acc.trim().is_empty() {
            last_msg = delta_acc;
        }
        if snap.status == SessionStatus::Failed {
            let stderr_tail = snap.raw_lines.last().map(String::as_str).unwrap_or("");
            self.record_model_cooldown_for_session(
                session_id,
                agent_slug,
                snap.system_model.as_deref().unwrap_or(""),
                &last_error,
                stderr_tail,
            );
        }
        let outcome = if snap.status == SessionStatus::Failed {
            format!(
                "failed: {}",
                agent_kanban_core::truncate_utf8_bytes(last_error.trim(), 160)
            )
        } else {
            agent_kanban_core::truncate_utf8_bytes(last_msg.trim(), 180).to_string()
        };
        let open_state = if snap.status == SessionStatus::Failed {
            "failed"
        } else {
            "completed"
        };
        let origin_storage = lock_or_recover(&self.session_project_origins)
            .get(session_id)
            .map(|o| o.storage_root.clone());
        let active_repo = self.current_repo_path();
        if let Some(ref bg_root) = origin_storage {
            if bg_root != &active_repo && !bg_root.trim().is_empty() {
                let snapshot_to_save = {
                    let mut bg_spines = lock_or_recover(&self.background_spines);
                    let spine = bg_spines
                        .entry(bg_root.clone())
                        .or_insert_with(|| ContextSpineStore::load_from_repo(bg_root));
                    let ledger = spine.sessions.entry(session_id.to_string()).or_default();
                    let seq = ledger.append_digest(
                        agent_slug,
                        "",
                        "direct",
                        "direct turn",
                        &outcome,
                        touched_files,
                        open_state,
                    );
                    ledger.record_provider_sync(agent_slug, seq, 0);
                    spine.clone()
                };
                if snapshot_to_save.load_error.is_none() {
                    let _io_guard = lock_or_recover(&self.context_spine_io_lock);
                    let _ = snapshot_to_save.save_to_repo(bg_root);
                }
                return;
            }
        }

        let linked_epic_id = self.resolve_linked_epic_id(session_id);
        {
            let mut spine = lock_or_recover(&self.context_spine);
            let epic_rev = linked_epic_id
                .as_deref()
                .and_then(|eid| spine.epics.get(eid))
                .map(|e| e.rev)
                .unwrap_or(0);
            let ledger = spine
                .sessions
                .entry(session_id.to_string())
                .or_default();
            let seq = ledger.append_digest(
                agent_slug,
                "",
                "direct",
                "direct turn",
                &outcome,
                touched_files,
                open_state,
            );
            ledger.record_provider_sync(agent_slug, seq, epic_rev);
        }
        self.save_context_spine();
    }

    pub fn peek_spine_delta_capsule(
        &self,
        session_id: &str,
        agent_slug: &str,
        is_resume_turn: bool,
        worktree_path: &str,
    ) -> (String, u64, u64) {
        let storage_root = self.current_repo_path();
        self.peek_spine_delta_capsule_for_storage(
            &storage_root,
            &storage_root,
            None,
            session_id,
            agent_slug,
            is_resume_turn,
            worktree_path,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "非アクティブプロジェクトのストレージルートを明示指定して L3/L4 を取得するため")]
    pub fn peek_spine_delta_capsule_for_storage(
        &self,
        storage_root: &str,
        repo_path: &str,
        explicit_epic_id: Option<&str>,
        session_id: &str,
        agent_slug: &str,
        is_resume_turn: bool,
        worktree_path: &str,
    ) -> (String, u64, u64) {
        let active_repo = self.current_repo_path();
        let is_active = storage_root == active_repo || storage_root.trim().is_empty();
        let linked_epic_id = explicit_epic_id
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                if is_active {
                    self.resolve_linked_epic_id(session_id)
                } else {
                    None
                }
            });
        let modified_files: Vec<String> =
            if worktree_path.trim().is_empty() && session_id.trim().is_empty() {
                Vec::new()
            } else {
                let mgr = if is_active || repo_path.trim().is_empty() {
                    self.current_worktree_mgr()
                } else {
                    WorktreeManager::new(repo_path, format!("{}/.worktrees", repo_path))
                };
                mgr.list_worktrees()
                    .into_iter()
                    .find(|wt| {
                        (!worktree_path.trim().is_empty() && wt.path == worktree_path)
                            || (worktree_path.trim().is_empty()
                                && !session_id.trim().is_empty()
                                && wt.path.contains(session_id))
                    })
                    .map(|wt| wt.modified_files)
                    .unwrap_or_default()
            };
        let extract_from_spine = |spine: &ContextSpineStore| -> (String, u64, u64) {
            let epic_board = linked_epic_id
                .as_deref()
                .and_then(|eid| spine.epics.get(eid))
                .cloned();
            if let Some(ledger) = spine.sessions.get(session_id) {
                build_token_safe_delta_capsule(
                    ledger,
                    epic_board.as_ref(),
                    agent_slug,
                    is_resume_turn,
                    &modified_files,
                )
            } else if let Some(board_rec) = epic_board.as_ref() {
                let empty_ledger = SessionContextLedger::new();
                build_token_safe_delta_capsule(
                    &empty_ledger,
                    Some(board_rec),
                    agent_slug,
                    is_resume_turn,
                    &modified_files,
                )
            } else {
                (String::new(), 0, 0)
            }
        };
        let (cap, target_seq, target_epic_rev) = if is_active {
            let spine = lock_or_recover(&self.context_spine);
            extract_from_spine(&spine)
        } else {
            let mut bg_spines = lock_or_recover(&self.background_spines);
            let spine = bg_spines
                .entry(storage_root.to_string())
                .or_insert_with(|| ContextSpineStore::load_from_repo(storage_root));
            extract_from_spine(spine)
        };
        let bounded = if cap.len() > 2400 {
            agent_kanban_core::truncate_utf8_bytes(&cap, 2400).to_string()
        } else {
            cap
        };
        (bounded, target_seq, target_epic_rev)
    }

    pub fn commit_spine_provider_sync(
        &self,
        session_id: &str,
        agent_slug: &str,
        target_seq: u64,
        target_epic_rev: u64,
    ) {
        let storage_root = self.current_repo_path();
        self.commit_spine_provider_sync_for_storage(
            &storage_root,
            session_id,
            agent_slug,
            target_seq,
            target_epic_rev,
        );
    }

    pub fn commit_spine_provider_sync_for_storage(
        &self,
        storage_root: &str,
        session_id: &str,
        agent_slug: &str,
        target_seq: u64,
        target_epic_rev: u64,
    ) {
        if target_seq == 0 && target_epic_rev == 0 {
            return;
        }
        let active_repo = self.current_repo_path();
        if storage_root == active_repo || storage_root.trim().is_empty() {
            {
                let mut spine = lock_or_recover(&self.context_spine);
                let ledger = spine
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                ledger.record_provider_sync(agent_slug, target_seq, target_epic_rev);
            }
            self.save_context_spine();
        } else {
            let snapshot_to_save = {
                let mut bg_spines = lock_or_recover(&self.background_spines);
                let spine = bg_spines
                    .entry(storage_root.to_string())
                    .or_insert_with(|| ContextSpineStore::load_from_repo(storage_root));
                let ledger = spine
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                ledger.record_provider_sync(agent_slug, target_seq, target_epic_rev);
                spine.clone()
            };
            let _spine_io_guard = lock_or_recover(&self.context_spine_io_lock);
            let _ = snapshot_to_save.save_to_repo(storage_root);
        }
    }

    pub fn consume_spine_delta_capsule(
        &self,
        session_id: &str,
        agent_slug: &str,
        is_resume_turn: bool,
        worktree_path: &str,
    ) -> String {
        let (cap, target_seq, target_epic_rev) = self.peek_spine_delta_capsule(
            session_id,
            agent_slug,
            is_resume_turn,
            worktree_path,
        );
        self.commit_spine_provider_sync(session_id, agent_slug, target_seq, target_epic_rev);
        cap
    }

    pub fn record_managed_turn_digest(
        &self,
        session_id: &str,
        agent_slug: &str,
        model_id: &str,
        mode: &str,
        intent: &str,
        outcome: &str,
        touched_files: Vec<String>,
        open_state: &str,
    ) {
        let origin_storage = lock_or_recover(&self.session_project_origins)
            .get(session_id)
            .map(|o| o.storage_root.clone());
        let active_repo = self.current_repo_path();
        if let Some(ref bg_root) = origin_storage {
            if bg_root != &active_repo && !bg_root.trim().is_empty() {
                let snapshot_to_save = {
                    let mut bg_spines = lock_or_recover(&self.background_spines);
                    let spine = bg_spines
                        .entry(bg_root.clone())
                        .or_insert_with(|| ContextSpineStore::load_from_repo(bg_root));
                    let ledger = spine.sessions.entry(session_id.to_string()).or_default();
                    let seq = ledger.append_digest(
                        agent_slug,
                        model_id,
                        mode,
                        intent,
                        outcome,
                        touched_files,
                        open_state,
                    );
                    ledger.record_provider_sync(agent_slug, seq, 0);
                    spine.clone()
                };
                if snapshot_to_save.load_error.is_none() {
                    let _io_guard = lock_or_recover(&self.context_spine_io_lock);
                    let _ = snapshot_to_save.save_to_repo(bg_root);
                }
                return;
            }
        }

        let linked_epic_from_board = {
            let board = lock_or_recover(&self.board);
            board
                .cards
                .iter()
                .find(|c| c.sessions.iter().any(|s| s.id == session_id))
                .and_then(|c| c.epic_id.clone())
        };
        {
            let mut spine = lock_or_recover(&self.context_spine);
            let linked_epic_id = linked_epic_from_board.or_else(|| {
                if spine.epics.contains_key(session_id) {
                    Some(session_id.to_string())
                } else {
                    None
                }
            });
            let epic_rev = linked_epic_id
                .as_deref()
                .and_then(|eid| spine.epics.get(eid))
                .map(|e| e.rev)
                .unwrap_or(0);
            let ledger = spine
                .sessions
                .entry(session_id.to_string())
                .or_default();
            let seq = ledger.append_digest(
                agent_slug,
                model_id,
                mode,
                intent,
                outcome,
                touched_files,
                open_state,
            );
            ledger.record_provider_sync(agent_slug, seq, epic_rev);
        }
        self.save_context_spine();
    }
}
