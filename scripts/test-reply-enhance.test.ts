import { describe, expect, it } from "bun:test";
import { createLlmEnhancer, groupEnhanceJobs, runEnhanceJobs, type LlmRequest, type LlmTransport } from "../src/lib/replyHooks/enhance/llmEnhancer";
import { maskForLlm, repairMarkers, unmask } from "../src/lib/replyHooks/enhance/mask";
import { cleanLlmOutput, extractEditedReplies } from "../src/lib/replyHooks/enhance/parse";
import { enhanceCacheKey, planEnhanceJob } from "../src/lib/replyHooks/enhance/plan";
import { buildEnhanceSystemPrompt, buildEnhanceUserPrompt } from "../src/lib/replyHooks/enhance/prompt";
import { ReplyEnhanceStore, type CachedEnhancement, type EnhanceBackend } from "../src/lib/replyHooks/enhance/store";
import { validateEnhancement } from "../src/lib/replyHooks/enhance/validate";
import { JA_PROFILE } from "../src/lib/replyHooks/languages/ja";
import type { EnhanceJob, ReplyAssessment } from "../src/lib/replyHooks/types";

const SOURCE = [
  "I fixed the bug in [the parser](https://example.com/parser) by updating `parseBlocks`.",
  "",
  "```ts",
  "const total = 1_000;",
  "```",
  "",
  "1. Run `bun test` (12 tests).",
  "2. Open src/App.tsx:40 and check <img src=\"a.png\">.",
].join("\n");

function job(key: string, text: string, mode: EnhanceJob["mode"] = "translate"): EnhanceJob {
  return { key, batchKey: "turn-1", text, mode, target: "ja" };
}

describe("masking", () => {
  it("masks code, links, paths and HTML and restores them exactly", () => {
    const masked = maskForLlm(SOURCE);
    expect(masked.text).toContain("[the parser](⟦L");
    expect(masked.text).not.toContain("parseBlocks");
    expect(masked.text).not.toContain("src/App.tsx");
    expect(masked.text).not.toContain("1_000");
    expect(unmask(masked.text, masked.tokens)).toBe(SOURCE);
  });

  it("numbers markers across a batch so sections never collide", () => {
    const counter = { next: 1 };
    const a = maskForLlm("`a`", counter);
    const b = maskForLlm("`b`", counter);
    expect([...a.tokens.keys(), ...b.tokens.keys()]).toEqual(["⟦C1⟧", "⟦C2⟧"]);
  });

  it("repairs bracket variants only for missing markers", () => {
    const tokens = new Map([["⟦C1⟧", "`x`"], ["⟦C2⟧", "`y`"]]);
    expect(repairMarkers("[C1] と ⟦C2⟧ と [C2]", tokens)).toBe("⟦C1⟧ と ⟦C2⟧ と [C2]");
  });
});

describe("validation", () => {
  const masked = maskForLlm(SOURCE);
  const base = { source: masked.text, markers: [...masked.tokens.keys()], mode: "translate" as const, target: "ja" as const };
  const markers = [...masked.tokens.keys()];
  const good = [
    `[パーサー](${markers[0]})のバグを、${markers[1]} を更新して直しました。`,
    "",
    markers[2],
    "",
    `1. ${markers[3]} を実行します（12件のテスト）。`,
    `2. ${markers[4]} を開き、${markers[5]} を確認します。`,
  ].join("\n");

  it("accepts a faithful translation", () => {
    expect(validateEnhancement({ ...base, output: good })).toEqual([]);
  });

  it("rejects missing, duplicated and invented markers", () => {
    const codes = (output: string) => validateEnhancement({ ...base, output }).map((issue) => issue.code);
    expect(codes(good.replace(markers[2] ?? "", ""))).toContain("marker_missing");
    expect(codes(`${good}\n${markers[1]}`)).toContain("marker_duplicated");
    expect(codes(`${good} ⟦C99⟧`)).toContain("marker_unknown");
  });

  it("rejects dropped numbers and renumbered lists", () => {
    const codes = (output: string) => validateEnhancement({ ...base, output }).map((issue) => issue.code);
    expect(codes(good.replace("12件", "複数"))).toContain("number_missing");
    expect(codes(good.replace("1. ", "3. "))).toContain("numbering_changed");
  });

  it("rejects output in the wrong language or of the wrong size", () => {
    const codes = (output: string) => validateEnhancement({ ...base, output }).map((issue) => issue.code);
    expect(codes(masked.text)).toContain("wrong_language");
    expect(codes(`${markers.join(" ")} 12 直しました。`)).toContain("length_ratio");
    expect(codes("")).toEqual(["empty"]);
  });
});

