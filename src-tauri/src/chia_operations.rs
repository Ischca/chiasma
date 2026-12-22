//! Chia operation-level permissions, execution preconditions, approval queue, and persistence.
//!
//! Enforces explicit per-project, per-operation policies (`deny` / `ask` / `auto`) in Rust
//! immediately before execution without trusting LLM output or allowing derived bots /
//! self-growth to expand permissions.

use crate::projects::{ChiaActionPermission, ChiaOperationKind, ProjectRecord};
use crate::resident_agent::ResidentAttentionItem;
use agent_kanban_core::adapters::{github_actions as ga, github_pr_merge as merge};
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

const MAX_APPROVAL_ITEMS: usize = 60;
const MAX_PROPOSAL_ITEMS: usize = 60;
const MAX_OPERATION_RECORDS: usize = 100;

/// Abstracts external `gh` and shell command execution so tests can mock all side effects.
pub trait ChiaCommandRunner {
    fn run_gh(&self, repo_dir: &str, args: &[String]) -> Result<String, String>;
    fn run_shell(&self, repo_dir: &str, command: &str) -> Result<String, String>;
}

/// Production command runner backed by `gh` and bounded shell execution.
pub struct RealChiaCommandRunner;

impl ChiaCommandRunner for RealChiaCommandRunner {
    fn run_gh(&self, repo_dir: &str, args: &[String]) -> Result<String, String> {
        crate::server::LocalBridgeServer::run_gh_capture(repo_dir, args)
    }

