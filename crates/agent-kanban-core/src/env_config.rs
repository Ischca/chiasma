//! 環境変数の一元読込・検証モジュール。
//!
//! 本番コード全体で `std::env::var` を散発的に呼ばず、このモジュール経由で
//! 型付き・検証済みの設定値として参照する。

use std::path::PathBuf;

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

/// `CHIASMA_DEV_PREVIEW=1` が有効かどうかを返す。
#[must_use]
pub fn is_dev_preview() -> bool {
    read_env_non_empty("CHIASMA_DEV_PREVIEW").as_deref() == Some("1")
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
