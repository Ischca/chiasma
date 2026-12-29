use super::{github_cache, LocalBridgeServer};
use crate::DesktopAppState;
use agent_kanban_core::adapters::github::GitHubIssuesAdapter;
use agent_kanban_core::json::{escape_json_str, JsonObjectBuilder, JsonValue};
use agent_kanban_core::lock_or_recover;
use std::path::Path;

/// `/api/github/sync` が PR をブランチ別・番号別に引いた結果。
struct PrLookup {
    gh_ok: bool,
    by_branch: JsonValue,
    by_branch_all: JsonValue,
    by_number: JsonValue,
}

impl Default for PrLookup {
    fn default() -> Self {
        let empty = || JsonValue::Object(std::collections::BTreeMap::new());
        Self {
            gh_ok: false,
            by_branch: empty(),
            by_branch_all: empty(),
            by_number: empty(),
        }
    }
}

impl LocalBridgeServer {
    pub(super) fn resolve_allowed_repo_dir(state: &DesktopAppState, requested: Option<&str>) -> String {
        let storage_root = state.current_repo_path();
        let Some(req_repo) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
            return storage_root;
        };
        Self::validate_allowed_repo_dir(state, req_repo).unwrap_or(storage_root)
    }

    /// Strict variant of `resolve_allowed_repo_dir`: `None` when `req_repo` is not the active
    /// repository or one of the active project's repositories (no silent fallback).
    pub(super) fn validate_allowed_repo_dir(
        state: &DesktopAppState,
        req_repo: &str,
    ) -> Option<String> {
        let storage_root = state.current_repo_path();
        let canon_req = std::fs::canonicalize(req_repo)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| req_repo.to_string());
        let allowed = {
            let registry = lock_or_recover(&state.project_registry);
            registry
                .active_project()
                .map(|p| p.all_repos().iter().any(|r| r == &canon_req || r == req_repo))
                .unwrap_or(false)
        };
        ((allowed || canon_req == storage_root) && Path::new(&canon_req).is_dir())
            .then_some(canon_req)
    }

    pub(crate) fn evaluate_gh_issue_list_output(
        out: &agent_kanban_core::BoundedCommandOutput,
    ) -> Result<Vec<(u64, String, String)>, (bool, String)> {
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let lower = stderr.to_ascii_lowercase();
            let gh_available = !(lower.contains("not logged")
                || lower.contains("authentication")
                || lower.contains("not a git")
                || lower.contains("no git remotes")
                || lower.contains("could not determine base repository"));
            let msg = if stderr.is_empty() {
                "gh issue list が失敗しました".to_string()
            } else {
                format!("gh issue list が失敗しました: {stderr}")
            };
            return Err((gh_available, msg));
        }
        if out.stdout_truncated {
            return Err((
                true,
                "gh issue list の出力が上限 (512KB) を超えて切り詰められました。検索や件数上限を絞ってください。".to_string(),
            ));
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        GitHubIssuesAdapter::parse_issue_list_entries(&raw)
            .map_err(|e| (true, format!("GitHub Issue 一覧の JSON 解析に失敗しました: {e}")))
    }

    fn fetch_github_issues_entries(
        repo_dir: &str,
        state_filter: &str,
        label: Option<&str>,
        search: Option<&str>,
        limit: u32,
    ) -> Result<Vec<(u64, String, String)>, (bool, String)> {
        let args = GitHubIssuesAdapter::build_issue_list_args(state_filter, label, search, limit);
        let mut gh_iss_cmd = std::process::Command::new("gh");
        gh_iss_cmd.args(&args).current_dir(repo_dir);
        let out = agent_kanban_core::run_command_bounded_checked(
            gh_iss_cmd,
            std::time::Duration::from_secs(15),
            512 * 1024,
        )
        .map_err(|e| (false, format!("gh CLI unavailable: {e}")))?;
        Self::evaluate_gh_issue_list_output(&out)
    }

    fn fetch_github_issue_counts(repo_dir: &str) -> Option<(u64, u64)> {
        let args = GitHubIssuesAdapter::build_issue_counts_args();
        let mut gh_cmd = std::process::Command::new("gh");
        gh_cmd.args(&args).current_dir(repo_dir);
        let out = agent_kanban_core::run_command_bounded_checked(
            gh_cmd,
            std::time::Duration::from_secs(15),
            512 * 1024,
        )
        .ok()?;
        if !out.status.success() || out.stdout_truncated {
            return None;
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        GitHubIssuesAdapter::parse_issue_state_counts(&raw).ok()
    }

    fn fetch_open_github_issues_json(repo_dir: &str, limit: u32) -> (bool, Vec<String>) {
        match Self::fetch_github_issues_entries(repo_dir, "open", None, None, limit) {
            Ok(entries) => (true, entries.into_iter().map(|(_, _, json)| json).collect()),
            Err((gh_available, _)) => (gh_available, Vec::new()),
        }
    }

    fn fetch_github_issue_view_raw(repo_dir: &str, number: u64) -> Result<String, (bool, String)> {
        let args = GitHubIssuesAdapter::build_issue_view_args(number);
        let mut gh_cmd = std::process::Command::new("gh");
        gh_cmd.args(&args).current_dir(repo_dir);
        match agent_kanban_core::run_command_bounded(
            gh_cmd,
            std::time::Duration::from_secs(15),
            512 * 1024,
        ) {
            Ok(out) if out.status.success() => {
                Ok(String::from_utf8_lossy(&out.stdout).to_string())
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let lower = err.to_ascii_lowercase();
                let gh_unavailable = lower.contains("not logged")
                    || lower.contains("authentication")
                    || lower.contains("not a git")
                    || lower.contains("no git remotes")
                    || lower.contains("could not determine base repository");
                let msg = if err.is_empty() {
                    format!("Issue #{number} が見つかりません")
                } else {
                    err
                };
                Err((!gh_unavailable, msg))
            }
            Err(e) => Err((false, format!("gh CLI unavailable: {e}"))),
        }
    }

    fn run_gh_bounded_with_availability(
        repo_dir: &str,
        args: &[String],
        not_found_msg: &str,
    ) -> Result<String, (bool, String)> {
        let mut gh_cmd = std::process::Command::new("gh");
        gh_cmd.args(args).current_dir(repo_dir);
        match agent_kanban_core::run_command_bounded(
            gh_cmd,
            std::time::Duration::from_secs(15),
            512 * 1024,
        ) {
            Ok(out) if out.status.success() => {
                Ok(String::from_utf8_lossy(&out.stdout).to_string())
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let lower = err.to_ascii_lowercase();
                let gh_unavailable = lower.contains("not logged")
                    || lower.contains("authentication")
                    || lower.contains("not a git")
                    || lower.contains("no git remotes")
                    || lower.contains("could not determine base repository");
                let msg = if err.is_empty() {
                    not_found_msg.to_string()
                } else {
                    err
                };
                Err((!gh_unavailable, msg))
            }
            Err(e) => Err((false, format!("gh CLI unavailable: {e}"))),
        }
    }

    fn run_gh_mutation_checked(
        repo_dir: &str,
        args: &[String],
        stdin_body: Option<&str>,
        fallback_err: &str,
    ) -> Result<String, (bool, String)> {
        let mut gh_cmd = std::process::Command::new("gh");
        gh_cmd.args(args).current_dir(repo_dir);
        let out = agent_kanban_core::run_command_bounded_checked_with_stdin(
            gh_cmd,
            stdin_body.map(str::as_bytes),
            std::time::Duration::from_secs(20),
            512 * 1024,
        )
        .map_err(|e| (false, format!("gh CLI unavailable: {e}")))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).to_string());
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        Err(agent_kanban_core::adapters::github_actions::classify_gh_action_error(
            &stderr,
            fallback_err,
        ))
    }

    fn gh_action_result_json(res: Result<String, (bool, String)>) -> String {
        match res {
            Ok(_) => r#"{"status":"ok","ghAvailable":true}"#.to_string(),
            Err((gh_avail, msg)) => JsonObjectBuilder::new()
                .str("status", "error")
                .bool_val("ghAvailable", gh_avail)
                .str("error", &msg)
                .build_string(),
        }
    }

    pub(super) fn delete_pr_remote_branch_safely(
        repo_dir: &str,
        number: u64,
    ) -> agent_kanban_core::adapters::github_actions::BranchDeleteOutcome {
        use agent_kanban_core::adapters::github_actions as ga;
        let head_raw =
            Self::run_gh_mutation_checked(repo_dir, &ga::build_pr_head_info_args(number), None, "")
                .ok();
        match ga::decide_remote_branch_delete(head_raw.as_deref()) {
            ga::BranchDeleteDecision::SkipFork => ga::BranchDeleteOutcome::SkippedFork,
            ga::BranchDeleteDecision::SkipLookupFailed => ga::BranchDeleteOutcome::Failed(
                "PR の head 情報を取得できなかったためブランチ削除をスキップしました".to_string(),
            ),
            ga::BranchDeleteDecision::Delete { branch } => {
                match ga::build_delete_remote_branch_api_args(&branch) {
                    Ok(del_args) => {
                        let del_res = Self::run_gh_mutation_checked(
                            repo_dir,
                            &del_args,
                            None,
                            "リモートブランチの削除に失敗しました",
                        )
                        .map(|_| ())
                        .map_err(|(_, msg)| msg);
                        Self::confirm_branch_delete_outcome(
                            repo_dir,
                            &branch,
                            ga::classify_branch_delete_result(del_res),
                        )
                    }
                    Err(msg) => ga::BranchDeleteOutcome::Failed(msg),
                }
            }
        }
    }

    /// A failed DELETE may race GitHub's own "delete head branch on merge"; re-check the ref so a
    /// branch that is already gone is not reported as a failure.
    fn confirm_branch_delete_outcome(
        repo_dir: &str,
        branch: &str,
        outcome: agent_kanban_core::adapters::github_actions::BranchDeleteOutcome,
    ) -> agent_kanban_core::adapters::github_actions::BranchDeleteOutcome {
        use agent_kanban_core::adapters::github_actions::BranchDeleteOutcome;
        use agent_kanban_core::adapters::github_pr_merge as merge;
        if !matches!(outcome, BranchDeleteOutcome::Failed(_)) {
            return outcome;
        }
        let lookup =
            Self::run_gh_capture(repo_dir, &merge::build_remote_branch_ref_api_args(branch));
        if merge::remote_branch_lookup_says_gone(
            lookup.as_ref().map(String::as_str).map_err(String::as_str),
        ) {
            BranchDeleteOutcome::AlreadyGone
        } else {
            outcome
        }
    }

    fn gh_pr_action_result_json(
        res: Result<
            Option<agent_kanban_core::adapters::github_actions::BranchDeleteOutcome>,
            (bool, String),
        >,
    ) -> String {
        match res {
            Ok(None) => r#"{"status":"ok","ghAvailable":true}"#.to_string(),
            Ok(Some(outcome)) => {
                let mut builder = JsonObjectBuilder::new()
                    .str("status", "ok")
                    .bool_val("ghAvailable", true)
                    .str("branchDeleteStatus", outcome.status_key());
                if let Some(msg) = outcome.message() {
                    builder = builder.str("branchDeleteMessage", msg);
                }
                builder.build_string()
            }
            Err((gh_avail, msg)) => JsonObjectBuilder::new()
                .str("status", "error")
                .bool_val("ghAvailable", gh_avail)
                .str("error", &msg)
                .build_string(),
        }
    }

    fn resolve_repo_owner_for_projects(repo_dir: &str) -> Option<String> {
        let mut git_cmd = std::process::Command::new("git");
        git_cmd
            .args(["remote", "get-url", "origin"])
            .current_dir(repo_dir);
        let out = agent_kanban_core::run_command_bounded_checked(
            git_cmd,
            std::time::Duration::from_secs(5),
            16 * 1024,
        )
        .ok()?;
        if !out.status.success() {
            return None;
        }
        let remote = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if let Some(or_part) = GitHubIssuesAdapter::extract_owner_repo_from_url(&remote) {
            return or_part.split('/').next().map(str::to_string);
        }
        remote
            .strip_prefix("git@github.com:")
            .and_then(|s| s.split('/').next())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    fn is_refresh_requested(raw_target: &str) -> bool {
        Self::extract_query_param(raw_target, "refresh")
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE"))
    }

    fn handle_github_metadata_get(repo_dir: &str, force_refresh: bool) -> String {
        Self::handle_github_metadata_get_with(repo_dir, force_refresh, |args| {
            Self::run_gh_mutation_checked(repo_dir, args, None, "")
        })
    }

    fn handle_github_metadata_get_with<F>(
        repo_dir: &str,
        force_refresh: bool,
        run_gh: F,
    ) -> String
    where
        F: Fn(&[String]) -> Result<String, (bool, String)> + Sync,
    {
        use agent_kanban_core::adapters::github_actions as ga;
        let cache_key = format!("metadata:{repo_dir}");
        if !force_refresh {
            if let Some(cached) = github_cache::get_cached(&cache_key) {
                return cached;
            }
        }
        let (
            (viewer_ok, viewer_login),
            (labels_ok, labels),
            (milestones_ok, milestones),
            (assignees_ok, assignees),
            (projects_ok, owner, projects, projects_scope_missing),
        ) = std::thread::scope(|s| {
            let viewer_h = s.spawn(|| {
                match run_gh(&ga::build_current_user_api_args()) {
                    Ok(raw) => match ga::parse_user_login_json(&raw) {
                        Some(login) => (true, login),
                        None => (false, String::new()),
                    },
                    Err(_) => (false, String::new()),
                }
            });
            let labels_h = s.spawn(|| {
                match run_gh(&ga::build_label_list_args()) {
                    Ok(raw) => (true, ga::parse_labels_json(&raw)),
                    Err(_) => (false, Vec::new()),
                }
            });
            let milestones_h = s.spawn(|| {
                match run_gh(&ga::build_milestones_api_args()) {
                    Ok(raw) => (true, ga::parse_milestones_json(&raw)),
                    Err(_) => (false, Vec::new()),
                }
            });
            let assignees_h = s.spawn(|| {
                match run_gh(&ga::build_assignees_api_args()) {
                    Ok(raw) => (true, ga::parse_assignees_json(&raw)),
                    Err(_) => (false, Vec::new()),
                }
            });
            let projects_h = s.spawn(|| {
                let owner = Self::resolve_repo_owner_for_projects(repo_dir).unwrap_or_default();
                if owner.is_empty() {
                    return (true, owner, Vec::new(), false);
                }
                let Ok(p_args) = ga::build_project_list_args(&owner) else {
                    return (false, owner, Vec::new(), false);
                };
                match run_gh(&p_args) {
                    Ok(raw) => (true, owner, ga::parse_projects_json(&raw), false),
                    Err((_, msg)) => (
                        false,
                        owner,
                        Vec::new(),
                        msg.contains("gh auth refresh -s project"),
                    ),
                }
            });
            (
                viewer_h.join().unwrap_or_else(|_| (false, String::new())),
                labels_h.join().unwrap_or_else(|_| (false, Vec::new())),
                milestones_h.join().unwrap_or_else(|_| (false, Vec::new())),
                assignees_h.join().unwrap_or_else(|_| (false, Vec::new())),
                projects_h
                    .join()
                    .unwrap_or_else(|_| (false, String::new(), Vec::new(), false)),
            )
        });
        let metadata_complete = viewer_ok
            && labels_ok
            && milestones_ok
            && assignees_ok
            && projects_ok
            && !projects_scope_missing;
        let payload = JsonObjectBuilder::new()
            .str("status", "ok")
            .bool_val("ghAvailable", true)
            .bool_val("metadataComplete", metadata_complete)
            .str("viewerLogin", &viewer_login)
            .str("owner", &owner)
            .val("labels", JsonValue::Array(labels))
            .val("milestones", JsonValue::Array(milestones))
            .val("assignees", JsonValue::Array(assignees))
            .val("projects", JsonValue::Array(projects))
            .bool_val("projectsScopeMissing", projects_scope_missing)
            .build_string();
        if metadata_complete {
            github_cache::put_cached(repo_dir, cache_key, payload.clone(), github_cache::METADATA_TTL);
        }
        payload
    }

    fn evaluate_gh_pr_diff_output(
        out: &agent_kanban_core::BoundedCommandOutput,
        number: u64,
    ) -> Result<(String, bool), (bool, String)> {
        if out.status.success() {
            let diff = String::from_utf8_lossy(&out.stdout).to_string();
            return Ok((diff, out.stdout_truncated));
        }
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let lower = err.to_ascii_lowercase();
        let gh_unavailable = lower.contains("not logged")
            || lower.contains("authentication")
            || lower.contains("not a git")
            || lower.contains("no git remotes")
            || lower.contains("could not determine base repository");
        let msg = if err.is_empty() {
            format!("PR #{number} の差分を取得できませんでした")
        } else {
            err
        };
        Err((!gh_unavailable, msg))
    }

    fn fetch_signed_image_url_map(
        repo_dir: &str,
        number: u64,
        raw_detail_json: &str,
    ) -> JsonValue {
        if !GitHubIssuesAdapter::contains_github_attachment_urls(raw_detail_json) {
            return JsonValue::Object(std::collections::BTreeMap::new());
        }
        let owner_repo = JsonValue::parse(raw_detail_json)
            .ok()
            .and_then(|v| {
                v.get("url")
                    .and_then(JsonValue::as_str)
                    .and_then(GitHubIssuesAdapter::extract_owner_repo_from_url)
            })
            .unwrap_or_else(|| "{owner}/{repo}".to_string());
        let issue_args = GitHubIssuesAdapter::build_issue_api_full_args(&owner_repo, number);
        let comments_args =
            GitHubIssuesAdapter::build_issue_comments_api_full_args(&owner_repo, number);
        let (issue_raw, comments_raw) = std::thread::scope(|s| {
            let issue_h =
                s.spawn(|| Self::run_gh_bounded_with_availability(repo_dir, &issue_args, "").ok());
            let comments_h = s.spawn(|| {
                Self::run_gh_bounded_with_availability(repo_dir, &comments_args, "").ok()
            });
            (
                issue_h.join().ok().flatten(),
                comments_h.join().ok().flatten(),
            )
        });
        GitHubIssuesAdapter::parse_signed_image_url_map_from_gh_api(
            issue_raw.as_deref(),
            comments_raw.as_deref(),
        )
    }

    fn count_issue_states(entries: &[(u64, String, String)]) -> (u64, u64) {
        let mut open_cnt = 0u64;
        let mut closed_cnt = 0u64;
        for (_, st, _) in entries {
            if st.eq_ignore_ascii_case("CLOSED") {
                closed_cnt += 1;
            } else {
                open_cnt += 1;
            }
        }
        (open_cnt, closed_cnt)
    }

    fn handle_github_issues_get(repo_dir: &str, raw_target: &str) -> String {
        Self::handle_github_issues_get_with(
            repo_dir,
            raw_target,
            |state_filter, label, search, limit| {
                Self::fetch_github_issues_entries(repo_dir, state_filter, label, search, limit)
            },
            || Self::fetch_github_issue_counts(repo_dir),
        )
    }

    fn handle_github_issues_get_with<FList, FCounts>(
        repo_dir: &str,
        raw_target: &str,
        fetch_entries: FList,
        fetch_counts: FCounts,
    ) -> String
    where
        FList: Fn(&str, Option<&str>, Option<&str>, u32) -> Result<Vec<(u64, String, String)>, (bool, String)> + Sync,
        FCounts: Fn() -> Option<(u64, u64)> + Sync,
    {
        let force_refresh = Self::is_refresh_requested(raw_target);
        let req_state = Self::extract_query_param(raw_target, "state");
        let state_filter = GitHubIssuesAdapter::normalize_issue_state(req_state.as_deref());
        let label = Self::extract_query_param(raw_target, "label");
        let search = Self::extract_query_param(raw_target, "search");
        let limit = Self::extract_query_param(raw_target, "limit")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(30)
            .clamp(1, 500);
        let cache_key = format!(
            "issues:{repo_dir}:{state_filter}:{}:{}:{limit}",
            label.as_deref().unwrap_or(""),
            search.as_deref().unwrap_or("")
        );
        if !force_refresh {
            if let Some(cached) = github_cache::get_cached(&cache_key) {
                return cached;
            }
        }
        let cached_counts = (!force_refresh)
            .then(|| github_cache::get_cached_counts(repo_dir))
            .flatten();
        let can_derive_counts =
            state_filter == "all" && label.is_none() && search.is_none();
        let need_counts_fetch = cached_counts.is_none() && !can_derive_counts;
        let (entries_res, fetched_counts) = std::thread::scope(|s| {
            let entries_h = s.spawn(|| {
                fetch_entries(
                    state_filter,
                    label.as_deref(),
                    search.as_deref(),
                    limit,
                )
            });
            let counts_h = need_counts_fetch.then(|| s.spawn(&fetch_counts));
            let entries_res = entries_h
                .join()
                .unwrap_or_else(|_| Err((true, "Issue 一覧取得スレッドが異常終了しました".to_string())));
            let fetched_counts = counts_h.and_then(|h| h.join().ok().flatten());
            (entries_res, fetched_counts)
        });
        match entries_res {
            Ok(entries) => {
                let derived_counts = (can_derive_counts && entries.len() < limit as usize)
                    .then(|| Self::count_issue_states(&entries));
                let fresh_counts = fetched_counts
                    .or(derived_counts)
                    .or_else(|| can_derive_counts.then(&fetch_counts).flatten());
                if let Some(c) = fresh_counts {
                    github_cache::put_cached_counts(repo_dir, c);
                }
                let counts = cached_counts.or(fresh_counts);
                let issues_json: Vec<String> =
                    entries.into_iter().map(|(_, _, json)| json).collect();
                let counts_field = counts.map_or_else(String::new, |(open_cnt, closed_cnt)| {
                    format!(r#","counts":{{"open":{open_cnt},"closed":{closed_cnt}}}"#)
                });
                let payload = format!(
                    r#"{{"status":"ok","ghAvailable":true,"issues":[{}]{counts_field}}}"#,
                    issues_json.join(",")
                );
                github_cache::put_cached(
                    repo_dir,
                    cache_key,
                    payload.clone(),
                    github_cache::LIST_TTL,
                );
                payload
            }
            Err((gh_available, err_msg)) => JsonObjectBuilder::new()
                .str("status", "error")
                .bool_val("ghAvailable", gh_available)
                .val("issues", JsonValue::Array(Vec::new()))
                .str("error", &err_msg)
                .build_string(),
        }
    }

    fn handle_github_issue_get(repo_dir: &str, raw_target: &str) -> String {
        let Some(number) = Self::extract_query_param(raw_target, "number")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&n| n > 0)
        else {
            return r#"{"status":"error","ghAvailable":true,"issue":null,"error":"valid issue number is required"}"#
                .to_string();
        };
        let force_refresh = Self::is_refresh_requested(raw_target);
        let cache_key = format!("issue:{repo_dir}:{number}");
        if !force_refresh {
            if let Some(cached) = github_cache::get_cached(&cache_key) {
                return cached;
            }
        }
        match Self::fetch_github_issue_view_raw(repo_dir, number) {
            Ok(raw) => match GitHubIssuesAdapter::parse_issue_detail_json(&raw) {
                Ok(issue_json) => {
                    let map_str =
                        Self::fetch_signed_image_url_map(repo_dir, number, &raw).to_json_string();
                    let payload = format!(
                        r#"{{"status":"ok","ghAvailable":true,"issue":{issue_json},"imageUrlMap":{map_str}}}"#
                    );
                    github_cache::put_cached(
                        repo_dir,
                        cache_key,
                        payload.clone(),
                        github_cache::DETAIL_TTL,
                    );
                    payload
                }
                Err(e) => JsonObjectBuilder::new()
                    .str("status", "error")
                    .bool_val("ghAvailable", true)
                    .val("issue", JsonValue::Null)
                    .str("error", &e)
                    .build_string(),
            },
            Err((gh_avail, note)) => JsonObjectBuilder::new()
                .str("status", if gh_avail { "not_found" } else { "ok" })
                .bool_val("ghAvailable", gh_avail)
                .val("issue", JsonValue::Null)
                .str("note", &note)
                .build_string(),
        }
    }

    fn handle_github_prs_get(repo_dir: &str, raw_target: &str) -> String {
        let force_refresh = Self::is_refresh_requested(raw_target);
        let req_state = Self::extract_query_param(raw_target, "state");
        let state_filter = GitHubIssuesAdapter::normalize_pr_state(req_state.as_deref());
        let search = Self::extract_query_param(raw_target, "search");
        let label = Self::extract_query_param(raw_target, "label");
        let author = Self::extract_query_param(raw_target, "author");
        let limit = Self::extract_query_param(raw_target, "limit")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(30)
            .clamp(1, 100);
        let cache_key = format!(
            "prs:{repo_dir}:{state_filter}:{}:{}:{}:{limit}",
            search.as_deref().unwrap_or(""),
            label.as_deref().unwrap_or(""),
            author.as_deref().unwrap_or("")
        );
        if !force_refresh {
            if let Some(cached) = github_cache::get_cached(&cache_key) {
                return cached;
            }
        }
        let args = GitHubIssuesAdapter::build_pr_list_query_args(
            state_filter,
            search.as_deref(),
            label.as_deref(),
            author.as_deref(),
            limit,
        );
        match Self::run_gh_bounded_with_availability(repo_dir, &args, "PR一覧取得失敗") {
            Ok(raw) => {
                let prs = GitHubIssuesAdapter::parse_pr_list_items_json(&raw).unwrap_or_default();
                let payload = format!(
                    r#"{{"status":"ok","ghAvailable":true,"prs":[{}]}}"#,
                    prs.join(",")
                );
                github_cache::put_cached(
                    repo_dir,
                    cache_key,
                    payload.clone(),
                    github_cache::LIST_TTL,
                );
                payload
            }
            Err((gh_avail, note)) => JsonObjectBuilder::new()
                .str("status", "ok")
                .bool_val("ghAvailable", gh_avail)
                .val("prs", JsonValue::Array(Vec::new()))
                .str("note", &note)
                .build_string(),
        }
    }

    fn handle_github_pr_get(repo_dir: &str, raw_target: &str) -> String {
        let Some(number) = Self::extract_query_param(raw_target, "number")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&n| n > 0)
        else {
            return r#"{"status":"error","ghAvailable":true,"pr":null,"error":"valid PR number is required"}"#
                .to_string();
        };
        let force_refresh = Self::is_refresh_requested(raw_target);
        let cache_key = format!("pr:{repo_dir}:{number}");
        if !force_refresh {
            if let Some(cached) = github_cache::get_cached(&cache_key) {
                return cached;
            }
        }
        let args = GitHubIssuesAdapter::build_pr_view_by_number_args(number);
        match Self::run_gh_bounded_with_availability(
            repo_dir,
            &args,
            &format!("PR #{number} が見つかりません"),
        ) {
            Ok(raw) => match GitHubIssuesAdapter::parse_pr_full_detail_json(&raw) {
                Ok(pr_json) => {
                    let map_str =
                        Self::fetch_signed_image_url_map(repo_dir, number, &raw).to_json_string();
                    let payload = format!(
                        r#"{{"status":"ok","ghAvailable":true,"pr":{pr_json},"imageUrlMap":{map_str}}}"#
                    );
                    github_cache::put_cached(
                        repo_dir,
                        cache_key,
                        payload.clone(),
                        github_cache::DETAIL_TTL,
                    );
                    payload
                }
                Err(e) => JsonObjectBuilder::new()
                    .str("status", "error")
                    .bool_val("ghAvailable", true)
                    .val("pr", JsonValue::Null)
                    .str("error", &e)
                    .build_string(),
            },
            Err((gh_avail, note)) => JsonObjectBuilder::new()
                .str("status", if gh_avail { "not_found" } else { "ok" })
                .bool_val("ghAvailable", gh_avail)
                .val("pr", JsonValue::Null)
                .str("note", &note)
                .build_string(),
        }
    }

    fn handle_github_pr_diff_get(repo_dir: &str, raw_target: &str) -> String {
        let Some(number) = Self::extract_query_param(raw_target, "number")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&n| n > 0)
        else {
            return r#"{"status":"error","ghAvailable":true,"diff":"","truncated":false,"error":"valid PR number is required"}"#
                .to_string();
        };
        let force_refresh = Self::is_refresh_requested(raw_target);
        let cache_key = format!("pr-diff:{repo_dir}:{number}");
        if !force_refresh {
            if let Some(cached) = github_cache::get_cached(&cache_key) {
                return cached;
            }
        }
        let args = GitHubIssuesAdapter::build_pr_diff_args(number);
        let mut gh_cmd = std::process::Command::new("gh");
        gh_cmd.args(&args).current_dir(repo_dir);
        let res = match agent_kanban_core::run_command_bounded_checked(
            gh_cmd,
            std::time::Duration::from_secs(20),
            512 * 1024,
        ) {
            Ok(out) => Self::evaluate_gh_pr_diff_output(&out, number),
            Err(e) => Err((false, format!("gh CLI unavailable: {e}"))),
        };
        match res {
            Ok((diff, truncated)) => {
                let payload = JsonObjectBuilder::new()
                    .str("status", "ok")
                    .bool_val("ghAvailable", true)
                    .str("diff", &diff)
                    .bool_val("truncated", truncated)
                    .build_string();
                github_cache::put_cached(
                    repo_dir,
                    cache_key,
                    payload.clone(),
                    github_cache::DETAIL_TTL,
                );
                payload
            }
            Err((gh_avail, note)) => JsonObjectBuilder::new()
                .str("status", "error")
                .bool_val("ghAvailable", gh_avail)
                .str("diff", "")
                .bool_val("truncated", false)
                .str("error", &note)
                .build_string(),
        }
    }

    /// One `gh pr list` call serves both lookups. `prsByBranch` keeps one PR per branch
    /// (open first, then latest); `prsByBranchAll` keeps every PR of the same repository per
    /// branch; `prsByNumber` returns the state of the requested PR numbers (PRs older than the
    /// latest 100 are not found, so they stay as they are on the client).
    fn fetch_prs_by_branch_map(
        repo_dir: &str,
        branches: &[String],
        pr_numbers: &[u64],
    ) -> PrLookup {
        let mut lookup = PrLookup::default();
        if branches.is_empty() && pr_numbers.is_empty() {
            return lookup;
        }
        let mut map = std::collections::BTreeMap::new();
        let mut all: std::collections::BTreeMap<String, Vec<JsonValue>> =
            std::collections::BTreeMap::new();
        let mut by_number = std::collections::BTreeMap::new();

        let args = GitHubIssuesAdapter::build_pr_list_query_args("all", None, None, None, 100);
        if let Ok(raw) = Self::run_gh_bounded_with_availability(repo_dir, &args, "PR一覧取得失敗")
        {
            lookup.gh_ok = true;
            Self::collect_branch_entries(&raw, branches, &mut map, &mut all);
            if let Ok(pairs) = GitHubIssuesAdapter::parse_prs_by_number_map(&raw, pr_numbers) {
                by_number.extend(pairs.into_iter().map(|(n, v)| (n.to_string(), v)));
            }
        }

        for branch in branches.iter().take(15) {
            if map.contains_key(branch.as_str()) {
                continue;
            }
            let view_args = GitHubIssuesAdapter::build_pr_branch_summary_args(branch);
            if let Ok(raw) =
                Self::run_gh_bounded_with_availability(repo_dir, &view_args, "PR not found")
            {
                lookup.gh_ok = true;
                if let Ok((b, val)) = GitHubIssuesAdapter::parse_pr_branch_link_from_view(&raw) {
                    all.entry(b.clone()).or_default().push(val.clone());
                    map.entry(b).or_insert(val);
                }
            }
        }

        lookup.by_branch = JsonValue::Object(map);
        lookup.by_branch_all = JsonValue::Object(
            all.into_iter()
                .map(|(k, v)| (k, JsonValue::Array(v)))
                .collect(),
        );
        lookup.by_number = JsonValue::Object(by_number);
        lookup
    }

    fn collect_branch_entries(
        raw: &str,
        branches: &[String],
        map: &mut std::collections::BTreeMap<String, JsonValue>,
        all: &mut std::collections::BTreeMap<String, Vec<JsonValue>>,
    ) {
        let target_set: std::collections::HashSet<&str> =
            branches.iter().map(String::as_str).collect();
        let Ok(pairs) = GitHubIssuesAdapter::parse_prs_by_branch_map(raw) else {
            return;
        };
        for (branch, val) in pairs {
            if !target_set.contains(branch.as_str()) {
                continue;
            }
            all.entry(branch.clone()).or_default().push(val.clone());
            match map.get_mut(&branch) {
                Some(existing)
                    if GitHubIssuesAdapter::should_replace_pr_branch_entry(existing, &val) =>
                {
                    *existing = val;
                }
                None => {
                    map.insert(branch, val);
                }
                _ => {}
            }
        }
    }

    /// Recent branches each session worktree's HEAD has been on, keyed by worktree path.
    fn collect_worktree_branch_history(
        state: &DesktopAppState,
        worktree_paths: &[String],
    ) -> std::collections::BTreeMap<String, Vec<String>> {
        let mgr = state.current_worktree_mgr();
        worktree_paths
            .iter()
            .take(50)
            .filter_map(|path| {
                let branches = mgr.recent_head_branches(path, 10);
                (!branches.is_empty()).then(|| (path.clone(), branches))
            })
            .collect()
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "HTTPルーター関数：段階的分割対象"
    )]
    pub(super) fn route_worktree(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("POST", "/api/worktree/ensure") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let card_id = parsed
                    .get("card_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("session");
                let title = parsed
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("task");
                let requested_worktree_path = parsed
                    .get("worktree_path")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let (_, _, default_br) = mgr.detect_git_metadata();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&default_br);

                let dep_strategy = parsed
                    .get("dependency_strategy")
                    .and_then(|v| v.as_str())
                    .unwrap_or("auto");
                let (wt_result, fallback_spec) = if let Some(existing_wt) =
                    state.resolve_reusable_worktree(&mgr, card_id, requested_worktree_path)
                {
                    (Ok(existing_wt), None)
                } else {
                    let spec = mgr.compute_worktree_spec(card_id, title, base_branch);
                    (mgr.ensure_worktree(&spec), Some(spec))
                };
                match wt_result {
                    Ok(wt) => {
                        let dep_note = mgr.provision_worktree_dependencies(
                            std::path::Path::new(&wt.path),
                            dep_strategy,
                        );
                        let files_json: Vec<String> = wt
                            .modified_files
                            .iter()
                            .map(|f| format!("\"{}\"", escape_json_str(f)))
                            .collect();
                        let has_conflicts = mgr.has_unmerged_conflicts(&wt.path);
                        format!(
                            r#"{{"status":"ok","branch":"{}","path":"{}","worktree_path":"{}","additions":{},"deletions":{},"modified_files":[{}],"is_clean":{},"has_conflicts":{},"dependencyProvisioning":"{}"}}"#,
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.path),
                            escape_json_str(&wt.path),
                            wt.additions,
                            wt.deletions,
                            files_json.join(","),
                            wt.is_clean,
                            has_conflicts,
                            escape_json_str(&dep_note)
                        )
                    }
                    Err(e) => {
                        let (fb_branch, fb_path) = fallback_spec
                            .map(|s| (s.branch, s.path))
                            .unwrap_or_default();
                        format!(
                            r#"{{"status":"fallback","branch":"{}","path":"{}","worktree_path":"{}","additions":0,"deletions":0,"modified_files":[],"is_clean":true,"has_conflicts":false,"note":"{}"}}"#,
                            escape_json_str(&fb_branch),
                            escape_json_str(&fb_path),
                            escape_json_str(&fb_path),
                            escape_json_str(&e.to_string())
                        )
                    }
                }
            }
            ("POST", "/api/worktree/sync") => {
                let mgr = state.current_worktree_mgr();
                let (_, repo_name, current_branch) = mgr.detect_git_metadata();
                let worktrees = mgr.list_worktrees();
                let wt_items: Vec<String> = worktrees
                    .iter()
                    .map(|wt| {
                        let files_json: Vec<String> = wt
                            .modified_files
                            .iter()
                            .map(|f| format!("\"{}\"", escape_json_str(f)))
                            .collect();
                        let stats_json: Vec<String> = wt
                            .file_stats
                            .iter()
                            .map(|fs| {
                                format!(
                                    r#"{{"path":"{}","additions":{},"deletions":{},"status":"{}","uncommitted":{},"staged":{}}}"#,
                                    escape_json_str(&fs.path),
                                    fs.additions,
                                    fs.deletions,
                                    escape_json_str(&fs.status),
                                    fs.uncommitted,
                                    fs.staged
                                )
                            })
                            .collect();
                        let has_conflicts = mgr.has_unmerged_conflicts(&wt.path);
                        format!(
                            r#"{{"branch":"{}","path":"{}","worktree_path":"{}","additions":{},"deletions":{},"modified_files":[{}],"file_stats":[{}],"is_clean":{},"has_conflicts":{}}}"#,
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.path),
                            escape_json_str(&wt.path),
                            wt.additions,
                            wt.deletions,
                            files_json.join(","),
                            stats_json.join(","),
                            wt.is_clean,
                            has_conflicts
                        )
                    })
                    .collect();
                let (prs_json, pr_err) = match mgr.probe_github_prs_result() {
                    Ok(prs) => (prs, None),
                    Err(e) => ("[]".to_string(), Some(e)),
                };
                format!(
                    r#"{{"status":"ok","repoName":"{}","currentBranch":"{}","worktrees":[{}],"pullRequests":{},"prError":{}}}"#,
                    escape_json_str(&repo_name),
                    escape_json_str(&current_branch),
                    wt_items.join(","),
                    prs_json,
                    pr_err
                        .as_ref()
                        .map(|e| format!("\"{}\"", escape_json_str(e)))
                        .unwrap_or_else(|| "null".to_string())
                )
            }
            ("POST", "/api/worktree/diff") | ("POST", "/api/git/worktree-diff") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                if let Some(missing) =
                    Self::missing_worktree_path(&parsed, &["path", "worktree_path"])
                {
                    return Some(Self::missing_worktree_diff(&mgr, missing, &parsed));
                }
                let branch_or_path = parsed
                    .get("path")
                    .or_else(|| parsed.get("worktree_path"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| parsed.get("branch").and_then(|v| v.as_str()))
                    .unwrap_or_default();

                let target_wt = mgr.inspect_worktree_by_branch_or_path(branch_or_path);
                let target_path = match target_wt.as_ref() {
                    Some(w) => w.path.clone(),
                    None => {
                        if !branch_or_path.is_empty() && std::path::Path::new(branch_or_path).exists()
                        {
                            match Self::resolve_confined_base_dir(state, branch_or_path) {
                                Ok(p) => p,
                                Err(e) => {
                                    return Some(format!(
                                        r#"{{"status":"error","error":"{}"}}"#,
                                        escape_json_str(&e)
                                    ));
                                }
                            }
                        } else {
                            state.current_repo_path()
                        }
                    }
                };
                let target_branch = target_wt
                    .as_ref()
                    .map(|w| w.branch.clone())
                    .unwrap_or_else(|| {
                        parsed
                            .get("branch")
                            .and_then(|v| v.as_str())
                            .unwrap_or("main")
                            .to_string()
                    });
                let max_bytes = parsed
                    .get("max_bytes")
                    .and_then(|v| v.as_f64())
                    .map(|n| (n as usize).clamp(1024, 1024 * 1024))
                    .unwrap_or(262_144);
                let file_path_opt = parsed
                    .get("file_path")
                    .or_else(|| parsed.get("path_rel"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let diff_text = if let Some(rel_file) = file_path_opt {
                    let base_branch = target_wt
                        .as_ref()
                        .map(|w| w.base_branch.as_str())
                        .unwrap_or("");
                    mgr.capture_file_unified_diff(&target_path, base_branch, rel_file, max_bytes)
                        .unwrap_or_default()
                } else {
                    mgr.capture_unified_diff(&target_path, max_bytes)
                        .unwrap_or_default()
                };
                let (additions, deletions, files, file_stats) = match target_wt {
                    Some(w) => (w.additions, w.deletions, w.modified_files, w.file_stats),
                    None => {
                        let (_, _, default_br) = mgr.detect_git_metadata();
                        let mut ad_hoc = agent_kanban_core::models::WorktreeInfo {
                            branch: target_branch.clone(),
                            base_branch: default_br,
                            path: target_path.clone(),
                            additions: 0,
                            deletions: 0,
                            modified_files: Vec::new(),
                            file_stats: Vec::new(),
                            is_clean: true,
                        };
                        let _ = mgr.inspect_live_worktree(&mut ad_hoc);
                        (
                            ad_hoc.additions,
                            ad_hoc.deletions,
                            ad_hoc.modified_files,
                            ad_hoc.file_stats,
                        )
                    }
                };
                let files_json: Vec<String> = files
                    .iter()
                    .map(|f| format!("\"{}\"", escape_json_str(f)))
                    .collect();
                let stats_json: Vec<String> = file_stats
                    .iter()
                    .map(|fs| {
                        format!(
                            r#"{{"path":"{}","additions":{},"deletions":{},"status":"{}","uncommitted":{},"staged":{}}}"#,
                            escape_json_str(&fs.path),
                            fs.additions,
                            fs.deletions,
                            escape_json_str(&fs.status),
                            fs.uncommitted,
                            fs.staged
                        )
                    })
                    .collect();
                let escaped_diff = escape_json_str(&diff_text);
                format!(
                    r#"{{"status":"ok","branch":"{}","path":"{}","worktree_path":"{}","diff":"{}","unified_diff":"{}","additions":{},"deletions":{},"modified_files":[{}],"file_stats":[{}]}}"#,
                    escape_json_str(&target_branch),
                    escape_json_str(&target_path),
                    escape_json_str(&target_path),
                    escaped_diff,
                    escaped_diff,
                    additions,
                    deletions,
                    files_json.join(","),
                    stats_json.join(",")
                )
            }
            ("POST", "/api/worktree/open") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let path = parsed
                    .get("path")
                    .or_else(|| parsed.get("worktree_path"))
                    .or_else(|| parsed.get("url"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let app = parsed
                    .get("app")
                    .and_then(|v| v.as_str())
                    .unwrap_or("finder");
                let file_path = parsed
                    .get("file_path")
                    .or_else(|| parsed.get("rel_file"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let line = parsed
                    .get("line")
                    .and_then(|v| v.as_f64())
                    .filter(|&n| n > 0.0)
                    .map(|n| n as u32);

                if app == "external_browser" {
                    if path.starts_with("http://") || path.starts_with("https://") {
                        if !cfg!(test) {
                            let mut cmd = std::process::Command::new("open");
                            cmd.arg(path);
                            let _ = agent_kanban_core::run_command_bounded(
                                cmd,
                                std::time::Duration::from_secs(5),
                                64 * 1024,
                            );
                        }
                        return Some(format!(
                            r#"{{"status":"ok","path":"{}","target_path":"{}","message":"Opened URL in default browser"}}"#,
                            escape_json_str(path),
                            escape_json_str(path)
                        ));
                    }
                    return Some(r#"{"status":"error","error":"external_browser requires an http:// or https:// URL"}"#.to_string());
                }

                let resolved_path = if !path.is_empty() {
                    match Self::resolve_confined_base_dir(state, path) {
                        Ok(p) => p,
                        Err(e) => {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        }
                    }
                } else if !branch.is_empty() {
                    mgr.inspect_worktree_by_branch_or_path(branch)
                        .map(|w| w.path)
                        .unwrap_or_else(|| state.current_repo_path())
                } else {
                    state.current_repo_path()
                };

                match mgr.open_in_external_app_at(&resolved_path, app, file_path, line) {
                    Ok(msg) => format!(
                        r#"{{"status":"ok","path":"{}","target_path":"{}","message":"{}"}}"#,
                        escape_json_str(&resolved_path),
                        escape_json_str(&resolved_path),
                        escape_json_str(&msg)
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/worktree/commit") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                if let Some(missing) =
                    Self::missing_worktree_path(&parsed, &["worktree_path", "path"])
                {
                    return Some(Self::missing_worktree_error(&mgr, missing));
                }
                let branch_or_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| parsed.get("branch").and_then(|v| v.as_str()))
                    .unwrap_or_default();
                let message = parsed
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("chore: commit worktree session changes");

                let resolved_path = match mgr.inspect_worktree_by_branch_or_path(branch_or_path) {
                    Some(w) => w.path,
                    None => {
                        if !branch_or_path.is_empty() && std::path::Path::new(branch_or_path).exists()
                        {
                            match Self::resolve_confined_base_dir(state, branch_or_path) {
                                Ok(p) => p,
                                Err(e) => {
                                    return Some(format!(
                                        r#"{{"status":"error","error":"{}"}}"#,
                                        escape_json_str(&e)
                                    ));
                                }
                            }
                        } else {
                            state.current_repo_path()
                        }
                    }
                };

                match mgr.commit_worktree_changes(&resolved_path, message) {
                    Ok((hash, wt)) => format!(
                        r#"{{"status":"ok","commitHash":"{}","branch":"{}","path":"{}","is_clean":{}}}"#,
                        escape_json_str(&hash),
                        escape_json_str(&wt.branch),
                        escape_json_str(&wt.path),
                        wt.is_clean
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e.to_string())
                    ),
                }
            }
            ("POST", "/api/worktree/stage") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                if let Some(missing) =
                    Self::missing_worktree_path(&parsed, &["worktree_path", "path"])
                {
                    return Some(Self::missing_worktree_error(&mgr, missing));
                }
                let branch_or_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| parsed.get("branch").and_then(|v| v.as_str()))
                    .unwrap_or_default();
                let stage = parsed
                    .get("stage")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let mut paths: Vec<String> = parsed
                    .get("paths")
                    .and_then(|v| match v {
                        JsonValue::Array(arr) => Some(
                            arr.iter()
                                .filter_map(|item| item.as_str().map(|s| s.to_string()))
                                .collect::<Vec<_>>(),
                        ),
                        _ => None,
                    })
                    .unwrap_or_default();
                if paths.is_empty() {
                    if let Some(single) = parsed
                        .get("file_path")
                        .or_else(|| parsed.get("path_rel"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        paths.push(single.to_string());
                    }
                }
                let raw_dir = match mgr.inspect_worktree_by_branch_or_path(branch_or_path) {
                    Some(w) => w.path,
                    None if !branch_or_path.is_empty() && Path::new(branch_or_path).exists() => {
                        branch_or_path.to_string()
                    }
                    None => state.current_repo_path(),
                };
                let resolved_dir = match Self::resolve_confined_base_dir(state, &raw_dir) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                match mgr.stage_worktree_files(&resolved_dir, &paths, stage) {
                    Ok(()) => format!(
                        r#"{{"status":"ok","worktree_path":"{}","stage":{},"count":{}}}"#,
                        escape_json_str(&resolved_dir),
                        stage,
                        paths.len()
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/worktree/merge-check") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let (_, _, default_br) = mgr.detect_git_metadata();
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&default_br);
                match mgr.check_merge_conflicts(branch, base_branch) {
                    Ok(conflicts) => {
                        let conflicts_json: Vec<String> = conflicts
                            .iter()
                            .map(|c| format!("\"{}\"", escape_json_str(c)))
                            .collect();
                        format!(
                            r#"{{"status":"ok","branch":"{}","baseBranch":"{}","has_conflicts":{},"conflicts":[{}]}}"#,
                            escape_json_str(branch),
                            escape_json_str(base_branch),
                            !conflicts.is_empty(),
                            conflicts_json.join(",")
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/worktree/merge") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let (_, _, default_br) = mgr.detect_git_metadata();
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&default_br);

                if let Ok(conflicts) = mgr.check_merge_conflicts(branch, base_branch) {
                    if !conflicts.is_empty() {
                        let conflicts_json: Vec<String> = conflicts
                            .iter()
                            .map(|c| format!("\"{}\"", escape_json_str(c)))
                            .collect();
                        return Some(format!(
                            r#"{{"status":"error","error":"マージコンフリクトが検出されました ({})","has_conflicts":true,"conflicts":[{}]}}"#,
                            escape_json_str(&conflicts.join(", ")),
                            conflicts_json.join(",")
                        ));
                    }
                }

                match mgr.merge_worktree_branch(branch, base_branch) {
                    Ok(msg) => {
                        let active_repo = state.current_repo_path();
                        let repo_p = std::path::Path::new(&active_repo);
                        let mut rebuilt_bundle = false;
                        if repo_p.join("src-tauri/macos_window.swift").exists()
                            && repo_p.join("src/main.tsx").exists()
                            && repo_p.join("dist").exists()
                        {
                            let local_esbuild = repo_p.join("node_modules/.bin/esbuild");
                            let esbuild_bin = if local_esbuild.exists() {
                                local_esbuild.to_string_lossy().to_string()
                            } else if let Some(home) = agent_kanban_core::env_config::home_dir() {
                                let cached_esbuild = format!(
                                    "{}/.bun/install/cache/@esbuild/darwin-arm64@0.25.12@@@1/bin/esbuild",
                                    home
                                );
                                if std::path::Path::new(&cached_esbuild).exists() {
                                    cached_esbuild
                                } else {
                                    "esbuild".to_string()
                                }
                            } else {
                                "esbuild".to_string()
                            };
                            let mut cmd = std::process::Command::new(&esbuild_bin);
                            cmd.current_dir(repo_p).args([
                                "src/main.tsx",
                                "--bundle",
                                "--outfile=dist/bundle.js",
                                "--jsx=automatic",
                            ]);
                            if let Ok(out) = agent_kanban_core::run_command_bounded(
                                cmd,
                                std::time::Duration::from_secs(30),
                                256 * 1024,
                            ) {
                                if out.status.success() {
                                    rebuilt_bundle = true;
                                }
                            }
                        }
                        format!(
                            r#"{{"status":"ok","branch":"{}","baseBranch":"{}","message":"{}","rebuiltFrontendBundle":{}}}"#,
                            escape_json_str(branch),
                            escape_json_str(base_branch),
                            escape_json_str(&msg),
                            rebuilt_bundle
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e.to_string())
                    ),
                }
            }
            ("POST", "/api/worktree/create-pr") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let (_, _, default_br) = mgr.detect_git_metadata();
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&default_br);
                let title = parsed
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(branch);
                let pr_body = parsed
                    .get("body")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Created via Chiasma.");
                let worktree_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let issue_number = parsed
                    .get("issue_number")
                    .and_then(|v| v.as_u64())
                    .filter(|&n| n > 0);
                let effective_body = GitHubIssuesAdapter::append_closing_issue_ref(
                    pr_body,
                    issue_number,
                    branch,
                );

                match mgr.create_pull_request(
                    worktree_path,
                    branch,
                    base_branch,
                    title,
                    &effective_body,
                ) {
                    Ok(raw_url) => {
                        let (url, pr_number) =
                            GitHubIssuesAdapter::extract_pr_url_and_number(&raw_url);
                        let mut builder = JsonObjectBuilder::new()
                            .str("status", "ok")
                            .str("mode", "gh_pr")
                            .str("url", &url)
                            .str("branch", branch)
                            .str("baseBranch", base_branch);
                        if let Some(num) = pr_number {
                            builder = builder.num_u64("number", num);
                        } else {
                            builder = builder.val("number", JsonValue::Null);
                        }
                        builder.build_string()
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}","branch":"{}","baseBranch":"{}"}}"#,
                        escape_json_str(&e),
                        escape_json_str(branch),
                        escape_json_str(base_branch)
                    ),
                }
            }
            ("POST", "/api/worktree/remove") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let mut path = parsed
                    .get("path")
                    .or_else(|| parsed.get("worktree_path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let card_id = parsed
                    .get("card_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let keep_branch = parsed
                    .get("keep_branch")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false);
                let mut delete_branch = parsed
                    .get("delete_branch")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(!keep_branch);

                if path.is_empty() && !branch.is_empty() {
                    path = mgr
                        .inspect_worktree_by_branch_or_path(branch)
                        .map(|found| found.path)
                        .or_else(|| mgr.reclaimed_worktree_path(branch))
                        .unwrap_or_default();
                }
                if path.is_empty() && !card_id.is_empty() {
                    // Exact per-card match only; the branch is kept because it was inferred, not specified.
                    if let Some(found) = mgr.list_worktrees().into_iter().find(|w| {
                        agent_kanban_core::worktree::WorktreeManager::name_belongs_to_card(
                            &w.branch,
                            card_id,
                        ) || Path::new(&w.path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| {
                                agent_kanban_core::worktree::WorktreeManager::name_belongs_to_card(
                                    n,
                                    card_id,
                                )
                            })
                    }) {
                        path = found.path;
                        delete_branch = false;
                    }
                }
                if path.is_empty() {
                    return Some(r#"{"status":"ok","note":"no worktree on disk"}"#.to_string());
                }
                if let Some(removed) = Self::reclaimed_worktree_removal(&mgr, &path, delete_branch) {
                    return Some(removed);
                }
                match Self::resolve_confined_base_dir(state, &path) {
                    Ok(confined) => match mgr.remove_worktree_with_options(&confined, delete_branch) {
                        Ok(()) => r#"{"status":"ok"}"#.to_string(),
                        Err(e) => format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ),
                    },
                    Err(e) => {
                        let canon_candidate = Path::new(&path)
                            .parent()
                            .and_then(|p| std::fs::canonicalize(p).ok())
                            .and_then(|cp| {
                                Path::new(&path)
                                    .file_name()
                                    .map(|f| cp.join(f).to_string_lossy().to_string())
                            });
                        let stale_wt = mgr.list_worktrees().into_iter().find(|w| {
                            w.path == path
                                || canon_candidate.as_deref() == Some(w.path.as_str())
                                || (!branch.is_empty() && w.branch == branch)
                        });
                        let Some(stale) = stale_wt else {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        };
                        match mgr.remove_worktree_with_options(&stale.path, delete_branch) {
                            Ok(()) => r#"{"status":"ok","pruned":true}"#.to_string(),
                            Err(rm_err) => {
                                if !Path::new(&stale.path).exists()
                                    && mgr.list_worktrees().iter().all(|w| w.path != stale.path)
                                {
                                    if delete_branch
                                        && !stale.branch.is_empty()
                                        && stale.branch != "main"
                                        && stale.branch != "master"
                                    {
                                        let mut br_cmd = std::process::Command::new("git");
                                        br_cmd
                                            .env("GIT_CONFIG_GLOBAL", "/dev/null")
                                            .args(["branch", "-D", &stale.branch])
                                            .current_dir(state.current_repo_path());
                                        let _ = agent_kanban_core::run_command_bounded(
                                            br_cmd,
                                            std::time::Duration::from_secs(5),
                                            16 * 1024,
                                        );
                                    }
                                    r#"{"status":"ok","pruned":true}"#.to_string()
                                } else {
                                    format!(
                                        r#"{{"status":"error","error":"{}"}}"#,
                                        escape_json_str(&rm_err)
                                    )
                                }
                            }
                        }
                    }
                }
            }
            ("POST", "/api/worktree/discard-file") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                if let Some(missing) =
                    Self::missing_worktree_path(&parsed, &["worktree_path", "path"])
                {
                    return Some(Self::missing_worktree_error(&mgr, missing));
                }
                let branch_or_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| parsed.get("branch").and_then(|v| v.as_str()))
                    .unwrap_or_default();
                let file_path = parsed
                    .get("file_path")
                    .or_else(|| parsed.get("path_rel"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();

                let raw_dir = match mgr.inspect_worktree_by_branch_or_path(branch_or_path) {
                    Some(w) => w.path,
                    None if !branch_or_path.is_empty() && Path::new(branch_or_path).exists() => {
                        branch_or_path.to_string()
                    }
                    None => state.current_repo_path(),
                };
                let resolved_dir = match Self::resolve_confined_base_dir(state, &raw_dir) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                match mgr.discard_file_changes(&resolved_dir, file_path) {
                    Ok(wt) => {
                        let files_json: Vec<String> = wt
                            .modified_files
                            .iter()
                            .map(|f| format!("\"{}\"", escape_json_str(f)))
                            .collect();
                        let stats_json: Vec<String> = wt
                            .file_stats
                            .iter()
                            .map(|fs| {
                                format!(
                                    r#"{{"path":"{}","additions":{},"deletions":{},"status":"{}","uncommitted":{},"staged":{}}}"#,
                                    escape_json_str(&fs.path),
                                    fs.additions,
                                    fs.deletions,
                                    escape_json_str(&fs.status),
                                    fs.uncommitted,
                                    fs.staged
                                )
                            })
                            .collect();
                        format!(
                            r#"{{"status":"ok","branch":"{}","path":"{}","worktree_path":"{}","additions":{},"deletions":{},"modified_files":[{}],"file_stats":[{}],"is_clean":{}}}"#,
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.path),
                            escape_json_str(&wt.path),
                            wt.additions,
                            wt.deletions,
                            files_json.join(","),
                            stats_json.join(","),
                            wt.is_clean
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/worktree/pr-details") => {
                use agent_kanban_core::adapters::github::GitHubIssuesAdapter;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .unwrap_or_default();
                let worktree_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if branch.is_empty() || branch.starts_with('-') {
                    return Some(r#"{"status":"error","error":"invalid branch name"}"#.to_string());
                }
                let base_dir = match Self::resolve_confined_base_dir(state, worktree_path) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };
                let args = GitHubIssuesAdapter::build_pr_view_args(branch);
                let mut gh_cmd = std::process::Command::new("gh");
                gh_cmd.current_dir(&base_dir).args(&args);
                match agent_kanban_core::run_command_bounded(
                    gh_cmd,
                    std::time::Duration::from_secs(15),
                    512 * 1024,
                ) {
                    Ok(out) if out.status.success() => {
                        let raw = String::from_utf8_lossy(&out.stdout);
                        match GitHubIssuesAdapter::parse_pr_details_json(&raw) {
                            Ok(pr_json) => format!(r#"{{"status":"ok","pr":{}}}"#, pr_json),
                            Err(e) => format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ),
                        }
                    }
                    Ok(out) => {
                        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        let msg = if err.is_empty() {
                            format!("branch '{}' の PR が見つかりません", branch)
                        } else {
                            err
                        };
                        format!(
                            r#"{{"status":"not_found","error":"{}"}}"#,
                            escape_json_str(&msg)
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"not_found","error":"gh CLI unavailable: {}"}}"#,
                        escape_json_str(&e.to_string())
                    ),
                }
            }
            ("POST", "/api/worktree/pr-ready") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let branch = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let pr_num_val = parsed.get("prNumber").or_else(|| parsed.get("number"));
                let pr_number = match pr_num_val {
                    Some(v) if !matches!(v, JsonValue::Null) => {
                        match ga::validate_positive_number(v.as_u64(), "PR") {
                            Ok(n) => Some(n),
                            Err(err) => {
                                return Some(
                                    JsonObjectBuilder::new()
                                        .str("status", "error")
                                        .str("error", &err)
                                        .build_string(),
                                );
                            }
                        }
                    }
                    _ => None,
                };
                if pr_number.is_none()
                    && (branch.is_empty()
                        || branch.starts_with('-')
                        || branch.contains('\0')
                        || branch.chars().any(char::is_whitespace))
                {
                    return Some(r#"{"status":"error","error":"invalid branch name"}"#.to_string());
                }
                let repo_dir = state.current_repo_path();
                let mut gh_ok = false;
                let mut gh_msg = String::new();
                if std::path::Path::new(&repo_dir).exists() {
                    let mut gh_cmd = std::process::Command::new("gh");
                    if let Some(num) = pr_number {
                        let args = ga::build_pr_ready_args(num, false);
                        gh_cmd.args(&args).current_dir(&repo_dir);
                    } else {
                        gh_cmd.args(["pr", "ready", branch]).current_dir(&repo_dir);
                    }
                    if let Ok(out) = agent_kanban_core::run_command_bounded(
                        gh_cmd,
                        std::time::Duration::from_secs(15),
                        128 * 1024,
                    ) {
                        gh_ok = out.status.success();
                        gh_msg = String::from_utf8_lossy(if gh_ok {
                            &out.stdout
                        } else {
                            &out.stderr
                        })
                        .trim()
                        .to_string();
                    }
                }
                let mut out_builder = JsonObjectBuilder::new()
                    .str("status", "ok")
                    .bool_val("ghExecuted", gh_ok)
                    .str("branch", branch)
                    .str("message", &gh_msg);
                if let Some(num) = pr_number {
                    out_builder = out_builder.num_u64("prNumber", num);
                }
                out_builder.build_string()
            }
            ("POST", "/api/github/sync") => {
                let parsed_body = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let req_repo = parsed_body.get("repo_path").and_then(|v| v.as_str());
                let repo_dir = Self::resolve_allowed_repo_dir(state, req_repo);
                let requested_issue_numbers: Vec<u64> = parsed_body
                    .get("issueNumbers")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(JsonValue::as_u64)
                            .filter(|&n| n > 0)
                            .collect()
                    })
                    .unwrap_or_default();
                let requested_pr_numbers: Vec<u64> = parsed_body
                    .get("prNumbers")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(JsonValue::as_u64)
                            .filter(|&n| n > 0)
                            .take(200)
                            .collect()
                    })
                    .unwrap_or_default();
                let requested_branches: Vec<String> = parsed_body
                    .get("branches")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(JsonValue::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let requested_worktree_paths: Vec<String> = parsed_body
                    .get("worktreePaths")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(JsonValue::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let branch_history =
                    Self::collect_worktree_branch_history(state, &requested_worktree_paths);
                let mut requested_branches = requested_branches;
                for history in branch_history.values() {
                    for b in history {
                        if !requested_branches.contains(b) {
                            requested_branches.push(b.clone());
                        }
                    }
                }
                let mut synced_items: Vec<String> = Vec::new();
                let mut prs_json: Vec<String> = Vec::new();
                let mut issues_json: Vec<String> = Vec::new();
                let mut gh_available = false;

                // 1. Try `gh pr list` if available
                let mut gh_pr_cmd = std::process::Command::new("gh");
                gh_pr_cmd
                    .args([
                        "pr",
                        "list",
                        "--limit",
                        "10",
                        "--json",
                        "number,title,headRefName,state",
                    ])
                    .current_dir(&repo_dir);
                if let Ok(out) = agent_kanban_core::run_command_bounded(
                    gh_pr_cmd,
                    std::time::Duration::from_secs(15),
                    256 * 1024,
                ) {
                    if out.status.success() {
                        gh_available = true;
                        if let Ok(JsonValue::Array(arr)) =
                            JsonValue::parse(&String::from_utf8_lossy(&out.stdout))
                        {
                            for item in arr {
                                let num = item.get("number").and_then(|v| v.as_f64()).unwrap_or(0.0) as u32;
                                let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("PR");
                                let branch = item.get("headRefName").and_then(|v| v.as_str()).unwrap_or("main");
                                let pr_state = item.get("state").and_then(|v| v.as_str()).unwrap_or("OPEN");
                                if num > 0 {
                                    let entry = format!(
                                        "{{\"id\":\"gh-pr-{}\",\"number\":{},\"code\":\"#{}\",\"title\":\"{}\",\"branch\":\"{}\",\"state\":\"{}\",\"kind\":\"pr\"}}",
                                        num,
                                        num,
                                        num,
                                        escape_json_str(title),
                                        escape_json_str(branch),
                                        escape_json_str(pr_state)
                                    );
                                    prs_json.push(entry.clone());
                                    synced_items.push(entry);
                                }
                            }
                        }
                    }
                }

                // 2. Try `gh issue list` if available (plus `state=all` for requested issueNumbers)
                if requested_issue_numbers.is_empty() {
                    let (iss_ok, fetched_issues) =
                        Self::fetch_open_github_issues_json(&repo_dir, 25);
                    if iss_ok {
                        gh_available = true;
                        for entry in fetched_issues {
                            issues_json.push(entry.clone());
                            synced_items.push(entry);
                        }
                    }
                } else {
                    let requested_set: std::collections::HashSet<u64> =
                        requested_issue_numbers.iter().copied().collect();
                    let mut seen_numbers = std::collections::HashSet::new();
                    match Self::fetch_github_issues_entries(
                        &repo_dir, "all", None, None, 100,
                    ) {
                        Ok(entries) => {
                            gh_available = true;
                            let mut open_count = 0usize;
                            for (num, iss_state, entry) in entries {
                                let is_requested = requested_set.contains(&num);
                                let is_open = iss_state.eq_ignore_ascii_case("OPEN");
                                if is_requested || (is_open && open_count < 25) {
                                    if is_open && !is_requested {
                                        open_count += 1;
                                    }
                                    if seen_numbers.insert(num) {
                                        issues_json.push(entry.clone());
                                        synced_items.push(entry);
                                    }
                                }
                            }
                        }
                        Err((avail, _)) => {
                            if avail {
                                gh_available = true;
                            }
                        }
                    }
                    for num in requested_issue_numbers.into_iter().take(20) {
                        if seen_numbers.contains(&num) {
                            continue;
                        }
                        if let Ok(raw) = Self::fetch_github_issue_view_raw(&repo_dir, num) {
                            gh_available = true;
                            if let Ok((n, _, entry)) =
                                GitHubIssuesAdapter::parse_issue_summary_from_view(&raw)
                            {
                                if seen_numbers.insert(n) {
                                    issues_json.push(entry.clone());
                                    synced_items.push(entry);
                                }
                            }
                        }
                    }
                }

                // 3. Also inspect live Git worktrees and recent commits so local-first repos always sync real branches/items
                let mgr = state.current_worktree_mgr();
                for wt in mgr.list_worktrees() {
                    if !wt.branch.is_empty() && wt.branch != "main" && wt.branch != "master" {
                        let has_conflicts = mgr.has_unmerged_conflicts(&wt.path);
                        let entry = format!(
                            "{{\"id\":\"wt-{}\",\"code\":\"{}\",\"title\":\"Worktree: {}\",\"branch\":\"{}\",\"hasConflicts\":{},\"kind\":\"pr\"}}",
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.branch),
                            escape_json_str(&wt.branch),
                            has_conflicts
                        );
                        prs_json.push(entry.clone());
                        synced_items.push(entry);
                    }
                }

                if synced_items.is_empty() {
                    let mut git_log_cmd = std::process::Command::new("git");
                    git_log_cmd
                        .env("GIT_CONFIG_GLOBAL", "/dev/null")
                        .args(["log", "-n", "3", "--pretty=format:%h|%s"])
                        .current_dir(&repo_dir);
                    if let Ok(out) = agent_kanban_core::run_command_bounded(
                        git_log_cmd,
                        std::time::Duration::from_secs(5),
                        64 * 1024,
                    ) {
                        if out.status.success() {
                            for (idx, line) in String::from_utf8_lossy(&out.stdout).lines().enumerate() {
                                let mut parts = line.splitn(2, '|');
                                let hash = parts.next().unwrap_or("HEAD").trim();
                                let subj = parts.next().unwrap_or("Recent commit").trim();
                                let entry = format!(
                                    r#"{{"id":"commit-{}","code":"commit-{}","title":"{}","branch":"feat/sync-{}","kind":"commit"}}"#,
                                    escape_json_str(hash),
                                    escape_json_str(hash),
                                    escape_json_str(subj),
                                    idx + 1
                                );
                                prs_json.push(entry.clone());
                                synced_items.push(entry);
                            }
                        }
                    }
                }

                let pr_lookup = Self::fetch_prs_by_branch_map(
                    &repo_dir,
                    &requested_branches,
                    &requested_pr_numbers,
                );
                let history_json = JsonValue::Object(
                    branch_history
                        .into_iter()
                        .map(|(k, v)| {
                            (k, JsonValue::Array(v.into_iter().map(JsonValue::Str).collect()))
                        })
                        .collect(),
                );
                if pr_lookup.gh_ok {
                    gh_available = true;
                }

                format!(
                    r#"{{"status":"ok","ghAvailable":{},"count":{},"prs":[{}],"issues":[{}],"items":[{}],"prsByBranch":{},"prsByBranchAll":{},"prsByNumber":{},"worktreeBranchHistory":{}}}"#,
                    gh_available,
                    synced_items.len(),
                    prs_json.join(","),
                    issues_json.join(","),
                    synced_items.join(","),
                    pr_lookup.by_branch.to_json_string(),
                    pr_lookup.by_branch_all.to_json_string(),
                    pr_lookup.by_number.to_json_string(),
                    history_json.to_json_string()
                )
            }
            ("POST", "/api/worktree/commit-message") => {
                let mgr = state.current_worktree_mgr();
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let branch_or_path = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| parsed.get("branch").and_then(|v| v.as_str()))
                    .unwrap_or_default();
                let base_branch = parsed
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("main");
                let (default_lw_model, default_lw_effort) =
                    state.resolve_role_model(crate::subagents::ModelRole::Lightweight);
                let requested_model = parsed
                    .get("model")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty());
                let model_id = requested_model.unwrap_or(&default_lw_model);
                // The lightweight effort belongs to the lightweight model; another model keeps the old `low`.
                let effort = parsed
                    .get("effort")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(if requested_model.is_none() { &default_lw_effort } else { "low" });

                let raw_dir = if branch_or_path.is_empty() {
                    state.current_repo_path()
                } else {
                    match mgr.inspect_worktree_by_branch_or_path(branch_or_path) {
                        Some(w) => w.path,
                        None => branch_or_path.to_string(),
                    }
                };
                let resolved_dir = match Self::resolve_confined_base_dir(state, &raw_dir) {
                    Ok(p) => p,
                    Err(e) => {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                };

                let mut wt_info = mgr
                    .inspect_worktree_by_branch_or_path(&resolved_dir)
                    .unwrap_or_else(|| agent_kanban_core::models::WorktreeInfo {
                        branch: base_branch.to_string(),
                        base_branch: base_branch.to_string(),
                        path: resolved_dir.clone(),
                        additions: 0,
                        deletions: 0,
                        modified_files: Vec::new(),
                        file_stats: Vec::new(),
                        is_clean: true,
                    });
                let _ = mgr.inspect_live_worktree(&mut wt_info);
                let diff = mgr
                    .capture_unified_diff(&resolved_dir, 12 * 1024)
                    .unwrap_or_default();

                let mut llm_message: Option<String> = None;
                if !cfg!(test) && (!wt_info.modified_files.is_empty() || !diff.trim().is_empty()) {
                    let files_list = wt_info
                        .modified_files
                        .iter()
                        .take(25)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n");
                    let prompt = format!(
                        "Generate a single-line Conventional Commit message (`feat:`, `fix:`, `chore:`, `refactor:`, `docs:`, or `test:`) under 72 characters for the following Git changes. Output ONLY the commit message with no quotes, markdown, or explanation.\nBranch: {}\nBase: {}\nModified files:\n{}\n\nDiff (truncated):\n{}",
                        wt_info.branch, base_branch, files_list, diff
                    );
                    if let Some(raw_out) =
                        state.invoke_cli_llm_oneshot(model_id, effort, &prompt, &resolved_dir)
                    {
                        let cleaned = raw_out
                            .lines()
                            .map(|l| l.trim().trim_matches('`').trim_matches('"').trim())
                            .find(|l| !l.is_empty())
                            .unwrap_or_default()
                            .to_string();
                        if !cleaned.is_empty() {
                            llm_message = Some(
                                agent_kanban_core::truncate_utf8_bytes(&cleaned, 120).to_string(),
                            );
                        }
                    }
                }

                let (message, source) = if let Some(msg) = llm_message {
                    (msg, "llm")
                } else {
                    let files = &wt_info.modified_files;
                    let prefix = if wt_info.branch.starts_with("fix/")
                        || wt_info.branch.starts_with("bugfix/")
                    {
                        "fix"
                    } else if !files.is_empty()
                        && files.iter().all(|f| f.ends_with(".md") || f.starts_with("docs/"))
                    {
                        "docs"
                    } else if !files.is_empty()
                        && files.iter().all(|f| {
                            f.starts_with("tests/")
                                || f.contains(".test.")
                                || f.contains("_test.")
                        })
                    {
                        "test"
                    } else if wt_info.branch.starts_with("feat/")
                        || files.iter().any(|f| f.starts_with("src/") || f.starts_with("src-tauri/"))
                    {
                        "feat"
                    } else {
                        "chore"
                    };
                    let summary = if files.is_empty() {
                        format!("{prefix}: update workspace")
                    } else {
                        let names: Vec<String> = files
                            .iter()
                            .take(3)
                            .map(|f| {
                                Path::new(f)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(f.as_str())
                                    .to_string()
                            })
                            .collect();
                        if files.len() > 3 {
                            format!("{prefix}: update {} (+{} more)", names.join(", "), files.len() - 3)
                        } else {
                            format!("{prefix}: update {}", names.join(", "))
                        }
                    };
                    (summary, "heuristic")
                };

                format!(
                    r#"{{"status":"ok","message":"{}","source":"{}"}}"#,
                    escape_json_str(&message),
                    source
                )
            }
            ("POST", "/api/worktree/status") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let wt_arg = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let branch_arg = parsed
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let mgr = state.current_worktree_mgr();
                let (_, _, base_branch) = mgr.detect_git_metadata();
                let inspected = if !wt_arg.is_empty() {
                    mgr.inspect_worktree_by_branch_or_path(wt_arg)
                } else if !branch_arg.is_empty() {
                    mgr.inspect_worktree_by_branch_or_path(branch_arg)
                } else {
                    mgr.inspect_worktree_by_branch_or_path(&state.current_repo_path())
                };
                match inspected {
                    Some(wt) => {
                        let has_conflicts = mgr.has_unmerged_conflicts(&wt.path);
                        let files_json: Vec<String> = wt
                            .file_stats
                            .iter()
                            .map(|f| {
                                format!(
                                    r#"{{"path":"{}","status":"{}","additions":{},"deletions":{},"staged":{},"uncommitted":{}}}"#,
                                    escape_json_str(&f.path),
                                    escape_json_str(&f.status),
                                    f.additions,
                                    f.deletions,
                                    f.staged,
                                    f.uncommitted
                                )
                            })
                            .collect();
                        format!(
                            r#"{{"status":"ok","branch":"{}","baseBranch":"{}","worktreePath":"{}","additions":{},"deletions":{},"hasConflicts":{},"files":[{}]}}"#,
                            escape_json_str(&wt.branch),
                            escape_json_str(&base_branch),
                            escape_json_str(&wt.path),
                            wt.additions,
                            wt.deletions,
                            has_conflicts,
                            files_json.join(",")
                        )
                    }
                    None => format!(
                        r#"{{"status":"error","error":"worktree not found","baseBranch":"{}"}}"#,
                        escape_json_str(&base_branch)
                    ),
                }
            }
            ("POST", "/api/github/pr-checks") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let branch_in = parsed
                    .get("branch")
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let wt_in = parsed
                    .get("worktree_path")
                    .or_else(|| parsed.get("path"))
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let mgr = state.current_worktree_mgr();
                let (_, _, default_branch) = mgr.detect_git_metadata();
                let resolved_branch = branch_in
                    .map(str::to_string)
                    .or_else(|| {
                        wt_in.and_then(|p| {
                            mgr.inspect_worktree_by_branch_or_path(p)
                                .map(|w| w.branch)
                        })
                    })
                    .unwrap_or(default_branch);
                let repo_dir = state.current_repo_path();
                let mut cmd = std::process::Command::new("gh");
                cmd.args([
                    "pr",
                    "checks",
                    &resolved_branch,
                    "--json",
                    "name,state,bucket,link,workflow",
                ])
                .current_dir(&repo_dir);
                match agent_kanban_core::run_command_bounded(
                    cmd,
                    std::time::Duration::from_secs(15),
                    256 * 1024,
                ) {
                    Ok(out) if out.status.success() => {
                        let raw = String::from_utf8_lossy(&out.stdout);
                        let checks_arr = match JsonValue::parse(raw.trim()) {
                            Ok(JsonValue::Array(arr)) => arr,
                            _ => Vec::new(),
                        };
                        let mut passed_count = 0u64;
                        let mut failed_count = 0u64;
                        let mut pending_count = 0u64;
                        for item in &checks_arr {
                            match item.get("bucket").and_then(JsonValue::as_str).unwrap_or("") {
                                "pass" | "skipping" => passed_count += 1,
                                "fail" | "cancel" => failed_count += 1,
                                _ => pending_count += 1,
                            }
                        }
                        agent_kanban_core::json::JsonObjectBuilder::new()
                            .str("status", "ok")
                            .str("branch", &resolved_branch)
                            .bool_val("ghAvailable", true)
                            .num_u64("passedCount", passed_count)
                            .num_u64("failedCount", failed_count)
                            .num_u64("pendingCount", pending_count)
                            .val("checks", JsonValue::Array(checks_arr))
                            .build_string()
                    }
                    Ok(out) => {
                        let note = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        agent_kanban_core::json::JsonObjectBuilder::new()
                            .str("status", "ok")
                            .str("branch", &resolved_branch)
                            .bool_val("ghAvailable", false)
                            .val("checks", JsonValue::Array(Vec::new()))
                            .str("note", &note)
                            .build_string()
                    }
                    Err(err) => agent_kanban_core::json::JsonObjectBuilder::new()
                        .str("status", "ok")
                        .str("branch", &resolved_branch)
                        .bool_val("ghAvailable", false)
                        .val("checks", JsonValue::Array(Vec::new()))
                        .str("note", &err)
                        .build_string(),
                }
            }
            ("GET", "/api/github/issues") => {
                let req_repo = Self::extract_query_param(raw_target, "repo_path");
                let repo_dir = Self::resolve_allowed_repo_dir(state, req_repo.as_deref());
                Self::handle_github_issues_get(&repo_dir, raw_target)
            }
            ("GET", "/api/github/issue") => {
                let req_repo = Self::extract_query_param(raw_target, "repo_path");
                let repo_dir = Self::resolve_allowed_repo_dir(state, req_repo.as_deref());
                Self::handle_github_issue_get(&repo_dir, raw_target)
            }
            ("GET", "/api/github/prs") => {
                let req_repo = Self::extract_query_param(raw_target, "repo_path");
                let repo_dir = Self::resolve_allowed_repo_dir(state, req_repo.as_deref());
                Self::handle_github_prs_get(&repo_dir, raw_target)
            }
            ("GET", "/api/github/pr") => {
                let req_repo = Self::extract_query_param(raw_target, "repo_path");
                let repo_dir = Self::resolve_allowed_repo_dir(state, req_repo.as_deref());
                Self::handle_github_pr_get(&repo_dir, raw_target)
            }
            ("GET", "/api/github/pr-diff") => {
                let req_repo = Self::extract_query_param(raw_target, "repo_path");
                let repo_dir = Self::resolve_allowed_repo_dir(state, req_repo.as_deref());
                Self::handle_github_pr_diff_get(&repo_dir, raw_target)
            }
            ("GET", "/api/github/metadata") => {
                let req_repo = Self::extract_query_param(raw_target, "repo_path");
                let repo_dir = Self::resolve_allowed_repo_dir(state, req_repo.as_deref());
                let force_refresh = Self::is_refresh_requested(raw_target);
                Self::handle_github_metadata_get(&repo_dir, force_refresh)
            }
            ("POST", "/api/github/issue/state") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "Issue",
                    )
                    .map_err(|e| (true, e))?;
                    let action = parsed
                        .get("action")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("");
                    let reason = parsed.get("reason").and_then(JsonValue::as_str);
                    let args =
                        ga::build_issue_state_args(num, action, reason).map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(&repo_dir, &args, None, "Issue の状態変更に失敗しました")
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            ("POST", "/api/github/issue/edit") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "Issue",
                    )
                    .map_err(|e| (true, e))?;
                    let spec = ga::parse_edit_spec_from_json(&parsed).map_err(|e| (true, e))?;
                    let (args, stdin_body) =
                        ga::build_issue_edit_args(num, &spec).map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        stdin_body.as_deref(),
                        "Issue の編集に失敗しました",
                    )
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            ("POST", "/api/github/issue/comment") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "Issue",
                    )
                    .map_err(|e| (true, e))?;
                    let comment_body = parsed.get("body").and_then(JsonValue::as_str).unwrap_or("");
                    let (args, valid_body) =
                        ga::build_issue_comment_args(num, comment_body).map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        Some(&valid_body),
                        "Issue へのコメント送信に失敗しました",
                    )
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            ("POST", "/api/github/pr/state") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<Option<ga::BranchDeleteOutcome>, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "PR",
                    )
                    .map_err(|e| (true, e))?;
                    let action = parsed
                        .get("action")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("");
                    let delete_branch = parsed
                        .get("deleteBranch")
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(false);
                    let args = ga::build_pr_state_args(num, action).map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        None,
                        "PR の状態変更に失敗しました",
                    )?;
                    let outcome = if action.trim() == "close" && delete_branch {
                        Some(Self::delete_pr_remote_branch_safely(&repo_dir, num))
                    } else {
                        None
                    };
                    Ok(outcome)
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_pr_action_result_json(res)
            }
            ("POST", "/api/github/pr/merge") => Self::handle_github_pr_merge(state, body),
            ("POST", "/api/github/pr/ready") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "PR",
                    )
                    .map_err(|e| (true, e))?;
                    let draft = parsed
                        .get("draft")
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(false);
                    let args = ga::build_pr_ready_args(num, draft);
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        None,
                        "PR の Draft 切り替えに失敗しました",
                    )
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            ("POST", "/api/github/pr/review") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "PR",
                    )
                    .map_err(|e| (true, e))?;
                    let event = parsed.get("event").and_then(JsonValue::as_str).unwrap_or("");
                    let rev_body = parsed.get("body").and_then(JsonValue::as_str);
                    let pr_author = parsed.get("prAuthor").and_then(JsonValue::as_str);
                    let viewer_login = if matches!(event.trim(), "approve" | "request_changes") {
                        Self::run_gh_mutation_checked(
                            &repo_dir,
                            &ga::build_current_user_api_args(),
                            None,
                            "",
                        )
                        .ok()
                        .and_then(|raw| ga::parse_user_login_json(&raw))
                    } else {
                        None
                    };
                    let (args, stdin_body) = ga::build_pr_review_args(
                        num,
                        event,
                        rev_body,
                        viewer_login.as_deref(),
                        pr_author,
                    )
                    .map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        stdin_body.as_deref(),
                        "PR レビューの送信に失敗しました",
                    )
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            ("POST", "/api/github/pr/edit") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "PR",
                    )
                    .map_err(|e| (true, e))?;
                    let pr_author = parsed.get("prAuthor").and_then(JsonValue::as_str);
                    let spec = ga::parse_edit_spec_from_json(&parsed).map_err(|e| (true, e))?;
                    let (args, stdin_body) =
                        ga::build_pr_edit_args(num, &spec, pr_author).map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        stdin_body.as_deref(),
                        "PR の編集に失敗しました",
                    )
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            ("POST", "/api/github/pr/comment") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let num = ga::validate_positive_number(
                        parsed.get("number").and_then(JsonValue::as_u64),
                        "PR",
                    )
                    .map_err(|e| (true, e))?;
                    let comment_body = parsed.get("body").and_then(JsonValue::as_str).unwrap_or("");
                    let (args, valid_body) =
                        ga::build_pr_comment_args(num, comment_body).map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        Some(&valid_body),
                        "PR へのコメント送信に失敗しました",
                    )
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            ("POST", "/api/github/project-item") => {
                use agent_kanban_core::adapters::github_actions as ga;
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let repo_dir = Self::resolve_allowed_repo_dir(
                    state,
                    parsed.get("repo_path").and_then(JsonValue::as_str),
                );
                let res = (|| -> Result<String, (bool, String)> {
                    let action = parsed
                        .get("action")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("");
                    let project_number = ga::validate_positive_number(
                        parsed.get("projectNumber").and_then(JsonValue::as_u64),
                        "Project",
                    )
                    .map_err(|e| (true, e))?;
                    let owner = parsed
                        .get("owner")
                        .and_then(JsonValue::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string)
                        .or_else(|| Self::resolve_repo_owner_for_projects(&repo_dir))
                        .unwrap_or_default();
                    let url = parsed.get("url").and_then(JsonValue::as_str);
                    let item_id = parsed.get("itemId").and_then(JsonValue::as_str);
                    let args = ga::build_project_item_args(
                        action,
                        project_number,
                        &owner,
                        url,
                        item_id,
                    )
                    .map_err(|e| (true, e))?;
                    Self::run_gh_mutation_checked(
                        &repo_dir,
                        &args,
                        None,
                        "GitHub Project の更新に失敗しました",
                    )
                })();
                if res.is_ok() {
                    github_cache::invalidate_repo(&repo_dir);
                }
                Self::gh_action_result_json(res)
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::LocalBridgeServer;
    use agent_kanban_core::BoundedCommandOutput;
    use std::process::ExitStatus;

    #[cfg(unix)]
    fn exit_status_from_code(code: i32) -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(code << 8)
    }

    #[cfg(windows)]
    fn exit_status_from_code(code: u32) -> ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code)
    }

    #[test]
    fn test_evaluate_gh_issue_list_output_reports_truncation_error() {
        let out = BoundedCommandOutput {
            status: exit_status_from_code(0),
            stdout: b"[]".to_vec(),
            stderr: Vec::new(),
            stdout_truncated: true,
            stderr_truncated: false,
        };
        let err = LocalBridgeServer::evaluate_gh_issue_list_output(&out)
            .expect_err("truncated stdout must return an error");
        assert!(err.0);
        assert!(err.1.contains("512KB"));
    }

    #[test]
    fn test_evaluate_gh_issue_list_output_reports_json_parse_error() {
        let out = BoundedCommandOutput {
            status: exit_status_from_code(0),
            stdout: b"{not-valid-array".to_vec(),
            stderr: Vec::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        let err = LocalBridgeServer::evaluate_gh_issue_list_output(&out)
            .expect_err("invalid JSON must return an error");
        assert!(err.0);
        assert!(err.1.contains("JSON"));
    }

    #[test]
    fn test_evaluate_gh_issue_list_output_propagates_stderr_on_failure() {
        let out = BoundedCommandOutput {
            status: exit_status_from_code(1),
            stdout: Vec::new(),
            stderr: b"HTTP 502: Bad Gateway from GitHub API".to_vec(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        let err = LocalBridgeServer::evaluate_gh_issue_list_output(&out)
            .expect_err("non-zero exit must return an error");
        assert!(err.0);
        assert!(err.1.contains("HTTP 502: Bad Gateway from GitHub API"));

        let auth_out = BoundedCommandOutput {
            status: exit_status_from_code(1),
            stdout: Vec::new(),
            stderr: b"You are not logged into any GitHub hosts.".to_vec(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        let auth_err = LocalBridgeServer::evaluate_gh_issue_list_output(&auth_out)
            .expect_err("unauthenticated error must return gh_available=false");
        assert!(!auth_err.0);
        assert!(auth_err.1.contains("not logged"));
    }

    #[test]
    fn test_evaluate_gh_pr_diff_output_handles_truncated_and_errors() {
        let ok_truncated = BoundedCommandOutput {
            status: exit_status_from_code(0),
            stdout: b"diff --git a/foo.rs b/foo.rs\n+hi".to_vec(),
            stderr: Vec::new(),
            stdout_truncated: true,
            stderr_truncated: false,
        };
        let (diff, truncated) =
            LocalBridgeServer::evaluate_gh_pr_diff_output(&ok_truncated, 25)
                .expect("truncated diff still succeeds with flag");
        assert!(truncated);
        assert!(diff.contains("foo.rs"));

        let auth_out = BoundedCommandOutput {
            status: exit_status_from_code(1),
            stdout: Vec::new(),
            stderr: b"You are not logged into any GitHub hosts.".to_vec(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        let err = LocalBridgeServer::evaluate_gh_pr_diff_output(&auth_out, 25)
            .expect_err("unauthenticated error must return gh_available=false");
        assert!(!err.0);
    }

    #[test]
    fn test_metadata_get_skips_server_cache_when_incomplete_or_scope_missing() {
        use super::super::github_cache;
        use agent_kanban_core::json::JsonValue;

        let repo_partial = "/tmp/test-metadata-partial";
        github_cache::invalidate_repo(repo_partial);

        // One gh command fails -> metadataComplete must be false and not cached
        let resp_partial = LocalBridgeServer::handle_github_metadata_get_with(
            repo_partial,
            false,
            |args| {
                if args.first().is_some_and(|a| a == "label") {
                    Err((true, "rate limited".to_string()))
                } else if args.iter().any(|a| a == "user") {
                    Ok(r#"{"login":"alice"}"#.to_string())
                } else {
                    Ok("[]".to_string())
                }
            },
        );
        let json_partial = JsonValue::parse(&resp_partial).expect("valid json");
        assert_eq!(
            json_partial.get("metadataComplete").and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            github_cache::get_cached(&format!("metadata:{repo_partial}")),
            None
        );

        // All gh commands succeed -> metadataComplete must be true and cached
        let resp_ok = LocalBridgeServer::handle_github_metadata_get_with(
            repo_partial,
            false,
            |args| {
                if args.iter().any(|a| a == "user") {
                    Ok(r#"{"login":"alice"}"#.to_string())
                } else {
                    Ok("[]".to_string())
                }
            },
        );
        let json_ok = JsonValue::parse(&resp_ok).expect("valid json");
        assert_eq!(
            json_ok.get("metadataComplete").and_then(JsonValue::as_bool),
            Some(true)
        );
        assert!(github_cache::get_cached(&format!("metadata:{repo_partial}")).is_some());
        github_cache::invalidate_repo(repo_partial);
    }

    #[test]
    fn test_issues_get_does_not_refresh_cached_counts_expiry_on_cache_read() {
        use super::super::github_cache;

        let repo = "/tmp/test-issues-counts-no-refresh";
        github_cache::invalidate_repo(repo);

        // First call (state=open) fetches counts -> stores counts in cache
        let _ = LocalBridgeServer::handle_github_issues_get_with(
            repo,
            "/api/github/issues?state=open&limit=50",
            |_, _, _, _| Ok(vec![(1, "OPEN".to_string(), r#"{"number":1}"#.to_string())]),
            || Some((10, 5)),
        );
        let first_expiry = github_cache::get_cached_counts_expires_at_for_test(repo)
            .expect("counts should be cached after first fetch");

        std::thread::sleep(std::time::Duration::from_millis(15));

        // Second call with different filter (state=closed) reads cached_counts without re-fetching;
        // it must NOT call put_cached_counts (expiry must remain identical).
        let resp_closed = LocalBridgeServer::handle_github_issues_get_with(
            repo,
            "/api/github/issues?state=closed&limit=50",
            |_, _, _, _| Ok(vec![(2, "CLOSED".to_string(), r#"{"number":2}"#.to_string())]),
            || panic!("fetch_counts must not be called when cached_counts exists"),
        );
        assert!(resp_closed.contains(r#""counts":{"open":10,"closed":5}"#));
        let second_expiry = github_cache::get_cached_counts_expires_at_for_test(repo)
            .expect("counts should still be cached");
        assert_eq!(
            first_expiry, second_expiry,
            "reading cached counts must not extend its TTL"
        );
        github_cache::invalidate_repo(repo);
    }
}
