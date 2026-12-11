use crate::{format_unix_secs_iso8601_utc, json::JsonValue, models::StructuredSessionEvent};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_ROLLOUT_LINE_BYTES: usize = 16 * 1024 * 1024;

pub(crate) struct CodexSubagentRollouts {
    root: PathBuf,
    since: SystemTime,
    last_poll: Option<Instant>,
    observed_exit: bool,
    inspected: HashSet<PathBuf>,
    children: HashMap<PathBuf, ChildRollout>,
}

struct ChildRollout {
    id: String,
    turn: String,
    root_turn: String,
    cursor: u64,
    commands: HashMap<String, bool>,
}

impl CodexSubagentRollouts {
    /// 起動する子プロセスに渡す環境（`extra_env` の `CODEX_HOME`）を優先して rollout を読む。
    /// 渡されていなければプロセス環境、それも無ければ `$HOME/.codex`。
    pub(crate) fn for_launch_env(extra_env: &[(String, String)]) -> Option<Self> {
        let launch_home = extra_env
            .iter()
            .rev()
            .find(|(k, v)| k == "CODEX_HOME" && !v.is_empty())
            .map(|(_, v)| PathBuf::from(v));
        let home = launch_home
            .or_else(|| {
                std::env::var_os("CODEX_HOME")
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")))?;
        Some(Self::from_sessions_root(home.join("sessions")))
    }

    pub(crate) fn from_sessions_root(root: PathBuf) -> Self {
        Self {
            root,
            since: SystemTime::now(),
            last_poll: None,
            observed_exit: false,
            inspected: HashSet::new(),
            children: HashMap::new(),
        }
    }

    // Codex v2 emits wait events without the child IDs in exec JSON. Use only
    // rollouts created for this turn with a matching v2 parent thread ID.
    pub(crate) fn poll(&mut self, parent: &str, finished: bool) -> Vec<StructuredSessionEvent> {
        if parent.len() != 36
            || !parent
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        {
            return Vec::new();
        }
        if self.observed_exit
            || (!finished
                && self
                    .last_poll
                    .is_some_and(|time| time.elapsed() < Duration::from_secs(1)))
        {
            return Vec::new();
        }
        self.observed_exit = finished;
        self.last_poll = Some(Instant::now());
        let cutoff = self
            .since
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let mut events = Vec::new();
        // The provider names directories in local time. Adjacent UTC days cover midnight.
        for delta in [-86_400, 0, 86_400] {
            let day = format_unix_secs_iso8601_utc(now + delta);
            let directory = self.root.join(day[..10].replace('-', "/"));
            let Ok(entries) = fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl")
                    || !entry.file_type().is_ok_and(|kind| kind.is_file())
                    || self.inspected.contains(&path)
                {
                    continue;
                }
                if entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .is_ok_and(|time| time + Duration::from_secs(1) < self.since)
                {
                    continue;
                }
                let Some((meta, cursor)) = read_rollout_meta(&path) else {
                    continue;
                };
                self.inspected.insert(path.clone());
                if field(&meta, "multi_agent_version") != "v2"
                    || field(&meta, "parent_thread_id") != parent
                    || parse_rfc3339_unix_secs(field(&meta, "timestamp"))
                        .is_none_or(|ts| ts < cutoff)
                {
                    continue;
                }
                let id = field(&meta, "id");
                if id.is_empty() {
                    continue;
                }
                let title = ["agent_path", "agent_nickname"]
                    .into_iter()
                    .map(|key| field(&meta, key))
                    .find(|value| !value.is_empty())
                    .unwrap_or(id);
                events.push(update(id, id, "running", title, "", None));
                self.children.insert(
                    path,
                    ChildRollout {
                        id: id.into(),
                        cursor,
                        turn: String::new(),
                        root_turn: String::new(),
                        commands: HashMap::new(),
                    },
                );
            }
        }
        for (path, child) in &mut self.children {
            child.read_updates(path, &mut events);
        }
        events
    }
}

#[expect(
    clippy::cognitive_complexity,
    reason = "レガシー関数：段階的リファクタリング対象"
)]
fn parse_rfc3339_unix_secs(ts: &str) -> Option<i64> {
    let b = ts.trim().as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let parse_u = |slice: &[u8]| std::str::from_utf8(slice).ok()?.parse::<i64>().ok();
    let year = parse_u(&b[0..4])?;
    let month = parse_u(&b[5..7])?;
    let day = parse_u(&b[8..10])?;
    let hour = parse_u(&b[11..13])?;
    let minute = parse_u(&b[14..16])?;
    let second = parse_u(&b[17..19])?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let mut pos = 19;
    if b.get(pos) == Some(&b'.') {
        pos += 1;
        while pos < b.len() && b[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    let offset_secs = match b.get(pos) {
        Some(b'Z' | b'z') if pos + 1 == b.len() => 0,
        Some(sign @ (b'+' | b'-')) => {
            let rest = &b[pos + 1..];
            let (oh, om) = if rest.len() == 5 && rest[2] == b':' {
                (parse_u(&rest[0..2])?, parse_u(&rest[3..5])?)
            } else if rest.len() == 4 {
                (parse_u(&rest[0..2])?, parse_u(&rest[2..4])?)
            } else {
                return None;
            };
            if oh > 23 || om > 59 {
                return None;
            }
            let mag = oh * 3600 + om * 60;
            if *sign == b'-' { -mag } else { mag }
        }
        _ => return None,
    };
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset_secs)
}

fn field<'a>(value: &'a JsonValue, key: &str) -> &'a str {
    value.get(key).and_then(JsonValue::as_str).unwrap_or("")
}

