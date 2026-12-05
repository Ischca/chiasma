import { driftFrom } from "../analysis";
import { isPlainParagraph } from "../document";
import { getLanguageProfile } from "../languages";
import type { LanguageProfile } from "../languages/types";
import type { ProseAnalysis, ReplyAnalyzerHook, ReplyFinding, SentenceInfo } from "../types";

/** Drift at or above this share sends the reply to translation. */
export const DRIFT_THRESHOLD = 0.3;
/** Too little classified prose to judge the language (≈ a short phrase). */
const MIN_CLASSIFIED_WEIGHT = 12;

function finding(hookId: string, code: string, weight: number, detail: string): ReplyFinding {
  return { hookId, category: "readability", code, weight, detail };
}

function dominantProfile(analysis: ProseAnalysis): LanguageProfile | undefined {
  return analysis.dominant ? getLanguageProfile(analysis.dominant) : undefined;
}

function runningSentences(analysis: ProseAnalysis): SentenceInfo[] {
  return analysis.sentences.filter(
    (s) => s.lang === analysis.dominant && (s.blockKind === "paragraph" || s.blockKind === "quote")
  );
}

const languageDriftAnalyzer: ReplyAnalyzerHook = {
  point: "analyze",
  id: "language-drift",
  label: "指定と違う言語で書かれた応答",
  order: 10,
  analyze(analysis, ctx) {
    if (analysis.classifiedWeight < MIN_CLASSIFIED_WEIGHT) return [];
    const drift = driftFrom(analysis, ctx.target);
    if (drift < DRIFT_THRESHOLD) return [];
    return [
      {
        hookId: "language-drift",
        category: "language",
        code: "drift",
        weight: drift,
        detail: `本文の${Math.round(drift * 100)}%が指定と違う言語です`,
      },
    ];
  },
};

const sentenceLengthAnalyzer: ReplyAnalyzerHook = {
  point: "analyze",
  id: "sentence-length",
  label: "長すぎる文",
  order: 20,
  analyze(analysis) {
    const profile = dominantProfile(analysis);
    if (!profile) return [];
    const lengths = runningSentences(analysis).map((s) => profile.length(s.text)).filter((n) => n >= 3);
    if (lengths.length === 0) return [];
    const out: ReplyFinding[] = [];
    const average = lengths.reduce((sum, n) => sum + n, 0) / lengths.length;
    const { sentenceAverage, sentenceMax } = profile.limits;
    if (average > sentenceAverage) {
      out.push(finding("sentence-length", "long_average", average > sentenceAverage * 1.4 ? 0.9 : 0.5, `文の平均が${Math.round(average)}${unitLabel(profile)}です`));
    }
    const tooLong = lengths.filter((n) => n > sentenceMax).length;
    if (tooLong > 0) {
      out.push(finding("sentence-length", "very_long", Math.min(0.9, 0.3 * tooLong), `${sentenceMax}${unitLabel(profile)}を超える文が${tooLong}文あります`));
    }
    return out;
  },
};

function unitLabel(profile: LanguageProfile): string {
  return profile.unit === "words" ? "語" : "字";
}

const paragraphWallAnalyzer: ReplyAnalyzerHook = {
  point: "analyze",
  id: "paragraph-walls",
  label: "長すぎる段落",
  order: 30,
  analyze(analysis) {
    const profile = dominantProfile(analysis);
    if (!profile) return [];
    const walls = analysis.blocks.filter(
      (block) => isPlainParagraph(block) && profile.length(block.text) > profile.limits.paragraphMax
    ).length;
    if (walls === 0) return [];
    return [finding("paragraph-walls", "wall", Math.min(0.8, 0.4 * walls), `長い段落が${walls}個あります`)];
  },
};

function normalizedSentence(text: string): string {
  return text.replace(/[\s。．.、，,！!？?]+/g, "").toLowerCase();
}

/** Sentences that appear more than once anywhere in the reply (loops in local models). */
const repetitionAnalyzer: ReplyAnalyzerHook = {
  point: "analyze",
  id: "repetition",
  label: "同じ文の繰り返し",
  order: 40,
  analyze(analysis) {
    const candidates = analysis.sentences.filter((s) => s.blockKind === "paragraph" && normalizedSentence(s.text).length >= 10);
    if (candidates.length < 3) return [];
    const seen = new Set<string>();
    let repeats = 0;
    for (const sentence of candidates) {
      const key = normalizedSentence(sentence.text);
      if (seen.has(key)) repeats++;
      seen.add(key);
    }
    if (repeats === 0) return [];
    const ratio = repeats / candidates.length;
    return [finding("repetition", "repeat", ratio >= 0.15 ? 0.8 : 0.4, `同じ文が${repeats}回繰り返されています`)];
  },
};

/** A long reply with neither lists, headings nor tables. */
const structureAnalyzer: ReplyAnalyzerHook = {
  point: "analyze",
  id: "structure",
  label: "構造のない長い応答",
  order: 50,
  analyze(analysis) {
    const profile = dominantProfile(analysis);
    if (!profile) return [];
    const structured = analysis.blocks.some((b) => b.kind === "list" || b.kind === "heading" || b.kind === "table");
    const paragraphs = analysis.blocks.filter((b) => b.kind === "paragraph").length;
    const total = analysis.blocks
      .filter((b) => b.kind === "paragraph" || b.kind === "quote")
      .reduce((sum, b) => sum + profile.length(b.text), 0);
    if (structured || paragraphs < 3 || total <= profile.limits.unstructuredMax) return [];
    return [finding("structure", "unstructured", 0.5, "見出しや箇条書きのない長い応答です")];
  },
};

export const COMMON_ANALYZER_HOOKS: readonly ReplyAnalyzerHook[] = [
  languageDriftAnalyzer,
  sentenceLengthAnalyzer,
  paragraphWallAnalyzer,
  repetitionAnalyzer,
  structureAnalyzer,
];
