//! MCP tools that let a session's own AI read and edit that session's Issue / PR links
//! (`chiasma_session_links_read` / `chiasma_session_link_add` / `chiasma_session_link_remove`).
//!
//! The UI state is authoritative and autosaved with a version, so the AI never rewrites
//! `workspace-state.json` on its own. A change is recorded as a `SessionLink` board mutation:
//! the UI polls `/api/board/mutations` and applies it with `sessionLinks.ts`, and the same change
//! is patched into the saved state so it survives an autosave race and a restart.

use crate::DesktopAppState;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use agent_kanban_core::{atomic_write_string, lock_or_recover};
use std::collections::BTreeMap;
use std::path::Path;

const GH_TIMEOUT_SECS: u64 = 15;
const GH_MAX_OUTPUT: usize = 512 * 1024;
const MAX_ISSUE_BODY_BYTES: usize = 64_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Issue,
    Pr,
}

impl LinkKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "issue" => Some(Self::Issue),
            "pr" | "pull_request" | "pullrequest" => Some(Self::Pr),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Issue => "issue",
            Self::Pr => "pr",
        }
    }

    fn array_key(self) -> &'static str {
        match self {
            Self::Issue => "linkedIssues",
            Self::Pr => "linkedPrs",
        }
    }

    fn suppressed_key(self) -> &'static str {
        match self {
            Self::Issue => "suppressedAutoIssueNumbers",
            Self::Pr => "suppressedAutoPrNumbers",
        }
    }
}

/// A validated link entry read from GitHub (or created by `gh_pr_create`).
#[derive(Debug, Clone, PartialEq)]
pub struct LinkEntry {
    pub kind: LinkKind,
    pub number: u64,
    pub url: String,
    pub title: String,
    pub state: String,
    pub body: Option<String>,
    pub labels: Option<Vec<String>>,
    pub is_draft: Option<bool>,
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionLinkOp {
    Add(LinkEntry),
    Remove { kind: LinkKind, number: u64 },
}

/// One change to a visible session's links, targeted at the owner session id.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionLinkChange {
    pub session_id: String,
    pub op: SessionLinkOp,
}

impl SessionLinkChange {
    pub fn to_mutation_json(&self, rev: u64) -> JsonValue {
        let b = JsonObjectBuilder::new()
            .num_u64("rev", rev)
            .str("kind", "session_link")
            .str("sessionId", &self.session_id);
        match &self.op {
            SessionLinkOp::Remove { kind, number } => b
                .str("op", "remove")
                .str("linkKind", kind.as_str())
                .num_u64("number", *number)
                .build(),
            SessionLinkOp::Add(e) => {
                let mut b = b
                    .str("op", "add")
                    .str("linkKind", e.kind.as_str())
                    .num_u64("number", e.number)
                    .str("url", &e.url)
                    .str("title", &e.title)
                    .str("state", &e.state);
                if let Some(body) = &e.body {
                    b = b.str("body", body);
                }
                if let Some(labels) = &e.labels {
                    let arr = labels.iter().map(|l| JsonValue::Str(l.clone())).collect();
                    b = b.val("labels", JsonValue::Array(arr));
                }
                if let Some(d) = e.is_draft {
                    b = b.bool_val("isDraft", d);
                }
                if let Some(r) = &e.review_decision {
                    b = b.str("reviewDecision", r);
                }
                b.build()
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerKind {
    Quick,
    EpicItem,
}

impl OwnerKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick_session",
            Self::EpicItem => "epic_session",
        }
    }
}

/// Candidate visible-session ids for an id that may belong to an orchestrator run or its worker.
/// Run ids look like `orch-<ts>-<seq>-<owner sid>`; the planner / question / worker sessions append
/// `-orch-plan`, `-orch-question`, `-question-N` or `-w-<subtask>`.
pub fn orchestrator_owner_candidates(raw: &str) -> Vec<String> {
    let Some(rest) = raw.trim().strip_prefix("orch-") else {
        return Vec::new();
    };
    let mut parts = rest.splitn(3, '-');
    let (Some(ts), Some(seq), Some(sid)) = (parts.next(), parts.next(), parts.next()) else {
        return Vec::new();
    };
    if ts.parse::<u64>().is_err() || seq.parse::<u64>().is_err() || sid.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        if !s.is_empty() && !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    };
    for suffix in ["-orch-plan", "-orch-question"] {
        if let Some(stripped) = sid.strip_suffix(suffix) {
            push(stripped);
        }
    }
    for marker in ["-w-", "-question-"] {
        for (i, _) in sid.match_indices(marker) {
            push(&sid[..i]);
        }
    }
    push(sid);
    out
}

