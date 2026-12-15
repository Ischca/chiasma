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
            _ => return None,
        })
    }
}
