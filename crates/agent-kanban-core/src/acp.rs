use crate::adapters::antigravity::AntigravityAdapter;
use crate::adapters::AgentLaunchCommand;
use crate::json::{escape_json_str, JsonValue};
use crate::models::{HarnessMode, SessionMode, StructuredSessionEvent};
use crate::truncate_utf8_bytes;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const MAX_ACP_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TOOL_OUTPUT_BYTES: usize = 2000;
const MAX_TOOL_INPUT_BYTES: usize = 300;

/// Stdio MCP server definition serialized into ACP `session/new` and `session/resume`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpMcpServerSpec {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Configuration for starting or resuming an ACP turn inside `LiveProcessRunner`.
#[derive(Debug, Clone)]
pub struct AcpPromptConfig {
    pub cwd: String,
    pub prompt: String,
    pub image_paths: Vec<String>,
    pub model_id: Option<String>,
    pub thought_level: Option<String>,
    pub approval_mode: Option<String>,
    pub system_prompt_append: Option<String>,
    pub mcp_servers: Vec<AcpMcpServerSpec>,
    pub resume_session_id: Option<String>,
    pub resume_recovery_prompt: Option<String>,
    pub harness_mode: HarnessMode,
    /// The parent run is full auto, so nobody is watching for permission cards even when this
    /// turn runs in a read-only phase (`plan_only` planner, researcher or reviewer).
    pub unattended: bool,
}

/// Tracks a pending server-initiated `session/request_permission` RPC awaiting human decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpPendingPermission {
    /// Exact JSON-RPC `id` token (`42` or `"req-1"`) echoed verbatim in our response.
    pub rpc_id_raw: String,
    /// Stable lookup key exposed in `StructuredSessionEvent::ApprovalRequest::request_id`.
    pub request_id: String,
    pub allow_once_id: Option<String>,
    pub allow_always_id: Option<String>,
    pub reject_once_id: Option<String>,
}

/// Normalized incoming NDJSON frame from an ACP stdio server.
#[derive(Debug, Clone, PartialEq)]
pub enum AcpIncomingMessage {
    RpcResponse {
        id: u64,
        result: Option<JsonValue>,
        error: Option<String>,
    },
    SessionUpdate {
        session_id: String,
        events: Vec<StructuredSessionEvent>,
    },
    PermissionRequest {
        pending: AcpPendingPermission,
        event: StructuredSessionEvent,
    },
    UnsupportedServerRequest {
        rpc_id_raw: String,
        method: String,
    },
    Ignored,
}

/// Standard RFC 4648 Base64 encoder implemented without external crates.
pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 { chunk[1] as usize } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as usize } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3f] as char);
        out.push(TABLE[(triple >> 12) & 0x3f] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(triple >> 6) & 0x3f] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[triple & 0x3f] as char
        } else {
            '='
        });
    }
    out
}

/// Maps Chiasma approval modes to ACP `mode` config values (`agy acp` verified).
pub fn map_approval_mode_to_acp(approval_mode: Option<&str>) -> &'static str {
    match approval_mode.unwrap_or("ask_permission").trim() {
        "plan_only" | "read_only" => "plan",
        // The UI's "auto" toggle sends `auto_approve`; without it here agy fell back to
        // `default` mode and asked for approval on every tool call.
        "auto_approve" | "full_auto" | "danger_full_access" => "auto",
        "auto_edit" => "accept-edits",
        _ => "default",
    }
}

/// Approval modes where the user opted out of confirming each action.
pub fn is_unattended_approval(approval_mode: &str) -> bool {
    matches!(
        approval_mode.trim(),
        "auto_approve" | "full_auto" | "danger_full_access"
    )
}

/// Whether ACP permission requests are answered without showing an approval card.
/// A full-auto run still launches its planner/researcher/reviewer in `plan` mode, and `agy`
/// asks permission there even for `rg`; with nobody watching, a card would stall the run.
pub fn auto_allows_permissions(target_mode: &str, unattended: bool) -> bool {
    target_mode == "auto" || (unattended && target_mode == "plan")
}

