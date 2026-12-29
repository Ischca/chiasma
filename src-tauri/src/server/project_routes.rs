use super::LocalBridgeServer;
use crate::{
    projects::{
        create_project_directory, delete_project_archive_item, project_summary_json,
        read_project_archives, restore_project_archive_item, ProjectKnowledgeItem, ProjectRecord,
        ProjectRegistryStore, SpaceRecord,
    },
    DesktopAppState,
};
use agent_kanban_core::{
    json::{escape_json_str, JsonValue},
    lock_or_recover,
};
use std::path::Path;

impl LocalBridgeServer {
    pub(super) fn build_projects_payload_json(state: &DesktopAppState) -> String {
        let activity = state.get_projects_activity();
        let chiasma_home = state.chiasma_home_dir();
        let mut registry = lock_or_recover(&state.project_registry);
        if registry.prune_ephemeral_projects(&chiasma_home) {
            let _ = registry.save(&chiasma_home);
        }

        let spaces_json: Vec<String> = {
            let mut sorted = registry.spaces.clone();
            sorted.sort_by_key(|s| s.sort_order);
            sorted
                .iter()
                .map(|sp| {
                    let sp_act = activity.iter().filter(|a| a.space_id == sp.id);
                    let running_total: u32 = sp_act.clone().map(|a| a.running_count).sum();
                    let awaiting_total: u32 = sp_act.map(|a| a.awaiting_approval_count).sum();
                    let mut val = sp.to_json_value();
                    if let JsonValue::Object(ref mut obj) = val {
                        obj.insert(
                            "runningCount".to_string(),
                            JsonValue::Uint(running_total as u64),
                        );
                        obj.insert(
                            "awaitingApprovalCount".to_string(),
                            JsonValue::Uint(awaiting_total as u64),
                        );
                    }
                    val.to_json_string()
                })
                .collect()
        };

        let projects_json: Vec<String> = registry
            .projects
            .iter()
            .map(|proj| {
                let storage_root = ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj);
                let act = activity.iter().find(|a| a.project_id == proj.id);
                let running = act.map(|a| a.running_count).unwrap_or(0);
                let awaiting = act.map(|a| a.awaiting_approval_count).unwrap_or(0);
                project_summary_json(proj, &storage_root, running, awaiting)
            })
            .collect();

