import { useEffect, useRef, useState, type Dispatch, type MouseEvent, type MutableRefObject, type SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { computeEpicStageFromItems, resolveRunStartStage, resolveSubItemStage } from "../lib/sessionStatus";
import {
  assignIssueToEpic,
  buildIssueStartLinkFields,
  buildNewSessionIssueFields,
  collectLinkedIssueNumbers,
  linkIssueToSession,
  unlinkIssueFromSession,
  type SessionLinkTarget,
} from "../lib/githubIssues";
import {
  applyLiveWorktreesToEpics,
  applyLiveWorktreesToQuickSessions,
  applyPrSyncToEpic,
  applyPrSyncToQuickSession,
  buildPrSyncContext,
  collectSessionBranches,
  collectSessionWorktreePaths,
  createCoalescedAsyncRunner,
  linkPrToSession,
  unlinkPrFromSession,
} from "../lib/githubPullRequests";
import {
  appendPpcLessonToHarness,
  applySelfHealToEpics,
  applyVerifyDataToQuickSession,
  applyVerifyDataToSubItem,
  buildVerifyArtifacts,
  collectAutoHealTargets,
  isLiveWorktreeEntry,
  isSyncedIssueItem,
  isSyncedPrItem,
  mergeGitHubItemsIntoEpic,
  rescanToolchainsAndCatalog,
  resolvePpcTargetTask,
  runTwoPhasePpc,
  syncLinkedIssuesInQuickSessions,
} from "../lib/harnessHelpers";
import {
  applyPrsByNumberToCapsule,
  applyPrsByNumberToEpic,
  applyPrsByNumberToList,
  applyPrsByNumberToQuickSession,
  buildLinkedWorkWatchRequest,
  collectOpenLinkedPrNumbers,
  parsePrsByNumberResponse,
} from "../lib/linkedWorkWatch";
import { releaseSubItemManualCompletion } from "../lib/sessionCompletion";
import { AGENT_LABELS } from "../lib/modelCatalog";
import {
  asNumber,
  asString,
  filterArray,
  isJsonRecord,
  isToolchainStatus,
  readJsonRecord,
} from "../lib/workspaceGuards";
import type {
  AgentKind,
  CenterMode,
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  HarnessComponentItem,
  HarnessComponentKind,
  HarnessLessonItem,
  HarnessPpcRunResult,
  LinkedGitHubIssue,
  QuickStandaloneSession,
  ReasoningEffort,
  ToolchainStatus,
  WorkStage,
  WorkspaceInfo,
} from "../types/kanban";

export interface UseHarnessAndGitHubParams {
  stateLoaded: boolean;
  isSwitchingRepoRef: MutableRefObject<boolean>;
  repoEpochRef: MutableRefObject<number>;
  epics: EpicGroup[];
  setEpics: Dispatch<SetStateAction<EpicGroup[]>>;
  activeEpic: EpicGroup | undefined;
  activeQuickSession: QuickStandaloneSession | null;
  focusedSubItem: EpicSubItem | null;
  centerMode: CenterMode;
  quickSessions: QuickStandaloneSession[];
  setQuickSessions: Dispatch<SetStateAction<QuickStandaloneSession[]>>;
  compressedCapsules: CompressedSessionCapsuleItem[];
  setCompressedCapsules: Dispatch<SetStateAction<CompressedSessionCapsuleItem[]>>;
  setSelectedQuickId?: Dispatch<SetStateAction<string | null>> | undefined;
  setSelectedSubItemId?: Dispatch<SetStateAction<string | null>> | undefined;
  setCenterMode?: Dispatch<SetStateAction<CenterMode>> | undefined;
  runAgentSessionOnBackend?: (
    sessionId: string,
    title: string,
    agent: AgentKind,
    prompt: string,
    epicId?: string,
    modelOverride?: { modelId: string; effort: ReasoningEffort },
    runOptions?: {
      worktreeMode?: "worktree" | "current_branch" | "isolated_worktree" | undefined;
      issueNumber?: number | undefined;
    }
  ) => Promise<void>;
  workspaceInfo: WorkspaceInfo;
  setWorkspaceInfo: Dispatch<SetStateAction<WorkspaceInfo>>;
  defaultWorkerAgent: AgentKind;
  defaultWorkerModelId: string;
  defaultWorkerEffort: ReasoningEffort;
  defaultReviewerAgent: AgentKind;
  defaultReviewerModelId: string;
  defaultReviewerEffort: ReasoningEffort;
  shadowReviewEnabled: boolean;
  autoSelfHealEnabled: boolean;
  autoPushAfterHeal: boolean;
  harnessComponents: HarnessComponentItem[];
  setHarnessComponents: Dispatch<SetStateAction<HarnessComponentItem[]>>;
  setHarnessLessons: Dispatch<SetStateAction<HarnessLessonItem[]>>;
  latestDeltaNotice: { sessionId: string; lessonId: string; componentSlug: string; ruleText: string } | null;
  setLatestDeltaNotice: (val: null) => void;
  setLatestPpcResult: (val: HarnessPpcRunResult | null) => void;
  setSyncingWorktrees: (val: boolean) => void;
  setHealingTargetId: (val: string | null) => void;
  setRunningPpc: (val: boolean) => void;
  setToolchains: Dispatch<SetStateAction<ToolchainStatus[]>>;
  setToastMessage: (msg: string | null) => void;
  recordHarnessReflection: (
    target: HarnessComponentKind,
    source: string,
    title: string,
    content: string
  ) => Promise<void>;
  createPrFromWorktree: (opts: {
    title: string;
    branch: string;
    sessionId?: string | undefined;
    epicId?: string | undefined;
  }) => Promise<void>;
}

function buildQuickSessionRecordFromIssue(
  issue: LinkedGitHubIssue,
  opts: {
    repoName: string;
    repoPath: string;
    currentBranch: string;
    agent: AgentKind;
    modelId: string;
    effort: ReasoningEffort;
  }
): { session: QuickStandaloneSession; backendPrompt: string } {
  const now = Date.now();
  const newQuickId = `quick-${now}`;
  const rawPrompt = `#${issue.number} の要件を実装して検証してください`;
  const issueFields = buildNewSessionIssueFields(
    issue,
    `#${issue.number}`,
    rawPrompt,
    "isolated_worktree",
    opts.currentBranch || "main"
  );
  const session: QuickStandaloneSession = {
    id: newQuickId,
    prOrIssueCode: issueFields.prOrIssueCode,
    ...buildIssueStartLinkFields({ ...issueFields, issueState: issue.state }),
    title: issueFields.title,
    agent: opts.agent,
    modelId: opts.modelId,
    effort: opts.effort,
    status: "running",
    stage: "in_progress",
    worktreeBranch: issueFields.worktreeBranch,
    repo: opts.repoName || "workspace",
    repoPath: opts.repoPath || undefined,
    worktreeMode: "worktree",
    updatedAtRank: now,
    createdAtRank: now,
    dateGroup: "今日",
    pulseDigest: {
      conclusionLines: [`GitHub Issue (${issueFields.prOrIssueCode}): ${issue.title}`],
      blockerReason: "実行中",
      options: [],
    },
  };
  return { session, backendPrompt: issueFields.backendPrompt };
}

function buildIssueStartFields(item: EpicSubItem, currentBranch: string) {
  const issueNumber = item.issueNumber ?? 0;
  const rawPrompt = `#${issueNumber} の要件を実装して検証してください`;
  const linkedIssue: LinkedGitHubIssue = {
    number: issueNumber,
    code: item.prOrIssueCode || `#${issueNumber}`,
    title: item.title,
    body: item.issueBody ?? "",
    url: item.issueUrl ?? "",
    labels: item.issueLabels ?? [],
  };
  return buildNewSessionIssueFields(
    linkedIssue,
    item.prOrIssueCode,
    rawPrompt,
    "isolated_worktree",
    currentBranch || "main"
  );
}

function markSubItemIssueStarted(
  epics: EpicGroup[],
  epicId: string,
  itemId: string,
  worktreeBranch: string
): EpicGroup[] {
  const now = Date.now();
  return epics.map((ep) => {
    if (ep.id !== epicId) return ep;
    const nextItems = ep.items.map((it): EpicSubItem =>
      it.id !== itemId
        ? it
        : {
            ...releaseSubItemManualCompletion(it),
            stage: resolveRunStartStage(resolveSubItemStage(releaseSubItemManualCompletion(it))),
            health: "running_in_worktree",
            worktreeBranch,
            stateSummary: "Issue 対応を開始",
            updatedAtRank: now,
          }
    );
    return {
      ...ep,
      stage: computeEpicStageFromItems(nextItems),
      items: nextItems,
    };
  });
}

/** 監視は対象のセッションだけを送る（snapshotOverride は使わない）。それ以外は全体同期の本文。 */
function buildGitHubSyncBody(
  current: {
    epics: EpicGroup[];
    quickSessions: QuickStandaloneSession[];
    capsules: CompressedSessionCapsuleItem[];
  },
  snapshotOverride: { epicsSnapshot?: EpicGroup[] | undefined; quickSessionsSnapshot?: QuickStandaloneSession[] | undefined } | undefined,
  watchOnly: boolean | undefined
) {
  if (watchOnly) return buildLinkedWorkWatchRequest(current.epics, current.quickSessions, current.capsules);
  const epics = snapshotOverride?.epicsSnapshot ?? current.epics;
  const quickSessions = snapshotOverride?.quickSessionsSnapshot ?? current.quickSessions;
  return {
    issueNumbers: collectLinkedIssueNumbers(epics, quickSessions),
    branches: collectSessionBranches(epics, quickSessions),
    worktreePaths: collectSessionWorktreePaths(epics, quickSessions),
    prNumbers: collectOpenLinkedPrNumbers(epics, quickSessions, current.capsules),
  };
}

export function useHarnessAndGitHub(params: UseHarnessAndGitHubParams) {
  const {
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
    createPrFromWorktree,
  } = params;

  const [rescanningToolchains, setRescanningToolchains] = useState<boolean>(false);

  const handleRescanToolchains = async () => {
    if (rescanningToolchains) return;
    setRescanningToolchains(true);
    try {
      const ok = await rescanToolchainsAndCatalog();
      const tcRes = await apiFetch(`${BRIDGE_BASE_URL}/api/toolchains`);
      const tcData = await readJsonRecord(tcRes);
      if (tcRes.ok && tcData && Array.isArray(tcData["toolchains"])) {
        setToolchains(filterArray(tcData["toolchains"], isToolchainStatus));
      }
      setToastMessage(
        ok ? "✓ CLI とモデル一覧を更新しました" : "⚠ CLI 再検出に失敗しました"
      );
    } catch {
      setToastMessage("⚠ CLI 再検出に失敗しました");
    } finally {
      setRescanningToolchains(false);
    }
  };

  const applySyncedGitHubData = (data: Record<string, unknown>, watchOnly?: boolean) => {
    // 監視では Worktree や直近の PR から変更の行を足さない。紐付け済みの状態を更新するだけにする
    const syncedPrs = watchOnly ? [] : filterArray(data["prs"], isSyncedPrItem);
    const syncedIssues = filterArray(data["issues"], isSyncedIssueItem);
    const prSync = buildPrSyncContext(data);
    const prsByBranch = prSync.prsByBranch;
    const syncedIssuesByNumber = new Map(
      syncedIssues
        .filter((iss): iss is typeof iss & { number: number } => typeof iss.number === "number")
        .map((iss) => [iss.number, iss])
    );
    const hasBranchLinks =
      Object.keys(prsByBranch).length > 0 || Object.keys(prSync.prsByBranchAll).length > 0;
    if (syncedPrs.length > 0 || syncedIssues.length > 0 || hasBranchLinks) {
      setEpics((prev) => {
        const targetId = activeEpic?.id || prev[0]?.id;
        return prev.map((ep) => {
          const withItems = mergeGitHubItemsIntoEpic(ep, {
            syncedPrs: ep.id === targetId ? syncedPrs : [],
            syncedIssues,
            repoName: workspaceInfo.repoName,
            defaultWorkerAgent,
            defaultWorkerModelId,
            defaultWorkerEffort,
          });
          return applyPrSyncToEpic(withItems, prSync, syncedIssuesByNumber);
        });
      });
    }
    if (syncedIssues.length > 0 || hasBranchLinks) {
      setQuickSessions((prev) =>
        syncLinkedIssuesInQuickSessions(prev, syncedIssues).map((qs) =>
          applyPrSyncToQuickSession(qs, prSync, syncedIssuesByNumber)
        )
      );
    }
    applyPrsByNumberFromSync(data);
    return { syncedPrs, syncedIssues, prsByBranch };
  };

  /** ブランチで引けない（手動で紐付けた別ブランチの）PR と、アーカイブ済みのカプセルの状態を番号で更新する。 */
  const applyPrsByNumberFromSync = (data: Record<string, unknown>) => {
    const prsByNumber = parsePrsByNumberResponse(data["prsByNumber"]);
    if (prsByNumber.size === 0) return;
    setEpics((prev) => applyPrsByNumberToList(prev, (ep) => applyPrsByNumberToEpic(ep, prsByNumber)));
    setQuickSessions((prev) =>
      applyPrsByNumberToList(prev, (qs) => applyPrsByNumberToQuickSession(qs, prsByNumber))
    );
    setCompressedCapsules((prev) =>
      applyPrsByNumberToList(prev, (cap) => applyPrsByNumberToCapsule(cap, prsByNumber))
    );
  };

  const handleSyncGitHubIssuesAndPrs = async (
    silentToast?: boolean,
    snapshotOverride?: {
      epicsSnapshot?: EpicGroup[] | undefined;
      quickSessionsSnapshot?: QuickStandaloneSession[] | undefined;
    },
    watchOnly?: boolean
  ): Promise<{ prCount: number; issueCount: number; ghAvailable: boolean }> => {
    const syncEpoch = repoEpochRef.current;
    try {
      const syncBody = buildGitHubSyncBody(
        { epics, quickSessions, capsules: compressedCapsules },
        snapshotOverride,
        watchOnly
      );
      if (!syncBody) return { prCount: 0, issueCount: 0, ghAvailable: false };
      const issueNumbers = syncBody.issueNumbers;
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/github/sync`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(syncBody),
      });
      if (repoEpochRef.current !== syncEpoch) {
        return { prCount: 0, issueCount: 0, ghAvailable: false };
      }
      const data = await readJsonRecord(res);
      if (!data || data["status"] !== "ok") {
        return { prCount: 0, issueCount: 0, ghAvailable: false };
      }
      const { syncedPrs, syncedIssues, prsByBranch } = applySyncedGitHubData(data, watchOnly);
      if (!silentToast) {
        const modeLabel = data["ghAvailable"] ? "gh CLI Connected" : "Local Git Bridge";
        setToastMessage(
          `✓ 紐づけ済み Issue (${issueNumbers.length}件対象) / PR・Worktree (${Object.keys(prsByBranch).length}件ブランチ一致) を同期しました (${modeLabel})`
        );
      }
      return {
        prCount: syncedPrs.length,
        issueCount: syncedIssues.length,
        ghAvailable: Boolean(data["ghAvailable"]),
      };
    } catch {
      if (!silentToast) setToastMessage("⚠ GitHub同期の呼び出しに失敗しました");
      return { prCount: 0, issueCount: 0, ghAvailable: false };
    }
  };

  const resolveCurrentSessionLinkTarget = (): SessionLinkTarget | null => {
    if (activeQuickSession) return { kind: "quick", quickId: activeQuickSession.id };
    if (activeEpic && focusedSubItem) {
      return { kind: "epic_sub_item", epicId: activeEpic.id, itemId: focusedSubItem.id };
    }
    return null;
  };

  const handleLinkIssueToSession = (
    target: SessionLinkTarget,
    issue: LinkedGitHubIssue
  ) => {
    const res = linkIssueToSession(epics, quickSessions, target, issue);
    setEpics(res.epics);
    setQuickSessions(res.quickSessions);
    setToastMessage(
      res.duplicateWarning
        ? `⚠ ${res.duplicateWarning}`
        : `Issue #${issue.number} をセッションに紐づけました`
    );
  };

  const handleLinkIssueToCurrentSession = (issue: LinkedGitHubIssue) => {
    const target = resolveCurrentSessionLinkTarget();
    if (!target) return;
    handleLinkIssueToSession(target, issue);
  };

  const handleUnlinkIssueFromCurrentSession = (issueNumber?: number) => {
    const target = resolveCurrentSessionLinkTarget();
    if (!target) return;
    const res = unlinkIssueFromSession(epics, quickSessions, target, issueNumber);
    setEpics(res.epics);
    setQuickSessions(res.quickSessions);
    setToastMessage("Issue の紐づけを解除しました");
  };

  const handleLinkPrToSession = (
    target: SessionLinkTarget,
    pr: {
      number: number;
      url: string;
      state: string;
      isDraft: boolean;
      reviewDecision: string;
    }
  ) => {
    const res = linkPrToSession(epics, quickSessions, target, pr);
    setEpics(res.epics);
    setQuickSessions(res.quickSessions);
    setToastMessage(`PR #${pr.number} をセッションに紐づけました`);
  };

  const handleUnlinkIssueFromSession = (target: SessionLinkTarget, issueNumber?: number) => {
    const res = unlinkIssueFromSession(epics, quickSessions, target, issueNumber);
    setEpics(res.epics);
    setQuickSessions(res.quickSessions);
    setToastMessage("Issue の紐づけを解除しました");
  };

  const handleUnlinkPrFromSession = (target: SessionLinkTarget, prNumber?: number) => {
    const res = unlinkPrFromSession(epics, quickSessions, target, prNumber);
    setEpics(res.epics);
    setQuickSessions(res.quickSessions);
    setToastMessage("PR の紐づけを解除しました");
  };

  const handleLinkPrToCurrentSession = (pr: {
    number: number;
    url: string;
    state: string;
    isDraft: boolean;
    reviewDecision: string;
  }) => {
    const target = resolveCurrentSessionLinkTarget();
    if (!target) return;
    handleLinkPrToSession(target, pr);
  };

  const handleUnlinkPrFromCurrentSession = (prNumber?: number) => {
    const target = resolveCurrentSessionLinkTarget();
    if (!target) return;
    handleUnlinkPrFromSession(target, prNumber);
  };

  const handleAssignIssueToEpicLane = (
    epicId: string,
    targetStage: WorkStage,
    issue: LinkedGitHubIssue
  ) => {
    const result = assignIssueToEpic(epics, epicId, issue, {
      targetStage,
      repoName: workspaceInfo.repoName,
      defaultWorkerAgent,
      defaultWorkerModelId,
      defaultWorkerEffort,
    });
    if (result.alreadyExisted) {
      setToastMessage(`Issue #${issue.number} はすでにEpicに割り当て済みです`);
      return;
    }
    setEpics(result.epics);
    setToastMessage(`Issue #${issue.number} をEpicボードに追加しました`);
  };

  const handleStartQuickSessionFromIssue = (issue: LinkedGitHubIssue) => {
    if (!issue.number || issue.number <= 0) return;
    const existing = quickSessions.find((qs) => qs.issueNumber === issue.number);
    if (existing) {
      setSelectedQuickId?.(existing.id);
      setSelectedSubItemId?.(null);
      setCenterMode?.("focus_card");
      return;
    }
    const { session, backendPrompt } = buildQuickSessionRecordFromIssue(issue, {
      repoName: workspaceInfo.repoName,
      repoPath: workspaceInfo.repoPath,
      currentBranch: workspaceInfo.currentBranch,
      agent: defaultWorkerAgent,
      modelId: defaultWorkerModelId,
      effort: defaultWorkerEffort,
    });
    setQuickSessions((prev) => [session, ...prev]);
    setSelectedQuickId?.(session.id);
    setSelectedSubItemId?.(null);
    setCenterMode?.("focus_card");
    if (runAgentSessionOnBackend) {
      void runAgentSessionOnBackend(
        session.id,
        session.title,
        defaultWorkerAgent,
        backendPrompt,
        undefined,
        { modelId: defaultWorkerModelId, effort: defaultWorkerEffort },
        { worktreeMode: "worktree", issueNumber: issue.number }
      );
    }
  };

  const handleStartIssueSubSession = (epicId: string, item: EpicSubItem) => {
    if (!item.issueNumber || item.issueNumber <= 0) return;
    const issueFields = buildIssueStartFields(item, workspaceInfo.currentBranch);
    // A model the item already has is resolved by the backend run from the item's own settings.
    // Without one, the Worker role applies only when it is the item's provider.
    const modelOverride =
      !item.modelId && item.assignedAgent === defaultWorkerAgent
        ? { modelId: defaultWorkerModelId, effort: defaultWorkerEffort }
        : undefined;
    setEpics((prev) =>
      markSubItemIssueStarted(prev, epicId, item.id, issueFields.worktreeBranch)
    );
    setSelectedSubItemId?.(item.id);
    setCenterMode?.("focus_card");
    if (runAgentSessionOnBackend) {
      void runAgentSessionOnBackend(
        item.id,
        item.title,
        item.assignedAgent,
        issueFields.backendPrompt,
        epicId,
        modelOverride,
        { worktreeMode: "worktree", issueNumber: item.issueNumber }
      );
    }
  };

  const applySelfHealOutcome = async (
    opts: {
      targetId: string;
      title: string;
      branch: string;
      originalWorker: AgentKind;
      hasConflict: boolean;
      epicId?: string | undefined;
      changeId?: string | undefined;
    },
    conclusionLines: string[],
    fixedSummary: string
  ) => {
    const complementaryHealer: AgentKind = opts.originalWorker === "claude_code" ? "codex" : "claude_code";
    const healerLabel = AGENT_LABELS[complementaryHealer].name;
    void recordHarnessReflection(
      "guardrails",
      "self_healing_pr",
      `Self-Healing PR (${opts.title}) から再発防止ルールを追加`,
      `ブランチ ${opts.branch} で発生した${opts.hasConflict ? "競合パターン" : "CI失敗パターン"}をHandoff前に自動検証する`
    );
    const targetEpicId = opts.epicId ?? activeEpic?.id;
    if (targetEpicId) {
      setEpics((prev) =>
        applySelfHealToEpics(prev, {
          targetEpicId,
          targetId: opts.targetId,
          changeId: opts.changeId,
          branch: opts.branch,
          autoPushAfterHeal,
          healerShort: AGENT_LABELS[complementaryHealer].short,
          conclusionLines,
          fixedSummary,
        })
      );
    }
    if (autoPushAfterHeal) {
      await createPrFromWorktree({ title: opts.title, branch: opts.branch, sessionId: opts.targetId, epicId: targetEpicId });
    }
    setHealingTargetId(null);
    const pushNote = autoPushAfterHeal ? "（自動Push済）" : "";
    setToastMessage(`✓ Self-Healing完了: ${healerLabel} が「${opts.title}」を修復しテスト通過を確認しました${pushNote}`);
  };

  const handleSelfHealPrOrItem = async (opts: {
    targetId: string;
    title: string;
    branch: string;
    originalWorker: AgentKind;
    hasConflict: boolean;
    ciFailed: boolean;
    epicId?: string | undefined;
    changeId?: string | undefined;
  }) => {
    setHealingTargetId(opts.targetId);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/pr/self-heal`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          target_id: opts.targetId,
          title: opts.title,
          branch: opts.branch,
          original_worker: opts.originalWorker,
          has_conflict: opts.hasConflict,
          ci_failed: opts.ciFailed,
        }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || !data || data["status"] !== "ok") {
        setHealingTargetId(null);
        setToastMessage(`Self-Healingに失敗しました: ${asString(data?.["error"], `HTTP ${res.status}`)}`);
        return;
      }
      const conclusionLines = Array.isArray(data["conclusionLines"])
        ? data["conclusionLines"].filter((l): l is string => typeof l === "string")
        : [];
      const fixedSummary = typeof data["fixedSummary"] === "string" ? data["fixedSummary"] : "";
      await applySelfHealOutcome(opts, conclusionLines, fixedSummary);
    } catch (err) {
      setHealingTargetId(null);
      setToastMessage(`Self-Healingに失敗しました: ${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleSyncAllWorktreesAndPrs = async () => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    const syncEpoch = repoEpochRef.current;
    setSyncingWorktrees(true);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/sync`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({}),
      });
      const data = await readJsonRecord(res);
      if (repoEpochRef.current !== syncEpoch || data?.["status"] !== "ok") return;
      const liveWorktrees = filterArray(data["worktrees"], isLiveWorktreeEntry);
      setWorkspaceInfo((prev) => ({
        ...prev,
        repoName: asString(data["repoName"], prev.repoName),
        currentBranch: asString(data["currentBranch"], prev.currentBranch),
        worktrees: liveWorktrees,
      }));
      const autoHealTargets = collectAutoHealTargets(epics, liveWorktrees, autoSelfHealEnabled);
      const nextQuicks = applyLiveWorktreesToQuickSessions(quickSessions, liveWorktrees);
      const nextEpics = applyLiveWorktreesToEpics(epics, liveWorktrees, {
        updateConflictHealth: true,
      });
      setQuickSessions((prev) => applyLiveWorktreesToQuickSessions(prev, liveWorktrees));
      setEpics((prev) =>
        applyLiveWorktreesToEpics(prev, liveWorktrees, { updateConflictHealth: true })
      );
      await handleSyncGitHubIssuesAndPrs(true, {
        epicsSnapshot: nextEpics,
        quickSessionsSnapshot: nextQuicks,
      });
      if (repoEpochRef.current !== syncEpoch) return;
      for (const t of autoHealTargets) {
        void handleSelfHealPrOrItem({ ...t, hasConflict: true, ciFailed: false });
      }
      setToastMessage(`✓ Git Worktree (${liveWorktrees.length}件) の差分・PR状態を同期しました`);
    } catch {
      // ignore
    } finally {
      setSyncingWorktrees(false);
    }
  };

  const epicsRef = useRef(epics);
  epicsRef.current = epics;
  const quickSessionsRef = useRef(quickSessions);
  quickSessionsRef.current = quickSessions;
  const syncGitHubRef = useRef(handleSyncGitHubIssuesAndPrs);
  syncGitHubRef.current = handleSyncGitHubIssuesAndPrs;

  // 全体同期が一度でも要求されたら、監視用に絞った同期より優先する（全体が監視の対象を含むため）
  const fullSyncRequestedRef = useRef(false);
  const watchSyncRequestedRef = useRef(false);

  const syncSessionPrAndIssueLinksOnce = async () => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    const syncEpoch = repoEpochRef.current;
    const fullRequested = fullSyncRequestedRef.current;
    fullSyncRequestedRef.current = false;
    const watchRequested = watchSyncRequestedRef.current;
    watchSyncRequestedRef.current = false;
    if (!fullRequested && watchRequested) {
      await syncGitHubRef.current(true, undefined, true);
      return;
    }
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/sync`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({}),
      });
      const data = await readJsonRecord(res);
      if (repoEpochRef.current !== syncEpoch || data?.["status"] !== "ok") return;
      const liveWorktrees = filterArray(data["worktrees"], isLiveWorktreeEntry);
      setWorkspaceInfo((prev) => ({
        ...prev,
        repoName: asString(data["repoName"], prev.repoName),
        currentBranch: asString(data["currentBranch"], prev.currentBranch),
        worktrees: liveWorktrees,
      }));
      const nextQuicks = applyLiveWorktreesToQuickSessions(
        quickSessionsRef.current,
        liveWorktrees
      );
      const nextEpics = applyLiveWorktreesToEpics(epicsRef.current, liveWorktrees);
      setQuickSessions((prev) => applyLiveWorktreesToQuickSessions(prev, liveWorktrees));
      setEpics((prev) => applyLiveWorktreesToEpics(prev, liveWorktrees));
      await syncGitHubRef.current(true, {
        epicsSnapshot: nextEpics,
        quickSessionsSnapshot: nextQuicks,
      });
    } catch {
      // ignore background link sync errors
    }
  };

  const syncLinksOnceRef = useRef(syncSessionPrAndIssueLinksOnce);
  syncLinksOnceRef.current = syncSessionPrAndIssueLinksOnce;
  const syncLinksRunnerRef = useRef<ReturnType<typeof createCoalescedAsyncRunner> | null>(null);
  useEffect(() => {
    const runner = createCoalescedAsyncRunner(() => syncLinksOnceRef.current(), 120);
    syncLinksRunnerRef.current = runner;
    return () => {
      runner.dispose();
      if (syncLinksRunnerRef.current === runner) {
        syncLinksRunnerRef.current = null;
      }
    };
  }, []);

  const syncSessionPrAndIssueLinks = (opts?: { watchOnly?: boolean }) => {
    if (!stateLoaded || isSwitchingRepoRef.current) return Promise.resolve();
    if (opts?.watchOnly) watchSyncRequestedRef.current = true;
    else fullSyncRequestedRef.current = true;
    return syncLinksRunnerRef.current ? syncLinksRunnerRef.current.trigger() : Promise.resolve();
  };

  const applyVerifyResultToState = (
    opts: { sessionId?: string | undefined; epicId?: string | undefined; branch: string; silentToast?: boolean | undefined },
    data: Record<string, unknown>
  ): boolean => {
    const shadowLabel = AGENT_LABELS[defaultReviewerAgent].short;
    const { findings, passed, lesson, verifyEntry, shadowFixOption } = buildVerifyArtifacts(data, {
      sessionId: opts.sessionId,
      shadowReviewEnabled,
      shadowLabel,
    });
    if (lesson) {
      setHarnessLessons((prev) => [lesson, ...prev.filter((l) => l.id !== lesson.id)]);
      setHarnessComponents((prev) =>
        prev.map((c) =>
          c.kind === lesson.targetComponent && !c.content.includes(lesson.appliedPatch)
            ? { ...c, content: `${c.content.trimEnd()}\n• ${lesson.appliedPatch}`, version: c.version + 1, updatedBy: `Reflection (${lesson.triggerSource})` }
            : c
        )
      );
    }
    const applyOpts = { findings, passed, shadowLabel, shadowFixOption, verifyEntry };
    if (opts.epicId) {
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id === opts.epicId
            ? { ...ep, items: ep.items.map((it) => (it.id === opts.sessionId ? applyVerifyDataToSubItem(it, data, applyOpts) : it)) }
            : ep
        )
      );
    } else {
      setQuickSessions((prev) =>
        prev.map((qs) => (qs.id === opts.sessionId ? applyVerifyDataToQuickSession(qs, data, applyOpts) : qs))
      );
    }
    if (!opts.silentToast) {
      setToastMessage(
        passed
          ? `✓ Harness² Worktree検証 (${opts.branch}): 全チェックPASS & Skillsへ還流しました`
          : `⚠ Harness² Worktree検証 (${opts.branch}): 要確認項目をGuardrailsへ記録しました`
      );
    }
    return passed;
  };

  const handleVerifyWorktreeWithHarness = async (opts: {
    sessionId?: string | undefined;
    changeId?: string | undefined;
    title: string;
    branch: string;
    worktreePath?: string | undefined;
    epicId?: string | undefined;
    silentToast?: boolean | undefined;
  }): Promise<boolean | undefined> => {
    const verifyEpoch = repoEpochRef.current;
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/harness/verify-worktree`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          session_id: opts.sessionId,
          title: opts.title,
          branch: opts.branch,
          worktree_path: opts.worktreePath || "",
          shadow_review: shadowReviewEnabled,
          reviewer_model_id: defaultReviewerModelId,
          reviewer_effort: defaultReviewerEffort,
        }),
      });
      const data = await readJsonRecord(res);
      if (repoEpochRef.current !== verifyEpoch || data?.["status"] !== "ok") return;
      return applyVerifyResultToState(opts, data);
    } catch {
      if (!opts.silentToast) setToastMessage("⚠ Harness² Worktree検証の実行に失敗しました");
      return undefined;
    }
  };

  const handleSyncHarnessComponentToBackend = async (
    kindSlug: string,
    content: string,
    displayName: string
  ) => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/harness/component`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ component: kindSlug, content, updated_by: "Manual Edit" }),
      });
      const data = await readJsonRecord(res);
      const comp = isJsonRecord(data?.["component"]) ? data["component"] : null;
      if (data?.["status"] === "ok" && comp) {
        setHarnessComponents((prev) =>
          prev.map((item) =>
            item.kind === kindSlug
              ? {
                  ...item,
                  content: asString(comp["content"], content),
                  version: asNumber(comp["version"], item.version),
                  updatedBy: asString(comp["updatedBy"], "Manual Edit"),
                }
              : item
          )
        );
        setToastMessage(`✓ Harness² [${displayName}] を更新し、全Worktreeセッションへ自動注入しました`);
      }
    } catch {
      // Offline state already updated in React state
    }
  };

  const handleUndoDeltaReflection = (e?: MouseEvent) => {
    if (e) e.stopPropagation();
    if (!latestDeltaNotice) return;
    const { lessonId, componentSlug, ruleText } = latestDeltaNotice;
    setHarnessLessons((prev) => prev.filter((l) => l.id !== lessonId));
    const currentComp = harnessComponents.find((c) => c.kind === componentSlug);
    const revertedContent = currentComp ? currentComp.content.replace(`\n• ${ruleText}`, "") : "";
    setHarnessComponents((prev) =>
      prev.map((c) =>
        c.kind === componentSlug
          ? { ...c, content: c.content.replace(`\n• ${ruleText}`, ""), version: Math.max(1, c.version - 1) }
          : c
      )
    );
    if (currentComp) {
      void handleSyncHarnessComponentToBackend(componentSlug, revertedContent, currentComp.displayName);
    }
    setLatestDeltaNotice(null);
    setToastMessage("✓ Harness² への自動記憶を取り消しました");
  };

  const handleRunProposeProbeCompose = async () => {
    const { taskId, taskTitle } = resolvePpcTargetTask({
      centerMode,
      focusedSubItem,
      activeEpic,
      activeQuickSession,
    });
    setRunningPpc(true);
    try {
      const outcome = await runTwoPhasePpc({
        taskId,
        taskTitle,
        baseBranch: workspaceInfo.currentBranch || "main",
      });
      if (!outcome.ok) {
        setToastMessage(`Propose–Probe–Composeに失敗しました: ${outcome.error}`);
        return;
      }
      setLatestPpcResult(outcome.result);
      setHarnessLessons((prev) => [outcome.result.lesson, ...prev]);
      const patchText =
        outcome.result.lesson.appliedPatch || `「${taskTitle}」ではProbe A最小差分＋Probe B境界値検証を合成適用`;
      setHarnessComponents((prev) => appendPpcLessonToHarness(prev, patchText));
      setToastMessage(`✓ Harness² Propose–Probe–Compose 完了: 「${taskTitle}」の最良ハーネスを合成しました`);
    } catch (err) {
      setToastMessage(`Propose–Probe–Composeに失敗しました: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setRunningPpc(false);
    }
  };

  return {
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
  };
}
