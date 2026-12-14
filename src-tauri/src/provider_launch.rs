//! 起動経路で共通に使う、プロバイダーアカウントの解決・記録・再開判定。
//!
//! Direct / Orchestrator / Goal / ライブカード / ワンショットは、CLI を起動する直前に
//! 必ず [`DesktopAppState::resolve_launch_account`] を通し、アクティブなアカウントの環境変数を
//! `extra_env` に載せる。起動に成功したら [`DesktopAppState::commit_launch_account`] で
//! `(session_id, agent)` ごとの直近アカウントを記録する（メモリ上のみ）。

use crate::provider_accounts::{self as accounts, DefaultDirs, DEFAULT_ACCOUNT_ID};
use crate::DesktopAppState;
use agent_kanban_core::context_spine::{ClassifiedFailure, RateLimitClassifier};
use agent_kanban_core::models::SessionStatus;
use std::path::{Path, PathBuf};

/// 起動に使うと解決したアカウント。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaunchAccount {
    pub account_id: String,
    /// 子プロセスに渡す環境変数。既定アカウントで追加の環境変数が不要なら空。
    pub env: Vec<(String, String)>,
    /// 認証情報の設定ディレクトリ（環境変数なしの既定の場所なら `None`）。
    pub config_dir: Option<PathBuf>,
}

impl LaunchAccount {
    /// アカウントの環境変数を先頭に置き、`extra_env` を後ろに足す。
    /// `spawn_piped_child` は後ろから順に上書きするので、呼び出し元の指定が優先される。
    pub(crate) fn env_with(&self, extra_env: Vec<(String, String)>) -> Vec<(String, String)> {
        let mut out = self.env.clone();
        out.extend(extra_env);
        out
    }
}

/// `agent` のアクティブなアカウントを解決する。解決に失敗したら既定アカウントにする。
pub(crate) fn resolve_launch_account(home: &Path, dirs: &DefaultDirs, agent: &str) -> LaunchAccount {
    let id = accounts::active_account_id(home, agent);
    match accounts::resolve_account_env(home, dirs, agent, &id) {
        Ok(env) => LaunchAccount {
            account_id: id,
            env: env.env,
            config_dir: env.config_dir,
        },
        Err(_) => {
            let env = accounts::resolve_account_env(home, dirs, agent, DEFAULT_ACCOUNT_ID)
                .unwrap_or_default();
            LaunchAccount {
                account_id: DEFAULT_ACCOUNT_ID.to_string(),
                env: env.env,
                config_dir: env.config_dir,
            }
        }
    }
}

/// 前回と違うアカウントで再開しようとしているか。前回の記録がなければ `false`（今までと同じ挙動）。
pub(crate) fn is_account_switch(last: Option<&str>, next: &str) -> bool {
    last.is_some_and(|prev| prev != next)
}

/// 再開先の会話ファイルが、これから使うアカウントの設定ディレクトリから見えるか。
/// CLI が「会話が見つからない」と再開を拒否するケースを、起動前に判定する。
pub(crate) fn resume_target_reachable(
    agent: &str,
    account: &LaunchAccount,
    dirs: &DefaultDirs,
    resume_id: &str,
) -> bool {
    let id = resume_id.trim();
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return false;
    }
    match agent {
        "claude_code" => {
            let dir = account.config_dir.as_deref().unwrap_or(&dirs.claude_dir);
            claude_conversation_exists(&dir.join("projects"), id)
        }
        "codex" => {
            let dir = account.config_dir.as_deref().unwrap_or(&dirs.codex_dir);
            codex_rollout_exists(&dir.join("sessions"), id, 0)
        }
        _ => true,
    }
}

fn claude_conversation_exists(projects: &Path, id: &str) -> bool {
    let file = format!("{id}.jsonl");
    std::fs::read_dir(projects)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| entry.path().join(&file).is_file())
}

/// `sessions/YYYY/MM/DD/rollout-<timestamp>-<id>.jsonl`
fn codex_rollout_exists(dir: &Path, id: &str, depth: u8) -> bool {
    if depth > 4 {
        return false;
    }
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|entry| {
        let path = entry.path();
        if path.is_dir() {
            return codex_rollout_exists(&path, id, depth + 1);
        }
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.ends_with(".jsonl") && name.contains(id))
    })
}

