/**
 * Live quality check for the reply polish LLM stage. Not part of `bun run check`:
 * it calls a real model and costs tokens.
 *
 *   bun scripts/eval-reply-polish.ts [--model claude-haiku-5-5] [--effort low] [--runs 1] [--only id,id] [--report path.md]
 *
 * Each fixture runs through the same pipeline the app uses (static hooks →
 * assessment → plan → mask → prompt → validate), with the model reached via the
 * same isolated CLI flags as `/api/reply/polish/run`.
 */
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createDefaultReplyHookRegistry } from "../src/lib/replyHooks/builtin";
import { runEnhanceJobs, type LlmTransport } from "../src/lib/replyHooks/enhance/llmEnhancer";
import { planEnhanceJob } from "../src/lib/replyHooks/enhance/plan";
import { assessReply, runTransformHooks } from "../src/lib/replyHooks/pipeline";
import { REPLY_POLISH_FIXTURES } from "./reply-polish-fixtures";

interface Options {
  model: string;
  effort: string;
  runs: number;
  only: Set<string> | undefined;
  report: string;
}

function parseArgs(argv: readonly string[]): Options {
  const value = (flag: string) => {
    const index = argv.indexOf(flag);
    return index >= 0 ? argv[index + 1] : undefined;
  };
  const only = value("--only");
  return {
    model: value("--model") ?? "claude-haiku-5-5",
    effort: value("--effort") ?? "low",
    runs: Number(value("--runs") ?? "1"),
    only: only ? new Set(only.split(",")) : undefined,
    report: value("--report") ?? join(tmpdir(), "reply-polish-eval.md"),
  };
}

/** Mirrors `build_cli_llm_args(..., isolated = true)` in src-tauri/src/cli_llm.rs for Claude. */
function claudeTransport(options: Options, sandbox: string): LlmTransport {
  return async ({ systemPrompt, prompt }) => {
    const args = [
      "-p", "--model", options.model, "--effort", options.effort,
      "--tools", "", "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands",
      "--setting-sources", "", "--system-prompt", systemPrompt, "--", prompt,
    ];
    const child = Bun.spawn(["claude", ...args], { cwd: sandbox, stdout: "pipe", stderr: "pipe", stdin: "ignore" });
    const [stdout, code] = await Promise.all([new Response(child.stdout).text(), child.exited]);
    if (code !== 0) return { ok: false, error: `exit_${code}` };
    const text = stdout.trim();
    return text ? { ok: true, text, model: options.model } : { ok: false, error: "empty_output" };
  };
}

/** Same narrow patterns the app strips; a hit here means a preface slipped through. */
const PREAMBLE_HINT = /^(?:以下(?:が|は)(?:その)?(?:翻訳|書き直|整形)|here(?:'s| is) (?:the|your) (?:translat|rewrit|edit)|sure[!,.]?\s|okay[!,.]?\s)/i;

interface Row {
  id: string;
  expected: string;
  decided: string;
  status: string;
  detail: string;
  ms: number;
  output: string;
}

async function evaluateFixture(fixtureId: string, transport: LlmTransport): Promise<Row> {
  const fixture = REPLY_POLISH_FIXTURES.find((f) => f.id === fixtureId);
  if (!fixture) throw new Error(`unknown fixture ${fixtureId}`);
  const registry = createDefaultReplyHookRegistry();
  const ctx = { phase: "final" as const, target: fixture.target };
  const polished = runTransformHooks(registry, fixture.text, ctx).text;
  const assessment = assessReply(registry, polished, ctx);
  const job = planEnhanceJob({ raw: fixture.text, polished, assessment, strength: "rewrite", target: fixture.target, batchKey: fixture.id });
  const base = { id: fixture.id, expected: fixture.expected, decided: assessment.recommendation };
  if (!job) return { ...base, status: "skipped", detail: "", ms: 0, output: polished };
  const started = performance.now();
  const [outcome] = await runEnhanceJobs([job], transport);
  const ms = Math.round(performance.now() - started);
  if (!outcome || outcome.status === "failed") {
    return { ...base, status: "rejected", detail: outcome?.reason ?? "no outcome", ms, output: "" };
  }
  const after = assessReply(registry, outcome.text, ctx);
  const notes = [
    after.recommendation !== "none" ? `still ${after.recommendation} (drift ${after.drift.toFixed(2)}, readability ${after.readability.toFixed(2)})` : "",
    PREAMBLE_HINT.test(outcome.text) ? "starts with a preface" : "",
    `readability ${assessment.readability.toFixed(2)} → ${after.readability.toFixed(2)}`,
  ].filter(Boolean);
  return { ...base, status: "accepted", detail: notes.join("; "), ms, output: outcome.text };
}

function summarize(rows: readonly Row[]): string {
  const decided = rows.filter((r) => r.decided === r.expected).length;
  const sent = rows.filter((r) => r.status !== "skipped");
  const accepted = sent.filter((r) => r.status === "accepted").length;
  const clean = sent.filter((r) => r.status === "accepted" && !/still|preface/.test(r.detail)).length;
  return [
    `decision accuracy: ${decided}/${rows.length}`,
    `accepted by validation: ${accepted}/${sent.length}`,
    `accepted and clean (no preface, nothing left to fix): ${clean}/${sent.length}`,
  ].join("\n");
}

async function main(): Promise<void> {
  const options = parseArgs(process.argv.slice(2));
  const sandbox = mkdtempSync(join(tmpdir(), "reply-polish-eval-"));
  const transport = claudeTransport(options, sandbox);
  const ids = REPLY_POLISH_FIXTURES.map((f) => f.id).filter((id) => !options.only || options.only.has(id));
  const rows: Row[] = [];
  for (let run = 0; run < options.runs; run++) {
    for (const id of ids) {
      const row = await evaluateFixture(id, transport);
      rows.push(row);
      console.log(`${row.id.padEnd(24)} expected=${row.expected.padEnd(9)} decided=${row.decided.padEnd(9)} ${row.status.padEnd(8)} ${row.ms}ms ${row.detail}`);
    }
  }
  const summary = summarize(rows);
  console.log(`\n${summary}`);
  const report = [
    `# reply polish eval (${options.model} ${options.effort}, runs=${options.runs})`,
    "",
    "```",
    summary,
    "```",
    ...rows.map((row) => `\n## ${row.id} — ${row.status}\n\n${row.detail}\n\n${row.output || "(no output)"}`),
  ].join("\n");
  writeFileSync(options.report, report);
  console.log(`report: ${options.report}`);
}

await main();
