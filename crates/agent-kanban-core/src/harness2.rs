// Copyright 2026 Ischca and Chiasma Contributors. Licensed under the Apache License, Version 2.0.
//
// Portions of the Propose-Probe-Compose and 8-component recursive agent harnessing
// architecture in this module are adapted from Google Research's Harness² (`google-research/harness2`),
// licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0).

use crate::models::{
    AgentKind, ColumnId, ConvergenceState, DecisionOption, PullRequestStatusItem, PulseDigest,
    TaskCard, WorktreeInfo,
};
use crate::worktree::WorktreeManager;

/// The 8 editable agent-harness components defined by the Harness² architecture.
/// Optimizing these surrounding components improves agent performance on frozen-weight models.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HarnessComponentKind {
    SystemPrompt,
    Guardrails,
    Memory,
    Skills,
    ToolGuidance,
    Scripts,
    Subagents,
    Plugins,
}

impl HarnessComponentKind {
    pub fn as_slug(&self) -> &'static str {
        match self {
            Self::SystemPrompt => "system_prompt",
            Self::Guardrails => "guardrails",
            Self::Memory => "memory",
            Self::Skills => "skills",
            Self::ToolGuidance => "tool_guidance",
            Self::Scripts => "scripts",
            Self::Subagents => "subagents",
            Self::Plugins => "plugins",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "system_prompt" => Some(Self::SystemPrompt),
            "guardrails" => Some(Self::Guardrails),
            "memory" => Some(Self::Memory),
            "skills" => Some(Self::Skills),
            "tool_guidance" => Some(Self::ToolGuidance),
            "scripts" => Some(Self::Scripts),
            "subagents" => Some(Self::Subagents),
            "plugins" => Some(Self::Plugins),
            _ => None,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::SystemPrompt => "System Prompt (役割・基本指針)",
            Self::Guardrails => "Guardrails (禁止事項・安全性ゲート)",
            Self::Memory => "Memory (リポジトリ固有の記憶・規約)",
            Self::Skills => "Skills (定型ワークフロー・解法パターン)",
            Self::ToolGuidance => "Tool Guidance (コマンド・MCPツール指針)",
            Self::Scripts => "Scripts (検証・自動テストスクリプト)",
            Self::Subagents => "Subagents (Worker / Reviewer / Healer分担)",
            Self::Plugins => "Plugins (外部Issue・CI・MCP連携)",
        }
    }

    pub fn all() -> Vec<Self> {
        vec![
            Self::SystemPrompt,
            Self::Guardrails,
            Self::Memory,
            Self::Skills,
            Self::ToolGuidance,
            Self::Scripts,
            Self::Subagents,
            Self::Plugins,
        ]
    }
}

/// A single editable component entry inside the repository's `HarnessProfile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessComponentEntry {
    pub kind: HarnessComponentKind,
    pub content: String,
    pub version: u32,
    pub updated_by: String,
}

/// A lesson learned via Harnessing-Level Recursion (Experience Reflection) from
/// human `DecisionOption` clicks, adversarial reviews, or Self-Healing PR runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessLesson {
    pub id: String,
    pub target_component: HarnessComponentKind,
    pub trigger_source: String, // e.g. "decision_choice", "self_heal_ci", "probe_contrast"
    pub summary: String,
    pub applied_patch: String,
    pub created_at: String,
}

/// Complete 8-component Harness² profile for a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessProfile {
    pub repo_name: String,
    pub components: Vec<HarnessComponentEntry>,
    pub lessons: Vec<HarnessLesson>,
}

