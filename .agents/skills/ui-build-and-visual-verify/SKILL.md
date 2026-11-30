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
1. Run headless Chromium via Playwright against `./target/debug/Chiasma.app/Contents/MacOS/agent-kanban-desktop --server-only` (using an isolated temp `HOME`, `CHIASMA_DEV_PREVIEW=1`, and `CHIASMA_DIST_DIR=target/chiasma-ui`).
2. Always clean up any temporary `.chiasma/` or `.worktrees/` created during automated verification so the workspace remains clean.
3. Inspect every captured `.png` screenshot using `read_file` and verify all items in `docs/UI_DESIGN_GUIDELINES.md` and `.agents/rules/ui-design-and-ux-guardrails.md` before responding to the user.
