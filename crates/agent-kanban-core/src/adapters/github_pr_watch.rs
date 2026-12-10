//! Pure argument builders and JSON parsers for per-session PR auto-handling (snapshot, update-branch).
//! Process execution and caching live in `src-tauri/src/server/pr_watch_routes.rs`.

use super::github::GitHubIssuesAdapter;
use super::github_actions::validate_git_sha;
use crate::json::{JsonObjectBuilder, JsonValue};

/// Maximum characters kept for one review comment / review body.
pub const MAX_COMMENT_CHARS: usize = 4_000;
/// Maximum bytes kept from the end of a failed CI log.
pub const MAX_LOG_TAIL_BYTES: usize = 8 * 1024;

const SNAPSHOT_VIEW_FIELDS: &str = "number,url,state,isDraft,isCrossRepository,headRefName,headRefOid,baseRefName,mergeable,mergeStateStatus,reviewDecision,statusCheckRollup,reviews";

const REVIEW_THREADS_QUERY: &str = "query($owner:String!,$repo:String!,$number:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$number){reviewThreads(first:100){nodes{id isResolved isOutdated path line comments(first:20){nodes{id author{login} authorAssociation body url createdAt}}}}}}}";

/// `gh pr view <n> --json ...` for the snapshot's basic info, checks and reviews.
pub fn build_snapshot_view_args(number: u64) -> Vec<String> {
    vec![
        "pr".into(),
        "view".into(),
        number.to_string(),
        "--json".into(),
        SNAPSHOT_VIEW_FIELDS.into(),
    ]
}

/// `gh api graphql` for inline review threads (`{owner}`/`{repo}` are filled by gh).
pub fn build_review_threads_args(number: u64) -> Vec<String> {
    vec![
        "api".into(),
        "graphql".into(),
        "-f".into(),
        format!("query={REVIEW_THREADS_QUERY}"),
        "-F".into(),
        "owner={owner}".into(),
        "-F".into(),
        "repo={repo}".into(),
        "-F".into(),
        format!("number={number}"),
    ]
}

/// `gh repo view --json ...` for the merge methods the repository allows.
pub fn build_repo_merge_methods_args() -> Vec<String> {
    vec![
        "repo".into(),
        "view".into(),
        "--json".into(),
        "squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed".into(),
    ]
}

/// `gh run view <id> --log-failed` for a failed Actions run.
pub fn build_run_log_failed_args(run_id: u64) -> Vec<String> {
    vec![
        "run".into(),
        "view".into(),
        run_id.to_string(),
        "--log-failed".into(),
    ]
}

/// REST `pulls/{n}/update-branch`, guarded by the head SHA the caller observed.
pub fn build_update_branch_args(number: u64, expected_head_sha: &str) -> Result<Vec<String>, String> {
    if number == 0 {
        return Err("有効な PR 番号を指定してください".into());
    }
    let sha = validate_git_sha(expected_head_sha.trim())?;
    Ok(vec![
        "api".into(),
        "-X".into(),
        "PUT".into(),
        format!("repos/{{owner}}/{{repo}}/pulls/{number}/update-branch"),
        "-f".into(),
        format!("expected_head_sha={sha}"),
    ])
}

/// Extracts the Actions run ID from a check `detailsUrl` (`.../actions/runs/<id>[/job/<id>]`).
pub fn parse_actions_run_id(details_url: &str) -> Option<u64> {
    let rest = details_url.split("/actions/runs/").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|&n| n > 0)
}

/// Keeps the last `max_bytes` of `s`, snapping forward to a UTF-8 char boundary.
pub fn tail_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => s[..idx].to_string(),
        None => s.to_string(),
    }
}

/// Reads `squash` / `merge` / `rebase` permissions from `gh repo view --json` output.
pub fn parse_allowed_merge_methods(raw_json: &str) -> Result<Vec<&'static str>, String> {
    let root = JsonValue::parse(raw_json)?;
    let flag = |k: &str| root.get(k).and_then(JsonValue::as_bool).unwrap_or(false);
    let mut out = Vec::new();
    if flag("squashMergeAllowed") {
        out.push("squash");
    }
    if flag("mergeCommitAllowed") {
        out.push("merge");
    }
    if flag("rebaseMergeAllowed") {
        out.push("rebase");
    }
    Ok(out)
}

