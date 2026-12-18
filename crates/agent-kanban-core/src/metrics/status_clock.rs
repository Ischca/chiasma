use super::record::{Attrs, Key, Label, Record};
use std::collections::HashMap;
use std::time::Instant;

/// Measures how long each record of a tick-driven state machine (Orchestrator run, Goal) stays in
/// one status. Feed it the current `(id, status)` pairs after every save; each change yields a span
/// named `span_name` with `status` (the status that ended), `next_status`, and the hashed id.
///
/// The first sighting of an id starts its clock, so after an app restart the first span only
/// covers the time since restart.
pub struct StatusClock {
    span_name: &'static str,
    entries: HashMap<String, (String, Instant)>,
}

impl StatusClock {
    #[must_use]
    pub fn new(span_name: &'static str) -> Self {
        Self {
            span_name,
            entries: HashMap::new(),
        }
    }

    /// Returns the spans for status changes since the previous call (the caller emits them).
    pub fn observe<'a>(&mut self, current: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Record> {
        let now = Instant::now();
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (id, status) in current {
            seen.insert(id.to_string());
            match self.entries.get_mut(id) {
                Some((prev, since)) if prev != status => {
                    let attrs = Attrs::new()
                        .label(Key::Status, prev)
                        .label(Key::NextStatus, status)
                        .with(Key::Run, Label::hashed(id));
                    out.push(Record::span(self.span_name, now.duration_since(*since), attrs));
                    *prev = status.to_string();
                    *since = now;
                }
                Some(_) => {}
                None => {
                    self.entries.insert(id.to_string(), (status.to_string(), now));
                }
            }
        }
        self.entries.retain(|id, _| seen.contains(id));
        out
    }

    /// Same as [`Self::observe`], sending the spans to the global sink. Skips all work when off.
    pub fn observe_and_emit<'a>(&mut self, current: impl IntoIterator<Item = (&'a str, &'a str)>) {
        if !super::enabled() {
            return;
        }
        for record in self.observe(current) {
            super::emit(record);
        }
    }
}
