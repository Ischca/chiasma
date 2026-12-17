import { describeExecutionError, findFailureDiagnostic } from "./executionError";
import {
  AUTH_REQUIRED_MANAGED_STATUS,
  AUTH_REQUIRED_SUMMARY,
  isAuthRequiredSummary,
} from "./providerAuth";
import {
  areAllIssuesClosed,
  isPrLinkCompletion,
  resolveLinkedPrs,
  type SessionLinkFields,
} from "./sessionLinks";
import { isAssistantReplyEntry } from "./sessionStream";
import {
  resolveSessionStatusIndicator,
  resolveToneDotClass,
  type StatusDotClass,
} from "./sessionStatusIndicator";
import type {
  EpicGroup,
  EpicSubItem,
  ItemHealth,
  LinkedIssueInfo,
  LinkedPrInfo,
  PendingApprovalItem,
  QuickStandaloneSession,
  SessionLogEntry,
  WorkStage,
  WorktreeFileStat,
} from "../types/kanban";

export type SessionStopReason =
  | "none"
  | "conflict"
  | "ci_failed"
  | "approval_wait"
  | "auth_required"
  | "rate_limit"
  | "quota"
  | "overloaded"
  | "disconnected"
  | "error"
  | "needs_input"
  | "no_diff";

export interface SessionBadgeInfo {
  health: ItemHealth;
  stopReason: SessionStopReason;
  badgeClass: string;
  badgeText: string;
  isAttention: boolean;
  isRunning: boolean;
}

export interface SessionStatusInput {
  stage?: WorkStage | undefined;
  health?: ItemHealth | undefined;
  status?: QuickStandaloneSession["status"] | undefined;
  streamPid?: number | undefined;
  pendingApproval?: PendingApprovalItem | undefined;
  sessionLogs?: SessionLogEntry[] | undefined;
  additions?: number | undefined;
  deletions?: number | undefined;
  modifiedFiles?: string[] | undefined;
  fileStats?: WorktreeFileStat[] | undefined;
  linkedPr?: LinkedPrInfo | undefined;
  linkedPrs?: LinkedPrInfo[] | undefined;
  linkedIssues?: LinkedIssueInfo[] | undefined;
  issueState?: string | undefined;
  managedStatus?: string | undefined;
  needsHuman?: boolean | undefined;
  needsHumanAt?: number | undefined;
  lastAgentEventAt?: number | undefined;
  finalStatus?: string | undefined;
  stateSummary?: string | undefined;
}

const STAGE_ORDER: Record<WorkStage, number> = {
  todo: 0,
  in_progress: 1,
  in_review: 2,
  done: 3,
};

/**
 * Managed run statuses where the AI worker is actively executing.
 * Unlike `MANAGED_ACTIVE_STATUSES` in `workspaceSessionReconcile.ts` (which tracks backend
 * ownership including `needs_input` and `approval_wait`), this set excludes human-wait states.
 */
const MANAGED_WORKING_STATUSES = new Set([
  "planning", "planning_active", "planning_review", "ready_subtask",
  "executing_subtask", "ready_review", "reviewing", "ready_work",
  "working", "ready_check", "checking", "finishing", "retrying", "queued",
]);

/** 人間の対応を待って止まっている Orchestrator / Goal の状態。`auth_required` は認証エラーの読み替え。 */
export const MANAGED_DECISION_STATUSES: ReadonlySet<string> = new Set([
  "needs_input",
  "approval_wait",
  AUTH_REQUIRED_MANAGED_STATUS,
]);

const STOP_REASON_LABELS: Record<Exclude<SessionStopReason, "none">, string> = {
  conflict: "コンフリクト",
  ci_failed: "CI失敗",
  approval_wait: "承認待ち",
  auth_required: "認証待ち",
  rate_limit: "制限待ち",
  quota: "制限待ち",
  overloaded: "制限待ち",
  disconnected: "接続確認中",
  error: "エラー停止",
  needs_input: "返答待ち",
  no_diff: "確認待ち",
};

const STOP_REASON_SUMMARIES: Record<Exclude<SessionStopReason, "none">, string> = {
  conflict: "マージ競合の解消待ち",
  ci_failed: "CI失敗の修正待ち",
  approval_wait: "コマンド承認待ち",
  auth_required: AUTH_REQUIRED_SUMMARY,
  rate_limit: "レート制限の解除待ち",
  quota: "利用上限（クォータ）到達",
  overloaded: "モデル過負荷のため一時停止",
  disconnected: "実行状態を確認できません（接続を確認）",
  error: "CLI異常終了（ログを確認）",
  needs_input: "返答待ち（質問への回答が必要）",
  no_diff: "差分なし・判断待ち",
};

export function hasSessionTurnHistory(logs?: SessionLogEntry[]): boolean {
  return Boolean(logs?.some((entry) => entry.role === "user" || entry.role === "assistant"));
}

