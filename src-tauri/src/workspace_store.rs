use crate::{goals, now_epoch_secs, orchestrator, projects, subagents, ContextSpineStore, DesktopAppState};
use agent_kanban_core::{
    atomic_write_string,
    harness2::HarnessProfile,
    json::{escape_json_str, JsonValue},
    lock_or_recover,
    mcp::AgentToolRegistry,
    worktree::WorktreeManager,
};
use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::SystemTime;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkspaceFileFingerprint {
    exists: bool,
    modified: Option<SystemTime>,
    len: u64,
}

impl WorkspaceFileFingerprint {
    fn of(path: &Path) -> Self {
        match fs::symlink_metadata(path) {
            Ok(meta) => Self {
                exists: true,
                modified: meta.modified().ok(),
                len: meta.len(),
            },
            Err(_) => Self {
                exists: false,
                modified: None,
                len: 0,
            },
        }
    }
}

#[derive(Clone)]
pub(crate) struct CachedWorkspaceSnapshot {
    fingerprint: WorkspaceFileFingerprint,
    legacy_fingerprint: WorkspaceFileFingerprint,
    raw: String,
    parsed: JsonValue,
}

pub(crate) const WORKSPACE_STATE_CACHE_MAX_ENTRIES: usize = 4;
pub(crate) const WORKSPACE_STATE_CACHE_MIN_BYTES: u64 = 4096;

#[derive(Clone, Debug)]
pub(crate) struct WorkspaceMetadataCache {
    pub(crate) repo: String,
    pub(crate) loaded: bool,
    pub(crate) restore_error: Option<String>,
    pub(crate) fingerprint: WorkspaceFileFingerprint,
    pub(crate) legacy_fingerprint: WorkspaceFileFingerprint,
    pub(crate) workspace_save_version: Option<u64>,
    pub(crate) ui_session_state: Option<JsonValue>,
    pub(crate) execution_config_version: u64,
    pub(crate) computer_auto_verify_shot: bool,
    pub(crate) workspace_subagent: subagents::SubagentOverrides,
}

impl Default for WorkspaceMetadataCache {
    fn default() -> Self {
        Self {
            repo: String::new(),
            loaded: false,
            restore_error: None,
            fingerprint: WorkspaceFileFingerprint::default(),
            legacy_fingerprint: WorkspaceFileFingerprint::default(),
            workspace_save_version: None,
            ui_session_state: None,
            execution_config_version: 0,
            computer_auto_verify_shot: true,
            workspace_subagent: subagents::SubagentOverrides::default(),
        }
    }
}

impl DesktopAppState {
    pub(crate) fn extract_workspace_subagent(parsed: &JsonValue) -> subagents::SubagentOverrides {
        parsed
            .pointer("/uiSessionState/executionConfig/subagent")
            .filter(|config| config.as_object().is_some())
            .or_else(|| parsed.pointer("/uiSessionState/executionConfig/orchestrator/worker"))
            .map(|config| subagents::SubagentOverrides::read(config, "agent", "modelId", "effort"))
            .filter(|config| subagents::supported_agent(&config.agent))
            .unwrap_or_default()
    }

    pub(crate) fn update_workspace_metadata_locked(
        &self,
        repo: &str,
        parsed: Option<&JsonValue>,
        restore_error: Option<String>,
    ) {
        let state_file = Self::state_file_path_for_repo(repo);
        let legacy_file = Path::new(repo).join(".agent-kanban/workspace-state.json");
        let mut cache = lock_or_recover(&self.workspace_metadata);
        cache.repo = repo.to_string();
        cache.loaded = true;
        cache.restore_error = restore_error;
        cache.fingerprint = WorkspaceFileFingerprint::of(Path::new(&state_file));
        cache.legacy_fingerprint = WorkspaceFileFingerprint::of(&legacy_file);
        if let Some(parsed) = parsed {
            let ui = parsed.get("uiSessionState");
            cache.workspace_save_version = parsed
                .get("workspaceSaveVersion")
                .and_then(JsonValue::as_u64);
            cache.ui_session_state = ui.cloned();
            cache.execution_config_version = Self::execution_settings_version(ui);
            cache.computer_auto_verify_shot = parsed
                .get("computerAutoVerifyShot")
                .and_then(JsonValue::as_bool)
                .unwrap_or(true);
            cache.workspace_subagent = Self::extract_workspace_subagent(parsed);
        } else {
            cache.workspace_save_version = None;
            cache.ui_session_state = None;
            cache.execution_config_version = 0;
            cache.computer_auto_verify_shot = true;
            cache.workspace_subagent = subagents::SubagentOverrides::default();
        }
    }

    pub(crate) fn extract_global_subagent(parsed: &JsonValue) -> Option<subagents::SubagentOverrides> {
        parsed
            .pointer("/composerState/executionConfig/subagent")
            .filter(|config| config.as_object().is_some())
            .map(|config| subagents::SubagentOverrides::read(config, "agent", "modelId", "effort"))
            .filter(|config| subagents::supported_agent(&config.agent))
    }

    /// A session's own composer setting (e.g. `/executionConfig/orchestrator/planner`) from the loaded workspace.
    pub(crate) fn session_composer_value(&self, session_id: &str, pointer: &str) -> Option<JsonValue> {
        let repo = self.current_repo_path();
        let cache = lock_or_recover(&self.workspace_metadata);
        if !cache.loaded || cache.repo != repo {
            return None;
        }
        let key = session_id
            .strip_prefix("quick:")
            .or_else(|| session_id.strip_prefix("sub:"))
            .unwrap_or(session_id);
        cache
            .ui_session_state
            .as_ref()?
            .get("sessionComposerSettings")?
            .get(key)?
            .pointer(pointer)
            .cloned()
    }

    /// The new-session composer default (e.g. `/executionConfig/orchestrator/planner`) from global settings.
    pub(crate) fn global_composer_value(&self, pointer: &str) -> Option<JsonValue> {
        let parsed = JsonValue::parse(&self.load_global_settings_json()).ok()?;
        parsed.get("composerState")?.pointer(pointer).cloned()
    }

    pub(crate) fn cached_workspace_subagent(&self) -> subagents::SubagentOverrides {
        if let Some(global_sub) = lock_or_recover(&self.global_subagent_override).clone() {
            return global_sub;
        }
        let global_path = self.global_config_file_path();
        if let Ok(raw) = fs::read_to_string(&global_path) {
            if let Ok(parsed) = JsonValue::parse(raw.trim()) {
                if let Some(global_sub) = Self::extract_global_subagent(&parsed) {
                    *lock_or_recover(&self.global_subagent_override) = Some(global_sub.clone());
                    return global_sub;
                }
            }
        }
        let repo = self.current_repo_path();
        let cache = lock_or_recover(&self.workspace_metadata);
        if cache.loaded && cache.repo == repo {
            return cache.workspace_subagent.clone();
        }
        subagents::SubagentOverrides::default()
    }

