//! プロバイダーごとの複数アカウント（CLI ごとの独立した設定ディレクトリ）の登録・解決。
//!
//! - 登録情報は `<chiasma_home>/provider-accounts.json` にバックエンドだけが書く。
//! - `managed` アカウントは `<chiasma_home>/provider-accounts/<agent>/<id>/` に置き、
//!   設定・スキル・履歴は既定ディレクトリへのシンボリックリンクで共有し、認証情報だけを分ける。
//! - 起動・状態確認・ログインコマンドは、すべて [`resolve_account_env`] を経由して環境変数を得る。

use agent_kanban_core::{atomic_write_string, env_config, json::JsonValue as J, lock_or_recover};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

pub const DEFAULT_ACCOUNT_ID: &str = "default";
pub const DEFAULT_ACCOUNT_LABEL: &str = "デフォルト";
const REGISTRY_FILE: &str = "provider-accounts.json";
const ACCOUNTS_DIR: &str = "provider-accounts";
const MAX_LABEL_CHARS: usize = 40;
const MAX_ID_LEN: usize = 40;

pub const ANTIGRAVITY_UNSUPPORTED_REASON: &str = "Antigravity (agy) には認証情報の保存先を切り替える環境変数や設定ディレクトリがなく、認証情報は OS の keyring に1件だけ保存されるため、アカウントを分けられません。";

static REGISTRY_LOCK: Mutex<()> = Mutex::new(());
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// アカウントを分けられる CLI ごとの仕様。
struct AgentSpec {
    env_var: &'static str,
    /// 既定ディレクトリへのシンボリックリンクで共有する項目（認証情報は含めない）。
    shared: &'static [&'static str],
    /// 履歴の共有に必須のため、既定側に無ければ空ディレクトリを作る項目。
    ensure_dirs: &'static [&'static str],
    logout_args: &'static [&'static str],
}

const CLAUDE_SPEC: AgentSpec = AgentSpec {
    env_var: "CLAUDE_CONFIG_DIR",
    shared: &[
        "settings.json",
        "CLAUDE.md",
        "rules",
        "skills",
        "agents",
        "commands",
        "output-styles",
        "workflows",
        "plugins",
        "projects",
        "history.jsonl",
        "agent-memory",
    ],
    ensure_dirs: &["projects"],
    logout_args: &["auth", "logout"],
};

const CODEX_SPEC: AgentSpec = AgentSpec {
    env_var: "CODEX_HOME",
    shared: &[
        "config.toml",
        "AGENTS.md",
        "prompts",
        "skills",
        "rules",
        "sessions",
        "history.jsonl",
    ],
    ensure_dirs: &["sessions"],
    logout_args: &["logout"],
};

fn spec_for(agent: &str) -> Option<&'static AgentSpec> {
    match agent {
        "claude_code" => Some(&CLAUDE_SPEC),
        "codex" => Some(&CODEX_SPEC),
        _ => None,
    }
}

/// 既知のプロバイダー id かどうか（フロントから受け取った文字列の検証用）。
#[must_use]
pub fn is_known_agent(agent: &str) -> bool {
    matches!(agent, "claude_code" | "codex" | "antigravity")
}

/// アカウントを分けられない場合の理由。分けられるなら `None`。
#[must_use]
pub fn multi_account_unsupported_reason(agent: &str) -> Option<&'static str> {
    if spec_for(agent).is_some() {
        None
    } else {
        Some(ANTIGRAVITY_UNSUPPORTED_REASON)
    }
}

/// 起動のログイン解決に使う既定ディレクトリ。
#[derive(Debug, Clone)]
pub struct DefaultDirs {
    /// 共有元となる Claude の既定ディレクトリ（`CLAUDE_CONFIG_DIR` か `~/.claude`）。
    pub claude_dir: PathBuf,
    /// 既定アカウントで `CLAUDE_CONFIG_DIR` として渡す値。`resolve_default_claude_config_dir` と同じ判定。
    pub claude_env: Option<PathBuf>,
    pub codex_dir: PathBuf,
}