impl HarnessProfile {
    pub fn default_for_repo(repo_name: &str) -> Self {
        let components = vec![
            HarnessComponentEntry {
                kind: HarnessComponentKind::SystemPrompt,
                content: "1タスク＝1隔離Git Worktreeで作業し、生ログではなく結論3行＋意思決定選択肢(PulseDigest)を出力する。".to_string(),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
            HarnessComponentEntry {
                kind: HarnessComponentKind::Guardrails,
                content: "mainブランチへの直接push禁止。未承認の破壊的git操作(reset --hard等)禁止。Handoff前に必ずローカル検証を通すこと。".to_string(),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
            HarnessComponentEntry {
                kind: HarnessComponentKind::Memory,
                content: format!("Repository `{}`: Rust workspace + React/TypeScript UI. 状態は `.chiasma/` に永続化。", repo_name),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
            HarnessComponentEntry {
                kind: HarnessComponentKind::Skills,
                content: "Browser Use Skill (`/api/browser/navigate`, `/api/browser/action`: DOM検査・UI操作検証) + Computer Use Skill (`/api/computer/state`, `/api/computer/action`: macOSウィンドウ検査・GUI操作) + コンフリクト解消時は型定義とテストの整合性を優先して統合する。".to_string(),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
            HarnessComponentEntry {
                kind: HarnessComponentKind::ToolGuidance,
                content: "ファイル全体読み込みを避け、git diff --numstat とシンボル検索で最小コンテキストを抽出する(Context Rot防止)。UI変更時は Browser Use / Computer Use スキルで実画面検証を行う。".to_string(),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
            HarnessComponentEntry {
                kind: HarnessComponentKind::Scripts,
                content: "cargo test --workspace && npx tsc --noEmit".to_string(),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
            HarnessComponentEntry {
                kind: HarnessComponentKind::Subagents,
                content: "Worker(実装)=Claude Code, Reviewer(敵対的監査)=OpenAI Codex, Conductor(要約・進行)=Claude Code, Healer(CI/競合修復)=Codex".to_string(),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
            HarnessComponentEntry {
                kind: HarnessComponentKind::Plugins,
                content: "Built-in Local MCP (`kanban_get_task`, `kanban_toggle_subtask`, `kanban_move_card`, `skill_browser_use_navigate`, `skill_browser_use_act`, `skill_computer_use_inspect`, `skill_computer_use_act`) + GitHub PR/CI Probe".to_string(),
                version: 1,
                updated_by: "Harness² Init".to_string(),
            },
        ];

        Self {
            repo_name: repo_name.to_string(),
            components,
            lessons: Vec::new(),
        }
    }

    fn detect_pm(repo_root: &std::path::Path) -> &'static str {
        if repo_root.join("bun.lock").is_file() || repo_root.join("bun.lockb").is_file() {
            "bun"
        } else if repo_root.join("pnpm-lock.yaml").is_file() {
            "pnpm"
        } else if repo_root.join("yarn.lock").is_file() {
            "yarn"
        } else {
            "npm"
        }
    }

    fn run_pkg_script(pm: &str, name: &str) -> String {
        if pm == "yarn" {
            format!("yarn {name}")
        } else {
            format!("{pm} run {name}")
        }
    }

    fn tsc_cmd_for_pm(pm: &str) -> String {
        match pm {
            "bun" => "bunx tsc --noEmit",
            "pnpm" => "pnpm exec tsc --noEmit",
            "yarn" => "yarn tsc --noEmit",
            _ => "npx tsc --noEmit",
        }
        .to_string()
    }

    fn detect_pkg_scripts(
        repo_root: &std::path::Path,
        pm: &str,
        has_tsconfig: bool,
    ) -> (Option<String>, Option<String>) {
        let raw = std::fs::read_to_string(repo_root.join("package.json")).unwrap_or_default();
        let parsed = crate::json::JsonValue::parse(&raw).ok();
        let scripts = parsed
            .as_ref()
            .and_then(|v| v.get("scripts"))
            .and_then(crate::json::JsonValue::as_object);
        let has_script = |name: &str| {
            scripts
                .and_then(|m| m.get(name))
                .and_then(crate::json::JsonValue::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        };

        let fast_js = if has_script("typecheck") {
            Some(Self::run_pkg_script(pm, "typecheck"))
        } else if has_tsconfig {
            Some(Self::tsc_cmd_for_pm(pm))
        } else {
            None
        };

        let mut full_parts = Vec::new();
        if has_script("lint") {
            full_parts.push(Self::run_pkg_script(pm, "lint"));
        }
        if has_script("typecheck") {
            full_parts.push(Self::run_pkg_script(pm, "typecheck"));
        } else if has_tsconfig && !full_parts.is_empty() {
            full_parts.push(Self::tsc_cmd_for_pm(pm));
        }

        let full_js = if !full_parts.is_empty() {
            Some(full_parts.join(" && "))
        } else if has_tsconfig {
            Some(Self::tsc_cmd_for_pm(pm))
        } else {
            let test_cmd = match pm {
                "bun" => "bun test",
                "pnpm" => "pnpm test",
                "yarn" => "yarn test",
                _ => "npm test --if-present",
            };
            Some(test_cmd.to_string())
        };
        (fast_js, full_js)
    }

    /// Detects fast inner-loop checks (`cargo check`, `typecheck`/`tsc --noEmit`, `go vet`) for `scope: "fast"`.
    pub fn detect_fast_script(repo_root: &std::path::Path) -> String {
        let mut cmds = Vec::new();
        if repo_root.join("Cargo.toml").is_file() {
            cmds.push("cargo check --workspace".to_string());
        }
        let has_pkg = repo_root.join("package.json").is_file();
        let has_tsconfig = repo_root.join("tsconfig.json").is_file();
        if has_pkg {
            let pm = Self::detect_pm(repo_root);
            let (fast_js, _) = Self::detect_pkg_scripts(repo_root, pm, has_tsconfig);
            if let Some(js) = fast_js {
                cmds.push(js);
            }
        } else if has_tsconfig {
            cmds.push("npx tsc --noEmit".to_string());
        }
        if repo_root.join("go.mod").is_file() {
            cmds.push("go vet ./...".to_string());
        }
        if cmds.is_empty() {
            "git diff --check".to_string()
        } else {
            cmds.join(" && ")
        }
    }

    /// Auto-detects repository build/test scripts from manifest and lockfiles,
    /// falling back to `"git diff --check"` when no known project manifests exist.
    pub fn auto_profile_repo(repo_root: &std::path::Path, repo_name: &str) -> Self {
        let mut profile = Self::default_for_repo(repo_name);
        let mut cmds: Vec<String> = Vec::new();

        if repo_root.join("Cargo.toml").is_file() {
            cmds.push("cargo test --workspace".to_string());
        }

        let has_pkg = repo_root.join("package.json").is_file();
        let has_tsconfig = repo_root.join("tsconfig.json").is_file();
        if has_pkg {
            let pm = Self::detect_pm(repo_root);
            let (_, full_js) = Self::detect_pkg_scripts(repo_root, pm, has_tsconfig);
            if let Some(js) = full_js {
                cmds.push(js);
            }
        } else if has_tsconfig {
            cmds.push("npx tsc --noEmit".to_string());
        }

        if repo_root.join("pyproject.toml").is_file() {
            cmds.push("pytest".to_string());
        }
        if repo_root.join("go.mod").is_file() {
            cmds.push("go test ./...".to_string());
        }
        if cmds.is_empty() && repo_root.join("Makefile").is_file() {
            cmds.push("make test".to_string());
        }

        let detected_script = if cmds.is_empty() {
            "git diff --check".to_string()
        } else {
            cmds.join(" && ")
        };

        if let Some(comp) = profile
            .components
            .iter_mut()
            .find(|c| c.kind == HarnessComponentKind::Scripts)
        {
            comp.content = detected_script;
        }
        profile
    }

    pub fn get_component(&self, kind: &HarnessComponentKind) -> Option<&HarnessComponentEntry> {
        self.components.iter().find(|c| &c.kind == kind)
    }

    /// Applies an Experience Reflection lesson to the target harness component, incrementing its version
    /// while capping appended reflection rules per component to prevent Context Rot.
    pub fn apply_reflection_lesson(
        &mut self,
        lesson_id: &str,
        target: HarnessComponentKind,
        trigger_source: &str,
        summary: &str,
        patch_rule: &str,
        timestamp: &str,
    ) -> HarnessLesson {
        const MAX_APPENDED_RULES: usize = 12;
        if let Some(entry) = self.components.iter_mut().find(|c| c.kind == target) {
            let trimmed_rule = patch_rule.trim();
            if !trimmed_rule.is_empty() && !entry.content.contains(trimmed_rule) {
                let mut base_lines: Vec<String> = Vec::new();
                let mut rule_lines: Vec<String> = Vec::new();
                for line in entry.content.lines() {
                    if line.trim_start().starts_with('•') {
                        rule_lines.push(line.to_string());
                    } else {
                        base_lines.push(line.to_string());
                    }
                }
                rule_lines.push(format!("• {}", trimmed_rule));
                if rule_lines.len() > MAX_APPENDED_RULES {
                    let drop_cnt = rule_lines.len() - MAX_APPENDED_RULES;
                    rule_lines.drain(0..drop_cnt);
                }
                while base_lines.last().is_some_and(|l| l.trim().is_empty()) {
                    base_lines.pop();
                }
                base_lines.extend(rule_lines);
                entry.content = base_lines.join("\n");
                entry.version += 1;
                entry.updated_by = format!("Reflection ({})", trigger_source);
            }
        }

        let lesson = HarnessLesson {
            id: lesson_id.to_string(),
            target_component: target,
            trigger_source: trigger_source.to_string(),
            summary: summary.to_string(),
            applied_patch: patch_rule.to_string(),
            created_at: timestamp.to_string(),
        };
        self.lessons.insert(0, lesson.clone());
        if self.lessons.len() > 100 {
            self.lessons.truncate(100);
        }
        lesson
    }

    /// Updates a specific harness component's content directly and increments its version.
    pub fn update_component(
        &mut self,
        target: HarnessComponentKind,
        new_content: &str,
        updated_by: &str,
    ) -> Option<HarnessComponentEntry> {
        let entry = self.components.iter_mut().find(|c| c.kind == target)?;
        if entry.content.trim() != new_content.trim() {
            entry.content = new_content.trim().to_string();
            entry.version += 1;
            entry.updated_by = updated_by.to_string();
        }
        Some(entry.clone())
    }

    /// Returns the sum of versions across all 8 components to indicate profile evolution generation.
    pub fn total_version(&self) -> u32 {
        self.components.iter().map(|c| c.version).sum()
    }

    /// Discovers repository-native CLI instruction files (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`, `.claude/CLAUDE.md`, `.agents/rules/*.md`).
    pub fn discover_repo_instruction_files(repo_root: &std::path::Path) -> Vec<String> {
        let mut found = Vec::new();
        for rel in [
            "CLAUDE.md",
            ".claude/CLAUDE.md",
            "AGENTS.md",
            "GEMINI.md",
            ".gemini/GEMINI.md",
        ] {
            if repo_root.join(rel).is_file() {
                found.push(rel.to_string());
            }
        }
        let rules_dir = repo_root.join(".agents/rules");
        if rules_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&rules_dir) {
                let mut rule_files: Vec<String> = entries
                    .flatten()
                    .filter_map(|e| {
                        let path = e.path();
                        let name = e.file_name().to_string_lossy().to_string();
                        if path.is_file() && name.ends_with(".md") {
                            Some(format!(".agents/rules/{}", name))
                        } else {
                            None
                        }
                    })
                    .collect();
                rule_files.sort();
                found.extend(rule_files);
            }
        }
        found
    }

    /// Synthesizes a compact, context-rot-resistant prompt header from the 8 components.
    pub fn build_prompt_augmentation(&self) -> String {
        let mut lines = vec![format!(
            "[Harness² Active Profile for `{}` (gen v{})]",
            self.repo_name,
            self.total_version()
        )];
        for comp in &self.components {
            lines.push(format!(
                "- {} (v{}): {}",
                comp.kind.as_slug(),
                comp.version,
                comp.content.replace('\n', " / ")
            ));
        }
        lines.join("\n")
    }
}

/// Result of running a Harness² Worktree Verification & Experience Reflection check on a session's worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessWorktreeVerificationResult {
    pub session_id: String,
    pub branch: String,
    pub worktree_path: String,
    pub scope: String,
    pub passed: bool,
    pub script_checked: String,
    pub additions: u32,
    pub deletions: u32,
    pub modified_files: Vec<String>,
    pub has_conflicts: bool,
    pub findings: Vec<String>,
    pub diagnostics: Vec<String>,
    pub output_tail: String,
    pub lesson_recorded: HarnessLesson,
}

/// A candidate probe in Task-Level Recursion (`Propose–Probe–Compose`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessProbeCandidate {
    pub candidate_id: String,
    pub label: String,
    pub agent: AgentKind,
    pub mutated_component: HarnessComponentKind,
    pub proposed_mutation: String,
    pub worktree_branch: String,
    pub worktree_path: String,
    pub additions: u32,
    pub deletions: u32,
    pub verification_passed: bool,
    pub behavioral_contrast_note: String,
    pub score: u32,
}

/// Result of running a `Propose–Probe–Compose` cycle across isolated Git Worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposeProbeComposeResult {
    pub run_id: String,
    pub task_title: String,
    pub candidates: Vec<HarnessProbeCandidate>,
    pub winning_candidate_id: String,
    pub composed_summary: String,
    pub composed_lesson: HarnessLesson,
    pub synthesized_digest: PulseDigest,
}

pub struct PreparedPpcCandidate {
    pub candidate_id: String,
    pub label: String,
    pub agent: AgentKind,
    pub mutated_component: HarnessComponentKind,
    pub proposed_mutation: String,
    pub worktree_branch: String,
    pub worktree_path: String,
    pub prompt: String,
}

pub struct PreparedPpcRun {
    pub run_id: String,
    pub task_title: String,
    pub candidates: Vec<PreparedPpcCandidate>,
}

pub struct Harness2Engine;

impl Harness2Engine {
    fn tail_utf8_bytes(s: &str, max_bytes: usize) -> String {
        crate::tail_utf8_bytes(s, max_bytes).to_string()
    }

    fn combine_output_tail(stdout_str: &str, stderr_str: &str, max_bytes: usize) -> String {
        match (stdout_str.is_empty(), stderr_str.is_empty()) {
            (true, true) => String::new(),
            (false, true) => Self::tail_utf8_bytes(stdout_str, max_bytes),
            (true, false) => Self::tail_utf8_bytes(stderr_str, max_bytes),
            (false, false) => {
                if stdout_str.len() + 1 + stderr_str.len() <= max_bytes {
                    return format!("{stdout_str}\n{stderr_str}");
                }
                let budget = max_bytes.saturating_sub(1);
                let stderr_cap = (budget * 2 / 5).max(1);
                let stderr_budget = stderr_str.len().min(stderr_cap);
                let stdout_budget = budget.saturating_sub(stderr_budget);
                let stdout_tail = crate::tail_utf8_bytes(stdout_str, stdout_budget);
                let remaining = budget.saturating_sub(stdout_tail.len());
                let stderr_tail = crate::tail_utf8_bytes(stderr_str, remaining);
                format!("{stdout_tail}\n{stderr_tail}")
            }
        }
    }

    #[cfg(test)]
    fn run_shell_with_timeout(
        cwd: &str,
        script: &str,
        timeout: std::time::Duration,
    ) -> Result<(bool, i32, String), String> {
        let (ok, code, stderr_snip, _tail) =
            Self::run_shell_with_timeout_with_tail(cwd, script, timeout)?;
        Ok((ok, code, stderr_snip))
    }

    pub fn run_shell_with_timeout_with_tail(
        cwd: &str,
        script: &str,
        timeout: std::time::Duration,
    ) -> Result<(bool, i32, String, String), String> {
        const PIPE_CAPTURE_CAP: usize = 2 * 1024 * 1024;
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(script)
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        crate::worktree::WorktreeManager::apply_isolated_cargo_target_dir(
            &mut cmd,
            std::path::Path::new(cwd),
        );
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|e| format!("スクリプト起動失敗: {}", e))?;
        let pid = child.id();
        let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                let _ = stdout_tx.send(crate::read_pipe_capped(out, PIPE_CAPTURE_CAP));
            });
        } else {
            drop(stdout_tx);
        }
        let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || {
                let _ = stderr_tx.send(crate::read_pipe_capped(err, PIPE_CAPTURE_CAP));
            });
        } else {
            drop(stderr_tx);
        }

        let start = std::time::Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        crate::terminate_pid_tree(pid);
                        let _ = child.kill();
                        crate::force_kill_pid_tree(pid);
                        let _ = child.wait();
                        break Err(format!(
                            "検証コマンドが {} 秒でタイムアウトしました",
                            timeout.as_secs()
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    crate::terminate_pid_tree(pid);
                    let _ = child.kill();
                    crate::force_kill_pid_tree(pid);
                    let _ = child.wait();
                    break Err(format!("待機エラー: {}", e));
                }
            }
        };
        let drain_wait = std::time::Duration::from_millis(250);
        let stdout = stdout_rx.recv_timeout(drain_wait).unwrap_or_default();
        let stderr = stderr_rx.recv_timeout(drain_wait).unwrap_or_default();
        let stdout_str = String::from_utf8_lossy(&stdout);
        let stderr_str = String::from_utf8_lossy(&stderr);
        let status = match status {
            Ok(status) => status,
            Err(err_msg) => {
                let partial = Self::combine_output_tail(stdout_str.trim(), stderr_str.trim(), 2000);
                return Err(if partial.is_empty() {
                    err_msg
                } else {
                    format!("{err_msg}\n{partial}")
                });
            }
        };
        let code = status.code().unwrap_or(1);
        let stderr_snip: String = stderr_str
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .take(120)
            .collect();
        let output_tail = Self::combine_output_tail(&stdout_str, &stderr_str, 4000);
        Ok((status.success(), code, stderr_snip, output_tail))
    }

    /// Extracts high-signal compiler/test/lint diagnostic lines from raw command output.
    pub fn extract_structured_diagnostics(raw_output: &str, max_items: usize) -> Vec<String> {
        const MARKERS: &[&str] = &[
            "error[",
            "error:",
            "--> ",
            "error TS",
            "[FAIL]",
            "FAIL ",
            "panicked at",
            "AssertionError",
            "SyntaxError",
            "TypeError",
            ": error ",
        ];
        let mut out = Vec::new();
        for raw_line in raw_output.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if MARKERS.iter().any(|m| trimmed.contains(m)) {
                let capped = crate::truncate_utf8_bytes(trimmed, 220).to_string();
                if !out.contains(&capped) {
                    out.push(capped);
                    if out.len() >= max_items {
                        break;
                    }
                }
            }
        }
        out
    }

    /// Runs the active Harness² `Scripts` and `Guardrails` checks against a live Git Worktree,
    /// recording an Experience Reflection lesson into the repository's `HarnessProfile`.
    pub fn verify_worktree_with_harness(
        profile: &mut HarnessProfile,
        session_id: &str,
        title: &str,
        branch: &str,
        worktree_path: &str,
        worktree_mgr: &WorktreeManager,
        timestamp: &str,
    ) -> HarnessWorktreeVerificationResult {
        Self::verify_worktree_with_scope(
            profile,
            session_id,
            title,
            branch,
            worktree_path,
            "full",
            worktree_mgr,
            timestamp,
        )
    }

    /// Runs either `"fast"` (compile/typecheck) or `"full"` (Harness² Scripts + Guardrails) verification.
    #[expect(
        clippy::too_many_arguments,
        reason = "既存 verify_worktree_with_harness シグネチャ互換のため"
    )]
    pub fn verify_worktree_with_scope(
        profile: &mut HarnessProfile,
        session_id: &str,
        title: &str,
        branch: &str,
        worktree_path: &str,
        scope: &str,
        worktree_mgr: &WorktreeManager,
        timestamp: &str,
    ) -> HarnessWorktreeVerificationResult {
        let normalized_scope = if scope.trim().eq_ignore_ascii_case("fast") {
            "fast"
        } else {
            "full"
        };
        let inspected = if !worktree_path.is_empty() {
            let req_canon = std::fs::canonicalize(worktree_path).ok();
            worktree_mgr
                .inspect_worktree_by_branch_or_path(worktree_path)
                .filter(|w| {
                    w.path == worktree_path
                        || req_canon
                            .as_ref()
                            .and_then(|rc| {
                                std::fs::canonicalize(&w.path).ok().map(|wc| wc == *rc)
                            })
                            .unwrap_or(false)
                })
        } else {
            worktree_mgr.inspect_worktree_by_branch_or_path(branch)
        };
        let resolved_path = inspected
            .as_ref()
            .map(|w| w.path.clone())
            .unwrap_or_else(|| worktree_path.to_string());
        let resolved_branch = inspected
            .as_ref()
            .map(|w| w.branch.clone())
            .unwrap_or_else(|| branch.to_string());
        let additions = inspected.as_ref().map(|w| w.additions).unwrap_or(0);
        let deletions = inspected.as_ref().map(|w| w.deletions).unwrap_or(0);
        let modified_files = inspected
            .as_ref()
            .map(|w| w.modified_files.clone())
            .unwrap_or_default();

        let script_checked = if normalized_scope == "fast" {
            HarnessProfile::detect_fast_script(std::path::Path::new(&resolved_path))
        } else {
            profile
                .get_component(&HarnessComponentKind::Scripts)
                .map(|c| c.content.clone())
                .unwrap_or_else(|| "git diff --check".to_string())
        };
        let executable_lines: Vec<&str> = script_checked
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('•'))
            .collect();
        let primary_script = if executable_lines.is_empty() {
            "git diff --check".to_string()
        } else {
            executable_lines.join("\n")
        };

        let wt_exists = !resolved_path.is_empty()
            && std::path::Path::new(&resolved_path).is_dir()
            && std::path::Path::new(&resolved_path).join(".git").exists();
        let has_conflicts = if wt_exists {
            worktree_mgr.has_unmerged_conflicts(&resolved_path)
        } else {
            false
        };

        let timeout_secs = if normalized_scope == "fast" { 60 } else { 240 };
        let (diff_check_ok, script_exec_ok, script_exec_note, output_tail) = if !wt_exists {
            (
                false,
                false,
                format!("Worktree ディレクトリ `{}` が存在しません", resolved_path),
                String::new(),
            )
        } else {
            let dc_ok = std::process::Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .current_dir(&resolved_path)
                .args(["diff", "--check"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);

            let (s_ok, s_note, tail) = match Self::run_shell_with_timeout_with_tail(
                &resolved_path,
                &primary_script,
                std::time::Duration::from_secs(timeout_secs),
            ) {
                Ok((ok, code, stderr_snip, tail)) => {
                    let note = if ok {
                        format!("コマンド `{}` 終了コード 0 (PASS)", primary_script)
                    } else {
                        format!(
                            "コマンド `{}` 失敗 (exit={}): {}",
                            primary_script, code, stderr_snip
                        )
                    };
                    (ok, note, tail)
                }
                Err(err_msg) => (false, err_msg.clone(), Self::tail_utf8_bytes(&err_msg, 4000)),
            };
            (dc_ok, s_ok, s_note, tail)
        };

        let passed = wt_exists && !has_conflicts && diff_check_ok && script_exec_ok;
        let diagnostics = if passed {
            Vec::new()
        } else {
            Self::extract_structured_diagnostics(&output_tail, 15)
        };

        let mut findings = vec![
            format!(
                "Harness² Scripts [{}] (`{}`) 検証: {}",
                normalized_scope,
                primary_script,
                if passed { "PASS" } else { "要確認" }
            ),
            script_exec_note,
            format!(
                "Worktree `{}` 実測差分: +{} -{} ({} files)",
                resolved_branch,
                additions,
                deletions,
                modified_files.len()
            ),
        ];

        let lesson = if passed {
            findings.push(
                "Guardrails 違反・未解決コンフリクトマーカーなし（実ワークツリー検証通過）".to_string(),
            );
            HarnessLesson {
                id: format!("lesson-verify-{}", session_id),
                target_component: HarnessComponentKind::Skills,
                trigger_source: "worktree_harness_verify".to_string(),
                summary: format!("「{}」のWorktree検証を通過 (+{} -{})", title, additions, deletions),
                applied_patch: String::new(),
                created_at: timestamp.to_string(),
            }
        } else {
            findings.push(
                "未解決のコンフリクトまたは検証スクリプト失敗を検出".to_string(),
            );
            HarnessLesson {
                id: format!("lesson-verify-{}", session_id),
                target_component: HarnessComponentKind::Guardrails,
                trigger_source: "worktree_harness_verify_warn".to_string(),
                summary: format!("「{}」のWorktree検証で競合・スクリプト警告を検出", title),
                applied_patch: String::new(),
                created_at: timestamp.to_string(),
            }
        };

        HarnessWorktreeVerificationResult {
            session_id: session_id.to_string(),
            branch: resolved_branch,
            worktree_path: resolved_path,
            scope: normalized_scope.to_string(),
            passed,
            script_checked,
            additions,
            deletions,
            modified_files,
            has_conflicts,
            findings,
            diagnostics,
            output_tail,
            lesson_recorded: lesson,
        }
    }

    /// Fallible variant of `prepare_ppc_candidates` that propagates `ensure_worktree` failures.
    pub fn try_prepare_ppc_candidates(
        profile: &HarnessProfile,
        task_id: &str,
        task_title: &str,
        base_branch: &str,
        worktree_mgr: &WorktreeManager,
    ) -> Result<PreparedPpcRun, String> {
        Self::prepare_ppc_candidates_inner(profile, task_id, task_title, base_branch, worktree_mgr, true)
    }

    /// Prepares two isolated Git Worktrees and contrastive prompts for real parallel Propose-Probe-Compose execution.
    pub fn prepare_ppc_candidates(
        profile: &HarnessProfile,
        task_id: &str,
        task_title: &str,
        base_branch: &str,
        worktree_mgr: &WorktreeManager,
    ) -> PreparedPpcRun {
        Self::prepare_ppc_candidates_inner(profile, task_id, task_title, base_branch, worktree_mgr, false)
            .unwrap_or_else(|err| PreparedPpcRun {
                run_id: format!("ppc-{}", task_id),
                task_title: format!("{} (worktree error: {})", task_title, err),
                candidates: Vec::new(),
            })
    }

    fn prepare_ppc_candidates_inner(
        profile: &HarnessProfile,
        task_id: &str,
        task_title: &str,
        base_branch: &str,
        worktree_mgr: &WorktreeManager,
        strict: bool,
    ) -> Result<PreparedPpcRun, String> {
        let mutation_a = "新規ファイル追加を抑制し、既存の型定義・ヘルパー関数内で最小変更で完結させる。";
        let mutation_b = "実装前に異常系・境界値テストケースを追加し、パニックやnull参照を静的排除する。";

        let spec_a = worktree_mgr.compute_worktree_spec(
            &format!("{}-probe-a", task_id),
            &format!("{}-minimal-diff", task_title),
            base_branch,
        );
        let spec_b = worktree_mgr.compute_worktree_spec(
            &format!("{}-probe-b", task_id),
            &format!("{}-defensive-guard", task_title),
            base_branch,
        );

        let resolve_wt = |mut spec: WorktreeInfo| -> Result<WorktreeInfo, String> {
            match worktree_mgr.ensure_worktree(&spec) {
                Ok(live) => Ok(live),
                Err(err) => {
                    if strict || worktree_mgr.repo_root().exists() {
                        if strict {
                            return Err(err.to_string());
                        }
                        spec.path.clear();
                        Ok(spec)
                    } else {
                        Ok(spec)
                    }
                }
            }
        };

        let wt_a = resolve_wt(spec_a)?;
        let wt_b = match resolve_wt(spec_b) {
            Ok(wt) => wt,
            Err(err) => {
                if !wt_a.path.is_empty() {
                    let _ = worktree_mgr.remove_worktree(&wt_a.path, true);
                }
                return Err(err);
            }
        };

        let prompt_a = format!(
            "[Harness² Probe A · Minimal Diff]\nタスク: {}\n指針 (tool_guidance): {}\n\n{}",
            task_title,
            mutation_a,
            profile.build_prompt_augmentation()
        );
        let prompt_b = format!(
            "[Harness² Probe B · Defensive Guard]\nタスク: {}\n指針 (guardrails): {}\n\n{}",
            task_title,
            mutation_b,
            profile.build_prompt_augmentation()
        );

        if !wt_a.path.is_empty() {
            let _ = worktree_mgr.write_worktree_task_context(&wt_a.path, &prompt_a);
        }
        if !wt_b.path.is_empty() {
            let _ = worktree_mgr.write_worktree_task_context(&wt_b.path, &prompt_b);
        }

        Ok(PreparedPpcRun {
            run_id: format!("ppc-{}", task_id),
            task_title: task_title.to_string(),
            candidates: vec![
                PreparedPpcCandidate {
                    candidate_id: "probe-a".to_string(),
                    label: "Probe A: 最小差分ハーネス (Claude Code)".to_string(),
                    agent: AgentKind::ClaudeCode,
                    mutated_component: HarnessComponentKind::ToolGuidance,
                    proposed_mutation: mutation_a.to_string(),
                    worktree_branch: wt_a.branch,
                    worktree_path: wt_a.path,
                    prompt: prompt_a,
                },
                PreparedPpcCandidate {
                    candidate_id: "probe-b".to_string(),
                    label: "Probe B: 境界値ガードレール先行ハーネス (OpenAI Codex)".to_string(),
                    agent: AgentKind::Codex,
                    mutated_component: HarnessComponentKind::Guardrails,
                    proposed_mutation: mutation_b.to_string(),
                    worktree_branch: wt_b.branch,
                    worktree_path: wt_b.path,
                    prompt: prompt_b,
                },
            ],
        })
    }

    /// Evaluates finished PPC candidate worktrees using real verification results and diff churn,
    /// records a Reflection lesson, and removes the losing worktree if requested.
    pub fn evaluate_ppc_candidates(
        profile: &mut HarnessProfile,
        run_id: &str,
        task_title: &str,
        candidates_input: &[(String, String, AgentKind, HarnessComponentKind, String, String, String)],
        worktree_mgr: &WorktreeManager,
        cleanup_loser: bool,
        timestamp: &str,
    ) -> ProposeProbeComposeResult {
        let mut evaluated: Vec<HarnessProbeCandidate> = Vec::with_capacity(candidates_input.len());

        for (cid, label, agent, comp, mutation, branch, path) in candidates_input {
            let mut scratch_profile = profile.clone();
            let verification = Self::verify_worktree_with_harness(
                &mut scratch_profile,
                &format!("{}-{}", run_id, cid),
                task_title,
                branch,
                path,
                worktree_mgr,
                timestamp,
            );
            let churn = verification.additions + verification.deletions;
            let score = if !verification.passed {
                35
            } else if churn == 0 {
                60
            } else if churn <= 120 {
                95
            } else {
                88
            };
            evaluated.push(HarnessProbeCandidate {
                candidate_id: cid.clone(),
                label: label.clone(),
                agent: agent.clone(),
                mutated_component: comp.clone(),
                proposed_mutation: mutation.clone(),
                worktree_branch: verification.branch,
                worktree_path: verification.worktree_path,
                additions: verification.additions,
                deletions: verification.deletions,
                verification_passed: verification.passed,
                behavioral_contrast_note: format!(
                    "実測検証={} · +{} -{} ({} files)",
                    if verification.passed { "PASS" } else { "FAIL" },
                    verification.additions,
                    verification.deletions,
                    verification.modified_files.len()
                ),
                score,
            });
        }

        let mut winner_idx = 0usize;
        for (idx, c) in evaluated.iter().enumerate().skip(1) {
            let best = &evaluated[winner_idx];
            if (c.verification_passed as u32, c.score) > (best.verification_passed as u32, best.score)
            {
                winner_idx = idx;
            }
        }
        let winning_id = evaluated
            .get(winner_idx)
            .map(|c| c.candidate_id.clone())
            .unwrap_or_else(|| "probe-a".to_string());
        let winner_branch = evaluated
            .get(winner_idx)
            .map(|c| c.worktree_branch.clone())
            .unwrap_or_default();
        let winner_add = evaluated.get(winner_idx).map(|c| c.additions).unwrap_or(0);
        let winner_del = evaluated.get(winner_idx).map(|c| c.deletions).unwrap_or(0);

        let mut cleanup_warnings = Vec::new();
        if cleanup_loser {
            for (idx, c) in evaluated.iter().enumerate() {
                if idx != winner_idx && !c.worktree_path.is_empty() {
                    if let Err(err) = worktree_mgr.remove_worktree(&c.worktree_path, true) {
                        cleanup_warnings.push(format!("{}: {}", c.candidate_id, err));
                    }
                }
            }
        }

        let composed_rule = format!(
            "「{}」の比較検証により {} (`{}`: +{} -{}) の方針を採用",
            task_title, winning_id, winner_branch, winner_add, winner_del
        );
        let composed_lesson = profile.apply_reflection_lesson(
            &format!("lesson-{}", run_id),
            HarnessComponentKind::Skills,
            "propose_probe_compose",
            &format!("Task `{}` の実測Probe対比から合成", task_title),
            &composed_rule,
            timestamp,
        );

        let mut summary = format!(
            "Harness² Propose–Probe–Compose 実測評価完了: `{}` (`{}` +{} -{}) を採択しました。",
            winning_id, winner_branch, winner_add, winner_del
        );
        if !cleanup_warnings.is_empty() {
            summary.push_str(&format!(" (Worktree cleanup warning: {})", cleanup_warnings.join("; ")));
        }

        let digest = PulseDigest {
            conclusion_lines: vec![
                summary.clone(),
                format!("採択ブランチ `{}` のテスト検証完了", winner_branch),
                "Skills コンポーネントへ学習結果を反映済み".to_string(),
            ],
            blocker_reason: None,
            decision_options: vec![],
        };

        ProposeProbeComposeResult {
            run_id: run_id.to_string(),
            task_title: task_title.to_string(),
            candidates: evaluated,
            winning_candidate_id: winning_id,
            composed_summary: summary,
            composed_lesson,
            synthesized_digest: digest,
        }
    }

    /// Executes Task-Level Recursion (`Propose -> Probe -> Compose`) using isolated Git Worktrees
    /// for behavioral contrast with real worktree inspection and verification.
    pub fn run_propose_probe_compose(
        profile: &mut HarnessProfile,
        task_id: &str,
        task_title: &str,
        base_branch: &str,
        worktree_mgr: &WorktreeManager,
        timestamp: &str,
    ) -> ProposeProbeComposeResult {
        let prepared = Self::prepare_ppc_candidates(profile, task_id, task_title, base_branch, worktree_mgr);
        let inputs: Vec<_> = prepared
            .candidates
            .iter()
            .map(|c| {
                (
                    c.candidate_id.clone(),
                    c.label.clone(),
                    c.agent.clone(),
                    c.mutated_component.clone(),
                    c.proposed_mutation.clone(),
                    c.worktree_branch.clone(),
                    c.worktree_path.clone(),
                )
            })
            .collect();
        Self::evaluate_ppc_candidates(
            profile,
            &prepared.run_id,
            task_title,
            &inputs,
            worktree_mgr,
            false,
            timestamp,
        )
    }
}

