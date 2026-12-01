import React, { useCallback, useEffect, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { isImeComposingEvent } from "../lib/ime";
import {
  IconAlertTriangle,
  IconCheck,
  IconCheckCircle,
  IconChevronDown,
  IconChevronRight,
  IconPlus,
  IconRefresh,
  IconXCircle,
} from "./Icons";
import type {
  AgentCapabilityItem,
  AutoArchiveIdleHours,
  CompressedSessionCapsuleItem,
  ConnectivityNodeStatus,
  ConnectivityReport,
  HarnessComponentItem,
  HarnessLessonItem,
  HarnessMode,
  HarnessPpcRunResult,
  SettingsTabId,
  WorkspaceInfo,
  WorktreeDepStrategy,
} from "../types/kanban";

export interface SettingsSystemTabsProps {
  settingsTab: SettingsTabId;
  workspaceInfo: WorkspaceInfo;
  displayName: string;
  setDisplayName: React.Dispatch<React.SetStateAction<string>>;
  detectedPackageManager: string;
  harnessMode: HarnessMode;
  setHarnessMode: React.Dispatch<React.SetStateAction<HarnessMode>>;
  nativeRuleFiles: string[];
  notifyNeedsDecisionOnly: boolean;
  setNotifyNeedsDecisionOnly: React.Dispatch<React.SetStateAction<boolean>>;
  computerBackgroundMode: boolean;
  setComputerBackgroundMode: React.Dispatch<React.SetStateAction<boolean>>;
  computerAutoVerifyShot: boolean;
  setComputerAutoVerifyShot: React.Dispatch<React.SetStateAction<boolean>>;
  agentSkillComputerUse: boolean;
  setAgentSkillComputerUse: React.Dispatch<React.SetStateAction<boolean>>;
  worktreeDepStrategy: WorktreeDepStrategy;
  setWorktreeDepStrategy: React.Dispatch<React.SetStateAction<WorktreeDepStrategy>>;
  autoCleanMergedWorktree: boolean;
  setAutoCleanMergedWorktree: React.Dispatch<React.SetStateAction<boolean>>;
  autoPushAfterHeal: boolean;
  setAutoPushAfterHeal: React.Dispatch<React.SetStateAction<boolean>>;
  autoSmartArchiveEnabled: boolean;
  setAutoSmartArchiveEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  autoArchiveIdleHours?: AutoArchiveIdleHours | undefined;
  setAutoArchiveIdleHours?: ((hours: AutoArchiveIdleHours) => void) | undefined;
  onOpenArchiveDrawer?: (() => void) | undefined;
  compressedCapsules: CompressedSessionCapsuleItem[];
  autoReflectionEnabled: boolean;
  setAutoReflectionEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  shadowReviewEnabled: boolean;
  setShadowReviewEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  deltaReflectionEnabled: boolean;
  setDeltaReflectionEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  autoSelfHealEnabled: boolean;
  setAutoSelfHealEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  expandedHarnessKind: string | null;
  setExpandedHarnessKind: React.Dispatch<React.SetStateAction<string | null>>;
  harnessComponents: HarnessComponentItem[];
  setHarnessComponents: React.Dispatch<React.SetStateAction<HarnessComponentItem[]>>;
  harnessLessons: HarnessLessonItem[];
  runningPpc: boolean;
  latestPpcResult: HarnessPpcRunResult | null;
  toolRegistry: AgentCapabilityItem[];
  setSettingsTab: React.Dispatch<React.SetStateAction<SettingsTabId>>;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
  setNewCapabilityFormOpen: React.Dispatch<React.SetStateAction<boolean>>;
  handleSyncGitHubIssuesAndPrs: (
    silentToast?: boolean
  ) => Promise<{ prCount: number; issueCount: number; ghAvailable: boolean }>;
  handleRunSmartArchiveSweep: () => void;
  handleSyncHarnessComponentToBackend: (
    kindSlug: string,
    content: string,
    displayName: string
  ) => Promise<void>;
  handleRunProposeProbeCompose: () => Promise<void>;
  handleRescanCapabilities: () => Promise<void>;
  handleToggleCapability: (capId: string, explicitNext?: boolean) => Promise<void>;
  connectivityReport?: ConnectivityReport | null | undefined;
  onRefreshConnectivity?: (() => Promise<void> | void) | undefined;
  onJumpToFixTarget?: ((fixTarget: string) => void) | undefined;
}

interface RemoteStatusState {
  mode?: string | undefined;
  webUiRemoteBlocked?: boolean | undefined;
  activeNow: boolean;
  configuredForNextLaunch: boolean;
  bindHost: string;
  port: number;
  tailscaleIp: string | null;
  lanIps: string[];
  endpoints?: string[] | undefined;
  pairingUris: string[];
}

function isSystemRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function parseRemoteStatus(raw: unknown): RemoteStatusState | null {
  if (!isSystemRecord(raw) || raw["status"] !== "ok") return null;
  return {
    mode: typeof raw["mode"] === "string" ? raw["mode"] : undefined,
    webUiRemoteBlocked: typeof raw["webUiRemoteBlocked"] === "boolean" ? raw["webUiRemoteBlocked"] : undefined,
    activeNow: Boolean(raw["activeNow"]),
    configuredForNextLaunch: Boolean(raw["configuredForNextLaunch"]),
    bindHost: typeof raw["bindHost"] === "string" ? raw["bindHost"] : "",
    port: typeof raw["port"] === "number" ? raw["port"] : 0,
    tailscaleIp: typeof raw["tailscaleIp"] === "string" ? raw["tailscaleIp"] : null,
    lanIps: Array.isArray(raw["lanIps"]) ? raw["lanIps"].filter((v): v is string => typeof v === "string") : [],
    endpoints: Array.isArray(raw["endpoints"]) ? raw["endpoints"].filter((v): v is string => typeof v === "string") : undefined,
    pairingUris: Array.isArray(raw["pairingUris"]) ? raw["pairingUris"].filter((v): v is string => typeof v === "string") : [],
  };
}

function isConnectivityReport(value: unknown): value is ConnectivityReport {
  return isSystemRecord(value) && Array.isArray(value["nodes"]);
}

function formatCuaActionToast(
  raw: unknown,
  ok: boolean,
  status: number,
  successMsg: string,
  errorPrefix: string
): string {
  const data = isSystemRecord(raw) ? raw : null;
  if (ok && data?.["status"] === "ok") {
    return successMsg;
  }
  const detail =
    (typeof data?.["error"] === "string" && data["error"]) ||
    (typeof data?.["message"] === "string" && data["message"]) ||
    `HTTP ${status}`;
  return `${errorPrefix}: ${detail}`;
}

export const SettingsSystemTabs: React.FC<SettingsSystemTabsProps> = ({
  settingsTab,
  workspaceInfo,
  displayName,
  setDisplayName,
  detectedPackageManager,
  harnessMode,
  setHarnessMode,
  nativeRuleFiles,
  notifyNeedsDecisionOnly,
  setNotifyNeedsDecisionOnly,
  computerBackgroundMode,
  setComputerBackgroundMode,
  computerAutoVerifyShot,
  setComputerAutoVerifyShot,
  agentSkillComputerUse,
  setAgentSkillComputerUse,
  worktreeDepStrategy,
  setWorktreeDepStrategy,
  autoCleanMergedWorktree,
  setAutoCleanMergedWorktree,
  autoPushAfterHeal,
  setAutoPushAfterHeal,
  autoSmartArchiveEnabled,
  setAutoSmartArchiveEnabled,
  autoArchiveIdleHours = 24,
  setAutoArchiveIdleHours,
  onOpenArchiveDrawer,
  compressedCapsules,
  autoReflectionEnabled,
  setAutoReflectionEnabled,
  shadowReviewEnabled,
  setShadowReviewEnabled,
  deltaReflectionEnabled,
  setDeltaReflectionEnabled,
  autoSelfHealEnabled,
  setAutoSelfHealEnabled,
  expandedHarnessKind,
  setExpandedHarnessKind,
  harnessComponents,
  setHarnessComponents,
  harnessLessons,
  runningPpc,
  latestPpcResult,
  toolRegistry,
  setSettingsTab,
  setToastMessage,
  setNewCapabilityFormOpen,
  handleSyncGitHubIssuesAndPrs,
  handleRunSmartArchiveSweep,
  handleSyncHarnessComponentToBackend,
  handleRunProposeProbeCompose,
  handleRescanCapabilities,
  handleToggleCapability,
  connectivityReport,
  onRefreshConnectivity,
  onJumpToFixTarget,
// eslint-disable-next-line complexity -- 大規模既存システム設定タブコンポーネントのため段階的に分割予定
}) => {
  const [localConnectivity, setLocalConnectivity] =
    useState<ConnectivityReport | null>(null);
  const [connectivityLoading, setConnectivityLoading] = useState(false);
  const [remoteStatus, setRemoteStatus] = useState<{
    mode?: string | undefined;
    webUiRemoteBlocked?: boolean | undefined;
    activeNow: boolean;
    configuredForNextLaunch: boolean;
    bindHost: string;
    port: number;
    tailscaleIp: string | null;
    lanIps: string[];
    endpoints?: string[] | undefined;
    pairingUris: string[];
  } | null>(null);
  const [remoteBusy, setRemoteBusy] = useState(false);

  const fetchRemoteStatus = useCallback(async () => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/remote/status`);
      if (!res.ok) return;
      const raw: unknown = await res.json();
      const parsed = parseRemoteStatus(raw);
      if (parsed) setRemoteStatus(parsed);
    } catch {
      // ignore transient status failure
    }
  }, []);

  useEffect(() => {
    if (settingsTab === "general") {
      void fetchRemoteStatus();
    }
  }, [settingsTab, fetchRemoteStatus]);

  const handleToggleRemoteAccess = async () => {
    if (remoteBusy || !remoteStatus) return;
    setRemoteBusy(true);
    try {
      const next = !remoteStatus.configuredForNextLaunch;
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/remote/config`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ remoteAccessEnabled: next }),
      });
      const raw: unknown = await res.json();
      const parsed = parseRemoteStatus(raw);
      if (parsed) {
        setRemoteStatus(parsed);
        setToastMessage(
          next
            ? "専用アプリ向けリモート API を有効化しました（次回起動時から 0.0.0.0 で待受）"
            : "専用アプリ向けリモート API を無効化しました（次回起動時からローカル限定）"
        );
      }
    } catch {
      setToastMessage("リモート設定の更新に失敗しました");
    } finally {
      setRemoteBusy(false);
    }
  };

  const fetchLocalConnectivity = useCallback(async () => {
    setConnectivityLoading(true);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/harness/connectivity`);
      if (!res.ok) return;
      const data: unknown = await res.json();
      if (isConnectivityReport(data)) {
        setLocalConnectivity(data);
      }
    } catch {
      // ignore transient bridge error
    } finally {
      setConnectivityLoading(false);
    }
  }, []);

  useEffect(() => {
    if (settingsTab === "harness" && !connectivityReport) {
      void fetchLocalConnectivity();
    }
  }, [settingsTab, connectivityReport, fetchLocalConnectivity]);

  const activeConnectivity = connectivityReport ?? localConnectivity;

  const handleRefreshDiagnostics = async () => {
    if (onRefreshConnectivity) {
      setConnectivityLoading(true);
      try {
        await onRefreshConnectivity();
      } finally {
        setConnectivityLoading(false);
      }
    } else {
      await fetchLocalConnectivity();
    }
  };

  const handleFixJump = (fixTarget: string) => {
    if (onJumpToFixTarget) {
      onJumpToFixTarget(fixTarget);
      return;
    }
    switch (fixTarget) {
      case "tools":
        setSettingsTab("mcp");
        break;
      case "providers":
        setSettingsTab("agents");
        break;
      case "workspace":
        setSettingsTab("worktree_pr");
        break;
      case "server":
        setSettingsTab("general");
        break;
      case "harness":
      default:
        setSettingsTab("harness");
        break;
    }
  };

  const formatConnectivityLayer = (layer: string) => {
    if (layer === "Engines") return "基盤";
    return layer;
  };

  const renderConnectivityStatusIcon = (status: ConnectivityNodeStatus) => {
    if (status === "connected") return <IconCheckCircle />;
    if (status === "degraded") return <IconAlertTriangle />;
    return <IconXCircle />;
  };

  const overallConnectivityLabel =
    activeConnectivity?.overall === "healthy"
      ? "全系統接続"
      : activeConnectivity?.overall === "degraded"
        ? "一部制限"
        : activeConnectivity?.overall === "broken"
          ? "未接続あり"
          : "未診断";

  return (
    <>
                {settingsTab === "general" && (
                  <>
                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>プロフィール</span>
                        <span className="settings-scope-tag">アプリ全体</span>
                      </div>
                      <div className="settings-row">
                        <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                          <div className="settings-row-label">表示名</div>
                          <div className="settings-row-desc">
                            サイドバー左下に表示する名前です。空欄にすると Git のユーザー名に戻ります
                          </div>
                        </div>
                        <input
                          type="text"
                          className="settings-text-input"
                          style={{ width: 220 }}
                          maxLength={64}
                          aria-label="表示名"
                          placeholder={workspaceInfo.userName || "ユーザー名"}
                          value={displayName}
                          onChange={(e) => setDisplayName(e.target.value.slice(0, 64))}
                          onKeyDown={(e) => {
                            if (isImeComposingEvent(e)) return;
                            if (e.key === "Enter") {
                              e.currentTarget.blur();
                            }
                          }}
                        />
                      </div>
                    </div>

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>通知・フォーカス制御</span>
                        <span className="settings-scope-tag">アプリ全体</span>
                      </div>
                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            判断待ち・修復承認時のみ通知
                          </div>
                          <div className="settings-row-desc">
                            通常の実行ログでは通知せず、人間の判断（選択肢ボタン）が必要な時だけ通知します
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={notifyNeedsDecisionOnly}
                          className={`settings-toggle-switch ${
                            notifyNeedsDecisionOnly ? "on" : ""
                          }`}
                          onClick={() =>
                            setNotifyNeedsDecisionOnly((v) => !v)
                          }
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>
                    </div>

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>専用モバイルアプリ連携 (Tailscale / LAN API)</span>
                        <span className="settings-scope-tag">
                          {remoteStatus?.activeNow ? "API 専用待受中 (0.0.0.0)" : "ローカル限定 (127.0.0.1)"}
                        </span>
                      </div>
                      <div className="settings-row">
                        <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                          <div className="settings-row-label">
                            専用アプリからのリモート API 接続を許可
                          </div>
                          <div className="settings-row-desc">
                            有効にすると次回起動時から専用モバイルアプリ向けの API のみ待受します（Web ブラウザでのリモート閲覧・Cookie 認証は遮断されます）。
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-label="専用アプリからのリモート API 接続を許可"
                          aria-checked={Boolean(remoteStatus?.configuredForNextLaunch)}
                          disabled={remoteBusy || !remoteStatus}
                          className={`settings-toggle-switch ${
                            remoteStatus?.configuredForNextLaunch ? "on" : ""
                          }`}
                          onClick={() => void handleToggleRemoteAccess()}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>
                      {remoteStatus && remoteStatus.pairingUris.length > 0 && (
                        <div style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 8 }}>
                          {remoteStatus.pairingUris.map((uri) => (
                            <div
                              key={uri}
                              style={{
                                display: "flex",
                                alignItems: "center",
                                justifyContent: "space-between",
                                gap: 8,
                                padding: "6px 10px",
                                borderRadius: 6,
                                background: "rgba(255,255,255,0.03)",
                                border: "1px solid rgba(255,255,255,0.08)",
                              }}
                            >
                              <code style={{ fontSize: 11, color: "#d4d4d8", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                                {uri}
                              </code>
                              <button
                                type="button"
                                className="btn-secondary-sm"
                                style={{ flexShrink: 0, fontSize: 11, padding: "2px 8px" }}
                                onClick={() => {
                                  navigator.clipboard.writeText(uri).catch(() => {});
                                  setToastMessage("専用アプリ用ペアリング URI をコピーしました");
                                }}
                              >
                                コピー
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>キーボードショートカット</span>
                        <span className="settings-scope-tag">全体ショートカット</span>
                      </div>
                      {[
                        { label: "設定を開く / 閉じる", kbd: "⌘ ," },
                        {
                          label: "コマンドパレット & 全セッション横断検索",
                          kbd: "⌘ K",
                        },
                        { label: "ファイルをクイックオープン", kbd: "⌘ P" },
                        { label: "プロジェクトをクイック切替", kbd: "⌘ ⇧ J" },
                        { label: "スペースを切り替え (仕事 / 個人)", kbd: "⌘ ⌥ ← / →" },
                        { label: "新しいセッションを作成", kbd: "⌘ N" },
                        { label: "Worktree 差分モーダルを開く", kbd: "⌘ D" },
                        { label: "前の画面・セッションへ戻る", kbd: "⌘ [" },
                        { label: "次の画面・セッションへ進む", kbd: "⌘ ]" },
                        { label: "左サイドバーを開閉", kbd: "⌘ B" },
                        {
                          label: "右パネル（成果物・変更PR）を開閉",
                          kbd: "⌘ J",
                        },
                        {
                          label: "モデル・実行モード切替メニューを開く",
                          kbd: "⌘ ⇧ M",
                        },
                        {
                          label: "右パネルのターミナルを開閉",
                          kbd: "⌃ `",
                        },
                        {
                          label: "右パネルの変更（Git Diff）を開閉",
                          kbd: "⌃ ⇧ G",
                        },
                        {
                          label: "右パネルのサイドチャットを開閉",
                          kbd: "⌥ ⌘ S",
                        },
                      ].map((sc) => (
                        <div key={sc.kbd} className="settings-row">
                          <span className="settings-row-label">{sc.label}</span>
                          <span className="command-palette-kbd">{sc.kbd}</span>
                        </div>
                      ))}
                    </div>
                  </>
                )}

                {settingsTab === "computer_use" && (
                  <>
                    <div className="settings-section-card">
                      <div className="settings-row">
                        <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                          <div className="settings-row-label">
                            エージェントにコンピューター操作（Computer Use）を許可します
                          </div>
                          <div className="settings-row-desc">
                            エージェントはチャットごとのトグル切り替え不要で、常に標準ツールとして macOS アプリケーションの UI 読み取り・操作を実行できます
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={agentSkillComputerUse}
                          className={`settings-toggle-switch ${
                            agentSkillComputerUse ? "on" : ""
                          }`}
                          onClick={() => setAgentSkillComputerUse((v) => !v)}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>

                      <div className="settings-row">
                        <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                          <div className="settings-row-label">
                            背面イベント送信モード（実マウスカーソル非奪取）
                          </div>
                          <div className="settings-row-desc">
                            ユーザーのマウス操作を妨げず、対象アプリのウィンドウへ直接アクセシビリティ操作およびイベントを送出します
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={computerBackgroundMode}
                          className={`settings-toggle-switch ${
                            computerBackgroundMode ? "on" : ""
                          }`}
                          onClick={() => setComputerBackgroundMode((v) => !v)}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>

                      <div className="settings-row">
                        <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                          <div className="settings-row-label">
                            アクション後の自動ウィンドウ検証キャプチャ
                          </div>
                          <div className="settings-row-desc">
                            クリックやショートカット送信の直後に対象ウィンドウの状態を自動取得し、エージェントが結果を確認できるようにします
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={computerAutoVerifyShot}
                          className={`settings-toggle-switch ${
                            computerAutoVerifyShot ? "on" : ""
                          }`}
                          onClick={() => setComputerAutoVerifyShot((v) => !v)}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>
                    </div>

                    <div className="browser-settings-group-title">
                      ドライバー診断とスキル同期
                    </div>
                    <div className="settings-section-card">
                      <div className="settings-row">
                        <div style={{ flex: 1, minWidth: 0, paddingRight: 12 }}>
                          <div className="settings-row-label">
                            Cua Driver (`trycua/cua`) ランタイムと MCP ブリッジ
                          </div>
                          <div className="settings-row-desc">
                            <code>/Applications/CuaDriver.app/Contents/MacOS/cua-driver</code> · Claude Code / Codex へ標準 MCP ツールとして常時提供します
                          </div>
                        </div>
                        <div
                          style={{
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 8,
                            flexShrink: 0,
                          }}
                        >
                          <button
                            type="button"
                            className="settings-action-outline-btn"
                            onClick={async () => {
                              try {
                                const res = await apiFetch(
                                  `${BRIDGE_BASE_URL}/api/cua/call`,
                                  {
                                    method: "POST",
                                    headers: {
                                      "Content-Type": "application/json",
                                    },
                                    body: JSON.stringify({
                                      subcommand: "doctor",
                                      background_mode: computerBackgroundMode,
                                      auto_verify_shot: computerAutoVerifyShot,
                                    }),
                                  }
                                );
                                const raw: unknown = await res.json().catch(() => null);
                                setToastMessage(
                                  formatCuaActionToast(
                                    raw,
                                    res.ok,
                                    res.status,
                                    "✓ cua-driver doctor 診断完了: 正常稼働中",
                                    "cua-driver doctor エラー"
                                  )
                                );
                              } catch (err) {
                                setToastMessage(
                                  `cua-driver 診断エラー: ${
                                    err instanceof Error
                                      ? err.message
                                      : "呼び出し失敗"
                                  }`
                                );
                              }
                            }}
                          >
                            ドライバー診断
                          </button>
                          <button
                            type="button"
                            className="settings-action-outline-btn"
                            onClick={async () => {
                              try {
                                const res = await apiFetch(
                                  `${BRIDGE_BASE_URL}/api/cua/call`,
                                  {
                                    method: "POST",
                                    headers: {
                                      "Content-Type": "application/json",
                                    },
                                    body: JSON.stringify({
                                      subcommand: "skills_install",
                                      background_mode: computerBackgroundMode,
                                      auto_verify_shot: computerAutoVerifyShot,
                                    }),
                                  }
                                );
                                const raw: unknown = await res.json().catch(() => null);
                                setToastMessage(
                                  formatCuaActionToast(
                                    raw,
                                    res.ok,
                                    res.status,
                                    "✓ 全エージェントへツール定義を同期しました",
                                    "ツール同期エラー"
                                  )
                                );
                              } catch (err) {
                                setToastMessage(
                                  `ツール同期エラー: ${
                                    err instanceof Error
                                      ? err.message
                                      : "呼び出し失敗"
                                  }`
                                );
                              }
                            }}
                          >
                            スキル定義を同期
                          </button>
                        </div>
                      </div>
                    </div>
                  </>
                )}

                {/* 3. WORKTREE & SELF-HEALING PR */}
                {settingsTab === "worktree_pr" && (
                  <>
                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>Cross-Agent Self-Healing PR（自動修復ループ）</span>
                        <span className="settings-scope-tag">
                          リポジトリ設定
                        </span>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            CI失敗・コンフリクトの異種エージェント自動修復
                          </div>
                          <div className="settings-row-desc">
                            CI失敗やマージ競合を検知した際、元担当とは別のエージェント（Claude ↔ Codex）で修復パッチを生成します
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={autoSelfHealEnabled}
                          className={`settings-toggle-switch ${
                            autoSelfHealEnabled ? "on" : ""
                          }`}
                          onClick={() => setAutoSelfHealEnabled((v) => !v)}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            ローカル検証通過後に自動でリモートへ Push する
                          </div>
                          <div className="settings-row-desc">
                            OFF（推奨）の場合、修復パッチ検証後にカードの「Pushを承認」ボタンで人間が最終確認します
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={autoPushAfterHeal}
                          className={`settings-toggle-switch ${
                            autoPushAfterHeal ? "on" : ""
                          }`}
                          onClick={() => setAutoPushAfterHeal((v) => !v)}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>
                    </div>

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>Git Worktree 分離・クリーンアップ</span>
                        <span className="settings-scope-tag">
                          {workspaceInfo.repoName || "workspace"}
                        </span>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            マージ完了後の Worktree 自動クリーンアップ
                          </div>
                          <div className="settings-row-desc">
                            ベースブランチ（{workspaceInfo.currentBranch || "main"}
                            ）へマージされた後、不要になった作業ディレクトリを整理します
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={autoCleanMergedWorktree}
                          className={`settings-toggle-switch ${
                            autoCleanMergedWorktree ? "on" : ""
                          }`}
                          onClick={() =>
                            setAutoCleanMergedWorktree((v) => !v)
                          }
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            Worktree 依存関係プロビジョニング（ロックファイル自動判定:{" "}
                            <code>{detectedPackageManager}</code>）
                          </div>
                          <div className="settings-row-desc">
                            シンボリックリンクによる <code>pnpm</code> / <code>bun</code> 仮想ストア破損を防ぐため、ロックファイルに応じて{" "}
                            <code>pnpm install --prefer-offline</code>・
                            <code>bun install</code>・
                            <code>yarn install --prefer-offline</code>・
                            <code>npm APFS CoW (cp -cR)</code>・
                            <code>.chiasma/setup-worktree.sh</code>{" "}
                            を自動実行します
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={worktreeDepStrategy === "auto"}
                          className={`settings-toggle-switch ${
                            worktreeDepStrategy === "auto" ? "on" : ""
                          }`}
                          onClick={() =>
                            setWorktreeDepStrategy((prev) =>
                              prev === "auto" ? "skip" : "auto"
                            )
                          }
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>
                    </div>
                  </>
                )}

                {/* 4. SMART ARCHIVE (ARC-STYLE SESSION COMPRESSION) */}
                {settingsTab === "smart_archive" && (() => {
                  const archivedEpicCount = compressedCapsules.filter(
                    (c) => c.kind === "epic"
                  ).length;
                  const archivedSessionCount =
                    compressedCapsules.length - archivedEpicCount;
                  const idleOptions: Array<{
                    hours: AutoArchiveIdleHours;
                    label: string;
                  }> = [
                    { hours: 0, label: "オフ" },
                    { hours: 12, label: "12時間" },
                    { hours: 24, label: "24時間" },
                    { hours: 168, label: "7日" },
                  ];
                  return (
                    <>
                      <div className="settings-section-card">
                        <div className="settings-section-heading">
                          <span>アーカイブ (Arc 方式)</span>
                          <span className="settings-scope-tag">
                            リポジトリ設定
                          </span>
                        </div>

                        <div className="settings-row">
                          <div>
                            <div className="settings-row-label">
                              完了・待機セッションの自動アーカイブ
                            </div>
                            <div className="settings-row-desc">
                              ピン留めされていない完了・待機セッションを自動でアーカイブへ整理します
                            </div>
                          </div>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={autoSmartArchiveEnabled}
                            className={`settings-toggle-switch ${
                              autoSmartArchiveEnabled ? "on" : ""
                            }`}
                            onClick={() =>
                              setAutoSmartArchiveEnabled((v) => !v)
                            }
                          >
                            <span className="settings-toggle-knob" />
                          </button>
                        </div>

                        <div className="settings-row">
                          <div>
                            <div className="settings-row-label">
                              自動アーカイブまでの待機時間
                            </div>
                            <div className="settings-row-desc">
                              最終更新から指定時間が経過した完了・待機セッションをアーカイブします
                            </div>
                          </div>
                          <div className="settings-agent-pill-group">
                            {idleOptions.map((opt) => (
                              <button
                                key={opt.hours}
                                type="button"
                                className={`settings-agent-pill-btn ${
                                  autoArchiveIdleHours === opt.hours
                                    ? "active"
                                    : ""
                                }`}
                                style={{ outline: "none" }}
                                onClick={() =>
                                  setAutoArchiveIdleHours?.(opt.hours)
                                }
                              >
                                {opt.label}
                              </button>
                            ))}
                          </div>
                        </div>

                        <div className="settings-row">
                          <div>
                            <div className="settings-row-label">
                              判断待ち・未解決コンフリクトの絶対保護ガード
                            </div>
                            <div className="settings-row-desc">
                              人間の判断待ち（Needs Decision）およびコンフリクト発生中のセッションは日数に関わらず保護されます
                            </div>
                          </div>
                          <span
                            className="settings-scope-tag"
                            style={{
                              color: "#6ee7b7",
                              background: "rgba(16, 185, 129, 0.14)",
                            }}
                          >
                            常時保護
                          </span>
                        </div>

                        <div className="settings-row">
                          <div>
                            <div className="settings-row-label">
                              アーカイブ済みアイテム（全文検索・1クリック復元可能）
                            </div>
                            <div className="settings-row-desc">
                              現在 Epic {archivedEpicCount} 件・セッション{" "}
                              {archivedSessionCount} 件がアーカイブされています
                            </div>
                          </div>
                          <div
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 8,
                            }}
                          >
                            {onOpenArchiveDrawer && (
                              <button
                                type="button"
                                className="settings-agent-pill-btn"
                                style={{ padding: "5px 12px", outline: "none" }}
                                onClick={onOpenArchiveDrawer}
                              >
                                アーカイブを開く
                              </button>
                            )}
                            <button
                              type="button"
                              className="settings-agent-pill-btn"
                              style={{ padding: "5px 12px", outline: "none" }}
                              onClick={handleRunSmartArchiveSweep}
                            >
                              完了済みを今すぐ整理
                            </button>
                          </div>
                        </div>
                      </div>
                    </>
                  );
                })()}

                {/* 5. HARNESS² SELF-EVOLVING HARNESS ENGINE */}
                {settingsTab === "harness" && (
                  <>
                    <div className="settings-section-card connectivity-map-card">
                      <div className="settings-section-heading">
                        <div className="connectivity-map-title-group">
                          <span>システム接続・健全性マップ</span>
                          <span className="settings-scope-tag">
                            Architecture &amp; Spine Connectivity
                          </span>
                        </div>
                        <div className="connectivity-map-actions">
                          {activeConnectivity && (
                            <span
                              className={`connectivity-overall-badge is-${activeConnectivity.overall}`}
                            >
                              {overallConnectivityLabel}
                            </span>
                          )}
                          <button
                            type="button"
                            className="btn-secondary-sm"
                            disabled={connectivityLoading}
                            onClick={() => void handleRefreshDiagnostics()}
                          >
                            <IconRefresh />
                            <span>{connectivityLoading ? "診断中..." : "再診断"}</span>
                          </button>
                        </div>
                      </div>

                      {activeConnectivity ? (
                        <>
                          <div className="connectivity-nodes-grid">
                            {activeConnectivity.nodes.map((node) => (
                              <div
                                key={node.id}
                                className={`connectivity-node-card is-${node.status}`}
                              >
                                <div className="connectivity-node-head">
                                  <span className="connectivity-node-layer">
                                    {formatConnectivityLayer(node.layer)}
                                  </span>
                                  <span
                                    className={`connectivity-node-status is-${node.status}`}
                                    aria-label={node.status}
                                  >
                                    {renderConnectivityStatusIcon(node.status)}
                                  </span>
                                </div>
                                <div className="connectivity-node-title">
                                  {node.title}
                                </div>
                                <div className="connectivity-node-summary">
                                  {node.summary}
                                </div>
                                {node.detail && (
                                  <div className="connectivity-node-detail">
                                    {node.detail}
                                  </div>
                                )}
                                {node.fixTarget && (
                                  <button
                                    type="button"
                                    className="connectivity-fix-link"
                                    onClick={() => {
                                      if (node.fixTarget) handleFixJump(node.fixTarget);
                                    }}
                                  >
                                    <span>設定を確認</span>
                                    <IconChevronRight />
                                  </button>
                                )}
                              </div>
                            ))}
                          </div>

                          {activeConnectivity.edges.length > 0 && (
                            <div
                              className="connectivity-edges-row"
                              aria-label="接続エッジ状態"
                            >
                              {activeConnectivity.edges.map((edge) => (
                                <div
                                  key={`${edge.from}-${edge.to}`}
                                  className={`connectivity-edge-pill is-${edge.status}`}
                                >
                                  <span className="connectivity-edge-dot" />
                                  <span>{edge.label}</span>
                                </div>
                              ))}
                            </div>
                          )}
                        </>
                      ) : (
                        <div className="connectivity-map-empty">
                          {connectivityLoading
                            ? "接続状態を診断しています..."
                            : "「再診断」を押して接続状態を確認できます"}
                        </div>
                      )}
                    </div>

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>CLI ハーネス協調モード</span>
                        <span className="settings-scope-tag">外層 / 内層</span>
                      </div>

                      <div
                        className="harness-mode-grid"
                        role="radiogroup"
                        aria-label="CLI ハーネス協調モード"
                      >
                        {(
                          [
                            {
                              id: "native_first" as const,
                              title: "Native-First",
                              badge: "推奨",
                              desc: "各 CLI のルール・スキル・MCP・プラン認証をそのまま尊重します",
                            },
                            {
                              id: "coexist" as const,
                              title: "Coexist",
                              badge: null,
                              desc: "CLI ネイティブ構成を維持しつつ Chiasma MCP と学習済みルールを重ねます",
                            },
                            {
                              id: "strict" as const,
                              title: "Strict",
                              badge: null,
                              desc: "プロジェクト設定と Chiasma 構成のみに限定します（OAuth 認証は維持）",
                            },
                          ] as const
                        ).map((opt) => {
                          const isActive = harnessMode === opt.id;
                          return (
                            <button
                              key={opt.id}
                              type="button"
                              role="radio"
                              aria-checked={isActive}
                              className={`harness-mode-option ${
                                isActive ? "active" : ""
                              }`}
                              onClick={() => setHarnessMode(opt.id)}
                            >
                              <div className="harness-mode-option-head">
                                <span className="harness-mode-option-title">
                                  {opt.title}
                                </span>
                                {opt.badge && (
                                  <span className="harness-mode-option-badge">
                                    {opt.badge}
                                  </span>
                                )}
                              </div>
                              <div className="harness-mode-option-desc">
                                {opt.desc}
                              </div>
                            </button>
                          );
                        })}
                      </div>

                      <div className="harness-native-rules-box">
                        <div className="harness-native-rules-head">
                          <span>検出済みリポジトリ定義</span>
                          <span className="settings-scope-tag">
                            {nativeRuleFiles.length} 件
                          </span>
                        </div>
                        {nativeRuleFiles.length > 0 ? (
                          <div className="harness-native-rules-list">
                            {nativeRuleFiles.map((filePath) => (
                              <span
                                key={filePath}
                                className="harness-native-rule-pill"
                              >
                                {filePath}
                              </span>
                            ))}
                          </div>
                        ) : (
                          <div className="harness-native-rules-empty">
                            CLAUDE.md / AGENTS.md / .agents/rules/*.md 未検出
                          </div>
                        )}
                      </div>
                    </div>

                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>再帰的ハーネス自己進化 (Harness² Engine)</span>
                        <span className="settings-scope-tag">
                          ハーネスエンジン
                        </span>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            Experience Reflection（人間判断・PR修復からの自動学習）
                          </div>
                          <div className="settings-row-desc">
                            選択肢ボタンの判断や評価フィードバック、Self-Heal の結果からルールを抽出します（Coexist / Strict モード時に自動適用）
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={autoReflectionEnabled}
                          className={`settings-toggle-switch ${
                            autoReflectionEnabled ? "on" : ""
                          }`}
                          onClick={() =>
                            setAutoReflectionEnabled((v) => !v)
                          }
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            完了報告前のサイレント敵対的査読 (Shadow Review)
                          </div>
                          <div className="settings-row-desc">
                            タスク完了時、別メーカーのモデル（Claude ↔ Codex）が裏で Guardrails・境界条件を監査し、問題検出時のみ1クリック修正チップを表示します
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={shadowReviewEnabled}
                          className={`settings-toggle-switch ${
                            shadowReviewEnabled ? "on" : ""
                          }`}
                          onClick={() => setShadowReviewEnabled((v) => !v)}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            人間の手直し・修正指示からの暗黙知自動抽出 (Delta Reflection)
                          </div>
                          <div className="settings-row-desc">
                            追加プロンプトでの修正指示（型方針・エラー処理・禁止事項など）から暗黙のコーディング規約を自動学習します（1クリック取消可）
                          </div>
                        </div>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={deltaReflectionEnabled}
                          className={`settings-toggle-switch ${
                            deltaReflectionEnabled ? "on" : ""
                          }`}
                          onClick={() => setDeltaReflectionEnabled((v) => !v)}
                        >
                          <span className="settings-toggle-knob" />
                        </button>
                      </div>

                      <div className="settings-row">
                        <div>
                          <div className="settings-row-label">
                            Task-Level Recursion (Propose–Probe–Compose)
                          </div>
                          <div className="settings-row-desc">
                            隔離Worktree上で2つの候補ハーネス（Claude構成 vs Codex構成）を並列試行し、最良ルールを合成します
                          </div>
                        </div>
                        <button
                          type="button"
                          className="settings-agent-pill-btn active"
                          disabled={runningPpc}
                          onClick={handleRunProposeProbeCompose}
                          style={{ padding: "5px 12px", flexShrink: 0 }}
                        >
                          {runningPpc
                            ? "Probe実行中..."
                            : "並列 Probe & Compose を実行"}
                        </button>
                      </div>

                      {latestPpcResult && (
                        <div
                          style={{
                            padding: 10,
                            borderRadius: 8,
                            background: "rgba(59, 130, 246, 0.08)",
                            border: "1px solid rgba(59, 130, 246, 0.28)",
                            fontSize: 11.5,
                            color: "#d4d4d8",
                          }}
                        >
                          <strong style={{ color: "#93c5fd", display: "inline-flex", alignItems: "center", gap: 4 }}>
                            <IconCheck />
                            <span>最新対比検証 ({latestPpcResult.taskTitle}):</span>
                          </strong>{" "}
                          {latestPpcResult.composedSummary}
                        </div>
                      )}
                    </div>

                    {/* Collapsible 8-Component Inspector (No giant textareas exposed all at once) */}
                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>8つのハーネスコンポーネント（クリックで展開編集）</span>
                        <span className="settings-scope-tag">
                          .agent/kanban-task.md 自動注入
                        </span>
                      </div>

                      <div
                        style={{
                          display: "flex",
                          flexDirection: "column",
                          gap: 6,
                        }}
                      >
                        {harnessComponents.map((comp) => {
                          const isOpen = expandedHarnessKind === comp.kind;
                          return (
                            <div
                              key={comp.kind}
                              className="settings-accordion-item"
                            >
                              <button
                                type="button"
                                className="settings-accordion-trigger"
                                onClick={() =>
                                  setExpandedHarnessKind(
                                    isOpen ? null : comp.kind
                                  )
                                }
                              >
                                <span style={{ fontWeight: 600 }}>
                                  {comp.displayName}
                                </span>
                                <span
                                  style={{
                                    display: "inline-flex",
                                    alignItems: "center",
                                    gap: 8,
                                    fontSize: 11,
                                    color: "#9ca3af",
                                  }}
                                >
                                  <span className="settings-nav-badge">
                                    v{comp.version} · {comp.updatedBy}
                                  </span>
                                  <span style={{ display: "inline-flex", alignItems: "center" }}>
                                    {isOpen ? <IconChevronDown /> : <IconChevronRight />}
                                  </span>
                                </span>
                              </button>
                              {isOpen && (
                                <div style={{ padding: "0 12px 12px" }}>
                                  <textarea
                                    rows={3}
                                    value={comp.content}
                                    onChange={(e) => {
                                      const val = e.target.value;
                                      setHarnessComponents((prev) =>
                                        prev.map((item) =>
                                          item.kind === comp.kind
                                            ? {
                                                ...item,
                                                content: val,
                                                version: item.version + 1,
                                                updatedBy: "Manual Edit",
                                              }
                                            : item
                                        )
                                      );
                                    }}
                                    onBlur={(e) => {
                                      void handleSyncHarnessComponentToBackend(
                                        comp.kind,
                                        e.target.value,
                                        comp.displayName
                                      );
                                    }}
                                    style={{
                                      width: "100%",
                                      background: "#111115",
                                      color: "#e4e4e7",
                                      border:
                                        "1px solid rgba(255,255,255,0.1)",
                                      borderRadius: 6,
                                      padding: 8,
                                      fontSize: 11.5,
                                      fontFamily: "inherit",
                                      resize: "vertical",
                                      outline: "none",
                                    }}
                                  />
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    </div>

                    {/* Experience Reflection Audit Log */}
                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>
                          自動学習ログ ({harnessLessons.length}件)
                        </span>
                        <span className="settings-scope-tag">学習履歴</span>
                      </div>
                      {harnessLessons.length === 0 ? (
                        <div className="settings-row-desc">
                          まだ自動学習ログはありません。タスクの選択肢ボタンを押すか、PR自動修復が走るたびにここへ記録されます。
                        </div>
                      ) : (
                        <div
                          style={{
                            display: "flex",
                            flexDirection: "column",
                            gap: 6,
                          }}
                        >
                          {harnessLessons.slice(0, 8).map((les) => (
                            <div key={les.id} className="settings-row">
                              <div>
                                <div className="settings-row-label">
                                  [{les.targetComponent}] {les.summary}
                                </div>
                                <div className="settings-row-desc">
                                  <code>{les.appliedPatch}</code>
                                </div>
                              </div>
                              <span className="settings-scope-tag">
                                {les.triggerSource}
                              </span>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </>
                )}

                {/* 6. MCP SERVER & INTEGRATIONS */}
                {settingsTab === "mcp" && (
                  <>
                    <div className="settings-section-card">
                      <div className="settings-section-heading">
                        <span>
                          GitHub Issues / Pull Requests 双方向同期 (gh CLI Bridge)
                        </span>
                        <span className="settings-scope-tag">
                          {workspaceInfo.repoName} ({workspaceInfo.currentBranch})
                        </span>
                      </div>
                      <div className="settings-row">
                        <div style={{ flex: 1, minWidth: 0, paddingRight: 12 }}>
                          <div className="settings-row-label">
                            GitHub PR・Issue・ローカルWorktreeブランチを一括同期
                          </div>
                          <div className="settings-row-desc">
                            <code>gh pr list</code> / <code>gh issue list</code> およびローカル Git Worktree ブランチ状態を検出し、現在の Epic の変更PR一覧へ自動反映します
                          </div>
                        </div>
                        <button
                          type="button"
                          className="settings-agent-pill-btn active"
                          style={{ padding: "5px 12px", flexShrink: 0 }}
                          onClick={() => {
                            void handleSyncGitHubIssuesAndPrs(false);
                          }}
                        >
                          GitHub Issues / PR を今すぐ同期
                        </button>
                      </div>
                    </div>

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
                        <span>
                          統合 MCP & スキル公開レジストリ ({toolRegistry.filter((c) => c.enabled).length} /{" "}
                          {toolRegistry.length} Active)
                        </span>
                        <div style={{ display: "inline-flex", gap: 6 }}>
                          <button
                            type="button"
                            className="settings-agent-pill-btn"
                            style={{ padding: "3px 10px", fontSize: 11, display: "inline-flex", alignItems: "center", gap: 5 }}
                            onClick={() => void handleRescanCapabilities()}
                          >
                            <IconRefresh />
                            <span>グローバル & ワークスペース再スキャン</span>
                          </button>
                          <button
                            type="button"
                            className="settings-agent-pill-btn"
                            style={{ padding: "3px 10px", fontSize: 11, display: "inline-flex", alignItems: "center", gap: 4 }}
                            onClick={() => {
                              setSettingsTab("agents");
                              setNewCapabilityFormOpen(true);
                            }}
                          >
                            <IconPlus />
                            <span>MCP サーバー / スキルを追加</span>
                          </button>
                        </div>
                      </div>
                      {/* eslint-disable-next-line complexity -- MCPサーバー/スキル行のソース種別・状態描画のため許容 */}
                      {toolRegistry.map((cap) => {
                        const isGlobal = (cap.source || "").startsWith("global");
                        const isWorkspace = (cap.source || "").startsWith(
                          "workspace"
                        );
                        return (
                        <div key={cap.id} className="settings-row">
                          <div style={{ flex: 1, minWidth: 0, paddingRight: 12 }}>
                            <div
                              className="settings-row-label"
                              style={{
                                display: "flex",
                                alignItems: "center",
                                gap: 6,
                                flexWrap: "wrap",
                              }}
                            >
                              <span>{cap.name}</span>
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
                              <code style={{ fontSize: 10, opacity: 0.75 }}>
                                {cap.source || cap.id}
                              </code>
                            </div>
                            <div className="settings-row-desc">
                              {cap.description}
                            </div>
                            <div
                              style={{
                                display: "flex",
                                gap: 4,
                                flexWrap: "wrap",
                                marginTop: 4,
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
                                  }}
                                >
                                  {toolName}
                                </code>
                              ))}
                            </div>
                          </div>
                          <div
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 8,
                              flexShrink: 0,
                            }}
                          >
                            <span
                              className="settings-scope-tag"
                              style={{
                                color: cap.enabled ? "#6ee7b7" : "#fca5a5",
                                background: cap.enabled
                                  ? "rgba(16, 185, 129, 0.14)"
                                  : "rgba(239, 68, 68, 0.14)",
                              }}
                            >
                              {cap.enabled ? "オプトイン" : "オプトアウト"}
                            </span>
                            <button
                              type="button"
                              role="switch"
                              aria-checked={cap.enabled}
                              className={`settings-toggle-switch ${
                                cap.enabled ? "on" : ""
                              }`}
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
                  </>
                )}
    </>
  );
};
