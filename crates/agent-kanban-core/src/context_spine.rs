use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::harness2::{HarnessComponentKind, HarnessProfile};
use crate::json::JsonValue;
use crate::models::{AgentKind, HarnessMode};
use crate::truncate_utf8_bytes;

/// Maximum UTF-8 byte length for any delta/first-turn context capsule.
pub const MAX_CONTEXT_CAPSULE_BYTES: usize = 2400;

/// Maximum number of recent `TurnDigest` entries kept uncompacted in `SessionContextLedger`.
const MAX_RECENT_DIGESTS: usize = 8;

/// Maximum UTF-8 byte budget for `rolling_checkpoint` so compaction remains bounded.
const MAX_ROLLING_CHECKPOINT_BYTES: usize = 900;

/// A single structured entry on an Epic's shared board (`slot`: `"intent" | "contract" | "decision"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicBoardEntryRecord {
    pub slot: String,
    pub key: String,
    pub summary: String,
    pub scope: String,
    pub updated_by: String,
    pub rev: u64,
}

impl EpicBoardEntryRecord {
    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("slot".to_string(), JsonValue::Str(self.slot.clone()));
        map.insert("key".to_string(), JsonValue::Str(self.key.clone()));
        map.insert("summary".to_string(), JsonValue::Str(self.summary.clone()));
        map.insert("scope".to_string(), JsonValue::Str(self.scope.clone()));
        map.insert(
            "updated_by".to_string(),
            JsonValue::Str(self.updated_by.clone()),
        );
        map.insert("rev".to_string(), JsonValue::Number(self.rev as f64));
        JsonValue::Object(map)
    }

    pub fn from_json_value(val: &JsonValue) -> Result<Self, String> {
        let slot = val
            .get("slot")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing EpicBoardEntryRecord.slot".to_string())?
            .to_string();
        let key = val
            .get("key")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing EpicBoardEntryRecord.key".to_string())?
            .to_string();
        let summary = val
            .get("summary")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let scope = val
            .get("scope")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let updated_by = val
            .get("updated_by")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let rev = val.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
        Ok(Self {
            slot,
            key,
            summary,
            scope,
            updated_by,
            rev,
        })
    }
}

/// Shared Epic-level context board supporting $O(\text{keys})$ in-place upserts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicSharedBoardRecord {
    pub epic_id: String,
    pub rev: u64,
    pub intent: String,
    pub epic_branch: String,
    pub entries: Vec<EpicBoardEntryRecord>,
}

impl EpicSharedBoardRecord {
    pub fn new(
        epic_id: impl Into<String>,
        intent: impl Into<String>,
        epic_branch: impl Into<String>,
    ) -> Self {
        Self {
            epic_id: epic_id.into(),
            rev: 0,
            intent: intent.into(),
            epic_branch: epic_branch.into(),
            entries: Vec::new(),
        }
    }

    /// Normalizes a slot name to `"intent" | "contract" | "decision"`.
    pub fn normalize_slot(slot: &str) -> &'static str {
        match slot.trim().to_ascii_lowercase().as_str() {
            "intent" => "intent",
            "contract" => "contract",
            _ => "decision",
        }
    }

    /// Upserts an entry by `(slot, key.to_lowercase())` in place, incrementing `rev` ($O(\text{keys})$).
    pub fn upsert(
        &mut self,
        slot: &str,
        key: &str,
        summary: &str,
        scope: &str,
        updated_by: &str,
    ) -> u64 {
        let norm_slot = Self::normalize_slot(slot);
        let key_trimmed = key.trim();
        let key_lower = key_trimmed.to_lowercase();
        self.rev = self.rev.saturating_add(1);
        let next_rev = self.rev;

        if norm_slot == "intent" && key_lower == "intent" {
            self.intent = summary.to_string();
        }

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.slot == norm_slot && e.key.to_lowercase() == key_lower)
        {
            existing.key = key_trimmed.to_string();
            existing.summary = summary.to_string();
            existing.scope = scope.to_string();
            existing.updated_by = updated_by.to_string();
            existing.rev = next_rev;
        } else {
            self.entries.push(EpicBoardEntryRecord {
                slot: norm_slot.to_string(),
                key: key_trimmed.to_string(),
                summary: summary.to_string(),
                scope: scope.to_string(),
                updated_by: updated_by.to_string(),
                rev: next_rev,
            });
        }
        next_rev
    }

    /// Returns entries modified strictly after `since_rev`.
    pub fn unseen_entries_since(&self, since_rev: u64) -> Vec<&EpicBoardEntryRecord> {
        self.entries.iter().filter(|e| e.rev > since_rev).collect()
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("epic_id".to_string(), JsonValue::Str(self.epic_id.clone()));
        map.insert("rev".to_string(), JsonValue::Number(self.rev as f64));
        map.insert("intent".to_string(), JsonValue::Str(self.intent.clone()));
        map.insert(
            "epic_branch".to_string(),
            JsonValue::Str(self.epic_branch.clone()),
        );
        map.insert(
            "entries".to_string(),
            JsonValue::Array(self.entries.iter().map(|e| e.to_json_value()).collect()),
        );
        JsonValue::Object(map)
    }

    pub fn to_json_string(&self) -> String {
        self.to_json_value().to_json_string()
    }

    pub fn from_json_value(val: &JsonValue) -> Result<Self, String> {
        let epic_id = val
            .get("epic_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing EpicSharedBoardRecord.epic_id".to_string())?
            .to_string();
        let rev = val.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
        let intent = val
            .get("intent")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let epic_branch = val
            .get("epic_branch")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let entries = val
            .get("entries")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| EpicBoardEntryRecord::from_json_value(item).ok())
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            epic_id,
            rev,
            intent,
            epic_branch,
            entries,
        })
    }

    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let val = JsonValue::parse(raw)?;
        Self::from_json_value(&val)
    }
}

/// Compact per-turn digest stored in `SessionContextLedger`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnDigest {
    pub seq: u64,
    pub actor_agent: String,
    pub actor_model: String,
    pub kind: String,
    pub intent: String,
    pub outcome: String,
    pub touched_files: Vec<String>,
    pub open_state: String,
}