// ============================================================================
// PILLAR 2: Self-Healing PR & Merge Conflict Loop (`SelfHealingPrEngine`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealingTriggerReason {
    CiFailed { failing_step: String },
    MergeConflict { conflicting_branch: String },
    Both { details: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfHealingJob {
    pub job_id: String,
    pub target_id: String,
    pub title: String,
    pub branch: String,
    pub worktree_path: String,
    pub healer_agent: AgentKind,
    pub reason: HealingTriggerReason,
    pub attempt: u32,
    pub max_attempts: u32,
    pub verification_command: String,
    pub fixed_summary: String,
    pub updated_digest: PulseDigest,
    pub lesson_recorded: HarnessLesson,
}

pub struct SelfHealingPrEngine;

impl SelfHealingPrEngine {
    /// The other provider, so a heal does not repeat the original worker's blind spots.
    pub fn complementary_healer(original_worker: &AgentKind) -> AgentKind {
        match original_worker {
            AgentKind::ClaudeCode => AgentKind::Codex,
            AgentKind::Codex => AgentKind::ClaudeCode,
            AgentKind::Antigravity | AgentKind::Custom(_) => AgentKind::ClaudeCode,
        }
    }

    /// Inspects a PR or Worktree item and prepares a cross-agent Self-Healing loop
    /// that diagnoses real unmerged conflicts / diff check errors in the isolated worktree,
    /// updates the Guardrails/Scripts harness, and returns a 1-click approval digest.
    pub fn heal_pr_or_worktree(
        profile: &mut HarnessProfile,
        target_id: &str,
        title: &str,
        branch: &str,
        healer_agent: &AgentKind,
        has_conflict: bool,
        ci_failed: bool,
        worktree_mgr: &WorktreeManager,
        timestamp: &str,
    ) -> SelfHealingJob {
        let healer_agent = healer_agent.clone();

        let existing_wt = worktree_mgr.inspect_worktree_by_branch_or_path(branch);
        let (_, _, detected_default_branch) = worktree_mgr.detect_git_metadata();
        let mut wt_error: Option<String> = None;
        let mut live_wt = match existing_wt {
            Some(wt) => wt,
            None => {
                let mut spec =
                    worktree_mgr.compute_worktree_spec(target_id, title, &detected_default_branch);
                if !branch.trim().is_empty() && branch != "HEAD" {
                    spec.branch = branch.trim().to_string();
                }
                match worktree_mgr.ensure_worktree(&spec) {
                    Ok(live) => live,
                    Err(err) => {
                        if worktree_mgr.repo_root().exists() {
                            wt_error = Some(err.to_string());
                            spec.path.clear();
                        }
                        spec
                    }
                }
            }
        };
        if !live_wt.path.is_empty() {
            if let Err(err) = worktree_mgr.inspect_live_worktree(&mut live_wt) {
                if wt_error.is_none() && worktree_mgr.repo_root().exists() {
                    wt_error = Some(err.to_string());
                }
            }
        }
        let detected_conflict = has_conflict || (!live_wt.path.is_empty() && worktree_mgr.has_unmerged_conflicts(&live_wt.path));

        let verification_command = profile
            .get_component(&HarnessComponentKind::Scripts)
            .and_then(|c| c.content.lines().next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "git diff --check".to_string());

        let reason = match (detected_conflict, ci_failed) {
            (true, true) => HealingTriggerReason::Both {
                details: "ベースブランチとの競合およびCIチェック失敗".to_string(),
            },
            (true, false) => HealingTriggerReason::MergeConflict {
                conflicting_branch: branch.to_string(),
            },
            _ => HealingTriggerReason::CiFailed {
                failing_step: verification_command.clone(),
            },
        };

        let modified_desc = if live_wt.modified_files.is_empty() {
            "変更ファイル0件".to_string()
        } else {
            format!(
                "{}件の変更ファイル (+{} -{})",
                live_wt.modified_files.len(),
                live_wt.additions,
                live_wt.deletions
            )
        };

        let (mut fixed_summary, patch_rule, conclusion_1, conclusion_2) = if detected_conflict {
            (
                format!(
                    "{} を Healer として Worktree (`{}`: {}) に起動し、マージコンフリクト解消と `{}` 検証を実行します。",
                    healer_agent.display_name(),
                    live_wt.branch,
                    modified_desc,
                    verification_command
                ),
                format!("ブランチ `{}` 系の競合時は共通インターフェースを維持してマージ後に型チェックを実行する", branch),
                format!(
                    "Self-Heal起動: {} がブランチ `{}` ({}) の競合解消を担当",
                    healer_agent.display_name(),
                    live_wt.branch,
                    modified_desc
                ),
                format!("検証ゲート `{}` 通過後にリモートPRへ反映可能", verification_command),
            )
        } else {
            (
                format!(
                    "{} を Healer として Worktree (`{}`: {}) に起動し、`{}` に基づくCI失敗修復を実行します。",
                    healer_agent.display_name(),
                    live_wt.branch,
                    modified_desc,
                    verification_command
                ),
                format!("PR `{}` で検出されたCIエラーパターンを事前Guardrails検証に追加", title),
                format!(
                    "Self-Heal起動: {} が `{}` ({}) のCI修復パッチを生成・検証",
                    healer_agent.display_name(),
                    live_wt.branch,
                    modified_desc
                ),
                format!("検証コマンド: `{}`", verification_command),
            )
        };
        if let Some(err) = wt_error {
            fixed_summary = format!("Worktree 準備エラー ({}): {}", live_wt.branch, err);
        }

        let lesson = profile.apply_reflection_lesson(
            &format!("lesson-heal-{}", target_id),
            HarnessComponentKind::Guardrails,
            "self_healing_pr",
            &format!("Self-Healing PR (`{}`) からの再発防止ルール", title),
            &patch_rule,
            timestamp,
        );

        let updated_digest = PulseDigest {
            conclusion_lines: vec![
                conclusion_1,
                conclusion_2,
                "Harness² の Guardrails に同種エラーの再発防止ルールを自動追記済み".to_string(),
            ],
            blocker_reason: Some("自動修復パッチのリモートPR反映（Push）承認待ち".to_string()),
            decision_options: vec![
                DecisionOption {
                    id: "opt-push-healed-pr".to_string(),
                    label: "修復Diffを承認してPRを更新 (Ready)".to_string(),
                    action_prompt: "Push self-healed commit and mark PR ready".to_string(),
                    recommended: true,
                },
                DecisionOption {
                    id: "opt-inspect-healed-diff".to_string(),
                    label: "修復パッチのUnified Diffを確認".to_string(),
                    action_prompt: "Inspect unified diff of self-healing patch".to_string(),
                    recommended: false,
                },
            ],
        };

        SelfHealingJob {
            job_id: format!("heal-{}", target_id),
            target_id: target_id.to_string(),
            title: title.to_string(),
            branch: branch.to_string(),
            worktree_path: live_wt.path,
            healer_agent,
            reason,
            attempt: 1,
            max_attempts: 2,
            verification_command,
            fixed_summary,
            updated_digest,
            lesson_recorded: lesson,
        }
    }

    /// Scans a list of live `PullRequestStatusItem`s and returns IDs that require Self-Healing.
    pub fn detect_unhealthy_prs(prs: &[PullRequestStatusItem]) -> Vec<&PullRequestStatusItem> {
        prs.iter()
            .filter(|pr| pr.has_conflict || pr.ci_state == "failure")
            .collect()
    }
}

// ============================================================================
// PILLAR 3: Arc-Style Smart Session Compression (`SemanticSessionArchiver`)
// ============================================================================

/// Result of evaluating whether a session should stay active or be compressed.
/// Unlike rigid 24h timers, this uses structural Git/PR convergence + AI semantic judgment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveEligibility {
    /// Must NEVER be auto-compressed (e.g., awaiting human decision, active unmerged WIP).
    KeepAlivePinned { reason: String },
    /// Safe to compress into an instant-searchable, 1-click hydratable capsule.
    ReadyToCompress { reason: String, confidence_pct: u8 },
}

