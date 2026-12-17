import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import { extractRecentTurnLogs } from "../lib/epicSummary";
import { resolveStageFailureBannerProps, type ManagedRunFailureInfo } from "../lib/providerAuth";
import { findLatestErrorSinceLastUser, resolveSubItemPlacement } from "../lib/sessionStatus";
import { resolveDigestStatusBadge } from "../lib/sessionStatusIndicator";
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
import { usePendingApprovalSlot, type InteractiveApprovalCardProps } from "./InteractiveApprovalCard";
import { SessionProposalCards } from "./SessionProposalCards";
import { SessionFailureBanner } from "./SessionFailureBanner";
import type { SessionProposalHandlers } from "../hooks/useSessionProposals";
import {
  IconChevronDown,
  IconChevronRight,
  IconLightbulb,
  IconSparkles,
} from "./Icons";

interface FocusedDigestCardProps {
  item: EpicSubItem;
  collapsed: boolean;
  onToggleCollapse: () => void;
  onResummarize: () => void;
  latestDeltaNotice: { sessionId: string; ruleText: string } | null;
  onUndoDeltaReflection: () => void;
  managedStatus?: string | undefined;
}

const FocusedSubDigestCard = React.memo<FocusedDigestCardProps>((props) => {
  const { item } = props;
  const { badgeClass, badgeText, cardClass } = resolveDigestStatusBadge(
    resolveSubItemPlacement(item, props.managedStatus)
  );
  return (
    <section className={`session-digest-card ${cardClass}`}>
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
          <span className={`mc-status-badge ${badgeClass}`}>
            <span className="badge-dot" />
            {badgeText}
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

export interface FocusedSubSessionStageProps {
  focusedSubItem: EpicSubItem;
  managedStatus?: string | undefined;
  managedRunFailure?: ManagedRunFailureInfo | undefined;
  handleManagedRetry?: (() => void) | undefined;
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
  handleRespondInteractiveApproval: InteractiveApprovalCardProps["onRespond"];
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
  const lastErr = findLatestErrorSinceLastUser(sessionLogs);
  const failureBannerProps = resolveStageFailureBannerProps({
    managedStatus: props.managedStatus,
    managedRunFailure: props.managedRunFailure,
    fallbackSummary: focusedSubItem.stateSummary,
    defaultAgent: effectiveAgent,
    onManagedRetry: props.handleManagedRetry,
    onDirectRetry: props.handleFocusedRetry,
  });
  const approvalSlot = usePendingApprovalSlot(
    focusedSubItem.id,
    focusedSubItem.pendingApproval,
    props.handleRespondInteractiveApproval
  );

  return (
    <div className="codex-chat-stage" data-session-id={focusedSubItem.id}>
      <div className="codex-left-ruler" aria-hidden="true">
        {Array.from({ length: 28 }).map((_, idx) => (
          <span key={idx} className="ruler-tick" />
        ))}
      </div>
      <div className="codex-chat-stream">
        <FocusedSubDigestCard
          item={focusedSubItem}
          managedStatus={props.managedStatus}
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
        <SessionFailureBanner
          sessionId={focusedSubItem.id}
          errorEntry={lastErr}
          {...failureBannerProps}
          isRunning={props.composerRunning}
        />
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
          extraTrailingContent={approvalSlot}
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
