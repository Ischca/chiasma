import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import {
  resolveManagedStatusForSession,
  resolveSubItemPlacement,
  type KanbanBoardLane,
} from "../lib/sessionStatus";
import { buildSessionAttentionView } from "../lib/sessionSupervisor";
import type {
  AgentKind,
  CenterMode,
  DecisionOption,
  EpicBoardEntry,
  EpicBoardSlot,
  EpicGroup,
  EpicSharedBoard,
  EpicSubItem,
  LinkedGitHubIssue,
  ProviderAuthQuotaStatus,
  QuickStandaloneSession,
  WorkStage,
} from "../types/kanban";
import {
  IconCheck,
  IconChevronDown,
  IconClose,
  IconExternalIde,
  IconPlus,
  IconSearch,
  IconSliders,
} from "./Icons";
import { StandaloneIssuePickerPopover } from "./ComposerIssuePicker";
import { describeExecutionError } from "../lib/executionError";
import { AGENT_LABELS, UNIFIED_MODEL_CATALOG } from "../lib/modelCatalog";
import { EpicStatusInfoRow } from "./EpicStatusInfoRow";
import { SessionLinkBadges, type SessionLinkOpenHandlers } from "./SessionLinkBadges";
import { getPrimaryIssue, resolveLinkedIssues, resolveLinkedPrs } from "../lib/sessionLinks";
import { EpicSharedBoardPopover } from "./EpicSharedBoardPopover";
import type { EditingTitleTargetType } from "./CenterHeader";
import type { DraggedOverviewPayload } from "./EpicsGroupedList";

export interface EpicDetailKanbanBoardProps {
  activeEpic: EpicGroup;
  quickSessions: QuickStandaloneSession[];
  activeEpicRepos: string[];
  kanbanSearchQuery: string;
  setKanbanSearchQuery: React.Dispatch<React.SetStateAction<string>>;
  kanbanRepoFilter: string;
  setKanbanRepoFilter: React.Dispatch<React.SetStateAction<string>>;
  kanbanAgentFilter: "all" | AgentKind;
  setKanbanAgentFilter: React.Dispatch<React.SetStateAction<"all" | AgentKind>>;
  kanbanAgentMenuOpen: boolean;
  setKanbanAgentMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  kanbanHealthFilter: "all" | "attention" | "running" | "ready";
  setKanbanHealthFilter: React.Dispatch<
    React.SetStateAction<"all" | "attention" | "running" | "ready">
  >;
  kanbanSortBy: "manual" | "attention_first" | "diff_size" | "name";
  setKanbanSortBy: React.Dispatch<
    React.SetStateAction<"manual" | "attention_first" | "diff_size" | "name">
  >;
  kanbanMenuOpen: boolean;
  setKanbanMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  epicBoardPopoverOpen: boolean;
  setEpicBoardPopoverOpen: React.Dispatch<React.SetStateAction<boolean>>;
  providerStatuses: ProviderAuthQuotaStatus[];
  getEffectiveEpicBoard: (ep: EpicGroup) => EpicSharedBoard;
  upsertEpicBoardEntry: (
    epicId: string,
    params: {
      slot: EpicBoardSlot;
      key: string;
      summary: string;
      updatedBy: string;
      sourceSubItemId?: string | undefined;
    }
  ) => void;
  removeEpicBoardEntry: (epicId: string, slot: EpicBoardSlot, key: string) => void;
  handleGraduateEpicBoardEntry: (
    epicId: string,
    entry: EpicBoardEntry,
    target?: "guardrails" | "memory"
  ) => Promise<void>;
  handleGraduateEpicBoardToProject: (
    epicId: string,
    entry: EpicBoardEntry
  ) => Promise<void>;
  handleBatchSwitchEpicRateLimitedSessions: (
    epicId: string,
    limitedItems: EpicSubItem[],
    nextAgent: AgentKind,
    nextModelId: string
  ) => Promise<void>;
  filterAndSortKanbanItems: (items: EpicSubItem[]) => EpicSubItem[];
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
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  handleCreateNewSubItem: (epicId: string, stage: WorkStage) => void;
  handleCompressSubItem: (
    epicId: string,
    item: EpicSubItem,
    reason: string,
    e?: React.MouseEvent
  ) => void;
  handleMoveSubItemOnKanban: (
    epicId: string,
    itemId: string,
    targetStage: WorkStage,
    targetItemId?: string
  ) => void;
  handleBundleQuickSessionIntoEpic: (
    qs: QuickStandaloneSession,
    targetEpicId: string,
    opts?: { stayOnOverview?: boolean | undefined; targetStage?: WorkStage | undefined }
  ) => void;
  repoPath?: string | undefined;
  handleAssignIssueToEpicLane?: (
    epicId: string,
    targetStage: WorkStage,
    issue: LinkedGitHubIssue
  ) => void;
  handleStartIssueSubSession?: (epicId: string, item: EpicSubItem) => void;
  managedRunStates?: Record<string, string> | undefined;
  handleDecisionOptionClick?: ((item: EpicSubItem, opt: DecisionOption) => void) | undefined;
  onOpenIssue?: ((issueNumber: number) => void) | undefined;
  onOpenPr?: ((prNumber: number) => void) | undefined;
}

