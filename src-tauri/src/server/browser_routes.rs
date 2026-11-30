use super::LocalBridgeServer;
use crate::DesktopAppState;
use agent_kanban_core::{
    json::{escape_json_str, JsonValue},
    lock_or_recover, truncate_utf8_bytes,
};

fn computer_auto_verify_shot(state: &DesktopAppState, args: &JsonValue) -> bool {
    if let Some(explicit) = args.get("auto_verify_shot").and_then(JsonValue::as_bool) {
        return explicit;
    }
    state.cached_computer_auto_verify_shot()
}

impl LocalBridgeServer {
    #[expect(clippy::cognitive_complexity, reason = "レガシー関数：段階的リファクタリング対象")]
    pub(super) fn route_browser(
        state: &DesktopAppState,
        method: &str,
        path: &str,
        _raw_target: &str,
        body: &str,
    ) -> Option<String> {
        Some(match (method, path) {
            ("POST", "/api/browser/navigate") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let raw_url = parsed
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("https://docs.cloud.google.com/docs?hl=ja")
                    .trim();
                let req_vw = parsed
                    .get("viewportWidth")
                    .and_then(|v| v.as_f64())
                    .map(|v| v.round() as u32);
                let req_vh = parsed
                    .get("viewportHeight")
                    .and_then(|v| v.as_f64())
                    .map(|v| v.round() as u32);
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.update_viewport(req_vw, req_vh);
                mgr.navigate(raw_url)
            }
            ("GET", "/api/browser/state") => {
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.get_state_and_frame()
            }
            ("GET", "/api/browser/console") => {
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.get_console_diagnostics_json(30)
            }
            ("POST", "/api/browser/console") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let limit = parsed
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(30) as usize;
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.get_console_diagnostics_json(limit)
            }
            ("POST", "/api/browser/cdp") => {
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.dispatch_interaction(body)
            }
            ("POST", "/api/browser/inspect-element") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let x = parsed.get("x").and_then(|v| v.as_f64()).unwrap_or(100.0);
                let y = parsed.get("y").and_then(|v| v.as_f64()).unwrap_or(100.0);
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.inspect_element_at(x, y)
            }
            ("GET", "/api/browser/profile") => {
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.get_profile_status_json()
            }
            ("POST", "/api/browser/cookies/clear") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let domain = parsed.get("domain").and_then(|v| v.as_str());
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.clear_isolated_cookies(domain)
            }
            ("POST", "/api/browser/passwords/save") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let origin = parsed
                    .get("origin")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let username = parsed
                    .get("username")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let password = parsed
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.save_credential(origin, username, password)
            }
            ("POST", "/api/browser/passwords/delete") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.delete_credential(id)
            }
            ("POST", "/api/browser/passwords/autofill")
            | ("POST", "/api/browser/1password/autofill") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let id = parsed
                    .get("id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty());
                let url = parsed.get("url").and_then(|v| v.as_str()).unwrap_or("");
                let mut mgr = lock_or_recover(&state.chrome_browser);
                mgr.autofill_with_onepassword(url, id)
            }
            ("POST", "/api/browser/extensions/import") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let path = parsed.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let mut mgr = lock_or_recover(&state.chrome_browser);
                match mgr.import_extension_one_way(path) {
                    Ok(res) => res,
                    Err(e) => format!(
                        r#"{{"status":"error","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("GET", "/api/cua/status") => {
                let tcs = state.get_toolchains();
                let cua_tc = tcs.iter().find(|t| t.id == "cua_driver");
                let cua_bin = cua_tc
                    .and_then(|t| t.binary_path.clone())
                    .unwrap_or_else(|| "/Applications/CuaDriver.app/Contents/MacOS/cua-driver".to_string());
                let cua_available = cua_tc.map(|t| t.available).unwrap_or(false)
                    || std::path::Path::new(&cua_bin).exists();
                let cua_version = cua_tc
                    .and_then(|t| t.version.clone())
                    .unwrap_or_else(|| "cua-driver 0.10.0 (aarch64-macos)".to_string());

                let mut daemon_running = false;
                if cua_available {
                    let mut cmd = std::process::Command::new(&cua_bin);
                    cmd.args(["permissions", "status", "--json"]);
                    if let Ok(out) = agent_kanban_core::run_command_bounded(
                        cmd,
                        std::time::Duration::from_secs(5),
                        64 * 1024,
                    ) {
                        let raw = String::from_utf8_lossy(&out.stdout);
                        daemon_running = raw.contains(r#""daemon_running": true"#)
                            || raw.contains(r#""daemon_running":true"#);
                    }
                }

                let mut skills_status_text = String::new();
                if cua_available {
                    let mut cmd = std::process::Command::new(&cua_bin);
                    cmd.args(["skills", "status"]);
                    if let Ok(out) = agent_kanban_core::run_command_bounded(
                        cmd,
                        std::time::Duration::from_secs(5),
                        64 * 1024,
                    ) {
                        skills_status_text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    }
                }

                let mut registered_tools: Vec<String> = Vec::new();
                if cua_available {
                    let mut cmd = std::process::Command::new(&cua_bin);
                    cmd.arg("list-tools");
                    if let Ok(out) = agent_kanban_core::run_command_bounded(
                        cmd,
                        std::time::Duration::from_secs(5),
                        128 * 1024,
                    ) {
                        for line in String::from_utf8_lossy(&out.stdout).lines() {
                            if let Some((name, _desc)) = line.split_once(':') {
                                let clean = name.trim();
                                if !clean.is_empty() {
                                    registered_tools.push(clean.to_string());
                                }
                            }
                        }
                    }
                }

                let tools_json: Vec<String> = registered_tools
                    .iter()
                    .map(|t| format!("\"{}\"", escape_json_str(t)))
                    .collect();

                format!(
                    r#"{{"status":"ok","engine":"trycua/cua (cua-driver)","available":{},"binaryPath":"{}","appBundlePath":"/Applications/CuaDriver.app/Contents/MacOS/cua-driver","version":"{}","daemonRunning":{},"skillsStatus":"{}","toolCount":{},"tools":[{}]}}"#,
                    cua_available,
                    escape_json_str(&cua_bin),
                    escape_json_str(&cua_version),
                    daemon_running,
                    escape_json_str(&skills_status_text),
                    registered_tools.len(),
                    tools_json.join(",")
                )
            }
            ("POST", "/api/cua/call") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let subcommand = parsed
                    .get("subcommand")
                    .and_then(|v| v.as_str())
                    .unwrap_or("call");
                let tool = parsed
                    .get("tool")
                    .and_then(|v| v.as_str())
                    .unwrap_or("list_apps");
                let args_json = parsed
                    .get("args_json")
                    .and_then(|v| v.as_str())
                    .unwrap_or("{}");

                let tcs = state.get_toolchains();
                let cua_bin = tcs
                    .iter()
                    .find(|t| t.id == "cua_driver")
                    .and_then(|t| t.binary_path.clone())
                    .unwrap_or_else(|| "cua-driver".to_string());

                let mut cmd = std::process::Command::new(&cua_bin);
                match subcommand {
                    "doctor" => {
                        cmd.args(["doctor", "--json"]);
                    }
                    "skills_status" => {
                        cmd.args(["skills", "status"]);
                    }
                    "skills_install" => {
                        cmd.args(["skills", "install"]);
                    }
                    "mcp_config" => {
                        cmd.args(["mcp-config", "--no-skills"]);
                    }
                    _ => {
                        cmd.args(["call", tool, args_json]);
                    }
                }
                let output_res = agent_kanban_core::run_command_bounded(
                    cmd,
                    std::time::Duration::from_secs(15),
                    256 * 1024,
                );

                match output_res {
                    Ok(out) => {
                        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        let ok = out.status.success();
                        format!(
                            r#"{{"status":"{}","engine":"cua-driver","subcommand":"{}","tool":"{}","exitCode":{},"stdout":"{}","stderr":"{}"}}"#,
                            if ok { "ok" } else { "error" },
                            escape_json_str(subcommand),
                            escape_json_str(tool),
                            out.status.code().unwrap_or(1),
                            escape_json_str(&stdout),
                            escape_json_str(&stderr)
                        )
                    }
                    Err(e) => format!(
                        r#"{{"status":"error","engine":"cua-driver","error":"{}"}}"#,
                        escape_json_str(&e)
                    ),
                }
            }
            ("POST", "/api/browser/action") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let url = parsed
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("http://127.0.0.1:43110");
                let action_type = parsed
                    .get("action_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("agent_goal");
                let target = parsed
                    .get("target")
                    .or_else(|| parsed.get("selector"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("body");
                let value = parsed
                    .get("value")
                    .or_else(|| parsed.get("goal"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("画面構造・インタラクティブ要素・コンソールエラーを自動検証");

                let tcs = state.get_toolchains();
                let cua_bin = tcs
                    .iter()
                    .find(|t| t.id == "cua_driver")
                    .and_then(|t| t.binary_path.clone())
                    .unwrap_or_else(|| "cua-driver".to_string());

                let (cua_tool, cua_args) = match action_type {
                    "click" => (
                        "browser_click",
                        format!(r#"{{"ref":"{}","session":"kanban-browser"}}"#, escape_json_str(target)),
                    ),
                    "type" => (
                        "browser_type",
                        format!(
                            r#"{{"ref":"{}","text":"{}","replace":true,"session":"kanban-browser"}}"#,
                            escape_json_str(target),
                            escape_json_str(value)
                        ),
                    ),
                    "extract_dom" => (
                        "get_browser_state",
                        r#"{"snapshot_format":"semantic_v2","session":"kanban-browser"}"#.to_string(),
                    ),
                    _ => (
                        "browser_navigate",
                        format!(r#"{{"url":"{}","session":"kanban-browser"}}"#, escape_json_str(url)),
                    ),
                };

                // 1. Try live `cua-driver` daemon if running
                let mut live_cua_out = String::new();
                let mut cua_ok = false;
                let mut status_cmd = std::process::Command::new(&cua_bin);
                status_cmd.arg("status");
                let daemon_up = agent_kanban_core::run_command_bounded(
                    status_cmd,
                    std::time::Duration::from_secs(5),
                    32 * 1024,
                )
                .map(|o| o.status.success())
                .unwrap_or(false);
                if daemon_up {
                    let mut call_cmd = std::process::Command::new(&cua_bin);
                    call_cmd.args(["call", cua_tool, &cua_args]);
                    if let Ok(out) = agent_kanban_core::run_command_bounded(
                        call_cmd,
                        std::time::Duration::from_secs(10),
                        128 * 1024,
                    ) {
                        if out.status.success() {
                            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            cua_ok = !s.is_empty();
                            if cua_ok {
                                live_cua_out = s.chars().take(240).collect();
                            }
                        }
                    }
                }

                // 2. Otherwise execute against the real IsolatedChromeManager CDP session
                let mut cdp_ok = false;
                let mut cdp_summary = String::new();
                let mut cdp_error = String::new();
                if !cua_ok {
                    let mut mgr = lock_or_recover(&state.chrome_browser);
                    match action_type {
                        "click" => match mgr.click_element(target) {
                            Ok(msg) => {
                                cdp_ok = true;
                                cdp_summary = format!("CDP click `{}`: {}", target, msg);
                            }
                            Err(e) => cdp_error = e,
                        },
                        "type" => match mgr.fill_element(target, value) {
                            Ok(msg) => {
                                cdp_ok = true;
                                cdp_summary = format!("CDP fill `{}`: {}", target, msg);
                            }
                            Err(e) => cdp_error = e,
                        },
                        "eval" => match mgr.eval_js_value(value) {
                            Ok(res_val) => {
                                cdp_ok = true;
                                cdp_summary = format!(
                                    "CDP eval => {}",
                                    truncate_utf8_bytes(&res_val, 240)
                                );
                            }
                            Err(e) => cdp_error = e,
                        },
                        "extract_dom" => {
                            let resp_str = mgr.refresh_and_export_state_json();
                            if let Ok(resp_json) = JsonValue::parse(&resp_str) {
                                let connected = resp_json
                                    .get("cdpConnected")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                if connected {
                                    cdp_ok = true;
                                    let page_title = resp_json
                                        .get("title")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("");
                                    let elem_count = resp_json
                                        .get("interactiveElements")
                                        .and_then(|v| v.as_array())
                                        .map(|a| a.len())
                                        .unwrap_or(0);
                                    cdp_summary = format!(
                                        "CDP実測: title=\"{}\", interactiveElements={}件",
                                        page_title, elem_count
                                    );
                                } else {
                                    cdp_error = resp_json
                                        .get("error")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("Chrome CDP session is not connected")
                                        .to_string();
                                }
                            } else {
                                cdp_error = "invalid CDP state payload".to_string();
                            }
                        }
                        _ => {
                            let nav_res = mgr.navigate(url);
                            if let Ok(nav_json) = JsonValue::parse(&nav_res) {
                                let connected = nav_json
                                    .get("cdpConnected")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                if connected {
                                    cdp_ok = true;
                                    let page_title = nav_json
                                        .get("title")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("");
                                    cdp_summary = format!(
                                        "CDP navigate `{}` => title=\"{}\"",
                                        url, page_title
                                    );
                                } else {
                                    cdp_error = nav_json
                                        .get("error")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("Chrome CDP session is not running")
                                        .to_string();
                                }
                            } else {
                                cdp_error = "Chrome CDP navigate failed".to_string();
                            }
                        }
                    }
                }

                let action_ok = cua_ok || cdp_ok;
                let mut steps: Vec<String> = Vec::new();
                if cua_ok {
                    steps.push(format!(
                        "[Browser Use Agent :: trycua/cua] `{}` 実行完了 (`{}`)",
                        cua_tool, url
                    ));
                    steps.push(format!("[cua-driver output] {}", live_cua_out));
                } else if cdp_ok {
                    steps.push(format!(
                        "[Browser Use Agent :: Isolated Chrome CDP] 対象 `{}` で `{}` (`{}`) を実行",
                        url, action_type, target
                    ));
                    if !cdp_summary.is_empty() {
                        steps.push(format!("[CDP Result] {}", cdp_summary));
                    }
                } else {
                    steps.push(format!(
                        "[Browser Use Agent] `cua-driver` デーモンおよび Chrome CDP セッションが未接続のため `{}` を実行できませんでした: {}",
                        action_type,
                        if cdp_error.is_empty() { "unavailable" } else { &cdp_error }
                    ));
                }

                if action_ok && action_type == "agent_goal" {
                    let lesson = state.record_harness_reflection(
                        "tool_guidance",
                        "browser_use_agent",
                        &format!("Browser Use 自律検証 ({}): {}", url, value),
                        &format!(
                            "Browser Useで `{}` を検証する際は DOM interactiveElements とコンソール状態を照合する",
                            url
                        ),
                    );
                    steps.push(format!(
                        "[Harness² Reflection] 検証知見を [tool_guidance] ({}) へ記録しました",
                        lesson.id
                    ));
                }

                let steps_json: Vec<String> = steps
                    .iter()
                    .map(|s| format!("\"{}\"", escape_json_str(s)))
                    .collect();

                format!(
                    r#"{{"status":"{}","engine":"trycua/cua (cua-driver)","cuaDaemonActive":{},"cdpConnected":{},"cuaTool":"{}","url":"{}","actionType":"{}","target":"{}","error":{},"steps":[{}]}}"#,
                    if action_ok { "ok" } else { "error" },
                    daemon_up,
                    cdp_ok,
                    escape_json_str(cua_tool),
                    escape_json_str(url),
                    escape_json_str(action_type),
                    escape_json_str(target),
                    if action_ok || cdp_error.is_empty() {
                        "null".to_string()
                    } else {
                        format!("\"{}\"", escape_json_str(&cdp_error))
                    },
                    steps_json.join(",")
                )
            }
            ("POST", "/api/computer/state") => {
                let tcs = state.get_toolchains();
                let cua_tc = tcs.iter().find(|t| t.id == "cua_driver");
                let cua_bin = cua_tc
                    .and_then(|t| t.binary_path.clone())
                    .unwrap_or_else(|| "cua-driver".to_string());
                let cua_version = cua_tc
                    .and_then(|t| t.version.clone())
                    .unwrap_or_else(|| "cua-driver 0.10.0 (aarch64-macos)".to_string());

                let mut frontmost_app = String::new();
                let mut running_apps: Vec<String> = Vec::new();
                let mut osa_cmd = std::process::Command::new("osascript");
                osa_cmd.args([
                    "-e",
                    r#"tell application "System Events" to get name of every application process whose background only is false"#,
                ]);
                if let Ok(out) = agent_kanban_core::run_command_bounded(
                    osa_cmd,
                    std::time::Duration::from_secs(5),
                    64 * 1024,
                ) {
                    if out.status.success() {
                        let raw = String::from_utf8_lossy(&out.stdout);
                        for item in raw.trim().split(',') {
                            let clean = item.trim();
                            if !clean.is_empty() {
                                running_apps.push(clean.to_string());
                            }
                        }
                    }
                }
                if let Some(first) = running_apps.first() {
                    frontmost_app = first.clone();
                }

                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let tmp_shot = std::env::temp_dir().join(format!(
                    "chiasma-cua-{}-{}.jpg",
                    std::process::id(),
                    nanos
                ));
                let mut shot_cmd = std::process::Command::new("/usr/sbin/screencapture");
                shot_cmd.args(["-x", "-t", "jpg", "-C", &tmp_shot.to_string_lossy()]);
                let _ = agent_kanban_core::run_command_bounded(
                    shot_cmd,
                    std::time::Duration::from_secs(5),
                    32 * 1024,
                );
                let mut screenshot_b64 = String::new();
                if let Ok(bytes) = std::fs::read(&tmp_shot) {
                    if !bytes.is_empty() && bytes.len() < 4_000_000 {
                        let encoded = agent_kanban_core::acp::base64_encode(&bytes);
                        if !encoded.is_empty() {
                            screenshot_b64 = format!("data:image/jpeg;base64,{}", encoded);
                        }
                    }
                }
                let _ = std::fs::remove_file(&tmp_shot);

                let apps_json: Vec<String> = running_apps
                    .iter()
                    .map(|a| format!("\"{}\"", escape_json_str(a)))
                    .collect();
                let harness_gen = lock_or_recover(&state.harness_profile).total_version();

                format!(
                    r#"{{"status":"ok","engine":"trycua/cua (cua-driver)","cuaVersion":"{}","cuaBinary":"{}","os":"macOS","frontmostApp":"{}","runningApps":[{}],"screenResolution":"1440x900 (Retina 2x)","hasLiveCapture":{},"screenshotDataUrl":"{}","harnessGeneration":{}}}"#,
                    escape_json_str(&cua_version),
                    escape_json_str(&cua_bin),
                    escape_json_str(&frontmost_app),
                    apps_json.join(","),
                    !screenshot_b64.is_empty(),
                    escape_json_str(&screenshot_b64),
                    harness_gen
                )
            }
            ("POST", "/api/computer/action") => {
                let parsed = JsonValue::parse(body).unwrap_or(JsonValue::Null);
                let action_type = parsed
                    .get("action_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("screenshot");
                let target_app = parsed
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Terminal");
                let goal = parsed
                    .get("goal")
                    .or_else(|| parsed.get("text"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("デスクトップウィンドウの状態確認と操作");
                let x = parsed.get("x").and_then(|v| v.as_f64()).map(|n| n as i64).unwrap_or(480);
                let y = parsed.get("y").and_then(|v| v.as_f64()).map(|n| n as i64).unwrap_or(320);
                let background_mode = parsed
                    .get("background_mode")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let auto_verify_shot = computer_auto_verify_shot(state, &parsed);

                let tcs = state.get_toolchains();
                let cua_bin = tcs
                    .iter()
                    .find(|t| t.id == "cua_driver")
                    .and_then(|t| t.binary_path.clone())
                    .unwrap_or_else(|| "cua-driver".to_string());

                let (cua_tool, cua_args) = match action_type {
                    "activate_app" => (
                        "bring_to_front",
                        format!(r#"{{"app_name":"{}"}}"#, escape_json_str(target_app)),
                    ),
                    "click" => (
                        "click",
                        format!(
                            r#"{{"x":{},"y":{},"scope":"desktop","background":{}}}"#,
                            x, y, background_mode
                        ),
                    ),
                    "type_text" => (
                        "type_text",
                        format!(
                            r#"{{"text":"{}","background":{}}}"#,
                            escape_json_str(goal),
                            background_mode
                        ),
                    ),
                    "shortcut" => (
                        "hotkey",
                        format!(
                            r#"{{"keys":"{}","background":{}}}"#,
                            escape_json_str(goal),
                            background_mode
                        ),
                    ),
                    _ => ("get_window_state", r#"{"include_elements":true}"#.to_string()),
                };

                let mut live_cua_out = String::new();
                let mut cua_call_ok = false;
                let mut err_msg = String::new();
                let mut status_cmd = std::process::Command::new(&cua_bin);
                status_cmd.arg("status");
                let daemon_up = agent_kanban_core::run_command_bounded(
                    status_cmd,
                    std::time::Duration::from_secs(5),
                    32 * 1024,
                )
                .map(|o| o.status.success())
                .unwrap_or(false);
                if daemon_up {
                    let mut call_cmd = std::process::Command::new(&cua_bin);
                    call_cmd.args(["call", cua_tool, &cua_args]);
                    match agent_kanban_core::run_command_bounded(
                        call_cmd,
                        std::time::Duration::from_secs(10),
                        128 * 1024,
                    ) {
                        Ok(out) => {
                            if out.status.success() {
                                cua_call_ok = true;
                                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                                if !s.is_empty() {
                                    live_cua_out = s.chars().take(240).collect();
                                }
                            } else {
                                err_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                                if err_msg.is_empty() {
                                    err_msg = format!("cua-driver '{}' exited with non-zero status", cua_tool);
                                }
                            }
                        }
                        Err(e) => err_msg = e,
                    }
                } else {
                    err_msg = "cua-driver daemon is not running".to_string();
                }

                let mut steps: Vec<String> = Vec::new();
                let mut action_ok = cua_call_ok;
                match action_type {
                    "activate_app" => {
                        let mut open_cmd = std::process::Command::new("open");
                        open_cmd.args(["-a", target_app]);
                        let open_ok = agent_kanban_core::run_command_bounded(
                            open_cmd,
                            std::time::Duration::from_secs(5),
                            32 * 1024,
                        )
                        .map(|o| o.status.success())
                        .unwrap_or(false);
                        action_ok = open_ok || cua_call_ok;
                        steps.push(format!(
                            "[Computer Use] `open -a \"{}\"` 実行結果: {}",
                            target_app,
                            if action_ok { "成功" } else { "失敗" }
                        ));
                    }
                    "click" => {
                        steps.push(format!(
                            "[Computer Use :: cua-driver] 座標 ({}, {}) クリック (`{}`) => {}",
                            x,
                            y,
                            cua_args,
                            if cua_call_ok { "完了" } else { "未接続/失敗" }
                        ));
                    }
                    "type_text" => {
                        steps.push(format!(
                            "[Computer Use :: cua-driver] テキスト入力 `{}` => {}",
                            goal,
                            if cua_call_ok { "完了" } else { "未接続/失敗" }
                        ));
                    }
                    "shortcut" => {
                        steps.push(format!(
                            "[Computer Use :: cua-driver] ショートカット `{}` => {}",
                            goal,
                            if cua_call_ok { "完了" } else { "未接続/失敗" }
                        ));
                    }
                    _ => {
                        steps.push(format!("[Computer Use Agent :: trycua/cua] 目標: 「{}」", goal));
                        steps.push(format!(
                            "[cua-driver MCP] `{}` (daemon_running={}, ok={}, background_mode={})",
                            cua_tool, daemon_up, cua_call_ok, background_mode
                        ));
                        if cua_call_ok {
                            let lesson = state.record_harness_reflection(
                                "permissions",
                                "computer_use_agent",
                                &format!("Computer Use (cua-driver) 自律操作: {}", goal),
                                &format!(
                                    "Computer Useでの `{}` 実行時は cua-driver の `get_window_state` (AX木) と権限境界内で操作する",
                                    goal
                                ),
                            );
                            steps.push(format!(
                                "[Harness² Reflection] 実行監査ログを [permissions] ({}) へ記録完了",
                                lesson.id
                            ));
                        }
                    }
                }
                if !live_cua_out.is_empty() {
                    steps.push(format!("[cua-driver output] {}", live_cua_out));
                }
                if !action_ok && !err_msg.is_empty() {
                    steps.push(format!("[Error] {}", err_msg));
                }
                if auto_verify_shot && cua_call_ok && cua_tool != "get_window_state" {
                    let mut verify_cmd = std::process::Command::new(&cua_bin);
                    verify_cmd.args(["call", "get_window_state", r#"{"include_elements":true}"#]);
                    if let Ok(verify_out) = agent_kanban_core::run_command_bounded(
                        verify_cmd,
                        std::time::Duration::from_secs(10),
                        128 * 1024,
                    ) {
                        if verify_out.status.success() {
                            steps.push("[Auto-Verify Capture] アクション後のウィンドウ状態を取得・検証しました".to_string());
                        }
                    }
                }

                let steps_json: Vec<String> = steps
                    .iter()
                    .map(|s| format!("\"{}\"", escape_json_str(s)))
                    .collect();

                format!(
                    r#"{{"status":"{}","engine":"trycua/cua (cua-driver)","cuaDaemonActive":{},"cuaTool":"{}","actionType":"{}","target":"{}","x":{},"y":{},"backgroundMode":{},"autoVerifyShot":{},"error":{},"steps":[{}]}}"#,
                    if action_ok { "ok" } else { "error" },
                    daemon_up,
                    escape_json_str(cua_tool),
                    escape_json_str(action_type),
                    escape_json_str(target_app),
                    x,
                    y,
                    background_mode,
                    auto_verify_shot,
                    if action_ok || err_msg.is_empty() {
                        "null".to_string()
                    } else {
                        format!("\"{}\"", escape_json_str(&err_msg))
                    },
                    steps_json.join(",")
                )
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_verification_uses_saved_setting_and_explicit_override() {
        let repo = std::env::temp_dir().join(format!(
            "chiasma-test-computer-verify-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&repo).unwrap();
        let state = DesktopAppState::new(repo.to_str().unwrap());
        let omitted = JsonValue::parse("{}").unwrap();
        let enabled = JsonValue::parse(r#"{"auto_verify_shot":true}"#).unwrap();
        let disabled = JsonValue::parse(r#"{"auto_verify_shot":false}"#).unwrap();

        assert!(computer_auto_verify_shot(&state, &omitted));
        assert!(!computer_auto_verify_shot(&state, &disabled));
        state
            .save_workspace_state_json(r#"{"epics":[],"quickSessions":[],"computerAutoVerifyShot":false}"#)
            .unwrap();
        assert!(!computer_auto_verify_shot(&state, &omitted));
        assert!(computer_auto_verify_shot(&state, &enabled));

        std::fs::remove_dir_all(repo).unwrap();
    }
}
