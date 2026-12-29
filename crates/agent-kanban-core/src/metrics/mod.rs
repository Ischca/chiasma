//! Local-only performance metrics: spans and events written as JSONL under `<CHIASMA_HOME_DIR>/metrics/`.
//!
//! Privacy is enforced by types, not convention:
//! - span/event names are `&'static str`, so no runtime text can become a name;
//! - attribute keys are the closed [`Key`] enum;
//! - attribute values are numbers, booleans, or [`Label`]s. A label keeps only short identifier-like
//!   text (model names, phases, statuses); anything else (paths, prompts, code, user input) is
//!   replaced by its hash. Use [`text_len`] / [`Label::hashed`] for statistics about free text.
//!
//! Until [`init`] is called (desktop startup does it), every call is a cheap no-op, so tests and
//! one-shot CLI modes never write to the user's home directory.

mod record;
pub mod report;
mod sink;
mod status_clock;
pub mod telemetry;
mod usage;

pub use record::{Attrs, Key, Label, Record, RecordKind, Value};
pub use sink::{Sink, SinkConfig};
pub use status_clock::StatusClock;
pub use usage::{TokenUsage, TurnTracker, UsageUpdate};

use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static GLOBAL_SINK: OnceLock<Sink> = OnceLock::new();

/// Starts the global JSONL writer under `dir`. Later calls are ignored. Returns whether recording is on.
pub fn init(dir: &Path) -> bool {
    if crate::env_config::metrics_disabled() {
        return false;
    }
    if GLOBAL_SINK.get().is_some() {
        return true;
    }
    match Sink::start(&SinkConfig::new(dir)) {
        Ok(sink) => GLOBAL_SINK.set(sink).is_ok() || GLOBAL_SINK.get().is_some(),
        Err(_) => false,
    }
}

/// Whether a global sink is recording.
#[must_use]
pub fn enabled() -> bool {
    GLOBAL_SINK.get().is_some()
}

/// Sends a prepared record to the global sink (no-op before [`init`]; dropped when the queue is full).
pub fn emit(record: Record) {
    if let Some(sink) = GLOBAL_SINK.get() {
        sink.record(record);
    }
}

/// Waits until everything recorded so far is written (shutdown, tests). Returns `false` when off.
pub fn flush(timeout: Duration) -> bool {
    GLOBAL_SINK.get().is_some_and(|sink| sink.flush_blocking(timeout))
}

/// Records a point-in-time event.
pub fn event(name: &'static str, attrs: Attrs) {
    if enabled() {
        emit(Record::event(name, attrs));
    }
}

/// Records a span whose duration was measured elsewhere (state machines that cross ticks).
pub fn record_span(name: &'static str, duration: Duration, attrs: Attrs) {
    if enabled() {
        emit(Record::span(name, duration, attrs));
    }
}

/// Adds one latency sample to a per-minute histogram window instead of writing a line per call.
/// Meant for hot paths such as bridge polling.
pub fn observe_latency(name: &'static str, label: Label, duration: Duration) {
    if let Some(sink) = GLOBAL_SINK.get() {
        sink.observe_latency(name, label, duration);
    }
}

/// Starts a span that is recorded when the guard drops.
#[must_use = "the span is recorded when the guard is dropped"]
pub fn span(name: &'static str) -> SpanGuard {
    SpanGuard {
        name,
        started: Instant::now(),
        attrs: Attrs::new(),
        active: enabled(),
    }
}

/// RAII span for synchronous sections.
pub struct SpanGuard {
    name: &'static str,
    started: Instant,
    attrs: Attrs,
    active: bool,
}

impl SpanGuard {
    pub fn set(&mut self, key: Key, value: impl Into<Value>) {
        if self.active {
            self.attrs.push(key, value);
        }
    }

    pub fn label(&mut self, key: Key, raw: &str) {
        if self.active {
            self.attrs.push(key, Label::new(raw));
        }
    }
}

impl Drop for SpanGuard {
    fn drop(&mut self) {
        if self.active {
            emit(Record::span(
                self.name,
                self.started.elapsed(),
                std::mem::take(&mut self.attrs),
            ));
        }
    }
}

/// Wall-clock milliseconds since the Unix epoch, for spans whose start must survive a restart.
#[must_use]
pub fn unix_ms() -> u64 {
    record::unix_ms()
}

/// Character count of free text, the only statistic recorded about prompts or user input.
#[must_use]
pub fn text_len(text: &str) -> u64 {
    text.chars().count() as u64
}

/// Splits a `model[@effort]` spec into model and effort labels.
#[must_use]
pub fn model_spec_labels(spec: &str) -> (Option<Label>, Option<Label>) {
    let spec = spec.trim();
    if spec.is_empty() {
        return (None, None);
    }
    match spec.split_once('@') {
        Some((model, effort)) => (
            Some(model.trim()).filter(|m| !m.is_empty()).map(Label::new),
            Some(effort.trim()).filter(|e| !e.is_empty()).map(Label::new),
        ),
        None => (Some(Label::new(spec)), None),
    }
}

#[cfg(test)]
mod tests;
