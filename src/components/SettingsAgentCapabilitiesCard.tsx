import React from "react";
import type { SettingsModalProps } from "./SettingsModal";
import type { SettingsTabId } from "../types/kanban";

function getCapabilityCategoryBadge(category: string): {
  label: string;
  color: string;
  bg: string;
} {
  switch (category) {
    case "builtin_tool":
      return { label: "標準ツール", color: "#93c5fd", bg: "rgba(59, 130, 246, 0.14)" };
    case "mcp_server":
      return { label: "MCP サーバー", color: "#c4b5fd", bg: "rgba(139, 92, 246, 0.16)" };
    case "subagent":
      return { label: "サブエージェント", color: "#f472b6", bg: "rgba(236, 72, 153, 0.16)" };
    default:
      return { label: "SKILL.md", color: "#fcd34d", bg: "rgba(245, 158, 11, 0.15)" };
  }
}

function isSettingsTabId(value: string): value is SettingsTabId {
  return (
    value === "general" ||
    value === "agents" ||
    value === "browser" ||
    value === "computer_use" ||
    value === "worktree_pr" ||
    value === "smart_archive" ||
    value === "harness" ||
    value === "mcp"
  );
}
import {
  IconCheck,
  IconChevronDown,
  IconClose,
  IconGlobe,
  IconPlus,
  IconPointer,
  IconRefresh,
  IconSubTree,
} from "./Icons";

export type SettingsAgentCapabilitiesCardProps = Pick<
  SettingsModalProps,
  | "toolRegistry"
  | "toolRegistryScopeFilter"
  | "setToolRegistryScopeFilter"
  | "handleToggleCapability"
  | "handleRescanCapabilities"
  | "newCapabilityFormOpen"
  | "setNewCapabilityFormOpen"
  | "newCapName"
  | "setNewCapName"
  | "newCapCategory"
  | "setNewCapCategory"
  | "newCapSource"
  | "setNewCapSource"
  | "newCapDesc"
  | "setNewCapDesc"
  | "newCapTools"
  | "setNewCapTools"
  | "newCapMcpCommand"
  | "setNewCapMcpCommand"
  | "newCapMcpArgs"
  | "setNewCapMcpArgs"
  | "newCapMcpEnv"
  | "setNewCapMcpEnv"
  | "handleRegisterCustomCapability"
  | "handleRemoveCustomCapability"
  | "showRegistryManifestPreview"
  | "setShowRegistryManifestPreview"
  | "toolRegistryManifestPreview"
  | "toolRegistryMcpPreview"
  | "handleSpawnSubagentInWorktree"
  | "openSettingsPopover"
  | "setOpenSettingsPopover"
  | "setBrowserExtensionsSubview"
  | "setSettingsTab"
>;