impl TurnDigest {
    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("seq".to_string(), JsonValue::Number(self.seq as f64));
        map.insert(
            "actor_agent".to_string(),
            JsonValue::Str(self.actor_agent.clone()),
        );
        map.insert(
            "actor_model".to_string(),
            JsonValue::Str(self.actor_model.clone()),
        );
        map.insert("kind".to_string(), JsonValue::Str(self.kind.clone()));
        map.insert("intent".to_string(), JsonValue::Str(self.intent.clone()));
        map.insert("outcome".to_string(), JsonValue::Str(self.outcome.clone()));
        map.insert(
            "touched_files".to_string(),
            JsonValue::Array(
                self.touched_files
                    .iter()
                    .map(|f| JsonValue::Str(f.clone()))
                    .collect(),
            ),
        );
        map.insert(
            "open_state".to_string(),
            JsonValue::Str(self.open_state.clone()),
        );
        JsonValue::Object(map)
    }

    pub fn from_json_value(val: &JsonValue) -> Result<Self, String> {
        let seq = val
            .get("seq")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "missing TurnDigest.seq".to_string())?;
        let actor_agent = val
            .get("actor_agent")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let actor_model = val
            .get("actor_model")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let kind = val
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let intent = val
            .get("intent")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let outcome = val
            .get("outcome")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let touched_files = val
            .get("touched_files")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let open_state = val
            .get("open_state")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        Ok(Self {
            seq,
            actor_agent,
            actor_model,
            kind,
            intent,
            outcome,
            touched_files,
            open_state,
        })
    }
}

/// Per-session bounded context ledger tracking monotonic turn sequence, compacted checkpoint,
/// recent turn digests, and per-provider sync watermarks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionContextLedger {
    pub seq: u64,
    pub rolling_checkpoint: String,
    pub digests: Vec<TurnDigest>,
    pub provider_watermarks: BTreeMap<String, u64>,
    pub synced_epic_revs: BTreeMap<String, u64>,
}

impl SessionContextLedger {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a new turn digest, advancing `seq` and compacting older digests when > 8.
    pub fn append_digest(
        &mut self,
        actor_agent: &str,
        actor_model: &str,
        kind: &str,
        intent: &str,
        outcome: &str,
        touched_files: Vec<String>,
        open_state: &str,
    ) -> u64 {
        self.seq = self.seq.saturating_add(1);
        let next_seq = self.seq;
        self.digests.push(TurnDigest {
            seq: next_seq,
            actor_agent: actor_agent.to_string(),
            actor_model: actor_model.to_string(),
            kind: kind.to_string(),
            intent: intent.to_string(),
            outcome: outcome.to_string(),
            touched_files,
            open_state: open_state.to_string(),
        });
        if self.digests.len() > MAX_RECENT_DIGESTS {
            let overflow = self.digests.len() - MAX_RECENT_DIGESTS;
            let drained: Vec<TurnDigest> = self.digests.drain(..overflow).collect();
            self.fold_into_rolling_checkpoint(&drained);
        }
        next_seq
    }

    fn fold_into_rolling_checkpoint(&mut self, drained: &[TurnDigest]) {
        for d in drained {
            let line = format!(
                "#{} [{}] {} -> {}",
                d.seq,
                d.actor_agent,
                compact_one_line(&d.intent, 64),
                compact_one_line(&d.outcome, 80)
            );
            if !self.rolling_checkpoint.is_empty() {
                self.rolling_checkpoint.push('\n');
            }
            self.rolling_checkpoint.push_str(&line);
        }
        if self.rolling_checkpoint.len() > MAX_ROLLING_CHECKPOINT_BYTES {
            let mut lines: Vec<&str> = self.rolling_checkpoint.lines().collect();
            while lines.len() > 1
                && lines.join("\n").len() > MAX_ROLLING_CHECKPOINT_BYTES
            {
                lines.remove(0);
            }
            let joined = lines.join("\n");
            self.rolling_checkpoint =
                tail_utf8_bytes(&joined, MAX_ROLLING_CHECKPOINT_BYTES).to_string();
        }
    }

    /// Records that `provider_key` has observed up to `seen_seq` and `seen_epic_rev`.
    pub fn record_provider_sync(
        &mut self,
        provider_key: &str,
        seen_seq: u64,
        seen_epic_rev: u64,
    ) {
        let prev_wm = self
            .provider_watermarks
            .get(provider_key)
            .copied()
            .unwrap_or(0);
        self.provider_watermarks
            .insert(provider_key.to_string(), prev_wm.max(seen_seq));
        let prev_rev = self
            .synced_epic_revs
            .get(provider_key)
            .copied()
            .unwrap_or(0);
        self.synced_epic_revs
            .insert(provider_key.to_string(), prev_rev.max(seen_epic_rev));
    }

    /// Returns digests not yet observed by `provider_key`.
    pub fn unseen_digests_for(&self, provider_key: &str) -> Vec<&TurnDigest> {
        let wm = self
            .provider_watermarks
            .get(provider_key)
            .copied()
            .unwrap_or(0);
        self.digests.iter().filter(|d| d.seq > wm).collect()
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("seq".to_string(), JsonValue::Number(self.seq as f64));
        map.insert(
            "rolling_checkpoint".to_string(),
            JsonValue::Str(self.rolling_checkpoint.clone()),
        );
        map.insert(
            "digests".to_string(),
            JsonValue::Array(self.digests.iter().map(|d| d.to_json_value()).collect()),
        );
        let wm_map: BTreeMap<String, JsonValue> = self
            .provider_watermarks
            .iter()
            .map(|(k, v)| (k.clone(), JsonValue::Number(*v as f64)))
            .collect();
        map.insert(
            "provider_watermarks".to_string(),
            JsonValue::Object(wm_map),
        );
        let rev_map: BTreeMap<String, JsonValue> = self
            .synced_epic_revs
            .iter()
            .map(|(k, v)| (k.clone(), JsonValue::Number(*v as f64)))
            .collect();
        map.insert("synced_epic_revs".to_string(), JsonValue::Object(rev_map));
        JsonValue::Object(map)
    }

    pub fn to_json_string(&self) -> String {
        self.to_json_value().to_json_string()
    }

