use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::{
    json::{JsonObjectBuilder, JsonValue},
    models::StructuredSessionEvent,
    worktree::ReclaimOutcome,
};
use std::path::PathBuf;

/// Upper bound on worktrees one `/api/worktree/reclaim` request inspects.
const MAX_RECLAIM_TARGETS: usize = 200;

impl LocalBridgeServer {
    /// `POST /api/worktree/reclaim`: frees the disk space of finished sessions' worktrees.
    /// Body: `{"targets":[{"session_id","worktree_path"}]}`. Each worktree is removed only when
    /// no running agent uses it and it holds no uncommitted or unpushed work; branches stay.
    pub(super) fn route_worktree_reclaim(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        body: &str,
    ) -> Option<String> {
        match (method, path) {
            ("POST", "/api/worktree/reclaim") => Some(Self::reclaim_worktrees(state, body)),
            _ => None,
        }
    }

    fn reclaim_worktrees(state: &DesktopAppState, body: &str) -> String {
        let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
        let targets = parsed
            .get("targets")
            .and_then(JsonValue::as_array)
            .unwrap_or_default();
        let busy_cwds = Self::busy_session_cwds(state);
        let results: Vec<JsonValue> = targets
            .iter()
            .take(MAX_RECLAIM_TARGETS)
            .map(|target| {
                let session_id = target
                    .get("session_id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or_default();
                let wt_path = target
                    .get("worktree_path")
                    .and_then(JsonValue::as_str)
                    .unwrap_or_default()
                    .trim();
                let result = JsonObjectBuilder::new()
                    .str("sessionId", session_id)
                    .str("worktreePath", wt_path);
                match Self::reclaim_session_worktree(state, &busy_cwds, session_id, wt_path) {
                    Ok(Some(outcome)) => Self::reclaim_outcome_json(result, &outcome),
                    Ok(None) => result.str("outcome", "kept_running").build(),
                    Err(err) => result.str("outcome", "error").str("error", &err).build(),
                }
            })
            .collect();
        JsonObjectBuilder::new()
            .str("status", "ok")
            .val("results", JsonValue::Array(results))
            .build_string()
    }

    fn reclaim_outcome_json(result: JsonObjectBuilder, outcome: &ReclaimOutcome) -> JsonValue {
        let result = result.str("outcome", outcome.code());
        let result = match outcome {
            ReclaimOutcome::Reclaimed {
                branch: Some(branch),
            } => result.str("branch", branch),
            ReclaimOutcome::KeptUnpushed { commits } => {
                result.num_u64("unpushedCommits", u64::from(*commits))
            }
            _ => result,
        };
        result.build()
    }

    /// Reclaims one session's worktree inside `.worktrees/` of the active project's repositories.
    /// `Ok(None)` while an agent runs in it.
    fn reclaim_session_worktree(
        state: &DesktopAppState,
        busy_cwds: &[PathBuf],
        session_id: &str,
        wt_path: &str,
    ) -> Result<Option<ReclaimOutcome>, String> {
        let Some(repo) = wt_path
            .split_once("/.worktrees/")
            .and_then(|(repo, _)| Self::validate_allowed_repo_dir(state, repo))
        else {
            return Ok(Some(ReclaimOutcome::NotFound));
        };
        let in_use = std::fs::canonicalize(wt_path)
            .is_ok_and(|target| busy_cwds.iter().any(|cwd| cwd.starts_with(&target)));
        if in_use || (!session_id.is_empty() && state.runner.session_busy(session_id)) {
            return Ok(None);
        }
        state
            .worktree_mgr_for_repo(Some(&repo))
            .reclaim_worktree(wt_path)
            .map(Some)
            .map_err(|err| err.to_string())
    }

    /// Working directories of agents that are running or waiting for approval right now.
    fn busy_session_cwds(state: &DesktopAppState) -> Vec<PathBuf> {
        state
            .runner
            .list_session_ids()
            .into_iter()
            .filter(|id| state.runner.session_busy(id))
            .filter_map(|id| state.runner.snapshot(&id))
            .filter_map(|snap| {
                snap.events.iter().rev().find_map(|ev| match ev {
                    StructuredSessionEvent::SystemInit { cwd, .. } if !cwd.trim().is_empty() => {
                        Some(cwd.trim().to_string())
                    }
                    _ => None,
                })
            })
            .map(|cwd| std::fs::canonicalize(&cwd).unwrap_or_else(|_| PathBuf::from(cwd)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_kanban_core::json::escape_json_str;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn outcome_of<'a>(results: &'a [JsonValue], session_id: &str) -> &'a str {
        results
            .iter()
            .find(|r| r.get("sessionId").and_then(JsonValue::as_str) == Some(session_id))
            .and_then(|r| r.get("outcome"))
            .and_then(JsonValue::as_str)
            .unwrap()
    }

    #[test]
    fn test_reclaim_route_frees_finished_worktrees_and_resume_restores_them() {
        let base = std::env::temp_dir().join(format!(
            "chiasma-reclaim-route-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = base.join("repo");
        let origin = base.join("origin.git");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "--bare", "-b", "main"]);
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@chiasma.dev"]);
        git(&repo, &["config", "user.name", "Chiasma Test"]);
        git(
            &repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        std::fs::write(repo.join("README.md"), "init\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);
        git(&repo, &["push", "-u", "origin", "main"]);

        let state = DesktopAppState::new(&repo.to_string_lossy());
        let mgr = state.current_worktree_mgr();
        let done = mgr
            .ensure_worktree(&mgr.compute_worktree_spec(
                "session-1797100000001",
                "Done task",
                "main",
            ))
            .unwrap();
        let done_path = Path::new(&done.path);
        std::fs::write(done_path.join("done.txt"), "done\n").unwrap();
        git(done_path, &["add", "."]);
        git(done_path, &["commit", "-m", "done"]);
        git(done_path, &["push", "-u", "origin", &done.branch]);
        let dirty = mgr
            .ensure_worktree(&mgr.compute_worktree_spec(
                "quick-1797100000002",
                "Dirty task",
                "main",
            ))
            .unwrap();
        std::fs::write(Path::new(&dirty.path).join("wip.txt"), "wip\n").unwrap();

        let body = format!(
            r#"{{"targets":[{{"session_id":"session-1797100000001","worktree_path":"{}"}},{{"session_id":"quick-1797100000002","worktree_path":"{}"}},{{"session_id":"root","worktree_path":"{}"}},{{"session_id":"empty","worktree_path":""}}]}}"#,
            escape_json_str(&done.path),
            escape_json_str(&dirty.path),
            escape_json_str(&repo.to_string_lossy()),
        );
        let resp = LocalBridgeServer::route_request(&state, "POST", "/api/worktree/reclaim", &body);
        let parsed = JsonValue::parse(&resp).unwrap();
        let results = parsed.get("results").and_then(JsonValue::as_array).unwrap();
        assert_eq!(
            outcome_of(results, "session-1797100000001"),
            "reclaimed",
            "{resp}"
        );
        assert_eq!(
            outcome_of(results, "quick-1797100000002"),
            "kept_uncommitted",
            "{resp}"
        );
        assert_eq!(outcome_of(results, "root"), "not_found", "{resp}");
        assert_eq!(outcome_of(results, "empty"), "not_found", "{resp}");
        assert!(!done_path.exists());
        assert!(Path::new(&dirty.path).join("wip.txt").exists());
        assert!(repo.join("README.md").exists());

        // Sending to the finished session again checks its branch out at the same path.
        let resumed = state
            .resolve_reusable_worktree(&mgr, "session-1797100000001", Some(&done.path))
            .unwrap();
        assert_eq!(resumed.branch, done.branch);
        assert_eq!(resumed.path, done.path);
        assert!(done_path.join("done.txt").exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
