---
name: architecture-connectivity-audit
description: Audit Chiasma features and PRs for disconnected islands, missing HTTP/MCP wiring, context-spine violations, and engine/provider parity gaps.
---

# Architecture Connectivity Audit

Use this skill before designing a new feature, after wiring cross-layer changes (Frontend <-> Rust Server <-> Core Crate <-> Agent CLI), or when investigating "feature exists in code but does nothing at runtime" bugs.

## Step 1: Run Automated Wiring Check
Run the zero-dependency static connectivity check:
```sh
bun run check:wiring
```
Verify all 4 gates pass with 0 errors:
1. Required guardrail and architecture documents exist.
2. Every MCP tool in `crates/agent-kanban-core/src/mcp.rs` is handled in `mcp.rs` or `src-tauri/src/server/harness_routes.rs`.
3. Every `/api/...` endpoint called in `src/` exists in `src-tauri/src/server/`.
4. Direct (`src-tauri/src/lib.rs`), Orchestrator/Goal (`src-tauri/src/goals.rs` `launch_agent_turn_with_harness`), and Subagent (`src-tauri/src/server/session_routes.rs`) all propagate `CHIASMA_BRIDGE_URL` and `CHIASMA_BRIDGE_TOKEN`.

## Step 2: Audit Against the 4-Layer Context Spine
Check where the feature reads or writes context:
- **L1 Global**: Model prefs and rate-limit cooldowns must stay out of prompt text (`0` tokens).
- **L2 Repo Harness²**: Repo scripts/guardrails/memory must be static and cache-safe.
- **L3 `EpicSharedBoard`**: Cross-session intent/contracts/decisions must use key-based upsert and `rev` delta sync.
- **L4 Session `TurnDigest`**: Cross-provider handoffs (`A -> B -> A`) must use `watermark_seq` + modified-file alerts rather than re-dumping full history.

## Step 3: Check Single Continuum & Engine/Provider Parity
- Does a Quick Session promote to Orchestrator / Epic / Goal without changing `session.id`?
- Does the behavior work identically in Direct, Orchestrator, Goal, and Subagent runs?
- Does it work for `claude_code`, `codex`, and `antigravity` without re-injecting natively-loaded `CLAUDE.md` / `AGENTS.md` or breaking prompt caches with volatile timestamps/counters?

## Step 4: Report Findings
List any broken edges, orphaned UI controls, unhandled MCP tools, or parity gaps with exact `file:line` references and run `CHIASMA_DIST_DIR="$(mktemp -d)" bun run check` after fixes.
