//! Chia conversational interface, runtime diagnostics summary, and delegation/gate bridge.
//!
//! Grounds replies in live patrol/candidate/permission/history data, routes work requests
//! into existing `chia_bots` delegation, and strictly enforces Rust-side operation gates
//! so conversation text can never expand permissions.

use crate::chia::{ChiaCandidate, ChiaDecision, ChiaHistoryEntry, ChiaLlmErrorInfo};
use crate::chia_operations::{check_operation_gate, ChiaOperationStore};
use crate::projects::{ChiaActionPermission, ChiaOperationKind, ProjectRecord, ResidentPermission};
use crate::resident_agent::ResidentProjectPersisted;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use std::collections::BTreeMap;

pub const MAX_CHAT_MESSAGES: usize = 80;
const DEFAULT_PATROL_INTERVAL_SECS: u64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaRuntimeSummary {
    pub last_patrol_epoch: Option<u64>,
    pub next_patrol_epoch: Option<u64>,
    pub enabled_project_count: u32,
    pub total_project_count: u32,
    pub watched_pr_count: u32,
    pub watched_issue_count: u32,
    pub monitored_session_count: u32,
    pub pending_approval_count: u32,
    pub inactive_reasons: Vec<String>,
    pub inactive_reason_labels: Vec<String>,
}

impl ChiaRuntimeSummary {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .num_u64("enabledProjectCount", self.enabled_project_count as u64)
            .num_u64("totalProjectCount", self.total_project_count as u64)
            .num_u64("watchedPrCount", self.watched_pr_count as u64)
            .num_u64("watchedIssueCount", self.watched_issue_count as u64)
            .num_u64("monitoredSessionCount", self.monitored_session_count as u64)
            .num_u64("pendingApprovalCount", self.pending_approval_count as u64)
            .val(
                "inactiveReasons",
                JsonValue::Array(
                    self.inactive_reasons
                        .iter()
                        .map(|r| JsonValue::Str(r.clone()))
                        .collect(),
                ),
            )
            .val(
                "inactiveReasonLabels",
                JsonValue::Array(
                    self.inactive_reason_labels
                        .iter()
                        .map(|r| JsonValue::Str(r.clone()))
                        .collect(),
                ),
            );
        if let Some(ts) = self.last_patrol_epoch {
            b = b.num_u64("lastPatrolEpoch", ts);
        }
        if let Some(ts) = self.next_patrol_epoch {
            b = b.num_u64("nextPatrolEpoch", ts);
        }
        b.build()
    }
}

