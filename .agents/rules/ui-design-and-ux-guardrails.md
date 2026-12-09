---
trigger: always_on
description: Strict UI anti-cheapness design system and UX invariants for the desktop agent workspace (Codex / Claude Code / Linear / Antigravity quality standard).
---

# UI Design System & UX Guardrails

When creating or modifying any UI in this repository (`src/App.tsx`, `src/styles.css`, etc.), strictly enforce the following rules without exception. Reference `docs/UI_DESIGN_GUIDELINES.md` for full token tables.

## 1. Anti-Cheapness Visual Rules
1. **Zero Native `<select>` or Browser Focus Rings**:
   - Never use raw `<select>` elements in primary canvases, headers, or prompt composers.
   - Always apply `outline: none` to interactive controls and build custom floating popovers (`.codex-inline-popover`) with `1px solid rgba(255, 255, 255, 0.1)` borders.
2. **Zero Color or Unicode Emojis in UI Controls**:
   - Never use color or unicode emojis (`📁`, `💻`, `⚙`, `◨`, `⌕`, `◫`, `⊙`) as UI icons.
   - Exclusively use monochrome `1.4px` stroke SVG components (`stroke="currentColor"`).
3. **No CRUD Settings Tables in Main Canvases**:
   - Keep landing/empty states minimalist: a single unboxed monochrome SVG icon (`#787882`) + a single concise heading (`22px`, `#f4f4f6`) + generous negative space.
   - Place environment, repository, worktree mode, and model selectors inside the 2-tier bottom composer strip (`.codex-composer-top-strip`) or borderless header ghost icons (`.header-ghost-icon-btn`).
4. **Single Source of Truth per Screen**:
   - Never display the same metadata (repo name, branch, worktree mode) in 3 places at once.
   - Use borderless ghost icon buttons in the top-right header instead of heavy bordered button boxes.
5. **No Spec-Explanation Copy in the UI**:
   - Never write self-explanatory implementation notes or long parenthetical instructions in the UI or input placeholders (e.g., do NOT write `"送信した時点で初めてセッションとWorktreeが作成されます..."`).
   - Keep placeholders natural and under 18 characters (e.g., `"何でもどうぞ"`, `"Claude と一緒に作業する"`).

## 2. Core UX & Data Invariants
1. **No Fixed Title Prefixes**:
   - Never prepend fixed strings like `[Epic]` to Epic or session titles. Distinguish Epics from standalone sessions using icons (`<IconEpic />` + `<IconSubTree />` count vs. `<IconCodeSession />`), and keep all titles inline-editable.
2. **Zero Mock/Dummy Data (`仮データ`) & Zero Garbage Sessions**:
   - Never populate initial state with hardcoded dummy tasks or fake sessions.
   - Clicking "New Session" (`＋ 新しいセッション`) must open the draft landing screen (`centerMode === "new_session"`) without creating a session or Git Worktree until the user actually submits a prompt.
3. **Fixed-Width Kanban Columns**:
   - Kanban lanes must maintain equal fixed widths (`grid-template-columns: repeat(4, minmax(240px, 1fr))`) and never collapse or shrink when a column has 0 cards.
4. **IME Composition Guard on All Key Handlers**:
   - Every `onKeyDown` or `keydown` listener handling `Enter` (or `Escape` / global shortcuts) MUST guard with `isImeComposingEvent(e)` from `src/lib/ime.ts` (covers `nativeEvent.isComposing`, `key === "Process"`, `keyCode === 229`, and post-`compositionend` Enter events in WKWebView).
   - Never write ad-hoc `.isComposing` checks outside `src/lib/ime.ts`; enforced automatically by `bun run lint` (`ime-guard`).

## 3. Mandatory Pre-Delivery Visual Check
- Never claim a UI change is complete without bundling, rendering the app in headless Chromium (Playwright), taking a screenshot, and inspecting the rendered image with `view_file` to verify button backgrounds, typography contrast, and spacing.
- **Isolate every headless bridge from real workspaces**: start the bridge for Playwright/QA only via `bun run qa:bridge` (`scripts/isolated-ui-bridge.cjs`), or replicate all of its isolation in automated scripts:
  - Use a fresh temp Git repository as the bridge's cwd. Never launch `--server-only` from this repository or any `.worktrees/*` checkout: the bridge resolves its active repository from cwd, and a linked worktree resolves back to the main checkout, so test sessions (`pw-*`, `qa-*`) leak into the real `.chiasma/workspace-state.json`.
  - Point `CHIASMA_HOME_DIR` (and `HOME`) at a fresh temp directory. A reused home's project registry can switch the active project back to a real repository.
  - Drop every inherited `CHIASMA_*` variable before setting your own. Agent sessions inherit `CHIASMA_WORKSPACE_ROOT`, `CHIASMA_BRIDGE_URL/TOKEN`, `CHIASMA_SESSION_ID`, and the installed app's `CHIASMA_DIST_DIR`, which point at the parent Chiasma.
  - Build this checkout's own bridge binary (`CARGO_TARGET_DIR="$PWD/target" cargo build -p agent-kanban-desktop` in a worktree). `bun run qa:bridge` checks `--build-info` and refuses binaries built from another checkout.
  - Pin agent toolchains via `CHIASMA_AGENT_BIN_DIR` (`bun run qa:bridge -- --mock-bin-dir <dir>` or `startIsolatedBridge({ mockBinDir })`). Without `--mock-bin-dir`, `qa:bridge` points `CHIASMA_AGENT_BIN_DIR` at an empty sandbox directory and rejects any real host `claude` / `codex` / `agy` binary.
  - Do not use `scripts/dev-preview.sh` for headless QA; it targets the real repository by default.