/// Where a session id lives in the saved workspace state.
pub fn locate_owner(parsed: &JsonValue, id: &str) -> Option<OwnerKind> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    let has_id = |v: &JsonValue| v.get("id").and_then(JsonValue::as_str) == Some(id);
    if parsed
        .get("quickSessions")
        .and_then(JsonValue::as_array)
        .is_some_and(|list| list.iter().any(has_id))
    {
        return Some(OwnerKind::Quick);
    }
    let in_epics = parsed
        .get("epics")
        .and_then(JsonValue::as_array)
        .is_some_and(|epics| {
            epics.iter().any(|ep| {
                ep.get("items")
                    .and_then(JsonValue::as_array)
                    .is_some_and(|items| items.iter().any(has_id))
            })
        });
    in_epics.then_some(OwnerKind::EpicItem)
}

pub(crate) fn find_session_mut<'a>(
    parsed: &'a mut JsonValue,
    id: &str,
) -> Option<&'a mut BTreeMap<String, JsonValue>> {
    let map = parsed.as_object_mut()?;
    let has_id = |v: &JsonValue| v.get("id").and_then(JsonValue::as_str) == Some(id);
    let in_quick = map
        .get("quickSessions")
        .and_then(JsonValue::as_array)
        .is_some_and(|l| l.iter().any(has_id));
    if in_quick {
        let JsonValue::Array(list) = map.get_mut("quickSessions")? else {
            return None;
        };
        return list.iter_mut().find(|v| has_id(v))?.as_object_mut();
    }
    let JsonValue::Array(epics) = map.get_mut("epics")? else {
        return None;
    };
    for ep in epics.iter_mut() {
        let Some(JsonValue::Array(items)) = ep.as_object_mut().and_then(|m| m.get_mut("items"))
        else {
            continue;
        };
        if let Some(item) = items.iter_mut().find(|v| has_id(v)) {
            return item.as_object_mut();
        }
    }
    None
}

fn number_of(v: &JsonValue) -> Option<u64> {
    v.get("number").and_then(JsonValue::as_u64).filter(|n| *n > 0)
}

/// Linked entries as stored, seeding from the legacy single fields when the array is absent.
fn current_links(session: &BTreeMap<String, JsonValue>, kind: LinkKind) -> Vec<JsonValue> {
    if let Some(JsonValue::Array(list)) = session.get(kind.array_key()) {
        return list.clone();
    }
    match kind {
        LinkKind::Issue => session
            .get("issueNumber")
            .and_then(JsonValue::as_u64)
            .map(|n| {
                vec![JsonObjectBuilder::new()
                    .num_u64("number", n)
                    .str(
                        "url",
                        session.get("issueUrl").and_then(JsonValue::as_str).unwrap_or(""),
                    )
                    .str(
                        "state",
                        session.get("issueState").and_then(JsonValue::as_str).unwrap_or("OPEN"),
                    )
                    .build()]
            })
            .unwrap_or_default(),
        LinkKind::Pr => session
            .get("linkedPr")
            .filter(|v| number_of(v).is_some())
            .map(|v| vec![v.clone()])
            .unwrap_or_default(),
    }
}

fn suppressed_numbers(session: &BTreeMap<String, JsonValue>, kind: LinkKind) -> Vec<u64> {
    session
        .get(kind.suppressed_key())
        .and_then(JsonValue::as_array)
        .map(|l| l.iter().filter_map(JsonValue::as_u64).collect())
        .unwrap_or_default()
}

fn entry_json(e: &LinkEntry) -> JsonValue {
    let mut b = JsonObjectBuilder::new()
        .num_u64("number", e.number)
        .str("url", &e.url)
        .str("state", &e.state)
        .str("linkSource", "manual");
    if let Some(body) = &e.body {
        b = b.str("body", body);
    }
    if let Some(labels) = &e.labels {
        let arr = labels.iter().map(|l| JsonValue::Str(l.clone())).collect();
        b = b.val("labels", JsonValue::Array(arr));
    }
    if let Some(d) = e.is_draft {
        b = b.bool_val("isDraft", d);
    }
    if let Some(r) = &e.review_decision {
        b = b.str("reviewDecision", r);
    }
    b.build()
}

