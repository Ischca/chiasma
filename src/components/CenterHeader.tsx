import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import type {
  CenterMode,
  EpicGroup,
  EpicSubItem,
  LinkedGitHubIssue,
  LinkedPrInfo,
  PastedImageAttachment,
  ProjectRecord,
  QuickStandaloneSession,
  RightDockTab,
  WorkStage,
  WorkspaceInfo,
} from "../types/kanban";
import {
  EXTERNAL_EDITOR_STORAGE_KEY,
  EXTERNAL_IDE_OPTIONS,
  EXTERNAL_TERMINAL_FOLDER_OPTIONS,
  type ExternalEditorApp,
} from "../lib/externalEditors";
import { AppUpdateBanner } from "./AppUpdateBanner";
import {
  IconArrowLeft,
  IconBoard,
  IconBolt,
  IconBranch,
  IconCheck,
  IconChevronDown,
  IconChiasma,
  IconClose,
  IconCodeSession,
  IconCopy,
  IconEdit,
  IconEpic,
  IconExternalIde,
  IconIssue,
  IconSidebarLeft,
  IconSidebarRight,
  IconSubTree,
} from "./Icons";
import { StandaloneIssuePickerPopover } from "./ComposerIssuePicker";

export type EditingTitleTargetType = {
  kind: "project" | "epic" | "sub_item" | "quick";
  id: string;
  epicId?: string | undefined;
  surface?: "sidebar" | "main" | undefined;
} | null;

export interface CenterHeaderProps {
  isLeftSidebarCollapsed: boolean;
  setIsLeftSidebarCollapsed: React.Dispatch<React.SetStateAction<boolean>>;
  isNativeDesktop: boolean;
  stateLoaded: boolean;
  centerMode: CenterMode;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  selectedQuickId: string | null;
  selectedSubItemId: string | null;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  activeEpicId: string;
  setActiveEpicId: React.Dispatch<React.SetStateAction<string>>;
  activeEpic: EpicGroup | null | undefined;
  epics: EpicGroup[];
  activeQuickSession: QuickStandaloneSession | null | undefined;
  focusedSubItem: EpicSubItem | null | undefined;
  activeProject: ProjectRecord | null | undefined;
  workspaceInfo: WorkspaceInfo;
  currentWorktreeBranch: string;
  currentWorktreePath: string;
  totalSessionsCount: number;
  overviewLayout: "tiles" | "grouped_list";
  setOverviewLayout: React.Dispatch<React.SetStateAction<"tiles" | "grouped_list">>;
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
  preferredExternalEditor: ExternalEditorApp;
  setPreferredExternalEditor: React.Dispatch<React.SetStateAction<ExternalEditorApp>>;
  headerIdeMenuOpen: boolean;
  setHeaderIdeMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  handleOpenInExternalApp: (app: ExternalEditorApp, targetPath?: string, label?: string) => void;
  isRightSideOpen: boolean;
  setIsRightSideOpen: React.Dispatch<React.SetStateAction<boolean>>;
  rightTabs: RightDockTab[];
  activeRightTabId: string;
  openOrActivateRightTab: (
    kind: RightDockTab["kind"],
    opts?: { title?: string; url?: string; filePath?: string; forceNew?: boolean }
  ) => void;
  handleLoadRightChangesDiff: (worktreePath?: string, branch?: string) => Promise<void>;
  hotReloadNotice: { kind: string; message: string; timestamp: number; pid?: number | undefined } | null;
  setHotReloadNotice: React.Dispatch<
    React.SetStateAction<{ kind: string; message: string; timestamp: number; pid?: number | undefined } | null>
  >;
  toastMessage: string | null;
  toastAction: { label: string; onClick: () => void } | null;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
  draftSessionConfig: {
    targetEpicId: string | null;
    targetStage: WorkStage;
    worktreeMode: "current_branch" | "isolated_worktree";
  };
  onFlushWorkspaceSave: () => Promise<boolean>;
  promptInput: string;
  pastedImages: PastedImageAttachment[];
  attachedContextItems: unknown[];
  onLinkIssueToCurrentSession?: ((issue: LinkedGitHubIssue) => void) | undefined;
  onUnlinkIssueFromCurrentSession?: (() => void) | undefined;
}

function formatPrChipState(pr: LinkedPrInfo): string {
  if (pr.isDraft) return "Draft";
  const upper = pr.state.toUpperCase();
  if (upper === "MERGED") return "Merged";
  if (upper === "CLOSED") return "Closed";
  return "Open";
}

