//! Proposals to split work into a separate session (`chiasma_session_propose`, and the
//! orchestrator reviewer's `separate_sessions`).
//!
//! A proposal never starts anything. It is recorded as a `SessionProposal` board mutation that the
//! UI polls from `/api/board/mutations` and shows as a card on the owner session; the user then
//! chooses "start a separate session" or "do it here". The same proposal is appended to the owner
//! session's `sessionProposals` in the saved state so it survives an autosave race and a restart.
//! The new session receives only the proposal's prompt, never the origin session's TurnDigest.

use crate::session_links::{self, LinkKind};
use crate::DesktopAppState;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use agent_kanban_core::{atomic_write_string, lock_or_recover, truncate_utf8_bytes};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Upper bound of proposals taken from one orchestrator review verdict.
pub const MAX_PROPOSALS_PER_REVIEW: usize = 3;
/// Upper bound of proposals one orchestrator run may add over all its review rounds.
pub const MAX_PROPOSALS_PER_RUN: usize = 3;
const MAX_TITLE_BYTES: usize = 240;
const MAX_PROMPT_BYTES: usize = 16_000;
const MAX_REASON_BYTES: usize = 2_000;
const MAX_LINKS: usize = 5;
const STATE_KEY: &str = "sessionProposals";
const DEFAULT_REVIEW_REASON: &str = "全体レビューで、今の目的とは別の関心事として分けることを提案しました";

static PROPOSAL_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposalOrigin {
    Agent,
    Orchestrator,
}

impl ProposalOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Orchestrator => "orchestrator",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposalWorktreeMode {
    Isolated,
    CurrentBranch,
}

impl ProposalWorktreeMode {
    fn parse(raw: Option<&str>) -> Option<Self> {
        match raw.map(str::trim).unwrap_or("") {
            "" | "isolated_worktree" | "worktree" => Some(Self::Isolated),
            "current_branch" => Some(Self::CurrentBranch),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Isolated => "isolated_worktree",
            Self::CurrentBranch => "current_branch",
        }
    }
}

/// An Issue / PR the new session should be linked to.
#[derive(Debug, Clone, PartialEq)]
pub struct ProposedLink {
    pub kind: LinkKind,
    pub number: u64,
    pub url: String,
    pub title: String,
    pub state: String,
}

impl ProposedLink {
    fn number_only(kind: LinkKind, number: u64) -> Self {
        Self {
            kind,
            number,
            url: String::new(),
            title: String::new(),
            state: "OPEN".to_string(),
        }
    }

    fn json(&self) -> JsonValue {
        JsonObjectBuilder::new()
            .str("kind", self.kind.as_str())
            .num_u64("number", self.number)
            .str("url", &self.url)
            .str("title", &self.title)
            .str("state", &self.state)
            .build()
    }
}