        format!(
            r#"{{"status":"ok","activeSpaceId":"{}","activeProjectId":"{}","spaces":[{}],"projects":[{}]}}"#,
            escape_json_str(&registry.active_space_id),
            escape_json_str(&registry.active_project_id),
            spaces_json.join(","),
            projects_json.join(",")
        )
    }

    pub(super) fn build_projects_activity_json(state: &DesktopAppState) -> String {
        let activity = state.get_projects_activity();
        let items: Vec<String> = activity
            .iter()
            .map(|a| {
                let sids: Vec<String> = a
                    .running_session_ids
                    .iter()
                    .map(|s| format!("\"{}\"", escape_json_str(s)))
                    .collect();
                format!(
                    r#"{{"projectId":"{}","spaceId":"{}","runningCount":{},"awaitingApprovalCount":{},"runningSessionIds":[{}]}}"#,
                    escape_json_str(&a.project_id),
                    escape_json_str(&a.space_id),
                    a.running_count,
                    a.awaiting_approval_count,
                    sids.join(",")
                )
            })
            .collect();
        format!(r#"{{"status":"ok","activity":[{}]}}"#, items.join(","))
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub(super) fn route_projects(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("GET", "/api/projects") => Self::build_projects_payload_json(state),
            ("GET", "/api/projects/activity") => Self::build_projects_activity_json(state),
            ("POST", "/api/projects/create") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let pick_dialog = parsed
                    .get("pickNativeDialog")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false);
                let source_kind = parsed
                    .get("sourceKind")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("existing_folder");
                let mut name = parsed
                    .get("name")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let space_id_req = parsed
                    .get("spaceId")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let accent_color = parsed
                    .get("accentColor")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("#60a5fa")
                    .trim()
                    .to_string();
                let instructions = parsed
                    .get("instructions")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_string();

                let mut resolved_repo: Option<String> = None;
                if source_kind == "existing_folder" {
                    let mut repo_path = parsed
                        .get("repoPath")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if pick_dialog && repo_path.is_empty() {
                        if let Ok(out) = std::process::Command::new("osascript")
                            .args([
                                "-e",
                                "POSIX path of (choose folder with prompt \"プロジェクトのフォルダを選択してください\")",
                            ])
                            .output()
                        {
                            if out.status.success() {
                                repo_path =
                                    String::from_utf8_lossy(&out.stdout).trim().to_string();
                            }
                        }
                        if repo_path.is_empty() {
                            return Some(r#"{"status":"cancelled"}"#.to_string());
                        }
                    }
                    if repo_path.is_empty() {
                        return Some(
                            r#"{"status":"error","error":"フォルダパスを指定してください"}"#
                                .to_string(),
                        );
                    }
                    let path_obj = Path::new(&repo_path);
                    if !path_obj.exists() || !path_obj.is_dir() {
                        return Some(format!(
                            r#"{{"status":"error","error":"フォルダ '{}' が見つかりません"}}"#,
                            escape_json_str(&repo_path)
                        ));
                    }
                    let canon = crate::projects::resolve_project_repo_root(&repo_path);
                    if name.is_empty() {
                        name = Path::new(&canon)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("New Project")
                            .to_string();
                    }
                    resolved_repo = Some(canon);
                } else if source_kind == "create_folder" {
                    let parent_dir = parsed
                        .get("parentDir")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("")
                        .trim();
                    let folder_name = parsed
                        .get("folderName")
                        .and_then(JsonValue::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(name.as_str())
                        .trim();
                    let init_git = parsed
                        .get("initGit")
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(true);
                    match create_project_directory(parent_dir, folder_name, init_git) {
                        Ok(created) => {
                            if name.is_empty() {
                                name = folder_name.to_string();
                            }
                            resolved_repo = Some(created);
                        }
                        Err(err) => {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&err)
                            ));
                        }
                    }
                } else if name.is_empty() {
                    return Some(
                        r#"{"status":"error","error":"プロジェクト名を入力してください"}"#
                            .to_string(),
                    );
                }

                let chiasma_home = state.chiasma_home_dir();
                let explicit_name_given = parsed
                    .get("name")
                    .and_then(JsonValue::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                let (new_project_id, reused_existing) = {
                    let mut registry = lock_or_recover(&state.project_registry);
                    let space_id = if !space_id_req.is_empty()
                        && registry.spaces.iter().any(|s| s.id == space_id_req)
                    {
                        space_id_req
                    } else {
                        registry.active_space_id.clone()
                    };
                    if let Some(ref repo_str) = resolved_repo {
                        if let Some(existing) = registry.find_by_repo_path_mut(repo_str) {
                            existing.archived = false;
                            existing.archived_at_epoch = None;
                            existing.last_opened_at_epoch = crate::now_epoch_secs();
                            existing.space_id = space_id;
                            if explicit_name_given {
                                existing.name = name;
                            }
                            let existing_id = existing.id.clone();
                            if let Err(e) = registry.save(&chiasma_home) {
                                return Some(format!(
                                    r#"{{"status":"error","error":"{}"}}"#,
                                    escape_json_str(&e)
                                ));
                            }
                            (existing_id, true)
                        } else {
                            let id = registry.make_unique_project_id(&name);
                            let (epics, quicks, archives) =
                                ProjectRegistryStore::read_counts_from_storage(repo_str);
                            let rec = ProjectRecord {
                                id: id.clone(),
                                space_id,
                                name,
                                accent_color,
                                primary_repo_path: Some(repo_str.clone()),
                                linked_repo_paths: Vec::new(),
                                instructions,
                                knowledge: Vec::new(),
                                default_agent: None,
                                default_model: None,
                                default_approval_mode: None,
                                pinned: false,
                                archived: false,
                                archived_at_epoch: None,
                                last_opened_at_epoch: crate::now_epoch_secs(),
                                active_epic_count: epics,
                                active_session_count: quicks,
                                archived_item_count: archives,
                                resident_agent: Default::default(),
                            };
                            let _ =
                                ProjectRegistryStore::storage_root_for_project(&chiasma_home, &rec);
                            registry.projects.push(rec);
                            if let Err(e) = registry.save(&chiasma_home) {
                                return Some(format!(
                                    r#"{{"status":"error","error":"{}"}}"#,
                                    escape_json_str(&e)
                                ));
                            }
                            (id, false)
                        }
                    } else {
                        let id = registry.make_unique_project_id(&name);
                        let rec = ProjectRecord {
                            id: id.clone(),
                            space_id,
                            name,
                            accent_color,
                            primary_repo_path: None,
                            linked_repo_paths: Vec::new(),
                            instructions,
                            knowledge: Vec::new(),
                            default_agent: None,
                            default_model: None,
                            default_approval_mode: None,
                            pinned: false,
                            archived: false,
                            archived_at_epoch: None,
                            last_opened_at_epoch: crate::now_epoch_secs(),
                            active_epic_count: 0,
                            active_session_count: 0,
                            archived_item_count: 0,
                            resident_agent: Default::default(),
                        };
                        let _ = ProjectRegistryStore::storage_root_for_project(&chiasma_home, &rec);
                        registry.projects.push(rec);
                        if let Err(e) = registry.save(&chiasma_home) {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        }
                        (id, false)
                    }
                };

                let switch_to = parsed
                    .get("switchTo")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(true);
                let switched_state = if switch_to {
                    match state.switch_project(&new_project_id) {
                        Ok((_, saved_raw)) => Some(saved_raw),
                        Err(e) => {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        }
                    }
                } else {
                    None
                };
                if let Some(saved_raw) = switched_state {
                    let active_repo = state.current_repo_path();
                    format!(
                        r#"{{"status":"ok","projectId":"{}","reusedExisting":{},"info":{},"state":{},"hasSavedState":{},"payload":{}}}"#,
                        escape_json_str(&new_project_id),
                        reused_existing,
                        Self::build_workspace_metadata_json(state, &active_repo, false),
                        saved_raw
                            .as_deref()
                            .unwrap_or(DesktopAppState::EMPTY_WORKSPACE_STATE),
                        saved_raw.is_some(),
                        Self::build_projects_payload_json(state)
                    )
                } else {
                    format!(
                        r#"{{"status":"ok","projectId":"{}","reusedExisting":{},"payload":{}}}"#,
                        escape_json_str(&new_project_id),
                        reused_existing,
                        Self::build_projects_payload_json(state)
                    )
                }
            }
            ("POST", "/api/projects/update") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                if id.is_empty() {
                    return Some(r#"{"status":"error","error":"missing project id"}"#.to_string());
                }
                let pick_mode = parsed
                    .get("pickNativeFolderMode")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let mut picked_native_path: Option<String> = None;
                if !pick_mode.is_empty() {
                    if let Ok(out) = std::process::Command::new("osascript")
                        .args([
                            "-e",
                            "POSIX path of (choose folder with prompt \"プロジェクトに紐づけるフォルダを選択してください\")",
                        ])
                        .output()
                    {
                        if out.status.success() {
                            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            if !s.is_empty() {
                                picked_native_path = Some(s);
                            }
                        }
                    }
                    if picked_native_path.is_none() {
                        return Some(r#"{"status":"cancelled"}"#.to_string());
                    }
                }
                let chiasma_home = state.chiasma_home_dir();
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    let valid_space_ids: Vec<String> =
                        registry.spaces.iter().map(|s| s.id.clone()).collect();
                    let Some(proj) = registry.find_by_id_mut(id) else {
                        return Some(
                            r#"{"status":"error","error":"プロジェクトが見つかりません"}"#
                                .to_string(),
                        );
                    };
                    if let Some(ref picked) = picked_native_path {
                        let p = Path::new(picked);
                        if p.is_dir() {
                            let canon = crate::projects::resolve_project_repo_root(picked);
                            if pick_mode == "primary" || proj.primary_repo_path.is_none() {
                                proj.primary_repo_path = Some(canon);
                            } else if proj.primary_repo_path.as_deref() != Some(canon.as_str())
                                && !proj.linked_repo_paths.iter().any(|x| x == &canon)
                            {
                                proj.linked_repo_paths.push(canon);
                            }
                        }
                    }
                    if let Some(name) = parsed.get("name").and_then(JsonValue::as_str) {
                        let t = name.trim();
                        if !t.is_empty() {
                            proj.name = t.to_string();
                        }
                    }
                    if let Some(space_id) = parsed.get("spaceId").and_then(JsonValue::as_str) {
                        let t = space_id.trim();
                        if valid_space_ids.iter().any(|s| s == t) {
                            proj.space_id = t.to_string();
                        }
                    }
                    if let Some(color) = parsed.get("accentColor").and_then(JsonValue::as_str) {
                        if !color.trim().is_empty() {
                            proj.accent_color = color.trim().to_string();
                        }
                    }
                    if let Some(inst) = parsed.get("instructions").and_then(JsonValue::as_str) {
                        proj.instructions = inst.to_string();
                    }
                    if let Some(pinned) = parsed.get("pinned").and_then(JsonValue::as_bool) {
                        proj.pinned = pinned;
                    }
                    if let Some(primary) = parsed.get("primaryRepoPath") {
                        if matches!(primary, JsonValue::Null) {
                            proj.primary_repo_path = None;
                        } else if let Some(s) = primary.as_str() {
                            let t = s.trim();
                            if t.is_empty() {
                                proj.primary_repo_path = None;
                            } else {
                                let p = Path::new(t);
                                if !p.exists() || !p.is_dir() {
                                    return Some(format!(
                                        r#"{{"status":"error","error":"フォルダ '{}' が見つかりません"}}"#,
                                        escape_json_str(t)
                                    ));
                                }
                                let canon = crate::projects::resolve_project_repo_root(t);
                                proj.primary_repo_path = Some(canon);
                            }
                        }
                    }
                    if let Some(linked) = parsed.get("linkedRepoPaths").and_then(JsonValue::as_array)
                    {
                        let mut next_links = Vec::new();
                        for item in linked {
                            if let Some(raw_p) = item.as_str() {
                                let t = raw_p.trim();
                                if !t.is_empty() && Path::new(t).is_dir() {
                                    let canon = std::fs::canonicalize(t)
                                        .map(|x| x.to_string_lossy().to_string())
                                        .unwrap_or_else(|_| t.to_string());
                                    if proj.primary_repo_path.as_deref() != Some(canon.as_str())
                                        && !next_links.iter().any(|x| x == &canon)
                                    {
                                        next_links.push(canon);
                                    }
                                }
                            }
                        }
                        proj.linked_repo_paths = next_links;
                    }
                    if let Some(v) = parsed.get("defaultAgent") {
                        proj.default_agent = v
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);
                    }
                    if let Some(v) = parsed.get("defaultModel") {
                        proj.default_model = v
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);
                    }
                    if let Some(v) = parsed.get("defaultApprovalMode") {
                        proj.default_approval_mode = v
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);
                    }
                    let mut deploy_enabled_proj: Option<crate::projects::ProjectRecord> = None;
                    if let Some(resident_val) = parsed.get("residentAgent") {
                        let was_deploy_denied = proj
                            .resident_agent
                            .operation_permissions
                            .get(crate::projects::ChiaOperationKind::ProductionDeploy)
                            == crate::projects::ChiaActionPermission::Deny;
                        if let Err(e) = proj.resident_agent.apply_patch_json(resident_val) {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        }
                        if was_deploy_denied
                            && proj
                                .resident_agent
                                .operation_permissions
                                .get(crate::projects::ChiaOperationKind::ProductionDeploy)
                                != crate::projects::ChiaActionPermission::Deny
                        {
                            deploy_enabled_proj = Some(proj.clone());
                        }
                    }
                    if let Err(e) = registry.save(&chiasma_home) {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                    drop(registry);
                    if let Some(ref p) = deploy_enabled_proj {
                        crate::resident_agent::record_merged_prs_baseline_for_project(state, p);
                    }
                }
                Self::build_projects_payload_json(state)
            }
            ("POST", "/api/projects/switch") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let project_id = parsed
                    .get("projectId")
                    .or_else(|| parsed.get("id"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                if project_id.is_empty() {
                    return Some(r#"{"status":"error","error":"missing projectId"}"#.to_string());
                }
                match state.switch_project(project_id) {
                    Ok((_, saved_raw)) => {
                        let active_repo = state.current_repo_path();
                        format!(
                            r#"{{"status":"ok","info":{},"state":{},"hasSavedState":{},"projectsPayload":{}}}"#,
                            Self::build_workspace_metadata_json(state, &active_repo, false),
                            saved_raw
                                .as_deref()
                                .unwrap_or(DesktopAppState::EMPTY_WORKSPACE_STATE),
                            saved_raw.is_some(),
                            Self::build_projects_payload_json(state)
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/projects/archive") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let mut target_ids: Vec<String> = parsed
                    .get("ids")
                    .and_then(JsonValue::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let single_id = parsed
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                if !single_id.is_empty() && !target_ids.iter().any(|x| x == single_id) {
                    target_ids.push(single_id.to_string());
                }
                if target_ids.is_empty() {
                    return Some(
                        r#"{"status":"error","error":"missing project id"}"#.to_string(),
                    );
                }
                let archived = parsed
                    .get("archived")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(true);
                let chiasma_home = state.chiasma_home_dir();
                let mut switch_target: Option<String> = None;
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    let was_active = target_ids
                        .iter()
                        .any(|tid| tid == &registry.active_project_id);
                    let active_space = registry.active_space_id.clone();
                    let mut found_any = false;
                    let ts = crate::now_epoch_secs();
                    for tid in &target_ids {
                        if let Some(proj) = registry.find_by_id_mut(tid) {
                            found_any = true;
                            proj.archived = archived;
                            proj.archived_at_epoch = if archived { Some(ts) } else { None };
                        }
                    }
                    if !found_any {
                        return Some(
                            r#"{"status":"error","error":"プロジェクトが見つかりません"}"#
                                .to_string(),
                        );
                    }
                    if archived && was_active {
                        switch_target = registry
                            .projects
                            .iter()
                            .find(|p| {
                                !p.archived
                                    && p.repo_path_exists()
                                    && p.space_id == active_space
                                    && !target_ids.iter().any(|tid| tid == &p.id)
                            })
                            .or_else(|| {
                                registry.projects.iter().find(|p| {
                                    !p.archived
                                        && p.repo_path_exists()
                                        && !target_ids.iter().any(|tid| tid == &p.id)
                                })
                            })
                            .map(|p| p.id.clone());
                    }
                    if let Err(e) = registry.save(&chiasma_home) {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                }
                if let Some(next_id) = switch_target {
                    let _ = state.switch_project(&next_id);
                }
                Self::build_projects_payload_json(state)
            }
            ("POST", "/api/projects/delete") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let chiasma_home = state.chiasma_home_dir();
                let mut switch_target: Option<String> = None;
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    if registry.projects.len() <= 1 {
                        return Some(
                            r#"{"status":"error","error":"最後のプロジェクトは削除できません"}"#
                                .to_string(),
                        );
                    }
                    let was_active = registry.active_project_id == id;
                    let active_space = registry.active_space_id.clone();
                    let before = registry.projects.len();
                    registry.projects.retain(|p| p.id != id);
                    if registry.projects.len() == before {
                        return Some(
                            r#"{"status":"error","error":"プロジェクトが見つかりません"}"#
                                .to_string(),
                        );
                    }
                    if was_active {
                        switch_target = registry
                            .projects
                            .iter()
                            .find(|p| !p.archived && p.repo_path_exists() && p.space_id == active_space)
                            .or_else(|| registry.projects.iter().find(|p| !p.archived && p.repo_path_exists()))
                            .or_else(|| registry.projects.iter().find(|p| !p.archived))
                            .or_else(|| registry.projects.first())
                            .map(|p| p.id.clone());
                    }
                    let _ = registry.save(&chiasma_home);
                }
                if let Some(next_id) = switch_target {
                    let _ = state.switch_project(&next_id);
                }
                Self::build_projects_payload_json(state)
            }
            ("POST", "/api/projects/knowledge/upsert") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let req_proj_id = parsed
                    .get("projectId")
                    .or_else(|| parsed.get("project_id"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let key = parsed
                    .get("key")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let content = parsed
                    .get("content")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if key.is_empty() || content.is_empty() {
                    return Some(
                        r#"{"status":"error","error":"key と content を指定してください"}"#
                            .to_string(),
                    );
                }
                let title = parsed
                    .get("title")
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&key)
                    .to_string();
                let kind = parsed
                    .get("kind")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("note")
                    .trim()
                    .to_string();
                let source_epic_id = parsed
                    .get("sourceEpicId")
                    .or_else(|| parsed.get("source_epic_id"))
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let chiasma_home = state.chiasma_home_dir();
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    let target_id = if req_proj_id.is_empty() {
                        registry.active_project_id.clone()
                    } else {
                        req_proj_id.to_string()
                    };
                    let Some(proj) = registry.find_by_id_mut(&target_id) else {
                        return Some(
                            r#"{"status":"error","error":"プロジェクトが見つかりません"}"#
                                .to_string(),
                        );
                    };
                    let now_ts = crate::now_epoch_secs();
                    if let Some(existing) = proj.knowledge.iter_mut().find(|k| k.key == key) {
                        existing.title = title;
                        existing.kind = kind;
                        existing.content = content;
                        if source_epic_id.is_some() {
                            existing.source_epic_id = source_epic_id;
                        }
                        existing.updated_at_epoch = now_ts;
                    } else {
                        proj.knowledge.push(ProjectKnowledgeItem {
                            id: format!("pk-{}", key),
                            key,
                            title,
                            kind,
                            content,
                            source_epic_id,
                            updated_at_epoch: now_ts,
                        });
                    }
                    if let Err(e) = registry.save(&chiasma_home) {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                }
                Self::build_projects_payload_json(state)
            }
            ("POST", "/api/projects/knowledge/remove") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let req_proj_id = parsed
                    .get("projectId")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let key = parsed
                    .get("key")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let chiasma_home = state.chiasma_home_dir();
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    let target_id = if req_proj_id.is_empty() {
                        registry.active_project_id.clone()
                    } else {
                        req_proj_id.to_string()
                    };
                    if let Some(proj) = registry.find_by_id_mut(&target_id) {
                        proj.knowledge.retain(|k| k.key != key);
                        let _ = registry.save(&chiasma_home);
                    }
                }
                Self::build_projects_payload_json(state)
            }
            ("GET", "/api/projects/archives") => {
                let req_proj_id = Self::extract_query_param(raw_target, "project_id")
                    .unwrap_or_default();
                let chiasma_home = state.chiasma_home_dir();
                let (proj_id, proj_name, storage_root) = {
                    let registry = lock_or_recover(&state.project_registry);
                    let target_id = if req_proj_id.trim().is_empty() {
                        registry.active_project_id.clone()
                    } else {
                        req_proj_id.trim().to_string()
                    };
                    let Some(proj) = registry.find_by_id(&target_id) else {
                        return Some(
                            r#"{"status":"error","error":"プロジェクトが見つかりません"}"#
                                .to_string(),
                        );
                    };
                    (
                        proj.id.clone(),
                        proj.name.clone(),
                        ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj),
                    )
                };
                let _io_guard = lock_or_recover(&state.state_io_lock);
                match read_project_archives(&storage_root) {
                    Ok(items) => format!(
                        r#"{{"status":"ok","projectId":"{}","projectName":"{}","capsules":{}}}"#,
                        escape_json_str(&proj_id),
                        escape_json_str(&proj_name),
                        JsonValue::Array(items).to_json_string()
                    ),
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/projects/archives/restore") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let req_proj_id = parsed
                    .get("projectId")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let session_id = parsed
                    .get("sessionId")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                if session_id.is_empty() {
                    return Some(r#"{"status":"error","error":"missing sessionId"}"#.to_string());
                }
                let chiasma_home = state.chiasma_home_dir();
                let (target_id, storage_root, is_active) = {
                    let registry = lock_or_recover(&state.project_registry);
                    let tid = if req_proj_id.is_empty() {
                        registry.active_project_id.clone()
                    } else {
                        req_proj_id.to_string()
                    };
                    let Some(proj) = registry.find_by_id(&tid) else {
                        return Some(
                            r#"{"status":"error","error":"プロジェクトが見つかりません"}"#
                                .to_string(),
                        );
                    };
                    (
                        tid.clone(),
                        ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj),
                        tid == registry.active_project_id,
                    )
                };
                let restored_cap = {
                    let _io_guard = lock_or_recover(&state.state_io_lock);
                    match restore_project_archive_item(&storage_root, session_id) {
                        Ok(cap) => {
                            state.invalidate_workspace_state_cache(&storage_root);
                            cap
                        }
                        Err(e) => {
                            return Some(format!(
                                r#"{{"status":"error","error":"{}"}}"#,
                                escape_json_str(&e)
                            ));
                        }
                    }
                };
                let (epics, quicks, archives) =
                    ProjectRegistryStore::read_counts_from_storage(&storage_root);
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    if let Some(proj) = registry.find_by_id_mut(&target_id) {
                        proj.active_epic_count = epics;
                        proj.active_session_count = quicks;
                        proj.archived_item_count = archives;
                        let _ = registry.save(&chiasma_home);
                    }
                }
                if is_active {
                    let _ = state.load_workspace_state_json();
                }
                format!(
                    r#"{{"status":"ok","projectId":"{}","isActiveProject":{},"capsule":{}}}"#,
                    escape_json_str(&target_id),
                    is_active,
                    restored_cap.to_json_string()
                )
            }
            ("POST", "/api/projects/archives/delete") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let req_proj_id = parsed
                    .get("projectId")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let session_id = parsed
                    .get("sessionId")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let chiasma_home = state.chiasma_home_dir();
                let (target_id, storage_root, is_active) = {
                    let registry = lock_or_recover(&state.project_registry);
                    let tid = if req_proj_id.is_empty() {
                        registry.active_project_id.clone()
                    } else {
                        req_proj_id.to_string()
                    };
                    let Some(proj) = registry.find_by_id(&tid) else {
                        return Some(
                            r#"{"status":"error","error":"プロジェクトが見つかりません"}"#
                                .to_string(),
                        );
                    };
                    (
                        tid.clone(),
                        ProjectRegistryStore::storage_root_for_project(&chiasma_home, proj),
                        tid == registry.active_project_id,
                    )
                };
                {
                    let _io_guard = lock_or_recover(&state.state_io_lock);
                    if let Err(e) = delete_project_archive_item(&storage_root, session_id) {
                        return Some(format!(
                            r#"{{"status":"error","error":"{}"}}"#,
                            escape_json_str(&e)
                        ));
                    }
                    state.invalidate_workspace_state_cache(&storage_root);
                }
                let (epics, quicks, archives) =
                    ProjectRegistryStore::read_counts_from_storage(&storage_root);
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    if let Some(proj) = registry.find_by_id_mut(&target_id) {
                        proj.active_epic_count = epics;
                        proj.active_session_count = quicks;
                        proj.archived_item_count = archives;
                        let _ = registry.save(&chiasma_home);
                    }
                }
                if is_active {
                    let _ = state.load_workspace_state_json();
                }
                r#"{"status":"ok"}"#.to_string()
            }
            ("POST", "/api/spaces/create") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let name = parsed
                    .get("name")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if name.is_empty() {
                    return Some(
                        r#"{"status":"error","error":"スペース名を入力してください"}"#
                            .to_string(),
                    );
                }
                let icon = parsed
                    .get("icon")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("layers")
                    .to_string();
                let accent_color = parsed
                    .get("accentColor")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("#34d399")
                    .to_string();
                let chiasma_home = state.chiasma_home_dir();
                let space_id = {
                    let mut registry = lock_or_recover(&state.project_registry);
                    let id = registry.make_unique_space_id(&name);
                    let sort_order = registry
                        .spaces
                        .iter()
                        .map(|s| s.sort_order)
                        .max()
                        .unwrap_or(0)
                        + 1;
                    registry.spaces.push(SpaceRecord {
                        id: id.clone(),
                        name,
                        icon,
                        accent_color,
                        sort_order,
                    });
                    registry.active_space_id = id.clone();
                    let _ = registry.save(&chiasma_home);
                    id
                };
                format!(
                    r#"{{"status":"ok","spaceId":"{}","payload":{}}}"#,
                    escape_json_str(&space_id),
                    Self::build_projects_payload_json(state)
                )
            }
            ("POST", "/api/spaces/update") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let chiasma_home = state.chiasma_home_dir();
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    if let Some(sp) = registry.spaces.iter_mut().find(|s| s.id == id) {
                        if let Some(name) = parsed.get("name").and_then(JsonValue::as_str) {
                            if !name.trim().is_empty() {
                                sp.name = name.trim().to_string();
                            }
                        }
                        if let Some(color) = parsed.get("accentColor").and_then(JsonValue::as_str) {
                            if !color.trim().is_empty() {
                                sp.accent_color = color.trim().to_string();
                            }
                        }
                        let _ = registry.save(&chiasma_home);
                    }
                }
                Self::build_projects_payload_json(state)
            }
            ("POST", "/api/spaces/delete") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let chiasma_home = state.chiasma_home_dir();
                {
                    let mut registry = lock_or_recover(&state.project_registry);
                    if registry.spaces.len() <= 1 {
                        return Some(
                            r#"{"status":"error","error":"最後のスペースは削除できません"}"#
                                .to_string(),
                        );
                    }
                    let fallback = registry
                        .spaces
                        .iter()
                        .find(|s| s.id != id)
                        .map(|s| s.id.clone())
                        .unwrap_or_else(|| "work".to_string());
                    registry.spaces.retain(|s| s.id != id);
                    for p in &mut registry.projects {
                        if p.space_id == id {
                            p.space_id = fallback.clone();
                        }
                    }
                    if registry.active_space_id == id {
                        registry.active_space_id = fallback;
                    }
                    let _ = registry.save(&chiasma_home);
                }
                Self::build_projects_payload_json(state)
            }
            ("POST", "/api/spaces/switch") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let space_id = parsed
                    .get("spaceId")
                    .or_else(|| parsed.get("id"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .trim();
                let chiasma_home = state.chiasma_home_dir();
                let auto_switch_project: Option<String> = {
                    let mut registry = lock_or_recover(&state.project_registry);
                    if !registry.spaces.iter().any(|s| s.id == space_id) {
                        return Some(
                            r#"{"status":"error","error":"スペースが見つかりません"}"#
                                .to_string(),
                        );
                    }
                    registry.active_space_id = space_id.to_string();
                    let active_in_space = registry
                        .active_project()
                        .is_some_and(|p| p.space_id == space_id && !p.archived);
                    let next_proj = if !active_in_space {
                        registry
                            .projects
                            .iter()
                            .filter(|p| p.space_id == space_id && !p.archived && p.repo_path_exists())
                            .max_by_key(|p| (p.pinned as u64, p.last_opened_at_epoch))
                            .map(|p| p.id.clone())
                    } else {
                        None
                    };
                    let _ = registry.save(&chiasma_home);
                    next_proj
                };
                let switched_state = if let Some(pid) = auto_switch_project {
                    state.switch_project(&pid).ok().map(|(_, s)| s)
                } else {
                    None
                };
                let active_repo = state.current_repo_path();
                if let Some(saved_raw) = switched_state {
                    format!(
                        r#"{{"status":"ok","info":{},"state":{},"hasSavedState":{},"projectsPayload":{}}}"#,
                        Self::build_workspace_metadata_json(state, &active_repo, false),
                        saved_raw
                            .as_deref()
                            .unwrap_or(DesktopAppState::EMPTY_WORKSPACE_STATE),
                        saved_raw.is_some(),
                        Self::build_projects_payload_json(state)
                    )
                } else {
                    format!(
                        r#"{{"status":"ok","info":{},"projectsPayload":{}}}"#,
                        Self::build_workspace_metadata_json(state, &active_repo, false),
                        Self::build_projects_payload_json(state)
                    )
                }
            }
            _ => return None,
        })
    }
}
