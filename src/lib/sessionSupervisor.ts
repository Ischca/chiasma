import type { WorkEntityRef, WorkEntitySection } from "./workEntity";
import { AUTH_REQUIRED_MANAGED_STATUS, type ManagedRunFailureInfo } from "./providerAuth";
import {
  resolveManagedStatusForSession,
  resolveQuickSessionPlacement,
  resolveSubItemPlacement,
  resolveSubItemStage,
  type SessionStopReason,
} from "./sessionStatus";
import type {
  AgentKind,
  AutoResumeState,
  DecisionOption,
  EpicGroup,
  EpicSubItem,
  ProviderAuthQuotaStatus,
  QuickStandaloneSession,
  SessionLogEntry,
  WorkStage,
} from "../types/kanban";
import { getPrAutopilotEscalationReason, shouldHoldCiConflictAttention } from "./prAutopilotGuards";
import { pickPrimaryPr, resolveLinkedPrs } from "./sessionLinks";

export type SupervisorStopReason =
  | "none"
  | "disconnected"
  | "rate_limit"
  | "cli_error"
  | "auth_required"
  | "no_diff_confirm"
  | "needs_input"
  | "approval_wait"
  | "ci_or_conflict"
  | "idle_timeout";

export type AutoResumeTracker = AutoResumeState;

export type AutoResumePlan =
  | { action: "none"; stopReason?: SupervisorStopReason }
  | { action: "skip_managed" }
  | { action: "wait_cooldown"; stopReason: SupervisorStopReason }
  | { action: "wait_backoff"; stopReason: SupervisorStopReason }
  | { action: "escalate_human"; stopReason: SupervisorStopReason; reasonLabel: string }
  | {
      action: "enqueue_resume";
      stopReason: "disconnected" | "rate_limit";
      prompt: string;
      auditNote: string;
      nextTracker: AutoResumeTracker;
    };

export interface AttentionQueueItem {
  id: string;
  projectId?: string | undefined;
  projectName?: string | undefined;
  kind: "epic_sub_item" | "quick_session";
  epicId?: string | undefined;
  epicName?: string | undefined;
  title: string;
  agent: AgentKind;
  stopReason: SupervisorStopReason;
  reasonLabel: string;
  questionSummary: string;
  nextActionText: string;
  lastActionText?: string | undefined;
  prNumber?: number | undefined;
  prUrl?: string | undefined;
  options: DecisionOption[];
  waitingMs: number;
  blockedWorkCount: number;
  priorityScore: number;
  /**
   * 開く先。Chia の承認待ちなどセッションではない項目は、読み込み時にここで決める（設計書 2.5節）。
   * 省略した項目は `kind` と `id` のセッションを開く。
   */
  ref?: WorkEntityRef | undefined;
  section?: WorkEntitySection | undefined;
}

export const MAX_AUTO_RESUMES_PER_DAY = 3;
export const BASE_BACKOFF_MS = 15_000;
export const IDLE_TIMEOUT_MS = 1_080_000; // 18 minutes (aligned with Orchestrator 900-1200s)

const MANAGED_NON_ACTIVE_STATUSES = new Set([
  "complete",
  "completed",
  "stopped",
  "cancelled",
  "needs_input",
  "approval_wait",
  AUTH_REQUIRED_MANAGED_STATUS,
  "failed",
  "paused",
]);

export function formatUtcDateKey(nowMs: number): string {
  return new Date(nowMs).toISOString().slice(0, 10);
}

/**
 * Updates lastAgentEventAt only when actual agent log entries arrive,
 * ignoring metadata-only polling (e.g. streamCursor or externalSessionId updates).
 */
export function shouldUpdateLastAgentEventAt(newLogEntries: SessionLogEntry[]): boolean {
  return newLogEntries.length > 0;
}

function isManagedWorking(
  sessionId: string,
  managedRunStates: Record<string, string>
): boolean {
  const orch = managedRunStates[`orchestrator:${sessionId}`];
  const goal = managedRunStates[`goal:${sessionId}`];
  return (
    Boolean(orch && !MANAGED_NON_ACTIVE_STATUSES.has(orch)) ||
    Boolean(goal && !MANAGED_NON_ACTIVE_STATUSES.has(goal))
  );
}