export function hasSessionDiff(input: {
  additions?: number | undefined;
  deletions?: number | undefined;
  modifiedFiles?: string[] | undefined;
  fileStats?: WorktreeFileStat[] | undefined;
}): boolean {
  return (
    (input.additions ?? 0) > 0 ||
    (input.deletions ?? 0) > 0 ||
    (input.modifiedFiles?.length ?? 0) > 0 ||
    (input.fileStats?.length ?? 0) > 0
  );
}

export function isIssueClosed(issueState?: string): boolean {
  return issueState?.toLowerCase() === "closed";
}

type LinkedWorkInput = Pick<SessionLinkFields, "linkedPr" | "linkedPrs" | "linkedIssues" | "issueState">;

function hasLinkedPr(input: LinkedWorkInput): boolean {
  return resolveLinkedPrs(input).length > 0;
}

/**
 * 完了の判定。PR が紐付いていれば PR だけで決める（すべてマージか Close で、1 件以上マージ）。
 * PR がなければ、紐付いた Issue がすべて Close のとき完了。紐付けが 1 件だけの旧データは
 * 単一フィールドで同じ判定になる。
 */
export function isLinkedWorkCompleted(input: LinkedWorkInput): boolean {
  const prs = resolveLinkedPrs(input);
  if (prs.length > 0) return isPrLinkCompletion(prs);
  return input.linkedIssues && input.linkedIssues.length > 0
    ? areAllIssuesClosed(input.linkedIssues)
    : isIssueClosed(input.issueState);
}

/** 紐付けの更新後に呼ぶ。完了なら stage / status を直接ではなく状態判定を通して反映する。 */
export function settleEpicItemOnLinkedWork(item: EpicSubItem): EpicSubItem {
  if (!isLinkedWorkCompleted(item)) return item;
  return {
    ...item,
    stage: resolveSubItemStage(item),
    ...(isPrLinkCompletion(resolveLinkedPrs(item)) ? { health: "merged_unreleased" as const } : {}),
  };
}

export function settleQuickOnLinkedWork(qs: QuickStandaloneSession): QuickStandaloneSession {
  if (!isLinkedWorkCompleted(qs)) return qs;
  return {
    ...qs,
    stage: resolveQuickSessionStage(qs),
    status: qs.status === "running" ? qs.status : "done",
  };
}

export function advanceStageForward(current: WorkStage, candidate: WorkStage): WorkStage {
  return STAGE_ORDER[candidate] > STAGE_ORDER[current] ? candidate : current;
}

export function resolveRunStartStage(currentStage?: WorkStage): WorkStage {
  return advanceStageForward(currentStage ?? "todo", "in_progress");
}

function isTurnStopBoundary(entry: SessionLogEntry): boolean {
  if (entry.role === "user" || entry.eventKind === "turn_completed") return true;
  return isAssistantReplyEntry(entry) && !entry.isError && entry.content.trim().length > 0;
}

function isUnresolvedFailureEntry(entry: SessionLogEntry): boolean {
  return entry.eventKind === "turn_failed" || (Boolean(entry.isError) && entry.eventKind !== "tool_result");
}

export function findLatestErrorSinceLastUser(logs?: SessionLogEntry[]): SessionLogEntry | undefined {
  if (!logs || logs.length === 0) return undefined;
  for (let i = logs.length - 1; i >= 0; i--) {
    const entry = logs[i];
    if (!entry) continue;
    if (isTurnStopBoundary(entry)) break;
    if (isUnresolvedFailureEntry(entry)) return entry;
  }
  return undefined;
}

function findLastAssistantReplySinceUser(logs?: SessionLogEntry[]): SessionLogEntry | undefined {
  if (!logs || logs.length === 0) return undefined;
  for (let i = logs.length - 1; i >= 0; i--) {
    const entry = logs[i];
    if (!entry) continue;
    if (entry.role === "user") break;
    if (isAssistantReplyEntry(entry) && entry.content.trim().length > 0) return entry;
  }
  return undefined;
}

export function hasAssistantReplySinceLastUser(logs?: SessionLogEntry[]): boolean {
  const reply = findLastAssistantReplySinceUser(logs);
  return Boolean(reply && !reply.isError);
}

/**
 * Returns the persisted needsHuman flag only if it is still current relative to lastAgentEventAt.
 */
export function resolveEffectiveNeedsHuman(
  needsHuman?: boolean,
  needsHumanAt?: number,
  lastAgentEventAt?: number
): boolean | undefined {
  if (needsHuman === undefined) return undefined;
  if (needsHumanAt === undefined) {
    return lastAgentEventAt === undefined ? needsHuman : undefined;
  }
  if (lastAgentEventAt === undefined) return needsHuman;
  return needsHumanAt >= lastAgentEventAt ? needsHuman : undefined;
}

/**
 * Conservatively detects whether the assistant is waiting for a human answer.
 * Prefers false negatives over false positives.
 */
