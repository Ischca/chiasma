import React from "react";
import type { SettingsTabId } from "../types/kanban";
import { IconChevronRight, IconSettings } from "./Icons";

export interface SettingsLeftRailProps {
  settingsTab: SettingsTabId;
  setSettingsTab: React.Dispatch<React.SetStateAction<SettingsTabId>>;
  setBrowserExtensionsSubview: React.Dispatch<React.SetStateAction<boolean>>;
  compressedCount: number;
  lessonsCount: number;
}

export const SettingsLeftRail = React.memo<SettingsLeftRailProps>(
  ({
    settingsTab,
    setSettingsTab,
    setBrowserExtensionsSubview,
    compressedCount,
    lessonsCount,
  }) => {
    const navItems = [
      { id: "general", label: "一般・ショートカット" },
      { id: "reply_display", label: "応答の表示" },
      { id: "agents", label: "エージェント & CLI" },
      { id: "chia", label: "Chia" },
      { id: "browser", label: "ブラウザ" },
      { id: "computer_use", label: "コンピューターの使用" },
      { id: "worktree_pr", label: "Worktree & 自動修復" },
      {
        id: "smart_archive",
        label: "スマート圧縮",
        badge: compressedCount > 0 ? `${compressedCount}` : undefined,
      },
      {
        id: "harness",
        label: "ハーネス (Harness²)",
        badge: lessonsCount > 0 ? `+${lessonsCount}` : undefined,
      },
      { id: "mcp", label: "MCP & 外部連携" },
    ] as const;

    return (
      <aside className="settings-left-rail">
        <div className="settings-rail-header">
          <span className="settings-rail-title">
            <IconSettings /> 設定
          </span>
          <span className="settings-rail-kbd">⌘,</span>
        </div>

        {navItems.map((nav) => (
          <button
            key={nav.id}
            type="button"
            className={`settings-nav-btn ${settingsTab === nav.id ? "active" : ""}`}
            onClick={() => {
              setBrowserExtensionsSubview(false);
              setSettingsTab(nav.id);
            }}
          >
            <span>{nav.label}</span>
            {"badge" in nav && nav.badge && (
              <span className="settings-nav-badge">{nav.badge}</span>
            )}
          </button>
        ))}

        <div className="settings-rail-footer">
          <span>自動保存有効</span>
          <span className="settings-rail-kbd">ESC</span>
        </div>
      </aside>
    );
  }
);

export interface SettingsPaneHeaderProps {
  settingsTab: SettingsTabId;
  browserExtensionsSubview: boolean;
  setBrowserExtensionsSubview: React.Dispatch<React.SetStateAction<boolean>>;
  onClose: () => void;
}

const TAB_SUBTITLES: Record<Exclude<SettingsTabId, "browser">, string> = {
  general: "ワークスペースの基本挙動・通知ポリシー・キーボードショートカット",
  reply_display: "エージェントの応答を読みやすい形と言語にそろえて表示します",
  agents: "役割別のデフォルト担当エージェントとローカルCLIバイナリの検出状態",
  chia: "標準統括 Bot Chia の使用モデル・カルテ学習・外見設定（Bot作成や役割設定は不要です）",
  computer_use:
    "エージェントによる macOS デスクトップ・ネイティブアプリの常時利用ツール (Computer Use / cua-driver) 設定",
  worktree_pr: "ブランチ分離ポリシーとCI失敗・マージ競合時の異種エージェント自動修復",
  smart_archive: "判断待ちを保護しつつ完了済みセッションを全文検索・即復元可能なカプセルに圧縮",
  harness: "判断履歴や検証結果から自動更新される8つのハーネス要素",
  mcp: "内蔵ローカルMCPサーバーとGitHub Issues / PR 双方向同期",
};

const TAB_TITLES: Record<Exclude<SettingsTabId, "browser">, string> = {
  general: "一般・ショートカット",
  reply_display: "応答の表示",
  agents: "エージェント & CLI ツールチェーン",
  chia: "Chia (標準統括 Bot)",
  computer_use: "コンピューターの使用",
  worktree_pr: "Git Worktree & Self-Healing PR",
  smart_archive: "スマートセッション圧縮 (Arc-style Archive)",
  harness: "自己進化ハーネス (Harness² Engine)",
  mcp: "MCP サーバー & 外部連携",
};

export const SettingsPaneHeader = React.memo<SettingsPaneHeaderProps>(
  ({ settingsTab, browserExtensionsSubview, setBrowserExtensionsSubview, onClose }) => {
    const subtitle =
      settingsTab === "browser"
        ? browserExtensionsSubview
          ? "アプリ内ブラウザで利用する Chrome 互換拡張機能の管理"
          : "アプリ内ブラウザの設定と、エージェントによるブラウザ操作 (Browser Use) のグローバル権限管理"
        : TAB_SUBTITLES[settingsTab];

    return (
      <div className="settings-pane-header">
        <div className="settings-pane-header-main">
          <h3 className="settings-pane-title">
            {settingsTab === "browser" ? (
              browserExtensionsSubview ? (
                <span style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
                  <button
                    type="button"
                    onClick={() => setBrowserExtensionsSubview(false)}
                    style={{
                      background: "none",
                      border: "none",
                      color: "#a1a1aa",
                      fontSize: "inherit",
                      fontWeight: "inherit",
                      cursor: "pointer",
                      padding: 0,
                    }}
                  >
                    ブラウザ
                  </button>
                  <span style={{ color: "#71717a", display: "inline-flex" }}>
                    <IconChevronRight />
                  </span>
                  <span>拡張機能</span>
                </span>
              ) : (
                "ブラウザ"
              )
            ) : (
              TAB_TITLES[settingsTab]
            )}
          </h3>
          <div className="settings-pane-subtitle">{subtitle}</div>
        </div>
        <button
          type="button"
          className="header-ghost-icon-btn"
          data-testid="settings-modal-close"
          onClick={onClose}
        >
          閉じる
        </button>
      </div>
    );
  }
);