fn set_numbers(session: &mut BTreeMap<String, JsonValue>, key: &str, nums: &[u64]) {
    if nums.is_empty() {
        session.remove(key);
    } else {
        let arr = nums.iter().map(|n| JsonValue::Uint(*n)).collect();
        session.insert(key.to_string(), JsonValue::Array(arr));
    }
}

/// Applies a link change to the saved workspace state. The arrays are authoritative; the UI
/// re-derives the single-field mirrors on load. Returns whether the state changed.
pub fn apply_change_to_state(parsed: &mut JsonValue, change: &SessionLinkChange) -> bool {
    let Some(session) = find_session_mut(parsed, &change.session_id) else {
        return false;
    };
    match &change.op {
        SessionLinkOp::Add(entry) => {
            let mut links = current_links(session, entry.kind);
            let new_json = entry_json(entry);
            match links.iter().position(|l| number_of(l) == Some(entry.number)) {
                Some(i) => {
                    let mut merged = links[i].as_object().cloned().unwrap_or_default();
                    if let Some(new_map) = new_json.as_object() {
                        merged.extend(new_map.clone());
                    }
                    links[i] = JsonValue::Object(merged);
                }
                None => links.push(new_json),
            }
            session.insert(entry.kind.array_key().to_string(), JsonValue::Array(links));
            let mut suppressed = suppressed_numbers(session, entry.kind);
            suppressed.retain(|n| *n != entry.number);
            set_numbers(session, entry.kind.suppressed_key(), &suppressed);
        }
        SessionLinkOp::Remove { kind, number } => {
            let mut links = current_links(session, *kind);
            links.retain(|l| number_of(l) != Some(*number));
            // An empty array means "intentionally empty": the legacy single field must not revive it.
            session.insert(kind.array_key().to_string(), JsonValue::Array(links));
            let mut suppressed = suppressed_numbers(session, *kind);
            if !suppressed.contains(number) {
                suppressed.push(*number);
            }
            set_numbers(session, kind.suppressed_key(), &suppressed);
        }
    }
    true
}

fn err_json(code: &str, msg: &str) -> String {
    JsonObjectBuilder::new()
        .str("status", "error")
        .str("code", code)
        .str("error", msg)
        .build_string()
}