/// Resolves Chiasma `model[@effort]` into clean ACP `(model_id, thought_level)`.
/// Strips suffixed effort tokens (`-low`/`-medium`/`-high`/`-xhigh`) from known families so
/// ACP `configId: "model"` receives the base model ID while `configId: "thought_level"` gets the effort.
pub fn split_antigravity_model_and_thought(
    raw_spec: Option<&str>,
) -> (Option<String>, Option<String>) {
    let Some(raw) = raw_spec.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    let (resolved_model_opt, eff_opt) = AntigravityAdapter::resolve_cli_model_and_effort(raw);
    let thought = eff_opt.and_then(|e| match e {
        "low" => Some("low".to_string()),
        "medium" => Some("medium".to_string()),
        "high" => Some("high".to_string()),
        "xhigh" | "max" => Some("xhigh".to_string()),
        _ => None,
    });
    let Some(resolved_model) = resolved_model_opt else {
        return (None, thought);
    };
    let mut base_model = resolved_model.as_str();
    let mut inferred_thought: Option<&str> = None;
    for family in [
        "gemini-4-neon",
        "gemini-4-argon",
        "gemini-4-hydrogen",
        "gemini-4-carbon",
        "gemini-3.8-flash",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
    ] {
        if let Some(suffix) = resolved_model
            .strip_prefix(family)
            .and_then(|s| s.strip_prefix('-'))
        {
            if matches!(suffix, "low" | "medium" | "high" | "xhigh") {
                base_model = family;
                inferred_thought = Some(suffix);
                break;
            }
        }
    }
    let final_thought = thought.or_else(|| inferred_thought.map(|s| s.to_string()));
    (Some(base_model.to_string()), final_thought)
}

/// Builds the OS process command to start `agy acp` in a worktree.
pub fn build_agy_acp_launch_command(
    binary_path: &str,
    cwd: &str,
    harness_mode: HarnessMode,
    image_paths: &[String],
) -> AgentLaunchCommand {
    build_agy_acp_launch_command_with_mcp_scope(binary_path, cwd, harness_mode, image_paths, false)
}

/// Builds the OS process command to start `agy acp`, optionally isolating away default global MCPs.
pub fn build_agy_acp_launch_command_with_mcp_scope(
    binary_path: &str,
    cwd: &str,
    harness_mode: HarnessMode,
    image_paths: &[String],
    chiasma_mcp_only: bool,
) -> AgentLaunchCommand {
    let mut args = vec!["acp".to_string()];
    if harness_mode == HarnessMode::Strict || chiasma_mcp_only {
        args.push("--include-default-customizations=false".to_string());
    }
    let cwd_path = Path::new(cwd);
    let mut seen_dirs = BTreeSet::new();
    for raw in image_paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let img_path = Path::new(trimmed);
        if !img_path.is_file() {
            continue;
        }
        if let Some(parent) = img_path.parent() {
            if parent != cwd_path && !parent.starts_with(cwd_path) {
                let p_str = parent.to_string_lossy().to_string();
                if seen_dirs.insert(p_str.clone()) {
                    args.push("--add-dir".to_string());
                    args.push(p_str);
                }
            }
        }
    }
    AgentLaunchCommand {
        program: binary_path.to_string(),
        args,
        cwd: cwd.to_string(),
        mode: SessionMode::StructuredStream,
    }
}

/// Builds the ACP `initialize` request.
pub fn build_initialize_request(id: u64) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"method":"initialize","params":{{"protocolVersion":1,"clientCapabilities":{{"fs":{{"readTextFile":false,"writeTextFile":false}},"terminal":false}},"clientInfo":{{"name":"chiasma","version":"0.1.0"}}}}}}"#,
        id
    )
}