export function detectNeedsHumanQuestion(
  logs?: SessionLogEntry[],
  managedStatus?: string,
  explicitNeedsHuman?: boolean,
  needsHumanAt?: number,
  lastAgentEventAt?: number
): boolean {
  if (managedStatus === "needs_input") return true;
  const effectiveNeedsHuman = resolveEffectiveNeedsHuman(
    explicitNeedsHuman,
    needsHumanAt,
    lastAgentEventAt
  );
  if (effectiveNeedsHuman !== undefined) return effectiveNeedsHuman;
  const reply = findLastAssistantReplySinceUser(logs);
  if (!reply) return false;
  const trimmed = reply.content.trim();
  if (!trimmed || trimmed.endsWith("```")) return false;
  const tail = trimmed.split(/\r?\n/).map((l) => l.trim()).filter(Boolean).slice(-3).join(" ");
  if (!/[?？]$/.test(tail)) return false;
  return /(?:教えてください|ご指示|ご確認|どちら(?:が|を)|よろしいでしょうか|進めてもよい|承認|選択|回答|判断をお願|確認してください|ですか[?？]$|でしょうか[?？]$|ますか[?？]$|which\b|would you like|please confirm|let me know|how should|do you want)/i.test(
    tail
  );
}

function canAdvanceStoredInProgressToReview(input: SessionStatusInput): boolean {
  if (isSessionRunning(input)) return false;
  const ready = input.health === "ready_for_review" || input.status === "idle";
  if (!ready) return false;
  if (resolveStopReason(input) !== "none") return false;
  return hasSessionDiff(input) || hasLinkedPr(input);
}

function resolveStoredOrInferredStage(
  storedStage: WorkStage | undefined,
  doneOverride: boolean,
  inProgress: boolean,
  input: SessionStatusInput
): WorkStage {
  if (storedStage) {
    if (storedStage === "in_progress" && canAdvanceStoredInProgressToReview(input)) {
      return "in_review";
    }
    return storedStage;
  }
  if (doneOverride) return "done";
  if (inProgress) return "in_progress";
  if (hasLinkedPr(input) || hasSessionTurnHistory(input.sessionLogs) || hasSessionDiff(input)) {
    return "in_review";
  }
  return "todo";
}

export function resolveSubItemStage(
  item: Pick<
    EpicSubItem,
    | "stage"
    | "health"
    | "pendingApproval"
    | "sessionLogs"
    | "additions"
    | "deletions"
    | "modifiedFiles"
    | "fileStats"
    | "linkedPr"
    | "linkedPrs"
    | "linkedIssues"
    | "issueState"
  > &
    Partial<
      Pick<EpicSubItem, "streamPid" | "needsHuman" | "needsHumanAt" | "lastAgentEventAt" | "stateSummary">
    >
): WorkStage {
  if (isLinkedWorkCompleted(item)) return "done";
  const inProgress =
    item.health === "running_in_worktree" ||
    item.health === "needs_decision" ||
    Boolean(item.pendingApproval && !item.pendingApproval.resolved);
  return resolveStoredOrInferredStage(
    item.stage,
    item.health === "merged_unreleased",
    inProgress,
    item
  );
}

export function resolveQuickSessionStage(
  qs: Pick<
    QuickStandaloneSession,
    | "stage"
    | "status"
    | "pendingApproval"
    | "sessionLogs"
    | "additions"
    | "deletions"
    | "modifiedFiles"
    | "fileStats"
    | "linkedPr"
    | "linkedPrs"
    | "linkedIssues"
    | "issueState"
  > &
    Partial<
      Pick<QuickStandaloneSession, "streamPid" | "needsHuman" | "needsHumanAt" | "lastAgentEventAt" | "summary">
    >
): WorkStage {
  if (isLinkedWorkCompleted(qs)) return "done";
  const inProgress =
    qs.status === "running" ||
    qs.status === "needs_decision" ||
    Boolean(qs.pendingApproval && !qs.pendingApproval.resolved);
  return resolveStoredOrInferredStage(
    qs.stage,
    qs.status === "done",
    inProgress,
    { ...qs, stateSummary: qs.summary }
  );
}

export function computeEpicStageFromItems(items: EpicSubItem[]): WorkStage {
  if (items.length === 0) return "todo";
  const stages = items.map((i) => resolveSubItemStage(i));
  if (stages.every((s) => s === "done")) return "done";
  if (stages.some((s) => s === "in_progress")) return "in_progress";
  if (stages.some((s) => s === "in_review")) return "in_review";
  return "todo";
}

export function resolveEpicStage(epic: Pick<EpicGroup, "stage" | "items">): WorkStage {
  return epic.items.length > 0 ? computeEpicStageFromItems(epic.items) : (epic.stage ?? "todo");
}

