//! Aggregates local metrics JSONL into per-stage medians / p90, turn counts and cache effectiveness.

use crate::json::{JsonObjectBuilder, JsonValue};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// One parsed JSONL line. Unknown or malformed lines are skipped.
#[derive(Clone, Debug)]
pub struct StoredRecord {
    pub name: String,
    pub ts_ms: u64,
    pub dur_ms: Option<u64>,
    pub attrs: BTreeMap<String, JsonValue>,
}

impl StoredRecord {
    fn parse(line: &str) -> Option<Self> {
        let value = JsonValue::parse(line).ok()?;
        Some(Self {
            name: value.get("name")?.as_str()?.to_string(),
            ts_ms: value.get("ts_ms").and_then(JsonValue::as_u64).unwrap_or(0),
            dur_ms: value.get("dur_ms").and_then(JsonValue::as_u64),
            attrs: value.get("attrs").and_then(JsonValue::as_object).cloned().unwrap_or_default(),
        })
    }

    #[must_use]
    pub fn text(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).and_then(JsonValue::as_str)
    }

    #[must_use]
    pub fn num(&self, key: &str) -> Option<u64> {
        self.attrs.get(key).and_then(JsonValue::as_u64)
    }
}

/// Reads every rotated file (oldest first) and keeps records with `ts_ms >= since_ms`.
#[must_use]
pub fn read_records(dir: &Path, since_ms: u64) -> Vec<StoredRecord> {
    let mut files: Vec<(u64, std::path::PathBuf)> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().to_string();
                    rotation_index(&name).map(|idx| (idx, entry.path()))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    files
        .iter()
        .filter_map(|(_, path)| fs::read_to_string(path).ok())
        .flat_map(|text| text.lines().filter_map(StoredRecord::parse).collect::<Vec<_>>())
        .filter(|record| record.ts_ms >= since_ms)
        .collect()
}

fn rotation_index(name: &str) -> Option<u64> {
    if name == "events.jsonl" {
        return Some(0);
    }
    name.strip_prefix("events.")?
        .strip_suffix(".jsonl")?
        .parse()
        .ok()
}

/// Duration distribution with nearest-rank percentiles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dist {
    values: Vec<u64>,
}

impl Dist {
    pub fn add(&mut self, value: u64) {
        self.values.push(value);
    }

    #[must_use]
    pub fn count(&self) -> u64 {
        self.values.len() as u64
    }

    #[must_use]
    pub fn percentile(&self, pct: u64) -> Option<u64> {
        if self.values.is_empty() {
            return None;
        }
        let mut sorted = self.values.clone();
        sorted.sort_unstable();
        let len = sorted.len() as u64;
        let rank = (pct * len).div_ceil(100).clamp(1, len);
        sorted.get(usize::try_from(rank - 1).unwrap_or(0)).copied()
    }

    #[must_use]
    pub fn sum(&self) -> u64 {
        self.values.iter().copied().fold(0, u64::saturating_add)
    }

    fn json(&self) -> JsonValue {
        let mut b = JsonObjectBuilder::new().num_u64("count", self.count());
        if let (Some(p50), Some(p90)) = (self.percentile(50), self.percentile(90)) {
            b = b.num_u64("p50_ms", p50).num_u64("p90_ms", p90);
        }
        b.build()
    }
}

/// Dimensions a span is grouped by in the report.
fn group_dims(name: &str) -> &'static [&'static str] {
    match name {
        "llm.turn" => &["origin", "agent", "model", "effort"],
        "orchestrator.phase" => &["phase", "agent", "effort"],
        "orchestrator.status" | "goal.status" => &["status"],
        "verification.run" => &["cache"],
        _ => &[],
    }
}

