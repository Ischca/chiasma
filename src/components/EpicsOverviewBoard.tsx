import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import { summarizeEpicGitHubLinks } from "../lib/githubPullRequests";
import {
  countEpicPlacements,
  resolveEpicAggregateBadge,
  resolveEpicStage,
  resolvePlacementDotClass,
  resolveQuickSessionPlacement,
  resolveSubItemPlacement,
} from "../lib/sessionStatus";
import type { AgentKind, CenterMode, EpicGroup, QuickStandaloneSession, WorkStage } from "../types/kanban";
import { AGENT_LABELS } from "../lib/modelCatalog";
import {
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconClose,
  IconEdit,
  IconEpic,
  IconGripVertical,
  IconPlus,
  IconSearch,
  IconSliders,
} from "./Icons";
import { type DraggedOverviewPayload, EpicsGroupedList } from "./EpicsGroupedList";
import type { EditingTitleTargetType } from "./CenterHeader";

export interface EpicsOverviewBoardProps {
  overviewSearchQuery: string;
  setOverviewSearchQuery: React.Dispatch<React.SetStateAction<string>>;
  overviewStatusFilter: "all" | "attention" | "running" | "in_review" | "todo" | "hide_done";
  setOverviewStatusFilter: React.Dispatch<
    React.SetStateAction<"all" | "attention" | "running" | "in_review" | "todo" | "hide_done">
  >;
  overviewAgentFilter: "all" | AgentKind;
  setOverviewAgentFilter: React.Dispatch<React.SetStateAction<"all" | AgentKind>>;
  overviewAgentMenuOpen: boolean;
  setOverviewAgentMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  overviewMenuOpen: boolean;
  setOverviewMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  overviewLayout: "tiles" | "grouped_list";
  overviewSortBy: "manual" | "name" | "attention_first" | "updated" | "created";
  setOverviewSortBy: React.Dispatch<
    React.SetStateAction<"manual" | "name" | "attention_first" | "updated" | "created">
  >;
  overviewFilterSubOnly: boolean;
  setOverviewFilterSubOnly: React.Dispatch<React.SetStateAction<boolean>>;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  overviewFilteredEpics: EpicGroup[];
  overviewFilteredQuicks: QuickStandaloneSession[];
  epicSubCollapsedMap: Record<string, boolean>;
  setEpicSubCollapsedMap: React.Dispatch<React.SetStateAction<Record<string, boolean>>>;
  draggedPayload: DraggedOverviewPayload;
  setDraggedPayload: React.Dispatch<React.SetStateAction<DraggedOverviewPayload>>;
  dragOverTarget: string | null;
  setDragOverTarget: React.Dispatch<React.SetStateAction<string | null>>;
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
  setActiveEpicId: React.Dispatch<React.SetStateAction<string>>;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  handleCreateNewEpic: () => void;
  handleCreateNewQuickSession: () => void;
  handleArchiveEpic: (ep: EpicGroup, reason: string, e?: React.MouseEvent) => void;
  handleCompressQuickSession: (
    qs: QuickStandaloneSession,
    reason: string,
    e?: React.MouseEvent
  ) => void;
  handleReorderEpicTiles: (fromId: string, toId: string) => void;
  handleBundleQuickSessionIntoEpic: (
    qs: QuickStandaloneSession,
    targetEpicId: string,
    opts?: { stayOnOverview?: boolean | undefined }
  ) => void;
  handleMoveSubItemBetweenEpics: (fromEpicId: string, itemId: string, toEpicId: string) => void;
}

