# Chiasma Architecture Spine

This document is the canonical map of Chiasma's runtime architecture, context spine, execution continuum, and wiring invariants.

## 1. The 4-Layer Context Spine

| Layer | Name | Scope & Budget | Primary Modules | Purpose |
| :--- | :--- | :--- | :--- | :--- |
| **L1** | **Global** | `0` prompt tokens | `src-tauri/src/providers.rs`, `src-tauri/src/projects.rs`, `src/lib/modelCatalog.ts` | Model catalog, auth/quota status, Rate-Limit Cooldown Ledger (`CooldownLedger`), and Global Spaces & Projects registry (`projects.json`). |
| **L2** | **Project & Repo Harness²** | Static, cache-safe system prefix | `crates/agent-kanban-core/src/harness2.rs`, `context_spine.rs` (`ProjectPromptContext`), `src-tauri/src/server/harness_routes.rs`, `project_routes.rs` | Project Instructions & Knowledge index (`chiasma_project_read` / `chiasma_project_knowledge_upsert`) + auto-profiled `Scripts`, `Guardrails`, and `Memory` (`HarnessProfile::auto_profile_repo`). Zero volatile values. |
| **L3** | **EpicSharedBoard** | Constant `200–500` tokens | `crates/agent-kanban-core/src/` (context spine), `mcp.rs` (`chiasma_epic_read`, `chiasma_epic_upsert`) | Upsert-by-key `intent`, `contract`, and `decision` entries with `rev`-based delta synchronization. |
| **L4** | **Session TurnDigest** | Compact delta (`<= 2400` bytes) | `crates/agent-kanban-core/src/`, `src/lib/sessionStream.ts`, `mcp.rs` (`chiasma_read_turn_context`) | Turn `seq`, per-provider `watermark_seq` (`A -> B -> A` native resume delta), and modified-file re-read alerts. |

### Prompt-Cache & Native-First Rules
- **Static Prefix**: L2 system prompt appends must never include wall-clock timestamps, dynamic git diff counts, or per-turn counters.
- **No Duplicate Native Injection**: `CLAUDE.md` is natively loaded by `claude_code`; `AGENTS.md` and `.agents/rules/` are natively loaded by `codex` and `antigravity`. Cross-compilation only adds a 1-line bridge directive when a repo has one without the other.

### Context Spine Lifecycle (`Direct` / `Orchestrator` / `Goal`)
- **Turn Start (Delta Capsule Injection)**: Every execution engine (`src-tauri/src/lib.rs`, `src-tauri/src/orchestrator.rs`, `src-tauri/src/goals.rs`, backed by `src-tauri/src/context_spine_store.rs`, `harness_sync.rs`, and `workspace_store.rs`) calls `DesktopAppState::consume_spine_delta_capsule` to inject only unseen L3 `EpicSharedBoard` / L4 `TurnDigest` deltas for the active provider.
- **Turn End (Digest Recording)**:
  - **Direct**: `DesktopAppState::reconcile_direct_turn_spine` updates L4 `TurnDigest` and provider `watermark_seq` from the completed stream snapshot.
  - **Orchestrator & Goal**: `DesktopAppState::record_managed_turn_digest` records L4 `TurnDigest` and watermark progression for managed turns.

## 2. The Single Continuum

Chiasma models all work along one continuous axis without changing `session.id` or duplicating state:

```
Quick Session (1-session lightweight Epic)
   <-> Intra-Session Orchestrator (chiasma_plan_tasks / chiasma_update_task)
   <-> Multi-Worktree Epic Kanban (EpicSharedBoard + isolated Git worktrees)
   <-> Continuous Goal (src-tauri/src/goals.rs autonomous loop)
```

### Goal Verification & Anti-Thrash Escalation
- **Deterministic `Criterion.check_command`**: Goal criteria support deterministic shell verification via `Criterion.check_command` before marking a criterion satisfied, ensuring objective pass/fail checks alongside agent output.
- **Anti-Thrash Escalation**: When consecutive Goal iterations fail without progress or repeat the same failure pattern, the Goal loop triggers Anti-Thrash escalation rather than spinning indefinitely.

## 3. Engine & Provider Parity Matrix

Every execution engine must inject the same bridge environment (`CHIASMA_BRIDGE_URL`, `CHIASMA_BRIDGE_TOKEN`, `CHIASMA_SESSION_ID`, `CHIASMA_WORKTREE_PATH`) and honor `HarnessMode` + `AgentToolRegistry`:

| Execution Engine | Entrypoint | Bridge Env Injection | Context Spine Wiring |
| :--- | :--- | :--- | :--- |
| **Direct Session** | `src-tauri/src/lib.rs` (`spawn_direct_worktree_session_with_subagent`) | `extra_env` (`CHIASMA_BRIDGE_URL`, `CHIASMA_BRIDGE_TOKEN`, `CHIASMA_SESSION_ID`, `CHIASMA_WORKTREE_PATH`) | `consume_spine_delta_capsule` + `reconcile_direct_turn_spine` |
| **Orchestrator** | `src-tauri/src/orchestrator.rs` | `extra_env` via `launch_agent_turn_with_harness` | `consume_spine_delta_capsule` + `record_managed_turn_digest` |
| **Goal** | `src-tauri/src/goals.rs` (`launch_agent_turn_with_harness`) | `extra_env` passed to `spawn_session_process_with_origin` / ACP | `consume_spine_delta_capsule` + `record_managed_turn_digest` |
| **Subagent** | `src-tauri/src/server/session_routes.rs` (`/api/subagent/spawn`) | Delegates to `spawn_direct_worktree_session_with_options` or passes `CHIASMA_BRIDGE_URL` & `CHIASMA_BRIDGE_TOKEN` | Inherits Direct spine lifecycle |

