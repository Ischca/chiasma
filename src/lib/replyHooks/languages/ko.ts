import type { ReplyAnalyzerHook, ReplyFinding } from "../types";
import { characterLength } from "./sentences";
import type { LanguageProfile } from "./types";

type SpeechLevel = "formal" | "polite" | "plain";

const LEVEL_PATTERNS: ReadonlyArray<readonly [SpeechLevel, RegExp]> = [
  ["formal", /(?:니다|니까|십시오)[.!?。"')\]]*$/],
  ["polite", /요[.!?。"')\]]*$/],
  ["plain", /(?:다|라|자|냐)[.!?。"')\]]*$/],
];

function speechLevel(sentence: string): SpeechLevel | undefined {
  return LEVEL_PATTERNS.find(([, pattern]) => pattern.test(sentence))?.[0];
}

/** 합니다체, 해요체 and 해라체 mixed in running text. */
const speechLevelMixAnalyzer: ReplyAnalyzerHook = {
  point: "analyze",
  id: "ko-speech-level-mix",
  label: "韓国語の文体（합니다체・해요체・해라체）の混在",
  order: 50,
  languages: ["ko"],
  analyze(analysis): ReplyFinding[] {
    const counts: Record<SpeechLevel, number> = { formal: 0, polite: 0, plain: 0 };
    for (const sentence of analysis.sentences) {
      if (sentence.lang !== "ko" || sentence.blockKind !== "paragraph") continue;
      const level = speechLevel(sentence.text);
      if (level) counts[level]++;
    }
    const values = Object.values(counts).filter((n) => n > 0).sort((a, b) => b - a);
    const total = values.reduce((sum, n) => sum + n, 0);
    const minority = total - (values[0] ?? 0);
    if (values.length < 2 || minority < 2 || minority / total < 0.25) return [];
    return [
      {
        hookId: "ko-speech-level-mix",
        category: "readability",
        code: "speech_level_mix",
        weight: 0.5,
        detail: "文体が混在しています",
      },
    ];
  },
};

export const KO_PROFILE: LanguageProfile = {
  code: "ko",
  family: "cjk",
  name: "Korean",
  nativeName: "한국어",
  unit: "characters",
  length: characterLength,
  sentenceEnd: "[.!?。]+[\"')\\]”’]*(?=\\s|$)",
  sentenceJoiner: " ",
  limits: { sentenceAverage: 60, sentenceMax: 120, paragraphMax: 300, unstructuredMax: 900 },
  paragraphSplit: { minSentences: 4, minLength: 200, chunkLength: 120, maxSentencesPerChunk: 3 },
  styleGuide: [
    "Write natural Korean for software engineers, in the formal polite style (합니다체) throughout.",
    "Follow standard Korean spacing (띄어쓰기) and use Western punctuation.",
    "Keep sentences short and split long chains of clauses.",
    "Keep technical terms and code identifiers in their usual form; never translate code identifiers.",
  ],
  transforms: [],
  analyzers: [speechLevelMixAnalyzer],
};
