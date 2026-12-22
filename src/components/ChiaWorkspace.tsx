import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  clearChiaChatHistory,
  fetchChiaChatHistory,
  fetchChiaHistory,
  fetchChiaOperations,
  sendChiaChatMessage,
  type ChiaActivityState,
  type ChiaBotsResponse,
  type ChiaChatMessage,
  type ChiaHistoryEntry,
  type ChiaKarteResponse,
  type ChiaOperationsResponse,
  type ChiaRuntimeSummary,
  type ChiaStatusResponse,
} from "../lib/chia";
import { isImeComposingEvent } from "../lib/ime";
import type { ResidentPermission, ResidentStatusResponse } from "../lib/residentAgent";
import { formatChiaOutcomeLabel } from "../lib/chiaLabels";
import { ChiaAvatar, chiaActivityPhaseToMood } from "./ChiaAvatar";
import {
  ChiaApprovalsPanel,
  ChiaHistoryPanel,
  ChiaProposalsPanel,
  formatEpochShort,
} from "./ChiaActivityPanel";
import { ChiaKarteSection, type CorrectChiaKarteHandler } from "./ChiaKarteSection";
import { ChiaPermissionsPanel } from "./ChiaPermissionsPanel";

export type ChiaWorkspaceTab =
  | "chat"
  | "history"
  | "proposals"
  | "approvals"
  | "permissions"
  | "karte";

export interface ChiaWorkspaceProps {
  chiaStatus: ChiaStatusResponse | null;
  chiaActivity: ChiaActivityState;
  chiaBots: ChiaBotsResponse | null;
  chiaKarte: ChiaKarteResponse | null;
  residentStatus: ResidentStatusResponse | null;
  activeProjectId?: string | undefined;
  initialTab?: ChiaWorkspaceTab | undefined;
  onRefreshResident?: (() => Promise<void>) | undefined;
  onToggleResidentPause: () => void;
  onRetryChiaEvaluate: () => void;
  onOpenProviderLogin: () => void;
  onOpenChiaSettings: () => void;
  onOpenAttentionQueue: () => void;
  onOpenSession?: ((projectId: string, sessionId: string) => void) | undefined;
  onUpdateProjectResident?:
    | ((
        projectId: string,
        residentAgent: { enabled: boolean; permission: ResidentPermission }
      ) => Promise<boolean>)
    | undefined;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  onCorrectChiaKarteEntry?: CorrectChiaKarteHandler | undefined;
  onDeleteChiaKarteEntry?: ((id: string) => void) | undefined;
}

const BOT_ROLE_LABELS: Record<string, string> = {
  researcher: "調査",
  developer: "開発",
  qa: "検証",
  coordinator: "整理",
};

const QUICK_PROMPTS = [
  "今何をしている？",
  "なぜ動かない？",
  "止まっている作業を整理して",
];

function findPrecedingUserMessage(messages: readonly ChiaChatMessage[], idx: number): string {
  for (let i = idx - 1; i >= 0; i -= 1) {
    const candidate = messages[i];
    if (candidate && candidate.role === "user" && candidate.content.trim()) {
      return candidate.content;
    }
  }
  return "今何をしている？";
}

function resolveInactiveActionFlags(
  summary: ChiaRuntimeSummary | undefined,
  chiaActivity: ChiaActivityState
) {
  const reasons = summary?.inactiveReasons ?? [];
  const labels = summary?.inactiveReasonLabels ?? [];
  const hasPaused = reasons.includes("paused") || chiaActivity.phase === "paused";
  const hasNoEnabled = reasons.includes("no_enabled_projects") || chiaActivity.phase === "disabled";
  const hasObserveOnly = reasons.includes("observe_only");
  const hasAuthErr = chiaActivity.llmError?.authRequired === true;
  const hasLlmErr = reasons.includes("llm_error") || Boolean(chiaActivity.llmError);
  const visible = reasons.length > 0 || chiaActivity.phase === "paused" || chiaActivity.phase === "disabled";
  return { visible, labels, hasPaused, hasNoEnabled, hasObserveOnly, hasAuthErr, hasLlmErr };
}

