import React from "react";
import type { SettingsModalProps } from "./SettingsModal";
import {
  MASTER_MODEL_CATALOG,
  UNIFIED_MODEL_CATALOG,
  formatModelEffortBadge,
  getModelSpecById,
} from "../lib/modelCatalog";
import { IconRefresh, IconSparkles } from "./Icons";
import { SettingsAgentCapabilitiesCard } from "./SettingsAgentCapabilitiesCard";

export type SettingsAgentsTabProps = Pick<
  SettingsModalProps,
  | "toolchains"
  | "rescanningToolchains"
  | "onRescanToolchains"
  | "providerStatuses"
  | "providerRefreshing"
  | "refreshProviderStatuses"
  | "ignoredUnknownModels"
  | "defaultConductorAgent"
  | "setDefaultConductorAgent"
  | "defaultConductorModelId"
  | "setDefaultConductorModelId"
  | "defaultConductorEffort"
  | "setDefaultConductorEffort"
  | "defaultWorkerAgent"
  | "setDefaultWorkerAgent"
  | "defaultWorkerModelId"
  | "setDefaultWorkerModelId"
  | "defaultWorkerEffort"
  | "setDefaultWorkerEffort"
  | "defaultReviewerAgent"
  | "setDefaultReviewerAgent"
  | "defaultReviewerModelId"
  | "setDefaultReviewerModelId"
  | "defaultReviewerEffort"
  | "setDefaultReviewerEffort"
  | "lightweightModelId"
  | "setLightweightModelId"
  | "lightweightEffort"
  | "setLightweightEffort"
  | "setSideChatModelId"
  | "setSideChatEffort"
  | "updateStandardSelection"
  | "updateExecutionRoleSelection"
  | "openSettingsPopover"
  | "setOpenSettingsPopover"
  | "setBrowserExtensionsSubview"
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
  | "setSettingsTab"
>;