/// Validated proposal fields, before the owner session is resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct ProposalDraft {
    pub title: String,
    pub prompt: String,
    pub reason: String,
    pub worktree_mode: ProposalWorktreeMode,
    pub links: Vec<(LinkKind, u64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionProposal {
    pub id: String,
    /// The visible session (quick session or Epic child) that shows the card.
    pub session_id: String,
    /// The Epic of `session_id`, empty for a quick session.
    pub epic_id: String,
    pub origin: ProposalOrigin,
    pub run_id: String,
    pub title: String,
    pub prompt: String,
    pub reason: String,
    pub worktree_mode: ProposalWorktreeMode,
    pub links: Vec<ProposedLink>,
    pub created_at: u64,
}

impl SessionProposal {
    /// The shape stored on the session (`sessionProposals[]`) and read by `sessionProposals.ts`.
    pub fn state_json(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("title", &self.title)
            .str("prompt", &self.prompt)
            .str("reason", &self.reason)
            .str("worktreeMode", self.worktree_mode.as_str())
            .str("origin", self.origin.as_str())
            .val(
                "links",
                JsonValue::Array(self.links.iter().map(ProposedLink::json).collect()),
            )
            .str("status", "pending")
            .num_u64("createdAt", self.created_at);
        if !self.run_id.is_empty() {
            b = b.str("runId", &self.run_id);
        }
        if !self.epic_id.is_empty() {
            b = b.str("epicId", &self.epic_id);
        }
        b.build()
    }

    pub fn to_mutation_json(&self, rev: u64) -> JsonValue {
        JsonObjectBuilder::new()
            .num_u64("rev", rev)
            .str("kind", "session_proposal")
            .str("sessionId", &self.session_id)
            .val("proposal", self.state_json())
            .build()
    }
}

fn err_json(code: &str, msg: &str) -> String {
    JsonObjectBuilder::new()
        .str("status", "error")
        .str("code", code)
        .str("error", msg)
        .build_string()
}

fn trimmed_text(args: &JsonValue, key: &str, max_bytes: usize) -> String {
    let raw = args.get(key).and_then(JsonValue::as_str).unwrap_or("").trim();
    truncate_utf8_bytes(raw, max_bytes).trim_end().to_string()
}

fn parse_numbers(args: &JsonValue, key: &str) -> Result<Vec<u64>, String> {
    let Some(value) = args.get(key) else {
        return Ok(Vec::new());
    };
    if matches!(value, JsonValue::Null) {
        return Ok(Vec::new());
    }
    let list = value
        .as_array()
        .ok_or_else(|| err_json("invalid_arguments", &format!("{key} must be an array of positive integers")))?;
    let mut out: Vec<u64> = Vec::new();
    for item in list {
        let n = item
            .as_u64()
            .filter(|n| (1..=9_007_199_254_740_991).contains(n))
            .ok_or_else(|| err_json("invalid_arguments", &format!("{key} must contain positive integers only")))?;
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

/// Validates the proposal fields shared by the MCP tool and the orchestrator verdict.
/// `reason` may be empty here; the MCP tool requires it, the orchestrator fills a default.
pub fn parse_draft(args: &JsonValue) -> Result<ProposalDraft, String> {
    let title = trimmed_text(args, "title", MAX_TITLE_BYTES);
    let prompt = trimmed_text(args, "prompt", MAX_PROMPT_BYTES);
    if title.is_empty() || prompt.is_empty() {
        return Err(err_json("invalid_arguments", "title and prompt are required"));
    }
    let worktree_mode = ProposalWorktreeMode::parse(args.get("worktree_mode").and_then(JsonValue::as_str))
        .ok_or_else(|| {
            err_json(
                "invalid_arguments",
                "worktree_mode must be \"isolated_worktree\" or \"current_branch\"",
            )
        })?;
    let mut links: Vec<(LinkKind, u64)> = Vec::new();
    for n in parse_numbers(args, "issues")? {
        links.push((LinkKind::Issue, n));
    }
    for n in parse_numbers(args, "prs")? {
        links.push((LinkKind::Pr, n));
    }
    if links.len() > MAX_LINKS {
        return Err(err_json(
            "invalid_arguments",
            &format!("at most {MAX_LINKS} issues and prs can be linked"),
        ));
    }
    Ok(ProposalDraft {
        title,
        prompt,
        reason: trimmed_text(args, "reason", MAX_REASON_BYTES),
        worktree_mode,
        links,
    })
}

/// FNV-1a; gives the orchestrator's proposals a stable id so a repeated suggestion is not shown twice.
fn content_hash(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for b in part.bytes().chain(std::iter::once(0u8)) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn epic_id_of(parsed: &JsonValue, item_id: &str) -> String {
    parsed
        .get("epics")
        .and_then(JsonValue::as_array)
        .and_then(|epics| {
            epics.iter().find(|ep| {
                ep.get("items").and_then(JsonValue::as_array).is_some_and(|items| {
                    items
                        .iter()
                        .any(|it| it.get("id").and_then(JsonValue::as_str) == Some(item_id))
                })
            })
        })
        .and_then(|ep| ep.get("id").and_then(JsonValue::as_str))
        .unwrap_or("")
        .to_string()
}

/// Comparison key of a title: no whitespace, full-width ASCII folded to half-width, ASCII upper case
/// lowered. The TS side (`titleKey`) must follow the same rules.
pub fn title_key(title: &str) -> String {
    title
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// An already-recorded proposal that makes a new one redundant.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExistingProposal {
    pub id: String,
    pub status: String,
    pub started_session_id: String,
}

fn existing_in_state(session: &BTreeMap<String, JsonValue>, proposal: &SessionProposal, key: &str) -> Option<ExistingProposal> {
    session
        .get(STATE_KEY)
        .and_then(JsonValue::as_array)?
        .iter()
        .find(|p| {
            p.get("id").and_then(JsonValue::as_str) == Some(proposal.id.as_str())
                || p.get("title").and_then(JsonValue::as_str).is_some_and(|t| title_key(t) == key)
        })
        .map(|p| {
            let field = |name: &str| p.get(name).and_then(JsonValue::as_str).unwrap_or("").to_string();
            ExistingProposal {
                id: field("id"),
                status: if field("status").is_empty() { "pending".into() } else { field("status") },
                started_session_id: field("startedSessionId"),
            }
        })
}

fn has_proposal(session: &BTreeMap<String, JsonValue>, proposal_id: &str) -> bool {
    session
        .get(STATE_KEY)
        .and_then(JsonValue::as_array)
        .is_some_and(|list| {
            list.iter()
                .any(|p| p.get("id").and_then(JsonValue::as_str) == Some(proposal_id))
        })
}

/// Appends the proposal to the owner session in the saved state. Returns whether it changed.
pub fn apply_proposal_to_state(parsed: &mut JsonValue, proposal: &SessionProposal) -> bool {
    let Some(session) = session_links::find_session_mut(parsed, &proposal.session_id) else {
        return false;
    };
    if has_proposal(session, &proposal.id) {
        return false;
    }
    let mut list = session
        .get(STATE_KEY)
        .and_then(JsonValue::as_array)
        .map(<[JsonValue]>::to_vec)
        .unwrap_or_default();
    list.push(proposal.state_json());
    session.insert(STATE_KEY.to_string(), JsonValue::Array(list));
    true
}

impl DesktopAppState {
    fn read_saved_state(&self) -> Option<JsonValue> {
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        match self.read_workspace_state_for_repo_cached(&io_guard, &repo) {
            Ok(Some((_, parsed))) => Some(parsed),
            _ => None,
        }
    }

    /// Records the proposal for the UI and returns the mutation rev. Fills `epic_id` from the saved state.
    /// When the owner session already has a proposal with the same id or title key, in the saved state
    /// or the mutation buffer, nothing is recorded and that existing proposal is returned as `Err`.
    pub(crate) fn record_session_proposal(&self, mut proposal: SessionProposal) -> Result<u64, ExistingProposal> {
        let parsed = self.read_saved_state().unwrap_or(JsonValue::Null);
        let key = title_key(&proposal.title);
        let mut probe = parsed.clone();
        if let Some(found) = session_links::find_session_mut(&mut probe, &proposal.session_id)
            .and_then(|s| existing_in_state(s, &proposal, &key))
        {
            return Err(found);
        }
        // Not yet merged into the saved state when the UI autosave overwrote it first.
        if let Some(found) = self.buffered_proposal(&proposal, &key) {
            return Err(found);
        }
        proposal.epic_id = epic_id_of(&parsed, &proposal.session_id);
        Ok(self.record_mcp_board_mutation(crate::McpBoardMutationKind::SessionProposal(proposal)))
    }

    fn buffered_proposal(&self, proposal: &SessionProposal, key: &str) -> Option<ExistingProposal> {
        let guard = lock_or_recover(&self.mcp_board_mutations);
        guard.1.iter().find_map(|m| match &m.kind {
            crate::McpBoardMutationKind::SessionProposal(p)
                if p.session_id == proposal.session_id && (p.id == proposal.id || title_key(&p.title) == key) =>
            {
                Some(ExistingProposal {
                    id: p.id.clone(),
                    status: "pending".into(),
                    started_session_id: String::new(),
                })
            }
            _ => None,
        })
    }

    pub(crate) fn patch_workspace_state_session_proposal(&self, proposal: &SessionProposal) {
        let io_guard = lock_or_recover(&self.state_io_lock);
        let repo = self.current_repo_path();
        let Ok(Some((_, mut parsed))) = self.read_workspace_state_for_repo_cached(&io_guard, &repo)
        else {
            return;
        };
        if !apply_proposal_to_state(&mut parsed, proposal) {
            return;
        }
        let raw = parsed.to_json_string();
        let path_str = Self::state_file_path_for_repo(&repo);
        if atomic_write_string(Path::new(&path_str), &raw).is_ok() {
            self.store_workspace_state_cache_locked(&repo, &raw, &parsed);
            self.update_workspace_metadata_locked(&repo, Some(&parsed), None);
        }
    }

    /// Entry point for `chiasma_session_propose`. Acts only on the caller's own session.
    pub fn call_session_propose_tool(&self, args: &JsonValue) -> String {
        let draft = match parse_draft(args) {
            Ok(d) => d,
            Err(e) => return e,
        };
        if draft.reason.is_empty() {
            return err_json("invalid_arguments", "reason is required: say why this should be a separate session");
        }
        let (owner, _) = match session_links::resolve_caller_scoped(self, args) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let repo = self.current_repo_path();
        let mut links = Vec::with_capacity(draft.links.len());
        for (kind, number) in &draft.links {
            match session_links::fetch_link_entry(&repo, *kind, *number) {
                Ok(entry) => links.push(ProposedLink {
                    kind: *kind,
                    number: *number,
                    url: entry.url,
                    title: entry.title,
                    state: entry.state,
                }),
                Err(e) => return e,
            }
        }
        let id = format!(
            "proposal-{}-{}",
            now_millis(),
            PROPOSAL_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let proposal = SessionProposal {
            id: id.clone(),
            session_id: owner.clone(),
            epic_id: String::new(),
            origin: ProposalOrigin::Agent,
            run_id: String::new(),
            title: draft.title,
            prompt: draft.prompt,
            reason: draft.reason,
            worktree_mode: draft.worktree_mode,
            links,
            created_at: now_millis(),
        };
        if let Err(existing) = self.record_session_proposal(proposal) {
            return JsonObjectBuilder::new()
                .str("status", "ok")
                .str("duplicate_of", &existing.id)
                .str("existing_status", &existing.status)
                .str("startedSessionId", &existing.started_session_id)
                .str("session_id", &owner)
                .str(
                    "message",
                    "A proposal with this title already exists, so no new card was created. Do not propose it again; the user decides what happens to the existing one.",
                )
                .build_string();
        }
        JsonObjectBuilder::new()
            .str("status", "ok")
            .str("proposal_id", &id)
            .str("session_id", &owner)
            .str(
                "message",
                "The proposal card is shown to the user. Do not start this work yourself: the user chooses to start a separate session or to have it done here, and you will receive it as a new instruction if they choose here.",
            )
            .build_string()
    }

    /// Records the `separate_sessions` entries of an orchestrator review verdict on the run's owner
    /// session. Invalid entries are skipped; links are kept by number without a GitHub lookup.
    pub(crate) fn record_orchestrator_proposals(&self, run_id: &str, run_session_id: &str, entries: &[JsonValue]) {
        let Ok((owner, _)) = session_links::resolve_owner(self, run_session_id) else {
            return;
        };
        for entry in entries.iter().take(MAX_PROPOSALS_PER_REVIEW) {
            let Ok(draft) = parse_draft(entry) else {
                continue;
            };
            let hash = content_hash(&[&draft.title, &draft.prompt]);
            let proposal = SessionProposal {
                id: format!("proposal-{run_id}-{hash:016x}"),
                session_id: owner.clone(),
                epic_id: String::new(),
                origin: ProposalOrigin::Orchestrator,
                run_id: run_id.to_string(),
                reason: if draft.reason.is_empty() {
                    DEFAULT_REVIEW_REASON.to_string()
                } else {
                    draft.reason
                },
                title: draft.title,
                prompt: draft.prompt,
                worktree_mode: draft.worktree_mode,
                links: draft
                    .links
                    .iter()
                    .map(|(kind, number)| ProposedLink::number_only(*kind, *number))
                    .collect(),
                created_at: now_millis(),
            };
            let _already_recorded = self.record_session_proposal(proposal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(raw: &str) -> JsonValue {
        JsonValue::parse(raw).expect("valid json")
    }

    #[test]
    fn parse_draft_validates_and_normalizes() {
        let d = parse_draft(&args(
            r#"{"title":"  Fix X ","prompt":"do it","reason":"other concern","issues":[3,3],"prs":[9]}"#,
        ))
        .expect("valid draft");
        assert_eq!(d.title, "Fix X");
        assert_eq!(d.worktree_mode, ProposalWorktreeMode::Isolated);
        assert_eq!(d.links, vec![(LinkKind::Issue, 3), (LinkKind::Pr, 9)]);
        let cur = parse_draft(&args(r#"{"title":"t","prompt":"p","worktree_mode":"current_branch"}"#))
            .expect("valid draft");
        assert_eq!(cur.worktree_mode, ProposalWorktreeMode::CurrentBranch);
        assert!(cur.reason.is_empty());
        for bad in [
            r#"{"title":"","prompt":"p"}"#,
            r#"{"title":"t","prompt":"  "}"#,
            r#"{"title":"t","prompt":"p","worktree_mode":"elsewhere"}"#,
            r#"{"title":"t","prompt":"p","issues":[0]}"#,
            r#"{"title":"t","prompt":"p","issues":"3"}"#,
            r#"{"title":"t","prompt":"p","issues":[1,2,3],"prs":[4,5,6]}"#,
        ] {
            let err = parse_draft(&args(bad)).expect_err(bad);
            assert!(err.contains("invalid_arguments"), "{bad}: {err}");
        }
    }

    #[test]
    fn apply_proposal_appends_once_to_quick_and_epic_sessions() {
        let mut parsed = args(
            r#"{"quickSessions":[{"id":"quick-1"}],"epics":[{"id":"ep-1","items":[{"id":"sub-1"}]}]}"#,
        );
        assert_eq!(epic_id_of(&parsed, "sub-1"), "ep-1");
        assert_eq!(epic_id_of(&parsed, "quick-1"), "");
        let mut proposal = SessionProposal {
            id: "proposal-1".into(),
            session_id: "quick-1".into(),
            epic_id: String::new(),
            origin: ProposalOrigin::Agent,
            run_id: String::new(),
            title: "t".into(),
            prompt: "p".into(),
            reason: "r".into(),
            worktree_mode: ProposalWorktreeMode::Isolated,
            links: vec![ProposedLink::number_only(LinkKind::Issue, 4)],
            created_at: 1,
        };
        assert!(apply_proposal_to_state(&mut parsed, &proposal));
        assert!(!apply_proposal_to_state(&mut parsed, &proposal), "same id is not appended twice");
        proposal.session_id = "sub-1".into();
        proposal.epic_id = "ep-1".into();
        assert!(apply_proposal_to_state(&mut parsed, &proposal));
        proposal.session_id = "ghost".into();
        assert!(!apply_proposal_to_state(&mut parsed, &proposal));
        let raw = parsed.to_json_string();
        assert_eq!(raw.matches(r#""id":"proposal-1""#).count(), 2, "{raw}");
        assert!(raw.contains(r#""status":"pending""#), "{raw}");
        assert!(raw.contains(r#""epicId":"ep-1""#), "{raw}");
        let mutation = proposal.to_mutation_json(7).to_json_string();
        assert!(mutation.contains(r#""kind":"session_proposal""#), "{mutation}");
        assert!(mutation.contains(r#""worktreeMode":"isolated_worktree""#), "{mutation}");
    }

    #[test]
    fn title_key_folds_whitespace_width_and_case() {
        for (raw, want) in [
            ("  Fix  X ", "fixx"),
            ("PR のない　セッション", "prのないセッション"),
            ("（ＡＢＣ）１２", "(abc)12"),
        ] {
            assert_eq!(title_key(raw), want, "{raw}");
        }
    }

    #[test]
    fn content_hash_is_stable_and_distinguishes_fields() {
        assert_eq!(content_hash(&["a", "b"]), content_hash(&["a", "b"]));
        assert_ne!(content_hash(&["ab", ""]), content_hash(&["a", "b"]));
    }
}
