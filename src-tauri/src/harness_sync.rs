use crate::DesktopAppState;
use agent_kanban_core::{
    atomic_write_string,
    harness2::{CompressedSessionCapsule, HarnessComponentKind, HarnessLesson},
    json::{escape_json_str, JsonValue},
    lock_or_recover,
    mcp::AgentCapabilityEntry,
    models::{AgentKind, ColumnId, ConvergenceState, Priority, SubtaskItem, TaskCard, WorktreeInfo},
    now_iso8601_utc,
};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

impl DesktopAppState {
    /// Persists Harness², Tool Registry enabled flags, and compressed capsules into
    /// `<active_repo>/.chiasma/harness.json` and `<active_repo>/.chiasma/settings.json`.
    pub fn persist_repo_tiers(&self) {
        let io_guard = lock_or_recover(&self.state_io_lock);
        self.persist_repo_tiers_locked(&io_guard);
    }

    pub(crate) fn persist_repo_tiers_locked(&self, _io_guard: &std::sync::MutexGuard<'_, ()>) {
        let active_repo = self.current_repo_path();
        if !Path::new(&active_repo).is_dir() {
            return;
        }
        let chiasma_dir = PathBuf::from(&active_repo).join(".chiasma");
        let harness_json = {
            let profile = lock_or_recover(&self.harness_profile);
            let comps: Vec<String> = profile
                .components
                .iter()
                .map(|c| {
                    format!(
                        r#"{{"kind":"{}","displayName":"{}","content":"{}","version":{},"updatedBy":"{}"}}"#,
                        escape_json_str(c.kind.as_slug()),
                        escape_json_str(c.kind.display_name()),
                        escape_json_str(&c.content),
                        c.version,
                        escape_json_str(&c.updated_by)
                    )
                })
                .collect();
            let lessons: Vec<String> = profile
                .lessons
                .iter()
                .map(|l| {
                    format!(
                        r#"{{"id":"{}","targetComponent":"{}","triggerSource":"{}","summary":"{}","appliedPatch":"{}","createdAt":"{}"}}"#,
                        escape_json_str(&l.id),
                        escape_json_str(l.target_component.as_slug()),
                        escape_json_str(&l.trigger_source),
                        escape_json_str(&l.summary),
                        escape_json_str(&l.applied_patch),
                        escape_json_str(&l.created_at)
                    )
                })
                .collect();
            format!(
                r#"{{"schemaVersion":1,"repoName":"{}","harnessComponents":[{}],"harnessLessons":[{}]}}"#,
                escape_json_str(&profile.repo_name),
                comps.join(","),
                lessons.join(",")
            )
        };
        let settings_json = {
            let reg = lock_or_recover(&self.tool_registry);
            let caps = lock_or_recover(&self.compressed_capsules);
            let tools_arr: Vec<String> = reg
                .entries
                .iter()
                .map(|e| {
                    format!(
                        r#"{{"id":"{}","enabled":{}}}"#,
                        escape_json_str(&e.id),
                        e.enabled
                    )
                })
                .collect();
            let caps_arr: Vec<String> = caps
                .iter()
                .map(|c| {
                    let concls: Vec<String> = c
                        .conclusion_lines
                        .iter()
                        .map(|l| format!("\"{}\"", escape_json_str(l)))
                        .collect();
                    let excerpts: Vec<String> = c
                        .preserved_log_excerpt
                        .iter()
                        .map(|l| format!("\"{}\"", escape_json_str(l)))
                        .collect();
                    let agent_slug = match c.agent {
                        AgentKind::ClaudeCode => "claude_code",
                        AgentKind::Codex => "codex",
                        AgentKind::Antigravity | AgentKind::Custom(_) => "antigravity",
                    };
                    format!(
                        r#"{{"sessionId":"{}","title":"{}","epicId":{},"epicName":{},"agent":"{}","worktreeBranch":"{}","worktreePath":"{}","additions":{},"deletions":{},"compressionReason":"{}","conclusionLines":[{}],"preservedLogExcerpt":[{}],"externalSessionId":{},"compressedAt":"{}"}}"#,
                        escape_json_str(&c.session_id),
                        escape_json_str(&c.title),
                        c.epic_id
                            .as_ref()
                            .map(|s| format!("\"{}\"", escape_json_str(s)))
                            .unwrap_or_else(|| "null".to_string()),
                        c.epic_name
                            .as_ref()
                            .map(|s| format!("\"{}\"", escape_json_str(s)))
                            .unwrap_or_else(|| "null".to_string()),
                        agent_slug,
                        escape_json_str(&c.worktree_branch),
                        escape_json_str(&c.worktree_path),
                        c.additions,
                        c.deletions,
                        escape_json_str(&c.compression_reason),
                        concls.join(","),
                        excerpts.join(","),
                        c.external_session_id
                            .as_ref()
                            .map(|s| format!("\"{}\"", escape_json_str(s)))
                            .unwrap_or_else(|| "null".to_string()),
                        escape_json_str(&c.compressed_at)
                    )
                })
                .collect();
            format!(
                r#"{{"schemaVersion":1,"toolStates":[{}],"compressedCapsules":[{}]}}"#,
                tools_arr.join(","),
                caps_arr.join(",")
            )
        };
        let _ = atomic_write_string(&chiasma_dir.join("harness.json"), &harness_json);
        let _ = atomic_write_string(&chiasma_dir.join("settings.json"), &settings_json);
    }

