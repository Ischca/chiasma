use super::*;
use crate::adapters::usage::{parse_claude_usage, parse_codex_usage};
use crate::json::JsonValue;
use std::fs;
use std::path::PathBuf;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "chiasma-metrics-{name}-{}-{}",
        std::process::id(),
        record::unix_ms()
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn read_lines(path: &std::path::Path) -> Vec<JsonValue> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| JsonValue::parse(l).expect("valid JSONL"))
        .collect()
}

#[test]
fn labels_keep_identifiers_and_hash_paths_prompts_and_long_text() {
    assert_eq!(Label::new("gpt-6.3-astra@xhigh").as_str(), "gpt-6.3-astra@xhigh");
    assert_eq!(Label::new("needs_input").as_str(), "needs_input");
    for unsafe_text in [
        "/Users/me/secret-repo/src/main.rs",
        "fix the login bug please",
        "認証を直して",
        "x\"y",
        &"a".repeat(65),
    ] {
        let label = Label::new(unsafe_text);
        assert!(label.as_str().starts_with("h:"), "{unsafe_text} -> {}", label.as_str());
        assert_eq!(label.as_str().len(), 18);
        assert!(!label.as_str().contains("Users"));
    }
    assert_eq!(Label::hashed("session-1"), Label::hashed("session-1"));
    assert_ne!(Label::hashed("session-1"), Label::hashed("session-2"));
}

#[test]
fn route_labels_replace_ids_and_drop_queries() {
    assert_eq!(Label::route("GET", "/api/goals?session=abc").as_str(), "GET:/api/goals");
    assert_eq!(
        Label::route("POST", "/api/session/7f3a-91/stream").as_str(),
        "POST:/api/session/:id/stream"
    );
    assert_eq!(
        Label::route("GET", "/api/files/%2FUsers%2Fme%2Fsecret").as_str(),
        "GET:/api/files/:id"
    );
    assert_eq!(Label::route("get x", "/api").as_str(), "OTHER:/api");
}

#[test]
fn record_serializes_to_one_json_line_with_optional_attrs_absent() {
    let attrs = Attrs::new()
        .label(Key::Agent, "codex")
        .opt(Key::InputTokens, Some(10_u64))
        .opt(Key::CachedInputTokens, None::<u64>)
        .with(Key::Reused, true);
    let line = Record::span("llm.turn", Duration::from_millis(1500), attrs).to_json_line();
    assert!(!line.contains('\n'));
    let v = JsonValue::parse(&line).expect("json");
    assert_eq!(v.get("v").and_then(JsonValue::as_u64), Some(1));
    assert_eq!(v.get("kind").and_then(JsonValue::as_str), Some("span"));
    assert_eq!(v.get("name").and_then(JsonValue::as_str), Some("llm.turn"));
    assert_eq!(v.get("dur_ms").and_then(JsonValue::as_u64), Some(1500));
    assert_eq!(v.pointer("/attrs/agent").and_then(JsonValue::as_str), Some("codex"));
    assert_eq!(v.pointer("/attrs/input_tokens").and_then(JsonValue::as_u64), Some(10));
    assert!(v.pointer("/attrs/cached_input_tokens").is_none());
    assert_eq!(v.pointer("/attrs/reused").and_then(JsonValue::as_bool), Some(true));
}

