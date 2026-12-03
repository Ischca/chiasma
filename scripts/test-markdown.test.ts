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

  it("tokenizes markdown images, linked images, table cell images, HTML img tags, and standalone user-attachments", () => {
    const md = "| 修正前 | 修正後 |\n| --- | --- |\n| ![修正前](https://github.com/user-attachments/assets/aaa-111) | [![修正後](https://github.com/user-attachments/assets/bbb-222)](https://example.com/full) |";
    const blocks = parseBlocks(md);
    expect(blocks).toEqual([
      {
        type: "table",
        head: ["修正前", "修正後"],
        body: [[
          "![修正前](https://github.com/user-attachments/assets/aaa-111)",
          "[![修正後](https://github.com/user-attachments/assets/bbb-222)](https://example.com/full)",
        ]],
      },
    ]);
    const cell0 = tokenizeInline(
      "![修正前](https://github.com/user-attachments/assets/aaa-111)"
    );
    expect(cell0).toEqual([
      { type: "image", alt: "修正前", src: "https://github.com/user-attachments/assets/aaa-111" },
    ]);
    const cell1 = tokenizeInline(
      "[![修正後](https://github.com/user-attachments/assets/bbb-222)](https://example.com/full)"
    );
    expect(cell1).toEqual([
      {
        type: "image",
        alt: "修正後",
        src: "https://github.com/user-attachments/assets/bbb-222",
        linkHref: "https://example.com/full",
      },
    ]);

    const htmlTokens = tokenizeInline(
      '<img width="420" height="240" alt="スクリーンショット" onclick="evil()" src="https://github.com/user-attachments/assets/ccc-333" class="x" />'
    );
    expect(htmlTokens).toEqual([
      {
        type: "image",
        alt: "スクリーンショット",
        src: "https://github.com/user-attachments/assets/ccc-333",
        width: 420,
        height: 240,
      },
    ]);

    // Non-http(s) src must be excluded
    expect(tokenizeInline("![bad](javascript:void)")).toEqual([]);
    expect(tokenizeInline('<img src="data:image/png;base64,AAAA" alt="x">')).toEqual([]);

    // Standalone 1-line user-attachments URL
    expect(
      tokenizeInline("  https://github.com/user-attachments/assets/ddd-444  ")
    ).toEqual([
      {
        type: "image",
        alt: "",
        src: "https://github.com/user-attachments/assets/ddd-444",
        standaloneAsset: true,
      },
    ]);
  });
});
