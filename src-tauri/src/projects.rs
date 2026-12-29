use agent_kanban_core::{
    atomic_write_string,
    context_spine::ProjectPromptContext,
    json::JsonValue,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn is_ephemeral_repo_path(repo_path: &str) -> bool {
    let trimmed = repo_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains("agent-kanban-bridge-test-")
        || trimmed.contains("chiasma-test-")
        || trimmed.starts_with("/workspace/")
        || trimmed.contains("chiasma-stream-4k-")
        || trimmed.contains("chiasma-qa-")
        || trimmed.starts_with("/tmp/")
        || trimmed.starts_with("/private/tmp/")
        || trimmed.starts_with("/var/folders/")
        || trimmed.starts_with("/private/var/folders/")
    {
        return true;
    }
    let sys_tmp = std::env::temp_dir();
    let sys_tmp_str = sys_tmp.to_string_lossy();
    let sys_tmp_prefix = sys_tmp_str.trim_end_matches('/');
    !sys_tmp_prefix.is_empty() && trimmed.starts_with(sys_tmp_prefix)
}

pub fn resolve_chiasma_home_dir(boot_repo: &str, active_repo: &str) -> PathBuf {
    if let Some(trimmed) = agent_kanban_core::env_config::chiasma_home_dir() {
        return PathBuf::from(trimmed);
    }
    if cfg!(test) {
        return PathBuf::from(boot_repo).join(".chiasma");
    }
    if !is_ephemeral_repo_path(active_repo) && !is_ephemeral_repo_path(boot_repo) {
        if let Some(home) = agent_kanban_core::env_config::home_dir() {
            return PathBuf::from(home).join(".chiasma");
        }
    }
    PathBuf::from(boot_repo).join(".chiasma")
}

/// Normalizes a repository path for equality checks: worktree -> owning repo root,
/// symlinks resolved, trailing `/` removed. Unresolvable paths keep their trimmed text.
pub fn normalize_repo_root(raw_path: &str) -> String {
    let root = resolve_project_repo_root(raw_path);
    if root.is_empty() {
        return root;
    }
    let canon = fs::canonicalize(&root)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or(root);
    match canon.trim_end_matches('/') {
        "" => canon,
        trimmed => trimmed.to_string(),
    }
}

pub fn is_non_project_boot_path(path: &str) -> bool {
    let trimmed = path.trim();
    trimmed.is_empty() || trimmed == "/" || trimmed.contains(".app/Contents")
}

/// Resolves a linked Git worktree path back to its owning main repository root.
/// Linked Git worktrees are Session workspaces in Chiasma, never standalone Projects.
/// Non-worktree paths are returned trimmed without altering macOS symlink prefixes.
#[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
pub fn resolve_project_repo_root(raw_path: &str) -> String {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let raw_p = Path::new(trimmed);
    let start_path = fs::canonicalize(raw_p).unwrap_or_else(|_| PathBuf::from(trimmed));
    for dir in start_path.ancestors() {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return trimmed.to_string();
        }
        if dot_git.is_file() {
            if let Ok(raw_gitfile) = fs::read_to_string(&dot_git) {
                for line in raw_gitfile.lines() {
                    let line_trim = line.trim();
                    if let Some(rest) = line_trim.strip_prefix("gitdir:") {
                        let raw_gitdir = rest.trim();
                        let gitdir_abs = if Path::new(raw_gitdir).is_absolute() {
                            PathBuf::from(raw_gitdir)
                        } else {
                            dir.join(raw_gitdir)
                        };
                        let gitdir = fs::canonicalize(&gitdir_abs).unwrap_or(gitdir_abs);
                        let commondir_file = gitdir.join("commondir");
                        if commondir_file.is_file() {
                            if let Ok(common_raw) = fs::read_to_string(&commondir_file) {
                                let common_rel = common_raw.trim();
                                let common_abs = if Path::new(common_rel).is_absolute() {
                                    PathBuf::from(common_rel)
                                } else {
                                    gitdir.join(common_rel)
                                };
                                let common_canon = fs::canonicalize(&common_abs).unwrap_or(common_abs);
                                if common_canon.file_name().and_then(|n| n.to_str()) == Some(".git") {
                                    if let Some(main_root) = common_canon.parent() {
                                        let main_canon = fs::canonicalize(main_root)
                                            .unwrap_or_else(|_| main_root.to_path_buf());
                                        return main_canon.to_string_lossy().to_string();
                                    }
                                }
                            }
                        }
                        if let Some(wt_parent) = gitdir.parent() {
                            if wt_parent.file_name().and_then(|n| n.to_str()) == Some("worktrees") {
                                if let Some(dot_git_dir) = wt_parent.parent() {
                                    if dot_git_dir.file_name().and_then(|n| n.to_str()) == Some(".git") {
                                        if let Some(main_root) = dot_git_dir.parent() {
                                            let main_canon = fs::canonicalize(main_root)
                                                .unwrap_or_else(|_| main_root.to_path_buf());
                                            return main_canon.to_string_lossy().to_string();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            break;
        }
    }
    if let Some((main_root, _)) = trimmed.split_once("/.worktrees/") {
        if Path::new(main_root).join(".git").exists() {
            return fs::canonicalize(main_root)
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| main_root.to_string());
        }
    }
    trimmed.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceRecord {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub accent_color: String,
    pub sort_order: u32,
}

impl SpaceRecord {
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                id: "work".to_string(),
                name: "仕事".to_string(),
                icon: "briefcase".to_string(),
                accent_color: "#60a5fa".to_string(),
                sort_order: 0,
            },
            Self {
                id: "personal".to_string(),
                name: "個人".to_string(),
                icon: "sparkles".to_string(),
                accent_color: "#a78bfa".to_string(),
                sort_order: 1,
            },
        ]
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("id".to_string(), JsonValue::Str(self.id.clone()));
        map.insert("name".to_string(), JsonValue::Str(self.name.clone()));
        map.insert("icon".to_string(), JsonValue::Str(self.icon.clone()));
        map.insert(
            "accentColor".to_string(),
            JsonValue::Str(self.accent_color.clone()),
        );
        map.insert(
            "sortOrder".to_string(),
            JsonValue::Uint(self.sort_order as u64),
        );
        JsonValue::Object(map)
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.trim().to_string();
        if id.is_empty() {
            return None;
        }
        let name = v
            .get("name")
            .and_then(JsonValue::as_str)
            .unwrap_or(&id)
            .trim()
            .to_string();
        let icon = v
            .get("icon")
            .and_then(JsonValue::as_str)
            .unwrap_or("layers")
            .to_string();
        let accent_color = v
            .get("accentColor")
            .and_then(JsonValue::as_str)
            .unwrap_or("#60a5fa")
            .to_string();
        let sort_order = v
            .get("sortOrder")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0) as u32;
        Some(Self {
            id,
            name,
            icon,
            accent_color,
            sort_order,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectKnowledgeItem {
    pub id: String,
    pub key: String,
    pub title: String,
    pub kind: String,
    pub content: String,
    pub source_epic_id: Option<String>,
    pub updated_at_epoch: u64,
}

impl ProjectKnowledgeItem {
    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("id".to_string(), JsonValue::Str(self.id.clone()));
        map.insert("key".to_string(), JsonValue::Str(self.key.clone()));
        map.insert("title".to_string(), JsonValue::Str(self.title.clone()));
        map.insert("kind".to_string(), JsonValue::Str(self.kind.clone()));
        map.insert("content".to_string(), JsonValue::Str(self.content.clone()));
        if let Some(ref epic_id) = self.source_epic_id {
            map.insert("sourceEpicId".to_string(), JsonValue::Str(epic_id.clone()));
        }
        map.insert(
            "updatedAtEpoch".to_string(),
            JsonValue::Uint(self.updated_at_epoch),
        );
        JsonValue::Object(map)
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let key = v.get("key").and_then(JsonValue::as_str)?.trim().to_string();
        if key.is_empty() {
            return None;
        }
        let id = v
            .get("id")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("pk-{}", key));
        let title = v
            .get("title")
            .and_then(JsonValue::as_str)
            .unwrap_or(&key)
            .trim()
            .to_string();
        let kind = v
            .get("kind")
            .and_then(JsonValue::as_str)
            .unwrap_or("note")
            .trim()
            .to_string();
        let content = v
            .get("content")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let source_epic_id = v
            .get("sourceEpicId")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let updated_at_epoch = v
            .get("updatedAtEpoch")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        Some(Self {
            id,
            key,
            title,
            kind,
            content,
            source_epic_id,
            updated_at_epoch,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResidentPermission {
    /// 監視・提案・要対応キューへの集約のみ（自動実行なし）
    #[default]
    Observe,
    /// 監視・提案に加えて、中断セッション（disconnected / rate_limit）の自動再開を許可
    AutoResume,
    /// 上記に加えて、CI失敗・レビュー指摘・コンフリクトの自動修正を許可
    /// （マージ・本番反映・Issueクローズ・新規タスクの可否は `operation_permissions` で個別に制御）
    AutoFix,
}

impl ResidentPermission {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::AutoResume => "auto_resume",
            Self::AutoFix => "auto_fix",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "observe" => Some(Self::Observe),
            "auto_resume" => Some(Self::AutoResume),
            "auto_fix" => Some(Self::AutoFix),
            _ => None,
        }
    }

    pub fn allows_auto_resume(self) -> bool {
        matches!(self, Self::AutoResume | Self::AutoFix)
    }

    pub fn allows_auto_fix(self) -> bool {
        matches!(self, Self::AutoFix)
    }
}

/// 操作別の自動実行許可レベル（初期値および不正・欠落時は常に `Deny`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChiaActionPermission {
    #[default]
    Deny,
    Ask,
    Auto,
}

impl ChiaActionPermission {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::Ask => "ask",
            Self::Auto => "auto",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "deny" => Some(Self::Deny),
            "ask" => Some(Self::Ask),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// 操作別許可の対象となる Chia アクション種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChiaOperationKind {
    PrMerge,
    IssueClose,
    ProductionDeploy,
    ProposeNewTask,
    AutoStartNewTask,
}

impl ChiaOperationKind {
    pub const ALL: [Self; 5] = [
        Self::PrMerge,
        Self::IssueClose,
        Self::ProductionDeploy,
        Self::ProposeNewTask,
        Self::AutoStartNewTask,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PrMerge => "pr_merge",
            Self::IssueClose => "issue_close",
            Self::ProductionDeploy => "production_deploy",
            Self::ProposeNewTask => "propose_new_task",
            Self::AutoStartNewTask => "auto_start_new_task",
        }
    }

    pub fn camel_key(self) -> &'static str {
        match self {
            Self::PrMerge => "prMerge",
            Self::IssueClose => "issueClose",
            Self::ProductionDeploy => "productionDeploy",
            Self::ProposeNewTask => "proposeNewTask",
            Self::AutoStartNewTask => "autoStartNewTask",
        }
    }

    pub fn label_ja(self) -> &'static str {
        match self {
            Self::PrMerge => "PRマージ",
            Self::IssueClose => "Issueクローズ",
            Self::ProductionDeploy => "本番反映",
            Self::ProposeNewTask => "新規タスクの提案",
            Self::AutoStartNewTask => "新規タスクの自動着手",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "pr_merge" | "prMerge" => Some(Self::PrMerge),
            "issue_close" | "issueClose" => Some(Self::IssueClose),
            "production_deploy" | "productionDeploy" => Some(Self::ProductionDeploy),
            "propose_new_task" | "proposeNewTask" => Some(Self::ProposeNewTask),
            "auto_start_new_task" | "autoStartNewTask" => Some(Self::AutoStartNewTask),
            _ => None,
        }
    }
}

/// プロジェクト単位・操作別の実行許可設定（既定はすべて `Deny`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChiaOperationPermissions {
    pub pr_merge: ChiaActionPermission,
    pub issue_close: ChiaActionPermission,
    pub production_deploy: ChiaActionPermission,
    pub propose_new_task: ChiaActionPermission,
    pub auto_start_new_task: ChiaActionPermission,
}

impl ChiaOperationPermissions {
    pub fn get(&self, kind: ChiaOperationKind) -> ChiaActionPermission {
        match kind {
            ChiaOperationKind::PrMerge => self.pr_merge,
            ChiaOperationKind::IssueClose => self.issue_close,
            ChiaOperationKind::ProductionDeploy => self.production_deploy,
            ChiaOperationKind::ProposeNewTask => self.propose_new_task,
            ChiaOperationKind::AutoStartNewTask => self.auto_start_new_task,
        }
    }

    pub fn set(&mut self, kind: ChiaOperationKind, perm: ChiaActionPermission) {
        match kind {
            ChiaOperationKind::PrMerge => self.pr_merge = perm,
            ChiaOperationKind::IssueClose => self.issue_close = perm,
            ChiaOperationKind::ProductionDeploy => self.production_deploy = perm,
            ChiaOperationKind::ProposeNewTask => self.propose_new_task = perm,
            ChiaOperationKind::AutoStartNewTask => self.auto_start_new_task = perm,
        }
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        for kind in ChiaOperationKind::ALL {
            map.insert(
                kind.camel_key().to_string(),
                JsonValue::Str(self.get(kind).as_str().to_string()),
            );
        }
        JsonValue::Object(map)
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        let mut out = Self::default();
        for kind in ChiaOperationKind::ALL {
            let parsed = v
                .get(kind.camel_key())
                .or_else(|| v.get(kind.as_str()))
                .and_then(JsonValue::as_str)
                .and_then(ChiaActionPermission::parse)
                .unwrap_or(ChiaActionPermission::Deny);
            out.set(kind, parsed);
        }
        out
    }

    pub fn apply_patch_json(&mut self, v: &JsonValue) -> Result<(), String> {
        let Some(obj) = v.as_object() else {
            return Err("operationPermissions はオブジェクトで指定してください".to_string());
        };
        for (raw_key, raw_val) in obj {
            let kind = ChiaOperationKind::parse(raw_key)
                .ok_or_else(|| format!("不明な操作種別です: {raw_key}"))?;
            let raw_str = raw_val
                .as_str()
                .ok_or_else(|| format!("操作別許可の値には文字列を指定してください: {raw_key}"))?;
            let parsed = ChiaActionPermission::parse(raw_str)
                .ok_or_else(|| format!("不正な操作別許可レベルです ({raw_key}): {raw_str}"))?;
            self.set(kind, parsed);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResidentAgentConfig {
    pub enabled: bool,
    pub permission: ResidentPermission,
    pub auto_worktree_reclaim: bool,
    pub operation_permissions: ChiaOperationPermissions,
    pub production_deploy_command: Option<String>,
    pub max_concurrent_auto_starts: u32,
}

impl Default for ResidentAgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            permission: ResidentPermission::default(),
            auto_worktree_reclaim: false,
            operation_permissions: ChiaOperationPermissions::default(),
            production_deploy_command: None,
            max_concurrent_auto_starts: 1,
        }
    }
}

impl ResidentAgentConfig {
    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("enabled".to_string(), JsonValue::Bool(self.enabled));
        map.insert(
            "permission".to_string(),
            JsonValue::Str(self.permission.as_str().to_string()),
        );
        map.insert(
            "autoWorktreeReclaim".to_string(),
            JsonValue::Bool(self.auto_worktree_reclaim),
        );
        map.insert(
            "operationPermissions".to_string(),
            self.operation_permissions.to_json_value(),
        );
        map.insert(
            "productionDeployCommand".to_string(),
            match &self.production_deploy_command {
                Some(cmd) => JsonValue::Str(cmd.clone()),
                None => JsonValue::Null,
            },
        );
        map.insert(
            "maxConcurrentAutoStarts".to_string(),
            JsonValue::Uint(self.max_concurrent_auto_starts as u64),
        );
        JsonValue::Object(map)
    }

    pub fn from_json_value(v: &JsonValue) -> Self {
        let enabled = v
            .get("enabled")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let permission = v
            .get("permission")
            .and_then(JsonValue::as_str)
            .and_then(ResidentPermission::parse)
            .unwrap_or_default();
        let auto_worktree_reclaim = v
            .get("autoWorktreeReclaim")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let operation_permissions = v
            .get("operationPermissions")
            .map(ChiaOperationPermissions::from_json_value)
            .unwrap_or_default();
        let production_deploy_command = v
            .get("productionDeployCommand")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let max_concurrent_auto_starts = v
            .get("maxConcurrentAutoStarts")
            .and_then(JsonValue::as_u64)
            .map(|n| (n.clamp(1, 5)) as u32)
            .unwrap_or(1);
        Self {
            enabled,
            permission,
            auto_worktree_reclaim,
            operation_permissions,
            production_deploy_command,
            max_concurrent_auto_starts,
        }
    }

    /// Applies partial updates from a JSON patch object. Returns an error on invalid permission values.
    pub fn apply_patch_json(&mut self, v: &JsonValue) -> Result<(), String> {
        if let Some(enabled) = v.get("enabled").and_then(JsonValue::as_bool) {
            self.enabled = enabled;
        }
        if let Some(perm_raw) = v.get("permission").and_then(JsonValue::as_str) {
            let parsed = ResidentPermission::parse(perm_raw).ok_or_else(|| {
                format!("不正な常駐権限レベルです: {}", perm_raw)
            })?;
            self.permission = parsed;
        }
        if let Some(reclaim) = v.get("autoWorktreeReclaim").and_then(JsonValue::as_bool) {
            self.auto_worktree_reclaim = reclaim;
        }
        if let Some(op_perms) = v.get("operationPermissions") {
            self.operation_permissions.apply_patch_json(op_perms)?;
        }
        if let Some(cmd_val) = v.get("productionDeployCommand") {
            match cmd_val {
                JsonValue::Null => self.production_deploy_command = None,
                JsonValue::Str(raw) => {
                    let trimmed = raw.trim();
                    self.production_deploy_command = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
                }
                _ => {
                    return Err("productionDeployCommand は文字列または null で指定してください".to_string());
                }
            }
        }
        if let Some(limit_val) = v.get("maxConcurrentAutoStarts") {
            let Some(n) = limit_val.as_u64() else {
                return Err("maxConcurrentAutoStarts は 1 から 5 の整数で指定してください".to_string());
            };
            if !(1..=5).contains(&n) {
                return Err("maxConcurrentAutoStarts は 1 から 5 の範囲で指定してください".to_string());
            }
            self.max_concurrent_auto_starts = n as u32;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: String,
    pub space_id: String,
    pub name: String,
    pub accent_color: String,
    pub primary_repo_path: Option<String>,
    pub linked_repo_paths: Vec<String>,
    pub instructions: String,
    pub knowledge: Vec<ProjectKnowledgeItem>,
    pub default_agent: Option<String>,
    pub default_model: Option<String>,
    pub default_approval_mode: Option<String>,
    pub pinned: bool,
    pub archived: bool,
    pub archived_at_epoch: Option<u64>,
    pub last_opened_at_epoch: u64,
    pub active_epic_count: u32,
    pub active_session_count: u32,
    pub archived_item_count: u32,
    pub resident_agent: ResidentAgentConfig,
}

impl ProjectRecord {
    pub fn to_prompt_context(&self) -> ProjectPromptContext {
        let mut repos = Vec::new();
        if let Some(ref primary) = self.primary_repo_path {
            if !primary.trim().is_empty() {
                repos.push(primary.clone());
            }
        }
        for r in &self.linked_repo_paths {
            if !r.trim().is_empty() && !repos.iter().any(|existing| existing == r) {
                repos.push(r.clone());
            }
        }
        let knowledge_index = self
            .knowledge
            .iter()
            .map(|k| (k.key.clone(), k.title.clone()))
            .collect();
        ProjectPromptContext {
            project_name: self.name.clone(),
            instructions: self.instructions.clone(),
            linked_repos: repos,
            knowledge_index,
        }
    }

    pub fn repo_path_exists(&self) -> bool {
        match &self.primary_repo_path {
            Some(p) if !p.trim().is_empty() => Path::new(p.trim()).is_dir(),
            _ => true,
        }
    }

    pub fn all_repos(&self) -> Vec<String> {
        let mut repos = Vec::new();
        if let Some(ref primary) = self.primary_repo_path {
            if !primary.trim().is_empty() {
                repos.push(primary.clone());
            }
        }
        for r in &self.linked_repo_paths {
            if !r.trim().is_empty() && !repos.iter().any(|existing| existing == r) {
                repos.push(r.clone());
            }
        }
        repos
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("id".to_string(), JsonValue::Str(self.id.clone()));
        map.insert("spaceId".to_string(), JsonValue::Str(self.space_id.clone()));
        map.insert("name".to_string(), JsonValue::Str(self.name.clone()));
        map.insert(
            "accentColor".to_string(),
            JsonValue::Str(self.accent_color.clone()),
        );
        map.insert(
            "primaryRepoPath".to_string(),
            match &self.primary_repo_path {
                Some(p) => JsonValue::Str(p.clone()),
                None => JsonValue::Null,
            },
        );
        map.insert(
            "linkedRepoPaths".to_string(),
            JsonValue::Array(
                self.linked_repo_paths
                    .iter()
                    .map(|p| JsonValue::Str(p.clone()))
                    .collect(),
            ),
        );
        map.insert(
            "instructions".to_string(),
            JsonValue::Str(self.instructions.clone()),
        );
        map.insert(
            "knowledge".to_string(),
            JsonValue::Array(self.knowledge.iter().map(|k| k.to_json_value()).collect()),
        );
        if let Some(ref a) = self.default_agent {
            map.insert("defaultAgent".to_string(), JsonValue::Str(a.clone()));
        }
        if let Some(ref m) = self.default_model {
            map.insert("defaultModel".to_string(), JsonValue::Str(m.clone()));
        }
        if let Some(ref ap) = self.default_approval_mode {
            map.insert(
                "defaultApprovalMode".to_string(),
                JsonValue::Str(ap.clone()),
            );
        }
        map.insert("pinned".to_string(), JsonValue::Bool(self.pinned));
        map.insert("archived".to_string(), JsonValue::Bool(self.archived));
        if let Some(ts) = self.archived_at_epoch {
            map.insert("archivedAtEpoch".to_string(), JsonValue::Uint(ts));
        }
        map.insert(
            "lastOpenedAtEpoch".to_string(),
            JsonValue::Uint(self.last_opened_at_epoch),
        );
        map.insert(
            "activeEpicCount".to_string(),
            JsonValue::Uint(self.active_epic_count as u64),
        );
        map.insert(
            "activeSessionCount".to_string(),
            JsonValue::Uint(self.active_session_count as u64),
        );
        map.insert(
            "archivedItemCount".to_string(),
            JsonValue::Uint(self.archived_item_count as u64),
        );
        map.insert(
            "residentAgent".to_string(),
            self.resident_agent.to_json_value(),
        );
        JsonValue::Object(map)
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let id = v.get("id").and_then(JsonValue::as_str)?.trim().to_string();
        if id.is_empty() {
            return None;
        }
        let space_id = v
            .get("spaceId")
            .and_then(JsonValue::as_str)
            .unwrap_or("work")
            .trim()
            .to_string();
        let name = v
            .get("name")
            .and_then(JsonValue::as_str)
            .unwrap_or(&id)
            .trim()
            .to_string();
        let accent_color = v
            .get("accentColor")
            .and_then(JsonValue::as_str)
            .unwrap_or("#60a5fa")
            .to_string();
        let primary_repo_path = v
            .get("primaryRepoPath")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let linked_repo_paths = v
            .get("linkedRepoPaths")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let instructions = v
            .get("instructions")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let knowledge = v
            .get("knowledge")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ProjectKnowledgeItem::from_json_value)
                    .collect()
            })
            .unwrap_or_default();
        let default_agent = v
            .get("defaultAgent")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let default_model = v
            .get("defaultModel")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let default_approval_mode = v
            .get("defaultApprovalMode")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let pinned = v.get("pinned").and_then(JsonValue::as_bool).unwrap_or(false);
        let archived = v
            .get("archived")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let archived_at_epoch = v.get("archivedAtEpoch").and_then(JsonValue::as_u64);
        let last_opened_at_epoch = v
            .get("lastOpenedAtEpoch")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0);
        let active_epic_count = v
            .get("activeEpicCount")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0) as u32;
        let active_session_count = v
            .get("activeSessionCount")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0) as u32;
        let archived_item_count = v
            .get("archivedItemCount")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0) as u32;
        let resident_agent = v
            .get("residentAgent")
            .map(ResidentAgentConfig::from_json_value)
            .unwrap_or_default();
        Some(Self {
            id,
            space_id,
            name,
            accent_color,
            primary_repo_path,
            linked_repo_paths,
            instructions,
            knowledge,
            default_agent,
            default_model,
            default_approval_mode,
            pinned,
            archived,
            archived_at_epoch,
            last_opened_at_epoch,
            active_epic_count,
            active_session_count,
            archived_item_count,
            resident_agent,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ProjectRegistryStore {
    pub schema_version: u32,
    pub active_space_id: String,
    pub active_project_id: String,
    pub spaces: Vec<SpaceRecord>,
    pub projects: Vec<ProjectRecord>,
}

impl ProjectRegistryStore {
    pub fn registry_file_path(chiasma_home: &Path) -> PathBuf {
        chiasma_home.join("projects.json")
    }

    pub fn load_or_bootstrap(chiasma_home: &Path, boot_repo: &str) -> Self {
        let path = Self::registry_file_path(chiasma_home);
        let mut store = if let Ok(raw) = fs::read_to_string(&path) {
            JsonValue::parse(&raw)
                .ok()
                .and_then(|v| Self::from_json_value(&v))
                .unwrap_or_else(Self::empty_with_defaults)
        } else {
            Self::empty_with_defaults()
        };
        if store.spaces.is_empty() {
            store.spaces = SpaceRecord::defaults();
        }
        if !store.spaces.iter().any(|s| s.id == store.active_space_id) {
            store.active_space_id = store.spaces[0].id.clone();
        }
        store.prune_ephemeral_projects(chiasma_home);
        let allow_boot_register = !boot_repo.trim().is_empty()
            && (is_ephemeral_repo_path(&chiasma_home.to_string_lossy())
                || !is_ephemeral_repo_path(boot_repo));
        if allow_boot_register {
            let _ = store.register_repo_if_missing(boot_repo);
        }
        let active_valid = store
            .projects
            .iter()
            .any(|p| p.id == store.active_project_id && !p.archived && p.repo_path_exists());
        if !active_valid {
            let boot_resolved = resolve_project_repo_root(boot_repo);
            let boot_match = if !boot_resolved.is_empty() && !is_non_project_boot_path(&boot_resolved) {
                store
                    .projects
                    .iter()
                    .find(|p| {
                        !p.archived
                            && p.repo_path_exists()
                            && p.primary_repo_path.as_deref().is_some_and(|raw| {
                                raw == boot_resolved || resolve_project_repo_root(raw) == boot_resolved
                            })
                    })
                    .map(|p| p.id.clone())
            } else {
                None
            };
            if let Some(pid) = boot_match.or_else(|| {
                store
                    .projects
                    .iter()
                    .filter(|p| !p.archived && p.repo_path_exists())
                    .max_by_key(|p| (p.pinned as u64, p.last_opened_at_epoch))
                    .map(|p| p.id.clone())
            }) {
                if let Some(chosen) = store.find_by_id_mut(&pid) {
                    chosen.last_opened_at_epoch = crate::now_epoch_secs();
                }
                store.active_project_id = pid;
            } else {
                let id = store.make_unique_project_id("my-project");
                let space_id = store
                    .spaces
                    .first()
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| "work".to_string());
                store.projects.push(ProjectRecord {
                    id: id.clone(),
                    space_id,
                    name: "マイプロジェクト".to_string(),
                    accent_color: "#60a5fa".to_string(),
                    primary_repo_path: None,
                    linked_repo_paths: Vec::new(),
                    instructions: String::new(),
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
                    resident_agent: ResidentAgentConfig::default(),
                });
                if let Some(last_proj) = store.projects.last() {
                    let _ = Self::storage_root_for_project(chiasma_home, last_proj);
                }
                store.active_project_id = id;
            }
        }
        if let Some(active) = store
            .projects
            .iter()
            .find(|p| p.id == store.active_project_id)
        {
            if store.spaces.iter().any(|s| s.id == active.space_id) {
                store.active_space_id = active.space_id.clone();
            }
        }
        let _ = store.save(chiasma_home);
        store
    }

    fn empty_with_defaults() -> Self {
        Self {
            schema_version: 1,
            active_space_id: "work".to_string(),
            active_project_id: String::new(),
            spaces: SpaceRecord::defaults(),
            projects: Vec::new(),
        }
    }

    pub fn save(&self, chiasma_home: &Path) -> Result<(), String> {
        fs::create_dir_all(chiasma_home).map_err(|e| format!("failed to create chiasma home: {e}"))?;
        let path = Self::registry_file_path(chiasma_home);
        atomic_write_string(&path, &self.to_json_value().to_json_string())
            .map_err(|e| format!("failed to write projects registry: {e}"))
    }

    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert(
            "schemaVersion".to_string(),
            JsonValue::Uint(self.schema_version as u64),
        );
        map.insert(
            "activeSpaceId".to_string(),
            JsonValue::Str(self.active_space_id.clone()),
        );
        map.insert(
            "activeProjectId".to_string(),
            JsonValue::Str(self.active_project_id.clone()),
        );
        map.insert(
            "spaces".to_string(),
            JsonValue::Array(self.spaces.iter().map(|s| s.to_json_value()).collect()),
        );
        map.insert(
            "projects".to_string(),
            JsonValue::Array(self.projects.iter().map(|p| p.to_json_value()).collect()),
        );
        JsonValue::Object(map)
    }

    pub fn from_json_value(v: &JsonValue) -> Option<Self> {
        let schema_version = v
            .get("schemaVersion")
            .and_then(JsonValue::as_u64)
            .unwrap_or(1) as u32;
        let active_space_id = v
            .get("activeSpaceId")
            .and_then(JsonValue::as_str)
            .unwrap_or("work")
            .to_string();
        let active_project_id = v
            .get("activeProjectId")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let spaces = v
            .get("spaces")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(SpaceRecord::from_json_value)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(SpaceRecord::defaults);
        let projects = v
            .get("projects")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(ProjectRecord::from_json_value)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Some(Self {
            schema_version,
            active_space_id,
            active_project_id,
            spaces,
            projects,
        })
    }

    pub fn storage_root_for_project(chiasma_home: &Path, project: &ProjectRecord) -> String {
        if let Some(ref primary) = project.primary_repo_path {
            let trimmed = primary.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        let dir = chiasma_home.join("projects").join(&project.id);
        let _ = fs::create_dir_all(&dir);
        let _ = fs::create_dir_all(dir.join(".chiasma"));
        dir.to_string_lossy().to_string()
    }

    pub fn prune_ephemeral_projects(&mut self, chiasma_home: &Path) -> bool {
        if is_ephemeral_repo_path(&chiasma_home.to_string_lossy()) {
            return false;
        }
        let before = self.projects.len();
        self.projects.retain(|p| {
            p.pinned
                || !p
                    .primary_repo_path
                    .as_deref()
                    .is_some_and(is_ephemeral_repo_path)
        });
        self.projects.len() < before
    }

    pub fn find_by_id(&self, id: &str) -> Option<&ProjectRecord> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn find_by_id_mut(&mut self, id: &str) -> Option<&mut ProjectRecord> {
        self.projects.iter_mut().find(|p| p.id == id)
    }

    pub fn active_project(&self) -> Option<&ProjectRecord> {
        self.find_by_id(&self.active_project_id)
    }

    pub fn find_by_storage_root(&self, chiasma_home: &Path, storage_root: &str) -> Option<&ProjectRecord> {
        let canon_target = resolve_project_repo_root(storage_root);
        self.projects.iter().find(|p| {
            let p_root = Self::storage_root_for_project(chiasma_home, p);
            let p_canon = resolve_project_repo_root(&p_root);
            p_canon == canon_target
        })
    }

    pub fn find_by_repo_path_mut(&mut self, repo_path: &str) -> Option<&mut ProjectRecord> {
        let resolved = resolve_project_repo_root(repo_path);
        if resolved.is_empty() {
            return None;
        }
        let canon_resolved = fs::canonicalize(&resolved)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| resolved.clone());
        self.projects.iter_mut().find(|p| {
            let Some(ref raw_p) = p.primary_repo_path else {
                return false;
            };
            if raw_p == &resolved || raw_p == repo_path.trim() {
                return true;
            }
            if Path::new(raw_p).exists() {
                let p_resolved = resolve_project_repo_root(raw_p);
                let p_canon = fs::canonicalize(&p_resolved)
                    .map(|c| c.to_string_lossy().to_string())
                    .unwrap_or(p_resolved);
                p_canon == canon_resolved
            } else {
                false
            }
        })
    }

    /// Registers `repo_path` in the registry if it is a valid project directory and not yet
    /// registered, resolving linked Git worktrees to their parent repository, without clobbering
    /// `active_project_id` or `active_space_id`.
    pub fn register_repo_if_missing(&mut self, repo_path: &str) -> Option<String> {
        let trimmed = repo_path.trim();
        if is_non_project_boot_path(trimmed) || !Path::new(trimmed).is_dir() {
            return None;
        }
        let resolved = resolve_project_repo_root(trimmed);
        if is_non_project_boot_path(&resolved) || !Path::new(&resolved).is_dir() {
            return None;
        }
        if let Some(existing) = self.find_by_repo_path_mut(&resolved) {
            return Some(existing.id.clone());
        }
        let repo_name = Path::new(&resolved)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Project")
            .to_string();
        let id = self.make_unique_project_id(&repo_name);
        let default_space = if self.spaces.iter().any(|s| s.id == self.active_space_id) {
            self.active_space_id.clone()
        } else {
            self.spaces
                .first()
                .map(|s| s.id.clone())
                .unwrap_or_else(|| "work".to_string())
        };
        let (epics, quicks, archives) = Self::read_counts_from_storage(&resolved);
        self.projects.push(ProjectRecord {
            id: id.clone(),
            space_id: default_space,
            name: repo_name,
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(resolved),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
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
            resident_agent: ResidentAgentConfig::default(),
        });
        Some(id)
    }

    pub fn ensure_project_for_repo(&mut self, repo_path: &str) -> String {
        let trimmed = repo_path.trim();
        let resolved = resolve_project_repo_root(trimmed);
        if let Some(existing) = self.find_by_repo_path_mut(&resolved) {
            existing.archived = false;
            existing.archived_at_epoch = None;
            existing.last_opened_at_epoch = crate::now_epoch_secs();
            let id = existing.id.clone();
            let space_id = existing.space_id.clone();
            self.active_project_id = id.clone();
            if self.spaces.iter().any(|s| s.id == space_id) {
                self.active_space_id = space_id;
            }
            return id;
        }
        let repo_name = Path::new(&resolved)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Project")
            .to_string();
        let id = self.make_unique_project_id(&repo_name);
        let default_space = if self.spaces.iter().any(|s| s.id == self.active_space_id) {
            self.active_space_id.clone()
        } else {
            self.spaces
                .first()
                .map(|s| s.id.clone())
                .unwrap_or_else(|| "work".to_string())
        };
        let (epics, quicks, archives) = Self::read_counts_from_storage(&resolved);
        self.projects.push(ProjectRecord {
            id: id.clone(),
            space_id: default_space.clone(),
            name: repo_name,
            accent_color: "#60a5fa".to_string(),
            primary_repo_path: Some(resolved),
            linked_repo_paths: Vec::new(),
            instructions: String::new(),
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
            resident_agent: ResidentAgentConfig::default(),
        });
        self.active_project_id = id.clone();
        self.active_space_id = default_space;
        id
    }

    pub fn make_unique_project_id(&self, base_name: &str) -> String {
        let slug: String = base_name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let prefix = if slug.is_empty() {
            "project".to_string()
        } else {
            slug.chars().take(24).collect()
        };
        let mut candidate = format!("proj-{}", prefix);
        let mut idx = 2usize;
        while self.projects.iter().any(|p| p.id == candidate) {
            candidate = format!("proj-{}-{}", prefix, idx);
            idx += 1;
        }
        candidate
    }

    pub fn make_unique_space_id(&self, base_name: &str) -> String {
        let slug: String = base_name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let prefix = if slug.is_empty() {
            "space".to_string()
        } else {
            slug.chars().take(20).collect()
        };
        let mut candidate = prefix.clone();
        let mut idx = 2usize;
        while self.spaces.iter().any(|s| s.id == candidate) {
            candidate = format!("{}-{}", prefix, idx);
            idx += 1;
        }
        candidate
    }

    pub fn read_counts_from_storage(storage_root: &str) -> (u32, u32, u32) {
        let path = Path::new(storage_root)
            .join(".chiasma")
            .join("workspace-state.json");
        let Ok(raw) = fs::read_to_string(&path) else {
            return (0, 0, 0);
        };
        let Ok(parsed) = JsonValue::parse(&raw) else {
            return (0, 0, 0);
        };
        extract_workspace_summary_counts(&parsed)
    }
}

