import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import { extractRecentTurnLogs } from "../lib/epicSummary";
import { resolveSubItemPlacement } from "../lib/sessionStatus";
import type {
  AgentKind,
  DecisionOption,
  EpicSubItem,
  ProviderAuthQuotaStatus,
  PulseDigest,
  SessionLogEntry,
} from "../types/kanban";
import { AGENT_LABELS } from "../lib/modelCatalog";
import { ChatTimeline } from "./ChatTimeline";
import { SessionProposalCards } from "./SessionProposalCards";
import type { SessionProposalHandlers } from "../hooks/useSessionProposals";
import {
  IconApproval,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconClose,
  IconLightbulb,
  IconPlusCircle,
  IconSparkles,
} from "./Icons";

function findLastErrorEntry(logs: SessionLogEntry[]): SessionLogEntry | undefined {
  for (let i = logs.length - 1; i >= 0; i--) {
    const l = logs[i];
    if (l && (l.isError || l.eventKind === "turn_failed")) return l;
  }
  return undefined;
}

const HEALTH_LABELS: Record<EpicSubItem["health"], string> = {
  draft_conflict: "要対応：マージ競合",
  draft_ci_failed: "要対応：CI失敗",
  needs_decision: "判断待ち",
  running_in_worktree: "Worktreeで自走中",
  ready_for_review: "レビュー準備完了",
  merged_unreleased: "Merged（未リリース）",
};

interface FocusedDigestCardProps {
  item: EpicSubItem;
  collapsed: boolean;
  onToggleCollapse: () => void;
  onResummarize: () => void;
  latestDeltaNotice: { sessionId: string; ruleText: string } | null;
  onUndoDeltaReflection: () => void;
}

const FocusedSubDigestCard = React.memo<FocusedDigestCardProps>((props) => {
  const { item } = props;
  const isAuth = resolveSubItemPlacement(item).badge.stopReason === "auth_required";
  const statusKey = isAuth ? "auth_required" : item.health;
  return (
    <section className={`session-digest-card digest-${statusKey}`}>
      <div
        className="session-digest-header"
        role="button"
        tabIndex={0}
        aria-expanded={!props.collapsed}
        onClick={props.onToggleCollapse}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
            e.preventDefault();
            props.onToggleCollapse();
          }
        }}
      >
        <div className="digest-header-left">
          <span className="digest-section-tag">現在のサマリー</span>
          <span className={`mc-status-badge badge-${statusKey}`}>
            <span className="badge-dot" />
            {isAuth ? "認証待ち" : HEALTH_LABELS[item.health]}
          </span>
          <span className="digest-blocker-text">{item.pulseDigest.blockerReason}</span>
        </div>
        <div style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
          <button
            type="button"
            className="header-ghost-icon-btn"
            style={{
              fontSize: 10.5,
              padding: "2px 7px",
              display: "inline-flex",
              alignItems: "center",
              gap: 4,
            }}
            title="軽量モデルで3行サマリーを再生成"
            onClick={(e) => {
              e.stopPropagation();
              props.onResummarize();
            }}
          >
            <IconSparkles /> 再要約
          </button>
          <span className="chevron">
            {props.collapsed ? <IconChevronRight /> : <IconChevronDown />}
          </span>
        </div>
      </div>

      {!props.collapsed && (
        <ul className="session-digest-bullets">
          {item.pulseDigest.conclusionLines.map((line, idx) => (
            <li key={idx}>{line}</li>
          ))}
          {props.latestDeltaNotice?.sessionId === item.id && (
            <li
              style={{
                color: "#93c5fd",
                fontSize: 11.5,
                display: "flex",
                alignItems: "center",
                gap: 8,
              }}
            >
              <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                <IconLightbulb />
                修正傾向から「{props.latestDeltaNotice.ruleText}」をHarness²に記憶しました
              </span>
              <button
                type="button"
                className="header-ghost-icon-btn"
                style={{ fontSize: 10.5, padding: "1px 6px" }}
                onClick={props.onUndoDeltaReflection}
              >
                取消
              </button>
            </li>
          )}
        </ul>
      )}
    </section>
  );
});

interface FocusedApprovalCardProps {
  sessionId: string;
  approval: NonNullable<EpicSubItem["pendingApproval"]>;
  onRespond: (params: {
    sessionId: string;
    requestId: string;
    commandOrTool: string;
    approved: boolean;
    persistRuleToHarness?: boolean | undefined;
  }) => void;
}

