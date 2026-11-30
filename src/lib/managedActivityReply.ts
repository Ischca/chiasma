function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function findMatchingBraceEnd(message: string, start: number): number {
  let depth = 0;
  // Ignore braces in quoted strings and stop at the end of this object.
  for (const token of message.slice(start).matchAll(/"(?:[^"\\]|\\[\s\S])*"|[{}]/g)) {
    if (token[0] === "{") {
      depth++;
      continue;
    }
    if (token[0] === "}" && --depth === 0) {
      return start + token.index + 1;
    }
  }
  return -1;
}

interface ControlBlockInput {
  message: string;
  start: number;
  end: number;
  before: string;
  controlKey: string;
  fenced: boolean;
}

function tryParseControlBlock({
  message,
  start,
  end,
  before,
  controlKey,
  fenced,
}: ControlBlockInput) {
  try {
    const result: unknown = JSON.parse(message.slice(start, end));
    if (!isRecord(result) || !Object.hasOwn(result, controlKey)) {
      return undefined;
    }
    const rawAfter = fenced
      ? message.slice(end).replace(/^\s*```(?=\s|$)/, "")
      : message.slice(end);
    return {
      before,
      control: result,
      summary: typeof result["summary"] === "string" ? result["summary"].trim() : "",
      after: rawAfter.trim(),
    };
  } catch {
    // An incomplete JSON string can temporarily contain an apparent closing brace.
    return undefined;
  }
}

function isPendingControlFragment(
  body: string,
  controlKey: string,
  isLive: boolean,
  fenced: boolean
): boolean {
  const firstKey = /^\{\s*"([^"]*)"/.exec(body)?.[1];
  if (firstKey === controlKey || firstKey === "summary") return true;
  return isLive && (fenced || /^\{\s*"?[^"\n]*$/.test(body));
}

export function activityReply(message: string, controlKey: string, isLive: boolean) {
  const candidates = message.matchAll(/(?:^|\n)[ \t]*```json[^\S\n]*(?:\n|$)|\{/gi);
  for (const candidate of candidates) {
    const fenced = candidate[0].includes("```");
    const start = fenced
      ? message.indexOf("{", candidate.index + candidate[0].length)
      : candidate.index;
    const before = message.slice(0, candidate.index).trim();
    if (start === -1) {
      if (isLive) return { before };
      continue;
    }
    const end = findMatchingBraceEnd(message, start);
    if (end !== -1) {
      const parsed = tryParseControlBlock({ message, start, end, before, controlKey, fenced });
      if (parsed) return parsed;
      continue;
    }
    if (isPendingControlFragment(message.slice(start), controlKey, isLive, fenced)) {
      return { before };
    }
  }
  return { before: message };
}
