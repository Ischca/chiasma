import { INLINE_PATTERNS } from "../inline";

/**
 * Before text goes to the LLM, code, links, paths and HTML are swapped for
 * markers such as ⟦C3⟧ so the model cannot translate or "fix" them. Link labels
 * stay translatable; only the target is masked.
 */
export interface MaskedText {
  readonly text: string;
  /** Marker → original text. */
  readonly tokens: ReadonlyMap<string, string>;
}

export interface MarkerCounter {
  next: number;
}

const FENCE_RE = /```[^\n`]*\n?[\s\S]*?```|```[\s\S]*$/g;
const P = INLINE_PATTERNS;
const INLINE_MASK_SOURCE = `(?<code>${P.fence}|${P.code})|(?<image>${P.image})|(?<link>${P.link})|(?<html>${P.html})|(?<url>${P.url})|(?<path>${P.path}|${P.file})`;
const MARKER_RE = /⟦[A-Z]\d+⟧/g;

type MarkerKind = "B" | "C" | "I" | "L" | "H" | "U" | "P";

function inlineKind(groups: Record<string, string | undefined>): MarkerKind {
  if (groups["code"]) return "C";
  if (groups["image"]) return "I";
  if (groups["html"]) return "H";
  return groups["url"] ? "U" : "P";
}

export function maskForLlm(text: string, counter: MarkerCounter = { next: 1 }): MaskedText {
  const tokens = new Map<string, string>();
  const add = (kind: MarkerKind, original: string) => {
    const marker = `⟦${kind}${counter.next++}⟧`;
    tokens.set(marker, original);
    return marker;
  };
  const withoutFences = text.replace(FENCE_RE, (fence: string) => add("B", fence));
  let masked = "";
  let cursor = 0;
  for (const match of withoutFences.matchAll(new RegExp(INLINE_MASK_SOURCE, "g"))) {
    const span = match[0];
    const groups = match.groups ?? {};
    masked += withoutFences.slice(cursor, match.index);
    cursor = match.index + span.length;
    if (groups["link"]) {
      const target = /\]\(([^)]*)\)$/.exec(span)?.[1] ?? "";
      masked += `[${span.slice(1, span.length - target.length - 3)}](${add("L", target)})`;
    } else {
      masked += add(inlineKind(groups), span);
    }
  }
  return { text: masked + withoutFences.slice(cursor), tokens };
}

/** Markers present in `text`, with counts. */
export function countMarkers(text: string): Map<string, number> {
  const counts = new Map<string, number>();
  for (const match of text.matchAll(MARKER_RE)) counts.set(match[0], (counts.get(match[0]) ?? 0) + 1);
  return counts;
}

/** Text with every marker removed (for language and length checks). */
export function withoutMarkers(text: string): string {
  return text.replace(MARKER_RE, " ");
}

/**
 * Models sometimes rewrite ⟦C3⟧ as [C3], 〚C3〛 or ⟦ C3 ⟧. A variant is restored
 * only for markers that are otherwise missing, so literal brackets in the text
 * are left alone.
 */
export function repairMarkers(text: string, tokens: ReadonlyMap<string, string>): string {
  let out = text;
  for (const marker of tokens.keys()) {
    if (out.includes(marker)) continue;
    const id = marker.slice(1, -1);
    const variant = new RegExp(`[⟦〚［\\[]{1,2}\\s*${id}\\s*[⟧〛］\\]]{1,2}`);
    out = out.replace(variant, marker);
  }
  return out;
}

export function unmask(text: string, tokens: ReadonlyMap<string, string>): string {
  return text.replace(MARKER_RE, (marker) => tokens.get(marker) ?? marker);
}