pub fn extract_workspace_summary_counts(parsed: &JsonValue) -> (u32, u32, u32) {
    let epics = parsed
        .get("epics")
        .and_then(JsonValue::as_array)
        .map(|a| a.len() as u32)
        .unwrap_or(0);
    let quicks = parsed
        .get("quickSessions")
        .and_then(JsonValue::as_array)
        .map(|a| a.len() as u32)
        .unwrap_or(0);
    let archives = parsed
        .get("compressedCapsules")
        .and_then(JsonValue::as_array)
        .map(|a| a.len() as u32)
        .unwrap_or(0);
    (epics, quicks, archives)
}

pub fn create_project_directory(
    parent_dir: &str,
    folder_name: &str,
    init_git: bool,
) -> Result<String, String> {
    let parent_trim = parent_dir.trim();
    let name_trim = folder_name.trim();
    if parent_trim.is_empty() || name_trim.is_empty() {
        return Err("親フォルダとプロジェクトフォルダ名を指定してください".to_string());
    }
    if name_trim.contains('\0')
        || name_trim.contains('/')
        || name_trim.contains('\\')
        || name_trim == "."
        || name_trim == ".."
        || name_trim.contains("..")
    {
        return Err("不正なフォルダ名です".to_string());
    }
    let parent_path = Path::new(parent_trim);
    if !parent_path.exists() || !parent_path.is_dir() {
        return Err(format!("親ディレクトリ '{}' が存在しません", parent_trim));
    }
    let target = parent_path.join(name_trim);
    if target.exists() {
        return Err(format!("フォルダ '{}' は既に存在します", target.display()));
    }
    fs::create_dir_all(&target).map_err(|e| format!("フォルダ作成に失敗しました: {e}"))?;
    if init_git {
        let out = std::process::Command::new("git")
            .arg("init")
            .current_dir(&target)
            .output()
            .map_err(|e| format!("git init 実行エラー: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("git init に失敗しました: {}", err));
        }
    }
    let resolved = fs::canonicalize(&target)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| target.to_string_lossy().to_string());
    Ok(resolved)
}

