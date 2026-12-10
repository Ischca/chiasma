use crate::json::{JsonObjectBuilder, JsonValue};

const MAX_TITLE_CHARS: usize = 512;
const MAX_BODY_CHARS: usize = 65_536;
const MAX_NAME_LEN: usize = 128;
const MAX_LIST_ITEMS: usize = 50;

/// Validated edit payload shared between `gh issue edit` and `gh pr edit`.
#[derive(Debug, Clone, Default)]
pub struct GitHubEditSpec {
    pub title: Option<String>,
    pub body: Option<String>,
    pub add_assignees: Vec<String>,
    pub remove_assignees: Vec<String>,
    pub add_labels: Vec<String>,
    pub remove_labels: Vec<String>,
    pub add_reviewers: Vec<String>,
    pub remove_reviewers: Vec<String>,
    pub milestone: Option<String>,
    pub clear_milestone: bool,
}

/// Validates a positive GitHub Issue or PR number.
pub fn validate_positive_number(num: Option<u64>, label: &str) -> Result<u64, String> {
    num.filter(|&n| n > 0)
        .ok_or_else(|| format!("有効な{label}番号を指定してください"))
}

/// Validates a non-empty bounded string without NUL bytes.
pub fn validate_bounded_text(
    raw: Option<&str>,
    field: &str,
    max_chars: usize,
) -> Result<String, String> {
    let val = raw.unwrap_or("").trim();
    if val.is_empty() {
        return Err(format!("{field} を入力してください"));
    }
    if val.contains('\0') {
        return Err(format!("{field} に不正な制御文字が含まれています"));
    }
    if val.chars().count() > max_chars {
        return Err(format!("{field} は {max_chars} 文字以内で指定してください"));
    }
    Ok(val.to_string())
}

/// Validates a single-line identifier (label, assignee, reviewer, milestone, or branch).
pub fn validate_single_line_name(raw: &str, field: &str) -> Result<String, String> {
    let val = raw.trim();
    if val.is_empty() || val.chars().count() > MAX_NAME_LEN {
        return Err(format!("{field} の値が不正です"));
    }
    if val.chars().any(|c| c.is_control()) {
        return Err(format!("{field} に制御文字は使用できません"));
    }
    Ok(val.to_string())
}

/// Validates a remote branch ref name before sending `DELETE /git/refs/heads/{branch}`.
pub fn validate_remote_branch_name(raw: &str) -> Result<String, String> {
    let val = validate_single_line_name(raw, "ブランチ名")?;
    if val == "main" || val == "master" || val.contains("..") || val.chars().any(char::is_whitespace)
    {
        return Err("削除対象として許可されていないブランチ名です".to_string());
    }
    Ok(val)
}

/// Parses and validates a JSON string array field (e.g. `addLabels`, `addAssignees`).
pub fn parse_validated_name_list(
    parsed: &JsonValue,
    key: &str,
    field: &str,
) -> Result<Vec<String>, String> {
    let Some(val) = parsed.get(key) else {
        return Ok(Vec::new());
    };
    let arr = val
        .as_array()
        .ok_or_else(|| format!("{field} は配列で指定してください"))?;
    if arr.len() > MAX_LIST_ITEMS {
        return Err(format!("{field} は最大 {MAX_LIST_ITEMS} 件までです"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| format!("{field} の要素は文字列で指定してください"))?;
        out.push(validate_single_line_name(s, field)?);
    }
    Ok(out)
}

/// Parses and validates a `GitHubEditSpec` from a JSON request body.
pub fn parse_edit_spec_from_json(parsed: &JsonValue) -> Result<GitHubEditSpec, String> {
    let title = match parsed.get("title").and_then(JsonValue::as_str) {
        Some(t) => Some(validate_bounded_text(Some(t), "タイトル", MAX_TITLE_CHARS)?),
        None => None,
    };
    let body = match parsed.get("body").and_then(JsonValue::as_str) {
        Some(b) => {
            if b.contains('\0') || b.chars().count() > MAX_BODY_CHARS {
                return Err("本文が長すぎるか不正な文字を含んでいます".to_string());
            }
            Some(b.to_string())
        }
        None => None,
    };
    let milestone = match parsed.get("milestone").and_then(JsonValue::as_str) {
        Some(m) if !m.trim().is_empty() => Some(validate_single_line_name(m, "マイルストーン")?),
        _ => None,
    };
    let clear_milestone = parsed
        .get("clearMilestone")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);

    Ok(GitHubEditSpec {
        title,
        body,
        add_assignees: parse_validated_name_list(parsed, "addAssignees", "担当者")?,
        remove_assignees: parse_validated_name_list(parsed, "removeAssignees", "担当者")?,
        add_labels: parse_validated_name_list(parsed, "addLabels", "ラベル")?,
        remove_labels: parse_validated_name_list(parsed, "removeLabels", "ラベル")?,
        add_reviewers: parse_validated_name_list(parsed, "addReviewers", "レビュアー")?,
        remove_reviewers: parse_validated_name_list(parsed, "removeReviewers", "レビュアー")?,
        milestone,
        clear_milestone,
    })
}