impl DefaultDirs {
    #[must_use]
    pub fn detect() -> Self {
        let home = env_config::home_path().unwrap_or_default();
        let claude_dir = env_config::read_env_non_empty("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"));
        Self {
            claude_dir,
            claude_env: agent_kanban_core::resolve_default_claude_config_dir(),
            codex_dir: env_config::codex_home_dir().unwrap_or_else(|| home.join(".codex")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    Default,
    Managed,
}

impl AccountKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Managed => "managed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRecord {
    pub id: String,
    pub label: String,
    pub kind: AccountKind,
}

/// 解決済みのアカウント環境。`env` は子プロセスにだけ渡す。
#[derive(Debug, Clone, Default)]
pub struct AccountEnv {
    pub env: Vec<(String, String)>,
    /// 認証情報の設定ディレクトリ。環境変数なしで既定の場所を使う場合は `None`。
    pub config_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
struct Registry {
    managed: BTreeMap<String, Vec<(String, String)>>,
    active: BTreeMap<String, String>,
}

impl Registry {
    fn load(home: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(home.join(REGISTRY_FILE)) else {
            return Self::default();
        };
        let Ok(json) = J::parse(&raw) else {
            return Self::default();
        };
        let mut reg = Self::default();
        if let Some(map) = json.get("accounts").and_then(J::as_object) {
            for (agent, list) in map {
                let entries: Vec<(String, String)> = list
                    .as_array()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|e| {
                        let id = e.get("id").and_then(J::as_str)?;
                        let label = e.get("label").and_then(J::as_str)?;
                        validate_slug(id).ok()?;
                        Some((id.to_string(), label.to_string()))
                    })
                    .collect();
                reg.managed.insert(agent.clone(), entries);
            }
        }
        if let Some(map) = json.get("active").and_then(J::as_object) {
            for (agent, id) in map {
                if let Some(id) = id.as_str() {
                    reg.active.insert(agent.clone(), id.to_string());
                }
            }
        }
        reg
    }

    fn save(&self, home: &Path) -> Result<(), String> {
        let accounts = self
            .managed
            .iter()
            .map(|(agent, list)| {
                let items = list
                    .iter()
                    .map(|(id, label)| {
                        J::Object(BTreeMap::from([
                            ("id".to_string(), J::Str(id.clone())),
                            ("label".to_string(), J::Str(label.clone())),
                        ]))
                    })
                    .collect();
                (agent.clone(), J::Array(items))
            })
            .collect();
        let active = self
            .active
            .iter()
            .map(|(agent, id)| (agent.clone(), J::Str(id.clone())))
            .collect();
        let doc = J::Object(BTreeMap::from([
            ("version".to_string(), J::Number(1.0)),
            ("accounts".to_string(), J::Object(accounts)),
            ("active".to_string(), J::Object(active)),
        ]));
        atomic_write_string(&home.join(REGISTRY_FILE), &doc.to_json_string())
            .map_err(|e| format!("アカウント情報を保存できませんでした: {e}"))
    }

    fn contains(&self, agent: &str, id: &str) -> bool {
        self.managed
            .get(agent)
            .is_some_and(|list| list.iter().any(|(i, _)| i == id))
    }
}

/// アカウント id の検証（小文字英数とハイフン。表示名からは作らない）。
///
/// # Errors
/// 形式に合わない、または予約語 `default` の場合にエラーを返す。
pub fn validate_slug(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id != DEFAULT_ACCOUNT_ID
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-');
    if ok {
        Ok(())
    } else {
        Err(format!("アカウント ID が不正です: {id}"))
    }
}

fn sanitize_label(raw: &str) -> Result<String, String> {
    let label = raw.trim();
    if label.is_empty() || label.chars().count() > MAX_LABEL_CHARS {
        return Err(format!("表示名は1〜{MAX_LABEL_CHARS}文字で入力してください"));
    }
    if label.chars().any(char::is_control) {
        return Err("表示名に制御文字は使えません".to_string());
    }
    Ok(label.to_string())
}

fn generate_id(reg: &Registry, agent: &str) -> String {
    loop {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed) & 0xff;
        let id = format!("a{millis:x}{seq:02x}");
        if !reg.contains(agent, &id) {
            return id;
        }
    }
}

