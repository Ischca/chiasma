import {
  computeEpicStageFromItems,
  resolveSubItemPlacement,
  resolveSubItemStage,
  type KanbanBoardLane,
} from "./sessionStatus";
import { normalizeSessionLinks } from "./sessionLinks";
import { asString, isAgentKind, isJsonRecord } from "./workspaceGuards";
import type {
  AgentKind,
  EpicBoardEntry,
  EpicBoardSlot,
  EpicGroup,
  EpicSubItem,
  WorkStage,
} from "../types/kanban";

export function parseBackendBoardEntries(rawEntries: unknown, fallbackRev: number): EpicBoardEntry[] {
  if (!Array.isArray(rawEntries)) return [];
  const result: EpicBoardEntry[] = [];
  for (const e of rawEntries) {
    if (!isJsonRecord(e) || typeof e["key"] !== "string" || typeof e["summary"] !== "string") continue;
    const slot: EpicBoardSlot =
      e["slot"] === "intent" || e["slot"] === "contract" || e["slot"] === "decision"
        ? e["slot"]
        : "decision";
    result.push({
      key: asString(e["key"]),
      slot,
      summary: asString(e["summary"]),
      updatedBy: asString(e["updated_by"] ?? e["updatedBy"], "agent"),
      rev: typeof e["rev"] === "number" ? e["rev"] : fallbackRev,
    });
  }
  return result;
}

export function mapMcpColumnToStage(column: string): WorkStage {
  if (column === "done") return "done";
  if (column === "in_review") return "in_review";
  if (column === "in_progress") return "in_progress";
  return "todo";
}

function applyMoveCardMutation(
  epics: EpicGroup[],
  cardId: string,
  column: string
): EpicGroup[] {
  const stage = mapMcpColumnToStage(column);
  return epics.map((ep) => {
    if (!ep.items.some((i) => i.id === cardId)) return ep;
    return {
      ...ep,
      updatedAtRank: Date.now(),
      items: ep.items.map((it) =>
        it.id === cardId
          ? {
              ...it,
              stage,
              health: stage === "done" ? "merged_unreleased" : "ready_for_review",
              updatedAtRank: Date.now(),
            }
          : it
      ),
    };
  });
}

function applyToggleSubtaskMutation(
  epics: EpicGroup[],
  cardId: string,
  subtaskId: string,
  completed: boolean
): EpicGroup[] {
  return epics.map((ep) => {
    if (!ep.items.some((i) => i.id === cardId)) return ep;
    const summary = completed
      ? `サブタスク完了 (${subtaskId})`
      : `サブタスク再オープン (${subtaskId})`;
    return {
      ...ep,
      updatedAtRank: Date.now(),
      items: ep.items.map((it) =>
        it.id === cardId ? { ...it, stateSummary: summary, updatedAtRank: Date.now() } : it
      ),
    };
  });
}

function applySpawnedSubagentMutation(
  epics: EpicGroup[],
  mutation: Record<string, unknown>,
  activeEpicId: string,
  repoName: string
): EpicGroup[] {
  const sessionId = asString(mutation["sessionId"]);
  if (!sessionId) return epics;
  const parentId = asString(mutation["parentSessionId"]);
  const worktreePath = asString(mutation["worktreePath"]);
  const targetEp =
    epics.find((ep) => ep.items.some((it) => it.id === parentId)) ??
    epics.find((ep) => ep.id === activeEpicId);
  if (!targetEp) return epics;
  const alreadyExists = targetEp.items.some(
    (it) => it.id === sessionId || (worktreePath && it.worktreePath === worktreePath)
  );
  if (alreadyExists) return epics;
  const rawAgent = mutation["agent"];
  const assignedAgent: AgentKind = isAgentKind(rawAgent) ? rawAgent : "claude_code";
  const prompt = asString(mutation["prompt"]);
  const newItem: EpicSubItem = {
    id: sessionId,
    prOrIssueCode: "#sub",
    title: asString(mutation["title"], "Subagent Task"),
    repo: repoName || "workspace",
    stage: "in_progress",
    stateSummary: "サブエージェント稼働中",
    nextActionText: "進捗確認",
    health: "running_in_worktree",
    worktreeBranch: asString(mutation["branch"], targetEp.epicBranch),
    worktreePath: worktreePath || undefined,
    additions: 0,
    deletions: 0,
    assignedAgent,
    modelId: typeof mutation["model"] === "string" ? mutation["model"] : undefined,
    updatedAtRank: Date.now(),
    createdAtRank: Date.now(),
    dateGroup: "今日",
    pulseDigest: {
      conclusionLines: prompt ? [prompt.slice(0, 120)] : ["サブエージェントを起動しました"],
      blockerReason: "サブエージェント稼働中",
      options: [],
    },
  };
  return epics.map((ep) =>
    ep.id === targetEp.id
      ? { ...ep, updatedAtRank: Date.now(), items: [...ep.items, newItem] }
      : ep
  );
}

