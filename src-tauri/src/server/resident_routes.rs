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
    let real_harness_lessons = state.count_real_harness_lessons(&all_projects);
    let mut mgr = lock_or_recover(&state.resident_agent);
    let changed = mgr.set_global_paused(paused);
    // 実行記録の取得と停止を同じロックの下で確定し、実プロセスの終了は解放後に待つ。
    let sessions = if paused {
        mgr.chia.bots.begin_cancellation(None)
    } else {
        Vec::new()
    };
    if changed {
        mgr.chia.record_pause_change(paused, now_epoch);
    }
    let runtime_projects = mgr.runtime.projects.clone();
    let attention_snapshot = mgr.attention_by_project.clone();
    let in_flight_snapshot = mgr.in_flight_projects.clone();
    mgr.chia.evaluate_cross_project_with_lessons(
        &all_projects,
        &runtime_projects,
        &attention_snapshot,
        &in_flight_snapshot,
        real_harness_lessons,
        paused,
        now_epoch,
    );
    let saved = mgr.runtime.save(&chiasma_home);
    let _ = mgr.chia.save(&chiasma_home);
    drop(mgr);
    state.cancel_chia_bot_processes(&sessions);
    if let Err(e) = saved {
        return json_err(&e);
    }
    if !paused {
        state.reconcile_and_dispatch_chia_bots();
    }
    state.emit_chia_activity_update(if paused { "paused" } else { "resumed" });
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

fn handle_bots_delegate(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(project_id) = parsed.get("projectId").and_then(JsonValue::as_str) else {
        return json_err("projectId が必要です");
    };
    let Some(session_id) = parsed.get("sessionId").and_then(JsonValue::as_str) else {
        return json_err("sessionId が必要です");
    };
    let activation = match parsed.get("autoExecute") {
        None | Some(JsonValue::Bool(true)) => crate::chia_bots::Activation::Automatic,
        Some(JsonValue::Bool(false)) => crate::chia_bots::Activation::Held,
        _ => return json_err("autoExecute には真偽値を指定してください"),
    };
    let objective = parsed
        .get("objective")
        .and_then(JsonValue::as_str)
        .unwrap_or("作業の進行・確認");
    let engine_kind = parsed
        .get("engineKind")
        .and_then(JsonValue::as_str)
        .unwrap_or("orchestrator");
    let agent_override = match crate::chia_bots::read_agent_override(parsed.get("agent")) {
        Ok(agent) => agent,
        Err(reason) => return json_err(reason),
    };
    let worktree_path = parsed.get("worktreePath").and_then(JsonValue::as_str);
    let parent_depth = match parsed.get("parentDepth") {
        None => 0,
        Some(value) => {
            let Some(depth) = value.as_u64().and_then(|n| u8::try_from(n).ok()) else {
                return json_err("parentDepth は 0 から 255 の整数で指定してください");
            };
            depth
        }
    };

    let Some(proj) = lock_or_recover(&state.project_registry)
        .projects
        .iter()
        .find(|p| p.id == project_id)
        .cloned()
    else {
        return json_err("対象プロジェクトが見つかりません");
    };

    match state.plan_and_delegate_chia_bots(
        activation,
        &proj,
        session_id,
        objective,
        engine_kind,
        agent_override,
        worktree_path,
        parent_depth,
    ) {
        Ok((intent_summary, tasks)) => {
            let arr = {
                let mgr = lock_or_recover(&state.resident_agent);
                tasks
                    .iter()
                    .map(|t| mgr.chia.bots.task_response(t))
                    .collect()
            };
            JsonObjectBuilder::new()
                .str("status", "ok")
                .str("intentSummary", &intent_summary)
                .val("tasks", JsonValue::Array(arr))
                .build_string()
        }
        Err(e) => json_err(&e),
    }
}

fn bot_task_response(
    pool: &crate::chia_bots::ChiaBotPool,
    task: &crate::chia_bots::ChiaBotTask,
) -> String {
    let agg = pool.aggregated_summary_for_session(&task.project_id, &task.session_id);
    JsonObjectBuilder::new()
        .str("status", "ok")
        .val("task", pool.task_response(task))
        .str("aggregatedSummary", &agg)
        .build_string()
}

fn requested_bot_attempt(
    state: &DesktopAppState,
    task_id: &str,
    success: bool,
    attempt: Option<&JsonValue>,
) -> Option<crate::resident_agent::ChiaTaskTurn> {
    let mgr = lock_or_recover(&state.resident_agent);
    let pool = &mgr.chia.bots;
    let task = pool
        .tasks
        .iter()
        .find(|t| t.id == task_id && t.occupies_worker())?;
    // 旧クライアントからの成功通知も実プロセスで照合する。中断は同じ試行に限る。
    match attempt {
        None if success => {}
        Some(token) if pool.attempt_id(task) == Some(token.as_str()?) => {}
        _ => return None,
    }
    crate::resident_agent::ChiaTaskTurn::capture(&mgr, task.clone())
}

