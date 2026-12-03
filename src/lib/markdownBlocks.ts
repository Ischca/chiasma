export type MarkdownSegment =
  | { type: "text"; content: string }
  | { type: "code"; lang: string; content: string; streaming?: boolean | undefined };

export type InlineToken =
  | { type: "text"; value: string }
  | { type: "bold"; value: string }
  | { type: "italic"; value: string }
  | { type: "strike"; value: string }
  | { type: "code"; value: string }
  | { type: "link"; label: string; href: string }
  | { type: "autolink"; href: string }
  | {
      type: "image";
      alt: string;
      src: string;
      width?: number | undefined;
      height?: number | undefined;
      linkHref?: string | undefined;
      standaloneAsset?: boolean | undefined;
    };

export type ListItem = {
  text: string;
  checked?: boolean | undefined;
  children?: ListGroup | undefined;
};

export type ListGroup = {
  ordered: boolean;
  start: number;
  items: ListItem[];
};

export type MarkdownBlock =
  | { type: "paragraph"; lines: string[] }
  | { type: "heading"; level: 1 | 2 | 3; text: string }
  | { type: "blockquote"; lines: string[] }
  | { type: "hr" }
  | { type: "list"; ordered: boolean; start: number; items: ListItem[] }
  | { type: "table"; head: string[] | null; body: string[][] };

export function splitCodeFences(input: string): MarkdownSegment[] {
  const segments: MarkdownSegment[] = [];
  const fenceRe = /```([^\n`]*)\n?([\s\S]*?)```/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = fenceRe.exec(input)) !== null) {
    if (match.index > lastIndex) {
      segments.push({ type: "text", content: input.slice(lastIndex, match.index) });
    }
    segments.push({
      type: "code",
      lang: (match[1] ?? "").trim().toLowerCase(),
      content: (match[2] ?? "").replace(/\n$/, ""),
    });
    lastIndex = match.index + match[0].length;
  }
  if (lastIndex < input.length) {
    pushRemainingSegment(segments, input.slice(lastIndex));
  }
  return segments;
}

function pushRemainingSegment(segments: MarkdownSegment[], tail: string): void {
  const openMatch = /```(a2ui|json\s+a2ui)\n([\s\S]*)$/i.exec(tail);
  if (openMatch) {
    if (openMatch.index > 0) {
      segments.push({ type: "text", content: tail.slice(0, openMatch.index) });
    }
    segments.push({
      type: "code",
      lang: "a2ui",
      content: openMatch[2] ?? "",
      streaming: true,
    });
    return;
  }
  segments.push({ type: "text", content: tail });
}

function trimTrailingUrlPunctuation(rawUrl: string): { url: string; trailing: string } {
  const m = rawUrl.match(/^(.*?)([.,;:!?]+)$/);
  if (!m) {
    return { url: rawUrl, trailing: "" };
  }
  return { url: m[1] ?? rawUrl, trailing: m[2] ?? "" };
}

const INLINE_WRAPPERS: readonly {
  marker: string;
  type: "code" | "bold" | "strike" | "italic";
}[] = [
  { marker: "`", type: "code" },
  { marker: "**", type: "bold" },
  { marker: "~~", type: "strike" },
  { marker: "*", type: "italic" },
];

function classifyAutoLink(tok: string): InlineToken[] {
  const { url, trailing } = trimTrailingUrlPunctuation(tok);
  if (!url) return [{ type: "text", value: tok }];
  return trailing
    ? [{ type: "autolink", href: url }, { type: "text", value: trailing }]
    : [{ type: "autolink", href: url }];
}

const USER_ATTACHMENT_URL_RE =
  /^https:\/\/github\.com\/(?:user-attachments\/assets\/[^\s<>]+|[^/\s]+\/[^/\s]+\/assets\/\d+\/[^\s<>]+)$/;

function isHttpUrl(raw: string): boolean {
  return raw.startsWith("https://") || raw.startsWith("http://");
}

function parsePositiveIntAttr(raw: string | undefined): number | undefined {
  if (!raw) return undefined;
  const n = Number.parseInt(raw, 10);
  return Number.isFinite(n) && n > 0 ? n : undefined;
}

const ALLOWED_IMG_ATTRS = new Set(["src", "alt", "width", "height"]);

function extractHtmlImgAttrs(tag: string): Record<string, string> {
  const attrs: Record<string, string> = {};
  const attrRe = /(\w+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>/]+))/g;
  let m: RegExpExecArray | null;
  while ((m = attrRe.exec(tag)) !== null) {
    const key = (m[1] ?? "").toLowerCase();
    if (ALLOWED_IMG_ATTRS.has(key)) {
      attrs[key] = m[2] ?? m[3] ?? m[4] ?? "";
    }
  }
  return attrs;
}

