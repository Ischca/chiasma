//! 監視対象の優先順位と次の対応を決める。権限は推論結果から作らず、
//! 呼び出し元が対象ごとに確認した値を渡す。実行直前にも同じ権限を確認する。
use std::collections::HashSet;

pub mod feedback;
pub mod resident;
pub mod selection;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Signal {
    Ready,
    Interrupted,
    NeedsInput,
    NearCompletion,
    #[default]
    Monitoring,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Authority {
    #[default]
    Disabled,
    Suggest,
    Automatic,
}

/// 本人が指定した優先度。作業の文面や推論結果から権限や優先度を引き上げない。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    #[default]
    Normal,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Run,
    Suggest,
    WaitForHuman,
    Monitor,
}

/// 既存の作業記録がある場合の補足情報。未指定でも個別の作業を比較できる。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub watched_changes: u32,
    pub watched_issues: u32,
    pub interruptions: u32,
    pub linked_change: bool,
    pub merged: bool,
    pub stalled: Option<bool>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Candidate<'a> {
    /// 現在の候補一覧で一意な識別子。推論結果の文字列は使わない。
    pub id: &'a str,
    pub signal: Signal,
    pub authority: Authority,
    pub priority: Priority,
    pub waiting_ms: u64,
    /// この作業を終えると進められる後続作業の件数。
    pub blocked_work_count: u32,
    pub consecutive_failures: u32,
    pub near_completion_boost: u64,
    pub progress: Progress,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PriorityFactors {
    pub progress_score: u64,
    pub stall_score: u64,
    pub dependency_score: u64,
    pub near_completion_score: u64,
    pub total_score: u64,
}

impl PriorityFactors {
    fn new(progress: u64, stall: u64, dependency: u64, near_completion: u64) -> Self {
        Self {
            progress_score: progress,
            stall_score: stall,
            dependency_score: dependency,
            near_completion_score: near_completion,
            total_score: progress + stall + dependency + near_completion,
        }
    }

    /// モデルへの提示前と採用後の両方で評価するため、加点は常に基準値から一度だけ行う。
    /// 学習で調整できるのは優先度だけで、権限や対応の種類は変えない。
    pub fn set_completion_boost(&mut self, merged: bool, amount: u64) {
        let base: u64 = if merged { 120 } else { 105 };
        self.near_completion_score = base.saturating_add(amount);
        self.total_score = self
            .progress_score
            .saturating_add(self.stall_score)
            .saturating_add(self.dependency_score)
            .saturating_add(self.near_completion_score);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    /// 並べ替え前の入力に対応する添字。
    pub index: usize,
    pub disposition: Disposition,
    pub factors: PriorityFactors,
}

impl Candidate<'_> {
    /// 本人の判断や確認が必要な情報は、自動対応が許可されていても実行しない。
    #[must_use]
    pub fn disposition(&self) -> Option<Disposition> {
        if self.id.trim().is_empty() || self.authority == Authority::Disabled {
            return None;
        }
        Some(match self.signal {
            Signal::Monitoring => Disposition::Monitor,
            Signal::NeedsInput | Signal::NearCompletion => Disposition::WaitForHuman,
            Signal::Ready | Signal::Interrupted if self.authority == Authority::Automatic => {
                Disposition::Run
            }
            Signal::Ready | Signal::Interrupted => Disposition::Suggest,
        })
    }

    #[must_use]
    pub fn factors(&self) -> PriorityFactors {
        let progress = self.progress;
        let changes = u64::from(progress.watched_changes);
        let failures = u64::from(self.consecutive_failures.min(5)) * 10;
        let blocked = u64::from(self.blocked_work_count);
        if self.signal == Signal::Monitoring {
            return PriorityFactors::new(
                changes * 20 + u64::from(progress.watched_issues) * 10,
                u64::from(progress.interruptions) * 25 + failures,
                blocked.min(10) * 5,
                if changes > 0 { 40 } else { 5 },
            );
        }
        let stalled = progress.stalled.unwrap_or(matches!(
            self.signal,
            Signal::NeedsInput | Signal::Interrupted
        ));
        let mut factors = PriorityFactors::new(
            if progress.linked_change { 30 } else { 15 } + changes * 5,
            (self.waiting_ms / 60_000).min(120) + if stalled { 40 } else { 15 } + failures,
            blocked.min(20) * 15,
            if progress.linked_change { 60 } else { 10 },
        );
        if self.signal == Signal::NearCompletion {
            factors.set_completion_boost(progress.merged, self.near_completion_boost);
        }
        factors
    }
}

/// 停止中は候補を返さない。同一 ID が複数あれば、片方の権限がもう一方に
/// 適用されないようにすべて除外する。確認待ちと独立した作業は一覧に残す。
/// 本人が指定した優先度、進捗などの合計点、ID の順で並べる。
#[must_use]
pub fn rank(candidates: &[Candidate<'_>], paused: bool) -> Vec<Decision> {
    if paused {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let duplicates: HashSet<_> = candidates
        .iter()
        .filter_map(|c| (!seen.insert(c.id)).then_some(c.id))
        .collect();
    let mut ranked: Vec<_> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| !duplicates.contains(c.id))
        .filter_map(|(index, c)| {
            Some(Decision {
                index,
                disposition: c.disposition()?,
                factors: c.factors(),
            })
        })
        .collect();
    ranked.sort_by_key(|d| {
        (
            std::cmp::Reverse(candidates[d.index].priority),
            std::cmp::Reverse(d.factors.total_score),
            candidates[d.index].id,
        )
    });
    ranked
}

/// 最優先の判断を返す。実行可能な候補をすべて調べるときは [`rank`] を使う。
#[must_use]
pub fn decide(candidates: &[Candidate<'_>], paused: bool) -> Option<Decision> {
    rank(candidates, paused).into_iter().next()
}

#[cfg(test)]
mod tests;
