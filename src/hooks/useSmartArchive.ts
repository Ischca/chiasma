import { useEffect, useRef, type Dispatch, type MouseEvent, type MutableRefObject, type SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  buildEpicFinalStatus,
  buildQuickFinalStatus,
  buildSubItemFinalStatus,
} from "../lib/archiveCapsuleStatus";
import { asString, readJsonRecord } from "../lib/workspaceGuards";
import type { ConfirmDialogOptions } from "./useProjectsAndSpaces";
import type {
  AgentKind,
  AutoArchiveIdleHours,
  CenterMode,
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  ProjectsPayload,
  QuickStandaloneSession,
  WorkspaceInfo,
} from "../types/kanban";

export interface UseSmartArchiveParams {
  stateLoaded: boolean;
  autoArchiveIdleHours: AutoArchiveIdleHours;
  epics: EpicGroup[];
  setEpics: Dispatch<SetStateAction<EpicGroup[]>>;
  quickSessions: QuickStandaloneSession[];
  setQuickSessions: Dispatch<SetStateAction<QuickStandaloneSession[]>>;
  compressedCapsules: CompressedSessionCapsuleItem[];
  setCompressedCapsules: Dispatch<SetStateAction<CompressedSessionCapsuleItem[]>>;
  setArchiveTargetCapsules: Dispatch<SetStateAction<CompressedSessionCapsuleItem[]>>;
  activeEpicId: string;
  setActiveEpicId: (id: string) => void;
  selectedQuickId: string | null;
  setSelectedQuickId: (id: string | null) => void;
  selectedSubItemId: string | null;
  setSelectedSubItemId: (id: string | null) => void;
  centerMode: CenterMode;
  setCenterMode: Dispatch<SetStateAction<CenterMode>>;
  selectedAgent: AgentKind;
  projectsPayload: ProjectsPayload;
  workspaceInfo: WorkspaceInfo;
  setArchiveDrawerOpen: (open: boolean) => void;
  setToastMessage: (msg: string | null) => void;
  showToastWithAction: (msg: string, action: { label: string; onClick: () => void }) => void;
  setConfirmDialogState: (state: ConfirmDialogOptions | null) => void;
  activePollingSessionsRef: MutableRefObject<Set<string>>;
  streamGenerationsRef: MutableRefObject<Map<string, symbol>>;
  fetchProjectsPayload: () => Promise<void>;
  stopAndCleanupSessionOnBackend: (
    sessionId: string,
    opts?: { worktreePath?: string | undefined; branch?: string | undefined }
  ) => void;
  summarizeSessionWithLightweightModel: (payload: {
    sessionId: string;
    epicId?: string | undefined;
    mode: "compress" | "turn_complete" | "init";
    prompt: string;
    recentLogs?: string | undefined;
    branch?: string | undefined;
    additions?: number | undefined;
    deletions?: number | undefined;
    updateEpicTitle?: boolean | undefined;
  }) => Promise<{ conclusionLines: string[] } | null>;
}

function stopEvent(e?: MouseEvent): void {
  if (!e) return;
  e.stopPropagation();
  e.preventDefault();
}

function stopRunningSession(sessionId: string): void {
  apiFetch(`${BRIDGE_BASE_URL}/api/session/stop`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ session_id: sessionId }),
  }).catch(() => {});
}

function postCompressSession(payload: Record<string, unknown>): void {
  apiFetch(`${BRIDGE_BASE_URL}/api/session/compress`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  }).catch(() => {});
}

function buildQuickCapsule(
  qs: QuickStandaloneSession,
  reason: string
): CompressedSessionCapsuleItem {
  return {
    sessionId: qs.id,
    kind: "session",
    title: qs.title,
    epicId: null,
    epicName: null,
    agent: qs.agent,
    worktreeBranch: qs.worktreeBranch,
    worktreePath: qs.worktreePath || "",
    additions: qs.additions ?? 0,
    deletions: qs.deletions ?? 0,
    compressionReason: reason,
    conclusionLines:
      qs.pulseDigest.conclusionLines.length > 0
        ? qs.pulseDigest.conclusionLines
        : [qs.summary || qs.title],
    compressedAt: "たった今",
    archivedAtEpoch: Date.now(),
    originalQuickSession: qs,
    finalStatus: buildQuickFinalStatus(qs),
  };
}

