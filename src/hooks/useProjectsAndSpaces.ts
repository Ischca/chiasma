import { useEffect, useMemo, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  applyProjectOrSpaceSwitchResponse,
  isProjectActivityEntry,
  mergeActivityIntoProjectsPayload,
  postProjectMutation,
  type WorkspaceSwitchContext,
} from "../lib/projectSwitchHelpers";
import {
  asString,
  filterArray,
  isJsonRecord,
  isProjectsPayload,
  readJsonRecord,
} from "../lib/workspaceGuards";
import type { ProjectCreateSubmitPayload } from "../components/ProjectCreateModal";
import type {
  CenterMode,
  CompressedSessionCapsuleItem,
  EpicBoardEntry,
  ProjectKnowledgeKind,
  ProjectRecord,
  ProjectsPayload,
  WorkspaceInfo,
} from "../types/kanban";

export interface ConfirmDialogOptions {
  open: boolean;
  title: string;
  message: string;
  confirmLabel: string;
  destructive?: boolean | undefined;
  onConfirm: () => void;
}

export interface UseProjectsAndSpacesParams {
  stateLoaded: boolean;
  workspaceRestoreStatus: "loading" | "ready" | "error" | "legacy_error";
  setWorkspaceRestoreStatus: Dispatch<SetStateAction<"loading" | "ready" | "error" | "legacy_error">>;
  projectsPayload: ProjectsPayload;
  setProjectsPayload: Dispatch<SetStateAction<ProjectsPayload>>;
  isSwitchingRepoRef: MutableRefObject<boolean>;
  expectedRestoreRepoRef: MutableRefObject<string | undefined>;
  pendingPostSwitchModeRef: MutableRefObject<"new_session" | "project_hub" | null>;
  suppressNextDirtyMarkRef: MutableRefObject<boolean>;
  restoredHarnessLessonsRef: MutableRefObject<boolean>;
  enqueueWorkspaceSaveNowRef: MutableRefObject<() => void>;
  flushWorkspaceSaveNow: () => Promise<boolean>;
  flushGlobalSettingsNow: () => Promise<boolean>;
  setToastMessage: (msg: string | null) => void;
  setToastAction: (action: { label: string; onClick: () => void } | null) => void;
  setConfirmDialogState: (state: ConfirmDialogOptions | null) => void;
  setCustomRepoPathInput: (val: string) => void;
  setExpandedProjectIds: Dispatch<SetStateAction<Record<string, boolean>>>;
  setSelectedSessionRepoPath: (val: string) => void;
  setWorkspaceInfo: Dispatch<SetStateAction<WorkspaceInfo>>;
  setSelectedQuickId: (id: string | null) => void;
  setSelectedSubItemId: (id: string | null) => void;
  setCenterMode: Dispatch<SetStateAction<CenterMode>>;
  setSpaceAddOpen: Dispatch<SetStateAction<boolean>>;
  setSpaceAddName: (val: string) => void;
  setProjectCreateBusy: (busy: boolean) => void;
  setProjectCreateOpen: (open: boolean) => void;
  setArchiveTargetProjectId: (id: string | null) => void;
  setArchiveDrawerOpen: (open: boolean) => void;
  setArchiveTargetCapsules: Dispatch<SetStateAction<CompressedSessionCapsuleItem[]>>;
  setArchiveTargetLoading: (loading: boolean) => void;
  resetRepoScopedState: () => void;
  retryWorkspaceRestore: () => void;
  resolvePendingLocalWorkspaceState: (
    repoPath: string,
    diskState: Record<string, unknown>,
    hasSavedState: boolean
  ) => Record<string, unknown> | null;
  applyWorkspaceStatePayload: (raw: Record<string, unknown>) => void;
  handleCreateNewQuickSession: () => void;
}

