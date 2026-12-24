import { describeExecutionError } from "../executionError";
import { AGENT_LABELS } from "../modelCatalog";
import {
  findLatestErrorSinceLastUser,
  resolveManagedStatusForSession,
  resolveQuickSessionPlacement,
  resolveSubItemPlacement,
  type BoardPlacementResult,
} from "../sessionStatus";
import { resolveSessionStatusIndicator } from "../sessionStatusIndicator";
import { isAgentKind } from "../workspaceGuards";
import type {
  ConversationSource,
  WorkEntity,
  WorkEntityAction,
  WorkEntityApproval,
  WorkEntityFailure,
  WorkEntityRef,
  WorkEntityStatus,
} from "../workEntity";
import type {
  AgentKind,
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
  SessionLogEntry,
} from "../../types/kanban";

const EMPTY_LOGS: readonly SessionLogEntry[] = [];

function toEpochSeconds(epochMs: number | undefined): number | undefined {
  return epochMs === undefined ? undefined : Math.floor(epochMs / 1000);
}

/**
 * 古い保存データでは agent が欠けていることがある。サイドバーの行がこの関数を毎回呼ぶので、
 * 表に無い値でも落ちないようにする。
 */
function providerLabelOf(agent: unknown): string {
  if (isAgentKind(agent)) return AGENT_LABELS[agent].short || agent;
  return typeof agent === "string" ? agent : "";
}

/** 失敗バナー（`SessionFailureBanner`）と同じ分類で、最新ターンの失敗を写す。 */
export function resolveSessionFailure(
  logs: SessionLogEntry[] | undefined,
  agent: AgentKind
): WorkEntityFailure | undefined {
  const entry = findLatestErrorSinceLastUser(logs);
  if (!entry?.content.trim()) return undefined;
  const desc = describeExecutionError(entry.content);
  return {
    kindLabel: desc.title,
    providerLabel: providerLabelOf(agent),
    reason: desc.message,
    recoveryAction: desc.nextAction,
    authRequired: desc.kind === "auth",
    retryable: desc.action === "retry",
  };
}

function toSessionStatus(
  placement: BoardPlacementResult,
  detail: string | undefined,
  session: { sessionLogs?: SessionLogEntry[] | undefined; lastAgentEventAt?: number | undefined },
  agent: AgentKind
): WorkEntityStatus {
  const indicator = resolveSessionStatusIndicator(placement);
  return {
    tone: indicator.tone,
    label: indicator.label,
    stopReason: placement.badge.stopReason,
    detail: detail || undefined,
    failure: resolveSessionFailure(session.sessionLogs, agent),
    updatedAtEpoch: toEpochSeconds(session.lastAgentEventAt),
  };
}

function toSessionApprovals(
  sessionId: string,
  session: QuickStandaloneSession | EpicSubItem
): readonly WorkEntityApproval[] {
  const approval = session.pendingApproval;
  if (!approval || approval.resolved) return [];
  return [{ kind: "session_tool", sessionId, approval }];
}

function buildSessionActions(params: {
  title: string;
  isRunning: boolean;
  stopping: boolean;
  pinned: boolean | undefined;
}): readonly WorkEntityAction[] {
  const { title } = params;
  const actions: WorkEntityAction[] = [
    { request: { id: "open" }, label: "開く", scope: "entity" },
    { request: { id: "rename" }, label: "タイトルを編集", ariaLabel: `${title} のタイトルを編集`, scope: "entity" },
  ];
  if (params.pinned !== undefined) {
    actions.push({
      request: { id: "pin" },
      label: params.pinned ? "ピン留めを解除" : "ピン留め",
      ariaLabel: params.pinned ? `${title} のピン留めを解除` : `${title} をピン留め`,
      active: params.pinned,
      scope: "entity",
    });
  }
  actions.push({
    request: { id: "archive" },
    label: "このセッションをアーカイブ",
    ariaLabel: `${title} をアーカイブ`,
    scope: "entity",
  });
  if (params.isRunning || params.stopping) {
    actions.push({
      request: { id: "stop_session" },
      label: "停止",
      ariaLabel: `${title} を停止`,
      disabledReason: params.stopping ? "停止しています" : undefined,
      scope: "entity",
      tone: "danger",
    });
  }
  return actions;
}

