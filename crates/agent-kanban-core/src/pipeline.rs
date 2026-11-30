use crate::models::{
    AgentKind, AgentSession, ColumnId, KanbanBoard, SessionStatus, StructuredSessionEvent,
    TaskCard,
};
use crate::worktree::WorktreeManager;
use std::sync::atomic::{AtomicU64, Ordering};

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1000);

fn next_id(prefix: &str) -> String {
    let n = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    format!("{}-{}-{}", prefix, ts, n)
}

/// Bundle generated when handing off a Kanban card from one agent to another
/// (e.g., `In Progress` [Claude Code] -> `In Review` [OpenAI Codex]).
#[derive(Debug, Clone)]
pub struct CrossAgentHandoffBundle {
    pub card_id: String,
    pub card_title: String,
    pub from_column: ColumnId,
    pub to_column: ColumnId,
    pub previous_agent: Option<AgentKind>,
    pub next_agent: AgentKind,
    pub worktree_branch: String,
    pub worktree_path: String,
    pub synthesized_prompt: String,
}

pub struct PipelineEngine;

impl PipelineEngine {
    /// Transitions a card to a target column, automatically provisioning an isolated Git Worktree
    /// if needed and triggering the configured cross-agent handoff session.
    pub fn transition_card(
        board: &mut KanbanBoard,
        card_id: &str,
        to_column: ColumnId,
        worktree_mgr: &WorktreeManager,
    ) -> Option<CrossAgentHandoffBundle> {
        Self::transition_card_inner(board, card_id, to_column, worktree_mgr, false).ok()
    }

    /// Fallible variant of `transition_card` that propagates `ensure_worktree` errors.
    pub fn try_transition_card(
        board: &mut KanbanBoard,
        card_id: &str,
        to_column: ColumnId,
        worktree_mgr: &WorktreeManager,
    ) -> Result<CrossAgentHandoffBundle, String> {
        Self::transition_card_inner(board, card_id, to_column, worktree_mgr, true)
    }

    fn transition_card_inner(
        board: &mut KanbanBoard,
        card_id: &str,
        to_column: ColumnId,
        worktree_mgr: &WorktreeManager,
        strict_worktree: bool,
    ) -> Result<CrossAgentHandoffBundle, String> {
        let rule = board
            .pipeline_rules
            .iter()
            .find(|r| r.column == to_column)
            .cloned();

        let default_branch = board.default_branch.clone();
        let card = board
            .cards
            .iter_mut()
            .find(|c| c.id == card_id)
            .ok_or_else(|| format!("card '{}' not found", card_id))?;

        let rule = match rule {
            Some(r) => r,
            None => {
                card.column = to_column;
                return Err("no pipeline rule for target column".to_string());
            }
        };

        // 1. Ensure an isolated Git Worktree is attached to the card if required by the column rule
        if rule.auto_create_worktree && card.worktree.is_none() {
            let wt = worktree_mgr.compute_worktree_spec(&card.id, &card.title, &default_branch);
            let live = match worktree_mgr.ensure_worktree(&wt) {
                Ok(live) => live,
                Err(err) => {
                    if strict_worktree || worktree_mgr.repo_root().exists() {
                        return Err(err.to_string());
                    }
                    wt
                }
            };
            card.worktree = Some(live);
        }

        let from_column = card.column.clone();
        card.column = to_column.clone();

        // 2. Determine which agent should take over in this column
        let next_agent = match (&to_column, &card.review_agent, &rule.trigger_agent) {
            (ColumnId::InReview, Some(reviewer), _) => reviewer.clone(),
            (_, _, Some(rule_agent)) => rule_agent.clone(),
            _ => card.assigned_agent.clone(),
        };

        let previous_agent = card.sessions.last().map(|s| s.agent.clone());
        let previous_summary = Self::extract_latest_agent_summary(card);

        let wt_info = card.worktree.clone().unwrap_or_else(|| {
            worktree_mgr.compute_worktree_spec(&card.id, &card.title, &default_branch)
        });

        let synthesized_prompt = Self::build_handoff_prompt(
            card,
            &from_column,
            &to_column,
            previous_agent.as_ref(),
            &next_agent,
            &previous_summary,
            &rule.role_prompt_template,
        );

        // 3. Create and attach the new AgentSession on the card
        let mut events = vec![StructuredSessionEvent::SystemInit {
            session_id: next_id("sess"),
            model: match next_agent {
                AgentKind::ClaudeCode => "claude-sonnet-4-5".to_string(),
                AgentKind::Codex => "codex-1".to_string(),
                AgentKind::Antigravity => "antigravity-agent".to_string(),
                AgentKind::Custom(ref name) => name.clone(),
            },
            cwd: wt_info.path.clone(),
        }];

        if let Some(prev) = previous_agent.clone() {
            if prev != next_agent {
                events.push(StructuredSessionEvent::HandoffSummary {
                    from_agent: prev,
                    to_agent: next_agent.clone(),
                    summary: previous_summary,
                    diff_stat: format!(
                        "+{} -{} across {} files on branch {}",
                        wt_info.additions,
                        wt_info.deletions,
                        wt_info.modified_files.len(),
                        wt_info.branch
                    ),
                });
            }
        }

        let role = match to_column {
            ColumnId::InReview => "reviewer".to_string(),
            ColumnId::InProgress => "implementer".to_string(),
            _ => "assistant".to_string(),
        };

        let new_session = AgentSession {
            id: next_id("session"),
            card_id: card.id.clone(),
            role,
            agent: next_agent.clone(),
            mode: rule.session_mode.clone(),
            status: SessionStatus::Running,
            external_session_id: None,
            worktree_path: wt_info.path.clone(),
            started_at: crate::now_iso8601_utc(),
            events,
        };

        card.sessions.push(new_session);

        Ok(CrossAgentHandoffBundle {
            card_id: card.id.clone(),
            card_title: card.title.clone(),
            from_column,
            to_column,
            previous_agent,
            next_agent,
            worktree_branch: wt_info.branch,
            worktree_path: wt_info.path,
            synthesized_prompt,
        })
    }

