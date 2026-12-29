//! 計画時と起動時の間で停止や対象の変更が起きても、古い判断では起動しない。
//! 観測時計の単位はホストで統一する。実際の権限確認と副作用はホストに委ねる。

use crate::decision::resident::Lifecycle;
use crate::decision::Disposition;
use crate::orchestration::Turn;
use std::collections::HashSet;
use std::hash::Hash;

pub const MAX_BACKOFF_SECS: u64 = 1_800;

#[must_use]
pub fn backoff_secs(consecutive_failures: u32) -> u64 {
    let exp = consecutive_failures.saturating_sub(1).min(6);
    (30_u64.saturating_mul(1_u64 << exp)).min(MAX_BACKOFF_SECS)
}

#[must_use]
pub fn due(now: u64, previous: u64, interval: u64, not_before: u64) -> bool {
    now >= not_before && now >= previous && now - previous >= interval
}

/// モデルや画面が並べた順序は維持するが、権限をここから増やすことはできない。
pub struct Selected<K, T> {
    pub key: K,
    pub action: T,
    pub disposition: Disposition,
}

/// 実行直前にホストが読み直した対象。失効した権限は None として返す。
pub struct Current<P> {
    pub generation: u64,
    pub paused: bool,
    pub permit: P,
}

/// 判断を確定した世代の起動枠。同じ対象を同じ判断で二度起動しない。
#[derive(Clone, Copy)]
pub struct Cycle {
    turn: Turn,
    limit: usize,
}

impl Cycle {
    #[must_use]
    pub fn begin(
        generation: u64,
        state: Lifecycle,
        authorized: bool,
        limit: usize,
    ) -> Option<Self> {
        if state != Lifecycle::Acting || limit == 0 {
            return None;
        }
        let turn = Turn::begin(generation, false, authorized).ok()?;
        Some(Self { turn, limit })
    }

    /// 起動ごとに最新状態で許可を取り直す。計画後の停止・再開で残り全件を失効させる。
    /// 一つの対象だけの権限が消えた場合、他の独立した作業は継続する。
    pub fn dispatch<K: Eq + Hash, T, P, R>(
        self,
        selected: impl IntoIterator<Item = Selected<K, T>>,
        mut refresh: impl FnMut(&T) -> Option<Current<P>>,
        mut launch: impl FnMut(T, P) -> R,
    ) -> Vec<R> {
        let mut seen = HashSet::new();
        let mut dispatched = Vec::new();
        for entry in selected {
            if entry.disposition != Disposition::Run || !seen.insert(entry.key) {
                continue;
            }
            let Some(current) = refresh(&entry.action) else {
                continue;
            };
            if !self.turn.accepts(current.generation, current.paused, true) {
                break;
            }
            dispatched.push(launch(entry.action, current.permit));
            if dispatched.len() >= self.limit {
                break;
            }
        }
        dispatched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_both_clocks_and_saturates_backoff() {
        assert!(!due(10, 11, 0, 0));
        assert!(!due(10, 5, 6, 0));
        assert!(!due(10, 5, 4, 11));
        assert!(due(11, 5, 6, 11));
        assert_eq!(backoff_secs(1), 30);
        assert_eq!(backoff_secs(2), 60);
        assert_eq!(backoff_secs(u32::MAX), MAX_BACKOFF_SECS);
    }

    #[test]
    fn only_active_authorized_work_can_start() {
        for state in [
            Lifecycle::Idle,
            Lifecycle::Disabled,
            Lifecycle::Paused,
            Lifecycle::Monitoring,
            Lifecycle::WaitingHuman,
        ] {
            assert!(Cycle::begin(1, state, true, 1).is_none());
        }
        assert!(Cycle::begin(1, Lifecycle::Acting, false, 1).is_none());
        assert!(Cycle::begin(1, Lifecycle::Acting, true, 0).is_none());
    }

    fn entries() -> impl Iterator<Item = Selected<u32, u32>> {
        [9, 7, 3, 7, 5, 1].into_iter().map(|n| Selected {
            key: n,
            action: n,
            disposition: if n == 9 {
                Disposition::Suggest
            } else {
                Disposition::Run
            },
        })
    }

    #[test]
    fn checks_fresh_permits_in_order_and_consumes_only_launch_slots() -> Result<(), &'static str> {
        let cycle = Cycle::begin(3, Lifecycle::Acting, true, 2).ok_or("inactive")?;
        let mut checked = Vec::new();
        let launched = cycle.dispatch(
            entries(),
            |&n| {
                checked.push(n);
                (n != 3).then_some(Current {
                    generation: 3,
                    paused: false,
                    permit: n + 10,
                })
            },
            |a, p| (a, p),
        );
        assert_eq!(checked, [7, 3, 5]);
        assert_eq!(launched, [(7, 17), (5, 15)]);
        Ok(())
    }

    #[test]
    fn stops_remaining_launches_even_when_already_resumed() -> Result<(), &'static str> {
        for (generation, paused) in [(2, false), (1, true)] {
            let cycle = Cycle::begin(1, Lifecycle::Acting, true, 6).ok_or("inactive")?;
            let launched = cycle.dispatch(
                entries(),
                |&n| {
                    Some(Current {
                        generation: if n == 3 { generation } else { 1 },
                        paused: n == 3 && paused,
                        permit: (),
                    })
                },
                |a, ()| a,
            );
            assert_eq!(launched, [7]);
        }
        Ok(())
    }
}
