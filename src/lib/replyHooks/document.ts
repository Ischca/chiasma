import { proseForAnalysis } from "./inline";
import { classifySentence, splitSentencesGeneric } from "./languages/script";
import type { LanguageCode, ReplyBlock, ReplyBlockKind, ReplyDocument, ReplyPhase } from "./types";

/** Same fence pattern as `splitCodeFences`, so hooks and the renderer agree on code. */
const FENCE_RE = /```[^\n`]*\n?[\s\S]*?```/g;
const BLANK_LINE_RUN_RE = /\n[ \t]*\n(?:[ \t]*\n)*/g;
const LIST_LINE_RE = /^\s*(?:[-*+]|\d+[.)]|[•・●◦‣▪])(?:\s|$)|^\s*[•・●◦‣▪]/;

interface Span {
  readonly start: number;
  readonly end: number;
}

function findCodeSpans(text: string): Span[] {
  const spans: Span[] = [];
  let lastEnd = 0;
  for (const match of text.matchAll(FENCE_RE)) {
    spans.push({ start: match.index, end: match.index + match[0].length });
    lastEnd = match.index + match[0].length;
  }
  const unclosed = text.indexOf("```", lastEnd);
  if (unclosed !== -1) spans.push({ start: unclosed, end: text.length });
  return spans;
}

export function classifyBlock(text: string): ReplyBlockKind {
  const first = (text.split("\n", 1)[0] ?? "").trimStart();
  if (/^#{1,6}\s/.test(first)) return "heading";
  if (first.startsWith("|")) return "table";
  if (first.startsWith(">")) return "quote";
  if (LIST_LINE_RE.test(first)) return "list";
  // Leaked reasoning tags look like HTML but are prose for the artifact hook to strip.
  if (/^<\/?think>/i.test(first)) return "paragraph";
  if (/^<\/?[A-Za-z][^>]*>/.test(first)) return "html";
  return "paragraph";
}

export function isListLine(line: string): boolean {
  return LIST_LINE_RE.test(line);
}

/** Dominant language of a piece of prose, weighted by sentence size. */
export function detectProseLanguage(text: string): LanguageCode | undefined {
  const weights = new Map<LanguageCode, number>();
  for (const sentence of splitSentencesGeneric(proseForAnalysis(text))) {
    const { lang, weight } = classifySentence(sentence);
    if (lang === "unknown" || lang === "ambiguous") continue;
    weights.set(lang, (weights.get(lang) ?? 0) + weight);
  }
  let best: LanguageCode | undefined;
  let bestWeight = 0;
  for (const [lang, weight] of weights) {
    if (weight > bestWeight) {
      best = lang;
      bestWeight = weight;
    }
  }
  return best;
}

function makeBlock(text: string, sep: string, kind: ReplyBlockKind): ReplyBlock {
  const prose = kind !== "code" && kind !== "html";
  return {
    kind,
    text,
    sep,
    locked: !prose,
    lang: prose ? detectProseLanguage(text) : undefined,
  };
}

function splitProseSegment(segment: string): Array<{ text: string; sep: string }> {
  const pieces: Array<{ text: string; sep: string }> = [];
  let cursor = 0;
  for (const match of segment.matchAll(BLANK_LINE_RUN_RE)) {
    pieces.push({ text: segment.slice(cursor, match.index), sep: match[0] });
    cursor = match.index + match[0].length;
  }
  pieces.push({ text: segment.slice(cursor), sep: "" });
  return pieces.map(({ text, sep }) => {
    const body = text.replace(/\s+$/, "");
    return { text: body, sep: text.slice(body.length) + sep };
  });
}

class DocumentBuilder {
  lead = "";
  readonly blocks: ReplyBlock[] = [];

  /** Whitespace goes to the previous block's separator (or the document lead). */
  pushWhitespace(ws: string): void {
    if (!ws) return;
    const last = this.blocks.at(-1);
    if (last) {
      this.blocks[this.blocks.length - 1] = { ...last, sep: last.sep + ws };
    } else {
      this.lead += ws;
    }
  }

  pushProse(segment: string): void {
    const lead = /^\s*/.exec(segment)?.[0] ?? "";
    this.pushWhitespace(lead);
    const body = segment.slice(lead.length);
    if (!body) return;
    for (const piece of splitProseSegment(body)) {
      if (piece.text) {
        this.blocks.push(makeBlock(piece.text, piece.sep, classifyBlock(piece.text)));
      } else {
        this.pushWhitespace(piece.sep);
      }
    }
  }

  pushCode(raw: string): void {
    this.blocks.push(makeBlock(raw, "", "code"));
  }
}

function lockStreamingTail(blocks: ReplyBlock[]): void {
  const last = blocks.at(-1);
  if (!last || last.locked || /\n[ \t]*\n/.test(last.sep)) return;
  blocks[blocks.length - 1] = { ...last, locked: true };
}

/**
 * Splits a reply into blocks separated by blank lines, with fenced code kept
 * whole. While streaming, the last unfinished block is locked so hooks never
 * rewrite text that is still being written.
 */
export function parseReplyDocument(text: string, phase: ReplyPhase): ReplyDocument {
  const builder = new DocumentBuilder();
  let cursor = 0;
  for (const span of findCodeSpans(text)) {
    builder.pushProse(text.slice(cursor, span.start));
    builder.pushCode(text.slice(span.start, span.end));
    cursor = span.end;
  }
  builder.pushProse(text.slice(cursor));
  if (phase === "streaming") lockStreamingTail(builder.blocks);
  return { lead: builder.lead, blocks: builder.blocks };
}

export function serializeReplyDocument(doc: ReplyDocument): string {
  return doc.lead + doc.blocks.map((block) => block.text + block.sep).join("");
}

/** Returns a copy of `block` with new text; the kind and language are re-derived. */
export function withBlockText(block: ReplyBlock, text: string): ReplyBlock {
  if (text === block.text) return block;
  const kind = classifyBlock(text);
  return { ...block, text, kind, lang: detectProseLanguage(text) ?? block.lang };
}

/** A paragraph block with no list, heading, table or quote lines inside it. */
export function isPlainParagraph(block: ReplyBlock): boolean {
  if (block.kind !== "paragraph" || block.locked) return false;
  return block.text.split("\n").every((line) => !isListLine(line) && !/^\s*(?:#{1,6}\s|>|\|)/.test(line));
}
