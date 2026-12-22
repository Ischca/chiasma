use super::{
    apply, failed_dependents, next, summary, Directive, Dispatch, Event, ExecutionError, Status,
    Step, Summary,
};
use crate::delegation::{Availability, Plan, Task};

fn plan() -> Plan<&'static str> {
    let task = |role, deps| Task {
        role,
        objective: format!("{role}を担当する"),
        depends_on_indices: deps,
    };
    Plan {
        intent_summary: "実装と確認".into(),
        tasks: vec![
            task("調査", vec![]),
            task("実装", vec![0]),
            task("資料", vec![0]),
            task("検証", vec![1, 2]),
        ],
    }
}

#[test]
fn serial_launch_waits_for_verified_success_of_every_step() -> Result<(), ExecutionError> {
    let plan = plan();
    let mut steps = [Step::default(); 4];
    let action = |steps: &[Step]| next(&plan, steps, |_| Availability::Ready);
    assert_eq!(action(&steps)?, Directive::Launch(0));
    assert_eq!(
        next(&plan, &steps, |_| Availability::Paused)?,
        Directive::Wait
    );
    assert_eq!(
        next(&plan, &steps, |_| Availability::Unavailable)?,
        Directive::Failed
    );
    for index in 0..steps.len() {
        assert_eq!(action(&steps)?, Directive::Launch(index));
        assert!(apply(&plan, &mut steps, index, Event::Succeeded, 0).is_err());
        apply(&plan, &mut steps, index, Event::Started, 0)?;
        assert!(apply(&plan, &mut steps, index, Event::Started, 0).is_err());
        assert_eq!(action(&steps)?, Directive::Wait);
        apply(&plan, &mut steps, index, Event::AwaitingApproval, 0)?;
        assert_eq!(action(&steps)?, Directive::Wait);
        assert!(apply(&plan, &mut steps, index, Event::Succeeded, 0).is_err());
        apply(&plan, &mut steps, index, Event::Approved, 0)?;
        apply(&plan, &mut steps, index, Event::Succeeded, 0)?;
    }
    assert_eq!(action(&steps)?, Directive::Integrate);
    assert_eq!(summary(steps.map(|s| s.status)), Summary::Success);
    assert!(apply(&plan, &mut steps, 0, Event::Failed, 0).is_err());
    assert!(apply(&plan, &mut steps, 0, Event::Paused, 0).is_err());
    Ok(())
}

#[test]
fn failed_launch_and_run_share_a_budget_and_block_only_descendants() -> Result<(), ExecutionError> {
    let plan = plan();
    let mut steps = [Step::default(); 4];
    apply(&plan, &mut steps, 0, Event::Started, 1)?;
    apply(&plan, &mut steps, 0, Event::Succeeded, 1)?;
    apply(&plan, &mut steps, 1, Event::LaunchFailed, 1)?;
    assert_eq!(
        steps[1],
        Step {
            status: Status::Queued,
            failures: 1
        }
    );
    apply(&plan, &mut steps, 1, Event::Started, 1)?;
    apply(&plan, &mut steps, 1, Event::Failed, 1)?;
    assert_eq!(
        steps[1],
        Step {
            status: Status::Failed,
            failures: 2
        }
    );
    assert_eq!(steps[3].status, Status::Failed);
    assert_eq!(steps[2].status, Status::Queued);
    assert_eq!(
        next(&plan, &steps, |_| Availability::Ready)?,
        Directive::Failed
    );
    assert_eq!(summary(steps.map(|s| s.status)), Summary::Pending);
    apply(&plan, &mut steps, 2, Event::Rejected, 1)?;
    assert_eq!(summary(steps.map(|s| s.status)), Summary::PartialFailure);
    Ok(())
}

