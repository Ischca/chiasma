import { isJsonRecord } from "./workspaceGuards";
import { isPrStateClosed, isPrStateMerged, resolveLinkedPrs } from "./sessionLinks";
import {
  isSessionDone,
  isSessionRunning,
  resolveManagedStatusForSession,
  type SessionStatusInput,
} from "./sessionStatus";
import type {
  EpicSubItem,
  ItemHealth,
  ManualCompletionRecord,
  QuickStandaloneSession,
  WorkStage,
} from "../types/kanban";

type CompletionInput = SessionStatusInput & {
  manualCompletion?: ManualCompletionRecord | undefined;
};

const WORK_STAGES: ReadonlySet<string> = new Set(["todo", "in_progress", "in_review", "done"]);
const QUICK_STATUSES: ReadonlySet<string> = new Set(["idle", "running", "needs_decision", "done"]);
const ITEM_HEALTHS: ReadonlySet<string> = new Set([
  "running_in_worktree",
  "ready_for_review",
  "needs_decision",
  "draft_conflict",
  "draft_ci_failed",
  "merged_unreleased",
]);

/** 紐付いた PR のうち、まだマージも Close もされていないもの。 */
export function hasOpenLinkedPr(input: CompletionInput): boolean {
  return resolveLinkedPrs(input).some((pr) => !isPrStateMerged(pr.state) && !isPrStateClosed(pr.state));
}

/** 完了済みでなく、実行中でもなく、開いている PR もない。未マージのまま Close された PR だけなら対象。 */
export function canCompleteManually(input: CompletionInput): boolean {
  if (isSessionDone(input) || isSessionRunning(input)) return false;
  if (input.streamPid !== undefined) return false;
  if (input.pendingApproval && !input.pendingApproval.resolved) return false;
  return !hasOpenLinkedPr(input);
}

/** Orchestrator・Goal の実行状態（managedRunStates）を反映したうえで、手動完了できるかを判定する。 */
export function canCompleteManuallyWithManagedStatus(
  input: CompletionInput & { id: string },
  managedRunStates: Record<string, string> | undefined
): boolean {
  return canCompleteManually(withManagedStatus(input, managedRunStates));
}

export function withManagedStatus<T extends { id: string }>(
  input: T,
  managedRunStates: Record<string, string> | undefined
): T & { managedStatus?: string | undefined } {
  const managedStatus = resolveManagedStatusForSession(input.id, managedRunStates);
  return managedStatus === undefined ? input : { ...input, managedStatus };
}

export function isManuallyCompleted(input: {
  manualCompletion?: ManualCompletionRecord | undefined;
}): boolean {
  return input.manualCompletion !== undefined;
}

export function completeQuickManually(
  qs: QuickStandaloneSession,
  now: number
): QuickStandaloneSession {
  return {
    ...qs,
    stage: "done",
    status: "done",
    manualCompletion: { completedAt: now, prevStage: qs.stage, prevStatus: qs.status },
  };
}

/** health を ready_for_review にするのは、needs_decision のままだと自動アーカイブの対象外になるため。 */
export function completeSubItemManually(item: EpicSubItem, now: number): EpicSubItem {
  return {
    ...item,
    stage: "done",
    health: "ready_for_review",
    manualCompletion: { completedAt: now, prevStage: item.stage, prevHealth: item.health },
  };
}

/** 手動完了を取り消し、記録した元の値へ戻す。記録がなければそのまま返す。ターン開始時の再開にも使う。 */
export function releaseQuickManualCompletion(qs: QuickStandaloneSession): QuickStandaloneSession {
  const { manualCompletion: record, stage: _stage, ...rest } = qs;
  if (!record) return qs;
  return {
    ...rest,
    ...(record.prevStage ? { stage: record.prevStage } : {}),
    status: record.prevStatus ?? "idle",
  };
}

export function releaseSubItemManualCompletion(item: EpicSubItem): EpicSubItem {
  const { manualCompletion: record, stage: _stage, ...rest } = item;
  if (!record) return item;
  return {
    ...rest,
    ...(record.prevStage ? { stage: record.prevStage } : {}),
    health: record.prevHealth ?? "ready_for_review",
  };
}

function isWorkStage(value: unknown): value is WorkStage {
  return typeof value === "string" && WORK_STAGES.has(value);
}

function isQuickStatus(value: unknown): value is NonNullable<ManualCompletionRecord["prevStatus"]> {
  return typeof value === "string" && QUICK_STATUSES.has(value);
}

function isItemHealth(value: unknown): value is ItemHealth {
  return typeof value === "string" && ITEM_HEALTHS.has(value);
}

/** 保存データから手動完了の記録を復元する。壊れていれば捨てる（完了表示は stage が持つ）。 */
export function parseManualCompletion(value: unknown): ManualCompletionRecord | undefined {
  if (!isJsonRecord(value)) return undefined;
  const at = value["completedAt"];
  if (typeof at !== "number" || !Number.isFinite(at)) return undefined;
  const record: ManualCompletionRecord = { completedAt: at };
  const prevStage = value["prevStage"];
  const prevStatus = value["prevStatus"];
  const prevHealth = value["prevHealth"];
  if (isWorkStage(prevStage)) record.prevStage = prevStage;
  if (isQuickStatus(prevStatus)) record.prevStatus = prevStatus;
  if (isItemHealth(prevHealth)) record.prevHealth = prevHealth;
  return record;
}