fn accounts_base(home: &Path) -> PathBuf {
    home.join(ACCOUNTS_DIR)
}

fn account_dir(home: &Path, agent: &str, id: &str) -> Result<PathBuf, String> {
    if spec_for(agent).is_none() {
        return Err(unsupported_message(agent));
    }
    validate_slug(id)?;
    Ok(accounts_base(home).join(agent).join(id))
}

fn unsupported_message(agent: &str) -> String {
    if is_known_agent(agent) {
        ANTIGRAVITY_UNSUPPORTED_REASON.to_string()
    } else {
        format!("未対応のエージェントです: {agent}")
    }
}

fn default_dir_for<'a>(dirs: &'a DefaultDirs, agent: &str) -> Option<&'a Path> {
    match agent {
        "claude_code" => Some(&dirs.claude_dir),
        "codex" => Some(&dirs.codex_dir),
        _ => None,
    }
}

/// 既定アカウントを先頭にした、プロバイダーのアカウント一覧。
#[must_use]
pub fn list_accounts(home: &Path, agent: &str) -> Vec<AccountRecord> {
    let reg = Registry::load(home);
    let mut out = vec![AccountRecord {
        id: DEFAULT_ACCOUNT_ID.to_string(),
        label: DEFAULT_ACCOUNT_LABEL.to_string(),
        kind: AccountKind::Default,
    }];
    if spec_for(agent).is_some() {
        for (id, label) in reg.managed.get(agent).into_iter().flatten() {
            out.push(AccountRecord {
                id: id.clone(),
                label: label.clone(),
                kind: AccountKind::Managed,
            });
        }
    }
    out
}

/// アクティブなアカウント id。登録が無い・消えている場合は `default`。
#[must_use]
pub fn active_account_id(home: &Path, agent: &str) -> String {
    let reg = Registry::load(home);
    match reg.active.get(agent) {
        Some(id) if reg.contains(agent, id) => id.clone(),
        _ => DEFAULT_ACCOUNT_ID.to_string(),
    }
}

/// `agent` と `account_id` から、起動・状態確認・ログインで共通に使う環境変数を解決する。
/// `managed` では共有リンクを冪等に張り直す。
///
/// # Errors
/// 未対応のエージェント、未登録のアカウント、ディレクトリ/リンクの作成失敗時にエラーを返す。
pub fn resolve_account_env(
    home: &Path,
    dirs: &DefaultDirs,
    agent: &str,
    account_id: &str,
) -> Result<AccountEnv, String> {
    if account_id == DEFAULT_ACCOUNT_ID {
        return Ok(default_env(dirs, agent));
    }
    let spec = spec_for(agent).ok_or_else(|| unsupported_message(agent))?;
    let id_known = Registry::load(home).contains(agent, account_id);
    if !id_known {
        return Err(format!("アカウントが見つかりません: {account_id}"));
    }
    let dir = account_dir(home, agent, account_id)?;
    let default_dir = default_dir_for(dirs, agent).ok_or_else(|| unsupported_message(agent))?;
    ensure_links(&dir, default_dir, spec)?;
    let dir_str = dir
        .to_str()
        .ok_or_else(|| "アカウントのディレクトリが UTF-8 ではありません".to_string())?
        .to_string();
    Ok(AccountEnv {
        env: vec![(spec.env_var.to_string(), dir_str)],
        config_dir: Some(dir),
    })
}

fn default_env(dirs: &DefaultDirs, agent: &str) -> AccountEnv {
    match (agent, &dirs.claude_env) {
        ("claude_code", Some(dir)) => AccountEnv {
            env: dir
                .to_str()
                .map(|s| vec![("CLAUDE_CONFIG_DIR".to_string(), s.to_string())])
                .unwrap_or_default(),
            config_dir: Some(dir.clone()),
        },
        _ => AccountEnv::default(),
    }
}

