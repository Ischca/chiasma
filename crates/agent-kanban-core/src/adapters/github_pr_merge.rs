//! Pure decisions for the PR merge bridge route.
//!
//! `gh api` hides the HTTP status and only prints `unexpected end of JSON input` when GitHub answers
//! an error status with an empty JSON body, even though the merge may already have landed. The route
//! therefore re-reads the PR state on any failure and only reports an error when the PR is still
//! unmerged, translating gh's stderr into a sentence with the cause and the next step.

use crate::json::JsonValue;

/// How the bridge learned that the PR was merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeConfirmation {
    /// The merge API itself answered `merged: true`.
    Api,
    /// The merge API failed or answered ambiguously, but the PR state is now MERGED.
    StateCheck,
}

impl MergeConfirmation {
    /// Wire key for `confirmedBy` in the merge response.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::StateCheck => "state_check",
        }
    }
}

/// Successful merge regardless of which path confirmed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeSuccess {
    pub merge_commit_sha: Option<String>,
    pub confirmed_by: MergeConfirmation,
}

/// A failed gh action, split into a human sentence and the raw gh output for the collapsed detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhActionFailure {
    pub gh_available: bool,
    pub message: String,
    pub detail: Option<String>,
}

/// Builds `gh pr view <number> --json state,mergeCommit` arguments for confirming a merge.
#[must_use]
pub fn build_pr_merge_state_args(number: u64) -> Vec<String> {
    vec![
        "pr".into(),
        "view".into(),
        number.to_string(),
        "--json".into(),
        "state,mergeCommit".into(),
    ]
}

/// Builds `gh api repos/{owner}/{repo}/git/ref/heads/<branch>` arguments for checking a remote branch.
#[must_use]
pub fn build_remote_branch_ref_api_args(valid_branch: &str) -> Vec<String> {
    vec![
        "api".into(),
        format!("repos/{{owner}}/{{repo}}/git/ref/heads/{valid_branch}"),
    ]
}