    pub fn from_json_value(val: &JsonValue) -> Result<Self, String> {
        let seq = val.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        let rolling_checkpoint = val
            .get("rolling_checkpoint")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let digests = val
            .get("digests")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| TurnDigest::from_json_value(item).ok())
                    .collect()
            })
            .unwrap_or_default();
        let provider_watermarks = parse_u64_map(val.get("provider_watermarks"));
        let synced_epic_revs = parse_u64_map(val.get("synced_epic_revs"));
        Ok(Self {
            seq,
            rolling_checkpoint,
            digests,
            provider_watermarks,
            synced_epic_revs,
        })
    }

    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let val = JsonValue::parse(raw)?;
        Self::from_json_value(&val)
    }
}

fn parse_u64_map(val: Option<&JsonValue>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    if let Some(obj) = val.and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(n) = v.as_u64() {
                out.insert(k.clone(), n);
            }
        }
    }
    out
}

fn compact_one_line(s: &str, max_bytes: usize) -> String {
    let single = s.replace(['\r', '\n'], " ");
    let trimmed = single.trim();
    truncate_utf8_bytes(trimmed, max_bytes).to_string()
}

fn tail_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

fn cap_with_footer(body: &str, footer: &str, max_bytes: usize) -> String {
    if body.is_empty() {
        return truncate_utf8_bytes(footer, max_bytes).to_string();
    }
    if body.len() + 1 + footer.len() <= max_bytes {
        return format!("{}\n{}", body, footer);
    }
    let avail = max_bytes.saturating_sub(footer.len() + 1);
    if avail == 0 {
        return truncate_utf8_bytes(footer, max_bytes).to_string();
    }
    let truncated_body = truncate_utf8_bytes(body, avail).trim_end();
    if truncated_body.is_empty() {
        truncate_utf8_bytes(footer, max_bytes).to_string()
    } else {
        format!("{}\n{}", truncated_body, footer)
    }
}

/// Builds a token-safe delta or first-turn context capsule, strictly capped at 2400 UTF-8 bytes.
///
/// Returns `(capsule, target_seq, target_epic_rev)`:
/// - On `native_resume == true` with 0 unseen Epic rev and 0 unseen TurnDigest seq, returns `("", seq, epic_rev)` (0 bytes).
/// - On `A -> B -> A` native resume with unseen turns/epic entries, emits ONLY unseen Epic entries + unseen TurnDigests
///   + `[外部変更ファイル通知: <files> — 再編集前に最新内容を確認してください]`.
/// - On new provider first turn (`native_resume == false`), emits compact Epic snapshot + checkpoint + recent digests
///   + dirty files + `[詳細参照: 過去ターンの生ログが必要な場合のみ MCP chiasma_read_turn_context を使用]`.
#[expect(
    clippy::cognitive_complexity,
    reason = "レガシー関数：段階的リファクタリング対象"
)]
pub fn build_token_safe_delta_capsule(
    ledger: &SessionContextLedger,
    epic_board: Option<&EpicSharedBoardRecord>,
    provider_key: &str,
    native_resume: bool,
    dirty_files: &[String],
) -> (String, u64, u64) {
    let target_seq = ledger.seq;
    let target_epic_rev = epic_board.map(|b| b.rev).unwrap_or(0);
    let last_seq = ledger
        .provider_watermarks
        .get(provider_key)
        .copied()
        .unwrap_or(0);
    let last_epic_rev = ledger
        .synced_epic_revs
        .get(provider_key)
        .copied()
        .unwrap_or(0);

    if native_resume {
        let unseen_digests: Vec<&TurnDigest> = ledger
            .digests
            .iter()
            .filter(|d| d.seq > last_seq)
            .collect();
        let unseen_epic_entries: Vec<&EpicBoardEntryRecord> = epic_board
            .map(|b| b.unseen_entries_since(last_epic_rev))
            .unwrap_or_default();

        if unseen_digests.is_empty() && unseen_epic_entries.is_empty() {
            return (String::new(), target_seq, target_epic_rev);
        }

        let mut sections = Vec::new();
        if !unseen_epic_entries.is_empty() {
            if let Some(board) = epic_board {
                let mut lines = vec![format!(
                    "[Epic Delta: {} rev {} -> {}]",
                    board.epic_id, last_epic_rev, board.rev
                )];
                for e in &unseen_epic_entries {
                    lines.push(format!(
                        "- [{}/{}] {} (scope:{}, by:{})",
                        e.slot,
                        e.key,
                        compact_one_line(&e.summary, 140),
                        e.scope,
                        e.updated_by
                    ));
                }
                sections.push(lines.join("\n"));
            }
        }

        let mut ext_files_set = BTreeSet::new();
        if last_seq > 0
            && !ledger.rolling_checkpoint.trim().is_empty()
            && ledger
                .digests
                .first()
                .is_some_and(|first| last_seq + 1 < first.seq)
        {
            sections.push(format!(
                "[過去要約: {}]",
                compact_one_line(ledger.rolling_checkpoint.trim(), 240)
            ));
        }

        if !unseen_digests.is_empty() {
            let mut lines = vec![format!(
                "[Turn Delta: seq {} -> {}]",
                last_seq, target_seq
            )];
            for d in &unseen_digests {
                if d.actor_agent != provider_key {
                    for f in &d.touched_files {
                        if !f.trim().is_empty() {
                            ext_files_set.insert(f.trim().to_string());
                        }
                    }
                }
                let model_tag = if d.actor_model.is_empty() {
                    String::new()
                } else {
                    format!("/{}", d.actor_model)
                };
                lines.push(format!(
                    "- #{} [{}{} {}] {}: {} (open:{})",
                    d.seq,
                    d.actor_agent,
                    model_tag,
                    d.kind,
                    compact_one_line(&d.intent, 80),
                    compact_one_line(&d.outcome, 120),
                    compact_one_line(&d.open_state, 60)
                ));
            }
            sections.push(lines.join("\n"));
        }

        let body = sections.join("\n");
        let capsule = if !ext_files_set.is_empty() {
            let files_joined: Vec<String> = ext_files_set.into_iter().take(16).collect();
            let notice = format!(
                "[外部変更ファイル通知: {} — 再編集前に最新内容を確認してください]",
                files_joined.join(", ")
            );
            cap_with_footer(&body, &notice, MAX_CONTEXT_CAPSULE_BYTES)
        } else {
            truncate_utf8_bytes(&body, MAX_CONTEXT_CAPSULE_BYTES).to_string()
        };
        return (capsule, target_seq, target_epic_rev);
    }

    // New provider first turn: compact Epic snapshot + checkpoint + recent digests + dirty files + MCP pointer
    let mut sections = Vec::new();
    if let Some(board) = epic_board {
        let mut lines = vec![format!(
            "[Epic Snapshot: {} branch={} rev={}] {}",
            board.epic_id,
            board.epic_branch,
            board.rev,
            compact_one_line(&board.intent, 140)
        )];
        let mut sorted_entries: Vec<&EpicBoardEntryRecord> = board.entries.iter().collect();
        sorted_entries.sort_by_key(|e| std::cmp::Reverse(e.rev));
        for e in sorted_entries.into_iter().take(8) {
            lines.push(format!(
                "- [{}/{}] {}",
                e.slot,
                e.key,
                compact_one_line(&e.summary, 120)
            ));
        }
        sections.push(lines.join("\n"));
    }

    if !ledger.rolling_checkpoint.trim().is_empty() {
        sections.push(format!(
            "[Checkpoint]\n{}",
            truncate_utf8_bytes(ledger.rolling_checkpoint.trim(), 500)
        ));
    }

    if !ledger.digests.is_empty() {
        let mut lines = vec![format!("[Recent Turns (latest {})]", ledger.digests.len())];
        for d in &ledger.digests {
            let files = if d.touched_files.is_empty() {
                String::new()
            } else {
                format!(" files=[{}]", d.touched_files.join(","))
            };
            lines.push(format!(
                "- #{} [{} {}] {} -> {}{}",
                d.seq,
                d.actor_agent,
                d.kind,
                compact_one_line(&d.intent, 70),
                compact_one_line(&d.outcome, 100),
                files
            ));
        }
        sections.push(lines.join("\n"));
    }

    if !dirty_files.is_empty() {
        let listed: Vec<&str> = dirty_files.iter().take(16).map(|s| s.as_str()).collect();
        sections.push(format!("[Dirty Files] {}", listed.join(", ")));
    }

    let body = sections.join("\n");
    let footer = "[詳細参照: 過去ターンの生ログが必要な場合のみ MCP chiasma_read_turn_context を使用]";
    let capsule = cap_with_footer(&body, footer, MAX_CONTEXT_CAPSULE_BYTES);
    (capsule, target_seq, target_epic_rev)
}