function parseHtmlImgTag(tag: string): InlineToken[] {
  const attrs = extractHtmlImgAttrs(tag);
  const src = (attrs["src"] ?? "").trim();
  if (!isHttpUrl(src)) {
    return [];
  }
  const width = parsePositiveIntAttr(attrs["width"]);
  const height = parsePositiveIntAttr(attrs["height"]);
  return [
    {
      type: "image",
      alt: attrs["alt"] ?? "",
      src,
      ...(width !== undefined ? { width } : {}),
      ...(height !== undefined ? { height } : {}),
    },
  ];
}

function classifyBracketToken(tok: string): InlineToken[] {
  const linkedImg = tok.match(/^\[!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)\]\(([^)\s]+)\)$/);
  if (linkedImg) {
    const alt = linkedImg[1] ?? "";
    const src = (linkedImg[2] ?? "").trim();
    const linkHref = (linkedImg[3] ?? "").trim();
    if (!isHttpUrl(src)) {
      return isHttpUrl(linkHref) ? [{ type: "link", label: alt || linkHref, href: linkHref }] : [];
    }
    return [
      {
        type: "image",
        alt,
        src,
        ...(isHttpUrl(linkHref) ? { linkHref } : {}),
      },
    ];
  }
  const lm = tok.match(/^\[([^\]]+)\]\(([^)]+)\)$/);
  return lm
    ? [{ type: "link", label: lm[1] ?? "", href: (lm[2] ?? "").trim() }]
    : [{ type: "text", value: tok }];
}

function classifyInlineToken(tok: string): InlineToken[] {
  for (const w of INLINE_WRAPPERS) {
    if (tok.startsWith(w.marker) && tok.endsWith(w.marker)) {
      return [{ type: w.type, value: tok.slice(w.marker.length, -w.marker.length) }];
    }
  }
  if (tok.startsWith("![")) {
    const imgMatch = tok.match(/^!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)$/);
    if (!imgMatch) return [{ type: "text", value: tok }];
    const src = (imgMatch[2] ?? "").trim();
    return isHttpUrl(src) ? [{ type: "image", alt: imgMatch[1] ?? "", src }] : [];
  }
  if (tok.toLowerCase().startsWith("<img")) {
    return parseHtmlImgTag(tok);
  }
  if (tok.startsWith("[")) {
    return classifyBracketToken(tok);
  }
  if (isHttpUrl(tok)) {
    return classifyAutoLink(tok);
  }
  return [{ type: "text", value: tok }];
}