function ChiaInactiveBanner(props: {
  summary: ChiaRuntimeSummary | undefined;
  chiaActivity: ChiaActivityState;
  onToggleResidentPause: () => void;
  onRetryChiaEvaluate: () => void;
  onOpenProviderLogin: () => void;
  onSelectPermissionsTab: () => void;
}) {
  const flags = resolveInactiveActionFlags(props.summary, props.chiaActivity);
  if (!flags.visible) return null;

  return (
    <div className="chia-ws-alert" data-testid="chia-ws-inactive-banner">
      <div className="chia-ws-alert-text">
        <strong>動けない理由:</strong>{" "}
        {flags.labels.length > 0 ? flags.labels.join(" / ") : props.chiaActivity.workSummary}
      </div>
      <div className="chia-ws-alert-actions">
        {flags.hasPaused && (
          <button
            type="button"
            style={{ outline: "none" }}
            className="chia-btn chia-btn--primary"
            data-testid="chia-ws-resume-btn"
            onClick={props.onToggleResidentPause}
          >
            巡回を再開
          </button>
        )}
        {(flags.hasNoEnabled || flags.hasObserveOnly) && (
          <button
            type="button"
            style={{ outline: "none" }}
            className="chia-btn chia-btn--primary"
            data-testid="chia-ws-setup-perm-btn"
            onClick={props.onSelectPermissionsTab}
          >
            {flags.hasNoEnabled ? "プロジェクトを有効化" : "許可を設定"}
          </button>
        )}
        {flags.hasAuthErr && (
          <button
            type="button"
            style={{ outline: "none" }}
            className="chia-btn chia-btn--subtle"
            onClick={props.onOpenProviderLogin}
          >
            ログイン設定
          </button>
        )}
        {flags.hasLlmErr && !flags.hasAuthErr && (
          <button
            type="button"
            style={{ outline: "none" }}
            className="chia-btn chia-btn--subtle"
            onClick={props.onRetryChiaEvaluate}
          >
            再評価
          </button>
        )}
      </div>
    </div>
  );
}

function ChiaChatPanel(props: {
  messages: readonly ChiaChatMessage[];
  chiaBots: ChiaBotsResponse | null;
  loading: boolean;
  sending: boolean;
  error: string | null;
  draft: string;
  setDraft: React.Dispatch<React.SetStateAction<string>>;
  onSend: (text?: string) => void;
  onClear: () => void;
}) {
  const { messages, chiaBots, loading, sending, error, draft, setDraft, onSend, onClear } = props;
  const activeTasks = (chiaBots?.tasks ?? []).filter((t) => t.status === "running" || t.status === "queued");
  const messagesRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (messages.length === 0 && !sending) return;
    const el = messagesRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [messages.length, sending]);

  return (
    <div className="chia-chat-panel" data-testid="chia-chat-panel">
      <div className="chia-chat-toolbar">
        <div className="chia-quick-prompts">
          {QUICK_PROMPTS.map((q) => (
            <button
              key={q}
              type="button"
              style={{ outline: "none" }}
              className="chia-chip-btn"
              disabled={sending}
              onClick={() => onSend(q)}
            >
              {q}
            </button>
          ))}
        </div>
        {messages.length > 0 && (
          <button
            type="button"
            style={{ outline: "none" }}
            className="chia-btn chia-btn--subtle"
            onClick={onClear}
          >
            履歴クリア
          </button>
        )}
      </div>

      {activeTasks.length > 0 && (
        <div className="chia-delegation-bar" data-testid="chia-chat-delegations">
          <span className="chia-perm-section-label">委任中の作業 ({activeTasks.length}件)</span>
          <div className="chia-delegation-list">
            {activeTasks.slice(0, 4).map((t) => (
              <span key={t.id} className="chia-badge">
                {BOT_ROLE_LABELS[t.role] ?? t.role}: {t.objective} ({formatChiaOutcomeLabel(t.status)})
              </span>
            ))}
          </div>
        </div>
      )}

      {error && <div className="chia-inline-error">{error}</div>}

      <div className="chia-chat-messages" ref={messagesRef} data-testid="chia-chat-messages">
        {loading ? (
          <div className="chia-empty-state">会話履歴を読み込み中...</div>
        ) : messages.length === 0 ? (
          <div className="chia-empty-state">
            Chia に現在の稼働状況や動かない理由を尋ねたり、調査・整理の作業を依頼できます。
          </div>
        ) : (
          messages.map((m, idx) => (
            <div
              key={m.id}
              className={`chia-chat-bubble chia-chat-bubble--${m.role}`}
              data-testid={`chia-chat-msg-${m.role}`}
            >
              <div className="chia-chat-meta">
                <span>{m.role === "user" ? "あなた" : "Chia"}</span>
                <span>{formatEpochShort(m.timestampEpoch)}</span>
                {m.provider && <span className="chia-badge">{m.provider}</span>}
              </div>
              <div className="chia-chat-content">{m.content}</div>
              {m.delegatedTasks.length > 0 && (
                <div className="chia-chat-delegated">
                  委任タスク: {m.delegatedTasks.join(", ")}
                </div>
              )}
              {m.llmError && (
                <div className="chia-chat-err-detail" data-testid="chia-chat-llm-error">
                  <span>{m.llmError.kindLabel}: {m.llmError.reason}</span>
                  {m.llmError.retryable && (
                    <button
                      type="button"
                      style={{ outline: "none" }}
                      className="chia-btn chia-btn--subtle"
                      data-testid="chia-chat-retry-btn"
                      onClick={() => onSend(findPrecedingUserMessage(messages, idx))}
                    >
                      再試行
                    </button>
                  )}
                </div>
              )}
            </div>
          ))
        )}
      </div>

      <div className="chia-chat-composer">
        <input
          type="text"
          className="chia-input"
          data-testid="chia-chat-input"
          placeholder="Chia に相談または依頼する"
          value={draft}
          disabled={sending}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (isImeComposingEvent(e)) return;
            if (e.key === "Enter") {
              e.preventDefault();
              onSend();
            }
          }}
        />
        <button
          type="button"
          style={{ outline: "none" }}
          className="chia-btn chia-btn--primary"
          data-testid="chia-chat-send-btn"
          disabled={sending || !draft.trim()}
          onClick={() => onSend()}
        >
          {sending ? "送信中..." : "送信"}
        </button>
      </div>
    </div>
  );
}

