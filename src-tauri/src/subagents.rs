use crate::{orchestrator::Activity, DesktopAppState, SubagentExecutionEntry};
use agent_kanban_core::{
    atomic_write_string, harness2::SelfHealingPrEngine, json::JsonValue, lock_or_recover,
    models::AgentKind, runner::SessionOrigin,
};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Default)]
pub(crate) struct SubagentOverrides {
    pub agent: String,
    pub model: String,
    pub effort: String,
}

fn value<'a>(body: &'a JsonValue, key: &str) -> &'a str {
    body.get(key)
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .trim()
}

pub(crate) fn supported_agent(agent: &str) -> bool {
    chiasma_agent_core::provider::Provider::from_key(agent).is_some()
}

pub(crate) fn agent_kind_from_slug(agent: &str) -> Option<AgentKind> {
    match agent {
        "claude_code" => Some(AgentKind::ClaudeCode),
        "codex" => Some(AgentKind::Codex),
        "antigravity" => Some(AgentKind::Antigravity),
        _ => None,
    }
}

impl SubagentOverrides {
    pub fn read(body: &JsonValue, agent: &str, model: &str, effort: &str) -> Self {
        Self {
            agent: value(body, agent).into(),
            model: value(body, model).into(),
            effort: value(body, effort).into(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.agent.is_empty() && self.model.is_empty() && self.effort.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.agent.is_empty() || supported_agent(&self.agent) {
            Ok(())
        } else {
            Err(format!(
                "サブエージェントのプロバイダーが不明です: {}",
                self.agent
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelRole {
    Worker,
    Reviewer,
    Conductor,
    Lightweight,
}

impl ModelRole {
    fn agent_key(self) -> &'static str {
        match self {
            Self::Worker => "defaultWorkerAgent",
            Self::Reviewer => "defaultReviewerAgent",
            Self::Conductor => "defaultConductorAgent",
            Self::Lightweight => "lightweightAgent",
        }
    }

    fn global_keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Worker => ("defaultWorkerModelId", "defaultWorkerEffort"),
            Self::Reviewer => ("defaultReviewerModelId", "defaultReviewerEffort"),
            Self::Conductor => ("defaultConductorModelId", "defaultConductorEffort"),
            Self::Lightweight => ("lightweightModelId", "lightweightEffort"),
        }
    }

    fn fallback_effort(self) -> &'static str {
        if self == Self::Lightweight { "low" } else { "high" }
    }
}

/// A role setting resolved to a launchable provider, model and effort.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RoleSelection {
    pub agent: String,
    pub model: String,
    pub effort: String,
}

impl RoleSelection {
    pub fn model_spec(&self) -> String {
        if self.effort.is_empty() {
            self.model.clone()
        } else {
            format!("{}@{}", self.model, self.effort)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedRoleSpec {
    pub agent: String,
    pub model: String,
    pub effort: String,
}

impl ResolvedRoleSpec {
    pub(crate) fn model_variant(&self) -> Option<String> {
        let model = self.model.trim();
        let effort = self.effort.trim();
        if model.is_empty() && effort.is_empty() {
            None
        } else if effort.is_empty() {
            Some(model.to_string())
        } else {
            let model = if model.is_empty() { "default" } else { model };
            Some(format!("{model}@{effort}"))
        }
    }
}

pub(crate) struct ResolvedSubagent {
    pub agent: String,
    pub model: String,
}

pub(crate) fn native_model(
    state: &DesktopAppState,
    parent_agent: &str,
    child_agent: &str,
    model: &str,
) -> Option<String> {
    match parent_agent {
        "codex" | "claude_code" | "antigravity" if child_agent == parent_agent => {
            normalize_model_spec(state, parent_agent, model)
        }
        _ => None,
    }
}

fn execution_path(repo: &str, execution_id: &str) -> Option<PathBuf> {
    let (stamp, pid) = execution_id.split_once('-')?;
    stamp.parse::<u128>().ok()?;
    pid.parse::<u32>().ok()?;
    Some(
        Path::new(repo)
            .join(".chiasma/subagent-runs")
            .join(format!("{execution_id}.json")),
    )
}

const MAX_SUBAGENT_RUN_FILES: usize = 64;

fn prune_subagent_run_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(u128, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                return None;
            }
            let stamp = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.split_once('-'))
                .and_then(|(ts, _)| ts.parse::<u128>().ok())
                .unwrap_or(0);
            Some((stamp, path))
        })
        .collect();
    if files.len() <= MAX_SUBAGENT_RUN_FILES {
        return;
    }
    files.sort_by_key(|(stamp, _)| *stamp);
    let remove_count = files.len() - MAX_SUBAGENT_RUN_FILES;
    for (_, old_path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(old_path);
    }
}

impl DesktopAppState {
    pub(crate) fn read_subagent_execution(&self, execution_id: &str) -> Option<String> {
        let path = {
            let map = lock_or_recover(&self.subagent_executions);
            map.get(execution_id).map(|entry| entry.path.clone())
        }
        .or_else(|| execution_path(&self.current_repo_path(), execution_id))?;
        let raw = fs::read_to_string(&path).ok()?;
        let mut record = Activity::read(&JsonValue::parse(&raw).ok()?);
        if record.is_live() {
            let snapshot = self.runner.snapshot(record.task_id());
            record.capture(snapshot.as_ref(), SessionOrigin::Direct);
        }
        Some(record.json().to_json_string())
    }