fn non_empty_sha(value: Option<&JsonValue>) -> Option<String> {
    value
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Reads `PUT pulls/{n}/merge` stdout; confirmed only when it says `merged: true`.
fn parse_merge_api_success(stdout: &str) -> Option<MergeSuccess> {
    let root = JsonValue::parse(stdout.trim()).ok()?;
    if root.get("merged").and_then(JsonValue::as_bool) != Some(true) {
        return None;
    }
    Some(MergeSuccess {
        merge_commit_sha: non_empty_sha(root.get("sha")),
        confirmed_by: MergeConfirmation::Api,
    })
}

/// Reads `gh pr view --json state,mergeCommit` output; confirmed only when the state is MERGED.
fn parse_merged_state(raw: &str) -> Option<MergeSuccess> {
    let root = JsonValue::parse(raw.trim()).ok()?;
    let state = root.get("state").and_then(JsonValue::as_str)?;
    if !state.eq_ignore_ascii_case("MERGED") {
        return None;
    }
    Some(MergeSuccess {
        merge_commit_sha: non_empty_sha(root.get("mergeCommit").and_then(|c| c.get("oid"))),
        confirmed_by: MergeConfirmation::StateCheck,
    })
}

/// Decides the merge outcome from the merge API result and, only when needed, a PR state re-read.
///
/// `api` is `Ok(stdout)` on exit 0 and `Err(raw failure text)` otherwise. `fetch_state` runs only
/// when the API did not clearly confirm the merge, so a lost or empty response never reports a
/// failure for a PR that GitHub actually merged.
///
/// # Errors
/// Returns a [`GhActionFailure`] with a human message and the raw gh output when neither the API
/// reply nor the PR state confirms the merge.
pub fn resolve_merge_result(
    api: Result<&str, &str>,
    fetch_state: impl FnOnce() -> Option<String>,
) -> Result<MergeSuccess, GhActionFailure> {
    if let Some(success) = api.ok().and_then(parse_merge_api_success) {
        return Ok(success);
    }
    if let Some(success) = fetch_state().as_deref().and_then(parse_merged_state) {
        return Ok(success);
    }
    Err(match api {
        Ok(stdout) => GhActionFailure {
            gh_available: true,
            message: "GitHub からマージ完了の応答を受け取れず、PR もまだマージされていません。PR を再読み込みして状態を確認し、もう一度マージしてください。".into(),
            detail: non_empty(stdout),
        },
        Err(raw) => describe_merge_failure(raw),
    })
}

fn non_empty(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Ordered `(needles, gh_available, message)` rules; the first rule with any matching needle wins.
/// Timeouts, empty responses and 5xx do not tell whether the merge landed, so they ask for a reload.
const MERGE_FAILURE_RULES: &[(&[&str], bool, &str)] = &[
    (
        &["タイムアウト", "timed out", "timeout"],
        true,
        "GitHub の応答が時間内に返りませんでした。PR を再読み込みして状態を確認し、まだマージされていなければもう一度マージしてください。",
    ),
    (
        &["コマンドの起動に失敗しました", "gh cli unavailable"],
        false,
        "gh CLI を起動できませんでした。gh がインストールされ、PATH から実行できるかを確認してください。",
    ),
    (
        &["not logged", "authentication", "gh auth login", "http 401", "bad credentials"],
        false,
        "gh CLI が GitHub にログインしていません。ターミナルで `gh auth login` を実行してから、もう一度マージしてください。",
    ),
    (
        &["unexpected end of json input", "unexpected eof", "invalid character"],
        true,
        "GitHub から空の応答が返り、マージの結果を確認できませんでした。PR を再読み込みして状態を確認し、まだマージされていなければもう一度マージしてください。",
    ),
    (
        &["head branch was modified", "http 409"],
        true,
        "マージの直前に PR のブランチが更新されました。PR を再読み込みし、最新の変更を確認してからもう一度マージしてください。",
    ),
    (
        &["base branch was modified"],
        true,
        "マージの直前にベースブランチが更新されました。少し待ってから、もう一度マージしてください。",
    ),
    (
        &["merge method", "merge commits are not allowed", "squash merges are not allowed", "rebase merges are not allowed"],
        true,
        "このリポジトリでは選んだマージ方式が許可されていません。別のマージ方式を選んでください。",
    ),
    (
        &["not mergeable", "http 405"],
        true,
        "GitHub がこの PR をマージできない状態と判断しました。必須のレビューやチェック、ブランチ保護の条件を GitHub の PR 画面で確認してください。",
    ),
    (
        &["http 403", "resource not accessible", "must have admin rights", "permission"],
        true,
        "このリポジトリへマージする権限がありません。権限のあるアカウントで gh にログインするか、リポジトリの管理者に依頼してください。",
    ),
    (
        &["http 404", "not found", "could not resolve to a pullrequest"],
        true,
        "PR またはリポジトリが見つかりませんでした。PR 一覧を再読み込みして、PR が存在するかを確認してください。",
    ),
    (
        &["http 500", "http 502", "http 503", "http 504", "server error"],
        true,
        "GitHub 側でエラーが発生しました。PR を再読み込みして状態を確認し、まだマージされていなければ少し待ってからもう一度マージしてください。",
    ),
];

/// Translates the raw failure text of a merge call into a human sentence with the next step.
#[must_use]
pub fn describe_merge_failure(raw: &str) -> GhActionFailure {
    let detail = non_empty(raw);
    let lower = raw.to_ascii_lowercase();
    let matched = MERGE_FAILURE_RULES
        .iter()
        .find(|(needles, _, _)| needles.iter().any(|n| lower.contains(n)));
    let (gh_available, message) = match matched {
        Some((_, avail, msg)) => (*avail, (*msg).to_string()),
        None => (
            true,
            "PR のマージに失敗しました。下の原文で理由を確認し、GitHub の PR 画面で状態を確かめてください。".to_string(),
        ),
    };
    GhActionFailure {
        gh_available,
        message,
        detail,
    }
}

/// Whether a remote branch ref lookup output proves the branch no longer exists.
#[must_use]
pub fn remote_branch_lookup_says_gone(lookup: Result<&str, &str>) -> bool {
    match lookup {
        Ok(_) => false,
        Err(raw) => {
            let lower = raw.to_ascii_lowercase();
            lower.contains("http 404") || lower.contains("not found")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never_called() -> Option<String> {
        panic!("state check must not run when the merge API confirmed the merge")
    }

    #[test]
    fn merge_api_success_is_confirmed_without_state_check() {
        let stdout = r#"{"sha":"abc123def","merged":true,"message":"Pull Request successfully merged"}"#;
        let ok = resolve_merge_result(Ok(stdout), never_called).expect("merged");
        assert_eq!(ok.confirmed_by, MergeConfirmation::Api);
        assert_eq!(ok.merge_commit_sha.as_deref(), Some("abc123def"));
        assert_eq!(ok.confirmed_by.key(), "api");
    }

    #[test]
    fn empty_json_error_with_merged_pr_is_success() {
        let state = r#"{"state":"MERGED","mergeCommit":{"oid":"feedbeef"}}"#.to_string();
        let ok = resolve_merge_result(Err("unexpected end of JSON input"), || Some(state))
            .expect("recovered from state check");
        assert_eq!(ok.confirmed_by, MergeConfirmation::StateCheck);
        assert_eq!(ok.merge_commit_sha.as_deref(), Some("feedbeef"));
    }

    #[test]
    fn empty_stdout_on_exit_zero_falls_back_to_state_check() {
        let state = r#"{"state":"MERGED","mergeCommit":null}"#.to_string();
        let ok = resolve_merge_result(Ok(""), || Some(state)).expect("merged");
        assert_eq!(ok.confirmed_by, MergeConfirmation::StateCheck);
        assert_eq!(ok.merge_commit_sha, None);
    }

    #[test]
    fn empty_json_error_with_open_pr_is_human_error_with_raw_detail() {
        let state = r#"{"state":"OPEN","mergeCommit":null}"#.to_string();
        let err = resolve_merge_result(Err("unexpected end of JSON input"), || Some(state))
            .expect_err("still open");
        assert!(err.gh_available);
        assert!(err.message.contains("空の応答"));
        assert!(err.message.contains("もう一度マージ"));
        assert!(!err.message.contains("unexpected end"));
        assert_eq!(err.detail.as_deref(), Some("unexpected end of JSON input"));
    }

    #[test]
    fn empty_stdout_with_open_pr_is_error() {
        let err = resolve_merge_result(Ok("  "), || None).expect_err("unconfirmed");
        assert!(err.message.contains("受け取れず"));
        assert_eq!(err.detail, None);
    }

    #[test]
    fn not_mergeable_405_is_explained() {
        let raw = "{\"message\":\"Pull Request is not mergeable\",\"status\":\"405\"}gh: Pull Request is not mergeable (HTTP 405)";
        let err = resolve_merge_result(Err(raw), || None).expect_err("not mergeable");
        assert!(err.message.contains("マージできない状態"));
        assert_eq!(err.detail.as_deref(), Some(raw));
    }

    #[test]
    fn known_failures_map_to_next_steps() {
        let cases = [
            ("gh: Head branch was modified. Review and try the merge again. (HTTP 409)", "ブランチが更新"),
            ("gh: Base branch was modified. Review and try the merge again. (HTTP 405)", "ベースブランチ"),
            ("gh: Squash merges are not allowed on this repository. (HTTP 405)", "マージ方式"),
            ("gh: Resource not accessible by integration (HTTP 403)", "権限"),
            ("To get started with GitHub CLI, please run:  gh auth login", "gh auth login"),
            ("gh CLI unavailable: コマンドの起動に失敗しました: No such file", "gh CLI を起動"),
            ("コマンドが 20000ms でタイムアウトしました", "時間内"),
            ("gh: Server Error (HTTP 502)", "GitHub 側"),
            ("something unexpected", "下の原文"),
        ];
        for (raw, expected) in cases {
            let failure = describe_merge_failure(raw);
            assert!(failure.message.contains(expected), "{raw} -> {}", failure.message);
            assert_eq!(failure.detail.as_deref(), Some(raw));
        }
        assert!(!describe_merge_failure("gh CLI unavailable: x").gh_available);
        assert!(describe_merge_failure("").detail.is_none());
    }

    #[test]
    fn remote_branch_lookup_detects_gone_branch() {
        assert!(remote_branch_lookup_says_gone(Err("gh: Not Found (HTTP 404)")));
        assert!(!remote_branch_lookup_says_gone(Err("gh: Server Error (HTTP 502)")));
        assert!(!remote_branch_lookup_says_gone(Ok("{\"ref\":\"refs/heads/x\"}")));
    }

    #[test]
    fn arg_builders() {
        assert_eq!(
            build_pr_merge_state_args(7),
            vec!["pr", "view", "7", "--json", "state,mergeCommit"]
        );
        assert_eq!(
            build_remote_branch_ref_api_args("feat/x"),
            vec!["api", "repos/{owner}/{repo}/git/ref/heads/feat/x"]
        );
    }
}
