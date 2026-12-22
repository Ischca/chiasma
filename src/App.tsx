import { resolveRunTargetRepoPath } from "./lib/sessionRepoTarget";
import { resolveProjectSessionRepoPath } from "./lib/projectSwitchHelpers";
import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { isImeComposingEvent } from "./lib/ime";
import { extractSessionSummaryInput, summarizeEpicStatuses } from "./lib/epicSummary";
import { AttentionQueuePanel } from "./components/AttentionQueuePanel";
import { ChiaWorkspace, type ChiaWorkspaceTab, type ChiaWorkspaceTabRequest } from "./components/ChiaWorkspace";
import { useWorkEntityDispatch } from "./hooks/useWorkEntityDispatch";
import { resolveAttentionItemTarget } from "./lib/workEntityActions";
import { fromEpicSubItem, fromQuickSession } from "./lib/workEntityAdapters/session";
import {
  fetchResidentAttention,
  fetchResidentStatus,
  mergeResidentAttentionItems,
  setResidentPaused,
  type ResidentAttentionItem,
  type ResidentStatusResponse,
} from "./lib/residentAgent";
import {
  correctChiaKarteEntry,
  delegateChiaBots,
  deleteChiaKarteEntry,
  deriveChiaActivityState,
  evaluateChiaNow,
  fetchChiaBots,
  fetchChiaGrowth,
  fetchChiaKarte,
  fetchChiaStatus,
  setChiaKarteLearning,
  updateChiaAppearance,
  type ChiaAppearanceConfig,
  type ChiaBotsResponse,
  type ChiaGrowthResponse,
  type ChiaKarteResponse,
  type ChiaStatusResponse,
  type KarteCategory,
} from "./lib/chia";
import {
  buildAttentionQueueItems,
  buildAutoResumeQueuedEntry,
  classifyDisconnectedProbeResult,
  evaluateSupervisorBatch,
  recordDisconnectedProbeFailure,
  resetAutoResumeProgress,
  shouldSendTurnCompletionNotification,
  shouldUpdateLastAgentEventAt,
  type AttentionQueueItem,
  type AutoResumeTracker,
  type DisconnectedProbeOutcome,
} from "./lib/sessionSupervisor";
import {
  MANAGED_DECISION_STATUSES,
  applyTurnSummaryToSession,
  computeEpicStageFromItems,
  getEpicStatusCategoryUnified,
  resolveManagedRunIndicator,
  resolveManagedStatusForSession,
  resolvePostTurnTransition,
  resolveQuickSessionPlacement,
  resolveQuickSessionStage,
  resolveRunStartStage,
  findLatestErrorSinceLastUser,
  hasAssistantReplySinceLastUser,
  isSessionDone,
  resolveSessionStopReasonFor,
  resolveSubItemPlacement,
  resolveSubItemStage,
  type SessionStopReason,
} from "./lib/sessionStatus";
import { resolveQuickStatusCategory, type QuickStatusCategory } from "./lib/sessionStatusIndicator";
import {
  countOverviewFilteredSessions,
  doesEpicMatchOverviewFilter,
} from "./lib/overviewFilter";
import {
  AUTH_REQUIRED_MANAGED_STATUS,
  isAuthRequiredSummary,
  type ManagedRunDescriptor,
  type ManagedRunFailureInfo,
  resolveManagedRunFailureInfo,
  resolveManagedRunStatus,
} from "./lib/providerAuth";
import { queueTerminalInitialInput } from "./lib/terminalInitialInput";
import { useProviderLoginFlow } from "./hooks/useProviderLoginFlow";
import { ProviderAuthContext } from "./components/ProviderAuthContext";
import type {
  AgentCapabilityItem,
  AgentKind,
  ArtifactItem,
  AutoArchiveIdleHours,
  BrowserHistoryEntry,
  CenterMode,
  ChangePrItem,
  ChatImageAttachment,
  ComposerMenuKind,
  CompressedSessionCapsuleItem,
  ComposerExecutionSettings,
  ConnectivityReport,
  DiffModalState,
  EpicBoardEntry,
  EpicGroup,
  EpicSharedBoard,
  EpicSubItem,
  ExecutionConfig,
  ExecutionMode,
  HarnessComponentItem,
  HarnessComponentKind,
  HarnessLessonItem,
  HarnessMode,
  HarnessPpcRunResult,
  PastedImageAttachment,
  PrDetailsState,
  ProjectsPayload,
  GitHubPrDetail,
  ProviderAuthQuotaStatus,
  PulseDigest,
  PrAutopilotMode,
  QuickStandaloneSession,
  ReasoningEffort,
  RightChangesDiffState,
  RightDockTab,
  SessionLogEntry,
  SettingsTabId,
  ToolchainStatus,
  WorkStage,
  WorkspaceInfo,
  WorktreeDepStrategy,
  WorktreeFileStat,
} from "./types/kanban";
import {
  BRIDGE_BASE_URL,
  apiFetch,
  subscribeSessionEvents,
  withAuthUrl,
} from "./lib/api";
import {
  AGENT_LABELS,
  DEFAULT_HARNESS_COMPONENTS,
  LOCAL_STORAGE_STATE_KEY,
  UNIFIED_MODEL_CATALOG,
  createDefaultExecutionConfig,
  formatModelEffortBadge,
  getModelSpecById,
  normalizeEffortForSpec,
  normalizeExecutionConfig,
  normalizeModelSelection,
  registerCustomModelId,
  resolveExecutionConfigFromWorkspaceState,
  setCustomModelIdsForCatalog,
  syncEnvironmentModelCatalog,
} from "./lib/modelCatalog";
import {
  type StreamMetaSnapshot,
  type StreamRawEvent,
  appendStreamLogEntries,
  buildAgentHandoffPrefix,
  isResumeSessionNotFoundText,
  mergeExternalSessionState,
  mergeHydratedSessionLogs,
  parseLeadingModelMention,
  processIncomingStreamEvents,
  resolveExternalSessionIdForAgent,
} from "./lib/sessionStream";
import { describeExecutionError } from "./lib/executionError";
import {
  isDefaultSessionTitle,
  resolveLightweightEpicName,
  resolveLightweightSessionTitle,
  resolveProvisionalTitle,
  shouldSummarizeInitSession,
} from "./lib/sessionTitle";
import {
  type GlobalSettingsPayload,
  GLOBAL_SETTINGS_SCHEMA_VERSION,
  LOCAL_STORAGE_GLOBAL_SETTINGS_KEY,
  extractRoleEfforts,
  hasPersistedGlobalSettings,
  mergeGlobalSettings,
} from "./lib/globalSettings";
import { useWorkspaceSave, pendingSaveKey, readPendingExecution } from "./lib/useWorkspaceSave";
import { useProjectsAndSpaces } from "./hooks/useProjectsAndSpaces";
import { useSmartArchive } from "./hooks/useSmartArchive";
import { useWorktreeGitActions } from "./hooks/useWorktreeGitActions";
import { useEpicSharedBoardAndKanban } from "./hooks/useEpicSharedBoardAndKanban";
import { useSessionProposals } from "./hooks/useSessionProposals";
import { parseSessionProposals } from "./lib/sessionProposals";
import { useHarnessAndGitHub } from "./hooks/useHarnessAndGitHub";
import { useLinkedWorkWatch } from "./hooks/useLinkedWorkWatch";
import { useWorktreeReclaim } from "./hooks/useWorktreeReclaim";
import { usePrAutopilot } from "./hooks/usePrAutopilot";
import { parsePrAutopilotConfig } from "./lib/prAutopilotWatch";
import { createInitialPrAutopilotState } from "./lib/prAutopilot";
import { buildSessionPrAutopilotProps, prAutopilotModeLabel } from "./lib/prAutopilotDisplay";
import { useRightWorkspaceDock } from "./hooks/useRightWorkspaceDock";
import { useBrowserVaultActions } from "./hooks/useBrowserVaultActions";
import { useLinkRouting } from "./hooks/useLinkRouting";
import { useDialogFocus } from "./lib/useDialogFocus";
import {
  getComposerDraftKey,
  useComposerDrafts,
} from "./lib/useComposerDrafts";
import { useSessionComposerSettings } from "./hooks/useSessionComposerSettings";
import { useSessionUiState } from "./hooks/useSessionUiState";
import {
  findDockSessionId,
  resolveDockWorkspace,
  toSessionUiKey,
  DEFAULT_SIDE_CHAT_EFFORT,
  DEFAULT_SIDE_CHAT_MODEL_ID,
  type SessionUiSnapshot,
} from "./lib/sessionUiState";
import {
  findSessionModelSnapshot,
  resolveSessionComposerSettings,
  toSessionSettingsKey,
  withStandardSelection,
  type ComposerDefaults,
  type SessionApprovalMode,
} from "./lib/sessionComposerSettings";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { ReplyPolishConsentDialog } from "./components/ReplyPolishConsentDialog";
import { resolveReplyPolishModel } from "./lib/replyHooks/model";
import { ReplyPolishProvider } from "./lib/replyHooks/ReplyPolishContext";
import { DEFAULT_REPLY_POLISH_SETTINGS, type ReplyPolishSettings } from "./lib/replyHooks/settings";
import {
  ModelEffortPopover,
  type ExecutionRoleTarget,
} from "./components/ModelEffortPopover";
import { DiffViewerModal } from "./components/DiffViewerModal";
import { CommandPaletteModal } from "./components/CommandPaletteModal";
import { PromptComposer } from "./components/PromptComposer";
import { type SideChatMessage } from "./components/SideChatPane";
import {
  EXTERNAL_EDITOR_OPTIONS,
  EXTERNAL_EDITOR_STORAGE_KEY,
  type ExternalEditorApp,
} from "./lib/externalEditors";
import { CenterHeader } from "./components/CenterHeader";
import { EpicsOverviewBoard } from "./components/EpicsOverviewBoard";
import { EpicDetailKanbanBoard } from "./components/EpicDetailKanbanBoard";
import { GitHubIssuesView } from "./components/GitHubIssuesView";
import { applyIssueDetailToSessions, applyPrDetailToSessions } from "./lib/githubActions";
import {
  fetchBaseForConflictFix,
  patchSessionWithManualConflictFix,
  resolveTargetSessionInfo,
  validateSessionForPrConflictFix,
  type SendPrConflictFixResult,
} from "./lib/prConflictFix";
import type { LinkedSessionTarget } from "./lib/sessionLinkDisplay";
import { useSessionManualCompletion } from "./hooks/useSessionManualCompletion";
import {
  parseManualCompletion,
  releaseQuickManualCompletion,
  releaseSubItemManualCompletion,
} from "./lib/sessionCompletion";
import { SessionGitHubMenuPane } from "./components/SessionGitHubMenuPane";
import { resolveLinkedIssues, resolveLinkedPrs } from "./lib/sessionLinks";
import { RightWorkspaceDock } from "./components/RightWorkspaceDock";
import { LeftSidebar } from "./components/LeftSidebar";
import { SidebarEpicRow, SidebarQuickRow } from "./components/SidebarSessionRows";
import { QuickSessionStage } from "./components/QuickSessionStage";
import { NewSessionLandingView } from "./components/NewSessionLandingView";
import { FocusedSubSessionStage } from "./components/FocusedSubSessionStage";
import {
  ComposerEnvironmentStrip,
  type DraftSessionConfigState,
} from "./components/ComposerEnvironmentStrip";
import { ComposerIssuePicker } from "./components/ComposerIssuePicker";
import {
  buildIssueStartLinkFields,
  buildNewSessionIssueFields,
  enrichFirstTurnPromptWithIssue,
} from "./lib/githubIssues";
import {
  ComposerModelSelectorSlot,
  ComposerRightActionBar,
  TargetEpicTrigger,
} from "./components/ComposerModelAndTargetStrip";
import { SettingsModal } from "./components/SettingsModal";
import { ArchiveDrawer } from "./components/ArchiveDrawer";
import { ProjectCreateModal } from "./components/ProjectCreateModal";
import { ProjectHubView } from "./components/ProjectHubView";
import { ProjectQuickJumpModal } from "./components/ProjectQuickJumpModal";
import {
  dequeueTargetTurnForImmediateSend,
  findNextQueuedTurnEntry,
  findTurnDispatch,
  parseBusyReason,
  planImmediateQueuedTurnSend,
  reduceTurnDispatch,
  restoreQueuedTurnEntry,
  resolveComposerStatusLabel,
  TURN_START_SLOW_MS,
  TURN_START_STALL_MS,
  resolveQueuedTurnBlocker,
  resolveTurnDeliveryPhase,
  type RunClock,
  type TurnDeliveryView,
  type TurnDispatchEvent,
  type TurnDispatchMap,
} from "./lib/queuedTurns";
import { ImagePreview } from "./components/ImagePreview";
import type { ContinuousGoal } from "./components/GoalPanel";
import type { OrchestratorRun } from "./components/OrchestratorPanel";
import { goalRequest } from "./lib/goalClient";
import {
  type RunningCandidate,
  classifyDirectProbe,
  collectRunningCandidates,
  dedupeEpicItems,
  dedupeSessionsById,
  demoteGhostEpicItems,
  demoteGhostQuickSessions,
  findGhostRunningSessionIds,
  MANAGED_ACTIVE_STATUSES,
} from "./lib/workspaceSessionReconcile";
import { applyDirectRunLogEntry } from "./lib/directTurnSubmission";
import {
  type JsonRecord,
  type ReloadComposerState,
  asNumber,
  asString,
  filterArray,
  findLastUserEntry,
  isAgentCapabilityItem,
  isCompressedSessionCapsuleItem,
  isConnectivityReport,
  isEpicGroup,
  isHarnessComponentItem,
  isHarnessLessonItem,
  isJsonRecord,
  isProviderAuthQuotaStatus,
  isQuickStandaloneSession,
  isSessionLogEntry,
  isSettingsTabId,
  isSignalAborted,
  isStreamRawEvent,
  isToolchainStatus,
  isWorkspaceStatePayload,
  isWorktreeFileStat,
  parseJsonRecord,
  parseJsonUnknown,
  parseSessionLinkFields,
  readJsonRecord,
  stripSavedImageDataUrls,
} from "./lib/workspaceGuards";

function formatBranchLabel(branch?: string  , fallback?: string  ): string {
  return branch?.trim() || fallback?.trim() || "main";
}

declare global {
  interface Window {
    __chiasmaReloadComposer?: ReloadComposerState | undefined;
    __prepareChiasmaHotReload?: (() => Promise<ReloadComposerState | null>) | undefined;
    __flushChiasmaWorkspace?: (() => Promise<boolean>) | undefined;
    __onChiasmaHotReloadEvent?: ((evt: {
      kind?: string | undefined;
      message?: string | undefined;
      timestamp?: number | undefined;
      pid?: number | undefined;
    }) => void) | undefined;
    __AGENT_KANBAN_NATIVE_MULTIWEBVIEW__?: boolean | undefined;
    __CHIASMA_NATIVE_DESKTOP__?: boolean | undefined;
    __onChiasmaElementPicked?: ((payload: Record<string, unknown>) => void) | undefined;
    __onNativeBrowserStateUpdate?: ((state: {
      url?: string | undefined;
      title?: string | undefined;
    }) => void) | undefined;
    __chiasmaMenuAction?: ((action: string) => void) | undefined;
    webkit?: {
      messageHandlers?: {
        agentKanbanNativeBrowser?: {
          postMessage: (m: Record<string, unknown>) => void;
        } | undefined;
      } | undefined;
    } | undefined;
  }
}

// eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
export function App() {
  const { status: workspaceSaveStatus, error: workspaceSaveError, queue: workspaceSaveQueue } =
    useWorkspaceSave();
  const reloadComposerRef = useRef<ReloadComposerState>();
  const pendingPostSwitchModeRef = useRef<"new_session" | "project_hub" | null>(null);
  const [composerPreviewImage, setComposerPreviewImage] = useState<{
    src: string;
    name: string;
  } | null>(null);
  const [epics, setEpics] = useState<EpicGroup[]>([]);
  const [quickSessions, setQuickSessions] = useState<QuickStandaloneSession[]>(
    []
  );
  const epicsRef = useRef<EpicGroup[]>(epics);
  epicsRef.current = epics;
  const quickSessionsRef = useRef<QuickStandaloneSession[]>(quickSessions);
  quickSessionsRef.current = quickSessions;
  const [compressedCapsules, setCompressedCapsules] = useState<
    CompressedSessionCapsuleItem[]
  >([]);
  const [archiveDrawerOpen, setArchiveDrawerOpen] = useState<boolean>(false);
  const [projectsPayload, setProjectsPayload] = useState<ProjectsPayload>({
    activeSpaceId: "work",
    activeProjectId: "",
    spaces: [
      { id: "work", name: "仕事", icon: "briefcase", accentColor: "#60a5fa", sortOrder: 0 },
      { id: "personal", name: "個人", icon: "sparkles", accentColor: "#a78bfa", sortOrder: 1 },
    ],
    projects: [],
  });
  const [projectCreateOpen, setProjectCreateOpen] = useState<boolean>(false);
  const [projectCreateBusy, setProjectCreateBusy] = useState<boolean>(false);
  const [projectQuickJumpOpen, setProjectQuickJumpOpen] = useState<boolean>(false);
  const [expandedProjectIds, setExpandedProjectIds] = useState<Record<string, boolean>>({});
  const [projectMenuOpenId, setProjectMenuOpenId] = useState<string | null>(null);
  const [spaceAddOpen, setSpaceAddOpen] = useState<boolean>(false);
  const [spaceAddName, setSpaceAddName] = useState<string>("");
  const [spaceAddColor, setSpaceAddColor] = useState<string>("#34d399");
  const [archiveTargetProjectId, setArchiveTargetProjectId] = useState<string | null>(null);
  const [archiveTargetCapsules, setArchiveTargetCapsules] = useState<
    CompressedSessionCapsuleItem[]
  >([]);
  const [archiveTargetLoading, setArchiveTargetLoading] = useState<boolean>(false);
  const [selectedSessionRepoPath, setSelectedSessionRepoPath] = useState<string>("");
  const [autoArchiveIdleHours, setAutoArchiveIdleHours] =
    useState<AutoArchiveIdleHours>(24);
  const [settingsTab, setSettingsTab] = useState<SettingsTabId>("general");
  const [expandedHarnessKind, setExpandedHarnessKind] = useState<string | null>(
    null
  );
  const [notifyNeedsDecisionOnly, setNotifyNeedsDecisionOnly] =
    useState<boolean>(true);
  const [displayName, setDisplayName] = useState<string>("");
  const [autoCleanMergedWorktree, setAutoCleanMergedWorktree] =
    useState<boolean>(true);
  const [autoPushAfterHeal, setAutoPushAfterHeal] = useState<boolean>(false);
  const [harnessMode, setHarnessMode] = useState<HarnessMode>("native_first");
  const [nativeRuleFiles, setNativeRuleFiles] = useState<string[]>([]);
  const [autoReflectionEnabled, setAutoReflectionEnabled] =
    useState<boolean>(true);
  const [shadowReviewEnabled, setShadowReviewEnabled] =
    useState<boolean>(true);
  const [deltaReflectionEnabled, setDeltaReflectionEnabled] =
    useState<boolean>(true);
  const [latestDeltaNotice, setLatestDeltaNotice] = useState<{
    sessionId: string;
    lessonId: string;
    componentSlug: string;
    ruleText: string;
  } | null>(null);
  const [autoSelfHealEnabled, setAutoSelfHealEnabled] = useState<boolean>(true);
  const [autoSmartArchiveEnabled, setAutoSmartArchiveEnabled] =
    useState<boolean>(true);
  const [harnessComponents, setHarnessComponents] = useState<
    HarnessComponentItem[]
  >(DEFAULT_HARNESS_COMPONENTS);
  const [harnessLessons, setHarnessLessons] = useState<HarnessLessonItem[]>([]);
  const [latestPpcResult, setLatestPpcResult] =
    useState<HarnessPpcRunResult | null>(null);
  const [runningPpc, setRunningPpc] = useState<boolean>(false);
  const [healingTargetId, setHealingTargetId] = useState<string | null>(null);
  const [workspaceRestoreStatus, setWorkspaceRestoreStatus] =
    useState<"loading" | "ready" | "error" | "legacy_error">("loading");
  const [restoreAttempt, setRestoreAttempt] = useState(0);
  const stateLoaded = workspaceRestoreStatus === "ready";
  const isSwitchingRepoRef = useRef(false);
  const expectedRestoreRepoRef = useRef<string>();
  const repoEpochRef = useRef(0);
  const activeStreamAbortsRef = useRef(new Set<() => void>());
  const restoredHarnessLessonsRef = useRef(false);
  const lastSavedGlobalJsonRef = useRef<string>("");
  const skipNextGlobalNetworkSaveRef = useRef<boolean>(false);
  const latestGlobalPayloadRef = useRef<string>("");
  const globalSaveTimerRef = useRef<number | undefined>(undefined);
  const globalSaveInFlightRef = useRef<Promise<boolean> | null>(null);
  const [globalSaveState, setGlobalSaveState] = useState<"idle" | "saving" | "saved" | "error">("idle");
  const globalSaveUiSeqRef = useRef<number>(0);
  const globalSaveResetTimerRef = useRef<number | undefined>(undefined);

  useEffect(() => {
    return () => {
      window.clearTimeout(globalSaveResetTimerRef.current);
    };
  }, []);

  const applyGlobalSaveOutcome = (ok: boolean, uiSeq: number) => {
    if (globalSaveUiSeqRef.current !== uiSeq) return;
    if (!ok) {
      setGlobalSaveState("error");
      return;
    }
    setGlobalSaveState("saved");
    globalSaveResetTimerRef.current = window.setTimeout(() => {
      if (globalSaveUiSeqRef.current === uiSeq) {
        setGlobalSaveState("idle");
      }
    }, 2400);
  };

  const flushGlobalSettingsNow = async (): Promise<boolean> => {
    window.clearTimeout(globalSaveTimerRef.current);
    globalSaveTimerRef.current = undefined;
    if (globalSaveInFlightRef.current) {
      await globalSaveInFlightRef.current;
    }
    const payload = latestGlobalPayloadRef.current;
    if (!payload || payload === lastSavedGlobalJsonRef.current) {
      return true;
    }
    const uiSeq = globalSaveUiSeqRef.current;
    window.clearTimeout(globalSaveResetTimerRef.current);
    setGlobalSaveState("saving");
    try {
      localStorage.setItem(LOCAL_STORAGE_GLOBAL_SETTINGS_KEY, payload);
    } catch {
      // ignore storage quota errors
    }
    const req = apiFetch(`${BRIDGE_BASE_URL}/api/settings/global`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: payload,
    })
      .then(async (res) => {
        const result = await readJsonRecord(res);
        if (res.ok && result?.["status"] === "ok") {
          lastSavedGlobalJsonRef.current = payload;
          return true;
        }
        return false;
      })
      .catch(() => false)
      .finally(() => {
        if (globalSaveInFlightRef.current === req) {
          globalSaveInFlightRef.current = null;
        }
      });
    globalSaveInFlightRef.current = req;
    const ok = await req;
    const latest = latestGlobalPayloadRef.current;
    if (latest && latest !== lastSavedGlobalJsonRef.current && latest !== payload) {
      return flushGlobalSettingsNow();
    }
    if (latest && latest === lastSavedGlobalJsonRef.current && globalSaveUiSeqRef.current !== uiSeq) {
      setGlobalSaveState("idle");
      return true;
    }
    applyGlobalSaveOutcome(ok, uiSeq);
    return ok;
  };

  // Unified Role-Based Default Agent, Model & Reasoning Effort Settings (overridable per session/action)
  const [defaultWorkerAgent, setDefaultWorkerAgent] =
    useState<AgentKind>("claude_code");
  const [defaultWorkerModelId, setDefaultWorkerModelId] =
    useState<string>("claude-opus-5-5");
  const [defaultWorkerEffort, setDefaultWorkerEffort] =
    useState<ReasoningEffort>("high");

  const [defaultConductorAgent, setDefaultConductorAgent] =
    useState<AgentKind>("claude_code");
  const [defaultConductorModelId, setDefaultConductorModelId] =
    useState<string>("claude-opus-5-5");
  const [defaultConductorEffort, setDefaultConductorEffort] =
    useState<ReasoningEffort>("xhigh");

  const [chiaModelMode, setChiaModelMode] = useState<"follow_conductor" | "custom">(
    "follow_conductor"
  );
  const [chiaAgent, setChiaAgent] = useState<AgentKind>("claude_code");
  const [chiaModelId, setChiaModelId] = useState<string>("claude-opus-5-5");
  const [chiaEffort, setChiaEffort] = useState<ReasoningEffort>("xhigh");

  const [defaultReviewerAgent, setDefaultReviewerAgent] =
    useState<AgentKind>("codex");
  const [defaultReviewerModelId, setDefaultReviewerModelId] =
    useState<string>("gpt-6.2-sol");
  const [defaultReviewerEffort, setDefaultReviewerEffort] =
    useState<ReasoningEffort>("high");

  // Dedicated Lightweight Model + Effort for Session Titling, Branch Slug, 3-Line Digest & Smart Compression
  const [lightweightModelId, setLightweightModelId] =
    useState<string>("claude-haiku-5-5");
  const [lightweightEffort, setLightweightEffort] =
    useState<ReasoningEffort>("low");
  const [autoLightweightSummarize, setAutoLightweightSummarize] =
    useState<boolean>(true);
  const [customModelIds, setCustomModelIds] = useState<string[]>([]);
  // Display-only reply polishing (static hooks + optional lightweight-model rewrite)
  const [replyPolishSettings, setReplyPolishSettings] =
    useState<ReplyPolishSettings>(DEFAULT_REPLY_POLISH_SETTINGS);
  const [replyPolishConsentOpen, setReplyPolishConsentOpen] = useState<boolean>(false);
  const [autoResumeEnabled, setAutoResumeEnabled] = useState<boolean>(false);
  const [autoResumePaused, setAutoResumePaused] = useState<boolean>(false);

  const [isSettingsOpen, setIsSettingsOpen] = useState<boolean>(false);

  // Strict Single-Context Focus: either 1 Epic Room OR 1 Quick Standalone Session
  const [activeEpicId, setActiveEpicId] = useState<string>("");
  const [selectedQuickId, setSelectedQuickId] = useState<string | null>(null);
  const [selectedSubItemId, setSelectedSubItemId] = useState<string | null>(
    null
  );

  // Center Mode: "all_epics" (Top-Level All-Epics Overview) | "table" (Single-Epic Kanban) | "focus_card" (Individual Session Detail) | "new_session" (Draft Landing View — zero garbage created if cancelled)
  const [centerMode, setCenterMode] = useState<CenterMode>("all_epics");

  // Draft configuration for New Session Landing Screen (only materialized when user submits prompt)
  const [draftSessionConfig, setDraftSessionConfig] = useState<DraftSessionConfigState>({
    targetEpicId: null,
    targetStage: "in_progress",
    worktreeMode: "isolated_worktree",
    linkedIssue: null,
  });

  // Composer Popovers & Confirm Dialog State
  const [confirmDialogState, setConfirmDialogState] = useState<{
    open: boolean;
    title: string;
    message: string;
    confirmLabel?: string | undefined;
    destructive?: boolean | undefined;
    onConfirm: () => void;
  } | null>(null);
  const [composerMenuOpen, setComposerMenuOpen] = useState<ComposerMenuKind>(null);
  const [goalRefresh, setGoalRefresh] = useState(0);
  const [orchestratorRefresh, setOrchestratorRefresh] = useState(0);
  const goalSessionIdsRef = useRef(new Set<string>());
  const goalDraftRef = useRef<{ key: string; id: string; requestId: string }>();
  const submitPendingRef = useRef(false);
  const [composerSubmitting, setComposerSubmitting] = useState(false);
  const directTurnsInFlight = useRef(new Map<string, symbol>());
  const activePollingSessionsRef = useRef(new Set<string>());
  /** 送信直後の状態表示専用。送信してよいかの判定には directTurnsInFlight / activePollingSessionsRef を使う。 */
  const [turnDispatchBySession, setTurnDispatchBySession] = useState<TurnDispatchMap>({});
  const turnDispatchRef = useRef<TurnDispatchMap>({});
  turnDispatchRef.current = turnDispatchBySession;
  const dispatchTurn = useCallback((sessionId: string, event: TurnDispatchEvent) => {
    setTurnDispatchBySession((previous) => reduceTurnDispatch(previous, sessionId, event));
  }, []);
  const streamGenerationsRef = useRef(new Map<string, symbol>());
  const stopRequestedSessionsRef = useRef(new Set<string>());
  const [stoppingSessionId, setStoppingSessionId] = useState<string>();
  const currentOrchestrators = useRef(new Map<string, string>());
  const [managedRunStates, setManagedRunStates] = useState<Record<string, string>>({});
  const [managedRunFailures, setManagedRunFailures] = useState<Record<string, ManagedRunFailureInfo>>({});
  // Stream recovery waits until restored "running" sessions are checked against the backend.
  const [runningReconcilePending, setRunningReconcilePending] = useState(false);
  const runningReconcileGenerationRef = useRef(0);
  // Global default for new sessions; the displayed value is derived per session below.
  const [defaultApprovalMode, setDefaultApprovalMode] =
    useState<SessionApprovalMode>("auto_approve");
  const [repoFiles, setRepoFiles] = useState<string[]>([]);
  const composerDraftScopeKey = useMemo(() => {
    if (selectedQuickId) {
      return getComposerDraftKey({ kind: "quick", id: selectedQuickId });
    }
    if (centerMode === "focus_card" && selectedSubItemId) {
      return getComposerDraftKey({ kind: "sub", id: selectedSubItemId });
    }
    if (centerMode === "table" && activeEpicId) {
      return getComposerDraftKey({ kind: "epic", epicId: activeEpicId });
    }
    return getComposerDraftKey({
      kind: "new",
      epicId: draftSessionConfig.targetEpicId,
    });
  }, [
    selectedQuickId,
    centerMode,
    selectedSubItemId,
    activeEpicId,
    draftSessionConfig.targetEpicId,
  ]);
  const {
    promptInput,
    attachedContextItems,
    pastedImages,
    setPromptInput,
    setAttachedContextItems,
    setPastedImages,
    pushHistory: pushComposerHistory,
    navigateHistory: navigateComposerHistory,
    serializeDrafts: serializeComposerDrafts,
    hydrateDrafts: hydrateComposerDrafts,
  } = useComposerDrafts(composerDraftScopeKey);
  useEffect(() => {
    const onNativePaste = (event: Event) => {
      if (
        !(event.target instanceof Element) ||
        !event.target.closest(".codex-prompt-box")
      ) {
        return;
      }
      if (!(event instanceof CustomEvent)) return;
      const detail = isJsonRecord(event.detail) ? event.detail : null;
      const rawImages = Array.isArray(detail?.["images"]) ? detail["images"] : [];
      const error = typeof detail?.["error"] === "string" ? detail["error"] : undefined;
      const valid = rawImages.filter(
        (img): img is { name?: string; dataUrl: string } =>
          isJsonRecord(img) &&
          typeof img["dataUrl"] === "string" &&
          img["dataUrl"].startsWith("data:image/")
      );
      if (valid.length > 0) {
        const ts = Date.now();
        setPastedImages((prev) => {
          const remaining = Math.max(0, 4 - prev.length);
          const additions = valid.slice(0, remaining).map((img, i) => ({
            id: `img-${ts}-${i}-${Math.random().toString(36).slice(2, 7)}`,
            name: (typeof img.name === "string" && img.name) || "clipboard.png",
            dataUrl: img.dataUrl,
          }));
          return [...prev, ...additions];
        });
        setToastMessage(`✓ 画像 ${Math.min(valid.length, 4)} 件を添付しました`);
      } else if (error) {
        setToastMessage(error);
      }
    };
    window.addEventListener("chiasma-clipboard-images", onNativePaste);
    return () =>
      window.removeEventListener("chiasma-clipboard-images", onNativePaste);
  }, []);
  const [isLeftSidebarCollapsed, setIsLeftSidebarCollapsed] =
    useState<boolean>(false);
  const [commandPaletteOpen, setCommandPaletteOpen] = useState<boolean>(false);
  const [commandPaletteMode, setCommandPaletteMode] = useState<"all" | "files">("all");
  const [headerIdeMenuOpen, setHeaderIdeMenuOpen] = useState<boolean>(false);
  const [preferredExternalEditor, setPreferredExternalEditor] =
    useState<ExternalEditorApp>(() => {
      try {
        const saved = localStorage.getItem(EXTERNAL_EDITOR_STORAGE_KEY);
        const matched = EXTERNAL_EDITOR_OPTIONS.find((opt) => opt.id === saved);
        if (matched) {
          return matched.id;
        }
      } catch {
        // ignore storage errors
      }
      return "antigravity";
    });
  useDialogFocus(isSettingsOpen, ".settings-shell-card");
  useDialogFocus(commandPaletteOpen, ".command-palette-card");
  const [commandPaletteQuery, setCommandPaletteQuery] = useState<string>("");
  const [commandPaletteActiveIndex, setCommandPaletteActiveIndex] =
    useState<number>(0);
  const [navState, setNavState] = useState<{
    history: Array<{
      centerMode: CenterMode;
      activeEpicId: string;
      selectedQuickId: string | null;
      selectedSubItemId: string | null;
    }>;
    index: number;
  }>({
    history: [
      {
        centerMode: "all_epics",
        activeEpicId: "",
        selectedQuickId: null,
        selectedSubItemId: null,
      },
    ],
    index: 0,
  });
  const navHistory = navState.history;
  const navIndex = navState.index;
  const navSuppressPushRef = React.useRef<boolean>(false);

  const [customRepoPathInput, setCustomRepoPathInput] = useState<string>("");
  const [, setSyncingWorktrees] = useState<boolean>(false);
  const [diffModalState, setDiffModalState] = useState<DiffModalState | null>(null);

  // Inline Title Editing (for Epics, Sub-Items, and Quick Sessions)
  const [editingTitleTarget, setEditingTitleTarget] = useState<{
    kind: "project" | "epic" | "sub_item" | "quick";
    id: string;
    epicId?: string | undefined;
    surface?: "sidebar" | "main" | undefined;
  } | null>(null);
  const [editingTitleDraft, setEditingTitleDraft] = useState<string>("");

  // 1. Left Sidebar Filtering, Grouping & Sorting State
  const [leftSearchOpen, setLeftSearchOpen] = useState<boolean>(false);
  const [leftSearchQuery, setLeftSearchQuery] = useState<string>("");
  const [leftFilterMenuOpen, setLeftFilterMenuOpen] = useState<boolean>(false);
  const [leftFilterSubmenu, setLeftFilterSubmenu] = useState<
    "group" | "sort" | "show" | null
  >("group");
  const [leftGroupBy, setLeftGroupBy] = useState<"none" | "date" | "status">(
    "none"
  );
  const [leftSortBy, setLeftSortBy] = useState<"updated" | "created" | "name">(
    "created"
  );
  const [leftSortDir, setLeftSortDir] = useState<"desc" | "asc">("desc");
  const [leftShowFilter, setLeftShowFilter] = useState<
    "all" | "attention" | "running" | "active_only"
  >("all");

  // 2. All-Epics Overview Board Filtering & Sorting State
  const [overviewSearchQuery, setOverviewSearchQuery] = useState<string>("");
  const [overviewStatusFilter, setOverviewStatusFilter] = useState<
    "all" | "attention" | "running" | "in_review" | "todo" | "hide_done"
  >("all");
  const [overviewAgentFilter, setOverviewAgentFilter] = useState<
    "all" | AgentKind
  >("all");
  const [overviewAgentMenuOpen, setOverviewAgentMenuOpen] =
    useState<boolean>(false);
  const [overviewSortBy, setOverviewSortBy] = useState<
    "manual" | "attention_first" | "updated" | "created" | "name"
  >("manual");
  const [overviewFilterSubOnly, setOverviewFilterSubOnly] =
    useState<boolean>(false);
  const [overviewMenuOpen, setOverviewMenuOpen] = useState<boolean>(false);

  // 3. Single-Epic Detail Kanban Board Filtering & Sorting State
  const [kanbanSearchQuery, setKanbanSearchQuery] = useState<string>("");
  const [kanbanHealthFilter, setKanbanHealthFilter] = useState<
    "all" | "attention" | "running" | "ready"
  >("all");
  const [kanbanRepoFilter, setKanbanRepoFilter] = useState<string>("all");
  const [kanbanAgentFilter, setKanbanAgentFilter] = useState<"all" | AgentKind>(
    "all"
  );
  const [kanbanAgentMenuOpen, setKanbanAgentMenuOpen] =
    useState<boolean>(false);
  const [kanbanSortBy, setKanbanSortBy] = useState<
    "manual" | "attention_first" | "diff_size" | "name"
  >("manual");
  const [kanbanMenuOpen, setKanbanMenuOpen] = useState<boolean>(false);
  const [epicBoardPopoverOpen, setEpicBoardPopoverOpen] =
    useState<boolean>(false);

  const [digestCollapsedMap, setDigestCollapsedMap] = useState<
    Record<string, boolean>
  >({});
  const [epicSubCollapsedMap, setEpicSubCollapsedMap] = useState<
    Record<string, boolean>
  >({});

  // Overview Board Layout ("tiles" default | "grouped_list" secondary view) & Drag-and-Drop state
  const [overviewLayout, setOverviewLayout] = useState<
    "tiles" | "grouped_list"
  >("tiles");
  const [draggedPayload, setDraggedPayload] = useState<
    | { kind: "quick_session"; quickId: string }
    | { kind: "epic_sub_item"; fromEpicId: string; itemId: string }
    | { kind: "epic_tile"; epicId: string }
    | null
  >(null);
  const [dragOverTarget, setDragOverTarget] = useState<string | null>(null);

  // Right Collapsible Multi-Tab Workspace Dock (Codex Desktop Style + Browser Use + Computer Use)
  const [isRightSideOpen, setIsRightSideOpen] = useState<boolean>(true);
  const [isSessionMenuOpen, setIsSessionMenuOpen] = useState<boolean>(false);
  const [gitHubViewTarget, setGitHubViewTarget] = useState<{
    tab: "issues" | "prs";
    number: number;
    seq: number;
  } | null>(null);
  const [rightPanelExpanded, setRightPanelExpanded] = useState<boolean>(false);
  const [leftSidebarWidth, setLeftSidebarWidth] = useState<number>(() => {
    try {
      const v = Number(
        localStorage.getItem("chiasma-left-width") ||
          localStorage.getItem("agent-kanban-left-width")
      );
      if (v >= 180 && v <= 560) return v;
    } catch {
      // ignore storage errors
    }
    return 255;
  });
  const [rightPanelWidth, setRightPanelWidth] = useState<number | null>(() => {
    try {
      const v = Number(
        localStorage.getItem("chiasma-right-width") ||
          localStorage.getItem("agent-kanban-right-width")
      );
      if (v >= 260 && v <= 1050) return v;
    } catch {
      // ignore storage errors
    }
    return null;
  });
  const [resizingPane, setResizingPane] = useState<"left" | "right" | null>(
    null
  );
  const [viewportWidth, setViewportWidth] = useState<number>(() =>
    typeof window !== "undefined" ? window.innerWidth : 1280
  );
  useEffect(() => {
    const onResize = () => setViewportWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  const paneResizeBoundsRef = useRef({
    isLeftSidebarCollapsed,
    leftSidebarWidth,
    isRightSideOpen,
    rightPanelWidth,
    rightPanelExpanded,
  });
  paneResizeBoundsRef.current = {
    isLeftSidebarCollapsed,
    leftSidebarWidth,
    isRightSideOpen,
    rightPanelWidth,
    rightPanelExpanded,
  };

  useEffect(() => {
    if (!resizingPane) return;
    const prevUserSelect = document.body.style.userSelect;
    const prevCursor = document.body.style.cursor;
    document.body.style.userSelect = "none";
    document.body.style.cursor = "col-resize";

    const handlePointerMove = (e: PointerEvent) => {
      const bounds = paneResizeBoundsRef.current;
      const minCenterReadableWidth = 320;
      if (resizingPane === "left") {
        if (e.clientX < 100) {
          setIsLeftSidebarCollapsed(true);
          setResizingPane(null);
          return;
        }
        const effectiveRight =
          !bounds.isRightSideOpen || bounds.rightPanelExpanded
            ? 0
            : (bounds.rightPanelWidth ?? Math.min(480, Math.round(window.innerWidth * 0.4)));
        const maxLeft = Math.max(180, window.innerWidth - effectiveRight - minCenterReadableWidth);
        const clamped = Math.max(
          180,
          Math.min(560, Math.min(maxLeft, Math.round(e.clientX)))
        );
        setLeftSidebarWidth(clamped);
        try {
          localStorage.setItem("chiasma-left-width", String(clamped));
        } catch {
          // ignore storage quota errors
        }
      } else {
        const rawRight = window.innerWidth - e.clientX;
        if (rawRight < 130) {
          setIsRightSideOpen(false);
          setResizingPane(null);
          return;
        }
        const effectiveLeft = bounds.isLeftSidebarCollapsed ? 0 : bounds.leftSidebarWidth;
        const maxRight = Math.max(260, window.innerWidth - effectiveLeft - minCenterReadableWidth);
        const clamped = Math.max(
          260,
          Math.min(1050, Math.min(maxRight, Math.round(rawRight)))
        );
        setRightPanelWidth(clamped);
        try {
          localStorage.setItem("chiasma-right-width", String(clamped));
        } catch {
          // ignore storage quota errors
        }
      }
    };

    const handlePointerUp = () => {
      setResizingPane(null);
    };

    window.addEventListener("pointermove", handlePointerMove);
    window.addEventListener("pointerup", handlePointerUp);
    return () => {
      document.body.style.userSelect = prevUserSelect;
      document.body.style.cursor = prevCursor;
      window.removeEventListener("pointermove", handlePointerMove);
      window.removeEventListener("pointerup", handlePointerUp);
    };
  }, [resizingPane]);

  const [rightTabs, setRightTabs] = useState<RightDockTab[]>([
    { id: "rtab-changes", kind: "changes", title: "変更" },
  ]);
  const [activeRightTabId, setActiveRightTabId] = useState<string>("rtab-changes");
  const [subagentPaneHost, setSubagentPaneHost] = useState<HTMLDivElement | null>(null);
  const [rightNavInput, setRightNavInput] = useState<string>("");
  const [rightUrlFocused, setRightUrlFocused] = useState<boolean>(false);
  const [otherToolsMenuOpen, setOtherToolsMenuOpen] = useState<boolean>(false);
  const [rightMoreMenuOpen, setRightMoreMenuOpen] = useState<boolean>(false);
  const [rightToolsMenuOpen, setRightToolsMenuOpen] = useState<boolean>(false);

  // In-App Browser (Isolated Chrome CDP Engine) & Global Browser/Computer Use Agent Tool Settings State
  const [browserActiveUrl, setBrowserActiveUrl] = useState<string>(
    "https://docs.cloud.google.com/docs?hl=ja"
  );
  const browserViewportContainerRef = useRef<HTMLDivElement | null>(null);
  const browserLiveIframeRef = useRef<HTMLIFrameElement | null>(null);
  const [browserProfileInfo, setBrowserProfileInfo] = useState<{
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
  }>({
    isolatedProfilePath: ".chiasma/browser-profile",
    extensionsDir: ".chiasma/browser-profile/extensions",
    cdpEndpoint: "http://127.0.0.1:9333",
    chromePid: 0,
    hostIsolated: true,
    isolationFlags: [
      "WKWebsiteDataStore (専用識別子による完全プロファイル分離)",
      "1Password CLI (`op` Touch ID + TOTP 自動入力)",
      "1Password Universal Autofill (`⌘ \\` ネイティブ入力欄対応)",
      "ホスト Chrome / Safari Cookie 非共有",
    ],
    onePassword: {
      appInstalled: false,
      cliInstalled: false,
      cliPath: "",
      version: "",
      universalShortcut: "⌘ \\",
    },
    cookies: [],
    savedCredentials: [],
    extensions: [],
  });
  const [newCredOrigin, setNewCredOrigin] = useState<string>("");
  const [newCredUsername, setNewCredUsername] = useState<string>("");
  const [newCredPassword, setNewCredPassword] = useState<string>("");
  const [customExtPathInput, setCustomExtPathInput] = useState<string>("");
  const [browserRunning, setBrowserRunning] = useState<boolean>(false);
  const [browserZoom, setBrowserZoom] = useState<number>(100);
  const [browserShowFullUrl, setBrowserShowFullUrl] = useState<boolean>(false);
  const [browserOpenWebIn, setBrowserOpenWebIn] = useState<
    "in_app" | "external"
  >("in_app");
  const [browserOpenLocalIn, setBrowserOpenLocalIn] = useState<
    "in_app" | "external"
  >("in_app");
  const [browserSavePasswords, setBrowserSavePasswords] =
    useState<boolean>(true);
  const [browserAutoSignIn, setBrowserAutoSignIn] = useState<boolean>(false);
  const [browserFindOpen, setBrowserFindOpen] = useState<boolean>(false);
  const [browserFindQuery, setBrowserFindQuery] = useState<string>("");
  const [browserDeviceToolbar, setBrowserDeviceToolbar] =
    useState<boolean>(false);
  const [browserDesignMode, setBrowserDesignMode] = useState<boolean>(false);
  const [browserReloadTick, setBrowserReloadTick] = useState<number>(0);
  const [browserExtensionsSubview, setBrowserExtensionsSubview] =
    useState<boolean>(false);
  const [browserHistoryItems, setBrowserHistoryItems] = useState<BrowserHistoryEntry[]>([]);
  const [browserSitePermissions, setBrowserSitePermissions] = useState<
    Array<{
      id: string;
      site: string;
      permission: string;
      status: "許可" | "ブロック" | "確認";
      isDefault?: boolean | undefined;
    }>
  >([
    {
      id: "perm-default",
      site: "デフォルト (全サイト)",
      permission: "DOM読み取り・自動入力",
      status: "確認",
      isDefault: true,
    },
    {
      id: "perm-local",
      site: "http://127.0.0.1:43110",
      permission: "Chiasma Local Bridge",
      status: "許可",
    },
  ]);
  const [computerBackgroundMode, setComputerBackgroundMode] =
    useState<boolean>(true);
  const [computerAutoVerifyShot, setComputerAutoVerifyShot] =
    useState<boolean>(true);

  // Embedded Worktree Files State (⌘P)
  const [rightFileFilter, setRightFileFilter] = useState<string>("");
  const [selectedRightFile, setSelectedRightFile] = useState<string>("");
  const [selectedRightFileContent, setSelectedRightFileContent] =
    useState<string>("");
  const [rightFileLoading, setRightFileLoading] = useState<boolean>(false);
  const [rightFileDirty, setRightFileDirty] = useState<boolean>(false);
  const [rightFileTruncated, setRightFileTruncated] = useState<boolean>(false);
  const [rightFileEditMode, setRightFileEditMode] = useState<boolean>(false);
  const [rightFilesTreeOpen, setRightFilesTreeOpen] = useState<boolean>(true);
  const [rightFileSearchMode, setRightFileSearchMode] = useState<"files" | "grep">(
    "files"
  );
  const [rightGrepMatches, setRightGrepMatches] = useState<
    Array<{ file: string; line: number; text: string }>
  >([]);
  const [rightGrepLoading, setRightGrepLoading] = useState<boolean>(false);
  const [highlightedRightFileLine, setHighlightedRightFileLine] = useState<
    number | null
  >(null);
  const highlightedCodeRowRef = useRef<HTMLDivElement | null>(null);
  const [rightChangesSelectedFile, setRightChangesSelectedFile] =
    useState<string>("");
  const [rightChangesFilter, setRightChangesFilter] = useState<string>("");
  const [rightCommitMessage, setRightCommitMessage] = useState<string>("");
  const [prDetailsOpen, setPrDetailsOpen] = useState<boolean>(false);
  const [prDetailsState, setPrDetailsState] = useState<PrDetailsState | null>(null);
  const [openSettingsPopover, setOpenSettingsPopover] = useState<string | null>(
    null
  );
  const promptTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const [composerElement, setComposerElement] = useState<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!composerElement) return;
    const stage = composerElement.closest<HTMLElement>(".center-stage");
    const updateHeight = () => stage?.style.setProperty("--composer-height", `${composerElement.offsetHeight}px`);
    updateHeight();
    const observer = new ResizeObserver(updateHeight);
    observer.observe(composerElement);
    return () => {
      observer.disconnect();
      stage?.style.removeProperty("--composer-height");
    };
  }, [composerElement]);

  // Embedded Side Chat State (⌥⌘S) — starts with empty state matching Codex Desktop reference
  const [sideChatInput, setSideChatInput] = useState<string>("");
  const [sideChatModelId, setSideChatModelId] =
    useState<string>("claude-opus-5-5");
  const [sideChatEffort, setSideChatEffort] = useState<ReasoningEffort>("high");
  const [sideChatMenuOpen, setSideChatMenuOpen] = useState<
    "model" | "approval" | null
  >(null);
  const [sideChatLoading, setSideChatLoading] = useState<boolean>(false);
  const [sideChatMessages, setSideChatMessages] = useState<SideChatMessage[]>(
    []
  );

  // Embedded Live Changes Diff State (⌃⇧G)
  const [rightChangesDiff, setRightChangesDiff] = useState<RightChangesDiffState | null>(null);

  // Unified Execution Config (Standard & Orchestrator)
  // Global settings: the default for new sessions (and the composer when no session is shown).
  const [globalExecutionSettings, setGlobalExecutionSettings] = useState<ComposerExecutionSettings>(() => ({
    executionConfig: createDefaultExecutionConfig({
      standard: {
        agent: defaultWorkerAgent,
        modelId: "claude-opus-5-5",
        effort: "high",
      },
    }),
    executionConfigVersion: 0,
    goalMode: false,
  }));
  const globalExecutionSettingsRef = useRef(globalExecutionSettings);
  const sessionComposer = useSessionComposerSettings();
  const globalDefaults = useMemo<ComposerDefaults>(
    () => ({
      executionConfig: globalExecutionSettings.executionConfig,
      goalMode: globalExecutionSettings.goalMode,
      approvalMode: defaultApprovalMode,
    }),
    [globalExecutionSettings, defaultApprovalMode]
  );
  const globalDefaultsRef = useRef(globalDefaults);
  globalDefaultsRef.current = globalDefaults;
  // Session shown in the composer (same selection rules as composerSession below).
  const composerTarget = useMemo(() => {
    if (!stateLoaded) return null;
    const quick = selectedQuickId ? quickSessions.find((q) => q.id === selectedQuickId) : undefined;
    if (quick) return { id: quick.id, snapshot: findSessionModelSnapshot(quickSessions, epics, quick.id) };
    if (centerMode !== "focus_card") return null;
    const epic = epics.find((e) => e.id === activeEpicId) ?? epics[0];
    const item = epic?.items.find((i) => i.id === selectedSubItemId) ?? epic?.items[0];
    return item ? { id: item.id, snapshot: findSessionModelSnapshot(quickSessions, epics, item.id) } : null;
  }, [stateLoaded, selectedQuickId, quickSessions, epics, centerMode, activeEpicId, selectedSubItemId]);
  // Right dock / file pane / side chat state follows the session whose worktree the dock uses.
  const dockSessionId = useMemo(
    () => (stateLoaded ? findDockSessionId(quickSessions, epics, activeEpicId, selectedQuickId, selectedSubItemId) : null),
    [stateLoaded, quickSessions, epics, activeEpicId, selectedQuickId, selectedSubItemId]
  );
  const sessionUi = useSessionUiState({
    enabled: stateLoaded,
    slot: toSessionUiKey(dockSessionId),
    live: {
      dock: { isRightSideOpen, isSessionMenuOpen, tabs: rightTabs, activeTabId: activeRightTabId },
      panes: {
        selectedRightFile,
        selectedRightFileContent,
        rightFileDirty,
        rightFileTruncated,
        rightFileEditMode,
        rightFileLoading,
        rightFileFilter,
        rightFileSearchMode,
        rightChangesSelectedFile,
        rightChangesFilter,
        rightCommitMessage,
        sideChatMessages,
        sideChatInput,
        sideChatModelId,
        sideChatEffort,
        sideChatLoading,
      },
    },
    apply: (snapshot: SessionUiSnapshot) => {
      const { dock, panes } = snapshot;
      setIsRightSideOpen(dock.isRightSideOpen);
      setIsSessionMenuOpen(dock.isSessionMenuOpen);
      setRightTabs(dock.tabs);
      setActiveRightTabId(dock.activeTabId);
      const browserTab = dock.tabs.find((t) => t.id === dock.activeTabId && t.kind === "browser");
      if (browserTab?.url) {
        setBrowserActiveUrl(browserTab.url);
        setRightNavInput(browserTab.url);
      }
      setSelectedRightFile(panes.selectedRightFile);
      setSelectedRightFileContent(panes.selectedRightFileContent);
      setRightFileDirty(panes.rightFileDirty);
      setRightFileTruncated(panes.rightFileTruncated);
      setRightFileEditMode(panes.rightFileEditMode);
      setRightFileLoading(panes.rightFileLoading);
      setRightFileFilter(panes.rightFileFilter);
      setRightFileSearchMode(panes.rightFileSearchMode);
      setRightChangesSelectedFile(panes.rightChangesSelectedFile);
      setRightChangesFilter(panes.rightChangesFilter);
      setRightCommitMessage(panes.rightCommitMessage);
      setSideChatMessages(panes.sideChatMessages);
      setSideChatInput(panes.sideChatInput);
      setSideChatModelId(panes.sideChatModelId);
      setSideChatEffort(panes.sideChatEffort);
      setSideChatLoading(panes.sideChatLoading);
      setSideChatMenuOpen(null);
      setHighlightedRightFileLine(null);
      setRightGrepMatches([]);
      setRightGrepLoading(false);
      setRightChangesDiff(null);
      setPrDetailsOpen(false);
      setPrDetailsState(null);
    },
    setSideChatMessages,
    setSideChatLoading,
    setRightCommitMessage,
  });
  const resolvedComposer = useMemo<ComposerDefaults>(
    () =>
      composerTarget
        ? resolveSessionComposerSettings(
            sessionComposer.settings[toSessionSettingsKey(composerTarget.id)],
            composerTarget.snapshot,
            globalDefaults
          )
        : globalDefaults,
    [composerTarget, sessionComposer.settings, globalDefaults]
  );
  const executionSettings = useMemo<ComposerExecutionSettings>(
    () => ({
      executionConfig: resolvedComposer.executionConfig,
      goalMode: resolvedComposer.goalMode,
      executionConfigVersion: globalExecutionSettings.executionConfigVersion,
    }),
    [resolvedComposer, globalExecutionSettings.executionConfigVersion]
  );
  const approvalMode = resolvedComposer.approvalMode;
  // Mirrors the latest displayed values synchronously so back-to-back updates compose.
  const executionSettingsRef = useRef(executionSettings);
  executionSettingsRef.current = executionSettings;
  const composerTargetIdRef = useRef<string | null>(null);
  composerTargetIdRef.current = composerTarget?.id ?? null;
  const executionRepositoryRef = useRef("");
  const workspaceSaveVersionRef = useRef(0);
  const pendingLocalBackupFailedRef = useRef<"unversioned" | "versioned" | null>(null);
  const [modelCatalogSyncVersion, setModelCatalogSyncVersion] = useState(0);
  // Resolved at run time (not on load) so a model the catalog sync has not listed yet stays selected.
  const replyPolishModel = useMemo(
    () => resolveReplyPolishModel(replyPolishSettings, lightweightModelId, lightweightEffort),
    // modelCatalogSyncVersion: the catalog behind the lookup changes in place.
    [replyPolishSettings, lightweightModelId, lightweightEffort, modelCatalogSyncVersion]
  );
  const { goalMode } = executionSettings;
  const executionConfig = useMemo(
    () => normalizeExecutionConfig(executionSettings.executionConfig),
    [executionSettings.executionConfig, modelCatalogSyncVersion]
  );
  const applyGlobalExecutionSettings = (settings: ComposerExecutionSettings) => {
    globalExecutionSettingsRef.current = settings;
    setGlobalExecutionSettings(settings);
  };
  // Writes the new-session default only (settings screen, or composer with no session shown).
  const updateGlobalExecutionSettings = (
    config: ExecutionConfig,
    nextGoalMode = globalExecutionSettingsRef.current.goalMode
  ) => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    const current = globalExecutionSettingsRef.current;
    if (config === current.executionConfig && nextGoalMode === current.goalMode) return;
    applyGlobalExecutionSettings({
      executionConfig: config,
      executionConfigVersion: Math.max(Date.now(), current.executionConfigVersion + 1),
      goalMode: nextGoalMode,
    });
  };
  // Writes to the shown session's entry, or to the global default when none is shown.
  const updateExecutionSettings = (
    config: ExecutionConfig,
    nextGoalMode = executionSettingsRef.current.goalMode
  ) => {
    const targetId = composerTargetIdRef.current;
    if (!targetId) {
      updateGlobalExecutionSettings(config, nextGoalMode);
      return;
    }
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    const current = executionSettingsRef.current;
    if (config === current.executionConfig && nextGoalMode === current.goalMode) return;
    executionSettingsRef.current = { ...current, executionConfig: config, goalMode: nextGoalMode };
    sessionComposer.writeSession(targetId, {
      executionConfig: config,
      goalMode: nextGoalMode,
      approvalMode: sessionComposer.getEntry(targetId)?.approvalMode ?? approvalModeRef.current,
    });
  };
  const approvalModeRef = useRef<SessionApprovalMode>(approvalMode);
  approvalModeRef.current = approvalMode;
  const updateApprovalMode = (mode: SessionApprovalMode) => {
    const targetId = composerTargetIdRef.current;
    if (!targetId) {
      setDefaultApprovalMode(mode);
      return;
    }
    approvalModeRef.current = mode;
    sessionComposer.writeSession(targetId, {
      executionConfig: executionSettingsRef.current.executionConfig,
      goalMode: executionSettingsRef.current.goalMode,
      approvalMode: mode,
    });
  };
  // Stores the standard model for a specific session (not necessarily the shown one).
  const setSessionStandardModel = (sessionId: string, modelId: string, effort: ReasoningEffort) => {
    const entry = sessionComposer.getEntry(sessionId);
    const base = resolveSessionComposerSettings(
      entry,
      findSessionModelSnapshot(quickSessions, epics, sessionId),
      globalDefaultsRef.current
    );
    const next = withStandardSelection(base, normalizeModelSelection({ modelId, effort }, base.executionConfig.standard));
    sessionComposer.writeSession(sessionId, next);
    if (sessionId === composerTargetIdRef.current) {
      executionSettingsRef.current = {
        ...executionSettingsRef.current,
        executionConfig: next.executionConfig,
        goalMode: next.goalMode,
      };
    }
  };
  // New sessions start from the current new-session default.
  const seedSessionComposerSettings = (sessionId: string, settings?: ComposerDefaults) => {
    sessionComposer.writeSession(sessionId, settings ?? globalDefaultsRef.current);
  };
  const orchestratorMode = executionConfig.mode === "orchestrator";
  const subagent = executionConfig.subagent;
  const subagentModel = `${subagent.modelId}@${subagent.effort}`;
  const activeExecutionSelection = orchestratorMode
    ? executionConfig.orchestrator.planner
    : executionConfig.standard;
  const selectedAgent = activeExecutionSelection.agent;
  const selectedModelId = activeExecutionSelection.modelId;
  const selectedEffort = activeExecutionSelection.effort;

  const [toastMessage, setToastMessageRaw] = useState<string | null>(null);
  const [toastAction, setToastAction] = useState<{
    label: string;
    onClick: () => void;
  } | null>(null);

  const setToastMessage: React.Dispatch<React.SetStateAction<string | null>> = (
    value
  ) => {
    setToastMessageRaw(value);
    setToastAction(null);
  };

  const showToastWithAction = (
    msg: string,
    action: { label: string; onClick: () => void }
  ) => {
    setToastMessageRaw(msg);
    setToastAction(action);
  };

  useEffect(() => {
    if (!toastMessage || !/^(✓|画像 \d+ 件を添付しました|クリップボードにコピーしました)/.test(toastMessage)) return;
    const timer = window.setTimeout(() => setToastMessage(null), 5000);
    return () => window.clearTimeout(timer);
  }, [toastMessage]);

  // Unified Agent Tool & Skill Registry (Opt-in / Opt-out across Built-in Tools, MCP Servers, SKILL.md packages, and Custom Subagents)

  const DEFAULT_TOOL_REGISTRY: AgentCapabilityItem[] = [
    {
      id: "browser_use",
      name: "組み込みブラウザ & Browser Use",
      category: "builtin_tool",
      description:
        "右パネルのアプリ内ブラウザおよび外部WebページのDOM読み取り・ナビゲーション・操作を実行する標準ツール",
      enabled: true,
      defaultEnabled: true,
      source: "built-in · cua-driver CDP & In-App Browser",
      tools: [
        "get_browser_state",
        "browser_navigate",
        "browser_click",
        "browser_type",
        "skill_browser_use_navigate",
        "skill_browser_use_act",
      ],
      mcpServerKey: "cua-driver",
      settingsTab: "browser",
      removable: false,
    },
    {
      id: "computer_use",
      name: "コンピューターの使用 (Computer Use)",
      category: "builtin_tool",
      description:
        "macOS アクセシビリティ (AXUIElement) と背面イベント送信によりデスクトップアプリを操作・検証する標準ツール",
      enabled: true,
      defaultEnabled: true,
      source: "built-in · cua-driver AX/CGEvent",
      tools: [
        "list_apps",
        "get_window_state",
        "click",
        "type_text",
        "hotkey",
        "skill_computer_use_inspect",
        "skill_computer_use_act",
      ],
      mcpServerKey: "cua-driver",
      settingsTab: "computer_use",
      removable: false,
    },
    {
      id: "kanban_mcp",
      name: "Kanban ボード & サブタスク連携 MCP",
      category: "builtin_tool",
      description:
        "タスク仕様の取得、サブタスクのチェック完了、In Review へのカード移動、独立Worktreeサブエージェント起動を自律実行する標準ツール",
      enabled: true,
      defaultEnabled: true,
      source: "built-in · KanbanMcpServer",
      tools: [
        "kanban_get_task",
        "kanban_toggle_subtask",
        "kanban_move_card",
        "kanban_spawn_subagent",
      ],
      removable: false,
    },
    {
      id: "github_workflow",
      name: "GitHub Issues / PR 自動同期 (gh CLI)",
      category: "builtin_tool",
      description:
        "GitHub Issue ステータス同期、PR 作成・CI チェック取得、Self-Healing PR 修復を実行する標準ツール",
      enabled: true,
      defaultEnabled: true,
      source: "built-in · gh CLI & SelfHealingPrEngine",
      tools: ["gh_issue_sync", "gh_pr_create", "gh_pr_checks"],
      settingsTab: "worktree_pr",
      removable: false,
    },
    {
      id: "harness_verifier",
      name: "Harness² Worktree 検証 & Reflection",
      category: "builtin_tool",
      description:
        "Worktree 内の Guardrails / ビルド検証および Experience Reflection 学習ループを常時提供する標準ツール",
      enabled: true,
      defaultEnabled: true,
      source: "built-in · Harness2Engine",
      tools: ["harness_verify_worktree", "harness_record_lesson"],
      settingsTab: "harness",
      removable: false,
    },
    {
      id: "skill:ui-build-and-visual-verify",
      name: "ui-build-and-visual-verify",
      category: "agent_skill",
      description:
        "Bundle frontend assets with esbuild and run headless Playwright visual verification against the Rust bridge binary.",
      enabled: true,
      defaultEnabled: true,
      source: "workspace · .agents/skills/ui-build-and-visual-verify",
      tools: ["SKILL.md (ui-build-and-visual-verify)"],
      removable: false,
    },
    {
      id: "subagent:worktree-reviewer",
      name: "worktree-reviewer",
      category: "subagent",
      description:
        "Review isolated Git worktree diffs, check Guardrails compliance, and verify test coverage before PR handoff.",
      enabled: true,
      defaultEnabled: true,
      source: "workspace · .claude/agents/worktree-reviewer.md",
      tools: ["model:sonnet", "Read", "Grep", "Glob", "Bash"],
      removable: false,
    },
  ];

  const [toolRegistry, setToolRegistry] = useState<AgentCapabilityItem[]>(
    DEFAULT_TOOL_REGISTRY
  );
  const [toolRegistryManifestPreview, setToolRegistryManifestPreview] =
    useState<string>("");
  const [toolRegistryMcpPreview, setToolRegistryMcpPreview] =
    useState<string>("");
  const [showRegistryManifestPreview, setShowRegistryManifestPreview] =
    useState<boolean>(false);
  const [newCapabilityFormOpen, setNewCapabilityFormOpen] =
    useState<boolean>(false);
  const [newCapName, setNewCapName] = useState<string>("");
  const [newCapCategory, setNewCapCategory] = useState<
    "mcp_server" | "agent_skill" | "subagent" | "builtin_tool"
  >("mcp_server");
  const [newCapDesc, setNewCapDesc] = useState<string>("");
  const [newCapSource, setNewCapSource] = useState<string>("");
  const [newCapMcpCommand, setNewCapMcpCommand] = useState<string>("");
  const [newCapMcpArgs, setNewCapMcpArgs] = useState<string>("");
  const [newCapMcpEnv, setNewCapMcpEnv] = useState<string>("");
  const [newCapTools, setNewCapTools] = useState<string>("");
  const [toolRegistryScopeFilter, setToolRegistryScopeFilter] = useState<
    "all" | "global" | "workspace" | "subagent" | "builtin"
  >("all");

  const applyToolRegistryResponse = (
    rData: Record<string, unknown> | null,
    restoredEntries?: AgentCapabilityItem[]  
  ) => {
    if (!rData) return;
    if (Array.isArray(rData["entries"]) && rData["entries"].length > 0) {
      const entries = filterArray(rData["entries"], isAgentCapabilityItem);
      setToolRegistry((previous) => {
        if (!restoredEntries) return entries;
        if (previous !== restoredEntries) return previous;
        const restoredById = new Map(restoredEntries.map((entry) => [entry.id, entry]));
        const discoveredIds = new Set(entries.map((entry) => entry.id));
        return [
          ...entries.map((entry) => ({
            ...entry,
            enabled: restoredById.get(entry.id)?.enabled ?? entry.enabled,
          })),
          ...restoredEntries.filter((entry) => !discoveredIds.has(entry.id)),
        ];
      });
    }
    if (typeof rData["promptManifest"] === "string") {
      setToolRegistryManifestPreview(rData["promptManifest"]);
    }
    if (typeof rData["mcpJsonPreview"] === "string") {
      setToolRegistryMcpPreview(rData["mcpJsonPreview"]);
    }
  };

  // Live Rust Bridge detection & Workspace Metadata
  const [bridgeConnected, setBridgeConnected] = useState<boolean>(false);
  const [toolchains, setToolchains] = useState<ToolchainStatus[]>([]);
  const [providerStatuses, setProviderStatuses] = useState<
    ProviderAuthQuotaStatus[]
  >([]);
  const [providerRefreshing, setProviderRefreshing] = useState<boolean>(false);
  const [connectivityReport, setConnectivityReport] =
    useState<ConnectivityReport | null>(null);
  const [detectedPackageManager, setDetectedPackageManager] =
    useState<string>("npm");
  const [worktreeDepStrategy, setWorktreeDepStrategy] =
    useState<WorktreeDepStrategy>("auto");
  const [ignoredUnknownModels, setIgnoredUnknownModels] = useState<string[]>(
    []
  );
  const [hotReloadNotice, setHotReloadNotice] = useState<{
    kind: string;
    message: string;
    timestamp: number;
    pid?: number | undefined;
  } | null>(null);
  const [workspaceInfo, setWorkspaceInfo] = useState<WorkspaceInfo>({
    userName: "Developer",
    repoName: "workspace",
    currentBranch: "main",
    repoPath: "",
    repositories: [],
    worktrees: [],
  });

  useEffect(() => {
    setDraftSessionConfig((prev) => (prev.linkedIssue ? { ...prev, linkedIssue: null } : prev));
  }, [selectedSessionRepoPath, workspaceInfo.repoPath]);

  const refreshProviderStatuses = async (forceRefresh = false) => {
    setProviderRefreshing(true);
    try {
      const res = await apiFetch(
        `${BRIDGE_BASE_URL}${
          forceRefresh ? "/api/providers/refresh" : "/api/providers/status"
        }`,
        forceRefresh ? { method: "POST" } : undefined
      );
      const data = await readJsonRecord(res);
      if (data && Array.isArray(data["providers"])) {
        setProviderStatuses(filterArray(data["providers"], isProviderAuthQuotaStatus));
      }
      if (forceRefresh) {
        const tcRes = await apiFetch(`${BRIDGE_BASE_URL}/api/toolchains`)
          .then((r) => readJsonRecord(r))
          .catch(() => null);
        if (tcRes && Array.isArray(tcRes["toolchains"])) {
          setToolchains(filterArray(tcRes["toolchains"], isToolchainStatus));
        }
      }
    } catch {
      // ignore offline
    } finally {
      setProviderRefreshing(false);
    }
  };

  const openLoginTerminalTab = (command: string, title: string) => {
    const tabId = `rtab-login-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    queueTerminalInitialInput(tabId, command);
    setIsSettingsOpen(false);
    setIsRightSideOpen(true);
    setRightTabs((prev) => [...prev, { id: tabId, kind: "terminal", title }]);
    setActiveRightTabId(tabId);
  };

  const providerAuthActions = useProviderLoginFlow({
    providerStatuses,
    refreshProviderStatuses,
    openLoginTerminal: openLoginTerminalTab,
    openAgentSettings: () => {
      setSettingsTab("agents");
      setIsSettingsOpen(true);
    },
    notify: (message) => setToastMessage(message),
  });

  const refreshConnectivityReport = async () => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/harness/connectivity`);
      const data = await readJsonRecord(res);
      if (isConnectivityReport(data)) {
        setConnectivityReport(data);
      }
    } catch {
      // ignore offline
    }
  };

  const handleClearProviderCooldown = async (
    agent?: AgentKind  ,
    model?: string  
  ) => {
    try {
      const res = await apiFetch(
        `${BRIDGE_BASE_URL}/api/providers/clear-cooldown`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ agent, model }),
        }
      );
      const data = await readJsonRecord(res);
      if (data && Array.isArray(data["providers"])) {
        setProviderStatuses(filterArray(data["providers"], isProviderAuthQuotaStatus));
      } else {
        await refreshProviderStatuses(false);
      }
      setToastMessage("✓ クールダウン状態をリセットしました");
    } catch {
      setToastMessage("クールダウンのリセットに失敗しました");
    }
  };

  useEffect(() => {
    if (isSettingsOpen && settingsTab === "harness") {
      void refreshConnectivityReport();
    }
  }, [isSettingsOpen, settingsTab]);

  const handleSwitchModelAndRetry = async (
    sessionId: string,
    nextAgent: AgentKind,
    nextModelId: string,
    epicId?: string  
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    const spec = getModelSpecById(nextModelId, nextAgent);
    const effort = normalizeEffortForSpec(
      spec,
      resolveSessionComposerSettings(
        sessionComposer.getEntry(sessionId),
        findSessionModelSnapshot(quickSessions, epics, sessionId),
        globalDefaultsRef.current
      ).executionConfig.standard.effort
    );

    setSessionStandardModel(sessionId, spec.id, effort);

    const goalStatus = managedRunStates[`goal:${sessionId}`];
    if (goalStatus && goalStatus !== "completed" && goalStatus !== "cancelled") {
      try {
        await goalRequest("/api/goals/action", {
          session_id: sessionId,
          action: "switch_model",
          agent: nextAgent,
          model_spec: `${spec.id}@${effort}`,
        });
        setGoalRefresh((v) => v + 1);
        setToastMessage(`✓ 継続ゴールのモデルを ${spec.label} に切り替えて再開しました`);
        return;
      } catch {
        // fall through to direct session retry if goal switch_model wasn't applicable
      }
    }

    const orchStatus = managedRunStates[`orchestrator:${sessionId}`];
    if (orchStatus && orchStatus !== "completed" && orchStatus !== "cancelled") {
      try {
        await goalRequest("/api/orchestrator/action", {
          session_id: sessionId,
          action: "switch_model",
          agent: nextAgent,
          model: `${spec.id}@${effort}`,
        });
        setOrchestratorRefresh((v) => v + 1);
        setToastMessage(`✓ オーケストレーターのモデルを ${spec.label} に切り替えて再開しました`);
        return;
      } catch {
        // fall through
      }
    }

    const targetEpic = epicId ? epics.find((e) => e.id === epicId) : undefined;
    const subItem = targetEpic?.items.find((it) => it.id === sessionId);
    const quick = !epicId ? quickSessions.find((q) => q.id === sessionId) : undefined;
    const targetSession = subItem ?? quick;
    if (!targetSession) return;

    const lastPrompt = [...(targetSession.sessionLogs ?? [])]
      .reverse()
      .find((l) => l.role === "user");
    if (!lastPrompt) return;

    if (epicId && subItem) {
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id === epicId
            ? {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === sessionId
                    ? { ...it, assignedAgent: nextAgent, modelId: spec.id, effort }
                    : it
                ),
              }
            : ep
        )
      );
    } else if (quick) {
      setQuickSessions((prev) =>
        prev.map((q) =>
          q.id === sessionId
            ? { ...q, agent: nextAgent, modelId: spec.id, effort }
            : q
        )
      );
    }

    await runAgentSessionOnBackend(
      sessionId,
      targetSession.title,
      nextAgent,
      lastPrompt.content,
      epicId,
      { modelId: spec.id, effort },
      {
        worktreeMode: targetSession.worktreeMode,
        turnId: lastPrompt.id,
        includeHandoff: true,
      }
    );
    setToastMessage(`✓ ${spec.label} に切り替えて再送しました`);
  };

  const handleBatchSwitchEpicRateLimitedSessions = (
    epicId: string,
    limitedItems: EpicSubItem[],
    nextAgent: AgentKind,
    nextModelId: string
  ): Promise<void> => {
    if (limitedItems.length === 0) return Promise.resolve();
    const spec = getModelSpecById(nextModelId, nextAgent);
    const effort = normalizeEffortForSpec(spec, executionConfig.standard.effort);
    for (const item of limitedItems) setSessionStandardModel(item.id, spec.id, effort);

    setEpics((prev) =>
      prev.map((ep) =>
        ep.id === epicId
          ? {
              ...ep,
              items: ep.items.map((it) =>
                limitedItems.some((l) => l.id === it.id)
                  ? { ...it, assignedAgent: nextAgent, modelId: spec.id, effort }
                  : it
              ),
            }
          : ep
      )
    );

    for (const item of limitedItems) {
      const lastPrompt = [...(item.sessionLogs ?? [])]
        .reverse()
        .find((l) => l.role === "user");
      if (!lastPrompt) continue;
      void runAgentSessionOnBackend(
        item.id,
        item.title,
        nextAgent,
        lastPrompt.content,
        epicId,
        { modelId: spec.id, effort },
        {
          worktreeMode: item.worktreeMode,
          turnId: lastPrompt.id,
          includeHandoff: true,
        }
      );
    }
    setToastMessage(
      `✓ 制限中の ${limitedItems.length} 件のセッションを ${spec.label} へ一括切替しました`
    );
    return Promise.resolve();
  };

  const resolvePendingLocalWorkspaceState = (
    repoPath: string,
    diskState: Record<string, unknown>,
    hasSavedState: boolean
  ): Record<string, unknown> | null => {
    pendingLocalBackupFailedRef.current = null;
    try {
      const pendingKey = pendingSaveKey(repoPath);
      const pendingVersion = Number(localStorage.getItem(pendingKey));
      if (!Number.isSafeInteger(pendingVersion) || pendingVersion <= 0) return null;
      const diskVersion = diskState["workspaceSaveVersion"];
      if (diskVersion === pendingVersion) return null;
      const raw = localStorage.getItem(`${LOCAL_STORAGE_STATE_KEY}:${repoPath}`);
      if (!raw) return null;
      const parsed = parseJsonUnknown(raw);
      if (!isWorkspaceStatePayload(parsed, repoPath) ||
          parsed["workspaceSaveVersion"] !== pendingVersion) return null;
      const canRestorePending = typeof diskVersion === "number"
        ? diskVersion < pendingVersion
        : !hasSavedState;
      if (canRestorePending) {
        return parsed;
      }
      // Keep the unapplied snapshot before autosave replaces the active local copy.
      try {
        localStorage.setItem(`${pendingKey}:backup:${pendingVersion}`, raw);
      } catch {
        pendingLocalBackupFailedRef.current = typeof diskVersion === "number" ? "versioned" : "unversioned";
      }
    } catch {
      // A bad local snapshot cannot replace the confirmed disk state.
    }
    return null;
  };

  const retryWorkspaceRestore = () => {
    setWorkspaceRestoreStatus("loading");
    setRestoreAttempt((attempt) => attempt + 1);
  };

  const resetRepoScopedState = () => {
    repoEpochRef.current += 1;
    activeStreamAbortsRef.current.forEach((abortStream) => {
      try {
        abortStream();
      } catch {
        // ignore abort cleanup failure
      }
    });
    activeStreamAbortsRef.current.clear();
    streamGenerationsRef.current.clear();
    activePollingSessionsRef.current.clear();
    directTurnsInFlight.current.clear();
    setTurnDispatchBySession({});
    stopRequestedSessionsRef.current.clear();
    goalSessionIdsRef.current.clear();
    currentOrchestrators.current.clear();
    goalDraftRef.current = undefined;
    setStoppingSessionId(undefined);
    setManagedRunStates({});

    workspaceDirtyRef.current = false;
    window.clearTimeout(workspaceDebounceTimerRef.current);
    workspaceDebounceTimerRef.current = undefined;
    window.clearTimeout(workspaceMaxWaitTimerRef.current);
    workspaceMaxWaitTimerRef.current = undefined;

    setRepoFiles([]);
    setNativeRuleFiles([]);
    setToolRegistry(DEFAULT_TOOL_REGISTRY);
    setToolRegistryManifestPreview("");
    setToolRegistryMcpPreview("");
    setHarnessComponents(DEFAULT_HARNESS_COMPONENTS);
    setHarnessLessons([]);
    setLatestPpcResult(null);
    setLatestDeltaNotice(null);
    setActiveEpicId("");
    setSelectedQuickId(null);
    setSelectedSubItemId(null);
    setCenterMode("all_epics");
    setDraftSessionConfig((prev) => ({
      targetEpicId: null,
      targetStage: "in_progress",
      worktreeMode: prev.worktreeMode,
    }));
    setCommandPaletteOpen(false);
    setEditingTitleTarget(null);
    setPromptInput("");
    setPastedImages([]);
    setAttachedContextItems([]);

    navSuppressPushRef.current = true;
    setNavState({
      history: [
        {
          centerMode: "all_epics",
          activeEpicId: "",
          selectedQuickId: null,
          selectedSubItemId: null,
        },
      ],
      index: 0,
    });

    sessionUi.reset();
    setRightTabs([{ id: "rtab-changes", kind: "changes", title: "変更" }]);
    setActiveRightTabId("rtab-changes");
    setRightChangesDiff(null);
    setRightChangesSelectedFile("");
    setRightChangesFilter("");
    setRightCommitMessage("");
    setSelectedRightFile("");
    setSelectedRightFileContent("");
    setRightFileFilter("");
    setRightFileDirty(false);
    setRightFileTruncated(false);
    setRightFileEditMode(false);
    setRightGrepMatches([]);
    setHighlightedRightFileLine(null);
    setPrDetailsOpen(false);
    setPrDetailsState(null);
    setDiffModalState(null);
    setSideChatMessages([]);
    setSideChatInput("");
    setSideChatLoading(false);
    setSideChatModelId(DEFAULT_SIDE_CHAT_MODEL_ID);
    setSideChatEffort(DEFAULT_SIDE_CHAT_EFFORT);
    setRightFileSearchMode("files");
    setRightFileLoading(false);
    setConfirmDialogState(null);
  };

  useEffect(() => {
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 20_000);
    let cancelled = false;
    // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
    const restore = async () => {
      let failureStatus: "error" | "legacy_error" = "error";
      try {
        for (let attempt = 0; attempt < 40 && !controller.signal.aborted; attempt++) {
          const [response, globalRes] = await Promise.all([
            apiFetch("/api/workspace/restore", {
              cache: "no-store",
              signal: controller.signal,
            }).catch(() => null),
            apiFetch("/api/settings/global", {
              cache: "no-store",
              signal: controller.signal,
            }).catch(() => null),
          ]);

          // The bridge may still be starting. Structured restore errors need user action.
          if (
            !response ||
            [502, 503, 504].includes(response.status) ||
            !globalRes ||
            [502, 503, 504].includes(globalRes.status)
          ) {
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (attempt < 39 && !isSignalAborted(controller.signal)) {
              await new Promise<void>((resolve) => window.setTimeout(resolve, 400));
            }
            continue;
          }

          let restorePayload: JsonRecord | null = null;
          if (response.status === 404) {
            const [infoRes, stateRes] = await Promise.all([
              apiFetch("/api/workspace/info", { cache: "no-store", signal: controller.signal }).catch(() => null),
              apiFetch("/api/workspace/state", { cache: "no-store", signal: controller.signal }).catch(() => null),
            ]);
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (
              !infoRes || !stateRes ||
              [502, 503, 504].includes(infoRes.status) ||
              [502, 503, 504].includes(stateRes.status)
            ) {
              // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
              if (attempt < 39 && !isSignalAborted(controller.signal)) {
                await new Promise<void>((resolve) => window.setTimeout(resolve, 400));
              }
              continue;
            }
            failureStatus = "legacy_error";
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (!infoRes.ok || !stateRes.ok) break;
            const [infoData, stateData] = await Promise.all([
              readJsonRecord(infoRes),
              readJsonRecord(stateRes),
            ]);
            restorePayload = { info: infoData, state: stateData };
          } else {
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (!response.ok) break;
            restorePayload = await readJsonRecord(response);
          }

          let globalData: Record<string, unknown> | null = {};
          if (globalRes.status !== 404) {
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (!globalRes.ok) break;
            globalData = await readJsonRecord(globalRes);
          }
          if (!globalData || "error" in globalData) {
            break;
          }

          const info = isJsonRecord(restorePayload?.["info"]) ? restorePayload["info"] : null;
          const diskState = restorePayload?.["state"];
          if (isSignalAborted(controller.signal)) break;
          const repoPath = info?.["repoPath"];
          if (
            typeof repoPath !== "string" || !repoPath.trim() ||
            typeof info?.["repoName"] !== "string" ||
            (expectedRestoreRepoRef.current && expectedRestoreRepoRef.current !== repoPath) ||
            !isWorkspaceStatePayload(diskState, repoPath) ||
            // The legacy endpoint can return empty defaults after a read failure.
            // Only a snapshot that names the same repository is safe to save back.
            (response.status === 404 && diskState["workspaceRepository"] !== repoPath)
          ) break;

          if (typeof info["packageManager"] === "string" && info["packageManager"]) {
            setDetectedPackageManager(info["packageManager"]);
          }
          if (Array.isArray(info["ignoredUnknownModels"])) {
            setIgnoredUnknownModels(info["ignoredUnknownModels"].filter((m): m is string => typeof m === "string"));
          }
          if (Array.isArray(info["modelCatalog"]) && info["modelCatalog"].length > 0) {
            syncEnvironmentModelCatalog(info["modelCatalog"]);
            setModelCatalogSyncVersion((version) => version + 1);
            setDefaultWorkerModelId((prev) => getModelSpecById(prev, "claude_code").id);
            setSideChatModelId((prev) => getModelSpecById(prev, getModelSpecById(prev).agent).id);
            setDefaultConductorModelId((prev) => getModelSpecById(prev, "claude_code").id);
            setDefaultReviewerModelId((prev) => getModelSpecById(prev, "codex").id);
            setLightweightModelId((prev) =>
              getModelSpecById(
                prev === "claude-opus-4-6" ? "claude-haiku-5-5" : prev,
                "claude_code"
              ).id
            );
          }
          if (workspaceInfo.repoPath && workspaceInfo.repoPath !== repoPath) {
            resetRepoScopedState();
          }
          setWorkspaceInfo({
            userName: asString(info["userName"], "Developer"),
            repoName: asString(info["repoName"], "workspace"),
            currentBranch: asString(info["currentBranch"], "main"),
            repoPath,
            repositories: [],
            worktrees: [],
          });

          const pendingLocal = resolvePendingLocalWorkspaceState(
            repoPath, diskState, restorePayload?.["hasSavedState"] !== false
          );
          const restored = pendingLocal ?? diskState;
          restoredHarnessLessonsRef.current = Array.isArray(restored["harnessLessons"]);
          applyWorkspaceStatePayload(restored);

          const serverHasGlobal = hasPersistedGlobalSettings(globalData);
          if (serverHasGlobal) {
            const resolvedGlobal = mergeGlobalSettings(globalData, null);
            skipNextGlobalNetworkSaveRef.current = true;
            applyGlobalSettingsPayload(resolvedGlobal, repoPath);
          } else {
            let localGlobalData: Record<string, unknown> | null = null;
            const rawGlobalLocal = localStorage.getItem(
              LOCAL_STORAGE_GLOBAL_SETTINGS_KEY
            );
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (rawGlobalLocal) {
              localGlobalData = parseJsonRecord(rawGlobalLocal);
            }
            const pendingExecution = readPendingExecution(repoPath);
            const restoredUi = isJsonRecord(restored["uiSessionState"])
              ? restored["uiSessionState"]
              : null;
            const restoredExecVer =
              typeof restoredUi?.["executionConfigVersion"] === "number"
                ? restoredUi["executionConfigVersion"]
                : 0;
            const workspaceForMigration =
              pendingExecution && pendingExecution.executionConfigVersion > restoredExecVer
                ? {
                    ...restored,
                    uiSessionState: {
                      ...(restoredUi ?? {}),
                      ...pendingExecution,
                    },
                  }
                : restored;
            const migratedGlobal = mergeGlobalSettings(
              hasPersistedGlobalSettings(localGlobalData)
                ? localGlobalData
                : null,
              workspaceForMigration
            );
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (hasPersistedGlobalSettings(migratedGlobal)) {
              applyGlobalSettingsPayload(migratedGlobal, repoPath);
            } else {
              executionRepositoryRef.current = repoPath;
            }
            lastSavedGlobalJsonRef.current = "";
            skipNextGlobalNetworkSaveRef.current = false;
          }

          const composer = window.__chiasmaReloadComposer;
          delete window.__chiasmaReloadComposer;
          if (composer?.repoPath === repoPath) {
            setActiveEpicId(composer.activeEpicId);
            setSelectedQuickId(composer.selectedQuickId);
            setSelectedSubItemId(composer.selectedSubItemId);
            setCenterMode(composer.centerMode);
            setPromptInput(composer.promptInput);
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (composer.pastedImages) setPastedImages(composer.pastedImages);
            // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
            if (composer.attachedContextItems) setAttachedContextItems(composer.attachedContextItems);
          }
          setBridgeConnected(true);
          if (expectedRestoreRepoRef.current === repoPath) {
            expectedRestoreRepoRef.current = undefined;
            setToastMessage(`「${asString(info["projectName"]) || asString(info["repoName"])}」のセッションを読み込みました`);
          }
          if (pendingPostSwitchModeRef.current) {
            const pendingMode = pendingPostSwitchModeRef.current;
            pendingPostSwitchModeRef.current = null;
            setSelectedQuickId(null);
            setSelectedSubItemId(null);
            setCenterMode(pendingMode);
          }
          suppressNextDirtyMarkRef.current = true;
          setWorkspaceRestoreStatus("ready");
          return;
        }
      } catch {
        // An invalid response leaves the workspace locked until a successful retry.
      } finally {
        window.clearTimeout(timeout);
      }
      if (!cancelled) setWorkspaceRestoreStatus(failureStatus);
    };

    void restore();
    return () => {
      cancelled = true;
      controller.abort();
      window.clearTimeout(timeout);
    };
  }, [restoreAttempt]);

  // Fetch global toolchains & provider statuses once after initial restore
  useEffect(() => {
    if (!stateLoaded) return;
    let cancelled = false;
    void apiFetch("/api/toolchains")
      .then((r) => (r.ok ? readJsonRecord(r) : null))
      .then((data) => {
        if (!cancelled && data && Array.isArray(data["toolchains"])) {
          setToolchains(filterArray(data["toolchains"], isToolchainStatus));
        }
      })
      .catch(() => {});
    void refreshProviderStatuses(false);
    void fetchProjectsPayload();
    return () => {
      cancelled = true;
    };
  }, [stateLoaded]);

  // Discover worktrees, repositories and tools after switching repository (debounced so rapid clicks stay instant).
  useEffect(() => {
    if (!stateLoaded) return;
    const repoPath = workspaceInfo.repoPath;
    if (!repoPath) return;
    const activeProj = projectsPayload.projects.find(
      (p) => p.id === projectsPayload.activeProjectId
    );
    const hasLinkedRepo = activeProj ? Boolean(activeProj.primaryRepoPath) : true;
    const controller = new AbortController();
    const load = async (path: string, apply: (data: JsonRecord) => void) => {
      try {
        const response = await apiFetch(path, { signal: controller.signal });
        if (!response.ok) return;
        const data = await readJsonRecord(response);
        if (!controller.signal.aborted && !isSwitchingRepoRef.current && data) apply(data);
      } catch {
        // The restored workspace is usable when a metadata request fails.
      }
    };

    const timer = window.setTimeout(() => {
      if (hasLinkedRepo) {
        void load("/api/workspace/info", (info) => {
          if (info["repoPath"] !== repoPath) return;
          setWorkspaceInfo((previous) => ({
            ...previous,
            repositories: filterArray(
              info["repositories"],
              (r): r is NonNullable<WorkspaceInfo["repositories"]>[number] =>
                isJsonRecord(r) && typeof r["path"] === "string"
            ),
            worktrees: filterArray(
              info["worktrees"],
              (w): w is WorkspaceInfo["worktrees"][number] =>
                isJsonRecord(w) && typeof w["path"] === "string"
            ),
          }));
        });
        void load(
          currentWorktreePath
            ? `/api/workspace/files?worktree_path=${encodeURIComponent(currentWorktreePath)}`
            : "/api/workspace/files",
          (data) => {
            if (Array.isArray(data["files"])) {
              setRepoFiles(data["files"].filter((f): f is string => typeof f === "string"));
            }
          }
        );
      }
      void load("/api/harness/state", (data) => {
        const components = filterArray(data["components"], (c): c is HarnessComponentItem => isJsonRecord(c) && typeof c["id"] === "string");
        const lessons = filterArray(data["lessons"], (l): l is HarnessLessonItem => isJsonRecord(l) && typeof l["id"] === "string");
        if (components.length && harnessComponents === DEFAULT_HARNESS_COMPONENTS) {
          setHarnessComponents((previous) =>
            previous === harnessComponents ? components : previous
          );
        }
        if (lessons.length && !restoredHarnessLessonsRef.current) {
          setHarnessLessons((previous) =>
            previous === harnessLessons ? lessons : previous
          );
        }
        if (Array.isArray(data["nativeRuleFiles"])) {
          setNativeRuleFiles(data["nativeRuleFiles"].filter((file): file is string => typeof file === "string"));
        }
      });
      void load("/api/tools/registry", (data) => {
        applyToolRegistryResponse(data, toolRegistry);
      });
    }, 120);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [stateLoaded, workspaceInfo.repoPath]);

  const applyGlobalSettingsPayload = (
    data: GlobalSettingsPayload | null,
    repoPath: string
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    if (!data) return;
    if (Array.isArray(data.customModelIds)) {
      const normalizedCustomIds = data.customModelIds.filter(
        (id): id is string => typeof id === "string" && id.trim().length > 0
      );
      setCustomModelIds(normalizedCustomIds);
      setCustomModelIdsForCatalog(normalizedCustomIds);
      setModelCatalogSyncVersion((version) => version + 1);
    }
    const roleEfforts = extractRoleEfforts(data);
    const composer = isJsonRecord(data.composerState) ? data.composerState : null;

    const rawExecVer = composer?.["executionConfigVersion"];
    const executionConfigVersion =
      typeof rawExecVer === "number" &&
      Number.isSafeInteger(rawExecVer) &&
      composer?.["executionConfig"] &&
      typeof composer["executionConfig"] === "object"
        ? rawExecVer
        : 0;
    if (
      executionRepositoryRef.current !== repoPath ||
      globalExecutionSettingsRef.current.executionConfigVersion <= executionConfigVersion
    ) {
      const dataRecord: Record<string, unknown> = { ...data };
      const resolvedExecutionConfig = resolveExecutionConfigFromWorkspaceState(
        dataRecord,
        composer
      );
      executionRepositoryRef.current = repoPath;
      applyGlobalExecutionSettings({
        executionConfig: resolvedExecutionConfig,
        executionConfigVersion,
        goalMode:
          composer?.["goalMode"] === true &&
          resolvedExecutionConfig.mode === "standard",
      });
    }

    if (
      data.defaultWorkerAgent === "claude_code" ||
      data.defaultWorkerAgent === "codex" ||
      data.defaultWorkerAgent === "antigravity"
    ) {
      setDefaultWorkerAgent(data.defaultWorkerAgent);
    }
    if (typeof data.defaultWorkerModelId === "string" && data.defaultWorkerModelId) {
      const workerAgent: AgentKind =
        data.defaultWorkerAgent === "codex" ||
        data.defaultWorkerAgent === "antigravity"
          ? data.defaultWorkerAgent
          : "claude_code";
      const normalizedWorkerModel = getModelSpecById(
        data.defaultWorkerModelId,
        workerAgent
      ).id;
      setDefaultWorkerModelId(normalizedWorkerModel);
    }
    if (roleEfforts.worker !== undefined) {
      setDefaultWorkerEffort(roleEfforts.worker);
    }
    if (
      data.defaultConductorAgent === "claude_code" ||
      data.defaultConductorAgent === "codex" ||
      data.defaultConductorAgent === "antigravity"
    ) {
      setDefaultConductorAgent(data.defaultConductorAgent);
    }
    if (
      typeof data.defaultConductorModelId === "string" &&
      data.defaultConductorModelId
    ) {
      const conductorAgent: AgentKind =
        data.defaultConductorAgent === "codex" ||
        data.defaultConductorAgent === "antigravity"
          ? data.defaultConductorAgent
          : "claude_code";
      setDefaultConductorModelId(
        getModelSpecById(data.defaultConductorModelId, conductorAgent).id
      );
    }
    if (roleEfforts.conductor !== undefined) {
      setDefaultConductorEffort(roleEfforts.conductor);
    }
    if (data.chiaModelMode === "custom" || data.chiaModelMode === "follow_conductor") {
      setChiaModelMode(data.chiaModelMode);
    }
    if (
      data.chiaAgent === "claude_code" ||
      data.chiaAgent === "codex" ||
      data.chiaAgent === "antigravity"
    ) {
      setChiaAgent(data.chiaAgent);
    }
    if (typeof data.chiaModelId === "string" && data.chiaModelId) {
      const cAgent: AgentKind =
        data.chiaAgent === "codex" || data.chiaAgent === "antigravity"
          ? data.chiaAgent
          : "claude_code";
      setChiaModelId(getModelSpecById(data.chiaModelId, cAgent).id);
    }
    if (data.chiaEffort) {
      setChiaEffort(data.chiaEffort);
    }
    if (
      data.defaultReviewerAgent === "claude_code" ||
      data.defaultReviewerAgent === "codex" ||
      data.defaultReviewerAgent === "antigravity"
    ) {
      setDefaultReviewerAgent(data.defaultReviewerAgent);
    }
    if (
      typeof data.defaultReviewerModelId === "string" &&
      data.defaultReviewerModelId
    ) {
      const reviewerAgent: AgentKind =
        data.defaultReviewerAgent === "claude_code" ||
        data.defaultReviewerAgent === "antigravity"
          ? data.defaultReviewerAgent
          : "codex";
      setDefaultReviewerModelId(
        getModelSpecById(data.defaultReviewerModelId, reviewerAgent).id
      );
    }
    if (roleEfforts.reviewer !== undefined) {
      setDefaultReviewerEffort(roleEfforts.reviewer);
    }
    if (typeof data.lightweightModelId === "string" && data.lightweightModelId) {
      const normalizedLightId =
        data.lightweightModelId === "claude-opus-4-6"
          ? "claude-haiku-5-5"
          : data.lightweightModelId;
      setLightweightModelId(
        getModelSpecById(normalizedLightId, "claude_code").id
      );
    }
    if (roleEfforts.lightweight !== undefined) {
      setLightweightEffort(roleEfforts.lightweight);
    }
    if (typeof data.autoLightweightSummarize === "boolean") {
      setAutoLightweightSummarize(data.autoLightweightSummarize);
    }
    if (data.replyPolish) {
      setReplyPolishSettings(data.replyPolish);
    }
    if (typeof data.autoResumeEnabled === "boolean") {
      setAutoResumeEnabled(data.autoResumeEnabled);
    }
    if (typeof data.autoResumePaused === "boolean") {
      setAutoResumePaused(data.autoResumePaused);
    }
    if (typeof data.displayName === "string") {
      setDisplayName(data.displayName.slice(0, 64));
    }
    if (typeof data.notifyNeedsDecisionOnly === "boolean") {
      setNotifyNeedsDecisionOnly(data.notifyNeedsDecisionOnly);
    }
    if (typeof data.autoSelfHealEnabled === "boolean") {
      setAutoSelfHealEnabled(data.autoSelfHealEnabled);
    }
    if (typeof data.autoPushAfterHeal === "boolean") {
      setAutoPushAfterHeal(data.autoPushAfterHeal);
    }
    if (typeof data.autoCleanMergedWorktree === "boolean") {
      setAutoCleanMergedWorktree(data.autoCleanMergedWorktree);
    }
    if (typeof data.autoSmartArchiveEnabled === "boolean") {
      setAutoSmartArchiveEnabled(data.autoSmartArchiveEnabled);
    }
    if (typeof data.autoReflectionEnabled === "boolean") {
      setAutoReflectionEnabled(data.autoReflectionEnabled);
    }
    if (typeof data.shadowReviewEnabled === "boolean") {
      setShadowReviewEnabled(data.shadowReviewEnabled);
    }
    if (typeof data.deltaReflectionEnabled === "boolean") {
      setDeltaReflectionEnabled(data.deltaReflectionEnabled);
    }
    if (
      data.worktreeDepStrategy === "auto" ||
      data.worktreeDepStrategy === "skip" ||
      data.worktreeDepStrategy === "force"
    ) {
      setWorktreeDepStrategy(data.worktreeDepStrategy);
    }
    if (data.browserOpenWebIn === "in_app" || data.browserOpenWebIn === "external") {
      setBrowserOpenWebIn(data.browserOpenWebIn);
    }
    if (
      data.browserOpenLocalIn === "in_app" ||
      data.browserOpenLocalIn === "external"
    ) {
      setBrowserOpenLocalIn(data.browserOpenLocalIn);
    }
    if (typeof data.browserShowFullUrl === "boolean") {
      setBrowserShowFullUrl(data.browserShowFullUrl);
    }
    if (typeof data.browserSavePasswords === "boolean") {
      setBrowserSavePasswords(data.browserSavePasswords);
    }
    if (typeof data.browserAutoSignIn === "boolean") {
      setBrowserAutoSignIn(data.browserAutoSignIn);
    }
    if (typeof data.computerBackgroundMode === "boolean") {
      setComputerBackgroundMode(data.computerBackgroundMode);
    }
    if (typeof data.computerAutoVerifyShot === "boolean") {
      setComputerAutoVerifyShot(data.computerAutoVerifyShot);
    }
    if (Array.isArray(data.browserHistoryItems)) {
      setBrowserHistoryItems(data.browserHistoryItems);
    }
    if (Array.isArray(data.browserSitePermissions)) {
      setBrowserSitePermissions(data.browserSitePermissions);
    }

    if (composer) {
      if (
        composer["approvalMode"] === "auto_approve" ||
        composer["approvalMode"] === "ask_permission" ||
        composer["approvalMode"] === "plan_only"
      ) {
        setDefaultApprovalMode(composer["approvalMode"]);
      }
      if (
        composer["draftWorktreeMode"] === "isolated_worktree" ||
        composer["draftWorktreeMode"] === "current_branch"
      ) {
        const wt = composer["draftWorktreeMode"];
        setDraftSessionConfig((prev) => ({ ...prev, worktreeMode: wt }));
      }
    }

    const layout =
      data.layoutState && typeof data.layoutState === "object"
        ? data.layoutState
        : null;
    if (layout) {
      if (typeof layout.isRightSideOpen === "boolean") {
        setIsRightSideOpen(layout.isRightSideOpen);
      }
      if (typeof layout.isSessionMenuOpen === "boolean") {
        setIsSessionMenuOpen(layout.isSessionMenuOpen);
      }
      if (typeof layout.isLeftSidebarCollapsed === "boolean") {
        setIsLeftSidebarCollapsed(layout.isLeftSidebarCollapsed);
      }
    }
  };

  const probeDirectSession = async (sessionId: string) => {
    const response = await apiFetch(
      `${BRIDGE_BASE_URL}/api/session/stream/${encodeURIComponent(sessionId)}?include_git=0&since=${Number.MAX_SAFE_INTEGER}`,
      { signal: AbortSignal.timeout(15000) }
    );
    const snapshot = response.ok ? await readJsonRecord(response) : null;
    return classifyDirectProbe(response.status, snapshot?.["process_status"]);
  };

  const listAllManagedRuns = async (): Promise<unknown[]> => {
    const [orchestrator, goals] = await Promise.all([
      goalRequest<{ runs?: unknown }>("/api/orchestrator"),
      goalRequest<{ goals?: unknown }>("/api/goals"),
    ]);
    if (!Array.isArray(orchestrator.runs) || !Array.isArray(goals.goals)) {
      throw new Error("managed run lists unavailable");
    }
    return [...filterArray(orchestrator.runs, isJsonRecord), ...filterArray(goals.goals, isJsonRecord)];
  };

  // A restored snapshot can claim "running" for work that died with the previous app process.
  // Demote only sessions the backend positively reports as gone; unreachable means unknown.
  const reconcileRestoredRunningSessions = async (candidates: RunningCandidate[]) => {
    const generation = ++runningReconcileGenerationRef.current;
    const epoch = repoEpochRef.current;
    setRunningReconcilePending(candidates.length > 0);
    if (candidates.length === 0) return;
    try {
      const ghostIds = await findGhostRunningSessionIds(candidates, {
        listManagedRuns: listAllManagedRuns,
        probeDirect: probeDirectSession,
      });
      if (repoEpochRef.current !== epoch || runningReconcileGenerationRef.current !== generation) return;
      const demotable = new Set(
        [...ghostIds].filter(
          (id) => !activePollingSessionsRef.current.has(id) && !directTurnsInFlight.current.has(id)
        )
      );
      if (demotable.size > 0) {
        setQuickSessions((prev) => demoteGhostQuickSessions(prev, demotable));
        setEpics((prev) => demoteGhostEpicItems(prev, demotable));
      }
    } catch {
      // Without the managed run lists nothing can be ruled out, so keep the restored state.
    } finally {
      if (runningReconcileGenerationRef.current === generation) setRunningReconcilePending(false);
    }
  };

  const applyWorkspaceStatePayload = (
    data: Record<string, unknown>
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    if (typeof data["workspaceSaveVersion"] === "number") {
      workspaceSaveVersionRef.current = Math.max(
        workspaceSaveVersionRef.current,
        data["workspaceSaveVersion"]
      );
    }
    let restoredEpics: EpicGroup[] = [];
    let restoredQuickSessions: QuickStandaloneSession[] = [];
    if (Array.isArray(data["epics"])) {
      const normalizedEpics = filterArray(data["epics"], isEpicGroup).map((ep) => ({
        ...ep,
        epicBranch: typeof ep.epicBranch === "string" ? ep.epicBranch : "",
        artifacts: Array.isArray(ep.artifacts) ? ep.artifacts : [],
        changes: Array.isArray(ep.changes) ? ep.changes : [],
        items: Array.isArray(ep.items)
          ? dedupeSessionsById(ep.items).map((item) => ({
              ...item,
              worktreeBranch:
                typeof item.worktreeBranch === "string"
                  ? item.worktreeBranch
                  : "",
              liveBranch:
                typeof item.liveBranch === "string" ? item.liveBranch : undefined,
              prOrIssueCode:
                typeof item.prOrIssueCode === "string"
                  ? item.prOrIssueCode
                  : "",
              ...parseSessionLinkFields(item),
              prAutopilot: parsePrAutopilotConfig(item.prAutopilot),
              manualCompletion: parseManualCompletion(item.manualCompletion),
              sessionProposals: parseSessionProposals(item.sessionProposals),
              pulseDigest: {
                conclusionLines: Array.isArray(item.pulseDigest.conclusionLines)
                  ? item.pulseDigest.conclusionLines
                  : [],
                blockerReason: item.pulseDigest.blockerReason,
                options: Array.isArray(item.pulseDigest.options)
                  ? item.pulseDigest.options
                  : [],
              },
            }))
          : [],
      }));
      restoredEpics = normalizedEpics;
      setEpics(normalizedEpics);
      if (normalizedEpics.length > 0 && typeof normalizedEpics[0]?.id === "string") {
        setActiveEpicId(normalizedEpics[0].id);
      } else {
        setActiveEpicId("");
      }
    } else {
      setEpics([]);
      setActiveEpicId("");
    }

    if (Array.isArray(data["quickSessions"])) {
      restoredQuickSessions = dedupeSessionsById(
        filterArray(data["quickSessions"], isQuickStandaloneSession)
      ).map((q) => ({
          ...q,
          prOrIssueCode: typeof q.prOrIssueCode === "string" ? q.prOrIssueCode : undefined,
          ...parseSessionLinkFields(q),
          prAutopilot: parsePrAutopilotConfig(q.prAutopilot),
          manualCompletion: parseManualCompletion(q.manualCompletion),
          sessionProposals: parseSessionProposals(q.sessionProposals),
          worktreeBranch:
            typeof q.worktreeBranch === "string" ? q.worktreeBranch : "",
          liveBranch: typeof q.liveBranch === "string" ? q.liveBranch : undefined,
          pulseDigest: {
            conclusionLines: Array.isArray(q.pulseDigest.conclusionLines)
              ? q.pulseDigest.conclusionLines
              : [],
            blockerReason: q.pulseDigest.blockerReason,
            options: Array.isArray(q.pulseDigest.options)
              ? q.pulseDigest.options
              : [],
          },
        }));
      setQuickSessions(restoredQuickSessions);
    } else {
      setQuickSessions([]);
    }
    void reconcileRestoredRunningSessions(
      collectRunningCandidates(restoredQuickSessions, restoredEpics)
    );

    if (Array.isArray(data["compressedCapsules"])) {
      setCompressedCapsules(
        filterArray(data["compressedCapsules"], isCompressedSessionCapsuleItem)
      );
    } else {
      setCompressedCapsules([]);
    }

    if (
      Array.isArray(data["harnessComponents"]) &&
      data["harnessComponents"].length > 0
    ) {
      setHarnessComponents(filterArray(data["harnessComponents"], isHarnessComponentItem));
    }
    if (Array.isArray(data["harnessLessons"])) {
      setHarnessLessons(filterArray(data["harnessLessons"], isHarnessLessonItem));
    } else {
      setHarnessLessons([]);
    }

    if (
      data["harnessMode"] === "native_first" ||
      data["harnessMode"] === "coexist" ||
      data["harnessMode"] === "strict"
    ) {
      setHarnessMode(data["harnessMode"]);
    }

    if (Array.isArray(data["toolRegistry"]) && data["toolRegistry"].length > 0) {
      setToolRegistry((prev) => {
        const incoming = filterArray(data["toolRegistry"], isAgentCapabilityItem);
        const merged = prev.map((existing) => {
          const match = incoming.find((i) => i.id === existing.id);
          return match ? { ...existing, enabled: match.enabled } : existing;
        });
        for (const item of incoming) {
          if (!merged.some((m) => m.id === item.id)) {
            merged.push(item);
          }
        }
        return merged;
      });
    }

    sessionComposer.hydrate(
      isJsonRecord(data["uiSessionState"]) ? data["uiSessionState"]["sessionComposerSettings"] : undefined,
      {
        rowAgents: data["rowAgentOverrides"],
        rowModels: data["rowModelOverrides"],
        defaults: globalDefaultsRef.current,
      }
    );

    sessionUi.hydrate(
      isJsonRecord(data["uiSessionState"]) ? data["uiSessionState"]["sessionUiState"] : undefined,
      { isRightSideOpen: true, isSessionMenuOpen: false }
    );

    if (isJsonRecord(data["uiSessionState"])) {
      const ui = data["uiSessionState"];
      if (typeof ui["activeEpicId"] === "string" && ui["activeEpicId"]) {
        setActiveEpicId(ui["activeEpicId"]);
      }
      if (typeof ui["selectedQuickId"] === "string" || ui["selectedQuickId"] === null) {
        setSelectedQuickId(ui["selectedQuickId"]);
      }
      if (
        typeof ui["selectedSubItemId"] === "string" ||
        ui["selectedSubItemId"] === null
      ) {
        setSelectedSubItemId(ui["selectedSubItemId"]);
      }
      if (
        ui["centerMode"] === "all_epics" ||
        ui["centerMode"] === "table" ||
        ui["centerMode"] === "focus_card" ||
        ui["centerMode"] === "new_session" ||
        ui["centerMode"] === "project_hub"
      ) {
        setCenterMode(ui["centerMode"]);
      }
      if (typeof ui["isSettingsOpen"] === "boolean") {
        setIsSettingsOpen(ui["isSettingsOpen"]);
      }
      if (isSettingsTabId(ui["settingsTab"])) {
        setSettingsTab(ui["settingsTab"]);
      }
      if (ui["sessionDrafts"]) {
        hydrateComposerDrafts(ui["sessionDrafts"]);
      } else if (typeof ui["promptInput"] === "string" && ui["promptInput"]) {
        setPromptInput(ui["promptInput"]);
      }
    }

    if (isJsonRecord(data["settings"])) {
      const wsSettings = data["settings"];
      if (
        wsSettings["autoArchiveIdleHours"] === 0 ||
        wsSettings["autoArchiveIdleHours"] === 12 ||
        wsSettings["autoArchiveIdleHours"] === 24 ||
        wsSettings["autoArchiveIdleHours"] === 168
      ) {
        setAutoArchiveIdleHours(wsSettings["autoArchiveIdleHours"]);
      }
    }
  };

  // Register Native Hot-Reload Event Listener & Pre-Reload State Flush Hook
  useEffect(() => {
    let clearTimer: ReturnType<typeof setTimeout> | null = null;
    window.__onChiasmaHotReloadEvent = (evt) => {
      if (!evt.kind) return;
      const item = {
        kind: evt.kind,
        message: evt.message || evt.kind,
        timestamp: evt.timestamp || Date.now(),
        pid: evt.pid,
      };
      setHotReloadNotice(item);
      if (clearTimer) clearTimeout(clearTimer);
      if (
        evt.kind === "css_reloaded" ||
        evt.kind === "frontend_reloaded" ||
        evt.kind === "rust_swapped"
      ) {
        clearTimer = setTimeout(() => {
          setHotReloadNotice((prev) =>
            prev && prev.timestamp === item.timestamp ? null : prev
          );
        }, 4500);
      }
      if (evt.kind === "rust_swapped") {
        apiFetch(`${BRIDGE_BASE_URL}/api/toolchains`)
          .then((r) => readJsonRecord(r))
          .then((data) => {
            if (data && Array.isArray(data["toolchains"])) {
              setToolchains(filterArray(data["toolchains"], isToolchainStatus));
              setBridgeConnected(true);
            }
          })
          .catch(() => {});
        void refreshProviderStatuses(false);
        apiFetch(`${BRIDGE_BASE_URL}/api/workspace/info`)
          .then((r) => readJsonRecord(r))
          .then((info) => {
            if (info && Array.isArray(info["modelCatalog"]) && info["modelCatalog"].length > 0) {
              syncEnvironmentModelCatalog(info["modelCatalog"]);
              setModelCatalogSyncVersion((v) => v + 1);
            }
          })
          .catch(() => {});
      }
    };
    return () => {
      if (clearTimer) clearTimeout(clearTimer);
    };
  }, []);

  // Record screen navigation history for Back (←) / Forward (→) buttons
  useEffect(() => {
    if (navSuppressPushRef.current) {
      navSuppressPushRef.current = false;
      return;
    }
    setNavState((prev) => {
      const current = prev.history[prev.index];
      if (
        current &&
        current.centerMode === centerMode &&
        current.activeEpicId === activeEpicId &&
        current.selectedQuickId === selectedQuickId &&
        current.selectedSubItemId === selectedSubItemId
      ) {
        return prev;
      }
      const nextHistory = prev.history.slice(0, prev.index + 1);
      nextHistory.push({
        centerMode,
        activeEpicId,
        selectedQuickId,
        selectedSubItemId,
      });
      return { history: nextHistory, index: nextHistory.length - 1 };
    });
  }, [centerMode, activeEpicId, selectedQuickId, selectedSubItemId]);

  const handleNavigateBack = () => {
    if (navState.index <= 0) return;
    const nextIdx = navState.index - 1;
    const target = navState.history[nextIdx];
    if (!target) return;
    navSuppressPushRef.current = true;
    setNavState((prev) => ({ ...prev, index: Math.max(0, prev.index - 1) }));
    setCenterMode(target.centerMode);
    setActiveEpicId(target.activeEpicId);
    setSelectedQuickId(target.selectedQuickId);
    setSelectedSubItemId(target.selectedSubItemId);
  };

  const handleNavigateForward = () => {
    if (navState.index >= navState.history.length - 1) return;
    const nextIdx = navState.index + 1;
    const target = navState.history[nextIdx];
    if (!target) return;
    navSuppressPushRef.current = true;
    setNavState((prev) => ({
      ...prev,
      index: Math.min(prev.history.length - 1, prev.index + 1),
    }));
    setCenterMode(target.centerMode);
    setActiveEpicId(target.activeEpicId);
    setSelectedQuickId(target.selectedQuickId);
    setSelectedSubItemId(target.selectedSubItemId);
  };

  // Standard Desktop Keyboard Shortcuts (⌘, Settings, ⌘K Command Palette, ⌘P Files, ⌘N New Session, ⌘D Diff, ⌘[/⌘] History, ⌘B Sidebar, ⌘J Right Panel, ⌃`/⌃⇧G/⌥⌘S Toggle Tabs, Escape)
  const shortcutKeyDownRef = useRef<(e: KeyboardEvent) => void>(() => {});
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  shortcutKeyDownRef.current = (e: KeyboardEvent) => {
    if (isImeComposingEvent(e)) return;
    const toggleRightDockTab = (kind: RightDockTab["kind"], title: string) => {
      const currentTab = rightTabs.find((t) => t.id === activeRightTabId);
      if (isRightSideOpen && currentTab?.kind === kind) {
        setIsRightSideOpen(false);
      } else {
        openOrActivateRightTab(kind, { title });
      }
    };

    if ((e.metaKey || e.ctrlKey) && e.key === ",") {
      e.preventDefault();
      setIsSettingsOpen((v) => !v);
    } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (commandPaletteOpen && commandPaletteMode !== "all") {
        setCommandPaletteMode("all");
      } else {
        setCommandPaletteMode("all");
        setCommandPaletteOpen((v) => !v);
      }
      setCommandPaletteQuery("");
      setCommandPaletteActiveIndex(0);
    } else if (
      (e.metaKey || e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      e.key.toLowerCase() === "p"
    ) {
      e.preventDefault();
      if (commandPaletteOpen && commandPaletteMode === "files") {
        setCommandPaletteOpen(false);
      } else {
        setCommandPaletteMode("files");
        setCommandPaletteOpen(true);
        setCommandPaletteQuery("");
        setCommandPaletteActiveIndex(0);
      }
    } else if (
      (e.metaKey || e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      e.key.toLowerCase() === "n"
    ) {
      e.preventDefault();
      handleCreateNewQuickSession();
    } else if (
      (e.metaKey || e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      e.key.toLowerCase() === "d"
    ) {
      e.preventDefault();
      void handleOpenDiffModal(
        activeQuickSession?.title ||
          focusedSubItem?.title ||
          workspaceInfo.repoName ||
          "Diff",
        currentWorktreeBranch || "main",
        currentWorktreePath || workspaceInfo.repoPath
      );
    } else if (
      (e.metaKey || e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      e.key === "["
    ) {
      e.preventDefault();
      handleNavigateBack();
    } else if (
      (e.metaKey || e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      e.key === "]"
    ) {
      e.preventDefault();
      handleNavigateForward();
    } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "b") {
      e.preventDefault();
      setIsLeftSidebarCollapsed((v) => !v);
    } else if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "j") {
      e.preventDefault();
      setProjectQuickJumpOpen((v) => !v);
    } else if (e.metaKey && e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
      e.preventDefault();
      const sortedSpaces = [...projectsPayload.spaces].sort((a, b) => a.sortOrder - b.sortOrder);
      if (sortedSpaces.length > 1) {
        const idx = sortedSpaces.findIndex((s) => s.id === projectsPayload.activeSpaceId);
        const delta = e.key === "ArrowRight" ? 1 : -1;
        const next = sortedSpaces[(Math.max(0, idx) + delta + sortedSpaces.length) % sortedSpaces.length];
        if (next) void handleSwitchSpace(next.id);
      }
    } else if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === "j") {
      e.preventDefault();
      setIsRightSideOpen((v) => !v);
    } else if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "m") {
      e.preventDefault();
      setComposerMenuOpen((prev) => (prev === "model" ? null : "model"));
    } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "g") {
      e.preventDefault();
      toggleRightDockTab("changes", "変更");
    } else if (e.ctrlKey && e.key === "`") {
      e.preventDefault();
      toggleRightDockTab("terminal", "ターミナル");
    } else if (e.metaKey && e.altKey && e.key.toLowerCase() === "s") {
      e.preventDefault();
      toggleRightDockTab("side_chat", "サイドチャット");
    } else if (e.key === "Escape") {
      if (editingTitleTarget) {
        setEditingTitleTarget(null);
        return;
      }
      const hasOpenPopover =
        composerMenuOpen !== null ||
        openSettingsPopover !== null ||
        sideChatMenuOpen !== null ||
        headerIdeMenuOpen ||
        leftFilterMenuOpen ||
        overviewMenuOpen ||
        overviewAgentMenuOpen ||
        kanbanMenuOpen ||
        kanbanAgentMenuOpen ||
        epicBoardPopoverOpen ||
        otherToolsMenuOpen ||
        rightMoreMenuOpen ||
        rightUrlFocused;
      if (hasOpenPopover) {
        setComposerMenuOpen(null);
        setOpenSettingsPopover(null);
        setSideChatMenuOpen(null);
        setHeaderIdeMenuOpen(false);
        setLeftFilterMenuOpen(false);
        setOverviewMenuOpen(false);
        setOverviewAgentMenuOpen(false);
        setKanbanMenuOpen(false);
        setKanbanAgentMenuOpen(false);
        setEpicBoardPopoverOpen(false);
        setOtherToolsMenuOpen(false);
        setRightMoreMenuOpen(false);
        setRightUrlFocused(false);
        return;
      }
      if (diffModalState?.open) {
        setDiffModalState(null);
        return;
      }
      if (commandPaletteOpen) {
        setCommandPaletteOpen(false);
        return;
      }
      if (projectQuickJumpOpen) {
        setProjectQuickJumpOpen(false);
        return;
      }
      if (projectCreateOpen) {
        setProjectCreateOpen(false);
        return;
      }
      if (projectMenuOpenId) {
        setProjectMenuOpenId(null);
        return;
      }
      if (spaceAddOpen) {
        setSpaceAddOpen(false);
        return;
      }
      if (isSettingsOpen) {
        setIsSettingsOpen(false);
      }
    }
  };
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => shortcutKeyDownRef.current(e);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const popoverPointerDownRef = useRef<(e: PointerEvent) => void>(() => {});
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  popoverPointerDownRef.current = (e: PointerEvent) => {
    const hasOpenPopover =
      composerMenuOpen !== null ||
      openSettingsPopover !== null ||
      sideChatMenuOpen !== null ||
      leftFilterMenuOpen ||
      overviewMenuOpen ||
      overviewAgentMenuOpen ||
      kanbanMenuOpen ||
      kanbanAgentMenuOpen ||
      epicBoardPopoverOpen ||
      otherToolsMenuOpen ||
      rightMoreMenuOpen ||
      rightUrlFocused;
    if (!hasOpenPopover) return;
    const target = e.target instanceof Element ? e.target : null;
    if (
      target &&
      !target.classList.contains("popover-click-backdrop") &&
      target.closest(
        ".codex-filter-popover, .codex-inline-popover, .codex-model-flyout, .codex-popover-menu, .codex-browser-menu, .codex-url-autocomplete, .codex-inline-popover-anchor, .board-popover-anchor, .sidebar-header-actions, .codex-browser-more-wrap, .codex-right-address-bar, .settings-popover-anchor, .codex-composer-stop-wrap"
      )
    ) {
      return;
    }
    setComposerMenuOpen(null);
    setOpenSettingsPopover(null);
    setSideChatMenuOpen(null);
    setLeftFilterMenuOpen(false);
    setOverviewMenuOpen(false);
    setOverviewAgentMenuOpen(false);
    setKanbanMenuOpen(false);
    setKanbanAgentMenuOpen(false);
    setEpicBoardPopoverOpen(false);
    setOtherToolsMenuOpen(false);
    setRightMoreMenuOpen(false);
    setRightUrlFocused(false);
  };
  useEffect(() => {
    const onPointerDown = (e: PointerEvent) =>
      popoverPointerDownRef.current(e);
    window.addEventListener("pointerdown", onPointerDown, { capture: true });
    return () =>
      window.removeEventListener("pointerdown", onPointerDown, {
        capture: true,
      });
  }, []);

  useEffect(() => {
    if (!promptInput && promptTextareaRef.current) {
      promptTextareaRef.current.style.height = "auto";
    }
  }, [promptInput]);

  useLayoutEffect(() => {
    reloadComposerRef.current = stateLoaded ? {
      repoPath: workspaceInfo.repoPath,
      activeEpicId,
      selectedQuickId,
      selectedSubItemId,
      centerMode,
      promptInput,
      pastedImages,
      attachedContextItems,
    } : undefined;
  }, [stateLoaded, workspaceInfo.repoPath, activeEpicId, selectedQuickId, selectedSubItemId,
    centerMode, promptInput, pastedImages, attachedContextItems]);

  const LOCAL_WORKSPACE_MAX_BYTES = 2_500_000;
  const workspaceDirtyRef = useRef(false);
  const workspaceDataDirtyRef = useRef(false);
  const workspaceDebounceTimerRef = useRef<number | undefined>(undefined);
  const workspaceMaxWaitTimerRef = useRef<number | undefined>(undefined);
  const enqueueWorkspaceSaveNowRef = useRef<() => void>(() => {});
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  enqueueWorkspaceSaveNowRef.current = () => {
    window.clearTimeout(workspaceDebounceTimerRef.current);
    workspaceDebounceTimerRef.current = undefined;
    window.clearTimeout(workspaceMaxWaitTimerRef.current);
    workspaceMaxWaitTimerRef.current = undefined;
    if (!workspaceDirtyRef.current || !stateLoaded || isSwitchingRepoRef.current) return;
    workspaceDirtyRef.current = false;
    workspaceDataDirtyRef.current = false;

    const persistedEpics = dedupeEpicItems(epics).map((ep) => ({
      ...ep,
      items: ep.items.map((it) => ({
        ...it,
        sessionLogs: stripSavedImageDataUrls(it.sessionLogs),
      })),
    }));
    const persistedQuickSessions = dedupeSessionsById(quickSessions).map((qs) => ({
      ...qs,
      sessionLogs: stripSavedImageDataUrls(qs.sessionLogs),
    }));
    const workspaceSaveVersion = Math.max(Date.now(), workspaceSaveVersionRef.current + 1);
    workspaceSaveVersionRef.current = workspaceSaveVersion;
    const payload = JSON.stringify({
      // Keep the comparison unavailable on restart while an unbacked pending snapshot still exists.
      workspaceSaveVersion: pendingLocalBackupFailedRef.current === "unversioned"
        ? undefined
        : workspaceSaveVersion,
      workspaceRepository: workspaceInfo.repoPath,
      epics: persistedEpics,
      quickSessions: persistedQuickSessions,
      compressedCapsules,
      harnessComponents,
      harnessLessons,
      harnessMode,
      toolRegistry,
      settings: {
        autoArchiveIdleHours,
      },
      uiSessionState: {
        activeEpicId,
        selectedQuickId,
        selectedSubItemId,
        centerMode,
        isSettingsOpen,
        settingsTab,
        executionConfigVersion: globalExecutionSettingsRef.current.executionConfigVersion,
        sessionDrafts: serializeComposerDrafts(),
        sessionComposerSettings: sessionComposer.serialize(
          new Set([...quickSessions.map((q) => q.id), ...epics.flatMap((e) => e.items.map((i) => i.id))])
        ),
        sessionUiState: sessionUi.serialize(
          new Set([...quickSessions.map((q) => q.id), ...epics.flatMap((e) => e.items.map((i) => i.id))])
        ),
      },
    });
    let savedLocally = false;
    if (workspaceInfo.repoPath && !pendingLocalBackupFailedRef.current) {
      const exceedsLocalMax =
        payload.length > LOCAL_WORKSPACE_MAX_BYTES ||
        (payload.length * 3 > LOCAL_WORKSPACE_MAX_BYTES &&
          new Blob([payload]).size > LOCAL_WORKSPACE_MAX_BYTES);
      const stateKey = `${LOCAL_STORAGE_STATE_KEY}:${workspaceInfo.repoPath}`;
      const pendingKey = pendingSaveKey(workspaceInfo.repoPath);
      if (exceedsLocalMax) {
        try {
          localStorage.removeItem(pendingKey);
          localStorage.removeItem(stateKey);
        } catch {
          // ignore storage cleanup errors
        }
      } else {
        try {
          localStorage.setItem(stateKey, payload);
          localStorage.setItem(pendingKey, String(workspaceSaveVersion));
          savedLocally = true;
        } catch {
          // Clear stale pendingSaveKey on QuotaExceededError so restart does not force unversioned saves
          // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
          try {
            localStorage.removeItem(pendingKey);
            localStorage.removeItem(stateKey);
          } catch {
            // ignore
          }
        }
      }
    }
    workspaceSaveQueue.enqueue(
      payload,
      workspaceInfo.repoPath,
      workspaceSaveVersion,
      0,
      savedLocally
    );
  };

  useLayoutEffect(() => {
    workspaceSaveQueue.setBeforeFlush(() => enqueueWorkspaceSaveNowRef.current());
    return () => workspaceSaveQueue.setBeforeFlush(undefined);
  }, [workspaceSaveQueue]);

  // Capture the current composer only after all queued workspace & global changes are on disk.
  useLayoutEffect(() => {
    if (!stateLoaded) return;
    const isSwitching = () => isSwitchingRepoRef.current;
    window.__prepareChiasmaHotReload = async () => {
      const repoPath = reloadComposerRef.current?.repoPath;
      if (!repoPath || isSwitching()) return null;
      enqueueWorkspaceSaveNowRef.current();
      if (!(await workspaceSaveQueue.flushNow()) || isSwitching()) return null;
      if (!(await flushGlobalSettingsNow()) || isSwitching()) return null;
      const composer = reloadComposerRef.current;
      return composer?.repoPath === repoPath ? composer : null;
    };
    return () => { delete window.__prepareChiasmaHotReload; };
  }, [stateLoaded, workspaceSaveQueue]);

  useEffect(() => {
    const prevFlush = window.__flushChiasmaWorkspace;
    window.__flushChiasmaWorkspace = async () => {
      enqueueWorkspaceSaveNowRef.current();
      const [wsOk, globalOk] = await Promise.all([
        workspaceSaveQueue.flushNow(),
        flushGlobalSettingsNow(),
      ]);
      return wsOk && globalOk;
    };
    const handleUnloadFlush = () => {
      enqueueWorkspaceSaveNowRef.current();
      workspaceSaveQueue.flushOnUnload();
      const payload = latestGlobalPayloadRef.current;
      if (payload && payload !== lastSavedGlobalJsonRef.current) {
        try {
          localStorage.setItem(LOCAL_STORAGE_GLOBAL_SETTINGS_KEY, payload);
        } catch {
          // ignore storage quota errors
        }
        void apiFetch(`${BRIDGE_BASE_URL}/api/settings/global`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: payload,
          keepalive: window.location.protocol !== "chiasma:",
        }).catch(() => {});
      }
    };
    window.addEventListener("pagehide", handleUnloadFlush);
    window.addEventListener("beforeunload", handleUnloadFlush);
    return () => {
      if (prevFlush) window.__flushChiasmaWorkspace = prevFlush;
      window.removeEventListener("pagehide", handleUnloadFlush);
      window.removeEventListener("beforeunload", handleUnloadFlush);
    };
  }, [workspaceSaveQueue]);

  const suppressNextDirtyMarkRef = useRef<boolean>(false);

  // Mark workspace dirty synchronously on commit without blocking paint, then debounce heavy JSON.stringify
  useLayoutEffect(() => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    if (!suppressNextDirtyMarkRef.current) {
      workspaceDataDirtyRef.current = true;
    }
  }, [
    stateLoaded,
    workspaceInfo.repoPath,
    epics,
    quickSessions,
    compressedCapsules,
    harnessComponents,
    harnessLessons,
    harnessMode,
    toolRegistry,
    sessionComposer.settings,
    sessionUi.persistToken,
    autoArchiveIdleHours,
  ]);

  useLayoutEffect(() => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    if (suppressNextDirtyMarkRef.current) {
      suppressNextDirtyMarkRef.current = false;
      return;
    }
    workspaceDirtyRef.current = true;
  }, [
    stateLoaded,
    workspaceSaveQueue,
    workspaceInfo.repoPath,
    epics,
    quickSessions,
    compressedCapsules,
    harnessComponents,
    harnessLessons,
    harnessMode,
    toolRegistry,
    sessionComposer.settings,
    sessionUi.persistToken,
    autoArchiveIdleHours,
    activeEpicId,
    selectedQuickId,
    selectedSubItemId,
    centerMode,
    isSettingsOpen,
    settingsTab,
  ]);

  useEffect(() => {
    if (!stateLoaded || isSwitchingRepoRef.current || !workspaceDirtyRef.current) return;
    window.clearTimeout(workspaceDebounceTimerRef.current);
    const hasDataChanges = workspaceDataDirtyRef.current;
    workspaceDebounceTimerRef.current = window.setTimeout(
      () => {
        enqueueWorkspaceSaveNowRef.current();
      },
      hasDataChanges ? 350 : 2500
    );
    const isStreamingActive =
      activePollingSessionsRef.current.size > 0 ||
      directTurnsInFlight.current.size > 0;
    if (hasDataChanges && workspaceMaxWaitTimerRef.current === undefined) {
      workspaceMaxWaitTimerRef.current = window.setTimeout(
        () => {
          enqueueWorkspaceSaveNowRef.current();
        },
        isStreamingActive ? 12000 : 1500
      );
    }
    return () => {
      window.clearTimeout(workspaceDebounceTimerRef.current);
      workspaceDebounceTimerRef.current = undefined;
    };
  }, [
    stateLoaded,
    workspaceSaveQueue,
    workspaceInfo.repoPath,
    epics,
    quickSessions,
    compressedCapsules,
    harnessComponents,
    harnessLessons,
    harnessMode,
    toolRegistry,
    sessionComposer.settings,
    sessionUi.persistToken,
    autoArchiveIdleHours,
    activeEpicId,
    selectedQuickId,
    selectedSubItemId,
    centerMode,
    isSettingsOpen,
    settingsTab,
  ]);

  useEffect(() => {
    return () => {
      window.clearTimeout(workspaceDebounceTimerRef.current);
      window.clearTimeout(workspaceMaxWaitTimerRef.current);
    };
  }, []);

  // Auto-persist Tier 1 global user/machine settings to ~/.chiasma/config.json (/api/settings/global)
  useEffect(() => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    const globalConfig = globalExecutionSettings.executionConfig;
    const activeSelection =
      globalConfig.mode === "orchestrator" ? globalConfig.orchestrator.planner : globalConfig.standard;
    const globalSettingsObj: GlobalSettingsPayload = {
      schemaVersion: GLOBAL_SETTINGS_SCHEMA_VERSION,
      displayName,
      defaultWorkerAgent,
      defaultWorkerModelId,
      defaultWorkerEffort,
      defaultConductorAgent,
      defaultConductorModelId,
      defaultConductorEffort,
      chiaModelMode,
      chiaAgent,
      chiaModelId,
      chiaEffort,
      defaultReviewerAgent,
      defaultReviewerModelId,
      defaultReviewerEffort,
      lightweightModelId,
      lightweightEffort,
      autoLightweightSummarize,
      autoResumeEnabled,
      autoResumePaused,
      notifyNeedsDecisionOnly,
      autoSelfHealEnabled,
      autoPushAfterHeal,
      autoCleanMergedWorktree,
      autoSmartArchiveEnabled,
      autoReflectionEnabled,
      shadowReviewEnabled,
      deltaReflectionEnabled,
      worktreeDepStrategy,
      browserOpenWebIn,
      browserOpenLocalIn,
      browserShowFullUrl,
      browserSavePasswords,
      browserAutoSignIn,
      computerBackgroundMode,
      computerAutoVerifyShot,
      browserHistoryItems,
      browserSitePermissions,
      replyPolish: replyPolishSettings,
      customModelIds,
      composerState: {
        executionConfig: globalConfig,
        executionConfigVersion: globalExecutionSettings.executionConfigVersion,
        selectedAgent: activeSelection.agent,
        selectedModelId: activeSelection.modelId,
        selectedEffort: activeSelection.effort,
        orchestratorMode: globalConfig.mode === "orchestrator",
        orchestratorSubagentModelId: globalConfig.subagent.modelId,
        orchestratorSubagentEffort: globalConfig.subagent.effort,
        goalMode: globalExecutionSettings.goalMode,
        approvalMode: defaultApprovalMode,
        draftWorktreeMode: draftSessionConfig.worktreeMode,
      },
      layoutState: {
        isRightSideOpen: sessionUi.commonLayout.isRightSideOpen,
        isSessionMenuOpen: sessionUi.commonLayout.isSessionMenuOpen,
        isLeftSidebarCollapsed,
      },
    };
    const globalPayload = JSON.stringify(globalSettingsObj);
    latestGlobalPayloadRef.current = globalPayload;
    try {
      localStorage.setItem(LOCAL_STORAGE_GLOBAL_SETTINGS_KEY, globalPayload);
    } catch {
      // ignore storage quota errors
    }
    if (skipNextGlobalNetworkSaveRef.current) {
      skipNextGlobalNetworkSaveRef.current = false;
      lastSavedGlobalJsonRef.current = globalPayload;
      return;
    }
    if (globalPayload === lastSavedGlobalJsonRef.current) {
      globalSaveUiSeqRef.current += 1;
      window.clearTimeout(globalSaveResetTimerRef.current);
      if (!globalSaveInFlightRef.current) {
        setGlobalSaveState("idle");
      }
      return;
    }
    globalSaveUiSeqRef.current += 1;
    window.clearTimeout(globalSaveResetTimerRef.current);
    setGlobalSaveState("saving");
    window.clearTimeout(globalSaveTimerRef.current);
    globalSaveTimerRef.current = window.setTimeout(() => {
      globalSaveTimerRef.current = undefined;
      void flushGlobalSettingsNow();
    }, 250);
    return () => {
      window.clearTimeout(globalSaveTimerRef.current);
      globalSaveTimerRef.current = undefined;
    };
  }, [
    stateLoaded,
    displayName,
    defaultWorkerAgent,
    defaultWorkerModelId,
    defaultWorkerEffort,
    defaultConductorAgent,
    defaultConductorModelId,
    defaultConductorEffort,
    chiaModelMode,
    chiaAgent,
    chiaModelId,
    chiaEffort,
    defaultReviewerAgent,
    defaultReviewerModelId,
    defaultReviewerEffort,
    lightweightModelId,
    lightweightEffort,
    autoLightweightSummarize,
    autoResumeEnabled,
    autoResumePaused,
    notifyNeedsDecisionOnly,
    autoSelfHealEnabled,
    autoPushAfterHeal,
    autoCleanMergedWorktree,
    autoSmartArchiveEnabled,
    autoReflectionEnabled,
    shadowReviewEnabled,
    deltaReflectionEnabled,
    worktreeDepStrategy,
    browserOpenWebIn,
    browserOpenLocalIn,
    browserShowFullUrl,
    browserSavePasswords,
    browserAutoSignIn,
    computerBackgroundMode,
    computerAutoVerifyShot,
    browserHistoryItems,
    browserSitePermissions,
    replyPolishSettings,
    globalExecutionSettings,
    defaultApprovalMode,
    draftSessionConfig.worktreeMode,
    sessionUi.commonLayout.isRightSideOpen,
    sessionUi.commonLayout.isSessionMenuOpen,
    isLeftSidebarCollapsed,
  ]);

  const activeEpic: EpicGroup | undefined = useMemo(
    () => stateLoaded ? epics.find((e) => e.id === activeEpicId) ?? epics[0] : undefined,
    [stateLoaded, epics, activeEpicId]
  );

  const activeQuickSession = useMemo(
    () =>
      stateLoaded && selectedQuickId
        ? quickSessions.find((q) => q.id === selectedQuickId) ?? null
        : null,
    [stateLoaded, quickSessions, selectedQuickId]
  );

  // A standalone conversation remains available even if the workspace has no Epics.
  useEffect(() => {
    if (!stateLoaded) return;
    if (activeQuickSession) {
      if (centerMode !== "focus_card") {
        setCenterMode("focus_card");
      }
      return;
    }
    if (
      !activeEpic &&
      centerMode !== "all_epics" &&
      centerMode !== "new_session" &&
      centerMode !== "project_hub" &&
      centerMode !== "github_issues" &&
      centerMode !== "attention_queue" &&
      centerMode !== "chia"
    ) {
      setCenterMode("all_epics");
      setSelectedSubItemId(null);
    }
  }, [stateLoaded, activeEpic, activeQuickSession, centerMode]);

  const focusedSubItem: EpicSubItem | null = useMemo(() => {
    if (!activeEpic) return null;
    if (selectedSubItemId) {
      const found = activeEpic.items.find((i) => i.id === selectedSubItemId);
      if (found) return found;
    }
    return activeEpic.items[0] ?? null;
  }, [activeEpic, selectedSubItemId]);

  // Lazy-hydrate externalized session logs when opening a heavy inactive session
  const lazyHydratingSessionIdsRef = useRef<Set<string>>(new Set());
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  useEffect(() => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    const targetQuick =
      activeQuickSession &&
      activeQuickSession.logsLoaded === false &&
      (activeQuickSession.externalizedLogCount ?? 0) > 0
        ? activeQuickSession
        : null;
    const targetSub =
      !targetQuick &&
      focusedSubItem &&
      focusedSubItem.logsLoaded === false &&
      (focusedSubItem.externalizedLogCount ?? 0) > 0
        ? focusedSubItem
        : null;
    const target = targetQuick || targetSub;
    if (!target || lazyHydratingSessionIdsRef.current.has(target.id)) return;
    lazyHydratingSessionIdsRef.current.add(target.id);
    let cancelled = false;
    const targetId = target.id;
    const repoPathSnapshot = workspaceInfo.repoPath;
    void apiFetch(
      `${BRIDGE_BASE_URL}/api/workspace/session-logs?session_id=${encodeURIComponent(
        targetId
      )}&repo_path=${encodeURIComponent(repoPathSnapshot)}`
    )
      .then((res) => (res.ok ? readJsonRecord(res) : null))
      .then((data) => {
        if (cancelled || !data || !Array.isArray(data["sessionLogs"])) return;
        const hydratedLogs = filterArray(data["sessionLogs"], isSessionLogEntry);
        suppressNextDirtyMarkRef.current = true;
        if (targetQuick) {
          setQuickSessions((prev) =>
            prev.map((q) => {
              if (q.id !== targetId) return q;
              const mergedLogs = mergeHydratedSessionLogs(hydratedLogs, q.sessionLogs);
              return {
                ...q,
                sessionLogs: mergedLogs,
                externalizedLogCount: mergedLogs.length,
                logsLoaded: true,
              };
            })
          );
        } else if (targetSub) {
          setEpics((prev) =>
            prev.map((ep) => ({
              ...ep,
              items: ep.items.map((it) => {
                if (it.id !== targetId) return it;
                const mergedLogs = mergeHydratedSessionLogs(hydratedLogs, it.sessionLogs);
                return {
                  ...it,
                  sessionLogs: mergedLogs,
                  externalizedLogCount: mergedLogs.length,
                  logsLoaded: true,
                };
              }),
            }))
          );
        }
      })
      .catch(() => {})
      .finally(() => {
        lazyHydratingSessionIdsRef.current.delete(targetId);
      });
    return () => {
      cancelled = true;
    };
  }, [stateLoaded, activeQuickSession, focusedSubItem, workspaceInfo.repoPath]);

  const composerSession = activeQuickSession || (centerMode === "focus_card" ? focusedSubItem : null);
  const composerSessionId = composerSession?.id;
  const isManagedRunning = (kind: "orchestrator" | "goal") => {
    const status = managedRunStates[`${kind}:${composerSessionId}`];
    return !!status && ["planning", "planning_active", "planning_review", "ready_subtask", "executing_subtask", "ready_review", "reviewing", "ready_work", "working", "ready_check", "checking", "finishing", "retrying"].includes(status);
  };
  const composerManagedRunning = isManagedRunning("orchestrator") || isManagedRunning("goal");
  const composerRunning = activeQuickSession?.status === "running" ||
    (!activeQuickSession && centerMode === "focus_card" && focusedSubItem?.health === "running_in_worktree") || composerManagedRunning;
  const composerStopping = !!composerSessionId && stoppingSessionId === composerSessionId;
  const composerSummary = activeQuickSession?.summary || (centerMode === "focus_card" ? focusedSubItem?.stateSummary : "");
  const managedNeedsDecision = ["orchestrator", "goal"].some((kind) => {
    const status = managedRunStates[`${kind}:${composerSessionId}`];
    return !!status && MANAGED_DECISION_STATUSES.has(status);
  });
  const managedPlanQueued = managedRunStates[`orchestrator:${composerSessionId}`] === "queued";
  const composerNeedsDecision = activeQuickSession?.status === "needs_decision" ||
    (!activeQuickSession && centerMode === "focus_card" && focusedSubItem?.health === "needs_decision") ||
    managedNeedsDecision;
  const pendingTurnCount = composerSession?.sessionLogs?.filter((entry) => entry.queuedTurn).length ?? 0;
  const composerQueuedTurnId = composerSession?.sessionLogs?.find((entry) => entry.queuedTurn)?.id;
  const composerPendingApproval = !!composerSession?.pendingApproval && !composerSession.pendingApproval.resolved;
  const composerDeliveryInput = useMemo<TurnDeliveryView>(() => ({
    queuedTurnId: composerQueuedTurnId,
    dispatch: composerSessionId ? turnDispatchBySession[composerSessionId] : undefined,
    blocker: composerQueuedTurnId && composerSessionId
      ? resolveQueuedTurnBlocker({
          isSessionRunning: composerRunning && !composerManagedRunning,
          orchestratorStatus: managedRunStates[`orchestrator:${composerSessionId}`],
          goalStatus: managedRunStates[`goal:${composerSessionId}`],
          hasDirectTurnInFlight: directTurnsInFlight.current.has(composerSessionId),
          hasActivePoller: activePollingSessionsRef.current.has(composerSessionId),
          stopRequested: composerStopping,
          hasUnresolvedApproval: composerPendingApproval,
        })
      : null,
    isSessionRunning: composerRunning,
  }), [composerQueuedTurnId, composerSessionId, turnDispatchBySession, composerRunning, composerManagedRunning, managedRunStates, composerStopping, composerPendingApproval]);
  const composerDeliveryPhase = resolveTurnDeliveryPhase({ ...composerDeliveryInput, now: Date.now() });
  const composerStopReason =
    composerSession && !composerRunning
      ? resolveSessionStopReasonFor(composerSession, managedRunStates)
      : "none";
  const composerAuthRequired = composerStopReason === "auth_required";
  const composerManagedFailure = composerSession
    ? managedRunFailures[`orchestrator:${composerSession.id}`] ??
      managedRunFailures[`goal:${composerSession.id}`]
    : undefined;
  const composerHasLatestFailure = Boolean(
    composerSession &&
      !composerRunning &&
      (findLatestErrorSinceLastUser(composerSession.sessionLogs) ||
        Boolean(composerManagedFailure) ||
        composerStopReason === "error")
  );
  const composerHasAssistantReply = hasAssistantReplySinceLastUser(
    composerSession?.sessionLogs
  );
  const composerManagedStatus = composerSession
    ? resolveManagedStatusForSession(composerSession.id, managedRunStates)
    : undefined;
  const composerIsCompleted = Boolean(
    composerSession &&
      ("health" in composerSession
        ? isSessionDone({ ...composerSession, managedStatus: composerManagedStatus })
        : isSessionDone({
            ...composerSession,
            stage: resolveQuickSessionStage(composerSession),
            managedStatus: composerManagedStatus,
          }))
  );
  const composerActivityInput = {
    stopping: composerStopping,
    running: composerRunning,
    summary: composerSummary,
    phase: composerDeliveryPhase,
    needsDecision: composerNeedsDecision,
    authRequired: composerAuthRequired,
    stopReason: composerStopReason,
    hasLatestFailure: composerHasLatestFailure,
    managedPlanQueued,
    pendingTurnCount,
    hasLogs: !!composerSession?.sessionLogs?.length,
    hasAssistantReply: composerHasAssistantReply,
    isCompleted: composerIsCompleted,
  };
  const composerStatusLabel = resolveComposerStatusLabel(composerActivityInput);
  const [, bumpDeliveryClock] = useState(0);
  const composerDispatchSince = composerDeliveryInput.dispatch?.since;
  useEffect(() => {
    if (composerDispatchSince === undefined) return;
    const timers = [TURN_START_SLOW_MS, TURN_START_STALL_MS].map((threshold) =>
      window.setTimeout(() => bumpDeliveryClock((value) => value + 1), Math.max(0, composerDispatchSince + threshold + 50 - Date.now()))
    );
    return () => timers.forEach((timer) => window.clearTimeout(timer));
  }, [composerDispatchSince]);
  const composerRunClock = useMemo<RunClock>(() => ({
    runStartedAt: turnDispatchBySession[composerSessionId ?? ""]?.state === "running"
      ? turnDispatchBySession[composerSessionId ?? ""]?.since
      : undefined,
    lastAgentEventAt: activeQuickSession?.lastAgentEventAt ?? focusedSubItem?.lastAgentEventAt,
  }), [turnDispatchBySession, composerSessionId, activeQuickSession?.lastAgentEventAt, focusedSubItem?.lastAgentEventAt]);

  const getEffectiveAgentForItem = (item: EpicSubItem): AgentKind => {
    return sessionComposer.getEntry(item.id)?.executionConfig.standard.agent ?? item.assignedAgent;
  };

  const getEffectiveModelForItem = (
    item: EpicSubItem
  ): { modelId: string; effort: ReasoningEffort } => {
    const stored = sessionComposer.getEntry(item.id)?.executionConfig.standard;
    if (stored) return { modelId: stored.modelId, effort: stored.effort };
    if (item.stage === "in_review") {
      return {
        modelId: item.modelId || defaultReviewerModelId,
        effort: item.effort || defaultReviewerEffort,
      };
    }
    return {
      modelId: item.modelId || defaultWorkerModelId,
      effort: item.effort || defaultWorkerEffort,
    };
  };

  const currentWorktreePath =
    activeQuickSession?.worktreePath ||
    (selectedSubItemId && focusedSubItem?.worktreePath) ||
    workspaceInfo.repoPath;
  const currentWorktreeBranch =
    activeQuickSession?.worktreeBranch ||
    (selectedSubItemId && focusedSubItem?.worktreeBranch) ||
    workspaceInfo.currentBranch;

  const dockWorkspace = resolveDockWorkspace(
    sessionUi.slot,
    quickSessions,
    epics,
    workspaceInfo.repoPath,
    workspaceInfo.currentBranch
  );

  const {
    handleLoadRightChangesDiff,
    refreshWorkspaceFiles,
    handleLoadRightFile,
    handleSaveRightFile,
    handleCreateNewRightFile,
    handleDeleteSelectedRightFile,
    handleDiscardActiveDiffFile,
    handleLoadPrDetails,
    handleCloseRightTab,
  } = useRightWorkspaceDock({
    stateLoaded,
    isSwitchingRepoRef,
    currentWorktreePath: dockWorkspace.path,
    currentWorktreeBranch: dockWorkspace.branch,
    workspaceInfo,
    setRightChangesDiff,
    setRepoFiles,
    selectedRightFile,
    setSelectedRightFile,
    selectedRightFileContent,
    setSelectedRightFileContent,
    highlightedRightFileLine,
    setHighlightedRightFileLine,
    rightFileLoading,
    setRightFileLoading,
    rightFileDirty,
    setRightFileDirty,
    rightFileTruncated,
    setRightFileTruncated,
    rightFileEditMode,
    setRightFileEditMode,
    highlightedCodeRowRef,
    rightFileSearchMode,
    rightFileFilter,
    setRightGrepMatches,
    setRightGrepLoading,
    rightChangesSelectedFile,
    setRightChangesSelectedFile,
    setPrDetailsOpen,
    prDetailsState,
    setPrDetailsState,
    rightTabs,
    setRightTabs,
    activeRightTabId,
    setActiveRightTabId,
    setConfirmDialogState,
    setToastMessage,
    getSessionSlot: sessionUi.getSlot,
    updateSessionPanes: sessionUi.updatePanes,
  });

  // The diff belongs to a worktree: reload it after switching to a session that shows it.
  useEffect(() => {
    if (sessionUi.swapCount === 0) return;
    const kind = rightTabs.find((t) => t.id === activeRightTabId)?.kind;
    if (kind === "changes" || kind === "files") void handleLoadRightChangesDiff();
  }, [sessionUi.swapCount]);

  const appendImageFiles = (files: File[]) => {
    const allowed = files
      .filter((f) => f.type.startsWith("image/"))
      .slice(0, 4);
    if (allowed.length === 0) return;
    allowed.forEach((file) => {
      const reader = new FileReader();
      reader.onload = () => {
        const dataUrl =
          typeof reader.result === "string" ? reader.result : "";
        if (!dataUrl.startsWith("data:image/")) return;
        setPastedImages((prev) => {
          if (prev.length >= 4) return prev;
          return [
            ...prev,
            {
              id: `img-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
              name: file.name || "screenshot.png",
              dataUrl,
            },
          ];
        });
      };
      reader.readAsDataURL(file);
    });
  };

  const uploadPastedImagesToBackend = async (
    images: PastedImageAttachment[],
    worktreePath?: string  
  ): Promise<string[]> => {
    if (images.length === 0) return [];
    const savedPaths: string[] = [];
    for (const img of images) {
      if (img.savedPath) {
        savedPaths.push(img.savedPath);
        continue;
      }
      try {
        const res = await apiFetch(`${BRIDGE_BASE_URL}/api/attachments/save`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            data_url: img.dataUrl,
            filename: img.name,
            worktree_path: worktreePath || undefined,
          }),
        });
        const data = await readJsonRecord(res);
        if (res.ok && data?.["status"] === "ok" && typeof data["path"] === "string") {
          savedPaths.push(data["path"]);
          continue;
        }
      } catch {
        // The caller can retry saving failed attachments.
      }
      savedPaths.push("");
    }
    return savedPaths;
  };

  const normalizeBrowserUrl = (rawInput: string): string => {
    const trimmed = rawInput.trim();
    if (!trimmed) return "https://docs.cloud.google.com/docs?hl=ja";
    if (trimmed.startsWith("http://") || trimmed.startsWith("https://")) {
      return trimmed;
    }
    if (
      trimmed.startsWith("127.0.0.1") ||
      trimmed.startsWith("localhost") ||
      trimmed.startsWith("0.0.0.0")
    ) {
      return `http://${trimmed}`;
    }
    if (
      /^[a-zA-Z0-9-]+(\.[a-zA-Z0-9-]+)+([/?#:]|$)/.test(trimmed) &&
      !trimmed.includes(" ")
    ) {
      return `https://${trimmed}`;
    }
    return `https://www.google.com/search?q=${encodeURIComponent(trimmed)}`;
  };

  const extractBrowserDomain = (rawUrl: string): string => {
    try {
      const parsed = new URL(normalizeBrowserUrl(rawUrl));
      return parsed.host;
    } catch {
      return rawUrl;
    }
  };

  const extractSearchQueryFromUrl = (rawUrl: string): string | null => {
    try {
      const parsed = new URL(normalizeBrowserUrl(rawUrl));
      if (
        parsed.pathname.includes("/search") ||
        parsed.host.includes("duckduckgo.com")
      ) {
        const q = parsed.searchParams.get("q") || parsed.searchParams.get("p");
        if (q && q.trim()) return q.trim();
      }
    } catch {
      // ignore invalid URLs
    }
    return null;
  };

  const applyBrowserCdpState = (
    data: Record<string, unknown> | null,
    opts?: { tabId?: string | undefined; fallbackUrl?: string | undefined; fallbackTitle?: string | undefined; skipHistoryPush?: boolean | undefined }  
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    if (!data) return;

    const resolvedUrl =
      typeof data["url"] === "string" && data["url"].trim()
        ? data["url"].trim()
        : opts?.fallbackUrl || browserActiveUrl;
    const domain = extractBrowserDomain(resolvedUrl);
    const searchQuery = extractSearchQueryFromUrl(resolvedUrl);
    const resolvedTitle =
      typeof data["title"] === "string" &&
      data["title"].trim() &&
      data["title"].trim() !== resolvedUrl
        ? data["title"].trim()
        : opts?.fallbackTitle ||
          (searchQuery ? `${searchQuery} - Web 検索` : domain || "ブラウザ");

    setBrowserActiveUrl(resolvedUrl);
    if (!rightUrlFocused) {
      setRightNavInput(resolvedUrl);
    }

    const targetTabId = opts?.tabId || activeRightTabId;
    setRightTabs((prev) =>
      prev.map((t) => {
        if (t.id !== targetTabId || t.kind !== "browser") return t;
        const prevHist =
          t.history && t.history.length > 0 ? t.history : t.url ? [t.url] : [];
        const prevIdx =
          typeof t.historyIndex === "number"
            ? t.historyIndex
            : Math.max(0, prevHist.length - 1);
        const currentHistUrl = prevHist[prevIdx];
        const shouldPush =
          !opts?.skipHistoryPush &&
          resolvedUrl &&
          currentHistUrl !== resolvedUrl;
        const nextHist = shouldPush
          ? [...prevHist.slice(0, prevIdx + 1), resolvedUrl]
          : prevHist;
        const nextIdx = shouldPush ? nextHist.length - 1 : prevIdx;
        return {
          ...t,
          title: resolvedTitle,
          url: resolvedUrl,
          history: nextHist,
          historyIndex: nextIdx,
        };
      })
    );

    setBrowserHistoryItems((prev) => {
      const filtered = prev.filter((item) => item.url !== resolvedUrl);
      return [
        {
          id: `bh-${Date.now()}`,
          title: resolvedTitle,
          url: resolvedUrl,
          domain,
          visitedAt: "たった今",
        },
        ...filtered.slice(0, 19),
      ];
    });
  };

  const getMeasuredBrowserViewport = () => {
    const el = browserViewportContainerRef.current;
    if (el && el.clientWidth >= 260) {
      return {
        width: Math.round(el.clientWidth),
        height: Math.max(320, Math.round(el.clientHeight)),
      };
    }
    const fallbackW = Math.max(320, Math.round(rightPanelWidth || 520));
    const fallbackH =
      typeof window !== "undefined"
        ? Math.max(420, Math.round(window.innerHeight - 108))
        : 820;
    return { width: fallbackW, height: fallbackH };
  };

  const sendBrowserCdpAction = async (
    payload: Record<string, unknown>,
    opts?: { tabId?: string | undefined; skipHistoryPush?: boolean | undefined }  
  ) => {
    try {
      const vp = getMeasuredBrowserViewport();
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/browser/cdp`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          viewportWidth: vp.width,
          viewportHeight: vp.height,
          ...payload,
        }),
      });
      const data = await readJsonRecord(res);
      if (data) applyBrowserCdpState(data, opts);
    } catch {
      // ignore transient network error
    }
  };

  const postToNativeMultiwebview = (msg: Record<string, unknown>): boolean => {
    try {
      if (
        window.__AGENT_KANBAN_NATIVE_MULTIWEBVIEW__ &&
        window.webkit?.messageHandlers?.agentKanbanNativeBrowser
      ) {
        window.webkit.messageHandlers.agentKanbanNativeBrowser.postMessage(msg);
        return true;
      }
    } catch {
      // ignore
    }
    return false;
  };

  const handlePickedBrowserElementRef = useRef<(payload: Record<string, unknown>) => void>(() => {});
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  handlePickedBrowserElementRef.current = (payload: Record<string, unknown>) => {
    const selector = typeof payload["selector"] === "string" ? payload["selector"] : "element";
    const outerHtml = typeof payload["outerHtml"] === "string" ? payload["outerHtml"] : "";
    const styles = isJsonRecord(payload["computedStyles"]) ? payload["computedStyles"] : {};
    const rect = isJsonRecord(payload["rect"]) ? payload["rect"] : {};
    const styleSummary = Object.entries(styles)
      .slice(0, 10)
      .map(([k, v]) => `${k}: ${typeof v === "string" ? v : ""}`)
      .join("; ");
    const rectW = typeof rect["width"] === "number" ? rect["width"] : 0;
    const rectH = typeof rect["height"] === "number" ? rect["height"] : 0;
    const sizeLabel = rectW && rectH ? ` (${rectW}×${rectH})` : "";
    const snippet = [
      `\`@browser-element:${selector}${sizeLabel}\``,
      styleSummary ? `CSS: \`${styleSummary}\`` : "",
      outerHtml ? `\`\`\`html\n${outerHtml}\n\`\`\`` : "",
    ]
      .filter(Boolean)
      .join("\n");
    setPromptInput((prev) => (prev ? `${prev}\n\n${snippet}\n` : `${snippet}\n`));
    const ctxTag = `browser-element:${selector}`;
    setAttachedContextItems((prev) =>
      prev.includes(ctxTag) ? prev : [...prev, ctxTag]
    );
    const screenshotDataUrl = payload["screenshotDataUrl"];
    if (
      typeof screenshotDataUrl === "string" &&
      screenshotDataUrl.startsWith("data:image/")
    ) {
      setPastedImages((prev) => [
        ...prev.slice(0, 3),
        {
          id: `elem-${Date.now()}`,
          name: `${selector.replace(/[^a-zA-Z0-9_-]+/g, "_").slice(0, 32) || "element"}.jpg`,
          dataUrl: screenshotDataUrl,
        },
      ]);
    }
    setBrowserDesignMode(false);
    setToastMessage(`✓ ${selector} の要素情報を入力欄へ引用しました`);
    window.requestAnimationFrame(() => promptTextareaRef.current?.focus());
  };

  useEffect(() => {
    try {
      browserLiveIframeRef.current?.contentWindow?.postMessage(
        { type: "CHIASMA_SET_DESIGN_MODE", enabled: browserDesignMode },
        "*"
      );
    } catch {
      // ignore cross-origin postMessage errors
    }
    postToNativeMultiwebview({
      action: "setDesignMode",
      enabled: browserDesignMode,
    });
  }, [browserDesignMode]);

  useEffect(() => {
    const onMessage = (ev: MessageEvent) => {
      const data: unknown = ev.data;
      if (isJsonRecord(data) && data["type"] === "CHIASMA_ELEMENT_PICKED") {
        const payload = isJsonRecord(data["payload"]) ? data["payload"] : null;
        if (payload) handlePickedBrowserElementRef.current(payload);
      }
    };
    window.__onChiasmaElementPicked = (payload) => {
      handlePickedBrowserElementRef.current(payload);
    };
    window.addEventListener("message", onMessage);
    return () => {
      window.removeEventListener("message", onMessage);
      delete window.__onChiasmaElementPicked;
    };
  }, []);

  const refreshBrowserProfileInfo = async () => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/browser/profile`);
      const data = await readJsonRecord(res);
      if (data) {
        const opRaw = isJsonRecord(data["onePassword"]) ? data["onePassword"] : {};
        setBrowserProfileInfo({
          isolatedProfilePath: asString(data["isolatedProfilePath"], ".chiasma/browser-profile"),
          extensionsDir: asString(data["extensionsDir"], ".chiasma/browser-profile/extensions"),
          cdpEndpoint: asString(data["cdpEndpoint"], "http://127.0.0.1:9333"),
          chromePid: asNumber(data["chromePid"], 0),
          hostIsolated: data["hostIsolated"] !== false,
          isolationFlags: Array.isArray(data["isolationFlags"])
            ? data["isolationFlags"].filter((f): f is string => typeof f === "string")
            : [
                "WKWebsiteDataStore (専用識別子による完全プロファイル分離)",
                "1Password CLI (`op` Touch ID + TOTP 自動入力)",
                "1Password Universal Autofill (`⌘ \\` ネイティブ入力欄対応)",
                "ホスト Chrome / Safari Cookie 非共有",
              ],
          onePassword: {
            appInstalled: Boolean(opRaw["appInstalled"]),
            cliInstalled: Boolean(opRaw["cliInstalled"]),
            cliPath: asString(opRaw["cliPath"]),
            version: asString(opRaw["version"]),
            universalShortcut: asString(opRaw["universalShortcut"], "⌘ \\"),
          },
          cookies: filterArray(
            data["cookies"],
            (c): c is { name: string; domain: string; path: string; secure: boolean; httpOnly: boolean } =>
              isJsonRecord(c) && typeof c["name"] === "string" && typeof c["domain"] === "string"
          ),
          savedCredentials: filterArray(
            data["savedCredentials"],
            (c): c is { id: string; origin: string; username: string; updatedAt: string } =>
              isJsonRecord(c) && typeof c["id"] === "string" && typeof c["origin"] === "string"
          ),
          extensions: filterArray(
            data["extensions"],
            (e): e is { id: string; name: string; version: string; description: string; path: string; enabled: boolean; source: string } =>
              isJsonRecord(e) && typeof e["id"] === "string" && typeof e["name"] === "string"
          ),
        });
      }
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    void refreshBrowserProfileInfo();
  }, []);

  useEffect(() => {
    if (isSettingsOpen && settingsTab === "browser") {
      void refreshBrowserProfileInfo();
    }
  }, [isSettingsOpen, settingsTab]);

  // Listen for Live DOM <iframe> navigation / title / link click events and Native WKWebView state updates
  useEffect(() => {
    // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
    const processBrowserNavPayload = (d: JsonRecord) => {
      if (d["type"] === "AGENT_KANBAN_BROWSER_NAV") {
        const navUrl = typeof d["url"] === "string" ? d["url"].trim() : "";
        const navTitle = typeof d["title"] === "string" ? d["title"].trim() : "";
        if (!navUrl) return;
        setBrowserRunning(false);
        setBrowserActiveUrl(navUrl);
        if (!rightUrlFocused) {
          setRightNavInput(navUrl);
        }
        const domain = extractBrowserDomain(navUrl);
        const searchQuery = extractSearchQueryFromUrl(navUrl);
        const resolvedTitle =
          navTitle && navTitle !== navUrl
            ? navTitle
            : searchQuery
            ? `${searchQuery} - Web 検索`
            : domain || "ブラウザ";

        setRightTabs((prev) =>
          prev.map((t) =>
            t.id === activeRightTabId && t.kind === "browser"
              ? { ...t, url: navUrl, title: resolvedTitle }
              : t
          )
        );
        setBrowserHistoryItems((prev) => {
          const filtered = prev.filter((item) => item.url !== navUrl);
          return [
            {
              id: `bh-${Date.now()}`,
              title: resolvedTitle,
              url: navUrl,
              domain,
              visitedAt: "たった今",
            },
            ...filtered.slice(0, 19),
          ];
        });
        void refreshBrowserProfileInfo();
      } else if (d["type"] === "AGENT_KANBAN_BROWSER_REQUEST_NAV") {
        const reqUrl = typeof d["url"] === "string" ? d["url"].trim() : "";
        if (!reqUrl) return;
        setBrowserRunning(true);
        setBrowserActiveUrl(reqUrl);
        if (!rightUrlFocused) {
          setRightNavInput(reqUrl);
        }
        setRightTabs((prev) =>
          prev.map((t) => {
            if (t.id !== activeRightTabId || t.kind !== "browser") return t;
            const prevHist =
              t.history && t.history.length > 0
                ? t.history
                : t.url
                ? [t.url]
                : [];
            const prevIdx =
              typeof t.historyIndex === "number"
                ? t.historyIndex
                : Math.max(0, prevHist.length - 1);
            const nextHist = [...prevHist.slice(0, prevIdx + 1), reqUrl];
            return {
              ...t,
              url: reqUrl,
              history: nextHist,
              historyIndex: nextHist.length - 1,
            };
          })
        );
      }
    };

    const handleWindowMessage = (ev: MessageEvent) => {
      const d: unknown = ev.data;
      if (!isJsonRecord(d)) return;
      processBrowserNavPayload(d);
    };

    window.__onNativeBrowserStateUpdate = (state) => {
      if (!state.url) return;
      processBrowserNavPayload({
        type: "AGENT_KANBAN_BROWSER_NAV",
        url: state.url,
        title: state.title || state.url,
      });
    };

    window.addEventListener("message", handleWindowMessage);
    return () => {
      window.removeEventListener("message", handleWindowMessage);
    };
  }, [activeRightTabId, rightUrlFocused]);

  // Sync Native macOS Multiwebview (child WKWebView) bounds & visibility at 120fps when running in Chiasma.app
  const isNativeBrowserModalBlocking =
    isSettingsOpen ||
    Boolean(diffModalState) ||
    commandPaletteOpen ||
    Boolean(confirmDialogState?.open) ||
    Boolean(composerMenuOpen) ||
    Boolean(sideChatMenuOpen) ||
    rightMoreMenuOpen;

  useEffect(() => {
    const activeTabObj = rightTabs.find((t) => t.id === activeRightTabId);
    const isBrowserVisible = Boolean(
      isRightSideOpen &&
        activeTabObj &&
        activeTabObj.kind === "browser" &&
        !isNativeBrowserModalBlocking
    );

    const syncNativeRect = () => {
      const el = browserViewportContainerRef.current;
      if (!isBrowserVisible || !el) {
        postToNativeMultiwebview({
          action: "syncBounds",
          visible: false,
        });
        return;
      }
      const rect = el.getBoundingClientRect();
      if (rect.width >= 200 && rect.height >= 120) {
        postToNativeMultiwebview({
          action: "syncBounds",
          visible: true,
          x: Math.round(rect.left),
          y: Math.round(rect.top),
          width: Math.round(rect.width),
          height: Math.round(rect.height),
          url: activeTabObj?.url || browserActiveUrl,
        });
      }
    };

    syncNativeRect();
    const el = browserViewportContainerRef.current;
    let observer: ResizeObserver | null = null;
    if (el && typeof ResizeObserver !== "undefined") {
      observer = new ResizeObserver(() => {
        syncNativeRect();
      });
      observer.observe(el);
    }
    window.addEventListener("resize", syncNativeRect);
    return () => {
      if (observer) observer.disconnect();
      window.removeEventListener("resize", syncNativeRect);
    };
  }, [
    isRightSideOpen,
    activeRightTabId,
    rightTabs,
    rightPanelWidth,
    rightPanelExpanded,
    browserActiveUrl,
    isSettingsOpen,
    diffModalState,
    commandPaletteOpen,
    confirmDialogState,
    composerMenuOpen,
    sideChatMenuOpen,
    rightMoreMenuOpen,
    isNativeBrowserModalBlocking,
    browserFindOpen,
    browserDeviceToolbar,
  ]);

  const handleClearIsolatedCookies = async (domainFilter?: string  ) => {
    try {
      postToNativeMultiwebview({ action: "clearData" });
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/browser/cookies/clear`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ domain: domainFilter || "" }),
      });
      const data = await readJsonRecord(res);
      if (data && Array.isArray(data["cookies"])) {
        const nextCookies = filterArray(
          data["cookies"],
          (c): c is { name: string; domain: string; path: string; secure: boolean; httpOnly: boolean } =>
            isJsonRecord(c) && typeof c["name"] === "string" && typeof c["domain"] === "string"
        );
        setBrowserProfileInfo((prev) => ({
          ...prev,
          cookies: nextCookies,
        }));
      }
      if (!domainFilter) {
        setBrowserHistoryItems([]);
      }
      setToastMessage(
        domainFilter
          ? `✓ 隔離プロファイル内の Cookie (${domainFilter}) を削除しました`
          : "✓ 隔離プロファイル (.chiasma/browser-profile) の Cookie・キャッシュ・閲覧履歴を消去しました"
      );
    } catch {
      setToastMessage("✓ 閲覧データを消去しました");
    }
  };

  const {
    handleSaveIsolatedCredential,
    handleDeleteIsolatedCredential,
    handleAutofillCredential,
  } = useBrowserVaultActions({
    browserSavePasswords,
    browserActiveUrl,
    newCredOrigin,
    setNewCredOrigin,
    newCredUsername,
    setNewCredUsername,
    newCredPassword,
    setNewCredPassword,
    setBrowserProfileInfo,
    browserLiveIframeRef,
    extractBrowserDomain,
    postToNativeMultiwebview,
    setToastMessage,
  });

  const handleImportChromeExtension = async (
    sourcePath: string,
    extName?: string  
  ) => {
    if (!sourcePath.trim()) return;
    try {
      const res = await apiFetch(
        `${BRIDGE_BASE_URL}/api/browser/extensions/import`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ path: sourcePath.trim() }),
        }
      );
      const data = await readJsonRecord(res);
      if (data?.["status"] === "error") {
        setToastMessage(asString(data["message"], "拡張機能のインポートに失敗しました"));
        return;
      }
      await refreshBrowserProfileInfo();
      setCustomExtPathInput("");
      setToastMessage(
        `✓ 拡張機能「${
          extName || sourcePath
        }」を隔離プロファイル (.chiasma/browser-profile/extensions) へ1方向コピーして有効化しました`
      );
    } catch {
      setToastMessage("拡張機能のインポートに失敗しました");
    }
  };

  const handleBrowserNavigate = async (
    targetUrl?: string  ,
    opts?: {
      tabId?: string | undefined;
      skipHistoryPush?: boolean | undefined;
      titleHint?: string | undefined;
    }  
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    const raw = (targetUrl ?? rightNavInput).trim();
    const url = normalizeBrowserUrl(raw);
    const domain = extractBrowserDomain(url);

    // Check site permission block rule
    const blockedPerm = browserSitePermissions.find(
      (p) =>
        !p.isDefault &&
        p.status === "ブロック" &&
        (url.startsWith(p.site) || domain.includes(extractBrowserDomain(p.site)))
    );
    if (blockedPerm) {
      setToastMessage(
        `⚠ サイト権限設定により ${domain} へのアクセスがブロックされています（設定 > ブラウザ で変更可能）`
      );
      return;
    }

    const searchQuery = extractSearchQueryFromUrl(url);
    const initialTitle =
      opts?.titleHint ||
      (searchQuery ? `${searchQuery} - Web 検索` : domain || "ブラウザ");

    setBrowserActiveUrl(url);
    setRightNavInput(url);
    setRightUrlFocused(false);
    setBrowserRunning(true);
    setBrowserReloadTick((t) => t + 1);

    postToNativeMultiwebview({
      action: "navigate",
      url,
    });

    const targetTabId = opts?.tabId || activeRightTabId;
    setRightTabs((prev) =>
      prev.map((t) => {
        if (t.id !== targetTabId) return t;
        const prevHist =
          t.history && t.history.length > 0
            ? t.history
            : t.url
            ? [t.url]
            : [];
        const prevIdx =
          typeof t.historyIndex === "number"
            ? t.historyIndex
            : Math.max(0, prevHist.length - 1);
        const nextHist = opts?.skipHistoryPush
          ? prevHist
          : [...prevHist.slice(0, prevIdx + 1), url];
        const nextIdx = opts?.skipHistoryPush
          ? prevIdx
          : nextHist.length - 1;
        return {
          ...t,
          kind: "browser",
          url,
          title: initialTitle,
          history: nextHist,
          historyIndex: nextIdx,
        };
      })
    );

    try {
      const vp = getMeasuredBrowserViewport();
      await apiFetch(`${BRIDGE_BASE_URL}/api/browser/navigate`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          url,
          viewportWidth: vp.width,
          viewportHeight: vp.height,
        }),
      });
      if (browserAutoSignIn && domain) {
        const matchedCred = browserProfileInfo.savedCredentials.find(
          (c) => domain.includes(c.origin) || c.origin.includes(domain)
        );
        if (matchedCred) {
          setTimeout(() => {
            void handleAutofillCredential(matchedCred.id, matchedCred.username);
          }, 450);
        }
      }
    } catch {
      // Keep optimistic browser tab state
    }
  };

  const handleBrowserHistoryStep = (delta: -1 | 1) => {
    const activeTabObj = rightTabs.find((t) => t.id === activeRightTabId);
    if (!activeTabObj || activeTabObj.kind !== "browser") {
      return;
    }
    postToNativeMultiwebview({
      action: delta < 0 ? "back" : "forward",
    });
    if (activeTabObj.history && activeTabObj.history.length > 1) {
      const curIdx =
        typeof activeTabObj.historyIndex === "number"
          ? activeTabObj.historyIndex
          : activeTabObj.history.length - 1;
      const nextIdx = curIdx + delta;
      if (nextIdx >= 0 && nextIdx < activeTabObj.history.length) {
        const nextUrl = activeTabObj.history[nextIdx];
        setRightTabs((prev) =>
          prev.map((t) =>
            t.id === activeTabObj.id
              ? { ...t, url: nextUrl, historyIndex: nextIdx }
              : t
          )
        );
        void handleBrowserNavigate(nextUrl, {
          tabId: activeTabObj.id,
          skipHistoryPush: true,
        });
        return;
      }
    }
  };

  // Unified Global Agent Tool & Skill Registry Helpers (Opt-in / Opt-out across all tools, MCP servers, and SKILL.md skills)
  const isCapabilityEnabled = (capId: string): boolean => {
    const found = toolRegistry.find((c) => c.id === capId);
    return found ? found.enabled : true;
  };

  const handleToggleCapability = async (
    capId: string,
    explicitNext?: boolean  
  ) => {
    const cur = isCapabilityEnabled(capId);
    const next = explicitNext !== undefined ? explicitNext : !cur;
    setToolRegistry((prev) =>
      prev.map((item) =>
        item.id === capId ? { ...item, enabled: next } : item
      )
    );
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/tools/toggle`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id: capId, enabled: next }),
      });
      const rData = await readJsonRecord(res);
      if (rData) applyToolRegistryResponse(rData);
    } catch {
      // local state already updated
    }
  };

  const handleRescanCapabilities = async () => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/tools/registry`);
      const rData = await readJsonRecord(res);
      if (rData) applyToolRegistryResponse(rData);
      const entries = rData && Array.isArray(rData["entries"])
        ? filterArray(rData["entries"], isAgentCapabilityItem)
        : toolRegistry;
      const globalCount = entries.filter((e) =>
        (e.source || "").startsWith("global")
      ).length;
      const workspaceCount = entries.filter((e) =>
        (e.source || "").startsWith("workspace")
      ).length;
      setToastMessage(
        `✓ グローバル (~/) & ワークスペースのスキル・MCP設定を再スキャンしました（全 ${entries.length} 件: グローバル ${globalCount} / ワークスペース ${workspaceCount}）`
      );
    } catch {
      setToastMessage("⚠ ツール・スキルの再スキャンに失敗しました");
    }
  };

  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  const handleRegisterCustomCapability = async () => {
    const trimmedName = newCapName.trim();
    if (!trimmedName) {
      setToastMessage("⚠ ツール / スキル名を入力してください");
      return;
    }
    const slug = trimmedName
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, "-")
      .replace(/^-+|-+$/g, "");
    const prefix =
      newCapCategory === "mcp_server"
        ? "mcp"
        : newCapCategory === "agent_skill"
        ? "skill"
        : newCapCategory === "subagent"
        ? "subagent"
        : "tool";
    const id = `${prefix}:${slug || Date.now()}`;
    const toolsList = newCapTools
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    const argsList = newCapMcpArgs
      .split(/\s+/)
      .map((s) => s.trim())
      .filter(Boolean);
    const cmdOrUrl = newCapMcpCommand.trim();
    const isRemoteUrl =
      cmdOrUrl.startsWith("http://") || cmdOrUrl.startsWith("https://");

    const payload = {
      id,
      name: trimmedName,
      category: newCapCategory,
      description:
        newCapDesc.trim() ||
        `${trimmedName} (${newCapCategory}) — 常時利用可能なエージェント拡張ツール`,
      source:
        newCapSource.trim() ||
        (newCapCategory === "mcp_server"
          ? `custom · ${cmdOrUrl || trimmedName}`
          : newCapCategory === "agent_skill"
          ? `workspace · .agents/skills/${slug}/SKILL.md`
          : newCapCategory === "subagent"
          ? `workspace · .claude/agents/${slug}.md`
          : "custom tool"),
      tools: toolsList.length > 0 ? toolsList : [trimmedName],
      mcpServerKey:
        newCapCategory === "mcp_server" ? slug || "custom-mcp" : "",
      mcpCommand: cmdOrUrl,
      mcpUrl: isRemoteUrl ? cmdOrUrl : "",
      mcpArgs: argsList,
      mcpEnv: newCapMcpEnv.trim(),
      skillPath:
        newCapCategory === "agent_skill" || newCapCategory === "subagent"
          ? newCapSource.trim()
          : "",
    };

    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/tools/register`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const rData = await readJsonRecord(res);
      if (rData) applyToolRegistryResponse(rData);
    } catch {
      setToolRegistry((prev) => [
        ...prev,
        {
          ...payload,
          enabled: true,
          defaultEnabled: true,
          removable: true,
        },
      ]);
    }
    setNewCapName("");
    setNewCapDesc("");
    setNewCapSource("");
    setNewCapMcpCommand("");
    setNewCapMcpArgs("");
    setNewCapMcpEnv("");
    setNewCapTools("");
    setNewCapabilityFormOpen(false);
    setToastMessage(
      `✓ 「${trimmedName}」を標準ツールレジストリに登録しました（デフォルト有効）`
    );
  };

  // Spawn a subagent inside its own isolated Git Worktree via POST /api/subagent/spawn
  const handleSpawnSubagentInWorktree = async (params: {
    subagentName: string;
    description: string;
    agent?: AgentKind | undefined;
  }) => {
    const { agent: chosenAgent, modelId, effort } = normalizeModelSelection(
      params.agent ? { agent: params.agent } : {},
      executionConfig.subagent
    );
    const subId = `subagent-${Date.now()}`;
    const subTitle = params.description.slice(0, 32) || params.subagentName;
    const branchSlug = `subagent/${params.subagentName
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, "-")}-${Date.now().toString().slice(-4)}`;
    const taskPrompt = `${params.description} (Subagent: ${params.subagentName})`;

    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/subagent/spawn`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          session_id: subId,
          title: subTitle,
          subagent_name: params.subagentName,
          prompt: taskPrompt,
          agent: chosenAgent,
          base_branch: workspaceInfo.currentBranch || "main",
          model_id: modelId,
          effort,
          approval_mode: approvalMode,
        }),
      });
      const data = await readJsonRecord(res);
      const resolvedBranch =
        data && typeof data["branch"] === "string" ? data["branch"] : branchSlug;
      const resolvedPath =
        data && typeof data["worktree_path"] === "string"
          ? data["worktree_path"]
          : "";
      const newQuick: QuickStandaloneSession = {
        id: subId,
        title: subTitle,
        agent: chosenAgent,
        modelId,
        effort,
        stage: "in_progress",
        status: "running",
        worktreeBranch: resolvedBranch,
        worktreePath: resolvedPath,
        additions: 0,
        deletions: 0,
        summary: `サブエージェント (${params.subagentName}) を独立Worktree (${resolvedBranch}) で実行中`,
        updatedAtRank: Date.now(),
        createdAtRank: Date.now(),
        dateGroup: "今日",
        pulseDigest: {
          conclusionLines: [
            `Subagent: ${params.subagentName} (${AGENT_LABELS[chosenAgent].name})`,
            `実行環境: 隔離 Git Worktree (${resolvedBranch})`,
            `タスク: ${params.description}`,
          ],
          blockerReason: "サブエージェントWorktree自走中",
          options: [],
        },
        sessionLogs: [
          {
            id: `${subId}-tc-init`,
            role: "tool",
            timestamp: "",
            toolCommand: `Subagent:${params.subagentName} (${resolvedBranch})`,
            content: "",
          },
        ],
      };
      setQuickSessions((prev) => [newQuick, ...prev]);
      setSelectedQuickId(subId);
      setSelectedSubItemId(null);
      setCenterMode("focus_card");
      setIsSettingsOpen(false);
      setToastMessage(
        `✓ サブエージェント「${params.subagentName}」を隔離Worktree (${resolvedBranch}) で起動しました`
      );
      void pollSessionStreamUntilExit(
        subId,
        subTitle,
        resolvedBranch,
        resolvedPath,
        undefined,
        chosenAgent
      );
    } catch {
      setToastMessage("⚠ サブエージェントのWorktree起動に失敗しました");
    }
  };

  const handleRemoveCustomCapability = async (capId: string, capName: string) => {
    setToolRegistry((prev) => prev.filter((item) => item.id !== capId));
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/tools/remove`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id: capId }),
      });
      const rData = await readJsonRecord(res);
      if (rData) applyToolRegistryResponse(rData);
    } catch {
      // local state already updated
    }
    setToastMessage(`✓ 「${capName}」をレジストリから削除しました`);
  };

  const agentSkillComputerUse = isCapabilityEnabled("computer_use");
  const setAgentSkillComputerUse = (
    updater: boolean | ((prev: boolean) => boolean)
  ) => {
    const next =
      typeof updater === "function" ? updater(agentSkillComputerUse) : updater;
    void handleToggleCapability("computer_use", next);
  };

  const openOrActivateRightTab = (
    kind: RightDockTab["kind"],
    opts?: {
      title?: string | undefined;
      url?: string | undefined;
      filePath?: string | undefined;
      forceNew?: boolean | undefined;
    }  
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    setIsRightSideOpen(true);
    setOtherToolsMenuOpen(false);
    setRightMoreMenuOpen(false);
    setRightUrlFocused(false);

    const targetBrowserUrl = opts?.url
      ? normalizeBrowserUrl(opts.url)
      : browserActiveUrl;

    const defaultTitles: Record<typeof kind, string> = {
      new_tab: "新しいタブ",
      browser: opts?.title || extractBrowserDomain(targetBrowserUrl),
      changes: "変更",
      terminal: workspaceInfo.repoName || "ターミナル",
      files: opts?.filePath
        ? opts.filePath.split("/").pop() || "ファイル"
        : "ファイル",
      side_chat: "サイドチャット",
      subagents: "サブエージェント",
      page: "新しいページ",
    };

    let targetTabId: string;
    const existing = !opts?.forceNew
      ? rightTabs.find((t) => t.kind === kind)
      : undefined;

    if (existing) {
      targetTabId = existing.id;
      setActiveRightTabId(existing.id);
      if (opts?.url || opts?.filePath || opts?.title) {
        setRightTabs((prev) =>
          prev.map((t) =>
            t.id === existing.id
              ? {
                  ...t,
                  title: opts.title ?? t.title,
                  url: opts.url ? targetBrowserUrl : t.url,
                  filePath: opts.filePath ?? t.filePath,
                }
              : t
          )
        );
      }
    } else {
      const activeTabObj = rightTabs.find((t) => t.id === activeRightTabId);
      if (
        activeTabObj &&
        activeTabObj.kind === "new_tab" &&
        kind !== "new_tab" &&
        !opts?.forceNew
      ) {
        targetTabId = activeTabObj.id;
        setRightTabs((prev) =>
          // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
          prev.map((t) =>
            t.id === activeTabObj.id
              ? {
                  ...t,
                  kind,
                  title: opts?.title || defaultTitles[kind],
                  url: kind === "browser" ? targetBrowserUrl : opts?.url,
                  history: kind === "browser" ? [targetBrowserUrl] : undefined,
                  historyIndex: kind === "browser" ? 0 : undefined,
                  filePath: opts?.filePath,
                  pageMarkdown:
                    kind === "page"
                      ? `# ${
                          activeQuickSession?.title ||
                          focusedSubItem?.title ||
                          workspaceInfo.repoName
                        } 作業ノート\n\n- Worktree: \`${currentWorktreeBranch}\`\n- 検証・設計メモをここに記述し、チャットや成果物へ添付できます。\n`
                      : undefined,
                }
              : t
          )
        );
      } else {
        const newId = `rtab-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
        targetTabId = newId;
        // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
        setRightTabs((prev) => [
          ...prev,
          {
            id: newId,
            kind,
            title: opts?.title || defaultTitles[kind],
            url: kind === "browser" ? targetBrowserUrl : opts?.url,
            history: kind === "browser" ? [targetBrowserUrl] : undefined,
            historyIndex: kind === "browser" ? 0 : undefined,
            filePath: opts?.filePath,
            pageMarkdown:
              kind === "page"
                ? `# ${
                    activeQuickSession?.title ||
                    focusedSubItem?.title ||
                    workspaceInfo.repoName
                  } 作業ノート\n\n- Worktree: \`${currentWorktreeBranch}\`\n- 検証・設計メモをここに記述し、チャットや成果物へ添付できます。\n`
                : undefined,
          },
        ]);
        setActiveRightTabId(newId);
      }
    }

    if (kind === "browser") {
      void handleBrowserNavigate(targetBrowserUrl, {
        tabId: targetTabId,
        titleHint: opts?.title,
      });
    } else if (kind === "changes") {
      void handleLoadRightChangesDiff();
    } else if (kind === "files") {
      void handleLoadRightChangesDiff();
      if (opts?.filePath) {
        handleLoadRightFile(opts.filePath);
      } else {
        setSelectedRightFile("");
        setSelectedRightFileContent("");
      }
    }
  };

  const openLink = useLinkRouting({
    browserOpenWebIn,
    browserOpenLocalIn,
    openInAppBrowser: (url) => openOrActivateRightTab("browser", { url }),
    notify: setToastMessage,
  });

  const handleOpenInDefaultBrowser = useCallback(
    (url: string) => {
      openLink(url, { target: "external" });
    },
    [openLink]
  );

  // Return real persisted and streamed session logs (zero fake/mock logs)
  const getLogsForSession = (
    _sessionId: string,
    _title: string,
    _branch: string,
    _digest: PulseDigest,
    existing?: SessionLogEntry[]  
  ): SessionLogEntry[] => {
    return existing ?? [];
  };

  // Append a conversation turn and persist it into the target session's sessionLogs
  const appendSessionTurn = (
    sessionId: string,
    userText: string,
    _agent: AgentKind,
    replyText: string,
    toolCmd?: string  ,
    quoteContext?: string  ,
    images?: ChatImageAttachment[]  ,
    queuedTurn?: SessionLogEntry["queuedTurn"]
  ) => {
    const nowEntries: SessionLogEntry[] = [
      {
        id: `${sessionId}-u-${Date.now()}`,
        role: "user",
        timestamp: quoteContext ?? "",
        content: userText,
        queuedTurn,
        ...(images && images.length > 0 ? { images } : {}),
      },
    ];
    if (toolCmd) {
      nowEntries.push({
        id: `${sessionId}-t-${Date.now() + 1}`,
        role: "tool",
        timestamp: "",
        toolCommand: toolCmd,
        content: "",
      });
    }
    if (replyText) {
      nowEntries.push({
        id: `${sessionId}-a-${Date.now() + 2}`,
        role: "assistant",
        timestamp: "",
        content: replyText,
      });
    }

    // Persist directly on QuickSession or EpicSubItem if found
    const resetAt = Date.now();
    setQuickSessions((prev) =>
      prev.map((qs) =>
        qs.id === sessionId
          ? {
              ...qs,
              updatedAtRank: resetAt,
              autoResumeState: resetAutoResumeProgress(qs.autoResumeState, resetAt),
              sessionLogs: [...(qs.sessionLogs ?? []), ...nowEntries],
            }
          : qs
      )
    );
    setEpics((prev) =>
      prev.map((ep) => {
        if (!ep.items.some((it) => it.id === sessionId)) return ep;
        return {
          ...ep,
          updatedAtRank: resetAt,
          items: ep.items.map((it) =>
            it.id === sessionId
              ? {
                  ...it,
                  updatedAtRank: resetAt,
                  autoResumeState: resetAutoResumeProgress(it.autoResumeState, resetAt),
                  sessionLogs: [...(it.sessionLogs ?? []), ...nowEntries],
                }
              : it
          ),
        };
      })
    );
    setAutoResumeTrackers((prev) => {
      const existing = prev[sessionId];
      if (!existing) return prev;
      const next = resetAutoResumeProgress(existing, resetAt);
      return next ? { ...prev, [sessionId]: next } : prev;
    });
    return nowEntries[0]?.id ?? "";
  };

  // Provision a real Git Worktree via the Rust backend and sync diff stats / files
  const syncWorktreeWithBackend = async (
    cardId: string,
    title: string,
    epicId?: string,
    worktreePath?: string
  ) => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/ensure`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          card_id: cardId,
          title,
          base_branch: workspaceInfo.currentBranch || "main",
          worktree_path: worktreePath || undefined,
        }),
      });
      const data = await readJsonRecord(res);
      if (!data || data["status"] !== "ok") return;

      const branchName: string = asString(data["branch"], `feat/${cardId}`);
      const wtPath: string = asString(data["worktree_path"], workspaceInfo.repoPath || "");
      const additions = asNumber(data["additions"], 0);
      const deletions = asNumber(data["deletions"], 0);
      const modFiles: string[] = Array.isArray(data["modified_files"])
        ? data["modified_files"].filter((f): f is string => typeof f === "string")
        : [];
      const hasConflicts = Boolean(data["has_conflicts"]);

      if (epicId) {
        setEpics((prev) =>
          prev.map((ep) => {
            if (ep.id !== epicId) return ep;
            const updatedItems = ep.items.map((it) =>
              it.id === cardId
                ? {
                    ...releaseSubItemManualCompletion(it),
                    worktreeBranch: branchName,
                    worktreePath: wtPath,
                    additions,
                    deletions,
                    modifiedFiles: modFiles,
                    health: hasConflicts ? ("draft_conflict" as const) : it.health,
                  }
                : it
            );
            const changeEntry: ChangePrItem = {
              id: `chg-${cardId}`,
              title,
              repoAndPr: `${workspaceInfo.repoName} (${branchName})`,
              additions,
              deletions,
              ciStatus: hasConflicts ? "failed" : "draft",
              ciStatusLabel: hasConflicts ? "コンフリクトあり" : "Worktree稼働中",
              actionButtonLabel: "レビュー準備完了にする",
            };
            const existingChanges = ep.changes.filter(
              (c) => c.id !== `chg-${cardId}`
            );
            const fileArtifacts: ArtifactItem[] = modFiles.map((f) => ({
              id: `art-${cardId}-${f}`,
              title: f,
              kind: "code",
              badge: branchName,
            }));
            const otherArtifacts = ep.artifacts.filter(
              (a) => !a.id.startsWith(`art-${cardId}-`)
            );

            return {
              ...ep,
              items: updatedItems,
              changes: [changeEntry, ...existingChanges],
              artifacts: [...fileArtifacts, ...otherArtifacts],
            };
          })
        );
      } else {
        setQuickSessions((prev) =>
          prev.map((qs) =>
            qs.id === cardId
              ? {
                  ...releaseQuickManualCompletion(qs),
                  worktreeBranch: branchName,
                  worktreePath: wtPath,
                  additions,
                  deletions,
                  modifiedFiles: modFiles,
                }
              : qs
          )
        );
      }
    } catch {
      // Backend offline fallback
    }
  };

  const {
    activeProject,
    activeSpace,
    spaceProjects,
    archivedProjects,
    otherRunningProjects,
    fetchProjectsPayload,
    handleSwitchRepository,
    handleSwitchProject,
    handleSwitchSpace,
    handleCreateSpace,
    handleUpdateSpace,
    handleDeleteSpace,
    handleCreateProject,
    handlePickNativeFolderForCreate,
    handleUpdateProject,
    handlePickFolderForProject,
    handleArchiveProject,
    handleRestoreProject,
    handlePermanentDeleteProject,
    handleUpsertProjectKnowledge,
    handleRemoveProjectKnowledge,
    handleGraduateEpicBoardToProject,
    handleOpenProjectArchives,
    handleQuickSessionInProject,
  } = useProjectsAndSpaces({
    stateLoaded,
    workspaceRestoreStatus,
    setWorkspaceRestoreStatus,
    projectsPayload,
    setProjectsPayload,
    isSwitchingRepoRef,
    expectedRestoreRepoRef,
    pendingPostSwitchModeRef,
    suppressNextDirtyMarkRef,
    restoredHarnessLessonsRef,
    enqueueWorkspaceSaveNowRef,
    flushWorkspaceSaveNow: () => workspaceSaveQueue.flushNow(),
    flushGlobalSettingsNow,
    setToastMessage,
    setToastAction,
    setConfirmDialogState,
    setCustomRepoPathInput,
    setExpandedProjectIds,
    setSelectedSessionRepoPath,
    setWorkspaceInfo,
    setSelectedQuickId,
    setSelectedSubItemId,
    setCenterMode,
    setSpaceAddOpen,
    setSpaceAddName,
    setProjectCreateBusy,
    setProjectCreateOpen,
    setArchiveTargetProjectId,
    setArchiveDrawerOpen,
    setArchiveTargetCapsules,
    setArchiveTargetLoading,
    resetRepoScopedState,
    retryWorkspaceRestore,
    resolvePendingLocalWorkspaceState,
    applyWorkspaceStatePayload,
    handleCreateNewQuickSession: () => handleCreateNewQuickSession(),
  });

  // #48: an explicitly chosen repo survives project switches; fall back to the project's own repos.
  const effectiveSessionRepoPath = resolveProjectSessionRepoPath(activeProject, selectedSessionRepoPath);

  const activeSessionRepoPath = useMemo(() => {
    const target =
      activeQuickSession ??
      (centerMode === "focus_card" ? focusedSubItem : undefined);
    return (
      resolveRunTargetRepoPath({
        sessionRepoPath: target?.repoPath,
        sessionWorktreePath: target?.worktreePath,
        isExistingSession: Boolean(target),
        fallbackRepoPath: effectiveSessionRepoPath || workspaceInfo.repoPath,
      }) || workspaceInfo.repoPath
    );
  }, [
    activeQuickSession,
    centerMode,
    focusedSubItem,
    workspaceInfo.repoPath,
    effectiveSessionRepoPath,
  ]);
  // Synchronize GitHub Issues & PRs via /api/github/sync and merge into active Epic
  // GitHub sync, Worktree sync, Harness² verify, Self-Heal, and PPC handlers are extracted into src/hooks/useHarnessAndGitHub.ts (mounted below).

  const updateStandardSelection = (modelId: string, effort?: ReasoningEffort  ) => {
    const prev = executionSettingsRef.current.executionConfig;
    updateExecutionSettings({
      ...prev,
      standard: normalizeModelSelection({
        modelId,
        effort: effort ?? prev.standard.effort,
      }, prev.standard),
    });
  };

  const selectStandardModelFromComposer = (modelId: string, effort?: ReasoningEffort) => {
    const prev = executionSettingsRef.current.executionConfig;
    updateExecutionSettings(
      {
        ...prev,
        mode: "standard",
        standard: normalizeModelSelection(
          {
            modelId,
            effort: effort ?? prev.standard.effort,
          },
          prev.standard
        ),
      },
      executionSettingsRef.current.goalMode
    );
  };

  const prepareModelRetry = (prompt?: SessionLogEntry  ) => {
    if (prompt && !promptInput.trim() && pastedImages.length === 0) {
      const context = prompt.content.match(/\[添付コンテキスト: ([^\]]+)\]\s*/);
      setPromptInput(prompt.content.replace(/^\[(プランのみ|要確認モード)\]\s*/, "").replace(/\[添付コンテキスト: [^\]]+\]\s*/, ""));
      setAttachedContextItems(context?.[1] ? context[1].split(", ").filter((tag) => !tag.startsWith("image:")) : []);
      setPastedImages((prompt.images || []).map((image) => ({
        ...image,
        dataUrl: image.dataUrl || (image.savedPath ? withAuthUrl(`${BRIDGE_BASE_URL}/api/attachments/file?path=${encodeURIComponent(image.savedPath)}`) : ""),
      })));
    }
    setComposerMenuOpen("model");
  };

  const handleExecutionModeChange = (mode: ExecutionMode) => {
    const current = executionSettingsRef.current.executionConfig;
    if (current.mode === mode) return;
    updateExecutionSettings({ ...current, mode }, mode === "standard" && executionSettingsRef.current.goalMode);
  };

  const updateExecutionRoleSelection = (
    role: ExecutionRoleTarget,
    modelId?: string  ,
    effort?: ReasoningEffort  
  ) => {
    const prev = executionSettingsRef.current.executionConfig;
    const current = role === "subagent" ? prev.subagent : prev.orchestrator.planner;
    const selection = normalizeModelSelection(
      modelId !== undefined
        ? { modelId, effort: effort ?? current.effort }
        : { effort: effort ?? current.effort },
      current
    );
    updateExecutionSettings(
      role === "subagent"
        ? { ...prev, subagent: selection }
        : { ...prev, orchestrator: { planner: selection } }
    );
  };

  // Settings screen: updates only the new-session default, never a session's own entry.
  const updateDefaultStandardSelection = (modelId: string, effort?: ReasoningEffort) => {
    const prev = globalExecutionSettingsRef.current.executionConfig;
    updateGlobalExecutionSettings({
      ...prev,
      standard: normalizeModelSelection(
        { modelId, effort: effort ?? prev.standard.effort },
        prev.standard
      ),
    });
  };

  const updateDefaultRoleSelection = (
    role: ExecutionRoleTarget,
    modelId?: string,
    effort?: ReasoningEffort
  ) => {
    const prev = globalExecutionSettingsRef.current.executionConfig;
    const current = role === "subagent" ? prev.subagent : prev.orchestrator.planner;
    const selection = normalizeModelSelection(
      modelId !== undefined
        ? { modelId, effort: effort ?? current.effort }
        : { effort: effort ?? current.effort },
      current
    );
    updateGlobalExecutionSettings(
      role === "subagent"
        ? { ...prev, subagent: selection }
        : { ...prev, orchestrator: { planner: selection } }
    );
  };

  const renderCodexModelEffortPopover = (params: {
    currentModelId: string;
    currentEffort: ReasoningEffort;
    fallbackAgent?: AgentKind | undefined;
    onSelectModel: (modelId: string, effort?: ReasoningEffort) => void;
    onSelectEffort: (effort: ReasoningEffort) => void;
    onClose: () => void;
    onOpenUsageSettings?: (() => void) | undefined;
    extraStyle?: React.CSSProperties | undefined;
    executionConfig?: ExecutionConfig | undefined;
    onChangeExecutionMode?: ((mode: ExecutionMode) => void) | undefined;
    onSelectExecutionRoleModel?: ((
      role: ExecutionRoleTarget,
      modelId: string
    ) => void) | undefined;
    onSelectExecutionRoleEffort?: ((
      role: ExecutionRoleTarget,
      effort: ReasoningEffort
    ) => void) | undefined;
  }) => (
    <ModelEffortPopover
      providerStatuses={providerStatuses}
      onRefreshProviders={() => refreshProviderStatuses(true)}
      onClearCooldown={handleClearProviderCooldown}
      onSelectCustomModelId={(customId, agentHint) => {
        const spec = registerCustomModelId(customId, agentHint);
        if (!spec) return;
        setCustomModelIds((prev) =>
          prev.includes(spec.id) ? prev : [...prev, spec.id]
        );
        setModelCatalogSyncVersion((version) => version + 1);
        params.onSelectModel(spec.id, spec.defaultEffort);
      }}
      onOpenUsageSettings={() => {
        params.onClose();
        setSettingsTab("agents");
        setIsSettingsOpen(true);
      }}
      onRequestCliUpdate={() => {
        params.onClose();
        setSettingsTab("agents");
        setIsSettingsOpen(true);
      }}
      {...params}
    />
  );

  const autoSummarizeTimersRef = useRef<Map<string, number>>(new Map());

  // Summarize session titles and state using the lightweight model (including initial naming when enabled).
  const summarizeSessionWithLightweightModel = async (params: {
    sessionId: string;
    epicId?: string | undefined;
    mode: "init" | "turn_complete" | "compress";
    prompt: string;
    recentLogs?: string | undefined;
    branch?: string | undefined;
    additions?: number | undefined;
    deletions?: number | undefined;
    finalStatus?: string | undefined;
    useLiveLlm?: boolean | undefined;
    updateEpicTitle?: boolean | undefined;
    provisionalTitle?: string | undefined;
  }): Promise<{
    title: string;
    branchSlug: string;
    summaryLine: string;
    summarizedBy: string;
    conclusionLines: string[];
    needsHuman: boolean;
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  } | null> => {
    if (!autoLightweightSummarize && params.mode === "init") return null;
    try {
      const requestedAt = Date.now();
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/session/summarize`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          mode: params.mode,
          use_live_llm: params.useLiveLlm ?? true,
          prompt: params.prompt,
          recent_logs: params.recentLogs || "",
          branch: params.branch || "",
          additions: params.additions ?? 0,
          deletions: params.deletions ?? 0,
          final_status: params.finalStatus ?? "",
          model_id: lightweightModelId,
          effort: lightweightEffort,
        }),
      });
      const data = await readJsonRecord(res);
      if (!data || data["status"] !== "ok") return null;

      const nextTitle: string = asString(data["title"], params.prompt.slice(0, 24));
      const nextBranch: string = asString(data["branch_slug"], params.branch || "feat/task");
      const nextSummaryLine: string = asString(data["summary_line"], nextTitle);
      const summarizedBy: string = asString(data["summarized_by"], "ローカル");
      const nextLines: string[] = Array.isArray(data["conclusion_lines"])
        ? data["conclusion_lines"].filter((l): l is string => typeof l === "string")
        : [nextSummaryLine];
      const blockerText = asString(data["blocker"], "");
      const nextActionText = asString(data["next_action"], "");
      const questionText = asString(data["question"], "");
      const rawNeedsHuman =
        typeof data["needs_human"] === "boolean" ? data["needs_human"] : undefined;
      const needsHuman = rawNeedsHuman === true || data["state"] === "needs_decision";
      const nextBlocker = questionText ? `返答待ち: ${questionText}` : blockerText;

      if (params.epicId) {
        setEpics((prev) =>
          prev.map((ep) => {
            if (ep.id !== params.epicId) return ep;
            const nextName = resolveLightweightEpicName({
              currentName: ep.name,
              nextTitle,
              updateEpicTitle: params.updateEpicTitle,
              provisionalTitle: params.provisionalTitle,
            });
            const nextItems = ep.items.map((it) => {
              if (it.id !== params.sessionId) return it;
              const resolvedTitle = resolveLightweightSessionTitle({
                mode: params.mode,
                currentTitle: it.title,
                nextTitle,
                provisionalTitle: params.provisionalTitle,
                hasLinkedIssue: Boolean(it.issueNumber),
              });
              if (params.mode === "init") {
                return {
                  ...it,
                  title: resolvedTitle,
                  pulseDigest: { ...it.pulseDigest, conclusionLines: nextLines, summarizedBy },
                };
              }
              return applyTurnSummaryToSession(
                { ...it, title: resolvedTitle },
                {
                  summaryLine: nextSummaryLine,
                  conclusionLines: nextLines,
                  summarizedBy,
                  blockerReason: nextBlocker,
                  nextActionText,
                  needsHuman: rawNeedsHuman,
                  finalStatus: params.finalStatus,
                  requestedAt,
                  managedStatus: resolveManagedStatusForSession(it.id, managedRunStates),
                }
              );
            });
            const nextEpic = {
              ...ep,
              name: nextName,
              stage: computeEpicStageFromItems(nextItems),
              items: nextItems,
            };
            return {
              ...nextEpic,
              mentalContextSnapshot: {
                ...nextEpic.mentalContextSnapshot,
                remainingSummary: summarizeEpicStatuses(nextEpic).remainingSummary,
                lastUpdated: "たった今",
              },
            };
          })
        );
      } else {
        setQuickSessions((prev) =>
          prev.map((qs) => {
            if (qs.id !== params.sessionId) return qs;
            const resolvedTitle = resolveLightweightSessionTitle({
              mode: params.mode,
              currentTitle: qs.title,
              nextTitle,
              provisionalTitle: params.provisionalTitle,
              hasLinkedIssue: Boolean(qs.issueNumber),
            });
            if (params.mode === "init") {
              return {
                ...qs,
                title: resolvedTitle,
                pulseDigest: { ...qs.pulseDigest, conclusionLines: nextLines, summarizedBy },
              };
            }
            return applyTurnSummaryToSession(
              { ...qs, title: resolvedTitle },
              {
                summaryLine: nextSummaryLine,
                conclusionLines: nextLines,
                summarizedBy,
                blockerReason: nextBlocker,
                needsHuman: rawNeedsHuman,
                finalStatus: params.finalStatus,
                requestedAt,
                managedStatus: resolveManagedStatusForSession(qs.id, managedRunStates),
              }
            );
          })
        );
      }

      return {
        title: nextTitle,
        branchSlug: nextBranch,
        summaryLine: nextSummaryLine,
        summarizedBy,
        conclusionLines: nextLines,
        needsHuman,
      };
    } catch {
      return null;
    }
  };

  // Interactive Permission Approval Handler for `ask_permission` (都度確認) mode + Harness² Permissions Evolution
  const handleRespondInteractiveApproval = async (params: {
    sessionId: string;
    epicId?: string | undefined;
    requestId: string;
    commandOrTool: string;
    approved: boolean;
    persistRuleToHarness?: boolean | undefined;
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  }) => {
    let backendApproveErr: string | null = null;
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/session/approval`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          session_id: params.sessionId,
          request_id: params.requestId,
          approved: params.approved,
          persist_rule_to_harness: Boolean(params.persistRuleToHarness),
          command_or_tool: params.commandOrTool,
        }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || data?.["status"] === "error") {
        backendApproveErr =
          asString(data?.["error"] ?? data?.["message"], `HTTP ${res.status}`);
      }
    } catch (err) {
      backendApproveErr =
        err instanceof Error ? err.message : "承認APIへの送信に失敗しました";
    }

    if (backendApproveErr) {
      setToastMessage(`承認応答エラー: ${backendApproveErr}`);
      return;
    }

    if (params.persistRuleToHarness && params.approved) {
      void recordHarnessReflection(
        "permissions",
        "interactive_approval",
        `都度確認承認から恒久ルール化: ${params.commandOrTool}`,
        `Worktree内の \`${params.commandOrTool}\` 操作は自動承認境界 (Allowlist) として許可する`
      );
    }

    const resolvedState: "approved" | "approved_always" | "denied" =
      !params.approved
        ? "denied"
        : params.persistRuleToHarness
        ? "approved_always"
        : "approved";

    const logEntry: SessionLogEntry = {
      id: `${params.sessionId}-appr-${Date.now()}`,
      role: "tool",
      timestamp: "",
      toolCommand: params.approved
        ? `[Permission Approved${
            params.persistRuleToHarness ? " + Harness² Allowlist登録" : ""
          }] ${params.commandOrTool}`
        : `[Permission Denied] ${params.commandOrTool}`,
      content: "",
    };

    if (params.epicId) {
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id === params.epicId
            ? {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === params.sessionId
                    ? {
                        ...it,
                        health: params.approved
                          ? "running_in_worktree"
                          : "needs_decision",
                        stateSummary: params.approved
                          ? "承認済み・実行中"
                          : "コマンド実行を拒否",
                        pendingApproval: it.pendingApproval
                          ? { ...it.pendingApproval, resolved: resolvedState }
                          : undefined,
                        pulseDigest: {
                          ...it.pulseDigest,
                          blockerReason: params.approved
                            ? "承認済み・実行中"
                            : "ユーザーにより実行拒否",
                        },
                        sessionLogs: [...(it.sessionLogs ?? []), logEntry],
                      }
                    : it
                ),
              }
            : ep
        )
      );
    } else {
      setQuickSessions((prev) =>
        prev.map((qs) =>
          qs.id === params.sessionId
            ? {
                ...qs,
                status: params.approved ? "running" : "needs_decision",
                summary: params.approved
                  ? "承認済み・実行中"
                  : "コマンド実行を拒否",
                pendingApproval: qs.pendingApproval
                  ? { ...qs.pendingApproval, resolved: resolvedState }
                  : undefined,
                pulseDigest: {
                  ...qs.pulseDigest,
                  blockerReason: params.approved
                    ? "承認済み・実行中"
                    : "ユーザーにより実行拒否",
                },
                sessionLogs: [...(qs.sessionLogs ?? []), logEntry],
              }
            : qs
        )
      );
    }

    setToastMessage(
      params.approved
        ? params.persistRuleToHarness
          ? `✓ 「${params.commandOrTool}」を承認し、Harness² Permissions に恒久ルールとして追加しました`
          : `✓ 「${params.commandOrTool}」の実行を承認しました`
        : `⚠ 「${params.commandOrTool}」の実行を拒否しました`
    );
  };

  // Run an actual CLI agent session on the Rust backend with model_id, effort, approval_mode, and Harness² closed-loop streaming
  const recordQueuedTurnBusy = (busy: {
    sessionId: string;
    epicId?: string | undefined;
    turnId: string;
    requeue?: NonNullable<SessionLogEntry["queuedTurn"]> | undefined;
    reason?: ReturnType<typeof parseBusyReason>;
    message?: string | undefined;
  }) => {
    const { sessionId, epicId, turnId, requeue } = busy;
    if (requeue) {
      const restore = (logs: SessionLogEntry[] | undefined) => restoreQueuedTurnEntry(logs, turnId, requeue);
      if (epicId) {
        setEpics((prev) => prev.map((ep) => ep.id !== epicId ? ep : {
          ...ep,
          items: ep.items.map((it) => it.id === sessionId ? { ...it, sessionLogs: restore(it.sessionLogs) } : it),
        }));
      } else {
        setQuickSessions((prev) => prev.map((qs) => qs.id === sessionId ? { ...qs, sessionLogs: restore(qs.sessionLogs) } : qs));
      }
    }
    dispatchTurn(sessionId, { type: "busy", turnId, now: Date.now(), reason: busy.reason, message: busy.message });
  };

  const runAgentSessionOnBackend = async (
    sessionId: string,
    title: string,
    agent: AgentKind,
    prompt: string,
    epicId?: string  ,
    modelOverride?: { modelId: string; effort: ReasoningEffort }  ,
    runOptions?: {
      worktreeMode?: "worktree" | "current_branch" | "isolated_worktree" | undefined;
      imagePaths?: string[] | undefined;
      turnId?: string | undefined;
      includeHandoff?: boolean | undefined;
      freshSession?: boolean | undefined;
      queuedTurn?: SessionLogEntry["queuedTurn"] | undefined;
      issueNumber?: number | undefined;
      targetRepoPath?: string | undefined;
      /** 即時送信で送信待ちから外した後に busy で断られたら、送信待ちへ戻す。 */
      requeueOnBusy?: boolean | undefined;
    }  
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    const turnId = runOptions?.turnId;
    const queued = runOptions?.queuedTurn;
    // Commit the dequeue together with its first execution (or failure) log,
    // replacing any superseded turn_failed entries on the same turn.
    const addRunLog = (logs: SessionLogEntry[] = [], entry: SessionLogEntry) =>
      applyDirectRunLogEntry(logs, entry, turnId);
    const appendSessionFailure = (errMsg: string) => {
      const failEntry: SessionLogEntry = {
        id: `${sessionId}-fail-${Date.now()}`,
        turnId: runOptions?.turnId,
        role: "assistant",
        timestamp: "",
        content: errMsg,
        eventKind: "turn_failed",
        isError: true,
      };
      if (epicId) {
        setEpics((prev) =>
          prev.map((ep) =>
            ep.id === epicId
              ? {
                  ...ep,
                  items: ep.items.map((it) =>
                    it.id === sessionId
                      ? {
                          ...it,
                          health: "needs_decision",
                          stateSummary: `起動失敗: ${errMsg.slice(0, 48)}`,
                          pulseDigest: {
                            ...it.pulseDigest,
                            blockerReason: "起動エラー",
                          },
                          sessionLogs: addRunLog(it.sessionLogs, failEntry),
                        }
                      : it
                  ),
                }
              : ep
          )
        );
      } else {
        setQuickSessions((prev) =>
          prev.map((qs) =>
            qs.id === sessionId
              ? {
                  ...qs,
                  status: "needs_decision",
                  summary: `起動失敗: ${errMsg.slice(0, 48)}`,
                  pulseDigest: {
                    ...qs.pulseDigest,
                    blockerReason: "起動エラー",
                  },
                  sessionLogs: addRunLog(qs.sessionLogs, failEntry),
                }
              : qs
          )
        );
      }
      dispatchTurn(sessionId, { type: "clear" });
      setToastMessage(`エージェント起動失敗: ${errMsg}`);
      const errKind = describeExecutionError(errMsg).kind;
      if (errKind === "rate_limit" || errKind === "quota" || errKind === "overloaded") {
        void refreshProviderStatuses(false);
      }
    };

    if (stopRequestedSessionsRef.current.has(sessionId)) return;
    const runEpoch = repoEpochRef.current;
    const launch = Symbol(sessionId);
    let handedOffToPoller = false;
    let busyHeld = false;
    directTurnsInFlight.current.set(sessionId, launch);
    activePollingSessionsRef.current.add(sessionId);
    if (turnId) dispatchTurn(sessionId, { type: "start", turnId, now: Date.now() });
    try {
      const existingSub = epicId
        ? epics.find((e) => e.id === epicId)?.items.find((i) => i.id === sessionId)
        : undefined;
      const existingQuick = !epicId
        ? quickSessions.find((q) => q.id === sessionId)
        : undefined;
      const rawWtMode =
        runOptions?.worktreeMode ??
        existingSub?.worktreeMode ??
        existingQuick?.worktreeMode ??
        draftSessionConfig.worktreeMode;
      const normalizedWorktreeMode =
        rawWtMode === "current_branch" ? "current_branch" : "worktree";
      const existingSession = existingSub ?? existingQuick;
      const freshSession = runOptions?.freshSession === true;
      const resumeExternalSessionId = freshSession
        ? ""
        : resolveExternalSessionIdForAgent(existingSession, agent) ?? "";
      const recoveryContext = buildAgentHandoffPrefix(existingSession, false, turnId, agent);
      const resumeHandoff = !freshSession && runOptions?.includeHandoff
        ? buildAgentHandoffPrefix(existingSession, true, turnId, agent)
        : undefined;
      const savedTurnImages = existingSession?.sessionLogs?.find((entry) => entry.id === turnId)?.images;
      const imagePaths = runOptions?.imagePaths ?? savedTurnImages?.flatMap((image) =>
        image.savedPath ? [image.savedPath] : []
      );

      // Without an explicit model, use the target session's own settings, not the shown composer's.
      const targetSettings = resolveSessionComposerSettings(
        sessionComposer.getEntry(sessionId),
        findSessionModelSnapshot(quickSessions, epics, sessionId),
        globalDefaultsRef.current
      );
      const targetConfig = normalizeExecutionConfig(targetSettings.executionConfig);
      const override = modelOverride;
      const standardSpec = getModelSpecById(
        targetConfig.standard.modelId,
        targetConfig.standard.agent
      );
      const standardEffort = normalizeEffortForSpec(
        standardSpec,
        targetConfig.standard.effort
      );
      const resolvedSpec = override
        ? getModelSpecById(override.modelId, agent)
        : agent === standardSpec.agent
        ? standardSpec
        : getModelSpecById(undefined, agent);
      const effectiveModelId = override?.modelId || resolvedSpec.id;
      const effectiveEffort = override?.effort
        ? normalizeEffortForSpec(resolvedSpec, override.effort)
        : agent === standardSpec.agent
        ? standardEffort
        : resolvedSpec.defaultEffort;
      const modelVariant = `${effectiveModelId}@${effectiveEffort}`;
      const effectiveIssueNumber = runOptions?.issueNumber ?? existingSession?.issueNumber;
      const userTurnCount =
        existingSession?.sessionLogs?.filter((entry) => entry.role === "user").length ?? 0;
      const backendPrompt = existingSession?.issueNumber
        ? enrichFirstTurnPromptWithIssue(
            prompt,
            {
              number: existingSession.issueNumber,
              title: existingSession.title,
              body: existingSession.issueBody,
              url: existingSession.issueUrl,
            },
            userTurnCount > 1
          )
        : prompt;
      const resolvedTargetRepoPath = runOptions?.targetRepoPath?.trim()
        ? runOptions.targetRepoPath.trim()
        : resolveRunTargetRepoPath({
            sessionRepoPath: existingSession?.repoPath,
            sessionWorktreePath: existingSession?.worktreePath,
            isExistingSession: Boolean(existingSession),
            fallbackRepoPath: effectiveSessionRepoPath || workspaceInfo.repoPath,
          });
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/session/run`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          session_id: sessionId,
          epic_id: epicId || undefined,
          title,
          after_orchestrator: queued?.afterOrchestrator,
          turn_request_id: turnId && (freshSession ? `${turnId}-fresh` : turnId),
          base_branch: workspaceInfo.currentBranch || "main",
          agent,
          prompt: backendPrompt,
          issue_number: effectiveIssueNumber,
          recovery_context: recoveryContext || undefined,
          resume_handoff: resumeHandoff || undefined,
          model_id: effectiveModelId,
          effort: effectiveEffort,
          model_variant: modelVariant,
          subagent_agent: queued?.subagent.agent ?? targetConfig.subagent.agent,
          subagent_model: queued
            ? `${queued.subagent.modelId}@${queued.subagent.effort}`
            : `${targetConfig.subagent.modelId}@${targetConfig.subagent.effort}`,
          approval_mode: queued?.approval ?? targetSettings.approvalMode,
          worktree_mode: normalizedWorktreeMode,
          worktree_path: existingSession?.worktreePath || undefined,
          harness_mode: harnessMode,
          resume_external_session_id: resumeExternalSessionId,
          worktree_dep_strategy: worktreeDepStrategy,
          image_paths: imagePaths?.length ? imagePaths : undefined,
          target_repo_path: resolvedTargetRepoPath,
        }),
      });
      const data = await readJsonRecord(res);
      if (repoEpochRef.current !== runEpoch) return;
      if (directTurnsInFlight.current.get(sessionId) !== launch) return;
      if (queued && data?.["status"] === "busy") {
        if (turnId) {
          busyHeld = true;
          recordQueuedTurnBusy({
            sessionId,
            epicId,
            turnId,
            requeue: runOptions.requeueOnBusy ? queued : undefined,
            reason: parseBusyReason(data["reason"]),
            message: typeof data["message"] === "string" ? data["message"] : undefined,
          });
        }
        return;
      }
      if (!res.ok || !data || data["status"] !== "ok") {
        const errMsg = asString(
          data?.["error"] ?? data?.["message"],
          `HTTP ${res.status} /api/session/run failed`
        );
        appendSessionFailure(errMsg);
        return;
      }

      const branchName: string = asString(data["branch"], `feat/${sessionId}`);
      const wtPath: string = asString(
        data["worktree_path"] ?? data["path"],
        workspaceInfo.repoPath
      );
      const initialStats: WorktreeFileStat[] | undefined = Array.isArray(
        data["file_stats"]
      )
        ? filterArray(
            data["file_stats"],
            (s): s is WorktreeFileStat =>
              isJsonRecord(s) && typeof s["path"] === "string" && typeof s["additions"] === "number" && typeof s["deletions"] === "number"
          )
        : undefined;
      const harnessGen: number =
        typeof data["harness_generation"] === "number"
          ? data["harness_generation"]
          : harnessComponents.reduce((acc, c) => acc + c.version, 0);
      const pid = typeof data["pid"] === "number" ? data["pid"] : undefined;
      const commandPreview = `${
        asString(data["command"], agent)
      }  # [Harness² gen v${harnessGen} · ${formatModelEffortBadge(
        effectiveModelId,
        effectiveEffort,
        agent
      )}]`;

      // Record tool execution entry from real runner command + active Harness² generation
      const toolEntry: SessionLogEntry = {
        id: `${sessionId}-cmd-${Date.now()}`,
        turnId: runOptions?.turnId,
        role: "tool",
        timestamp: "",
        toolCommand: commandPreview,
        content: "",
        eventKind: "tool_call",
      };

      if (epicId) {
        setEpics((prev) =>
          prev.map((ep) => {
            if (ep.id !== epicId) return ep;
            const nextItems = ep.items.map((it): EpicSubItem =>
              it.id === sessionId
                ? {
                    ...it,
                    worktreeBranch: branchName,
                    worktreePath: wtPath,
                    ...(resolvedTargetRepoPath ? { repoPath: resolvedTargetRepoPath } : {}),
                    worktreeMode: normalizedWorktreeMode,
                    streamCursor: 0,
                    ...(pid !== undefined ? { streamPid: pid } : {}),
                    fileStats: initialStats ?? it.fileStats,
                    health: "running_in_worktree",
                    stage: resolveRunStartStage(resolveSubItemStage(releaseSubItemManualCompletion(it))),
                    lastAgentEventAt: Date.now(),
                    assignedAgent: agent,
                    modelId: effectiveModelId,
                    effort: effectiveEffort,
                    stateSummary: "実行中",
                    sessionLogs: addRunLog(it.sessionLogs, toolEntry),
                  }
                : it
            );
            return {
              ...ep,
              stage: computeEpicStageFromItems(nextItems),
              executedCommandsCount: ep.executedCommandsCount + 1,
              lastCommandPreview: commandPreview,
              items: nextItems,
            };
          })
        );
      } else {
        setQuickSessions((prev) =>
          prev.map((qs) =>
            qs.id === sessionId
              ? {
                  ...qs,
                  worktreeBranch: branchName,
                  worktreePath: wtPath,
                  ...(resolvedTargetRepoPath ? { repoPath: resolvedTargetRepoPath } : {}),
                  worktreeMode: normalizedWorktreeMode,
                  streamCursor: 0,
                  ...(pid !== undefined ? { streamPid: pid } : {}),
                  fileStats: initialStats ?? qs.fileStats,
                  stage: resolveRunStartStage(resolveQuickSessionStage(releaseQuickManualCompletion(qs))),
                  status: "running",
                  lastAgentEventAt: Date.now(),
                  agent,
                  modelId: effectiveModelId,
                  effort: effectiveEffort,
                  summary: "実行中",
                  sessionLogs: addRunLog(qs.sessionLogs, toolEntry),
                }
              : qs
          )
        );
      }

      handedOffToPoller = true;
      if (turnId) dispatchTurn(sessionId, { type: "running", turnId, now: Date.now() });
      await pollSessionStreamUntilExit(
        sessionId,
        title,
        branchName,
        wtPath,
        epicId,
        agent,
        undefined,
        {
          pid: pid ?? 0,
          direct: true,
          turnId: runOptions?.turnId,
          resumeId: resumeExternalSessionId,
        }
      );
      if (repoEpochRef.current !== runEpoch) return;
    } catch (err) {
      if (repoEpochRef.current !== runEpoch) return;
      // The bridge might already have accepted this request. Retry the same ID.
      if (directTurnsInFlight.current.get(sessionId) !== launch || (queued && err instanceof TypeError)) return;
      appendSessionFailure(
        err instanceof Error ? err.message : "セッション起動通信エラー"
      );
    } finally {
      if (directTurnsInFlight.current.get(sessionId) === launch) {
        directTurnsInFlight.current.delete(sessionId);
        if (!busyHeld) dispatchTurn(sessionId, { type: "clear" });
        if (!handedOffToPoller) {
          activePollingSessionsRef.current.delete(sessionId);
        }
      }
    }
  };

  // Stream session events via SSE (with incremental /api/session/stream?since=N fallback) until exit
  const syncSessionPrAndIssueLinksRef = useRef<() => void>(() => {});
  const pollSessionStreamUntilExit = async (
    sessionId: string,
    title: string,
    branchName: string,
    wtPath: string,
    epicId?: string  ,
    streamAgent?: AgentKind  ,
    recovery?: { streamCursor?: number | undefined; streamPid?: number | undefined; sessionLogs?: SessionLogEntry[] | undefined }  ,
    run?: { pid: number; direct: boolean; cursor?: number | undefined; turnId?: string | undefined; resumeId?: string | undefined }  
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    const streamEpoch = repoEpochRef.current;
    const generation = Symbol(sessionId);
    streamGenerationsRef.current.set(sessionId, generation);
    const streamAbortController = new AbortController();
    let stopActiveTransport = () => streamAbortController.abort();
    const abortStream = () => stopActiveTransport();
    activeStreamAbortsRef.current.add(abortStream);
    const isStreamCurrent = () =>
      repoEpochRef.current === streamEpoch &&
      streamGenerationsRef.current.get(sessionId) === generation &&
      !streamAbortController.signal.aborted;
    let seenCursor = run?.cursor ?? 0;
    let streamPid = run?.pid;
    let direct = run?.direct;
    let orchestratorWorker = false;
    const turnId = run?.turnId ?? recovery?.sessionLogs?.slice().reverse().find(
      (entry) => entry.role === "user" && !entry.queuedTurn && !entry.cancelledBeforeStart && !entry.managedRun && !/-(?:orch|goal)-\d+$/.test(entry.id)
    )?.id;
    let resumeRejected = false;
    let missingRequestedResume = false;
    let agentStartedWork = false;
    let retryWithoutResume = false;

    const applyIncomingEvents = (
      rawEvents: StreamRawEvent[],
      meta?: StreamMetaSnapshot  
    // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
    ) => {
      if (!isStreamCurrent()) return;
      const cursor = seenCursor;
      const pid = streamPid;
      const processed = processIncomingStreamEvents({
        sessionId,
        rawEvents,
        meta: { ...meta, direct, orchestratorWorker, turnId: direct ? turnId : undefined, streamCursor: cursor, streamPid: pid },
      });
      const rejectedResume = direct === true && !!run?.resumeId && processed.newLogEntries.some((entry) =>
        (entry.eventKind === "stderr_line" || entry.eventKind === "turn_failed") &&
        isResumeSessionNotFoundText(entry.content)
      );
      resumeRejected ||= rejectedResume;
      agentStartedWork ||= !!processed.detectedApproval || processed.newLogEntries.some((entry) =>
        entry.eventKind !== "stderr_line" && entry.eventKind !== "turn_failed"
      );
      missingRequestedResume ||= rejectedResume && !agentStartedWork;
      const detectedExtId = resumeRejected ? undefined : processed.detectedExtId;
      const directStream = direct;
      if (!processed.hasUpdates) {
        return;
      }

      const hasLimitFailure = processed.newLogEntries.some((entry) => {
        if (entry.eventKind !== "turn_failed" && !entry.isError) return false;
        const kind = describeExecutionError(entry.content).kind;
        return kind === "rate_limit" || kind === "quota" || kind === "overloaded";
      });
      if (hasLimitFailure) {
        void refreshProviderStatuses(false);
      }

      const logEntries = missingRequestedResume && !agentStartedWork
        ? processed.newLogEntries.map((entry): SessionLogEntry => entry.eventKind === "turn_failed"
          ? { ...entry, role: "tool", eventKind: "stderr_line", isError: false }
          : entry)
        : processed.newLogEntries;

      if (epicId) {
        setEpics((prev) =>
          prev.map((ep) =>
            ep.id === epicId
              ? {
                  ...ep,
                  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
                  items: ep.items.map((it) => {
                    if (it.id !== sessionId) return it;
                    const mergedExt = mergeExternalSessionState({
                      direct: directStream,
                      currentExtId: it.externalSessionId,
                      currentExtAgent: it.externalSessionAgent,
                      currentExtMap: it.externalSessionIds,
                      runAgent: streamAgent,
                      fallbackAgent: it.assignedAgent,
                      detectedExtId,
                      newLogEntries: processed.newLogEntries,
                    });
                    return {
                      ...it,
                      streamCursor: cursor,
                      streamPid: pid,
                      ...(shouldUpdateLastAgentEventAt(processed.newLogEntries)
                        ? { lastAgentEventAt: Date.now() }
                        : {}),
                      additions: meta?.liveAdd ?? it.additions,
                      deletions: meta?.liveDel ?? it.deletions,
                      modifiedFiles: meta?.liveFiles ?? it.modifiedFiles,
                      fileStats: meta?.fileStats ?? it.fileStats,
                      externalSessionId: mergedExt.externalSessionId,
                      externalSessionAgent: mergedExt.externalSessionAgent,
                      externalSessionIds: mergedExt.externalSessionIds,
                      pendingApproval:
                        processed.detectedApproval ?? it.pendingApproval,
                      lastDurationMs:
                        processed.turnDurationMs ?? it.lastDurationMs,
                      totalCostUsdMicros:
                        processed.turnCostDeltaMicros > 0
                          ? (it.totalCostUsdMicros ?? 0) +
                            processed.turnCostDeltaMicros
                          : it.totalCostUsdMicros,
                      sessionLogs: appendStreamLogEntries(
                        it.sessionLogs ?? [],
                        logEntries
                      ),
                    };
                  }),
                }
              : ep
          )
        );
      } else {
        setQuickSessions((prev) =>
          // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
          prev.map((qs) => {
            if (qs.id !== sessionId) return qs;
            const mergedExt = mergeExternalSessionState({
              direct: directStream,
              currentExtId: qs.externalSessionId,
              currentExtAgent: qs.externalSessionAgent,
              currentExtMap: qs.externalSessionIds,
              runAgent: streamAgent,
              fallbackAgent: qs.agent,
              detectedExtId,
              newLogEntries: processed.newLogEntries,
            });
            return {
              ...qs,
              streamCursor: cursor,
              streamPid: pid,
              ...(shouldUpdateLastAgentEventAt(processed.newLogEntries)
                ? { lastAgentEventAt: Date.now() }
                : {}),
              additions: meta?.liveAdd ?? qs.additions,
              deletions: meta?.liveDel ?? qs.deletions,
              modifiedFiles: meta?.liveFiles ?? qs.modifiedFiles,
              fileStats: meta?.fileStats ?? qs.fileStats,
              externalSessionId: mergedExt.externalSessionId,
              externalSessionAgent: mergedExt.externalSessionAgent,
              externalSessionIds: mergedExt.externalSessionIds,
              pendingApproval:
                processed.detectedApproval ?? qs.pendingApproval,
              lastDurationMs: processed.turnDurationMs ?? qs.lastDurationMs,
              totalCostUsdMicros:
                processed.turnCostDeltaMicros > 0
                  ? (qs.totalCostUsdMicros ?? 0) +
                    processed.turnCostDeltaMicros
                  : qs.totalCostUsdMicros,
              sessionLogs: appendStreamLogEntries(
                qs.sessionLogs ?? [],
                logEntries
              ),
            };
          })
        );
      }
    };

    const finalizeStream = async (
      finalStatus: string,
      liveAdd?: number  ,
      liveDel?: number  
    // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
    ) => {
      if (!isStreamCurrent()) return;
      if (finalStatus === "failed" && missingRequestedResume && !agentStartedWork) {
        retryWithoutResume = true;
        return;
      }
      const isManagedWorker = direct === false;
      const isDisconnected = finalStatus === "disconnected" || finalStatus === "not_found";
      const currentSubItem = epicId
        ? epicsRef.current.find((e) => e.id === epicId)?.items.find((i) => i.id === sessionId)
        : undefined;
      const currentQuick = !epicId
        ? quickSessionsRef.current.find((q) => q.id === sessionId)
        : undefined;
      const currentTarget = currentSubItem ?? currentQuick;
      const resolvedStopReason: SessionStopReason | undefined = currentTarget
        ? resolvePostTurnTransition({
            stage: currentSubItem
              ? resolveSubItemStage(currentSubItem)
              : currentQuick
                ? resolveQuickSessionStage(currentQuick)
                : "in_progress",
            finalStatus,
            isManagedWorker,
            additions: liveAdd ?? currentTarget.additions,
            deletions: liveDel ?? currentTarget.deletions,
            modifiedFiles: currentTarget.modifiedFiles,
            fileStats: currentTarget.fileStats,
            pendingApproval: currentTarget.pendingApproval,
            linkedPr: currentTarget.linkedPr,
            linkedPrs: currentTarget.linkedPrs,
            linkedIssues: currentTarget.linkedIssues,
            issueState: currentTarget.issueState,
            sessionLogs: currentTarget.sessionLogs,
          }).stopReason
        : undefined;
      if (epicId) {
        setEpics((prev) =>
          prev.map((ep) => {
            if (ep.id !== epicId) return ep;
            const nextItems = ep.items.map((it): EpicSubItem => {
              if (it.id !== sessionId) return it;
              const nowMs = Date.now();
              const transition = resolvePostTurnTransition({
                stage: resolveSubItemStage(it),
                finalStatus,
                isManagedWorker,
                additions: liveAdd ?? it.additions,
                deletions: liveDel ?? it.deletions,
                modifiedFiles: it.modifiedFiles,
                fileStats: it.fileStats,
                pendingApproval: it.pendingApproval,
                linkedPr: it.linkedPr,
                linkedPrs: it.linkedPrs,
                linkedIssues: it.linkedIssues,
                issueState: it.issueState,
                sessionLogs: it.sessionLogs,
              });
              return {
                ...it,
                streamPid: isDisconnected ? undefined : it.streamPid,
                lastAgentEventAt: nowMs,
                stage: transition.nextStage,
                health: transition.nextHealth,
                stateSummary: transition.stateSummary,
                autoResumeState:
                  transition.stopReason === "none"
                    ? resetAutoResumeProgress(it.autoResumeState, nowMs)
                    : it.autoResumeState,
                pulseDigest: {
                  ...it.pulseDigest,
                  blockerReason: transition.blockerReason,
                },
              };
            });
            const nextEpic = {
              ...ep,
              stage: computeEpicStageFromItems(nextItems),
              items: nextItems,
            };
            return {
              ...nextEpic,
              mentalContextSnapshot: {
                ...nextEpic.mentalContextSnapshot,
                remainingSummary: summarizeEpicStatuses(nextEpic).remainingSummary,
                lastUpdated: "たった今",
              },
            };
          })
        );
      } else {
        setQuickSessions((prev) =>
          prev.map((qs): QuickStandaloneSession => {
            if (qs.id !== sessionId) return qs;
            const nowMs = Date.now();
            const transition = resolvePostTurnTransition({
              stage: resolveQuickSessionStage(qs),
              finalStatus,
              isManagedWorker,
              additions: liveAdd ?? qs.additions,
              deletions: liveDel ?? qs.deletions,
              modifiedFiles: qs.modifiedFiles,
              fileStats: qs.fileStats,
              pendingApproval: qs.pendingApproval,
              linkedPr: qs.linkedPr,
              linkedPrs: qs.linkedPrs,
              linkedIssues: qs.linkedIssues,
              issueState: qs.issueState,
              sessionLogs: qs.sessionLogs,
            });
            return {
              ...qs,
              streamPid: isDisconnected ? undefined : qs.streamPid,
              lastAgentEventAt: nowMs,
              stage: transition.nextStage,
              status: transition.nextQuickStatus,
              summary: transition.stateSummary,
              autoResumeState:
                transition.stopReason === "none"
                  ? resetAutoResumeProgress(qs.autoResumeState, nowMs)
                  : qs.autoResumeState,
              pulseDigest: {
                ...qs.pulseDigest,
                blockerReason: transition.blockerReason,
              },
            };
          })
        );
      }

      if (resolvedStopReason === "none") {
        setAutoResumeTrackers((prev) => {
          const existing = prev[sessionId];
          if (!existing) return prev;
          const next = resetAutoResumeProgress(existing);
          return next ? { ...prev, [sessionId]: next } : prev;
        });
      }

      if (epicId) {
        void fetchAndMergeEpicBoardFromBackend(epicId);
      }
      void refreshWorkspaceFiles();
      workspaceDirtyRef.current = true;
      enqueueWorkspaceSaveNowRef.current();
      if (isDisconnected) return;
      syncSessionPrAndIssueLinksRef.current();
      if (!isManagedWorker && (finalStatus === "completed" || finalStatus === "failed")) {
        const prevTimer = autoSummarizeTimersRef.current.get(sessionId);
        if (prevTimer !== undefined) window.clearTimeout(prevTimer);
        const timerId = window.setTimeout(() => {
          autoSummarizeTimersRef.current.delete(sessionId);
          const summaryInput = extractSessionSummaryInput({
            epics: epicsRef.current,
            quickSessions: quickSessionsRef.current,
            sessionId,
            epicId,
            fallbackTitle: title,
            liveAdd,
            liveDel,
          });
          void summarizeSessionWithLightweightModel({
            sessionId,
            epicId,
            mode: "turn_complete",
            prompt: summaryInput.title,
            recentLogs: summaryInput.recentLogs,
            branch: branchName,
            additions: summaryInput.additions,
            deletions: summaryInput.deletions,
            finalStatus,
            useLiveLlm: autoLightweightSummarize,
          });
        }, 600);
        autoSummarizeTimersRef.current.set(sessionId, timerId);
      }
      if (
        shouldSendTurnCompletionNotification({
          isManagedWorker,
          notifyNeedsDecisionOnly,
          finalStatus,
          stopReason: resolvedStopReason,
        })
      ) {
        apiFetch(`${BRIDGE_BASE_URL}/api/system/notify`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            title: `Chiasma: セッション完了 (${title})`,
            body: `${branchName} のCLI実行が完了しました (+${liveAdd ?? 0} -${liveDel ?? 0})`,
          }),
        }).catch(() => {});
      }

      if (
        autoReflectionEnabled &&
        finalStatus === "completed" &&
        !isManagedWorker &&
        !goalSessionIdsRef.current.has(sessionId)
      ) {
        await handleVerifyWorktreeWithHarness({
          sessionId,
          title,
          branch: branchName,
          worktreePath: wtPath,
          epicId,
          silentToast: true,
        }).catch(() => {});
      }
    };

    // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
    const runHttpIncrementalPolling = async () => {
      try {
        for (let attempt = 0; ; attempt++) {
          if (!isStreamCurrent()) return;
          await new Promise((r) => setTimeout(r, 1000));
          if (!isStreamCurrent()) return;
          const includeGit = attempt % 3 === 0 ? 1 : 0;
          const streamRes = await apiFetch(
            `${BRIDGE_BASE_URL}/api/session/stream/${encodeURIComponent(
              sessionId
            )}?since=${seenCursor}&include_git=${includeGit}`,
            { signal: AbortSignal.any([streamAbortController.signal, AbortSignal.timeout(15000)]) }
          );
          if (!isStreamCurrent()) return;
          const streamData = await readJsonRecord(streamRes);
          if (!streamRes.ok || !streamData || !Array.isArray(streamData["events"])) {
            throw new Error(asString(streamData?.["error"], "実行状態を取得できません"));
          }
          const nextPid = typeof streamData["pid"] === "number" ? streamData["pid"] : undefined;
          if (streamPid !== undefined && nextPid !== streamPid) {
            throw new Error("実行プロセスが切り替わりました");
          }
          streamPid = nextPid;
          if (typeof streamData["direct"] === "boolean") direct = streamData["direct"];
          if (typeof streamData["orchestratorWorker"] === "boolean") {
            orchestratorWorker = streamData["orchestratorWorker"];
          }

          const liveAdd =
            typeof streamData["worktree_additions"] === "number"
              ? streamData["worktree_additions"]
              : undefined;
          const liveDel =
            typeof streamData["worktree_deletions"] === "number"
              ? streamData["worktree_deletions"]
              : undefined;
          const liveFiles = Array.isArray(streamData["modified_files"])
            ? streamData["modified_files"].filter((f): f is string => typeof f === "string")
            : undefined;
          const fileStats = Array.isArray(streamData["fileStats"])
            ? filterArray(streamData["fileStats"], isWorktreeFileStat)
            : undefined;
          const events = filterArray(streamData["events"], isStreamRawEvent);

          if (typeof streamData["nextCursor"] === "number") {
            seenCursor = streamData["nextCursor"];
          } else {
            seenCursor += events.length;
          }

          const extSessionId = typeof streamData["externalSessionId"] === "string" ? streamData["externalSessionId"] : undefined;
          if (
            events.length > 0 ||
            liveAdd !== undefined ||
            extSessionId
          ) {
            applyIncomingEvents(events, {
              externalSessionId: extSessionId,
              liveAdd,
              liveDel,
              liveFiles,
              fileStats,
            });
          }

          if (
            typeof streamData["process_status"] === "string" &&
            streamData["process_status"] &&
            streamData["process_status"] !== "running"
          ) {
            await finalizeStream(streamData["process_status"], liveAdd, liveDel);
            break;
          }
        }
      } catch {
        await finalizeStream("disconnected");
      }
    };

    try {
      activePollingSessionsRef.current.add(sessionId);

      if (recovery) {
        const response = await apiFetch(
          `${BRIDGE_BASE_URL}/api/session/stream/${encodeURIComponent(sessionId)}?include_git=0`,
          { signal: AbortSignal.any([streamAbortController.signal, AbortSignal.timeout(15000)]) }
        );
        if (!isStreamCurrent()) return;
        const snapshot = await readJsonRecord(response);
        if (!isStreamCurrent()) return;
        if (!response.ok || !snapshot || !Array.isArray(snapshot["events"])) {
          throw new Error("実行状態を取得できません");
        }
        streamPid = typeof snapshot["pid"] === "number" ? snapshot["pid"] : undefined;
        if (typeof snapshot["direct"] === "boolean") direct = snapshot["direct"];
        if (typeof snapshot["orchestratorWorker"] === "boolean") {
          orchestratorWorker = snapshot["orchestratorWorker"];
        }
        const snapCursor = typeof snapshot["nextCursor"] === "number" ? snapshot["nextCursor"] : 0;
        seenCursor = recovery.streamPid === streamPid
          ? recovery.streamCursor ?? 0
          : recovery.streamPid === undefined ? snapCursor : 0;
        const snapStatus = typeof snapshot["process_status"] === "string" ? snapshot["process_status"] : "";
        if (snapStatus && snapStatus !== "running") {
          const missedEvents = filterArray(snapshot["events"].slice(seenCursor), isStreamRawEvent);
          const snapAdd = typeof snapshot["worktree_additions"] === "number" ? snapshot["worktree_additions"] : undefined;
          const snapDel = typeof snapshot["worktree_deletions"] === "number" ? snapshot["worktree_deletions"] : undefined;
          // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
          if (missedEvents.length > 0) {
            applyIncomingEvents(missedEvents, {
              externalSessionId: typeof snapshot["externalSessionId"] === "string" ? snapshot["externalSessionId"] : undefined,
              liveAdd: snapAdd,
              liveDel: snapDel,
              liveFiles: Array.isArray(snapshot["modified_files"])
                ? snapshot["modified_files"].filter((f): f is string => typeof f === "string")
                : undefined,
              fileStats: Array.isArray(snapshot["fileStats"])
                ? filterArray(snapshot["fileStats"], isWorktreeFileStat)
                : undefined,
            });
          }
          await finalizeStream(snapStatus, snapAdd, snapDel);
          return;
        }
      }
      await new Promise<void>((resolve) => {
        let settled = false;
        let stopSse = () => {};
        let pendingBatch: StreamRawEvent[] = [];
        let batchRafId: number | null = null;
        let batchTimeoutId: number | null = null;

        const clearScheduledBatch = () => {
          if (batchRafId !== null) {
            window.cancelAnimationFrame(batchRafId);
            batchRafId = null;
          }
          if (batchTimeoutId !== null) {
            window.clearTimeout(batchTimeoutId);
            batchTimeoutId = null;
          }
        };

        const flushBatch = () => {
          clearScheduledBatch();
          if (pendingBatch.length === 0) return;
          const batch = pendingBatch;
          pendingBatch = [];
          applyIncomingEvents(batch);
        };

        const scheduleBatch = (ev: StreamRawEvent) => {
          pendingBatch.push(ev);
          if (batchRafId !== null || batchTimeoutId !== null) return;
          if (typeof document !== "undefined" && document.hidden) {
            batchTimeoutId = window.setTimeout(flushBatch, 50);
          } else {
            batchRafId = window.requestAnimationFrame(flushBatch);
          }
        };

        stopActiveTransport = () => {
          settled = true;
          clearScheduledBatch();
          pendingBatch = [];
          streamAbortController.abort();
          stopSse();
          resolve();
        };

        // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
        const finishOnce = async (finalStatus: string) => {
          if (settled || !isStreamCurrent()) return;
          settled = true;
          flushBatch();
          stopSse();
          let finalAdd: number | undefined;
          let finalDel: number | undefined;
          try {
            const snapRes = await apiFetch(
              `${BRIDGE_BASE_URL}/api/session/stream/${encodeURIComponent(
                sessionId
              )}?since=${seenCursor}&include_git=1`,
              { signal: AbortSignal.any([streamAbortController.signal, AbortSignal.timeout(15000)]) }
            );
            const snapData = await readJsonRecord(snapRes);
            const snapPid = typeof snapData?.["pid"] === "number" ? snapData["pid"] : undefined;
            if (isStreamCurrent() && snapData && Array.isArray(snapData["events"]) &&
                (streamPid === undefined || snapPid === streamPid)) {
              seenCursor = typeof snapData["nextCursor"] === "number" ? snapData["nextCursor"] : seenCursor;
              streamPid = snapPid;
              if (typeof snapData["direct"] === "boolean") direct = snapData["direct"];
              if (typeof snapData["orchestratorWorker"] === "boolean") {
                orchestratorWorker = snapData["orchestratorWorker"];
              }
              finalAdd =
                typeof snapData["worktree_additions"] === "number"
                  ? snapData["worktree_additions"]
                  : undefined;
              finalDel =
                typeof snapData["worktree_deletions"] === "number"
                  ? snapData["worktree_deletions"]
                  : undefined;
              applyIncomingEvents(filterArray(snapData["events"], isStreamRawEvent), {
                externalSessionId: typeof snapData["externalSessionId"] === "string" ? snapData["externalSessionId"] : undefined,
                liveAdd: finalAdd,
                liveDel: finalDel,
                liveFiles: Array.isArray(snapData["modified_files"])
                  ? snapData["modified_files"].filter((f): f is string => typeof f === "string")
                  : undefined,
                fileStats: Array.isArray(snapData["fileStats"])
                  ? filterArray(snapData["fileStats"], isWorktreeFileStat)
                  : undefined,
              });
            }
          } catch {
            // ignore snapshot refresh failure
          }
          try {
            await finalizeStream(finalStatus, finalAdd, finalDel);
          } finally {
            resolve();
          }
        };

        stopSse = subscribeSessionEvents(
          sessionId,
          {
            onEvent: (ev, cursorId) => {
              if (settled) return;
              if (typeof cursorId === "number") {
                if (cursorId <= seenCursor) return;
                seenCursor = cursorId;
              } else {
                seenCursor += 1;
              }
              scheduleBatch(ev);
            },
            onStatus: (st) => {
              if (streamPid !== undefined && st.pid !== streamPid) {
                void finishOnce("disconnected");
                return;
              }
              streamPid = st.pid;
              direct = st.direct ?? direct;
              orchestratorWorker = st.orchestratorWorker ?? orchestratorWorker;
              if (st.externalSessionId) {
                applyIncomingEvents([], {
                  externalSessionId: st.externalSessionId,
                });
              }
            },
            onDone: (finalStatus) => {
              void finishOnce(finalStatus);
            },
            onFallbackError: () => {
              if (settled) return;
              settled = true;
              flushBatch();
              stopSse();
              void runHttpIncrementalPolling().finally(() => resolve());
            },
          },
          seenCursor
        );
      });
    } catch {
      await finalizeStream("disconnected");
    } finally {
      activeStreamAbortsRef.current.delete(abortStream);
      if (repoEpochRef.current === streamEpoch && streamGenerationsRef.current.get(sessionId) === generation) {
        activePollingSessionsRef.current.delete(sessionId);
        streamGenerationsRef.current.delete(sessionId);
      }
    }
    return retryWithoutResume;
  };

  useEffect(() => {
    if (!stateLoaded || isSwitchingRepoRef.current || runningReconcilePending) return;
    const isManagedActive = (sid: string) =>
      Boolean(managedRunStates[`orchestrator:${sid}`] || managedRunStates[`goal:${sid}`]);
    // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
    const timer = window.setTimeout(() => {
      for (const session of quickSessions) {
        const shouldRecoverRunning =
          session.status === "running" &&
          !directTurnsInFlight.current.has(session.id) &&
          !isManagedActive(session.id);
        const needsReconnect =
          Boolean(session.streamPid) || shouldRecoverRunning;
        if (!needsReconnect) continue;
        if ((session.status !== "running" && session.summary !== "実行状態を確認できません（接続を確認）") || activePollingSessionsRef.current.has(session.id)) continue;
        void pollSessionStreamUntilExit(session.id, session.title, session.worktreeBranch || "", session.worktreePath || "", undefined, session.agent, session);
      }
      for (const epic of epics) {
        for (const session of epic.items) {
          const shouldRecoverRunning =
            session.health === "running_in_worktree" &&
            !directTurnsInFlight.current.has(session.id) &&
            !isManagedActive(session.id);
          const needsReconnect =
            Boolean(session.streamPid) || shouldRecoverRunning;
          if (!needsReconnect) continue;
          if ((session.health !== "running_in_worktree" && session.stateSummary !== "実行状態を確認できません（接続を確認）") || activePollingSessionsRef.current.has(session.id)) continue;
          void pollSessionStreamUntilExit(session.id, session.title, session.worktreeBranch || "", session.worktreePath || "", epic.id, session.assignedAgent, session);
        }
      }
    }, 1000);
    return () => window.clearTimeout(timer);
  }, [stateLoaded, runningReconcilePending, quickSessions, epics, managedRunStates]);

  // Pending messages live in their conversation so a view reload or session switch
  // preserves both order and the selected model. The bridge checks managed work too.
  const pendingSessions = useMemo(() => {
    const sessions: { session: QuickStandaloneSession | EpicSubItem; epicId?: string | undefined; entry: SessionLogEntry }[] = [];
    const collect = (session: QuickStandaloneSession | EpicSubItem, epicId?: string  ) => {
      const entry = findNextQueuedTurnEntry(session.sessionLogs);
      if (entry) sessions.push({ session, epicId, entry });
    };
    quickSessions.forEach((session) => collect(session));
    epics.forEach((epic) => epic.items.forEach((session) => collect(session, epic.id)));
    return sessions;
  }, [epics, quickSessions]);
  const isSessionRunningForQueue = (session: QuickStandaloneSession | EpicSubItem, epicId?: string) =>
    epicId
      ? "health" in session && session.health === "running_in_worktree"
      : "status" in session && session.status === "running";
  const drainQueuedTurns = useRef(() => {});
  drainQueuedTurns.current = () => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    for (const { session, epicId, entry } of pendingSessions) {
      const blocked = resolveQueuedTurnBlocker({
        isSessionRunning: isSessionRunningForQueue(session, epicId),
        orchestratorStatus: managedRunStates[`orchestrator:${session.id}`],
        goalStatus: managedRunStates[`goal:${session.id}`],
        hasDirectTurnInFlight: directTurnsInFlight.current.has(session.id),
        hasActivePoller: activePollingSessionsRef.current.has(session.id),
        stopRequested: stopRequestedSessionsRef.current.has(session.id),
        hasUnresolvedApproval: !!session.pendingApproval && !session.pendingApproval.resolved,
      });
      if (!entry.queuedTurn || blocked) continue;
      const config = entry.queuedTurn;
      void runAgentSessionOnBackend(session.id, session.title, config.agent, entry.content, epicId, config, {
        turnId: entry.id, queuedTurn: config, includeHandoff: true, worktreeMode: session.worktreeMode,
      });
    }
  };
  useEffect(() => {
    if (!pendingSessions.length) return;
    drainQueuedTurns.current();
    const timer = window.setInterval(() => drainQueuedTurns.current(), 1000);
    return () => window.clearInterval(timer);
  }, [pendingSessions.length]);

  const [autoResumeTrackers, setAutoResumeTrackers] = useState<Record<string, AutoResumeTracker>>({});
  const verifyingDisconnectedSessionIdsRef = useRef<Set<string>>(new Set());
  const notifiedAttentionIdsRef = useRef<Set<string>>(new Set());
  const initialAttentionSeededRef = useRef<boolean>(false);
  const [residentStatus, setResidentStatus] = useState<ResidentStatusResponse | null>(null);
  const [residentAttention, setResidentAttention] = useState<ResidentAttentionItem[]>([]);
  const [chiaStatus, setChiaStatus] = useState<ChiaStatusResponse | null>(null);
  const [chiaBots, setChiaBots] = useState<ChiaBotsResponse | null>(null);
  const [chiaKarte, setChiaKarte] = useState<ChiaKarteResponse | null>(null);
  const [chiaGrowth, setChiaGrowth] = useState<ChiaGrowthResponse | null>(null);
  const [chiaConnectionLost, setChiaConnectionLost] = useState(false);

  const refreshResidentState = useCallback(async () => {
    try {
      const [st, att, cSt, cBots, cKarte, cGrowth] = await Promise.all([
        fetchResidentStatus(),
        fetchResidentAttention(),
        fetchChiaStatus(),
        fetchChiaBots(),
        fetchChiaKarte(),
        fetchChiaGrowth(),
      ]);
      if (!st && !cSt) {
        setChiaConnectionLost(true);
        setChiaBots(null);
        setResidentAttention([]);
        return;
      }
      setChiaConnectionLost(false);
      if (st) setResidentStatus(st);
      setResidentAttention(att);
      if (cSt) setChiaStatus(cSt);
      setChiaBots(cBots ?? null);
      if (cKarte) setChiaKarte(cKarte);
      if (cGrowth) setChiaGrowth(cGrowth);
    } catch {
      setChiaConnectionLost(true);
      setChiaBots(null);
      setResidentAttention([]);
    }
  }, []);

  const chiaActivity = useMemo(
    () =>
      deriveChiaActivityState({
        chiaStatus,
        residentStatus,
        chiaBots,
        attentionItems: residentAttention,
        connectionLost: chiaConnectionLost || (stateLoaded && !bridgeConnected),
      }),
    [chiaStatus, residentStatus, chiaBots, residentAttention, chiaConnectionLost, stateLoaded, bridgeConnected]
  );

  useEffect(() => {
    document.documentElement.dataset["chiaPhase"] = chiaActivity.phase;
  }, [chiaActivity.phase]);

  useEffect(() => {
    if (stateLoaded && bridgeConnected) {
      void refreshResidentState();
    }
  }, [stateLoaded, bridgeConnected, refreshResidentState]);

  useEffect(() => {
    if (!stateLoaded) return;
    void refreshResidentState();
    const timer = window.setInterval(() => {
      void refreshResidentState();
    }, 15_000);
    const onFocusOrVisible = () => {
      if (document.visibilityState === "visible") {
        void refreshResidentState();
      }
    };
    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
    };
  }, [stateLoaded, activeProject?.id, refreshResidentState]);

  const handleSetResidentPaused = useCallback(async (nextPaused: boolean) => {
    const ok = await setResidentPaused(nextPaused);
    if (ok) {
      await refreshResidentState();
      setToastMessage(nextPaused ? "常駐エージェントを一時停止しました" : "常駐エージェントを再開しました");
    }
  }, [refreshResidentState]);
  const handleToggleResidentPause = useCallback(
    () => handleSetResidentPaused(!(residentStatus?.paused ?? false)),
    [residentStatus?.paused, handleSetResidentPaused]
  );

  const handleDelegateToChia = useCallback(
    async (objective: string): Promise<boolean> => {
      if (!activeProject?.id || !objective.trim()) return false;
      const res = await delegateChiaBots({
        projectId: activeProject.id,
        sessionId: selectedSubItemId ?? selectedQuickId ?? `chia-${activeProject.id}`,
        objective: objective.trim(),
        engineKind: "orchestrator",
      });
      if (!res.ok) {
        setToastMessage(`Chia への依頼に失敗しました: ${res.error}`);
        return false;
      }
      await refreshResidentState();
      if (res.tasks.length > 0) {
        const planId = res.tasks[0]?.planId;
        const planSuffix = planId ? ` (${planId})` : "";
        setToastMessage(`Chia が ${res.tasks.length} 件の派生Botタスクを割り当てました${planSuffix}`);
      } else {
        setToastMessage("Chia に委任対象となるタスクが見つかりませんでした");
      }
      return true;
    },
    [activeProject?.id, selectedSubItemId, selectedQuickId, refreshResidentState]
  );

  const [chiaWorkspaceTabRequest, setChiaWorkspaceTabRequest] = useState<ChiaWorkspaceTabRequest>({
    tab: "chat",
    seq: 0,
  });
  const handleOpenChiaWorkspace = useCallback((tab?: ChiaWorkspaceTab) => {
    // 同じタブを続けて求められても切り替わるよう、要求ごとに seq を進める。
    if (tab) setChiaWorkspaceTabRequest((prev) => ({ tab, seq: prev.seq + 1 }));
    setSelectedQuickId(null);
    setSelectedSubItemId(null);
    setCenterMode("chia");
  }, []);

  const handleOpenChiaSettings = useCallback(() => {
    setSettingsTab("chia");
    setIsSettingsOpen(true);
  }, []);

  const handleOpenProviderLogin = useCallback(() => {
    setSettingsTab("agents");
    setIsSettingsOpen(true);
  }, []);

  const handleRetryChiaEvaluate = useCallback(() => {
    void evaluateChiaNow().then(() => refreshResidentState());
  }, [refreshResidentState]);

  const handleOpenAttentionQueue = useCallback(() => {
    setSelectedQuickId(null);
    setSelectedSubItemId(null);
    setCenterMode("attention_queue");
  }, []);

  const handleToggleChiaKarteLearning = useCallback(async () => {
    const nextEnabled = !(chiaKarte?.learningEnabled ?? true);
    const ok = await setChiaKarteLearning(nextEnabled);
    if (ok) {
      await refreshResidentState();
      setToastMessage(nextEnabled ? "Chia カルテ学習を再開しました" : "Chia カルテ学習を停止しました");
    }
  }, [chiaKarte?.learningEnabled, refreshResidentState]);

  const handleCorrectChiaKarteEntry = useCallback(
    async (payload: {
      id: string;
      category?: KarteCategory;
      observation?: string;
      guidanceStrategy?: string;
    }): Promise<{ ok: true } | { ok: false; error: string }> => {
      const res = await correctChiaKarteEntry(payload);
      if (res.ok) {
        await refreshResidentState();
        setToastMessage("カルテ項目を訂正しました");
        return { ok: true };
      }
      setToastMessage(`カルテ項目の訂正に失敗しました: ${res.error}`);
      return { ok: false, error: res.error };
    },
    [refreshResidentState]
  );

  const handleDeleteChiaKarteEntry = useCallback(
    async (id: string) => {
      const ok = await deleteChiaKarteEntry({ id });
      if (ok) {
        await refreshResidentState();
        setToastMessage("カルテ項目を削除しました");
      }
    },
    [refreshResidentState]
  );

  const handleUpdateChiaAppearance = useCallback(
    async (patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }): Promise<boolean> => {
      const updated = await updateChiaAppearance(patch);
      if (updated) {
        await refreshResidentState();
        setToastMessage(patch.reset ? "Chia の外見を初期化しました" : "Chia の外見を更新しました");
        return true;
      }
      setToastMessage("Chia の外見更新に失敗しました");
      return false;
    },
    [refreshResidentState]
  );

  const attentionQueueItems = useMemo(() => {
    const localItems = buildAttentionQueueItems({
      epics,
      quickSessions,
      managedRunStates,
      managedRunFailures,
      trackers: autoResumeTrackers,
      providerStatuses,
      autoResumeEnabled,
      autoResumePaused,
    }).map((item) => ({
      ...item,
      projectId: activeProject?.id,
      projectName: activeProject?.name,
    }));
    return mergeResidentAttentionItems(localItems, residentAttention);
  }, [
    epics,
    quickSessions,
    managedRunStates,
    managedRunFailures,
    autoResumeTrackers,
    providerStatuses,
    autoResumeEnabled,
    autoResumePaused,
    activeProject?.id,
    activeProject?.name,
    residentAttention,
  ]);

  useEffect(() => {
    if (stateLoaded && bridgeConnected) {
      void refreshResidentState();
    }
  }, [stateLoaded, bridgeConnected, refreshResidentState]);

  useEffect(() => {
    if (!stateLoaded) return;
    const itemKey = (i: AttentionQueueItem) => `${i.projectId ?? "active"}:${i.id}:${i.stopReason}`;
    const currentIds = new Set(attentionQueueItems.map(itemKey));
    if (!initialAttentionSeededRef.current) {
      notifiedAttentionIdsRef.current = currentIds;
      initialAttentionSeededRef.current = true;
      return;
    }
    for (const prevId of Array.from(notifiedAttentionIdsRef.current)) {
      if (!currentIds.has(prevId)) notifiedAttentionIdsRef.current.delete(prevId);
    }
    for (const item of attentionQueueItems) {
      const key = itemKey(item);
      if (notifiedAttentionIdsRef.current.has(key)) continue;
      notifiedAttentionIdsRef.current.add(key);
      apiFetch(`${BRIDGE_BASE_URL}/api/system/notify`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          title: `Chiasma: 要対応 (${item.title})`,
          body: `${item.reasonLabel}: ${item.questionSummary}`,
        }),
      }).catch(() => {});
    }
  }, [stateLoaded, attentionQueueItems]);

  const applySupervisorPersistence = (
    nextTrackers: Record<string, AutoResumeTracker>,
    subEntries: Map<string, SessionLogEntry[]>,
    quickEntries: Map<string, SessionLogEntry[]>
  ) => {
    if (subEntries.size > 0 || Object.keys(nextTrackers).length > 0) {
      setEpics((prev) =>
        prev.map((ep) => ({
          ...ep,
          items: ep.items.map((it) => {
            const add = subEntries.get(it.id);
            const nextState = nextTrackers[it.id];
            const hasQueued = (it.sessionLogs ?? []).some((l) => Boolean(l.queuedTurn));
            const safeAdd =
              add && !(hasQueued && add.some((l) => Boolean(l.queuedTurn))) ? add : undefined;
            if (!safeAdd && !nextState) return it;
            return {
              ...it,
              ...(nextState ? { autoResumeState: nextState } : {}),
              ...(safeAdd ? { sessionLogs: [...(it.sessionLogs ?? []), ...safeAdd] } : {}),
            };
          }),
        }))
      );
    }
    if (quickEntries.size > 0 || Object.keys(nextTrackers).length > 0) {
      setQuickSessions((prev) =>
        prev.map((qs) => {
          const add = quickEntries.get(qs.id);
          const nextState = nextTrackers[qs.id];
          const hasQueued = (qs.sessionLogs ?? []).some((l) => Boolean(l.queuedTurn));
          const safeAdd =
            add && !(hasQueued && add.some((l) => Boolean(l.queuedTurn))) ? add : undefined;
          if (!safeAdd && !nextState) return qs;
          return {
            ...qs,
            ...(nextState ? { autoResumeState: nextState } : {}),
            ...(safeAdd ? { sessionLogs: [...(qs.sessionLogs ?? []), ...safeAdd] } : {}),
          };
        })
      );
    }
  };

  const probeDisconnectedSessionStatus = async (
    sid: string,
    cursor: number
  ): Promise<DisconnectedProbeOutcome> => {
    try {
      const res = await apiFetch(
        `${BRIDGE_BASE_URL}/api/session/stream/${encodeURIComponent(sid)}?since=${cursor}&include_git=0`,
        { signal: AbortSignal.timeout(5000) }
      );
      const data = res.ok ? await readJsonRecord(res) : null;
      return classifyDisconnectedProbeResult({
        ok: res.ok,
        httpStatus: res.status,
        data,
      });
    } catch {
      return classifyDisconnectedProbeResult({
        ok: false,
        httpStatus: 0,
        data: null,
        fetchFailed: true,
      });
    }
  };

  const verifyAndRecoverDisconnected = async (check: {
    session: EpicSubItem | QuickStandaloneSession;
    epicId?: string | undefined;
    prompt: string;
    auditNote: string;
    nextTracker: AutoResumeTracker;
  }) => {
    const sid = check.session.id;
    if (verifyingDisconnectedSessionIdsRef.current.has(sid)) return;
    verifyingDisconnectedSessionIdsRef.current.add(sid);
    try {
      const outcome = await probeDisconnectedSessionStatus(sid, check.session.streamCursor ?? 0);
      if (outcome.action === "resume_polling") {
        const agent = "assignedAgent" in check.session ? check.session.assignedAgent : check.session.agent;
        void pollSessionStreamUntilExit(
          sid,
          check.session.title,
          check.session.worktreeBranch || "",
          check.session.worktreePath || "",
          check.epicId,
          agent,
          check.session
        );
        return;
      }
      if (outcome.action === "probe_failed") {
        const prevTracker = autoResumeTrackers[sid] ?? check.session.autoResumeState;
        const failedTracker = recordDisconnectedProbeFailure(prevTracker, Date.now());
        const nextMap = { [sid]: failedTracker };
        setAutoResumeTrackers((prev) => ({ ...prev, ...nextMap }));
        applySupervisorPersistence(nextMap, new Map(), new Map());
        return;
      }
      const entries = buildAutoResumeQueuedEntry({
        session: check.session,
        prompt: check.prompt,
        auditNote: check.auditNote,
        nowMs: Date.now(),
      });
      const nextMap = { [sid]: check.nextTracker };
      setAutoResumeTrackers((prev) => ({ ...prev, ...nextMap }));
      applySupervisorPersistence(
        nextMap,
        check.epicId ? new Map<string, SessionLogEntry[]>([[sid, entries]]) : new Map<string, SessionLogEntry[]>(),
        check.epicId ? new Map<string, SessionLogEntry[]>() : new Map<string, SessionLogEntry[]>([[sid, entries]])
      );
    } finally {
      verifyingDisconnectedSessionIdsRef.current.delete(sid);
    }
  };

  const activeProjectResidentEnabled = Boolean(activeProject?.residentAgent?.enabled);

  const runSupervisorTickRef = useRef(() => {});
  runSupervisorTickRef.current = () => {
    if (!stateLoaded || isSwitchingRepoRef.current || !autoResumeEnabled || autoResumePaused || activeProjectResidentEnabled) return;
    const batch = evaluateSupervisorBatch({
      epics,
      quickSessions,
      managedRunStates,
      providerStatuses,
      trackers: autoResumeTrackers,
      autoResumeEnabled,
      autoResumePaused,
      isSessionBusy: (sid) =>
        directTurnsInFlight.current.has(sid) ||
        activePollingSessionsRef.current.has(sid) ||
        stopRequestedSessionsRef.current.has(sid) ||
        verifyingDisconnectedSessionIdsRef.current.has(sid),
    });
    if (batch.trackerChanged) setAutoResumeTrackers(batch.nextTrackers);
    if (batch.trackerChanged || batch.subEntriesToAppend.size > 0 || batch.quickEntriesToAppend.size > 0) {
      applySupervisorPersistence(batch.nextTrackers, batch.subEntriesToAppend, batch.quickEntriesToAppend);
    }
    for (const check of batch.disconnectedChecks) {
      void verifyAndRecoverDisconnected(check);
    }
  };

  useEffect(() => {
    if (!stateLoaded || !autoResumeEnabled || autoResumePaused) return;
    const timer = window.setInterval(() => runSupervisorTickRef.current(), 5000);
    return () => window.clearInterval(timer);
  }, [stateLoaded, autoResumeEnabled, autoResumePaused]);

  const observeManagedWorker = (params: {
    sessionId: string;
    title: string;
    branch: string;
    worktreePath: string;
    statusLabel: string;
    pid: number;
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  }) => {
    const quick = quickSessions.find((item) => item.id === params.sessionId);
    const epic = epics.find((item) =>
      item.items.some((session) => session.id === params.sessionId)
    );
    const epicSession = epic?.items.find((session) => session.id === params.sessionId);
    const existing = quick ?? epicSession;
    if (!existing || activePollingSessionsRef.current.has(params.sessionId)) return false;
    const sameProcess = existing.streamPid === params.pid;
    if (sameProcess && (quick ? quick.status !== "running" : epicSession?.health !== "running_in_worktree")) return true;
    if (quick) {
      setQuickSessions((prev) =>
        prev.map((item) =>
          item.id === params.sessionId
            ? {
                ...item,
                status: "running",
                summary: params.statusLabel,
                worktreePath: params.worktreePath,
                worktreeBranch: params.branch,
              }
            : item
        )
      );
    }
    if (epic) {
      setEpics((prev) =>
        prev.map((item) =>
          item.id === epic.id
            ? {
                ...item,
                items: item.items.map((session) =>
                  session.id === params.sessionId
                    ? {
                        ...session,
                        health: "running_in_worktree",
                        stateSummary: params.statusLabel,
                        worktreePath: params.worktreePath,
                        worktreeBranch: params.branch,
                      }
                    : session
                ),
              }
            : item
        )
      );
    }
    void pollSessionStreamUntilExit(
      params.sessionId,
      params.title,
      params.branch,
      params.worktreePath,
      epic?.id,
      undefined,
      undefined,
      { pid: params.pid, direct: false, cursor: sameProcess ? existing.streamCursor : undefined }
    );
    return true;
  };

  const handleGoalWorkerActive = (goal: ContinuousGoal) =>
    observeManagedWorker({
      sessionId: goal.session_id,
      title: goal.title,
      branch: goal.branch,
      worktreePath: goal.worktree_path,
      statusLabel: "ゴールに向けて作業中",
      pid: goal.worker_pid,
    });

  const handleOrchestratorWorkerActive = (run: OrchestratorRun) =>
    observeManagedWorker({
      sessionId: run.session_id,
      title: run.title,
      branch: run.branch,
      worktreePath: run.worktree_path,
      statusLabel: "サブエージェント実行中",
      pid: run.worker_pid,
    });

  const clearStoppedSessionSummary = (sid: string) => {
    setQuickSessions((prev) =>
      prev.some((qs) => qs.id === sid && qs.summary?.startsWith("実行停止"))
        ? prev.map((qs) => (qs.id === sid && qs.summary?.startsWith("実行停止") ? { ...qs, summary: "" } : qs))
        : prev
    );
    setEpics((prev) =>
      prev.some((ep) => ep.items.some((it) => it.id === sid && it.stateSummary.startsWith("実行停止")))
        ? prev.map((ep) => ({
            ...ep,
            items: ep.items.map((it) =>
              it.id === sid && it.stateSummary.startsWith("実行停止") ? { ...it, stateSummary: "" } : it
            ),
          }))
        : prev
    );
  };

  const syncManagedSessionIndicator = (sid: string, status: string) => {
    const isDecision = MANAGED_DECISION_STATUSES.has(status);
    const isInactive = ["paused", "complete", "completed", "stopped", "cancelled", "failed"].includes(status);
    if (!isDecision && !isInactive) return;
    // 認証待ちは、先に「判断待ち」になっていたセッションにも要約を書き込んで区別する
    const refreshesWaiting = isInactive || status === AUTH_REQUIRED_MANAGED_STATUS;
    // 認証以外の状態に変わったら、残っている認証待ちの要約も消す
    const clearsStaleAuth = (summary: string | undefined) =>
      status !== AUTH_REQUIRED_MANAGED_STATUS && isAuthRequiredSummary(summary);
    const shouldUpdateQuick = (qs: QuickStandaloneSession) =>
      qs.status === "running" || (refreshesWaiting && qs.status === "needs_decision") || clearsStaleAuth(qs.summary);
    const shouldUpdateEpic = (it: EpicSubItem) =>
      it.health === "running_in_worktree" || (refreshesWaiting && it.health === "needs_decision") ||
      clearsStaleAuth(it.stateSummary);
    setQuickSessions((prev) =>
      prev.some((qs) => qs.id === sid && shouldUpdateQuick(qs))
        ? prev.map((qs) => {
            if (qs.id !== sid || !shouldUpdateQuick(qs)) return qs;
            const ind = resolveManagedRunIndicator({
              managedStatus: status,
              currentStage: resolveQuickSessionStage(qs),
              additions: qs.additions,
              deletions: qs.deletions,
              modifiedFiles: qs.modifiedFiles,
              fileStats: qs.fileStats,
              pendingApproval: qs.pendingApproval,
              linkedPr: qs.linkedPr,
              linkedPrs: qs.linkedPrs,
              linkedIssues: qs.linkedIssues,
              issueState: qs.issueState,
              sessionLogs: qs.sessionLogs,
            });
            return ind.shouldUpdate
              ? {
                  ...qs,
                  stage: ind.nextStage ?? qs.stage,
                  status: ind.nextQuickStatus ?? qs.status,
                  summary: ind.nextSummary ?? (isAuthRequiredSummary(qs.summary) ? "" : qs.summary),
                }
              : qs;
          })
        : prev
    );
    setEpics((prev) =>
      prev.some((ep) => ep.items.some((it) => it.id === sid && shouldUpdateEpic(it)))
        ? prev.map((ep) => {
            if (!ep.items.some((it) => it.id === sid && shouldUpdateEpic(it))) return ep;
            const nextItems = ep.items.map((it) => {
              if (it.id !== sid || !shouldUpdateEpic(it)) return it;
              const ind = resolveManagedRunIndicator({
                managedStatus: status,
                currentStage: resolveSubItemStage(it),
                additions: it.additions,
                deletions: it.deletions,
                modifiedFiles: it.modifiedFiles,
                fileStats: it.fileStats,
                pendingApproval: it.pendingApproval,
                linkedPr: it.linkedPr,
                linkedPrs: it.linkedPrs,
                linkedIssues: it.linkedIssues,
                issueState: it.issueState,
                sessionLogs: it.sessionLogs,
              });
              return ind.shouldUpdate
                ? {
                    ...it,
                    stage: ind.nextStage ?? it.stage,
                    health: ind.nextHealth ?? it.health,
                    stateSummary: ind.nextSummary ?? (isAuthRequiredSummary(it.stateSummary) ? "" : it.stateSummary),
                  }
                : it;
            });
            const nextEpic = {
              ...ep,
              stage: computeEpicStageFromItems(nextItems),
              items: nextItems,
            };
            return {
              ...nextEpic,
              mentalContextSnapshot: {
                ...nextEpic.mentalContextSnapshot,
                remainingSummary: summarizeEpicStatuses(nextEpic).remainingSummary,
                lastUpdated: "たった今",
              },
            };
          })
        : prev
    );
  };

  const nextManagedRunFailureMap = (
    previous: Record<string, ManagedRunFailureInfo>,
    key: string,
    nextFailure: ManagedRunFailureInfo | null
  ): Record<string, ManagedRunFailureInfo> => {
    const cur = previous[key];
    if (!nextFailure) {
      if (!cur) return previous;
      const { [key]: _removed, ...rest } = previous;
      return rest;
    }
    if (
      cur &&
      cur.kind === nextFailure.kind &&
      cur.runId === nextFailure.runId &&
      cur.rawStatus === nextFailure.rawStatus &&
      cur.message === nextFailure.message &&
      cur.agent === nextFailure.agent &&
      cur.updatedAtEpochMs === nextFailure.updatedAtEpochMs &&
      cur.updatedAt === nextFailure.updatedAt
    ) {
      return previous;
    }
    return { ...previous, [key]: nextFailure };
  };

  const clearMissingManagedRun = (kind: "goal" | "orchestrator", sid: string) => {
    const key = `${kind}:${sid}`;
    if (kind === "orchestrator") currentOrchestrators.current.delete(sid);
    if (kind === "goal") goalSessionIdsRef.current.delete(sid);
    setManagedRunStates((previous) => {
      if (!(key in previous)) return previous;
      const { [key]: _removed, ...next } = previous;
      return next;
    });
    setManagedRunFailures((previous) => nextManagedRunFailureMap(previous, key, null));
  };

  const trackManagedRunMembership = (
    kind: "goal" | "orchestrator",
    run: { id: string; session_id: string; status: string }
  ) => {
    if (kind === "orchestrator") {
      currentOrchestrators.current.set(run.session_id, run.id);
      return;
    }
    if (["completed", "failed", "cancelled", "stopped"].includes(run.status)) {
      goalSessionIdsRef.current.delete(run.session_id);
    } else {
      goalSessionIdsRef.current.add(run.session_id);
    }
  };

  const handleManagedRunState = (
    kind: "goal" | "orchestrator",
    run: ManagedRunDescriptor | undefined,
    fallbackSessionId?: string
  ) => {
    const sid = run?.session_id ?? fallbackSessionId;
    if (!sid) return;
    if (!run) {
      clearMissingManagedRun(kind, sid);
      return;
    }
    const key = `${kind}:${sid}`;
    trackManagedRunMembership(kind, run);
    const otherKind = kind === "orchestrator" ? "goal" : "orchestrator";
    const otherStatus = managedRunStates[`${otherKind}:${sid}`] ?? "";
    const otherActive = [
      "planning",
      "planning_active",
      "planning_review",
      "ready_subtask",
      "executing_subtask",
      "ready_review",
      "reviewing",
      "ready_work",
      "working",
      "ready_check",
      "checking",
      "finishing",
      "retrying",
    ].includes(otherStatus);
    const status = resolveManagedRunStatus(run);
    setManagedRunStates((previous) => previous[key] === status ? previous : { ...previous, [key]: status });
    const failureInfo = resolveManagedRunFailureInfo(kind, run, status);
    setManagedRunFailures((previous) => nextManagedRunFailureMap(previous, key, failureInfo));
    if (!directTurnsInFlight.current.has(sid) && !otherActive) {
      syncManagedSessionIndicator(sid, status);
    }
    if (run.status !== "paused") {
      clearStoppedSessionSummary(sid);
    }
  };

  const focusGoalAnswerInput = (sessionId: string) => {
    const scope =
      document.querySelector(`.codex-chat-stage[data-session-id="${CSS.escape(sessionId)}"]`) ??
      document;
    const input = scope.querySelector('textarea[aria-label="ゴールへの回答"]');
    if (input instanceof HTMLTextAreaElement) {
      input.scrollIntoView({ behavior: "smooth", block: "center" });
      input.focus();
    }
    setToastMessage("継続ゴールを再開するには、判断や補足を入力して「回答して再開」を押してください");
  };

  const handleManagedRunRetry = async (sessionId: string) => {
    const failure =
      managedRunFailures[`orchestrator:${sessionId}`] ??
      managedRunFailures[`goal:${sessionId}`];
    if (!failure) return;
    if (failure.kind === "goal" && failure.rawStatus === "needs_input") {
      focusGoalAnswerInput(sessionId);
      return;
    }
    try {
      if (failure.kind === "orchestrator") {
        const data = await goalRequest<{ run?: OrchestratorRun }>("/api/orchestrator/action", {
          id: failure.runId,
          action: "resume",
        });
        if (data.run) handleManagedRunState("orchestrator", data.run, sessionId);
        setOrchestratorRefresh((value) => value + 1);
      } else {
        const data = await goalRequest<{ goal?: ContinuousGoal }>("/api/goals/action", {
          id: failure.runId,
          action: "resume",
        });
        if (data.goal) handleManagedRunState("goal", data.goal, sessionId);
        setGoalRefresh((value) => value + 1);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : "再開に失敗しました";
      setToastMessage(`⚠ 管理実行の再開に失敗しました: ${msg}`);
    }
  };

  // Stop a running session subprocess cleanly
  const handleStopSession = async (
    sessionId: string,
    title: string,
    epicId?: string  ,
    instruction?: string  
  ) => {
    if (stopRequestedSessionsRef.current.has(sessionId)) return;
    stopRequestedSessionsRef.current.add(sessionId);
    setStoppingSessionId(sessionId);
    let lastStartedRequest: string | undefined;
    try {
      const response = await apiFetch(`${BRIDGE_BASE_URL}/api/session/stop`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ session_id: sessionId }),
        signal: AbortSignal.timeout(15000),
      });
      const result = await readJsonRecord(response);
      if (!response.ok || result?.["status"] !== "ok") {
        throw new Error(asString(result?.["error"], "停止を確認できませんでした"));
      }
      lastStartedRequest = typeof result["last_started_request"] === "string" ? result["last_started_request"] : undefined;
    } catch (error) {
      setToastMessage(`停止を確認できませんでした: ${error instanceof Error ? error.message : String(error)}`);
      return;
    } finally {
      stopRequestedSessionsRef.current.delete(sessionId);
      setStoppingSessionId((id) => id === sessionId ? undefined : id);
    }
    // Late results from the stopped process must not overwrite its successor.
    directTurnsInFlight.current.delete(sessionId);
    dispatchTurn(sessionId, { type: "clear" });
    streamGenerationsRef.current.delete(sessionId);
    activePollingSessionsRef.current.delete(sessionId);
    setManagedRunStates((previous) => ({ ...previous, [`goal:${sessionId}`]: "paused", [`orchestrator:${sessionId}`]: "paused" }));
    setGoalRefresh((value) => value + 1);
    setOrchestratorRefresh((value) => value + 1);

    const stopEntry: SessionLogEntry = {
      id: `${sessionId}-stop-${Date.now()}`,
      role: "assistant",
      author: "Chiasma",
      timestamp: "",
      content: "セッションの実行を停止しました。追加の指示を送信して再開できます。",
    };

    const stoppedLogs = (logs: SessionLogEntry[] = []) => {
      const turns = logs.map((entry) => {
        if (!entry.queuedTurn) return entry;
        // The bridge may have started this request before the client received its receipt.
        if (lastStartedRequest === entry.id || lastStartedRequest === entry.id + "-fresh") {
          return { ...entry, queuedTurn: undefined };
        }
        if (!entry.queuedTurn.afterOrchestrator) return entry;
        return { ...entry, queuedTurn: { ...entry.queuedTurn, afterOrchestrator: undefined } };
      });
      const stop = turns.some((entry) => entry.queuedTurn)
        ? { ...stopEntry, content: "実行を停止しました。送信待ちのメッセージを順に送ります。" }
        : stopEntry;
      return [
        ...turns,
        ...(instruction ? [{ id: `${stopEntry.id}-user`, role: "user" as const, timestamp: "", content: instruction }] : []),
        stop,
      ];
    };

    if (epicId) {
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id === epicId
            ? {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === sessionId
                    ? {
                        ...it,
                        pendingApproval: undefined,
                        health: "ready_for_review",
                        stateSummary: "実行停止 — 再開または指示待ち",
                        pulseDigest: {
                          ...it.pulseDigest,
                          blockerReason: "手動停止済み",
                        },
                        sessionLogs: stoppedLogs(it.sessionLogs),
                      }
                    : it
                ),
              }
            : ep
        )
      );
    } else {
      setQuickSessions((prev) =>
        prev.map((qs) =>
          qs.id === sessionId
            ? {
                ...qs,
                pendingApproval: undefined,
                status: "idle",
                summary: "実行停止 — 再開または指示待ち",
                pulseDigest: {
                  ...qs.pulseDigest,
                  blockerReason: "手動停止済み",
                },
                sessionLogs: stoppedLogs(qs.sessionLogs),
              }
            : qs
        )
      );
    }
    setToastMessage(`✓ 「${title}」の実行を停止しました`);
  };

  // Worktree / Git Actions are extracted into src/hooks/useWorktreeGitActions.ts (mounted below after handleCompress* / handleSyncAllWorktreesAndPrs).

  // Record thumbs-up / thumbs-down feedback on session output into Harness² Reflection
  const handleFeedbackSessionOutput = (
    title: string,
    positive: boolean
  ) => {
    void recordHarnessReflection(
      positive ? "skills" : "guardrails",
      positive ? "user_thumbs_up" : "user_thumbs_down",
      `「${title}」の出力に対する${positive ? "高評価" : "改善"}フィードバック`,
      positive
        ? `「${title.slice(0, 24)}」の出力粒度・Worktree手順を標準パターンとして維持する`
        : `「${title.slice(0, 24)}」では差分検証と要約の簡潔さをさらに厳格化する`
    );
    setToastMessage(
      positive
        ? "✓ 高評価フィードバックを Harness² Skills に記録しました"
        : "✓ 改善フィードバックを Harness² Guardrails に記録しました"
    );
  };

  // Spawn a separate background worktree session for conflict resolution or CI fix
  const spawnSeparateWorktreeSession = async (
    epicId: string,
    targetItems: EpicSubItem[],
    agent: AgentKind
  ) => {
    if (targetItems.length === 0) return;

    for (const item of targetItems) {
      await syncWorktreeWithBackend(item.id, item.title, epicId, item.worktreePath);
      const itemBranch = formatBranchLabel(
        item.worktreeBranch,
        workspaceInfo.currentBranch
      );
      const baseBranch = formatBranchLabel(workspaceInfo.currentBranch);
      const conflictPrompt = `[${
        AGENT_LABELS[agent].short
      }] 独立Worktree (${itemBranch}) でベースブランチ (${baseBranch}) との差分・コンフリクトを確認し、テストが通るよう解消してください。`;
      const turnId = appendSessionTurn(
        item.id,
        `[${AGENT_LABELS[agent].short}] 別Worktree (${itemBranch}) で解消セッションを起動`,
        agent,
        ""
      );
      void runAgentSessionOnBackend(
        item.id,
        item.title,
        agent,
        conflictPrompt,
        epicId,
        getEffectiveModelForItem(item),
        { turnId }
      );
    }

    setEpics((prev) =>
      prev.map((ep) => {
        if (ep.id !== epicId) return ep;
        const targetIds = new Set(targetItems.map((t) => t.id));
        const updatedItems = ep.items.map((item) => {
          if (!targetIds.has(item.id)) return item;
          return {
            ...item,
            stage: "in_progress" as const,
            health: "running_in_worktree" as const,
            stateSummary: `別セッション (${AGENT_LABELS[agent].name}) でWorktree実行中`,
            nextActionText: "自動処理完了後の差分確認待ち",
            assignedAgent: agent,
            pulseDigest: {
              ...item.pulseDigest,
              conclusionLines: [
                `独立Worktree (${formatBranchLabel(
                  item.worktreeBranch,
                  workspaceInfo.currentBranch
                )}) で ${AGENT_LABELS[agent].name} セッションを起動しました`,
                "Worktree内でタスクを自走中",
              ],
              blockerReason: "Worktreeセッションで自走中",
              options: [],
            },
          };
        });

        return {
          ...ep,
          stage: computeEpicStageFromItems(updatedItems),
          mentalContextSnapshot: {
            headline: `${targetItems
              .map((t) => t.title)
              .join(" / ")} を独立Worktreeの別セッション (${
              AGENT_LABELS[agent].name
            }) で起動しました。`,
            remainingSummary: "Worktreeセッションで自走中です。",
            lastUpdated: "たった今",
          },
          items: updatedItems,
        };
      })
    );

    setToastMessage(
      `${targetItems.map((t) => t.title).join("・")} を別セッション (${
        AGENT_LABELS[agent].name
      }) の独立Worktreeで起動しました`
    );
  };

  // A standalone imperative is an explicit control. Quoted or negated commands are chat.
  function isStopInstruction(text: string) {
    const command = text.trim().replace(/[。.!！]+$/, "").trim();
    if (/^(?:please )?(?:stop|pause)(?: (?:the |this )?(?:task|run|work))?$/i.test(command)) return true;
    const verb = command.replace(/^(?:いったん|一旦|今すぐ)?(?:この)?(?:(?:作業|実行|タスク|セッション)を)?/, "");
    return /^(?:(?:一時停止|停止|中断|中止|ストップ)(?:して)?|止めて|とめて|止まって)(?:ください|下さい)?$/.test(verb);
  }

  // Handle submitting the bottom Conductor prompt bar (works on New Session Landing View, Board, and Individual Session!)
  const handleConductorPromptSubmit = async (e?: React.FormEvent  ) => {
    e?.preventDefault();
    if (!stateLoaded || isSwitchingRepoRef.current || composerStopping || submitPendingRef.current) return;
    if (!promptInput.trim() && !pastedImages.length) return;
    submitPendingRef.current = true;
    setComposerSubmitting(true);
    try {
      await submitComposerMessage();
    } finally {
      submitPendingRef.current = false;
      setComposerSubmitting(false);
    }
  };

  const standardTurnConfig = (): NonNullable<SessionLogEntry["queuedTurn"]> => ({
    ...executionConfig.standard, approval: approvalMode, subagent,
    afterOrchestrator: composerSessionId && (isManagedRunning("orchestrator") || managedPlanQueued)
      ? currentOrchestrators.current.get(composerSessionId) : undefined,
  });

  const resendCancelledTurn = (sessionId: string, turnId: string, epicId?: string  ) => {
    const config = standardTurnConfig();
    const requeue = (logs: SessionLogEntry[] = []) => logs.map((entry) =>
      entry.id === turnId && entry.cancelledBeforeStart
        ? { ...entry, cancelledBeforeStart: undefined, queuedTurn: config }
        : entry);
    if (epicId) {
      setEpics((epics) => epics.map((epic) => epic.id !== epicId ? epic : {
        ...epic, items: epic.items.map((item) => item.id === sessionId
          ? { ...item, sessionLogs: requeue(item.sessionLogs) } : item),
      }));
    } else {
      setQuickSessions((sessions) => sessions.map((session) => session.id === sessionId
        ? { ...session, sessionLogs: requeue(session.sessionLogs) } : session));
    }
  };

  const managedBlockingStatuses = MANAGED_ACTIVE_STATUSES;

  const isSessionManagedActive = (sessionId: string): boolean => {
    const orchStatus = managedRunStates[`orchestrator:${sessionId}`];
    const goalStatus = managedRunStates[`goal:${sessionId}`];
    return (
      (orchStatus !== undefined && managedBlockingStatuses.includes(orchStatus)) ||
      (goalStatus !== undefined && managedBlockingStatuses.includes(goalStatus))
    );
  };

  const stopSessionBeforeImmediateSend = async (
    sessionId: string
  ): Promise<{ ok: boolean; lastStartedRequest?: string | undefined }> => {
    stopRequestedSessionsRef.current.add(sessionId);
    setStoppingSessionId(sessionId);
    let lastStartedRequest: string | undefined;
    try {
      const response = await apiFetch(`${BRIDGE_BASE_URL}/api/session/stop`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ session_id: sessionId }),
        signal: AbortSignal.timeout(15000),
      });
      const result = await readJsonRecord(response);
      if (!response.ok || result?.["status"] !== "ok") {
        throw new Error(asString(result?.["error"], "停止を確認できませんでした"));
      }
      if (typeof result["last_started_request"] === "string") {
        lastStartedRequest = result["last_started_request"];
      }
    } catch (error) {
      setToastMessage(
        `中断して送信できませんでした: ${error instanceof Error ? error.message : String(error)}`
      );
      return { ok: false };
    } finally {
      stopRequestedSessionsRef.current.delete(sessionId);
      setStoppingSessionId((id) => (id === sessionId ? undefined : id));
    }
    directTurnsInFlight.current.delete(sessionId);
    dispatchTurn(sessionId, { type: "clear" });
    streamGenerationsRef.current.delete(sessionId);
    activePollingSessionsRef.current.delete(sessionId);
    setManagedRunStates((previous) => ({
      ...previous,
      [`goal:${sessionId}`]: "paused",
      [`orchestrator:${sessionId}`]: "paused",
    }));
    setGoalRefresh((value) => value + 1);
    setOrchestratorRefresh((value) => value + 1);
    return { ok: true, lastStartedRequest };
  };

  const updateSessionLogsForImmediateSend = (
    sessionId: string,
    turnId: string,
    epicId: string | undefined,
    interruptedRunningTurn: boolean,
    lastStartedRequest: string | undefined
  ) => {
    const updateLogs = (logs: SessionLogEntry[] | undefined) =>
      dequeueTargetTurnForImmediateSend(logs, turnId, {
        interruptedRunningTurn,
        lastStartedRequest,
      });
    if (epicId) {
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id !== epicId
            ? ep
            : {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === sessionId
                    ? { ...it, pendingApproval: undefined, sessionLogs: updateLogs(it.sessionLogs) }
                    : it
                ),
              }
        )
      );
      return;
    }
    setQuickSessions((prev) =>
      prev.map((qs) =>
        qs.id === sessionId
          ? { ...qs, pendingApproval: undefined, sessionLogs: updateLogs(qs.sessionLogs) }
          : qs
      )
    );
  };

  const findQueuedTurnTarget = (
    sessionId: string,
    turnId: string,
    epicId?: string
  ) => {
    const session = epicId
      ? epics.find((e) => e.id === epicId)?.items.find((i) => i.id === sessionId)
      : quickSessions.find((q) => q.id === sessionId);
    const entry = session?.sessionLogs?.find((log) => log.id === turnId);
    const config = entry?.queuedTurn;
    if (!session || !entry || !config) return undefined;
    return { session, entry, config };
  };

  const sendQueuedTurnNow = async (
    sessionId: string,
    turnId: string,
    epicId?: string
  ) => {
    if (stopRequestedSessionsRef.current.has(sessionId)) return;
    const target = findQueuedTurnTarget(sessionId, turnId, epicId);
    if (!target) return;
    const { session, entry, config } = target;
    const ownDispatch = findTurnDispatch(turnDispatchRef.current, sessionId, turnId);
    // 起動中の自分のターンを中断して送り直さない。
    if (ownDispatch?.state === "starting") return;

    const plan = planImmediateQueuedTurnSend({
      agent: config.agent,
      isRunning: isSessionRunningForQueue(session, epicId),
      hasActiveManagedRun: isSessionManagedActive(session.id),
      hasDirectTurnInFlight: directTurnsInFlight.current.has(sessionId),
      hasActivePoller: activePollingSessionsRef.current.has(sessionId),
      backendBusy: ownDispatch?.state === "busy",
    });

    let lastStartedRequest: string | undefined;
    if (plan.interruptRunningTurn) {
      const stopped = await stopSessionBeforeImmediateSend(sessionId);
      if (!stopped.ok) return;
      lastStartedRequest = stopped.lastStartedRequest;
    }

    updateSessionLogsForImmediateSend(
      sessionId,
      turnId,
      epicId,
      plan.interruptRunningTurn,
      lastStartedRequest
    );

    if (lastStartedRequest === entry.id || lastStartedRequest === `${entry.id}-fresh`) {
      return;
    }
    void runAgentSessionOnBackend(
      session.id,
      session.title,
      config.agent,
      entry.content,
      epicId,
      config,
      {
        turnId: entry.id,
        queuedTurn: config,
        includeHandoff: true,
        worktreeMode: session.worktreeMode,
        requeueOnBusy: true,
      }
    );
  };

  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  const submitComposerMessage = async () => {
    if (composerSessionId && stopRequestedSessionsRef.current.has(composerSessionId)) return;
    if (centerMode === "new_session" && stateLoaded && !replyPolishSettings.consentAsked) {
      setReplyPolishConsentOpen(true);
    }
    const trimmedInput = promptInput.trim();
    let submittedImages = [...pastedImages];
    const submittedContext = [...attachedContextItems];
    const rawText = trimmedInput || "添付画像を確認してください";
    if (centerMode === "focus_card" && composerSession && (composerRunning || composerNeedsDecision || managedPlanQueued || pendingTurnCount > 0) &&
        !submittedImages.length && !submittedContext.length && isStopInstruction(trimmedInput)) {
      setPromptInput("");
      await handleStopSession(composerSession.id, composerSession.title, activeQuickSession ? undefined : activeEpic?.id, trimmedInput);
      return;
    }
    const contextTags = [
      ...submittedContext,
      ...submittedImages.map((img) => `image:${img.name}`),
    ];
    const contextPrefix =
      contextTags.length > 0
        ? `[添付コンテキスト: ${contextTags.join(", ")}] `
        : "";
    const leadingMention =
      !goalMode && !orchestratorMode
        ? parseLeadingModelMention(rawText)
        : { cleanedPrompt: rawText };
    const effectiveRawText = leadingMention.cleanedPrompt || rawText;
    const mentionAgent = leadingMention.targetAgent;
    const mentionSpec = mentionAgent
      ? getModelSpecById(undefined, mentionAgent)
      : undefined;
    const turnAgent: AgentKind = mentionAgent ?? selectedAgent;
    const turnModelSpec = mentionSpec ?? getModelSpecById(selectedModelId, selectedAgent);
    const turnModelId = turnModelSpec.id;
    const turnEffort: ReasoningEffort = mentionSpec
      ? mentionSpec.defaultEffort
      : selectedEffort;
    const text = `${contextPrefix}${effectiveRawText}`;
    // Capture the composer selection at submit time (before any await) so a new session
    // is seeded with what was sent, not with whatever the selection becomes later.
    const submittedComposerSettings: ComposerDefaults = {
      executionConfig: executionSettingsRef.current.executionConfig,
      goalMode: executionSettingsRef.current.goalMode,
      approvalMode: approvalModeRef.current,
    };
    if (trimmedInput) {
      pushComposerHistory(trimmedInput, undefined, composerDraftScopeKey);
    }
    setAttachedContextItems([]);
    setPastedImages([]);
    setPromptInput("");
    if (promptTextareaRef.current) {
      promptTextareaRef.current.style.height = "auto";
    }
    const imageWorktreeHint =
      activeQuickSession?.worktreePath ||
      (centerMode === "focus_card" && focusedSubItem?.worktreePath) ||
      workspaceInfo.repoPath;
    const imageSaveResults = await uploadPastedImagesToBackend(
      submittedImages,
      imageWorktreeHint
    );
    const uploadedImagePaths = imageSaveResults.filter(Boolean);
    const submittedChatImages: ChatImageAttachment[] = submittedImages.map(
      (img, idx) => ({
        id: img.id,
        name: img.name,
        savedPath: imageSaveResults[idx] || img.savedPath,
        dataUrl: img.dataUrl,
      })
    );
    // Every mode hands images to the agent by saved path, so an unsaved image would silently
    // reach the agent as a bare label. Keep the draft and let the user resend instead.
    if (uploadedImagePaths.length !== submittedImages.length) {
      setPromptInput(trimmedInput);
      setPastedImages(
        submittedImages.map((img, idx) => ({ ...img, savedPath: imageSaveResults[idx] || img.savedPath }))
      );
      setAttachedContextItems(submittedContext);
      setToastMessage("添付画像を保存できませんでした。もう一度送信してください。");
      return;
    }

    if (goalMode || orchestratorMode) {
      const existingQuick = centerMode === "new_session" ? null : activeQuickSession;
      const existingItem =
        !existingQuick && centerMode === "focus_card" ? focusedSubItem : null;
      const targetEpic = existingItem
        ? activeEpic
        : !existingQuick && centerMode === "table" && activeEpic
        ? activeEpic
        : !existingQuick && draftSessionConfig.targetEpicId
        ? epics.find((epic) => epic.id === draftSessionConfig.targetEpicId)
        : null;
      const existing = existingQuick || existingItem;
      const isOrch = orchestratorMode;
      if (existing) {
        const blockingStatuses = MANAGED_ACTIVE_STATUSES;
        const otherKind = isOrch ? "goal" : "orchestrator";
        const otherStatus = managedRunStates[`${otherKind}:${existing.id}`];
        if (otherStatus && blockingStatuses.includes(otherStatus)) {
          setPromptInput(trimmedInput);
          setPastedImages(submittedImages);
          setAttachedContextItems(submittedContext);
          setToastMessage(
            isOrch
              ? "このセッションでは継続ゴールが実行中のため、オーケストレーターを開始できません"
              : "このセッションではオーケストレーターが実行中のため、継続ゴールを開始できません"
          );
          return;
        }
      }
      const { planner } = executionConfig.orchestrator;
      const draftKey = JSON.stringify([
        isOrch ? "orch" : "goal",
        workspaceInfo.repoPath,
        existing?.id,
        targetEpic?.id,
        text,
        submittedImages.map((img) => img.id),
        activeExecutionSelection,
        subagent,
      ]);
      if (goalDraftRef.current?.key !== draftKey) {
        goalDraftRef.current = {
          key: draftKey,
          id: targetEpic ? `session-${Date.now()}` : `quick-${Date.now()}`,
          requestId: `${isOrch ? "orch" : "goal"}-${Date.now()}-${Math.random()
            .toString(36)
            .slice(2)}`,
        };
      }
      const sessionId = existing?.id || goalDraftRef.current.id;
      const linkedDraftIssue = !existing ? draftSessionConfig.linkedIssue : null;
      const managedIssueFields = buildNewSessionIssueFields(
        linkedDraftIssue,
        targetEpic ? `#${targetEpic.items.length + 1}` : "",
        rawText,
        draftSessionConfig.worktreeMode,
        workspaceInfo.currentBranch || "main"
      );
      const isManagedDefaultTitle = Boolean(existing && isDefaultSessionTitle(existing.title));
      const title = isManagedDefaultTitle
        ? rawText.slice(0, 32)
        : existing?.title || managedIssueFields.title;
      const managedIssueNumber = existing?.issueNumber ?? managedIssueFields.issueNumber;
      const managedBackendPrompt = existing?.issueNumber
        ? enrichFirstTurnPromptWithIssue(
            text,
            {
              number: existing.issueNumber,
              title: existing.title,
              body: existing.issueBody,
              url: existing.issueUrl,
            },
            Boolean(existing.sessionLogs?.length)
          )
        : managedIssueFields.backendPrompt;
      const { modelId, effort, agent: effectiveManagedAgent } = activeExecutionSelection;
      const rank = Date.now();
      let triggerLogId = `${sessionId}-${goalDraftRef.current.requestId}`;
      const normalizedDraftWorktreeMode: "worktree" | "current_branch" =
        draftSessionConfig.worktreeMode === "current_branch" ? "current_branch" : "worktree";
      try {
        submittedImages = submittedImages.map((img, index) => ({
          ...img,
          savedPath: submittedChatImages[index]?.savedPath,
        }));
        let supplement = false;
        let progressReply = "";
        let question = false;
        let queued = false;
        let managedBranch = workspaceInfo.currentBranch || "main";
        let managedPath = existing?.worktreePath || workspaceInfo.repoPath;
        if (isOrch) {
          const previousUser = existing?.sessionLogs?.filter((entry) => entry.role === "user").at(-1);
          const conversationHistory = existing && previousUser && !previousUser.managedRun
            ? buildAgentHandoffPrefix(existing)
            : undefined;
          const { run } = await goalRequest<{ run: OrchestratorRun }>(
            "/api/orchestrator",
            {
              session_id: sessionId,
              epic_id: targetEpic?.id || undefined,
              trigger_log_id: triggerLogId,
              title,
              prompt: managedBackendPrompt,
              message: `${contextPrefix}${rawText}`,
              issue_number: managedIssueNumber,
              conversation_history: conversationHistory,
              orchestrator_agent: planner.agent,
              orchestrator_model: `${planner.modelId}@${planner.effort}`,
              worker_agent: subagent.agent,
              worker_model: subagentModel,
              base_branch: workspaceInfo.currentBranch || "main",
              approval_mode: approvalMode,
              image_paths: uploadedImagePaths,
              worktree_path: existing?.worktreePath,
              ...(!existing ? { worktree_mode: draftSessionConfig.worktreeMode } : {}),
            }
          );
          supplement = run.trigger_log_id !== triggerLogId;
          const submission = run.submissions?.find((entry) => entry.id === triggerLogId);
          question = !!submission?.question;
          queued = run.status === "queued";
          progressReply = question ? "" : submission?.reply || "";
          handleManagedRunState("orchestrator", run);
          managedBranch = run.branch;
          managedPath = run.worktree_path;
        } else {
          const { goal } = await goalRequest<{ goal: ContinuousGoal }>(
            "/api/goals",
            {
              session_id: sessionId,
              epic_id: targetEpic?.id || undefined,
              title,
              prompt: managedBackendPrompt,
              issue_number: managedIssueNumber,
              agent: effectiveManagedAgent,
              base_branch: workspaceInfo.currentBranch || "main",
              model_spec: `${modelId}@${effort}`,
              subagent_agent: subagent.agent,
              subagent_model: subagentModel,
              approval_mode: approvalMode,
              image_paths: uploadedImagePaths,
              worktree_path: existing?.worktreePath,
              ...(!existing ? { worktree_mode: draftSessionConfig.worktreeMode } : {}),
              trigger_log_id: triggerLogId,
              update_existing: true,
              request_id: goalDraftRef.current.requestId,
            }
          );
          // eslint-disable-next-line max-depth -- レガシー処理のネスト構造を維持したまま段階的分割の対象とするため
          if (goal.trigger_log_id) {
            triggerLogId = goal.trigger_log_id;
          }
          handleManagedRunState("goal", goal);
          managedBranch = goal.branch;
          managedPath = goal.worktree_path;
        }
        goalSessionIdsRef.current.add(sessionId);
        const stateMsg = isOrch ? queued ? "先行作業の完了待ち" : "実行計画を作成中" : "達成条件を作成中";
        const initialLog: SessionLogEntry = {
          id: triggerLogId,
          role: "user",
          managedRun: true,
          timestamp: "",
          content: text,
          ...(submittedChatImages.length > 0
            ? { images: submittedChatImages }
            : {}),
        };
        const newLogs: SessionLogEntry[] = [initialLog];
        if (progressReply) {
          newLogs.push({
            id: `${triggerLogId}-reply`,
            role: "assistant",
            author: "オーケストレーター",
            timestamp: "",
            content: progressReply,
            turnId: triggerLogId,
          });
        }
        const appendManagedLogs = (logs: SessionLogEntry[] = []) =>
          logs.some((entry) => entry.id === triggerLogId) ? logs : [...logs, ...newLogs];
        if (!existing) {
          seedSessionComposerSettings(sessionId, submittedComposerSettings);
        }
        if (targetEpic) {
          setEpics((previous) =>
            previous.map((epic) => {
              if (epic.id !== targetEpic.id) return epic;
              const nextItems: EpicSubItem[] = existingItem
                ? epic.items.map((item) =>
                    item.id === sessionId
                      ? {
                          ...releaseSubItemManualCompletion(item),
                          ...(isManagedDefaultTitle ? { title } : {}),
                          stage: resolveRunStartStage(
                            resolveSubItemStage(releaseSubItemManualCompletion(item))
                          ),
                          worktreeBranch: managedBranch,
                          worktreePath: managedPath,
                          stateSummary: supplement ? item.stateSummary : stateMsg,
                          sessionLogs: appendManagedLogs(item.sessionLogs),
                        }
                      : item
                  )
                : [
                    ...epic.items,
                    {
                      id: sessionId,
                      title,
                      prOrIssueCode: managedIssueFields.prOrIssueCode || `#${epic.items.length + 1}`,
                      ...buildIssueStartLinkFields(managedIssueFields),
                      repo: workspaceInfo.repoName || "workspace",
                      stage: "in_progress",
                      health: "ready_for_review",
                      worktreeBranch: managedBranch,
                      worktreePath: managedPath,
                      worktreeMode: normalizedDraftWorktreeMode,
                      stateSummary: stateMsg,
                      nextActionText: stateMsg,
                      additions: 0,
                      deletions: 0,
                      assignedAgent: effectiveManagedAgent,
                      modelId,
                      effort,
                      updatedAtRank: rank,
                      createdAtRank: rank,
                      dateGroup: "今日",
                      sessionLogs: [initialLog],
                      pulseDigest: {
                        conclusionLines: [title, stateMsg],
                        blockerReason: "",
                        options: [],
                      },
                    },
                  ];
              return {
                ...epic,
                stage: computeEpicStageFromItems(nextItems),
                updatedAtRank: rank,
                items: nextItems,
              };
            })
          );
          setActiveEpicId(targetEpic.id);
          setSelectedSubItemId(sessionId);
          setSelectedQuickId(null);
        } else {
          setQuickSessions((previous) =>
            existingQuick
              ? previous.map((item) =>
                  item.id === sessionId
                    ? {
                        ...item,
                        ...(isManagedDefaultTitle ? { title } : {}),
                        worktreeBranch: managedBranch,
                        worktreePath: managedPath,
                        summary: supplement ? item.summary : stateMsg,
                        updatedAtRank: rank,
                        sessionLogs: appendManagedLogs(item.sessionLogs),
                      }
                    : item
                )
              : [
                  {
                    id: sessionId,
                    prOrIssueCode: managedIssueFields.prOrIssueCode || undefined,
                    ...buildIssueStartLinkFields(managedIssueFields),
                    title,
                    agent: effectiveManagedAgent,
                    modelId,
                    effort,
                    stage: "in_progress",
                    status: "idle",
                    worktreeBranch: managedBranch,
                    worktreePath: managedPath,
                    worktreeMode: normalizedDraftWorktreeMode,
                    summary: stateMsg,
                    updatedAtRank: rank,
                    createdAtRank: rank,
                    dateGroup: "今日",
                    sessionLogs: [initialLog],
                    pulseDigest: {
                      conclusionLines: [title, stateMsg],
                      blockerReason: "",
                      options: [],
                    },
                  },
                  ...previous,
                ]
          );
          setSelectedQuickId(sessionId);
          setSelectedSubItemId(null);
        }
        setCenterMode("focus_card");
        if (!existing && linkedDraftIssue) {
          setDraftSessionConfig((prev) => ({ ...prev, linkedIssue: null }));
        }
        if (
          shouldSummarizeInitSession({
            title: existing?.title ?? title,
            isNewSession: !existing,
            issueNumber: managedIssueNumber,
          })
        ) {
          void summarizeSessionWithLightweightModel({
            sessionId,
            epicId: targetEpic?.id,
            mode: "init",
            prompt: rawText,
            branch: managedBranch,
            provisionalTitle: title,
          });
        }
        if (isOrch) {
          setOrchestratorRefresh((v) => v + 1);
          setToastMessage(
            supplement
              ? progressReply || question ? "" : "追加指示を受け付けました"
              : queued ? stateMsg : "✓ オーケストレーターを開始しました（計画とサブエージェント分解を作成中）"
          );
        } else {
          setGoalRefresh((v) => v + 1);
          setToastMessage("✓ 継続ゴールを開始しました（達成条件を作成中）");
        }
        goalDraftRef.current = undefined;
      } catch (err) {
        setPromptInput(trimmedInput);
        setPastedImages(submittedImages);
        setAttachedContextItems(submittedContext);
        setToastMessage(
          err instanceof Error
            ? `${isOrch ? "オーケストレーター" : "継続ゴール"}開始エラー: ${
                err.message
              }`
            : `${
                isOrch ? "オーケストレーター" : "継続ゴール"
              }を開始できませんでした`
        );
      }
      return;
    }

    // 0. New Session Landing Screen ("new_session"): create the session & worktree ONLY NOW on submit (zero garbage if cancelled!)
    if (!activeQuickSession && centerMode === "new_session") {
      const nowRank = Date.now();
      const targetEpic = draftSessionConfig.targetEpicId
        ? epics.find((ep) => ep.id === draftSessionConfig.targetEpicId)
        : null;
      const issueFields = buildNewSessionIssueFields(
        draftSessionConfig.linkedIssue,
        targetEpic ? `#${targetEpic.items.length + 1}` : "",
        rawText,
        draftSessionConfig.worktreeMode,
        workspaceInfo.currentBranch || "main"
      );
      const autoTitle = draftSessionConfig.linkedIssue
        ? issueFields.title
        : rawText.slice(0, 32);
      const newSessionRepoPath = effectiveSessionRepoPath || workspaceInfo.repoPath;
      const newSessionRepoName = newSessionRepoPath
        ? newSessionRepoPath.split("/").pop() || workspaceInfo.repoName || "workspace"
        : workspaceInfo.repoName || "workspace";

      if (targetEpic) {
        const newSubId = `session-${nowRank}`;
        const branchSlug =
          draftSessionConfig.worktreeMode === "isolated_worktree"
            ? issueFields.issueNumber
              ? issueFields.worktreeBranch
              : `feat/task-${nowRank.toString().slice(-4)}`
            : workspaceInfo.currentBranch || "main";
        const effectiveStage: WorkStage =
          draftSessionConfig.targetStage === "todo"
            ? "in_progress"
            : draftSessionConfig.targetStage;

        seedSessionComposerSettings(newSubId, submittedComposerSettings);
        const newSubItem: EpicSubItem = {
          id: newSubId,
          prOrIssueCode: issueFields.prOrIssueCode,
          ...buildIssueStartLinkFields(issueFields),
          title: autoTitle,
          repo: newSessionRepoName,
          repoPath: newSessionRepoPath || undefined,
          stage: effectiveStage,
          stateSummary: `${formatModelEffortBadge(
            selectedModelId,
            selectedEffort,
            selectedAgent
          )} で自走中`,
          nextActionText: "Worktreeでの実行完了待ち",
          health: "running_in_worktree",
          worktreeBranch: branchSlug,
          worktreePath: newSessionRepoPath || workspaceInfo.repoPath,
          additions: 0,
          deletions: 0,
          assignedAgent: selectedAgent,
          modelId: selectedModelId,
          effort: selectedEffort,
          worktreeMode:
            draftSessionConfig.worktreeMode === "current_branch"
              ? "current_branch"
              : "worktree",
          updatedAtRank: nowRank,
          createdAtRank: nowRank,
          dateGroup: "今日",
          pulseDigest: {
            conclusionLines: [
              `目的: ${rawText.slice(0, 48)}`,
              `実行環境: Worktree (${branchSlug}) · ${formatModelEffortBadge(
                selectedModelId,
                selectedEffort,
                selectedAgent
              )}`,
            ],
            blockerReason: "Worktreeで自走中",
            options: [],
          },
          sessionLogs: [
            {
              id: `${newSubId}-u-init`,
              role: "user",
              timestamp: "",
              content: text,
              ...(submittedChatImages.length > 0
                ? { images: submittedChatImages }
                : {}),
            },
          ],
        };

        const shouldAutoRenameEpic =
          targetEpic.name === "新規Epic" && targetEpic.items.length === 0;

        setEpics((prev) =>
          prev.map((ep) => {
            if (ep.id !== targetEpic.id) return ep;
            const nextItems = [...ep.items, newSubItem];
            return {
              ...ep,
              name: shouldAutoRenameEpic ? autoTitle : ep.name,
              stage: computeEpicStageFromItems(nextItems),
              updatedAtRank: nowRank,
              items: nextItems,
            };
          })
        );

        setActiveEpicId(targetEpic.id);
        setSelectedQuickId(null);
        setSelectedSubItemId(newSubId);
        setCenterMode("focus_card");
        if (draftSessionConfig.linkedIssue) {
          setDraftSessionConfig((prev) => ({ ...prev, linkedIssue: null }));
        }

        if (!issueFields.issueNumber) {
          void summarizeSessionWithLightweightModel({
            sessionId: newSubId,
            epicId: targetEpic.id,
            mode: "init",
            prompt: rawText,
            branch: branchSlug,
            updateEpicTitle: shouldAutoRenameEpic,
            provisionalTitle: autoTitle,
          });
        }

        void runAgentSessionOnBackend(
          newSubId,
          autoTitle,
          turnAgent,
          issueFields.backendPrompt,
          targetEpic.id,
          mentionSpec
            ? { modelId: turnModelId, effort: turnEffort }
            : executionConfig.standard,
          {
            worktreeMode: draftSessionConfig.worktreeMode,
            imagePaths: uploadedImagePaths,
            turnId: `${newSubId}-u-init`,
            issueNumber: issueFields.issueNumber,
            targetRepoPath: newSessionRepoPath || undefined,
          }
        );
        setToastMessage(
          `✓ [${targetEpic.name}] に新しいセッションを作成しました`
        );
        return;
      } else {
        // Standalone Quick Session created from Landing View
        const newId = `quick-${nowRank}`;
        const branchSlug =
          draftSessionConfig.worktreeMode === "isolated_worktree"
            ? issueFields.issueNumber
              ? issueFields.worktreeBranch
              : `feat/session-${nowRank.toString().slice(-4)}`
            : workspaceInfo.currentBranch || "main";
        const newQuick: QuickStandaloneSession = {
          id: newId,
          prOrIssueCode: issueFields.prOrIssueCode || undefined,
          ...buildIssueStartLinkFields(issueFields),
          title: autoTitle,
          agent: selectedAgent,
          modelId: selectedModelId,
          effort: selectedEffort,
          worktreeMode:
            draftSessionConfig.worktreeMode === "current_branch"
              ? "current_branch"
              : "worktree",
          stage: "in_progress",
          status: "running",
          worktreeBranch: branchSlug,
          worktreePath: newSessionRepoPath || workspaceInfo.repoPath,
          repo: newSessionRepoName,
          repoPath: newSessionRepoPath || undefined,
          summary: `${formatModelEffortBadge(
            selectedModelId,
            selectedEffort,
            selectedAgent
          )} で実行中`,
          updatedAtRank: nowRank,
          createdAtRank: nowRank,
          dateGroup: "今日",
          pulseDigest: {
            conclusionLines: [
              `目的: ${rawText.slice(0, 48)}`,
              `実行環境: Worktree (${branchSlug}) · ${formatModelEffortBadge(
                selectedModelId,
                selectedEffort,
                selectedAgent
              )}`,
            ],
            blockerReason: "自走中",
            options: [],
          },
          sessionLogs: [
            {
              id: `${newId}-u-init`,
              role: "user",
              timestamp: "",
              content: text,
              ...(submittedChatImages.length > 0
                ? { images: submittedChatImages }
                : {}),
            },
          ],
        };

        seedSessionComposerSettings(newId, submittedComposerSettings);
        setQuickSessions((prev) => [newQuick, ...prev]);
        setSelectedQuickId(newId);
        setSelectedSubItemId(null);
        setCenterMode("focus_card");
        if (draftSessionConfig.linkedIssue) {
          setDraftSessionConfig((prev) => ({ ...prev, linkedIssue: null }));
        }

        if (!issueFields.issueNumber) {
          void summarizeSessionWithLightweightModel({
            sessionId: newId,
            mode: "init",
            prompt: rawText,
            branch: branchSlug,
            provisionalTitle: autoTitle,
          });
        }

        void runAgentSessionOnBackend(
          newId,
          autoTitle,
          turnAgent,
          issueFields.backendPrompt,
          undefined,
          mentionSpec
            ? { modelId: turnModelId, effort: turnEffort }
            : executionConfig.standard,
          {
            worktreeMode: draftSessionConfig.worktreeMode,
            imagePaths: uploadedImagePaths,
            turnId: `${newId}-u-init`,
            issueNumber: issueFields.issueNumber,
            targetRepoPath: newSessionRepoPath || undefined,
          }
        );
        setToastMessage(
          `✓ 新しい単発セッションを起動しました`
        );
        return;
      }
    }

    const baseTurnConfig = standardTurnConfig();
    const queuedConfig: NonNullable<SessionLogEntry["queuedTurn"]> = mentionSpec
      ? {
          ...baseTurnConfig,
          agent: turnAgent,
          modelId: turnModelId,
          effort: turnEffort,
        }
      : baseTurnConfig;
    const waitingForTurn = composerRunning || composerNeedsDecision || managedPlanQueued || pendingTurnCount > 0 ||
      (composerSession?.pendingApproval && !composerSession.pendingApproval.resolved);
    // 1. Standalone Quick Session: append turn, auto-title if default via Lightweight Model, and run on backend
    if (activeQuickSession) {
      const isDefaultTitle =
        activeQuickSession.title === "新規調査・修正セッション" ||
        activeQuickSession.title === "新規セッション";
      const resolvedTitle = isDefaultTitle
        ? effectiveRawText.slice(0, 32)
        : activeQuickSession.title;

      const shouldUpdateQuickState = !waitingForTurn && !mentionSpec;
      if (shouldUpdateQuickState) setQuickSessions((prev) =>
        prev.map((q) =>
          q.id === activeQuickSession.id
            ? {
                ...q,
                title: resolvedTitle,
                agent: selectedAgent,
                modelId: selectedModelId,
                effort: selectedEffort,
                pendingApproval: undefined,
                externalSessionAgent: q.externalSessionId
                  ? q.externalSessionAgent ?? q.agent
                  : q.externalSessionAgent,
              }
            : q
        )
      );

      appendSessionTurn(
        activeQuickSession.id,
        text,
        turnAgent,
        "",
        undefined,
        undefined,
        submittedChatImages,
        queuedConfig
      );
      void extractDeltaReflectionFromPrompt(activeQuickSession.id, rawText);
      if (isDefaultTitle && !activeQuickSession.issueNumber) {
        void summarizeSessionWithLightweightModel({
          sessionId: activeQuickSession.id,
          mode: "init",
          prompt: rawText,
          branch: activeQuickSession.worktreeBranch,
          provisionalTitle: resolveProvisionalTitle({
            appliedToState: shouldUpdateQuickState,
            resolvedTitle,
            currentTitle: activeQuickSession.title,
          }),
        });
      }
      return;
    }

    // 2. Individual Epic Sub-Session Detail screen: append turn, consume unread EpicSharedBoard delta at turn boundary, and run on backend
    if (centerMode === "focus_card" && focusedSubItem && activeEpic) {
      const effectiveAgent = selectedAgent;
      const isDefaultSubTitle =
        focusedSubItem.title === "新規セッション" ||
        focusedSubItem.title === "新規サブセッション";
      const resolvedTitle = isDefaultSubTitle
        ? rawText.slice(0, 32)
        : focusedSubItem.title;

      const effectivePromptText = text;

      // If prompt explicitly shares a cross-session rule/contract (`共有:` or `@board`), upsert to EpicSharedBoard for sibling sessions
      if (/^(@board|共有[:：])/i.test(rawText)) {
        const cleanRule = rawText.replace(/^(@board|共有[:：])\s*/i, "");
        upsertEpicBoardEntry(activeEpic.id, {
          slot: "contract",
          key: focusedSubItem.prOrIssueCode || focusedSubItem.id,
          summary: cleanRule,
          updatedBy: `${focusedSubItem.prOrIssueCode} (Prompt)`,
          sourceSubItemId: focusedSubItem.id,
        });
      }

      const shouldUpdateSubState = !waitingForTurn && !mentionSpec;
      if (shouldUpdateSubState) setEpics((prev) =>
        prev.map((ep) =>
          ep.id === activeEpic.id
            ? {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === focusedSubItem.id
                    ? {
                        ...it,
                        title: resolvedTitle,
                        assignedAgent: effectiveAgent,
                        modelId: selectedModelId,
                        effort: selectedEffort,
                        pendingApproval: undefined,
                        externalSessionAgent: it.externalSessionId
                          ? it.externalSessionAgent ?? it.assignedAgent
                          : it.externalSessionAgent,
                      }
                    : it
                ),
              }
            : ep
        )
      );

      appendSessionTurn(
        focusedSubItem.id,
        effectivePromptText,
        turnAgent,
        "",
        undefined,
        undefined,
        submittedChatImages,
        queuedConfig
      );
      void extractDeltaReflectionFromPrompt(focusedSubItem.id, rawText);
      if (isDefaultSubTitle && !focusedSubItem.issueNumber) {
        void summarizeSessionWithLightweightModel({
          sessionId: focusedSubItem.id,
          epicId: activeEpic.id,
          mode: "init",
          prompt: rawText,
          branch: focusedSubItem.worktreeBranch,
          provisionalTitle: resolveProvisionalTitle({
            appliedToState: shouldUpdateSubState,
            resolvedTitle,
            currentTitle: focusedSubItem.title,
          }),
        });
      }
      return;
    }

    // 3. Single-Epic Kanban Board: upsert to EpicSharedBoard (`共有:` / `@board`) or create & launch a new sub-session
    if (activeEpic) {
      if (/^(@board|共有[:：]|方針[:：])/i.test(rawText)) {
        const cleanBody = rawText.replace(/^(@board|共有[:：]|方針[:：])\s*/i, "");
        const conductorBadge = formatModelEffortBadge(
          defaultConductorModelId,
          defaultConductorEffort,
          defaultConductorAgent
        );
        upsertEpicBoardEntry(activeEpic.id, {
          slot: rawText.startsWith("方針") ? "decision" : "contract",
          key: `epic-${Date.now().toString().slice(-3)}`,
          summary: cleanBody,
          updatedBy: `Epic Conductor (${conductorBadge})`,
        });
        setToastMessage(
          `✓ Epic共有ボードを Conductor (${conductorBadge}) で更新しました（自走中セッションは中断せず、次ステップ境界で差分同期されます）`
        );
        setPromptInput("");
        return;
      }

      if (
        (rawText.includes("コンフリクト") || rawText.includes("別セッション")) &&
        activeEpic.items.length > 0
      ) {
        const conflictItems = activeEpic.items.filter(
          (i) => i.health === "draft_conflict"
        );
        const targets =
          conflictItems.length > 0
            ? conflictItems
            : activeEpic.items.slice(0, 1);
        void spawnSeparateWorktreeSession(activeEpic.id, targets, selectedAgent);
        setPromptInput("");
        return;
      }

      // Create a new sub-session in "in_progress" for this prompt and start it on a real worktree
      const currentBoard = getEffectiveEpicBoard(activeEpic);
      const newSubId = `session-${Date.now()}`;
      seedSessionComposerSettings(newSubId, submittedComposerSettings);
      const subTitle = rawText.slice(0, 32);
      const branchSlug = `feat/task-${Date.now().toString().slice(-4)}`;
      const epicSubRepoPath = activeEpic.repoPath || workspaceInfo.repoPath;
      const newSubItem: EpicSubItem = {
        id: newSubId,
        prOrIssueCode: `#${activeEpic.items.length + 1}`,
        title: subTitle,
        repo:
          (epicSubRepoPath && epicSubRepoPath.split("/").pop()) ||
          workspaceInfo.repoName ||
          "workspace",
        repoPath: epicSubRepoPath || undefined,
        stage: "in_progress",
        syncedBoardRev: currentBoard.rev,
        stateSummary: `${formatModelEffortBadge(
          selectedModelId,
          selectedEffort,
          selectedAgent
        )} で自走中`,
        nextActionText: "Worktreeでの実行完了待ち",
        health: "running_in_worktree",
        worktreeBranch: branchSlug,
        worktreePath: epicSubRepoPath || undefined,
        additions: 0,
        deletions: 0,
        assignedAgent: selectedAgent,
        modelId: selectedModelId,
        effort: selectedEffort,
        updatedAtRank: Date.now(),
        createdAtRank: Date.now(),
        dateGroup: "今日",
        pulseDigest: {
          conclusionLines: [
            `目的: ${rawText.slice(0, 48)}`,
            `実行環境: Worktree (${branchSlug}) · ${formatModelEffortBadge(
              selectedModelId,
              selectedEffort,
              selectedAgent
            )}`,
          ],
          blockerReason: "Worktreeで自走中",
          options: [],
        },
        sessionLogs: [
          {
            id: `${newSubId}-u-init`,
            role: "user",
            timestamp: "",
            content: text,
            ...(submittedChatImages.length > 0
              ? { images: submittedChatImages }
              : {}),
          },
        ],
      };

      const shouldAutoRenameEpic =
        activeEpic.name === "新規機能の設計・Worktree分割検証" ||
        activeEpic.name === "新規Epic";

      setEpics((prev) =>
        prev.map((ep) => {
          if (ep.id !== activeEpic.id) return ep;
          const nextItems = [...ep.items, newSubItem];
          return {
            ...ep,
            name: shouldAutoRenameEpic ? subTitle : ep.name,
            stage: computeEpicStageFromItems(nextItems),
            updatedAtRank: Date.now(),
            items: nextItems,
          };
        })
      );

      void summarizeSessionWithLightweightModel({
        sessionId: newSubId,
        epicId: activeEpic.id,
        mode: "init",
        prompt: rawText,
        branch: branchSlug,
        updateEpicTitle: shouldAutoRenameEpic,
        provisionalTitle: subTitle,
      });
      void runAgentSessionOnBackend(
        newSubId,
        subTitle,
        turnAgent,
        text,
        activeEpic.id,
        mentionSpec
          ? { modelId: turnModelId, effort: turnEffort }
          : executionConfig.standard,
        {
          worktreeMode: "worktree",
          imagePaths: uploadedImagePaths,
          turnId: `${newSubId}-u-init`,
          targetRepoPath: activeEpic.repoPath || undefined,
        }
      );
      setToastMessage(
        `✓ 新しいWorktreeセッションを作成しました`
      );
    }
  };

  // Record a Harness² Experience Reflection lesson and evolve the target component
  const recordHarnessReflection = async (
    componentSlug: string,
    triggerSource: string,
    summary: string,
    patchRule: string
  ) => {
    if (!autoReflectionEnabled) return;
    const nowStr = new Date().toISOString();
    const localLesson: HarnessLessonItem = {
      id: `lesson-${Date.now()}`,
      targetComponent: componentSlug,
      triggerSource,
      summary,
      appliedPatch: patchRule,
      createdAt: nowStr,
    };

    setHarnessComponents((prev) =>
      prev.map((c) =>
        c.kind === componentSlug && !c.content.includes(patchRule)
          ? {
              ...c,
              content: `${c.content.trimEnd()}\n• ${patchRule}`,
              version: c.version + 1,
              updatedBy: `Reflection (${triggerSource})`,
            }
          : c
      )
    );
    setHarnessLessons((prev) => [localLesson, ...prev]);

    try {
      await apiFetch(`${BRIDGE_BASE_URL}/api/harness/reflect`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          component: componentSlug,
          trigger_source: triggerSource,
          summary,
          patch_rule: patchRule,
        }),
      });
    } catch {
      // Offline fallback already applied in state
    }
  };

  // ⑤ Delta Reflection: Silently extract coding preferences / guardrails from human follow-up corrections
  const extractDeltaReflectionFromPrompt = async (
    sessionId: string,
    rawPrompt: string
  // eslint-disable-next-line complexity -- レガシー巨大ハンドラ・状態更新ロジックの段階的分割対象のため
  ) => {
    if (!autoReflectionEnabled || !deltaReflectionEnabled) return;
    const trimmed = rawPrompt.trim();
    if (trimmed.length < 4) return;
    const isCorrectionOrPreference =
      /じゃなく|ではなく|ではなくて|にして|優先|統一|禁止|使わない|使うよう|避けて|early return|Result|型|エラー処理|シンプル|不要|戻して|直して/i.test(
        trimmed
      );
    if (!isCorrectionOrPreference) return;

    const initialComp: HarnessComponentKind = /禁止|使わない|避けて|絶対/i.test(
      trimmed
    )
      ? "guardrails"
      : "memory";
    let finalComp: HarnessComponentKind = initialComp;
    let finalSummary = "人間の手直し・修正指示から暗黙知を自動抽出";
    let finalRule =
      trimmed.length > 56 ? `${trimmed.slice(0, 56)}…` : trimmed;
    let lessonId = `lesson-delta-${Date.now()}`;
    let nowStr = new Date().toISOString();

    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/harness/reflect`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          component: initialComp,
          trigger_source: "delta_reflection",
          summary: finalSummary,
          patch_rule: trimmed,
          model_id: lightweightModelId,
          effort: lightweightEffort,
        }),
      });
      const data = await readJsonRecord(res);
      const lessonObj = isJsonRecord(data?.["lesson"]) ? data["lesson"] : null;
      if (data && data["status"] === "ok" && lessonObj) {
        const comp = lessonObj["targetComponent"];
        if (
          comp === "system_prompt" ||
          comp === "guardrails" ||
          comp === "memory" ||
          comp === "skills" ||
          comp === "tool_guidance" ||
          comp === "scripts" ||
          comp === "subagents" ||
          comp === "plugins" ||
          comp === "permissions"
        ) {
          finalComp = comp;
        }
        if (typeof lessonObj["summary"] === "string" && lessonObj["summary"]) {
          finalSummary = lessonObj["summary"];
        }
        if (typeof lessonObj["appliedPatch"] === "string" && lessonObj["appliedPatch"]) {
          finalRule = lessonObj["appliedPatch"];
        }
        if (typeof lessonObj["id"] === "string" && lessonObj["id"]) {
          lessonId = lessonObj["id"];
        }
        if (typeof lessonObj["createdAt"] === "string" && lessonObj["createdAt"]) {
          nowStr = lessonObj["createdAt"];
        }
      }
    } catch {
      // Fallback to local rule extraction if bridge offline
    }

    const localLesson: HarnessLessonItem = {
      id: lessonId,
      targetComponent: finalComp,
      triggerSource: "delta_reflection",
      summary: finalSummary,
      appliedPatch: finalRule,
      createdAt: nowStr,
    };

    setHarnessComponents((prev) =>
      prev.map((c) =>
        c.kind === finalComp && !c.content.includes(finalRule)
          ? {
              ...c,
              content: `${c.content.trimEnd()}\n• ${finalRule}`,
              version: c.version + 1,
              updatedBy: "Delta Reflection",
            }
          : c
      )
    );
    setHarnessLessons((prev) => [localLesson, ...prev]);
    setLatestDeltaNotice({
      sessionId,
      lessonId,
      componentSlug: finalComp,
      ruleText: finalRule,
    });
  };

  const createPrFromWorktreeRef = useRef<
    (opts: {
      title: string;
      branch: string;
      sessionId?: string | undefined;
      epicId?: string | undefined;
    }) => Promise<void>
  >(async () => {});

  const handleSendPrConflictFix = useCallback(
    async (
      target: LinkedSessionTarget,
      pr: GitHubPrDetail
    ): Promise<SendPrConflictFixResult> => {
      const { session, repoPath, sessionLabel } = resolveTargetSessionInfo({
        epics,
        quickSessions,
        target,
        fallbackRepoPath: workspaceInfo.repoPath,
      });
      const epicId = target.kind === "epic_sub_item" ? target.epicId : undefined;
      const isRunning = session
        ? isSessionRunningForQueue(session, epicId) ||
          directTurnsInFlight.current.has(session.id) ||
          activePollingSessionsRef.current.has(session.id)
        : false;
      const check = validateSessionForPrConflictFix({ session, pr, isRunning });
      if (!check.ok || !session) {
        return { ok: false, error: check.ok ? "送信先のセッションが見つかりません。" : check.error };
      }
      if (!repoPath) {
        return { ok: false, error: "リポジトリパスを特定できませんでした。" };
      }
      const fetched = await fetchBaseForConflictFix({
        repoPath,
        worktreePath: session.worktreePath,
        baseBranch: pr.baseRefName,
      });
      if (!fetched.ok) {
        return {
          ok: false,
          error: `ベースの取得に失敗しました: ${fetched.error ?? "原因不明"}`,
        };
      }
      const nowMs = Date.now();
      const queuedWhileRunning =
        isRunning || findNextQueuedTurnEntry(session.sessionLogs) !== undefined;
      patchSessionWithManualConflictFix({
        target,
        pr,
        isRunning,
        nowMs,
        setQuickSessions,
        setEpics,
      });
      return { ok: true, target, sessionLabel, queuedWhileRunning };
    },
    [epics, quickSessions, workspaceInfo.repoPath]
  );

  const {
    rescanningToolchains,
    handleRescanToolchains,
    handleSyncGitHubIssuesAndPrs,
    handleAssignIssueToEpicLane,
    handleStartQuickSessionFromIssue,
    handleStartIssueSubSession,
    handleLinkIssueToSession,
    handleLinkIssueToCurrentSession,
    handleUnlinkIssueFromCurrentSession,
    handleUnlinkIssueFromSession,
    handleLinkPrToSession,
    handleUnlinkPrFromSession,
    handleLinkPrToCurrentSession,
    handleUnlinkPrFromCurrentSession,
    handleSyncAllWorktreesAndPrs,
    syncSessionPrAndIssueLinks,
    handleVerifyWorktreeWithHarness,
    handleSyncHarnessComponentToBackend,
    handleSelfHealPrOrItem,
    handleUndoDeltaReflection,
    handleRunProposeProbeCompose,
  } = useHarnessAndGitHub({
    stateLoaded,
    isSwitchingRepoRef,
    repoEpochRef,
    epics,
    setEpics,
    activeEpic,
    activeQuickSession,
    focusedSubItem,
    centerMode,
    quickSessions,
    setQuickSessions,
    compressedCapsules,
    setCompressedCapsules,
    setSelectedQuickId,
    setSelectedSubItemId,
    setCenterMode,
    runAgentSessionOnBackend,
    workspaceInfo,
    setWorkspaceInfo,
    defaultWorkerAgent,
    defaultWorkerModelId,
    defaultWorkerEffort,
    defaultReviewerAgent,
    defaultReviewerModelId,
    defaultReviewerEffort,
    shadowReviewEnabled,
    autoSelfHealEnabled,
    autoPushAfterHeal,
    harnessComponents,
    setHarnessComponents,
    setHarnessLessons,
    latestDeltaNotice,
    setLatestDeltaNotice,
    setLatestPpcResult,
    setSyncingWorktrees,
    setHealingTargetId,
    setRunningPpc,
    setToolchains,
    setToastMessage,
    recordHarnessReflection,
    createPrFromWorktree: (opts) => createPrFromWorktreeRef.current(opts),
  });

  syncSessionPrAndIssueLinksRef.current = () => {
    void syncSessionPrAndIssueLinks();
  };
  useLinkedWorkWatch({
    stateLoaded,
    isSwitchingRepoRef,
    epics,
    quickSessions,
    syncLinks: syncSessionPrAndIssueLinks,
    residentAgentEnabled: activeProjectResidentEnabled,
  });
  useWorktreeReclaim({
    stateLoaded,
    isSwitchingRepoRef,
    epics,
    quickSessions,
    compressedCapsules,
    managedRunStates,
    selectedQuickId,
    selectedSubItemId,
    activePollingSessionsRef,
  });

  const handleSetPrAutopilotMode = useCallback(
    (mode: PrAutopilotMode) => {
      const targetId = activeQuickSession?.id ?? focusedSubItem?.id;
      if (!targetId) return;
      const apply = <T extends QuickStandaloneSession | EpicSubItem>(s: T): T =>
        s.id === targetId
          ? { ...s, prAutopilot: { mode, state: s.prAutopilot?.state ?? createInitialPrAutopilotState() } }
          : s;
      setQuickSessions((prev) => prev.map(apply));
      setEpics((prev) => prev.map((ep) => ({ ...ep, items: ep.items.map(apply) })));
      setToastMessage(`PR 自動対応を「${prAutopilotModeLabel(mode)}」にしました`);
    },
    [activeQuickSession?.id, focusedSubItem?.id]
  );

  usePrAutopilot({
    stateLoaded,
    isSwitchingRepoRef,
    repoEpochRef,
    repoPath: workspaceInfo.repoPath,
    epics,
    quickSessions,
    setEpics,
    setQuickSessions,
    managedRunStates,
    directTurnsInFlight,
    activePollingSessionsRef,
    stopRequestedSessionsRef,
    syncSessionPrAndIssueLinks,
    residentAgentEnabled: activeProjectResidentEnabled,
  });

  const sessionCompletion = useSessionManualCompletion({
    activeEpicId: activeEpic?.id,
    activeQuickSession,
    focusedSubItem,
    managedRunStates,
    setEpics,
    setQuickSessions,
    setToastMessage,
    showToastWithAction,
  });

  const sessionPrAutopilot = useMemo(
    () => buildSessionPrAutopilotProps(activeQuickSession ?? focusedSubItem, handleSetPrAutopilotMode),
    [activeQuickSession, focusedSubItem, handleSetPrAutopilotMode]
  );

  useEffect(() => {
    if (!stateLoaded || !workspaceInfo.repoPath || isSwitchingRepoRef.current) return;
    syncSessionPrAndIssueLinksRef.current();
  }, [stateLoaded, workspaceInfo.repoPath]);

  useEffect(() => {
    if (!stateLoaded || !isSessionMenuOpen || isSwitchingRepoRef.current) return;
    syncSessionPrAndIssueLinksRef.current();
  }, [stateLoaded, isSessionMenuOpen]);

  useEffect(() => {
    if (!stateLoaded || centerMode !== "github_issues" || isSwitchingRepoRef.current) return;
    syncSessionPrAndIssueLinksRef.current();
  }, [stateLoaded, centerMode]);

  // ================= EPIC SHARED WHITEBOARD (IN-MEMORY SCHEMA + REV OFFSET SYNC) =================
  const getEffectiveEpicBoard = (ep: EpicGroup): EpicSharedBoard => {
    if (ep.sharedBoard) return ep.sharedBoard;
    const seedEntries: EpicBoardEntry[] = ep.items
      .filter((i) => i.stage !== "todo")
      .slice(0, 3)
      .map((i, idx) => ({
        key: i.prOrIssueCode || `sub-${idx + 1}`,
        slot: i.health === "needs_decision" ? "decision" : "contract",
        summary: [i.title, i.pulseDigest.conclusionLines[0] || i.stateSummary]
          .filter(Boolean)
          .join(": "),
        updatedBy: [i.prOrIssueCode, `(${AGENT_LABELS[i.assignedAgent].short})`]
          .filter(Boolean)
          .join(" "),
        rev: 1,
      }));
    return {
      rev: 1,
      intent: ep.mentalContextSnapshot.headline || ep.name,
      entries: seedEntries,
    };
  };

  // EpicSharedBoard & Kanban handlers are extracted into src/hooks/useEpicSharedBoardAndKanban.ts (mounted below).

  const {
    handleArchiveEpic,
    handleCompressQuickSession,
    handleCompressSubItem,
    handleRunSmartArchiveSweep,
    handleHydrateCapsule,
    handlePermanentDeleteCapsule,
    handleClearAllArchives,
    handleTogglePinQuickSession,
  } = useSmartArchive({
    stateLoaded,
    autoArchiveIdleHours,
    epics,
    setEpics,
    quickSessions,
    setQuickSessions,
    compressedCapsules,
    setCompressedCapsules,
    setArchiveTargetCapsules,
    activeEpicId,
    setActiveEpicId,
    selectedQuickId,
    setSelectedQuickId,
    selectedSubItemId,
    setSelectedSubItemId,
    centerMode,
    setCenterMode,
    selectedAgent,
    projectsPayload,
    workspaceInfo,
    setArchiveDrawerOpen,
    setToastMessage,
    showToastWithAction,
    setConfirmDialogState,
    activePollingSessionsRef,
    streamGenerationsRef,
    fetchProjectsPayload,
    stopAndCleanupSessionOnBackend: (sessionId, opts) =>
      stopAndCleanupSessionOnBackend(sessionId, opts),
    summarizeSessionWithLightweightModel,
  });

  const {
    handleOpenInExternalApp,
    handleOpenDiffModal,
    handleCommitWorktree,
    handleCreatePrFromWorktree,
    handleMergeWorktreeToBase,
  } = useWorktreeGitActions({
    workspaceInfo,
    epics,
    setEpics,
    quickSessions,
    setQuickSessions,
    activeEpicId: activeEpic?.id,
    selectedAgent,
    autoCleanMergedWorktree,
    autoSmartArchiveEnabled,
    setDiffModalState,
    setToastMessage,
    setRightCommitMessage: sessionUi.bound.setRightCommitMessage,
    appendSessionTurn,
    handleSyncAllWorktreesAndPrs,
    handleCompressSubItem,
    handleCompressQuickSession,
  });
  createPrFromWorktreeRef.current = handleCreatePrFromWorktree;


  const { ingestBoardMutations, proposalHandlers } = useSessionProposals({
    quickSessions,
    epics,
    setQuickSessions,
    setEpics,
    workspaceInfo,
    newSessionModel: () => normalizeExecutionConfig(globalDefaultsRef.current.executionConfig).standard,
    seedSessionComposerSettings,
    appendSessionTurn,
    standardTurnConfig,
    runAgentSessionOnBackend,
    setSelectedQuickId,
    setSelectedSubItemId,
    setActiveEpicId,
    setCenterMode,
    setToastMessage,
    showToastWithAction,
  });
  const handleBoardMutations = useCallback(
    (mutations: readonly unknown[]) => {
      ingestBoardMutations(mutations);
      const hasChiaUpdate = mutations.some(
        (m) => isJsonRecord(m) && m["kind"] === "chia_activity_updated"
      );
      if (hasChiaUpdate) {
        void refreshResidentState();
      }
    },
    [ingestBoardMutations, refreshResidentState]
  );

  const {
    fetchAndMergeEpicBoardFromBackend,
    handleGraduateEpicBoardEntry,
    upsertEpicBoardEntry,
    removeEpicBoardEntry,
    handleDecisionOptionClick,
    handleBundleQuickSessionIntoEpic,
    handleMoveSubItemBetweenEpics,
    handleReorderEpicTiles,
    handleMoveSubItemOnKanban,
    handleMarkPrReady,
  } = useEpicSharedBoardAndKanban({
    stateLoaded,
    onBoardMutations: handleBoardMutations,
    epics,
    setEpics,
    activeEpicId,
    setActiveEpicId,
    activeEpic,
    selectedQuickId,
    setSelectedQuickId,
    setSelectedSubItemId,
    centerMode,
    setCenterMode,
    epicBoardPopoverOpen,
    workspaceInfo,
    setQuickSessions,
    setEpicSubCollapsedMap,
    setHarnessComponents,
    setToastMessage,
    isSwitchingRepoRef,
    shadowReviewEnabled,
    autoReflectionEnabled,
    getEffectiveEpicBoard,
    getEffectiveAgentForItem,
    spawnSeparateWorktreeSession,
    appendSessionTurn,
    handleCreatePrFromWorktree,
    runAgentSessionOnBackend,
    recordHarnessReflection,
    syncWorktreeWithBackend,
    handleVerifyWorktreeWithHarness,
  });

  // Start inline editing a title (Epic, Sub-Item, or Quick Session)
  const startEditingTitle = (
    target: {
      kind: "project" | "epic" | "sub_item" | "quick";
      id: string;
      epicId?: string | undefined;
      surface?: "sidebar" | "main" | undefined;
    },
    currentTitle: string,
    e?: React.MouseEvent  
  ) => {
    if (e) {
      e.stopPropagation();
      e.preventDefault();
    }
    setEditingTitleTarget(target);
    setEditingTitleDraft(currentTitle);
  };

  const workEntityDispatch = useWorkEntityDispatch({
    activeProjectId: activeProject?.id,
    quickSessions,
    epics,
    openChiaWorkspace: handleOpenChiaWorkspace,
    openSession: (sessionId, epicId) => {
      if (epicId) {
        setActiveEpicId(epicId);
        setSelectedQuickId(null);
        setSelectedSubItemId(sessionId);
      } else {
        setSelectedSubItemId(null);
        setSelectedQuickId(sessionId);
      }
      setCenterMode("focus_card");
    },
    switchProject: handleSwitchProject,
    startEditingTitle,
    togglePinQuickSession: handleTogglePinQuickSession,
    compressQuickSession: handleCompressQuickSession,
    compressSubItem: handleCompressSubItem,
    stopSession: (sessionId, title, epicId) => void handleStopSession(sessionId, title, epicId),
    setResidentPaused: (paused) => void handleSetResidentPaused(paused),
    retryEvaluate: handleRetryChiaEvaluate,
    openSettings: handleOpenChiaSettings,
    openProviderLogin: handleOpenProviderLogin,
    refreshResident: refreshResidentState,
  });
  const activeSessionEntity = useMemo(() => {
    const context = { projectId: activeProject?.id, managedRunStates, stoppingSessionId };
    if (activeQuickSession) return fromQuickSession(activeQuickSession, context);
    if (centerMode === "focus_card" && focusedSubItem && activeEpic) {
      return fromEpicSubItem(focusedSubItem, activeEpic, context);
    }
    return undefined;
  }, [activeQuickSession, focusedSubItem, activeEpic, centerMode, activeProject?.id, managedRunStates, stoppingSessionId]);

  const commitEditingTitle = () => {
    if (!editingTitleTarget) return;
    const trimmed = editingTitleDraft.trim();
    if (!trimmed) {
      setEditingTitleTarget(null);
      return;
    }

    if (editingTitleTarget.kind === "project") {
      const targetId = editingTitleTarget.id;
      const prevProj = projectsPayload.projects.find((p) => p.id === targetId);
      setEditingTitleTarget(null);
      if (prevProj && trimmed !== prevProj.name) {
        setProjectsPayload((prev) => ({
          ...prev,
          projects: prev.projects.map((p) =>
            p.id === targetId ? { ...p, name: trimmed } : p
          ),
        }));
        void handleUpdateProject({ id: targetId, name: trimmed });
        setToastMessage(`✓ プロジェクト名を「${trimmed}」に更新しました`);
      }
      return;
    }

    if (editingTitleTarget.kind === "epic") {
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id === editingTitleTarget.id
            ? { ...ep, name: trimmed, updatedAtRank: Date.now() }
            : ep
        )
      );
    } else if (editingTitleTarget.kind === "sub_item") {
      setEpics((prev) =>
        prev.map((ep) => {
          if (
            editingTitleTarget.epicId &&
            ep.id !== editingTitleTarget.epicId
          ) {
            return ep;
          }
          return {
            ...ep,
            updatedAtRank: Date.now(),
            items: ep.items.map((it) =>
              it.id === editingTitleTarget.id
                ? { ...it, title: trimmed, updatedAtRank: Date.now() }
                : it
            ),
          };
        })
      );
    } else {
      setQuickSessions((prev) =>
        prev.map((qs) =>
          qs.id === editingTitleTarget.id
            ? { ...qs, title: trimmed, updatedAtRank: Date.now() }
            : qs
        )
      );
    }

    setEditingTitleTarget(null);
    setToastMessage(`✓ タイトルを「${trimmed}」に更新しました`);
  };

  // Create a new Epic with an auto-generated session-style title (editable immediately)
  const handleCreateNewEpic = () => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    const newId = `epic-${Date.now()}`;
    const defaultAutoTitle = "新規Epic";
    const nowRank = Date.now();
    const newEpic: EpicGroup = {
      id: newId,
      name: defaultAutoTitle,
      stage: "todo",
      epicBranch: `epic/auto-${nowRank.toString().slice(-4)}`,
      executedCommandsCount: 0,
      lastCommandPreview: "",
      updatedAtRank: nowRank,
      createdAtRank: nowRank,
      dateGroup: "今日",
      mentalContextSnapshot: {
        headline:
          "新しいEpicを作成しました。各列の「＋」ボタン、下部プロンプト、または単発セッションのD&Dでタスクを追加できます。",
        remainingSummary: "タイトルはいつでもクリックして編集できます。",
        lastUpdated: "たった今",
      },
      items: [],
      artifacts: [],
      changes: [],
    };
    setEpics((prev) => [newEpic, ...prev]);
    setSelectedQuickId(null);
    setSelectedSubItemId(null);
    setActiveEpicId(newId);
    setCenterMode("table");
    setEditingTitleTarget({ kind: "epic", id: newId });
    setEditingTitleDraft(defaultAutoTitle);
  };

  // Open New Session Landing Screen for an Epic Sub-Session (materialized only when user submits prompt)
  const handleCreateNewSubItem = (
    epicId: string,
    targetStage: WorkStage = "todo"
  ) => {
    const targetEpic = epics.find((e) => e.id === epicId);
    if (!targetEpic) return;

    setSelectedQuickId(null);
    setSelectedSubItemId(null);
    setActiveEpicId(epicId);
    setDraftSessionConfig({
      targetEpicId: epicId,
      targetStage,
      worktreeMode: "isolated_worktree",
    });
    setCenterMode("new_session");
  };

  // Open New Session Landing Screen for a standalone Quick Session (zero garbage created if cancelled)
  const handleCreateNewQuickSession = () => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    setSelectedQuickId(null);
    setSelectedSubItemId(null);
    setDraftSessionConfig({
      targetEpicId: null,
      targetStage: "in_progress",
      worktreeMode: "isolated_worktree",
    });
    setCenterMode("new_session");
  };

  // Register Native macOS Menu Bar Actions (`window.__chiasmaMenuAction`)
  const menuActionHandlerRef = useRef<(action: string) => void>(() => {});
  menuActionHandlerRef.current = (action: string) => {
    switch (action) {
      case "settings":
        setIsSettingsOpen((v) => !v);
        break;
      case "new_session":
        handleCreateNewQuickSession();
        break;
      case "command_palette":
        setCommandPaletteOpen((v) => !v);
        setCommandPaletteQuery("");
        break;
      case "new_browser_tab":
        openOrActivateRightTab("new_tab", {
          title: "新しいタブ",
          forceNew: true,
        });
        break;
      case "toggle_left_sidebar":
        setIsLeftSidebarCollapsed((v) => !v);
        break;
      case "toggle_right_dock":
        setIsRightSideOpen((v) => !v);
        break;
      case "onepassword_autofill":
        void handleAutofillCredential();
        break;
      default:
        break;
    }
  };
  useEffect(() => {
    window.__chiasmaMenuAction = (action: string) => menuActionHandlerRef.current(action);
    return () => {
      delete window.__chiasmaMenuAction;
    };
  }, []);

  const isNativeDesktop =
    typeof window !== "undefined" &&
    Boolean(
      window.__CHIASMA_NATIVE_DESKTOP__ ||
        window.__AGENT_KANBAN_NATIVE_MULTIWEBVIEW__
    );

  const stopAndCleanupSessionOnBackend = (
    sessionId: string,
    opts?: { worktreePath?: string | undefined; branch?: string | undefined }  
  ) => {
    activePollingSessionsRef.current.delete(sessionId);
    streamGenerationsRef.current.delete(sessionId);
    apiFetch(`${BRIDGE_BASE_URL}/api/session/stop`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ session_id: sessionId }),
    }).catch(() => {});
    apiFetch(`${BRIDGE_BASE_URL}/api/worktree/remove`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        worktree_path: opts?.worktreePath || undefined,
        branch: opts?.branch || undefined,
        card_id: sessionId,
      }),
    }).catch(() => {});
  };

  const totalSessionsCount = useMemo(
    () => epics.reduce((acc, ep) => acc + ep.items.length, 0),
    [epics]
  );

  // ================= FILTERED & SORTED DATA FOR ALL 3 SCREENS =================

  // Helper to compute Epic status category for filtering/grouping
  const getEpicStatusCategory = (
    ep: EpicGroup
  ): "attention" | "running" | "review_or_todo" | "done" =>
    getEpicStatusCategoryUnified(ep, managedRunStates);

  // 単発セッションの分類もボードと同じ配置判定から決める
  const getQuickStatusCategory = (qs: QuickStandaloneSession): QuickStatusCategory =>
    resolveQuickStatusCategory(
      resolveQuickSessionPlacement(qs, resolveManagedStatusForSession(qs.id, managedRunStates))
    );

  // 1. Left Sidebar Filtered & Sorted Epics and Quick Sessions
  const sidebarFilteredEpics = useMemo(() => {
    const q = leftSearchQuery.trim().toLowerCase();
    const filtered = epics.filter((ep) => {
      if (q) {
        const matchEpic = ep.name.toLowerCase().includes(q);
        const matchSub = ep.items.some((i) =>
          i.title.toLowerCase().includes(q)
        );
        if (!matchEpic && !matchSub) return false;
      }
      const cat = getEpicStatusCategory(ep);
      if (leftShowFilter === "attention") return cat === "attention";
      if (leftShowFilter === "running") return cat === "running";
      if (leftShowFilter === "active_only") return cat !== "done";
      return true;
    });

    const sorted = [...filtered].sort((a, b) => {
      let cmp: number;
      if (leftSortBy === "name") {
        cmp = a.name.localeCompare(b.name, "ja");
      } else if (leftSortBy === "updated") {
        cmp = (a.updatedAtRank ?? 0) - (b.updatedAtRank ?? 0);
      } else {
        cmp = (a.createdAtRank ?? 0) - (b.createdAtRank ?? 0);
      }
      return leftSortDir === "desc" ? -cmp : cmp;
    });
    return sorted;
  }, [epics, managedRunStates, leftSearchQuery, leftShowFilter, leftSortBy, leftSortDir]);

  const sidebarFilteredQuicks = useMemo(() => {
    const q = leftSearchQuery.trim().toLowerCase();
    const filtered = quickSessions.filter((qs) => {
      if (q && !qs.title.toLowerCase().includes(q)) return false;
      const cat = getQuickStatusCategory(qs);
      if (leftShowFilter === "attention") return cat === "attention";
      if (leftShowFilter === "running") return cat === "running";
      if (leftShowFilter === "active_only") return cat !== "done";
      return true;
    });

    return [...filtered].sort((a, b) => {
      let cmp: number;
      if (leftSortBy === "name") {
        cmp = a.title.localeCompare(b.title, "ja");
      } else if (leftSortBy === "updated") {
        cmp = (a.updatedAtRank ?? 0) - (b.updatedAtRank ?? 0);
      } else {
        cmp = (a.createdAtRank ?? 0) - (b.createdAtRank ?? 0);
      }
      return leftSortDir === "desc" ? -cmp : cmp;
    });
  }, [quickSessions, managedRunStates, leftSearchQuery, leftShowFilter, leftSortBy, leftSortDir]);

  const isLeftFilterNonDefault =
    leftGroupBy !== "none" ||
    leftSortBy !== "created" ||
    leftSortDir !== "desc" ||
    leftShowFilter !== "all" ||
    leftSearchQuery.trim() !== "";

  // 2. All-Epics Overview Board Filtered & Sorted Epics and Quick Sessions
  const overviewFilteredEpics = useMemo(() => {
    const filtered = epics.filter((ep) =>
      doesEpicMatchOverviewFilter({
        epic: ep,
        searchQuery: overviewSearchQuery,
        agentFilter: overviewAgentFilter,
        statusFilter: overviewStatusFilter,
        getEffectiveAgent: getEffectiveAgentForItem,
        getEpicStatusCategory,
      })
    );

    if (overviewSortBy === "manual") return filtered;

    return [...filtered].sort((a, b) => {
      let cmp: number;
      if (overviewSortBy === "attention_first") {
        const aAtt = a.items.filter(
          (i) =>
            resolveSubItemPlacement(i, resolveManagedStatusForSession(i.id, managedRunStates)).badge
              .isAttention
        ).length;
        const bAtt = b.items.filter(
          (i) =>
            resolveSubItemPlacement(i, resolveManagedStatusForSession(i.id, managedRunStates)).badge
              .isAttention
        ).length;
        cmp = aAtt - bAtt;
      } else if (overviewSortBy === "updated") {
        cmp = (a.updatedAtRank ?? 0) - (b.updatedAtRank ?? 0);
      } else if (overviewSortBy === "created") {
        cmp = (a.createdAtRank ?? 0) - (b.createdAtRank ?? 0);
      } else {
        cmp = a.name.localeCompare(b.name, "ja");
      }
      return -cmp;
    });
  }, [
    epics,
    managedRunStates,
    overviewSearchQuery,
    overviewStatusFilter,
    overviewAgentFilter,
    overviewSortBy,
    sessionComposer.settings,
    defaultWorkerAgent,
  ]);

  const overviewFilteredQuicks = useMemo(() => {
    const q = overviewSearchQuery.trim().toLowerCase();
    return quickSessions.filter((qs) => {
      if (
        q &&
        !qs.title.toLowerCase().includes(q) &&
        !qs.worktreeBranch.toLowerCase().includes(q)
      ) {
        return false;
      }
      if (overviewAgentFilter !== "all" && qs.agent !== overviewAgentFilter) {
        return false;
      }
      const qStage = resolveQuickSessionStage(qs);
      const qPlacement = resolveQuickSessionPlacement(
        qs,
        resolveManagedStatusForSession(qs.id, managedRunStates)
      );
      if (overviewStatusFilter === "attention") {
        return qPlacement.lane === "attention" || qPlacement.badge.isAttention;
      }
      if (overviewStatusFilter === "running") return qPlacement.badge.isRunning;
      if (overviewStatusFilter === "in_review") return qStage === "in_review";
      if (overviewStatusFilter === "todo") return qStage === "todo";
      if (overviewStatusFilter === "hide_done") return qStage !== "done";
      return true;
    });
  }, [
    quickSessions,
    managedRunStates,
    overviewSearchQuery,
    overviewStatusFilter,
    overviewAgentFilter,
  ]);

  // 3. Single-Epic Detail Kanban Board Repos & Item Filter
  const activeEpicRepos = useMemo(() => {
    if (!activeEpic) return [];
    const set = new Set<string>();
    activeEpic.items.forEach((i) => {
      if (i.repo) set.add(i.repo);
    });
    return Array.from(set);
  }, [activeEpic]);

  const filterAndSortKanbanItems = (items: EpicSubItem[]): EpicSubItem[] => {
    const q = kanbanSearchQuery.trim().toLowerCase();
    const filtered = items.filter((item) => {
      if (q) {
        const hay =
          `${item.title} ${item.prOrIssueCode} ${item.worktreeBranch} ${item.stateSummary}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      if (kanbanRepoFilter !== "all" && item.repo !== kanbanRepoFilter) {
        return false;
      }
      if (
        kanbanAgentFilter !== "all" &&
        getEffectiveAgentForItem(item) !== kanbanAgentFilter
      ) {
        return false;
      }
      if (kanbanHealthFilter === "attention") {
        return (
          item.health === "draft_conflict" ||
          item.health === "draft_ci_failed" ||
          item.health === "needs_decision"
        );
      }
      if (kanbanHealthFilter === "running") {
        return item.health === "running_in_worktree";
      }
      if (kanbanHealthFilter === "ready") {
        return item.health === "ready_for_review";
      }
      return true;
    });

    if (kanbanSortBy === "manual") return filtered;

    return [...filtered].sort((a, b) => {
      if (kanbanSortBy === "attention_first") {
        const score = (h: EpicSubItem["health"]) =>
          h === "draft_conflict" || h === "draft_ci_failed"
            ? 3
            : h === "needs_decision"
            ? 2
            : h === "running_in_worktree"
            ? 1
            : 0;
        return score(b.health) - score(a.health);
      }
      if (kanbanSortBy === "diff_size") {
        return b.additions + b.deletions - (a.additions + a.deletions);
      }
      return a.title.localeCompare(b.title, "ja");
    });
  };

  const openGitHubIssueInView = useCallback((issueNumber: number) => {
    setGitHubViewTarget({ tab: "issues", number: issueNumber, seq: Date.now() });
    setCenterMode("github_issues");
  }, []);
  const openGitHubPrInView = useCallback((prNumber: number) => {
    setGitHubViewTarget({ tab: "prs", number: prNumber, seq: Date.now() });
    setCenterMode("github_issues");
  }, []);

  // Helper to render a single Epic row in the Left Sidebar (reused across grouping modes)
  const renderSidebarEpicRow = (ep: EpicGroup) => (
    <SidebarEpicRow
      key={ep.id}
      ep={ep}
      activeEpicId={activeEpicId}
      centerMode={centerMode}
      quickSessions={quickSessions}
      managedRunStates={managedRunStates}
      selectedQuickId={selectedQuickId}
      selectedSubItemId={selectedSubItemId}
      editingTitleTarget={editingTitleTarget}
      editingTitleDraft={editingTitleDraft}
      setEditingTitleDraft={setEditingTitleDraft}
      setEditingTitleTarget={setEditingTitleTarget}
      startEditingTitle={startEditingTitle}
      commitEditingTitle={commitEditingTitle}
      draggedPayload={draggedPayload}
      setDraggedPayload={setDraggedPayload}
      dragOverTarget={dragOverTarget}
      setDragOverTarget={setDragOverTarget}
      setSelectedQuickId={setSelectedQuickId}
      setActiveEpicId={setActiveEpicId}
      setSelectedSubItemId={setSelectedSubItemId}
      setCenterMode={setCenterMode}
      handleArchiveEpic={handleArchiveEpic}
      handleCompressSubItem={handleCompressSubItem}
      handleBundleQuickSessionIntoEpic={handleBundleQuickSessionIntoEpic}
      handleMoveSubItemBetweenEpics={handleMoveSubItemBetweenEpics}
      onOpenIssue={openGitHubIssueInView}
      onOpenPr={openGitHubPrInView}
    />
  );

  // Helper to render a single Quick Session row in the Left Sidebar
  const renderSidebarQuickRow = (qs: QuickStandaloneSession) => (
    <SidebarQuickRow
      key={qs.id}
      qs={qs}
      managedRunStates={managedRunStates}
      selectedQuickId={selectedQuickId}
      editingTitleTarget={editingTitleTarget}
      editingTitleDraft={editingTitleDraft}
      setEditingTitleDraft={setEditingTitleDraft}
      setEditingTitleTarget={setEditingTitleTarget}
      startEditingTitle={startEditingTitle}
      commitEditingTitle={commitEditingTitle}
      setDraggedPayload={setDraggedPayload}
      setDragOverTarget={setDragOverTarget}
      setSelectedQuickId={setSelectedQuickId}
      setSelectedSubItemId={setSelectedSubItemId}
      setCenterMode={setCenterMode}
      handleTogglePinQuickSession={handleTogglePinQuickSession}
      handleCompressQuickSession={handleCompressQuickSession}
      onOpenIssue={openGitHubIssueInView}
      onOpenPr={openGitHubPrInView}
    />
  );

  const timelineHandlersRef = useRef({
    activeEpic,
    activeQuickSession,
    appendSessionTurn,
    executionConfig,
    focusedSubItem,
    getEffectiveAgentForItem,
    handleFeedbackSessionOutput,
    handleGoalWorkerActive,
    handleLoadRightFile,
    handleManagedRunState,
    handleOrchestratorWorkerActive,
    handleSwitchModelAndRetry,
    openOrActivateRightTab,
    prepareModelRetry,
    resendCancelledTurn,
    runAgentSessionOnBackend,
    sendQueuedTurnNow,
    setAttachedContextItems,
    setPromptInput,
    setRightChangesSelectedFile,
    setRightFileDirty,
    setRightFileEditMode,
    setSelectedRightFile,
    setSelectedRightFileContent,
    setToastMessage,
  });
  timelineHandlersRef.current = {
    activeEpic,
    activeQuickSession,
    appendSessionTurn,
    executionConfig,
    focusedSubItem,
    getEffectiveAgentForItem,
    handleFeedbackSessionOutput,
    handleGoalWorkerActive,
    handleLoadRightFile,
    handleManagedRunState,
    handleOrchestratorWorkerActive,
    handleSwitchModelAndRetry,
    openOrActivateRightTab,
    prepareModelRetry,
    resendCancelledTurn,
    runAgentSessionOnBackend,
    sendQueuedTurnNow,
    setAttachedContextItems,
    setPromptInput,
    setRightChangesSelectedFile,
    setRightFileDirty,
    setRightFileEditMode,
    setSelectedRightFile,
    setSelectedRightFileContent,
    setToastMessage,
  };

  const handleTimelineOpenSubagentPane = useCallback(
    () => timelineHandlersRef.current.openOrActivateRightTab("subagents"),
    []
  );
  const handleTimelineCopyText = useCallback((txt: string) => {
    navigator.clipboard.writeText(txt).catch(() => {});
    timelineHandlersRef.current.setToastMessage("クリップボードにコピーしました");
  }, []);

  const handleReplyPolishConsentAccept = useCallback(() => {
    setReplyPolishSettings((prev) => ({ ...prev, llmEnabled: true, consentAsked: true }));
    setReplyPolishConsentOpen(false);
  }, []);
  const handleReplyPolishConsentDecline = useCallback(() => {
    setReplyPolishSettings((prev) => ({ ...prev, llmEnabled: false, consentAsked: true }));
    setReplyPolishConsentOpen(false);
  }, []);

  const handleTimelineA2UIAction = useCallback((formattedMessage: string) => {
    const h = timelineHandlersRef.current;
    const qs = h.activeQuickSession;
    const sub = h.focusedSubItem;
    const target = qs ?? sub;
    if (!target) return;
    const agent = qs ? qs.agent : sub ? h.getEffectiveAgentForItem(sub) : "claude_code";
    const epicId = qs ? undefined : h.activeEpic?.id;
    const turnId = h.appendSessionTurn(target.id, formattedMessage, agent, "");
    const wtMode =
      target.worktreeMode === "current_branch"
        ? "current_branch"
        : target.worktreeMode === "worktree"
          ? "isolated_worktree"
          : undefined;
    const modelOverride = target.modelId
      ? { modelId: target.modelId, effort: target.effort ?? h.executionConfig.standard.effort }
      : undefined;
    void h.runAgentSessionOnBackend(
      target.id,
      target.title,
      agent,
      formattedMessage,
      epicId,
      modelOverride,
      { ...(wtMode ? { worktreeMode: wtMode } : {}), turnId }
    );
  }, []);

  const quickSessionIdForTimeline = activeQuickSession?.id ?? "";
  const quickOrchestratorSession = useMemo(
    () =>
      quickSessionIdForTimeline
        ? {
            sessionId: quickSessionIdForTimeline,
            refreshKey: orchestratorRefresh,
            onWorker: (run: OrchestratorRun) =>
              timelineHandlersRef.current.handleOrchestratorWorkerActive(run),
            onState: (run: OrchestratorRun | undefined) =>
              timelineHandlersRef.current.handleManagedRunState(
                "orchestrator",
                run,
                quickSessionIdForTimeline
              ),
          }
        : undefined,
    [quickSessionIdForTimeline, orchestratorRefresh]
  );
  const quickGoalSession = useMemo(
    () =>
      quickSessionIdForTimeline
        ? {
            sessionId: quickSessionIdForTimeline,
            refreshKey: goalRefresh,
            onWorker: (goal: ContinuousGoal) =>
              timelineHandlersRef.current.handleGoalWorkerActive(goal),
            onState: (goal: ContinuousGoal | undefined) =>
              timelineHandlersRef.current.handleManagedRunState(
                "goal",
                goal,
                quickSessionIdForTimeline
              ),
          }
        : undefined,
    [quickSessionIdForTimeline, goalRefresh]
  );
  const handleQuickSwitchModelAndRetry = useCallback(
    (agent: AgentKind, modelId: string) => {
      const qs = timelineHandlersRef.current.activeQuickSession;
      if (!qs) return;
      void timelineHandlersRef.current.handleSwitchModelAndRetry(qs.id, agent, modelId);
    },
    []
  );
  const handleQuickResendCancelled = useCallback((id: string) => {
    const qs = timelineHandlersRef.current.activeQuickSession;
    if (!qs) return;
    timelineHandlersRef.current.resendCancelledTurn(qs.id, id);
  }, []);
  const handleQuickSendQueuedNow = useCallback((id: string) => {
    const qs = timelineHandlersRef.current.activeQuickSession;
    if (!qs) return;
    void timelineHandlersRef.current.sendQueuedTurnNow(qs.id, id);
  }, []);
  const quickLastPrompt = useMemo(
    () => (activeQuickSession ? findLastUserEntry(activeQuickSession.sessionLogs || []) : undefined),
    [activeQuickSession]
  );
  const quickHasLastPrompt = Boolean(quickLastPrompt);
  const handleQuickRetry = useMemo(
    () =>
      quickHasLastPrompt
        ? () => {
            const qs = timelineHandlersRef.current.activeQuickSession;
            if (!qs || directTurnsInFlight.current.has(qs.id)) return;
            const lastPrompt = findLastUserEntry(qs.sessionLogs || []);
            if (!lastPrompt) return;
            const retryModelSpec = qs.modelId
              ? getModelSpecById(qs.modelId, qs.agent)
              : undefined;
            const retryOverride =
              retryModelSpec && retryModelSpec.agent === qs.agent
                ? {
                    modelId: retryModelSpec.id,
                    effort:
                      qs.effort ||
                      timelineHandlersRef.current.executionConfig.standard.effort,
                  }
                : undefined;
            void timelineHandlersRef.current.runAgentSessionOnBackend(
              qs.id,
              qs.title,
              qs.agent,
              lastPrompt.content,
              undefined,
              retryOverride,
              {
                worktreeMode: qs.worktreeMode,
                turnId: lastPrompt.id,
              }
            );
          }
        : undefined,
    [quickHasLastPrompt]
  );
  const handleQuickChooseModel = useCallback(() => {
    const qs = timelineHandlersRef.current.activeQuickSession;
    const lastPrompt = qs ? findLastUserEntry(qs.sessionLogs || []) : undefined;
    timelineHandlersRef.current.prepareModelRetry(lastPrompt);
  }, []);
  const handleQuickFeedback = useCallback((rating: "up" | "down") => {
    const qs = timelineHandlersRef.current.activeQuickSession;
    if (!qs) return;
    timelineHandlersRef.current.handleFeedbackSessionOutput(qs.title, rating === "up");
  }, []);

  const focusedSubItemIdForTimeline = focusedSubItem?.id ?? "";
  const focusedOrchestratorSession = useMemo(
    () =>
      focusedSubItemIdForTimeline
        ? {
            sessionId: focusedSubItemIdForTimeline,
            refreshKey: orchestratorRefresh,
            onWorker: (run: OrchestratorRun) =>
              timelineHandlersRef.current.handleOrchestratorWorkerActive(run),
            onState: (run: OrchestratorRun | undefined) =>
              timelineHandlersRef.current.handleManagedRunState(
                "orchestrator",
                run,
                focusedSubItemIdForTimeline
              ),
          }
        : undefined,
    [focusedSubItemIdForTimeline, orchestratorRefresh]
  );
  const focusedGoalSession = useMemo(
    () =>
      focusedSubItemIdForTimeline
        ? {
            sessionId: focusedSubItemIdForTimeline,
            refreshKey: goalRefresh,
            onWorker: (goal: ContinuousGoal) =>
              timelineHandlersRef.current.handleGoalWorkerActive(goal),
            onState: (goal: ContinuousGoal | undefined) =>
              timelineHandlersRef.current.handleManagedRunState(
                "goal",
                goal,
                focusedSubItemIdForTimeline
              ),
          }
        : undefined,
    [focusedSubItemIdForTimeline, goalRefresh]
  );
  const handleFocusedSwitchModelAndRetry = useCallback(
    (agent: AgentKind, modelId: string) => {
      const sub = timelineHandlersRef.current.focusedSubItem;
      if (!sub) return;
      void timelineHandlersRef.current.handleSwitchModelAndRetry(
        sub.id,
        agent,
        modelId,
        timelineHandlersRef.current.activeEpic?.id
      );
    },
    []
  );
  const handleFocusedResendCancelled = useCallback((id: string) => {
    const sub = timelineHandlersRef.current.focusedSubItem;
    if (!sub) return;
    timelineHandlersRef.current.resendCancelledTurn(
      sub.id,
      id,
      timelineHandlersRef.current.activeEpic?.id
    );
  }, []);
  const handleFocusedSendQueuedNow = useCallback((id: string) => {
    const sub = timelineHandlersRef.current.focusedSubItem;
    if (!sub) return;
    void timelineHandlersRef.current.sendQueuedTurnNow(
      sub.id,
      id,
      timelineHandlersRef.current.activeEpic?.id
    );
  }, []);
  const focusedHasLastPrompt = Boolean(
    focusedSubItem ? findLastUserEntry(focusedSubItem.sessionLogs || []) : undefined
  );
  const handleFocusedRetry = useMemo(
    () =>
      focusedHasLastPrompt
        ? () => {
            const sub = timelineHandlersRef.current.focusedSubItem;
            const epic = timelineHandlersRef.current.activeEpic;
            if (!sub || directTurnsInFlight.current.has(sub.id)) return;
            const lastPrompt = findLastUserEntry(sub.sessionLogs || []);
            if (!lastPrompt) return;
            const effAgent = timelineHandlersRef.current.getEffectiveAgentForItem(sub);
            const retryModelSpec = sub.modelId
              ? getModelSpecById(sub.modelId, effAgent)
              : undefined;
            const retryOverride =
              retryModelSpec && retryModelSpec.agent === effAgent
                ? {
                    modelId: retryModelSpec.id,
                    effort:
                      sub.effort ||
                      timelineHandlersRef.current.executionConfig.standard.effort,
                  }
                : undefined;
            void timelineHandlersRef.current.runAgentSessionOnBackend(
              sub.id,
              sub.title,
              effAgent,
              lastPrompt.content,
              epic?.id,
              retryOverride,
              {
                worktreeMode: sub.worktreeMode,
                turnId: lastPrompt.id,
              }
            );
          }
        : undefined,
    [focusedHasLastPrompt]
  );
  const handleFocusedChooseModel = useCallback(() => {
    const sub = timelineHandlersRef.current.focusedSubItem;
    const lastPrompt = sub ? findLastUserEntry(sub.sessionLogs || []) : undefined;
    timelineHandlersRef.current.prepareModelRetry(lastPrompt);
  }, []);
  const handleFocusedFeedback = useCallback((rating: "up" | "down") => {
    const sub = timelineHandlersRef.current.focusedSubItem;
    if (!sub) return;
    timelineHandlersRef.current.handleFeedbackSessionOutput(sub.title, rating === "up");
  }, []);

  const handleFilesSelectFile = useCallback(
    (filePath: string, lineNum?: number  ) =>
      timelineHandlersRef.current.handleLoadRightFile(filePath, lineNum),
    []
  );
  const handleFilesClearSelected = useCallback(
    () => timelineHandlersRef.current.setSelectedRightFile(""),
    []
  );
  const handleFilesToggleEditMode = useCallback(
    () => timelineHandlersRef.current.setRightFileEditMode((v) => !v),
    []
  );
  const handleFilesChangeContent = useCallback((content: string) => {
    timelineHandlersRef.current.setSelectedRightFileContent(content);
    timelineHandlersRef.current.setRightFileDirty(true);
  }, []);
  const handleFilesShowChanges = useCallback((filePath: string) => {
    timelineHandlersRef.current.setRightChangesSelectedFile(filePath);
    timelineHandlersRef.current.openOrActivateRightTab("changes", { title: "変更" });
  }, []);
  const handleFilesAttachToChat = useCallback((filePath: string) => {
    timelineHandlersRef.current.setAttachedContextItems((prev) =>
      prev.includes(filePath) ? prev : [...prev, filePath]
    );
    timelineHandlersRef.current.setToastMessage(`✓ ${filePath} をチャットに添付しました`);
  }, []);
  const handleFilesQuoteLines = useCallback(
    (filePath: string, startLine: number, endLine: number) => {
      const refTag =
        startLine === endLine
          ? `@${filePath}:L${startLine}`
          : `@${filePath}:L${startLine}-L${endLine}`;
      timelineHandlersRef.current.setPromptInput((prev) => {
        const trimmed = prev.trimEnd();
        return trimmed ? `${trimmed} ${refTag} ` : `${refTag} `;
      });
      window.requestAnimationFrame(() => {
        promptTextareaRef.current?.focus();
      });
    },
    []
  );
  const handleChangesQuoteDiffLine = useCallback(
    (filePath: string, lineNum: number, lineContent: string) => {
      const snippet = lineContent.trim().slice(0, 120);
      const quoteRef = `@${filePath}:L${lineNum}${snippet ? ` \`${snippet}\`` : ""}`;
      timelineHandlersRef.current.setPromptInput((prev) =>
        prev ? `${prev}\n${quoteRef} ` : `${quoteRef} `
      );
      timelineHandlersRef.current.setAttachedContextItems((prev) =>
        prev.includes(filePath) ? prev : [...prev, filePath]
      );
      window.requestAnimationFrame(() => promptTextareaRef.current?.focus());
    },
    []
  );

  const workspaceRestoreNotice = (
    <div className="sidebar-empty-hint workspace-restore-notice">
      <div role="status">
        {workspaceRestoreStatus === "loading" && "セッションを読み込み中…"}
      </div>
      {(workspaceRestoreStatus === "error" || workspaceRestoreStatus === "legacy_error") && (
        <>
          <div role="alert">
            {workspaceRestoreStatus === "legacy_error"
              ? "旧ブリッジでは、このリポジトリの保存済みセッションを確認できませんでした。Chiasma を更新して再起動し、再試行してください。"
              : "セッションを読み込めませんでした"}
          </div>
          <button type="button" onClick={retryWorkspaceRestore}>再試行</button>
        </>
      )}
    </div>
  );

  const effectiveLeftSidebarWidth = isLeftSidebarCollapsed
    ? 0
    : Math.min(
        leftSidebarWidth,
        Math.max(
          180,
          viewportWidth - (isRightSideOpen && !rightPanelExpanded ? 260 : 0) - 320
        )
      );

  return (
    <ProviderAuthContext.Provider value={providerAuthActions}>
    <ReplyPolishProvider settings={replyPolishSettings} modelId={replyPolishModel.modelId} effort={replyPolishModel.effort}>
    <div
      className="claude-desktop-layout"
      style={
        // eslint-disable-next-line @typescript-eslint/consistent-type-assertions -- CSSカスタムプロパティのinline style指定にはReact.CSSPropertiesへの型アサーションが必要なため
        {
          "--left-sidebar-width": `${effectiveLeftSidebarWidth}px`,
        } as React.CSSProperties
      }
    >
      {/* ================= LEFT SIDEBAR (Session & Epic Navigator) ================= */}
      <LeftSidebar
        isLeftSidebarCollapsed={isLeftSidebarCollapsed}
        setIsLeftSidebarCollapsed={setIsLeftSidebarCollapsed}
        resizingPane={resizingPane}
        setResizingPane={setResizingPane}
        leftSidebarWidth={effectiveLeftSidebarWidth}
        setLeftSidebarWidth={setLeftSidebarWidth}
        isNativeDesktop={isNativeDesktop}
        stateLoaded={stateLoaded}
        bridgeConnected={bridgeConnected}
        centerMode={centerMode}
        setCenterMode={setCenterMode}
        attentionQueueCount={attentionQueueItems.length}
        chiaStatus={chiaStatus}
        chiaActivity={chiaActivity}
        onWorkEntityAction={workEntityDispatch.onAction}
        onOpenAttentionQueue={handleOpenAttentionQueue}
        selectedQuickId={selectedQuickId}
        setSelectedQuickId={setSelectedQuickId}
        setSelectedSubItemId={setSelectedSubItemId}
        projectsPayload={projectsPayload}
        activeSpace={activeSpace ?? undefined}
        spaceProjects={spaceProjects}
        archivedProjects={archivedProjects}
        otherRunningProjects={otherRunningProjects}
        expandedProjectIds={expandedProjectIds}
        setExpandedProjectIds={setExpandedProjectIds}
        projectMenuOpenId={projectMenuOpenId}
        setProjectMenuOpenId={setProjectMenuOpenId}
        editingTitleTarget={editingTitleTarget}
        editingTitleDraft={editingTitleDraft}
        setEditingTitleDraft={setEditingTitleDraft}
        startEditingTitle={startEditingTitle}
        commitEditingTitle={commitEditingTitle}
        setEditingTitleTarget={setEditingTitleTarget}
        spaceAddOpen={spaceAddOpen}
        setSpaceAddOpen={setSpaceAddOpen}
        spaceAddName={spaceAddName}
        setSpaceAddName={setSpaceAddName}
        spaceAddColor={spaceAddColor}
        setSpaceAddColor={setSpaceAddColor}
        handleCreateSpace={handleCreateSpace}
        handleUpdateSpace={handleUpdateSpace}
        handleSwitchSpace={handleSwitchSpace}
        handleDeleteSpace={handleDeleteSpace}
        handleSwitchProject={handleSwitchProject}
        handleQuickSessionInProject={handleQuickSessionInProject}
        handleUpdateProject={handleUpdateProject}
        handleArchiveProject={handleArchiveProject}
        handlePermanentDeleteProject={handlePermanentDeleteProject}
        handleOpenProjectArchives={handleOpenProjectArchives}
        setProjectCreateOpen={setProjectCreateOpen}
        setProjectQuickJumpOpen={setProjectQuickJumpOpen}
        navHistory={navHistory}
        navIndex={navIndex}
        handleNavigateBack={handleNavigateBack}
        handleNavigateForward={handleNavigateForward}
        setCommandPaletteMode={setCommandPaletteMode}
        setCommandPaletteOpen={setCommandPaletteOpen}
        leftSearchOpen={leftSearchOpen}
        setLeftSearchOpen={setLeftSearchOpen}
        leftSearchQuery={leftSearchQuery}
        setLeftSearchQuery={setLeftSearchQuery}
        leftFilterMenuOpen={leftFilterMenuOpen}
        setLeftFilterMenuOpen={setLeftFilterMenuOpen}
        leftFilterSubmenu={leftFilterSubmenu}
        setLeftFilterSubmenu={setLeftFilterSubmenu}
        leftGroupBy={leftGroupBy}
        setLeftGroupBy={setLeftGroupBy}
        leftSortBy={leftSortBy}
        setLeftSortBy={setLeftSortBy}
        leftSortDir={leftSortDir}
        setLeftSortDir={setLeftSortDir}
        leftShowFilter={leftShowFilter}
        setLeftShowFilter={setLeftShowFilter}
        isLeftFilterNonDefault={isLeftFilterNonDefault}
        sidebarFilteredEpics={sidebarFilteredEpics}
        sidebarFilteredQuicks={sidebarFilteredQuicks}
        totalEpicsCount={epics.length}
        totalQuicksCount={quickSessions.length}
        getEpicStatusCategory={getEpicStatusCategory}
        getQuickStatusCategory={getQuickStatusCategory}
        renderSidebarEpicRow={renderSidebarEpicRow}
        renderSidebarQuickRow={renderSidebarQuickRow}
        handleCreateNewQuickSession={handleCreateNewQuickSession}
        handleCreateNewEpic={handleCreateNewEpic}
        workspaceRestoreNotice={workspaceRestoreNotice}
        compressedCapsules={compressedCapsules}
        archiveDrawerOpen={archiveDrawerOpen}
        handleRunSmartArchiveSweep={handleRunSmartArchiveSweep}
        displayName={displayName.trim() || workspaceInfo.userName}
        toolchains={toolchains}
        providerStatuses={providerStatuses}
        setIsSettingsOpen={setIsSettingsOpen}
        setSettingsTab={setSettingsTab}
      />

      {/* ================= CENTER PANE (All-Epics Board | Single-Epic Board | Individual Session | New Session Landing) ================= */}
      <main className="center-stage">
        {/* Top Bar */}
        <CenterHeader
          isLeftSidebarCollapsed={isLeftSidebarCollapsed}
          setIsLeftSidebarCollapsed={setIsLeftSidebarCollapsed}
          isNativeDesktop={isNativeDesktop}
          stateLoaded={stateLoaded}
          centerMode={centerMode}
          setCenterMode={setCenterMode}
          chiaStatus={chiaStatus}
          chiaActivity={chiaActivity}
          onWorkEntityAction={workEntityDispatch.onAction}
          onOpenAttentionQueue={handleOpenAttentionQueue}
          activeSessionEntity={activeSessionEntity}
          selectedQuickId={selectedQuickId}
          selectedSubItemId={selectedSubItemId}
          setSelectedSubItemId={setSelectedSubItemId}
          activeEpicId={activeEpicId}
          setActiveEpicId={setActiveEpicId}
          activeEpic={activeEpic}
          epics={epics}
          activeQuickSession={activeQuickSession}
          focusedSubItem={focusedSubItem}
          activeProject={activeProject}
          workspaceInfo={workspaceInfo}
          currentWorktreeBranch={currentWorktreeBranch}
          currentWorktreePath={currentWorktreePath}
          totalSessionsCount={totalSessionsCount}
          filteredEpicsCount={overviewFilteredEpics.length}
          filteredSessionsCount={countOverviewFilteredSessions({
            filteredEpics: overviewFilteredEpics,
            filteredQuicks: overviewFilteredQuicks,
            searchQuery: overviewSearchQuery,
            agentFilter: overviewAgentFilter,
            statusFilter: overviewStatusFilter,
            filterSubOnly: overviewFilterSubOnly,
            getEffectiveAgent: getEffectiveAgentForItem,
            managedRunStates,
          })}
          isOverviewFiltered={
            overviewSearchQuery.trim() !== "" ||
            overviewStatusFilter !== "all" ||
            overviewAgentFilter !== "all"
          }
          overviewLayout={overviewLayout}
          setOverviewLayout={setOverviewLayout}
          editingTitleTarget={editingTitleTarget}
          editingTitleDraft={editingTitleDraft}
          setEditingTitleDraft={setEditingTitleDraft}
          setEditingTitleTarget={setEditingTitleTarget}
          startEditingTitle={startEditingTitle}
          commitEditingTitle={commitEditingTitle}
          preferredExternalEditor={preferredExternalEditor}
          setPreferredExternalEditor={setPreferredExternalEditor}
          headerIdeMenuOpen={headerIdeMenuOpen}
          setHeaderIdeMenuOpen={setHeaderIdeMenuOpen}
          handleOpenInExternalApp={handleOpenInExternalApp}
          isRightSideOpen={isRightSideOpen}
          setIsRightSideOpen={setIsRightSideOpen}
          isSessionMenuOpen={isSessionMenuOpen}
          setIsSessionMenuOpen={setIsSessionMenuOpen}
          rightTabs={rightTabs}
          activeRightTabId={activeRightTabId}
          openOrActivateRightTab={openOrActivateRightTab}
          handleLoadRightChangesDiff={handleLoadRightChangesDiff}
          hotReloadNotice={hotReloadNotice}
          setHotReloadNotice={setHotReloadNotice}
          toastMessage={toastMessage}
          toastAction={toastAction}
          setToastMessage={setToastMessage}
          draftSessionConfig={draftSessionConfig}
          onFlushWorkspaceSave={() => workspaceSaveQueue.flushNow()}
          promptInput={promptInput}
          pastedImages={pastedImages}
          attachedContextItems={attachedContextItems}
        />
        {workspaceSaveStatus === "error" && (
          <div className="workspace-save-error" role="alert">
            <span>
              ワークスペース状態を保存できませんでした。この画面で再試行できます。
              {workspaceSaveError && <small>{workspaceSaveError}</small>}
            </span>
            <button type="button" onClick={() => workspaceSaveQueue.retry()}>
              再試行
            </button>
          </div>
        )}

        {/* Center Content Body */}
        <div className="center-body-with-menu">
        <div className="center-main-column">
        <div className="center-scroll-content">
          {!stateLoaded ? (isLeftSidebarCollapsed ? workspaceRestoreNotice : null) : activeQuickSession ? (
            <QuickSessionStage
              session={activeQuickSession}
              managedStatus={resolveManagedStatusForSession(activeQuickSession.id, managedRunStates)}
              managedRunFailure={
                managedRunFailures[`orchestrator:${activeQuickSession.id}`] ??
                managedRunFailures[`goal:${activeQuickSession.id}`]
              }
              handleManagedRetry={() => void handleManagedRunRetry(activeQuickSession.id)}
              proposalHandlers={proposalHandlers}
              workspaceInfo={workspaceInfo}
              digestCollapsedMap={digestCollapsedMap}
              setDigestCollapsedMap={setDigestCollapsedMap}
              latestDeltaNotice={latestDeltaNotice}
              handleUndoDeltaReflection={handleUndoDeltaReflection}
              summarizeSessionWithLightweightModel={summarizeSessionWithLightweightModel}
              setToastMessage={setToastMessage}
              handleRespondInteractiveApproval={handleRespondInteractiveApproval}
              getLogsForSession={getLogsForSession}
              subagentPaneHost={subagentPaneHost}
              handleTimelineOpenSubagentPane={handleTimelineOpenSubagentPane}
              quickOrchestratorSession={quickOrchestratorSession}
              quickGoalSession={quickGoalSession}
              composerRunning={composerRunning}
              turnDelivery={composerDeliveryInput}
              runClock={composerRunClock}
              providerStatuses={providerStatuses}
              handleQuickSwitchModelAndRetry={handleQuickSwitchModelAndRetry}
              handleQuickResendCancelled={handleQuickResendCancelled}
              handleQuickSendQueuedNow={handleQuickSendQueuedNow}
              handleQuickRetry={handleQuickRetry}
              handleQuickChooseModel={handleQuickChooseModel}
              handleTimelineCopyText={handleTimelineCopyText}
              handleQuickFeedback={handleQuickFeedback}
              handleTimelineA2UIAction={handleTimelineA2UIAction}
              appendSessionTurn={appendSessionTurn}
              handleCreatePrFromWorktree={handleCreatePrFromWorktree}
              setQuickSessions={setQuickSessions}
              runAgentSessionOnBackend={runAgentSessionOnBackend}
            />
          ) : centerMode === "new_session" ? (
            <NewSessionLandingView
              activeProject={activeProject}
              workspaceInfo={workspaceInfo}
              composerMenuOpen={composerMenuOpen}
              setComposerMenuOpen={setComposerMenuOpen}
              handleSwitchRepository={handleSwitchRepository}
              epics={epics}
              quickSessions={quickSessions}
              setActiveEpicId={setActiveEpicId}
              setSelectedSubItemId={setSelectedSubItemId}
              setSelectedQuickId={setSelectedQuickId}
              setCenterMode={setCenterMode}
              handleMoveSubItemOnKanban={handleMoveSubItemOnKanban}
            />
          ) : centerMode === "attention_queue" ? (
            <AttentionQueuePanel
              items={attentionQueueItems}
              autoResumeEnabled={autoResumeEnabled}
              autoResumePaused={autoResumePaused}
              residentActive={Boolean(residentStatus?.projects.some((p) => p.enabled))}
              residentPaused={residentStatus?.paused ?? false}
              chiaActivity={chiaActivity}
              chiaStatus={chiaStatus}
              chiaBots={chiaBots}
              chiaGrowth={chiaGrowth}
              chiaAgent={chiaModelMode === "follow_conductor" ? defaultConductorAgent : chiaAgent}
              canDelegateToChia={Boolean(activeProject?.residentAgent?.enabled)}
              onDelegateToChia={handleDelegateToChia}
              onToggleAutoResume={() => setAutoResumeEnabled((v) => !v)}
              onTogglePauseAutoResume={() => setAutoResumePaused((v) => !v)}
              onToggleResidentPause={() => void handleToggleResidentPause()}
              onOpenProviderLogin={handleOpenProviderLogin}
              onRetryChiaEvaluate={handleRetryChiaEvaluate}
              onOpenSession={(item) => {
                const target = resolveAttentionItemTarget(item);
                workEntityDispatch.openEntity(target.ref, target.section);
              }}
              onSelectDecisionOption={(item, opt) => {
                if (item.epicId) {
                  setActiveEpicId(item.epicId);
                  setSelectedQuickId(null);
                  setSelectedSubItemId(item.id);
                  setCenterMode("focus_card");
                  const sub = epics
                    .find((e) => e.id === item.epicId)
                    ?.items.find((i) => i.id === item.id);
                  if (sub) handleDecisionOptionClick(sub, opt);
                } else {
                  setSelectedSubItemId(null);
                  setSelectedQuickId(item.id);
                  setCenterMode("focus_card");
                }
              }}
            />
          ) : centerMode === "chia" ? (
            <ChiaWorkspace
              chiaStatus={chiaStatus}
              chiaActivity={chiaActivity}
              chiaBots={chiaBots}
              chiaKarte={chiaKarte}
              residentStatus={residentStatus}
              activeProjectId={activeProject?.id}
              tabRequest={chiaWorkspaceTabRequest}
              onRefreshResident={refreshResidentState}
              onWorkEntityAction={workEntityDispatch.onAction}
              onOpenAttentionQueue={handleOpenAttentionQueue}
              onOpenEntity={workEntityDispatch.openEntity}
              onUpdateProjectResident={(projectId, residentAgent) =>
                handleUpdateProject({ id: projectId, residentAgent })
              }
              onToggleChiaKarteLearning={() => void handleToggleChiaKarteLearning()}
              onCorrectChiaKarteEntry={handleCorrectChiaKarteEntry}
              onDeleteChiaKarteEntry={(id) => void handleDeleteChiaKarteEntry(id)}
            />
          ) : centerMode === "github_issues" ? (
            <GitHubIssuesView
              repoPath={workspaceInfo.repoPath}
              epics={epics}
              quickSessions={quickSessions}
              initialTarget={gitHubViewTarget}
              onStartQuickSession={handleStartQuickSessionFromIssue}
              onAssignToEpic={(epicId, issue) =>
                handleAssignIssueToEpicLane(epicId, "todo", issue)
              }
              onLinkIssueToSession={handleLinkIssueToSession}
              onUnlinkIssueFromSession={handleUnlinkIssueFromSession}
              onLinkPrToSession={handleLinkPrToSession}
              onUnlinkPrFromSession={handleUnlinkPrFromSession}
              onSendPrConflictFix={handleSendPrConflictFix}
              onSyncLinkedIssue={(issueDetail) => {
                const synced = applyIssueDetailToSessions(epics, quickSessions, issueDetail);
                if (synced.changed) {
                  setEpics(synced.epics);
                  setQuickSessions(synced.quickSessions);
                }
              }}
              onSyncLinkedPr={(prDetail) => {
                const synced = applyPrDetailToSessions(epics, quickSessions, prDetail);
                if (synced.changed) {
                  setEpics(synced.epics);
                  setQuickSessions(synced.quickSessions);
                }
              }}
              onNavigateToEpicItem={(epicId, itemId) => {
                setActiveEpicId(epicId);
                setSelectedQuickId(null);
                setSelectedSubItemId(itemId);
                setCenterMode("focus_card");
              }}
              onNavigateToQuickSession={(quickId) => {
                setSelectedSubItemId(null);
                setSelectedQuickId(quickId);
                setCenterMode("focus_card");
              }}
            />
          ) : centerMode === "project_hub" && activeProject ? (
            <ProjectHubView
              project={activeProject}
              spaces={projectsPayload.spaces}
              detectedRepos={workspaceInfo.repositories ?? []}
              onUpdateProject={handleUpdateProject}
              onUpsertKnowledge={handleUpsertProjectKnowledge}
              onRemoveKnowledge={handleRemoveProjectKnowledge}
              onArchiveProject={handleArchiveProject}
              onStartNewSession={() => {
                setSelectedQuickId(null);
                setSelectedSubItemId(null);
                setCenterMode("new_session");
              }}
              onOpenAllEpicsBoard={() => {
                setSelectedQuickId(null);
                setSelectedSubItemId(null);
                setCenterMode("all_epics");
              }}
              onOpenProjectArchives={(pid) => void handleOpenProjectArchives(pid)}
              onPickFolderForProject={handlePickFolderForProject}
            />
          ) : centerMode === "all_epics" || !activeEpic ? (
            /* -------- MODE 0: Top-Level All-Epics Overview (Tile Grid UI + Filtering + Session Bundling D&D) -------- */
            <EpicsOverviewBoard
              overviewSearchQuery={overviewSearchQuery}
              setOverviewSearchQuery={setOverviewSearchQuery}
              overviewStatusFilter={overviewStatusFilter}
              setOverviewStatusFilter={setOverviewStatusFilter}
              overviewAgentFilter={overviewAgentFilter}
              setOverviewAgentFilter={setOverviewAgentFilter}
              overviewAgentMenuOpen={overviewAgentMenuOpen}
              setOverviewAgentMenuOpen={setOverviewAgentMenuOpen}
              overviewMenuOpen={overviewMenuOpen}
              setOverviewMenuOpen={setOverviewMenuOpen}
              overviewLayout={overviewLayout}
              overviewSortBy={overviewSortBy}
              setOverviewSortBy={setOverviewSortBy}
              overviewFilterSubOnly={overviewFilterSubOnly}
              setOverviewFilterSubOnly={setOverviewFilterSubOnly}
              epics={epics}
              quickSessions={quickSessions}
              overviewFilteredEpics={overviewFilteredEpics}
              overviewFilteredQuicks={overviewFilteredQuicks}
              managedRunStates={managedRunStates}
              getEffectiveAgentForItem={getEffectiveAgentForItem}
              epicSubCollapsedMap={epicSubCollapsedMap}
              setEpicSubCollapsedMap={setEpicSubCollapsedMap}
              draggedPayload={draggedPayload}
              setDraggedPayload={setDraggedPayload}
              dragOverTarget={dragOverTarget}
              setDragOverTarget={setDragOverTarget}
              editingTitleTarget={editingTitleTarget}
              editingTitleDraft={editingTitleDraft}
              setEditingTitleDraft={setEditingTitleDraft}
              setEditingTitleTarget={setEditingTitleTarget}
              startEditingTitle={startEditingTitle}
              commitEditingTitle={commitEditingTitle}
              setSelectedQuickId={setSelectedQuickId}
              setActiveEpicId={setActiveEpicId}
              setSelectedSubItemId={setSelectedSubItemId}
              setCenterMode={setCenterMode}
              handleCreateNewEpic={handleCreateNewEpic}
              handleCreateNewQuickSession={handleCreateNewQuickSession}
              handleArchiveEpic={handleArchiveEpic}
              handleCompressQuickSession={handleCompressQuickSession}
              handleReorderEpicTiles={handleReorderEpicTiles}
              handleBundleQuickSessionIntoEpic={handleBundleQuickSessionIntoEpic}
              handleMoveSubItemBetweenEpics={handleMoveSubItemBetweenEpics}
            />
          ) : centerMode === "table" ? (
            /* -------- MODE B: Single-Epic 4-Column Kanban Board (Linear-Style Natural D&D + Filtering) -------- */
            <EpicDetailKanbanBoard
              onOpenIssue={openGitHubIssueInView}
              onOpenPr={openGitHubPrInView}
              activeEpic={activeEpic}
              quickSessions={quickSessions}
              activeEpicRepos={activeEpicRepos}
              kanbanSearchQuery={kanbanSearchQuery}
              setKanbanSearchQuery={setKanbanSearchQuery}
              kanbanRepoFilter={kanbanRepoFilter}
              setKanbanRepoFilter={setKanbanRepoFilter}
              kanbanAgentFilter={kanbanAgentFilter}
              setKanbanAgentFilter={setKanbanAgentFilter}
              kanbanAgentMenuOpen={kanbanAgentMenuOpen}
              setKanbanAgentMenuOpen={setKanbanAgentMenuOpen}
              kanbanHealthFilter={kanbanHealthFilter}
              setKanbanHealthFilter={setKanbanHealthFilter}
              kanbanSortBy={kanbanSortBy}
              setKanbanSortBy={setKanbanSortBy}
              kanbanMenuOpen={kanbanMenuOpen}
              setKanbanMenuOpen={setKanbanMenuOpen}
              epicBoardPopoverOpen={epicBoardPopoverOpen}
              setEpicBoardPopoverOpen={setEpicBoardPopoverOpen}
              providerStatuses={providerStatuses}
              getEffectiveEpicBoard={getEffectiveEpicBoard}
              upsertEpicBoardEntry={upsertEpicBoardEntry}
              removeEpicBoardEntry={removeEpicBoardEntry}
              handleGraduateEpicBoardEntry={handleGraduateEpicBoardEntry}
              handleGraduateEpicBoardToProject={handleGraduateEpicBoardToProject}
              handleBatchSwitchEpicRateLimitedSessions={handleBatchSwitchEpicRateLimitedSessions}
              filterAndSortKanbanItems={filterAndSortKanbanItems}
              draggedPayload={draggedPayload}
              setDraggedPayload={setDraggedPayload}
              dragOverTarget={dragOverTarget}
              setDragOverTarget={setDragOverTarget}
              editingTitleTarget={editingTitleTarget}
              editingTitleDraft={editingTitleDraft}
              setEditingTitleDraft={setEditingTitleDraft}
              setEditingTitleTarget={setEditingTitleTarget}
              startEditingTitle={startEditingTitle}
              commitEditingTitle={commitEditingTitle}
              setSelectedSubItemId={setSelectedSubItemId}
              setCenterMode={setCenterMode}
              handleCreateNewSubItem={handleCreateNewSubItem}
              handleCompressSubItem={handleCompressSubItem}
              handleMoveSubItemOnKanban={handleMoveSubItemOnKanban}
              handleBundleQuickSessionIntoEpic={handleBundleQuickSessionIntoEpic}
              repoPath={workspaceInfo.repoPath}
              handleAssignIssueToEpicLane={handleAssignIssueToEpicLane}
              handleStartIssueSubSession={handleStartIssueSubSession}
              managedRunStates={managedRunStates}
              handleDecisionOptionClick={handleDecisionOptionClick}
            />
          ) : (
            focusedSubItem && (
              <FocusedSubSessionStage
                focusedSubItem={focusedSubItem}
                managedStatus={resolveManagedStatusForSession(focusedSubItem.id, managedRunStates)}
                managedRunFailure={
                  managedRunFailures[`orchestrator:${focusedSubItem.id}`] ??
                  managedRunFailures[`goal:${focusedSubItem.id}`]
                }
                handleManagedRetry={() => void handleManagedRunRetry(focusedSubItem.id)}
                proposalHandlers={proposalHandlers}
                digestCollapsedMap={digestCollapsedMap}
                setDigestCollapsedMap={setDigestCollapsedMap}
                latestDeltaNotice={latestDeltaNotice}
                handleUndoDeltaReflection={handleUndoDeltaReflection}
                summarizeSessionWithLightweightModel={summarizeSessionWithLightweightModel}
                setToastMessage={setToastMessage}
                handleRespondInteractiveApproval={(params) =>
                  void handleRespondInteractiveApproval({ ...params, epicId: activeEpic.id })
                }
                getLogsForSession={getLogsForSession}
                getEffectiveAgentForItem={getEffectiveAgentForItem}
                subagentPaneHost={subagentPaneHost}
                handleTimelineOpenSubagentPane={handleTimelineOpenSubagentPane}
                focusedOrchestratorSession={focusedOrchestratorSession}
                focusedGoalSession={focusedGoalSession}
                composerRunning={composerRunning}
                turnDelivery={composerDeliveryInput}
                runClock={composerRunClock}
                providerStatuses={providerStatuses}
                handleFocusedSwitchModelAndRetry={handleFocusedSwitchModelAndRetry}
                handleFocusedResendCancelled={handleFocusedResendCancelled}
                handleFocusedSendQueuedNow={handleFocusedSendQueuedNow}
                handleFocusedRetry={handleFocusedRetry}
                handleFocusedChooseModel={handleFocusedChooseModel}
                handleTimelineCopyText={handleTimelineCopyText}
                handleFocusedFeedback={handleFocusedFeedback}
                handleTimelineA2UIAction={handleTimelineA2UIAction}
                handleDecisionOptionClick={handleDecisionOptionClick}
                runningPpc={runningPpc}
                handleRunProposeProbeCompose={handleRunProposeProbeCompose}
              />
            )
          )}
        </div>

        {/* Floating Bottom Codex-Style 2-Tier Prompt Composer (Hidden on bird's-eye All-Epics Overview Board) */}
        {stateLoaded && (activeQuickSession || (centerMode !== "all_epics" && centerMode !== "project_hub" && centerMode !== "github_issues" && centerMode !== "attention_queue" && centerMode !== "chia")) && (
          <div className="codex-composer-shell" ref={setComposerElement}>
            <PromptComposer
              draft={promptInput}
              setDraft={setPromptInput}
              textareaRef={promptTextareaRef}
              onSubmit={handleConductorPromptSubmit}
              onNavigateHistory={(dir) => navigateComposerHistory(dir)}
              repoFiles={repoFiles}
              activeAgent={selectedAgent}
              isRunning={composerRunning}
              isStopping={composerStopping}
              isSubmitting={composerSubmitting}
              disabled={!stateLoaded}
              placeholder={
                !activeQuickSession && centerMode === "new_session"
                  ? "何でもどうぞ"
                  : activeQuickSession ||
                    (centerMode === "focus_card" && focusedSubItem)
                  ? `${AGENT_LABELS[selectedAgent].short} と作業する`
                  : "指示を入力"
              }
              pastedImages={pastedImages}
              setPastedImages={setPastedImages}
              onAppendImageFiles={appendImageFiles}
              onPreviewImage={(img) => setComposerPreviewImage(img)}
              attachedContextItems={attachedContextItems}
              setAttachedContextItems={setAttachedContextItems}
              goalMode={goalMode}
              orchestratorMode={orchestratorMode}
              onToggleGoalMode={() => {
                const current = executionSettingsRef.current;
                updateExecutionSettings(
                  { ...current.executionConfig, mode: "standard" },
                  !current.goalMode
                );
              }}
              approvalMode={approvalMode}
              onChangeApprovalMode={updateApprovalMode}
              onCreateNewQuickSession={handleCreateNewQuickSession}
              onNotifyToast={setToastMessage}
              statusLabel={composerStatusLabel}
              showStopGroup={
                composerRunning ||
                composerStopping ||
                managedPlanQueued ||
                pendingTurnCount > 0
              }
              onStop={() => {
                if (activeQuickSession) {
                  void handleStopSession(
                    activeQuickSession.id,
                    activeQuickSession.title
                  );
                } else if (focusedSubItem) {
                  void handleStopSession(
                    focusedSubItem.id,
                    focusedSubItem.title,
                    activeEpic?.id
                  );
                }
              }}
              stopAndRetryOptions={
                composerRunning &&
                !composerStopping &&
                centerMode === "focus_card" &&
                composerSession
                  ? (() => {
                      const nowSec = Math.floor(Date.now() / 1000);
                      return providerStatuses
                        .filter(
                          (p) =>
                            p.logged_in &&
                            p.available &&
                            p.id !== selectedAgent &&
                            p.status_level !== "cooldown" &&
                            !(
                              typeof p.cooldown_until_epoch === "number" &&
                              p.cooldown_until_epoch > nowSec
                            ) &&
                            p.remaining_percent !== 0
                        )
                        .map((p) => {
                          const spec =
                            UNIFIED_MODEL_CATALOG.find(
                              (m) =>
                                m.agent === p.id &&
                                !m.isOrchestrator &&
                                m.tier === "flagship"
                            ) ?? UNIFIED_MODEL_CATALOG.find((m) => m.agent === p.id);
                          return spec
                            ? {
                                providerId: p.id,
                                modelId: spec.id,
                                modelLabel: spec.label,
                                agentLabel: AGENT_LABELS[p.id].short,
                              }
                            : null;
                        })
                        .filter(
                          (x): x is NonNullable<typeof x> => x !== null
                        );
                    })()
                  : []
              }
              onStopAndRetry={
                composerSession
                  ? async (providerId, modelId) => {
                      const sid = composerSession.id;
                      const epId = activeQuickSession
                        ? undefined
                        : activeEpic?.id;
                      await handleStopSession(sid, composerSession.title, epId);
                      await handleSwitchModelAndRetry(
                        sid,
                        providerId,
                        modelId,
                        epId
                      );
                    }
                  : undefined
              }
              composerMenuOpen={
                composerMenuOpen === "context" ||
                composerMenuOpen === "approval" ||
                composerMenuOpen === "model"
                  ? composerMenuOpen
                  : null
              }
              setComposerMenuOpen={(next) =>
                setComposerMenuOpen((prev) =>
                  typeof next === "function"
                    ? next(
                        prev === "context" ||
                          prev === "approval" ||
                          prev === "model"
                          ? prev
                          : null
                      )
                    : next
                )
              }
              topStrip={
                <div className="codex-composer-top-strip">
                  <div className="codex-top-strip-left">
                    <ComposerEnvironmentStrip
                      centerMode={centerMode}
                      activeEpic={activeEpic}
                      activeQuickSession={activeQuickSession}
                      focusedSubItem={focusedSubItem}
                      activeProject={activeProject}
                      workspaceInfo={workspaceInfo}
                      selectedSessionRepoPath={effectiveSessionRepoPath}
                      setSelectedSessionRepoPath={setSelectedSessionRepoPath}
                      customRepoPathInput={customRepoPathInput}
                      setCustomRepoPathInput={setCustomRepoPathInput}
                      draftSessionConfig={draftSessionConfig}
                      setDraftSessionConfig={setDraftSessionConfig}
                      composerMenuOpen={composerMenuOpen}
                      setComposerMenuOpen={setComposerMenuOpen}
                      handleSwitchRepository={handleSwitchRepository}
                      currentWorktreePath={currentWorktreePath}
                      onOpenInFinder={(targetPath) => {
                        void handleOpenInExternalApp("finder", targetPath, "フォルダ");
                      }}
                      onOpenRightFiles={() =>
                        openOrActivateRightTab("files", { title: "ファイル" })
                      }
                    />
                    <TargetEpicTrigger
                      centerMode={centerMode}
                      activeQuickSession={activeQuickSession}
                      epics={epics}
                      draftSessionConfig={draftSessionConfig}
                      setDraftSessionConfig={setDraftSessionConfig}
                      composerMenuOpen={composerMenuOpen}
                      setComposerMenuOpen={setComposerMenuOpen}
                    />
                    <ComposerIssuePicker
                      centerMode={centerMode}
                      activeQuickSession={activeQuickSession}
                      focusedSubItem={focusedSubItem}
                      repoPath={activeSessionRepoPath}
                      draftSessionConfig={draftSessionConfig}
                      setDraftSessionConfig={setDraftSessionConfig}
                      composerMenuOpen={composerMenuOpen}
                      setComposerMenuOpen={setComposerMenuOpen}
                      promptInput={promptInput}
                      setPromptInput={setPromptInput}
                    />
                  </div>
                  <ComposerRightActionBar
                    centerMode={centerMode}
                    activeEpic={activeEpic}
                    activeQuickSession={activeQuickSession}
                    focusedSubItem={focusedSubItem}
                    healingTargetId={healingTargetId}
                    handleSelfHealPrOrItem={handleSelfHealPrOrItem}
                    handleOpenDiffModal={handleOpenDiffModal}
                    setSettingsTab={setSettingsTab}
                    setIsSettingsOpen={setIsSettingsOpen}
                  />
                </div>
              }
              modelSelectorSlot={
                <ComposerModelSelectorSlot
                  stateLoaded={stateLoaded}
                  orchestratorMode={orchestratorMode}
                  executionConfig={executionConfig}
                  subagent={subagent}
                  composerMenuOpen={composerMenuOpen}
                  setComposerMenuOpen={setComposerMenuOpen}
                  handleExecutionModeChange={handleExecutionModeChange}
                  updateExecutionRoleSelection={updateExecutionRoleSelection}
                  updateStandardSelection={updateStandardSelection}
                  selectStandardModelFromComposer={selectStandardModelFromComposer}
                  renderCodexModelEffortPopover={renderCodexModelEffortPopover}
                />
              }
            />
          </div>
        )}
        </div>
        {stateLoaded && isSessionMenuOpen && (activeQuickSession || (selectedSubItemId && focusedSubItem)) && (
          <SessionGitHubMenuPane
            repoPath={activeSessionRepoPath}
            worktreeBranch={
              (activeQuickSession?.liveBranch || activeQuickSession?.worktreeBranch) ??
              (focusedSubItem?.liveBranch || focusedSubItem?.worktreeBranch) ??
              ""
            }
            linkedIssues={resolveLinkedIssues(activeQuickSession ?? focusedSubItem ?? {})}
            linkedPrs={resolveLinkedPrs(activeQuickSession ?? focusedSubItem ?? {})}
            prAutopilot={sessionPrAutopilot}
            completion={sessionCompletion}
            activeEpic={
              !activeQuickSession && activeEpic
                ? { id: activeEpic.id, name: activeEpic.name }
                : undefined
            }
            onClose={() => setIsSessionMenuOpen(false)}
            onLinkIssue={handleLinkIssueToCurrentSession}
            onUnlinkIssue={handleUnlinkIssueFromCurrentSession}
            onLinkPr={handleLinkPrToCurrentSession}
            onUnlinkPr={handleUnlinkPrFromCurrentSession}
            onOpenIssueInView={openGitHubIssueInView}
            onOpenPrInView={openGitHubPrInView}
            onNavigateToEpic={
              !activeQuickSession && activeEpic
                ? (epicId) => {
                    setActiveEpicId(epicId);
                    setSelectedSubItemId(null);
                    setSelectedQuickId(null);
                    setCenterMode("table");
                  }
                : undefined
            }
          />
        )}
        </div>
      </main>

      {/* ================= CODEX-STYLE MULTI-TAB RIGHT WORKSPACE DOCK (In-App Browser, Changes, Terminal, Files, Side Chat) ================= */}
      {stateLoaded && isRightSideOpen && (
        <RightWorkspaceDock
          resizingPane={resizingPane}
          setResizingPane={setResizingPane}
          rightPanelExpanded={rightPanelExpanded}
          setRightPanelExpanded={setRightPanelExpanded}
          rightPanelWidth={rightPanelWidth}
          setRightPanelWidth={setRightPanelWidth}
          setIsRightSideOpen={setIsRightSideOpen}
          rightTabs={rightTabs}
          setRightTabs={setRightTabs}
          activeRightTabId={activeRightTabId}
          setActiveRightTabId={setActiveRightTabId}
          openOrActivateRightTab={openOrActivateRightTab}
          handleCloseRightTab={handleCloseRightTab}
          rightToolsMenuOpen={rightToolsMenuOpen}
          setRightToolsMenuOpen={setRightToolsMenuOpen}
          otherToolsMenuOpen={otherToolsMenuOpen}
          setOtherToolsMenuOpen={setOtherToolsMenuOpen}
          workspaceInfo={workspaceInfo}
          activeEpic={activeEpic}
          activeQuickSession={activeQuickSession}
          focusedSubItem={focusedSubItem}
          selectedSubItemId={selectedSubItemId}
          centerMode={centerMode}
          currentWorktreeBranch={dockWorkspace.branch}
          currentWorktreePath={dockWorkspace.path}
          preferredExternalEditor={preferredExternalEditor}
          handleOpenInExternalApp={handleOpenInExternalApp}
          setSubagentPaneHost={setSubagentPaneHost}
          browserActiveUrl={browserActiveUrl}
          browserShowFullUrl={browserShowFullUrl}
          rightNavInput={rightNavInput}
          setRightNavInput={setRightNavInput}
          rightUrlFocused={rightUrlFocused}
          setRightUrlFocused={setRightUrlFocused}
          browserHistoryItems={browserHistoryItems}
          setBrowserHistoryItems={setBrowserHistoryItems}
          extractSearchQueryFromUrl={extractSearchQueryFromUrl}
          extractBrowserDomain={extractBrowserDomain}
          handleBrowserNavigate={handleBrowserNavigate}
          openInDefaultBrowser={handleOpenInDefaultBrowser}
          handleBrowserHistoryStep={handleBrowserHistoryStep}
          browserLiveIframeRef={browserLiveIframeRef}
          browserViewportContainerRef={browserViewportContainerRef}
          postToNativeMultiwebview={postToNativeMultiwebview}
          sendBrowserCdpAction={sendBrowserCdpAction}
          setAttachedContextItems={setAttachedContextItems}
          setPastedImages={setPastedImages}
          setSettingsTab={setSettingsTab}
          browserReloadTick={browserReloadTick}
          setBrowserReloadTick={setBrowserReloadTick}
          browserProfileInfo={browserProfileInfo}
          handleAutofillCredential={handleAutofillCredential}
          browserZoom={browserZoom}
          setBrowserZoom={setBrowserZoom}
          browserDeviceToolbar={browserDeviceToolbar}
          setBrowserDeviceToolbar={setBrowserDeviceToolbar}
          browserDesignMode={browserDesignMode}
          setBrowserDesignMode={setBrowserDesignMode}
          browserFindOpen={browserFindOpen}
          setBrowserFindOpen={setBrowserFindOpen}
          browserFindQuery={browserFindQuery}
          setBrowserFindQuery={setBrowserFindQuery}
          browserRunning={browserRunning}
          setBrowserRunning={setBrowserRunning}
          rightMoreMenuOpen={rightMoreMenuOpen}
          setRightMoreMenuOpen={setRightMoreMenuOpen}
          setBrowserExtensionsSubview={setBrowserExtensionsSubview}
          setIsSettingsOpen={setIsSettingsOpen}
          refreshBrowserProfileInfo={refreshBrowserProfileInfo}
          handleClearIsolatedCookies={handleClearIsolatedCookies}
          handleSyncAllWorktreesAndPrs={handleSyncAllWorktreesAndPrs}
          repoFiles={repoFiles}
          selectedRightFile={selectedRightFile}
          selectedRightFileContent={selectedRightFileContent}
          rightFileLoading={rightFileLoading}
          rightFileEditMode={rightFileEditMode}
          rightFileDirty={rightFileDirty}
          rightFileTruncated={rightFileTruncated}
          highlightedRightFileLine={highlightedRightFileLine}
          highlightedCodeRowRef={highlightedCodeRowRef}
          rightFilesTreeOpen={rightFilesTreeOpen}
          setRightFilesTreeOpen={setRightFilesTreeOpen}
          rightFileFilter={rightFileFilter}
          setRightFileFilter={setRightFileFilter}
          rightFileSearchMode={rightFileSearchMode}
          setRightFileSearchMode={setRightFileSearchMode}
          rightGrepLoading={rightGrepLoading}
          rightGrepMatches={rightGrepMatches}
          handleFilesSelectFile={handleFilesSelectFile}
          handleFilesClearSelected={handleFilesClearSelected}
          handleFilesToggleEditMode={handleFilesToggleEditMode}
          handleFilesChangeContent={handleFilesChangeContent}
          handleSaveRightFile={handleSaveRightFile}
          handleDeleteSelectedRightFile={handleDeleteSelectedRightFile}
          handleCreateNewRightFile={handleCreateNewRightFile}
          handleFilesShowChanges={handleFilesShowChanges}
          handleFilesAttachToChat={handleFilesAttachToChat}
          handleFilesQuoteLines={handleFilesQuoteLines}
          selectedAgent={selectedAgent}
          sideChatModelId={sideChatModelId}
          setSideChatModelId={setSideChatModelId}
          sideChatEffort={sideChatEffort}
          setSideChatEffort={setSideChatEffort}
          sideChatMessages={sideChatMessages}
          setSideChatMessages={sessionUi.bound.setSideChatMessages}
          sideChatInput={sideChatInput}
          setSideChatInput={setSideChatInput}
          sideChatLoading={sideChatLoading}
          setSideChatLoading={sessionUi.bound.setSideChatLoading}
          sideChatMenuOpen={sideChatMenuOpen}
          setSideChatMenuOpen={setSideChatMenuOpen}
          renderCodexModelEffortPopover={renderCodexModelEffortPopover}
          rightChangesDiff={rightChangesDiff}
          rightChangesFilter={rightChangesFilter}
          setRightChangesFilter={setRightChangesFilter}
          rightChangesSelectedFile={rightChangesSelectedFile}
          setRightChangesSelectedFile={setRightChangesSelectedFile}
          rightCommitMessage={rightCommitMessage}
          setRightCommitMessage={sessionUi.bound.setRightCommitMessage}
          prDetailsOpen={prDetailsOpen}
          setPrDetailsOpen={setPrDetailsOpen}
          prDetailsState={prDetailsState}
          promptTextareaRef={promptTextareaRef}
          setPromptInput={setPromptInput}
          setToastMessage={setToastMessage}
          handleLoadRightChangesDiff={handleLoadRightChangesDiff}
          handleDiscardActiveDiffFile={handleDiscardActiveDiffFile}
          handleLoadPrDetails={handleLoadPrDetails}
          handleCommitWorktree={handleCommitWorktree}
          handleCreatePrFromWorktree={handleCreatePrFromWorktree}
          handleMergeWorktreeToBase={handleMergeWorktreeToBase}
          handleVerifyWorktreeWithHarness={handleVerifyWorktreeWithHarness}
          handleOpenDiffModal={handleOpenDiffModal}
          handleMarkPrReady={handleMarkPrReady}
          handleChangesQuoteDiffLine={handleChangesQuoteDiffLine}
        />
      )}

      {/* ================= LIVE UNIFIED DIFF VIEWER MODAL ================= */}
      <DiffViewerModal
        diffModalState={diffModalState}
        onClose={() => setDiffModalState(null)}
        onVerifyWorktreeWithHarness={handleVerifyWorktreeWithHarness}
        onCommitWorktree={handleCommitWorktree}
        onCreatePrFromWorktree={handleCreatePrFromWorktree}
        onMergeWorktreeToBase={handleMergeWorktreeToBase}
        onOpenInExternalApp={handleOpenInExternalApp}
      />

      {workEntityDispatch.dialog}

      {/* ================= 2-PANE APPLICATION SETTINGS MODAL (⌘,) ================= */}
      <SettingsModal
        isSettingsOpen={isSettingsOpen}
        setIsSettingsOpen={setIsSettingsOpen}
        onOpenChiaWorkspace={(tab) => {
          setIsSettingsOpen(false);
          handleOpenChiaWorkspace(tab);
        }}
        settingsTab={settingsTab}
        setSettingsTab={setSettingsTab}
        browserExtensionsSubview={browserExtensionsSubview}
        setBrowserExtensionsSubview={setBrowserExtensionsSubview}
        compressedCapsules={compressedCapsules}
        harnessLessons={harnessLessons}
        workspaceInfo={workspaceInfo}
        displayName={displayName}
        setDisplayName={setDisplayName}
        detectedPackageManager={detectedPackageManager}
        harnessMode={harnessMode}
        setHarnessMode={setHarnessMode}
        nativeRuleFiles={nativeRuleFiles}
        notifyNeedsDecisionOnly={notifyNeedsDecisionOnly}
        setNotifyNeedsDecisionOnly={setNotifyNeedsDecisionOnly}
        computerBackgroundMode={computerBackgroundMode}
        setComputerBackgroundMode={setComputerBackgroundMode}
        computerAutoVerifyShot={computerAutoVerifyShot}
        setComputerAutoVerifyShot={setComputerAutoVerifyShot}
        agentSkillComputerUse={agentSkillComputerUse}
        setAgentSkillComputerUse={setAgentSkillComputerUse}
        worktreeDepStrategy={worktreeDepStrategy}
        setWorktreeDepStrategy={setWorktreeDepStrategy}
        autoCleanMergedWorktree={autoCleanMergedWorktree}
        setAutoCleanMergedWorktree={setAutoCleanMergedWorktree}
        autoPushAfterHeal={autoPushAfterHeal}
        setAutoPushAfterHeal={setAutoPushAfterHeal}
        autoSmartArchiveEnabled={autoSmartArchiveEnabled}
        setAutoSmartArchiveEnabled={setAutoSmartArchiveEnabled}
        autoArchiveIdleHours={autoArchiveIdleHours}
        setAutoArchiveIdleHours={setAutoArchiveIdleHours}
        setArchiveDrawerOpen={setArchiveDrawerOpen}
        autoReflectionEnabled={autoReflectionEnabled}
        setAutoReflectionEnabled={setAutoReflectionEnabled}
        shadowReviewEnabled={shadowReviewEnabled}
        setShadowReviewEnabled={setShadowReviewEnabled}
        deltaReflectionEnabled={deltaReflectionEnabled}
        setDeltaReflectionEnabled={setDeltaReflectionEnabled}
        autoSelfHealEnabled={autoSelfHealEnabled}
        setAutoSelfHealEnabled={setAutoSelfHealEnabled}
        runningPpc={runningPpc}
        latestPpcResult={latestPpcResult}
        handleRunProposeProbeCompose={handleRunProposeProbeCompose}
        handleRunSmartArchiveSweep={handleRunSmartArchiveSweep}
        connectivityReport={connectivityReport}
        refreshConnectivityReport={refreshConnectivityReport}
        handleSyncGitHubIssuesAndPrs={handleSyncGitHubIssuesAndPrs}
        setToastMessage={setToastMessage}
        toolchains={toolchains}
        rescanningToolchains={rescanningToolchains}
        onRescanToolchains={() => void handleRescanToolchains()}
        providerStatuses={providerStatuses}
        providerRefreshing={providerRefreshing}
        refreshProviderStatuses={refreshProviderStatuses}
        ignoredUnknownModels={ignoredUnknownModels}
        defaultConductorAgent={defaultConductorAgent}
        setDefaultConductorAgent={setDefaultConductorAgent}
        defaultConductorModelId={defaultConductorModelId}
        setDefaultConductorModelId={setDefaultConductorModelId}
        defaultConductorEffort={defaultConductorEffort}
        setDefaultConductorEffort={setDefaultConductorEffort}
        chiaModelMode={chiaModelMode}
        setChiaModelMode={setChiaModelMode}
        chiaAgent={chiaAgent}
        setChiaAgent={setChiaAgent}
        chiaModelId={chiaModelId}
        setChiaModelId={setChiaModelId}
        chiaEffort={chiaEffort}
        setChiaEffort={setChiaEffort}
        chiaKarte={chiaKarte}
        onToggleChiaKarteLearning={() => void handleToggleChiaKarteLearning()}
        onCorrectChiaKarteEntry={handleCorrectChiaKarteEntry}
        onDeleteChiaKarteEntry={(id) => void handleDeleteChiaKarteEntry(id)}
        chiaAppearance={chiaStatus?.appearance}
        globalSettingsSaveState={globalSaveState}
        onUpdateChiaAppearance={(patch) => handleUpdateChiaAppearance(patch)}
        projects={projectsPayload.projects}
        residentStatus={residentStatus}
        residentPaused={residentStatus?.paused ?? false}
        onToggleResidentPause={() => void handleToggleResidentPause()}
        onUpdateProjectResident={(projectId, residentAgent) =>
          handleUpdateProject({ id: projectId, residentAgent })
        }
        defaultWorkerAgent={defaultWorkerAgent}
        setDefaultWorkerAgent={setDefaultWorkerAgent}
        defaultWorkerModelId={defaultWorkerModelId}
        setDefaultWorkerModelId={setDefaultWorkerModelId}
        defaultWorkerEffort={defaultWorkerEffort}
        setDefaultWorkerEffort={setDefaultWorkerEffort}
        defaultReviewerAgent={defaultReviewerAgent}
        setDefaultReviewerAgent={setDefaultReviewerAgent}
        defaultReviewerModelId={defaultReviewerModelId}
        setDefaultReviewerModelId={setDefaultReviewerModelId}
        defaultReviewerEffort={defaultReviewerEffort}
        setDefaultReviewerEffort={setDefaultReviewerEffort}
        lightweightModelId={lightweightModelId}
        setLightweightModelId={setLightweightModelId}
        lightweightEffort={lightweightEffort}
        replyPolishModel={replyPolishModel}
        replyPolishSettings={replyPolishSettings}
        setReplyPolishSettings={setReplyPolishSettings}
        setLightweightEffort={setLightweightEffort}
        sideChatModelId={sideChatModelId}
        setSideChatModelId={setSideChatModelId}
        sideChatEffort={sideChatEffort}
        setSideChatEffort={setSideChatEffort}
        updateStandardSelection={updateDefaultStandardSelection}
        updateExecutionRoleSelection={updateDefaultRoleSelection}
        openSettingsPopover={openSettingsPopover}
        setOpenSettingsPopover={setOpenSettingsPopover}
        harnessComponents={harnessComponents}
        setHarnessComponents={setHarnessComponents}
        expandedHarnessKind={expandedHarnessKind}
        setExpandedHarnessKind={setExpandedHarnessKind}
        handleSyncHarnessComponentToBackend={handleSyncHarnessComponentToBackend}
        toolRegistry={toolRegistry}
        toolRegistryScopeFilter={toolRegistryScopeFilter}
        setToolRegistryScopeFilter={setToolRegistryScopeFilter}
        isCapabilityEnabled={isCapabilityEnabled}
        handleToggleCapability={handleToggleCapability}
        handleRescanCapabilities={handleRescanCapabilities}
        newCapabilityFormOpen={newCapabilityFormOpen}
        setNewCapabilityFormOpen={setNewCapabilityFormOpen}
        newCapName={newCapName}
        setNewCapName={setNewCapName}
        newCapCategory={newCapCategory}
        setNewCapCategory={setNewCapCategory}
        newCapSource={newCapSource}
        setNewCapSource={setNewCapSource}
        newCapDesc={newCapDesc}
        setNewCapDesc={setNewCapDesc}
        newCapTools={newCapTools}
        setNewCapTools={setNewCapTools}
        newCapMcpCommand={newCapMcpCommand}
        setNewCapMcpCommand={setNewCapMcpCommand}
        newCapMcpArgs={newCapMcpArgs}
        setNewCapMcpArgs={setNewCapMcpArgs}
        newCapMcpEnv={newCapMcpEnv}
        setNewCapMcpEnv={setNewCapMcpEnv}
        handleRegisterCustomCapability={handleRegisterCustomCapability}
        handleRemoveCustomCapability={handleRemoveCustomCapability}
        showRegistryManifestPreview={showRegistryManifestPreview}
        setShowRegistryManifestPreview={setShowRegistryManifestPreview}
        toolRegistryManifestPreview={toolRegistryManifestPreview}
        toolRegistryMcpPreview={toolRegistryMcpPreview}
        handleSpawnSubagentInWorktree={handleSpawnSubagentInWorktree}
        browserProfileInfo={browserProfileInfo}
        refreshBrowserProfileInfo={refreshBrowserProfileInfo}
        customExtPathInput={customExtPathInput}
        setCustomExtPathInput={setCustomExtPathInput}
        handleImportChromeExtension={handleImportChromeExtension}
        browserOpenLocalIn={browserOpenLocalIn}
        setBrowserOpenLocalIn={setBrowserOpenLocalIn}
        browserOpenWebIn={browserOpenWebIn}
        setBrowserOpenWebIn={setBrowserOpenWebIn}
        browserAutoSignIn={browserAutoSignIn}
        setBrowserAutoSignIn={setBrowserAutoSignIn}
        browserSavePasswords={browserSavePasswords}
        setBrowserSavePasswords={setBrowserSavePasswords}
        browserShowFullUrl={browserShowFullUrl}
        setBrowserShowFullUrl={setBrowserShowFullUrl}
        newCredOrigin={newCredOrigin}
        setNewCredOrigin={setNewCredOrigin}
        newCredUsername={newCredUsername}
        setNewCredUsername={setNewCredUsername}
        newCredPassword={newCredPassword}
        setNewCredPassword={setNewCredPassword}
        handleSaveIsolatedCredential={handleSaveIsolatedCredential}
        handleDeleteIsolatedCredential={handleDeleteIsolatedCredential}
        handleAutofillCredential={handleAutofillCredential}
        handleClearIsolatedCookies={handleClearIsolatedCookies}
        browserSitePermissions={browserSitePermissions}
        setBrowserSitePermissions={setBrowserSitePermissions}
      />

      {/* ================= ⌘K / ⌘P GLOBAL COMMAND PALETTE MODAL ================= */}
      <CommandPaletteModal
        open={stateLoaded && commandPaletteOpen}
        query={commandPaletteQuery}
        activeIndex={commandPaletteActiveIndex}
        mode={commandPaletteMode}
        repoFiles={repoFiles}
        epics={epics}
        quickSessions={quickSessions}
        compressedCapsules={compressedCapsules}
        onClose={() => setCommandPaletteOpen(false)}
        onChangeQuery={setCommandPaletteQuery}
        onChangeActiveIndex={setCommandPaletteActiveIndex}
        onCreateNewQuickSession={handleCreateNewQuickSession}
        onCreateNewEpic={handleCreateNewEpic}
        onShowOverviewBoard={() => {
          setSelectedQuickId(null);
          setSelectedSubItemId(null);
          setCenterMode("all_epics");
        }}
        onSyncAllWorktreesAndPrs={handleSyncAllWorktreesAndPrs}
        onOpenHarnessSettings={() => {
          setSettingsTab("harness");
          setIsSettingsOpen(true);
        }}
        onToggleLeftSidebar={() => setIsLeftSidebarCollapsed((v) => !v)}
        onToggleRightPanel={() => setIsRightSideOpen((v) => !v)}
        onSelectEpic={(epicId) => {
          setSelectedQuickId(null);
          setActiveEpicId(epicId);
          setSelectedSubItemId(null);
          setCenterMode("table");
        }}
        onSelectSubItem={(epicId, subId) => {
          setSelectedQuickId(null);
          setActiveEpicId(epicId);
          setSelectedSubItemId(subId);
          setCenterMode("focus_card");
        }}
        onSelectQuickSession={(quickId) => {
          setSelectedQuickId(quickId);
          setSelectedSubItemId(null);
          setCenterMode("focus_card");
        }}
        onHydrateCapsule={handleHydrateCapsule}
        onOpenArchive={() => setArchiveDrawerOpen(true)}
        onArchiveCurrent={() => {
          const currentQuick = selectedQuickId
            ? quickSessions.find((q) => q.id === selectedQuickId)
            : undefined;
          const currentSub =
            selectedSubItemId && activeEpic
              ? activeEpic.items.find((i) => i.id === selectedSubItemId)
              : undefined;
          if (currentQuick) {
            handleCompressQuickSession(
              currentQuick,
              "手動アーカイブ（いつでも復元可）"
            );
          } else if (currentSub && activeEpic) {
            handleCompressSubItem(
              activeEpic.id,
              currentSub,
              "手動アーカイブ（いつでも復元可）"
            );
          } else if (activeEpic) {
            handleArchiveEpic(activeEpic, "手動アーカイブ（いつでも復元可）");
          }
        }}
        onOpenFile={(relPath) =>
          openOrActivateRightTab("files", {
            title: relPath.split("/").pop() || "ファイル",
            filePath: relPath,
          })
        }
      />

      <ArchiveDrawer
        open={archiveDrawerOpen}
        capsules={compressedCapsules}
        onClose={() => setArchiveDrawerOpen(false)}
        onRestore={handleHydrateCapsule}
        onPermanentDelete={handlePermanentDeleteCapsule}
        onSweepCompleted={handleRunSmartArchiveSweep}
        onClearAll={handleClearAllArchives}
        ignoreOutsideClickSelector=".sidebar-archive-trigger, .sidebar-project-action-btn"
        projects={projectsPayload.projects}
        activeProjectId={projectsPayload.activeProjectId}
        targetProjectId={archiveTargetProjectId}
        onSelectTargetProject={(pid) => void handleOpenProjectArchives(pid)}
        targetCapsules={archiveTargetCapsules}
        loadingTargetArchives={archiveTargetLoading}
        archivedProjects={archivedProjects}
        onRestoreProject={(p) => void handleRestoreProject(p)}
        onPermanentDeleteProject={handlePermanentDeleteProject}
      />

      <ProjectCreateModal
        open={projectCreateOpen}
        spaces={projectsPayload.spaces}
        activeSpaceId={projectsPayload.activeSpaceId}
        detectedRepos={workspaceInfo.repositories ?? []}
        defaultParentDir={
          workspaceInfo.repoPath
            ? workspaceInfo.repoPath.split("/").slice(0, -1).join("/") || "/"
            : "/"
        }
        busy={projectCreateBusy}
        onClose={() => setProjectCreateOpen(false)}
        onSubmit={handleCreateProject}
        onPickNativeFolder={handlePickNativeFolderForCreate}
      />

      <ProjectQuickJumpModal
        open={projectQuickJumpOpen}
        projects={projectsPayload.projects}
        spaces={projectsPayload.spaces}
        activeProjectId={projectsPayload.activeProjectId}
        activeSpaceId={projectsPayload.activeSpaceId}
        onClose={() => setProjectQuickJumpOpen(false)}
        onSelectProject={(pid) => void handleSwitchProject(pid)}
        onOpenCreateProject={() => setProjectCreateOpen(true)}
      />

      <ReplyPolishConsentDialog
        open={replyPolishConsentOpen}
        polishModelId={replyPolishModel.modelId}
        onAccept={handleReplyPolishConsentAccept}
        onDecline={handleReplyPolishConsentDecline}
      />
      <ConfirmDialog
        open={Boolean(confirmDialogState?.open)}
        title={confirmDialogState?.title || "確認"}
        message={confirmDialogState?.message || ""}
        confirmLabel={confirmDialogState?.confirmLabel}
        destructive={confirmDialogState?.destructive}
        onConfirm={() => confirmDialogState?.onConfirm()}
        onCancel={() => setConfirmDialogState(null)}
      />
      {composerPreviewImage && (
        <ImagePreview
          src={composerPreviewImage.src}
          name={composerPreviewImage.name}
          onClose={() => setComposerPreviewImage(null)}
        />
      )}
    </div>
    </ReplyPolishProvider>
    </ProviderAuthContext.Provider>
  );
}
