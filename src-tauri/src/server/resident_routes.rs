//! Bridge HTTP routes for project-scoped resident monitoring (#94, #133) and built-in Chia.

use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use agent_kanban_core::lock_or_recover;

fn handle_pause_toggle(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(paused) = parsed.get("paused").and_then(JsonValue::as_bool) else {
        return r#"{"status":"error","error":"paused (boolean) が必要です"}"#.to_string();
    };
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let all_projects = lock_or_recover(&state.project_registry).projects.clone();
    let mut mgr = lock_or_recover(&state.resident_agent);
    let changed = mgr.runtime.global_paused != paused;
    mgr.runtime.global_paused = paused;
    if changed {
        mgr.chia.record_pause_change(paused, now_epoch);
    }
    let runtime_projects = mgr.runtime.projects.clone();
    let attention_snapshot = mgr.attention_by_project.clone();
    let in_flight_snapshot = mgr.in_flight_projects.clone();
    mgr.chia.evaluate_cross_project(
        &all_projects,
        &runtime_projects,
        &attention_snapshot,
        &in_flight_snapshot,
        paused,
        now_epoch,
    );
    if let Err(e) = mgr.runtime.save(&chiasma_home) {
        return JsonObjectBuilder::new()
            .str("status", "error")
            .str("error", &e)
            .build_string();
    }
    let _ = mgr.chia.save(&chiasma_home);
    JsonObjectBuilder::new()
        .str("status", "ok")
        .bool_val("paused", paused)
        .build_string()
}

fn json_err(msg: &str) -> String {
    JsonObjectBuilder::new()
        .str("status", "error")
        .str("error", msg)
        .build_string()
}

fn handle_karte_upsert(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(cat_raw) = parsed.get("category").and_then(JsonValue::as_str) else {
        return json_err("category が必要です");
    };
    let Some(category) = crate::chia_karte::KarteCategory::parse(cat_raw) else {
        return json_err("無効な category です");
    };
    let topic = parsed.get("topic").and_then(JsonValue::as_str).unwrap_or("");
    let observation = parsed
        .get("observation")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let evidence_summary = parsed
        .get("evidenceSummary")
        .and_then(JsonValue::as_str)
        .unwrap_or("本人による明示的な登録");
    let guidance_strategy = parsed
        .get("guidanceStrategy")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let mut mgr = lock_or_recover(&state.resident_agent);
    match mgr.chia.karte.upsert_explicit_entry(
        category,
        topic,
        observation,
        evidence_summary,
        guidance_strategy,
        now_epoch,
    ) {
        Ok(entry) => {
            if let Err(e) = mgr.chia.karte.save(&chiasma_home) {
                return json_err(&e);
            }
            JsonObjectBuilder::new()
                .str("status", "ok")
                .val("entry", entry.to_json_value())
                .build_string()
        }
        Err(e) => json_err(&e),
    }
}

fn handle_karte_correct(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(id) = parsed.get("id").and_then(JsonValue::as_str) else {
        return json_err("id が必要です");
    };
    let category = match parsed.get("category").and_then(JsonValue::as_str) {
        Some(raw) => match crate::chia_karte::KarteCategory::parse(raw) {
            Some(c) => Some(c),
            None => return json_err("無効な category です"),
        },
        None => None,
    };
    let observation = parsed.get("observation").and_then(JsonValue::as_str);
    let guidance_strategy = parsed.get("guidanceStrategy").and_then(JsonValue::as_str);
    let confidence_percent = parsed.get("confidencePercent").and_then(JsonValue::as_u64);
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let mut mgr = lock_or_recover(&state.resident_agent);
    match mgr.chia.karte.correct_entry(
        id,
        category,
        observation,
        guidance_strategy,
        confidence_percent,
        now_epoch,
    ) {
        Ok(entry) => {
            if let Err(e) = mgr.chia.karte.save(&chiasma_home) {
                return json_err(&e);
            }
            JsonObjectBuilder::new()
                .str("status", "ok")
                .val("entry", entry.to_json_value())
                .build_string()
        }
        Err(e) => json_err(&e),
    }
}

fn handle_karte_delete(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let clear_all = parsed
        .get("clearAll")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let mut mgr = lock_or_recover(&state.resident_agent);
    if clear_all {
        mgr.chia.karte.clear_all(now_epoch);
    } else {
        let Some(id) = parsed.get("id").and_then(JsonValue::as_str) else {
            return json_err("id または clearAll が必要です");
        };
        if !mgr.chia.karte.delete_entry(id, now_epoch) {
            return json_err("対象のカルテ項目が見つかりません");
        }
    }
    if let Err(e) = mgr.chia.karte.save(&chiasma_home) {
        return json_err(&e);
    }
    JsonObjectBuilder::new().str("status", "ok").build_string()
}

fn handle_karte_learning(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(enabled) = parsed.get("enabled").and_then(JsonValue::as_bool) else {
        return json_err("enabled (boolean) が必要です");
    };
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let mut mgr = lock_or_recover(&state.resident_agent);
    mgr.chia.karte.learning_enabled = enabled;
    mgr.chia.karte.updated_at_epoch = now_epoch;
    if let Err(e) = mgr.chia.karte.save(&chiasma_home) {
        return json_err(&e);
    }
    JsonObjectBuilder::new()
        .str("status", "ok")
        .bool_val("learningEnabled", enabled)
        .build_string()
}

impl LocalBridgeServer {
    pub(super) fn route_resident(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        _raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("GET", "/api/resident/status") => {
                let projects = lock_or_recover(&state.project_registry).projects.clone();
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.build_status_json(&projects)
            }
            ("POST", "/api/resident/pause") | ("POST", "/api/chia/pause") => {
                handle_pause_toggle(state, body)
            }
            ("GET", "/api/resident/attention") => {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.build_attention_json()
            }
            ("GET", "/api/chia/status") => {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.build_status_json(mgr.runtime.global_paused)
            }
            ("GET", "/api/chia/history") => {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.build_history_json()
            }
            ("POST", "/api/chia/evaluate") => state.evaluate_chia_now(),
            ("GET", "/api/chia/karte") => {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.karte.build_json()
            }
            ("POST", "/api/chia/karte/entry") => handle_karte_upsert(state, body),
            ("POST", "/api/chia/karte/correct") => handle_karte_correct(state, body),
            ("POST", "/api/chia/karte/delete") => handle_karte_delete(state, body),
            ("POST", "/api/chia/karte/learning") => handle_karte_learning(state, body),
            _ => return None,
        })
    }
}