impl DesktopAppState {
    fn provider_dirs(&self) -> DefaultDirs {
        crate::lock_or_recover(&self.provider_default_dirs)
            .clone()
            .unwrap_or_else(DefaultDirs::detect)
    }

    /// これから起動する `agent` のアクティブなアカウント id。
    pub fn active_provider_account_id(&self, agent: &str) -> String {
        accounts::active_account_id(&self.chiasma_home_dir(), agent)
    }

    /// 起動の直前に呼ぶ。切り替えは次の起動から効くので、起動ごとにその時点の状態を解決する。
    pub(crate) fn resolve_launch_account(&self, agent: &str) -> LaunchAccount {
        resolve_launch_account(&self.chiasma_home_dir(), &self.provider_dirs(), agent)
    }

    /// 起動に成功したあとに呼び、`(session_id, agent)` の直近アカウントを記録する。
    /// 別アカウントで `resume_id` つきの起動だったときは、結果が出るまで「切り替え再開」の印を残す。
    pub(crate) fn commit_launch_account(
        &self,
        session_id: &str,
        agent: &str,
        account: &LaunchAccount,
        resume_id: Option<&str>,
    ) {
        let last = self.runner.last_launch_account(session_id, agent);
        self.runner
            .record_launch_account(session_id, agent, &account.account_id);
        if resume_id.is_none() {
            self.runner.set_switched_resume(session_id, agent, false);
        } else if is_account_switch(last.as_deref(), &account.account_id) {
            self.runner.set_switched_resume(session_id, agent, true);
        }
    }

    /// 切り替え再開だった前回のターンが、レート制限・認証切れ以外で失敗したか。
    /// 成功していれば印を消す。制限や認証切れでの失敗は再開の可否と無関係なので、印を残す。
    fn switched_resume_failed(&self, session_id: &str, agent: &str) -> bool {
        if !self.runner.has_switched_resume(session_id, agent) {
            return false;
        }
        let Some(snap) = self.runner.snapshot(session_id) else {
            return false;
        };
        match snap.status {
            SessionStatus::Completed => {
                self.runner.set_switched_resume(session_id, agent, false);
                false
            }
            SessionStatus::Failed => {
                // 先頭の `$ <コマンドライン>` のエコーは、MCP 設定の URL などが分類を狂わせるので除く。
                let output: Vec<&str> = snap
                    .raw_lines
                    .iter()
                    .map(String::as_str)
                    .filter(|l| !l.starts_with("$ "))
                    .collect();
                let tail = output[output.len().saturating_sub(40)..].join("\n");
                !matches!(
                    RateLimitClassifier::classify_failure(&tail, "", crate::now_epoch_secs()),
                    ClassifiedFailure::QuotaExhausted { .. }
                        | ClassifiedFailure::RateLimited { .. }
                        | ClassifiedFailure::Overloaded
                        | ClassifiedFailure::AuthRequired
                )
            }
            _ => false,
        }
    }

    /// 前回と違うアカウントで `resume_id` を再開できるか。切り替えがなければ常に `true`。
    /// `false` のときは再開せず、Chiasma の引き継ぎ文脈で新しいセッションとして続ける。
    pub(crate) fn resume_allowed(
        &self,
        session_id: &str,
        agent: &str,
        account: &LaunchAccount,
        resume_id: &str,
    ) -> bool {
        if self.switched_resume_failed(session_id, agent) {
            return false;
        }
        let last = self.runner.last_launch_account(session_id, agent);
        if !is_account_switch(last.as_deref(), &account.account_id) {
            return true;
        }
        resume_target_reachable(agent, account, &self.provider_dirs(), resume_id)
    }

    /// 再開できず新しいセッションで続けるときの、直前までの会話の要約（プロンプトの先頭に付ける）。
    pub(crate) fn account_switch_recovery_context(&self, session_id: &str) -> String {
        self.runner
            .snapshot(session_id)
            .map(|snap| crate::build_snapshot_recovery_context(&snap))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fixture {
        root: PathBuf,
        home: PathBuf,
        dirs: DefaultDirs,
    }

    fn fixture(name: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!(
            "chiasma-launch-{name}-{}-{}",
            std::process::id(),
            crate::now_epoch_secs()
        ));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("chiasma-home");
        fs::create_dir_all(&home).unwrap();
        let dirs = DefaultDirs {
            claude_dir: root.join("default-claude"),
            claude_env: None,
            codex_dir: root.join("default-codex"),
        };
        fs::create_dir_all(dirs.claude_dir.join("projects/-tmp-proj")).unwrap();
        fs::write(dirs.claude_dir.join("projects/-tmp-proj/claude-sess-1.jsonl"), "{}").unwrap();
        fs::create_dir_all(dirs.codex_dir.join("sessions/2026/12/11")).unwrap();
        fs::write(
            dirs.codex_dir.join("sessions/2026/12/11/rollout-2026-12-11T00-00-00-codex-sess-1.jsonl"),
            "{}",
        )
        .unwrap();
        Fixture { root, home, dirs }
    }

