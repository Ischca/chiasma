pub mod browser;
pub mod chia;
pub mod chia_bots;
pub mod chia_chat;
pub mod chia_growth;
pub mod chia_karte;
pub mod chia_operations;
mod cli_llm;
pub mod connectivity;
pub mod context_spine_store;
pub mod goals;
#[cfg(test)]
mod image_attachment_tests;
mod harness_sync;
pub mod metrics_cli;
pub mod orchestrator;
pub mod projects;
pub mod reply_polish_cache;
pub mod provider_accounts;
pub mod provider_accounts_api;
mod provider_launch;
pub mod providers;
pub mod pty;
pub mod resident_agent;
pub mod resident_pr;
pub mod server;
pub mod session_links;
pub mod session_proposals;
mod subagents;
mod verification;
mod workspace_store;

pub use context_spine_store::{ContextSpineStore, ModelCooldownEntry};
use std::sync::Arc;
use workspace_store::{CachedWorkspaceSnapshot, WorkspaceMetadataCache};

use agent_kanban_core::{
    acp::{self, AcpPromptConfig},
    adapters::{
        antigravity::AntigravityAdapter, attachments, claude::ClaudeCodeAdapter, codex::CodexAdapter,
        github::GitHubIssuesAdapter, AgentAdapter, AgentLaunchCommand, IssueTrackerAdapter,
        SessionLaunchOptions,
    },
    atomic_write_string,
    context_spine::HarnessCrossCompiler,
    create_demo_board, create_empty_board,
    harness2::{
        CompressedSessionCapsule, Harness2Engine, HarnessComponentEntry, HarnessComponentKind,
        HarnessLesson, HarnessProfile, HarnessWorktreeVerificationResult,
        PreparedPpcRun, ProposeProbeComposeResult, SelfHealingJob, SelfHealingPrEngine,
        SemanticSessionArchiver,
    },
    json::{escape_json_str, JsonValue},
    lock_or_recover,
    mcp::{AgentToolRegistry, KanbanMcpServer, McpToolDefinition},
    models::{
        AgentKind, AgentSession, ColumnId, HarnessMode, KanbanBoard, SessionMode, SessionStatus,
        StructuredSessionEvent, WorktreeInfo,
    },
    now_iso8601_utc,
    pipeline::{CrossAgentHandoffBundle, PipelineEngine},
    runner::{
        AgentToolchainProbe, LiveProcessRunner, MasterModelCatalogEntry, SessionOrigin,
        SessionStreamSnapshot, SessionStreamSnapshotWithSeq, ToolchainStatus,
    },
    worktree::WorktreeManager,
};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn build_snapshot_recovery_context(snapshot: &SessionStreamSnapshot) -> String {
    let mut excerpts = Vec::new();
    let mut delta = String::new();
    let push = |out: &mut Vec<String>, speaker: &str, text: &str, limit| {
        let text = text.trim();
        if !text.is_empty() {
            out.push(format!(
                "- [{speaker}] {}",
                text.chars().take(limit).collect::<String>()
            ));
        }
    };
    for event in snapshot.events.iter().rev().take(24).rev() {
        match event {
            StructuredSessionEvent::AgentDelta { text } => delta.push_str(text),
            StructuredSessionEvent::AgentMessage { text } => {
                // Streamed chunks and their complete message describe the same reply.
                if delta.trim().is_empty() || !text.trim().ends_with(delta.trim()) {
                    push(&mut excerpts, "Assistant", &delta, 400);
                }
                delta.clear();
                push(&mut excerpts, "Assistant", text, 400);
            }
            StructuredSessionEvent::ToolCall { tool_name, input_summary, .. } => {
                push(&mut excerpts, "Assistant", &delta, 400);
                delta.clear();
                push(&mut excerpts, "Tool", &format!("{tool_name} {input_summary}"), 300);
            }
            StructuredSessionEvent::SystemInit { .. }
            | StructuredSessionEvent::TurnCompleted { .. }
            | StructuredSessionEvent::TurnFailed { .. } => {
                push(&mut excerpts, "Assistant", &delta, 400);
                delta.clear();
            }
            _ => {}
        }
    }
    push(&mut excerpts, "Assistant", &delta, 400);
    if excerpts.is_empty() {
        for raw in snapshot.raw_lines.iter().rev().take(6).rev() {
            push(&mut excerpts, "Output", raw, 300);
        }
    }
    if excerpts.is_empty() {
        String::new()
    } else {
        format!(
            "## Prior Session History (Multi-Turn Continuity)\n{}\n\n",
            excerpts.join("\n")
        )
    }
}

fn generate_auth_token() -> String {
    if let Some(t) = agent_kanban_core::env_config::read_env_non_empty("CHIASMA_AUTH_TOKEN") {
        if t.len() >= 16 {
            return t;
        }
    }
    let mut bytes = [0u8; 24];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok();
    if !ok {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        let pid = std::process::id() as u128;
        let mut x = nanos ^ pid.wrapping_mul(0x517c_c1b7_2722_0a95);
        for b in &mut bytes {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            *b = ((x >> 56) & 0xff) as u8;
        }
    }
    let mut hex = String::with_capacity(48);
    for b in bytes {
        hex.push_str(&format!("{:02x}", b));
    }
    hex
}

pub(crate) fn is_ephemeral_test_repo(repo_path: &str) -> bool {
    cfg!(test) || projects::is_ephemeral_repo_path(repo_path)
}

fn write_secret_file(path: &Path, content: &str) {
    if atomic_write_string(path, content).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
}

// A WebView can reconnect after a turn starts but before it saved the launch receipt.
#[derive(Default)]
struct DirectTurnReceipt {
    request: String,
    response: String,
    in_flight: Option<String>,
    generation: u64,
}

type DirectTurnSlot = std::sync::Arc<Mutex<DirectTurnReceipt>>;

#[derive(Clone)]
pub(crate) struct SubagentExecutionEntry {
    pub path: PathBuf,
    pub sid: String,
    pub parent_session_id: Option<String>,
    pub cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub finished: bool,
}

pub(crate) fn kill_child_process_group(child: &mut std::process::Child) {
    let pid = child.id();
    #[cfg(unix)]
    #[expect(
        unsafe_code,
        reason = "POSIX kill(2) で子プロセスグループへ SIGTERM/SIGKILL を送信するため"
    )]
    unsafe {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let pgid = -(pid as i32);
        let _ = kill(pgid, 15); // SIGTERM
        let _ = child.kill();
        let _ = kill(pgid, 9); // SIGKILL
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        let _ = child.kill();
    }
    let _ = child.wait();
}

static LIVE_SESSION_SEQ: AtomicU64 = AtomicU64::new(1);


pub(crate) fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}


#[derive(Clone, Debug)]
pub struct SessionProjectOrigin {
    pub project_id: String,
    pub space_id: String,
    pub storage_root: String,
    pub repo_path: String,
}

#[derive(Clone, Debug)]
pub struct ProjectActivitySnapshot {
    pub project_id: String,
    pub space_id: String,
    pub running_count: u32,
    pub awaiting_approval_count: u32,
    pub running_session_ids: Vec<String>,
}

/// Shared application state managed by the desktop host.
/// Orchestrates Kanban state, isolated Git worktrees, Harness² profile, unified Tool/Skill Registry, PTY terminals, and live background agent processes.
#[derive(Debug, Clone)]
pub enum McpBoardMutationKind {
    MoveCard {
        card_id: String,
        column: String,
    },
    ToggleSubtask {
        card_id: String,
        subtask_id: String,
        completed: bool,
    },
    SpawnedSubagent {
        session_id: String,
        parent_session_id: String,
        title: String,
        prompt: String,
        agent: String,
        model: String,
        branch: String,
        worktree_path: String,
    },
    /// The session's own AI added or removed an Issue / PR link.
    SessionLink(session_links::SessionLinkChange),
    /// A session's AI or the orchestrator reviewer proposed starting a separate session.
    SessionProposal(session_proposals::SessionProposal),
    /// Built-in Chia coordinator activity state transitioned (for prompt UI refresh).
    ChiaActivityUpdated { phase: String },
}

#[derive(Debug, Clone)]
pub struct McpBoardMutation {
    pub rev: u64,
    pub kind: McpBoardMutationKind,
}

pub struct DesktopAppState {
    pub(crate) boot_repo_path: String,
    pub active_repo_path: Mutex<String>,
    pub repo_generation: AtomicU64,
    pub bridge_port: std::sync::atomic::AtomicU16,
    pub remote_access_enabled: std::sync::atomic::AtomicBool,
    pub auth_token: String,
    pub state_io_lock: Mutex<()>,
    pub(crate) workspace_metadata: Mutex<WorkspaceMetadataCache>,
    pub(crate) workspace_state_cache:
        Mutex<std::collections::VecDeque<(String, CachedWorkspaceSnapshot)>>,
    pub(crate) session_log_hashes: Mutex<std::collections::HashMap<(String, String), (usize, u64)>>,
    pub(crate) global_subagent_override: Mutex<Option<subagents::SubagentOverrides>>,
    last_direct_handoff_ts: Mutex<std::collections::HashMap<String, u64>>,
    direct_turn_ids: Mutex<std::collections::HashMap<String, String>>,
    session_approval_modes: Mutex<std::collections::HashMap<String, String>>,
    direct_turns: Mutex<std::collections::VecDeque<((String, String), DirectTurnSlot)>>,
    recorded_direct_turns: Mutex<std::collections::HashMap<String, (u32, u64)>>,
    pub model_cooldowns: Mutex<std::collections::BTreeMap<String, ModelCooldownEntry>>,
    /// プロバイダーの既定ディレクトリの差し替え（テスト専用。本番は常に `None`）。
    pub provider_default_dirs: Mutex<Option<provider_accounts::DefaultDirs>>,
    pub context_spine: Mutex<ContextSpineStore>,
    pub(crate) context_spine_io_lock: Mutex<()>,
    pub project_registry: Mutex<projects::ProjectRegistryStore>,
    pub session_project_origins: Mutex<std::collections::HashMap<String, SessionProjectOrigin>>,
    pub background_spines: Mutex<std::collections::HashMap<String, ContextSpineStore>>,
    pub background_goals: Mutex<std::collections::HashMap<String, std::sync::Arc<goals::GoalStore>>>,
    pub background_orchestrators:
        Mutex<std::collections::HashMap<String, std::sync::Arc<orchestrator::OrchestratorStore>>>,
    pub resident_agent: Mutex<resident_agent::ResidentAgentManager>,
    pub board: Mutex<KanbanBoard>,
    pub mcp_board_mutations: Mutex<(u64, Vec<McpBoardMutation>)>,
    pub harness_profile: Mutex<HarnessProfile>,
    pub tool_registry: Mutex<AgentToolRegistry>,
    pub chrome_browser: Mutex<browser::IsolatedChromeManager>,
    pub compressed_capsules: Mutex<Vec<CompressedSessionCapsule>>,
    pub cached_model_catalog: Mutex<(Vec<MasterModelCatalogEntry>, Vec<String>)>,
    pub cached_cli_fingerprint: Mutex<Vec<(String, Option<String>, Option<u64>)>>,
    pub pty_manager: pty::PtyManager,
    pub runner: LiveProcessRunner,
    pub toolchains: Mutex<Vec<ToolchainStatus>>,
    pub provider_statuses: Mutex<(Option<Instant>, Vec<providers::ProviderAuthQuotaStatus>)>,
    provider_probe_lock: Mutex<()>,
    pub(crate) tick_wakeup: Arc<(Mutex<bool>, std::sync::Condvar)>,
    pub(crate) verification_coordinator: Arc<verification::VerificationCoordinator>,
    pub(crate) subagent_executions: Mutex<std::collections::HashMap<String, SubagentExecutionEntry>>,
    pub goals: goals::GoalStore,
    pub orchestrator: orchestrator::OrchestratorStore,
}

impl DesktopAppState {
    pub fn record_mcp_board_mutation(&self, kind: McpBoardMutationKind) -> u64 {
        let rev = {
            let mut guard = lock_or_recover(&self.mcp_board_mutations);
            guard.0 += 1;
            let next_rev = guard.0;
            guard.1.push(McpBoardMutation {
                rev: next_rev,
                kind: kind.clone(),
            });
            if guard.1.len() > 128 {
                let drop_n = guard.1.len() - 128;
                guard.1.drain(0..drop_n);
            }
            next_rev
        };
        match &kind {
            McpBoardMutationKind::SessionLink(change) => self.patch_workspace_state_session_link(change),
            McpBoardMutationKind::SessionProposal(p) => self.patch_workspace_state_session_proposal(p),
            _ => self.patch_workspace_state_board_mutation(&kind),
        }
        rev
    }