function ChiaWorkspaceHeader(props: {
  chiaStatus: ChiaStatusResponse | null;
  chiaActivity: ChiaActivityState;
  onToggleResidentPause: () => void;
  onOpenAttentionQueue: () => void;
  onOpenChiaSettings: () => void;
}) {
  const { chiaStatus, chiaActivity } = props;
  return (
    <div className="chia-ws-header">
      <div className="chia-ws-identity">
        <ChiaAvatar
          config={chiaStatus?.appearance}
          mood={chiaActivityPhaseToMood(chiaActivity.phase)}
          size={40}
          testId="chia-ws-avatar"
        />
        <div>
          <div className="chia-ws-title-row">
            <h1 className="chia-ws-title">Chia</h1>
            <span className={`chia-phase-pill chia-phase-pill--${chiaActivity.phase}`} data-testid="chia-ws-phase">
              {chiaActivity.label}
            </span>
          </div>
          <div className="chia-ws-subtitle">{chiaActivity.workSummary}</div>
        </div>
      </div>
      <div className="chia-ws-header-actions">
        <button
          type="button"
          style={{ outline: "none" }}
          className="chia-btn chia-btn--subtle"
          data-testid="chia-ws-pause-btn"
          onClick={props.onToggleResidentPause}
        >
          {chiaActivity.phase === "paused" ? "再開" : "一時停止"}
        </button>
        <button
          type="button"
          style={{ outline: "none" }}
          className="chia-btn chia-btn--subtle"
          onClick={props.onOpenAttentionQueue}
        >
          要対応キュー
        </button>
        <button
          type="button"
          style={{ outline: "none" }}
          className="chia-btn chia-btn--subtle"
          data-testid="chia-ws-settings-btn"
          onClick={props.onOpenChiaSettings}
        >
          モデル・外見設定
        </button>
      </div>
    </div>
  );
}

function ChiaWorkspaceMetrics(props: {
  summary: ChiaRuntimeSummary | undefined;
  enabledCount: number;
  totalProjects: number;
}) {
  const { summary, enabledCount, totalProjects } = props;
  return (
    <div className="chia-ws-metrics" data-testid="chia-ws-metrics">
      <div className="chia-metric-cell">
        <span className="chia-metric-label">最終巡回</span>
        <span className="chia-metric-val">{formatEpochShort(summary?.lastPatrolEpoch)}</span>
      </div>
      <div className="chia-metric-cell">
        <span className="chia-metric-label">次回予定</span>
        <span className="chia-metric-val">{formatEpochShort(summary?.nextPatrolEpoch)}</span>
      </div>
      <div className="chia-metric-cell">
        <span className="chia-metric-label">有効プロジェクト</span>
        <span className="chia-metric-val">
          {enabledCount} / {summary?.totalProjectCount ?? totalProjects}
        </span>
      </div>
      <div className="chia-metric-cell">
        <span className="chia-metric-label">監視対象</span>
        <span className="chia-metric-val">
          PR {summary?.watchedPrCount ?? 0} · Issue {summary?.watchedIssueCount ?? 0} · Session{" "}
          {summary?.monitoredSessionCount ?? 0}
        </span>
      </div>
    </div>
  );
}