const SessionHeaderGitHubChips: React.FC<{
  repoPath: string;
  issueNumber?: number | undefined;
  issueUrl?: string | undefined;
  linkedPr?: LinkedPrInfo | undefined;
  onLinkIssue?: ((issue: LinkedGitHubIssue) => void) | undefined;
  onUnlinkIssue?: (() => void) | undefined;
}> = (props) => {
  const [pickerOpen, setPickerOpen] = React.useState(false);

  return (
    <>
      {props.linkedPr && (
        <a
          href={props.linkedPr.url || "#"}
          target="_blank"
          rel="noopener noreferrer"
          className="codex-meta-tag is-interactive center-header-pr-chip"
          title={`PR #${props.linkedPr.number} を GitHub で開く`}
          onClick={(e) => {
            if (!props.linkedPr?.url) e.preventDefault();
          }}
        >
          <span>
            PR #{props.linkedPr.number} ({formatPrChipState(props.linkedPr)})
          </span>
        </a>
      )}
      {props.onLinkIssue && (
        <StandaloneIssuePickerPopover
          repoPath={props.repoPath}
          isOpen={pickerOpen}
          onToggle={() => setPickerOpen((prev) => !prev)}
          onClose={() => setPickerOpen(false)}
          linkedIssueNumber={props.issueNumber}
          onSelectIssue={props.onLinkIssue}
          onClearIssue={props.issueNumber ? props.onUnlinkIssue : undefined}
          label={props.issueNumber ? `#${props.issueNumber}` : "Issue紐づけ"}
          title={
            props.issueNumber
              ? `Issue #${props.issueNumber} を変更・解除`
              : "GitHub Issue を紐づけ"
          }
          buttonClassName="codex-meta-tag is-interactive"
          popoverClassName="codex-inline-popover codex-issue-popover drop-down align-right"
        />
      )}
      {!props.onLinkIssue && props.issueNumber && (
        <a
          href={props.issueUrl || "#"}
          target="_blank"
          rel="noopener noreferrer"
          className="codex-meta-tag is-interactive"
          title={`Issue #${props.issueNumber} を GitHub で開く`}
        >
          <IconIssue />
          <span>#{props.issueNumber}</span>
        </a>
      )}
    </>
  );
};

function isHotReloadBridge(
  value: unknown
): value is { postMessage: (msg: Record<string, unknown>) => void } {
  return (
    typeof value === "object" &&
    value !== null &&
    "postMessage" in value &&
    typeof value.postMessage === "function"
  );
}

function triggerNativeHotReload(): void {
  if (!("webkit" in window)) return;
  const webkit: unknown = window.webkit;
  if (typeof webkit !== "object" || webkit === null || !("messageHandlers" in webkit)) return;
  const handlers: unknown = webkit.messageHandlers;
  if (typeof handlers !== "object" || handlers === null || !("agentKanbanNativeBrowser" in handlers)) return;
  const bridge: unknown = handlers.agentKanbanNativeBrowser;
  if (isHotReloadBridge(bridge)) {
    bridge.postMessage({ action: "triggerHotReload", target: "all" });
  }
}