function KanbanAttentionCardActions(props: {
  item: EpicSubItem;
  options: DecisionOption[];
  onOpen: () => void;
  onSelectOption?: ((item: EpicSubItem, opt: DecisionOption) => void) | undefined;
}) {
  const { item, options, onOpen, onSelectOption } = props;
  return (
    <div className="kanban-attention-actions" onClick={(e) => e.stopPropagation()}>
      {options.length > 0 && (
        <div className="kanban-attention-options">
          {options.slice(0, 3).map((opt) => (
            <button
              key={opt.id}
              type="button"
              className={`attention-option-btn ${opt.recommended ? "recommended" : ""}`}
              style={{ outline: "none" }}
              onClick={() => onSelectOption?.(item, opt)}
            >
              {opt.label}
            </button>
          ))}
        </div>
      )}
      <button
        type="button"
        className="kanban-attention-open-btn"
        style={{ outline: "none" }}
        onClick={onOpen}
      >
        開く
      </button>
    </div>
  );
}

interface KanbanLaneCardProps {
  activeEpicId: string;
  item: EpicSubItem;
  laneId: KanbanBoardLane;
  droppableStage: WorkStage | null;
  placement: ReturnType<typeof resolveSubItemPlacement>;
  draggedPayload: DraggedOverviewPayload;
  setDraggedPayload: React.Dispatch<React.SetStateAction<DraggedOverviewPayload>>;
  dragOverTarget: string | null;
  setDragOverTarget: React.Dispatch<React.SetStateAction<string | null>>;
  editingTitleTarget: EditingTitleTargetType;
  editingTitleDraft: string;
  setEditingTitleDraft: React.Dispatch<React.SetStateAction<string>>;
  setEditingTitleTarget: React.Dispatch<React.SetStateAction<EditingTitleTargetType>>;
  startEditingTitle: EpicDetailKanbanBoardProps["startEditingTitle"];
  commitEditingTitle: () => void;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  handleCompressSubItem: EpicDetailKanbanBoardProps["handleCompressSubItem"];
  handleMoveSubItemOnKanban: EpicDetailKanbanBoardProps["handleMoveSubItemOnKanban"];
  handleStartIssueSubSession?: EpicDetailKanbanBoardProps["handleStartIssueSubSession"];
  handleDecisionOptionClick?: EpicDetailKanbanBoardProps["handleDecisionOptionClick"];
  onOpenIssue?: EpicDetailKanbanBoardProps["onOpenIssue"];
  onOpenPr?: EpicDetailKanbanBoardProps["onOpenPr"];
}

