use crate::adapters::claude::ClaudeCodeAdapter;
use crate::adapters::{AgentAdapter, AgentLaunchCommand, SessionLaunchOptions};
use crate::json::JsonValue;
use crate::models::{
    AgentKind, HarnessMode, SessionMode, StructuredSessionEvent, TaskCard,
};
use std::path::Path;

/// Adapter for Google DeepMind Antigravity CLI (`agy`) / IDE.
/// Supports headless `-p --output-format stream-json`, session resume (`--conversation`),
/// model/effort/mode flags, and fallback IDE launch when `agy` CLI is absent.
pub struct AntigravityAdapter;

impl AntigravityAdapter {
    fn wrap_nested_subagent_events(
        val: &JsonValue,
        events: Vec<StructuredSessionEvent>,
    ) -> Vec<StructuredSessionEvent> {
        let Some(parent) = val
            .get("parent_tool_use_id")
            .or_else(|| val.pointer("/step_update/parent_tool_use_id"))
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
        else {
            return events;
        };
        let agent_id = val
            .get("agent_id")
            .or_else(|| val.pointer("/step_update/agent_id"))
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        events
            .into_iter()
            .map(|event| StructuredSessionEvent::SubagentUpdate {
                id: agent_id.into(),
                call_id: parent.into(),
                status: String::new(),
                prompt: String::new(),
                result: String::new(),
                log: Some(Box::new(event)),
            })
            .collect()
    }

    /// Resolves the Antigravity CLI binary (`agy` preferred over GUI app bundle).
    pub fn resolve_binary() -> String {
        if let Some(bin_dir) = crate::env_config::agent_bin_dir() {
            return bin_dir.join("agy").to_string_lossy().into_owned();
        }
        if let Some(home) = crate::env_config::home_dir() {
            let local_agy = format!("{}/.local/bin/agy", home);
            if Path::new(&local_agy).exists() {
                return local_agy;
            }
        }
        for candidate in ["/opt/homebrew/bin/agy", "/usr/local/bin/agy"] {
            if Path::new(candidate).exists() {
                return candidate.to_string();
            }
        }
        "agy".to_string()
    }

    /// Normalizes a `model[@effort]` spec for `agy`, stripping stale variant suffixes so
    /// `--model` and `--effort` never conflict (e.g. `gemini-3.8-flash-medium@low` -> `gemini-3.8-flash-low` + `low`).
    pub fn resolve_cli_model_and_effort(raw_spec: &str) -> (Option<String>, Option<&'static str>) {
        let (raw_model, effort_opt) = match raw_spec.split_once('@') {
            Some((m, eff)) => (m.trim(), Some(eff.trim())),
            None => (raw_spec.trim(), None),
        };
        let explicit_effort = effort_opt.and_then(|eff| match eff {
            "low" | "低" => Some("low"),
            "medium" | "中" => Some("medium"),
            "high" | "高" => Some("high"),
            "xhigh" | "極高" => Some("xhigh"),
            "max" | "最大" => Some("max"),
            _ => None,
        });
        if raw_model.is_empty() || raw_model == "default" {
            return (None, explicit_effort);
        }
        let (base_model, embedded_effort) = match raw_model {
            "Gemini 4 Neon" => ("gemini-4-neon", None),
            "Gemini 4 Argon" | "gemini-3.1-pro" => ("gemini-4-argon", None),
            "Gemini 4 Hydrogen" => ("gemini-4-hydrogen", None),
            "Gemini 3.8 Flash" | "gemini-3.6-flash" | "gemini-3.1-flash-lite" => {
                ("gemini-3.8-flash", None)
            }
            "Orchestrator (Neon)" => ("gemini-pro-orchestrator-neon", None),
            "Orchestrator (Argon)" | "gemini-pro-orchestrator-argon" => {
                ("gemini-pro-orchestrator-argon", None)
            }
            "gemini-pro-orchestrator-g1-pro" => ("gemini-pro-orchestrator-g1-pro", None),
            other => {
                let mut parsed = (other, None);
                for prefix in [
                    "gemini-4-neon",
                    "gemini-4-argon",
                    "gemini-4-hydrogen",
                    "gemini-4-carbon",
                    "gemini-3.8-flash",
                    "claude-opus-5-5",
                    "claude-sonnet-5-5",
                ] {
                    if let Some(suffix) =
                        other.strip_prefix(prefix).and_then(|s| s.strip_prefix('-'))
                    {
                        let norm_suffix = match suffix {
                            "low" => Some("low"),
                            "medium" => Some("medium"),
                            "high" => Some("high"),
                            "xhigh" => Some("xhigh"),
                            _ => None,
                        };
                        if let Some(s) = norm_suffix {
                            parsed = (prefix, Some(s));
                            break;
                        }
                    }
                }
                parsed
            }
        };
        let effective_effort = explicit_effort.or(embedded_effort);
        let (resolved_model, clamped_effort) = match base_model {
            "gemini-4-neon" | "gemini-4-hydrogen" | "gemini-4-carbon" => {
                let clamped = effective_effort.map(|e| if e == "max" { "xhigh" } else { e });
                let model = match clamped {
                    Some(e) => format!("{}-{}", base_model, e),
                    None => base_model.to_string(),
                };
                (model, clamped)
            }
            "gemini-4-argon" | "gemini-3.8-flash" => {
                let clamped = effective_effort.map(|e| {
                    if e == "xhigh" || e == "max" {
                        "high"
                    } else {
                        e
                    }
                });
                let model = match clamped {
                    Some(e) => format!("{}-{}", base_model, e),
                    None => base_model.to_string(),
                };
                (model, clamped)
            }
            "gemini-pro-orchestrator-neon" => {
                let clamped = effective_effort.map(|e| if e == "max" { "xhigh" } else { e });
                (base_model.to_string(), clamped)
            }
            "gemini-pro-orchestrator-argon" | "gemini-pro-orchestrator-g1-pro" => {
                let clamped = effective_effort.map(|e| {
                    if e == "xhigh" || e == "max" {
                        "high"
                    } else {
                        e
                    }
                });
                (base_model.to_string(), clamped)
            }
            other => Self::align_effort_suffix(other, effective_effort),
        };
        (Some(resolved_model), clamped_effort)
    }

