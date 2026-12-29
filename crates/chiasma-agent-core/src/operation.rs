//! 操作単位の実行許可、承認待ちキューの整理、自動着手の再試行抑止を判定する。
//! 設定の読み書き、コマンド実行、履歴保存、画面文言への変換は呼び出し元が担う。

use crate::decision::Authority;

pub const AUTO_START_RETRY_COOLDOWN_SECS: u64 = 300;
pub const AUTO_START_MAX_CONSECUTIVE_FAILURES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateDenied {
    Paused,
    Disabled,
    Denied,
    ApprovalRequired,
}

/// 対象が無効なら [`Authority::Disabled`]、有効なら親と要求のうち厳しいほうを返す。
#[must_use]
pub const fn effective_authority(
    enabled: bool,
    parent: Authority,
    requested: Authority,
) -> Authority {
    if !enabled {
        return Authority::Disabled;
    }
    match (parent, requested) {
        (Authority::Disabled, _) | (_, Authority::Disabled) => Authority::Disabled,
        (Authority::Suggest, _) | (_, Authority::Suggest) => Authority::Suggest,
        (Authority::Automatic, Authority::Automatic) => Authority::Automatic,
    }
}

/// 一時停止・対象の有効無効・操作権限・明示的承認の有無から実行可否を判定する。
///
/// # Errors
/// 実行を許可できない理由を [`GateDenied`] として返す。
pub const fn check_gate(
    paused: bool,
    enabled: bool,
    authority: Authority,
    explicit_approval: bool,
) -> Result<(), GateDenied> {
    if paused {
        return Err(GateDenied::Paused);
    }
    if !enabled {
        return Err(GateDenied::Disabled);
    }
    match authority {
        Authority::Disabled => Err(GateDenied::Denied),
        Authority::Suggest if !explicit_approval => Err(GateDenied::ApprovalRequired),
        Authority::Suggest | Authority::Automatic => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalStatus {
    Pending,
    Executed,
    Rejected,
    Invalidated,
    Failed,
}

impl ApprovalStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Executed => "executed",
            Self::Rejected => "rejected",
            Self::Invalidated => "invalidated",
            Self::Failed => "failed",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "executed" => Self::Executed,
            "rejected" => Self::Rejected,
            "invalidated" => Self::Invalidated,
            "failed" => Self::Failed,
            _ => Self::Pending,
        }
    }

    #[must_use]
    pub const fn is_settled_for_dedup(self) -> bool {
        matches!(self, Self::Rejected | Self::Executed | Self::Failed)
    }
}

/// 承認待ちキューで共通判定が参照・更新する最小限の状態。
pub trait ApprovalEntry {
    fn id(&self) -> &str;
    fn snapshot_fingerprint(&self) -> &str;
    fn status(&self) -> ApprovalStatus;
    fn set_pending(&mut self, created_at_epoch: u64);
    fn invalidate(&mut self, now_epoch: u64);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnqueueOutcome<Id> {
    Reused(Id),
    Inserted(Id),
    BlockedBySettled,
}

impl<Id> EnqueueOutcome<Id> {
    #[must_use]
    pub fn into_id(self) -> Option<Id> {
        match self {
            Self::Reused(id) | Self::Inserted(id) => Some(id),
            Self::BlockedBySettled => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidateApprovalError {
    NotFound,
    SnapshotMismatch,
}

/// 承認待ちを登録・更新する。
/// 同じ内容で確定済み（却下・実行済み・失敗）があれば登録せず、
/// 同じ内容の保留中があれば再利用し、内容が変わった古い保留中は失効させる。
pub fn enqueue_or_refresh_approval<T: ApprovalEntry>(
    entries: &mut Vec<T>,
    mut candidate: T,
    now_epoch: u64,
    max_items: usize,
    same_target: impl Fn(&T) -> bool,
) -> EnqueueOutcome<String> {
    let already_settled = entries.iter().any(|existing| {
        same_target(existing)
            && existing.status().is_settled_for_dedup()
            && existing.snapshot_fingerprint() == candidate.snapshot_fingerprint()
    });
    if already_settled {
        return EnqueueOutcome::BlockedBySettled;
    }

    let mut exact_pending_id = None;
    for existing in entries.iter_mut() {
        if same_target(existing) && existing.status() == ApprovalStatus::Pending {
            if existing.snapshot_fingerprint() == candidate.snapshot_fingerprint() {
                exact_pending_id = Some(existing.id().to_string());
            } else {
                existing.invalidate(now_epoch);
            }
        }
    }
    if let Some(id) = exact_pending_id {
        return EnqueueOutcome::Reused(id);
    }

    candidate.set_pending(now_epoch);
    let id = candidate.id().to_string();
    entries.insert(0, candidate);
    if entries.len() > max_items {
        entries.truncate(max_items);
    }
    EnqueueOutcome::Inserted(id)
}

/// 実行直前に保留中の承認項目と現在の対象スナップショットを照合する。
/// 不一致なら該当項目を失効状態へ更新してエラーを返す。
///
/// # Errors
/// 保留中の項目が見つからない場合、またはスナップショットが一致しない場合にエラーを返す。
pub fn validate_approval_snapshot<T: ApprovalEntry>(
    entries: &mut [T],
    approval_id: &str,
    current_snapshot_fingerprint: &str,
    now_epoch: u64,
) -> Result<usize, ValidateApprovalError> {
    let Some(pos) = entries
        .iter()
        .position(|entry| entry.id() == approval_id && entry.status() == ApprovalStatus::Pending)
    else {
        return Err(ValidateApprovalError::NotFound);
    };
    if entries[pos].snapshot_fingerprint() != current_snapshot_fingerprint {
        entries[pos].invalidate(now_epoch);
        return Err(ValidateApprovalError::SnapshotMismatch);
    }
    Ok(pos)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoStartOutcome {
    Executed,
    Failed,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoStartAttempt {
    pub outcome: AutoStartOutcome,
    pub timestamp_epoch: u64,
}

/// 新しい順に並んだ同一対象の自動着手履歴から、即時再試行を止めるべきか判定する。
/// 直近の失敗から 300 秒未満（時計の逆行を含む）、または最後の成功以降に
/// 3 回以上失敗していれば `true` を返す。
#[must_use]
pub fn auto_start_retry_blocked(
    recent_first: impl IntoIterator<Item = AutoStartAttempt>,
    now_epoch: u64,
) -> bool {
    let mut consecutive_failures = 0usize;
    for attempt in recent_first {
        match attempt.outcome {
            AutoStartOutcome::Executed => break,
            AutoStartOutcome::Failed => {
                if consecutive_failures == 0
                    && now_epoch.saturating_sub(attempt.timestamp_epoch)
                        < AUTO_START_RETRY_COOLDOWN_SECS
                {
                    return true;
                }
                consecutive_failures += 1;
                if consecutive_failures >= AUTO_START_MAX_CONSECUTIVE_FAILURES {
                    return true;
                }
            }
            AutoStartOutcome::Other => {}
        }
    }
    false
}

#[cfg(test)]
mod tests;