    pub(crate) fn track_subagent_execution(
        &self,
        sid: &str,
        pid: u32,
        parent_session_id: Option<&str>,
    ) -> Option<String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let id = format!("{stamp}-{pid}");
        let path = execution_path(&self.current_repo_path(), &id)?;
        let parent_dir = path.parent()?;
        fs::create_dir_all(parent_dir).ok()?;
        prune_subagent_run_files(parent_dir);
        let mut activity = Activity::new("worker", sid.to_string(), pid);
        atomic_write_string(&path, &activity.json().to_json_string()).ok()?;
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut map = lock_or_recover(&self.subagent_executions);
            if map.len() >= MAX_SUBAGENT_RUN_FILES {
                let stale_keys: Vec<String> = map
                    .iter()
                    .filter(|(_, v)| v.finished)
                    .map(|(k, _)| k.clone())
                    .take(map.len() + 1 - MAX_SUBAGENT_RUN_FILES)
                    .collect();
                for k in stale_keys {
                    map.remove(&k);
                }
            }
            map.insert(
                id.clone(),
                SubagentExecutionEntry {
                    path: path.clone(),
                    sid: sid.to_string(),
                    parent_session_id: parent_session_id
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    cancelled: Arc::clone(&cancelled),
                    finished: false,
                },
            );
        }
        let runner = self.runner.clone();
        let sid = sid.to_string();
        thread::spawn(move || loop {
            if cancelled.load(Ordering::Relaxed) {
                if activity.is_live() {
                    activity.mark_interrupted();
                    let _ = atomic_write_string(&path, &activity.json().to_json_string());
                }
                break;
            }
            let snapshot = runner.snapshot(&sid);
            if activity.capture(snapshot.as_ref(), SessionOrigin::Direct) {
                let _ = atomic_write_string(&path, &activity.json().to_json_string());
            }
            if !activity.is_live() {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        });
        Some(id)
    }

    pub(crate) fn stop_child_subagents(&self, parent_sid: &str) {
        if parent_sid.trim().is_empty() {
            return;
        }
        let mut to_stop = Vec::new();
        let mut queue = vec![parent_sid.to_string()];
        let mut visited = HashSet::new();
        visited.insert(parent_sid.to_string());
        {
            let mut map = lock_or_recover(&self.subagent_executions);
            while let Some(curr) = queue.pop() {
                for entry in map.values_mut() {
                    if entry.parent_session_id.as_deref() == Some(curr.as_str()) {
                        entry.cancelled.store(true, Ordering::Relaxed);
                        entry.finished = true;
                        if visited.insert(entry.sid.clone()) {
                            to_stop.push(entry.sid.clone());
                            queue.push(entry.sid.clone());
                        }
                    }
                }
            }
        }
        for child_sid in to_stop {
            let _ = self.stop_session(&child_sid);
        }
    }

