import React from "react";
import type {
  AgentKind,
  BrowserHistoryEntry,
  CenterMode,
  EpicGroup,
  EpicSubItem,
  PastedImageAttachment,
  PrDetailsState,
  QuickStandaloneSession,
  ReasoningEffort,
  RightChangesDiffState,
  RightDockTab,
  SettingsTabId,
  WorkspaceInfo,
} from "../types/kanban";
import type { ExternalEditorApp } from "../lib/externalEditors";
import { getModelSpecById } from "../lib/modelCatalog";
import {
  IconBranch,
  IconChatBubble,
  IconClose,
  IconDiff,
  IconEpic,
  IconExpandPanel,
  IconFolder,
  IconGlobe,
  IconMoreHorizontal,
  IconPageNote,
  IconPlus,
  IconSidebarRight,
  IconTerminal,
} from "./Icons";
import { RightBrowserBody, RightBrowserNavbar, type BrowserProfileSummary } from "./RightBrowserPane";
import { RightChangesPane, type RightChangesPaneProps } from "./RightChangesPane";
import { RightFilesPane, type RightFilesPaneProps } from "./RightFilesPane";
import { RightNewTabPane } from "./RightNewTabPane";
import { SideChatPane, type SideChatMessage } from "./SideChatPane";
import { TerminalPane } from "./TerminalPane";

const EMPTY_STRING_ARRAY: string[] = [];

