use agent_kanban_core::json::{escape_json_str, JsonValue};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const DEFAULT_CDP_PORT_FALLBACK: u16 = 9333;
const DEFAULT_VIEWPORT_W: u32 = 520;
const DEFAULT_VIEWPORT_H: u32 = 820;

fn is_local_port_reachable(port: u16) -> bool {
    let Ok(addr) = format!("127.0.0.1:{}", port).parse() else {
        return false;
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_ok()
}

fn allocate_or_reuse_cdp_port(profile_dir: &Path) -> u16 {
    let port_file = profile_dir.join("chiasma-cdp-port");
    if let Ok(raw) = std::fs::read_to_string(&port_file) {
        if let Ok(saved) = raw.trim().parse::<u16>() {
            if saved >= 1024 && is_local_port_reachable(saved) {
                return saved;
            }
        }
    }
    if let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") {
        if let Ok(addr) = listener.local_addr() {
            let port = addr.port();
            drop(listener);
            let _ = std::fs::create_dir_all(profile_dir);
            let _ = std::fs::write(&port_file, port.to_string());
            return port;
        }
    }
    DEFAULT_CDP_PORT_FALLBACK
}

pub const BROWSER_DIAGNOSTICS_HOOK_SCRIPT: &str = r#"(() => {
  if (window.__chiasmaDiag) return;
  const entries = [];
  const push = (level, parts) => {
    const msg = parts.map((p) => {
      if (typeof p === 'string') return p;
      try { return JSON.stringify(p); } catch { return String(p); }
    }).join(' ').slice(0, 500);
    entries.push({ level, message: msg, ts: Date.now() });
    if (entries.length > 60) entries.shift();
  };
  const origErr = console.error;
  console.error = (...args) => { push('error', args); return origErr.apply(console, args); };
  const origWarn = console.warn;
  console.warn = (...args) => { push('warn', args); return origWarn.apply(console, args); };
  window.addEventListener('error', (ev) => {
    push('uncaught', [ev.message || 'Error', ev.filename ? `${ev.filename}:${ev.lineno || 0}` : '']);
  });
  window.addEventListener('unhandledrejection', (ev) => {
    push('rejection', [ev.reason && ev.reason.message ? ev.reason.message : String(ev.reason || 'Rejection')]);
  });
  if (typeof window.fetch === 'function') {
    const origFetch = window.fetch.bind(window);
    window.fetch = async (...args) => {
      try {
        const res = await origFetch(...args);
        if (res && res.status >= 400) push('http_error', [String(res.status), String(res.url || args[0] || '')]);
        return res;
      } catch (err) {
        push('fetch_error', [String(args[0] || ''), err && err.message ? err.message : String(err)]);
        throw err;
      }
    };
  }
  window.__chiasmaDiag = { entries };
})()"#;

pub const DESIGN_MODE_BRIDGE_SCRIPT: &str = r#"<script>
(() => {
  if (window.__chiasmaDesignModeInit) return;
  window.__chiasmaDesignModeInit = true;
  let active = false;
  let box = null;
  let label = null;
  const ensureOverlay = () => {
    if (!box) {
      box = document.createElement('div');
      box.id = '__chiasma_dm_box__';
      box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483646;border:1.5px solid #60a5fa;background:rgba(96,165,250,0.14);border-radius:3px;display:none;box-sizing:border-box;';
      document.documentElement.appendChild(box);
    }
    if (!label) {
      label = document.createElement('div');
      label.id = '__chiasma_dm_label__';
      label.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;background:#111318;color:#f4f4f6;border:1px solid rgba(96,165,250,0.6);border-radius:4px;padding:2px 6px;font:11px/1.3 -apple-system,BlinkMacSystemFont,monospace;display:none;white-space:nowrap;';
      document.documentElement.appendChild(label);
    }
  };
  const hideOverlay = () => {
    if (box) box.style.display = 'none';
    if (label) label.style.display = 'none';
  };
  const buildSelector = (el) => {
    if (!el || el.nodeType !== 1) return '';
    if (el.id) return '#' + CSS.escape(el.id);
    const parts = [];
    let cur = el;
    while (cur && cur.nodeType === 1 && cur.tagName !== 'HTML' && parts.length < 4) {
      let part = cur.tagName.toLowerCase();
      if (cur.id) { parts.unshift('#' + CSS.escape(cur.id)); break; }
      const cls = typeof cur.className === 'string'
        ? cur.className.trim().split(/\s+/).filter(Boolean).slice(0, 2)
        : [];
      if (cls.length) part += '.' + cls.map(c => CSS.escape(c)).join('.');
      const parent = cur.parentElement;
      if (parent) {
        const sameTag = Array.from(parent.children).filter(c => c.tagName === cur.tagName);
        if (sameTag.length > 1) part += `:nth-of-type(${sameTag.indexOf(cur) + 1})`;
      }
      parts.unshift(part);
      cur = parent;
    }
    return parts.join(' > ');
  };
  const onMove = (ev) => {
    if (!active) return;
    const el = document.elementFromPoint(ev.clientX, ev.clientY);
    if (!el || el === box || el === label) return;
    ensureOverlay();
    const r = el.getBoundingClientRect();
    box.style.display = 'block';
    box.style.left = r.left + 'px';
    box.style.top = r.top + 'px';
    box.style.width = Math.max(2, r.width) + 'px';
    box.style.height = Math.max(2, r.height) + 'px';
    const sel = buildSelector(el);
    label.textContent = `${sel} (${Math.round(r.width)}×${Math.round(r.height)})`;
    label.style.display = 'block';
    label.style.left = Math.max(4, Math.min(window.innerWidth - 220, r.left)) + 'px';
    label.style.top = (r.top > 24 ? r.top - 22 : r.bottom + 4) + 'px';
  };
  const onClick = (ev) => {
    if (!active) return;
    ev.preventDefault();
    ev.stopPropagation();
    const el = document.elementFromPoint(ev.clientX, ev.clientY);
    if (!el || el === box || el === label) return;
    const r = el.getBoundingClientRect();
    const cs = window.getComputedStyle(el);
    const styleKeys = ['display','position','flexDirection','justifyContent','alignItems','gap','width','height','padding','margin','color','backgroundColor','border','borderRadius','fontSize','fontWeight'];
    const computedStyles = {};
    for (const k of styleKeys) { if (cs[k]) computedStyles[k] = cs[k]; }
    const payload = {
      selector: buildSelector(el),
      tagName: el.tagName.toLowerCase(),
      rect: { x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) },
      outerHtml: (el.outerHTML || '').slice(0, 1200),
      innerText: (el.innerText || '').trim().slice(0, 160),
      computedStyles,
      url: window.location.href,
    };
    window.__chiasmaSetDesignMode(false);
    try { window.parent?.postMessage({ type: 'CHIASMA_ELEMENT_PICKED', payload }, '*'); } catch {}
    try { window.webkit?.messageHandlers?.agentKanbanChildBrowser?.postMessage({ action: 'elementPicked', payload }); } catch {}
  };
  window.__chiasmaSetDesignMode = (enabled) => {
    active = Boolean(enabled);
    document.documentElement.style.cursor = active ? 'crosshair' : '';
    if (!active) hideOverlay();
  };
  document.addEventListener('mousemove', onMove, true);
  document.addEventListener('click', onClick, true);
  window.addEventListener('message', (ev) => {
    if (ev.data && ev.data.type === 'CHIASMA_SET_DESIGN_MODE') {
      window.__chiasmaSetDesignMode(ev.data.enabled);
    }
  });
})();
</script>"#;

#[derive(Debug, Clone)]
pub struct SavedCredential {
    pub id: String,
    pub origin: String,
    pub username: String,
    pub password: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct InstalledExtensionInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub path: String,
    pub enabled: bool,
    pub source: String,
}

/// Manages a dedicated, strictly isolated Google Chrome / Chromium instance
/// bound to `<workspace>/.agent-kanban/browser-profile` over CDP (`127.0.0.1:9333`).
///
/// Security & Isolation guarantees:
/// - `--user-data-dir=<workspace>/.agent-kanban/browser-profile`: physical separation from host Chrome.
/// - `--password-store=basic` & `--use-mock-keychain`: never reads or writes macOS Keychain.
/// - `--disable-sync`: never syncs to any Google cloud account.
/// - `--no-proxy-server` + stripped `HTTP_PROXY`/`HTTPS_PROXY`: never routes through sandbox policy proxies.
/// - External websites execute strictly inside the separate Chrome OS process, never sharing origin with `127.0.0.1:43110`.
pub struct IsolatedChromeManager {
    pub profile_dir: PathBuf,
    pub extensions_dir: PathBuf,
    pub vault_file: PathBuf,
    pub cdp_port: u16,
    pub child: Option<Child>,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub mobile_emulation: bool,
    pub last_url: String,
    pub last_title: String,
    pub last_screenshot_data_url: String,
    pub saved_credentials: Vec<SavedCredential>,
    ws_session: Option<CdpWsSession>,
    applied_metrics: Option<(u32, u32, bool)>,
    cached_focused_input_json: String,
    cached_interactive_json: String,
}

