use super::*;
use crate::chia::{ChiaActionKind, ChiaCandidate, ChiaLifecycleState, ChiaPriorityFactors};
use std::os::unix::fs::PermissionsExt;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Stage {
    Fetch,
    Runner,
    Push,
}

/// テスト対象の状態だけで待ち合わせる。別のテストの gh や CLI には影響させない。
#[derive(Debug)]
pub(in crate::resident_agent) struct Probe {
    snapshot: JsonValue,
    stage: Stage,
    entered: mpsc::Sender<()>,
    resume: Mutex<mpsc::Receiver<()>>,
}

fn hold(state: &DesktopAppState, point: Stage) -> Option<Arc<Probe>> {
    let probe = lock_or_recover(&state.resident_agent)
        .test_launch_probe
        .clone()?;
    if probe.stage == point {
        probe.entered.send(()).expect("処理待ちの通知");
        lock_or_recover(&probe.resume)
            .recv_timeout(Duration::from_secs(10))
            .expect("処理を再開");
    }
    Some(probe)
}

pub(in crate::resident_agent) fn snapshot(state: &DesktopAppState) -> Option<JsonValue> {
    Some(hold(state, Stage::Fetch)?.snapshot.clone())
}

pub(in crate::resident_agent) fn before_runner(state: &DesktopAppState) {
    let _ = hold(state, Stage::Runner);
}

pub(in crate::resident_agent) fn before_push(state: &DesktopAppState) {
    let _ = hold(state, Stage::Push);
}

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    state: DesktopAppState,
    project: ProjectRecord,
    snapshot: JsonValue,
}