    /// `agy` rejects `--model gemini-helium-high --effort low` as conflicting, so make the suffix
    /// of a model we have no family entry for follow the requested effort.
    fn align_effort_suffix(
        model: &str,
        effort: Option<&'static str>,
    ) -> (String, Option<&'static str>) {
        let (Some(requested), Some((base, suffix))) = (effort, model.rsplit_once('-')) else {
            return (model.to_string(), effort);
        };
        if !matches!(suffix, "low" | "medium" | "high" | "xhigh") {
            return (model.to_string(), effort);
        }
        let aligned = if requested == "max" { "xhigh" } else { requested };
        (format!("{base}-{aligned}"), Some(aligned))
    }

    /// Builds an `agy` CLI launch command granting Read access (`--add-dir`) to attached image directories.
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
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: None,
                subagent_model: None,
                chiasma_mcp_only: false,
            },
        )
    }

    /// Builds an `agy` CLI launch command with explicit model variant, reasoning effort, and approval mode.
    pub fn build_launch_command_with_options(
        &self,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
    ) -> AgentLaunchCommand {
        self.build_launch_command_with_launch_options(
            worktree_path,
            prompt,
            mode,
            &SessionLaunchOptions {
                resume_session_id,
                model_variant,
                approval_mode,
                image_paths: &[],
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: None,
                subagent_model: None,
                chiasma_mcp_only: false,
            },
        )
    }

    /// Builds an `agy` CLI launch command honoring `HarnessMode` (`NativeFirst` / `Coexist` / `Strict`)
    /// and appending outer workspace context only on the initial turn (`resume_session_id.is_none()`).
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
        match mode {
            SessionMode::StructuredStream => {
                // Keep `--output-format` before `-p=<prompt>`; bare `-p` before `--output-format` consumes the flag as its prompt.
                args.push("--output-format".to_string());
                args.push("stream-json".to_string());
                if let Some(sid) = resume_session_id {
                    if !sid.trim().is_empty() {
                        args.push("--conversation".to_string());
                        args.push(sid.trim().to_string());
                    }
                }
                if let Some(raw_spec) = model_variant {
                    let (resolved_model, cli_effort) = Self::resolve_cli_model_and_effort(raw_spec);
                    if let Some(m) = resolved_model {
                        args.push("--model".to_string());
                        args.push(m);
                    }
                    if let Some(e) = cli_effort {
                        args.push("--effort".to_string());
                        args.push(e.to_string());
                    }
                }
                if let Some((repo_root, _)) = worktree_path.split_once("/.worktrees/") {
                    let git_dir = format!("{}/.git", repo_root);
                    if std::path::Path::new(&git_dir).exists() {
                        args.push("--add-dir".to_string());
                        args.push(git_dir);
                    }
                }
                let mut added_dirs = Vec::new();
                for img in opts.image_paths {
                    if let Some(parent) = std::path::Path::new(img.trim()).parent() {
                        let p_str = parent.to_string_lossy().to_string();
                        if !p_str.is_empty() && parent.exists() && !added_dirs.contains(&p_str) {
                            args.push("--add-dir".to_string());
                            args.push(p_str.clone());
                            added_dirs.push(p_str);
                        }
                    }
                }
                if opts.harness_mode == HarnessMode::Strict || opts.chiasma_mcp_only {
                    args.push("--include-default-customizations=false".to_string());
                }
                if opts.harness_mode == HarnessMode::Strict {
                    args.push("--disable-slash-commands".to_string());
                }
                if let Some(spec) = opts.subagent_model {
                    let (resolved_model, _) = Self::resolve_cli_model_and_effort(spec);
                    if let Some(model) = resolved_model.filter(|m| !m.is_empty() && m != "default") {
                        let settings = format!(
                            r#"{{"subagentModel":"{}"}}"#,
                            crate::json::escape_json_str(&model)
                        );
                        args.push("--settings".to_string());
                        args.push(settings);
                    }
                }
                if let Some(approval) = approval_mode {
                    match approval {
                        "auto_approve" | "full_auto" => {
                            args.push("--dangerously-skip-permissions".to_string());
                        }
                        "auto_edit" => {
                            args.push("--mode".to_string());
                            args.push("accept-edits".to_string());
                        }
                        "ask_permission" => {
                            args.push("--mode".to_string());
                            args.push("default".to_string());
                        }
                        "plan_only" | "read_only" => {
                            args.push("--mode".to_string());
                            args.push("plan".to_string());
                        }
                        _ => {}
                    }
                }
                let effective_prompt = if resume_session_id.is_none() {
                    match opts
                        .append_system_prompt
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                    {
                        Some(ctx) if prompt.is_empty() => ctx.to_string(),
                        Some(ctx) => format!("{}\n\n{}", ctx, prompt),
                        None => prompt.to_string(),
                    }
                } else {
                    prompt.to_string()
                };
                if !effective_prompt.is_empty() {
                    args.push(format!("-p={}", effective_prompt));
                }
            }
            SessionMode::PtyTerminal => {
                if let Some(sid) = resume_session_id {
                    args.push("--conversation".to_string());
                    args.push(sid.to_string());
                }
                if !prompt.is_empty() {
                    args.push("--".to_string());
                    args.push(prompt.to_string());
                }
            }
            SessionMode::WorktreeMcpBridge => {
                args.push(worktree_path.to_string());
            }
        }

        AgentLaunchCommand {
            program: Self::resolve_binary(),
            args,
            cwd: worktree_path.to_string(),
            mode,
        }
    }

    /// Generates the `.agent/kanban-task.md` markdown handoff artifact placed inside the card's
    /// Git worktree so Antigravity immediately has the full issue context, checklist, and MCP bridge info.
    pub fn render_worktree_context_file(card: &TaskCard, handoff_note: Option<&str>) -> String {
        let checklist = card
            .subtasks
            .iter()
            .map(|s| format!("- [{}] `{}`: {}", if s.completed { "x" } else { " " }, s.id, s.title))
            .collect::<Vec<_>>()
            .join("\n");

        let branch = card
            .worktree
            .as_ref()
            .map(|w| w.branch.as_str())
            .unwrap_or("main");

        let handoff = handoff_note
            .map(|note| format!("\n## Cross-Agent Handoff Note\n{note}\n"))
            .unwrap_or_default();

        format!(
            "# Kanban Task Context: {id} — {title}\n\n\
             - **Column**: `{col}`\n\
             - **Isolated Branch**: `{branch}`\n\
             - **MCP Tools Available**: `kanban_get_task`, `kanban_toggle_subtask`, `kanban_move_card`\n\n\
             ## Specification\n\
             {desc}\n\n\
             ## Subtasks\n\
             {checklist}\n{handoff}",
            id = card.id,
            title = card.title,
            col = card.column.title(),
            branch = branch,
            desc = card.description,
            checklist = checklist,
            handoff = handoff
        )
    }
}