/// Builds `gh label list` arguments for repository label candidates.
pub fn build_label_list_args() -> Vec<String> {
    vec![
        "label".into(),
        "list".into(),
        "--json".into(),
        "name,color,description".into(),
        "--limit".into(),
        "200".into(),
    ]
}

/// Builds `gh api` arguments for open milestones.
pub fn build_milestones_api_args() -> Vec<String> {
    vec![
        "api".into(),
        "repos/{owner}/{repo}/milestones?state=open&per_page=100".into(),
    ]
}

/// Builds `gh api` arguments for assignable users.
pub fn build_assignees_api_args() -> Vec<String> {
    vec![
        "api".into(),
        "repos/{owner}/{repo}/assignees".into(),
        "--paginate".into(),
    ]
}

/// Builds `gh api` arguments for the authenticated GitHub user.
pub fn build_current_user_api_args() -> Vec<String> {
    vec!["api".into(), "user".into()]
}

/// Builds `gh project list` arguments for an owner login.
pub fn build_project_list_args(owner: &str) -> Result<Vec<String>, String> {
    let valid_owner = validate_single_line_name(owner, "オーナー名")?;
    Ok(vec![
        "project".into(),
        "list".into(),
        "--owner".into(),
        valid_owner,
        "--format".into(),
        "json".into(),
    ])
}

/// Parses `gh api user` output into the user's `login`.
pub fn parse_user_login_json(raw: &str) -> Option<String> {
    JsonValue::parse(raw)
        .ok()
        .and_then(|v| v.get("login").and_then(JsonValue::as_str).map(str::to_string))
        .filter(|s| !s.is_empty())
}

/// Parses `gh label list --json name,color,description` output.
pub fn parse_labels_json(raw: &str) -> Vec<JsonValue> {
    let Ok(JsonValue::Array(items)) = JsonValue::parse(raw) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(JsonValue::as_str)?;
            let color = item.get("color").and_then(JsonValue::as_str).unwrap_or("");
            let desc = item
                .get("description")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            Some(
                JsonObjectBuilder::new()
                    .str("name", name)
                    .str("color", color)
                    .str("description", desc)
                    .build(),
            )
        })
        .collect()
}

/// Parses `gh api repos/{owner}/{repo}/milestones` output.
pub fn parse_milestones_json(raw: &str) -> Vec<JsonValue> {
    let Ok(JsonValue::Array(items)) = JsonValue::parse(raw) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let number = item.get("number").and_then(JsonValue::as_u64)?;
            let title = item.get("title").and_then(JsonValue::as_str)?;
            let state = item.get("state").and_then(JsonValue::as_str).unwrap_or("open");
            Some(
                JsonObjectBuilder::new()
                    .num_u64("number", number)
                    .str("title", title)
                    .str("state", state)
                    .build(),
            )
        })
        .collect()
}

/// Parses `gh api repos/{owner}/{repo}/assignees` output into login strings.
pub fn parse_assignees_json(raw: &str) -> Vec<JsonValue> {
    let Ok(JsonValue::Array(items)) = JsonValue::parse(raw) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| item.get("login").and_then(JsonValue::as_str))
        .filter(|s| !s.is_empty())
        .map(|s| JsonValue::Str(s.to_string()))
        .collect()
}