    #[test]
    fn default_account_adds_no_env_without_extra_accounts() {
        let f = fixture("default");
        let acct = resolve_launch_account(&f.home, &f.dirs, "claude_code");
        assert_eq!(acct.account_id, DEFAULT_ACCOUNT_ID);
        assert!(acct.env.is_empty(), "{:?}", acct.env);
        let extra = vec![("A".to_string(), "1".to_string())];
        assert_eq!(acct.env_with(extra.clone()), extra);
        let _ = fs::remove_dir_all(&f.root);
    }

    #[test]
    fn active_managed_account_env_is_resolved_per_agent() {
        let f = fixture("managed");
        let claude = accounts::add_account(&f.home, &f.dirs, "claude_code", "Work").unwrap();
        let codex = accounts::add_account(&f.home, &f.dirs, "codex", "Work").unwrap();
        accounts::activate_account(&f.home, "claude_code", &claude.id).unwrap();
        accounts::activate_account(&f.home, "codex", &codex.id).unwrap();

        let c = resolve_launch_account(&f.home, &f.dirs, "claude_code");
        assert_eq!(c.account_id, claude.id);
        assert_eq!(c.env[0].0, "CLAUDE_CONFIG_DIR");
        assert!(c.env[0].1.contains("provider-accounts"), "{:?}", c.env);

        let x = resolve_launch_account(&f.home, &f.dirs, "codex");
        assert_eq!(x.env[0].0, "CODEX_HOME");

        // 呼び出し元の extra_env はアカウントの環境変数より後ろ（優先）になる。
        let merged = c.env_with(vec![("CLAUDE_CONFIG_DIR".into(), "/override".into())]);
        assert_eq!(merged.last().unwrap().1, "/override");

        // antigravity は分離できないので環境変数を足さない。
        let agy = resolve_launch_account(&f.home, &f.dirs, "antigravity");
        assert!(agy.env.is_empty());
        let _ = fs::remove_dir_all(&f.root);
    }

    #[test]
    fn switch_is_detected_only_against_a_recorded_account() {
        assert!(!is_account_switch(None, "work"));
        assert!(!is_account_switch(Some("work"), "work"));
        assert!(is_account_switch(Some("default"), "work"));
    }

    #[test]
    fn resume_is_reachable_through_shared_links_and_refused_when_missing() {
        let f = fixture("resume");
        let claude = accounts::add_account(&f.home, &f.dirs, "claude_code", "Work").unwrap();
        accounts::activate_account(&f.home, "claude_code", &claude.id).unwrap();
        let acct = resolve_launch_account(&f.home, &f.dirs, "claude_code");
        assert!(resume_target_reachable("claude_code", &acct, &f.dirs, "claude-sess-1"));
        assert!(!resume_target_reachable("claude_code", &acct, &f.dirs, "unknown-sess"));
        assert!(!resume_target_reachable("claude_code", &acct, &f.dirs, "../escape"));

        let codex = accounts::add_account(&f.home, &f.dirs, "codex", "Work").unwrap();
        accounts::activate_account(&f.home, "codex", &codex.id).unwrap();
        let x = resolve_launch_account(&f.home, &f.dirs, "codex");
        assert!(resume_target_reachable("codex", &x, &f.dirs, "codex-sess-1"));
        assert!(!resume_target_reachable("codex", &x, &f.dirs, "codex-sess-2"));

        // 共有リンクが切れた（会話履歴が実体で別にある）アカウントは再開を拒否される。
        let isolated = LaunchAccount {
            account_id: "iso".into(),
            env: vec![],
            config_dir: Some(f.root.join("isolated")),
        };
        fs::create_dir_all(f.root.join("isolated/projects")).unwrap();
        assert!(!resume_target_reachable("claude_code", &isolated, &f.dirs, "claude-sess-1"));
        let _ = fs::remove_dir_all(&f.root);
    }

