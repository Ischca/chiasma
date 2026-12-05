import { editUnprotected, maskProtectedSpans } from "../inline";
import type { BlockTransformHook, ReplyAnalyzerHook, ReplyFinding } from "../types";
import { characterLength } from "./sentences";

/** Han or kana, the characters Japanese and Chinese typography rules key on. */
const HAN_KANA = "[\\p{Script=Han}\\p{Script=Hiragana}\\p{Script=Katakana}ー々〆]";
/** Han, kana and the CJK punctuation that may sit next to them. */
const CJK_CONTEXT = "[\\p{Script=Han}\\p{Script=Hiragana}\\p{Script=Katakana}ー々〆、。「」『』（）！？]";

/** Minimum artifact spaces in a block before any are removed. */
const INNER_SPACE_MIN_OCCURRENCES = 3;

const LABELS = {
  ja: { innerSpace: "和文の文字間の余計な空白を詰める", punctuation: "和文中の , と . を 、 と 。 にする" },
  zh: { innerSpace: "中国語の文字間の余計な空白を詰める", punctuation: "中国語の文中の , と . を ， と 。 にする" },
} as const;

/**
 * Removes spaces between Han/kana characters. One space can be deliberate
 * (「第1章 はじめに」), so the hook only fires when the block repeats the
 * pattern, which is what tokenizer artifacts from local models look like.
 */
export function createInnerSpaceHook(lang: "ja" | "zh"): BlockTransformHook {
  return {
    point: "transform",
    scope: "block",
    id: `${lang}-remove-inner-spaces`,
    label: LABELS[lang].innerSpace,
    order: 50,
    phases: ["streaming", "final"],
    kinds: ["paragraph", "quote"],
    languages: [lang],
    apply(text) {
      const between = new RegExp(`(${CJK_CONTEXT}) +(?=${CJK_CONTEXT})`, "gu");
      const occurrences = maskProtectedSpans(text).match(between)?.length ?? 0;
      if (occurrences < INNER_SPACE_MIN_OCCURRENCES) return text;
      return editUnprotected(text, (plain) => plain.replace(between, "$1"));
    },
  };
}

/** Turns ASCII , and . that sit between CJK characters into CJK punctuation. */
export function createPunctuationHook(lang: "ja" | "zh"): BlockTransformHook {
  const comma = lang === "ja" ? "、" : "，";
  return {
    point: "transform",
    scope: "block",
    id: `${lang}-punctuation`,
    label: LABELS[lang].punctuation,
    order: 55,
    phases: ["streaming", "final"],
    kinds: ["paragraph", "list", "quote", "table"],
    languages: [lang],
    apply(text) {
      const commaRe = new RegExp(`(${HAN_KANA}), ?(?=${HAN_KANA})`, "gu");
      const periodRe = new RegExp(`(${HAN_KANA})\\.(?=\\s|$)`, "gu");
      return editUnprotected(text, (plain) => plain.replace(commaRe, `$1${comma}`).replace(periodRe, "$1。"));
    },
  };
}

/** Long sentences with no comma at all are hard to parse in CJK text. */
export function createUnpunctuatedAnalyzer(lang: "ja" | "zh", maxLength: number): ReplyAnalyzerHook {
  return {
    point: "analyze",
    id: `${lang}-long-unpunctuated`,
    label: lang === "ja" ? "読点のない長い文" : "読点（，）のない長い中国語の文",
    order: 60,
    languages: [lang],
    analyze(analysis): ReplyFinding[] {
      const offenders = analysis.sentences.filter(
        (s) => s.lang === lang && s.blockKind === "paragraph" && characterLength(s.text) > maxLength && !/[、，,]/.test(s.text)
      ).length;
      if (offenders < 2) return [];
      return [
        {
          hookId: `${lang}-long-unpunctuated`,
          category: "readability",
          code: "unpunctuated",
          weight: 0.3,
          detail: `読点のない長い文が${offenders}文あります`,
        },
      ];
    },
  };
}
