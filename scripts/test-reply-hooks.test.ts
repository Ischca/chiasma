import { describe, expect, it } from "bun:test";
import { createDefaultReplyHookRegistry } from "../src/lib/replyHooks/builtin";
import { parseReplyDocument, serializeReplyDocument } from "../src/lib/replyHooks/document";
import { detectUserLanguage, languageFromLocale, requestsSpecificLanguage, resolveTargetLanguage } from "../src/lib/replyHooks/languages";
import { REPLY_POLISH_FIXTURES } from "./reply-polish-fixtures";
import { classifySentence } from "../src/lib/replyHooks/languages/script";
import { assessReply, runTransformHooks } from "../src/lib/replyHooks/pipeline";
import { createReplyHookRegistry } from "../src/lib/replyHooks/registry";
import { DEFAULT_REPLY_POLISH_SETTINGS, parseReplyPolishSettings } from "../src/lib/replyHooks/settings";
import { resolveReplyPolishModel } from "../src/lib/replyHooks/model";
import { hasPersistedGlobalSettings, mergeGlobalSettings } from "../src/lib/globalSettings";
import type { DocumentTransformHook, ReplyHookContext } from "../src/lib/replyHooks/types";

const registry = createDefaultReplyHookRegistry();
const FINAL_JA: ReplyHookContext = { phase: "final", target: "ja" };
const STREAM_JA: ReplyHookContext = { phase: "streaming", target: "ja" };

function polish(text: string, ctx: ReplyHookContext = FINAL_JA): string {
  return runTransformHooks(registry, text, ctx).text;
}

describe("reply document", () => {
  const samples = [
    "",
    "一行だけ",
    "\n\n先頭に空行\n\n\n\n末尾にも\n\n",
    "前\n```ts\nconst a = 1;\n```\n後ろ",
    "インライン ```code``` を含む",
    "閉じていない\n```a2ui\n{\"surfaceId\":",
    "| a | b |\n|---|---|\n| 1 | 2 |",
    "- one\n- two\n\n1. first\n2. second",
  ];

  it("serializes back to the exact source", () => {
    for (const sample of samples) {
      for (const phase of ["streaming", "final"] as const) {
        expect(serializeReplyDocument(parseReplyDocument(sample, phase))).toBe(sample);
      }
    }
  });

  it("locks code, HTML and the streaming tail", () => {
    const doc = parseReplyDocument("完了した段落です。\n\n```sh\nls\n```\n\n書きかけの段落", "streaming");
    expect(doc.blocks.map((b) => [b.kind, b.locked])).toEqual([
      ["paragraph", false],
      ["code", true],
      ["paragraph", true],
    ]);
  });

  it("leaves a paragraph unlocked once a blank line closed it", () => {
    const doc = parseReplyDocument("終わった段落です。\n\n", "streaming");
    expect(doc.blocks[0]?.locked).toBe(false);
  });
});