    pub(crate) fn cached_computer_auto_verify_shot(&self) -> bool {
        let repo = self.current_repo_path();
        let cache = lock_or_recover(&self.workspace_metadata);
        if cache.loaded && cache.repo == repo {
            return cache.computer_auto_verify_shot;
        }
        true
    }

    /// Ensures the in-memory workspace metadata cache reflects `repo`, reading and parsing
    /// `workspace-state.json` only when the cache is cold, had a prior restore error, or the
    /// on-disk file fingerprint changed. Returns `Some(parsed)` only if disk was just read.
    pub(crate) fn ensure_workspace_metadata(
        &self,
        _io_guard: &std::sync::MutexGuard<'_, ()>,
        repo: &str,
    ) -> Result<(WorkspaceMetadataCache, Option<JsonValue>), String> {
        let state_file = Self::state_file_path_for_repo(repo);
        let legacy_file = Path::new(repo).join(".agent-kanban/workspace-state.json");
        let fp = WorkspaceFileFingerprint::of(Path::new(&state_file));
        let legacy_fp = WorkspaceFileFingerprint::of(&legacy_file);
        {
            let cache = lock_or_recover(&self.workspace_metadata);
            if cache.loaded
                && cache.repo == repo
                && cache.restore_error.is_none()
                && cache.fingerprint == fp
                && cache.legacy_fingerprint == legacy_fp
                && (fp.exists || !Self::corrupt_backup_exists(Path::new(&state_file))?)
            {
                return Ok((cache.clone(), None));
            }
        }
        match self.read_workspace_state_for_repo_cached(_io_guard, repo) {
            Ok(Some((_, parsed))) => {
                self.update_workspace_metadata_locked(repo, Some(&parsed), None);
                let cache = lock_or_recover(&self.workspace_metadata).clone();
                Ok((cache, Some(parsed)))
            }
            Ok(None) => {
                self.update_workspace_metadata_locked(repo, None, None);
                let cache = lock_or_recover(&self.workspace_metadata).clone();
                Ok((cache, None))
            }
            Err(err) => {
                self.update_workspace_metadata_locked(repo, None, Some(err.clone()));
                Err(err)
            }
        }
    }