export function applyMcpBoardMutations(
  epics: EpicGroup[],
  mutations: unknown[],
  activeEpicId: string,
  repoName: string
): EpicGroup[] {
  let next = epics;
  for (const raw of mutations) {
    if (!isJsonRecord(raw)) continue;
    const kind = raw["kind"];
    if (kind === "move_card") {
      const cardId = asString(raw["cardId"]);
      const column = asString(raw["column"]);
      if (cardId && column) next = applyMoveCardMutation(next, cardId, column);
    } else if (kind === "toggle_subtask") {
      const cardId = asString(raw["cardId"]);
      const subtaskId = asString(raw["subtaskId"]);
      const completed = raw["completed"] === true;
      if (cardId && subtaskId) next = applyToggleSubtaskMutation(next, cardId, subtaskId, completed);
    } else if (kind === "spawned_subagent") {
      next = applySpawnedSubagentMutation(next, raw, activeEpicId, repoName);
    }
  }
  return next;
}

function hasUnresolvedApproval(item: EpicSubItem): boolean {
  return Boolean(item.pendingApproval && !item.pendingApproval.resolved);
}

function hasBlockingGitHealth(health: EpicSubItem["health"]): boolean {
  return health === "draft_conflict" || health === "draft_ci_failed";
}

function nextHealthForReview(
  currentStage: WorkStage,
  existing: EpicSubItem
): { health: EpicSubItem["health"]; stateSummary: string; clearNeedsHuman: boolean } {
  if (hasUnresolvedApproval(existing) || hasBlockingGitHealth(existing.health)) {
    return { health: existing.health, stateSummary: existing.stateSummary, clearNeedsHuman: false };
  }
  const enteringReview =
    currentStage === "todo" ||
    currentStage === "done" ||
    existing.health === "running_in_worktree" ||
    existing.health === "needs_decision" ||
    Boolean(existing.needsHuman);
  return {
    health: enteringReview ? "ready_for_review" : existing.health,
    stateSummary: existing.stateSummary,
    clearNeedsHuman: true,
  };
}

function nextHealthForStage(
  currentStage: WorkStage,
  existing: EpicSubItem,
  targetStage: WorkStage
): { health: EpicSubItem["health"]; stateSummary: string; clearNeedsHuman: boolean } {
  if (targetStage === "done") {
    return {
      health: "merged_unreleased",
      stateSummary: existing.stateSummary,
      clearNeedsHuman: true,
    };
  }
  if (targetStage === "in_review") {
    return nextHealthForReview(currentStage, existing);
  }
  if (targetStage === "in_progress" && currentStage !== "in_progress") {
    return {
      health: existing.streamPid ? "running_in_worktree" : "ready_for_review",
      stateSummary: existing.streamPid ? existing.stateSummary : "Worktree準備完了",
      clearNeedsHuman: false,
    };
  }
  return { health: existing.health, stateSummary: existing.stateSummary, clearNeedsHuman: false };
}

export function computeNextEpicItemState(
  existing: EpicSubItem,
  targetStage: WorkStage
): EpicSubItem {
  const currentStage: WorkStage = resolveSubItemStage(existing);
  const { health, stateSummary, clearNeedsHuman } = nextHealthForStage(
    currentStage,
    existing,
    targetStage
  );
  return {
    ...existing,
    stage: targetStage,
    health,
    stateSummary,
    ...(clearNeedsHuman
      ? {
          needsHuman: undefined,
          needsHumanAt: undefined,
          pulseDigest: {
            ...existing.pulseDigest,
            blockerReason:
              existing.health === "needs_decision" || existing.needsHuman
                ? ""
                : existing.pulseDigest.blockerReason,
          },
        }
      : {}),
    updatedAtRank: Date.now(),
  };
}