/// Parses `gh project list --format json` output.
pub fn parse_projects_json(raw: &str) -> Vec<JsonValue> {
    let Ok(root) = JsonValue::parse(raw) else {
        return Vec::new();
    };
    let Some(items) = root.get("projects").and_then(JsonValue::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|p| {
            let number = p.get("number").and_then(JsonValue::as_u64)?;
            let title = p.get("title").and_then(JsonValue::as_str)?;
            let closed = p.get("closed").and_then(JsonValue::as_bool).unwrap_or(false);
            if closed {
                return None;
            }
            let id = p.get("id").and_then(JsonValue::as_str).unwrap_or("");
            Some(
                JsonObjectBuilder::new()
                    .num_u64("number", number)
                    .str("title", title)
                    .str("id", id)
                    .build(),
            )
        })
        .collect()
}

/// Builds `gh issue close` or `gh issue reopen` arguments.
pub fn build_issue_state_args(
    number: u64,
    action: &str,
    reason: Option<&str>,
) -> Result<Vec<String>, String> {
    match action.trim() {
        "reopen" => Ok(vec!["issue".into(), "reopen".into(), number.to_string()]),
        "close" => {
            let mut args = vec!["issue".into(), "close".into(), number.to_string()];
            if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
                let normalized = match r {
                    "completed" => "completed",
                    "not_planned" => "not planned",
                    _ => return Err("close reason は completed または not_planned を指定してください".into()),
                };
                args.push("--reason".into());
                args.push(normalized.into());
            }
            Ok(args)
        }
        _ => Err("action は close または reopen を指定してください".into()),
    }
}

fn push_flag_values(args: &mut Vec<String>, flag: &str, values: &[String]) {
    for val in values {
        args.push(flag.into());
        args.push(val.clone());
    }
}

fn append_common_edit_flags(args: &mut Vec<String>, spec: &GitHubEditSpec) -> Option<String> {
    if let Some(ref title) = spec.title {
        args.push("--title".into());
        args.push(title.clone());
    }
    let stdin_body = spec.body.as_ref().map(|b| {
        args.push("--body-file".into());
        args.push("-".into());
        b.clone()
    });
    push_flag_values(args, "--add-assignee", &spec.add_assignees);
    push_flag_values(args, "--remove-assignee", &spec.remove_assignees);
    push_flag_values(args, "--add-label", &spec.add_labels);
    push_flag_values(args, "--remove-label", &spec.remove_labels);
    if spec.clear_milestone {
        args.push("--remove-milestone".into());
    } else if let Some(ref m) = spec.milestone {
        args.push("--milestone".into());
        args.push(m.clone());
    }
    stdin_body
}

/// Builds `gh issue edit <number>` arguments and optional stdin body.
pub fn build_issue_edit_args(
    number: u64,
    spec: &GitHubEditSpec,
) -> Result<(Vec<String>, Option<String>), String> {
    let mut args = vec!["issue".into(), "edit".into(), number.to_string()];
    let stdin_body = append_common_edit_flags(&mut args, spec);
    if args.len() <= 3 {
        return Err("更新する項目が指定されていません".into());
    }
    Ok((args, stdin_body))
}

/// Builds `gh pr edit <number>` arguments, guarding against self-reviewer requests.
pub fn build_pr_edit_args(
    number: u64,
    spec: &GitHubEditSpec,
    pr_author: Option<&str>,
) -> Result<(Vec<String>, Option<String>), String> {
    if let Some(author) = pr_author.map(str::trim).filter(|s| !s.is_empty()) {
        if spec
            .add_reviewers
            .iter()
            .any(|r| r.eq_ignore_ascii_case(author))
        {
            return Err("PRの作成者自身をレビュアーに指定することはできません".into());
        }
    }
    let mut args = vec!["pr".into(), "edit".into(), number.to_string()];
    let stdin_body = append_common_edit_flags(&mut args, spec);
    push_flag_values(&mut args, "--add-reviewer", &spec.add_reviewers);
    push_flag_values(&mut args, "--remove-reviewer", &spec.remove_reviewers);
    if args.len() <= 3 {
        return Err("更新する項目が指定されていません".into());
    }
    Ok((args, stdin_body))
}

/// Builds `gh issue comment <number> --body-file -` arguments.
pub fn build_issue_comment_args(number: u64, body: &str) -> Result<(Vec<String>, String), String> {
    let valid_body = validate_bounded_text(Some(body), "コメント本文", MAX_BODY_CHARS)?;
    Ok((
        vec![
            "issue".into(),
            "comment".into(),
            number.to_string(),
            "--body-file".into(),
            "-".into(),
        ],
        valid_body,
    ))
}