export function useProjectsAndSpaces(params: UseProjectsAndSpacesParams) {
  const {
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
    flushWorkspaceSaveNow,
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
    handleCreateNewQuickSession,
  } = params;

  const switchCtx: WorkspaceSwitchContext = {
    setProjectsPayload,
    setExpandedProjectIds,
    setWorkspaceInfo,
    setSelectedQuickId,
    setSelectedSubItemId,
    setCenterMode,
    setWorkspaceRestoreStatus,
    suppressNextDirtyMarkRef,
    restoredHarnessLessonsRef,
    expectedRestoreRepoRef,
    pendingPostSwitchModeRef,
    resetRepoScopedState,
    retryWorkspaceRestore,
    resolvePendingLocalWorkspaceState,
    applyWorkspaceStatePayload,
  };

  const activeProject = useMemo(
    () => projectsPayload.projects.find((p) => p.id === projectsPayload.activeProjectId) ?? null,
    [projectsPayload]
  );

  const activeSpace = useMemo(
    () =>
      projectsPayload.spaces.find((s) => s.id === projectsPayload.activeSpaceId) ??
      projectsPayload.spaces[0] ??
      null,
    [projectsPayload]
  );

  const spaceProjects = useMemo(
    () =>
      projectsPayload.projects
        .filter(
          (p) =>
            !p.archived &&
            p.repoExists !== false &&
            p.spaceId === projectsPayload.activeSpaceId
        )
        .sort((a, b) => (a.pinned !== b.pinned ? (a.pinned ? -1 : 1) : 0)),
    [projectsPayload]
  );

  const archivedProjects = useMemo(
    () => projectsPayload.projects.filter((p) => p.archived),
    [projectsPayload.projects]
  );

  const otherRunningProjects = useMemo(
    () =>
      projectsPayload.projects.filter(
        (p) =>
          !p.archived &&
          p.id !== projectsPayload.activeProjectId &&
          (p.runningCount ?? 0) + (p.awaitingApprovalCount ?? 0) > 0
      ),
    [projectsPayload]
  );

  const fetchProjectsPayload = async () => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/projects`);
      if (!res.ok) return;
      const data = await readJsonRecord(res);
      if (!isProjectsPayload(data) || !data.activeProjectId) return;
      setProjectsPayload(data);
      setExpandedProjectIds({ [data.activeProjectId]: true });
      const active = data.projects.find((p) => p.id === data.activeProjectId);
      if (active) setSelectedSessionRepoPath(active.primaryRepoPath || "");
    } catch {
      // Ignore transient bridge errors while restoring
    }
  };

  useEffect(() => {
    if (!stateLoaded) return;
    const poll = async () => {
      if (document.visibilityState !== "visible") return;
      try {
        const res = await apiFetch(`${BRIDGE_BASE_URL}/api/projects/activity`);
        if (!res.ok) return;
        const data = await readJsonRecord(res);
        const entries = filterArray(data?.["activity"], isProjectActivityEntry);
        setProjectsPayload((prev) => mergeActivityIntoProjectsPayload(prev, entries));
      } catch {
        // Ignore transient polling failures
      }
    };
    const timer = window.setInterval(() => void poll(), 4000);
    return () => window.clearInterval(timer);
  }, [stateLoaded, setProjectsPayload]);

  const flushBeforeSwitch = async (): Promise<boolean> => {
    const active = projectsPayload.projects.find((p) => p.id === projectsPayload.activeProjectId);
    const savedOk = (await flushWorkspaceSaveNow()) && (await flushGlobalSettingsNow());
    if (!savedOk && active?.repoExists !== false) {
      setToastMessage("ワークスペースを保存できなかったため、切り替えを中止しました");
      return false;
    }
    return true;
  };

  const parseSwitchRepoResponse = (
    res: Response,
    info: Record<string, unknown> | null
  ): { ok: true; repoPath: string } | { ok: false; uncertain: boolean } => {
    if (info?.["status"] === "cancelled" || info?.["status"] === "error") {
      if (info["status"] === "error") {
        setToastMessage(asString(info["error"], "リポジトリの切り替えに失敗しました"));
      }
      return { ok: false, uncertain: false };
    }
    if (!res.ok || typeof info?.["repoPath"] !== "string" || !info["repoPath"]) {
      throw new Error("リポジトリの切り替え結果を確認できませんでした");
    }
    return { ok: true, repoPath: info["repoPath"] };
  };

  const handleSwitchRepository = async (repoPath?: string, pickNativeDialog?: boolean) => {
    if (isSwitchingRepoRef.current || workspaceRestoreStatus === "loading") return;
    const prevStatus = workspaceRestoreStatus;
    enqueueWorkspaceSaveNowRef.current();
    isSwitchingRepoRef.current = true;
    setWorkspaceRestoreStatus("loading");
    let uncertain = false;
    let switched = false;
    try {
      if (!(await flushBeforeSwitch())) return;
      uncertain = true;
      const body = pickNativeDialog ? { pick_native_dialog: true } : { repo_path: repoPath };
      const res = await apiFetch("/api/workspace/switch-repo", { method: "POST", body: JSON.stringify(body) });
      const parsed = parseSwitchRepoResponse(res, await readJsonRecord(res));
      if (!parsed.ok) {
        uncertain = parsed.uncertain;
        return;
      }
      expectedRestoreRepoRef.current = parsed.repoPath;
      setCustomRepoPathInput("");
      switched = true;
    } catch (error) {
      setToastMessage(error instanceof Error ? error.message : "リポジトリの切り替えに失敗しました");
    } finally {
      isSwitchingRepoRef.current = false;
      if (switched) {
        resetRepoScopedState();
        retryWorkspaceRestore();
      } else {
        if (uncertain) expectedRestoreRepoRef.current = undefined;
        setWorkspaceRestoreStatus(uncertain ? "error" : prevStatus);
      }
    }
  };

  const handleSameProjectSwitch = (nextMode?: "new_session" | "project_hub") => {
    if (nextMode === "new_session") handleCreateNewQuickSession();
    if (nextMode !== "project_hub") return;
    setSelectedQuickId(null);
    setSelectedSubItemId(null);
    setCenterMode("project_hub");
  };

  const handleSwitchProject = async (projectId: string, nextMode?: "new_session" | "project_hub") => {
    if (isSwitchingRepoRef.current || workspaceRestoreStatus === "loading") return;
    if (projectId === projectsPayload.activeProjectId) {
      handleSameProjectSwitch(nextMode);
      return;
    }
    enqueueWorkspaceSaveNowRef.current();
    isSwitchingRepoRef.current = true;
    try {
      if (!(await flushBeforeSwitch())) return;
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/projects/switch`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ projectId }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || !data || data["status"] === "error") {
        setToastMessage(asString(data?.["error"], "プロジェクトの切り替えに失敗しました"));
        return;
      }
      applyProjectOrSpaceSwitchResponse(switchCtx, data, { expandProjectId: projectId, nextMode });
    } catch (error) {
      setToastMessage(error instanceof Error ? error.message : "プロジェクトの切り替えに失敗しました");
    } finally {
      isSwitchingRepoRef.current = false;
    }
  };

  const handleSwitchSpace = async (spaceId: string) => {
    if (spaceId === projectsPayload.activeSpaceId) return;
    try {
      enqueueWorkspaceSaveNowRef.current();
      await flushWorkspaceSaveNow();
      const prevProjectId = projectsPayload.activeProjectId;
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/spaces/switch`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ spaceId }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || !data || data["status"] === "error") {
        setToastMessage(asString(data?.["error"], "スペースの切り替えに失敗しました"));
        return;
      }
      const nextPayload = isProjectsPayload(data["projectsPayload"]) ? data["projectsPayload"] : undefined;
      const nextPid = nextPayload?.activeProjectId;
      applyProjectOrSpaceSwitchResponse(switchCtx, data, {
        expandProjectId: nextPid || undefined,
        shouldSwitchRepo: Boolean(nextPid && nextPid !== prevProjectId),
      });
    } catch {
      setToastMessage("スペースの切り替えに失敗しました");
    }
  };

  const handleCreateSpace = async (name: string, accentColor: string) => {
    const trimmed = name.trim();
    if (!trimmed) return;
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/spaces/create`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ name: trimmed, accentColor }),
      });
      const data = await readJsonRecord(res);
      if (res.ok && isProjectsPayload(data?.["payload"])) {
        setProjectsPayload(data["payload"]);
        setSpaceAddOpen(false);
        setSpaceAddName("");
      } else {
        setToastMessage(asString(data?.["error"], "スペース作成に失敗しました"));
      }
    } catch {
      setToastMessage("スペース作成に失敗しました");
    }
  };

  const mutateProjects = (path: string, body: Record<string, unknown>, fallbackError: string) =>
    postProjectMutation({ path, body, fallbackError, setProjectsPayload, setToastMessage });

  const handleUpdateSpace = async (spaceId: string, name: string, accentColor: string) => {
    const trimmed = name.trim();
    if (!trimmed) return;
    const ok = await mutateProjects(
      "/api/spaces/update",
      { id: spaceId, name: trimmed, accentColor },
      "スペース更新に失敗しました"
    );
    if (ok) {
      setSpaceAddOpen(false);
      setSpaceAddName("");
      setToastMessage("✓ スペースを更新しました");
    }
  };

  const handleDeleteSpace = async (spaceId: string) => {
    await mutateProjects("/api/spaces/delete", { id: spaceId }, "スペース削除に失敗しました");
  };

  const handleCreateProject = async (payload: ProjectCreateSubmitPayload) => {
    setProjectCreateBusy(true);
    try {
      await flushWorkspaceSaveNow();
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/projects/create`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ ...payload, switchTo: true }),
      });
      const data = await readJsonRecord(res);
      if (!data || data["status"] === "cancelled") return;
      if (!res.ok || data["status"] === "error") {
        setToastMessage(asString(data["error"], "プロジェクト作成に失敗しました"));
        return;
      }
      setProjectCreateOpen(false);
      const createdId = typeof data["projectId"] === "string" ? data["projectId"] : undefined;
      applyProjectOrSpaceSwitchResponse(switchCtx, data, {
        expandProjectId: createdId,
        nextMode: "new_session",
      });
      setToastMessage("✓ プロジェクトを作成しました");
    } catch {
      setToastMessage("プロジェクト作成に失敗しました");
    } finally {
      setProjectCreateBusy(false);
    }
  };

  const handlePickNativeFolderForCreate = async (spaceId: string, name: string) => {
    await handleCreateProject({ name, spaceId, sourceKind: "existing_folder", pickNativeDialog: true });
  };

  const handleUpdateProject = async (patch: {
    id: string;
    name?: string | undefined;
    spaceId?: string | undefined;
    instructions?: string | undefined;
    pinned?: boolean | undefined;
    primaryRepoPath?: string | null | undefined;
    linkedRepoPaths?: string[] | undefined;
    defaultAgent?: string | undefined;
    defaultApprovalMode?: string | undefined;
    residentAgent?: {
      enabled?: boolean | undefined;
      permission?: "observe" | "auto_resume" | "auto_fix" | undefined;
      autoWorktreeReclaim?: boolean | undefined;
    } | undefined;
  }) => {
    return mutateProjects("/api/projects/update", patch, "プロジェクトの更新に失敗しました");
  };

  const handlePickFolderForProject = async (projectId: string, mode: "primary" | "linked") => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/projects/update`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id: projectId, pickNativeFolderMode: mode }),
      });
      const data = await readJsonRecord(res);
      if (data?.["status"] === "cancelled") return;
      if (!res.ok || data?.["status"] === "error" || !isProjectsPayload(data)) {
        setToastMessage(asString(data?.["error"], "フォルダの紐づけに失敗しました"));
        return;
      }
      setProjectsPayload(data);
    } catch {
      setToastMessage("フォルダの紐づけに失敗しました");
    }
  };

  const handleRestoreProject = async (proj: ProjectRecord) => {
    const ok = await mutateProjects(
      "/api/projects/archive",
      { id: proj.id, archived: false },
      "プロジェクトの復元に失敗しました"
    );
    if (ok) setToastMessage(`✓ 「${proj.name}」を復元しました`);
  };

  const handleArchiveProject = async (projectId: string) => {
    const target = projectsPayload.projects.find((p) => p.id === projectId);
    const wasActive = projectId === projectsPayload.activeProjectId;
    const ok = await mutateProjects(
      "/api/projects/archive",
      { id: projectId, archived: true },
      "アーカイブに失敗しました"
    );
    if (!ok) return;
    if (wasActive) {
      resetRepoScopedState();
      retryWorkspaceRestore();
    }
    if (target) {
      setToastMessage(`「${target.name}」をアーカイブしました`);
      setToastAction({ label: "元に戻す", onClick: () => void handleRestoreProject(target) });
    }
  };

  const handlePermanentDeleteProject = (proj: ProjectRecord) => {
    setConfirmDialogState({
      open: true,
      title: "プロジェクトをリストから削除",
      message: `「${proj.name}」を Chiasma のプロジェクト一覧から削除します（ディスク上の Git フォルダは削除されません）。`,
      confirmLabel: "削除",
      destructive: true,
      onConfirm: () => {
        setConfirmDialogState(null);
        void (async () => {
          const wasActive = proj.id === projectsPayload.activeProjectId;
          const ok = await mutateProjects("/api/projects/delete", { id: proj.id }, "削除に失敗しました");
          if (!ok) return;
          if (wasActive) {
            resetRepoScopedState();
            retryWorkspaceRestore();
          }
          setToastMessage(`✓ 「${proj.name}」を削除しました`);
        })();
      },
    });
  };

  const handleUpsertProjectKnowledge = async (payload: {
    projectId: string;
    key: string;
    title: string;
    kind: ProjectKnowledgeKind;
    content: string;
    sourceEpicId?: string | undefined;
  }) => {
    await mutateProjects("/api/projects/knowledge/upsert", payload, "ナレッジの保存に失敗しました");
  };

  const handleRemoveProjectKnowledge = async (projectId: string, key: string) => {
    await mutateProjects(
      "/api/projects/knowledge/remove",
      { projectId, key },
      "ナレッジの削除に失敗しました"
    );
  };

  const handleGraduateEpicBoardToProject = async (epicId: string, entry: EpicBoardEntry) => {
    const pid = projectsPayload.activeProjectId;
    if (!pid) return;
    await handleUpsertProjectKnowledge({
      projectId: pid,
      key: `epic-${entry.key}`,
      title: entry.key,
      kind: "decision",
      content: entry.summary,
      sourceEpicId: epicId,
    });
    setToastMessage(`✓ 「${entry.key}」を Project Knowledge へ昇格しました`);
  };

  const handleOpenProjectArchives = async (projectId: string) => {
    setArchiveTargetProjectId(projectId);
    setArchiveDrawerOpen(true);
    if (projectId === projectsPayload.activeProjectId) {
      setArchiveTargetCapsules([]);
      setArchiveTargetLoading(false);
      return;
    }
    setArchiveTargetLoading(true);
    try {
      const res = await apiFetch(
        `${BRIDGE_BASE_URL}/api/projects/archives?project_id=${encodeURIComponent(projectId)}`
      );
      const data = await readJsonRecord(res);
      setArchiveTargetCapsules(
        filterArray(
          data?.["capsules"],
          (c): c is CompressedSessionCapsuleItem =>
            isJsonRecord(c) && typeof c["sessionId"] === "string"
        )
      );
    } catch {
      setArchiveTargetCapsules([]);
    } finally {
      setArchiveTargetLoading(false);
    }
  };

  const handleQuickSessionInProject = (projectId: string) => {
    if (projectId === projectsPayload.activeProjectId) {
      handleCreateNewQuickSession();
    } else {
      void handleSwitchProject(projectId, "new_session");
    }
  };

  return {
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
  };
}
