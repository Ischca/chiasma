---
trigger: always_on
description: Core Chiasma architecture spine, single-continuum product philosophy, provider/engine parity, and anti-disconnected-island guardrails.
---

# Architecture & Cohesion Guardrails

When designing, proposing, or implementing any feature in Chiasma, strictly enforce these invariants without exception. See `docs/ARCHITECTURE_SPINE.md` for the full module map.

## 1. The 4-Layer Context Spine
Every agent turn must compose context through the 4-layer spine—never ad-hoc prompt concatenation:
1. **L1 Global (`0` prompt tokens)**: User model preferences and the Rate-Limit Cooldown Ledger. Managed outside prompts; never serialized into system instructions.
2. **L2 Repo Harness² (static, cache-safe prefix)**: Auto-profiled `Scripts`, `Guardrails`, and `Memory` (`HarnessProfile::auto_profile_repo`). Contains zero volatile values so provider prompt caches stay warm.
3. **L3 `EpicSharedBoard` (constant `200–500` tokens)**: Upsert-by-key `intent` / `contract` / `decision` entries with `rev`-based delta sync across sessions/worktrees in the same Epic.
4. **L4 Session `TurnDigest`**: Turn `seq` + per-provider `watermark_seq` + modified-file re-read alert (`[外部変更ファイル通知: ...]`). On-demand raw log retrieval uses `chiasma_read_turn_context` only when needed.

## 2. The Single Continuum
Chiasma has one unified execution model, not separate silos:
- **Quick Session** (1-session lightweight Epic; promotes without changing `session.id`) <-> **Intra-Session Orchestrator** <-> **Multi-Worktree Epic Kanban** <-> **Continuous Goal**.
- Never fork state schemas or invent parallel session/task models for one mode that cannot promote seamlessly to the next.

## 3. Engine & Provider Parity Rule
- **Engine Parity**: Every capability, context layer, environment variable (`CHIASMA_BRIDGE_URL`, `CHIASMA_BRIDGE_TOKEN`, `CHIASMA_SESSION_ID`, `CHIASMA_WORKTREE_PATH`), and verification gate must work uniformly across **Direct** (`src-tauri/src/lib.rs`), **Orchestrator** (`src-tauri/src/orchestrator.rs`), **Goal** (`src-tauri/src/goals.rs`), and **Subagent** (`src-tauri/src/server/session_routes.rs`).
- **Provider Parity**: Every feature must work across `claude_code`, `codex`, and `antigravity`:
  - **Native-First**: Never re-inject files that the target provider already loads natively (`CLAUDE.md` for Claude Code; `AGENTS.md` / `.agents/rules` for Codex and Antigravity).
  - **Prompt-Cache Safety**: Never place timestamps, dynamic diff counts, or volatile counters into system prompts or static prefixes.

## 4. No Disconnected Islands Rule
- Before proposing or coding any feature, audit existing abstractions (`EpicSharedBoard`, `HarnessProfile`, `AgentToolRegistry`, `Orchestrator`, `Goals`, `Providers`) and run `bun run check:wiring`.
- Every MCP tool defined in `crates/agent-kanban-core/src/mcp.rs` must have an active handler in `mcp.rs` or `src-tauri/src/server/harness_routes.rs`.
- Every `/api/...` endpoint called from `src/` must have a matching route in `src-tauri/src/server/`.
