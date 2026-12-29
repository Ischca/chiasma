//! Token usage extraction from provider stream lines, normalized to [`TokenUsage`].
//!
//! Field names were checked against real output: Claude Code `result.usage`
//! (`input_tokens` excludes cache reads/writes), `codex exec --json` `turn.completed.usage` and
//! rollout `token_count` (`input_tokens` includes `cached_input_tokens`), and the
//! `codex app-server generate-json-schema` output for `thread/tokenUsage/updated`.

use crate::json::JsonValue;
use crate::metrics::{TokenUsage, UsageUpdate};

fn field(obj: &JsonValue, key: &str) -> Option<u64> {
    obj.get(key).and_then(JsonValue::as_u64)
}

fn sum_present(values: &[Option<u64>]) -> Option<u64> {
    values
        .iter()
        .flatten()
        .copied()
        .reduce(u64::saturating_add)
}

/// Claude Code `{"type":"result","usage":{...}}`. Cache reads and writes are added to `input`.
#[must_use]
pub fn parse_claude_usage(line: &str) -> Option<UsageUpdate> {
    if !line.contains("\"usage\"") || !line.contains("\"result\"") {
        return None;
    }
    let val = JsonValue::parse(line).ok()?;
    if val.get("type").and_then(JsonValue::as_str) != Some("result") {
        return None;
    }
    let usage = val.get("usage")?;
    let base = field(usage, "input_tokens");
    let cache_read = field(usage, "cache_read_input_tokens");
    let cache_write = field(usage, "cache_creation_input_tokens");
    let parsed = TokenUsage {
        input: sum_present(&[base, cache_read, cache_write]),
        output: field(usage, "output_tokens"),
        cached_input: cache_read,
        cache_write,
        reasoning: usage
            .pointer("/output_tokens_details/thinking_tokens")
            .and_then(JsonValue::as_u64),
    };
    (!parsed.is_empty()).then_some(UsageUpdate::Final(parsed))
}

fn codex_snake(usage: &JsonValue) -> TokenUsage {
    TokenUsage {
        input: field(usage, "input_tokens"),
        output: field(usage, "output_tokens"),
        cached_input: field(usage, "cached_input_tokens"),
        cache_write: field(usage, "cache_write_input_tokens"),
        reasoning: field(usage, "reasoning_output_tokens"),
    }
}

fn codex_camel(usage: &JsonValue) -> TokenUsage {
    TokenUsage {
        input: field(usage, "inputTokens"),
        output: field(usage, "outputTokens"),
        cached_input: field(usage, "cachedInputTokens"),
        cache_write: field(usage, "cacheWriteInputTokens"),
        reasoning: field(usage, "reasoningOutputTokens"),
    }
}

/// `codex exec --json` `turn.completed` (final) and app-server `thread/tokenUsage/updated` (cumulative).
#[must_use]
pub fn parse_codex_usage(line: &str) -> Option<UsageUpdate> {
    let exec_line = line.contains("\"turn.completed\"") && line.contains("\"usage\"");
    let app_server_line = line.contains("thread/tokenUsage/updated");
    if !exec_line && !app_server_line {
        return None;
    }
    let val = JsonValue::parse(line).ok()?;
    if val.get("type").and_then(JsonValue::as_str) == Some("turn.completed") {
        let parsed = codex_snake(val.get("usage")?);
        return (!parsed.is_empty()).then_some(UsageUpdate::Final(parsed));
    }
    if val.get("method").and_then(JsonValue::as_str) != Some("thread/tokenUsage/updated") {
        return None;
    }
    let token_usage = val.pointer("/params/tokenUsage")?;
    let total = codex_camel(token_usage.get("total")?);
    let last = token_usage.get("last").map(codex_camel).unwrap_or_default();
    (!total.is_empty()).then_some(UsageUpdate::Cumulative { total, last })
}
