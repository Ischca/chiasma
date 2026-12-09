---
name: ui-build-and-visual-verify
description: Bundle frontend assets with esbuild and run headless Playwright visual verification against the Rust bridge binary.
---

# UI Build & Visual Verification Workflow

Use this skill whenever `src/App.tsx`, `src/components/`, `src/styles.css`, or `src/types/kanban.ts` is modified.

## Step 1: Bundle Frontend Assets & Build Debug App

```bash
CHIASMA_DIST_DIR=target/chiasma-ui bun run desktop:build
./scripts/build-macos-app.sh --debug
```

## Step 2: Capture & Inspect Screenshots via Headless Playwright
1. Start an isolated bridge with `bun run qa:bridge` (`scripts/isolated-ui-bridge.cjs`). It bundles the current `src/` into a temp dist dir, creates a temp Git repository as cwd, points `HOME` / `CHIASMA_HOME_DIR` at a temp directory, drops every inherited `CHIASMA_*` variable, verifies the bridge binary's build origin (`--build-info`), pins agent CLIs via `CHIASMA_AGENT_BIN_DIR`, and prints `CHIASMA_QA_URL` / `CHIASMA_QA_BINARY` / `CHIASMA_QA_MOCK_BIN_DIR` / `CHIASMA_QA_STATE`. Pass `--seed-state <file>` to preload a `workspace-state.json` fixture, and `--mock-bin-dir <dir>` (or `CHIASMA_QA_MOCK_BIN_DIR`) to pin mock `claude` / `codex` / `agy` scripts. Automated scripts can `require('./isolated-ui-bridge.cjs').startIsolatedBridge({ seedState, mockBinDir })` instead.
   - `qa:bridge` never falls back to another checkout's binary: it checks `target/debug/agent-kanban-desktop` (and `CARGO_TARGET_DIR/debug/agent-kanban-desktop` if set) and refuses any binary whose `--build-info` source root does not match the current checkout. In a worktree, build this checkout into its own target dir with `CARGO_TARGET_DIR="$PWD/target" cargo build -p agent-kanban-desktop` (or set `CHIASMA_TEST_BINARY`).
   - By default (without `--mock-bin-dir`), `qa:bridge` sets `CHIASMA_AGENT_BIN_DIR` to an empty sandbox `mock-bin/` directory and verifies `/api/toolchains` after startup so host `claude` / `codex` / `agy` binaries (including `/Applications/ChatGPT.app/.../codex`) are never detected or executed.
   - Never run `agent-kanban-desktop --server-only` from this repository or a `.worktrees/*` checkout, and never with a temp `HOME` alone: the active repository follows cwd, so test sessions leak into the real `.chiasma/workspace-state.json` (see `.agents/rules/ui-design-and-ux-guardrails.md` §3).
2. Drive headless Chromium via Playwright against `CHIASMA_QA_URL`. Run the helper in the background and stop it with SIGINT/SIGTERM (Ctrl-C in a terminal, or `stop()` from scripts); it removes the whole temp sandbox unless `--keep` is passed.
3. Inspect every captured `.png` screenshot using `read_file` and verify all items in `docs/UI_DESIGN_GUIDELINES.md` and `.agents/rules/ui-design-and-ux-guardrails.md` before responding to the user.