function KanbanCardTitle(props: {
  activeEpicId: string;
  item: EpicSubItem;
  isEditing: boolean;
  editingTitleDraft: string;
  setEditingTitleDraft: React.Dispatch<React.SetStateAction<string>>;
  setEditingTitleTarget: React.Dispatch<React.SetStateAction<EditingTitleTargetType>>;
  startEditingTitle: EpicDetailKanbanBoardProps["startEditingTitle"];
  commitEditingTitle: () => void;
}) {
  const {
    activeEpicId,
    item,
    isEditing,
    editingTitleDraft,
    setEditingTitleDraft,
    setEditingTitleTarget,
    startEditingTitle,
    commitEditingTitle,
  } = props;
  if (isEditing) {
    return (
      <input
        type="text"
        className="inline-title-edit-input card-edit"
        value={editingTitleDraft}
        autoFocus
        onClick={(e) => e.stopPropagation()}
        onChange={(e) => setEditingTitleDraft(e.target.value)}
        onBlur={commitEditingTitle}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Enter") commitEditingTitle();
          if (e.key === "Escape") setEditingTitleTarget(null);
        }}
      />
    );
  }
  return (
    <h4
      className="mc-title"
      title="ダブルクリックでタイトルを編集"
      onDoubleClick={(e) =>
        startEditingTitle({ kind: "sub_item", id: item.id, epicId: activeEpicId }, item.title, e)
      }
    >
      {item.title}
    </h4>
  );
}

function resolveCardSummary(
  item: EpicSubItem,
  droppableStage: WorkStage | null,
  badgeText: string
): { summaryText: string; attentionView: ReturnType<typeof buildSessionAttentionView> | null } {
  if (droppableStage === null) {
    const attentionView = buildSessionAttentionView(item, badgeText);
    return { summaryText: attentionView.questionSummary, attentionView };
  }
  const summaryText = isStoppedSubItem(item) ? item.pulseDigest.blockerReason : item.stateSummary;
  return { summaryText, attentionView: null };
}

function KanbanLaneCard(props: KanbanLaneCardProps) {
  const {
    activeEpicId,
    item,
    laneId,
    droppableStage,
    placement,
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
    setSelectedSubItemId,
    setCenterMode,
    handleCompressSubItem,
    handleMoveSubItemOnKanban,
    handleStartIssueSubSession,
    handleDecisionOptionClick,
    onOpenIssue,
    onOpenPr,
  } = props;
  const { summaryText, attentionView } = resolveCardSummary(
    item,
    droppableStage,
    placement.badge.badgeText
  );
  const canDropOnCard =
    droppableStage !== null &&
    draggedPayload?.kind === "epic_sub_item" &&
    draggedPayload.itemId !== item.id;
  const isCardDropBefore = canDropOnCard && dragOverTarget === `kanban-card:${item.id}`;
  const isEditing = editingTitleTarget?.kind === "sub_item" && editingTitleTarget.id === item.id;
  const openCard = () => {
    setSelectedSubItemId(item.id);
    setCenterMode("focus_card");
  };
  const cardHealthClass = laneId === "todo" ? "health-todo" : `health-${placement.badge.health}`;
  const handleCardKeyDown = (e: React.KeyboardEvent<HTMLElement>) => {
    if (isImeComposingEvent(e)) return;
    if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
      e.preventDefault();
      openCard();
    }
  };

  return (
    <article
      draggable
      onDragStart={(e) => {
        e.stopPropagation();
        setDraggedPayload({ kind: "epic_sub_item", fromEpicId: activeEpicId, itemId: item.id });
      }}
      onDragEnd={(e) => {
        e.stopPropagation();
        setDraggedPayload(null);
        setDragOverTarget(null);
      }}
      onDragOver={(e) => {
        if (!canDropOnCard) return;
        e.preventDefault();
        e.stopPropagation();
        if (dragOverTarget !== `kanban-card:${item.id}`) setDragOverTarget(`kanban-card:${item.id}`);
      }}
      onDrop={(e) => {
        if (droppableStage === null || draggedPayload?.kind !== "epic_sub_item") return;
        e.preventDefault();
        e.stopPropagation();
        setDragOverTarget(null);
        handleMoveSubItemOnKanban(activeEpicId, draggedPayload.itemId, droppableStage, item.id);
        setDraggedPayload(null);
      }}
      className={`minimal-lane-card is-draggable-card ${cardHealthClass} ${
        isCardDropBefore ? "card-drop-before" : ""
      }`}
      role="button"
      tabIndex={0}
      onClick={openCard}
      onKeyDown={handleCardKeyDown}
    >
      <div className="mc-header-row">
        <KanbanCardCodeBadge item={item} onOpenIssue={onOpenIssue} onOpenPr={onOpenPr} />
        <div style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
          {laneId !== "todo" && (
            <span className={`mc-status-badge ${placement.badge.badgeClass}`}>
              <span className="badge-dot" />
              {placement.badge.badgeText}
            </span>
          )}
          <button
            type="button"
            className="tile-delete-btn"
            title="このセッションをアーカイブ"
            aria-label={`${item.title} をアーカイブ`}
            onClick={(e) =>
              handleCompressSubItem(activeEpicId, item, "手動アーカイブ（いつでも復元可）", e)
            }
          >
            <IconClose />
          </button>
        </div>
      </div>

      <KanbanCardTitle
        activeEpicId={activeEpicId}
        item={item}
        isEditing={isEditing}
        editingTitleDraft={editingTitleDraft}
        setEditingTitleDraft={setEditingTitleDraft}
        setEditingTitleTarget={setEditingTitleTarget}
        startEditingTitle={startEditingTitle}
        commitEditingTitle={commitEditingTitle}
      />

      <p className="mc-summary">{summaryText}</p>
      {attentionView && (
        <KanbanAttentionCardActions
          item={item}
          options={attentionView.options}
          onSelectOption={handleDecisionOptionClick}
          onOpen={openCard}
        />
      )}
      {droppableStage !== null && (
        <KanbanCardIssueStartAction
          epicId={activeEpicId}
          item={item}
          laneId={droppableStage}
          onStart={handleStartIssueSubSession}
        />
      )}
    </article>
  );
}