function formatProviderResetTime(epoch: number | null | undefined): string | null {
  if (typeof epoch !== "number" || epoch <= 0) return null;
  return new Date(epoch * 1000).toLocaleString("ja-JP", {
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export const SettingsAgentsTab = React.memo<SettingsAgentsTabProps>((props) => {
  const {
    toolchains,
    rescanningToolchains,
    onRescanToolchains,
    providerStatuses,
    providerRefreshing,
    refreshProviderStatuses,
    ignoredUnknownModels,
    defaultConductorAgent,
    setDefaultConductorAgent,
    defaultConductorModelId,
    setDefaultConductorModelId,
    defaultConductorEffort,
    setDefaultConductorEffort,
    defaultWorkerAgent,
    setDefaultWorkerAgent,
    defaultWorkerModelId,
    setDefaultWorkerModelId,
    defaultWorkerEffort,
    setDefaultWorkerEffort,
    defaultReviewerAgent,
    setDefaultReviewerAgent,
    defaultReviewerModelId,
    setDefaultReviewerModelId,
    defaultReviewerEffort,
    setDefaultReviewerEffort,
    lightweightModelId,
    setLightweightModelId,
    lightweightEffort,
    setLightweightEffort,
    setSideChatModelId,
    setSideChatEffort,
    updateStandardSelection,
    updateExecutionRoleSelection,
  } = props;

  return (
    <>
                  <>
                    <div className="settings-section-card provider-quota-card">
                      <div className="settings-section-heading">
                        <span>各プロバイダーのログイン状態と利用量・クォータ残量</span>
                        <button
                          type="button"
                          className="settings-action-outline-btn"
                          disabled={providerRefreshing}
                          onClick={() => void refreshProviderStatuses(true)}
                        >
                          {providerRefreshing ? "確認中…" : "ログイン・残量を更新"}
                        </button>
                      </div>
                      {(providerStatuses.length > 0
                        ? providerStatuses
                        : [
                            {
                              id: "codex" as const,
                              display_name: "OpenAI Codex",
                              available: false,
                              logged_in: false,
                              auth_method: "none",
                              usage_summary: "取得中…",
                              login_command_hint: "codex login",
                            },
                            {
                              id: "claude_code" as const,
                              display_name: "Anthropic Claude Code",
                              available: false,
                              logged_in: false,
                              auth_method: "none",
                              usage_summary: "取得中…",
                              login_command_hint: "claude auth login",
                            },
                            {
                              id: "antigravity" as const,
                              display_name: "Google Antigravity",
                              available: false,
                              logged_in: false,
                              auth_method: "none",
                              usage_summary: "取得中…",
                              login_command_hint: "agy",
                            },
                          ]
                      ).map((p) => {
                        const resetStr = formatProviderResetTime(p.resets_at_epoch);
                        return (
                          <div key={p.id} className="provider-status-row">
                            <div className="provider-status-main">
                              <div className="provider-status-title-row">
                                <span
                                  className={`provider-status-indicator ${
                                    p.logged_in ? "ok" : "warn"
                                  }`}
                                />
                                <span className="settings-row-label">
                                  {p.display_name}
                                </span>
                                {p.plan_label && (
                                  <span className="provider-plan-chip">
                                    {p.plan_label}
                                  </span>
                                )}
                                <span
                                  className={`settings-scope-tag ${
                                    p.logged_in
                                      ? "provider-tag-ok"
                                      : "provider-tag-warn"
                                  }`}
                                >
                                  {!p.available
                                    ? "CLI未検出"
                                    : p.logged_in
                                    ? "ログイン済"
                                    : "未ログイン"}
                                </span>
                              </div>
                              <div className="provider-status-sub">
                                {p.account_email && (
                                  <span className="provider-account-email">
                                    {p.account_email} ·{" "}
                                  </span>
                                )}
                                <span>{p.usage_summary}</span>
                                {resetStr && (
                                  <span> · リセット {resetStr}</span>
                                )}
                                {!p.logged_in && p.available && (
                                  <span>
                                    {" "}
                                    · ターミナルで <code>{p.login_command_hint}</code>
                                  </span>
                                )}
                              </div>
                              {typeof p.remaining_percent === "number" && (
                                <div className="provider-quota-bar-wrap">
                                  <div className="provider-quota-bar-track">
                                    <div
                                      className="provider-quota-bar-fill"
                                      style={{
                                        width: `${p.remaining_percent}%`,
                                      }}
                                    />
                                  </div>
                                  <span className="provider-quota-pct">
                                    残り {p.remaining_percent}%
                                  </span>
                                </div>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>
                          役割別モデル & 推論エフォート設定 (Model & Reasoning Effort)
                        </span>
                        <span className="settings-scope-tag">
                          Tier 1 · Global (Composerから即時切替可)
                        </span>
                      </div>

                      {/* 1. Worker Role */}
                      {(() => {
                        const workerSpec = getModelSpecById(
                          defaultWorkerModelId,
                          defaultWorkerAgent
                        );
                        return (
                          <div className="settings-role-model-block">
                            <div className="settings-role-model-header">
                              <div>
                                <div className="settings-row-label">
                                  1. 実装・作業エージェント (Implementation Worker)
                                </div>
                                <div className="settings-row-desc">
                                  独立Worktreeでのコード編集・テスト実行を担当するメインモデル ({workerSpec.effortMechanismLabel})
                                </div>
                              </div>
                              <span className="settings-role-model-badge">
                                現在:{" "}
                                {formatModelEffortBadge(
                                  defaultWorkerModelId,
                                  defaultWorkerEffort,
                                  defaultWorkerAgent
                                )}
                              </span>
                            </div>
                            <div className="settings-role-controls-row">
                              <div className="settings-agent-pill-group">
                                {UNIFIED_MODEL_CATALOG.map((m) => (
                                  <button
                                    key={m.id}
                                    type="button"
                                    className={`settings-agent-pill-btn ${
                                      defaultWorkerModelId === m.id
                                        ? "active"
                                        : ""
                                    }`}
                                    onClick={() => {
                                      const nextEff =
                                        m.supportedEfforts.includes(
                                          defaultWorkerEffort
                                        )
                                          ? defaultWorkerEffort
                                          : m.defaultEffort;
                                      setDefaultWorkerModelId(m.id);
                                      setDefaultWorkerAgent(m.agent);
                                      setDefaultWorkerEffort(nextEff);
                                      updateStandardSelection(
                                        m.id,
                                        nextEff
                                      );
                                    }}
                                  >
                                    {m.shortLabel}
                                  </button>
                                ))}
                              </div>
                              <div className="unified-effort-segmented-bar compact">
                                {workerSpec.effortOptions.map((eff) => (
                                  <button
                                    key={eff.id}
                                    type="button"
                                    className={`unified-effort-seg-btn ${
                                      defaultWorkerEffort === eff.id
                                        ? "active"
                                        : ""
                                    }`}
                                    title={`${eff.description} (${eff.cliFlagPreview})`}
                                    onClick={() => {
                                      setDefaultWorkerEffort(eff.id);
                                      updateStandardSelection(
                                        defaultWorkerModelId,
                                        eff.id
                                      );
                                    }}
                                  >
                                    <span className="unified-effort-seg-main">
                                      {eff.label}
                                    </span>
                                  </button>
                                ))}
                              </div>
                            </div>
                          </div>
                        );
                      })()}

                      {/* 2. Conductor Role */}
                      {(() => {
                        const conductorSpec = getModelSpecById(
                          defaultConductorModelId,
                          defaultConductorAgent
                        );
                        return (
                          <div className="settings-role-model-block">
                            <div className="settings-role-model-header">
                              <div>
                                <div className="settings-row-label">
                                  2. 状況整理・統括オーケストレーター (Conductor)
                                </div>
                                <div className="settings-row-desc">
                                  Epic全体のアーキテクチャ設計・Worktreeサブタスク分解を担当 ({conductorSpec.effortMechanismLabel})
                                </div>
                              </div>
                              <span className="settings-role-model-badge">
                                現在:{" "}
                                {formatModelEffortBadge(
                                  defaultConductorModelId,
                                  defaultConductorEffort,
                                  defaultConductorAgent
                                )}
                              </span>
                            </div>
                            <div className="settings-role-controls-row">
                              <div className="settings-agent-pill-group">
                                {UNIFIED_MODEL_CATALOG.map((m) => (
                                  <button
                                    key={m.id}
                                    type="button"
                                    className={`settings-agent-pill-btn ${
                                      defaultConductorModelId === m.id
                                        ? "active"
                                        : ""
                                    }`}
                                    onClick={() => {
                                      const nextEff =
                                        m.supportedEfforts.includes(
                                          defaultConductorEffort
                                        )
                                          ? defaultConductorEffort
                                          : m.defaultEffort;
                                      setDefaultConductorModelId(m.id);
                                      setDefaultConductorAgent(m.agent);
                                      setDefaultConductorEffort(nextEff);
                                      updateExecutionRoleSelection(
                                        "planner",
                                        m.id,
                                        nextEff
                                      );
                                    }}
                                  >
                                    {m.shortLabel}
                                  </button>
                                ))}
                              </div>
                              <div className="unified-effort-segmented-bar compact">
                                {conductorSpec.effortOptions.map((eff) => (
                                  <button
                                    key={eff.id}
                                    type="button"
                                    className={`unified-effort-seg-btn ${
                                      defaultConductorEffort === eff.id
                                        ? "active"
                                        : ""
                                    }`}
                                    title={`${eff.description} (${eff.cliFlagPreview})`}
                                    onClick={() => {
                                      setDefaultConductorEffort(eff.id);
                                      updateExecutionRoleSelection(
                                        "planner",
                                        undefined,
                                        eff.id
                                      );
                                    }}
                                  >
                                    <span className="unified-effort-seg-main">
                                      {eff.label}
                                    </span>
                                  </button>
                                ))}
                              </div>
                            </div>
                          </div>
                        );
                      })()}

                      {/* 3. Reviewer / Self-Healer Role */}
                      {(() => {
                        const reviewerSpec = getModelSpecById(
                          defaultReviewerModelId,
                          defaultReviewerAgent
                        );
                        return (
                          <div className="settings-role-model-block">
                            <div className="settings-role-model-header">
                              <div>
                                <div className="settings-row-label">
                                  3. レビュー・CI自動修復エージェント (Reviewer / Self-Healer)
                                </div>
                                <div className="settings-row-desc">
                                  異種エージェントによるPR差分監査・コンフリクト/CI失敗の自動修復を担当 ({reviewerSpec.effortMechanismLabel})
                                </div>
                              </div>
                              <span className="settings-role-model-badge">
                                現在:{" "}
                                {formatModelEffortBadge(
                                  defaultReviewerModelId,
                                  defaultReviewerEffort,
                                  defaultReviewerAgent
                                )}
                              </span>
                            </div>
                            <div className="settings-role-controls-row">
                              <div className="settings-agent-pill-group">
                                {UNIFIED_MODEL_CATALOG.map((m) => (
                                  <button
                                    key={m.id}
                                    type="button"
                                    className={`settings-agent-pill-btn ${
                                      defaultReviewerModelId === m.id
                                        ? "active"
                                        : ""
                                    }`}
                                    onClick={() => {
                                      const nextEff =
                                        m.supportedEfforts.includes(
                                          defaultReviewerEffort
                                        )
                                          ? defaultReviewerEffort
                                          : m.defaultEffort;
                                      setDefaultReviewerModelId(m.id);
                                      setDefaultReviewerAgent(m.agent);
                                      setDefaultReviewerEffort(nextEff);
                                    }}
                                  >
                                    {m.shortLabel}
                                  </button>
                                ))}
                              </div>
                              <div className="unified-effort-segmented-bar compact">
                                {reviewerSpec.effortOptions.map((eff) => (
                                  <button
                                    key={eff.id}
                                    type="button"
                                    className={`unified-effort-seg-btn ${
                                      defaultReviewerEffort === eff.id
                                        ? "active"
                                        : ""
                                    }`}
                                    title={`${eff.description} (${eff.cliFlagPreview})`}
                                    onClick={() =>
                                      setDefaultReviewerEffort(eff.id)
                                    }
                                  >
                                    <span className="unified-effort-seg-main">
                                      {eff.label}
                                    </span>
                                  </button>
                                ))}
                              </div>
                            </div>
                          </div>
                        );
                      })()}

                      {/* 4. Session Titling, Branch Slug, 3-Line Summary, Smart Compression Role */}
                      {(() => {
                        const utilSpec = getModelSpecById(lightweightModelId);
                        return (
                          <div
                            className="settings-role-model-block"
                            style={{
                              background: "rgba(56, 189, 248, 0.05)",
                              border: "1px solid rgba(56, 189, 248, 0.22)",
                              borderRadius: 8,
                              padding: "10px 12px",
                            }}
                          >
                            <div className="settings-role-model-header">
                              <div>
                                <div
                                  className="settings-row-label"
                                  style={{ color: "#bae6fd", display: "inline-flex", alignItems: "center", gap: 6 }}
                                >
                                  <IconSparkles />
                                  <span>4. セッションタイトル・ブランチ名・3行サマリ・スマート圧縮生成</span>
                                </div>
                                <div className="settings-row-desc">
                                  セッション作成時・ターン完了時・スマート圧縮時に自動生成を担当 ({utilSpec.effortMechanismLabel})
                                </div>
                              </div>
                              <span className="settings-role-model-badge" style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                                <IconSparkles />
                                <span>
                                  {formatModelEffortBadge(
                                    lightweightModelId,
                                    lightweightEffort
                                  )}
                                </span>
                              </span>
                            </div>
                            <div className="settings-role-controls-row">
                              <div className="settings-agent-pill-group">
                                {UNIFIED_MODEL_CATALOG.map((m) => (
                                  <button
                                    key={m.id}
                                    type="button"
                                    className={`settings-agent-pill-btn ${
                                      lightweightModelId === m.id
                                        ? "active"
                                        : ""
                                    }`}
                                    onClick={() => {
                                      const nextEff =
                                        m.supportedEfforts.includes(
                                          lightweightEffort
                                        )
                                          ? lightweightEffort
                                          : m.defaultEffort;
                                      setLightweightModelId(m.id);
                                      setLightweightEffort(nextEff);
                                      setSideChatModelId(m.id);
                                      setSideChatEffort(nextEff);
                                    }}
                                  >
                                    {m.shortLabel}
                                  </button>
                                ))}
                              </div>
                              <div className="unified-effort-segmented-bar compact">
                                {utilSpec.effortOptions.map((eff) => (
                                  <button
                                    key={eff.id}
                                    type="button"
                                    className={`unified-effort-seg-btn ${
                                      lightweightEffort === eff.id
                                        ? "active"
                                        : ""
                                    }`}
                                    title={`${eff.description} (${eff.cliFlagPreview})`}
                                    onClick={() => {
                                      setLightweightEffort(eff.id);
                                      setSideChatEffort(eff.id);
                                    }}
                                  >
                                    <span className="unified-effort-seg-main">
                                      {eff.label}
                                    </span>
                                  </button>
                                ))}
                              </div>
                            </div>
                          </div>
                        );
                      })()}
                    </div>

      <SettingsAgentCapabilitiesCard
        toolRegistry={props.toolRegistry}
        toolRegistryScopeFilter={props.toolRegistryScopeFilter}
        setToolRegistryScopeFilter={props.setToolRegistryScopeFilter}
        handleToggleCapability={props.handleToggleCapability}
        handleRescanCapabilities={props.handleRescanCapabilities}
        newCapabilityFormOpen={props.newCapabilityFormOpen}
        setNewCapabilityFormOpen={props.setNewCapabilityFormOpen}
        newCapName={props.newCapName}
        setNewCapName={props.setNewCapName}
        newCapCategory={props.newCapCategory}
        setNewCapCategory={props.setNewCapCategory}
        newCapSource={props.newCapSource}
        setNewCapSource={props.setNewCapSource}
        newCapDesc={props.newCapDesc}
        setNewCapDesc={props.setNewCapDesc}
        newCapTools={props.newCapTools}
        setNewCapTools={props.setNewCapTools}
        newCapMcpCommand={props.newCapMcpCommand}
        setNewCapMcpCommand={props.setNewCapMcpCommand}
        newCapMcpArgs={props.newCapMcpArgs}
        setNewCapMcpArgs={props.setNewCapMcpArgs}
        newCapMcpEnv={props.newCapMcpEnv}
        setNewCapMcpEnv={props.setNewCapMcpEnv}
        handleRegisterCustomCapability={props.handleRegisterCustomCapability}
        handleRemoveCustomCapability={props.handleRemoveCustomCapability}
        showRegistryManifestPreview={props.showRegistryManifestPreview}
        setShowRegistryManifestPreview={props.setShowRegistryManifestPreview}
        toolRegistryManifestPreview={props.toolRegistryManifestPreview}
        toolRegistryMcpPreview={props.toolRegistryMcpPreview}
        handleSpawnSubagentInWorktree={props.handleSpawnSubagentInWorktree}
        openSettingsPopover={props.openSettingsPopover}
        setOpenSettingsPopover={props.setOpenSettingsPopover}
        setBrowserExtensionsSubview={props.setBrowserExtensionsSubview}
        setSettingsTab={props.setSettingsTab}
      />

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>ローカル CLI ツールチェーン検出ステータス</span>
                        <div style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
                          {onRescanToolchains && (
                            <button
                              type="button"
                              className="settings-action-outline-btn"
                              style={{ outline: "none", display: "inline-flex", alignItems: "center", gap: 5 }}
                              disabled={Boolean(rescanningToolchains)}
                              onClick={onRescanToolchains}
                            >
                              <IconRefresh />
                              <span>{rescanningToolchains ? "再検出中..." : "CLI・モデルを再検出"}</span>
                            </button>
                          )}
                          <span className="settings-scope-tag">Auto-Probed</span>
                        </div>
                      </div>
                      {(toolchains.length > 0
                        ? toolchains
                        : [
                            {
                              id: "git",
                              display_name: "Git Worktree Engine",
                              binary_path: "/usr/bin/git",
                              version: "git 2.x",
                              available: true,
                            },
                            {
                              id: "claude_code",
                              display_name: "Claude Code CLI",
                              binary_path: "claude",
                              version: "stream-json",
                              available: true,
                            },
                            {
                              id: "codex",
                              display_name: "OpenAI Codex CLI",
                              binary_path: "codex",
                              version: "app-server JSON-RPC",
                              available: true,
                            },
                          ]
                      ).map((tc) => (
                        <div key={tc.id} className="settings-row">
                          <div>
                            <div className="settings-row-label">
                              {tc.display_name}
                            </div>
                            <div className="settings-row-desc">
                              <code>{tc.binary_path || tc.id}</code>
                              {tc.version ? ` · ${tc.version}` : ""}
                            </div>
                          </div>
                          <span
                            className="settings-scope-tag"
                            style={{
                              color: tc.available ? "#6ee7b7" : "#fca5a5",
                              background: tc.available
                                ? "rgba(16, 185, 129, 0.14)"
                                : "rgba(239, 68, 68, 0.14)",
                            }}
                          >
                            {tc.available ? "Ready" : "Not Found"}
                          </span>
                        </div>
                      ))}
                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            Chiasma Master Model Catalog × 環境互換フィルタ
                          </div>
                          <div className="settings-row-desc">
                            ユーザーの実機 CLI (<code>codex</code> / <code>claude</code>) がサポートするモデルのみを Master リストから抽出し、未知・非対応モデルはリストから自動除外します
                            {ignoredUnknownModels.length > 0 && (
                              <>
                                {" "}
                                （未知モデル除外:{" "}
                                <code>
                                  {ignoredUnknownModels.slice(0, 4).join(", ")}
                                </code>
                                ）
                              </>
                            )}
                          </div>
                        </div>
                        <span
                          className="settings-scope-tag"
                          style={{
                            color: "#93c5fd",
                            background: "rgba(59, 130, 246, 0.14)",
                          }}
                        >
                          {UNIFIED_MODEL_CATALOG.length} /{" "}
                          {MASTER_MODEL_CATALOG.length} Master Models Active
                        </span>
                      </div>
                    </div>
                  </>
    </>
  );
});
