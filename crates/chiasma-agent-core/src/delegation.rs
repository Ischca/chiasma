//! 委任計画と実行順の検証。担当者の型、権限の正本、起動方法はアプリ側で定める。
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task<R> {
    pub role: R,
    pub objective: String,
    /// 先に完了している必要があるタスクの添字。計画内で自分より前のものだけを指定する。
    pub depends_on_indices: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan<R> {
    pub intent_summary: String,
    pub tasks: Vec<Task<R>>,
}

/// 外部に由来する目標や担当者の情報はエラーに含めない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    EmptyPlan,
    EmptyObjective { task: usize },
    UnauthorizedRole { task: usize },
    InvalidDependency { task: usize, dependency: usize },
}

impl<R> Plan<R> {
    /// 全件が有効と分かるまで、ホスト側でも担当者の確保や依頼の送信は行わない。
    ///
    /// # Errors
    /// 空の計画・目標、許可されていない担当者、範囲外・自己・前方参照を拒否する。
    pub fn validate(&self, mut authorized: impl FnMut(&R) -> bool) -> Result<(), PlanError> {
        if self.tasks.is_empty() {
            return Err(PlanError::EmptyPlan);
        }
        for (task, step) in self.tasks.iter().enumerate() {
            if !authorized(&step.role) {
                return Err(PlanError::UnauthorizedRole { task });
            }
            if step.objective.trim().is_empty() {
                return Err(PlanError::EmptyObjective { task });
            }
            for &dependency in &step.depends_on_indices {
                // 全ての辺が小さい添字に向くため、依存先が存在し、循環も起きない。
                if dependency >= task {
                    return Err(PlanError::InvalidDependency { task, dependency });
                }
            }
        }
        Ok(())
    }

    /// 計画を検証し、引き継ぎの順番を保って重複する依存先をまとめる。
    ///
    /// # Errors
    /// [`Self::validate`] と同じ条件で計画全体を拒否する。
    pub fn normalized(mut self, authorized: impl FnMut(&R) -> bool) -> Result<Self, PlanError> {
        self.validate(authorized)?;
        for task in &mut self.tasks {
            let mut seen = HashSet::new();
            task.depends_on_indices.retain(|index| seen.insert(*index));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Ready,
    Paused,
    /// 終了済み、または担当者を特定できない。
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    Requeue,
    Hold,
    Stop,
}

impl Availability {
    /// 不明な依存先は未完了として渡す。依存先がない場合は直ちに実行できる。
    #[must_use]
    pub fn can_dispatch(self, queued: bool, completed: impl IntoIterator<Item = bool>) -> bool {
        queued && self == Self::Ready && completed.into_iter().all(|done| done)
    }

    /// 初回を含む累積失敗回数で判定する。再試行上限が 0 なら初回失敗で打ち切る。
    /// 権限の拒否など、再試行できない失敗はホストが直接打ち切る。
    #[must_use]
    pub fn after_failure(self, failures: u32, max_retries: u32) -> RetryDecision {
        if failures == 0 || failures > max_retries {
            return RetryDecision::Stop;
        }
        match self {
            Self::Ready => RetryDecision::Requeue,
            Self::Paused => RetryDecision::Hold,
            Self::Unavailable => RetryDecision::Stop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Availability, Plan, PlanError, RetryDecision, Task};

    fn task(role: &str, deps: &[usize]) -> Task<String> {
        Task {
            role: role.to_owned(),
            objective: "確認する".to_owned(),
            depends_on_indices: deps.to_vec(),
        }
    }

    #[test]
    fn rejects_empty_or_unauthorized_work() {
        let mut plan = Plan {
            intent_summary: "調査".to_owned(),
            tasks: vec![],
        };
        assert_eq!(plan.validate(|_| true), Err(PlanError::EmptyPlan));
        plan.tasks = vec![task("read", &[]), task("write", &[0])];
        assert_eq!(
            plan.validate(|r| r == "read"),
            Err(PlanError::UnauthorizedRole { task: 1 })
        );
        plan.tasks[1].objective = "　 ".to_owned();
        assert_eq!(
            plan.validate(|_| true),
            Err(PlanError::EmptyObjective { task: 1 })
        );
    }

    #[test]
    fn disallows_self_cycles_and_missing_indices() {
        let mut plan = Plan {
            intent_summary: "確認".to_owned(),
            tasks: vec![task("A", &[]), task("B", &[0])],
        };
        for dependency in [0, 1, usize::MAX] {
            plan.tasks[0].depends_on_indices = vec![dependency];
            assert_eq!(
                plan.validate(|_| true),
                Err(PlanError::InvalidDependency {
                    task: 0,
                    dependency
                })
            );
        }
    }

    #[test]
    fn preserves_first_dependency_order_and_requires_all_results() -> Result<(), PlanError> {
        let plan = Plan {
            intent_summary: "比較".to_owned(),
            tasks: vec![task("A", &[]), task("B", &[]), task("C", &[1, 0, 1, 0])],
        }
        .normalized(|_| true)?;
        let deps = &plan.tasks[2].depends_on_indices;
        assert_eq!(deps, &[1, 0]);
        for (results, allowed) in [
            ([false, false], false),
            ([false, true], false),
            ([true, false], false),
            ([true, true], true),
        ] {
            assert_eq!(
                Availability::Ready.can_dispatch(true, deps.iter().map(|&i| results[i])),
                allowed
            );
        }
        Ok(())
    }

    #[test]
    fn holds_paused_work_and_limits_retries() {
        let ready = Availability::Ready;
        assert!(ready.can_dispatch(true, []));
        assert!(!ready.can_dispatch(false, [true]));
        assert!(!Availability::Paused.can_dispatch(true, [true]));
        assert!(!Availability::Unavailable.can_dispatch(true, []));
        assert_eq!(ready.after_failure(1, 0), RetryDecision::Stop);
        assert_eq!(ready.after_failure(1, 2), RetryDecision::Requeue);
        assert_eq!(ready.after_failure(2, 2), RetryDecision::Requeue);
        assert_eq!(ready.after_failure(3, 2), RetryDecision::Stop);
        assert_eq!(
            Availability::Paused.after_failure(1, 2),
            RetryDecision::Hold
        );
        assert_eq!(
            Availability::Paused.after_failure(3, 2),
            RetryDecision::Stop
        );
        assert_eq!(
            Availability::Unavailable.after_failure(1, 2),
            RetryDecision::Stop
        );
    }
}