export interface RightWorkspaceDockProps {
  resizingPane: "left" | "right" | null;
  setResizingPane: React.Dispatch<React.SetStateAction<"left" | "right" | null>>;
  rightPanelExpanded: boolean;
  setRightPanelExpanded: React.Dispatch<React.SetStateAction<boolean>>;
  rightPanelWidth: number | null;
  setRightPanelWidth: React.Dispatch<React.SetStateAction<number | null>>;
  setIsRightSideOpen: React.Dispatch<React.SetStateAction<boolean>>;
  rightTabs: RightDockTab[];
  setRightTabs: React.Dispatch<React.SetStateAction<RightDockTab[]>>;
  activeRightTabId: string;
  setActiveRightTabId: React.Dispatch<React.SetStateAction<string>>;
  openOrActivateRightTab: (
    kind: RightDockTab["kind"],
    opts?: { title?: string; url?: string; filePath?: string; forceNew?: boolean }
  ) => void;
  handleCloseRightTab: (tabId: string, e?: React.MouseEvent) => void;
  rightToolsMenuOpen: boolean;
  setRightToolsMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  otherToolsMenuOpen: boolean;
  setOtherToolsMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  workspaceInfo: WorkspaceInfo;
  activeEpic: EpicGroup | undefined;
  activeQuickSession: QuickStandaloneSession | null | undefined;
  focusedSubItem: EpicSubItem | null | undefined;
  selectedSubItemId: string | null;
  centerMode: CenterMode;
  currentWorktreeBranch: string;
  currentWorktreePath: string;
  preferredExternalEditor: ExternalEditorApp;
  handleOpenInExternalApp: (app: ExternalEditorApp, targetPath?: string, label?: string) => void;
  setSubagentPaneHost: React.Dispatch<React.SetStateAction<HTMLDivElement | null>>;
  // Browser props
  browserActiveUrl: string;
  browserShowFullUrl: boolean;
  rightNavInput: string;
  setRightNavInput: React.Dispatch<React.SetStateAction<string>>;
  rightUrlFocused: boolean;
  setRightUrlFocused: React.Dispatch<React.SetStateAction<boolean>>;
  browserHistoryItems: BrowserHistoryEntry[];
  setBrowserHistoryItems: React.Dispatch<React.SetStateAction<BrowserHistoryEntry[]>>;
  extractSearchQueryFromUrl: (rawUrl: string) => string | null;
  extractBrowserDomain: (rawUrl: string) => string;
  handleBrowserNavigate: (
    rawUrl: string,
    opts?: { tabId?: string; skipHistoryPush?: boolean; titleHint?: string }
  ) => void | Promise<void>;
  openInDefaultBrowser: (url: string) => void;
  handleBrowserHistoryStep: (delta: -1 | 1) => void;
  browserLiveIframeRef: React.MutableRefObject<HTMLIFrameElement | null>;
  browserViewportContainerRef: React.MutableRefObject<HTMLDivElement | null>;
  postToNativeMultiwebview: (payload: Record<string, unknown>, targetTabId?: string) => void;
  sendBrowserCdpAction: (
    payload: Record<string, unknown>,
    opts?: { tabId?: string; skipHistoryPush?: boolean }
  ) => Promise<void>;
  setAttachedContextItems: React.Dispatch<React.SetStateAction<string[]>>;
  setPastedImages: React.Dispatch<React.SetStateAction<PastedImageAttachment[]>>;
  setSettingsTab: React.Dispatch<React.SetStateAction<SettingsTabId>>;
  browserReloadTick: number;
  setBrowserReloadTick: React.Dispatch<React.SetStateAction<number>>;
  browserProfileInfo: BrowserProfileSummary;
  handleAutofillCredential: (id?: string, username?: string) => Promise<void>;
  browserZoom: number;
  setBrowserZoom: React.Dispatch<React.SetStateAction<number>>;
  browserDeviceToolbar: boolean;
  setBrowserDeviceToolbar: React.Dispatch<React.SetStateAction<boolean>>;
  browserDesignMode: boolean;
  setBrowserDesignMode: React.Dispatch<React.SetStateAction<boolean>>;
  browserFindOpen: boolean;
  setBrowserFindOpen: React.Dispatch<React.SetStateAction<boolean>>;
  browserFindQuery: string;
  setBrowserFindQuery: React.Dispatch<React.SetStateAction<string>>;
  browserRunning: boolean;
  setBrowserRunning: React.Dispatch<React.SetStateAction<boolean>>;
  rightMoreMenuOpen: boolean;
  setRightMoreMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setBrowserExtensionsSubview: React.Dispatch<React.SetStateAction<boolean>>;
  setIsSettingsOpen: React.Dispatch<React.SetStateAction<boolean>>;
  refreshBrowserProfileInfo: () => Promise<void>;
  handleClearIsolatedCookies: (domain?: string) => Promise<void>;
  handleSyncAllWorktreesAndPrs: () => void;
  // Files props
  repoFiles: string[];
  selectedRightFile: string;
  selectedRightFileContent: string;
  rightFileLoading: boolean;
  rightFileEditMode: boolean;
  rightFileDirty: boolean;
  rightFileTruncated: boolean;
  highlightedRightFileLine: number | null;
  highlightedCodeRowRef: React.RefObject<HTMLDivElement>;
  rightFilesTreeOpen: boolean;
  setRightFilesTreeOpen: React.Dispatch<React.SetStateAction<boolean>>;
  rightFileFilter: string;
  setRightFileFilter: React.Dispatch<React.SetStateAction<string>>;
  rightFileSearchMode: "files" | "grep";
  setRightFileSearchMode: React.Dispatch<React.SetStateAction<"files" | "grep">>;
  rightGrepLoading: boolean;
  rightGrepMatches: Array<{ file: string; line: number; text: string }>;
  handleFilesSelectFile: RightFilesPaneProps["onSelectFile"];
  handleFilesClearSelected: RightFilesPaneProps["onClearSelectedFile"];
  handleFilesToggleEditMode: RightFilesPaneProps["onToggleEditMode"];
  handleFilesChangeContent: RightFilesPaneProps["onChangeFileContent"];
  handleSaveRightFile: RightFilesPaneProps["onSaveFile"];
  handleDeleteSelectedRightFile: RightFilesPaneProps["onDeleteFile"];
  handleCreateNewRightFile: RightFilesPaneProps["onCreateFile"];
  handleFilesShowChanges: RightFilesPaneProps["onShowChangesForFile"];
  handleFilesAttachToChat: RightFilesPaneProps["onAttachFileToChat"];
  handleFilesQuoteLines: RightFilesPaneProps["onQuoteFileLines"];
  // SideChat props
  selectedAgent: AgentKind;
  sideChatModelId: string;
  setSideChatModelId: React.Dispatch<React.SetStateAction<string>>;
  sideChatEffort: ReasoningEffort;
  setSideChatEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  sideChatMessages: SideChatMessage[];
  setSideChatMessages: React.Dispatch<React.SetStateAction<SideChatMessage[]>>;
  sideChatInput: string;
  setSideChatInput: React.Dispatch<React.SetStateAction<string>>;
  sideChatLoading: boolean;
  setSideChatLoading: React.Dispatch<React.SetStateAction<boolean>>;
  sideChatMenuOpen: "model" | "approval" | null;
  setSideChatMenuOpen: React.Dispatch<React.SetStateAction<"model" | "approval" | null>>;
  renderCodexModelEffortPopover: (opts: {
    currentModelId: string;
    currentEffort: ReasoningEffort;
    fallbackAgent: AgentKind;
    onSelectModel: (modelId: string) => void;
    onSelectEffort: (effort: ReasoningEffort) => void;
    onClose: () => void;
    extraStyle?: React.CSSProperties | undefined;
  }) => React.ReactNode;
  // Changes props
  rightChangesDiff: RightChangesDiffState | null;
  rightChangesFilter: string;
  setRightChangesFilter: React.Dispatch<React.SetStateAction<string>>;
  rightChangesSelectedFile: string;
  setRightChangesSelectedFile: React.Dispatch<React.SetStateAction<string>>;
  rightCommitMessage: string;
  setRightCommitMessage: React.Dispatch<React.SetStateAction<string>>;
  prDetailsOpen: boolean;
  setPrDetailsOpen: React.Dispatch<React.SetStateAction<boolean>>;
  prDetailsState: PrDetailsState | null;
  promptTextareaRef: React.RefObject<HTMLTextAreaElement | null>;
  setPromptInput: React.Dispatch<React.SetStateAction<string>>;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
  handleLoadRightChangesDiff: RightChangesPaneProps["handleLoadRightChangesDiff"];
  handleDiscardActiveDiffFile: RightChangesPaneProps["handleDiscardActiveDiffFile"];
  handleLoadPrDetails: RightChangesPaneProps["handleLoadPrDetails"];
  handleCommitWorktree: RightChangesPaneProps["handleCommitWorktree"];
  handleCreatePrFromWorktree: RightChangesPaneProps["handleCreatePrFromWorktree"];
  handleMergeWorktreeToBase: RightChangesPaneProps["handleMergeWorktreeToBase"];
  handleVerifyWorktreeWithHarness: RightChangesPaneProps["handleVerifyWorktreeWithHarness"];
  handleOpenDiffModal: RightChangesPaneProps["handleOpenDiffModal"];
  handleMarkPrReady: RightChangesPaneProps["handleMarkPrReady"];
  handleChangesQuoteDiffLine: RightChangesPaneProps["onQuoteDiffLine"];
}