    /// Loads `<repo>/.chiasma/harness.json` and `<repo>/.chiasma/settings.json` when their
    /// modification timestamps are newer than `<repo>/.chiasma/workspace-state.json` (or when
    /// `workspace-state.json` does not exist yet).
    pub(crate) fn load_repo_tiers_if_newer(&self, repo: &str) {
        let chiasma_dir = Path::new(repo).join(".chiasma");
        let state_mtime = fs::metadata(chiasma_dir.join("workspace-state.json"))
            .and_then(|m| m.modified())
            .ok();

        let harness_path = chiasma_dir.join("harness.json");
        let harness_is_newer = fs::metadata(&harness_path)
            .and_then(|m| m.modified())
            .ok()
            .is_some_and(|hm| state_mtime.is_none_or(|sm| hm > sm));
        if harness_is_newer {
            if let Ok(raw) = fs::read_to_string(&harness_path) {
                if let Ok(parsed) = JsonValue::parse(&raw) {
                    if let Some(comps) = parsed.get("components").and_then(|v| v.as_array()) {
                        let mut profile = lock_or_recover(&self.harness_profile);
                        for item in comps {
                            let Some(kind_slug) = item.get("kind").and_then(|v| v.as_str()) else {
                                continue;
                            };
                            let content = item.get("content").and_then(|v| v.as_str()).unwrap_or("");
                            let version = item.get("version").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                            let updated_by = item
                                .get("updatedBy")
                                .and_then(|v| v.as_str())
                                .unwrap_or("repo-harness-json");
                            if let Some(comp) = profile
                                .components
                                .iter_mut()
                                .find(|c| c.kind.as_slug() == kind_slug)
                            {
                                if version >= comp.version {
                                    comp.content = content.to_string();
                                    comp.version = version;
                                    comp.updated_by = updated_by.to_string();
                                }
                            }
                        }
                    }
                }
            }
        }

        let settings_path = chiasma_dir.join("settings.json");
        let settings_is_newer = fs::metadata(&settings_path)
            .and_then(|m| m.modified())
            .ok()
            .is_some_and(|tm| state_mtime.is_none_or(|sm| tm > sm));
        if settings_is_newer {
            if let Ok(raw) = fs::read_to_string(&settings_path) {
                if let Ok(parsed) = JsonValue::parse(&raw) {
                    if let Some(states) = parsed.get("toolStates").and_then(|v| v.as_array()) {
                        let mut reg = lock_or_recover(&self.tool_registry);
                        for item in states {
                            let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                                continue;
                            };
                            let enabled = item.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                            reg.set_enabled(id, enabled);
                        }
                    }
                }
            }
        }
    }

    /// Synchronizes the in-memory `HarnessProfile` and `AgentToolRegistry` from the persisted `workspace-state.json` payload if present.
    pub fn sync_harness_from_state_json(&self, raw_json: &str) {
        let Ok(parsed) = JsonValue::parse(raw_json) else {
            return;
        };
        self.sync_harness_from_parsed(&parsed);
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn sync_harness_from_parsed(&self, parsed: &JsonValue) {
        {
            let mut reg = lock_or_recover(&self.tool_registry);
            if let Some(items) = parsed.get("toolRegistry").and_then(|v| v.as_array()) {
                for item in items {
                    let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let enabled = item.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                    if !reg.set_enabled(id, enabled) {
                        let name = item
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or(id)
                            .to_string();
                        let category = item
                            .get("category")
                            .and_then(|v| v.as_str())
                            .unwrap_or("mcp_server")
                            .to_string();
                        let description = item
                            .get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let source = item
                            .get("source")
                            .and_then(|v| v.as_str())
                            .unwrap_or("custom")
                            .to_string();
                        let tools = item
                            .get("tools")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|t| t.as_str().map(|s| s.to_string()))
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        let mcp_server_key = item
                            .get("mcpServerKey")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        let mcp_command = item
                            .get("mcpCommand")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        let mcp_args = item
                            .get("mcpArgs")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|t| t.as_str().map(|s| s.to_string()))
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        let skill_path = item
                            .get("skillPath")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        let settings_tab = item
                            .get("settingsTab")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        let removable = item
                            .get("removable")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true);
                        reg.upsert_custom_entry(AgentCapabilityEntry {
                            id: id.to_string(),
                            name,
                            category,
                            description,
                            enabled,
                            default_enabled: true,
                            source,
                            tools,
                            mcp_server_key,
                            mcp_command,
                            mcp_args,
                            skill_path,
                            settings_tab,
                            removable,
                        });
                    }
                }
            }
        }

        {
            let mut profile = lock_or_recover(&self.harness_profile);
            if let Some(comps) = parsed.get("harnessComponents").and_then(|v| v.as_array()) {
                for item in comps {
                    let Some(slug) = item.get("kind").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(kind) = HarnessComponentKind::from_slug(slug) else {
                        continue;
                    };
                    let Some(content) = item.get("content").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let version = item
                        .get("version")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1) as u32;
                    let updated_by = item
                        .get("updatedBy")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Workspace State");
                    if let Some(entry) = profile.components.iter_mut().find(|c| c.kind == kind) {
                        entry.content = content.to_string();
                        entry.version = version.max(1);
                        entry.updated_by = updated_by.to_string();
                    }
                }
            }
            if let Some(lessons) = parsed.get("harnessLessons").and_then(|v| v.as_array()) {
                let mut loaded_lessons = Vec::new();
                for item in lessons {
                    let id = item
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("lesson-1")
                        .to_string();
                    let slug = item
                        .get("targetComponent")
                        .and_then(|v| v.as_str())
                        .unwrap_or("skills");
                    let kind = HarnessComponentKind::from_slug(slug)
                        .unwrap_or(HarnessComponentKind::Skills);
                    let trigger_source = item
                        .get("triggerSource")
                        .and_then(|v| v.as_str())
                        .unwrap_or("reflection")
                        .to_string();
                    let summary = item
                        .get("summary")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let applied_patch = item
                        .get("appliedPatch")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let created_at = item
                        .get("createdAt")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(now_iso8601_utc);
                    if !summary.is_empty() || !applied_patch.is_empty() {
                        loaded_lessons.push(HarnessLesson {
                            id,
                            target_component: kind,
                            trigger_source,
                            summary,
                            applied_patch,
                            created_at,
                        });
                    }
                }
                if !loaded_lessons.is_empty() {
                    profile.lessons = loaded_lessons;
                }
            }
        }

        if let Some(caps_arr) = parsed.get("compressedCapsules").and_then(|v| v.as_array()) {
            let mut capsules = lock_or_recover(&self.compressed_capsules);
            let mut loaded = Vec::new();
            for item in caps_arr {
                let Some(session_id) = item.get("sessionId").and_then(|v| v.as_str()) else {
                    continue;
                };
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(session_id)
                    .to_string();
                let epic_id = item
                    .get("epicId")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let epic_name = item
                    .get("epicName")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let agent = match item.get("agent").and_then(|v| v.as_str()).unwrap_or("codex") {
                    "claude_code" => AgentKind::ClaudeCode,
                    "antigravity" => AgentKind::Antigravity,
                    _ => AgentKind::Codex,
                };
                let worktree_branch = item
                    .get("worktreeBranch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let worktree_path = item
                    .get("worktreePath")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let additions = item.get("additions").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let deletions = item.get("deletions").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let compression_reason = item
                    .get("compressionReason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("smart_archive")
                    .to_string();
                let conclusion_lines = item
                    .get("conclusionLines")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|l| l.as_str().map(|s| s.to_string()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let preserved_log_excerpt = item
                    .get("preservedLogExcerpt")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|l| l.as_str().map(|s| s.to_string()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let external_session_id = item
                    .get("externalSessionId")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let compressed_at = item
                    .get("compressedAt")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(now_iso8601_utc);
                loaded.push(CompressedSessionCapsule {
                    session_id: session_id.to_string(),
                    title,
                    epic_id,
                    epic_name,
                    agent,
                    worktree_branch,
                    worktree_path,
                    additions,
                    deletions,
                    compression_reason,
                    conclusion_lines,
                    preserved_log_excerpt,
                    external_session_id,
                    compressed_at,
                });
            }
            *capsules = loaded;
        }

        let mut board = lock_or_recover(&self.board);
        let mut seen_card_ids = HashSet::new();
        if let Some(epics_arr) = parsed.get("epics").and_then(|v| v.as_array()) {
            for epic_val in epics_arr {
                let epic_id = epic_val
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let sub_items = epic_val
                    .get("items")
                    .and_then(|v| v.as_array())
                    .filter(|arr| !arr.is_empty())
                    .or_else(|| epic_val.get("subItems").and_then(|v| v.as_array()));
                if let Some(sub_items) = sub_items {
                    for sub in sub_items {
                        let Some(card_id) = sub.get("id").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        seen_card_ids.insert(card_id.to_string());
                        let title = sub
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or(card_id)
                            .to_string();
                        let description = sub
                            .get("summary")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let stage_slug = sub
                            .get("kanbanStage")
                            .and_then(|v| v.as_str())
                            .unwrap_or("in_progress");
                        let column =
                            ColumnId::from_slug(stage_slug).unwrap_or(ColumnId::InProgress);
                        let branch = sub
                            .get("worktreeBranch")
                            .and_then(|v| v.as_str())
                            .unwrap_or("main")
                            .to_string();
                        let wt_path = sub
                            .get("worktreePath")
                            .and_then(|v| v.as_str())
                            .unwrap_or(".")
                            .to_string();
                        let agent_slug = sub
                            .get("agent")
                            .and_then(|v| v.as_str())
                            .unwrap_or("claude_code");
                        let assigned_agent = match agent_slug {
                            "codex" => AgentKind::Codex,
                            "antigravity" => AgentKind::Antigravity,
                            _ => AgentKind::ClaudeCode,
                        };
                        let subtasks = sub
                            .get("subtasks")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .enumerate()
                                    .map(|(idx, st)| SubtaskItem {
                                        id: st
                                            .get("id")
                                            .and_then(|v| v.as_str())
                                            .map(|s| s.to_string())
                                            .unwrap_or_else(|| format!("st-{}", idx + 1)),
                                        title: st
                                            .get("title")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("Subtask")
                                            .to_string(),
                                        completed: st
                                            .get("completed")
                                            .and_then(|v| v.as_bool())
                                            .unwrap_or(false),
                                        completed_by: None,
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_else(|| {
                                vec![SubtaskItem {
                                    id: "st-1".to_string(),
                                    title: format!("Complete {}", title),
                                    completed: column == ColumnId::Done,
                                    completed_by: None,
                                }]
                            });
                        if let Some(existing) = board.cards.iter_mut().find(|c| c.id == card_id) {
                            existing.epic_id = epic_id.clone();
                            existing.title = title;
                            existing.description = description;
                            existing.column = column;
                            existing.assigned_agent = assigned_agent;
                        } else {
                            board.cards.push(TaskCard {
                                id: card_id.to_string(),
                                epic_id: epic_id.clone(),
                                title,
                                description,
                                column,
                                priority: Priority::Medium,
                                labels: vec![],
                                subtasks,
                                worktree: Some(WorktreeInfo {
                                    branch,
                                    base_branch: "main".to_string(),
                                    path: wt_path,
                                    additions: 0,
                                    deletions: 0,
                                    modified_files: vec![],
                                    file_stats: vec![],
                                    is_clean: true,
                                }),
                                external_issue: None,
                                assigned_agent,
                                review_agent: Some(AgentKind::Codex),
                                sessions: vec![],
                                pulse_digest: None,
                                convergence_state: ConvergenceState::RunningInWorktree,
                                updated_at: now_iso8601_utc(),
                            });
                        }
                    }
                }
            }
        }
        board
            .cards
            .retain(|c| seen_card_ids.contains(&c.id) || c.labels.iter().any(|l| l == "subagent"));
    }
}