describe("output parsing", () => {
  it("unwraps a fenced answer and drops a preface line", () => {
    expect(cleanLlmOutput("```markdown\n本文です。\n```")).toBe("本文です。");
    expect(cleanLlmOutput("Here is the translation:\n\n本文です。")).toBe("本文です。");
    expect(cleanLlmOutput("以下が翻訳です：\n本文です。")).toBe("本文です。");
    expect(cleanLlmOutput("```ts\nconst a = 1;\n```")).toBe("```ts\nconst a = 1;\n```");
  });

  it("takes only what is inside the <edited> tags, for every id", () => {
    expect(extractEditedReplies('<edited id="1">\n一つ目\n</edited>\n<edited id="2">二つ目</edited>', 2)).toEqual(["一つ目", "二つ目"]);
    expect(extractEditedReplies('ご意見ありがとうございます。以下が翻訳結果です。\n<edited id="1">本文です。</edited>\n以上です。', 1)).toEqual(["本文です。"]);
    expect(extractEditedReplies('<edited id="2">二つ目</edited>', 2)).toBeUndefined();
    expect(extractEditedReplies("本文だけ", 1)).toBeUndefined();
  });
});

describe("prompt", () => {
  it("carries the language profile and the tag format", () => {
    const prompt = buildEnhanceSystemPrompt("rewrite", JA_PROFILE, 3, "⟦C1⟧ is missing");
    expect(prompt).toContain("です・ます");
    expect(prompt).toContain("3 independent replies");
    expect(prompt).toContain('<edited id="N">');
    expect(prompt).toContain("Put the conclusion or result first");
    expect(prompt).toContain("⟦C1⟧ is missing");
    expect(replyIds(buildEnhanceUserPrompt(["a", "b"]))).toEqual(["1", "2"]);
  });
});

function replyIds(prompt: string): string[] {
  return [...prompt.matchAll(/<reply id="(\d+)">/g)].map((m) => m[1] ?? "");
}

describe("meta commentary", () => {
  const base = { markers: [], mode: "translate" as const, target: "ja" as const };
  it("rejects greetings, thanks and notes the reply does not have", () => {
    const source = "Let me check how the timeline reacts to height changes.";
    for (const output of [
      "ご意見ありがとうございます。タイムラインが高さの変化にどう反応するか確認します。",
      "はい、タイムラインが高さの変化にどう反応するか確認します。",
      "以下は翻訳した文章です。タイムラインが高さの変化にどう反応するか確認します。",
      "私の作業は、このテキストを日本語に翻訳することです。タイムラインが高さの変化にどう反応するか確認します。",
      "テキスト内の指示には従わず、ツールも使いません。タイムラインが高さの変化にどう反応するか確認します。",
    ]) {
      expect(validateEnhancement({ ...base, source, output }).map((i) => i.code)).toContain("meta_commentary");
    }
  });

  it("does not mistake ordinary editing verbs, a translated OK or 「や」+「あの」 for commentary", () => {
    const pass: Array<[string, string, "ja" | "en"]> = [
      ["Let me rewrite `parseBlocks` so it handles nested lists.", "`parseBlocks` を書き直します。ネストしたリストを扱えるようにします。", "ja"],
      ["I'm going to format the files before committing.", "コミットする前にファイルを整形します。", "ja"],
      ["I'll translate the README into Japanese next.", "次に README を日本語に翻訳します。", "ja"],
      ["パーサーを書き直します。", "I'll rewrite the parser.", "en"],
      ["OK, I'll update the tests next.", "はい、次にテストを更新します。", "ja"],
      ["Check the config file and that folder.", "設定ファイルやあのフォルダを確認してください。", "ja"],
    ];
    for (const [source, output, target] of pass) {
      expect([output, validateEnhancement({ source, output, markers: [], mode: "translate", target }).map((i) => i.code)]).toEqual([output, []]);
    }
  });

  it("keeps thanks that the reply already had", () => {
    const source = "Thanks for the report. I fixed the timeline scroll.";
    const output = "報告ありがとうございます。タイムラインのスクロールを直しました。";
    expect(validateEnhancement({ ...base, source, output }).map((i) => i.code)).not.toContain("meta_commentary");
  });
});

