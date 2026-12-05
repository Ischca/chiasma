import { createInnerSpaceHook, createPunctuationHook, createUnpunctuatedAnalyzer } from "./cjkShared";
import { characterLength } from "./sentences";
import type { LanguageProfile } from "./types";

export const ZH_PROFILE: LanguageProfile = {
  code: "zh",
  family: "cjk",
  name: "Chinese",
  nativeName: "中文",
  unit: "characters",
  length: characterLength,
  sentenceEnd: "[。！？!?]+[」』）)\"'”’]*",
  sentenceJoiner: "",
  limits: { sentenceAverage: 45, sentenceMax: 95, paragraphMax: 240, unstructuredMax: 800 },
  paragraphSplit: { minSentences: 4, minLength: 130, chunkLength: 100, maxSentencesPerChunk: 3 },
  styleGuide: [
    "Write natural Chinese for software engineers. Use Simplified Chinese unless the source text is in Traditional Chinese.",
    "Use full-width Chinese punctuation (，。：；！？) and half-width alphanumerics, with no spaces between Chinese characters.",
    "Keep sentences short, about 50 characters or fewer, and split long chains of clauses.",
    "Keep technical terms and code identifiers in their usual form; never translate code identifiers.",
  ],
  transforms: [createInnerSpaceHook("zh"), createPunctuationHook("zh")],
  analyzers: [createUnpunctuatedAnalyzer("zh", 55)],
};