fn serialize_mcp_servers(mcp_servers: &[AcpMcpServerSpec]) -> String {
    let items: Vec<String> = mcp_servers
        .iter()
        .map(|srv| {
            let args_json: Vec<String> = srv
                .args
                .iter()
                .map(|a| format!("\"{}\"", escape_json_str(a)))
                .collect();
            let env_json: Vec<String> = srv
                .env
                .iter()
                .map(|(k, v)| {
                    format!(
                        r#"{{"name":"{}","value":"{}"}}"#,
                        escape_json_str(k),
                        escape_json_str(v)
                    )
                })
                .collect();
            format!(
                r#"{{"name":"{}","command":"{}","args":[{}],"env":[{}]}}"#,
                escape_json_str(&srv.name),
                escape_json_str(&srv.command),
                args_json.join(","),
                env_json.join(",")
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// Builds the ACP `session/new` request with optional Antigravity `systemPrompt.append`.
pub fn build_session_new_request(
    id: u64,
    cwd: &str,
    mcp_servers: &[AcpMcpServerSpec],
    system_prompt_append: Option<&str>,
) -> String {
    let mcp_json = serialize_mcp_servers(mcp_servers);
    let meta_suffix = match system_prompt_append {
        Some(sys) if !sys.trim().is_empty() => format!(
            r#","_meta":{{"antigravity":{{"systemPrompt":{{"append":"{}"}}}}}}"#,
            escape_json_str(sys)
        ),
        _ => String::new(),
    };
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"method":"session/new","params":{{"cwd":"{}","mcpServers":{}{}}}}}"#,
        id,
        escape_json_str(cwd),
        mcp_json,
        meta_suffix
    )
}

/// Builds the ACP `session/resume` request to reattach an existing external session ID.
pub fn build_session_resume_request(
    id: u64,
    session_id: &str,
    cwd: &str,
    mcp_servers: &[AcpMcpServerSpec],
) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"method":"session/resume","params":{{"sessionId":"{}","cwd":"{}","mcpServers":{}}}}}"#,
        id,
        escape_json_str(session_id),
        escape_json_str(cwd),
        serialize_mcp_servers(mcp_servers)
    )
}

/// Builds an ACP `session/set_config_option` request (`model`, `thought_level`, or `mode`).
pub fn build_set_config_option_request(
    id: u64,
    session_id: &str,
    config_id: &str,
    value: &str,
) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"method":"session/set_config_option","params":{{"sessionId":"{}","configId":"{}","value":"{}"}}}}"#,
        id,
        escape_json_str(session_id),
        escape_json_str(config_id),
        escape_json_str(value)
    )
}

fn image_mime_type_for_path(path: &Path) -> Option<&'static str> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

/// Builds an ACP `session/prompt` request with text and base64-encoded image content blocks.
pub fn build_session_prompt_request(
    id: u64,
    session_id: &str,
    text: &str,
    image_paths: &[String],
) -> String {
    let mut blocks = vec![format!(r#"{{"type":"text","text":"{}"}}"#, escape_json_str(text))];
    for raw_path in image_paths {
        let path = Path::new(raw_path.trim());
        let Some(mime) = image_mime_type_for_path(path) else {
            continue;
        };
        let Ok(meta) = fs::metadata(path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_ACP_IMAGE_BYTES {
            continue;
        }
        if let Ok(bytes) = fs::read(path) {
            let b64 = base64_encode(&bytes);
            blocks.push(format!(
                r#"{{"type":"image","data":"{}","mimeType":"{}"}}"#,
                b64, mime
            ));
        }
    }
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"method":"session/prompt","params":{{"sessionId":"{}","prompt":[{}]}}}}"#,
        id,
        escape_json_str(session_id),
        blocks.join(",")
    )
}