/// アクティブなアカウントの環境変数。解決に失敗したら既定アカウントの環境変数にする。
#[must_use]
pub fn active_account_env(home: &Path, agent: &str) -> AccountEnv {
    let dirs = DefaultDirs::detect();
    let id = active_account_id(home, agent);
    resolve_account_env(home, &dirs, agent, &id).unwrap_or_else(|_| default_env(&dirs, agent))
}

fn ensure_links(dir: &Path, default_dir: &Path, spec: &AgentSpec) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("アカウントのディレクトリを作成できません: {e}"))?;
    for name in spec.ensure_dirs {
        fs::create_dir_all(default_dir.join(name))
            .map_err(|e| format!("共有元ディレクトリを作成できません: {e}"))?;
    }
    for name in spec.shared {
        link_shared_item(&default_dir.join(name), &dir.join(name))?;
    }
    Ok(())
}

/// `dst` を `src` へのシンボリックリンクにする。既にある実体（ファイル/ディレクトリ）は壊さない。
fn link_shared_item(src: &Path, dst: &Path) -> Result<(), String> {
    let src_exists = src.exists();
    match fs::symlink_metadata(dst) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if !src_exists || fs::read_link(dst).is_ok_and(|t| t == src) {
                return Ok(());
            }
            fs::remove_file(dst).map_err(|e| format!("リンクを張り直せません: {e}"))?;
        }
        Ok(_) => return Ok(()),
        Err(_) if !src_exists => return Ok(()),
        Err(_) => {}
    }
    create_symlink(src, dst).map_err(|e| format!("共有リンクを作成できません ({}): {e}", dst.display()))
}

#[cfg(unix)]
fn create_symlink(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, dst)
}

#[cfg(not(unix))]
fn create_symlink(_src: &Path, _dst: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("この OS ではシンボリックリンクに未対応です"))
}

/// 管理アカウントを登録する（ディレクトリと共有リンクも作る）。アクティブは変えない。
///
/// # Errors
/// 未対応のエージェント、不正な表示名、保存・作成失敗時にエラーを返す。
pub fn add_account(
    home: &Path,
    dirs: &DefaultDirs,
    agent: &str,
    label: &str,
) -> Result<AccountRecord, String> {
    if spec_for(agent).is_none() {
        return Err(unsupported_message(agent));
    }
    let label = sanitize_label(label)?;
    let guard = lock_or_recover(&REGISTRY_LOCK);
    let mut reg = Registry::load(home);
    let id = generate_id(&reg, agent);
    reg.managed
        .entry(agent.to_string())
        .or_default()
        .push((id.clone(), label.clone()));
    reg.save(home)?;
    drop(guard);
    resolve_account_env(home, dirs, agent, &id)?;
    Ok(AccountRecord {
        id,
        label,
        kind: AccountKind::Managed,
    })
}

/// アクティブなアカウントを切り替える。
///
/// # Errors
/// 未登録のアカウント、保存失敗時にエラーを返す。
pub fn activate_account(home: &Path, agent: &str, account_id: &str) -> Result<(), String> {
    if !is_known_agent(agent) {
        return Err(unsupported_message(agent));
    }
    let _guard = lock_or_recover(&REGISTRY_LOCK);
    let mut reg = Registry::load(home);
    if account_id == DEFAULT_ACCOUNT_ID {
        reg.active.remove(agent);
    } else if reg.contains(agent, account_id) {
        reg.active.insert(agent.to_string(), account_id.to_string());
    } else {
        return Err(format!("アカウントが見つかりません: {account_id}"));
    }
    reg.save(home)
}

