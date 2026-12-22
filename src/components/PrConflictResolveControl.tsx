import React, { useEffect, useMemo, useState } from "react";
import type { SendPrConflictFixResult } from "../lib/prConflictFix";
import {
  buildPrSessionIndex,
  formatSessionRefLabel,
  type LinkedSessionRef,
  type LinkedSessionTarget,
} from "../lib/sessionLinkDisplay";
import type { EpicGroup, GitHubPrDetail, QuickStandaloneSession } from "../types/kanban";
import { GitHubActionErrorMessage } from "./GitHubActionMessage";
import { IconChevronDown } from "./Icons";

export interface UsePrConflictResolveParams {
  detail: GitHubPrDetail;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  disabled?: boolean | undefined;
  onSendPrConflictFix?:
    | ((target: LinkedSessionTarget, pr: GitHubPrDetail) => Promise<SendPrConflictFixResult>)
    | undefined;
}

export interface PrConflictResolveState {
  busy: boolean;
  pickerOpen: boolean;
  setPickerOpen: React.Dispatch<React.SetStateAction<boolean>>;
  linkedSessions: LinkedSessionRef[];
  noLinkNotice: boolean;
  error: { message: string; detail?: string | undefined } | null;
  success: {
    target: LinkedSessionTarget;
    sessionLabel: string;
    queuedWhileRunning: boolean;
  } | null;
  handlePrimaryClick: () => void;
  sendToTarget: (ref: LinkedSessionRef) => Promise<void>;
}

export function usePrConflictResolve({
  detail,
  epics,
  quickSessions,
  disabled,
  onSendPrConflictFix,
}: UsePrConflictResolveParams): PrConflictResolveState {
  const [busy, setBusy] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [error, setError] = useState<{ message: string; detail?: string | undefined } | null>(null);
  const [noLinkNotice, setNoLinkNotice] = useState(false);
  const [success, setSuccess] = useState<{
    target: LinkedSessionTarget;
    sessionLabel: string;
    queuedWhileRunning: boolean;
  } | null>(null);

  useEffect(() => {
    setBusy(false);
    setPickerOpen(false);
    setError(null);
    setNoLinkNotice(false);
    setSuccess(null);
  }, [detail.number]);

  const linkedSessions = useMemo(() => {
    const index = buildPrSessionIndex(epics, quickSessions);
    return index.get(detail.number) ?? [];
  }, [epics, quickSessions, detail.number]);

  const sendToTarget = async (ref: LinkedSessionRef) => {
    if (!onSendPrConflictFix || busy) return;
    setPickerOpen(false);
    setBusy(true);
    setError(null);
    setNoLinkNotice(false);
    setSuccess(null);
    try {
      const res = await onSendPrConflictFix(ref.target, detail);
      if (!res.ok) {
        setError({ message: res.error, detail: res.errorDetail });
        return;
      }
      setSuccess({
        target: res.target,
        sessionLabel: res.sessionLabel,
        queuedWhileRunning: res.queuedWhileRunning,
      });
    } finally {
      setBusy(false);
    }
  };

  const handlePrimaryClick = () => {
    if (busy || disabled) return;
    setError(null);
    setSuccess(null);
    if (linkedSessions.length === 0) {
      setNoLinkNotice(true);
      setPickerOpen(false);
      return;
    }
    if (linkedSessions.length === 1 && linkedSessions[0]) {
      void sendToTarget(linkedSessions[0]);
      return;
    }
    setNoLinkNotice(false);
    setPickerOpen((prev) => !prev);
  };

  return {
    busy,
    pickerOpen,
    setPickerOpen,
    linkedSessions,
    noLinkNotice,
    error,
    success,
    handlePrimaryClick,
    sendToTarget,
  };
}

export const PrConflictResolveButton: React.FC<{
  show: boolean;
  state: PrConflictResolveState;
  disabled?: boolean | undefined;
}> = ({ show, state, disabled }) =>
  show ? (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="gh-action-btn"
        data-testid="gh-pr-resolve-conflict-btn"
        style={{ outline: "none" }}
        disabled={state.busy || disabled}
        onClick={state.handlePrimaryClick}
      >
        <span>{state.busy ? "ベースを取得中..." : "コンフリクトを解消する"}</span>
        {state.linkedSessions.length > 1 && <IconChevronDown />}
      </button>

      {state.pickerOpen && state.linkedSessions.length > 1 && (
        <>
          <div className="popover-click-backdrop" onClick={() => state.setPickerOpen(false)} />
          <div
            className="codex-inline-popover drop-down align-left"
            data-testid="gh-pr-conflict-target-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="codex-popover-section-label">指示を送るセッションを選択</div>
            {state.linkedSessions.map((ref) => {
              const key =
                ref.target.kind === "epic_sub_item"
                  ? `epic:${ref.target.epicId}:${ref.target.itemId}`
                  : `quick:${ref.target.quickId}`;
              return (
                <button
                  key={key}
                  type="button"
                  className="codex-popover-option"
                  style={{ outline: "none" }}
                  disabled={state.busy}
                  onClick={() => void state.sendToTarget(ref)}
                >
                  <span>{formatSessionRefLabel(ref)}</span>
                </button>
              );
            })}
          </div>
        </>
      )}
    </div>
  ) : null;

export const PrConflictResolveNotices: React.FC<{
  show: boolean;
  state: PrConflictResolveState;
  onNavigateToEpicItem?: ((epicId: string, itemId: string) => void) | undefined;
  onNavigateToQuickSession?: ((quickId: string) => void) | undefined;
}> = ({ show, state, onNavigateToEpicItem, onNavigateToQuickSession }) => {
  if (!show) return null;
  const navigateToTarget = (target: LinkedSessionTarget) => {
    if (target.kind === "epic_sub_item") {
      onNavigateToEpicItem?.(target.epicId, target.itemId);
    } else {
      onNavigateToQuickSession?.(target.quickId);
    }
  };

  return (
    <>
      {state.noLinkNotice && (
        <div
          className="gh-branch-delete-notice warn gh-post-notice-bar"
          role="status"
          data-testid="gh-pr-conflict-no-link"
        >
          <span>
            対応するセッションが紐付いていません。上の「セッションに紐付け」から PR にセッションを紐付けてください。
          </span>
        </div>
      )}

      {state.success && (() => {
        const success = state.success;
        return (
          <div
            className="gh-branch-delete-notice info gh-post-notice-bar"
            role="status"
            data-testid="gh-pr-conflict-success"
          >
            <span>
              {success.queuedWhileRunning
                ? `${success.sessionLabel} にコンフリクト解消の指示をキューに追加しました`
                : `${success.sessionLabel} にコンフリクト解消を指示しました`}
            </span>
            {(onNavigateToEpicItem || onNavigateToQuickSession) && (
              <button
                type="button"
                className="gh-action-btn"
                data-testid="gh-pr-conflict-navigate-btn"
                style={{ outline: "none" }}
                onClick={() => navigateToTarget(success.target)}
              >
                セッションへ移動
              </button>
            )}
          </div>
        );
      })()}

      {state.error && (
        <div data-testid="gh-pr-conflict-error">
          <GitHubActionErrorMessage message={state.error.message} detail={state.error.detail} />
        </div>
      )}
    </>
  );
};
