const WRAPPING_FENCE_RE = /^```(?:markdown|md|text)?[ \t]*\n([\s\S]*?)\n```\s*$/i;
const PREAMBLE_RE =
  /^(?:here(?:'s| is)[^\n]{0,80}|sure[^\n]{0,60}|(?:rewritten|translated|edited)[^\n]{0,40}|[^\n]{0,30}(?:翻訳|書き直|整え|修正)[^\n]{0,30})[:：]\s*\n+/i;

/** Strips the wrappers small models like to add: a surrounding code fence or a "Here is…:" line. */
export function cleanLlmOutput(raw: string): string {
  let text = raw.trim();
  const fenced = WRAPPING_FENCE_RE.exec(text);
  // Unwrap only when the inside holds no other fence; a reply may itself be one code block.
  if (fenced?.[1] !== undefined && !fenced[1].includes("```")) text = fenced[1].trim();
  return text.replace(PREAMBLE_RE, "").trim();
}

const SECTION_HEADER_RE = /^[ \t]*[⟦[]{1,2}\s*§\s*(\d+)\s*[⟧\]]{1,2}[ \t]*$/gm;

/** Splits batched output on ⟦§n⟧ headers; undefined unless exactly sections 1..count appear in order. */
export function splitSections(text: string, count: number): string[] | undefined {
  const headers = [...text.matchAll(SECTION_HEADER_RE)];
  if (headers.length !== count) return undefined;
  const sections: string[] = [];
  for (const [index, header] of headers.entries()) {
    if (Number(header[1]) !== index + 1) return undefined;
    const start = header.index + header[0].length;
    const end = headers[index + 1]?.index ?? text.length;
    sections.push(text.slice(start, end).trim());
  }
  return sections;
}
