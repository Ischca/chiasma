import { editOutsideCode } from "../inline";
import type { ReplyBlock } from "../types";

const OPEN_RE = /<think>/i;
const CLOSE_RE = /<\/think>/i;
const OPEN_LEN = "<think>".length;
const CLOSE_LEN = "</think>".length;

function isProse(block: ReplyBlock): boolean {
  return block.kind !== "code" && block.kind !== "html";
}

/** Prose the hook may edit; the streaming tail is locked and only shown as is. */
function isEditableProse(block: ReplyBlock): boolean {
  return isProse(block) && !block.locked;
}

/** Whether reasoning starts with no opening tag (the chat template already sent `<think>`). */
function startsInsideReasoning(blocks: readonly ReplyBlock[]): boolean {
  for (const block of blocks) {
    if (!isEditableProse(block)) continue;
    const open = block.text.search(OPEN_RE);
    const close = block.text.search(CLOSE_RE);
    if (close !== -1 && (open === -1 || close < open)) return true;
    if (open !== -1) return false;
  }
  return false;
}

function closesLater(blocks: readonly ReplyBlock[], from: number, rest: string): boolean {
  if (CLOSE_RE.test(rest)) return true;
  return blocks.slice(from + 1).some((block) => isEditableProse(block) && CLOSE_RE.test(block.text));
}

interface ScanState {
  inside: boolean;
}

/** Removes reasoning spans from one block's text, updating whether the next block starts inside one. */
function stripBlockText(blocks: readonly ReplyBlock[], index: number, state: ScanState): string {
  let text = blocks[index]?.text ?? "";
  let kept = "";
  while (text) {
    if (state.inside) {
      const close = text.search(CLOSE_RE);
      if (close === -1) return kept;
      text = text.slice(close + CLOSE_LEN);
      state.inside = false;
      continue;
    }
    const open = text.search(OPEN_RE);
    if (open === -1 || !closesLater(blocks, index, text.slice(open + OPEN_LEN))) return kept + text;
    kept += text.slice(0, open);
    text = text.slice(open + OPEN_LEN);
    state.inside = true;
  }
  return kept;
}

/**
 * Drops leaked `<think>…</think>` reasoning, including code inside it. An
 * opening tag without a closing one is left alone: it may be a reply that is
 * still streaming, or prose that merely mentions the tag.
 */
export function stripReasoningBlocks(blocks: readonly ReplyBlock[]): readonly ReplyBlock[] {
  const hasTag = blocks.some((block) => isEditableProse(block) && (OPEN_RE.test(block.text) || CLOSE_RE.test(block.text)));
  if (!hasTag) return blocks;
  const state: ScanState = { inside: startsInsideReasoning(blocks) };
  const out: ReplyBlock[] = [];
  blocks.forEach((block, index) => {
    if (isProse(block) && block.locked) {
      out.push(block);
      return;
    }
    if (!isProse(block)) {
      if (!state.inside) out.push(block);
      return;
    }
    const text = stripBlockText(blocks, index, state).trim();
    if (text) out.push(text === block.text ? block : { ...block, text });
  });
  return out;
}

const SPECIAL_TOKEN_RE = /<\|[A-Za-z0-9_]+\|>|\[\/?INST\]|<\/?(?:start_of_turn|end_of_turn)>(?:model|user)?|<(?:eos|bos)>/g;
const ANSWER_LABEL_RE = /^([ \t]*)(?:Final Answer|最終回答|最終的な回答)[ \t]*[:：][ \t]*/gim;

/** Removes chat-template tokens and "Final Answer:" labels outside inline code. */
export function stripTemplateTokens(text: string): string {
  return editOutsideCode(text, (plain) => plain.replace(SPECIAL_TOKEN_RE, "").replace(ANSWER_LABEL_RE, "$1"));
}