fn str_of<'a>(v: &'a JsonValue, key: &str) -> &'a str {
    v.get(key).and_then(JsonValue::as_str).unwrap_or("")
}

fn enum_or(v: &str, allowed: &[&'static str], fallback: &'static str) -> &'static str {
    allowed.iter().copied().find(|a| *a == v).unwrap_or(fallback)
}

fn string_val(s: &str) -> JsonValue {
    JsonValue::Str(s.to_string())
}

/// Unresolved review threads only. Comment bodies are cut to `MAX_COMMENT_CHARS`.
pub fn parse_unresolved_review_threads(raw_json: &str) -> Result<Vec<JsonValue>, String> {
    let root = JsonValue::parse(raw_json)?;
    if let Some(errors) = root.get("errors").and_then(JsonValue::as_array) {
        if !errors.is_empty() {
            let msg = errors
                .first()
                .map(|e| str_of(e, "message"))
                .unwrap_or("unknown error");
            return Err(format!("reviewThreads の取得に失敗しました: {msg}"));
        }
    }
    let nodes = root
        .pointer("/data/repository/pullRequest/reviewThreads/nodes")
        .and_then(JsonValue::as_array)
        .ok_or("reviewThreads が応答に含まれていません")?;
    let mut out = Vec::new();
    for t in nodes {
        if t.get("isResolved").and_then(JsonValue::as_bool) != Some(false) {
            continue;
        }
        let comments: Vec<JsonValue> = t
            .pointer("/comments/nodes")
            .and_then(JsonValue::as_array)
            .unwrap_or(&[])
            .iter()
            .map(|c| {
                JsonObjectBuilder::new()
                    .str("id", str_of(c, "id"))
                    .str(
                        "author",
                        c.pointer("/author/login")
                            .and_then(JsonValue::as_str)
                            .unwrap_or(""),
                    )
                    .str("authorAssociation", str_of(c, "authorAssociation"))
                    .str("body", &truncate_chars(str_of(c, "body"), MAX_COMMENT_CHARS))
                    .str("url", str_of(c, "url"))
                    .str("createdAt", str_of(c, "createdAt"))
                    .build()
            })
            .collect();
        let line = t
            .get("line")
            .and_then(JsonValue::as_u64)
            .map_or(JsonValue::Null, JsonValue::Uint);
        out.push(
            JsonObjectBuilder::new()
                .str("id", str_of(t, "id"))
                .bool_val(
                    "isOutdated",
                    t.get("isOutdated").and_then(JsonValue::as_bool).unwrap_or(false),
                )
                .str("path", str_of(t, "path"))
                .val("line", line)
                .val("comments", JsonValue::Array(comments))
                .build(),
        );
    }
    Ok(out)
}

/// Latest effective CHANGES_REQUESTED review per author (a later approval/other review supersedes it).
pub fn parse_changes_requested_reviews(view: &JsonValue) -> Vec<JsonValue> {
    let reviews = view
        .get("reviews")
        .and_then(JsonValue::as_array)
        .unwrap_or(&[]);
    let mut latest: Vec<(&str, &JsonValue)> = Vec::new();
    for r in reviews {
        let state = str_of(r, "state");
        if !matches!(state, "CHANGES_REQUESTED" | "APPROVED" | "DISMISSED") {
            continue;
        }
        let author = r.pointer("/author/login").and_then(JsonValue::as_str).unwrap_or("");
        let at = str_of(r, "submittedAt");
        match latest.iter_mut().find(|(a, _)| *a == author) {
            Some(slot) => {
                if str_of(slot.1, "submittedAt") <= at {
                    slot.1 = r;
                }
            }
            None => latest.push((author, r)),
        }
    }
    latest
        .into_iter()
        .filter(|(_, r)| str_of(r, "state") == "CHANGES_REQUESTED")
        .map(|(author, r)| {
            JsonObjectBuilder::new()
                .str("id", str_of(r, "id"))
                .str("author", author)
                .str("authorAssociation", str_of(r, "authorAssociation"))
                .str("body", &truncate_chars(str_of(r, "body"), MAX_COMMENT_CHARS))
                .str("submittedAt", str_of(r, "submittedAt"))
                .build()
        })
        .collect()
}

