use super::record::{Attrs, Key, Label, Record};
use std::time::Instant;

/// Token counts for one LLM turn, normalized across providers. A field the provider did not
/// report stays `None` (never `0`), so cache ratios are not skewed by missing data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenUsage {
    /// All prompt tokens, including cache reads and cache writes.
    pub input: Option<u64>,
    pub output: Option<u64>,
    /// Prompt tokens served from the provider's prompt cache.
    pub cached_input: Option<u64>,
    /// Prompt tokens written to the provider's prompt cache (Claude `cache_creation_input_tokens`).
    pub cache_write: Option<u64>,
    /// Reasoning tokens, when reported separately from `output`.
    pub reasoning: Option<u64>,
}

fn sub(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.saturating_sub(b)),
        (Some(a), None) => Some(a),
        (None, _) => None,
    }
}

impl TokenUsage {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.input.is_none()
            && self.output.is_none()
            && self.cached_input.is_none()
            && self.cache_write.is_none()
            && self.reasoning.is_none()
    }

    #[must_use]
    fn minus(&self, other: &Self) -> Self {
        Self {
            input: sub(self.input, other.input),
            output: sub(self.output, other.output),
            cached_input: sub(self.cached_input, other.cached_input),
            cache_write: sub(self.cache_write, other.cache_write),
            reasoning: sub(self.reasoning, other.reasoning),
        }
    }

    fn write_attrs(&self, attrs: Attrs) -> Attrs {
        attrs
            .opt(Key::InputTokens, self.input)
            .opt(Key::OutputTokens, self.output)
            .opt(Key::CachedInputTokens, self.cached_input)
            .opt(Key::CacheWriteTokens, self.cache_write)
            .opt(Key::ReasoningTokens, self.reasoning)
    }
}

/// A usage report parsed from one provider stream line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageUpdate {
    /// The whole turn's usage (Claude `result`, `codex exec` `turn.completed`). The last one wins.
    Final(TokenUsage),
    /// Thread-cumulative total plus the latest request (codex app-server `thread/tokenUsage/updated`).
    /// The turn's usage is the latest total minus the total before the turn's first request, which
    /// stays correct for resumed threads and for repeated notifications.
    Cumulative { total: TokenUsage, last: TokenUsage },
}

/// Per-turn timing and usage kept on a managed agent process; emits one `llm.turn` span.
#[derive(Debug)]
pub struct TurnTracker {
    started: Instant,
    first_output: Option<Instant>,
    reused: bool,
    model: Option<Label>,
    effort: Option<Label>,
    final_usage: Option<TokenUsage>,
    baseline: Option<TokenUsage>,
    latest_total: Option<TokenUsage>,
    done: bool,
}

impl TurnTracker {
    #[must_use]
    pub fn start(reused: bool, model: Option<Label>, effort: Option<Label>) -> Self {
        Self {
            started: Instant::now(),
            first_output: None,
            reused,
            model,
            effort,
            final_usage: None,
            baseline: None,
            latest_total: None,
            done: false,
        }
    }

    /// Marks the first stdout line: spawn (or prompt, for a reused process) to here is startup cost.
    pub fn on_output(&mut self) {
        if self.first_output.is_none() {
            self.first_output = Some(Instant::now());
        }
    }

    pub fn on_usage(&mut self, update: UsageUpdate) {
        match update {
            UsageUpdate::Final(usage) => self.final_usage = Some(usage),
            UsageUpdate::Cumulative { total, last } => {
                if self.baseline.is_none() {
                    self.baseline = Some(total.minus(&last));
                }
                self.latest_total = Some(total);
            }
        }
    }

    #[must_use]
    pub fn usage(&self) -> Option<TokenUsage> {
        if let Some(usage) = self.final_usage {
            return Some(usage);
        }
        match (self.latest_total, self.baseline) {
            (Some(total), Some(baseline)) => Some(total.minus(&baseline)),
            _ => None,
        }
    }

    #[must_use]
    pub fn finished(&self) -> bool {
        self.done
    }

    /// Builds the `llm.turn` span once; later calls return `None`.
    /// `fallback_model` (the model the CLI reported) is used when the launch did not name one.
    pub fn finish(&mut self, base: Attrs, outcome: &str, fallback_model: Option<&str>) -> Option<Record> {
        if self.done {
            return None;
        }
        self.done = true;
        let model = self
            .model
            .clone()
            .or_else(|| fallback_model.map(Label::new));
        let mut attrs = base
            .label(Key::Outcome, outcome)
            .with(Key::Reused, self.reused)
            .opt(Key::Model, model)
            .opt(Key::Effort, self.effort.clone())
            .opt(
                Key::StartupMs,
                self.first_output
                    .map(|t| u64::try_from(t.duration_since(self.started).as_millis()).unwrap_or(u64::MAX)),
            );
        if let Some(usage) = self.usage() {
            attrs = usage.write_attrs(attrs);
        }
        Some(Record::span("llm.turn", self.started.elapsed(), attrs))
    }
}
