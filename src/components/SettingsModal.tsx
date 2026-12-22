import React from "react";
import type {
  AgentCapabilityItem,
  AgentKind,
  AutoArchiveIdleHours,
  CompressedSessionCapsuleItem,
  ConnectivityReport,
  HarnessComponentItem,
  HarnessLessonItem,
  HarnessMode,
  HarnessPpcRunResult,
  ProviderAuthQuotaStatus,
  ReasoningEffort,
  SettingsTabId,
  ToolchainStatus,
  WorkspaceInfo,
  WorktreeDepStrategy,
} from "../types/kanban";
import { SettingsSystemTabs } from "./SettingsSystemTabs";
import { SettingsAgentsTab } from "./SettingsAgentsTab";
import {
  SettingsChiaTab,
  type ChiaAutosaveState,
  type ChiaProjectSettingItem,
} from "./SettingsChiaTab";
import type { ChiaWorkspaceTab } from "./ChiaWorkspace";
import { SettingsBrowserTab } from "./SettingsBrowserTab";
import type { ChiaAppearanceConfig, ChiaKarteResponse } from "../lib/chia";
import type { CorrectChiaKarteHandler } from "./ChiaKarteSection";
import type { ResidentPermission, ResidentStatusResponse } from "../lib/residentAgent";
import { SettingsReplyDisplayTab } from "./SettingsReplyDisplayTab";
import type { ResolvedReplyPolishModel } from "../lib/replyHooks/model";
import type { ReplyPolishSettings } from "../lib/replyHooks/settings";
import { SettingsLeftRail, SettingsPaneHeader } from "./SettingsModalChrome";

