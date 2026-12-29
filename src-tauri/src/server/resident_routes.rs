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

fn query_param(raw_target: &str, key: &str) -> Option<String> {
    let query = raw_target.split('?').nth(1)?;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == key && !v.trim().is_empty() {
            return Some(v.trim().to_string());
        }
    }
    None
}

fn build_project_operations_settings_json(proj: &crate::projects::ProjectRecord) -> String {
    let mut b = JsonObjectBuilder::new()
        .str("status", "ok")
        .str("projectId", &proj.id)
        .str("projectName", &proj.name)
        .bool_val("enabled", proj.resident_agent.enabled)
        .str("permission", proj.resident_agent.permission.as_str())
        .bool_val(
            "autoWorktreeReclaim",
            proj.resident_agent.auto_worktree_reclaim,
        )
        .val(
            "operationPermissions",
            proj.resident_agent.operation_permissions.to_json_value(),
        )
        .num_u64(
            "maxConcurrentAutoStarts",
            proj.resident_agent.max_concurrent_auto_starts as u64,
        );
    if let Some(ref cmd) = proj.resident_agent.production_deploy_command {
        b = b.str("productionDeployCommand", cmd);
    }
    b.build_string()
}

fn handle_operations_settings_get(state: &DesktopAppState, raw_target: &str) -> String {
    let Some(project_id) = query_param(raw_target, "projectId") else {
        return json_err("projectId が必要です");
    };
    let registry = lock_or_recover(&state.project_registry);
    let Some(proj) = registry.find_by_id(&project_id) else {
        return json_err("対象プロジェクトが見つかりません");
    };
    build_project_operations_settings_json(proj)
}

fn handle_operations_settings_post(state: &DesktopAppState, body: &str) -> String {
    use crate::projects::{ChiaActionPermission, ChiaOperationKind};
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(project_id) = parsed.get("projectId").and_then(JsonValue::as_str) else {
        return json_err("projectId が必要です");
    };
    let chiasma_home = state.chiasma_home_dir();
    let (out, enabled_deploy_now, proj_clone) = {
        let mut registry = lock_or_recover(&state.project_registry);
        let Some(proj) = registry.find_by_id_mut(project_id) else {
            return json_err("対象プロジェクトが見つかりません");
        };
        let was_deploy_denied = proj
            .resident_agent
            .operation_permissions
            .get(ChiaOperationKind::ProductionDeploy)
            == ChiaActionPermission::Deny;
        if let Err(e) = proj.resident_agent.apply_patch_json(&parsed) {
            return json_err(&e);
        }
        let is_deploy_enabled = proj
            .resident_agent
            .operation_permissions
            .get(ChiaOperationKind::ProductionDeploy)
            != ChiaActionPermission::Deny;
        let out = build_project_operations_settings_json(proj);
        let proj_clone = proj.clone();
        if let Err(e) = registry.save(&chiasma_home) {
            return json_err(&e);
        }
        (out, was_deploy_denied && is_deploy_enabled, proj_clone)
    };
    if enabled_deploy_now {
        crate::resident_agent::record_merged_prs_baseline_for_project(state, &proj_clone);
    }
    out
}

fn handle_operations_approve(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(approval_id) = parsed.get("approvalId").and_then(JsonValue::as_str) else {
        return json_err("approvalId が必要です");
    };
    let now_epoch = crate::now_epoch_secs();
    let runner = crate::chia_operations::RealChiaCommandRunner;
    let res = crate::resident_agent::approve_chia_operation_with_runner(
        state,
        approval_id,
        now_epoch,
        &runner,
        None,
    );
    state.emit_chia_activity_update("operation_approved");
    match res {
        Ok(item) => JsonObjectBuilder::new()
            .str("status", "ok")
            .val("approval", item.to_json_value())
            .build_string(),
        Err(e) => json_err(&e),
    }
}

fn handle_operations_reject(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(approval_id) = parsed.get("approvalId").and_then(JsonValue::as_str) else {
        return json_err("approvalId が必要です");
    };
    let reason = parsed
        .get("reason")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let mut mgr = lock_or_recover(&state.resident_agent);
    match mgr
        .chia
        .operations
        .reject_approval(approval_id, reason, now_epoch)
    {
        Ok(item) => {
            if let Err(e) = mgr.chia.save(&chiasma_home) {
                return json_err(&e);
            }
            drop(mgr);
            state.emit_chia_activity_update("operation_rejected");
            JsonObjectBuilder::new()
                .str("status", "ok")
                .val("approval", item.to_json_value())
                .build_string()
        }
        Err(e) => json_err(&e),
    }
}

fn handle_proposals_start(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(proposal_id) = parsed.get("proposalId").and_then(JsonValue::as_str) else {
        return json_err("proposalId が必要です");
    };
    let now_epoch = crate::now_epoch_secs();
    let res =
        crate::resident_agent::start_chia_proposal_with_launcher(state, proposal_id, now_epoch, None);
    state.emit_chia_activity_update("proposal_started");
    match res {
        Ok(item) => JsonObjectBuilder::new()
            .str("status", "ok")
            .val("proposal", item.to_json_value())
            .build_string(),
        Err(e) => json_err(&e),
    }
}

