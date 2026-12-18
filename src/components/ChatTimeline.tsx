import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ExecutionError } from "./ExecutionError";
import { describeExecutionError, findFailureDiagnostic, isGenericExitError } from "../lib/executionError";
import { latestRunTurnId, runAwaitsAnswer, shouldRenderSubmissionReply, stopReasonTurnId } from "../lib/orchestratorTimeline";
import { appendStreamLogEntries, collectDelegatedSubagents, isAssistantReplyEntry, matchToolResults, processIncomingStreamEvents, type DelegatedSubagent } from "../lib/sessionStream";
import type {
  AgentKind,
  ChatImageAttachment,
  ProviderAuthQuotaStatus,
  SessionLogEntry,
} from "../types/kanban";
import { BRIDGE_BASE_URL, withAuthUrl } from "../lib/api";
import {
  formatRunElapsed,
  describeQueuedBubble,
  resolveRunActivity,
  type RunClock,
  type TurnDeliveryView,
} from "../lib/queuedTurns";
import { useStickToBottom } from "../hooks/useStickToBottom";
import { ImagePreview } from "./ImagePreview";
import {
  aggregateDiagnosticEntries,
  classifyDiagnostic,
  type AggregatedDiagnosticItem,
} from "../lib/diagnostics";
import {
  IconAlertTriangle,
  IconChevronDown,
  IconClock,
  IconCopy,
  IconDiff,
  IconInfo,
  IconLightbulb,
  IconTerminal,
  IconThumbDown,
  IconThumbUp,
  IconXCircle,
} from "./Icons";
import { GoalPanel, type ContinuousGoal, type GoalSessionConfig } from "./GoalPanel";
import { GoalApprovalCards } from "./GoalApprovalCards";
import { MarkdownMessage } from "./MarkdownMessage";
import { ReplyPolishBadge } from "./ReplyPolishBadge";
import { useReplyPolish } from "../hooks/useReplyPolish";
import { ReplyTurnProvider } from "../lib/replyHooks/ReplyPolishContext";
import { markReplyBatchLive } from "../lib/replyHooks/runtime";
import { A2UISurfaceRenderer, type A2UIActionHandler } from "./A2UISurfaceRenderer";
import { SubagentActivityCard, SubagentExecutionObserver, withSubagentExecution } from "./SubagentActivityCard";
import { SubagentPane, type SubagentPaneGroup } from "./SubagentPane";
import { activityReply } from "../lib/managedActivityReply";
import { collectDelegatedTasks, collectOrchestratorTasks, withDelegatedExecutions, type SubagentExecution } from "../lib/subagentTasks";
import {
  OrchestratorQuestionPanel,
  OrchestratorRunCard,
  OrchestratorRunControls,
  type OrchestratorActivity,
  type OrchestratorRun,
  type OrchestratorSessionConfig,
  useSessionOrchestratorRuns,
} from "./OrchestratorPanel";

export interface ChatTimelineProps {
  logs: SessionLogEntry[];
  isRunning: boolean;
  sessionTitle: string;
  agentLabel: string;
  lastError?: string | null | undefined;
  lastDurationMs?: number | undefined;
  totalCostUsdMicros?: number | undefined;
  onRetry?: (() => void) | undefined;
  onResendCancelled?: ((turnId: string) => void) | undefined;
  onSendQueuedNow?: ((turnId: string) => void) | undefined;
  onChooseModel?: (() => void) | undefined;
  providerStatuses?: ProviderAuthQuotaStatus[] | undefined;
  currentAgent?: AgentKind | undefined;
  onSwitchModelAndRetry?: ((agent: AgentKind, modelId: string) => void) | undefined;
  onCopyText: (text: string) => void;
  onFeedback?: ((rating: "up" | "down") => void) | undefined;
  onA2UIAction?: A2UIActionHandler | undefined;
  extraTrailingContent?: React.ReactNode;
  /** Per-session orchestrator polling config; anchors each run under its triggering user turn. */
  orchestratorSession?: OrchestratorSessionConfig | undefined;
  /** Goal controls and activity, anchored under the corresponding user turn. */
  goalSession?: GoalSessionConfig | undefined;
  subagentPaneHost?: HTMLElement | null | undefined;
  onOpenSubagentPane?: (() => void) | undefined;
  /** 先頭の送信待ちターンの配送状態。一致するターンだけに渡る。 */
  turnDelivery?: TurnDeliveryView | undefined;
  /** 実行中表示の経過時間と無更新時間の基準時刻。 */
  runClock?: RunClock | undefined;
}

interface TimelineGroup {
  key: string;
  entries: SessionLogEntry[];
  mergedAssistantText?: string | undefined;
  author?: string | undefined;
  /** Orchestrator/Goal phase the reply belongs to; Direct replies use their turn. */
  batchKey?: string | undefined;
}

/** Run states after which run-level replies (summaries, reviews) no longer change. */
const SETTLED_RUN_STATUSES = new Set(["complete", "paused", "needs_input", "failed", "cancelled", "stopped"]);

interface ChatTurn {
  key: string;
  user?: SessionLogEntry | undefined;
  responseGroups: TimelineGroup[];
}

function appendResponseGroup(groups: TimelineGroup[], entry: SessionLogEntry) {
  groups.push({
    key: entry.id,
    entries: [entry],
    author: entry.author,
    mergedAssistantText: isAssistantReplyEntry(entry) ? entry.content : undefined,
  });
}

function activityLogEntries(activity: OrchestratorActivity, key: string): SessionLogEntry[] {
  const { newLogEntries } = processIncomingStreamEvents({
    sessionId: key,
    batchKey: "activity",
    rawEvents: activity.events,
  });
  return newLogEntries;
}

function resolveChatImageSrc(img: ChatImageAttachment): string {
  if (img.dataUrl && img.dataUrl.trim()) return img.dataUrl;
  if (img.savedPath && img.savedPath.trim()) {
    return withAuthUrl(
      `${BRIDGE_BASE_URL}/api/attachments/file?path=${encodeURIComponent(
        img.savedPath
      )}`
    );
  }
  return "";
}

function isErrorEntry(entry: SessionLogEntry): boolean {
  if (entry.eventKind === "stderr_line") return false;
  return (
    !!entry.isError ||
    entry.eventKind === "turn_failed"
  );
}

const LEGACY_INTERNAL_PREFIX_RE =
  /^(?:\[(?:Epic共有ボード[^\]]*|要確認モード|プランのみ)\]\s*)+/;

function formatUserMessageContent(content: string, hasImages: boolean): string {
  let text = content.replace(LEGACY_INTERNAL_PREFIX_RE, "");
  if (hasImages) {
    text = text.replace(/\[添付コンテキスト: ([^\]]+)\]\s*/, (_, tags: string) => {
      const remaining = tags.split(", ").filter((tag) => !tag.startsWith("image:"));
      return remaining.length ? `[添付コンテキスト: ${remaining.join(", ")}] ` : "";
    });
  }
  return text.replace(LEGACY_INTERNAL_PREFIX_RE, "");
}

// Ids of the user entries that started an orchestrator run / continuous goal (see App submit path).
const ORCH_ANCHOR_RE = /-orch-\d+(?:-[a-z0-9]+)?$/;
const GOAL_ANCHOR_RE = /-goal-\d+(?:-[a-z0-9]+)?$/;

function matchOrchestratorRunsToTurns(
  turns: ChatTurn[],
  runs: OrchestratorRun[]
): {
  unanchoredRuns: OrchestratorRun[];
  runsByTurnIdx: Map<number, OrchestratorRun[]>;
} {
  const runsByTurnIdx = new Map<number, OrchestratorRun[]>();
  const unanchoredRuns: OrchestratorRun[] = [];
  if (runs.length === 0) return { unanchoredRuns, runsByTurnIdx };

  const turnIdxByLogId = new Map<string, number>();
  const legacyAnchorTurnIndices: number[] = [];
  turns.forEach((turn, idx) => {
    const id = turn.user?.id;
    if (!id) return;
    turnIdxByLogId.set(id, idx);
    if (ORCH_ANCHOR_RE.test(id)) {
      legacyAnchorTurnIndices.push(idx);
    }
  });

  for (const run of runs) {
    const trigger = run.trigger_log_id?.trim();
    const originalObjective = (run.objective.split("\n\n追加指示:\n", 1)[0] ?? "").trim();
    const legacyMatches = trigger ? [] : legacyAnchorTurnIndices.filter(
      (index) => {
        const prompt = turns[index]?.user?.content.trim();
        return prompt === run.objective.trim() || prompt === originalObjective;
      }
    );
    const index = trigger
      ? turnIdxByLogId.get(trigger)
      : legacyMatches.length === 1 ? legacyMatches[0] : undefined;
    if (index === undefined) {
      unanchoredRuns.push(run);
      continue;
    }
    const matched = runsByTurnIdx.get(index) ?? [];
    matched.push(run);
    runsByTurnIdx.set(index, matched);
  }

  return { unanchoredRuns, runsByTurnIdx };
}

const EMPTY_NODES: React.ReactNode[] = [];
const EMPTY_CHILDREN = new Map<SessionLogEntry, DelegatedSubagent[]>();
const EMPTY_EXECUTIONS: Record<string, SubagentExecution> = {};
const ORDERED_LOG_ARRAYS = new WeakSet<SessionLogEntry[]>();
const INITIAL_VISIBLE_TURNS = 24;
const LOAD_MORE_TURNS_STEP = 24;