function hasQueuedTurnPending(logs?: SessionLogEntry[]): boolean {
  return Boolean(logs?.some((l) => Boolean(l.queuedTurn) && !l.cancelledBeforeStart));
}

const DIRECT_STOP_REASON_MAP: Partial<Record<SessionStopReason, SupervisorStopReason>> = {
  disconnected: "disconnected",
  rate_limit: "rate_limit",
  quota: "rate_limit",
  overloaded: "rate_limit",
  approval_wait: "approval_wait",
  auth_required: "auth_required",
  needs_input: "needs_input",
  error: "cli_error",
};

function mapBaseStopReason(
  baseReason: SessionStopReason,
  stage: WorkStage,
  isNeedsDecisionFlag: boolean,
  managedStatus?: string
): SupervisorStopReason {
  const direct = DIRECT_STOP_REASON_MAP[baseReason];
  if (direct) return direct;
  if (managedStatus === "paused" || baseReason === "no_diff") return "no_diff_confirm";
  if (stage === "in_progress" && isNeedsDecisionFlag) return "no_diff_confirm";
  return "none";
}

function classifyRunningOrDirectStop(
  session: EpicSubItem | QuickStandaloneSession,
  nowMs: number,
  idleTimeoutMs: number
): SupervisorStopReason | undefined {
  const health = "health" in session ? session.health : undefined;
  const status = "status" in session ? session.status : undefined;
  const isRunning = health === "running_in_worktree" || status === "running";
  if (session.pendingApproval && !session.pendingApproval.resolved) return "approval_wait";
  if (health === "draft_conflict" || health === "draft_ci_failed") return "ci_or_conflict";
  if (!isRunning) return undefined;
  return session.lastAgentEventAt && nowMs - session.lastAgentEventAt >= idleTimeoutMs
    ? "idle_timeout"
    : "none";
}

export function classifySupervisorStopReason(input: {
  session: EpicSubItem | QuickStandaloneSession;
  isEpicItem?: boolean | undefined;
  managedRunStates?: Record<string, string> | undefined;
  nowMs?: number | undefined;
  idleTimeoutMs?: number | undefined;
}): SupervisorStopReason {
  const { session } = input;
  const nowMs = input.nowMs ?? Date.now();
  const idleTimeoutMs = input.idleTimeoutMs ?? IDLE_TIMEOUT_MS;
  const managedStatus = resolveManagedStatusForSession(session.id, input.managedRunStates);
  const placement =
    "health" in session
      ? resolveSubItemPlacement(session, managedStatus)
      : resolveQuickSessionPlacement(session, managedStatus);
  if (placement.stage === "done" || placement.stage === "todo") return "none";

  const direct = classifyRunningOrDirectStop(session, nowMs, idleTimeoutMs);
  if (direct !== undefined) return direct;

  return mapBaseStopReason(
    placement.badge.stopReason,
    placement.stage,
    placement.lane === "attention" || placement.badge.isAttention,
    managedStatus
  );
}

function isProviderInCooldown(
  agent: AgentKind,
  providerStatuses: ProviderAuthQuotaStatus[],
  nowSec: number
): boolean {
  const match = providerStatuses.find((p) => p.id === agent);
  if (!match) return false;
  if (match.status_level === "cooldown") return true;
  return typeof match.cooldown_until_epoch === "number" && match.cooldown_until_epoch > nowSec;
}

const RESUME_PROMPTS: Record<"disconnected" | "rate_limit", string> = {
  disconnected: "接続が切断されたため、前回の作業の続きから再開してください。",
  rate_limit: "レート制限解除後に自動再開しました。前回の続きから作業を進めてください。",
};

const STOP_REASON_LABELS: Record<Exclude<SupervisorStopReason, "none">, string> = {
  disconnected: "接続切れ",
  rate_limit: "レート制限・クォータ",
  cli_error: "CLIエラー",
  auth_required: "認証待ち（再ログインが必要）",
  no_diff_confirm: "確認待ち",
  needs_input: "返答待ち",
  approval_wait: "承認待ち",
  ci_or_conflict: "CI失敗 / コンフリクト",
  idle_timeout: "長時間無操作（要確認）",
};

type ResumableStopReason = "disconnected" | "rate_limit";

function isResumableStopReason(reason: SupervisorStopReason): reason is ResumableStopReason {
  return reason === "disconnected" || reason === "rate_limit";
}