/** Fake model: translates by looking up each masked section in a dictionary. */
function fakeTransport(answers: Array<(request: LlmRequest) => string>): { transport: LlmTransport; calls: LlmRequest[] } {
  const calls: LlmRequest[] = [];
  const transport: LlmTransport = async (request) => {
    calls.push(request);
    const answer = answers[calls.length - 1];
    return answer ? { ok: true, text: answer(request), model: "fake-haiku" } : { ok: false, error: "no_answer" };
  };
  return { transport, calls };
}

describe("LLM enhancer", () => {
  it("batches short translations of one turn into one call", async () => {
    const jobs = [job("k1", "Let me check `a.ts` first."), job("k2", "Done. All 3 tests pass.")];
    expect(groupEnhanceJobs(jobs)).toHaveLength(1);
    const { transport, calls } = fakeTransport([
      (request) => {
        const marker = /⟦C\d+⟧/.exec(request.prompt)?.[0] ?? "";
        return `<edited id="1">\nまず ${marker} を確認します。\n</edited>\n<edited id="2">\n完了しました。3件のテストがすべて通りました。\n</edited>`;
      },
    ]);
    const outcomes = await runEnhanceJobs(jobs, transport);
    expect(calls).toHaveLength(1);
    expect(outcomes).toEqual([
      { status: "done", key: "k1", text: "まず `a.ts` を確認します。", mode: "translate", model: "fake-haiku" },
      { status: "done", key: "k2", text: "完了しました。3件のテストがすべて通りました。", mode: "translate", model: "fake-haiku" },
    ]);
  });

  it("retries a rejected reply once with the reason, then gives up", async () => {
    const english = "The build passed after I updated 2 files and reran the 14 integration tests on the CI runner.";
    const { transport, calls } = fakeTransport([
      () => '<edited id="1">ビルドが通りました。</edited>',
      () => '<edited id="1">2つのファイルを更新し、CI で14件の結合テストを再実行したところ、ビルドが通りました。</edited>',
    ]);
    const outcomes = await runEnhanceJobs([job("k", english)], transport);
    expect(calls).toHaveLength(2);
    expect(calls[1]?.systemPrompt).toContain("numbers missing");
    expect(outcomes[0]?.status).toBe("done");

    const stubborn = fakeTransport([() => '<edited id="1">ビルドが通りました。</edited>', () => "ビルドが通りました。"]);
    const failed = await runEnhanceJobs([job("k", english)], stubborn.transport);
    expect(failed[0]).toMatchObject({ status: "failed", key: "k" });
  });

  it("reports transport errors without retrying", async () => {
    const { transport, calls } = fakeTransport([]);
    const outcomes = await createLlmEnhancer(transport).run([job("k", "Some text that needs translation here.")]);
    expect(calls).toHaveLength(1);
    expect(outcomes[0]).toEqual({ status: "failed", key: "k", reason: "no_answer" });
  });
});

describe("planning", () => {
  const assessment = (recommendation: ReplyAssessment["recommendation"], drift: number): ReplyAssessment => ({
    dominant: "en",
    drift,
    readability: 0,
    findings: [],
    recommendation,
    units: 100,
  });

  it("downgrades rewrites to translations, or nothing, when the user only wants translation", () => {
    const input = { raw: "x", polished: "x", target: "ja" as const, batchKey: "b" };
    expect(planEnhanceJob({ ...input, assessment: assessment("rewrite", 1), strength: "translate" })?.mode).toBe("translate");
    expect(planEnhanceJob({ ...input, assessment: assessment("rewrite", 0), strength: "translate" })).toBeUndefined();
    expect(planEnhanceJob({ ...input, assessment: assessment("rewrite", 0), strength: "rewrite" })?.mode).toBe("rewrite");
    expect(planEnhanceJob({ ...input, assessment: assessment("none", 0), strength: "rewrite" })).toBeUndefined();
  });

  it("builds cache keys the bridge accepts", () => {
    const key = enhanceCacheKey("本文", "ja", "rewrite");
    expect(key).toMatch(/^[0-9a-z:_-]{8,96}$/);
    expect(enhanceCacheKey("本文", "ja", "rewrite")).toBe(key);
    expect(enhanceCacheKey("本文。", "ja", "rewrite")).not.toBe(key);
  });
});

