//! Bridge HTTP routes for project-scoped resident monitoring (#94, #133).

use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::json::{JsonObjectBuilder, JsonValue};
use agent_kanban_core::lock_or_recover;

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
            ("POST", "/api/resident/pause") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let Some(paused) = parsed.get("paused").and_then(JsonValue::as_bool) else {
                    return Some(
                        r#"{"status":"error","error":"paused (boolean) が必要です"}"#.to_string(),
                    );
                };
                let chiasma_home = state.chiasma_home_dir();
                let mut mgr = lock_or_recover(&state.resident_agent);
                mgr.runtime.global_paused = paused;
                if let Err(e) = mgr.runtime.save(&chiasma_home) {
                    return Some(
                        JsonObjectBuilder::new()
                            .str("status", "error")
                            .str("error", &e)
                            .build_string(),
                    );
                }
                JsonObjectBuilder::new()
                    .str("status", "ok")
                    .bool_val("paused", paused)
                    .build_string()
            }
            ("GET", "/api/resident/attention") => {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.build_attention_json()
            }
            _ => return None,
        })
    }
}
