import { getLanguageProfile } from "../languages";
import type { EnhanceFailure, EnhanceJob, EnhanceMode, EnhanceOutcome, LanguageCode, ReplyEnhancerHook } from "../types";
import { maskForLlm, repairMarkers, unmask } from "./mask";
import { cleanLlmOutput, splitSections } from "./parse";
import { buildEnhanceSystemPrompt, buildEnhanceUserPrompt } from "./prompt";
import { validateEnhancement, type ValidationIssue } from "./validate";

export interface LlmRequest {
  readonly systemPrompt: string;
  readonly prompt: string;
}

export type LlmCallResult =
  | { readonly ok: true; readonly text: string; readonly model: string }
  | { readonly ok: false; readonly error: string };

/** Sends one prompt to the lightweight model. The app uses the bridge; the eval script uses the CLI. */
export type LlmTransport = (request: LlmRequest) => Promise<LlmCallResult>;

/** Short translations of one turn share a call; rewrites always get their own. */
const MAX_BATCH_CHARS = 4000;
const MAX_BATCH_SECTIONS = 6;

export interface EnhanceGroup {
  readonly mode: EnhanceMode;
  readonly target: LanguageCode;
  readonly jobs: readonly EnhanceJob[];
}

export function groupEnhanceJobs(jobs: readonly EnhanceJob[]): EnhanceGroup[] {
  const groups: EnhanceGroup[] = [];
  const open = new Map<LanguageCode, EnhanceJob[]>();
  for (const job of jobs) {
    if (job.mode === "rewrite" || job.text.length > MAX_BATCH_CHARS) {
      groups.push({ mode: job.mode, target: job.target, jobs: [job] });
      continue;
    }
    const batch = open.get(job.target) ?? [];
    const size = batch.reduce((sum, queued) => sum + queued.text.length, 0);
    if (batch.length >= MAX_BATCH_SECTIONS || (batch.length > 0 && size + job.text.length > MAX_BATCH_CHARS)) {
      groups.push({ mode: "translate", target: job.target, jobs: batch });
      open.set(job.target, [job]);
    } else {
      open.set(job.target, [...batch, job]);
    }
  }
  for (const [target, batch] of open) groups.push({ mode: "translate", target, jobs: batch });
  return groups;
}

interface Rejected {
  readonly job: EnhanceJob;
  readonly issues: readonly ValidationIssue[];
}

interface Attempt {
  readonly outcomes: EnhanceOutcome[];
  readonly rejected: Rejected[];
}

function failed(job: EnhanceJob, reason: string): EnhanceFailure {
  return { status: "failed", key: job.key, reason };
}

function describeIssues(issues: readonly ValidationIssue[]): string {
  return issues.slice(0, 3).map((issue) => issue.detail).join("; ");
}

async function attemptGroup(group: EnhanceGroup, transport: LlmTransport, retryHint?: string): Promise<Attempt> {
  const counter = { next: 1 };
  const masked = group.jobs.map((job) => maskForLlm(job.text, counter));
  const response = await transport({
    systemPrompt: buildEnhanceSystemPrompt(group.mode, getLanguageProfile(group.target), group.jobs.length, retryHint),
    prompt: buildEnhanceUserPrompt(masked.map((m) => m.text)),
  });
  if (!response.ok) return { outcomes: group.jobs.map((job) => failed(job, response.error)), rejected: [] };
  const cleaned = cleanLlmOutput(response.text);
  const sections = group.jobs.length === 1 ? [cleaned] : splitSections(cleaned, group.jobs.length);
  if (!sections) {
    const issue: ValidationIssue = { code: "marker_missing", detail: "section headers were not kept" };
    return { outcomes: [], rejected: group.jobs.map((job) => ({ job, issues: [issue] })) };
  }
  const attempt: Attempt = { outcomes: [], rejected: [] };
  group.jobs.forEach((job, index) => {
    const source = masked[index];
    if (!source) return;
    const output = repairMarkers(sections[index] ?? "", source.tokens);
    const issues = validateEnhancement({
      source: source.text,
      output,
      markers: [...source.tokens.keys()],
      mode: group.mode,
      target: group.target,
    });
    if (issues.length > 0) {
      attempt.rejected.push({ job, issues });
      return;
    }
    attempt.outcomes.push({ status: "done", key: job.key, text: unmask(output, source.tokens), mode: group.mode, model: response.model });
  });
  return attempt;
}

/** Runs the jobs, retrying each rejected reply once on its own with the reason attached. */
export async function runEnhanceJobs(jobs: readonly EnhanceJob[], transport: LlmTransport): Promise<EnhanceOutcome[]> {
  const results = new Map<string, EnhanceOutcome>();
  for (const group of groupEnhanceJobs(jobs)) {
    const first = await attemptGroup(group, transport);
    for (const outcome of first.outcomes) results.set(outcome.key, outcome);
    for (const { job, issues } of first.rejected) {
      const retry = await attemptGroup({ ...group, jobs: [job] }, transport, describeIssues(issues));
      for (const outcome of retry.outcomes) results.set(outcome.key, outcome);
      for (const rejected of retry.rejected) results.set(job.key, failed(job, describeIssues(rejected.issues)));
    }
  }
  return jobs.map((job) => results.get(job.key) ?? failed(job, "not_run"));
}

export function createLlmEnhancer(transport: LlmTransport): ReplyEnhancerHook {
  return {
    point: "enhance",
    id: "llm-polish",
    label: "軽量モデルで翻訳・書き直しする",
    order: 100,
    run: (jobs) => runEnhanceJobs(jobs, transport),
  };
}
