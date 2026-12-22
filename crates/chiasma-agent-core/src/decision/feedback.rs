//! 判断の履歴と観測。取得、保存、学習の許可は呼び出し元が管理する。
use super::resident::Action;
use super::Signal;
use crate::karte::KarteCategory;
use std::collections::{BTreeMap, HashSet};

/// 同じ判断が続く間は一度だけ記録し、一時停止中の評価では更新しない。
pub fn should_record<T: Eq>(previous: &mut Option<T>, current: T, paused: bool) -> bool {
    if paused || previous.as_ref() == Some(&current) {
        return false;
    }
    *previous = Some(current);
    true
}

/// 確認待ちが続く間は同じ番号を使い、消えてから再発した場合にだけ振り直す。
pub fn prompt_episodes(
    active: &mut BTreeMap<String, u64>,
    sequence: &mut u64,
    current: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut keys = Vec::new();
    for key in current {
        if !seen.insert(key.clone()) {
            continue;
        }
        let number = active.entry(key.clone()).or_insert_with(|| {
            *sequence = sequence.saturating_add(1);
            *sequence
        });
        keys.push(format!("prompt:{key}:ep{number}"));
    }
    active.retain(|key, _| seen.contains(key));
    keys
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    ParallelOverload,
    SteadyCompletion,
}

impl Pattern {
    /// 学習が許可された場合に使うカルテの定型項目。
    #[must_use]
    pub fn topic(self) -> (KarteCategory, &'static str) {
        match self {
            Self::ParallelOverload => (KarteCategory::ImprovableHabit, "parallel_task_load"),
            Self::SteadyCompletion => (KarteCategory::GoodHabit, "steady_completion"),
        }
    }

    /// 過去の推定を固定しないため、進め方が変わった事例も記録対象とする。
    #[must_use]
    pub fn counter_evidence(self) -> Option<(KarteCategory, &'static str, &'static str)> {
        match self {
            Self::ParallelOverload => None,
            Self::SteadyCompletion => {
                let (category, topic) = Self::ParallelOverload.topic();
                Some((category, topic, "停滞を増やさず完了間近の作業へ収束できた"))
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observations {
    pub stalled_count: u64,
    pub wait_samples: Vec<u64>,
    pub pattern: Option<Pattern>,
}

/// 推論を採用した後の実際の対応から観測を作る。
pub fn observe(items: impl IntoIterator<Item = (Action, u64)>) -> Observations {
    observe_signals(items.into_iter().map(|(action, waiting_ms)| {
        let signal = match action {
            Action::EscalateAttention => Signal::NeedsInput,
            Action::AutoResume => Signal::Interrupted,
            Action::AutoFixPr => Signal::Ready,
            Action::ConfirmNearCompletion => Signal::NearCompletion,
            Action::Monitor | Action::None => Signal::Monitoring,
        };
        (signal, waiting_ms)
    }))
}

/// 対象ごとに現在の状況と待ち時間を渡す。監視だけの案件が長く待っても、
/// 作業が停滞した証拠にはしない。記録や送信は行わない。
pub fn observe_signals(items: impl IntoIterator<Item = (Signal, u64)>) -> Observations {
    let mut facts = Observations::default();
    let mut long_wait = false;
    let mut near_completion = false;
    for (signal, waiting_ms) in items {
        if waiting_ms > 0 {
            facts.wait_samples.push(waiting_ms);
        }
        if matches!(signal, Signal::NeedsInput | Signal::Interrupted) {
            facts.stalled_count += 1;
        }
        long_wait |= waiting_ms >= 180_000 && signal != Signal::Monitoring;
        near_completion |= signal == Signal::NearCompletion;
    }
    facts.pattern = match facts.stalled_count {
        0 if near_completion => Some(Pattern::SteadyCompletion),
        1..=2 if long_wait => Some(Pattern::ParallelOverload),
        3.. => Some(Pattern::ParallelOverload),
        _ => None,
    };
    facts
}