/// Builds an ACP `session/cancel` JSON-RPC notification (no `id`).
pub fn build_session_cancel_notification(session_id: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"session/cancel","params":{{"sessionId":"{}"}}}}"#,
        escape_json_str(session_id)
    )
}

/// Builds a JSON-RPC 2.0 response to a `session/request_permission` request.
pub fn build_permission_response(
    pending: &AcpPendingPermission,
    approved: bool,
    allow_always: bool,
) -> String {
    let selected = if approved {
        if allow_always {
            pending
                .allow_always_id
                .as_deref()
                .or(pending.allow_once_id.as_deref())
        } else {
            pending
                .allow_once_id
                .as_deref()
                .or(pending.allow_always_id.as_deref())
        }
    } else {
        pending.reject_once_id.as_deref()
    };

    match selected {
        Some(opt_id) => format!(
            r#"{{"jsonrpc":"2.0","id":{},"result":{{"outcome":{{"outcome":"selected","optionId":"{}"}}}}}}"#,
            pending.rpc_id_raw,
            escape_json_str(opt_id)
        ),
        None => build_permission_cancelled_response(&pending.rpc_id_raw),
    }
}

/// Builds a cancelled permission response (`outcome: "cancelled"`).
pub fn build_permission_cancelled_response(rpc_id_raw: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"result":{{"outcome":{{"outcome":"cancelled"}}}}}}"#,
        rpc_id_raw
    )
}

/// Builds a JSON-RPC 2.0 Method Not Found (`-32601`) response for unsupported server requests.
pub fn build_method_not_found_response(rpc_id_raw: &str, method: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{},"error":{{"code":-32601,"message":"Unsupported client method: {}"}}}}"#,
        rpc_id_raw,
        escape_json_str(method)
    )
}

fn summarize_json_field(val: &JsonValue, max_bytes: usize) -> String {
    let raw = match val {
        JsonValue::Str(s) => s.clone(),
        JsonValue::Null => String::new(),
        other => other.to_json_string(),
    };
    truncate_utf8_bytes(raw.trim(), max_bytes).to_string()
}

fn extract_content_text(val: &JsonValue) -> Option<String> {
    if let Some(s) = val.get("text").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    if let Some(arr) = val.as_array() {
        let mut combined = String::new();
        for item in arr {
            if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                combined.push_str(t);
            } else if let Some(t) = item.pointer("/content/text").and_then(|v| v.as_str()) {
                combined.push_str(t);
            }
        }
        if !combined.is_empty() {
            return Some(combined);
        }
    }
    None
}

fn extract_rpc_error_message(err_val: &JsonValue) -> String {
    if let Some(s) = err_val.as_str() {
        return s.to_string();
    }
    let msg = err_val
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("ACP JSON-RPC error");
    if let Some(data) = err_val.get("data") {
        let extra = summarize_json_field(data, 400);
        if !extra.is_empty() {
            return format!("{}: {}", msg, extra);
        }
    }
    msg.to_string()
}

