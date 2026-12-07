import type { SessionLogEntry } from "../types/kanban";

interface TurnSpan {
  turnId: string;
  userIdx: number;
  nextUserIdx: number;
}

function isSupersededTurnFailure(
  log: SessionLogEntry,
  index: number,
  span: TurnSpan
): boolean {
  if (log.eventKind !== "turn_failed") return false;
  if (log.turnId === span.turnId) return true;
  return log.turnId === undefined && span.userIdx >= 0 && index > span.userIdx && index < span.nextUserIdx;
}

function findNextUserIndex(logs: readonly SessionLogEntry[], userIdx: number): number {
  if (userIdx < 0) return logs.length;
  for (let i = userIdx + 1; i < logs.length; i++) {
    if (logs[i]?.role === "user") return i;
  }
  return logs.length;
}

function appendUntrackedRunLog(
  source: readonly SessionLogEntry[],
  entry: SessionLogEntry
): SessionLogEntry[] {
  const last = source[source.length - 1];
  const replacesDuplicateTail =
    entry.eventKind === "turn_failed" &&
    last?.eventKind === "turn_failed" &&
    last.turnId === undefined &&
    last.content === entry.content;
  return replacesDuplicateTail ? [...source.slice(0, -1), entry] : [...source, entry];
}

/**
 * Appends a Direct run start (`tool_call`) or pre-launch failure (`turn_failed`)
 * entry to `sessionLogs` while:
 * 1. Clearing `queuedTurn` on the target user entry.
 * 2. Removing superseded `turn_failed` entries on the same turn so repeated
 *    retries do not stack duplicate `-fail-` entries or leave stale error cards
 *    after a retry succeeds.
 */
export function applyDirectRunLogEntry(
  logs: SessionLogEntry[] | undefined,
  entry: SessionLogEntry,
  turnId?: string
): SessionLogEntry[] {
  const source = logs ?? [];
  if (!turnId) return appendUntrackedRunLog(source, entry);

  const userIdx = source.findIndex((log) => log.id === turnId);
  const span: TurnSpan = {
    turnId,
    userIdx,
    nextUserIdx: findNextUserIndex(source, userIdx),
  };
  const next: SessionLogEntry[] = [];
  for (let i = 0; i < source.length; i++) {
    const log = source[i];
    if (!log || isSupersededTurnFailure(log, i, span)) continue;
    next.push(log.queuedTurn && log.id === turnId ? { ...log, queuedTurn: undefined } : log);
  }
  next.push(entry);
  return next;
}