impl Drop for IsolatedChromeManager {
    fn drop(&mut self) {
        self.ws_session = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl IsolatedChromeManager {
    pub fn new(repo_path: &str) -> Self {
        let base = agent_kanban_core::env_config::home_dir()
            .filter(|h| !h.trim().is_empty())
            .map(|h| PathBuf::from(h).join(".chiasma").join("browser-profile"))
            .unwrap_or_else(|| {
                Path::new(repo_path)
                    .join(".chiasma")
                    .join("browser-profile")
            });
        let repo_chiasma = Path::new(repo_path)
            .join(".chiasma")
            .join("browser-profile");
        let legacy_base = Path::new(repo_path)
            .join(".agent-kanban")
            .join("browser-profile");
        let extensions_dir = base.join("extensions");
        let vault_file = base.join("vault.json");
        let _ = std::fs::create_dir_all(&extensions_dir);
        for old_dir in [&repo_chiasma, &legacy_base] {
            if !vault_file.exists() && old_dir.join("vault.json").exists() {
                let _ = std::fs::copy(old_dir.join("vault.json"), &vault_file);
            }
            if !base.join("webview-cookies.txt").exists()
                && old_dir.join("webview-cookies.txt").exists()
            {
                let _ = std::fs::copy(
                    old_dir.join("webview-cookies.txt"),
                    base.join("webview-cookies.txt"),
                );
            }
        }

        let initial_cdp_port = allocate_or_reuse_cdp_port(&base);
        let mut mgr = Self {
            profile_dir: base,
            extensions_dir,
            vault_file,
            cdp_port: initial_cdp_port,
            child: None,
            viewport_width: DEFAULT_VIEWPORT_W,
            viewport_height: DEFAULT_VIEWPORT_H,
            mobile_emulation: false,
            last_url: "https://docs.cloud.google.com/docs?hl=ja".to_string(),
            last_title: "Google Cloud ドキュメント".to_string(),
            last_screenshot_data_url: String::new(),
            saved_credentials: Vec::new(),
            ws_session: None,
            applied_metrics: None,
            cached_focused_input_json: "null".to_string(),
            cached_interactive_json: "[]".to_string(),
        };
        mgr.load_vault();
        mgr
    }

    pub fn update_viewport(&mut self, width: Option<u32>, height: Option<u32>) {
        if let Some(w) = width {
            if (260..=2560).contains(&w) {
                self.viewport_width = w;
            }
        }
        if let Some(h) = height {
            if (220..=2160).contains(&h) {
                self.viewport_height = h;
            }
        }
    }

    pub fn inspect_element_at(&mut self, x: f64, y: f64) -> String {
        if self.ensure_ws_session().is_err() {
            return r#"{"status":"error","error":"browser CDP session unavailable"}"#.to_string();
        }
        let expr = format!(
            r#"(() => {{
                const el = document.elementFromPoint({x:.1}, {y:.1});
                if (!el) return null;
                const r = el.getBoundingClientRect();
                const cs = window.getComputedStyle(el);
                const keys = ['display','position','width','height','padding','margin','color','backgroundColor','fontSize','fontWeight','borderRadius'];
                const styles = {{}};
                for (const k of keys) {{ if (cs[k]) styles[k] = cs[k]; }}
                return JSON.stringify({{
                    selector: el.id ? '#' + el.id : el.tagName.toLowerCase(),
                    tagName: el.tagName.toLowerCase(),
                    rect: {{ x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) }},
                    outerHtml: (el.outerHTML || '').slice(0, 1200),
                    computedStyles: styles
                }});
            }})()"#
        );
        let eval_params = format!(
            r#"{{"expression":"{}","returnByValue":true}}"#,
            escape_json_str(&expr)
        );
        let raw_val = self
            .cdp_call("Runtime.evaluate", &eval_params)
            .ok()
            .and_then(|s| JsonValue::parse(&s).ok())
            .and_then(|v| {
                v.pointer("/result/value")
                    .and_then(JsonValue::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "null".to_string());
        format!(r#"{{"status":"ok","element":{}}}"#, raw_val)
    }

    pub fn active_viewport_dims(&self) -> (u32, u32) {
        if self.mobile_emulation {
            (390, 844)
        } else {
            (self.viewport_width, self.viewport_height)
        }
    }

    pub fn find_chrome_binary() -> Option<String> {
        let candidates = [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ];
        for c in candidates {
            if Path::new(c).exists() {
                return Some(c.to_string());
            }
        }
        None
    }

    pub fn is_cdp_reachable(&self) -> bool {
        TcpStream::connect_timeout(
            &format!("127.0.0.1:{}", self.cdp_port)
                .parse()
                .expect("valid socket addr"),
            Duration::from_millis(120),
        )
        .is_ok()
    }

    pub fn ensure_running(&mut self) -> Result<u32, String> {
        let _ = std::fs::create_dir_all(&self.profile_dir);
        let _ = std::fs::create_dir_all(&self.extensions_dir);

        if self.ws_session.is_some() || self.is_cdp_reachable() {
            let pid = self.child.as_ref().map(|c| c.id()).unwrap_or(0);
            return Ok(pid);
        }

        self.ws_session = None;
        self.applied_metrics = None;
        self.cdp_port = allocate_or_reuse_cdp_port(&self.profile_dir);

        let chrome_bin = Self::find_chrome_binary()
            .ok_or_else(|| "Google Chrome / Chromium binary not found in /Applications".to_string())?;

        // Remove singleton lock files if a previous process exited uncleanly
        let _ = std::fs::remove_file(self.profile_dir.join("SingletonLock"));
        let _ = std::fs::remove_file(self.profile_dir.join("SingletonCookie"));
        let _ = std::fs::remove_file(self.profile_dir.join("SingletonSocket"));

        let ext_paths = self.collect_enabled_extension_paths();

        let mut cmd = Command::new(&chrome_bin);
        cmd.env_remove("HTTP_PROXY")
            .env_remove("HTTPS_PROXY")
            .env_remove("http_proxy")
            .env_remove("https_proxy")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .args([
                "--headless=new",
                &format!("--user-data-dir={}", self.profile_dir.to_string_lossy()),
                "--password-store=basic",
                "--use-mock-keychain",
                "--disable-sync",
                "--no-first-run",
                "--no-default-browser-check",
                "--no-proxy-server",
                "--disable-background-networking",
                "--disable-popup-blocking",
                "--remote-debugging-address=127.0.0.1",
                &format!("--remote-debugging-port={}", self.cdp_port),
                "--remote-allow-origins=http://127.0.0.1:43110",
                &format!("--window-size={},{}", DEFAULT_VIEWPORT_W, DEFAULT_VIEWPORT_H),
                "--lang=ja-JP",
            ]);

        if !ext_paths.is_empty() {
            let joined = ext_paths.join(",");
            cmd.arg(format!("--disable-extensions-except={}", joined));
            cmd.arg(format!("--load-extension={}", joined));
        }

        cmd.arg(&self.last_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn isolated Chrome: {}", e))?;
        let pid = child.id();
        self.child = Some(child);

        // Wait up to 3.5s for CDP port to accept connections
        for _ in 0..35 {
            if self.is_cdp_reachable() {
                std::thread::sleep(Duration::from_millis(80));
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }

        Ok(pid)
    }

    pub fn restart_with_extensions(&mut self) -> Result<u32, String> {
        self.ws_session = None;
        self.applied_metrics = None;
        self.cdp_port = allocate_or_reuse_cdp_port(&self.profile_dir);
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        std::thread::sleep(Duration::from_millis(120));
        self.ensure_running()
    }

    fn http_get_cdp(&self, path: &str) -> Result<String, String> {
        let addr = format!("127.0.0.1:{}", self.cdp_port);
        let mut stream = TcpStream::connect_timeout(
            &addr.parse().map_err(|e| format!("{}", e))?,
            Duration::from_millis(1200),
        )
        .map_err(|e| format!("CDP HTTP connect error: {}", e))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));

        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            path, addr
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("CDP HTTP write error: {}", e))?;

        let mut buf = Vec::new();
        let _ = stream.read_to_end(&mut buf);
        let raw = String::from_utf8_lossy(&buf);
        if let Some((_, body)) = raw.split_once("\r\n\r\n") {
            Ok(body.to_string())
        } else {
            Ok(raw.to_string())
        }
    }

    /// Returns `(ws_path, current_url, current_title)` of the primary page target in Chrome.
    fn get_active_page_ws_path(&mut self) -> Result<(String, String, String), String> {
        self.ensure_running()?;
        let list_json = self.http_get_cdp("/json/list")?;
        let parsed = JsonValue::parse(&list_json).unwrap_or(JsonValue::Null);
        if let Some(arr) = parsed.as_array() {
            for item in arr {
                let t = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
                if t == "page" && !url.starts_with("devtools://") && !url.starts_with("chrome-extension://") {
                    if let Some(ws_url) = item.get("webSocketDebuggerUrl").and_then(|v| v.as_str()) {
                        let title = item
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if let Some(idx) = ws_url.find("/devtools/") {
                            return Ok((
                                ws_url[idx..].to_string(),
                                url.to_string(),
                                title,
                            ));
                        }
                    }
                }
            }
        }
        Err("No active page target found in isolated Chrome".to_string())
    }

    /// Ensures a persistent `CdpWsSession` is connected, reconnecting transparently if closed.
    fn ensure_ws_session(&mut self) -> Result<(), String> {
        if self.ws_session.is_some() {
            return Ok(());
        }
        let (ws_path, _, _) = self.get_active_page_ws_path()?;
        let mut ws = CdpWsSession::connect(self.cdp_port, &ws_path)?;
        let _ = ws.call("Page.enable", "{}");
        let add_script_params = format!(
            r#"{{"source":"{}"}}"#,
            escape_json_str(BROWSER_DIAGNOSTICS_HOOK_SCRIPT)
        );
        let _ = ws.call("Page.addScriptToEvaluateOnNewDocument", &add_script_params);
        let eval_params = format!(
            r#"{{"expression":"{}","returnByValue":false}}"#,
            escape_json_str(BROWSER_DIAGNOSTICS_HOOK_SCRIPT)
        );
        let _ = ws.call("Runtime.evaluate", &eval_params);
        self.ws_session = Some(ws);
        self.applied_metrics = None;
        Ok(())
    }

    /// Reads captured console errors/warnings, uncaught exceptions, and failed resources without launching Chrome.
    pub fn get_console_diagnostics_json(&mut self, limit: usize) -> String {
        let capped = limit.clamp(1, 100);
        if self.ws_session.is_none() && self.child.is_none() && !self.is_cdp_reachable() {
            return format!(
                r#"{{"status":"ok","active":false,"url":"{}","entries":[],"failedResources":[]}}"#,
                escape_json_str(&self.last_url)
            );
        }
        let expr = format!(
            r#"(() => {{
                const diag = window.__chiasmaDiag && Array.isArray(window.__chiasmaDiag.entries)
                    ? window.__chiasmaDiag.entries.slice(-{capped})
                    : [];
                const failed = (performance.getEntriesByType('resource') || [])
                    .filter((r) => typeof r.responseStatus === 'number' && r.responseStatus >= 400)
                    .slice(-20)
                    .map((r) => ({{ name: r.name, status: r.responseStatus, initiatorType: r.initiatorType || '' }}));
                return JSON.stringify({{
                    url: location.href,
                    title: document.title || '',
                    entries: diag,
                    failedResources: failed
                }});
            }})()"#
        );
        let eval_params = format!(
            r#"{{"expression":"{}","returnByValue":true}}"#,
            escape_json_str(&expr)
        );
        let raw_val = self
            .cdp_call("Runtime.evaluate", &eval_params)
            .ok()
            .and_then(|s| JsonValue::parse(&s).ok())
            .and_then(|v| {
                v.pointer("/result/result/value")
                    .or_else(|| v.pointer("/result/value"))
                    .and_then(JsonValue::as_str)
                    .map(str::to_string)
            });
        if let Some(json_payload) = raw_val {
            if let Ok(parsed) = JsonValue::parse(&json_payload) {
                let url = parsed.get("url").and_then(JsonValue::as_str).unwrap_or(&self.last_url);
                let title = parsed.get("title").and_then(JsonValue::as_str).unwrap_or(&self.last_title);
                let entries = parsed.get("entries").map(JsonValue::to_json_string).unwrap_or_else(|| "[]".to_string());
                let failed = parsed.get("failedResources").map(JsonValue::to_json_string).unwrap_or_else(|| "[]".to_string());
                return format!(
                    r#"{{"status":"ok","active":true,"url":"{}","title":"{}","entries":{},"failedResources":{}}}"#,
                    escape_json_str(url),
                    escape_json_str(title),
                    entries,
                    failed
                );
            }
        }
        format!(
            r#"{{"status":"ok","active":true,"url":"{}","entries":[],"failedResources":[]}}"#,
            escape_json_str(&self.last_url)
        )
    }

    /// Calls a CDP method on the persistent WebSocket session, reconnecting once if the socket dropped.
    fn cdp_call(&mut self, method: &str, params_json: &str) -> Result<String, String> {
        self.ensure_ws_session()?;
        if let Some(ws) = self.ws_session.as_mut() {
            if let Ok(resp) = ws.call(method, params_json) {
                return Ok(resp);
            }
        }
        // Reconnect once if broken pipe / EOF
        self.ws_session = None;
        self.applied_metrics = None;
        self.cdp_port = allocate_or_reuse_cdp_port(&self.profile_dir);
        self.ensure_ws_session()?;
        self.ws_session
            .as_mut()
            .ok_or_else(|| "CDP session unavailable".to_string())?
            .call(method, params_json)
    }

    /// Sends `Emulation.setDeviceMetricsOverride` ONLY when `(vw, vh, mobile)` actually changed.
    fn sync_viewport_metrics_if_changed(&mut self) -> bool {
        let (vw, vh) = self.active_viewport_dims();
        let target = (vw, vh, self.mobile_emulation);
        if self.applied_metrics == Some(target) {
            return false;
        }
        let metrics_params = format!(
            r#"{{"width":{},"height":{},"deviceScaleFactor":1.25,"mobile":{}}}"#,
            vw, vh, self.mobile_emulation
        );
        if self.cdp_call("Emulation.setDeviceMetricsOverride", &metrics_params).is_ok() {
            self.applied_metrics = Some(target);
            true
        } else {
            false
        }
    }

    pub fn navigate(&mut self, raw_input: &str) -> String {
        let target_url = Self::normalize_url_or_search(raw_input);
        self.last_url = target_url.clone();
        if self.ws_session.is_some() || self.child.is_some() || self.is_cdp_reachable() {
            let nav_params = format!(r#"{{"url":"{}"}}"#, escape_json_str(&target_url));
            let _ = self.cdp_call("Page.navigate", &nav_params);
            std::thread::sleep(Duration::from_millis(80));
            return self.capture_state_full();
        }
        self.fallback_state_json()
    }

    pub fn get_state_and_frame(&mut self) -> String {
        if self.ws_session.is_some() || self.child.is_some() || self.is_cdp_reachable() {
            return self.capture_state_full();
        }
        self.fallback_state_json()
    }

    pub fn dispatch_interaction(&mut self, body_json: &str) -> String {
        let parsed = JsonValue::parse(body_json).unwrap_or(JsonValue::Null);
        let req_vw = parsed
            .get("viewportWidth")
            .and_then(|v| v.as_f64())
            .map(|v| v.round() as u32);
        let req_vh = parsed
            .get("viewportHeight")
            .and_then(|v| v.as_f64())
            .map(|v| v.round() as u32);
        self.update_viewport(req_vw, req_vh);

        let action = parsed
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("state");

        if action == "navigate" {
            let url = parsed
                .get("url")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| self.last_url.clone());
            return self.navigate(&url);
        }

        if action == "set_device_mode" {
            self.mobile_emulation = parsed
                .get("mobile")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        }

        if self.ensure_ws_session().is_err() {
            return self.fallback_state_json();
        }

        let metrics_changed = self.sync_viewport_metrics_if_changed();
        if action == "resize" {
            if metrics_changed {
                std::thread::sleep(Duration::from_millis(16));
            }
            return self.capture_frame_only();
        }

        if action == "frame" {
            return self.capture_frame_only();
        }

        if action == "inspect_element" {
            let x = parsed.get("x").and_then(|v| v.as_f64()).unwrap_or(100.0);
            let y = parsed.get("y").and_then(|v| v.as_f64()).unwrap_or(100.0);
            return self.inspect_element_at(x, y);
        }

        match action {
            "click" | "double_click" | "right_click" => {
                let x = parsed.get("x").and_then(|v| v.as_f64()).unwrap_or(640.0);
                let y = parsed.get("y").and_then(|v| v.as_f64()).unwrap_or(360.0);
                let button = if action == "right_click" { "right" } else { "left" };
                let click_count = if action == "double_click" { 2 } else { 1 };

                let move_p = format!(
                    r#"{{"type":"mouseMoved","x":{:.1},"y":{:.1},"button":"none"}}"#,
                    x, y
                );
                let press_p = format!(
                    r#"{{"type":"mousePressed","x":{:.1},"y":{:.1},"button":"{}","clickCount":{}}}"#,
                    x, y, button, click_count
                );
                let release_p = format!(
                    r#"{{"type":"mouseReleased","x":{:.1},"y":{:.1},"button":"{}","clickCount":{}}}"#,
                    x, y, button, click_count
                );
                let _ = self.cdp_call("Input.dispatchMouseEvent", &move_p);
                let _ = self.cdp_call("Input.dispatchMouseEvent", &press_p);
                let _ = self.cdp_call("Input.dispatchMouseEvent", &release_p);
                std::thread::sleep(Duration::from_millis(45));
            }
            "scroll" => {
                let x = parsed.get("x").and_then(|v| v.as_f64()).unwrap_or(640.0);
                let y = parsed.get("y").and_then(|v| v.as_f64()).unwrap_or(400.0);
                let dx = parsed.get("deltaX").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let dy = parsed.get("deltaY").and_then(|v| v.as_f64()).unwrap_or(240.0);
                let wheel_p = format!(
                    r#"{{"type":"mouseWheel","x":{:.1},"y":{:.1},"deltaX":{:.1},"deltaY":{:.1}}}"#,
                    x, y, dx, dy
                );
                let _ = self.cdp_call("Input.dispatchMouseEvent", &wheel_p);
                std::thread::sleep(Duration::from_millis(12));
                return self.capture_frame_only();
            }
            "type" => {
                let text = parsed.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let submit = parsed
                    .get("submit")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let replace_all = parsed
                    .get("replace")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);

                if replace_all {
                    let js = format!(
                        r#"(() => {{
                            const el = document.activeElement;
                            if (el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')) {{
                                const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set
                                    || Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value')?.set;
                                if (setter) setter.call(el, '{}');
                                else el.value = '{}';
                                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                                return true;
                            }}
                            return false;
                        }})()"#,
                        escape_json_str(text).replace('\'', "\\'"),
                        escape_json_str(text).replace('\'', "\\'")
                    );
                    let _ = self.cdp_call(
                        "Runtime.evaluate",
                        &format!(r#"{{"expression":"{}"}}"#, escape_json_str(&js)),
                    );
                } else if !text.is_empty() {
                    let _ = self.cdp_call(
                        "Input.insertText",
                        &format!(r#"{{"text":"{}"}}"#, escape_json_str(text)),
                    );
                }

                if submit {
                    let _ = self.cdp_call(
                        "Input.dispatchKeyEvent",
                        r#"{"type":"rawKeyDown","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13,"key":"Enter","code":"Enter","text":"\r","unmodifiedText":"\r"}"#,
                    );
                    let _ = self.cdp_call(
                        "Input.dispatchKeyEvent",
                        r#"{"type":"char","windowsVirtualKeyCode":13,"key":"Enter","code":"Enter","text":"\r","unmodifiedText":"\r"}"#,
                    );
                    let _ = self.cdp_call(
                        "Input.dispatchKeyEvent",
                        r#"{"type":"keyUp","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13,"key":"Enter","code":"Enter"}"#,
                    );
                    let _ = self.cdp_call(
                        "Runtime.evaluate",
                        r#"{"expression":"(() => { const el = document.activeElement; if (el && el.form) { if (el.form.requestSubmit) el.form.requestSubmit(); else el.form.submit(); } })()"}"#,
                    );
                    std::thread::sleep(Duration::from_millis(120));
                } else {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
            "key" => {
                let key = parsed.get("key").and_then(|v| v.as_str()).unwrap_or("");
                match key {
                    "Enter" => {
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"rawKeyDown","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13,"key":"Enter","code":"Enter","text":"\r"}"#,
                        );
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"keyUp","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13,"key":"Enter","code":"Enter"}"#,
                        );
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    "Backspace" => {
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"rawKeyDown","windowsVirtualKeyCode":8,"nativeVirtualKeyCode":8,"key":"Backspace","code":"Backspace"}"#,
                        );
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"keyUp","windowsVirtualKeyCode":8,"nativeVirtualKeyCode":8,"key":"Backspace","code":"Backspace"}"#,
                        );
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    "Tab" => {
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"rawKeyDown","windowsVirtualKeyCode":9,"nativeVirtualKeyCode":9,"key":"Tab","code":"Tab"}"#,
                        );
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"keyUp","windowsVirtualKeyCode":9,"nativeVirtualKeyCode":9,"key":"Tab","code":"Tab"}"#,
                        );
                    }
                    "Escape" => {
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"rawKeyDown","windowsVirtualKeyCode":27,"nativeVirtualKeyCode":27,"key":"Escape","code":"Escape"}"#,
                        );
                        let _ = self.cdp_call(
                            "Input.dispatchKeyEvent",
                            r#"{"type":"keyUp","windowsVirtualKeyCode":27,"nativeVirtualKeyCode":27,"key":"Escape","code":"Escape"}"#,
                        );
                    }
                    _ => {}
                }
            }
            "history" => {
                let delta = parsed.get("delta").and_then(|v| v.as_f64()).unwrap_or(-1.0) as i32;
                let expr = if delta < 0 {
                    "history.back()"
                } else {
                    "history.forward()"
                };
                let _ = self.cdp_call(
                    "Runtime.evaluate",
                    &format!(r#"{{"expression":"{}"}}"#, expr),
                );
                std::thread::sleep(Duration::from_millis(120));
            }
            "reload" => {
                let _ = self.cdp_call("Page.reload", r#"{"ignoreCache":false}"#);
                std::thread::sleep(Duration::from_millis(120));
            }
            "find" => {
                let query = parsed.get("query").and_then(|v| v.as_str()).unwrap_or("");
                if !query.is_empty() {
                    let expr = format!(
                        "window.find('{}', false, false, true)",
                        escape_json_str(query).replace('\'', "\\'")
                    );
                    let _ = self.cdp_call(
                        "Runtime.evaluate",
                        &format!(r#"{{"expression":"{}"}}"#, escape_json_str(&expr)),
                    );
                }
            }
            _ => {}
        }

        self.capture_state_full()
    }

    /// Evaluates a JavaScript expression in the active CDP page and returns its JSON-serialized string result.
    pub fn eval_js_value(&mut self, expr: &str) -> Result<String, String> {
        let resp = self.cdp_call(
            "Runtime.evaluate",
            &format!(
                r#"{{"expression":"{}","returnByValue":true}}"#,
                escape_json_str(expr)
            ),
        )?;
        let parsed = JsonValue::parse(&resp).map_err(|e| format!("CDP parse error: {}", e))?;
        if let Some(val) = parsed.pointer("/result/result/value") {
            match val {
                JsonValue::Str(s) => Ok(s.clone()),
                other => Ok(other.to_json_string()),
            }
        } else {
            Err("no value returned from Runtime.evaluate".to_string())
        }
    }

    /// Resolves a CSS selector or visible button/link text via CDP and dispatches a real mouse click at its center.
    pub fn click_element(&mut self, selector_or_text: &str) -> Result<String, String> {
        let target_esc = escape_json_str(selector_or_text).replace('\'', "\\'");
        let js = format!(
            r#"(() => {{
                const q = '{}';
                let el = null;
                try {{ el = document.querySelector(q); }} catch (_) {{}}
                if (!el) {{
                    const cand = Array.from(document.querySelectorAll('button, a, [role="button"], input[type="submit"]'));
                    el = cand.find(e => (e.textContent || '').trim().includes(q));
                }}
                if (!el) return JSON.stringify({{ found: false }});
                el.scrollIntoView({{ block: 'center', inline: 'center' }});
                const r = el.getBoundingClientRect();
                return JSON.stringify({{ found: true, x: r.left + r.width / 2, y: r.top + r.height / 2, tag: el.tagName }});
            }})()"#,
            target_esc
        );
        let raw = self.eval_js_value(&js)?;
        let info = JsonValue::parse(&raw).unwrap_or(JsonValue::Null);
        if info.get("found").and_then(|v| v.as_bool()) != Some(true) {
            return Err(format!("element '{}' not found in DOM", selector_or_text));
        }
        let x = info.get("x").and_then(|v| v.as_f64()).unwrap_or(100.0);
        let y = info.get("y").and_then(|v| v.as_f64()).unwrap_or(100.0);
        let _ = self.cdp_call(
            "Input.dispatchMouseEvent",
            &format!(r#"{{"type":"mouseMoved","x":{:.1},"y":{:.1},"button":"none"}}"#, x, y),
        );
        let _ = self.cdp_call(
            "Input.dispatchMouseEvent",
            &format!(r#"{{"type":"mousePressed","x":{:.1},"y":{:.1},"button":"left","clickCount":1}}"#, x, y),
        );
        let _ = self.cdp_call(
            "Input.dispatchMouseEvent",
            &format!(r#"{{"type":"mouseReleased","x":{:.1},"y":{:.1},"button":"left","clickCount":1}}"#, x, y),
        );
        std::thread::sleep(Duration::from_millis(80));
        Ok(format!("clicked ({:.0}, {:.0})", x, y))
    }

    /// Focuses and fills an input/textarea matching `selector` with `value` over CDP.
    pub fn fill_element(&mut self, selector: &str, value: &str) -> Result<String, String> {
        let sel_esc = escape_json_str(selector).replace('\'', "\\'");
        let val_esc = escape_json_str(value).replace('\'', "\\'");
        let js = format!(
            r#"(() => {{
                let el = null;
                try {{ el = document.querySelector('{}'); }} catch (_) {{}}
                if (!el) el = document.querySelector('input:not([type="hidden"]), textarea');
                if (!el) return false;
                el.focus();
                const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set
                    || Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value')?.set;
                if (setter) setter.call(el, '{}'); else el.value = '{}';
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                return true;
            }})()"#,
            sel_esc, val_esc, val_esc
        );
        let res = self.eval_js_value(&js)?;
        if res == "true" {
            Ok("filled".to_string())
        } else {
            Err(format!("input '{}' not found", selector))
        }
    }

    /// Captures current page state JSON (`url`, `title`, `screenshotDataUrl`, `interactiveElements`) for agent planning.
    pub fn refresh_and_export_state_json(&mut self) -> String {
        self.capture_state_full()
    }

    /// Ultra-fast path for scroll / resize / follow-up frames: skips DOM `querySelectorAll` reflow
    /// and captures a JPEG screenshot with `optimizeForSpeed: true` over the persistent WebSocket.
    fn capture_frame_only(&mut self) -> String {
        self.sync_viewport_metrics_if_changed();
        let (vw, vh) = self.active_viewport_dims();

        if let Ok(shot_resp) = self.cdp_call(
            "Page.captureScreenshot",
            r#"{"format":"jpeg","quality":80,"optimizeForSpeed":true}"#,
        ) {
            if let Ok(parsed_shot) = JsonValue::parse(&shot_resp) {
                if let Some(b64) = parsed_shot
                    .get("result")
                    .and_then(|r| r.get("data"))
                    .and_then(|v| v.as_str())
                {
                    if !b64.is_empty() {
                        self.last_screenshot_data_url =
                            format!("data:image/jpeg;base64,{}", b64);
                    }
                }
            }
        }

        let pid = self.child.as_ref().map(|c| c.id()).unwrap_or(0);
        format!(
            r#"{{"status":"ok","engine":"isolated-chrome-cdp","isolatedProfilePath":"{}","cdpPort":{},"chromePid":{},"hostIsolated":true,"url":"{}","title":"{}","httpStatus":200,"viewportWidth":{},"viewportHeight":{},"mobile":{},"screenshotDataUrl":"{}","focusedInput":{},"interactiveElements":{}}}"#,
            escape_json_str(&self.profile_dir.to_string_lossy()),
            self.cdp_port,
            pid,
            escape_json_str(&self.last_url),
            escape_json_str(&self.last_title),
            vw,
            vh,
            self.mobile_emulation,
            escape_json_str(&self.last_screenshot_data_url),
            self.cached_focused_input_json,
            self.cached_interactive_json
        )
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    fn capture_state_full(&mut self) -> String {
        self.sync_viewport_metrics_if_changed();
        let (vw, vh) = self.active_viewport_dims();

        let inspect_js = r#"(() => {
            const el = document.activeElement;
            const isInput = el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);
            const rect = isInput ? el.getBoundingClientRect() : null;
            const nodes = Array.from(document.querySelectorAll('a[href], button, input, textarea, select, [role="button"]')).slice(0, 20);
            const elements = [];
            for (let i = 0; i < nodes.length; i++) {
                const n = nodes[i];
                const r = n.getBoundingClientRect();
                if (r.width <= 0 || r.height <= 0) continue;
                const label = (n.innerText || n.getAttribute('aria-label') || n.getAttribute('placeholder') || n.getAttribute('name') || n.value || n.getAttribute('href') || '').trim().replace(/\s+/g, ' ').slice(0, 64);
                if (!label) continue;
                elements.push({
                    index: elements.length + 1,
                    tag: n.tagName.toLowerCase(),
                    label,
                    selector: n.tagName.toLowerCase() + (n.id ? '#' + n.id : ''),
                    x: Math.round(r.left + r.width / 2),
                    y: Math.round(r.top + r.height / 2)
                });
            }
            return JSON.stringify({
                url: location.href,
                title: document.title || location.host || location.href,
                focusedInput: isInput ? {
                    tag: el.tagName.toLowerCase(),
                    type: el.getAttribute('type') || 'text',
                    value: el.value || '',
                    placeholder: el.getAttribute('placeholder') || '',
                    x: rect ? Math.round(rect.left) : 0,
                    y: rect ? Math.round(rect.top) : 0,
                    w: rect ? Math.round(rect.width) : 0,
                    h: rect ? Math.round(rect.height) : 0
                } : null,
                interactiveElements: elements
            });
        })()"#;

        let mut page_url = self.last_url.clone();
        let mut page_title = self.last_title.clone();
        let mut focused_input_json = "null".to_string();
        let mut interactive_json = "[]".to_string();

        if let Ok(eval_resp) = self.cdp_call(
            "Runtime.evaluate",
            &format!(
                r#"{{"expression":"{}","returnByValue":true}}"#,
                escape_json_str(inspect_js)
            ),
        ) {
            if let Ok(parsed_resp) = JsonValue::parse(&eval_resp) {
                if let Some(val_str) = parsed_resp
                    .get("result")
                    .and_then(|r| r.get("result"))
                    .and_then(|r| r.get("value"))
                    .and_then(|v| v.as_str())
                {
                    if let Ok(meta) = JsonValue::parse(val_str) {
                        if let Some(u) = meta.get("url").and_then(|v| v.as_str()) {
                            if !u.is_empty() && u != "about:blank" {
                                page_url = u.to_string();
                                self.last_url = page_url.clone();
                            }
                        }
                        if let Some(t) = meta.get("title").and_then(|v| v.as_str()) {
                            if !t.is_empty() {
                                page_title = t.to_string();
                                self.last_title = page_title.clone();
                            }
                        }
                        if let Some(fi) = meta.get("focusedInput") {
                            if !matches!(fi, JsonValue::Null) {
                                let tag = fi.get("tag").and_then(|v| v.as_str()).unwrap_or("input");
                                let typ = fi.get("type").and_then(|v| v.as_str()).unwrap_or("text");
                                let val = fi.get("value").and_then(|v| v.as_str()).unwrap_or("");
                                let ph = fi
                                    .get("placeholder")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let x = fi.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                                let y = fi.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                                let w = fi.get("w").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                                let h = fi.get("h").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                                focused_input_json = format!(
                                    r#"{{"tag":"{}","type":"{}","value":"{}","placeholder":"{}","x":{},"y":{},"w":{},"h":{}}}"#,
                                    escape_json_str(tag),
                                    escape_json_str(typ),
                                    escape_json_str(val),
                                    escape_json_str(ph),
                                    x,
                                    y,
                                    w,
                                    h
                                );
                            }
                        }
                        if let Some(els) = meta.get("interactiveElements").and_then(|v| v.as_array())
                        {
                            let mapped: Vec<String> = els
                                .iter()
                                .map(|el| {
                                    let idx = el
                                        .get("index")
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(1.0)
                                        as usize;
                                    let tag =
                                        el.get("tag").and_then(|v| v.as_str()).unwrap_or("button");
                                    let label =
                                        el.get("label").and_then(|v| v.as_str()).unwrap_or("");
                                    let sel =
                                        el.get("selector").and_then(|v| v.as_str()).unwrap_or("body");
                                    let x =
                                        el.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                                    let y =
                                        el.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                                    format!(
                                        r#"{{"index":{},"tag":"{}","label":"{}","selector":"{}","x":{},"y":{}}}"#,
                                        idx,
                                        escape_json_str(tag),
                                        escape_json_str(label),
                                        escape_json_str(sel),
                                        x,
                                        y
                                    )
                                })
                                .collect();
                            interactive_json = format!("[{}]", mapped.join(","));
                        }
                    }
                }
            }
        }

        self.cached_focused_input_json = focused_input_json.clone();
        self.cached_interactive_json = interactive_json.clone();

        if let Ok(shot_resp) = self.cdp_call(
            "Page.captureScreenshot",
            r#"{"format":"jpeg","quality":82,"optimizeForSpeed":true}"#,
        ) {
            if let Ok(parsed_shot) = JsonValue::parse(&shot_resp) {
                if let Some(b64) = parsed_shot
                    .get("result")
                    .and_then(|r| r.get("data"))
                    .and_then(|v| v.as_str())
                {
                    if !b64.is_empty() {
                        self.last_screenshot_data_url =
                            format!("data:image/jpeg;base64,{}", b64);
                    }
                }
            }
        }

        let pid = self.child.as_ref().map(|c| c.id()).unwrap_or(0);
        format!(
            r#"{{"status":"ok","engine":"isolated-chrome-cdp","isolatedProfilePath":"{}","cdpPort":{},"chromePid":{},"hostIsolated":true,"url":"{}","title":"{}","httpStatus":200,"viewportWidth":{},"viewportHeight":{},"mobile":{},"screenshotDataUrl":"{}","focusedInput":{},"interactiveElements":{}}}"#,
            escape_json_str(&self.profile_dir.to_string_lossy()),
            self.cdp_port,
            pid,
            escape_json_str(&page_url),
            escape_json_str(&page_title),
            vw,
            vh,
            self.mobile_emulation,
            escape_json_str(&self.last_screenshot_data_url),
            focused_input_json,
            interactive_json
        )
    }

    fn fallback_state_json(&self) -> String {
        let (vw, vh) = self.active_viewport_dims();
        let pid = self.child.as_ref().map(|c| c.id()).unwrap_or(0);
        format!(
            r#"{{"status":"ok","engine":"isolated-chrome-cdp","isolatedProfilePath":"{}","cdpPort":{},"chromePid":{},"hostIsolated":true,"url":"{}","title":"{}","httpStatus":200,"viewportWidth":{},"viewportHeight":{},"mobile":{},"screenshotDataUrl":"{}","focusedInput":{},"interactiveElements":{}}}"#,
            escape_json_str(&self.profile_dir.to_string_lossy()),
            self.cdp_port,
            pid,
            escape_json_str(&self.last_url),
            escape_json_str(&self.last_title),
            vw,
            vh,
            self.mobile_emulation,
            escape_json_str(&self.last_screenshot_data_url),
            self.cached_focused_input_json,
            self.cached_interactive_json,
        )
    }

    pub fn find_op_binary() -> Option<String> {
        let candidates = [
            "/opt/homebrew/bin/op",
            "/usr/local/bin/op",
        ];
        for c in candidates {
            if Path::new(c).exists() {
                return Some(c.to_string());
            }
        }
        if let Ok(out) = Command::new("which").arg("op").output() {
            if out.status.success() {
                let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !p.is_empty() {
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn detect_onepassword_info() -> (bool, bool, String, String) {
        let app_installed = Path::new("/Applications/1Password.app").exists();
        if let Some(op_bin) = Self::find_op_binary() {
            let ver = Command::new(&op_bin)
                .arg("--version")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "2.x".to_string());
            (app_installed, true, op_bin, ver)
        } else {
            (app_installed, false, String::new(), String::new())
        }
    }

    fn parse_cookie_jar_entries(&self) -> Vec<(String, String, String, bool, bool)> {
        let mut out = Vec::new();
        let jar_path = self.profile_dir.join("webview-cookies.txt");
        if let Ok(raw) = std::fs::read_to_string(&jar_path) {
            for line in raw.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || (trimmed.starts_with('#') && !trimmed.starts_with("#HttpOnly_")) {
                    continue;
                }
                let (http_only, clean_line) = if let Some(rest) = trimmed.strip_prefix("#HttpOnly_") {
                    (true, rest)
                } else {
                    (false, trimmed)
                };
                let cols: Vec<&str> = clean_line.split('\t').collect();
                if cols.len() >= 7 {
                    let domain = cols[0].to_string();
                    let path = cols[2].to_string();
                    let secure = cols[3].eq_ignore_ascii_case("TRUE");
                    let name = cols[5].to_string();
                    out.push((name, domain, path, secure, http_only));
                }
            }
        }
        out
    }

    pub fn get_profile_status_json(&mut self) -> String {
        let mut cookies_json: Vec<String> = Vec::new();

        // 1. Read cookies from isolated WebView cookie jar (`.agent-kanban/browser-profile/webview-cookies.txt`)
        for (name, domain, path, secure, http_only) in self.parse_cookie_jar_entries() {
            cookies_json.push(format!(
                r#"{{"name":"{}","domain":"{}","path":"{}","secure":{},"httpOnly":{}}}"#,
                escape_json_str(&name),
                escape_json_str(&domain),
                escape_json_str(&path),
                secure,
                http_only
            ));
        }

        // 2. Also include live CDP cookies if an isolated Chrome session is already open
        if self.ws_session.is_some() {
            if let Ok(c_resp) = self.cdp_call("Network.getAllCookies", "{}") {
                if let Ok(parsed) = JsonValue::parse(&c_resp) {
                    if let Some(arr) = parsed
                        .get("result")
                        .and_then(|r| r.get("cookies"))
                        .and_then(|c| c.as_array())
                    {
                        for c in arr.iter().take(40) {
                            let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            let domain = c.get("domain").and_then(|v| v.as_str()).unwrap_or("");
                            let path = c.get("path").and_then(|v| v.as_str()).unwrap_or("/");
                            let secure =
                                c.get("secure").and_then(|v| v.as_bool()).unwrap_or(false);
                            let http_only =
                                c.get("httpOnly").and_then(|v| v.as_bool()).unwrap_or(false);
                            cookies_json.push(format!(
                                r#"{{"name":"{}","domain":"{}","path":"{}","secure":{},"httpOnly":{}}}"#,
                                escape_json_str(name),
                                escape_json_str(domain),
                                escape_json_str(path),
                                secure,
                                http_only
                            ));
                        }
                    }
                }
            }
        }

        let creds_json: Vec<String> = self
            .saved_credentials
            .iter()
            .map(|cred| {
                format!(
                    r#"{{"id":"{}","origin":"{}","username":"{}","updatedAt":"{}"}}"#,
                    escape_json_str(&cred.id),
                    escape_json_str(&cred.origin),
                    escape_json_str(&cred.username),
                    escape_json_str(&cred.updated_at)
                )
            })
            .collect();

        let exts = self.list_isolated_and_discoverable_extensions();
        let exts_json: Vec<String> = exts
            .iter()
            .map(|e| {
                format!(
                    r#"{{"id":"{}","name":"{}","version":"{}","description":"{}","path":"{}","enabled":{},"source":"{}"}}"#,
                    escape_json_str(&e.id),
                    escape_json_str(&e.name),
                    escape_json_str(&e.version),
                    escape_json_str(&e.description),
                    escape_json_str(&e.path),
                    e.enabled,
                    escape_json_str(&e.source)
                )
            })
            .collect();

        let (op_app, op_cli, op_path, op_ver) = Self::detect_onepassword_info();
        let pid = self.child.as_ref().map(|c| c.id()).unwrap_or(0);
        format!(
            r#"{{"status":"ok","engine":"native-multiwebview-1password","isolatedProfilePath":"{}","extensionsDir":"{}","cdpEndpoint":"http://127.0.0.1:{}","chromePid":{},"hostIsolated":true,"onePassword":{{"appInstalled":{},"cliInstalled":{},"cliPath":"{}","version":"{}","universalShortcut":"⌘ \\"}},"isolationFlags":["WKWebsiteDataStore / 専用 Cookie Jar 分離 (.chiasma/browser-profile)","1Password.app + op CLI (Touch ID / OTP 自動入力直結)","⌘ \\ 1Password ユニバーサル自動入力対応 (ネイティブ DOM)","ホスト Chrome / Safari 完全非干渉"],"cookies":[{}],"savedCredentials":[{}],"extensions":[{}]}}"#,
            escape_json_str(&self.profile_dir.to_string_lossy()),
            escape_json_str(&self.extensions_dir.to_string_lossy()),
            self.cdp_port,
            pid,
            op_app,
            op_cli,
            escape_json_str(&op_path),
            escape_json_str(&op_ver),
            cookies_json.join(","),
            creds_json.join(","),
            exts_json.join(",")
        )
    }

    pub fn clear_isolated_cookies(&mut self, domain_filter: Option<&str>) -> String {
        let jar_path = self.profile_dir.join("webview-cookies.txt");
        if let Some(dom) = domain_filter.filter(|d| !d.is_empty()) {
            if let Ok(raw) = std::fs::read_to_string(&jar_path) {
                let filtered: Vec<&str> = raw
                    .lines()
                    .filter(|line| !line.contains(dom))
                    .collect();
                let _ = std::fs::write(&jar_path, filtered.join("\n"));
            }
            if self.ws_session.is_some() {
                if let Ok(c_resp) = self.cdp_call("Network.getAllCookies", "{}") {
                    if let Ok(parsed) = JsonValue::parse(&c_resp) {
                        if let Some(arr) = parsed
                            .get("result")
                            .and_then(|r| r.get("cookies"))
                            .and_then(|c| c.as_array())
                        {
                            for c in arr {
                                let c_dom =
                                    c.get("domain").and_then(|v| v.as_str()).unwrap_or("");
                                let c_name =
                                    c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                                if c_dom.contains(dom) {
                                    let _ = self.cdp_call(
                                        "Network.deleteCookies",
                                        &format!(
                                            r#"{{"name":"{}","domain":"{}"}}"#,
                                            escape_json_str(c_name),
                                            escape_json_str(c_dom)
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        } else {
            let _ = std::fs::remove_file(&jar_path);
            if self.ws_session.is_some() {
                let _ = self.cdp_call("Network.clearBrowserCookies", "{}");
                let _ = self.cdp_call("Network.clearBrowserCache", "{}");
            }
        }
        self.get_profile_status_json()
    }

    pub fn save_credential(&mut self, origin: &str, username: &str, password: &str) -> String {
        let clean_origin = origin.trim();
        let clean_user = username.trim();
        if clean_origin.is_empty() || clean_user.is_empty() {
            return self.get_profile_status_json();
        }
        let id = format!(
            "cred-{}",
            clean_origin
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase()
        );
        self.saved_credentials
            .retain(|c| !(c.origin == clean_origin && c.username == clean_user));
        self.saved_credentials.push(SavedCredential {
            id,
            origin: clean_origin.to_string(),
            username: clean_user.to_string(),
            password: password.to_string(),
            updated_at: agent_kanban_core::now_iso8601_utc(),
        });
        self.persist_vault();
        self.get_profile_status_json()
    }

    pub fn delete_credential(&mut self, cred_id: &str) -> String {
        self.saved_credentials.retain(|c| c.id != cred_id);
        self.persist_vault();
        self.get_profile_status_json()
    }

    pub fn autofill_credential_on_active_page(&mut self, cred_id: &str) -> String {
        let target_url = self.last_url.clone();
        self.autofill_with_onepassword(&target_url, Some(cred_id))
    }

    fn domains_strictly_match(current_host: &str, candidate_origin: &str) -> bool {
        let host = current_host.trim().to_ascii_lowercase();
        let cand = Self::extract_domain(candidate_origin.trim());
        if host.is_empty() || cand.is_empty() {
            return false;
        }
        host == cand
            || host.ends_with(&format!(".{}", cand))
            || cand.ends_with(&format!(".{}", host))
    }

    /// Queries 1Password CLI (`op`) via Touch ID (or strictly domain-matched isolated vault)
    /// and NEVER leaks credentials from unrelated domains.
    fn run_op_with_timeout(op_bin: &str, args: &[&str], secs: u64) -> Option<std::process::Output> {
        let mut child = Command::new(op_bin)
            .env_remove("HTTP_PROXY")
            .env_remove("HTTPS_PROXY")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .ok()?;
        let out_pipe = child.stdout.take();
        let err_pipe = child.stderr.take();
        let out_h = std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut s) = out_pipe {
                let _ = s.read_to_end(&mut b);
            }
            b
        });
        let err_h = std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut s) = err_pipe {
                let _ = s.read_to_end(&mut b);
            }
            b
        });
        let timeout = std::time::Duration::from_secs(secs);
        let start = std::time::Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(_) => break None,
            }
        }?;
        Some(std::process::Output {
            status,
            stdout: out_h.join().unwrap_or_default(),
            stderr: err_h.join().unwrap_or_default(),
        })
    }

    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub fn autofill_with_onepassword(&mut self, target_url: &str, cred_id: Option<&str>) -> String {
        let effective_url = if target_url.trim().is_empty() {
            self.last_url.clone()
        } else {
            Self::normalize_url_or_search(target_url)
        };
        let domain = Self::extract_domain(&effective_url);

        // 1. Explicit vault credential requested by ID: still verify domain matches or origin matches
        if let Some(cid) = cred_id.filter(|s| !s.is_empty() && *s != "1password") {
            if let Some(cred) = self.saved_credentials.iter().find(|c| c.id == cid).cloned() {
                if Self::domains_strictly_match(&domain, &cred.origin) || domain.is_empty() {
                    return format!(
                        r#"{{"status":"ok","source":"isolated-vault","domain":"{}","title":"{}","username":"{}","password":"{}","otp":"","message":"隔離 Vault から {} の認証情報を自動入力しました"}}"#,
                        escape_json_str(&cred.origin),
                        escape_json_str(&cred.origin),
                        escape_json_str(&cred.username),
                        escape_json_str(&cred.password),
                        escape_json_str(&cred.username)
                    );
                }
            }
        }

        // 2. Try official 1Password CLI (`op`) with strict domain matching (never fall back to items.first(), skipped in tests)
        if !cfg!(test) {
            if let Some(op_bin) = Self::find_op_binary() {
                if let Some(out) = Self::run_op_with_timeout(
                    &op_bin,
                    &["item", "list", "--categories", "Login", "--format=json"],
                    5,
                ) {
                    if out.status.success() {
                        let raw_list = String::from_utf8_lossy(&out.stdout);
                        if let Ok(parsed) = JsonValue::parse(&raw_list) {
                            if let Some(items) = parsed.as_array() {
                                let root_domain = Self::extract_root_domain(&domain);
                                let mut matched_id = String::new();
                                let mut matched_title = String::new();

                                for item in items {
                                    let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
                                    let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
                                    let mut url_match = false;
                                    if let Some(urls) = item.get("urls").and_then(|u| u.as_array()) {
                                        for u_obj in urls {
                                            let href = u_obj.get("href").and_then(|v| v.as_str()).unwrap_or("");
                                            if Self::domains_strictly_match(&domain, href) {
                                                url_match = true;
                                                break;
                                            }
                                        }
                                    }
                                    let title_lower = title.to_ascii_lowercase();
                                    let title_match = !root_domain.is_empty()
                                        && (title_lower == domain || title_lower == root_domain || title_lower.split_whitespace().any(|w| w == root_domain));
                                    if url_match || title_match {
                                        matched_id = id.to_string();
                                        matched_title = title.to_string();
                                        break;
                                    }
                                }

                                if !matched_id.is_empty() {
                                    if let Some(item_out) = Self::run_op_with_timeout(
                                        &op_bin,
                                        &["item", "get", &matched_id, "--format=json"],
                                        5,
                                    ) {
                                        if item_out.status.success() {
                                            let item_raw = String::from_utf8_lossy(&item_out.stdout);
                                            if let Ok(item_json) = JsonValue::parse(&item_raw) {
                                                let mut username = String::new();
                                                let mut password = String::new();
                                                let mut otp = String::new();
                                                if let Some(fields) = item_json.get("fields").and_then(|f| f.as_array()) {
                                                    for f in fields {
                                                        let purpose = f.get("purpose").and_then(|v| v.as_str()).unwrap_or("");
                                                        let label = f.get("label").and_then(|v| v.as_str()).unwrap_or("");
                                                        let ftype = f.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                                        let val = f.get("value").and_then(|v| v.as_str()).unwrap_or("");
                                                        let totp = f.get("totp").and_then(|v| v.as_str()).unwrap_or("");
                                                        if purpose == "USERNAME" || label.eq_ignore_ascii_case("username") || label.eq_ignore_ascii_case("email") {
                                                            if username.is_empty() && !val.is_empty() {
                                                                username = val.to_string();
                                                            }
                                                        } else if purpose == "PASSWORD" || ftype == "CONCEALED" || label.eq_ignore_ascii_case("password") {
                                                            if password.is_empty() && !val.is_empty() {
                                                                password = val.to_string();
                                                            }
                                                        } else if ftype == "OTP" || !totp.is_empty() {
                                                            if !totp.is_empty() {
                                                                otp = totp.to_string();
                                                            } else if !val.is_empty() {
                                                                otp = val.to_string();
                                                            }
                                                        }
                                                    }
                                                }
                                                return format!(
                                                    r#"{{"status":"ok","source":"1password-cli","domain":"{}","title":"{}","username":"{}","password":"{}","otp":"{}","message":"1Password (op CLI · Touch ID) から「{}」の認証情報{}を自動入力しました"}}"#,
                                                    escape_json_str(&domain),
                                                    escape_json_str(&matched_title),
                                                    escape_json_str(&username),
                                                    escape_json_str(&password),
                                                    escape_json_str(&otp),
                                                    escape_json_str(&matched_title),
                                                    if otp.is_empty() { "" } else { " + ワンタイムパスワード(OTP)" }
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 3. Strictly domain-matched credential in isolated Vault (never fall back to saved_credentials.first())
        if let Some(cred) = self
            .saved_credentials
            .iter()
            .find(|c| Self::domains_strictly_match(&domain, &c.origin))
            .cloned()
        {
            return format!(
                r#"{{"status":"ok","source":"isolated-vault","domain":"{}","title":"{}","username":"{}","password":"{}","otp":"","message":"隔離 Vault から {} ({}) を自動入力しました"}}"#,
                escape_json_str(&domain),
                escape_json_str(&cred.origin),
                escape_json_str(&cred.username),
                escape_json_str(&cred.password),
                escape_json_str(&cred.username),
                escape_json_str(&cred.origin)
            );
        }

        format!(
            r#"{{"status":"info","source":"no-match","domain":"{}","title":"","username":"","password":"","otp":"","message":"{} に一致する認証情報が見つかりませんでした（1Password / Vault に登録されているドメインのみ自動入力されます）"}}"#,
            escape_json_str(&domain),
            escape_json_str(&domain)
        )
    }

    fn extract_domain(url: &str) -> String {
        let without_proto = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .unwrap_or(url);
        without_proto
            .split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    }

    fn extract_root_domain(host: &str) -> String {
        let parts: Vec<&str> = host.split('.').collect();
        if parts.len() >= 2 {
            parts[parts.len() - 2].to_string()
        } else {
            host.to_string()
        }
    }

    /// Fetches live HTML for the Native DOM WebView / iframe (`GET /api/browser/live-dom?url=...`)
    /// using the isolated cookie jar `.agent-kanban/browser-profile/webview-cookies.txt`,
    /// injecting `<base href>` and the native 1Password / navigation bridge script for 120fps zero-lag browsing.
    pub fn fetch_live_dom_html(&mut self, raw_input: &str) -> String {
        self.fetch_live_dom_html_with_nonce(raw_input, "")
    }

    pub fn fetch_live_dom_html_with_nonce(&mut self, raw_input: &str, nonce: &str) -> String {
        let target_url = Self::normalize_url_or_search(raw_input);
        if !(target_url.starts_with("http://") || target_url.starts_with("https://")) {
            return "<!doctype html><html><body><h3>Unsupported URL scheme</h3></body></html>".to_string();
        }
        self.last_url = target_url.clone();
        let _ = std::fs::create_dir_all(&self.profile_dir);
        let cookie_jar = self.profile_dir.join("webview-cookies.txt");
        let jar_str = cookie_jar.to_string_lossy().to_string();

        let output = Command::new("curl")
            .env_remove("HTTP_PROXY")
            .env_remove("HTTPS_PROXY")
            .env_remove("http_proxy")
            .env_remove("https_proxy")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .args([
                "--noproxy",
                "*",
                "-L",
                "-s",
                "--compressed",
                "--max-time",
                "8",
                "-b",
                &jar_str,
                "-c",
                &jar_str,
                "-A",
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15",
                "-H",
                "Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                "-H",
                "Accept-Language: ja-JP,ja;q=0.9,en-US;q=0.8,en;q=0.7",
                "-w",
                "\n__AGENT_KANBAN_EFFECTIVE_URL__:%{url_effective}",
                &target_url,
            ])
            .output();

        let (raw_html, effective_url) = match output {
            Ok(out) if !out.stdout.is_empty() => {
                let text = String::from_utf8_lossy(&out.stdout).to_string();
                if let Some((body, eff)) = text.rsplit_once("\n__AGENT_KANBAN_EFFECTIVE_URL__:") {
                    let clean_eff = eff.trim().to_string();
                    (
                        body.to_string(),
                        if clean_eff.is_empty() {
                            target_url.clone()
                        } else {
                            clean_eff
                        },
                    )
                } else {
                    (text, target_url.clone())
                }
            }
            _ => (
                format!(
                    "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body style=\"font-family:-apple-system,sans-serif;padding:24px;color:#1e293b;\"><h3>ページを読み込めませんでした</h3><p>URL: <code>{}</code></p></body></html>",
                    escape_json_str(&target_url),
                    escape_json_str(&target_url)
                ),
                target_url.clone(),
            ),
        };

        self.last_url = effective_url.clone();
        if let Some(title) = Self::extract_html_title(&raw_html) {
            if !title.is_empty() {
                self.last_title = title;
            }
        }

        let base_href = Self::compute_base_href(&effective_url);
        let script_tag = if nonce.is_empty() {
            DESIGN_MODE_BRIDGE_SCRIPT.to_string()
        } else {
            DESIGN_MODE_BRIDGE_SCRIPT.replacen(
                "<script>",
                &format!("<script nonce=\"{}\">", escape_json_str(nonce)),
                1,
            )
        };
        let head_injection = format!(
            "<base href=\"{}\"><style>html, body {{ max-width: 100% !important; overflow-x: auto !important; box-sizing: border-box !important; }}</style>{}",
            escape_json_str(&base_href),
            script_tag
        );
        if let Some(idx) = raw_html.to_ascii_lowercase().find("<head>") {
            let insert_pos = idx + 6;
            let mut out = String::with_capacity(raw_html.len() + head_injection.len());
            out.push_str(&raw_html[..insert_pos]);
            out.push_str(&head_injection);
            out.push_str(&raw_html[insert_pos..]);
            out
        } else {
            format!("{}{}", head_injection, raw_html)
        }
    }

    fn compute_base_href(url: &str) -> String {
        if let Some(scheme_idx) = url.find("://") {
            let after_scheme = &url[scheme_idx + 3..];
            if let Some(slash_idx) = after_scheme.rfind('/') {
                return url[..scheme_idx + 3 + slash_idx + 1].to_string();
            }
            return format!("{}/", url);
        }
        url.to_string()
    }

    fn extract_html_title(html: &str) -> Option<String> {
        let lower = html.to_ascii_lowercase();
        let start = lower.find("<title")?;
        let after_open = html[start..].find('>')? + start + 1;
        let end = lower[after_open..].find("</title>")? + after_open;
        let raw = html[after_open..end].trim();
        if raw.is_empty() {
            None
        } else {
            Some(
                raw.replace("&amp;", "&")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&#39;", "'")
                    .replace("&quot;", "\""),
            )
        }
    }

    pub fn import_extension_one_way(&mut self, source_path: &str) -> Result<String, String> {
        let src = Path::new(source_path.trim());
        if !src.exists() {
            return Err(format!("指定パスが存在しません: {}", source_path));
        }

        // Resolve either direct extension folder (with manifest.json) or highest version subfolder
        let resolved_src = if src.join("manifest.json").exists() {
            src.to_path_buf()
        } else {
            let mut latest_ver: Option<PathBuf> = None;
            if let Ok(entries) = std::fs::read_dir(src) {
                for ent in entries.flatten() {
                    if ent.path().join("manifest.json").exists() {
                        latest_ver = Some(ent.path());
                    }
                }
            }
            latest_ver.ok_or_else(|| {
                "manifest.json を含む Chrome 拡張機能ディレクトリが見つかりません".to_string()
            })?
        };

        let ext_folder_name = src
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("custom-extension");
        let dest_dir = self.extensions_dir.join(ext_folder_name);
        Self::copy_dir_recursive(&resolved_src, &dest_dir)
            .map_err(|e| format!("拡張機能のコピーに失敗しました: {}", e))?;

        let _ = self.restart_with_extensions();
        Ok(self.get_profile_status_json())
    }

    fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let dest_path = dst.join(entry.file_name());
            if ty.is_dir() {
                Self::copy_dir_recursive(&entry.path(), &dest_path)?;
            } else {
                std::fs::copy(entry.path(), dest_path)?;
            }
        }
        Ok(())
    }

    fn collect_enabled_extension_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.extensions_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() && p.join("manifest.json").exists() {
                    paths.push(p.to_string_lossy().to_string());
                }
            }
        }
        paths
    }

    fn list_isolated_and_discoverable_extensions(&self) -> Vec<InstalledExtensionInfo> {
        let mut list = Vec::new();

        // 1. Extensions already installed inside `.agent-kanban/browser-profile/extensions/`
        if let Ok(entries) = std::fs::read_dir(&self.extensions_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                let manifest_path = p.join("manifest.json");
                if p.is_dir() && manifest_path.exists() {
                    let id = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("ext")
                        .to_string();
                    let (name, version, desc) = Self::parse_extension_manifest(&manifest_path, &id);
                    list.push(InstalledExtensionInfo {
                        id,
                        name,
                        version,
                        description: desc,
                        path: p.to_string_lossy().to_string(),
                        enabled: true,
                        source: "isolated (.agent-kanban/browser-profile)".to_string(),
                    });
                }
            }
        }

        // 2. Discoverable extensions from host Chrome (read-only discovery for optional 1-way copy)
        if let Some(home) = agent_kanban_core::env_config::home_dir() {
            let host_ext_root = Path::new(&home)
                .join("Library/Application Support/Google/Chrome/Default/Extensions");
            if let Ok(entries) = std::fs::read_dir(&host_ext_root) {
                for ent in entries.flatten().take(12) {
                    let ext_id = ent
                        .file_name()
                        .to_str()
                        .unwrap_or("")
                        .to_string();
                    if ext_id.is_empty() || list.iter().any(|x| x.id == ext_id) {
                        continue;
                    }
                    if let Ok(vers) = std::fs::read_dir(ent.path()) {
                        for v_ent in vers.flatten() {
                            let m_path = v_ent.path().join("manifest.json");
                            if m_path.exists() {
                                let (name, version, desc) =
                                    Self::parse_extension_manifest(&m_path, &ext_id);
                                list.push(InstalledExtensionInfo {
                                    id: ext_id.clone(),
                                    name,
                                    version,
                                    description: desc,
                                    path: ent.path().to_string_lossy().to_string(),
                                    enabled: false,
                                    source: "host-discoverable (未インポート・隔離済み)".to_string(),
                                });
                                break;
                            }
                        }
                    }
                }
            }
        }

        list
    }

    fn parse_extension_manifest(manifest_path: &Path, fallback_id: &str) -> (String, String, String) {
        if let Ok(raw) = std::fs::read_to_string(manifest_path) {
            if let Ok(parsed) = JsonValue::parse(&raw) {
                let raw_name = parsed
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(fallback_id);
                let name = if raw_name.starts_with("__MSG_") {
                    match fallback_id {
                        "aeblfdkhhhdcdjpifhhbdiojplfjncoa" => "1Password – Password Manager",
                        "fmkadmapgofadopljbjfkapdkoienihi" => "React Developer Tools",
                        "nhdogjmejiglipccpnnnanhbledajbpd" => "Vue.js devtools",
                        _ => fallback_id,
                    }
                } else {
                    raw_name
                };
                let version = parsed
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("1.0.0")
                    .to_string();
                let raw_desc = parsed
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Chrome 拡張機能");
                let desc = if raw_desc.starts_with("__MSG_") {
                    "Manifest V3 Chrome Extension".to_string()
                } else {
                    raw_desc.to_string()
                };
                return (name.to_string(), version, desc);
            }
        }
        (
            fallback_id.to_string(),
            "1.0.0".to_string(),
            "Chrome 拡張機能".to_string(),
        )
    }

    fn load_vault(&mut self) {
        if let Ok(raw) = std::fs::read_to_string(&self.vault_file) {
            if let Ok(parsed) = JsonValue::parse(&raw) {
                if let Some(arr) = parsed.as_array() {
                    self.saved_credentials.clear();
                    for item in arr {
                        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let origin = item.get("origin").and_then(|v| v.as_str()).unwrap_or("");
                        let username = item.get("username").and_then(|v| v.as_str()).unwrap_or("");
                        let password = item.get("password").and_then(|v| v.as_str()).unwrap_or("");
                        let updated_at = item
                            .get("updatedAt")
                            .and_then(|v| v.as_str())
                            .unwrap_or("保存済み");
                        if !origin.is_empty() && !username.is_empty() {
                            self.saved_credentials.push(SavedCredential {
                                id: id.to_string(),
                                origin: origin.to_string(),
                                username: username.to_string(),
                                password: password.to_string(),
                                updated_at: updated_at.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    fn persist_vault(&self) {
        let items: Vec<String> = self
            .saved_credentials
            .iter()
            .map(|c| {
                format!(
                    r#"{{"id":"{}","origin":"{}","username":"{}","password":"{}","updatedAt":"{}"}}"#,
                    escape_json_str(&c.id),
                    escape_json_str(&c.origin),
                    escape_json_str(&c.username),
                    escape_json_str(&c.password),
                    escape_json_str(&c.updated_at)
                )
            })
            .collect();
        let payload = format!("[{}]", items.join(","));
        if agent_kanban_core::atomic_write_string(&self.vault_file, &payload).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &self.vault_file,
                    std::fs::Permissions::from_mode(0o600),
                );
            }
        }
    }

    pub fn normalize_url_or_search(raw_input: &str) -> String {
        let trimmed = raw_input.trim();
        if trimmed.is_empty() {
            return "https://docs.cloud.google.com/docs?hl=ja".to_string();
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return trimmed.to_string();
        }
        if trimmed.starts_with("127.0.0.1")
            || trimmed.starts_with("localhost")
            || trimmed.starts_with("0.0.0.0")
        {
            return format!("http://{}", trimmed);
        }
        if trimmed.contains('.') && !trimmed.contains(' ') {
            return format!("https://{}", trimmed);
        }
        let mut encoded = String::with_capacity(trimmed.len() * 3);
        for b in trimmed.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    encoded.push(b as char);
                }
                b' ' => encoded.push('+'),
                _ => encoded.push_str(&format!("%{:02X}", b)),
            }
        }
        format!("https://www.google.com/search?q={}", encoded)
    }
}

fn random_bytes_16() -> [u8; 16] {
    let mut out = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(&mut out).is_ok() {
            return out;
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0x1234_5678);
    let pid = std::process::id() as u128;
    let mixed = nanos ^ (pid.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    out.copy_from_slice(&mixed.to_le_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Lightweight RFC 6455 WebSocket client for local Chrome DevTools Protocol (`127.0.0.1:9333`).
struct CdpWsSession {
    stream: TcpStream,
    read_buf: Vec<u8>,
    next_id: u64,
}

impl CdpWsSession {
    fn connect(port: u16, ws_path: &str) -> Result<Self, String> {
        let addr = format!("127.0.0.1:{}", port);
        let mut stream = TcpStream::connect_timeout(
            &addr.parse().map_err(|e| format!("{}", e))?,
            Duration::from_millis(1500),
        )
        .map_err(|e| format!("CDP WS connect failed: {}", e))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(4500)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(4500)));

        let ws_key = base64_encode(&random_bytes_16());
        let handshake = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nOrigin: http://127.0.0.1:43110\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n",
            ws_path, addr, ws_key
        );
        stream
            .write_all(handshake.as_bytes())
            .map_err(|e| format!("CDP WS handshake write error: {}", e))?;

        let mut buf = Vec::with_capacity(4096);
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            let n = stream
                .read(&mut chunk)
                .map_err(|e| format!("CDP WS handshake read error: {}", e))?;
            if n == 0 {
                return Err("CDP WS closed during handshake".to_string());
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > 32 * 1024 {
                return Err("CDP WS handshake header too large".to_string());
            }
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };

        let header_str = String::from_utf8_lossy(&buf[..header_end]);
        let status_line = header_str.lines().next().unwrap_or("");
        if !status_line.contains(" 101 ") {
            return Err(format!("CDP WS handshake rejected: {}", status_line));
        }

        let leftover = buf[header_end..].to_vec();
        Ok(Self {
            stream,
            read_buf: leftover,
            next_id: 1,
        })
    }

    fn call(&mut self, method: &str, params_json: &str) -> Result<String, String> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = format!(
            r#"{{"id":{},"method":"{}","params":{}}}"#,
            id, method, params_json
        );
        self.write_frame(0x81, payload.as_bytes())?;

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        for _ in 0..2048 {
            if std::time::Instant::now() >= deadline {
                break;
            }
            let msg = self.read_text_message()?;
            if let Ok(parsed) = JsonValue::parse(&msg) {
                if parsed.get("id").and_then(|v| v.as_u64()) == Some(id) {
                    return Ok(msg);
                }
            }
        }
        Err(format!("CDP response timeout for {}", method))
    }

    fn write_frame(&mut self, first_byte: u8, payload: &[u8]) -> Result<(), String> {
        let len = payload.len();
        let rnd = random_bytes_16();
        let mask_key: [u8; 4] = [rnd[0], rnd[1], rnd[2], rnd[3]];
        let mut frame = Vec::with_capacity(14 + len);
        frame.push(first_byte);

        if len <= 125 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }

        frame.extend_from_slice(&mask_key);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask_key[i & 3]);
        }

        self.stream
            .write_all(&frame)
            .map_err(|e| format!("CDP WS write error: {}", e))?;
        self.stream
            .flush()
            .map_err(|e| format!("CDP WS flush error: {}", e))
    }

    fn read_exact_buffered(&mut self, len: usize) -> Result<Vec<u8>, String> {
        while self.read_buf.len() < len {
            let mut chunk = [0u8; 16384];
            let n = self
                .stream
                .read(&mut chunk)
                .map_err(|e| format!("CDP WS read error: {}", e))?;
            if n == 0 {
                return Err("CDP WS EOF".to_string());
            }
            self.read_buf.extend_from_slice(&chunk[..n]);
        }
        let out: Vec<u8> = self.read_buf.drain(..len).collect();
        Ok(out)
    }

    fn read_text_message(&mut self) -> Result<String, String> {
        const MAX_CDP_WS_FRAME_BYTES: usize = 32 * 1024 * 1024;
        let mut assembled = Vec::new();
        loop {
            let hdr = self.read_exact_buffered(2)?;
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0f;
            let masked = (hdr[1] & 0x80) != 0;
            let mut payload_len = (hdr[1] & 0x7f) as usize;

            if payload_len == 126 {
                let ext = self.read_exact_buffered(2)?;
                payload_len = u16::from_be_bytes([ext[0], ext[1]]) as usize;
            } else if payload_len == 127 {
                let ext = self.read_exact_buffered(8)?;
                let raw_len = u64::from_be_bytes([
                    ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7],
                ]);
                if raw_len > MAX_CDP_WS_FRAME_BYTES as u64 {
                    return Err(format!("CDP WS frame too large: {} bytes", raw_len));
                }
                payload_len = raw_len as usize;
            }
            if payload_len > MAX_CDP_WS_FRAME_BYTES
                || assembled.len().saturating_add(payload_len) > MAX_CDP_WS_FRAME_BYTES
            {
                return Err(format!("CDP WS message exceeds {} byte cap", MAX_CDP_WS_FRAME_BYTES));
            }

            let mask_key = if masked {
                let k = self.read_exact_buffered(4)?;
                Some([k[0], k[1], k[2], k[3]])
            } else {
                None
            };

            let mut data = self.read_exact_buffered(payload_len)?;
            if let Some(k) = mask_key {
                for (i, b) in data.iter_mut().enumerate() {
                    *b ^= k[i & 3];
                }
            }

            if opcode == 0x8 {
                return Err("CDP WS closed by peer".to_string());
            } else if opcode == 0x9 {
                let _ = self.write_frame(0x8A, &data);
                continue;
            } else if opcode == 0xA {
                continue;
            }

            assembled.extend_from_slice(&data);
            if fin {
                break;
            }
        }
        Ok(String::from_utf8_lossy(&assembled).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strict_domain_matching_prevents_credential_leak() {
        assert!(IsolatedChromeManager::domains_strictly_match(
            "github.com",
            "https://github.com/login"
        ));
        assert!(IsolatedChromeManager::domains_strictly_match(
            "gist.github.com",
            "github.com"
        ));
        assert!(!IsolatedChromeManager::domains_strictly_match(
            "evil-github.com",
            "github.com"
        ));
        assert!(!IsolatedChromeManager::domains_strictly_match(
            "unrelated.example.org",
            "github.com"
        ));

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_dir = std::env::temp_dir().join(format!("chiasma-browser-test-{}", nanos));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mut mgr = IsolatedChromeManager::new(&tmp_dir.to_string_lossy());
        mgr.profile_dir = tmp_dir.clone();
        mgr.vault_file = tmp_dir.join("vault.json");
        mgr.saved_credentials.clear();
        mgr.save_credential("github.com", "alice", "secret-pw");

        // Unrelated domain must NOT receive github.com credential
        let resp = mgr.autofill_with_onepassword("https://evil-github.com/login", None);
        assert!(!resp.contains("secret-pw"));
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