    fn run_shell(&self, repo_dir: &str, command: &str) -> Result<String, String> {
        let mut cmd = std::process::Command::new("sh");
        cmd.arg("-c").arg(command).current_dir(repo_dir);
        let out = agent_kanban_core::run_command_bounded_checked_with_stdin(
            cmd,
            None,
            Duration::from_secs(120),
            512 * 1024,
        )?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).to_string());
        }
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if stderr.is_empty() {
            Err(format!(
                "本番反映コマンドが終了コード {} で失敗しました",
                out.status.code().unwrap_or(-1)
            ))
        } else {
            Err(stderr)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChiaApprovalStatus {
    Pending,
    Executed,
    Rejected,
    Invalidated,
    Failed,
}

impl ChiaApprovalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Executed => "executed",
            Self::Rejected => "rejected",
            Self::Invalidated => "invalidated",
            Self::Failed => "failed",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "executed" => Self::Executed,
            "rejected" => Self::Rejected,
            "invalidated" => Self::Invalidated,
            "failed" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaApprovalItem {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub operation: ChiaOperationKind,
    pub target_id: String,
    pub title: String,
    pub summary: String,
    pub evidence: String,
    pub snapshot_fingerprint: String,
    pub pr_number: Option<u64>,
    pub issue_number: Option<u64>,
    pub session_id: Option<String>,
    pub deploy_command: Option<String>,
    pub status: ChiaApprovalStatus,
    pub created_at_epoch: u64,
    pub resolved_at_epoch: Option<u64>,
    pub resolution_reason: Option<String>,
}

impl ChiaApprovalItem {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("projectId", &self.project_id)
            .str("projectName", &self.project_name)
            .str("operation", self.operation.as_str())
            .str("operationLabel", self.operation.label_ja())
            .str("targetId", &self.target_id)
            .str("title", &self.title)
            .str("summary", &self.summary)
            .str("evidence", &self.evidence)
            .str("snapshotFingerprint", &self.snapshot_fingerprint)
            .str("status", self.status.as_str())
            .num_u64("createdAtEpoch", self.created_at_epoch);
        if let Some(n) = self.pr_number {
            b = b.num_u64("prNumber", n);
        }
        if let Some(n) = self.issue_number {
            b = b.num_u64("issueNumber", n);
        }
        if let Some(ref sid) = self.session_id {
            b = b.str("sessionId", sid);
        }
        if let Some(ref cmd) = self.deploy_command {
            b = b.str("deployCommand", cmd);
        }
        if let Some(ts) = self.resolved_at_epoch {
            b = b.num_u64("resolvedAtEpoch", ts);
        }
        if let Some(ref reason) = self.resolution_reason {
            b = b.str("resolutionReason", reason);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        let operation = v
            .get("operation")
            .and_then(JsonValue::as_str)
            .and_then(ChiaOperationKind::parse)?;
        let target_id = v.get("targetId").and_then(JsonValue::as_str)?.to_string();
        let snapshot_fingerprint = v
            .get("snapshotFingerprint")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        Some(Self {
            id,
            project_id: project_id.clone(),
            project_name: v
                .get("projectName")
                .and_then(JsonValue::as_str)
                .unwrap_or(&project_id)
                .to_string(),
            operation,
            target_id,
            title: v
                .get("title")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            summary: v
                .get("summary")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            evidence: v
                .get("evidence")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            snapshot_fingerprint,
            pr_number: v.get("prNumber").and_then(JsonValue::as_u64),
            issue_number: v.get("issueNumber").and_then(JsonValue::as_u64),
            session_id: v
                .get("sessionId")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            deploy_command: v
                .get("deployCommand")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            status: v
                .get("status")
                .and_then(JsonValue::as_str)
                .map(ChiaApprovalStatus::parse)
                .unwrap_or(ChiaApprovalStatus::Pending),
            created_at_epoch: v
                .get("createdAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            resolved_at_epoch: v.get("resolvedAtEpoch").and_then(JsonValue::as_u64),
            resolution_reason: v
                .get("resolutionReason")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
        })
    }

    /// Converts a pending approval into a `ResidentAttentionItem` for the attention queue.
    pub fn to_attention_item(&self) -> ResidentAttentionItem {
        ResidentAttentionItem {
            project_id: self.project_id.clone(),
            project_name: self.project_name.clone(),
            session_id: self.id.clone(),
            kind: "chia_operation_approval".to_string(),
            epic_id: None,
            epic_name: None,
            title: self.title.clone(),
            agent: "chia".to_string(),
            stop_reason: format!("chia_approval_{}", self.operation.as_str()),
            reason_label: format!("承認待ち: {}", self.operation.label_ja()),
            question_summary: format!("{}（根拠: {}）", self.summary, self.evidence),
            last_action_text: Some(self.snapshot_fingerprint.clone()),
            pr_number: self.pr_number,
            pr_url: None,
            waiting_ms: 0,
            blocked_work_count: 1,
            priority_score: 90,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaTaskProposal {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub issue_number: Option<u64>,
    pub title: String,
    pub evidence: String,
    pub dedup_key: String,
    pub status: String,
    pub session_id: Option<String>,
    pub created_at_epoch: u64,
}

impl ChiaTaskProposal {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .str("projectId", &self.project_id)
            .str("projectName", &self.project_name)
            .str("title", &self.title)
            .str("evidence", &self.evidence)
            .str("dedupKey", &self.dedup_key)
            .str("status", &self.status)
            .num_u64("createdAtEpoch", self.created_at_epoch);
        if let Some(n) = self.issue_number {
            b = b.num_u64("issueNumber", n);
        }
        if let Some(ref sid) = self.session_id {
            b = b.str("sessionId", sid);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        Some(Self {
            id,
            project_id: project_id.clone(),
            project_name: v
                .get("projectName")
                .and_then(JsonValue::as_str)
                .unwrap_or(&project_id)
                .to_string(),
            issue_number: v.get("issueNumber").and_then(JsonValue::as_u64),
            title: v
                .get("title")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            evidence: v
                .get("evidence")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            dedup_key: v
                .get("dedupKey")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            status: v
                .get("status")
                .and_then(JsonValue::as_str)
                .unwrap_or("proposed")
                .to_string(),
            session_id: v
                .get("sessionId")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
            created_at_epoch: v
                .get("createdAtEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChiaOperationRecord {
    pub id: String,
    pub timestamp_epoch: u64,
    pub project_id: String,
    pub project_name: String,
    pub operation: ChiaOperationKind,
    pub target_id: String,
    pub outcome: String,
    pub reason: String,
    pub detail: Option<String>,
}

impl ChiaOperationRecord {
    pub fn to_json_value(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new()
            .str("id", &self.id)
            .num_u64("timestampEpoch", self.timestamp_epoch)
            .str("projectId", &self.project_id)
            .str("projectName", &self.project_name)
            .str("operation", self.operation.as_str())
            .str("operationLabel", self.operation.label_ja())
            .str("targetId", &self.target_id)
            .str("outcome", &self.outcome)
            .str("reason", &self.reason);
        if let Some(ref d) = self.detail {
            b = b.str("detail", d);
        }
        b.build()
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.to_string();
        let project_id = v.get("projectId").and_then(JsonValue::as_str)?.to_string();
        let operation = v
            .get("operation")
            .and_then(JsonValue::as_str)
            .and_then(ChiaOperationKind::parse)?;
        Some(Self {
            id,
            timestamp_epoch: v
                .get("timestampEpoch")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0),
            project_id: project_id.clone(),
            project_name: v
                .get("projectName")
                .and_then(JsonValue::as_str)
                .unwrap_or(&project_id)
                .to_string(),
            operation,
            target_id: v
                .get("targetId")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            outcome: v
                .get("outcome")
                .and_then(JsonValue::as_str)
                .unwrap_or("failed")
                .to_string(),
            reason: v
                .get("reason")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            detail: v
                .get("detail")
                .and_then(JsonValue::as_str)
                .map(ToString::to_string),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChiaAutoOperationCandidate {
    PrMerge {
        project_id: String,
        session_id: String,
        pr_number: u64,
        head_sha: String,
        pr_autopilot_mode: String,
    },
    IssueClose {
        project_id: String,
        session_id: String,
        pr_number: u64,
        issue_number: u64,
    },
    ProductionDeploy {
        project_id: String,
        session_id: String,
        pr_number: u64,
    },
    NewTask {
        project_id: String,
        issue_number: Option<u64>,
        title: String,
        evidence: String,
        existing_dedup_keys: HashSet<String>,
    },
}

impl ChiaAutoOperationCandidate {
    pub fn project_id(&self) -> &str {
        match self {
            Self::PrMerge { project_id, .. }
            | Self::IssueClose { project_id, .. }
            | Self::ProductionDeploy { project_id, .. }
            | Self::NewTask { project_id, .. } => project_id,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChiaOperationStore {
    pub approvals: Vec<ChiaApprovalItem>,
    pub proposals: Vec<ChiaTaskProposal>,
    pub records: Vec<ChiaOperationRecord>,
    pub active_auto_starts: BTreeMap<String, Vec<String>>,
    pub processed_post_merge_keys: HashSet<String>,
    pub baseline_merged_pr_keys: HashSet<String>,
    pub failed_deploy_attentions: Vec<ResidentAttentionItem>,
    pub pending_auto_candidates: Vec<ChiaAutoOperationCandidate>,
    pub in_flight_keys: HashSet<String>,
}

impl ChiaOperationStore {
    /// Returns true if recent auto-start failures for this target should block immediate retry
    /// (within 300s cooldown or >= 3 consecutive failures since the last success).
    #[must_use]
    pub fn auto_start_retry_blocked(
        &self,
        project_id: &str,
        dedup_key: &str,
        now_epoch: u64,
    ) -> bool {
        let mut consecutive_failures = 0usize;
        for rec in &self.records {
            if rec.project_id != project_id
                || rec.operation != ChiaOperationKind::AutoStartNewTask
                || rec.target_id != dedup_key
            {
                continue;
            }
            if rec.outcome == "executed" {
                break;
            }
            if rec.outcome == "failed" {
                if consecutive_failures == 0 && now_epoch.saturating_sub(rec.timestamp_epoch) < 300 {
                    return true;
                }
                consecutive_failures += 1;
                if consecutive_failures >= 3 {
                    return true;
                }
            }
        }
        false
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut active_map = BTreeMap::new();
        for (pid, keys) in &self.active_auto_starts {
            active_map.insert(
                pid.clone(),
                JsonValue::Array(keys.iter().map(|k| JsonValue::Str(k.clone())).collect()),
            );
        }
        let mut processed_sorted: Vec<&String> = self.processed_post_merge_keys.iter().collect();
        processed_sorted.sort();
        let mut baseline_sorted: Vec<&String> = self.baseline_merged_pr_keys.iter().collect();
        baseline_sorted.sort();
        JsonObjectBuilder::new()
            .val(
                "approvals",
                JsonValue::Array(self.approvals.iter().map(ChiaApprovalItem::to_json_value).collect()),
            )
            .val(
                "proposals",
                JsonValue::Array(self.proposals.iter().map(ChiaTaskProposal::to_json_value).collect()),
            )
            .val(
                "records",
                JsonValue::Array(self.records.iter().map(ChiaOperationRecord::to_json_value).collect()),
            )
            .val("activeAutoStarts", JsonValue::Object(active_map))
            .val(
                "processedPostMergeKeys",
                JsonValue::Array(
                    processed_sorted
                        .into_iter()
                        .map(|k| JsonValue::Str(k.clone()))
                        .collect(),
                ),
            )
            .val(
                "baselineMergedPrKeys",
                JsonValue::Array(
                    baseline_sorted
                        .into_iter()
                        .map(|k| JsonValue::Str(k.clone()))
                        .collect(),
                ),
            )
            .build()
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        let approvals = v
            .get("approvals")
            .and_then(JsonValue::as_array)
            .map(|arr| arr.iter().filter_map(ChiaApprovalItem::from_json_value).collect())
            .unwrap_or_default();
        let proposals = v
            .get("proposals")
            .and_then(JsonValue::as_array)
            .map(|arr| arr.iter().filter_map(ChiaTaskProposal::from_json_value).collect())
            .unwrap_or_default();
        let records = v
            .get("records")
            .and_then(JsonValue::as_array)
            .map(|arr| arr.iter().filter_map(ChiaOperationRecord::from_json_value).collect())
            .unwrap_or_default();
        let mut active_auto_starts = BTreeMap::new();
        if let Some(obj) = v.get("activeAutoStarts").and_then(JsonValue::as_object) {
            for (pid, val) in obj {
                if let Some(arr) = val.as_array() {
                    let keys: Vec<String> = arr
                        .iter()
                        .filter_map(JsonValue::as_str)
                        .map(ToString::to_string)
                        .collect();
                    if !keys.is_empty() {
                        active_auto_starts.insert(pid.clone(), keys);
                    }
                }
            }
        }
        let processed_post_merge_keys = v
            .get("processedPostMergeKeys")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let baseline_merged_pr_keys = v
            .get("baselineMergedPrKeys")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            approvals,
            proposals,
            records,
            active_auto_starts,
            processed_post_merge_keys,
            baseline_merged_pr_keys,
            failed_deploy_attentions: Vec::new(),
            pending_auto_candidates: Vec::new(),
            in_flight_keys: HashSet::new(),
        }
    }

    pub fn try_reserve_in_flight(&mut self, key: &str) -> bool {
        self.in_flight_keys.insert(key.to_string())
    }

    pub fn release_in_flight(&mut self, key: &str) {
        self.in_flight_keys.remove(key);
    }

    pub fn post_merge_issue_key(project_id: &str, pr_number: u64, issue_number: u64) -> String {
        format!("{project_id}:issue_close:pr:{pr_number}:issue:{issue_number}")
    }

    pub fn post_merge_deploy_key(project_id: &str, pr_number: u64) -> String {
        format!("{project_id}:production_deploy:pr:{pr_number}")
    }

    pub fn baseline_merged_pr_key(project_id: &str, pr_number: u64) -> String {
        format!("{project_id}:pr:{pr_number}")
    }

    pub fn release_completed_auto_start(&mut self, project_id: &str, dedup_key: &str) {
        if let Some(list) = self.active_auto_starts.get_mut(project_id) {
            list.retain(|k| k != dedup_key);
            if list.is_empty() {
                self.active_auto_starts.remove(project_id);
            }
        }
    }

    pub fn build_json(&self) -> String {
        JsonObjectBuilder::new()
            .str("status", "ok")
            .val(
                "approvals",
                JsonValue::Array(self.approvals.iter().map(ChiaApprovalItem::to_json_value).collect()),
            )
            .val(
                "proposals",
                JsonValue::Array(self.proposals.iter().map(ChiaTaskProposal::to_json_value).collect()),
            )
            .val(
                "records",
                JsonValue::Array(self.records.iter().map(ChiaOperationRecord::to_json_value).collect()),
            )
            .build_string()
    }

    pub fn push_record(
        &mut self,
        timestamp_epoch: u64,
        project_id: &str,
        project_name: &str,
        operation: ChiaOperationKind,
        target_id: &str,
        outcome: &str,
        reason: &str,
        detail: Option<&str>,
    ) {
        let id = format!(
            "chia-rec-{}-{}-{}-{}",
            timestamp_epoch,
            operation.as_str(),
            target_id,
            self.records.len() + 1
        );
        self.records.insert(
            0,
            ChiaOperationRecord {
                id,
                timestamp_epoch,
                project_id: project_id.to_string(),
                project_name: project_name.to_string(),
                operation,
                target_id: target_id.to_string(),
                outcome: outcome.to_string(),
                reason: reason.to_string(),
                detail: detail.map(ToString::to_string),
            },
        );
        if self.records.len() > MAX_OPERATION_RECORDS {
            self.records.truncate(MAX_OPERATION_RECORDS);
        }
    }

    pub fn pending_approvals(&self) -> Vec<&ChiaApprovalItem> {
        self.approvals
            .iter()
            .filter(|a| a.status == ChiaApprovalStatus::Pending)
            .collect()
    }

    /// Registers or refreshes a `Pending` approval item.
    /// Returns `Some(id)` if a pending approval exists/was created, `None` if this exact snapshot
    /// was already rejected, executed, or failed.
    pub fn enqueue_or_refresh_approval(
        &mut self,
        mut item: ChiaApprovalItem,
        now_epoch: u64,
    ) -> Option<String> {
        let already_settled = self.approvals.iter().any(|a| {
            a.project_id == item.project_id
                && a.operation == item.operation
                && a.target_id == item.target_id
                && matches!(
                    a.status,
                    ChiaApprovalStatus::Rejected
                        | ChiaApprovalStatus::Executed
                        | ChiaApprovalStatus::Failed
                )
                && a.snapshot_fingerprint == item.snapshot_fingerprint
        });
        if already_settled {
            return None;
        }
        let mut exact_pending_id = None;
        for existing in &mut self.approvals {
            if existing.project_id == item.project_id
                && existing.operation == item.operation
                && existing.target_id == item.target_id
                && existing.status == ChiaApprovalStatus::Pending
            {
                if existing.snapshot_fingerprint == item.snapshot_fingerprint {
                    exact_pending_id = Some(existing.id.clone());
                } else {
                    existing.status = ChiaApprovalStatus::Invalidated;
                    existing.resolved_at_epoch = Some(now_epoch);
                    existing.resolution_reason =
                        Some("対象の状態が更新されたため承認待ちを失効しました".to_string());
                }
            }
        }
        if let Some(id) = exact_pending_id {
            return Some(id);
        }
        item.status = ChiaApprovalStatus::Pending;
        item.created_at_epoch = now_epoch;
        let id = item.id.clone();
        self.approvals.insert(0, item);
        if self.approvals.len() > MAX_APPROVAL_ITEMS {
            self.approvals.truncate(MAX_APPROVAL_ITEMS);
        }
        Some(id)
    }

    pub fn reject_approval(
        &mut self,
        approval_id: &str,
        reason: &str,
        now_epoch: u64,
    ) -> Result<ChiaApprovalItem, String> {
        let Some(pos) = self
            .approvals
            .iter()
            .position(|a| a.id == approval_id && a.status == ChiaApprovalStatus::Pending)
        else {
            return Err("対象の承認待ち項目が見つかりません".to_string());
        };
        let reason_text = if reason.trim().is_empty() {
            "ユーザーにより却下されました".to_string()
        } else {
            reason.trim().to_string()
        };
        self.approvals[pos].status = ChiaApprovalStatus::Rejected;
        self.approvals[pos].resolved_at_epoch = Some(now_epoch);
        self.approvals[pos].resolution_reason = Some(reason_text.clone());
        let cloned = self.approvals[pos].clone();
        self.push_record(
            now_epoch,
            &cloned.project_id,
            &cloned.project_name,
            cloned.operation,
            &cloned.target_id,
            "rejected",
            &reason_text,
            None,
        );
        Ok(cloned)
    }
}

/// Enforces the parent project's operation permission as a hard ceiling for derived bots.
pub fn effective_bot_operation_permission(
    proj: &ProjectRecord,
    op: ChiaOperationKind,
    requested: ChiaActionPermission,
) -> ChiaActionPermission {
    if !proj.resident_agent.enabled {
        return ChiaActionPermission::Deny;
    }
    let parent = proj.resident_agent.operation_permissions.get(op);
    match (parent, requested) {
        (ChiaActionPermission::Deny, _) | (_, ChiaActionPermission::Deny) => {
            ChiaActionPermission::Deny
        }
        (ChiaActionPermission::Ask, _) | (_, ChiaActionPermission::Ask) => {
            ChiaActionPermission::Ask
        }
        (ChiaActionPermission::Auto, ChiaActionPermission::Auto) => ChiaActionPermission::Auto,
    }
}

/// Verifies common Rust-side execution gates independent of LLM output.
pub fn check_operation_gate(
    proj: &ProjectRecord,
    op: ChiaOperationKind,
    global_paused: bool,
    from_explicit_approval: bool,
) -> Result<(), String> {
    if global_paused {
        return Err("Chia が一時停止中のため実行できません".to_string());
    }
    if !proj.resident_agent.enabled {
        return Err("このプロジェクトの常駐エージェントが無効です".to_string());
    }
    match proj.resident_agent.operation_permissions.get(op) {
        ChiaActionPermission::Deny => {
            Err(format!("{} はこのプロジェクトで不許可に設定されています", op.label_ja()))
        }
        ChiaActionPermission::Ask if !from_explicit_approval => {
            Err(format!("{} は毎回承認が必要です", op.label_ja()))
        }
        ChiaActionPermission::Ask | ChiaActionPermission::Auto => Ok(()),
    }
}

fn check_rollup_passing(rollup: &[JsonValue]) -> Result<(), String> {
    for item in rollup {
        let conclusion = item
            .get("conclusion")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let status = item
            .get("status")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let state = item
            .get("state")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        if matches!(
            status.as_str(),
            "QUEUED" | "IN_PROGRESS" | "PENDING" | "WAITING" | "REQUESTED"
        ) || matches!(state.as_str(), "PENDING" | "EXPECTED")
        {
            return Err("CI チェックが完了していないためマージを拒否しました".to_string());
        }
        if !conclusion.is_empty()
            && !matches!(conclusion.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED")
        {
            return Err(format!("CI が失敗しているためマージを拒否しました ({conclusion})"));
        }
        if matches!(state.as_str(), "FAILURE" | "ERROR") {
            return Err("CI ステータスが失敗しているためマージを拒否しました".to_string());
        }
    }
    Ok(())
}

/// Validates all PR merge preconditions against freshly fetched PR JSON.
pub fn verify_pr_ready_for_merge(
    pr_json: &JsonValue,
    expected_head_sha: &str,
    pr_autopilot_mode: Option<&str>,
) -> Result<String, String> {
    if pr_autopilot_mode == Some("auto_fix_merge") {
        return Err("PR Autopilot (auto_fix_merge) と二重実行になるためマージをスキップしました".to_string());
    }
    let expected = expected_head_sha.trim();
    if expected.is_empty() {
        return Err("比較対象の head SHA が指定されていないためマージを拒否しました".to_string());
    }
    let state = pr_json
        .get("state")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if !state.eq_ignore_ascii_case("OPEN") {
        return Err(format!("PR の状態が OPEN ではないためマージを拒否しました ({state})"));
    }
    let head_sha = pr_json
        .get("headRefOid")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .trim();
    if head_sha != expected {
        return Err("PR の head SHA が変化したためマージを拒否しました".to_string());
    }
    let merge_state = pr_json
        .get("mergeStateStatus")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let mergeable = pr_json
        .get("mergeable")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if merge_state.eq_ignore_ascii_case("DIRTY")
        || mergeable.eq_ignore_ascii_case("CONFLICTING")
        || (!mergeable.is_empty() && !mergeable.eq_ignore_ascii_case("MERGEABLE"))
    {
        return Err("PR にコンフリクトまたはマージ不可状態があるため拒否しました".to_string());
    }
    if let Some(rollup) = pr_json.get("statusCheckRollup").and_then(JsonValue::as_array) {
        check_rollup_passing(rollup)?;
    }
    let review_decision = pr_json
        .get("reviewDecision")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if matches!(review_decision, "CHANGES_REQUESTED" | "REVIEW_REQUIRED") {
        return Err(format!(
            "必要なレビューが完了していないためマージを拒否しました ({review_decision})"
        ));
    }
    if let Some(threads) = pr_json.get("reviewThreads").and_then(JsonValue::as_array) {
        let has_open_thread = threads.iter().any(|t| {
            !t.get("isResolved").and_then(JsonValue::as_bool).unwrap_or(false)
                && !t.get("isOutdated").and_then(JsonValue::as_bool).unwrap_or(false)
        });
        if has_open_thread {
            return Err("未解決のレビュースレッドが残っているためマージを拒否しました".to_string());
        }
    }
    if let Some(reviews) = pr_json
        .get("changesRequestedReviews")
        .and_then(JsonValue::as_array)
    {
        if !reviews.is_empty() {
            return Err("変更要求レビューが残っているためマージを拒否しました".to_string());
        }
    }
    Ok(head_sha.to_string())
}

/// Validates Issue close preconditions: corresponding PR must be MERGED and Issue must be OPEN.
pub fn verify_issue_close_preconditions(
    pr_json: &JsonValue,
    issue_json: &JsonValue,
    issue_number: u64,
    linked_from_session: bool,
) -> Result<(), String> {
    let pr_state = pr_json
        .get("state")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if !pr_state.eq_ignore_ascii_case("MERGED") {
        return Err(format!(
            "対応 PR が MERGED ではないため Issue #{issue_number} をクローズできません ({pr_state})"
        ));
    }
    let refs_match = pr_json
        .get("closingIssuesReferences")
        .and_then(JsonValue::as_array)
        .is_some_and(|arr| {
            arr.iter()
                .any(|item| item.get("number").and_then(JsonValue::as_u64) == Some(issue_number))
        });
    if !refs_match && !linked_from_session {
        return Err(format!(
            "PR と Issue #{issue_number} の紐付けを確認できないためクローズを拒否しました"
        ));
    }
    let issue_state = issue_json
        .get("state")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if !issue_state.eq_ignore_ascii_case("OPEN") {
        return Err(format!(
            "Issue #{issue_number} は既に OPEN ではありません ({issue_state})"
        ));
    }
    Ok(())
}

/// Returns the user-registered production deploy command or an error if missing.
pub fn verify_production_deploy_command(proj: &ProjectRecord) -> Result<String, String> {
    let Some(cmd) = proj.resident_agent.production_deploy_command.as_deref() else {
        return Err("本番反映コマンドがプロジェクト設定に登録されていません".to_string());
    };
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return Err("本番反映コマンドが空のため実行できません".to_string());
    }
    Ok(trimmed.to_string())
}

/// Executes PR merge via shared bridge helper after re-checking gates and PR state.
pub fn execute_pr_merge_operation(
    store: &mut ChiaOperationStore,
    proj: &ProjectRecord,
    repo_dir: &str,
    pr_number: u64,
    expected_head_sha: &str,
    pr_autopilot_mode: Option<&str>,
    global_paused: bool,
    from_explicit_approval: bool,
    now_epoch: u64,
    runner: &dyn ChiaCommandRunner,
) -> Result<merge::MergeSuccess, String> {
    let target_id = format!("pr:{pr_number}");
    let flight_key = format!("{}:pr_merge:{pr_number}", proj.id);
    if let Err(reason) = check_operation_gate(proj, ChiaOperationKind::PrMerge, global_paused, from_explicit_approval) {
        store.push_record(now_epoch, &proj.id, &proj.name, ChiaOperationKind::PrMerge, &target_id, "failed", &reason, None);
        return Err(reason);
    }
    if !store.in_flight_keys.insert(flight_key.clone()) {
        let reason = format!("PR #{pr_number} のマージは既に実行中です");
        store.push_record(now_epoch, &proj.id, &proj.name, ChiaOperationKind::PrMerge, &target_id, "failed", &reason, None);
        return Err(reason);
    }
    let res = (|| {
        let view_args = vec![
            "pr".into(),
            "view".into(),
            pr_number.to_string(),
            "--json".into(),
            "state,headRefOid,mergeStateStatus,mergeable,reviewDecision,statusCheckRollup".into(),
        ];
        let raw_view = runner.run_gh(repo_dir, &view_args)?;
        let pr_json = JsonValue::parse(&raw_view)
            .map_err(|e| format!("PR 状態の解析に失敗しました: {e}"))?;
        let confirmed_sha = verify_pr_ready_for_merge(&pr_json, expected_head_sha, pr_autopilot_mode)?;
        crate::server::LocalBridgeServer::execute_pr_merge_with_runner(
            repo_dir,
            pr_number,
            "squash",
            Some(&confirmed_sha),
            |dir, args| runner.run_gh(dir, args),
        )
        .map_err(|f| f.message)
    })();
    store.in_flight_keys.remove(&flight_key);
    match res {
        Ok(success) => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::PrMerge,
                &target_id,
                "executed",
                &format!("PR #{pr_number} をマージしました"),
                success.merge_commit_sha.as_deref(),
            );
            Ok(success)
        }
        Err(reason) => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::PrMerge,
                &target_id,
                "failed",
                &reason,
                None,
            );
            Err(reason)
        }
    }
}

/// Executes Issue close only when the corresponding PR is confirmed MERGED.
pub fn execute_issue_close_operation(
    store: &mut ChiaOperationStore,
    proj: &ProjectRecord,
    repo_dir: &str,
    pr_number: u64,
    issue_number: u64,
    linked_from_session: bool,
    global_paused: bool,
    from_explicit_approval: bool,
    now_epoch: u64,
    runner: &dyn ChiaCommandRunner,
) -> Result<(), String> {
    let target_id = format!("issue:{issue_number}");
    let flight_key = format!("{}:issue_close:{issue_number}", proj.id);
    if let Err(reason) = check_operation_gate(proj, ChiaOperationKind::IssueClose, global_paused, from_explicit_approval) {
        store.push_record(now_epoch, &proj.id, &proj.name, ChiaOperationKind::IssueClose, &target_id, "failed", &reason, None);
        return Err(reason);
    }
    if !store.in_flight_keys.insert(flight_key.clone()) {
        let reason = format!("Issue #{issue_number} のクローズは既に実行中です");
        store.push_record(now_epoch, &proj.id, &proj.name, ChiaOperationKind::IssueClose, &target_id, "failed", &reason, None);
        return Err(reason);
    }
    let res: Result<(), String> = (|| {
        let pr_args = vec![
            "pr".into(),
            "view".into(),
            pr_number.to_string(),
            "--json".into(),
            "state,closingIssuesReferences".into(),
        ];
        let issue_args = vec![
            "issue".into(),
            "view".into(),
            issue_number.to_string(),
            "--json".into(),
            "state,number".into(),
        ];
        let pr_raw = runner.run_gh(repo_dir, &pr_args)?;
        let pr_json = JsonValue::parse(&pr_raw)
            .map_err(|e| format!("PR 状態の解析に失敗しました: {e}"))?;
        let issue_raw = runner.run_gh(repo_dir, &issue_args)?;
        let issue_json = JsonValue::parse(&issue_raw)
            .map_err(|e| format!("Issue 状態の解析に失敗しました: {e}"))?;
        verify_issue_close_preconditions(&pr_json, &issue_json, issue_number, linked_from_session)?;
        let close_args = ga::build_issue_state_args(issue_number, "close", Some("completed"))?;
        runner.run_gh(repo_dir, &close_args)?;
        Ok(())
    })();
    store.in_flight_keys.remove(&flight_key);
    match res {
        Ok(()) => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::IssueClose,
                &target_id,
                "executed",
                &format!("PR #{pr_number} のマージ確認後に Issue #{issue_number} をクローズしました"),
                None,
            );
            Ok(())
        }
        Err(reason) => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::IssueClose,
                &target_id,
                "failed",
                &reason,
                None,
            );
            Err(reason)
        }
    }
}

/// Executes only the user-registered production deploy command on the project repository.
pub fn execute_production_deploy_operation(
    store: &mut ChiaOperationStore,
    proj: &ProjectRecord,
    repo_dir: &str,
    global_paused: bool,
    from_explicit_approval: bool,
    now_epoch: u64,
    runner: &dyn ChiaCommandRunner,
) -> Result<String, String> {
    let target_id = "deploy".to_string();
    let flight_key = format!("{}:production_deploy", proj.id);
    if let Err(reason) = check_operation_gate(proj, ChiaOperationKind::ProductionDeploy, global_paused, from_explicit_approval) {
        store.push_record(now_epoch, &proj.id, &proj.name, ChiaOperationKind::ProductionDeploy, &target_id, "failed", &reason, None);
        return Err(reason);
    }
    let command = match verify_production_deploy_command(proj) {
        Ok(c) => c,
        Err(reason) => {
            store.push_record(now_epoch, &proj.id, &proj.name, ChiaOperationKind::ProductionDeploy, &target_id, "failed", &reason, None);
            return Err(reason);
        }
    };
    if !store.in_flight_keys.insert(flight_key.clone()) {
        let reason = "本番反映コマンドは既に実行中です".to_string();
        store.push_record(now_epoch, &proj.id, &proj.name, ChiaOperationKind::ProductionDeploy, &target_id, "failed", &reason, None);
        return Err(reason);
    }
    let res = runner.run_shell(repo_dir, &command);
    store.in_flight_keys.remove(&flight_key);
    match res {
        Ok(out) => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::ProductionDeploy,
                &target_id,
                "executed",
                &format!("登録済み本番反映コマンドを実行しました: {command}"),
                Some(out.trim()),
            );
            Ok(out)
        }
        Err(reason) => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::ProductionDeploy,
                &target_id,
                "failed",
                &reason,
                None,
            );
            Err(reason)
        }
    }
}

/// Evaluates a grounded new-task candidate for proposal (`propose_new_task`) and auto-start (`auto_start_new_task`).
pub fn handle_new_task_candidate(
    store: &mut ChiaOperationStore,
    proj: &ProjectRecord,
    issue_number: Option<u64>,
    title: &str,
    evidence: &str,
    existing_dedup_keys: &HashSet<String>,
    global_paused: bool,
    now_epoch: u64,
    start_fn: impl FnOnce(&str, Option<u64>, &str) -> Result<String, String>,
) -> Result<Option<String>, String> {
    if global_paused || !proj.resident_agent.enabled {
        return Ok(None);
    }
    let dedup_key = match issue_number {
        Some(n) => format!("issue:{n}"),
        None => format!("title:{}", title.trim().to_ascii_lowercase()),
    };
    if evidence.trim().is_empty() {
        return Err("新規タスクの提案・着手には未着手Issueなどの根拠が必要です".to_string());
    }
    let propose_perm = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::ProposeNewTask);
    if propose_perm == ChiaActionPermission::Auto
        && !store
            .proposals
            .iter()
            .any(|p| p.project_id == proj.id && p.dedup_key == dedup_key)
    {
        store.proposals.insert(
            0,
            ChiaTaskProposal {
                id: format!("chia-prop-{}-{now_epoch}", proj.id),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                issue_number,
                title: title.to_string(),
                evidence: evidence.to_string(),
                dedup_key: dedup_key.clone(),
                status: "proposed".to_string(),
                session_id: None,
                created_at_epoch: now_epoch,
            },
        );
        if store.proposals.len() > MAX_PROPOSAL_ITEMS {
            store.proposals.truncate(MAX_PROPOSAL_ITEMS);
        }
        store.push_record(
            now_epoch,
            &proj.id,
            &proj.name,
            ChiaOperationKind::ProposeNewTask,
            &dedup_key,
            "executed",
            &format!("新規タスクを提案しました: {title}"),
            Some(evidence),
        );
    } else if propose_perm == ChiaActionPermission::Ask {
        store.enqueue_or_refresh_approval(
            ChiaApprovalItem {
                id: format!("chia-op:{}:propose:{dedup_key}", proj.id),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                operation: ChiaOperationKind::ProposeNewTask,
                target_id: dedup_key.clone(),
                title: format!("新規タスク提案: {title}"),
                summary: format!("未着手タスク「{title}」を提案します"),
                evidence: evidence.to_string(),
                snapshot_fingerprint: format!("propose:{dedup_key}:{title}"),
                pr_number: None,
                issue_number,
                session_id: None,
                deploy_command: None,
                status: ChiaApprovalStatus::Pending,
                created_at_epoch: now_epoch,
                resolved_at_epoch: None,
                resolution_reason: None,
            },
            now_epoch,
        );
    }

    let start_perm = proj
        .resident_agent
        .operation_permissions
        .get(ChiaOperationKind::AutoStartNewTask);
    if start_perm == ChiaActionPermission::Deny {
        return Ok(None);
    }
    let active_for_proj = store.active_auto_starts.get(&proj.id).map_or(0, Vec::len);
    if existing_dedup_keys.contains(&dedup_key)
        || store
            .active_auto_starts
            .get(&proj.id)
            .is_some_and(|keys| keys.iter().any(|k| k == &dedup_key))
    {
        return Ok(None);
    }
    if start_perm == ChiaActionPermission::Ask {
        store.enqueue_or_refresh_approval(
            ChiaApprovalItem {
                id: format!("chia-op:{}:autostart:{dedup_key}", proj.id),
                project_id: proj.id.clone(),
                project_name: proj.name.clone(),
                operation: ChiaOperationKind::AutoStartNewTask,
                target_id: dedup_key.clone(),
                title: format!("新規タスク自動着手: {title}"),
                summary: format!("未着手タスク「{title}」のセッションを起動します"),
                evidence: evidence.to_string(),
                snapshot_fingerprint: format!("autostart:{dedup_key}:{title}"),
                pr_number: None,
                issue_number,
                session_id: None,
                deploy_command: None,
                status: ChiaApprovalStatus::Pending,
                created_at_epoch: now_epoch,
                resolved_at_epoch: None,
                resolution_reason: None,
            },
            now_epoch,
        );
        return Ok(None);
    }
    if active_for_proj >= proj.resident_agent.max_concurrent_auto_starts as usize {
        return Err(format!(
            "新規タスク自動着手の同時実行数上限 ({}) に達しているためスキップしました",
            proj.resident_agent.max_concurrent_auto_starts
        ));
    }
    match start_fn(title, issue_number, evidence) {
        Ok(session_id) => {
            store
                .active_auto_starts
                .entry(proj.id.clone())
                .or_default()
                .push(dedup_key.clone());
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::AutoStartNewTask,
                &dedup_key,
                "executed",
                &format!("新規タスクに着手しました: {title}"),
                Some(&session_id),
            );
            Ok(Some(session_id))
        }
        Err(reason) => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::AutoStartNewTask,
                &dedup_key,
                "failed",
                &reason,
                None,
            );
            Err(reason)
        }
    }
}

