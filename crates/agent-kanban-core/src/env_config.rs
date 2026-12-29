//! 環境変数の一元読込・検証モジュール。
//!
//! 本番コード全体で `std::env::var` を散発的に呼ばず、このモジュール経由で
//! 型付き・検証済みの設定値として参照する。

use std::path::{Path, PathBuf};

/// 指定された環境変数を読み込む（空文字も含め生の値を返す）。
#[must_use]
#[expect(
    clippy::disallowed_methods,
    reason = "環境変数の一括読込・検証を行う唯一のconfigモジュール"
)]
pub fn read_env_raw(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// 指定された環境変数をトリムし、空でない場合のみ返す。
#[must_use]
pub fn read_env_non_empty(key: &str) -> Option<String> {
    read_env_raw(key).and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

/// `HOME`（未設定時は `USERPROFILE`）を返す。
#[must_use]
pub fn home_dir() -> Option<String> {
    read_env_non_empty("HOME").or_else(|| read_env_non_empty("USERPROFILE"))
}

/// `HOME` を `PathBuf` として返す。
#[must_use]
pub fn home_path() -> Option<PathBuf> {
    home_dir().map(PathBuf::from)
}

/// `USER` 環境変数を返す。
#[must_use]
pub fn user_name() -> Option<String> {
    read_env_non_empty("USER")
}

/// `PATH` 環境変数を返す（未設定時は空文字）。
#[must_use]
pub fn path_env() -> String {
    read_env_raw("PATH").unwrap_or_default()
}

/// `SHELL` 環境変数を返す（未設定・空時は `/bin/zsh`）。
#[must_use]
pub fn shell_bin() -> String {
    read_env_non_empty("SHELL").unwrap_or_else(|| "/bin/zsh".to_string())
}

/// `CODEX_HOME`（未設定時は `$HOME/.codex`）を返す。
#[must_use]
pub fn codex_home_dir() -> Option<PathBuf> {
    read_env_non_empty("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| home_path().map(|home| home.join(".codex")))
}

/// `CHIASMA_HOME_DIR` の明示オーバーライドを返す。
#[must_use]
pub fn chiasma_home_dir() -> Option<String> {
    read_env_non_empty("CHIASMA_HOME_DIR")
}

/// `ANTHROPIC_API_KEY` を返す（未設定・空時は `None`）。
#[must_use]
pub fn anthropic_api_key() -> Option<String> {
    read_env_non_empty("ANTHROPIC_API_KEY")
}

/// `OPENAI_API_KEY` を返す（未設定・空時は `None`）。
#[must_use]
pub fn openai_api_key() -> Option<String> {
    read_env_non_empty("OPENAI_API_KEY")
}

/// `CARGO_TARGET_DIR` が空でない値で明示設定されているかを返す。
#[must_use]
pub fn has_explicit_cargo_target_dir() -> bool {
    std::env::var_os("CARGO_TARGET_DIR")
        .is_some_and(|val| !val.to_string_lossy().trim().is_empty())
}

/// 隔離モードでエージェント CLI (`claude`, `codex`, `agy`) の探索先を固定するディレクトリを返す。
#[must_use]
pub fn agent_bin_dir() -> Option<PathBuf> {
    read_env_non_empty("CHIASMA_AGENT_BIN_DIR").map(PathBuf::from)
}

fn canonicalize_preserving_leaf(path: &Path) -> PathBuf {
    if let Ok(resolved) = std::fs::canonicalize(path) {
        return resolved;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(resolved_parent) = std::fs::canonicalize(parent) {
            return resolved_parent.join(name);
        }
    }
    path.to_path_buf()
}

/// 指定ディレクトリに固定された隔離モードにおいて、`program` の実行が許可されるかを検証する。
///
/// # Errors
///
/// `program` が相対パスの場合、または `allowed_dir` 配下にない場合にエラーを返す。
pub fn ensure_agent_binary_in_dir(program: &str, allowed_dir: &Path) -> Result<(), String> {
    let program_path = Path::new(program);
    if !program_path.is_absolute() {
        return Err(format!(
            "隔離モード (CHIASMA_AGENT_BIN_DIR={}) では相対コマンド '{}' の実行を許可していません",
            allowed_dir.display(),
            program
        ));
    }
    let canonical_dir = canonicalize_preserving_leaf(allowed_dir);
    let canonical_bin = canonicalize_preserving_leaf(program_path);
    if canonical_bin.starts_with(&canonical_dir) {
        Ok(())
    } else {
        Err(format!(
            "隔離モード (CHIASMA_AGENT_BIN_DIR={}) の範囲外にあるエージェントバイナリを検出したため実行を停止しました: {}",
            allowed_dir.display(),
            program
        ))
    }
}

/// `CHIASMA_AGENT_BIN_DIR` が有効な場合、許可ディレクトリ外のエージェントバイナリ実行を拒否する。
///
/// # Errors
///
/// `CHIASMA_AGENT_BIN_DIR` が設定されており、`program` がそのディレクトリ配下の絶対パスでない場合にエラーを返す。
pub fn ensure_agent_binary_allowed(program: &str) -> Result<(), String> {
    let Some(allowed_dir) = agent_bin_dir() else {
        return Ok(());
    };
    ensure_agent_binary_in_dir(program, &allowed_dir)
}

/// `CHIASMA_DEV_PREVIEW=1` が有効かどうかを返す。
#[must_use]
pub fn is_dev_preview() -> bool {
    read_env_non_empty("CHIASMA_DEV_PREVIEW").as_deref() == Some("1")
}

/// `CHIASMA_METRICS=0`（または `off`）でローカル計測の記録を止めているかを返す。
#[must_use]
pub fn metrics_disabled() -> bool {
    matches!(
        read_env_non_empty("CHIASMA_METRICS").as_deref(),
        Some("0" | "off" | "false")
    )
}

/// `CHIASMA_REMOTE_ACCESS=1` が有効かどうかを返す。
#[must_use]
pub fn is_remote_access_env() -> bool {
    read_env_non_empty("CHIASMA_REMOTE_ACCESS").as_deref() == Some("1")
}

/// デスクトップホスト・ローカルブリッジ起動時の環境変数設定スナップショット。
#[derive(Debug, Clone, Default)]
pub struct BridgeEnvConfig {
    pub bridge_token: Option<String>,
    pub auth_token: Option<String>,
    pub bridge_url: Option<String>,
    pub explicit_port: Option<u16>,
    pub bind_host: Option<String>,
    pub remote_access: bool,
    pub dev_preview: bool,
    pub workspace_root: Option<String>,
    pub dist_dir: Option<String>,
    pub session_id: Option<String>,
}

impl BridgeEnvConfig {
    /// 現在のプロセス環境変数からブリッジ設定を一括構築する。
    #[must_use]
    pub fn from_env() -> Self {
        let explicit_port = read_env_non_empty("CHIASMA_PORT")
            .and_then(|raw| raw.parse::<u16>().ok())
            .filter(|&port| port > 0);
        Self {
            bridge_token: read_env_non_empty("CHIASMA_BRIDGE_TOKEN"),
            auth_token: read_env_non_empty("CHIASMA_AUTH_TOKEN"),
            bridge_url: read_env_non_empty("CHIASMA_BRIDGE_URL"),
            explicit_port,
            bind_host: read_env_non_empty("CHIASMA_BIND_HOST"),
            remote_access: is_remote_access_env(),
            dev_preview: is_dev_preview(),
            workspace_root: read_env_non_empty("CHIASMA_WORKSPACE_ROOT"),
            dist_dir: read_env_non_empty("CHIASMA_DIST_DIR"),
            session_id: read_env_non_empty("CHIASMA_SESSION_ID"),
        }
    }

    /// 認証トークン（`CHIASMA_BRIDGE_TOKEN` 優先、次いで `CHIASMA_AUTH_TOKEN`）を返す。
    #[must_use]
    pub fn preferred_token(&self) -> Option<&str> {
        self.bridge_token
            .as_deref()
            .or(self.auth_token.as_deref())
    }
}
