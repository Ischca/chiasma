use crate::DesktopAppState;
use agent_kanban_core::{json::escape_json_str, lock_or_recover, runner::SessionOrigin};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

mod browser_routes;
mod github_cache;
mod github_pr_merge_routes;
mod harness_routes;
mod missing_worktree;
pub(crate) mod pr_watch_routes;
mod project_routes;
mod reply_routes;
mod resident_routes;
mod serializers;
mod session_routes;
mod workspace_routes;
mod worktree_reclaim_routes;
mod worktree_routes;

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_WORKSPACE_SAVE_BYTES: usize = 64 * 1024 * 1024;
const MAX_CONCURRENT_WORKERS: usize = 32;
const MAX_CONCURRENT_SSE_STREAMS: usize = 32;

struct ConnectionSemaphore {
    state: Mutex<usize>,
    cvar: Condvar,
    max: usize,
}

struct SemaphorePermit {
    sem: Arc<ConnectionSemaphore>,
}

impl Drop for SemaphorePermit {
    fn drop(&mut self) {
        let mut count = lock_or_recover(&self.sem.state);
        *count = count.saturating_sub(1);
        self.sem.cvar.notify_one();
    }
}

impl ConnectionSemaphore {
    fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(0),
            cvar: Condvar::new(),
            max,
        })
    }

    fn try_acquire(self: &Arc<Self>) -> Option<SemaphorePermit> {
        let mut count = lock_or_recover(&self.state);
        if *count >= self.max {
            return None;
        }
        *count += 1;
        Some(SemaphorePermit {
            sem: Arc::clone(self),
        })
    }
}

/// Built-in Local Bridge & MCP HTTP Server (`127.0.0.1:43110`).
/// Connects the React/WKWebView UI and external agents (Claude, Codex, Antigravity)
/// to live Rust `WorktreeManager`, `PtyManager`, and `LiveProcessRunner` execution.
pub struct LocalBridgeServer;