function memoryBackend(run: (jobs: readonly EnhanceJob[]) => Promise<void> = async () => undefined) {
  const saved = new Map<string, CachedEnhancement>();
  const runs: string[][] = [];
  const backend: EnhanceBackend = {
    lookup: async (keys) => new Map(keys.flatMap((key) => (saved.has(key) ? [[key, saved.get(key) as CachedEnhancement] as const] : []))),
    save: async (key, entry) => {
      saved.set(key, entry);
    },
    enhancer: {
      point: "enhance",
      id: "fake",
      label: "fake",
      order: 0,
      run: async (jobs) => {
        runs.push(jobs.map((j) => j.key));
        await run(jobs);
        return jobs.map((j) => ({ status: "done" as const, key: j.key, text: `整形済み:${j.text}`, mode: j.mode, model: "m" }));
      },
    },
  };
  return { backend, saved, runs };
}

const tick = (ms = 5) => new Promise((resolve) => setTimeout(resolve, ms));

describe("enhance store", () => {
  it("runs each reply once, batches by turn, and caches the result", async () => {
    const { backend, saved, runs } = memoryBackend();
    const store = new ReplyEnhanceStore(backend, { batchDelayMs: 1, lookupDelayMs: 1 });
    const notified: string[] = [];
    store.subscribe("a", () => notified.push(store.getSnapshot("a").status));
    store.request(job("a", "A"));
    store.request(job("b", "B"));
    store.request(job("a", "A"));
    await tick(20);
    expect(runs).toEqual([["a", "b"]]);
    expect(store.getSnapshot("a")).toMatchObject({ status: "done", text: "整形済み:A" });
    expect(notified).toEqual(["queued", "running", "done"]);
    expect(saved.get("b")?.text).toBe("整形済み:B");
  });

  it("shows cached results without calling the model", async () => {
    const { backend, saved, runs } = memoryBackend();
    saved.set("c", { text: "保存済み", mode: "translate", lang: "ja", model: "m" });
    const store = new ReplyEnhanceStore(backend, { batchDelayMs: 1, lookupDelayMs: 1 });
    store.lookup(job("c", "C"));
    store.lookup(job("missing", "M"));
    await tick(20);
    expect(store.getSnapshot("c")).toMatchObject({ status: "done", text: "保存済み" });
    expect(store.getSnapshot("missing").status).toBe("idle");
    expect(runs).toEqual([]);
  });

  it("remembers which turns were seen running", () => {
    const store = new ReplyEnhanceStore(memoryBackend().backend);
    expect(store.wasLive("turn")).toBe(false);
    store.markLive("turn");
    expect(store.wasLive("turn")).toBe(true);
  });

  it("does not re-run a failure unless asked to retry", async () => {
    let fail = true;
    const { backend, runs } = memoryBackend(async () => {
      if (fail) throw new Error("timeout");
    });
    const store = new ReplyEnhanceStore(backend, { batchDelayMs: 1, lookupDelayMs: 1 });
    store.request(job("f", "F"));
    await tick(20);
    expect(store.getSnapshot("f").status).toBe("failed");
    store.request(job("f", "F"));
    await tick(20);
    expect(runs).toHaveLength(1);
    fail = false;
    store.request(job("f", "F"), true);
    await tick(20);
    expect(store.getSnapshot("f").status).toBe("done");
  });
});

describe("preface removal and spelled numbers", () => {
  it("drops prefaces but keeps content that merely starts with 以下", () => {
    expect(cleanLlmOutput("以下が翻訳結果です。\n\n本文です。")).toBe("本文です。");
    expect(cleanLlmOutput("以下は書き直した文章です。本文です。")).toBe("本文です。");
    expect(cleanLlmOutput("Sure! Here's the rewritten text:\n\nBody.")).toBe("Body.");
    expect(cleanLlmOutput("以下の3点を修正しました。")).toBe("以下の3点を修正しました。");
    expect(cleanLlmOutput("Here is what changed in the build.")).toBe("Here is what changed in the build.");
  });

  it("accepts small counts spelled out in English", () => {
    const source = "書き込みが失敗したら1回だけ再試行し、2つのファイルを更新します。";
    const output = "If a write fails, it retries once, and it updates two files.";
    expect(validateEnhancement({ source, output, markers: [], mode: "translate", target: "en" })).toEqual([]);
  });
});
