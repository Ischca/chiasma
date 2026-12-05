import { editUnprotected } from "../inline";
import type { BlockTransformHook, ReplyAnalyzerHook, ReplyFinding } from "../types";
import { createInnerSpaceHook, createPunctuationHook, createUnpunctuatedAnalyzer } from "./cjkShared";
import { characterLength } from "./sentences";
import type { LanguageProfile } from "./types";

const halfwidthKanaHook: BlockTransformHook = {
  point: "transform",
  scope: "block",
  id: "ja-halfwidth-kana",
  label: "半角カナを全角にする",
  order: 45,
  phases: ["streaming", "final"],
  kinds: ["paragraph", "list", "heading", "quote", "table"],
  languages: ["ja"],
  apply(text) {
    // NFKC only on half-width katakana runs: it also merges ｶﾞ into ガ.
    return editUnprotected(text, (plain) => plain.replace(/[｡-ﾟ]+/g, (run) => run.normalize("NFKC")));
  },
};

const POLITE_END = /(?:です|ます|でした|ました|ません|ましょう|ください|でしょう|ませんか)[。！？!?」』）)]*$/;
const PLAIN_END = /(?:だ|である|だった|ない|なかった|[うくすつぬふむゆるぐぶ]|た)[。！？!?」』）)]*$/;

/** です・ます調 and だ・である調 mixed in running text (lists may use plain forms). */
const politenessMixAnalyzer: ReplyAnalyzerHook = {
  point: "analyze",
  id: "ja-politeness-mix",
  label: "です・ます調とだ・である調の混在",
  order: 50,
  languages: ["ja"],
  analyze(analysis): ReplyFinding[] {
    let polite = 0;
    let plain = 0;
    for (const sentence of analysis.sentences) {
      if (sentence.lang !== "ja" || sentence.blockKind !== "paragraph") continue;
      if (POLITE_END.test(sentence.text)) polite++;
      else if (PLAIN_END.test(sentence.text)) plain++;
    }
    const minority = Math.min(polite, plain);
    if (minority < 2 || minority / (polite + plain) < 0.25) return [];
    return [
      {
        hookId: "ja-politeness-mix",
        category: "readability",
        code: "politeness_mix",
        weight: 0.6,
        detail: `です・ます調が${polite}文、だ・である調が${plain}文あります`,
      },
    ];
  },
};

export const JA_PROFILE: LanguageProfile = {
  code: "ja",
  family: "cjk",
  name: "Japanese",
  nativeName: "日本語",
  unit: "characters",
  length: characterLength,
  sentenceEnd: "[。！？!?]+[」』）)\"'”’]*",
  sentenceJoiner: "",
  limits: { sentenceAverage: 55, sentenceMax: 110, paragraphMax: 280, unstructuredMax: 900 },
  paragraphSplit: { minSentences: 4, minLength: 150, chunkLength: 110, maxSentencesPerChunk: 3 },
  styleGuide: [
    "Write natural Japanese for software engineers, in です・ます style throughout. Use plain noun-ending phrases only inside bullet lists.",
    "Keep sentences short, about 60 characters or fewer. Split sentences that chain several clauses with 〜が、〜ので、〜して.",
    "Use 、 and 。, full-width ？ and ！ in Japanese sentences, half-width alphanumerics, and no spaces between Japanese characters.",
    "Keep technical terms in the form Japanese engineers use (コミット, プルリクエスト or PR, worktree, API). Never translate code identifiers.",
    "Avoid literal translation from English: use natural Japanese word order, and drop needless subjects such as 私は and あなたは.",
  ],
  transforms: [halfwidthKanaHook, createInnerSpaceHook("ja"), createPunctuationHook("ja")],
  analyzers: [politenessMixAnalyzer, createUnpunctuatedAnalyzer("ja", 60)],
};