const LANE_LABELS: Record<KanbanBoardLane, string> = {
  todo: "未着手",
  in_progress: "実装中",
  attention: "要対応",
  in_review: "PR・検証中",
  done: "完了",
};

export interface KanbanDropEvaluation {
  accepted: boolean;
  updatedItem?: EpicSubItem | undefined;
  resultingLane: KanbanBoardLane;
  toastMessage: string;
}

export function evaluateKanbanDrop(params: {
  existing: EpicSubItem;
  targetLane: KanbanBoardLane;
  managedStatus?: string | undefined;
}): KanbanDropEvaluation {
  const { existing, targetLane, managedStatus } = params;
  const currentPlacement = resolveSubItemPlacement(existing, managedStatus);
  if (targetLane === "attention") {
    return {
      accepted: false,
      resultingLane: currentPlacement.lane,
      toastMessage: `「要対応」レーンへは直接移動できません（「${existing.title}」は「${LANE_LABELS[currentPlacement.lane]}」に表示されます）`,
    };
  }
  const updatedItem = computeNextEpicItemState(existing, targetLane);
  const nextPlacement = resolveSubItemPlacement(updatedItem, managedStatus);
  if (nextPlacement.lane !== targetLane) {
    return {
      accepted: false,
      resultingLane: nextPlacement.lane,
      toastMessage: `「${existing.title}」は${nextPlacement.badge.badgeText}のため「${LANE_LABELS[nextPlacement.lane]}」に表示されます`,
    };
  }
  const stageChanged = currentPlacement.lane !== nextPlacement.lane;
  return {
    accepted: true,
    updatedItem,
    resultingLane: nextPlacement.lane,
    toastMessage: stageChanged ? `✓ 「${existing.title}」を「${LANE_LABELS[targetLane]}」へ移動しました` : "",
  };
}

export function mergeBackendBoardIntoEpic(
  ep: EpicGroup,
  opts: {
    epicId: string;
    backendRev: number;
    backendIntent: string;
    backendEntries: EpicBoardEntry[];
  }
): EpicGroup {
  if (ep.id !== opts.epicId) return ep;
  const existing = ep.sharedBoard;
  const localRev = existing ? existing.rev : 0;
  if (existing && opts.backendRev < localRev) return ep;
  const fallbackIntent = existing ? existing.intent : ep.mentalContextSnapshot.headline;
  const fallbackEntries = existing ? existing.entries : [];
  const entries = opts.backendEntries.length > 0 || opts.backendRev > 0 ? opts.backendEntries : fallbackEntries;
  return {
    ...ep,
    sharedBoard: {
      rev: Math.max(localRev, opts.backendRev),
      intent: opts.backendIntent || fallbackIntent || ep.name,
      entries,
    },
  };
}

export function resolveBundleTargetUi(
  options: { stayOnOverview?: boolean | undefined; targetStage?: WorkStage | undefined } | undefined,
  wasFocused: boolean,
  quickId: string
): { stay: boolean; subItemId: string | null; mode: "focus_card" | "table" } {
  const stay = Boolean(options?.stayOnOverview);
  return {
    stay,
    subItemId: !stay && wasFocused ? quickId : null,
    mode: wasFocused ? "focus_card" : "table",
  };
}

