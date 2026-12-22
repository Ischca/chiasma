import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import type { ChiaActivityState, ChiaStatusResponse } from "../lib/chia";
import { ChiaResidentPresence } from "./ChiaResidentPresence";
import type { ChiaWorkspaceTab } from "./ChiaWorkspace";
import type {
  CenterMode,
  CompressedSessionCapsuleItem,
  EpicGroup,
  ProjectRecord,
  ProjectsPayload,
  ProviderAuthQuotaStatus,
  QuickStandaloneSession,
  SettingsTabId,
  ToolchainStatus,
} from "../types/kanban";
import {
  IconArchive,
  IconArrowLeft,
  IconArrowRight,
  IconBoard,
  IconBookOpen,
  IconBriefcase,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconChiasma,
  IconClose,
  IconCommand,
  IconEdit,
  IconFolder,
  IconFolderPlus,
  IconIssue,
  IconLayers,
  IconMoreHorizontal,
  IconPin,
  IconPlus,
  IconProjectRepo,
  IconRestore,
  IconSearch,
  IconSettings,
  IconSidebarLeft,
  IconSliders,
  IconSparkles,
} from "./Icons";

export interface LeftSidebarProps {
  isLeftSidebarCollapsed: boolean;
  setIsLeftSidebarCollapsed: React.Dispatch<React.SetStateAction<boolean>>;
  resizingPane: "left" | "right" | null;
  setResizingPane: React.Dispatch<React.SetStateAction<"left" | "right" | null>>;
  leftSidebarWidth: number;
  setLeftSidebarWidth: React.Dispatch<React.SetStateAction<number>>;
  isNativeDesktop: boolean;
  stateLoaded: boolean;
  bridgeConnected: boolean;
  centerMode: CenterMode;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  attentionQueueCount?: number | undefined;
  selectedQuickId: string | null;
  setSelectedQuickId: React.Dispatch<React.SetStateAction<string | null>>;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  projectsPayload: ProjectsPayload;
  activeSpace: ProjectsPayload["spaces"][number] | undefined;
  spaceProjects: ProjectRecord[];
  archivedProjects: ProjectRecord[];
  otherRunningProjects: ProjectRecord[];
  expandedProjectIds: Record<string, boolean>;
  setExpandedProjectIds: React.Dispatch<React.SetStateAction<Record<string, boolean>>>;
  projectMenuOpenId: string | null;
  setProjectMenuOpenId: React.Dispatch<React.SetStateAction<string | null>>;
  editingTitleTarget: { kind: "project" | "epic" | "sub_item" | "quick"; id: string; epicId?: string | undefined; surface?: "sidebar" | "main" | undefined } | null;
  editingTitleDraft: string;
  setEditingTitleDraft: React.Dispatch<React.SetStateAction<string>>;
  startEditingTitle: (
    target: { kind: "project" | "epic" | "sub_item" | "quick"; id: string; epicId?: string | undefined; surface?: "sidebar" | "main" | undefined },
    currentTitle: string,
    e?: React.MouseEvent
  ) => void;
  commitEditingTitle: () => void;
  setEditingTitleTarget: React.Dispatch<React.SetStateAction<{ kind: "project" | "epic" | "sub_item" | "quick"; id: string; epicId?: string | undefined; surface?: "sidebar" | "main" | undefined } | null>>;
  spaceAddOpen: boolean;
  setSpaceAddOpen: React.Dispatch<React.SetStateAction<boolean>>;
  spaceAddName: string;
  setSpaceAddName: React.Dispatch<React.SetStateAction<string>>;
  spaceAddColor: string;
  setSpaceAddColor: React.Dispatch<React.SetStateAction<string>>;
  handleCreateSpace: (name: string, accentColor: string) => Promise<void>;
  handleUpdateSpace: (spaceId: string, name: string, accentColor: string) => Promise<void>;
  handleSwitchSpace: (spaceId: string) => Promise<void>;
  handleDeleteSpace: (spaceId: string) => Promise<void>;
  handleSwitchProject: (projectId: string, nextMode?: "new_session" | "project_hub") => Promise<void>;
  handleQuickSessionInProject: (projectId: string) => void;
  handleUpdateProject: (patch: {
    id: string;
    name?: string | undefined;
    spaceId?: string | undefined;
    instructions?: string | undefined;
    pinned?: boolean | undefined;
    primaryRepoPath?: string | null | undefined;
    linkedRepoPaths?: string[] | undefined;
    defaultAgent?: string | undefined;
    defaultApprovalMode?: string | undefined;
  }) => Promise<unknown>;
  handleArchiveProject: (projectId: string, archived?: boolean) => Promise<void>;
  handlePermanentDeleteProject: (proj: ProjectRecord) => void;
  handleOpenProjectArchives: (projectId: string) => Promise<void>;
  setProjectCreateOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setProjectQuickJumpOpen: React.Dispatch<React.SetStateAction<boolean>>;
  navHistory: Array<unknown>;
  navIndex: number;
  handleNavigateBack: () => void;
  handleNavigateForward: () => void;
  setCommandPaletteMode: React.Dispatch<React.SetStateAction<"all" | "files">>;
  setCommandPaletteOpen: React.Dispatch<React.SetStateAction<boolean>>;
  leftSearchOpen: boolean;
  setLeftSearchOpen: React.Dispatch<React.SetStateAction<boolean>>;
  leftSearchQuery: string;
  setLeftSearchQuery: React.Dispatch<React.SetStateAction<string>>;
  leftFilterMenuOpen: boolean;
  setLeftFilterMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  leftFilterSubmenu: "group" | "sort" | "show" | null;
  setLeftFilterSubmenu: React.Dispatch<React.SetStateAction<"group" | "sort" | "show" | null>>;
  leftGroupBy: "none" | "date" | "status";
  setLeftGroupBy: React.Dispatch<React.SetStateAction<"none" | "date" | "status">>;
  leftSortBy: "updated" | "created" | "name";
  setLeftSortBy: React.Dispatch<React.SetStateAction<"updated" | "created" | "name">>;
  leftSortDir: "asc" | "desc";
  setLeftSortDir: React.Dispatch<React.SetStateAction<"asc" | "desc">>;
  leftShowFilter: "all" | "attention" | "running" | "active_only";
  setLeftShowFilter: React.Dispatch<React.SetStateAction<"all" | "attention" | "running" | "active_only">>;
  isLeftFilterNonDefault: boolean;
  sidebarFilteredEpics: EpicGroup[];
  sidebarFilteredQuicks: QuickStandaloneSession[];
  totalEpicsCount?: number | undefined;
  totalQuicksCount?: number | undefined;
  getEpicStatusCategory: (ep: EpicGroup) => string;
  getQuickStatusCategory: (qs: QuickStandaloneSession) => string;
  renderSidebarEpicRow: (ep: EpicGroup, nested?: boolean) => React.ReactNode;
  renderSidebarQuickRow: (qs: QuickStandaloneSession, nested?: boolean) => React.ReactNode;
  handleCreateNewQuickSession: () => void;
  handleCreateNewEpic: () => void;
  workspaceRestoreNotice: React.ReactNode;
  compressedCapsules: CompressedSessionCapsuleItem[];
  archiveDrawerOpen: boolean;
  handleRunSmartArchiveSweep: () => void;
  displayName: string;
  toolchains: ToolchainStatus[];
  providerStatuses: ProviderAuthQuotaStatus[];
  setIsSettingsOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setSettingsTab: React.Dispatch<React.SetStateAction<SettingsTabId>>;
  chiaStatus: ChiaStatusResponse | null;
  chiaActivity: ChiaActivityState;
  onToggleResidentPause: () => void;
  onOpenAttentionQueue: () => void;
  onOpenChiaWorkspace?: ((tab?: ChiaWorkspaceTab) => void) | undefined;
  onOpenChiaSettings?: (() => void) | undefined;
  onOpenProviderLogin?: (() => void) | undefined;
  onRetryChiaEvaluate?: (() => void) | undefined;
}

