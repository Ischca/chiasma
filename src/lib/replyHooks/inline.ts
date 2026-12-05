/**
 * Inline spans that hooks must never edit: code, links, HTML, URLs and file paths.
 * The URL pattern matches `tokenizeInline` in markdownBlocks.ts so the hooks and
 * the renderer agree on where a link ends.
 */
const INLINE_FENCE = "```[^`\\n]*```";
const INLINE_CODE = "``[^`\\n]+``|`[^`\\n]+`";
const IMAGE = "!\\[[^\\]\\n]*\\]\\([^)\\n]*\\)";
const LINK = "\\[[^\\]\\n]*\\]\\([^)\\n]*\\)";
const HTML_TAG = "<\\/?[A-Za-z][^>\\n]*>";
const URL = "https?:\\/\\/[^\\s<>()「」『』【】、。]+";
const PATH = "(?:~|\\.{1,2})?\\/?(?:[\\w@.+-]+\\/)+[\\w@.+-]*(?::\\d+(?::\\d+)?)?";
const FILE =
  "\\b[\\w.-]+\\.(?:tsx?|jsx?|mjs|cjs|rs|py|go|rb|java|kt|swift|md|json|toml|ya?ml|css|scss|html|sh|txt|lock|sql|c|h|cpp|hpp)(?::\\d+(?::\\d+)?)?\\b";

/** Pattern sources, shared with the LLM masking step. */
export const INLINE_PATTERNS = {
  fence: INLINE_FENCE,
  code: INLINE_CODE,
  image: IMAGE,
  link: LINK,
  html: HTML_TAG,
  url: URL,
  path: PATH,
  file: FILE,
} as const;

const PROTECTED_SOURCE = [INLINE_FENCE, INLINE_CODE, IMAGE, LINK, HTML_TAG, URL, PATH, FILE].join("|");

function protectedRegex(): RegExp {
  return new RegExp(PROTECTED_SOURCE, "g");
}

/** Applies `edit` to the text between protected spans and leaves the spans as they are. */
export function editUnprotected(text: string, edit: (plain: string) => string): string {
  let out = "";
  let cursor = 0;
  for (const match of text.matchAll(protectedRegex())) {
    out += edit(text.slice(cursor, match.index)) + match[0];
    cursor = match.index + match[0].length;
  }
  return out + edit(text.slice(cursor));
}

const CODE_ONLY_SOURCE = [INLINE_FENCE, INLINE_CODE].join("|");

/** Like `editUnprotected`, but only inline code is protected (HTML-like tokens stay editable). */
export function editOutsideCode(text: string, edit: (plain: string) => string): string {
  let out = "";
  let cursor = 0;
  for (const match of text.matchAll(new RegExp(CODE_ONLY_SOURCE, "g"))) {
    out += edit(text.slice(cursor, match.index)) + match[0];
    cursor = match.index + match[0].length;
  }
  return out + edit(text.slice(cursor));
}

/** True when the text holds a protected span (used to skip risky line edits). */
export function hasProtectedSpan(text: string): boolean {
  return protectedRegex().test(text);
}

/** Replaces protected spans with same-length filler so string indices stay aligned. */
export function maskProtectedSpans(text: string, filler = "_"): string {
  return text.replace(protectedRegex(), (span: string) => filler.repeat(span.length));
}

function linkLabel(span: string): string {
  return /^\[([^\]]*)\]/.exec(span)?.[1] ?? "";
}

/**
 * Plain prose for language and readability checks: protected spans become a
 * space, links keep their label, and Markdown markers are dropped.
 */
export function proseForAnalysis(text: string): string {
  const withoutSpans = text.replace(protectedRegex(), (span: string) =>
    span.startsWith("[") ? ` ${linkLabel(span)} ` : " "
  );
  return withoutSpans
    .split("\n")
    .map((line) =>
      line
        .replace(/^\s*(?:#{1,6}|>+|[-*+]|\d+[.)]|[•・●◦‣▪])\s*/, "")
        .replace(/\|/g, " ")
        .replace(/\*\*|__|~~/g, "")
    )
    .join("\n");
}