function checkTrackerGuardrails(
  stopReason: ResumableStopReason,
  prev: AutoResumeTracker | undefined,
  dateKey: string
): { blocked?: AutoResumePlan; countToday: number; consecutiveSameReason: number } {
  const countToday = prev && prev.dateKey === dateKey ? prev.countToday : 0;
  const sameAsPrev = prev?.lastStopReason === stopReason;
  const consecutiveSameReason = sameAsPrev ? prev.consecutiveSameReason : 0;

  if (prev?.escalatedToHuman && sameAsPrev) {
    return {
      blocked: { action: "escalate_human", stopReason, reasonLabel: "要対応へエスカレーション済み" },
      countToday,
      consecutiveSameReason,
    };
  }
  if (countToday >= MAX_AUTO_RESUMES_PER_DAY) {
    return {
      blocked: { action: "escalate_human", stopReason, reasonLabel: "自動再開の上限（1日3回）到達" },
      countToday,
      consecutiveSameReason,
    };
  }
  if (consecutiveSameReason >= 1) {
    return {
      blocked: { action: "escalate_human", stopReason, reasonLabel: "同じ停止理由が2回連続" },
      countToday,
      consecutiveSameReason,
    };
  }
  return { countToday, consecutiveSameReason };
}

function checkImmediateEscalation(stopReason: Exclude<SupervisorStopReason, "none">): AutoResumePlan | undefined {
  if (stopReason === "approval_wait") {
    return { action: "escalate_human", stopReason, reasonLabel: "承認待ち（自動承認しません）" };
  }
  if (!isResumableStopReason(stopReason)) {
    return { action: "escalate_human", stopReason, reasonLabel: STOP_REASON_LABELS[stopReason] };
  }
  return undefined;
}

function checkWaitConditions(params: {
  stopReason: ResumableStopReason;
  agent: AgentKind;
  providerStatuses: ProviderAuthQuotaStatus[];
  tracker: AutoResumeTracker | undefined;
  countToday: number;
  nowMs: number;
}): AutoResumePlan | undefined {
  if (params.stopReason === "rate_limit" && isProviderInCooldown(params.agent, params.providerStatuses, Math.floor(params.nowMs / 1000))) {
    return { action: "wait_cooldown", stopReason: params.stopReason };
  }
  const backoffMs = BASE_BACKOFF_MS * Math.pow(2, params.countToday);
  if (params.tracker && params.tracker.lastAttemptAt > 0 && params.nowMs - params.tracker.lastAttemptAt < backoffMs) {
    return { action: "wait_backoff", stopReason: params.stopReason };
  }
  return undefined;
}

function planResumableAfterGuards(params: {
  session: EpicSubItem | QuickStandaloneSession;
  providerStatuses: ProviderAuthQuotaStatus[];
  tracker?: AutoResumeTracker | undefined;
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  stopReason: ResumableStopReason;
  nowMs: number;
}): AutoResumePlan {
  if (!params.autoResumeEnabled || params.autoResumePaused) return { action: "none", stopReason: params.stopReason };
  if (hasQueuedTurnPending(params.session.sessionLogs)) return { action: "wait_backoff", stopReason: params.stopReason };

  const effectiveTracker = params.tracker ?? params.session.autoResumeState;
  const dateKey = formatUtcDateKey(params.nowMs);
  const guard = checkTrackerGuardrails(params.stopReason, effectiveTracker, dateKey);
  if (guard.blocked) return guard.blocked;

  const agent = "assignedAgent" in params.session ? params.session.assignedAgent : params.session.agent;
  const waitPlan = checkWaitConditions({
    stopReason: params.stopReason,
    agent,
    providerStatuses: params.providerStatuses,
    tracker: effectiveTracker,
    countToday: guard.countToday,
    nowMs: params.nowMs,
  });
  if (waitPlan) return waitPlan;

  const nextTracker: AutoResumeTracker = {
    dateKey,
    countToday: guard.countToday + 1,
    lastAttemptAt: params.nowMs,
    consecutiveSameReason: guard.consecutiveSameReason + 1,
    lastStopReason: params.stopReason,
    escalatedToHuman: false,
    probeFailures: 0,
  };
  return {
    action: "enqueue_resume",
    stopReason: params.stopReason,
    prompt: RESUME_PROMPTS[params.stopReason],
    auditNote: `[自動再開] 理由: ${STOP_REASON_LABELS[params.stopReason]} (${nextTracker.countToday}/${MAX_AUTO_RESUMES_PER_DAY}回目)`,
    nextTracker,
  };
}

