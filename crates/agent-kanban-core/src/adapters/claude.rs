use crate::adapters::{AgentAdapter, AgentLaunchCommand, SessionLaunchOptions};
use crate::json::JsonValue;
use crate::models::{AgentKind, HarnessMode, SessionMode, StructuredSessionEvent};

const CLAUDE_DISPLAY_MODEL_ALIASES: &[(&str, &str)] = &[
    ("Opus 5.5", "claude-opus-5-5"),
    ("Sonnet 5.5", "claude-sonnet-5-5"),
    ("Fable 5.1", "claude-fable-5-1"),
    ("Fable", "claude-fable-5-1"),
    ("Haiku 5.5", "claude-haiku-5-5"),
    ("Opus 5", "claude-opus-5"),
    ("Opus 4.8", "claude-opus-4-8"),
    ("Opus 4.7", "claude-opus-4-7"),
    ("Sonnet 4.6", "claude-sonnet-4-6"),
    ("Haiku 4.5", "claude-haiku-4-5"),
];

const CLAUDE_STREAM_TUI_DISALLOWED_TOOLS: &str = "EnterPlanMode,ExitPlanMode,AskUserQuestion";

const CLAUDE_STREAM_READ_ONLY_ALLOWED_TOOLS: &str = "Read,Glob,Grep,LS,WebFetch,WebSearch,ToolSearch,Bash(git status:*),Bash(git diff:*),Bash(git log:*),Bash(git show:*),Bash(git branch:*),Bash(git rev-parse:*),Bash(rg:*),Bash(ls:*),Bash(pwd:*),Bash(wc:*),Bash(find:*),Bash(bun test:*),Bash(bun run check:*),Bash(bun run lint:*),Bash(bun run typecheck:*),Bash(npx tsc:*),Bash(cargo test:*),Bash(cargo check:*),Bash(cargo clippy:*),Bash(npm test:*),Bash(npm run lint:*),Bash(npm run typecheck:*),Bash(pnpm test:*),Bash(pnpm lint:*),Bash(pnpm typecheck:*),Bash(pytest:*),Bash(go test:*),mcp__chiasma-mcp__chiasma_context_brief,mcp__chiasma-mcp__kanban_get_task,mcp__chiasma-mcp__chiasma_epic_read,mcp__chiasma-mcp__chiasma_session_links_read,mcp__chiasma-mcp__chiasma_project_read,mcp__chiasma-mcp__chiasma_read_turn_context,mcp__chiasma-mcp__chiasma_worktree_status,mcp__chiasma-mcp__chiasma_read_terminal_output,mcp__chiasma-mcp__gh_pr_checks,mcp__chiasma-mcp__harness_verify_worktree,mcp__chiasma-mcp__chiasma_emit_a2ui,mcp__cua-driver__get_browser_state,mcp__cua-driver__chiasma_read_browser_console";

const CLAUDE_STREAM_READ_ONLY_DISALLOWED_TOOLS: &str = "Write,Edit,MultiEdit,NotebookEdit,EnterPlanMode,ExitPlanMode,AskUserQuestion,Task,Agent,mcp__chiasma-mcp__kanban_toggle_subtask,mcp__chiasma-mcp__kanban_move_card,mcp__chiasma-mcp__kanban_spawn_subagent,mcp__chiasma-mcp__chiasma_plan_tasks,mcp__chiasma-mcp__chiasma_update_task,mcp__chiasma-mcp__chiasma_epic_upsert,mcp__chiasma-mcp__chiasma_session_link_add,mcp__chiasma-mcp__chiasma_session_link_remove,mcp__chiasma-mcp__chiasma_project_knowledge_upsert,mcp__chiasma-mcp__gh_issue_sync,mcp__chiasma-mcp__gh_pr_create,mcp__chiasma-mcp__harness_record_lesson";

/// Claude Code `--effort` level for a catalog effort or its Japanese label; `None` leaves the flag out.
pub fn claude_cli_effort(effort: &str) -> Option<&'static str> {
    match effort.trim() {
        "minimal" | "low" | "低" => Some("low"),
        "medium" | "中" => Some("medium"),
        "high" | "高" => Some("high"),
        "xhigh" | "極高" => Some("xhigh"),
        "max" | "最大" | "ultra" => Some("max"),
        _ => None,
    }
}

