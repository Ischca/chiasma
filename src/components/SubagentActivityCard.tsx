import { useEffect, type Dispatch, type SetStateAction } from "react";
import { apiJson } from "../lib/api";
import { isAssistantReplyEntry, processIncomingStreamEvents, type DelegatedSubagent, type StreamRawEvent } from "../lib/sessionStream";
import type { SubagentExecution } from "../lib/subagentTasks";
import { MarkdownMessage } from "./MarkdownMessage";
import { PolishedMarkdown } from "./PolishedMarkdown";

const statusLabels: Record<string, string> = {
  pending: "未着手",
  pending_init: "起動中",
  launched: "起動済み",
  running: "実行中",
  awaiting_approval: "承認待ち",
  completed: "完了",
  failed: "失敗",
  errored: "失敗",
  interrupted: "中断",
  stopped: "停止",
  shutdown: "終了",
  not_found: "実行を確認できません",
};

export const subagentStatusLabel = (status: string) => statusLabels[status] ?? "状態確認中";

export function SubagentExecutionObserver({
  executionId, onUpdate,
}: {
  executionId: string;
  onUpdate: Dispatch<SetStateAction<Record<string, SubagentExecution>>>;
}) {
  useEffect(() => {
    const abort = new AbortController();
    let timeout: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      try {
        const record = await apiJson<{ status: string; events?: StreamRawEvent[] | undefined; pid?: number | undefined; external_session_id?: string | null | undefined }>(
          `/api/subagent/execution/${encodeURIComponent(executionId)}`, { signal: abort.signal },
        );
        if (abort.signal.aborted) return;
        const logs = processIncomingStreamEvents({
          sessionId: executionId,
          batchKey: "child",
          rawEvents: record.events ?? [],
        }).newLogEntries;
        const nextPid = record.pid || undefined;
        const nextExternalSessionId = record.external_session_id || undefined;
        onUpdate((previous) => {
          const existing = previous[executionId];
          if (
            existing &&
            existing.status === record.status &&
            existing.logs.length === logs.length &&
            existing.logs.at(-1)?.content === logs.at(-1)?.content &&
            existing.pid === nextPid &&
            existing.externalSessionId === nextExternalSessionId
          ) {
            return previous;
          }
          return {
            ...previous,
            [executionId]: {
              status: record.status,
              logs,
              pid: nextPid,
              externalSessionId: nextExternalSessionId,
            },
          };
        });
        if (!["pending", "pending_init", "launched", "running", "awaiting_approval"].includes(record.status)) return;
      } catch {
        if (abort.signal.aborted) return;
      }
      timeout = setTimeout(poll, 1500);
    };
    void poll();
    return () => {
      abort.abort();
      clearTimeout(timeout);
    };
  }, [executionId, onUpdate]);
  return null;
}

export function withSubagentExecution<Child extends DelegatedSubagent>(child: Child, record?: SubagentExecution): Child {
  if (!record) return child;
  const active = record.status === "running" || record.status === "awaiting_approval";
  return {
    ...child,
    ...record,
    result: (active ? undefined : record.logs.filter(isAssistantReplyEntry).at(-1)?.content) ?? child.result,
  };
}

const ACTIVE_SUBAGENT_STATUSES = new Set(["pending", "pending_init", "launched", "running", "awaiting_approval"]);
const FAILED_SUBAGENT_STATUSES = new Set(["failed", "errored", "not_found"]);

export function getSubagentStatusTone(status: string): "running" | "failed" | "completed" | "idle" {
  if (ACTIVE_SUBAGENT_STATUSES.has(status)) return "running";
  if (FAILED_SUBAGENT_STATUSES.has(status)) return "failed";
  if (status === "completed") return "completed";
  return "idle";
}

function extractTimeRange(logs: DelegatedSubagent["logs"]): string {
  const timestamps = logs.map((l) => l.timestamp.trim()).filter(Boolean);
  const firstTs = timestamps[0] ?? "";
  const lastTs = timestamps.at(-1) ?? "";
  return firstTs && lastTs && firstTs !== lastTs ? `${firstTs}〜${lastTs}` : lastTs;
}

export function summarizeSubagentProgress(child: Pick<DelegatedSubagent, "logs" | "result" | "prompt">): {
  summary: string;
  timeText: string;
} {
  const logs = child.logs;
  const lastContent = [...logs].reverse().find((l) => l.content.trim())?.content ?? "";
  const rawSummary = (lastContent || child.result || child.prompt || "").replace(/\s+/g, " ").trim();
  const summary = rawSummary.length > 72 ? `${rawSummary.slice(0, 72)}…` : rawSummary;
  const stepText = logs.length > 0 ? `${logs.length}件` : "";
  const timeText = [extractTimeRange(logs), stepText].filter(Boolean).join(" · ");
  return { summary, timeText };
}

function SubagentCardFoldBody({
  child,
  showResult,
  live,
  batchKey,
}: {
  child: DelegatedSubagent;
  showResult: boolean;
  live: boolean;
  batchKey: string;
}) {
  return (
    <div className="chat-turn-history-body">
      {child.id && <code className="chat-subagent-id">{child.id}</code>}
      {child.prompt && child.prompt !== child.title && <MarkdownMessage text={child.prompt} />}
      {!!child.statusHistory?.length && (
        <ol className="chat-subagent-status-history" aria-label="状態の履歴">
          {child.statusHistory.map((status, index) => (
            <li key={index}>{statusLabels[status] ?? status}</li>
          ))}
        </ol>
      )}
      {!showResult && child.result && <PolishedMarkdown text={child.result} live={live} batchKey={batchKey} />}
    </div>
  );
}

function replyPolishProps(child: DelegatedSubagent): { live: boolean; batchKey: string } {
  return {
    live: ACTIVE_SUBAGENT_STATUSES.has(child.status),
    batchKey: `subagent:${child.executionId ?? child.id ?? child.title}`,
  };
}

export function SubagentActivityCard({
  child, onOpenDetails, showResult = false,
}: {
  child: DelegatedSubagent;
  onOpenDetails?: (() => void) | undefined;
  showResult?: boolean | undefined;
}) {
  const { live, batchKey } = replyPolishProps(child);
  const tone = getSubagentStatusTone(child.status);
  const { summary, timeText } = summarizeSubagentProgress(child);
  return (
    <div className={`chat-subagent is-${tone}`} data-subagent-id={child.id} data-status-tone={tone}>
      <details className="chat-turn-history-fold">
        <summary className="chat-turn-history-toggle">
          <span className={`chat-subagent-marker is-${tone}`} aria-hidden="true" />
          <span className="chat-turn-history-title">{child.title}</span>
          {summary && <span className="chat-subagent-summary">{summary}</span>}
          {timeText && <span className="chat-subagent-time">{timeText}</span>}
          <span className={`chat-turn-history-count is-${tone}`}>{subagentStatusLabel(child.status)}</span>
        </summary>
        <SubagentCardFoldBody child={child} showResult={showResult} live={live} batchKey={batchKey} />
      </details>
      {onOpenDetails && (
        <button type="button" className="chat-subagent-open" onClick={onOpenDetails}
          aria-label={`${child.title}の個別ログを開く`}>
          個別ログを開く
        </button>
      )}
      {showResult && child.result && (
        <PolishedMarkdown className="chat-subagent-result" text={child.result} live={live} batchKey={batchKey} />
      )}
    </div>
  );
}