/// Lightweight, instant-searchable capsule representing a compressed session.
/// Heavy OS resources (PTY processes, gigabyte worktree build dirs) are freed,
/// while the semantic digest, chosen decisions, branch/commit metadata, and resume ID remain intact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedSessionCapsule {
    pub session_id: String,
    pub title: String,
    pub epic_id: Option<String>,
    pub epic_name: Option<String>,
    pub agent: AgentKind,
    pub worktree_branch: String,
    pub worktree_path: String,
    pub additions: u32,
    pub deletions: u32,
    pub compression_reason: String,
    pub conclusion_lines: Vec<String>,
    pub preserved_log_excerpt: Vec<String>,
    pub external_session_id: Option<String>,
    pub compressed_at: String,
}

impl CompressedSessionCapsule {
    /// Checks if this capsule matches a full-text search query (title, branch, conclusions, logs, epic).
    pub fn matches_query(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        if self.title.to_lowercase().contains(&q)
            || self.worktree_branch.to_lowercase().contains(&q)
            || self.compression_reason.to_lowercase().contains(&q)
        {
            return true;
        }
        if let Some(ref ep) = self.epic_name {
            if ep.to_lowercase().contains(&q) {
                return true;
            }
        }
        if self
            .conclusion_lines
            .iter()
            .any(|l| l.to_lowercase().contains(&q))
        {
            return true;
        }
        self.preserved_log_excerpt
            .iter()
            .any(|l| l.to_lowercase().contains(&q))
    }
}

