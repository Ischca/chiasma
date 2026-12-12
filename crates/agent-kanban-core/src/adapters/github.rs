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
    /// Normalizes a requested GitHub issue state filter to `"open"`, `"closed"`, or `"all"`.
    pub fn normalize_issue_state(raw: Option<&str>) -> &'static str {
        match raw.map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("closed") => "closed",
            Some(s) if s.eq_ignore_ascii_case("all") => "all",
            _ => "open",
        }
    }

    /// Builds `gh issue list` arguments with optional state, label, search, and clamped limit (1..=500).
    /// Excludes full `comments` payloads to keep list output compact and well within output caps.
    pub fn build_issue_list_args(
        state: &str,
        label: Option<&str>,
        search: Option<&str>,
        limit: u32,
    ) -> Vec<String> {
        let mut args = vec![
            "issue".into(),
            "list".into(),
            "--limit".into(),
            limit.clamp(1, 500).to_string(),
            "--state".into(),
            Self::normalize_issue_state(Some(state)).into(),
        ];
        if let Some(lbl) = label.map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--label".into());
            args.push(lbl.to_string());
        }
        if let Some(q) = search.map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--search".into());
            args.push(q.to_string());
        }
        args.push("--json".into());
        args.push("number,title,state,stateReason,body,labels,url,author,assignees,updatedAt".into());
        args
    }

    /// Builds lightweight `gh issue list` arguments for counting open and closed issues.
    pub fn build_issue_counts_args() -> Vec<String> {
        vec![
            "issue".into(),
            "list".into(),
            "--limit".into(),
            "500".into(),
            "--state".into(),
            "all".into(),
            "--json".into(),
            "number,state".into(),
        ]
    }

    /// Parses lightweight `gh issue list --json number,state` output into `(open_count, closed_count)`.
    pub fn parse_issue_state_counts(raw_json: &str) -> Result<(u64, u64), String> {
        let root = JsonValue::parse(raw_json)?;
        let items = root.as_array().ok_or("expected JSON array of issue counts")?;
        let mut open_count = 0u64;
        let mut closed_count = 0u64;
        for item in items {
            let state = item.get("state").and_then(|v| v.as_str()).unwrap_or("");
            if state.eq_ignore_ascii_case("CLOSED") {
                closed_count += 1;
            } else if state.eq_ignore_ascii_case("OPEN") {
                open_count += 1;
            }
        }
        Ok((open_count, closed_count))
    }

    /// Builds `gh issue view` arguments for fetching full issue details and comments.
    pub fn build_issue_view_args(number: u64) -> Vec<String> {
        vec![
            "issue".into(),
            "view".into(),
            number.to_string(),
            "--json".into(),
            "number,title,body,state,stateReason,url,author,labels,assignees,milestone,projectItems,comments,createdAt,updatedAt"
                .into(),
        ]
    }

    fn extract_issue_labels(item: &JsonValue) -> (Vec<JsonValue>, Vec<JsonValue>) {
        let mut names = Vec::new();
        let mut details = Vec::new();
        if let Some(arr) = item.get("labels").and_then(|v| v.as_array()) {
            for lbl in arr {
                let Some(name) = lbl.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let color = lbl.get("color").and_then(|v| v.as_str()).unwrap_or("");
                names.push(JsonValue::Str(name.to_string()));
                details.push(
                    crate::json::JsonObjectBuilder::new()
                        .str("name", name)
                        .str("color", color)
                        .build(),
                );
            }
        }
        (names, details)
    }

    fn extract_issue_assignees(item: &JsonValue) -> Vec<JsonValue> {
        item.get("assignees")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("login").and_then(|v| v.as_str()))
                    .map(|login| JsonValue::Str(login.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn extract_milestone(item: &JsonValue) -> JsonValue {
        let Some(m) = item.get("milestone") else {
            return JsonValue::Null;
        };
        let Some(title) = m.get("title").and_then(JsonValue::as_str) else {
            return JsonValue::Null;
        };
        let number = m.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
        let state = m.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
        crate::json::JsonObjectBuilder::new()
            .num_u64("number", number)
            .str("title", title)
            .str("state", state)
            .build()
    }

    fn extract_project_items(item: &JsonValue) -> Vec<JsonValue> {
        item.get("projectItems")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| {
                        let item_id = p.get("id").and_then(JsonValue::as_str).unwrap_or("");
                        let proj = p.get("project");
                        let project_number = proj
                            .and_then(|pr| pr.get("number"))
                            .and_then(JsonValue::as_u64)
                            .unwrap_or(0);
                        let project_title = proj
                            .and_then(|pr| pr.get("title"))
                            .or_else(|| p.get("title"))
                            .and_then(JsonValue::as_str)
                            .unwrap_or("");
                        if item_id.is_empty() && project_title.is_empty() {
                            return None;
                        }
                        Some(
                            crate::json::JsonObjectBuilder::new()
                                .str("itemId", item_id)
                                .num_u64("projectNumber", project_number)
                                .str("projectTitle", project_title)
                                .build(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn extract_review_requests(item: &JsonValue) -> Vec<JsonValue> {
        item.get("reviewRequests")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|r| {
                        r.get("login")
                            .or_else(|| r.get("name"))
                            .or_else(|| r.get("slug"))
                            .and_then(JsonValue::as_str)
                            .filter(|s| !s.is_empty())
                    })
                    .map(|s| JsonValue::Str(s.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn extract_issue_comments(item: &JsonValue) -> Vec<JsonValue> {
        item.get("comments")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|c| {
                        let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let author = c
                            .pointer("/author/login")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let body = c.get("body").and_then(|v| v.as_str()).unwrap_or("");
                        let created_at = c.get("createdAt").and_then(|v| v.as_str()).unwrap_or("");
                        crate::json::JsonObjectBuilder::new()
                            .str("id", id)
                            .str("author", author)
                            .str("body", body)
                            .str("createdAt", created_at)
                            .build()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn build_issue_summary_entry(item: &JsonValue) -> Option<(u64, String, String)> {
        let num = item.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
        if num == 0 {
            return None;
        }
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("Issue");
        let iss_state = item.get("state").and_then(|v| v.as_str()).unwrap_or("OPEN");
        let state_reason = item.get("stateReason").and_then(|v| v.as_str()).unwrap_or("");
        let raw_body = item.get("body").and_then(|v| v.as_str()).unwrap_or("");
        let body_str = crate::truncate_utf8_bytes(raw_body, 12_000);
        let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let author = item
            .pointer("/author/login")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let updated_at = item.get("updatedAt").and_then(|v| v.as_str()).unwrap_or("");
        let comments_count = item
            .get("comments")
            .and_then(|v| v.as_array())
            .map(|a| a.len() as u64);
        let (label_names, label_details) = Self::extract_issue_labels(item);
        let assignees = Self::extract_issue_assignees(item);

        let mut builder = crate::json::JsonObjectBuilder::new()
            .str("id", &format!("gh-issue-{num}"))
            .num_u64("number", num)
            .str("code", &format!("#{num}"))
            .str("title", title)
            .str("body", body_str)
            .str("url", url)
            .val("labels", JsonValue::Array(label_names))
            .val("labelDetails", JsonValue::Array(label_details))
            .str("branch", &format!("feat/issue-{num}"))
            .str("state", iss_state)
            .str("stateReason", state_reason)
            .str("author", author)
            .val("assignees", JsonValue::Array(assignees))
            .str("updatedAt", updated_at);
        if let Some(count) = comments_count {
            builder = builder.num_u64("commentsCount", count);
        }
        let entry = builder.str("kind", "issue").build_string();
        Some((num, iss_state.to_string(), entry))
    }

    /// Parses `gh issue list --json` array output into `(number, state, json_string)` entries.
    pub fn parse_issue_list_entries(raw_json: &str) -> Result<Vec<(u64, String, String)>, String> {
        let root = JsonValue::parse(raw_json)?;
        let items = root.as_array().ok_or("expected JSON array of issues")?;
        Ok(items
            .iter()
            .filter_map(Self::build_issue_summary_entry)
            .collect())
    }

    /// Parses `gh issue view --json` output into a summary `(number, state, json_string)` entry.
    pub fn parse_issue_summary_from_view(raw_json: &str) -> Result<(u64, String, String), String> {
        let root = JsonValue::parse(raw_json)?;
        Self::build_issue_summary_entry(&root)
            .ok_or_else(|| "Issue number missing in gh issue view response".to_string())
    }

    /// Parses raw `gh issue view --json` output into normalized JSON with body and comments.
    pub fn parse_issue_detail_json(raw_json: &str) -> Result<String, String> {
        let root = JsonValue::parse(raw_json)?;
        let num = root.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
        if num == 0 {
            return Err("Issue number missing in gh issue view response".to_string());
        }
        let title = root.get("title").and_then(|v| v.as_str()).unwrap_or("Issue");
        let raw_body = root.get("body").and_then(|v| v.as_str()).unwrap_or("");
        let body_str = crate::truncate_utf8_bytes(raw_body, 64_000);
        let iss_state = root.get("state").and_then(|v| v.as_str()).unwrap_or("OPEN");
        let state_reason = root.get("stateReason").and_then(|v| v.as_str()).unwrap_or("");
        let url = root.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let author = root
            .pointer("/author/login")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let created_at = root.get("createdAt").and_then(|v| v.as_str()).unwrap_or("");
        let updated_at = root.get("updatedAt").and_then(|v| v.as_str()).unwrap_or("");
        let (_, label_details) = Self::extract_issue_labels(&root);
        let assignees = Self::extract_issue_assignees(&root);
        let milestone = Self::extract_milestone(&root);
        let project_items = Self::extract_project_items(&root);
        let comments = Self::extract_issue_comments(&root);
        let comments_count = comments.len() as u64;

        Ok(crate::json::JsonObjectBuilder::new()
            .str("id", &format!("gh-issue-{num}"))
            .num_u64("number", num)
            .str("code", &format!("#{num}"))
            .str("title", title)
            .str("body", body_str)
            .str("state", iss_state)
            .str("stateReason", state_reason)
            .str("url", url)
            .str("branch", &format!("feat/issue-{num}"))
            .str("author", author)
            .val("assignees", JsonValue::Array(assignees))
            .val("labels", JsonValue::Array(label_details))
            .val("milestone", milestone)
            .val("projectItems", JsonValue::Array(project_items))
            .str("createdAt", created_at)
            .str("updatedAt", updated_at)
            .val("comments", JsonValue::Array(comments))
            .num_u64("commentsCount", comments_count)
            .build_string())
    }

    /// Normalizes a requested GitHub PR state filter to `"open"`, `"closed"`, `"merged"`, or `"all"`.
    pub fn normalize_pr_state(raw: Option<&str>) -> &'static str {
        match raw.map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("closed") => "closed",
            Some(s) if s.eq_ignore_ascii_case("merged") => "merged",
            Some(s) if s.eq_ignore_ascii_case("all") => "all",
            _ => "open",
        }
    }

    /// Builds `gh pr list` arguments with state, search, label, author, and clamped limit (1..=100).
    pub fn build_pr_list_query_args(
        state: &str,
        search: Option<&str>,
        label: Option<&str>,
        author: Option<&str>,
        limit: u32,
    ) -> Vec<String> {
        let mut args = vec![
            "pr".into(),
            "list".into(),
            "--limit".into(),
            limit.clamp(1, 100).to_string(),
            "--state".into(),
            Self::normalize_pr_state(Some(state)).into(),
        ];
        if let Some(q) = search.map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--search".into());
            args.push(q.to_string());
        }
        if let Some(lbl) = label.map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--label".into());
            args.push(lbl.to_string());
        }
        if let Some(a) = author.map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--author".into());
            args.push(a.to_string());
        }
        args.push("--json".into());
        args.push("number,title,state,headRefName,baseRefName,author,assignees,labels,isDraft,isCrossRepository,reviewDecision,updatedAt,url,additions,deletions,closingIssuesReferences".into());
        args
    }

    /// Builds `gh pr view <number>` arguments for fetching full PR details, checks, reviews, and files.
    pub fn build_pr_view_by_number_args(number: u64) -> Vec<String> {
        vec![
            "pr".into(),
            "view".into(),
            number.to_string(),
            "--json".into(),
            "number,title,body,state,url,headRefName,baseRefName,author,assignees,labels,isDraft,isCrossRepository,reviewDecision,reviewRequests,milestone,projectItems,mergeable,statusCheckRollup,comments,reviews,files,commits,closingIssuesReferences,createdAt,updatedAt,mergedAt".into(),
        ]
    }

    /// Builds `gh pr diff <number>` arguments for fetching unified diff of a PR.
    pub fn build_pr_diff_args(number: u64) -> Vec<String> {
        vec!["pr".into(), "diff".into(), number.to_string()]
    }

    /// Builds `gh api` arguments for fetching `body_html` with signed image URLs on an issue/PR.
    pub fn build_issue_api_full_args(owner_repo: &str, number: u64) -> Vec<String> {
        vec![
            "api".into(),
            format!("repos/{owner_repo}/issues/{number}"),
            "-H".into(),
            "Accept: application/vnd.github.full+json".into(),
        ]
    }

    /// Builds `gh api` arguments for fetching comment `body_html` with signed image URLs.
    pub fn build_issue_comments_api_full_args(owner_repo: &str, number: u64) -> Vec<String> {
        vec![
            "api".into(),
            format!("repos/{owner_repo}/issues/{number}/comments"),
            "-H".into(),
            "Accept: application/vnd.github.full+json".into(),
        ]
    }

    /// Extracts `"owner/repo"` from a GitHub issue or PR URL, returning `None` if unrecognized.
    pub fn extract_owner_repo_from_url(url: &str) -> Option<String> {
        let rest = url
            .trim()
            .strip_prefix("https://github.com/")
            .or_else(|| url.trim().strip_prefix("http://github.com/"))?;
        let mut parts = rest.split('/').filter(|s| !s.is_empty());
        let owner = parts.next()?;
        let repo = parts.next()?;
        Some(format!("{owner}/{repo}"))
    }

    /// Returns `true` when raw JSON or markdown contains GitHub attachment URLs that may require signing.
    pub fn contains_github_attachment_urls(raw: &str) -> bool {
        raw.contains("github.com/user-attachments/")
            || (raw.contains("github.com/") && raw.contains("/assets/"))
    }

    fn extract_attachment_urls_from_body(body: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = body;
        while let Some(idx) = rest.find("https://github.com/") {
            let after = &rest[idx..];
            let end = after
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | '<' | '>'))
                .unwrap_or(after.len());
            let url = &after[..end];
            if url.contains("/user-attachments/assets/") || url.contains("/assets/") {
                out.push(url.to_string());
            }
            rest = &after[end..];
        }
        out
    }

    fn extract_media_srcs_from_html(body_html: &str) -> Vec<String> {
        let mut out = Vec::new();
        let lower = body_html.to_ascii_lowercase();
        let mut cursor = 0;
        while let Some(rel) = lower[cursor..].find("src=") {
            let attr_start = cursor + rel + 4;
            let bytes = body_html.as_bytes();
            let Some(&quote) = bytes.get(attr_start) else {
                break;
            };
            if quote != b'"' && quote != b'\'' {
                cursor = attr_start;
                continue;
            }
            let val_start = attr_start + 1;
            let Some(end_rel) = body_html[val_start..].find(quote as char) else {
                break;
            };
            let raw_url = body_html[val_start..val_start + end_rel].replace("&amp;", "&");
            if raw_url.starts_with("https://") || raw_url.starts_with("http://") {
                out.push(raw_url);
            }
            cursor = val_start + end_rel + 1;
        }
        out
    }

    /// Pairs original attachment URLs in `body` with signed URLs in `body_html`.
    pub fn extract_signed_image_url_map(
        body: &str,
        body_html: &str,
        out: &mut std::collections::BTreeMap<String, String>,
    ) {
        let orig_urls = Self::extract_attachment_urls_from_body(body);
        if orig_urls.is_empty() || body_html.is_empty() {
            return;
        }
        let html_urls = Self::extract_media_srcs_from_html(body_html);
        if html_urls.is_empty() {
            return;
        }
        for (idx, orig) in orig_urls.iter().enumerate() {
            let asset_id = orig.rsplit('/').next().unwrap_or("");
            let matched = if !asset_id.is_empty() {
                html_urls.iter().find(|h| h.contains(asset_id))
            } else {
                None
            }
            .or_else(|| {
                if orig_urls.len() == html_urls.len() {
                    html_urls.get(idx)
                } else {
                    None
                }
            });
            if let Some(signed) = matched {
                if signed != orig {
                    out.insert(orig.clone(), signed.clone());
                }
            }
        }
    }

    /// Builds a `{ originalUrl: signedUrl }` JSON object from `gh api` full+json responses.
    pub fn parse_signed_image_url_map_from_gh_api(
        issue_api_json: Option<&str>,
        comments_api_json: Option<&str>,
    ) -> JsonValue {
        let mut map = std::collections::BTreeMap::new();
        if let Some(raw_issue) = issue_api_json {
            if let Ok(root) = JsonValue::parse(raw_issue) {
                let body = root.get("body").and_then(JsonValue::as_str).unwrap_or("");
                let body_html = root
                    .get("body_html")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                Self::extract_signed_image_url_map(body, body_html, &mut map);
            }
        }
        if let Some(raw_comments) = comments_api_json {
            if let Ok(JsonValue::Array(items)) = JsonValue::parse(raw_comments) {
                for item in items {
                    let body = item.get("body").and_then(JsonValue::as_str).unwrap_or("");
                    let body_html = item
                        .get("body_html")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("");
                    Self::extract_signed_image_url_map(body, body_html, &mut map);
                }
            }
        }
        JsonValue::Object(
            map.into_iter()
                .map(|(k, v)| (k, JsonValue::Str(v)))
                .collect(),
        )
    }

    /// Builds `gh pr view <branch>` arguments for resolving a branch's PR summary in sync.
    pub fn build_pr_branch_summary_args(branch: &str) -> Vec<String> {
        vec![
            "pr".into(),
            "view".into(),
            branch.into(),
            "--json".into(),
            "number,title,state,headRefName,isDraft,isCrossRepository,reviewDecision,url,closingIssuesReferences".into(),
        ]
    }

    fn extract_closing_issue_numbers(item: &JsonValue) -> Vec<JsonValue> {
        item.get("closingIssuesReferences")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|r| r.get("number").and_then(JsonValue::as_u64))
                    .filter(|&n| n > 0)
                    .map(JsonValue::Uint)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn extract_pr_files(item: &JsonValue) -> Vec<JsonValue> {
        item.get("files")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|f| {
                        let path = f.get("path").and_then(JsonValue::as_str)?;
                        let additions = f.get("additions").and_then(JsonValue::as_u64).unwrap_or(0);
                        let deletions = f.get("deletions").and_then(JsonValue::as_u64).unwrap_or(0);
                        Some(
                            crate::json::JsonObjectBuilder::new()
                                .str("path", path)
                                .num_u64("additions", additions)
                                .num_u64("deletions", deletions)
                                .build(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn extract_pr_checks(item: &JsonValue) -> Vec<JsonValue> {
        let Some(arr) = item.get("statusCheckRollup").and_then(JsonValue::as_array) else {
            return Vec::new();
        };
        arr.iter()
            .map(|chk| {
                let name = chk
                    .get("name")
                    .or_else(|| chk.get("context"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("check");
                let status = chk
                    .get("status")
                    .or_else(|| chk.get("state"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let conclusion = chk
                    .get("conclusion")
                    .or_else(|| chk.get("state"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let details_url = chk
                    .get("detailsUrl")
                    .or_else(|| chk.get("targetUrl"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                crate::json::JsonObjectBuilder::new()
                    .str("name", name)
                    .str("status", status)
                    .str("conclusion", conclusion)
                    .str("detailsUrl", details_url)
                    .build()
            })
            .collect()
    }

    fn extract_pr_reviews(item: &JsonValue) -> Vec<JsonValue> {
        let Some(arr) = item.get("reviews").and_then(JsonValue::as_array) else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(|r| {
                let author = r.pointer("/author/login").and_then(JsonValue::as_str).unwrap_or("reviewer");
                let body = r.get("body").and_then(JsonValue::as_str).unwrap_or("").trim();
                let rev_state = r.get("state").and_then(JsonValue::as_str).unwrap_or("");
                let submitted_at = r
                    .get("submittedAt")
                    .or_else(|| r.get("createdAt"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                if body.is_empty() && !matches!(rev_state, "CHANGES_REQUESTED" | "APPROVED" | "COMMENTED") {
                    return None;
                }
                Some(
                    crate::json::JsonObjectBuilder::new()
                        .str("author", author)
                        .str("body", body)
                        .str("state", rev_state)
                        .str("submittedAt", submitted_at)
                        .build(),
                )
            })
            .collect()
    }

    fn extract_pr_commits(item: &JsonValue) -> Vec<JsonValue> {
        let Some(arr) = item.get("commits").and_then(JsonValue::as_array) else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(|c| {
                let oid = c.get("oid").and_then(JsonValue::as_str).unwrap_or("");
                if oid.is_empty() {
                    return None;
                }
                let headline = c
                    .get("messageHeadline")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let author = c
                    .get("authors")
                    .and_then(JsonValue::as_array)
                    .and_then(|authors| authors.first())
                    .and_then(|a| {
                        a.get("login")
                            .and_then(JsonValue::as_str)
                            .filter(|s| !s.is_empty())
                            .or_else(|| a.get("name").and_then(JsonValue::as_str))
                    })
                    .unwrap_or("");
                let committed_at = c
                    .get("committedDate")
                    .or_else(|| c.get("authoredDate"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                Some(
                    crate::json::JsonObjectBuilder::new()
                        .str("oid", oid)
                        .str("messageHeadline", headline)
                        .str("author", author)
                        .str("committedDate", committed_at)
                        .build(),
                )
            })
            .collect()
    }

    /// `prsByBranch` / `prsByNumber` の 1 件分。同じ形で返すので、フロントは同じ解析で読める。
    fn build_pr_state_value(item: &JsonValue, num: u64) -> JsonValue {
        let title = item.get("title").and_then(JsonValue::as_str).unwrap_or("");
        let url = item.get("url").and_then(JsonValue::as_str).unwrap_or("");
        let state = item.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
        let is_draft = item.get("isDraft").and_then(JsonValue::as_bool).unwrap_or(false);
        let review_decision = item.get("reviewDecision").and_then(JsonValue::as_str).unwrap_or("");
        let closing_issues = Self::extract_closing_issue_numbers(item);
        crate::json::JsonObjectBuilder::new()
            .num_u64("number", num)
            .str("title", title)
            .str("url", url)
            .str("state", state)
            .bool_val("isDraft", is_draft)
            .str("reviewDecision", review_decision)
            .val("closingIssues", JsonValue::Array(closing_issues))
            .build()
    }

    fn build_pr_branch_link_value(item: &JsonValue) -> Option<(String, JsonValue)> {
        let num = item.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
        if num == 0 {
            return None;
        }
        let branch = item.get("headRefName").and_then(JsonValue::as_str).unwrap_or("").trim();
        if branch.is_empty() {
            return None;
        }
        // フォークからのPRは同名ブランチでも別物なので、同じリポジトリのPRだけを対象にする
        if item.get("isCrossRepository").and_then(JsonValue::as_bool).unwrap_or(false) {
            return None;
        }
        let val = Self::build_pr_state_value(item, num);
        Some((branch.to_string(), val))
    }

    fn build_pr_list_entry_json(item: &JsonValue) -> Option<String> {
        let num = item.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
        if num == 0 {
            return None;
        }
        let title = item.get("title").and_then(JsonValue::as_str).unwrap_or("PR");
        let state = item.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
        let head = item.get("headRefName").and_then(JsonValue::as_str).unwrap_or("");
        let base = item.get("baseRefName").and_then(JsonValue::as_str).unwrap_or("main");
        let author = item.pointer("/author/login").and_then(JsonValue::as_str).unwrap_or("");
        let is_draft = item.get("isDraft").and_then(JsonValue::as_bool).unwrap_or(false);
        let review_decision = item.get("reviewDecision").and_then(JsonValue::as_str).unwrap_or("");
        let updated_at = item.get("updatedAt").and_then(JsonValue::as_str).unwrap_or("");
        let url = item.get("url").and_then(JsonValue::as_str).unwrap_or("");
        let additions = item.get("additions").and_then(JsonValue::as_u64).unwrap_or(0);
        let deletions = item.get("deletions").and_then(JsonValue::as_u64).unwrap_or(0);
        let (_, label_details) = Self::extract_issue_labels(item);
        let assignees = Self::extract_issue_assignees(item);
        let closing_issues = Self::extract_closing_issue_numbers(item);

        Some(
            crate::json::JsonObjectBuilder::new()
                .str("id", &format!("gh-pr-{num}"))
                .num_u64("number", num)
                .str("code", &format!("#{num}"))
                .str("title", title)
                .str("state", state)
                .str("branch", head)
                .str("headRefName", head)
                .str("baseRefName", base)
                .str("author", author)
                .val("assignees", JsonValue::Array(assignees))
                .val("labels", JsonValue::Array(label_details))
                .bool_val("isDraft", is_draft)
                .str("reviewDecision", review_decision)
                .str("updatedAt", updated_at)
                .str("url", url)
                .num_u64("additions", additions)
                .num_u64("deletions", deletions)
                .val("closingIssues", JsonValue::Array(closing_issues))
                .str("kind", "pr")
                .build_string(),
        )
    }

    /// Parses `gh pr list --json` output into normalized JSON strings for `GET /api/github/prs`.
    pub fn parse_pr_list_items_json(raw_json: &str) -> Result<Vec<String>, String> {
        let root = JsonValue::parse(raw_json)?;
        let items = root.as_array().ok_or("expected JSON array of pull requests")?;
        Ok(items.iter().filter_map(Self::build_pr_list_entry_json).collect())
    }

    /// Returns true if `candidate` should replace `existing` for the same head branch:
    /// OPEN PRs take priority over non-OPEN PRs; ties break by higher PR number.
    pub fn should_replace_pr_branch_entry(existing: &JsonValue, candidate: &JsonValue) -> bool {
        let is_open = |v: &JsonValue| {
            v.get("state")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .eq_ignore_ascii_case("OPEN")
        };
        let num = |v: &JsonValue| v.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
        match (is_open(candidate), is_open(existing)) {
            (true, false) => true,
            (false, true) => false,
            _ => num(candidate) > num(existing),
        }
    }

    /// Parses `gh pr list --json` output into `(headRefName, JsonValue)` pairs for `prsByBranch`.
    pub fn parse_prs_by_branch_map(raw_json: &str) -> Result<Vec<(String, JsonValue)>, String> {
        let root = JsonValue::parse(raw_json)?;
        let items = root.as_array().ok_or("expected JSON array of pull requests")?;
        Ok(items.iter().filter_map(Self::build_pr_branch_link_value).collect())
    }

    /// Parses `gh pr list --json` output into `(number, JsonValue)` pairs for `prsByNumber`,
    /// keeping only the requested numbers. Unlike the branch map, fork PRs are kept: a PR number
    /// is unique within the repository. PRs older than the list limit are absent from the result.
    pub fn parse_prs_by_number_map(
        raw_json: &str,
        numbers: &[u64],
    ) -> Result<Vec<(u64, JsonValue)>, String> {
        let root = JsonValue::parse(raw_json)?;
        let items = root.as_array().ok_or("expected JSON array of pull requests")?;
        Ok(items
            .iter()
            .filter_map(|item| {
                let num = item.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
                (num > 0 && numbers.contains(&num))
                    .then(|| (num, Self::build_pr_state_value(item, num)))
            })
            .collect())
    }

    /// Parses a single `gh pr view --json` output into `(headRefName, JsonValue)` for `prsByBranch`.
    pub fn parse_pr_branch_link_from_view(raw_json: &str) -> Result<(String, JsonValue), String> {
        let root = JsonValue::parse(raw_json)?;
        Self::build_pr_branch_link_value(&root)
            .ok_or_else(|| "PR number or headRefName missing in gh pr view response".to_string())
    }

    /// Parses `gh pr view <number> --json` output into full PR detail JSON for `GET /api/github/pr`.
    pub fn parse_pr_full_detail_json(raw_json: &str) -> Result<String, String> {
        let root = JsonValue::parse(raw_json)?;
        let num = root.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
        if num == 0 {
            return Err("PR number missing in gh pr view response".to_string());
        }
        let title = root.get("title").and_then(JsonValue::as_str).unwrap_or("PR");
        let raw_body = root.get("body").and_then(JsonValue::as_str).unwrap_or("");
        let body_str = crate::truncate_utf8_bytes(raw_body, 64_000);
        let state = root.get("state").and_then(JsonValue::as_str).unwrap_or("OPEN");
        let url = root.get("url").and_then(JsonValue::as_str).unwrap_or("");
        let head = root.get("headRefName").and_then(JsonValue::as_str).unwrap_or("");
        let base = root.get("baseRefName").and_then(JsonValue::as_str).unwrap_or("main");
        let author = root.pointer("/author/login").and_then(JsonValue::as_str).unwrap_or("");
        let is_draft = root.get("isDraft").and_then(JsonValue::as_bool).unwrap_or(false);
        let is_cross_repository = root
            .get("isCrossRepository")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let review_decision = root.get("reviewDecision").and_then(JsonValue::as_str).unwrap_or("");
        let mergeable = root.get("mergeable").and_then(JsonValue::as_str).unwrap_or("UNKNOWN");
        let created_at = root.get("createdAt").and_then(JsonValue::as_str).unwrap_or("");
        let updated_at = root.get("updatedAt").and_then(JsonValue::as_str).unwrap_or("");
        let merged_at = root.get("mergedAt").and_then(JsonValue::as_str).unwrap_or("");
        let (_, label_details) = Self::extract_issue_labels(&root);
        let assignees = Self::extract_issue_assignees(&root);
        let review_requests = Self::extract_review_requests(&root);
        let milestone = Self::extract_milestone(&root);
        let project_items = Self::extract_project_items(&root);
        let checks = Self::extract_pr_checks(&root);
        let comments = Self::extract_issue_comments(&root);
        let reviews = Self::extract_pr_reviews(&root);
        let files = Self::extract_pr_files(&root);
        let commits = Self::extract_pr_commits(&root);
        let closing_issues = Self::extract_closing_issue_numbers(&root);

        Ok(crate::json::JsonObjectBuilder::new()
            .str("id", &format!("gh-pr-{num}"))
            .num_u64("number", num)
            .str("code", &format!("#{num}"))
            .str("title", title)
            .str("body", body_str)
            .str("state", state)
            .str("url", url)
            .str("branch", head)
            .str("headRefName", head)
            .str("baseRefName", base)
            .str("author", author)
            .val("assignees", JsonValue::Array(assignees))
            .val("labels", JsonValue::Array(label_details))
            .bool_val("isDraft", is_draft)
            .bool_val("isCrossRepository", is_cross_repository)
            .str("reviewDecision", review_decision)
            .val("reviewRequests", JsonValue::Array(review_requests))
            .val("milestone", milestone)
            .val("projectItems", JsonValue::Array(project_items))
            .str("mergeable", mergeable)
            .str("createdAt", created_at)
            .str("updatedAt", updated_at)
            .str("mergedAt", merged_at)
            .val("closingIssues", JsonValue::Array(closing_issues))
            .val("checks", JsonValue::Array(checks))
            .val("comments", JsonValue::Array(comments))
            .val("reviews", JsonValue::Array(reviews))
            .val("files", JsonValue::Array(files))
            .val("commits", JsonValue::Array(commits))
            .build_string())
    }

    /// Extracts PR URL and PR number from `gh pr create` stdout output.
    pub fn extract_pr_url_and_number(raw_output: &str) -> (String, Option<u64>) {
        let url = raw_output
            .split_whitespace()
            .rev()
            .find(|tok| tok.starts_with("https://") || tok.starts_with("http://"))
            .map(|tok| tok.trim_end_matches('/').to_string())
            .unwrap_or_else(|| raw_output.trim().to_string());
        let number = url
            .rsplit('/')
            .next()
            .and_then(|seg| seg.parse::<u64>().ok())
            .filter(|&n| n > 0);
        (url, number)
    }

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

    pub(crate) fn derive_ci_state(item: &JsonValue, has_conflict: bool) -> String {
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

    #[test]
    fn test_build_issue_list_and_view_args() {
        let args = GitHubIssuesAdapter::build_issue_list_args(
            "ALL",
            Some(" bug "),
            Some(" crash "),
            750,
        );
        assert_eq!(
            args,
            vec![
                "issue",
                "list",
                "--limit",
                "500",
                "--state",
                "all",
                "--label",
                "bug",
                "--search",
                "crash",
                "--json",
                "number,title,state,stateReason,body,labels,url,author,assignees,updatedAt",
            ]
        );

        let min_args = GitHubIssuesAdapter::build_issue_list_args("invalid", Some("  "), None, 0);
        assert_eq!(
            min_args,
            vec![
                "issue",
                "list",
                "--limit",
                "1",
                "--state",
                "open",
                "--json",
                "number,title,state,stateReason,body,labels,url,author,assignees,updatedAt",
            ]
        );

        assert_eq!(
            GitHubIssuesAdapter::build_issue_counts_args(),
            vec![
                "issue",
                "list",
                "--limit",
                "500",
                "--state",
                "all",
                "--json",
                "number,state",
            ]
        );

        assert_eq!(
            GitHubIssuesAdapter::build_issue_view_args(77),
            vec![
                "issue",
                "view",
                "77",
                "--json",
                "number,title,body,state,stateReason,url,author,labels,assignees,milestone,projectItems,comments,createdAt,updatedAt",
            ]
        );
    }

    #[test]
    fn test_parse_issue_state_counts() {
        let raw = r#"[
            {"number": 14, "state": "OPEN"},
            {"number": 12, "state": "CLOSED"},
            {"number": 8, "state": "CLOSED"}
        ]"#;
        let counts = GitHubIssuesAdapter::parse_issue_state_counts(raw)
            .expect("should parse issue state counts");
        assert_eq!(counts, (1, 2));

        let invalid = GitHubIssuesAdapter::parse_issue_state_counts("{not-an-array}");
        assert!(invalid.is_err());
    }

    #[test]
    fn test_parse_issue_list_entries() {
        let list_sample = r#"[
            {
                "number": 15,
                "title": "Sync closed issues",
                "state": "CLOSED",
                "body": "Body text",
                "url": "https://github.com/ischca/chiasma/issues/15",
                "author": {"login": "alice"},
                "assignees": [{"login": "bob"}, {"login": "carol"}],
                "labels": [{"name": "bug", "color": "d73a4a"}, {"name": "ui", "color": "0e8a16"}],
                "updatedAt": "2026-11-30T10:00:00Z",
                "comments": [{"body": "one"}, {"body": "two"}]
            }
        ]"#;
        let entries =
            GitHubIssuesAdapter::parse_issue_list_entries(list_sample).expect("should parse list");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, 15);
        assert_eq!(entries[0].1, "CLOSED");
        let parsed = JsonValue::parse(&entries[0].2).expect("valid item json");
        assert_eq!(parsed.get("id").and_then(|v| v.as_str()), Some("gh-issue-15"));
        assert_eq!(parsed.get("code").and_then(|v| v.as_str()), Some("#15"));
        assert_eq!(parsed.get("kind").and_then(|v| v.as_str()), Some("issue"));
        assert_eq!(parsed.get("state").and_then(|v| v.as_str()), Some("CLOSED"));
        assert_eq!(parsed.get("author").and_then(|v| v.as_str()), Some("alice"));
        assert_eq!(parsed.get("commentsCount").and_then(|v| v.as_u64()), Some(2));
        assert_eq!(
            parsed.get("updatedAt").and_then(|v| v.as_str()),
            Some("2026-11-30T10:00:00Z")
        );
    }

    #[test]
    fn test_parse_issue_list_labels_and_assignees() {
        let list_sample = r#"[{
            "number": 15,
            "assignees": [{"login": "bob"}, {"login": "carol"}],
            "labels": [{"name": "bug", "color": "d73a4a"}, {"name": "ui", "color": "0e8a16"}]
        }]"#;
        let entries =
            GitHubIssuesAdapter::parse_issue_list_entries(list_sample).expect("should parse list");
        let parsed = JsonValue::parse(&entries[0].2).expect("valid item json");
        let labels = parsed.get("labels").and_then(|v| v.as_array()).expect("labels");
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].as_str(), Some("bug"));
        let label_details = parsed
            .get("labelDetails")
            .and_then(|v| v.as_array())
            .expect("labelDetails");
        assert_eq!(
            label_details[0].get("color").and_then(|v| v.as_str()),
            Some("d73a4a")
        );
        let assignees = parsed
            .get("assignees")
            .and_then(|v| v.as_array())
            .expect("assignees");
        assert_eq!(assignees.len(), 2);
        assert_eq!(assignees[1].as_str(), Some("carol"));
    }

    #[test]
    fn test_build_pr_list_and_view_by_number_args() {
        let list_args = GitHubIssuesAdapter::build_pr_list_query_args(
            "MERGED",
            Some(" issue "),
            Some(" feat "),
            Some(" alice "),
            250,
        );
        assert_eq!(
            list_args,
            vec![
                "pr",
                "list",
                "--limit",
                "100",
                "--state",
                "merged",
                "--search",
                "issue",
                "--label",
                "feat",
                "--author",
                "alice",
                "--json",
                "number,title,state,headRefName,baseRefName,author,assignees,labels,isDraft,isCrossRepository,reviewDecision,updatedAt,url,additions,deletions,closingIssuesReferences",
            ]
        );
        assert_eq!(
            GitHubIssuesAdapter::build_pr_view_by_number_args(15),
            vec![
                "pr",
                "view",
                "15",
                "--json",
                "number,title,body,state,url,headRefName,baseRefName,author,assignees,labels,isDraft,isCrossRepository,reviewDecision,reviewRequests,milestone,projectItems,mergeable,statusCheckRollup,comments,reviews,files,commits,closingIssuesReferences,createdAt,updatedAt,mergedAt",
            ]
        );
        assert_eq!(
            GitHubIssuesAdapter::build_pr_diff_args(15),
            vec!["pr", "diff", "15"]
        );
    }

    #[test]
    fn test_parse_pr_list_items_and_prs_by_branch() {
        let sample = r#"[
            {
                "number": 15,
                "title": "feat(github): Issue viewer",
                "state": "MERGED",
                "headRefName": "feat/issue-15",
                "baseRefName": "main",
                "author": {"login": "Ischca"},
                "labels": [{"name": "enhancement", "color": "a2eeef"}],
                "isDraft": false,
                "reviewDecision": "APPROVED",
                "updatedAt": "2026-12-01T12:00:00Z",
                "url": "https://github.com/Ischca/chiasma/pull/15",
                "additions": 200,
                "deletions": 20,
                "closingIssuesReferences": [{"number": 12}]
            }
        ]"#;
        let items = GitHubIssuesAdapter::parse_pr_list_items_json(sample).expect("parse pr list");
        assert_eq!(items.len(), 1);
        let parsed = JsonValue::parse(&items[0]).expect("valid json");
        assert_eq!(parsed.get("number").and_then(JsonValue::as_u64), Some(15));
        assert_eq!(parsed.get("state").and_then(JsonValue::as_str), Some("MERGED"));
        assert_eq!(parsed.get("author").and_then(JsonValue::as_str), Some("Ischca"));
        let closing = parsed
            .get("closingIssues")
            .and_then(JsonValue::as_array)
            .expect("closingIssues");
        assert_eq!(closing[0].as_u64(), Some(12));

        let by_branch = GitHubIssuesAdapter::parse_prs_by_branch_map(sample).expect("by branch");
        assert_eq!(by_branch.len(), 1);
        assert_eq!(by_branch[0].0, "feat/issue-15");
        assert_eq!(by_branch[0].1.get("number").and_then(JsonValue::as_u64), Some(15));
    }

    #[test]
    fn test_prs_by_branch_skips_cross_repository_prs() {
        let sample = r#"[
            {"number": 1, "headRefName": "feat/a", "state": "OPEN", "isCrossRepository": true},
            {"number": 2, "headRefName": "feat/a", "state": "OPEN", "isCrossRepository": false}
        ]"#;
        let by_branch = GitHubIssuesAdapter::parse_prs_by_branch_map(sample).expect("by branch");
        assert_eq!(by_branch.len(), 1);
        assert_eq!(by_branch[0].1.get("number").and_then(JsonValue::as_u64), Some(2));
    }

    #[test]
    fn test_prs_by_number_map_keeps_only_requested_numbers_and_fork_prs() {
        let sample = r#"[
            {"number": 1, "headRefName": "feat/a", "state": "MERGED", "title": "a", "url": "u1", "isCrossRepository": true},
            {"number": 2, "headRefName": "feat/b", "state": "OPEN"},
            {"number": 3, "headRefName": "feat/c", "state": "CLOSED"}
        ]"#;
        let by_number =
            GitHubIssuesAdapter::parse_prs_by_number_map(sample, &[1, 3, 99]).expect("by number");
        let numbers: Vec<u64> = by_number.iter().map(|(n, _)| *n).collect();
        assert_eq!(numbers, vec![1, 3]);
        assert_eq!(by_number[0].1.get("state").and_then(JsonValue::as_str), Some("MERGED"));
        assert_eq!(by_number[0].1.get("url").and_then(JsonValue::as_str), Some("u1"));
        assert!(GitHubIssuesAdapter::parse_prs_by_number_map("{}", &[1]).is_err());
    }

    #[test]
    fn test_should_replace_pr_branch_entry_prefers_open_then_latest() {
        let merged_new = JsonValue::parse(r#"{"number":25,"state":"MERGED"}"#).expect("json");
        let open_old = JsonValue::parse(r#"{"number":12,"state":"OPEN"}"#).expect("json");
        let open_new = JsonValue::parse(r#"{"number":30,"state":"OPEN"}"#).expect("json");
        let closed_old = JsonValue::parse(r#"{"number":10,"state":"CLOSED"}"#).expect("json");

        assert!(GitHubIssuesAdapter::should_replace_pr_branch_entry(&merged_new, &open_old));
        assert!(!GitHubIssuesAdapter::should_replace_pr_branch_entry(&open_old, &merged_new));
        assert!(GitHubIssuesAdapter::should_replace_pr_branch_entry(&open_old, &open_new));
        assert!(!GitHubIssuesAdapter::should_replace_pr_branch_entry(&open_new, &open_old));
        assert!(GitHubIssuesAdapter::should_replace_pr_branch_entry(&closed_old, &merged_new));
        assert!(!GitHubIssuesAdapter::should_replace_pr_branch_entry(&merged_new, &closed_old));
    }

    #[test]
    fn test_parse_pr_full_detail_and_extract_url_number() {
        let detail_sample = r#"{
            "number": 15,
            "title": "feat(github): Issue viewer",
            "body": "PR description",
            "state": "MERGED",
            "url": "https://github.com/Ischca/chiasma/pull/15",
            "headRefName": "feat/issue-15",
            "baseRefName": "main",
            "author": {"login": "Ischca"},
            "assignees": [{"login": "bob"}, {"login": "carol"}],
            "labels": [{"name": "ui", "color": "0e8a16"}],
            "isDraft": false,
            "reviewDecision": "APPROVED",
            "mergeable": "MERGEABLE",
            "createdAt": "2026-12-01T10:00:00Z",
            "updatedAt": "2026-12-01T12:00:00Z",
            "mergedAt": "2026-12-01T12:06:33Z",
            "closingIssuesReferences": [{"number": 12}],
            "statusCheckRollup": [{"name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS", "detailsUrl": "https://ci/1"}],
            "comments": [{"id": "c1", "author": {"login": "alice"}, "body": "Nice", "createdAt": "2026-12-01T11:00:00Z"}],
            "reviews": [{"author": {"login": "bob"}, "body": "LGTM", "state": "APPROVED", "submittedAt": "2026-12-01T11:30:00Z"}],
            "files": [{"path": "src/App.tsx", "additions": 10, "deletions": 2}],
            "commits": [{"oid": "abcdef1234567890", "messageHeadline": "feat: add tabs", "authors": [{"login": "Ischca"}], "committedDate": "2026-12-01T11:45:00Z"}]
        }"#;
        let out = GitHubIssuesAdapter::parse_pr_full_detail_json(detail_sample).expect("parse detail");
        let v = JsonValue::parse(&out).expect("valid detail json");
        assert_eq!(v.get("mergedAt").and_then(JsonValue::as_str), Some("2026-12-01T12:06:33Z"));
        let assignees = v.get("assignees").and_then(JsonValue::as_array).expect("assignees");
        assert_eq!(assignees.len(), 2);
        assert_eq!(assignees[0].as_str(), Some("bob"));
        assert_eq!(assignees[1].as_str(), Some("carol"));
        let commits = v.get("commits").and_then(JsonValue::as_array).expect("commits");
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].get("oid").and_then(JsonValue::as_str), Some("abcdef1234567890"));
        assert_eq!(commits[0].get("messageHeadline").and_then(JsonValue::as_str), Some("feat: add tabs"));
        assert_eq!(commits[0].get("author").and_then(JsonValue::as_str), Some("Ischca"));
        let files = v.get("files").and_then(JsonValue::as_array).expect("files");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].get("path").and_then(JsonValue::as_str), Some("src/App.tsx"));
        let reviews = v.get("reviews").and_then(JsonValue::as_array).expect("reviews");
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].get("state").and_then(JsonValue::as_str), Some("APPROVED"));
    }

    #[test]
    fn test_extract_pr_url_and_number() {
        assert_eq!(
            GitHubIssuesAdapter::extract_pr_url_and_number(
                "Creating pull request...\nhttps://github.com/Ischca/chiasma/pull/15\n"
            ),
            ("https://github.com/Ischca/chiasma/pull/15".to_string(), Some(15))
        );
        assert_eq!(
            GitHubIssuesAdapter::extract_pr_url_and_number("https://github.com/Ischca/chiasma/pull/99/"),
            ("https://github.com/Ischca/chiasma/pull/99".to_string(), Some(99))
        );
        assert_eq!(
            GitHubIssuesAdapter::extract_pr_url_and_number("invalid"),
            ("invalid".to_string(), None)
        );
    }

    #[test]
    fn test_parse_issue_detail_json() {

        let detail_sample = r#"{
            "number": 15,
            "title": "Sync closed issues",
            "body": "Detailed description",
            "state": "CLOSED",
            "stateReason": "COMPLETED",
            "url": "https://github.com/ischca/chiasma/issues/15",
            "author": {"login": "alice"},
            "assignees": [{"login": "bob"}],
            "labels": [{"name": "bug", "color": "d73a4a"}],
            "createdAt": "2026-11-29T08:00:00Z",
            "updatedAt": "2026-11-30T10:00:00Z",
            "comments": [
                {"id": "IC_1", "author": {"login": "bob"}, "body": "Fixed in PR", "createdAt": "2026-11-30T09:00:00Z"}
            ]
        }"#;
        let detail_str =
            GitHubIssuesAdapter::parse_issue_detail_json(detail_sample).expect("should parse detail");
        let detail = JsonValue::parse(&detail_str).expect("valid detail json");
        assert_eq!(detail.get("number").and_then(|v| v.as_u64()), Some(15));
        assert_eq!(
            detail.get("stateReason").and_then(|v| v.as_str()),
            Some("COMPLETED")
        );
        assert_eq!(
            detail.get("createdAt").and_then(|v| v.as_str()),
            Some("2026-11-29T08:00:00Z")
        );
        let detail_comments = detail
            .get("comments")
            .and_then(|v| v.as_array())
            .expect("comments");
        assert_eq!(detail_comments.len(), 1);
        assert_eq!(
            detail_comments[0].get("author").and_then(|v| v.as_str()),
            Some("bob")
        );
        assert_eq!(
            detail_comments[0].get("body").and_then(|v| v.as_str()),
            Some("Fixed in PR")
        );

        let view_summary = GitHubIssuesAdapter::parse_issue_summary_from_view(detail_sample)
            .expect("should parse view summary");
        assert_eq!(view_summary.0, 15);
        assert_eq!(view_summary.1, "CLOSED");

        assert!(GitHubIssuesAdapter::parse_issue_detail_json("{}").is_err());
    }

    #[test]
    fn test_extract_signed_image_url_map_from_gh_api() {
        assert_eq!(
            GitHubIssuesAdapter::extract_owner_repo_from_url(
                "https://github.com/Ischca/chiasma/pull/17"
            ),
            Some("Ischca/chiasma".to_string())
        );
        let orig = "https://github.com/user-attachments/assets/11111111-2222-3333-4444-555555555555";
        let signed = "https://private-user-images.githubusercontent.com/9/11111111-2222-3333-4444-555555555555.png?jwt=abc&x=1";
        let issue_api = format!(
            r#"{{"body":"![before]({orig})","body_html":"<p><img src=\"https://private-user-images.githubusercontent.com/9/11111111-2222-3333-4444-555555555555.png?jwt=abc&amp;x=1\" alt=\"before\"></p>"}}"#
        );
        let c_orig = "https://github.com/user-attachments/assets/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let c_signed = "https://private-user-images.githubusercontent.com/9/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.mp4?jwt=xyz";
        let comments_api = format!(
            r#"[{{"body":"{c_orig}","body_html":"<video src=\"{c_signed}\"></video>"}}]"#
        );
        let map_val = GitHubIssuesAdapter::parse_signed_image_url_map_from_gh_api(
            Some(&issue_api),
            Some(&comments_api),
        );
        assert_eq!(map_val.get(orig).and_then(JsonValue::as_str), Some(signed));
        assert_eq!(map_val.get(c_orig).and_then(JsonValue::as_str), Some(c_signed));
    }
}
