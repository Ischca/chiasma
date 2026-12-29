//! 常駐処理が集めた中断・変更・進捗情報を共通候補に変換する。
//! モデルが候補を選んでも、実行対象・権限・停止状態はホストの観測で決める。

use super::{Authority, Candidate, Disposition, Progress, Signal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Disabled,
    Paused,
    Idle,
    Monitoring,
    Acting,
    WaitingHuman,
}

impl Lifecycle {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Paused => "paused",
            Self::Idle => "idle",
            Self::Monitoring => "monitoring",
            Self::Acting => "acting",
            Self::WaitingHuman => "waiting_human",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw {
            "paused" => Self::Paused,
            "idle" => Self::Idle,
            "monitoring" => Self::Monitoring,
            "acting" => Self::Acting,
            "waiting_human" => Self::WaitingHuman,
            _ => Self::Disabled,
        }
    }
}

/// 「実行できる候補」と「選択・検証して実行する作業」を区別する。
pub fn lifecycle(
    paused: bool,
    permitted_count: usize,
    in_flight_count: usize,
    has_activity: bool,
    selected: impl IntoIterator<Item = (Action, bool)>,
) -> Lifecycle {
    if paused {
        return Lifecycle::Paused;
    }
    if permitted_count == 0 {
        return Lifecycle::Disabled;
    }
    if in_flight_count > 0 {
        return Lifecycle::Acting;
    }
    let mut state = if has_activity {
        Lifecycle::Monitoring
    } else {
        Lifecycle::Idle
    };
    for (action, authorized) in selected {
        if authorized && action.is_automatic() {
            return Lifecycle::Acting;
        }
        if action.needs_human() {
            state = Lifecycle::WaitingHuman;
        } else if state == Lifecycle::Idle {
            state = Lifecycle::Monitoring;
        }
    }
    state
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    AutoFixPr,
    AutoResume,
    ConfirmNearCompletion,
    EscalateAttention,
    Monitor,
    None,
}

