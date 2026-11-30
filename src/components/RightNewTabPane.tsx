import React from "react";
import { BRIDGE_BASE_URL } from "../lib/api";
import type {
  BrowserHistoryEntry,
  RightDockTab,
} from "../types/kanban";
import {
  IconBranch,
  IconChatBubble,
  IconDiff,
  IconEpic,
  IconFolder,
  IconGlobe,
  IconPageNote,
  IconTerminal,
} from "./Icons";

export interface RightNewTabPaneProps {
  activeTabId: string;
  repoName: string;
  repoRemoteUrl?: string | undefined;
  activeTitle: string;
  activeSessionId?: string | undefined;
  currentWorktreeBranch: string;
  currentWorktreePath: string;
  otherToolsMenuOpen: boolean;
  browserHistoryItems: BrowserHistoryEntry[];
  onToggleOtherToolsMenu: () => void;
  onOpenOrActivateRightTab: (
    kind: RightDockTab["kind"],
    opts?: { title?: string }
  ) => void;
  onVerifyWorktreeWithHarness: (params: {
    worktreePath: string;
    branch: string;
    title: string;
    sessionId?: string | undefined;
  }) => void;
  onOpenDiffModal: (
    title: string,
    branch: string,
    worktreePath?: string
  ) => void;
  onBrowserNavigate: (
    targetUrl: string,
    opts?: { tabId?: string; titleHint?: string }
  ) => void;
}

export const RightNewTabPane: React.FC<RightNewTabPaneProps> = ({
  activeTabId,
  repoName,
  repoRemoteUrl,
  activeTitle,
  currentWorktreeBranch,
  currentWorktreePath,
  browserHistoryItems,
  onOpenOrActivateRightTab,
  onOpenDiffModal,
  onBrowserNavigate,
}) => {
  const quickLinks = [
    {
      label: "localhost:3000",
      url: "http://localhost:3000",
      title: "ローカル開発サーバー (3000)",
    },
    {
      label: "localhost:5173",
      url: "http://localhost:5173",
      title: "Vite 開発サーバー (5173)",
    },
    {
      label: "Local Bridge",
      url: BRIDGE_BASE_URL,
      title: "Chiasma Local Bridge",
    },
    ...(repoRemoteUrl
      ? [
          {
            label: repoName ? `${repoName} Remote` : "リポジトリ",
            url: repoRemoteUrl,
            title: repoRemoteUrl,
          },
        ]
      : []),
  ];
  return (
    <>
      <div>
        <div className="codex-right-section-title">ツール</div>
        <div className="codex-tool-bento-grid">
          <button
            type="button"
            className="codex-tool-bento-card"
            onClick={() => onOpenOrActivateRightTab("changes", { title: "変更" })}
          >
            <span className="codex-tool-bento-left">
              <span className="codex-tool-bento-icon">
                <IconBranch />
              </span>
              <span className="codex-tool-bento-label">変更</span>
            </span>
            <span className="codex-tool-bento-kbd">⌃⇧G</span>
          </button>

          <button
            type="button"
            className="codex-tool-bento-card"
            onClick={() =>
              onOpenOrActivateRightTab("terminal", {
                title: repoName || "ターミナル",
              })
            }
          >
            <span className="codex-tool-bento-left">
              <span className="codex-tool-bento-icon">
                <IconTerminal />
              </span>
              <span className="codex-tool-bento-label">ターミナル</span>
            </span>
            <span className="codex-tool-bento-kbd">⌃`</span>
          </button>

          <button
            type="button"
            className="codex-tool-bento-card"
            onClick={() =>
              onOpenOrActivateRightTab("files", { title: "ファイル" })
            }
          >
            <span className="codex-tool-bento-left">
              <span className="codex-tool-bento-icon">
                <IconFolder />
              </span>
              <span className="codex-tool-bento-label">ファイル</span>
            </span>
            <span className="codex-tool-bento-kbd">⌘P</span>
          </button>

          <button
            type="button"
            className="codex-tool-bento-card"
            onClick={() =>
              onOpenOrActivateRightTab("side_chat", {
                title: "サイドチャット",
              })
            }
          >
            <span className="codex-tool-bento-left">
              <span className="codex-tool-bento-icon">
                <IconChatBubble />
              </span>
              <span className="codex-tool-bento-label">サイドチャット</span>
            </span>
            <span className="codex-tool-bento-kbd">⌥⌘S</span>
          </button>

          <button
            type="button"
            className="codex-tool-bento-card"
            onClick={() => onOpenOrActivateRightTab("subagents")}
          >
            <span className="codex-tool-bento-left">
              <span className="codex-tool-bento-icon"><IconEpic /></span>
              <span className="codex-tool-bento-label">サブエージェント</span>
            </span>
          </button>

          <button
            type="button"
            className="codex-tool-bento-card"
            onClick={() =>
              onOpenOrActivateRightTab("page", { title: "新しいページ" })
            }
          >
            <span className="codex-tool-bento-left">
              <span className="codex-tool-bento-icon">
                <IconPageNote />
              </span>
              <span className="codex-tool-bento-label">新しいページ</span>
            </span>
          </button>

          <button
            type="button"
            className="codex-tool-bento-card"
            style={{ gridColumn: "1 / -1" }}
            onClick={() =>
              onOpenDiffModal(
                activeTitle || repoName,
                currentWorktreeBranch,
                currentWorktreePath
              )
            }
          >
            <span className="codex-tool-bento-left">
              <span className="codex-tool-bento-icon">
                <IconDiff />
              </span>
              <span className="codex-tool-bento-label">全画面Diff</span>
            </span>
          </button>
        </div>
      </div>

      <div>
        <div className="codex-right-section-title">クイックリンク</div>
        <div className="codex-recommended-row">
          {quickLinks.map((rec) => (
            <button
              key={rec.url}
              type="button"
              className="codex-rec-item"
              onClick={() =>
                onBrowserNavigate(rec.url, {
                  tabId: activeTabId,
                  titleHint: rec.title,
                })
              }
            >
              <span className="codex-rec-circle">
                <IconGlobe />
              </span>
              <span className="codex-rec-label">{rec.label}</span>
            </button>
          ))}
        </div>
      </div>

      {browserHistoryItems.length > 0 && <div>
        <div className="codex-right-section-title">最近の項目</div>
        <div className="codex-recent-list">
          {browserHistoryItems.slice(0, 6).map((item) => (
            <button
              key={item.id}
              type="button"
              className="codex-recent-row"
              onClick={() =>
                onBrowserNavigate(item.url, {
                  tabId: activeTabId,
                  titleHint: item.title,
                })
              }
            >
              <span className="codex-recent-icon">
                <IconGlobe />
              </span>
              <span className="codex-recent-main">
                <span className="codex-recent-title">{item.title}</span>
                <span className="codex-recent-sub">{item.domain}</span>
              </span>
              <span className="codex-recent-date">{item.visitedAt}</span>
            </button>
          ))}
        </div>
      </div>}
    </>
  );
};
