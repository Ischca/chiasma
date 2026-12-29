use crate::json::{escape_json_str, JsonValue};
use crate::models::{ColumnId, KanbanBoard};
use std::fs;

/// Built-in Model Context Protocol (MCP) Server handler.
/// Allows Claude Code, Codex, and Antigravity sessions to read Kanban card specs,
/// check off subtasks, and move cards across columns autonomously.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema_json: String,
}

/// A standardized, opt-in / opt-out capability (Built-in Tool, MCP Server, or `SKILL.md` Skill)
/// that is globally available to agents across all chats when `enabled == true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCapabilityEntry {
    pub id: String,
    pub name: String,
    /// `"builtin_tool"` | `"mcp_server"` | `"agent_skill"`
    pub category: String,
    pub description: String,
    pub enabled: bool,
    pub default_enabled: bool,
    pub source: String,
    pub tools: Vec<String>,
    pub mcp_server_key: Option<String>,
    pub mcp_command: Option<String>,
    pub mcp_args: Vec<String>,
    pub skill_path: Option<String>,
    pub settings_tab: Option<String>,
    pub removable: bool,
}

/// Additional transport & environment metadata for discovered or registered MCP servers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpServerExtraConfig {
    pub env: std::collections::BTreeMap<String, String>,
    pub url: Option<String>,
    pub transport_type: Option<String>,
}

/// Unified registry of all always-available agent tools, MCP servers, and discovered `SKILL.md` skills.
#[derive(Debug, Clone)]
pub struct AgentToolRegistry {
    pub entries: Vec<AgentCapabilityEntry>,
    pub mcp_extra: std::collections::BTreeMap<String, McpServerExtraConfig>,
}

impl AgentToolRegistry {
    /// Creates the default registry for `repo_path` and auto-discovers any workspace/user `SKILL.md` files and MCP servers.
    pub fn default_with_discovery(repo_path: &str, cua_bin: &str) -> Self {
        let entries = vec![
            AgentCapabilityEntry {
                id: "browser_use".to_string(),
                name: "組み込みブラウザ & Browser Use".to_string(),
                category: "builtin_tool".to_string(),
                description: "右パネルのアプリ内ブラウザおよび外部WebページのDOM読み取り・ナビゲーション・操作を実行する標準ツール".to_string(),
                enabled: true,
                default_enabled: true,
                source: "built-in · cua-driver CDP & In-App Browser".to_string(),
                tools: vec![
                    "get_browser_state".to_string(),
                    "browser_navigate".to_string(),
                    "browser_click".to_string(),
                    "browser_type".to_string(),
                    "skill_browser_use_navigate".to_string(),
                    "skill_browser_use_act".to_string(),
                    "chiasma_read_browser_console".to_string(),
                ],
                mcp_server_key: Some("cua-driver".to_string()),
                mcp_command: Some(cua_bin.to_string()),
                mcp_args: vec!["mcp".to_string()],
                skill_path: None,
                settings_tab: Some("browser".to_string()),
                removable: false,
            },
            AgentCapabilityEntry {
                id: "computer_use".to_string(),
                name: "コンピューターの使用 (Computer Use)".to_string(),
                category: "builtin_tool".to_string(),
                description: "macOS アクセシビリティ (AXUIElement) と背面イベント送信によりデスクトップアプリを操作・検証する標準ツール".to_string(),
                enabled: true,
                default_enabled: true,
                source: "built-in · cua-driver AX/CGEvent".to_string(),
                tools: vec![
                    "list_apps".to_string(),
                    "get_window_state".to_string(),
                    "click".to_string(),
                    "type_text".to_string(),
                    "hotkey".to_string(),
                    "skill_computer_use_inspect".to_string(),
                    "skill_computer_use_act".to_string(),
                ],
                mcp_server_key: Some("cua-driver".to_string()),
                mcp_command: Some(cua_bin.to_string()),
                mcp_args: vec!["mcp".to_string()],
                skill_path: None,
                settings_tab: Some("computer_use".to_string()),
                removable: false,
            },
            AgentCapabilityEntry {
                id: "kanban_mcp".to_string(),
                name: "Kanban ボード & サブタスク連携 MCP".to_string(),
                category: "builtin_tool".to_string(),
                description: "タスク仕様の取得、サブタスクのチェック完了、In Review へのカード移動をエージェントが自律実行する標準ツール".to_string(),
                enabled: true,
                default_enabled: true,
                source: "built-in · KanbanMcpServer".to_string(),
                tools: vec![
                    "kanban_get_task".to_string(),
                    "kanban_toggle_subtask".to_string(),
                    "kanban_move_card".to_string(),
                    "kanban_spawn_subagent".to_string(),
                    "chiasma_plan_tasks".to_string(),
                    "chiasma_update_task".to_string(),
                    "chiasma_epic_read".to_string(),
                    "chiasma_epic_upsert".to_string(),
                    "chiasma_session_links_read".to_string(),
                    "chiasma_session_link_add".to_string(),
                    "chiasma_session_link_remove".to_string(),
                    "chiasma_session_propose".to_string(),
                    "chiasma_read_turn_context".to_string(),
                    "chiasma_project_read".to_string(),
                    "chiasma_project_knowledge_upsert".to_string(),
                    "chiasma_context_brief".to_string(),
                    "chiasma_worktree_status".to_string(),
                    "chiasma_read_terminal_output".to_string(),
                ],
                mcp_server_key: None,
                mcp_command: None,
                mcp_args: Vec::new(),
                skill_path: None,
                settings_tab: None,
                removable: false,
            },
            AgentCapabilityEntry {
                id: "github_workflow".to_string(),
                name: "GitHub Issues / PR 自動同期 (gh CLI)".to_string(),
                category: "builtin_tool".to_string(),
                description: "GitHub Issue ステータス同期、PR 作成・CI チェック取得、Self-Healing PR 修復を実行する標準ツール".to_string(),
                enabled: true,
                default_enabled: true,
                source: "built-in · gh CLI & SelfHealingPrEngine".to_string(),
                tools: vec![
                    "gh_issue_sync".to_string(),
                    "gh_pr_create".to_string(),
                    "gh_pr_checks".to_string(),
                ],
                mcp_server_key: None,
                mcp_command: None,
                mcp_args: Vec::new(),
                skill_path: None,
                settings_tab: Some("worktree_pr".to_string()),
                removable: false,
            },
            AgentCapabilityEntry {
                id: "harness_verifier".to_string(),
                name: "Harness² Worktree 検証 & Reflection".to_string(),
                category: "builtin_tool".to_string(),
                description: "Worktree 内の Guardrails / ビルド検証および Experience Reflection 学習ループを常時提供する標準ツール".to_string(),
                enabled: true,
                default_enabled: true,
                source: "built-in · Harness2Engine".to_string(),
                tools: vec![
                    "harness_verify_worktree".to_string(),
                    "harness_record_lesson".to_string(),
                ],
                mcp_server_key: Some("chiasma-mcp".to_string()),
                mcp_command: None,
                mcp_args: vec!["--mcp-stdio".to_string()],
                skill_path: None,
                settings_tab: Some("harness".to_string()),
                removable: false,
            },
        ];

        let mut reg = Self {
            entries,
            mcp_extra: std::collections::BTreeMap::new(),
        };
        reg.rescan_workspace_skills(repo_path);
        reg
    }

    fn resolve_home_dir() -> Option<String> {
        crate::env_config::home_dir()
    }

    /// Scans both workspace (`<repo>/.agents/skills`, `.claude/skills`, `.codex/skills`, `.cursor/skills`)
    /// and global (`~/.agents/skills`, `~/.claude/skills`, `~/.codex/skills`, `~/.gemini/antigravity/skills`, `~/.cursor/skills`)
    /// `SKILL.md` directories, as well as workspace and global MCP configurations (`.mcp.json`, `~/.claude.json`, `.codex/config.toml`, etc.),
    /// while deduplicating symlinks and preserving existing opt-in/opt-out states.
    pub fn rescan_workspace_skills(&mut self, repo_path: &str) {
        let mut search_dirs: Vec<(String, String)> = vec![
            (
                format!("{}/.agents/skills", repo_path),
                "workspace · .agents/skills".to_string(),
            ),
            (
                format!("{}/.claude/skills", repo_path),
                "workspace · .claude/skills".to_string(),
            ),
            (
                format!("{}/.codex/skills", repo_path),
                "workspace · .codex/skills".to_string(),
            ),
            (
                format!("{}/.cursor/skills", repo_path),
                "workspace · .cursor/skills".to_string(),
            ),
        ];

        if let Some(home) = Self::resolve_home_dir() {
            let codex_home = crate::env_config::read_env_non_empty("CODEX_HOME")
                .unwrap_or_else(|| format!("{}/.codex", home));
            search_dirs.push((
                format!("{}/.agents/skills", home),
                "global · ~/.agents/skills".to_string(),
            ));
            search_dirs.push((
                format!("{}/.claude/skills", home),
                "global · ~/.claude/skills".to_string(),
            ));
            search_dirs.push((
                format!("{}/skills", codex_home),
                "global · ~/.codex/skills".to_string(),
            ));
            search_dirs.push((
                format!("{}/.gemini/antigravity/skills", home),
                "global · ~/.gemini/antigravity/skills".to_string(),
            ));
            search_dirs.push((
                format!("{}/.cursor/skills", home),
                "global · ~/.cursor/skills".to_string(),
            ));
        }

        let mut seen_canonical_skills = std::collections::BTreeSet::new();

        for (dir_path, scope_label) in search_dirs {
            let candidate_dirs = Self::collect_skill_dirs( std::path::Path::new(&dir_path));
            for path in candidate_dirs {
                let skill_md_path = path.join("SKILL.md");
                if !skill_md_path.exists() {
                    continue;
                }
                let canonical = fs::canonicalize(&skill_md_path)
                    .unwrap_or_else(|_| skill_md_path.clone());
                if !seen_canonical_skills.insert(canonical) {
                    continue;
                }
                let Ok(raw_md) = fs::read_to_string(&skill_md_path) else {
                    continue;
                };
                let folder_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "skill".to_string());
                let (parsed_name, parsed_desc, mut parsed_tools) =
                    Self::parse_skill_frontmatter_and_tools(&raw_md, &folder_name);
                if parsed_tools.is_empty() {
                    parsed_tools.push(format!("SKILL.md ({})", folder_name));
                }
                for sub_dir in ["scripts", "references", "assets"] {
                    if path.join(sub_dir).is_dir() {
                        parsed_tools.push(format!("{}/", sub_dir));
                    }
                }

                let is_global = scope_label.starts_with("global");
                let cap_id = if is_global {
                    // If a workspace skill with the same folder_name already exists, keep separate id only if different
                    if self.entries.iter().any(|e| e.id == format!("skill:{}", folder_name)) {
                        format!("skill:global:{}", folder_name)
                    } else {
                        format!("skill:{}", folder_name)
                    }
                } else {
                    format!("skill:{}", folder_name)
                };
                let rel_source = format!("{}/{}", scope_label, folder_name);
                let full_path = skill_md_path.to_string_lossy().to_string();

                if let Some(existing) = self.entries.iter_mut().find(|e| {
                    e.id == cap_id
                        || e.skill_path.as_deref() == Some(full_path.as_str())
                }) {
                    existing.name = parsed_name;
                    existing.description = parsed_desc;
                    existing.source = rel_source;
                    existing.tools = parsed_tools;
                    existing.skill_path = Some(full_path);
                } else {
                    self.entries.push(AgentCapabilityEntry {
                        id: cap_id,
                        name: parsed_name,
                        category: "agent_skill".to_string(),
                        description: parsed_desc,
                        enabled: true,
                        default_enabled: true,
                        source: rel_source,
                        tools: parsed_tools,
                        mcp_server_key: None,
                        mcp_command: None,
                        mcp_args: Vec::new(),
                        skill_path: Some(full_path),
                        settings_tab: None,
                        removable: false,
                    });
                }
            }
        }