/// Builds `gh pr comment <number> --body-file -` arguments.
pub fn build_pr_comment_args(number: u64, body: &str) -> Result<(Vec<String>, String), String> {
    let valid_body = validate_bounded_text(Some(body), "コメント本文", MAX_BODY_CHARS)?;
    Ok((
        vec![
            "pr".into(),
            "comment".into(),
            number.to_string(),
            "--body-file".into(),
            "-".into(),
        ],
        valid_body,
    ))
}

/// Builds `gh pr close` or `gh pr reopen` arguments without touching local branches.
pub fn build_pr_state_args(number: u64, action: &str) -> Result<Vec<String>, String> {
    match action.trim() {
        "close" => Ok(vec!["pr".into(), "close".into(), number.to_string()]),
        "reopen" => Ok(vec!["pr".into(), "reopen".into(), number.to_string()]),
        _ => Err("action は close または reopen を指定してください".into()),
    }
}

/// Builds REST `gh api` arguments for merging a PR without modifying local branches.
///
/// When `expected_head_sha` is set, GitHub rejects the merge if the PR head moved since it was observed.
pub fn build_pr_merge_api_args(
    number: u64,
    method: &str,
    expected_head_sha: Option<&str>,
) -> Result<Vec<String>, String> {
    let normalized = match method.trim() {
        "squash" => "squash",
        "merge" => "merge",
        "rebase" => "rebase",
        _ => return Err("method は squash / merge / rebase のいずれかを指定してください".into()),
    };
    let mut args = vec![
        "api".into(),
        "-X".into(),
        "PUT".into(),
        format!("repos/{{owner}}/{{repo}}/pulls/{number}/merge"),
        "-f".into(),
        format!("merge_method={normalized}"),
    ];
    if let Some(sha) = expected_head_sha.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("-f".into());
        args.push(format!("sha={}", validate_git_sha(sha)?));
    }
    Ok(args)
}

/// Accepts only 7-64 hex characters so a SHA can never smuggle extra `gh api` arguments.
pub fn validate_git_sha(sha: &str) -> Result<&str, String> {
    if (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(sha)
    } else {
        Err("sha は 7〜64 桁の16進数で指定してください".into())
    }
}

/// Builds REST `gh api` arguments for deleting a remote branch ref only.
pub fn build_delete_remote_branch_api_args(branch: &str) -> Result<Vec<String>, String> {
    let valid = validate_remote_branch_name(branch)?;
    Ok(vec![
        "api".into(),
        "-X".into(),
        "DELETE".into(),
        format!("repos/{{owner}}/{{repo}}/git/refs/heads/{valid}"),
    ])
}

/// Builds `gh pr ready <number>` or `gh pr ready <number> --undo` arguments.
pub fn build_pr_ready_args(number: u64, draft: bool) -> Vec<String> {
    let mut args = vec!["pr".into(), "ready".into(), number.to_string()];
    if draft {
        args.push("--undo".into());
    }
    args
}

/// Builds `gh pr review` arguments with self-review guard.
pub fn build_pr_review_args(
    number: u64,
    event: &str,
    body: Option<&str>,
    viewer_login: Option<&str>,
    pr_author: Option<&str>,
) -> Result<(Vec<String>, Option<String>), String> {
    let ev = event.trim();
    let flag = match ev {
        "approve" => "--approve",
        "request_changes" => "--request-changes",
        "comment" => "--comment",
        _ => return Err("event は approve / request_changes / comment を指定してください".into()),
    };
    if matches!(ev, "approve" | "request_changes") {
        if let (Some(viewer), Some(author)) = (
            viewer_login.map(str::trim).filter(|s| !s.is_empty()),
            pr_author.map(str::trim).filter(|s| !s.is_empty()),
        ) {
            if viewer.eq_ignore_ascii_case(author) {
                return Err("自分のPRに対して承認または変更要求はできません".into());
            }
        }
    }
    let trimmed_body = body.map(str::trim).unwrap_or("");
    if matches!(ev, "request_changes" | "comment") && trimmed_body.is_empty() {
        return Err("レビュー本文を入力してください".into());
    }
    if trimmed_body.contains('\0') || trimmed_body.chars().count() > MAX_BODY_CHARS {
        return Err("レビュー本文が長すぎるか不正な文字を含んでいます".into());
    }
    let mut args = vec!["pr".into(), "review".into(), number.to_string(), flag.into()];
    let stdin_body = if trimmed_body.is_empty() {
        None
    } else {
        args.push("--body-file".into());
        args.push("-".into());
        Some(trimmed_body.to_string())
    };
    Ok((args, stdin_body))
}