pub struct SemanticSessionArchiver;

impl SemanticSessionArchiver {
    /// Evaluates a `TaskCard` using non-destructive semantic + structural rules:
    /// - Never auto-compresses cards awaiting human decision (`NeedsHumanDecision`) or actively running.
    /// - Recommends compression when merged into the Epic/main branch, in `Done` column,
    ///   or when a spike/conflict sub-session's outcome has been superseded.
    pub fn evaluate_card(card: &TaskCard) -> ArchiveEligibility {
        if card.convergence_state == ConvergenceState::NeedsHumanDecision {
            return ArchiveEligibility::KeepAlivePinned {
                reason: "人間の意思決定（選択肢ボタン承認）待ちのためピン留め保護".to_string(),
            };
        }

        if card.convergence_state == ConvergenceState::ConflictDetected {
            return ArchiveEligibility::KeepAlivePinned {
                reason: "未解消のマージコンフリクトがあるためアクティブ維持".to_string(),
            };
        }

        if card.column == ColumnId::Done
            || card.convergence_state == ConvergenceState::MergedIntoEpic
        {
            return ArchiveEligibility::ReadyToCompress {
                reason: "親ブランチへの統合・完了が確認されたため、Worktreeを解放し検索可能カプセルへ圧縮可能".to_string(),
                confidence_pct: 96,
            };
        }

        let title_lower = card.title.to_lowercase();
        let is_ephemeral_helper = title_lower.contains("コンフリクト")
            || title_lower.contains("conflict")
            || title_lower.contains("調査")
            || title_lower.contains("spike");

        if is_ephemeral_helper && card.convergence_state == ConvergenceState::ReadyToMerge {
            return ArchiveEligibility::ReadyToCompress {
                reason: "派生タスク（調査・競合解消）の結論が出揃い親セッションへ還流済みのためAI圧縮対象".to_string(),
                confidence_pct: 89,
            };
        }

        ArchiveEligibility::KeepAlivePinned {
            reason: "進行中またはレビュー待ちのアクティブセッション".to_string(),
        }
    }