/// Validates that an approval's target snapshot still matches before executing it.
pub fn validate_approval_snapshot(
    store: &mut ChiaOperationStore,
    approval_id: &str,
    current_snapshot_fingerprint: &str,
    now_epoch: u64,
) -> Result<ChiaApprovalItem, String> {
    let Some(pos) = store
        .approvals
        .iter()
        .position(|a| a.id == approval_id && a.status == ChiaApprovalStatus::Pending)
    else {
        return Err("対象の承認待ち項目が見つかりません".to_string());
    };
    if store.approvals[pos].snapshot_fingerprint != current_snapshot_fingerprint {
        let reason = "承認後に対象の内容が変更されたため承認を無効化しました".to_string();
        store.approvals[pos].status = ChiaApprovalStatus::Invalidated;
        store.approvals[pos].resolved_at_epoch = Some(now_epoch);
        store.approvals[pos].resolution_reason = Some(reason.clone());
        let item = store.approvals[pos].clone();
        store.push_record(
            now_epoch,
            &item.project_id,
            &item.project_name,
            item.operation,
            &item.target_id,
            "invalidated",
            &reason,
            None,
        );
        return Err(reason);
    }
    Ok(store.approvals[pos].clone())
}

pub fn mark_approval_outcome(
    store: &mut ChiaOperationStore,
    approval_id: &str,
    succeeded: bool,
    reason: &str,
    now_epoch: u64,
) {
    if let Some(item) = store.approvals.iter_mut().find(|a| a.id == approval_id) {
        item.status = if succeeded {
            ChiaApprovalStatus::Executed
        } else {
            ChiaApprovalStatus::Failed
        };
        item.resolved_at_epoch = Some(now_epoch);
        item.resolution_reason = Some(reason.to_string());
    }
}