/// Builds `gh project item-add` or `gh project item-delete` arguments.
pub fn build_project_item_args(
    action: &str,
    project_number: u64,
    owner: &str,
    url: Option<&str>,
    item_id: Option<&str>,
) -> Result<Vec<String>, String> {
    let valid_owner = validate_single_line_name(owner, "オーナー名")?;
    match action.trim() {
        "add" => {
            let valid_url = validate_bounded_text(url, "対象URL", 512)?;
            if !valid_url.starts_with("https://") && !valid_url.starts_with("http://") {
                return Err("有効な GitHub URL を指定してください".into());
            }
            Ok(vec![
                "project".into(),
                "item-add".into(),
                project_number.to_string(),
                "--owner".into(),
                valid_owner,
                "--url".into(),
                valid_url,
            ])
        }
        "remove" => {
            let valid_id = validate_single_line_name(item_id.unwrap_or(""), "Project項目ID")?;
            Ok(vec![
                "project".into(),
                "item-delete".into(),
                project_number.to_string(),
                "--owner".into(),
                valid_owner,
                "--id".into(),
                valid_id,
            ])
        }
        _ => Err("action は add または remove を指定してください".into()),
    }
}

/// Builds `gh pr view <number> --json headRefName,isCrossRepository` arguments.
pub fn build_pr_head_info_args(number: u64) -> Vec<String> {
    vec![
        "pr".into(),
        "view".into(),
        number.to_string(),
        "--json".into(),
        "headRefName,isCrossRepository".into(),
    ]
}

/// Pure decision on whether deleting the PR head branch on the base repo is safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchDeleteDecision {
    Delete { branch: String },
    SkipFork,
    SkipLookupFailed,
}

/// Outcome of attempting (or skipping) remote branch deletion after PR merge/close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchDeleteOutcome {
    Deleted,
    SkippedFork,
    AlreadyGone,
    Failed(String),
}

impl BranchDeleteOutcome {
    /// Wire status key for JSON responses (`deleted` | `skipped_fork` | `already_gone` | `failed`).
    #[must_use]
    pub fn status_key(&self) -> &'static str {
        match self {
            Self::Deleted => "deleted",
            Self::SkippedFork => "skipped_fork",
            Self::AlreadyGone => "already_gone",
            Self::Failed(_) => "failed",
        }
    }

    /// Optional error/skip detail message for JSON responses.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Failed(msg) => Some(msg.as_str()),
            _ => None,
        }
    }
}

/// Decides from `gh pr view --json headRefName,isCrossRepository` output whether to delete `refs/heads/{branch}` on the base repo.
/// Never falls back to any client-supplied branch name.
#[must_use]
pub fn decide_remote_branch_delete(head_json_result: Option<&str>) -> BranchDeleteDecision {
    let Some(raw) = head_json_result else {
        return BranchDeleteDecision::SkipLookupFailed;
    };
    let Ok(root) = JsonValue::parse(raw) else {
        return BranchDeleteDecision::SkipLookupFailed;
    };
    let Some(is_cross_repo) = root.get("isCrossRepository").and_then(JsonValue::as_bool) else {
        return BranchDeleteDecision::SkipLookupFailed;
    };
    if is_cross_repo {
        return BranchDeleteDecision::SkipFork;
    }
    let Some(branch) = root.get("headRefName").and_then(JsonValue::as_str) else {
        return BranchDeleteDecision::SkipLookupFailed;
    };
    match validate_remote_branch_name(branch) {
        Ok(valid) => BranchDeleteDecision::Delete { branch: valid },
        Err(_) => BranchDeleteDecision::SkipLookupFailed,
    }
}

