use crate::{orchestrator::Activity, DesktopAppState, SubagentExecutionEntry};
use agent_kanban_core::{
    atomic_write_string, json::JsonValue, lock_or_recover, runner::SessionOrigin,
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
    matches!(agent, "codex" | "claude_code" | "antigravity")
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
    fn global_keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Worker => ("defaultWorkerModelId", "defaultWorkerEffort"),
            Self::Reviewer => ("defaultReviewerModelId", "defaultReviewerEffort"),
            Self::Conductor => ("defaultConductorModelId", "defaultConductorEffort"),
            Self::Lightweight => ("lightweightModelId", "lightweightEffort"),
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

    pub(crate) fn resolve_role_model(&self, role: ModelRole) -> (String, String) {
        let (model_key, effort_key) = role.global_keys();
        if let Ok(parsed) = JsonValue::parse(&self.load_global_settings_json()) {
            let saved_model = parsed
                .get(model_key)
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let saved_effort = parsed
                .get(effort_key)
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(if role == ModelRole::Lightweight { "low" } else { "high" });
            if let Some(m) = saved_model {
                let effort = if role == ModelRole::Worker {
                    saved_effort
                } else {
                    agent_kanban_core::runner::bound_effort_for_short_turn(
                        saved_effort,
                        role == ModelRole::Lightweight,
                    )
                };
                return (m.to_string(), effort.to_string());
            }
        }
        let catalog = lock_or_recover(&self.cached_model_catalog).0.clone();
        let is_available = |e: &agent_kanban_core::runner::MasterModelCatalogEntry| {
            e.supported_in_env && self.is_model_in_cooldown(&e.agent, &e.id).is_none()
        };
        let picked = match role {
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
        };
        if let Some(entry) = picked {
            let eff = if role == ModelRole::Lightweight {
                "low".to_string()
            } else if !entry.default_effort.trim().is_empty() {
                entry.default_effort.clone()
            } else {
                "high".to_string()
            };
            return (entry.id.clone(), eff);
        }
        (
            "default".to_string(),
            if role == ModelRole::Lightweight {
                "low".to_string()
            } else {
                "medium".to_string()
            },
        )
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