const KANBAN_LANES: Array<{ id: KanbanBoardLane; title: string }> = [
  { id: "todo", title: "未着手" },
  { id: "in_progress", title: "実装中" },
  { id: "attention", title: "要対応" },
  { id: "in_review", title: "PR・検証中" },
  { id: "done", title: "完了" },
];

function isStoppedSubItem(item: EpicSubItem): boolean {
  return (
    item.health === "draft_conflict" ||
    item.health === "draft_ci_failed" ||
    item.health === "needs_decision"
  );
}

function canStartIssueFromCard(item: EpicSubItem, laneId: WorkStage): boolean {
  return (
    Boolean(item.issueNumber && item.issueNumber > 0) &&
    (!item.sessionLogs || item.sessionLogs.length === 0) &&
    item.health !== "running_in_worktree" &&
    laneId !== "done"
  );
}

const KanbanCardCodeBadge: React.FC<
  { item: EpicSubItem } & SessionLinkOpenHandlers
> = ({ item, onOpenIssue, onOpenPr }) => {
  const primaryIssue = getPrimaryIssue(item);
  return (
    <div style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
      {resolveLinkedIssues(item).length === 0 && resolveLinkedPrs(item).length === 0 && (
        <span className="mc-code">{item.prOrIssueCode}</span>
      )}
      <SessionLinkBadges session={item} max={3} onOpenIssue={onOpenIssue} onOpenPr={onOpenPr} />
      {primaryIssue?.url && (
        <a
          href={primaryIssue.url}
          target="_blank"
          rel="noopener noreferrer"
          className="mc-issue-github-link"
          title="GitHub で開く"
          aria-label={`Issue #${primaryIssue.number} をGitHubで開く`}
          onClick={(e) => e.stopPropagation()}
        >
          <IconExternalIde />
        </a>
      )}
    </div>
  );
};

const KanbanCardIssueStartAction: React.FC<{
  epicId: string;
  item: EpicSubItem;
  laneId: WorkStage;
  onStart?: ((epicId: string, item: EpicSubItem) => void) | undefined;
}> = ({ epicId, item, laneId, onStart }) => {
  if (!onStart || !canStartIssueFromCard(item, laneId)) return null;
  return (
    <div className="mc-card-actions">
      <button
        type="button"
        className="mc-issue-start-btn"
        onClick={(e) => {
          e.stopPropagation();
          onStart(epicId, item);
        }}
      >
        このIssueで開始
      </button>
    </div>
  );
};

const KANBAN_SORT_LABELS: Record<string, string> = {
  manual: "カスタム順",
  attention_first: "要対応優先",
  updated: "最終更新",
  name: "名前",
};

