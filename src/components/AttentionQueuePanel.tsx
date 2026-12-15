import React, { useState } from "react";
import { isImeComposingEvent } from "../lib/ime";
import type { ChiaBotTask, ChiaBotsResponse, ChiaGrowthResponse, ChiaStatusResponse } from "../lib/chia";
import { AGENT_LABELS } from "../lib/modelCatalog";
import type { AttentionQueueItem } from "../lib/sessionSupervisor";
import type { DecisionOption } from "../types/kanban";
import {
  ChiaAvatar,
  botTaskStatusToMood,
  chiaLifecycleToMood,
  deriveBotAvatarConfig,
} from "./ChiaAvatar";
import { IconCheck, IconChevronRight, IconEpic, IconExternalIde } from "./Icons";

export interface AttentionQueuePanelProps {
  items: AttentionQueueItem[];
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  residentActive?: boolean | undefined;
  residentPaused?: boolean | undefined;
  chiaStatus?: ChiaStatusResponse | null | undefined;
  chiaBots?: ChiaBotsResponse | null | undefined;
  chiaGrowth?: ChiaGrowthResponse | null | undefined;
  canDelegateToChia?: boolean | undefined;
  onDelegateToChia?: ((objective: string) => Promise<boolean>) | undefined;
  onToggleAutoResume: () => void;
  onTogglePauseAutoResume: () => void;
  onToggleResidentPause?: (() => void) | undefined;
  onOpenSession: (item: AttentionQueueItem) => void;
  onSelectDecisionOption: (item: AttentionQueueItem, option: DecisionOption) => void;
}

