/**
 * Reply hooks: the extension points that sit between an agent's raw reply and
 * what the GUI shows a human. The raw text is never rewritten in place; agents
 * always receive the original. Hooks only shape the displayed copy.
 *
 * Three hook points exist:
 * - `transform` (sync): deterministic text rewrites, safe to run on every render.
 * - `analyze` (sync): read-only checks that report findings about the reply.
 * - `enhance` (async): slow rewrites (e.g. a lightweight LLM) that run once per
 *   finished reply and are cached by content hash.
 */

/** Languages with a readability profile. Add a profile to support more. */
export type LanguageCode = "ja" | "zh" | "ko" | "en";

/** "streaming": the reply may still grow. "final": the reply text is complete. */
export type ReplyPhase = "streaming" | "final";

export type ReplyBlockKind =
  | "paragraph"
  | "list"
  | "heading"
  | "table"
  | "quote"
  | "html"
  | "code";

export interface ReplyBlock {
  readonly kind: ReplyBlockKind;
  readonly text: string;
  /** Whitespace that followed the block in the source, kept verbatim. */
  readonly sep: string;
  /** Locked blocks (code, HTML, the streaming tail) never reach transform hooks. */
  readonly locked: boolean;
  /** Dominant language of the block's prose, when it can be told. */
  readonly lang: LanguageCode | undefined;
}

export interface ReplyDocument {
  readonly lead: string;
  readonly blocks: readonly ReplyBlock[];
}

export interface ReplyHookContext {
  readonly phase: ReplyPhase;
  /** Language the reader wants to read. */
  readonly target: LanguageCode;
}

export interface ReplyHookDescriptor {
  /** Stable id. Settings store it to switch the hook off. */
  readonly id: string;
  /** Short Japanese label shown in settings. */
  readonly label: string;
  /** Lower runs first. */
  readonly order: number;
}

export interface BlockTransformHook extends ReplyHookDescriptor {
  readonly point: "transform";
  readonly scope: "block";
  readonly phases: readonly ReplyPhase[];
  readonly kinds: readonly ReplyBlockKind[];
  /** Undefined runs on every block, including blocks of unknown language. */
  readonly languages?: readonly LanguageCode[] | undefined;
  apply(text: string, block: ReplyBlock, ctx: ReplyHookContext): string;
}

export interface DocumentTransformHook extends ReplyHookDescriptor {
  readonly point: "transform";
  readonly scope: "document";
  readonly phases: readonly ReplyPhase[];
  /** Receives every block; must leave locked blocks untouched. */
  apply(blocks: readonly ReplyBlock[], ctx: ReplyHookContext): readonly ReplyBlock[];
}

export type ReplyTransformHook = BlockTransformHook | DocumentTransformHook;

export type SentenceLanguage = LanguageCode | "unknown" | "ambiguous";

export interface SentenceInfo {
  readonly text: string;
  readonly lang: SentenceLanguage;
  /** Letter count; longer sentences weigh more in language shares. */
  readonly weight: number;
  readonly blockIndex: number;
  readonly blockKind: ReplyBlockKind;
}

export interface ProseAnalysis {
  readonly blocks: readonly ReplyBlock[];
  readonly sentences: readonly SentenceInfo[];
  /** Share (0..1) of classified prose weight per language. */
  readonly shares: Readonly<Partial<Record<LanguageCode, number>>>;
  readonly classifiedWeight: number;
  readonly dominant: LanguageCode | undefined;
  /** Size of the prose in language-neutral units (≈ Japanese characters). */
  readonly units: number;
}

export type FindingCategory = "language" | "readability";

export interface ReplyFinding {
  readonly hookId: string;
  readonly category: FindingCategory;
  readonly code: string;
  /** Contribution to the readability score, or the drift share for language findings. */
  readonly weight: number;
  readonly detail: string;
}

export interface ReplyAnalyzerHook extends ReplyHookDescriptor {
  readonly point: "analyze";
  /** Runs only when the reply's dominant language is listed. Undefined runs always. */
  readonly languages?: readonly LanguageCode[] | undefined;
  analyze(analysis: ProseAnalysis, ctx: ReplyHookContext): readonly ReplyFinding[];
}

export type EnhanceMode = "translate" | "rewrite";
export type ReplyRecommendation = "none" | EnhanceMode;

export interface ReplyAssessment {
  readonly dominant: LanguageCode | undefined;
  /** Share (0..1) of classified prose that is not in the target language. */
  readonly drift: number;
  readonly readability: number;
  readonly findings: readonly ReplyFinding[];
  readonly recommendation: ReplyRecommendation;
  readonly units: number;
}

export interface EnhanceJob {
  /** Cache key; also identifies the job in the enhance store. */
  readonly key: string;
  /** Jobs that share a batch key (one turn or phase) may share one LLM call. */
  readonly batchKey: string;
  /** Text to enhance, after the static transforms ran. */
  readonly text: string;
  readonly mode: EnhanceMode;
  readonly target: LanguageCode;
}

export interface EnhanceSuccess {
  readonly status: "done";
  readonly key: string;
  readonly text: string;
  readonly mode: EnhanceMode;
  readonly model: string;
}

export interface EnhanceFailure {
  readonly status: "failed";
  readonly key: string;
  readonly reason: string;
}

export type EnhanceOutcome = EnhanceSuccess | EnhanceFailure;

export interface ReplyEnhancerHook extends ReplyHookDescriptor {
  readonly point: "enhance";
  run(jobs: readonly EnhanceJob[]): Promise<readonly EnhanceOutcome[]>;
}

export type ReplyHook = ReplyTransformHook | ReplyAnalyzerHook;
