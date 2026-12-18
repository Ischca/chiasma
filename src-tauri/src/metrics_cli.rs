//! `agent-kanban-desktop --metrics <command>` (`bun run metrics <command>`): read-only views of the
//! local metrics plus the opt-in consent switch. Runs without starting the bridge.

use agent_kanban_core::metrics::{report, telemetry, unix_ms};
use std::path::Path;

pub const USAGE: &str = "usage: --metrics <command>
  report [--since 24h|7d|90m] [--json]   stage medians / p90, LLM turns, cache effect
  export-preview [--since 7d]            exactly what opt-in telemetry would send (nothing is sent)
  consent [status|on|off]                opt-in telemetry consent (default: off)";

/// Parses `90m`, `24h` or `7d` into milliseconds.
fn parse_since(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let split = raw.len().checked_sub(1)?;
    let (num, unit) = raw.split_at(split);
    let value: u64 = num.parse().ok()?;
    let unit_ms = match unit {
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    value.checked_mul(unit_ms)
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn since_ms(args: &[String], default_window: Option<&str>) -> Result<u64, String> {
    match flag_value(args, "--since").or(default_window) {
        None => Ok(0),
        Some(raw) => parse_since(raw)
            .map(|window| unix_ms().saturating_sub(window))
            .ok_or_else(|| format!("invalid --since value: {raw} (use e.g. 90m, 24h, 7d)")),
    }
}

fn consent_command(args: &[String], dir: &Path) -> Result<String, String> {
    let consent = match args.get(1).map(String::as_str) {
        None | Some("status") => telemetry::load_consent(dir),
        Some("on") => telemetry::set_consent(dir, true)?,
        Some("off") => telemetry::set_consent(dir, false)?,
        Some(other) => return Err(format!("unknown consent value: {other}\n{USAGE}")),
    };
    Ok(format!(
        "Telemetry consent: {}\nSending: not implemented (nothing leaves this machine)\n",
        if consent.enabled { "on" } else { "off" }
    ))
}

/// Runs one metrics command and returns its stdout text.
///
/// # Errors
/// Returns usage or validation errors as text.
pub fn run(args: &[String], dir: &Path) -> Result<String, String> {
    match args.first().map(String::as_str) {
        Some("report") => {
            let records = report::read_records(dir, since_ms(args, None)?);
            let summary = report::Summary::build(&records);
            if args.iter().any(|a| a == "--json") {
                Ok(format!("{}\n", summary.to_json().to_json_string()))
            } else {
                Ok(summary.render_text())
            }
        }
        Some("export-preview") => {
            let records = report::read_records(dir, since_ms(args, Some("7d"))?);
            let summary = report::Summary::build(&records);
            Ok(telemetry::preview(&summary, &telemetry::load_consent(dir)))
        }
        Some("consent") => consent_command(args, dir),
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(xs: &[&str]) -> Vec<String> {
        xs.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn since_accepts_minutes_hours_days_and_rejects_others() {
        assert_eq!(parse_since("90m"), Some(5_400_000));
        assert_eq!(parse_since("24h"), Some(86_400_000));
        assert_eq!(parse_since("7d"), Some(604_800_000));
        assert_eq!(parse_since("7w"), None);
        assert_eq!(parse_since(""), None);
        assert!(run(&args(&["report", "--since", "soon"]), Path::new("/nonexistent")).is_err());
    }

    #[test]
    fn unknown_commands_print_usage_and_empty_dirs_report_no_data() {
        assert_eq!(run(&args(&[]), Path::new("/nonexistent")), Err(USAGE.to_string()));
        let text = run(&args(&["report"]), Path::new("/nonexistent")).unwrap();
        assert!(text.contains("0 records"));
    }
}