impl Fixture {
    fn setup() -> Self {
        let (root, _, repo, _, sha, state, project, _) = setup_abc_pr_fixture("chia-cycle-pr");
        let wt = root.join("review");
        let wt_path = wt.to_string_lossy();
        let result = WorktreeManager::run_git(
            &repo,
            &["worktree", "add", "-b", "review", &wt_path, "HEAD"],
        )
        .expect("作業ツリー");
        assert!(result.status.success());
        let snapshot = JsonObjectBuilder::new()
            .num_u64("number", 42)
            .str("state", "OPEN")
            .str("url", "https://example.invalid/repo/pull/42")
            .str("headRefOid", &sha)
            .str("headRefName", "review")
            .val(
                "checks",
                JsonObjectBuilder::new().str("state", "failure").build(),
            )
            .build();
        patch_session_json_in_workspace(&state, &repo.to_string_lossy(), "q-abc", |session| {
            session.insert(
                "linkedPr".to_owned(),
                JsonObjectBuilder::new()
                    .num_u64("number", 42)
                    .str("state", "OPEN")
                    .build(),
            );
            session.insert(
                "worktreePath".to_owned(),
                JsonValue::Str(wt_path.to_string()),
            );
            session.insert(
                "worktreeBranch".to_owned(),
                JsonValue::Str("review".to_owned()),
            );
            true
        })
        .expect("PR 関連付け");
        let script = root.join("codex");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho call >> \"{}\"\necho '{{\"type\":\"turn.completed\"}}'\n",
                root.join("calls").display()
            ),
        )
        .expect("モック");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("権限");
        {
            let mut tools = lock_or_recover(&state.toolchains);
            let cli = tools.iter_mut().find(|t| t.id == "codex").expect("codex");
            cli.available = true;
            cli.binary_path = Some(script.to_string_lossy().to_string());
        }
        let fixture = Self {
            root,
            repo,
            state,
            project,
            snapshot,
        };
        fixture.authorize();
        fixture
    }

    fn authorize(&self) {
        let env = self.state.chia_effective_provider_context();
        let mut mgr = lock_or_recover(&self.state.resident_agent);
        mgr.chia_evaluation_context = Some(env);
        mgr.chia.last_llm_fingerprint = Some("accepted".to_owned());
        mgr.chia.decision.state = ChiaLifecycleState::Acting;
        mgr.chia.candidates = vec![ChiaCandidate {
            project_id: self.project.id.clone(),
            project_name: self.project.name.clone(),
            session_id: "q-abc".to_owned(),
            kind: "quick_session".to_owned(),
            epic_id: None,
            epic_name: None,
            title: "ABC".to_owned(),
            permission: self.project.resident_agent.permission.as_str().to_owned(),
            action_kind: ChiaActionKind::AutoFixPr,
            executable_autonomously: true,
            reason: "検証".to_owned(),
            factors: ChiaPriorityFactors::default(),
            pr_number: Some(42),
            pr_url: None,
            stop_reason: "ci_or_conflict".to_owned(),
            waiting_ms: 0,
            blocked_work_count: 1,
        }];
    }

    fn run(&self, stage: Stage, change: impl FnOnce(&mut ResidentAgentManager)) {
        self.interrupt(stage, || {
            change(&mut lock_or_recover(&self.state.resident_agent));
        });
    }

    fn interrupt(&self, stage: Stage, change: impl FnOnce()) {
        let (entered, ready) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        let generation = {
            let mut mgr = lock_or_recover(&self.state.resident_agent);
            mgr.test_launch_probe = Some(Arc::new(Probe {
                snapshot: self.snapshot.clone(),
                stage,
                entered,
                resume: Mutex::new(release),
            }));
            mgr.chia_pause_generation
        };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                execute_chia_planned_actions(
                    &self.state,
                    &self.state.chiasma_home_dir(),
                    crate::now_epoch_secs(),
                    generation,
                    &HashSet::from([self.project.id.clone()]),
                );
            });
            ready
                .recv_timeout(Duration::from_secs(10))
                .expect("対象の待ち合わせに到達");
            change();
            resume.send(()).expect("取得続行");
        });
    }

    fn workspace(&self) -> String {
        fs::read_to_string(self.repo.join(".chiasma/workspace-state.json")).expect("状態")
    }

    fn assert_no_launch(&self) {
        assert!(self.state.runner.snapshot("q-abc").is_none());
        assert!(!self.root.join("calls").exists());
        let mgr = lock_or_recover(&self.state.resident_agent);
        assert!(mgr.tracked_autonomous_runs.is_empty());
        assert!(mgr.chia.history.is_empty());
    }

    fn assert_stopped(&self) {
        self.assert_no_launch();
        let json = JsonValue::parse(&self.workspace()).expect("保存状態");
        let session = find_session_in_workspace(&json, "q-abc").expect("対象");
        assert!(session.get("autoResumeState").is_none());
        let status = session.get("prAutopilot").and_then(|p| p.get("state"));
        assert_eq!(
            status,
            Some(&JsonObjectBuilder::new().str("status", "監視中").build())
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn pause_and_resume(mgr: &mut ResidentAgentManager) {
    mgr.set_global_paused(true);
    mgr.set_global_paused(false);
}

#[test]
fn discards_action_after_pause_and_resume_during_pr_fetch() {
    let fixture = Fixture::setup();
    let before = fixture.workspace();
    fixture.run(Stage::Fetch, pause_and_resume);
    fixture.assert_stopped();
    assert_eq!(fixture.workspace(), before);
}

#[test]
fn unchanged_decision_launches_one_session() {
    let fixture = Fixture::setup();
    fixture.run(Stage::Fetch, |_| {});
    crate::tests::wait_for_file(&fixture.root.join("calls"), Duration::from_secs(10));
    let calls = fs::read_to_string(fixture.root.join("calls")).expect("起動記録");
    assert_eq!(calls.lines().count(), 1);
    assert_eq!(
        lock_or_recover(&fixture.state.resident_agent)
            .tracked_autonomous_runs
            .len(),
        1
    );
}

#[test]
fn rejects_replaced_or_withdrawn_decisions_and_backoff_during_pr_fetch() {
    let fixture = Fixture::setup();
    fixture.run(Stage::Fetch, |mgr| mgr.chia_evaluation_generation += 1);
    fixture.assert_stopped();
    fixture.run(Stage::Fetch, |mgr| {
        mgr.chia.last_llm_fingerprint = Some("other".to_owned());
    });
    fixture.assert_stopped();
    fixture.run(Stage::Fetch, |mgr| {
        mgr.chia.candidates[0].executable_autonomously = false;
    });
    fixture.assert_stopped();
    fixture.authorize();
    fixture.run(Stage::Fetch, |mgr| {
        let rt = mgr
            .runtime
            .projects
            .entry(fixture.project.id.clone())
            .or_default();
        rt.next_allowed_tick_epoch = u64::MAX;
    });
    fixture.assert_stopped();
}

#[test]
fn discards_pr_fix_during_runner_preparation_and_restores_marker() {
    let fixture = Fixture::setup();
    fixture.run(Stage::Runner, pause_and_resume);
    fixture.assert_stopped();
}

#[test]
fn discards_auto_resume_during_runner_preparation_and_restores_marker() {
    let fixture = Fixture::setup();
    patch_session_json_in_workspace(
        &fixture.state,
        &fixture.repo.to_string_lossy(),
        "q-abc",
        |obj| {
            obj.insert(
                "stopReason".to_owned(),
                JsonValue::Str("disconnected".to_owned()),
            );
            obj.insert(
                "status".to_owned(),
                JsonValue::Str("needs_decision".to_owned()),
            );
            true
        },
    )
    .expect("切断状態");
    {
        let mut mgr = lock_or_recover(&fixture.state.resident_agent);
        mgr.chia.candidates[0].action_kind = ChiaActionKind::AutoResume;
        mgr.chia.candidates[0].stop_reason = "disconnected".to_owned();
    }
    fixture.run(Stage::Runner, pause_and_resume);
    fixture.assert_stopped();
}

#[test]
fn other_project_tick_never_reuses_attention_from_a_skipped_project() {
    for backoff in [false, true] {
        let root = make_temp_dir("chia-no-stale-attention");
        let (state, first, second, _, launches, _, bad) =
            setup_unified_loop_fixture(&root, &root.join("repo-a"), &root.join("repo-b"));
        fs::write(&bad, "1").expect("初回は計画を実行しない");
        state.tick_resident_agents();
        fs::remove_file(bad).expect("次回から有効な計画を返す");
        reset_resident_tick_timers(&state);
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            assert!(!mgr.attention_by_project[&second].is_empty());
            let rt = mgr.runtime.projects.get_mut(&second).expect("2件目");
            if backoff {
                rt.next_allowed_tick_epoch = u64::MAX;
            } else {
                rt.last_tick_epoch = crate::now_epoch_secs();
            }
        }
        state.tick_resident_agents();
        crate::tests::wait_for_file(&launches, Duration::from_secs(10));
        let calls = fs::read_to_string(launches).expect("起動記録");
        assert_eq!(calls.lines().collect::<Vec<_>>(), vec!["q-first"]);
        assert!(state.runner.snapshot("q-second").is_none());
        let mgr = lock_or_recover(&state.resident_agent);
        assert!(mgr
            .tracked_autonomous_runs
            .iter()
            .all(|r| r.project_id == first));
        drop(mgr);
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn collection_push_checks_generation_after_git_verification() {
    let (root, bare, repo, sha_a, sha_b, state, project, target) =
        setup_abc_pr_fixture("chia-collect-no-stale-push");
    let (entered, ready) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    lock_or_recover(&state.resident_agent).test_launch_probe = Some(Arc::new(Probe {
        stage: Stage::Push,
        snapshot: JsonValue::Null,
        entered,
        resume: Mutex::new(release),
    }));
    let previous = PrAutopilotStateDoc {
        last_action: Some(crate::resident_pr::PrLastAction {
            kind: "enqueue_fix".to_string(),
            trigger: "ci_failure".to_string(),
            head_sha: sha_a.clone(),
            at_epoch: 1000,
            local_head_sha: Some(sha_a.clone()),
            pr_number: Some(42),
            repo_path: Some(repo.to_string_lossy().to_string()),
            turn_seq: Some(1),
            runner_instance_id: None,
        }),
        ..PrAutopilotStateDoc::default()
    };
    let mut ctx = ProjectTickContext {
        permit: LaunchPermit {
            generation: 0,
            now_epoch: 1010,
            selected: None,
        },
        ..ProjectTickContext::default()
    };
    let mut attention = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            execute_resident_pr_plan(
                &state,
                &project,
                &repo.to_string_lossy(),
                &repo.to_string_lossy(),
                &target,
                42,
                None,
                &JsonValue::Null,
                &previous,
                true,
                ResidentPrPlan::Push {
                    head_sha: sha_a.clone(),
                    verified_head_sha: sha_b.clone(),
                    next_state: previous.clone(),
                },
                &mut attention,
                &mut ctx,
            )
            .expect("検証後の取り消し");
        });
        ready
            .recv_timeout(Duration::from_secs(10))
            .expect("Git 検証");
        pause_and_resume(&mut lock_or_recover(&state.resident_agent));
        resume.send(()).expect("検証から戻る");
    });
    assert_eq!(git_ref_sha(&bare, "refs/heads/feat/abc"), sha_a);
    assert!(ctx.action_summary.is_none());
    assert!(ctx.outcome_samples.is_empty());
    assert!(ctx.finalized_outcomes.is_empty());
    let raw = fs::read_to_string(repo.join(".chiasma/workspace-state.json")).expect("監視状態");
    assert!(!raw.contains("enqueue_fix"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn respects_newer_session_state_before_launch() {
    let fixture = Fixture::setup();
    let storage = fixture.repo.to_string_lossy();
    let updated = PrAutopilotStateDoc {
        status: "手動で設定した新しい状態".to_owned(),
        ..PrAutopilotStateDoc::default()
    };
    fixture.interrupt(Stage::Runner, || {
        assert!(
            patch_pr_autopilot_state(&fixture.state, &storage, "q-abc", &updated)
                .expect("別ターンを記録")
        );
    });
    fixture.assert_no_launch();
    assert!(fixture.workspace().contains(&updated.status));
}

#[test]
fn removed_link_and_disabled_project_block_runner() {
    let fixture = Fixture::setup();
    fixture.interrupt(Stage::Runner, || {
        let mut registry = lock_or_recover(&fixture.state.project_registry);
        registry.projects[0].resident_agent.enabled = false;
    });
    fixture.assert_stopped();
    lock_or_recover(&fixture.state.project_registry).projects[0]
        .resident_agent
        .enabled = true;
    fixture.interrupt(Stage::Runner, || {
        patch_session_json_in_workspace(
            &fixture.state,
            &fixture.repo.to_string_lossy(),
            "q-abc",
            |obj| obj.remove("linkedPr").is_some(),
        )
        .expect("対象PRの変更");
    });
    fixture.assert_stopped();
}
