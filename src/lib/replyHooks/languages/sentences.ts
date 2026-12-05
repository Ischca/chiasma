import { maskProtectedSpans, proseForAnalysis } from "../inline";
import type { LanguageProfile } from "./types";

/**
 * Splits one line of prose into sentences at the profile's sentence ends,
 * ignoring terminators inside code, links and paths. Joining the result with
 * `profile.sentenceJoiner` rebuilds the line (spacing between sentences aside).
 */
export function splitSentences(line: string, profile: Pick<LanguageProfile, "sentenceEnd">): string[] {
  const masked = maskProtectedSpans(line);
  const sentences: string[] = [];
  let start = 0;
  for (const match of masked.matchAll(new RegExp(profile.sentenceEnd, "g"))) {
    const end = match.index + match[0].length;
    const sentence = line.slice(start, end).trim();
    if (sentence) sentences.push(sentence);
    start = end;
  }
  const rest = line.slice(start).trim();
  if (rest) sentences.push(rest);
  return sentences;
}

/** Character count of prose without spaces, code, links or Markdown markers. */
export function characterLength(text: string): number {
  let count = 0;
  for (const _ of proseForAnalysis(text).replace(/\s+/g, "")) count++;
  return count;
}

/** Word count of prose without code, links or Markdown markers. */
export function wordLength(text: string): number {
  return proseForAnalysis(text).split(/\s+/).filter((word) => /[\p{L}\p{N}]/u.test(word)).length;
}
