//! リモートのモデル一覧（Anthropic / OpenAI `/v1/models`）と npm 最新版 CLI バージョンの取得・TTL キャッシュ。
//!
//! ユーザーの作業内容や個人情報は一切送信せず、API キーが設定されている場合のみ各プロバイダーの
//! モデル一覧エンドポイントへ `GET` を行う。オフライン時やキー未設定時はローカル結果のみへフォールバックする。

use std::collections::HashSet;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::env_config;
use crate::json::JsonValue;

const REMOTE_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const ANTHROPIC_MODELS_URL: &str = "https://api.anthropic.com/v1/models";
const OPENAI_MODELS_URL: &str = "https://api.openai.com/v1/models";
const NPM_CLAUDE_LATEST_URL: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code/latest";
const NPM_CODEX_LATEST_URL: &str = "https://registry.npmjs.org/@openai/codex/latest";

/// リモートプロバイダーと npm レジストリから取得したスナップショット。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteModelSnapshot {
    pub anthropic_models: HashSet<String>,
    pub openai_models: HashSet<String>,
    pub latest_claude_cli_version: Option<String>,
    pub latest_codex_cli_version: Option<String>,
}

static REMOTE_CACHE: OnceLock<Mutex<Option<(Instant, RemoteModelSnapshot)>>> = OnceLock::new();

fn cache_slot() -> &'static Mutex<Option<(Instant, RemoteModelSnapshot)>> {
    REMOTE_CACHE.get_or_init(|| Mutex::new(None))
}

/// 既存の `curl` 呼び出しパターンに合わせて GET リクエストを実行する。
fn curl_get_json(url: &str, headers: &[(&str, &str)]) -> Option<String> {
    let mut cmd = Command::new("curl");
    cmd.args(["--silent", "--fail", "--location", "--max-time", "5"]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{k}: {v}"));
    }
    cmd.arg(url);
    let out = cmd.output().ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// Anthropic / OpenAI の `GET /v1/models` レスポンス JSON から `data[].id` を抽出する。
#[must_use]
pub fn parse_models_response_ids(body: &str) -> HashSet<String> {
    let Ok(root) = JsonValue::parse(body) else {
        return HashSet::new();
    };
    let Some(items) = root.get("data").and_then(JsonValue::as_array) else {
        return HashSet::new();
    };
    let mut ids = HashSet::new();
    for item in items {
        if let Some(id) = item.get("id").and_then(JsonValue::as_str) {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                ids.insert(trimmed.to_string());
            }
        }
    }
    ids
}