const FocusedApprovalCard = React.memo<FocusedApprovalCardProps>(
  ({ sessionId, approval, onRespond }) => (
    <div className="interactive-approval-card">
      <div className="interactive-approval-header">
        <span className="interactive-approval-badge">
          <IconApproval /> 実行承認リクエスト (ask_permission)
        </span>
        <code className="interactive-approval-cmd">{approval.commandOrTool}</code>
      </div>
      <p className="interactive-approval-reason">{approval.reason}</p>
      <div className="interactive-approval-actions">
        <button
          type="button"
          className="interactive-approval-btn approve"
          onClick={() =>
            onRespond({
              sessionId,
              requestId: approval.requestId,
              commandOrTool: approval.commandOrTool,
              approved: true,
              persistRuleToHarness: false,
            })
          }
        >
          <IconCheck />
          <span>承認して実行</span>
        </button>
        <button
          type="button"
          className="interactive-approval-btn persist"
          onClick={() =>
            onRespond({
              sessionId,
              requestId: approval.requestId,
              commandOrTool: approval.commandOrTool,
              approved: true,
              persistRuleToHarness: true,
            })
          }
        >
          <IconPlusCircle />
          <span>承認＋Harness² Permissions恒久登録</span>
        </button>
        <button
          type="button"
          className="interactive-approval-btn reject"
          onClick={() =>
            onRespond({
              sessionId,
              requestId: approval.requestId,
              commandOrTool: approval.commandOrTool,
              approved: false,
            })
          }
        >
          <IconClose />
          <span>拒否</span>
        </button>
      </div>
    </div>
  )
);

export interface FocusedSubSessionStageProps {
  focusedSubItem: EpicSubItem;
  digestCollapsedMap: Record<string, boolean>;
  setDigestCollapsedMap: React.Dispatch<React.SetStateAction<Record<string, boolean>>>;
  latestDeltaNotice: { sessionId: string; ruleText: string } | null;
  handleUndoDeltaReflection: () => void;
  summarizeSessionWithLightweightModel: (params: {
    sessionId: string;
    mode: "turn_complete";
    prompt: string;
    recentLogs: string;
    branch: string;
    additions: number;
    deletions: number;
  }) => Promise<{ summarizedBy: string } | null>;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
  handleRespondInteractiveApproval: FocusedApprovalCardProps["onRespond"];
  getLogsForSession: (
    sessionId: string,
    title: string,
    branch: string,
    digest: PulseDigest,
    logs?: SessionLogEntry[]
  ) => SessionLogEntry[];
  getEffectiveAgentForItem: (item: EpicSubItem) => AgentKind;
  subagentPaneHost: HTMLDivElement | null;
  handleTimelineOpenSubagentPane: () => void;
  focusedOrchestratorSession: React.ComponentProps<typeof ChatTimeline>["orchestratorSession"];
  focusedGoalSession: React.ComponentProps<typeof ChatTimeline>["goalSession"];
  composerRunning: boolean;
  turnDelivery: React.ComponentProps<typeof ChatTimeline>["turnDelivery"];
  runClock: React.ComponentProps<typeof ChatTimeline>["runClock"];
  providerStatuses: ProviderAuthQuotaStatus[];
  handleFocusedSwitchModelAndRetry: (nextAgent: AgentKind, nextModelId: string) => void;
  handleFocusedResendCancelled: (id: string) => void;
  handleFocusedSendQueuedNow?: ((id: string) => void) | undefined;
  handleFocusedRetry?: (() => void) | undefined;
  handleFocusedChooseModel: () => void;
  handleTimelineCopyText: (txt: string) => void;
  handleFocusedFeedback: (rating: "up" | "down") => void;
  handleTimelineA2UIAction?: ((formattedMessage: string) => void) | undefined;
  handleDecisionOptionClick: (item: EpicSubItem, opt: DecisionOption) => void;
  runningPpc: boolean;
  handleRunProposeProbeCompose: () => Promise<void>;
  proposalHandlers: SessionProposalHandlers;
}

const FocusedDecisionOptionsBar = React.memo<{
  item: EpicSubItem;
  runningPpc: boolean;
  onDecisionOptionClick: (item: EpicSubItem, option: DecisionOption) => void;
  onRunProposeProbeCompose: () => void;
}>(({ item, runningPpc, onDecisionOptionClick, onRunProposeProbeCompose }) => {
  if (item.pulseDigest.options.length === 0) return null;
  return (
    <div className="codex-inline-options">
      {item.pulseDigest.options.map((opt) => (
        <button
          key={opt.id}
          type="button"
          className="codex-reply-chip"
          onClick={() => onDecisionOptionClick(item, opt)}
        >
          {opt.label.replace(/^\u26a1\s*/, "")}
        </button>
      ))}
      {item.pulseDigest.options.length >= 2 && (
        <button
          type="button"
          className="codex-reply-chip"
          disabled={runningPpc}
          onClick={onRunProposeProbeCompose}
          title="2つのアプローチを別Worktreeで並列試行し、実際のDiff行数とテスト結果で比較"
        >
          {runningPpc ? "Worktree比較中..." : "両案を別Worktreeで比較"}
        </button>
      )}
    </div>
  );
});

