#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod mcp_stdio;

use agent_kanban_core::env_config::{self, BridgeEnvConfig};
use agent_kanban_core::runner::AgentToolchainProbe;
use agent_kanban_desktop_lib::{server::LocalBridgeServer, DesktopAppState};
use std::sync::Arc;

pub(crate) fn read_bridge_auth_token(repo_dir: Option<&str>) -> Option<String> {
    let env_cfg = BridgeEnvConfig::from_env();
    if let Some(tok) = env_cfg.preferred_token() {
        return Some(tok.to_string());
    }
    if let Some(dir) = repo_dir.map(str::trim).filter(|d| !d.is_empty()) {
        let token_path = std::path::Path::new(dir).join(".chiasma/bridge-token");
        if let Ok(content) = std::fs::read_to_string(token_path) {
            let t = content.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    if let Some(home) = env_config::home_dir() {
        let token_path = std::path::PathBuf::from(home).join(".chiasma/bridge-token");
        if let Ok(content) = std::fs::read_to_string(token_path) {
            let t = content.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn parse_port_from_bridge_url(raw_url: &str) -> Option<u16> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);
    let (_, port_str) = authority.rsplit_once(':')?;
    let port = port_str.trim().parse::<u16>().ok()?;
    (port > 0).then_some(port)
}

pub(crate) fn read_bridge_port() -> u16 {
    let env_cfg = BridgeEnvConfig::from_env();
    if let Some(raw_url) = env_cfg.bridge_url.as_deref() {
        if let Some(p) = parse_port_from_bridge_url(raw_url) {
            return p;
        }
    }
    if let Some(p) = env_cfg.explicit_port {
        return p;
    }
    if let Some(home) = env_config::home_dir() {
        let port_path = std::path::PathBuf::from(home).join(".chiasma/bridge-port");
        if let Ok(content) = std::fs::read_to_string(port_path) {
            if let Ok(p) = content.trim().parse::<u16>() {
                if p > 0 {
                    return p;
                }
            }
        }
    }
    43110
}

fn write_bridge_port(port: u16) {
    if env_config::is_dev_preview() {
        return;
    }
    if let Some(home) = env_config::home_dir() {
        let dir = std::path::PathBuf::from(home).join(".chiasma");
        let _ = std::fs::create_dir_all(&dir);
        let port_path = dir.join("bridge-port");
        if std::fs::write(&port_path, port.to_string()).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &port_path,
                    std::fs::Permissions::from_mode(0o600),
                );
            }
        }
    }
}

fn resolve_bind_host(remote_configured: bool) -> (String, bool) {
    let env_cfg = BridgeEnvConfig::from_env();
    if let Some(trimmed) = env_cfg.bind_host.as_deref() {
        let is_remote = trimmed != "127.0.0.1" && trimmed != "localhost" && trimmed != "::1";
        return (trimmed.to_string(), is_remote);
    }
    if env_cfg.remote_access
        || std::env::args().any(|a| a == "--remote")
        || remote_configured
    {
        return ("0.0.0.0".to_string(), true);
    }
    ("127.0.0.1".to_string(), false)
}

fn bind_bridge_listener(bind_host: &str) -> std::io::Result<(std::net::TcpListener, u16)> {
    use std::net::TcpListener;
    if let Some(explicit_port) = BridgeEnvConfig::from_env().explicit_port {
        let addr = format!("{}:{}", bind_host, explicit_port);
        let listener = TcpListener::bind(&addr)?;
        return Ok((listener, explicit_port));
    }
    let mut last_err = None;
    for port in 43110u16..=43125u16 {
        let addr = format!("{}:{}", bind_host, port);
        match TcpListener::bind(&addr) {
            Ok(listener) => return Ok((listener, port)),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AddrInUse, "no available bridge port in 43110..=43125")
    }))
}