    // ---- 起動経路・クールダウンの結合テスト（モックの CLI を使う） ----

    use crate::{lock_or_recover, server, DesktopAppState};
    use std::time::Duration;

    #[cfg(unix)]
    fn write_mock(path: &Path, log: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            "#!/bin/sh\nprintf 'CLAUDE=%s|CODEX=%s|ARGS=%s\\n' \"$CLAUDE_CONFIG_DIR\" \"$CODEX_HOME\" \"$*\" >> '{}'\n\
             echo '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"mock-ext-1\"}}'\n\
             echo '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"first reply\"}}]}}}}'\n\
             echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}}'\n",
            log.display()
        );
        fs::write(path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    struct StateFixture {
        f: Fixture,
        state: DesktopAppState,
        repo: PathBuf,
        log: PathBuf,
    }

    #[cfg(unix)]
    fn state_fixture(name: &str) -> StateFixture {
        let f = fixture(name);
        let repo = f.root.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let state = DesktopAppState::new(&repo.to_string_lossy());
        *lock_or_recover(&state.provider_default_dirs) = Some(f.dirs.clone());
        let log = f.root.join("calls.log");
        let mock = f.root.join("mock-cli");
        write_mock(&mock, &log);
        for tc in lock_or_recover(&state.toolchains).iter_mut() {
            if tc.id == "claude_code" || tc.id == "codex" {
                tc.available = true;
                tc.binary_path = Some(mock.to_string_lossy().into_owned());
            }
        }
        StateFixture { f, state, repo, log }
    }

    #[cfg(unix)]
    fn wait_completed(state: &DesktopAppState, sid: &str) {
        for _ in 0..300 {
            if state
                .runner
                .snapshot(sid)
                .is_some_and(|s| s.status == SessionStatus::Completed)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("session {sid} did not complete");
    }

    #[cfg(unix)]
    fn log_lines(log: &Path) -> Vec<String> {
        // プロンプトは複数行になるので、`CLAUDE=` で始まる行ごとに 1 回の起動として束ねる。
        let mut records: Vec<String> = Vec::new();
        for line in fs::read_to_string(log).unwrap_or_default().lines() {
            match records.last_mut() {
                Some(last) if !line.starts_with("CLAUDE=") => {
                    last.push('\n');
                    last.push_str(line);
                }
                _ => records.push(line.to_string()),
            }
        }
        records
    }

    #[cfg(unix)]
    #[test]
    fn direct_launch_passes_active_account_env_and_falls_back_when_resume_is_refused() {
        let t = state_fixture("direct");
        let home = t.state.chiasma_home_dir();
        let run = |resume: &str| {
            let body = format!(
                r#"{{"session_id":"s1","title":"T","agent":"claude_code","worktree_mode":"current_branch","prompt":"続けて","resume_external_session_id":"{resume}"}}"#
            );
            let resp = server::LocalBridgeServer::route_request(&t.state, "POST", "/api/session/run", &body);
            assert!(resp.contains(r#""status":"ok""#), "{resp}");
            wait_completed(&t.state, "s1");
        };

        run("");
        assert_eq!(
            t.state.runner.last_launch_account("s1", "claude_code").as_deref(),
            Some(DEFAULT_ACCOUNT_ID)
        );

        let work = accounts::add_account(&home, &t.f.dirs, "claude_code", "Work").unwrap();
        accounts::activate_account(&home, "claude_code", &work.id).unwrap();
        let work_dir = home.join("provider-accounts/claude_code").join(&work.id);

        // 切り替え後の次のターン。履歴が共有されていない再開先は拒否され、引き継ぎ文脈で新規に続ける。
        run("ghost-session");
        let lines = log_lines(&t.log);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains(&format!("CLAUDE={}", work_dir.display())), "{}", lines[1]);
        assert!(!lines[1].contains("--resume"), "{}", lines[1]);
        assert!(lines[1].contains("first reply"), "引き継ぎ文脈が入るはず: {}", lines[1]);
        assert_eq!(
            t.state.runner.last_launch_account("s1", "claude_code").as_deref(),
            Some(work.id.as_str())
        );

        // 共有リンク越しに見える会話なら、切り替えても再開する。
        accounts::activate_account(&home, "claude_code", DEFAULT_ACCOUNT_ID).unwrap();
        run("claude-sess-1");
        let lines = log_lines(&t.log);
        assert!(lines[2].contains("--resume claude-sess-1"), "{}", lines[2]);
        let _ = fs::remove_dir_all(&t.f.root);
        let _ = &t.repo;
    }

    /// 再開の引数（`resume` / `--resume`）と、管理アカウントの設定ディレクトリの両方を受け取ったときだけ失敗するモック。
    #[cfg(unix)]
    fn use_rejecting_mock(t: &StateFixture, failure_line: &str) {
        use std::os::unix::fs::PermissionsExt;
        let mock = t.f.root.join("mock-cli");
        let script = format!(
            "#!/bin/sh\nprintf 'CLAUDE=%s|CODEX=%s|ARGS=%s\\n' \"$CLAUDE_CONFIG_DIR\" \"$CODEX_HOME\" \"$*\" >> '{}'\n\
             a=\"$*\"; case \" ${{a%% -- *}}\" in *\" resume \"*|*\" --resume \"*) case \"$CLAUDE_CONFIG_DIR$CODEX_HOME\" in *provider-accounts*)\n\
             echo '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"partial reply\"}}]}}}}'\n\
             echo '{failure_line}'\nexit 1;; esac;; esac\n\
             echo '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"mock-ext-1\"}}'\n\
             echo '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"first reply\"}}]}}}}'\n\
             echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}}'\n",
            t.log.display()
        );
        fs::write(&mock, script).unwrap();
        fs::set_permissions(&mock, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    fn wait_failed(state: &DesktopAppState, sid: &str) {
        for _ in 0..300 {
            if state.runner.snapshot(sid).is_some_and(|s| s.status == SessionStatus::Failed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("session {sid} did not fail");
    }

    #[cfg(unix)]
    fn direct_run(t: &StateFixture, sid: &str, resume: &str, expect_failed: bool) {
        let body = format!(
            r#"{{"session_id":"{sid}","title":"T","agent":"claude_code","worktree_mode":"current_branch","prompt":"続けて","resume_external_session_id":"{resume}"}}"#
        );
        let resp = server::LocalBridgeServer::route_request(&t.state, "POST", "/api/session/run", &body);
        assert!(resp.contains(r#""status":"ok""#), "{resp}");
        if expect_failed {
            wait_failed(&t.state, sid);
        } else {
            wait_completed(&t.state, sid);
        }
    }

    #[cfg(unix)]
    #[test]
    fn direct_rejected_switched_resume_continues_as_new_session_next_turn() {
        let t = state_fixture("rejected");
        use_rejecting_mock(&t, r#"{"type":"result","is_error":true,"result":"invalid session"}"#);
        let home = t.state.chiasma_home_dir();
        direct_run(&t, "s1", "", false);
        let work = accounts::add_account(&home, &t.f.dirs, "claude_code", "Work").unwrap();
        accounts::activate_account(&home, "claude_code", &work.id).unwrap();

        // 別アカウントでの再開が拒否されて失敗する。
        direct_run(&t, "s1", "claude-sess-1", true);
        assert!(t.state.runner.has_switched_resume("s1", "claude_code"));
        // 次のターンは再開せず、引き継ぎ文脈つきの新しいセッションで続く。
        direct_run(&t, "s1", "claude-sess-1", false);
        let lines = log_lines(&t.log);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[1].contains("--resume claude-sess-1"), "{}", lines[1]);
        assert!(!lines[2].contains("--resume"), "{}", lines[2]);
        assert!(lines[2].contains("partial reply"), "引き継ぎ文脈が入るはず: {}", lines[2]);
        assert!(!t.state.runner.has_switched_resume("s1", "claude_code"));
        let _ = fs::remove_dir_all(&t.f.root);
    }

    #[cfg(unix)]
    #[test]
    fn direct_rate_limited_switched_resume_keeps_native_resume() {
        let t = state_fixture("limited");
        use_rejecting_mock(&t, "usage limit reached|1890000000");
        let home = t.state.chiasma_home_dir();
        direct_run(&t, "s1", "", false);
        let work = accounts::add_account(&home, &t.f.dirs, "claude_code", "Work").unwrap();
        accounts::activate_account(&home, "claude_code", &work.id).unwrap();

        direct_run(&t, "s1", "claude-sess-1", true);
        // 制限で失敗しただけなので、次のターンもネイティブの再開を試す。
        direct_run(&t, "s1", "claude-sess-1", true);
        let lines = log_lines(&t.log);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[2].contains("--resume claude-sess-1"), "{}", lines[2]);
        let _ = fs::remove_dir_all(&t.f.root);
    }

    #[cfg(unix)]
    #[test]
    fn direct_resume_without_account_switch_is_unaffected_by_failure() {
        let t = state_fixture("noswitch");
        use_rejecting_mock(&t, r#"{"type":"result","is_error":true,"result":"invalid session"}"#);
        let home = t.state.chiasma_home_dir();
        let work = accounts::add_account(&home, &t.f.dirs, "claude_code", "Work").unwrap();
        accounts::activate_account(&home, "claude_code", &work.id).unwrap();

        // 最初の起動から管理アカウントなので、切り替えではない。失敗しても次も再開する。
        direct_run(&t, "s1", "claude-sess-1", true);
        assert!(!t.state.runner.has_switched_resume("s1", "claude_code"));
        direct_run(&t, "s1", "claude-sess-1", true);
        let lines = log_lines(&t.log);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("--resume claude-sess-1"), "{}", lines[1]);
        let _ = fs::remove_dir_all(&t.f.root);
    }

    #[cfg(unix)]
    #[test]
    fn goal_rejected_switched_resume_continues_as_new_session_next_turn() {
        let t = state_fixture("goal-rejected");
        use_rejecting_mock(&t, r#"{"type":"result","is_error":true,"result":"invalid session"}"#);
        let home = t.state.chiasma_home_dir();
        let cwd = t.repo.to_string_lossy().to_string();
        let launch = |resume: Option<&str>| {
            crate::goals::launch_agent_turn(
                &t.state,
                "codex",
                "",
                &cwd,
                "orch-codex",
                "continue",
                crate::goals::LaunchApproval { mode: "plan_only", unattended: false },
                resume.map(str::to_string),
                &[],
                None,
                agent_kanban_core::runner::SessionOrigin::Managed,
                None,
            )
        };
        launch(None).unwrap();
        wait_completed(&t.state, "orch-codex");
        let codex = accounts::add_account(&home, &t.f.dirs, "codex", "Work").unwrap();
        accounts::activate_account(&home, "codex", &codex.id).unwrap();

        launch(Some("codex-sess-1")).unwrap();
        wait_failed(&t.state, "orch-codex");
        launch(Some("codex-sess-1")).unwrap();
        wait_completed(&t.state, "orch-codex");
        let lines = log_lines(&t.log);
        assert_eq!(lines.len(), 3, "{lines:?}");
        let args = |l: &str| l.split(" -- ").next().unwrap_or_default().to_string();
        assert!(args(&lines[1]).contains("resume codex-sess-1"), "{}", lines[1]);
        assert!(!args(&lines[2]).contains("resume"), "{}", lines[2]);
        let _ = fs::remove_dir_all(&t.f.root);
    }

    #[cfg(unix)]
    #[test]
    fn orchestrator_and_goal_launch_pass_account_env_for_claude_and_codex() {
        let t = state_fixture("orch");
        let home = t.state.chiasma_home_dir();
        let cwd = t.repo.to_string_lossy().to_string();
        let claude = accounts::add_account(&home, &t.f.dirs, "claude_code", "Work").unwrap();
        let codex = accounts::add_account(&home, &t.f.dirs, "codex", "Work").unwrap();
        accounts::activate_account(&home, "claude_code", &claude.id).unwrap();
        accounts::activate_account(&home, "codex", &codex.id).unwrap();

        for (agent, sid) in [("claude_code", "orch-claude"), ("codex", "orch-codex")] {
            let pid = crate::goals::launch_agent_turn(
                &t.state,
                agent,
                "",
                &cwd,
                sid,
                "do it",
                crate::goals::LaunchApproval { mode: "plan_only", unattended: false },
                None,
                &[],
                None,
                agent_kanban_core::runner::SessionOrigin::Managed,
                None,
            );
            assert!(pid.is_ok(), "{pid:?}");
            wait_completed(&t.state, sid);
        }
        let lines = log_lines(&t.log);
        assert_eq!(lines.len(), 2, "{lines:?}");
        let claude_dir = home.join("provider-accounts/claude_code").join(&claude.id);
        let codex_dir = home.join("provider-accounts/codex").join(&codex.id);
        assert!(lines[0].contains(&format!("CLAUDE={}", claude_dir.display())), "{}", lines[0]);
        assert!(lines[1].contains(&format!("CODEX={}", codex_dir.display())), "{}", lines[1]);
        assert_eq!(
            t.state.runner.last_launch_account("orch-codex", "codex").as_deref(),
            Some(codex.id.as_str())
        );

        // 再開先が見えないアカウントへ切り替えたら、再開せず新しいセッションで続ける。
        let other = accounts::add_account(&home, &t.f.dirs, "codex", "Other").unwrap();
        accounts::activate_account(&home, "codex", &other.id).unwrap();
        fs::remove_dir_all(t.f.dirs.codex_dir.join("sessions")).unwrap();
        let res = crate::goals::launch_agent_turn(
            &t.state,
            "codex",
            "",
            &cwd,
            "orch-codex",
            "continue",
            crate::goals::LaunchApproval { mode: "plan_only", unattended: false },
            Some("codex-sess-1".to_string()),
            &[],
            None,
            agent_kanban_core::runner::SessionOrigin::Managed,
            None,
        );
        assert!(res.is_ok(), "{res:?}");
        wait_completed(&t.state, "orch-codex");
        let lines = log_lines(&t.log);
        assert_eq!(lines.len(), 3);
        assert!(!lines[2].contains("codex-sess-1"), "{}", lines[2]);
        let _ = fs::remove_dir_all(&t.f.root);
    }

    #[cfg(unix)]
    #[test]
    fn cooldown_is_scoped_to_the_account_that_failed() {
        let t = state_fixture("cooldown");
        let home = t.state.chiasma_home_dir();
        let work = accounts::add_account(&home, &t.f.dirs, "claude_code", "Work").unwrap();
        let err = "usage limit reached|1890000000";

        // A（既定）で動いていたセッションが、B へ切り替えたあとに失敗する。
        t.state.runner.record_launch_account("sess", "claude_code", DEFAULT_ACCOUNT_ID);
        accounts::activate_account(&home, "claude_code", &work.id).unwrap();
        t.state
            .record_model_cooldown_for_session("sess", "claude_code", "claude-sonnet-4-5", err, "");

        assert!(
            t.state.is_model_in_cooldown("claude_code", "claude-sonnet-4-5").is_none(),
            "切り替え先の B は止まらない"
        );
        assert!(t
            .state
            .is_model_in_cooldown_for_account("claude_code", DEFAULT_ACCOUNT_ID, "claude-sonnet-4-5")
            .is_some());
        // 既存形式のキー（agent::model）は default として読まれる。
        assert!(lock_or_recover(&t.state.model_cooldowns).contains_key("claude_code::claude-sonnet-4-5")
            || lock_or_recover(&t.state.model_cooldowns).contains_key("claude_code::"));

        // 状態表示はアクティブなアカウントの分だけ。
        let statuses = |state: &DesktopAppState| {
            state
                .get_provider_statuses(false)
                .into_iter()
                .find(|s| s.id == "claude_code")
                .map(|s| s.cooldown_until_epoch)
        };
        assert_eq!(statuses(&t.state), Some(None));
        accounts::activate_account(&home, "claude_code", DEFAULT_ACCOUNT_ID).unwrap();
        assert!(statuses(&t.state).flatten().is_some());

        // B 自身の失敗は B のキーに入り、clear は account_id 指定でその分だけ消える。
        t.state.runner.record_launch_account("sess-b", "claude_code", &work.id);
        t.state
            .record_model_cooldown_for_session("sess-b", "claude_code", "claude-sonnet-4-5", err, "");
        assert!(lock_or_recover(&t.state.model_cooldowns)
            .keys()
            .any(|k| k.starts_with(&format!("claude_code#{}::", work.id))));
        assert_eq!(
            t.state.clear_model_cooldown_for_account(Some("claude_code"), None, Some(&work.id)),
            1
        );
        assert!(t
            .state
            .is_model_in_cooldown_for_account("claude_code", DEFAULT_ACCOUNT_ID, "claude-sonnet-4-5")
            .is_some());
        assert_eq!(t.state.clear_model_cooldown(Some("claude_code"), None), 1);
        let _ = fs::remove_dir_all(&t.f.root);
    }
}