export interface SessionAdapterContext {
  projectId?: string | undefined;
  managedRunStates?: Record<string, string> | undefined;
  /**
   * 行ごとに解決済みの Orchestrator / Goal の状態。渡すと `managedRunStates` は引かない。
   * サイドバーの行は、他のセッションの状態が変わっただけでは組み立て直さないようにこちらを使う。
   */
  managedStatus?: string | undefined;
  /** 停止を要求して応答を待っているセッション。停止ボタンを押せない状態にする。 */
  stoppingSessionId?: string | undefined;
}

function managedStatusOf(sessionId: string, context: SessionAdapterContext): string | undefined {
  if ("managedStatus" in context) return context.managedStatus;
  return resolveManagedStatusForSession(sessionId, context.managedRunStates);
}

export function fromQuickSession(
  session: QuickStandaloneSession,
  context: SessionAdapterContext = {}
): WorkEntity {
  const managedStatus = managedStatusOf(session.id, context);
  const placement = resolveQuickSessionPlacement(session, managedStatus);
  const pinned = Boolean(session.pinned);
  return {
    ref: { kind: "quick_session", sessionId: session.id, projectId: context.projectId },
    title: session.title,
    agent: session.agent,
    status: toSessionStatus(placement, session.summary, session, session.agent),
    actions: buildSessionActions({
      title: session.title,
      isRunning: placement.badge.isRunning,
      stopping: context.stoppingSessionId === session.id,
      pinned,
    }),
    approvals: toSessionApprovals(session.id, session),
    extension: { kind: "quick_session", session, pinned },
  };
}

export function fromEpicSubItem(
  item: EpicSubItem,
  epic: EpicGroup,
  context: SessionAdapterContext = {}
): WorkEntity {
  const managedStatus = managedStatusOf(item.id, context);
  const placement = resolveSubItemPlacement(item, managedStatus);
  return {
    ref: { kind: "epic_sub_item", sessionId: item.id, epicId: epic.id, projectId: context.projectId },
    title: item.title,
    agent: item.assignedAgent,
    status: toSessionStatus(placement, item.stateSummary, item, item.assignedAgent),
    actions: buildSessionActions({
      title: item.title,
      isRunning: placement.badge.isRunning,
      stopping: context.stoppingSessionId === item.id,
      pinned: undefined,
    }),
    approvals: toSessionApprovals(item.id, item),
    extension: { kind: "epic_sub_item", item, epicName: epic.name },
  };
}

/**
 * セッションの会話。重いセッションは `logsLoaded: false` のスタブで保存されるので、
 * App の遅延読込と同じ条件（外部化されたログがある）のときだけ未読込として扱う。
 */
export function toSessionConversation(
  session: QuickStandaloneSession | EpicSubItem,
  load: () => Promise<void>,
  loading: boolean
): ConversationSource {
  const sessionId = session.id;
  const needsHydration = session.logsLoaded === false && (session.externalizedLogCount ?? 0) > 0;
  if (!needsHydration) {
    return { kind: "session_logs", sessionId, source: { state: "ready", items: session.sessionLogs ?? EMPTY_LOGS } };
  }
  return {
    kind: "session_logs",
    sessionId,
    source: loading ? { state: "loading" } : { state: "not_loaded", load },
  };
}

/** `ChiaBotTask.sessionId`（依頼元）から親の参照を引くための索引。 */
export function buildSessionRefIndex(
  entities: readonly WorkEntity[]
): ReadonlyMap<string, WorkEntityRef> {
  const index = new Map<string, WorkEntityRef>();
  for (const entity of entities) {
    const { ref } = entity;
    if (ref.kind === "quick_session" || ref.kind === "epic_sub_item") index.set(ref.sessionId, ref);
  }
  return index;
}