function resolveErrorStopReason(logs?: SessionLogEntry[]): SessionStopReason | undefined {
  const errEntry = findLatestErrorSinceLastUser(logs);
  if (!errEntry) return undefined;
  const diagnostic = findFailureDiagnostic(logs ?? [], errEntry);
  const desc = describeExecutionError(errEntry.content, diagnostic?.content);
  if (desc.kind === "auth") return "auth_required";
  if (desc.kind === "rate_limit") return "rate_limit";
  if (desc.kind === "quota") return "quota";
  if (desc.kind === "overloaded") return "overloaded";
  return "error";
}

function hasPendingApproval(input: SessionStatusInput): boolean {
  return (
    Boolean(input.pendingApproval && !input.pendingApproval.resolved) ||
    input.managedStatus === "approval_wait" ||
    input.finalStatus === "awaiting_approval"
  );
}

/**
 * Orchestrator / Goal の状態が分かるときはそれだけで決める。要約は、状態を受け取らない
 * 左の一覧やボードのための保存値なので、古い要約が現在の判断待ちを上書きしないようにする。
 */
function isAuthRequiredStatus(input: SessionStatusInput): boolean {
  if (input.managedStatus !== undefined) return input.managedStatus === AUTH_REQUIRED_MANAGED_STATUS;
  return isAuthRequiredSummary(input.stateSummary);
}

function isDisconnectedStatus(input: SessionStatusInput): boolean {
  return (
    input.finalStatus === "disconnected" ||
    input.finalStatus === "not_found" ||
    Boolean(input.stateSummary?.includes("接続を確認") || input.stateSummary?.includes("接続確認"))
  );
}

export function resolveManagedStatusForSession(
  sessionId: string,
  managedRunStates?: Record<string, string>
): string | undefined {
  if (!managedRunStates) return undefined;
  return managedRunStates[`orchestrator:${sessionId}`] ?? managedRunStates[`goal:${sessionId}`];
}

export function resolveStopReason(input: SessionStatusInput): SessionStopReason {
  if (input.health === "draft_conflict") return "conflict";
  if (input.health === "draft_ci_failed") return "ci_failed";
  if (hasPendingApproval(input)) return "approval_wait";
  if (isDisconnectedStatus(input)) return "disconnected";
  if (isAuthRequiredStatus(input)) return "auth_required";
  const errReason = resolveErrorStopReason(input.sessionLogs);
  if (errReason) return errReason;
  if (input.finalStatus === "failed" || input.managedStatus === "failed") return "error";
  if (
    detectNeedsHumanQuestion(
      input.sessionLogs,
      input.managedStatus,
      input.needsHuman,
      input.needsHumanAt,
      input.lastAgentEventAt
    )
  ) {
    return "needs_input";
  }
  if (input.managedStatus === "paused") return "no_diff";
  return "none";
}

export function isSessionDone(input: SessionStatusInput): boolean {
  return (
    input.stage === "done" ||
    input.health === "merged_unreleased" ||
    input.status === "done" ||
    isLinkedWorkCompleted(input)
  );
}

export function isSessionRunning(input: SessionStatusInput): boolean {
  return Boolean(
    input.health === "running_in_worktree" ||
      input.status === "running" ||
      (input.managedStatus && MANAGED_WORKING_STATUSES.has(input.managedStatus))
  );
}

function badgeForStopReason(stopReason: Exclude<SessionStopReason, "none">): SessionBadgeInfo {
  const health: ItemHealth =
    stopReason === "conflict"
      ? "draft_conflict"
      : stopReason === "ci_failed"
      ? "draft_ci_failed"
      : "needs_decision";
  return {
    health,
    stopReason,
    badgeClass: stopReason === "auth_required" ? "badge-auth_required" : `badge-${health}`,
    badgeText: STOP_REASON_LABELS[stopReason],
    isAttention: true,
    isRunning: false,
  };
}

/** 紐付いた PR のマージで完了したときだけ「マージ済」。Issue のクローズや手動での完了は「完了」。 */
export function resolveDoneLabel(input: LinkedWorkInput): "マージ済" | "完了" {
  return isPrLinkCompletion(resolveLinkedPrs(input)) ? "マージ済" : "完了";
}

export function resolveSessionBadge(input: SessionStatusInput): SessionBadgeInfo {
  if (isSessionDone(input)) {
    return {
      health: "merged_unreleased",
      stopReason: "none",
      badgeClass: "badge-merged_unreleased",
      badgeText: resolveDoneLabel(input),
      isAttention: false,
      isRunning: false,
    };
  }
  const stopReason = resolveStopReason(input);
  if (
    stopReason === "approval_wait" ||
    stopReason === "conflict" ||
    stopReason === "ci_failed"
  ) {
    return badgeForStopReason(stopReason);
  }
  if (isSessionRunning(input)) {
    return {
      health: "running_in_worktree",
      stopReason: "none",
      badgeClass: "badge-running_in_worktree",
      badgeText: "自走中",
      isAttention: false,
      isRunning: true,
    };
  }
  if (stopReason !== "none") return badgeForStopReason(stopReason);
  if (input.health === "needs_decision" || input.status === "needs_decision") {
    return badgeForStopReason("no_diff");
  }
  const isUntouchedTodo =
    input.stage === "todo" && !hasSessionTurnHistory(input.sessionLogs) && !hasSessionDiff(input);
  if (isUntouchedTodo) {
    return {
      health: "ready_for_review",
      stopReason: "none",
      badgeClass: "badge-idle",
      badgeText: "未着手",
      isAttention: false,
      isRunning: false,
    };
  }
  return {
    health: "ready_for_review",
    stopReason: "none",
    badgeClass: "badge-ready_for_review",
    badgeText: "レビュー可",
    isAttention: false,
    isRunning: false,
  };
}