#[test]
fn pausing_rejects_late_events_and_requires_explicit_resume() -> Result<(), ExecutionError> {
    let plan = plan();
    let mut steps = [Step::default(); 4];
    apply(&plan, &mut steps, 0, Event::Started, 2)?;
    apply(&plan, &mut steps, 0, Event::Paused, 2)?;
    assert_eq!(
        next(&plan, &steps, |_| Availability::Ready)?,
        Directive::Wait
    );
    for event in [Event::Succeeded, Event::Started, Event::Failed] {
        assert_eq!(
            apply(&plan, &mut steps, 0, event, 2),
            Err(ExecutionError::InvalidTransition)
        );
    }
    apply(&plan, &mut steps, 0, Event::Resumed, 2)?;
    assert_eq!(
        next(&plan, &steps, |_| Availability::Ready)?,
        Directive::Launch(0)
    );
    apply(&plan, &mut steps, 0, Event::Rejected, 2)?;
    assert_eq!(summary(steps.map(|s| s.status)), Summary::Failure);
    assert!(steps.iter().all(|s| s.failures == 0));
    Ok(())
}

#[test]
fn dispatch_reserves_ready_workers_once_and_waits_for_every_dependency() {
    let mut dispatch = Dispatch::new(["作業中", "承認待ち"]);
    for worker in ["作業中", "承認待ち"] {
        assert!(!dispatch.reserve(worker, Status::Queued, Availability::Ready, []));
    }
    for dependency in [None, Some(Status::Running), Some(Status::Failed)] {
        assert!(!dispatch.reserve(
            "検証",
            Status::Queued,
            Availability::Ready,
            [Some(Status::Completed), dependency]
        ));
    }
    assert!(!dispatch.reserve("検証", Status::Queued, Availability::Paused, []));
    assert!(dispatch.reserve(
        "検証",
        Status::Queued,
        Availability::Ready,
        [Some(Status::Completed)]
    ));
    assert!(!dispatch.reserve("検証", Status::Queued, Availability::Ready, []));
    assert!(dispatch.reserve("資料", Status::Queued, Availability::Ready, []));
}

#[test]
fn malformed_or_conflicting_history_cannot_start_or_finish() {
    let mut plan = plan();
    let mut steps = [Step::default(); 4];
    let ready = |_: &&str| Availability::Ready;
    assert!(next(&plan, &steps[..3], ready).is_err());
    assert_eq!(
        apply(&plan, &mut steps, 4, Event::Started, 1),
        Err(ExecutionError::UnknownStep)
    );
    assert!(apply(&plan, &mut steps, 3, Event::Started, 1).is_err());
    assert_eq!(steps, [Step::default(); 4]);
    steps[3].status = Status::Completed;
    assert_eq!(
        next(&plan, &steps, ready),
        Err(ExecutionError::InconsistentState)
    );
    steps[3].status = Status::Queued;
    steps[0].status = Status::Completed;
    steps[1].status = Status::AwaitingApproval;
    steps[2].status = Status::Running;
    plan.tasks[2].role = plan.tasks[1].role;
    assert_eq!(
        next(&plan, &steps, ready),
        Err(ExecutionError::InconsistentState)
    );
    plan.tasks[2].depends_on_indices = vec![usize::MAX];
    assert!(matches!(
        next(&plan, &steps, ready),
        Err(ExecutionError::InvalidPlan(_))
    ));
    assert_eq!(summary([]), Summary::Pending);
    assert_eq!(Status::from_key("invalid"), None);
    assert_eq!(
        failed_dependents(3, [(3, 1), (1, 2), (2, 3), (4, 5)]),
        [1, 2].into()
    );
}

#[test]
fn retry_does_not_overflow_or_bypass_a_worker_pause() -> Result<(), ExecutionError> {
    let started = Step::default().transition(Event::Started, Availability::Ready, 1)?;
    for event in [Event::Succeeded, Event::AwaitingApproval] {
        assert!(started.transition(event, Availability::Paused, 1).is_err());
        assert!(started
            .transition(event, Availability::Unavailable, 1)
            .is_err());
    }
    let held = started.transition(Event::Failed, Availability::Paused, 1)?;
    assert_eq!(held.status, Status::Paused);
    assert_eq!(held.failures, 1);
    assert!(held
        .transition(Event::Resumed, Availability::Unavailable, 1)
        .is_err());
    assert_eq!(
        started
            .transition(Event::Failed, Availability::Unavailable, 1)?
            .status,
        Status::Failed
    );
    let overflow = Step {
        failures: u32::MAX,
        ..started
    };
    assert_eq!(
        overflow
            .transition(Event::Failed, Availability::Ready, u32::MAX)?
            .status,
        Status::Failed
    );
    Ok(())
}
