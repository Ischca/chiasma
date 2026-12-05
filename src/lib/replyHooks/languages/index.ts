import { proseForAnalysis } from "../inline";
import type { ReplyTargetLanguageSetting } from "../settings";
import type { LanguageCode } from "../types";
import { EN_PROFILE } from "./en";
import { JA_PROFILE } from "./ja";
import { KO_PROFILE } from "./ko";
import { classifySentence, splitSentencesGeneric } from "./script";
import type { LanguageProfile } from "./types";
import { ZH_PROFILE } from "./zh";

export const LANGUAGE_PROFILES: Readonly<Record<LanguageCode, LanguageProfile>> = {
  ja: JA_PROFILE,
  zh: ZH_PROFILE,
  ko: KO_PROFILE,
  en: EN_PROFILE,
};

export const SUPPORTED_LANGUAGES: readonly LanguageCode[] = ["ja", "en", "zh", "ko"];

export function getLanguageProfile(code: LanguageCode): LanguageProfile {
  return LANGUAGE_PROFILES[code];
}

/** Maps a BCP 47 locale such as "ja-JP" to a supported language, defaulting to English. */
export function languageFromLocale(locale: string | undefined): LanguageCode {
  const primary = (locale ?? "").toLowerCase().split(/[-_]/)[0] ?? "";
  return SUPPORTED_LANGUAGES.find((code) => code === primary) ?? "en";
}

/** Minimum classified size before a user message decides the language. */
const CJK_CONFIDENCE_UNITS = 2;
const LATIN_CONFIDENCE_UNITS = 8;

/**
 * Language the user wrote in, or undefined when the message is too short to
 * tell ("ok", "続けて" is enough). Any real CJK text wins over Latin text,
 * because English inside a CJK user's message is usually a pasted log or a
 * technical term, not the language they want to read.
 */
export function detectUserLanguage(text: string): LanguageCode | undefined {
  const weights: Record<LanguageCode, number> = { ja: 0, zh: 0, ko: 0, en: 0 };
  for (const sentence of splitSentencesGeneric(proseForAnalysis(text))) {
    const { lang, weight } = classifySentence(sentence);
    if (lang !== "unknown" && lang !== "ambiguous") weights[lang] += weight;
  }
  const cjk = (["ja", "zh", "ko"] as const)
    .filter((code) => weights[code] >= CJK_CONFIDENCE_UNITS)
    .sort((a, b) => weights[b] - weights[a]);
  if (cjk[0]) return cjk[0];
  return weights.en >= LATIN_CONFIDENCE_UNITS ? "en" : undefined;
}

const LANGUAGE_REQUEST_RES: readonly RegExp[] = [
  /(?:英語|英文|日本語|和文|中国語|中文|韓国語|ハングル)(?:で|に|へ|の(?:文章|文|メッセージ|コメント))/,
  /翻訳|訳して|訳す/,
  /\b(?:in|into|to)\s+(?:english|japanese|chinese|korean)\b|\btranslat/i,
  /(?:用|翻译成|译成|翻译为)(?:英文|英语|日文|日语|中文|韩文|韩语)/,
  /(?:영어|일본어|중국어|한국어)로|번역/,
];

/**
 * True when the user asked for a specific output language or a translation
 * ("英語でコミットメッセージを書いて"). Such replies are meant to be in that
 * language, so the lightweight model must not translate them back.
 */
export function requestsSpecificLanguage(userText: string): boolean {
  const prose = proseForAnalysis(userText);
  return LANGUAGE_REQUEST_RES.some((re) => re.test(prose));
}

/**
 * The language replies should be shown in. "auto" follows the user's message;
 * when the message cannot tell, the caller's fallback (the last confident
 * choice, then the OS locale) decides.
 */
export function resolveTargetLanguage(
  setting: ReplyTargetLanguageSetting,
  userText: string | undefined,
  fallback: LanguageCode
): LanguageCode {
  if (setting !== "auto") return setting;
  return (userText ? detectUserLanguage(userText) : undefined) ?? fallback;
}
