import { DRIFT_THRESHOLD } from "../builtin/analyzers";
import type { ReplyRewriteStrength } from "../settings";
import type { EnhanceJob, EnhanceMode, LanguageCode, ReplyAssessment } from "../types";

/** Bump when prompts or validation change, so cached results from older rules are ignored. */
export const ENHANCE_PIPELINE_VERSION = 1;
/** Replies longer than this stay statically polished: too slow and risky to rewrite in one call. */
export const MAX_ENHANCE_CHARS = 12_000;

/** FNV-1a with two seeds; 64 bits is plenty for a per-user cache key. */
export function hashText(text: string): string {
  let a = 0x811c9dc5;
  let b = 0x9e3779b9;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    a = Math.imul(a ^ code, 0x01000193);
    b = Math.imul(b ^ code, 0x01000193) ^ (b >>> 15);
  }
  const hex = (n: number) => (n >>> 0).toString(16).padStart(8, "0");
  return hex(a) + hex(b ^ text.length);
}

export function enhanceCacheKey(raw: string, target: LanguageCode, mode: EnhanceMode): string {
  return `rp${ENHANCE_PIPELINE_VERSION}-${target}-${mode}-${hashText(raw)}`;
}

function modeFor(assessment: ReplyAssessment, strength: ReplyRewriteStrength): EnhanceMode | undefined {
  if (assessment.recommendation === "none") return undefined;
  if (strength === "rewrite") return assessment.recommendation;
  return assessment.drift >= DRIFT_THRESHOLD ? "translate" : undefined;
}

export interface PlanInput {
  /** Original reply text; the cache key is derived from it. */
  readonly raw: string;
  /** Text after the static transforms; this is what the model edits. */
  readonly polished: string;
  readonly assessment: ReplyAssessment;
  readonly strength: ReplyRewriteStrength;
  readonly target: LanguageCode;
  readonly batchKey: string;
}

/** Decides whether a finished reply should go to the lightweight model, and how. */
export function planEnhanceJob(input: PlanInput): EnhanceJob | undefined {
  const mode = modeFor(input.assessment, input.strength);
  if (!mode || input.polished.length > MAX_ENHANCE_CHARS) return undefined;
  return {
    key: enhanceCacheKey(input.raw, input.target, mode),
    batchKey: input.batchKey,
    text: input.polished,
    mode,
    target: input.target,
  };
}
