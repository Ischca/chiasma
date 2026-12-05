import type { SentenceLanguage } from "../types";

export interface ScriptCounts {
  hiragana: number;
  katakana: number;
  han: number;
  hangul: number;
  latin: number;
  /** Runs of Latin letters, i.e. words in Latin-script text. */
  latinWords: number;
}

type ScriptKey = "hiragana" | "katakana" | "han" | "hangul" | "latin";

function inRange(cp: number, lo: number, hi: number): boolean {
  return cp >= lo && cp <= hi;
}

export function isHiragana(cp: number): boolean {
  return inRange(cp, 0x3041, 0x309f);
}

export function isKatakana(cp: number): boolean {
  return inRange(cp, 0x30a0, 0x30ff) || inRange(cp, 0x31f0, 0x31ff) || inRange(cp, 0xff66, 0xff9f);
}

export function isHan(cp: number): boolean {
  return (
    inRange(cp, 0x4e00, 0x9fff) ||
    inRange(cp, 0x3400, 0x4dbf) ||
    inRange(cp, 0xf900, 0xfaff) ||
    inRange(cp, 0x20000, 0x2ebef) ||
    cp === 0x3005 ||
    cp === 0x3006
  );
}

export function isHangul(cp: number): boolean {
  return inRange(cp, 0xac00, 0xd7af) || inRange(cp, 0x1100, 0x11ff) || inRange(cp, 0x3130, 0x318f);
}

export function isLatinLetter(cp: number): boolean {
  return inRange(cp, 0x41, 0x5a) || inRange(cp, 0x61, 0x7a) || (inRange(cp, 0xc0, 0x24f) && cp !== 0xd7 && cp !== 0xf7);
}

/** Han or kana: the characters that CJK spacing and punctuation rules key on. */
export function isHanOrKana(cp: number): boolean {
  return isHan(cp) || isHiragana(cp) || isKatakana(cp);
}

export function isHanOrKanaChar(ch: string | undefined): boolean {
  return ch !== undefined && isHanOrKana(ch.codePointAt(0) ?? 0);
}

function scriptOf(cp: number): ScriptKey | undefined {
  if (isHiragana(cp)) return "hiragana";
  if (isKatakana(cp)) return "katakana";
  if (isHan(cp)) return "han";
  if (isHangul(cp)) return "hangul";
  if (isLatinLetter(cp)) return "latin";
  return undefined;
}

export function countScripts(text: string): ScriptCounts {
  const counts: ScriptCounts = { hiragana: 0, katakana: 0, han: 0, hangul: 0, latin: 0, latinWords: 0 };
  let inLatinWord = false;
  for (const ch of text) {
    const key = scriptOf(ch.codePointAt(0) ?? 0);
    if (key) counts[key]++;
    const isLatin = key === "latin";
    if (isLatin && !inLatinWord) counts.latinWords++;
    inLatinWord = isLatin || (inLatinWord && (ch === "'" || ch === "-"));
  }
  return counts;
}

/**
 * Language-neutral size of prose, roughly in Japanese characters. Kana carry
 * less meaning per character than Han; an English word is worth ~2 Japanese
 * characters. Used for length-ratio checks across languages.
 */
export function measureUnits(counts: ScriptCounts): number {
  return counts.han + counts.hangul + 0.7 * (counts.hiragana + counts.katakana) + 2.2 * counts.latinWords;
}

function letterTotal(counts: ScriptCounts): number {
  return counts.hiragana + counts.katakana + counts.han + counts.hangul + counts.latin;
}

function pickSentenceLanguage(counts: ScriptCounts, letters: number): SentenceLanguage {
  const kana = counts.hiragana + counts.katakana;
  if (counts.hangul / letters >= 0.3) return "ko";
  if (kana >= 2 || (kana >= 1 && kana / (kana + counts.han) >= 0.1)) return "ja";
  if (counts.han / letters >= 0.3) return counts.han >= 6 ? "zh" : "ambiguous";
  if (counts.latin / letters >= 0.6) return "en";
  return "unknown";
}

/**
 * Classifies one sentence by script. Kana marks Japanese, so a run of Han
 * without kana reads as Chinese (short ones stay "ambiguous": headings like
 * 「変更点」 are valid in both). Latin-script text counts as English.
 */
export function classifySentence(text: string): { lang: SentenceLanguage; weight: number } {
  const counts = countScripts(text);
  const letters = letterTotal(counts);
  if (letters < 2) return { lang: "unknown", weight: 0 };
  return { lang: pickSentenceLanguage(counts, letters), weight: measureUnits(counts) };
}

/** Splits prose into sentences for analysis, for any of the supported scripts. */
export function splitSentencesGeneric(text: string): string[] {
  return text
    .replace(/([。！？]+[」』）)"']*)/g, "$1\n")
    .replace(/([.!?]+["')\]]*)[ \t]+/g, "$1\n")
    .split("\n")
    .map((sentence) => sentence.trim())
    .filter((sentence) => sentence.length > 0);
}
