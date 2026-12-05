import { analyzeProse } from "./analysis";
import { DRIFT_THRESHOLD } from "./builtin/analyzers";
import { parseReplyDocument, serializeReplyDocument, withBlockText } from "./document";
import type { ReplyHookRegistry } from "./registry";
import type {
  BlockTransformHook,
  DocumentTransformHook,
  ReplyAssessment,
  ReplyBlock,
  ReplyFinding,
  ReplyHookContext,
  ReplyRecommendation,
} from "./types";

/** Readability score at or above this sends the reply to a rewrite. */
export const REWRITE_THRESHOLD = 1;
/** Replies smaller than this (≈ a short sentence) are never assessed. */
const MIN_ASSESS_UNITS = 6;

export type HookFilter = (hookId: string) => boolean;

export interface TransformResult {
  readonly text: string;
  /** Hooks that changed the text, in run order. */
  readonly applied: readonly string[];
  /** Hooks that threw or broke an invariant; their output was discarded. */
  readonly failed: readonly string[];
}

const reportedFailures = new Set<string>();

function reportHookFailure(hookId: string, error: unknown): void {
  if (reportedFailures.has(hookId)) return;
  reportedFailures.add(hookId);
  console.warn(`[reply-hooks] hook "${hookId}" failed and was skipped`, error);
}

function appliesToBlock(hook: BlockTransformHook, block: ReplyBlock): boolean {
  if (block.locked || !hook.kinds.includes(block.kind)) return false;
  return !hook.languages || (block.lang !== undefined && hook.languages.includes(block.lang));
}

function applyBlockHook(hook: BlockTransformHook, blocks: readonly ReplyBlock[], ctx: ReplyHookContext): readonly ReplyBlock[] {
  const out = blocks.map((block) =>
    appliesToBlock(hook, block) ? withBlockText(block, hook.apply(block.text, block, ctx)) : block
  );
  return out.some((block, index) => block !== blocks[index]) ? out : blocks;
}

/** Locked blocks may be dropped by a document hook, but never edited or reordered. */
function keepsLockedBlocks(before: readonly ReplyBlock[], after: readonly ReplyBlock[]): boolean {
  const original = before.filter((block) => block.locked).map((block) => block.text);
  let cursor = 0;
  for (const block of after) {
    if (!block.locked) continue;
    while (cursor < original.length && original[cursor] !== block.text) cursor++;
    if (cursor >= original.length) return false;
    cursor++;
  }
  return true;
}

function applyDocumentHook(
  hook: DocumentTransformHook,
  blocks: readonly ReplyBlock[],
  ctx: ReplyHookContext
): readonly ReplyBlock[] {
  const out = hook.apply(blocks, ctx);
  if (out === blocks) return blocks;
  if (!keepsLockedBlocks(blocks, out)) throw new Error("document hook edited a locked block");
  return out.filter((block) => block.locked || block.text.trim().length > 0);
}

/**
 * Runs every enabled transform hook for the phase. Each hook is isolated: if it
 * throws or edits a locked block, its output is dropped and the rest still run.
 */
export function runTransformHooks(
  registry: ReplyHookRegistry,
  text: string,
  ctx: ReplyHookContext,
  isEnabled: HookFilter = () => true
): TransformResult {
  const doc = parseReplyDocument(text, ctx.phase);
  let blocks = doc.blocks;
  const applied: string[] = [];
  const failed: string[] = [];
  for (const hook of registry.transforms()) {
    if (!isEnabled(hook.id) || !hook.phases.includes(ctx.phase)) continue;
    try {
      const next = hook.scope === "document" ? applyDocumentHook(hook, blocks, ctx) : applyBlockHook(hook, blocks, ctx);
      if (next !== blocks) applied.push(hook.id);
      blocks = next;
    } catch (error) {
      failed.push(hook.id);
      reportHookFailure(hook.id, error);
    }
  }
  if (applied.length === 0) return { text, applied, failed };
  return { text: serializeReplyDocument({ lead: doc.lead, blocks }), applied, failed };
}

function recommend(drift: number, readability: number): ReplyRecommendation {
  const readabilityIssue = readability >= REWRITE_THRESHOLD;
  if (drift >= DRIFT_THRESHOLD) return readabilityIssue ? "rewrite" : "translate";
  return readabilityIssue ? "rewrite" : "none";
}

/** Runs the analyzers on a finished reply and decides whether it needs translating or rewriting. */
export function assessReply(
  registry: ReplyHookRegistry,
  text: string,
  ctx: ReplyHookContext,
  isEnabled: HookFilter = () => true
): ReplyAssessment {
  const analysis = analyzeProse(parseReplyDocument(text, "final"));
  const findings: ReplyFinding[] = [];
  for (const hook of registry.analyzers()) {
    if (!isEnabled(hook.id)) continue;
    if (hook.languages && (!analysis.dominant || !hook.languages.includes(analysis.dominant))) continue;
    try {
      findings.push(...hook.analyze(analysis, ctx));
    } catch (error) {
      reportHookFailure(hook.id, error);
    }
  }
  const drift = Math.max(0, ...findings.filter((f) => f.category === "language").map((f) => f.weight));
  const readability = findings.filter((f) => f.category === "readability").reduce((sum, f) => sum + f.weight, 0);
  const small = analysis.units < MIN_ASSESS_UNITS;
  return {
    dominant: analysis.dominant,
    drift,
    readability,
    findings,
    recommendation: small ? "none" : recommend(drift, readability),
    units: analysis.units,
  };
}
