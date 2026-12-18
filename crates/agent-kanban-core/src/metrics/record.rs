use crate::json::escape_json_str_to;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Closed set of attribute keys. Adding a key is a code change that review can check for privacy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Agent,
    Model,
    Effort,
    Origin,
    Engine,
    Phase,
    Status,
    NextStatus,
    Outcome,
    Route,
    Method,
    Scope,
    Cache,
    Passed,
    Reused,
    Pid,
    Session,
    Run,
    InputTokens,
    OutputTokens,
    CachedInputTokens,
    CacheWriteTokens,
    ReasoningTokens,
    StartupMs,
    Count,
    TotalMs,
    MaxMs,
    Le10Ms,
    Le50Ms,
    Le100Ms,
    Le250Ms,
    Le1000Ms,
    Gt1000Ms,
    PromptChars,
    Dropped,
}

impl Key {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Model => "model",
            Self::Effort => "effort",
            Self::Origin => "origin",
            Self::Engine => "engine",
            Self::Phase => "phase",
            Self::Status => "status",
            Self::NextStatus => "next_status",
            Self::Outcome => "outcome",
            Self::Route => "route",
            Self::Method => "method",
            Self::Scope => "scope",
            Self::Cache => "cache",
            Self::Passed => "passed",
            Self::Reused => "reused",
            Self::Pid => "pid",
            Self::Session => "session",
            Self::Run => "run",
            Self::InputTokens => "input_tokens",
            Self::OutputTokens => "output_tokens",
            Self::CachedInputTokens => "cached_input_tokens",
            Self::CacheWriteTokens => "cache_write_tokens",
            Self::ReasoningTokens => "reasoning_tokens",
            Self::StartupMs => "startup_ms",
            Self::Count => "count",
            Self::TotalMs => "total_ms",
            Self::MaxMs => "max_ms",
            Self::Le10Ms => "le_10ms",
            Self::Le50Ms => "le_50ms",
            Self::Le100Ms => "le_100ms",
            Self::Le250Ms => "le_250ms",
            Self::Le1000Ms => "le_1000ms",
            Self::Gt1000Ms => "gt_1000ms",
            Self::PromptChars => "prompt_chars",
            Self::Dropped => "dropped",
        }
    }
}

const MAX_LABEL_CHARS: usize = 64;

/// Short identifier-like text. Anything that could carry a path, prompt, code or user input
/// (`/`, whitespace, quotes, non-ASCII, over 64 chars) is replaced by `h:<16 hex>` of its FNV-1a hash.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Label(Box<str>);

impl Label {
    #[must_use]
    pub fn new(raw: &str) -> Self {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && trimmed.len() <= MAX_LABEL_CHARS && trimmed.bytes().all(is_label_byte) {
            Self(trimmed.into())
        } else {
            Self::hashed(trimmed)
        }
    }

    /// Always hashes, for identifiers (session/run ids) that should be joinable but not readable.
    #[must_use]
    pub fn hashed(raw: &str) -> Self {
        Self(format!("h:{:016x}", fnv1a64(raw.as_bytes())).into())
    }

    /// `METHOD:/api/route/:id` for a bridge request. Query strings are dropped and any segment that
    /// is not a short lowercase word (ids, hashes, encoded paths) becomes `:id`.
    #[must_use]
    pub fn route(method: &str, path: &str) -> Self {
        let path = path.split(['?', '#']).next().unwrap_or("");
        let mut out = String::with_capacity(path.len() + 8);
        out.push_str(if method.bytes().all(|b| b.is_ascii_uppercase()) && method.len() <= 7 {
            method
        } else {
            "OTHER"
        });
        out.push(':');
        for segment in path.split('/').filter(|s| !s.is_empty()).take(6) {
            out.push('/');
            let wordlike = segment.len() <= 32
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || matches!(b, b'-' | b'_' | b'.'));
            out.push_str(if wordlike { segment } else { ":id" });
        }
        Self(out.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_label_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@' | b':' | b'+')
}

pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    U64(u64),
    Bool(bool),
    Label(Label),
}

impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Self::U64(v)
    }
}

impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Self::U64(u64::from(v))
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<Label> for Value {
    fn from(v: Label) -> Self {
        Self::Label(v)
    }
}

/// Attribute list; later pushes of the same key win when serialized.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attrs(Vec<(Key, Value)>);

impl Attrs {
    #[must_use]
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, key: Key, value: impl Into<Value>) {
        let value = value.into();
        if let Some(slot) = self.0.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            self.0.push((key, value));
        }
    }

    #[must_use]
    pub fn with(mut self, key: Key, value: impl Into<Value>) -> Self {
        self.push(key, value);
        self
    }

    /// Adds a sanitized label from raw text.
    #[must_use]
    pub fn label(self, key: Key, raw: &str) -> Self {
        self.with(key, Label::new(raw))
    }

    /// Adds the value only when present (absent stays absent, never `0`).
    #[must_use]
    pub fn opt(self, key: Key, value: Option<impl Into<Value>>) -> Self {
        match value {
            Some(v) => self.with(key, v),
            None => self,
        }
    }

    #[must_use]
    pub fn get(&self, key: Key) -> Option<&Value> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    fn write_json(&self, out: &mut String) {
        out.push('{');
        for (i, (key, value)) in self.0.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(key.as_str());
            out.push_str("\":");
            match value {
                Value::U64(n) => out.push_str(&n.to_string()),
                Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                Value::Label(label) => {
                    out.push('"');
                    escape_json_str_to(label.as_str(), out);
                    out.push('"');
                }
            }
        }
        out.push('}');
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    Span,
    Event,
}

/// One JSONL line: `{"v":1,"ts_ms":..,"kind":"span","name":"..","dur_ms":..,"attrs":{..}}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub kind: RecordKind,
    pub name: &'static str,
    pub ts_ms: u64,
    pub dur_ms: Option<u64>,
    pub attrs: Attrs,
}

pub(crate) const SCHEMA_VERSION: u64 = 1;

impl Record {
    #[must_use]
    pub fn span(name: &'static str, duration: Duration, attrs: Attrs) -> Self {
        Self {
            kind: RecordKind::Span,
            name,
            ts_ms: unix_ms(),
            dur_ms: Some(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)),
            attrs,
        }
    }

    #[must_use]
    pub fn event(name: &'static str, attrs: Attrs) -> Self {
        Self {
            kind: RecordKind::Event,
            name,
            ts_ms: unix_ms(),
            dur_ms: None,
            attrs,
        }
    }

    #[must_use]
    pub fn to_json_line(&self) -> String {
        let mut out = String::with_capacity(160);
        out.push_str("{\"v\":");
        out.push_str(&SCHEMA_VERSION.to_string());
        out.push_str(",\"ts_ms\":");
        out.push_str(&self.ts_ms.to_string());
        out.push_str(",\"kind\":\"");
        out.push_str(match self.kind {
            RecordKind::Span => "span",
            RecordKind::Event => "event",
        });
        out.push_str("\",\"name\":\"");
        escape_json_str_to(self.name, &mut out);
        out.push('"');
        if let Some(dur) = self.dur_ms {
            out.push_str(",\"dur_ms\":");
            out.push_str(&dur.to_string());
        }
        out.push_str(",\"attrs\":");
        self.attrs.write_json(&mut out);
        out.push('}');
        out
    }
}

pub(crate) fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}
