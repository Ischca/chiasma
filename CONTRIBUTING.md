# Contributing to Chiasma

Thank you for contributing to **Chiasma**! We welcome pull requests—especially **Agent Adapters**, **Issue Tracker Adapters**, **Harness² workflows**, and **UI/UX improvements**.

Please read [`AGENTS.md`](AGENTS.md) and [`docs/ARCHITECTURE_SPINE.md`](docs/ARCHITECTURE_SPINE.md) before making changes.

## External Pull Requests & AI Policy (外部 PR・AI 生成コードに関するポリシー)

1. **Issue-First (`accepted` label required)**: External contributors must first open or comment on an Issue and wait for a maintainer to add the `accepted` label before submitting a Pull Request. Unsolicited external PRs without an `accepted` Issue link (`Closes #<id>`) are automatically closed by CI.
2. **No Low-Effort / Unverified AI-Generated ("AI Slop") PRs**: Automated, unverified, or mass-generated PRs and Issues are not accepted and may result in blocking. Every PR must include real local verification results (`bun run check:wiring` and `bun run check`).
3. **Security Vulnerabilities**: Never open public Issues for security issues—see [`SECURITY.md`](SECURITY.md).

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
