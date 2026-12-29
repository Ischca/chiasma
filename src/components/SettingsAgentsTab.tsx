import React from "react";
import type { SettingsModalProps } from "./SettingsModal";
import {
  MASTER_MODEL_CATALOG,
  UNIFIED_MODEL_CATALOG,
  formatModelEffortBadge,
  getModelSpecById,
} from "../lib/modelCatalog";
import { IconRefresh, IconSparkles } from "./Icons";
import { CliUpdateStatusPanel, useCliUpdate } from "./CliUpdateControls";
import { SettingsAgentCapabilitiesCard } from "./SettingsAgentCapabilitiesCard";
import { SettingsProviderStatusCard } from "./SettingsProviderStatusCard";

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
  const cliUpdate = useCliUpdate(onRescanToolchains);

  return (
    <>
                  <>
                    <SettingsProviderStatusCard
                      providerStatuses={providerStatuses}
                      providerRefreshing={providerRefreshing}
                      refreshProviderStatuses={refreshProviderStatuses}
                    />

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
                                  セッション作成時・ターン完了時・スマート圧縮時に自動生成を担当。「応答の表示」で別のモデルを選ばない限り、応答の翻訳・書き直しもこのモデルを使います ({utilSpec.effortMechanismLabel})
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
                      ).map((tc) => {
                        const isUpdatableCli =
                          tc.id === "claude_code" || tc.id === "codex" || tc.id === "antigravity";
                        const isUpdating = cliUpdate.updatingId === tc.id;
                        return (
                        <div key={tc.id} className="settings-row">
                          <div>
                            <div className="settings-row-label">
                              {tc.display_name}
                              {tc.updateAvailable && (
                                <span
                                  className="settings-scope-tag"
                                  data-testid={`toolchain-outdated-${tc.id}`}
                                  style={{
                                    marginLeft: 8,
                                    color: "#fbbf24",
                                    background: "rgba(245, 158, 11, 0.14)",
                                  }}
                                >
                                  古いバージョン{tc.latestVersion ? ` (最新: ${tc.latestVersion})` : ""}
                                </span>
                              )}
                            </div>
                            <div className="settings-row-desc">
                              <code>{tc.binary_path || tc.id}</code>
                              {tc.version ? ` · ${tc.version}` : ""}
                            </div>
                          </div>
                          <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
                            {isUpdatableCli && (
                              <button
                                type="button"
                                className="settings-action-outline-btn"
                                style={{ outline: "none", whiteSpace: "nowrap" }}
                                data-testid={`toolchain-update-btn-${tc.id}`}
                                disabled={cliUpdate.updatingId !== null}
                                onClick={() => void cliUpdate.startUpdate(tc.id)}
                              >
                                {isUpdating ? "更新中..." : "更新"}
                              </button>
                            )}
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
                        </div>
                        );
                      })}
                      <CliUpdateStatusPanel state={cliUpdate} />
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
