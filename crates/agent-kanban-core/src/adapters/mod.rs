pub mod antigravity;
pub mod attachments;
pub mod claude;
pub mod codex;
pub mod github;
pub mod github_actions;
pub mod github_pr_merge;
pub mod github_pr_watch;
pub mod usage;

use crate::metrics::UsageUpdate;
use crate::models::{
    AgentKind, ColumnId, ExternalIssueLink, HarnessMode, SessionMode, StructuredSessionEvent,
    TaskCard,
};

/// Shared per-turn launch configuration passed across CLI adapters.
#[derive(Debug, Clone, Default)]
pub struct SessionLaunchOptions<'a> {
    pub resume_session_id: Option<&'a str>,
    pub model_variant: Option<&'a str>,
    pub approval_mode: Option<&'a str>,
    pub image_paths: &'a [String],
    pub harness_mode: HarnessMode,
    pub append_system_prompt: Option<&'a str>,
    pub subagent_model: Option<&'a str>,
    pub chiasma_mcp_only: bool,
}

/// Command invocation specification for spawning an agent process in a card's Git worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLaunchCommand {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub mode: SessionMode,
}

/// Pluggable trait for coding agents (Claude Code, OpenAI Codex, Antigravity, Aider, OpenCode, etc.).
/// External contributors can implement this trait in a single file to add support for a new agent.
pub trait AgentAdapter: Send + Sync {
    fn kind(&self) -> AgentKind;

    /// Builds the process launch command for either Structured Stream mode or Interactive PTY mode.
    fn build_launch_command(
        &self,
        worktree_path: &str,
        prompt: &str,
        resume_session_id: Option<&str>,
        mode: SessionMode,
    ) -> AgentLaunchCommand;

    /// Parses a single line of NDJSON / JSON-RPC stdout from the agent into a normalized GUI event.
    fn parse_stream_line(&self, line: &str) -> Option<StructuredSessionEvent>;

    /// Parses a single line of NDJSON / JSON-RPC stdout into zero or more normalized GUI events.
    /// Adapters whose protocol emits multi-block messages (e.g. Claude `assistant` arrays) override this.
    fn parse_stream_events(&self, line: &str) -> Vec<StructuredSessionEvent> {
        self.parse_stream_line(line).into_iter().collect()
    }

    /// Extracts token usage when the line reports it. Providers that never report usage keep `None`.
    fn parse_usage(&self, _line: &str) -> Option<UsageUpdate> {
        None
    }
}

/// Pluggable trait for Issue Trackers (GitHub Issues, Linear, Jira, GitLab, etc.).
pub trait IssueTrackerAdapter: Send + Sync {
    fn provider_name(&self) -> &'static str;

    /// Maps an external issue state and label set to a Kanban column.
    fn map_remote_to_column(&self, state: &str, labels: &[String]) -> ColumnId;

    /// Maps a Kanban column transition back to external tracker CLI/API arguments.
    fn build_status_sync_args(&self, link: &ExternalIssueLink, target_column: &ColumnId) -> Vec<String>;

    /// Parses raw JSON from the issue tracker into Kanban TaskCards.
    fn parse_issues_json(&self, repo: &str, raw_json: &str) -> Result<Vec<TaskCard>, String>;
}
