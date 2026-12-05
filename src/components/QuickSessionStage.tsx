import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import { extractRecentTurnLogs } from "../lib/epicSummary";
import { resolveQuickSessionPlacement } from "../lib/sessionStatus";
import type {
  AgentKind,
  ProviderAuthQuotaStatus,
  PulseDigest,
  QuickStandaloneSession,
  ReasoningEffort,
  SessionLogEntry,
  WorkspaceInfo,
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

interface QuickDigestCardProps {
  session: QuickStandaloneSession;
  collapsed: boolean;
  onToggleCollapse: () => void;
  onResummarize: () => void;
  latestDeltaNotice: { sessionId: string; ruleText: string } | null;
  onUndoDeltaReflection: () => void;
}

const QuickSessionDigestCard = React.memo<QuickDigestCardProps>((props) => {
  const { session } = props;
  const isAuth = resolveQuickSessionPlacement(session).badge.stopReason === "auth_required";
  const badgeCls = isAuth
    ? "badge-auth_required"
    : session.status === "needs_decision"
      ? "badge-needs_decision"
      : session.status === "running"
      ? "badge-running_in_worktree"
      : "badge-ready_for_review";
  const statusText = isAuth
    ? "認証待ち"
    : session.status === "needs_decision"
      ? "判断待ち"
      : session.status === "running"
      ? "自走中"
      : "完了";

  return (
    <section className={`session-digest-card digest-${isAuth ? "auth_required" : session.status}`}>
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
          <span className={`mc-status-badge ${badgeCls}`}>
            <span className="badge-dot" />
            {statusText}
          </span>
          <span className="digest-blocker-text">{session.pulseDigest.blockerReason}</span>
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
          {session.pulseDigest.conclusionLines.map((line, idx) => (
            <li key={idx}>{line}</li>
          ))}
          {props.latestDeltaNotice?.sessionId === session.id && (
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

interface QuickApprovalCardProps {
  sessionId: string;
  approval: NonNullable<QuickStandaloneSession["pendingApproval"]>;
  onRespond: (params: {
    sessionId: string;
    requestId: string;
    commandOrTool: string;
    approved: boolean;
    persistRuleToHarness?: boolean | undefined;
  }) => void;
}

const QuickApprovalCard = React.memo<QuickApprovalCardProps>(({ sessionId, approval, onRespond }) => (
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
));

export interface QuickSessionStageProps {
  session: QuickStandaloneSession;
  workspaceInfo: WorkspaceInfo;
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
  handleRespondInteractiveApproval: QuickApprovalCardProps["onRespond"];
  getLogsForSession: (
    sessionId: string,
    title: string,
    branch: string,
    digest: PulseDigest,
    logs?: SessionLogEntry[]
  ) => SessionLogEntry[];
  subagentPaneHost: HTMLDivElement | null;
  handleTimelineOpenSubagentPane: () => void;
  quickOrchestratorSession: React.ComponentProps<typeof ChatTimeline>["orchestratorSession"];
  quickGoalSession: React.ComponentProps<typeof ChatTimeline>["goalSession"];
  composerRunning: boolean;
  turnDelivery: React.ComponentProps<typeof ChatTimeline>["turnDelivery"];
  runClock: React.ComponentProps<typeof ChatTimeline>["runClock"];
  providerStatuses: ProviderAuthQuotaStatus[];
  handleQuickSwitchModelAndRetry: (nextAgent: AgentKind, nextModelId: string) => void;
  handleQuickResendCancelled: (id: string) => void;
  handleQuickSendQueuedNow?: ((id: string) => void) | undefined;
  handleQuickRetry?: (() => void) | undefined;
  handleQuickChooseModel: () => void;
  handleTimelineCopyText: (txt: string) => void;
  handleQuickFeedback: (rating: "up" | "down") => void;
  handleTimelineA2UIAction: (formattedMessage: string) => void;
  appendSessionTurn: (
    sessionId: string,
    userPrompt: string,
    agent: AgentKind,
    assistantText: string,
    turnId?: string,
    blocker?: string
  ) => string;
  handleCreatePrFromWorktree: (params: {
    title: string;
    branch: string;
    worktreePath?: string | undefined;
    sessionId?: string | undefined;
  }) => Promise<unknown>;
  setQuickSessions: React.Dispatch<React.SetStateAction<QuickStandaloneSession[]>>;
  runAgentSessionOnBackend: (
    sessionId: string,
    title: string,
    agent: AgentKind,
    prompt: string,
    epicId?: string,
    modelOverride?: { modelId: string; effort: ReasoningEffort },
    opts?: { worktreeMode?: "current_branch" | "isolated_worktree"; turnId?: string }
  ) => Promise<void>;
  proposalHandlers: SessionProposalHandlers;
}

function handleQuickDecisionClick(
  props: QuickSessionStageProps,
  opt: QuickStandaloneSession["pulseDigest"]["options"][number]
) {
  const { session } = props;
  const quickBranch = session.worktreeBranch || props.workspaceInfo.currentBranch || "main";
  if (opt.effect === "self_healed_push" || opt.id.startsWith("opt-push-heal")) {
    props.appendSessionTurn(
      session.id,
      opt.label,
      session.agent,
      "",
      undefined,
      session.pulseDigest.blockerReason
    );
    void props.handleCreatePrFromWorktree({
      title: session.title,
      branch: quickBranch,
      worktreePath: session.worktreePath,
      sessionId: session.id,
    });
    return;
  }
  const turnId = props.appendSessionTurn(
    session.id,
    opt.label,
    session.agent,
    "",
    undefined,
    session.pulseDigest.blockerReason
  );
  props.setQuickSessions((prev) =>
    prev.map((q) =>
      q.id === session.id
        ? { ...q, status: "running", pulseDigest: { ...q.pulseDigest, options: [] } }
        : q
    )
  );
  const resolvedWorktreeMode =
    session.worktreeMode === "worktree"
      ? "isolated_worktree"
      : session.worktreeMode === "current_branch"
        ? "current_branch"
        : undefined;
  void props.runAgentSessionOnBackend(
    session.id,
    session.title,
    session.agent,
    `判断方針「${opt.label}」(${opt.effect}) に従ってWorktree (${quickBranch}) の実装・検証を完了してください。`,
    undefined,
    session.modelId ? { modelId: session.modelId, effort: session.effort ?? "medium" } : undefined,
    {
      ...(resolvedWorktreeMode ? { worktreeMode: resolvedWorktreeMode } : {}),
      turnId,
    }
  );
}

export const QuickSessionStage = React.memo<QuickSessionStageProps>((props) => {
  const { session } = props;
  const quickLogs = props.getLogsForSession(
    session.id,
    session.title,
    session.worktreeBranch,
    session.pulseDigest,
    session.sessionLogs
  );
  const lastErr = findLastErrorEntry(quickLogs);

  return (
    <div className="codex-chat-stage">
      <div className="codex-left-ruler" aria-hidden="true">
        {Array.from({ length: 28 }).map((_, idx) => (
          <span key={idx} className="ruler-tick" />
        ))}
      </div>
      <div className="codex-chat-stream">
        <QuickSessionDigestCard
          session={session}
          collapsed={Boolean(props.digestCollapsedMap[session.id])}
          onToggleCollapse={() =>
            props.setDigestCollapsedMap((prev) => ({ ...prev, [session.id]: !prev[session.id] }))
          }
          onResummarize={() => {
            void props
              .summarizeSessionWithLightweightModel({
                sessionId: session.id,
                mode: "turn_complete",
                prompt: session.title,
                recentLogs: extractRecentTurnLogs(session.sessionLogs),
                branch: session.worktreeBranch,
                additions: session.additions ?? 0,
                deletions: session.deletions ?? 0,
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
        {session.pendingApproval && !session.pendingApproval.resolved && (
          <QuickApprovalCard
            sessionId={session.id}
            approval={session.pendingApproval}
            onRespond={props.handleRespondInteractiveApproval}
          />
        )}
        <ChatTimeline
          key={session.id}
          logs={quickLogs}
          subagentPaneHost={props.subagentPaneHost}
          onOpenSubagentPane={props.handleTimelineOpenSubagentPane}
          orchestratorSession={props.quickOrchestratorSession}
          goalSession={props.quickGoalSession}
          isRunning={props.composerRunning}
          turnDelivery={props.turnDelivery}
          runClock={props.runClock}
          sessionTitle={session.title}
          agentLabel={AGENT_LABELS[session.agent].short || session.agent}
          currentAgent={session.agent}
          providerStatuses={props.providerStatuses}
          onSwitchModelAndRetry={props.handleQuickSwitchModelAndRetry}
          lastError={lastErr?.content}
          lastDurationMs={session.lastDurationMs}
          totalCostUsdMicros={session.totalCostUsdMicros}
          onResendCancelled={props.handleQuickResendCancelled}
          onSendQueuedNow={props.handleQuickSendQueuedNow}
          onRetry={props.handleQuickRetry}
          onChooseModel={props.handleQuickChooseModel}
          onCopyText={props.handleTimelineCopyText}
          onFeedback={props.handleQuickFeedback}
          onA2UIAction={props.handleTimelineA2UIAction}
        />
        <SessionProposalCards
          ownerSessionId={session.id}
          proposals={session.sessionProposals}
          handlers={props.proposalHandlers}
        />
        {session.pulseDigest.options.length > 0 && (
          <div className="codex-inline-options">
            {session.pulseDigest.options.map((opt) => (
              <button
                key={opt.id}
                type="button"
                className="codex-reply-chip"
                onClick={() => handleQuickDecisionClick(props, opt)}
              >
                {opt.label}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
});
