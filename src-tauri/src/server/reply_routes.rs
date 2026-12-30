use super::LocalBridgeServer;
use crate::cli_llm::{CliLlmError, CliLlmRequest};
use crate::reply_polish_cache::{self as cache, PolishEntry};
use crate::{now_epoch_secs, DesktopAppState};
use agent_kanban_core::json::{escape_json_str, JsonValue};
use std::time::{Duration, Instant};

const MAX_PROMPT_BYTES: usize = 60_000;
const MAX_LOOKUP_KEYS: usize = 200;
const DEFAULT_TIMEOUT_SECS: u64 = 120;

const INVALID_REQUEST: &str = r#"{"status":"error","error":"invalid_request"}"#;

fn str_field<'a>(v: &'a JsonValue, key: &str) -> &'a str {
    v.get(key).and_then(JsonValue::as_str).unwrap_or("")
}

fn error_json(code: &str, model_id: &str, duration_ms: u128) -> String {
    format!(
        r#"{{"status":"error","error":"{}","model_id":"{}","duration_ms":{}}}"#,
        code,
        escape_json_str(model_id),
        duration_ms
    )
}

impl LocalBridgeServer {
    pub(super) fn route_reply(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        _raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("POST", "/api/reply/polish/run") => Self::reply_polish_run(state, body),
            ("POST", "/api/reply/polish/lookup") => Self::reply_polish_lookup(state, body),
            ("POST", "/api/reply/polish/store") => Self::reply_polish_store(state, body),
            ("POST", "/api/reply/polish/clear") => {
                let removed = cache::clear(&Self::reply_cache_path(state));
                format!(r#"{{"status":"ok","removed":{removed}}}"#)
            }
            _ => return None,
        })
    }

    fn reply_cache_path(state: &DesktopAppState) -> std::path::PathBuf {
        state.chiasma_home_dir().join(cache::CACHE_FILE_NAME)
    }

    fn reply_polish_run(state: &DesktopAppState, body: &str) -> String {
        let Ok(parsed) = JsonValue::parse(body) else {
            return INVALID_REQUEST.to_string();
        };
        let prompt = str_field(&parsed, "prompt");
        let system_prompt = str_field(&parsed, "system_prompt");
        if prompt.trim().is_empty() || prompt.len() + system_prompt.len() > MAX_PROMPT_BYTES {
            return INVALID_REQUEST.to_string();
        }
        let (default_model, default_effort) =
            state.resolve_role_model(crate::subagents::ModelRole::Lightweight);
        let pick = |key: &str, fallback: &str| {
            let v = str_field(&parsed, key).trim();
            if v.is_empty() { fallback.to_string() } else { v.to_string() }
        };
        let model_id = pick("model_id", &default_model);
        let effort = pick("effort", &default_effort);
        let timeout_secs = parsed
            .get("timeout_secs")
            .and_then(JsonValue::as_u64)
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .clamp(10, 180);
        let started = Instant::now();
        let result = state.invoke_cli_llm(&CliLlmRequest {
            model_id: &model_id,
            effort: &effort,
            prompt,
            system_prompt: Some(system_prompt).filter(|s| !s.is_empty()),
            cwd: None,
            timeout: Duration::from_secs(timeout_secs),
            idle_timeout: None,
            cancel_token: None,
            stream_activity: false,
            isolated: true,
        });
        Self::reply_run_response(result, &model_id, &effort, started.elapsed().as_millis())
    }

    fn reply_run_response(
        result: Result<String, CliLlmError>,
        model_id: &str,
        effort: &str,
        duration_ms: u128,
    ) -> String {
        match result {
            Ok(text) => format!(
                r#"{{"status":"ok","text":"{}","model_id":"{}","effort":"{}","duration_ms":{}}}"#,
                escape_json_str(&text),
                escape_json_str(model_id),
                escape_json_str(effort),
                duration_ms
            ),
            Err(e) => error_json(e.code(), model_id, duration_ms),
        }
    }

    fn reply_polish_lookup(state: &DesktopAppState, body: &str) -> String {
        let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
        let Some(arr) = parsed.get("keys").and_then(JsonValue::as_array) else {
            return INVALID_REQUEST.to_string();
        };
        if arr.len() > MAX_LOOKUP_KEYS {
            return INVALID_REQUEST.to_string();
        }
        let keys: Vec<String> = arr
            .iter()
            .filter_map(JsonValue::as_str)
            .map(str::to_string)
            .collect();
        let found = cache::lookup(&Self::reply_cache_path(state), &keys);
        let items: Vec<String> = found
            .iter()
            .map(|(k, e)| format!(r#""{}":{}"#, escape_json_str(k), cache::entry_json(e)))
            .collect();
        format!(r#"{{"status":"ok","entries":{{{}}}}}"#, items.join(","))
    }

    fn reply_polish_store(state: &DesktopAppState, body: &str) -> String {
        let Ok(parsed) = JsonValue::parse(body) else {
            return INVALID_REQUEST.to_string();
        };
        let entry = PolishEntry {
            text: str_field(&parsed, "text").to_string(),
            mode: str_field(&parsed, "mode").to_string(),
            lang: str_field(&parsed, "lang").to_string(),
            model_id: str_field(&parsed, "model_id").to_string(),
            saved_at: now_epoch_secs().saturating_mul(1000),
        };
        let key = str_field(&parsed, "key");
        if cache::store(&Self::reply_cache_path(state), key, entry) {
            r#"{"status":"ok"}"#.to_string()
        } else {
            INVALID_REQUEST.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_polish_run_rejects_empty_prompt() {
        let tmp = std::env::temp_dir().join(format!("chiasma-reply-route-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let state = DesktopAppState::new(&tmp.to_string_lossy());
        for body in [
            r#"{"system_prompt":"s","prompt":"  "}"#,
            r#"{"system_prompt":"s"}"#,
            "{bad",
        ] {
            let resp = LocalBridgeServer::route_request(&state, "POST", "/api/reply/polish/run", body);
            assert_eq!(resp, INVALID_REQUEST);
        }
        let big = format!(r#"{{"prompt":"{}"}}"#, "x".repeat(MAX_PROMPT_BYTES + 1));
        let resp = LocalBridgeServer::route_request(&state, "POST", "/api/reply/polish/run", &big);
        assert_eq!(resp, INVALID_REQUEST);
    }

    #[test]
    fn reply_run_response_maps_errors() {
        let r = LocalBridgeServer::reply_run_response(Err(CliLlmError::Timeout), "m", "e", 7);
        assert!(r.contains(r#""error":"timeout""#) && r.contains(r#""duration_ms":7"#));
    }
}