/// Computes the latest snapshot fingerprint for a pending approval to detect target drift.
pub fn compute_current_snapshot_fingerprint(
    item: &ChiaApprovalItem,
    proj: &ProjectRecord,
    repo_dir: &str,
    runner: &dyn ChiaCommandRunner,
) -> Result<String, String> {
    match item.operation {
        ChiaOperationKind::PrMerge => {
            let pr_num = item
                .pr_number
                .ok_or_else(|| "PR 番号が記録されていません".to_string())?;
            let args = vec![
                "pr".into(),
                "view".into(),
                pr_num.to_string(),
                "--json".into(),
                "state,headRefOid".into(),
            ];
            let raw = runner.run_gh(repo_dir, &args)?;
            let parsed = JsonValue::parse(&raw)
                .map_err(|e| format!("PR 状態の解析に失敗しました: {e}"))?;
            let state = parsed
                .get("state")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            let head_sha = parsed
                .get("headRefOid")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .trim();
            if !state.eq_ignore_ascii_case("OPEN") {
                return Ok(format!("pr_merge:{pr_num}:{state}:{head_sha}"));
            }
            Ok(format!("pr_merge:{pr_num}:{head_sha}"))
        }
        ChiaOperationKind::IssueClose => {
            let pr_num = item
                .pr_number
                .ok_or_else(|| "PR 番号が記録されていません".to_string())?;
            let issue_num = item
                .issue_number
                .ok_or_else(|| "Issue 番号が記録されていません".to_string())?;
            let args = vec![
                "pr".into(),
                "view".into(),
                pr_num.to_string(),
                "--json".into(),
                "state".into(),
            ];
            let raw = runner.run_gh(repo_dir, &args)?;
            let parsed = JsonValue::parse(&raw)
                .map_err(|e| format!("PR 状態の解析に失敗しました: {e}"))?;
            let state = parsed
                .get("state")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            Ok(format!("issue_close:{issue_num}:pr:{pr_num}:{state}"))
        }
        ChiaOperationKind::ProductionDeploy => {
            let cmd = verify_production_deploy_command(proj)?;
            let pr_num = item.pr_number.unwrap_or(0);
            Ok(format!("deploy:{cmd}:pr:{pr_num}"))
        }
        ChiaOperationKind::ProposeNewTask | ChiaOperationKind::AutoStartNewTask => {
            Ok(item.snapshot_fingerprint.clone())
        }
    }
}