/// 管理アカウントを登録から外し、ディレクトリを消す。アクティブだった場合は default に戻る。
/// 共有リンクの先（既定ディレクトリ）は消さない。
///
/// # Errors
/// `default` の削除、未登録のアカウント、保存失敗時にエラーを返す。
pub fn remove_account(home: &Path, agent: &str, account_id: &str) -> Result<(), String> {
    if account_id == DEFAULT_ACCOUNT_ID {
        return Err("デフォルトのアカウントは削除できません".to_string());
    }
    let dir = account_dir(home, agent, account_id)?;
    let _guard = lock_or_recover(&REGISTRY_LOCK);
    let mut reg = Registry::load(home);
    if !reg.contains(agent, account_id) {
        return Err(format!("アカウントが見つかりません: {account_id}"));
    }
    if let Some(list) = reg.managed.get_mut(agent) {
        list.retain(|(id, _)| id != account_id);
    }
    if reg.active.get(agent).is_some_and(|id| id == account_id) {
        reg.active.remove(agent);
    }
    reg.save(home)?;
    remove_dir_without_following_links(&accounts_base(home), &dir)
}

/// リンクを先に外してから、`base` 配下であることを確かめて消す。
fn remove_dir_without_following_links(base: &Path, dir: &Path) -> Result<(), String> {
    let inside = dir.starts_with(base) && dir != base;
    let clean = dir.components().all(|c| !matches!(c, Component::ParentDir));
    if !inside || !clean {
        return Err(format!("管理外のパスは削除しません: {}", dir.display()));
    }
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        return fs::remove_file(dir).map_err(|e| e.to_string());
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
        }
    }
    fs::remove_dir_all(dir).map_err(|e| format!("アカウントのディレクトリを削除できません: {e}"))
}

/// ベストエフォートのログアウトに使う引数（未対応なら `None`）。
#[must_use]
pub fn logout_args(agent: &str) -> Option<&'static [&'static str]> {
    spec_for(agent).map(|s| s.logout_args)
}

/// POSIX シェル用のシングルクォート。制御文字を含む値は拒否する（Terminal への注入防止）。
///
/// # Errors
/// 制御文字を含む場合にエラーを返す。
pub fn shell_quote(raw: &str) -> Result<String, String> {
    if raw.chars().any(char::is_control) {
        return Err("制御文字を含む値はシェルに渡せません".to_string());
    }
    Ok(format!("'{}'", raw.replace('\'', "'\\''")))
}