fn handle_bots_complete(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(task_id) = parsed.get("taskId").and_then(JsonValue::as_str) else {
        return json_err("taskId が必要です");
    };
    let success = parsed
        .get("success")
        .and_then(JsonValue::as_bool)
        .unwrap_or(true);
    let requested_summary = parsed
        .get("summary")
        .and_then(JsonValue::as_str)
        .unwrap_or("");

    // 照合が別の試行を起動することがある。通知を受け取った時点の実行にだけ適用する。
    let requested = requested_bot_attempt(state, task_id, success, parsed.get("attemptId"));
    if requested.is_some() {
        state.reconcile_and_dispatch_chia_bots();
    }
    let run = {
        let mgr = lock_or_recover(&state.resident_agent);
        let Some(existing) = mgr.chia.bots.tasks.iter().find(|t| t.id == task_id) else {
            return json_err("派生Botタスクが見つかりません");
        };
        if existing.status == "failed" && success {
            return json_err("失敗済みの派生Botタスクは完了扱いにできません");
        }
        if matches!(existing.status.as_str(), "completed" | "failed") {
            return bot_task_response(&mgr.chia.bots, existing);
        }
        let Some(run) = requested.filter(|run| run.current(&mgr)) else {
            return json_err("試行IDまたは実行状態が一致しません。タスク一覧を更新してください");
        };
        run
    };

    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let effective_summary = if success {
        match state.verify_real_completion_allowed(&run) {
            Ok(summary) if summary.trim().is_empty() => requested_summary.to_string(),
            Ok(summary) => summary,
            Err(e) => return json_err(&e),
        }
    } else {
        requested_summary.to_string()
    };

    let Some(mut mgr) = state.guard_chia_task(&run, None, now_epoch) else {
        return json_err("実行状態が変わったため古い通知を破棄しました");
    };
    let sessions = if success {
        Vec::new()
    } else {
        mgr.chia.bots.begin_cancellation(Some(&run.task.bot_id))
    };
    let response = mgr
        .chia
        .bots
        .complete_task(task_id, success, &effective_summary, now_epoch)
        .and_then(|task| {
            mgr.chia.save(&chiasma_home)?;
            Ok(bot_task_response(&mgr.chia.bots, &task))
        });
    drop(mgr);
    state.cancel_chia_bot_processes(&sessions);
    let result_json = match response {
        Ok(json) => json,
        Err(err) => return json_err(&err),
    };
    state.reconcile_and_dispatch_chia_bots();
    state.try_synthesize_completed_chia_plan(
        &run.task.project_id,
        &run.task.session_id,
        &run.task.effective_plan_key(),
    );
    result_json
}

fn handle_bots_control(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(bot_id) = parsed.get("botId").and_then(JsonValue::as_str) else {
        return json_err("botId が必要です");
    };
    let Some(action) = parsed.get("action").and_then(JsonValue::as_str) else {
        return json_err("action が必要です");
    };
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let mut mgr = lock_or_recover(&state.resident_agent);
    let sessions = if matches!(action, "pause" | "retire") {
        mgr.chia.bots.begin_cancellation(Some(bot_id))
    } else {
        Vec::new()
    };
    let result = mgr
        .chia
        .bots
        .control_bot(bot_id, action, now_epoch)
        .and_then(|bot| {
            mgr.chia.bots.save(&chiasma_home)?;
            Ok(bot)
        });
    drop(mgr);
    state.cancel_chia_bot_processes(&sessions);
    let resp = match result {
        Ok(bot) => JsonObjectBuilder::new()
            .str("status", "ok")
            .val("bot", bot.to_json_value())
            .build_string(),
        Err(e) => return json_err(&e),
    };
    if action == "resume" {
        state.reconcile_and_dispatch_chia_bots();
    }
    resp
}

fn handle_growth_rollback(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(policy_id) = parsed.get("policyId").and_then(JsonValue::as_str) else {
        return json_err("policyId が必要です");
    };
    let reason = parsed
        .get("reason")
        .and_then(JsonValue::as_str)
        .unwrap_or("手動撤回");
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let mut mgr = lock_or_recover(&state.resident_agent);
    if !mgr.chia.growth.manual_rollback(policy_id, reason, now_epoch) {
        return json_err("指定された判断方針が見つかりません");
    }
    mgr.chia.push_history(
        now_epoch,
        "policy_rollback",
        None,
        None,
        None,
        "rollback",
        &format!("判断方針 {policy_id} を撤回しました"),
        reason,
        "rolled_back",
    );
    if let Err(e) = mgr.chia.save(&chiasma_home) {
        return json_err(&e);
    }
    mgr.chia.growth.build_json()
}