/// Approves and executes a pending Chia operation after verifying gates and snapshot integrity.
pub fn approve_and_execute_operation(
    store: &mut ChiaOperationStore,
    proj: &ProjectRecord,
    approval_id: &str,
    global_paused: bool,
    now_epoch: u64,
    runner: &dyn ChiaCommandRunner,
) -> Result<ChiaApprovalItem, String> {
    let pending = store
        .approvals
        .iter()
        .find(|a| a.id == approval_id && a.status == ChiaApprovalStatus::Pending)
        .cloned()
        .ok_or_else(|| "対象の承認待ち項目が見つかりません".to_string())?;
    check_operation_gate(proj, pending.operation, global_paused, true)?;
    let repo_dir = proj
        .primary_repo_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "対象プロジェクトのプライマリリポジトリが未設定です".to_string())?;
    let current_fp = compute_current_snapshot_fingerprint(&pending, proj, repo_dir, runner)?;
    let validated = validate_approval_snapshot(store, approval_id, &current_fp, now_epoch)?;

    let exec_res: Result<String, String> = match validated.operation {
        ChiaOperationKind::PrMerge => {
            let pr_num = validated
                .pr_number
                .ok_or_else(|| "PR 番号が記録されていません".to_string())?;
            let expected_sha = validated
                .snapshot_fingerprint
                .rsplit(':')
                .next()
                .unwrap_or("");
            execute_pr_merge_operation(
                store,
                proj,
                repo_dir,
                pr_num,
                expected_sha,
                None,
                global_paused,
                true,
                now_epoch,
                runner,
            )
            .map(|_| format!("PR #{pr_num} をマージしました"))
        }
        ChiaOperationKind::IssueClose => {
            let pr_num = validated
                .pr_number
                .ok_or_else(|| "PR 番号が記録されていません".to_string())?;
            let issue_num = validated
                .issue_number
                .ok_or_else(|| "Issue 番号が記録されていません".to_string())?;
            execute_issue_close_operation(
                store,
                proj,
                repo_dir,
                pr_num,
                issue_num,
                true,
                global_paused,
                true,
                now_epoch,
                runner,
            )
            .map(|()| format!("Issue #{issue_num} をクローズしました"))
        }
        ChiaOperationKind::ProductionDeploy => execute_production_deploy_operation(
            store,
            proj,
            repo_dir,
            global_paused,
            true,
            now_epoch,
            runner,
        )
        .map(|_| "本番反映コマンドを実行しました".to_string()),
        ChiaOperationKind::ProposeNewTask => {
            if !store
                .proposals
                .iter()
                .any(|p| p.project_id == proj.id && p.dedup_key == validated.target_id)
            {
                store.proposals.insert(
                    0,
                    ChiaTaskProposal {
                        id: format!("chia-prop-{}-{now_epoch}", proj.id),
                        project_id: proj.id.clone(),
                        project_name: proj.name.clone(),
                        issue_number: validated.issue_number,
                        title: validated.title.clone(),
                        evidence: validated.evidence.clone(),
                        dedup_key: validated.target_id.clone(),
                        status: "proposed".to_string(),
                        session_id: None,
                        created_at_epoch: now_epoch,
                    },
                );
                if store.proposals.len() > MAX_PROPOSAL_ITEMS {
                    store.proposals.truncate(MAX_PROPOSAL_ITEMS);
                }
            }
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::ProposeNewTask,
                &validated.target_id,
                "executed",
                &format!("承認された新規タスク提案を確定しました: {}", validated.title),
                Some(&validated.evidence),
            );
            Ok("新規タスク提案を確定しました".to_string())
        }
        ChiaOperationKind::AutoStartNewTask => {
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                ChiaOperationKind::AutoStartNewTask,
                &validated.target_id,
                "executed",
                &format!("承認された新規タスクの着手を許可しました: {}", validated.title),
                Some(&validated.evidence),
            );
            Ok("新規タスクの着手を確定しました".to_string())
        }
    };

    match exec_res {
        Ok(msg) => {
            mark_approval_outcome(store, approval_id, true, &msg, now_epoch);
            store
                .approvals
                .iter()
                .find(|a| a.id == approval_id)
                .cloned()
                .ok_or_else(|| "承認結果の取得に失敗しました".to_string())
        }
        Err(err) => {
            mark_approval_outcome(store, approval_id, false, &err, now_epoch);
            Err(err)
        }
    }
}