pub fn read_project_archives(storage_root: &str) -> Result<Vec<JsonValue>, String> {
    let state_path = Path::new(storage_root)
        .join(".chiasma")
        .join("workspace-state.json");
    if !state_path.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&state_path)
        .map_err(|e| format!("アーカイブ読み込みエラー: {e}"))?;
    let parsed = JsonValue::parse(&raw)
        .map_err(|e| format!("ワークスペース状態JSONが不正です: {e}"))?;
    Ok(parsed
        .get("compressedCapsules")
        .and_then(JsonValue::as_array)
        .map(|a| a.to_vec())
        .unwrap_or_default())
}

pub fn restore_project_archive_item(
    storage_root: &str,
    session_id: &str,
) -> Result<JsonValue, String> {
    let state_path = Path::new(storage_root)
        .join(".chiasma")
        .join("workspace-state.json");
    if !state_path.is_file() {
        return Err("対象プロジェクトのワークスペース状態が見つかりません".to_string());
    }
    let raw = fs::read_to_string(&state_path)
        .map_err(|e| format!("ワークスペース読み込みエラー: {e}"))?;
    let mut parsed = JsonValue::parse(&raw)
        .map_err(|e| format!("ワークスペース状態JSONが不正です: {e}"))?;
    let JsonValue::Object(ref mut obj) = parsed else {
        return Err("ワークスペース状態JSONがオブジェクトではありません".to_string());
    };

    let capsules = obj
        .get("compressedCapsules")
        .and_then(JsonValue::as_array)
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let mut remaining_capsules = Vec::with_capacity(capsules.len());
    let mut target_capsule: Option<JsonValue> = None;
    for cap in capsules {
        let cap_sid = cap.get("sessionId").and_then(JsonValue::as_str).unwrap_or("");
        if cap_sid == session_id && target_capsule.is_none() {
            target_capsule = Some(cap);
        } else {
            remaining_capsules.push(cap);
        }
    }
    let Some(capsule) = target_capsule else {
        return Err("対象のアーカイブ項目が見つかりません".to_string());
    };

    let is_epic = capsule.get("kind").and_then(JsonValue::as_str) == Some("epic");
    if is_epic {
        let mut epics = obj
            .get("epics")
            .and_then(JsonValue::as_array)
            .map(|a| a.to_vec())
            .unwrap_or_default();
        if let Some(orig_epic) = capsule.get("originalEpic").cloned() {
            let epic_id = orig_epic
                .get("id")
                .and_then(JsonValue::as_str)
                .unwrap_or(session_id);
            if !epics
                .iter()
                .any(|e| e.get("id").and_then(JsonValue::as_str) == Some(epic_id))
            {
                epics.insert(0, orig_epic);
            }
        } else {
            let title = capsule
                .get("title")
                .and_then(JsonValue::as_str)
                .unwrap_or("復元されたEpic")
                .to_string();
            let mut e_map = BTreeMap::new();
            e_map.insert("id".to_string(), JsonValue::Str(session_id.to_string()));
            e_map.insert("name".to_string(), JsonValue::Str(title));
            e_map.insert("items".to_string(), JsonValue::Array(Vec::new()));
            epics.insert(0, JsonValue::Object(e_map));
        }
        obj.insert("epics".to_string(), JsonValue::Array(epics));
    } else {
        let mut quicks = obj
            .get("quickSessions")
            .and_then(JsonValue::as_array)
            .map(|a| a.to_vec())
            .unwrap_or_default();
        if let Some(orig_session) = capsule.get("originalSession").cloned() {
            let sid = orig_session
                .get("id")
                .and_then(JsonValue::as_str)
                .unwrap_or(session_id);
            if !quicks
                .iter()
                .any(|q| q.get("id").and_then(JsonValue::as_str) == Some(sid))
            {
                quicks.insert(0, orig_session);
            }
        } else if !quicks
            .iter()
            .any(|q| q.get("id").and_then(JsonValue::as_str) == Some(session_id))
        {
            let title = capsule
                .get("title")
                .and_then(JsonValue::as_str)
                .unwrap_or("復元されたセッション")
                .to_string();
            let branch = capsule
                .get("worktreeBranch")
                .and_then(JsonValue::as_str)
                .unwrap_or("main")
                .to_string();
            let wt_path = capsule
                .get("worktreePath")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string();
            let agent = capsule
                .get("agent")
                .and_then(JsonValue::as_str)
                .unwrap_or("codex")
                .to_string();
            let mut q_map = BTreeMap::new();
            q_map.insert("id".to_string(), JsonValue::Str(session_id.to_string()));
            q_map.insert("title".to_string(), JsonValue::Str(title));
            q_map.insert("agent".to_string(), JsonValue::Str(agent));
            q_map.insert("status".to_string(), JsonValue::Str("idle".to_string()));
            q_map.insert("worktreeBranch".to_string(), JsonValue::Str(branch));
            q_map.insert("worktreePath".to_string(), JsonValue::Str(wt_path));
            q_map.insert("sessionLogs".to_string(), JsonValue::Array(Vec::new()));
            quicks.insert(0, JsonValue::Object(q_map));
        }
        obj.insert("quickSessions".to_string(), JsonValue::Array(quicks));
    }

    obj.insert(
        "compressedCapsules".to_string(),
        JsonValue::Array(remaining_capsules),
    );
    let updated = JsonValue::Object(obj.clone());
    atomic_write_string(&state_path, &updated.to_json_string())
        .map_err(|e| format!("復元後の保存に失敗しました: {e}"))?;
    Ok(capsule)
}