fn handle_proposals_dismiss(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let Some(proposal_id) = parsed.get("proposalId").and_then(JsonValue::as_str) else {
        return json_err("proposalId が必要です");
    };
    let reason = parsed
        .get("reason")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let now_epoch = crate::now_epoch_secs();
    let res = crate::resident_agent::dismiss_chia_proposal(state, proposal_id, reason, now_epoch);
    state.emit_chia_activity_update("proposal_dismissed");
    match res {
        Ok(item) => JsonObjectBuilder::new()
            .str("status", "ok")
            .val("proposal", item.to_json_value())
            .build_string(),
        Err(e) => json_err(&e),
    }
}

fn compute_state_runtime_summary(state: &DesktopAppState) -> crate::chia_chat::ChiaRuntimeSummary {
    if state.clear_stale_chia_llm_error_if_context_changed() {
        let chiasma_home = state.chiasma_home_dir();
        let mgr = lock_or_recover(&state.resident_agent);
        let _ = mgr.chia.save(&chiasma_home);
    }
    let projects = lock_or_recover(&state.project_registry).projects.clone();
    let mgr = lock_or_recover(&state.resident_agent);
    crate::chia_chat::compute_chia_runtime_summary(
        &projects,
        &mgr.runtime.projects,
        &mgr.chia.operations,
        mgr.chia.last_llm_error.as_ref(),
        mgr.runtime.global_paused,
        crate::now_epoch_secs(),
    )
}

fn handle_chia_chat_get(state: &DesktopAppState) -> String {
    let summary = compute_state_runtime_summary(state);
    let mgr = lock_or_recover(&state.resident_agent);
    let messages_arr = mgr
        .chia
        .chat
        .messages
        .iter()
        .map(crate::chia_chat::ChiaChatMessage::to_json_value)
        .collect();
    JsonObjectBuilder::new()
        .str("status", "ok")
        .val("messages", JsonValue::Array(messages_arr))
        .val("runtimeSummary", summary.to_json_value())
        .build_string()
}

fn handle_chia_chat_clear(state: &DesktopAppState) -> String {
    let chiasma_home = state.chiasma_home_dir();
    let mut mgr = lock_or_recover(&state.resident_agent);
    mgr.chia.chat.clear();
    if let Err(e) = mgr.chia.save(&chiasma_home) {
        return json_err(&e);
    }
    JsonObjectBuilder::new().str("status", "ok").build_string()
}

fn handle_chia_chat_post(state: &DesktopAppState, body: &str) -> String {
    let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
    let message = parsed
        .get("message")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .unwrap_or("");
    if message.is_empty() {
        return json_err("message が必要です");
    }
    let project_id_opt = parsed
        .get("projectId")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let chiasma_home = state.chiasma_home_dir();
    let now_epoch = crate::now_epoch_secs();
    let projects = lock_or_recover(&state.project_registry).projects.clone();
    let target_project = project_id_opt
        .as_deref()
        .and_then(|pid| projects.iter().find(|p| p.id == pid))
        .or_else(|| projects.iter().find(|p| !p.archived && p.resident_agent.enabled))
        .or_else(|| projects.iter().find(|p| !p.archived))
        .cloned();
    let (provider, _, model_id, _) = state.chia_effective_provider_context();
    let (summary, decision, candidates, history, ops, global_paused) = {
        let mut mgr = lock_or_recover(&state.resident_agent);
        mgr.chia.chat.push_message(crate::chia_chat::ChiaChatMessage {
            id: String::new(),
            role: "user".to_string(),
            content: message.to_string(),
            timestamp_epoch: now_epoch,
            provider: None,
            model_id: None,
            delegated_tasks: Vec::new(),
            llm_error: None,
        });
        let summary = crate::chia_chat::compute_chia_runtime_summary(
            &projects,
            &mgr.runtime.projects,
            &mgr.chia.operations,
            mgr.chia.last_llm_error.as_ref(),
            mgr.runtime.global_paused,
            now_epoch,
        );
        let _ = mgr.chia.save(&chiasma_home);
        (
            summary,
            mgr.chia.decision.clone(),
            mgr.chia.candidates.clone(),
            mgr.chia.history.clone(),
            mgr.chia.operations.clone(),
            mgr.runtime.global_paused,
        )
    };

    let assistant_msg = crate::chia_chat::execute_chia_chat_llm_and_intent(
        message,
        target_project.as_ref(),
        &summary,
        &decision,
        &candidates,
        &projects,
        &history,
        &ops,
        &provider,
        &model_id,
        global_paused,
        now_epoch,
        |prompt, system_prompt| state.invoke_chia_llm_detailed(prompt, system_prompt),
        |proj, objective| {
            let sid = format!("chia-chat-{}", proj.id);
            state
                .plan_and_delegate_chia_bots(
                    crate::chia_bots::Activation::Automatic,
                    proj,
                    &sid,
                    objective,
                    "orchestrator",
                    None,
                    proj.primary_repo_path.as_deref(),
                    0,
                )
                .map(|(_, tasks)| tasks.into_iter().map(|t| t.id).collect())
        },
    );

    finalize_chia_chat_reply(state, &chiasma_home, assistant_msg, summary)
}