pub fn flight_key_for_operation(project_id: &str, op: ChiaOperationKind, target_id: &str) -> String {
    format!("{project_id}:{}:{target_id}", op.as_str())
}

/// Executes PR merge outside the resident lock via `ChiaCommandRunner`.
pub fn execute_pr_merge_external(
    repo_dir: &str,
    pr_number: u64,
    expected_head_sha: &str,
    pr_autopilot_mode: Option<&str>,
    runner: &dyn ChiaCommandRunner,
) -> Result<merge::MergeSuccess, String> {
    let view_args = vec![
        "pr".into(),
        "view".into(),
        pr_number.to_string(),
        "--json".into(),
        "state,headRefOid,mergeStateStatus,mergeable,reviewDecision,statusCheckRollup".into(),
    ];
    let raw_view = runner.run_gh(repo_dir, &view_args)?;
    let pr_json = JsonValue::parse(&raw_view)
        .map_err(|e| format!("PR 状態の解析に失敗しました: {e}"))?;
    let confirmed_sha = verify_pr_ready_for_merge(&pr_json, expected_head_sha, pr_autopilot_mode)?;
    crate::server::LocalBridgeServer::execute_pr_merge_with_runner(
        repo_dir,
        pr_number,
        "squash",
        Some(&confirmed_sha),
        |dir, args| runner.run_gh(dir, args),
    )
    .map_err(|f| f.message)
}

/// Executes Issue close outside the resident lock via `ChiaCommandRunner`.
pub fn execute_issue_close_external(
    repo_dir: &str,
    pr_number: u64,
    issue_number: u64,
    linked_from_session: bool,
    runner: &dyn ChiaCommandRunner,
) -> Result<(), String> {
    let pr_args = vec![
        "pr".into(),
        "view".into(),
        pr_number.to_string(),
        "--json".into(),
        "state,closingIssuesReferences".into(),
    ];
    let issue_args = vec![
        "issue".into(),
        "view".into(),
        issue_number.to_string(),
        "--json".into(),
        "state,number".into(),
    ];
    let pr_raw = runner.run_gh(repo_dir, &pr_args)?;
    let pr_json = JsonValue::parse(&pr_raw)
        .map_err(|e| format!("PR 状態の解析に失敗しました: {e}"))?;
    let issue_raw = runner.run_gh(repo_dir, &issue_args)?;
    let issue_json = JsonValue::parse(&issue_raw)
        .map_err(|e| format!("Issue 状態の解析に失敗しました: {e}"))?;
    verify_issue_close_preconditions(&pr_json, &issue_json, issue_number, linked_from_session)?;
    let close_args = ga::build_issue_state_args(issue_number, "close", Some("completed"))?;
    runner.run_gh(repo_dir, &close_args)?;
    Ok(())
}

/// Executes registered production deploy command outside the resident lock.
pub fn execute_production_deploy_external(
    repo_dir: &str,
    command: &str,
    runner: &dyn ChiaCommandRunner,
) -> Result<String, String> {
    runner.run_shell(repo_dir, command)
}

/// Applies the outcome of an approved operation as a diff without overwriting concurrent state changes.
#[expect(clippy::too_many_arguments, reason = "承認実行結果の差分反映に必要")]
pub fn apply_approval_execution_diff(
    store: &mut ChiaOperationStore,
    proj: &ProjectRecord,
    pending: &ChiaApprovalItem,
    outcome: Result<(String, Option<String>, Option<String>), String>,
    now_epoch: u64,
) -> Result<ChiaApprovalItem, String> {
    let still_pending = store
        .approvals
        .iter()
        .find(|a| a.id == pending.id)
        .is_some_and(|a| a.status == ChiaApprovalStatus::Pending);

    match outcome {
        Ok((reason, detail, session_id)) => {
            if pending.operation == ChiaOperationKind::ProposeNewTask
                && !store
                    .proposals
                    .iter()
                    .any(|p| p.project_id == proj.id && p.dedup_key == pending.target_id)
            {
                store.proposals.insert(
                    0,
                    ChiaTaskProposal {
                        id: format!("chia-prop-{}-{now_epoch}", proj.id),
                        project_id: proj.id.clone(),
                        project_name: proj.name.clone(),
                        issue_number: pending.issue_number,
                        title: pending.title.clone(),
                        evidence: pending.evidence.clone(),
                        dedup_key: pending.target_id.clone(),
                        status: "proposed".to_string(),
                        session_id: session_id.clone(),
                        created_at_epoch: now_epoch,
                    },
                );
                if store.proposals.len() > MAX_PROPOSAL_ITEMS {
                    store.proposals.truncate(MAX_PROPOSAL_ITEMS);
                }
            }
            if pending.operation == ChiaOperationKind::AutoStartNewTask {
                store
                    .active_auto_starts
                    .entry(proj.id.clone())
                    .or_default()
                    .push(pending.target_id.clone());
                if let Some(prop) = store
                    .proposals
                    .iter_mut()
                    .find(|p| p.project_id == proj.id && p.dedup_key == pending.target_id)
                {
                    prop.status = "started".to_string();
                    prop.session_id = session_id;
                }
            }
            if pending.operation == ChiaOperationKind::IssueClose {
                if let (Some(pr_num), Some(issue_num)) = (pending.pr_number, pending.issue_number) {
                    store.processed_post_merge_keys.insert(
                        ChiaOperationStore::post_merge_issue_key(&proj.id, pr_num, issue_num),
                    );
                }
            }
            if pending.operation == ChiaOperationKind::ProductionDeploy {
                if let Some(pr_num) = pending.pr_number {
                    store
                        .processed_post_merge_keys
                        .insert(ChiaOperationStore::post_merge_deploy_key(&proj.id, pr_num));
                }
            }
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                pending.operation,
                &pending.target_id,
                "executed",
                &reason,
                detail.as_deref(),
            );
            if still_pending {
                mark_approval_outcome(store, &pending.id, true, &reason, now_epoch);
            }
            store
                .approvals
                .iter()
                .find(|a| a.id == pending.id)
                .cloned()
                .ok_or_else(|| "承認結果の取得に失敗しました".to_string())
        }
        Err(err) => {
            if pending.operation == ChiaOperationKind::ProductionDeploy {
                if let Some(pr_num) = pending.pr_number {
                    store
                        .processed_post_merge_keys
                        .insert(ChiaOperationStore::post_merge_deploy_key(&proj.id, pr_num));
                }
                record_failed_deploy_attention(store, proj, pending.pr_number, &err);
            }
            store.push_record(
                now_epoch,
                &proj.id,
                &proj.name,
                pending.operation,
                &pending.target_id,
                "failed",
                &err,
                None,
            );
            if still_pending {
                mark_approval_outcome(store, &pending.id, false, &err, now_epoch);
            }
            Err(err)
        }
    }
}

