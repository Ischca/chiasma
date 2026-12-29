//! CLI の診断を、アプリ側で案内に使える分類へ変換する。

pub const MAX_FAILURE_CAPTURE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitFailureKind {
    OAuthExpired,
    NotLoggedIn,
    RateLimited,
    InvalidModel,
    Other,
}

/// 失敗時に限り、各出力の先頭を確認する。生の出力を戻り値やログに含めない。
#[must_use]
pub fn classify_cli_failure(stdout: &str, stderr: &str) -> ExitFailureKind {
    let stdout = &stdout[..floor_char_boundary(stdout, MAX_FAILURE_CAPTURE_BYTES)];
    let stderr = &stderr[..floor_char_boundary(stderr, MAX_FAILURE_CAPTURE_BYTES)];
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    if is_oauth_expired_text(&combined) {
        ExitFailureKind::OAuthExpired
    } else if is_not_logged_in_text(&combined) {
        ExitFailureKind::NotLoggedIn
    } else if is_rate_limited_text(&combined) {
        ExitFailureKind::RateLimited
    } else if is_invalid_model_text(&combined) {
        ExitFailureKind::InvalidModel
    } else {
        ExitFailureKind::Other
    }
}

fn is_oauth_expired_text(lower: &str) -> bool {
    [
        "oauth token has expired",
        "oauth_expired",
        "token has expired",
        "token_expired",
        "expired_token",
        "token expired",
        "session expired",
        "invalid_grant",
        "token revoked",
        "invalid_token",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || (lower.contains("refresh token")
            && (lower.contains("expired")
                || lower.contains("invalid")
                || lower.contains("revoked")))
        || (lower.contains("oauth")
            && (lower.contains("expired")
                || lower.contains("revoked")
                || lower.contains("re-authenticate")
                || lower.contains("reauthenticate")))
        || ((contains_http_status_code(lower, "401") || lower.contains("authentication_error"))
            && lower.contains("expired"))
}

fn is_not_logged_in_text(lower: &str) -> bool {
    [
        "not logged in",
        "claude auth login",
        "codex login",
        "agy auth login",
        "login required",
        "auth_required",
        "authentication required",
        "unauthenticated",
        "unauthorized",
        "no credentials",
        "missing api key",
        "invalid api key",
        "authentication_error",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || (lower.contains("please run") && lower.contains("login"))
        || (lower.contains("api key") && lower.contains("required"))
        || contains_http_status_code(lower, "401")
}

fn is_rate_limited_text(lower: &str) -> bool {
    [
        "rate limit",
        "rate_limit",
        "ratelimit",
        "too many requests",
        "quota exceeded",
        "insufficient_quota",
        "usage limit",
        "credit balance",
        "overloaded",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || contains_http_status_code(lower, "429")
        || contains_http_status_code(lower, "529")
        || (lower.contains("quota")
            && (lower.contains("limit")
                || lower.contains("exceeded")
                || lower.contains("exhausted")))
}

/// モデル名や依頼IDに含まれる数字と区別するため、HTTPエラーの文脈にある独立した数値だけを使う。
fn contains_http_status_code(lower: &str, code: &str) -> bool {
    let bytes = lower.as_bytes();
    let code_bytes = code.as_bytes();
    let mut start = 0;
    while let Some(rel) = lower[start..].find(code) {
        let idx = start + rel;
        let end = idx + code_bytes.len();
        let prev_ok = idx == 0 || !is_id_char(bytes[idx - 1]);
        let next_ok = end == bytes.len() || !is_id_char(bytes[end]);
        if prev_ok && next_ok && has_http_error_context(lower, idx, end) {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn is_id_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn has_http_error_context(lower: &str, idx: usize, end: usize) -> bool {
    let prefix_raw = &lower[..idx];
    let prefix_trimmed = prefix_raw.trim_end_matches([' ', '\t', ':', '=', '"', '\'']);
    let has_http_prefix = [
        "http",
        "http/1.0",
        "http/1.1",
        "http/2",
        "http/3",
        "status",
        "status_code",
        "statuscode",
        "status-code",
        "http_status",
        "httpstatus",
        "http_code",
        "error_code",
        "err_code",
        "error",
        "err",
    ]
    .iter()
    .any(|kw| {
        prefix_trimmed.ends_with(kw) && {
            let before = prefix_trimmed.len() - kw.len();
            before == 0 || !is_id_char(prefix_trimmed.as_bytes()[before - 1])
        }
    });
    if has_http_prefix {
        return true;
    }
    let preceded_by_kv = prefix_raw.trim_end().ends_with(['=', ':']);
    if preceded_by_kv {
        return false;
    }
    let suffix_trimmed = lower[end..].trim_start();
    ["unauthorized", "too many requests", "overloaded"]
        .iter()
        .any(|kw| suffix_trimmed.starts_with(kw))
}

fn is_invalid_model_text(lower: &str) -> bool {
    [
        "model_not_found",
        "model not found",
        "invalid_model",
        "invalid model",
        "unknown model",
        "unsupported model",
        "no such model",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || (lower.contains("model")
            && (lower.contains("does not exist")
                || lower.contains("not available")
                || lower.contains("not supported")
                || lower.contains("not found")))
}

#[cfg(test)]
mod tests {
    use super::{classify_cli_failure, ExitFailureKind, MAX_FAILURE_CAPTURE_BYTES};

    #[test]
    fn only_returns_categories_and_caps_both_streams_at_utf8_boundaries() {
        let input = format!("{}あHTTP 429", "x".repeat(MAX_FAILURE_CAPTURE_BYTES - 1));
        assert_eq!(classify_cli_failure(&input, &input), ExitFailureKind::Other);
        for (diagnostic, expected) in [
            ("OAuth token has expired", ExitFailureKind::OAuthExpired),
            ("HTTP 401", ExitFailureKind::NotLoggedIn),
            ("HTTP 429", ExitFailureKind::RateLimited),
            ("model_not_found", ExitFailureKind::InvalidModel),
            ("id=429 req_40123 trace-529-1", ExitFailureKind::Other),
        ] {
            assert_eq!(classify_cli_failure(diagnostic, ""), expected);
            assert_eq!(classify_cli_failure("", diagnostic), expected);
        }
    }
}
