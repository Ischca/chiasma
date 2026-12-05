import { isPlainParagraph, withBlockText } from "../document";
import { editUnprotected } from "../inline";
import { getLanguageProfile } from "../languages";
import { splitSentences } from "../languages/sentences";
import type { LanguageProfile } from "../languages/types";
import type { BlockTransformHook, DocumentTransformHook, ReplyBlock, ReplyTransformHook } from "../types";
import { stripReasoningBlocks, stripTemplateTokens } from "./reasoning";

const BOTH_PHASES = ["streaming", "final"] as const;
const PROSE_KINDS = ["paragraph", "list", "heading", "quote", "table"] as const;

const stripArtifactsHook: DocumentTransformHook = {
  point: "transform",
  scope: "document",
  id: "strip-model-artifacts",
  label: "漏れ出た推論タグや特殊トークンを消す",
  order: 10,
  phases: BOTH_PHASES,
  apply(blocks) {
    const stripped = stripReasoningBlocks(blocks);
    let changed = stripped !== blocks;
    const cleaned = stripped.flatMap((block) => {
      if (block.locked) return [block];
      const text = stripTemplateTokens(block.text).trim();
      if (text === block.text) return [block];
      changed = true;
      return text ? [withBlockText(block, text)] : [];
    });
    return changed ? cleaned : blocks;
  },
};

const BULLET_RE = /^(\s*)[•●◦‣▪・][ \t]*(?=[^\s•●◦‣▪・])/;
const PAREN_NUMBER_RE = /^(\s*)(\d{1,3})\)[ \t]+/;

const normalizeBulletsHook: BlockTransformHook = {
  point: "transform",
  scope: "block",
  id: "normalize-bullets",
  label: "行頭の「・」「•」を箇条書きの記号にそろえる",
  order: 20,
  phases: BOTH_PHASES,
  kinds: ["paragraph", "list"],
  apply(text) {
    return text
      .split("\n")
      .map((line) => line.replace(BULLET_RE, "$1- ").replace(PAREN_NUMBER_RE, "$1$2. "))
      .join("\n");
  },
};

const fullwidthAlnumHook: BlockTransformHook = {
  point: "transform",
  scope: "block",
  id: "fullwidth-alnum",
  label: "全角の英数字を半角にする",
  order: 30,
  phases: BOTH_PHASES,
  kinds: PROSE_KINDS,
  apply(text) {
    return editUnprotected(text, (plain) =>
      plain.replace(/[Ａ-Ｚａ-ｚ０-９]/g, (ch) => String.fromCharCode(ch.charCodeAt(0) - 0xfee0))
    );
  },
};

const MIN_REPEAT_LENGTH = 8;

function normalizeForCompare(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

function dropConsecutiveRepeats(pieces: readonly string[]): string[] {
  const kept: string[] = [];
  for (const piece of pieces) {
    const key = normalizeForCompare(piece);
    const prev = kept.at(-1);
    if (prev !== undefined && key.length >= MIN_REPEAT_LENGTH && normalizeForCompare(prev) === key) continue;
    kept.push(piece);
  }
  return kept;
}

const SENTENCE_PIECE_RE = /[^。！？!?.\n]*[。！？!?.]+[」』）)"']*\s*|[^。！？!?.\n]+$/g;

function dedupeLine(line: string): string {
  const pieces = line.match(SENTENCE_PIECE_RE);
  if (!pieces || pieces.join("") !== line) return line;
  return dropConsecutiveRepeats(pieces).join("");
}

function dedupeInside(block: ReplyBlock): ReplyBlock {
  const lines = dropConsecutiveRepeats(block.text.split("\n")).map(dedupeLine);
  return withBlockText(block, lines.join("\n"));
}

/** Local models sometimes loop; drop paragraphs, lines and sentences repeated back to back. */
const dedupeRepeatsHook: DocumentTransformHook = {
  point: "transform",
  scope: "document",
  id: "dedupe-repeats",
  label: "続けて繰り返された文や段落をまとめる",
  order: 70,
  phases: BOTH_PHASES,
  apply(blocks) {
    let changed = false;
    const out: ReplyBlock[] = [];
    for (const block of blocks) {
      const prev = out.at(-1);
      const plain = isPlainParagraph(block);
      const repeated =
        plain && prev !== undefined && isPlainParagraph(prev) && normalizeForCompare(prev.text) === normalizeForCompare(block.text);
      if (repeated && block.text.length >= MIN_REPEAT_LENGTH) {
        changed = true;
        continue;
      }
      const next = plain ? dedupeInside(block) : block;
      changed ||= next !== block;
      out.push(next);
    }
    return changed ? out : blocks;
  },
};

function chunkSentences(sentences: readonly string[], profile: LanguageProfile): string[][] {
  const { chunkLength, maxSentencesPerChunk } = profile.paragraphSplit;
  const chunks: string[][] = [];
  let current: string[] = [];
  let length = 0;
  for (const sentence of sentences) {
    current.push(sentence);
    length += profile.length(sentence);
    if (current.length >= maxSentencesPerChunk || (current.length >= 2 && length >= chunkLength)) {
      chunks.push(current);
      current = [];
      length = 0;
    }
  }
  const last = chunks.at(-1);
  if (current.length === 1 && last && last.length < maxSentencesPerChunk) last.push(...current);
  else if (current.length > 0) chunks.push(current);
  return chunks;
}

function splitParagraph(block: ReplyBlock): readonly ReplyBlock[] {
  if (!block.lang || !isPlainParagraph(block) || block.text.includes("\n")) return [block];
  const profile = getLanguageProfile(block.lang);
  const rule = profile.paragraphSplit;
  if (profile.length(block.text) < rule.minLength) return [block];
  const sentences = splitSentences(block.text, profile);
  if (sentences.length < rule.minSentences) return [block];
  const chunks = chunkSentences(sentences, profile);
  if (chunks.length < 2) return [block];
  return chunks.map((chunk, index) => ({
    ...withBlockText(block, chunk.join(profile.sentenceJoiner)),
    sep: index === chunks.length - 1 ? block.sep : "\n\n",
  }));
}

/** Splits long running paragraphs every 2–3 sentences, by each language's limits. */
const splitLongParagraphsHook: DocumentTransformHook = {
  point: "transform",
  scope: "document",
  id: "split-long-paragraphs",
  label: "長い段落を2〜3文ごとに分ける",
  order: 80,
  phases: ["final"],
  apply(blocks) {
    const out = blocks.flatMap(splitParagraph);
    return out.length === blocks.length ? blocks : out;
  },
};

const collapseBlankLinesHook: DocumentTransformHook = {
  point: "transform",
  scope: "document",
  id: "collapse-blank-lines",
  label: "続いた空行を1行にする",
  order: 90,
  phases: BOTH_PHASES,
  apply(blocks) {
    const out = blocks.map((block) => (/\n[ \t]*\n[ \t]*\n/.test(block.sep) ? { ...block, sep: "\n\n" } : block));
    return out.some((block, index) => block !== blocks[index]) ? out : blocks;
  },
};

/** Language-independent transforms. Language-specific ones live in each language profile. */
export const COMMON_TRANSFORM_HOOKS: readonly ReplyTransformHook[] = [
  stripArtifactsHook,
  normalizeBulletsHook,
  fullwidthAlnumHook,
  dedupeRepeatsHook,
  splitLongParagraphsHook,
  collapseBlankLinesHook,
];
