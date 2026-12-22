import React, { useState } from "react";
import {
  approveChiaOperation,
  dismissChiaProposal,
  rejectChiaOperation,
  startChiaProposal,
  type ChiaApprovalItem,
  type ChiaHistoryEntry,
  type ChiaOperationRecord,
  type ChiaTaskProposal,
} from "../lib/chia";
import { isImeComposingEvent } from "../lib/ime";

const CHIA_STATUS_LABELS: Record<string, string> = {
  executed: "実行済み",
  failed: "失敗",
  rejected: "却下",
  invalidated: "無効化",
  pending: "承認待ち",
  skipped: "見送り",
  patrol: "巡回",
  paused: "一時停止",
  resumed: "再開",
  proposed: "提案中",
  started: "着手済み",
  dismissed: "見送り",
  running: "実行中",
  queued: "待機中",
  completed: "完了",
  done: "完了",
  cancelled: "中断",
};

export function formatChiaOutcomeLabel(raw: string): string {
  return CHIA_STATUS_LABELS[raw] ?? raw;
}

export function formatEpochShort(epoch?: number): string {
  if (!epoch || epoch <= 0) return "未記録";
  const d = new Date(epoch * 1000);
  const now = new Date();
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  if (sameDay) return `${hh}:${mm}:${ss}`;
  const mon = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${mon}/${day} ${hh}:${mm}`;
}

export const ChiaProposalsPanel = React.memo<{
  proposals: readonly ChiaTaskProposal[];
  onRefresh: () => Promise<void>;
  onOpenPermissionsTab: () => void;
  onOpenSession?: ((projectId: string, sessionId: string) => void) | undefined;
}>((props) => {
  const { proposals, onRefresh, onOpenPermissionsTab, onOpenSession } = props;
  const [busyId, setBusyId] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{ text: string; needsPermLink: boolean } | null>(null);

  const handleStart = async (id: string) => {
    setBusyId(id);
    setFeedback(null);
    try {
      const res = await startChiaProposal(id);
      if (res.ok) {
        setFeedback({ text: "提案タスクに着手しました", needsPermLink: false });
      } else {
        const msg = res.error ?? "提案タスクの着手に失敗しました";
        const needsPermLink = msg.includes("不許可") || msg.includes("無効") || msg.includes("一時停止");
        setFeedback({ text: msg, needsPermLink });
      }
      await onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const handleDismiss = async (id: string) => {
    setBusyId(id);
    setFeedback(null);
    try {
      const res = await dismissChiaProposal(id);
      setFeedback({
        text: res.ok ? "提案を見送りました" : (res.error ?? "見送りに失敗しました"),
        needsPermLink: false,
      });
      await onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="chia-proposals-panel" data-testid="chia-proposals-panel">
      {feedback && (
        <div className="chia-inline-info" data-testid="chia-proposal-feedback">
          <span>{feedback.text}</span>
          {feedback.needsPermLink && (
            <button
              type="button"
              style={{ outline: "none" }}
              className="chia-btn chia-btn--subtle"
              data-testid="chia-proposal-open-permissions"
              onClick={onOpenPermissionsTab}
            >
              許可設定を確認
            </button>
          )}
        </div>
      )}
      {proposals.length === 0 ? (
        <div className="chia-empty-state" data-testid="chia-proposals-empty">
          新規タスクの提案はまだありません。
        </div>
      ) : (
        <div className="chia-card-stack">
          {proposals.map((p) => (
            <div key={p.id} className="chia-approval-card" data-testid={`chia-proposal-${p.id}`}>
              <div className="chia-approval-head">
                <span className={`chia-badge chia-badge--${p.status}`} data-testid={`chia-proposal-status-${p.id}`}>
                  {formatChiaOutcomeLabel(p.status)}
                </span>
                <span className="chia-approval-project">{p.projectName}</span>
                <span className="chia-approval-time">{formatEpochShort(p.createdAtEpoch)}</span>
              </div>
              <div className="chia-approval-title">{p.title}</div>
              <div className="chia-approval-evidence">根拠: {p.evidence}</div>
              <div className="chia-approval-controls">
                {p.status === "proposed" && (
                  <>
                    <button
                      type="button"
                      style={{ outline: "none" }}
                      className="chia-btn chia-btn--primary"
                      data-testid={`chia-proposal-start-${p.id}`}
                      disabled={busyId === p.id}
                      onClick={() => void handleStart(p.id)}
                    >
                      {busyId === p.id ? "処理中" : "着手する"}
                    </button>
                    <button
                      type="button"
                      style={{ outline: "none" }}
                      className="chia-btn chia-btn--subtle"
                      data-testid={`chia-proposal-dismiss-${p.id}`}
                      disabled={busyId === p.id}
                      onClick={() => void handleDismiss(p.id)}
                    >
                      見送る
                    </button>
                  </>
                )}
                {p.status === "started" && p.sessionId && onOpenSession && (
                  <button
                    type="button"
                    style={{ outline: "none" }}
                    className="chia-btn chia-btn--primary"
                    data-testid={`chia-proposal-open-session-${p.id}`}
                    onClick={() => onOpenSession(p.projectId, p.sessionId ?? "")}
                  >
                    セッションを開く
                  </button>
                )}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
});

export const ChiaApprovalsPanel = React.memo<{
  approvals: readonly ChiaApprovalItem[];
  onRefresh: () => Promise<void>;
}>((props) => {
  const { approvals, onRefresh } = props;
  const [busyId, setBusyId] = useState<string | null>(null);
  const [rejectReason, setRejectReason] = useState<Record<string, string>>({});
  const [feedback, setFeedback] = useState<string | null>(null);

  const pending = approvals.filter((a) => a.status === "pending");
  const resolved = approvals.filter((a) => a.status !== "pending").slice(0, 10);

  const handleApprove = async (id: string) => {
    setBusyId(id);
    setFeedback(null);
    try {
      const res = await approveChiaOperation(id);
      setFeedback(res.ok ? "承認した操作を実行しました" : (res.error ?? "実行に失敗しました"));
      await onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const handleReject = async (id: string) => {
    setBusyId(id);
    setFeedback(null);
    try {
      const res = await rejectChiaOperation(id, rejectReason[id] ?? "");
      setFeedback(res.ok ? "操作を却下しました" : (res.error ?? "却下に失敗しました"));
      await onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="chia-approvals-panel" data-testid="chia-approvals-panel">
      {feedback && <div className="chia-inline-info">{feedback}</div>}
      {pending.length === 0 ? (
        <div className="chia-empty-state">承認待ちの操作はありません。</div>
      ) : (
        <div className="chia-card-stack">
          {pending.map((item) => (
            <div key={item.id} className="chia-approval-card" data-testid={`chia-approval-${item.id}`}>
              <div className="chia-approval-head">
                <span className="chia-badge chia-badge--warn">{item.operationLabel || item.operation}</span>
                <span className="chia-approval-project">{item.projectName}</span>
                <span className="chia-approval-time">{formatEpochShort(item.createdAtEpoch)}</span>
              </div>
              <div className="chia-approval-title">{item.title}</div>
              <div className="chia-approval-summary">{item.summary}</div>
              <div className="chia-approval-evidence">根拠: {item.evidence}</div>
              {item.deployCommand && (
                <div className="chia-approval-cmd">実行コマンド: <code>{item.deployCommand}</code></div>
              )}
              <div className="chia-approval-controls">
                <input
                  type="text"
                  className="chia-input"
                  placeholder="却下理由（任意）"
                  value={rejectReason[item.id] ?? ""}
                  onChange={(e) => setRejectReason((prev) => ({ ...prev, [item.id]: e.target.value }))}
                  onKeyDown={(e) => {
                    if (isImeComposingEvent(e)) return;
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleReject(item.id);
                    }
                  }}
                />
                <button
                  type="button"
                  style={{ outline: "none" }}
                  className="chia-btn chia-btn--primary"
                  data-testid={`chia-approve-btn-${item.id}`}
                  disabled={busyId === item.id}
                  onClick={() => void handleApprove(item.id)}
                >
                  {busyId === item.id ? "処理中" : "承認して実行"}
                </button>
                <button
                  type="button"
                  style={{ outline: "none" }}
                  className="chia-btn chia-btn--subtle"
                  data-testid={`chia-reject-btn-${item.id}`}
                  disabled={busyId === item.id}
                  onClick={() => void handleReject(item.id)}
                >
                  却下
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
      {resolved.length > 0 && (
        <div className="chia-resolved-section">
          <div className="chia-perm-section-label">最近の承認・却下結果</div>
          {resolved.map((item) => (
            <div key={item.id} className="chia-history-row">
              <span className={`chia-badge chia-badge--${item.status}`}>{formatChiaOutcomeLabel(item.status)}</span>
              <span className="chia-history-summary">{item.projectName} · {item.title}</span>
              <span className="chia-history-reason">{item.resolutionReason ?? ""}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
});

export const ChiaHistoryPanel = React.memo<{
  history: readonly ChiaHistoryEntry[];
  records: readonly ChiaOperationRecord[];
}>((props) => {
  const { history, records } = props;
  if (history.length === 0 && records.length === 0) {
    return <div className="chia-empty-state" data-testid="chia-history-empty">活動履歴はまだありません。</div>;
  }
  return (
    <div className="chia-history-panel" data-testid="chia-history-panel">
      {records.length > 0 && (
        <div className="chia-history-group">
          <div className="chia-perm-section-label">操作実行・却下の記録</div>
          {records.map((rec) => (
            <div key={rec.id} className="chia-history-row">
              <span className="chia-history-time">{formatEpochShort(rec.timestampEpoch)}</span>
              <span className={`chia-badge chia-badge--${rec.outcome}`}>{formatChiaOutcomeLabel(rec.outcome)}</span>
              <div className="chia-history-body">
                <div className="chia-history-summary">
                  {rec.projectName} · {rec.operationLabel || rec.operation} ({rec.targetId})
                </div>
                <div className="chia-history-reason">{rec.reason}</div>
              </div>
            </div>
          ))}
        </div>
      )}
      <div className="chia-history-group">
        <div className="chia-perm-section-label">巡回・判断・見送りの履歴</div>
        {history.map((h) => (
          <div key={h.id} className="chia-history-row">
            <span className="chia-history-time">
              {formatEpochShort(h.lastTimestampEpoch ?? h.timestampEpoch)}
            </span>
            <span className="chia-badge">{formatChiaOutcomeLabel(h.eventType)}</span>
            <div className="chia-history-body">
              <div className="chia-history-summary">
                {h.projectName ? `${h.projectName} · ` : ""}{h.summary}
                {h.count && h.count > 1 ? ` (×${h.count})` : ""}
              </div>
              {h.reason && <div className="chia-history-reason">理由: {h.reason}</div>}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
});