    pub(crate) fn corrupt_backup_exists(path: &Path) -> Result<bool, String> {
        let Some(parent) = path.parent() else {
            return Ok(false);
        };
        let entries = match fs::read_dir(parent) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(format!(
                    "failed to read workspace state {}: {error}",
                    path.display()
                ));
            }
        };
        for entry in entries {
            let name = entry
                .map_err(|error| {
                    format!("failed to read workspace state {}: {error}", path.display())
                })?
                .file_name();
            let name = name.to_string_lossy();
            if name.starts_with("workspace-state.json.corrupt.") && name.ends_with(".bak") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Switches the active repository path (validating that the directory exists)
    /// and reloads that repository's `HarnessProfile`, `AgentToolRegistry`, and persisted state
    /// WITHOUT stopping running sessions in other Projects.
    pub fn switch_repository(&self, new_repo_path: &str) -> Result<String, String> {
        let trimmed = new_repo_path.trim();
        if trimmed.is_empty() {
            return Err("empty repository path".to_string());
        }
        let path_obj = Path::new(trimmed);
        if !path_obj.exists() || !path_obj.is_dir() {
            return Err(format!("directory '{}' does not exist", trimmed));
        }
        let resolved = projects::resolve_project_repo_root(trimmed);
        let _ = self.switch_storage_root_internal(&resolved, true)?;
        Ok(resolved)
    }

    /// Switches the active Project by ID without stopping running sessions in background Projects.
    pub fn switch_project(
        &self,
        project_id: &str,
    ) -> Result<(projects::ProjectRecord, Option<String>), String> {
        let chiasma_home = self.chiasma_home_dir();
        let (target_storage_root, project_record) = {
            let mut registry = lock_or_recover(&self.project_registry);
            let Some(proj) = registry.find_by_id_mut(project_id) else {
                return Err("プロジェクトが見つかりません".to_string());
            };
            if !proj.repo_path_exists() {
                return Err("リンク先フォルダが見つかりません。アーカイブするかフォルダを再設定してください".to_string());
            }
            proj.last_opened_at_epoch = now_epoch_secs();
            let rec = proj.clone();
            let root = projects::ProjectRegistryStore::storage_root_for_project(&chiasma_home, &rec);
            registry.active_project_id = rec.id.clone();
            if registry.spaces.iter().any(|s| s.id == rec.space_id) {
                registry.active_space_id = rec.space_id.clone();
            }
            let _ = registry.save(&chiasma_home);
            (root, rec)
        };
        let saved_raw = self.switch_storage_root_internal(&target_storage_root, false)?;
        Ok((project_record, saved_raw))
    }

    pub(crate) fn switch_storage_root_internal(
        &self,
        resolved: &str,
        sync_project_registry: bool,
    ) -> Result<Option<String>, String> {
        let _io_guard = lock_or_recover(&self.state_io_lock);
        let saved_state = self
            .read_workspace_state_for_repo_cached(&_io_guard, resolved)?
            .map(|(_, mut parsed)| {
                Self::hydrate_session_logs_value(resolved, &mut parsed, true);
                let raw = parsed.to_json_string();
                (raw, parsed)
            });
        let prev_repo = self.current_repo_path();

        // Keep running sessions alive across Project/Repo switches.
        // Park the outgoing ContextSpine & active Goal/Orchestrator stores into background maps.
        self.repo_generation.fetch_add(1, Ordering::SeqCst);
        {
            let _spine_io_guard = lock_or_recover(&self.context_spine_io_lock);
            let outgoing_spine = lock_or_recover(&self.context_spine).clone();
            if !prev_repo.is_empty() && prev_repo != resolved {
                lock_or_recover(&self.background_spines)
                    .insert(prev_repo.clone(), outgoing_spine);
            }
            {
                let mut guard = lock_or_recover(&self.active_repo_path);
                *guard = resolved.to_string();
            }
            let next_spine = lock_or_recover(&self.background_spines)
                .remove(resolved)
                .unwrap_or_else(|| ContextSpineStore::load_from_repo(resolved));
            {
                let mut spine = lock_or_recover(&self.context_spine);
                *spine = next_spine;
            }
        }
        self.update_workspace_metadata_locked(
            resolved,
            saved_state.as_ref().map(|(_, parsed)| parsed),
            None,
        );
        let mgr = WorktreeManager::new(resolved, format!("{}/.worktrees", resolved));
        let (_, repo_name, _) = mgr.detect_git_metadata();
        {
            let mut profile = lock_or_recover(&self.harness_profile);
            *profile = HarnessProfile::auto_profile_repo(Path::new(resolved), &repo_name);
        }
        {
            let mut capsules = lock_or_recover(&self.compressed_capsules);
            capsules.clear();
        }
        {
            let mut board = lock_or_recover(&self.board);
            board.project_name = repo_name;
            board.cards.clear();
        }
        {
            let mut mutations = lock_or_recover(&self.mcp_board_mutations);
            mutations.0 = 0;
            mutations.1.clear();
        }
        let cua_bin = self.cua_binary_path();
        {
            let mut reg = lock_or_recover(&self.tool_registry);
            *reg = AgentToolRegistry::default_with_discovery(resolved, &cua_bin);
        }
        if let Some((_, parsed)) = &saved_state {
            self.sync_harness_from_parsed(parsed);
        } else if let Ok(empty_parsed) = JsonValue::parse(Self::EMPTY_WORKSPACE_STATE) {
            self.sync_harness_from_parsed(&empty_parsed);
        }
        self.load_repo_tiers_if_newer(resolved);

        if !prev_repo.is_empty() && prev_repo != resolved {
            if self.goals.has_active_run_in(None) {
                lock_or_recover(&self.background_goals).insert(
                    prev_repo.clone(),
                    std::sync::Arc::new(goals::GoalStore::new(&prev_repo)),
                );
            }
            if self.orchestrator.has_records() {
                lock_or_recover(&self.background_orchestrators).insert(
                    prev_repo.clone(),
                    std::sync::Arc::new(orchestrator::OrchestratorStore::new(&prev_repo)),
                );
            }
        }
        lock_or_recover(&self.background_goals).remove(resolved);
        lock_or_recover(&self.background_orchestrators).remove(resolved);

        self.goals.switch_repo(resolved);
        self.orchestrator.switch_repo(resolved);

        if sync_project_registry {
            let chiasma_home = projects::resolve_chiasma_home_dir(&self.boot_repo_path, resolved);
            let mut registry = lock_or_recover(&self.project_registry);
            registry.ensure_project_for_repo(resolved);
            let _ = registry.save(&chiasma_home);
        }
        Ok(saved_state.map(|(raw, _)| raw))
    }

    pub(crate) fn is_nonnegative_js_safe_integer(value: &JsonValue) -> bool {
        value.as_f64().is_some_and(|number| {
            (0.0..=9_007_199_254_740_991.0).contains(&number) && number.fract() == 0.0
        })
    }

    pub(crate) fn validate_execution_settings_version(ui: Option<&JsonValue>) -> Result<(), String> {
        if ui
            .and_then(|ui| ui.get("executionConfigVersion"))
            .is_some_and(|value| !Self::is_nonnegative_js_safe_integer(value))
        {
            return Err("invalid executionConfigVersion".to_string());
        }
        Ok(())
    }

    pub(crate) fn execution_settings_version(ui: Option<&JsonValue>) -> u64 {
        ui.filter(|ui| {
            ui.get("executionConfig")
                .and_then(JsonValue::as_object)
                .is_some()
        })
        .and_then(|ui| ui.get("executionConfigVersion"))
        .and_then(JsonValue::as_u64)
        .unwrap_or(0)
    }

    pub(crate) fn save_composer_execution_settings_json(
        &self,
        raw_json: &str,
    ) -> Result<(), String> {
        let parsed = JsonValue::parse(raw_json)?;
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repository = self.current_repo_path();
        if !Path::new(&repository).is_dir() {
            return Err("repository directory does not exist".to_string());
        }
        if parsed
            .get("workspaceRepository")
            .and_then(JsonValue::as_str)
            != Some(repository.as_str())
        {
            return Err("workspace changed before the save completed".to_string());
        }
        Self::validate_execution_settings_version(Some(&parsed))?;
        let version = Self::execution_settings_version(Some(&parsed));
        if version == 0 {
            return Err("invalid execution settings".to_string());
        }
        let (cached, just_read) = self.ensure_workspace_metadata(&io_guard, &repository)?;
        if cached.execution_config_version >= version {
            return Ok(());
        }
        let state_file = Self::state_file_path_for_repo(&repository);
        let path = Path::new(&state_file);
        let disk_parsed = match just_read {
            Some(p) => Some(p),
            None => self
                .read_workspace_state_for_repo_cached(&io_guard, &repository)?
                .map(|(_, p)| p),
        };
        let mut workspace = match disk_parsed {
            Some(p) => p
                .as_object()
                .cloned()
                .ok_or("invalid workspace state")?,
            None => {
                let JsonValue::Object(empty) = JsonValue::parse(Self::EMPTY_WORKSPACE_STATE)?
                else {
                    unreachable!("empty workspace state must be an object");
                };
                empty
            }
        };
        let ui = workspace.get("uiSessionState");
        if Self::execution_settings_version(ui) >= version {
            return Ok(());
        }
        let merged_ui = Self::merge_execution_settings(ui, &parsed);
        workspace.insert("uiSessionState".to_string(), merged_ui);
        let updated_val = JsonValue::Object(workspace);
        let serialized = updated_val.to_json_string();
        atomic_write_string(path, &serialized)
            .map_err(|error| format!("failed to write execution settings: {error}"))?;
        self.store_workspace_state_cache_locked(&repository, &serialized, &updated_val);
        self.update_workspace_metadata_locked(&repository, Some(&updated_val), None);
        Ok(())
    }

    pub(crate) fn merge_execution_settings(ui: Option<&JsonValue>, settings: &JsonValue) -> JsonValue {
        let mut merged = ui
            .and_then(JsonValue::as_object)
            .cloned()
            .unwrap_or_default();
        for key in ["executionConfig", "executionConfigVersion", "goalMode"] {
            if let Some(value) = settings.get(key) {
                merged.insert(key.to_string(), value.clone());
            } else {
                merged.remove(key);
            }
        }
        JsonValue::Object(merged)
    }

    pub(crate) const EMPTY_WORKSPACE_STATE: &str = r#"{"epics":[],"quickSessions":[],"compressedCapsules":[],"settings":{"defaultWorkerAgent":"codex","defaultConductorAgent":"codex","defaultReviewerAgent":"codex"}}"#;

    pub(crate) fn parse_workspace_state(raw: &str, repository: &str) -> Result<JsonValue, String> {
        if raw.trim().is_empty() {
            return Err("workspace state is empty".to_string());
        }
        let parsed = JsonValue::parse(raw).map_err(|error| format!("invalid JSON: {error}"))?;
        if parsed.get("error").is_some() {
            return Err("invalid workspace state".to_string());
        }
        if parsed
            .get("workspaceRepository")
            .is_some_and(|value| value.as_str() != Some(repository))
        {
            return Err("invalid workspaceRepository for the active repository".to_string());
        }
        if parsed
            .get("workspaceSaveVersion")
            .is_some_and(|value| !Self::is_nonnegative_js_safe_integer(value))
        {
            return Err("invalid workspaceSaveVersion".to_string());
        }
        let epics = parsed.get("epics");
        let quick_sessions = parsed.get("quickSessions");
        let has_id = |value: &JsonValue| value.get("id").and_then(JsonValue::as_str).is_some();
        let is_session = |value: &JsonValue| {
            has_id(value)
                && Self::is_optional_workspace_list(value.get("sessionLogs"), |log| {
                    log.get("content").and_then(JsonValue::as_str).is_some()
                        && Self::is_optional_workspace_list(log.get("images"), |image| {
                            image.as_object().is_some()
                        })
                })
        };
        if (epics.is_none() && quick_sessions.is_none())
            || epics.is_some_and(|value| {
                !value.as_array().is_some_and(|epics| {
                    epics.iter().all(|epic| {
                        has_id(epic)
                            && epic
                                .get("items")
                                .and_then(JsonValue::as_array)
                                .is_some_and(|items| items.iter().all(is_session))
                    })
                })
            })
            || quick_sessions.is_some_and(|value| {
                !value
                    .as_array()
                    .is_some_and(|sessions| sessions.iter().all(is_session))
            })
        {
            return Err("invalid workspace session lists".to_string());
        }
        Ok(parsed)
    }

    pub(crate) fn is_optional_workspace_list(
        value: Option<&JsonValue>,
        is_entry: impl FnMut(&JsonValue) -> bool,
    ) -> bool {
        match value {
            None | Some(JsonValue::Null) => true,
            Some(JsonValue::Array(entries)) => entries.iter().all(is_entry),
            _ => false,
        }
    }

    pub(crate) fn backup_corrupt_workspace_state(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let backup = path.with_file_name("workspace-state.json.corrupt.bak");
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(()),
            Err(error) => return Err(error),
        };
        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&backup);
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn read_workspace_state_file(
        path: &Path,
        repository: &str,
    ) -> Result<Option<(String, JsonValue)>, String> {
        let read_error = |error: std::io::Error| {
            format!("failed to read workspace state {}: {error}", path.display())
        };
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                // A dangling symlink still occupies the state path.
                match fs::symlink_metadata(path) {
                    Ok(_) => return Err(read_error(error)),
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(read_error(error)),
                }
                // Older versions moved corrupt files aside. Their backups still mark a failed restore.
                match fs::read_dir(path.parent().expect("workspace state directory")) {
                    Ok(entries) => {
                        for entry in entries {
                            let name = entry.map_err(read_error)?.file_name();
                            let name = name.to_string_lossy();
                            if name.starts_with("workspace-state.json.corrupt.")
                                && name.ends_with(".bak")
                            {
                                return Err(format!(
                                    "workspace state {} is missing and a corruption backup exists",
                                    path.display()
                                ));
                            }
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(read_error(error)),
                }
                return Ok(None);
            }
            Err(error) => return Err(read_error(error)),
        };
        let result = std::str::from_utf8(&bytes)
            .map_err(|error| format!("invalid UTF-8: {error}"))
            .and_then(|raw| {
                Self::parse_workspace_state(raw, repository)
                    .map(|parsed| (raw.trim().to_string(), parsed))
            });
        match result {
            Ok(saved) => Ok(Some(saved)),
            Err(error) => {
                // Keep the original in place so a retry cannot mistake corruption for a new workspace.
                let mut message = format!(
                    "failed to restore workspace state {}: {error}",
                    path.display()
                );
                if !bytes.is_empty() {
                    if let Err(error) = Self::backup_corrupt_workspace_state(path, &bytes) {
                        message.push_str(&format!("; failed to back up workspace state: {error}"));
                    }
                }
                Err(message)
            }
        }
    }

    /// Reads the current format, migrating a legacy file only after it has been validated.
    /// Callers hold `state_io_lock` for the read and any following write.
    pub(crate) fn read_workspace_state_for_repo(repo: &str) -> Result<Option<(String, JsonValue)>, String> {
        let state_file = Self::state_file_path_for_repo(repo);
        let path = Path::new(&state_file);
        if let Some(saved) = Self::read_workspace_state_file(path, repo)? {
            return Ok(Some(saved));
        }
        let legacy_path = Path::new(repo).join(".agent-kanban/workspace-state.json");
        let saved = Self::read_workspace_state_file(&legacy_path, repo)?;
        if let Some((raw, _)) = &saved {
            atomic_write_string(path, raw)
                .map_err(|error| format!("failed to migrate workspace state: {error}"))?;
        }
        Ok(saved)
    }

    pub(crate) fn invalidate_workspace_state_cache(&self, repo: &str) {
        let mut cache = lock_or_recover(&self.workspace_state_cache);
        cache.retain(|(r, _)| r != repo);
    }

    pub(crate) fn store_workspace_state_cache_locked(&self, repo: &str, raw: &str, parsed: &JsonValue) {
        let state_file = Self::state_file_path_for_repo(repo);
        let legacy_file = Path::new(repo).join(".agent-kanban/workspace-state.json");
        let fp = WorkspaceFileFingerprint::of(Path::new(&state_file));
        let legacy_fp = WorkspaceFileFingerprint::of(&legacy_file);
        let mut cache = lock_or_recover(&self.workspace_state_cache);
        cache.retain(|(r, _)| r != repo);
        if !fp.exists || (raw.len() as u64) < WORKSPACE_STATE_CACHE_MIN_BYTES {
            return;
        }
        if cache.len() >= WORKSPACE_STATE_CACHE_MAX_ENTRIES {
            cache.pop_front();
        }
        cache.push_back((
            repo.to_string(),
            CachedWorkspaceSnapshot {
                fingerprint: fp,
                legacy_fingerprint: legacy_fp,
                raw: raw.to_string(),
                parsed: parsed.clone(),
            },
        ));
    }

    pub(crate) fn read_workspace_state_for_repo_cached(
        &self,
        _io_guard: &std::sync::MutexGuard<'_, ()>,
        repo: &str,
    ) -> Result<Option<(String, JsonValue)>, String> {
        let state_file = Self::state_file_path_for_repo(repo);
        let legacy_file = Path::new(repo).join(".agent-kanban/workspace-state.json");
        let fp = WorkspaceFileFingerprint::of(Path::new(&state_file));
        let legacy_fp = WorkspaceFileFingerprint::of(&legacy_file);
        if fp.exists && fp.len >= WORKSPACE_STATE_CACHE_MIN_BYTES {
            let mut hit: Option<(String, JsonValue)> = None;
            {
                let mut cache = lock_or_recover(&self.workspace_state_cache);
                if let Some(pos) = cache.iter().position(|(r, snap)| {
                    r == repo
                        && snap.fingerprint == fp
                        && snap.legacy_fingerprint == legacy_fp
                }) {
                    if let Some((r, snap)) = cache.remove(pos) {
                        hit = Some((snap.raw.clone(), snap.parsed.clone()));
                        cache.push_back((r, snap));
                    }
                }
            }
            if let Some(cached) = hit {
                if !Self::corrupt_backup_exists(Path::new(&state_file))? {
                    return Ok(Some(cached));
                }
                self.invalidate_workspace_state_cache(repo);
            }
        }
        match Self::read_workspace_state_for_repo(repo) {
            Ok(Some((raw, parsed))) => {
                self.store_workspace_state_cache_locked(repo, &raw, &parsed);
                Ok(Some((raw, parsed)))
            }
            Ok(None) => {
                self.invalidate_workspace_state_cache(repo);
                Ok(None)
            }
            Err(err) => {
                self.invalidate_workspace_state_cache(repo);
                Err(err)
            }
        }
    }

    /// Loads the persisted frontend workspace state, returning empty defaults only for a new workspace.
    pub fn load_workspace_state_json(&self) -> Result<String, String> {
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        match self.read_workspace_state_for_repo_cached(&io_guard, &repo) {
            Ok(Some((raw, mut parsed))) => {
                let hydrated = Self::hydrate_session_logs_value(&repo, &mut parsed, false);
                self.update_workspace_metadata_locked(&repo, Some(&parsed), None);
                self.sync_harness_from_parsed(&parsed);
                drop(io_guard);
                Ok(if hydrated { parsed.to_json_string() } else { raw })
            }
            Ok(None) => {
                self.update_workspace_metadata_locked(&repo, None, None);
                drop(io_guard);
                Ok(Self::EMPTY_WORKSPACE_STATE.to_string())
            }
            Err(err) => {
                self.update_workspace_metadata_locked(&repo, None, Some(err.clone()));
                Err(err)
            }
        }
    }

    pub(crate) fn read_active_workspace_state(&self) -> Result<(String, Option<String>), String> {
        let _io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        match self.read_workspace_state_for_repo_cached(&_io_guard, &repo) {
            Ok(Some((raw, mut parsed))) => {
                let hydrated = Self::hydrate_session_logs_value(&repo, &mut parsed, true);
                self.update_workspace_metadata_locked(&repo, Some(&parsed), None);
                Ok((repo, Some(if hydrated { parsed.to_json_string() } else { raw })))
            }
            Ok(None) => {
                self.update_workspace_metadata_locked(&repo, None, None);
                Ok((repo, None))
            }
            Err(err) => {
                self.update_workspace_metadata_locked(&repo, None, Some(err.clone()));
                Err(err)
            }
        }
    }

    pub(crate) fn sanitize_session_filename(session_id: &str) -> String {
        let mut out = String::with_capacity(session_id.len());
        for b in session_id.bytes() {
            if b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-' {
                out.push(b as char);
            } else {
                use std::fmt::Write as _;
                let _ = write!(out, "_x{:02x}", b);
            }
        }
        if out.is_empty() || out == "." || out == ".." {
            "_session".to_string()
        } else {
            out
        }
    }

    pub(crate) fn session_logs_file_path(repo: &str, session_id: &str) -> PathBuf {
        Path::new(repo)
            .join(".chiasma")
            .join("sessions")
            .join(format!("{}.json", Self::sanitize_session_filename(session_id)))
    }

    pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf29ce484222325;
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash
    }

    pub(crate) fn merge_session_log_entries(
        existing: Vec<JsonValue>,
        incoming: Vec<JsonValue>,
    ) -> Vec<JsonValue> {
        let mut merged: Vec<JsonValue> = Vec::with_capacity(existing.len() + incoming.len());
        let mut id_index: HashMap<String, usize> = HashMap::new();
        for entry in existing.into_iter().chain(incoming) {
            let entry_id = entry
                .get("id")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(id) = entry_id {
                if let Some(&idx) = id_index.get(&id) {
                    merged[idx] = entry;
                    continue;
                }
                id_index.insert(id, merged.len());
            }
            merged.push(entry);
        }
        merged
    }

    fn read_externalized_session_logs(log_path: &Path) -> Option<Vec<JsonValue>> {
        let raw = fs::read_to_string(log_path).ok()?;
        match JsonValue::parse(&raw).ok()? {
            JsonValue::Array(entries) => Some(entries),
            _ => None,
        }
    }

    pub(crate) fn externalize_session_obj(
        &self,
        repo: &str,
        obj: &mut std::collections::BTreeMap<String, JsonValue>,
    ) -> bool {
        const EXTERNALIZE_MIN_BYTES: usize = 1024;
        let Some(session_id) = obj
            .get("id")
            .and_then(JsonValue::as_str)
            .map(str::to_string)
        else {
            return false;
        };
        let logs_loaded = obj.get("logsLoaded").and_then(JsonValue::as_bool);
        let ext_count = obj
            .get("externalizedLogCount")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let logs_arr = obj
            .get("sessionLogs")
            .and_then(JsonValue::as_array)
            .map(|a| a.to_vec())
            .unwrap_or_default();

        let log_path = Self::session_logs_file_path(repo, &session_id);
        if logs_loaded == Some(false) && logs_arr.is_empty() && (ext_count > 0 || log_path.is_file())
        {
            // Unloaded lazy stub: preserve externalized file on disk untouched.
            return false;
        }

        if logs_arr.is_empty() {
            if log_path.is_file() {
                let _ = fs::remove_file(&log_path);
            }
            lock_or_recover(&self.session_log_hashes)
                .remove(&(repo.to_string(), session_id));
            let had_meta = obj.remove("externalizedLogCount").is_some()
                || obj.remove("logsLoaded").is_some();
            return had_meta;
        }

        let merged_logs = if logs_loaded == Some(false) && log_path.is_file() {
            let Some(existing_logs) = Self::read_externalized_session_logs(&log_path) else {
                // Keep disk history untouched if existing externalized logs cannot be read.
                return false;
            };
            Self::merge_session_log_entries(existing_logs, logs_arr)
        } else {
            logs_arr
        };

        let log_count = merged_logs.len() as u64;
        let serialized_logs = JsonValue::Array(merged_logs).to_json_string();
        if serialized_logs.len() < EXTERNALIZE_MIN_BYTES && !log_path.is_file() {
            return false;
        }
        let sig = (serialized_logs.len(), Self::fnv1a_64(serialized_logs.as_bytes()));
        let key = (repo.to_string(), session_id);
        let already_written = {
            let hashes = lock_or_recover(&self.session_log_hashes);
            hashes.get(&key).copied() == Some(sig) && log_path.is_file()
        };
        if !already_written {
            if let Some(parent) = log_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if atomic_write_string(&log_path, &serialized_logs).is_ok() {
                lock_or_recover(&self.session_log_hashes).insert(key, sig);
            } else {
                // Keep inline logs if disk write fails.
                return false;
            }
        }
        obj.insert("sessionLogs".to_string(), JsonValue::Array(Vec::new()));
        obj.insert("externalizedLogCount".to_string(), JsonValue::Uint(log_count));
        obj.remove("logsLoaded");
        true
    }

    pub(crate) fn externalize_workspace_session_logs(&self, repo: &str, parsed: &mut JsonValue) -> bool {
        let JsonValue::Object(ref mut root) = parsed else {
            return false;
        };
        let mut changed = false;
        if let Some(JsonValue::Array(ref mut quicks)) = root.get_mut("quickSessions") {
            for qs in quicks.iter_mut() {
                if let JsonValue::Object(ref mut obj) = qs {
                    if self.externalize_session_obj(repo, obj) {
                        changed = true;
                    }
                }
            }
        }
        if let Some(JsonValue::Array(ref mut epics)) = root.get_mut("epics") {
            for ep in epics.iter_mut() {
                if let JsonValue::Object(ref mut ep_map) = ep {
                    if let Some(JsonValue::Array(ref mut items)) = ep_map.get_mut("items") {
                        for item in items.iter_mut() {
                            if let JsonValue::Object(ref mut obj) = item {
                                if self.externalize_session_obj(repo, obj) {
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        changed
    }

    pub(crate) fn hydrate_session_obj(
        repo: &str,
        obj: &mut std::collections::BTreeMap<String, JsonValue>,
        active_only_lazy: bool,
        active_quick_id: Option<&str>,
        active_sub_id: Option<&str>,
    ) -> bool {
        const LAZY_THRESHOLD_BYTES: u64 = 64 * 1024;
        let Some(session_id) = obj
            .get("id")
            .and_then(JsonValue::as_str)
            .map(str::to_string)
        else {
            return false;
        };
        let inline_non_empty = obj
            .get("sessionLogs")
            .and_then(JsonValue::as_array)
            .is_some_and(|a| !a.is_empty());
        if inline_non_empty {
            return false;
        }
        let log_path = Self::session_logs_file_path(repo, &session_id);
        let Ok(meta) = fs::metadata(&log_path) else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        let is_active = active_quick_id == Some(session_id.as_str())
            || active_sub_id == Some(session_id.as_str());
        if active_only_lazy && !is_active && meta.len() >= LAZY_THRESHOLD_BYTES {
            obj.insert("logsLoaded".to_string(), JsonValue::Bool(false));
            return true;
        }
        let Ok(raw_logs) = fs::read_to_string(&log_path) else {
            return false;
        };
        let Ok(parsed_logs) = JsonValue::parse(&raw_logs) else {
            return false;
        };
        if let JsonValue::Array(arr) = parsed_logs {
            obj.insert("sessionLogs".to_string(), JsonValue::Array(arr));
            obj.remove("externalizedLogCount");
            obj.remove("logsLoaded");
            return true;
        }
        false
    }

    pub(crate) fn hydrate_session_logs_value(
        repo: &str,
        parsed: &mut JsonValue,
        active_only_lazy: bool,
    ) -> bool {
        let active_quick = parsed
            .pointer("/uiSessionState/selectedQuickId")
            .and_then(JsonValue::as_str)
            .map(str::to_string);
        let active_sub = parsed
            .pointer("/uiSessionState/selectedSubItemId")
            .and_then(JsonValue::as_str)
            .map(str::to_string);
        let JsonValue::Object(ref mut root) = parsed else {
            return false;
        };
        let total_sessions = root
            .get("quickSessions")
            .and_then(JsonValue::as_array)
            .map(|a| a.len())
            .unwrap_or(0)
            + root
                .get("epics")
                .and_then(JsonValue::as_array)
                .map(|eps| {
                    eps.iter()
                        .filter_map(|e| e.get("items").and_then(JsonValue::as_array))
                        .map(|items| items.len())
                        .sum::<usize>()
                })
                .unwrap_or(0);
        let effective_lazy = active_only_lazy && total_sessions > 1;
        let mut changed = false;
        if let Some(JsonValue::Array(ref mut quicks)) = root.get_mut("quickSessions") {
            for qs in quicks.iter_mut() {
                if let JsonValue::Object(ref mut obj) = qs {
                    if Self::hydrate_session_obj(
                        repo,
                        obj,
                        effective_lazy,
                        active_quick.as_deref(),
                        active_sub.as_deref(),
                    ) {
                        changed = true;
                    }
                }
            }
        }
        if let Some(JsonValue::Array(ref mut epics)) = root.get_mut("epics") {
            for ep in epics.iter_mut() {
                if let JsonValue::Object(ref mut ep_map) = ep {
                    if let Some(JsonValue::Array(ref mut items)) = ep_map.get_mut("items") {
                        for item in items.iter_mut() {
                            if let JsonValue::Object(ref mut obj) = item {
                                if Self::hydrate_session_obj(
                                    repo,
                                    obj,
                                    effective_lazy,
                                    active_quick.as_deref(),
                                    active_sub.as_deref(),
                                ) {
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        changed
    }

    pub(crate) fn read_session_logs_json(
        &self,
        session_id: &str,
        repo_override: Option<&str>,
    ) -> Result<String, String> {
        let trimmed_id = session_id.trim();
        if trimmed_id.is_empty() {
            return Err("session_id is required".to_string());
        }
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = repo_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.current_repo_path());
        let log_path = Self::session_logs_file_path(&repo, trimmed_id);
        if log_path.is_file() {
            let raw = fs::read_to_string(&log_path)
                .map_err(|e| format!("failed to read session logs: {e}"))?;
            let parsed = JsonValue::parse(&raw)
                .map_err(|e| format!("invalid session logs JSON: {e}"))?;
            if parsed.as_array().is_some() {
                return Ok(format!(
                    r#"{{"status":"ok","sessionId":"{}","sessionLogs":{}}}"#,
                    escape_json_str(trimmed_id),
                    parsed.to_json_string()
                ));
            }
        }
        if let Some((_, ws_parsed)) = self.read_workspace_state_for_repo_cached(&io_guard, &repo)? {
            if let Some(quicks) = ws_parsed.get("quickSessions").and_then(JsonValue::as_array) {
                for qs in quicks {
                    if qs.get("id").and_then(JsonValue::as_str) == Some(trimmed_id) {
                        let logs_json = qs
                            .get("sessionLogs")
                            .filter(|v| v.as_array().is_some())
                            .map(JsonValue::to_json_string)
                            .unwrap_or_else(|| "[]".to_string());
                        return Ok(format!(
                            r#"{{"status":"ok","sessionId":"{}","sessionLogs":{}}}"#,
                            escape_json_str(trimmed_id),
                            logs_json
                        ));
                    }
                }
            }
            if let Some(epics) = ws_parsed.get("epics").and_then(JsonValue::as_array) {
                for ep in epics {
                    if let Some(items) = ep.get("items").and_then(JsonValue::as_array) {
                        for item in items {
                            if item.get("id").and_then(JsonValue::as_str) == Some(trimmed_id) {
                                let logs_json = item
                                    .get("sessionLogs")
                                    .filter(|v| v.as_array().is_some())
                                    .map(JsonValue::to_json_string)
                                    .unwrap_or_else(|| "[]".to_string());
                                return Ok(format!(
                                    r#"{{"status":"ok","sessionId":"{}","sessionLogs":{}}}"#,
                                    escape_json_str(trimmed_id),
                                    logs_json
                                ));
                            }
                        }
                    }
                }
            }
        }
        Ok(format!(
            r#"{{"status":"ok","sessionId":"{}","sessionLogs":[]}}"#,
            escape_json_str(trimmed_id)
        ))
    }

    /// Persists the frontend workspace state JSON to `<active_repo>/.chiasma/workspace-state.json`
    /// atomically and syncs global/repo split config tiers.
    /// Returns false if a newer workspace snapshot already exists on disk.
    pub fn save_workspace_state_json(&self, raw_json: &str) -> Result<bool, String> {
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repository = self.current_repo_path();
        if !Path::new(&repository).is_dir() {
            return Err("repository directory does not exist".to_string());
        }
        let mut parsed = Self::parse_workspace_state(raw_json, &repository)
            .map_err(|e| format!("invalid workspace state json: {}", e))?;
        let incoming_ui = parsed.get("uiSessionState").cloned();
        Self::validate_execution_settings_version(incoming_ui.as_ref())?;
        let incoming_version = parsed
            .get("workspaceSaveVersion")
            .and_then(JsonValue::as_u64);
        let (cached, just_read) = self.ensure_workspace_metadata(&io_guard, &repository)?;
        let saved_version = cached.workspace_save_version;
        if saved_version.is_some() && incoming_version.is_none() {
            return Err(
                "workspaceSaveVersion is required to save over versioned workspace state"
                    .to_string(),
            );
        }
        let saved_ui = cached.ui_session_state.as_ref();
        let saved_execution_version = cached.execution_config_version;
        let incoming_execution_version = Self::execution_settings_version(incoming_ui.as_ref());
        let active_state_file = Self::state_file_path_for_repo(&repository);
        let path = Path::new(&active_state_file);

        // The workspace and composer settings have independent versions.
        if matches!((saved_version, incoming_version), (Some(saved), Some(incoming)) if saved > incoming)
        {
            if incoming_execution_version > saved_execution_version {
                let saved_doc = match just_read {
                    Some(p) => Some(p),
                    None => self
                        .read_workspace_state_for_repo_cached(&io_guard, &repository)?
                        .map(|(_, p)| p),
                };
                if let Some(saved_doc) = saved_doc {
                    let mut workspace =
                        saved_doc.as_object().cloned().ok_or("invalid workspace state")?;
                    if let Some(settings) = incoming_ui.as_ref() {
                        workspace.insert(
                            "uiSessionState".to_string(),
                            Self::merge_execution_settings(saved_ui, settings),
                        );
                    }
                    let updated_val = JsonValue::Object(workspace);
                    let serialized = updated_val.to_json_string();
                    atomic_write_string(path, &serialized)
                        .map_err(|e| format!("failed to write execution settings: {e}"))?;
                    self.store_workspace_state_cache_locked(&repository, &serialized, &updated_val);
                    self.update_workspace_metadata_locked(&repository, Some(&updated_val), None);
                }
            }
            return Ok(false);
        }

        let mut mutated_for_disk = false;
        if let Some(saved_ui) = saved_ui {
            if saved_execution_version > 0
                && saved_execution_version >= incoming_execution_version
            {
                let merged_ui = Self::merge_execution_settings(incoming_ui.as_ref(), saved_ui);
                if let JsonValue::Object(ref mut workspace) = parsed {
                    workspace.insert("uiSessionState".to_string(), merged_ui);
                    mutated_for_disk = true;
                }
            }
        }
        if let Some(saved_doc) = just_read.or_else(|| {
            self.read_workspace_state_for_repo_cached(&io_guard, &repository)
                .ok()
                .flatten()
                .map(|(_, p)| p)
        }) {
            if Self::preserve_backend_resident_metadata(&mut parsed, &saved_doc) {
                mutated_for_disk = true;
            }
        }
        if self.externalize_workspace_session_logs(&repository, &mut parsed) {
            mutated_for_disk = true;
        }
        let rewritten_buf;
        let written_raw: &str = if mutated_for_disk {
            rewritten_buf = parsed.to_json_string();
            &rewritten_buf
        } else {
            raw_json
        };
        atomic_write_string(path, written_raw)
            .map_err(|e| format!("failed to write state file: {}", e))?;
        self.store_workspace_state_cache_locked(&repository, written_raw, &parsed);
        self.update_workspace_metadata_locked(&repository, Some(&parsed), None);
        self.sync_harness_from_parsed(&parsed);
        {
            let (epics, quicks, archives) = projects::extract_workspace_summary_counts(&parsed);
            let chiasma_home = projects::resolve_chiasma_home_dir(&self.boot_repo_path, &repository);
            let mut registry = lock_or_recover(&self.project_registry);
            let active_id = registry.active_project_id.clone();
            if let Some(proj) = registry.find_by_id_mut(&active_id) {
                proj.active_epic_count = epics;
                proj.active_session_count = quicks;
                proj.archived_item_count = archives;
                let _ = registry.save(&chiasma_home);
            }
        }
        Ok(true)
    }

    fn collect_sessions_by_id<'a>(
        doc: &'a JsonValue,
        out: &mut std::collections::HashMap<String, &'a std::collections::BTreeMap<String, JsonValue>>,
    ) {
        for key in ["quickSessions"] {
            if let Some(arr) = doc.get(key).and_then(JsonValue::as_array) {
                for s in arr {
                    if let (Some(id), Some(obj)) = (s.get("id").and_then(JsonValue::as_str), s.as_object()) {
                        out.insert(id.to_string(), obj);
                    }
                }
            }
        }
        if let Some(epics) = doc.get("epics").and_then(JsonValue::as_array) {
            for ep in epics {
                if let Some(items) = ep.get("items").and_then(JsonValue::as_array) {
                    for s in items {
                        if let (Some(id), Some(obj)) = (s.get("id").and_then(JsonValue::as_str), s.as_object()) {
                            out.insert(id.to_string(), obj);
                        }
                    }
                }
            }
        }
    }

    fn has_backend_action_meta(la: &std::collections::BTreeMap<String, JsonValue>) -> bool {
        la.contains_key("localHeadSha")
            || la.contains_key("prNumber")
            || la.contains_key("repoPath")
            || la.contains_key("turnSeq")
    }

    fn merge_pr_autopilot_backend_meta(
        inc_obj: &mut std::collections::BTreeMap<String, JsonValue>,
        saved_obj: &std::collections::BTreeMap<String, JsonValue>,
    ) -> bool {
        if crate::resident_agent::is_manual_stop_session(&JsonValue::Object(inc_obj.clone())) {
            return false;
        }
        let Some(JsonValue::Object(inc_pa)) = inc_obj.get_mut("prAutopilot") else {
            return false;
        };
        let Some(saved_pa) = saved_obj.get("prAutopilot").and_then(JsonValue::as_object) else {
            return false;
        };
        let inc_mode = inc_pa.get("mode").and_then(JsonValue::as_str).unwrap_or("off");
        let saved_mode = saved_pa.get("mode").and_then(JsonValue::as_str).unwrap_or("off");
        if !matches!(inc_mode, "auto_fix" | "auto_fix_merge")
            || !matches!(saved_mode, "auto_fix" | "auto_fix_merge")
        {
            return false;
        }
        let Some(saved_state) = saved_pa.get("state").and_then(JsonValue::as_object) else {
            return false;
        };
        let Some(saved_la) = saved_state.get("lastAction").and_then(JsonValue::as_object) else {
            return false;
        };
        if !Self::has_backend_action_meta(saved_la) {
            return false;
        }
        let saved_at = saved_la.get("at").and_then(JsonValue::as_u64).unwrap_or(0);
        let inc_state = inc_pa.get_mut("state").and_then(JsonValue::as_object_mut);
        let inc_at = inc_state
            .as_ref()
            .and_then(|s| s.get("lastAction"))
            .and_then(JsonValue::as_object)
            .and_then(|la| la.get("at"))
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        if inc_at < saved_at {
            inc_pa.insert("state".to_string(), JsonValue::Object(saved_state.clone()));
            return true;
        }
        if inc_at == saved_at {
            if let Some(JsonValue::Object(ref mut inc_la)) = inc_state.and_then(|s| s.get_mut("lastAction")) {
                let mut changed = false;
                for k in ["localHeadSha", "prNumber", "repoPath", "turnSeq"] {
                    if !inc_la.contains_key(k) {
                        if let Some(v) = saved_la.get(k) {
                            inc_la.insert(k.to_string(), v.clone());
                            changed = true;
                        }
                    }
                }
                return changed;
            }
        }
        false
    }

    fn is_user_override_for_auto_resume(inc_obj: &std::collections::BTreeMap<String, JsonValue>) -> bool {
        let inc_val = JsonValue::Object(inc_obj.clone());
        if crate::resident_agent::is_manual_stop_session(&inc_val) {
            return true;
        }
        let stop = inc_obj.get("stopReason").and_then(JsonValue::as_str).unwrap_or("");
        if stop == "approval_wait" {
            return true;
        }
        let has_approval = inc_obj.get("pendingApproval").is_some_and(|pa| {
            !matches!(pa, JsonValue::Null)
                && !pa.get("resolved").and_then(JsonValue::as_bool).unwrap_or(false)
        });
        if has_approval {
            return true;
        }
        let status = inc_obj.get("status").and_then(JsonValue::as_str).unwrap_or("");
        let health = inc_obj.get("health").and_then(JsonValue::as_str).unwrap_or("");
        let stage = inc_obj.get("stage").and_then(JsonValue::as_str).unwrap_or("");
        let has_manual_done = inc_obj
            .get("manualCompletion")
            .is_some_and(|v| !matches!(v, JsonValue::Null));
        matches!(status, "running" | "done")
            || matches!(health, "running_in_worktree" | "running" | "done")
            || stage == "done"
            || has_manual_done
    }

    fn sync_session_outcome_from_saved(
        inc_obj: &mut std::collections::BTreeMap<String, JsonValue>,
        saved_obj: &std::collections::BTreeMap<String, JsonValue>,
    ) {
        for key in [
            "finalStatus",
            "status",
            "health",
            "summary",
            "stateSummary",
            "pulseDigest",
            "externalSessionId",
        ] {
            if let Some(val) = saved_obj.get(key) {
                inc_obj.insert(key.to_string(), val.clone());
            }
        }
        if let Some(sr) = saved_obj.get("stopReason") {
            inc_obj.insert("stopReason".to_string(), sr.clone());
        } else {
            inc_obj.remove("stopReason");
        }
        if saved_obj.get("finalStatus").and_then(JsonValue::as_str) == Some("completed")
            && !saved_obj.contains_key("stateSummary")
        {
            inc_obj.remove("stateSummary");
        }
    }

    fn merge_auto_resume_backend_meta(
        inc_obj: &mut std::collections::BTreeMap<String, JsonValue>,
        saved_obj: &std::collections::BTreeMap<String, JsonValue>,
    ) -> bool {
        if crate::resident_agent::is_manual_stop_session(&JsonValue::Object(inc_obj.clone())) {
            if let Some(JsonValue::Object(ref mut ar)) = inc_obj.get_mut("autoResumeState") {
                return ar.remove("pendingTurnSeq").is_some();
            }
            return false;
        }
        if Self::is_user_override_for_auto_resume(inc_obj) {
            return false;
        }
        let saved_ar = saved_obj.get("autoResumeState").and_then(JsonValue::as_object);
        let saved_completed =
            saved_obj.get("finalStatus").and_then(JsonValue::as_str) == Some("completed");
        if saved_ar.is_none() && !saved_completed {
            return false;
        }
        let inc_completed =
            inc_obj.get("finalStatus").and_then(JsonValue::as_str) == Some("completed");
        if saved_completed && !inc_completed {
            if let Some(sar) = saved_ar {
                inc_obj.insert("autoResumeState".to_string(), JsonValue::Object(sar.clone()));
            }
            Self::sync_session_outcome_from_saved(inc_obj, saved_obj);
            return true;
        }
        let Some(sar) = saved_ar else {
            return false;
        };
        let saved_attempt = sar.get("lastAttemptAt").and_then(JsonValue::as_u64).unwrap_or(0);
        let inc_ar = inc_obj.get("autoResumeState").and_then(JsonValue::as_object);
        let inc_attempt = inc_ar
            .and_then(|a| a.get("lastAttemptAt"))
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let saved_has_pending = sar.contains_key("pendingTurnSeq");
        let inc_has_pending = inc_ar.is_some_and(|a| a.contains_key("pendingTurnSeq"));
        let saved_failed =
            saved_obj.get("finalStatus").and_then(JsonValue::as_str) == Some("failed");
        let inc_failed = inc_obj.get("finalStatus").and_then(JsonValue::as_str) == Some("failed");
        let backend_is_newer = inc_attempt < saved_attempt
            || (inc_attempt == saved_attempt && saved_has_pending && !inc_has_pending)
            || (inc_attempt == saved_attempt && saved_failed && !inc_failed);
        if !backend_is_newer {
            return false;
        }
        inc_obj.insert("autoResumeState".to_string(), JsonValue::Object(sar.clone()));
        if inc_attempt < saved_attempt || saved_failed {
            Self::sync_session_outcome_from_saved(inc_obj, saved_obj);
        } else if let Some(ext) = saved_obj.get("externalSessionId") {
            inc_obj.insert("externalSessionId".to_string(), ext.clone());
        }
        true
    }

    fn preserve_backend_resident_metadata(incoming: &mut JsonValue, saved: &JsonValue) -> bool {
        let mut saved_map = std::collections::HashMap::new();
        Self::collect_sessions_by_id(saved, &mut saved_map);
        if saved_map.is_empty() {
            return false;
        }
        let mut changed = false;
        let mut visit = |arr: &mut Vec<JsonValue>| {
            for item in arr.iter_mut() {
                let Some(id) = item.get("id").and_then(JsonValue::as_str).map(ToString::to_string) else {
                    continue;
                };
                let Some(saved_obj) = saved_map.get(&id).copied() else {
                    continue;
                };
                if let Some(inc_obj) = item.as_object_mut() {
                    if Self::merge_pr_autopilot_backend_meta(inc_obj, saved_obj) {
                        changed = true;
                    }
                    if Self::merge_auto_resume_backend_meta(inc_obj, saved_obj) {
                        changed = true;
                    }
                }
            }
        };
        if let JsonValue::Object(ref mut root) = incoming {
            if let Some(JsonValue::Array(ref mut quicks)) = root.get_mut("quickSessions") {
                visit(quicks);
            }
            if let Some(JsonValue::Array(ref mut epics)) = root.get_mut("epics") {
                for ep in epics.iter_mut() {
                    if let Some(JsonValue::Array(ref mut items)) =
                        ep.as_object_mut().and_then(|o| o.get_mut("items"))
                    {
                        visit(items);
                    }
                }
            }
        }
        changed
    }
}