// eslint-disable-next-line complexity -- 大規模既存ヘッダーコンポーネントのため段階的に分割予定
export const CenterHeader = React.memo<CenterHeaderProps>((props) => {
  const {
    isLeftSidebarCollapsed,
    setIsLeftSidebarCollapsed,
    isNativeDesktop,
    stateLoaded,
    centerMode,
    setCenterMode,
    selectedQuickId,
    selectedSubItemId,
    setSelectedSubItemId,
    activeEpicId,
    setActiveEpicId,
    activeEpic,
    epics,
    activeQuickSession,
    focusedSubItem,
    activeProject,
    workspaceInfo,
    currentWorktreeBranch,
    currentWorktreePath,
    totalSessionsCount,
    overviewLayout,
    setOverviewLayout,
    editingTitleTarget,
    editingTitleDraft,
    setEditingTitleDraft,
    setEditingTitleTarget,
    startEditingTitle,
    commitEditingTitle,
    preferredExternalEditor,
    setPreferredExternalEditor,
    headerIdeMenuOpen,
    setHeaderIdeMenuOpen,
    handleOpenInExternalApp,
    isRightSideOpen,
    setIsRightSideOpen,
    rightTabs,
    activeRightTabId,
    openOrActivateRightTab,
    handleLoadRightChangesDiff,
    hotReloadNotice,
    setHotReloadNotice,
    toastMessage,
    toastAction,
    setToastMessage,
    draftSessionConfig,
    onFlushWorkspaceSave,
    promptInput,
    pastedImages,
    attachedContextItems,
  } = props;

  return (
    <>
        <header
          className="center-header"
          data-chiasma-drag-region="true"
          style={
            isNativeDesktop && isLeftSidebarCollapsed
              ? { paddingLeft: 80 }
              : undefined
          }
        >
          <div className="center-title-dropdown" data-chiasma-drag-region="true">
            {isLeftSidebarCollapsed && (
              <>
                <span
                  className="chiasma-brand-badge"
                  data-chiasma-drag-region="true"
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 5,
                    fontWeight: 700,
                    fontSize: 12.5,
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
                  className="header-ghost-icon-btn"
                  title="左サイドバーを展開 (⌘B)"
                  onClick={() => setIsLeftSidebarCollapsed(false)}
                >
                  <IconSidebarLeft />
                </button>
              </>
            )}
            {stateLoaded && !activeQuickSession &&
            centerMode === "new_session" &&
            draftSessionConfig.targetEpicId ? (
              <button
                type="button"
                className="header-back-pill"
                onClick={() => {
                  const targetEpicId = draftSessionConfig.targetEpicId;
                  if (targetEpicId) setActiveEpicId(targetEpicId);
                  setCenterMode("table");
                }}
              >
                <IconArrowLeft />
                <span>
                  {epics.find((e) => e.id === draftSessionConfig.targetEpicId)
                    ?.name ?? "戻る"}
                </span>
              </button>
            ) : !activeQuickSession && centerMode === "new_session" ? null : !activeQuickSession &&
              selectedSubItemId &&
              focusedSubItem &&
              activeEpic ? (
              <button
                type="button"
                className="header-back-pill"
                onClick={() => {
                  setSelectedSubItemId(null);
                  setCenterMode("table");
                }}
              >
                <IconArrowLeft />
                <span>{activeEpic.name}</span>
              </button>
            ) : !activeQuickSession && centerMode === "table" && activeEpic ? (
              <button
                type="button"
                className="header-back-pill"
                onClick={() => {
                  setSelectedSubItemId(null);
                  setCenterMode("all_epics");
                }}
              >
                <IconArrowLeft />
                <span>全Epic</span>
              </button>
            ) : !activeQuickSession &&
              (centerMode === "all_epics" || !activeEpic) ? (
              <span className="header-folder-icon">
                <IconBoard />
              </span>
            ) : (
              <span className="header-folder-icon">
                <IconCodeSession />
              </span>
            )}

            {/* Epic Indicator Badge when viewing an Epic Board */}
            {!activeQuickSession && centerMode === "table" && activeEpic && (
              <span className="epic-header-badge" title="Epic（複数セッションの束）">
                <IconEpic />
                <span>Epic</span>
                <span className="epic-header-subcount">
                  <IconSubTree />
                  {activeEpic.items.length}
                </span>
              </span>
            )}

            {/* Editable Title in Center Header (No fixed prefix!) */}
            {editingTitleTarget &&
            editingTitleTarget.surface !== "sidebar" &&
            ((activeQuickSession &&
              editingTitleTarget.kind === "quick" &&
              editingTitleTarget.id === activeQuickSession.id) ||
              (!activeQuickSession &&
                centerMode === "table" &&
                activeEpic &&
                editingTitleTarget.kind === "epic" &&
                editingTitleTarget.id === activeEpic.id) ||
              (!activeQuickSession &&
                centerMode === "focus_card" &&
                focusedSubItem &&
                editingTitleTarget.kind === "sub_item" &&
                editingTitleTarget.id === focusedSubItem.id)) ? (
              <input
                type="text"
                className="header-title-edit-input"
                value={editingTitleDraft}
                autoFocus
                onChange={(e) => setEditingTitleDraft(e.target.value)}
                onBlur={commitEditingTitle}
                onKeyDown={(e) => {
                  if (isImeComposingEvent(e)) return;
                  if (e.key === "Enter") commitEditingTitle();
                  if (e.key === "Escape") setEditingTitleTarget(null);
                }}
              />
            ) : (
              <div className="header-title-with-edit">
                <h2
                  style={
                    !activeQuickSession && centerMode === "new_session"
                      ? { color: "#9ca3af", fontWeight: 500, fontSize: "13px" }
                      : undefined
                  }
                  onDoubleClick={(e) => {
                    if (activeQuickSession) {
                      startEditingTitle(
                        { kind: "quick", id: activeQuickSession.id },
                        activeQuickSession.title,
                        e
                      );
                    } else if (centerMode === "table" && activeEpic) {
                      startEditingTitle(
                        { kind: "epic", id: activeEpic.id },
                        activeEpic.name,
                        e
                      );
                    } else if (
                      centerMode === "focus_card" &&
                      focusedSubItem &&
                      activeEpic
                    ) {
                      startEditingTitle(
                        {
                          kind: "sub_item",
                          id: focusedSubItem.id,
                          epicId: activeEpic.id,
                        },
                        focusedSubItem.title,
                        e
                      );
                    }
                  }}
                >
                  {activeQuickSession
                    ? activeQuickSession.title
                    : centerMode === "project_hub"
                    ? activeProject?.name || "プロジェクト概要"
                    : centerMode === "github_issues"
                    ? "GitHub Issues / PRs"
                    : centerMode === "new_session"
                    ? "新規セッション"
                    : centerMode === "all_epics" || !activeEpic
                    ? "全Epic統括ボード"
                    : selectedSubItemId && focusedSubItem
                    ? [focusedSubItem.prOrIssueCode, focusedSubItem.title]
                        .filter(Boolean)
                        .join(" ")
                    : activeEpic.name}
                </h2>
                {(activeQuickSession ||
                  (centerMode !== "all_epics" &&
                    centerMode !== "new_session" &&
                    centerMode !== "project_hub" &&
                    centerMode !== "github_issues" &&
                    activeEpic)) && (
                  <button
                    type="button"
                    className="header-edit-title-btn"
                    title="タイトルを編集"
                    onClick={(e) => {
                      if (activeQuickSession) {
                        startEditingTitle(
                          { kind: "quick", id: activeQuickSession.id },
                          activeQuickSession.title,
                          e
                        );
                      } else if (centerMode === "table" && activeEpic) {
                        startEditingTitle(
                          { kind: "epic", id: activeEpic.id },
                          activeEpic.name,
                          e
                        );
                      } else if (
                        centerMode === "focus_card" &&
                        focusedSubItem &&
                        activeEpic
                      ) {
                        startEditingTitle(
                          {
                            kind: "sub_item",
                            id: focusedSubItem.id,
                            epicId: activeEpic.id,
                          },
                          focusedSubItem.title,
                          e
                        );
                      }
                    }}
                  >
                    <IconEdit />
                  </button>
                )}
              </div>
            )}
          </div>

          <div className="center-header-actions">
            {hotReloadNotice && (
              <button
                type="button"
                className="codex-meta-tag"
                title="クリックして今すぐフル・ホットリロード (⌘⇧R)"
                onClick={() => {
                  try {
                    triggerNativeHotReload();
                  } catch { /* ignore bridge postMessage failure */ }
                  setHotReloadNotice(null);
                }}
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 6,
                  padding: "3px 9px",
                  borderRadius: 6,
                  fontSize: 11,
                  fontWeight: 600,
                  cursor: "pointer",
                  border:
                    hotReloadNotice.kind.includes("error")
                      ? "1px solid rgba(248, 113, 113, 0.45)"
                      : hotReloadNotice.kind.includes("building") ||
                        hotReloadNotice.kind.includes("pending")
                      ? "1px solid rgba(251, 191, 36, 0.4)"
                      : "1px solid rgba(74, 222, 128, 0.4)",
                  background:
                    hotReloadNotice.kind.includes("error")
                      ? "rgba(248, 113, 113, 0.14)"
                      : hotReloadNotice.kind.includes("building") ||
                        hotReloadNotice.kind.includes("pending")
                      ? "rgba(251, 191, 36, 0.14)"
                      : "rgba(74, 222, 128, 0.14)",
                  color:
                    hotReloadNotice.kind.includes("error")
                      ? "#f87171"
                      : hotReloadNotice.kind.includes("building") ||
                        hotReloadNotice.kind.includes("pending")
                      ? "#fbbf24"
                      : "#4ade80",
                }}
              >
                <IconBolt />
                <span>{hotReloadNotice.message}</span>
              </button>
            )}
            {stateLoaded && !activeQuickSession && centerMode === "all_epics" && (
              <div className="view-mode-switch">
                <button
                  type="button"
                  className={`mode-tab ${
                    overviewLayout === "tiles" ? "active" : ""
                  }`}
                  onClick={() => setOverviewLayout("tiles")}
                >
                  タイル
                </button>
                <button
                  type="button"
                  className={`mode-tab ${
                    overviewLayout === "grouped_list" ? "active" : ""
                  }`}
                  onClick={() => setOverviewLayout("grouped_list")}
                >
                  フェーズ別リスト
                </button>
              </div>
            )}
            {stateLoaded && !activeQuickSession && centerMode === "all_epics" && (
              <span className="codex-meta-tag">
                全 {epics.length} Epics · {totalSessionsCount} セッション
              </span>
            )}
            {activeQuickSession && (
              <>
                <SessionHeaderGitHubChips
                  repoPath={workspaceInfo.repoPath}
                  issueNumber={activeQuickSession.issueNumber}
                  issueUrl={activeQuickSession.issueUrl}
                  linkedPr={activeQuickSession.linkedPr}
                  onLinkIssue={props.onLinkIssueToCurrentSession}
                  onUnlinkIssue={props.onUnlinkIssueFromCurrentSession}
                />
                <button
                  type="button"
                  className="codex-meta-tag is-interactive"
                  title="変更・Diffパネルを開く"
                  onClick={() => openOrActivateRightTab("changes", { title: "変更" })}
                >
                  <IconBranch /> {activeQuickSession.worktreeBranch}
                  {(activeQuickSession.additions ||
                    activeQuickSession.deletions) ? (
                    <span className="header-diff-stat">
                      <span className="diff-plus">
                        +{activeQuickSession.additions ?? 0}
                      </span>{" "}
                      <span className="diff-minus">
                        -{activeQuickSession.deletions ?? 0}
                      </span>
                    </span>
                  ) : null}
                </button>
              </>
            )}
            {!activeQuickSession && selectedSubItemId && focusedSubItem && (
              <>
                <SessionHeaderGitHubChips
                  repoPath={workspaceInfo.repoPath}
                  issueNumber={focusedSubItem.issueNumber}
                  issueUrl={focusedSubItem.issueUrl}
                  linkedPr={focusedSubItem.linkedPr}
                  onLinkIssue={props.onLinkIssueToCurrentSession}
                  onUnlinkIssue={props.onUnlinkIssueFromCurrentSession}
                />
                <button
                  type="button"
                  className="codex-meta-tag is-interactive"
                  title="変更・Diffパネルを開く"
                  onClick={() => openOrActivateRightTab("changes", { title: "変更" })}
                >
                  <IconBranch /> {focusedSubItem.worktreeBranch}
                  {(focusedSubItem.additions > 0 ||
                    focusedSubItem.deletions > 0) && (
                    <span className="header-diff-stat">
                      <span className="diff-plus">
                        +{focusedSubItem.additions}
                      </span>{" "}
                      <span className="diff-minus">
                        -{focusedSubItem.deletions}
                      </span>
                    </span>
                  )}
                </button>
              </>
            )}

            {/* Unified Split "Open In" Control */}
            <div className="codex-inline-popover-anchor">
              <div className="header-open-split-btn">
                <button
                  type="button"
                  className="header-open-split-main"
                  title={`${
                    EXTERNAL_IDE_OPTIONS.find(
                      (o) => o.id === preferredExternalEditor
                    )?.label ?? "Antigravity"
                  } で開く`}
                  onClick={() => {
                    handleOpenInExternalApp(
                      preferredExternalEditor,
                      currentWorktreePath || workspaceInfo.repoPath,
                      currentWorktreeBranch || workspaceInfo.currentBranch
                    );
                  }}
                >
                  <IconExternalIde />
                  <span>
                    {EXTERNAL_IDE_OPTIONS.find(
                      (o) => o.id === preferredExternalEditor
                    )?.label ?? "Antigravity"}
                  </span>
                </button>
                <button
                  type="button"
                  className="header-open-split-caret"
                  title="別のアプリで開く・Worktreeパスをコピー"
                  aria-expanded={headerIdeMenuOpen}
                  onClick={() => setHeaderIdeMenuOpen((v) => !v)}
                >
                  <IconChevronDown />
                </button>
              </div>
              {headerIdeMenuOpen && (
                <>
                  <div
                    className="popover-click-backdrop"
                    onClick={() => setHeaderIdeMenuOpen(false)}
                  />
                  <div
                    className="codex-inline-popover top-right"
                    style={{ right: 0, left: "auto", minWidth: 205 }}
                    onClick={(e) => e.stopPropagation()}
                  >
                    <div className="codex-popover-section-label">
                      エディタで開く
                    </div>
                    {EXTERNAL_IDE_OPTIONS.map((opt) => (
                      <button
                        key={opt.id}
                        type="button"
                        className={`codex-popover-option ${
                          preferredExternalEditor === opt.id ? "active" : ""
                        }`}
                        onClick={() => {
                          setPreferredExternalEditor(opt.id);
                          try {
                            localStorage.setItem(
                              EXTERNAL_EDITOR_STORAGE_KEY,
                              opt.id
                            );
                          } catch { /* ignore storage error */ }
                          setHeaderIdeMenuOpen(false);
                          handleOpenInExternalApp(
                            opt.id,
                            currentWorktreePath || workspaceInfo.repoPath,
                            currentWorktreeBranch || workspaceInfo.currentBranch
                          );
                        }}
                      >
                        <span>{opt.label}</span>
                        {preferredExternalEditor === opt.id && <IconCheck />}
                      </button>
                    ))}
                    <div className="codex-popover-divider" />
                    <div className="codex-popover-section-label">
                      ターミナル・フォルダ
                    </div>
                    {EXTERNAL_TERMINAL_FOLDER_OPTIONS.map((opt) => (
                      <button
                        key={opt.id}
                        type="button"
                        className="codex-popover-option"
                        onClick={() => {
                          setHeaderIdeMenuOpen(false);
                          handleOpenInExternalApp(
                            opt.id,
                            currentWorktreePath || workspaceInfo.repoPath,
                            currentWorktreeBranch || workspaceInfo.currentBranch
                          );
                        }}
                      >
                        <span>{opt.label}</span>
                      </button>
                    ))}
                    <div className="codex-popover-divider" />
                    <button
                      type="button"
                      className="codex-popover-option"
                      onClick={() => {
                        const targetPath =
                          currentWorktreePath || workspaceInfo.repoPath;
                        setHeaderIdeMenuOpen(false);
                        if (targetPath) {
                          void navigator.clipboard
                            .writeText(targetPath)
                            .then(() =>
                              setToastMessage("✓ Worktree パスをコピーしました")
                            )
                            .catch(() =>
                              setToastMessage("⚠ パスのコピーに失敗しました")
                            );
                        }
                      }}
                    >
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 6,
                        }}
                      >
                        <IconCopy />
                        <span>Worktree パスをコピー</span>
                      </span>
                    </button>
                  </div>
                </>
              )}
            </div>

            {!isRightSideOpen && (
              <>
                <span className="header-ghost-divider" />
                <button
                  type="button"
                  className="header-ghost-icon-btn"
                  onClick={() => {
                    setIsRightSideOpen(true);
                    const currentRightTab =
                      rightTabs.find((t) => t.id === activeRightTabId) ||
                      rightTabs[0];
                    if (currentRightTab?.kind === "changes") {
                      void handleLoadRightChangesDiff();
                    }
                  }}
                  title="右ワークスペースパネルを開く (⌘J)"
                >
                  <IconSidebarRight />
                </button>
              </>
            )}
          </div>
        </header>
        {stateLoaded && <AppUpdateBanner prepareRestart={async () => {
          if (!await onFlushWorkspaceSave()) {
            throw new Error("作業状態を保存できませんでした。もう一度お試しください。");
          }
          return { activeEpicId, selectedQuickId, selectedSubItemId, centerMode, promptInput, pastedImages, attachedContextItems };
        }} />}

        {toastMessage && (
          <div className="toast-bar" role="status">
            <span>{toastMessage}</span>
            {toastAction && (
              <button
                type="button"
                className="toast-undo-btn"
                style={{ outline: "none" }}
                onClick={(e) => {
                  e.stopPropagation();
                  const action = toastAction.onClick;
                  setToastMessage(null);
                  action();
                }}
              >
                {toastAction.label}
              </button>
            )}
            <button
              type="button"
              className="toast-dismiss"
              aria-label="通知を閉じる"
              onClick={(e) => {
                e.stopPropagation();
                setToastMessage(null);
              }}
            >
              <IconClose />
            </button>
          </div>
        )}
    </>
  );
});