impl AgentAdapter for AntigravityAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Antigravity
    }

    /// agy has no usage field of its own; Claude-compatible `result` lines are still read.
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

        // Native `agy --output-format stream-json` NDJSON emits top-level `"event"`:
        // `init`, `step_update`, `result`, or `error`. Handle those before Claude fallback.
        if let Some(ev_name) = val.get("event").and_then(|v| v.as_str()) {
            let mut out = Vec::new();
            match ev_name {
                "init" => {
                    let init_obj = val.get("init").unwrap_or(&val);
                    let session_id = val
                        .get("conversation_id")
                        .or_else(|| init_obj.get("conversation_id"))
                        .or_else(|| val.get("session_id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !session_id.is_empty() {
                        let model = init_obj
                            .get("model")
                            .or_else(|| val.get("model"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("gemini")
                            .to_string();
                        let cwd = init_obj
                            .get("cwd")
                            .or_else(|| val.get("cwd"))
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
                "step_update" => {
                    let step = val.get("step_update").unwrap_or(&val);
                    let step_type = step.get("step_type").and_then(|v| v.as_str()).unwrap_or("");
                    let state = step.get("state").and_then(|v| v.as_str()).unwrap_or("");

                    if let Some(thinking) = step
                        .get("thinking_delta")
                        .or_else(|| step.get("thought_delta"))
                        .and_then(|v| v.as_str())
                    {
                        if !thinking.trim().is_empty() {
                            out.push(StructuredSessionEvent::Thinking {
                                text: thinking.to_string(),
                            });
                        }
                    }

                    match step_type {
                        "user_input" => {}
                        "tool" | "tool_call" | "tool_use" => {
                            let step_index =
                                step.get("step_index").and_then(|v| v.as_u64()).unwrap_or(0);
                            let id = step
                                .get("tool_call_id")
                                .or_else(|| step.get("id"))
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| format!("agy-step-{}", step_index));
                            let tool_info = step.get("tool_info");
                            let is_done = matches!(state, "DONE" | "ERROR" | "FAILED");
                            if is_done {
                                let output = tool_info
                                    .and_then(|info| info.get("output").or_else(|| info.get("error")))
                                    .or_else(|| step.get("output"))
                                    .or_else(|| step.get("error"))
                                    .map(|v| {
                                        if let Some(s) = v.as_str() {
                                            s.to_string()
                                        } else {
                                            v.to_json_string()
                                        }
                                    })
                                    .unwrap_or_default();
                                let is_error = matches!(state, "ERROR" | "FAILED")
                                    || step
                                        .get("is_error")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false)
                                    || tool_info.and_then(|info| info.get("error")).is_some();
                                out.push(StructuredSessionEvent::ToolResult {
                                    tool_use_id: id,
                                    output: crate::truncate_utf8_bytes(&output, 16384).to_string(),
                                    is_error,
                                });
                            } else {
                                let tool_name = step
                                    .get("tool_name")
                                    .or_else(|| tool_info.and_then(|info| info.get("name")))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Tool")
                                    .to_string();
                                let input_summary = tool_info
                                    .and_then(|info| info.get("parameters"))
                                    .or_else(|| step.get("parameters"))
                                    .or(tool_info)
                                    .map(|v| v.to_json_string())
                                    .unwrap_or_default();
                                out.push(StructuredSessionEvent::ToolCall {
                                    id,
                                    tool_name,
                                    input_summary: crate::truncate_utf8_bytes(&input_summary, 400)
                                        .to_string(),
                                });
                            }
                        }
                        "thinking" => {
                            if step.get("thinking_delta").is_none()
                                && step.get("thought_delta").is_none()
                            {
                                if let Some(text) = step
                                    .get("text_delta")
                                    .or_else(|| step.get("thinking"))
                                    .or_else(|| step.get("text"))
                                    .and_then(|v| v.as_str())
                                {
                                    if !text.trim().is_empty() {
                                        out.push(StructuredSessionEvent::Thinking {
                                            text: text.to_string(),
                                        });
                                    }
                                }
                            }
                        }
                        _ => {
                            if let Some(delta) = step.get("text_delta").and_then(|v| v.as_str()) {
                                if !delta.is_empty() {
                                    out.push(StructuredSessionEvent::AgentDelta {
                                        text: delta.to_string(),
                                    });
                                }
                            }
                        }
                    }
                }
                "result" => {
                    let res = val.get("result").unwrap_or(&val);
                    let status = res
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("SUCCESS");
                    let is_error = status.eq_ignore_ascii_case("ERROR")
                        || status.eq_ignore_ascii_case("FAILED")
                        || res
                            .get("is_error")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                    if is_error {
                        let error = res
                            .get("error")
                            .or_else(|| res.get("message"))
                            .or_else(|| res.get("response"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Antigravity execution returned an error")
                            .to_string();
                        out.push(StructuredSessionEvent::TurnFailed { error });
                    } else {
                        let duration_ms = res
                            .get("duration_ms")
                            .and_then(|v| v.as_u64())
                            .or_else(|| {
                                res.get("duration_seconds")
                                    .and_then(|v| v.as_f64())
                                    .map(|secs| (secs.max(0.0) * 1000.0).round() as u64)
                            })
                            .unwrap_or(0);
                        let cost_usd_micros = res
                            .get("total_cost_usd")
                            .and_then(|v| v.as_f64())
                            .map(|c| (c.max(0.0) * 1_000_000.0).round() as u64);
                        out.push(StructuredSessionEvent::TurnCompleted {
                            duration_ms,
                            cost_usd_micros,
                        });
                    }
                }
                "error" => {
                    let err_msg = val
                        .pointer("/error/message")
                        .or_else(|| val.get("error"))
                        .or_else(|| val.get("message"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Antigravity stream returned an error")
                        .to_string();
                    out.push(StructuredSessionEvent::TurnFailed { error: err_msg });
                }
                _ => {}
            }
            return Self::wrap_nested_subagent_events(&val, out);
        }

        // Legacy / Claude-compatible fallback when `"event"` is absent.
        let claude_evts = ClaudeCodeAdapter.parse_stream_events(line);
        if !claude_evts.is_empty() {
            return claude_evts;
        }
        if let Some(conv_id) = val
            .get("conversation_id")
            .or_else(|| val.get("conversationId"))
            .and_then(|v| v.as_str())
        {
            return vec![StructuredSessionEvent::SystemInit {
                session_id: conv_id.to_string(),
                model: val
                    .get("model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("antigravity")
                    .to_string(),
                cwd: ".".to_string(),
            }];
        }
        if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
            return vec![StructuredSessionEvent::TurnFailed {
                error: err.to_string(),
            }];
        }
        if let Some(text) = val
            .get("message")
            .or_else(|| val.get("text"))
            .and_then(|v| v.as_str())
        {
            return vec![StructuredSessionEvent::AgentMessage {
                text: text.to_string(),
            }];
        }
        Vec::new()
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
    fn test_antigravity_cli_flags_and_stream_parsing() {
        let adapter = AntigravityAdapter;
        let cmd = adapter.build_launch_command_with_options(
            "/tmp/wt",
            "Implement feature",
            Some("conv-99"),
            SessionMode::StructuredStream,
            Some("gemini-4-neon@high"),
            Some("auto_approve"),
        );
        let fmt_idx = cmd
            .args
            .iter()
            .position(|a| a == "--output-format")
            .expect("--output-format present");
        let p_idx = cmd
            .args
            .iter()
            .position(|a| a == "-p=Implement feature")
            .expect("-p=prompt present");
        assert!(fmt_idx < p_idx, "--output-format must precede -p=<prompt>");
        assert!(!cmd.args.contains(&"-p".to_string()));
        assert!(!cmd.args.contains(&"auto".to_string()));
        assert!(cmd.args.contains(&"stream-json".to_string()));
        assert!(cmd.args.contains(&"--conversation".to_string()));
        assert!(cmd.args.contains(&"conv-99".to_string()));
        assert!(cmd.args.contains(&"--model".to_string()));
        assert!(cmd.args.contains(&"gemini-4-neon-high".to_string()));
        assert!(cmd.args.contains(&"--effort".to_string()));
        assert!(cmd.args.contains(&"high".to_string()));
        assert!(cmd.args.contains(&"--dangerously-skip-permissions".to_string()));

        let img_dir = std::env::temp_dir().join("chiasma-agy-img-test");
        std::fs::create_dir_all(&img_dir).unwrap();
        let img_file = img_dir.join("sample.png");
        let img_cmd = adapter.build_launch_command_with_images(
            "/tmp/wt",
            "Check image",
            None,
            SessionMode::StructuredStream,
            Some("gemini-3.8-flash@low"),
            Some("plan_only"),
            &[img_file.to_string_lossy().to_string()],
        );
        let add_dir_idx = img_cmd
            .args
            .iter()
            .position(|a| a == "--add-dir")
            .expect("--add-dir present");
        let img_p_idx = img_cmd
            .args
            .iter()
            .position(|a| a == "-p=Check image")
            .unwrap();
        assert!(add_dir_idx < img_p_idx);
        assert!(img_cmd.args.contains(&"gemini-3.8-flash-low".to_string()));
        assert!(img_cmd.args.contains(&"plan".to_string()));
        let _ = std::fs::remove_dir_all(&img_dir);

        // Verify suffix stripping + clamping avoids `--model ... conflicts with --effort`
        assert_eq!(
            AntigravityAdapter::resolve_cli_model_and_effort("gemini-3.8-flash-medium@low"),
            (Some("gemini-3.8-flash-low".to_string()), Some("low"))
        );
        assert_eq!(
            AntigravityAdapter::resolve_cli_model_and_effort("gemini-4-neon-high@xhigh"),
            (Some("gemini-4-neon-xhigh".to_string()), Some("xhigh"))
        );
        assert_eq!(
            AntigravityAdapter::resolve_cli_model_and_effort("gemini-4-argon-medium@max"),
            (Some("gemini-4-argon-high".to_string()), Some("high"))
        );
        assert_eq!(
            AntigravityAdapter::resolve_cli_model_and_effort("gemini-helium-high@low"),
            (Some("gemini-helium-low".to_string()), Some("low"))
        );
        assert_eq!(
            AntigravityAdapter::resolve_cli_model_and_effort("gemini-helium-high"),
            (Some("gemini-helium-high".to_string()), None)
        );
        assert_eq!(
            AntigravityAdapter::resolve_cli_model_and_effort("claude-opus-5-5-high@low"),
            (Some("claude-opus-5-5".to_string()), Some("low"))
        );

        // Verify HarnessMode first-turn context vs resume non-reinjection & Strict slash isolation
        let agy_turn1 = adapter.build_launch_command_with_launch_options(
            "/tmp/wt",
            "Check file",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                model_variant: Some("gemini-3.8-flash@low"),
                approval_mode: Some("plan_only"),
                harness_mode: HarnessMode::NativeFirst,
                append_system_prompt: Some("[Chiasma Workspace Context]"),
                ..Default::default()
            },
        );
        assert!(!agy_turn1
            .args
            .contains(&"--disable-slash-commands".to_string()));
        assert!(agy_turn1
            .args
            .iter()
            .any(|a| a.starts_with("-p=[Chiasma Workspace Context]") && a.contains("Check file")));

        let agy_resume = adapter.build_launch_command_with_launch_options(
            "/tmp/wt",
            "Follow up",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                resume_session_id: Some("conv-99"),
                model_variant: Some("gemini-3.8-flash@low"),
                harness_mode: HarnessMode::Strict,
                append_system_prompt: Some("[Chiasma Workspace Context]"),
                ..Default::default()
            },
        );
        let slash_idx = agy_resume
            .args
            .iter()
            .position(|a| a == "--disable-slash-commands")
            .expect("--disable-slash-commands in Strict mode");
        let resume_p_idx = agy_resume
            .args
            .iter()
            .position(|a| a == "-p=Follow up")
            .expect("resume turn must pass clean prompt without context reinjection");
        assert!(slash_idx < resume_p_idx);

        assert_eq!(
            adapter.parse_stream_events(
                r#"{"event":"init","conversation_id":"conv-abc","init":{"model":"gemini-4-neon-low","cwd":"/tmp/wt"}}"#
            ),
            vec![StructuredSessionEvent::SystemInit {
                session_id: "conv-abc".to_string(),
                model: "gemini-4-neon-low".to_string(),
                cwd: "/tmp/wt".to_string(),
            }]
        );
        assert!(adapter
            .parse_stream_events(
                r#"{"event":"step_update","step_update":{"conversation_id":"conv-abc","step_index":0,"state":"DONE","step_type":"user_input"}}"#
            )
            .is_empty());
        assert_eq!(
            adapter.parse_stream_events(
                r#"{"event":"step_update","step_update":{"conversation_id":"conv-abc","step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"Hel"}}"#
            ),
            vec![StructuredSessionEvent::AgentDelta {
                text: "Hel".to_string(),
            }]
        );
        assert_eq!(
            adapter.parse_stream_events(
                r#"{"event":"step_update","step_update":{"conversation_id":"conv-abc","step_index":1,"state":"DONE","step_type":"agent_response","text_delta":"\n","duration_seconds":1.2}}"#
            ),
            vec![StructuredSessionEvent::AgentDelta {
                text: "\n".to_string(),
            }]
        );
        assert_eq!(
            adapter.parse_stream_events(
                r#"{"event":"step_update","step_update":{"conversation_id":"conv-abc","step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","parameters":{"CommandLine":"ls -la"}}}}"#
            ),
            vec![StructuredSessionEvent::ToolCall {
                id: "agy-step-2".to_string(),
                tool_name: "run_command".to_string(),
                input_summary: r#"{"CommandLine":"ls -la"}"#.to_string(),
            }]
        );
        assert_eq!(
            adapter.parse_stream_events(
                r#"{"event":"step_update","step_update":{"conversation_id":"conv-abc","step_index":2,"state":"DONE","step_type":"tool","tool_name":"run_command","duration_seconds":0.08,"tool_info":{"name":"run_command","parameters":{"CommandLine":"ls -la"},"output":"ok\n"}}}"#
            ),
            vec![StructuredSessionEvent::ToolResult {
                tool_use_id: "agy-step-2".to_string(),
                output: "ok\n".to_string(),
                is_error: false,
            }]
        );
        assert_eq!(
            adapter.parse_stream_events(
                r#"{"event":"result","result":{"conversation_id":"conv-abc","status":"SUCCESS","response":"Hello\n","duration_seconds":4.42,"num_turns":1}}"#
            ),
            vec![StructuredSessionEvent::TurnCompleted {
                duration_ms: 4420,
                cost_usd_micros: None,
            }]
        );
        assert_eq!(
            adapter.parse_stream_events(
                r#"{"event":"result","result":{"status":"ERROR","error":"quota exceeded"}}"#
            ),
            vec![StructuredSessionEvent::TurnFailed {
                error: "quota exceeded".to_string(),
            }]
        );

        let evts = adapter.parse_stream_events(r#"{"message":"Antigravity step done"}"#);
        assert_eq!(
            evts,
            vec![StructuredSessionEvent::AgentMessage {
                text: "Antigravity step done".to_string()
            }]
        );

        let sub_cmd = adapter.build_launch_command_with_launch_options(
            "/tmp/wt",
            "Run subagents",
            SessionMode::StructuredStream,
            &SessionLaunchOptions {
                subagent_model: Some("gemini-3-flash@low"),
                ..Default::default()
            },
        );
        let settings = sub_cmd
            .args
            .windows(2)
            .find(|args| args[0] == "--settings")
            .unwrap();
        let settings = JsonValue::parse(&settings[1]).unwrap();
        assert_eq!(
            settings.get("subagentModel").and_then(JsonValue::as_str),
            Some("gemini-3-flash")
        );

        let nested = adapter.parse_stream_events(
            r#"{"event":"step_update","parent_tool_use_id":"toolu_agy_1","agent_id":"sub_agy_1","step_update":{"step_type":"assistant","text_delta":"nested subagent text"}}"#,
        );
        assert_eq!(
            nested,
            vec![StructuredSessionEvent::SubagentUpdate {
                id: "sub_agy_1".to_string(),
                call_id: "toolu_agy_1".to_string(),
                status: String::new(),
                prompt: String::new(),
                result: String::new(),
                log: Some(Box::new(StructuredSessionEvent::AgentDelta {
                    text: "nested subagent text".to_string(),
                })),
            }]
        );
    }
}
