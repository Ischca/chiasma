import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import {
  countEpicAttentionItems,
  resolveEpicOverviewGroup,
  resolvePlacementDotClass,
  resolveQuickSessionPlacement,
  resolveSubItemPlacement,
} from "../lib/sessionStatus";
import type {
  CenterMode,
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
} from "../types/kanban";
import {
  IconClose,
  IconCodeSession,
  IconEdit,
  IconEpic,
  IconKey,
  IconPin,
  IconSubTree,
} from "./Icons";
import type { EditingTitleTargetType } from "./CenterHeader";
import { listSessionLinkBadges } from "../lib/sessionLinkDisplay";
import type { SessionLinkFields } from "../lib/sessionLinks";
import { SessionLinkBadges, type SessionLinkOpenHandlers } from "./SessionLinkBadges";
import type { DraggedOverviewPayload } from "./EpicsGroupedList";

export interface SidebarSubSessionTreeProps extends SessionLinkOpenHandlers {
  epic: EpicGroup;
  selectedQuickId: string | null;
  selectedSubItemId: string | null;
  editingTitleTarget: EditingTitleTargetType;
  editingTitleDraft: string;
  setEditingTitleDraft: React.Dispatch<React.SetStateAction<string>>;
  setEditingTitleTarget: React.Dispatch<React.SetStateAction<EditingTitleTargetType>>;
  startEditingTitle: (
    target: NonNullable<EditingTitleTargetType>,
    currentTitle: string,
    e?: React.MouseEvent
  ) => void;
  commitEditingTitle: () => void;
  setSelectedQuickId: React.Dispatch<React.SetStateAction<string | null>>;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  handleCompressSubItem: (
    epicId: string,
    item: EpicSubItem,
    reason: string,
    e?: React.MouseEvent
  ) => void;
}

/** 紐付けバッジは、行の右端にある操作ボタンの枠に重ねる。ホバーで操作ボタンに入れ替わり、行の幅も高さも増やさない。 */
function actionsClass(session: SessionLinkFields): string {
  return `session-item-actions ${listSessionLinkBadges(session).length > 0 ? "has-link-badges" : ""}`;
}

const SidebarSubSessionTree = React.memo<SidebarSubSessionTreeProps>((props) => (
  <div className="sub-session-tree">
    {props.epic.items.map((sub) => {
      const isSubSelected = !props.selectedQuickId && props.selectedSubItemId === sub.id;
      const isEditingSub =
        props.editingTitleTarget?.surface === "sidebar" &&
        props.editingTitleTarget.kind === "sub_item" &&
        props.editingTitleTarget.id === sub.id;
      const subPlacement = resolveSubItemPlacement(sub);
      return (
        <div
          key={sub.id}
          className={`session-item-btn sub-session-item ${isSubSelected ? "selected" : ""}`}
        >
          {isEditingSub ? (
            <input
              type="text"
              className="inline-title-edit-input"
              value={props.editingTitleDraft}
              autoFocus
              onClick={(e) => e.stopPropagation()}
              onChange={(e) => props.setEditingTitleDraft(e.target.value)}
              onBlur={props.commitEditingTitle}
              onKeyDown={(e) => {
                if (isImeComposingEvent(e)) return;
                if (e.key === "Enter") props.commitEditingTitle();
                if (e.key === "Escape") props.setEditingTitleTarget(null);
              }}
            />
          ) : (
            <button
              type="button"
              className="session-item-trigger"
              onClick={() => {
                props.setSelectedQuickId(null);
                props.setSelectedSubItemId(sub.id);
                props.setCenterMode("focus_card");
              }}
              onDoubleClick={(e) =>
                props.startEditingTitle(
                  { kind: "sub_item", id: sub.id, epicId: props.epic.id, surface: "sidebar" },
                  sub.title,
                  e
                )
              }
            >
              <span className="session-text">{sub.title}</span>
            </button>
          )}
          {!isEditingSub && (
            <div className={actionsClass(sub)}>
              <SessionLinkBadges
                session={sub}
                max={1}
                compact
                className="in-actions-slot"
                onOpenIssue={props.onOpenIssue}
                onOpenPr={props.onOpenPr}
              />
              <button
                type="button"
                className="row-hover-delete-btn"
                title="このセッションをアーカイブ"
                aria-label={`${sub.title} をアーカイブ`}
                onClick={(e) =>
                  props.handleCompressSubItem(
                    props.epic.id,
                    sub,
                    "手動アーカイブ（いつでも復元可）",
                    e
                  )
                }
              >
                <IconClose />
              </button>
            </div>
          )}
          <span
            className={`mini-health-dot ${resolvePlacementDotClass(subPlacement)}`}
            title={subPlacement.badge.stopReason === "auth_required" ? subPlacement.badge.badgeText : undefined}
          />
        </div>
      );
    })}
  </div>
));