export function tokenizeInline(line: string): InlineToken[] {
  const trimmed = line.trim();
  if (USER_ATTACHMENT_URL_RE.test(trimmed)) {
    return [{ type: "image", alt: "", src: trimmed, standaloneAsset: true }];
  }
  const tokens: InlineToken[] = [];
  const tokenRe =
    /(`[^`]+`|\[!\[[^\]]*\]\([^)]+\)\]\([^)]+\)|!\[[^\]]*\]\([^)]+\)|<img\b[^>]*\/?>|\[[^\]]+\]\([^)]+\)|\*\*[^*]+\*\*|~~[^~]+~~|\*[^*]+\*|https?:\/\/[^\s<>()「」『』【】、。]+)/gi;
  let cursor = 0;
  let match: RegExpExecArray | null;
  while ((match = tokenRe.exec(line)) !== null) {
    if (match.index > cursor) {
      tokens.push({ type: "text", value: line.slice(cursor, match.index) });
    }
    tokens.push(...classifyInlineToken(match[0]));
    cursor = match.index + match[0].length;
  }
  if (cursor < line.length) {
    tokens.push({ type: "text", value: line.slice(cursor) });
  }
  return tokens;
}

type ParserState = {
  blocks: MarkdownBlock[];
  paragraphLines: string[];
  blockquoteLines: string[];
  list: ListGroup | null;
  tableRows: string[][];
  tableHasHeader: boolean;
};

function createParserState(): ParserState {
  return {
    blocks: [],
    paragraphLines: [],
    blockquoteLines: [],
    list: null,
    tableRows: [],
    tableHasHeader: false,
  };
}

function flushParagraph(state: ParserState): void {
  if (state.paragraphLines.length === 0) return;
  state.blocks.push({ type: "paragraph", lines: state.paragraphLines });
  state.paragraphLines = [];
}

function flushBlockquote(state: ParserState): void {
  if (state.blockquoteLines.length === 0) return;
  state.blocks.push({ type: "blockquote", lines: state.blockquoteLines });
  state.blockquoteLines = [];
}

function flushList(state: ParserState): void {
  if (!state.list || state.list.items.length === 0) {
    state.list = null;
    return;
  }
  state.blocks.push({
    type: "list",
    ordered: state.list.ordered,
    start: state.list.start,
    items: state.list.items,
  });
  state.list = null;
}

function splitTableRow(row: string): string[] {
  return row
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((cell) => cell.trim());
}

function flushTable(state: ParserState): void {
  if (state.tableRows.length === 0) return;
  const head = state.tableHasHeader ? (state.tableRows[0] ?? null) : null;
  const body = state.tableHasHeader ? state.tableRows.slice(1) : state.tableRows;
  state.blocks.push({ type: "table", head, body });
  state.tableRows = [];
  state.tableHasHeader = false;
}

function flushAll(state: ParserState): void {
  flushParagraph(state);
  flushBlockquote(state);
  flushList(state);
  flushTable(state);
}

function parseTaskMarker(rawText: string): { text: string; checked?: boolean | undefined } {
  const m = rawText.match(/^\[( |x|X)\]\s+(.*)$/);
  if (!m) return { text: rawText };
  return {
    text: m[2] ?? "",
    checked: (m[1] ?? "").toLowerCase() === "x",
  };
}

function parseListLine(line: string): {
  indent: number;
  ordered: boolean;
  start: number;
  item: ListItem;
} | null {
  const expanded = line.replace(/\t/g, "  ");
  const m = expanded.match(/^( *)(?:([-*])|(\d+)\.)\s+(.*)$/);
  if (!m) return null;
  const indent = (m[1] ?? "").length;
  const ordered = m[3] !== undefined;
  const start = ordered ? Number.parseInt(m[3] ?? "1", 10) : 1;
  const { text, checked } = parseTaskMarker(m[4] ?? "");
  return {
    indent,
    ordered,
    start: Number.isNaN(start) ? 1 : start,
    item: checked !== undefined ? { text, checked } : { text },
  };
}

function appendNestedListItem(
  list: ListGroup,
  parsed: { ordered: boolean; start: number; item: ListItem }
): boolean {
  const parent = list.items[list.items.length - 1];
  if (!parent) return false;
  if (!parent.children || parent.children.ordered !== parsed.ordered) {
    parent.children = { ordered: parsed.ordered, start: parsed.start, items: [] };
  }
  parent.children.items.push(parsed.item);
  return true;
}

function tryConsumeListLine(state: ParserState, line: string): boolean {
  const parsed = parseListLine(line);
  if (!parsed) return false;

  flushParagraph(state);
  flushBlockquote(state);
  flushTable(state);

  if (parsed.indent >= 2 && state.list && state.list.items.length > 0) {
    if (appendNestedListItem(state.list, parsed)) return true;
  }

  if (!state.list || state.list.ordered !== parsed.ordered) {
    flushList(state);
    state.list = { ordered: parsed.ordered, start: parsed.start, items: [] };
  }
  state.list.items.push(parsed.item);
  return true;
}

function tryConsumeHeading(state: ParserState, trimmed: string): boolean {
  const m = trimmed.match(/^(#{1,3})\s+(.*)$/);
  if (!m) return false;
  flushAll(state);
  const hashes = (m[1] ?? "#").length;
  const level: 1 | 2 | 3 = hashes === 1 ? 1 : hashes === 2 ? 2 : 3;
  state.blocks.push({ type: "heading", level, text: m[2] ?? "" });
  return true;
}

function tryConsumeTableLine(state: ParserState, trimmed: string): boolean {
  if (!/^\|.*\|$/.test(trimmed)) return false;
  flushParagraph(state);
  flushBlockquote(state);
  flushList(state);
  if (/^\|(\s*:?-+:?\s*\|)+$/.test(trimmed)) {
    if (state.tableRows.length === 1) state.tableHasHeader = true;
    return true;
  }
  state.tableRows.push(splitTableRow(trimmed));
  return true;
}

export function parseBlocks(content: string): MarkdownBlock[] {
  const state = createParserState();
  const lines = content.split("\n");

  for (const line of lines) {
    const trimmed = line.trim();
    if (trimmed === "") {
      flushAll(state);
      continue;
    }
    if (tryConsumeTableLine(state, trimmed)) continue;
    flushTable(state);

    if (/^(?:-{3,}|\*{3,})$/.test(trimmed)) {
      flushAll(state);
      state.blocks.push({ type: "hr" });
      continue;
    }
    if (tryConsumeHeading(state, trimmed)) continue;

    const bqMatch = trimmed.match(/^>\s?(.*)$/);
    if (bqMatch) {
      flushParagraph(state);
      flushList(state);
      state.blockquoteLines.push(bqMatch[1] ?? "");
      continue;
    }
    flushBlockquote(state);

    if (tryConsumeListLine(state, line)) continue;
    flushList(state);

    state.paragraphLines.push(line);
  }

  flushAll(state);
  return state.blocks;
}
