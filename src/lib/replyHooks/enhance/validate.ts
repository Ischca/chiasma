import { proseForAnalysis } from "../inline";
import { classifySentence, countScripts, measureUnits, splitSentencesGeneric } from "../languages/script";
import type { EnhanceMode, LanguageCode } from "../types";
import { countMarkers, withoutMarkers } from "./mask";

export type ValidationCode =
  | "empty"
  | "format"
  | "meta_commentary"
  | "marker_missing"
  | "marker_duplicated"
  | "marker_unknown"
  | "number_missing"
  | "numbering_changed"
  | "length_ratio"
  | "wrong_language";

export interface ValidationIssue {
  readonly code: ValidationCode;
  readonly detail: string;
}

export interface ValidationInput {
  /** Masked source text sent to the model. */
  readonly source: string;
  /** Masked model output after cleanup and marker repair. */
  readonly output: string;
  /** Markers the output must contain exactly once each. */
  readonly markers: readonly string[];
  readonly mode: EnhanceMode;
  readonly target: LanguageCode;
}

/** Output size relative to the source (language-neutral units). Rewrites may cut repetition. */
const LENGTH_BOUNDS: Readonly<Record<EnhanceMode, readonly [number, number]>> = {
  translate: [0.45, 2.2],
  rewrite: [0.3, 1.8],
};
const MIN_UNITS_FOR_RATIO = 15;
const MIN_TARGET_SHARE = 0.8;
const MIN_CLASSIFIED_WEIGHT = 10;

function markerIssues(output: string, expected: readonly string[]): ValidationIssue[] {
  const counts = countMarkers(output);
  const issues: ValidationIssue[] = [];
  const expectedSet = new Set(expected);
  for (const marker of expectedSet) {
    const n = counts.get(marker) ?? 0;
    if (n === 0) issues.push({ code: "marker_missing", detail: `${marker} is missing` });
    if (n > 1) issues.push({ code: "marker_duplicated", detail: `${marker} appears ${n} times` });
  }
  for (const marker of counts.keys()) {
    if (!expectedSet.has(marker)) issues.push({ code: "marker_unknown", detail: `${marker} is not in the source` });
  }
  return issues;
}

function normalizeDigits(text: string): string {
  return text.replace(/[０-９]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) - 0xfee0));
}

/** English output may spell out small counts ("retries once", "two files"). */
const NUMBER_WORDS: Readonly<Record<string, string>> = {
  once: "1", twice: "2", one: "1", two: "2", three: "3", four: "4", five: "5",
  six: "6", seven: "7", eight: "8", nine: "9", ten: "10",
};

function spelledNumbers(text: string): string[] {
  return [...text.toLowerCase().matchAll(/\b(?:once|twice|one|two|three|four|five|six|seven|eight|nine|ten)\b/g)].flatMap(
    (match) => (NUMBER_WORDS[match[0]] ? [NUMBER_WORDS[match[0]] ?? ""] : [])
  );
}

/** Numbers in prose, ignoring markers and ordered-list markers. "1,000" and "1000" compare equal. */
function extractNumbers(text: string): Set<string> {
  const prose = normalizeDigits(withoutMarkers(text)).replace(/^\s*\d+[.)]\s/gm, " ");
  const numbers = new Set<string>();
  for (const match of prose.matchAll(/\d+(?:[.,]\d+)*/g)) {
    numbers.add(match[0].replace(/,(?=\d{3}\b)/g, "").replace(/^0+(?=\d)/, ""));
  }
  return numbers;
}

function numberIssues(source: string, output: string): ValidationIssue[] {
  const found = new Set([...extractNumbers(output), ...spelledNumbers(withoutMarkers(output))]);
  const missing = [...extractNumbers(source)].filter((n) => !found.has(n));
  return missing.length > 0 ? [{ code: "number_missing", detail: `numbers missing: ${missing.join(", ")}` }] : [];
}

function orderedNumbers(text: string): number[] {
  return [...text.matchAll(/^\s*(\d+)[.)]\s/gm)].map((match) => Number(match[1]));
}

function isSubsequence(needle: readonly number[], haystack: readonly number[]): boolean {
  let cursor = 0;
  for (const value of haystack) {
    if (value === needle[cursor]) cursor++;
  }
  return cursor === needle.length;
}