    /// Compresses a `TaskCard` into a lightweight `CompressedSessionCapsule` and optionally cleans up
    /// its on-disk `.worktrees/<id>` directory while keeping the Git branch & metadata for 1-click hydration.
    /// A worktree with uncommitted or unpushed work stays on disk (`WorktreeManager::reclaim_worktree`).
    pub fn compress_card(
        card: &TaskCard,
        epic_name: Option<String>,
        reason: &str,
        remove_disk_worktree: bool,
        worktree_mgr: &WorktreeManager,
        timestamp: &str,
    ) -> CompressedSessionCapsule {
        let (branch, path, additions, deletions) = card
            .worktree
            .as_ref()
            .map(|w| {
                (
                    w.branch.clone(),
                    w.path.clone(),
                    w.additions,
                    w.deletions,
                )
            })
            .unwrap_or_else(|| {
                (
                    format!("feat/{}", card.id),
                    String::new(),
                    0,
                    0,
                )
            });

        let mut conclusion_lines = card
            .pulse_digest
            .as_ref()
            .map(|d| d.conclusion_lines.clone())
            .unwrap_or_else(|| vec![card.description.clone()]);

        if remove_disk_worktree && !path.is_empty() {
            if let Err(err) = worktree_mgr.reclaim_worktree(&path) {
                conclusion_lines.push(format!("Worktree removal error: {}", err));
            }
        }

        let external_session_id = card
            .sessions
            .last()
            .and_then(|s| s.external_session_id.clone());

        CompressedSessionCapsule {
            session_id: card.id.clone(),
            title: card.title.clone(),
            epic_id: card.epic_id.clone(),
            epic_name,
            agent: card.assigned_agent.clone(),
            worktree_branch: branch,
            worktree_path: path,
            additions,
            deletions,
            compression_reason: reason.to_string(),
            conclusion_lines,
            preserved_log_excerpt: vec![card.description.clone()],
            external_session_id,
            compressed_at: timestamp.to_string(),
        }
    }

    /// Fallible variant of `hydrate_capsule` that propagates `ensure_worktree` failures.
    pub fn try_hydrate_capsule(
        capsule: &CompressedSessionCapsule,
        base_branch: &str,
        worktree_mgr: &WorktreeManager,
    ) -> Result<WorktreeInfo, crate::worktree::WorktreeError> {
        let mut spec = worktree_mgr.compute_worktree_spec(
            &capsule.session_id,
            &capsule.title,
            base_branch,
        );
        if !capsule.worktree_branch.trim().is_empty() {
            spec.branch = capsule.worktree_branch.trim().to_string();
        }
        if !capsule.worktree_path.trim().is_empty() {
            spec.path = capsule.worktree_path.trim().to_string();
        }
        worktree_mgr.ensure_worktree(&spec)
    }

