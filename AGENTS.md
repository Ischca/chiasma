# Chiasma — Repository Agent Guide

Chiasma is a multi-agent conductor & Git worktree desktop orchestrator for Claude Code, OpenAI Codex, and Antigravity.

## Canonical Guardrails & Architecture
Read and follow these repository documents before designing or editing code:
- Architecture & Cohesion Guardrails: `.agents/rules/architecture-and-cohesion-guardrails.md`
- UI Design & UX Guardrails: `.agents/rules/ui-design-and-ux-guardrails.md`
- Maintainability & Performance Guardrails: `.agents/rules/maintainability-and-performance-guardrails.md`
- Maintainability Guidelines: `docs/MAINTAINABILITY_GUIDELINES.md`
- Architecture Spine Map: `docs/ARCHITECTURE_SPINE.md`
- Connectivity Audit Skill: `.agents/skills/architecture-connectivity-audit/SKILL.md`

## Workspace Layout
- `src/` — React + TypeScript desktop UI (`App.tsx`, `components/`, `lib/`, `types/`)
- `src-tauri/` — Rust Tauri host, local HTTP/MCP bridge (`src/server/`), orchestrator, goals, PTY & browser drivers
- `crates/agent-kanban-core/` — Core Rust crate: `HarnessProfile` (`harness2.rs`), `KanbanMcpServer` (`mcp.rs`), `SessionRunner` (`runner.rs`), `WorktreeManager` (`worktree.rs`), provider adapters (`adapters/`), ACP (`acp.rs`)

## Verification Commands
```sh
# Architecture & route/MCP/bridge wiring check
bun run check:wiring

# Quality gates (wiring + codebase quality + ESLint strict rules; size limits are Warn sensors)
bun run lint

# Rust Clippy 2-stage check (do NOT pass -D warnings so Warn sensors remain non-blocking)
bun run lint:clippy

# Full lint, strict typecheck, Clippy, esbuild bundle (isolated temp dir), and Rust workspace tests
CHIASMA_DIST_DIR="$(mktemp -d)" bun run check

# Core crate unit tests only
cargo test -p agent-kanban-core
```

## Non-Negotiable Rules
1. Follow the **4-Layer Context Spine** (L1 Global -> L2 Repo Harness² -> L3 EpicSharedBoard -> L4 Session TurnDigest) and **Single Continuum** (Quick Session <-> Orchestrator <-> Epic Kanban <-> Goal).
2. Maintain **Engine & Provider Parity** across Direct, Orchestrator, Goal, and Subagent, and across `claude_code` / `codex` / `antigravity`. Never duplicate natively-loaded files or add volatile values to system prompts.
3. Never leave disconnected islands: run `bun run check:wiring` before and after changes.
4. For UI changes, follow `.agents/rules/ui-design-and-ux-guardrails.md` and run headless Playwright visual verification against an isolated bridge (`bun run qa:bridge`: temp repo as cwd, temp `CHIASMA_HOME_DIR`, no inherited `CHIASMA_*`) so test sessions never leak into a real `.chiasma/workspace-state.json`. From a worktree, build a worktree-local debug bridge binary first (`CARGO_TARGET_DIR="$PWD/target" cargo build -p agent-kanban-desktop`, or pass `CHIASMA_TEST_BINARY` built from the same worktree); `bun run qa:bridge` prints and verifies the binary's build source and refuses binaries built from another checkout instead of falling back to the main checkout's `target/`.
5. Enforce the **2-stage quality gate**: structural/type/suppression-abuse rules (`complexity`, `max-depth`, `consistent-type-assertions: never`, `cognitive_complexity`, `unwrap_used`, `allow_attributes`, `std::env::var` outside `env_config`) are **Error/Deny**; file/function line limits (`max-lines: 500`, `max-lines-per-function / too_many_lines: 80`) act as **Warn** refactoring sensors. Never use `#[allow(...)]` in Rust (only reasoned `#[expect(..., reason = "...")]`) or undescribed `eslint-disable`.