/// Static, cache-safe Project context (L2) shared across all Epics, sessions, and providers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectPromptContext {
    pub project_name: String,
    pub instructions: String,
    pub linked_repos: Vec<String>,
    /// `(key, title)` static index only — full body retrieved on demand via `chiasma_project_read`
    pub knowledge_index: Vec<(String, String)>,
}

/// Cross-compiles a 100% cache-safe system prompt appendix for the target CLI agent.
pub struct HarnessCrossCompiler;

pub const A2UI_PROTOCOL_GUIDANCE: &str = "[Chiasma A2UI Protocol] Use A2UI only when interactive controls or structured UI are needed (choices, forms, status cards); write regular explanations in Markdown. Emit an ```a2ui fenced block (JSONL surfaceUpdate/dataModelUpdate/beginRendering OR single JSON {\"surfaceId\",\"root\",\"dataModel\",\"components\"}) or call `chiasma_emit_a2ui`. Components: Column, Row, Card, Text, Badge, KeyValue, ProgressBar, Divider, Tabs, List, TextField, CheckBox, ChoicePicker, Slider, Button(action:{name,context}). User clicks send back `userAction` JSON.";

pub const RESPONSE_FORMAT_GUIDANCE: &str = "[Chiasma Response Format] \
Write every reply, including headings, summaries and progress notes, in the language the user writes in (a short reply such as \"ok\" does not change it), even when tool output, code or logs are in another language. \
Format responses in GitHub-flavored Markdown. \
In Japanese, keep each paragraph to 2-3 sentences and insert a blank line when the topic shifts. \
Use bullet or numbered lists for 3+ items or steps, and Markdown tables for comparisons. \
Use **bold** sparingly for key conclusions or warnings only. \
Write file references as `path:line`, commands and identifiers in inline code, and URLs as `[label](https://...)` links. \
Use `##` or `###` headings to organize long replies, but omit headings and tables for brief 1-2 sentence answers.";

pub const CHIASMA_AGENT_PLAYBOOK: &str = "[Chiasma Agent Playbook] \
1) Orientation & Live Diagnostics: Call `chiasma_context_brief` (IDs auto-resolve from env) for session/epic/verification context, `chiasma_worktree_status` for branch/file-diff state, `chiasma_read_terminal_output` for PTY build/server logs, and `chiasma_read_browser_console` for in-app browser errors. \
2) Delegation: For multi-step or parallelizable work, use `chiasma_plan_tasks` (`auto_execute:true` hands execution to Orchestrator) or `kanban_spawn_subagent` (isolated Git Worktree); handle simple Q&A or single-file edits directly. \
3) Epic Sync (L3): Share cross-session specs/decisions via `chiasma_epic_read` / `chiasma_epic_upsert` (`intent`|`contract`|`decision`). Always re-read files listed in `[外部変更ファイル通知]` before editing. \
4) Verify & Reflect: Run `harness_verify_worktree` (`scope:\"fast\"` during edits, `scope:\"full\"` before handoff) and save reusable repo pitfalls via `harness_record_lesson`.";