function formatWaitingDuration(ms: number): string {
  const sec = Math.floor(ms / 1000);
  if (sec < 60) return `${sec}秒前`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}分待ち`;
  const hrs = Math.floor(min / 60);
  return `${hrs}時間待ち`;
}

function ChiaRequestRow(props: {
  onDelegateToChia: (objective: string) => Promise<boolean>;
}) {
  const { onDelegateToChia } = props;
  const [chiaObjective, setChiaObjective] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const submit = async () => {
    const trimmed = chiaObjective.trim();
    if (!trimmed || submitting) return;
    setSubmitting(true);
    try {
      const result = await onDelegateToChia(trimmed);
      if (result) {
        setChiaObjective("");
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="chia-request-row">
      <input
        type="text"
        data-testid="chia-request-input"
        className="chia-request-input"
        style={{ outline: "none" }}
        value={chiaObjective}
        disabled={submitting}
        placeholder="Chia に目的を伝える"
        onChange={(e) => setChiaObjective(e.target.value)}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Enter") {
            e.preventDefault();
            void submit();
          }
        }}
      />
      <button
        type="button"
        data-testid="chia-request-submit"
        className="attention-option-btn recommended"
        style={{ outline: "none" }}
        disabled={!chiaObjective.trim() || submitting}
        onClick={() => void submit()}
      >
        {submitting ? "送信中" : "依頼"}
      </button>
    </div>
  );
}

const BOT_STATUS_LABELS: Record<string, string> = {
  queued: "受付",
  running: "実行中",
  completed: "完了",
  failed: "失敗",
  awaiting_approval: "判断待ち",
};

function botStatusLabel(status: string): string {
  return BOT_STATUS_LABELS[status] ?? status;
}

function resolveBotRoleLabel(task: ChiaBotTask, chiaBots: ChiaBotsResponse): string {
  const bot = chiaBots.bots.find((b) => b.id === task.botId);
  return bot?.roleLabel || task.role;
}

function pickVisibleBotTasks(chiaBots: ChiaBotsResponse | null | undefined): ChiaBotTask[] {
  if (!chiaBots || chiaBots.tasks.length === 0) return [];
  return [...chiaBots.tasks]
    .sort((a, b) => b.updatedAtEpoch - a.updatedAtEpoch)
    .slice(0, 4);
}

function ChiaBotsStrip({ chiaBots }: { chiaBots: ChiaBotsResponse | null | undefined }) {
  const visibleTasks = pickVisibleBotTasks(chiaBots);
  if (!chiaBots || visibleTasks.length === 0) return null;

  return (
    <div className="chia-bots-strip" data-testid="chia-bots-strip">
      <span className="chia-bots-strip-label">派生Bot ({chiaBots.tasks.length}件):</span>
      <div className="chia-bot-task-list">
        {visibleTasks.map((t) => {
          const detail = t.errorMessage || t.resultSummary || t.objective;
          return (
            <div
              key={t.id}
              className={`chia-bot-pill chia-bot-pill--${t.status}`}
              data-testid={`chia-bot-task-${t.id}`}
            >
              <ChiaAvatar
                config={deriveBotAvatarConfig(t.role)}
                mood={botTaskStatusToMood(t.status)}
                size={18}
                testId={`chia-bot-avatar-${t.id}`}
              />
              <span className="chia-bot-role">{resolveBotRoleLabel(t, chiaBots)}</span>
              <span className="chia-bot-status" data-testid={`chia-bot-status-${t.id}`}>
                {botStatusLabel(t.status)}
              </span>
              <span className="chia-bot-session" data-testid={`chia-bot-session-${t.id}`}>
                {t.sessionId}
              </span>
              {detail && (
                <span className="chia-bot-detail" title={detail}>
                  {detail}
                </span>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

function deriveBannerMood(
  chiaStatus: ChiaStatusResponse | null | undefined,
  chiaBots: ChiaBotsResponse | null | undefined
) {
  const tasks = chiaBots?.tasks ?? [];
  if (tasks.some((t) => t.status === "awaiting_approval")) return "waiting_human" as const;
  if (tasks.some((t) => t.status === "running")) return "working" as const;
  if (tasks.some((t) => t.status === "queued")) return "thinking" as const;
  const baseMood = chiaLifecycleToMood(chiaStatus ? chiaStatus.decision.state : undefined);
  if (baseMood === "idle" && tasks.some((t) => t.status === "completed")) {
    return "success" as const;
  }
  return baseMood;
}

function readBannerViewModel(
  chiaStatus: ChiaStatusResponse | null | undefined,
  chiaBots: ChiaBotsResponse | null | undefined
) {
  const decision = chiaStatus ? chiaStatus.decision : undefined;
  const top = decision ? decision.topCandidate : undefined;
  const latestHistory = chiaStatus ? chiaStatus.history[0] : undefined;
  const topReason = top ? top.reason : latestHistory ? latestHistory.reason : "";
  return {
    appearance: chiaStatus ? chiaStatus.appearance : undefined,
    mood: deriveBannerMood(chiaStatus, chiaBots),
    summaryText: decision ? decision.summary : "待機中",
    topTarget: top ? `${top.projectName} / ${top.title}` : "",
    topReason,
    latestOutcome: latestHistory ? `${latestHistory.summary} (${latestHistory.outcome})` : "",
  };
}

function ChiaInsightsRow({ chiaGrowth }: { chiaGrowth: ChiaGrowthResponse | null | undefined }) {
  if (!chiaGrowth) return null;
  const activePolicy = chiaGrowth.policies.find((p) => p.active);
  const { qualityScorePct, completionSamples } = chiaGrowth.metrics;
  if (!activePolicy && completionSamples === 0) return null;

  return (
    <div className="chia-growth-text" data-testid="chia-growth-summary">
      <span>
        学習: 品質 {qualityScorePct}% (完了 {completionSamples}件)
      </span>
      {activePolicy && (
        <span>
          {" "}
          / 改善: {activePolicy.description}（{activePolicy.rationale}）
        </span>
      )}
    </div>
  );
}

function ChiaSummaryBanner(props: {
  chiaStatus: ChiaStatusResponse | null | undefined;
  chiaBots: ChiaBotsResponse | null | undefined;
  chiaGrowth: ChiaGrowthResponse | null | undefined;
  canDelegateToChia: boolean;
  onDelegateToChia: ((objective: string) => Promise<boolean>) | undefined;
}) {
  const { chiaStatus, chiaBots, chiaGrowth, canDelegateToChia, onDelegateToChia } = props;
  if (!chiaStatus && !canDelegateToChia) return null;

  const vm = readBannerViewModel(chiaStatus, chiaBots);

  return (
    <section className="chia-summary-card" data-testid="chia-summary-card">
      <div className="chia-summary-top">
        <ChiaAvatar
          config={vm.appearance}
          mood={vm.mood}
          size={36}
          testId="chia-banner-avatar"
        />
        <span className="chia-badge">Chia</span>
        <span className="chia-summary-text" data-testid="chia-decision-summary">
          {vm.summaryText}
        </span>
      </div>
      {vm.topTarget && (
        <div className="chia-rationale-text" data-testid="chia-top-target">
          対象セッション: {vm.topTarget}
        </div>
      )}
      {vm.topReason && (
        <div className="chia-rationale-text" data-testid="chia-top-rationale">
          判断理由: {vm.topReason}
        </div>
      )}
      {vm.latestOutcome && (
        <div className="chia-rationale-text" data-testid="chia-latest-outcome">
          直近結果: {vm.latestOutcome}
        </div>
      )}
      <ChiaInsightsRow chiaGrowth={chiaGrowth} />
      <ChiaBotsStrip chiaBots={chiaBots} />
      {canDelegateToChia && onDelegateToChia && (
        <ChiaRequestRow onDelegateToChia={onDelegateToChia} />
      )}
    </section>
  );
}

export const AttentionQueuePanel = React.memo<AttentionQueuePanelProps>((props) => {
  const {
    items,
    autoResumeEnabled,
    autoResumePaused,
    residentActive,
    residentPaused,
    chiaStatus,
    chiaBots,
    chiaGrowth,
    canDelegateToChia,
    onDelegateToChia,
    onToggleAutoResume,
    onTogglePauseAutoResume,
    onToggleResidentPause,
    onOpenSession,
    onSelectDecisionOption,
  } = props;

  return (
    <div className="attention-queue-panel">
      <header className="attention-queue-header">
        <div className="attention-queue-title-wrap">
          <h2 className="attention-queue-title">要対応キュー</h2>
          <span className="attention-queue-count">{items.length}</span>
        </div>
        <div className="attention-queue-controls">
          {residentActive && onToggleResidentPause && (
            <button
              type="button"
              data-testid="attention-resident-pause-btn"
              className={`board-sliders-btn ${residentPaused ? "is-paused" : "active"}`}
              style={{ outline: "none" }}
              onClick={onToggleResidentPause}
            >
              <span>{residentPaused ? "常駐Botを再開" : "常駐Botを停止"}</span>
            </button>
          )}
          <button
            type="button"
            className={`board-sliders-btn ${autoResumeEnabled ? "active" : ""}`}
            style={{ outline: "none" }}
            onClick={onToggleAutoResume}
          >
            <span>自動再開: {autoResumeEnabled ? "ON" : "OFF"}</span>
          </button>
          {autoResumeEnabled && (
            <button
              type="button"
              className={`board-sliders-btn ${autoResumePaused ? "is-paused" : ""}`}
              style={{ outline: "none" }}
              onClick={onTogglePauseAutoResume}
            >
              <span>{autoResumePaused ? "自動再開を再開" : "全自動再開を停止"}</span>
            </button>
          )}
        </div>
      </header>

      <ChiaSummaryBanner
        chiaStatus={chiaStatus}
        chiaBots={chiaBots}
        chiaGrowth={chiaGrowth}
        canDelegateToChia={Boolean(canDelegateToChia)}
        onDelegateToChia={onDelegateToChia}
      />

      {items.length === 0 ? (
        <div className="attention-queue-empty">
          <span className="attention-queue-empty-icon" aria-hidden="true">
            <IconCheck />
          </span>
          <h3>要対応のセッションはありません</h3>
        </div>
      ) : (
        <div className="attention-queue-list">
          {items.map((item) => (
            <article
              key={`${item.projectId ?? "active"}:${item.id}:${item.prNumber ?? "none"}:${item.stopReason}`}
              className="attention-queue-card"
            >
              <div className="attention-queue-card-top">
                <div className="attention-queue-meta">
                  {item.projectName && (
                    <span className="attention-queue-project">{item.projectName}</span>
                  )}
                  <span className="attention-queue-epic">
                    <IconEpic />
                    <span>{item.epicName ?? "単発セッション"}</span>
                  </span>
                  <span className="attention-queue-agent">{AGENT_LABELS[item.agent].name}</span>
                  <span className="attention-queue-wait">{formatWaitingDuration(item.waitingMs)}</span>
                </div>
                <span className="mc-status-badge badge-needs_decision">
                  <span className="badge-dot" />
                  {item.reasonLabel}
                </span>
              </div>

              <div className="attention-queue-card-body">
                <div className="attention-queue-session-title">{item.title}</div>
                {item.lastActionText && (
                  <p className="attention-queue-action-done">実施済み: {item.lastActionText}</p>
                )}
                {item.questionSummary && (
                  <p className="attention-queue-summary">次の判断: {item.questionSummary}</p>
                )}
              </div>

              <div className="attention-queue-card-actions">
                <div className="attention-queue-options">
                  {item.options.slice(0, 3).map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      className={`attention-option-btn ${opt.recommended ? "recommended" : ""}`}
                      style={{ outline: "none" }}
                      onClick={() => onSelectDecisionOption(item, opt)}
                    >
                      {opt.label}
                    </button>
                  ))}
                  {item.prUrl && (
                    <a
                      href={item.prUrl}
                      target="_blank"
                      rel="noreferrer"
                      className="attention-option-btn"
                      style={{ outline: "none" }}
                    >
                      <IconExternalIde />
                      <span>PR #{item.prNumber ?? ""}</span>
                    </a>
                  )}
                </div>
                <button
                  type="button"
                  className="attention-open-btn"
                  style={{ outline: "none" }}
                  onClick={() => onOpenSession(item)}
                >
                  <span>開く</span>
                  <IconChevronRight />
                </button>
              </div>
            </article>
          ))}
        </div>
      )}
    </div>
  );
});