/// Computes live patrol timestamps, monitored target counts, and concrete reasons why Chia cannot act.
pub fn compute_chia_runtime_summary(
    projects: &[ProjectRecord],
    runtime_projects: &BTreeMap<String, ResidentProjectPersisted>,
    ops: &ChiaOperationStore,
    last_llm_error: Option<&ChiaLlmErrorInfo>,
    global_paused: bool,
    now_epoch: u64,
) -> ChiaRuntimeSummary {
    let active_projects: Vec<&ProjectRecord> = projects.iter().filter(|p| !p.archived).collect();
    let enabled: Vec<&ProjectRecord> = active_projects
        .iter()
        .copied()
        .filter(|p| p.resident_agent.enabled)
        .collect();
    let mut last_patrol_epoch: Option<u64> = None;
    let mut next_patrol_epoch: Option<u64> = None;
    let mut watched_pr_count = 0u32;
    let mut watched_issue_count = 0u32;
    let mut monitored_session_count = 0u32;
    let mut all_observe_only = !enabled.is_empty();
    let mut any_cooldown = false;

    for proj in &enabled {
        let has_auto_op = ChiaOperationKind::ALL
            .iter()
            .any(|k| proj.resident_agent.operation_permissions.get(*k) != ChiaActionPermission::Deny);
        if proj.resident_agent.permission != ResidentPermission::Observe || has_auto_op {
            all_observe_only = false;
        }
        if let Some(rt) = runtime_projects.get(&proj.id) {
            watched_pr_count = watched_pr_count.saturating_add(rt.watched_pr_count);
            watched_issue_count = watched_issue_count.saturating_add(rt.watched_issue_count);
            monitored_session_count = monitored_session_count
                .saturating_add(rt.interrupted_count)
                .saturating_add(rt.incomplete_count);
            if rt.last_tick_epoch > 0 {
                last_patrol_epoch = Some(match last_patrol_epoch {
                    Some(prev) => prev.max(rt.last_tick_epoch),
                    None => rt.last_tick_epoch,
                });
                let due = rt
                    .last_tick_epoch
                    .saturating_add(DEFAULT_PATROL_INTERVAL_SECS)
                    .max(rt.next_allowed_tick_epoch);
                next_patrol_epoch = Some(match next_patrol_epoch {
                    Some(prev) => prev.min(due),
                    None => due,
                });
            }
            if rt.next_allowed_tick_epoch > now_epoch {
                any_cooldown = true;
            }
        } else {
            next_patrol_epoch = Some(match next_patrol_epoch {
                Some(prev) => prev.min(now_epoch),
                None => now_epoch,
            });
        }
    }

    let mut inactive_reasons = Vec::new();
    let mut inactive_reason_labels = Vec::new();
    if global_paused {
        inactive_reasons.push("paused".to_string());
        inactive_reason_labels.push("Chia が一時停止中です".to_string());
    }
    if enabled.is_empty() {
        inactive_reasons.push("no_enabled_projects".to_string());
        inactive_reason_labels.push("常駐監視が有効なプロジェクトがありません".to_string());
    } else if all_observe_only {
        inactive_reasons.push("observe_only".to_string());
        inactive_reason_labels
            .push("全有効プロジェクトが監視のみ（自動実行・操作許可なし）です".to_string());
    }
    if let Some(err) = last_llm_error {
        inactive_reasons.push("llm_error".to_string());
        inactive_reason_labels.push(format!("LLM エラーが発生しています: {}", err.reason));
    }
    if any_cooldown && !global_paused {
        inactive_reasons.push("cooldown".to_string());
        inactive_reason_labels.push("エラー後の再試行待機（クールダウン）中です".to_string());
    }

    ChiaRuntimeSummary {
        last_patrol_epoch,
        next_patrol_epoch,
        enabled_project_count: enabled.len() as u32,
        total_project_count: active_projects.len() as u32,
        watched_pr_count,
        watched_issue_count,
        monitored_session_count,
        pending_approval_count: ops.pending_approvals().len() as u32,
        inactive_reasons,
        inactive_reason_labels,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaChatLlmError {
    pub code: String,
    pub kind_label: String,
    pub provider: String,
    pub provider_label: String,
    pub reason: String,
    pub recovery_action: String,
    pub auth_required: bool,
    pub retryable: bool,
}

impl ChiaChatLlmError {
    pub fn from_llm_error_info(info: &ChiaLlmErrorInfo) -> Self {
        let retryable = !info.auth_required;
        Self {
            code: info.code.clone(),
            kind_label: info.kind_label.clone(),
            provider: info.provider.clone(),
            provider_label: info.provider_label.clone(),
            reason: info.reason.clone(),
            recovery_action: info.recovery_action.clone(),
            auth_required: info.auth_required,
            retryable,
        }
    }

    pub fn to_json_value(&self) -> JsonValue {
        JsonObjectBuilder::new()
            .str("code", &self.code)
            .str("kindLabel", &self.kind_label)
            .str("provider", &self.provider)
            .str("providerLabel", &self.provider_label)
            .str("reason", &self.reason)
            .str("recoveryAction", &self.recovery_action)
            .bool_val("authRequired", self.auth_required)
            .bool_val("retryable", self.retryable)
            .build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let code = v.get("code").and_then(JsonValue::as_str)?.to_string();
        Some(Self {
            code,
            kind_label: v
                .get("kindLabel")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            provider: v
                .get("provider")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            provider_label: v
                .get("providerLabel")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            reason: v
                .get("reason")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            recovery_action: v
                .get("recoveryAction")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            auth_required: v
                .get("authRequired")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
            retryable: v
                .get("retryable")
                .and_then(JsonValue::as_bool)
                .unwrap_or(true),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaChatMessage {
    pub id: String,
    pub role: String,
    pub content: String,
    pub timestamp_epoch: u64,
    pub provider: Option<String>,
    pub model_id: Option<String>,
    pub delegated_tasks: Vec<String>,
    pub llm_error: Option<ChiaChatLlmError>,
}

impl ChiaChatMessage {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("role", &self.role)
            .str("content", &self.content)
            .num_u64("timestampEpoch", self.timestamp_epoch)
            .val(
                "delegatedTasks",
                JsonValue::Array(
                    self.delegated_tasks
                        .iter()
                        .map(|t| JsonValue::Str(t.clone()))
                        .collect(),
                ),
            );
        if let Some(ref p) = self.provider {
            b = b.str("provider", p);
        }
        if let Some(ref m) = self.model_id {
            b = b.str("modelId", m);
        }
        if let Some(ref err) = self.llm_error {
            b = b.val("llmError", err.to_json_value());
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let role = v.get("role").and_then(JsonValue::as_str)?.to_string();
        let content = v
            .get("content")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let delegated_tasks = v
            .get("delegatedTasks")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id,
            role,
            content,
            timestamp_epoch: v
                .get("timestampEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            provider: v
                .get("provider")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            model_id: v
                .get("modelId")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            delegated_tasks,
            llm_error: v
                .get("llmError")
                .and_then(ChiaChatLlmError::from_json_value),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChiaChatStore {
    pub messages: Vec<ChiaChatMessage>,
    pub next_seq: u64,
}

impl ChiaChatStore {
    pub fn push_message(&mut self, mut msg: ChiaChatMessage) -> ChiaChatMessage {
        self.next_seq += 1;
        if msg.id.is_empty() {
            msg.id = format!("chia-chat-{}-{}", msg.timestamp_epoch, self.next_seq);
        }
        self.messages.push(msg.clone());
        if self.messages.len() > MAX_CHAT_MESSAGES {
            let excess = self.messages.len() - MAX_CHAT_MESSAGES;
            self.messages.drain(0..excess);
        }
        msg
    }

    pub fn clear(&mut self) {
        self.messages.clear();
    }

    pub fn to_json_value(&self) -> JsonValue {
        JsonObjectBuilder::new()
            .num_u64("nextSeq", self.next_seq)
            .val(
                "messages",
                JsonValue::Array(self.messages.iter().map(ChiaChatMessage::to_json_value).collect()),
            )
            .build()
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        let next_seq = v.get("nextSeq").and_then(JsonValue::as_u64).unwrap_or(0);
        let mut messages: Vec<ChiaChatMessage> = v
            .get("messages")
            .and_then(JsonValue::as_array)
            .map(|arr| arr.iter().filter_map(ChiaChatMessage::from_json_value).collect())
            .unwrap_or_default();
        if messages.len() > MAX_CHAT_MESSAGES {
            let excess = messages.len() - MAX_CHAT_MESSAGES;
            messages.drain(0..excess);
        }
        Self { messages, next_seq }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChiaChatIntent {
    Delegate { objective: String },
    Operation { operation: ChiaOperationKind },
}

/// Extracts optional `CHIA_INTENT: {...}` directive from the assistant response.
pub fn extract_chat_intent(raw: &str) -> (String, Option<ChiaChatIntent>) {
    let mut visible_lines = Vec::new();
    let mut intent = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(json_part) = trimmed.strip_prefix("CHIA_INTENT:") {
            if let Ok(val) = JsonValue::parse(json_part.trim()) {
                match val.get("action").and_then(JsonValue::as_str) {
                    Some("delegate") => {
                        if let Some(obj) = val
                            .get("objective")
                            .and_then(JsonValue::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            intent = Some(ChiaChatIntent::Delegate {
                                objective: obj.to_string(),
                            });
                        }
                    }
                    Some("operation") => {
                        if let Some(op) = val
                            .get("operation")
                            .and_then(JsonValue::as_str)
                            .and_then(ChiaOperationKind::parse)
                        {
                            intent = Some(ChiaChatIntent::Operation { operation: op });
                        }
                    }
                    _ => {}
                }
                continue;
            }
        }
        visible_lines.push(line);
    }
    (visible_lines.join("\n").trim().to_string(), intent)
}

/// Builds a compact, factual context prompt grounded in live Chia state.
pub fn build_chia_chat_context(
    summary: &ChiaRuntimeSummary,
    decision: &ChiaDecision,
    candidates: &[ChiaCandidate],
    projects: &[ProjectRecord],
    history: &[ChiaHistoryEntry],
    ops: &ChiaOperationStore,
) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "稼働状況: 有効プロジェクト {}/{}件, 監視中PR {}件, 監視中Issue {}件, 監視中セッション {}件, 承認待ち {}件",
        summary.enabled_project_count,
        summary.total_project_count,
        summary.watched_pr_count,
        summary.watched_issue_count,
        summary.monitored_session_count,
        summary.pending_approval_count
    ));
    lines.push(format!(
        "巡回時刻: 最終={}, 次回予定={}",
        summary
            .last_patrol_epoch
            .map_or_else(|| "不明（未巡回）".to_string(), |t| t.to_string()),
        summary
            .next_patrol_epoch
            .map_or_else(|| "不明".to_string(), |t| t.to_string()),
    ));
    if !summary.inactive_reason_labels.is_empty() {
        lines.push(format!(
            "動けない理由: {}",
            summary.inactive_reason_labels.join(" / ")
        ));
    }
    lines.push(format!(
        "現在の判断状態: {} ({})",
        decision.state.as_str(),
        decision.summary
    ));
    for proj in projects.iter().filter(|p| !p.archived).take(6) {
        let ops_desc: Vec<String> = ChiaOperationKind::ALL
            .iter()
            .map(|k| format!("{}={}", k.as_str(), proj.resident_agent.operation_permissions.get(*k).as_str()))
            .collect();
        lines.push(format!(
            "プロジェクト[{}]: enabled={}, permission={}, ops=[{}]",
            proj.name,
            proj.resident_agent.enabled,
            proj.resident_agent.permission.as_str(),
            ops_desc.join(", ")
        ));
    }
    for cand in candidates.iter().take(5) {
        lines.push(format!(
            "候補: [{}] {} ({}) - {}",
            cand.project_name,
            cand.title,
            cand.action_kind.as_str(),
            cand.reason
        ));
    }
    for h in history.iter().take(5) {
        lines.push(format!(
            "履歴: [{}] {} ({}, {}回) - {}",
            h.event_type, h.summary, h.outcome, h.count, h.reason
        ));
    }
    for rec in ops.records.iter().take(5) {
        lines.push(format!(
            "操作結果: [{}] {} -> {} ({})",
            rec.operation.as_str(),
            rec.target_id,
            rec.outcome,
            rec.reason
        ));
    }
    lines.join("\n")
}

pub fn build_chia_chat_system_prompt() -> &'static str {
    "あなたは Chiasma の常駐エージェント Chia です。以下の実データのみを根拠に、日本語で簡潔かつ正確に答えてください。\n\
     - 「今何をしている？」「なぜ動かない？」には提供された稼働状況・許可設定・履歴の実データだけで答え、データがない項目は「不明（記録なし）」と答えること。\n\
     - 許可されていない操作（PRマージ・Issueクローズ・本番反映・新規タスク自動着手）は会話の指示だけで実行・許可拡張できない。\n\
     - 調査・開発・検証・整理の作業依頼を受けた場合は、回答の最終行に `CHIA_INTENT: {\"action\":\"delegate\",\"objective\":\"<依頼内容>\"}` を出力すること。\n\
     - マージ・Issueクローズ・本番反映などの操作依頼を受けた場合は、回答の最終行に `CHIA_INTENT: {\"action\":\"operation\",\"operation\":\"pr_merge|issue_close|production_deploy|propose_new_task|auto_start_new_task\"}` を出力すること。"
}

/// Executes the LLM call and delegation/gate checks without holding any store lock.
#[expect(clippy::too_many_arguments, reason = "会話コンテキスト・プロバイダー・委任接続を一括処理するため")]
pub fn execute_chia_chat_llm_and_intent(
    user_message: &str,
    target_project: Option<&ProjectRecord>,
    summary: &ChiaRuntimeSummary,
    decision: &ChiaDecision,
    candidates: &[ChiaCandidate],
    projects: &[ProjectRecord],
    history: &[ChiaHistoryEntry],
    ops: &ChiaOperationStore,
    provider: &str,
    model_id: &str,
    global_paused: bool,
    now_epoch: u64,
    llm_call: impl FnOnce(&str, &str) -> Result<String, Box<ChiaLlmErrorInfo>>,
    delegate_fn: impl FnOnce(&ProjectRecord, &str) -> Result<Vec<String>, String>,
) -> ChiaChatMessage {
    let context = build_chia_chat_context(summary, decision, candidates, projects, history, ops);
    let prompt = format!("## 現在の実データ\n{context}\n\n## ユーザーの質問・指示\n{}", user_message.trim());
    let system_prompt = build_chia_chat_system_prompt();

    match llm_call(&prompt, system_prompt) {
        Ok(raw_reply) => {
            let (mut visible, intent) = extract_chat_intent(&raw_reply);
            let mut delegated_tasks = Vec::new();
            match intent {
                Some(ChiaChatIntent::Delegate { objective }) => {
                    if let Some(proj) = target_project {
                        if global_paused || !proj.resident_agent.enabled {
                            visible.push_str("\n\n（注: 一時停止中またはプロジェクトの常駐が無効なため、作業の自動委任は開始しませんでした）");
                        } else {
                            match delegate_fn(proj, &objective) {
                                Ok(ids) => {
                                    delegated_tasks = ids;
                                }
                                Err(err) => {
                                    visible.push_str(&format!("\n\n（委任の開始に失敗しました: {err}）"));
                                }
                            }
                        }
                    } else {
                        visible.push_str("\n\n（委任対象のプロジェクトが特定できないため、委任は開始しませんでした）");
                    }
                }
                Some(ChiaChatIntent::Operation { operation }) => {
                    if let Some(proj) = target_project {
                        if let Err(reason) = check_operation_gate(proj, operation, global_paused, false) {
                            visible.push_str(&format!("\n\n（許可ゲート: {reason}）"));
                        }
                    } else {
                        visible.push_str("\n\n（許可ゲート: 対象プロジェクトが未指定のため操作を実行できません）");
                    }
                }
                None => {}
            }
            if visible.is_empty() {
                visible = "応答を受信しました。".to_string();
            }
            ChiaChatMessage {
                id: String::new(),
                role: "assistant".to_string(),
                content: visible,
                timestamp_epoch: now_epoch,
                provider: Some(provider.to_string()),
                model_id: Some(model_id.to_string()),
                delegated_tasks,
                llm_error: None,
            }
        }
        Err(info) => {
            let chat_err = ChiaChatLlmError::from_llm_error_info(&info);
            let retry_hint = if chat_err.retryable {
                "再試行可能です。"
            } else {
                "認証・設定を完了してから再試行してください。"
            };
            ChiaChatMessage {
                id: String::new(),
                role: "assistant".to_string(),
                content: format!(
                    "応答を生成できませんでした（{}）: {}。{}",
                    chat_err.kind_label, chat_err.reason, retry_hint
                ),
                timestamp_epoch: now_epoch,
                provider: Some(info.provider.clone()),
                model_id: Some(info.model_id.clone()),
                delegated_tasks: Vec::new(),
                llm_error: Some(chat_err),
            }
        }
    }
}

/// Processes a single user chat turn against a pluggable LLM runner and delegation callback.
#[expect(clippy::too_many_arguments, reason = "会話コンテキスト・プロバイダー・委任接続を一括処理するため")]
pub fn process_chia_chat_turn(
    chat_store: &mut ChiaChatStore,
    user_message: &str,
    target_project: Option<&ProjectRecord>,
    summary: &ChiaRuntimeSummary,
    decision: &ChiaDecision,
    candidates: &[ChiaCandidate],
    projects: &[ProjectRecord],
    history: &[ChiaHistoryEntry],
    ops: &ChiaOperationStore,
    provider: &str,
    model_id: &str,
    global_paused: bool,
    now_epoch: u64,
    llm_call: impl FnOnce(&str, &str) -> Result<String, Box<ChiaLlmErrorInfo>>,
    delegate_fn: impl FnOnce(&ProjectRecord, &str) -> Result<Vec<String>, String>,
) -> ChiaChatMessage {
    chat_store.push_message(ChiaChatMessage {
        id: String::new(),
        role: "user".to_string(),
        content: user_message.trim().to_string(),
        timestamp_epoch: now_epoch,
        provider: None,
        model_id: None,
        delegated_tasks: Vec::new(),
        llm_error: None,
    });
    let assistant_msg = execute_chia_chat_llm_and_intent(
        user_message,
        target_project,
        summary,
        decision,
        candidates,
        projects,
        history,
        ops,
        provider,
        model_id,
        global_paused,
        now_epoch,
        llm_call,
        delegate_fn,
    );
    chat_store.push_message(assistant_msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chia::{ChiaCoordinator, ChiaLifecycleState};
    use crate::projects::{ChiaOperationPermissions, ResidentAgentConfig};

    fn make_project(
        id: &str,
        enabled: bool,
        permission: ResidentPermission,
        op_perms: ChiaOperationPermissions,
    ) -> ProjectRecord {
        ProjectRecord {
            id: id.to_string(),
            space_id: "work".to_string(),
            name: format!("Project {id}"),
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some("/tmp/repo".to_string()),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
            knowledge: Vec::new(),
            default_agent: None,
            default_model: None,
            default_approval_mode: None,
            pinned: false,
            archived: false,
            archived_at_epoch: None,
            last_opened_at_epoch: 0,
            active_epic_count: 0,
            active_session_count: 0,
            archived_item_count: 0,
            resident_agent: ResidentAgentConfig {
                enabled,
                permission,
                auto_worktree_reclaim: false,
                operation_permissions: op_perms,
                production_deploy_command: None,
                max_concurrent_auto_starts: 1,
            },
        }
    }

    #[test]
    fn chat_store_persists_and_enforces_message_cap() {
        let mut store = ChiaChatStore::default();
        for i in 0..(MAX_CHAT_MESSAGES + 10) {
            store.push_message(ChiaChatMessage {
                id: String::new(),
                role: if i % 2 == 0 { "user" } else { "assistant" }.to_string(),
                content: format!("msg-{i}"),
                timestamp_epoch: 100 + i as u64,
                provider: None,
                model_id: None,
                delegated_tasks: Vec::new(),
                llm_error: None,
            });
        }
        assert_eq!(store.messages.len(), MAX_CHAT_MESSAGES);
        assert_eq!(store.messages[0].content, "msg-10");

        let json = store.to_json_value();
        let restored = ChiaChatStore::from_json_value(&json);
        assert_eq!(restored.messages.len(), MAX_CHAT_MESSAGES);
        assert_eq!(restored.messages[0].content, "msg-10");
    }

    #[test]
    fn runtime_summary_reports_inactive_reasons_and_patrol_timings() {
        let ops = ChiaOperationStore::default();
        let mut rt = BTreeMap::new();
        rt.insert(
            "p1".to_string(),
            ResidentProjectPersisted {
                last_tick_epoch: 1_000,
                next_allowed_tick_epoch: 1_100,
                watched_pr_count: 2,
                watched_issue_count: 3,
                interrupted_count: 1,
                ..Default::default()
            },
        );
        let p_disabled = make_project("p1", false, ResidentPermission::Observe, Default::default());
        let s_none = compute_chia_runtime_summary(&[p_disabled], &rt, &ops, None, true, 1_050);
        assert!(s_none.inactive_reasons.contains(&"paused".to_string()));
        assert!(s_none.inactive_reasons.contains(&"no_enabled_projects".to_string()));

        let p_obs = make_project("p1", true, ResidentPermission::Observe, Default::default());
        let llm_err = ChiaLlmErrorInfo {
            code: "rate_limited".to_string(),
            kind_label: "レート制限".to_string(),
            provider: "codex".to_string(),
            provider_label: "OpenAI Codex".to_string(),
            account_id: "acc".to_string(),
            model_id: "gpt-5".to_string(),
            reason: "429".to_string(),
            recovery_action: "wait".to_string(),
            auth_required: false,
            occurred_at_epoch: 1_040,
            source: String::new(),
            target_project_id: None,
            target_project_name: None,
            target_session_id: None,
            target_title: None,
        };
        let s_obs = compute_chia_runtime_summary(&[p_obs], &rt, &ops, Some(&llm_err), false, 1_050);
        assert_eq!(s_obs.last_patrol_epoch, Some(1_000));
        assert_eq!(s_obs.next_patrol_epoch, Some(1_100));
        assert_eq!(s_obs.watched_pr_count, 2);
        assert_eq!(s_obs.watched_issue_count, 3);
        assert_eq!(s_obs.monitored_session_count, 1);
        assert!(s_obs.inactive_reasons.contains(&"observe_only".to_string()));
        assert!(s_obs.inactive_reasons.contains(&"llm_error".to_string()));
        assert!(s_obs.inactive_reasons.contains(&"cooldown".to_string()));
    }

    #[test]
    fn history_aggregates_unchanged_patrols_and_separates_changes() {
        let mut coord = ChiaCoordinator::default();
        coord.push_or_aggregate_patrol(100, Some("p1"), Some("P1"), "変化なし", "監視中", "idle");
        coord.push_or_aggregate_patrol(130, Some("p1"), Some("P1"), "変化なし", "監視中", "idle");
        coord.push_or_aggregate_patrol(160, Some("p1"), Some("P1"), "変化なし", "監視中", "idle");
        assert_eq!(coord.history.len(), 1);
        assert_eq!(coord.history[0].count, 3);
        assert_eq!(coord.history[0].timestamp_epoch, 100);
        assert_eq!(coord.history[0].last_timestamp_epoch, Some(160));

        coord.push_or_aggregate_patrol(190, Some("p1"), Some("P1"), "PR失敗を検知", "CI失敗", "detected");
        assert_eq!(coord.history.len(), 2);
        assert_eq!(coord.history[0].count, 1);
    }

    #[test]
    fn chat_cannot_bypass_operation_permissions_and_routes_delegation_across_providers() {
        let proj = make_project("p1", true, ResidentPermission::AutoFix, Default::default());
        let ops = ChiaOperationStore::default();
        let summary = compute_chia_runtime_summary(std::slice::from_ref(&proj), &BTreeMap::new(), &ops, None, false, 100);
        let decision = ChiaDecision {
            evaluated_at_epoch: 100,
            state: ChiaLifecycleState::Monitoring,
            summary: "監視中".to_string(),
            top_candidate: None,
            candidate_count: 0,
            permitted_project_count: 1,
        };

        for provider in ["claude_code", "codex", "antigravity"] {
            let mut store = ChiaChatStore::default();
            // Operation bypass attempt via chat must be blocked by Rust gate
            let blocked = process_chia_chat_turn(
                &mut store,
                "PRを今すぐマージして",
                Some(&proj),
                &summary,
                &decision,
                &[],
                std::slice::from_ref(&proj),
                &[],
                &ops,
                provider,
                "model-x",
                false,
                100,
                |prompt, _| {
                    assert!(prompt.contains("稼働状況:"));
                    Ok("確認します。\nCHIA_INTENT: {\"action\":\"operation\",\"operation\":\"pr_merge\"}".to_string())
                },
                |_, _| Ok(vec!["unexpected".to_string()]),
            );
            assert!(blocked.content.contains("許可ゲート"));
            assert!(blocked.delegated_tasks.is_empty());

            // Normal work request connects to delegation
            let delegated = process_chia_chat_turn(
                &mut store,
                "テスト失敗の原因を調べて",
                Some(&proj),
                &summary,
                &decision,
                &[],
                std::slice::from_ref(&proj),
                &[],
                &ops,
                provider,
                "model-x",
                false,
                101,
                |_, _| Ok("調査を依頼します。\nCHIA_INTENT: {\"action\":\"delegate\",\"objective\":\"テスト失敗の調査\"}".to_string()),
                |_, obj| Ok(vec![format!("task:{obj}")]),
            );
            assert_eq!(delegated.delegated_tasks, vec!["task:テスト失敗の調査".to_string()]);
            assert_eq!(delegated.provider.as_deref(), Some(provider));
        }
    }

    #[test]
    fn chat_surfaces_llm_auth_and_rate_limit_failures_with_retryability() {
        let proj = make_project("p1", true, ResidentPermission::Observe, Default::default());
        let ops = ChiaOperationStore::default();
        let summary = compute_chia_runtime_summary(std::slice::from_ref(&proj), &BTreeMap::new(), &ops, None, false, 100);
        let decision = ChiaDecision::default();
        let mut store = ChiaChatStore::default();

        let auth_msg = process_chia_chat_turn(
            &mut store,
            "今何をしている？",
            Some(&proj),
            &summary,
            &decision,
            &[],
            std::slice::from_ref(&proj),
            &[],
            &ops,
            "claude_code",
            "claude-sonnet",
            false,
            100,
            |_, _| {
                Err(Box::new(ChiaLlmErrorInfo {
                    code: "auth_required".to_string(),
                    kind_label: "認証切れ".to_string(),
                    provider: "claude_code".to_string(),
                    provider_label: "Claude Code".to_string(),
                    account_id: "default".to_string(),
                    model_id: "claude-sonnet".to_string(),
                    reason: "ログインが必要です".to_string(),
                    recovery_action: "login".to_string(),
                    auth_required: true,
                    occurred_at_epoch: 100,
                    source: String::new(),
                    target_project_id: None,
                    target_project_name: None,
                    target_session_id: None,
                    target_title: None,
                }))
            },
            |_, _| Ok(Vec::new()),
        );
        assert_eq!(auth_msg.llm_error.as_ref().map(|e| e.retryable), Some(false));
        assert_eq!(auth_msg.llm_error.as_ref().map(|e| e.auth_required), Some(true));

        let rate_msg = process_chia_chat_turn(
            &mut store,
            "なぜ動かない？",
            Some(&proj),
            &summary,
            &decision,
            &[],
            std::slice::from_ref(&proj),
            &[],
            &ops,
            "codex",
            "gpt-5",
            false,
            101,
            |_, _| {
                Err(Box::new(ChiaLlmErrorInfo {
                    code: "rate_limited".to_string(),
                    kind_label: "レート制限".to_string(),
                    provider: "codex".to_string(),
                    provider_label: "OpenAI Codex".to_string(),
                    account_id: "default".to_string(),
                    model_id: "gpt-5".to_string(),
                    reason: "429 Too Many Requests".to_string(),
                    recovery_action: "retry".to_string(),
                    auth_required: false,
                    occurred_at_epoch: 101,
                    source: String::new(),
                    target_project_id: None,
                    target_project_name: None,
                    target_session_id: None,
                    target_title: None,
                }))
            },
            |_, _| Ok(Vec::new()),
        );
        assert_eq!(rate_msg.llm_error.as_ref().map(|e| e.retryable), Some(true));
    }
}