        self.rescan_mcp_servers(repo_path);
        self.rescan_subagents(repo_path);
    }

    /// Scans both workspace (`<repo>/.claude/agents`, `.agents/agents`, `.codex/agents`)
    /// and global (`~/.claude/agents`, `~/.agents/agents`, `~/.codex/agents`)
    /// custom subagent markdown files (`*.md`), deduplicating symlinks and preserving opt-in/opt-out states.
    pub fn rescan_subagents(&mut self, repo_path: &str) {
        let mut search_dirs: Vec<(String, String)> = vec![
            (
                format!("{}/.claude/agents", repo_path),
                "workspace · .claude/agents".to_string(),
            ),
            (
                format!("{}/.agents/agents", repo_path),
                "workspace · .agents/agents".to_string(),
            ),
            (
                format!("{}/.codex/agents", repo_path),
                "workspace · .codex/agents".to_string(),
            ),
        ];

        if let Some(home) = Self::resolve_home_dir() {
            let codex_home = crate::env_config::read_env_non_empty("CODEX_HOME")
                .unwrap_or_else(|| format!("{}/.codex", home));
            search_dirs.push((
                format!("{}/.claude/agents", home),
                "global · ~/.claude/agents".to_string(),
            ));
            search_dirs.push((
                format!("{}/.agents/agents", home),
                "global · ~/.agents/agents".to_string(),
            ));
            search_dirs.push((
                format!("{}/agents", codex_home),
                "global · ~/.codex/agents".to_string(),
            ));
        }

        let mut seen_canonical_agents = std::collections::BTreeSet::new();

        for (dir_path, scope_label) in search_dirs {
            let Ok(read_dir) = fs::read_dir(&dir_path) else {
                continue;
            };
            let mut entries: Vec<_> = read_dir.filter_map(|e| e.ok()).collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                if path.extension().and_then(|s| s.to_str()) != Some("md") {
                    continue;
                }
                let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if !seen_canonical_agents.insert(canonical) {
                    continue;
                }
                let Ok(raw_md) = fs::read_to_string(&path) else {
                    continue;
                };
                let stem = path
                    .file_stem()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "subagent".to_string());
                let (parsed_name, parsed_desc, mut parsed_tools) =
                    Self::parse_subagent_frontmatter(&raw_md, &stem);
                if parsed_tools.is_empty() {
                    parsed_tools.push(format!("subagent:{}", stem));
                }

                let is_global = scope_label.starts_with("global");
                let cap_id = if is_global
                    && self
                        .entries
                        .iter()
                        .any(|e| e.id == format!("subagent:{}", stem))
                {
                    format!("subagent:global:{}", stem)
                } else {
                    format!("subagent:{}", stem)
                };
                let rel_source = format!("{}/{}.md", scope_label, stem);
                let full_path = path.to_string_lossy().to_string();

                if let Some(existing) = self.entries.iter_mut().find(|e| {
                    e.id == cap_id || e.skill_path.as_deref() == Some(full_path.as_str())
                }) {
                    existing.name = parsed_name;
                    existing.description = parsed_desc;
                    existing.source = rel_source;
                    existing.tools = parsed_tools;
                    existing.skill_path = Some(full_path);
                } else {
                    self.entries.push(AgentCapabilityEntry {
                        id: cap_id,
                        name: parsed_name,
                        category: "subagent".to_string(),
                        description: parsed_desc,
                        enabled: true,
                        default_enabled: true,
                        source: rel_source,
                        tools: parsed_tools,
                        mcp_server_key: None,
                        mcp_command: None,
                        mcp_args: Vec::new(),
                        skill_path: Some(full_path),
                        settings_tab: None,
                        removable: false,
                    });
                }
            }
        }
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    fn parse_subagent_frontmatter(
        raw_md: &str,
        fallback_name: &str,
    ) -> (String, String, Vec<String>) {
        let mut name = fallback_name.to_string();
        let mut description = String::new();
        let mut tools = Vec::new();
        let trimmed = raw_md.trim_start();
        if let Some(rest) = trimmed.strip_prefix("---") {
            if let Some((fm, body)) = rest.split_once("---") {
                for line in fm.lines() {
                    let line = line.trim();
                    if let Some(v) = line.strip_prefix("name:") {
                        let clean = v.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() {
                            name = clean.to_string();
                        }
                    } else if let Some(v) = line.strip_prefix("description:") {
                        let clean = v.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() && clean != "|" && clean != ">" {
                            description = clean.to_string();
                        }
                    } else if let Some(v) = line.strip_prefix("model:") {
                        let clean = v.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() {
                            tools.push(format!("model:{}", clean));
                        }
                    } else if let Some(v) = line
                        .strip_prefix("allowed-tools:")
                        .or_else(|| line.strip_prefix("tools:"))
                    {
                        for item in v.split(',') {
                            let clean = item
                                .trim()
                                .trim_matches('[')
                                .trim_matches(']')
                                .trim_matches('"')
                                .trim_matches('\'');
                            if !clean.is_empty() {
                                tools.push(clean.to_string());
                            }
                        }
                    }
                }
                if description.is_empty() {
                    for line in body.lines() {
                        let l = line.trim();
                        if !l.is_empty() && !l.starts_with('#') {
                            description = l.to_string();
                            break;
                        }
                    }
                }
            }
        }
        if description.is_empty() {
            description = format!("Custom Subagent ({})", fallback_name);
        }
        (name, description, tools)
    }

    fn collect_skill_dirs(base_dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let Ok(read_dir) = fs::read_dir(base_dir) else {
            return out;
        };
        let mut level1: Vec<_> = read_dir.filter_map(|e| e.ok()).collect();
        level1.sort_by_key(|e| e.file_name());
        for entry in level1 {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            if p.join("SKILL.md").exists() {
                out.push(p);
            } else if let Ok(sub_read) = fs::read_dir(&p) {
                let mut level2: Vec<_> = sub_read.filter_map(|e| e.ok()).collect();
                level2.sort_by_key(|e| e.file_name());
                for sub_entry in level2 {
                    let sp = sub_entry.path();
                    if sp.is_dir() && sp.join("SKILL.md").exists() {
                        out.push(sp);
                    }
                }
            }
        }
        out
    }

    /// Discovers MCP servers defined in workspace and global standard config files:
    /// - `<repo>/.mcp.json`, `<repo>/.cursor/mcp.json`
    /// - `<repo>/.codex/config.toml`
    /// - `~/.claude.json`, `~/.claude/settings.json`, `~/.cursor/mcp.json`, `~/.gemini/antigravity/mcp_config.json`
    /// - `~/.codex/config.toml` (`$CODEX_HOME/config.toml`)
    pub fn rescan_mcp_servers(&mut self, repo_path: &str) {
        let mut json_sources: Vec<(String, String)> = vec![
            (
                format!("{}/.mcp.json", repo_path),
                "workspace · .mcp.json".to_string(),
            ),
            (
                format!("{}/.cursor/mcp.json", repo_path),
                "workspace · .cursor/mcp.json".to_string(),
            ),
        ];
        let mut toml_sources: Vec<(String, String)> = vec![(
            format!("{}/.codex/config.toml", repo_path),
            "workspace · .codex/config.toml".to_string(),
        )];

        if let Some(home) = Self::resolve_home_dir() {
            let codex_home = crate::env_config::read_env_non_empty("CODEX_HOME")
                .unwrap_or_else(|| format!("{}/.codex", home));
            json_sources.push((
                format!("{}/.claude.json", home),
                "global · ~/.claude.json".to_string(),
            ));
            json_sources.push((
                format!("{}/.claude/settings.json", home),
                "global · ~/.claude/settings.json".to_string(),
            ));
            json_sources.push((
                format!("{}/.claude/mcp.json", home),
                "global · ~/.claude/mcp.json".to_string(),
            ));
            json_sources.push((
                format!("{}/.cursor/mcp.json", home),
                "global · ~/.cursor/mcp.json".to_string(),
            ));
            json_sources.push((
                format!("{}/.gemini/antigravity/mcp_config.json", home),
                "global · ~/.gemini/antigravity/mcp_config.json".to_string(),
            ));
            toml_sources.push((
                format!("{}/config.toml", codex_home),
                "global · ~/.codex/config.toml".to_string(),
            ));
        }

        let canonical_repo = fs::canonicalize(repo_path)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| repo_path.to_string());

        for (file_path, source_label) in json_sources {
            let Ok(raw) = fs::read_to_string(&file_path) else {
                continue;
            };
            let Ok(parsed) = JsonValue::parse(&raw) else {
                continue;
            };
            if let Some(mcp_obj) = parsed.get("mcpServers").and_then(|v| v.as_object()) {
                for (server_key, server_val) in mcp_obj {
                    self.ingest_discovered_mcp_json_entry(server_key, server_val, &source_label);
                }
            }
            // Also check Claude Code project-scoped `projects.<repo_path>.mcpServers` in `~/.claude.json`
            if let Some(projects_obj) = parsed.get("projects").and_then(|v| v.as_object()) {
                for (proj_path, proj_val) in projects_obj {
                    if proj_path == repo_path || proj_path == &canonical_repo {
                        if let Some(mcp_obj) =
                            proj_val.get("mcpServers").and_then(|v| v.as_object())
                        {
                            for (server_key, server_val) in mcp_obj {
                                self.ingest_discovered_mcp_json_entry(
                                    server_key,
                                    server_val,
                                    "workspace · ~/.claude.json (project)",
                                );
                            }
                        }
                    }
                }
            }
        }

        for (file_path, source_label) in toml_sources {
            let Ok(raw) = fs::read_to_string(&file_path) else {
                continue;
            };
            self.ingest_discovered_codex_toml(&raw, &source_label);
        }
    }

    fn ingest_discovered_mcp_json_entry(
        &mut self,
        server_key: &str,
        server_val: &JsonValue,
        source_label: &str,
    ) {
        let key = server_key.trim();
        if key.is_empty() || key == "cua-driver" || key == "chiasma-mcp" {
            return;
        }
        let command = server_val
            .get("command")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let url = server_val
            .get("url")
            .or_else(|| server_val.get("serverUrl"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if command.is_none() && url.is_none() {
            return;
        }
        let args = server_val
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.as_str().map(|s| s.to_string()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let transport_type = server_val
            .get("type")
            .or_else(|| server_val.get("transport"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                if url.is_some() {
                    Some("http".to_string())
                } else {
                    Some("stdio".to_string())
                }
            });
        let mut env_map = std::collections::BTreeMap::new();
        if let Some(env_obj) = server_val.get("env").and_then(|v| v.as_object()) {
            for (ek, ev) in env_obj {
                if let Some(s) = ev.as_str() {
                    env_map.insert(ek.clone(), s.to_string());
                }
            }
        }
        let is_disabled = server_val
            .get("disabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || server_val
                .get("enabled")
                .and_then(|v| v.as_bool())
                .map(|b| !b)
                .unwrap_or(false);

        self.upsert_discovered_mcp_server(
            key,
            command,
            args,
            url,
            transport_type,
            env_map,
            !is_disabled,
            source_label,
        );
    }

    fn ingest_discovered_codex_toml(&mut self, raw_toml: &str, source_label: &str) {
        let mut current_server_key: Option<String> = None;
        let mut current_env_server_key: Option<String> = None;
        let mut cmd_map: std::collections::BTreeMap<String, Option<String>> =
            std::collections::BTreeMap::new();
        let mut args_map: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        let mut url_map: std::collections::BTreeMap<String, Option<String>> =
            std::collections::BTreeMap::new();
        let mut enabled_map: std::collections::BTreeMap<String, bool> =
            std::collections::BTreeMap::new();
        let mut env_map: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, String>,
        > = std::collections::BTreeMap::new();

        for raw_line in raw_toml.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let sec = &line[1..line.len() - 1].trim();
                if let Some(rest) = sec.strip_prefix("mcp_servers.") {
                    if let Some(env_key) = rest.strip_suffix(".env") {
                        let k = env_key.trim().trim_matches('"').to_string();
                        current_env_server_key = Some(k);
                        current_server_key = None;
                    } else if !rest.contains('.') {
                        let k = rest.trim().trim_matches('"').to_string();
                        current_server_key = Some(k);
                        current_env_server_key = None;
                    } else {
                        current_server_key = None;
                        current_env_server_key = None;
                    }
                } else {
                    current_server_key = None;
                    current_env_server_key = None;
                }
                continue;
            }
            let Some((k_raw, v_raw)) = line.split_once('=') else {
                continue;
            };
            let k = k_raw.trim();
            let v = v_raw.trim();
            if let Some(ref srv) = current_env_server_key {
                let val_clean = v.trim_matches('"').trim_matches('\'').to_string();
                env_map
                    .entry(srv.clone())
                    .or_default()
                    .insert(k.trim_matches('"').to_string(), val_clean);
                continue;
            }
            let Some(ref srv) = current_server_key else {
                continue;
            };
            match k {
                "command" => {
                    let c = v.trim_matches('"').trim_matches('\'').to_string();
                    if !c.is_empty() {
                        cmd_map.insert(srv.clone(), Some(c));
                    }
                }
                "url" => {
                    let u = v.trim_matches('"').trim_matches('\'').to_string();
                    if !u.is_empty() {
                        url_map.insert(srv.clone(), Some(u));
                    }
                }
                "enabled" => {
                    enabled_map.insert(srv.clone(), v != "false");
                }
                "args" => {
                    if let Ok(JsonValue::Array(arr)) = JsonValue::parse(v) {
                        let parsed_args = arr
                            .iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect::<Vec<_>>();
                        args_map.insert(srv.clone(), parsed_args);
                    }
                }
                _ => {}
            }
        }

        let all_keys: std::collections::BTreeSet<String> = cmd_map
            .keys()
            .chain(url_map.keys())
            .cloned()
            .collect();
        for key in all_keys {
            if key == "cua-driver" || key == "chiasma-mcp" {
                continue;
            }
            let cmd = cmd_map.remove(&key).flatten();
            let url = url_map.remove(&key).flatten();
            let args = args_map.remove(&key).unwrap_or_default();
            let enabled = enabled_map.remove(&key).unwrap_or(true);
            let envs = env_map.remove(&key).unwrap_or_default();
            let transport_type = if url.is_some() {
                Some("http".to_string())
            } else {
                Some("stdio".to_string())
            };
            self.upsert_discovered_mcp_server(
                &key,
                cmd,
                args,
                url,
                transport_type,
                envs,
                enabled,
                source_label,
            );
        }
    }

    fn upsert_discovered_mcp_server(
        &mut self,
        key: &str,
        command: Option<String>,
        args: Vec<String>,
        url: Option<String>,
        transport_type: Option<String>,
        env_map: std::collections::BTreeMap<String, String>,
        default_enabled: bool,
        source_label: &str,
    ) {
        let entry_id = format!("mcp:{}", key);
        let effective_cmd = command.clone().or_else(|| url.clone());
        let desc = if let Some(ref u) = url {
            format!("Remote MCP サーバー ({}) — {}", u, source_label)
        } else if let Some(ref c) = command {
            let joined = if args.is_empty() {
                c.clone()
            } else {
                format!("{} {}", c, args.join(" "))
            };
            format!("MCP サーバー (`{}`) — {}", joined, source_label)
        } else {
            format!("MCP サーバー ({})", source_label)
        };

        let mut tools_summary = vec![format!("mcp_server:{}", key)];
        if !env_map.is_empty() {
            tools_summary.push(format!("env:{} keys", env_map.len()));
        }
        if let Some(ref t) = transport_type {
            tools_summary.push(format!("transport:{}", t));
        }

        self.mcp_extra.insert(
            key.to_string(),
            McpServerExtraConfig {
                env: env_map,
                url,
                transport_type,
            },
        );

        if let Some(existing) = self.entries.iter_mut().find(|e| {
            e.id == entry_id || e.mcp_server_key.as_deref() == Some(key)
        }) {
            // Do not overwrite user-customized built-in capabilities
            if existing.category == "builtin_tool" {
                return;
            }
            if existing.mcp_command.is_none() {
                existing.mcp_command = effective_cmd;
            }
            if existing.mcp_args.is_empty() && !args.is_empty() {
                existing.mcp_args = args;
            }
        } else {
            self.entries.push(AgentCapabilityEntry {
                id: entry_id,
                name: format!("MCP: {}", key),
                category: "mcp_server".to_string(),
                description: desc,
                enabled: default_enabled,
                default_enabled,
                source: source_label.to_string(),
                tools: tools_summary,
                mcp_server_key: Some(key.to_string()),
                mcp_command: effective_cmd,
                mcp_args: args,
                skill_path: None,
                settings_tab: None,
                removable: true,
            });
        }
    }

    fn parse_skill_frontmatter_and_tools(
        raw_md: &str,
        fallback_name: &str,
    ) -> (String, String, Vec<String>) {
        let mut name = fallback_name.to_string();
        let mut description = String::new();
        let mut tools = Vec::new();
        let trimmed = raw_md.trim_start();
        if let Some(rest) = trimmed.strip_prefix("---") {
            if let Some((fm, body)) = rest.split_once("---") {
                for line in fm.lines() {
                    let line = line.trim();
                    if let Some(v) = line.strip_prefix("name:") {
                        let clean = v.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() {
                            name = clean.to_string();
                        }
                    } else if let Some(v) = line.strip_prefix("description:") {
                        let clean = v.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() && clean != "|" && clean != ">" {
                            description = clean.to_string();
                        }
                    } else if let Some(v) = line
                        .strip_prefix("allowed-tools:")
                        .or_else(|| line.strip_prefix("tools:"))
                    {
                        for item in v.split(',') {
                            let clean = item
                                .trim()
                                .trim_matches('[')
                                .trim_matches(']')
                                .trim_matches('"')
                                .trim_matches('\'');
                            if !clean.is_empty() {
                                tools.push(clean.to_string());
                            }
                        }
                    }
                }
                if description.is_empty() {
                    for line in body.lines() {
                        let l = line.trim();
                        if !l.is_empty() && !l.starts_with('#') {
                            description = l.to_string();
                            break;
                        }
                    }
                }
            }
        }
        if description.is_empty() {
            description = format!("Agent Skill ({})", fallback_name);
        }
        (name, description, tools)
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.enabled)
            .unwrap_or(false)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.enabled = enabled;
            return true;
        }
        false
    }

    pub fn upsert_custom_entry(&mut self, entry: AgentCapabilityEntry) {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
    }

    pub fn remove_custom_entry(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !(e.id == id && e.removable));
        self.entries.len() < before
    }

    /// Generates the prompt capability manifest injected into every agent session,
    /// including ONLY capabilities that are currently opted-in (`enabled == true`).
    pub fn build_prompt_manifest(&self, cua_bin: &str) -> String {
        self.format_prompt_manifest(cua_bin, false)
    }

    /// Lists Chiasma workflow tools for Coexist mode. The CLI discovers native skills,
    /// subagents and configured MCP tools separately.
    pub fn build_chiasma_only_manifest(&self, cua_bin: &str) -> String {
        self.format_prompt_manifest(cua_bin, true)
    }

    fn format_prompt_manifest(&self, cua_bin: &str, chiasma_only: bool) -> String {
        let enabled_items: Vec<&AgentCapabilityEntry> = self
            .entries
            .iter()
            .filter(|e| e.enabled && (!chiasma_only || e.category == "builtin_tool"))
            .collect();
        let disabled_items: Vec<&str> = if chiasma_only {
            Vec::new()
        } else {
            self.entries
                .iter()
                .filter(|e| !e.enabled)
                .map(|e| e.id.as_str())
                .collect()
        };

        if enabled_items.is_empty() {
            return if chiasma_only {
                String::new()
            } else {
                "[Enabled Agent Tools & Skills]\n- None (All optional tools/skills are currently opted out in Settings)".to_string()
            };
        }

        let mut lines = vec![if chiasma_only {
            format!(
                "[Chiasma Outer Workflow Tools ({} active)]",
                enabled_items.len()
            )
        } else {
            format!(
                "[Enabled Agent Tools & Skills — Unified Registry ({} active)]",
                enabled_items.len()
            )
        }];

        for item in enabled_items {
            match item.id.as_str() {
                "browser_use" => {
                    lines.push(format!(
                        "- [builtin_tool] browser_use ({}) -> Cua Driver CDP MCP (`get_browser_state`, `browser_prepare`, `browser_navigate`, `browser_click`, `browser_type`, `browser_pointer`, `browser_dialog`) & In-App Browser (`POST /api/browser/navigate`) / CLI (`{} call <tool> '<json>'`)",
                        item.name, cua_bin
                    ));
                }
                "computer_use" => {
                    lines.push(format!(
                        "- [builtin_tool] computer_use ({}) -> Cua Driver Native AX/CGEvent MCP (`start_session`, `list_apps`, `list_windows`, `get_window_state`, `get_desktop_state`, `click`, `type_text`, `press_key`, `hotkey`, `end_session`) / CLI (`{} call <tool> '<json>'`)",
                        item.name, cua_bin
                    ));
                }
                _ => {
                    let tools_str = if item.tools.is_empty() {
                        String::new()
                    } else {
                        format!(" [tools: {}]", item.tools.join(", "))
                    };
                    let path_str = item
                        .skill_path
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|p| {
                            if item.category == "subagent" {
                                format!(" (agent: `{}`)", p)
                            } else {
                                format!(" (SKILL.md: `{}`)", p)
                            }
                        })
                        .unwrap_or_default();
                    let scope_tag = if item.source.starts_with("global") {
                        " [global]"
                    } else if item.source.starts_with("workspace") {
                        " [workspace]"
                    } else {
                        ""
                    };
                    lines.push(format!(
                        "- [{}{}] {} ({}) -> {}{}{}",
                        item.category, scope_tag, item.id, item.name, item.description, tools_str, path_str
                    ));
                }
            }
        }

        if self.is_enabled("kanban_mcp") {
            lines.push(
                "- [Subagent Orchestration] Native subagents (`Task` / `Agent`) run inside the current worktree; to spawn an isolated Git Worktree subagent in parallel (including cross-CLI delegation Claude Code <-> Codex), call MCP tool `kanban_spawn_subagent` or `POST /api/subagent/spawn`. For multi-step or delegatable work, call `chiasma_plan_tasks` to create structured tasks (`auto_execute: true` hands off execution to Chiasma's orchestrator after your turn) and `chiasma_update_task` to update progress (do NOT create tasks for simple Q&A or trivial single-step edits)."
                    .to_string(),
            );
        }

        if !disabled_items.is_empty() {
            lines.push(format!(
                "- [Opted-Out / Disabled by User]: {}",
                disabled_items.join(", ")
            ));
        }

        lines.join("\n")
    }

    fn toml_key(raw: &str) -> String {
        if raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            raw.to_string()
        } else {
            format!("\"{}\"", escape_json_str(raw))
        }
    }

    fn resolve_chiasma_mcp_bin() -> String {
        std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
            .filter(|s| !s.contains("/deps/"))
            .unwrap_or_else(|| "chiasma".to_string())
    }

    fn is_chiasma_mcp_enabled(&self) -> bool {
        self.is_enabled("kanban_mcp")
            || self.is_enabled("github_workflow")
            || self.is_enabled("harness_verifier")
    }

    /// Generates a minimal `.chiasma/chiasma-only-mcp.json` containing only `chiasma-mcp`
    /// (excluding `cua-driver` and all external MCP servers).
    pub fn build_chiasma_only_mcp_json(&self) -> String {
        if !self.is_chiasma_mcp_enabled() {
            return "{\n  \"mcpServers\": {}\n}\n".to_string();
        }
        let escaped_self = escape_json_str(&Self::resolve_chiasma_mcp_bin());
        format!(
            "{{\n  \"mcpServers\": {{\n    \"chiasma-mcp\": {{\n      \"command\": \"{}\",\n      \"args\": [\"--mcp-stdio\"]\n    }}\n  }}\n}}\n",
            escaped_self
        )
    }

    /// Generates `(.mcp.json, .codex/config.toml)` dynamically from all opted-in (`enabled == true`) MCP-backed tools & servers,
    /// preserving any discovered or user-specified `env` variables and remote `url` (SSE / Streamable HTTP) endpoints.
    pub fn build_mcp_configs(&self, cua_bin: &str) -> (String, String) {
        let browser_on = self.is_enabled("browser_use");
        let computer_on = self.is_enabled("computer_use");
        let chiasma_mcp_on = self.is_chiasma_mcp_enabled();

        let mut mcp_servers_json = Vec::new();
        let mut codex_toml_blocks = Vec::new();

        if browser_on || computer_on {
            let escaped_cua = escape_json_str(cua_bin);
            let browser_flag = if browser_on { "1" } else { "0" };
            let computer_flag = if computer_on { "1" } else { "0" };
            mcp_servers_json.push(format!(
                "    \"cua-driver\": {{\n      \"command\": \"{}\",\n      \"args\": [\"mcp\"],\n      \"env\": {{\n        \"CUA_DRIVER_PERMISSION_MODE\": \"standard\",\n        \"CUA_ENABLE_BROWSER_USE\": \"{}\",\n        \"CUA_ENABLE_COMPUTER_USE\": \"{}\"\n      }}\n    }}",
                escaped_cua,
                browser_flag,
                computer_flag
            ));
            codex_toml_blocks.push(format!(
                "[mcp_servers.cua-driver]\ncommand = \"{}\"\nargs = [\"mcp\"]\n\n[mcp_servers.cua-driver.env]\nCUA_DRIVER_PERMISSION_MODE = \"standard\"\nCUA_ENABLE_BROWSER_USE = \"{}\"\nCUA_ENABLE_COMPUTER_USE = \"{}\"\n",
                escaped_cua,
                browser_flag,
                computer_flag
            ));
        }

        if chiasma_mcp_on {
            let self_bin = Self::resolve_chiasma_mcp_bin();
            let escaped_self = escape_json_str(&self_bin);
            mcp_servers_json.push(format!(
                "    \"chiasma-mcp\": {{\n      \"command\": \"{}\",\n      \"args\": [\"--mcp-stdio\"]\n    }}",
                escaped_self
            ));
            codex_toml_blocks.push(format!(
                "[mcp_servers.chiasma-mcp]\ncommand = \"{}\"\nargs = [\"--mcp-stdio\"]\n",
                escaped_self
            ));
        }

        for entry in &self.entries {
            if !entry.enabled || entry.id == "browser_use" || entry.id == "computer_use" {
                continue;
            }
            if let (Some(server_key), Some(cmd)) = (&entry.mcp_server_key, &entry.mcp_command) {
                if server_key == "cua-driver" || server_key == "chiasma-mcp" || cmd.is_empty() {
                    continue;
                }
                let extra = self.mcp_extra.get(server_key);
                let remote_url = extra
                    .and_then(|x| x.url.clone())
                    .or_else(|| {
                        if cmd.starts_with("http://") || cmd.starts_with("https://") {
                            Some(cmd.clone())
                        } else {
                            None
                        }
                    });

                let env_entries: Vec<(String, String)> = extra
                    .map(|x| {
                        x.env
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                let toml_srv = Self::toml_key(server_key);

                if let Some(url_str) = remote_url {
                    let transport = extra
                        .and_then(|x| x.transport_type.as_deref())
                        .unwrap_or("http");
                    mcp_servers_json.push(format!(
                        "    \"{}\": {{\n      \"type\": \"{}\",\n      \"url\": \"{}\"\n    }}",
                        escape_json_str(server_key),
                        escape_json_str(transport),
                        escape_json_str(&url_str)
                    ));
                    let env_toml_block = if env_entries.is_empty() {
                        String::new()
                    } else {
                        let lines: Vec<String> = env_entries
                            .iter()
                            .map(|(k, v)| {
                                format!(
                                    "{} = \"{}\"",
                                    Self::toml_key(k),
                                    escape_json_str(v)
                                )
                            })
                            .collect();
                        format!("\n[mcp_servers.{}.env]\n{}\n", toml_srv, lines.join("\n"))
                    };
                    codex_toml_blocks.push(format!(
                        "[mcp_servers.{}]\nurl = \"{}\"\n{}",
                        toml_srv,
                        escape_json_str(&url_str),
                        env_toml_block
                    ));
                } else {
                    let args_json = entry
                        .mcp_args
                        .iter()
                        .map(|a| format!("\"{}\"", escape_json_str(a)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let env_json_block = if env_entries.is_empty() {
                        String::new()
                    } else {
                        let pairs: Vec<String> = env_entries
                            .iter()
                            .map(|(k, v)| {
                                format!(
                                    "        \"{}\": \"{}\"",
                                    escape_json_str(k),
                                    escape_json_str(v)
                                )
                            })
                            .collect();
                        format!(",\n      \"env\": {{\n{}\n      }}", pairs.join(",\n"))
                    };
                    mcp_servers_json.push(format!(
                        "    \"{}\": {{\n      \"command\": \"{}\",\n      \"args\": [{}]{}\n    }}",
                        escape_json_str(server_key),
                        escape_json_str(cmd),
                        args_json,
                        env_json_block
                    ));

                    let env_toml_block = if env_entries.is_empty() {
                        String::new()
                    } else {
                        let lines: Vec<String> = env_entries
                            .iter()
                            .map(|(k, v)| {
                                format!(
                                    "{} = \"{}\"",
                                    Self::toml_key(k),
                                    escape_json_str(v)
                                )
                            })
                            .collect();
                        format!("\n[mcp_servers.{}.env]\n{}\n", toml_srv, lines.join("\n"))
                    };
                    codex_toml_blocks.push(format!(
                        "[mcp_servers.{}]\ncommand = \"{}\"\nargs = [{}]\n{}",
                        toml_srv,
                        escape_json_str(cmd),
                        args_json,
                        env_toml_block
                    ));
                }
            }
        }

        let mcp_json = if mcp_servers_json.is_empty() {
            "{\n  \"mcpServers\": {}\n}\n".to_string()
        } else {
            format!(
                "{{\n  \"mcpServers\": {{\n{}\n  }}\n}}\n",
                mcp_servers_json.join(",\n")
            )
        };

        let codex_toml = codex_toml_blocks.join("\n");
        (mcp_json, codex_toml)
    }

    /// Builds stdio `AcpMcpServerSpec` entries for Antigravity ACP sessions (`chiasma-mcp`, `cua-driver`, and custom stdio MCP servers).
    pub fn build_acp_mcp_servers(
        &self,
        cua_bin: &str,
        self_bin: &str,
        chiasma_env: &[(String, String)],
    ) -> Vec<crate::acp::AcpMcpServerSpec> {
        let mut servers = Vec::new();
        let chiasma_mcp_on = self.is_enabled("kanban_mcp")
            || self.is_enabled("github_workflow")
            || self.is_enabled("harness_verifier");
        if !self_bin.trim().is_empty() && chiasma_mcp_on {
            servers.push(crate::acp::AcpMcpServerSpec {
                name: "chiasma-mcp".to_string(),
                command: self_bin.to_string(),
                args: vec!["--mcp-stdio".to_string()],
                env: chiasma_env.to_vec(),
            });
        }
        let browser_on = self.is_enabled("browser_use");
        let computer_on = self.is_enabled("computer_use");
        if !cua_bin.trim().is_empty() && (browser_on || computer_on) {
            servers.push(crate::acp::AcpMcpServerSpec {
                name: "cua-driver".to_string(),
                command: cua_bin.to_string(),
                args: vec!["mcp".to_string()],
                env: vec![
                    ("CUA_DRIVER_PERMISSION_MODE".into(), "standard".into()),
                    (
                        "CUA_ENABLE_BROWSER_USE".into(),
                        if browser_on { "1" } else { "0" }.into(),
                    ),
                    (
                        "CUA_ENABLE_COMPUTER_USE".into(),
                        if computer_on { "1" } else { "0" }.into(),
                    ),
                ],
            });
        }
        for entry in &self.entries {
            if !entry.enabled || entry.id == "browser_use" || entry.id == "computer_use" {
                continue;
            }
            let (Some(server_key), Some(cmd)) = (&entry.mcp_server_key, &entry.mcp_command) else {
                continue;
            };
            if server_key == "cua-driver" || server_key == "chiasma-mcp" || cmd.is_empty() {
                continue;
            }
            let extra = self.mcp_extra.get(server_key);
            let has_remote_url = extra.and_then(|x| x.url.as_ref()).is_some()
                || cmd.starts_with("http://")
                || cmd.starts_with("https://");
            if has_remote_url {
                continue;
            }
            let env = extra
                .map(|x| x.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default();
            servers.push(crate::acp::AcpMcpServerSpec {
                name: server_key.clone(),
                command: cmd.clone(),
                args: entry.mcp_args.clone(),
                env,
            });
        }
        servers
    }

    /// Merges Chiasma's opted-in MCP servers into an existing `.mcp.json` without discarding repo-specific servers.
    pub fn build_merged_mcp_json(&self, existing_mcp_json: Option<&str>, cua_bin: &str) -> String {
        let (generated, _) = self.build_mcp_configs(cua_bin);
        let Some(existing_raw) = existing_mcp_json else {
            return generated;
        };
        let (Ok(mut existing_val), Ok(gen_val)) = (
            JsonValue::parse(existing_raw),
            JsonValue::parse(&generated),
        ) else {
            return generated;
        };
        let JsonValue::Object(ref mut root_map) = existing_val else {
            return generated;
        };
        let gen_servers = gen_val
            .get("mcpServers")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        let entry = root_map
            .entry("mcpServers".to_string())
            .or_insert_with(|| JsonValue::Object(std::collections::BTreeMap::new()));
        if let JsonValue::Object(ref mut srv_map) = entry {
            for (k, v) in gen_servers {
                srv_map.insert(k, v);
            }
        }
        existing_val.to_json_string()
    }

    /// Lists only the built-in MCP tool definitions whose parent capability is currently opted-in.
    pub fn list_enabled_mcp_tools(&self) -> Vec<McpToolDefinition> {
        let all = KanbanMcpServer::list_tools();
        all.into_iter()
            .filter(|t| match t.name.as_str() {
                "kanban_get_task"
                | "kanban_toggle_subtask"
                | "kanban_move_card"
                | "kanban_spawn_subagent"
                | "chiasma_plan_tasks"
                | "chiasma_update_task"
                | "chiasma_epic_read"
                | "chiasma_epic_upsert"
                | "chiasma_session_links_read"
                | "chiasma_session_link_add"
                | "chiasma_session_link_remove"
                | "chiasma_session_propose"
                | "chiasma_read_turn_context"
                | "chiasma_project_read"
                | "chiasma_project_knowledge_upsert"
                | "chiasma_context_brief"
                | "chiasma_worktree_status"
                | "chiasma_read_terminal_output" => self.is_enabled("kanban_mcp"),
                "gh_issue_sync" => self.is_enabled("github_workflow"),
                "harness_verify_worktree" => self.is_enabled("harness_verifier"),
                "skill_browser_use_navigate"
                | "skill_browser_use_act"
                | "chiasma_read_browser_console" => {
                    self.is_enabled("browser_use")
                }
                "skill_computer_use_inspect" | "skill_computer_use_act" => {
                    self.is_enabled("computer_use")
                }
                _ => true,
            })
            .collect()
    }
}

pub struct KanbanMcpServer;

impl KanbanMcpServer {
    /// Alias for `list_tools()`, returning all MCP tool definitions exposed by Chiasma.
    pub fn tool_definitions() -> Vec<McpToolDefinition> {
        Self::list_tools()
    }

    /// Lists all MCP tools exposed by Chiasma with explicit JSON input schemas.
    pub fn list_tools() -> Vec<McpToolDefinition> {
        vec![
            McpToolDefinition {
                name: "kanban_get_task".to_string(),
                description: "Get full specification, subtasks, git worktree branch, and handoff history for a Kanban card (card_id/session_id auto-resolves from env).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"card_id":{"type":"string"},"session_id":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "kanban_toggle_subtask".to_string(),
                description: "Mark a subtask checklist item on a Kanban card as completed or incomplete (card_id/session_id auto-resolves from env).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"card_id":{"type":"string"},"session_id":{"type":"string"},"subtask_id":{"type":"string"},"completed":{"type":"boolean"}},"required":["subtask_id"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "kanban_move_card".to_string(),
                description: "Move a Kanban card to a new column (backlog, todo, in_progress, in_review, done; card_id/session_id auto-resolves from env).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"card_id":{"type":"string"},"session_id":{"type":"string"},"target_column":{"type":"string"}},"required":["target_column"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "kanban_spawn_subagent".to_string(),
                description: "Spawn a subagent in its own Git worktree. Omitted settings use the workspace subagent selection, then provider defaults.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"prompt":{"type":"string"},"title":{"type":"string"},"agent":{"type":"string","enum":["claude_code","codex","antigravity"]},"model_id":{"type":"string","description":"Model ID for the selected provider"},"effort":{"type":"string","description":"Reasoning effort for the selected model"},"subagent_name":{"type":"string","description":"Optional workspace subagent profile"},"parent_session_id":{"type":"string"},"base_branch":{"type":"string"},"run_id":{"type":"string"},"subtask_id":{"type":"string"},"image_paths":{"type":"array","items":{"type":"string"},"description":"Absolute paths of attached images (listed under Attached Screenshots / Images in your prompt) the subagent needs"}},"required":["prompt"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_plan_tasks".to_string(),
                description: "Create structured tasks (same schema as Chiasma Orchestrator) for the current conversation. Do NOT call this for simple Q&A or trivial single-step edits. Set auto_execute=true to let Chiasma's orchestrator execute and review the subtasks after your turn.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"session_id":{"type":"string"},"trigger_log_id":{"type":"string"},"summary":{"type":"string"},"auto_execute":{"type":"boolean"},"subtasks":{"type":"array","items":{"type":"object","properties":{"title":{"type":"string"},"role":{"type":"string","enum":["researcher","implementer","verifier"]},"prompt":{"type":"string"},"after":{"type":"array","items":{"type":"integer"}},"writes":{"type":"array","items":{"type":"string"}},"reads":{"type":"array","items":{"type":"string"}},"shared_resources":{"type":"array","items":{"type":"string"}},"has_side_effects":{"type":"boolean"}},"required":["title","prompt"]}}},"required":["subtasks"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_update_task".to_string(),
                description: "Update a task status/summary or overall run status created by chiasma_plan_tasks.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"run_id":{"type":"string"},"session_id":{"type":"string"},"task_id":{"type":"string"},"status":{"type":"string","enum":["pending","running","completed","failed"]},"summary":{"type":"string"},"run_status":{"type":"string","enum":["complete","needs_input"]},"question":{"type":"string"},"follow_up_subtasks":{"type":"array","items":{"type":"object","properties":{"title":{"type":"string"},"role":{"type":"string","enum":["researcher","implementer","verifier"]},"prompt":{"type":"string"},"after":{"type":"array","items":{"type":"integer"}},"writes":{"type":"array","items":{"type":"string"}},"reads":{"type":"array","items":{"type":"string"}},"shared_resources":{"type":"array","items":{"type":"string"}},"has_side_effects":{"type":"boolean"}},"required":["title","prompt"]}}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_epic_read".to_string(),
                description: "Read shared Epic board entries (intent, contract, decision) since an optional revision (epic_id auto-resolves from session_id if omitted).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"epic_id":{"type":"string"},"session_id":{"type":"string"},"since_rev":{"type":"integer"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_epic_upsert".to_string(),
                description: "Upsert a shared Epic board entry by (slot, key) in place and increment the Epic board revision (epic_id auto-resolves from session_id if omitted).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"epic_id":{"type":"string"},"session_id":{"type":"string"},"slot":{"type":"string","enum":["intent","contract","decision"]},"key":{"type":"string"},"summary":{"type":"string"},"scope":{"type":"string"},"updated_by":{"type":"string"}},"required":["slot","key","summary"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_session_links_read".to_string(),
                description: "List the GitHub Issues and Pull Requests linked to the session you are running in (session_id auto-resolves from env). Returns number, url, state and linkSource for each.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"session_id":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_session_link_add".to_string(),
                description: "Link a GitHub Issue or Pull Request to the session you are running in. The Issue/PR is verified read-only with gh and its url, title and state are filled in; nothing is written to GitHub. To fix a wrong link, remove it and add the right one.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"session_id":{"type":"string"},"kind":{"type":"string","enum":["issue","pr"]},"number":{"type":"integer","minimum":1}},"required":["kind","number"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_session_link_remove".to_string(),
                description: "Remove a GitHub Issue or Pull Request link from the session you are running in. The removed number is not auto-linked again. Only the calling session's links can be changed.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"session_id":{"type":"string"},"kind":{"type":"string","enum":["issue","pr"]},"number":{"type":"integer","minimum":1}},"required":["kind","number"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_session_propose".to_string(),
                description: "Propose starting a separate session for work whose concern differs from the current one (another bug or improvement found along the way). The user sees a card and chooses to start a new session or do it here; nothing starts until the user clicks, so do not start that work yourself. The new session receives only `prompt` (no context from this session), so make it self-contained. Proposals from an Epic session start inside the same Epic and can read its shared board.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"session_id":{"type":"string"},"title":{"type":"string","description":"Short title for the new session"},"prompt":{"type":"string","description":"Self-contained first instruction for the new session"},"reason":{"type":"string","description":"Why this should be a separate session"},"issues":{"type":"array","items":{"type":"integer","minimum":1},"description":"GitHub Issue numbers to link to the new session"},"prs":{"type":"array","items":{"type":"integer","minimum":1},"description":"GitHub PR numbers to link to the new session"},"worktree_mode":{"type":"string","enum":["isolated_worktree","current_branch"],"description":"isolated_worktree (default) or current_branch"}},"required":["title","prompt","reason"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_read_turn_context".to_string(),
                description: "Read raw or detailed past turn context for a session when compact TurnDigests are insufficient (session_id auto-resolves from env).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"session_id":{"type":"string"},"seq_from":{"type":"integer"},"seq_to":{"type":"integer"},"limit":{"type":"integer"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_project_read".to_string(),
                description: "Read the active or specified Project's instructions, linked repositories, and Project Knowledge items (full content).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"project_id":{"type":"string"},"knowledge_key":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_project_knowledge_upsert".to_string(),
                description: "Upsert a Project Knowledge item (note, doc_path, decision, or url) by key into the active or specified Project.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"project_id":{"type":"string"},"key":{"type":"string"},"title":{"type":"string"},"kind":{"type":"string","enum":["note","doc_path","decision","url"]},"content":{"type":"string"},"source_epic_id":{"type":"string"}},"required":["key","content"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_emit_a2ui".to_string(),
                description: "Emit a declarative A2UI (Agent-to-UI) surface payload for Chiasma to render interactive cards, forms, tabs, and action buttons consistently across all providers and models.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"surface_id":{"type":"string"},"root":{"type":"string"},"components":{"type":"array","items":{"type":"object"}},"data_model":{"type":"object"}},"required":["root","components"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "gh_issue_sync".to_string(),
                description: "Synchronize GitHub Issues and Pull Requests status for the active repository via gh CLI.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{}}"#.to_string(),
            },
            McpToolDefinition {
                name: "gh_pr_create".to_string(),
                description: "Push the worktree branch and create a GitHub Pull Request via gh CLI.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"branch":{"type":"string"},"base_branch":{"type":"string"},"title":{"type":"string"},"body":{"type":"string"},"worktree_path":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "gh_pr_checks".to_string(),
                description: "Fetch GitHub Pull Request CI checks and status for the active repository via gh CLI.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"branch":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_context_brief".to_string(),
                description: "Get a compact orientation brief (resolved session/epic/project IDs, worktree branch/diff summary, L3 EpicSharedBoard entries, L4 turn seq, and fast/full verification scripts).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"session_id":{"type":"string"},"epic_id":{"type":"string"},"project_id":{"type":"string"},"worktree_path":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_worktree_status".to_string(),
                description: "Get structured Git worktree status (branch, base branch, additions/deletions, modified/staged/untracked file stats, and merge-conflict check).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"worktree_path":{"type":"string"},"branch":{"type":"string"},"session_id":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_read_terminal_output".to_string(),
                description: "Read recent ANSI-stripped output lines and exit status from Chiasma's live PTY terminal panes.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"pty_id":{"type":"string"},"worktree_path":{"type":"string"},"max_lines":{"type":"integer"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "chiasma_read_browser_console".to_string(),
                description: "Read captured console errors/warnings, uncaught exceptions, and failed network resources from Chiasma's in-app browser.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"limit":{"type":"integer"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "harness_verify_worktree".to_string(),
                description: "Run Harness² Scripts and Guardrails verification checks inside the target worktree (defaults to the calling session's worktree via CHIASMA_WORKTREE_PATH / CHIASMA_SESSION_ID; returns an error if unresolved instead of falling back to main), returning structured diagnostics.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"branch":{"type":"string","description":"Target branch name (optional; omit to verify the calling session's worktree)"},"worktree_path":{"type":"string","description":"Target worktree path (optional; auto-resolved from CHIASMA_WORKTREE_PATH / CHIASMA_SESSION_ID when omitted)"},"session_id":{"type":"string","description":"Calling session ID (optional; auto-resolved from CHIASMA_SESSION_ID)"},"scope":{"type":"string","enum":["fast","full"],"description":"'fast' for quick compile/typecheck during edits; 'full' (default) before completing work"},"shadow_review":{"type":"boolean"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "harness_record_lesson".to_string(),
                description: "Record an Experience Reflection lesson into the repository's Harness² profile.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"target_component":{"type":"string","enum":["scripts","guardrails","memory","tool_guidance","skills"]},"summary":{"type":"string"},"patch_rule":{"type":"string"},"trigger_source":{"type":"string"}},"required":["summary","patch_rule"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "skill_browser_use_navigate".to_string(),
                description: "Navigate Chiasma's isolated browser to a target URL and extract page title and interactive DOM summary.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"url":{"type":"string"}},"required":["url"]}"#.to_string(),
            },
            McpToolDefinition {
                name: "skill_browser_use_act".to_string(),
                description: "Execute DOM action (click, fill, scroll, or goal-driven UI verification) against the active browser page.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"action_type":{"type":"string"},"target":{"type":"string"},"value":{"type":"string"},"url":{"type":"string"},"goal":{"type":"string"}}}"#.to_string(),
            },
            McpToolDefinition {
                name: "skill_computer_use_inspect".to_string(),
                description: "Inspect live macOS desktop state, active windows, display geometry, and foreground processes.".to_string(),
                input_schema_json: r#"{"type":"object","properties":{}}"#.to_string(),
            },
            McpToolDefinition {
                name: "skill_computer_use_act".to_string(),
                description: "Execute a desktop action via cua-driver (click, type_text, shortcut, activate_app, agent_task, screenshot).".to_string(),
                input_schema_json: r#"{"type":"object","properties":{"action_type":{"type":"string"},"target":{"type":"string"},"value":{"type":"string"},"goal":{"type":"string"},"auto_verify_shot":{"type":"boolean","description":"Capture after an action. Defaults to the workspace setting."}}}"#.to_string(),
            },
        ]
    }

    /// Executes an MCP tool call against the live KanbanBoard state, checking opt-in status if a registry is provided.
    pub fn handle_tool_call_with_registry(
        board: &mut KanbanBoard,
        registry: Option<&AgentToolRegistry>,
        tool_name: &str,
        args: &JsonValue,
    ) -> String {
        if let Some(reg) = registry {
            let required_cap = match tool_name {
                "kanban_get_task"
                | "kanban_toggle_subtask"
                | "kanban_move_card"
                | "kanban_spawn_subagent"
                | "chiasma_plan_tasks"
                | "chiasma_update_task"
                | "chiasma_epic_read"
                | "chiasma_epic_upsert"
                | "chiasma_session_links_read"
                | "chiasma_session_link_add"
                | "chiasma_session_link_remove"
                | "chiasma_session_propose"
                | "chiasma_read_turn_context"
                | "chiasma_project_read"
                | "chiasma_project_knowledge_upsert"
                | "chiasma_context_brief"
                | "chiasma_worktree_status"
                | "chiasma_read_terminal_output" => Some("kanban_mcp"),
                "gh_issue_sync" | "gh_pr_create" | "gh_pr_checks" => Some("github_workflow"),
                "harness_verify_worktree" | "harness_record_lesson" => Some("harness_verifier"),
                "skill_browser_use_navigate"
                | "skill_browser_use_act"
                | "chiasma_read_browser_console" => Some("browser_use"),
                "skill_computer_use_inspect" | "skill_computer_use_act" => Some("computer_use"),
                _ => None,
            };
            if let Some(cap_id) = required_cap {
                if !reg.is_enabled(cap_id) {
                    return format!(
                        r#"{{"error":"capability '{}' is currently opted out (disabled) in Agent Tool Registry","tool":"{}"}}"#,
                        escape_json_str(cap_id),
                        escape_json_str(tool_name)
                    );
                }
            }
        }
        Self::handle_tool_call(board, tool_name, args)
    }

    /// Executes an MCP tool call against the live KanbanBoard state.
    pub fn handle_tool_call(board: &mut KanbanBoard, tool_name: &str, args: &JsonValue) -> String {
        match tool_name {
            "kanban_get_task" => {
                let target_id = args
                    .get("card_id")
                    .or_else(|| args.get("session_id"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(card_id) = target_id else {
                    return r#"{"error":"missing card_id"}"#.to_string();
                };
                match board
                    .cards
                    .iter()
                    .find(|c| c.id == card_id || c.sessions.iter().any(|s| s.id == card_id))
                {
                    Some(card) => {
                        let subtasks_json: Vec<String> = card
                            .subtasks
                            .iter()
                            .map(|s| {
                                format!(
                                    r#"{{"id":"{}","title":"{}","completed":{}}}"#,
                                    escape_json_str(&s.id),
                                    escape_json_str(&s.title),
                                    s.completed
                                )
                            })
                            .collect();
                        let branch = card
                            .worktree
                            .as_ref()
                            .map(|w| w.branch.as_str())
                            .unwrap_or("main");
                        format!(
                            r#"{{"status":"ok","card_id":"{}","column":"{}","title":"{}","description":"{}","worktree_branch":"{}","subtasks":[{}]}}"#,
                            escape_json_str(&card.id),
                            escape_json_str(card.column.as_slug()),
                            escape_json_str(&card.title),
                            escape_json_str(&card.description),
                            escape_json_str(branch),
                            subtasks_json.join(",")
                        )
                    }
                    None => format!(
                        r#"{{"error":"card '{}' not found"}}"#,
                        escape_json_str(card_id)
                    ),
                }
            }
            "kanban_toggle_subtask" => {
                let card_id = args
                    .get("card_id")
                    .or_else(|| args.get("session_id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let subtask_id = args
                    .get("subtask_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let completed = args
                    .get("completed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);

                if let Some(card) = board
                    .cards
                    .iter_mut()
                    .find(|c| c.id == card_id || c.sessions.iter().any(|s| s.id == card_id))
                {
                    if let Some(sub) = card.subtasks.iter_mut().find(|s| s.id == subtask_id) {
                        sub.completed = completed;
                        return format!(
                            r#"{{"status":"ok","subtask_id":"{}","completed":{}}}"#,
                            escape_json_str(&sub.id),
                            sub.completed
                        );
                    }
                }
                r#"{"error":"card or subtask not found"}"#.to_string()
            }
            "kanban_move_card" => {
                let card_id = args
                    .get("card_id")
                    .or_else(|| args.get("session_id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let target_slug = args
                    .get("target_column")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if let (Some(card), Some(col)) = (
                    board
                        .cards
                        .iter_mut()
                        .find(|c| c.id == card_id || c.sessions.iter().any(|s| s.id == card_id)),
                    ColumnId::from_slug(target_slug),
                ) {
                    card.column = col;
                    return format!(
                        r#"{{"status":"ok","card_id":"{}","new_column":"{}"}}"#,
                        escape_json_str(&card.id),
                        escape_json_str(card.column.as_slug())
                    );
                }
                r#"{"error":"invalid card_id or target_column"}"#.to_string()
            }
            "kanban_spawn_subagent"
            | "chiasma_plan_tasks"
            | "chiasma_update_task"
            | "chiasma_epic_read"
            | "chiasma_epic_upsert"
            | "chiasma_session_links_read"
            | "chiasma_session_link_add"
            | "chiasma_session_link_remove"
            | "chiasma_session_propose"
            | "chiasma_read_turn_context"
            | "chiasma_project_read"
            | "chiasma_project_knowledge_upsert"
            | "chiasma_context_brief"
            | "chiasma_worktree_status"
            | "chiasma_read_terminal_output"
            | "chiasma_read_browser_console" => {
                r#"{"error":"live_bridge_required","isError":true,"message":"Live Chiasma bridge is required for this stateful MCP tool"}"#.to_string()
            }
            "chiasma_emit_a2ui" => {
                let surface_id = args
                    .get("surface_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("surface-1");
                let root = args
                    .get("root")
                    .and_then(|v| v.as_str())
                    .unwrap_or("root");
                let components_json = args
                    .get("components")
                    .map(JsonValue::to_json_string)
                    .unwrap_or_else(|| "[]".to_string());
                let data_model_json = args
                    .get("data_model")
                    .map(JsonValue::to_json_string)
                    .unwrap_or_else(|| "{}".to_string());
                format!(
                    r#"{{"status":"ok","tool":"chiasma_emit_a2ui","surface":{{"surfaceId":"{}","root":"{}","components":{},"dataModel":{}}}}}"#,
                    escape_json_str(surface_id),
                    escape_json_str(root),
                    components_json,
                    data_model_json
                )
            }
            "gh_issue_sync" | "gh_pr_create" | "gh_pr_checks" => {
                let branch = args
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main");
                format!(
                    r#"{{"status":"ok","tool":"{}","branch":"{}","bridge_endpoint":"POST /api/github/sync"}}"#,
                    escape_json_str(tool_name),
                    escape_json_str(branch)
                )
            }
            "harness_verify_worktree" => {
                let worktree_path = args
                    .get("worktree_path")
                    .or_else(|| args.get("path"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let branch = args
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let session_id = args
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if worktree_path.is_none() && branch.is_none() && session_id.is_none() {
                    return r#"{"status":"error","isError":true,"error":"worktree target could not be resolved: pass worktree_path or branch, or invoke from a session with CHIASMA_WORKTREE_PATH / CHIASMA_SESSION_ID set","tool":"harness_verify_worktree"}"#.to_string();
                }
                format!(
                    r#"{{"status":"ok","tool":"harness_verify_worktree","branch":"{}","worktree_path":"{}","session_id":"{}","bridge_endpoint":"POST /api/harness/verify-worktree"}}"#,
                    escape_json_str(branch.unwrap_or("")),
                    escape_json_str(worktree_path.unwrap_or("")),
                    escape_json_str(session_id.unwrap_or(""))
                )
            }
            "harness_record_lesson" => {
                let branch = args
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main");
                format!(
                    r#"{{"status":"ok","tool":"{}","branch":"{}","bridge_endpoint":"POST /api/harness/verify-worktree"}}"#,
                    escape_json_str(tool_name),
                    escape_json_str(branch)
                )
            }
            "skill_browser_use_navigate" => {
                let url = args
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("http://127.0.0.1:43110");
                format!(
                    r#"{{"status":"ok","skill":"browser_use","action":"navigate","url":"{}","bridge_endpoint":"POST /api/browser/navigate"}}"#,
                    escape_json_str(url)
                )
            }
            "skill_browser_use_act" => {
                let url = args
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("http://127.0.0.1:43110");
                let goal = args
                    .get("goal")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Verify interactive DOM elements");
                format!(
                    r#"{{"status":"ok","skill":"browser_use","action":"act","url":"{}","goal":"{}","bridge_endpoint":"POST /api/browser/action"}}"#,
                    escape_json_str(url),
                    escape_json_str(goal)
                )
            }
            "skill_computer_use_inspect" => {
                r#"{"status":"ok","skill":"computer_use","action":"inspect","bridge_endpoint":"POST /api/computer/state"}"#.to_string()
            }
            "skill_computer_use_act" => {
                let goal = args
                    .get("goal")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Inspect active desktop window");
                format!(
                    r#"{{"status":"ok","skill":"computer_use","action":"act","goal":"{}","bridge_endpoint":"POST /api/computer/action"}}"#,
                    escape_json_str(goal)
                )
            }
            _ => format!(
                r#"{{"error":"unknown tool: {}"}}"#,
                escape_json_str(tool_name)
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create_demo_board;

    #[test]
    fn discovers_workspace_subagent_and_handles_spawn_tool() {
        let repo_root = env!("CARGO_MANIFEST_DIR")
            .trim_end_matches("/crates/agent-kanban-core")
            .to_string();
        let reg = AgentToolRegistry::default_with_discovery(&repo_root, "cua-driver");
        let subagents: Vec<&AgentCapabilityEntry> = reg
            .entries
            .iter()
            .filter(|e| e.category == "subagent")
            .collect();
        assert!(
            subagents.iter().any(|e| e.name == "worktree-reviewer"),
            "Expected worktree-reviewer subagent from .claude/agents/worktree-reviewer.md"
        );

        let manifest = reg.build_prompt_manifest("cua-driver");
        assert!(manifest.contains("worktree-reviewer"));
        assert!(manifest.contains("[Subagent Orchestration]"));

        let chiasma_only = reg.build_chiasma_only_manifest("cua-driver");
        assert!(!chiasma_only.contains("worktree-reviewer"));
        assert!(chiasma_only.contains("[Chiasma Outer Workflow Tools"));
        assert!(chiasma_only.contains("[Subagent Orchestration]"));

        let mut board = create_demo_board(&repo_root);
        let args = JsonValue::parse(
            r#"{"prompt":"Audit worktree diff","agent":"codex","subagent_name":"worktree-reviewer","card_id":"subagent-test-1"}"#,
        )
        .unwrap();
        let res = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "kanban_spawn_subagent",
            &args,
        );
        assert!(res.contains(r#""error":"live_bridge_required""#));
        assert!(res.contains(r#""isError":true"#));
    }

    #[test]
    fn exposes_and_gates_chiasma_task_tools() {
        let repo_root = env!("CARGO_MANIFEST_DIR")
            .trim_end_matches("/crates/agent-kanban-core")
            .to_string();
        let mut reg = AgentToolRegistry::default_with_discovery(&repo_root, "cua-driver");
        let enabled_names: Vec<String> = reg
            .list_enabled_mcp_tools()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert!(enabled_names.iter().any(|n| n == "chiasma_plan_tasks"));
        assert!(enabled_names.iter().any(|n| n == "chiasma_update_task"));

        let mut board = create_demo_board(&repo_root);
        let plan_args = JsonValue::parse(
            r#"{"summary":"Implement feature","subtasks":[{"title":"Step 1","role":"implementer","prompt":"Edit code"}]}"#,
        )
        .unwrap();
        let res = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_plan_tasks",
            &plan_args,
        );
        assert!(res.contains(r#""error":"live_bridge_required""#));
        assert!(res.contains(r#""isError":true"#));

        assert!(reg.set_enabled("kanban_mcp", false));
        let disabled_names: Vec<String> = reg
            .list_enabled_mcp_tools()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert!(!disabled_names.iter().any(|n| n == "chiasma_plan_tasks"));
        let blocked = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_update_task",
            &JsonValue::parse(r#"{"task_id":"subtask-1","status":"completed"}"#).unwrap(),
        );
        assert!(blocked.contains("opted out"));
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn exposes_and_gates_context_spine_mcp_tools() {
        let repo_root = env!("CARGO_MANIFEST_DIR")
            .trim_end_matches("/crates/agent-kanban-core")
            .to_string();
        let mut reg = AgentToolRegistry::default_with_discovery(&repo_root, "cua-driver");
        let defs = KanbanMcpServer::tool_definitions();
        assert_eq!(defs.len(), 29, "KanbanMcpServer::list_tools() must expose all 29 tools");
        for name in [
            "chiasma_epic_read",
            "chiasma_epic_upsert",
            "chiasma_session_links_read",
            "chiasma_session_link_add",
            "chiasma_session_link_remove",
            "chiasma_session_propose",
            "chiasma_read_turn_context",
            "chiasma_project_read",
            "chiasma_project_knowledge_upsert",
            "chiasma_emit_a2ui",
            "gh_pr_create",
            "gh_pr_checks",
            "harness_record_lesson",
        ] {
            assert!(
                defs.iter().any(|d| d.name == name),
                "missing tool definition: {}",
                name
            );
        }

        let mut board = create_demo_board(&repo_root);
        let read_res = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_epic_read",
            &JsonValue::parse(r#"{"epic_id":"epic-worktree-core","since_rev":0}"#).unwrap(),
        );
        assert!(read_res.contains(r#""error":"live_bridge_required""#));
        assert!(read_res.contains(r#""isError":true"#));

        let upsert_res = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_epic_upsert",
            &JsonValue::parse(
                r#"{"epic_id":"epic-worktree-core","slot":"decision","key":"spine","summary":"use delta"}"#,
            )
            .unwrap(),
        );
        assert!(upsert_res.contains(r#""error":"live_bridge_required""#));
        assert!(upsert_res.contains(r#""isError":true"#));

        let turn_res = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_read_turn_context",
            &JsonValue::parse(r#"{"session_id":"sess-1","seq_from":1,"seq_to":3}"#).unwrap(),
        );
        assert!(turn_res.contains(r#""error":"live_bridge_required""#));
        assert!(turn_res.contains(r#""isError":true"#));

        let proj_read_res = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_project_read",
            &JsonValue::parse(r#"{"project_id":"proj-1"}"#).unwrap(),
        );
        assert!(proj_read_res.contains(r#""error":"live_bridge_required""#));
        assert!(proj_read_res.contains(r#""isError":true"#));

        let proj_upsert_res = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_project_knowledge_upsert",
            &JsonValue::parse(r#"{"key":"arch","content":"Use L2 static prefix"}"#).unwrap(),
        );
        assert!(proj_upsert_res.contains(r#""error":"live_bridge_required""#));
        assert!(proj_upsert_res.contains(r#""isError":true"#));

        assert!(reg.set_enabled("kanban_mcp", false));
        let blocked = KanbanMcpServer::handle_tool_call_with_registry(
            &mut board,
            Some(&reg),
            "chiasma_epic_read",
            &JsonValue::parse(r#"{"epic_id":"epic-worktree-core"}"#).unwrap(),
        );
        assert!(blocked.contains("opted out"));
    }

    #[test]
    fn test_acp_mcp_servers_and_kanban_session_fallback() {
        let mut reg = AgentToolRegistry::default_with_discovery(".", "/usr/local/bin/cua-driver");
        reg.upsert_custom_entry(AgentCapabilityEntry {
            id: "mcp:custom-stdio".to_string(),
            name: "Custom Stdio".to_string(),
            category: "mcp_server".to_string(),
            description: "custom".to_string(),
            enabled: true,
            default_enabled: true,
            source: "test".to_string(),
            tools: Vec::new(),
            mcp_server_key: Some("custom-stdio".to_string()),
            mcp_command: Some("/usr/bin/env".to_string()),
            mcp_args: vec!["node".to_string()],
            skill_path: None,
            settings_tab: None,
            removable: true,
        });
        let acp_servers = reg.build_acp_mcp_servers(
            "/usr/local/bin/cua-driver",
            "/usr/local/bin/chiasma",
            &[("CHIASMA_SESSION_ID".into(), "sess-42".into())],
        );
        assert!(acp_servers.iter().any(|s| s.name == "chiasma-mcp"));
        assert!(acp_servers.iter().any(|s| s.name == "cua-driver"));
        assert!(acp_servers.iter().any(|s| s.name == "custom-stdio"));

        reg.set_enabled("browser_use", false);
        reg.set_enabled("computer_use", false);
        let acp_no_cua = reg.build_acp_mcp_servers("/usr/local/bin/cua-driver", "/usr/local/bin/chiasma", &[]);
        assert!(!acp_no_cua.iter().any(|s| s.name == "cua-driver"));

        use crate::models::{
            AgentKind, AgentSession, ConvergenceState, Priority, SessionMode, SessionStatus,
            TaskCard,
        };
        let mut board = crate::create_empty_board(".");
        board.cards.push(TaskCard {
            id: "card-99".to_string(),
            epic_id: Some("epic-9".to_string()),
            title: "Task 99".to_string(),
            description: "Desc".to_string(),
            column: ColumnId::InProgress,
            priority: Priority::Medium,
            labels: Vec::new(),
            subtasks: Vec::new(),
            worktree: None,
            external_issue: None,
            assigned_agent: AgentKind::Codex,
            review_agent: None,
            sessions: vec![AgentSession {
                id: "sess-linked-99".to_string(),
                card_id: "card-99".to_string(),
                role: "implementer".to_string(),
                agent: AgentKind::Codex,
                mode: SessionMode::StructuredStream,
                status: SessionStatus::Running,
                external_session_id: None,
                worktree_path: ".".to_string(),
                started_at: String::new(),
                events: Vec::new(),
            }],
            pulse_digest: None,
            convergence_state: ConvergenceState::RunningInWorktree,
            updated_at: String::new(),
        });
        let got = KanbanMcpServer::handle_tool_call(
            &mut board,
            "kanban_get_task",
            &JsonValue::parse(r#"{"session_id":"sess-linked-99"}"#).unwrap(),
        );
        assert!(got.contains(r#""card_id":"card-99""#), "{got}");
    }

    #[test]
    fn test_harness_verify_worktree_rejects_omitted_target_without_main_fallback() {
        let mut board = crate::create_empty_board(".");
        let missing = KanbanMcpServer::handle_tool_call(
            &mut board,
            "harness_verify_worktree",
            &JsonValue::parse(r#"{"scope":"fast"}"#).unwrap(),
        );
        assert!(missing.contains(r#""status":"error""#), "{missing}");
        assert!(missing.contains(r#""isError":true"#), "{missing}");
        assert!(!missing.contains(r#""branch":"main""#), "{missing}");

        let with_wt = KanbanMcpServer::handle_tool_call(
            &mut board,
            "harness_verify_worktree",
            &JsonValue::parse(r#"{"worktree_path":"/tmp/wt-feat","session_id":"sess-1"}"#).unwrap(),
        );
        assert!(with_wt.contains(r#""status":"ok""#), "{with_wt}");
        assert!(with_wt.contains(r#""worktree_path":"/tmp/wt-feat""#), "{with_wt}");
        assert!(with_wt.contains(r#""session_id":"sess-1""#), "{with_wt}");
    }

    #[test]
    fn test_build_chiasma_only_mcp_json_excludes_external_and_cua_servers() {
        let mut reg = AgentToolRegistry::default_with_discovery(".", "/usr/local/bin/cua");
        for ext in ["notion", "suno", "storiiva", "unreal"] {
            reg.entries.push(AgentCapabilityEntry {
                id: format!("mcp:{ext}"),
                name: ext.to_string(),
                category: "mcp_server".to_string(),
                description: format!("{ext} external MCP"),
                enabled: true,
                default_enabled: false,
                source: "user".to_string(),
                tools: Vec::new(),
                mcp_server_key: Some(ext.to_string()),
                mcp_command: Some("npx".to_string()),
                mcp_args: vec!["-y".to_string(), ext.to_string()],
                skill_path: None,
                settings_tab: None,
                removable: true,
            });
        }

        // Normal mode keeps user-enabled external MCPs + cua-driver + chiasma-mcp.
        let (full_json, _) = reg.build_mcp_configs("/usr/local/bin/cua");
        assert!(full_json.contains("\"chiasma-mcp\""));
        assert!(full_json.contains("\"cua-driver\""));
        for ext in ["notion", "suno", "storiiva", "unreal"] {
            assert!(full_json.contains(&format!("\"{ext}\"")), "{full_json}");
        }

        // Chiasma-only mode emits ONLY chiasma-mcp.
        let only_json = reg.build_chiasma_only_mcp_json();
        let parsed = JsonValue::parse(&only_json).expect("valid chiasma-only JSON");
        let servers = parsed
            .get("mcpServers")
            .and_then(JsonValue::as_object)
            .expect("mcpServers object");
        assert_eq!(servers.len(), 1);
        assert!(servers.contains_key("chiasma-mcp"));
    }
}