export interface SidebarEpicRowProps extends Omit<SidebarSubSessionTreeProps, "epic"> {
  ep: EpicGroup;
  activeEpicId: string;
  centerMode: CenterMode;
  quickSessions: QuickStandaloneSession[];
  draggedPayload: DraggedOverviewPayload;
  setDraggedPayload: React.Dispatch<React.SetStateAction<DraggedOverviewPayload>>;
  dragOverTarget: string | null;
  setDragOverTarget: React.Dispatch<React.SetStateAction<string | null>>;
  setActiveEpicId: React.Dispatch<React.SetStateAction<string>>;
  handleArchiveEpic: (ep: EpicGroup, reason: string, e?: React.MouseEvent) => void;
  handleBundleQuickSessionIntoEpic: (
    qs: QuickStandaloneSession,
    targetEpicId: string,
    opts?: { stayOnOverview?: boolean | undefined }
  ) => void;
  handleMoveSubItemBetweenEpics: (fromEpicId: string, itemId: string, toEpicId: string) => void;
}

function handleEpicRowDrop(e: React.DragEvent, props: SidebarEpicRowProps) {
  e.preventDefault();
  props.setDragOverTarget(null);
  if (!props.draggedPayload) return;
  if (props.draggedPayload.kind === "quick_session") {
    const quickId = props.draggedPayload.quickId;
    const qs = props.quickSessions.find((q) => q.id === quickId);
    if (qs) {
      props.handleBundleQuickSessionIntoEpic(qs, props.ep.id, {
        stayOnOverview: props.centerMode === "all_epics",
      });
    }
  } else if (
    props.draggedPayload.kind === "epic_sub_item" &&
    props.draggedPayload.fromEpicId !== props.ep.id
  ) {
    props.handleMoveSubItemBetweenEpics(
      props.draggedPayload.fromEpicId,
      props.draggedPayload.itemId,
      props.ep.id
    );
  }
  props.setDraggedPayload(null);
}

interface SidebarEpicRowBodyProps {
  props: SidebarEpicRowProps;
  isSelected: boolean;
  isEditing: boolean;
  canDrop: boolean | null;
  conflictCount: number;
  isRunningEpic: boolean;
}

const SidebarEpicRowBody = React.memo<SidebarEpicRowBodyProps>(
  ({ props, isSelected, isEditing, canDrop, conflictCount, isRunningEpic }) => {
    const { ep } = props;
    return (
      <div
        className={`session-item-btn conductor-item ${isSelected ? "selected" : ""} ${
          props.dragOverTarget === `sidebar-epic:${ep.id}` && canDrop ? "drop-target-active" : ""
        }`}
        onDragOver={(e) => {
          if (canDrop) {
            e.preventDefault();
            props.setDragOverTarget(`sidebar-epic:${ep.id}`);
          }
        }}
        onDragLeave={() => {
          if (props.dragOverTarget === `sidebar-epic:${ep.id}`) props.setDragOverTarget(null);
        }}
        onDrop={(e) => handleEpicRowDrop(e, props)}
        title="Epic（複数セッションの束）— ダブルクリックまたは鉛筆アイコンでタイトル編集"
      >
        {isEditing ? (
          <>
            <span className="epic-kind-icon" title="Epic"><IconEpic /></span>
            <input
              type="text"
              className="inline-title-edit-input"
              value={props.editingTitleDraft}
              autoFocus
              onClick={(e) => e.stopPropagation()}
              onChange={(e) => props.setEditingTitleDraft(e.target.value)}
              onBlur={props.commitEditingTitle}
              onKeyDown={(e) => {
                if (isImeComposingEvent(e)) return;
                if (e.key === "Enter") props.commitEditingTitle();
                if (e.key === "Escape") props.setEditingTitleTarget(null);
              }}
            />
          </>
        ) : (
          <button
            type="button"
            className="session-item-trigger"
            onClick={() => {
              props.setSelectedQuickId(null);
              props.setActiveEpicId(ep.id);
              props.setSelectedSubItemId(null);
              props.setCenterMode("table");
            }}
            onDoubleClick={(e) =>
              props.startEditingTitle({ kind: "epic", id: ep.id, surface: "sidebar" }, ep.name, e)
            }
          >
            <span className="epic-kind-icon" title="Epic"><IconEpic /></span>
            <span className="session-text">
              {ep.name}
              <span className="epic-subcount-inline" title={`内部セッション ${ep.items.length}件`}>
                <IconSubTree />
                <span>{ep.items.length}</span>
              </span>
            </span>
          </button>
        )}
        {!isEditing && (
          <div className="session-item-actions">
            <button
              type="button"
              className="row-hover-edit-btn"
              title="タイトルを編集"
              aria-label={`${ep.name} のタイトルを編集`}
              onClick={(e) =>
                props.startEditingTitle({ kind: "epic", id: ep.id, surface: "sidebar" }, ep.name, e)
              }
            >
              <IconEdit />
            </button>
            <button
              type="button"
              className="row-hover-delete-btn"
              title="このEpicをアーカイブ"
              aria-label={`${ep.name} をアーカイブ`}
              onClick={(e) => props.handleArchiveEpic(ep, "手動アーカイブ（いつでも復元可）", e)}
            >
              <IconClose />
            </button>
          </div>
        )}
        {conflictCount > 0 ? (
          <span className="attention-dot" title="要判断・コンフリクト">{conflictCount}</span>
        ) : isRunningEpic ? (
          <span className="mini-status-dot running" title="自走中" />
        ) : null}
      </div>
    );
  }
);