function buildLaneClassName(
  laneId: string,
  isLaneDropActive: boolean | null | undefined,
  isCollapsed: boolean
): string {
  return [
    "epic-lane",
    `lane-${laneId}`,
    isLaneDropActive ? "lane-drag-over" : "",
    isCollapsed ? "is-collapsed" : "",
  ]
    .filter(Boolean)
    .join(" ");
}

function isLaneCollapsed(
  itemCount: number,
  collapsedMap: Record<string, boolean>,
  laneId: string
): boolean {
  return itemCount === 0 && (collapsedMap[laneId] ?? true);
}

function LaneCollapseButton(props: {
  isEmptyLane: boolean;
  isCollapsed: boolean;
  onToggle: () => void;
}) {
  if (!props.isEmptyLane) return null;
  return (
    <button type="button" className="lane-collapse-btn" onClick={props.onToggle}>
      {props.isCollapsed ? "開く" : "畳む"}
    </button>
  );
}

export const EpicDetailKanbanBoard = React.memo<EpicDetailKanbanBoardProps>((props) => {
  const {
    activeEpic,
    quickSessions,
    activeEpicRepos,
    kanbanSearchQuery,
    setKanbanSearchQuery,
    kanbanRepoFilter,
    setKanbanRepoFilter,
    kanbanAgentFilter,
    setKanbanAgentFilter,
    kanbanAgentMenuOpen,
    setKanbanAgentMenuOpen,
    kanbanHealthFilter,
    setKanbanHealthFilter,
    kanbanSortBy,
    setKanbanSortBy,
    kanbanMenuOpen,
    setKanbanMenuOpen,
    epicBoardPopoverOpen,
    setEpicBoardPopoverOpen,
    providerStatuses,
    getEffectiveEpicBoard,
    upsertEpicBoardEntry,
    removeEpicBoardEntry,
    handleGraduateEpicBoardEntry,
    handleGraduateEpicBoardToProject,
    handleBatchSwitchEpicRateLimitedSessions,
    filterAndSortKanbanItems,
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
    setSelectedSubItemId,
    setCenterMode,
    handleCreateNewSubItem,
    handleCompressSubItem,
    handleMoveSubItemOnKanban,
    handleBundleQuickSessionIntoEpic,
    repoPath,
    handleAssignIssueToEpicLane,
    handleStartIssueSubSession,
    managedRunStates,
    handleDecisionOptionClick,
    onOpenIssue,
    onOpenPr,
  } = props;

  const [issuePickerLane, setIssuePickerLane] = React.useState<WorkStage | null>(null);
  const [collapsedEmptyLanes, setCollapsedEmptyLanes] = React.useState<Record<string, boolean>>({});
  const sortLabel = KANBAN_SORT_LABELS[kanbanSortBy] ?? "カスタム順";

  return (
            <div className="single-epic-board-wrapper">
              {/* Epic Detail Kanban Filter & Sort Bar */}
              <div className="board-filter-bar">
                <div className="filter-bar-left">
                  <div className="board-search-input-wrap">
                    <span className="board-search-icon">
                      <IconSearch />
                    </span>
                    <input
                      type="text"
                      className="board-search-input"
                      placeholder="セッション・PR検索"
                      value={kanbanSearchQuery}
                      onChange={(e) => setKanbanSearchQuery(e.target.value)}
                    />
                    {kanbanSearchQuery && (
                      <button
                        type="button"
                        className="board-search-clear"
                        onClick={() => setKanbanSearchQuery("")}
                      >
                        <IconClose />
                      </button>
                    )}
                  </div>

                  <div className="filter-pill-group">
                    {(
                      [
                        { id: "all", label: "すべて" },
                        { id: "attention", label: "要対応のみ" },
                        { id: "running", label: "自走中" },
                        { id: "ready", label: "レビュー可" },
                      ] as const
                    ).map((f) => (
                      <button
                        key={f.id}
                        type="button"
                        className={`filter-pill-btn ${
                          kanbanHealthFilter === f.id ? "active" : ""
                        }`}
                        onClick={() => setKanbanHealthFilter(f.id)}
                      >
                        {f.label}
                      </button>
                    ))}
                  </div>

                  {activeEpicRepos.length > 1 && (
                    <div className="filter-pill-group repo-pill-group">
                      <button
                        type="button"
                        className={`filter-pill-btn ${
                          kanbanRepoFilter === "all" ? "active" : ""
                        }`}
                        onClick={() => setKanbanRepoFilter("all")}
                      >
                        全Repo
                      </button>
                      {activeEpicRepos.map((repo) => (
                        <button
                          key={repo}
                          type="button"
                          className={`filter-pill-btn ${
                            kanbanRepoFilter === repo ? "active" : ""
                          }`}
                          onClick={() => setKanbanRepoFilter(repo)}
                        >
                          {repo}
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <div className="filter-bar-right">
                  {(() => {
                    const rateLimitedItems = activeEpic.items.filter((item) => {
                      const lastErr = [...(item.sessionLogs ?? [])]
                        .reverse()
                        .find((l) => l.isError || l.eventKind === "turn_failed");
                      if (!lastErr) return false;
                      const kind = describeExecutionError(lastErr.content).kind;
                      return (
                        kind === "rate_limit" ||
                        kind === "quota" ||
                        kind === "overloaded"
                      );
                    });
                    if (rateLimitedItems.length === 0) return null;
                    const nowSec = Math.floor(Date.now() / 1000);
                    const healthyFallback = providerStatuses
                      .filter(
                        (p) =>
                          p.logged_in &&
                          p.available &&
                          p.status_level !== "cooldown" &&
                          !(typeof p.cooldown_until_epoch === "number" && p.cooldown_until_epoch > nowSec) &&
                          p.remaining_percent !== 0
                      )
                      .map((p) => {
                        const spec =
                          UNIFIED_MODEL_CATALOG.find(
                            (m) => m.agent === p.id && !m.isOrchestrator && m.tier === "flagship"
                          ) ?? UNIFIED_MODEL_CATALOG.find((m) => m.agent === p.id);
                        return spec ? { provider: p, spec } : null;
                      })
                      .find((x): x is NonNullable<typeof x> => x !== null);
                    if (!healthyFallback) return null;
                    return (
                      <button
                        type="button"
                        className="epic-batch-failover-btn"
                        onClick={() =>
                          void handleBatchSwitchEpicRateLimitedSessions(
                            activeEpic.id,
                            rateLimitedItems,
                            healthyFallback.provider.id,
                            healthyFallback.spec.id
                          )
                        }
                        title={`制限中の ${rateLimitedItems.length} 件のセッションを ${healthyFallback.spec.label} へ一括切替`}
                      >
                        <span>
                          制限中({rateLimitedItems.length})を{healthyFallback.spec.shortLabel}へ一括切替
                        </span>
                      </button>
                    );
                  })()}
                  {(() => {
                    const board = getEffectiveEpicBoard(activeEpic);
                    return (
                      <EpicSharedBoardPopover
                        epic={activeEpic}
                        board={board}
                        open={epicBoardPopoverOpen}
                        onToggleOpen={() =>
                          setEpicBoardPopoverOpen((v) => !v)
                        }
                        onClose={() => setEpicBoardPopoverOpen(false)}
                        onUpsertEntry={upsertEpicBoardEntry}
                        onRemoveEntry={removeEpicBoardEntry}
                        onGraduateEntry={handleGraduateEpicBoardEntry}
                        onGraduateToProject={handleGraduateEpicBoardToProject}
                      />
                    );
                  })()}

                  <div className="board-popover-anchor">
                    <button
                      type="button"
                      className={`board-sliders-btn ${
                        kanbanAgentMenuOpen || kanbanAgentFilter !== "all"
                          ? "active"
                          : ""
                      }`}
                      onClick={() => setKanbanAgentMenuOpen((v) => !v)}
                    >
                      <span>
                        {kanbanAgentFilter === "all"
                          ? "全エージェント"
                          : AGENT_LABELS[kanbanAgentFilter].short}
                      </span>
                      <IconChevronDown />
                    </button>

                    {kanbanAgentMenuOpen && (
                      <>
                        <div
                          className="popover-click-backdrop"
                          onClick={() => setKanbanAgentMenuOpen(false)}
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
                                setKanbanAgentFilter(ag.id);
                                setKanbanAgentMenuOpen(false);
                              }}
                            >
                              <span>{ag.label}</span>
                              {kanbanAgentFilter === ag.id && (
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
                        kanbanMenuOpen || kanbanSortBy !== "manual"
                          ? "active"
                          : ""
                      }`}
                      onClick={() => setKanbanMenuOpen((v) => !v)}
                    >
                      <IconSliders />
                      <span>並び順: {sortLabel}</span>
                    </button>

                    {kanbanMenuOpen && (
                      <>
                        <div
                          className="popover-click-backdrop"
                          onClick={() => setKanbanMenuOpen(false)}
                        />
                        <div
                          className="codex-filter-popover right-aligned"
                          onClick={(e) => e.stopPropagation()}
                        >
                          <div className="codex-popover-section-label">
                            カード並び替え
                          </div>
                          {(
                            [
                              { id: "manual", label: "手動順 (D&D)" },
                              { id: "attention_first", label: "要対応優先" },
                              { id: "diff_size", label: "変更行数順" },
                              { id: "name", label: "名前順" },
                            ] as const
                          ).map((s) => (
                            <button
                              key={s.id}
                              type="button"
                              className="codex-submenu-item"
                              onClick={() => {
                                setKanbanSortBy(s.id);
                                setKanbanMenuOpen(false);
                              }}
                            >
                              <span>{s.label}</span>
                              {kanbanSortBy === s.id && (
                                <span className="codex-check"><IconCheck /></span>
                              )}
                            </button>
                          ))}
                          <div className="codex-menu-divider" />
                          <button
                            type="button"
                            className="codex-menu-action"
                            onClick={() => {
                              setKanbanSearchQuery("");
                              setKanbanHealthFilter("all");
                              setKanbanRepoFilter("all");
                              setKanbanAgentFilter("all");
                              setKanbanSortBy("manual");
                              setKanbanMenuOpen(false);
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
                    onClick={() => handleCreateNewSubItem(activeEpic.id, "todo")}
                  >
                    <IconPlus />
                    <span>セッション追加</span>
                  </button>
                </div>
              </div>

              <EpicStatusInfoRow
                activeEpic={activeEpic}
                setSelectedSubItemId={setSelectedSubItemId}
                setCenterMode={setCenterMode}
                onOpenIssue={onOpenIssue}
                onOpenPr={onOpenPr}
              />

              <div className="epic-lanes-board five-stages">
                {KANBAN_LANES.map((lane) => {
                  const placementById = new Map(
                    activeEpic.items.map((it) => [
                      it.id,
                      resolveSubItemPlacement(
                        it,
                        resolveManagedStatusForSession(it.id, managedRunStates)
                      ),
                    ])
                  );
                  const rawLaneItems = activeEpic.items.filter(
                    (i) => placementById.get(i.id)?.lane === lane.id
                  );
                  const laneItems = filterAndSortKanbanItems(rawLaneItems);
                  const droppableStage: WorkStage | null =
                    lane.id === "attention" ? null : lane.id;

                  const isLaneDropActive =
                    droppableStage !== null &&
                    dragOverTarget === `kanban-lane:${lane.id}` &&
                    draggedPayload &&
                    (draggedPayload.kind === "epic_sub_item" ||
                      draggedPayload.kind === "quick_session");

                  const isCollapsed = isLaneCollapsed(laneItems.length, collapsedEmptyLanes, lane.id);

                  return (
                    <section
                      key={lane.id}
                      className={buildLaneClassName(lane.id, isLaneDropActive, isCollapsed)}
                      onDragOver={(e) => {
                        if (
                          droppableStage !== null &&
                          draggedPayload &&
                          (draggedPayload.kind === "epic_sub_item" ||
                            draggedPayload.kind === "quick_session")
                        ) {
                          e.preventDefault();
                          if (dragOverTarget !== `kanban-lane:${lane.id}`) {
                            setDragOverTarget(`kanban-lane:${lane.id}`);
                          }
                        }
                      }}
                      onDragLeave={() => {
                        if (dragOverTarget === `kanban-lane:${lane.id}`) {
                          setDragOverTarget(null);
                        }
                      }}
                      onDrop={(e) => {
                        if (droppableStage === null) return;
                        e.preventDefault();
                        setDragOverTarget(null);
                        if (!draggedPayload) return;
                        if (draggedPayload.kind === "epic_sub_item") {
                          handleMoveSubItemOnKanban(
                            activeEpic.id,
                            draggedPayload.itemId,
                            droppableStage
                          );
                        } else if (draggedPayload.kind === "quick_session") {
                          const qs = quickSessions.find(
                            (q) => q.id === draggedPayload.quickId
                          );
                          if (qs) {
                            handleBundleQuickSessionIntoEpic(
                              qs,
                              activeEpic.id,
                              {
                                targetStage: droppableStage,
                              }
                            );
                          }
                        }
                        setDraggedPayload(null);
                      }}
                    >
                      <header className="epic-lane-header">
                        <span className="lane-title">
                          <span className={`lane-stage-dot dot-${lane.id}`} />
                          {lane.title}
                        </span>
                        <div className="epic-lane-header-right">
                          <span className="lane-count">{laneItems.length}</span>
                          <LaneCollapseButton
                            isEmptyLane={laneItems.length === 0}
                            isCollapsed={isCollapsed}
                            onToggle={() =>
                              setCollapsedEmptyLanes((prev) => ({
                                ...prev,
                                [lane.id]: !isCollapsed,
                              }))
                            }
                          />
                          {droppableStage !== null && handleAssignIssueToEpicLane && (
                            <StandaloneIssuePickerPopover
                              repoPath={repoPath ?? ""}
                              isOpen={issuePickerLane === droppableStage}
                              title={`${lane.title}にIssueを追加`}
                              onToggle={() =>
                                setIssuePickerLane((prev) =>
                                  prev === droppableStage ? null : droppableStage
                                )
                              }
                              onClose={() => setIssuePickerLane(null)}
                              onSelectIssue={(issue) =>
                                handleAssignIssueToEpicLane(
                                  activeEpic.id,
                                  droppableStage,
                                  issue
                                )
                              }
                            />
                          )}
                          {droppableStage !== null && (
                            <button
                              type="button"
                              className="lane-add-btn"
                              title={`${lane.title}にセッションを追加`}
                              onClick={() =>
                                handleCreateNewSubItem(activeEpic.id, droppableStage)
                              }
                            >
                              <IconPlus />
                            </button>
                          )}
                        </div>
                      </header>

                      <div className="epic-lane-cards">
                        {laneItems.length === 0 ? (
                          <div className="lane-empty">なし</div>
                        ) : (
                          laneItems.map((item) => (
                            <KanbanLaneCard
                              key={item.id}
                              activeEpicId={activeEpic.id}
                              item={item}
                              laneId={lane.id}
                              droppableStage={droppableStage}
                              placement={
                                placementById.get(item.id) ??
                                resolveSubItemPlacement(
                                  item,
                                  resolveManagedStatusForSession(item.id, managedRunStates)
                                )
                              }
                              draggedPayload={draggedPayload}
                              setDraggedPayload={setDraggedPayload}
                              dragOverTarget={dragOverTarget}
                              setDragOverTarget={setDragOverTarget}
                              editingTitleTarget={editingTitleTarget}
                              editingTitleDraft={editingTitleDraft}
                              setEditingTitleDraft={setEditingTitleDraft}
                              setEditingTitleTarget={setEditingTitleTarget}
                              startEditingTitle={startEditingTitle}
                              commitEditingTitle={commitEditingTitle}
                              setSelectedSubItemId={setSelectedSubItemId}
                              setCenterMode={setCenterMode}
                              handleCompressSubItem={handleCompressSubItem}
                              handleMoveSubItemOnKanban={handleMoveSubItemOnKanban}
                              handleStartIssueSubSession={handleStartIssueSubSession}
                              handleDecisionOptionClick={handleDecisionOptionClick}
                              onOpenIssue={onOpenIssue}
                              onOpenPr={onOpenPr}
                            />
                          ))
                        )}
                      </div>
                    </section>
                  );
                })}
              </div>
            </div>
  );
});
