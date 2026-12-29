import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import {
  countEpicPlacements,
  resolveEpicAggregateBadge,
  resolveEpicOverviewGroup,
  resolveManagedStatusForSession,
  resolvePlacementDotClass,
  resolveQuickOverviewGroup,
  resolveQuickSessionPlacement,
  resolveSubItemPlacement,
} from "../lib/sessionStatus";
import {
  doesSubItemMatchOverviewFilter,
  filterVisibleSubItems,
  type OverviewStatusFilter,
} from "../lib/overviewFilter";
import type {
  AgentKind,
  CenterMode,
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
} from "../types/kanban";
import { IconChevronDown, IconChevronRight, IconEpic, IconGripVertical } from "./Icons";

export type DraggedOverviewPayload =
  | { kind: "epic_tile"; epicId: string }
  | { kind: "quick_session"; quickId: string }
  | { kind: "epic_sub_item"; fromEpicId: string; itemId: string }
  | null;

export interface EpicsGroupedListProps {
  quickSessions: QuickStandaloneSession[];
  overviewFilteredEpics: EpicGroup[];
  overviewFilteredQuicks: QuickStandaloneSession[];
  overviewSearchQuery?: string | undefined;
  overviewAgentFilter?: "all" | AgentKind | undefined;
  overviewStatusFilter?: OverviewStatusFilter | undefined;
  overviewFilterSubOnly?: boolean | undefined;
  managedRunStates?: Record<string, string> | undefined;
  getEffectiveAgentForItem?: ((item: EpicSubItem) => AgentKind) | undefined;
  epicSubCollapsedMap: Record<string, boolean>;
  setEpicSubCollapsedMap: React.Dispatch<React.SetStateAction<Record<string, boolean>>>;
  draggedPayload: DraggedOverviewPayload;
  setDraggedPayload: React.Dispatch<React.SetStateAction<DraggedOverviewPayload>>;
  dragOverTarget: string | null;
  setDragOverTarget: React.Dispatch<React.SetStateAction<string | null>>;
  setSelectedQuickId: React.Dispatch<React.SetStateAction<string | null>>;
  setActiveEpicId: React.Dispatch<React.SetStateAction<string>>;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  handleBundleQuickSessionIntoEpic: (
    qs: QuickStandaloneSession,
    targetEpicId: string,
    opts?: { stayOnOverview?: boolean | undefined }
  ) => void;
  handleMoveSubItemBetweenEpics: (fromEpicId: string, itemId: string, toEpicId: string) => void;
}