function ChiaKarteTabView(props: {
  chiaKarte: ChiaKarteResponse | null;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  onCorrectChiaKarteEntry?: CorrectChiaKarteHandler | undefined;
  onDeleteChiaKarteEntry?: ((id: string) => void) | undefined;
}) {
  if (!props.chiaKarte) {
    return (
      <div className="chia-empty-state" data-testid="chia-karte-empty">
        カルテ情報はまだ読み込まれていません。
      </div>
    );
  }
  return (
    <ChiaKarteSection
      chiaKarte={props.chiaKarte}
      onToggleChiaKarteLearning={props.onToggleChiaKarteLearning}
      onCorrectChiaKarteEntry={props.onCorrectChiaKarteEntry}
      onDeleteChiaKarteEntry={props.onDeleteChiaKarteEntry}
    />
  );
}

function ChiaWorkspaceBody(props: {
  tab: ChiaWorkspaceTab;
  messages: readonly ChiaChatMessage[];
  chiaBots: ChiaBotsResponse | null;
  loading: boolean;
  sending: boolean;
  error: string | null;
  draft: string;
  setDraft: React.Dispatch<React.SetStateAction<string>>;
  onSend: (text?: string) => void;
  onClear: () => void;
  history: readonly ChiaHistoryEntry[];
  ops: ChiaOperationsResponse | null;
  projects: readonly import("../lib/residentAgent").ResidentProjectStatus[];
  refreshEverything: () => Promise<void>;
  onSelectPermissionsTab: () => void;
  onOpenSession?: ((projectId: string, sessionId: string) => void) | undefined;
  onUpdateProjectResident?: ChiaWorkspaceProps["onUpdateProjectResident"];
  chiaKarte: ChiaKarteResponse | null;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  onCorrectChiaKarteEntry?: CorrectChiaKarteHandler | undefined;
  onDeleteChiaKarteEntry?: ((id: string) => void) | undefined;
}) {
  const { tab } = props;
  if (tab === "chat") {
    return (
      <ChiaChatPanel
        messages={props.messages}
        chiaBots={props.chiaBots}
        loading={props.loading}
        sending={props.sending}
        error={props.error}
        draft={props.draft}
        setDraft={props.setDraft}
        onSend={props.onSend}
        onClear={props.onClear}
      />
    );
  }
  if (tab === "history") {
    return <ChiaHistoryPanel history={props.history} records={props.ops?.records ?? []} />;
  }
  if (tab === "proposals") {
    return (
      <ChiaProposalsPanel
        proposals={props.ops?.proposals ?? []}
        onRefresh={props.refreshEverything}
        onOpenPermissionsTab={props.onSelectPermissionsTab}
        onOpenSession={props.onOpenSession}
      />
    );
  }
  if (tab === "approvals") {
    return <ChiaApprovalsPanel approvals={props.ops?.approvals ?? []} onRefresh={props.refreshEverything} />;
  }
  if (tab === "permissions") {
    return (
      <ChiaPermissionsPanel
        projects={props.projects}
        onRefresh={props.refreshEverything}
        onUpdateProjectResident={props.onUpdateProjectResident}
      />
    );
  }
  return (
    <ChiaKarteTabView
      chiaKarte={props.chiaKarte}
      onToggleChiaKarteLearning={props.onToggleChiaKarteLearning}
      onCorrectChiaKarteEntry={props.onCorrectChiaKarteEntry}
      onDeleteChiaKarteEntry={props.onDeleteChiaKarteEntry}
    />
  );
}