fn try_run_cli_request(args: &[String], state: &DesktopAppState) -> bool {
    let Some(idx) = args.iter().position(|a| a == "--cli-request") else {
        return false;
    };
    let method = args.get(idx + 1).map(|s| s.as_str()).unwrap_or("GET");
    let path = args.get(idx + 2).map(|s| s.as_str()).unwrap_or("/api/workspace/info");
    let body = args.get(idx + 3).map(|s| s.as_str()).unwrap_or("");
    let resp = LocalBridgeServer::route_request(state, method, path, body);
    if method == "POST" && path == "/api/session/run" {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    println!("{}", resp);
    true
}

fn print_startup_toolchains(state: &DesktopAppState) {
    let board = state.get_board();
    println!(
        "Chiasma Core initialized for project '{}' with {} cards and {} MCP tools.",
        board.project_name,
        board.cards.len(),
        state.list_mcp_tools().len()
    );
    println!("Detected Local Agent Toolchains:");
    for tc in state.get_toolchains() {
        println!(
            "  - {:<14} | available: {:<5} | path: {:<32} | version: {}",
            tc.id,
            tc.available,
            tc.binary_path.as_deref().unwrap_or("-"),
            tc.version.as_deref().unwrap_or("-")
        );
    }
}

fn try_launch_native_desktop(repo_dir: &str) -> bool {
    let url = format!("http://127.0.0.1:{}", read_bridge_port());
    let chiasma_bin =
        std::path::Path::new(repo_dir).join("target/debug/Chiasma.app/Contents/MacOS/Chiasma");
    let legacy_bin = std::path::Path::new(repo_dir)
        .join("target/debug/AgentKanban.app/Contents/MacOS/AgentKanbanWindow");
    let win_bin = chiasma_bin
        .exists()
        .then_some(chiasma_bin)
        .or_else(|| legacy_bin.exists().then_some(legacy_bin));
    let Some(bin_path) = win_bin else {
        return false;
    };
    println!(
        "Launching Chiasma Native macOS Desktop Supervisor ({}) -> {}",
        bin_path.display(),
        url
    );
    std::process::Command::new(&bin_path)
        .arg(&url)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn print_build_info() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let source_root = std::path::Path::new(manifest_dir)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| manifest_dir.to_string());
    println!(
        "{{\"manifestDir\":\"{}\",\"sourceRoot\":\"{}\"}}",
        agent_kanban_core::json::escape_json_str(manifest_dir),
        agent_kanban_core::json::escape_json_str(&source_root),
    );
}

fn main() {
    AgentToolchainProbe::allow_host_search();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--build-info") {
        print_build_info();
        return;
    }
    let raw_dir = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| ".".to_string());
    let repo_dir = agent_kanban_desktop_lib::projects::resolve_project_repo_root(&raw_dir);

    if let Some(idx) = args.iter().position(|a| a == "--metrics") {
        let dir = agent_kanban_desktop_lib::projects::resolve_chiasma_home_dir(&repo_dir, &repo_dir).join("metrics");
        match agent_kanban_desktop_lib::metrics_cli::run(args.get(idx + 1..).unwrap_or(&[]), &dir) {
            Ok(text) => print!("{text}"),
            Err(text) => {
                eprintln!("{text}");
                std::process::exit(2);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--mcp-stdio") {
        mcp_stdio::run_mcp_stdio_loop(&repo_dir);
        return;
    }

    let state = Arc::new(DesktopAppState::new(&repo_dir));
    if try_run_cli_request(&args, &state) {
        return;
    }
    print_startup_toolchains(&state);
    if args.iter().any(|a| a == "--probe") {
        return;
    }
    // Local-only timing data; never sent anywhere. `CHIASMA_METRICS=0` turns it off.
    agent_kanban_core::metrics::init(&state.chiasma_home_dir().join("metrics"));
    let server_only = args.iter().any(|a| a == "--server-only" || a == "--headless");
    if !server_only && try_launch_native_desktop(&repo_dir) {
        return;
    }

    let (bind_host, remote_active) = resolve_bind_host(state.configured_remote_access_enabled());
    state.set_remote_access_enabled(remote_active);
    match bind_bridge_listener(&bind_host) {
        Ok((listener, port)) => {
            state.set_bridge_port(port);
            state.publish_bridge_token();
            write_bridge_port(port);
            println!("Starting Chiasma Local Bridge & MCP Server on {}:{}", bind_host, port);
            if let Err(err) = LocalBridgeServer::serve_listener(state, listener) {
                eprintln!("Bridge server exited: {}", err);
            }
        }
        Err(err) => eprintln!("Failed to bind Chiasma Bridge server: {}", err),
    }
}