fn group_key(record: &StoredRecord) -> String {
    group_dims(&record.name)
        .iter()
        .map(|dim| format!("{dim}={}", record.text(dim).unwrap_or("-")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Token totals for turns that reported them; the cache ratio only uses turns that reported both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenTotals {
    pub turns_with_usage: u64,
    pub input: u64,
    pub cached_input: u64,
    pub output: u64,
}

impl TokenTotals {
    fn add(&mut self, record: &StoredRecord) {
        if let (Some(input), Some(cached)) = (record.num("input_tokens"), record.num("cached_input_tokens")) {
            self.turns_with_usage += 1;
            self.input = self.input.saturating_add(input);
            self.cached_input = self.cached_input.saturating_add(cached);
            self.output = self.output.saturating_add(record.num("output_tokens").unwrap_or(0));
        }
    }

    /// Cached share of prompt tokens in permille (0–1000).
    #[must_use]
    pub fn cache_permille(&self) -> Option<u64> {
        (self.input > 0).then(|| self.cached_input.saturating_mul(1000) / self.input)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnGroup {
    pub duration: Dist,
    pub startup: Dist,
    pub reused: u64,
    pub tokens: TokenTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteWindow {
    pub count: u64,
    pub total_ms: u64,
    pub max_ms: u64,
    pub buckets: [u64; 6],
}

const BUCKET_KEYS: [(&str, u64); 6] = [
    ("le_10ms", 10),
    ("le_50ms", 50),
    ("le_100ms", 100),
    ("le_250ms", 250),
    ("le_1000ms", 1000),
    ("gt_1000ms", u64::MAX),
];

impl RouteWindow {
    fn add(&mut self, record: &StoredRecord) {
        self.count += record.num("count").unwrap_or(0);
        self.total_ms += record.num("total_ms").unwrap_or(0);
        self.max_ms = self.max_ms.max(record.num("max_ms").unwrap_or(0));
        for (slot, (key, _)) in self.buckets.iter_mut().zip(BUCKET_KEYS) {
            *slot += record.num(key).unwrap_or(0);
        }
    }

    /// Upper bound of the histogram bucket holding the percentile (`None` above 1 s means "> 1000 ms").
    #[must_use]
    pub fn percentile_bound(&self, pct: u64) -> Option<u64> {
        let target = (pct * self.count).div_ceil(100).max(1);
        let mut seen = 0;
        for (count, (_, bound)) in self.buckets.iter().zip(BUCKET_KEYS) {
            seen += count;
            if seen >= target {
                return Some(bound);
            }
        }
        None
    }
}

/// Everything the report shows, also the input of the opt-in export.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub records: u64,
    pub first_ts_ms: Option<u64>,
    pub last_ts_ms: Option<u64>,
    pub spans: BTreeMap<(String, String), Dist>,
    pub turns: BTreeMap<String, TurnGroup>,
    pub phases_per_run: Dist,
    pub events: BTreeMap<String, u64>,
    pub routes: BTreeMap<String, RouteWindow>,
    pub dropped: u64,
}

impl Summary {
    #[must_use]
    pub fn build(records: &[StoredRecord]) -> Self {
        let mut summary = Self::default();
        let mut phases_by_run: BTreeMap<String, u64> = BTreeMap::new();
        for record in records {
            summary.records += 1;
            summary.first_ts_ms = Some(summary.first_ts_ms.map_or(record.ts_ms, |t| t.min(record.ts_ms)));
            summary.last_ts_ms = Some(summary.last_ts_ms.map_or(record.ts_ms, |t| t.max(record.ts_ms)));
            if record.name == "orchestrator.phase" {
                if let Some(run) = record.text("run") {
                    *phases_by_run.entry(run.to_string()).or_default() += 1;
                }
            }
            summary.add(record);
        }
        for count in phases_by_run.into_values() {
            summary.phases_per_run.add(count);
        }
        summary
    }

    fn add(&mut self, record: &StoredRecord) {
        match (record.name.as_str(), record.dur_ms) {
            ("bridge.request", _) => {
                let route = record.text("route").unwrap_or("-").to_string();
                self.routes.entry(route).or_default().add(record);
            }
            ("metrics.dropped", _) => self.dropped += record.num("dropped").unwrap_or(0),
            ("llm.turn", Some(dur)) => {
                self.add_span(record, dur);
                let group = self.turns.entry(group_key(record)).or_default();
                group.duration.add(dur);
                if let Some(startup) = record.num("startup_ms") {
                    group.startup.add(startup);
                }
                if record.attrs.get("reused").and_then(JsonValue::as_bool) == Some(true) {
                    group.reused += 1;
                }
                group.tokens.add(record);
            }
            (_, Some(dur)) => self.add_span(record, dur),
            (name, None) => *self.events.entry(name.to_string()).or_default() += 1,
        }
    }

    fn add_span(&mut self, record: &StoredRecord, dur: u64) {
        self.spans
            .entry((record.name.clone(), group_key(record)))
            .or_default()
            .add(dur);
    }

    /// Share of verification runs answered without running the scripts (`hit` + `shared`), permille.
    #[must_use]
    pub fn verification_reuse_permille(&self) -> Option<u64> {
        let count = |cache: &str| {
            self.spans
                .get(&("verification.run".to_string(), format!("cache={cache}")))
                .map_or(0, Dist::count)
        };
        let reused = count("hit") + count("shared");
        let total = reused + count("miss") + count("unkeyed");
        (total > 0).then(|| reused * 1000 / total)
    }

    #[must_use]
    pub fn to_json(&self) -> JsonValue {
        let spans = self
            .spans
            .iter()
            .map(|((name, group), dist)| {
                let mut v = dist.json();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("name".into(), JsonValue::Str(name.clone()));
                    obj.insert("group".into(), JsonValue::Str(group.clone()));
                }
                v
            })
            .collect();
        let turns = self
            .turns
            .iter()
            .map(|(group, turn)| turn_json(group, turn))
            .collect();
        let routes = self
            .routes
            .iter()
            .map(|(route, w)| route_json(route, w))
            .collect();
        let mut b = JsonObjectBuilder::new()
            .num_u64("records", self.records)
            .val("spans", JsonValue::Array(spans))
            .val("turns", JsonValue::Array(turns))
            .val("phases_per_run", self.phases_per_run.json())
            .val("routes", JsonValue::Array(routes))
            .num_u64("dropped", self.dropped);
        if let Some(reuse) = self.verification_reuse_permille() {
            b = b.num_u64("verification_reuse_permille", reuse);
        }
        b.build()
    }

    /// Human-readable report for `bun run metrics report`.
    #[must_use]
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        let range = match (self.first_ts_ms, self.last_ts_ms) {
            (Some(first), Some(last)) => {
                let span_ms = last.saturating_sub(first);
                format!(", {}.{} h", span_ms / 3_600_000, (span_ms % 3_600_000) / 360_000)
            }
            _ => String::new(),
        };
        let _ = writeln!(out, "Chiasma metrics: {} records{range}", self.records);
        if self.records == 0 {
            out.push_str("No data. Metrics are written by the desktop app or bridge to <CHIASMA_HOME_DIR>/metrics/.\n");
            return out;
        }
        render_spans(&mut out, self);
        render_turns(&mut out, self);
        render_routes(&mut out, self);
        if self.dropped > 0 {
            let _ = writeln!(out, "\nDropped records (queue full): {}", self.dropped);
        }
        out
    }
}

fn ms(value: Option<u64>) -> String {
    value.map_or_else(|| "-".to_string(), |v| format!("{v}ms"))
}

fn permille(value: Option<u64>) -> String {
    value.map_or_else(|| "-".to_string(), |v| format!("{}.{}%", v / 10, v % 10))
}

fn render_spans(out: &mut String, summary: &Summary) {
    out.push_str("\n== Stages (median / p90) ==\n");
    for ((name, group), dist) in &summary.spans {
        let _ = writeln!(out, 
            "{name:<22} {group:<48} n={:<5} p50={:<9} p90={}",
            dist.count(),
            ms(dist.percentile(50)),
            ms(dist.percentile(90))
        );
    }
    if summary.phases_per_run.count() > 0 {
        let _ = writeln!(out, 
            "orchestrator phases per run: runs={} p50={} p90={}",
            summary.phases_per_run.count(),
            summary.phases_per_run.percentile(50).unwrap_or(0),
            summary.phases_per_run.percentile(90).unwrap_or(0)
        );
    }
    if let Some(reuse) = summary.verification_reuse_permille() {
        let _ = writeln!(out, "verification cache reuse (hit+shared): {}", permille(Some(reuse)));
    }
    for (name, count) in &summary.events {
        let _ = writeln!(out, "event {name}: {count}");
    }
}

fn render_turns(out: &mut String, summary: &Summary) {
    if summary.turns.is_empty() {
        return;
    }
    out.push_str("\n== LLM turns ==\n");
    for (group, turn) in &summary.turns {
        let _ = writeln!(out, 
            "{group:<64} n={:<5} p50={:<9} p90={:<9} startup_p50={:<9} reused={:<4} cache={} in={} out={}",
            turn.duration.count(),
            ms(turn.duration.percentile(50)),
            ms(turn.duration.percentile(90)),
            ms(turn.startup.percentile(50)),
            turn.reused,
            permille(turn.tokens.cache_permille()),
            turn.tokens.input,
            turn.tokens.output
        );
    }
}

fn render_routes(out: &mut String, summary: &Summary) {
    if summary.routes.is_empty() {
        return;
    }
    out.push_str("\n== Bridge API (histogram bucket bounds) ==\n");
    for (route, w) in &summary.routes {
        let bound = |pct| match w.percentile_bound(pct) {
            Some(u64::MAX) | None => ">1000ms".to_string(),
            Some(b) => format!("<={b}ms"),
        };
        let _ = writeln!(out, 
            "{route:<48} n={:<6} p50{:<10} p90{:<10} max={}ms",
            w.count,
            bound(50),
            bound(90),
            w.max_ms
        );
    }
}

fn turn_json(group: &str, turn: &TurnGroup) -> JsonValue {
    let mut b = JsonObjectBuilder::new()
        .str("group", group)
        .val("duration", turn.duration.json())
        .val("startup", turn.startup.json())
        .num_u64("reused", turn.reused)
        .num_u64("turns_with_usage", turn.tokens.turns_with_usage)
        .num_u64("input_tokens", turn.tokens.input)
        .num_u64("cached_input_tokens", turn.tokens.cached_input)
        .num_u64("output_tokens", turn.tokens.output);
    if let Some(cache) = turn.tokens.cache_permille() {
        b = b.num_u64("cache_permille", cache);
    }
    b.build()
}

fn route_json(route: &str, w: &RouteWindow) -> JsonValue {
    let mut b = JsonObjectBuilder::new()
        .str("route", route)
        .num_u64("count", w.count)
        .num_u64("total_ms", w.total_ms)
        .num_u64("max_ms", w.max_ms);
    for (pct, key) in [(50, "p50_bound_ms"), (90, "p90_bound_ms")] {
        if let Some(bound) = w.percentile_bound(pct).filter(|b| *b != u64::MAX) {
            b = b.num_u64(key, bound);
        }
    }
    b.build()
}