fn read_rollout_meta(path: &Path) -> Option<(JsonValue, u64)> {
    let file = File::open(path).ok()?;
    let mut line = Vec::new();
    let bytes = BufReader::new(file)
        .take(512 * 1024)
        .read_until(b'\n', &mut line)
        .ok()?;
    if !line.ends_with(b"\n") {
        return None;
    }
    let row = JsonValue::parse(std::str::from_utf8(&line).ok()?).ok()?;
    if field(&row, "type") != "session_meta" {
        return None;
    }
    Some((row.get("payload")?.clone(), bytes as u64))
}

fn update(
    id: &str,
    call_id: &str,
    status: &str,
    title: &str,
    result: &str,
    log: Option<StructuredSessionEvent>,
) -> StructuredSessionEvent {
    StructuredSessionEvent::SubagentUpdate {
        id: id.into(),
        call_id: call_id.into(),
        status: status.into(),
        prompt: title.into(),
        result: result.into(),
        log: log.map(Box::new),
    }
}

impl ChildRollout {
    fn read_updates(&mut self, path: &Path, events: &mut Vec<StructuredSessionEvent>) {
        let Ok(file) = File::open(path) else { return };
        let mut reader = BufReader::new(file);
        if reader.seek(SeekFrom::Start(self.cursor)).is_err() {
            return;
        }
        let mut line = Vec::new();
        loop {
            line.clear();
            let Ok(bytes) = reader
                .by_ref()
                .take(MAX_ROLLOUT_LINE_BYTES as u64)
                .read_until(b'\n', &mut line)
            else {
                break;
            };
            if bytes == 0 {
                break;
            }
            if !line.ends_with(b"\n") {
                if bytes == MAX_ROLLOUT_LINE_BYTES {
                    let mut extra = 0usize;
                    let mut found_nl = false;
                    let mut discard = Vec::new();
                    loop {
                        discard.clear();
                        let Ok(n) = reader
                            .by_ref()
                            .take(1024 * 1024)
                            .read_until(b'\n', &mut discard)
                        else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        extra += n;
                        if discard.ends_with(b"\n") {
                            found_nl = true;
                            break;
                        }
                        if n < 1024 * 1024 {
                            break;
                        }
                    }
                    if found_nl {
                        self.cursor += (bytes + extra) as u64;
                        continue;
                    }
                }
                break;
            }
            self.cursor += bytes as u64;
            let Ok(line) = std::str::from_utf8(&line) else {
                continue;
            };
            // Skip transcript and context rows. CommandExecution is also an event_msg.
            if !line.contains("\"event_msg\"") {
                continue;
            }
            if let Ok(row) = JsonValue::parse(line) {
                self.read_event(&row, events);
            }
        }
    }