export interface PostTurnTransitionResult {
  nextStage: WorkStage;
  nextHealth: ItemHealth;
  nextQuickStatus: QuickStandaloneSession["status"];
  stopReason: SessionStopReason;
  stateSummary: string;
  blockerReason: string;
}

function buildBlockedTransition(
  nextStage: WorkStage,
  stopReason: Exclude<SessionStopReason, "none">,
  blockerOverride?: string
): PostTurnTransitionResult {
  return {
    nextStage,
    nextHealth: "needs_decision",
    nextQuickStatus: "needs_decision",
    stopReason,
    stateSummary: STOP_REASON_SUMMARIES[stopReason],
    blockerReason: blockerOverride ?? STOP_REASON_LABELS[stopReason],
  };
}

function computePostTurnStage(
  current: WorkStage,
  finalStatus: string,
  stopReason: SessionStopReason,
  hasDiff: boolean,
  hasPr: boolean
): WorkStage {
  const canAdvance = hasPr || (finalStatus === "completed" && stopReason === "none" && hasDiff);
  return canAdvance ? advanceStageForward(current, "in_review") : current;
}

export function resolvePostTurnTransition(
  input: SessionStatusInput & { finalStatus: string; isManagedWorker?: boolean | undefined }
): PostTurnTransitionResult {
  const current = input.stage ?? "in_progress";
  if (isSessionDone(input)) {
    return {
      nextStage: "done",
      nextHealth: "merged_unreleased",
      nextQuickStatus: "done",
      stopReason: "none",
      stateSummary: resolveDoneLabel(input) === "マージ済" ? "完了・マージ済み" : "完了",
      blockerReason: "",
    };
  }
  const stopReason = resolveStopReason(input);
  const hasDiff = hasSessionDiff(input);
  const hasPr = hasLinkedPr(input);
  const nextStage = computePostTurnStage(current, input.finalStatus, stopReason, hasDiff, hasPr);

  if (stopReason !== "none") return buildBlockedTransition(nextStage, stopReason);
  if (input.finalStatus === "completed" && !hasDiff && !hasPr && nextStage === "in_progress") {
    return buildBlockedTransition(nextStage, "no_diff", "差分なし・判断待ち");
  }
  return {
    nextStage,
    nextHealth: "ready_for_review",
    nextQuickStatus: "idle",
    stopReason: "none",
    stateSummary: hasDiff ? `CLI実行完了 (+${input.additions ?? 0} -${input.deletions ?? 0})` : "CLI実行完了・差分確認可能",
    blockerReason: "実行完了（レビュー可能）",
  };
}

export function resolveManagedRunIndicator(input: {
  managedStatus: string;
  currentStage?: WorkStage | undefined;
  additions?: number | undefined;
  deletions?: number | undefined;
  modifiedFiles?: string[] | undefined;
  fileStats?: WorktreeFileStat[] | undefined;
  pendingApproval?: PendingApprovalItem | undefined;
  linkedPr?: LinkedPrInfo | undefined;
  linkedPrs?: LinkedPrInfo[] | undefined;
  linkedIssues?: LinkedIssueInfo[] | undefined;
  issueState?: string | undefined;
  needsHuman?: boolean | undefined;
  sessionLogs?: SessionLogEntry[] | undefined;
}): {
  shouldUpdate: boolean;
  nextStage?: WorkStage;
  nextHealth?: ItemHealth;
  nextQuickStatus?: QuickStandaloneSession["status"];
  /** 認証待ちを左の一覧やボードにも残すため、セッションの要約に書き込む値。 */
  nextSummary?: string;
} {
  const { managedStatus } = input;
  const isDecision = MANAGED_DECISION_STATUSES.has(managedStatus);
  const isInactive = ["paused", "complete", "completed", "stopped", "cancelled", "failed"].includes(
    managedStatus
  );
  if (!isDecision && !isInactive) return { shouldUpdate: false };
  const current = input.currentStage ?? "in_progress";
  if (isDecision || managedStatus === "failed") {
    return {
      shouldUpdate: true,
      nextStage: current,
      nextHealth: "needs_decision",
      nextQuickStatus: "needs_decision",
      ...(managedStatus === AUTH_REQUIRED_MANAGED_STATUS ? { nextSummary: AUTH_REQUIRED_SUMMARY } : {}),
    };
  }
  const canAdvance =
    (managedStatus === "complete" || managedStatus === "completed") &&
    (hasSessionDiff(input) || hasLinkedPr(input));
  return {
    shouldUpdate: true,
    nextStage: canAdvance ? advanceStageForward(current, "in_review") : current,
    nextHealth: "ready_for_review",
    nextQuickStatus: "idle",
  };
}