    fn extract_latest_agent_summary(card: &TaskCard) -> String {
        for session in card.sessions.iter().rev() {
            let mut delta_tail = String::new();
            let mut saw_delta = false;
            for event in session.events.iter().rev() {
                match event {
                    StructuredSessionEvent::AgentDelta { text } => {
                        saw_delta = true;
                        delta_tail.insert_str(0, text);
                    }
                    StructuredSessionEvent::AgentMessage { text } => {
                        if saw_delta && !delta_tail.trim().is_empty() {
                            return delta_tail.trim().to_string();
                        }
                        return text.clone();
                    }
                    _ if saw_delta => {
                        if !delta_tail.trim().is_empty() {
                            return delta_tail.trim().to_string();
                        }
                        saw_delta = false;
                        delta_tail.clear();
                    }
                    _ => {}
                }
            }
            if saw_delta && !delta_tail.trim().is_empty() {
                return delta_tail.trim().to_string();
            }
        }
        "Initial task kickoff from Kanban card specification.".to_string()
    }

    fn build_handoff_prompt(
        card: &TaskCard,
        from: &ColumnId,
        to: &ColumnId,
        prev_agent: Option<&AgentKind>,
        next_agent: &AgentKind,
        prev_summary: &str,
        template: &str,
    ) -> String {
        let prev_name = prev_agent
            .map(|a| a.display_name())
            .unwrap_or("Kanban Spec");
        let checklist = card
            .subtasks
            .iter()
            .map(|s| {
                format!(
                    "- [{}] {}",
                    if s.completed { "x" } else { " " },
                    s.title
                )
            })
            .collect::<Vec<_>>()
            .join("\n");

        format!(
            "[Kanban Pipeline Handoff: {from_col} -> {to_col}]\n\
             Active Agent: {next} (Handoff from: {prev})\n\
             Task: {title}\n\
             Description: {desc}\n\
             Subtasks:\n{checklist}\n\
             Previous Context Summary:\n{prev_summary}\n\
             Instruction:\n{template}",
            from_col = from.title(),
            to_col = to.title(),
            next = next_agent.display_name(),
            prev = prev_name,
            title = card.title,
            desc = card.description,
            checklist = checklist,
            prev_summary = prev_summary,
            template = template
        )
    }
    /// Retroactively bundles existing standalone QuickTask cards (`epic_id: None`) into an `EpicRoom`.
    pub fn bundle_cards_into_epic(
        board: &mut KanbanBoard,
        epic_id: &str,
        card_ids: &[String],
    ) -> usize {
        if !board.epics.iter().any(|e| e.id == epic_id) {
            return 0;
        }
        let mut matched_ids = Vec::new();
        for card in &mut board.cards {
            if card_ids.iter().any(|id| id == &card.id) {
                card.epic_id = Some(epic_id.to_string());
                matched_ids.push(card.id.clone());
            }
        }
        for epic in &mut board.epics {
            epic.child_card_ids.retain(|id| !matched_ids.contains(id));
            if epic.id == epic_id {
                for cid in &matched_ids {
                    if !epic.child_card_ids.contains(cid) {
                        epic.child_card_ids.push(cid.clone());
                    }
                }
            }
        }
        matched_ids.len()
    }
    /// Updates the workspace-wide default agent settings while preserving per-card overrides.
    pub fn update_default_agents(
        board: &mut KanbanBoard,
        default_worker: AgentKind,
        default_conductor: AgentKind,
        default_reviewer: AgentKind,
    ) {
        board.agent_settings.default_worker_agent = default_worker;
        board.agent_settings.default_conductor_agent = default_conductor;
        board.agent_settings.default_reviewer_agent = default_reviewer;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        ColumnPipelineRule, ConvergenceState, Priority, SessionMode, WorkspaceAgentSettings,
    };

