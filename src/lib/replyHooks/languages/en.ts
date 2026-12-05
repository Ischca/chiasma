import { editUnprotected } from "../inline";
import type { BlockTransformHook } from "../types";
import { wordLength } from "./sentences";
import type { LanguageProfile } from "./types";

/** Collapses runs of spaces between words and removes spaces before punctuation. */
const spacingHook: BlockTransformHook = {
  point: "transform",
  scope: "block",
  id: "en-spacing",
  label: "英文の余計な空白を詰める",
  order: 50,
  phases: ["streaming", "final"],
  kinds: ["paragraph", "list", "quote", "heading"],
  languages: ["en"],
  apply(text) {
    return editUnprotected(text, (plain) =>
      plain.replace(/(\S) {2,}(?=\S)/g, "$1 ").replace(/([A-Za-z0-9]) +([,;:!?]|\.(?!\.))(?=\s|$)/g, "$1$2")
    );
  },
};

export const EN_PROFILE: LanguageProfile = {
  code: "en",
  family: "latin",
  name: "English",
  nativeName: "English",
  unit: "words",
  length: wordLength,
  // A sentence ends at . ! ? when the next one starts with a capital, digit, quote or Markdown marker.
  sentenceEnd: "[.!?]+[\"')\\]”’]*(?=\\s+[A-Z0-9\"'(\\[“‘*`]|\\s*$)",
  sentenceJoiner: " ",
  limits: { sentenceAverage: 24, sentenceMax: 42, paragraphMax: 130, unstructuredMax: 380 },
  paragraphSplit: { minSentences: 5, minLength: 110, chunkLength: 60, maxSentencesPerChunk: 3 },
  styleGuide: [
    "Write plain, direct English for software engineers.",
    "Prefer short sentences (under 25 words), active voice and concrete verbs.",
    "Cut filler and hedging such as \"It is worth noting that\" or \"In order to\".",
  ],
  transforms: [spacingHook],
  analyzers: [],
};
