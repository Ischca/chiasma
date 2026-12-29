//! 委任した計画の進行。実際の起動・権限の照合・結果の永続化は呼び出し元が扱う。
//! 直列処理は [`next`] と [`apply`]、複数計画を並べる場合は [`Dispatch`] と
//! [`Step::transition`] を使い、同じ担当者や承認待ちの作業を重複して起動しない。
use crate::delegation::{Availability, Plan, PlanError, RetryDecision};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Queued,
    Running,
    AwaitingApproval,
    Paused,
    Completed,
    Failed,
}

impl Status {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    #[must_use]
    pub fn from_key(raw: &str) -> Option<Self> {
        Some(match raw {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "awaiting_approval" => Self::AwaitingApproval,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => return None,
        })
    }

    /// 承認を待つ既存の実行も担当者を占有している。
    #[must_use]
    pub const fn occupies_worker(self) -> bool {
        matches!(self, Self::Running | Self::AwaitingApproval)
    }

    #[must_use]
    pub const fn finished(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Summary {
    Pending,
    Success,
    PartialFailure,
    Failure,
}

/// 全タスクが終わった後の報告種別。空の計画、未完了、部分失敗を成功と取り違えない。
pub fn summary(steps: impl IntoIterator<Item = Status>) -> Summary {
    let mut completed = false;
    let mut failed = false;
    for status in steps {
        match status {
            Status::Completed => completed = true,
            Status::Failed => failed = true,
            _ => return Summary::Pending,
        }
    }
    match (completed, failed) {
        (true, false) => Summary::Success,
        (true, true) => Summary::PartialFailure,
        (false, true) => Summary::Failure,
        (false, false) => Summary::Pending,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Step {
    pub status: Status,
    pub failures: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Directive {
    Launch(usize),
    Wait,
    Integrate,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Started,
    AwaitingApproval,
    Approved,
    Succeeded,
    Failed,
    /// 実プロセスが起動できなかった。実行中の失敗と同じ再試行枠を使う。
    LaunchFailed,
    /// 権限の喪失、実行者の廃止、中断後の結果不明など、再試行できない場合。
    Rejected,
    Paused,
    Resumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionError {
    InvalidPlan(PlanError),
    InconsistentState,
    UnknownStep,
    InvalidTransition,
}

impl Step {
    /// 1件の状態を進める。遅れて届いた成功や失敗で中断後の状態を上書きしない。
    ///
    /// # Errors
    /// 起動前や終了後の完了通知など、現在の状態で受け付けられないイベントを拒否する。
    pub fn transition(
        self,
        event: Event,
        availability: Availability,
        max_retries: u32,
    ) -> Result<Self, ExecutionError> {
        let ready = availability == Availability::Ready;
        let status = match (self.status, event) {
            (Status::Queued, Event::Started) if ready && self.failures <= max_retries => {
                Status::Running
            }
            (Status::Running, Event::AwaitingApproval) if ready => Status::AwaitingApproval,
            (Status::AwaitingApproval, Event::Approved) if ready => Status::Running,
            (Status::Running, Event::Succeeded) if ready => Status::Completed,
            (Status::Queued, Event::LaunchFailed)
            | (Status::Running | Status::AwaitingApproval, Event::Failed) => {
                return Ok(self.after_failure(availability, max_retries));
            }
            (s, Event::Rejected) if !s.finished() => Status::Failed,
            (s, Event::Paused) if !s.finished() => Status::Paused,
            (Status::Paused, Event::Resumed) if ready => Status::Queued,
            _ => return Err(ExecutionError::InvalidTransition),
        };
        Ok(Self { status, ..self })
    }

    fn after_failure(self, availability: Availability, max_retries: u32) -> Self {
        let Some(failures) = self.failures.checked_add(1) else {
            return Self {
                status: Status::Failed,
                ..self
            };
        };
        let status = match availability.after_failure(failures, max_retries) {
            RetryDecision::Requeue => Status::Queued,
            RetryDecision::Hold => Status::Paused,
            RetryDecision::Stop => Status::Failed,
        };
        Self { status, failures }
    }
}

/// 一回の起動候補の選定で使う。すでに実行中の担当者と新しい割り当てを同時に管理する。
pub struct Dispatch<R> {
    occupied: Vec<R>,
}

impl<R: Eq> Dispatch<R> {
    pub fn new(occupied: impl IntoIterator<Item = R>) -> Self {
        Self {
            occupied: occupied.into_iter().collect(),
        }
    }

    /// 依存先が不明・未完了の間は担当者を確保しない。
    pub fn reserve(
        &mut self,
        worker: R,
        status: Status,
        availability: Availability,
        dependencies: impl IntoIterator<Item = Option<Status>>,
    ) -> bool {
        let completed = dependencies
            .into_iter()
            .map(|d| d == Some(Status::Completed));
        if !availability.can_dispatch(status == Status::Queued, completed)
            || self.occupied.contains(&worker)
        {
            return false;
        }
        self.occupied.push(worker);
        true
    }
}

/// 失敗したタスクを前提とする保留中の作業だけをたどる。辺は (先行, 後続) の順。
/// 保存データを読み直す場合にも、壊れた依存関係で無限に巡回しない。
pub fn failed_dependents<K: Eq + Hash + Copy>(
    failed: K,
    edges: impl IntoIterator<Item = (K, K)>,
) -> HashSet<K> {
    let mut downstream = HashMap::<K, Vec<K>>::new();
    for (parent, child) in edges {
        downstream.entry(parent).or_default().push(child);
    }
    let mut seen = HashSet::from([failed]);
    let mut pending = vec![failed];
    while let Some(parent) = pending.pop() {
        for child in downstream.remove(&parent).unwrap_or_default() {
            if seen.insert(child) {
                pending.push(child);
            }
        }
    }
    seen.remove(&failed);
    seen
}

fn validate<R: Eq>(plan: &Plan<R>, steps: &[Step]) -> Result<(), ExecutionError> {
    plan.validate(|_| true)
        .map_err(ExecutionError::InvalidPlan)?;
    if steps.len() != plan.tasks.len() {
        return Err(ExecutionError::InconsistentState);
    }
    let mut active = Vec::new();
    for (task, step) in plan.tasks.iter().zip(steps) {
        if step.status.occupies_worker() {
            if active.contains(&&task.role) {
                return Err(ExecutionError::InconsistentState);
            }
            active.push(&task.role);
        }
        if (step.status.occupies_worker() || step.status == Status::Completed)
            && task
                .depends_on_indices
                .iter()
                .any(|&i| steps[i].status != Status::Completed)
        {
            return Err(ExecutionError::InconsistentState);
        }
    }
    Ok(())
}

/// 直列ホストでの次の操作。計画と同じ順に状態を渡す。起動中・承認待ち・停止中は待機する。
/// 最後の結果を確認するまでは統合しない。本人と対象の権限は起動直前にも再照合する。
///
/// # Errors
/// 空や壊れた計画、件数や依存関係に矛盾のある復元状態を拒否する。
pub fn next<R: Eq>(
    plan: &Plan<R>,
    steps: &[Step],
    mut available: impl FnMut(&R) -> Availability,
) -> Result<Directive, ExecutionError> {
    validate(plan, steps)?;
    if steps.iter().any(|s| s.status == Status::Failed) {
        return Ok(Directive::Failed);
    }
    if steps
        .iter()
        .any(|s| s.status.occupies_worker() || s.status == Status::Paused)
    {
        return Ok(Directive::Wait);
    }
    let Some(index) = steps.iter().position(|s| s.status == Status::Queued) else {
        return Ok(Directive::Integrate);
    };
    let task = &plan.tasks[index];
    let availability = available(&task.role);
    if availability == Availability::Unavailable {
        return Ok(Directive::Failed);
    }
    let deps = task
        .depends_on_indices
        .iter()
        .map(|&i| Some(steps[i].status));
    let dispatchable =
        Dispatch::new([]).reserve(&task.role, steps[index].status, availability, deps);
    Ok(if dispatchable {
        Directive::Launch(index)
    } else {
        Directive::Wait
    })
}

/// 直列の進行記録にイベントを反映する。失敗が確定したら、その前提を失った後続も止める。
/// 実行者の起動記録と戻ってきた結果の対応は、呼び出し側が確認する。
///
/// # Errors
/// 不正な計画・添字・状態遷移・依存順違反の場合、状態を変更せずに失敗する。
pub fn apply<R: Eq>(
    plan: &Plan<R>,
    steps: &mut [Step],
    index: usize,
    event: Event,
    max_retries: u32,
) -> Result<(), ExecutionError> {
    validate(plan, steps)?;
    let current = *steps.get(index).ok_or(ExecutionError::UnknownStep)?;
    if matches!(event, Event::Started | Event::LaunchFailed)
        && next(plan, steps, |_| Availability::Ready)? != Directive::Launch(index)
    {
        return Err(ExecutionError::InvalidTransition);
    }
    let updated = current.transition(event, Availability::Ready, max_retries)?;
    steps[index] = updated;
    if updated.status == Status::Failed {
        let edges = plan.tasks.iter().enumerate().flat_map(|(child, task)| {
            task.depends_on_indices
                .iter()
                .map(move |&parent| (parent, child))
        });
        for child in failed_dependents(index, edges) {
            steps[child].status = Status::Failed;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