    fn patch_workspace_state_board_mutation(&self, kind: &McpBoardMutationKind) {
        let (card_id, move_col, toggle_pair) = match kind {
            McpBoardMutationKind::MoveCard { card_id, column } => {
                (card_id.as_str(), Some(column.as_str()), None)
            }
            McpBoardMutationKind::ToggleSubtask {
                card_id,
                subtask_id,
                completed,
            } => (card_id.as_str(), None, Some((subtask_id.as_str(), *completed))),
            McpBoardMutationKind::SpawnedSubagent { .. }
            | McpBoardMutationKind::SessionLink(_)
            | McpBoardMutationKind::SessionProposal(_)
            | McpBoardMutationKind::ChiaActivityUpdated { .. } => return,
        };
        let stage_label = move_col.map(|c| match c {
            "done" => "完了",
            "in_review" => "PR・検証中",
            "in_progress" => "実装中",
            _ => "未着手",
        });
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        let Ok(Some((_, mut parsed))) = self.read_workspace_state_for_repo_cached(&io_guard, &repo)
        else {
            return;
        };
        let mut changed = false;
        if let Some(JsonValue::Array(ref mut epics)) =
            parsed.as_object_mut().and_then(|m| m.get_mut("epics"))
        {
            for epic in epics.iter_mut() {
                if let Some(JsonValue::Array(ref mut items)) =
                    epic.as_object_mut().and_then(|m| m.get_mut("items"))
                {
                    for item in items.iter_mut() {
                        let matches_card = item.get("id").and_then(JsonValue::as_str) == Some(card_id);
                        if !matches_card {
                            continue;
                        }
                        if let Some(st) = stage_label {
                            if let Some(obj) = item.as_object_mut() {
                                obj.insert("stage".to_string(), JsonValue::Str(st.to_string()));
                                changed = true;
                            }
                        }
                        if let Some((sid, done)) = toggle_pair {
                            if let Some(JsonValue::Array(ref mut subs)) =
                                item.as_object_mut().and_then(|m| m.get_mut("subtasks"))
                            {
                                for sub in subs.iter_mut() {
                                    if sub.get("id").and_then(JsonValue::as_str) == Some(sid) {
                                        if let Some(sobj) = sub.as_object_mut() {
                                            sobj.insert("completed".to_string(), JsonValue::Bool(done));
                                            changed = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if changed {
            let raw = parsed.to_json_string();
            let path_str = Self::state_file_path_for_repo(&repo);
            if atomic_write_string(Path::new(&path_str), &raw).is_ok() {
                self.store_workspace_state_cache_locked(&repo, &raw, &parsed);
                self.update_workspace_metadata_locked(&repo, Some(&parsed), None);
            }
        }
    }

    pub fn set_bridge_port(&self, port: u16) {
        self.bridge_port.store(port, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn is_remote_access_enabled(&self) -> bool {
        self.remote_access_enabled
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_remote_access_enabled(&self, enabled: bool) {
        self.remote_access_enabled
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn configured_remote_access_enabled(&self) -> bool {
        let raw = self.load_global_settings_json();
        JsonValue::parse(&raw)
            .ok()
            .and_then(|v| v.get("remoteAccessEnabled").and_then(JsonValue::as_bool))
            .unwrap_or(false)
    }

    pub fn set_configured_remote_access_enabled(&self, enabled: bool) -> Result<(), String> {
        let raw = self.load_global_settings_json();
        let mut map = JsonValue::parse(&raw)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        map.insert("remoteAccessEnabled".to_string(), JsonValue::Bool(enabled));
        self.save_global_settings_json(&JsonValue::Object(map).to_json_string())
    }

    pub fn detect_remote_status_json(&self, include_token: bool) -> String {
        let port = self.bridge_port_number();
        let active_now = self.is_remote_access_enabled();
        let configured = self.configured_remote_access_enabled();
        let mut tailscale_ip: Option<String> = None;
        let mut lan_ips: Vec<String> = Vec::new();
        let cmd = std::process::Command::new("ifconfig");
        if let Ok(out) = agent_kanban_core::run_command_bounded(
            cmd,
            std::time::Duration::from_secs(2),
            128 * 1024,
        ) {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("inet ") {
                    let ip = rest.split_whitespace().next().unwrap_or("");
                    if ip.is_empty() || ip == "127.0.0.1" {
                        continue;
                    }
                    let octets: Vec<u8> = ip.split('.').filter_map(|p| p.parse::<u8>().ok()).collect();
                    if octets.len() == 4 {
                        if octets[0] == 100 && (64..=127).contains(&octets[1]) {
                            if tailscale_ip.is_none() {
                                tailscale_ip = Some(ip.to_string());
                            }
                        } else if ((octets[0] == 192 && octets[1] == 168)
                            || octets[0] == 10
                            || (octets[0] == 172 && (16..=31).contains(&octets[1])))
                            && !lan_ips.iter().any(|x| x == ip)
                        {
                            lan_ips.push(ip.to_string());
                        }
                    }
                }
            }
        }
        let mut endpoints: Vec<String> = Vec::new();
        let mut pairing_uris: Vec<String> = Vec::new();
        if let Some(ref ts) = tailscale_ip {
            endpoints.push(format!("http://{}:{}", ts, port));
            if include_token {
                pairing_uris.push(format!(
                    "chiasma-companion://pair?host={}&port={}&token={}",
                    ts, port, self.auth_token
                ));
            }
        }
        for lan in &lan_ips {
            endpoints.push(format!("http://{}:{}", lan, port));
            if include_token {
                pairing_uris.push(format!(
                    "chiasma-companion://pair?host={}&port={}&token={}",
                    lan, port, self.auth_token
                ));
            }
        }
        let lan_json: Vec<String> = lan_ips
            .iter()
            .map(|ip| format!("\"{}\"", escape_json_str(ip)))
            .collect();
        let endpoints_json: Vec<String> = endpoints
            .iter()
            .map(|u| format!("\"{}\"", escape_json_str(u)))
            .collect();
        let uris_json: Vec<String> = pairing_uris
            .iter()
            .map(|u| format!("\"{}\"", escape_json_str(u)))
            .collect();
        format!(
            r#"{{"status":"ok","mode":"companion_api_only","webUiRemoteBlocked":true,"protocolVersion":1,"activeNow":{},"configuredForNextLaunch":{},"bindHost":"{}","port":{},"tailscaleIp":{},"lanIps":[{}],"endpoints":[{}],"pairingUris":[{}]}}"#,
            active_now,
            configured,
            if active_now { "0.0.0.0" } else { "127.0.0.1" },
            port,
            tailscale_ip
                .as_ref()
                .map(|s| format!("\"{}\"", escape_json_str(s)))
                .unwrap_or_else(|| "null".to_string()),
            lan_json.join(","),
            endpoints_json.join(","),
            uris_json.join(",")
        )
    }

    pub(crate) fn bridge_port_number(&self) -> u16 {
        let port = self.bridge_port.load(std::sync::atomic::Ordering::Relaxed);
        if port != 0 {
            return port;
        }
        agent_kanban_core::env_config::BridgeEnvConfig::from_env()
            .explicit_port
            .unwrap_or(43110)
    }

    pub(crate) fn set_session_approval_mode(&self, session_id: &str, approval_mode: &str) {
        let trimmed = approval_mode.trim();
        if session_id.trim().is_empty() || trimmed.is_empty() {
            return;
        }
        lock_or_recover(&self.session_approval_modes)
            .insert(session_id.to_string(), trimmed.to_string());
    }

    fn normalize_trusted_approval_mode(raw: &str) -> Option<&'static str> {
        match raw.trim() {
            "ask_permission" => Some("ask_permission"),
            "auto_approve" => Some("auto_approve"),
            "full_auto" => Some("full_auto"),
            "plan_only" => Some("plan_only"),
            "read_only" => Some("read_only"),
            "danger_full_access" => Some("danger_full_access"),
            _ => None,
        }
    }

    fn saved_session_approval_mode(&self, session_id: &str) -> Option<&'static str> {
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        let parsed = self
            .read_workspace_state_for_repo_cached(&io_guard, &repo)
            .ok()
            .flatten()
            .map(|(_, parsed)| parsed)?;
        drop(io_guard);

        let find_in_items = |items: &[JsonValue]| -> Option<&'static str> {
            items
                .iter()
                .find(|item| item.get("id").and_then(JsonValue::as_str) == Some(session_id))
                .and_then(|item| item.get("approvalMode").and_then(JsonValue::as_str))
                .and_then(Self::normalize_trusted_approval_mode)
        };

        if let Some(mode) = parsed
            .get("quickSessions")
            .and_then(JsonValue::as_array)
            .and_then(find_in_items)
        {
            return Some(mode);
        }

        parsed
            .get("epics")
            .and_then(JsonValue::as_array)
            .and_then(|epics| {
                epics.iter().find_map(|epic| {
                    epic.get("items")
                        .and_then(JsonValue::as_array)
                        .and_then(find_in_items)
                })
            })
    }

    pub(crate) fn resolve_effective_approval_mode(
        &self,
        explicit: Option<&str>,
        session_id: Option<&str>,
        _cwd: Option<&str>,
        orchestrator_approval: Option<&str>,
    ) -> String {
        if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            return Self::normalize_trusted_approval_mode(raw)
                .unwrap_or("ask_permission")
                .to_string();
        }
        if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(mode) = lock_or_recover(&self.session_approval_modes)
                .get(sid)
                .and_then(|s| Self::normalize_trusted_approval_mode(s))
            {
                return mode.to_string();
            }
            if let Some(mode) = orchestrator_approval
                .and_then(Self::normalize_trusted_approval_mode)
            {
                return mode.to_string();
            }
            if let Some(mode) = self.saved_session_approval_mode(sid) {
                return mode.to_string();
            }
        }
        let active_repo = self.current_repo_path();
        if let Some(mode) = lock_or_recover(&self.project_registry)
            .projects
            .iter()
            .find(|p| p.primary_repo_path.as_deref() == Some(active_repo.as_str()))
            .and_then(|p| p.default_approval_mode.as_deref())
            .and_then(Self::normalize_trusted_approval_mode)
        {
            return mode.to_string();
        }
        "ask_permission".to_string()
    }

    pub(crate) fn set_direct_turn_id(&self, session_id: &str, turn_id: &str) {
        let mut map = lock_or_recover(&self.direct_turn_ids);
        if turn_id.trim().is_empty() {
            map.remove(session_id);
        } else {
            map.insert(session_id.to_string(), turn_id.trim().to_string());
        }
    }

    pub(crate) fn notify_tick(&self) {
        let (lock, cvar) = &*self.tick_wakeup;
        let mut pending = lock_or_recover(lock);
        *pending = true;
        cvar.notify_one();
    }

    pub(crate) fn provision_worktree_skills_and_deps(
        repo_root: &Path,
        wt_root: &Path,
        mgr: &WorktreeManager,
        dep_strategy: &str,
    ) {
        if !wt_root.exists() {
            return;
        }
        #[cfg(unix)]
        {
            if repo_root.exists() && repo_root != wt_root {
                for rel_dir in [
                    ".agents/skills",
                    ".claude/skills",
                    ".codex/skills",
                    ".claude/agents",
                    ".agents/agents",
                    ".codex/agents",
                ] {
                    let src_dir = repo_root.join(rel_dir);
                    let dst_dir = wt_root.join(rel_dir);
                    if src_dir.is_dir() && !dst_dir.exists() {
                        if let Some(parent) = dst_dir.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        if let Ok(canon_src) = fs::canonicalize(&src_dir) {
                            let _ = std::os::unix::fs::symlink(canon_src, dst_dir);
                        }
                    }
                }
            }
        }
        if dep_strategy != "skip" && repo_root != wt_root {
            let _ = mgr.provision_worktree_dependencies(wt_root, dep_strategy);
        }
    }

    pub(crate) fn reconcile_completed_direct_sessions(&self) {
        let sids: Vec<String> = {
            let map = lock_or_recover(&self.direct_turn_ids);
            map.keys().cloned().collect()
        };
        for sid in sids {
            if let Some(snap_seq) = self.runner.snapshot_with_seq(&sid) {
                let snap = &snap_seq.snapshot;
                if snap.origin == SessionOrigin::Direct
                    && matches!(
                        snap.status,
                        SessionStatus::Completed | SessionStatus::Failed
                    )
                {
                    self.orchestrator.reconcile_direct_turn_finished(&sid);
                    self.reconcile_direct_turn_spine(&sid, snap, snap_seq.base_event_seq);
                }
            }
        }
    }
    fn direct_turn_slot(&self, session_id: &str) -> DirectTurnSlot {
        let key = (self.current_repo_path(), session_id.to_owned());
        let mut slots = lock_or_recover(&self.direct_turns);
        let slot = slots.iter().position(|(id, _)| id == &key)
            .and_then(|index| slots.remove(index))
            .map(|(_, slot)| slot)
            .unwrap_or_default();
        if slots.len() >= 64 {
            if let Some(index) = slots.iter().position(|(_, slot)| std::sync::Arc::strong_count(slot) == 1) {
                slots.remove(index);
            }
        }
        slots.push_back((key, slot.clone()));
        slot
    }

    pub fn new(repo_path: &str) -> Self {
        let explicit_workspace_override =
            agent_kanban_core::env_config::read_env_non_empty("CHIASMA_WORKSPACE_ROOT").is_some();
        Self::with_workspace_override(repo_path, explicit_workspace_override)
    }

    /// `explicit_workspace_override` が真なら、起動リポジトリを有効なプロジェクトにする。
    /// Chiasma のセッションは `CHIASMA_WORKSPACE_ROOT` を継承するので、テストはこの値を明示して環境に左右されないようにする。
    pub(crate) fn with_workspace_override(repo_path: &str, explicit_workspace_override: bool) -> Self {
        let resolved_boot = projects::resolve_project_repo_root(repo_path);
        let boot_repo = if resolved_boot.is_empty() {
            repo_path.to_string()
        } else {
            resolved_boot
        };
        if cfg!(test) && !projects::is_non_project_boot_path(&boot_repo) {
            let _ = fs::create_dir_all(Path::new(&boot_repo).join(".chiasma"));
        }
        let chiasma_home = projects::resolve_chiasma_home_dir(&boot_repo, &boot_repo);
        let mut project_registry =
            projects::ProjectRegistryStore::load_or_bootstrap(&chiasma_home, &boot_repo);
        if explicit_workspace_override
            && !projects::is_non_project_boot_path(&boot_repo)
            && Path::new(&boot_repo).is_dir()
        {
            project_registry.ensure_project_for_repo(&boot_repo);
            let _ = project_registry.save(&chiasma_home);
        }
        let effective_repo = project_registry
            .active_project()
            .map(|p| projects::ProjectRegistryStore::storage_root_for_project(&chiasma_home, p))
            .unwrap_or_else(|| boot_repo.clone());
        if Path::new(&effective_repo).is_dir() {
            let chiasma_dir = Path::new(&effective_repo).join(".chiasma");
            let _ = fs::create_dir_all(&chiasma_dir);
        }

        let board = create_empty_board(&effective_repo);
        let repo_name = board.project_name.clone();
        let toolchains = AgentToolchainProbe::detect_all();
        let cua_bin = toolchains
            .iter()
            .find(|t| t.id == "cua_driver")
            .and_then(|t| t.binary_path.clone())
            .unwrap_or_else(|| "cua-driver".to_string());
        let cli_fingerprint = agent_kanban_core::runner::compute_cli_fingerprint(&toolchains);
        let model_catalog = AgentToolchainProbe::resolve_environment_model_catalog(&toolchains);
        let l1_cooldowns = Self::load_l1_cooldowns_from_path(&Self::cooldowns_file_path_for(
            &boot_repo,
            &effective_repo,
        ));

        let resident_mgr = resident_agent::ResidentAgentManager::load(&chiasma_home);
        let state = Self {
            boot_repo_path: boot_repo,
            active_repo_path: Mutex::new(effective_repo.clone()),
            repo_generation: AtomicU64::new(1),
            bridge_port: std::sync::atomic::AtomicU16::new(0),
            remote_access_enabled: std::sync::atomic::AtomicBool::new(
                agent_kanban_core::env_config::is_remote_access_env()
                    || agent_kanban_core::env_config::read_env_non_empty("CHIASMA_BIND_HOST")
                        .is_some_and(|h| h != "127.0.0.1"),
            ),
            auth_token: generate_auth_token(),
            state_io_lock: Mutex::new(()),
            workspace_metadata: Mutex::new(WorkspaceMetadataCache {
                repo: effective_repo.clone(),
                ..Default::default()
            }),
            workspace_state_cache: Mutex::new(std::collections::VecDeque::new()),
            session_log_hashes: Mutex::new(std::collections::HashMap::new()),
            global_subagent_override: Mutex::new(None),
            last_direct_handoff_ts: Mutex::new(std::collections::HashMap::new()),
            direct_turn_ids: Mutex::new(std::collections::HashMap::new()),
            session_approval_modes: Mutex::new(std::collections::HashMap::new()),
            direct_turns: Mutex::default(),
            recorded_direct_turns: Mutex::new(std::collections::HashMap::new()),
            model_cooldowns: Mutex::new(l1_cooldowns),
            provider_default_dirs: Mutex::new(None),
            context_spine: Mutex::new(ContextSpineStore::load_from_repo(&effective_repo)),
            context_spine_io_lock: Mutex::new(()),
            project_registry: Mutex::new(project_registry),
            session_project_origins: Mutex::new(std::collections::HashMap::new()),
            background_spines: Mutex::new(std::collections::HashMap::new()),
            background_goals: Mutex::new(std::collections::HashMap::new()),
            background_orchestrators: Mutex::new(std::collections::HashMap::new()),
            resident_agent: Mutex::new(resident_mgr),
            board: Mutex::new(board),
            mcp_board_mutations: Mutex::new((0, Vec::new())),
            harness_profile: Mutex::new(HarnessProfile::auto_profile_repo(
                Path::new(&effective_repo),
                &repo_name,
            )),
            tool_registry: Mutex::new(AgentToolRegistry::default_with_discovery(
                &effective_repo,
                &cua_bin,
            )),
            chrome_browser: Mutex::new(browser::IsolatedChromeManager::new(&effective_repo)),
            compressed_capsules: Mutex::new(Vec::new()),
            cached_model_catalog: Mutex::new(model_catalog),
            cached_cli_fingerprint: Mutex::new(cli_fingerprint),
            pty_manager: pty::PtyManager::new(),
            runner: LiveProcessRunner::new(),
            toolchains: Mutex::new(toolchains),
            provider_statuses: Mutex::new((None, Vec::new())),
            provider_probe_lock: Mutex::new(()),
            tick_wakeup: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
            verification_coordinator: Arc::new(verification::VerificationCoordinator::new()),
            subagent_executions: Mutex::new(std::collections::HashMap::new()),
            goals: goals::GoalStore::new(&effective_repo),
            orchestrator: orchestrator::OrchestratorStore::new(&effective_repo),
        };
        state.runner.set_wakeup_notifier(Arc::clone(&state.tick_wakeup));
        let _ = state.load_workspace_state_json();
        state.load_repo_tiers_if_newer(&effective_repo);
        state
    }

    pub fn new_demo(repo_path: &str) -> Self {
        let chiasma_dir = format!("{}/.chiasma", repo_path);
        let _ = fs::create_dir_all(&chiasma_dir);
        let board = create_demo_board(repo_path);
        let repo_name = board.project_name.clone();
        let toolchains = AgentToolchainProbe::detect_all();
        let cua_bin = toolchains
            .iter()
            .find(|t| t.id == "cua_driver")
            .and_then(|t| t.binary_path.clone())
            .unwrap_or_else(|| "cua-driver".to_string());
        let cli_fingerprint = agent_kanban_core::runner::compute_cli_fingerprint(&toolchains);
        let model_catalog = AgentToolchainProbe::resolve_environment_model_catalog(&toolchains);
        let l1_cooldowns = Self::load_l1_cooldowns_from_path(&Self::cooldowns_file_path_for(
            repo_path, repo_path,
        ));

        let chiasma_home = projects::resolve_chiasma_home_dir(repo_path, repo_path);
        let project_registry = projects::ProjectRegistryStore::load_or_bootstrap(&chiasma_home, repo_path);

        let state = Self {
            boot_repo_path: repo_path.to_string(),
            active_repo_path: Mutex::new(repo_path.to_string()),
            repo_generation: AtomicU64::new(1),
            bridge_port: std::sync::atomic::AtomicU16::new(0),
            remote_access_enabled: std::sync::atomic::AtomicBool::new(
                agent_kanban_core::env_config::is_remote_access_env()
                    || agent_kanban_core::env_config::read_env_non_empty("CHIASMA_BIND_HOST")
                        .is_some_and(|h| h != "127.0.0.1"),
            ),
            auth_token: generate_auth_token(),
            state_io_lock: Mutex::new(()),
            workspace_metadata: Mutex::new(WorkspaceMetadataCache {
                repo: repo_path.to_string(),
                loaded: true,
                ..Default::default()
            }),
            workspace_state_cache: Mutex::new(std::collections::VecDeque::new()),
            session_log_hashes: Mutex::new(std::collections::HashMap::new()),
            global_subagent_override: Mutex::new(None),
            last_direct_handoff_ts: Mutex::new(std::collections::HashMap::new()),
            direct_turn_ids: Mutex::new(std::collections::HashMap::new()),
            session_approval_modes: Mutex::new(std::collections::HashMap::new()),
            direct_turns: Mutex::default(),
            recorded_direct_turns: Mutex::new(std::collections::HashMap::new()),
            model_cooldowns: Mutex::new(l1_cooldowns),
            provider_default_dirs: Mutex::new(None),
            context_spine: Mutex::new(ContextSpineStore::load_from_repo(repo_path)),
            context_spine_io_lock: Mutex::new(()),
            project_registry: Mutex::new(project_registry),
            session_project_origins: Mutex::new(std::collections::HashMap::new()),
            background_spines: Mutex::new(std::collections::HashMap::new()),
            background_goals: Mutex::new(std::collections::HashMap::new()),
            background_orchestrators: Mutex::new(std::collections::HashMap::new()),
            resident_agent: Mutex::new(resident_agent::ResidentAgentManager::load(&chiasma_home)),
            board: Mutex::new(board),
            mcp_board_mutations: Mutex::new((0, Vec::new())),
            harness_profile: Mutex::new(HarnessProfile::auto_profile_repo(
                Path::new(repo_path),
                &repo_name,
            )),
            tool_registry: Mutex::new(AgentToolRegistry::default_with_discovery(
                repo_path, &cua_bin,
            )),
            chrome_browser: Mutex::new(browser::IsolatedChromeManager::new(repo_path)),
            compressed_capsules: Mutex::new(Vec::new()),
            cached_model_catalog: Mutex::new(model_catalog),
            cached_cli_fingerprint: Mutex::new(cli_fingerprint),
            pty_manager: pty::PtyManager::new(),
            runner: LiveProcessRunner::new(),
            toolchains: Mutex::new(toolchains),
            provider_statuses: Mutex::new((None, Vec::new())),
            provider_probe_lock: Mutex::new(()),
            tick_wakeup: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
            verification_coordinator: Arc::new(verification::VerificationCoordinator::new()),
            subagent_executions: Mutex::new(std::collections::HashMap::new()),
            goals: goals::GoalStore::new(repo_path),
            orchestrator: orchestrator::OrchestratorStore::new(repo_path),
        };
        state.runner.set_wakeup_notifier(Arc::clone(&state.tick_wakeup));
        state
    }

    /// Publish discovery credentials once this process has bound the bridge port.
    pub fn publish_bridge_token(&self) {
        let is_dev_preview = agent_kanban_core::env_config::is_dev_preview();
        if is_ephemeral_test_repo(&self.boot_repo_path) || is_dev_preview {
            return;
        }
        if !projects::is_non_project_boot_path(&self.boot_repo_path)
            && Path::new(&self.boot_repo_path).is_dir()
        {
            write_secret_file(
                &Path::new(&self.boot_repo_path).join(".chiasma/bridge-token"),
                &self.auth_token,
            );
        }
        if let Some(home) = agent_kanban_core::env_config::home_dir() {
            write_secret_file(
                &Path::new(&home).join(".chiasma/bridge-token"),
                &self.auth_token,
            );
        }
    }

    pub fn dist_dir(&self) -> PathBuf {
        if let Some(trimmed) = agent_kanban_core::env_config::read_env_non_empty("CHIASMA_DIST_DIR") {
            let candidate = PathBuf::from(trimmed);
            if candidate.join("bundle.js").exists() {
                return candidate;
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(macos_dir) = exe.parent() {
                if let Some(contents_dir) = macos_dir.parent() {
                    let bundled = contents_dir.join("Resources").join("dist");
                    if bundled.join("bundle.js").exists() {
                        return bundled;
                    }
                }
                let beside = macos_dir.join("dist");
                if beside.join("bundle.js").exists() {
                    return beside;
                }
            }
        }
        let repo_dist = PathBuf::from(&self.boot_repo_path).join("dist");
        if repo_dist.exists() {
            return repo_dist;
        }
        PathBuf::from("dist")
    }

    pub fn cua_binary_path(&self) -> String {
        let tcs = lock_or_recover(&self.toolchains);
        tcs.iter()
            .find(|t| t.id == "cua_driver")
            .and_then(|t| t.binary_path.clone())
            .unwrap_or_else(|| "cua-driver".to_string())
    }

    pub fn refresh_toolchains(&self) -> Vec<ToolchainStatus> {
        let fresh = AgentToolchainProbe::detect_all();
        let fp = agent_kanban_core::runner::compute_cli_fingerprint(&fresh);
        let cat = AgentToolchainProbe::resolve_environment_model_catalog(&fresh);
        *lock_or_recover(&self.toolchains) = fresh.clone();
        *lock_or_recover(&self.cached_cli_fingerprint) = fp;
        *lock_or_recover(&self.cached_model_catalog) = cat;
        self.invalidate_provider_status_cache();
        fresh
    }

    /// プロバイダー状態の60秒キャッシュを捨てる（アカウントの追加・切り替え・削除のあと）。
    pub fn invalidate_provider_status_cache(&self) {
        *lock_or_recover(&self.provider_statuses) = (None, Vec::new());
    }

    pub fn get_provider_statuses(&self, force_refresh: bool) -> Vec<providers::ProviderAuthQuotaStatus> {
        let base = if !force_refresh {
            let guard = lock_or_recover(&self.provider_statuses);
            if let (Some(ts), cached) = &*guard {
                if ts.elapsed() < Duration::from_secs(60) && !cached.is_empty() {
                    Some(cached.clone())
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let fresh = match base {
            Some(cached) => cached,
            None => {
                let _probe_guard = lock_or_recover(&self.provider_probe_lock);
                let second_check = if !force_refresh {
                    let guard = lock_or_recover(&self.provider_statuses);
                    if let (Some(ts), cached) = &*guard {
                        if ts.elapsed() < Duration::from_secs(60) && !cached.is_empty() {
                            Some(cached.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                match second_check {
                    Some(cached) => cached,
                    None => {
                        let probed = providers::probe_all_providers(self, force_refresh);
                        *lock_or_recover(&self.provider_statuses) =
                            (Some(Instant::now()), probed.clone());
                        probed
                    }
                }
            }
        };
        let now = now_epoch_secs();
        let cooldowns = lock_or_recover(&self.model_cooldowns).clone();
        let active_accounts: std::collections::BTreeMap<String, String> = fresh
            .iter()
            .map(|status| (status.id.clone(), self.active_provider_account_id(&status.id)))
            .collect();
        providers::merge_cooldowns_into_statuses(fresh, &cooldowns, &active_accounts, now)
    }


    pub fn current_repo_generation(&self) -> u64 {
        self.repo_generation.load(Ordering::Acquire)
    }

    /// Returns the currently selected repository root path.
    pub fn current_repo_path(&self) -> String {
        lock_or_recover(&self.active_repo_path).clone()
    }

    /// Returns the `.chiasma/workspace-state.json` path for the currently active repository.
    pub fn current_state_file_path(&self) -> String {
        Self::state_file_path_for_repo(&self.current_repo_path())
    }

    pub(crate) fn state_file_path_for_repo(repo: &str) -> String {
        format!("{}/.chiasma/workspace-state.json", repo)
    }

    pub fn global_config_file_path(&self) -> PathBuf {
        let active = self.current_repo_path();
        let home = projects::resolve_chiasma_home_dir(&self.boot_repo_path, &active);
        if !is_ephemeral_test_repo(&active) && !is_ephemeral_test_repo(&self.boot_repo_path) {
            home.join("config.json")
        } else {
            home.join("global-config.json")
        }
    }

    pub fn load_global_settings_json(&self) -> String {
        let p = self.global_config_file_path();
        if let Ok(raw) = fs::read_to_string(&p) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && JsonValue::parse(trimmed).is_ok() {
                return trimmed.to_string();
            }
        }
        "{}".to_string()
    }

    pub fn save_global_settings_json(&self, raw_json: &str) -> Result<(), String> {
        let parsed = JsonValue::parse(raw_json)
            .map_err(|e| format!("invalid global config json: {}", e))?;
        let prev_ctx = self.chia_effective_provider_context();
        {
            let _io_guard = lock_or_recover(&self.state_io_lock);
            atomic_write_string(&self.global_config_file_path(), raw_json)
                .map_err(|e| format!("failed to write global config: {}", e))?;
        }
        let extracted = Self::extract_global_subagent(&parsed);
        *lock_or_recover(&self.global_subagent_override) = extracted;
        let next_ctx = self.chia_effective_provider_context();
        if prev_ctx != next_ctx {
            let (prev_provider, prev_account, prev_model, prev_effort) = prev_ctx;
            let (next_provider, next_account, next_model, next_effort) = next_ctx;
            let provider_or_account_changed =
                prev_provider != next_provider || prev_account != next_account;
            let model_or_effort_changed = prev_model != next_model || prev_effort != next_effort;
            let chiasma_home = self.chiasma_home_dir();
            let cleared = {
                let mut mgr = lock_or_recover(&self.resident_agent);
                let should_clear = mgr.chia.last_llm_error.as_ref().is_some_and(|err| {
                    provider_or_account_changed || (model_or_effort_changed && !err.auth_required)
                });
                if should_clear {
                    mgr.chia.last_llm_error = None;
                    mgr.chia.last_llm_fingerprint = None;
                    let _ = mgr.chia.save(&chiasma_home);
                    true
                } else {
                    false
                }
            };
            if cleared {
                self.emit_chia_activity_update("settings_updated");
            }
        }
        Ok(())
    }

    /// Returns a `WorktreeManager` bound to the currently active repository.
    pub fn current_worktree_mgr(&self) -> WorktreeManager {
        let active = self.current_repo_path();
        let wt_base = format!("{}/.worktrees", active);
        WorktreeManager::new(&active, wt_base)
    }

    /// Returns a `WorktreeManager` bound to `repo_root` when provided, or the active repository otherwise.
    pub(crate) fn worktree_mgr_for_repo(&self, repo_root: Option<&str>) -> WorktreeManager {
        match repo_root.map(str::trim).filter(|s| !s.is_empty()) {
            Some(root) => WorktreeManager::new(root, format!("{}/.worktrees", root)),
            None => self.current_worktree_mgr(),
        }
    }



    /// Returns a snapshot of the detected local agent CLIs (`git`, `claude`, `codex`, `antigravity`, `gh`).
    pub fn get_toolchains(&self) -> Vec<ToolchainStatus> {
        lock_or_recover(&self.toolchains).clone()
    }

    /// Returns the cached Environment Master Model Catalog resolved against the user's installed agent CLIs.
    /// Automatically re-scans toolchains if a CLI version or binary modification time changed.
    pub fn get_environment_model_catalog(&self) -> (Vec<MasterModelCatalogEntry>, Vec<String>) {
        let current_fp = {
            let tcs = lock_or_recover(&self.toolchains);
            agent_kanban_core::runner::compute_cli_fingerprint(&tcs)
        };
        let cached_fp = lock_or_recover(&self.cached_cli_fingerprint).clone();
        if current_fp != cached_fp {
            self.refresh_toolchains();
        }
        lock_or_recover(&self.cached_model_catalog).clone()
    }

    /// Synchronizes all active background process streams and live Git worktree diffs into the board,
    /// then returns the latest `KanbanBoard`.
    pub fn get_board(&self) -> KanbanBoard {
        let worktrees_to_inspect: Vec<(String, WorktreeInfo)> = {
            let board = lock_or_recover(&self.board);
            board
                .cards
                .iter()
                .filter_map(|c| c.worktree.as_ref().map(|wt| (c.id.clone(), wt.clone())))
                .collect()
        };
        let mgr = self.current_worktree_mgr();
        let mut updated_worktrees = Vec::with_capacity(worktrees_to_inspect.len());
        for (card_id, mut wt) in worktrees_to_inspect {
            let _ = mgr.inspect_live_worktree(&mut wt);
            updated_worktrees.push((card_id, wt));
        }
        let mut board = lock_or_recover(&self.board);
        for (card_id, wt) in updated_worktrees {
            if let Some(card) = board.cards.iter_mut().find(|c| c.id == card_id) {
                card.worktree = Some(wt);
            }
        }
        for card in &mut board.cards {
            for sess in &mut card.sessions {
                if let Some(snap) = self.runner.snapshot(&sess.id) {
                    sess.status = snap.status;
                    if !snap.events.is_empty() {
                        sess.events = snap.events;
                    }
                }
            }
        }
        board.clone()
    }

    /// Moves a card to a target column, automatically provisioning its Git worktree
    /// and triggering any cross-agent handoff rule (e.g. Claude Code -> OpenAI Codex).
    pub fn move_card_column(
        &self,
        card_id: &str,
        to_column: ColumnId,
    ) -> (KanbanBoard, Option<CrossAgentHandoffBundle>) {
        let mgr = self.current_worktree_mgr();
        let mut board = lock_or_recover(&self.board);
        let handoff = PipelineEngine::transition_card(&mut board, card_id, to_column, &mgr);
        (board.clone(), handoff)
    }

    /// Provisions a real Git worktree on disk for the given card (`git worktree add -b ...`),
    /// writes `.agent/kanban-task.md`, and spawns a live agent subprocess (`claude`, `codex`, or `agy`).
    pub fn spawn_live_card_session(
        &self,
        card_id: &str,
        agent: AgentKind,
        prompt: &str,
        mode: SessionMode,
    ) -> Result<(String, u32), String> {
        let mgr = self.current_worktree_mgr();
        let (spec, card_snapshot, session_num) = {
            let board = lock_or_recover(&self.board);
            let default_branch = board.default_branch.clone();
            let card = board
                .cards
                .iter()
                .find(|c| c.id == card_id)
                .ok_or_else(|| format!("card '{}' not found", card_id))?;
            let spec = card
                .worktree
                .clone()
                .unwrap_or_else(|| mgr.compute_worktree_spec(&card.id, &card.title, &default_branch));
            (spec, card.clone(), card.sessions.len() + 1)
        };

        let live_wt = mgr.ensure_worktree(&spec).map_err(|e| e.to_string())?;
        let harness_augmentation = lock_or_recover(&self.harness_profile).build_prompt_augmentation();
        let augmented_prompt = format!("{}\n\n{}", prompt, harness_augmentation);
        let context_md =
            AntigravityAdapter::render_worktree_context_file(&card_snapshot, None);
        let _ = mgr.write_worktree_task_context(&live_wt.path, &context_md);

        let (mut launch_cmd, initial_stdin) = Self::prepare_agent_launch(
            &agent,
            &live_wt.path,
            &augmented_prompt,
            None,
            mode.clone(),
        );
        let parent_agent = match agent {
            AgentKind::ClaudeCode => "claude_code",
            AgentKind::Codex => "codex",
            AgentKind::Antigravity => "antigravity",
            AgentKind::Custom(_) => "",
        };
        if !parent_agent.is_empty() {
            if let Some(bin_path) = lock_or_recover(&self.toolchains)
                .iter()
                .find(|t| t.id == parent_agent && t.available)
                .and_then(|t| t.binary_path.clone())
            {
                launch_cmd.program = bin_path;
            }
        }
        let overrides = subagents::SubagentOverrides::default();
        let child = self.resolve_subagent(&overrides, parent_agent);
        if let Some(spec) = subagents::native_model(self, parent_agent, &child.agent, &child.model) {
            match agent {
                AgentKind::ClaudeCode => {
                    ClaudeCodeAdapter::apply_subagent_settings(&mut launch_cmd.args, &spec)
                }
                AgentKind::Codex => {
                    launch_cmd
                        .args
                        .splice(..0, CodexAdapter::subagent_config_args(&spec));
                }
                _ => {}
            }
        }
        let seq = LIVE_SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("live-sess-{}-{}-{}", card_id, session_num, seq);
        let keep_stdin_open = !initial_stdin.is_empty();
        let agent_slug = Self::agent_kind_slug(&agent);
        let launch_account = self.resolve_launch_account(agent_slug);
        let pid = self.runner.spawn_session_process_with_origin_and_env(
            &session_id,
            agent.clone(),
            &launch_cmd,
            &initial_stdin,
            keep_stdin_open,
            SessionOrigin::Direct,
            &launch_account.env,
        )?;
        self.commit_launch_account(&session_id, agent_slug, &launch_account, None);

        let mut board = lock_or_recover(&self.board);
        if let Some(card) = board.cards.iter_mut().find(|c| c.id == card_id) {
            card.worktree = Some(live_wt.clone());
            card.sessions.push(AgentSession {
                id: session_id.clone(),
                card_id: card.id.clone(),
                role: "implementer".to_string(),
                agent,
                mode,
                status: SessionStatus::Running,
                external_session_id: Some(format!("pid-{}", pid)),
                worktree_path: live_wt.path,
                started_at: now_iso8601_utc(),
                events: Vec::new(),
            });
        }

        Ok((session_id, pid))
    }

    /// Prepares the `AgentLaunchCommand` and initial `stdin` protocol handshake lines for an agent.
    pub fn prepare_agent_launch(
        agent: &AgentKind,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
    ) -> (AgentLaunchCommand, Vec<String>) {
        match agent {
            AgentKind::ClaudeCode => {
                let cmd = ClaudeCodeAdapter.build_launch_command(
                    worktree_path,
                    prompt,
                    resume_session_id,
                    mode,
                );
                (cmd, Vec::new())
            }
            AgentKind::Codex => {
                let cmd = CodexAdapter.build_launch_command(
                    worktree_path,
                    prompt,
                    resume_session_id,
                    mode.clone(),
                );
                let stdin_lines = if mode == SessionMode::StructuredStream {
                    vec![
                        CodexAdapter::build_initialize_request(1),
                        CodexAdapter::build_app_server_turn_request(
                            2,
                            resume_session_id,
                            worktree_path,
                            prompt,
                        ),
                    ]
                } else {
                    Vec::new()
                };
                (cmd, stdin_lines)
            }
            AgentKind::Antigravity | AgentKind::Custom(_) => {
                let cmd = AntigravityAdapter.build_launch_command(
                    worktree_path,
                    prompt,
                    resume_session_id,
                    mode,
                );
                (cmd, Vec::new())
            }
        }
    }

    /// Builds the process launch command for a given agent in the card's isolated worktree.
    pub fn build_agent_command(
        &self,
        agent: AgentKind,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
    ) -> (String, Vec<String>) {
        let (cmd, _) =
            Self::prepare_agent_launch(&agent, worktree_path, prompt, resume_session_id, mode);
        (cmd.program, cmd.args)
    }

    /// Sends a follow-up JSON-RPC turn or raw line over `stdin` to a live session.
    pub fn send_session_input(&self, session_id: &str, input: &str) -> Result<(), String> {
        self.runner.send_stdin_line(session_id, input)
    }

    /// Cancels an active ACP turn cleanly or terminates a running session subprocess tree.
    pub fn stop_session(&self, session_id: &str) -> Result<(), String> {
        self.runner.cancel_or_kill_session(session_id)
    }

    /// Sends a tool/command execution approval response over `stdin` to a running session.
    pub fn respond_session_approval(
        &self,
        session_id: &str,
        request_id: &str,
        approved: bool,
    ) -> Result<(), String> {
        self.respond_session_approval_with_policy(session_id, request_id, approved, false)
    }

    /// Sends an interactive approval response, selecting `allow_always` when requested on ACP sessions.
    pub fn respond_session_approval_with_policy(
        &self,
        session_id: &str,
        request_id: &str,
        approved: bool,
        allow_always: bool,
    ) -> Result<(), String> {
        match self
            .runner
            .respond_approval(session_id, request_id, approved, allow_always)
        {
            Ok(()) => Ok(()),
            Err(primary_err) => {
                let pw_sids = self.orchestrator.parallel_worker_sids_for_session(session_id);
                let matching_sids: Vec<String> = pw_sids
                    .iter()
                    .filter(|pw_sid| {
                        self.runner.snapshot(pw_sid).is_some_and(|snap| {
                            snap.events.iter().any(|ev| {
                                matches!(
                                    ev,
                                    agent_kanban_core::models::StructuredSessionEvent::ApprovalRequest {
                                        request_id: rid,
                                        resolved: false,
                                        ..
                                    } if rid == request_id
                                )
                            })
                        })
                    })
                    .cloned()
                    .collect();
                if matching_sids.len() > 1 {
                    return Err(format!(
                        "複数の並列ワーカーが同じ承認リクエストID '{request_id}' で待機しているため、対象ワーカーSIDを指定してください"
                    ));
                }
                if let Some(target_sid) = matching_sids.first() {
                    return self.runner.respond_approval(
                        target_sid,
                        request_id,
                        approved,
                        allow_always,
                    );
                }
                for pw_sid in pw_sids {
                    if self
                        .runner
                        .respond_approval(&pw_sid, request_id, approved, allow_always)
                        .is_ok()
                    {
                        return Ok(());
                    }
                }
                Err(primary_err)
            }
        }
    }

    /// Returns a live stream snapshot (structured events + raw stdout/stderr lines) for a session.
    pub fn get_session_stream(&self, session_id: &str) -> Option<SessionStreamSnapshot> {
        self.runner.snapshot(session_id)
    }

    /// Returns a live stream snapshot bundled with monotonic base sequence numbers for a session.
    pub fn get_session_stream_with_seq(
        &self,
        session_id: &str,
    ) -> Option<SessionStreamSnapshotWithSeq> {
        self.runner.snapshot_with_seq(session_id)
    }

    /// Returns the number of currently running or approval-awaiting agent sessions.
    pub fn running_session_count(&self) -> usize {
        self.runner.running_session_count()
    }

    /// Parses a live stream line from Claude Code (`stream-json`), OpenAI Codex (`app-server`/`exec`), or Antigravity (`agy`).
    pub fn parse_agent_stream_line(
        &self,
        agent: &AgentKind,
        line: &str,
    ) -> Option<StructuredSessionEvent> {
        match agent {
            AgentKind::ClaudeCode => ClaudeCodeAdapter.parse_stream_line(line),
            AgentKind::Codex => CodexAdapter.parse_stream_line(line),
            AgentKind::Antigravity | AgentKind::Custom(_) => {
                AntigravityAdapter.parse_stream_line(line)
            }
        }
    }

    /// Lists the built-in MCP server tools exposed to Claude Code, Codex, and Antigravity (filtered by opt-in state).
    pub fn list_mcp_tools(&self) -> Vec<McpToolDefinition> {
        lock_or_recover(&self.tool_registry).list_enabled_mcp_tools()
    }

    /// Invokes a built-in MCP server tool against the active Kanban board and tool registry.
    pub fn call_mcp_tool(
        &self,
        tool_name: &str,
        args: &agent_kanban_core::json::JsonValue,
    ) -> String {
        let mut board = lock_or_recover(&self.board);
        let reg = lock_or_recover(&self.tool_registry);
        KanbanMcpServer::handle_tool_call_with_registry(&mut board, Some(&*reg), tool_name, args)
    }

    /// Returns the `gh` CLI arguments required to sync a card's status back to GitHub Issues.
    pub fn build_github_sync_args(&self, card_id: &str) -> Option<Vec<String>> {
        let board = lock_or_recover(&self.board);
        let card = board.cards.iter().find(|c| c.id == card_id)?;
        let link = card.external_issue.as_ref()?;
        Some(GitHubIssuesAdapter.build_status_sync_args(link, &card.column))
    }

    /// Ensures an isolated Git worktree for `(session_id, title, base_branch)`, writes `.agent/kanban-task.md`,
    /// and spawns a live agent subprocess (`claude`, `codex`, or `agy`) inside the worktree.
    pub fn spawn_direct_worktree_session(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
    ) -> Result<(String, u32, WorktreeInfo, String), String> {
        let (sid, pid, wt, cmd_preview, _) = self.spawn_direct_worktree_session_v2(
            session_id,
            title,
            base_branch,
            agent,
            prompt,
            None,
            None,
            None,
            None,
            None,
        )?;
        Ok((sid, pid, wt, cmd_preview))
    }

    /// Ensures an isolated Git worktree, injects the active 8-component Harness² profile and unified AgentToolRegistry manifest,
    /// and spawns the target CLI agent with explicit `model_variant` and `approval_mode` flags.
    /// `image_paths` take the same sanitized native + prompt-path route as Direct turns.
    pub fn spawn_direct_worktree_session_with_options(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        image_paths: &[String],
    ) -> Result<(String, u32, WorktreeInfo, String, u32), String> {
        self.spawn_direct_worktree_session_v3(
            session_id,
            title,
            base_branch,
            agent,
            prompt,
            model_variant,
            approval_mode,
            None,
            None,
            None,
            image_paths,
        )
    }

    /// Extended session spawner supporting `worktree_mode` (`"worktree"` | `"current_branch"`),
    /// explicit `resume_external_session_id` (empty to start fresh), and
    /// `worktree_dep_strategy` (`"auto"` | `"skip"` | `"force"`).
    pub fn spawn_direct_worktree_session_v2(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        worktree_mode: Option<&str>,
        resume_external_session_id: Option<&str>,
        worktree_dep_strategy: Option<&str>,
    ) -> Result<(String, u32, WorktreeInfo, String, u32), String> {
        self.spawn_direct_worktree_session_v3(
            session_id,
            title,
            base_branch,
            agent,
            prompt,
            model_variant,
            approval_mode,
            worktree_mode,
            resume_external_session_id,
            worktree_dep_strategy,
            &[],
        )
    }

    pub fn spawn_direct_worktree_session_v3(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        worktree_mode: Option<&str>,
        resume_external_session_id: Option<&str>,
        worktree_dep_strategy: Option<&str>,
        image_paths: &[String],
    ) -> Result<(String, u32, WorktreeInfo, String, u32), String> {
        self.spawn_direct_worktree_session_v4(
            session_id,
            title,
            base_branch,
            agent,
            prompt,
            model_variant,
            approval_mode,
            worktree_mode,
            resume_external_session_id,
            worktree_dep_strategy,
            image_paths,
            HarnessMode::NativeFirst,
            "",
            "",
        )
    }

    pub fn spawn_direct_worktree_session_v4(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        worktree_mode: Option<&str>,
        resume_external_session_id: Option<&str>,
        worktree_dep_strategy: Option<&str>,
        image_paths: &[String],
        harness_mode: HarnessMode,
        recovery_context: &str,
        resume_handoff: &str,
    ) -> Result<(String, u32, WorktreeInfo, String, u32), String> {
        self.spawn_direct_worktree_session_with_subagent(
            session_id,
            title,
            base_branch,
            agent,
            prompt,
            model_variant,
            approval_mode,
            worktree_mode,
            resume_external_session_id,
            worktree_dep_strategy,
            image_paths,
            harness_mode,
            recovery_context,
            resume_handoff,
            None,
        )
    }

    pub(crate) fn spawn_direct_worktree_session_with_subagent(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        worktree_mode: Option<&str>,
        resume_external_session_id: Option<&str>,
        worktree_dep_strategy: Option<&str>,
        image_paths: &[String],
        harness_mode: HarnessMode,
        recovery_context: &str,
        resume_handoff: &str,
        subagent: Option<&subagents::SubagentOverrides>,
    ) -> Result<(String, u32, WorktreeInfo, String, u32), String> {
        self.spawn_direct_worktree_session_with_subagent_and_repo(
            session_id,
            title,
            base_branch,
            agent,
            prompt,
            model_variant,
            approval_mode,
            worktree_mode,
            resume_external_session_id,
            worktree_dep_strategy,
            image_paths,
            harness_mode,
            recovery_context,
            resume_handoff,
            subagent,
            None,
        )
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub(crate) fn spawn_direct_worktree_session_with_subagent_and_repo(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        worktree_mode: Option<&str>,
        resume_external_session_id: Option<&str>,
        worktree_dep_strategy: Option<&str>,
        image_paths: &[String],
        harness_mode: HarnessMode,
        recovery_context: &str,
        resume_handoff: &str,
        subagent: Option<&subagents::SubagentOverrides>,
        target_repo_path: Option<&str>,
    ) -> Result<(String, u32, WorktreeInfo, String, u32), String> {
        self.spawn_direct_worktree_session_full(
            session_id,
            title,
            base_branch,
            agent,
            prompt,
            model_variant,
            approval_mode,
            worktree_mode,
            resume_external_session_id,
            worktree_dep_strategy,
            image_paths,
            harness_mode,
            recovery_context,
            resume_handoff,
            subagent,
            target_repo_path,
            None,
            None,
        )
    }

    pub(crate) fn resolve_reusable_worktree(
        &self,
        mgr: &WorktreeManager,
        session_id: &str,
        requested_worktree_path: Option<&str>,
    ) -> Option<WorktreeInfo> {
        let snapshot = self.runner.snapshot(session_id);
        let snapshot_cwd = snapshot.as_ref().and_then(|snap| {
            snap.events.iter().rev().find_map(|ev| match ev {
                StructuredSessionEvent::SystemInit { cwd, .. } if !cwd.is_empty() => {
                    Some(cwd.as_str())
                }
                _ => None,
            })
        });
        let repo_root_canon = fs::canonicalize(mgr.repo_root()).ok();
        let found = [
            requested_worktree_path.map(str::trim).filter(|s| !s.is_empty()),
            snapshot_cwd,
        ]
        .into_iter()
        .flatten()
        .find_map(|candidate| {
            mgr.inspect_worktree_by_branch_or_path(candidate)
                .filter(|wt| {
                    Path::new(&wt.path).is_dir()
                        && fs::canonicalize(&wt.path).ok() != repo_root_canon
                })
        });
        // A session whose worktree was reclaimed resumes on its old branch at its old path.
        found.or_else(|| {
            let requested = requested_worktree_path.map(str::trim).filter(|s| !s.is_empty())?;
            mgr.restore_reclaimed_worktree(requested)?.ok()
        })
    }

    #[expect(clippy::too_many_arguments, reason = "常駐エージェントから非アクティブプロジェクトのセッションを起動するための内部ディスパッチ")]
    pub(crate) fn spawn_direct_worktree_session_for_project(
        &self,
        storage_root: &str,
        proj: &projects::ProjectRecord,
        session_id: &str,
        epic_id: Option<&str>,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        resume_external_session_id: Option<&str>,
        harness_mode: HarnessMode,
        worktree_mode: Option<&str>,
        requested_worktree_path: Option<&str>,
        before_launch: impl FnOnce() -> bool,
    ) -> Result<(String, u32, WorktreeInfo), String> {
        // 作業ツリー・プロバイダーの準備中にも常駐処理を停止できる。
        let confirm_launch = || {
            if before_launch() {
                Ok(())
            } else {
                Err("停止または実行対象の変更により起動を取り消しました".to_owned())
            }
        };
        let project_repos = proj.all_repos();
        let active_repo = projects::resolve_run_repo(
            storage_root,
            &proj.name,
            &project_repos,
            None,
            requested_worktree_path,
        )?;
        if !Path::new(&active_repo).is_dir() {
            return Err(format!("対象リポジトリ '{}' が見つかりません", active_repo));
        }
        let mgr = WorktreeManager::new(&active_repo, format!("{}/.worktrees", active_repo));
        let live_wt = if worktree_mode == Some("current_branch") {
            let (_, _, detected_branch) = mgr.detect_git_metadata();
            let effective_branch = if !detected_branch.is_empty() && detected_branch != "HEAD" {
                detected_branch
            } else {
                base_branch.to_string()
            };
            WorktreeInfo {
                branch: effective_branch,
                base_branch: base_branch.to_string(),
                path: active_repo.clone(),
                additions: 0,
                deletions: 0,
                modified_files: Vec::new(),
                file_stats: Vec::new(),
                is_clean: true,
            }
        } else if let Some(existing_wt) =
            self.resolve_reusable_worktree(&mgr, session_id, requested_worktree_path)
        {
            existing_wt
        } else {
            let spec = mgr.compute_worktree_spec_with_issue(session_id, title, base_branch, None);
            mgr.ensure_worktree(&spec).map_err(|e| e.to_string())?
        };

        let tc_id = match agent {
            AgentKind::ClaudeCode => "claude_code",
            AgentKind::Codex => "codex",
            AgentKind::Antigravity | AgentKind::Custom(_) => "antigravity",
        };
        let toolchains_snap = lock_or_recover(&self.toolchains).clone();
        let matched_tc = toolchains_snap.iter().find(|t| t.id == tc_id);
        let is_cli_available = matched_tc.map(|t| t.available).unwrap_or(false);
        let resolved_bin = matched_tc.and_then(|t| t.binary_path.clone());
        if !is_cli_available {
            return Err(format!(
                "エージェント CLI ({tc_id}) が利用できないため起動を停止しました"
            ));
        }

        let agent_slug = Self::agent_kind_slug(&agent);
        let launch_account = self.resolve_launch_account(agent_slug);
        let prior_snapshot = self.runner.snapshot(session_id);
        let direct_snapshot = prior_snapshot
            .as_ref()
            .filter(|snap| snap.origin == SessionOrigin::Direct && snap.agent == agent);
        let prior_external_session_id = resume_external_session_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                direct_snapshot
                    .filter(|snap| snap.status == SessionStatus::Completed)
                    .and_then(|snap| snap.external_session_id.clone())
            })
            .filter(|id| self.resume_allowed(session_id, agent_slug, &launch_account, id));
        let is_resume_turn = prior_external_session_id.is_some();

        let (spine_delta_capsule, spine_target_seq, spine_target_epic_rev) =
            self.peek_spine_delta_capsule_for_storage(
                storage_root,
                &active_repo,
                epic_id,
                session_id,
                tc_id,
                is_resume_turn,
                &live_wt.path,
            );
        let effective_user_prompt = if spine_delta_capsule.is_empty() {
            prompt.to_string()
        } else {
            format!("{}\n\n{}", spine_delta_capsule, prompt)
        };
        let outer_context: Option<String> = if is_resume_turn {
            None
        } else {
            let project_ctx = proj.to_prompt_context();
            let repo_name = Path::new(&active_repo)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("project");
            let repo_profile = HarnessProfile::auto_profile_repo(Path::new(&active_repo), repo_name);
            Some(HarnessCrossCompiler::build_provider_system_append_with_project(
                Path::new(&active_repo),
                &agent,
                harness_mode,
                &repo_profile,
                session_id,
                &live_wt.branch,
                &live_wt.path,
                Some(&project_ctx),
            ))
        };

        let normalized_model_variant =
            model_variant.and_then(|spec| subagents::normalize_model_spec(self, tc_id, spec));
        let effective_variant_ref = normalized_model_variant.as_deref();
        let effective_approval = approval_mode
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(proj.default_approval_mode.as_deref());

        let bridge_port = self.bridge_port_number();
        let bridge_url = format!("http://127.0.0.1:{}", bridge_port);
        let extra_env = launch_account.env_with(vec![
            ("CHIASMA_SESSION_ID".to_string(), session_id.to_string()),
            ("CHIASMA_PROJECT_ID".to_string(), proj.id.clone()),
            ("CHIASMA_WORKTREE_PATH".to_string(), live_wt.path.clone()),
            ("CHIASMA_BRIDGE_URL".to_string(), bridge_url),
            ("CHIASMA_BRIDGE_TOKEN".to_string(), self.auth_token.clone()),
            ("CHIASMA_PORT".to_string(), bridge_port.to_string()),
        ]);

        let cua_bin = self.cua_binary_path();
        if matches!(agent, AgentKind::Antigravity) {
            let agy_bin = resolved_bin
                .clone()
                .unwrap_or_else(AntigravityAdapter::resolve_binary);
            if !agy_bin.ends_with("antigravity-ide") {
                let acp_mcp_servers = if let Ok(exe_path) = std::env::current_exe() {
                    let exe_str = exe_path.to_string_lossy().to_string();
                    let mut reg = lock_or_recover(&self.tool_registry);
                    reg.rescan_workspace_skills(&active_repo);
                    reg.build_acp_mcp_servers(&cua_bin, &exe_str, &extra_env)
                } else {
                    Vec::new()
                };
                let (acp_model_id, acp_thought_level) =
                    acp::split_antigravity_model_and_thought(effective_variant_ref);
                let launch_cmd = acp::build_agy_acp_launch_command(
                    &agy_bin,
                    &live_wt.path,
                    harness_mode,
                    &[],
                );
                let acp_cfg = AcpPromptConfig {
                    cwd: live_wt.path.clone(),
                    prompt: effective_user_prompt.clone(),
                    image_paths: Vec::new(),
                    model_id: acp_model_id,
                    thought_level: acp_thought_level,
                    approval_mode: effective_approval.map(ToString::to_string),
                    system_prompt_append: outer_context.clone(),
                    mcp_servers: acp_mcp_servers,
                    resume_session_id: prior_external_session_id.clone(),
                    resume_recovery_prompt: None,
                    harness_mode,
                    unattended: effective_approval.is_some_and(acp::is_unattended_approval),
                };
                confirm_launch()?;
                let (pid, _acp_sid, _reused) =
                    self.runner.run_acp_turn(session_id, &launch_cmd, &acp_cfg)?;
                self.set_direct_turn_id(
                    session_id,
                    &format!("resident-{}", crate::now_epoch_secs()),
                );
                self.commit_launch_account(
                    session_id,
                    agent_slug,
                    &launch_account,
                    prior_external_session_id.as_deref(),
                );
                self.register_session_project_origin_explicit(
                    session_id,
                    &proj.id,
                    &proj.space_id,
                    storage_root,
                    &active_repo,
                );
                self.commit_spine_provider_sync_for_storage(
                    storage_root,
                    session_id,
                    tc_id,
                    spine_target_seq,
                    spine_target_epic_rev,
                );
                return Ok((session_id.to_string(), pid, live_wt));
            }
        }

        let launch_opts = SessionLaunchOptions {
            resume_session_id: prior_external_session_id.as_deref(),
            model_variant: effective_variant_ref,
            approval_mode: effective_approval,
            image_paths: &[],
            harness_mode,
            append_system_prompt: outer_context.as_deref(),
            subagent_model: None,
            chiasma_mcp_only: false,
        };
        let mut launch_cmd = match agent {
            AgentKind::ClaudeCode => ClaudeCodeAdapter.build_launch_command_with_launch_options(
                &live_wt.path,
                &effective_user_prompt,
                SessionMode::StructuredStream,
                &launch_opts,
            ),
            AgentKind::Codex => CodexAdapter::build_exec_json_command_with_launch_options(
                &live_wt.path,
                &effective_user_prompt,
                &launch_opts,
            ),
            AgentKind::Antigravity | AgentKind::Custom(_) => {
                AntigravityAdapter.build_launch_command_with_launch_options(
                    &live_wt.path,
                    &effective_user_prompt,
                    SessionMode::StructuredStream,
                    &launch_opts,
                )
            }
        };
        if let Some(bin_path) = resolved_bin {
            launch_cmd.program = bin_path;
        }

        confirm_launch()?;
        let pid = self.runner.spawn_session_process_with_origin_and_env(
            session_id,
            agent,
            &launch_cmd,
            &[],
            false,
            SessionOrigin::Direct,
            &extra_env,
        )?;
        self.set_direct_turn_id(
            session_id,
            &format!("resident-{}", crate::now_epoch_secs()),
        );
        self.commit_launch_account(
            session_id,
            agent_slug,
            &launch_account,
            prior_external_session_id.as_deref(),
        );
        self.register_session_project_origin_explicit(
            session_id,
            &proj.id,
            &proj.space_id,
            storage_root,
            &active_repo,
        );
        self.commit_spine_provider_sync_for_storage(
            storage_root,
            session_id,
            tc_id,
            spine_target_seq,
            spine_target_epic_rev,
        );
        Ok((session_id.to_string(), pid, live_wt))
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    #[expect(clippy::too_many_arguments, reason = "Direct実行の既存内部ディスパッチ")]
    pub(crate) fn spawn_direct_worktree_session_full(
        &self,
        session_id: &str,
        title: &str,
        base_branch: &str,
        agent: AgentKind,
        prompt: &str,
        model_variant: Option<&str>,
        approval_mode: Option<&str>,
        worktree_mode: Option<&str>,
        resume_external_session_id: Option<&str>,
        worktree_dep_strategy: Option<&str>,
        image_paths: &[String],
        harness_mode: HarnessMode,
        recovery_context: &str,
        resume_handoff: &str,
        subagent: Option<&subagents::SubagentOverrides>,
        target_repo_path: Option<&str>,
        issue_number: Option<u64>,
        requested_worktree_path: Option<&str>,
    ) -> Result<(String, u32, WorktreeInfo, String, u32), String> {
        // Worktree preparation, context-spine capsule and CLI spawn; the LLM turn itself is `llm.turn`.
        let mut launch_span = agent_kanban_core::metrics::span("direct.launch");
        launch_span.label(
            agent_kanban_core::metrics::Key::Agent,
            agent_kanban_core::runner::agent_metric_name(&agent),
        );
        launch_span.set(
            agent_kanban_core::metrics::Key::PromptChars,
            agent_kanban_core::metrics::text_len(prompt),
        );
        let storage_root = self.current_repo_path();
        let (project_name, project_repos) = {
            let registry = lock_or_recover(&self.project_registry);
            registry
                .active_project()
                .map(|p| (p.name.clone(), p.all_repos()))
                .unwrap_or_default()
        };
        let active_repo = projects::resolve_run_repo(
            &storage_root,
            &project_name,
            &project_repos,
            target_repo_path,
            requested_worktree_path,
        )?;
        if !Path::new(&active_repo).is_dir() {
            return Err(format!("対象リポジトリ '{}' が見つかりません", active_repo));
        }
        let mgr = WorktreeManager::new(&active_repo, format!("{}/.worktrees", active_repo));

        let live_wt = if worktree_mode == Some("current_branch") {
            let (_, _, detected_branch) = mgr.detect_git_metadata();
            let effective_branch = if !detected_branch.is_empty() && detected_branch != "HEAD" {
                detected_branch
            } else {
                base_branch.to_string()
            };
            let mut wt = WorktreeInfo {
                branch: effective_branch,
                base_branch: base_branch.to_string(),
                path: active_repo.clone(),
                additions: 0,
                deletions: 0,
                modified_files: Vec::new(),
                file_stats: Vec::new(),
                is_clean: true,
            };
            let _ = mgr.inspect_live_worktree(&mut wt);
            wt
        } else {
            let is_git_repo = std::process::Command::new("git")
                .args(["-C", &active_repo, "rev-parse", "--is-inside-work-tree"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if is_git_repo {
                if let Some(existing_wt) =
                    self.resolve_reusable_worktree(&mgr, session_id, requested_worktree_path)
                {
                    existing_wt
                } else {
                    let spec = mgr.compute_worktree_spec_with_issue(
                        session_id,
                        title,
                        base_branch,
                        issue_number,
                    );
                    mgr.ensure_worktree(&spec).map_err(|e| e.to_string())?
                }
            } else {
                let spec = mgr.compute_worktree_spec_with_issue(
                    session_id,
                    title,
                    base_branch,
                    issue_number,
                );
                WorktreeInfo {
                    branch: spec.branch,
                    base_branch: base_branch.to_string(),
                    path: active_repo.clone(),
                    additions: 0,
                    deletions: 0,
                    modified_files: Vec::new(),
                    file_stats: Vec::new(),
                    is_clean: true,
                }
            }
        };

        let (harness_gen_version, context_guardrails) = {
            let profile = lock_or_recover(&self.harness_profile);
            let guardrails = if harness_mode == HarnessMode::NativeFirst {
                String::new()
            } else {
                profile
                    .components
                    .iter()
                    .find(|component| component.kind == HarnessComponentKind::Guardrails)
                    .map(|component| format!("\n## Guardrails\n{}\n", component.content))
                    .unwrap_or_default()
            };
            (profile.total_version(), guardrails)
        };
        let cua_bin = self.cua_binary_path();

        let wt_root = Path::new(&live_wt.path);
        let repo_mcp_existing = fs::read_to_string(Path::new(&active_repo).join(".mcp.json")).ok();
        let wt_mcp_existing = fs::read_to_string(wt_root.join(".mcp.json")).ok();
        let existing_mcp = wt_mcp_existing.as_deref().or(repo_mcp_existing.as_deref());

        let (skills_manifest, chiasma_only_manifest, merged_mcp_json, codex_toml, kanban_mcp_enabled) = {
            let mut reg = lock_or_recover(&self.tool_registry);
            reg.rescan_workspace_skills(&active_repo);
            let manifest = reg.build_prompt_manifest(&cua_bin);
            let chiasma_only = reg.build_chiasma_only_manifest(&cua_bin);
            let merged_mcp = reg.build_merged_mcp_json(existing_mcp, &cua_bin);
            let (_, codex_t) = reg.build_mcp_configs(&cua_bin);
            let kanban_enabled = reg.is_enabled("kanban_mcp");
            (manifest, chiasma_only, merged_mcp, codex_t, kanban_enabled)
        };

        let prior_snapshot = self.runner.snapshot(session_id);
        // Managed runs share the conversation ID for streaming, but their native
        // sessions must never be resumed by the direct composer.
        let direct_snapshot = prior_snapshot
            .as_ref()
            .filter(|snap| snap.origin == SessionOrigin::Direct && snap.agent == agent);
        let incompatible_id = prior_snapshot
            .as_ref()
            .filter(|snap| snap.origin != SessionOrigin::Direct || snap.agent != agent)
            .and_then(|snap| snap.external_session_id.as_deref());
        let requested_resume_id = resume_external_session_id.map(str::trim);
        let start_fresh = requested_resume_id == Some("");
        let prior_external_session_id = match requested_resume_id {
            Some(id) if !id.is_empty() && Some(id) != incompatible_id => Some(id),
            Some(_) => None,
            None => direct_snapshot
                .filter(|snap| snap.status == SessionStatus::Completed)
                .and_then(|snap| snap.external_session_id.as_deref()),
        }
        .map(str::to_owned);

        // 切り替えは次のターンから効く。前回と違うアカウントで再開できないなら、
        // 再開を諦めて Chiasma の引き継ぎ文脈で新しいセッションとして続ける。
        let agent_slug = Self::agent_kind_slug(&agent);
        let launch_account = self.resolve_launch_account(agent_slug);
        let prior_external_session_id = prior_external_session_id.filter(|id| {
            self.resume_allowed(session_id, agent_slug, &launch_account, id)
        });

        let last_orch_rev = lock_or_recover(&self.last_direct_handoff_ts)
            .get(session_id)
            .copied()
            .unwrap_or(0);
        let (orch_handoff, max_orch_rev) = self
            .orchestrator
            .build_handoff_context_for_direct_turn(session_id, last_orch_rev);
        if !orch_handoff.is_empty() && max_orch_rev > 0 {
            lock_or_recover(&self.last_direct_handoff_ts)
                .insert(session_id.to_string(), max_orch_rev);
        }

        let base_continuity_context = if prior_external_session_id.is_some() {
            resume_handoff.to_string()
        } else if !recovery_context.trim().is_empty() {
            recovery_context.to_string()
        } else if !start_fresh {
            prior_snapshot.as_ref().map(build_snapshot_recovery_context).unwrap_or_default()
        } else {
            String::new()
        };
        let continuity_context = if orch_handoff.is_empty() {
            base_continuity_context
        } else if base_continuity_context.is_empty() {
            orch_handoff
        } else {
            format!("{}{}", base_continuity_context, orch_handoff)
        };

        let valid_images = attachments::sanitize_turn_image_paths(
            image_paths,
            &[live_wt.path.as_str(), active_repo.as_str()],
        );
        let image_context = attachments::image_prompt_section(&valid_images);

        let tc_id = match agent {
            AgentKind::ClaudeCode => "claude_code",
            AgentKind::Codex => "codex",
            AgentKind::Antigravity | AgentKind::Custom(_) => "antigravity",
        };
        let (spine_delta_capsule, spine_target_seq, spine_target_epic_rev) =
            self.peek_spine_delta_capsule(
                session_id,
                tc_id,
                prior_external_session_id.is_some(),
                &live_wt.path,
            );
        let spine_prefix = if spine_delta_capsule.is_empty() {
            String::new()
        } else {
            format!("{}\n\n", spine_delta_capsule)
        };

        let effective_user_prompt =
            format!("{}{}{}{}", spine_prefix, continuity_context, prompt, image_context);
        let is_resume_turn = prior_external_session_id.is_some();
        let outer_context: Option<String> = if is_resume_turn {
            None
        } else {
            let project_ctx = self.active_project_prompt_context();
            let cross_compiled = {
                let profile = lock_or_recover(&self.harness_profile);
                HarnessCrossCompiler::build_provider_system_append_with_project(
                    Path::new(&active_repo),
                    &agent,
                    harness_mode,
                    &profile,
                    session_id,
                    &live_wt.branch,
                    &live_wt.path,
                    Some(&project_ctx),
                )
            };
            let min_ctx = cross_compiled;
            Some(match harness_mode {
                HarnessMode::NativeFirst => min_ctx,
                HarnessMode::Coexist => {
                    if chiasma_only_manifest.is_empty() {
                        min_ctx
                    } else {
                        format!("{}\n\n{}", min_ctx, chiasma_only_manifest)
                    }
                }
                HarnessMode::Strict => {
                    format!("{}\n\n{}", min_ctx, skills_manifest)
                }
            })
        };

        let effective_approval_mode = approval_mode
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("ask_permission");
        self.set_session_approval_mode(session_id, effective_approval_mode);
        let md = format!(
            "# {}\n\n- Session ID: `{}`\n- Branch: `{}`\n- Agent: `{}`\n- Model Variant: `{}`\n- Approval Mode: `{}`\n- Worktree Mode: `{}`\n- Harness Mode: `{}`\n- Harness² Generation: `v{}`\n{}",
            title,
            session_id,
            live_wt.branch,
            agent.display_name(),
            model_variant.unwrap_or("default"),
            effective_approval_mode,
            worktree_mode.unwrap_or("worktree"),
            harness_mode.as_slug(),
            harness_gen_version,
            context_guardrails
        );
        let _ = mgr.write_worktree_task_context(&live_wt.path, &md);

        if wt_root.exists() {
            let chiasma_dir = wt_root.join(".chiasma");
            if fs::create_dir_all(&chiasma_dir).is_ok() {
                if harness_mode != HarnessMode::NativeFirst || kanban_mcp_enabled {
                    let _ = atomic_write_string(&chiasma_dir.join("mcp.json"), &merged_mcp_json);
                }
                let _ = atomic_write_string(&chiasma_dir.join("task.md"), &md);
            }

            if harness_mode != HarnessMode::NativeFirst {
            let codex_dir = wt_root.join(".codex");
            if fs::create_dir_all(&codex_dir).is_ok() {
                let codex_cfg_path = codex_dir.join("config.toml");
                if codex_cfg_path.exists() {
                    if let Ok(existing_toml) = fs::read_to_string(&codex_cfg_path) {
                        let mut additions = String::new();
                        let prefixed = format!("\n{}", codex_toml);
                        for section in prefixed.split("\n[mcp_servers.") {
                            if let Some(key_end) = section.find(']') {
                                let key = &section[..key_end];
                                if !key.trim().is_empty() && !section.starts_with('[') {
                                    let header = format!("[mcp_servers.{}]", key);
                                    if !existing_toml.contains(&header) {
                                        if !additions.is_empty() {
                                            additions.push('\n');
                                        }
                                        additions.push_str(&header);
                                        additions.push_str(&section[key_end + 1..]);
                                    }
                                }
                            }
                        }
                        if !additions.is_empty() {
                            let mut combined = existing_toml;
                            if !combined.ends_with('\n') {
                                combined.push('\n');
                            }
                            combined.push('\n');
                            combined.push_str(&additions);
                            let _ = atomic_write_string(&codex_cfg_path, &combined);
                        }
                    }
                } else if !codex_toml.trim().is_empty() {
                    let _ = atomic_write_string(&codex_cfg_path, &codex_toml);
                }
            }
            }

            let dep_strategy = if worktree_mode == Some("current_branch") {
                "skip"
            } else {
                worktree_dep_strategy.unwrap_or("auto")
            };
            Self::provision_worktree_skills_and_deps(
                Path::new(&active_repo),
                wt_root,
                &mgr,
                dep_strategy,
            );
        }

        let toolchains_snap = lock_or_recover(&self.toolchains).clone();
        let matched_tc = toolchains_snap.iter().find(|t| t.id == tc_id);
        let is_cli_available = matched_tc.map(|t| t.available).unwrap_or(false);
        let resolved_bin = matched_tc.and_then(|t| t.binary_path.clone());
        if !is_cli_available {
            if let Some(bin_dir) = agent_kanban_core::env_config::agent_bin_dir() {
                return Err(format!(
                    "隔離モード (CHIASMA_AGENT_BIN_DIR={}) でエージェント CLI ({}) のモックが見つからないため送信を停止しました",
                    bin_dir.display(),
                    tc_id
                ));
            }
        }

        let normalized_model_variant =
            model_variant.and_then(|spec| subagents::normalize_model_spec(self, tc_id, spec));
        let effective_variant_ref = normalized_model_variant.as_deref();
        let default_subagent = subagents::SubagentOverrides::default();
        let child = self.resolve_subagent(subagent.unwrap_or(&default_subagent), tc_id);
        let native_model = subagents::native_model(self, tc_id, &child.agent, &child.model);

        let resume_id_ref = prior_external_session_id.as_deref();
        let launch_opts = SessionLaunchOptions {
            resume_session_id: resume_id_ref,
            model_variant: effective_variant_ref,
            approval_mode: Some(effective_approval_mode),
            image_paths: &valid_images,
            harness_mode,
            append_system_prompt: outer_context.as_deref(),
            subagent_model: native_model.as_deref(),
            chiasma_mcp_only: false,
        };

        let bridge_port = self.bridge_port_number();
        let bridge_url = format!("http://127.0.0.1:{}", bridge_port);
        let turn_id = lock_or_recover(&self.direct_turn_ids)
            .get(session_id)
            .cloned()
            .unwrap_or_default();
        let extra_env = launch_account.env_with(vec![
            ("CHIASMA_SESSION_ID".to_string(), session_id.to_string()),
            ("CHIASMA_TURN_ID".to_string(), turn_id),
            ("CHIASMA_PROJECT_ID".to_string(), self.active_project_id()),
            ("CHIASMA_WORKTREE_PATH".to_string(), live_wt.path.clone()),
            ("CHIASMA_BRIDGE_URL".to_string(), bridge_url),
            ("CHIASMA_BRIDGE_TOKEN".to_string(), self.auth_token.clone()),
            ("CHIASMA_PORT".to_string(), bridge_port.to_string()),
        ]);

        if is_cli_available && matches!(agent, AgentKind::Antigravity) {
            let agy_bin = resolved_bin
                .clone()
                .unwrap_or_else(AntigravityAdapter::resolve_binary);
            if !agy_bin.ends_with("antigravity-ide") {
                let acp_mcp_servers = if let Ok(exe_path) = std::env::current_exe() {
                    let exe_str = exe_path.to_string_lossy().to_string();
                    lock_or_recover(&self.tool_registry)
                        .build_acp_mcp_servers(&cua_bin, &exe_str, &extra_env)
                } else {
                    Vec::new()
                };
                let (acp_model_id, acp_thought_level) =
                    acp::split_antigravity_model_and_thought(effective_variant_ref);
                let launch_cmd = acp::build_agy_acp_launch_command(
                    &agy_bin,
                    &live_wt.path,
                    harness_mode,
                    &valid_images,
                );
                let acp_cfg = AcpPromptConfig {
                    cwd: live_wt.path.clone(),
                    prompt: effective_user_prompt.clone(),
                    image_paths: valid_images.clone(),
                    model_id: acp_model_id.clone(),
                    thought_level: acp_thought_level.clone(),
                    approval_mode: approval_mode.map(|s| s.to_string()),
                    system_prompt_append: outer_context.clone(),
                    mcp_servers: acp_mcp_servers,
                    resume_session_id: prior_external_session_id.clone().or_else(|| {
                        resume_external_session_id.map(|_| String::new())
                    }),
                    resume_recovery_prompt: (is_resume_turn && !recovery_context.is_empty())
                        .then(|| format!("{recovery_context}{prompt}{image_context}")),
                    harness_mode,
                    unattended: approval_mode.is_some_and(acp::is_unattended_approval),
                };
                let (pid, acp_sid, reused) =
                    self.runner
                        .run_acp_turn(session_id, &launch_cmd, &acp_cfg)?;
                self.commit_launch_account(session_id, agent_slug, &launch_account, prior_external_session_id.as_deref());
                self.register_session_project_origin(session_id, &active_repo);
                self.commit_spine_provider_sync(
                    session_id,
                    tc_id,
                    spine_target_seq,
                    spine_target_epic_rev,
                );
                let cmd_preview = format!(
                    "{} {} [acp session={} reused={} model={} thought={} mode={}]",
                    launch_cmd.program,
                    launch_cmd.args.join(" "),
                    acp_sid,
                    reused,
                    acp_model_id.as_deref().unwrap_or("default"),
                    acp_thought_level.as_deref().unwrap_or("default"),
                    acp::map_approval_mode_to_acp(approval_mode)
                );
                return Ok((
                    session_id.to_string(),
                    pid,
                    live_wt,
                    cmd_preview,
                    harness_gen_version,
                ));
            }
        }

        if is_cli_available && matches!(agent, AgentKind::Codex) {
            let mut plan = CodexAdapter::build_launch_plan_with_options(
                &live_wt.path,
                &effective_user_prompt,
                &launch_opts,
            );
            if let Some(bin_path) = resolved_bin {
                plan.set_program(bin_path);
            }
            let cmd_preview = format!(
                "{} {}",
                plan.command().program,
                plan.command().args.join(" ")
            );
            let pid = self.runner.spawn_codex_launch_plan(
                session_id,
                &plan,
                SessionOrigin::Direct,
                &extra_env,
            )?;
            self.commit_launch_account(
                session_id,
                agent_slug,
                &launch_account,
                prior_external_session_id.as_deref(),
            );
            self.register_session_project_origin(session_id, &active_repo);
            self.commit_spine_provider_sync(
                session_id,
                tc_id,
                spine_target_seq,
                spine_target_epic_rev,
            );
            return Ok((
                session_id.to_string(),
                pid,
                live_wt,
                cmd_preview,
                harness_gen_version,
            ));
        }

        let (mut launch_cmd, initial_stdin) = if is_cli_available {
            match agent {
                AgentKind::ClaudeCode => (
                    ClaudeCodeAdapter.build_launch_command_with_launch_options(
                        &live_wt.path,
                        &effective_user_prompt,
                        SessionMode::StructuredStream,
                        &launch_opts,
                    ),
                    Vec::new(),
                ),
                AgentKind::Codex => (
                    CodexAdapter::build_exec_json_command_with_launch_options(
                        &live_wt.path,
                        &effective_user_prompt,
                        &launch_opts,
                    ),
                    Vec::new(),
                ),
                AgentKind::Antigravity | AgentKind::Custom(_) => (
                    AntigravityAdapter.build_launch_command_with_launch_options(
                        &live_wt.path,
                        &effective_user_prompt,
                        SessionMode::StructuredStream,
                        &launch_opts,
                    ),
                    Vec::new(),
                ),
            }
        } else {
            (
                AgentLaunchCommand {
                    program: "/bin/sh".to_string(),
                    args: vec![
                        "-c".to_string(),
                        r#"git status --short; git branch --show-current; printf '[Harness² gen v%s] Worktree %s initialized for: %s\n' "$1" "$(pwd)" "$2""#.to_string(),
                        "chiasma-fallback".to_string(),
                        harness_gen_version.to_string(),
                        prompt.to_string(),
                    ],
                    cwd: live_wt.path.clone(),
                    mode: SessionMode::StructuredStream,
                },
                Vec::new(),
            )
        };

        if is_cli_available {
            if let Some(bin_path) = resolved_bin {
                launch_cmd.program = bin_path;
            }
        }

        let cmd_preview = format!("{} {}", launch_cmd.program, launch_cmd.args.join(" "));
        let keep_stdin_open = !initial_stdin.is_empty();

        let pid = self.runner.spawn_session_process_with_origin_and_env(
            session_id,
            agent,
            &launch_cmd,
            &initial_stdin,
            keep_stdin_open,
            SessionOrigin::Direct,
            &extra_env,
        )?;
        self.commit_launch_account(session_id, agent_slug, &launch_account, prior_external_session_id.as_deref());
        self.register_session_project_origin(session_id, &active_repo);
        self.commit_spine_provider_sync(
            session_id,
            tc_id,
            spine_target_seq,
            spine_target_epic_rev,
        );

        Ok((
            session_id.to_string(),
            pid,
            live_wt,
            cmd_preview,
            harness_gen_version,
        ))
    }

    /// Directly updates one of the 8 Harness² components for the active repository and increments its version.
    pub fn update_harness_component(
        &self,
        component_slug: &str,
        content: &str,
        updated_by: &str,
    ) -> Option<HarnessComponentEntry> {
        let kind = HarnessComponentKind::from_slug(component_slug)?;
        let updated = {
            let mut profile = lock_or_recover(&self.harness_profile);
            profile.update_component(kind, content, updated_by)
        };
        if updated.is_some() {
            self.persist_repo_tiers();
        }
        updated
    }

    /// Runs Harness² `Scripts` & `Guardrails` verification against a session's Git Worktree
    /// and records an Experience Reflection lesson into the active `HarnessProfile`.
    pub fn verify_worktree_with_harness(
        &self,
        session_id: &str,
        title: &str,
        branch: &str,
        worktree_path: &str,
    ) -> HarnessWorktreeVerificationResult {
        self.verify_worktree_with_scope(session_id, title, branch, worktree_path, "full")
    }

    /// Runs `"fast"` (compile/typecheck) or `"full"` Harness² verification against a session's Git Worktree.
    pub fn verify_worktree_with_scope(
        &self,
        session_id: &str,
        title: &str,
        branch: &str,
        worktree_path: &str,
        scope: &str,
    ) -> HarnessWorktreeVerificationResult {
        self.verify_worktree_with_scope_in_repo(None, session_id, title, branch, worktree_path, scope)
    }

    /// Runs `"fast"` or `"full"` Harness² verification using the specified repository's `WorktreeManager`
    /// (falling back to the active repository when `repo_root` is `None`).
    pub(crate) fn verify_worktree_with_scope_in_repo(
        &self,
        repo_root: Option<&str>,
        session_id: &str,
        title: &str,
        branch: &str,
        worktree_path: &str,
        scope: &str,
    ) -> HarnessWorktreeVerificationResult {
        let mgr = self.worktree_mgr_for_repo(repo_root);
        let repo_dir = mgr.repo_root().to_string_lossy().into_owned();
        let profile_snapshot = lock_or_recover(&self.harness_profile).clone();
        let mut updated_profile = profile_snapshot.clone();
        let res = self.verification_coordinator.run_deduped(
            &repo_dir,
            worktree_path,
            scope,
            &profile_snapshot,
            session_id,
            branch,
            || {
                Harness2Engine::verify_worktree_with_scope(
                    &mut updated_profile,
                    session_id,
                    title,
                    branch,
                    worktree_path,
                    scope,
                    &mgr,
                    &now_iso8601_utc(),
                )
            },
        );
        // Only persist if this execution actually updated the profile (not a cache/in-flight hit).
        if updated_profile.lessons != profile_snapshot.lessons {
            let mut profile = lock_or_recover(&self.harness_profile);
            *profile = updated_profile;
            drop(profile);
            self.persist_repo_tiers();
        }
        res
    }

    /// Executes a Harness² `Propose–Probe–Compose` cycle across isolated Git Worktrees.
    pub fn run_harness_propose_probe_compose(
        &self,
        task_id: &str,
        task_title: &str,
        base_branch: &str,
    ) -> ProposeProbeComposeResult {
        let mgr = self.current_worktree_mgr();
        let mut profile_clone = lock_or_recover(&self.harness_profile).clone();
        let res = Harness2Engine::run_propose_probe_compose(
            &mut profile_clone,
            task_id,
            task_title,
            base_branch,
            &mgr,
            &now_iso8601_utc(),
        );
        {
            let mut profile = lock_or_recover(&self.harness_profile);
            *profile = profile_clone;
        }
        self.persist_repo_tiers();
        res
    }

    /// Prepares parallel PPC candidate worktrees without holding the harness lock.
    pub fn start_ppc_parallel_run(
        &self,
        task_id: &str,
        task_title: &str,
        base_branch: &str,
    ) -> PreparedPpcRun {
        let mgr = self.current_worktree_mgr();
        let profile_clone = lock_or_recover(&self.harness_profile).clone();
        Harness2Engine::prepare_ppc_candidates(
            &profile_clone,
            task_id,
            task_title,
            base_branch,
            &mgr,
        )
    }

    /// Evaluates finished PPC candidates outside the harness lock and merges the winning lesson/rule back.
    pub fn evaluate_ppc_run(
        &self,
        run_id: &str,
        task_title: &str,
        candidates_input: &[(
            String,
            String,
            AgentKind,
            HarnessComponentKind,
            String,
            String,
            String,
        )],
        cleanup_loser: bool,
    ) -> ProposeProbeComposeResult {
        let mgr = self.current_worktree_mgr();
        let mut profile_clone = lock_or_recover(&self.harness_profile).clone();
        let res = Harness2Engine::evaluate_ppc_candidates(
            &mut profile_clone,
            run_id,
            task_title,
            candidates_input,
            &mgr,
            cleanup_loser,
            &now_iso8601_utc(),
        );
        {
            let mut profile = lock_or_recover(&self.harness_profile);
            *profile = profile_clone;
        }
        self.persist_repo_tiers();
        res
    }

    /// Applies a Harnessing-Level Recursion (Experience Reflection) lesson to the active repository's `HarnessProfile`.
    pub fn record_harness_reflection(
        &self,
        component_slug: &str,
        trigger_source: &str,
        summary: &str,
        patch_rule: &str,
    ) -> HarnessLesson {
        let kind = HarnessComponentKind::from_slug(component_slug)
            .unwrap_or(HarnessComponentKind::Memory);
        let lesson = {
            let mut profile = lock_or_recover(&self.harness_profile);
            let lesson_id = format!("lesson-{}", profile.lessons.len() + 1);
            profile.apply_reflection_lesson(
                &lesson_id,
                kind,
                trigger_source,
                summary,
                patch_rule,
                &now_iso8601_utc(),
            )
        };
        self.persist_repo_tiers();
        lesson
    }

    /// Triggers a cross-agent Self-Healing PR & Conflict resolution loop and spawns the complementary healer agent in the target worktree.
    pub fn trigger_self_healing_pr(
        &self,
        target_id: &str,
        title: &str,
        branch: &str,
        original_worker: AgentKind,
        has_conflict: bool,
        ci_failed: bool,
    ) -> SelfHealingJob {
        self.trigger_self_healing_pr_live(
            target_id,
            title,
            branch,
            original_worker,
            has_conflict,
            ci_failed,
        )
        .0
    }

    /// Extended Self-Healing trigger returning both the `SelfHealingJob` and optional spawned `(session_id, pid)`.
    pub fn trigger_self_healing_pr_live(
        &self,
        target_id: &str,
        title: &str,
        branch: &str,
        original_worker: AgentKind,
        has_conflict: bool,
        ci_failed: bool,
    ) -> (SelfHealingJob, Option<(String, u32)>) {
        let mgr = self.current_worktree_mgr();
        let (_, _, detected_default_branch) = mgr.detect_git_metadata();
        let base_branch =
            if detected_default_branch.trim().is_empty() || detected_default_branch == "HEAD" {
                "main".to_string()
            } else {
                detected_default_branch
            };
        let mut profile_clone = lock_or_recover(&self.harness_profile).clone();
        let (healer_agent, healer_model) = self.self_heal_launch(&original_worker);
        let job = SelfHealingPrEngine::heal_pr_or_worktree(
            &mut profile_clone,
            target_id,
            title,
            branch,
            &healer_agent,
            has_conflict,
            ci_failed,
            &mgr,
            &now_iso8601_utc(),
        );
        {
            let mut profile = lock_or_recover(&self.harness_profile);
            *profile = profile_clone;
        }
        self.persist_repo_tiers();

        let mut spawned = None;
        if Path::new(&job.worktree_path).exists() {
            let heal_prompt = format!(
                "[Self-Healing PR Loop] Target: `{}` (branch `{}`). Diagnose and fix {} in this worktree, then run `{}`.",
                title,
                branch,
                if has_conflict {
                    "merge conflicts"
                } else {
                    "CI/verification failures"
                },
                job.verification_command
            );
            let healer_sid = format!("heal-{}", target_id);
            if let Ok((sid, pid, _, _, _)) = self.spawn_direct_worktree_session_v2(
                &healer_sid,
                title,
                &base_branch,
                job.healer_agent.clone(),
                &heal_prompt,
                healer_model.as_deref(),
                Some("auto_approve"),
                None,
                None,
                Some("skip"),
            ) {
                spawned = Some((sid, pid));
            }
        }

        (job, spawned)
    }

    pub(crate) fn oneshot_toolchain_id(model_id: &str) -> &'static str {
        let is_agy = model_id.starts_with("gemini-")
            || model_id.eq_ignore_ascii_case("agy")
            || model_id.eq_ignore_ascii_case("antigravity");
        let is_openai_o_series = model_id
            .strip_prefix('o')
            .is_some_and(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit));
        let is_codex = !is_agy
            && (model_id.starts_with("gpt-")
                || is_openai_o_series
                || model_id.eq_ignore_ascii_case("codex"));
        if is_agy {
            "antigravity"
        } else if is_codex {
            "codex"
        } else {
            "claude_code"
        }
    }

    /// Compresses a session into an Arc-style `CompressedSessionCapsule`, stopping any live process before
    /// removing its worktree directory (kept while it holds uncommitted or unpushed work; the branch always stays).
    pub fn compress_session_to_capsule(
        &self,
        capsule: CompressedSessionCapsule,
        remove_disk_worktree: bool,
    ) -> CompressedSessionCapsule {
        let _ = self.runner.kill_session(&capsule.session_id);
        if remove_disk_worktree && !capsule.worktree_path.is_empty() {
            let mgr = self.current_worktree_mgr();
            let _ = mgr.reclaim_worktree(&capsule.worktree_path);
        }
        {
            let mut capsules = lock_or_recover(&self.compressed_capsules);
            capsules.retain(|c| c.session_id != capsule.session_id);
            capsules.insert(0, capsule.clone());
        }
        self.persist_repo_tiers();
        capsule
    }

    /// Hydrates (restores) a compressed session capsule back into a live Git Worktree on disk.
    pub fn hydrate_session_from_capsule(
        &self,
        session_id: &str,
        base_branch: &str,
    ) -> Option<(CompressedSessionCapsule, WorktreeInfo)> {
        let capsule = {
            let mut capsules = lock_or_recover(&self.compressed_capsules);
            let pos = capsules.iter().position(|c| c.session_id == session_id)?;
            capsules.remove(pos)
        };
        let mgr = self.current_worktree_mgr();
        let wt = SemanticSessionArchiver::hydrate_capsule(&capsule, base_branch, &mgr);
        self.persist_repo_tiers();
        Some((capsule, wt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_kanban_core::context_spine::build_token_safe_delta_capsule;

    fn wait_for_path_with<T>(
        path: &Path,
        timeout: std::time::Duration,
        label: &str,
        mut ready: impl FnMut(&Path) -> Option<T>,
    ) -> T {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(value) = ready(path) {
                return value;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out after {:?} waiting for {label} {}",
                timeout,
                path.display()
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    pub(crate) fn wait_for_file(path: &Path, timeout: std::time::Duration) {
        wait_for_path_with(path, timeout, "file", |p| p.exists().then_some(()));
    }

    pub(crate) fn wait_for_non_empty_file(path: &Path, timeout: std::time::Duration) -> String {
        wait_for_path_with(path, timeout, "non-empty file", |p| {
            fs::read_to_string(p).ok().filter(|s| !s.is_empty())
        })
    }

    fn workspace_test_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "agent-kanban-bridge-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    fn git_ok(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git execution");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn test_snapshot_recovery_deduplicates_streamed_reply() {
        let snapshot = SessionStreamSnapshot {
            session_id: "test".to_string(),
            agent: AgentKind::Antigravity,
            origin: SessionOrigin::Direct,
            pid: None,
            turn_seq: 1,
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Completed,
            events: vec![
                StructuredSessionEvent::AgentDelta { text: "修正".into() },
                StructuredSessionEvent::AgentDelta { text: "しました".into() },
                StructuredSessionEvent::AgentMessage { text: "修正しました".into() },
                StructuredSessionEvent::ToolCall {
                    id: "read".into(),
                    tool_name: "Read".into(),
                    input_summary: "screenshot.png".into(),
                },
                StructuredSessionEvent::AgentDelta { text: "添付も確認しました".into() },
            ],
            raw_lines: vec![],
        };
        let context = build_snapshot_recovery_context(&snapshot);
        assert_eq!(context.matches("修正しました").count(), 1);
        assert!(context.contains("screenshot.png"));
        assert!(context.contains("添付も確認しました"));
    }

    /// テストは状態を何十回も作る。そのたびに見つけたエージェント CLI を起動すると、
    /// 利用者のアカウントでサインインしてしまう（`agy` は起動のたびに Google へサインインする）。
    #[test]
    fn test_state_finds_no_host_agent_cli_in_tests() {
        let repo = workspace_test_dir();
        let state = DesktopAppState::new(repo.to_str().unwrap());
        let demo = DesktopAppState::new_demo("/workspace/agent-kanban");
        let pinned = agent_kanban_core::env_config::agent_bin_dir();
        let probed = [state.get_toolchains(), state.refresh_toolchains(), demo.get_toolchains()];
        for tc in probed.concat() {
            let is_agent_cli = matches!(tc.id.as_str(), "claude_code" | "codex" | "antigravity");
            if let (true, Some(bin)) = (is_agent_cli, &tc.binary_path) {
                assert!(
                    pinned.as_deref().is_some_and(|dir| Path::new(bin).starts_with(dir)),
                    "テストがホストの {} を見つけた: {bin}",
                    tc.id
                );
            }
        }
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn test_desktop_app_state_end_to_end() {
        let state = DesktopAppState::new_demo("/workspace/agent-kanban");
        assert!(!state.get_toolchains().is_empty());
        assert!(state.auth_token.len() >= 32);

        let (_, handoff) = state.move_card_column("issue-104", ColumnId::InReview);
        let handoff = handoff.expect("should trigger Claude -> Codex handoff");
        assert_eq!(handoff.previous_agent, Some(AgentKind::ClaudeCode));
        assert_eq!(handoff.next_agent, AgentKind::Codex);

        let (codex_cmd, stdin_handshake) = DesktopAppState::prepare_agent_launch(
            &AgentKind::Codex,
            "/workspace/agent-kanban/.worktrees/issue-104",
            "Review diff",
            None,
            SessionMode::StructuredStream,
        );
        assert_eq!(codex_cmd.program, "codex");
        assert_eq!(codex_cmd.args, vec!["app-server", "--stdio"]);
        assert_eq!(stdin_handshake.len(), 2);
        assert!(stdin_handshake[0].contains(r#""method":"initialize""#));
        assert!(stdin_handshake[1].contains(r#""method":"thread/start""#));

        let gh_args = state
            .build_github_sync_args("issue-104")
            .expect("should generate gh cli sync args");
        assert!(gh_args.contains(&"status:in-review".to_string()));
        let mcp_tools = state.list_mcp_tools();
        assert_eq!(mcp_tools.len(), 29);
        for name in [
            "chiasma_session_links_read",
            "chiasma_session_link_add",
            "chiasma_session_link_remove",
            "chiasma_session_propose",
        ] {
            assert!(mcp_tools.iter().any(|t| t.name == name), "missing tool {name}");
        }
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_workspace_state_restore_failures_block_saves() {
        let repo = workspace_test_dir();
        let repo_path = repo.to_str().unwrap();
        let state = DesktopAppState::new(repo_path);
        let path = repo.join(".chiasma/workspace-state.json");
        let backup = path.with_file_name("workspace-state.json.corrupt.bak");
        let empty = DesktopAppState::EMPTY_WORKSPACE_STATE;
        let assert_protected = |state: &DesktopAppState, expected: &str| {
            let execution = format!(
                r#"{{"workspaceRepository":"{}","executionConfigVersion":20,"executionConfig":{{"mode":"standard"}}}}"#,
                escape_json_str(&state.current_repo_path())
            );
            for endpoint in ["/api/workspace/restore", "/api/workspace/state"] {
                let response = server::LocalBridgeServer::route_request(
                    state,
                    "GET",
                    endpoint,
                    "",
                );
                let payload = JsonValue::parse(&response).unwrap();
                assert!(
                    payload
                        .get("error")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|message| message.contains(expected)),
                    "{response}"
                );
                assert!(payload.get("quickSessions").is_none());
                assert!(payload.get("state").is_none());
            }
            for (endpoint, body) in [
                ("/api/workspace/state", empty),
                ("/api/workspace/execution-settings", execution.as_str()),
            ] {
                let response =
                    server::LocalBridgeServer::route_request(state, "POST", endpoint, body);
                let payload = JsonValue::parse(&response).unwrap();
                assert!(
                    payload
                        .get("error")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|message| message.contains(expected)),
                    "{response}"
                );
            }
        };

        fs::create_dir(&path).unwrap();
        assert_protected(&state, "failed to read workspace state");
        assert!(path.is_dir());
        fs::remove_dir(&path).unwrap();

        fs::write(&path, "").unwrap();
        assert_protected(&state, "workspace state is empty");
        assert_eq!(fs::read(&path).unwrap(), b"");

        let corrupt = "{corrupt json!!!";
        fs::write(&path, corrupt).unwrap();
        assert_protected(&state, "invalid JSON");
        assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);
        assert_eq!(fs::read_to_string(&backup).unwrap(), corrupt);

        fs::write(&path, "{}").unwrap();
        assert_protected(&state, "invalid workspace session lists");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        assert_eq!(fs::read_to_string(&backup).unwrap(), corrupt);

        let invalid_states = [
            (r#"{ "quickSessions":[], "workspaceRepository":"/other" }"#, "workspaceRepository"),
            (r#"{ "quickSessions":[], "workspaceRepository":"" }"#, "workspaceRepository"),
            (r#"{ "quickSessions":[], "workspaceRepository":null }"#, "workspaceRepository"),
            (r#"{ "quickSessions":[], "workspaceSaveVersion":"1" }"#, "workspaceSaveVersion"),
            (r#"{ "quickSessions":[], "workspaceSaveVersion":null }"#, "workspaceSaveVersion"),
            (r#"{ "quickSessions":[], "workspaceSaveVersion":-1 }"#, "workspaceSaveVersion"),
            (r#"{ "quickSessions":[], "workspaceSaveVersion":1.5 }"#, "workspaceSaveVersion"),
            (r#"{ "quickSessions":[], "workspaceSaveVersion":9007199254740992 }"#, "workspaceSaveVersion"),
            (r#"{ "quickSessions":[], "workspaceSaveVersion":01 }"#, "invalid JSON"),
            (r#"{ "quickSessions":[{"id":"\q"}] }"#, "invalid JSON"),
            (r#"{ "quickSessions":[], "error":null }"#, "invalid workspace state"),
            (r#"{ "quickSessions":[], "epics":null }"#, "invalid workspace session lists"),
            (r#"{ "quickSessions":[null] }"#, "invalid workspace session lists"),
            (r#"{ "epics":[{"id":"epic","items":{}}] }"#, "invalid workspace session lists"),
            (r#"{ "quickSessions":[{"id":"quick","sessionLogs":{}}] }"#, "invalid workspace session lists"),
        ];
        let legacy_repo = workspace_test_dir();
        let legacy_state = DesktopAppState::new(legacy_repo.to_str().unwrap());
        let legacy_file = legacy_repo.join(".agent-kanban/workspace-state.json");
        fs::create_dir(legacy_file.parent().unwrap()).unwrap();
        for (invalid, expected) in invalid_states {
            fs::write(&path, invalid).unwrap();
            assert_protected(&state, expected);
            assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
            fs::remove_file(&path).unwrap();

            fs::write(&legacy_file, invalid).unwrap();
            assert_protected(&legacy_state, expected);
            assert!(!legacy_repo.join(".chiasma/workspace-state.json").exists());
            assert_eq!(fs::read_to_string(&legacy_file).unwrap(), invalid);

            let error = state.save_workspace_state_json(invalid).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
        fs::remove_dir_all(&legacy_repo).unwrap();

        let old_backup = path.with_file_name("workspace-state.json.corrupt.123.bak");
        fs::rename(&backup, &old_backup).unwrap();
        let legacy = repo.join(".agent-kanban/workspace-state.json");
        fs::create_dir(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, empty).unwrap();
        let restarted = DesktopAppState::new(repo_path);
        assert_protected(&restarted, "a corruption backup exists");
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&old_backup).unwrap(), corrupt);
        assert_eq!(fs::read_to_string(&legacy).unwrap(), empty);

        let healthy_repo = workspace_test_dir();
        let healthy_state = DesktopAppState::new(healthy_repo.to_str().unwrap());
        assert!(healthy_state.switch_repository(repo_path).is_err());
        assert_eq!(
            healthy_state.current_repo_path(),
            healthy_repo.to_str().unwrap()
        );

        // Explicitly restoring a valid state allows loading again and leaves the backup intact.
        fs::write(&path, empty).unwrap();
        assert_eq!(restarted.load_workspace_state_json().unwrap(), empty);
        restarted.save_workspace_state_json(empty).unwrap();
        assert_eq!(fs::read_to_string(&old_backup).unwrap(), corrupt);
        fs::remove_dir_all(&healthy_repo).unwrap();
        fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn test_workspace_saves_reject_invalid_execution_config_versions() {
        let repo = workspace_test_dir();
        let state = DesktopAppState::new(repo.to_str().unwrap());
        let path = repo.join(".chiasma/workspace-state.json");
        let saved = r#"{ "workspaceSaveVersion":10, "quickSessions":[{"id":"saved","sessionLogs":[{"content":"saved history"}]}], "uiSessionState":{"executionConfigVersion":20,"executionConfig":{"mode":"standard"}} }"#;
        state.save_workspace_state_json(saved).unwrap();
        let repository = escape_json_str(&state.current_repo_path());

        for version in ["42.5", "9007199254740992"] {
            let individual = format!(
                r#"{{"workspaceRepository":"{repository}","executionConfigVersion":{version},"executionConfig":{{"mode":"orchestrator"}}}}"#
            );
            let full = format!(
                r#"{{"workspaceSaveVersion":11,"quickSessions":[],"uiSessionState":{{"executionConfigVersion":{version},"executionConfig":{{"mode":"orchestrator"}}}}}}"#
            );
            for (endpoint, body) in [
                ("/api/workspace/execution-settings", individual.as_str()),
                ("/api/workspace/state", full.as_str()),
            ] {
                let response =
                    server::LocalBridgeServer::route_request(&state, "POST", endpoint, body);
                assert!(
                    JsonValue::parse(&response)
                        .unwrap()
                        .get("error")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|message| message.contains("executionConfigVersion")),
                    "{endpoint} accepted {version} or returned an unexpected error: {response}"
                );
                assert_eq!(fs::read(&path).unwrap(), saved.as_bytes());
            }
        }

        fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn test_workspace_state_rejects_unversioned_save_over_versioned_history() {
        let repo = workspace_test_dir();
        let repo_path = repo.to_str().unwrap();
        let state = DesktopAppState::new(repo_path);
        let path = repo.join(".chiasma/workspace-state.json");
        let saved = r#"{ "workspaceSaveVersion":0, "quickSessions":[{"id":"saved","sessionLogs":[{"content":"saved history"}]}] }"#;
        state.save_workspace_state_json(saved).unwrap();

        // A full save without a workspace version must also leave composer settings untouched.
        let unversioned = r#"{"quickSessions":[],"uiSessionState":{"executionConfigVersion":30,"executionConfig":{"mode":"standard"}}}"#;
        let response = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/state",
            unversioned,
        );
        let error = JsonValue::parse(&response).unwrap();
        assert_eq!(
            error.get("status").and_then(JsonValue::as_str),
            Some("error")
        );
        assert!(error
            .get("error")
            .and_then(JsonValue::as_str)
            .is_some_and(|message| message.contains("workspaceSaveVersion")));
        assert_eq!(fs::read(&path).unwrap(), saved.as_bytes());

        let restarted = DesktopAppState::new(repo_path);
        let restored =
            server::LocalBridgeServer::route_request(&restarted, "GET", "/api/workspace/restore", "");
        assert_eq!(
            JsonValue::parse(&restored)
                .unwrap()
                .pointer("/state/quickSessions/0/sessionLogs/0/content")
                .and_then(JsonValue::as_str),
            Some("saved history")
        );
        fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn test_workspace_state_can_save_the_last_session_being_deleted() {
        let repo = workspace_test_dir();
        let repo_path = repo.to_str().unwrap();
        let state = DesktopAppState::new(repo_path);
        let path = repo.join(".chiasma/workspace-state.json");
        assert_eq!(
            state.load_workspace_state_json().unwrap(),
            DesktopAppState::EMPTY_WORKSPACE_STATE
        );
        assert!(!path.exists());
        let with_session = r#"{"quickSessions":[{"id":"last-session","sessionLogs":[{"id":"turn","content":"restored history"}]}]}"#;
        let legacy = repo.join(".agent-kanban/workspace-state.json");
        fs::create_dir(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, with_session).unwrap();
        let restored = server::LocalBridgeServer::route_request(
            &state,
            "GET",
            "/api/workspace/restore",
            "",
        );
        assert_eq!(
            JsonValue::parse(&restored)
                .unwrap()
                .pointer("/state/quickSessions/0/sessionLogs/0/content")
                .and_then(JsonValue::as_str),
            Some("restored history")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), with_session);
        assert_eq!(fs::read_to_string(&legacy).unwrap(), with_session);
        let deleted = r#"{"quickSessions":[],"workspaceSaveVersion":2}"#;
        state.save_workspace_state_json(deleted).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), deleted);
        let restarted = DesktopAppState::new(repo_path);
        assert_eq!(restarted.load_workspace_state_json().unwrap(), deleted);
        fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_local_bridge_routes_and_clean_state() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "agent-kanban-bridge-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::create_dir_all(&tmp_dir);
        let repo_str = tmp_dir.to_string_lossy().to_string();

        let state = DesktopAppState::new(&repo_str);
        assert!(state.get_board().cards.is_empty());

        let initial_state_json =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/workspace/state", "");
        assert!(initial_state_json.contains(r#""epics":[]"#));
        assert!(initial_state_json.contains(r#""quickSessions":[]"#));

        let saved_payload = r#"{"epics":[{"id":"epic-1","name":"Auth Refactor","items":[]}],"quickSessions":[]}"#;
        let save_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/state",
            saved_payload,
        );
        assert!(save_resp.contains(r#""status":"ok""#));

        let loaded_after =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/workspace/state", "");
        assert_eq!(loaded_after, saved_payload);

        let execution_path = "/api/workspace/execution-settings";
        let newer_execution = format!(
            r#"{{"workspaceRepository":"{}","executionConfigVersion":20,"executionConfig":{{"mode":"orchestrator"}},"goalMode":false}}"#,
            escape_json_str(&state.current_repo_path())
        );
        let execution_saved = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            execution_path,
            &newer_execution,
        );
        assert_eq!(execution_saved, r#"{"status":"ok"}"#);
        let after_execution = JsonValue::parse(&state.load_workspace_state_json().unwrap()).unwrap();
        assert_eq!(
            after_execution
                .pointer("/epics/0/name")
                .and_then(JsonValue::as_str),
            Some("Auth Refactor")
        );

        let older_execution = newer_execution
            .replace(":20,", ":10,")
            .replace("orchestrator", "standard");
        assert_eq!(
            server::LocalBridgeServer::route_request(
                &state,
                "POST",
                execution_path,
                &older_execution
            ),
            r#"{"status":"ok"}"#
        );
        let late_snapshot = r#"{"epics":[],"quickSessions":[],"workspaceSaveVersion":100,"uiSessionState":{"centerMode":"focus_card","executionConfigVersion":10,"executionConfig":{"mode":"standard"},"goalMode":true}}"#;
        state.save_workspace_state_json(late_snapshot).unwrap();
        let merged = JsonValue::parse(&state.load_workspace_state_json().unwrap()).unwrap();
        assert_eq!(
            merged
                .pointer("/uiSessionState/executionConfig/mode")
                .and_then(JsonValue::as_str),
            Some("orchestrator")
        );
        assert_eq!(
            merged
                .pointer("/uiSessionState/goalMode")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            merged
                .pointer("/uiSessionState/centerMode")
                .and_then(JsonValue::as_str),
            Some("focus_card")
        );

        // The fast settings request may be delayed or lost while the full save arrives late.
        let late_with_newer_execution = r#"{"epics":[],"quickSessions":[],"workspaceSaveVersion":99,"uiSessionState":{"centerMode":"landing","executionConfigVersion":30,"executionConfig":{"mode":"standard","standard":{"agent":"codex","modelId":"gpt-6.2-astra","effort":"high"}},"goalMode":false}}"#;
        assert_eq!(
            server::LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/workspace/state",
                late_with_newer_execution,
            ),
            r#"{"status":"ok","workspaceSaved":false}"#
        );
        state.save_composer_execution_settings_json(&newer_execution).unwrap();
        state.save_workspace_state_json(late_snapshot).unwrap();
        let restarted = DesktopAppState::new(&repo_str);
        let restored = JsonValue::parse(&restarted.load_workspace_state_json().unwrap()).unwrap();
        assert_eq!(restored.pointer("/workspaceSaveVersion").and_then(JsonValue::as_u64), Some(100));
        assert_eq!(restored.pointer("/uiSessionState/centerMode").and_then(JsonValue::as_str), Some("focus_card"));
        assert_eq!(restored.pointer("/uiSessionState/executionConfigVersion").and_then(JsonValue::as_u64), Some(30));
        assert_eq!(restored.pointer("/uiSessionState/executionConfig/standard/effort").and_then(JsonValue::as_str), Some("high"));

        let info_resp =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/workspace/info", "");
        assert!(info_resp.contains(r#""userName":"#));
        assert!(info_resp.contains(r#""repoName":"#));
        assert!(info_resp.contains(r#""currentBranch":"#));

        let harness_resp =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/harness/state", "");
        assert!(harness_resp.contains(r#""components":["#));
        assert!(harness_resp.contains(r#""system_prompt""#));

        let ppc_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/harness/propose-probe-compose",
            r#"{"task_id":"t-1","task_title":"Optimize parser","base_branch":"main"}"#,
        );
        assert!(ppc_resp.contains(r#""winningCandidateId":"#));

        let heal_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/pr/self-heal",
            r#"{"target_id":"pr-9","title":"Fix auth","branch":"feat/auth","original_worker":"claude_code","has_conflict":true,"ci_failed":true}"#,
        );
        assert!(heal_resp.contains(r#""healerAgent":"codex""#));

        let compress_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/compress",
            r#"{"session_id":"qs-1","title":"Spike regex","agent":"claude_code","worktree_branch":"feat/spike-regex","reason":"親ブランチ統合済み"}"#,
        );
        assert!(compress_resp.contains(r#""sessionId":"qs-1""#));

        let hydrate_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/hydrate",
            r#"{"session_id":"qs-1","base_branch":"main"}"#,
        );
        assert!(hydrate_resp.contains(r#""sessionId":"qs-1""#));

        let files_resp =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/workspace/files", "");
        assert!(files_resp.contains(r#""status":"ok""#));

        // Non-git dir / nonexistent branch must return real error, not fake success
        let pr_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/create-pr",
            r#"{"branch":"feat/spike-regex","base_branch":"main","title":"Spike regex"}"#,
        );
        assert!(pr_resp.contains(r#""status":"error""#));

        let merge_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/merge",
            r#"{"branch":"feat/spike-regex","base_branch":"main"}"#,
        );
        assert!(merge_resp.contains(r#""status":"error""#));

        let stop_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/stop",
            r#"{"session_id":"qs-1"}"#,
        );
        assert!(stop_resp.contains(r#""status":"ok""#));

        let comp_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/harness/component",
            r#"{"component":"memory","content":"Always run cargo test before merge","updated_by":"User Edit"}"#,
        );
        assert!(comp_resp.contains(r#""version":2"#));

        let verify_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/harness/verify-worktree",
            r#"{"session_id":"qs-1","title":"Spike regex","branch":"feat/spike-regex"}"#,
        );
        assert!(verify_resp.contains(r#""lesson":"#));

        // Switch to a real initialized Git repository to verify live worktree diff/commit/merge
        let tmp_repo_b = tmp_dir.join("repo-b");
        let _ = fs::create_dir_all(&tmp_repo_b);
        git_ok(&tmp_repo_b, &["init", "-b", "main"]);
        git_ok(&tmp_repo_b, &["config", "user.email", "test@chiasma.dev"]);
        git_ok(&tmp_repo_b, &["config", "user.name", "Chiasma Test"]);
        fs::write(tmp_repo_b.join("README.md"), "init\n").unwrap();
        git_ok(&tmp_repo_b, &["add", "README.md"]);
        git_ok(&tmp_repo_b, &["commit", "-m", "init"]);

        let switch_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/switch-repo",
            &format!(r#"{{"repo_path":"{}"}}"#, tmp_repo_b.to_string_lossy()),
        );
        assert!(switch_resp.contains(r#""repoName":"#));
        let repo_b_state =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/workspace/state", "");
        assert!(repo_b_state.contains(r#""epics":[]"#));
        assert!(!repo_b_state.contains("Auth Refactor"));

        let mgr = state.current_worktree_mgr();
        let spec = mgr.compute_worktree_spec("card-real", "real-feature", "main");
        let wt = mgr.ensure_worktree(&spec).expect("real git worktree created");
        fs::write(Path::new(&wt.path).join("feature.txt"), "line1\nline2\n").unwrap();
        let commit_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/commit",
            &format!(
                r#"{{"worktree_path":"{}","message":"Add feature file"}}"#,
                escape_json_str(&wt.path)
            ),
        );
        assert!(commit_resp.contains(r#""status":"ok""#), "commit_resp={}", commit_resp);

        let real_merge_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/merge",
            &format!(
                r#"{{"branch":"{}","base_branch":"main"}}"#,
                escape_json_str(&wt.branch)
            ),
        );
        assert!(real_merge_resp.contains(r#""status":"ok""#), "merge_resp={}", real_merge_resp);
        assert!(tmp_repo_b.join("feature.txt").exists());

        // Verify Right Panel Terminal exec + Harness² Guardrails block
        let term_ok = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/terminal/exec",
            r#"{"command":"echo right-panel-terminal-ready"}"#,
        );
        assert!(term_ok.contains(r#""status":"ok""#));
        assert!(term_ok.contains("right-panel-terminal-ready"));

        let term_blocked = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/terminal/exec",
            r#"{"command":"rm -rf /"}"#,
        );
        assert!(term_blocked.contains(r#""status":"blocked""#));

        // Verify Right Panel File write & read
        let fw_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/file-write",
            r#"{"file_path":"notes.md","content":"hello from right panel"}"#,
        );
        assert!(fw_resp.contains(r#""status":"ok""#));
        let fr_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/file-read",
            r#"{"file_path":"notes.md"}"#,
        );
        assert!(fr_resp.contains("hello from right panel"));

        // Verify the browser routes without invoking a live macOS capture or driver.
        let nav_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/browser/navigate",
            r#"{"url":"127.0.0.1:43110"}"#,
        );
        assert!(nav_resp.contains(r#""status":"ok""#));
        assert!(nav_resp.contains("127.0.0.1:43110"));

        let b_act = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/browser/action",
            r#"{"url":"http://127.0.0.1:43110","action_type":"agent_goal","goal":"UI要素の整合性確認"}"#,
        );
        assert!(JsonValue::parse(&b_act).is_ok());

        let cua_status = server::LocalBridgeServer::route_request(
            &state,
            "GET",
            "/api/cua/status",
            "",
        );
        assert!(cua_status.contains(r#""status":"ok""#));
        assert!(cua_status.contains(r#""engine":"trycua/cua (cua-driver)""#));

        let pr_ready_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/pr-ready",
            r#"{"branch":"feat/card-101-test"}"#,
        );
        assert!(pr_ready_resp.contains(r#""status":"ok""#));

        // Verify standard SKILL.md and .mcp.json discovery + non-destructive merge
        let skill_dir = tmp_repo_b.join(".agents/skills/db-migrator");
        let _ = fs::create_dir_all(skill_dir.join("scripts"));
        let _ = fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: db-migrator\ndescription: Run safe database migrations\nallowed-tools: [Bash, Read]\n---\n# DB Migrator\n",
        );
        let _ = fs::write(
            tmp_repo_b.join(".mcp.json"),
            r#"{"mcpServers":{"postgres-db":{"command":"npx","args":["-y","@modelcontextprotocol/server-postgres"],"env":{"PG_URL":"postgres://localhost/test"}},"remote-docs":{"type":"http","url":"https://mcp.example.com/mcp"}}}"#,
        );
        let reg_resp =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/tools/registry", "");
        assert!(reg_resp.contains("db-migrator"));
        assert!(reg_resp.contains("scripts/"));
        assert!(reg_resp.contains("postgres-db"));
        assert!(reg_resp.contains("PG_URL"));
        assert!(reg_resp.contains("remote-docs"));
        assert!(reg_resp.contains("https://mcp.example.com/mcp"));

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_wave2_practical_endpoints() {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_repo = std::env::temp_dir().join(format!("chiasma-wave2-api-{}", nanos));
        fs::create_dir_all(&tmp_repo).unwrap();

        assert!(std::process::Command::new("git")
            .current_dir(&tmp_repo)
            .args(["init", "-b", "main"])
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .current_dir(&tmp_repo)
            .args(["config", "user.email", "wave2@chiasma.dev"])
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .current_dir(&tmp_repo)
            .args(["config", "user.name", "Chiasma Wave2"])
            .status()
            .unwrap()
            .success());
        fs::write(tmp_repo.join("hello.rs"), "fn main() {\n    println!(\"CHIASMA_NEEDLE\");\n}\n").unwrap();
        assert!(std::process::Command::new("git")
            .current_dir(&tmp_repo)
            .args(["add", "."])
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .current_dir(&tmp_repo)
            .args(["commit", "-m", "init"])
            .status()
            .unwrap()
            .success());

        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());

        // 1. POST /api/attachments/save (1x1 transparent PNG base64)
        let png_1x1 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
        let attach_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/attachments/save",
            &format!(r#"{{"data_url":"{}","filename":"clip.png"}}"#, png_1x1),
        );
        let attach_json = JsonValue::parse(&attach_resp).expect("valid attach json");
        assert_eq!(attach_json.get("status").and_then(|v| v.as_str()), Some("ok"));
        let saved_path = attach_json.get("path").and_then(|v| v.as_str()).unwrap();
        assert!(Path::new(saved_path).is_file());
        assert!(attach_json
            .get("relPath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .starts_with(".chiasma/attachments/"));

        // 2. POST /api/workspace/search
        let search_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/search",
            r#"{"query":"CHIASMA_NEEDLE"}"#,
        );
        let search_json = JsonValue::parse(&search_resp).expect("valid search json");
        assert_eq!(search_json.get("status").and_then(|v| v.as_str()), Some("ok"));
        let matches = search_json.get("matches").and_then(|v| v.as_array()).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].get("file").and_then(|v| v.as_str()), Some("hello.rs"));
        assert_eq!(matches[0].get("line").and_then(|v| v.as_u64()), Some(2));

        // 3. POST /api/worktree/discard-file
        fs::write(tmp_repo.join("hello.rs"), "fn main() { /* dirty */ }\n").unwrap();
        let discard_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/discard-file",
            r#"{"file_path":"hello.rs"}"#,
        );
        assert!(discard_resp.contains(r#""status":"ok""#));
        assert!(discard_resp.contains(r#""is_clean":true"#));
        assert!(fs::read_to_string(tmp_repo.join("hello.rs"))
            .unwrap()
            .contains("CHIASMA_NEEDLE"));

        // 4. POST /api/workspace/file-delete (create then delete, refuse .git)
        fs::write(tmp_repo.join("temp_del.txt"), "bye\n").unwrap();
        let del_git = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/file-delete",
            r#"{"file_path":".git/config"}"#,
        );
        assert!(del_git.contains(r#""status":"error""#));

        let del_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/file-delete",
            r#"{"file_path":"temp_del.txt"}"#,
        );
        assert!(del_resp.contains(r#""deleted":true"#));
        assert!(!tmp_repo.join("temp_del.txt").exists());

        let _ = fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    fn test_dev_preview_dist_dir_and_token_isolation() {
        struct EnvGuard {
            key: &'static str,
            prev: Option<std::ffi::OsString>,
        }
        impl EnvGuard {
            fn set(key: &'static str, val: &str) -> Self {
                let prev = std::env::var_os(key);
                std::env::set_var(key, val);
                Self { key, prev }
            }
        }
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match &self.prev {
                    Some(v) => std::env::set_var(self.key, v),
                    None => std::env::remove_var(self.key),
                }
            }
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_base = std::env::temp_dir().join(format!("chiasma-dev-iso-{}", nanos));
        let repo_dir = tmp_base.join("self-host-repo");
        let dist_dir = tmp_base.join("custom-dist");
        let fake_home = tmp_base.join("fake-home");
        fs::create_dir_all(repo_dir.join(".chiasma")).unwrap();
        fs::create_dir_all(&dist_dir).unwrap();
        fs::create_dir_all(fake_home.join(".chiasma")).unwrap();
        fs::write(dist_dir.join("bundle.js"), "// live bundle").unwrap();
        fs::write(repo_dir.join(".chiasma/bridge-token"), "parent-repo-token").unwrap();
        fs::write(fake_home.join(".chiasma/bridge-token"), "parent-home-token").unwrap();

        let _g_home = EnvGuard::set("HOME", &fake_home.to_string_lossy());
        let _g_dev = EnvGuard::set("CHIASMA_DEV_PREVIEW", "1");
        let _g_dist = EnvGuard::set("CHIASMA_DIST_DIR", &dist_dir.to_string_lossy());

        let state = DesktopAppState::new(&repo_dir.to_string_lossy());
        state.publish_bridge_token();
        assert_eq!(state.dist_dir(), dist_dir);
        assert_eq!(
            fs::read_to_string(repo_dir.join(".chiasma/bridge-token")).unwrap(),
            "parent-repo-token"
        );
        assert_eq!(
            fs::read_to_string(fake_home.join(".chiasma/bridge-token")).unwrap(),
            "parent-home-token"
        );

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_harness_mode_native_first_vs_coexist_and_native_rule_discovery() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_repo = std::env::temp_dir().join(format!(
            "chiasma-test-harness-mode-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(tmp_repo.join(".agents/rules")).unwrap();
        fs::write(tmp_repo.join("CLAUDE.md"), "# Native rules").unwrap();
        fs::write(
            tmp_repo.join(".agents/rules/sample.md"),
            "# Repo guardrail rule",
        )
        .unwrap();

        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        {
            let mut toolchains = lock_or_recover(&state.toolchains);
            for tc in toolchains.iter_mut() {
                if tc.id == "claude_code" {
                    tc.available = true;
                    tc.binary_path = Some("/usr/bin/true".to_string());
                }
            }
        }

        let harness_resp =
            server::LocalBridgeServer::route_request(&state, "GET", "/api/harness/state", "");
        assert!(
            harness_resp.contains(r#""nativeRuleFiles":["CLAUDE.md",".agents/rules/sample.md"]"#),
            "expected nativeRuleFiles in /api/harness/state: {}",
            harness_resp
        );

        let nf_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/run",
            r#"{"session_id":"sess-nf-1","title":"NF Test","agent":"claude_code","worktree_mode":"current_branch","harness_mode":"native_first","prompt":"Say hi"}"#,
        );
        assert!(
            nf_resp.contains(r#""harness_mode":"native_first""#),
            "nf resp: {}",
            nf_resp
        );
        assert!(
            nf_resp.contains("--append-system-prompt"),
            "NativeFirst turn 1 should pass --append-system-prompt: {}",
            nf_resp
        );
        assert!(
            !nf_resp.contains("--bare"),
            "NativeFirst must not pass --bare: {}",
            nf_resp
        );
        assert!(
            tmp_repo.join(".chiasma/mcp.json").exists(),
            "NativeFirst must still create .chiasma/mcp.json when kanban_mcp is enabled"
        );
        assert!(
            !tmp_repo.join(".codex/config.toml").exists(),
            "NativeFirst must not create .codex/config.toml"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mock = tmp_repo.join("mock-claude");
            fs::write(
                &mock,
                "#!/bin/sh\nfor arg do\n  if [ \"$arg\" = stale-claude-id ]; then\n    echo 'No conversation found with session id stale-claude-id' >&2\n    exit 1\n  fi\ndone\n",
            ).unwrap();
            fs::set_permissions(&mock, fs::Permissions::from_mode(0o700)).unwrap();
            lock_or_recover(&state.toolchains)
                .iter_mut()
                .find(|tc| tc.id == "claude_code")
                .unwrap()
                .binary_path = Some(mock.to_string_lossy().into_owned());
        }
        let prior_history = "初回指示: 比較は税込価格。訂正: 緑の案。添付画像: old.png\n\n";
        let run_followup = |session_id: &str, resume_id: &str, history: &str, handoff: &str| {
            let response = server::LocalBridgeServer::route_request(
                &state, "POST", "/api/session/run",
                &format!(
                    r#"{{"session_id":"{session_id}","title":"NF Resume","agent":"claude_code","worktree_mode":"current_branch","prompt":"続けて","recovery_context":"{}","resume_handoff":"{}","resume_external_session_id":"{resume_id}"}}"#,
                    escape_json_str(history), escape_json_str(handoff)
                ),
            );
            let parsed = JsonValue::parse(&response).unwrap();
            assert_eq!(parsed.get("status").and_then(JsonValue::as_str), Some("ok"), "{response}");
            parsed.get("command").and_then(JsonValue::as_str).unwrap().to_owned()
        };
        let native = run_followup("native", "ext-claude-99", prior_history, "");
        assert!(native.ends_with("続けて"));
        assert!(!native.contains("初回指示"));
        let native_after_managed = run_followup("managed", "ext-claude-99", prior_history, "管理実行での訂正\n\n");
        assert!(native_after_managed.ends_with("管理実行での訂正\n\n続けて"));
        assert!(!native_after_managed.contains("初回指示"));
        #[cfg(unix)]
        {
            let rejected = run_followup("recovery", "stale-claude-id", prior_history, "");
            assert!(!rejected.contains("初回指示"));
            let stale_error = "No conversation found with session id stale-claude-id";
            // stderr is drained with a 250ms cap, so wait for the error line as well as the Failed status.
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut seen_gen = 0;
            let failed = loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                seen_gen = state.runner.wait_for_session_change(
                    "recovery",
                    seen_gen,
                    remaining.min(Duration::from_millis(100)),
                );
                let snapshot = state.runner.snapshot("recovery").unwrap();
                let reported = snapshot.status == SessionStatus::Failed
                    && snapshot.raw_lines.iter().any(|line| line.contains(stale_error));
                if reported || remaining.is_zero() {
                    break snapshot;
                }
            };
            assert_eq!(failed.status, SessionStatus::Failed);
            assert!(failed.raw_lines.iter().any(|line| line.contains(stale_error)));
        }
        let restored = run_followup("recovery", "", prior_history, "管理実行での訂正\n\n");
        assert!(restored.contains(&format!("{prior_history}続けて")));
        assert!(!restored.contains("管理実行での訂正"));
        assert!(!restored.contains("--resume"));
        assert!(restored.contains("--append-system-prompt"));
        let named = server::LocalBridgeServer::route_request(
            &state, "POST", "/api/session/summarize",
            r#"{"mode":"init","prompt":"続けて","use_live_llm":false}"#,
        );
        let named = JsonValue::parse(&named).unwrap();
        assert_eq!(named.get("title").and_then(JsonValue::as_str), Some("続けて"));
        assert_eq!(named.get("summarized_by").and_then(JsonValue::as_str), Some("ローカル"));
        let task_context = fs::read_to_string(tmp_repo.join(".agent/kanban-task.md")).unwrap();
        assert!(!task_context.contains("初回指示") && !task_context.contains("続けて"));

        let nf_resume_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/run",
            r#"{"session_id":"sess-nf-resume","title":"NF Resume","agent":"claude_code","worktree_mode":"current_branch","harness_mode":"native_first","resume_external_session_id":"ext-claude-99","prompt":"Follow up"}"#,
        );
        assert!(
            !nf_resume_resp.contains("--append-system-prompt")
                && !nf_resume_resp.contains("[Chiasma Workspace Context]"),
            "Resume turn must not reinject outer context: {}",
            nf_resume_resp
        );

        fs::write(
            tmp_repo.join(".mcp.json"),
            r#"{"mcpServers":{"workspace-only-example":{"command":"/usr/bin/true"}}}"#,
        ).unwrap();
        let cx_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/run",
            r#"{"session_id":"sess-cx-1","title":"Coexist Test","agent":"claude_code","worktree_mode":"current_branch","harness_mode":"coexist","prompt":"Say hi"}"#,
        );
        assert!(
            cx_resp.contains(r#""harness_mode":"coexist""#),
            "cx resp: {}",
            cx_resp
        );
        assert!(
            cx_resp.contains("--mcp-config"),
            "Coexist should pass --mcp-config: {}",
            cx_resp
        );
        assert!(
            tmp_repo.join(".chiasma/mcp.json").exists(),
            "Coexist should write .chiasma/mcp.json"
        );
        assert!(!cx_resp.contains("workspace-only-example"));
        let mcp_config = fs::read_to_string(tmp_repo.join(".chiasma/mcp.json")).unwrap();
        assert!(mcp_config.contains("workspace-only-example"));
        assert!(
            tmp_repo.join(".codex/config.toml").exists(),
            "Coexist should write .codex/config.toml"
        );

        for sid in ["sess-nf-1", "sess-nf-resume", "sess-cx-1", "native", "managed", "recovery"] {
            for _ in 0..50 {
                let running = state
                    .runner
                    .snapshot(sid)
                    .map(|s| s.status == SessionStatus::Running)
                    .unwrap_or(false);
                if !running {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let _ = fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_cross_repo_switch_safety_and_board_card_deletion_sync() {
        let base = workspace_test_dir();
        let repo_a = base.join("repo-a");
        let repo_b = base.join("repo-b");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();

        let state = std::sync::Arc::new(DesktopAppState::new(repo_a.to_str().unwrap()));
        let state_with_cards = r#"{
            "workspaceSaveVersion": 1,
            "epics": [{
                "id": "epic-1",
                "name": "Epic One",
                "items": [],
                "subItems": [
                    {"id": "card-1", "title": "First", "summary": "s1", "kanbanStage": "in_progress"},
                    {"id": "card-2", "title": "Second", "summary": "s2", "kanbanStage": "todo"}
                ]
            }],
            "quickSessions": [],
            "computerAutoVerifyShot": false,
            "uiSessionState": {
                "executionConfigVersion": 1,
                "executionConfig": {
                    "subagent": {"agent": "claude_code", "modelId": "opus", "effort": "high"}
                }
            }
        }"#;
        assert!(state.save_workspace_state_json(state_with_cards).unwrap());
        assert_eq!(state.get_board().cards.len(), 2);
        assert!(!state.cached_computer_auto_verify_shot());
        assert_eq!(state.cached_workspace_subagent().agent, "claude_code");

        // Deleting a card in workspace state must remove it from self.board
        let state_one_card = r#"{
            "workspaceSaveVersion": 2,
            "epics": [{
                "id": "epic-1",
                "name": "Epic One",
                "items": [],
                "subItems": [
                    {"id": "card-2", "title": "Second", "summary": "s2", "kanbanStage": "done"}
                ]
            }],
            "quickSessions": []
        }"#;
        assert!(state.save_workspace_state_json(state_one_card).unwrap());
        let board = state.get_board();
        assert_eq!(board.cards.len(), 1);
        assert_eq!(board.cards[0].id, "card-2");

        // Switch to repo_b and concurrently hammer persist_repo_tiers / tick / switch_repository
        state.update_harness_component("memory", "Repo A unique memory rule", "QA");
        let switched = state.switch_repository(repo_b.to_str().unwrap()).unwrap();
        assert_eq!(
            fs::canonicalize(&switched).unwrap(),
            fs::canonicalize(&repo_b).unwrap()
        );
        assert!(state.get_board().cards.is_empty());
        assert!(state.cached_computer_auto_verify_shot());
        assert!(state.cached_workspace_subagent().agent.is_empty());

        let state_clone = std::sync::Arc::clone(&state);
        let repo_a_str = repo_a.to_string_lossy().to_string();
        let repo_b_str = repo_b.to_string_lossy().to_string();
        let handle = std::thread::spawn(move || {
            for i in 0..20 {
                let target = if i % 2 == 0 { &repo_a_str } else { &repo_b_str };
                let _ = state_clone.switch_repository(target);
                state_clone.goals.tick(&state_clone);
                state_clone.orchestrator.tick(&state_clone);
            }
        });
        for _ in 0..20 {
            state.persist_repo_tiers();
        }
        handle.join().unwrap();

        // Ensure repo_b's harness.json does not contain Repo A's memory rule
        let _ = state.switch_repository(repo_b.to_str().unwrap()).unwrap();
        if let Ok(repo_b_harness) = fs::read_to_string(repo_b.join(".chiasma/harness.json")) {
            assert!(
                !repo_b_harness.contains("Repo A unique memory rule"),
                "Repo A harness leaked into Repo B: {repo_b_harness}"
            );
        }

        assert_eq!(
            DesktopAppState::oneshot_toolchain_id("opus"),
            "claude_code"
        );
        assert_eq!(
            DesktopAppState::oneshot_toolchain_id("claude-opus-4-1"),
            "claude_code"
        );
        assert_eq!(DesktopAppState::oneshot_toolchain_id("o3"), "codex");
        assert_eq!(DesktopAppState::oneshot_toolchain_id("o4-mini"), "codex");
        assert_eq!(DesktopAppState::oneshot_toolchain_id("gpt-5"), "codex");
        assert_eq!(
            DesktopAppState::oneshot_toolchain_id("gemini-2.5-pro"),
            "antigravity"
        );

        state
            .save_global_settings_json(
                r#"{"composerState":{"executionConfig":{"subagent":{"agent":"antigravity","modelId":"gemini-3.8-flash","effort":"low"}}}}"#,
            )
            .unwrap();
        let global_sub = state.cached_workspace_subagent();
        assert_eq!(global_sub.agent, "antigravity");
        assert_eq!(global_sub.model, "gemini-3.8-flash");
        assert_eq!(global_sub.effort, "low");
        assert!(
            subagents::native_model(&state, "antigravity", "antigravity", "gemini-3.8-flash@low")
                .is_some()
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_context_spine_a_to_b_to_a_and_endpoints() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_repo = std::env::temp_dir().join(format!("chiasma-test-spine-{}", nanos));
        let tmp_repo_2 = std::env::temp_dir().join(format!("chiasma-test-spine-2-{}", nanos));
        fs::create_dir_all(&tmp_repo).unwrap();
        fs::create_dir_all(&tmp_repo_2).unwrap();
        fs::write(tmp_repo.join("AGENTS.md"), "# Repo Guide\n").unwrap();

        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        state.set_bridge_port(43110);

        // 1. Epic board upsert + read + MCP tools
        let upsert_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/epic/board/upsert",
            r#"{"epic_id":"epic-1","slot":"contract","key":"api-v1","summary":"Use camelCase JSON","scope":"src-tauri","updated_by":"claude_code"}"#,
        );
        assert!(upsert_resp.contains(r#""status":"ok""#), "{upsert_resp}");
        assert!(upsert_resp.contains(r#""rev":1"#), "{upsert_resp}");

        let mcp_read = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_epic_read","arguments":{"epic_id":"epic-1","since_rev":0}}"#,
        );
        assert!(mcp_read.contains("Use camelCase JSON"), "{mcp_read}");

        let mcp_upsert = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_epic_upsert","arguments":{"epic_id":"epic-1","slot":"decision","key":"db","summary":"Persist in .chiasma/context-spine.json","updated_by":"codex"}}"#,
        );
        assert!(mcp_upsert.contains(r#""rev":2"#), "{mcp_upsert}");

        // 2. Graduate Epic entry into Guardrails + AGENTS.md
        let grad_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/epic/board/graduate",
            r#"{"epic_id":"epic-1","key":"api-v1","target":"guardrails","append_agents_md":true}"#,
        );
        assert!(grad_resp.contains(r#""appended_agents_md":true"#), "{grad_resp}");
        let agents_md = fs::read_to_string(tmp_repo.join("AGENTS.md")).unwrap();
        assert!(agents_md.contains("Use camelCase JSON"));

        // 3. A -> B -> A TurnDigest & delta capsule continuity
        {
            let mut spine = lock_or_recover(&state.context_spine);
            let epic = spine.epics.get("epic-1").cloned();
            let ledger = spine
                .sessions
                .entry("sess-aba".to_string())
                .or_default();
            let s1 = ledger.append_digest(
                "claude_code",
                "claude-sonnet-4-5",
                "direct",
                "Design API",
                "Defined schema",
                vec![],
                "completed",
            );
            ledger.record_provider_sync("claude_code", s1, 2);

            let s2 = ledger.append_digest(
                "codex",
                "gpt-5",
                "direct",
                "Implement handler",
                "Edited handler",
                vec!["src/main.rs".to_string()],
                "completed",
            );
            ledger.record_provider_sync("codex", s2, 2);

            // Returning to A (claude_code) with native_resume=true sees ONLY Turn 2 + file alert
            let (capsule_a2, target_seq, target_rev) = build_token_safe_delta_capsule(
                ledger,
                epic.as_ref(),
                "claude_code",
                true,
                &[],
            );
            assert!(capsule_a2.contains("Implement handler"), "{capsule_a2}");
            assert!(!capsule_a2.contains("Design API"), "{capsule_a2}");
            assert!(capsule_a2.contains("[外部変更ファイル通知: src/main.rs"), "{capsule_a2}");
            ledger.record_provider_sync("claude_code", target_seq, target_rev);

            // Next native turn on A with no new changes emits 0 bytes
            let (capsule_a3, _, _) = build_token_safe_delta_capsule(
                ledger,
                epic.as_ref(),
                "claude_code",
                true,
                &[],
            );
            assert!(capsule_a3.is_empty(), "expected 0 bytes, got: {capsule_a3}");
        }
        state.save_context_spine();
        assert!(tmp_repo.join(".chiasma/context-spine.json").is_file());

        let mcp_turn_ctx = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_read_turn_context","arguments":{"session_id":"sess-aba"}}"#,
        );
        assert!(mcp_turn_ctx.contains("Implement handler"), "{mcp_turn_ctx}");

        // 4. Cooldown ledger + /api/providers/clear-cooldown
        state.record_model_cooldown(
            "claude_code",
            "claude-sonnet-4-5",
            "usage limit reached|1890000000",
            "",
        );
        assert!(state.is_model_in_cooldown("claude_code", "claude-sonnet-4-5").is_some());

        let conn_resp = server::LocalBridgeServer::route_request(
            &state,
            "GET",
            "/api/harness/connectivity",
            "",
        );
        assert!(!conn_resp.contains("scripts=true"), "{conn_resp}");
        assert!(conn_resp.contains("リポジトリ規約 & 自動プロファイル"), "{conn_resp}");
        assert!(conn_resp.contains("Epic 共有ホワイトボード"), "{conn_resp}");
        let conn_json = JsonValue::parse(&conn_resp).unwrap();
        assert_eq!(conn_json.get("nodes").and_then(JsonValue::as_array).map(|a| a.len()), Some(5));
        assert_eq!(conn_json.get("edges").and_then(JsonValue::as_array).map(|a| a.len()), Some(4));

        // 4b. Direct -> Orchestrator -> Goal -> Direct Context Spine continuity
        state.record_managed_turn_digest(
            "sess-cross-engine",
            "claude_code",
            "claude-sonnet-4-5",
            "direct",
            "Design schema",
            "Schema drafted",
            vec![],
            "completed",
        );
        let cap_orch = state.consume_spine_delta_capsule("sess-cross-engine", "codex", false, "");
        assert!(cap_orch.len() <= 2400);
        assert!(cap_orch.contains("Schema drafted"), "{cap_orch}");

        state.record_managed_turn_digest(
            "sess-cross-engine",
            "codex",
            "gpt-5",
            "orchestrator",
            "Implement handlers",
            "Handlers added",
            vec!["src/routes.rs".to_string()],
            "completed",
        );
        let cap_goal = state.consume_spine_delta_capsule("sess-cross-engine", "antigravity", false, "");
        assert!(cap_goal.len() <= 2400);
        assert!(cap_goal.contains("Handlers added"), "{cap_goal}");

        state.record_managed_turn_digest(
            "sess-cross-engine",
            "antigravity",
            "gemini-2.5-pro",
            "goal",
            "Verify handlers",
            "All checks passed",
            vec![],
            "complete",
        );
        let cap_direct = state.consume_spine_delta_capsule("sess-cross-engine", "claude_code", true, "");
        assert!(cap_direct.len() <= 2400);
        assert!(cap_direct.contains("All checks passed"), "{cap_direct}");

        let cap_caught_up = state.consume_spine_delta_capsule("sess-cross-engine", "claude_code", true, "");
        assert!(cap_caught_up.is_empty(), "expected 0B when caught up, got: {cap_caught_up}");

        let clear_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/providers/clear-cooldown",
            r#"{"agent":"claude_code"}"#,
        );
        assert!(clear_resp.contains(r#""cleared":1"#), "{clear_resp}");
        assert!(state.is_model_in_cooldown("claude_code", "claude-sonnet-4-5").is_none());

        // 5. Repo switch reloads context spine cleanly
        state.switch_repository(&tmp_repo_2.to_string_lossy()).unwrap();
        assert!(lock_or_recover(&state.context_spine).epics.is_empty());
        state.switch_repository(&tmp_repo.to_string_lossy()).unwrap();
        assert!(lock_or_recover(&state.context_spine).epics.contains_key("epic-1"));

        // 6. "items" Epic -> resolve_linked_epic_id & /api/epic/board/remove
        let items_state = JsonValue::parse(
            r#"{
                "epics": [
                    {
                        "id": "epic-items-99",
                        "title": "Items Epic",
                        "items": [
                            {
                                "id": "card-from-items",
                                "title": "Task from items",
                                "kanbanStage": "in_progress"
                            }
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();
        state.sync_harness_from_parsed(&items_state);
        assert_eq!(
            state.resolve_linked_epic_id("card-from-items").as_deref(),
            Some("epic-items-99")
        );

        let remove_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/epic/board/remove",
            r#"{"epic_id":"epic-1","slot":"contract","key":"api-v1"}"#,
        );
        assert!(remove_resp.contains(r#""removed":true"#), "{remove_resp}");
        assert!(!remove_resp.contains("Use camelCase JSON"), "{remove_resp}");

        // 7. New Agent-Performance MCP tools & omitted epic_id auto-resolution
        let auto_upsert = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_epic_upsert","arguments":{"session_id":"card-from-items","slot":"decision","key":"auto-epic","summary":"Resolved via session_id"}}"#,
        );
        assert!(auto_upsert.contains(r#""status":"ok""#), "{auto_upsert}");

        let brief_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_context_brief","arguments":{"session_id":"card-from-items"}}"#,
        );
        assert!(brief_resp.contains(r#""epicId":"epic-items-99""#), "{brief_resp}");
        assert!(brief_resp.contains("Resolved via session_id"), "{brief_resp}");

        let wt_status = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_worktree_status","arguments":{}}"#,
        );
        assert!(wt_status.contains(r#""baseBranch":"main""#), "{wt_status}");

        let pty_read = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_read_terminal_output","arguments":{"max_lines":10}}"#,
        );
        assert!(pty_read.contains(r#""panes":["#), "{pty_read}");

        let browser_console = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_read_browser_console","arguments":{"limit":10}}"#,
        );
        assert!(browser_console.contains(r#""entries":[]"#), "{browser_console}");

        let fast_verify_missing = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"harness_verify_worktree","arguments":{"scope":"fast"}}"#,
        );
        assert!(
            fast_verify_missing.contains(r#""status":"error""#),
            "omitted branch/worktree_path/session_id must error instead of verifying main: {fast_verify_missing}"
        );

        let fast_verify = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"harness_verify_worktree","arguments":{"branch":"feat/fast-check","scope":"fast"}}"#,
        );
        assert!(fast_verify.contains(r#""scope":"fast""#), "{fast_verify}");
        assert!(fast_verify.contains(r#""diagnostics":["#), "{fast_verify}");

        let _ = fs::remove_dir_all(&tmp_repo);
        let _ = fs::remove_dir_all(&tmp_repo_2);
    }

    #[test]
    fn test_l1_cooldown_persists_across_switch_repository() {
        let tmp_1 = std::env::temp_dir().join(format!("chiasma-test-l1-cd-1-{}", std::process::id()));
        let tmp_2 = std::env::temp_dir().join(format!("chiasma-test-l1-cd-2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_1);
        let _ = fs::remove_dir_all(&tmp_2);
        fs::create_dir_all(&tmp_1).unwrap();
        fs::create_dir_all(&tmp_2).unwrap();

        let state = DesktopAppState::new(&tmp_1.to_string_lossy());
        state.record_model_cooldown("claude_code", "claude-sonnet-4-5", "rate_limit_error", "");
        assert!(state.is_model_in_cooldown("claude_code", "claude-sonnet-4-5").is_some());
        assert!(
            tmp_1.join(".chiasma/cooldowns.json").exists(),
            "L1 cooldowns.json should be persisted"
        );

        state.switch_repository(&tmp_2.to_string_lossy()).unwrap();
        assert!(
            state.is_model_in_cooldown("claude_code", "claude-sonnet-4-5").is_some(),
            "L1 cooldown must persist across switch_repository"
        );

        let _ = fs::remove_dir_all(&tmp_1);
        let _ = fs::remove_dir_all(&tmp_2);
    }

    #[test]
    fn test_reconcile_direct_turn_spine_dedup_by_turn_seq() {
        let tmp = std::env::temp_dir().join(format!("chiasma-test-dedup-turn-seq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let state = DesktopAppState::new(&tmp.to_string_lossy());

        let mut snap = SessionStreamSnapshot {
            session_id: "sess-dedup-1".to_string(),
            agent: AgentKind::Codex,
            origin: SessionOrigin::Direct,
            pid: Some(4242),
            turn_seq: 1,
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Completed,
            events: vec![StructuredSessionEvent::AgentMessage {
                text: "done".into(),
            }],
            raw_lines: Vec::new(),
        };
        state.reconcile_direct_turn_spine("sess-dedup-1", &snap, 0);
        // Delayed FileDiff event arrives for the same turn_seq: must NOT record a duplicate digest.
        snap.events.push(StructuredSessionEvent::FileDiff {
            file_path: "src/main.rs".into(),
            additions: 1,
            deletions: 0,
            unified_diff: String::new(),
        });
        state.reconcile_direct_turn_spine("sess-dedup-1", &snap, 0);
        {
            let spine = lock_or_recover(&state.context_spine);
            let ledger = spine.sessions.get("sess-dedup-1").unwrap();
            assert_eq!(ledger.digests.len(), 1);
        }

        // Next turn_seq records a second digest.
        snap.turn_seq = 2;
        state.reconcile_direct_turn_spine("sess-dedup-1", &snap, 0);
        {
            let spine = lock_or_recover(&state.context_spine);
            let ledger = spine.sessions.get("sess-dedup-1").unwrap();
            assert_eq!(ledger.digests.len(), 2);
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_project_registry_parallel_background_and_scoped_archives() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-projects-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let repo_a = tmp_base.join("repo-a");
        let repo_b = tmp_base.join("repo-b");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();

        let state = DesktopAppState::new(&repo_a.to_string_lossy());
        let repo_a_canon = fs::canonicalize(&repo_a)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| state.current_repo_path());

        // 1. Default spaces ("work" and "personal") + auto-bootstrapped project for repo_a
        {
            let reg = lock_or_recover(&state.project_registry);
            assert!(reg.spaces.iter().any(|s| s.id == "work"));
            assert!(reg.spaces.iter().any(|s| s.id == "personal"));
            assert_eq!(reg.projects.len(), 1);
            assert_eq!(
                fs::canonicalize(reg.projects[0].primary_repo_path.as_deref().unwrap())
                    .unwrap()
                    .to_string_lossy(),
                repo_a_canon
            );
        }

        // 2. Spawn a live background session in Project A, then switch to Project B (no_folder in personal space)
        let cmd = agent_kanban_core::adapters::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "sleep 2".to_string()],
            cwd: repo_a_canon.clone(),
            mode: agent_kanban_core::models::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process_with_origin_and_env(
                "sess-proj-a",
                AgentKind::Codex,
                &cmd,
                &[],
                false,
                SessionOrigin::Direct,
                &[],
            )
            .unwrap();
        state.register_session_project_origin("sess-proj-a", &repo_a_canon);

        let create_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/projects/create",
            r#"{"name":"Idea Lab","spaceId":"personal","sourceKind":"no_folder","switchTo":true}"#,
        );
        assert!(create_resp.contains(r#""status":"ok""#), "create_resp={create_resp}");

        // Session in Project A MUST keep running after switching to Idea Lab!
        let snap_a = state.runner.snapshot("sess-proj-a").unwrap();
        assert_eq!(snap_a.status, SessionStatus::Running);

        // Activity endpoint must report Project A running in background
        let act_json = server::LocalBridgeServer::route_request(&state, "GET", "/api/projects/activity", "");
        assert!(act_json.contains("sess-proj-a"), "act_json={act_json}");

        // 3. Reconciling background session spine must write to repo_a, NOT active Idea Lab spine
        let completed_snap = SessionStreamSnapshot {
            session_id: "sess-proj-a".to_string(),
            agent: AgentKind::Codex,
            origin: SessionOrigin::Direct,
            pid: Some(9999),
            turn_seq: 1,
            external_session_id: None,
            system_model: None,
            status: SessionStatus::Completed,
            events: vec![StructuredSessionEvent::AgentMessage {
                text: "bg project done".to_string(),
            }],
            raw_lines: Vec::new(),
        };
        state.reconcile_direct_turn_spine("sess-proj-a", &completed_snap, 0);
        assert!(
            !lock_or_recover(&state.context_spine)
                .sessions
                .contains_key("sess-proj-a"),
            "Active project's spine must stay isolated from background project turns"
        );
        let bg_spine = ContextSpineStore::load_from_repo(&repo_a_canon);
        assert!(bg_spine.sessions.contains_key("sess-proj-a"));

        // 4. Project-scoped archive listing & restore
        let proj_a_id = {
            let reg = lock_or_recover(&state.project_registry);
            reg.projects
                .iter()
                .find(|p| {
                    p.primary_repo_path.as_deref().is_some_and(|raw| {
                        raw == repo_a_canon
                            || fs::canonicalize(raw)
                                .map(|c| c.to_string_lossy() == repo_a_canon)
                                .unwrap_or(false)
                    })
                })
                .unwrap()
                .id
                .clone()
        };
        let state_a_path = Path::new(&repo_a).join(".chiasma/workspace-state.json");
        fs::create_dir_all(state_a_path.parent().unwrap()).unwrap();
        fs::write(
            &state_a_path,
            r#"{"epics":[],"quickSessions":[],"compressedCapsules":[{"sessionId":"qs-arch-1","title":"Archived Task","kind":"session","agent":"codex","worktreeBranch":"feat/arch","worktreePath":"","additions":0,"deletions":0,"compressionReason":"manual_archive","conclusionLines":["Done"],"preservedLogExcerpt":"","compressedAt":"2026-11-27T00:00:00Z"}]}"#,
        )
        .unwrap();
        let list_arch = server::LocalBridgeServer::route_request(
            &state,
            "GET",
            &format!("/api/projects/archives?project_id={}", proj_a_id),
            "",
        );
        assert!(list_arch.contains("qs-arch-1"), "list_arch={list_arch}");

        let restore_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/projects/archives/restore",
            &format!(r#"{{"projectId":"{}","sessionId":"qs-arch-1"}}"#, proj_a_id),
        );
        assert!(restore_resp.contains(r#""status":"ok""#), "restore_resp={restore_resp}");
        let list_after = server::LocalBridgeServer::route_request(
            &state,
            "GET",
            &format!("/api/projects/archives?project_id={}", proj_a_id),
            "",
        );
        assert!(!list_after.contains("qs-arch-1"), "list_after={list_after}");

        // 5. MCP chiasma_project_knowledge_upsert + chiasma_project_read
        let mcp_up = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_project_knowledge_upsert","arguments":{"key":"spec-1","title":"Auth Spec","kind":"decision","content":"Use JWT"}}"#,
        );
        assert!(mcp_up.contains(r#""status":"ok""#), "mcp_up={mcp_up}");
        let mcp_rd = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"chiasma_project_read","arguments":{"knowledge_key":"spec-1"}}"#,
        );
        assert!(mcp_rd.contains("Use JWT"), "mcp_rd={mcp_rd}");

        let _ = state.stop_session("sess-proj-a");
        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_worktree_paths_resolve_to_parent_project_without_duplicates() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-wt-resolve-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let main_repo = tmp_base.join("main-repo");
        let internal_wt = main_repo.join(".worktrees/feat-a");
        let external_wt = tmp_base.join("wt-external-b");
        fs::create_dir_all(&main_repo).unwrap();

        let git = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(dir)
                .args(args)
                .output()
                .expect("git command should execute");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&main_repo, &["init", "-b", "main"]);
        git(
            &main_repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "init",
            ],
        );
        git(
            &main_repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/a",
                internal_wt.to_str().unwrap(),
            ],
        );
        git(
            &main_repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/b",
                external_wt.to_str().unwrap(),
            ],
        );

        let main_canon = fs::canonicalize(&main_repo)
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert_eq!(
            projects::resolve_project_repo_root(internal_wt.to_str().unwrap()),
            main_canon
        );
        assert_eq!(
            projects::resolve_project_repo_root(external_wt.to_str().unwrap()),
            main_canon
        );

        // Booting on main_repo and then calling POST /api/projects/create on external_wt
        // must reuse the owning parent Project rather than creating a second Project.
        let state = DesktopAppState::new(main_repo.to_str().unwrap());
        let create_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/projects/create",
            &format!(
                r#"{{"sourceKind":"existing_folder","repoPath":"{}","switchTo":true}}"#,
                agent_kanban_core::json::escape_json_str(external_wt.to_str().unwrap())
            ),
        );
        assert!(
            create_resp.contains(r#""reusedExisting":true"#),
            "expected reusedExisting=true, got {create_resp}"
        );
        let reg = lock_or_recover(&state.project_registry);
        assert_eq!(reg.projects.len(), 1);
        assert_eq!(
            fs::canonicalize(reg.projects[0].primary_repo_path.as_deref().unwrap())
                .unwrap()
                .to_string_lossy(),
            main_canon
        );

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn session_run_target_repo_path_is_compared_after_normalization() {
        use std::os::unix::fs::PermissionsExt;

        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-target-repo-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let init_repo = |dir: &Path| {
            fs::create_dir_all(dir).unwrap();
            git_ok(dir, &["init", "-b", "main"]);
            git_ok(
                dir,
                &["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                  "commit", "--allow-empty", "-m", "init"],
            );
        };
        let main_repo = tmp_base.join("main-repo");
        let other_repo = tmp_base.join("other-repo");
        let linked_wt = tmp_base.join("linked-wt");
        init_repo(&main_repo);
        init_repo(&other_repo);
        git_ok(
            &main_repo,
            &["worktree", "add", "-b", "feat/x", linked_wt.to_str().unwrap()],
        );

        let state = DesktopAppState::with_workspace_override(main_repo.to_str().unwrap(), true);
        {
            let mut reg = lock_or_recover(&state.project_registry);
            let id = reg.active_project_id.clone();
            let project = reg.find_by_id_mut(&id).expect("active project");
            // フォルダ選択ダイアログの出力のまま、末尾 `/` 付きで保存されている状況
            project.primary_repo_path = Some(format!("{}/", main_repo.to_str().unwrap()));
        }
        let script = tmp_base.join("claude.sh");
        fs::write(
            &script,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\"}'\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}'\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        {
            let mut toolchains = lock_or_recover(&state.toolchains);
            let tool = toolchains.iter_mut().find(|t| t.id == "claude_code").unwrap();
            tool.available = true;
            tool.binary_path = Some(script.to_string_lossy().into_owned());
        }

        let run = |session: &str, target: &Path| {
            let body = format!(
                r#"{{"session_id":"{session}","title":"t","prompt":"hi","agent":"claude_code","base_branch":"main","worktree_dep_strategy":"skip","target_repo_path":"{}"}}"#,
                agent_kanban_core::json::escape_json_str(target.to_str().unwrap())
            );
            server::LocalBridgeServer::route_request(&state, "POST", "/api/session/run", &body)
        };

        let resp = run("sess-trailing-slash", &main_repo);
        assert!(resp.contains(r#""status":"ok""#), "{resp}");
        let resp = run("sess-linked-wt", &linked_wt);
        assert!(resp.contains(r#""status":"ok""#), "{resp}");
        assert!(
            !linked_wt.join(".worktrees").exists(),
            "worktree path must be mapped to the main repo root"
        );
        let resp = run("sess-other-project", &other_repo);
        assert!(!resp.contains(r#""status":"ok""#), "{resp}");
        assert!(resp.contains("に属していません"), "{resp}");
        assert!(resp.contains("other-repo"), "{resp}");

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_startup_preserves_saved_active_project_and_falls_back_when_missing() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-startup-proj-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let repo_a = tmp_base.join("repo-a");
        let repo_b = tmp_base.join("repo-b");
        let repo_deleted = tmp_base.join("repo-deleted");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();
        fs::create_dir_all(&repo_deleted).unwrap();

        let chiasma_home = repo_a.join(".chiasma");
        let mut store = projects::ProjectRegistryStore::load_or_bootstrap(
            &chiasma_home,
            repo_a.to_str().unwrap(),
        );
        let id_b = store.ensure_project_for_repo(repo_b.to_str().unwrap());
        if let Some(pb) = store.find_by_id_mut(&id_b) {
            pb.space_id = "personal".to_string();
        }
        store.active_project_id = id_b.clone();
        store.active_space_id = "personal".to_string();
        store.save(&chiasma_home).unwrap();

        // 1. Booting DesktopAppState on repo_a must preserve saved activeProjectId (id_b) & space ("personal")
        // Pass the workspace override explicitly: Chiasma sessions may inherit CHIASMA_WORKSPACE_ROOT (#38).
        let state = DesktopAppState::with_workspace_override(repo_a.to_str().unwrap(), false);
        let repo_b_canon = fs::canonicalize(&repo_b)
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert_eq!(
            fs::canonicalize(state.current_repo_path())
                .unwrap()
                .to_string_lossy(),
            repo_b_canon
        );
        {
            let reg = lock_or_recover(&state.project_registry);
            assert_eq!(reg.active_project_id, id_b);
            assert_eq!(reg.active_space_id, "personal");
        }

        // 2. If activeProjectId points to a deleted directory, startup must fall back to an existing project
        // and must NOT recreate the deleted directory on disk.
        let id_deleted = {
            let mut reg = lock_or_recover(&state.project_registry);
            let did = reg.ensure_project_for_repo(repo_deleted.to_str().unwrap());
            reg.active_project_id = did.clone();
            reg.save(&chiasma_home).unwrap();
            did
        };
        fs::remove_dir_all(&repo_deleted).unwrap();

        let state_after_delete =
            DesktopAppState::with_workspace_override(repo_a.to_str().unwrap(), false);
        assert!(
            !repo_deleted.exists(),
            "startup fallback must not recreate deleted directory"
        );
        {
            let reg = lock_or_recover(&state_after_delete.project_registry);
            assert_ne!(reg.active_project_id, id_deleted);
            let active = reg.active_project().unwrap();
            assert!(active.repo_path_exists());
        }

        // 3. An explicit workspace override (CHIASMA_WORKSPACE_ROOT) makes the boot repo the active project
        // even when another project was saved as active.
        {
            let mut reg = lock_or_recover(&state_after_delete.project_registry);
            reg.active_project_id = id_b.clone();
            reg.save(&chiasma_home).unwrap();
        }
        let state_with_override =
            DesktopAppState::with_workspace_override(repo_a.to_str().unwrap(), true);
        let repo_a_canon = fs::canonicalize(&repo_a)
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert_eq!(
            fs::canonicalize(state_with_override.current_repo_path())
                .unwrap()
                .to_string_lossy(),
            repo_a_canon
        );

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_app_bundle_boot_path_never_registers_as_project() {
        assert!(projects::is_non_project_boot_path("/"));
        assert!(projects::is_non_project_boot_path(""));
        assert!(projects::is_non_project_boot_path(
            "/Applications/Chiasma.app/Contents/Resources"
        ));
        assert!(!projects::is_non_project_boot_path(
            "/Users/dev/workspace/chiasma"
        ));
    }

    #[test]
    fn test_prune_ephemeral_projects_removes_temp_repos_only() {
        let non_ephemeral_home = std::path::Path::new("/Users/dev/.chiasma");
        let mut store = projects::ProjectRegistryStore::load_or_bootstrap(
            &std::env::temp_dir().join(format!("chiasma-prune-test-{}", std::process::id())),
            "",
        );
        store.projects.push(projects::ProjectRecord {
            id: "proj-temp-1".to_string(),
            space_id: "work".to_string(),
            name: "chiasma-wt-cm-rm-4358".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some("/private/var/folders/dp/abc/T/chiasma-wt-cm-rm-4358".to_string()),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
            knowledge: Vec::new(),
            default_agent: None,
            default_model: None,
            default_approval_mode: None,
            pinned: false,
            archived: false,
            archived_at_epoch: None,
            last_opened_at_epoch: 1,
            active_epic_count: 0,
            active_session_count: 0,
            archived_item_count: 0,
            resident_agent: Default::default(),
        });
        store.projects.push(projects::ProjectRecord {
            id: "proj-real".to_string(),
            space_id: "work".to_string(),
            name: "chiasma".to_string(),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some("/Users/dev/workspace/chiasma".to_string()),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
            knowledge: Vec::new(),
            default_agent: None,
            default_model: None,
            default_approval_mode: None,
            pinned: false,
            archived: false,
            archived_at_epoch: None,
            last_opened_at_epoch: 2,
            active_epic_count: 0,
            active_session_count: 0,
            archived_item_count: 0,
            resident_agent: Default::default(),
        });

        let changed = store.prune_ephemeral_projects(non_ephemeral_home);
        assert!(changed);
        assert!(store.find_by_id("proj-temp-1").is_none());
        assert!(store.find_by_id("proj-real").is_some());
    }

    #[test]
    fn test_saving_workspace_state_never_resurrects_deleted_repo_dir() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-no-resurrect-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let repo_dir = tmp_base.join("ephemeral-repo");
        fs::create_dir_all(&repo_dir).unwrap();
        let state = DesktopAppState::new(repo_dir.to_str().unwrap());
        let repo_escaped = escape_json_str(&state.current_repo_path());

        fs::remove_dir_all(&repo_dir).unwrap();
        assert!(!repo_dir.exists());

        let ws_err = state
            .save_workspace_state_json(&format!(
                r#"{{"workspaceRepository":"{repo_escaped}","workspaceSaveVersion":1,"epics":[],"quickSessions":[]}}"#
            ))
            .unwrap_err();
        assert!(ws_err.contains("does not exist"), "{ws_err}");

        let exec_err = state
            .save_composer_execution_settings_json(&format!(
                r#"{{"workspaceRepository":"{repo_escaped}","executionConfigVersion":1,"executionConfig":{{"mode":"standard"}}}}"#
            ))
            .unwrap_err();
        assert!(exec_err.contains("does not exist"), "{exec_err}");

        state.persist_repo_tiers();
        assert!(
            !repo_dir.exists(),
            "saving after folder deletion must not recreate the deleted directory"
        );
        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_workspace_state_cache_hits_and_invalidates_on_change() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-ws-cache-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let repo_dir = tmp_base.join("repo-cache");
        fs::create_dir_all(&repo_dir).unwrap();
        let state = DesktopAppState::new(repo_dir.to_str().unwrap());
        let repo = state.current_repo_path();
        let padding = "x".repeat(5000);
        let payload = format!(
            r#"{{"workspaceRepository":"{}","workspaceSaveVersion":1,"epics":[],"quickSessions":[{{"id":"q1","title":"{}","sessionLogs":[]}}]}}"#,
            escape_json_str(&repo),
            padding
        );
        assert!(state.save_workspace_state_json(&payload).unwrap());
        {
            let cache = lock_or_recover(&state.workspace_state_cache);
            assert_eq!(cache.len(), 1);
            assert_eq!(cache[0].0, repo);
        }
        // Cache hit on read_active_workspace_state
        let (_, loaded) = state.read_active_workspace_state().unwrap();
        assert!(loaded.as_deref().unwrap().contains(&padding));

        // External file mutation with different size invalidates cache cleanly
        let updated_payload = format!(
            r#"{{"workspaceRepository":"{}","workspaceSaveVersion":2,"epics":[],"quickSessions":[{{"id":"q1","title":"updated-{}","sessionLogs":[]}}]}}"#,
            escape_json_str(&repo),
            padding
        );
        atomic_write_string(
            Path::new(&DesktopAppState::state_file_path_for_repo(&repo)),
            &updated_payload,
        )
        .unwrap();
        let (_, reloaded) = state.read_active_workspace_state().unwrap();
        assert!(reloaded.as_deref().unwrap().contains("updated-"));
        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_split_session_logs_externalizes_and_hydrates_lazily() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-split-logs-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let repo_dir = tmp_base.join("repo-split");
        fs::create_dir_all(&repo_dir).unwrap();
        let state = DesktopAppState::new(repo_dir.to_str().unwrap());
        let repo = state.current_repo_path();
        let big_text = "x".repeat(70 * 1024);
        let payload = format!(
            r#"{{"workspaceRepository":"{}","workspaceSaveVersion":1,"epics":[],"quickSessions":[{{"id":"qs-active","title":"Active","sessionLogs":[{{"id":"l1","role":"user","content":"hi","timestamp":""}}]}},{{"id":"qs-heavy","title":"Heavy","sessionLogs":[{{"id":"l2","role":"assistant","content":"{}","timestamp":""}}]}}],"uiSessionState":{{"selectedQuickId":"qs-active"}}}}"#,
            escape_json_str(&repo),
            big_text
        );
        assert!(state.save_workspace_state_json(&payload).unwrap());
        let index_on_disk =
            fs::read_to_string(DesktopAppState::state_file_path_for_repo(&repo)).unwrap();
        assert!(!index_on_disk.contains(&big_text));
        assert!(DesktopAppState::session_logs_file_path(&repo, "qs-heavy").is_file());

        // Active read keeps heavy inactive session as lazy stub (logsLoaded: false)
        let (_, active_view) = state.read_active_workspace_state().unwrap();
        let parsed = JsonValue::parse(active_view.as_deref().unwrap()).unwrap();
        let quicks = parsed.get("quickSessions").and_then(JsonValue::as_array).unwrap();
        let qs_heavy = quicks.iter().find(|q| q.get("id").and_then(JsonValue::as_str) == Some("qs-heavy")).unwrap();
        assert_eq!(qs_heavy.get("logsLoaded").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(qs_heavy.get("sessionLogs").and_then(JsonValue::as_array).unwrap().len(), 0);

        // On-demand endpoint returns full logs
        let fetched = state.read_session_logs_json("qs-heavy", None).unwrap();
        assert!(fetched.contains(&big_text));

        // Saving with the unloaded stub must NOT delete qs-heavy's externalized logs on disk
        let stub_save = format!(
            r#"{{"workspaceRepository":"{}","workspaceSaveVersion":2,"epics":[],"quickSessions":[{{"id":"qs-active","title":"Active","sessionLogs":[{{"id":"l1","role":"user","content":"hi","timestamp":""}}]}},{{"id":"qs-heavy","title":"Heavy","externalizedLogCount":1,"logsLoaded":false,"sessionLogs":[]}}]}}"#,
            escape_json_str(&repo)
        );
        assert!(state.save_workspace_state_json(&stub_save).unwrap());
        let fetched_after = state.read_session_logs_json("qs-heavy", None).unwrap();
        assert!(fetched_after.contains(&big_text));
        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "multi-step regression test covering quick and epic unloaded saves")]
    fn test_unloaded_session_append_preserves_disk_history_and_dedupes_ids() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-test-unloaded-append-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let repo_dir = tmp_base.join("repo-unloaded-append");
        fs::create_dir_all(&repo_dir).unwrap();
        let state = DesktopAppState::new(repo_dir.to_str().unwrap());
        let repo = state.current_repo_path();
        let big_quick = "q".repeat(70 * 1024);
        let big_sub = "s".repeat(70 * 1024);
        let initial_payload = format!(
            r#"{{"workspaceRepository":"{}","workspaceSaveVersion":1,"epics":[{{"id":"ep-1","name":"Epic","items":[{{"id":"sub-heavy","title":"HeavySub","sessionLogs":[{{"id":"sub-old-1","role":"assistant","content":"{}","timestamp":""}}]}}]}}],"quickSessions":[{{"id":"qs-active","title":"Active","sessionLogs":[{{"id":"l1","role":"user","content":"hi","timestamp":""}}]}},{{"id":"qs-heavy","title":"Heavy","sessionLogs":[{{"id":"qs-old-1","role":"assistant","content":"{}","timestamp":""}}]}}],"uiSessionState":{{"selectedQuickId":"qs-active"}}}}"#,
            escape_json_str(&repo),
            big_sub,
            big_quick
        );
        assert!(state.save_workspace_state_json(&initial_payload).unwrap());

        // Active read leaves both inactive heavy sessions unloaded
        let (_, active_view) = state.read_active_workspace_state().unwrap();
        let active_parsed = JsonValue::parse(active_view.as_deref().unwrap()).unwrap();
        let qs_heavy = active_parsed
            .get("quickSessions")
            .and_then(JsonValue::as_array)
            .unwrap()
            .iter()
            .find(|q| q.get("id").and_then(JsonValue::as_str) == Some("qs-heavy"))
            .unwrap();
        assert_eq!(qs_heavy.get("logsLoaded").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(qs_heavy.get("sessionLogs").and_then(JsonValue::as_array).unwrap().len(), 0);

        // Background run / supervisor appends in-memory logs while still unloaded (logsLoaded: false)
        let first_append_save = format!(
            r#"{{"workspaceRepository":"{}","workspaceSaveVersion":2,"epics":[{{"id":"ep-1","name":"Epic","items":[{{"id":"sub-heavy","title":"HeavySub","externalizedLogCount":1,"logsLoaded":false,"sessionLogs":[{{"id":"sub-heavy-delta-1-0-0","role":"assistant","content":"partial sub reply","timestamp":""}}]}}]}}],"quickSessions":[{{"id":"qs-active","title":"Active","sessionLogs":[{{"id":"l1","role":"user","content":"hi","timestamp":""}}]}},{{"id":"qs-heavy","title":"Heavy","externalizedLogCount":1,"logsLoaded":false,"sessionLogs":[{{"id":"qs-heavy-delta-1-0-0","role":"assistant","content":"Antigravity partial","timestamp":""}}]}}],"uiSessionState":{{"selectedQuickId":"qs-active"}}}}"#,
            escape_json_str(&repo)
        );
        assert!(state.save_workspace_state_json(&first_append_save).unwrap());

        // Both original history and appended delta must exist on disk
        let quick_after_first =
            JsonValue::parse(&state.read_session_logs_json("qs-heavy", None).unwrap()).unwrap();
        let quick_logs_first = quick_after_first
            .get("sessionLogs")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(quick_logs_first.len(), 2);
        assert_eq!(quick_logs_first[0].get("id").and_then(JsonValue::as_str), Some("qs-old-1"));
        assert_eq!(
            quick_logs_first[0].get("content").and_then(JsonValue::as_str),
            Some(big_quick.as_str())
        );
        assert_eq!(
            quick_logs_first[1].get("id").and_then(JsonValue::as_str),
            Some("qs-heavy-delta-1-0-0")
        );
        assert_eq!(
            quick_logs_first[1].get("content").and_then(JsonValue::as_str),
            Some("Antigravity partial")
        );

        let sub_after_first =
            JsonValue::parse(&state.read_session_logs_json("sub-heavy", None).unwrap()).unwrap();
        let sub_logs_first = sub_after_first
            .get("sessionLogs")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(sub_logs_first.len(), 2);
        assert_eq!(sub_logs_first[0].get("id").and_then(JsonValue::as_str), Some("sub-old-1"));
        assert_eq!(
            sub_logs_first[0].get("content").and_then(JsonValue::as_str),
            Some(big_sub.as_str())
        );

        // Second autosave before opening the session: delta grew in memory and a new log was appended
        let second_append_save = format!(
            r#"{{"workspaceRepository":"{}","workspaceSaveVersion":3,"epics":[{{"id":"ep-1","name":"Epic","items":[{{"id":"sub-heavy","title":"HeavySub","externalizedLogCount":1,"logsLoaded":false,"sessionLogs":[{{"id":"sub-heavy-delta-1-0-0","role":"assistant","content":"partial sub reply complete","timestamp":""}}]}}]}}],"quickSessions":[{{"id":"qs-active","title":"Active","sessionLogs":[{{"id":"l1","role":"user","content":"hi","timestamp":""}}]}},{{"id":"qs-heavy","title":"Heavy","externalizedLogCount":1,"logsLoaded":false,"sessionLogs":[{{"id":"qs-heavy-delta-1-0-0","role":"assistant","content":"Antigravity partial + complete","timestamp":""}},{{"id":"sup-note-2","role":"system","content":"supervisor check ok","timestamp":""}}]}}],"uiSessionState":{{"selectedQuickId":"qs-active"}}}}"#,
            escape_json_str(&repo)
        );
        assert!(state.save_workspace_state_json(&second_append_save).unwrap());

        // Same -delta- id must be replaced by the newer in-memory entry without duplication
        let quick_after_second =
            JsonValue::parse(&state.read_session_logs_json("qs-heavy", None).unwrap()).unwrap();
        let quick_logs_second = quick_after_second
            .get("sessionLogs")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(quick_logs_second.len(), 3);
        assert_eq!(quick_logs_second[0].get("id").and_then(JsonValue::as_str), Some("qs-old-1"));
        assert_eq!(
            quick_logs_second[1].get("id").and_then(JsonValue::as_str),
            Some("qs-heavy-delta-1-0-0")
        );
        assert_eq!(
            quick_logs_second[1].get("content").and_then(JsonValue::as_str),
            Some("Antigravity partial + complete")
        );
        assert_eq!(
            quick_logs_second[2].get("id").and_then(JsonValue::as_str),
            Some("sup-note-2")
        );

        let index_on_disk =
            JsonValue::parse(&fs::read_to_string(DesktopAppState::state_file_path_for_repo(&repo)).unwrap())
                .unwrap();
        let persisted_heavy = index_on_disk
            .get("quickSessions")
            .and_then(JsonValue::as_array)
            .unwrap()
            .iter()
            .find(|q| q.get("id").and_then(JsonValue::as_str) == Some("qs-heavy"))
            .unwrap();
        assert_eq!(
            persisted_heavy
                .get("externalizedLogCount")
                .and_then(JsonValue::as_u64),
            Some(3)
        );
        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "route-level scenario test: one flow over many assertions")]
    fn session_link_tools_map_sessions_and_gate_changes() {
        let dir = workspace_test_dir();
        let state = DesktopAppState::new(dir.to_str().unwrap());
        let saved = r#"{"workspaceSaveVersion":1,"quickSessions":[{"id":"quick-1","title":"q","linkedPrs":[{"number":5,"url":"https://github.com/o/r/pull/5","state":"OPEN"}]}],"epics":[{"id":"ep-1","name":"E","items":[{"id":"sub-1","title":"s","issueNumber":7,"issueUrl":"https://github.com/o/r/issues/7","issueState":"OPEN"}]}]}"#;
        assert_eq!(state.save_workspace_state_json(saved), Ok(true));
        let call_raw = |tool: &str, args: &str| {
            server::LocalBridgeServer::route_request(
                &state,
                "POST",
                "/mcp",
                &format!(r#"{{"tool":"{tool}","arguments":{args}}}"#),
            )
        };
        // The stdio bridge pins `caller_session_id` from CHIASMA_SESSION_ID; mimic that here.
        let call_as = |caller: &str, tool: &str, args: &str| {
            let rest = args.trim_start_matches('{');
            let sep = if rest.trim_start().starts_with('}') { "" } else { "," };
            call_raw(tool, &format!(r#"{{"caller_session_id":"{caller}"{sep}{rest}"#))
        };
        let call = |tool: &str, args: &str| call_as("quick-1", tool, args);

        let quick = call("chiasma_session_links_read", r#"{"session_id":"quick-1"}"#);
        assert!(quick.contains(r#""owner_kind":"quick_session""#), "{quick}");
        assert!(quick.contains(r#""number":5"#), "{quick}");
        let epic_child = call_as("sub-1", "chiasma_session_links_read", r#"{"session_id":"sub-1"}"#);
        assert!(epic_child.contains(r#""owner_kind":"epic_session""#), "{epic_child}");
        assert!(epic_child.contains(r#""number":7"#), "{epic_child}");
        let orch = call_as(
            "orch-1796107996-1-quick-1-orch-plan",
            "chiasma_session_links_read",
            r#"{"session_id":"orch-1796107996-1-quick-1-orch-plan"}"#,
        );
        assert!(orch.contains(r#""session_id":"quick-1""#), "{orch}");
        let orch_worker = call_as(
            "orch-1796107996-2-sub-1-w-subtask-1",
            "chiasma_session_links_read",
            r#"{"session_id":"orch-1796107996-2-sub-1-w-subtask-1"}"#,
        );
        assert!(orch_worker.contains(r#""session_id":"sub-1""#), "{orch_worker}");

        for (args, code) in [
            (r#"{"session_id":"ghost"}"#, "session_not_found"),
            (r#"{"session_id":"orch-1796107996-1-ghost-orch-plan"}"#, "session_not_found"),
            (r#"{"session_id":"sub-1"}"#, "session_forbidden"),
            (r#"{"session_id":"orch-1796107996-2-sub-1-w-subtask-1"}"#, "session_forbidden"),
        ] {
            let res = call("chiasma_session_links_read", args);
            assert!(res.contains(&format!(r#""code":"{code}""#)), "{args}: {res}");
        }
        // Omitting session_id acts on the caller itself; an unknown caller is refused outright.
        let implicit = call("chiasma_session_links_read", r#"{}"#);
        assert!(implicit.contains(r#""session_id":"quick-1""#), "{implicit}");
        for (tool, args) in [
            ("chiasma_session_links_read", r#"{"session_id":"quick-1"}"#),
            ("chiasma_session_link_add", r#"{"session_id":"quick-1","kind":"pr","number":3}"#),
            ("chiasma_session_link_remove", r#"{"session_id":"quick-1","kind":"pr","number":5}"#),
        ] {
            let res = call_raw(tool, args);
            assert!(res.contains(r#""code":"caller_unknown""#), "{tool}: {res}");
        }
        // A caller that is another real session cannot touch quick-1, nor can an unmapped caller.
        for (tool, args) in [
            ("chiasma_session_link_add", r#"{"session_id":"quick-1","kind":"pr","number":3}"#),
            ("chiasma_session_link_remove", r#"{"session_id":"quick-1","kind":"pr","number":5}"#),
            ("chiasma_session_links_read", r#"{"session_id":"quick-1"}"#),
        ] {
            let res = call_as("sub-1", tool, args);
            assert!(res.contains(r#""code":"session_forbidden""#), "{tool}: {res}");
            let res = call_as("ghost", tool, args);
            assert!(res.contains(r#""code":"session_not_found""#), "{tool}: {res}");
        }
        let still = call("chiasma_session_links_read", r#"{"session_id":"quick-1"}"#);
        assert!(still.contains(r#""number":5"#), "{still}");
        let bad_kind = call(
            "chiasma_session_link_add",
            r#"{"session_id":"quick-1","kind":"commit","number":3}"#,
        );
        assert!(bad_kind.contains("invalid_arguments"), "{bad_kind}");
        let bad_number = call(
            "chiasma_session_link_add",
            r#"{"session_id":"quick-1","kind":"pr","number":0}"#,
        );
        assert!(bad_number.contains("invalid_arguments"), "{bad_number}");
        let foreign = call(
            "chiasma_session_link_add",
            r#"{"session_id":"ghost","kind":"pr","number":3}"#,
        );
        assert!(foreign.contains("session_not_found"), "{foreign}");

        let removed = call_as(
            "orch-1796107996-1-quick-1-orch-plan",
            "chiasma_session_link_remove",
            r#"{"session_id":"orch-1796107996-1-quick-1-orch-plan","kind":"pr","number":5}"#,
        );
        assert!(removed.contains(r#""removed":true"#), "{removed}");
        let muts = server::LocalBridgeServer::route_request(&state, "GET", "/api/board/mutations?since_rev=0", "");
        assert!(muts.contains(r#""kind":"session_link""#), "{muts}");
        assert!(muts.contains(r#""sessionId":"quick-1""#), "{muts}");
        let after = call("chiasma_session_links_read", r#"{"session_id":"quick-1"}"#);
        assert!(!after.contains(r#""number":5"#), "{after}");
        let persisted = fs::read_to_string(DesktopAppState::state_file_path_for_repo(dir.to_str().unwrap())).unwrap();
        assert!(persisted.contains("suppressedAutoPrNumbers"), "{persisted}");
        let again = call("chiasma_session_link_remove", r#"{"session_id":"quick-1","kind":"pr","number":5}"#);
        assert!(again.contains(r#""removed":false"#), "{again}");

        state.tool_registry.lock().unwrap().set_enabled("kanban_mcp", false);
        let blocked = call("chiasma_session_links_read", r#"{"session_id":"quick-1"}"#);
        assert!(blocked.contains("opted out"), "{blocked}");
        let _ = fs::remove_dir_all(&dir);
    }

    fn propose_fixture() -> (PathBuf, DesktopAppState) {
        let dir = workspace_test_dir();
        let state = DesktopAppState::new(dir.to_str().unwrap());
        let saved = r#"{"workspaceSaveVersion":1,"quickSessions":[{"id":"quick-1","title":"q"}],"epics":[{"id":"ep-1","name":"E","items":[{"id":"sub-1","title":"s"}]}]}"#;
        assert_eq!(state.save_workspace_state_json(saved), Ok(true));
        (dir, state)
    }

    fn call_propose(state: &DesktopAppState, args: &str) -> String {
        server::LocalBridgeServer::route_request(
            state,
            "POST",
            "/mcp",
            &format!(r#"{{"tool":"chiasma_session_propose","arguments":{args}}}"#),
        )
    }

    #[test]
    fn session_propose_tool_rejects_other_sessions_and_bad_arguments() {
        let (dir, state) = propose_fixture();
        for (args, code) in [
            (r#"{"title":"t","prompt":"p","reason":"r"}"#, "caller_unknown"),
            (r#"{"caller_session_id":"ghost","title":"t","prompt":"p","reason":"r"}"#, "session_not_found"),
            (r#"{"caller_session_id":"quick-1","session_id":"sub-1","title":"t","prompt":"p","reason":"r"}"#, "session_forbidden"),
            (r#"{"caller_session_id":"quick-1","title":"t","prompt":"p"}"#, "invalid_arguments"),
            (r#"{"caller_session_id":"quick-1","title":"","prompt":"p","reason":"r"}"#, "invalid_arguments"),
            (r#"{"caller_session_id":"quick-1","title":"t","prompt":"p","reason":"r","worktree_mode":"x"}"#, "invalid_arguments"),
            (r#"{"caller_session_id":"quick-1","title":"t","prompt":"p","reason":"r","issues":[0]}"#, "invalid_arguments"),
        ] {
            let res = call_propose(&state, args);
            assert!(res.contains(&format!(r#""code":"{code}""#)), "{args}: {res}");
        }
        let muts = server::LocalBridgeServer::route_request(&state, "GET", "/api/board/mutations?since_rev=0", "");
        assert!(!muts.contains("session_proposal"), "{muts}");
        state.tool_registry.lock().unwrap().set_enabled("kanban_mcp", false);
        let blocked = call_propose(&state, r#"{"caller_session_id":"quick-1","title":"t","prompt":"p","reason":"r"}"#);
        assert!(blocked.contains("opted out"), "{blocked}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_propose_tool_records_a_user_gated_card_on_the_callers_session() {
        let (dir, state) = propose_fixture();
        let call = |args: &str| call_propose(&state, args);
        let ok = call(r#"{"caller_session_id":"quick-1","title":"Fix login","prompt":"Fix the login bug","reason":"Different concern"}"#);
        assert!(ok.contains(r#""status":"ok""#), "{ok}");
        assert!(ok.contains(r#""session_id":"quick-1""#), "{ok}");
        assert!(ok.contains("Do not start this work yourself"), "{ok}");
        // An orchestrator worker of the Epic child proposes onto the visible Epic child.
        let epic = call(r#"{"caller_session_id":"orch-1796107996-2-sub-1-w-subtask-1","title":"Docs","prompt":"Write docs","reason":"Later","worktree_mode":"current_branch"}"#);
        assert!(epic.contains(r#""session_id":"sub-1""#), "{epic}");


        let muts = server::LocalBridgeServer::route_request(&state, "GET", "/api/board/mutations?since_rev=0", "");
        assert_eq!(muts.matches(r#""kind":"session_proposal""#).count(), 2, "{muts}");
        assert!(muts.contains(r#""sessionId":"quick-1""#), "{muts}");
        assert!(muts.contains(r#""epicId":"ep-1""#), "{muts}");
        assert!(muts.contains(r#""worktreeMode":"current_branch""#), "{muts}");
        assert!(muts.contains(r#""origin":"agent""#), "{muts}");
        let persisted = fs::read_to_string(DesktopAppState::state_file_path_for_repo(dir.to_str().unwrap())).unwrap();
        assert_eq!(persisted.matches(r#""status":"pending""#).count(), 2, "{persisted}");
        assert!(persisted.contains("Fix the login bug"), "{persisted}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn board_mutations_delta_log_and_route() {
        let dir = workspace_test_dir();
        let state = DesktopAppState::new(dir.to_str().unwrap());
        let r1 = state.record_mcp_board_mutation(McpBoardMutationKind::MoveCard {
            card_id: "card-1".to_string(),
            column: "in_review".to_string(),
        });
        let r2 = state.record_mcp_board_mutation(McpBoardMutationKind::ToggleSubtask {
            card_id: "card-1".to_string(),
            subtask_id: "st-1".to_string(),
            completed: true,
        });
        assert_eq!(r1, 1);
        assert_eq!(r2, 2);

        let all_resp = server::LocalBridgeServer::route_request(
            &state,
            "GET",
            "/api/board/mutations?since_rev=0",
            "",
        );
        let parsed = JsonValue::parse(&all_resp).unwrap();
        assert_eq!(parsed.get("rev").and_then(JsonValue::as_u64), Some(2));
        let muts = parsed.get("mutations").and_then(JsonValue::as_array).unwrap();
        assert_eq!(muts.len(), 2);
        assert_eq!(muts[0].get("kind").and_then(JsonValue::as_str), Some("move_card"));
        assert_eq!(muts[1].get("kind").and_then(JsonValue::as_str), Some("toggle_subtask"));

        let delta_resp = server::LocalBridgeServer::route_request(
            &state,
            "GET",
            "/api/board/mutations?since_rev=1",
            "",
        );
        let delta_parsed = JsonValue::parse(&delta_resp).unwrap();
        let delta_muts = delta_parsed
            .get("mutations")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(delta_muts.len(), 1);
        assert_eq!(
            delta_muts[0].get("subtaskId").and_then(JsonValue::as_str),
            Some("st-1")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_role_model_returns_valid_candidates() {
        let dir = workspace_test_dir();
        let state = DesktopAppState::new(dir.to_str().unwrap());
        let (worker_model, worker_effort) = state.resolve_role_model(subagents::ModelRole::Worker);
        let (light_model, light_effort) =
            state.resolve_role_model(subagents::ModelRole::Lightweight);
        assert!(!worker_model.trim().is_empty() && !worker_effort.trim().is_empty());
        assert!(!light_model.trim().is_empty() && !light_effort.trim().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    fn init_temp_git_repo_for_worktree_test(prefix: &str) -> PathBuf {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_repo = std::env::temp_dir().join(format!("{}-{}", prefix, nanos));
        fs::create_dir_all(&tmp_repo).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.email", "wt-test@chiasma.dev"],
            vec!["config", "user.name", "Chiasma WT Test"],
        ] {
            assert!(std::process::Command::new("git")
                .current_dir(&tmp_repo)
                .args(&args)
                .status()
                .unwrap()
                .success());
        }
        fs::write(tmp_repo.join("README.md"), "# test\n").unwrap();
        for args in [vec!["add", "."], vec!["commit", "-m", "init"]] {
            assert!(std::process::Command::new("git")
                .current_dir(&tmp_repo)
                .args(&args)
                .status()
                .unwrap()
                .success());
        }
        tmp_repo
    }

    fn enable_mock_claude_toolchain(state: &DesktopAppState) {
        let mut toolchains = lock_or_recover(&state.toolchains);
        for tc in toolchains.iter_mut() {
            if tc.id == "claude_code" {
                tc.available = true;
                tc.binary_path = Some("/usr/bin/true".to_string());
            }
        }
    }

    #[test]
    fn test_session_run_reuses_worktree_across_title_change() {
        let tmp_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-reuse-run");
        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        enable_mock_claude_toolchain(&state);

        let first_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/run",
            r#"{"session_id":"sess-wt-reuse-1","title":"Initial Draft Title","agent":"claude_code","worktree_mode":"worktree","prompt":"hello"}"#,
        );
        let first_json = JsonValue::parse(&first_resp).unwrap();
        assert_eq!(
            first_json.get("status").and_then(JsonValue::as_str),
            Some("ok"),
            "{}",
            first_resp
        );
        let first_path = first_json
            .get("worktree_path")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        let first_branch = first_json
            .get("branch")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        assert_ne!(
            fs::canonicalize(&first_path).unwrap(),
            fs::canonicalize(&tmp_repo).unwrap()
        );

        for _ in 0..100 {
            if !state.runner.session_busy("sess-wt-reuse-1") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        let second_body = format!(
            r#"{{"session_id":"sess-wt-reuse-1","title":"Renamed By Lightweight Model","worktree_path":"{}","agent":"claude_code","worktree_mode":"worktree","prompt":"follow up"}}"#,
            escape_json_str(&first_path)
        );
        let second_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/run",
            &second_body,
        );
        let second_json = JsonValue::parse(&second_resp).unwrap();
        assert_eq!(
            second_json.get("status").and_then(JsonValue::as_str),
            Some("ok"),
            "{}",
            second_resp
        );
        assert_eq!(
            fs::canonicalize(
                second_json
                    .get("worktree_path")
                    .and_then(JsonValue::as_str)
                    .unwrap()
            )
            .unwrap(),
            fs::canonicalize(&first_path).unwrap()
        );
        assert_eq!(
            second_json.get("branch").and_then(JsonValue::as_str),
            Some(first_branch.as_str())
        );

        let _ = fs::remove_dir_all(&tmp_repo);
    }

    fn run_status(state: &DesktopAppState, body: &str) -> (String, String) {
        let resp = server::LocalBridgeServer::route_request(state, "POST", "/api/session/run", body);
        let json = JsonValue::parse(&resp).unwrap();
        (
            json.get("status").and_then(JsonValue::as_str).unwrap_or("").to_string(),
            resp,
        )
    }

    fn wait_session_idle(state: &DesktopAppState, id: &str) {
        for _ in 0..100 {
            if !state.runner.session_busy(id) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn test_session_run_uses_worktree_repo_when_target_repo_mismatches() {
        let tmp_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-target-a");
        let other_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-target-b");
        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        enable_mock_claude_toolchain(&state);

        let (status, resp) = run_status(
            &state,
            r#"{"session_id":"sess-target-1","title":"First","agent":"claude_code","worktree_mode":"worktree","prompt":"hello"}"#,
        );
        assert_eq!(status, "ok", "{}", resp);
        let wt_path = JsonValue::parse(&resp)
            .unwrap()
            .get("worktree_path")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        wait_session_idle(&state, "sess-target-1");

        let body = format!(
            r#"{{"session_id":"sess-target-1","title":"First","worktree_path":"{}","target_repo_path":"{}","agent":"claude_code","worktree_mode":"worktree","prompt":"follow up"}}"#,
            escape_json_str(&wt_path),
            escape_json_str(&other_repo.to_string_lossy())
        );
        let (status, resp) = run_status(&state, &body);
        assert_eq!(status, "ok", "{}", resp);
        let second_path = JsonValue::parse(&resp)
            .unwrap()
            .get("worktree_path")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        assert_eq!(
            fs::canonicalize(&second_path).unwrap(),
            fs::canonicalize(&wt_path).unwrap()
        );

        let _ = fs::remove_dir_all(&tmp_repo);
        let _ = fs::remove_dir_all(&other_repo);
    }

    #[test]
    fn test_session_run_accepts_project_registered_with_trailing_slash() {
        let tmp_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-slash");
        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        enable_mock_claude_toolchain(&state);
        {
            let mut registry = lock_or_recover(&state.project_registry);
            let id = registry.active_project_id.clone();
            let project = registry.find_by_id_mut(&id).unwrap();
            project.primary_repo_path = Some(format!("{}/", tmp_repo.to_string_lossy()));
        }

        let body = format!(
            r#"{{"session_id":"sess-slash-1","title":"Slash","target_repo_path":"{}","agent":"claude_code","worktree_mode":"worktree","prompt":"hello"}}"#,
            escape_json_str(&tmp_repo.to_string_lossy())
        );
        let (status, resp) = run_status(&state, &body);
        assert_eq!(status, "ok", "{}", resp);

        let _ = fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    fn test_session_run_rejects_foreign_repo_without_worktree_with_guidance() {
        let tmp_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-foreign-a");
        let other_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-foreign-b");
        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        enable_mock_claude_toolchain(&state);

        let other = other_repo.to_string_lossy().to_string();
        let body = format!(
            r#"{{"session_id":"sess-foreign-1","title":"Foreign","target_repo_path":"{}","agent":"claude_code","worktree_mode":"worktree","prompt":"hello"}}"#,
            escape_json_str(&other)
        );
        let (status, resp) = run_status(&state, &body);
        assert_ne!(status, "ok", "{}", resp);
        assert!(resp.contains("属していません"), "{}", resp);
        assert!(resp.contains("切り替えてから"), "{}", resp);
        assert!(resp.contains(&escape_json_str(&other)), "{}", resp);

        let _ = fs::remove_dir_all(&tmp_repo);
        let _ = fs::remove_dir_all(&other_repo);
    }

    #[test]
    fn test_session_run_ignores_repo_root_worktree_path_in_worktree_mode() {
        let tmp_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-root-guard");
        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        enable_mock_claude_toolchain(&state);

        let body = format!(
            r#"{{"session_id":"sess-wt-root-1","title":"Root Guard Test","worktree_path":"{}","agent":"claude_code","worktree_mode":"worktree","prompt":"hello"}}"#,
            escape_json_str(&tmp_repo.to_string_lossy())
        );
        let resp =
            server::LocalBridgeServer::route_request(&state, "POST", "/api/session/run", &body);
        let json = JsonValue::parse(&resp).unwrap();
        assert_eq!(
            json.get("status").and_then(JsonValue::as_str),
            Some("ok"),
            "{}",
            resp
        );
        let wt_path = json.get("worktree_path").and_then(JsonValue::as_str).unwrap();
        assert!(Path::new(wt_path).is_dir());
        assert_ne!(
            fs::canonicalize(wt_path).unwrap(),
            fs::canonicalize(&tmp_repo).unwrap()
        );

        let _ = fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    fn test_worktree_ensure_reuses_worktree_across_title_change() {
        let tmp_repo = init_temp_git_repo_for_worktree_test("chiasma-wt-ensure-reuse");
        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());

        let first_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/ensure",
            r#"{"card_id":"card-wt-1","title":"First Title"}"#,
        );
        let first_json = JsonValue::parse(&first_resp).unwrap();
        assert_eq!(
            first_json.get("status").and_then(JsonValue::as_str),
            Some("ok"),
            "{}",
            first_resp
        );
        let first_path = first_json
            .get("worktree_path")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        let first_branch = first_json
            .get("branch")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();

        let second_body = format!(
            r#"{{"card_id":"card-wt-1","title":"Completely Different Title","worktree_path":"{}"}}"#,
            escape_json_str(&first_path)
        );
        let second_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/ensure",
            &second_body,
        );
        let second_json = JsonValue::parse(&second_resp).unwrap();
        assert_eq!(
            second_json.get("status").and_then(JsonValue::as_str),
            Some("ok"),
            "{}",
            second_resp
        );
        assert_eq!(
            fs::canonicalize(
                second_json
                    .get("worktree_path")
                    .and_then(JsonValue::as_str)
                    .unwrap()
            )
            .unwrap(),
            fs::canonicalize(&first_path).unwrap()
        );
        assert_eq!(
            second_json.get("branch").and_then(JsonValue::as_str),
            Some(first_branch.as_str())
        );

        let root_body = format!(
            r#"{{"card_id":"card-wt-2","title":"Root Guard Ensure","worktree_path":"{}"}}"#,
            escape_json_str(&tmp_repo.to_string_lossy())
        );
        let root_resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/ensure",
            &root_body,
        );
        let root_json = JsonValue::parse(&root_resp).unwrap();
        assert_eq!(
            root_json.get("status").and_then(JsonValue::as_str),
            Some("ok"),
            "{}",
            root_resp
        );
        let isolated_path = root_json
            .get("worktree_path")
            .and_then(JsonValue::as_str)
            .unwrap();
        assert_ne!(
            fs::canonicalize(isolated_path).unwrap(),
            fs::canonicalize(&tmp_repo).unwrap()
        );

        let _ = fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    fn mcp_gh_pr_checks_dispatches_cleanly() {
        let dir = workspace_test_dir();
        let state = DesktopAppState::new(dir.to_str().unwrap());
        let body = r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"gh_pr_checks","arguments":{"branch":"nonexistent-branch-for-test"}}}"#;
        let resp = server::LocalBridgeServer::route_request(&state, "POST", "/mcp", body);
        assert!(
            !resp.contains("Unknown MCP tool"),
            "gh_pr_checks should be handled, got: {resp}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_session_summarize_init_live_llm_falls_back_to_first_line_in_tests() {
        let dir = workspace_test_dir();
        let state = DesktopAppState::new(dir.to_str().unwrap());
        let resp = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/summarize",
            r#"{"mode":"init","prompt":"\n1行目のタイトル候補\n2行目の詳細説明","use_live_llm":true}"#,
        );
        let json = JsonValue::parse(&resp).unwrap();
        assert_eq!(json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert_eq!(
            json.get("title").and_then(JsonValue::as_str),
            Some("1行目のタイトル候補")
        );
        assert_eq!(
            json.get("summarized_by").and_then(JsonValue::as_str),
            Some("ローカル")
        );
        let summary_line = json
            .get("summary_line")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        assert!(summary_line.contains("1行目のタイトル候補"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn setup_verify_worktree_fixture(
        tag: &str,
    ) -> (std::path::PathBuf, DesktopAppState, agent_kanban_core::models::WorktreeInfo) {
        let tmp_repo = std::env::temp_dir().join(format!(
            "chiasma-test-verify-wt-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_repo);
        fs::create_dir_all(&tmp_repo).unwrap();

        git_ok(&tmp_repo, &["init", "-b", "main"]);
        git_ok(&tmp_repo, &["config", "user.email", "test@chiasma.dev"]);
        git_ok(&tmp_repo, &["config", "user.name", "Chiasma Test"]);
        fs::write(tmp_repo.join("README.md"), "init\n").unwrap();
        git_ok(&tmp_repo, &["add", "README.md"]);
        git_ok(&tmp_repo, &["commit", "-m", "init"]);

        let state = DesktopAppState::new(&tmp_repo.to_string_lossy());
        let mgr = state.current_worktree_mgr();
        let spec = mgr.compute_worktree_spec("pr63-session", "pr63-repro", "main");
        let wt = mgr.ensure_worktree(&spec).expect("feature worktree created");
        // Leave `main` clean (+0) and add diff only in the feature worktree.
        fs::write(Path::new(&wt.path).join("feature.txt"), "line1\nline2\nline3\n").unwrap();
        git_ok(Path::new(&wt.path), &["add", "feature.txt"]);
        git_ok(Path::new(&wt.path), &["commit", "-m", "Add feature lines"]);
        fs::write(Path::new(&wt.path).join("wip.txt"), "wip1\nwip2\n").unwrap();

        let repo_escaped = agent_kanban_core::json::escape_json_str(&tmp_repo.to_string_lossy());
        let wt_escaped = agent_kanban_core::json::escape_json_str(&wt.path);
        let branch_escaped = agent_kanban_core::json::escape_json_str(&wt.branch);
        let workspace_json = format!(
            r#"{{
                "workspaceRepository":"{repo_escaped}",
                "workspaceSaveVersion":1,
                "quickSessions":[
                    {{"id":"qs-pr63","title":"PR63 Quick","worktreePath":"{wt_escaped}","worktreeBranch":"{branch_escaped}","sessionLogs":[]}}
                ],
                "epics":[
                    {{
                        "id":"epic-pr63",
                        "title":"PR63 Epic",
                        "items":[
                            {{"id":"epic-item-wt","title":"Epic With WT","worktreePath":"{wt_escaped}","worktreeBranch":"{branch_escaped}","kanbanStage":"in_progress"}},
                            {{"id":"epic-item-no-wt","title":"Epic Without WT","kanbanStage":"in_progress"}}
                        ]
                    }}
                ]
            }}"#
        );
        assert_eq!(state.save_workspace_state_json(&workspace_json), Ok(true));
        let _ = state.load_workspace_state_json();
        (tmp_repo, state, wt)
    }

    fn assert_verified_feature_worktree(resp: &str, wt: &agent_kanban_core::models::WorktreeInfo) {
        let json = JsonValue::parse(resp).unwrap();
        assert_eq!(json.get("status").and_then(JsonValue::as_str), Some("ok"), "{resp}");
        assert_eq!(json.get("branch").and_then(JsonValue::as_str), Some(wt.branch.as_str()), "{resp}");
        assert_ne!(json.get("branch").and_then(JsonValue::as_str), Some("main"), "{resp}");
        assert!(
            json.get("additions").and_then(JsonValue::as_u64).unwrap_or(0) > 0,
            "must verify feature worktree with real diff rather than clean main (+0): {resp}"
        );
        assert_eq!(
            fs::canonicalize(json.get("worktreePath").and_then(JsonValue::as_str).unwrap()).unwrap(),
            fs::canonicalize(&wt.path).unwrap()
        );
    }

    #[test]
    fn test_harness_verify_worktree_resolves_session_worktree_from_workspace_and_path() {
        let (tmp_repo, state, wt) = setup_verify_worktree_fixture("resolve");
        let wt_escaped = agent_kanban_core::json::escape_json_str(&wt.path);

        let resp_qs = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"harness_verify_worktree","arguments":{"session_id":"qs-pr63","scope":"fast"}}"#,
        );
        assert_verified_feature_worktree(&resp_qs, &wt);

        let resp_epic = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"harness_verify_worktree","arguments":{"session_id":"epic-item-wt","scope":"fast"}}"#,
        );
        assert_verified_feature_worktree(&resp_epic, &wt);

        let resp_wt = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            &format!(
                r#"{{"tool":"harness_verify_worktree","arguments":{{"worktree_path":"{wt_escaped}","scope":"fast"}}}}"#
            ),
        );
        assert_verified_feature_worktree(&resp_wt, &wt);

        let _ = fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    fn test_harness_verify_worktree_refuses_main_fallback_when_unresolved() {
        let (tmp_repo, state, _wt) = setup_verify_worktree_fixture("refuse");

        let cases = [
            r#"{"tool":"harness_verify_worktree","arguments":{"scope":"fast"}}"#,
            r#"{"tool":"harness_verify_worktree","arguments":{"session_id":"unknown-session-id","scope":"fast"}}"#,
            r#"{"tool":"harness_verify_worktree","arguments":{"session_id":"epic-item-no-wt","scope":"fast"}}"#,
            r#"{"tool":"harness_verify_worktree","arguments":{"worktree_path":"/nonexistent/chiasma/worktree","scope":"fast"}}"#,
        ];
        for body in cases {
            let resp = server::LocalBridgeServer::route_request(&state, "POST", "/mcp", body);
            let json = JsonValue::parse(&resp).unwrap();
            assert_eq!(
                json.get("status").and_then(JsonValue::as_str),
                Some("error"),
                "must error instead of verifying main for {body}: {resp}"
            );
            assert!(json.get("branch").is_none(), "must not return main result: {resp}");
        }

        let _ = fs::remove_dir_all(&tmp_repo);
    }

    #[test]
    fn test_harness_verify_worktree_resolves_live_runner_system_init_cwd() {
        let (tmp_repo, state, wt) = setup_verify_worktree_fixture("live");
        let wt_escaped = agent_kanban_core::json::escape_json_str(&wt.path);
        let init_json = format!(
            r#"{{"type":"system","subtype":"init","session_id":"ext-7777","model":"claude-sonnet-4-5","cwd":"{wt_escaped}"}}"#
        );
        let live_cmd = agent_kanban_core::adapters::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"printf '%s\n' "$1""#.to_string(),
                "chiasma-test-init".to_string(),
                init_json,
            ],
            cwd: wt.path.clone(),
            mode: SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process_with_stdin_mode(
                "live-runner-only",
                AgentKind::ClaudeCode,
                &live_cmd,
                &[],
                false,
            )
            .expect("spawn live runner session");
        let wait_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < wait_deadline {
            let has_init = state.runner.snapshot("live-runner-only").is_some_and(|snap| {
                snap.events.iter().any(|ev| {
                    matches!(ev, StructuredSessionEvent::SystemInit { cwd, .. } if !cwd.is_empty())
                })
            });
            if has_init {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let resp_live = server::LocalBridgeServer::route_request(
            &state,
            "POST",
            "/mcp",
            r#"{"tool":"harness_verify_worktree","arguments":{"session_id":"live-runner-only","scope":"fast"}}"#,
        );
        assert_verified_feature_worktree(&resp_live, &wt);
        let _ = state.runner.kill_session("live-runner-only");
        let _ = fs::remove_dir_all(&tmp_repo);
    }
}