/// アカウント用のログインコマンド（例: `CLAUDE_CONFIG_DIR='<dir>' claude auth login`）。
///
/// # Errors
/// 未対応のエージェント、環境の解決・クォート失敗時にエラーを返す。
pub fn login_command(
    home: &Path,
    dirs: &DefaultDirs,
    agent: &str,
    account_id: &str,
) -> Result<String, String> {
    let base = crate::providers::login_command_for_agent(agent)
        .ok_or_else(|| unsupported_message(agent))?;
    let env = resolve_account_env(home, dirs, agent, account_id)?.env;
    let mut cmd = String::new();
    for (key, value) in &env {
        cmd.push_str(key);
        cmd.push('=');
        cmd.push_str(&shell_quote(value)?);
        cmd.push(' ');
    }
    cmd.push_str(base);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "chiasma-acct-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(tag: &str) -> (PathBuf, DefaultDirs) {
        let root = temp_root(tag);
        let claude = root.join("def-claude");
        fs::create_dir_all(claude.join("projects")).unwrap();
        fs::write(claude.join("projects/keep.jsonl"), "history").unwrap();
        fs::write(claude.join("settings.json"), "{}").unwrap();
        fs::write(claude.join(".credentials.json"), "secret").unwrap();
        let codex = root.join("def-codex");
        fs::create_dir_all(&codex).unwrap();
        fs::write(codex.join("auth.json"), "secret").unwrap();
        let home = root.join("chiasma-home");
        fs::create_dir_all(&home).unwrap();
        let dirs = DefaultDirs {
            claude_dir: claude.clone(),
            claude_env: Some(claude),
            codex_dir: codex,
        };
        (home, dirs)
    }

    #[test]
    fn slug_validation_rejects_unsafe_ids() {
        assert!(validate_slug("a1b2-c3").is_ok());
        for bad in ["", "default", "../x", "A", "a/b", "-a", "a b", "a.b"] {
            assert!(validate_slug(bad).is_err(), "{bad}");
        }
        assert!(validate_slug(&"a".repeat(41)).is_err());
    }

    #[test]
    fn shell_quote_escapes_and_rejects_control_chars() {
        assert_eq!(shell_quote("/a b/c").unwrap(), "'/a b/c'");
        assert_eq!(shell_quote("it's").unwrap(), r"'it'\''s'");
        assert!(shell_quote("a\nb").is_err());
    }

    #[test]
    fn registry_roundtrip_and_active_fallback() {
        let (home, dirs) = fixture("reg");
        assert_eq!(list_accounts(&home, "claude_code").len(), 1);
        assert_eq!(active_account_id(&home, "claude_code"), "default");
        let acct = add_account(&home, &dirs, "claude_code", "  仕事用 ").unwrap();
        assert_eq!(acct.label, "仕事用");
        validate_slug(&acct.id).unwrap();
        assert_eq!(list_accounts(&home, "claude_code").len(), 2);
        assert_eq!(list_accounts(&home, "codex").len(), 1);
        activate_account(&home, "claude_code", &acct.id).unwrap();
        assert_eq!(active_account_id(&home, "claude_code"), acct.id);
        assert!(activate_account(&home, "claude_code", "nope").is_err());
        activate_account(&home, "claude_code", DEFAULT_ACCOUNT_ID).unwrap();
        assert_eq!(active_account_id(&home, "claude_code"), "default");
        assert!(add_account(&home, &dirs, "claude_code", "  ").is_err());
        assert!(add_account(&home, &dirs, "claude_code", "a\u{7}b").is_err());
    }

    #[test]
    fn antigravity_is_rejected_with_reason() {
        let (home, dirs) = fixture("agy");
        let err = add_account(&home, &dirs, "antigravity", "x").unwrap_err();
        assert!(err.contains("keyring"), "{err}");
        assert!(multi_account_unsupported_reason("antigravity").is_some());
        assert!(multi_account_unsupported_reason("codex").is_none());
        assert_eq!(list_accounts(&home, "antigravity").len(), 1);
    }

    #[test]
    fn default_env_follows_launch_resolution() {
        let (home, dirs) = fixture("env");
        let claude = resolve_account_env(&home, &dirs, "claude_code", "default").unwrap();
        assert_eq!(claude.env.len(), 1);
        assert_eq!(claude.env[0].0, "CLAUDE_CONFIG_DIR");
        let codex = resolve_account_env(&home, &dirs, "codex", "default").unwrap();
        assert!(codex.env.is_empty());
        assert!(resolve_account_env(&home, &dirs, "claude_code", "missing").is_err());
    }

    #[test]
    fn managed_dir_links_shared_items_and_not_credentials() {
        let (home, dirs) = fixture("link");
        let acct = add_account(&home, &dirs, "claude_code", "個人").unwrap();
        let env = resolve_account_env(&home, &dirs, "claude_code", &acct.id).unwrap();
        let dir = env.config_dir.unwrap();
        assert_eq!(env.env[0].1, dir.to_str().unwrap());
        assert!(dir.starts_with(home.join("provider-accounts/claude_code")));
        assert_eq!(
            fs::read_link(dir.join("projects")).unwrap(),
            dirs.claude_dir.join("projects")
        );
        assert!(fs::symlink_metadata(dir.join("settings.json")).unwrap().file_type().is_symlink());
        assert!(!dir.join(".credentials.json").exists());
        assert!(!dir.join("CLAUDE.md").exists(), "共有元に無い項目は張らない");

        // 冪等: 2回目で変化せず、後から現れた共有元は張られる
        fs::write(dirs.claude_dir.join("CLAUDE.md"), "x").unwrap();
        resolve_account_env(&home, &dirs, "claude_code", &acct.id).unwrap();
        resolve_account_env(&home, &dirs, "claude_code", &acct.id).unwrap();
        assert!(fs::symlink_metadata(dir.join("CLAUDE.md")).unwrap().file_type().is_symlink());

        // 実体があれば壊さない
        fs::remove_file(dir.join("settings.json")).unwrap();
        fs::write(dir.join("settings.json"), "own").unwrap();
        resolve_account_env(&home, &dirs, "claude_code", &acct.id).unwrap();
        assert_eq!(fs::read_to_string(dir.join("settings.json")).unwrap(), "own");

        // 古い向きのリンクは張り直す
        let _ = fs::remove_file(dir.join("rules"));
        fs::create_dir_all(dirs.claude_dir.join("rules")).unwrap();
        std::os::unix::fs::symlink("/nonexistent-elsewhere", dir.join("rules")).unwrap();
        resolve_account_env(&home, &dirs, "claude_code", &acct.id).unwrap();
        assert_eq!(fs::read_link(dir.join("rules")).unwrap(), dirs.claude_dir.join("rules"));
    }

    #[test]
    fn remove_keeps_shared_source_and_resets_active() {
        let (home, dirs) = fixture("rm");
        let acct = add_account(&home, &dirs, "claude_code", "削除予定").unwrap();
        activate_account(&home, "claude_code", &acct.id).unwrap();
        let dir = resolve_account_env(&home, &dirs, "claude_code", &acct.id)
            .unwrap()
            .config_dir
            .unwrap();
        fs::write(dir.join(".claude.json"), "{}").unwrap();
        remove_account(&home, "claude_code", &acct.id).unwrap();
        assert!(!dir.exists());
        assert_eq!(
            fs::read_to_string(dirs.claude_dir.join("projects/keep.jsonl")).unwrap(),
            "history"
        );
        assert!(dirs.claude_dir.join("settings.json").exists());
        assert_eq!(active_account_id(&home, "claude_code"), "default");
        assert_eq!(list_accounts(&home, "claude_code").len(), 1);
        assert!(remove_account(&home, "claude_code", DEFAULT_ACCOUNT_ID).is_err());
        assert!(remove_account(&home, "claude_code", &acct.id).is_err());
    }

    #[test]
    fn dir_removal_refuses_paths_outside_base() {
        let root = temp_root("guard");
        let base = root.join("provider-accounts");
        fs::create_dir_all(&base).unwrap();
        let outside = root.join("outside");
        fs::create_dir_all(&outside).unwrap();
        assert!(remove_dir_without_following_links(&base, &outside).is_err());
        assert!(remove_dir_without_following_links(&base, &base).is_err());
        assert!(outside.exists());
        // 配下のシンボリックリンク自体は、先を消さずにリンクだけ外す
        let link = base.join("claude_code-link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        remove_dir_without_following_links(&base, &link).unwrap();
        assert!(!link.exists() && outside.exists());
    }

    #[test]
    fn login_command_quotes_env_and_default_matches_launch() {
        let (home, dirs) = fixture("login");
        let default_cmd = login_command(&home, &dirs, "claude_code", "default").unwrap();
        assert!(default_cmd.starts_with("CLAUDE_CONFIG_DIR='"), "{default_cmd}");
        assert!(default_cmd.ends_with("claude auth login"));
        assert_eq!(login_command(&home, &dirs, "codex", "default").unwrap(), "codex login");
        let acct = add_account(&home, &dirs, "codex", "副").unwrap();
        let cmd = login_command(&home, &dirs, "codex", &acct.id).unwrap();
        assert!(cmd.starts_with("CODEX_HOME='") && cmd.ends_with("' codex login"), "{cmd}");
        assert_eq!(login_command(&home, &dirs, "antigravity", "default").unwrap(), "agy");
        assert!(login_command(&home, &dirs, "bogus", "default").is_err());
    }
}
