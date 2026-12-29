# Chiasma

**Multi-Agent Conductor & Git Worktree Desktop Orchestrator for Claude Code, OpenAI Codex, and Antigravity.**

Built with **macOS Cocoa/WKWebView + Rust (`agent-kanban-desktop`, `agent-kanban-core`) + React/TypeScript**.

---

## Why Chiasma?

Running multiple coding agents (**Claude Code**, **OpenAI Codex**, and **Antigravity**) in parallel breaks down when sessions collide on the same working tree or lose shared architectural context.

Chiasma unifies execution around a **Single Continuum** and a **4-Layer Context Spine**:

- **Single Continuum**: Seamlessly promote a **Quick Session** into an **Intra-Session Orchestrator**, a **Multi-Worktree Epic Kanban Board**, or a **Continuous Goal** without losing session identity or history.
- **4-Layer Context Spine**:
  - **L1 Global**: User preferences and Rate-Limit Cooldown Ledger (`0` prompt tokens).
  - **L2 Repo Harness²**: Cache-safe auto-profiled scripts, guardrails, memory, and agent playbook.
  - **L3 `EpicSharedBoard`**: Revisioned (`rev`) upsert-by-key `intent` / `contract` / `decision` sync across parallel worktrees.
  - **L4 Session `TurnDigest`**: Per-provider `watermark_seq`, modified-file re-read alerts, and on-demand raw turn retrieval.
- **Engine & Provider Parity**: Uniform capabilities across `Direct`, `Orchestrator`, `Goal`, and `Subagent` engines, and across `claude_code`, `codex`, and `antigravity` (ACP).
- **25-Tool Built-in MCP Server**: Exposes Kanban board mutations, `EpicSharedBoard` sync, 2-stage worktree verification (`scope: "fast" | "full"`), live PTY/browser console inspection, `gh_pr_checks`, and subagent delegation.
- **Universal A2UI Interactive Surfaces**: Rich interactive forms, option cards, and actions rendered consistently across every provider and model.

---

## Workspace Layout

- [`crates/agent-kanban-core`](crates/agent-kanban-core/src/lib.rs) — Core Rust crate: `HarnessProfile` (`harness2.rs`), `KanbanMcpServer` (`mcp.rs`), `SessionRunner` (`runner.rs`), `WorktreeManager` (`worktree.rs`), provider adapters (`adapters/`), and ACP (`acp.rs`).
- [`src-tauri/`](src-tauri/src/lib.rs) — Rust desktop host, local HTTP/MCP bridge (`src/server/`), orchestrator, continuous goals, PTY & isolated browser drivers, and macOS Cocoa/WKWebView shell (`macos_window.swift`).
- [`src/`](src/App.tsx) — React + TypeScript desktop UI (`components/`, `hooks/`, `lib/`, `types/`, `styles/`).

---

## Quick Start

### Prerequisites
- [Bun](https://bun.sh/)
- [Rust](https://www.rust-lang.org/tools/install) (stable toolchain with `clippy`)
- macOS (for `Chiasma.app` desktop shell)

### 1. Install Dependencies & Run Full Quality Checks
```bash
bun install
CHIASMA_DIST_DIR="$(mktemp -d)" bun run check
```

### 2. Run UI Dev Server or Install Standalone `Chiasma.app`
```bash
# Development preview
bun run dev

# Build and install standalone ~/Applications/Chiasma.app
bun run app:install
open ~/Applications/Chiasma.app
```

---

## Official Repository & Verification

- **Official Repository**: [`https://github.com/Ischca/chiasma`](https://github.com/Ischca/chiasma) (owned by [`Ischca`](https://github.com/Ischca)).
- **Current Distribution Status**: Official macOS builds are produced only by [`.github/workflows/release.yml`](.github/workflows/release.yml) from protected `v*` tags, created as draft releases, and published manually by the maintainer. Only assets on a **published** [GitHub Release](https://github.com/Ischca/chiasma/releases) are official. Signed release tags / maintainer signing keys are **not yet introduced**, and `scripts/build-macos-app.sh` uses ad-hoc signing (`-`) by default for local builds.
- **Verifying Downloads**: Before opening a downloaded build, run all of the following. The full procedure, including expected output, is in [`SECURITY.md`](SECURITY.md#2-verifying-release-downloads--配布物の確かめ方).
  ```bash
  # 1. Build provenance: built by GitHub Actions in Ischca/chiasma
  gh attestation verify Chiasma-vX.Y.Z-macos-arm64.zip --repo Ischca/chiasma
  # 2. Checksum: run next to SHA256SUMS from the same release; expect "OK"
  shasum -a 256 -c SHA256SUMS
  # 3. Apple signature: TeamIdentifier must match the Team ID in the release notes
  #    (ad-hoc releases show "TeamIdentifier=not set"; rely on steps 1-2 for those)
  codesign -dv --verbose=4 Chiasma.app 2>&1 | grep -E '^(Authority|TeamIdentifier)='
  spctl --assess --type execute --verbose=4 Chiasma.app
  ```
- **Beware of Impersonation & Unofficial Builds**: Forks or mirrors can copy this `README.md` verbatim. Always verify the repository URL and owner (`Ischca/chiasma`), and do not run pre-built binaries distributed from third-party sites or unofficial forks.
- **Tag Verification (Planned Workflow)**: Once maintainer-signed release tags (`v*`) are introduced, verify a fetched tag against a trusted maintainer public key (and its fingerprint verified via an out-of-band channel outside GitHub) using [`git verify-tag`](https://git-scm.com/docs/git-verify-tag). See [`SECURITY.md`](SECURITY.md) for verification commands, key revocation/rotation procedures, and how to report impersonation or fake artifacts.

---

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`AGENTS.md`](AGENTS.md) for architecture guardrails, 2-stage lint/Clippy rules, and verification commands.

## License & Attribution

- Licensed under the **Apache License, Version 2.0** ([`LICENSE`](LICENSE)).
- See [`NOTICE`](NOTICE) for attribution notices (including the Rust-native adaptation in [`crates/agent-kanban-core/src/harness2.rs`](crates/agent-kanban-core/src/harness2.rs) inspired by Google Research's [`google-research/harness2`](https://github.com/google-research/harness2), Apache-2.0).