impl Action {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoFixPr => "auto_fix_pr",
            Self::AutoResume => "auto_resume",
            Self::ConfirmNearCompletion => "confirm_near_completion",
            Self::EscalateAttention => "escalate_attention",
            Self::Monitor => "monitor",
            Self::None => "none",
        }
    }

    #[must_use]
    pub fn from_key(raw: &str) -> Option<Self> {
        match raw {
            "auto_fix_pr" => Some(Self::AutoFixPr),
            "auto_resume" => Some(Self::AutoResume),
            "confirm_near_completion" => Some(Self::ConfirmNearCompletion),
            "escalate_attention" => Some(Self::EscalateAttention),
            "monitor" => Some(Self::Monitor),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    /// 永続化された状態の復旧時は未知の識別子を「処理なし」として扱う。
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        Self::from_key(raw).unwrap_or(Self::None)
    }

    #[must_use]
    pub fn is_automatic(self) -> bool {
        matches!(self, Self::AutoFixPr | Self::AutoResume)
    }

    #[must_use]
    pub fn needs_human(self) -> bool {
        matches!(self, Self::ConfirmNearCompletion | Self::EscalateAttention)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionError {
    Permission,
    Condition,
    Missing,
}

/// 認可の根拠は必要な観測だけに絞り、題名、リポジトリの場所、プロンプト本文は扱わない。
#[derive(Debug, Clone, Copy)]
pub struct Observation<'a> {
    pub permission: &'a str,
    pub stop_reason: &'a str,
    pub pr_number: Option<u64>,
}

impl Observation<'_> {
    fn signal(self) -> Signal {
        match self.stop_reason {
            "pr_merged" | "no_diff_confirm" => Signal::NearCompletion,
            "ci_or_conflict" | "ci_failed" | "review_requested" | "pr_ci_failed"
            | "pr_review_comments"
                if self.pr_number.is_some_and(|number| number > 0) =>
            {
                Signal::Ready
            }
            "disconnected" | "rate_limit" => Signal::Interrupted,
            _ => Signal::NeedsInput,
        }
    }

    fn authority_for(self, signal: Signal) -> Authority {
        match (self.permission, signal) {
            ("auto_fix", Signal::Ready) | ("auto_resume" | "auto_fix", Signal::Interrupted) => {
                Authority::Automatic
            }
            ("observe" | "auto_resume" | "auto_fix", _) => Authority::Suggest,
            _ => Authority::Disabled,
        }
    }

    #[must_use]
    pub fn candidate(self, id: &str) -> Candidate<'_> {
        let signal = self.signal();
        Candidate {
            id,
            authority: self.authority_for(signal),
            signal,
            progress: Progress {
                linked_change: self.pr_number.is_some(),
                merged: self.stop_reason == "pr_merged",
                stalled: Some(matches!(
                    self.stop_reason,
                    "needs_input"
                        | "auth_required"
                        | "disconnected"
                        | "ci_or_conflict"
                        | "ci_failed"
                        | "pr_ci_failed"
                )),
                ..Progress::default()
            },
            ..Candidate::default()
        }
    }

    /// この候補で提案できる行動。まだ実行許可はない。
    #[must_use]
    pub fn recommended(self, disposition: Disposition) -> Action {
        match (self.signal(), disposition) {
            (Signal::NearCompletion, _) => Action::ConfirmNearCompletion,
            (Signal::Ready, Disposition::Run)
                if self.authority_for(Signal::Ready) == Authority::Automatic =>
            {
                Action::AutoFixPr
            }
            (Signal::Interrupted, Disposition::Run)
                if self.authority_for(Signal::Interrupted) == Authority::Automatic =>
            {
                Action::AutoResume
            }
            _ => Action::EscalateAttention,
        }
    }

    /// # Errors
    /// 推論が指定した行動に権限がないか、観測した状態に合わなければ拒否する。
    pub fn validate(self, requested: Action) -> Result<(), ActionError> {
        if self.authority_for(self.signal()) == Authority::Disabled {
            return Err(ActionError::Permission);
        }
        let required = match requested {
            Action::AutoFixPr => Signal::Ready,
            Action::AutoResume => Signal::Interrupted,
            Action::ConfirmNearCompletion => Signal::NearCompletion,
            Action::EscalateAttention | Action::Monitor => return Ok(()),
            Action::None => return Err(ActionError::Missing),
        };
        if requested.is_automatic() && self.authority_for(required) != Authority::Automatic {
            return Err(ActionError::Permission);
        }
        if self.signal() != required {
            return Err(ActionError::Condition);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Activity {
    pub watched_pr_count: u32,
    pub watched_issue_count: u32,
    pub incomplete_count: u32,
    pub interrupted_count: u32,
    pub consecutive_failures: u32,
}

impl Activity {
    #[must_use]
    pub fn attention<'a>(
        self,
        id: &'a str,
        observation: Observation<'_>,
        waiting_ms: u64,
        blocked_work_count: u32,
    ) -> Candidate<'a> {
        let mut candidate = observation.candidate(id);
        candidate.waiting_ms = waiting_ms;
        candidate.blocked_work_count = blocked_work_count;
        candidate.consecutive_failures = self.consecutive_failures;
        candidate.progress.watched_changes = self.watched_pr_count;
        candidate
    }

    #[must_use]
    pub fn monitoring(self, id: &str) -> Option<Candidate<'_>> {
        if self.watched_pr_count == 0
            && self.watched_issue_count == 0
            && self.incomplete_count == 0
            && self.interrupted_count == 0
        {
            return None;
        }
        Some(Candidate {
            id,
            signal: Signal::Monitoring,
            authority: Authority::Suggest,
            blocked_work_count: self.incomplete_count,
            consecutive_failures: self.consecutive_failures,
            progress: Progress {
                watched_changes: self.watched_pr_count,
                watched_issues: self.watched_issue_count,
                interruptions: self.interrupted_count,
                ..Progress::default()
            },
            ..Candidate::default()
        })
    }
}