export const SettingsAgentCapabilitiesCard = React.memo<SettingsAgentCapabilitiesCardProps>(
  ({
    toolRegistry,
    toolRegistryScopeFilter,
    setToolRegistryScopeFilter,
    handleToggleCapability,
    handleRescanCapabilities,
    newCapabilityFormOpen,
    setNewCapabilityFormOpen,
    newCapName,
    setNewCapName,
    newCapCategory,
    setNewCapCategory,
    newCapSource,
    setNewCapSource,
    newCapDesc,
    setNewCapDesc,
    newCapTools,
    setNewCapTools,
    newCapMcpCommand,
    setNewCapMcpCommand,
    newCapMcpArgs,
    setNewCapMcpArgs,
    newCapMcpEnv,
    setNewCapMcpEnv,
    handleRegisterCustomCapability,
    handleRemoveCustomCapability,
    showRegistryManifestPreview,
    setShowRegistryManifestPreview,
    toolRegistryManifestPreview,
    toolRegistryMcpPreview,
    handleSpawnSubagentInWorktree,
    openSettingsPopover,
    setOpenSettingsPopover,
    setBrowserExtensionsSubview,
    setSettingsTab,
  }) => {
    return (
                    <div className="settings-section-card">
                      <div
                        className="settings-section-heading"
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          flexWrap: "wrap",
                          gap: 8,
                        }}
                      >
                        <div
                          style={{
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 8,
                            flexWrap: "wrap",
                          }}
                        >
                          <span>
                            常時利用可能な標準ツール & スキルレジストリ (Unified Tool & Skill Registry)
                          </span>
                          <span
                            className="settings-scope-tag"
                            style={{
                              color: "#6ee7b7",
                              background: "rgba(16, 185, 129, 0.14)",
                            }}
                          >
                            {toolRegistry.filter((c) => c.enabled).length} /{" "}
                            {toolRegistry.length} Opted-In
                          </span>
                        </div>
                        <div
                          style={{
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            flexWrap: "wrap",
                          }}
                        >
                          <button
                            type="button"
                            className="settings-agent-pill-btn"
                            style={{ padding: "4px 10px", fontSize: 11, display: "inline-flex", alignItems: "center", gap: 5 }}
                            onClick={() => void handleRescanCapabilities()}
                            title="ワークスペース (.agents/skills, .claude/skills, .codex/skills, .mcp.json) とグローバル (~/.agents/skills, ~/.claude/skills, ~/.codex/skills, ~/.claude.json, ~/.codex/config.toml) を一括再スキャンします"
                          >
                            <IconRefresh />
                            <span>グローバル & ワークスペース再スキャン</span>
                          </button>
                          <button
                            type="button"
                            className="settings-agent-pill-btn"
                            style={{ padding: "4px 10px", fontSize: 11 }}
                            onClick={() =>
                              setShowRegistryManifestPreview((prev) => !prev)
                            }
                          >
                            {showRegistryManifestPreview
                              ? "注入マニフェストを隠す"
                              : "注入マニフェストを確認"}
                          </button>
                          <button
                            type="button"
                            className="settings-agent-pill-btn active"
                            style={{ padding: "4px 10px", fontSize: 11 }}
                            onClick={() =>
                              setNewCapabilityFormOpen((prev) => !prev)
                            }
                          >
                            {newCapabilityFormOpen ? (
                              <>
                                <IconClose />
                                <span>閉じる</span>
                              </>
                            ) : (
                              <>
                                <IconPlus />
                                <span>ツール / MCP / スキルを追加</span>
                              </>
                            )}
                          </button>
                        </div>
                      </div>

                      <div
                        style={{
                          padding: "8px 14px",
                          fontSize: 11.5,
                          color: "var(--text-secondary)",
                          borderBottom: "1px solid rgba(255,255,255,0.05)",
                          lineHeight: 1.5,
                        }}
                      >
                        内蔵標準ツールに加え、<strong>グローバル環境</strong>（<code>~/.agents/skills</code>・<code>~/.claude/skills</code>・<code>~/.codex/skills</code>・<code>~/.claude.json</code>・<code>~/.codex/config.toml</code>）および<strong>ワークスペース</strong>（<code>.agents/skills/*/SKILL.md</code>・<code>.mcp.json</code>）のスキル・MCP サーバーを自動検出して単一レジストリで一元管理します。ここで{" "}
                        <strong>ON (Opt-In)</strong>{" "}
                        にした機能のみがエージェント起動時のプロンプトマニフェスト・Worktree 内{" "}
                        <code>.mcp.json</code>・<code>.codex/config.toml</code>{" "}
                        へ非破壊マージされ、<strong>OFF (Opt-Out)</strong>{" "}
                        にした項目はプロンプトおよび MCP 実行層の両方でブロックされます。
                      </div>

                      <div
                        style={{
                          padding: "6px 14px",
                          display: "flex",
                          alignItems: "center",
                          gap: 6,
                          flexWrap: "wrap",
                          borderBottom: "1px solid rgba(255,255,255,0.05)",
                          background: "rgba(255,255,255,0.015)",
                        }}
                      >
                        <span
                          style={{
                            fontSize: 11,
                            color: "var(--text-muted)",
                            marginRight: 4,
                          }}
                        >
                          スコープ絞り込み:
                        </span>
                        {(
                          [
                            { id: "all", label: `すべて (${toolRegistry.length})` },
                            {
                              id: "subagent",
                              label: `サブエージェント (${
                                toolRegistry.filter(
                                  (c) => c.category === "subagent"
                                ).length
                              })`,
                            },
                            {
                              id: "global",
                              label: `グローバル (~/) (${
                                toolRegistry.filter((c) =>
                                  (c.source || "").startsWith("global")
                                ).length
                              })`,
                            },
                            {
                              id: "workspace",
                              label: `ワークスペース (${
                                toolRegistry.filter((c) =>
                                  (c.source || "").startsWith("workspace")
                                ).length
                              })`,
                            },
                            {
                              id: "builtin",
                              label: `内蔵標準 (${
                                toolRegistry.filter(
                                  (c) => c.category === "builtin_tool"
                                ).length
                              })`,
                            },
                          ] as const
                        ).map((f) => (
                          <button
                            key={f.id}
                            type="button"
                            className={`settings-agent-pill-btn ${
                              toolRegistryScopeFilter === f.id ? "active" : ""
                            }`}
                            style={{ padding: "2px 9px", fontSize: 10.5 }}
                            onClick={() => setToolRegistryScopeFilter(f.id)}
                          >
                            {f.label}
                          </button>
                        ))}
                      </div>

                      {newCapabilityFormOpen && (
                        <div
                          style={{
                            padding: "12px 14px",
                            background: "rgba(59, 130, 246, 0.06)",
                            borderBottom: "1px solid rgba(59, 130, 246, 0.2)",
                            display: "flex",
                            flexDirection: "column",
                            gap: 10,
                          }}
                        >
                          <div
                            style={{
                              fontSize: 12,
                              fontWeight: 600,
                              color: "#93c5fd",
                            }}
                          >
                            新規ツール / MCP サーバー / SKILL.md / サブエージェントを標準レジストリへ登録
                          </div>
                          <div
                            style={{
                              display: "grid",
                              gridTemplateColumns: "1fr 220px",
                              gap: 8,
                            }}
                          >
                            <input
                              type="text"
                              className="settings-text-input"
                              placeholder="名称"
                              value={newCapName}
                              onChange={(e) => setNewCapName(e.target.value)}
                            />
                            <div className="codex-inline-popover-anchor">
                              <button
                                type="button"
                                className="settings-custom-select-btn"
                                onClick={() =>
                                  setOpenSettingsPopover((p) =>
                                    p === "new_cap_category"
                                      ? null
                                      : "new_cap_category"
                                  )
                                }
                              >
                                <span>
                                  {newCapCategory === "mcp_server"
                                    ? "MCP サーバー"
                                    : newCapCategory === "agent_skill"
                                    ? "エージェントスキル"
                                    : newCapCategory === "subagent"
                                    ? "サブエージェント"
                                    : "標準ツール"}
                                </span>
                                <IconChevronDown />
                              </button>
                              {openSettingsPopover === "new_cap_category" && (
                                <>
                                  <div
                                    className="popover-click-backdrop"
                                    onClick={() => setOpenSettingsPopover(null)}
                                  />
                                  <div
                                    className="codex-inline-popover"
                                    style={{ minWidth: 220, right: 0 }}
                                    onClick={(e) => e.stopPropagation()}
                                  >
                                    {(
                                      [
                                        { id: "mcp_server", label: "MCP サーバー (mcp_server)" },
                                        { id: "agent_skill", label: "エージェントスキル (SKILL.md)" },
                                        { id: "subagent", label: "サブエージェント (agents/*.md)" },
                                        { id: "builtin_tool", label: "標準ツール (builtin_tool)" },
                                      ] as const
                                    ).map((opt) => (
                                      <button
                                        key={opt.id}
                                        type="button"
                                        className={`codex-popover-option ${
                                          newCapCategory === opt.id ? "active" : ""
                                        }`}
                                        onClick={() => {
                                          setNewCapCategory(opt.id);
                                          setOpenSettingsPopover(null);
                                        }}
                                      >
                                        <span>{opt.label}</span>
                                        {newCapCategory === opt.id && (
                                          <span className="codex-check"><IconCheck /></span>
                                        )}
                                      </button>
                                    ))}
                                  </div>
                                </>
                              )}
                            </div>
                          </div>
                          <input
                            type="text"
                            className="settings-text-input"
                            placeholder="用途・説明を入力"
                            value={newCapDesc}
                            onChange={(e) => setNewCapDesc(e.target.value)}
                          />
                          {newCapCategory === "mcp_server" ? (
                            <>
                              <div
                                style={{
                                  display: "grid",
                                  gridTemplateColumns: "1fr 1fr",
                                  gap: 8,
                                }}
                              >
                                <input
                                  type="text"
                                  className="settings-text-input"
                                  placeholder="コマンドまたは URL"
                                  value={newCapMcpCommand}
                                  onChange={(e) =>
                                    setNewCapMcpCommand(e.target.value)
                                  }
                                />
                                <input
                                  type="text"
                                  className="settings-text-input"
                                  placeholder="引数（スペース区切り）"
                                  value={newCapMcpArgs}
                                  onChange={(e) =>
                                    setNewCapMcpArgs(e.target.value)
                                  }
                                />
                              </div>
                              <input
                                type="text"
                                className="settings-text-input"
                                placeholder="環境変数（任意）"
                                value={newCapMcpEnv}
                                onChange={(e) =>
                                  setNewCapMcpEnv(e.target.value)
                                }
                              />
                            </>
                          ) : (
                            <input
                              type="text"
                              className="settings-text-input"
                              placeholder="定義ファイルパス"
                              value={newCapSource}
                              onChange={(e) => setNewCapSource(e.target.value)}
                            />
                          )}
                          <div
                            style={{
                              display: "flex",
                              alignItems: "center",
                              gap: 8,
                            }}
                          >
                            <input
                              type="text"
                              className="settings-text-input"
                              style={{ flex: 1 }}
                              placeholder="ツール名（カンマ区切り）"
                              value={newCapTools}
                              onChange={(e) => setNewCapTools(e.target.value)}
                            />
                            <button
                              type="button"
                              className="settings-agent-pill-btn active"
                              style={{ padding: "6px 14px", flexShrink: 0 }}
                              onClick={() => void handleRegisterCustomCapability()}
                            >
                              レジストリに追加
                            </button>
                          </div>
                        </div>
                      )}

                      {showRegistryManifestPreview && (
                        <div
                          style={{
                            padding: "10px 14px",
                            background: "rgba(15, 23, 42, 0.65)",
                            borderBottom: "1px solid rgba(255,255,255,0.06)",
                            display: "flex",
                            flexDirection: "column",
                            gap: 8,
                          }}
                        >
                          <div
                            style={{
                              fontSize: 11,
                              fontWeight: 600,
                              color: "#93c5fd",
                            }}
                          >
                            エージェント起動時プロンプト注入プレビュー (Opt-In 済みの項目のみ出力)
                          </div>
                          <pre
                            style={{
                              margin: 0,
                              padding: "8px 10px",
                              borderRadius: 6,
                              background: "rgba(0,0,0,0.4)",
                              color: "#e2e8f0",
                              fontSize: 10.5,
                              maxHeight: 180,
                              overflow: "auto",
                              whiteSpace: "pre-wrap",
                            }}
                          >
                            {toolRegistryManifestPreview ||
                              `[Enabled Agent Tools & Skills — Unified Registry (${
                                toolRegistry.filter((c) => c.enabled).length
                              } active)]\n` +
                                toolRegistry
                                  .filter((c) => c.enabled)
                                  .map(
                                    (c) =>
                                      `- ${c.name} [${c.id}]: ${c.description} (tools: ${c.tools.join(", ")})`
                                  )
                                  .join("\n")}
                          </pre>
                          {toolRegistryMcpPreview && (
                            <>
                              <div
                                style={{
                                  fontSize: 11,
                                  fontWeight: 600,
                                  color: "#6ee7b7",
                                }}
                              >
                                自動生成される Worktree <code>.mcp.json</code>
                              </div>
                              <pre
                                style={{
                                  margin: 0,
                                  padding: "8px 10px",
                                  borderRadius: 6,
                                  background: "rgba(0,0,0,0.4)",
                                  color: "#a7f3d0",
                                  fontSize: 10.5,
                                  maxHeight: 140,
                                  overflow: "auto",
                                  whiteSpace: "pre-wrap",
                                }}
                              >
                                {toolRegistryMcpPreview}
                              </pre>
                            </>
                          )}
                        </div>
                      )}

                      {toolRegistry
                        .filter((cap) => {
                          if (toolRegistryScopeFilter === "subagent") {
                            return cap.category === "subagent";
                          }
                          if (toolRegistryScopeFilter === "global") {
                            return (cap.source || "").startsWith("global");
                          }
                          if (toolRegistryScopeFilter === "workspace") {
                            return (cap.source || "").startsWith("workspace");
                          }
                          if (toolRegistryScopeFilter === "builtin") {
                            return cap.category === "builtin_tool";
                          }
                          return true;
                        })
                        // eslint-disable-next-line complexity -- ツール/MCP/サブエージェント項目の状態バッジ・操作ボタン描画のため許容
                        .map((cap) => {
                          const categoryBadge = getCapabilityCategoryBadge(cap.category);
                          const isGlobal = (cap.source || "").startsWith(
                            "global"
                          );
                          const isWorkspace = (cap.source || "").startsWith(
                            "workspace"
                          );
                          return (
                            <div key={cap.id} className="settings-row">
                              <div
                                style={{
                                  flex: 1,
                                  minWidth: 0,
                                  paddingRight: 12,
                                }}
                              >
                                <div
                                  className="settings-row-label"
                                  style={{
                                    display: "flex",
                                    alignItems: "center",
                                    gap: 6,
                                    flexWrap: "wrap",
                                  }}
                                >
                                  {cap.id === "browser_use" ? (
                                    <IconGlobe />
                                  ) : cap.id === "computer_use" ? (
                                    <IconPointer />
                                  ) : cap.category === "subagent" ? (
                                    <IconSubTree />
                                  ) : null}
                                  <span>{cap.name}</span>
                                  <span
                                    className="settings-scope-tag"
                                    style={{
                                      color: categoryBadge.color,
                                      background: categoryBadge.bg,
                                      fontSize: 10,
                                      padding: "1px 6px",
                                    }}
                                  >
                                    {categoryBadge.label}
                                  </span>
                                  {(isGlobal || isWorkspace) && (
                                    <span
                                      className="settings-scope-tag"
                                      style={{
                                        color: isGlobal ? "#67e8f9" : "#a5b4fc",
                                        background: isGlobal
                                          ? "rgba(6, 182, 212, 0.16)"
                                          : "rgba(99, 102, 241, 0.16)",
                                        fontSize: 10,
                                        padding: "1px 6px",
                                      }}
                                    >
                                      {isGlobal
                                        ? "グローバル (~/)"
                                        : "ワークスペース"}
                                    </span>
                                  )}
                                  <code
                                    style={{
                                      fontSize: 10,
                                      color: "var(--text-muted)",
                                      background: "rgba(255,255,255,0.04)",
                                      padding: "1px 5px",
                                      borderRadius: 4,
                                    }}
                                  >
                                    {cap.source}
                                  </code>
                                </div>
                              <div className="settings-row-desc">
                                {cap.description}
                              </div>
                              {cap.tools.length > 0 && (
                                <div
                                  style={{
                                    display: "flex",
                                    alignItems: "center",
                                    gap: 4,
                                    flexWrap: "wrap",
                                    marginTop: 5,
                                  }}
                                >
                                  {cap.tools.map((toolName) => (
                                    <code
                                      key={toolName}
                                      style={{
                                        fontSize: 10,
                                        padding: "1px 6px",
                                        borderRadius: 4,
                                        background: cap.enabled
                                          ? "rgba(16, 185, 129, 0.1)"
                                          : "rgba(255, 255, 255, 0.04)",
                                        color: cap.enabled
                                          ? "#6ee7b7"
                                          : "var(--text-muted)",
                                        border: cap.enabled
                                          ? "1px solid rgba(16, 185, 129, 0.25)"
                                          : "1px solid rgba(255, 255, 255, 0.06)",
                                      }}
                                    >
                                      {toolName}
                                    </code>
                                  ))}
                                </div>
                              )}
                            </div>
                            <div
                              style={{
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 8,
                                flexShrink: 0,
                              }}
                            >
                              {cap.category === "subagent" && (
                                <button
                                  type="button"
                                  className="settings-agent-pill-btn"
                                  style={{
                                    padding: "4px 10px",
                                    whiteSpace: "nowrap",
                                    color: "#f9a8d4",
                                    borderColor: "rgba(236, 72, 153, 0.35)",
                                  }}
                                  onClick={() =>
                                    void handleSpawnSubagentInWorktree({
                                      subagentName: cap.name,
                                      description: cap.description,
                                    })
                                  }
                                >
                                  Worktreeで起動
                                </button>
                              )}
                              {cap.settingsTab && (
                                <button
                                  type="button"
                                  className="settings-agent-pill-btn"
                                  style={{
                                    padding: "4px 10px",
                                    whiteSpace: "nowrap",
                                  }}
                                  onClick={() => {
                                    if (cap.settingsTab === "browser") {
                                      setBrowserExtensionsSubview(false);
                                    }
                                    if (cap.settingsTab && isSettingsTabId(cap.settingsTab)) {
                                      setSettingsTab(cap.settingsTab);
                                    }
                                  }}
                                >
                                  詳細設定を開く
                                </button>
                              )}
                              {cap.removable && (
                                <button
                                  type="button"
                                  className="settings-agent-pill-btn"
                                  style={{
                                    padding: "4px 8px",
                                    color: "#fca5a5",
                                    borderColor: "rgba(239, 68, 68, 0.3)",
                                  }}
                                  onClick={() =>
                                    void handleRemoveCustomCapability(
                                      cap.id,
                                      cap.name
                                    )
                                  }
                                >
                                  削除
                                </button>
                              )}
                              <button
                                type="button"
                                role="switch"
                                aria-checked={cap.enabled}
                                title={
                                  cap.enabled
                                    ? `${cap.name} を無効化 (Opt-Out)`
                                    : `${cap.name} を有効化 (Opt-In)`
                                }
                                className={`settings-toggle-switch ${
                                  cap.enabled ? "on" : ""
                                }`}
                                style={{ flexShrink: 0 }}
                                onClick={() =>
                                  void handleToggleCapability(
                                    cap.id,
                                    !cap.enabled
                                  )
                                }
                              >
                                <span className="settings-toggle-knob" />
                              </button>
                            </div>
                          </div>
                        );
                      })}
                    </div>
    );
  }
);
