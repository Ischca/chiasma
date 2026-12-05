import type { BlockTransformHook, LanguageCode, ReplyAnalyzerHook } from "../types";

export interface ReadabilityLimits {
  /** Average sentence length above this reads as dense. */
  readonly sentenceAverage: number;
  /** A single sentence longer than this is hard to follow. */
  readonly sentenceMax: number;
  /** A paragraph longer than this is a wall of text. */
  readonly paragraphMax: number;
  /** A reply longer than this with no list, heading or table needs structure. */
  readonly unstructuredMax: number;
}

export interface ParagraphSplitRule {
  readonly minSentences: number;
  readonly minLength: number;
  /** Target length of each new paragraph. */
  readonly chunkLength: number;
  readonly maxSentencesPerChunk: number;
}

/**
 * Everything that makes text readable differs by language, so each language
 * owns its own rules. Adding a language means adding one profile file and
 * registering it in `languages/index.ts`.
 */
export interface LanguageProfile {
  readonly code: LanguageCode;
  readonly family: "latin" | "cjk";
  /** English name used in LLM prompts. */
  readonly name: string;
  /** Name shown in settings. */
  readonly nativeName: string;
  /** Readability lengths are counted in this unit. */
  readonly unit: "characters" | "words";
  /** Length of prose in `unit`, ignoring code, links and Markdown markers. */
  length(text: string): number;
  /** Matches the end of a sentence (global regex source). */
  readonly sentenceEnd: string;
  /** Inserted between sentences when a paragraph is rebuilt. */
  readonly sentenceJoiner: string;
  readonly limits: ReadabilityLimits;
  readonly paragraphSplit: ParagraphSplitRule;
  /** Style rules given to the LLM when it writes in this language. */
  readonly styleGuide: readonly string[];
  readonly transforms: readonly BlockTransformHook[];
  readonly analyzers: readonly ReplyAnalyzerHook[];
}