function hasNativeMultiwebviewFlag(): boolean {
  return (
    "__AGENT_KANBAN_NATIVE_MULTIWEBVIEW__" in window &&
    Boolean(window.__AGENT_KANBAN_NATIVE_MULTIWEBVIEW__)
  );
}

function toRightFilesEditor(
  app: ExternalEditorApp
): "antigravity" | "cursor" | "vscode" | "terminal" | "finder" {
  switch (app) {
    case "antigravity":
    case "cursor":
    case "vscode":
    case "terminal":
    case "finder":
      return app;
    case "windsurf":
    case "zed":
    case "ghostty":
      return "vscode";
  }
}

function isSideChatMenu(value: unknown): value is "model" | "approval" | null {
  return value === "model" || value === "approval" || value === null;
}

// eslint-disable-next-line complexity -- 大規模既存右ドックコンテナのため段階的に分割予定
export const RightWorkspaceDock = React.memo<RightWorkspaceDockProps>((props) => {
  const {
    resizingPane,
    setResizingPane,
    rightPanelExpanded,
    setRightPanelExpanded,
    rightPanelWidth,
    setRightPanelWidth,
    setIsRightSideOpen,
    rightTabs,
    setRightTabs,
    activeRightTabId,
    setActiveRightTabId,
    openOrActivateRightTab,
    handleCloseRightTab,
    rightToolsMenuOpen,
    setRightToolsMenuOpen,
    otherToolsMenuOpen,
    setOtherToolsMenuOpen,
    workspaceInfo,
    activeEpic,
    activeQuickSession,
    focusedSubItem,
    selectedSubItemId,
    centerMode,
    currentWorktreeBranch,
    currentWorktreePath,
    preferredExternalEditor,
    handleOpenInExternalApp,
    setSubagentPaneHost,
    browserActiveUrl,
    browserShowFullUrl,
    rightNavInput,
    setRightNavInput,
    rightUrlFocused,
    setRightUrlFocused,
    browserHistoryItems,
    setBrowserHistoryItems,
    extractSearchQueryFromUrl,
    extractBrowserDomain,
    handleBrowserNavigate,
    openInDefaultBrowser,
    handleBrowserHistoryStep,
    browserLiveIframeRef,
    browserViewportContainerRef,
    postToNativeMultiwebview,
    sendBrowserCdpAction,
    setAttachedContextItems,
    setPastedImages,
    setSettingsTab,
    browserReloadTick,
    setBrowserReloadTick,
    browserProfileInfo,
    handleAutofillCredential,
    browserZoom,
    setBrowserZoom,
    browserDeviceToolbar,
    setBrowserDeviceToolbar,
    browserDesignMode,
    setBrowserDesignMode,
    browserFindOpen,
    setBrowserFindOpen,
    browserFindQuery,
    setBrowserFindQuery,
    browserRunning,
    setBrowserRunning,
    rightMoreMenuOpen,
    setRightMoreMenuOpen,
    setBrowserExtensionsSubview,
    setIsSettingsOpen,
    refreshBrowserProfileInfo,
    handleClearIsolatedCookies,
    handleSyncAllWorktreesAndPrs,
    repoFiles,
    selectedRightFile,
    selectedRightFileContent,
    rightFileLoading,
    rightFileEditMode,
    rightFileDirty,
    rightFileTruncated,
    highlightedRightFileLine,
    highlightedCodeRowRef,
    rightFilesTreeOpen,
    setRightFilesTreeOpen,
    rightFileFilter,
    setRightFileFilter,
    rightFileSearchMode,
    setRightFileSearchMode,
    rightGrepLoading,
    rightGrepMatches,
    handleFilesSelectFile,
    handleFilesClearSelected,
    handleFilesToggleEditMode,
    handleFilesChangeContent,
    handleSaveRightFile,
    handleDeleteSelectedRightFile,
    handleCreateNewRightFile,
    handleFilesShowChanges,
    handleFilesAttachToChat,
    handleFilesQuoteLines,
    selectedAgent,
    sideChatModelId,
    setSideChatModelId,
    sideChatEffort,
    setSideChatEffort,
    sideChatMessages,
    setSideChatMessages,
    sideChatInput,
    setSideChatInput,
    sideChatLoading,
    setSideChatLoading,
    sideChatMenuOpen,
    setSideChatMenuOpen,
    renderCodexModelEffortPopover,
    rightChangesDiff,
    rightChangesFilter,
    setRightChangesFilter,
    rightChangesSelectedFile,
    setRightChangesSelectedFile,
    rightCommitMessage,
    setRightCommitMessage,
    prDetailsOpen,
    setPrDetailsOpen,
    prDetailsState,
    promptTextareaRef,
    setPromptInput,
    setToastMessage,
    handleLoadRightChangesDiff,
    handleDiscardActiveDiffFile,
    handleLoadPrDetails,
    handleCommitWorktree,
    handleCreatePrFromWorktree,
    handleMergeWorktreeToBase,
    handleVerifyWorktreeWithHarness,
    handleOpenDiffModal,
    handleMarkPrReady,
    handleChangesQuoteDiffLine,
  } = props;

        const activeRightTab =
          rightTabs.find((t) => t.id === activeRightTabId) || rightTabs[0];
        const showBrowserNavbar = activeRightTab?.kind === "browser";
        const isFullBleedTab =
          activeRightTab &&
          (activeRightTab.kind === "browser" ||
            activeRightTab.kind === "terminal" ||
            activeRightTab.kind === "files" ||
            activeRightTab.kind === "side_chat" ||
            activeRightTab.kind === "changes");

        const currentBrowserUrl =
          activeRightTab?.kind === "browser"
            ? activeRightTab.url || browserActiveUrl
            : browserActiveUrl;
        const tabHist =
          activeRightTab?.kind === "browser" && activeRightTab.history
            ? activeRightTab.history
            : [];
        const tabHistIdx =
          activeRightTab?.kind === "browser" &&
          typeof activeRightTab.historyIndex === "number"
            ? activeRightTab.historyIndex
            : Math.max(0, tabHist.length - 1);
        const canBrowserGoBack =
          activeRightTab?.kind === "browser" && tabHistIdx > 0;
        const canBrowserGoForward =
          activeRightTab?.kind === "browser" &&
          tabHistIdx < tabHist.length - 1;

        const displayedOmniboxValue =
          activeRightTab?.kind === "new_tab"
            ? rightUrlFocused
              ? rightNavInput
              : ""
            : rightUrlFocused
            ? rightNavInput
            : browserShowFullUrl
            ? currentBrowserUrl
            : extractSearchQueryFromUrl(currentBrowserUrl) ||
              extractBrowserDomain(currentBrowserUrl);

        const modifiedFilesCount = rightChangesDiff?.modifiedFiles.length ?? 0;
        const terminalTabs = rightTabs.filter((t) => t.kind === "terminal");
        const hasTerminalTabs = terminalTabs.length > 0;
        const isWideDock =
          rightPanelExpanded ||
          (rightPanelWidth !== null && rightPanelWidth >= 580);

        return (
          <>
          <div
            className={`pane-resizer right-resizer ${
              resizingPane === "right" ? "dragging" : ""
            }`}
            onPointerDown={(e) => {
              e.preventDefault();
              setResizingPane("right");
            }}
            onDoubleClick={() => {
              setRightPanelWidth(null);
              try {
                localStorage.removeItem("chiasma-right-width");
                localStorage.removeItem("agent-kanban-right-width");
              } catch { /* ignore storage errors */ }
            }}
            title="ドラッグして右パネル幅を調整（ダブルクリックで既定幅にリセット）"
          />
          <aside
            className={`right-collapsible-sidebar codex-right-dock ${
              resizingPane === "right" ? "resizing-now" : ""
            } ${rightPanelExpanded ? "expanded-dock" : ""}`}
            data-testid="right-workspace-dock"
            data-dock-expanded={rightPanelExpanded ? "true" : "false"}
            data-dock-width-mode={
              rightPanelExpanded ? "expanded" : rightPanelWidth ? "custom" : "default"
            }
            style={
              rightPanelWidth && !rightPanelExpanded
                ? {
                    width: `min(${rightPanelWidth}px, max(260px, calc(100vw - var(--left-sidebar-width, 0px) - 320px)))`,
                    minWidth: "260px",
                    maxWidth: "max(260px, calc(100vw - var(--left-sidebar-width, 0px) - 320px))",
                  }
                : undefined
            }
          >
            {/* 1. Persistent Segmented Mode Bar */}
            <div className="right-dock-modebar">
              <div className="right-dock-modes">
                <button
                  type="button"
                  className={`right-dock-mode-btn ${
                    activeRightTab?.kind === "changes" ? "active" : ""
                  }`}
                  title="変更・Diff"
                  onClick={() =>
                    openOrActivateRightTab("changes", { title: "変更" })
                  }
                >
                  <IconBranch />
                  <span>変更</span>
                  {modifiedFilesCount > 0 && (
                    <span className="right-dock-mode-badge">
                      {modifiedFilesCount}
                    </span>
                  )}
                </button>
                <button
                  type="button"
                  className={`right-dock-mode-btn ${
                    activeRightTab?.kind === "files" ? "active" : ""
                  }`}
                  title="ファイル"
                  onClick={() =>
                    openOrActivateRightTab("files", { title: "ファイル" })
                  }
                >
                  <IconFolder />
                  <span>ファイル</span>
                </button>
                <button
                  type="button"
                  className={`right-dock-mode-btn ${
                    activeRightTab?.kind === "terminal" ? "active" : ""
                  }`}
                  title="ターミナル"
                  onClick={() =>
                    openOrActivateRightTab("terminal", {
                      title: "ターミナル 1",
                    })
                  }
                >
                  <IconTerminal />
                  <span>ターミナル</span>
                  {hasTerminalTabs && (
                    <span className="ui-status-dot" aria-hidden="true" />
                  )}
                </button>
                <button
                  type="button"
                  className={`right-dock-mode-btn ${
                    activeRightTab?.kind === "browser" ? "active" : ""
                  }`}
                  title="ブラウザ"
                  onClick={() =>
                    openOrActivateRightTab("browser", {
                      url: browserActiveUrl,
                    })
                  }
                >
                  <IconGlobe />
                  <span>ブラウザ</span>
                </button>

                {activeRightTab?.kind === "side_chat" && (
                  <button
                    type="button"
                    className="right-dock-mode-btn active"
                    title="サイドチャット"
                    onClick={() =>
                      openOrActivateRightTab("side_chat", {
                        title: "サイドチャット",
                      })
                    }
                  >
                    <IconChatBubble />
                    <span>サイドチャット</span>
                  </button>
                )}
                {activeRightTab?.kind === "subagents" && (
                  <button
                    type="button"
                    className="right-dock-mode-btn active"
                    title="サブエージェント"
                    onClick={() =>
                      openOrActivateRightTab("subagents", {
                        title: "サブエージェント",
                      })
                    }
                  >
                    <IconEpic />
                    <span>サブエージェント</span>
                  </button>
                )}
                {activeRightTab?.kind === "page" && (
                  <button
                    type="button"
                    className="right-dock-mode-btn active"
                    title="作業ノート"
                    onClick={() =>
                      openOrActivateRightTab("page", { title: "作業ノート" })
                    }
                  >
                    <IconPageNote />
                    <span>作業ノート</span>
                  </button>
                )}
              </div>

              <div className="codex-right-tabbar-actions">
                <div className="codex-inline-popover-anchor">
                  <button
                    type="button"
                    className={`codex-right-tabbar-icon-btn ${
                      rightToolsMenuOpen ? "active" : ""
                    }`}
                    title="その他のツール"
                    aria-expanded={rightToolsMenuOpen}
                    onClick={() => setRightToolsMenuOpen((v) => !v)}
                  >
                    <IconMoreHorizontal />
                  </button>
                  {rightToolsMenuOpen && (
                    <>
                      <div
                        className="popover-click-backdrop"
                        onClick={() => setRightToolsMenuOpen(false)}
                      />
                      <div
                        className="codex-inline-popover top-right"
                        style={{ right: 0, left: "auto", minWidth: 200 }}
                        onClick={(e) => e.stopPropagation()}
                      >
                        <button
                          type="button"
                          className={`codex-popover-option ${
                            activeRightTab?.kind === "side_chat" ? "active" : ""
                          }`}
                          onClick={() => {
                            setRightToolsMenuOpen(false);
                            openOrActivateRightTab("side_chat", {
                              title: "サイドチャット",
                            });
                          }}
                        >
                          <span
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 6,
                            }}
                          >
                            <IconChatBubble />
                            <span>サイドチャット</span>
                          </span>
                          <span className="codex-popover-option-sub">⌥⌘S</span>
                        </button>
                        <button
                          type="button"
                          className={`codex-popover-option ${
                            activeRightTab?.kind === "subagents" ? "active" : ""
                          }`}
                          onClick={() => {
                            setRightToolsMenuOpen(false);
                            openOrActivateRightTab("subagents", {
                              title: "サブエージェント",
                            });
                          }}
                        >
                          <span
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 6,
                            }}
                          >
                            <IconEpic />
                            <span>サブエージェント</span>
                          </span>
                        </button>
                        <button
                          type="button"
                          className={`codex-popover-option ${
                            activeRightTab?.kind === "page" ? "active" : ""
                          }`}
                          onClick={() => {
                            setRightToolsMenuOpen(false);
                            openOrActivateRightTab("page", {
                              title: "作業ノート",
                            });
                          }}
                        >
                          <span
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 6,
                            }}
                          >
                            <IconPageNote />
                            <span>作業ノート</span>
                          </span>
                        </button>
                        <div className="codex-popover-divider" />
                        <button
                          type="button"
                          className="codex-popover-option"
                          onClick={() => {
                            setRightToolsMenuOpen(false);
                            const targetBranch =
                              currentWorktreeBranch ||
                              workspaceInfo.currentBranch;
                            const targetPath =
                              currentWorktreePath || workspaceInfo.repoPath;
                            const targetTitle = activeQuickSession
                              ? activeQuickSession.title
                              : selectedSubItemId && focusedSubItem
                              ? focusedSubItem.title
                              : workspaceInfo.repoName;
                            handleOpenDiffModal(
                              targetTitle,
                              targetBranch,
                              targetPath
                            );
                          }}
                        >
                          <span
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 6,
                            }}
                          >
                            <IconDiff />
                            <span>全画面Diff</span>
                          </span>
                          <span className="codex-popover-option-sub">⌘D</span>
                        </button>
                      </div>
                    </>
                  )}
                </div>
                {(rightPanelExpanded || rightPanelWidth !== null) && (
                  <span
                    className="right-dock-size-pill"
                    data-testid="right-dock-size-state"
                    title={
                      rightPanelExpanded
                        ? "右パネルを拡大表示中"
                        : `右パネル幅を手動調整中 (${rightPanelWidth}px)`
                    }
                  >
                    {rightPanelExpanded ? "拡大中" : "幅調整"}
                  </span>
                )}
                <button
                  type="button"
                  data-testid="right-dock-expand-btn"
                  aria-pressed={rightPanelExpanded}
                  className={`codex-right-tabbar-icon-btn ${
                    rightPanelExpanded ? "active" : ""
                  }`}
                  title={
                    rightPanelExpanded
                      ? "右パネル幅を標準に戻す"
                      : "右パネル幅をワイドに展開"
                  }
                  onClick={() => {
                    setRightPanelWidth(null);
                    try {
                      localStorage.removeItem("chiasma-right-width");
                      localStorage.removeItem("agent-kanban-right-width");
                    } catch { /* ignore storage errors */ }
                    setRightPanelExpanded((v) => !v);
                  }}
                >
                  <IconExpandPanel />
                </button>
                <button
                  type="button"
                  className="codex-right-tabbar-icon-btn"
                  title="右パネルを閉じる (⌘J)"
                  onClick={() => setIsRightSideOpen(false)}
                >
                  <IconSidebarRight />
                </button>
              </div>
            </div>


            {showBrowserNavbar && (
              <RightBrowserNavbar
                activeRightTab={activeRightTab}
                currentBrowserUrl={currentBrowserUrl}
                canBrowserGoBack={canBrowserGoBack}
                canBrowserGoForward={canBrowserGoForward}
                handleBrowserHistoryStep={handleBrowserHistoryStep}
                browserLiveIframeRef={browserLiveIframeRef}
                postToNativeMultiwebview={postToNativeMultiwebview}
                setBrowserReloadTick={setBrowserReloadTick}
                sendBrowserCdpAction={sendBrowserCdpAction}
                rightNavInput={rightNavInput}
                setRightNavInput={setRightNavInput}
                rightUrlFocused={rightUrlFocused}
                setRightUrlFocused={setRightUrlFocused}
                displayedOmniboxValue={displayedOmniboxValue}
                handleBrowserNavigate={handleBrowserNavigate}
                openInDefaultBrowser={openInDefaultBrowser}
                browserHistoryItems={browserHistoryItems}
                setBrowserHistoryItems={setBrowserHistoryItems}
                extractSearchQueryFromUrl={extractSearchQueryFromUrl}
                extractBrowserDomain={extractBrowserDomain}
                browserProfileInfo={browserProfileInfo}
                handleAutofillCredential={handleAutofillCredential}
                browserZoom={browserZoom}
                setBrowserZoom={setBrowserZoom}
                browserDeviceToolbar={browserDeviceToolbar}
                setBrowserDeviceToolbar={setBrowserDeviceToolbar}
                setBrowserFindOpen={setBrowserFindOpen}
                rightMoreMenuOpen={rightMoreMenuOpen}
                setRightMoreMenuOpen={setRightMoreMenuOpen}
                openOrActivateRightTab={openOrActivateRightTab}
                setBrowserExtensionsSubview={setBrowserExtensionsSubview}
                setIsSettingsOpen={setIsSettingsOpen}
                refreshBrowserProfileInfo={refreshBrowserProfileInfo}
                handleClearIsolatedCookies={handleClearIsolatedCookies}
                handleSyncAllWorktreesAndPrs={handleSyncAllWorktreesAndPrs}
                setAttachedContextItems={setAttachedContextItems}
                setPastedImages={setPastedImages}
                setToastMessage={setToastMessage}
                setSettingsTab={setSettingsTab}
              />
            )}

            {/* 3. Active Right Tab Content Body */}
            <div
              className={`codex-right-body ${
                isFullBleedTab ? "full-bleed-body" : ""
              }`}
            >
              {activeRightTab?.kind === "terminal" && (
                <div className="right-terminal-subbar">
                  <div className="right-terminal-subtabs">
                    {terminalTabs.map((termTab, idx) => {
                      const isTermActive = activeRightTab.id === termTab.id;
                      return (
                        <button
                          key={termTab.id}
                          type="button"
                          className={`right-terminal-subtab ${
                            isTermActive ? "active" : ""
                          }`}
                          onClick={() => setActiveRightTabId(termTab.id)}
                          title={termTab.title || `ターミナル ${idx + 1}`}
                        >
                          <IconTerminal />
                          <span>{termTab.title || `ターミナル ${idx + 1}`}</span>
                          {terminalTabs.length > 1 && (
                            <span
                              className="right-terminal-subtab-close"
                              title="ターミナルを閉じる"
                              onClick={(e) => handleCloseRightTab(termTab.id, e)}
                            >
                              <IconClose />
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                  <button
                    type="button"
                    className="right-terminal-add-btn"
                    title="新しいターミナルを追加"
                    onClick={() =>
                      openOrActivateRightTab("terminal", {
                        title: `ターミナル ${terminalTabs.length + 1}`,
                        forceNew: true,
                      })
                    }
                  >
                    <IconPlus />
                  </button>
                </div>
              )}
              {terminalTabs.map((termTab) => {
                  const isTermActive = activeRightTab?.id === termTab.id;
                  return (
                    <div
                      key={termTab.id}
                      style={{
                        display: isTermActive ? "flex" : "none",
                        flex: 1,
                        minHeight: 0,
                        height: "100%",
                        flexDirection: "column",
                      }}
                    >
                      <TerminalPane
                        cwd={currentWorktreePath || workspaceInfo.repoPath || "."}
                        branch={currentWorktreeBranch || "main"}
                        sessionKey={termTab.id}
                        visible={isTermActive}
                      />
                    </div>
                  );
                })}
              {/* eslint-disable-next-line complexity -- タブ種別ディスパッチのため許容 */}
              {(() => {
                const activeTab = activeRightTab;

                if (activeTab?.kind === "subagents") {
                  return (
                    <div className="subagent-pane-host" ref={setSubagentPaneHost}>
                      {!(activeQuickSession || (centerMode === "focus_card" && focusedSubItem)) && (
                        <p className="subagent-pane-empty">セッションを選択してください</p>
                      )}
                    </div>
                  );
                }

                /* ==================== TAB 1: NEW TAB LAUNCHER (Matches media_1792505903308_b0245205.png) ==================== */
                if (!activeTab || activeTab.kind === "new_tab") {
                  return (
                    <RightNewTabPane
                      activeTabId={activeTab?.id || "rtab-home"}
                      repoName={workspaceInfo.repoName}
                      activeTitle={
                        activeQuickSession?.title || focusedSubItem?.title || ""
                      }
                      activeSessionId={
                        activeQuickSession?.id || focusedSubItem?.id
                      }
                      currentWorktreeBranch={currentWorktreeBranch}
                      currentWorktreePath={currentWorktreePath}
                      otherToolsMenuOpen={otherToolsMenuOpen}
                      browserHistoryItems={browserHistoryItems}
                      onToggleOtherToolsMenu={() =>
                        setOtherToolsMenuOpen((v) => !v)
                      }
                      onOpenOrActivateRightTab={(kind, opts) =>
                        openOrActivateRightTab(kind, opts)
                      }
                      onVerifyWorktreeWithHarness={
                        handleVerifyWorktreeWithHarness
                      }
                      onOpenDiffModal={handleOpenDiffModal}
                      onBrowserNavigate={handleBrowserNavigate}
                    />
                  );
                }

                /* ==================== TAB 2: IN-APP BROWSER (Native Multiwebview / Live DOM + 1Password CLI & Universal Autofill) ==================== */
                if (activeTab.kind === "browser") {
                  const targetUrl = activeTab.url || browserActiveUrl;
                  const activeDomain = extractBrowserDomain(targetUrl);
                  const matchingCreds = browserProfileInfo.savedCredentials.filter(
                    (c) =>
                      activeDomain.includes(c.origin) ||
                      c.origin.includes(activeDomain)
                  );
                  const availableCreds =
                    matchingCreds.length > 0
                      ? matchingCreds
                      : browserProfileInfo.savedCredentials;
                  const isNativeMultiwebview = hasNativeMultiwebviewFlag();

                  return (
                    <RightBrowserBody
                      activeTab={activeTab}
                      targetUrl={targetUrl}
                      activeDomain={activeDomain}
                      availableCreds={availableCreds}
                      browserFindOpen={browserFindOpen}
                      setBrowserFindOpen={setBrowserFindOpen}
                      browserFindQuery={browserFindQuery}
                      setBrowserFindQuery={setBrowserFindQuery}
                      browserLiveIframeRef={browserLiveIframeRef}
                      postToNativeMultiwebview={postToNativeMultiwebview}
                      browserDeviceToolbar={browserDeviceToolbar}
                      setBrowserDeviceToolbar={setBrowserDeviceToolbar}
                      browserDesignMode={browserDesignMode}
                      setBrowserDesignMode={setBrowserDesignMode}
                      browserProfileInfo={browserProfileInfo}
                      handleAutofillCredential={handleAutofillCredential}
                      browserViewportContainerRef={browserViewportContainerRef}
                      browserZoom={browserZoom}
                      browserRunning={browserRunning}
                      setBrowserRunning={setBrowserRunning}
                      browserReloadTick={browserReloadTick}
                      sendBrowserCdpAction={sendBrowserCdpAction}
                      isNativeMultiwebview={isNativeMultiwebview}
                    />
                  );
                }

                /* ==================== TAB 4: EMBEDDED WORKTREE TERMINAL (Persistent Container Above) ==================== */
                if (activeTab.kind === "terminal") {
                  return null;
                }

                /* ==================== TAB 5: EMBEDDED WORKTREE FILES ==================== */
                if (activeTab.kind === "files") {
                  return (
                    <RightFilesPane
                      isWideDock={isWideDock}
                      repoName={workspaceInfo.repoName}
                      worktreePath={currentWorktreePath || workspaceInfo.repoPath}
                      worktreeBranch={currentWorktreeBranch || workspaceInfo.currentBranch}
                      repoFiles={repoFiles}
                      modifiedFiles={rightChangesDiff?.modifiedFiles ?? EMPTY_STRING_ARRAY}
                      selectedFile={selectedRightFile}
                      selectedFileContent={selectedRightFileContent}
                      fileLoading={rightFileLoading}
                      fileEditMode={rightFileEditMode}
                      fileDirty={rightFileDirty}
                      fileTruncated={rightFileTruncated}
                      highlightedLine={highlightedRightFileLine}
                      highlightedCodeRowRef={highlightedCodeRowRef}
                      treeOpen={rightFilesTreeOpen}
                      setTreeOpen={setRightFilesTreeOpen}
                      fileFilter={rightFileFilter}
                      setFileFilter={setRightFileFilter}
                      fileSearchMode={rightFileSearchMode}
                      setFileSearchMode={setRightFileSearchMode}
                      grepLoading={rightGrepLoading}
                      grepMatches={rightGrepMatches}
                      preferredExternalEditor={toRightFilesEditor(preferredExternalEditor)}
                      onSelectFile={handleFilesSelectFile}
                      onClearSelectedFile={handleFilesClearSelected}
                      onToggleEditMode={handleFilesToggleEditMode}
                      onChangeFileContent={handleFilesChangeContent}
                      onSaveFile={handleSaveRightFile}
                      onDeleteFile={handleDeleteSelectedRightFile}
                      onCreateFile={handleCreateNewRightFile}
                      onShowChangesForFile={handleFilesShowChanges}
                      onAttachFileToChat={handleFilesAttachToChat}
                      onQuoteFileLines={handleFilesQuoteLines}
                      onOpenInExternalApp={handleOpenInExternalApp}
                      onNotifyToast={setToastMessage}
                    />
                  );
                }

                /* ==================== TAB 6: SIDE CHAT (Connected to /api/sidechat/ask + Unified Model & Effort Selector) ==================== */
                if (activeTab.kind === "side_chat") {
                  const sideChatModelSpec = getModelSpecById(
                    sideChatModelId,
                    selectedAgent
                  );
                  return (
                    <SideChatPane
                      userName={workspaceInfo.userName}
                      selectedAgent={selectedAgent}
                      sideChatModelId={sideChatModelId}
                      sideChatEffort={sideChatEffort}
                      sideChatMessages={sideChatMessages}
                      sideChatInput={sideChatInput}
                      sideChatLoading={sideChatLoading}
                      sideChatMenuOpen={sideChatMenuOpen}
                      selectedRightFile={selectedRightFile}
                      selectedRightFileContent={selectedRightFileContent}
                      currentWorktreeBranch={currentWorktreeBranch}
                      currentWorktreePath={currentWorktreePath}
                      rightChangesDiff={rightChangesDiff}
                      setSideChatMessages={setSideChatMessages}
                      setSideChatInput={setSideChatInput}
                      setSideChatLoading={setSideChatLoading}
                      setSideChatMenuOpen={(next) =>
                        setSideChatMenuOpen((prev) => {
                          const resolved = typeof next === "function" ? next(prev) : next;
                          return isSideChatMenu(resolved) ? resolved : null;
                        })
                      }
                      renderModelEffortPopover={() =>
                        renderCodexModelEffortPopover({
                          currentModelId: sideChatModelId,
                          currentEffort: sideChatEffort,
                          fallbackAgent: sideChatModelSpec.agent,
                          onSelectModel: (modelId) => {
                            const nextSpec = getModelSpecById(modelId);
                            setSideChatModelId(nextSpec.id);
                            if (
                              !nextSpec.supportedEfforts.includes(
                                sideChatEffort
                              )
                            ) {
                              setSideChatEffort(nextSpec.defaultEffort);
                            }
                          },
                          onSelectEffort: (eff) => {
                            setSideChatEffort(eff);
                          },
                          onClose: () => setSideChatMenuOpen(null),
                          extraStyle: { bottom: "calc(100% + 8px)" },
                        })
                      }
                    />
                  );
                }

                /* ==================== TAB 7: NEW PAGE / MARKDOWN NOTE ==================== */
                return (
                  <RightChangesPane
                    isWideDock={isWideDock}
                    activeTab={activeTab}
                    activeEpic={activeEpic}
                    activeQuickSession={activeQuickSession ?? null}
                    focusedSubItem={focusedSubItem ?? null}
                    currentWorktreeBranch={currentWorktreeBranch}
                    currentWorktreePath={currentWorktreePath}
                    workspaceInfo={workspaceInfo}
                    rightChangesDiff={rightChangesDiff}
                    rightChangesFilter={rightChangesFilter}
                    rightChangesSelectedFile={rightChangesSelectedFile}
                    rightCommitMessage={rightCommitMessage}
                    rightFilesTreeOpen={rightFilesTreeOpen}
                    prDetailsOpen={prDetailsOpen}
                    prDetailsState={prDetailsState}
                    promptTextareaRef={promptTextareaRef}
                    setRightTabs={setRightTabs}
                    setPromptInput={setPromptInput}
                    setToastMessage={setToastMessage}
                    setRightChangesFilter={setRightChangesFilter}
                    setRightChangesSelectedFile={setRightChangesSelectedFile}
                    setRightCommitMessage={setRightCommitMessage}
                    setRightFilesTreeOpen={setRightFilesTreeOpen}
                    setPrDetailsOpen={setPrDetailsOpen}
                    openOrActivateRightTab={openOrActivateRightTab}
                    handleLoadRightChangesDiff={handleLoadRightChangesDiff}
                    handleDiscardActiveDiffFile={handleDiscardActiveDiffFile}
                    handleLoadPrDetails={handleLoadPrDetails}
                    handleCommitWorktree={handleCommitWorktree}
                    handleCreatePrFromWorktree={handleCreatePrFromWorktree}
                    handleMergeWorktreeToBase={handleMergeWorktreeToBase}
                    handleVerifyWorktreeWithHarness={
                      handleVerifyWorktreeWithHarness
                    }
                    handleOpenDiffModal={handleOpenDiffModal}
                    handleMarkPrReady={handleMarkPrReady}
                    onQuoteDiffLine={handleChangesQuoteDiffLine}
                  />
                );
              })()}
            </div>
          </aside>
          </>
        );
});