describe("static transform hooks", () => {
  it("cleans typical local-model output", () => {
    const raw = [
      "<think>ユーザーは設定を知りたい。</think>",
      "",
      "設定 を 変更 する に は 、 まず ファイル を 開き ます 。",
      "",
      "・項目１",
      "・項目２",
      "",
      "",
      "",
      "最終的には,この方法で動作する.<|im_end|>",
    ].join("\n");
    expect(polish(raw)).toBe(
      "設定を変更するには、まずファイルを開きます。\n\n- 項目1\n- 項目2\n\n最終的には、この方法で動作する。"
    );
  });

  it("does not touch numbers, versions, paths, URLs or code", () => {
    const untouched = [
      "1,000件のデータを v1.2.3 で処理します。",
      "src/App.tsx と ./scripts/build.sh:12 を確認してください。",
      "詳細は https://example.com/a,b.html を見てください。",
      "`設定,値.` と書きます。",
      "```ts\nconst 値 = \"あ, い.\";\n```",
      "| 項目 | 値 |\n|---|---|\n| 件数 | 1,000 |",
      "第1章 はじめに",
    ];
    for (const text of untouched) expect(polish(text)).toBe(text);
  });

  it("keeps a single deliberate space between Japanese words", () => {
    expect(polish("第1章 はじめに。手順 1 を実行します。")).toBe("第1章 はじめに。手順 1 を実行します。");
  });

  it("never rewrites the streaming tail or an unclosed a2ui fence", () => {
    const tail = "完了。\n\n設定 を 変更 する に は 、 まず ファイル を";
    expect(polish(tail, STREAM_JA)).toBe(tail);
    const a2ui = "選んでください。\n\n```a2ui\n{\"surfaceId\":\"s\",\"components\":[";
    expect(polish(a2ui, STREAM_JA)).toBe(a2ui);
  });

  it("strips reasoning when the opening tag came from the chat template", () => {
    expect(polish("推論の途中です。\n\n```sh\nls\n```\n</think>\n\n答えです。")).toBe("答えです。");
  });

  it("keeps an unmatched <think> as written", () => {
    expect(polish("<think> タグについて説明します。")).toBe("<think> タグについて説明します。");
  });

  it("removes paragraphs and sentences repeated back to back", () => {
    expect(polish("同じ説明を繰り返しています。\n\n同じ説明を繰り返しています。\n\n次です。")).toBe(
      "同じ説明を繰り返しています。\n\n次です。"
    );
    expect(polish("ファイルを確認します。ファイルを確認します。完了です。")).toBe("ファイルを確認します。完了です。");
  });

  it("splits long Japanese paragraphs every 2–3 sentences, only when final", () => {
    const sentence = "この設定は画面の表示に関わるため、変更したあとは必ず再読み込みして結果を確認してください。";
    const paragraph = [sentence, "次に保存の動きを確認します。", sentence, "最後に結果をまとめます。", sentence, "以上です。"].join("");
    const split = polish(paragraph);
    expect(split.split("\n\n").length).toBeGreaterThan(1);
    expect(split.replace(/\n\n/g, "")).toBe(paragraph);
    expect(polish(paragraph + "\n\n", STREAM_JA)).toBe(paragraph + "\n\n");
  });

  it("tidies English spacing without touching code", () => {
    expect(polish("The build  passed , and `a  ,b` stayed.", { phase: "final", target: "en" })).toBe(
      "The build passed, and `a  ,b` stayed."
    );
  });

  it("converts half-width katakana", () => {
    expect(polish("ｶﾞｲﾄﾞを読んでください。")).toBe("ガイドを読んでください。");
  });
});

describe("language detection", () => {
  it("classifies sentences by script", () => {
    expect(classifySentence("ビルドが成功しました").lang).toBe("ja");
    expect(classifySentence("我已经更新了构建脚本").lang).toBe("zh");
    expect(classifySentence("빌드가 성공했습니다").lang).toBe("ko");
    expect(classifySentence("The build passed").lang).toBe("en");
    expect(classifySentence("変更点").lang).toBe("ambiguous");
  });

  it("reads the user's language, preferring CJK over pasted English", () => {
    expect(detectUserLanguage("続けて")).toBe("ja");
    expect(detectUserLanguage("ok")).toBeUndefined();
    expect(detectUserLanguage("Please fix the failing build")).toBe("en");
    expect(
      detectUserLanguage("Error: Cannot find module 'react' in /app/src/index.ts while bundling the app\nこれ直して")
    ).toBe("ja");
  });

  it("notices when the user asked for a specific language or a translation", () => {
    expect(requestsSpecificLanguage("英語でコミットメッセージを書いて")).toBe(true);
    expect(requestsSpecificLanguage("この README を日本語に訳して")).toBe(true);
    expect(requestsSpecificLanguage("Write the release notes in Japanese")).toBe(true);
    expect(requestsSpecificLanguage("把这段话翻译成英文")).toBe(true);
    expect(requestsSpecificLanguage("保存の不具合を直して")).toBe(false);
    expect(requestsSpecificLanguage("Fix the failing build")).toBe(false);
  });

  it("resolves the target with fallbacks", () => {
    expect(resolveTargetLanguage("auto", "ok", "ja")).toBe("ja");
    expect(resolveTargetLanguage("en", "日本語で書いています", "ja")).toBe("en");
    expect(languageFromLocale("ja-JP")).toBe("ja");
    expect(languageFromLocale("fr-FR")).toBe("en");
  });
});