export const EpicsGroupedList = React.memo<EpicsGroupedListProps>((props) => {
  const {
    quickSessions,
    overviewFilteredEpics,
    overviewFilteredQuicks,
    overviewSearchQuery = "",
    overviewAgentFilter = "all",
    overviewStatusFilter = "all",
    overviewFilterSubOnly = false,
    managedRunStates,
    getEffectiveAgentForItem,
    epicSubCollapsedMap,
    setEpicSubCollapsedMap,
    draggedPayload,
    setDraggedPayload,
    dragOverTarget,
    setDragOverTarget,
    setSelectedQuickId,
    setActiveEpicId,
    setSelectedSubItemId,
    setCenterMode,
    handleBundleQuickSessionIntoEpic,
    handleMoveSubItemBetweenEpics,
  } = props;

  return (
                <div className="grouped-list-dashboard">
                  {(
                    [
                      {
                        id: "attention",
                        title: "要対応",
                        rule: "返答・承認待ち・エラー停止・CI失敗など確認が必要",
                      },
                      {
                        id: "in_progress",
                        title: "実装中",
                        rule: "AIが自走中・指示待ち",
                      },
                      {
                        id: "in_review",
                        title: "PR・検証中",
                        rule: "実装完了（差分あり）・PR / CI / レビュー待ち",
                      },
                      {
                        id: "todo",
                        title: "未着手",
                        rule: "仕様策定・バックログ待機",
                      },
                      {
                        id: "done",
                        title: "完了",
                        rule: "全PR Merged・リリース待機",
                      },
                    ] as const
                  ).map((group) => {
                    const laneEpics = overviewFilteredEpics.filter(
                      (ep) => resolveEpicOverviewGroup(ep, managedRunStates) === group.id
                    );
                    const laneQuicks = overviewFilteredQuicks.filter(
                      (qs) => resolveQuickOverviewGroup(qs, managedRunStates) === group.id
                    );
                    const totalLaneCount = laneEpics.length + laneQuicks.length;

                    if (totalLaneCount === 0) {
                      return (
                        <section
                          key={group.id}
                          className={`phase-group-section group-${group.id} is-empty-compact`}
                        >
                          <header className="phase-group-header is-empty-compact">
                            <div className="phase-group-title-left">
                              <span className={`lane-stage-dot dot-${group.id}`} />
                              <h4>{group.title}</h4>
                              <span className="phase-group-count">0件</span>
                            </div>
                            <span className="phase-group-empty-inline">該当なし</span>
                          </header>
                        </section>
                      );
                    }

                    return (
                      <section
                        key={group.id}
                        className={`phase-group-section group-${group.id}`}
                      >
                        <header className="phase-group-header">
                          <div className="phase-group-title-left">
                            <span className={`lane-stage-dot dot-${group.id}`} />
                            <h4>{group.title}</h4>
                            <span className="phase-group-count">
                              {totalLaneCount}
                            </span>
                            <span className="phase-group-rule">
                              {group.rule}
                            </span>
                          </div>
                        </header>

                        <div className="phase-group-rows">
                            {/* eslint-disable-next-line complexity -- グループ行内の状態集計とドロップターゲット判定のため許容 */}
                            {laneEpics.map((ep) => {
                              const {
                                total: totalCount,
                                todo: todoCount,
                                inProgress: inProgressCount,
                                attention: attentionCount,
                                inReview: inReviewCount,
                                done: doneCount,
                              } = countEpicPlacements(ep, managedRunStates);
                              const { badgeClass, badgeText } = resolveEpicAggregateBadge(
                                ep,
                                managedRunStates
                              );
                              const visibleSubItems = filterVisibleSubItems({
                                epic: ep,
                                searchQuery: overviewSearchQuery,
                                agentFilter: overviewAgentFilter,
                                statusFilter: overviewStatusFilter,
                                filterSubOnly: overviewFilterSubOnly,
                                getEffectiveAgent: getEffectiveAgentForItem,
                                managedRunStates,
                              });

                              const isSubCollapsed = !!epicSubCollapsedMap[ep.id];
                              const isRowDropTarget =
                                dragOverTarget === `epic-row:${ep.id}` &&
                                draggedPayload &&
                                (draggedPayload.kind === "quick_session" ||
                                  (draggedPayload.kind === "epic_sub_item" &&
                                    draggedPayload.fromEpicId !== ep.id));

                              return (
                                <div
                                  key={ep.id}
                                  className={`grouped-epic-row ${
                                    isRowDropTarget ? "drop-target-active" : ""
                                  }`}
                                  role="button"
                                  tabIndex={0}
                                  onDragOver={(e) => {
                                    if (
                                      draggedPayload &&
                                      (draggedPayload.kind === "quick_session" ||
                                        (draggedPayload.kind ===
                                          "epic_sub_item" &&
                                          draggedPayload.fromEpicId !== ep.id))
                                    ) {
                                      e.preventDefault();
                                      setDragOverTarget(`epic-row:${ep.id}`);
                                    }
                                  }}
                                  onDragLeave={() => {
                                    if (dragOverTarget === `epic-row:${ep.id}`) {
                                      setDragOverTarget(null);
                                    }
                                  }}
                                  onDrop={(e) => {
                                    e.preventDefault();
                                    setDragOverTarget(null);
                                    if (!draggedPayload) return;
                                    if (
                                      draggedPayload.kind === "quick_session"
                                    ) {
                                      const qs = quickSessions.find(
                                        (q) => q.id === draggedPayload.quickId
                                      );
                                      if (qs) {
                                        handleBundleQuickSessionIntoEpic(
                                          qs,
                                          ep.id,
                                          { stayOnOverview: true }
                                        );
                                      }
                                    } else if (
                                      draggedPayload.kind === "epic_sub_item" &&
                                      draggedPayload.fromEpicId !== ep.id
                                    ) {
                                      handleMoveSubItemBetweenEpics(
                                        draggedPayload.fromEpicId,
                                        draggedPayload.itemId,
                                        ep.id
                                      );
                                    }
                                    setDraggedPayload(null);
                                  }}
                                  onClick={() => {
                                    setSelectedQuickId(null);
                                    setActiveEpicId(ep.id);
                                    setSelectedSubItemId(null);
                                    setCenterMode("table");
                                  }}
                                  onKeyDown={(e) => {
                                    if (isImeComposingEvent(e)) return;
                                    if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
                                      e.preventDefault();
                                      setSelectedQuickId(null);
                                      setActiveEpicId(ep.id);
                                      setSelectedSubItemId(null);
                                      setCenterMode("table");
                                    }
                                  }}
                                >
                                  <div className="grouped-epic-main">
                                    <div className="grouped-epic-info">
                                      <span className="grouped-epic-icon">
                                        <IconEpic />
                                      </span>
                                      <span className="grouped-epic-name">
                                        {ep.name}
                                      </span>
                                      {badgeText && (
                                        <span
                                          className={`mc-status-badge ${badgeClass}`}
                                        >
                                          <span className="badge-dot" />
                                          {badgeText}
                                        </span>
                                      )}
                                    </div>

                                    <div className="grouped-epic-metrics">
                                      <span className="mc-code">
                                        {group.id === "todo"
                                          ? `全${totalCount}セッション`
                                          : `${doneCount}/${totalCount} 完了`}
                                      </span>
                                      {totalCount > 0 && (
                                        <div className="epic-progress-track grouped-track">
                                          {doneCount > 0 && (
                                            <span
                                              className="epic-prog-seg seg-done"
                                              style={{ flex: doneCount }}
                                            />
                                          )}
                                          {inReviewCount > 0 && (
                                            <span
                                              className="epic-prog-seg seg-review"
                                              style={{ flex: inReviewCount }}
                                            />
                                          )}
                                          {attentionCount > 0 && (
                                            <span
                                              className="epic-prog-seg seg-attention"
                                              style={{ flex: attentionCount }}
                                            />
                                          )}
                                          {inProgressCount > 0 && (
                                            <span
                                              className="epic-prog-seg seg-progress"
                                              style={{ flex: inProgressCount }}
                                            />
                                          )}
                                          {todoCount > 0 && (
                                            <span
                                              className="epic-prog-seg seg-todo"
                                              style={{ flex: todoCount }}
                                            />
                                          )}
                                        </div>
                                      )}
                                      <button
                                        type="button"
                                        className="grouped-sub-toggle-btn"
                                        onClick={(e) => {
                                          e.stopPropagation();
                                          setEpicSubCollapsedMap((prev) => ({
                                            ...prev,
                                            [ep.id]: !prev[ep.id],
                                          }));
                                        }}
                                      >
                                        {isSubCollapsed ? (
                                          <>
                                            <IconChevronRight />
                                            <span>展開</span>
                                          </>
                                        ) : (
                                          <>
                                            <IconChevronDown />
                                            <span>
                                              内訳 ({visibleSubItems.length}
                                              {visibleSubItems.length !== ep.items.length
                                                ? `/${ep.items.length}`
                                                : ""}
                                              )
                                            </span>
                                          </>
                                        )}
                                      </button>
                                    </div>
                                  </div>

                                  {!isSubCollapsed && (
                                    <ul className="grouped-sub-bullet-grid">
                                      {visibleSubItems.map((sub) => {
                                        const isFilterActive =
                                          overviewSearchQuery.trim() !== "" ||
                                          overviewAgentFilter !== "all" ||
                                          overviewStatusFilter !== "all";
                                        const subPlacement = resolveSubItemPlacement(
                                          sub,
                                          resolveManagedStatusForSession(sub.id, managedRunStates)
                                        );
                                        const subBadge = subPlacement.badge;
                                        const subMatched =
                                          isFilterActive &&
                                          doesSubItemMatchOverviewFilter({
                                            sub,
                                            searchQuery: overviewSearchQuery,
                                            agentFilter: overviewAgentFilter,
                                            statusFilter: overviewStatusFilter,
                                            getEffectiveAgent: getEffectiveAgentForItem,
                                            managedRunStates,
                                          });
                                        return (
                                        <li
                                          key={sub.id}
                                          draggable
                                          onDragStart={(e) => {
                                            e.stopPropagation();
                                            setDraggedPayload({
                                              kind: "epic_sub_item",
                                              fromEpicId: ep.id,
                                              itemId: sub.id,
                                            });
                                          }}
                                          onDragEnd={(e) => {
                                            e.stopPropagation();
                                            setDraggedPayload(null);
                                            setDragOverTarget(null);
                                          }}
                                          className={`epic-sub-bullet-item${
                                            isFilterActive
                                              ? subMatched
                                                ? " is-filter-matched"
                                                : " is-filter-dimmed"
                                              : ""
                                          }`}
                                          role="button"
                                          tabIndex={0}
                                          aria-label={`${sub.title}（${subBadge.badgeText}）`}
                                          onClick={(e) => {
                                            e.stopPropagation();
                                            setSelectedQuickId(null);
                                            setActiveEpicId(ep.id);
                                            setSelectedSubItemId(sub.id);
                                            setCenterMode("focus_card");
                                          }}
                                          onKeyDown={(e) => {
                                            if (isImeComposingEvent(e)) return;
                                            if (e.key === "Enter" || e.key === " ") {
                                              e.preventDefault();
                                              e.stopPropagation();
                                              setSelectedQuickId(null);
                                              setActiveEpicId(ep.id);
                                              setSelectedSubItemId(sub.id);
                                              setCenterMode("focus_card");
                                            }
                                          }}
                                        >
                                          <span
                                            className={`mini-health-dot ${resolvePlacementDotClass(
                                              subPlacement
                                            )}`}
                                            aria-hidden="true"
                                          />
                                          <span className="sub-bullet-title">
                                            {sub.title}
                                          </span>
                                          <span className="sub-bullet-state-label">
                                            {subBadge.badgeText}
                                          </span>
                                        </li>
                                        );
                                      })}
                                    </ul>
                                  )}
                                </div>
                              );
                            })}

                            {/* Quick Sessions in Grouped List */}
                            {laneQuicks.map((qs) => (
                              <div
                                key={qs.id}
                                draggable
                                onDragStart={() =>
                                  setDraggedPayload({
                                    kind: "quick_session",
                                    quickId: qs.id,
                                  })
                                }
                                onDragEnd={() => {
                                  setDraggedPayload(null);
                                  setDragOverTarget(null);
                                }}
                                className={`grouped-quick-row is-draggable-card status-${qs.status}`}
                                role="button"
                                tabIndex={0}
                                onClick={() => {
                                  setSelectedQuickId(qs.id);
                                  setSelectedSubItemId(null);
                                  setCenterMode("focus_card");
                                }}
                                onKeyDown={(e) => {
                                  if (isImeComposingEvent(e)) return;
                                  if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
                                    e.preventDefault();
                                    setSelectedQuickId(qs.id);
                                    setSelectedSubItemId(null);
                                    setCenterMode("focus_card");
                                  }
                                }}
                              >
                                <span
                                  className="quick-drag-grip"
                                  aria-hidden="true"
                                >
                                  <IconGripVertical />
                                </span>
                                <span
                                  className={`mini-health-dot ${resolvePlacementDotClass(
                                    resolveQuickSessionPlacement(
                                      qs,
                                      resolveManagedStatusForSession(qs.id, managedRunStates)
                                    )
                                  )}`}
                                />
                                <span className="grouped-quick-tag">
                                  単発セッション
                                </span>
                                <span className="quick-bullet-title">
                                  {qs.title}
                                </span>
                                <span className="grouped-quick-branch">
                                  {qs.worktreeBranch}
                                </span>
                                {(() => {
                                  const qBadge = resolveQuickSessionPlacement(
                                    qs,
                                    resolveManagedStatusForSession(qs.id, managedRunStates)
                                  ).badge;
                                  if (!qBadge.isAttention && !qBadge.isRunning) return null;
                                  return (
                                    <span className={`mc-status-badge ${qBadge.badgeClass}`}>
                                      <span className="badge-dot" />
                                      {qBadge.badgeText}
                                    </span>
                                  );
                                })()}
                              </div>
                            ))}
                          </div>
                      </section>
                    );
                  })}
                </div>
  );
});