impl HarnessCrossCompiler {
    /// Builds a static, prompt-cache-safe Project L2 appendix (zero timestamps or volatile counters).
    pub fn build_project_l2_appendix(project: &ProjectPromptContext) -> String {
        let instructions = project.instructions.trim();
        let has_multi_repo = project.linked_repos.len() > 1;
        let has_knowledge = !project.knowledge_index.is_empty();
        if instructions.is_empty() && !has_knowledge && !has_multi_repo {
            return String::new();
        }
        let proj_name = if project.project_name.trim().is_empty() {
            "Project"
        } else {
            project.project_name.trim()
        };
        let mut lines = vec![format!("[Chiasma Project Context] project={}", proj_name)];
        if has_multi_repo {
            let repos_joined = project
                .linked_repos
                .iter()
                .take(8)
                .map(|r| r.trim())
                .filter(|r| !r.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            if !repos_joined.is_empty() {
                lines.push(format!("Linked repos: {}", repos_joined));
            }
        }
        if !instructions.is_empty() {
            let bounded = truncate_utf8_bytes(instructions, 900);
            lines.push(format!("Project instructions:\n{}", bounded));
        }
        if has_knowledge {
            lines.push("Project knowledge index:".to_string());
            for (k, title) in project.knowledge_index.iter().take(8) {
                let k_trim = k.trim();
                let t_trim = title.trim();
                if !k_trim.is_empty() {
                    lines.push(format!(
                        "- [{}] {}",
                        k_trim,
                        if t_trim.is_empty() { k_trim } else { t_trim }
                    ));
                }
            }
            lines.push("Use MCP chiasma_project_read for full project knowledge.".to_string());
        }
        lines.join("\n")
    }

    /// Builds a deterministic, cache-safe system prompt appendix with:
    /// - NO timestamps, NO dynamic diff counts, NO volatile counters
    /// - Never duplicating files `target_agent` loads natively
    /// - A 1-line bridge directive if e.g. `CLAUDE.md` exists without `AGENTS.md` for Codex/Antigravity (or vice versa)
    pub fn build_provider_system_append(
        repo_root: &Path,
        target_agent: &AgentKind,
        harness_mode: HarnessMode,
        profile: &HarnessProfile,
        session_id: &str,
        branch: &str,
        wt_path: &str,
    ) -> String {
        Self::build_provider_system_append_with_project(
            repo_root,
            target_agent,
            harness_mode,
            profile,
            session_id,
            branch,
            wt_path,
            None,
        )
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "レガシー関数：段階的リファクタリング対象"
    )]
    pub fn build_provider_system_append_with_project(
        repo_root: &Path,
        target_agent: &AgentKind,
        harness_mode: HarnessMode,
        profile: &HarnessProfile,
        _session_id: &str,
        _branch: &str,
        wt_path: &str,
        project: Option<&ProjectPromptContext>,
    ) -> String {
        let mut lines = vec![
            format!(
                "[Chiasma Session Context] repo={} mode={}",
                profile.repo_name,
                harness_mode.as_slug(),
            ),
            CHIASMA_AGENT_PLAYBOOK.to_string(),
            A2UI_PROTOCOL_GUIDANCE.to_string(),
            RESPONSE_FORMAT_GUIDANCE.to_string(),
        ];

        let check_root = {
            let wt = Path::new(wt_path);
            if !wt_path.trim().is_empty() && wt.exists() {
                wt
            } else {
                repo_root
            }
        };

        let has_claude = check_root.join("CLAUDE.md").is_file()
            || check_root.join(".claude/CLAUDE.md").is_file();
        let has_agents = check_root.join("AGENTS.md").is_file();
        let has_gemini = check_root.join("GEMINI.md").is_file()
            || check_root.join(".gemini/GEMINI.md").is_file();

        match target_agent {
            AgentKind::Codex => {
                // Codex loads AGENTS.md natively; bridge to CLAUDE.md only if AGENTS.md is absent.
                if !has_agents && has_claude {
                    let target = if check_root.join("CLAUDE.md").is_file() {
                        "CLAUDE.md"
                    } else {
                        ".claude/CLAUDE.md"
                    };
                    lines.push(format!(
                        "Instruction bridge: AGENTS.md is absent; read `{}` for repo conventions.",
                        target
                    ));
                }
            }
            AgentKind::Antigravity => {
                // Antigravity loads GEMINI.md / AGENTS.md / .agents/rules/*.md natively; bridge if missing.
                if !has_agents && !has_gemini && has_claude {
                    let target = if check_root.join("CLAUDE.md").is_file() {
                        "CLAUDE.md"
                    } else {
                        ".claude/CLAUDE.md"
                    };
                    lines.push(format!(
                        "Instruction bridge: AGENTS.md/GEMINI.md absent; read `{}` for repo conventions.",
                        target
                    ));
                }
            }
            AgentKind::ClaudeCode => {
                // Claude loads CLAUDE.md natively; bridge to AGENTS.md only if CLAUDE.md is absent.
                if !has_claude && has_agents {
                    lines.push(
                        "Instruction bridge: CLAUDE.md is absent; read `AGENTS.md` for repo conventions."
                            .to_string(),
                    );
                }
            }
            AgentKind::Custom(_) => {
                if has_agents {
                    lines.push("Instruction bridge: read `AGENTS.md` for repo conventions.".to_string());
                } else if has_claude {
                    lines.push("Instruction bridge: read `CLAUDE.md` for repo conventions.".to_string());
                }
            }
        }

        if matches!(harness_mode, HarnessMode::Coexist | HarnessMode::Strict) {
            for kind in [
                HarnessComponentKind::Guardrails,
                HarnessComponentKind::Scripts,
                HarnessComponentKind::ToolGuidance,
            ] {
                if let Some(comp) = profile.get_component(&kind) {
                    let content = comp.content.replace('\n', " / ");
                    if !content.trim().is_empty() {
                        lines.push(format!("- {}: {}", kind.as_slug(), content.trim()));
                    }
                }
            }
        }

        if let Some(proj) = project {
            let appendix = Self::build_project_l2_appendix(proj);
            if !appendix.is_empty() {
                lines.push(appendix);
            }
        }

        lines.join("\n")
    }
}

/// Normalized failure classification across Codex, Claude Code, and Antigravity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassifiedFailure {
    QuotaExhausted {
        resets_at_epoch: Option<u64>,
        model_scoped: bool,
    },
    RateLimited {
        resets_at_epoch: Option<u64>,
    },
    Overloaded,
    AuthRequired,
    ModelUnavailable,
    Other,
}

pub struct RateLimitClassifier;

