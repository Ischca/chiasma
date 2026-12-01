use crate::adapters::IssueTrackerAdapter;
use crate::json::JsonValue;
use crate::models::{AgentKind, ColumnId, ExternalIssueLink, Priority, TaskCard};

/// Adapter for GitHub Issues & Pull Requests synchronization via `gh` CLI or GitHub API.
pub struct GitHubIssuesAdapter;

impl IssueTrackerAdapter for GitHubIssuesAdapter {
    fn provider_name(&self) -> &'static str {
        "github"
    }

    fn map_remote_to_column(&self, state: &str, labels: &[String]) -> ColumnId {
        if state.eq_ignore_ascii_case("closed") {
            return ColumnId::Done;
        }
        for label in labels {
            let lower = label.to_ascii_lowercase();
            if lower.contains("review") {
                return ColumnId::InReview;
            }
            if lower.contains("progress") || lower.contains("wip") {
                return ColumnId::InProgress;
            }
            if lower.contains("backlog") {
                return ColumnId::Backlog;
            }
        }
        ColumnId::Todo
    }

    fn build_status_sync_args(
        &self,
        link: &ExternalIssueLink,
        target_column: &ColumnId,
    ) -> Vec<String> {
        let number_str = link.number.to_string();
        match target_column {
            ColumnId::Done => vec![
                "issue".into(),
                "close".into(),
                number_str,
                "--repo".into(),
                link.repo.clone(),
            ],
            ColumnId::InProgress => vec![
                "issue".into(),
                "edit".into(),
                number_str,
                "--repo".into(),
                link.repo.clone(),
                "--add-label".into(),
                "status:in-progress".into(),
                "--remove-label".into(),
                "status:in-review".into(),
            ],
            ColumnId::InReview => vec![
                "issue".into(),
                "edit".into(),
                number_str,
                "--repo".into(),
                link.repo.clone(),
                "--add-label".into(),
                "status:in-review".into(),
                "--remove-label".into(),
                "status:in-progress".into(),
            ],
            _ => vec![
                "issue".into(),
                "reopen".into(),
                number_str,
                "--repo".into(),
                link.repo.clone(),
            ],
        }
    }

    fn parse_issues_json(&self, repo: &str, raw_json: &str) -> Result<Vec<TaskCard>, String> {
        let root = JsonValue::parse(raw_json)?;
        let items = root.as_array().ok_or("expected JSON array of issues")?;

        let mut cards = Vec::with_capacity(items.len());
        for item in items {
            let number = item.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let body = item
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let state = item
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("OPEN")
                .to_string();
            let url = item
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();

            let mut labels = Vec::new();
            if let Some(arr) = item.get("labels").and_then(|v| v.as_array()) {
                for l in arr {
                    if let Some(name) = l.get("name").and_then(|v| v.as_str()) {
                        labels.push(name.to_string());
                    }
                }
            }

            let column = self.map_remote_to_column(&state, &labels);
            cards.push(TaskCard {
                id: format!("issue-{}", number),
                epic_id: None,
                title,
                description: body,
                column,
                priority: Priority::Medium,
                labels,
                subtasks: Vec::new(),
                worktree: None,
                external_issue: Some(ExternalIssueLink {
                    provider: "github".to_string(),
                    repo: repo.to_string(),
                    number,
                    url,
                    remote_state: state.to_lowercase(),
                    linked_pr_number: None,
                    last_synced_at: crate::now_iso8601_utc(),
                }),
                assigned_agent: AgentKind::ClaudeCode,
                review_agent: Some(AgentKind::Codex),
                sessions: Vec::new(),
                pulse_digest: None,
                convergence_state: crate::models::ConvergenceState::RunningInWorktree,
                updated_at: crate::now_iso8601_utc(),
            });
        }

        Ok(cards)
    }
}

impl GitHubIssuesAdapter {
    /// Builds `gh pr list` arguments to fetch open PRs with conflict, draft, CI, and diff stats.
    pub fn build_pr_list_args(repo: &str) -> Vec<String> {
        vec![
            "pr".into(),
            "list".into(),
            "--repo".into(),
            repo.into(),
            "--json".into(),
            "number,title,headRefName,isDraft,mergeable,mergeStateStatus,statusCheckRollup,additions,deletions".into(),
        ]
    }

