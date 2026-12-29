import React, { useCallback, useRef } from "react";
import { completeChiaBotTask, controlChiaBot } from "../lib/chia";
import type { WorkEntityAction, WorkEntityRef, WorkEntitySection } from "../lib/workEntity";
import { resolveWorkEntityOpen, runWorkEntityAction, type WorkEntityActionEffects } from "../lib/workEntityActions";
import { chiaTabFromSection, type ChiaWorkspaceTab } from "../components/ChiaWorkspace";
import { useWorkEntityActionRunner, type WorkEntityActionHandler } from "../components/WorkEntityActionBar";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../types/kanban";

const MANUAL_ARCHIVE_REASON = "手動アーカイブ（いつでも復元可）";
const INTERRUPT_SUMMARY = "利用者が中断しました";

type TitleTarget = { kind: "sub_item" | "quick"; id: string; epicId?: string | undefined; surface: "sidebar" };

/** App が持つ既存のハンドラと状態。共通の操作はここに渡した処理だけを呼ぶ。 */
export interface WorkEntityDispatchDeps {
  activeProjectId: string | undefined;
  quickSessions: readonly QuickStandaloneSession[];
  epics: readonly EpicGroup[];
  openChiaWorkspace: (tab: ChiaWorkspaceTab) => void;
  /** 今のプロジェクトのセッションを中央に開く。 */
  openSession: (sessionId: string, epicId: string | undefined) => void;
  switchProject: (projectId: string) => Promise<void>;
  startEditingTitle: (target: TitleTarget, currentTitle: string) => void;
  togglePinQuickSession: (quickId: string) => void;
  compressQuickSession: (qs: QuickStandaloneSession, reason: string) => void;
  compressSubItem: (epicId: string, sub: EpicSubItem, reason: string) => void;
  stopSession: (sessionId: string, title: string, epicId?: string) => void;
  setResidentPaused: (paused: boolean) => void;
  retryEvaluate: () => void;
  cancelEvaluate: () => void;
  openSettings: () => void;
  openProviderLogin: () => void;
  refreshResident: () => Promise<void>;
}

type SessionLookup =
  | { kind: "quick"; session: QuickStandaloneSession }
  | { kind: "sub"; session: EpicSubItem; epicId: string };

function findSession(ref: WorkEntityRef, deps: WorkEntityDispatchDeps): SessionLookup | undefined {
  if (ref.kind === "quick_session") {
    const session = deps.quickSessions.find((qs) => qs.id === ref.sessionId);
    return session ? { kind: "quick", session } : undefined;
  }
  if (ref.kind === "epic_sub_item") {
    const session = deps.epics.find((ep) => ep.id === ref.epicId)?.items.find((it) => it.id === ref.sessionId);
    return session ? { kind: "sub", session, epicId: ref.epicId } : undefined;
  }
  return undefined;
}

function openEntity(ref: WorkEntityRef, section: WorkEntitySection | undefined, deps: WorkEntityDispatchDeps): void {
  const plan = resolveWorkEntityOpen(ref, section, {
    activeProjectId: deps.activeProjectId,
    findEpicIdOfSession: (sessionId) => deps.epics.find((ep) => ep.items.some((it) => it.id === sessionId))?.id,
  });
  if (plan.kind === "chia") {
    deps.openChiaWorkspace(chiaTabFromSection(plan.section));
    return;
  }
  const open = () => deps.openSession(plan.sessionId, plan.epicId);
  if (plan.switchProjectId) {
    void deps.switchProject(plan.switchProjectId).then(open);
  } else {
    open();
  }
}

function buildEffects(deps: WorkEntityDispatchDeps): WorkEntityActionEffects {
  const afterBotChange = () => void deps.refreshResident();
  return {
    open: (ref, section) => openEntity(ref, section, deps),
    // 名前の変更は一覧の行にだけ出すので、行の中で入力欄を開く。
    rename: (ref) => {
      const found = findSession(ref, deps);
      if (found?.kind === "quick") {
        deps.startEditingTitle({ kind: "quick", id: found.session.id, surface: "sidebar" }, found.session.title);
      } else if (found?.kind === "sub") {
        deps.startEditingTitle(
          { kind: "sub_item", id: found.session.id, epicId: found.epicId, surface: "sidebar" },
          found.session.title
        );
      }
    },
    togglePin: (ref) => {
      if (ref.kind === "quick_session") deps.togglePinQuickSession(ref.sessionId);
    },
    archive: (ref) => {
      const found = findSession(ref, deps);
      if (found?.kind === "quick") deps.compressQuickSession(found.session, MANUAL_ARCHIVE_REASON);
      else if (found?.kind === "sub") deps.compressSubItem(found.epicId, found.session, MANUAL_ARCHIVE_REASON);
    },
    stopSession: (ref) => {
      const found = findSession(ref, deps);
      if (found) deps.stopSession(found.session.id, found.session.title, found.kind === "sub" ? found.epicId : undefined);
    },
    setResidentPaused: deps.setResidentPaused,
    retryEvaluate: deps.retryEvaluate,
    cancelEvaluate: deps.cancelEvaluate,
    openSettings: deps.openSettings,
    openProviderLogin: deps.openProviderLogin,
    controlBot: (botId, action) => void controlChiaBot(botId, action).then(afterBotChange),
    interruptBotTask: (taskId, attemptId) =>
      void completeChiaBotTask({ taskId, attemptId, success: false, summary: INTERRUPT_SUMMARY }).then(afterBotChange),
  };
}

/**
 * Chia とセッションの操作と遷移の実行口。一覧・ヘッダー・ポップオーバー・要対応キュー・Chia の画面は
 * ここが返す `onAction` と `openEntity` だけを呼ぶ。返す関数の参照は変わらない。
 */
export function useWorkEntityDispatch(deps: WorkEntityDispatchDeps): {
  onAction: WorkEntityActionHandler;
  openEntity: (ref: WorkEntityRef, section?: WorkEntitySection) => void;
  dialog: React.ReactNode;
} {
  const depsRef = useRef(deps);
  depsRef.current = deps;
  const execute = useCallback((ref: WorkEntityRef, action: WorkEntityAction) => {
    runWorkEntityAction(ref, action.request, buildEffects(depsRef.current));
  }, []);
  const { onAction, dialog } = useWorkEntityActionRunner(execute);
  const open = useCallback((ref: WorkEntityRef, section?: WorkEntitySection) => {
    openEntity(ref, section, depsRef.current);
  }, []);
  return { onAction, openEntity: open, dialog };
}