export function planAutoResumeAction(params: {
  session: EpicSubItem | QuickStandaloneSession;
  isEpicItem?: boolean | undefined;
  managedRunStates: Record<string, string>;
  providerStatuses: ProviderAuthQuotaStatus[];
  tracker?: AutoResumeTracker | undefined;
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  nowMs?: number | undefined;
}): AutoResumePlan {
  const nowMs = params.nowMs ?? Date.now();
  if (isManagedWorking(params.session.id, params.managedRunStates)) return { action: "skip_managed" };
  const stopReason = classifySupervisorStopReason({
    session: params.session,
    managedRunStates: params.managedRunStates,
    nowMs,
  });
  if (stopReason === "none") return { action: "none" };
  const immediate = checkImmediateEscalation(stopReason);
  if (immediate) return immediate;
  if (!isResumableStopReason(stopReason)) return { action: "none", stopReason };
  return planResumableAfterGuards({
    session: params.session,
    providerStatuses: params.providerStatuses,
    tracker: params.tracker,
    autoResumeEnabled: params.autoResumeEnabled,
    autoResumePaused: params.autoResumePaused,
    stopReason,
    nowMs,
  });
}

export function buildAutoResumeQueuedEntry(params: {
  session: EpicSubItem | QuickStandaloneSession;
  prompt: string;
  auditNote: string;
  nowMs: number;
}): SessionLogEntry[] {
  const agent = "assignedAgent" in params.session ? params.session.assignedAgent : params.session.agent;
  const modelId = params.session.modelId ?? "";
  const effort = params.session.effort ?? "medium";
  const queuedTurn: NonNullable<SessionLogEntry["queuedTurn"]> = {
    agent,
    modelId,
    effort,
    approval: params.session.approvalMode ?? "ask_permission",
    subagent: { agent, modelId, effort },
  };
  return [
    {
      id: `${params.session.id}-autoresume-note-${params.nowMs}`,
      role: "tool",
      timestamp: "",
      content: params.auditNote,
      eventKind: "stderr_line",
      isError: false,
    },
    {
      id: `${params.session.id}-autoresume-u-${params.nowMs}`,
      role: "user",
      timestamp: "",
      content: params.prompt,
      queuedTurn,
    },
  ];
}

export interface SessionAttentionView {
  reasonLabel: string;
  questionSummary: string;
  nextActionText: string;
  options: DecisionOption[];
}

export function buildSessionAttentionView(
  session: EpicSubItem | QuickStandaloneSession,
  reasonLabel: string
): SessionAttentionView {
  const nextActionText = "nextActionText" in session ? session.nextActionText : "";
  return {
    reasonLabel,
    questionSummary: session.pulseDigest.blockerReason || nextActionText || reasonLabel,
    nextActionText,
    options: session.pulseDigest.options,
  };
}

function resolveAttentionEventMs(
  session: EpicSubItem | QuickStandaloneSession,
  nowMs: number,
  managedFailure?: ManagedRunFailureInfo
): number {
  return managedFailure?.updatedAtEpochMs ?? session.lastAgentEventAt ?? session.updatedAtRank ?? nowMs;
}

function resolveAttentionLastActionText(session: EpicSubItem | QuickStandaloneSession): string | undefined {
  if (session.prAutopilot?.state.status) return session.prAutopilot.state.status;
  const arCount = session.autoResumeState?.countToday ?? 0;
  return arCount > 0 ? `自動再開 ${arCount}/${MAX_AUTO_RESUMES_PER_DAY}回` : undefined;
}

