use super::feedback::{observe, observe_signals, prompt_episodes, should_record, Pattern};
use super::resident::{lifecycle, Action, ActionError, Activity, Lifecycle, Observation};
use super::selection::{select, Choice, Preference, SelectionError, Target};
use super::{decide, rank, Authority, Candidate, Disposition, Priority, PriorityFactors, Signal};
use crate::karte::KarteCategory;
use std::collections::BTreeMap;

fn ready(id: &str) -> Candidate<'_> {
    Candidate {
        id,
        signal: Signal::Ready,
        authority: Authority::Automatic,
        ..Candidate::default()
    }
}

#[test]
fn pause_unknown_authority_empty_and_duplicate_ids_all_fail_closed() {
    let disabled = Candidate {
        id: "a",
        ..Candidate::default()
    };
    assert_eq!(
        rank(
            &[ready("a"), disabled, ready("  "), Candidate::default()],
            false
        ),
        []
    );
    assert_eq!(decide(&[ready("b")], true), None);
    assert_eq!(rank(&[ready("a"), ready("b"), disabled], false)[0].index, 1);
}

#[test]
fn a_human_decision_does_not_hide_independent_work() {
    let items = [
        ready("z"),
        Candidate {
            signal: Signal::NeedsInput,
            blocked_work_count: 2,
            ..ready("ask")
        },
        ready("a"),
        Candidate {
            authority: Authority::Suggest,
            signal: Signal::Interrupted,
            ..ready("draft")
        },
    ];
    let results = rank(&items, false);
    assert_eq!(decide(&items, false).as_ref(), results.first());
    let order: Vec<_> = results
        .iter()
        .map(|d| (items[d.index].id, d.disposition))
        .collect();
    assert_eq!(
        order,
        [
            ("ask", Disposition::WaitForHuman),
            ("draft", Disposition::Suggest),
            ("a", Disposition::Run),
            ("z", Disposition::Run),
        ]
    );
}

#[test]
fn resident_scores_cap_stalling_failures_and_dependencies() -> Result<(), &'static str> {
    let activity = Activity {
        watched_pr_count: 2,
        watched_issue_count: 1,
        incomplete_count: 21,
        interrupted_count: 2,
        consecutive_failures: u32::MAX,
    };
    let failure = Observation {
        permission: "auto_fix",
        stop_reason: "ci_failed",
        pr_number: Some(1),
    };
    let fix = activity.attention("fix", failure, u64::MAX, u32::MAX);
    assert_eq!(
        fix.factors(),
        PriorityFactors {
            progress_score: 40,
            stall_score: 210,
            dependency_score: 300,
            near_completion_score: 60,
            total_score: 610,
        }
    );
    let monitoring = activity.monitoring("active").ok_or("監視対象")?;
    assert_eq!(monitoring.disposition(), Some(Disposition::Monitor));
    assert_eq!(monitoring.factors().total_score, 240);
    assert_eq!(Activity::default().monitoring("idle"), None);
    Ok(())
}

#[test]
fn completion_learning_replaces_a_boost_once_and_never_authorizes_execution() {
    let observed = Observation {
        permission: "auto_fix",
        stop_reason: "pr_merged",
        pr_number: Some(42),
    };
    let mut near = observed.candidate("done");
    near.near_completion_boost = 30;
    let mut factors = near.factors();
    assert_eq!(factors.total_score, 195);
    factors.set_completion_boost(true, 30);
    assert_eq!(factors, near.factors());
    factors.set_completion_boost(true, u64::MAX);
    assert_eq!(factors.total_score, u64::MAX);
    factors.set_completion_boost(true, 0);
    assert_eq!(factors.total_score, 165);
    assert_eq!(near.disposition(), Some(Disposition::WaitForHuman));
    let no_diff = Observation {
        stop_reason: "no_diff_confirm",
        ..observed
    };
    assert_eq!(
        no_diff.candidate("wait").factors().near_completion_score,
        105
    );
}

