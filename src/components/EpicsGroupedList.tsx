import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import type { CenterMode, EpicGroup, QuickStandaloneSession } from "../types/kanban";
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

function resolveGroupedEpicBadge(
  ep: EpicGroup,
  groupId: string
): { badgeClass: string; badgeText: string } {
  if (groupId === "todo") return { badgeClass: "", badgeText: "" };
  const conflictOrCiCount = ep.items.filter(
    (i) => i.health === "draft_conflict" || i.health === "draft_ci_failed"
  ).length;
  const decisionCount = ep.items.filter(
    (i) => i.stage !== "todo" && i.health === "needs_decision"
  ).length;
  if (conflictOrCiCount > 0) {
    return { badgeClass: "badge-draft_conflict", badgeText: `要対応 ${conflictOrCiCount + decisionCount}件` };
  }
  if (decisionCount > 0) {
    return { badgeClass: "badge-needs_decision", badgeText: `判断待ち ${decisionCount}件` };
  }
  const runningCount = ep.items.filter((i) => i.health === "running_in_worktree").length;
  if (runningCount > 0) {
    return { badgeClass: "badge-running_in_worktree", badgeText: `自走中 ${runningCount}件` };
  }
  if (groupId === "in_review") {
    return { badgeClass: "badge-ready_for_review", badgeText: "レビュー可" };
  }
  return { badgeClass: "badge-merged_unreleased", badgeText: "リリース可" };
}

export const EpicsGroupedList = React.memo<EpicsGroupedListProps>((props) => {
  const {
    quickSessions,
    overviewFilteredEpics,
    overviewFilteredQuicks,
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
                        id: "in_progress",
                        title: "実装中",
                        rule: "Worktree稼働中・AI自走中",
                      },
                      {
                        id: "in_review",
                        title: "PR・検証中",
                        rule: "Draft PR / CI / コンフリクト解消",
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
                      (ep) => (ep.stage ?? "in_progress") === group.id
                    );
                    const laneQuicks = overviewFilteredQuicks.filter((qs) => {
                      const qStage =
                        qs.stage ??
                        (qs.status === "done"
                          ? "done"
                          : qs.status === "idle"
                          ? "todo"
                          : "in_progress");
                      return qStage === group.id;
                    });
                    const totalLaneCount = laneEpics.length + laneQuicks.length;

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

                        {totalLaneCount === 0 ? (
                          <div className="phase-group-empty">
                            該当するEpic・単発セッションはありません
                          </div>
                        ) : (
                          <div className="phase-group-rows">
                            {/* eslint-disable-next-line complexity -- グループ行内の状態集計とドロップターゲット判定のため許容 */}
                            {laneEpics.map((ep) => {
                              const totalCount = ep.items.length;
                              const todoCount = ep.items.filter(
                                (i) => i.stage === "todo"
                              ).length;
                              const inProgressCount = ep.items.filter(
                                (i) =>
                                  (i.stage ?? "in_progress") === "in_progress"
                              ).length;
                              const inReviewCount = ep.items.filter(
                                (i) => i.stage === "in_review"
                              ).length;
                              const doneCount = ep.items.filter(
                                (i) =>
                                  i.stage === "done" ||
                                  i.health === "merged_unreleased"
                              ).length;
                              const { badgeClass, badgeText } = resolveGroupedEpicBadge(
                                ep,
                                group.id
                              );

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
                                            <span>内訳 ({ep.items.length})</span>
                                          </>
                                        )}
                                      </button>
                                    </div>
                                  </div>

                                  {!isSubCollapsed && (
                                    <ul className="grouped-sub-bullet-grid">
                                      {ep.items.map((sub) => (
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
                                          className="epic-sub-bullet-item"
                                          role="button"
                                          tabIndex={0}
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
                                            className={`mini-health-dot ${
                                              sub.stage === "todo"
                                                ? "todo"
                                                : sub.health
                                            }`}
                                          />
                                          <span className="sub-bullet-title">
                                            {sub.title}
                                          </span>
                                        </li>
                                      ))}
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
                                  className={`mini-status-dot ${qs.status}`}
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
                                {qs.status === "needs_decision" && (
                                  <span className="mc-status-badge badge-needs_decision">
                                    <span className="badge-dot" />
                                    判断待ち
                                  </span>
                                )}
                                {qs.status === "running" && (
                                  <span className="mc-status-badge badge-running_in_worktree">
                                    <span className="badge-dot" />
                                    自走中
                                  </span>
                                )}
                              </div>
                            ))}
                          </div>
                        )}
                      </section>
                    );
                  })}
                </div>
  );
});