fn finalize_chia_chat_reply(
    state: &DesktopAppState,
    chiasma_home: &std::path::Path,
    assistant_msg: crate::chia_chat::ChiaChatMessage,
    summary: crate::chia_chat::ChiaRuntimeSummary,
) -> String {
    let (reply_msg, messages_arr, cleared_error) = {
        let mut mgr = lock_or_recover(&state.resident_agent);
        let cleared = if assistant_msg.llm_error.is_none() && mgr.chia.last_llm_error.is_some() {
            mgr.chia.last_llm_error = None;
            true
        } else {
            false
        };
        let saved_reply = mgr.chia.chat.push_message(assistant_msg);
        let arr: Vec<JsonValue> = mgr
            .chia
            .chat
            .messages
            .iter()
            .map(crate::chia_chat::ChiaChatMessage::to_json_value)
            .collect();
        let _ = mgr.chia.save(chiasma_home);
        (saved_reply, arr, cleared)
    };
    let updated_summary = if cleared_error {
        compute_state_runtime_summary(state)
    } else {
        summary
    };
    state.emit_chia_activity_update("chat_replied");
    JsonObjectBuilder::new()
        .str("status", "ok")
        .val("message", reply_msg.to_json_value())
        .val("messages", JsonValue::Array(messages_arr))
        .val("runtimeSummary", updated_summary.to_json_value())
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
                let runtime_summary = compute_state_runtime_summary(state);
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
                    obj.insert("runtimeSummary".to_string(), runtime_summary.to_json_value());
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
            ("POST", "/api/chia/cancel") => state.cancel_chia_evaluation(),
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
            ("GET", "/api/chia/operations") => {
                let mgr = lock_or_recover(&state.resident_agent);
                mgr.chia.operations.build_json()
            }
            ("POST", "/api/chia/operations/approve") => handle_operations_approve(state, body),
            ("POST", "/api/chia/operations/reject") => handle_operations_reject(state, body),
            ("POST", "/api/chia/proposals/start") => handle_proposals_start(state, body),
            ("POST", "/api/chia/proposals/dismiss") => handle_proposals_dismiss(state, body),
            ("GET", "/api/chia/operations/settings") => {
                handle_operations_settings_get(state, _raw_target)
            }
            ("POST", "/api/chia/operations/settings") => {
                handle_operations_settings_post(state, body)
            }
            ("GET", "/api/chia/chat") => handle_chia_chat_get(state),
            ("POST", "/api/chia/chat") => handle_chia_chat_post(state, body),
            ("POST", "/api/chia/chat/clear") => handle_chia_chat_clear(state),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finalize_chia_chat_reply_clears_last_llm_error_on_success() {
        let tmp = std::env::temp_dir().join(format!("chia-chat-clear-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let state = DesktopAppState::with_workspace_override(&tmp.to_string_lossy(), true);
        let chiasma_home = state.chiasma_home_dir();
        {
            let mut mgr = lock_or_recover(&state.resident_agent);
            mgr.chia.last_llm_error = Some(crate::chia::ChiaLlmErrorInfo {
                code: "timeout".to_string(),
                kind_label: "推論タイムアウト".to_string(),
                provider: "antigravity".to_string(),
                provider_label: "Antigravity".to_string(),
                account_id: String::new(),
                model_id: "gemini-4-carbon-high".to_string(),
                reason: "timeout".to_string(),
                recovery_action: "retry".to_string(),
                auth_required: false,
                occurred_at_epoch: 100,
                source: "evaluation".to_string(),
                target_project_id: None,
                target_project_name: None,
                target_session_id: None,
                target_title: None,
            });
        }
        let prev_summary = compute_state_runtime_summary(&state);
        let ok_msg = crate::chia_chat::ChiaChatMessage {
            id: String::new(),
            role: "assistant".to_string(),
            content: "了解しました".to_string(),
            timestamp_epoch: 110,
            provider: Some("antigravity".to_string()),
            model_id: Some("gemini-4-carbon-high".to_string()),
            delegated_tasks: Vec::new(),
            llm_error: None,
        };
        let resp = finalize_chia_chat_reply(&state, &chiasma_home, ok_msg, prev_summary);
        assert!(lock_or_recover(&state.resident_agent).chia.last_llm_error.is_none());
        let parsed = JsonValue::parse(&resp).expect("valid json");
        let reasons = parsed
            .get("runtimeSummary")
            .and_then(|s| s.get("inactiveReasons"))
            .and_then(JsonValue::as_array)
            .unwrap_or(&[]);
        assert!(!reasons.iter().any(|r| r.as_str() == Some("llm_error")));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
