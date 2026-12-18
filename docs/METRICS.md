# Local Performance Metrics

Chiasma records spans and events about its own performance to local JSONL files so that
optimization work can be driven by real timings instead of mock-CLI runs. Nothing is sent anywhere.

## Storage

- Directory: `<CHIASMA_HOME_DIR>/metrics/` (normally `~/.chiasma/metrics/`).
- Files: `events.jsonl` (active), rotated to `events.1.jsonl` … `events.4.jsonl` at 4 MiB each (≤ 20 MiB total).
- Writes are asynchronous: callers push into a bounded queue (4096 records) and a single writer thread appends.
  When the queue is full the record is dropped and counted; the count is written as a `metrics.dropped` event.
- Disable with `CHIASMA_METRICS=0` (also `off` / `false`). Recording only starts in the desktop/bridge binary
  (`metrics::init` in `src-tauri/src/main.rs`); tests, `--cli-request`, `--probe` and `--mcp-stdio` never write.

## Privacy model

Enforced by types in `crates/agent-kanban-core/src/metrics/record.rs`:

- Span/event names are `&'static str`.
- Attribute keys are the closed `metrics::Key` enum.
- Attribute values are `u64`, `bool`, or `Label`. `Label::new` keeps only short identifier text
  (`[A-Za-z0-9._@:+-]`, ≤ 64 chars) and replaces anything else with `h:<16 hex>` (FNV-1a hash).
  Session and run ids are always hashed (`Label::hashed`). Bridge routes use `Label::route`, which drops the
  query string and replaces non-word path segments with `:id`.
- Prompt bodies, file paths, code and user input are never recorded; only statistics such as `prompt_chars`.

## Line format (schema v1)

```json
{"v":1,"ts_ms":1797609192128,"kind":"span","name":"llm.turn","dur_ms":310,
 "attrs":{"agent":"claude_code","origin":"direct","session":"h:6d35e67be7eca0ed","pid":67220,
          "outcome":"completed","reused":false,"model":"claude-opus-5-5","startup_ms":310,
          "input_tokens":1504,"output_tokens":42,"cached_input_tokens":1200,"cache_write_tokens":300}}
```

`dur_ms` is present for spans only. An attribute the provider did not report is absent, never `0`.

## Catalog

| Name | Kind | Where | Key attributes |
| :--- | :--- | :--- | :--- |
| `llm.turn` | span | `runner.rs` (every Direct / Orchestrator / Goal / Subagent turn, all providers) | `agent`, `origin`, `model`, `effort`, `outcome`, `reused` (resident process reused), `startup_ms` (spawn or prompt → first output), `session`, `pid`, token counts |
| `orchestrator.phase` | span | `orchestrator.rs` `Activity` | `phase` (`plan` / `worker` / `review`), `agent`, `model`, `effort`, `outcome`, `pid` |
| `orchestrator.status` | span | `OrchestratorStore` | `status` (ended status, e.g. `planning`, `needs_input`, `queued`), `next_status`, `run` — waits are the `needs_input` / `paused` / `queued` spans |
| `orchestrator.review_skipped` | event | review skip after a passing gate | `run` |
| `goal.status` | span | `GoalStore` | `status`, `next_status`, `run` |
| `goal.check_commands` | span | Goal criterion `check_command`s | `passed`, `count` |
| `verification.run` | span | `VerificationCoordinator` | `cache` (`hit` / `shared` / `miss` / `unkeyed`), `passed`, `scope`, `outcome` |
| `direct.launch` | span | `spawn_direct_worktree_session_full` | `agent`, `prompt_chars` |
| `bridge.request` | event (per minute) | `LocalBridgeServer::route_request` | `route`, `count`, `total_ms`, `max_ms`, `le_10ms` … `gt_1000ms` histogram buckets |
| `metrics.dropped` | event | sink | `dropped` |

### Token normalization

`input_tokens` is the whole prompt including cache reads and writes for every provider, so
`cached_input_tokens / input_tokens` is a comparable cache hit ratio.

- Claude Code `result.usage`: `input_tokens + cache_read_input_tokens + cache_creation_input_tokens`.
- `codex exec --json` `turn.completed.usage`: `input_tokens` already includes `cached_input_tokens`.
- `codex app-server` `thread/tokenUsage/updated`: the turn's usage is the latest `total` minus the total before
  the turn's first request (`total - last` of the first notification), which handles resumed threads.
- Antigravity reports no usage, so token attributes are absent.

## Viewing the data

```sh
bun run metrics report                 # all data: stage medians / p90, LLM turns, cache effect, bridge API
bun run metrics report --since 24h     # last 24 hours (also 90m, 7d)
bun run metrics report --json          # machine-readable summary (used by benchmark scripts)
```

The binary also accepts `agent-kanban-desktop --metrics report …` directly. It only reads files and does not start
the bridge. The report groups `llm.turn` by `origin / agent / model / effort` (count, p50, p90, startup p50,
reused-process count, cache hit ratio, token totals), `orchestrator.phase` by `phase / agent / effort`,
`*.status` by status (wait times), and `verification.run` by cache outcome. It also shows phases per orchestrator
run and approximate bridge API percentiles from the per-minute histogram buckets.

## Opt-in telemetry foundation (nothing is sent)

`crates/agent-kanban-core/src/metrics/telemetry.rs` prepares anonymous, aggregated telemetry for a future opt-in.
The destination and consent wording are undecided, so `telemetry::send` is a stub that always returns an error.

```sh
bun run metrics consent              # show consent (default: off)
bun run metrics consent on|off       # stored in <CHIASMA_HOME_DIR>/metrics/telemetry.json
bun run metrics export-preview       # print exactly what would be sent for the last 7 days
```

- **Schema**: `telemetry::EXPORT_SCHEMA` is the full allow-list of span names and the dimensions kept for each.
  Measures are only `count`, `p50_ms` and `p90_ms`, plus per-group cache ratio and reused-process counts.
- **Anonymization**: session/run ids, pids, bridge routes and timestamps finer than a day are never exported.
  Hashed label values (`h:…`) become `other`. Groups with fewer than `telemetry::MIN_GROUP_SIZE` (3) samples
  are dropped so rare combinations cannot single out a user.
- **Install id**: 128-bit random, created when consent is turned on and deleted when it is turned off. It is not
  derived from the user, host or paths.

## Adding a metric

1. Prefer extending an existing span with a `Key` over a new name.
2. New keys go into `metrics::Key`; values must be numbers, booleans or `Label`s — never raw text.
3. Hot paths (polled endpoints, per-line loops) use `metrics::observe_latency` or guard work with `metrics::enabled()`.