/// Builds the `checks` object. `log_tail` maps a failing check's `detailsUrl` to its log tail
/// (return an empty string when unavailable).
pub fn build_checks_value(view: &JsonValue, log_tail: &mut dyn FnMut(&str) -> String) -> JsonValue {
    let rollup = view
        .get("statusCheckRollup")
        .and_then(JsonValue::as_array)
        .unwrap_or(&[]);
    let state = if rollup.is_empty() {
        "none".to_string()
    } else {
        GitHubIssuesAdapter::derive_ci_state(view, false)
    };
    let mut pending = 0u64;
    let mut failing = Vec::new();
    for chk in rollup {
        let single = JsonObjectBuilder::new()
            .val("statusCheckRollup", JsonValue::Array(vec![chk.clone()]))
            .build();
        match GitHubIssuesAdapter::derive_ci_state(&single, false).as_str() {
            "pending" => pending += 1,
            "failure" => {
                let name = chk
                    .get("name")
                    .or_else(|| chk.get("context"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("check");
                let url = chk
                    .get("detailsUrl")
                    .or_else(|| chk.get("targetUrl"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let tail = log_tail(url);
                failing.push(
                    JsonObjectBuilder::new()
                        .str("name", name)
                        .str("detailsUrl", url)
                        .str("logTail", tail_utf8_bytes(&tail, MAX_LOG_TAIL_BYTES))
                        .build(),
                );
            }
            _ => {}
        }
    }
    JsonObjectBuilder::new()
        .str("state", &state)
        .num_u64("pendingCount", pending)
        .val("failing", JsonValue::Array(failing))
        .build()
}

/// Assembles the `pr` object of the snapshot response from raw `gh` outputs.
pub fn build_snapshot_pr(
    view_json: &str,
    threads_json: &str,
    allowed_merge_methods: &[&str],
    log_tail: &mut dyn FnMut(&str) -> String,
) -> Result<JsonValue, String> {
    let view = JsonValue::parse(view_json)?;
    let number = view.get("number").and_then(JsonValue::as_u64).unwrap_or(0);
    if number == 0 {
        return Err("PR number missing in gh pr view response".into());
    }
    let threads = parse_unresolved_review_threads(threads_json)?;
    let b = |k: &str| view.get(k).and_then(JsonValue::as_bool).unwrap_or(false);
    let state = enum_or(str_of(&view, "state"), &["OPEN", "MERGED", "CLOSED"], "OPEN");
    let mergeable = enum_or(
        str_of(&view, "mergeable"),
        &["MERGEABLE", "CONFLICTING"],
        "UNKNOWN",
    );
    let merge_state = enum_or(
        str_of(&view, "mergeStateStatus"),
        &["CLEAN", "BEHIND", "BLOCKED", "DIRTY", "DRAFT", "HAS_HOOKS", "UNSTABLE"],
        "UNKNOWN",
    );
    let decision = enum_or(
        str_of(&view, "reviewDecision"),
        &["APPROVED", "CHANGES_REQUESTED", "REVIEW_REQUIRED"],
        "",
    );
    Ok(JsonObjectBuilder::new()
        .num_u64("number", number)
        .str("url", str_of(&view, "url"))
        .str("state", state)
        .bool_val("isDraft", b("isDraft"))
        .bool_val("isCrossRepository", b("isCrossRepository"))
        .str("headRefName", str_of(&view, "headRefName"))
        .str("headRefOid", str_of(&view, "headRefOid"))
        .str("baseRefName", str_of(&view, "baseRefName"))
        .str("mergeable", mergeable)
        .str("mergeStateStatus", merge_state)
        .str("reviewDecision", decision)
        .val("checks", build_checks_value(&view, log_tail))
        .val("reviewThreads", JsonValue::Array(threads))
        .val(
            "changesRequestedReviews",
            JsonValue::Array(parse_changes_requested_reviews(&view)),
        )
        .val(
            "allowedMergeMethods",
            JsonValue::Array(allowed_merge_methods.iter().map(|m| string_val(m)).collect()),
        )
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: &str = r#"{
      "number": 7, "url": "https://github.com/o/r/pull/7", "state": "OPEN",
      "isDraft": false, "isCrossRepository": false, "headRefName": "feat/x",
      "headRefOid": "abc1234def", "baseRefName": "main", "mergeable": "CONFLICTING",
      "mergeStateStatus": "DIRTY", "reviewDecision": "CHANGES_REQUESTED",
      "statusCheckRollup": [
        {"name":"build","status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://github.com/o/r/actions/runs/123/job/9"},
        {"name":"lint","status":"IN_PROGRESS","conclusion":"","detailsUrl":"https://github.com/o/r/actions/runs/124/job/1"},
        {"name":"ok","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"x"}
      ],
      "reviews": [
        {"id":"R1","author":{"login":"alice"},"authorAssociation":"MEMBER","state":"CHANGES_REQUESTED","body":"fix","submittedAt":"2026-12-01T00:00:00Z"},
        {"id":"R2","author":{"login":"bob"},"authorAssociation":"MEMBER","state":"CHANGES_REQUESTED","body":"bob","submittedAt":"2026-12-01T00:00:00Z"},
        {"id":"R3","author":{"login":"bob"},"authorAssociation":"MEMBER","state":"APPROVED","body":"","submittedAt":"2026-12-02T00:00:00Z"},
        {"id":"R4","author":{"login":"alice"},"authorAssociation":"MEMBER","state":"COMMENTED","body":"c","submittedAt":"2026-12-03T00:00:00Z"}
      ]
    }"#;

    fn threads(body: &str) -> String {
        format!(
            r#"{{"data":{{"repository":{{"pullRequest":{{"reviewThreads":{{"nodes":[
              {{"id":"T1","isResolved":false,"isOutdated":true,"path":"a.rs","line":null,"comments":{{"nodes":[
                {{"id":"C1","author":{{"login":"alice"}},"authorAssociation":"OWNER","body":"{body}","url":"u","createdAt":"t"}}]}}}},
              {{"id":"T2","isResolved":true,"isOutdated":false,"path":"b.rs","line":3,"comments":{{"nodes":[]}}}},
              {{"id":"T3","isResolved":false,"isOutdated":false,"path":"c.rs","line":9,"comments":{{"nodes":[
                {{"id":"C3","author":null,"authorAssociation":"NONE","body":"x","url":"u3","createdAt":"t3"}}]}}}}
            ]}}}}}}}}}}"#
        )
    }

    #[test]
    fn unresolved_threads_only_and_body_truncated() {
        let long = "あ".repeat(MAX_COMMENT_CHARS + 50);
        let out = parse_unresolved_review_threads(&threads(&long)).expect("threads");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].get("id").and_then(JsonValue::as_str), Some("T1"));
        assert_eq!(out[0].get("line"), Some(&JsonValue::Null));
        let body = out[0].pointer("/comments").and_then(JsonValue::as_array).expect("c")[0]
            .get("body")
            .and_then(JsonValue::as_str)
            .expect("body")
            .to_string();
        assert_eq!(body.chars().count(), MAX_COMMENT_CHARS);
        assert_eq!(out[1].get("line").and_then(JsonValue::as_u64), Some(9));
        let c3 = &out[1].get("comments").and_then(JsonValue::as_array).expect("c")[0];
        assert_eq!(c3.get("author").and_then(JsonValue::as_str), Some(""));
    }

    #[test]
    fn graphql_errors_and_missing_nodes_are_errors() {
        assert!(parse_unresolved_review_threads(r#"{"errors":[{"message":"boom"}]}"#)
            .expect_err("errors")
            .contains("boom"));
        assert!(parse_unresolved_review_threads(r#"{"data":{}}"#).is_err());
    }

    #[test]
    fn snapshot_maps_states_checks_and_reviews() {
        let mut asked = Vec::new();
        let pr = build_snapshot_pr(VIEW, &threads("hi"), &["squash", "merge"], &mut |u| {
            asked.push(u.to_string());
            "log".to_string()
        })
        .expect("snapshot");
        assert_eq!(pr.get("mergeStateStatus").and_then(JsonValue::as_str), Some("DIRTY"));
        assert_eq!(pr.get("mergeable").and_then(JsonValue::as_str), Some("CONFLICTING"));
        assert_eq!(pr.get("headRefOid").and_then(JsonValue::as_str), Some("abc1234def"));
        let checks = pr.get("checks").expect("checks");
        assert_eq!(checks.get("state").and_then(JsonValue::as_str), Some("failure"));
        assert_eq!(checks.get("pendingCount").and_then(JsonValue::as_u64), Some(1));
        let failing = checks.get("failing").and_then(JsonValue::as_array).expect("failing");
        assert_eq!(failing.len(), 1);
        assert_eq!(failing[0].get("logTail").and_then(JsonValue::as_str), Some("log"));
        assert_eq!(asked, vec!["https://github.com/o/r/actions/runs/123/job/9"]);
        // alice's CHANGES_REQUESTED is superseded by nothing relevant (COMMENTED ignored); bob approved later.
        let reviews = pr
            .get("changesRequestedReviews")
            .and_then(JsonValue::as_array)
            .expect("reviews");
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].get("id").and_then(JsonValue::as_str), Some("R1"));
        assert_eq!(
            pr.get("allowedMergeMethods").and_then(JsonValue::as_array).map(<[JsonValue]>::len),
            Some(2)
        );
    }

    #[test]
    fn no_checks_is_none_and_unknown_enums_fall_back() {
        let view = r#"{"number":2,"state":"WEIRD","mergeable":"???","mergeStateStatus":"NEW","statusCheckRollup":[]}"#;
        let pr = build_snapshot_pr(view, &threads("x"), &[], &mut |_| String::new()).expect("pr");
        assert_eq!(pr.pointer("/checks/state").and_then(JsonValue::as_str), Some("none"));
        assert_eq!(pr.get("state").and_then(JsonValue::as_str), Some("OPEN"));
        assert_eq!(pr.get("mergeable").and_then(JsonValue::as_str), Some("UNKNOWN"));
        assert_eq!(pr.get("mergeStateStatus").and_then(JsonValue::as_str), Some("UNKNOWN"));
        assert_eq!(pr.get("reviewDecision").and_then(JsonValue::as_str), Some(""));
        let missing = r#"{"number":3}"#;
        let pr = build_snapshot_pr(missing, &threads("x"), &[], &mut |_| String::new()).expect("pr");
        assert_eq!(pr.pointer("/checks/state").and_then(JsonValue::as_str), Some("none"));
    }

    #[test]
    fn log_tail_is_capped_to_8kb_on_char_boundary() {
        let big = "ログ".repeat(MAX_LOG_TAIL_BYTES);
        let tail = tail_utf8_bytes(&big, MAX_LOG_TAIL_BYTES);
        assert!(tail.len() <= MAX_LOG_TAIL_BYTES);
        assert!(tail.len() > MAX_LOG_TAIL_BYTES - 4);
        let view = r#"{"number":4,"statusCheckRollup":[{"name":"b","conclusion":"FAILURE","detailsUrl":"d"}]}"#;
        let pr = build_snapshot_pr(view, &threads("x"), &[], &mut |_| big.clone()).expect("pr");
        let got = pr.pointer("/checks/failing").and_then(JsonValue::as_array).expect("f")[0]
            .get("logTail")
            .and_then(JsonValue::as_str)
            .expect("tail")
            .len();
        assert!(got <= MAX_LOG_TAIL_BYTES);
    }

    #[test]
    fn args_and_run_id_parsing() {
        assert_eq!(build_snapshot_view_args(7)[..3], ["pr", "view", "7"]);
        let g = build_review_threads_args(7);
        assert_eq!(g[..2], ["api", "graphql"]);
        assert!(g.contains(&"owner={owner}".to_string()) && g.contains(&"number=7".to_string()));
        assert_eq!(build_run_log_failed_args(9), ["run", "view", "9", "--log-failed"]);
        assert_eq!(
            build_update_branch_args(5, "abc1234").expect("args")[3..],
            [
                "repos/{owner}/{repo}/pulls/5/update-branch",
                "-f",
                "expected_head_sha=abc1234"
            ]
        );
        assert!(build_update_branch_args(5, "not-a-sha").is_err());
        assert!(build_update_branch_args(0, "abc1234").is_err());
        assert_eq!(parse_actions_run_id("https://github.com/o/r/actions/runs/123/job/9"), Some(123));
        assert_eq!(parse_actions_run_id("https://example.com/status"), None);
        let m = parse_allowed_merge_methods(
            r#"{"squashMergeAllowed":true,"mergeCommitAllowed":false,"rebaseMergeAllowed":true}"#,
        )
        .expect("methods");
        assert_eq!(m, vec!["squash", "rebase"]);
    }
}