function canDropToEpic(draggedPayload: DraggedOverviewPayload, epicId: string): boolean {
  if (!draggedPayload) return false;
  if (draggedPayload.kind === "quick_session") return true;
  return draggedPayload.kind === "epic_sub_item" && draggedPayload.fromEpicId !== epicId;
}

function isEpicRunningInOverview(ep: EpicGroup, conflictCount: number): boolean {
  if (conflictCount > 0) return false;
  if (resolveEpicOverviewGroup(ep) !== "in_progress") return false;
  return ep.items.some((i) => resolveSubItemPlacement(i).badge.isRunning);
}

export const SidebarEpicRow = React.memo<SidebarEpicRowProps>((props) => {
  const { ep } = props;
  const isSelected =
    !props.selectedQuickId &&
    props.centerMode === "table" &&
    props.activeEpicId === ep.id &&
    props.selectedSubItemId === null;
  const conflictCount = countEpicAttentionItems(ep);
  const isRunningEpic = isEpicRunningInOverview(ep, conflictCount);
  const canDrop = canDropToEpic(props.draggedPayload, ep.id);
  const isEditing =
    props.editingTitleTarget?.surface === "sidebar" &&
    props.editingTitleTarget.kind === "epic" &&
    props.editingTitleTarget.id === ep.id;

  return (
    <div key={ep.id} className="epic-sidebar-block">
      <SidebarEpicRowBody
        props={props}
        isSelected={isSelected}
        isEditing={isEditing}
        canDrop={canDrop}
        conflictCount={conflictCount}
        isRunningEpic={isRunningEpic}
      />
      {!props.selectedQuickId &&
        props.centerMode !== "all_epics" &&
        props.centerMode !== "project_hub" &&
        props.activeEpicId === ep.id && (
          <SidebarSubSessionTree
            epic={ep}
            selectedQuickId={props.selectedQuickId}
            selectedSubItemId={props.selectedSubItemId}
            editingTitleTarget={props.editingTitleTarget}
            editingTitleDraft={props.editingTitleDraft}
            setEditingTitleDraft={props.setEditingTitleDraft}
            setEditingTitleTarget={props.setEditingTitleTarget}
            startEditingTitle={props.startEditingTitle}
            commitEditingTitle={props.commitEditingTitle}
            onOpenIssue={props.onOpenIssue}
            onOpenPr={props.onOpenPr}
            setSelectedQuickId={props.setSelectedQuickId}
            setSelectedSubItemId={props.setSelectedSubItemId}
            setCenterMode={props.setCenterMode}
            handleCompressSubItem={props.handleCompressSubItem}
          />
        )}
    </div>
  );
});

export interface SidebarQuickRowProps extends SessionLinkOpenHandlers {
  qs: QuickStandaloneSession;
  selectedQuickId: string | null;
  editingTitleTarget: EditingTitleTargetType;
  editingTitleDraft: string;
  setEditingTitleDraft: React.Dispatch<React.SetStateAction<string>>;
  setEditingTitleTarget: React.Dispatch<React.SetStateAction<EditingTitleTargetType>>;
  startEditingTitle: (
    target: NonNullable<EditingTitleTargetType>,
    currentTitle: string,
    e?: React.MouseEvent
  ) => void;
  commitEditingTitle: () => void;
  setDraggedPayload: React.Dispatch<React.SetStateAction<DraggedOverviewPayload>>;
  setDragOverTarget: React.Dispatch<React.SetStateAction<string | null>>;
  setSelectedQuickId: React.Dispatch<React.SetStateAction<string | null>>;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  handleTogglePinQuickSession: (quickId: string, e?: React.MouseEvent) => void;
  handleCompressQuickSession: (
    qs: QuickStandaloneSession,
    reason: string,
    e?: React.MouseEvent
  ) => void;
}