function buildAttentionFields(params: {
  session: EpicSubItem | QuickStandaloneSession;
  epic?: EpicGroup | undefined;
  reasonLabel: string;
  nowMs: number;
  managedFailure?: ManagedRunFailureInfo | undefined;
}) {
  const { session, epic, reasonLabel, nowMs, managedFailure } = params;
  const eventAtMs = resolveAttentionEventMs(session, nowMs, managedFailure);
  const waitingMs = Math.max(0, nowMs - eventAtMs);
  const blockedWorkCount = epic
    ? Math.max(1, epic.items.filter((i) => resolveSubItemStage(i) !== "done").length)
    : 1;
  const view = buildSessionAttentionView(session, reasonLabel);
  const primaryPr = pickPrimaryPr(resolveLinkedPrs(session));
  return {
    waitingMs,
    blockedWorkCount,
    nextActionText: view.nextActionText,
    questionSummary: view.questionSummary,
    lastActionText: resolveAttentionLastActionText(session),
    prNumber: primaryPr?.number,
    prUrl: primaryPr?.url,
    options: view.options,
    priorityScore: blockedWorkCount * 300_000 + waitingMs,
  };
}

/** PR 自動対応が直している間は、CI 失敗・コンフリクトを人に回さない（エスカレーション後に出す）。 */
function isHeldByPrAutopilot(stopReason: SupervisorStopReason, session: EpicSubItem | QuickStandaloneSession): boolean {
  return stopReason === "ci_or_conflict" && shouldHoldCiConflictAttention(session);
}

/** PR 自動対応がエスカレーションした CI 失敗・コンフリクトには、その理由を添える。 */
function withAutopilotReason(
  label: string,
  stopReason: SupervisorStopReason,
  session: EpicSubItem | QuickStandaloneSession
): string {
  const reason = stopReason === "ci_or_conflict" ? getPrAutopilotEscalationReason(session) : undefined;
  return reason ? `${label}（PR 自動対応: ${reason}）` : label;
}

function resolveSupervisorManagedFailure(
  sessionId: string,
  managedRunFailures?: Record<string, ManagedRunFailureInfo>
): ManagedRunFailureInfo | undefined {
  if (!managedRunFailures) return undefined;
  return managedRunFailures[`orchestrator:${sessionId}`] ?? managedRunFailures[`goal:${sessionId}`];
}

function resolveSessionAgentKind(session: EpicSubItem | QuickStandaloneSession) {
  return "assignedAgent" in session ? session.assignedAgent : session.agent;
}

function resolveAttentionReasonLabel(
  plan: { action: string; reasonLabel?: string },
  stopReason: Exclude<SupervisorStopReason, "none">,
  session: EpicSubItem | QuickStandaloneSession
): string {
  const baseReason =
    plan.action === "escalate_human" && plan.reasonLabel
      ? plan.reasonLabel
      : STOP_REASON_LABELS[stopReason];
  return withAutopilotReason(baseReason, stopReason, session);
}

function toAttentionItem(params: {
  session: EpicSubItem | QuickStandaloneSession;
  isEpicItem: boolean;
  epic?: EpicGroup | undefined;
  managedRunStates: Record<string, string>;
  managedRunFailures?: Record<string, ManagedRunFailureInfo> | undefined;
  providerStatuses: ProviderAuthQuotaStatus[];
  tracker?: AutoResumeTracker | undefined;
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  nowMs: number;
}): AttentionQueueItem | null {
  const { session, isEpicItem, epic, nowMs } = params;
  if (isManagedWorking(session.id, params.managedRunStates)) return null;
  const stopReason = classifySupervisorStopReason({
    session,
    managedRunStates: params.managedRunStates,
    nowMs,
  });
  if (stopReason === "none" || isHeldByPrAutopilot(stopReason, session)) return null;

  const plan = planAutoResumeAction({ ...params, nowMs });
  if (plan.action !== "escalate_human" && params.autoResumeEnabled && !params.autoResumePaused) {
    return null;
  }

  const reasonLabel = resolveAttentionReasonLabel(plan, stopReason, session);
  const managedFailure = resolveSupervisorManagedFailure(session.id, params.managedRunFailures);
  const fields = buildAttentionFields({ session, epic, reasonLabel, nowMs, managedFailure });

  return {
    id: session.id,
    kind: isEpicItem ? "epic_sub_item" : "quick_session",
    epicId: epic?.id,
    epicName: epic?.name,
    title: session.title,
    agent: managedFailure?.agent ?? resolveSessionAgentKind(session),
    stopReason,
    reasonLabel,
    ...fields,
  };
}

