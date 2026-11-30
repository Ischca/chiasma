import React, { useState } from "react";
import type {
  EpicBoardEntry,
  EpicBoardSlot,
  EpicGroup,
  EpicSharedBoard,
} from "../types/kanban";
import { IconClose, IconPageNote } from "./Icons";

export interface EpicSharedBoardPopoverProps {
  epic: EpicGroup;
  board: EpicSharedBoard;
  open: boolean;
  onToggleOpen: () => void;
  onClose: () => void;
  onUpsertEntry: (
    epicId: string,
    entry: {
      slot: EpicBoardSlot;
      key: string;
      summary: string;
      updatedBy: string;
    }
  ) => void;
  onRemoveEntry: (epicId: string, slot: EpicBoardSlot, key: string) => void;
  onGraduateEntry: (
    epicId: string,
    entry: EpicBoardEntry,
    target: "guardrails" | "memory"
  ) => void | Promise<void>;
  onGraduateToProject?: ((
    epicId: string,
    entry: EpicBoardEntry
  ) => void | Promise<void>) | undefined;
}

const SLOT_OPTIONS: ReadonlyArray<{ id: EpicBoardSlot; label: string }> = [
  { id: "contract", label: "Contract" },
  { id: "decision", label: "Decision" },
  { id: "intent", label: "Intent" },
];

