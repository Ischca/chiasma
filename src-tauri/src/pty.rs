use agent_kanban_core::lock_or_recover;
use std::collections::HashMap;
use std::os::unix::io::FromRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
const TIOCSWINSZ_REQ: libc_ulong = 0x8008_7467;
#[cfg(target_os = "macos")]
const TIOCSCTTY_REQ: libc_ulong = 0x2000_7461;

#[cfg(not(target_os = "macos"))]
const TIOCSWINSZ_REQ: libc_ulong = 0x5414;
#[cfg(not(target_os = "macos"))]
const TIOCSCTTY_REQ: libc_ulong = 0x540E;

#[expect(non_camel_case_types, reason = "POSIX termios/winsize C ABI 型定義")]
type libc_ulong = std::os::raw::c_ulong;
#[expect(non_camel_case_types, reason = "POSIX termios/winsize C ABI 型定義")]
type libc_int = std::os::raw::c_int;

#[repr(C)]
#[derive(Clone, Copy)]
struct WinSize {
    ws_row: u16,
    ws_col: u16,
    ws_xpixel: u16,
    ws_ypixel: u16,
}

extern "C" {
    fn openpty(
        amaster: *mut libc_int,
        aslave: *mut libc_int,
        name: *mut std::os::raw::c_char,
        termp: *const std::ffi::c_void,
        winp: *const WinSize,
    ) -> libc_int;
    fn ioctl(fd: libc_int, request: libc_ulong, ...) -> libc_int;
    fn setsid() -> libc_int;
    fn dup(oldfd: libc_int) -> libc_int;
    fn close(fd: libc_int) -> libc_int;
    fn read(fd: libc_int, buf: *mut std::ffi::c_void, count: usize) -> isize;
    fn write(fd: libc_int, buf: *const std::ffi::c_void, count: usize) -> isize;
    fn kill(pid: libc_int, sig: libc_int) -> libc_int;
}

const MAX_PTY_BUFFER_BYTES: usize = 1024 * 1024;
const MAX_PERSISTED_SCROLLBACK_BYTES: usize = 128 * 1024;
const EXITED_PTY_TTL: Duration = Duration::from_secs(60);

struct OwnedFd(libc_int);

#[expect(
    unsafe_code,
    reason = "POSIX close(2) で所有権付きファイルディスクリプタを解放するため"
)]
impl Drop for OwnedFd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                close(self.0);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct PtyOutputSnapshot {
    pub pty_id: String,
    pub cwd: String,
    pub pid: u32,
    pub alive: bool,
    pub exit_code: Option<i32>,
    pub lines: Vec<String>,
}

