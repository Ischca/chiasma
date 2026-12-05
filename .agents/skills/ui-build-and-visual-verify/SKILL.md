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
1. Start an isolated bridge with `bun run qa:bridge` (`scripts/isolated-ui-bridge.cjs`). It bundles the current `src/` into a temp dist dir, creates a temp Git repository as cwd, points `HOME` / `CHIASMA_HOME_DIR` at a temp directory, drops every inherited `CHIASMA_*` variable, and prints `CHIASMA_QA_URL` / `CHIASMA_QA_STATE`. Pass `--seed-state <file>` to preload a `workspace-state.json` fixture. Automated scripts can `require('./isolated-ui-bridge.cjs').startIsolatedBridge()` instead.
   - The bridge binary is `target/debug/agent-kanban-desktop` (worktrees fall back to the main checkout's `target/`). Build it with `./scripts/build-macos-app.sh --debug --server-only` or set `CHIASMA_TEST_BINARY`.
   - Never run `agent-kanban-desktop --server-only` from this repository or a `.worktrees/*` checkout, and never with a temp `HOME` alone: the active repository follows cwd, so test sessions leak into the real `.chiasma/workspace-state.json` (see `.agents/rules/ui-design-and-ux-guardrails.md` §3).
2. Drive headless Chromium via Playwright against `CHIASMA_QA_URL`. Run the helper in the background and stop it with SIGINT/SIGTERM (Ctrl-C in a terminal, or `stop()` from scripts); it removes the whole temp sandbox unless `--keep` is passed.
3. Inspect every captured `.png` screenshot using `read_file` and verify all items in `docs/UI_DESIGN_GUIDELINES.md` and `.agents/rules/ui-design-and-ux-guardrails.md` before responding to the user.