pub fn delete_project_archive_item(
    storage_root: &str,
    session_id: &str,
) -> Result<bool, String> {
    let state_path = Path::new(storage_root)
        .join(".chiasma")
        .join("workspace-state.json");
    if !state_path.is_file() {
        return Ok(false);
    }
    let raw = fs::read_to_string(&state_path)
        .map_err(|e| format!("ワークスペース読み込みエラー: {e}"))?;
    let mut parsed = JsonValue::parse(&raw)
        .map_err(|e| format!("ワークスペース状態JSONが不正です: {e}"))?;
    let JsonValue::Object(ref mut obj) = parsed else {
        return Err("ワークスペース状態JSONがオブジェクトではありません".to_string());
    };
    let capsules = obj
        .get("compressedCapsules")
        .and_then(JsonValue::as_array)
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let before = capsules.len();
    let remaining: Vec<JsonValue> = capsules
        .into_iter()
        .filter(|cap| cap.get("sessionId").and_then(JsonValue::as_str) != Some(session_id))
        .collect();
    let removed = remaining.len() < before;
    if removed {
        obj.insert(
            "compressedCapsules".to_string(),
            JsonValue::Array(remaining),
        );
        let updated = JsonValue::Object(obj.clone());
        atomic_write_string(&state_path, &updated.to_json_string())
            .map_err(|e| format!("アーカイブ削除後の保存に失敗しました: {e}"))?;
    }
    Ok(removed)
}