    /// The role setting the user saved in Settings, with its provider. `None` when no model is saved,
    /// so callers can keep their own fallback instead of a catalog guess.
    pub(crate) fn saved_role_selection(&self, role: ModelRole) -> Option<RoleSelection> {
        let parsed = JsonValue::parse(&self.load_global_settings_json()).ok()?;
        let field = |key: &str| {
            parsed
                .get(key)
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let (model_key, effort_key) = role.global_keys();
        let model = field(model_key)?;
        let saved_effort = field(effort_key).unwrap_or_else(|| role.fallback_effort().into());
        let effort = if role == ModelRole::Worker {
            saved_effort
        } else {
            agent_kanban_core::runner::bound_effort_for_short_turn(
                &saved_effort,
                role == ModelRole::Lightweight,
            )
            .to_string()
        };
        let agent = field(role.agent_key())
            .filter(|agent| supported_agent(agent))
            .unwrap_or_else(|| self.catalog_agent_for_model(&model));
        Some(RoleSelection { agent, model, effort })
    }

    fn catalog_agent_for_model(&self, model: &str) -> String {
        lock_or_recover(&self.cached_model_catalog)
            .0
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(model))
            .map(|e| e.agent.clone())
            .filter(|agent| supported_agent(agent))
            .unwrap_or_else(|| DesktopAppState::oneshot_toolchain_id(model).to_string())
    }

    /// The saved role setting, else an available catalog model suited to the role.
    pub(crate) fn resolve_role_selection(&self, role: ModelRole) -> RoleSelection {
        if let Some(saved) = self.saved_role_selection(role) {
            return saved;
        }
        let spec = self.resolve_role_spec(role, None);
        RoleSelection {
            agent: spec.agent,
            model: spec.model,
            effort: spec.effort,
        }
    }

    pub(crate) fn toolchain_available(&self, agent: &str) -> bool {
        lock_or_recover(&self.toolchains)
            .iter()
            .any(|t| t.id == agent && t.available)
    }

    /// A saved role setting whose CLI is installed, as a launchable provider and `model@effort`.
    pub(crate) fn launchable_role(&self, role: ModelRole) -> Option<(AgentKind, String)> {
        let selection = self
            .saved_role_selection(role)
            .filter(|selection| self.toolchain_available(&selection.agent))?;
        Some((agent_kind_from_slug(&selection.agent)?, selection.model_spec()))
    }

    /// The Settings "Reviewer / Self-Healer" role heals when saved and installed; otherwise the
    /// other provider heals with its CLI default model.
    pub(crate) fn self_heal_launch(&self, original_worker: &AgentKind) -> (AgentKind, Option<String>) {
        match self.launchable_role(ModelRole::Reviewer) {
            Some((agent, model_spec)) => (agent, Some(model_spec)),
            None => (SelfHealingPrEngine::complementary_healer(original_worker), None),
        }
    }

    fn infer_agent_for_model(
        &self,
        model_id: &str,
        catalog: &[agent_kanban_core::runner::MasterModelCatalogEntry],
    ) -> Option<String> {
        let trimmed = model_id.trim();
        if trimmed.is_empty() {
            return None;
        }
        let raw_model = trimmed
            .split_once('@')
            .map_or(trimmed, |(m, _)| m)
            .trim();
        catalog
            .iter()
            .find(|e| {
                e.id.eq_ignore_ascii_case(raw_model)
                    || e.resolved_cli_model.eq_ignore_ascii_case(raw_model)
                    || e.label.eq_ignore_ascii_case(raw_model)
                    || e.short_label.eq_ignore_ascii_case(raw_model)
                    || e.aliases.iter().any(|a| a.eq_ignore_ascii_case(raw_model))
            })
            .map(|e| e.agent.clone())
    }

