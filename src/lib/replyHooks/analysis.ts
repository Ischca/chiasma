import { proseForAnalysis } from "./inline";
import { classifySentence, countScripts, measureUnits, splitSentencesGeneric } from "./languages/script";
import type { LanguageCode, ProseAnalysis, ReplyDocument, SentenceInfo } from "./types";

function collectSentences(doc: ReplyDocument): SentenceInfo[] {
  const sentences: SentenceInfo[] = [];
  doc.blocks.forEach((block, blockIndex) => {
    if (block.kind === "code" || block.kind === "html") return;
    for (const text of splitSentencesGeneric(proseForAnalysis(block.text))) {
      const { lang, weight } = classifySentence(text);
      sentences.push({ text, lang, weight, blockIndex, blockKind: block.kind });
    }
  });
  return sentences;
}

function languageShares(sentences: readonly SentenceInfo[]): {
  shares: Partial<Record<LanguageCode, number>>;
  classifiedWeight: number;
  dominant: LanguageCode | undefined;
} {
  const weights = new Map<LanguageCode, number>();
  let classifiedWeight = 0;
  for (const sentence of sentences) {
    if (sentence.lang === "unknown" || sentence.lang === "ambiguous") continue;
    weights.set(sentence.lang, (weights.get(sentence.lang) ?? 0) + sentence.weight);
    classifiedWeight += sentence.weight;
  }
  const shares: Partial<Record<LanguageCode, number>> = {};
  let dominant: LanguageCode | undefined;
  for (const [lang, weight] of weights) {
    shares[lang] = classifiedWeight > 0 ? weight / classifiedWeight : 0;
    if (!dominant || weight > (weights.get(dominant) ?? 0)) dominant = lang;
  }
  return { shares, classifiedWeight, dominant };
}

/** Sentence-level view of a reply's prose (code and HTML excluded). */
export function analyzeProse(doc: ReplyDocument): ProseAnalysis {
  const sentences = collectSentences(doc);
  const { shares, classifiedWeight, dominant } = languageShares(sentences);
  const prose = doc.blocks
    .filter((block) => block.kind !== "code" && block.kind !== "html")
    .map((block) => proseForAnalysis(block.text))
    .join("\n");
  return {
    blocks: doc.blocks,
    sentences,
    shares,
    classifiedWeight,
    dominant,
    units: measureUnits(countScripts(prose)),
  };
}

/** Share of classified prose that is not in `target`. */
export function driftFrom(analysis: ProseAnalysis, target: LanguageCode): number {
  if (analysis.classifiedWeight <= 0) return 0;
  return 1 - (analysis.shares[target] ?? 0);
}