function isAssistantAgentReply(entry: SessionLogEntry | undefined): entry is SessionLogEntry {
  return Boolean(entry && entry.role === "assistant" && entry.eventKind === "agent_message");
}

function sameReplyScope(prev: SessionLogEntry, entry: SessionLogEntry): boolean {
  const pidMatches =
    prev.streamPid === undefined || entry.streamPid === undefined || prev.streamPid === entry.streamPid;
  return (
    prev.turnId === entry.turnId &&
    prev.managedRun === entry.managedRun &&
    prev.orchestratorWorker === entry.orchestratorWorker &&
    pidMatches
  );
}

function isOutOfOrderDeltaPair(
  prev: SessionLogEntry | undefined,
  entry: SessionLogEntry
): boolean {
  if (!isAssistantAgentReply(prev) || !isAssistantAgentReply(entry)) return false;
  if (!sameReplyScope(prev, entry)) return false;
  if (prev.id.includes("-delta-")) return true;
  return !entry.id.includes("-delta-") && Boolean(entry.content.trim()) && prev.content.trim() === entry.content.trim();
}

function isStreamLogOrdered(logs: SessionLogEntry[]): boolean {
  if (logs.length <= 1) return true;
  if (ORDERED_LOG_ARRAYS.has(logs)) return true;
  const seenIds = new Set<string>();
  for (let i = 0; i < logs.length; i++) {
    const entry = logs[i];
    if (!entry) continue;
    if (entry.id && !entry.id.includes("-delta-")) {
      if (seenIds.has(entry.id)) return false;
      seenIds.add(entry.id);
    }
    if (i > 0 && isOutOfOrderDeltaPair(logs[i - 1], entry)) {
      return false;
    }
  }
  ORDERED_LOG_ARRAYS.add(logs);
  return true;
}

function groupsEqual(a: TimelineGroup[], b: TimelineGroup[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const ga = a[i];
    const gb = b[i];
    if (!ga || !gb) return false;
    if (
      ga.key !== gb.key ||
      ga.mergedAssistantText !== gb.mergedAssistantText ||
      ga.author !== gb.author ||
      ga.entries.length !== gb.entries.length ||
      ga.entries[0] !== gb.entries[0]
    ) {
      return false;
    }
  }
  return true;
}

interface ResponseGroupRowProps {
  grp: TimelineGroup;
  author: string | null;
  toolResult?: SessionLogEntry | undefined;
  active: boolean;
  isExpanded: boolean;
  onToggleTool: (id: string, open?: boolean) => void;
  onToggleThought: (id: string) => void;
  onCopyText: (text: string) => void;
  onFeedback?: ((rating: "up" | "down") => void) | undefined;
  onA2UIAction?: A2UIActionHandler | undefined;
  /** The turn or phase that produced this reply is still running. */
  replyLive?: boolean | undefined;
}

function extractEmittedA2UISurfaceJson(rawContent: string): string | undefined {
  try {
    const parsed: unknown = JSON.parse(rawContent);
    if (typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)) {
      const rec = Object.fromEntries(Object.entries(parsed));
      if (rec["surface"] && typeof rec["surface"] === "object") {
        return JSON.stringify(rec["surface"]);
      }
    }
  } catch {
    return undefined;
  }
  return undefined;
}

const ResponseGroupAssistantRow: React.FC<{
  fullText: string;
  author: string | null;
  onCopyText: (text: string) => void;
  onFeedback?: ((rating: "up" | "down") => void) | undefined;
  onA2UIAction?: A2UIActionHandler | undefined;
  isRunning: boolean;
  live: boolean;
  batchKey?: string | undefined;
}> = ({ fullText, author, onCopyText, onFeedback, onA2UIAction, isRunning, live, batchKey }) => {
  const reply = useReplyPolish({ text: fullText, live, batchKey });
  return (
  <div className="chat-msg-row assistant">
    {author && <div className="chat-assistant-meta"><span>{author}</span></div>}
    <div className="chat-assistant-body">
      <MarkdownMessage
        text={reply.displayText}
        onA2UIAction={onA2UIAction}
        isActionDisabled={isRunning}
      />
    </div>
    <div className="chat-assistant-actions">
      <button
        type="button"
        className="chat-action-icon-btn"
        onClick={() => onCopyText(reply.displayText)}
        title="コピー"
        aria-label="応答をコピー"
      >
        <IconCopy />
      </button>
      {author && onFeedback && (
        <>
          <button
            type="button"
            className="chat-action-icon-btn"
            onClick={() => onFeedback("up")}
            title="良い応答"
            aria-label="良い応答"
          >
            <IconThumbUp />
          </button>
          <button
            type="button"
            className="chat-action-icon-btn"
            onClick={() => onFeedback("down")}
            title="改善が必要"
            aria-label="改善が必要"
          >
            <IconThumbDown />
          </button>
        </>
      )}
      <ReplyPolishBadge view={reply} />
    </div>
  </div>
  );
};

const ResponseGroupRow = React.memo<ResponseGroupRowProps>(({
  grp,
  author,
  toolResult,
  active,
  isExpanded,
  onToggleTool,
  onToggleThought,
  onCopyText,
  onFeedback,
  onA2UIAction,
  replyLive,
// eslint-disable-next-line complexity -- ツール/思考/差分/エラー等の多態ログ描画のため許容
}) => {
  if (grp.mergedAssistantText !== undefined) {
    return (
      <ResponseGroupAssistantRow
        fullText={grp.mergedAssistantText}
        author={author}
        onCopyText={onCopyText}
        onFeedback={onFeedback}
        onA2UIAction={onA2UIAction}
        isRunning={active}
        live={replyLive ?? false}
        batchKey={grp.batchKey}
      />
    );
  }

  const e = grp.entries[0];
  if (!e) return null;
  if (e.eventKind === "tool_call" && e.toolCallId) {
    const pending = active && !toolResult;
    if (e.toolCommand?.includes("chiasma_emit_a2ui") && toolResult && !toolResult.isError) {
      const extracted = extractEmittedA2UISurfaceJson(toolResult.content);
      if (extracted) {
        return (
          <A2UISurfaceRenderer
            rawBlock={extracted}
            onUserAction={onA2UIAction}
            disabled={active}
          />
        );
      }
    }
    return (
      <details
        className="chat-tool-card"
        open={isExpanded}
        onToggle={(event) => onToggleTool(e.id, event.currentTarget.open)}
      >
        <summary className="chat-tool-toggle">
          <span className="chat-tool-chevron"><IconChevronDown /></span>
          <span className="chat-tool-cmd">{e.toolCommand}</span>
          {pending && <span>実行中</span>}
          {toolResult?.isError && <span className="chat-tool-error-note">失敗</span>}
        </summary>
        <pre className="chat-tool-output">
          {toolResult ? toolResult.content || "出力なし" : pending ? "結果を待っています" : "結果なし"}
        </pre>
      </details>
    );
  }
  if (e.eventKind === "thinking") {
    return (
      <div className="chat-thinking-card">
        <button
          type="button"
          className="chat-thinking-toggle"
          aria-expanded={isExpanded}
          onClick={() => onToggleThought(e.id)}
        >
          <IconLightbulb />
          <span>思考プロセス</span>
          <span className={`chat-chevron ${isExpanded ? "open" : ""}`}>
            <IconChevronDown />
          </span>
        </button>
        {isExpanded && <pre className="chat-thinking-body">{e.content}</pre>}
      </div>
    );
  }

  if (e.eventKind === "file_diff" && e.unifiedDiff) {
    return (
      <div className="chat-diff-card">
        <div className="chat-diff-header">
          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
            <IconDiff /> {e.toolCommand || e.content}
          </span>
          <span>
            <span className="diff-plus">+{e.additions ?? 0}</span>{" "}
            <span className="diff-minus">-{e.deletions ?? 0}</span>
          </span>
        </div>
        <pre className="chat-diff-pre">
          {e.unifiedDiff.split("\n").slice(0, 60).map((line, idx) => {
            const cls = line.startsWith("+")
              ? "diff-line-add"
              : line.startsWith("-")
              ? "diff-line-del"
              : line.startsWith("@@")
              ? "diff-line-hunk"
              : "";
            return (
              <div key={idx} className={cls}>
                {line}
              </div>
            );
          })}
        </pre>
      </div>
    );
  }

  if (e.eventKind === "stderr_line") {
    const classification = classifyDiagnostic(e.content, false);
    const firstLine = e.content.split(/\r?\n/)[0]?.trim() ?? e.content;
    return (
      <DiagnosticLogCard
        item={{
          key: e.id,
          representative: e,
          classification,
          count: 1,
          details: [e.content],
          summary: firstLine,
        }}
        isExpanded={isExpanded}
        onToggle={onToggleTool}
      />
    );
  }

  if (isErrorEntry(e)) {
    const desc = describeExecutionError(e.content);
    const hasDetails = Boolean(desc.source && desc.source !== desc.message);
    return (
      <div className="chat-error-card">
        <div className="chat-error-title">
          <IconXCircle />
          <span>{desc.title}</span>
        </div>
        <div className="chat-error-summary-grid">
          <p className="chat-error-message">
            <span className="chat-error-field-label">原因:</span> {desc.message}
          </p>
          <p className="chat-error-impact">
            <span className="chat-error-field-label">影響:</span> {desc.impact}
          </p>
          <p className="chat-error-next">
            <span className="chat-error-field-label">対応先:</span> {desc.nextAction}
          </p>
        </div>
        {hasDetails && (
          <details className="chat-error-details">
            <summary>技術詳細（原文）</summary>
            <pre className="chat-error-body">{desc.source}</pre>
          </details>
        )}
      </div>
    );
  }

  return (
    <div className="chat-tool-card">
      <button
        type="button"
        className="chat-tool-toggle"
        aria-expanded={isExpanded}
        onClick={() => onToggleTool(e.id)}
      >
        <IconTerminal />
        <span className="chat-tool-cmd">
          {e.toolCommand || e.content.slice(0, 96)}
        </span>
        <span className={`chat-chevron ${isExpanded ? "open" : ""}`}>
          <IconChevronDown />
        </span>
      </button>
      {isExpanded && (
        <pre className="chat-tool-output">{e.content}</pre>
      )}
    </div>
  );
});