export const SidebarQuickRow = React.memo<SidebarQuickRowProps>((props) => {
  const { qs } = props;
  const isEditing =
    props.editingTitleTarget?.surface === "sidebar" &&
    props.editingTitleTarget.kind === "quick" &&
    props.editingTitleTarget.id === qs.id;

  return (
    <div
      key={qs.id}
      draggable={!isEditing}
      onDragStart={() => props.setDraggedPayload({ kind: "quick_session", quickId: qs.id })}
      onDragEnd={() => {
        props.setDraggedPayload(null);
        props.setDragOverTarget(null);
      }}
      className={`session-item-btn ${props.selectedQuickId === qs.id ? "selected" : ""}`}
      title="単発セッション — ドラッグして任意のEpicへ合流 / ダブルクリックで名前変更"
    >
      {isEditing ? (
        <>
          <span className="quick-kind-icon" title="単発セッション"><IconCodeSession /></span>
          <input
            type="text"
            className="inline-title-edit-input"
            value={props.editingTitleDraft}
            autoFocus
            onClick={(e) => e.stopPropagation()}
            onChange={(e) => props.setEditingTitleDraft(e.target.value)}
            onBlur={props.commitEditingTitle}
            onKeyDown={(e) => {
              if (isImeComposingEvent(e)) return;
              if (e.key === "Enter") props.commitEditingTitle();
              if (e.key === "Escape") props.setEditingTitleTarget(null);
            }}
          />
        </>
      ) : (
        <button
          type="button"
          className="session-item-trigger"
          onClick={() => {
            props.setSelectedQuickId(qs.id);
            props.setSelectedSubItemId(null);
            props.setCenterMode("focus_card");
          }}
          onDoubleClick={(e) =>
            props.startEditingTitle({ kind: "quick", id: qs.id, surface: "sidebar" }, qs.title, e)
          }
        >
          <span className="quick-kind-icon" title="単発セッション"><IconCodeSession /></span>
          <span className="session-text">{qs.title}</span>
        </button>
      )}
      {!isEditing && (
        <div className={actionsClass(qs)}>
          <SessionLinkBadges
            session={qs}
            max={1}
            compact
            className="in-actions-slot"
            onOpenIssue={props.onOpenIssue}
            onOpenPr={props.onOpenPr}
          />
          <button
            type="button"
            className={`row-hover-pin-btn ${qs.pinned ? "pinned" : ""}`}
            title={qs.pinned ? "ピン留めを解除" : "ピン留め"}
            aria-label={qs.pinned ? `${qs.title} のピン留めを解除` : `${qs.title} をピン留め`}
            onClick={(e) => props.handleTogglePinQuickSession(qs.id, e)}
          >
            <IconPin />
          </button>
          <button
            type="button"
            className="row-hover-edit-btn"
            title="タイトルを編集"
            aria-label={`${qs.title} のタイトルを編集`}
            onClick={(e) =>
              props.startEditingTitle({ kind: "quick", id: qs.id, surface: "sidebar" }, qs.title, e)
            }
          >
            <IconEdit />
          </button>
          <button
            type="button"
            className="row-hover-delete-btn"
            title="このセッションをアーカイブ"
            aria-label={`${qs.title} をアーカイブ`}
            onClick={(e) =>
              props.handleCompressQuickSession(qs, "手動アーカイブ（いつでも復元可）", e)
            }
          >
            <IconClose />
          </button>
        </div>
      )}
      {(() => {
        const qPlacement = resolveQuickSessionPlacement(qs);
        if (qPlacement.badge.stopReason === "auth_required") {
          return (
            <span className="attention-dot auth" title={qPlacement.badge.badgeText} aria-label={qPlacement.badge.badgeText}>
              <IconKey />
            </span>
          );
        }
        if (qPlacement.lane === "attention" || qPlacement.badge.isAttention) {
          return <span className="attention-dot" title={qPlacement.badge.badgeText}>!</span>;
        }
        if (qPlacement.badge.isRunning) {
          return <span className="mini-status-dot running" title={qPlacement.badge.badgeText} />;
        }
        return null;
      })()}
    </div>
  );
});
