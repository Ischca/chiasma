use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::adapters::github_actions as ga;
use agent_kanban_core::adapters::github_pr_merge as merge;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};

impl LocalBridgeServer {
    /// Runs `gh` and returns stdout on exit 0, or the raw failure text (stderr, spawn error or timeout).
    pub(crate) fn run_gh_capture(repo_dir: &str, args: &[String]) -> Result<String, String> {
        let mut gh_cmd = std::process::Command::new("gh");
        gh_cmd.args(args).current_dir(repo_dir);
        let out = agent_kanban_core::run_command_bounded_checked_with_stdin(
            gh_cmd,
            None,
            std::time::Duration::from_secs(20),
            512 * 1024,
        )?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).to_string());
        }
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if stderr.is_empty() {
            return Err(format!(
                "gh が終了コード {} で終了しました（エラー出力なし）",
                out.status.code().unwrap_or(-1)
            ));
        }
        Err(stderr)
    }

    /// Shared PR merge helper reused by both the HTTP route and Chia autonomous operations.
    pub(crate) fn execute_pr_merge_with_runner(
        repo_dir: &str,
        number: u64,
        method: &str,
        sha: Option<&str>,
        run_gh: impl Fn(&str, &[String]) -> Result<String, String>,
    ) -> Result<merge::MergeSuccess, merge::GhActionFailure> {
        let num = match ga::validate_positive_number(Some(number), "PR") {
            Ok(n) => n,
            Err(msg) => {
                return Err(merge::GhActionFailure {
                    gh_available: true,
                    message: msg,
                    detail: None,
                })
            }
        };
        let args = match ga::build_pr_merge_api_args(num, method, sha) {
            Ok(a) => a,
            Err(msg) => {
                return Err(merge::GhActionFailure {
                    gh_available: true,
                    message: msg,
                    detail: None,
                })
            }
        };
        let api = run_gh(repo_dir, &args);
        let resolved = merge::resolve_merge_result(
            api.as_ref().map(String::as_str).map_err(String::as_str),
            || run_gh(repo_dir, &merge::build_pr_merge_state_args(num)).ok(),
        );
        if resolved.is_ok() {
            super::github_cache::invalidate_repo(repo_dir);
        }
        resolved
    }

    /// `POST /api/github/pr/merge`: merges via the REST API and confirms the result.
    ///
    /// Any failure (including gh's `unexpected end of JSON input` for an empty error body) is
    /// re-checked against the PR state, so a PR that GitHub merged always gets the success shape:
    /// `{status:"ok", ghAvailable, merged:true, confirmedBy, mergeCommitSha?, branchDeleteStatus,
    /// branchDeleteMessage?}`. Failures return `{status:"error", ghAvailable, error, errorDetail?}`
    /// where `error` is a human sentence and `errorDetail` is gh's raw output.
    pub(super) fn handle_github_pr_merge(state: &DesktopAppState, body: &str) -> String {
        let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
        let repo_dir = Self::resolve_allowed_repo_dir(
            state,
            parsed.get("repo_path").and_then(JsonValue::as_str),
        );
        let number = parsed.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
        let method = parsed
            .get("method")
            .and_then(JsonValue::as_str)
            .unwrap_or("squash");
        let sha = parsed.get("sha").and_then(JsonValue::as_str);
        let delete_branch = parsed
            .get("deleteBranch")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);

        match Self::execute_pr_merge_with_runner(&repo_dir, number, method, sha, Self::run_gh_capture)
        {
            Ok(success) => {
                let branch = delete_branch.then(|| Self::delete_pr_remote_branch_safely(&repo_dir, number));
                Self::merge_success_json(&success, branch.as_ref())
            }
            Err(failure) => Self::merge_failure_json(&failure),
        }
    }

    fn merge_success_json(
        success: &merge::MergeSuccess,
        branch: Option<&ga::BranchDeleteOutcome>,
    ) -> String {
        let mut builder = JsonObjectBuilder::new()
            .str("status", "ok")
            .bool_val("ghAvailable", true)
            .bool_val("merged", true)
            .str("confirmedBy", success.confirmed_by.key())
            .str(
                "branchDeleteStatus",
                branch.map_or("not_requested", ga::BranchDeleteOutcome::status_key),
            );
        if let Some(sha) = &success.merge_commit_sha {
            builder = builder.str("mergeCommitSha", sha);
        }
        if let Some(msg) = branch.and_then(ga::BranchDeleteOutcome::message) {
            builder = builder.str("branchDeleteMessage", msg);
        }
        builder.build_string()
    }

    fn merge_failure_json(failure: &merge::GhActionFailure) -> String {
        let mut builder = JsonObjectBuilder::new()
            .str("status", "error")
            .bool_val("ghAvailable", failure.gh_available)
            .str("error", &failure.message);
        if let Some(detail) = &failure.detail {
            builder = builder.str("errorDetail", detail);
        }
        builder.build_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_success_json_has_uniform_shape() {
        let success = merge::MergeSuccess {
            merge_commit_sha: Some("abc1234".into()),
            confirmed_by: merge::MergeConfirmation::StateCheck,
        };
        let raw = LocalBridgeServer::merge_success_json(&success, None);
        let json = JsonValue::parse(&raw).expect("valid json");
        assert_eq!(json.get("status").and_then(JsonValue::as_str), Some("ok"));
        assert_eq!(json.get("merged").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(json.get("confirmedBy").and_then(JsonValue::as_str), Some("state_check"));
        assert_eq!(json.get("mergeCommitSha").and_then(JsonValue::as_str), Some("abc1234"));
        assert_eq!(
            json.get("branchDeleteStatus").and_then(JsonValue::as_str),
            Some("not_requested")
        );

        let failed = ga::BranchDeleteOutcome::Failed("boom".into());
        let raw = LocalBridgeServer::merge_success_json(&success, Some(&failed));
        let json = JsonValue::parse(&raw).expect("valid json");
        assert_eq!(json.get("branchDeleteStatus").and_then(JsonValue::as_str), Some("failed"));
        assert_eq!(json.get("branchDeleteMessage").and_then(JsonValue::as_str), Some("boom"));
    }

    #[test]
    fn merge_failure_json_separates_message_and_raw_detail() {
        let failure = merge::describe_merge_failure("unexpected end of JSON input");
        let raw = LocalBridgeServer::merge_failure_json(&failure);
        let json = JsonValue::parse(&raw).expect("valid json");
        assert_eq!(json.get("status").and_then(JsonValue::as_str), Some("error"));
        let message = json.get("error").and_then(JsonValue::as_str).unwrap_or_default();
        assert!(message.contains("空の応答"));
        assert_eq!(
            json.get("errorDetail").and_then(JsonValue::as_str),
            Some("unexpected end of JSON input")
        );
    }
}