describe("assessment", () => {
  const assess = (text: string, target: ReplyHookContext["target"] = "ja") =>
    assessReply(registry, text, { phase: "final", target });

  it("sends a reply in the wrong language to translation", () => {
    const english =
      "I've updated the build script so it runs the type checker before bundling. The failing test was caused by a stale snapshot, which I regenerated.";
    expect(assess(english).recommendation).toBe("translate");
    expect(assess("我已经更新了构建脚本，现在会在打包之前运行类型检查。失败的测试是由过期的快照引起的。").recommendation).toBe("translate");
    expect(assess(english, "en").recommendation).toBe("none");
  });

  it("leaves well-formed replies alone", () => {
    const good = "## 結論\nビルドは成功しました。型エラーも解消しています。\n\n- `src/App.tsx:12` の未使用 import を削除\n- テストを追加\n\n次は PR を作成します。";
    expect(assess(good).recommendation).toBe("none");
    expect(assess("了解しました。").recommendation).toBe("none");
  });

  it("asks for a rewrite when the reply is a wall of long sentences", () => {
    const wall =
      "この変更では設定画面の構成を見直して、ユーザーが迷わずに目的の項目にたどり着けるように、項目の並び順とグループ分けを整理し、さらに説明文も短くして、全体として読みやすくなるように調整しましたが、一部の項目はまだ古い名前のまま残っているので、次の変更で直す予定です。また、保存のタイミングについても見直しを行い、入力のたびに保存していたものを、一定時間入力がなかったときにまとめて保存するように変えたため、保存の回数が減って動作が軽くなりましたが、保存される前にアプリを閉じると直前の変更が失われる可能性があるので、閉じるときに必ず保存するように修正を加えました。";
    const result = assess(wall);
    expect(result.recommendation).toBe("rewrite");
    expect(result.findings.map((f) => f.code)).toContain("very_long");
  });

  it("flags mixed です・ます and だ・である styles", () => {
    const mixed =
      "設定を変更しました。保存の動きも直しました。この方法は安全だ。ほかの画面にも同じ問題がある。次はテストを追加します。";
    expect(assess(mixed).findings.map((f) => f.code)).toContain("politeness_mix");
  });

  it("decides every fixture as expected", () => {
    for (const fixture of REPLY_POLISH_FIXTURES) {
      const ctx = { phase: "final" as const, target: fixture.target };
      const polished = runTransformHooks(registry, fixture.text, ctx).text;
      expect([fixture.id, assessReply(registry, polished, ctx).recommendation]).toEqual([fixture.id, fixture.expected]);
    }
  });

  it("skips analyzers the user switched off", () => {
    const english = "I've updated the build script so it runs the type checker before bundling. It works now.";
    const result = assessReply(registry, english, FINAL_JA, (id) => id !== "language-drift");
    expect(result.recommendation).toBe("none");
  });
});

describe("hook registry", () => {
  it("runs hooks by order and isolates failures", () => {
    const calls: string[] = [];
    const make = (id: string, order: number, apply: DocumentTransformHook["apply"]): DocumentTransformHook => ({
      point: "transform",
      scope: "document",
      id,
      label: id,
      order,
      phases: ["final"],
      apply,
    });
    const local = createReplyHookRegistry([
      make("second", 20, (blocks) => {
        calls.push("second");
        return blocks.map((b) => (b.locked ? b : { ...b, text: `${b.text}!` }));
      }),
      make("broken", 10, () => {
        calls.push("broken");
        throw new Error("boom");
      }),
      make("edits-code", 15, (blocks) => blocks.map((b) => ({ ...b, text: "changed" }))),
    ]);
    const result = runTransformHooks(local, "本文\n\n```\ncode\n```", { phase: "final", target: "ja" });
    expect(calls).toEqual(["broken", "second"]);
    expect(result.failed).toEqual(["broken", "edits-code"]);
    expect(result.text).toBe("本文!\n\n```\ncode\n```");
  });

  it("lists every built-in hook with a label, per language where it applies", () => {
    const info = registry.describe();
    expect(info.every((hook) => hook.label.length > 0)).toBe(true);
    expect(info.find((hook) => hook.id === "ja-punctuation")?.languages).toEqual(["ja"]);
    expect(info.find((hook) => hook.id === "en-spacing")?.languages).toEqual(["en"]);
    expect(new Set(info.map((hook) => hook.id)).size).toBe(info.length);
  });

  it("can unregister a hook", () => {
    const local = createReplyHookRegistry();
    const remove = local.register({
      point: "transform",
      scope: "block",
      id: "shout",
      label: "shout",
      order: 1,
      phases: ["final"],
      kinds: ["paragraph"],
      apply: (text) => text.toUpperCase(),
    });
    expect(runTransformHooks(local, "hello", { phase: "final", target: "en" }).text).toBe("HELLO");
    remove();
    expect(runTransformHooks(local, "hello", { phase: "final", target: "en" }).text).toBe("hello");
  });
});

