import React, { useState } from "react";
import { isImeComposingEvent } from "../lib/ime";
import type { ChiaBotsResponse, ChiaStatusResponse } from "../lib/chia";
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
  canDelegateToChia?: boolean | undefined;
  onDelegateToChia?: ((objective: string) => void) | undefined;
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
  onDelegateToChia: (objective: string) => void;
}) {
  const { onDelegateToChia } = props;
  const [chiaObjective, setChiaObjective] = useState("");
  const submit = () => {
    const trimmed = chiaObjective.trim();
    if (!trimmed) return;
    onDelegateToChia(trimmed);
    setChiaObjective("");
  };
  return (
    <div className="chia-request-row">
      <input
        type="text"
        data-testid="chia-request-input"
        className="chia-request-input"
        style={{ outline: "none" }}
        value={chiaObjective}
        placeholder="Chia に目的を伝える"
        onChange={(e) => setChiaObjective(e.target.value)}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Enter") {
            e.preventDefault();
            submit();
          }
        }}
      />
      <button
        type="button"
        data-testid="chia-request-submit"
        className="attention-option-btn recommended"
        style={{ outline: "none" }}
        disabled={!chiaObjective.trim()}
        onClick={submit}
      >
        依頼
      </button>
    </div>
  );
}

function ChiaBotsStrip({ chiaBots }: { chiaBots: ChiaBotsResponse | null | undefined }) {
  const activeBotTasks = chiaBots
    ? chiaBots.tasks.filter((t) => t.status === "running" || t.status === "queued")
    : [];
  if (activeBotTasks.length === 0) return null;
  return (
    <div className="chia-bots-strip" data-testid="chia-bots-strip">
      <span>委任中 ({activeBotTasks.length}件):</span>
      {activeBotTasks.slice(0, 3).map((t) => (
        <span key={t.id} className="chia-bot-pill">
          <ChiaAvatar
            config={deriveBotAvatarConfig(t.role)}
            mood={botTaskStatusToMood(t.status)}
            size={18}
            testId={`chia-bot-avatar-${t.id}`}
          />
          <span>
            {t.role}: {t.status}
          </span>
        </span>
      ))}
    </div>
  );
}

function readBannerViewModel(chiaStatus: ChiaStatusResponse | null | undefined) {
  const decision = chiaStatus?.decision;
  return {
    appearance: chiaStatus?.appearance,
    mood: chiaLifecycleToMood(decision?.state),
    summaryText: decision?.summary ?? "待機中",
    topReason: decision?.topCandidate?.reason ?? "",
  };
}

function ChiaSummaryBanner(props: {
  chiaStatus: ChiaStatusResponse | null | undefined;
  chiaBots: ChiaBotsResponse | null | undefined;
  canDelegateToChia: boolean;
  onDelegateToChia: ((objective: string) => void) | undefined;
}) {
  const { chiaStatus, chiaBots, canDelegateToChia, onDelegateToChia } = props;
  if (!chiaStatus && !canDelegateToChia) return null;

  const vm = readBannerViewModel(chiaStatus);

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
      {vm.topReason && (
        <div className="chia-rationale-text" data-testid="chia-top-rationale">
          判断理由: {vm.topReason}
        </div>
      )}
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