fn has_http_status_code(lower: &str, code: &str) -> bool {
    let prefixes = [
        format!("http {}", code),
        format!("http/1.1 {}", code),
        format!("http/2 {}", code),
        format!("status {}", code),
        format!("status: {}", code),
        format!("status:{}", code),
        format!("status={}", code),
        format!("status_code: {}", code),
        format!("status_code:{}", code),
        format!("status_code={}", code),
        format!("error {}", code),
        format!("error: {}", code),
        format!("\"code\":{}", code),
        format!("\"code\": {}", code),
        format!("code: {}", code),
        format!("code={}", code),
        format!("{} too many", code),
        format!("{} unauthorized", code),
        format!("{} overloaded", code),
        format!("{} service unavailable", code),
        format!("{} resource_exhausted", code),
        format!("{} rate", code),
    ];
    if prefixes.iter().any(|p| lower.contains(p.as_str())) {
        return true;
    }
    let line_prefix = format!("{} ", code);
    lower
        .lines()
        .any(|line| line.trim_start().starts_with(&line_prefix) || line.trim() == code)
}

impl RateLimitClassifier {
    /// Classifies provider CLI/API errors and stderr into `ClassifiedFailure`.
    pub fn classify_failure(error: &str, stderr: &str, now_epoch: u64) -> ClassifiedFailure {
        let combined = if stderr.trim().is_empty() {
            error.to_string()
        } else if error.trim().is_empty() {
            stderr.to_string()
        } else {
            format!("{}\n{}", error, stderr)
        };
        let lower = combined.to_ascii_lowercase();

        // 1. Quota exhausted (Claude `usage limit reached|<epoch>`, OpenAI/Codex `insufficient_quota`, Antigravity `RESOURCE_EXHAUSTED` / `quota exceeded`)
        let is_quota = lower.contains("usage limit reached")
            || lower.contains("usage_limit_reached")
            || lower.contains("resource_exhausted")
            || lower.contains("quota exceeded")
            || lower.contains("insufficient_quota")
            || lower.contains("exceeded your current quota")
            || lower.contains("out of quota")
            || lower.contains("billing_hard_limit");
        if is_quota {
            let resets_at_epoch = extract_reset_epoch(&combined, &lower, now_epoch);
            let model_scoped = lower.contains("per-model")
                || lower.contains("this model")
                || lower.contains("model quota")
                || lower.contains("opus")
                || lower.contains("sonnet")
                || lower.contains("fable")
                || lower.contains("haiku")
                || lower.contains("gpt-")
                || lower.contains("gemini");
            return ClassifiedFailure::QuotaExhausted {
                resets_at_epoch,
                model_scoped,
            };
        }

        // 2. Rate limited (429 / retry-after / too many requests)
        let is_rate_limited = has_http_status_code(&lower, "429")
            || lower.contains("rate_limit")
            || lower.contains("rate limit")
            || lower.contains("too many requests")
            || lower.contains("retry-after")
            || lower.contains("retry after")
            || lower.contains("throttl");
        if is_rate_limited {
            let resets_at_epoch = extract_reset_epoch(&combined, &lower, now_epoch);
            return ClassifiedFailure::RateLimited { resets_at_epoch };
        }

        // 3. Overloaded (Anthropic 529 / overloaded_error / 503)
        let is_overloaded = has_http_status_code(&lower, "529")
            || lower.contains("overloaded_error")
            || lower.contains("overloaded")
            || lower.contains("server is busy")
            || lower.contains("temporarily unavailable")
            || lower.contains("service_unavailable")
            || has_http_status_code(&lower, "503");
        if is_overloaded {
            return ClassifiedFailure::Overloaded;
        }

        // 4. Model unavailable
        let is_model = lower.contains("model_not_found")
            || lower.contains("model not found")
            || lower.contains("model_unavailable")
            || lower.contains("model unavailable")
            || lower.contains("does not exist or you do not have access")
            || lower.contains("unsupported model")
            || lower.contains("unknown model")
            || lower.contains("deprecated model");
        if is_model {
            return ClassifiedFailure::ModelUnavailable;
        }

        // 5. Auth required
        let is_auth = has_http_status_code(&lower, "401")
            || lower.contains("unauthorized")
            || lower.contains("invalid_api_key")
            || lower.contains("invalid api key")
            || lower.contains("authentication_error")
            || lower.contains("auth required")
            || lower.contains("not logged in")
            || lower.contains("login required")
            || lower.contains("token expired")
            || lower.contains("unauthenticated");
        if is_auth {
            return ClassifiedFailure::AuthRequired;
        }

        ClassifiedFailure::Other
    }
}

fn normalize_reset_epoch(raw_epoch: u64, now_epoch: u64) -> Option<u64> {
    let secs = if raw_epoch >= 1_000_000_000_000 {
        raw_epoch / 1000
    } else {
        raw_epoch
    };
    let max_epoch = now_epoch.saturating_add(14 * 86_400);
    if secs >= now_epoch && secs <= max_epoch {
        Some(secs)
    } else {
        None
    }
}