    fn read_event(&mut self, row: &JsonValue, events: &mut Vec<StructuredSessionEvent>) {
        if field(row, "type") != "event_msg" {
            return;
        }
        let Some(payload) = row.get("payload") else {
            return;
        };
        let kind = field(payload, "type");
        let turn = field(payload, "turn_id");
        let root_turn = field(payload, "root_turn_id");
        if kind == "task_started" && !turn.is_empty() {
            if !root_turn.is_empty() && turn == root_turn {
                self.root_turn = turn.into();
                return;
            }
            self.turn = turn.into();
            self.commands.clear();
            events.push(update(&self.id, "", "running", "", "", None));
            return;
        }
        if self.turn.is_empty() {
            let can_adopt_turn = !turn.is_empty()
                && turn != self.root_turn
                && (root_turn.is_empty() || turn != root_turn)
                && matches!(
                    kind,
                    "exec_command_begin"
                        | "exec_command_end"
                        | "item_started"
                        | "item_completed"
                        | "agent_message"
                        | "error"
                        | "turn_failed"
                        | "task_complete"
                );
            if can_adopt_turn {
                self.turn = turn.into();
            } else {
                return;
            }
        } else if !turn.is_empty() && turn != self.turn {
            return;
        }
        match kind {
            "task_complete" => events.push(update(
                &self.id,
                "",
                "completed",
                "",
                field(payload, "last_agent_message"),
                None,
            )),
            "turn_aborted" => events.push(update(&self.id, "", "interrupted", "", "", None)),
            "agent_message" => {
                let text = ["message", "text"]
                    .into_iter()
                    .map(|k| field(payload, k))
                    .find(|v| !v.is_empty())
                    .unwrap_or("");
                if !text.is_empty() {
                    events.push(update(
                        &self.id,
                        "",
                        "",
                        "",
                        "",
                        Some(StructuredSessionEvent::AgentMessage { text: text.into() }),
                    ));
                }
            }
            "error" | "turn_failed" => {
                let err_msg = ["message", "error"]
                    .into_iter()
                    .map(|k| field(payload, k))
                    .find(|v| !v.is_empty())
                    .or_else(|| payload.pointer("/error/message").and_then(JsonValue::as_str))
                    .filter(|v| !v.is_empty())
                    .unwrap_or("failed");
                events.push(update(
                    &self.id,
                    "",
                    "failed",
                    "",
                    err_msg,
                    Some(StructuredSessionEvent::TurnFailed {
                        error: err_msg.into(),
                    }),
                ));
            }
            "exec_command_begin" | "exec_command_end" => {
                self.read_command(
                    payload,
                    field(payload, "call_id"),
                    kind == "exec_command_end",
                    events,
                );
            }
            "item_started" | "item_completed" => {
                if let Some(item) = payload
                    .get("item")
                    .filter(|item| field(item, "type") == "CommandExecution")
                {
                    self.read_command(item, field(item, "id"), kind == "item_completed", events);
                }
            }
            _ => {}
        }
    }