function useChiaWorkspaceData(params: {
  initialTab?: ChiaWorkspaceTab | undefined;
  chiaStatus: ChiaStatusResponse | null;
  chiaActivity: ChiaActivityState;
  activeProjectId?: string | undefined;
  onRefreshResident?: (() => Promise<void>) | undefined;
}) {
  const { initialTab, chiaStatus, chiaActivity, activeProjectId, onRefreshResident } = params;
  const [tab, setTab] = useState<ChiaWorkspaceTab>(initialTab ?? "chat");
  const [messages, setMessages] = useState<ChiaChatMessage[]>([]);
  const [runtimeSummary, setRuntimeSummary] = useState<ChiaRuntimeSummary | undefined>(
    chiaStatus?.runtimeSummary
  );
  const [history, setHistory] = useState<ChiaHistoryEntry[]>(chiaStatus?.history ?? []);
  const [ops, setOps] = useState<ChiaOperationsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState("");

  useEffect(() => {
    if (initialTab) setTab(initialTab);
  }, [initialTab]);

  const refreshAll = useCallback(async () => {
    setError(null);
    try {
      const [chatRes, histRes, opsRes] = await Promise.all([
        fetchChiaChatHistory(),
        fetchChiaHistory(),
        fetchChiaOperations(),
      ]);
      if (chatRes) {
        setMessages(chatRes.messages);
        if (chatRes.runtimeSummary) setRuntimeSummary(chatRes.runtimeSummary);
      }
      setHistory(histRes);
      if (opsRes) setOps(opsRes);
    } catch {
      setError("Chia データの取得に失敗しました");
    } finally {
      setLoading(false);
    }
  }, []);

  const refreshEverything = useCallback(async () => {
    await Promise.all([
      refreshAll(),
      onRefreshResident ? onRefreshResident() : Promise.resolve(),
    ]);
  }, [refreshAll, onRefreshResident]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll, chiaStatus?.decision.evaluatedAtEpoch, chiaActivity.updatedAtEpoch]);

  useEffect(() => {
    if (chiaStatus?.runtimeSummary) setRuntimeSummary(chiaStatus.runtimeSummary);
    if (chiaStatus?.history) setHistory(chiaStatus.history);
  }, [chiaStatus]);

  const handleSend = (overrideText?: string) => {
    const text = (overrideText ?? draft).trim();
    if (!text || sending) return;
    setSending(true);
    setError(null);
    if (!overrideText) setDraft("");
    void sendChiaChatMessage(text, activeProjectId)
      .then((res) => {
        if (res.status === "ok") {
          setMessages(res.messages);
          if (res.runtimeSummary) setRuntimeSummary(res.runtimeSummary);
          void refreshEverything();
        } else {
          setError(res.error ?? "送信に失敗しました");
        }
      })
      .catch(() => setError("会話の送信中にエラーが発生しました"))
      .finally(() => setSending(false));
  };

  const handleClear = () => {
    void clearChiaChatHistory().then((ok) => {
      if (ok) setMessages([]);
    });
  };

  return {
    tab,
    setTab,
    messages,
    runtimeSummary,
    history,
    ops,
    loading,
    sending,
    error,
    draft,
    setDraft,
    refreshEverything,
    handleSend,
    handleClear,
  };
}

function ChiaWorkspaceTabs(props: {
  tab: ChiaWorkspaceTab;
  historyCount: number;
  proposedCount: number;
  pendingCount: number;
  onSelectTab: (tab: ChiaWorkspaceTab) => void;
}) {
  const { tab, historyCount, proposedCount, pendingCount, onSelectTab } = props;
  const items: readonly { id: ChiaWorkspaceTab; label: string }[] = [
    { id: "chat", label: "会話" },
    { id: "history", label: `活動履歴 (${historyCount})` },
    { id: "proposals", label: `提案 (${proposedCount})` },
    { id: "approvals", label: `承認待ち (${pendingCount})` },
    { id: "permissions", label: "できること・許可" },
    { id: "karte", label: "カルテ" },
  ];
  return (
    <div className="chia-ws-tabs" role="tablist">
      {items.map((t) => (
        <button
          key={t.id}
          type="button"
          role="tab"
          aria-selected={tab === t.id}
          style={{ outline: "none" }}
          className={`chia-ws-tab ${tab === t.id ? "is-active" : ""}`}
          data-testid={`chia-ws-tab-${t.id}`}
          onClick={() => onSelectTab(t.id)}
        >
          {t.label}
        </button>
      ))}
    </div>
  );
}

