import React from "react";
import { AGENT_LABELS } from "../lib/modelCatalog";
import type { AttentionQueueItem } from "../lib/sessionSupervisor";
import type { DecisionOption } from "../types/kanban";
import { IconCheck, IconChevronRight, IconEpic } from "./Icons";

export interface AttentionQueuePanelProps {
  items: AttentionQueueItem[];
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  onToggleAutoResume: () => void;
  onTogglePauseAutoResume: () => void;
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

export const AttentionQueuePanel = React.memo<AttentionQueuePanelProps>((props) => {
  const {
    items,
    autoResumeEnabled,
    autoResumePaused,
    onToggleAutoResume,
    onTogglePauseAutoResume,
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
            <article key={item.id} className="attention-queue-card">
              <div className="attention-queue-card-top">
                <div className="attention-queue-meta">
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
                {item.questionSummary && (
                  <p className="attention-queue-summary">{item.questionSummary}</p>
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