#[test]
fn automatic_actions_require_matching_permission_and_observation() {
    for (permission, reason, pr, allowed) in [
        ("observe", "disconnected", None, None),
        ("unknown", "disconnected", None, None),
        ("auto_resume", "rate_limit", None, Some(Action::AutoResume)),
        ("auto_fix", "disconnected", None, Some(Action::AutoResume)),
        ("auto_resume", "ci_failed", Some(42), None),
        ("auto_fix", "ci_failed", None, None),
        ("auto_fix", "ci_failed", Some(0), None),
        ("auto_fix", "ci_failed", Some(42), Some(Action::AutoFixPr)),
        (
            "auto_fix",
            "pr_review_comments",
            Some(2),
            Some(Action::AutoFixPr),
        ),
        ("auto_fix", "auth_required", Some(2), None),
        ("auto_fix", "pr_merged", Some(2), None),
        ("auto_fix", "new_reason", Some(2), None),
    ] {
        let observed = Observation {
            permission,
            stop_reason: reason,
            pr_number: pr,
        };
        let disposition = observed.candidate("task").disposition();
        assert_eq!(disposition == Some(Disposition::Run), allowed.is_some());
        for action in [Action::AutoResume, Action::AutoFixPr] {
            assert_eq!(observed.validate(action).is_ok(), Some(action) == allowed);
            assert_eq!(
                observed.recommended(Disposition::Run) == action,
                Some(action) == allowed
            );
        }
    }
}

fn target(key: &str) -> Target<'_> {
    Target {
        key,
        session: key,
        current_permission: Some("auto_resume"),
        observed: Observation {
            permission: "auto_resume",
            stop_reason: "disconnected",
            pr_number: None,
        },
    }
}

fn resume(key: &str) -> Choice<'_> {
    Choice {
        key: Some(key),
        session: key,
        action: Action::AutoResume,
    }
}

#[test]
fn ordering_is_not_authorization_and_a_batch_is_atomic() -> Result<(), SelectionError> {
    let targets = [target("a"), target("b"), target("c")];
    let order = Preference::Keys(&["c", "b"]);
    let selected = select(&targets, resume("a"), &[], order, false)?;
    let actual: Vec<_> = selected.iter().map(|s| (s.index, s.action)).collect();
    assert_eq!(
        actual,
        [(0, Some(Action::AutoResume)), (2, None), (1, None)]
    );
    let batch = [resume("b"), resume("a")];
    let authorized = select(&targets, resume("a"), &batch, order, false)?;
    assert_eq!(authorized[0].index, 1);
    assert_eq!(authorized[1].explicit_index, Some(1));
    assert_eq!(authorized[2].action, None);
    assert_eq!(
        select(&targets, resume("a"), &batch, order, true),
        Err(SelectionError::Paused)
    );
    let mut stale = targets;
    stale[1].current_permission = Some("observe");
    let denied = Err(SelectionError::Invalid(ActionError::Permission));
    assert_eq!(select(&stale, resume("a"), &batch, order, false), denied);
    stale[1].current_permission = None;
    assert_eq!(
        select(&stale, resume("a"), &batch, order, false),
        Err(SelectionError::Missing)
    );
    stale[1].current_permission = Some("auto_resume");
    stale[1].observed.permission = "observe";
    assert_eq!(select(&stale, resume("a"), &batch, order, false), denied);
    Ok(())
}

#[test]
fn ambiguous_sessions_conflicts_and_malformed_keys_cannot_select_a_target() {
    let targets = [
        target("a"),
        Target {
            session: "a",
            ..target("b")
        },
    ];
    let decision = |choice, actions: &[Choice<'_>]| {
        select(&targets, choice, actions, Preference::Original, false)
    };
    let first = resume("a");
    assert_eq!(
        decision(Choice { key: None, ..first }, &[]),
        Err(SelectionError::Ambiguous)
    );
    assert_eq!(
        decision(
            Choice {
                key: Some(" "),
                ..first
            },
            &[]
        ),
        Err(SelectionError::Missing)
    );
    assert_eq!(decision(resume("b"), &[]), Err(SelectionError::Mismatch));
    assert_eq!(
        decision(first, &[first, first]),
        Err(SelectionError::Duplicate)
    );
    let monitor = Choice {
        action: Action::Monitor,
        ..first
    };
    assert_eq!(
        decision(monitor, &[first]),
        Err(SelectionError::Contradiction)
    );
    assert_eq!(
        select(
            &[target("a"), target("a")],
            first,
            &[],
            Preference::Original,
            false
        ),
        Err(SelectionError::Ambiguous)
    );
}