export interface EpicAggregateBadge {
  cardHealthClass: string;
  badgeClass: string;
  badgeText: string;
}

function countActiveItemStates(
  epic: EpicGroup,
  managedRunStates?: Record<string, string>
): {
  conflictOrCiCount: number;
  decisionCount: number;
  runningCount: number;
} {
  let conflictOrCiCount = 0;
  let decisionCount = 0;
  let runningCount = 0;
  for (const item of epic.items) {
    const managedStatus = resolveManagedStatusForSession(item.id, managedRunStates);
    const { lane, badge } = resolveSubItemPlacement(item, managedStatus);
    if (lane === "todo" || lane === "done") continue;
    if (badge.stopReason === "conflict" || badge.stopReason === "ci_failed") {
      conflictOrCiCount += 1;
    } else if (badge.isAttention) {
      decisionCount += 1;
    } else if (badge.isRunning) {
      runningCount += 1;
    }
  }
  return { conflictOrCiCount, decisionCount, runningCount };
}

export function resolveEpicAggregateBadge(
  epic: EpicGroup,
  managedRunStates?: Record<string, string>
): EpicAggregateBadge {
  const epStage = resolveEpicStage(epic);
  const { conflictOrCiCount, decisionCount, runningCount } = countActiveItemStates(epic, managedRunStates);

  if (conflictOrCiCount > 0) {
    return {
      cardHealthClass: "health-draft_conflict",
      badgeClass: "badge-draft_conflict",
      badgeText: `要対応 ${conflictOrCiCount + decisionCount}件`,
    };
  }
  if (decisionCount > 0) {
    return {
      cardHealthClass: "health-needs_decision",
      badgeClass: "badge-needs_decision",
      badgeText: `要対応 ${decisionCount}件`,
    };
  }
  if (runningCount > 0) {
    return {
      cardHealthClass: "health-running_in_worktree",
      badgeClass: "badge-running_in_worktree",
      badgeText: `自走中 ${runningCount}件`,
    };
  }
  if (epStage === "done" && epic.items.length > 0) {
    return {
      cardHealthClass: "health-merged_unreleased",
      badgeClass: "badge-merged_unreleased",
      badgeText: "リリース可",
    };
  }
  if (epStage === "in_review") {
    return {
      cardHealthClass: "health-ready_for_review",
      badgeClass: "badge-ready_for_review",
      badgeText: "レビュー可",
    };
  }
  return {
    cardHealthClass: "health-idle",
    badgeClass: "badge-idle",
    badgeText: epStage === "todo" ? "未着手" : "待機中",
  };
}

export function getEpicStatusCategoryUnified(
  ep: EpicGroup,
  managedRunStates?: Record<string, string>
): "attention" | "running" | "review_or_todo" | "done" {
  const { conflictOrCiCount, decisionCount, runningCount } = countActiveItemStates(
    ep,
    managedRunStates
  );
  if (conflictOrCiCount > 0 || decisionCount > 0) return "attention";
  if (runningCount > 0) return "running";
  const epStage = resolveEpicStage(ep);
  if (epStage === "done" && ep.items.length > 0) return "done";
  return "review_or_todo";
}

export interface TurnSummaryUpdate {
  summaryLine: string;
  conclusionLines: string[];
  summarizedBy: string;
  blockerReason?: string | undefined;
  nextActionText?: string | undefined;
  needsHuman?: boolean | undefined;
  finalStatus?: string | undefined;
  requestedAt: number;
  appliedAt?: number | undefined;
  isManagedWorker?: boolean | undefined;
  managedStatus?: string | undefined;
}

function isQuickSessionTarget(
  session: EpicSubItem | QuickStandaloneSession
): session is QuickStandaloneSession {
  return "status" in session;
}

function shouldSkipTurnSummary(
  session: EpicSubItem | QuickStandaloneSession,
  summary: TurnSummaryUpdate
): boolean {
  const isRunning = isQuickSessionTarget(session)
    ? isSessionRunning({ status: session.status, managedStatus: summary.managedStatus })
    : isSessionRunning({ health: session.health, managedStatus: summary.managedStatus });
  if (isRunning) return true;
  return session.lastAgentEventAt !== undefined && session.lastAgentEventAt > summary.requestedAt;
}