interface DiagnosticLogCardProps {
  item: AggregatedDiagnosticItem;
  isExpanded: boolean;
  onToggle: (id: string) => void;
}

const DiagnosticLogCard: React.FC<DiagnosticLogCardProps> = React.memo(function DiagnosticLogCard({
  item,
  isExpanded,
  onToggle,
}) {
  const { severity, label, serviceName, recoveryHint } = item.classification;
  const icon =
    severity === "info" ? (
      <IconInfo />
    ) : severity === "error" ? (
      <IconXCircle />
    ) : (
      <IconAlertTriangle />
    );
  const expandable =
    item.count > 1 ||
    item.details.some((d) => d.includes("\n") || d.trim() !== item.summary);

  return (
    <div className={`chat-diag-card is-${severity}`}>
      <button
        type="button"
        className="chat-diag-toggle"
        aria-expanded={expandable ? isExpanded : undefined}
        onClick={() => expandable && onToggle(item.representative.id)}
      >
        <span className="chat-diag-icon">{icon}</span>
        <span className={`chat-diag-badge is-${severity}`}>{label}</span>
        {serviceName && <span className="chat-diag-service">{serviceName}</span>}
        {item.count > 1 && <span className="chat-diag-repeat">×{item.count}</span>}
        <span className="chat-diag-summary">{item.summary}</span>
        {expandable && (
          <span className={`chat-chevron ${isExpanded ? "open" : ""}`}>
            <IconChevronDown />
          </span>
        )}
      </button>
      {recoveryHint && <div className="chat-diag-hint">{recoveryHint}</div>}
      {expandable && isExpanded && (
        <pre className="chat-diag-body">{item.details.join("\n---\n")}</pre>
      )}
    </div>
  );
});

interface ChatTurnSectionProps {
  turn: ChatTurn;
  groups: TimelineGroup[];
  isActiveTurn: boolean;
  isLastTurn: boolean;
  agentLabel: string;
  lastError?: string | null | undefined;
  providerStatuses?: ProviderAuthQuotaStatus[] | undefined;
  currentAgent?: AgentKind | undefined;
  goalSlot?: React.ReactNode;
  orchestratorRows?: React.ReactNode[] | undefined;
  goalActivityRows: React.ReactNode[];
  turnExpanded: string;
  turnChildren: Map<SessionLogEntry, DelegatedSubagent[]>;
  turnExecutions: Record<string, SubagentExecution>;
  turnTaskKeysSize: number;
  renderTurnResponses: (
    groups: TimelineGroup[],
    isActiveTurn: boolean,
    isLastTurn: boolean,
    turnChildren: Map<SessionLogEntry, DelegatedSubagent[]>
  ) => React.ReactNode[];
  onResendCancelled?: ((turnId: string) => void) | undefined;
  onSendQueuedNow?: ((turnId: string) => void) | undefined;
  onPreviewImage: (img: { src: string; name: string }) => void;
  delivery?: TurnDeliveryView | undefined;
  runClock?: RunClock | undefined;
}

function useSecondClock(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [active]);
  return now;
}

const RunningIndicator = React.memo<{ agentLabel: string; clock?: RunClock | undefined }>(({ agentLabel, clock }) => {
  const now = useSecondClock(true);
  const activity = resolveRunActivity({ runStartedAt: clock?.runStartedAt, lastAgentEventAt: clock?.lastAgentEventAt, now });
  const notes = [
    activity.elapsedMs !== undefined && formatRunElapsed(activity.elapsedMs),
    activity.quietNotice,
  ].filter(Boolean);
  return (
    <div className="chat-running-indicator" data-quiet={activity.quietNotice ? "true" : undefined}>
      <span className="mini-status-dot running" />
      <span>{agentLabel} が実行中…{notes.length > 0 && ` · ${notes.join(" · ")}`}</span>
    </div>
  );
});

const TurnDeliveryStatus = React.memo<{
  turnKey: string;
  queuedTurn: SessionLogEntry["queuedTurn"];
  cancelledBeforeStart?: boolean | undefined;
  onSendQueuedNow?: ((turnId: string) => void) | undefined;
  onResendCancelled?: ((turnId: string) => void) | undefined;
  delivery?: TurnDeliveryView | undefined;
}>(({ turnKey, queuedTurn, cancelledBeforeStart, onSendQueuedNow, onResendCancelled, delivery }) => {
  const now = useSecondClock(Boolean(queuedTurn && delivery?.dispatch));
  if (queuedTurn) {
    const bubble = describeQueuedBubble(delivery, now);
    return (
      <div className="chat-delivery-state" role="status" data-phase={bubble.kind}>
        {bubble.kind === "starting" && <span className="mini-status-dot running" />}
        <span>{bubble.label}</span>
        {bubble.kind === "stalled" && bubble.detail && <span className="chat-delivery-detail">{bubble.detail}</span>}
        {onSendQueuedNow && bubble.canSendNow && (
          <button
            type="button"
            title="実行中のターンを中断してこのメッセージをすぐに送信します"
            onClick={() => onSendQueuedNow(turnKey)}
          >
            すぐに送信
          </button>
        )}
      </div>
    );
  }
  if (cancelledBeforeStart) {
    return (
      <div className="chat-delivery-state">
        <span>停止時に未送信</span>
        {onResendCancelled && (
          <button type="button" onClick={() => onResendCancelled(turnKey)}>
            通常送信で再送
          </button>
        )}
      </div>
    );
  }
  return null;
});

const UserTurnBubble = React.memo<{
  turnKey: string;
  user: SessionLogEntry;
  delivery?: TurnDeliveryView | undefined;
  onSendQueuedNow?: ((turnId: string) => void) | undefined;
  onResendCancelled?: ((turnId: string) => void) | undefined;
  onPreviewImage: (img: { src: string; name: string }) => void;
}>(({ turnKey, user, delivery, onSendQueuedNow, onResendCancelled, onPreviewImage }) => (
  <div className="chat-msg-row user">
    <div className="chat-user-bubble">
      {user.images && user.images.length > 0 && (
        <div className="codex-message-images">
          {user.images.map((img) => {
            const src = resolveChatImageSrc(img);
            if (!src) return null;
            return (
              <button
                key={img.id}
                type="button"
                className="chat-image-button"
                aria-label={`${img.name}を拡大`}
                onClick={() => onPreviewImage({ src, name: img.name })}
              >
                <img src={src} alt={img.name} />
              </button>
            );
          })}
        </div>
      )}
      <MarkdownMessage text={formatUserMessageContent(user.content, Boolean(user.images?.length))} />
      <TurnDeliveryStatus
        turnKey={turnKey}
        queuedTurn={user.queuedTurn}
        cancelledBeforeStart={user.cancelledBeforeStart}
        onSendQueuedNow={onSendQueuedNow}
        onResendCancelled={onResendCancelled}
        delivery={delivery}
      />
    </div>
  </div>
));

const ChatTurnSection = React.memo<ChatTurnSectionProps>(({
  turn,
  groups,
  isActiveTurn,
  isLastTurn,
  agentLabel,
  goalSlot,
  orchestratorRows,
  goalActivityRows,
  turnChildren,
  renderTurnResponses,
  onResendCancelled,
  onSendQueuedNow,
  onPreviewImage,
  delivery,
  runClock,
}) => {
  if (isActiveTurn) markReplyBatchLive(turn.key);
  return (
  <section className="chat-turn" data-turn-id={turn.key}>
    {turn.user && (
      <UserTurnBubble
        turnKey={turn.key}
        user={turn.user}
        delivery={delivery}
        onSendQueuedNow={onSendQueuedNow}
        onResendCancelled={onResendCancelled}
        onPreviewImage={onPreviewImage}
      />
    )}

    <ReplyTurnProvider turnKey={turn.key} userText={turn.user?.content}>
      {goalSlot}
      {renderTurnResponses(groups, isActiveTurn, isLastTurn, turnChildren)}
      {orchestratorRows}
      {goalActivityRows}
    </ReplyTurnProvider>
    {isActiveTurn && (
      <RunningIndicator agentLabel={agentLabel} clock={runClock} />
    )}
  </section>
  );
// eslint-disable-next-line complexity -- React.memoの多項目浅比較コンパレータのため許容
}, (prev, next) => (
  prev.turn.key === next.turn.key &&
  prev.turn.user === next.turn.user &&
  groupsEqual(prev.groups, next.groups) &&
  prev.isActiveTurn === next.isActiveTurn &&
  prev.isLastTurn === next.isLastTurn &&
  prev.agentLabel === next.agentLabel &&
  prev.lastError === next.lastError &&
  prev.providerStatuses === next.providerStatuses &&
  prev.currentAgent === next.currentAgent &&
  prev.renderTurnResponses === next.renderTurnResponses &&
  prev.goalSlot === next.goalSlot &&
  prev.orchestratorRows === next.orchestratorRows &&
  prev.goalActivityRows === next.goalActivityRows &&
  prev.turnExpanded === next.turnExpanded &&
  prev.turnExecutions === next.turnExecutions &&
  prev.turnTaskKeysSize === next.turnTaskKeysSize &&
  prev.onResendCancelled === next.onResendCancelled &&
  prev.onSendQueuedNow === next.onSendQueuedNow &&
  prev.delivery === next.delivery &&
  prev.runClock === next.runClock &&
  (prev.turnChildren === next.turnChildren ||
    (prev.turnChildren.size === 0 && next.turnChildren.size === 0))
));

