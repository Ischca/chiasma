# Contributing to Chiasma

Thank you for contributing to **Chiasma**! We welcome pull requests—especially **Agent Adapters**, **Issue Tracker Adapters**, **Harness² workflows**, and **UI/UX improvements**.

Please read [`AGENTS.md`](AGENTS.md) and [`docs/ARCHITECTURE_SPINE.md`](docs/ARCHITECTURE_SPINE.md) before making changes.

## Verification Before Opening a PR

```bash
bun run check:wiring
CHIASMA_DIST_DIR="$(mktemp -d)" bun run check
```

## Adding an `AgentAdapter`

1. Create a new file in `crates/agent-kanban-core/src/adapters/<agent_name>.rs`.
2. Implement the `AgentAdapter` trait (`kind`, `build_launch_command`, `parse_stream_line`).
3. Add unit tests verifying stream parsing or command generation.
4. Run `cargo test --workspace`.

## Adding an `IssueTrackerAdapter`

1. Create a new file in `crates/agent-kanban-core/src/adapters/<tracker_name>.rs` (e.g., `linear.rs`, `gitlab.rs`, `jira.rs`).
2. Implement the `IssueTrackerAdapter` trait (`provider_name`, `map_remote_to_column`, `build_status_sync_args`, `parse_issues_json`).
3. Add unit tests with sample JSON payloads and run `cargo test --workspace`.