    fn derive_ci_state(item: &JsonValue, has_conflict: bool) -> String {
        if has_conflict {
            return "conflict".to_string();
        }
        if let Some(checks) = item.get("statusCheckRollup").and_then(|v| v.as_array()) {
            let mut saw_pending = false;
            for chk in checks {
                let conclusion = chk
                    .get("conclusion")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let state = chk
                    .get("state")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let status = chk
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();

                if matches!(
                    conclusion.as_str(),
                    "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
                ) || matches!(state.as_str(), "FAILURE" | "ERROR")
                {
                    return "failure".to_string();
                }
                if matches!(
                    status.as_str(),
                    "IN_PROGRESS" | "QUEUED" | "PENDING" | "WAITING"
                ) || state == "PENDING"
                {
                    saw_pending = true;
                }
            }
            if saw_pending {
                return "pending".to_string();
            }
        }
        "success".to_string()
    }

    /// Parses `gh pr list --json` output into `PullRequestStatusItem` records for the Conductor table
    /// and the right-hand `変更 (PR・Worktree合流マップ)` sidebar.
    pub fn parse_pull_requests_json(
        repo: &str,
        raw_json: &str,
    ) -> Result<Vec<crate::models::PullRequestStatusItem>, String> {
        let root = JsonValue::parse(raw_json)?;
        let items = root.as_array().ok_or("expected JSON array of pull requests")?;

        let mut prs = Vec::with_capacity(items.len());
        for item in items {
            let number = item.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let branch = item
                .get("headRefName")
                .and_then(|v| v.as_str())
                .unwrap_or("main")
                .to_string();
            let is_draft = item
                .get("isDraft")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mergeable = item
                .get("mergeable")
                .and_then(|v| v.as_str())
                .unwrap_or("MERGEABLE");
            let merge_state = item
                .get("mergeStateStatus")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let has_conflict = mergeable.eq_ignore_ascii_case("CONFLICTING")
                || merge_state.eq_ignore_ascii_case("DIRTY");
            let ci_state = Self::derive_ci_state(item, has_conflict);
            let additions = item.get("additions").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let deletions = item.get("deletions").and_then(|v| v.as_u64()).unwrap_or(0) as u32;

            prs.push(crate::models::PullRequestStatusItem {
                repo: repo.to_string(),
                number,
                title,
                branch,
                is_draft,
                has_conflict,
                ci_state,
                additions,
                deletions,
            });
        }
        Ok(prs)
    }

    /// Builds `gh pr view` arguments for fetching CI checks and review comments for a branch.
    pub fn build_pr_view_args(branch: &str) -> Vec<String> {
        vec![
            "pr".into(),
            "view".into(),
            branch.into(),
            "--json".into(),
            "number,title,url,state,isDraft,mergeable,reviewDecision,statusCheckRollup,comments,reviews".into(),
        ]
    }