impl LocalBridgeServer {
    pub fn serve_listener(state: Arc<DesktopAppState>, listener: TcpListener) -> std::io::Result<()> {
        let goal_state = Arc::clone(&state);
        std::thread::spawn(move || loop {
            {
                let (lock, cvar) = &*goal_state.tick_wakeup;
                let mut pending = lock_or_recover(lock);
                if !*pending {
                    let (guard, _) = cvar
                        .wait_timeout_while(pending, Duration::from_secs(3), |p| !*p)
                        .unwrap_or_else(|e| e.into_inner());
                    pending = guard;
                }
                *pending = false;
            }
            goal_state.reconcile_completed_direct_sessions();
            goal_state.goals.tick(&goal_state);
            goal_state.orchestrator.tick(&goal_state);
            goal_state.tick_background_engines();
        });
        let worker_sem = ConnectionSemaphore::new(MAX_CONCURRENT_WORKERS);
        let sse_sem = ConnectionSemaphore::new(MAX_CONCURRENT_SSE_STREAMS);
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let Some(permit) = worker_sem.try_acquire() else {
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let _ = Self::write_json_error(
                            &mut stream,
                            503,
                            "http://127.0.0.1:43110",
                            "server busy",
                        );
                        continue;
                    };
                    let state_ref = Arc::clone(&state);
                    let sse_sem_ref = Arc::clone(&sse_sem);
                    std::thread::spawn(move || {
                        let _ = Self::handle_client_with_pool(
                            state_ref,
                            stream,
                            Some(permit),
                            Some(sse_sem_ref),
                        );
                    });
                }
                Err(_) => {
                    // Back off on accept() errors (e.g. EMFILE) to avoid tight spin loops.
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    pub fn serve_blocking(state: Arc<DesktopAppState>, addr: &str) -> std::io::Result<()> {
        let listener = TcpListener::bind(addr)?;
        Self::serve_listener(state, listener)
    }

    pub fn handle_client(state: Arc<DesktopAppState>, stream: TcpStream) -> std::io::Result<()> {
        Self::handle_client_with_pool(state, stream, None, None)
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    fn handle_client_with_pool(
        state: Arc<DesktopAppState>,
        mut stream: TcpStream,
        mut worker_permit: Option<SemaphorePermit>,
        sse_sem: Option<Arc<ConnectionSemaphore>>,
    ) -> std::io::Result<()> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

        let mut raw_bytes = Vec::with_capacity(16384);
        let mut chunk = [0u8; 8192];
        let h_end = loop {
            let n = stream.read(&mut chunk)?;
            if n == 0 {
                return Ok(());
            }
            raw_bytes.extend_from_slice(&chunk[..n]);
            if let Some(end) = Self::find_header_end(&raw_bytes) {
                if end <= MAX_HTTP_HEADER_BYTES {
                    break end;
                }
            } else if raw_bytes.len() <= MAX_HTTP_HEADER_BYTES {
                continue;
            }
            return Self::write_json_error(
                &mut stream,
                431,
                "http://127.0.0.1:43110",
                "request headers too large",
            );
        };

        let header_block = String::from_utf8_lossy(&raw_bytes[..h_end]);
        let mut lines = header_block.lines();
        let first_line = lines.next().unwrap_or("");
        let parts: Vec<&str> = first_line.split_whitespace().collect();
        if parts.len() < 2 {
            return Self::write_json_error(
                &mut stream,
                400,
                "http://127.0.0.1:43110",
                "malformed request line",
            );
        }
        let method = parts[0];
        let raw_target = parts[1];
        let clean_path = raw_target
            .split_once('?')
            .map(|(p, _)| p)
            .unwrap_or(raw_target);

        let mut host_hdr: Option<String> = None;
        let mut origin_hdr: Option<String> = None;
        let mut token_hdr: Option<String> = None;
        let mut bearer_token: Option<String> = None;
        let mut last_event_id_hdr: Option<String> = None;
        let mut content_length = None;
        let mut is_chunked = false;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let val = v.trim();
                if k.trim().eq_ignore_ascii_case("host") {
                    host_hdr = Some(val.to_string());
                } else if k.trim().eq_ignore_ascii_case("origin") {
                    origin_hdr = Some(val.to_string());
                } else if k.trim().eq_ignore_ascii_case("x-chiasma-token") {
                    token_hdr = Some(val.to_string());
                } else if k.trim().eq_ignore_ascii_case("authorization") {
                    if val.len() >= 7 && val[..7].eq_ignore_ascii_case("bearer ") {
                        let tok = val[7..].trim();
                        if !tok.is_empty() {
                            bearer_token = Some(tok.to_string());
                        }
                    }
                } else if k.trim().eq_ignore_ascii_case("last-event-id") {
                    last_event_id_hdr = Some(val.to_string());
                } else if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = Some(val.parse::<usize>());
                } else if k.trim().eq_ignore_ascii_case("transfer-encoding") {
                    is_chunked = val.to_ascii_lowercase().contains("chunked");
                }
            }
        }

        let remote_enabled = state.is_remote_access_enabled();
        let Some(ref host) = host_hdr else {
            return Self::write_json_error(
                &mut stream,
                403,
                "http://127.0.0.1:43110",
                "missing host header",
            );
        };
        if !Self::is_allowed_host_for_state(host, remote_enabled) {
            return Self::write_json_error(
                &mut stream,
                403,
                "http://127.0.0.1:43110",
                "forbidden host header",
            );
        }
        let is_loopback = Self::is_allowed_host(host);
        if let Some(ref orig) = origin_hdr {
            if !is_loopback {
                return Self::write_json_error(
                    &mut stream,
                    403,
                    "http://127.0.0.1:43110",
                    "browser origins are not permitted on remote companion API",
                );
            }
            if !Self::is_allowed_origin(orig) {
                return Self::write_json_error(
                    &mut stream,
                    403,
                    "http://127.0.0.1:43110",
                    "forbidden origin",
                );
            }
        }
        let cors_origin = match origin_hdr.as_deref() {
            Some(o) if is_loopback && Self::is_allowed_origin(o) => o.trim().to_string(),
            _ => "http://127.0.0.1:43110".to_string(),
        };

        if method == "OPTIONS" {
            if !is_loopback {
                return Self::write_json_error(
                    &mut stream,
                    403,
                    &cors_origin,
                    "browser CORS preflight is not permitted on remote companion API",
                );
            }
            return Self::write_http_response_full(
                &mut stream,
                200,
                "application/json",
                &cors_origin,
                &[],
                br#"{"ok":true}"#,
            );
        }

        if !is_loopback {
            if !clean_path.starts_with("/api/") || clean_path == "/api/browser/live-dom" {
                return Self::write_json_error(
                    &mut stream,
                    403,
                    &cors_origin,
                    "web UI is restricted to local desktop app; use the dedicated Chiasma companion app API",
                );
            }
            if clean_path == "/api/remote/config" {
                return Self::write_json_error(
                    &mut stream,
                    403,
                    &cors_origin,
                    "remote access configuration can only be changed locally",
                );
            }
        }

        let query_token = Self::extract_query_param(raw_target, "token");
        let requires_auth = !is_loopback || clean_path.starts_with("/api/") || clean_path == "/mcp";
        if requires_auth {
            let supplied = if is_loopback {
                token_hdr
                    .as_deref()
                    .or(bearer_token.as_deref())
                    .or(query_token.as_deref())
                    .unwrap_or("")
            } else {
                token_hdr
                    .as_deref()
                    .or(bearer_token.as_deref())
                    .unwrap_or("")
            };
            if !Self::constant_time_eq(supplied, &state.auth_token) {
                return Self::write_json_error(&mut stream, 401, &cors_origin, "unauthorized");
            }
        }

        let dist_dir = state.dist_dir();
        if method == "GET" && (clean_path == "/" || clean_path == "/index.html") {
            let index_path = dist_dir.join("index.html");
            let raw_html = std::fs::read_to_string(&index_path)
                .unwrap_or_else(|_| "<h1>Run build first</h1>".to_string());
            let injected = Self::inject_auth_token_html(&raw_html, &state.auth_token);
            return Self::write_http_response_full(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                &cors_origin,
                &[("Cache-Control", "no-store")],
                injected.as_bytes(),
            );
        }
        if method == "GET" && clean_path == "/bundle.js" {
            let js_path = dist_dir.join("bundle.js");
            return match std::fs::read(&js_path) {
                Ok(js) => Self::write_http_response_full(
                    &mut stream,
                    200,
                    "application/javascript; charset=utf-8",
                    &cors_origin,
                    &[("Cache-Control", "no-store")],
                    &js,
                ),
                Err(_) => Self::write_json_error(&mut stream, 404, &cors_origin, "bundle.js not found"),
            };
        }
        if method == "GET" && clean_path == "/bundle.css" {
            let css_path = dist_dir.join("bundle.css");
            return match std::fs::read(&css_path) {
                Ok(css) => Self::write_http_response_full(
                    &mut stream,
                    200,
                    "text/css; charset=utf-8",
                    &cors_origin,
                    &[("Cache-Control", "no-store")],
                    &css,
                ),
                Err(_) => Self::write_json_error(&mut stream, 404, &cors_origin, "bundle.css not found"),
            };
        }
        if method == "GET" && clean_path == "/api/browser/live-dom" {
            let raw_url = Self::extract_query_param(raw_target, "url")
                .unwrap_or_else(|| "https://docs.cloud.google.com/docs?hl=ja".to_string());
            let nonce: String = state
                .auth_token
                .bytes()
                .filter(|b| b.is_ascii_alphanumeric())
                .take(16)
                .map(|b| b as char)
                .collect();
            let nonce = if nonce.is_empty() {
                "chiasma-dm".to_string()
            } else {
                nonce
            };
            let html = {
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.fetch_live_dom_html_with_nonce(&raw_url, &nonce)
            };
            let csp = format!(
                "sandbox allow-scripts allow-forms allow-popups; script-src 'nonce-{}'",
                nonce
            );
            return Self::write_http_response_full(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                &cors_origin,
                &[("Content-Security-Policy", &csp)],
                html.as_bytes(),
            );
        }
        if method == "GET" && clean_path == "/api/remote/status" && !is_loopback {
            let body = state.detect_remote_status_json(false);
            return Self::write_http_response_full(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                &cors_origin,
                &[("Cache-Control", "no-store")],
                body.as_bytes(),
            );
        }
        if method == "GET" {
            if clean_path == "/api/attachments/file" {
                let raw_path = Self::extract_query_param(raw_target, "path").unwrap_or_default();
                let decoded_path = Self::percent_decode(&raw_path);
                let safe_path = !decoded_path.trim().is_empty()
                    && !decoded_path.contains('\0')
                    && !decoded_path.contains("..")
                    && decoded_path.contains("/.chiasma/attachments/");
                if safe_path {
                    let file_path = Path::new(&decoded_path);
                    let active_repo = state.current_repo_path();
                    if let (Ok(canon_file), Ok(canon_repo)) =
                        (std::fs::canonicalize(file_path), std::fs::canonicalize(&active_repo))
                    {
                        if canon_file.starts_with(&canon_repo) && canon_file.is_file() {
                            let ext = canon_file
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|s| s.to_ascii_lowercase())
                                .unwrap_or_default();
                            let mime = match ext.as_str() {
                                "png" => Some("image/png"),
                                "jpg" | "jpeg" => Some("image/jpeg"),
                                "webp" => Some("image/webp"),
                                "gif" => Some("image/gif"),
                                _ => None,
                            };
                            if let (Some(content_type), Ok(bytes)) =
                                (mime, std::fs::read(&canon_file))
                            {
                                return Self::write_http_response_full(
                                    &mut stream,
                                    200,
                                    content_type,
                                    &cors_origin,
                                    &[("Cache-Control", "private, max-age=3600")],
                                    &bytes,
                                );
                            }
                        }
                    }
                }
                return Self::write_json_error(&mut stream, 404, &cors_origin, "attachment not found");
            }
            if let Some(raw_sid) = clean_path.strip_prefix("/api/session/events/") {
                let _sse_permit = if let Some(ref sem) = sse_sem {
                    match sem.try_acquire() {
                        Some(p) => Some(p),
                        None => {
                            return Self::write_json_error(
                                &mut stream,
                                503,
                                &cors_origin,
                                "too many SSE streams",
                            );
                        }
                    }
                } else {
                    None
                };
                drop(worker_permit.take());
                let session_id = Self::percent_decode(raw_sid);
                let initial_cursor = last_event_id_hdr
                    .as_deref()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .or_else(|| {
                        Self::extract_query_param(raw_target, "since")
                            .and_then(|s| s.parse::<u64>().ok())
                    })
                    .unwrap_or(0);
                return Self::handle_session_sse(
                    &state,
                    &mut stream,
                    &cors_origin,
                    &session_id,
                    initial_cursor,
                );
            }
            if let Some(raw_pid) = clean_path.strip_prefix("/api/pty/stream/") {
                let _sse_permit = if let Some(ref sem) = sse_sem {
                    match sem.try_acquire() {
                        Some(p) => Some(p),
                        None => {
                            return Self::write_json_error(
                                &mut stream,
                                503,
                                &cors_origin,
                                "too many SSE streams",
                            );
                        }
                    }
                } else {
                    None
                };
                drop(worker_permit.take());
                let pty_id = Self::percent_decode(raw_pid);
                let init_offset = Self::extract_query_param(raw_target, "offset")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                return Self::handle_pty_sse(&state, &mut stream, &cors_origin, &pty_id, init_offset);
            }
        }

        let body_limit = if method == "POST" && clean_path == "/api/workspace/state" {
            MAX_WORKSPACE_SAVE_BYTES
        } else {
            MAX_HTTP_BODY_BYTES
        };
        let buffered_body = &raw_bytes[h_end..];
        let reader = buffered_body.chain(&mut stream);
        let body_bytes = if is_chunked {
            let mut reader = BufReader::new(reader)
                .take((body_limit + MAX_HTTP_HEADER_BYTES) as u64);
            match Self::read_chunked_body(&mut reader, body_limit) {
                Err(_) if reader.limit() == 0 => Err((413, "payload too large")),
                result => result,
            }
        } else {
            match content_length {
                Some(Ok(length)) if length > body_limit => Err((413, "payload too large")),
                Some(Ok(length)) => {
                    let mut body = Vec::new();
                    match reader.take(length as u64).read_to_end(&mut body) {
                        Ok(_) if body.len() == length => Ok(body),
                        _ => Err((400, "incomplete request body")),
                    }
                }
                Some(Err(_)) => Err((400, "invalid content length")),
                None => Ok(buffered_body.to_vec()),
            }
        };
        let body_bytes = match body_bytes {
            Ok(body) => body,
            Err((status, message)) => {
                return Self::write_json_error(&mut stream, status, &cors_origin, message);
            }
        };
        let body = String::from_utf8_lossy(&body_bytes);
        let response_json = Self::route_request(&state, method, raw_target, body.trim());
        let status = if response_json == r#"{"error":"not_found"}"# {
            404
        } else if clean_path == "/api/worktree/open"
            && response_json.contains(r#""status":"error""#)
        {
            400
        } else {
            200
        };
        Self::write_http_response_full(
            &mut stream,
            status,
            "application/json; charset=utf-8",
            &cors_origin,
            &[("Cache-Control", "no-store")],
            response_json.as_bytes(),
        )
    }

    fn find_header_end(buf: &[u8]) -> Option<usize> {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            Some(pos + 4)
        } else {
            buf.windows(2).position(|w| w == b"\n\n").map(|pos| pos + 2)
        }
    }

    fn read_chunked_body(
        reader: &mut impl BufRead,
        body_limit: usize,
    ) -> Result<Vec<u8>, (u16, &'static str)> {
        const MALFORMED: (u16, &str) = (400, "malformed chunked encoding");
        let mut body = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            reader
                .take(MAX_HTTP_HEADER_BYTES as u64)
                .read_line(&mut line)
                .map_err(|_| MALFORMED)?;
            if !line.ends_with('\n') {
                return Err(MALFORMED);
            }
            let size_hex = line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(size_hex, 16).map_err(|_| MALFORMED)?;
            if size > body_limit - body.len() {
                return Err((413, "payload too large"));
            }
            if size == 0 {
                line.clear();
                reader
                    .take(MAX_HTTP_HEADER_BYTES as u64)
                    .read_line(&mut line)
                    .map_err(|_| MALFORMED)?;
                return if line.ends_with('\n') {
                    Ok(body)
                } else {
                    Err(MALFORMED)
                };
            }
            let received = reader
                .take(size as u64)
                .read_to_end(&mut body)
                .map_err(|_| MALFORMED)?;
            if received != size {
                return Err(MALFORMED);
            }
            line.clear();
            reader.take(2).read_line(&mut line).map_err(|_| MALFORMED)?;
            if !matches!(line.as_str(), "\r\n" | "\n") {
                return Err(MALFORMED);
            }
        }
    }

    fn constant_time_eq(a: &str, b: &str) -> bool {
        let ab = a.as_bytes();
        let bb = b.as_bytes();
        if ab.is_empty() || ab.len() != bb.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in ab.iter().zip(bb.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

    fn is_allowed_host(host: &str) -> bool {
        let trimmed = host.trim();
        if trimmed.is_empty()
            || trimmed.contains('@')
            || trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains('?')
            || trimmed.contains('#')
            || trimmed
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return false;
        }
        if let Some(rest) = trimmed.strip_prefix('[') {
            let Some((addr, port_part)) = rest.split_once(']') else {
                return false;
            };
            if addr != "::1" {
                return false;
            }
            if port_part.is_empty() {
                return true;
            }
            let Some(port) = port_part.strip_prefix(':') else {
                return false;
            };
            return !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok();
        }
        let (hostname, port_opt) = match trimmed.split_once(':') {
            Some((h, p)) => (h.to_ascii_lowercase(), Some(p)),
            None => (trimmed.to_ascii_lowercase(), None),
        };
        if !matches!(hostname.as_str(), "127.0.0.1" | "localhost") {
            return false;
        }
        match port_opt {
            None => true,
            Some(port) => {
                !port.is_empty()
                    && port.bytes().all(|b| b.is_ascii_digit())
                    && port.parse::<u16>().is_ok()
            }
        }
    }

    fn is_allowed_origin(origin: &str) -> bool {
        let lower = origin.trim().to_ascii_lowercase();
        if lower.contains('@')
            || lower.contains('?')
            || lower.contains('#')
            || lower.contains('\\')
            || lower
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return false;
        }
        let rest = if let Some(r) = lower.strip_prefix("http://") {
            r
        } else if let Some(r) = lower.strip_prefix("https://") {
            r
        } else if let Some(r) = lower.strip_prefix("chiasma://") {
            let authority = r.strip_suffix('/').unwrap_or(r);
            return matches!(authority, "app" | "localhost");
        } else {
            return false;
        };
        let authority = rest.strip_suffix('/').unwrap_or(rest);
        if authority.contains('/') {
            return false;
        }
        Self::is_allowed_host(authority)
    }

    fn is_private_or_tailscale_host(host: &str) -> bool {
        let trimmed = host.trim();
        if trimmed.is_empty()
            || trimmed.contains('@')
            || trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains('?')
            || trimmed.contains('#')
            || trimmed
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return false;
        }
        let (hostname, port_opt) = match trimmed.split_once(':') {
            Some((h, p)) => (h.to_ascii_lowercase(), Some(p)),
            None => (trimmed.to_ascii_lowercase(), None),
        };
        if let Some(port) = port_opt {
            if port.is_empty()
                || !port.bytes().all(|b| b.is_ascii_digit())
                || port.parse::<u16>().is_err()
            {
                return false;
            }
        }
        if hostname.ends_with(".ts.net") || hostname.ends_with(".local") {
            return true;
        }
        let octets: Vec<u8> = hostname
            .split('.')
            .filter_map(|p| p.parse::<u8>().ok())
            .collect();
        if octets.len() == 4 {
            return (octets[0] == 100 && (64..=127).contains(&octets[1]))
                || (octets[0] == 192 && octets[1] == 168)
                || octets[0] == 10
                || (octets[0] == 172 && (16..=31).contains(&octets[1]));
        }
        false
    }

    fn is_allowed_host_for_state(host: &str, remote_enabled: bool) -> bool {
        Self::is_allowed_host(host)
            || (remote_enabled && Self::is_private_or_tailscale_host(host))
    }

    fn inject_auth_token_html(html: &str, token: &str) -> String {
        let script = format!(
            r#"<script>window.__CHIASMA_AUTH_TOKEN__="{}";if(!window.__CHIASMA_BRIDGE_BASE_URL__&&window.location&&/^https?:$/.test(window.location.protocol)){{window.__CHIASMA_BRIDGE_BASE_URL__=window.location.origin;}}</script>"#,
            escape_json_str(token)
        );
        if let Some(pos) = html.find("</head>") {
            format!("{}{}{}", &html[..pos], script, &html[pos..])
        } else if let Some(pos) = html.find("<body>") {
            format!("{}{}{}", &html[..pos], script, &html[pos..])
        } else {
            format!("{}{}", script, html)
        }
    }

    fn write_json_error(
        stream: &mut TcpStream,
        status: u16,
        cors_origin: &str,
        message: &str,
    ) -> std::io::Result<()> {
        let body = format!(
            r#"{{"status":"error","error":"{}"}}"#,
            escape_json_str(message)
        );
        Self::write_http_response_full(
            stream,
            status,
            "application/json; charset=utf-8",
            cors_origin,
            &[("Cache-Control", "no-store")],
            body.as_bytes(),
        )
    }

    fn handle_session_sse(
        state: &DesktopAppState,
        stream: &mut TcpStream,
        cors_origin: &str,
        session_id: &str,
        initial_cursor: u64,
    ) -> std::io::Result<()> {
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: {}\r\nX-Accel-Buffering: no\r\n\r\n",
            cors_origin
        );
        stream.write_all(header.as_bytes())?;
        stream.flush()?;

        let mut cursor = initial_cursor;
        let mut seen_gen = 0u64;
        let mut last_status = String::new();
        let mut last_ext_id = String::new();
        let mut stream_pid = None;
        let mut cached_origin = state.runner.busy_origin(session_id);
        let mut last_keepalive = Instant::now();
        let mut missing_ticks = 0u32;

        loop {
            if let Some((status, pid, external_session_id, next_event_seq, delta_events, raw_line_count)) =
                state.runner.snapshot_delta_since(session_id, cursor)
            {
                missing_ticks = 0;
                if cached_origin.is_none() {
                    cached_origin = state
                        .get_session_stream_with_seq(session_id)
                        .map(|s| s.snapshot.origin);
                }
                let origin = cached_origin.unwrap_or(SessionOrigin::Direct);
                if stream_pid.is_some() && stream_pid != pid {
                    let _ = stream.write_all(b"event: done\ndata: {\"status\":\"pid_changed\"}\n\n");
                    let _ = stream.flush();
                    break;
                }
                stream_pid = pid;

                let status_slug = match status {
                    agent_kanban_core::models::SessionStatus::Idle => "idle",
                    agent_kanban_core::models::SessionStatus::Running => "running",
                    agent_kanban_core::models::SessionStatus::AwaitingApproval => {
                        "awaiting_approval"
                    }
                    agent_kanban_core::models::SessionStatus::Completed => "completed",
                    agent_kanban_core::models::SessionStatus::Failed => "failed",
                };
                let ext_id = external_session_id.unwrap_or_default();
                if status_slug != last_status || ext_id != last_ext_id {
                    last_status = status_slug.to_string();
                    last_ext_id = ext_id.clone();
                    let status_json = format!(
                        r#"{{"session_id":"{}","process_status":"{}","pid":{},"direct":{},"orchestratorWorker":{},"externalSessionId":{},"rawLineCount":{}}}"#,
                        escape_json_str(session_id),
                        status_slug,
                        pid.unwrap_or(0),
                        origin == SessionOrigin::Direct,
                        origin == SessionOrigin::OrchestratorWorker,
                        if ext_id.is_empty() {
                            "null".to_string()
                        } else {
                            format!("\"{}\"", escape_json_str(&ext_id))
                        },
                        raw_line_count
                    );
                    let frame = format!("event: status\ndata: {}\n\n", status_json);
                    stream.write_all(frame.as_bytes())?;
                    stream.flush()?;
                }
                let first_delta_seq = next_event_seq.saturating_sub(delta_events.len() as u64);
                for (offset, ev) in delta_events.iter().enumerate() {
                    let seq = first_delta_seq.saturating_add(offset as u64);
                    let ev_json = Self::serialize_event(ev);
                    let frame = format!("id: {}\nevent: session_event\ndata: {}\n\n", seq + 1, ev_json);
                    stream.write_all(frame.as_bytes())?;
                }
                cursor = next_event_seq;
                if matches!(
                    status,
                    agent_kanban_core::models::SessionStatus::Completed
                        | agent_kanban_core::models::SessionStatus::Failed
                ) {
                    if origin == SessionOrigin::Direct {
                        state.orchestrator.reconcile_direct_turn_finished(session_id);
                        if let Some(snap_seq) = state.get_session_stream_with_seq(session_id) {
                            state.reconcile_direct_turn_spine(
                                session_id,
                                &snap_seq.snapshot,
                                snap_seq.base_event_seq,
                            );
                        }
                    }
                    let frame = format!("event: done\ndata: {{\"status\":\"{}\"}}\n\n", status_slug);
                    stream.write_all(frame.as_bytes())?;
                    stream.flush()?;
                    break;
                }
                if last_keepalive.elapsed() >= Duration::from_secs(5) {
                    stream.write_all(b": keepalive\n\n")?;
                    last_keepalive = Instant::now();
                }
                stream.flush()?;
                seen_gen = state.runner.wait_for_session_change(
                    session_id,
                    seen_gen,
                    Duration::from_secs(5),
                );
            } else {
                missing_ticks += 1;
                if missing_ticks > 50 {
                    let _ = stream.write_all(b"event: done\ndata: {\"status\":\"not_found\"}\n\n");
                    let _ = stream.flush();
                    break;
                }
                if last_keepalive.elapsed() >= Duration::from_secs(5) {
                    stream.write_all(b": keepalive\n\n")?;
                    stream.flush()?;
                    last_keepalive = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Ok(())
    }

    fn handle_pty_sse(
        state: &DesktopAppState,
        stream: &mut TcpStream,
        cors_origin: &str,
        pty_id: &str,
        mut offset: usize,
    ) -> std::io::Result<()> {
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: {}\r\nX-Accel-Buffering: no\r\n\r\n",
            cors_origin
        );
        stream.write_all(header.as_bytes())?;
        stream.flush()?;

        let mut last_keepalive = Instant::now();
        loop {
            let Some(res) = state.pty_manager.poll(pty_id, offset) else {
                stream.write_all(b"event: exit\ndata: {\"alive\":false,\"error\":\"not_found\"}\n\n")?;
                stream.flush()?;
                break;
            };
            if !res.output.is_empty() || !res.alive {
                offset = res.next_offset;
                let data = format!(
                    r#"{{"ptyId":"{}","output":"{}","nextOffset":{},"alive":{},"exitCode":{},"cwd":"{}","pid":{}}}"#,
                    escape_json_str(&res.pty_id),
                    escape_json_str(&res.output),
                    res.next_offset,
                    res.alive,
                    res.exit_code
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "null".to_string()),
                    escape_json_str(&res.cwd),
                    res.pid
                );
                let frame = format!("event: output\ndata: {}\n\n", data);
                stream.write_all(frame.as_bytes())?;
                stream.flush()?;
                if !res.alive {
                    stream.write_all(b"event: exit\ndata: {\"alive\":false}\n\n")?;
                    stream.flush()?;
                    break;
                }
            }
            if last_keepalive.elapsed() >= Duration::from_secs(5) {
                stream.write_all(b": keepalive\n\n")?;
                stream.flush()?;
                last_keepalive = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    pub fn resolve_confined_path(
        base_root: &str,
        raw_path: &str,
        allow_nonexistent: bool,
    ) -> Result<PathBuf, String> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err("invalid empty or null-byte path".to_string());
        }
        let canon_base = std::fs::canonicalize(base_root)
            .map_err(|_| format!("base root '{}' does not exist", base_root))?;

        if Path::new(trimmed)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err("parent traversal '..' is not allowed".to_string());
        }

        let candidate = if Path::new(trimmed).is_absolute() {
            PathBuf::from(trimmed)
        } else {
            canon_base.join(trimmed)
        };

        if let Ok(resolved) = std::fs::canonicalize(&candidate) {
            if !resolved.starts_with(&canon_base) {
                return Err("path escapes repository workspace boundary".to_string());
            }
            return Ok(resolved);
        }

        // Check if candidate itself is a symlink whose target escapes boundary
        if std::fs::symlink_metadata(&candidate).is_ok() {
            return Err("broken or unsafe symlink target outside workspace boundary".to_string());
        }

        if !allow_nonexistent {
            return Err("target file does not exist".to_string());
        }

        let mut missing_parts: Vec<std::ffi::OsString> = Vec::new();
        let mut cursor = candidate.as_path();
        loop {
            if let Ok(canon_anc) = std::fs::canonicalize(cursor) {
                if !canon_anc.starts_with(&canon_base) {
                    return Err("target parent escapes repository workspace boundary".to_string());
                }
                let mut rebuilt = canon_anc;
                for part in missing_parts.into_iter().rev() {
                    rebuilt.push(part);
                }
                return Ok(rebuilt);
            }
            if std::fs::symlink_metadata(cursor).is_ok() {
                return Err("unsafe symlink ancestor outside workspace boundary".to_string());
            }
            let Some(name) = cursor.file_name() else {
                return Err("invalid path hierarchy".to_string());
            };
            missing_parts.push(name.to_os_string());
            let Some(parent) = cursor.parent() else {
                return Err("path escapes root boundary".to_string());
            };
            cursor = parent;
        }
    }

    fn resolve_confined_base_dir(state: &DesktopAppState, requested: &str) -> Result<String, String> {
        let active_repo = state.current_repo_path();
        if requested.trim().is_empty() {
            return Ok(active_repo);
        }
        let canon_repo = std::fs::canonicalize(&active_repo)
            .unwrap_or_else(|_| PathBuf::from(&active_repo));
        let Ok(canon_req) = std::fs::canonicalize(requested.trim()) else {
            return Err("requested directory does not exist".to_string());
        };
        if canon_req.starts_with(&canon_repo) {
            return Ok(canon_req.to_string_lossy().to_string());
        }
        let mgr = state.current_worktree_mgr();
        for wt in mgr.list_worktrees() {
            if let Ok(canon_wt) = std::fs::canonicalize(&wt.path) {
                if canon_req == canon_wt || canon_req.starts_with(&canon_wt) {
                    return Ok(canon_req.to_string_lossy().to_string());
                }
            }
        }
        Err("requested working directory is outside active repository".to_string())
    }

    fn extract_query_param(full_path: &str, key: &str) -> Option<String> {
        let (_, qs) = full_path.split_once('?')?;
        let prefix = format!("{}=", key);
        for pair in qs.split('&') {
            if let Some(val) = pair.strip_prefix(&prefix) {
                return Some(Self::percent_decode(val));
            }
        }
        None
    }

    fn percent_decode(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Ok(s_hex), true) = (std::str::from_utf8(&bytes[i + 1..i + 3]), true) {
                    if let Ok(b) = u8::from_str_radix(s_hex, 16) {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                }
            } else if bytes[i] == b'+' {
                out.push(b' ');
                i += 1;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).to_string()
    }

    fn decode_base64(input: &str, max_decoded_bytes: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity((input.len() * 3) / 4);
        let mut buf: u32 = 0;
        let mut bits: u8 = 0;
        for b in input.bytes() {
            if b.is_ascii_whitespace() {
                continue;
            }
            if b == b'=' {
                break;
            }
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return Err("invalid base64 character".to_string()),
            };
            buf = (buf << 6) | u32::from(val);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(((buf >> bits) & 0xFF) as u8);
                if out.len() > max_decoded_bytes {
                    return Err("attachment exceeds 8MB limit".to_string());
                }
            }
        }
        Ok(out)
    }

    pub fn route_request(
        state: &DesktopAppState,
        method: &str,
        raw_target: &str,
        body: &str,
    ) -> String {
        let started = std::time::Instant::now();
        let (path, _query) = raw_target
            .split_once('?')
            .unwrap_or((raw_target, ""));
        let response = Self::route_api(state, method, path, raw_target, body);
        agent_kanban_core::metrics::observe_latency(
            "bridge.request",
            agent_kanban_core::metrics::Label::route(method, path),
            started.elapsed(),
        );
        response
    }

    fn route_api(state: &DesktopAppState, method: &str, path: &str, raw_target: &str, body: &str) -> String {
        Self::route_workspace(state, method, path, raw_target, body)
            .or_else(|| Self::route_projects(state, method, path, raw_target, body))
            .or_else(|| Self::route_worktree(state, method, path, raw_target, body))
            .or_else(|| Self::route_worktree_reclaim(state, method, path, body))
            .or_else(|| Self::route_harness(state, method, path, raw_target, body))
            .or_else(|| Self::route_browser(state, method, path, raw_target, body))
            .or_else(|| Self::route_pr_watch(state, method, path, raw_target, body))
            .or_else(|| Self::route_resident(state, method, path, raw_target, body))
            .or_else(|| Self::route_session(state, method, path, raw_target, body))
            .or_else(|| Self::route_reply(state, method, path, raw_target, body))
            .unwrap_or_else(|| r#"{"error":"not_found"}"#.to_string())
    }

    fn status_reason(status: u16) -> &'static str {
        match status {
            200 => "OK",
            201 => "Created",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            413 => "Payload Too Large",
            431 => "Request Header Fields Too Large",
            _ => "Internal Server Error",
        }
    }

    fn write_http_response_full(
        stream: &mut TcpStream,
        status: u16,
        content_type: &str,
        cors_origin: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
    ) -> std::io::Result<()> {
        let mut extras = String::new();
        for (k, v) in extra_headers {
            extras.push_str(k);
            extras.push_str(": ");
            extras.push_str(v);
            extras.push_str("\r\n");
        }
        let header = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nAccess-Control-Allow-Origin: {}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, X-Chiasma-Token, Authorization\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
            status,
            Self::status_reason(status),
            content_type,
            cors_origin,
            extras,
            body.len(),
        );
        stream.write_all(header.as_bytes())?;
        stream.write_all(body)?;
        stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_kanban_core::json::JsonValue;

    fn send_raw_http(state: Arc<DesktopAppState>, raw_req: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("ephemeral bind");
        let addr = listener.local_addr().unwrap();
        let st = Arc::clone(&state);
        let h = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = LocalBridgeServer::handle_client(st, stream);
            }
        });
        let mut client = TcpStream::connect(addr).expect("connect");
        client.write_all(raw_req.as_bytes()).unwrap();
        client.flush().unwrap();
        let mut resp = String::new();
        let _ = client.read_to_string(&mut resp);
        let _ = h.join();
        resp
    }

    #[test]
    fn test_workspace_autosave_can_grow_past_general_http_body_limit() {
        let repo = std::env::temp_dir().join(format!(
            "chiasma-test-large-autosave-{}",
            std::process::id()
        ));
        let state = Arc::new(DesktopAppState::new(repo.to_str().unwrap()));
        let repository = escape_json_str(&state.current_repo_path());
        let snapshot = |version, logs: &str| {
            format!(
                r#"{{"workspaceRepository":"{repository}","workspaceSaveVersion":{version},"quickSessions":[{{"id":"quick","sessionLogs":[{logs}]}}]}}"#
            )
        };
        let assistant_log =
            |content: &str| format!(r#"{{"role":"assistant","content":"{content}"}}"#);
        let previous_content =
            "a".repeat(MAX_HTTP_BODY_BYTES - snapshot(10, &assistant_log("")).len() - 1);
        let previous_log = assistant_log(&previous_content);
        let old_snapshot = snapshot(10, &previous_log);
        let new_snapshot = snapshot(
            11,
            &format!(r#"{previous_log},{{"role":"user","content":"追加した発言"}}"#),
        );
        assert_eq!(old_snapshot.len(), MAX_HTTP_BODY_BYTES - 1);
        assert!(new_snapshot.len() > MAX_HTTP_BODY_BYTES);

        let path = repo.join(".chiasma/workspace-state.json");
        std::fs::write(&path, &old_snapshot).unwrap();
        let response = send_raw_http(
            Arc::clone(&state),
            &format!(
                "POST /api/workspace/state HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nX-Chiasma-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{new_snapshot}",
                state.auth_token,
                new_snapshot.len()
            ),
        );
        let saved = std::fs::read_to_string(&path).unwrap();
        let externalized_logs = repo.join(".chiasma/sessions/quick.json");
        assert!(response.starts_with("HTTP/1.1 200 "), "{response}");
        assert!(response.ends_with(r#"{"status":"ok"}"#), "{response}");
        assert!(
            saved == new_snapshot || externalized_logs.is_file(),
            "the complete snapshot must be persisted (inline or externalized)"
        );

        drop(state);
        let restarted = Arc::new(DesktopAppState::new(repo.to_str().unwrap()));
        let request = format!(
            "GET /api/workspace/restore HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nX-Chiasma-Token: {}\r\n\r\n",
            restarted.auth_token
        );
        let response = send_raw_http(restarted, &request);
        std::fs::remove_dir_all(repo).unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 "), "{headers}");
        let restored = agent_kanban_core::json::JsonValue::parse(body).unwrap();
        assert_eq!(restored.get("hasSavedState").and_then(|value| value.as_bool()), Some(true));
        assert!(
            restored.get("state") == agent_kanban_core::json::JsonValue::parse(&new_snapshot).ok().as_ref(),
            "a fresh bridge must restore the entire snapshot"
        );
    }

    #[test]
    fn test_http_body_limits_and_chunked_framing() {
        let mut valid = &b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"[..];
        assert_eq!(
            LocalBridgeServer::read_chunked_body(&mut valid, 5).unwrap(),
            b"abcde"
        );
        let mut oversized = &b"3\r\nabc\r\n3\r\n"[..];
        assert_eq!(
            LocalBridgeServer::read_chunked_body(&mut oversized, 5).unwrap_err().0,
            413
        );
        let mut incomplete = &b"3\r\nab"[..];
        assert_eq!(
            LocalBridgeServer::read_chunked_body(&mut incomplete, 5).unwrap_err().0,
            400
        );

        let repo = std::env::temp_dir().join(format!(
            "chiasma-test-body-limits-{}",
            std::process::id()
        ));
        let state = Arc::new(DesktopAppState::new(repo.to_str().unwrap()));
        for (endpoint, length, token, status) in [
            (
                "/api/settings/global",
                MAX_HTTP_BODY_BYTES + 1,
                state.auth_token.as_str(),
                413,
            ),
            (
                "/api/workspace/state",
                MAX_WORKSPACE_SAVE_BYTES + 1,
                state.auth_token.as_str(),
                413,
            ),
            ("/api/workspace/state", MAX_HTTP_BODY_BYTES + 1, "invalid", 401),
        ] {
            let response = send_raw_http(
                Arc::clone(&state),
                &format!(
                    "POST {endpoint} HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nX-Chiasma-Token: {token}\r\nContent-Length: {length}\r\n\r\n"
                ),
            );
            assert!(response.starts_with(&format!("HTTP/1.1 {status} ")), "{response}");
        }
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn test_http_auth_origin_traversal_and_pty_roundtrip() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "chiasma-test-http-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let state = Arc::new(DesktopAppState::new(&tmp_dir.to_string_lossy()));

        // 1. Unauthenticated /api/* must return 401 Unauthorized
        let unauth = send_raw_http(
            Arc::clone(&state),
            "GET /api/workspace/info HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nConnection: close\r\n\r\n",
        );
        assert!(unauth.starts_with("HTTP/1.1 401 "), "got: {}", unauth);

        // 2. Evil Origin must return 403 Forbidden
        let bad_origin = send_raw_http(
            Arc::clone(&state),
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nOrigin: https://evil.example\r\nX-Chiasma-Token: {}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                state.auth_token
            ),
        );
        assert!(bad_origin.starts_with("HTTP/1.1 403 "), "got: {}", bad_origin);

        // 3. Authenticated request with valid Host returns 200 OK
        let authed = send_raw_http(
            Arc::clone(&state),
            &format!(
                "GET /api/toolchains HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nX-Chiasma-Token: {}\r\nConnection: close\r\n\r\n",
                state.auth_token
            ),
        );
        assert!(authed.starts_with("HTTP/1.1 200 "), "got: {}", authed);

        // 4. Path traversal confinement on file-read & file-write
        let trav1 = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/file-read",
            r#"{"file_path":"../etc/passwd"}"#,
        );
        assert!(trav1.contains(r#""status":"error""#));
        let trav2 = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/workspace/file-read",
            r#"{"file_path":"/etc/hosts"}"#,
        );
        assert!(trav2.contains(r#""status":"error""#));

        // 5. PTY create -> write -> poll -> close round-trip
        let pty_create = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/pty/create",
            r#"{"cols":80,"rows":24}"#,
        );
        let pty_json = JsonValue::parse(&pty_create).unwrap();
        let pty_id = pty_json
            .get("ptyId")
            .and_then(|v| v.as_str())
            .expect("ptyId returned");
        let _ = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/pty/write",
            &format!(r#"{{"pty_id":"{}","data":"echo CHIASMA_PTY_OK\n"}}"#, pty_id),
        );
        let mut saw_marker = false;
        let mut offset = 0usize;
        let mut combined = String::new();
        for _ in 0..30 {
            let poll_resp = LocalBridgeServer::route_request(
                &state,
                "GET",
                &format!("/api/pty/poll/{}?offset={}", pty_id, offset),
                "",
            );
            if let Ok(pj) = JsonValue::parse(&poll_resp) {
                if let Some(s) = pj.get("output").and_then(|v| v.as_str()) {
                    combined.push_str(s);
                }
                if let Some(next_off) = pj.get("nextOffset").and_then(|v| v.as_f64()) {
                    offset = next_off as usize;
                }
                if combined.contains("CHIASMA_PTY_OK") {
                    saw_marker = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/pty/close",
            &format!(r#"{{"pty_id":"{}"}}"#, pty_id),
        );
        assert!(saw_marker, "expected CHIASMA_PTY_OK in PTY output, got: {:?}", combined);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_hardened_host_origin_and_git_path_and_pr_ready_validation() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "chiasma-test-sec-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(tmp_dir.join(".git")).unwrap();
        std::fs::write(tmp_dir.join(".git/config"), "[core]\n").unwrap();
        let state = Arc::new(DesktopAppState::new(&tmp_dir.to_string_lossy()));

        // Missing Host header must be rejected with 403
        let missing_host = send_raw_http(
            Arc::clone(&state),
            &format!(
                "GET /api/toolchains HTTP/1.1\r\nX-Chiasma-Token: {}\r\nConnection: close\r\n\r\n",
                state.auth_token
            ),
        );
        assert!(missing_host.starts_with("HTTP/1.1 403 "), "got: {}", missing_host);

        // Spoofed Host header must be rejected with 403
        for bad_host in ["localhost:@evil.com", "evil.example:43110", "[::1]:abc"] {
            let resp = send_raw_http(
                Arc::clone(&state),
                &format!(
                    "GET /api/toolchains HTTP/1.1\r\nHost: {bad_host}\r\nX-Chiasma-Token: {}\r\nConnection: close\r\n\r\n",
                    state.auth_token
                ),
            );
            assert!(resp.starts_with("HTTP/1.1 403 "), "host={bad_host} got: {resp}");
        }

        // Hardened Origin checks
        for bad_origin in [
            "http://localhost:@evil.com",
            "http://localhost:80@evil.com",
            "chiasma://app.evil.com",
            "chiasma://localhost.evil.com",
            "http://localhost/evil",
            "https://evil.com",
        ] {
            assert!(
                !LocalBridgeServer::is_allowed_origin(bad_origin),
                "origin should be rejected: {bad_origin}"
            );
            let resp = send_raw_http(
                Arc::clone(&state),
                &format!(
                    "GET /api/toolchains HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nOrigin: {bad_origin}\r\nX-Chiasma-Token: {}\r\nConnection: close\r\n\r\n",
                    state.auth_token
                ),
            );
            assert!(resp.starts_with("HTTP/1.1 403 "), "origin={bad_origin} got: {resp}");
        }

        for good_origin in [
            "http://127.0.0.1:43110",
            "http://localhost:5173",
            "http://[::1]:43110",
            "chiasma://app",
            "chiasma://localhost",
        ] {
            assert!(
                LocalBridgeServer::is_allowed_origin(good_origin),
                "origin should be allowed: {good_origin}"
            );
        }

        // Loopback GET / must remain functional
        let root_resp = send_raw_http(
            Arc::clone(&state),
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nConnection: close\r\n\r\n",
        );
        assert!(root_resp.starts_with("HTTP/1.1 200 "), "got: {}", root_resp);

        // Case-insensitive .GIT write & delete rejection
        for rel in [".GIT/config", ".git/hooks/pre-commit", "sub/.Git/HEAD"] {
            let write_resp = LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/workspace/file-write",
                &format!(r#"{{"file_path":"{rel}","content":"pwned"}}"#),
            );
            assert!(write_resp.contains(r#""status":"error""#), "write {rel}: {write_resp}");

            let del_resp = LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/workspace/file-delete",
                &format!(r#"{{"file_path":"{rel}"}}"#),
            );
            assert!(del_resp.contains(r#""status":"error""#), "delete {rel}: {del_resp}");
        }
        assert_eq!(std::fs::read_to_string(tmp_dir.join(".git/config")).unwrap(), "[core]\n");

        // pr-ready flag injection rejection
        for bad_branch in ["--help", "-f", "main --repo=evil/repo"] {
            let pr_resp = LocalBridgeServer::route_request(
                &state,
                "POST",
                "/api/worktree/pr-ready",
                &format!(r#"{{"branch":"{bad_branch}"}}"#),
            );
            assert!(pr_resp.contains(r#""status":"error""#), "branch={bad_branch}: {pr_resp}");
        }

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_session_routes_validation_approval_error_and_subagent_repo_switch() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-server-p0-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_a = tmp_base.join("repo-a");
        let repo_b = tmp_base.join("repo-b");
        for repo in [&repo_a, &repo_b] {
            std::fs::create_dir_all(repo).unwrap();
            let _ = std::process::Command::new("git")
                .args(["init", "--initial-branch=main"])
                .current_dir(repo)
                .output();
            let _ = std::process::Command::new("git")
                .args(["-c", "user.name=QA", "-c", "user.email=qa@example.invalid", "commit", "--allow-empty", "-m", "init"])
                .current_dir(repo)
                .output();
        }
        let state = DesktopAppState::new(repo_a.to_str().unwrap());

        for endpoint in [
            "/api/session/run",
            "/api/session/stop",
            "/api/session/input",
            "/api/session/approval",
            "/api/session/spawn",
            "/api/subagent/spawn",
        ] {
            let resp = LocalBridgeServer::route_request(&state, "POST", endpoint, "{bad-json");
            assert!(
                resp.contains(r#""status":"error""#) && resp.contains("invalid_json"),
                "endpoint={endpoint} resp={resp}"
            );
        }

        // Approval on missing session must return error instead of recorded_offline
        let approval_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/session/approval",
            r#"{"session_id":"missing-sess","request_id":"req-1","approved":true}"#,
        );
        assert!(
            approval_resp.contains(r#""status":"error""#) && approval_resp.contains(r#""rpc_status":"failed""#),
            "approval_resp={approval_resp}"
        );

        // Subagent execution tracking survives repo switch & cascade stop marks cancelled
        let exec_id = state
            .track_subagent_execution("child-1", 999999, Some("parent-1"))
            .unwrap();
        state.switch_repository(repo_b.to_str().unwrap()).unwrap();
        assert!(
            state.read_subagent_execution(&exec_id).is_some(),
            "subagent execution must remain readable after repo switch"
        );
        state.stop_child_subagents("parent-1");
        let map = lock_or_recover(&state.subagent_executions);
        assert!(map.get(&exec_id).is_some_and(|e| e.cancelled.load(std::sync::atomic::Ordering::Relaxed)));

        let _ = std::fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_session_stream_and_sse_continue_past_4000_events() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-stream-4k-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp_base).unwrap();
        let state = Arc::new(DesktopAppState::new(tmp_base.to_str().unwrap()));
        let session_id = "sess-stream-4k";

        let cmd = agent_kanban_core::adapters::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"awk 'BEGIN{for(i=0;i<4000;i++) printf "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ev-%d\"}]}}\n", i}' && sleep 0.3 && awk 'BEGIN{for(i=4000;i<4020;i++) printf "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ev-%d\"}]}}\n", i}'"#.to_string(),
            ],
            cwd: tmp_base.to_string_lossy().to_string(),
            mode: agent_kanban_core::models::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process(
                session_id,
                agent_kanban_core::models::AgentKind::ClaudeCode,
                &cmd,
                &[],
            )
            .unwrap();

        // Connect SSE while the process is running so cursor crosses the 4,000-event ring eviction boundary.
        let sse_req = format!(
            "GET /api/session/events/{}?token={} HTTP/1.1\r\nHost: 127.0.0.1:43110\r\nConnection: close\r\n\r\n",
            session_id, state.auth_token
        );
        let sse_response = send_raw_http(Arc::clone(&state), &sse_req);
        assert!(sse_response.starts_with("HTTP/1.1 200 "), "{sse_response}");
        assert!(
            sse_response.contains("id: 4001\n"),
            "SSE must continue past 4,000 events without freezing"
        );
        assert!(
            sse_response.contains("ev-4019"),
            "SSE must deliver events past 4,000"
        );
        assert!(
            sse_response.contains("event: done\n"),
            "SSE must emit done event after completion"
        );

        // Verify HTTP incremental polling (/api/session/stream?since=4000) omits raw_lines by default.
        let stream_resp = LocalBridgeServer::route_request(
            &state,
            "GET",
            &format!("/api/session/stream/{}?since=4000&include_git=0", session_id),
            "",
        );
        let parsed = JsonValue::parse(&stream_resp).unwrap();
        assert_eq!(parsed.get("status").and_then(|v| v.as_str()), Some("ok"));
        let next_cursor = parsed
            .get("nextCursor")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as u64;
        assert!(
            next_cursor >= 4020,
            "expected nextCursor >= 4020, got {next_cursor}"
        );
        let events = parsed.get("events").and_then(|v| v.as_array()).unwrap();
        assert!(
            events.len() >= 20,
            "expected >= 20 events after since=4000, got {}",
            events.len()
        );
        let default_raw = parsed.get("raw_lines").and_then(|v| v.as_array()).unwrap();
        assert!(
            default_raw.is_empty(),
            "expected raw_lines omitted unless include_raw=1, got {}",
            default_raw.len()
        );

        let stream_raw_resp = LocalBridgeServer::route_request(
            &state,
            "GET",
            &format!(
                "/api/session/stream/{}?since=4000&include_git=0&include_raw=1",
                session_id
            ),
            "",
        );
        let parsed_raw = JsonValue::parse(&stream_raw_resp).unwrap();
        let raw_lines = parsed_raw.get("raw_lines").and_then(|v| v.as_array()).unwrap();
        assert!(
            raw_lines.len() >= 20,
            "expected >= 20 raw_lines with include_raw=1, got {}",
            raw_lines.len()
        );

        let _ = std::fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_workspace_files_worktree_path_includes_untracked() {
        let tmp = std::env::temp_dir().join(format!("chiasma-wt-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let repo_str = tmp.to_string_lossy().to_string();
        assert!(std::process::Command::new("git")
            .args(["init"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        std::fs::write(tmp.join("README.md"), "init\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "README.md"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());

        let state = DesktopAppState::new(&repo_str);
        let mgr = state.current_worktree_mgr();
        let wt_path = tmp.join(".worktrees/wt-files");
        let wt = agent_kanban_core::models::WorktreeInfo {
            branch: "feat/wt-files".to_string(),
            base_branch: "HEAD".to_string(),
            path: wt_path.to_string_lossy().to_string(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        };
        mgr.create_worktree(&wt).unwrap();
        std::fs::write(std::path::Path::new(&wt.path).join("untracked_wt.ts"), "export {};\n")
            .unwrap();

        let resp = LocalBridgeServer::route_request(
            &state,
            "GET",
            &format!("/api/workspace/files?worktree_path={}", wt.path),
            "",
        );
        let parsed = JsonValue::parse(&resp).unwrap();
        assert_eq!(parsed.get("status").and_then(|v| v.as_str()), Some("ok"));
        let files: Vec<&str> = parsed
            .get("files")
            .and_then(|v| v.as_array())
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(
            files.contains(&"untracked_wt.ts"),
            "expected untracked_wt.ts in {files:?}"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_worktree_stage_and_remove_by_branch() {
        let tmp = std::env::temp_dir().join(format!("chiasma-wt-stage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let repo_str = tmp.to_string_lossy().to_string();
        assert!(std::process::Command::new("git")
            .args(["init"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        std::fs::write(tmp.join("README.md"), "init\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "README.md"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&tmp)
            .status()
            .unwrap()
            .success());

        let state = DesktopAppState::new(&repo_str);
        let mgr = state.current_worktree_mgr();
        let wt_path = tmp.join(".worktrees/stage-remove");
        let wt = agent_kanban_core::models::WorktreeInfo {
            branch: "feat/stage-remove".to_string(),
            base_branch: "HEAD".to_string(),
            path: wt_path.to_string_lossy().to_string(),
            additions: 0,
            deletions: 0,
            modified_files: Vec::new(),
            file_stats: Vec::new(),
            is_clean: true,
        };
        mgr.create_worktree(&wt).unwrap();
        std::fs::write(std::path::Path::new(&wt.path).join("staged.txt"), "hello\n").unwrap();

        let stage_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/stage",
            &format!(
                r#"{{"worktree_path":"{}","paths":["staged.txt"],"stage":true}}"#,
                escape_json_str(&wt.path)
            ),
        );
        assert!(stage_resp.contains(r#""status":"ok""#), "{stage_resp}");
        let st_out = std::process::Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&wt.path)
            .output()
            .unwrap();
        let st_str = String::from_utf8_lossy(&st_out.stdout);
        assert!(st_str.contains("A  staged.txt"), "expected staged, got: {st_str}");

        let unstage_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/stage",
            &format!(
                r#"{{"worktree_path":"{}","paths":["staged.txt"],"stage":false}}"#,
                escape_json_str(&wt.path)
            ),
        );
        assert!(unstage_resp.contains(r#""status":"ok""#), "{unstage_resp}");

        let rm_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/remove",
            r#"{"branch":"feat/stage-remove"}"#,
        );
        assert!(rm_resp.contains(r#""status":"ok""#), "{rm_resp}");
        assert!(
            !std::path::Path::new(&wt.path).exists(),
            "worktree directory should be removed"
        );
        let br_out = std::process::Command::new("git")
            .args(["branch", "--list", "feat/stage-remove"])
            .current_dir(&tmp)
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&br_out.stdout).trim().is_empty(),
            "local branch should be deleted"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_sse_since_delta_delivery() {
        let tmp = std::env::temp_dir().join(format!("chiasma-sse-since-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let state = Arc::new(DesktopAppState::new(&tmp.to_string_lossy()));
        let session_id = "sse-since-delta";

        let script = r#"for i in $(seq 1 5); do printf '{"type":"assistant","message":{"content":[{"type":"text","text":"msg-%s"}]}}\n' "$i"; done"#;
        let cmd = agent_kanban_core::adapters::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            cwd: tmp.to_string_lossy().to_string(),
            mode: agent_kanban_core::models::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process(
                session_id,
                agent_kanban_core::models::AgentKind::ClaudeCode,
                &cmd,
                &[],
            )
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(snap) = state.runner.snapshot(session_id) {
                if matches!(
                    snap.status,
                    agent_kanban_core::models::SessionStatus::Completed
                ) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let st = Arc::clone(&state);
        let srv = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = LocalBridgeServer::handle_client(st, stream);
            }
        });
        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!(
            "GET /api/session/events/{}?since=3 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Chiasma-Token: {}\r\n\r\n",
            session_id,
            addr.port(),
            state.auth_token
        );
        client.write_all(req.as_bytes()).unwrap();
        let mut sse_body = String::new();
        let _ = client.read_to_string(&mut sse_body);
        let _ = srv.join();

        assert!(!sse_body.contains("msg-1"), "should skip msg-1: {sse_body}");
        assert!(!sse_body.contains("msg-2"), "should skip msg-2: {sse_body}");
        assert!(!sse_body.contains("msg-3"), "should skip msg-3: {sse_body}");
        assert!(sse_body.contains("msg-4"), "should include msg-4: {sse_body}");
        assert!(sse_body.contains("msg-5"), "should include msg-5: {sse_body}");
        assert!(sse_body.contains("event: done\n"), "{sse_body}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_sse_last_event_id_overrides_since() {
        let tmp = std::env::temp_dir().join(format!("chiasma-sse-leid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let state = Arc::new(DesktopAppState::new(&tmp.to_string_lossy()));
        let session_id = "sse-leid-delta";

        let script = r#"for i in $(seq 1 5); do printf '{"type":"assistant","message":{"content":[{"type":"text","text":"leid-%s"}]}}\n' "$i"; done"#;
        let cmd = agent_kanban_core::adapters::AgentLaunchCommand {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            cwd: tmp.to_string_lossy().to_string(),
            mode: agent_kanban_core::models::SessionMode::StructuredStream,
        };
        state
            .runner
            .spawn_session_process(
                session_id,
                agent_kanban_core::models::AgentKind::ClaudeCode,
                &cmd,
                &[],
            )
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(snap) = state.runner.snapshot(session_id) {
                if matches!(
                    snap.status,
                    agent_kanban_core::models::SessionStatus::Completed
                ) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let st = Arc::clone(&state);
        let srv = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = LocalBridgeServer::handle_client(st, stream);
            }
        });
        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!(
            "GET /api/session/events/{}?since=0 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Chiasma-Token: {}\r\nLast-Event-ID: 4\r\n\r\n",
            session_id,
            addr.port(),
            state.auth_token
        );
        client.write_all(req.as_bytes()).unwrap();
        let mut sse_body = String::new();
        let _ = client.read_to_string(&mut sse_body);
        let _ = srv.join();

        assert!(!sse_body.contains("leid-4"), "should skip leid-4: {sse_body}");
        assert!(sse_body.contains("leid-5"), "should include leid-5: {sse_body}");
        assert!(sse_body.contains("event: done\n"), "{sse_body}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_worktree_commit_message_and_stale_remove() {
        let tmp = std::env::temp_dir().join(format!("chiasma-wt-cm-rm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&tmp)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
        };
        run_git(&["init", "-b", "main"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        std::fs::write(tmp.join("README.md"), "init\n").unwrap();
        run_git(&["add", "README.md"]);
        run_git(&["commit", "-m", "init"]);

        let state = DesktopAppState::new(&tmp.to_string_lossy());
        let ensure_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/ensure",
            r#"{"card_id":"cm-rm-1","title":"commit-msg","branch":"feat/cm-rm-1"}"#,
        );
        let parsed_ensure = JsonValue::parse(&ensure_resp).unwrap();
        let wt_path = parsed_ensure.get("path").and_then(|v| v.as_str()).unwrap().to_string();
        std::fs::create_dir_all(std::path::Path::new(&wt_path).join("src")).unwrap();
        std::fs::write(std::path::Path::new(&wt_path).join("src/app.ts"), "export const x = 1;\n").unwrap();

        let cm_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/commit-message",
            &format!(r#"{{"worktree_path":"{}"}}"#, escape_json_str(&wt_path)),
        );
        assert!(cm_resp.contains(r#""status":"ok""#), "{cm_resp}");
        assert!(cm_resp.contains(r#""source":"heuristic""#), "{cm_resp}");
        assert!(cm_resp.contains("feat: update app.ts"), "{cm_resp}");

        // Delete the worktree directory on disk, then verify /api/worktree/remove prunes it cleanly.
        std::fs::remove_dir_all(&wt_path).unwrap();
        let rm_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/remove",
            &format!(r#"{{"worktree_path":"{}","branch":"feat/cm-rm-1"}}"#, escape_json_str(&wt_path)),
        );
        assert!(rm_resp.contains(r#""status":"ok""#), "{rm_resp}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_worktree_remove_card_id_fallback_preserves_siblings_and_inferred_branch() {
        let tmp = std::env::temp_dir().join(format!("chiasma-wt-card-rm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(args)
                .current_dir(&tmp)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        };
        run_git(&["init", "-b", "main"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        std::fs::write(tmp.join("README.md"), "init\n").unwrap();
        run_git(&["add", "README.md"]);
        run_git(&["commit", "-m", "init"]);

        let state = DesktopAppState::new(&tmp.to_string_lossy());
        let ensure_a = JsonValue::parse(&LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/ensure",
            r#"{"card_id":"session-1796130000001","title":"sibling-a"}"#,
        ))
        .unwrap();
        let ensure_b = JsonValue::parse(&LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/ensure",
            r#"{"card_id":"session-1796130000002","title":"sibling-b"}"#,
        ))
        .unwrap();
        let path_a = ensure_a.get("path").and_then(|v| v.as_str()).unwrap().to_string();
        let branch_a = ensure_a.get("branch").and_then(|v| v.as_str()).unwrap().to_string();
        let path_b = ensure_b.get("path").and_then(|v| v.as_str()).unwrap().to_string();
        let branch_b = ensure_b.get("branch").and_then(|v| v.as_str()).unwrap().to_string();
        assert!(std::path::Path::new(&path_a).exists());
        assert!(std::path::Path::new(&path_b).exists());
        assert!(branch_a.starts_with("feat/session-179613-"), "{branch_a}");
        assert!(branch_b.starts_with("feat/session-179613-"), "{branch_b}");

        // Non-existent sibling sharing the 14-char prefix must not remove either worktree or branch.
        let miss_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/remove",
            r#"{"card_id":"session-1796130000003"}"#,
        );
        assert!(miss_resp.contains(r#""status":"ok""#), "{miss_resp}");
        assert!(std::path::Path::new(&path_a).exists(), "sibling A should remain");
        assert!(std::path::Path::new(&path_b).exists(), "sibling B should remain");
        assert!(!run_git(&["branch", "--list", &branch_a]).trim().is_empty());
        assert!(!run_git(&["branch", "--list", &branch_b]).trim().is_empty());

        // Removing card A by card_id alone removes only A's worktree, keeping A's inferred branch and all of B.
        let rm_a_resp = LocalBridgeServer::route_request(
            &state,
            "POST",
            "/api/worktree/remove",
            r#"{"card_id":"session-1796130000001"}"#,
        );
        assert!(rm_a_resp.contains(r#""status":"ok""#), "{rm_a_resp}");
        assert!(!std::path::Path::new(&path_a).exists(), "card A worktree should be removed");
        assert!(
            !run_git(&["branch", "--list", &branch_a]).trim().is_empty(),
            "inferred branch for card A should be kept"
        );
        assert!(std::path::Path::new(&path_b).exists(), "sibling B worktree should remain");
        assert!(
            !run_git(&["branch", "--list", &branch_b]).trim().is_empty(),
            "sibling B branch should remain"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[expect(clippy::cognitive_complexity, reason = "テストケース：段階的分割対象")]
    fn test_remote_access_companion_api_only_blocks_web_browsers() {
        let tmp = std::env::temp_dir().join(format!(
            "chiasma-remote-auth-companion-api-only-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let state = Arc::new(DesktopAppState::new(tmp.to_str().unwrap()));

        let send_raw = |raw_req: &str| -> String {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let state_ref = Arc::clone(&state);
            let req_owned = raw_req.to_string();
            let srv = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let _ = LocalBridgeServer::handle_client(state_ref, stream);
            });
            let mut client = TcpStream::connect(addr).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            client.write_all(req_owned.as_bytes()).unwrap();
            client.flush().unwrap();
            let mut resp = String::new();
            let _ = client.read_to_string(&mut resp);
            let _ = srv.join();
            resp
        };

        // 1. Remote disabled -> Tailscale Host rejected with 403
        let r1 = send_raw("GET /api/workspace/info HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nConnection: close\r\n\r\n");
        assert!(r1.starts_with("HTTP/1.1 403"), "{r1}");

        // 2. Remote enabled -> Web UI & static assets from Tailscale Host are ALWAYS blocked with 403 (even with ?token=)
        state.set_remote_access_enabled(true);
        let r2_root = send_raw("GET / HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nConnection: close\r\n\r\n");
        assert!(r2_root.starts_with("HTTP/1.1 403"), "{r2_root}");
        assert!(!r2_root.contains(&state.auth_token));
        assert!(!r2_root.contains("Set-Cookie:"));

        let r2_token_root = send_raw(&format!(
            "GET /?token={} HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nConnection: close\r\n\r\n",
            state.auth_token
        ));
        assert!(r2_token_root.starts_with("HTTP/1.1 403"), "{r2_token_root}");
        assert!(!r2_token_root.contains("Set-Cookie:"));

        let r2_js = send_raw(&format!(
            "GET /bundle.js HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            state.auth_token
        ));
        assert!(r2_js.starts_with("HTTP/1.1 403"), "{r2_js}");

        // 3. Remote enabled -> Browser Origin and CORS preflight OPTIONS are blocked with 403
        let r3_origin = send_raw(&format!(
            "GET /api/workspace/info HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nOrigin: http://100.101.102.103:43110\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            state.auth_token
        ));
        assert!(r3_origin.starts_with("HTTP/1.1 403"), "{r3_origin}");

        let r3_options = send_raw(
            "OPTIONS /api/workspace/info HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nConnection: close\r\n\r\n",
        );
        assert!(r3_options.starts_with("HTTP/1.1 403"), "{r3_options}");

        // 4. Remote enabled -> /api/* without header auth or with query ?token= only is rejected with 401
        let r4_no_auth = send_raw(
            "GET /api/workspace/info HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nConnection: close\r\n\r\n",
        );
        assert!(r4_no_auth.starts_with("HTTP/1.1 401"), "{r4_no_auth}");

        let r4_query_only = send_raw(&format!(
            "GET /api/workspace/info?token={} HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nConnection: close\r\n\r\n",
            state.auth_token
        ));
        assert!(r4_query_only.starts_with("HTTP/1.1 401"), "{r4_query_only}");

        // 5. Remote enabled -> POST /api/remote/config is blocked with 403 even with valid Bearer token
        let r5_admin = send_raw(&format!(
            "POST /api/remote/config HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nAuthorization: Bearer {}\r\nContent-Length: 27\r\nConnection: close\r\n\r\n{{\"remoteAccessEnabled\":false}}",
            state.auth_token
        ));
        assert!(r5_admin.starts_with("HTTP/1.1 403"), "{r5_admin}");

        // 6. Remote enabled -> /api/workspace/info with Authorization: Bearer <token> returns 200
        let r6_bearer = send_raw(&format!(
            "GET /api/workspace/info HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            state.auth_token
        ));
        assert!(r6_bearer.starts_with("HTTP/1.1 200"), "{r6_bearer}");

        // 7. Remote enabled -> /api/remote/status with X-Chiasma-Token returns 200 without leaking auth_token
        let r7_status = send_raw(&format!(
            "GET /api/remote/status HTTP/1.1\r\nHost: 100.101.102.103:43110\r\nX-Chiasma-Token: {}\r\nConnection: close\r\n\r\n",
            state.auth_token
        ));
        assert!(r7_status.starts_with("HTTP/1.1 200"), "{r7_status}");
        assert!(r7_status.contains(r#""mode":"companion_api_only""#), "{r7_status}");
        assert!(r7_status.contains(r#""webUiRemoteBlocked":true"#), "{r7_status}");
        assert!(!r7_status.contains(&state.auth_token), "{r7_status}");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