function ChiaWorkspaceOnboarding(props: {
  enabledCount: number;
  tab: ChiaWorkspaceTab;
  onSelectPermissions: () => void;
}) {
  if (props.enabledCount > 0 || props.tab === "permissions") return null;
  return (
    <div className="chia-onboarding-card" data-testid="chia-ws-onboarding">
      <div className="chia-onboarding-title">Chia の常駐監視を始めましょう</div>
      <div className="chia-onboarding-body">
        有効なプロジェクトがまだありません。「できること・許可」から対象プロジェクトを有効化し、権限を選択してください。
      </div>
      <button
        type="button"
        style={{ outline: "none" }}
        className="chia-btn chia-btn--primary"
        onClick={props.onSelectPermissions}
      >
        有効化と許可を設定する
      </button>
    </div>
  );
}

function computeOpsCounts(ops: ChiaOperationsResponse | null, historyCount: number) {
  if (!ops) return { pendingCount: 0, proposedCount: 0, historyCount };
  return {
    pendingCount: ops.approvals.filter((a) => a.status === "pending").length,
    proposedCount: ops.proposals.filter((p) => p.status === "proposed").length,
    historyCount: historyCount + ops.records.length,
  };
}

function computeWorkspaceSummary(params: {
  runtimeSummary: ChiaRuntimeSummary | undefined;
  chiaStatus: ChiaStatusResponse | null;
  ops: ChiaOperationsResponse | null;
  residentStatus: ResidentStatusResponse | null;
  history: ChiaHistoryEntry[];
}) {
  const summary = params.runtimeSummary ?? params.chiaStatus?.runtimeSummary;
  const projects = params.residentStatus?.projects ?? [];
  const enabledCount = summary?.enabledProjectCount ?? projects.filter((p) => p.enabled).length;
  const counts = computeOpsCounts(params.ops, params.history.length);
  return { summary, projects, enabledCount, ...counts };
}

export const ChiaWorkspace = React.memo<ChiaWorkspaceProps>((props) => {
  const { chiaStatus, chiaActivity, residentStatus, activeProjectId, onRefreshResident } = props;
  const state = useChiaWorkspaceData({
    initialTab: props.initialTab,
    chiaStatus,
    chiaActivity,
    activeProjectId,
    onRefreshResident,
  });

  const { summary, pendingCount, proposedCount, projects, enabledCount, historyCount } =
    computeWorkspaceSummary({
      runtimeSummary: state.runtimeSummary,
      chiaStatus,
      ops: state.ops,
      residentStatus,
      history: state.history,
    });

  return (
    <div className="chia-workspace" data-testid="chia-workspace">
      <ChiaWorkspaceHeader
        chiaStatus={chiaStatus}
        chiaActivity={chiaActivity}
        onToggleResidentPause={props.onToggleResidentPause}
        onOpenAttentionQueue={props.onOpenAttentionQueue}
        onOpenChiaSettings={props.onOpenChiaSettings}
      />

      <ChiaWorkspaceMetrics
        summary={summary}
        enabledCount={enabledCount}
        totalProjects={projects.length}
      />

      <ChiaInactiveBanner
        summary={summary}
        chiaActivity={chiaActivity}
        onToggleResidentPause={props.onToggleResidentPause}
        onRetryChiaEvaluate={props.onRetryChiaEvaluate}
        onOpenProviderLogin={props.onOpenProviderLogin}
        onSelectPermissionsTab={() => state.setTab("permissions")}
      />

      <ChiaWorkspaceOnboarding
        enabledCount={enabledCount}
        tab={state.tab}
        onSelectPermissions={() => state.setTab("permissions")}
      />

      <ChiaWorkspaceTabs
        tab={state.tab}
        historyCount={historyCount}
        proposedCount={proposedCount}
        pendingCount={pendingCount}
        onSelectTab={state.setTab}
      />

      <div className="chia-ws-body">
        <ChiaWorkspaceBody
          tab={state.tab}
          messages={state.messages}
          chiaBots={props.chiaBots}
          loading={state.loading}
          sending={state.sending}
          error={state.error}
          draft={state.draft}
          setDraft={state.setDraft}
          onSend={state.handleSend}
          onClear={state.handleClear}
          history={state.history}
          ops={state.ops}
          projects={projects}
          refreshEverything={state.refreshEverything}
          onSelectPermissionsTab={() => state.setTab("permissions")}
          onOpenSession={props.onOpenSession}
          onUpdateProjectResident={props.onUpdateProjectResident}
          chiaKarte={props.chiaKarte}
          onToggleChiaKarteLearning={props.onToggleChiaKarteLearning}
          onCorrectChiaKarteEntry={props.onCorrectChiaKarteEntry}
          onDeleteChiaKarteEntry={props.onDeleteChiaKarteEntry}
        />
      </div>
    </div>
  );
});