/// Classifies the result of `DELETE repos/{owner}/{repo}/git/refs/heads/{branch}`.
#[must_use]
pub fn classify_branch_delete_result(delete_res: Result<(), String>) -> BranchDeleteOutcome {
    match delete_res {
        Ok(()) => BranchDeleteOutcome::Deleted,
        Err(msg) => {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("reference does not exist") || lower.contains("http 422") {
                BranchDeleteOutcome::AlreadyGone
            } else {
                BranchDeleteOutcome::Failed(msg)
            }
        }
    }
}

/// Classifies `gh` stderr into `(gh_available, user_facing_error)`, including project scope guidance.
pub fn classify_gh_action_error(stderr: &str, fallback: &str) -> (bool, String) {
    let trimmed = stderr.trim();
    let lower = trimmed.to_ascii_lowercase();
    let gh_unavailable = lower.contains("not logged")
        || lower.contains("authentication")
        || lower.contains("not a git")
        || lower.contains("no git remotes")
        || lower.contains("could not determine base repository");
    if lower.contains("read:project")
        || lower.contains("write:project")
        || lower.contains("project` scope")
        || lower.contains("insufficient scopes")
        || (lower.contains("project") && lower.contains("scope"))
    {
        return (
            true,
            "GitHub Projects の権限が不足しています。`gh auth refresh -s project` を実行してください。"
                .to_string(),
        );
    }
    let msg = if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    };
    (!gh_unavailable, msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_issue_state_edit_and_comment_arg_builders() {
        assert_eq!(
            build_issue_state_args(12, "close", Some("not_planned")).expect("close args"),
            vec!["issue", "close", "12", "--reason", "not planned"]
        );
        assert_eq!(
            build_issue_state_args(12, "reopen", None).expect("reopen args"),
            vec!["issue", "reopen", "12"]
        );
        assert!(build_issue_state_args(12, "invalid", None).is_err());

        let spec = GitHubEditSpec {
            title: Some("Updated".into()),
            body: Some("New body".into()),
            add_assignees: vec!["alice".into()],
            add_labels: vec!["bug".into()],
            clear_milestone: true,
            ..Default::default()
        };
        let (edit_args, stdin_body) = build_issue_edit_args(12, &spec).expect("edit args");
        assert_eq!(
            edit_args,
            vec![
                "issue",
                "edit",
                "12",
                "--title",
                "Updated",
                "--body-file",
                "-",
                "--add-assignee",
                "alice",
                "--add-label",
                "bug",
                "--remove-milestone",
            ]
        );
        assert_eq!(stdin_body.as_deref(), Some("New body"));
        assert!(build_issue_edit_args(12, &GitHubEditSpec::default()).is_err());

        let (comment_args, comment_body) =
            build_issue_comment_args(12, "Hello").expect("comment args");
        assert_eq!(
            comment_args,
            vec!["issue", "comment", "12", "--body-file", "-"]
        );
        assert_eq!(comment_body, "Hello");
        assert!(build_issue_comment_args(12, "   ").is_err());
    }

    #[test]
    fn test_pr_merge_ready_review_and_self_review_guards() {
        assert_eq!(
            build_pr_merge_api_args(30, "squash", None).expect("merge args"),
            vec![
                "api",
                "-X",
                "PUT",
                "repos/{owner}/{repo}/pulls/30/merge",
                "-f",
                "merge_method=squash",
            ]
        );
        assert!(build_pr_merge_api_args(30, "fast-forward", None).is_err());
        assert_eq!(
            build_pr_merge_api_args(30, "merge", Some("abc1234")).expect("sha args")[4..],
            ["-f", "merge_method=merge", "-f", "sha=abc1234"]
        );
        assert_eq!(
            build_pr_merge_api_args(30, "merge", Some("  ")).expect("blank sha").len(),
            6
        );
        assert!(build_pr_merge_api_args(30, "merge", Some("zz; -f x=y")).is_err());
        assert_eq!(
            build_delete_remote_branch_api_args("feat/test").expect("delete ref"),
            vec![
                "api",
                "-X",
                "DELETE",
                "repos/{owner}/{repo}/git/refs/heads/feat/test",
            ]
        );
        assert!(build_delete_remote_branch_api_args("main").is_err());

        assert_eq!(
            build_pr_ready_args(30, false),
            vec!["pr", "ready", "30"]
        );
        assert_eq!(
            build_pr_ready_args(30, true),
            vec!["pr", "ready", "30", "--undo"]
        );

        // Self-review guard for approve and request_changes
        assert!(
            build_pr_review_args(30, "approve", None, Some("Ischca"), Some("ischca")).is_err()
        );
        assert!(
            build_pr_review_args(30, "request_changes", Some("fix"), Some("Ischca"), Some("Ischca"))
                .is_err()
        );
        // Self comment review is allowed when body is non-empty
        let (rev_args, rev_body) =
            build_pr_review_args(30, "comment", Some("Note"), Some("Ischca"), Some("Ischca"))
                .expect("self comment allowed");
        assert_eq!(
            rev_args,
            vec!["pr", "review", "30", "--comment", "--body-file", "-"]
        );
        assert_eq!(rev_body.as_deref(), Some("Note"));

        // Self-reviewer request guard in pr edit
        let pr_spec = GitHubEditSpec {
            add_reviewers: vec!["Ischca".into()],
            ..Default::default()
        };
        assert!(build_pr_edit_args(30, &pr_spec, Some("ischca")).is_err());
    }

    #[test]
    fn test_metadata_parsers_project_args_and_scope_errors() {
        assert_eq!(
            parse_user_login_json(r#"{"login":"Ischca"}"#).as_deref(),
            Some("Ischca")
        );
        let labels = parse_labels_json(r#"[{"name":"bug","color":"d73a4a","description":"Bug"}]"#);
        assert_eq!(labels.len(), 1);
        let milestones =
            parse_milestones_json(r#"[{"number":1,"title":"v1.0","state":"open"}]"#);
        assert_eq!(milestones.len(), 1);
        let projects = parse_projects_json(
            r#"{"projects":[{"number":2,"title":"Roadmap","id":"PVT_1","closed":false},{"number":3,"title":"Old","id":"PVT_2","closed":true}]}"#,
        );
        assert_eq!(projects.len(), 1);
        assert_eq!(
            build_project_item_args(
                "add",
                2,
                "Ischca",
                Some("https://github.com/Ischca/chiasma/issues/1"),
                None
            )
            .expect("project add"),
            vec![
                "project",
                "item-add",
                "2",
                "--owner",
                "Ischca",
                "--url",
                "https://github.com/Ischca/chiasma/issues/1",
            ]
        );
        let (avail, msg) = classify_gh_action_error(
            "error: your authentication token is missing required scopes [read:project]",
            "fallback",
        );
        assert!(avail);
        assert!(msg.contains("gh auth refresh -s project"));
    }

    #[test]
    fn test_fork_safe_branch_delete_decision_and_outcome() {
        assert_eq!(
            build_pr_head_info_args(32),
            vec!["pr", "view", "32", "--json", "headRefName,isCrossRepository"]
        );
        // Same-repo PR -> Delete with validated headRefName
        assert_eq!(
            decide_remote_branch_delete(Some(
                r#"{"headRefName":"feat/github-issue-pr-actions","isCrossRepository":false}"#
            )),
            BranchDeleteDecision::Delete {
                branch: "feat/github-issue-pr-actions".to_string()
            }
        );
        // Fork PR -> SkipFork even if branch name matches a local/base branch
        assert_eq!(
            decide_remote_branch_delete(Some(
                r#"{"headRefName":"feat/same-name","isCrossRepository":true}"#
            )),
            BranchDeleteDecision::SkipFork
        );
        // Lookup failure / malformed JSON / missing fields -> SkipLookupFailed
        assert_eq!(
            decide_remote_branch_delete(None),
            BranchDeleteDecision::SkipLookupFailed
        );
        assert_eq!(
            decide_remote_branch_delete(Some("{bad json")),
            BranchDeleteDecision::SkipLookupFailed
        );
        assert_eq!(
            decide_remote_branch_delete(Some(r#"{"headRefName":"main","isCrossRepository":false}"#)),
            BranchDeleteDecision::SkipLookupFailed
        );

        // Outcome classification
        assert_eq!(
            classify_branch_delete_result(Ok(())),
            BranchDeleteOutcome::Deleted
        );
        assert_eq!(
            classify_branch_delete_result(Err(
                "gh: Reference does not exist (HTTP 422)".to_string()
            )),
            BranchDeleteOutcome::AlreadyGone
        );
        assert_eq!(
            classify_branch_delete_result(Err("HTTP 403 forbidden".to_string())),
            BranchDeleteOutcome::Failed("HTTP 403 forbidden".to_string())
        );
    }
}