    pub(crate) fn resolve_role_spec(
        &self,
        role: ModelRole,
        fallback_agent: Option<&str>,
    ) -> ResolvedRoleSpec {
        let catalog = lock_or_recover(&self.cached_model_catalog).0.clone();
        let (model_key, effort_key) = role.global_keys();
        let parsed = JsonValue::parse(&self.load_global_settings_json()).ok();
        let read_str = |key: &str| -> Option<String> {
            parsed
                .as_ref()
                .and_then(|p| p.get(key))
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let saved_agent = read_str(role.agent_key()).filter(|a| supported_agent(a));
        let worker_agent = read_str("defaultWorkerAgent").filter(|a| supported_agent(a));
        let fallback = fallback_agent
            .map(str::trim)
            .filter(|a| supported_agent(a))
            .map(str::to_string);

        if let Some(saved_model) = read_str(model_key) {
            let saved_effort = read_str(effort_key).unwrap_or_else(|| {
                if role == ModelRole::Lightweight {
                    "low".to_string()
                } else {
                    "high".to_string()
                }
            });
            let effort = if matches!(role, ModelRole::Worker | ModelRole::Conductor) {
                saved_effort
            } else {
                agent_kanban_core::runner::bound_effort_for_short_turn(
                    &saved_effort,
                    role == ModelRole::Lightweight,
                )
                .to_string()
            };
            let agent = saved_agent
                .or_else(|| self.infer_agent_for_model(&saved_model, &catalog))
                .or(worker_agent)
                .or(fallback)
                .unwrap_or_else(|| "codex".to_string());
            return ResolvedRoleSpec {
                agent,
                model: saved_model,
                effort,
            };
        }

        let is_available = |e: &agent_kanban_core::runner::MasterModelCatalogEntry| {
            e.supported_in_env && self.is_model_in_cooldown(&e.agent, &e.id).is_none()
        };
        let picked = if let Some(ref explicit_agent) = saved_agent {
            catalog
                .iter()
                .find(|e| is_available(e) && e.agent == *explicit_agent)
        } else {
            None
        }
        .or_else(|| match role {
            ModelRole::Lightweight => catalog
                .iter()
                .find(|e| {
                    is_available(e)
                        && (e.id.contains("haiku")
                            || e.id.contains("luna")
                            || e.id.contains("flash"))
                })
                .or_else(|| catalog.iter().find(|e| is_available(e))),
            ModelRole::Reviewer => catalog
                .iter()
                .find(|e| is_available(e) && e.agent == "codex")
                .or_else(|| catalog.iter().find(|e| is_available(e))),
            ModelRole::Worker | ModelRole::Conductor => catalog.iter().find(|e| is_available(e)),
        });

        if let Some(entry) = picked {
            let effort = if role == ModelRole::Lightweight || entry.default_effort.trim().is_empty() {
                role.fallback_effort().to_string()
            } else {
                entry.default_effort.clone()
            };
            return ResolvedRoleSpec {
                agent: saved_agent.unwrap_or_else(|| entry.agent.clone()),
                model: entry.id.clone(),
                effort,
            };
        }

        ResolvedRoleSpec {
            agent: saved_agent
                .or(worker_agent)
                .or(fallback)
                .unwrap_or_else(|| "codex".to_string()),
            model: "default".to_string(),
            effort: if role == ModelRole::Lightweight {
                "low".to_string()
            } else {
                "medium".to_string()
            },
        }
    }

    pub(crate) fn resolve_chia_model_spec(
        &self,
        fallback_agent: Option<&str>,
    ) -> ResolvedRoleSpec {
        self.resolve_chia_model_spec_details(fallback_agent).0
    }

    /// Resolves Chia's effective model spec (bounded for short-turn one-shot CLI inference)
    /// alongside the raw configured effort before short-turn bounding.
    pub(crate) fn resolve_chia_model_spec_details(
        &self,
        fallback_agent: Option<&str>,
    ) -> (ResolvedRoleSpec, String) {
        let conductor = self.resolve_role_spec(ModelRole::Conductor, fallback_agent);
        let bound_chia_spec = |agent: String, model: String, configured_effort: String| {
            let effective_effort =
                agent_kanban_core::runner::bound_effort_for_short_turn(&configured_effort, false)
                    .to_string();
            (
                ResolvedRoleSpec {
                    agent,
                    model,
                    effort: effective_effort,
                },
                configured_effort,
            )
        };
        let Ok(parsed) = JsonValue::parse(&self.load_global_settings_json()) else {
            return bound_chia_spec(conductor.agent, conductor.model, conductor.effort);
        };
        let mode = parsed
            .get("chiaModelMode")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .unwrap_or("follow_conductor");
        if mode != "custom" {
            return bound_chia_spec(conductor.agent, conductor.model, conductor.effort);
        }
        let read_str = |key: &str| -> Option<String> {
            parsed
                .get(key)
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let custom_model = read_str("chiaModelId");
        let custom_agent = read_str("chiaAgent").filter(|a| supported_agent(a));
        let custom_effort = read_str("chiaEffort");
        if custom_model.is_none() && custom_agent.is_none() && custom_effort.is_none() {
            return bound_chia_spec(conductor.agent, conductor.model, conductor.effort);
        }
        let catalog = lock_or_recover(&self.cached_model_catalog).0.clone();
        let model = custom_model.unwrap_or_else(|| conductor.model.clone());
        let agent = custom_agent
            .or_else(|| self.infer_agent_for_model(&model, &catalog))
            .unwrap_or_else(|| conductor.agent.clone());
        let configured_effort = custom_effort.unwrap_or_else(|| conductor.effort.clone());
        bound_chia_spec(agent, model, configured_effort)
    }

    pub(crate) fn resolve_role_model(&self, role: ModelRole) -> (String, String) {
        let spec = self.resolve_role_spec(role, None);
        (spec.model, spec.effort)
    }

    fn workspace_subagent(&self) -> SubagentOverrides {
        self.cached_workspace_subagent()
    }

    /// A different provider or explicit model does not inherit the workspace model’s effort.
    pub(crate) fn resolve_subagent(
        &self,
        overrides: &SubagentOverrides,
        default_agent: &str,
    ) -> ResolvedSubagent {
        let workspace = self.workspace_subagent();
        let agent = if !overrides.agent.is_empty() {
            overrides.agent.clone()
        } else if !workspace.agent.is_empty() {
            workspace.agent.clone()
        } else {
            default_agent.to_string()
        };
        let use_workspace = agent == workspace.agent && overrides.model.is_empty();
        let model_spec = if use_workspace {
            &workspace.model
        } else {
            &overrides.model
        };
        let (model, embedded_effort) = model_spec
            .split_once('@')
            .map_or((model_spec.as_str(), ""), |(model, effort)| {
                (model.trim(), effort.trim())
            });
        let effort = if !overrides.model.is_empty() && !embedded_effort.is_empty() {
            embedded_effort
        } else if !overrides.effort.is_empty() {
            &overrides.effort
        } else if use_workspace && !workspace.effort.is_empty() {
            &workspace.effort
        } else {
            embedded_effort
        };
        let model = if effort.is_empty() {
            model.to_string()
        } else {
            let model = if model.is_empty() { "default" } else { model };
            format!("{model}@{effort}")
        };
        ResolvedSubagent { agent, model }
    }
}

pub(crate) fn normalize_model_spec(
    state: &DesktopAppState,
    agent_id: &str,
    raw: &str,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cached_catalog = lock_or_recover(&state.cached_model_catalog);
    let env_catalog = &cached_catalog.0;
    let (raw_model, effort_opt) = match trimmed.split_once('@') {
        Some((m, eff)) => (m.trim(), Some(eff.trim())),
        None => (trimmed, None),
    };
    let matched_entry = env_catalog.iter().find(|e| {
        e.agent == agent_id
            && (e.id.eq_ignore_ascii_case(raw_model)
                || e.label.eq_ignore_ascii_case(raw_model)
                || e.short_label.eq_ignore_ascii_case(raw_model)
                || e.aliases.iter().any(|a| a.eq_ignore_ascii_case(raw_model)))
    });
    let effective_cli_model = match matched_entry {
        Some(entry) if entry.supported_in_env => entry.resolved_cli_model.as_str(),
        Some(_) => env_catalog
            .iter()
            .find(|e| e.agent == agent_id && e.supported_in_env)
            .map(|e| e.resolved_cli_model.as_str())
            .unwrap_or("default"),
        None => raw_model,
    };
    Some(match effort_opt {
        Some(eff) if !eff.is_empty() => format!("{}@{}", effective_cli_model, eff),
        _ => effective_cli_model.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_state(prefix: &str) -> (DesktopAppState, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        (DesktopAppState::new(dir.to_str().unwrap()), dir)
    }

    fn set_toolchain(state: &DesktopAppState, id: &str, available: bool) {
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == id {
                tc.available = available;
            }
        }
    }

    #[test]
    fn saved_role_selection_carries_the_role_provider_and_effort() {
        let (state, dir) = temp_state("chiasma-role-selection");
        assert_eq!(state.saved_role_selection(ModelRole::Reviewer), None);
        state
            .save_global_settings_json(
                r#"{"defaultReviewerAgent":"codex","defaultReviewerModelId":"gpt-6.2-sol","defaultReviewerEffort":"persistent",
                    "defaultConductorAgent":"antigravity","defaultConductorModelId":"gemini-4-neon","defaultConductorEffort":"max",
                    "defaultWorkerAgent":"codex","defaultWorkerModelId":"gpt-6.2-sol","defaultWorkerEffort":"persistent",
                    "lightweightModelId":"claude-haiku-5-5","lightweightEffort":"medium"}"#,
            )
            .unwrap();
        let reviewer = state.saved_role_selection(ModelRole::Reviewer).unwrap();
        assert_eq!((reviewer.agent.as_str(), reviewer.model_spec().as_str()), ("codex", "gpt-6.2-sol@xhigh"));
        let conductor = state.resolve_role_selection(ModelRole::Conductor);
        assert_eq!(conductor.model_spec(), "gemini-4-neon@max");
        assert_eq!(conductor.agent, "antigravity");
        // A long worker turn keeps `persistent`; only short-turn roles are bounded.
        assert_eq!(state.saved_role_selection(ModelRole::Worker).unwrap().effort, "persistent");
        let light = state.saved_role_selection(ModelRole::Lightweight).unwrap();
        assert_eq!((light.agent.as_str(), light.effort.as_str()), ("claude_code", "medium"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn self_heal_uses_the_reviewer_role_only_when_its_cli_is_installed() {
        let (state, dir) = temp_state("chiasma-self-heal-role");
        assert_eq!(state.self_heal_launch(&AgentKind::ClaudeCode), (AgentKind::Codex, None));
        state
            .save_global_settings_json(
                r#"{"defaultReviewerAgent":"antigravity","defaultReviewerModelId":"gemini-4-neon","defaultReviewerEffort":"high"}"#,
            )
            .unwrap();
        set_toolchain(&state, "antigravity", false);
        assert_eq!(state.self_heal_launch(&AgentKind::Codex), (AgentKind::ClaudeCode, None));
        set_toolchain(&state, "antigravity", true);
        assert_eq!(
            state.self_heal_launch(&AgentKind::Codex),
            (AgentKind::Antigravity, Some("gemini-4-neon@high".to_string()))
        );
        let _ = fs::remove_dir_all(dir);
    }
}
