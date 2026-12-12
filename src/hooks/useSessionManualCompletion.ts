import type { Dispatch, SetStateAction } from "react";
import {
  canCompleteManuallyWithManagedStatus,
  completeQuickManually,
  completeSubItemManually,
  hasOpenLinkedPr,
  isManuallyCompleted,
  releaseQuickManualCompletion,
  releaseSubItemManualCompletion,
} from "../lib/sessionCompletion";
import { computeEpicStageFromItems } from "../lib/sessionStatus";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../types/kanban";

export interface SessionCompletionControls {
  canComplete: boolean;
  /** 開いている PR があるとき。手動では完了にせず、マージを待つ。 */
  waitsForPrMerge: boolean;
  isManuallyCompleted: boolean;
  onComplete: () => void;
  onUndo: () => void;
}

export interface UseSessionManualCompletionParams {
  activeEpicId: string | undefined;
  activeQuickSession: QuickStandaloneSession | null;
  focusedSubItem: EpicSubItem | null;
  /** Orchestrator・Goal の実行状態。実行中のセッションを手動完了の対象から外すのに使う。 */
  managedRunStates: Record<string, string>;
  setEpics: Dispatch<SetStateAction<EpicGroup[]>>;
  setQuickSessions: Dispatch<SetStateAction<QuickStandaloneSession[]>>;
  setToastMessage: (msg: string | null) => void;
  showToastWithAction: (msg: string, action: { label: string; onClick: () => void }) => void;
}

type CompletionTarget =
  | { kind: "quick"; id: string }
  | { kind: "epic_sub_item"; epicId: string; id: string };

function mapSubItem(
  epics: EpicGroup[],
  target: { epicId: string; id: string },
  transform: (item: EpicSubItem) => EpicSubItem
): EpicGroup[] {
  return epics.map((epic) => {
    if (epic.id !== target.epicId) return epic;
    const items = epic.items.map((item) => (item.id === target.id ? transform(item) : item));
    return { ...epic, items, stage: computeEpicStageFromItems(items) };
  });
}

/** セッションメニューの「完了にする / 完了を取り消す」。PR のないセッションを手動で完了にする。 */
export function useSessionManualCompletion(
  params: UseSessionManualCompletionParams
): SessionCompletionControls | null {
  const { activeEpicId, activeQuickSession, focusedSubItem } = params;
  const current = activeQuickSession ?? focusedSubItem;
  const target: CompletionTarget | null = activeQuickSession
    ? { kind: "quick", id: activeQuickSession.id }
    : focusedSubItem && activeEpicId
    ? { kind: "epic_sub_item", epicId: activeEpicId, id: focusedSubItem.id }
    : null;
  if (!current || !target) return null;

  const apply = (
    quick: (qs: QuickStandaloneSession) => QuickStandaloneSession,
    item: (it: EpicSubItem) => EpicSubItem
  ) => {
    if (target.kind === "quick") {
      params.setQuickSessions((prev) => prev.map((qs) => (qs.id === target.id ? quick(qs) : qs)));
    } else {
      params.setEpics((prev) => mapSubItem(prev, target, item));
    }
  };

  const undo = () => {
    apply(releaseQuickManualCompletion, releaseSubItemManualCompletion);
    params.setToastMessage("完了を取り消しました");
  };

  const complete = () => {
    const now = Date.now();
    apply(
      (qs) => (canCompleteManuallyWithManagedStatus(qs, params.managedRunStates) ? completeQuickManually(qs, now) : qs),
      (it) => (canCompleteManuallyWithManagedStatus(it, params.managedRunStates) ? completeSubItemManually(it, now) : it)
    );
    params.showToastWithAction("完了にしました", { label: "元に戻す", onClick: undo });
  };

  return {
    canComplete: canCompleteManuallyWithManagedStatus(current, params.managedRunStates),
    waitsForPrMerge: hasOpenLinkedPr(current),
    isManuallyCompleted: isManuallyCompleted(current),
    onComplete: complete,
    onUndo: undo,
  };
}