/// Records a failed production deploy into attention items so humans are notified without auto-retry.
pub fn record_failed_deploy_attention(
    store: &mut ChiaOperationStore,
    proj: &ProjectRecord,
    pr_number: Option<u64>,
    err: &str,
) {
    let key = format!("chia-deploy-failed:{}:{}", proj.id, pr_number.unwrap_or(0));
    store.failed_deploy_attentions.retain(|a| a.session_id != key);
    store.failed_deploy_attentions.push(ResidentAttentionItem {
        project_id: proj.id.clone(),
        project_name: proj.name.clone(),
        session_id: key,
        kind: "chia_deploy_failed".to_string(),
        epic_id: None,
        epic_name: None,
        title: match pr_number {
            Some(n) => format!("本番反映失敗 (PR #{n})"),
            None => "本番反映失敗".to_string(),
        },
        agent: "chia".to_string(),
        stop_reason: "chia_production_deploy_failed".to_string(),
        reason_label: "本番反映失敗".to_string(),
        question_summary: err.to_string(),
        last_action_text: proj.resident_agent.production_deploy_command.clone(),
        pr_number,
        pr_url: None,
        waiting_ms: 0,
        blocked_work_count: 1,
        priority_score: 95,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{ChiaOperationPermissions, ResidentAgentConfig, ResidentPermission};
    use std::cell::RefCell;

    struct MockRunner {
        gh_responses: RefCell<Vec<Result<String, String>>>,
        gh_calls: RefCell<Vec<Vec<String>>>,
        shell_calls: RefCell<Vec<String>>,
        shell_result: Result<String, String>,
    }

    impl MockRunner {
        fn new(gh_responses: Vec<Result<String, String>>, shell_result: Result<String, String>) -> Self {
            Self {
                gh_responses: RefCell::new(gh_responses),
                gh_calls: RefCell::new(Vec::new()),
                shell_calls: RefCell::new(Vec::new()),
                shell_result,
            }
        }
    }

    impl ChiaCommandRunner for MockRunner {
        fn run_gh(&self, _repo_dir: &str, args: &[String]) -> Result<String, String> {
            self.gh_calls.borrow_mut().push(args.to_vec());
            let mut queue = self.gh_responses.borrow_mut();
            if queue.is_empty() {
                Err("unexpected gh call".to_string())
            } else {
                queue.remove(0)
            }
        }

        fn run_shell(&self, _repo_dir: &str, command: &str) -> Result<String, String> {
            self.shell_calls.borrow_mut().push(command.to_string());
            self.shell_result.clone()
        }
    }

    fn make_project(
        enabled: bool,
        permission: ResidentPermission,
        op_perms: ChiaOperationPermissions,
        deploy_cmd: Option<&str>,
    ) -> ProjectRecord {
        ProjectRecord {
            id: "proj-1".to_string(),
            space_id: "work".to_string(),
            name: "Project 1".to_string(),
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
                production_deploy_command: deploy_cmd.map(ToString::to_string),
                max_concurrent_auto_starts: 1,
            },
        }
    }

    #[test]
    fn legacy_resident_config_loads_with_all_operations_denied() {
        let legacy = JsonValue::parse(
            r#"{"enabled":true,"permission":"auto_fix","autoWorktreeReclaim":true}"#,
        )
        .expect("valid json");
        let cfg = ResidentAgentConfig::from_json_value(&legacy);
        assert!(cfg.enabled);
        assert_eq!(cfg.permission, ResidentPermission::AutoFix);
        assert!(cfg.auto_worktree_reclaim);
        for kind in ChiaOperationKind::ALL {
            assert_eq!(cfg.operation_permissions.get(kind), ChiaActionPermission::Deny);
        }
        assert_eq!(cfg.production_deploy_command, None);
        assert_eq!(cfg.max_concurrent_auto_starts, 1);

        let invalid = JsonValue::parse(
            r#"{"enabled":true,"operationPermissions":{"prMerge":"invalid","issueClose":123}}"#,
        )
        .expect("valid json");
        let cfg_invalid = ResidentAgentConfig::from_json_value(&invalid);
        assert_eq!(
            cfg_invalid.operation_permissions.get(ChiaOperationKind::PrMerge),
            ChiaActionPermission::Deny
        );
        assert_eq!(
            cfg_invalid.operation_permissions.get(ChiaOperationKind::IssueClose),
            ChiaActionPermission::Deny
        );
    }

    #[test]
    fn patch_rejects_invalid_operation_permission_values() {
        let mut cfg = ResidentAgentConfig::default();
        let bad = JsonValue::parse(r#"{"operationPermissions":{"prMerge":"super_auto"}}"#)
            .expect("valid json");
        assert!(cfg.apply_patch_json(&bad).is_err());
        assert_eq!(
            cfg.operation_permissions.get(ChiaOperationKind::PrMerge),
            ChiaActionPermission::Deny
        );
    }

    #[test]
    fn pr_merge_rejects_unmet_conditions_and_auto_fix_merge_overlap() {
        let ready_pr = JsonValue::parse(
            r#"{
                "state":"OPEN",
                "headRefOid":"sha-1",
                "mergeStateStatus":"CLEAN",
                "mergeable":"MERGEABLE",
                "reviewDecision":"APPROVED",
                "statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"}]
            }"#,
        )
        .expect("json");
        assert_eq!(
            verify_pr_ready_for_merge(&ready_pr, "sha-1", Some("auto_fix")).expect("ready"),
            "sha-1"
        );
        assert!(verify_pr_ready_for_merge(&ready_pr, "sha-1", Some("auto_fix_merge")).is_err());
        assert!(verify_pr_ready_for_merge(&ready_pr, "sha-2", None).is_err());

        let ci_failed = JsonValue::parse(
            r#"{
                "state":"OPEN",
                "headRefOid":"sha-1",
                "mergeable":"MERGEABLE",
                "reviewDecision":"APPROVED",
                "statusCheckRollup":[{"status":"COMPLETED","conclusion":"FAILURE"}]
            }"#,
        )
        .expect("json");
        assert!(verify_pr_ready_for_merge(&ci_failed, "sha-1", None).is_err());

        let conflict = JsonValue::parse(
            r#"{
                "state":"OPEN",
                "headRefOid":"sha-1",
                "mergeStateStatus":"DIRTY",
                "mergeable":"CONFLICTING",
                "reviewDecision":"APPROVED"
            }"#,
        )
        .expect("json");
        assert!(verify_pr_ready_for_merge(&conflict, "sha-1", None).is_err());

        let review_pending = JsonValue::parse(
            r#"{
                "state":"OPEN",
                "headRefOid":"sha-1",
                "mergeable":"MERGEABLE",
                "reviewDecision":"REVIEW_REQUIRED"
            }"#,
        )
        .expect("json");
        assert!(verify_pr_ready_for_merge(&review_pending, "sha-1", None).is_err());
    }

    #[test]
    fn pr_merge_auto_and_paused_and_double_execution_prevention() {
        let mut perms = ChiaOperationPermissions::default();
        perms.set(ChiaOperationKind::PrMerge, ChiaActionPermission::Auto);
        let proj = make_project(true, ResidentPermission::AutoFix, perms, None);
        let mut store = ChiaOperationStore::default();
        let pr_view_ok = r#"{"state":"OPEN","headRefOid":"1234567abcdef","mergeable":"MERGEABLE","reviewDecision":"APPROVED","statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"}]}"#;
        let merge_ok = r#"{"merged":true,"sha":"merge-sha-1"}"#;
        let runner = MockRunner::new(
            vec![Ok(pr_view_ok.to_string()), Ok(merge_ok.to_string())],
            Ok(String::new()),
        );

        // Paused blocks execution
        let paused_err = execute_pr_merge_operation(
            &mut store,
            &proj,
            "/tmp/repo",
            42,
            "1234567abcdef",
            None,
            true,
            false,
            100,
            &runner,
        );
        assert!(paused_err.is_err());
        assert_eq!(runner.gh_calls.borrow().len(), 0);

        // In-flight blocks double execution
        store.in_flight_keys.insert("proj-1:pr_merge:42".to_string());
        let dup_err = execute_pr_merge_operation(
            &mut store,
            &proj,
            "/tmp/repo",
            42,
            "1234567abcdef",
            None,
            false,
            false,
            101,
            &runner,
        );
        assert!(dup_err.is_err());
        store.in_flight_keys.clear();

        // Normal auto execution succeeds via shared merge path
        let ok = execute_pr_merge_operation(
            &mut store,
            &proj,
            "/tmp/repo",
            42,
            "1234567abcdef",
            None,
            false,
            false,
            102,
            &runner,
        )
        .expect("merge succeeds");
        assert_eq!(ok.merge_commit_sha.as_deref(), Some("merge-sha-1"));
        assert_eq!(store.records[0].outcome, "executed");
    }

    #[test]
    fn issue_close_requires_merged_pr_and_production_deploy_uses_registered_command_only() {
        let mut perms = ChiaOperationPermissions::default();
        perms.set(ChiaOperationKind::IssueClose, ChiaActionPermission::Auto);
        perms.set(ChiaOperationKind::ProductionDeploy, ChiaActionPermission::Auto);
        let proj_no_cmd = make_project(true, ResidentPermission::Observe, perms.clone(), None);
        let mut store = ChiaOperationStore::default();
        let runner_open_pr = MockRunner::new(
            vec![
                Ok(r#"{"state":"OPEN","closingIssuesReferences":[{"number":10}]}"#.to_string()),
                Ok(r#"{"state":"OPEN","number":10}"#.to_string()),
            ],
            Ok("ok".to_string()),
        );
        assert!(execute_issue_close_operation(
            &mut store,
            &proj_no_cmd,
            "/tmp/repo",
            5,
            10,
            false,
            false,
            false,
            200,
            &runner_open_pr,
        )
        .is_err());
        // Missing deploy command is rejected
        assert!(execute_production_deploy_operation(
            &mut store,
            &proj_no_cmd,
            "/tmp/repo",
            false,
            false,
            201,
            &runner_open_pr,
        )
        .is_err());
        assert!(runner_open_pr.shell_calls.borrow().is_empty());

        let proj_with_cmd = make_project(
            true,
            ResidentPermission::Observe,
            perms,
            Some("bun run deploy:prod"),
        );
        let runner_ok = MockRunner::new(
            vec![
                Ok(r#"{"state":"MERGED","closingIssuesReferences":[{"number":10}]}"#.to_string()),
                Ok(r#"{"state":"OPEN","number":10}"#.to_string()),
                Ok(String::new()),
            ],
            Ok("deployed".to_string()),
        );
        execute_issue_close_operation(
            &mut store,
            &proj_with_cmd,
            "/tmp/repo",
            5,
            10,
            false,
            false,
            false,
            202,
            &runner_ok,
        )
        .expect("issue closed");
        let out = execute_production_deploy_operation(
            &mut store,
            &proj_with_cmd,
            "/tmp/repo",
            false,
            false,
            203,
            &runner_ok,
        )
        .expect("deploy executed");
        assert_eq!(out, "deployed");
        assert_eq!(
            runner_ok.shell_calls.borrow().as_slice(),
            &["bun run deploy:prod".to_string()]
        );
    }

    #[test]
    fn ask_approval_invalidates_when_target_changes_and_persists_rejection() {
        let mut perms = ChiaOperationPermissions::default();
        perms.set(ChiaOperationKind::PrMerge, ChiaActionPermission::Ask);
        let proj = make_project(true, ResidentPermission::Observe, perms, None);
        let mut store = ChiaOperationStore::default();

        let id = store
            .enqueue_or_refresh_approval(
                ChiaApprovalItem {
                    id: "appr-1".to_string(),
                    project_id: "proj-1".to_string(),
                    project_name: "Project 1".to_string(),
                    operation: ChiaOperationKind::PrMerge,
                    target_id: "pr:7".to_string(),
                    title: "PR #7".to_string(),
                    summary: "merge".to_string(),
                    evidence: "PR #7".to_string(),
                    snapshot_fingerprint: "pr_merge:7:sha-old".to_string(),
                    pr_number: Some(7),
                    issue_number: None,
                    session_id: None,
                    deploy_command: None,
                    status: ChiaApprovalStatus::Pending,
                    created_at_epoch: 100,
                    resolved_at_epoch: None,
                    resolution_reason: None,
                },
                100,
            )
            .expect("enqueued");

        // Target head SHA changed before user approved
        let runner_changed = MockRunner::new(
            vec![Ok(r#"{"state":"OPEN","headRefOid":"sha-new"}"#.to_string())],
            Ok(String::new()),
        );
        let err = approve_and_execute_operation(&mut store, &proj, &id, false, 110, &runner_changed);
        assert!(err.is_err());
        assert_eq!(store.approvals[0].status, ChiaApprovalStatus::Invalidated);
        assert_eq!(store.records[0].outcome, "invalidated");

        // Rejection prevents re-enqueueing same snapshot and persists reason
        let id2 = store
            .enqueue_or_refresh_approval(
                ChiaApprovalItem {
                    id: "appr-2".to_string(),
                    project_id: "proj-1".to_string(),
                    project_name: "Project 1".to_string(),
                    operation: ChiaOperationKind::PrMerge,
                    target_id: "pr:7".to_string(),
                    title: "PR #7".to_string(),
                    summary: "merge".to_string(),
                    evidence: "PR #7".to_string(),
                    snapshot_fingerprint: "pr_merge:7:sha-new".to_string(),
                    pr_number: Some(7),
                    issue_number: None,
                    session_id: None,
                    deploy_command: None,
                    status: ChiaApprovalStatus::Pending,
                    created_at_epoch: 120,
                    resolved_at_epoch: None,
                    resolution_reason: None,
                },
                120,
            )
            .expect("enqueued 2");
        store
            .reject_approval(&id2, "今はマージしない", 125)
            .expect("rejected");
        assert_eq!(store.records[0].outcome, "rejected");
        assert_eq!(store.records[0].reason, "今はマージしない");
    }

    #[test]
    fn new_task_auto_start_enforces_concurrency_cap_and_dedup() {
        let mut perms = ChiaOperationPermissions::default();
        perms.set(ChiaOperationKind::ProposeNewTask, ChiaActionPermission::Auto);
        perms.set(ChiaOperationKind::AutoStartNewTask, ChiaActionPermission::Auto);
        let proj = make_project(true, ResidentPermission::Observe, perms, None);
        let mut store = ChiaOperationStore::default();
        let existing = HashSet::new();

        let s1 = handle_new_task_candidate(
            &mut store,
            &proj,
            Some(101),
            "Fix bug A",
            "open issue #101",
            &existing,
            false,
            300,
            |_, _, _| Ok("sess-101".to_string()),
        )
        .expect("start 1");
        assert_eq!(s1.as_deref(), Some("sess-101"));
        assert_eq!(store.proposals.len(), 1);

        // Same issue is deduplicated
        let dup = handle_new_task_candidate(
            &mut store,
            &proj,
            Some(101),
            "Fix bug A",
            "open issue #101",
            &existing,
            false,
            301,
            |_, _, _| Ok("sess-101-dup".to_string()),
        )
        .expect("dedup ok");
        assert_eq!(dup, None);

        // Different issue hits max_concurrent_auto_starts = 1
        let cap_err = handle_new_task_candidate(
            &mut store,
            &proj,
            Some(102),
            "Fix bug B",
            "open issue #102",
            &existing,
            false,
            302,
            |_, _, _| Ok("sess-102".to_string()),
        );
        assert!(cap_err.is_err());
    }

    #[test]
    fn derived_bots_and_self_growth_cannot_exceed_or_modify_permissions() {
        let mut perms = ChiaOperationPermissions::default();
        perms.set(ChiaOperationKind::PrMerge, ChiaActionPermission::Ask);
        let proj = make_project(true, ResidentPermission::Observe, perms, None);
        assert_eq!(
            effective_bot_operation_permission(
                &proj,
                ChiaOperationKind::PrMerge,
                ChiaActionPermission::Auto
            ),
            ChiaActionPermission::Ask
        );
        assert_eq!(
            effective_bot_operation_permission(
                &proj,
                ChiaOperationKind::ProductionDeploy,
                ChiaActionPermission::Auto
            ),
            ChiaActionPermission::Deny
        );

        let before = proj.resident_agent.clone();
        let mut growth = crate::chia_growth::ChiaGrowthStore::default();
        growth.record_completion_sample("sample-1", 120);
        growth.record_outcome_observation("obs-1", true, false);
        assert_eq!(proj.resident_agent, before);
    }
}