#[test]
fn sink_writes_rotates_and_keeps_a_bounded_number_of_files() {
    let dir = temp_dir("rotate");
    let mut config = SinkConfig::new(&dir);
    config.max_file_bytes = 1024;
    config.max_files = 3;
    let sink = Sink::start(&config).expect("sink");
    for i in 0..200_u64 {
        sink.record(Record::event("test.event", Attrs::new().with(Key::Count, i)));
        if i % 50 == 49 {
            assert!(sink.flush_blocking(Duration::from_secs(5)));
        }
    }
    assert!(sink.flush_blocking(Duration::from_secs(5)));
    let mut names: Vec<String> = fs::read_dir(&dir)
        .expect("dir")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .collect();
    names.sort();
    assert_eq!(names, vec!["events.1.jsonl", "events.2.jsonl", "events.jsonl"]);
    for name in &names {
        let size = fs::metadata(dir.join(name)).expect("meta").len();
        assert!(size <= 1024, "{name} is {size} bytes");
    }
    let newest = read_lines(&dir.join("events.jsonl"));
    assert_eq!(
        newest.last().and_then(|v| v.pointer("/attrs/count")).and_then(JsonValue::as_u64),
        Some(199)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn full_queue_drops_instead_of_blocking_and_reports_the_count() {
    let dir = temp_dir("drop");
    let mut config = SinkConfig::new(&dir);
    config.queue_capacity = 1;
    let sink = Sink::start(&config).expect("sink");
    let started = std::time::Instant::now();
    for _ in 0..5_000 {
        sink.record(Record::event("test.flood", Attrs::new()));
    }
    assert!(started.elapsed() < Duration::from_secs(2), "recording must not block");
    let dropped_before_flush = sink.dropped();
    assert!(sink.flush_blocking(Duration::from_secs(5)));
    let lines = read_lines(&dir.join("events.jsonl"));
    let written = lines
        .iter()
        .filter(|v| v.get("name").and_then(JsonValue::as_str) == Some("test.flood"))
        .count() as u64;
    let reported: u64 = lines
        .iter()
        .filter(|v| v.get("name").and_then(JsonValue::as_str) == Some("metrics.dropped"))
        .filter_map(|v| v.pointer("/attrs/dropped").and_then(JsonValue::as_u64))
        .sum();
    assert!(dropped_before_flush > 0);
    assert_eq!(written + reported, 5_000);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn latency_windows_aggregate_hot_paths_into_one_line_per_label() {
    let dir = temp_dir("window");
    let sink = Sink::start(&SinkConfig::new(&dir)).expect("sink");
    for ms in [5, 30, 30, 120, 2_000] {
        sink.observe_latency("bridge.request", Label::route("GET", "/api/goals?session=s-1"), Duration::from_millis(ms));
    }
    sink.observe_latency("bridge.request", Label::route("POST", "/api/session/run"), Duration::from_millis(80));
    assert!(sink.flush_blocking(Duration::from_secs(5)));
    let lines = read_lines(&dir.join("events.jsonl"));
    assert_eq!(lines.len(), 2);
    let goals = lines
        .iter()
        .find(|v| v.pointer("/attrs/route").and_then(JsonValue::as_str) == Some("GET:/api/goals"))
        .expect("goals window");
    let num = |key: &str| goals.pointer(&format!("/attrs/{key}")).and_then(JsonValue::as_u64);
    assert_eq!(num("count"), Some(5));
    assert_eq!(num("total_ms"), Some(2_185));
    assert_eq!(num("max_ms"), Some(2_000));
    assert_eq!(num("le_10ms"), Some(1));
    assert_eq!(num("le_50ms"), Some(2));
    assert_eq!(num("le_250ms"), Some(1));
    assert_eq!(num("gt_1000ms"), Some(1));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn status_clock_emits_one_span_per_transition_and_forgets_removed_ids() {
    let mut clock = StatusClock::new("orchestrator.status");
    assert!(clock.observe([("run-1", "planning")]).is_empty());
    assert!(clock.observe([("run-1", "planning")]).is_empty());
    let spans = clock.observe([("run-1", "executing_subtask"), ("run-2", "queued")]);
    assert_eq!(spans.len(), 1);
    let span = spans.first().expect("span");
    assert_eq!(span.name, "orchestrator.status");
    assert_eq!(span.attrs.get(Key::Status), Some(&Value::Label(Label::new("planning"))));
    assert_eq!(
        span.attrs.get(Key::NextStatus),
        Some(&Value::Label(Label::new("executing_subtask")))
    );
    assert_eq!(span.attrs.get(Key::Run), Some(&Value::Label(Label::hashed("run-1"))));
    assert!(clock.observe([("run-2", "queued")]).is_empty());
    assert!(clock.observe([("run-1", "completed")]).is_empty(), "run-1 was forgotten, so it restarts");
}

#[test]
fn claude_usage_counts_cache_reads_and_writes_as_input() {
    let line = r#"{"type":"result","subtype":"success","usage":{"input_tokens":2,"cache_creation_input_tokens":37707,"cache_read_input_tokens":15826,"output_tokens":387,"output_tokens_details":{"thinking_tokens":185}}}"#;
    let Some(UsageUpdate::Final(usage)) = parse_claude_usage(line) else {
        unreachable!("expected final usage");
    };
    assert_eq!(usage.input, Some(53_535));
    assert_eq!(usage.cached_input, Some(15_826));
    assert_eq!(usage.cache_write, Some(37_707));
    assert_eq!(usage.output, Some(387));
    assert_eq!(usage.reasoning, Some(185));
    assert!(parse_claude_usage(r#"{"type":"assistant","message":{"usage":{"input_tokens":1}}}"#).is_none());
    assert!(parse_claude_usage(r#"{"type":"result","result":"done"}"#).is_none());
}

#[test]
fn codex_exec_usage_is_final_and_missing_fields_stay_absent() {
    let line = r#"{"type":"turn.completed","usage":{"input_tokens":29716,"cached_input_tokens":20000,"output_tokens":147}}"#;
    let Some(UsageUpdate::Final(usage)) = parse_codex_usage(line) else {
        unreachable!("expected final usage");
    };
    assert_eq!(usage.input, Some(29_716));
    assert_eq!(usage.cached_input, Some(20_000));
    assert_eq!(usage.reasoning, None);
    assert!(parse_codex_usage(r#"{"type":"turn.completed"}"#).is_none());
}

#[test]
fn codex_app_server_usage_is_the_turn_delta_of_the_cumulative_total() {
    let update = |total_in: u64, last_in: u64| {
        format!(
            r#"{{"method":"thread/tokenUsage/updated","params":{{"threadId":"t","turnId":"u","tokenUsage":{{"total":{{"inputTokens":{total_in},"cachedInputTokens":{},"outputTokens":{},"reasoningOutputTokens":0,"totalTokens":0}},"last":{{"inputTokens":{last_in},"cachedInputTokens":100,"outputTokens":10,"reasoningOutputTokens":0,"totalTokens":0}}}}}}}}"#,
            total_in / 2,
            total_in / 10
        )
    };
    let mut tracker = TurnTracker::start(true, None, None);
    // A resumed thread already used 10_000 input tokens before this turn.
    for line in [update(11_000, 1_000), update(11_000, 1_000), update(12_500, 1_500)] {
        tracker.on_usage(parse_codex_usage(&line).expect("usage"));
    }
    let usage = tracker.usage().expect("usage");
    assert_eq!(usage.input, Some(2_500));
    assert_eq!(usage.output, Some(160));
    assert_eq!(usage.cached_input, Some(850));
}

#[test]
fn turn_tracker_emits_once_with_startup_reuse_and_model_fallback() {
    let mut tracker = TurnTracker::start(false, None, Some(Label::new("low")));
    std::thread::sleep(Duration::from_millis(5));
    tracker.on_output();
    tracker.on_usage(UsageUpdate::Final(TokenUsage {
        input: Some(100),
        output: Some(5),
        ..TokenUsage::default()
    }));
    let base = Attrs::new().label(Key::Agent, "claude_code");
    let record = tracker
        .finish(base.clone(), "completed", Some("claude-opus-5-5"))
        .expect("record");
    assert!(tracker.finish(base, "completed", None).is_none());
    assert_eq!(record.name, "llm.turn");
    assert_eq!(record.attrs.get(Key::Model), Some(&Value::Label(Label::new("claude-opus-5-5"))));
    assert_eq!(record.attrs.get(Key::Effort), Some(&Value::Label(Label::new("low"))));
    assert_eq!(record.attrs.get(Key::Reused), Some(&Value::Bool(false)));
    assert!(matches!(record.attrs.get(Key::StartupMs), Some(Value::U64(ms)) if *ms >= 5));
    assert_eq!(record.attrs.get(Key::InputTokens), Some(&Value::U64(100)));
    assert!(record.attrs.get(Key::CachedInputTokens).is_none());
}

#[test]
fn model_spec_labels_split_effort() {
    let (model, effort) = model_spec_labels("gpt-6.3-astra@low");
    assert_eq!(model.map(|l| l.as_str().to_string()).as_deref(), Some("gpt-6.3-astra"));
    assert_eq!(effort.map(|l| l.as_str().to_string()).as_deref(), Some("low"));
    assert_eq!(model_spec_labels("  "), (None, None));
    assert_eq!(model_spec_labels("sonnet").1, None);
}

#[test]
fn global_api_calls_never_panic_whether_or_not_a_sink_is_running() {
    event("test.noop", Attrs::new());
    record_span("test.noop", Duration::from_millis(1), Attrs::new());
    let mut guard = span("test.noop");
    guard.label(Key::Phase, "plan");
    drop(guard);
}

fn write_fixture(dir: &std::path::Path) {
    fs::create_dir_all(dir).expect("dir");
    let span = |name: &str, dur: u64, attrs: &str| {
        format!(r#"{{"v":1,"ts_ms":1000,"kind":"span","name":"{name}","dur_ms":{dur},"attrs":{{{attrs}}}}}"#)
    };
    let mut older = Vec::new();
    let mut newer = Vec::new();
    for (i, dur) in [100_u64, 200, 300, 400, 500, 600, 700, 800, 900, 1000].iter().enumerate() {
        let line = span(
            "llm.turn",
            *dur,
            r#""origin":"managed","agent":"codex","model":"gpt-6.3-astra","effort":"low","session":"h:00000000000000aa","pid":42,"startup_ms":50,"input_tokens":1000,"cached_input_tokens":800,"output_tokens":10,"reused":true"#,
        );
        if i < 5 { older.push(line) } else { newer.push(line) }
    }
    for run in ["h:0000000000000001", "h:0000000000000001", "h:0000000000000002"] {
        newer.push(span("orchestrator.phase", 50, &format!(r#""phase":"plan","agent":"codex","effort":"low","run":"{run}""#)));
    }
    for cache in ["hit", "hit", "shared", "miss"] {
        newer.push(span("verification.run", 10, &format!(r#""cache":"{cache}","passed":true"#)));
    }
    newer.push(span("llm.turn", 5, r#""origin":"direct","agent":"claude_code","model":"h:1234567890abcdef""#));
    newer.push(r#"{"v":1,"ts_ms":1000,"kind":"event","name":"bridge.request","attrs":{"route":"GET:/api/goals","count":10,"total_ms":300,"max_ms":400,"le_10ms":6,"le_50ms":3,"le_100ms":0,"le_250ms":0,"le_1000ms":1,"gt_1000ms":0}}"#.to_string());
    newer.push("not json".to_string());
    fs::write(dir.join("events.1.jsonl"), older.join("\n")).expect("write");
    fs::write(dir.join("events.jsonl"), newer.join("\n")).expect("write");
}

#[test]
fn report_aggregates_rotated_files_into_percentiles_turns_cache_and_routes() {
    let dir = temp_dir("report");
    write_fixture(&dir);
    let records = report::read_records(&dir, 0);
    assert_eq!(records.len(), 19, "malformed lines are skipped");
    let summary = report::Summary::build(&records);
    let key = "origin=managed agent=codex model=gpt-6.3-astra effort=low";
    let turns = summary.turns.get(key).expect("turn group");
    assert_eq!(turns.duration.count(), 10);
    assert_eq!(turns.duration.percentile(50), Some(500));
    assert_eq!(turns.duration.percentile(90), Some(900));
    assert_eq!(turns.reused, 10);
    assert_eq!(turns.tokens.cache_permille(), Some(800));
    assert_eq!(summary.verification_reuse_permille(), Some(750));
    assert_eq!(summary.phases_per_run.percentile(90), Some(2));
    let route = summary.routes.get("GET:/api/goals").expect("route");
    assert_eq!(route.percentile_bound(50), Some(10));
    assert_eq!(route.percentile_bound(90), Some(50));
    assert_eq!(route.percentile_bound(99), Some(1000));
    let text = summary.render_text();
    assert!(text.contains("verification cache reuse (hit+shared): 75.0%"), "{text}");
    assert!(report::read_records(&dir, 2000).is_empty(), "--since filters by timestamp");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn consent_defaults_off_and_turning_off_forgets_the_install_id() {
    let dir = temp_dir("consent");
    assert!(!telemetry::load_consent(&dir).enabled);
    let on = telemetry::set_consent(&dir, true).expect("on");
    assert!(on.enabled);
    assert_eq!(on.install_id.len(), 32);
    assert_eq!(telemetry::set_consent(&dir, true).expect("on again").install_id, on.install_id);
    let off = telemetry::set_consent(&dir, false).expect("off");
    assert!(!off.enabled && off.install_id.is_empty());
    assert_eq!(telemetry::load_consent(&dir), off);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_keeps_only_schema_fields_drops_small_groups_and_never_sends() {
    let dir = temp_dir("export");
    write_fixture(&dir);
    let summary = report::Summary::build(&report::read_records(&dir, 0));
    let consent = telemetry::Consent { enabled: true, install_id: "ab".repeat(16), updated_ms: 0 };
    let payload = telemetry::build_export(&summary, &consent);
    let text = payload.to_json_string();
    for forbidden in ["session", "\"pid\"", "\"run\"", "h:", "route", "/api/"] {
        assert!(!text.contains(forbidden), "{forbidden} leaked: {text}");
    }
    let spans = payload.get("spans").and_then(JsonValue::as_array).expect("spans");
    assert!(spans.iter().all(|s| s.get("count").and_then(JsonValue::as_u64).unwrap_or(0) >= telemetry::MIN_GROUP_SIZE));
    assert!(spans.iter().any(|s| s.pointer("/dims/model").and_then(JsonValue::as_str) == Some("gpt-6.3-astra")));
    assert!(
        !spans.iter().any(|s| s.pointer("/dims/agent").and_then(JsonValue::as_str) == Some("claude_code")),
        "the single direct turn is below the minimum group size"
    );
    assert_eq!(payload.get("verification_reuse_permille").and_then(JsonValue::as_u64), Some(750));
    assert!(telemetry::preview(&summary, &consent).contains("nothing leaves this machine"));
    assert!(telemetry::send(&payload, &consent).is_err());
    let off = telemetry::Consent { enabled: false, install_id: String::new(), updated_ms: 0 };
    assert_eq!(telemetry::send(&payload, &off), Err("telemetry consent is off".to_string()));
    let _ = fs::remove_dir_all(&dir);
}