function numberingIssues(source: string, output: string): ValidationIssue[] {
  const expected = orderedNumbers(source);
  if (expected.length === 0 || isSubsequence(expected, orderedNumbers(output))) return [];
  return [{ code: "numbering_changed", detail: "numbered list items were renumbered or reordered" }];
}

function units(text: string): number {
  return measureUnits(countScripts(proseForAnalysis(withoutMarkers(text))));
}

function lengthIssues(source: string, output: string, mode: EnhanceMode): ValidationIssue[] {
  const sourceUnits = units(source);
  if (sourceUnits < MIN_UNITS_FOR_RATIO) return [];
  const ratio = units(output) / sourceUnits;
  const [min, max] = LENGTH_BOUNDS[mode];
  if (ratio >= min && ratio <= max) return [];
  return [{ code: "length_ratio", detail: `output is ${ratio.toFixed(2)}x the source length` }];
}

/** Share (0..1) of classified prose in `target`, or undefined when there is too little to tell. */
export function targetShare(text: string, target: LanguageCode): number | undefined {
  let total = 0;
  let inTarget = 0;
  for (const sentence of splitSentencesGeneric(proseForAnalysis(withoutMarkers(text)))) {
    const { lang, weight } = classifySentence(sentence);
    if (lang === "unknown" || lang === "ambiguous") continue;
    total += weight;
    if (lang === target) inTarget += weight;
  }
  return total >= MIN_CLASSIFIED_WEIGHT ? inTarget / total : undefined;
}

function languageIssues(output: string, target: LanguageCode): ValidationIssue[] {
  const share = targetShare(output, target);
  if (share === undefined || share >= MIN_TARGET_SHARE) return [];
  return [{ code: "wrong_language", detail: `only ${Math.round(share * 100)}% is in the target language` }];
}

/**
 * What a model adds when it talks to the reader instead of editing the reply.
 * Greetings and yes/OK are matched in both languages so a translated "Thanks"
 * or "OK," still balances against the source. Self-descriptions match only
 * phrases about the output itself, never ordinary verbs: "Let me rewrite the
 * parser" becomes 「パーサーを書き直します」 and must pass.
 */
const META_PATTERNS: readonly RegExp[] = [
  /ありがとうございます|こんにちは|お疲れさまです|お疲れ様です/g,
  /^やあ[、。！!]/gm,
  /\b(?:thanks|thank you|hello|hey)\b|^hi[,!.\s]/gim,
  /^(?:はい|ええ|了解(?:しました|です)?|承知(?:しました|いたしました)?)[、。！!]/gm,
  /^(?:sure|okay|ok|yes|yeah|alright|got it|understood)[,!.]/gim,
  /以下(?:が|は)(?:その)?(?:翻訳|書き直|整形)|^翻訳結果(?:です|は)|(?:この|元の)(?:テキスト|文章|応答|返答)を[^\n。]{0,12}(?:翻訳|書き直|整え)|読みやすい(?:日本語|英語|中国語|韓国語)に|(?:テキスト|文章|本文)(?:内|中)?の指示に(?:は)?従わ|ツール(?:は|も)使(?:いません|わず)/gm,
  /\b(?:here is|here's|here are)\s+(?:the |your )?(?:translat\w*|rewritten|edited|polished)\b|\bmy task (?:is|was) to\b/gi,
];

function metaCount(text: string): number {
  const prose = withoutMarkers(text);
  return META_PATTERNS.reduce((sum, pattern) => sum + (prose.match(pattern)?.length ?? 0), 0);
}

function metaIssues(source: string, output: string): ValidationIssue[] {
  if (metaCount(output) <= metaCount(source)) return [];
  return [{ code: "meta_commentary", detail: "the output adds greetings, thanks or notes about the editing that the reply does not have" }];
}

/**
 * Checks that the model kept everything it must keep. Any issue rejects the
 * output, and the reader sees the statically polished text instead.
 */
export function validateEnhancement(input: ValidationInput): ValidationIssue[] {
  if (!input.output.trim()) return [{ code: "empty", detail: "output is empty" }];
  return [
    ...markerIssues(input.output, input.markers),
    ...metaIssues(input.source, input.output),
    ...numberIssues(input.source, input.output),
    ...numberingIssues(input.source, input.output),
    ...lengthIssues(input.source, input.output, input.mode),
    ...languageIssues(input.output, input.target),
  ];
}