    fn read_command(
        &mut self,
        command: &JsonValue,
        id: &str,
        completed: bool,
        events: &mut Vec<StructuredSessionEvent>,
    ) {
        if id.is_empty() {
            return;
        }
        let previous = self.commands.get(id).copied();
        if previous.is_none() {
            let input_summary = match command.get("command") {
                Some(val) => match val.as_array() {
                    Some(arr) => arr
                        .iter()
                        .filter_map(JsonValue::as_str)
                        .collect::<Vec<_>>()
                        .join(" "),
                    None => val.as_str().unwrap_or("").to_string(),
                },
                None => String::new(),
            };
            events.push(update(
                &self.id,
                "",
                "",
                "",
                "",
                Some(StructuredSessionEvent::ToolCall {
                    id: id.into(),
                    tool_name: "command_execution".into(),
                    input_summary: crate::truncate_utf8_bytes(&input_summary, 400).to_string(),
                }),
            ));
        }
        if completed && previous != Some(true) {
            events.push(update(
                &self.id,
                "",
                "",
                "",
                "",
                Some(StructuredSessionEvent::ToolResult {
                    tool_use_id: id.into(),
                    output: crate::truncate_utf8_bytes(
                        field(command, "aggregated_output"),
                        16384,
                    )
                    .to_string(),
                    is_error: matches!(field(command, "status"), "failed" | "declined")
                        || command
                            .get("exit_code")
                            .and_then(JsonValue::as_i64)
                            .unwrap_or_default()
                            != 0,
                }),
            ));
        }
        self.commands
            .insert(id.into(), completed || previous == Some(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn rollouts_follow_the_launch_codex_home_over_the_process_environment() {
        let env = vec![
            ("CODEX_HOME".to_string(), "/old".to_string()),
            ("CODEX_HOME".to_string(), "/acct/codex".to_string()),
        ];
        let rollouts = CodexSubagentRollouts::for_launch_env(&env).unwrap();
        assert_eq!(rollouts.root, PathBuf::from("/acct/codex/sessions"));
    }

    #[test]
    fn polls_only_new_children_of_the_active_codex_thread() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root =
            std::env::temp_dir().join(format!("chiasma-codex-rollouts-{}", stamp.as_nanos()));
        let now = format_unix_secs_iso8601_utc(stamp.as_secs() as i64);
        let directory = root.join(now[..10].replace('-', "/"));
        fs::create_dir_all(&directory).unwrap();
        let parent = "25252525-a792-7e02-b93a-a18a21a09cab";
        let mut watcher = CodexSubagentRollouts {
            root: root.clone(),
            since: UNIX_EPOCH + stamp - Duration::from_secs(1),
            last_poll: None,
            observed_exit: false,
            inspected: HashSet::new(),
            children: HashMap::new(),
        };
        let record = |id, parent_id| {
            format!(
                r#"{{"type":"session_meta","payload":{{"id":"{id}","parent_thread_id":"{parent_id}","timestamp":"{now}","agent_path":"/root/verify","multi_agent_version":"v2"}}}}"#
            )
        };
        fs::write(
            directory.join("unrelated.jsonl"),
            format!("{}\n", record("foreign", "other")),
        )
        .unwrap();
        let child_path = directory.join("child.jsonl");
        fs::write(&child_path, format!("{}\n{}\n", record("child-id", parent),
            [
                r#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"parent-turn","root_turn_id":"parent-turn"}}"#,
                r#"{"type":"event_msg","payload":{"type":"task_complete","turn_id":"parent-turn","last_agent_message":"inherited"}}"#,
                r#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"child-turn","root_turn_id":"parent-turn"}}"#,
                r#"{"type":"event_msg","payload":{"type":"exec_command_begin","turn_id":"child-turn","call_id":"cmd","command":["pwd"]}}"#,
                r#"{"type":"event_msg","payload":{"type":"item_started","turn_id":"child-turn","item":{"type":"CommandExecution","id":"cmd","command":["pwd"]}}}"#,
                r#"{"type":"event_msg","payload":{"type":"exec_command_end","turn_id":"child-turn","call_id":"cmd","aggregated_output":"/tmp","exit_code":0}}"#,
                r#"{"type":"event_msg","payload":{"type":"item_completed","turn_id":"child-turn","item":{"type":"CommandExecution","id":"cmd","command":["pwd"],"aggregated_output":"/tmp","exit_code":0,"status":"completed"}}}"#,
                r#"{"type":"event_msg","payload":{"type":"item_completed","turn_id":"child-turn","item":{"type":"CommandExecution","id":"exec-child","command":["cat","fixture"],"aggregated_output":"missing fixture","exit_code":1,"status":"failed"}}}"#,
                r#"{"type":"event_msg","payload":{"type":"exec_command_begin","turn_id":"child-turn","call_id":"split","command":["git","status","--short"]}}"#,
            ].join("\n")
        )).unwrap();
        let tool_call = |id: &str, command: &str| {
            update(
                "child-id",
                "",
                "",
                "",
                "",
                Some(StructuredSessionEvent::ToolCall {
                    id: id.into(),
                    tool_name: "command_execution".into(),
                    input_summary: command.into(),
                }),
            )
        };
        let tool_result = |id: &str, output: &str, is_error| {
            update(
                "child-id",
                "",
                "",
                "",
                "",
                Some(StructuredSessionEvent::ToolResult {
                    tool_use_id: id.into(),
                    output: output.into(),
                    is_error,
                }),
            )
        };
        assert_eq!(
            watcher.poll(parent, false),
            [
                update("child-id", "child-id", "running", "/root/verify", "", None),
                update("child-id", "", "running", "", "", None),
                tool_call("cmd", "pwd"),
                tool_result("cmd", "/tmp", false),
                tool_call("exec-child", "cat fixture"),
                tool_result("exec-child", "missing fixture", true),
                tool_call("split", "git status --short"),
            ],
        );

        let mut child = fs::OpenOptions::new()
            .append(true)
            .open(&child_path)
            .unwrap();
        for row in [
            r#"{"type":"event_msg","payload":{"type":"item_completed","turn_id":"child-turn","item":{"type":"CommandExecution","id":"split","command":["git","status","--short"],"aggregated_output":" M source.rs\n?? fixture\n","exit_code":0,"status":"completed"}}}"#,
            r#"{"type":"event_msg","payload":{"type":"exec_command_end","turn_id":"child-turn","call_id":"split","aggregated_output":" M source.rs\n?? fixture\n","exit_code":0}}"#,
            r#"{"type":"event_msg","payload":{"type":"task_complete","turn_id":"child-turn","last_agent_message":"verified"}}"#,
        ] {
            writeln!(child, "{row}").unwrap();
        }
        assert_eq!(
            watcher.poll(parent, true),
            [
                tool_result("split", " M source.rs\n?? fixture\n", false),
                update("child-id", "", "completed", "", "verified", None),
            ],
        );
        assert!(watcher.poll(parent, true).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_rfc3339_offsets_and_preserves_cursor_on_incomplete_long_line() {
        assert_eq!(
            parse_rfc3339_unix_secs("2026-11-19T07:50:02-05:00"),
            Some(1_795_092_602)
        );
        assert_eq!(
            parse_rfc3339_unix_secs("2026-11-19T21:50:02+09:00"),
            Some(1_795_092_602)
        );

        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!("chiasma-codex-cursor-{}", stamp.as_nanos()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("partial.jsonl");
        let long_partial = "x".repeat(1024 * 1024 + 32);
        fs::write(&path, &long_partial).unwrap();
        let mut child = ChildRollout {
            id: "c1".into(),
            turn: String::new(),
            root_turn: String::new(),
            cursor: 0,
            commands: HashMap::new(),
        };
        let mut events = Vec::new();
        child.read_updates(&path, &mut events);
        assert_eq!(child.cursor, 0, "incomplete >1MiB line without newline must not advance cursor");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn handles_oversized_lines_missing_root_turn_string_commands_and_failures() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!("chiasma-codex-edge-{}", stamp.as_nanos()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("child.jsonl");
        let big_output = "a".repeat(1024 * 1024 + 256);
        let rows = [
            r#"{"type":"event_msg","payload":{"type":"exec_command_begin","turn_id":"t1","call_id":"c-str","command":"git status"}}"#.to_string(),
            r#"{"type":"event_msg","payload":{"type":"agent_message","turn_id":"t1","message":"working on it"}}"#.to_string(),
            format!(r#"{{"type":"event_msg","payload":{{"type":"exec_command_end","turn_id":"t1","call_id":"c-str","aggregated_output":"{big_output}","exit_code":0}}}}"#),
            r#"{"type":"event_msg","payload":{"type":"turn_failed","turn_id":"t1","message":"subagent crashed"}}"#.to_string(),
        ];
        fs::write(&path, format!("{}\n", rows.join("\n"))).unwrap();
        let mut child = ChildRollout {
            id: "c-edge".into(),
            turn: String::new(),
            root_turn: String::new(),
            cursor: 0,
            commands: HashMap::new(),
        };
        let mut events = Vec::new();
        child.read_updates(&path, &mut events);
        assert_eq!(events.len(), 4);
        assert!(matches!(
            &events[0],
            StructuredSessionEvent::SubagentUpdate { log: Some(log), .. }
                if matches!(log.as_ref(), StructuredSessionEvent::ToolCall { id, input_summary, .. } if id == "c-str" && input_summary == "git status")
        ));
        assert!(matches!(
            &events[1],
            StructuredSessionEvent::SubagentUpdate { log: Some(log), .. }
                if matches!(log.as_ref(), StructuredSessionEvent::AgentMessage { text } if text == "working on it")
        ));
        assert!(matches!(
            &events[2],
            StructuredSessionEvent::SubagentUpdate { log: Some(log), .. }
                if matches!(log.as_ref(), StructuredSessionEvent::ToolResult { tool_use_id, output, is_error: false } if tool_use_id == "c-str" && output.len() == 16384)
        ));
        assert!(matches!(
            &events[3],
            StructuredSessionEvent::SubagentUpdate { status, result, log: Some(log), .. }
                if status == "failed" && result == "subagent crashed" && matches!(log.as_ref(), StructuredSessionEvent::TurnFailed { error } if error == "subagent crashed")
        ));
        fs::remove_dir_all(root).unwrap();
    }
}
