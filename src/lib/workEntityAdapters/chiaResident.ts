import {
  isFailureOutcome,
  type ChiaActivityPhase,
  type ChiaActivityState,
  type ChiaLlmErrorInfo,
  type ChiaOperationsResponse,
  type ChiaStatusResponse,
} from "../chia";
import { formatChiaTargetLabel, resolveVisibleChiaLlmError } from "../chiaLabels";
import { isAgentKind } from "../workspaceGuards";
import type {
  WorkEntity,
  WorkEntityAction,
  WorkEntityApproval,
  WorkEntityFailure,
  WorkEntityStatus,
  WorkEntityStopReason,
  WorkEntityTone,
} from "../workEntity";

export const CHIA_RESIDENT_TITLE = "Chia";

/** 設計書 3.1 の対応表。認証エラーと、完了したが失敗だった場合は `resolveChiaResidentTone` で上書きする。 */
const PHASE_STATUS: Record<ChiaActivityPhase, { tone: WorkEntityTone; stopReason: WorkEntityStopReason }> = {
  monitoring: { tone: "idle", stopReason: "none" },
  judging: { tone: "running", stopReason: "none" },
  delegating: { tone: "running", stopReason: "none" },
  executing: { tone: "running", stopReason: "none" },
  waiting_human: { tone: "attention", stopReason: "chia_approval_wait" },
  completed: { tone: "done", stopReason: "none" },
  paused: { tone: "paused", stopReason: "chia_paused" },
  disabled: { tone: "paused", stopReason: "chia_disabled" },
  disconnected: { tone: "offline", stopReason: "disconnected" },
};

export function resolveChiaResidentTone(
  activity: ChiaActivityState,
  llmError: ChiaLlmErrorInfo | undefined
): { tone: WorkEntityTone; stopReason: WorkEntityStopReason } {
  if (llmError?.authRequired) return { tone: "auth", stopReason: "auth_required" };
  if (activity.phase === "completed" && isFailureOutcome(activity.latestOutcome?.outcome)) {
    return { tone: "attention", stopReason: "error" };
  }
  return PHASE_STATUS[activity.phase];
}

export function toWorkEntityFailureFromChiaLlmError(error: ChiaLlmErrorInfo): WorkEntityFailure {
  return {
    kindLabel: error.kindLabel,
    providerLabel: error.providerLabel,
    reason: error.reason,
    recoveryAction: error.recoveryAction,
    authRequired: error.authRequired,
    // Chia は「再評価」で同じ判断をやり直せる。
    retryable: true,
  };
}

function resolveAttentionCount(
  activity: ChiaActivityState,
  status: ChiaStatusResponse | null,
  pendingApprovals: number
): number | undefined {
  if (activity.phase !== "waiting_human") return undefined;
  return status?.runtimeSummary?.pendingApprovalCount ?? pendingApprovals;
}

function buildResidentActions(
  activity: ChiaActivityState,
  status: ChiaStatusResponse | null,
  failure: WorkEntityFailure | undefined
): readonly WorkEntityAction[] {
  const paused = activity.phase === "paused" || Boolean(status?.paused);
  const actions: WorkEntityAction[] = [
    { request: { id: "open" }, label: "開く", scope: "entity" },
    paused
      ? { request: { id: "resume_resident" }, label: "再開", scope: "global", tone: "primary" }
      : { request: { id: "pause_resident" }, label: "一時停止", scope: "global" },
  ];
  if (failure) actions.push({ request: { id: "retry_evaluate" }, label: "再評価", scope: "entity" });
  actions.push({ request: { id: "open_settings" }, label: "モデル・外見設定", scope: "entity" });
  if (failure?.authRequired) {
    actions.push({
      request: { id: "open_provider_login" },
      label: "認証設定を開く",
      scope: "entity",
      tone: "primary",
    });
  }
  return actions;
}

export interface ChiaResidentAdapterInput {
  activity: ChiaActivityState;
  status: ChiaStatusResponse | null;
  operations: ChiaOperationsResponse | null;
}

export function fromChiaResident(input: ChiaResidentAdapterInput): WorkEntity {
  const { activity, status, operations } = input;
  const llmError = resolveVisibleChiaLlmError(activity, status);
  const failure = llmError ? toWorkEntityFailureFromChiaLlmError(llmError) : undefined;
  const approvals: WorkEntityApproval[] = (operations?.approvals ?? [])
    .filter((item) => item.status === "pending")
    .map((item) => ({ kind: "chia_operation", item }));
  const targetLabel = formatChiaTargetLabel(activity);
  const { tone, stopReason } = resolveChiaResidentTone(activity, llmError);
  const entityStatus: WorkEntityStatus = {
    tone,
    label: activity.label,
    stopReason,
    attentionCount: resolveAttentionCount(activity, status, approvals.length),
    detail: targetLabel ? `${targetLabel} · ${activity.workSummary}` : activity.workSummary,
    failure,
    updatedAtEpoch: activity.updatedAtEpoch,
  };
  const agent = status?.modelSpec?.agent;
  return {
    ref: { kind: "chia_resident" },
    title: CHIA_RESIDENT_TITLE,
    agent: isAgentKind(agent) ? agent : undefined,
    status: entityStatus,
    actions: buildResidentActions(activity, status, failure),
    approvals,
    extension: {
      kind: "chia_resident",
      appearance: status?.appearance,
      activeBotCount: activity.activeBotCount,
      phase: activity.phase,
    },
  };
}
