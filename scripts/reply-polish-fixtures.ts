import type { LanguageCode, ReplyRecommendation } from "../src/lib/replyHooks/types";

/**
 * Replies that models actually produce, each with the decision the reply hooks
 * should make. Shared by the unit tests (decisions) and
 * scripts/eval-reply-polish.ts (live LLM quality).
 */
export interface ReplyPolishFixture {
  readonly id: string;
  readonly note: string;
  readonly target: LanguageCode;
  readonly expected: ReplyRecommendation;
  readonly text: string;
}

export const REPLY_POLISH_FIXTURES: readonly ReplyPolishFixture[] = [
  {
    id: "en-progress-note",
    note: "Opus の途中経過が英語に切り替わった",
    target: "ja",
    expected: "translate",
    text: "Let me check how `useStickToBottom` reacts to height changes before touching the timeline.",
  },
  {
    id: "en-final-summary",
    note: "Opus の最終報告が英語に切り替わった（コード・パス・数字・リンクを含む）",
    target: "ja",
    expected: "translate",
    text: [
      "I've finished the refactor of the settings loader. The root cause was that `mergeGlobalSettings` dropped nested objects when the primary file was empty, so the composer state reverted to defaults after every restart.",
      "",
      "Changes:",
      "- `src/lib/globalSettings.ts`: keep nested objects when merging",
      "- `scripts/test-global.test.ts`: added 3 regression tests",
      "",
      "All 151 tests pass, and the bundle is 1,204 KB. See [the CI run](https://github.com/example/repo/actions/runs/42) for details.",
    ].join("\n"),
  },
  {
    id: "en-numbered-options",
    note: "番号付きの選択肢（番号と順序を保つ必要がある）",
    target: "ja",
    expected: "translate",
    text: [
      "There are three ways to fix the flaky test:",
      "",
      "1. Increase the timeout to 30 seconds.",
      "2. Mock the network call in `fetchIssues`.",
      "3. Retry the request up to 2 times.",
      "",
      "I recommend option 2 because it removes the dependency on GitHub. Which one should I take?",
    ].join("\n"),
  },
  {
    id: "en-table",
    note: "比較表を含む英語の応答",
    target: "ja",
    expected: "translate",
    text: [
      "Here is how the two approaches compare:",
      "",
      "| Approach | Cost | Risk |",
      "|---|---|---|",
      "| Static rules | None | Low |",
      "| Lightweight model | One call per turn | Medium |",
      "",
      "I suggest starting with static rules.",
    ].join("\n"),
  },
  {
    id: "zh-switch",
    note: "Qwen 系が中国語に切り替わった",
    target: "ja",
    expected: "translate",
    text: "我已经更新了构建脚本，现在会在打包之前运行类型检查。失败的测试是由过期的快照引起的，我已经重新生成了快照。所有 151 个测试都通过了。",
  },
  {
    id: "ja-wall",
    note: "読点でつないだ長文の壁",
    target: "ja",
    expected: "rewrite",
    text: "この変更では設定画面の構成を見直して、ユーザーが迷わずに目的の項目にたどり着けるように、項目の並び順とグループ分けを整理し、さらに説明文も短くして、全体として読みやすくなるように調整しましたが、一部の項目はまだ古い名前のまま残っているので、次の変更で直す予定です。また、保存のタイミングについても見直しを行い、入力のたびに保存していたものを、一定時間入力がなかったときにまとめて保存するように変えたため、保存の回数が減って動作が軽くなりましたが、保存される前にアプリを閉じると直前の変更が失われる可能性があるので、閉じるときに必ず保存するように修正を加えました。",
  },
  {
    id: "en-rambling-loop",
    note: "ローカル LLM 風：英語で冗長に繰り返す",
    target: "ja",
    expected: "rewrite",
    text: [
      "Okay, so I looked into the issue and it seems like the problem is that the configuration file is being written by two different processes at the same time, which causes the file to become corrupted, and when the app starts again it cannot read the file, so all the settings are lost and the user has to set everything up again from scratch, which is obviously not a good experience for anyone.",
      "",
      "So basically the configuration file is being written by two processes at the same time. So basically the configuration file is being written by two processes at the same time.",
      "",
      "To fix this, I think we should make the writes happen one after another instead of at the same time, and we should also retry the write if it fails for some reason, and maybe we should also keep a backup of the previous file so that if something goes wrong we can restore it, which would make the whole thing much more robust in practice.",
    ].join("\n"),
  },
  {
    id: "local-broken-ja",
    note: "ローカル LLM 風：推論タグ・文字間の空白・繰り返し（静的処理で直る）",
    target: "ja",
    expected: "none",
    text: [
      "<think>ユーザーは保存の不具合を知りたい。</think>",
      "",
      "保存 が 失敗 する 原因 は 、 設定 ファイル の 書き込み が 競合 して いる こと です 。保存 が 失敗 する 原因 は 、 設定 ファイル の 書き込み が 競合 して いる こと です 。",
      "",
      "・対策１：書き込みを直列化する",
      "・対策２：失敗したら再試行する",
      "",
      "最終的には,この２つで解決します.<|im_end|>",
    ].join("\n"),
  },
  {
    id: "ja-good",
    note: "整った日本語（何もしない）",
    target: "ja",
    expected: "none",
    text: "## 結論\n保存の不具合は直りました。原因は、設定ファイルへの書き込みが競合していたことです。\n\n- `src/lib/globalSettings.ts:120` で書き込みを直列化しました\n- 失敗したときは1回だけ再試行します\n\n次は PR を作成します。",
  },
  {
    id: "ja-with-english-terms",
    note: "英語の用語やエラーメッセージを含む日本語（翻訳しない）",
    target: "ja",
    expected: "none",
    text: "`bun test` を実行したところ、`TypeError: Cannot read properties of undefined` で落ちました。原因は Worktree の初期化前に `useStickToBottom` が呼ばれていたことです。PR の CI も同じ理由で失敗していたので、修正後に再実行します。",
  },
  {
    id: "en-target-ja-reply",
    note: "英語で書くユーザーに日本語で返した",
    target: "en",
    expected: "translate",
    text: "保存の不具合は直りました。原因は、設定ファイルへの書き込みが競合していたことです。書き込みを直列化し、失敗したときは1回だけ再試行するようにしました。",
  },
  {
    id: "ko-target-en-reply",
    note: "韓国語で書くユーザーに英語で返した",
    target: "ko",
    expected: "translate",
    text: "The save bug is fixed. The settings file was written by two processes at once, so I serialized the writes and added a single retry on failure.",
  },
];