/// npm registry `.../latest` の JSON から `version` を抽出する。
#[must_use]
pub fn parse_npm_latest_version(body: &str) -> Option<String> {
    let Ok(root) = JsonValue::parse(body) else {
        return None;
    };
    root.get("version")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// テスト可能な純粋フェッチャー受け取り版リモート取得。
pub fn fetch_remote_snapshot_with_fetcher<F>(
    anthropic_key: Option<&str>,
    openai_key: Option<&str>,
    mut fetcher: F,
) -> RemoteModelSnapshot
where
    F: FnMut(&str, &[(&str, &str)]) -> Option<String>,
{
    let anthropic_models = match anthropic_key {
        Some(key) if !key.trim().is_empty() => {
            let headers = [("x-api-key", key.trim()), ("anthropic-version", "2023-06-01")];
            fetcher(ANTHROPIC_MODELS_URL, &headers)
                .map(|b| parse_models_response_ids(&b))
                .unwrap_or_default()
        }
        _ => HashSet::new(),
    };

    let openai_models = match openai_key {
        Some(key) if !key.trim().is_empty() => {
            let auth = format!("Bearer {}", key.trim());
            let headers = [("Authorization", auth.as_str())];
            fetcher(OPENAI_MODELS_URL, &headers)
                .map(|b| parse_models_response_ids(&b))
                .unwrap_or_default()
        }
        _ => HashSet::new(),
    };

    let latest_claude_cli_version =
        fetcher(NPM_CLAUDE_LATEST_URL, &[]).and_then(|b| parse_npm_latest_version(&b));
    let latest_codex_cli_version =
        fetcher(NPM_CODEX_LATEST_URL, &[]).and_then(|b| parse_npm_latest_version(&b));

    RemoteModelSnapshot {
        anthropic_models,
        openai_models,
        latest_claude_cli_version,
        latest_codex_cli_version,
    }
}

/// TTL 付きキャッシュを参照し、期限切れ時のみリモート情報源を取得する。
/// テスト実行時はネットワークアクセスを避けるため空スナップショットを返す。
#[must_use]
pub fn get_cached_remote_snapshot() -> RemoteModelSnapshot {
    if cfg!(test) {
        return RemoteModelSnapshot::default();
    }
    if let Ok(guard) = cache_slot().lock() {
        if let Some((fetched_at, snapshot)) = &*guard {
            if fetched_at.elapsed() < REMOTE_CACHE_TTL {
                return snapshot.clone();
            }
        }
    }
    let anthropic_key = env_config::anthropic_api_key();
    let openai_key = env_config::openai_api_key();
    let fresh = fetch_remote_snapshot_with_fetcher(
        anthropic_key.as_deref(),
        openai_key.as_deref(),
        curl_get_json,
    );
    if let Ok(mut guard) = cache_slot().lock() {
        *guard = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

/// キャッシュを明示的に無効化する（CLI 更新後や強制リフレッシュ時に使用）。
pub fn invalidate_remote_snapshot_cache() {
    if let Ok(mut guard) = cache_slot().lock() {
        *guard = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fetch_remote_snapshot_uses_keys_only_when_present_and_handles_offline() {
        let mut called_urls = Vec::new();
        let snap_no_keys = fetch_remote_snapshot_with_fetcher(None, None, |url, _| {
            called_urls.push(url.to_string());
            if url == NPM_CLAUDE_LATEST_URL {
                Some(r#"{"version":"2.1.0"}"#.to_string())
            } else {
                None
            }
        });
        assert!(!called_urls.iter().any(|u| u.contains("api.anthropic.com")));
        assert!(!called_urls.iter().any(|u| u.contains("api.openai.com")));
        assert_eq!(snap_no_keys.latest_claude_cli_version.as_deref(), Some("2.1.0"));
        assert_eq!(snap_no_keys.latest_codex_cli_version, None);
        assert!(snap_no_keys.anthropic_models.is_empty());

        let snap_with_keys =
            fetch_remote_snapshot_with_fetcher(Some("sk-ant-test"), Some("sk-openai-test"), |url, headers| {
                match url {
                    ANTHROPIC_MODELS_URL => {
                        assert!(headers.iter().any(|(k, v)| *k == "x-api-key" && *v == "sk-ant-test"));
                        Some(r#"{"data":[{"id":"claude-opus-5-6"},{"id":"claude-opus-5-5"}]}"#.to_string())
                    }
                    OPENAI_MODELS_URL => {
                        assert!(headers.iter().any(|(k, v)| *k == "Authorization" && *v == "Bearer sk-openai-test"));
                        Some(r#"{"data":[{"id":"gpt-6.4-astra"}]}"#.to_string())
                    }
                    NPM_CODEX_LATEST_URL => Some(r#"{"version":"0.99.0"}"#.to_string()),
                    _ => None,
                }
            });
        assert!(snap_with_keys.anthropic_models.contains("claude-opus-5-6"));
        assert!(snap_with_keys.openai_models.contains("gpt-6.4-astra"));
        assert_eq!(snap_with_keys.latest_codex_cli_version.as_deref(), Some("0.99.0"));
    }

    #[test]
    fn test_offline_returns_empty_without_error() {
        let snap = fetch_remote_snapshot_with_fetcher(Some("k1"), Some("k2"), |_, _| None);
        assert!(snap.anthropic_models.is_empty());
        assert!(snap.openai_models.is_empty());
        assert_eq!(snap.latest_claude_cli_version, None);
        assert_eq!(snap.latest_codex_cli_version, None);
    }
}