function buildSubCapsule(
  epicId: string,
  epicName: string,
  sub: EpicSubItem,
  reason: string
): CompressedSessionCapsuleItem {
  return {
    sessionId: sub.id,
    kind: "session",
    title: sub.title,
    epicId,
    epicName,
    agent: sub.assignedAgent,
    worktreeBranch: sub.worktreeBranch,
    worktreePath: sub.worktreePath || "",
    additions: sub.additions,
    deletions: sub.deletions,
    compressionReason: reason,
    conclusionLines:
      sub.pulseDigest.conclusionLines.length > 0
        ? sub.pulseDigest.conclusionLines
        : [sub.stateSummary],
    compressedAt: "たった今",
    archivedAtEpoch: Date.now(),
    originalSubItem: sub,
    finalStatus: buildSubItemFinalStatus(sub),
  };
}

export function checkSubItemArchiveEligibility(sub: EpicSubItem): {
  ok: boolean;
  protectedItem: boolean;
  reason: string;
} {
  if (
    sub.health === "needs_decision" ||
    sub.health === "draft_conflict" ||
    sub.health === "draft_ci_failed"
  ) {
    return {
      ok: false,
      protectedItem: true,
      reason: "人間の意思決定・修復待ちのためピン留め保護",
    };
  }
  if (sub.stage === "done" || sub.health === "merged_unreleased") {
    return {
      ok: true,
      protectedItem: false,
      reason: "親Epicブランチへ統合・完了済みのためAIスマート圧縮",
    };
  }
  const lower = sub.title.toLowerCase();
  const isHelper =
    lower.includes("コンフリクト") ||
    lower.includes("conflict") ||
    lower.includes("調査") ||
    lower.includes("spike");
  if (isHelper && sub.health === "ready_for_review") {
    return {
      ok: true,
      protectedItem: false,
      reason: "派生タスク（競合解消・調査）の結論が親へ還流済みのためAI圧縮",
    };
  }
  return { ok: false, protectedItem: false, reason: "進行中" };
}

function buildEpicCapsule(
  ep: EpicGroup,
  fallbackAgent: AgentKind,
  reason: string
): CompressedSessionCapsuleItem {
  const firstSub = ep.items[0];
  return {
    sessionId: ep.id,
    kind: "epic",
    title: ep.name,
    epicId: ep.id,
    epicName: ep.name,
    subItemCount: ep.items.length,
    agent: firstSub?.assignedAgent ?? fallbackAgent,
    worktreeBranch: ep.epicBranch,
    worktreePath: firstSub?.worktreePath || "",
    additions: ep.items.reduce((acc, i) => acc + (i.additions || 0), 0),
    deletions: ep.items.reduce((acc, i) => acc + (i.deletions || 0), 0),
    compressionReason: reason,
    conclusionLines: [ep.sharedBoard?.intent || ep.mentalContextSnapshot.headline || ep.name],
    compressedAt: "たった今",
    archivedAtEpoch: Date.now(),
    originalEpic: ep,
    finalStatus: buildEpicFinalStatus(ep),
  };
}

function collectSmartArchiveTargets(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[]
): {
  newCapsules: CompressedSessionCapsuleItem[];
  archivedSubIds: Set<string>;
  archivedQuickIds: Set<string>;
  protectedCount: number;
} {
  const newCapsules: CompressedSessionCapsuleItem[] = [];
  const archivedSubIds = new Set<string>();
  const archivedQuickIds = new Set<string>();
  let protectedCount = 0;
  for (const ep of epics) {
    for (const sub of ep.items) {
      const check = checkSubItemArchiveEligibility(sub);
      if (check.protectedItem) protectedCount += 1;
      if (!check.ok) continue;
      archivedSubIds.add(sub.id);
      newCapsules.push(buildSubCapsule(ep.id, ep.name, sub, check.reason));
    }
  }
  for (const qs of quickSessions) {
    if (qs.pinned || qs.status === "needs_decision") {
      protectedCount += 1;
      continue;
    }
    if (qs.status !== "done" && qs.stage !== "done") continue;
    archivedQuickIds.add(qs.id);
    newCapsules.push(buildQuickCapsule(qs, "単発タスク完了のためAIスマート圧縮"));
  }
  return { newCapsules, archivedSubIds, archivedQuickIds, protectedCount };
}