export function applyBundledSubItemToEpics(
  epics: EpicGroup[],
  opts: {
    targetEpicId: string;
    nextRev: number;
    newCode: string;
    quickTitle: string;
    bundledContract: EpicBoardEntry;
    newSubItem: EpicSubItem;
    getEffectiveEpicBoard: (ep: EpicGroup) => import("../types/kanban").EpicSharedBoard;
  }
): EpicGroup[] {
  return epics.map((ep) => {
    if (ep.id !== opts.targetEpicId) return ep;
    const board = opts.getEffectiveEpicBoard(ep);
    return {
      ...ep,
      updatedAtRank: Date.now(),
      sharedBoard: {
        ...board,
        rev: opts.nextRev,
        entries: [
          opts.bundledContract,
          ...board.entries.filter((e) => !(e.slot === "contract" && e.key === opts.newCode)),
        ],
      },
      items: [...ep.items, opts.newSubItem],
      mentalContextSnapshot: {
        ...ep.mentalContextSnapshot,
        headline: `単発セッション「${opts.quickTitle}」を [${ep.name}] Epicの配下に束ねて統合しました。`,
        lastUpdated: "たった今",
      },
    };
  });
}

function resolveBundledHealth(
  quick: import("../types/kanban").QuickStandaloneSession,
  resolvedStage: WorkStage
): EpicSubItem["health"] {
  if (resolvedStage === "done") return "merged_unreleased";
  if (quick.status === "needs_decision") return "needs_decision";
  if (quick.status === "running" && Boolean(quick.streamPid)) return "running_in_worktree";
  return "ready_for_review";
}

function resolveBundledSummary(
  quick: import("../types/kanban").QuickStandaloneSession,
  resolvedStage: WorkStage
): string {
  if (quick.status === "needs_decision") return "要判断（単発セッションから合流）";
  if (resolvedStage === "done") return "完了（単発セッションから合流）";
  if (resolvedStage === "todo") return "未着手（単発セッションから合流）";
  return "進行中（単発セッションから合流）";
}

export function buildBundledSubItem(
  quick: import("../types/kanban").QuickStandaloneSession,
  opts: { newCode: string; repoName: string; resolvedStage: WorkStage; nextRev: number }
): EpicSubItem {
  return {
    id: quick.id,
    prOrIssueCode: opts.newCode,
    ...normalizeSessionLinks({
      issueNumber: quick.issueNumber,
      issueState: quick.issueState,
      issueBody: quick.issueBody,
      issueUrl: quick.issueUrl,
      issueLabels: quick.issueLabels,
      linkedPr: quick.linkedPr,
      linkedIssues: quick.linkedIssues,
      linkedPrs: quick.linkedPrs,
      suppressedAutoPrNumbers: quick.suppressedAutoPrNumbers,
      suppressedAutoIssueNumbers: quick.suppressedAutoIssueNumbers,
    }),
    lastAgentEventAt: quick.lastAgentEventAt,
    prAutopilot: quick.prAutopilot,
    title: quick.title,
    repo: quick.repo || opts.repoName || "workspace",
    repoPath: quick.repoPath,
    stage: opts.resolvedStage,
    syncedBoardRev: opts.nextRev,
    stateSummary: resolveBundledSummary(quick, opts.resolvedStage),
    nextActionText: quick.pulseDigest.blockerReason,
    health: resolveBundledHealth(quick, opts.resolvedStage),
    worktreeBranch: quick.worktreeBranch,
    worktreePath: quick.worktreePath,
    additions: quick.additions ?? 0,
    deletions: quick.deletions ?? 0,
    modifiedFiles: quick.modifiedFiles,
    fileStats: quick.fileStats,
    assignedAgent: quick.agent,
    modelId: quick.modelId,
    effort: quick.effort,
    worktreeMode: quick.worktreeMode,
    approvalMode: quick.approvalMode,
    worktreeDepStrategy: quick.worktreeDepStrategy,
    pendingApproval: quick.pendingApproval,
    lastDurationMs: quick.lastDurationMs,
    totalCostUsdMicros: quick.totalCostUsdMicros,
    streamCursor: quick.streamCursor,
    streamPid: quick.streamPid,
    externalSessionId: quick.externalSessionId,
    externalSessionAgent: quick.externalSessionAgent,
    externalSessionIds: quick.externalSessionIds,
    updatedAtRank: Date.now(),
    createdAtRank: quick.createdAtRank ?? Date.now(),
    dateGroup: quick.dateGroup ?? "今日",
    pulseDigest: quick.pulseDigest,
    sessionLogs: quick.sessionLogs ?? [],
  };
}

export function computeEpicOverallStage(items: EpicSubItem[]): WorkStage {
  return computeEpicStageFromItems(items);
}