// eslint-disable-next-line complexity -- 大規模既存Epic概要ボードコンポーネントのため段階的に分割予定
export const EpicsOverviewBoard = React.memo<EpicsOverviewBoardProps>((props) => {
  const {
    overviewSearchQuery,
    setOverviewSearchQuery,
    overviewStatusFilter,
    setOverviewStatusFilter,
    overviewAgentFilter,
    setOverviewAgentFilter,
    overviewAgentMenuOpen,
    setOverviewAgentMenuOpen,
    overviewMenuOpen,
    setOverviewMenuOpen,
    overviewLayout,
    overviewSortBy,
    setOverviewSortBy,
    overviewFilterSubOnly,
    setOverviewFilterSubOnly,
    epics,
    quickSessions,
    overviewFilteredEpics,
    overviewFilteredQuicks,
    epicSubCollapsedMap,
    setEpicSubCollapsedMap,
    draggedPayload,
    setDraggedPayload,
    dragOverTarget,
    setDragOverTarget,
    editingTitleTarget,
    editingTitleDraft,
    setEditingTitleDraft,
    setEditingTitleTarget,
    startEditingTitle,
    commitEditingTitle,
    setSelectedQuickId,
    setActiveEpicId,
    setSelectedSubItemId,
    setCenterMode,
    handleCreateNewEpic,
    handleCreateNewQuickSession,
    handleArchiveEpic,
    handleCompressQuickSession,
    handleReorderEpicTiles,
    handleBundleQuickSessionIntoEpic,
    handleMoveSubItemBetweenEpics,
  } = props;

  return (
            <div className="all-epics-overview-wrapper">
              {/* Overview Board Filter & Sort Toolbar */}
              <div className="board-filter-bar">
                <div className="filter-bar-left">
                  <div className="board-search-input-wrap">
                    <span className="board-search-icon">
                      <IconSearch />
                    </span>
                    <input
                      type="text"
                      className="board-search-input"
                      placeholder="Epic・セッション検索"
                      value={overviewSearchQuery}
                      onChange={(e) => setOverviewSearchQuery(e.target.value)}
                    />
                    {overviewSearchQuery && (
                      <button
                        type="button"
                        className="board-search-clear"
                        onClick={() => setOverviewSearchQuery("")}
                      >
                        <IconClose />
                      </button>
                    )}
                  </div>

                  <div className="filter-pill-group">
                    {(
                      [
                        { id: "all", label: "すべて" },
                        { id: "attention", label: "要対応・判断待ち" },
                        { id: "running", label: "自走中" },
                        { id: "in_review", label: "PR・検証中" },
                        { id: "todo", label: "未着手" },
                        { id: "hide_done", label: "完了を隠す" },
                      ] as const
                    ).map((f) => (
                      <button
                        key={f.id}
                        type="button"
                        className={`filter-pill-btn ${
                          overviewStatusFilter === f.id ? "active" : ""
                        }`}
                        onClick={() => setOverviewStatusFilter(f.id)}
                      >
                        {f.label}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="filter-bar-right">
                  <div className="board-popover-anchor">
                    <button
                      type="button"
                      className={`board-sliders-btn ${
                        overviewAgentMenuOpen || overviewAgentFilter !== "all"
                          ? "active"
                          : ""
                      }`}
                      onClick={() => setOverviewAgentMenuOpen((v) => !v)}
                    >
                      <span>
                        {overviewAgentFilter === "all"
                          ? "全エージェント"
                          : AGENT_LABELS[overviewAgentFilter].short}
                      </span>
                      <IconChevronDown />
                    </button>

                    {overviewAgentMenuOpen && (
                      <>
                        <div
                          className="popover-click-backdrop"
                          onClick={() => setOverviewAgentMenuOpen(false)}
                        />
                        <div
                          className="codex-filter-popover right-aligned"
                          onClick={(e) => e.stopPropagation()}
                        >
                          <div className="codex-popover-section-label">
                            担当エージェントで絞り込み
                          </div>
                          {(
                            [
                              { id: "all", label: "全エージェント" },
                              { id: "claude_code", label: "Claude" },
                              { id: "codex", label: "Codex" },
                              { id: "antigravity", label: "Antigravity" },
                            ] as const
                          ).map((ag) => (
                            <button
                              key={ag.id}
                              type="button"
                              className="codex-submenu-item"
                              onClick={() => {
                                setOverviewAgentFilter(ag.id);
                                setOverviewAgentMenuOpen(false);
                              }}
                            >
                              <span>{ag.label}</span>
                              {overviewAgentFilter === ag.id && (
                                <span className="codex-check"><IconCheck /></span>
                              )}
                            </button>
                          ))}
                        </div>
                      </>
                    )}
                  </div>

                  <div className="board-popover-anchor">
                    <button
                      type="button"
                      className={`board-sliders-btn ${
                        overviewMenuOpen ||
                        overviewSortBy !== "manual" ||
                        overviewFilterSubOnly
                          ? "active"
                          : ""
                      }`}
                      onClick={() => setOverviewMenuOpen((v) => !v)}
                    >
                      <IconSliders />
                      <span>並び替え・表示</span>
                    </button>

                    {overviewMenuOpen && (
                      <>
                        <div
                          className="popover-click-backdrop"
                          onClick={() => setOverviewMenuOpen(false)}
                        />
                        <div
                          className="codex-filter-popover right-aligned"
                          onClick={(e) => e.stopPropagation()}
                        >
                          <div className="codex-popover-section-label">
                            並び替え
                          </div>
                          {(
                            [
                              { id: "manual", label: "カスタム順 (D&D)" },
                              { id: "attention_first", label: "要対応優先" },
                              { id: "updated", label: "最終更新日" },
                              { id: "created", label: "作成日" },
                              { id: "name", label: "名前" },
                            ] as const
                          ).map((s) => (
                            <button
                              key={s.id}
                              type="button"
                              className="codex-submenu-item"
                              onClick={() => setOverviewSortBy(s.id)}
                            >
                              <span>{s.label}</span>
                              {overviewSortBy === s.id && (
                                <span className="codex-check"><IconCheck /></span>
                              )}
                            </button>
                          ))}
                          <div className="codex-menu-divider" />
                          <button
                            type="button"
                            className="codex-submenu-item"
                            onClick={() =>
                              setOverviewFilterSubOnly((v) => !v)
                            }
                          >
                            <span>一致する内部セッションのみ表示</span>
                            {overviewFilterSubOnly && (
                              <span className="codex-check"><IconCheck /></span>
                            )}
                          </button>
                          <div className="codex-menu-divider" />
                          <button
                            type="button"
                            className="codex-menu-action"
                            onClick={() => {
                              setOverviewSearchQuery("");
                              setOverviewStatusFilter("all");
                              setOverviewAgentFilter("all");
                              setOverviewSortBy("manual");
                              setOverviewFilterSubOnly(false);
                              setOverviewMenuOpen(false);
                            }}
                          >
                            デフォルトにリセット
                          </button>
                        </div>
                      </>
                    )}
                  </div>

                  <button
                    type="button"
                    className="board-add-action-btn"
                    onClick={handleCreateNewEpic}
                  >
                    <IconPlus />
                    <span>新しいEpic</span>
                  </button>
                </div>
              </div>

              {overviewLayout === "tiles" ? (
                <>
                  {/* 1. Epic Tiles Grid (or Empty State when 0 Epics) */}
                  {overviewFilteredEpics.length === 0 ? (
                    <div className="empty-board-state">
                      <span className="empty-board-icon">
                        <IconEpic />
                      </span>
                      <h3 className="empty-board-title">
                        {epics.length === 0
                          ? "まだEpicがありません"
                          : "条件に一致するEpicがありません"}
                      </h3>
                      <p className="empty-board-desc">
                        {epics.length === 0
                          ? "新しいEpicまたは単発セッションを開始できます。"
                          : "条件に一致するEpicが見つかりません。"}
                      </p>
                      <div className="empty-board-actions">
                        <button
                          type="button"
                          className="board-add-action-btn"
                          onClick={handleCreateNewEpic}
                        >
                          <IconPlus />
                          <span>新しいEpicを作成</span>
                        </button>
                        <button
                          type="button"
                          className="board-sliders-btn"
                          onClick={handleCreateNewQuickSession}
                        >
                          <IconPlus />
                          <span>単発セッションを開始</span>
                        </button>
                      </div>
                    </div>
                  ) : (
                    <div className="epic-tiles-grid">
                      {/* eslint-disable-next-line complexity -- Epicタイルの状態集計とドラッグ操作描画のため許容 */}
                      {overviewFilteredEpics.map((ep) => {
                        const epStage = resolveEpicStage(ep);
                        const stageLabelMap: Record<WorkStage, string> = {
                          todo: "未着手",
                          in_progress: "実装中",
                          in_review: "PR・検証中",
                          done: "完了",
                        };

                        const {
                          total: totalCount,
                          todo: todoCount,
                          inProgress: inProgressCount,
                          attention: attentionCount,
                          inReview: inReviewCount,
                          done: doneCount,
                        } = countEpicPlacements(ep);

                        const { cardHealthClass, badgeClass, badgeText } =
                          resolveEpicAggregateBadge(ep);

                        const isSubCollapsed = !!epicSubCollapsedMap[ep.id];
                        const isBundleDropTarget =
                          dragOverTarget === `epic-tile:${ep.id}` &&
                          draggedPayload &&
                          (draggedPayload.kind === "quick_session" ||
                            (draggedPayload.kind === "epic_sub_item" &&
                              draggedPayload.fromEpicId !== ep.id));
                        const isTileSwapTarget =
                          dragOverTarget === `epic-tile:${ep.id}` &&
                          draggedPayload?.kind === "epic_tile" &&
                          draggedPayload.epicId !== ep.id;

                        const isEditingTileTitle =
                          editingTitleTarget?.kind === "epic" &&
                          editingTitleTarget.id === ep.id;

                        const visibleSubItems = ep.items.filter((sub) => {
                          if (
                            !overviewFilterSubOnly &&
                            !overviewSearchQuery.trim()
                          ) {
                            return true;
                          }
                          const q = overviewSearchQuery.trim().toLowerCase();
                          if (
                            q &&
                            !sub.title.toLowerCase().includes(q) &&
                            !ep.name.toLowerCase().includes(q)
                          ) {
                            return false;
                          }
                          if (overviewFilterSubOnly) {
                            const placement = resolveSubItemPlacement(sub);
                            if (overviewStatusFilter === "attention") {
                              return placement.lane === "attention" || placement.badge.isAttention;
                            }
                            if (overviewStatusFilter === "running") {
                              return placement.badge.isRunning;
                            }
                          }
                          return true;
                        });

                        return (
                          <article
                            key={ep.id}
                            draggable
                            onDragStart={() =>
                              setDraggedPayload({
                                kind: "epic_tile",
                                epicId: ep.id,
                              })
                            }
                            onDragEnd={() => {
                              setDraggedPayload(null);
                              setDragOverTarget(null);
                            }}
                            onDragOver={(e) => {
                              if (!draggedPayload) return;
                              if (
                                draggedPayload.kind === "quick_session" ||
                                (draggedPayload.kind === "epic_sub_item" &&
                                  draggedPayload.fromEpicId !== ep.id) ||
                                (draggedPayload.kind === "epic_tile" &&
                                  draggedPayload.epicId !== ep.id)
                              ) {
                                e.preventDefault();
                                if (dragOverTarget !== `epic-tile:${ep.id}`) {
                                  setDragOverTarget(`epic-tile:${ep.id}`);
                                }
                              }
                            }}
                            onDragLeave={() => {
                              if (dragOverTarget === `epic-tile:${ep.id}`) {
                                setDragOverTarget(null);
                              }
                            }}
                            onDrop={(e) => {
                              e.preventDefault();
                              setDragOverTarget(null);
                              if (!draggedPayload) return;
                              if (draggedPayload.kind === "quick_session") {
                                const qs = quickSessions.find(
                                  (q) => q.id === draggedPayload.quickId
                                );
                                if (qs) {
                                  handleBundleQuickSessionIntoEpic(qs, ep.id, {
                                    stayOnOverview: true,
                                  });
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
                              } else if (
                                draggedPayload.kind === "epic_tile" &&
                                draggedPayload.epicId !== ep.id
                              ) {
                                handleReorderEpicTiles(
                                  draggedPayload.epicId,
                                  ep.id
                                );
                              }
                              setDraggedPayload(null);
                            }}
                            className={`minimal-lane-card epic-overview-card epic-tile-card ${cardHealthClass} ${
                              isBundleDropTarget ? "drop-target-active" : ""
                            } ${isTileSwapTarget ? "tile-swap-active" : ""}`}
                            role="button"
                            tabIndex={0}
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
                            <div className="mc-header-row">
                              <div className="tile-meta-left">
                                <span
                                  className="tile-epic-icon-badge"
                                  title="Epic（複数セッションの束）"
                                >
                                  <IconEpic />
                                </span>
                                <span className="tile-stage-tag">
                                  <span
                                    className={`lane-stage-dot dot-${epStage}`}
                                  />
                                  {stageLabelMap[epStage]}
                                </span>
                                <span className="mc-code">
                                  {epStage === "todo" && doneCount === 0
                                    ? `全${totalCount}セッション`
                                    : `${doneCount}/${totalCount} 完了`}
                                </span>
                                {(() => {
                                  const ghSummary = summarizeEpicGitHubLinks(ep);
                                  if (ghSummary.issueCount === 0 && ghSummary.prCount === 0) {
                                    return null;
                                  }
                                  return (
                                    <span className="epic-tile-gh-summary">
                                      {ghSummary.issueCount > 0 &&
                                        `Issue ${ghSummary.issueOpenCount}/${ghSummary.issueCount}`}
                                      {ghSummary.issueCount > 0 && ghSummary.prCount > 0 && " · "}
                                      {ghSummary.prCount > 0 &&
                                        `PR ${ghSummary.prOpenCount} open / ${ghSummary.prMergedCount} merged`}
                                    </span>
                                  );
                                })()}
                              </div>

                              <div className="epic-lane-header-right">
                                {badgeText && (
                                  <span
                                    className={`mc-status-badge ${badgeClass}`}
                                  >
                                    <span className="badge-dot" />
                                    {badgeText}
                                  </span>
                                )}
                                <button
                                  type="button"
                                  className="tile-delete-btn"
                                  title="このEpicをアーカイブ"
                                  aria-label={`${ep.name} をアーカイブ`}
                                  onClick={(e) =>
                                    handleArchiveEpic(
                                      ep,
                                      "手動アーカイブ（いつでも復元可）",
                                      e
                                    )
                                  }
                                >
                                  <IconClose />
                                </button>
                              </div>
                            </div>

                            <div className="tile-title-row">
                              {isEditingTileTitle ? (
                                <input
                                  type="text"
                                  className="inline-title-edit-input"
                                  value={editingTitleDraft}
                                  autoFocus
                                  onClick={(e) => e.stopPropagation()}
                                  onChange={(e) =>
                                    setEditingTitleDraft(e.target.value)
                                  }
                                  onBlur={commitEditingTitle}
                                  onKeyDown={(e) => {
                                    if (isImeComposingEvent(e)) return;
                                    if (e.key === "Enter") commitEditingTitle();
                                    if (e.key === "Escape")
                                      setEditingTitleTarget(null);
                                  }}
                                />
                              ) : (
                                <>
                                  <h4
                                    className="mc-title"
                                    onDoubleClick={(e) =>
                                      startEditingTitle(
                                        { kind: "epic", id: ep.id },
                                        ep.name,
                                        e
                                      )
                                    }
                                  >
                                    {ep.name}
                                  </h4>
                                  <button
                                    type="button"
                                    className="tile-edit-title-btn"
                                    title="Epicのタイトルを編集"
                                    onClick={(e) =>
                                      startEditingTitle(
                                        { kind: "epic", id: ep.id },
                                        ep.name,
                                        e
                                      )
                                    }
                                  >
                                    <IconEdit />
                                  </button>
                                </>
                              )}
                            </div>

                            {/* 5-Lane Mini Progress Bar */}
                            {totalCount > 0 && (
                              <div
                                className="epic-progress-track"
                                title={`完了 ${doneCount} / 検証中 ${inReviewCount} / 要対応 ${attentionCount} / 実装中 ${inProgressCount} / 未着手 ${todoCount}`}
                              >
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

                            {/* Drop hint pill when dragging a Quick Session or Sub-Session over this tile */}
                            {isBundleDropTarget && (
                              <div className="tile-drop-bundle-banner">
                                <IconPlus />
                                <span>ドロップして「{ep.name}」へ合流</span>
                              </div>
                            )}

                            {/* Collapsible Internal Sessions Bullet List */}
                            <div className="epic-sub-collapsible">
                              <button
                                type="button"
                                className="epic-sub-toggle-btn"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  setEpicSubCollapsedMap((prev) => ({
                                    ...prev,
                                    [ep.id]: !prev[ep.id],
                                  }));
                                }}
                              >
                                <span className="chevron">
                                  {isSubCollapsed ? (
                                    <IconChevronRight />
                                  ) : (
                                    <IconChevronDown />
                                  )}
                                </span>
                                <span>
                                  セッション ({visibleSubItems.length}
                                  {visibleSubItems.length !== ep.items.length
                                    ? `/${ep.items.length}`
                                    : ""}
                                  )
                                </span>
                              </button>

                              {!isSubCollapsed && (
                                <ul className="epic-sub-bullet-list">
                                  {visibleSubItems.map((sub) => (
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
                                      title="クリックで詳細 / ドラッグして別Epicタイルへ移動"
                                    >
                                      <span
                                        className={`mini-health-dot ${resolvePlacementDotClass(
                                          resolveSubItemPlacement(sub)
                                        )}`}
                                      />
                                      <span className="sub-bullet-title">
                                        {sub.title}
                                      </span>
                                    </li>
                                  ))}
                                </ul>
                              )}
                            </div>
                          </article>
                        );
                      })}
                    </div>
                  )}

                  {/* 2. Standalone Quick Sessions Section (Bullet-shaped tiles, draggable into any Epic Tile above) */}
                  {overviewFilteredQuicks.length > 0 && (
                    <section className="unbundled-quicks-section">
                      <header className="unbundled-quicks-header">
                        <div className="unbundled-quicks-title-row">
                          <span className="unbundled-quicks-title">
                            単発セッション
                          </span>
                          <span className="lane-count">
                            {overviewFilteredQuicks.length}
                          </span>
                          <span className="unbundled-quicks-hint">
                            ドラッグして上のEpicタイルへ合流・整理できます
                          </span>
                        </div>
                      </header>

                      <div className="unbundled-quicks-grid">
                        {overviewFilteredQuicks.map((qs) => (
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
                            className={`quick-bullet-card is-draggable-card status-${qs.status}`}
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
                            title="ドラッグして任意のEpicタイルへ束ねる / クリックで開く"
                          >
                            <span className="quick-drag-grip" aria-hidden="true">
                              <IconGripVertical />
                            </span>
                            <span
                              className={`mini-health-dot ${resolvePlacementDotClass(
                                resolveQuickSessionPlacement(qs)
                              )}`}
                            />
                            <span className="quick-bullet-title">
                              {qs.title}
                            </span>
                            {(() => {
                              const qBadge = resolveQuickSessionPlacement(qs).badge;
                              if (!qBadge.isAttention && !qBadge.isRunning) return null;
                              return (
                                <span className={`mc-status-badge ${qBadge.badgeClass}`}>
                                  <span className="badge-dot" />
                                  {qBadge.badgeText}
                                </span>
                              );
                            })()}
                            <button
                              type="button"
                              className="tile-delete-btn"
                              title="この単発セッションをアーカイブ"
                              aria-label={`${qs.title} をアーカイブ`}
                              onClick={(e) =>
                                handleCompressQuickSession(
                                  qs,
                                  "手動アーカイブ（いつでも復元可）",
                                  e
                                )
                              }
                            >
                              <IconClose />
                            </button>
                          </div>
                        ))}
                      </div>
                    </section>
                  )}
                </>
              ) : (
                <EpicsGroupedList
                  quickSessions={quickSessions}
                  overviewFilteredEpics={overviewFilteredEpics}
                  overviewFilteredQuicks={overviewFilteredQuicks}
                  epicSubCollapsedMap={epicSubCollapsedMap}
                  setEpicSubCollapsedMap={setEpicSubCollapsedMap}
                  draggedPayload={draggedPayload}
                  setDraggedPayload={setDraggedPayload}
                  dragOverTarget={dragOverTarget}
                  setDragOverTarget={setDragOverTarget}
                  setSelectedQuickId={setSelectedQuickId}
                  setActiveEpicId={setActiveEpicId}
                  setSelectedSubItemId={setSelectedSubItemId}
                  setCenterMode={setCenterMode}
                  handleBundleQuickSessionIntoEpic={handleBundleQuickSessionIntoEpic}
                  handleMoveSubItemBetweenEpics={handleMoveSubItemBetweenEpics}
                />
              )}
            </div>
  );
});