function computeSummaryTransition(
  session: EpicSubItem | QuickStandaloneSession,
  summary: TurnSummaryUpdate,
  appliedAt: number
): PostTurnTransitionResult | undefined {
  if (!summary.finalStatus) return undefined;
  const stage = isQuickSessionTarget(session)
    ? resolveQuickSessionStage(session)
    : resolveSubItemStage(session);
  return resolvePostTurnTransition({
    stage,
    finalStatus: summary.finalStatus,
    isManagedWorker: summary.isManagedWorker,
    managedStatus: summary.managedStatus,
    additions: session.additions,
    deletions: session.deletions,
    modifiedFiles: session.modifiedFiles,
    fileStats: session.fileStats,
    pendingApproval: session.pendingApproval,
    linkedPr: session.linkedPr,
    linkedPrs: session.linkedPrs,
    linkedIssues: session.linkedIssues,
    issueState: session.issueState,
    needsHuman: summary.needsHuman,
    needsHumanAt: summary.needsHuman === undefined ? undefined : appliedAt,
    lastAgentEventAt: session.lastAgentEventAt,
    sessionLogs: session.sessionLogs,
  });
}

function buildSummaryPulseDigest(
  session: EpicSubItem | QuickStandaloneSession,
  summary: TurnSummaryUpdate,
  transition?: PostTurnTransitionResult
): EpicSubItem["pulseDigest"] {
  const blockerReason = transition
    ? summary.blockerReason || transition.blockerReason
    : summary.blockerReason || session.pulseDigest.blockerReason;
  return {
    ...session.pulseDigest,
    conclusionLines: summary.conclusionLines,
    summarizedBy: summary.summarizedBy,
    blockerReason,
  };
}

function applySummaryToQuickSession(
  session: QuickStandaloneSession,
  summary: TurnSummaryUpdate,
  appliedAt: number,
  transition?: PostTurnTransitionResult
): QuickStandaloneSession {
  const needsHumanAt = summary.needsHuman === undefined ? undefined : appliedAt;
  return {
    ...session,
    needsHuman: summary.needsHuman,
    needsHumanAt,
    summary: summary.summaryLine || transition?.stateSummary || session.summary,
    ...(transition ? { stage: transition.nextStage, status: transition.nextQuickStatus } : {}),
    pulseDigest: buildSummaryPulseDigest(session, summary, transition),
  };
}

function applySummaryToSubItem(
  session: EpicSubItem,
  summary: TurnSummaryUpdate,
  appliedAt: number,
  transition?: PostTurnTransitionResult
): EpicSubItem {
  const needsHumanAt = summary.needsHuman === undefined ? undefined : appliedAt;
  return {
    ...session,
    needsHuman: summary.needsHuman,
    needsHumanAt,
    stateSummary: summary.summaryLine || transition?.stateSummary || session.stateSummary,
    ...(summary.nextActionText ? { nextActionText: summary.nextActionText } : {}),
    ...(transition ? { stage: transition.nextStage, health: transition.nextHealth } : {}),
    pulseDigest: buildSummaryPulseDigest(session, summary, transition),
  };
}

export function applyTurnSummaryToSession(
  session: EpicSubItem,
  summary: TurnSummaryUpdate
): EpicSubItem;
export function applyTurnSummaryToSession(
  session: QuickStandaloneSession,
  summary: TurnSummaryUpdate
): QuickStandaloneSession;
export function applyTurnSummaryToSession(
  session: EpicSubItem | QuickStandaloneSession,
  summary: TurnSummaryUpdate
): EpicSubItem | QuickStandaloneSession {
  if (shouldSkipTurnSummary(session, summary)) return session;
  const appliedAt = Math.max(summary.appliedAt ?? Date.now(), session.lastAgentEventAt ?? 0);
  const transition = computeSummaryTransition(session, summary, appliedAt);
  return isQuickSessionTarget(session)
    ? applySummaryToQuickSession(session, summary, appliedAt, transition)
    : applySummaryToSubItem(session, summary, appliedAt, transition);
}

export type KanbanBoardLane = "todo" | "in_progress" | "attention" | "in_review" | "done";

export interface BoardPlacementResult {
  lane: KanbanBoardLane;
  stage: WorkStage;
  badge: SessionBadgeInfo;
}

const AWAITING_INSTRUCTION_BADGE: SessionBadgeInfo = {
  health: "ready_for_review",
  stopReason: "none",
  badgeClass: "badge-idle",
  badgeText: "指示待ち",
  isAttention: false,
  isRunning: false,
};

function hasExecutedBefore(input: SessionStatusInput): boolean {
  if (hasSessionTurnHistory(input.sessionLogs)) return true;
  return Boolean(input.stateSummary?.includes("CLI実行完了"));
}

function resolveInProgressPlacement(
  input: SessionStatusInput,
  badge: SessionBadgeInfo
): BoardPlacementResult {
  if (badge.isAttention || badge.stopReason !== "none" || input.health === "needs_decision") {
    return { lane: "attention", stage: "in_progress", badge };
  }
  if (hasExecutedBefore(input) && !hasSessionDiff(input) && !hasLinkedPr(input)) {
    return { lane: "attention", stage: "in_progress", badge: badgeForStopReason("no_diff") };
  }
  return { lane: "in_progress", stage: "in_progress", badge: AWAITING_INSTRUCTION_BADGE };
}

