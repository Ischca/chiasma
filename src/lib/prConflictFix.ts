import { BRIDGE_BASE_URL, apiFetch } from "./api";
import { buildConflictPrompt, buildPrAutopilotQueuedEntry } from "./prAutopilot";
import { resolvePrAutopilotEffectiveMode } from "./prAutopilotGuards";
import { formatSessionRefLabel, type LinkedSessionTarget } from "./sessionLinkDisplay";
import { readJsonRecord } from "./workspaceGuards";
import type {
  EpicGroup,
  EpicSubItem,
  GitHubPrDetail,
  QuickStandaloneSession,
  SessionLogEntry,
} from "../types/kanban";

export type ConflictFixSession = EpicSubItem | QuickStandaloneSession;

export type SendPrConflictFixResult =
  | {
      ok: true;
      target: LinkedSessionTarget;
      sessionLabel: string;
      queuedWhileRunning: boolean;
    }
  | {
      ok: false;
      error: string;
      errorDetail?: string | undefined;
    };

export interface FetchBaseResult {
  ok: boolean;
  error?: string | undefined;
}

export type PostPrWatchBridgeFn = (
  path: string,
  payload: Record<string, unknown>
) => Promise<Record<string, unknown> | null>;

async function defaultPostPrWatchBridge(
  path: string,
  payload: Record<string, unknown>
): Promise<Record<string, unknown> | null> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    return await readJsonRecord(res);
  } catch {
    return null;
  }
}

export async function fetchBaseForConflictFix(params: {
  repoPath: string;
  worktreePath: string | undefined;
  baseBranch: string;
  postBridge?: PostPrWatchBridgeFn | undefined;
}): Promise<FetchBaseResult> {
  const post = params.postBridge ?? defaultPostPrWatchBridge;
  const data = await post("/api/session/pr-watch/fetch-base", {
    repo_path: params.repoPath,
    worktree_path: params.worktreePath,
    base_branch: params.baseBranch,
  });
  if (data?.["status"] === "ok") {
    return { ok: true };
  }
  const error =
    data && typeof data["error"] === "string"
      ? data["error"]
      : "ブリッジの呼び出しに失敗しました";
  return { ok: false, error };
}

export function isPrConflictFixPrompt(content: string, prNumber: number): boolean {
  return content.startsWith(`PR #${prNumber}（`) && content.includes("と競合しています。");
}

function findLastStartedUserEntry(logs: readonly SessionLogEntry[]): SessionLogEntry | undefined {
  for (let i = logs.length - 1; i >= 0; i--) {
    const entry = logs[i];
    if (entry && entry.role === "user" && !entry.queuedTurn && !entry.cancelledBeforeStart) {
      return entry;
    }
  }
  return undefined;
}

export function hasActiveConflictFixForPr(
  session: Pick<ConflictFixSession, "sessionLogs">,
  prNumber: number,
  isRunning: boolean
): boolean {
  const logs = session.sessionLogs ?? [];
  if (logs.some((e) => e.role === "user" && Boolean(e.queuedTurn) && isPrConflictFixPrompt(e.content, prNumber))) {
    return true;
  }
  if (!isRunning) return false;
  const lastStarted = findLastStartedUserEntry(logs);
  return lastStarted ? isPrConflictFixPrompt(lastStarted.content, prNumber) : false;
}

export function resolveConflictFixPushMode(session: ConflictFixSession): "chiasma" | "agent" {
  const mode = resolvePrAutopilotEffectiveMode(session);
  return mode === "auto_fix" || mode === "auto_fix_merge" ? "chiasma" : "agent";
}

export function validateSessionForPrConflictFix(params: {
  session: ConflictFixSession | undefined;
  pr: Pick<GitHubPrDetail, "number" | "headRefName">;
  isRunning: boolean;
}): { ok: true } | { ok: false; error: string } {
  const { session, pr, isRunning } = params;
  if (!session) {
    return { ok: false, error: "送信先のセッションが見つかりません。" };
  }
  if (!session.worktreePath?.trim()) {
    return { ok: false, error: "セッションに worktree がないため送信できません。" };
  }
  if (!session.worktreeBranch.trim() || session.worktreeBranch !== pr.headRefName) {
    const current = session.worktreeBranch.trim() || "未設定";
    return {
      ok: false,
      error: `worktree のブランチ（${current}）が PR の head ブランチ（${pr.headRefName}）と一致しないため送信できません。`,
    };
  }
  if (hasActiveConflictFixForPr(session, pr.number, isRunning)) {
    return {
      ok: false,
      error: `PR #${pr.number} のコンフリクト解消指示はすでに待機中または実行中です。`,
    };
  }
  return { ok: true };
}