pub fn project_summary_json(
    project: &ProjectRecord,
    storage_root: &str,
    running_count: u32,
    awaiting_approval_count: u32,
) -> String {
    let mut val = project.to_json_value();
    if let JsonValue::Object(ref mut obj) = val {
        obj.insert(
            "storageRoot".to_string(),
            JsonValue::Str(storage_root.to_string()),
        );
        obj.insert(
            "repoExists".to_string(),
            JsonValue::Bool(project.repo_path_exists()),
        );
        obj.insert(
            "runningCount".to_string(),
            JsonValue::Uint(running_count as u64),
        );
        obj.insert(
            "awaitingApprovalCount".to_string(),
            JsonValue::Uint(awaiting_approval_count as u64),
        );
    }
    val.to_json_string()
}

fn is_same_or_under(path: &str, repo: &str) -> bool {
    path == repo || path.strip_prefix(repo).is_some_and(|rest| rest.starts_with('/'))
}

/// Decides which repository a session run targets. `target` (from the UI) is honoured only when
/// it belongs to the active project; otherwise the session's own worktree path decides, so a
/// stale UI selection can no longer block follow-ups to an existing session.
pub fn resolve_run_repo(
    storage_root: &str,
    project_name: &str,
    project_repos: &[String],
    target: Option<&str>,
    worktree_path: Option<&str>,
) -> Result<String, String> {
    let mut allowed: Vec<String> = project_repos
        .iter()
        .chain(std::iter::once(&storage_root.to_string()))
        .map(|r| normalize_repo_root(r))
        .filter(|r| !r.is_empty())
        .collect();
    allowed.dedup();

    let from_worktree = worktree_path.map(str::trim).filter(|s| !s.is_empty()).and_then(|wt| {
        let wt_key = normalize_repo_root(wt);
        allowed.iter().find(|a| is_same_or_under(&wt_key, a)).cloned()
    });

    match target.map(str::trim).filter(|s| !s.is_empty()) {
        Some(req) => {
            let req_key = normalize_repo_root(req);
            if let Some(hit) = allowed.iter().find(|a| **a == req_key) {
                return Ok(hit.clone());
            }
            from_worktree.ok_or_else(|| {
                format!(
                    "指定されたリポジトリ '{}' はアクティブなプロジェクト '{}' に属していません。そのリポジトリのプロジェクトに切り替えてから送信してください",
                    req, project_name
                )
            })
        }
        None => Ok(from_worktree.unwrap_or_else(|| storage_root.to_string())),
    }
}

#[cfg(test)]
mod run_repo_tests {
    use super::resolve_run_repo;

    #[test]
    fn trailing_slash_and_worktree_path_are_normalized() {
        let repos = vec!["/nonexistent/eng/".to_string()];
        assert_eq!(
            resolve_run_repo("/nonexistent/other", "eng", &repos, Some("/nonexistent/eng"), None),
            Ok("/nonexistent/eng".to_string())
        );
        assert_eq!(
            resolve_run_repo(
                "/nonexistent/other",
                "eng",
                &repos,
                Some("/nonexistent/stale"),
                Some("/nonexistent/eng/.worktrees/s1")
            ),
            Ok("/nonexistent/eng".to_string())
        );
    }

    #[test]
    fn foreign_repo_error_names_target_and_project() {
        let err = resolve_run_repo("/nonexistent/a", "eng", &[], Some("/nonexistent/b"), None).unwrap_err();
        assert!(err.contains("/nonexistent/b") && err.contains("'eng'"), "{err}");
    }
}