export const FocusedSubSessionStage = React.memo<FocusedSubSessionStageProps>((props) => {
  const { focusedSubItem } = props;
  const sessionLogs = props.getLogsForSession(
    focusedSubItem.id,
    focusedSubItem.title,
    focusedSubItem.worktreeBranch,
    focusedSubItem.pulseDigest,
    focusedSubItem.sessionLogs
  );
  const effectiveAgent = props.getEffectiveAgentForItem(focusedSubItem);
  const lastErr = findLastErrorEntry(sessionLogs);

  return (
    <div className="codex-chat-stage">
      <div className="codex-left-ruler" aria-hidden="true">
        {Array.from({ length: 28 }).map((_, idx) => (
          <span key={idx} className="ruler-tick" />
        ))}
      </div>
      <div className="codex-chat-stream">
        <FocusedSubDigestCard
          item={focusedSubItem}
          collapsed={Boolean(props.digestCollapsedMap[focusedSubItem.id])}
          onToggleCollapse={() =>
            props.setDigestCollapsedMap((prev) => ({
              ...prev,
              [focusedSubItem.id]: !prev[focusedSubItem.id],
            }))
          }
          onResummarize={() => {
            void props
              .summarizeSessionWithLightweightModel({
                sessionId: focusedSubItem.id,
                mode: "turn_complete",
                prompt: focusedSubItem.title,
                recentLogs: extractRecentTurnLogs(focusedSubItem.sessionLogs),
                branch: focusedSubItem.worktreeBranch,
                additions: focusedSubItem.additions,
                deletions: focusedSubItem.deletions,
              })
              .then((result) => {
                props.setToastMessage(
                  result
                    ? `サマリーを更新しました（${result.summarizedBy}）`
                    : "サマリーを更新できませんでした"
                );
              });
          }}
          latestDeltaNotice={props.latestDeltaNotice}
          onUndoDeltaReflection={props.handleUndoDeltaReflection}
        />
        {focusedSubItem.pendingApproval && !focusedSubItem.pendingApproval.resolved && (
          <FocusedApprovalCard
            sessionId={focusedSubItem.id}
            approval={focusedSubItem.pendingApproval}
            onRespond={props.handleRespondInteractiveApproval}
          />
        )}
        <ChatTimeline
          key={focusedSubItem.id}
          logs={sessionLogs}
          subagentPaneHost={props.subagentPaneHost}
          onOpenSubagentPane={props.handleTimelineOpenSubagentPane}
          orchestratorSession={props.focusedOrchestratorSession}
          goalSession={props.focusedGoalSession}
          isRunning={props.composerRunning}
          turnDelivery={props.turnDelivery}
          runClock={props.runClock}
          sessionTitle={focusedSubItem.title}
          agentLabel={AGENT_LABELS[effectiveAgent].short || effectiveAgent}
          currentAgent={effectiveAgent}
          providerStatuses={props.providerStatuses}
          onSwitchModelAndRetry={props.handleFocusedSwitchModelAndRetry}
          lastError={lastErr?.content}
          lastDurationMs={focusedSubItem.lastDurationMs}
          totalCostUsdMicros={focusedSubItem.totalCostUsdMicros}
          onResendCancelled={props.handleFocusedResendCancelled}
          onSendQueuedNow={props.handleFocusedSendQueuedNow}
          onRetry={props.handleFocusedRetry}
          onChooseModel={props.handleFocusedChooseModel}
          onCopyText={props.handleTimelineCopyText}
          onFeedback={props.handleFocusedFeedback}
          onA2UIAction={props.handleTimelineA2UIAction}
        />
        <SessionProposalCards
          ownerSessionId={focusedSubItem.id}
          proposals={focusedSubItem.sessionProposals}
          handlers={props.proposalHandlers}
        />
        <FocusedDecisionOptionsBar
          item={focusedSubItem}
          runningPpc={props.runningPpc}
          onDecisionOptionClick={props.handleDecisionOptionClick}
          onRunProposeProbeCompose={props.handleRunProposeProbeCompose}
        />
      </div>
    </div>
  );
});