function summarizeFoldedHistory(entries: TimelineGroup[]): {
  latestStepSummary: string;
  timeRange: string;
} {
  let rawStepSummary = "";
  let firstTs = "";
  let lastTs = "";
  for (const g of entries) {
    const e = g.entries[0];
    if (!e) continue;
    const ts = e.timestamp.trim();
    if (ts) {
      if (!firstTs) firstTs = ts;
      lastTs = ts;
    }
    const content = e.content.replace(/\s+/g, " ").trim();
    if (content) rawStepSummary = content;
  }
  const latestStepSummary =
    rawStepSummary.length > 48 ? `${rawStepSummary.slice(0, 48)}…` : rawStepSummary;
  const timeRange = firstTs && lastTs && firstTs !== lastTs ? `${firstTs}〜${lastTs}` : lastTs || firstTs;
  return { latestStepSummary, timeRange };
}

function buildFoldedHistoryCounts(
  entries: TimelineGroup[],
  toolResults: Map<SessionLogEntry, SessionLogEntry>
) {
  const diagEntries = entries
    .map((g) => g.entries[0])
    .filter((entry): entry is SessionLogEntry => Boolean(entry && entry.eventKind === "stderr_line"));
  const aggregatedDiags = aggregateDiagnosticEntries(diagEntries);
  const diagByRepId = new Map(aggregatedDiags.map((item) => [item.representative.id, item]));
  const nonDiagGroups = entries.filter(({ entries: [entry] }) => entry?.eventKind !== "stderr_line");
  const toolCount = nonDiagGroups.filter(({ entries: [entry] }) =>
    entry && (entry.eventKind === "tool_call" || entry.eventKind === "file_diff") && !isErrorEntry(entry)
  ).length;
  const errorCount = nonDiagGroups.filter(({ entries: [entry] }) =>
    entry && (isErrorEntry(entry) || toolResults.get(entry)?.isError)
  ).length;
  const warningCount = aggregatedDiags.filter((d) => d.classification.severity === "warning").length;
  const infoCount = aggregatedDiags.filter((d) => d.classification.severity === "info").length;
  const stepCount = nonDiagGroups.length + aggregatedDiags.length;
  return { diagByRepId, toolCount, errorCount, warningCount, infoCount, stepCount };
}

function FoldedHistoryBadges(props: {
  countText: string;
  latestStepSummary: string;
  errorCount: number;
  warningCount: number;
  infoCount: number;
}) {
  const issueParts = [
    props.errorCount > 0 ? `エラー ${props.errorCount}件` : "",
    props.warningCount > 0 ? `警告 ${props.warningCount}件` : "",
    props.infoCount > 0 ? `案内 ${props.infoCount}件` : "",
  ].filter(Boolean);
  return (
    <>
      <span className="chat-turn-history-count">{props.countText}</span>
      {props.latestStepSummary && (
        <span className="chat-turn-history-preview">{props.latestStepSummary}</span>
      )}
      {issueParts.length > 0 && (
        <span className={props.errorCount > 0 ? "chat-turn-history-errors" : "chat-turn-history-warnings"}>
          {issueParts.join(" · ")}
        </span>
      )}
    </>
  );
}