fn extract_reset_epoch(raw: &str, lower: &str, now_epoch: u64) -> Option<u64> {
    // Pattern 1: `|<epoch>` (e.g. Claude `usage limit reached|1760000000` or ms epoch)
    for segment in raw.split('|').skip(1) {
        let digits: String = segment
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if digits.len() >= 9 {
            if let Ok(epoch) = digits.parse::<u64>() {
                if let Some(valid) = normalize_reset_epoch(epoch, now_epoch) {
                    return Some(valid);
                }
            }
        }
    }

    // Pattern 2: `retry-after: <secs>` / `retry-after=<secs>` / `retry after <secs>`
    for needle in ["retry-after:", "retry-after=", "retry-after ", "retry after "] {
        if let Some(idx) = lower.find(needle) {
            let rest = lower[idx + needle.len()..].trim_start();
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                if let Ok(secs) = digits.parse::<u64>() {
                    if let Some(valid) = normalize_reset_epoch(now_epoch.saturating_add(secs), now_epoch) {
                        return Some(valid);
                    }
                }
            }
        }
    }

    // Pattern 3: `resets_at=<epoch>` / `reset_at: <epoch>`
    for needle in ["resets_at=", "resets_at:", "reset_at=", "reset_at:"] {
        if let Some(idx) = lower.find(needle) {
            let rest = lower[idx + needle.len()..].trim_start();
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.len() >= 9 {
                if let Ok(epoch) = digits.parse::<u64>() {
                    if let Some(valid) = normalize_reset_epoch(epoch, now_epoch) {
                        return Some(valid);
                    }
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_epic_shared_board_upsert_in_place_and_json_roundtrip() {
        let mut board = EpicSharedBoardRecord::new("epic-1", "Build Context Spine", "epic/spine");
        let r1 = board.upsert("contract", "API_Schema", "v1 schema", "crates/core", "claude");
        let r2 = board.upsert("decision", "Use_JsonValue", "zero deps", "crates/core", "codex");
        assert_eq!(r1, 1);
        assert_eq!(r2, 2);
        assert_eq!(board.entries.len(), 2);

        // Upsert same (slot, key) case-insensitively overwrites in place and increments rev
        let r3 = board.upsert("contract", "api_schema", "v2 schema", "crates/core", "codex");
        assert_eq!(r3, 3);
        assert_eq!(board.rev, 3);
        assert_eq!(board.entries.len(), 2);
        assert_eq!(board.entries[0].summary, "v2 schema");
        assert_eq!(board.entries[0].rev, 3);

        let unseen = board.unseen_entries_since(2);
        assert_eq!(unseen.len(), 1);
        assert_eq!(unseen[0].key, "api_schema");

        let json_str = board.to_json_string();
        let parsed = EpicSharedBoardRecord::from_json_str(&json_str).unwrap();
        assert_eq!(parsed, board);
    }

    #[test]
    fn test_session_context_ledger_compaction_and_json_roundtrip() {
        let mut ledger = SessionContextLedger::new();
        for i in 1..=11 {
            ledger.append_digest(
                "claude_code",
                "claude-sonnet-4-6",
                "implement",
                &format!("step {}", i),
                &format!("done {}", i),
                vec![format!("src/f{}.rs", i)],
                "open",
            );
        }
        assert_eq!(ledger.seq, 11);
        assert_eq!(ledger.digests.len(), 8);
        assert_eq!(ledger.digests[0].seq, 4);
        assert!(ledger.rolling_checkpoint.contains("#1"));
        assert!(ledger.rolling_checkpoint.contains("#3"));

        ledger.record_provider_sync("claude_code", 11, 2);
        let parsed = SessionContextLedger::from_json_str(&ledger.to_json_string()).unwrap();
        assert_eq!(parsed, ledger);
    }

    #[test]
    fn test_build_token_safe_delta_capsule_modes_and_cap() {
        let mut board = EpicSharedBoardRecord::new("epic-42", "Context Spine", "epic/42");
        board.upsert("contract", "api", "v1", "core", "claude");

        let mut ledger = SessionContextLedger::new();
        ledger.append_digest(
            "claude_code",
            "claude-opus-4-6",
            "implement",
            "add spine",
            "ok",
            vec!["a.rs".to_string()],
            "open",
        );
        ledger.record_provider_sync("claude_code", 1, 1);

        // 1. Native resume with 0 unseen turns & 0 unseen epic rev -> 0 bytes
        let (empty_cap, seq1, rev1) =
            build_token_safe_delta_capsule(&ledger, Some(&board), "claude_code", true, &[]);
        assert_eq!(empty_cap, "");
        assert_eq!(empty_cap.len(), 0);
        assert_eq!(seq1, 1);
        assert_eq!(rev1, 1);

        // 2. A -> B -> A: Codex does turn 2 and updates epic board
        board.upsert("decision", "cache", "no timestamps", "core", "codex");
        ledger.append_digest(
            "codex",
            "gpt-5.3-codex",
            "review",
            "check cache",
            "updated b.rs",
            vec!["b.rs".to_string()],
            "ready",
        );

        let (aba_cap, seq2, rev2) =
            build_token_safe_delta_capsule(&ledger, Some(&board), "claude_code", true, &[]);
        assert_eq!(seq2, 2);
        assert_eq!(rev2, 2);
        assert!(aba_cap.contains("[Epic Delta:"));
        assert!(aba_cap.contains("[Turn Delta:"));
        assert!(aba_cap.contains("外部変更ファイル通知: b.rs"));
        assert!(!aba_cap.contains("add spine")); // turn 1 was already seen by claude_code
        assert!(aba_cap.len() <= MAX_CONTEXT_CAPSULE_BYTES);

        // 3. New provider first turn (native_resume == false), even with huge data, capped <= 2400 bytes
        for i in 0..8 {
            ledger.append_digest(
                "codex",
                "gpt-5.3-codex",
                "implement",
                &"あ".repeat(120),
                &format!("out-{}-{}", i, "x".repeat(120)),
                vec![format!("src/file_{}.rs", i)],
                "open",
            );
        }
        let (first_cap, _, _) = build_token_safe_delta_capsule(
            &ledger,
            Some(&board),
            "antigravity",
            false,
            &["dirty.rs".to_string()],
        );
        assert!(first_cap.len() <= MAX_CONTEXT_CAPSULE_BYTES);
        assert!(first_cap.contains("chiasma_read_turn_context"));
    }

    #[test]
    fn test_harness_cross_compiler_cache_safe_and_bridge_directives() {
        let tmp = std::env::temp_dir().join(format!(
            "chiasma-cross-compile-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("CLAUDE.md"), "# Secret Claude Rule Content\n").unwrap();

        let profile = HarnessProfile::default_for_repo("chiasma");
        let codex_append = HarnessCrossCompiler::build_provider_system_append(
            &tmp,
            &AgentKind::Codex,
            HarnessMode::NativeFirst,
            &profile,
            "sess-1",
            "feat/spine",
            "/tmp/wt",
        );
        assert!(codex_append.contains("CLAUDE.md"));
        assert!(!codex_append.contains("Secret Claude Rule Content"));
        assert!(codex_append.contains(A2UI_PROTOCOL_GUIDANCE));
        assert!(codex_append.contains(RESPONSE_FORMAT_GUIDANCE));

        let claude_append = HarnessCrossCompiler::build_provider_system_append(
            &tmp,
            &AgentKind::ClaudeCode,
            HarnessMode::NativeFirst,
            &profile,
            "sess-1",
            "feat/spine",
            "/tmp/wt",
        );
        assert!(!claude_append.contains("Instruction bridge"));
        assert!(claude_append.contains(A2UI_PROTOCOL_GUIDANCE));
        assert!(claude_append.contains(RESPONSE_FORMAT_GUIDANCE));

        // Deterministic / cache-safe across calls
        let codex_append_2 = HarnessCrossCompiler::build_provider_system_append(
            &tmp,
            &AgentKind::Codex,
            HarnessMode::NativeFirst,
            &profile,
            "sess-1",
            "feat/spine",
            "/tmp/wt",
        );
        assert_eq!(codex_append, codex_append_2);

        let claude_append_2 = HarnessCrossCompiler::build_provider_system_append(
            &tmp,
            &AgentKind::ClaudeCode,
            HarnessMode::NativeFirst,
            &profile,
            "sess-1",
            "feat/spine",
            "/tmp/wt",
        );
        assert_eq!(claude_append, claude_append_2);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_rate_limit_classifier_across_providers() {
        assert_eq!(
            RateLimitClassifier::classify_failure(
                "Claude usage limit reached|1760000123",
                "",
                1760000000
            ),
            ClassifiedFailure::QuotaExhausted {
                resets_at_epoch: Some(1760000123),
                model_scoped: false,
            }
        );
        assert_eq!(
            RateLimitClassifier::classify_failure(
                "429 RESOURCE_EXHAUSTED: quota exceeded for gemini-2.5-pro",
                "",
                1000
            ),
            ClassifiedFailure::QuotaExhausted {
                resets_at_epoch: None,
                model_scoped: true,
            }
        );
        assert_eq!(
            RateLimitClassifier::classify_failure(
                "HTTP 429 Too Many Requests",
                "retry-after: 45",
                1000
            ),
            ClassifiedFailure::RateLimited {
                resets_at_epoch: Some(1045),
            }
        );
        assert_eq!(
            RateLimitClassifier::classify_failure("529 overloaded_error", "", 1000),
            ClassifiedFailure::Overloaded
        );
        assert_eq!(
            RateLimitClassifier::classify_failure("401 unauthorized: invalid_api_key", "", 1000),
            ClassifiedFailure::AuthRequired
        );
        assert_eq!(
            RateLimitClassifier::classify_failure("model_not_found: gpt-99", "", 1000),
            ClassifiedFailure::ModelUnavailable
        );
        assert_eq!(
            RateLimitClassifier::classify_failure("syntax error in script", "", 1000),
            ClassifiedFailure::Other
        );
        // Immunity: file:line and commit hashes must not match HTTP status codes
        assert_eq!(
            RateLimitClassifier::classify_failure("error at foo.rs:429:5 and commit a1b529c", "", 1000),
            ClassifiedFailure::Other
        );
        // OAuth 429 must classify as RateLimited, not AuthRequired
        assert_eq!(
            RateLimitClassifier::classify_failure("oauth token refresh HTTP 429", "", 1000),
            ClassifiedFailure::RateLimited { resets_at_epoch: None }
        );
        // 13-digit ms epoch conversion + 14-day clamping + multi-pipe scanning
        assert_eq!(
            RateLimitClassifier::classify_failure(
                "usage limit reached|abc|1760000123000",
                "",
                1760000000
            ),
            ClassifiedFailure::QuotaExhausted {
                resets_at_epoch: Some(1760000123),
                model_scoped: false,
            }
        );
        // Out-of-range (>14 days) epoch is ignored
        assert_eq!(
            RateLimitClassifier::classify_failure(
                "usage limit reached|1999999999",
                "",
                1760000000
            ),
            ClassifiedFailure::QuotaExhausted {
                resets_at_epoch: None,
                model_scoped: false,
            }
        );
        // fable/haiku are model_scoped; bare o3/o4 substrings are not
        assert_eq!(
            RateLimitClassifier::classify_failure("quota exceeded for claude-haiku-5-5", "", 1000),
            ClassifiedFailure::QuotaExhausted {
                resets_at_epoch: None,
                model_scoped: true,
            }
        );
        assert_eq!(
            RateLimitClassifier::classify_failure("quota exceeded on foo3bar", "", 1000),
            ClassifiedFailure::QuotaExhausted {
                resets_at_epoch: None,
                model_scoped: false,
            }
        );
    }

    #[test]
    fn test_monotonic_provider_watermarks() {
        let mut ledger = SessionContextLedger::new();
        ledger.record_provider_sync("claude_code", 10, 5);
        ledger.record_provider_sync("claude_code", 0, 2);
        assert_eq!(ledger.provider_watermarks.get("claude_code").copied(), Some(10));
        assert_eq!(ledger.synced_epic_revs.get("claude_code").copied(), Some(5));
        ledger.record_provider_sync("claude_code", 12, 8);
        assert_eq!(ledger.provider_watermarks.get("claude_code").copied(), Some(12));
        assert_eq!(ledger.synced_epic_revs.get("claude_code").copied(), Some(8));
    }

    #[test]
    fn test_project_l2_appendix_cache_safe_and_empty_when_unset() {
        let empty = ProjectPromptContext {
            project_name: "Empty".to_string(),
            instructions: "   ".to_string(),
            linked_repos: vec!["/repo/a".to_string()],
            knowledge_index: Vec::new(),
        };
        assert_eq!(HarnessCrossCompiler::build_project_l2_appendix(&empty), "");

        let rich = ProjectPromptContext {
            project_name: "Chiasma".to_string(),
            instructions: "Always keep L2 static.".to_string(),
            linked_repos: vec!["/repo/web".to_string(), "/repo/api".to_string()],
            knowledge_index: vec![("arch-spine".to_string(), "4-Layer Spine".to_string())],
        };
        let a = HarnessCrossCompiler::build_project_l2_appendix(&rich);
        let b = HarnessCrossCompiler::build_project_l2_appendix(&rich);
        assert_eq!(a, b);
        assert!(a.contains("[Chiasma Project Context] project=Chiasma"));
        assert!(a.contains("Linked repos: /repo/web, /repo/api"));
        assert!(a.contains("Always keep L2 static."));
        assert!(a.contains("- [arch-spine] 4-Layer Spine"));
        assert!(a.contains("Use MCP chiasma_project_read for full project knowledge."));
    }
}
