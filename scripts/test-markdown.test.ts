import { describe, expect, it } from "bun:test";
import {
  parseBlocks,
  splitCodeFences,
  tokenizeInline,
} from "../src/lib/markdownBlocks";

describe("markdownBlocks parser", () => {
  it("groups consecutive lines into a single paragraph and splits on blank lines", () => {
    const blocks = parseBlocks("1行目です。\n2行目です。\n\n次の段落です。");
    expect(blocks).toEqual([
      { type: "paragraph", lines: ["1行目です。", "2行目です。"] },
      { type: "paragraph", lines: ["次の段落です。"] },
    ]);
  });

  it("parses horizontal rules, headings, and multi-line blockquotes", () => {
    const md = [
      "## 見出し",
      "> 引用1行目",
      "> 引用2行目",
      "",
      "---",
      "***",
    ].join("\n");
    const blocks = parseBlocks(md);
    expect(blocks).toEqual([
      { type: "heading", level: 2, text: "見出し" },
      { type: "blockquote", lines: ["引用1行目", "引用2行目"] },
      { type: "hr" },
      { type: "hr" },
    ]);
  });

  it("parses 2-level nested lists, task lists, and ordered list start numbers", () => {
    const md = [
      "- 親A",
      "  - 子A1",
      "    - 子A2",
      "- [x] 完了タスク",
      "  - [ ] 未完了サブタスク",
      "",
      "3. 開始番号3",
      "4. 続く項目",
    ].join("\n");
    const blocks = parseBlocks(md);
    expect(blocks).toEqual([
      {
        type: "list",
        ordered: false,
        start: 1,
        items: [
          {
            text: "親A",
            children: {
              ordered: false,
              start: 1,
              items: [{ text: "子A1" }, { text: "子A2" }],
            },
          },
          {
            text: "完了タスク",
            checked: true,
            children: {
              ordered: false,
              start: 1,
              items: [{ text: "未完了サブタスク", checked: false }],
            },
          },
        ],
      },
      {
        type: "list",
        ordered: true,
        start: 3,
        items: [{ text: "開始番号3" }, { text: "続く項目" }],
      },
    ]);
  });

  it("parses markdown tables with header separator", () => {
    const md = "| 項目 | 値 |\n| --- | --- |\n| A | 1 |";
    const blocks = parseBlocks(md);
    expect(blocks).toEqual([
      { type: "table", head: ["項目", "値"], body: [["A", "1"]] },
    ]);
  });

  it("preserves a2ui, a2ui-action, code fences, and unclosed streaming a2ui blocks", () => {
    const md = [
      "前文",
      "```a2ui",
      '{"beginRendering":{"surfaceId":"s1","root":"r1"}}',
      "```",
      "```a2ui-action",
      '{"name":"ok"}',
      "```",
      "```a2ui",
      '{"surfaceUpdate":{"surfaceId":"s2"',
    ].join("\n");
    const segs = splitCodeFences(md);
    expect(segs.map((s) => (s.type === "code" ? `${s.lang}:${Boolean(s.streaming)}` : "text"))).toEqual([
      "text",
      "a2ui:false",
      "text",
      "a2ui-action:false",
      "text",
      "a2ui:true",
    ]);
  });

  it("tokenizes bold, strike, inline code, explicit links, and autolinks without breaking code", () => {
    const tokens = tokenizeInline(
      "**要点**と~~旧仕様~~、`https://ignored.example`、[公式](https://example.com) と https://example.com/path。"
    );
    expect(tokens).toEqual([
      { type: "bold", value: "要点" },
      { type: "text", value: "と" },
      { type: "strike", value: "旧仕様" },
      { type: "text", value: "、" },
      { type: "code", value: "https://ignored.example" },
      { type: "text", value: "、" },
      { type: "link", label: "公式", href: "https://example.com" },
      { type: "text", value: " と " },
      { type: "autolink", href: "https://example.com/path" },
      { type: "text", value: "。" },
    ]);
  });
});