#[test]
fn lifecycle_requires_selection_before_showing_an_action_in_progress() {
    let mut work = [
        (Action::EscalateAttention, false),
        (Action::AutoResume, false),
    ];
    assert_eq!(lifecycle(false, 1, 0, false, work), Lifecycle::WaitingHuman);
    work[1].1 = true;
    assert_eq!(lifecycle(false, 1, 0, false, work), Lifecycle::Acting);
    assert_eq!(lifecycle(false, 0, 1, false, work), Lifecycle::Disabled);
    assert_eq!(lifecycle(true, 1, 1, true, work), Lifecycle::Paused);
    assert_eq!(lifecycle(false, 1, 0, false, []), Lifecycle::Idle);
    assert_eq!(lifecycle(false, 1, 0, true, []), Lifecycle::Monitoring);
}

#[test]
fn deduplicate_continuous_decisions_but_allow_a_recurring_request() {
    let mut previous = None;
    assert!(should_record(&mut previous, "a", false));
    assert!(!should_record(&mut previous, "b", true));
    assert!(!should_record(&mut previous, "a", false));
    assert!(should_record(&mut previous, "b", false));
    let mut active = BTreeMap::new();
    let mut sequence = 0;
    let mut episode = |keys: &[&str]| {
        prompt_episodes(
            &mut active,
            &mut sequence,
            keys.iter().map(|s| (*s).to_owned()),
        )
    };
    assert_eq!(episode(&["a", "a"]), ["prompt:a:ep1"]);
    assert_eq!(episode(&["a"]), ["prompt:a:ep1"]);
    assert_eq!(episode(&[]), Vec::<String>::new());
    assert_eq!(episode(&["a"]), ["prompt:a:ep2"]);
}

#[test]
fn passive_monitoring_does_not_count_as_overload() {
    let stalled = (Action::EscalateAttention, 1);
    let quiet = observe([stalled, (Action::Monitor, 180_000)]);
    assert_eq!(quiet.stalled_count, 1);
    assert_eq!(quiet.wait_samples, [1, 180_000]);
    assert_eq!(quiet.pattern, None);
    assert_eq!(
        observe([stalled; 3]).pattern,
        Some(Pattern::ParallelOverload)
    );
    assert_eq!(
        observe([(Action::AutoResume, 180_000)]).pattern,
        Some(Pattern::ParallelOverload)
    );
    assert_eq!(
        observe([(Action::ConfirmNearCompletion, 0)]).pattern,
        Some(Pattern::SteadyCompletion)
    );
}

#[test]
fn generic_observations_use_the_same_topics_and_counter_evidence() {
    let overload = observe_signals([(Signal::NeedsInput, 180_000)]);
    assert_eq!(overload, observe([(Action::EscalateAttention, 180_000)]));
    assert_eq!(
        overload.pattern.map(Pattern::topic),
        Some((KarteCategory::ImprovableHabit, "parallel_task_load"))
    );
    let steady = observe_signals([(Signal::NearCompletion, 0)]);
    assert_eq!(
        steady.pattern.map(Pattern::topic),
        Some((KarteCategory::GoodHabit, "steady_completion"))
    );
    assert_eq!(
        steady
            .pattern
            .and_then(Pattern::counter_evidence)
            .map(|(category, topic, _)| (category, topic)),
        overload.pattern.map(Pattern::topic)
    );
}

#[test]
fn explicit_priority_outweighs_scores_but_cannot_bypass_guards() {
    let normal = Candidate {
        blocked_work_count: u32::MAX,
        ..ready("routine")
    };
    let high = Candidate {
        priority: Priority::High,
        authority: Authority::Suggest,
        ..ready("important")
    };
    let disabled = Candidate {
        priority: Priority::High,
        authority: Authority::Disabled,
        ..ready("blocked")
    };
    let decision = rank(&[normal, disabled, high], false);
    assert_eq!(decision.len(), 2);
    assert_eq!(decision[0].index, 2);
    assert_eq!(decision[0].disposition, Disposition::Suggest);
    assert!(decision[0].factors.total_score < decision[1].factors.total_score);
    assert_eq!(decision[1].disposition, Disposition::Run);
    assert_eq!(decide(&[high], true), None);
}