/// Parses one NDJSON line emitted by an ACP stdio server.
#[expect(
    clippy::cognitive_complexity,
    reason = "レガシー関数：段階的リファクタリング対象"
)]
pub fn parse_acp_incoming_line(line: &str) -> AcpIncomingMessage {
    let trimmed = line.trim();
    if trimmed.is_empty() || !trimmed.starts_with('{') {
        return AcpIncomingMessage::Ignored;
    }
    let Ok(val) = JsonValue::parse(trimmed) else {
        return AcpIncomingMessage::Ignored;
    };

    let method_opt = val.get("method").and_then(|v| v.as_str());
    let id_val_opt = val.get("id").filter(|v| !matches!(v, JsonValue::Null));

    // 1. Server-initiated JSON-RPC request (`method` + non-null `id`)
    if let (Some(method), Some(id_val)) = (method_opt, id_val_opt) {
        let (rpc_id_raw, request_id) = match id_val {
            JsonValue::Number(_) | JsonValue::Uint(_) | JsonValue::Int(_) => {
                let Some(int_id) = id_val.as_i64() else {
                    return AcpIncomingMessage::Ignored;
                };
                (format!("{}", int_id), format!("acp-perm-{}", int_id))
            }
            JsonValue::Str(s) => (
                format!("\"{}\"", escape_json_str(s)),
                s.clone(),
            ),
            _ => return AcpIncomingMessage::Ignored,
        };

        if method == "session/request_permission" {
            let params = val.get("params");
            let tool_call = params.and_then(|p| p.get("toolCall"));
            let tool_title = tool_call
                .and_then(|t| t.get("title").or_else(|| t.get("name")))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let tool_kind = tool_call
                .and_then(|t| t.get("kind"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let raw_input_summary = tool_call
                .and_then(|t| t.get("rawInput"))
                .map(|v| summarize_json_field(v, MAX_TOOL_INPUT_BYTES))
                .unwrap_or_default();

            let command_or_tool = if !tool_title.trim().is_empty() {
                tool_title.trim().to_string()
            } else if !tool_kind.trim().is_empty() {
                tool_kind.trim().to_string()
            } else {
                "ACP tool execution".to_string()
            };
            let reason = if !raw_input_summary.is_empty() && raw_input_summary != command_or_tool {
                raw_input_summary
            } else if !tool_kind.is_empty() && tool_kind != command_or_tool {
                format!("ACP {} operation", tool_kind)
            } else {
                "ACP approval requested".to_string()
            };

            let mut allow_once_id: Option<String> = None;
            let mut allow_always_id: Option<String> = None;
            let mut reject_once_id: Option<String> = None;

            if let Some(opts) = params.and_then(|p| p.get("options")).and_then(|v| v.as_array()) {
                for opt in opts {
                    let kind = opt.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                    let Some(opt_id) = opt
                        .get("optionId")
                        .or_else(|| opt.get("id"))
                        .and_then(|v| v.as_str())
                    else {
                        continue;
                    };
                    match kind {
                        "allow_once" if allow_once_id.is_none() => {
                            allow_once_id = Some(opt_id.to_string());
                        }
                        "allow_always" if allow_always_id.is_none() => {
                            allow_always_id = Some(opt_id.to_string());
                        }
                        "reject_once" => {
                            reject_once_id = Some(opt_id.to_string());
                        }
                        "reject_always" if reject_once_id.is_none() => {
                            reject_once_id = Some(opt_id.to_string());
                        }
                        _ => {}
                    }
                }
            }

            return AcpIncomingMessage::PermissionRequest {
                pending: AcpPendingPermission {
                    rpc_id_raw,
                    request_id: request_id.clone(),
                    allow_once_id,
                    allow_always_id,
                    reject_once_id,
                },
                event: StructuredSessionEvent::ApprovalRequest {
                    request_id,
                    command_or_tool,
                    reason,
                    resolved: false,
                },
            };
        }

        return AcpIncomingMessage::UnsupportedServerRequest {
            rpc_id_raw,
            method: method.to_string(),
        };
    }

    // 2. Response to client-initiated JSON-RPC request (`id` present, no `method`)
    if method_opt.is_none() {
        if let Some(req_id) = id_val_opt.and_then(|v| v.as_u64()) {
            let error = val
                .get("error")
                .filter(|v| !matches!(v, JsonValue::Null))
                .map(extract_rpc_error_message);
            let result = val
                .get("result")
                .filter(|v| !matches!(v, JsonValue::Null))
                .cloned();
            return AcpIncomingMessage::RpcResponse {
                id: req_id,
                result,
                error,
            };
        }
    }

    // 3. Server notification `session/update`
    if method_opt == Some("session/update") {
        let params = val.get("params");
        let session_id = params
            .and_then(|p| p.get("sessionId"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let Some(update) = params.and_then(|p| p.get("update")) else {
            return AcpIncomingMessage::SessionUpdate {
                session_id,
                events: Vec::new(),
            };
        };
        let update_kind = update
            .get("sessionUpdate")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let mut events = Vec::new();
        match update_kind {
            "agent_message_chunk" => {
                if let Some(text) = update.get("content").and_then(extract_content_text) {
                    if !text.is_empty() {
                        events.push(StructuredSessionEvent::AgentDelta { text });
                    }
                }
            }
            "agent_thought_chunk" => {
                if let Some(text) = update.get("content").and_then(extract_content_text) {
                    if !text.is_empty() {
                        events.push(StructuredSessionEvent::Thinking { text });
                    }
                }
            }
            "tool_call" => {
                let id = update
                    .get("toolCallId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let tool_name = update
                    .get("name")
                    .or_else(|| update.get("kind"))
                    .or_else(|| update.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let input_summary = update
                    .get("title")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| truncate_utf8_bytes(s.trim(), MAX_TOOL_INPUT_BYTES).to_string())
                    .unwrap_or_else(|| {
                        update
                            .get("rawInput")
                            .or_else(|| update.get("args"))
                            .map(|v| summarize_json_field(v, MAX_TOOL_INPUT_BYTES))
                            .unwrap_or_default()
                    });
                events.push(StructuredSessionEvent::ToolCall {
                    id,
                    tool_name,
                    input_summary,
                });
            }
            "tool_call_update" => {
                let status = update
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if matches!(status, "completed" | "failed" | "error") {
                    let tool_use_id = update
                        .get("toolCallId")
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .to_string();
                    let raw_output = update
                        .pointer("/rawOutput/output")
                        .and_then(|v| v.as_str())
                        .map(|s| truncate_utf8_bytes(s, MAX_TOOL_OUTPUT_BYTES).to_string())
                        .or_else(|| {
                            update
                                .get("rawOutput")
                                .filter(|v| !matches!(v, JsonValue::Null))
                                .map(|v| summarize_json_field(v, MAX_TOOL_OUTPUT_BYTES))
                        })
                        .or_else(|| {
                            update
                                .get("content")
                                .and_then(extract_content_text)
                                .map(|s| truncate_utf8_bytes(&s, MAX_TOOL_OUTPUT_BYTES).to_string())
                        })
                        .unwrap_or_default();
                    events.push(StructuredSessionEvent::ToolResult {
                        tool_use_id,
                        output: raw_output,
                        is_error: status != "completed",
                    });
                }
            }
            _ => {}
        }

        return AcpIncomingMessage::SessionUpdate { session_id, events };
    }

    AcpIncomingMessage::Ignored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_base64_and_model_thought_splitting() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"chiasma"), "Y2hpYXNtYQ==");

        assert_eq!(
            split_antigravity_model_and_thought(Some("gemini-3.8-flash-medium@low")),
            (Some("gemini-3.8-flash".to_string()), Some("low".to_string()))
        );
        assert_eq!(
            split_antigravity_model_and_thought(Some("gemini-4-neon@max")),
            (Some("gemini-4-neon".to_string()), Some("xhigh".to_string()))
        );
        assert_eq!(
            split_antigravity_model_and_thought(Some("gpt-oss-120b-medium@medium")),
            (
                Some("gpt-oss-120b-medium".to_string()),
                Some("medium".to_string())
            )
        );
        assert_eq!(
            split_antigravity_model_and_thought(Some("default")),
            (None, None)
        );

        assert_eq!(map_approval_mode_to_acp(Some("plan_only")), "plan");
        assert_eq!(map_approval_mode_to_acp(Some("full_auto")), "auto");
        assert_eq!(map_approval_mode_to_acp(Some("auto_approve")), "auto");
        assert_eq!(map_approval_mode_to_acp(Some("read_only")), "plan");
        assert_eq!(map_approval_mode_to_acp(Some("ask_permission")), "default");
        assert_eq!(map_approval_mode_to_acp(Some("auto_edit")), "accept-edits");
        assert_eq!(map_approval_mode_to_acp(None), "default");
    }

    #[test]
    fn plan_mode_auto_allows_permissions_only_for_unattended_runs() {
        assert!(auto_allows_permissions("auto", false));
        assert!(auto_allows_permissions("plan", true));
        assert!(!auto_allows_permissions("plan", false));
        assert!(!auto_allows_permissions("default", true));
        assert!(!auto_allows_permissions("accept-edits", true));
        assert!(is_unattended_approval("auto_approve"));
        assert!(is_unattended_approval(" full_auto "));
        assert!(is_unattended_approval("danger_full_access"));
        assert!(!is_unattended_approval("ask_permission"));
        assert!(!is_unattended_approval("plan_only"));
        assert!(!is_unattended_approval(""));
    }

    #[test]
    fn test_acp_builders_and_launch_command() {
        let cmd_nf = build_agy_acp_launch_command(
            "/usr/local/bin/agy",
            "/tmp/repo",
            HarnessMode::NativeFirst,
            &[],
        );
        assert_eq!(cmd_nf.args, vec!["acp"]);

        let cmd_strict = build_agy_acp_launch_command(
            "/usr/local/bin/agy",
            "/tmp/repo",
            HarnessMode::Strict,
            &[],
        );
        assert_eq!(
            cmd_strict.args,
            vec!["acp", "--include-default-customizations=false"]
        );

        let cmd_mcp_only = build_agy_acp_launch_command_with_mcp_scope(
            "/usr/local/bin/agy",
            "/tmp/repo",
            HarnessMode::NativeFirst,
            &[],
            true,
        );
        assert_eq!(
            cmd_mcp_only.args,
            vec!["acp", "--include-default-customizations=false"]
        );

        let mcp = [AcpMcpServerSpec {
            name: "chiasma".to_string(),
            command: "/tmp/bin/chiasma".to_string(),
            args: vec!["--mcp-stdio".to_string()],
            env: vec![("CHIASMA_FLAG".to_string(), "1".to_string())],
        }];
        let req_new = build_session_new_request(2, "/tmp/wt", &mcp, Some("Follow workspace rules"));
        let parsed = JsonValue::parse(&req_new).unwrap();
        assert_eq!(parsed.get("method").and_then(|v| v.as_str()), Some("session/new"));
        assert_eq!(
            parsed
                .pointer("/params/mcpServers/0/name")
                .and_then(|v| v.as_str()),
            Some("chiasma")
        );
        assert_eq!(
            parsed
                .pointer("/params/_meta/antigravity/systemPrompt/append")
                .and_then(|v| v.as_str()),
            Some("Follow workspace rules")
        );

        let req_res = build_session_resume_request(3, "ext-123", "/tmp/wt", &[]);
        assert!(req_res.contains(r#""method":"session/resume""#));
        assert!(req_res.contains(r#""sessionId":"ext-123""#));
        assert!(build_session_cancel_notification("ext-123")
            .contains(r#""method":"session/cancel""#));
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_parse_acp_incoming_updates_responses_and_permissions() {
        let resp = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"abc-123"}}"#,
        );
        assert!(matches!(
            resp,
            AcpIncomingMessage::RpcResponse {
                id: 2,
                result: Some(_),
                error: None
            }
        ));

        let err_resp = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32602,"message":"Invalid params","data":"bad model"}}"#,
        );
        match err_resp {
            AcpIncomingMessage::RpcResponse { id, error, .. } => {
                assert_eq!(id, 4);
                assert_eq!(error.as_deref(), Some("Invalid params: bad model"));
            }
            other => panic!("unexpected: {:?}", other),
        }

        let delta = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello"}}}}"#,
        );
        assert_eq!(
            delta,
            AcpIncomingMessage::SessionUpdate {
                session_id: "s1".to_string(),
                events: vec![StructuredSessionEvent::AgentDelta {
                    text: "Hello".to_string()
                }],
            }
        );

        let thought = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Thinking..."}}}}"#,
        );
        assert_eq!(
            thought,
            AcpIncomingMessage::SessionUpdate {
                session_id: "s1".to_string(),
                events: vec![StructuredSessionEvent::Thinking {
                    text: "Thinking...".to_string()
                }],
            }
        );

        let tc = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call","toolCallId":"call_1","name":"run_command","kind":"execute","title":"echo hi","rawInput":{"CommandLine":"echo hi"}}}}"#,
        );
        assert_eq!(
            tc,
            AcpIncomingMessage::SessionUpdate {
                session_id: "s1".to_string(),
                events: vec![StructuredSessionEvent::ToolCall {
                    id: "call_1".to_string(),
                    tool_name: "run_command".to_string(),
                    input_summary: "echo hi".to_string(),
                }],
            }
        );

        let tr_prog = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"in_progress"}}}"#,
        );
        assert_eq!(
            tr_prog,
            AcpIncomingMessage::SessionUpdate {
                session_id: "s1".to_string(),
                events: Vec::new(),
            }
        );

        let tr_done = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"completed","rawOutput":{"output":"OK"}}}}"#,
        );
        assert_eq!(
            tr_done,
            AcpIncomingMessage::SessionUpdate {
                session_id: "s1".to_string(),
                events: vec![StructuredSessionEvent::ToolResult {
                    tool_use_id: "call_1".to_string(),
                    output: "OK".to_string(),
                    is_error: false,
                }],
            }
        );

        // Numeric and string RPC IDs on permission requests
        let perm_num = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","id":77,"method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"title":"rm temp.txt","kind":"execute"},"options":[{"optionId":"opt-once","kind":"allow_once"},{"optionId":"opt-always","kind":"allow_always"},{"optionId":"opt-deny","kind":"reject_once"}]}}"#,
        );
        match perm_num {
            AcpIncomingMessage::PermissionRequest { pending, event } => {
                assert_eq!(pending.rpc_id_raw, "77");
                assert_eq!(pending.request_id, "acp-perm-77");
                assert_eq!(
                    build_permission_response(&pending, true, true),
                    r#"{"jsonrpc":"2.0","id":77,"result":{"outcome":{"outcome":"selected","optionId":"opt-always"}}}"#
                );
                assert_eq!(
                    build_permission_response(&pending, false, false),
                    r#"{"jsonrpc":"2.0","id":77,"result":{"outcome":{"outcome":"selected","optionId":"opt-deny"}}}"#
                );
                assert!(matches!(
                    event,
                    StructuredSessionEvent::ApprovalRequest { .. }
                ));
            }
            other => panic!("unexpected: {:?}", other),
        }

        let perm_str = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","id":"req-9","method":"session/request_permission","params":{"toolCall":{"kind":"edit"},"options":[{"optionId":"yes","kind":"allow_once"}]}}"#,
        );
        match perm_str {
            AcpIncomingMessage::PermissionRequest { pending, .. } => {
                assert_eq!(pending.rpc_id_raw, r#""req-9""#);
                assert_eq!(
                    build_permission_response(&pending, true, false),
                    r#"{"jsonrpc":"2.0","id":"req-9","result":{"outcome":{"outcome":"selected","optionId":"yes"}}}"#
                );
            }
            other => panic!("unexpected: {:?}", other),
        }

        let unsupported = parse_acp_incoming_line(
            r#"{"jsonrpc":"2.0","id":15,"method":"fs/read_text_file","params":{"path":"/etc/hosts"}}"#,
        );
        assert_eq!(
            unsupported,
            AcpIncomingMessage::UnsupportedServerRequest {
                rpc_id_raw: "15".to_string(),
                method: "fs/read_text_file".to_string(),
            }
        );
    }
}