fn resolve_claude_cli_model(model_label: &str) -> Option<&str> {
    if model_label.is_empty() || model_label == "default" {
        return None;
    }
    if model_label.starts_with("claude-")
        || matches!(model_label, "opus" | "sonnet" | "haiku")
    {
        return Some(model_label);
    }
    if matches!(model_label, "Opus" | "Sonnet" | "Haiku") {
        return Some(match model_label {
            "Opus" => "claude-opus-5-5",
            "Sonnet" => "claude-sonnet-5-5",
            _ => "claude-haiku-5-5",
        });
    }
    CLAUDE_DISPLAY_MODEL_ALIASES
        .iter()
        .find(|(alias, _)| model_label.contains(alias))
        .map(|(_, canonical)| *canonical)
        .or(Some(model_label))
}

/// Adapter for Anthropic Claude Code (`claude` CLI / Desktop engine).
/// Supports both `--output-format stream-json` for native GUI rendering and PTY terminal mode.
pub struct ClaudeCodeAdapter;

impl ClaudeCodeAdapter {
    fn resolve_chiasma_only_mcp_arg(
        chiasma_only_mcp: &std::path::Path,
        chiasma_mcp: &std::path::Path,
    ) -> String {
        if chiasma_only_mcp.exists() {
            return chiasma_only_mcp.to_string_lossy().to_string();
        }
        if let Ok(raw) = std::fs::read_to_string(chiasma_mcp) {
            if let Ok(parsed) = crate::json::JsonValue::parse(&raw) {
                if let Some(srv) = parsed.pointer("/mcpServers/chiasma-mcp") {
                    return format!(r#"{{"mcpServers":{{"chiasma-mcp":{}}}}}"#, srv.to_json_string());
                }
            }
        }
        r#"{"mcpServers":{}}"#.to_string()
    }

    fn apply_approval_and_tool_guards(
        args: &mut Vec<String>,
        mode: &SessionMode,
        approval_mode: Option<&str>,
    ) {
        if *mode == SessionMode::StructuredStream {
            match approval_mode {
                Some("plan_only" | "read_only") => {
                    args.push("--permission-mode".to_string());
                    args.push("dontAsk".to_string());
                    args.push("--allowedTools".to_string());
                    args.push(CLAUDE_STREAM_READ_ONLY_ALLOWED_TOOLS.to_string());
                    args.push("--disallowedTools".to_string());
                    args.push(CLAUDE_STREAM_READ_ONLY_DISALLOWED_TOOLS.to_string());
                }
                Some("auto_approve" | "full_auto" | "danger_full_access") => {
                    args.push("--permission-mode".to_string());
                    args.push("bypassPermissions".to_string());
                    args.push("--allow-dangerously-skip-permissions".to_string());
                    args.push("--disallowedTools".to_string());
                    args.push(CLAUDE_STREAM_TUI_DISALLOWED_TOOLS.to_string());
                }
                Some("auto_edit") => {
                    args.push("--permission-mode".to_string());
                    args.push("acceptEdits".to_string());
                    args.push("--disallowedTools".to_string());
                    args.push(CLAUDE_STREAM_TUI_DISALLOWED_TOOLS.to_string());
                }
                Some("ask_permission") => {
                    args.push("--permission-mode".to_string());
                    args.push("default".to_string());
                    args.push("--disallowedTools".to_string());
                    args.push(CLAUDE_STREAM_TUI_DISALLOWED_TOOLS.to_string());
                }
                _ => {
                    args.push("--disallowedTools".to_string());
                    args.push(CLAUDE_STREAM_TUI_DISALLOWED_TOOLS.to_string());
                }
            }
            return;
        }

        match approval_mode {
            Some("auto_approve" | "full_auto" | "danger_full_access") => {
                args.push("--permission-mode".to_string());
                args.push("bypassPermissions".to_string());
                args.push("--allow-dangerously-skip-permissions".to_string());
            }
            Some("plan_only" | "read_only") => {
                args.push("--permission-mode".to_string());
                args.push("plan".to_string());
            }
            Some("auto_edit") => {
                args.push("--permission-mode".to_string());
                args.push("acceptEdits".to_string());
            }
            Some("ask_permission") => {
                args.push("--permission-mode".to_string());
                args.push("default".to_string());
            }
            _ => {}
        }
    }

    pub fn apply_subagent_settings(args: &mut Vec<String>, spec: &str) {
        let model = spec.split_once('@').map_or(spec, |(model, _)| model).trim();
        if !model.is_empty() && model != "default" {
            let settings = format!(
                r#"{{"env":{{"CLAUDE_CODE_SUBAGENT_MODEL":"{}"}}}}"#,
                crate::json::escape_json_str(model)
            );
            let position = args
                .iter()
                .position(|arg| arg == "--")
                .unwrap_or(args.len());
            args.splice(position..position, ["--settings".into(), settings]);
        }
    }

    /// Builds a `claude` CLI launch command with explicit model variant, reasoning effort (`--effort`), and permission/approval mode flags.
    pub fn build_launch_command_with_options(
        &self,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
    ) -> AgentLaunchCommand {
        self.build_launch_command_with_images(
            worktree_path,
            prompt,
            resume_session_id,
            mode,
            model_variant,
            approval_mode,
            &[],
        )
    }

    /// Builds a `claude` CLI launch command granting Read access (`--add-dir`) to attached image directories.
    pub fn build_launch_command_with_images(
        &self,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        image_paths: &[String],
    ) -> AgentLaunchCommand {
        self.build_launch_command_with_launch_options(
            worktree_path,
            prompt,
            mode,
            &SessionLaunchOptions {
                resume_session_id,
                model_variant,
                approval_mode,
                image_paths,
                harness_mode: HarnessMode::Coexist,
                append_system_prompt: None,
                subagent_model: None,
                chiasma_mcp_only: false,
            },
        )
    }

    /// Builds a `claude` CLI launch command honoring `HarnessMode` (`NativeFirst` / `Coexist` / `Strict`)
    /// and cleanly routing Chiasma outer context through `--append-system-prompt` on the initial turn only.
    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn build_launch_command_with_launch_options(
        &self,
        worktree_path: &str,
        prompt: &str,
        mode: SessionMode,
        opts: &SessionLaunchOptions,
    ) -> AgentLaunchCommand {
        let mut args = Vec::new();
        let resume_session_id = opts
            .resume_session_id
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let model_variant = opts.model_variant;
        let approval_mode = opts.approval_mode;
        let image_paths = opts.image_paths;

        match mode {
            SessionMode::StructuredStream => {
                args.push("-p".to_string());
                args.push("--output-format".to_string());
                args.push("stream-json".to_string());
                args.push("--verbose".to_string());
                if let Some(session_id) = resume_session_id {
                    args.push("--resume".to_string());
                    args.push(session_id.to_string());
                }
            }
            SessionMode::PtyTerminal | SessionMode::WorktreeMcpBridge => {
                if let Some(session_id) = resume_session_id {
                    args.push("--resume".to_string());
                    args.push(session_id.to_string());
                }
            }
        }

        if let Some(raw_spec) = model_variant {
            let (model_label, effort_opt) = match raw_spec.split_once('@') {
                Some((m, eff)) => (m.trim(), Some(eff.trim())),
                None => (raw_spec.trim(), None),
            };
            let cli_model = resolve_claude_cli_model(model_label);
            if let Some(m) = cli_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if let Some(eff) = effort_opt {
                if let Some(e) = claude_cli_effort(eff) {
                    args.push("--effort".to_string());
                    args.push(e.to_string());
                }
            }
        }

        if let Some((repo_root, _)) = worktree_path.split_once("/.worktrees/") {
            let git_dir = format!("{}/.git", repo_root);
            if std::path::Path::new(&git_dir).exists() {
                args.push("--add-dir".to_string());
                args.push(git_dir);
            }
        }

        let mut added_dirs: Vec<String> = Vec::new();
        for img in image_paths {
            if let Some(parent) = std::path::Path::new(img.trim()).parent() {
                let p_str = parent.to_string_lossy().to_string();
                if !p_str.is_empty() && parent.exists() && !added_dirs.contains(&p_str) {
                    args.push("--add-dir".to_string());
                    args.push(p_str.clone());
                    added_dirs.push(p_str);
                }
            }
        }

        let chiasma_only_mcp =
            std::path::Path::new(worktree_path).join(".chiasma/chiasma-only-mcp.json");
        let chiasma_mcp = std::path::Path::new(worktree_path).join(".chiasma/mcp.json");
        let worktree_mcp = std::path::Path::new(worktree_path).join(".mcp.json");
        match opts.harness_mode {
            HarnessMode::NativeFirst | HarnessMode::Coexist if opts.chiasma_mcp_only => {
                args.push("--strict-mcp-config".to_string());
                args.push("--mcp-config".to_string());
                args.push(Self::resolve_chiasma_only_mcp_arg(
                    &chiasma_only_mcp,
                    &chiasma_mcp,
                ));
            }
            HarnessMode::NativeFirst => {
                // Leave user/project hooks, skills, plugins, and OAuth plan intact; still wire Chiasma MCP if present.
                if chiasma_mcp.exists() {
                    args.push("--mcp-config".to_string());
                    args.push(chiasma_mcp.to_string_lossy().to_string());
                }
            }
            HarnessMode::Coexist => {
                if chiasma_mcp.exists() {
                    args.push("--mcp-config".to_string());
                    args.push(chiasma_mcp.to_string_lossy().to_string());
                } else if worktree_mcp.exists() {
                    args.push("--mcp-config".to_string());
                    args.push(worktree_mcp.to_string_lossy().to_string());
                }
            }
            HarnessMode::Strict => {
                // Never pass `--bare` because `--bare` disables OAuth/keychain subscription auth.
                args.push("--setting-sources".to_string());
                args.push("project".to_string());
                args.push("--disable-slash-commands".to_string());
                if opts.chiasma_mcp_only {
                    args.push("--strict-mcp-config".to_string());
                    args.push("--mcp-config".to_string());
                    args.push(Self::resolve_chiasma_only_mcp_arg(
                        &chiasma_only_mcp,
                        &chiasma_mcp,
                    ));
                } else if chiasma_mcp.exists() {
                    args.push("--strict-mcp-config".to_string());
                    args.push("--mcp-config".to_string());
                    args.push(chiasma_mcp.to_string_lossy().to_string());
                } else if worktree_mcp.exists() {
                    args.push("--strict-mcp-config".to_string());
                    args.push("--mcp-config".to_string());
                    args.push(worktree_mcp.to_string_lossy().to_string());
                }
            }
        }

        if let Some(spec) = opts.subagent_model {
            Self::apply_subagent_settings(&mut args, spec);
        }

        if mode == SessionMode::StructuredStream && resume_session_id.is_none() {
            if let Some(sys_ctx) = opts
                .append_system_prompt
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                args.push("--append-system-prompt".to_string());
                args.push(sys_ctx.to_string());
            }
        }

        Self::apply_approval_and_tool_guards(&mut args, &mode, approval_mode);

        if !prompt.is_empty() {
            args.push("--".to_string());
            args.push(prompt.to_string());
        }

        AgentLaunchCommand {
            program: "claude".to_string(),
            args,
            cwd: worktree_path.to_string(),
            mode,
        }
    }
}