Supported providers across all engines: `claude_code`, `codex`, `antigravity`.

## 4. Bridge & MCP Connectivity

- **Frontend -> Rust Bridge**: All `fetch` / `apiFetch` calls in `src/` targeting `/api/...` must resolve to an active route in `src-tauri/src/server/` (`mod.rs`, `session_routes.rs`, `workspace_routes.rs`, `worktree_routes.rs`, `harness_routes.rs`, `browser_routes.rs`).
- **Agent -> MCP Server**: All tools registered in `crates/agent-kanban-core/src/mcp.rs` must be handled in `KanbanMcpServer::handle_tool_call` or `src-tauri/src/server/harness_routes.rs`.

### 派生Botの中断と旧クライアントの互換性

`POST /api/chia/bots/delegate` は `autoExecute: false` なら計画を作成したあと、各担当とタスクを個別停止として保存する。再起動や全体の再開では実行しない。開始するときは `POST /api/chia/bots/control` で担当ごとに `botId` と `action: "resume"` を指定する。省略時と `true` の場合は従来どおり権限と依存関係を確認して自動実行する。真偽値以外の指定は計画の作成前に拒否する。

`GET /api/chia/bots` と `POST /api/chia/bots/delegate` の実行中・承認待ちタスクには `attemptId` が付く。中断時は `POST /api/chia/bots/complete` に `taskId`、表示中の `attemptId`、`success: false` を送る。再試行や再開時は同じタスクでも試行IDが変わる。古い試行への通知は再送せず、最新の状態を表示する。

旧クライアントが試行IDなしで実行中のタスクを中断しようとすると `status: "error"` が返り、実行は続く。中断を使うにはクライアントの更新が必要。成功通知は従来どおり実行結果との照合が必要で、終了済みタスクへの再通知では終了状態や再試行回数は変わらない。

## エージェントの共通判定

[`chiasma-agent-core`](../crates/chiasma-agent-core/README.md) が判断から実行までの状態遷移を持つ。各プロセスの起動・停止、権限の照合、保存の責務はホストに残す。導入しても別アプリとの通信や認証情報の共有は始まらない。

- `src-tauri/src/resident_agent.rs` は監視時刻と停止世代を `cycle` に渡す。`chia.rs` は `decision` で進捗・中断・依存関係を評価し、モデルの回答を観測済みの候補に限定する。起動前に現在の対象とプロジェクト権限を取り直す。
- `resident_agent.rs` と `chia_bots.rs` は `orchestration` で計画と結果統合を行い、`delegation` と `execution` で役割、依存順、実行状態、失敗伝播、再試行を管理する。モデルの指示で権限や担当範囲を広げない。未完了の担当や一部失敗を統合成功として扱わない。
- `chia_karte.rs` は定型語彙、`cli_llm.rs` は失敗分類、`agent-kanban-core/src/runner.rs` はプロバイダー識別子を共通化する。L1 の認証・モデル設定、L2〜L4 の文脈、利用者への表示と保管はホストが扱う。
- `chia_operations.rs` は `operation` で操作単位の実行許可、派生 Bot の権限上限、承認待ちの再利用と失効、自動着手の再試行抑止を判定する。設定の読み書き、`gh` やコマンドの実行、履歴の保存、画面文言への変換はホストが担う。

## 5. Local Performance Metrics

`crates/agent-kanban-core/src/metrics/` records spans/events to `<CHIASMA_HOME_DIR>/metrics/*.jsonl` (local only, async, bounded, type-enforced privacy). Instrumentation lives at the shared seams so every engine and provider is covered uniformly: `LiveProcessRunner` (`llm.turn` for Direct / Orchestrator / Goal / Subagent across `claude_code` / `codex` / `antigravity`), `OrchestratorStore` / `GoalStore` (`*.status` via `metrics::StatusClock`), `VerificationCoordinator` (`verification.run`), and `LocalBridgeServer::route_request` (`bridge.request`). See `docs/METRICS.md`.

## 6. Verification Commands
- `bun run check:wiring` — Runs `scripts/check-architecture-wiring.mjs` to verify:
  - `docs`: Required guardrail & architecture docs exist.
  - `mcp`: All MCP tools in `mcp.rs` have active handlers.
  - `api-routes`: All `/api/...` calls in `src/` match routes in `src-tauri/src/server/`.
  - `bridge-env`: Direct, Orchestrator/Goal, and Subagent propagate `CHIASMA_BRIDGE_URL` & `CHIASMA_BRIDGE_TOKEN`.
  - `context-spine`: `lib.rs`, `orchestrator.rs`, and `goals.rs` wire `consume_spine_delta_capsule` and turn-digest recording (`reconcile_direct_turn_spine` / `record_managed_turn_digest`).
  - `ui-guardrails`: Non-test `.tsx` files in `src/` contain 0 raw `<select>` elements and 0 known UI regression strings.
- `CHIASMA_DIST_DIR="$(mktemp -d)" bun run check` — Runs TypeScript check, esbuild bundle, and `cargo test --workspace`.
