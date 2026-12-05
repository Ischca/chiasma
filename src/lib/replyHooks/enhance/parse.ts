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

/**
 * Takes the text inside <edited id="1"> … <edited id="count">. Anything the
 * model wrote outside the tags (a preface, an explanation) is discarded.
 * Undefined unless every id is present.
 */
export function extractEditedReplies(raw: string, count: number): string[] | undefined {
  const replies: string[] = [];
  for (let id = 1; id <= count; id++) {
    const match = new RegExp(`<edited\\s+id=["']?${id}["']?\\s*>([\\s\\S]*?)</edited>`, "i").exec(raw);
    if (match?.[1] === undefined) return undefined;
    replies.push(cleanLlmOutput(match[1]));
  }
  return replies;
}