    /// Hydrates (restores) a `CompressedSessionCapsule` back into a live Git Worktree on disk,
    /// preserving its recorded `worktree_branch` and `worktree_path`.
    pub fn hydrate_capsule(
        capsule: &CompressedSessionCapsule,
        base_branch: &str,
        worktree_mgr: &WorktreeManager,
    ) -> WorktreeInfo {
        let mut spec = worktree_mgr.compute_worktree_spec(
            &capsule.session_id,
            &capsule.title,
            base_branch,
        );
        if !capsule.worktree_branch.trim().is_empty() {
            spec.branch = capsule.worktree_branch.trim().to_string();
        }
        if !capsule.worktree_path.trim().is_empty() {
            spec.path = capsule.worktree_path.trim().to_string();
        }
        match worktree_mgr.ensure_worktree(&spec) {
            Ok(live) => live,
            Err(_) => {
                if worktree_mgr.repo_root().exists() {
                    spec.path.clear();
                    spec.is_clean = false;
                }
                spec
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Priority;

    #[test]
    fn test_harness2_propose_probe_compose_and_reflection() {
        let wt_mgr = WorktreeManager::new("/tmp/repo", "/tmp/repo/.worktrees");
        let mut profile = HarnessProfile::default_for_repo("agent-kanban");
        assert_eq!(profile.components.len(), 8);

        let res = Harness2Engine::run_propose_probe_compose(
            &mut profile,
            "task-201",
            "薬事法NGワード正規表現の最適化",
            "main",
            &wt_mgr,
            "2026-10-19T18:00:00Z",
        );

        assert_eq!(res.candidates.len(), 2);
        assert_eq!(res.winning_candidate_id, "probe-a");
        assert_eq!(profile.lessons.len(), 1);
        assert_eq!(
            profile.lessons[0].target_component,
            HarnessComponentKind::Skills
        );
        assert!(profile
            .get_component(&HarnessComponentKind::Skills)
            .unwrap()
            .version
            >= 2);
    }

    #[test]
    fn test_self_healing_pr_switches_to_complementary_agent() {
        let wt_mgr = WorktreeManager::new("/tmp/repo", "/tmp/repo/.worktrees");
        let mut profile = HarnessProfile::default_for_repo("agent-kanban");

        let job = SelfHealingPrEngine::heal_pr_or_worktree(
            &mut profile,
            "pr-42",
            "Fix webhook signature verification",
            "feat/webhook-sig",
            &SelfHealingPrEngine::complementary_healer(&AgentKind::ClaudeCode),
            false,
            true,
            &wt_mgr,
            "2026-10-19T18:05:00Z",
        );

        // Since ClaudeCode was the original worker, Codex is selected as the complementary healer
        assert_eq!(job.healer_agent, AgentKind::Codex);
        assert_eq!(job.updated_digest.decision_options.len(), 2);
        assert_eq!(profile.lessons.len(), 1);
        assert_eq!(
            profile.lessons[0].target_component,
            HarnessComponentKind::Guardrails
        );
    }

    #[test]
    fn test_semantic_session_archiver_protects_human_decisions_and_compresses_done() {
        let wt_mgr = WorktreeManager::new("/tmp/repo", "/tmp/repo/.worktrees");

        let mut card = TaskCard {
            id: "sess-10".to_string(),
            epic_id: Some("epic-1".to_string()),
            title: "コンフリクト解消: schema.ts".to_string(),
            description: "schema.ts の型競合を解消".to_string(),
            column: ColumnId::InProgress,
            priority: Priority::High,
            labels: vec![],
            subtasks: vec![],
            worktree: None,
            external_issue: None,
            assigned_agent: AgentKind::ClaudeCode,
            review_agent: None,
            sessions: vec![],
            pulse_digest: Some(PulseDigest {
                conclusion_lines: vec!["schema.ts の競合解消完了".to_string()],
                blocker_reason: None,
                decision_options: vec![],
            }),
            convergence_state: ConvergenceState::NeedsHumanDecision,
            updated_at: "2026-10-19T18:00:00Z".to_string(),
        };

        // 1. Must stay pinned while awaiting human decision
        match SemanticSessionArchiver::evaluate_card(&card) {
            ArchiveEligibility::KeepAlivePinned { .. } => {}
            other => panic!("expected KeepAlivePinned, got {:?}", other),
        }

        // 2. Once merged into epic, it becomes eligible for compression
        card.convergence_state = ConvergenceState::MergedIntoEpic;
        match SemanticSessionArchiver::evaluate_card(&card) {
            ArchiveEligibility::ReadyToCompress { confidence_pct, .. } => {
                assert!(confidence_pct >= 90);
            }
            other => panic!("expected ReadyToCompress, got {:?}", other),
        }

        // 3. Compress and search
        let capsule = SemanticSessionArchiver::compress_card(
            &card,
            Some("薬事チェックEpic".to_string()),
            "親ブランチ統合済み",
            false,
            &wt_mgr,
            "2026-10-19T18:10:00Z",
        );
        assert!(capsule.matches_query("schema.ts"));
        assert!(capsule.matches_query("薬事チェック"));
        assert!(!capsule.matches_query("nonexistent_keyword"));
    }

    #[test]
    fn test_discover_repo_instruction_files() {
        let tmp_base = std::env::temp_dir().join(format!(
            "chiasma-rules-discover-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(tmp_base.join(".agents/rules")).unwrap();
        std::fs::write(tmp_base.join("CLAUDE.md"), "# Claude").unwrap();
        std::fs::write(tmp_base.join("AGENTS.md"), "# Agents").unwrap();
        std::fs::write(tmp_base.join(".agents/rules/guard.md"), "# Guard").unwrap();

        let files = HarnessProfile::discover_repo_instruction_files(&tmp_base);
        assert_eq!(
            files,
            vec![
                "CLAUDE.md".to_string(),
                "AGENTS.md".to_string(),
                ".agents/rules/guard.md".to_string()
            ]
        );
        let _ = std::fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn test_run_shell_with_timeout_drains_large_stdout_and_stderr_without_deadlock() {
        let cwd = std::env::temp_dir();
        let cwd_str = cwd.to_string_lossy();
        let script = r#"python3 -c 'import sys; sys.stdout.write("A" * 262144); sys.stdout.flush(); sys.stderr.write("B" * 262144 + "\nfirst-err\n"); sys.stderr.flush()'"#;
        let (ok, code, stderr_snip) = Harness2Engine::run_shell_with_timeout(
            &cwd_str,
            script,
            std::time::Duration::from_secs(5),
        )
        .expect("large stdout/stderr output should not deadlock");
        assert!(ok);
        assert_eq!(code, 0);
        assert_eq!(stderr_snip, "first-err");
    }

    #[test]
    fn test_auto_profile_repo_detects_manifests_and_empty_fallback() {
        let base = std::env::temp_dir().join(format!(
            "chiasma-auto-profile-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));

        // 1. Empty directory -> "git diff --check"
        let empty_dir = base.join("empty");
        std::fs::create_dir_all(&empty_dir).unwrap();
        let empty_prof = HarnessProfile::auto_profile_repo(&empty_dir, "empty");
        assert_eq!(
            empty_prof
                .get_component(&HarnessComponentKind::Scripts)
                .unwrap()
                .content,
            "git diff --check"
        );
        assert!(empty_prof
            .get_component(&HarnessComponentKind::Memory)
            .unwrap()
            .content
            .contains(".chiasma/"));

        // 2. Cargo + bun + tsconfig
        let rust_bun = base.join("rust-bun");
        std::fs::create_dir_all(&rust_bun).unwrap();
        std::fs::write(rust_bun.join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
        std::fs::write(rust_bun.join("package.json"), "{}").unwrap();
        std::fs::write(rust_bun.join("bun.lock"), "").unwrap();
        std::fs::write(rust_bun.join("tsconfig.json"), "{}").unwrap();
        let rb_prof = HarnessProfile::auto_profile_repo(&rust_bun, "rust-bun");
        assert_eq!(
            rb_prof
                .get_component(&HarnessComponentKind::Scripts)
                .unwrap()
                .content,
            "cargo test --workspace && bunx tsc --noEmit"
        );

        // 3. pyproject.toml + go.mod
        let py_go = base.join("py-go");
        std::fs::create_dir_all(&py_go).unwrap();
        std::fs::write(py_go.join("pyproject.toml"), "[project]\nname=\"x\"\n").unwrap();
        std::fs::write(py_go.join("go.mod"), "module x\n").unwrap();
        let pg_prof = HarnessProfile::auto_profile_repo(&py_go, "py-go");
        assert_eq!(
            pg_prof
                .get_component(&HarnessComponentKind::Scripts)
                .unwrap()
                .content,
            "pytest && go test ./..."
        );

        // 4. Makefile only
        let mk_dir = base.join("mk");
        std::fs::create_dir_all(&mk_dir).unwrap();
        std::fs::write(mk_dir.join("Makefile"), "test:\n\techo ok\n").unwrap();
        let mk_prof = HarnessProfile::auto_profile_repo(&mk_dir, "mk");
        assert_eq!(
            mk_prof
                .get_component(&HarnessComponentKind::Scripts)
                .unwrap()
                .content,
            "make test"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_run_shell_with_timeout_with_tail_caps_at_4000_utf8_bytes() {
        let cwd = std::env::temp_dir();
        let cwd_str = cwd.to_string_lossy();
        let script = r#"python3 -c 'import sys; sys.stdout.write("あ" * 3000); sys.stderr.write("END_MARKER")'"#;
        let (ok, code, _snip, tail) = Harness2Engine::run_shell_with_timeout_with_tail(
            &cwd_str,
            script,
            std::time::Duration::from_secs(5),
        )
        .unwrap();
        assert!(ok);
        assert_eq!(code, 0);
        assert!(tail.len() <= 4000);
        assert!(tail.ends_with("END_MARKER"));
    }

    #[test]
    fn test_apply_reflection_lesson_preserves_multiline_and_epic_graduated_entries() {
        let mut profile = HarnessProfile::default_for_repo("chiasma");
        profile.update_component(
            HarnessComponentKind::Guardrails,
            "Line 1 user rule\nLine 2 user rule\n- [Epic 42] Keep cache-safe L2\n• old bullet 1",
            "user",
        );
        for i in 2..=15 {
            profile.apply_reflection_lesson(
                &format!("l-{}", i),
                HarnessComponentKind::Guardrails,
                "test",
                "summary",
                &format!("new bullet {}", i),
                "2026-11-26T00:00:00Z",
            );
        }
        let content = &profile
            .get_component(&HarnessComponentKind::Guardrails)
            .unwrap()
            .content;
        assert!(content.contains("Line 1 user rule"));
        assert!(content.contains("Line 2 user rule"));
        assert!(content.contains("- [Epic 42] Keep cache-safe L2"));
        assert!(!content.contains("• old bullet 1"));
        assert!(content.contains("• new bullet 15"));
        let bullet_count = content
            .lines()
            .filter(|l| l.trim_start().starts_with('•'))
            .count();
        assert_eq!(bullet_count, 12);
    }

    #[test]
    fn test_detect_fast_script_and_structured_diagnostics() {
        let base = std::env::temp_dir().join(format!("chiasma-fast-diag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
        std::fs::write(
            base.join("package.json"),
            r#"{"scripts":{"lint":"eslint src","typecheck":"tsc --noEmit"}}"#,
        )
        .unwrap();
        std::fs::write(base.join("bun.lock"), "").unwrap();

        assert_eq!(
            HarnessProfile::detect_fast_script(&base),
            "cargo check --workspace && bun run typecheck"
        );
        let full = HarnessProfile::auto_profile_repo(&base, "x");
        assert_eq!(
            full.get_component(&HarnessComponentKind::Scripts)
                .unwrap()
                .content,
            "cargo test --workspace && bun run lint && bun run typecheck"
        );

        let raw = "Compiling foo v0.1.0\nerror[E0308]: mismatched types\n  --> src/main.rs:10:5\nsrc/app.ts(12,5): error TS2322: Type 'string' is not assignable\nok\n";
        let diags = Harness2Engine::extract_structured_diagnostics(raw, 10);
        assert_eq!(diags.len(), 3);
        assert!(diags[0].contains("error[E0308]"));
        assert!(diags[1].contains("--> src/main.rs:10:5"));
        assert!(diags[2].contains("error TS2322"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_run_shell_with_timeout_keeps_stdout_tail_when_stderr_is_noisy_and_on_timeout() {
        let cwd = std::env::temp_dir();
        let cwd_str = cwd.to_string_lossy();
        let script = concat!(
            "python3 -c 'import sys; ",
            "sys.stdout.write(\"ok line\\n\" * 400 + \"FAILED_TEST_MARKER\\n\"); ",
            "sys.stderr.write(\"warning: noisy\\n\" * 400 + \"STDERR_END_MARKER\\n\"); ",
            "sys.exit(1)'"
        );
        let res = Harness2Engine::run_shell_with_timeout_with_tail(
            &cwd_str,
            script,
            std::time::Duration::from_secs(5),
        );
        assert!(res.is_ok());
        if let Ok((ok, code, _snip, tail)) = res {
            assert!(!ok);
            assert_eq!(code, 1);
            assert!(tail.len() <= 4000);
            assert!(tail.contains("FAILED_TEST_MARKER"), "stdout tail lost: {tail}");
            assert!(tail.contains("STDERR_END_MARKER"), "stderr tail lost: {tail}");
        }

        let timeout_res = Harness2Engine::run_shell_with_timeout_with_tail(
            &cwd_str,
            "printf 'BEFORE_TIMEOUT_LINE\\n'; sleep 5",
            std::time::Duration::from_secs(1),
        );
        assert!(timeout_res.is_err());
        if let Err(err) = timeout_res {
            assert!(err.contains("タイムアウト"), "missing timeout message: {err}");
            assert!(err.contains("BEFORE_TIMEOUT_LINE"), "missing partial output: {err}");
        }
    }

    fn run_isolated_git(dir: &std::path::Path, args: &[&str]) -> bool {
        std::process::Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .args(args)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn setup_repro_rust_worktree_fixture(
        root: &std::path::Path,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let repo = root.join("repo");
        let wt_old = repo.join(".worktrees/wt-old");
        let setup_ok = std::fs::create_dir_all(repo.join("src")).is_ok()
            && run_isolated_git(&repo, &["init", "-b", "main"])
            && run_isolated_git(&repo, &["config", "user.email", "test@chiasma.dev"])
            && run_isolated_git(&repo, &["config", "user.name", "Chiasma Test"])
            && std::fs::write(
                repo.join("Cargo.toml"),
                "[package]\nname = \"gate-repro\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .is_ok()
            && std::fs::write(
                repo.join("src/lib.rs"),
                "#[cfg(test)] mod tests { #[test] fn test_only_in_old_commit() { assert_eq!(1 + 1, 2); } }\n",
            )
            .is_ok()
            && run_isolated_git(&repo, &["add", "."])
            && run_isolated_git(&repo, &["commit", "-m", "old commit"])
            && std::fs::create_dir_all(repo.join(".worktrees")).is_ok()
            && run_isolated_git(
                &repo,
                &["worktree", "add", "-b", "feat/old", &wt_old.to_string_lossy(), "HEAD"],
            );
        assert!(setup_ok, "failed to initialize temp git worktree fixture");

        // Ensure main's newer commit and shared target build have strictly newer mtime than wt-old.
        std::thread::sleep(std::time::Duration::from_secs(1));
        let main_ok = std::fs::write(
            repo.join("src/lib.rs"),
            concat!(
                "#[cfg(test)] mod tests {\n",
                "  #[test] fn test_only_in_old_commit() { assert_eq!(1 + 1, 2); }\n",
                "  #[test] fn test_only_in_newer_main() { assert_eq!(2 + 2, 4); }\n",
                "}\n",
            ),
        )
        .is_ok()
            && run_isolated_git(&repo, &["add", "src/lib.rs"])
            && run_isolated_git(&repo, &["commit", "-m", "newer main commit"])
            && std::process::Command::new("cargo")
                .current_dir(&repo)
                .env("CARGO_TARGET_DIR", repo.join("target"))
                .args(["test", "--no-run"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        assert!(main_ok, "failed to build newer main into shared target");
        (repo, wt_old)
    }

    #[test]
    fn test_verify_worktree_isolates_cargo_target_dir_from_shared_checkout() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("chiasma-gate-iso-repro-{nanos}"));
        let (repo, wt_old) = setup_repro_rust_worktree_fixture(&root);

        let mgr = WorktreeManager::new(&repo, repo.join(".worktrees"));
        let mut profile = HarnessProfile::default_for_repo("gate-repro");
        profile.update_component(HarnessComponentKind::Scripts, "cargo test", "test");
        let res = Harness2Engine::verify_worktree_with_harness(
            &mut profile,
            "sess-repro",
            "Gate isolation",
            "feat/old",
            &wt_old.to_string_lossy(),
            &mgr,
            "2026-12-10T00:00:00Z",
        );
        assert!(res.passed, "expected wt-old test pass, got: {}", res.output_tail);
        assert!(
            res.output_tail.contains("test_only_in_old_commit"),
            "missing wt-old test: {}",
            res.output_tail
        );
        assert!(
            !res.output_tail.contains("test_only_in_newer_main"),
            "gate ran test binary built from main instead of wt-old: {}",
            res.output_tail
        );
        assert!(wt_old.join("target").is_dir());

        let _ = std::fs::remove_dir_all(&root);
    }
}