export function resolveBoardPlacement(input: SessionStatusInput): BoardPlacementResult {
  const stage = input.stage ?? "todo";
  const badge = resolveSessionBadge({ ...input, stage });

  if (stage === "done" || badge.health === "merged_unreleased") {
    return { lane: "done", stage: "done", badge };
  }
  if (badge.stopReason === "approval_wait") {
    return { lane: "attention", stage, badge };
  }
  if (badge.isRunning) {
    return { lane: stage === "in_review" ? "in_review" : "in_progress", stage, badge };
  }
  if (stage === "todo") return { lane: "todo", stage, badge };
  if (stage === "in_progress") return resolveInProgressPlacement(input, badge);
  return { lane: "in_review", stage, badge };
}

export function resolveSubItemPlacement(
  item: EpicSubItem,
  managedStatus?: string
): BoardPlacementResult {
  const stage = resolveSubItemStage(item);
  return resolveBoardPlacement({ ...item, stage, managedStatus });
}

export function resolveQuickSessionPlacement(
  qs: QuickStandaloneSession,
  managedStatus?: string
): BoardPlacementResult {
  const stage = resolveQuickSessionStage(qs);
  return resolveBoardPlacement({ ...qs, stage, stateSummary: qs.summary, managedStatus });
}

/** 1 つのセッションの停止理由。コンポーザーの状態表示もボードと同じ判定を使う。 */
export function resolveSessionStopReasonFor(
  session: EpicSubItem | QuickStandaloneSession,
  managedRunStates?: Record<string, string>
): SessionStopReason {
  const managedStatus = resolveManagedStatusForSession(session.id, managedRunStates);
  const placement = "health" in session
    ? resolveSubItemPlacement(session, managedStatus)
    : resolveQuickSessionPlacement(session, managedStatus);
  return placement.badge.stopReason;
}

/**
 * `mini-health-dot` の色クラス。生の health / status ではなく配置結果から決め、レーンやバッジと色をそろえる。
 * 認証待ちは人間の判断待ちと色を分ける。
 */
export function resolvePlacementDotClass(
  placement: BoardPlacementResult
): ItemHealth | StatusDotClass {
  const { tone } = resolveSessionStatusIndicator(placement);
  return resolveToneDotClass(tone, placement.badge.health);
}

export interface EpicLaneCounts {
  total: number;
  todo: number;
  inProgress: number;
  attention: number;
  inReview: number;
  done: number;
}

export function countEpicPlacements(
  epic: EpicGroup,
  managedRunStates?: Record<string, string>
): EpicLaneCounts {
  const counts: EpicLaneCounts = {
    total: epic.items.length,
    todo: 0,
    inProgress: 0,
    attention: 0,
    inReview: 0,
    done: 0,
  };
  for (const item of epic.items) {
    const managedStatus = resolveManagedStatusForSession(item.id, managedRunStates);
    const { lane } = resolveSubItemPlacement(item, managedStatus);
    if (lane === "todo") counts.todo += 1;
    else if (lane === "in_progress") counts.inProgress += 1;
    else if (lane === "attention") counts.attention += 1;
    else if (lane === "in_review") counts.inReview += 1;
    else counts.done += 1;
  }
  return counts;
}

export function countEpicAttentionItems(
  epic: EpicGroup,
  managedRunStates?: Record<string, string>
): number {
  const { conflictOrCiCount, decisionCount } = countActiveItemStates(epic, managedRunStates);
  return conflictOrCiCount + decisionCount;
}

export function resolveEpicOverviewGroup(
  epic: EpicGroup,
  managedRunStates?: Record<string, string>
): KanbanBoardLane {
  let hasAttention = false;
  let hasInProgress = false;
  for (const item of epic.items) {
    const managedStatus = resolveManagedStatusForSession(item.id, managedRunStates);
    const placement = resolveSubItemPlacement(item, managedStatus);
    if (placement.lane === "attention" || placement.badge.isAttention) {
      hasAttention = true;
    } else if (placement.lane === "in_progress" || placement.badge.isRunning) {
      hasInProgress = true;
    }
  }
  if (hasAttention) return "attention";
  if (hasInProgress) return "in_progress";
  return resolveEpicStage(epic);
}

export function resolveQuickOverviewGroup(
  qs: QuickStandaloneSession,
  managedRunStates?: Record<string, string>
): KanbanBoardLane {
  const managedStatus = resolveManagedStatusForSession(qs.id, managedRunStates);
  const placement = resolveQuickSessionPlacement(qs, managedStatus);
  if (placement.lane === "attention" || placement.badge.isAttention) return "attention";
  if (placement.lane === "in_progress" || placement.badge.isRunning) return "in_progress";
  return placement.stage;
}
