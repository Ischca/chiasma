const WRAPPING_FENCE_RE = /^```(?:markdown|md|text)?[ \t]*\n([\s\S]*?)\n```\s*$/i;
/**
 * Prefaces that describe the output instead of being part of it. Deliberately
 * narrow: 「以下の3点を修正しました。」 is content and must survive.
 */
const PREAMBLE_RES: readonly RegExp[] = [
  /^(?:sure|okay|ok)[!,.]?\s*(?=here)/i,
  /^here(?:'s| is| are)\s+(?:the|your|a)?\s*(?:translat|rewrit|edit|revis|polish)\w*[^\n]{0,60}?[.:]\s*/i,
  /^(?:translation|rewritten(?: text)?|edited(?: text)?)\s*[:：]\s*/i,
  /^以下(?:が|は)(?:その)?(?:翻訳|書き直|整形|修正)(?:した|し|後の)?(?:結果|文章|文|テキスト|版)?(?:です|になります)[。:：]?\s*/,
  /^(?:翻訳|書き直し|整形)(?:結果|後|した文章)?\s*[:：]\s*/,
];

/** Strips the wrappers small models like to add: a surrounding code fence or a "Here is…:" line. */
export function cleanLlmOutput(raw: string): string {
  let text = raw.trim();
  const fenced = WRAPPING_FENCE_RE.exec(text);
  // Unwrap only when the inside holds no other fence; a reply may itself be one code block.
  if (fenced?.[1] !== undefined && !fenced[1].includes("```")) text = fenced[1].trim();
  for (const preamble of PREAMBLE_RES) text = text.replace(preamble, "");
  return text.trim();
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