// eslint-disable-next-line complexity -- 大規模既存左サイドバーコンポーネントのため段階的に分割予定
export const LeftSidebar = React.memo<LeftSidebarProps>((props) => {
  const {
    isLeftSidebarCollapsed,
    setIsLeftSidebarCollapsed,
    resizingPane,
    setResizingPane,
    leftSidebarWidth,
    setLeftSidebarWidth,
    isNativeDesktop,
    stateLoaded,
    bridgeConnected,
    centerMode,
    setCenterMode,
    selectedQuickId,
    setSelectedQuickId,
    setSelectedSubItemId,
    projectsPayload,
    activeSpace,
    spaceProjects,
    archivedProjects,
    otherRunningProjects,
    expandedProjectIds,
    setExpandedProjectIds,
    projectMenuOpenId,
    setProjectMenuOpenId,
    editingTitleTarget,
    editingTitleDraft,
    setEditingTitleDraft,
    startEditingTitle,
    commitEditingTitle,
    setEditingTitleTarget,
    spaceAddOpen,
    setSpaceAddOpen,
    spaceAddName,
    setSpaceAddName,
    spaceAddColor,
    setSpaceAddColor,
    handleCreateSpace,
    handleUpdateSpace,
    handleSwitchSpace,
    handleDeleteSpace,
    handleSwitchProject,
    handleQuickSessionInProject,
    handleUpdateProject,
    handleArchiveProject,
    handlePermanentDeleteProject,
    handleOpenProjectArchives,
    setProjectCreateOpen,
    setProjectQuickJumpOpen,
    navHistory,
    navIndex,
    handleNavigateBack,
    handleNavigateForward,
    setCommandPaletteMode,
    setCommandPaletteOpen,
    leftSearchOpen,
    setLeftSearchOpen,
    leftSearchQuery,
    setLeftSearchQuery,
    leftFilterMenuOpen,
    setLeftFilterMenuOpen,
    leftFilterSubmenu,
    setLeftFilterSubmenu,
    leftGroupBy,
    setLeftGroupBy,
    leftSortBy,
    setLeftSortBy,
    leftSortDir,
    setLeftSortDir,
    leftShowFilter,
    setLeftShowFilter,
    isLeftFilterNonDefault,
    sidebarFilteredEpics,
    sidebarFilteredQuicks,
    totalEpicsCount,
    totalQuicksCount,
    getEpicStatusCategory,
    getQuickStatusCategory,
    renderSidebarEpicRow,
    renderSidebarQuickRow,
    handleCreateNewQuickSession,
    handleCreateNewEpic,
    workspaceRestoreNotice,
    compressedCapsules,
    archiveDrawerOpen,
    handleRunSmartArchiveSweep,
    displayName,
    toolchains,
    providerStatuses,
    setIsSettingsOpen,
    setSettingsTab,
  } = props;
  const [editingSpaceId, setEditingSpaceId] = React.useState<string | null>(null);
  return (
    <>
      {!isLeftSidebarCollapsed && (
      <>
      <aside
        className={`left-sidebar ${
          resizingPane === "left" ? "resizing-now" : ""
        }`}
        style={{
          width: leftSidebarWidth,
          minWidth: leftSidebarWidth,
          maxWidth: leftSidebarWidth,
        }}
      >
        <div
          className="left-top-WindowBar"
          data-chiasma-drag-region="true"
          style={isNativeDesktop ? { paddingLeft: 68 } : undefined}
        >
          <div className="window-nav-icons" data-chiasma-drag-region="true">
            <span
              className="chiasma-brand-badge"
              data-chiasma-drag-region="true"
              title="Chiasma — Multi-Agent Panoramic Workspace & Self-Evolving Harness²"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 5,
                fontWeight: 700,
                fontSize: 12.5,
                letterSpacing: "-0.01em",
                color: "#f8fafc",
                marginRight: 4,
                userSelect: "none",
              }}
            >
              <IconChiasma />
              <span>Chiasma</span>
            </span>
            <button
              type="button"
              className="icon-btn-plain"
              title="左サイドバーを折りたたむ (⌘B)"
              onClick={() => setIsLeftSidebarCollapsed(true)}
            >
              <IconSidebarLeft />
            </button>
            <button
              type="button"
              className={`icon-btn-plain ${leftSearchOpen ? "active" : ""}`}
              title="左ペイン内を検索・フィルタ（圧縮済みカプセルも全文検索）"
              onClick={() => setLeftSearchOpen((v) => !v)}
            >
              <IconSearch />
            </button>
            <button
              type="button"
              className="icon-btn-plain window-history-button"
              disabled={navIndex <= 0}
              style={{ opacity: navIndex <= 0 ? 0.35 : 1 }}
              title="前の画面へ戻る"
              onClick={handleNavigateBack}
            >
              <IconArrowLeft />
            </button>
            <button
              type="button"
              className="icon-btn-plain window-history-button"
              disabled={navIndex >= navHistory.length - 1}
              style={{ opacity: navIndex >= navHistory.length - 1 ? 0.35 : 1 }}
              title="次の画面へ進む"
              onClick={handleNavigateForward}
            >
              <IconArrowRight />
            </button>
            <button
              type="button"
              className="icon-btn-plain"
              style={{ marginLeft: "auto", fontSize: 11, gap: 3, padding: "2px 6px" }}
              title="コマンドパレットを開く (⌘K)"
              onClick={() => {
                setCommandPaletteMode("all");
                setCommandPaletteOpen(true);
              }}
            >
              <IconCommand />
              <span>K</span>
            </button>
          </div>
        </div>

        <ChiaResidentPresence
          chiaStatus={props.chiaStatus}
          chiaActivity={props.chiaActivity}
          selected={centerMode === "chia"}
          onToggleResidentPause={props.onToggleResidentPause}
          onOpenAttentionQueue={props.onOpenAttentionQueue}
          onOpenChiaWorkspace={props.onOpenChiaWorkspace}
          onOpenChiaSettings={props.onOpenChiaSettings}
          onOpenProviderLogin={props.onOpenProviderLogin}
          onRetryChiaEvaluate={props.onRetryChiaEvaluate}
        />

        <div className="sidebar-space-header">
          <div className="sidebar-space-title-group">
            <span
              className="sidebar-space-accent-icon"
              style={{ color: activeSpace?.accentColor || "#60a5fa" }}
            >
              {activeSpace?.icon === "briefcase" ? (
                <IconBriefcase />
              ) : activeSpace?.icon === "sparkles" ? (
                <IconSparkles />
              ) : (
                <IconLayers />
              )}
            </span>
            <span className="sidebar-space-name">
              {activeSpace?.name || "仕事"}
            </span>
            <span className="sidebar-space-count">{spaceProjects.length}</span>
          </div>
          <div className="sidebar-header-actions">
            <button
              type="button"
              className="sidebar-header-icon-btn"
              title="プロジェクトをクイック切替 (⌘⇧J)"
              onClick={() => setProjectQuickJumpOpen(true)}
            >
              <IconCommand />
            </button>
            <button
              type="button"
              className={`sidebar-header-icon-btn ${
                leftFilterMenuOpen || isLeftFilterNonDefault ? "active" : ""
              }`}
              title="グループ化・並び替え・表示フィルタ"
              onClick={() => setLeftFilterMenuOpen((v) => !v)}
            >
              <IconSliders />
            </button>
            <button
              type="button"
              className="sidebar-header-icon-btn"
              title="新しいプロジェクトを作成"
              onClick={() => setProjectCreateOpen(true)}
            >
              <IconFolderPlus />
            </button>
          </div>
        </div>

        {/* Optional Quick Search Box in Left Sidebar */}
        {(leftSearchOpen || leftSearchQuery.trim() !== "") && (
          <div className="sidebar-search-wrap">
            <div className="sidebar-search-box">
              <span className="sidebar-search-icon">
                <IconSearch />
              </span>
              <input
                type="text"
                data-testid="sidebar-search-input"
                className="sidebar-search-input"
                placeholder="プロジェクト・セッションを検索"
                value={leftSearchQuery}
                onChange={(e) => setLeftSearchQuery(e.target.value)}
              />
              {leftSearchQuery && (
                <button
                  type="button"
                  data-testid="sidebar-search-clear"
                  className="sidebar-search-clear"
                  aria-label="検索語をクリア"
                  onClick={() => setLeftSearchQuery("")}
                >
                  <IconClose />
                </button>
              )}
            </div>
            <div className="sidebar-search-meta" data-testid="sidebar-search-meta">
              {leftSearchQuery.trim()
                ? `一致: プロジェクト ${
                    spaceProjects.filter((proj) => {
                      const q = leftSearchQuery.trim().toLowerCase();
                      if (proj.name.toLowerCase().includes(q)) return true;
                      if (proj.id === projectsPayload.activeProjectId) {
                        return sidebarFilteredEpics.length > 0 || sidebarFilteredQuicks.length > 0;
                      }
                      return false;
                    }).length
                  }/${spaceProjects.length} · Epic ${sidebarFilteredEpics.length}/${totalEpicsCount ?? sidebarFilteredEpics.length} · 単発 ${sidebarFilteredQuicks.length}/${totalQuicksCount ?? sidebarFilteredQuicks.length}`
                : "対象: プロジェクト・Epic・単発セッション"}
            </div>
          </div>
        )}

        {/* Filter Popover (triggered from Sliders button) */}
        <div className="sidebar-section-header-row" style={{ minHeight: 0, padding: 0, margin: 0 }}>
          <div className="sidebar-header-actions">
            {/* Codex-Style Popover Menu + Flyout Submenu */}
            {leftFilterMenuOpen && (
              <>
                <div
                  className="popover-click-backdrop"
                  onClick={() => setLeftFilterMenuOpen(false)}
                />
                <div
                  className="codex-filter-popover"
                  onClick={(e) => e.stopPropagation()}
                >
                  {/* Row 1: グループ化の基準 */}
                  <div
                    className={`codex-menu-item ${
                      leftFilterSubmenu === "group" ? "hovered" : ""
                    }`}
                    onMouseEnter={() => setLeftFilterSubmenu("group")}
                    onClick={() => setLeftFilterSubmenu("group")}
                  >
                    <span className="codex-menu-label">グループ化の基準</span>
                    <span className="codex-menu-value">
                      {leftGroupBy === "date"
                        ? "日付"
                        : leftGroupBy === "status"
                        ? "ステータス"
                        : "なし"}{" "}
                      <span className="codex-menu-arrow">
                        <IconChevronRight />
                      </span>
                    </span>

                    {leftFilterSubmenu === "group" && (
                      <div className="codex-filter-submenu">
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => {
                            setLeftGroupBy("date");
                            setLeftFilterMenuOpen(false);
                          }}
                        >
                          <span>日付</span>
                          {leftGroupBy === "date" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => {
                            setLeftGroupBy("status");
                            setLeftFilterMenuOpen(false);
                          }}
                        >
                          <span>ステータス</span>
                          {leftGroupBy === "status" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <div className="codex-menu-divider" />
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => {
                            setLeftGroupBy("none");
                            setLeftFilterMenuOpen(false);
                          }}
                        >
                          <span>なし</span>
                          {leftGroupBy === "none" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                      </div>
                    )}
                  </div>

                  {/* Row 2: 並び替え */}
                  <div
                    className={`codex-menu-item ${
                      leftFilterSubmenu === "sort" ? "hovered" : ""
                    }`}
                    onMouseEnter={() => setLeftFilterSubmenu("sort")}
                    onClick={() => setLeftFilterSubmenu("sort")}
                  >
                    <span className="codex-menu-label">並び替え</span>
                    <span className="codex-menu-value">
                      {leftSortBy === "updated"
                        ? "最終更新日"
                        : leftSortBy === "created"
                        ? "作成日"
                        : "名前"}{" "}
                      <span className="codex-menu-arrow">
                        <IconChevronRight />
                      </span>
                    </span>

                    {leftFilterSubmenu === "sort" && (
                      <div className="codex-filter-submenu">
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => setLeftSortBy("updated")}
                        >
                          <span>最終更新日</span>
                          {leftSortBy === "updated" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => setLeftSortBy("created")}
                        >
                          <span>作成日</span>
                          {leftSortBy === "created" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => setLeftSortBy("name")}
                        >
                          <span>名前</span>
                          {leftSortBy === "name" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <div className="codex-menu-divider" />
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => setLeftSortDir("desc")}
                        >
                          <span>降順</span>
                          {leftSortDir === "desc" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => setLeftSortDir("asc")}
                        >
                          <span>昇順</span>
                          {leftSortDir === "asc" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                      </div>
                    )}
                  </div>

                  {/* Row 3: 表示 (Status filter) */}
                  <div
                    className={`codex-menu-item ${
                      leftFilterSubmenu === "show" ? "hovered" : ""
                    }`}
                    onMouseEnter={() => setLeftFilterSubmenu("show")}
                    onClick={() => setLeftFilterSubmenu("show")}
                  >
                    <span className="codex-menu-label">表示</span>
                    <span className="codex-menu-value">
                      {leftShowFilter === "attention"
                        ? "要対応"
                        : leftShowFilter === "running"
                        ? "自走中"
                        : leftShowFilter === "active_only"
                        ? "未完了"
                        : "すべて"}{" "}
                      <span className="codex-menu-arrow">
                        <IconChevronRight />
                      </span>
                    </span>

                    {leftFilterSubmenu === "show" && (
                      <div className="codex-filter-submenu">
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => {
                            setLeftShowFilter("all");
                            setLeftFilterMenuOpen(false);
                          }}
                        >
                          <span>すべて</span>
                          {leftShowFilter === "all" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => {
                            setLeftShowFilter("attention");
                            setLeftFilterMenuOpen(false);
                          }}
                        >
                          <span>要対応・判断待ちのみ</span>
                          {leftShowFilter === "attention" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => {
                            setLeftShowFilter("running");
                            setLeftFilterMenuOpen(false);
                          }}
                        >
                          <span>自走中のみ</span>
                          {leftShowFilter === "running" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-submenu-item"
                          onClick={() => {
                            setLeftShowFilter("active_only");
                            setLeftFilterMenuOpen(false);
                          }}
                        >
                          <span>未完了のみ（完了を隠す）</span>
                          {leftShowFilter === "active_only" && (
                            <span className="codex-check"><IconCheck /></span>
                          )}
                        </button>
                      </div>
                    )}
                  </div>

                  <div className="codex-menu-divider" />

                  <button
                    type="button"
                    className="codex-menu-action"
                    onClick={() => {
                      setLeftGroupBy("none");
                      setLeftSortBy("created");
                      setLeftSortDir("desc");
                      setLeftShowFilter("all");
                      setLeftSearchQuery("");
                      setLeftFilterMenuOpen(false);
                    }}
                  >
                    デフォルトにリセット
                  </button>
                  <button
                    type="button"
                    className="codex-menu-action"
                    onClick={() => {
                      setLeftShowFilter("all");
                      setLeftSearchQuery("");
                      setLeftFilterMenuOpen(false);
                    }}
                  >
                    すべて表示
                  </button>
                </div>
              </>
            )}
          </div>
        </div>

        {/* Left Sidebar Project Tree (Always shows projects even when 0 sessions) */}
        <div className="sidebar-session-list scrollable">
          {spaceProjects.length === 0 ? (
            <div className="sidebar-empty-hint" style={{ padding: "12px 10px" }}>
              <div>このスペースにはまだプロジェクトがありません</div>
              <button
                type="button"
                className="sidebar-project-create-inline-btn"
                style={{ outline: "none", marginTop: 8 }}
                onClick={() => setProjectCreateOpen(true)}
              >
                <IconFolderPlus />
                <span>新規プロジェクト作成</span>
              </button>
            </div>
          ) : (() => {
            const visibleSpaceProjects = spaceProjects.filter((proj) => {
              const q = leftSearchQuery.trim().toLowerCase();
              if (!q) return true;
              if (proj.name.toLowerCase().includes(q)) return true;
              if (proj.id === projectsPayload.activeProjectId) {
                return sidebarFilteredEpics.length > 0 || sidebarFilteredQuicks.length > 0;
              }
              return false;
            });
            if (visibleSpaceProjects.length === 0) {
              return (
                <div
                  className="sidebar-search-empty"
                  data-testid="sidebar-search-empty"
                  role="status"
                >
                  <div className="sidebar-search-empty-title">
                    一致するプロジェクト・セッションはありません（0件）
                  </div>
                  <div className="sidebar-search-empty-desc">
                    検索対象: プロジェクト・Epic・単発セッション
                    {leftSearchQuery.trim() ? `（「${leftSearchQuery.trim()}」）` : ""}
                  </div>
                  <button
                    type="button"
                    data-testid="sidebar-search-empty-clear"
                    className="sidebar-project-create-inline-btn"
                    style={{ outline: "none", marginTop: 8 }}
                    onClick={() => {
                      setLeftSearchQuery("");
                      setLeftShowFilter("all");
                    }}
                  >
                    <span>条件をクリア</span>
                  </button>
                </div>
              );
            }
            return visibleSpaceProjects
              // eslint-disable-next-line complexity -- プロジェクト行の展開・メニュー・ステータスバッジ描画のため許容
              .map((proj) => {
                const isActiveProj = proj.id === projectsPayload.activeProjectId;
                const isExpanded =
                  expandedProjectIds[proj.id] ?? isActiveProj;
                const running = proj.runningCount ?? 0;
                const awaiting = proj.awaitingApprovalCount ?? 0;
                const archiveCount = isActiveProj
                  ? compressedCapsules.length
                  : proj.archivedItemCount;
                const isMenuOpen = projectMenuOpenId === proj.id;
                const isEditingThisProject =
                  editingTitleTarget?.surface === "sidebar" &&
                  editingTitleTarget.kind === "project" &&
                  editingTitleTarget.id === proj.id;

                return (
                  <div
                    key={proj.id}
                    className={`sidebar-project-group ${
                      isActiveProj ? "active" : ""
                    }`}
                  >
                    <div
                      className={`sidebar-project-row ${
                        isActiveProj ? "active" : ""
                      }`}
                      onClick={() => {
                        if (isEditingThisProject) return;
                        if (isActiveProj) {
                          setExpandedProjectIds((prev) => ({
                            ...prev,
                            [proj.id]: !isExpanded,
                          }));
                        } else {
                          void handleSwitchProject(proj.id);
                        }
                      }}
                    >
                      <span
                        className="sidebar-project-chevron"
                        onClick={(e) => {
                          e.stopPropagation();
                          setExpandedProjectIds((prev) => ({
                            ...prev,
                            [proj.id]: !isExpanded,
                          }));
                        }}
                      >
                        {isExpanded ? <IconChevronDown /> : <IconChevronRight />}
                      </span>
                      <span
                        className={`sidebar-project-icon ${
                          awaiting > 0
                            ? "attention"
                            : running > 0
                            ? "running"
                            : isActiveProj
                            ? "active"
                            : ""
                        }`}
                        title={
                          proj.primaryRepoPath
                            ? `リポジトリ: ${proj.primaryRepoPath}`
                            : "フォルダ未指定プロジェクト"
                        }
                      >
                        {proj.primaryRepoPath ? <IconProjectRepo /> : <IconFolder />}
                      </span>
                      {isEditingThisProject ? (
                        <input
                          type="text"
                          className="inline-title-edit-input sidebar-project-rename-input"
                          value={editingTitleDraft}
                          autoFocus
                          onFocus={(e) => e.currentTarget.select()}
                          onClick={(e) => e.stopPropagation()}
                          onDoubleClick={(e) => e.stopPropagation()}
                          onChange={(e) => setEditingTitleDraft(e.target.value)}
                          onBlur={commitEditingTitle}
                          onKeyDown={(e) => {
                            if (isImeComposingEvent(e)) return;
                            if (e.key === "Enter") {
                              e.preventDefault();
                              commitEditingTitle();
                            }
                            if (e.key === "Escape") {
                              e.preventDefault();
                              setEditingTitleTarget(null);
                            }
                          }}
                        />
                      ) : (
                        <span
                          className="sidebar-project-name"
                          title={`${proj.name}${
                            proj.primaryRepoPath
                              ? ` (${proj.primaryRepoPath})`
                              : ""
                          } — ダブルクリックで名前変更`}
                          onDoubleClick={(e) =>
                            startEditingTitle(
                              {
                                kind: "project",
                                id: proj.id,
                                surface: "sidebar",
                              },
                              proj.name,
                              e
                            )
                          }
                        >
                          {proj.name}
                        </span>
                      )}
                      {!isActiveProj &&
                        proj.activeEpicCount + proj.activeSessionCount > 0 && (
                          <span
                            className="sidebar-project-count-pill"
                            title={`Epic ${proj.activeEpicCount} / セッション ${proj.activeSessionCount}`}
                          >
                            {proj.activeEpicCount + proj.activeSessionCount}
                          </span>
                        )}
                      {proj.pinned && (
                        <span className="sidebar-project-pin" title="ピン留め">
                          <IconPin />
                        </span>
                      )}
                      {!isActiveProj && awaiting > 0 && (
                        <span className="project-status-badge attention">
                          {awaiting}
                        </span>
                      )}
                      {!isActiveProj && running > 0 && (
                        <span className="project-status-badge running">
                          {running}
                        </span>
                      )}
                      {!isEditingThisProject && (
                      <div
                        className="sidebar-project-actions"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <button
                          type="button"
                          className="sidebar-project-action-btn hover-only"
                          style={{ outline: "none" }}
                          title="プロジェクト名を変更"
                          aria-label={`${proj.name} の名前を変更`}
                          onClick={(e) =>
                            startEditingTitle(
                              {
                                kind: "project",
                                id: proj.id,
                                surface: "sidebar",
                              },
                              proj.name,
                              e
                            )
                          }
                        >
                          <IconEdit />
                        </button>
                        <button
                          type="button"
                          className="sidebar-project-action-btn always-visible"
                          style={{ outline: "none" }}
                          title={`${proj.name} に新しいセッションを作成`}
                          aria-label={`${proj.name} に新しいセッションを作成`}
                          onClick={() => handleQuickSessionInProject(proj.id)}
                        >
                          <IconPlus />
                        </button>
                        <button
                          type="button"
                          className={`sidebar-project-action-btn ${
                            archiveCount > 0 ? "has-badge" : ""
                          }`}
                          style={{ outline: "none" }}
                          title={`${proj.name} のアーカイブから復元`}
                          aria-label={`${proj.name} のアーカイブから復元`}
                          onClick={() => void handleOpenProjectArchives(proj.id)}
                        >
                          <IconRestore />
                        </button>
                        <div className="project-hub-popover-anchor">
                          <button
                            type="button"
                            className="sidebar-project-action-btn"
                            style={{ outline: "none" }}
                            title="プロジェクト操作"
                            aria-label={`${proj.name} の操作メニュー`}
                            onClick={() =>
                              setProjectMenuOpenId((prev) =>
                                prev === proj.id ? null : proj.id
                              )
                            }
                          >
                            <IconMoreHorizontal />
                          </button>
                          {isMenuOpen && (
                            <>
                              <div
                                className="popover-click-backdrop"
                                onClick={() => setProjectMenuOpenId(null)}
                              />
                              <div
                                className="codex-inline-popover sidebar-project-popover"
                                onClick={(e) => e.stopPropagation()}
                              >
                                <button
                                  type="button"
                                  className="codex-submenu-item"
                                  style={{ outline: "none" }}
                                  onClick={(e) => {
                                    setProjectMenuOpenId(null);
                                    startEditingTitle(
                                      {
                                        kind: "project",
                                        id: proj.id,
                                        surface: "sidebar",
                                      },
                                      proj.name,
                                      e
                                    );
                                  }}
                                >
                                  <span>名前を変更</span>
                                </button>
                                <button
                                  type="button"
                                  className="codex-submenu-item"
                                  style={{ outline: "none" }}
                                  onClick={() => {
                                    setProjectMenuOpenId(null);
                                    void handleSwitchProject(proj.id, "project_hub");
                                  }}
                                >
                                  <span>概要・ナレッジ</span>
                                </button>
                                <button
                                  type="button"
                                  className="codex-submenu-item"
                                  style={{ outline: "none" }}
                                  onClick={() => {
                                    setProjectMenuOpenId(null);
                                    if (isActiveProj) {
                                      handleCreateNewEpic();
                                    } else {
                                      void handleSwitchProject(proj.id);
                                    }
                                  }}
                                >
                                  <span>新しいEpicを作成</span>
                                </button>
                                <button
                                  type="button"
                                  className="codex-submenu-item"
                                  style={{ outline: "none" }}
                                  onClick={() => {
                                    setProjectMenuOpenId(null);
                                    void handleOpenProjectArchives(proj.id);
                                  }}
                                >
                                  <span>アーカイブから復元 ({archiveCount})</span>
                                </button>
                                <button
                                  type="button"
                                  className="codex-submenu-item"
                                  style={{ outline: "none" }}
                                  onClick={() => {
                                    setProjectMenuOpenId(null);
                                    void handleUpdateProject({
                                      id: proj.id,
                                      pinned: !proj.pinned,
                                    });
                                  }}
                                >
                                  <span>
                                    {proj.pinned ? "ピン留め解除" : "ピン留め"}
                                  </span>
                                </button>
                                {projectsPayload.spaces.length > 1 && (
                                  <>
                                    <div className="codex-menu-divider" />
                                    {projectsPayload.spaces
                                      .filter((s) => s.id !== proj.spaceId)
                                      .map((sp) => (
                                        <button
                                          key={sp.id}
                                          type="button"
                                          className="codex-submenu-item"
                                          style={{ outline: "none" }}
                                          onClick={() => {
                                            setProjectMenuOpenId(null);
                                            void handleUpdateProject({
                                              id: proj.id,
                                              spaceId: sp.id,
                                            });
                                          }}
                                        >
                                          <span>「{sp.name}」へ移動</span>
                                        </button>
                                      ))}
                                  </>
                                )}
                                <div className="codex-menu-divider" />
                                <button
                                  type="button"
                                  className="codex-submenu-item danger"
                                  style={{ outline: "none" }}
                                  onClick={() => {
                                    setProjectMenuOpenId(null);
                                    void handleArchiveProject(proj.id);
                                  }}
                                >
                                  <span>プロジェクトをアーカイブ</span>
                                </button>
                                {projectsPayload.projects.length > 1 && (
                                  <button
                                    type="button"
                                    className="codex-submenu-item danger"
                                    style={{ outline: "none" }}
                                    onClick={() => {
                                      setProjectMenuOpenId(null);
                                      handlePermanentDeleteProject(proj);
                                    }}
                                  >
                                    <span>リストから削除</span>
                                  </button>
                                )}
                              </div>
                            </>
                          )}
                        </div>
                      </div>
                      )}
                    </div>

                    {isExpanded && (
                      <div
                        className="sidebar-project-body"
                        style={{
                          borderLeftColor: `${proj.accentColor || "#60a5fa"}44`,
                        }}
                      >
                        {!isActiveProj ? (
                          <div className="sidebar-project-inactive-actions">
                            <button
                              type="button"
                              className="sidebar-project-mini-btn"
                              style={{ outline: "none" }}
                              onClick={() => handleQuickSessionInProject(proj.id)}
                            >
                              <IconPlus />
                              <span>新規</span>
                            </button>
                            <button
                              type="button"
                              className="sidebar-project-mini-btn"
                              style={{ outline: "none" }}
                              onClick={() =>
                                void handleOpenProjectArchives(proj.id)
                              }
                            >
                              <IconRestore />
                              <span>復元 ({proj.archivedItemCount})</span>
                            </button>
                            <button
                              type="button"
                              className="sidebar-project-mini-btn"
                              style={{ outline: "none" }}
                              onClick={() =>
                                void handleSwitchProject(proj.id, "project_hub")
                              }
                            >
                              <IconBookOpen />
                              <span>概要</span>
                            </button>
                          </div>
                        ) : (
                          <>
                            <div className="sidebar-project-nav-strip">
                              <button
                                type="button"
                                className={`sidebar-project-nav-btn ${
                                  !selectedQuickId && centerMode === "all_epics"
                                    ? "selected"
                                    : ""
                                }`}
                                style={{ outline: "none" }}
                                onClick={() => {
                                  setSelectedQuickId(null);
                                  setSelectedSubItemId(null);
                                  setCenterMode("all_epics");
                                }}
                              >
                                <IconBoard />
                                <span>全Epicボード</span>
                              </button>
                              <button
                                type="button"
                                className={`sidebar-project-nav-btn ${
                                  !selectedQuickId && centerMode === "project_hub"
                                    ? "selected"
                                    : ""
                                }`}
                                style={{ outline: "none" }}
                                onClick={() => {
                                  setSelectedQuickId(null);
                                  setSelectedSubItemId(null);
                                  setCenterMode("project_hub");
                                }}
                              >
                                <IconBookOpen />
                                <span>概要・ナレッジ</span>
                              </button>
                              <button
                                type="button"
                                className={`sidebar-project-nav-btn ${
                                  !selectedQuickId && centerMode === "github_issues"
                                    ? "selected"
                                    : ""
                                }`}
                                style={{ outline: "none" }}
                                onClick={() => {
                                  setSelectedQuickId(null);
                                  setSelectedSubItemId(null);
                                  setCenterMode("github_issues");
                                }}
                              >
                                <IconIssue />
                                <span>Issues / PRs</span>
                              </button>
                              <button
                                type="button"
                                className={`sidebar-project-nav-btn ${
                                  !selectedQuickId && centerMode === "attention_queue"
                                    ? "selected"
                                    : ""
                                }`}
                                style={{ outline: "none" }}
                                onClick={props.onOpenAttentionQueue}
                              >
                                <IconLayers />
                                <span>要対応</span>
                                {(props.attentionQueueCount ?? 0) > 0 && (
                                  <span className="sidebar-nav-badge">
                                    {props.attentionQueueCount}
                                  </span>
                                )}
                              </button>
                            </div>

                            {!stateLoaded && workspaceRestoreNotice}
                            {stateLoaded &&
                              leftGroupBy !== "none" &&
                              sidebarFilteredEpics.length === 0 &&
                              sidebarFilteredQuicks.length === 0 && (
                                <div className="sidebar-empty-hint">
                                  セッションなし
                                </div>
                              )}
                            {stateLoaded &&
                              (leftGroupBy === "none" ? (
                                (() => {
                                  const pinnedQuicks =
                                    sidebarFilteredQuicks.filter((q) => q.pinned);
                                  const todayQuicks =
                                    sidebarFilteredQuicks.filter((q) => !q.pinned);
                                  const hasCompletedToday = todayQuicks.some(
                                    (q) => getQuickStatusCategory(q) === "done"
                                  );
                                  return (
                                    <>
                                      {sidebarFilteredEpics.length > 0 ||
                                      pinnedQuicks.length > 0 ? (
                                        <>
                                          {sidebarFilteredEpics.map((ep) =>
                                            renderSidebarEpicRow(ep)
                                          )}
                                          {pinnedQuicks.map((qs) =>
                                            renderSidebarQuickRow(qs)
                                          )}
                                          <div className="sidebar-arc-divider" />
                                        </>
                                      ) : null}

                                      <div className="sidebar-section-header-row sub-section-row">
                                        <span className="sidebar-group-label">
                                          単発セッション
                                        </span>
                                        <div className="sidebar-header-actions">
                                          {hasCompletedToday && (
                                            <button
                                              type="button"
                                              className="sidebar-header-icon-btn"
                                              style={{
                                                fontSize: 10,
                                                padding: "1px 6px",
                                                width: "auto",
                                              }}
                                              title="完了した単発セッションをアーカイブへ整理"
                                              onClick={handleRunSmartArchiveSweep}
                                            >
                                              整理
                                            </button>
                                          )}
                                          <button
                                            type="button"
                                            className="sidebar-header-icon-btn"
                                            title="新しい単発セッションを作成"
                                            onClick={handleCreateNewQuickSession}
                                          >
                                            <IconPlus />
                                          </button>
                                        </div>
                                      </div>
                                      {todayQuicks.length === 0 &&
                                      sidebarFilteredEpics.length === 0 &&
                                      pinnedQuicks.length === 0 ? (
                                        <div className="sidebar-empty-hint">
                                          セッションなし
                                        </div>
                                      ) : (
                                        todayQuicks.map((qs) =>
                                          renderSidebarQuickRow(qs)
                                        )
                                      )}
                                    </>
                                  );
                                })()
                              ) : leftGroupBy === "date" ? (
                                (["今日", "昨日", "今週"] as const).map(
                                  (dGroup) => {
                                    const gEpics = sidebarFilteredEpics.filter(
                                      (ep) => (ep.dateGroup ?? "今日") === dGroup
                                    );
                                    const gQuicks =
                                      sidebarFilteredQuicks.filter(
                                        (qs) =>
                                          (qs.dateGroup ?? "今日") === dGroup
                                      );
                                    if (
                                      gEpics.length === 0 &&
                                      gQuicks.length === 0
                                    )
                                      return null;
                                    return (
                                      <div
                                        key={dGroup}
                                        className="sidebar-dynamic-group"
                                      >
                                        <div className="sidebar-sub-group-title">
                                          {dGroup}
                                        </div>
                                        {gEpics.map((ep) =>
                                          renderSidebarEpicRow(ep)
                                        )}
                                        {gQuicks.map((qs) =>
                                          renderSidebarQuickRow(qs)
                                        )}
                                      </div>
                                    );
                                  }
                                )
                              ) : (
                                (
                                  [
                                    {
                                      key: "attention",
                                      label: "要対応・判断待ち",
                                    },
                                    { key: "running", label: "自走中" },
                                    {
                                      key: "review_or_todo",
                                      label: "レビュー可・未着手",
                                    },
                                    { key: "done", label: "完了" },
                                  ] as const
                                ).map((sGroup) => {
                                  const gEpics = sidebarFilteredEpics.filter(
                                    (ep) =>
                                      getEpicStatusCategory(ep) === sGroup.key
                                  );
                                  const gQuicks = sidebarFilteredQuicks.filter(
                                    (qs) => getQuickStatusCategory(qs) === sGroup.key
                                  );
                                  if (
                                    gEpics.length === 0 &&
                                    gQuicks.length === 0
                                  )
                                    return null;
                                  return (
                                    <div
                                      key={sGroup.key}
                                      className="sidebar-dynamic-group"
                                    >
                                      <div className="sidebar-sub-group-title">
                                        {sGroup.label}
                                      </div>
                                      {gEpics.map((ep) =>
                                        renderSidebarEpicRow(ep)
                                      )}
                                      {gQuicks.map((qs) =>
                                        renderSidebarQuickRow(qs)
                                      )}
                                    </div>
                                  );
                                })
                              ))}

                            {compressedCapsules.length > 0 && (
                              <button
                                type="button"
                                className="sidebar-project-restore-inline"
                                style={{ outline: "none" }}
                                onClick={() =>
                                  void handleOpenProjectArchives(proj.id)
                                }
                              >
                                <IconRestore />
                                <span>
                                  アーカイブから復元 (
                                  {compressedCapsules.length})
                                </span>
                              </button>
                            )}
                          </>
                        )}
                      </div>
                    )}
                  </div>
                );
              });
          })()}

          {otherRunningProjects.length > 0 && (
            <div className="sidebar-bg-projects-section">
              <div className="sidebar-sub-group-title">
                稼働中の他プロジェクト
              </div>
              {otherRunningProjects.map((proj) => {
                const sp = projectsPayload.spaces.find(
                  (s) => s.id === proj.spaceId
                );
                const awaiting = proj.awaitingApprovalCount ?? 0;
                const running = proj.runningCount ?? 0;
                return (
                  <button
                    key={`bg-${proj.id}`}
                    type="button"
                    className="sidebar-bg-project-row"
                    style={{ outline: "none" }}
                    onClick={() => void handleSwitchProject(proj.id)}
                  >
                    <span
                      className={`sidebar-project-icon ${
                        awaiting > 0 ? "attention" : "running"
                      }`}
                    >
                      {proj.primaryRepoPath ? <IconProjectRepo /> : <IconFolder />}
                    </span>
                    <span className="sidebar-bg-project-name">{proj.name}</span>
                    {sp && (
                      <span className="sidebar-bg-project-space">
                        {sp.name}
                      </span>
                    )}
                    <span
                      className={`project-status-badge ${
                        awaiting > 0 ? "attention" : "running"
                      }`}
                    >
                      {awaiting > 0 ? `要判断 ${awaiting}` : `自走 ${running}`}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <button
          type="button"
          className={`sidebar-archive-trigger ${archiveDrawerOpen ? "active" : ""}`}
          style={{ outline: "none" }}
          onClick={() =>
            void handleOpenProjectArchives(projectsPayload.activeProjectId)
          }
          aria-expanded={archiveDrawerOpen}
        >
          <IconArchive />
          <span>アーカイブ</span>
          {compressedCapsules.length + archivedProjects.length > 0 && (
            <span className="sidebar-archive-count">
              {compressedCapsules.length + archivedProjects.length}
            </span>
          )}
        </button>

        {/* Arc-Style Bottom Space Switcher Bar */}
        <div className="sidebar-space-bar">
          <div className="sidebar-space-pills">
            {[...projectsPayload.spaces]
              .sort((a, b) => a.sortOrder - b.sortOrder)
              .map((sp) => {
                const isActive = sp.id === projectsPayload.activeSpaceId;
                const bgRunning = (sp.runningCount ?? 0) > 0;
                const bgAwaiting = (sp.awaitingApprovalCount ?? 0) > 0;
                return (
                  <button
                    key={sp.id}
                    type="button"
                    className={`sidebar-space-pill ${isActive ? "active" : ""}`}
                    style={{ outline: "none" }}
                    onClick={() => void handleSwitchSpace(sp.id)}
                    onDoubleClick={() => {
                      setEditingSpaceId(sp.id);
                      setSpaceAddName(sp.name);
                      setSpaceAddColor(sp.accentColor || "#34d399");
                      setSpaceAddOpen(true);
                    }}
                    onContextMenu={(e) => {
                      if (sp.id === "work" || sp.id === "personal") return;
                      e.preventDefault();
                      void handleDeleteSpace(sp.id);
                    }}
                    title={
                      sp.id === "work" || sp.id === "personal"
                        ? `${sp.name} スペース（ダブルクリックで編集）`
                        : `${sp.name} スペース（ダブルクリックで編集・右クリックで削除）`
                    }
                  >
                    <span className="sidebar-space-pill-icon">
                      {sp.icon === "briefcase" ? (
                        <IconBriefcase />
                      ) : sp.icon === "sparkles" ? (
                        <IconSparkles />
                      ) : (
                        <IconLayers />
                      )}
                    </span>
                    <span className="sidebar-space-pill-label">{sp.name}</span>
                    {!isActive && (bgAwaiting || bgRunning) && (
                      <span
                        className="sidebar-space-bg-dot"
                        style={{
                          background: bgAwaiting ? "#f59e0b" : "#22c55e",
                        }}
                      />
                    )}
                  </button>
                );
              })}
          </div>
          <div className="project-hub-popover-anchor">
            <button
              type="button"
              className="sidebar-space-add-btn"
              style={{ outline: "none" }}
              title="新しいスペースを追加"
              aria-label="新しいスペースを追加"
              onClick={() => {
                setEditingSpaceId(null);
                setSpaceAddName("");
                setSpaceAddOpen((v) => !v);
              }}
            >
              <IconPlus />
            </button>
            {spaceAddOpen && (
              <>
                <div
                  className="popover-click-backdrop"
                  onClick={() => {
                    setEditingSpaceId(null);
                    setSpaceAddOpen(false);
                  }}
                />
                <div
                  className="codex-inline-popover sidebar-space-add-popover"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="codex-popover-section-label">
                    {editingSpaceId ? "スペースを編集" : "スペースを追加"}
                  </div>
                  <input
                    type="text"
                    className="project-modal-input"
                    placeholder="スペース名"
                    value={spaceAddName}
                    onChange={(e) => setSpaceAddName(e.target.value)}
                    onKeyDown={(e) => {
                      if (isImeComposingEvent(e)) return;
                      if (e.key === "Enter" && spaceAddName.trim()) {
                        e.preventDefault();
                        if (editingSpaceId) {
                          void handleUpdateSpace(editingSpaceId, spaceAddName, spaceAddColor);
                          setEditingSpaceId(null);
                        } else {
                          void handleCreateSpace(spaceAddName, spaceAddColor);
                        }
                      }
                    }}
                    style={{ outline: "none", marginBottom: 8 }}
                    autoFocus
                  />
                  <div className="sidebar-space-color-row">
                    {["#60a5fa", "#a78bfa", "#34d399", "#f59e0b", "#f472b6"].map(
                      (col) => (
                        <button
                          key={col}
                          type="button"
                          className={`sidebar-space-color-btn ${
                            spaceAddColor === col ? "active" : ""
                          }`}
                          style={{ background: col, outline: "none" }}
                          onClick={() => setSpaceAddColor(col)}
                        />
                      )
                    )}
                    <button
                      type="button"
                      className="project-hub-save-btn"
                      style={{ outline: "none", marginLeft: "auto" }}
                      disabled={!spaceAddName.trim()}
                      onClick={() => {
                        if (editingSpaceId) {
                          void handleUpdateSpace(editingSpaceId, spaceAddName, spaceAddColor);
                          setEditingSpaceId(null);
                        } else {
                          void handleCreateSpace(spaceAddName, spaceAddColor);
                        }
                      }}
                    >
                      {editingSpaceId ? "保存" : "追加"}
                    </button>
                  </div>
                </div>
              </>
            )}
          </div>
        </div>

        <div className="left-sidebar-footer-stack">
          <div
            className="left-sidebar-footer clickable-repo-footer"
            onClick={() => {
              setSettingsTab("general");
              setIsSettingsOpen(true);
            }}
            title="設定を開く (⌘,)"
          >
            <div className="user-avatar">
              {(displayName || "U").slice(0, 1).toUpperCase()}
            </div>
            <div className="user-info">
              <span className="user-name">{displayName}</span>
              <span className="bridge-state">
                <IconSettings /> 設定
                {stateLoaded && (bridgeConnected
                  ? ` · ${toolchains.filter((t) => t.available).length} CLIs`
                  : " · Offline")}
              </span>
            </div>
          </div>
          {providerStatuses.length > 0 && (() => {
            const nowSec = Math.floor(Date.now() / 1000);
            const loggedInCount = providerStatuses.filter((p) => p.logged_in).length;
            const availableCount = providerStatuses.filter((p) => p.available).length;
            const cooldownCount = providerStatuses.filter(
              (p) =>
                p.status_level === "cooldown" ||
                (typeof p.cooldown_until_epoch === "number" &&
                  p.cooldown_until_epoch > nowSec)
            ).length;
            const statusClass =
              loggedInCount > 0 && cooldownCount === 0 ? "ok" : "warn";
            const summaryText =
              loggedInCount > 0
                ? `${loggedInCount}/${providerStatuses.length} プロバイダー稼働中${
                    cooldownCount > 0 ? ` · 制限中 ${cooldownCount}` : ""
                  }`
                : availableCount > 0
                ? `CLI 検出済 (${availableCount}) · 設定で認証`
                : "CLI 未検出 · 設定を確認";
            return (
              <button
                type="button"
                className={`footer-cli-status-row ${statusClass}`}
                aria-label="プロバイダー接続・残量サマリ"
                title={providerStatuses
                  .map((p) => `${p.display_name}: ${p.usage_summary}`)
                  .join("\n")}
                onClick={() => {
                  setSettingsTab("agents");
                  setIsSettingsOpen(true);
                }}
              >
                <span
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 6,
                    minWidth: 0,
                  }}
                >
                  <span className="provider-mini-dot" />
                  <span
                    style={{
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                      whiteSpace: "nowrap",
                    }}
                  >
                    {summaryText}
                  </span>
                </span>
              </button>
            );
          })()}
        </div>
      </aside>
      <div
        className={`pane-resizer left-resizer ${
          resizingPane === "left" ? "dragging" : ""
        }`}
        onPointerDown={(e) => {
          e.preventDefault();
          setResizingPane("left");
        }}
        onDoubleClick={() => {
          setLeftSidebarWidth(255);
          try {
            localStorage.removeItem("chiasma-left-width");
            localStorage.removeItem("agent-kanban-left-width");
          } catch { /* ignore storage error */ }
        }}
        title="ドラッグして左パネル幅を調整（ダブルクリックで既定幅にリセット）"
      />
      </>
      )}
    </>
  );
});
