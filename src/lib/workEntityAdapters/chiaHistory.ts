import type {
  ChiaChatLlmError,
  ChiaChatMessage,
  ChiaHistoryEntry,
  ChiaOperationRecord,
} from "../chia";
import { formatChiaOutcomeLabel } from "../chiaLabels";
import type {
  ActivityItem,
  ConversationItem,
  WorkEntityFailure,
  WorkEntityRef,
} from "../workEntity";

function toFailureFromChatError(error: ChiaChatLlmError): WorkEntityFailure {
  return {
    kindLabel: error.kindLabel,
    providerLabel: error.providerLabel,
    reason: error.reason,
    recoveryAction: error.recoveryAction,
    authRequired: error.authRequired,
    retryable: error.retryable,
  };
}

export function toConversationItem(message: ChiaChatMessage): ConversationItem {
  return {
    id: message.id,
    role: message.role,
    content: message.content,
    timestampEpoch: message.timestampEpoch > 0 ? message.timestampEpoch : undefined,
    provider: message.provider,
    modelId: message.modelId,
    failure: message.llmError ? toFailureFromChatError(message.llmError) : undefined,
    delegatedTasks: message.delegatedTasks,
  };
}

function fromHistoryEntry(
  entry: ChiaHistoryEntry,
  sessionRefs: ReadonlyMap<string, WorkEntityRef>
): ActivityItem {
  return {
    id: `history:${entry.id}`,
    timestampEpoch: entry.timestampEpoch,
    lastTimestampEpoch: entry.lastTimestampEpoch,
    count: entry.count,
    category: entry.eventType === "patrol" ? "patrol" : "decision",
    outcome: entry.eventType,
    outcomeLabel: formatChiaOutcomeLabel(entry.eventType),
    summary: entry.summary,
    reason: entry.reason || undefined,
    target: entry.sessionId ? sessionRefs.get(entry.sessionId) : undefined,
    projectName: entry.projectName,
  };
}

function fromOperationRecord(record: ChiaOperationRecord): ActivityItem {
  const operationLabel = record.operationLabel || record.operation;
  return {
    id: `operation:${record.id}`,
    timestampEpoch: record.timestampEpoch,
    category: "operation",
    outcome: record.outcome,
    outcomeLabel: formatChiaOutcomeLabel(record.outcome),
    summary: `${operationLabel} (${record.targetId})`,
    reason: record.reason || undefined,
    projectName: record.projectName || undefined,
  };
}

function latestEpoch(item: ActivityItem): number {
  return item.lastTimestampEpoch ?? item.timestampEpoch;
}

/** 巡回・判断の履歴と操作の記録を1本にし、新しい順に並べる。同時刻は入力の順（操作の記録が先）を保つ。 */
export function toActivityItems(
  history: readonly ChiaHistoryEntry[],
  records: readonly ChiaOperationRecord[],
  sessionRefs: ReadonlyMap<string, WorkEntityRef> = new Map()
): ActivityItem[] {
  return [
    ...records.map(fromOperationRecord),
    ...history.map((entry) => fromHistoryEntry(entry, sessionRefs)),
  ].sort((a, b) => latestEpoch(b) - latestEpoch(a));
}
