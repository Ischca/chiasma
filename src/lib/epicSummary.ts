import { resolveManagedStatusForSession, resolveSessionBadge, resolveSubItemStage } from "./sessionStatus";
import type { EpicGroup, QuickStandaloneSession, SessionLogEntry } from "../types/kanban";

export interface EpicStatusCounts {
  total: number;
  running: number;
  needsInput: number;
  authRequired: number;
  approvalWait: number;
  errorOrBlocked: number;
  inReview: number;
  done: number;
  todo: number;
}

export interface EpicAggregateSummary {
  counts: EpicStatusCounts;
  summaryLines: string[];
  remainingSummary: string;
}

/**
 * Extracts only the latest turn's logs (from the last non-queued user message onward)
 * and caps the UTF-8 string length to `maxBytes` (default 8192).
 */
export function extractRecentTurnLogs(
  logs?: SessionLogEntry[],
  maxBytes = 8192
): string {
  if (!logs || logs.length === 0) return "";
  let startIdx = 0;
  for (let i = logs.length - 1; i >= 0; i--) {
    const entry = logs[i];
    if (entry && entry.role === "user" && !entry.queuedTurn && !entry.cancelledBeforeStart) {
      startIdx = i;
      break;
    }
  }
  const joined = logs
    .slice(startIdx)
    .map((entry) => {
      const prefix = entry.role === "user" ? "[User]" : entry.isError ? "[Error]" : "[Assistant]";
      return `${prefix} ${entry.content}`;
    })
    .filter((line) => line.trim().length > 0)
    .join("\n");
  if (joined.length <= maxBytes) return joined;
  return joined.slice(joined.length - maxBytes);
}

export interface SessionSummaryInputSnapshot {
  title: string;
  recentLogs: string;
  additions: number;
  deletions: number;
}

export function extractSessionSummaryInput(params: {
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  sessionId: string;
  epicId?: string | undefined;
  fallbackTitle: string;
  liveAdd?: number | undefined;
  liveDel?: number | undefined;
}): SessionSummaryInputSnapshot {
  const targetSession = params.epicId
    ? params.epics.find((e) => e.id === params.epicId)?.items.find((i) => i.id === params.sessionId)
    : params.quickSessions.find((q) => q.id === params.sessionId);
  return {
    title: targetSession?.title || params.fallbackTitle,
    recentLogs: extractRecentTurnLogs(targetSession?.sessionLogs),
    additions: params.liveAdd ?? targetSession?.additions ?? 0,
    deletions: params.liveDel ?? targetSession?.deletions ?? 0,
  };
}

function countEpicStatuses(
  epic: EpicGroup,
  managedRunStates?: Record<string, string>
): EpicStatusCounts {
  const counts: EpicStatusCounts = {
    total: epic.items.length,
    running: 0,
    needsInput: 0,
    authRequired: 0,
    approvalWait: 0,
    errorOrBlocked: 0,
    inReview: 0,
    done: 0,
    todo: 0,
  };
  for (const item of epic.items) {
    const stage = resolveSubItemStage(item);
    if (stage === "done") {
      counts.done += 1;
    } else if (stage === "todo") {
      counts.todo += 1;
    } else {
      const badge = resolveSessionBadge({
        ...item,
        stage,
        needsHuman: item.needsHuman,
        managedStatus: resolveManagedStatusForSession(item.id, managedRunStates),
      });
      if (badge.isRunning) counts.running += 1;
      else if (badge.stopReason === "approval_wait") counts.approvalWait += 1;
      else if (badge.stopReason === "needs_input") counts.needsInput += 1;
      else if (badge.stopReason === "auth_required") counts.authRequired += 1;
      else if (badge.isAttention) counts.errorOrBlocked += 1;
      else counts.inReview += 1;
    }
  }
  return counts;
}

/**
 * Deterministically aggregates all session states within an Epic into 1-3 concise lines,
 * placing attention-requiring items first.
 */
export function summarizeEpicStatuses(
  epic: EpicGroup,
  managedRunStates?: Record<string, string>
): EpicAggregateSummary {
  const counts = countEpicStatuses(epic, managedRunStates);
  if (counts.total === 0) {
    return {
      counts,
      summaryLines: ["セッションはまだありません"],
      remainingSummary: "セッションはまだありません",
    };
  }
  const lines: string[] = [];
  const attentionParts = [
    counts.approvalWait > 0 ? `承認待ち ${counts.approvalWait}件` : "",
    counts.needsInput > 0 ? `返答待ち ${counts.needsInput}件` : "",
    counts.authRequired > 0 ? `認証待ち ${counts.authRequired}件` : "",
    counts.errorOrBlocked > 0 ? `エラー・停止 ${counts.errorOrBlocked}件` : "",
  ].filter(Boolean);
  if (attentionParts.length > 0) lines.push(`要対応: ${attentionParts.join(" · ")}`);

  const activeParts = [
    counts.running > 0 ? `自走中 ${counts.running}件` : "",
    counts.inReview > 0 ? `レビュー可 ${counts.inReview}件` : "",
  ].filter(Boolean);
  if (activeParts.length > 0) lines.push(`進行: ${activeParts.join(" · ")}`);

  const baseParts = [`完了 ${counts.done}/${counts.total}件`];
  if (counts.todo > 0) baseParts.push(`未着手 ${counts.todo}件`);
  lines.push(baseParts.join(" · "));

  const summaryLines = lines.slice(0, 3);
  return {
    counts,
    summaryLines,
    remainingSummary: summaryLines.join(" / "),
  };
}