fn link_summary_json(v: &JsonValue) -> JsonValue {
    let mut b = JsonObjectBuilder::new()
        .num_u64("number", number_of(v).unwrap_or(0))
        .str("url", v.get("url").and_then(JsonValue::as_str).unwrap_or(""))
        .str("state", v.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN"));
    if let Some(src) = v.get("linkSource").and_then(JsonValue::as_str) {
        b = b.str("linkSource", src);
    }
    b.build()
}

/// Resolves an id (visible session id, orchestrator run/planner/worker id, or subagent id) to the
/// visible session that owns it.
pub(crate) fn resolve_owner(state: &DesktopAppState, raw_id: &str) -> Result<(String, OwnerKind), String> {
    let raw = raw_id.trim();
    if raw.is_empty() {
        return Err(err_json(
            "missing_session_id",
            "session_id is required (CHIASMA_SESSION_ID is not set for this agent)",
        ));
    }
    let mut candidates: Vec<String> = vec![raw.to_string()];
    candidates.extend(orchestrator_run_owner(state, raw));
    candidates.extend(orchestrator_owner_candidates(raw));
    if let Some(parent) = lock_or_recover(&state.subagent_executions)
        .get(raw)
        .and_then(|e| e.parent_session_id.clone())
    {
        candidates.push(parent);
    }
    let io_guard = lock_or_recover(&state.state_io_lock);
    let repo = state.current_repo_path();
    let parsed = match state.read_workspace_state_for_repo_cached(&io_guard, &repo) {
        Ok(Some((_, parsed))) => parsed,
        Ok(None) => JsonValue::Null,
        Err(e) => return Err(err_json("state_unreadable", &e)),
    };
    candidates
        .into_iter()
        .find_map(|c| locate_owner(&parsed, &c).map(|k| (c, k)))
        .ok_or_else(|| {
            err_json(
                "session_not_found",
                &format!(
                    "session '{raw}' does not match a visible session (quick session or epic session) in the saved workspace; if it was just created, retry in a few seconds"
                ),
            )
        })
}

fn orchestrator_run_owner(state: &DesktopAppState, raw: &str) -> Option<String> {
    let runs = state.orchestrator.list(state, None).ok()?;
    runs.as_array()?
        .iter()
        .filter_map(|run| {
            let id = run.get("id").and_then(JsonValue::as_str)?;
            let owner = run.get("session_id").and_then(JsonValue::as_str)?;
            (raw == id || raw.strip_prefix(id).is_some_and(|r| r.starts_with('-')))
                .then(|| (id.len(), owner.to_string()))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, owner)| owner)
}

fn run_gh_read(repo_dir: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = std::process::Command::new("gh");
    cmd.args(args).current_dir(repo_dir);
    let out = agent_kanban_core::run_command_bounded(
        cmd,
        std::time::Duration::from_secs(GH_TIMEOUT_SECS),
        GH_MAX_OUTPUT,
    )
    .map_err(|e| format!("gh CLI unavailable: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Reads the Issue / PR from GitHub with `gh ... view` (read-only) and fills url, title and state.
pub fn fetch_link_entry(repo_dir: &str, kind: LinkKind, number: u64) -> Result<LinkEntry, String> {
    let num = number.to_string();
    let (label, args): (&str, Vec<&str>) = match kind {
        LinkKind::Issue => (
            "Issue",
            vec!["issue", "view", &num, "--json", "number,title,url,state,body,labels"],
        ),
        LinkKind::Pr => (
            "PR",
            vec!["pr", "view", &num, "--json", "number,title,url,state,isDraft,reviewDecision"],
        ),
    };
    let raw = run_gh_read(repo_dir, &args).map_err(|e| {
        let detail = if e.is_empty() { "not found".to_string() } else { e };
        err_json(
            "github_lookup_failed",
            &format!("{label} #{number} could not be verified on GitHub: {detail}"),
        )
    })?;
    let parsed = JsonValue::parse(&raw)
        .map_err(|e| err_json("github_lookup_failed", &format!("invalid gh output: {e}")))?;
    if parsed.get("number").and_then(JsonValue::as_u64) != Some(number) {
        return Err(err_json(
            "github_lookup_failed",
            &format!("{label} #{number} was not returned by GitHub"),
        ));
    }
    let text = |k: &str| parsed.get(k).and_then(JsonValue::as_str).unwrap_or("").to_string();
    let labels = parsed.get("labels").and_then(JsonValue::as_array).map(|l| {
        l.iter()
            .filter_map(|x| x.get("name").and_then(JsonValue::as_str).map(str::to_string))
            .collect::<Vec<_>>()
    });
    let is_pr = kind == LinkKind::Pr;
    Ok(LinkEntry {
        kind,
        number,
        url: text("url"),
        title: text("title"),
        state: match text("state") {
            s if s.is_empty() => "OPEN".to_string(),
            s => s,
        },
        body: (!is_pr).then(|| {
            agent_kanban_core::truncate_utf8_bytes(&text("body"), MAX_ISSUE_BODY_BYTES).to_string()
        }),
        labels: if is_pr { None } else { labels },
        is_draft: if is_pr {
            parsed.get("isDraft").and_then(JsonValue::as_bool)
        } else {
            None
        },
        review_decision: if is_pr {
            Some(text("reviewDecision")).filter(|s| !s.is_empty())
        } else {
            None
        },
    })
}

fn parse_number(args: &JsonValue) -> Result<u64, String> {
    args.get("number")
        .and_then(JsonValue::as_u64)
        .filter(|n| (1..=9_007_199_254_740_991).contains(n))
        .ok_or_else(|| err_json("invalid_arguments", "number must be a positive integer"))
}

fn parse_kind(args: &JsonValue) -> Result<LinkKind, String> {
    args.get("kind")
        .and_then(JsonValue::as_str)
        .and_then(LinkKind::parse)
        .ok_or_else(|| err_json("invalid_arguments", "kind must be \"issue\" or \"pr\""))
}

fn session_id_arg(args: &JsonValue) -> &str {
    args.get("session_id").and_then(JsonValue::as_str).unwrap_or("")
}

/// Resolves the session a link tool may act on: always the caller's own owner session.
/// `caller_session_id` is pinned by the stdio bridge from `CHIASMA_SESSION_ID`; an explicit
/// `session_id` argument is only accepted when it maps to that same owner.
pub(crate) fn resolve_caller_scoped(state: &DesktopAppState, args: &JsonValue) -> Result<(String, OwnerKind), String> {
    let caller_raw = args
        .get("caller_session_id")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .trim();
    if caller_raw.is_empty() {
        return Err(err_json(
            "caller_unknown",
            "the calling session is unknown (CHIASMA_SESSION_ID is not set); this tool only acts on the caller's own session",
        ));
    }
    let (caller_owner, kind) = resolve_owner(state, caller_raw)?;
    let target_raw = session_id_arg(args).trim();
    if !target_raw.is_empty() {
        let (target_owner, _) = resolve_owner(state, target_raw)?;
        if target_owner != caller_owner {
            return Err(err_json(
                "session_forbidden",
                &format!(
                    "session '{target_raw}' belongs to another session; this tool only acts on the caller's own session ('{caller_owner}')"
                ),
            ));
        }
    }
    Ok((caller_owner, kind))
}

impl DesktopAppState {
    /// Reads the owner session's links from the saved workspace state.
    fn read_owner_links(&self, owner: &str) -> JsonValue {
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        let Ok(Some((_, mut parsed))) = self.read_workspace_state_for_repo_cached(&io_guard, &repo)
        else {
            return JsonValue::Null;
        };
        find_session_mut(&mut parsed, owner)
            .map(|m| JsonValue::Object(m.clone()))
            .unwrap_or(JsonValue::Null)
    }

    pub(crate) fn patch_workspace_state_session_link(&self, change: &SessionLinkChange) {
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        let Ok(Some((_, mut parsed))) = self.read_workspace_state_for_repo_cached(&io_guard, &repo)
        else {
            return;
        };
        if !apply_change_to_state(&mut parsed, change) {
            return;
        }
        let raw = parsed.to_json_string();
        let path_str = Self::state_file_path_for_repo(&repo);
        if atomic_write_string(Path::new(&path_str), &raw).is_ok() {
            self.store_workspace_state_cache_locked(&repo, &raw, &parsed);
            self.update_workspace_metadata_locked(&repo, Some(&parsed), None);
        }
    }

    fn links_read_json(&self, args: &JsonValue) -> String {
        let (owner, owner_kind) = match resolve_caller_scoped(self, args) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let session = self.read_owner_links(&owner);
        let list = |kind: LinkKind| -> JsonValue {
            let Some(map) = session.as_object() else {
                return JsonValue::Array(Vec::new());
            };
            JsonValue::Array(current_links(map, kind).iter().map(link_summary_json).collect())
        };
        JsonObjectBuilder::new()
            .str("status", "ok")
            .str("session_id", &owner)
            .str("owner_kind", owner_kind.as_str())
            .val("issues", list(LinkKind::Issue))
            .val("prs", list(LinkKind::Pr))
            .build_string()
    }

    /// Records a change for the UI and patches the saved state. Returns the mutation rev.
    pub(crate) fn apply_session_link_change(&self, change: SessionLinkChange) -> u64 {
        self.record_mcp_board_mutation(crate::McpBoardMutationKind::SessionLink(change))
    }

    fn link_add_json(&self, args: &JsonValue) -> String {
        let (kind, number) = match (parse_kind(args), parse_number(args)) {
            (Ok(k), Ok(n)) => (k, n),
            (Err(e), _) | (_, Err(e)) => return e,
        };
        let (owner, _) = match resolve_caller_scoped(self, args) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let entry = match fetch_link_entry(&self.current_repo_path(), kind, number) {
            Ok(e) => e,
            Err(e) => return e,
        };
        let already = self.owner_has_link(&owner, kind, number);
        let reply = JsonObjectBuilder::new()
            .str("status", "ok")
            .str("session_id", &owner)
            .str("kind", kind.as_str())
            .num_u64("number", number)
            .str("url", &entry.url)
            .str("title", &entry.title)
            .str("state", &entry.state)
            .bool_val("already_linked", already)
            .build_string();
        self.apply_session_link_change(SessionLinkChange {
            session_id: owner,
            op: SessionLinkOp::Add(entry),
        });
        reply
    }

    fn owner_has_link(&self, owner: &str, kind: LinkKind, number: u64) -> bool {
        self.read_owner_links(owner)
            .as_object()
            .is_some_and(|m| current_links(m, kind).iter().any(|l| number_of(l) == Some(number)))
    }

    fn link_remove_json(&self, args: &JsonValue) -> String {
        let (kind, number) = match (parse_kind(args), parse_number(args)) {
            (Ok(k), Ok(n)) => (k, n),
            (Err(e), _) | (_, Err(e)) => return e,
        };
        let (owner, _) = match resolve_caller_scoped(self, args) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let was_linked = self.owner_has_link(&owner, kind, number);
        if was_linked {
            self.apply_session_link_change(SessionLinkChange {
                session_id: owner.clone(),
                op: SessionLinkOp::Remove { kind, number },
            });
        }
        JsonObjectBuilder::new()
            .str("status", "ok")
            .str("session_id", &owner)
            .str("kind", kind.as_str())
            .num_u64("number", number)
            .bool_val("removed", was_linked)
            .build_string()
    }

    /// Entry point for the three `chiasma_session_link*` MCP tools.
    pub fn call_session_link_tool(&self, tool: &str, args: &JsonValue) -> String {
        match tool {
            "chiasma_session_links_read" => self.links_read_json(args),
            "chiasma_session_link_add" => self.link_add_json(args),
            "chiasma_session_link_remove" => self.link_remove_json(args),
            other => err_json("unknown_tool", other),
        }
    }

    /// Links a PR created by `gh_pr_create` to the calling session. Best effort: returns a short
    /// status string for the tool result and never fails the PR creation.
    pub fn auto_link_created_pr(&self, session_id: &str, number: u64, url: &str, title: &str) -> String {
        let (owner, _) = match resolve_owner(self, session_id) {
            Ok(v) => v,
            Err(_) => return "skipped: session not found".to_string(),
        };
        let entry = LinkEntry {
            kind: LinkKind::Pr,
            number,
            url: url.to_string(),
            title: title.to_string(),
            state: "OPEN".to_string(),
            body: None,
            labels: None,
            is_draft: Some(false),
            review_decision: None,
        };
        self.apply_session_link_change(SessionLinkChange {
            session_id: owner.clone(),
            op: SessionLinkOp::Add(entry),
        });
        format!("linked to {owner}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(json: &str) -> JsonValue {
        JsonValue::parse(json).unwrap()
    }

    fn sample() -> JsonValue {
        state(
            r#"{"quickSessions":[{"id":"quick-1","title":"q","issueNumber":7,"issueUrl":"u7","issueState":"OPEN"}],
                "epics":[{"id":"e1","items":[{"id":"sub-1","title":"s","linkedPr":{"number":3,"url":"u3","state":"OPEN"}}]}]}"#,
        )
    }

    #[test]
    fn locates_quick_epic_and_unknown_sessions() {
        let s = sample();
        assert_eq!(locate_owner(&s, "quick-1"), Some(OwnerKind::Quick));
        assert_eq!(locate_owner(&s, "sub-1"), Some(OwnerKind::EpicItem));
        assert_eq!(locate_owner(&s, "nope"), None);
        assert_eq!(locate_owner(&s, ""), None);
        assert_eq!(locate_owner(&JsonValue::Null, "quick-1"), None);
    }

    #[test]
    fn orchestrator_ids_map_to_owner_candidates() {
        let plan = orchestrator_owner_candidates("orch-1796107996-1-session-1796107995719-orch-plan");
        assert_eq!(plan.first().map(String::as_str), Some("session-1796107995719"));
        let worker = orchestrator_owner_candidates("orch-17-2-quick-1-w-subtask-1");
        assert!(worker.iter().any(|c| c == "quick-1"));
        let question = orchestrator_owner_candidates("orch-17-2-sub-1-orch-question");
        assert!(question.iter().any(|c| c == "sub-1"));
        assert!(orchestrator_owner_candidates("quick-1").is_empty());
        assert!(orchestrator_owner_candidates("orch-notanumber-1-x").is_empty());
        assert!(orchestrator_owner_candidates("orch-1-2-").is_empty());
    }

    fn pr_entry(number: u64) -> LinkEntry {
        LinkEntry {
            kind: LinkKind::Pr,
            number,
            url: format!("https://github.com/o/r/pull/{number}"),
            title: "t".into(),
            state: "OPEN".into(),
            body: None,
            labels: None,
            is_draft: Some(false),
            review_decision: None,
        }
    }

    #[test]
    fn add_seeds_legacy_pr_and_remove_suppresses_without_reviving() {
        let mut s = sample();
        let add = SessionLinkChange {
            session_id: "sub-1".into(),
            op: SessionLinkOp::Add(pr_entry(9)),
        };
        assert!(apply_change_to_state(&mut s, &add));
        let item = s.pointer("/epics/0/items/0").unwrap();
        let prs = item.get("linkedPrs").and_then(JsonValue::as_array).unwrap();
        let nums: Vec<u64> = prs.iter().filter_map(number_of).collect();
        assert_eq!(nums, vec![3, 9]);

        let remove = SessionLinkChange {
            session_id: "sub-1".into(),
            op: SessionLinkOp::Remove { kind: LinkKind::Pr, number: 3 },
        };
        assert!(apply_change_to_state(&mut s, &remove));
        let item = s.pointer("/epics/0/items/0").unwrap();
        let nums: Vec<u64> = item
            .get("linkedPrs")
            .and_then(JsonValue::as_array)
            .unwrap()
            .iter()
            .filter_map(number_of)
            .collect();
        assert_eq!(nums, vec![9]);
        let suppressed = item.get("suppressedAutoPrNumbers").and_then(JsonValue::as_array).unwrap();
        assert_eq!(suppressed.first().and_then(JsonValue::as_u64), Some(3));
    }

    #[test]
    fn removing_last_issue_leaves_an_intentionally_empty_array() {
        let mut s = sample();
        let remove = SessionLinkChange {
            session_id: "quick-1".into(),
            op: SessionLinkOp::Remove { kind: LinkKind::Issue, number: 7 },
        };
        assert!(apply_change_to_state(&mut s, &remove));
        let q = s.pointer("/quickSessions/0").unwrap();
        assert_eq!(q.get("linkedIssues").and_then(JsonValue::as_array).map(<[_]>::len), Some(0));
    }

    #[test]
    fn add_clears_suppression_and_unknown_session_is_a_noop() {
        let mut s = state(
            r#"{"quickSessions":[{"id":"q","title":"t","linkedPrs":[],"suppressedAutoPrNumbers":[5]}],"epics":[]}"#,
        );
        let add = SessionLinkChange { session_id: "q".into(), op: SessionLinkOp::Add(pr_entry(5)) };
        assert!(apply_change_to_state(&mut s, &add));
        let q = s.pointer("/quickSessions/0").unwrap();
        assert!(q.get("suppressedAutoPrNumbers").is_none());
        assert_eq!(q.get("linkedPrs").and_then(JsonValue::as_array).map(<[_]>::len), Some(1));
        let missing = SessionLinkChange { session_id: "zzz".into(), op: SessionLinkOp::Add(pr_entry(1)) };
        assert!(!apply_change_to_state(&mut s, &missing));
    }

    #[test]
    fn argument_validation_rejects_bad_kind_and_number() {
        let bad_kind = state(r#"{"kind":"commit","number":1}"#);
        assert!(parse_kind(&bad_kind).is_err());
        for raw in [r#"{"number":0}"#, r#"{"number":-3}"#, r#"{"number":1.5}"#, r#"{"number":"7"}"#, r#"{}"#] {
            assert!(parse_number(&state(raw)).is_err(), "{raw}");
        }
        assert_eq!(parse_number(&state(r#"{"number":42}"#)), Ok(42));
        assert_eq!(parse_kind(&state(r#"{"kind":"PR"}"#)), Ok(LinkKind::Pr));
    }

    #[test]
    fn mutation_json_carries_the_change() {
        let add = SessionLinkChange { session_id: "q".into(), op: SessionLinkOp::Add(pr_entry(4)) };
        let j = add.to_mutation_json(11);
        assert_eq!(j.get("kind").and_then(JsonValue::as_str), Some("session_link"));
        assert_eq!(j.get("op").and_then(JsonValue::as_str), Some("add"));
        assert_eq!(j.get("linkKind").and_then(JsonValue::as_str), Some("pr"));
        assert_eq!(j.get("number").and_then(JsonValue::as_u64), Some(4));
        assert_eq!(j.get("rev").and_then(JsonValue::as_u64), Some(11));
    }
}