describe("reply polish settings", () => {
  it("fills defaults and rejects unknown values", () => {
    expect(parseReplyPolishSettings({})).toEqual(DEFAULT_REPLY_POLISH_SETTINGS);
    expect(parseReplyPolishSettings({ targetLanguage: "fr", strength: "max", disabledHooks: ["a", 1] })).toEqual({
      ...DEFAULT_REPLY_POLISH_SETTINGS,
      disabledHooks: ["a"],
    });
    expect(parseReplyPolishSettings("nope")).toBeUndefined();
  });

  it("reads old settings without a model and drops invalid model values", () => {
    const old = { staticEnabled: true, targetLanguage: "ja", llmEnabled: true, consentAsked: true, strength: "rewrite", disabledHooks: [] };
    expect(parseReplyPolishSettings(old)).toMatchObject({ modelId: "", effort: "" });
    expect(parseReplyPolishSettings({ modelId: 5, effort: "turbo" })).toMatchObject({ modelId: "", effort: "" });
    expect(parseReplyPolishSettings({ modelId: "x".repeat(129) })?.modelId).toBe("");
    expect(parseReplyPolishSettings({ modelId: "claude-haiku-5-5", effort: "low" })).toMatchObject({ modelId: "claude-haiku-5-5", effort: "low" });
  });

  it("resolves the polish model against the lightweight model", () => {
    const base = DEFAULT_REPLY_POLISH_SETTINGS;
    const follow = resolveReplyPolishModel(base, "claude-haiku-5-5", "low");
    expect(follow).toEqual({ modelId: "claude-haiku-5-5", effort: "low", followsLightweight: true });

    const chosen = resolveReplyPolishModel({ ...base, modelId: "claude-sonnet-5-5", effort: "low" }, "claude-haiku-5-5", "high");
    expect(chosen.modelId).toBe("claude-sonnet-5-5");
    expect(chosen.followsLightweight).toBe(false);
    expect(chosen.unavailableModelId).toBeUndefined();

    const unsupported = resolveReplyPolishModel({ ...base, modelId: "claude-sonnet-5-5", effort: "dynamic" }, "claude-haiku-5-5", "low");
    expect(unsupported.effort).not.toBe("dynamic");

    const missing = resolveReplyPolishModel({ ...base, modelId: "no-such-model" }, "claude-haiku-5-5", "low");
    expect(missing).toEqual({ modelId: "claude-haiku-5-5", effort: "low", followsLightweight: true, unavailableModelId: "no-such-model" });
  });

  it("round-trips through the global settings file", () => {
    const saved = { replyPolish: { llmEnabled: true, consentAsked: true, targetLanguage: "en" } };
    expect(hasPersistedGlobalSettings(saved)).toBe(true);
    expect(mergeGlobalSettings(saved, null).replyPolish).toEqual({
      ...DEFAULT_REPLY_POLISH_SETTINGS,
      llmEnabled: true,
      consentAsked: true,
      targetLanguage: "en",
    });
    expect(mergeGlobalSettings({}, null).replyPolish).toBeUndefined();
  });
});