export const EpicSharedBoardPopover: React.FC<EpicSharedBoardPopoverProps> = ({
  epic,
  board,
  open,
  onToggleOpen,
  onClose,
  onUpsertEntry,
  onRemoveEntry,
  onGraduateEntry,
  onGraduateToProject,
}) => {
  const [draftSlot, setDraftSlot] = useState<EpicBoardSlot>("contract");
  const [draftKey, setDraftKey] = useState("");
  const [draftSummary, setDraftSummary] = useState("");

  const contractEntries = board.entries.filter((e) => e.slot === "contract");
  const decisionEntries = board.entries.filter((e) => e.slot === "decision");
  const pendingSyncCount = epic.items.filter(
    (i) =>
      i.stage !== "todo" &&
      i.stage !== "done" &&
      (i.syncedBoardRev ?? 0) < board.rev
  ).length;

  const submitDraft = () => {
    const trimmedSummary = draftSummary.trim();
    if (!trimmedSummary) return;
    onUpsertEntry(epic.id, {
      slot: draftSlot,
      key: draftKey.trim() || `rule-${board.rev + 1}`,
      summary: trimmedSummary,
      updatedBy: "Manual Upsert",
    });
    setDraftKey("");
    setDraftSummary("");
  };

  return (
    <div className="board-popover-anchor">
      <button
        type="button"
        className={`board-sliders-btn ${open ? "active" : ""}`}
        onClick={onToggleOpen}
        aria-expanded={open}
        title="Epic共有ホワイトボード（Intent / Contracts / Decisions）— 実行中セッションを中断せず次ステップ境界で差分同期"
      >
        <IconPageNote />
        <span>共有ボード v{board.rev}</span>
        {pendingSyncCount > 0 && (
          <span
            className="epic-board-pending-sync-badge"
            title={`${pendingSyncCount}件のサブセッションが次ステップ境界でv${board.rev}を自動同期予定`}
          >
            · 同期予約{pendingSyncCount}
          </span>
        )}
      </button>

      {open && (
        <>
          <div className="popover-click-backdrop" onClick={onClose} />
          <div
            className="codex-filter-popover epic-shared-board-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="epic-board-header">
              <span className="codex-popover-section-label epic-board-title">
                Epic 共有ホワイトボード (rev#{board.rev})
              </span>
              <span className="epic-board-sync-status">
                {pendingSyncCount > 0
                  ? `次境界で${pendingSyncCount}件へ差分注入`
                  : "全稼働セッション同期済"}
              </span>
            </div>

            <div className="epic-board-slot-card">
              <div className="epic-board-slot-label">
                Intent (全体目的・完了条件)
              </div>
              <div className="epic-board-intent-text">{board.intent}</div>
            </div>

            <div className="epic-board-slot-section">
              <div className="epic-board-slot-label">
                Contracts (サブセッション間I/F・境界契約 — Key上書き)
              </div>
              {contractEntries.length === 0 ? (
                <div className="epic-board-empty-hint">未登録</div>
              ) : (
                contractEntries.map((entry) => (
                  <div
                    key={`${entry.slot}-${entry.key}`}
                    className="epic-board-entry-row"
                  >
                    <div className="epic-board-entry-content">
                      <code className="epic-board-entry-key contract">
                        [{entry.key}]
                      </code>
                      <span className="epic-board-entry-summary">
                        {entry.summary}
                      </span>
                      <span className="epic-board-entry-rev">v{entry.rev}</span>
                    </div>
                    <div className="epic-board-entry-actions">
                      <button
                        type="button"
                        className="epic-board-graduate-btn"
                        onClick={() =>
                          void onGraduateEntry(epic.id, entry, "guardrails")
                        }
                        title="この契約をリポジトリの Guardrails ハーネスへ昇格"
                      >
                        Repoハーネスへ昇格
                      </button>
                      {onGraduateToProject && (
                        <button
                          type="button"
                          className="epic-board-graduate-btn"
                          onClick={() => void onGraduateToProject(epic.id, entry)}
                          title="この契約を Project Knowledge へ昇格"
                        >
                          Projectへ昇格
                        </button>
                      )}
                      <button
                        type="button"
                        className="board-search-clear epic-board-remove-btn"
                        onClick={() =>
                          onRemoveEntry(epic.id, entry.slot, entry.key)
                        }
                        aria-label={`${entry.key} を削除`}
                        title="この契約エントリを削除"
                      >
                        <IconClose />
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>

            <div className="epic-board-slot-section">
              <div className="epic-board-slot-label">
                Decisions (確定した設計判断 — Key上書き)
              </div>
              {decisionEntries.length === 0 ? (
                <div className="epic-board-empty-hint">
                  サブセッションの判断ボタン選択時に自動記録されます
                </div>
              ) : (
                decisionEntries.map((entry) => (
                  <div
                    key={`${entry.slot}-${entry.key}`}
                    className="epic-board-entry-row"
                  >
                    <div className="epic-board-entry-content">
                      <code className="epic-board-entry-key decision">
                        [{entry.key}]
                      </code>
                      <span className="epic-board-entry-summary">
                        {entry.summary}
                      </span>
                      <span className="epic-board-entry-rev">v{entry.rev}</span>
                    </div>
                    <div className="epic-board-entry-actions">
                      <button
                        type="button"
                        className="epic-board-graduate-btn"
                        onClick={() =>
                          void onGraduateEntry(epic.id, entry, "guardrails")
                        }
                        title="この設計判断をリポジトリの Guardrails ハーネスへ昇格"
                      >
                        Repoハーネスへ昇格
                      </button>
                      {onGraduateToProject && (
                        <button
                          type="button"
                          className="epic-board-graduate-btn"
                          onClick={() => void onGraduateToProject(epic.id, entry)}
                          title="この設計判断を Project Knowledge へ昇格"
                        >
                          Projectへ昇格
                        </button>
                      )}
                      <button
                        type="button"
                        className="board-search-clear epic-board-remove-btn"
                        onClick={() =>
                          onRemoveEntry(epic.id, entry.slot, entry.key)
                        }
                        aria-label={`${entry.key} を削除`}
                        title="この判断エントリを削除"
                      >
                        <IconClose />
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>

            <div className="epic-board-form">
              <div className="epic-board-form-row">
                {SLOT_OPTIONS.map((sl) => (
                  <button
                    key={sl.id}
                    type="button"
                    className={`filter-pill-btn epic-board-slot-pill ${
                      draftSlot === sl.id ? "active" : ""
                    }`}
                    onClick={() => {
                      setDraftSlot(sl.id);
                      if (sl.id === "intent") {
                        setDraftSummary(board.intent);
                      }
                    }}
                  >
                    {sl.label}
                  </button>
                ))}
                {draftSlot !== "intent" && (
                  <input
                    type="text"
                    className="repo-custom-path-input epic-board-key-input"
                    placeholder="Key (例: auth-api)"
                    value={draftKey}
                    onChange={(e) => setDraftKey(e.target.value)}
                  />
                )}
              </div>
              <div className="epic-board-form-row">
                <input
                  type="text"
                  className="repo-custom-path-input epic-board-summary-input"
                  placeholder={
                    draftSlot === "intent"
                      ? "完了条件を入力"
                      : "共有ルールを入力"
                  }
                  value={draftSummary}
                  onChange={(e) => setDraftSummary(e.target.value)}
                  onKeyDown={(e) => {
                    if (
                      e.key === "Enter" &&
                      !e.nativeEvent.isComposing &&
                      draftSummary.trim()
                    ) {
                      e.preventDefault();
                      submitDraft();
                    }
                  }}
                />
                <button
                  type="button"
                  className="board-add-action-btn epic-board-upsert-btn"
                  onClick={submitDraft}
                >
                  Upsert
                </button>
              </div>
            </div>
          </div>
        </>
      )}
    </div>
  );
};