export const ChatTimeline = React.memo<ChatTimelineProps>(({
  logs,
  isRunning,
  sessionTitle,
  agentLabel,
  lastError,
  lastDurationMs,
  totalCostUsdMicros,
  onRetry,
  onResendCancelled,
  onSendQueuedNow,
  onChooseModel,
  providerStatuses,
  currentAgent,
  onSwitchModelAndRetry,
  onCopyText,
  onFeedback,
  onA2UIAction,
  extraTrailingContent,
  orchestratorSession,
  goalSession,
  subagentPaneHost,
  onOpenSubagentPane,
  turnDelivery,
  runClock,
// eslint-disable-next-line complexity -- 大規模既存チャットタイムラインコンポーネントのため段階的に分割予定
}) => {
  const [goal, setGoal] = useState<ContinuousGoal>();
  const [goalLoaded, setGoalLoaded] = useState(false);
  useEffect(() => {
    setGoal(undefined);
    setGoalLoaded(false);
  }, [goalSession?.sessionId]);
  const {
    runs: orchRuns,
    error: orchError,
    updateRun: updateOrchRun,
  } = useSessionOrchestratorRuns(orchestratorSession);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [expandedTools, setExpandedTools] = useState<Record<string, boolean>>({});
  const [expandedThoughts, setExpandedThoughts] = useState<Record<string, boolean>>({});
  const [subagentExecutions, setSubagentExecutions] = useState<Record<string, SubagentExecution>>({});
  const [selectedChildKey, setSelectedChildKey] = useState<string>();
  const [focusChild, setFocusChild] = useState(false);
  const [expandedTurnHistory, setExpandedTurnHistory] = useState<Record<string, boolean>>({});
  const [previewImage, setPreviewImage] = useState<{ src: string; name: string } | null>(null);
  const [visibleTurnCount, setVisibleTurnCount] = useState<number>(INITIAL_VISIBLE_TURNS);

  const goalActivity = goal?.activity;
  const goalLoading = Boolean(goalSession) && !goalLoaded;
  const orderedLogs = useMemo(() => {
    if (isStreamLogOrdered(logs)) return logs;
    const normalized = appendStreamLogEntries([], logs);
    ORDERED_LOG_ARRAYS.add(normalized);
    return normalized;
  }, [logs]);
  // eslint-disable-next-line complexity -- ログとオーケストレータ送信履歴のターン集約処理のため許容
  const turns = useMemo<ChatTurn[]>(() => {
    const turnsById = new Map<string, ChatTurn>();
    const out: ChatTurn[] = [];
    for (const user of orderedLogs) {
      if (user.role !== "user") continue;
      const turn: ChatTurn = { key: user.id, user, responseGroups: [] };
      out.push(turn);
      turnsById.set(user.id, turn);
    }
    let current: ChatTurn | undefined;
    let managed: ChatTurn | undefined;
    const goalWorkerPids = new Set(goalActivity?.filter((item) => item.phase === "worker").map((item) => item.pid));
    for (const entry of orderedLogs) {
      if (entry.role === "user") {
        current = turnsById.get(entry.id);
        if (entry.managedRun || ORCH_ANCHOR_RE.test(entry.id) || GOAL_ANCHOR_RE.test(entry.id)) {
          managed = current;
        }
        continue;
      }
      // The orchestrator's durable phase log is the display source for new workers.
      if (entry.orchestratorWorker ||
          (entry.managedRun && entry.streamPid !== undefined && (goalWorkerPids.has(entry.streamPid) || goalLoading))) continue;
      let turn = (entry.turnId && turnsById.get(entry.turnId)) ||
        (entry.managedRun ? managed : current);
      if (!turn) {
        if (!out[0]?.user && out[0]) {
          turn = out[0];
        } else {
          turn = { key: entry.id, responseGroups: [] };
          out.unshift(turn);
        }
      }
      appendResponseGroup(turn.responseGroups, entry);
    }
    for (const run of orchRuns) {
      for (const submission of run.submissions ?? []) {
        if (!submission.id || turnsById.has(submission.id)) continue;
        if (!submission.question && !submission.reply) continue;
        const turn: ChatTurn = {
          key: submission.id,
          user: {
            id: submission.id,
            role: "user",
            content: submission.question || "追加指示",
            timestamp: "",
          },
          responseGroups: [],
        };
        out.push(turn);
        turnsById.set(submission.id, turn);
      }
    }
    return out;
  }, [orderedLogs, goalActivity, goalLoading, orchRuns]);
  const nativeChildren = useMemo(
    () => collectDelegatedSubagents(orderedLogs.filter((entry) =>
      !entry.orchestratorWorker && !(entry.managedRun && entry.streamPid !== undefined
        && (goalLoading || goalActivity?.some((phase) => phase.phase === "worker" && phase.pid === entry.streamPid)))
    )),
    [orderedLogs, goalActivity, goalLoading],
  );

  const lastTurnIdxMatching = (re: RegExp) => {
    for (let i = turns.length - 1; i >= 0; i--) {
      const id = turns[i]?.user?.id;
      if (id && re.test(id)) return i;
    }
    return -1;
  };

  const parentSessionId = orchestratorSession?.sessionId ?? goalSession?.sessionId ?? "";
  useEffect(() => {
    setVisibleTurnCount(INITIAL_VISIBLE_TURNS);
  }, [parentSessionId]);
  const { goalPhases, orchestratorPhases, subagentGroups } = useMemo(() => {
    const readPhase = (item: OrchestratorActivity, key: string) => {
      const entries = activityLogEntries(item, key);
      return { item, key, entries, children: collectDelegatedSubagents(entries) };
    };
    const goalPhases = (goalActivity ?? []).map((item, index) => readPhase(item, `${goal?.id}-${index}`));
    const orchestratorPhases = new Map(
      orchRuns.map((run) => [run.id, (run.activity ?? []).map((item, index) => readPhase(item, `${run.id}-${index}`))])
    );
    const subagentGroups: SubagentPaneGroup[] = [
      { key: "native", title: "会話", tasks: collectDelegatedTasks(parentSessionId, [nativeChildren]) },
      { key: "goal", title: "ゴール", tasks: collectDelegatedTasks(parentSessionId, goalPhases.map((phase) => phase.children)) },
      ...orchRuns.map((run) => {
        const phases = orchestratorPhases.get(run.id) ?? [];
        return {
          key: run.id,
          title: run.title || run.objective,
          tasks: [
            ...collectOrchestratorTasks(run, phases),
            ...collectDelegatedTasks(run.session_id, phases.map((phase) => phase.children)),
          ],
        };
      }),
    ];
    return { goalPhases, orchestratorPhases, subagentGroups };
  }, [goal?.id, goalActivity, nativeChildren, orchRuns, parentSessionId]);
  const resolveSubagent = (child: DelegatedSubagent) =>
    withSubagentExecution(child, child.executionId ? subagentExecutions[child.executionId] : undefined);
  const paneGroups = useMemo(() => subagentGroups.map((group) => ({
    ...group,
    tasks: group.tasks.map((task) => task.source === "delegation" ? withDelegatedExecutions(task, subagentExecutions) : task),
  })), [subagentGroups, subagentExecutions]);
  const paneTasks = paneGroups.flatMap((group) => group.tasks);
  const taskKeysByDelegation = new Map(paneTasks.flatMap((task) =>
    task.delegationKeys?.map((key) => [key, task.key] as const) ?? [],
  ));
  const executionIds = new Set(paneTasks.flatMap((task) =>
    task.attempts.flatMap((attempt) => attempt.executionId ? [attempt.executionId] : []),
  ));
  const selectedChild = paneTasks.find((task) => task.key === selectedChildKey) ?? paneTasks[0];
  const selectedGroup = paneGroups.find((group) => group.tasks.some((task) => task.key === selectedChild?.key));
  const selectedRun = orchRuns.find((run) => run.id === selectedGroup?.key);
  const openSubagent = (key: string) => {
    setSelectedChildKey(key);
    setFocusChild(true);
    onOpenSubagentPane?.();
  };
  useEffect(() => {
    if (!focusChild || !subagentPaneHost || !selectedChild) return;
    subagentPaneHost.querySelector<HTMLButtonElement>('.subagent-pane-row[aria-pressed="true"]')?.focus();
    setFocusChild(false);
  }, [focusChild, subagentPaneHost, selectedChild?.key]);

  const explicitGoalAnchor = turns.findIndex((turn) => !!goal?.trigger_log_id && turn.key === goal.trigger_log_id);
  const goalAnchorIdx = explicitGoalAnchor >= 0 ? explicitGoalAnchor : lastTurnIdxMatching(GOAL_ANCHOR_RE);
  // Older phases have no turn ID. A Goal update moves the controls to the latest
  // request, but those phases still belong to the original Goal request.
  const firstGoalAnchor = turns.findIndex((turn) => GOAL_ANCHOR_RE.test(turn.key));
  const legacyGoalAnchorIdx = firstGoalAnchor >= 0 ? firstGoalAnchor : goalAnchorIdx;
  const { unanchoredRuns, runsByTurnIdx } = useMemo(
    () => matchOrchestratorRunsToTurns(turns, orchRuns),
    [turns, orchRuns]
  );
  const goalSlot = useMemo(
    () =>
      goalSession ? (
        <GoalPanel
          {...goalSession}
          providerStatuses={goalSession.providerStatuses ?? providerStatuses}
          onSwitchModelAndRetry={goalSession.onSwitchModelAndRetry ?? onSwitchModelAndRetry}
          onState={(current) => {
            setGoal(current);
            setGoalLoaded(true);
            goalSession.onState?.(current);
          }}
        />
      ) : undefined,
    [goalSession, providerStatuses, onSwitchModelAndRetry]
  );
  const goalProgress = goalActivity?.reduce((count, item) => count + item.events.length, 0);
  const goalPendingRequestsKey = goal?.pending_requests
    ?.filter((item) => !item.resolved)
    .map((item) => item.request_id)
    .join(",") ?? "";
  const orchestratorProgress = orchRuns.map((run) =>
    [run.id, run.status, ...(run.activity ?? []).map((item) => item.events.length),
      ...(run.submissions ?? []).map((entry) => entry.reply.length)].join(":")
  ).join("|");

  const { autoFollow, jumpToBottom, preserveScrollOnPrepend } = useStickToBottom({
    contentRef: scrollRef,
    containerSelector: ".center-scroll-content",
    followDependencies: [orderedLogs, orchestratorProgress, goalProgress, goalPendingRequestsKey, isRunning],
  });
  const handleGoalRequestResolved = useCallback((requestId: string) => {
    setGoal((current) => {
      if (!current) return current;
      return {
        ...current,
        pending_requests: current.pending_requests?.filter(
          (item) => item.request_id !== requestId
        ),
      };
    });
  }, []);

  const callbacksRef = useRef({
    onCopyText,
    onFeedback,
    onA2UIAction,
    onRetry,
    onChooseModel,
    onResendCancelled,
    onSendQueuedNow,
    onSwitchModelAndRetry,
  });
  callbacksRef.current = {
    onCopyText,
    onFeedback,
    onA2UIAction,
    onRetry,
    onChooseModel,
    onResendCancelled,
    onSendQueuedNow,
    onSwitchModelAndRetry,
  };
  const handleCopyText = useCallback((text: string) => callbacksRef.current.onCopyText(text), []);
  const handleFeedback = useMemo(
    () => (onFeedback ? (rating: "up" | "down") => callbacksRef.current.onFeedback?.(rating) : undefined),
    [!!onFeedback]
  );
  const handleA2UIAction = useMemo(
    () =>
      onA2UIAction
        ? (msg: string, payload: Parameters<A2UIActionHandler>[1]) =>
            callbacksRef.current.onA2UIAction?.(msg, payload)
        : undefined,
    [!!onA2UIAction]
  );
  const handleResendCancelled = useMemo(
    () => (onResendCancelled ? (turnId: string) => callbacksRef.current.onResendCancelled?.(turnId) : undefined),
    [!!onResendCancelled]
  );
  const handleSendQueuedNow = useMemo(
    () => (onSendQueuedNow ? (turnId: string) => callbacksRef.current.onSendQueuedNow?.(turnId) : undefined),
    [!!onSendQueuedNow]
  );
  const handleToggleTool = useCallback((id: string, open?: boolean) => {
    setExpandedTools((prev) => {
      const nextOpen = open ?? !prev[id];
      return !!prev[id] === nextOpen ? prev : { ...prev, [id]: nextOpen };
    });
  }, []);
  const handleToggleThought = useCallback((id: string) => {
    setExpandedThoughts((prev) => ({ ...prev, [id]: !prev[id] }));
  }, []);
  const renderTurnResponsesRef = useRef<
    (
      groups: TimelineGroup[],
      isActiveTurn: boolean,
      isLastTurn: boolean,
      turnChildren: Map<SessionLogEntry, DelegatedSubagent[]>
    ) => React.ReactNode[]
  >(() => []);

  const renderResponseGroup = (
    grp: TimelineGroup,
    author: string | null = grp.author ?? agentLabel,
    toolResult?: SessionLogEntry,
    active = false
  ) => {
    const entry = grp.entries[0];
    const isExpanded =
      grp.mergedAssistantText !== undefined
        ? false
        : entry?.eventKind === "thinking"
        ? !!expandedThoughts[entry.id]
        : entry
        ? !!expandedTools[entry.id]
        : false;
    return (
      <ResponseGroupRow
        key={grp.key}
        grp={grp}
        author={author}
        toolResult={toolResult}
        active={active}
        isExpanded={isExpanded}
        onToggleTool={handleToggleTool}
        onToggleThought={handleToggleThought}
        onCopyText={handleCopyText}
        onFeedback={handleFeedback}
        onA2UIAction={handleA2UIAction}
      />
    );
  };

  const renderAssistantGroup = (grp: TimelineGroup, author: string | null, live: boolean) => (
    <ResponseGroupRow
      key={grp.key}
      grp={grp}
      author={author}
      active={false}
      isExpanded={false}
      onToggleTool={handleToggleTool}
      onToggleThought={handleToggleThought}
      onCopyText={handleCopyText}
      onFeedback={handleFeedback}
      onA2UIAction={handleA2UIAction}
      replyLive={live}
    />
  );

  const renderOrderedResponses = (
    groups: TimelineGroup[],
    active = false,
    visibleFailure?: SessionLogEntry,
    renderFailure?: () => React.ReactNode,
    linkedChildren?: Map<SessionLogEntry, DelegatedSubagent[]>,
    inSubagentPane = false,
  // eslint-disable-next-line complexity -- ツール呼び出し折りたたみとサブエージェントカード配置のため許容
  ) => {
    const rows: React.ReactNode[] = [];
    const logEntries = groups.flatMap((group) => group.entries);
    const toolResults = matchToolResults(logEntries);
    const matchedResults = new Set(toolResults.values());
    const children = linkedChildren ?? collectDelegatedSubagents(logEntries, toolResults);
    const finishedStreams = new Set(logEntries.filter((entry) =>
      entry.eventKind === "turn_failed" || entry.eventKind === "turn_completed"
    ).map((entry) => entry.streamPid));
    let folded: TimelineGroup[] = [];
    const flush = (running = false) => {
      const firstFolded = folded[0];
      if (!firstFolded) return;
      const entries = folded;
      folded = [];
      const key = firstFolded.key;
      const open = expandedTurnHistory[key] ?? inSubagentPane;
      const {
        diagByRepId,
        toolCount,
        errorCount,
        warningCount,
        infoCount,
        stepCount,
      } = buildFoldedHistoryCounts(entries, toolResults);
      const { latestStepSummary, timeRange } = summarizeFoldedHistory(entries);
      const countText = `${stepCount}ステップ${toolCount > 0 ? ` · ツール ${toolCount}` : ""}${timeRange ? ` · ${timeRange}` : ""}`;
      rows.push(
        <details
          key={key}
          className={`chat-turn-history-fold${running ? " active" : ""}`}
          open={open}
          onToggle={(event) => {
            if (event.target !== event.currentTarget) return;
            const expanded = event.currentTarget.open;
            setExpandedTurnHistory((prev) => prev[key] === expanded ? prev : { ...prev, [key]: expanded });
          }}
        >
          <summary className="chat-turn-history-toggle">
            {running ? <span className="mini-status-dot running" /> : <IconTerminal />}
            <span className="chat-turn-history-title">作業ログ</span>
            <FoldedHistoryBadges
              countText={countText}
              latestStepSummary={latestStepSummary}
              errorCount={errorCount}
              warningCount={warningCount}
              infoCount={infoCount}
            />
            <span className={`chat-chevron${open ? " open" : ""}`}><IconChevronDown /></span>
          </summary>
          {open && (
            <div className="chat-turn-history-body">
              {entries.map((group) => {
                const entry = group.entries[0];
                if (!entry) return null;
                const diagItem = entry.eventKind === "stderr_line" ? diagByRepId.get(entry.id) : undefined;
                if (diagItem) {
                  return (
                    <DiagnosticLogCard
                      key={diagItem.representative.id}
                      item={diagItem}
                      isExpanded={!!expandedTools[diagItem.representative.id]}
                      onToggle={handleToggleTool}
                    />
                  );
                }
                if (entry.eventKind === "stderr_line") return null;
                return renderResponseGroup(group, null, toolResults.get(entry), active && !finishedStreams.has(entry.streamPid));
              })}
            </div>
          )}
        </details>
      );
    };

    for (const group of groups) {
      const entry = group.entries[0];
      const delegated = entry ? children.get(entry) : undefined;
      if (delegated && entry) {
        flush();
        delegated.forEach((child, index) => {
          const key = `${entry.id}-child-${index}`;
          const taskKey = taskKeysByDelegation.get(key);
          rows.push(
            <SubagentActivityCard
              key={key}
              child={resolveSubagent(child)}
              onOpenDetails={onOpenSubagentPane && taskKey ? () => openSubagent(taskKey) : undefined}
            />
          );
        });
        continue;
      }
      if (entry && (matchedResults.has(entry) || entry.eventKind === "subagent_update")) continue;
      if (group.key === visibleFailure?.id) {
        flush();
        rows.push(<React.Fragment key={group.key}>{renderFailure?.()}</React.Fragment>);
      } else if (group.mergedAssistantText !== undefined) {
        flush();
        rows.push(renderAssistantGroup(group, inSubagentPane ? null : group.author ?? agentLabel, active));
      } else {
        folded.push(group);
      }
    }
    flush(active);
    return rows;
  };

  function replyGroup(key: string, text: string, author: string, batchKey: string): TimelineGroup {
    return { key, entries: [], mergedAssistantText: text, author, batchKey };
  }

  const renderPhase = (
    item: OrchestratorActivity,
    key: string,
    controlKey: string,
    author: string,
    savedSummary = "",
    suppressFailure = false,
    delegatedWorker = false,
    entries = activityLogEntries(item, key),
    linkedChildren?: Map<SessionLogEntry, DelegatedSubagent[]>,
  // eslint-disable-next-line complexity -- オーケストレータ/ゴールフェーズの応答構築処理のため許容
  ) => {
    const groups: TimelineGroup[] = [];
    const isLive = item.status === "running" || item.status === "awaiting_approval";
    if (isLive) markReplyBatchLive(key);
    const failure = entries.filter((entry) => entry.eventKind === "turn_failed").at(-1);
    let hasSummary = false;
    let lastReply = "";
    const addReply = (id: string, text?: string) => {
      const reply = text?.trim();
      if (!reply) return;
      groups.push(replyGroup(id, reply, author, key));
      lastReply = reply;
    };
    for (const entry of entries) {
      if (!isAssistantReplyEntry(entry)) {
        if (entry !== failure || !suppressFailure) appendResponseGroup(groups, entry);
        continue;
      }
      const parsedReply = item.phase === "worker"
        ? { before: entry.content }
        : activityReply(entry.content, controlKey, isLive);
      const before = parsedReply.before;
      const summary = "summary" in parsedReply && typeof parsedReply.summary === "string" ? parsedReply.summary : undefined;
      const after = "after" in parsedReply && typeof parsedReply.after === "string" ? parsedReply.after : undefined;
      hasSummary ||= summary !== undefined || (!!savedSummary && before.trim() === savedSummary);
      addReply(entry.id, before);
      if (item.status !== "superseded" && summary !== before.trim() && summary !== after) {
        addReply(`${entry.id}-summary`, summary);
      }
      addReply(`${entry.id}-after`, after);
    }
    if (item.status === "completed" && !hasSummary && savedSummary && !groups.some((g) => g.mergedAssistantText?.trim() === savedSummary)) {
      addReply(`${key}-summary`, savedSummary);
    }

    const diagnostic = findFailureDiagnostic(entries, failure);
    const visibleGroups = delegatedWorker
      ? groups.filter((group) => group.key === failure?.id)
      : groups;
    return {
      lastReply,
      rows: renderOrderedResponses(visibleGroups, isLive, failure, () => failure && (
        <ExecutionError
          error={failure.content}
          diagnostic={diagnostic?.content}
          providerStatuses={providerStatuses}
          currentAgent={currentAgent}
          failedAgent={failure.agent}
          onSwitchModelAndRetry={callbacksRef.current.onSwitchModelAndRetry}
        />
      ), linkedChildren),
    };
  };

  // eslint-disable-next-line complexity -- 複数フェーズとレガシー応答のターン別割り当て処理のため許容
  const orchestratorRows = (run: OrchestratorRun, anchor: string, legacyGroups: TimelineGroup[] = []) => {
    const recordedPhases = orchestratorPhases.get(run.id) ?? [];
    const activity = recordedPhases.map(({ item }) => item);
    const phases = activity.map((item) => item.phase);
    const lastPlan = phases.lastIndexOf("plan");
    const lastReview = activity.map((item) => item.status === "superseded" ? "" : item.phase).lastIndexOf("review");
    const workerTaskIds = new Set(activity.filter((item) => item.phase === "worker").map((item) => item.task_id));
    const activityAfterIds = new Set(activity.map((item) => item.after_log_id).filter((id): id is string => !!id));
    const stopTurn = stopReasonTurnId(run, activityAfterIds, visibleTurnIds);
    const rowsByTurn = new Map<string, React.ReactNode[]>();
    const rowsFor = (id: string) => {
      const rows = rowsByTurn.get(id) ?? [];
      rowsByTurn.set(id, rows);
      return rows;
    };
    const originalRows = rowsFor(anchor);
    originalRows.push(
      <OrchestratorRunCard
        key={run.id}
        run={run}
        onRunUpdated={updateOrchRun}
        providerStatuses={providerStatuses}
        onSwitchModelAndRetry={callbacksRef.current.onSwitchModelAndRetry}
        answerRenderedElsewhere
      />
    );
    const firstSubtask = run.subtasks[0];
    if (onOpenSubagentPane && firstSubtask) {
      originalRows.push(
        <button type="button" key={`${run.id}-open`} className="chat-subagent-open"
          onClick={() => openSubagent(`${run.id}/${firstSubtask.id}`)}>
          サブエージェントを見る
        </button>
      );
    }
    let conversation = originalRows;
    const runLive = !SETTLED_RUN_STATUSES.has(run.status);
    if (runLive) markReplyBatchLive(run.id);

    const addReply = (key: string, text: string, author: string) => {
      if (text.trim()) conversation.push(renderAssistantGroup(replyGroup(key, text.trim(), author, run.id), author, runLive));
    };
    const renderLegacyReplies = () => {
      let hasLegacyReplies = false;
      const finalReview = run.review_summary.trim();
      if (!workerTaskIds.size) {
        const groups = finalReview
          ? legacyGroups.filter((group) => group.mergedAssistantText?.trim() !== finalReview)
          : legacyGroups;
        conversation.push(...renderOrderedResponses(groups, false, undefined, undefined, nativeChildren));
        hasLegacyReplies = legacyGroups.some((group) => group.mergedAssistantText?.trim());
      }
      for (const task of run.subtasks) {
        if (workerTaskIds.has(task.id)) continue;
        if (task.status === "completed" && !hasLegacyReplies && task.summary.trim() !== finalReview) {
          conversation.push(
            <SubagentActivityCard
              key={`${run.id}-${task.id}`}
              child={{
                id: task.id,
                title: task.title || "サブエージェント",
                prompt: task.prompt,
                status: task.status,
                result: task.summary,
                logs: [],
              }}
            />
          );
        } else if (task.status === "failed" && task.summary && task.summary !== run.last_error) {
          conversation.push(
            <ExecutionError
              key={task.id}
              error={task.summary}
              providerStatuses={providerStatuses}
              currentAgent={run.worker_agent}
              onSwitchModelAndRetry={callbacksRef.current.onSwitchModelAndRetry}
            />
          );
        }
      }
    };

    if (lastPlan < 0) {
      addReply(`${run.id}-plan`, run.plan_summary, "オーケストレーター");
      renderLegacyReplies();
    }
    // eslint-disable-next-line complexity -- フェーズ種別ごとのカード・エラー描画分岐のため許容
    activity.forEach((item, index) => {
      const key = `${run.id}-${index}`;
      const savedSummary = index === lastPlan ? run.plan_summary.trim()
        : index === lastReview ? run.review_summary.trim() : "";
      const hasRunError = index === activity.length - 1 && !!run.last_error;
      const failure = item.events.filter((event) => event.kind === "turn_failed").at(-1);
      const error = failure?.error || failure?.text || "";
      const recordedPhase = recordedPhases[index];
      const { rows, lastReply } = renderPhase(
        item, key, item.phase === "plan" ? "subtasks" : "verdict",
        item.phase === "worker" ? "サブエージェント" : "オーケストレーター",
        savedSummary,
        hasRunError && (run.last_error === error || (item.status === "failed" && !isGenericExitError(error))),
        item.phase === "worker",
        recordedPhase?.entries,
        recordedPhase?.children,
      );
      const after = item.after_log_id
        // Old runs did not persist the turn for the final review.
        || (index === lastReview ? run.submissions?.filter((message) => !message.question && !message.reply).at(-1)?.id : undefined);
      conversation = after && visibleTurnIds.has(after) ? rowsFor(after) : originalRows;
      if (item.phase === "worker") {
        const task = run.subtasks.find((task) => task.id === item.task_id);
        const isLastAttempt = !activity.slice(index + 1).some((later) => later.task_id === item.task_id);
        const result = lastReply || (isLastAttempt ? task?.summary : undefined);
        if (isLastAttempt) conversation.push(
          <SubagentActivityCard
            key={`${key}-child`}
            child={{
              id: item.external_session_id ?? `${run.id}/${item.task_id}/${item.pid}`,
              title: task?.title || "サブエージェント",
              prompt: task?.prompt ?? "",
              status: item.status,
              result: item.status === "completed" && result?.trim() !== run.review_summary.trim() ? result : undefined,
              logs: [],
            }}
            showResult={false}
            onOpenDetails={task && onOpenSubagentPane ? () => openSubagent(`${run.id}/${task.id}`) : undefined}
          />
        );
        conversation.push(...rows);
        if (task?.summary && isLastAttempt && item.status === "failed" && !failure && !hasRunError) {
          conversation.push(
            <ExecutionError
              key={`${key}-failure`}
              error={task.summary}
              providerStatuses={providerStatuses}
              currentAgent={run.worker_agent}
              onSwitchModelAndRetry={callbacksRef.current.onSwitchModelAndRetry}
            />
          );
        }
      } else {
        conversation.push(...rows);
      }
      if (index === lastPlan) {
        const phaseRows = conversation;
        conversation = originalRows;
        renderLegacyReplies();
        conversation = phaseRows;
      }
    });

    if (lastReview < 0 && run.review_summary.trim()) {
      const after = run.submissions?.filter((message) => !message.question && !message.reply).at(-1)?.id;
      conversation = after && visibleTurnIds.has(after) ? rowsFor(after) : originalRows;
      addReply(`${run.id}-review`, run.review_summary, "オーケストレーター");
    }
    for (const submission of run.submissions ?? []) {
      if (!shouldRenderSubmissionReply(submission, activityAfterIds, logIds)) continue;
      conversation = visibleTurnIds.has(submission.id) ? rowsFor(submission.id) : originalRows;
      addReply(`${run.id}-answer-${submission.id}`, submission.reply, "オーケストレーター");
    }
    if (stopTurn) {
      rowsFor(stopTurn).push(
        <ExecutionError
          key={`${run.id}-stop-${stopTurn}`}
          error={run.last_error}
          providerStatuses={providerStatuses}
          currentAgent={run.worker_agent}
          onSwitchModelAndRetry={callbacksRef.current.onSwitchModelAndRetry}
        />
      );
    }
    if (runAwaitsAnswer(run)) {
      const turnsWithRows = [...rowsByTurn].filter(([, rows]) => rows.length > 0).map(([id]) => id);
      rowsFor(latestRunTurnId(turnsWithRows, turns.map((turn) => turn.key), anchor)).push(
        <OrchestratorQuestionPanel
          key={`${run.id}-question`}
          run={run}
          onRunUpdated={updateOrchRun}
          providerStatuses={providerStatuses}
          onSwitchModelAndRetry={callbacksRef.current.onSwitchModelAndRetry}
        />
      );
    }
    return rowsByTurn;
  };

  const renderGoalActivity = (index: number) => goalPhases.flatMap(({ item, key, entries, children }) => {
    const anchor = item.task_id ? turns.findIndex((turn) => turn.key === item.task_id) : legacyGoalAnchorIdx;
    if (index !== anchor) return [];
    const author = item.phase === "worker" ? agentLabel : item.phase === "plan" ? "ゴール計画" : "ゴールレビュー";
    return renderPhase(item, key, "criteria", author, "", false, false, entries, children).rows;
  });

  const orchestratorSubmissionIds = useMemo(
    () => new Set(orchRuns.flatMap((run) => run.submissions?.map((entry) => entry.id) ?? [])),
    [orchRuns]
  );
  const visibleTurnIds = useMemo(() => new Set(turns.map((turn) => turn.key)), [turns]);
  const logIds = useMemo(() => new Set(orderedLogs.map((entry) => entry.id)), [orderedLogs]);
  const orchestratorRowsByTurn = useMemo(() => {
    const map = new Map<string, React.ReactNode[]>();
    const addOrchestratorRows = (run: OrchestratorRun, anchor: string, groups?: TimelineGroup[]) => {
      for (const [turn, rows] of orchestratorRows(run, anchor, groups)) {
        map.set(turn, [...(map.get(turn) ?? []), ...rows]);
      }
    };
    for (const [index, runs] of runsByTurnIdx) {
      const targetTurn = turns[index];
      if (!targetTurn) continue;
      runs.forEach((run, runIndex) =>
        addOrchestratorRows(run, targetTurn.key, runIndex === 0 ? targetTurn.responseGroups : undefined)
      );
    }
    unanchoredRuns.forEach((run) => addOrchestratorRows(run, run.id));
    return map;
  }, [
    orchRuns,
    runsByTurnIdx,
    unanchoredRuns,
    turns,
    orchestratorPhases,
    visibleTurnIds,
    logIds,
    nativeChildren,
    providerStatuses,
    currentAgent,
    expandedTools,
    expandedThoughts,
    expandedTurnHistory,
    subagentExecutions,
    taskKeysByDelegation.size,
  ]);
  let activeResponseIndex = turns.length - 1;
  while (activeResponseIndex >= 0 &&
    (turns[activeResponseIndex]?.user?.queuedTurn || turns[activeResponseIndex]?.user?.cancelledBeforeStart)) {
    activeResponseIndex--;
  }

  renderTurnResponsesRef.current = (groups, isActiveTurn, isLastTurn, turnChildren) => {
    const replies = groups.filter((group) => group.mergedAssistantText !== undefined);
    const terminalFailure = groups.filter((group) => group.entries[0]?.eventKind === "turn_failed").at(-1);
    const legacyFailure = !replies.length && !isActiveTurn
      ? groups.filter((group) => {
          const first = group.entries[0];
          return first?.role === "assistant" && isErrorEntry(first);
        }).at(-1)
      : undefined;
    const failure = (terminalFailure ?? legacyFailure)?.entries[0];
    const diagnostic = findFailureDiagnostic(groups.flatMap((group) => group.entries), failure);
    return renderOrderedResponses(groups, isActiveTurn, failure, () => failure && (
      <ExecutionError
        error={failure.content || lastError || ""}
        diagnostic={diagnostic?.content}
        onRetry={isLastTurn && !isActiveTurn ? callbacksRef.current.onRetry : undefined}
        onChooseModel={isLastTurn && !isActiveTurn ? callbacksRef.current.onChooseModel : undefined}
        providerStatuses={providerStatuses}
        currentAgent={currentAgent}
        failedAgent={failure.agent}
        onSwitchModelAndRetry={
          isLastTurn && !isActiveTurn ? callbacksRef.current.onSwitchModelAndRetry : undefined
        }
      />
    ), turnChildren);
  };
  const renderTurnResponses = useCallback(
    (
      groups: TimelineGroup[],
      isActiveTurn: boolean,
      isLastTurn: boolean,
      turnChildren: Map<SessionLogEntry, DelegatedSubagent[]>
    ) => renderTurnResponsesRef.current(groups, isActiveTurn, isLastTurn, turnChildren),
    [providerStatuses, currentAgent, lastError]
  );

  let firstVisibleTurnIdx = Math.max(0, turns.length - visibleTurnCount);
  if (goalSlot && goalAnchorIdx >= 0 && goalAnchorIdx < firstVisibleTurnIdx) {
    firstVisibleTurnIdx = goalAnchorIdx;
  }
  if (
    legacyGoalAnchorIdx >= 0 &&
    goal &&
    !["complete", "paused"].includes(goal.status) &&
    legacyGoalAnchorIdx < firstVisibleTurnIdx
  ) {
    firstVisibleTurnIdx = legacyGoalAnchorIdx;
  }
  for (const [idx, runs] of runsByTurnIdx) {
    if (
      idx < firstVisibleTurnIdx &&
      runs.some((r) => !["completed", "failed", "cancelled"].includes(r.status))
    ) {
      firstVisibleTurnIdx = idx;
    }
  }
  const hiddenTurnCount = firstVisibleTurnIdx;
  const visibleTurns = firstVisibleTurnIdx > 0 ? turns.slice(firstVisibleTurnIdx) : turns;
  const expandVisibleTurns = (nextCount: number) => {
    preserveScrollOnPrepend(() => {
      setVisibleTurnCount(nextCount);
    });
  };

  return (
    <div className="chiasma-chat-timeline-wrap" role="region" aria-label={`${sessionTitle}の会話`}>
      <div
        ref={scrollRef}
        className="chiasma-chat-timeline-scroll"
      >
        {orchError && (
          <p className="goal-connection-error" role="status">
            {orchError}
          </p>
        )}
        {unanchoredRuns.map((run) => (
          <section key={run.id} className="chat-turn" data-turn-id={run.trigger_log_id || run.id}>
            <div className="chat-msg-row user">
              <div className="chat-user-bubble"><MarkdownMessage text={run.objective} /></div>
            </div>
            {orchestratorRowsByTurn.get(run.id)}
          </section>
        ))}
        {goalSlot && goalAnchorIdx < 0 && goalSlot}
        {renderGoalActivity(-1)}
        {turns.length === 0 && unanchoredRuns.length === 0 && !orchError && (
          <div className="empty-session-log-hint">下部のプロンプトから作業を開始してください</div>
        )}
        {hiddenTurnCount > 0 && (
          <div className="chat-older-turns-bar">
            <button
              type="button"
              className="chat-older-turns-btn"
              onClick={() => expandVisibleTurns(visibleTurnCount + LOAD_MORE_TURNS_STEP)}
            >
              <IconClock />
              <span>
                過去のやり取りを表示（+{Math.min(LOAD_MORE_TURNS_STEP, hiddenTurnCount)}件 · 残り {hiddenTurnCount}ターン）
              </span>
            </button>
            {hiddenTurnCount > LOAD_MORE_TURNS_STEP && (
              <button
                type="button"
                className="chat-older-turns-btn"
                onClick={() => expandVisibleTurns(turns.length)}
              >
                すべて表示
              </button>
            )}
          </div>
        )}

        {/* eslint-disable-next-line complexity -- ターン種別判定とプロップス集約のため許容 */}
        {visibleTurns.map((turn, offsetIdx) => {
          const turnIdx = firstVisibleTurnIdx + offsetIdx;
          const isLastTurn = turnIdx === turns.length - 1;
          const orchestratorRuns = runsByTurnIdx.get(turnIdx) ?? [];
          const hasOrchestratorOwnedRun = orchestratorRuns.some((r) => r.managed_by !== "direct");
          const isOrchestratorTurn = hasOrchestratorOwnedRun ||
            orchestratorSubmissionIds.has(turn.key) || ORCH_ANCHOR_RE.test(turn.key);
          const isGoalTurn = (Boolean(goalSlot) && turnIdx === goalAnchorIdx) || GOAL_ANCHOR_RE.test(turn.key);
          const isActiveTurn = isRunning && turnIdx === activeResponseIndex && !isOrchestratorTurn && !isGoalTurn;
          const groups = hasOrchestratorOwnedRun ? [] : turn.responseGroups;
          const goalNodes = renderGoalActivity(turnIdx);

          let turnChildren = EMPTY_CHILDREN;
          if (nativeChildren.size > 0 && groups.length > 0) {
            const scoped = new Map<SessionLogEntry, DelegatedSubagent[]>();
            for (const grp of groups) {
              const e = grp.entries[0];
              const c = e ? nativeChildren.get(e) : undefined;
              if (e && c) scoped.set(e, c);
            }
            if (scoped.size > 0) {
              turnChildren = scoped;
            }
          }

          const expandedParts: string[] = [];
          for (const grp of groups) {
            const e = grp.entries[0];
            if (!e) continue;
            if (expandedTools[e.id]) expandedParts.push(`t:${e.id}`);
            if (expandedThoughts[e.id]) expandedParts.push(`th:${e.id}`);
            if (expandedTurnHistory[grp.key]) expandedParts.push(`h:${grp.key}`);
          }
          const turnExpanded = expandedParts.join(",");
          const hasChildren = turnChildren.size > 0;

          return (
            <ChatTurnSection
              key={turn.key}
              turn={turn}
              groups={groups}
              isActiveTurn={isActiveTurn}
              isLastTurn={isLastTurn}
              agentLabel={agentLabel}
              lastError={lastError}
              providerStatuses={providerStatuses}
              currentAgent={currentAgent}
              goalSlot={goalSlot && turnIdx === goalAnchorIdx ? goalSlot : undefined}
              orchestratorRows={orchestratorRowsByTurn.get(turn.key)}
              goalActivityRows={goalNodes.length > 0 ? goalNodes : EMPTY_NODES}
              turnExpanded={turnExpanded}
              turnChildren={turnChildren}
              turnExecutions={hasChildren ? subagentExecutions : EMPTY_EXECUTIONS}
              turnTaskKeysSize={hasChildren ? taskKeysByDelegation.size : 0}
              renderTurnResponses={renderTurnResponses}
              onResendCancelled={handleResendCancelled}
              onSendQueuedNow={handleSendQueuedNow}
              onPreviewImage={setPreviewImage}
              delivery={turn.user?.queuedTurn && turnDelivery?.queuedTurnId === turn.key ? turnDelivery : undefined}
              runClock={isActiveTurn ? runClock : undefined}
            />
          );
        })}

        {((lastDurationMs ?? 0) > 0 || (totalCostUsdMicros ?? 0) > 0) && (
          <div className="chat-metrics-row">
            <span className="chat-metrics-pill">
              <IconClock />
              {(lastDurationMs ?? 0) > 0 && (
                <span>{((lastDurationMs ?? 0) / 1000).toFixed(1)}s</span>
              )}
              {(lastDurationMs ?? 0) > 0 && (totalCostUsdMicros ?? 0) > 0 && (
                <span>·</span>
              )}
              {(totalCostUsdMicros ?? 0) > 0 && (
                <span>${((totalCostUsdMicros ?? 0) / 1_000_000).toFixed(3)}</span>
              )}
            </span>
          </div>
        )}

        {goal && (
          <GoalApprovalCards
            goal={goal}
            onRequestResolved={handleGoalRequestResolved}
          />
        )}

        {extraTrailingContent}
      </div>

      {Array.from(executionIds, (id) => (
        <SubagentExecutionObserver key={id} executionId={id} onUpdate={setSubagentExecutions} />
      ))}
      {subagentPaneHost && createPortal(
        <SubagentPane
          groups={paneGroups}
          selected={selectedChild}
          runControls={
            selectedRun && (
              <OrchestratorRunControls
                key={selectedRun.id}
                run={selectedRun}
                onRunUpdated={updateOrchRun}
                providerStatuses={providerStatuses}
                onSwitchModelAndRetry={callbacksRef.current.onSwitchModelAndRetry}
                inPane
              />
            )
          }
          onSelect={setSelectedChildKey}
          renderLogs={(logs, active) => {
            const groups: TimelineGroup[] = [];
            for (const log of logs) appendResponseGroup(groups, log);
            return renderOrderedResponses(groups, active, undefined, undefined, undefined, true);
          }}
        />,
        subagentPaneHost,
      )}
      {(() => {
        const centerStage = scrollRef.current?.closest(".center-stage");
        if (autoFollow || !centerStage) return null;
        return createPortal(
          <button
            type="button"
            className="chat-scroll-bottom-btn"
            onClick={jumpToBottom}
          >
            最新へ移動
          </button>,
          centerStage
        );
      })()}
      {previewImage && (
        <ImagePreview
          src={previewImage.src}
          name={previewImage.name}
          onClose={() => setPreviewImage(null)}
        />
      )}
    </div>
  );
});
