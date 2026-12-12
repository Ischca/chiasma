import { hasOpenLinkedPr } from "./sessionCompletion";
import {
  isSessionDone,
  isSessionRunning,
  resolveManagedStatusForSession,
  resolveStopReason,
  type SessionStatusInput,
} from "./sessionStatus";
import type {
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
} from "../types/kanban";

/** 起動直後の復元・同期が落ち着くのを待ってから、最初の片付けを行う。 */
export const WORKTREE_RECLAIM_STARTUP_DELAY_MS = 30 * 1000;
/** アプリを開いている間、終わったセッションのワークツリーを片付けに行く間隔。 */
export const WORKTREE_RECLAIM_INTERVAL_MS = 15 * 60 * 1000;
/** 完了していないセッションでも、この期間更新がなければワークツリーを片付ける。 */
export const WORKTREE_RECLAIM_IDLE_MS = 7 * 24 * 60 * 60 * 1000;

const SESSION_WORKTREES_SEGMENT = "/.worktrees/";

export type WorktreeReclaimReason = "archived" | "done" | "idle";

export interface WorktreeReclaimTarget {
  sessionId: string;
  worktreePath: string;
  reason: WorktreeReclaimReason;
}

export interface WorktreeReclaimInput {
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  capsules: CompressedSessionCapsuleItem[];
  managedRunStates?: Record<string, string> | undefined;
  /** 表示中・ストリーム中など、今まさに使われているセッション。 */
  protectedSessionIds: ReadonlySet<string>;
  now: number;
}

type LiveSession = (QuickStandaloneSession | EpicSubItem) & SessionStatusInput;

function sessionWorktreePath(path: string | undefined): string | null {
  const trimmed = path?.trim().replace(/\/+$/, "") ?? "";
  return trimmed.includes(SESSION_WORKTREES_SEGMENT) ? trimmed : null;
}

function isPinned(session: LiveSession): boolean {
  return "pinned" in session && session.pinned === true;
}

function withManagedRunStatus(session: LiveSession, input: WorktreeReclaimInput): LiveSession {
  const managedStatus = resolveManagedStatusForSession(session.id, input.managedRunStates);
  return managedStatus === undefined ? session : { ...session, managedStatus };
}

/** コンフリクトや承認待ちなど、人の対応を待って止まっている。 */
function awaitsHuman(session: LiveSession): boolean {
  return (
    resolveStopReason(session) !== "none" ||
    session.health === "needs_decision" ||
    session.status === "needs_decision"
  );
}

function isIdleSince(session: LiveSession, now: number): boolean {
  const lastActive = session.updatedAtRank ?? session.createdAtRank ?? 0;
  return lastActive > 0 && now - lastActive >= WORKTREE_RECLAIM_IDLE_MS;
}

/**
 * 開いたままのセッションのワークツリーを片付けてよい理由。使われている・使われうるなら null。
 * 開いた PR があるセッションは、PR 自動対応がコンフリクトを直す前にワークツリーへ base を取り込むので残す。
 */
function classifyLiveSession(session: LiveSession, input: WorktreeReclaimInput): WorktreeReclaimReason | null {
  if (input.protectedSessionIds.has(session.id) || isPinned(session) || hasOpenLinkedPr(session)) return null;
  const status = withManagedRunStatus(session, input);
  if (isSessionRunning(status) || status.streamPid !== undefined) return null;
  if (isSessionDone(status)) return "done";
  if (awaitsHuman(status)) return null;
  return isIdleSince(status, input.now) ? "idle" : null;
}

function capsuleWorktrees(capsule: CompressedSessionCapsuleItem): Array<{ sessionId: string; path: string | undefined }> {
  if (capsule.kind === "epic") {
    return (capsule.originalEpic?.items ?? []).map((item) => ({ sessionId: item.id, path: item.worktreePath }));
  }
  return [{ sessionId: capsule.sessionId, path: capsule.worktreePath }];
}

/**
 * 片付けを依頼するワークツリー。アーカイブ済み・完了・長く使われていないセッションのものに限り、
 * 開いたままのほかのセッションがまだ使うワークツリーは含めない。未コミットや未 push の確認はブリッジが行う。
 */
export function collectWorktreeReclaimTargets(input: WorktreeReclaimInput): WorktreeReclaimTarget[] {
  const candidates = new Map<string, WorktreeReclaimTarget>();
  const stillNeeded = new Set<string>();
  const live: LiveSession[] = [...input.quickSessions, ...input.epics.flatMap((epic) => epic.items)];
  for (const session of live) {
    const worktreePath = sessionWorktreePath(session.worktreePath);
    if (worktreePath === null) continue;
    const reason = classifyLiveSession(session, input);
    if (reason === null) stillNeeded.add(worktreePath);
    else if (!candidates.has(worktreePath)) candidates.set(worktreePath, { sessionId: session.id, worktreePath, reason });
  }
  for (const capsule of input.capsules) {
    for (const { sessionId, path } of capsuleWorktrees(capsule)) {
      const worktreePath = sessionWorktreePath(path);
      if (worktreePath === null || candidates.has(worktreePath)) continue;
      candidates.set(worktreePath, { sessionId, worktreePath, reason: "archived" });
    }
  }
  return [...candidates.values()].filter((target) => !stillNeeded.has(target.worktreePath));
}

export function buildWorktreeReclaimRequest(targets: WorktreeReclaimTarget[]): {
  targets: Array<{ session_id: string; worktree_path: string }>;
} {
  return {
    targets: targets.map((target) => ({ session_id: target.sessionId, worktree_path: target.worktreePath })),
  };
}