/// Strips ANSI CSI/OSC/escape sequences and resolves `\r` progress overwrites.
pub fn strip_ansi_escapes(input: &str) -> String {
    let mut cleaned = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\\' && cleaned.ends_with('\x1b')) {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        cleaned.push(ch);
    }
    let normalized = cleaned.replace("\r\n", "\n");
    normalized
        .split('\n')
        .map(|line| line.rsplit('\r').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

struct PtySessionInner {
    id: String,
    cwd: String,
    pid: u32,
    master_fd: Option<libc_int>,
    child: Option<Child>,
    alive: bool,
    exit_code: Option<i32>,
    exited_at: Option<Instant>,
    base_offset: usize,
    buffer: Vec<u8>,
    scrollback_path: Option<std::path::PathBuf>,
    last_persisted_at: Option<Instant>,
}

impl PtySessionInner {
    fn persist_scrollback_if_due(&mut self, force: bool) {
        let Some(ref path) = self.scrollback_path else {
            return;
        };
        if !force
            && self
                .last_persisted_at
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        let tail_start = self.buffer.len().saturating_sub(MAX_PERSISTED_SCROLLBACK_BYTES);
        let slice = &self.buffer[tail_start..];
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("log.tmp");
        if std::fs::write(&tmp, slice).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            let _ = std::fs::rename(&tmp, path);
            self.last_persisted_at = Some(Instant::now());
        }
    }

    fn append_output(&mut self, chunk: &[u8]) {
        self.buffer.extend_from_slice(chunk);
        if self.buffer.len() > MAX_PTY_BUFFER_BYTES {
            let drop_bytes = self.buffer.len() - MAX_PTY_BUFFER_BYTES;
            self.buffer.drain(0..drop_bytes);
            self.base_offset += drop_bytes;
        }
    }

    fn snapshot_from(&self, offset: usize) -> PtyPollResult {
        let clamped_offset = offset.max(self.base_offset);
        let rel = clamped_offset.saturating_sub(self.base_offset);
        let raw_slice = if rel < self.buffer.len() {
            &self.buffer[rel..]
        } else {
            &[]
        };

        // Keep any trailing incomplete UTF-8 sequence in buffer until the next poll
        let mut valid_len = raw_slice.len();
        if valid_len > 0 {
            let tail_check = valid_len.min(4);
            let tail_start = valid_len - tail_check;
            if let Err(err) = std::str::from_utf8(&raw_slice[tail_start..]) {
                if err.error_len().is_none() {
                    valid_len = tail_start + err.valid_up_to();
                }
            }
        }

        let output = String::from_utf8_lossy(&raw_slice[..valid_len]).to_string();
        let next_offset = clamped_offset + valid_len;
        PtyPollResult {
            pty_id: self.id.clone(),
            cwd: self.cwd.clone(),
            pid: self.pid,
            alive: self.alive,
            exit_code: self.exit_code,
            output,
            next_offset,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PtyPollResult {
    pub pty_id: String,
    pub cwd: String,
    pub pid: u32,
    pub alive: bool,
    pub exit_code: Option<i32>,
    pub output: String,
    pub next_offset: usize,
}

#[derive(Clone, Default)]
pub struct PtyManager {
    sessions: Arc<Mutex<HashMap<String, Arc<Mutex<PtySessionInner>>>>>,
    seq: Arc<AtomicU64>,
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        if Arc::strong_count(&self.sessions) == 1 {
            let ids: Vec<String> = {
                let map = lock_or_recover(&self.sessions);
                map.keys().cloned().collect()
            };
            for id in ids {
                let _ = self.close_session(&id);
            }
        }
    }
}

#[expect(
    unsafe_code,
    reason = "POSIX PTY (openpty/ioctl/dup/read/write/kill) FFI 呼び出し"
)]
impl PtyManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            seq: Arc::new(AtomicU64::new(1)),
        }
    }

    fn prune_exited_sessions(&self, keep_id: Option<&str>) {
        let mut stale_ids = Vec::new();
        {
            let map = lock_or_recover(&self.sessions);
            for (id, sess) in map.iter() {
                if keep_id == Some(id.as_str()) {
                    continue;
                }
                if let Ok(guard) = sess.try_lock() {
                    if !guard.alive
                        && guard
                            .exited_at
                            .is_some_and(|t| t.elapsed() >= EXITED_PTY_TTL)
                    {
                        stale_ids.push(id.clone());
                    }
                }
            }
        }
        if !stale_ids.is_empty() {
            let mut map = lock_or_recover(&self.sessions);
            for id in stale_ids {
                map.remove(&id);
            }
        }
    }

    pub fn create_session(
        &self,
        cwd: &str,
        cols: u16,
        rows: u16,
        initial_command: Option<&str>,
    ) -> Result<(String, u32), String> {
        self.create_session_with_scrollback(cwd, cols, rows, initial_command, None)
    }

    pub fn create_session_with_scrollback(
        &self,
        cwd: &str,
        cols: u16,
        rows: u16,
        initial_command: Option<&str>,
        scrollback_file: Option<std::path::PathBuf>,
    ) -> Result<(String, u32), String> {
        self.prune_exited_sessions(None);
        let cwd_path = Path::new(cwd);
        if !cwd_path.exists() || !cwd_path.is_dir() {
            return Err(format!("working directory '{}' does not exist", cwd));
        }

        let ws = WinSize {
            ws_row: rows.max(10),
            ws_col: cols.max(20),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };

        let mut master_fd: libc_int = -1;
        let mut slave_fd: libc_int = -1;
        let rc = unsafe {
            openpty(
                &mut master_fd,
                &mut slave_fd,
                std::ptr::null_mut(),
                std::ptr::null(),
                &ws,
            )
        };
        if rc != 0 || master_fd < 0 || slave_fd < 0 {
            return Err("failed to allocate POSIX PTY (openpty)".to_string());
        }

        let read_fd = unsafe { dup(master_fd) };
        let stdin_fd = unsafe { dup(slave_fd) };
        let stdout_fd = unsafe { dup(slave_fd) };
        let stderr_fd = unsafe { dup(slave_fd) };
        unsafe {
            close(slave_fd);
        }
        if read_fd < 0 || stdin_fd < 0 || stdout_fd < 0 || stderr_fd < 0 {
            unsafe {
                if read_fd >= 0 {
                    close(read_fd);
                }
                if stdin_fd >= 0 {
                    close(stdin_fd);
                }
                if stdout_fd >= 0 {
                    close(stdout_fd);
                }
                if stderr_fd >= 0 {
                    close(stderr_fd);
                }
                close(master_fd);
            }
            return Err("failed to duplicate PTY file descriptors".to_string());
        }

        let shell_bin = agent_kanban_core::env_config::read_env_non_empty("SHELL")
            .filter(|s| Path::new(s).exists())
            .unwrap_or_else(|| "/bin/zsh".to_string());

        let mut cmd = Command::new(&shell_bin);
        if let Some(init_cmd) = initial_command.filter(|s| !s.trim().is_empty()) {
            cmd.args(["-c", init_cmd]);
        } else if shell_bin.ends_with("zsh") || shell_bin.ends_with("bash") {
            cmd.arg("-i");
        }
        cmd.current_dir(cwd_path)
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("CHIASMA_PTY", "1");
        agent_kanban_core::worktree::WorktreeManager::apply_isolated_cargo_target_dir_if_unset(
            &mut cmd, cwd_path,
        );

        unsafe {
            cmd.stdin(Stdio::from_raw_fd(stdin_fd))
                .stdout(Stdio::from_raw_fd(stdout_fd))
                .stderr(Stdio::from_raw_fd(stderr_fd));
            let m_fd = master_fd;
            let r_fd = read_fd;
            cmd.pre_exec(move || {
                let _ = setsid();
                let _ = ioctl(0, TIOCSCTTY_REQ, 0 as libc_int);
                let _ = close(m_fd);
                let _ = close(r_fd);
                Ok(())
            });
        }

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                unsafe {
                    close(read_fd);
                    close(master_fd);
                }
                return Err(format!("failed to spawn PTY shell '{}': {}", shell_bin, e));
            }
        };

        let pid = child.id();
        let n = self.seq.fetch_add(1, Ordering::Relaxed);
        let pty_id = format!("pty-{}-{}", pid, n);

        let mut initial_buffer = Vec::with_capacity(8192);
        if let Some(ref sb_path) = scrollback_file {
            if let Ok(mut prev_bytes) = std::fs::read(sb_path) {
                if prev_bytes.len() > MAX_PERSISTED_SCROLLBACK_BYTES {
                    let drop_n = prev_bytes.len() - MAX_PERSISTED_SCROLLBACK_BYTES;
                    prev_bytes.drain(0..drop_n);
                }
                initial_buffer.extend_from_slice(&prev_bytes);
            }
        }

        let inner = Arc::new(Mutex::new(PtySessionInner {
            id: pty_id.clone(),
            cwd: cwd.to_string(),
            pid,
            master_fd: Some(master_fd),
            child: Some(child),
            alive: true,
            exit_code: None,
            exited_at: None,
            base_offset: 0,
            buffer: initial_buffer,
            scrollback_path: scrollback_file,
            last_persisted_at: None,
        }));

        {
            let mut map = lock_or_recover(&self.sessions);
            map.insert(pty_id.clone(), Arc::clone(&inner));
        }

        // Background PTY output reader thread
        let inner_ref = Arc::clone(&inner);
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                let n = unsafe {
                    read(
                        read_fd,
                        buf.as_mut_ptr() as *mut std::ffi::c_void,
                        buf.len(),
                    )
                };
                if n > 0 {
                    let mut guard = lock_or_recover(&inner_ref);
                    guard.append_output(&buf[..n as usize]);
                    guard.persist_scrollback_if_due(false);
                } else {
                    break;
                }
            }
            unsafe {
                close(read_fd);
            }
            let child_opt = {
                let mut guard = lock_or_recover(&inner_ref);
                guard.persist_scrollback_if_due(true);
                guard.child.take()
            };
            let code = if let Some(mut ch) = child_opt {
                ch.wait().ok().and_then(|s| s.code())
            } else {
                None
            };
            let master_to_close = {
                let mut guard = lock_or_recover(&inner_ref);
                guard.alive = false;
                guard.exit_code = code;
                guard.exited_at = Some(Instant::now());
                guard.master_fd.take()
            };
            if let Some(fd) = master_to_close {
                unsafe {
                    close(fd);
                }
            }
        });

        Ok((pty_id, pid))
    }

    pub fn write_input(&self, pty_id: &str, data: &str) -> Result<(), String> {
        let sess_arc = {
            let map = lock_or_recover(&self.sessions);
            map.get(pty_id)
                .cloned()
                .ok_or_else(|| format!("pty '{}' not found", pty_id))?
        };
        let dup_fd = {
            let guard = lock_or_recover(&sess_arc);
            if !guard.alive {
                return Err(format!("pty '{}' is closed", pty_id));
            }
            let fd = guard
                .master_fd
                .ok_or_else(|| format!("pty '{}' is closed", pty_id))?;
            let duped = unsafe { dup(fd) };
            if duped < 0 {
                return Err("failed to duplicate PTY master fd".to_string());
            }
            OwnedFd(duped)
        };
        let bytes = data.as_bytes();
        let mut written = 0usize;
        while written < bytes.len() {
            let n = unsafe {
                write(
                    dup_fd.0,
                    bytes[written..].as_ptr() as *const std::ffi::c_void,
                    bytes.len() - written,
                )
            };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err("failed to write to PTY master".to_string());
            }
            if n == 0 {
                return Err("failed to write to PTY master".to_string());
            }
            written += n as usize;
        }
        Ok(())
    }

    pub fn resize(&self, pty_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let sess_arc = {
            let map = lock_or_recover(&self.sessions);
            map.get(pty_id)
                .cloned()
                .ok_or_else(|| format!("pty '{}' not found", pty_id))?
        };
        let guard = lock_or_recover(&sess_arc);
        let fd = guard
            .master_fd
            .ok_or_else(|| format!("pty '{}' is closed", pty_id))?;
        let ws = WinSize {
            ws_row: rows.max(5),
            ws_col: cols.max(10),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe { ioctl(fd, TIOCSWINSZ_REQ, &ws as *const WinSize) };
        if rc != 0 {
            return Err("ioctl TIOCSWINSZ failed".to_string());
        }
        Ok(())
    }

    pub fn poll(&self, pty_id: &str, offset: usize) -> Option<PtyPollResult> {
        let sess_arc = {
            let map = lock_or_recover(&self.sessions);
            map.get(pty_id).cloned()?
        };
        let guard = lock_or_recover(&sess_arc);
        Some(guard.snapshot_from(offset))
    }

    /// Reads recent ANSI-stripped output lines from matching active/recently-exited PTY sessions.
    pub fn read_recent_output(
        &self,
        pty_id: Option<&str>,
        cwd_filter: Option<&str>,
        max_lines: usize,
    ) -> Vec<PtyOutputSnapshot> {
        let limit = max_lines.clamp(1, 300);
        let req_id = pty_id.map(str::trim).filter(|s| !s.is_empty());
        let req_cwd = cwd_filter.map(str::trim).filter(|s| !s.is_empty());
        let sessions: Vec<Arc<Mutex<PtySessionInner>>> = {
            let map = lock_or_recover(&self.sessions);
            if let Some(id) = req_id {
                map.get(id).cloned().into_iter().collect()
            } else {
                map.values().cloned().collect()
            }
        };
        let mut all_snaps = Vec::new();
        for sess_arc in sessions {
            let guard = lock_or_recover(&sess_arc);
            let tail_start = guard.buffer.len().saturating_sub(64 * 1024);
            let raw = String::from_utf8_lossy(&guard.buffer[tail_start..]);
            let stripped = strip_ansi_escapes(&raw);
            let mut lines: Vec<String> = stripped
                .lines()
                .map(str::trim_end)
                .filter(|l| !l.trim().is_empty())
                .map(str::to_string)
                .collect();
            if lines.len() > limit {
                lines = lines.split_off(lines.len() - limit);
            }
            all_snaps.push(PtyOutputSnapshot {
                pty_id: guard.id.clone(),
                cwd: guard.cwd.clone(),
                pid: guard.pid,
                alive: guard.alive,
                exit_code: guard.exit_code,
                lines,
            });
        }
        if req_id.is_none() {
            if let Some(cwd) = req_cwd {
                let filtered: Vec<PtyOutputSnapshot> = all_snaps
                    .iter()
                    .filter(|s| s.cwd.starts_with(cwd) || cwd.starts_with(&s.cwd))
                    .cloned()
                    .collect();
                if !filtered.is_empty() {
                    return filtered;
                }
            }
        }
        all_snaps
    }

    pub fn close_session(&self, pty_id: &str) -> Result<(), String> {
        let sess_arc = {
            let mut map = lock_or_recover(&self.sessions);
            map.remove(pty_id)
        };
        let Some(sess_arc) = sess_arc else {
            return Ok(());
        };
        let (pid, fd_opt, mut child_opt) = {
            let mut guard = lock_or_recover(&sess_arc);
            guard.alive = false;
            guard.exited_at.get_or_insert_with(Instant::now);
            guard.persist_scrollback_if_due(true);
            (guard.pid, guard.master_fd.take(), guard.child.take())
        };
        if let Some(fd) = fd_opt {
            unsafe {
                close(fd);
            }
        }
        if let Some(ref mut ch) = child_opt {
            if matches!(ch.try_wait(), Ok(None)) {
                unsafe {
                    let _ = kill(-(pid as libc_int), 15); // SIGTERM to session/pgid
                }
                let start = Instant::now();
                let mut exited = false;
                while start.elapsed() < Duration::from_millis(250) {
                    if let Ok(Some(_)) = ch.try_wait() {
                        exited = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                if !exited {
                    unsafe {
                        let _ = kill(-(pid as libc_int), 9);
                    }
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_posix_pty_create_write_poll_resize_and_close() {
        let mgr = PtyManager::new();
        let cwd = std::env::current_dir().unwrap();
        let (pty_id, pid) = mgr
            .create_session(
                &cwd.to_string_lossy(),
                100,
                30,
                Some("printf 'CHIASMA_PTY_READY\\n'; cat"),
            )
            .expect("should allocate POSIX PTY");
        assert!(pid > 0);

        let mut collected = String::new();
        let mut offset = 0usize;
        for _ in 0..80 {
            if let Some(res) = mgr.poll(&pty_id, offset) {
                collected.push_str(&res.output);
                offset = res.next_offset;
                if collected.contains("CHIASMA_PTY_READY") {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(
            collected.contains("CHIASMA_PTY_READY"),
            "expected CHIASMA_PTY_READY, got: {:?}",
            collected
        );

        mgr.resize(&pty_id, 120, 40).expect("resize should succeed");
        mgr.write_input(&pty_id, "hello_pty\n")
            .expect("write should succeed");

        for _ in 0..80 {
            if let Some(res) = mgr.poll(&pty_id, offset) {
                collected.push_str(&res.output);
                offset = res.next_offset;
                if collected.contains("hello_pty") {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(25));
        }

        assert!(
            collected.contains("hello_pty"),
            "expected hello_pty, got: {:?}",
            collected
        );
        mgr.write_input(&pty_id, "\x04").expect("eof write");
        mgr.close_session(&pty_id).expect("close should succeed");
    }

    #[test]
    fn test_pty_scrollback_persists_and_restores() {
        let tmp_dir = std::env::temp_dir().join(format!("chiasma-pty-sb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let sb_file = tmp_dir.join("pane-1.log");
        let mgr = PtyManager::new();
        let cwd = std::env::current_dir().unwrap();
        let (pty_id, _) = mgr
            .create_session_with_scrollback(
                &cwd.to_string_lossy(),
                80,
                24,
                Some("printf 'PERSISTED_SCROLLBACK_OK\\n'"),
                Some(sb_file.clone()),
            )
            .expect("should allocate PTY");
        for _ in 0..80 {
            if sb_file.is_file()
                && std::fs::read_to_string(&sb_file)
                    .unwrap_or_default()
                    .contains("PERSISTED_SCROLLBACK_OK")
            {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        mgr.close_session(&pty_id).unwrap();
        assert!(
            std::fs::read_to_string(&sb_file)
                .unwrap_or_default()
                .contains("PERSISTED_SCROLLBACK_OK")
        );

        let (pty_id2, _) = mgr
            .create_session_with_scrollback(
                &cwd.to_string_lossy(),
                80,
                24,
                Some("true"),
                Some(sb_file.clone()),
            )
            .expect("should restore scrollback");
        let restored = mgr.poll(&pty_id2, 0).expect("poll restored").output;
        assert!(restored.contains("PERSISTED_SCROLLBACK_OK"));
        mgr.close_session(&pty_id2).unwrap();
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_strip_ansi_and_read_recent_output() {
        let raw = "\x1b[31merror[E0308]\x1b[0m: mismatched types\r\nprogress 10%\rprogress 100%\r\n";
        let stripped = strip_ansi_escapes(raw);
        assert_eq!(stripped, "error[E0308]: mismatched types\nprogress 100%\n");

        let mgr = PtyManager::new();
        let cwd = std::env::current_dir().unwrap();
        let cwd_str = cwd.to_string_lossy().to_string();
        let (pty_id, _) = mgr
            .create_session(&cwd_str, 80, 24, Some("printf '\\033[32mLINE_ONE\\033[0m\\nLINE_TWO\\n'"))
            .expect("should create PTY");
        let mut found = false;
        for _ in 0..80 {
            let snaps = mgr.read_recent_output(Some(&pty_id), None, 20);
            if snaps.first().is_some_and(|s| s.lines.iter().any(|l| l.contains("LINE_TWO"))) {
                assert!(snaps[0].lines.iter().any(|l| l == "LINE_ONE"));
                found = true;
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(found, "expected LINE_TWO in PTY snapshot");
        let _ = mgr.close_session(&pty_id);
    }
}