fn handle_chia_appearance(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let reset = parsed
        .get("reset")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let chiasma_home = state.chiasma_home_dir();
    let mut mgr = lock_or_recover(&state.resident_agent);
    if reset {
        mgr.chia.appearance = crate::chia::ChiaAppearanceConfig::default();
    } else {
        let mut merged = JsonObjectBuilder::new()
            .str(
                "baseShape",
                parsed
                    .get("baseShape")
                    .and_then(JsonValue::as_str)
                    .unwrap_or(&mgr.chia.appearance.base_shape),
            )
            .str(
                "bgColor",
                parsed
                    .get("bgColor")
                    .and_then(JsonValue::as_str)
                    .unwrap_or(&mgr.chia.appearance.bg_color),
            )
            .str(
                "outfit",
                parsed
                    .get("outfit")
                    .and_then(JsonValue::as_str)
                    .unwrap_or(&mgr.chia.appearance.outfit),
            )
            .str(
                "accessory",
                parsed
                    .get("accessory")
                    .and_then(JsonValue::as_str)
                    .unwrap_or(&mgr.chia.appearance.accessory),
            )
            .build();
        mgr.chia.appearance = crate::chia::ChiaAppearanceConfig::from_json_value(&merged);
        let _ = &mut merged;
    }
    if let Err(e) = mgr.chia.save(&chiasma_home) {
        return json_err(&e);
    }
    JsonObjectBuilder::new()
        .str("status", "ok")
        .val("appearance", mgr.chia.appearance.to_json_value())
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
                let (model_spec, configured_effort) = state.resolve_chia_model_spec_details(None);
                let runs_snapshot = {
                    let mgr = lock_or_recover(&state.resident_agent);
                    mgr.tracked_autonomous_runs.clone()
                };
                let active_runs = state.collect_active_run_summaries(&runs_snapshot);
                let mgr = lock_or_recover(&state.resident_agent);
                let base_json = mgr.chia.build_status_json(mgr.runtime.global_paused);
                let activity_val = mgr.chia.build_activity_json_value_with_runs_and_delegation(
                    mgr.runtime.global_paused,
                    mgr.chia_evaluating,
                    mgr.is_chia_delegating(),
                    &mgr.in_flight_projects,
                    &active_runs,
                    mgr.active_delegation(),
                    crate::now_epoch_secs(),
                );
                if let Ok(JsonValue::Object(mut obj)) = JsonValue::parse(&base_json) {
                    let mut spec_obj = std::collections::BTreeMap::new();
                    spec_obj.insert("agent".to_string(), JsonValue::Str(model_spec.agent));
                    spec_obj.insert("model".to_string(), JsonValue::Str(model_spec.model));
                    spec_obj.insert("effort".to_string(), JsonValue::Str(model_spec.effort));
                    spec_obj.insert("configuredEffort".to_string(), JsonValue::Str(configured_effort));
                    obj.insert("modelSpec".to_string(), JsonValue::Object(spec_obj));
                    obj.insert("activity".to_string(), activity_val);
                    JsonValue::Object(obj).to_json_string()
                } else {
                    base_json
                }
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
            ("GET", "/api/chia/bots") => {
                let read_only = _raw_target
                    .split('?')
                    .nth(1)
                    .is_some_and(|q| q.split('&').any(|p| p == "read_only=1"));
                if !read_only {
                    state.reconcile_and_dispatch_chia_bots();
                }
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.bots.build_json()
            }
            ("POST", "/api/chia/bots/delegate") => {
                let res = handle_bots_delegate(state, body);
                state.emit_chia_activity_update("delegated");
                res
            }
            ("POST", "/api/chia/bots/complete") => {
                let res = handle_bots_complete(state, body);
                state.emit_chia_activity_update("bot_completed");
                res
            }
            ("POST", "/api/chia/bots/control") => {
                let res = handle_bots_control(state, body);
                state.emit_chia_activity_update("bot_controlled");
                res
            }
            ("GET", "/api/chia/growth") => {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.growth.build_json()
            }
            ("POST", "/api/chia/growth/rollback") => handle_growth_rollback(state, body),
            ("POST", "/api/chia/appearance") => handle_chia_appearance(state, body),
            _ => return None,
        })
    }
}