export interface SettingsModalProps {
  isSettingsOpen: boolean;
  setIsSettingsOpen: React.Dispatch<React.SetStateAction<boolean>>;
  settingsTab: SettingsTabId;
  setSettingsTab: React.Dispatch<React.SetStateAction<SettingsTabId>>;
  browserExtensionsSubview: boolean;
  setBrowserExtensionsSubview: React.Dispatch<React.SetStateAction<boolean>>;
  compressedCapsules: CompressedSessionCapsuleItem[];
  harnessLessons: HarnessLessonItem[];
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
  autoArchiveIdleHours: AutoArchiveIdleHours;
  setAutoArchiveIdleHours: React.Dispatch<React.SetStateAction<AutoArchiveIdleHours>>;
  setArchiveDrawerOpen: React.Dispatch<React.SetStateAction<boolean>>;
  autoReflectionEnabled: boolean;
  setAutoReflectionEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  shadowReviewEnabled: boolean;
  setShadowReviewEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  deltaReflectionEnabled: boolean;
  setDeltaReflectionEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  autoSelfHealEnabled: boolean;
  setAutoSelfHealEnabled: React.Dispatch<React.SetStateAction<boolean>>;
  runningPpc: boolean;
  latestPpcResult: HarnessPpcRunResult | null;
  handleRunProposeProbeCompose: () => Promise<void>;
  handleRunSmartArchiveSweep: (manual?: boolean) => void;
  connectivityReport: ConnectivityReport | null;
  refreshConnectivityReport: () => Promise<void>;
  handleSyncGitHubIssuesAndPrs: (silentToast?: boolean) => Promise<{ prCount: number; issueCount: number; ghAvailable: boolean }>;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
  toolchains: ToolchainStatus[];
  rescanningToolchains?: boolean | undefined;
  onRescanToolchains?: (() => void) | undefined;
  providerStatuses: ProviderAuthQuotaStatus[];
  providerRefreshing: boolean;
  refreshProviderStatuses: (force?: boolean) => Promise<void>;
  ignoredUnknownModels: string[];
  defaultConductorAgent: AgentKind;
  setDefaultConductorAgent: React.Dispatch<React.SetStateAction<AgentKind>>;
  defaultConductorModelId: string;
  setDefaultConductorModelId: React.Dispatch<React.SetStateAction<string>>;
  defaultConductorEffort: ReasoningEffort;
  setDefaultConductorEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  chiaModelMode: "follow_conductor" | "custom";
  setChiaModelMode: React.Dispatch<React.SetStateAction<"follow_conductor" | "custom">>;
  chiaAgent: AgentKind;
  setChiaAgent: React.Dispatch<React.SetStateAction<AgentKind>>;
  chiaModelId: string;
  setChiaModelId: React.Dispatch<React.SetStateAction<string>>;
  chiaEffort: ReasoningEffort;
  setChiaEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  chiaKarte?: ChiaKarteResponse | null | undefined;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  onCorrectChiaKarteEntry?: CorrectChiaKarteHandler | undefined;
  onDeleteChiaKarteEntry?: ((id: string) => void) | undefined;
  chiaAppearance?: ChiaAppearanceConfig | undefined;
  globalSettingsSaveState?: ChiaAutosaveState | undefined;
  onUpdateChiaAppearance?:
    | ((patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => Promise<boolean>)
    | undefined;
  projects?: readonly ChiaProjectSettingItem[] | undefined;
  residentStatus?: ResidentStatusResponse | null | undefined;
  residentPaused?: boolean | undefined;
  onToggleResidentPause?: (() => void) | undefined;
  onUpdateProjectResident?:
    | ((
        projectId: string,
        residentAgent: { enabled: boolean; permission: ResidentPermission }
      ) => Promise<boolean>)
    | undefined;
  onOpenChiaWorkspace?: ((tab?: ChiaWorkspaceTab) => void) | undefined;
  defaultWorkerAgent: AgentKind;
  setDefaultWorkerAgent: React.Dispatch<React.SetStateAction<AgentKind>>;
  defaultWorkerModelId: string;
  setDefaultWorkerModelId: React.Dispatch<React.SetStateAction<string>>;
  defaultWorkerEffort: ReasoningEffort;
  setDefaultWorkerEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  defaultReviewerAgent: AgentKind;
  setDefaultReviewerAgent: React.Dispatch<React.SetStateAction<AgentKind>>;
  defaultReviewerModelId: string;
  setDefaultReviewerModelId: React.Dispatch<React.SetStateAction<string>>;
  defaultReviewerEffort: ReasoningEffort;
  setDefaultReviewerEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  lightweightModelId: string;
  setLightweightModelId: React.Dispatch<React.SetStateAction<string>>;
  lightweightEffort: ReasoningEffort;
  setLightweightEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  replyPolishModel: ResolvedReplyPolishModel;
  replyPolishSettings: ReplyPolishSettings;
  setReplyPolishSettings: React.Dispatch<React.SetStateAction<ReplyPolishSettings>>;
  sideChatModelId: string;
  setSideChatModelId: React.Dispatch<React.SetStateAction<string>>;
  sideChatEffort: ReasoningEffort;
  setSideChatEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  updateStandardSelection: (modelId: string, effort?: ReasoningEffort) => void;
  updateExecutionRoleSelection: (role: "planner" | "subagent", modelId?: string, effort?: ReasoningEffort) => void;
  openSettingsPopover: string | null;
  setOpenSettingsPopover: React.Dispatch<React.SetStateAction<string | null>>;
  harnessComponents: HarnessComponentItem[];
  setHarnessComponents: React.Dispatch<React.SetStateAction<HarnessComponentItem[]>>;
  expandedHarnessKind: string | null;
  setExpandedHarnessKind: React.Dispatch<React.SetStateAction<string | null>>;
  handleSyncHarnessComponentToBackend: (kindSlug: string, content: string, displayName: string) => Promise<void>;
  toolRegistry: AgentCapabilityItem[];
  toolRegistryScopeFilter: "all" | "workspace" | "global" | "builtin" | "subagent";
  setToolRegistryScopeFilter: React.Dispatch<React.SetStateAction<"all" | "workspace" | "global" | "builtin" | "subagent">>;
  isCapabilityEnabled: (id: string) => boolean;
  handleToggleCapability: (capId: string, explicitNext?: boolean, displayName?: string) => Promise<void>;
  handleRescanCapabilities: () => Promise<void>;
  newCapabilityFormOpen: boolean;
  setNewCapabilityFormOpen: React.Dispatch<React.SetStateAction<boolean>>;
  newCapName: string;
  setNewCapName: React.Dispatch<React.SetStateAction<string>>;
  newCapCategory: AgentCapabilityItem["category"];
  setNewCapCategory: React.Dispatch<React.SetStateAction<AgentCapabilityItem["category"]>>;
  newCapSource: string;
  setNewCapSource: React.Dispatch<React.SetStateAction<string>>;
  newCapDesc: string;
  setNewCapDesc: React.Dispatch<React.SetStateAction<string>>;
  newCapTools: string;
  setNewCapTools: React.Dispatch<React.SetStateAction<string>>;
  newCapMcpCommand: string;
  setNewCapMcpCommand: React.Dispatch<React.SetStateAction<string>>;
  newCapMcpArgs: string;
  setNewCapMcpArgs: React.Dispatch<React.SetStateAction<string>>;
  newCapMcpEnv: string;
  setNewCapMcpEnv: React.Dispatch<React.SetStateAction<string>>;
  handleRegisterCustomCapability: (e?: React.FormEvent) => Promise<void>;
  handleRemoveCustomCapability: (capId: string, capName: string) => Promise<void>;
  showRegistryManifestPreview: boolean;
  setShowRegistryManifestPreview: React.Dispatch<React.SetStateAction<boolean>>;
  toolRegistryManifestPreview: string;
  toolRegistryMcpPreview: string;
  handleSpawnSubagentInWorktree: (params: { subagentName: string; description: string; agent?: AgentKind | undefined }) => Promise<void>;
  browserProfileInfo: {
    isolatedProfilePath: string;
    extensionsDir: string;
    cdpEndpoint: string;
    chromePid: number;
    hostIsolated: boolean;
    isolationFlags: string[];
    onePassword: {
      appInstalled: boolean;
      cliInstalled: boolean;
      cliPath: string;
      version: string;
      universalShortcut: string;
    };
    cookies: Array<{
      name: string;
      domain: string;
      path: string;
      secure: boolean;
      httpOnly: boolean;
    }>;
    savedCredentials: Array<{
      id: string;
      origin: string;
      username: string;
      updatedAt: string;
    }>;
    extensions: Array<{
      id: string;
      name: string;
      version: string;
      description: string;
      path: string;
      enabled: boolean;
      source: string;
    }>;
  };
  refreshBrowserProfileInfo: () => Promise<void>;
  customExtPathInput: string;
  setCustomExtPathInput: React.Dispatch<React.SetStateAction<string>>;
  handleImportChromeExtension: (pathStr: string, displayName?: string) => Promise<void>;
  browserOpenLocalIn: "in_app" | "external";
  setBrowserOpenLocalIn: React.Dispatch<React.SetStateAction<"in_app" | "external">>;
  browserOpenWebIn: "in_app" | "external";
  setBrowserOpenWebIn: React.Dispatch<React.SetStateAction<"in_app" | "external">>;
  browserAutoSignIn: boolean;
  setBrowserAutoSignIn: React.Dispatch<React.SetStateAction<boolean>>;
  browserSavePasswords: boolean;
  setBrowserSavePasswords: React.Dispatch<React.SetStateAction<boolean>>;
  browserShowFullUrl: boolean;
  setBrowserShowFullUrl: React.Dispatch<React.SetStateAction<boolean>>;
  newCredOrigin: string;
  setNewCredOrigin: React.Dispatch<React.SetStateAction<string>>;
  newCredUsername: string;
  setNewCredUsername: React.Dispatch<React.SetStateAction<string>>;
  newCredPassword: string;
  setNewCredPassword: React.Dispatch<React.SetStateAction<string>>;
  handleSaveIsolatedCredential: () => Promise<void>;
  handleDeleteIsolatedCredential: (id: string) => Promise<void>;
  handleAutofillCredential: (id?: string, username?: string) => Promise<void>;
  handleClearIsolatedCookies: (domain?: string) => Promise<void>;
  browserSitePermissions: Array<{
    id: string;
    site: string;
    permission: string;
    status: "許可" | "ブロック" | "確認";
    isDefault?: boolean | undefined;
  }>;
  setBrowserSitePermissions: React.Dispatch<
    React.SetStateAction<
      Array<{
        id: string;
        site: string;
        permission: string;
        status: "許可" | "ブロック" | "確認";
        isDefault?: boolean | undefined;
      }>
    >
  >;
}

function renderSystemTabs(props: SettingsModalProps) {
  return (
    <SettingsSystemTabs
      settingsTab={props.settingsTab}
      workspaceInfo={props.workspaceInfo}
      displayName={props.displayName}
      setDisplayName={props.setDisplayName}
      detectedPackageManager={props.detectedPackageManager}
      harnessMode={props.harnessMode}
      setHarnessMode={props.setHarnessMode}
      nativeRuleFiles={props.nativeRuleFiles}
      notifyNeedsDecisionOnly={props.notifyNeedsDecisionOnly}
      setNotifyNeedsDecisionOnly={props.setNotifyNeedsDecisionOnly}
      computerBackgroundMode={props.computerBackgroundMode}
      setComputerBackgroundMode={props.setComputerBackgroundMode}
      computerAutoVerifyShot={props.computerAutoVerifyShot}
      setComputerAutoVerifyShot={props.setComputerAutoVerifyShot}
      agentSkillComputerUse={props.agentSkillComputerUse}
      setAgentSkillComputerUse={props.setAgentSkillComputerUse}
      worktreeDepStrategy={props.worktreeDepStrategy}
      setWorktreeDepStrategy={props.setWorktreeDepStrategy}
      autoCleanMergedWorktree={props.autoCleanMergedWorktree}
      setAutoCleanMergedWorktree={props.setAutoCleanMergedWorktree}
      autoPushAfterHeal={props.autoPushAfterHeal}
      setAutoPushAfterHeal={props.setAutoPushAfterHeal}
      autoSmartArchiveEnabled={props.autoSmartArchiveEnabled}
      setAutoSmartArchiveEnabled={props.setAutoSmartArchiveEnabled}
      autoArchiveIdleHours={props.autoArchiveIdleHours}
      setAutoArchiveIdleHours={props.setAutoArchiveIdleHours}
      onOpenArchiveDrawer={() => {
        props.setIsSettingsOpen(false);
        props.setArchiveDrawerOpen(true);
      }}
      compressedCapsules={props.compressedCapsules}
      autoReflectionEnabled={props.autoReflectionEnabled}
      setAutoReflectionEnabled={props.setAutoReflectionEnabled}
      shadowReviewEnabled={props.shadowReviewEnabled}
      setShadowReviewEnabled={props.setShadowReviewEnabled}
      deltaReflectionEnabled={props.deltaReflectionEnabled}
      setDeltaReflectionEnabled={props.setDeltaReflectionEnabled}
      autoSelfHealEnabled={props.autoSelfHealEnabled}
      setAutoSelfHealEnabled={props.setAutoSelfHealEnabled}
      expandedHarnessKind={props.expandedHarnessKind}
      setExpandedHarnessKind={props.setExpandedHarnessKind}
      harnessComponents={props.harnessComponents}
      setHarnessComponents={props.setHarnessComponents}
      harnessLessons={props.harnessLessons}
      runningPpc={props.runningPpc}
      latestPpcResult={props.latestPpcResult}
      toolRegistry={props.toolRegistry}
      setSettingsTab={props.setSettingsTab}
      setToastMessage={props.setToastMessage}
      setNewCapabilityFormOpen={props.setNewCapabilityFormOpen}
      handleSyncGitHubIssuesAndPrs={props.handleSyncGitHubIssuesAndPrs}
      handleRunSmartArchiveSweep={props.handleRunSmartArchiveSweep}
      handleSyncHarnessComponentToBackend={props.handleSyncHarnessComponentToBackend}
      handleRunProposeProbeCompose={props.handleRunProposeProbeCompose}
      handleRescanCapabilities={props.handleRescanCapabilities}
      handleToggleCapability={props.handleToggleCapability}
      connectivityReport={props.connectivityReport}
      onRefreshConnectivity={props.refreshConnectivityReport}
      onJumpToFixTarget={(fixTarget) => {
        if (fixTarget.includes("provider") || fixTarget.includes("agent") || fixTarget.includes("cooldown")) {
          props.setSettingsTab("agents");
        } else if (fixTarget.includes("harness")) {
          props.setSettingsTab("harness");
        } else {
          props.setSettingsTab("general");
        }
      }}
    />
  );
}

function renderAgentsTab(props: SettingsModalProps) {
  return (
    <SettingsAgentsTab
      toolchains={props.toolchains}
      rescanningToolchains={props.rescanningToolchains}
      onRescanToolchains={props.onRescanToolchains}
      providerStatuses={props.providerStatuses}
      providerRefreshing={props.providerRefreshing}
      refreshProviderStatuses={props.refreshProviderStatuses}
      ignoredUnknownModels={props.ignoredUnknownModels}
      defaultConductorAgent={props.defaultConductorAgent}
      setDefaultConductorAgent={props.setDefaultConductorAgent}
      defaultConductorModelId={props.defaultConductorModelId}
      setDefaultConductorModelId={props.setDefaultConductorModelId}
      defaultConductorEffort={props.defaultConductorEffort}
      setDefaultConductorEffort={props.setDefaultConductorEffort}
      defaultWorkerAgent={props.defaultWorkerAgent}
      setDefaultWorkerAgent={props.setDefaultWorkerAgent}
      defaultWorkerModelId={props.defaultWorkerModelId}
      setDefaultWorkerModelId={props.setDefaultWorkerModelId}
      defaultWorkerEffort={props.defaultWorkerEffort}
      setDefaultWorkerEffort={props.setDefaultWorkerEffort}
      defaultReviewerAgent={props.defaultReviewerAgent}
      setDefaultReviewerAgent={props.setDefaultReviewerAgent}
      defaultReviewerModelId={props.defaultReviewerModelId}
      setDefaultReviewerModelId={props.setDefaultReviewerModelId}
      defaultReviewerEffort={props.defaultReviewerEffort}
      setDefaultReviewerEffort={props.setDefaultReviewerEffort}
      lightweightModelId={props.lightweightModelId}
      setLightweightModelId={props.setLightweightModelId}
      lightweightEffort={props.lightweightEffort}
      setLightweightEffort={props.setLightweightEffort}
      setSideChatModelId={props.setSideChatModelId}
      setSideChatEffort={props.setSideChatEffort}
      updateStandardSelection={props.updateStandardSelection}
      updateExecutionRoleSelection={props.updateExecutionRoleSelection}
      openSettingsPopover={props.openSettingsPopover}
      setOpenSettingsPopover={props.setOpenSettingsPopover}
      setBrowserExtensionsSubview={props.setBrowserExtensionsSubview}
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
      setSettingsTab={props.setSettingsTab}
    />
  );
}

function renderBrowserTab(props: SettingsModalProps) {
  return (
    <SettingsBrowserTab
      browserExtensionsSubview={props.browserExtensionsSubview}
      setBrowserExtensionsSubview={props.setBrowserExtensionsSubview}
      browserProfileInfo={props.browserProfileInfo}
      refreshBrowserProfileInfo={props.refreshBrowserProfileInfo}
      customExtPathInput={props.customExtPathInput}
      setCustomExtPathInput={props.setCustomExtPathInput}
      handleImportChromeExtension={props.handleImportChromeExtension}
      browserOpenLocalIn={props.browserOpenLocalIn}
      setBrowserOpenLocalIn={props.setBrowserOpenLocalIn}
      browserOpenWebIn={props.browserOpenWebIn}
      setBrowserOpenWebIn={props.setBrowserOpenWebIn}
      browserAutoSignIn={props.browserAutoSignIn}
      setBrowserAutoSignIn={props.setBrowserAutoSignIn}
      browserSavePasswords={props.browserSavePasswords}
      setBrowserSavePasswords={props.setBrowserSavePasswords}
      browserShowFullUrl={props.browserShowFullUrl}
      setBrowserShowFullUrl={props.setBrowserShowFullUrl}
      newCredOrigin={props.newCredOrigin}
      setNewCredOrigin={props.setNewCredOrigin}
      newCredUsername={props.newCredUsername}
      setNewCredUsername={props.setNewCredUsername}
      newCredPassword={props.newCredPassword}
      setNewCredPassword={props.setNewCredPassword}
      handleSaveIsolatedCredential={props.handleSaveIsolatedCredential}
      handleDeleteIsolatedCredential={props.handleDeleteIsolatedCredential}
      handleAutofillCredential={props.handleAutofillCredential}
      handleClearIsolatedCookies={props.handleClearIsolatedCookies}
      browserSitePermissions={props.browserSitePermissions}
      setBrowserSitePermissions={props.setBrowserSitePermissions}
      openSettingsPopover={props.openSettingsPopover}
      setOpenSettingsPopover={props.setOpenSettingsPopover}
      isCapabilityEnabled={props.isCapabilityEnabled}
      handleToggleCapability={props.handleToggleCapability}
    />
  );
}

export const SettingsModal = React.memo<SettingsModalProps>((props) => {
  if (!props.isSettingsOpen) return null;
  return (
    <div
      className="settings-modal-backdrop"
      onClick={() => props.setIsSettingsOpen(false)}
    >
      <div
        className="settings-shell-card"
        onClick={(e) => e.stopPropagation()}
      >
        <SettingsLeftRail
          settingsTab={props.settingsTab}
          setSettingsTab={props.setSettingsTab}
          setBrowserExtensionsSubview={props.setBrowserExtensionsSubview}
          compressedCount={props.compressedCapsules.length}
          lessonsCount={props.harnessLessons.length}
        />
        <section className="settings-right-pane">
          <SettingsPaneHeader
            settingsTab={props.settingsTab}
            browserExtensionsSubview={props.browserExtensionsSubview}
            setBrowserExtensionsSubview={props.setBrowserExtensionsSubview}
            onClose={() => props.setIsSettingsOpen(false)}
          />
          <div className="settings-pane-body">
            {renderSystemTabs(props)}
            {props.settingsTab === "reply_display" && (
              <SettingsReplyDisplayTab
                settings={props.replyPolishSettings}
                setSettings={props.setReplyPolishSettings}
                lightweightModelId={props.lightweightModelId}
                replyPolishModel={props.replyPolishModel}
                openSettingsPopover={props.openSettingsPopover}
                setOpenSettingsPopover={props.setOpenSettingsPopover}
                setToastMessage={props.setToastMessage}
              />
            )}
            {props.settingsTab === "agents" && renderAgentsTab(props)}
            {props.settingsTab === "chia" && (
              <SettingsChiaTab
                chiaModelMode={props.chiaModelMode}
                setChiaModelMode={props.setChiaModelMode}
                chiaAgent={props.chiaAgent}
                setChiaAgent={props.setChiaAgent}
                chiaModelId={props.chiaModelId}
                setChiaModelId={props.setChiaModelId}
                chiaEffort={props.chiaEffort}
                setChiaEffort={props.setChiaEffort}
                defaultConductorAgent={props.defaultConductorAgent}
                defaultConductorModelId={props.defaultConductorModelId}
                defaultConductorEffort={props.defaultConductorEffort}
                chiaKarte={props.chiaKarte}
                onToggleChiaKarteLearning={props.onToggleChiaKarteLearning}
                onCorrectChiaKarteEntry={props.onCorrectChiaKarteEntry}
                onDeleteChiaKarteEntry={props.onDeleteChiaKarteEntry}
                chiaAppearance={props.chiaAppearance}
                globalSettingsSaveState={props.globalSettingsSaveState}
                onUpdateChiaAppearance={props.onUpdateChiaAppearance}
                projects={props.projects}
                residentStatus={props.residentStatus}
                residentPaused={props.residentPaused}
                onToggleResidentPause={props.onToggleResidentPause}
                onUpdateProjectResident={props.onUpdateProjectResident}
                onOpenChiaWorkspace={props.onOpenChiaWorkspace}
              />
            )}
            {props.settingsTab === "browser" && renderBrowserTab(props)}
          </div>
        </section>
      </div>
    </div>
  );
});