impl AgentAdapter for ClaudeCodeAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::ClaudeCode
    }

    fn parse_usage(&self, line: &str) -> Option<crate::metrics::UsageUpdate> {
        crate::adapters::usage::parse_claude_usage(line)
    }

    fn build_launch_command(
        &self,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
    ) -> AgentLaunchCommand {
        self.build_launch_command_with_options(
            worktree_path,
            prompt,
            resume_session_id,
            mode,
            None,
            None,
        )
    }

    fn parse_stream_line(&self, line: &str) -> Option<StructuredSessionEvent> {
        self.parse_stream_events(line).into_iter().next()
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    fn parse_stream_events(&self, line: &str) -> Vec<StructuredSessionEvent> {
        let Ok(val) = JsonValue::parse(line.trim()) else {
            return Vec::new();
        };
        let Some(event_type) = val.get("type").and_then(|v| v.as_str()) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        match event_type {
            "system" => {
                let field = |key| val.get(key).and_then(JsonValue::as_str).unwrap_or("");
                let subtype = field("subtype");
                if matches!(subtype, "task_started" | "task_progress" | "task_notification") {
                    let summary = field("summary");
                    return vec![StructuredSessionEvent::SubagentUpdate {
                        id: field("task_id").into(),
                        call_id: field("tool_use_id").into(),
                        status: if subtype == "task_notification" { field("status") } else { "" }.into(),
                        prompt: String::new(),
                        result: if subtype == "task_notification" { summary } else { "" }.into(),
                        log: (subtype == "task_progress" && !summary.is_empty()).then(|| {
                            Box::new(StructuredSessionEvent::AgentMessage { text: summary.into() })
                        }),
                    }];
                }
                let session_id = val
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !session_id.is_empty() {
                    let model = val
                        .get("model")
                        .and_then(|v| v.as_str())
                        .unwrap_or("claude-sonnet-4-5")
                        .to_string();
                    let cwd = val
                        .get("cwd")
                        .and_then(|v| v.as_str())
                        .unwrap_or(".")
                        .to_string();
                    out.push(StructuredSessionEvent::SystemInit {
                        session_id,
                        model,
                        cwd,
                    });
                }
            }
            "assistant" => {
                if let Some(content) = val.pointer("/message/content").and_then(|v| v.as_array()) {
                    for item in content {
                        match item.get("type").and_then(|t| t.as_str()) {
                            Some("thinking") => {
                                if let Some(t) = item.get("thinking").and_then(|v| v.as_str()) {
                                    if !t.trim().is_empty() {
                                        out.push(StructuredSessionEvent::Thinking {
                                            text: t.to_string(),
                                        });
                                    }
                                }
                            }
                            Some("text") => {
                                if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                                    if !text.trim().is_empty() {
                                        out.push(StructuredSessionEvent::AgentMessage {
                                            text: text.to_string(),
                                        });
                                    }
                                }
                            }
                            Some("tool_use") => {
                                let id = item
                                    .get("id")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("tool-1")
                                    .to_string();
                                let raw_tool_name = item
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Tool");
                                let (tool_name, input_summary) = if matches!(
                                    raw_tool_name,
                                    "Task" | "Agent" | "dispatch_agent"
                                ) {
                                    let subagent_type = item
                                        .get("input")
                                        .and_then(|inp| {
                                            inp.get("subagent_type")
                                                .or_else(|| inp.get("agent"))
                                                .or_else(|| inp.get("name"))
                                                .and_then(|v| v.as_str())
                                        })
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or("general-purpose");
                                    let desc = item
                                        .get("input")
                                        .and_then(|inp| {
                                            inp.get("description")
                                                .or_else(|| inp.get("prompt"))
                                                .and_then(|v| v.as_str())
                                        })
                                        .filter(|s| !s.is_empty());
                                    let summary = if let Some(d) = desc {
                                        d.to_string()
                                    } else {
                                        item.get("input")
                                            .map(|v| v.to_json_string())
                                            .unwrap_or_default()
                                    };
                                    (format!("Subagent:{}", subagent_type), summary)
                                } else {
                                    (
                                        raw_tool_name.to_string(),
                                        item.get("input")
                                            .map(|v| v.to_json_string())
                                            .unwrap_or_default(),
                                    )
                                };
                                out.push(StructuredSessionEvent::ToolCall {
                                    id,
                                    tool_name,
                                    input_summary: crate::truncate_utf8_bytes(&input_summary, 400)
                                        .to_string(),
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
            "user" => {
                if let Some(content) = val.pointer("/message/content").and_then(|v| v.as_array()) {
                    for item in content {
                        if item.get("type").and_then(|t| t.as_str()) == Some("tool_result") {
                            let tool_use_id = item
                                .get("tool_use_id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("tool-1")
                                .to_string();
                            let is_error = item
                                .get("is_error")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            let output = if let Some(s) = item.get("content").and_then(|v| v.as_str()) {
                                s.to_string()
                            } else if let Some(arr) = item.get("content").and_then(|v| v.as_array()) {
                                arr.iter()
                                    .filter_map(|c| c.get("text").and_then(|t| t.as_str()))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            } else {
                                String::new()
                            };
                            out.push(StructuredSessionEvent::ToolResult {
                                tool_use_id,
                                output: crate::truncate_utf8_bytes(&output, 16384).to_string(),
                                is_error,
                            });
                        }
                    }
                }
            }
            "result" => {
                let is_error = val
                    .get("is_error")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    || val
                        .get("subtype")
                        .and_then(|v| v.as_str())
                        .map(|s| s.contains("error"))
                        .unwrap_or(false);
                if is_error {
                    let err_msg = val
                        .get("result")
                        .or_else(|| val.get("error"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Claude Code execution returned an error")
                        .to_string();
                    out.push(StructuredSessionEvent::TurnFailed { error: err_msg });
                } else {
                    let duration_ms = val
                        .get("duration_ms")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let cost_usd_micros = val
                        .get("total_cost_usd")
                        .and_then(|v| v.as_f64())
                        .map(|c| (c * 1_000_000.0) as u64);
                    out.push(StructuredSessionEvent::TurnCompleted {
                        duration_ms,
                        cost_usd_micros,
                    });
                }
            }
            _ => {}
        }
        if let Some(parent) = val.get("parent_tool_use_id").and_then(JsonValue::as_str) {
            let agent_id = val.get("agent_id").and_then(JsonValue::as_str).unwrap_or("");
            return out.into_iter().map(|event| StructuredSessionEvent::SubagentUpdate {
                id: agent_id.into(), call_id: parent.into(), status: String::new(),
                prompt: String::new(), result: String::new(), log: Some(Box::new(event)),
            }).collect();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_claude_stream_json_parsing() {
        let adapter = ClaudeCodeAdapter;
        let line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"I have updated the PKCE verifier logic."}]}}"#;
        let evt = adapter.parse_stream_line(line).expect("should parse assistant message");
        assert_eq!(
            evt,
            StructuredSessionEvent::AgentMessage {
                text: "I have updated the PKCE verifier logic.".to_string()
            }
        );

        let subagent_line = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_sub_1","name":"Task","input":{"subagent_type":"security-reviewer","description":"Audit OAuth PKCE flow","prompt":"Check CSRF state handling"}}]}}"#;
        let sub_evt = adapter
            .parse_stream_line(subagent_line)
            .expect("should parse Claude Task subagent call");
        let nested = r#"{"type":"assistant","parent_tool_use_id":"toolu_sub_1","message":{"content":[{"type":"tool_use","id":"child-tool","name":"Bash","input":{"command":"pwd"}}]}}"#;
        assert!(matches!(adapter.parse_stream_line(nested),
            Some(StructuredSessionEvent::SubagentUpdate { call_id, log: Some(log), .. })
                if call_id == "toolu_sub_1" && matches!(log.as_ref(), StructuredSessionEvent::ToolCall { id, .. } if id == "child-tool")
        ));
        assert_eq!(
            sub_evt,
            StructuredSessionEvent::ToolCall {
                id: "toolu_sub_1".to_string(),
                tool_name: "Subagent:security-reviewer".to_string(),
                input_summary: "Audit OAuth PKCE flow".to_string(),
            }
        );

        // Multi-block assistant message must emit all blocks (thinking + text + tool_use)
        let multi = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Inspecting files"},{"type":"text","text":"Checking tests"},{"type":"tool_use","id":"toolu_2","name":"Bash","input":{"command":"cargo test"}}]}}"#;
        let evts = adapter.parse_stream_events(multi);
        assert_eq!(evts.len(), 3);
        assert!(matches!(evts[0], StructuredSessionEvent::Thinking { .. }));
        assert!(matches!(evts[1], StructuredSessionEvent::AgentMessage { .. }));
        assert!(matches!(evts[2], StructuredSessionEvent::ToolCall { .. }));

        // Error result must map to TurnFailed
        let err_line = r#"{"type":"result","is_error":true,"result":"API rate limit exceeded"}"#;
        let err_evts = adapter.parse_stream_events(err_line);
        assert_eq!(
            err_evts,
            vec![StructuredSessionEvent::TurnFailed {
                error: "API rate limit exceeded".to_string()
            }]
        );

        // ask_permission must not auto-allow Bash
        let cmd = adapter.build_launch_command_with_options(
            "/tmp/wt",
            "- leading dash prompt",
            None,
            SessionMode::StructuredStream,
            None,
            Some("ask_permission"),
        );
        assert!(!cmd.args.contains(&"--allowedTools".to_string()));
        let len = cmd.args.len();
        assert_eq!(cmd.args[len - 2], "--");
        assert_eq!(cmd.args[len - 1], "- leading dash prompt");

        // HarnessMode isolation & `--append-system-prompt` first-turn-only verification
        let tmp_wt = std::env::temp_dir().join("chiasma-claude-mode-test");
        std::fs::create_dir_all(tmp_wt.join(".chiasma")).unwrap();
        std::fs::write(tmp_wt.join(".chiasma/mcp.json"), "{}").unwrap();
        let wt_str = tmp_wt.to_string_lossy().to_string();

        let native_turn1 = adapter.build_launch_command_with_launch_options(
            &wt_str,
            "Fix bug",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: Some("Outer context"),
                ..Default::default()
            },
        );
        assert!(native_turn1.args.contains(&"--mcp-config".to_string()));
        assert!(!native_turn1
            .args
            .contains(&"--strict-mcp-config".to_string()));
        assert!(!native_turn1.args.contains(&"--bare".to_string()));
        assert!(!native_turn1.args.contains(&"--setting-sources".to_string()));
        assert!(native_turn1
            .args
            .contains(&"--append-system-prompt".to_string()));
        assert_eq!(native_turn1.args.last().unwrap(), "Fix bug");

        let native_resume = adapter.build_launch_command_with_launch_options(
            &wt_str,
            "Continue",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                resume_session_id: Some("sess-123"),
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: Some("Outer context"),
                ..Default::default()
            },
        );
        assert!(!native_resume
            .args
            .contains(&"--append-system-prompt".to_string()));
        assert!(native_resume.args.contains(&"--resume".to_string()));

        let coexist_cmd = adapter.build_launch_command_with_launch_options(
            &wt_str,
            "Run",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                harness_mode: HarnessMode::Coexist,
                ..Default::default()
            },
        );
        assert!(coexist_cmd.args.contains(&"--mcp-config".to_string()));
        assert!(!coexist_cmd.args.contains(&"--strict-mcp-config".to_string()));

        let strict_cmd = adapter.build_launch_command_with_launch_options(
            &wt_str,
            "Run strictly",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                harness_mode: HarnessMode::Strict,
                ..Default::default()
            },
        );
        assert!(!strict_cmd.args.contains(&"--bare".to_string()));
        assert!(strict_cmd.args.contains(&"--setting-sources".to_string()));
        assert!(strict_cmd.args.contains(&"project".to_string()));
        assert!(strict_cmd.args.contains(&"--disable-slash-commands".to_string()));
        assert!(strict_cmd.args.contains(&"--strict-mcp-config".to_string()));
        assert!(strict_cmd.args.contains(&"--mcp-config".to_string()));

        let agents_cmd = adapter.build_launch_command_with_launch_options(
            &wt_str,
            "Orchestrate",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                subagent_model: Some("claude-haiku-5-5@low"),
                ..Default::default()
            },
        );
        let settings = agents_cmd
            .args
            .windows(2)
            .find(|args| args[0] == "--settings")
            .unwrap();
        let settings = JsonValue::parse(&settings[1]).unwrap();
        assert_eq!(
            settings
                .pointer("/env/CLAUDE_CODE_SUBAGENT_MODEL")
                .and_then(JsonValue::as_str),
            Some("claude-haiku-5-5")
        );
        assert!(!agents_cmd.args.iter().any(|arg| arg == "--effort"));

        let task_notif = adapter.parse_stream_events(
            r#"{"type":"system","subtype":"task_notification","task_id":"t-1","tool_use_id":"toolu_123","status":"completed","summary":"done"}"#,
        );
        assert_eq!(
            task_notif,
            vec![StructuredSessionEvent::SubagentUpdate {
                id: "t-1".into(),
                call_id: "toolu_123".into(),
                status: "completed".into(),
                prompt: String::new(),
                result: "done".into(),
                log: None,
            }]
        );

        let _ = std::fs::remove_dir_all(&tmp_wt);
    }

    #[test]
    fn test_claude_effort_reaches_cli_including_xhigh() {
        let adapter = ClaudeCodeAdapter;
        let effort_flag = |spec: &str| {
            adapter
                .build_launch_command_with_options(
                    "/tmp/wt",
                    "Work",
                    None,
                    SessionMode::StructuredStream,
                    Some(spec),
                    Some("auto_approve"),
                )
                .args
                .windows(2)
                .find(|pair| pair[0] == "--effort")
                .map(|pair| pair[1].clone())
        };
        assert_eq!(effort_flag("claude-opus-5-5@xhigh").as_deref(), Some("xhigh"));
        assert_eq!(effort_flag("claude-opus-5-5@極高").as_deref(), Some("xhigh"));
        assert_eq!(effort_flag("claude-opus-5-5@ultra").as_deref(), Some("max"));
        assert_eq!(effort_flag("claude-opus-5-5@minimal").as_deref(), Some("low"));
        assert_eq!(effort_flag("claude-opus-5-5@persistent"), None);
    }

    #[test]
    fn test_claude_structured_stream_avoids_interactive_plan_mode_trap() {
        let adapter = ClaudeCodeAdapter;

        let stream_plan = adapter.build_launch_command_with_options(
            "/tmp/wt",
            "Plan work",
            None,
            SessionMode::StructuredStream,
            None,
            Some("plan_only"),
        );
        assert!(!stream_plan.args.contains(&"plan".to_string()));
        assert!(stream_plan
            .args
            .windows(2)
            .any(|pair| pair == ["--permission-mode", "dontAsk"]));
        let allowed = stream_plan
            .args
            .windows(2)
            .find(|pair| pair[0] == "--allowedTools")
            .map(|pair| pair[1].as_str())
            .expect("plan_only stream should pass --allowedTools");
        assert!(allowed.contains("mcp__chiasma-mcp__chiasma_context_brief"));
        assert!(allowed.contains("Bash(bun test:*)"));
        assert!(allowed.contains("Bash(cargo test:*)"));
        assert!(allowed.contains("Bash(npx tsc:*)"));
        let disallowed = stream_plan
            .args
            .windows(2)
            .find(|pair| pair[0] == "--disallowedTools")
            .map(|pair| pair[1].as_str())
            .expect("plan_only stream should pass --disallowedTools");
        assert!(disallowed.contains("ExitPlanMode"));
        assert!(disallowed.contains("Write"));
        assert!(disallowed.contains("mcp__chiasma-mcp__chiasma_plan_tasks"));
        let pty_plan = adapter.build_launch_command_with_options(
            "/tmp/wt",
            "Interactive plan",
            None,
            SessionMode::PtyTerminal,
            None,
            Some("plan_only"),
        );
        assert!(pty_plan
            .args
            .windows(2)
            .any(|pair| pair == ["--permission-mode", "plan"]));
        assert!(!pty_plan.args.contains(&"--disallowedTools".to_string()));
    }

    #[test]
    fn test_claude_plan_only_disallows_inner_subagents_and_scopes_mcp() {
        let adapter = ClaudeCodeAdapter;
        let mcp_only_cmd = adapter.build_launch_command_with_launch_options(
            "/tmp/wt",
            "Plan JSON",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                harness_mode: HarnessMode::NativeFirst,
                approval_mode: Some("plan_only"),
                chiasma_mcp_only: true,
                ..Default::default()
            },
        );
        assert!(mcp_only_cmd.args.contains(&"--strict-mcp-config".to_string()));
        assert!(mcp_only_cmd.args.contains(&"--mcp-config".to_string()));
        assert!(!mcp_only_cmd.args.contains(&"--setting-sources".to_string()));
        let allowed = mcp_only_cmd
            .args
            .windows(2)
            .find(|pair| pair[0] == "--allowedTools")
            .map(|pair| pair[1].as_str())
            .expect("plan_only stream should pass --allowedTools");
        let disallowed = mcp_only_cmd
            .args
            .windows(2)
            .find(|pair| pair[0] == "--disallowedTools")
            .map(|pair| pair[1].as_str())
            .expect("plan_only stream should pass --disallowedTools");
        assert!(!allowed.split(',').any(|t| matches!(t, "Task" | "Agent")));
        assert!(disallowed.split(',').any(|t| t == "Task"));
        assert!(disallowed.split(',').any(|t| t == "Agent"));
    }
}