export function buildAttentionQueueItems(params: {
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  managedRunStates: Record<string, string>;
  managedRunFailures?: Record<string, ManagedRunFailureInfo> | undefined;
  trackers: Record<string, AutoResumeTracker>;
  providerStatuses: ProviderAuthQuotaStatus[];
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  nowMs?: number | undefined;
}): AttentionQueueItem[] {
  const nowMs = params.nowMs ?? Date.now();
  const items: AttentionQueueItem[] = [];

  for (const epic of params.epics) {
    for (const sub of epic.items) {
      const entry = toAttentionItem({
        session: sub,
        isEpicItem: true,
        epic,
        managedRunStates: params.managedRunStates,
        managedRunFailures: params.managedRunFailures,
        providerStatuses: params.providerStatuses,
        tracker: params.trackers[sub.id] ?? sub.autoResumeState,
        autoResumeEnabled: params.autoResumeEnabled,
        autoResumePaused: params.autoResumePaused,
        nowMs,
      });
      if (entry) items.push(entry);
    }
  }
  for (const qs of params.quickSessions) {
    const entry = toAttentionItem({
      session: qs,
      isEpicItem: false,
      managedRunStates: params.managedRunStates,
      managedRunFailures: params.managedRunFailures,
      providerStatuses: params.providerStatuses,
      tracker: params.trackers[qs.id] ?? qs.autoResumeState,
      autoResumeEnabled: params.autoResumeEnabled,
      autoResumePaused: params.autoResumePaused,
      nowMs,
    });
    if (entry) items.push(entry);
  }

  return items.sort((a, b) => b.priorityScore - a.priorityScore);
}

function buildEscalatedTracker(
  prev: AutoResumeTracker | undefined,
  stopReason: SupervisorStopReason,
  nowMs: number
): AutoResumeTracker {
  return {
    dateKey: prev?.dateKey ?? formatUtcDateKey(nowMs),
    countToday: prev?.countToday ?? 0,
    lastAttemptAt: prev?.lastAttemptAt ?? nowMs,
    consecutiveSameReason: prev?.consecutiveSameReason ?? 1,
    lastStopReason: stopReason,
    escalatedToHuman: true,
  };
}

export function evaluateSupervisorBatch(params: {
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  managedRunStates: Record<string, string>;
  providerStatuses: ProviderAuthQuotaStatus[];
  trackers: Record<string, AutoResumeTracker>;
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  isSessionBusy: (sessionId: string) => boolean;
  nowMs?: number | undefined;
}): {
  nextTrackers: Record<string, AutoResumeTracker>;
  trackerChanged: boolean;
  subEntriesToAppend: Map<string, SessionLogEntry[]>;
  quickEntriesToAppend: Map<string, SessionLogEntry[]>;
  disconnectedChecks: Array<{
    session: EpicSubItem | QuickStandaloneSession;
    epicId?: string | undefined;
    prompt: string;
    auditNote: string;
    nextTracker: AutoResumeTracker;
  }>;
} {
  const nowMs = params.nowMs ?? Date.now();
  const nextTrackers: Record<string, AutoResumeTracker> = { ...params.trackers };
  let trackerChanged = false;
  const subEntriesToAppend = new Map<string, SessionLogEntry[]>();
  const quickEntriesToAppend = new Map<string, SessionLogEntry[]>();
  const disconnectedChecks: Array<{
    session: EpicSubItem | QuickStandaloneSession;
    epicId?: string | undefined;
    prompt: string;
    auditNote: string;
    nextTracker: AutoResumeTracker;
  }> = [];

  const evalOne = (
    session: EpicSubItem | QuickStandaloneSession,
    isEpicItem: boolean,
    epicId?: string
  ) => {
    if (params.isSessionBusy(session.id)) return;
    const plan = planAutoResumeAction({
      session,
      managedRunStates: params.managedRunStates,
      providerStatuses: params.providerStatuses,
      tracker: nextTrackers[session.id] ?? session.autoResumeState,
      autoResumeEnabled: params.autoResumeEnabled,
      autoResumePaused: params.autoResumePaused,
      nowMs,
    });
    if (plan.action === "enqueue_resume") {
      if (plan.stopReason === "disconnected") {
        disconnectedChecks.push({
          session,
          epicId,
          prompt: plan.prompt,
          auditNote: plan.auditNote,
          nextTracker: plan.nextTracker,
        });
        return;
      }
      nextTrackers[session.id] = plan.nextTracker;
      trackerChanged = true;
      const target = isEpicItem ? subEntriesToAppend : quickEntriesToAppend;
      target.set(
        session.id,
        buildAutoResumeQueuedEntry({ session, prompt: plan.prompt, auditNote: plan.auditNote, nowMs })
      );
      return;
    }
    const prev = nextTrackers[session.id] ?? session.autoResumeState;
    if (plan.action !== "escalate_human" || prev?.escalatedToHuman) return;
    nextTrackers[session.id] = buildEscalatedTracker(prev, plan.stopReason, nowMs);
    trackerChanged = true;
  };

  params.epics.forEach((ep) => ep.items.forEach((it) => evalOne(it, true, ep.id)));
  params.quickSessions.forEach((qs) => evalOne(qs, false, undefined));
  return { nextTrackers, trackerChanged, subEntriesToAppend, quickEntriesToAppend, disconnectedChecks };
}

