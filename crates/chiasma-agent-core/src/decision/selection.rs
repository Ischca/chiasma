//! 推論が提案した優先順位と実行対象を、観測した候補と一括照合する。
//! 順序だけで指示された候補には実行権限を与えない。
use super::resident::{Action, ActionError, Observation};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub key: &'a str,
    pub session: &'a str,
    pub observed: Observation<'a>,
    /// 無効化、アーカイブ、対象不明のときは `None`。
    pub current_permission: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct Choice<'a> {
    pub key: Option<&'a str>,
    pub session: &'a str,
    pub action: Action,
}

#[derive(Debug, Clone, Copy)]
pub enum Preference<'a> {
    Keys(&'a [&'a str]),
    Sessions(&'a [&'a str]),
    Original,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selected {
    pub index: usize,
    /// `None` は順序への反映のみ。自動実行は許可されていない。
    pub action: Option<Action>,
    /// 個別の実行指示に理由が付いている場合にホストが参照する添字。
    pub explicit_index: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionError {
    Paused,
    Missing,
    Ambiguous,
    Mismatch,
    Duplicate,
    Contradiction,
    Invalid(ActionError),
}

fn resolve(targets: &[Target<'_>], choice: Choice<'_>) -> Result<usize, SelectionError> {
    if choice.session.trim().is_empty() || choice.key.is_some_and(|key| key.trim().is_empty()) {
        return Err(SelectionError::Missing);
    }
    let mut matches = targets.iter().enumerate().filter(|(_, target)| {
        choice
            .key
            .map_or_else(|| target.session == choice.session, |key| target.key == key)
    });
    let (index, target) = matches.next().ok_or(SelectionError::Missing)?;
    if matches.next().is_some() {
        return Err(SelectionError::Ambiguous);
    }
    if target.session != choice.session {
        return Err(SelectionError::Mismatch);
    }
    let permission = target.current_permission.ok_or(SelectionError::Missing)?;
    target
        .observed
        .validate(choice.action)
        .map_err(SelectionError::Invalid)?;
    Observation {
        permission,
        ..target.observed
    }
    .validate(choice.action)
    .map_err(SelectionError::Invalid)?;
    Ok(index)
}

/// # Errors
/// 一件でも対象が不明・重複・矛盾している場合や、権限のない行動が混じる場合は全件拒否する。
pub fn select(
    targets: &[Target<'_>],
    primary: Choice<'_>,
    explicit: &[Choice<'_>],
    order: Preference<'_>,
    paused: bool,
) -> Result<Vec<Selected>, SelectionError> {
    if paused {
        return Err(SelectionError::Paused);
    }
    let mut keys = HashSet::new();
    for target in targets {
        if target.key.trim().is_empty() || !keys.insert(target.key) {
            return Err(SelectionError::Ambiguous);
        }
    }
    let chosen = resolve(targets, primary)?;
    let mut selected: Vec<_> = (0..targets.len())
        .map(|index| Selected {
            index,
            action: None,
            explicit_index: None,
        })
        .collect();
    if explicit.is_empty() {
        selected[chosen].action = Some(primary.action);
        selected.sort_by_key(|item| {
            let target = targets[item.index];
            let hint = match order {
                Preference::Keys(keys) => keys.iter().position(|&key| key == target.key),
                Preference::Sessions(ids) => ids.iter().position(|&id| id == target.session),
                Preference::Original => None,
            };
            (item.index != chosen, hint.unwrap_or(usize::MAX))
        });
        return Ok(selected);
    }
    for (position, &choice) in explicit.iter().enumerate() {
        let index = resolve(targets, choice)?;
        if index == chosen && choice.action != primary.action {
            return Err(SelectionError::Contradiction);
        }
        if selected[index].action.is_some() {
            return Err(SelectionError::Duplicate);
        }
        selected[index].action = Some(choice.action);
        selected[index].explicit_index = Some(position);
    }
    selected.sort_by_key(|s| s.explicit_index.unwrap_or(usize::MAX));
    Ok(selected)
}