export function buildManualConflictFixEntries(params: {
  session: ConflictFixSession;
  pr: Pick<GitHubPrDetail, "number" | "url" | "baseRefName" | "headRefName">;
  nowMs: number;
}): SessionLogEntry[] {
  const pushMode = resolveConflictFixPushMode(params.session);
  const prompt = buildConflictPrompt(params.pr, {
    pushMode,
    headRefName: params.pr.headRefName,
  });
  return buildPrAutopilotQueuedEntry({
    session: params.session,
    prompt,
    auditNote: `[PR操作] PR #${params.pr.number}（${params.pr.url}）のコンフリクト解消を指示します`,
    nowMs: params.nowMs,
  });
}

export function applyManualConflictFixToSession<T extends ConflictFixSession>(params: {
  session: T;
  pr: Pick<GitHubPrDetail, "number" | "url" | "baseRefName" | "headRefName" | "commits">;
  isRunning: boolean;
  nowMs: number;
}): T {
  const { session, pr, isRunning, nowMs } = params;
  if (hasActiveConflictFixForPr(session, pr.number, isRunning)) {
    return session;
  }
  const entries = buildManualConflictFixEntries({ session, pr, nowMs });
  const nextLogs = [...(session.sessionLogs ?? []), ...entries];
  const pushMode = resolveConflictFixPushMode(session);
  const latestOid = pr.commits.length > 0 ? pr.commits[pr.commits.length - 1]?.oid : undefined;

  if (
    pushMode === "chiasma" &&
    session.prAutopilot &&
    !session.prAutopilot.state.lastAction &&
    latestOid
  ) {
    return {
      ...session,
      sessionLogs: nextLogs,
      prAutopilot: {
        mode: session.prAutopilot.mode,
        state: {
          ...session.prAutopilot.state,
          lastAction: { kind: "enqueue_fix", trigger: "conflict", headSha: latestOid, at: nowMs },
          status: "コンフリクトを手動解消中",
        },
      },
    };
  }

  return { ...session, sessionLogs: nextLogs };
}

export function resolveTargetSessionInfo(params: {
  epics: readonly EpicGroup[];
  quickSessions: readonly QuickStandaloneSession[];
  target: LinkedSessionTarget;
  fallbackRepoPath: string;
}): {
  session: ConflictFixSession | undefined;
  repoPath: string;
  sessionLabel: string;
} {
  const { epics, quickSessions, target, fallbackRepoPath } = params;
  if (target.kind === "quick") {
    const qs = quickSessions.find((q) => q.id === target.quickId);
    return {
      session: qs,
      repoPath: qs?.repoPath || fallbackRepoPath,
      sessionLabel: qs ? formatSessionRefLabel({ target, title: qs.title }) : "Quick セッション",
    };
  }
  const epic = epics.find((ep) => ep.id === target.epicId);
  const item = epic?.items.find((it) => it.id === target.itemId);
  return {
    session: item,
    repoPath: item?.repoPath || epic?.repoPath || fallbackRepoPath,
    sessionLabel:
      epic && item
        ? formatSessionRefLabel({ target, title: item.title, epicName: epic.name })
        : "Epic セッション",
  };
}

export function patchSessionWithManualConflictFix(params: {
  target: LinkedSessionTarget;
  pr: Pick<GitHubPrDetail, "number" | "url" | "baseRefName" | "headRefName" | "commits">;
  isRunning: boolean;
  nowMs: number;
  setQuickSessions: (updater: (prev: QuickStandaloneSession[]) => QuickStandaloneSession[]) => void;
  setEpics: (updater: (prev: EpicGroup[]) => EpicGroup[]) => void;
}): void {
  const { target, pr, isRunning, nowMs, setQuickSessions, setEpics } = params;
  if (target.kind === "quick") {
    setQuickSessions((prev) =>
      prev.map((qs) =>
        qs.id === target.quickId
          ? applyManualConflictFixToSession({ session: qs, pr, isRunning, nowMs })
          : qs
      )
    );
    return;
  }
  setEpics((prev) =>
    prev.map((ep) =>
      ep.id === target.epicId
        ? {
            ...ep,
            items: ep.items.map((it) =>
              it.id === target.itemId
                ? applyManualConflictFixToSession({ session: it, pr, isRunning, nowMs })
                : it
            ),
          }
        : ep
    )
  );
}