    /// Parses raw `gh pr view --json` output into normalized JSON for the right-hand Changes panel.
    pub fn parse_pr_details_json(raw_json: &str) -> Result<String, String> {
        use crate::json::escape_json_str;

        let root = JsonValue::parse(raw_json)?;
        let number = root.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
        if number == 0 {
            return Err("PR number missing in gh pr view response".to_string());
        }
        let title = root.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let url = root.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let state = root.get("state").and_then(|v| v.as_str()).unwrap_or("OPEN");
        let is_draft = root.get("isDraft").and_then(|v| v.as_bool()).unwrap_or(false);
        let mergeable = root
            .get("mergeable")
            .and_then(|v| v.as_str())
            .unwrap_or("UNKNOWN");
        let review_decision = root
            .get("reviewDecision")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let mut checks_json = Vec::new();
        if let Some(arr) = root.get("statusCheckRollup").and_then(|v| v.as_array()) {
            for chk in arr {
                let name = chk
                    .get("name")
                    .or_else(|| chk.get("context"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("check");
                let status = chk
                    .get("status")
                    .or_else(|| chk.get("state"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let conclusion = chk
                    .get("conclusion")
                    .or_else(|| chk.get("state"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let details_url = chk
                    .get("detailsUrl")
                    .or_else(|| chk.get("targetUrl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                checks_json.push(format!(
                    r#"{{"name":"{}","status":"{}","conclusion":"{}","detailsUrl":"{}"}}"#,
                    escape_json_str(name),
                    escape_json_str(status),
                    escape_json_str(conclusion),
                    escape_json_str(details_url)
                ));
            }
        }

        let mut comments_json = Vec::new();
        if let Some(arr) = root.get("comments").and_then(|v| v.as_array()) {
            for c in arr {
                let author = c
                    .pointer("/author/login")
                    .and_then(|v| v.as_str())
                    .unwrap_or("reviewer");
                let body = c.get("body").and_then(|v| v.as_str()).unwrap_or("").trim();
                let created_at = c.get("createdAt").and_then(|v| v.as_str()).unwrap_or("");
                if body.is_empty() {
                    continue;
                }
                comments_json.push(format!(
                    r#"{{"author":"{}","body":"{}","createdAt":"{}","state":""}}"#,
                    escape_json_str(author),
                    escape_json_str(body),
                    escape_json_str(created_at)
                ));
            }
        }
        if let Some(arr) = root.get("reviews").and_then(|v| v.as_array()) {
            for r in arr {
                let author = r
                    .pointer("/author/login")
                    .and_then(|v| v.as_str())
                    .unwrap_or("reviewer");
                let body = r.get("body").and_then(|v| v.as_str()).unwrap_or("").trim();
                let rev_state = r.get("state").and_then(|v| v.as_str()).unwrap_or("");
                let submitted_at = r
                    .get("submittedAt")
                    .or_else(|| r.get("createdAt"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if body.is_empty() && !matches!(rev_state, "CHANGES_REQUESTED" | "APPROVED") {
                    continue;
                }
                let normalized_body = if body.is_empty() {
                    rev_state.to_string()
                } else {
                    body.to_string()
                };
                comments_json.push(format!(
                    r#"{{"author":"{}","body":"{}","createdAt":"{}","state":"{}"}}"#,
                    escape_json_str(author),
                    escape_json_str(&normalized_body),
                    escape_json_str(submitted_at),
                    escape_json_str(rev_state)
                ));
            }
        }

        Ok(format!(
            r#"{{"number":{},"title":"{}","url":"{}","state":"{}","isDraft":{},"mergeable":"{}","reviewDecision":"{}","checks":[{}],"comments":[{}]}}"#,
            number,
            escape_json_str(title),
            escape_json_str(url),
            escape_json_str(state),
            is_draft,
            escape_json_str(mergeable),
            escape_json_str(review_decision),
            checks_json.join(","),
            comments_json.join(",")
        ))
    }

    /// Extracts a GitHub issue number from branch segments such as `feat/issue-12` or `fix/issue-12-login`.
    pub fn extract_issue_number_from_branch(branch: &str) -> Option<u64> {
        for segment in branch.trim().split('/') {
            let lower = segment.to_ascii_lowercase();
            let Some(rest) = lower.strip_prefix("issue-") else {
                continue;
            };
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                continue;
            }
            let after = &rest[digits.len()..];
            if !after.is_empty() && !after.starts_with('-') && !after.starts_with('_') {
                continue;
            }
            if let Ok(num) = digits.parse::<u64>() {
                if num > 0 {
                    return Some(num);
                }
            }
        }
        None
    }

    /// Returns true if `body` already contains a GitHub closing keyword for `#<issue_number>`.
    pub fn has_closing_issue_ref(body: &str, issue_number: u64) -> bool {
        if issue_number == 0 {
            return false;
        }
        let target_tag = format!("#{}", issue_number);
        let lower = body.to_ascii_lowercase();
        let keywords = [
            "fixes", "fixed", "fix", "closes", "closed", "close", "resolves", "resolved", "resolve",
        ];
        for (idx, _) in lower.match_indices(&target_tag) {
            let after_idx = idx + target_tag.len();
            if lower[after_idx..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            {
                continue;
            }
            let prefix = lower[..idx].trim_end();
            let prev_word = prefix
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next_back()
                .unwrap_or("");
            if keywords.contains(&prev_word) {
                return true;
            }
        }
        false
    }

    /// Appends `Fixes #<N>` to a PR body when a linked issue is known and not already referenced.
    pub fn append_closing_issue_ref(
        body: &str,
        explicit_issue_number: Option<u64>,
        branch: &str,
    ) -> String {
        let resolved = explicit_issue_number
            .filter(|&n| n > 0)
            .or_else(|| Self::extract_issue_number_from_branch(branch));
        let Some(num) = resolved else {
            return body.to_string();
        };
        if Self::has_closing_issue_ref(body, num) {
            return body.to_string();
        }
        if body.trim().is_empty() {
            format!("Fixes #{}", num)
        } else {
            format!("{}\n\nFixes #{}", body.trim_end(), num)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_github_issues_and_prs_json_sync() {
        let adapter = GitHubIssuesAdapter;
        let sample = r#"[
            {
                "number": 42,
                "title": "Support Git Worktree auto-cleanup on PR merge",
                "body": "Automatically prune worktrees when card moves to Done.",
                "state": "OPEN",
                "url": "https://github.com/agent-kanban/agent-kanban/issues/42",
                "labels": [{"name": "status:in-progress"}, {"name": "enhancement"}]
            }
        ]"#;

        let cards = adapter
            .parse_issues_json("agent-kanban/agent-kanban", sample)
            .expect("should parse gh issues");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, "issue-42");
        assert_eq!(cards[0].column, ColumnId::InProgress);

        let pr_sample = r#"[
            {
                "number": 4293,
                "title": "再審査で前の版の修正案を送らない",
                "headRefName": "feat/fe-4293-recheck",
                "isDraft": true,
                "mergeable": "CONFLICTING",
                "additions": 96,
                "deletions": 41
            }
        ]"#;
        let prs = GitHubIssuesAdapter::parse_pull_requests_json("make-frontend", pr_sample)
            .expect("should parse gh pull requests");
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0].number, 4293);
        assert!(prs[0].is_draft);
        assert!(prs[0].has_conflict);
    }

    #[test]
    fn test_parse_pr_details_json() {
        let sample = r#"{
            "number": 108,
            "title": "feat: add xterm PTY",
            "url": "https://github.com/ischca/chiasma/pull/108",
            "state": "OPEN",
            "isDraft": false,
            "mergeable": "MERGEABLE",
            "reviewDecision": "CHANGES_REQUESTED",
            "statusCheckRollup": [
                {"name": "rust-test", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://ci.example/1"},
                {"context": "lint", "state": "SUCCESS", "targetUrl": "https://ci.example/2"}
            ],
            "comments": [
                {"author": {"login": "alice"}, "body": "Looks promising", "createdAt": "2026-11-20T09:00:00Z"}
            ],
            "reviews": [
                {"author": {"login": "bob"}, "body": "Please handle resize", "state": "CHANGES_REQUESTED", "submittedAt": "2026-11-20T09:05:00Z"}
            ]
        }"#;
        let parsed_str = GitHubIssuesAdapter::parse_pr_details_json(sample).expect("should parse");
        let v = JsonValue::parse(&parsed_str).expect("valid json");
        assert_eq!(v.get("number").and_then(|x| x.as_u64()), Some(108));
        assert_eq!(v.get("reviewDecision").and_then(|x| x.as_str()), Some("CHANGES_REQUESTED"));
        let checks = v.get("checks").and_then(|x| x.as_array()).unwrap();
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].get("conclusion").and_then(|x| x.as_str()), Some("FAILURE"));
        let comments = v.get("comments").and_then(|x| x.as_array()).unwrap();
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[1].get("state").and_then(|x| x.as_str()), Some("CHANGES_REQUESTED"));
    }

    #[test]
    fn test_extract_issue_number_from_branch() {
        assert_eq!(GitHubIssuesAdapter::extract_issue_number_from_branch("feat/issue-12"), Some(12));
        assert_eq!(
            GitHubIssuesAdapter::extract_issue_number_from_branch("fix/issue-42-login"),
            Some(42)
        );
        assert_eq!(GitHubIssuesAdapter::extract_issue_number_from_branch("issue-7"), Some(7));
        assert_eq!(GitHubIssuesAdapter::extract_issue_number_from_branch("feat/w24"), None);
        assert_eq!(GitHubIssuesAdapter::extract_issue_number_from_branch("feat/v2"), None);
        assert_eq!(GitHubIssuesAdapter::extract_issue_number_from_branch("feat/issue-0"), None);
    }

    #[test]
    fn test_has_and_append_closing_issue_ref() {
        assert!(GitHubIssuesAdapter::has_closing_issue_ref("Fixes #12", 12));
        assert!(GitHubIssuesAdapter::has_closing_issue_ref("closes #12\nmore", 12));
        assert!(!GitHubIssuesAdapter::has_closing_issue_ref("Fixes #120", 12));
        assert!(!GitHubIssuesAdapter::has_closing_issue_ref("Related to #12", 12));

        assert_eq!(
            GitHubIssuesAdapter::append_closing_issue_ref("Summary", Some(12), "feat/custom"),
            "Summary\n\nFixes #12"
        );
        assert_eq!(
            GitHubIssuesAdapter::append_closing_issue_ref("", None, "feat/issue-12"),
            "Fixes #12"
        );
        assert_eq!(
            GitHubIssuesAdapter::append_closing_issue_ref("Done\n\ncloses #12", Some(12), "feat/issue-12"),
            "Done\n\ncloses #12"
        );
        assert_eq!(
            GitHubIssuesAdapter::append_closing_issue_ref("Summary", None, "feat/w24"),
            "Summary"
        );
    }
}