export const MAX_PROBE_FAILURES = 3;

export type DisconnectedProbeOutcome =
  | { action: "resume_polling"; processStatus: string }
  | { action: "enqueue_resume"; reason: string }
  | { action: "probe_failed"; reason: string };

export function classifyDisconnectedProbeResult(params: {
  ok: boolean;
  httpStatus: number;
  data: Record<string, unknown> | null;
  fetchFailed?: boolean | undefined;
}): DisconnectedProbeOutcome {
  if (params.fetchFailed) {
    return { action: "probe_failed", reason: "fetch_error" };
  }
  if (params.httpStatus === 404) {
    return { action: "enqueue_resume", reason: "not_found" };
  }
  if (!params.ok || !params.data) {
    return { action: "probe_failed", reason: `http_${params.httpStatus}` };
  }
  const procStatus =
    typeof params.data["process_status"] === "string" ? params.data["process_status"] : "";
  if (procStatus === "running" || procStatus === "awaiting_approval" || procStatus === "starting") {
    return { action: "resume_polling", processStatus: procStatus };
  }
  if (procStatus === "completed" || procStatus === "failed" || procStatus === "idle") {
    return { action: "enqueue_resume", reason: procStatus };
  }
  return { action: "probe_failed", reason: "unreadable_status" };
}

export function recordDisconnectedProbeFailure(
  prev: AutoResumeTracker | undefined,
  nowMs = Date.now()
): AutoResumeTracker {
  const dateKey = formatUtcDateKey(nowMs);
  const base = prev ?? {
    dateKey,
    countToday: 0,
    lastAttemptAt: nowMs,
    consecutiveSameReason: 0,
  };
  const countToday = base.dateKey === dateKey ? base.countToday : 0;
  const probeFailures = (base.probeFailures ?? 0) + 1;
  const escalated = probeFailures >= MAX_PROBE_FAILURES;
  return {
    dateKey,
    countToday,
    lastAttemptAt: base.lastAttemptAt,
    consecutiveSameReason: base.consecutiveSameReason,
    lastStopReason: escalated ? "disconnected" : base.lastStopReason,
    escalatedToHuman: Boolean(base.escalatedToHuman) || escalated,
    probeFailures,
  };
}

export function resetAutoResumeProgress(
  prev: AutoResumeTracker | undefined,
  nowMs = Date.now()
): AutoResumeTracker | undefined {
  if (!prev) return undefined;
  const dateKey = formatUtcDateKey(nowMs);
  const countToday = prev.dateKey === dateKey ? prev.countToday : 0;
  return {
    dateKey,
    countToday,
    lastAttemptAt: prev.lastAttemptAt,
    consecutiveSameReason: 0,
    lastStopReason: undefined,
    escalatedToHuman: false,
    probeFailures: 0,
  };
}

export function shouldSendTurnCompletionNotification(params: {
  isManagedWorker: boolean;
  notifyNeedsDecisionOnly: boolean;
  finalStatus: string;
  stopReason?: SessionStopReason | undefined;
}): boolean {
  if (params.isManagedWorker || params.notifyNeedsDecisionOnly) return false;
  if (params.finalStatus !== "completed") return false;
  if (params.stopReason && params.stopReason !== "none") return false;
  return true;
}