    #[test]
    fn test_cross_agent_pipeline_claude_to_codex_handoff() {
        let wt_mgr = WorktreeManager::new("/workspace/repo", "/workspace/.worktrees");
        let mut board = KanbanBoard {
            project_id: "proj-1".into(),
            project_name: "AgentKanban".into(),
            repo_path: "/workspace/repo".into(),
            default_branch: "main".into(),
            github_repo: Some("org/agent-kanban".into()),
            agent_settings: WorkspaceAgentSettings::default(),
            epics: vec![],
            pipeline_rules: vec![
                ColumnPipelineRule {
                    column: ColumnId::InProgress,
                    auto_create_worktree: true,
                    trigger_agent: Some(AgentKind::ClaudeCode),
                    session_mode: SessionMode::StructuredStream,
                    role_prompt_template: "Implement the feature in an isolated worktree.".into(),
                    sync_github_label: Some("status:in-progress".into()),
                },
                ColumnPipelineRule {
                    column: ColumnId::InReview,
                    auto_create_worktree: true,
                    trigger_agent: Some(AgentKind::Codex),
                    session_mode: SessionMode::StructuredStream,
                    role_prompt_template:
                        "Perform an adversarial review of git diff and run cargo test.".into(),
                    sync_github_label: Some("status:in-review".into()),
                },
            ],
            cards: vec![TaskCard {
                id: "issue-101".into(),
                epic_id: None,
                title: "Add GitHub webhook signature verification".into(),
                description: "Verify HMAC-SHA256 headers on incoming webhooks.".into(),
                column: ColumnId::Todo,
                priority: Priority::High,
                labels: vec!["security".into()],
                subtasks: vec![],
                worktree: None,
                external_issue: None,
                assigned_agent: AgentKind::ClaudeCode,
                review_agent: Some(AgentKind::Codex),
                sessions: vec![],
                pulse_digest: None,
                convergence_state: ConvergenceState::RunningInWorktree,
                updated_at: "2026-10-17T08:00:00Z".into(),
            }],
        };

        // Step 1: Move Todo -> InProgress (auto creates worktree + starts Claude Code)
        let handoff1 = PipelineEngine::transition_card(
            &mut board,
            "issue-101",
            ColumnId::InProgress,
            &wt_mgr,
        )
        .expect("should create InProgress session");

        assert_eq!(handoff1.next_agent, AgentKind::ClaudeCode);
        assert!(board.cards[0].worktree.is_some());
        assert_eq!(board.cards[0].sessions.len(), 1);

        // Simulate Claude Code finishing implementation
        board.cards[0].sessions[0]
            .events
            .push(StructuredSessionEvent::AgentMessage {
                text: "Implemented constant-time HMAC verification in src/webhook.rs.".into(),
            });

        // Step 2: Move InProgress -> InReview (hands off from Claude Code -> OpenAI Codex)
        let handoff2 = PipelineEngine::transition_card(
            &mut board,
            "issue-101",
            ColumnId::InReview,
            &wt_mgr,
        )
        .expect("should create InReview handoff session");

        assert_eq!(handoff2.previous_agent, Some(AgentKind::ClaudeCode));
        assert_eq!(handoff2.next_agent, AgentKind::Codex);
        assert_eq!(board.cards[0].sessions.len(), 2);
        assert!(handoff2
            .synthesized_prompt
            .contains("Implemented constant-time HMAC verification"));
    }
}