export function useSmartArchive(params: UseSmartArchiveParams) {
  const {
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
    stopAndCleanupSessionOnBackend,
    summarizeSessionWithLightweightModel,
  } = params;

  const hydrateRemoteCapsule = async (
    capsule: CompressedSessionCapsuleItem,
    targetProjectId: string
  ) => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/projects/archives/restore`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ projectId: targetProjectId, sessionId: capsule.sessionId }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || data?.["status"] === "error") {
        setToastMessage(asString(data?.["error"], "アーカイブの復元に失敗しました"));
        return;
      }
      setArchiveTargetCapsules((prev) => prev.filter((c) => c.sessionId !== capsule.sessionId));
      void fetchProjectsPayload();
      setToastMessage(`✓ 「${capsule.title}」をプロジェクトに復元しました`);
    } catch {
      setToastMessage("アーカイブの復元に失敗しました");
    }
  };

  const restoreSubOrQuickFromCapsule = (capsule: CompressedSessionCapsuleItem) => {
    if (capsule.epicId && epics.some((e) => e.id === capsule.epicId)) {
      const restoredSub: EpicSubItem = capsule.originalSubItem ?? {
        id: capsule.sessionId,
        prOrIssueCode: "#restored",
        title: capsule.title,
        repo: workspaceInfo.repoName || "workspace",
        stage: "in_review",
        stateSummary: "スマート圧縮カプセルから復元済み",
        nextActionText: "Worktree再接続完了",
        health: "ready_for_review",
        worktreeBranch: capsule.worktreeBranch,
        worktreePath: capsule.worktreePath,
        additions: capsule.additions ?? 0,
        deletions: capsule.deletions ?? 0,
        assignedAgent: capsule.agent,
        updatedAtRank: Date.now(),
        createdAtRank: Date.now(),
        dateGroup: "今日",
        pulseDigest: {
          conclusionLines: capsule.conclusionLines,
          blockerReason: "圧縮カプセルからWorktreeを復元しました",
          options: [],
        },
      };
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id === capsule.epicId ? { ...ep, items: [restoredSub, ...ep.items] } : ep
        )
      );
      setActiveEpicId(capsule.epicId);
      setSelectedQuickId(null);
      setSelectedSubItemId(restoredSub.id);
      setCenterMode("focus_card");
      return;
    }
    const restoredQuick: QuickStandaloneSession = capsule.originalQuickSession ?? {
      id: capsule.sessionId,
      title: capsule.title,
      agent: capsule.agent,
      stage: "in_progress",
      status: "idle",
      worktreeBranch: capsule.worktreeBranch,
      worktreePath: capsule.worktreePath,
      additions: capsule.additions ?? 0,
      deletions: capsule.deletions ?? 0,
      summary: capsule.conclusionLines[0] || capsule.title,
      updatedAtRank: Date.now(),
      createdAtRank: Date.now(),
      dateGroup: "今日",
      pulseDigest: {
        conclusionLines: capsule.conclusionLines,
        blockerReason: "圧縮カプセルからWorktreeを復元しました",
        options: [],
      },
    };
    setQuickSessions((prev) => [restoredQuick, ...prev]);
    setSelectedQuickId(restoredQuick.id);
    setSelectedSubItemId(null);
    setCenterMode("focus_card");
  };

  const handleHydrateCapsule = async (
    capsule: CompressedSessionCapsuleItem,
    targetProjectId?: string
  ) => {
    const activePid = projectsPayload.activeProjectId;
    if (targetProjectId && activePid && targetProjectId !== activePid) {
      await hydrateRemoteCapsule(capsule, targetProjectId);
      return;
    }
    if (capsule.kind === "epic" && capsule.originalEpic) {
      const ep = capsule.originalEpic;
      setEpics((prev) => [ep, ...prev.filter((item) => item.id !== ep.id)]);
      setCompressedCapsules((prev) => prev.filter((c) => c.sessionId !== capsule.sessionId));
      setActiveEpicId(ep.id);
      setSelectedQuickId(null);
      setSelectedSubItemId(null);
      setCenterMode("table");
      setArchiveDrawerOpen(false);
      setToastMessage(`✓ Epic「${ep.name}」を復元しました`);
      return;
    }
    try {
      await apiFetch(`${BRIDGE_BASE_URL}/api/session/hydrate`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          session_id: capsule.sessionId,
          base_branch: workspaceInfo.currentBranch || "main",
        }),
      });
    } catch {
      // ignore offline
    }
    restoreSubOrQuickFromCapsule(capsule);
    setCompressedCapsules((prev) => prev.filter((c) => c.sessionId !== capsule.sessionId));
    setArchiveDrawerOpen(false);
    const branchLabel = capsule.worktreeBranch.trim() || workspaceInfo.currentBranch.trim() || "main";
    setToastMessage(`✓ 「${capsule.title}」のWorktree (${branchLabel}) と文脈を復元しました`);
  };

  const handleArchiveEpic = (
    ep: EpicGroup,
    reason = "手動アーカイブ（いつでも復元可）",
    e?: MouseEvent
  ) => {
    stopEvent(e);
    for (const item of ep.items) {
      activePollingSessionsRef.current.delete(item.id);
      streamGenerationsRef.current.delete(item.id);
      if (item.health === "running_in_worktree") stopRunningSession(item.id);
    }
    const capsule = buildEpicCapsule(ep, selectedAgent, reason);
    setCompressedCapsules((prev) => [capsule, ...prev.filter((c) => c.sessionId !== ep.id)]);
    const remainingEpics = epics.filter((item) => item.id !== ep.id);
    setEpics(remainingEpics);
    if (activeEpicId === ep.id) {
      setActiveEpicId(remainingEpics[0]?.id ?? "");
      if (!selectedQuickId) {
        setSelectedSubItemId(null);
        setCenterMode(remainingEpics.length > 0 ? "all_epics" : "new_session");
      }
    }
    showToastWithAction(`✓ 「${ep.name}」をアーカイブしました`, {
      label: "元に戻す",
      onClick: () => void handleHydrateCapsule(capsule),
    });
  };

  const applyCompressedDigest = (
    sessionId: string,
    res: { conclusionLines: string[] } | null
  ) => {
    if (!res || res.conclusionLines.length === 0) return;
    setCompressedCapsules((prev) =>
      prev.map((c) => (c.sessionId === sessionId ? { ...c, conclusionLines: res.conclusionLines } : c))
    );
  };

  const handleCompressQuickSession = (
    qs: QuickStandaloneSession,
    reason = "完了・統合済みのためスマート圧縮",
    e?: MouseEvent
  ) => {
    stopEvent(e);
    activePollingSessionsRef.current.delete(qs.id);
    streamGenerationsRef.current.delete(qs.id);
    if (qs.status === "running") stopRunningSession(qs.id);
    const capsule = buildQuickCapsule(qs, reason);
    setCompressedCapsules((prev) => [capsule, ...prev.filter((c) => c.sessionId !== qs.id)]);
    setQuickSessions((prev) => prev.filter((item) => item.id !== qs.id));
    if (selectedQuickId === qs.id) {
      setSelectedQuickId(null);
      if (centerMode === "focus_card") setCenterMode(epics.length > 0 ? "all_epics" : "new_session");
    }
    void summarizeSessionWithLightweightModel({
      sessionId: qs.id,
      mode: "compress",
      prompt: qs.title,
      recentLogs: (qs.sessionLogs ?? []).map((l) => l.content).join("\n"),
      branch: qs.worktreeBranch,
      additions: qs.additions ?? 0,
      deletions: qs.deletions ?? 0,
    }).then((res) => applyCompressedDigest(qs.id, res));
    postCompressSession({
      session_id: qs.id,
      title: qs.title,
      agent: qs.agent,
      worktree_branch: qs.worktreeBranch,
      worktree_path: qs.worktreePath || "",
      reason,
      summary_line: qs.pulseDigest.conclusionLines[0] || qs.title,
      remove_worktree: qs.status === "done" || qs.stage === "done",
    });
    showToastWithAction(`✓ 「${qs.title}」をアーカイブしました`, {
      label: "元に戻す",
      onClick: () => void handleHydrateCapsule(capsule),
    });
  };

  const handleCompressSubItem = (
    epicId: string,
    sub: EpicSubItem,
    reason = "親ブランチ統合・完了のためスマート圧縮",
    e?: MouseEvent
  ) => {
    stopEvent(e);
    activePollingSessionsRef.current.delete(sub.id);
    streamGenerationsRef.current.delete(sub.id);
    if (sub.health === "running_in_worktree") stopRunningSession(sub.id);
    const parentEpic = epics.find((ep) => ep.id === epicId);
    const capsule = buildSubCapsule(epicId, parentEpic?.name ?? "Epic", sub, reason);
    setCompressedCapsules((prev) => [capsule, ...prev.filter((c) => c.sessionId !== sub.id)]);
    setEpics((prev) =>
      prev.map((ep) => (ep.id === epicId ? { ...ep, items: ep.items.filter((i) => i.id !== sub.id) } : ep))
    );
    if (selectedSubItemId === sub.id) {
      setSelectedSubItemId(null);
      setCenterMode("table");
    }
    void summarizeSessionWithLightweightModel({
      sessionId: sub.id,
      epicId,
      mode: "compress",
      prompt: sub.title,
      recentLogs: (sub.sessionLogs ?? []).map((l) => l.content).join("\n"),
      branch: sub.worktreeBranch,
      additions: sub.additions,
      deletions: sub.deletions,
    }).then((res) => applyCompressedDigest(sub.id, res));
    postCompressSession({
      session_id: sub.id,
      title: sub.title,
      epic_id: epicId,
      epic_name: parentEpic?.name,
      agent: sub.assignedAgent,
      worktree_branch: sub.worktreeBranch,
      worktree_path: sub.worktreePath || "",
      reason,
      summary_line: sub.pulseDigest.conclusionLines[0] || sub.stateSummary,
      remove_worktree: sub.stage === "done" || sub.health === "merged_unreleased",
    });
    showToastWithAction(`✓ 「${sub.title}」をアーカイブしました`, {
      label: "元に戻す",
      onClick: () => void handleHydrateCapsule(capsule),
    });
  };

  const handleRunSmartArchiveSweep = () => {
    const { newCapsules, archivedSubIds, archivedQuickIds, protectedCount } =
      collectSmartArchiveTargets(epics, quickSessions);
    if (archivedSubIds.size > 0) {
      setEpics((prev) =>
        prev.map((ep) => ({ ...ep, items: ep.items.filter((sub) => !archivedSubIds.has(sub.id)) }))
      );
    }
    if (archivedQuickIds.size > 0) {
      setQuickSessions((prev) => prev.filter((qs) => !archivedQuickIds.has(qs.id)));
    }
    if (newCapsules.length === 0) {
      setToastMessage("✓ AI判定: 現在圧縮すべき完了セッションはありません（要判断・進行中セッションは保護されています）");
      return;
    }
    setCompressedCapsules((prev) => [...newCapsules, ...prev]);
    for (const cap of newCapsules) {
      postCompressSession({
        session_id: cap.sessionId,
        title: cap.title,
        epic_id: cap.epicId || undefined,
        epic_name: cap.epicName || undefined,
        agent: cap.agent,
        worktree_branch: cap.worktreeBranch,
        worktree_path: cap.worktreePath || "",
        reason: cap.compressionReason,
        summary_line: cap.conclusionLines[0] || cap.title,
        remove_worktree: false,
      });
    }
    setArchiveDrawerOpen(true);
    setToastMessage(`✓ AIスマート圧縮: 完了・統合済み ${newCapsules.length}件を圧縮しました（要判断 ${protectedCount}件は自動保護）`);
  };

  const cleanupCapsuleWorktrees = (cap: CompressedSessionCapsuleItem) => {
    if (cap.kind === "epic" && cap.originalEpic) {
      for (const item of cap.originalEpic.items) {
        stopAndCleanupSessionOnBackend(item.id, { worktreePath: item.worktreePath, branch: item.worktreeBranch });
      }
      return;
    }
    stopAndCleanupSessionOnBackend(cap.sessionId, { worktreePath: cap.worktreePath, branch: cap.worktreeBranch });
  };

  const handlePermanentDeleteCapsule = async (
    capsule: CompressedSessionCapsuleItem,
    targetProjectId?: string
  ) => {
    const activePid = projectsPayload.activeProjectId;
    if (targetProjectId && activePid && targetProjectId !== activePid) {
      try {
        await apiFetch(`${BRIDGE_BASE_URL}/api/projects/archives/delete`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ projectId: targetProjectId, sessionId: capsule.sessionId }),
        });
        setArchiveTargetCapsules((prev) => prev.filter((c) => c.sessionId !== capsule.sessionId));
        void fetchProjectsPayload();
        setToastMessage(`✓ 「${capsule.title}」を完全に削除しました`);
      } catch {
        setToastMessage("アーカイブの削除に失敗しました");
      }
      return;
    }
    setCompressedCapsules((prev) => prev.filter((c) => c.sessionId !== capsule.sessionId));
    cleanupCapsuleWorktrees(capsule);
    setToastMessage(`✓ 「${capsule.title}」を完全に削除しました`);
  };

  const handleClearAllArchives = () => {
    if (compressedCapsules.length === 0) return;
    setConfirmDialogState({
      open: true,
      title: "アーカイブをすべて空にする",
      message: `アーカイブ内の ${compressedCapsules.length} 件の項目と関連 Worktree を完全に削除します。この操作は元に戻せません。`,
      confirmLabel: "すべて削除",
      destructive: true,
      onConfirm: () => {
        setConfirmDialogState(null);
        for (const cap of compressedCapsules) cleanupCapsuleWorktrees(cap);
        setCompressedCapsules([]);
        setArchiveDrawerOpen(false);
        setToastMessage("✓ アーカイブを空にしました");
      },
    });
  };

  const handleTogglePinQuickSession = (quickId: string, e?: MouseEvent) => {
    stopEvent(e);
    setQuickSessions((prev) => prev.map((q) => (q.id === quickId ? { ...q, pinned: !q.pinned } : q)));
  };

  const idleAutoArchiveRef = useRef<() => void>(() => {});
  idleAutoArchiveRef.current = () => {
    if (!stateLoaded || autoArchiveIdleHours <= 0) return;
    const cutoffMs = Date.now() - autoArchiveIdleHours * 3600 * 1000;
    const expired = quickSessions.filter((qs) => {
      if (qs.pinned || (qs.status !== "idle" && qs.status !== "done") || qs.id === selectedQuickId) return false;
      const lastActiveMs = qs.updatedAtRank || qs.createdAtRank || 0;
      return lastActiveMs > 0 && lastActiveMs < cutoffMs;
    });
    if (expired.length === 0) return;
    const expiredIds = new Set(expired.map((q) => q.id));
    const reason = `${autoArchiveIdleHours}時間以上非アクティブのため自動アーカイブ`;
    const newCapsules = expired.map((qs) => buildQuickCapsule(qs, reason));
    setCompressedCapsules((prev) => [...newCapsules, ...prev.filter((c) => !expiredIds.has(c.sessionId))]);
    setQuickSessions((prev) => prev.filter((q) => !expiredIds.has(q.id)));
    for (const qs of expired) {
      postCompressSession({
        session_id: qs.id,
        title: qs.title,
        agent: qs.agent,
        worktree_branch: qs.worktreeBranch,
        worktree_path: qs.worktreePath || "",
        reason,
        summary_line: qs.pulseDigest.conclusionLines[0] || qs.title,
        remove_worktree: qs.status === "done" || qs.stage === "done",
      });
    }
  };

  useEffect(() => {
    if (!stateLoaded || autoArchiveIdleHours <= 0) return;
    idleAutoArchiveRef.current();
    const timer = window.setInterval(() => idleAutoArchiveRef.current(), 15 * 60 * 1000);
    return () => window.clearInterval(timer);
  }, [stateLoaded, autoArchiveIdleHours]);

  return {
    handleArchiveEpic,
    handleCompressQuickSession,
    handleCompressSubItem,
    handleRunSmartArchiveSweep,
    handleHydrateCapsule,
    handlePermanentDeleteCapsule,
    handleClearAllArchives,
    handleTogglePinQuickSession,
  };
}
