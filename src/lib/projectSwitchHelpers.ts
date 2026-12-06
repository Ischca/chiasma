import { activeProjectRepoPaths } from "./sessionRepoTarget";
import type { Dispatch, MutableRefObject, SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "./api";
import {
  asString,
  isJsonRecord,
  isProjectsPayload,
  isWorkspaceInfo,
  isWorkspaceStatePayload,
  readJsonRecord,
} from "./workspaceGuards";
import type {
  CenterMode,
  ProjectActivityEntry,
  ProjectRecord,
  ProjectsPayload,
  WorkspaceInfo,
} from "../types/kanban";

export function isProjectActivityEntry(value: unknown): value is ProjectActivityEntry {
  return (
    isJsonRecord(value) &&
    typeof value["projectId"] === "string" &&
    typeof value["spaceId"] === "string" &&
    typeof value["runningCount"] === "number" &&
    typeof value["awaitingApprovalCount"] === "number"
  );
}

export function mergeActivityIntoProjectsPayload(
  prev: ProjectsPayload,
  entries: ProjectActivityEntry[]
): ProjectsPayload {
  const actMap = new Map<string, ProjectActivityEntry>();
  const spaceCounts = new Map<string, { run: number; wait: number }>();
  for (const e of entries) {
    actMap.set(e.projectId, e);
    const cur = spaceCounts.get(e.spaceId) ?? { run: 0, wait: 0 };
    cur.run += e.runningCount;
    cur.wait += e.awaitingApprovalCount;
    spaceCounts.set(e.spaceId, cur);
  }
  const projectsChanged = prev.projects.some((p) => {
    const a = actMap.get(p.id);
    return (
      (p.runningCount ?? 0) !== (a?.runningCount ?? 0) ||
      (p.awaitingApprovalCount ?? 0) !== (a?.awaitingApprovalCount ?? 0)
    );
  });
  const spacesChanged = prev.spaces.some((sp) => {
    const c = spaceCounts.get(sp.id) ?? { run: 0, wait: 0 };
    return (sp.runningCount ?? 0) !== c.run || (sp.awaitingApprovalCount ?? 0) !== c.wait;
  });
  if (!projectsChanged && !spacesChanged) return prev;
  return {
    ...prev,
    projects: prev.projects.map((p) => {
      const a = actMap.get(p.id);
      return {
        ...p,
        runningCount: a?.runningCount ?? 0,
        awaitingApprovalCount: a?.awaitingApprovalCount ?? 0,
      };
    }),
    spaces: prev.spaces.map((sp) => {
      const c = spaceCounts.get(sp.id) ?? { run: 0, wait: 0 };
      return { ...sp, runningCount: c.run, awaitingApprovalCount: c.wait };
    }),
  };
}

export interface WorkspaceSwitchContext {
  setProjectsPayload: Dispatch<SetStateAction<ProjectsPayload>>;
  setExpandedProjectIds: Dispatch<SetStateAction<Record<string, boolean>>>;
  setWorkspaceInfo: Dispatch<SetStateAction<WorkspaceInfo>>;
  setSelectedSessionRepoPath: (path: string) => void;
  setSelectedQuickId: (id: string | null) => void;
  setSelectedSubItemId: (id: string | null) => void;
  setCenterMode: Dispatch<SetStateAction<CenterMode>>;
  setWorkspaceRestoreStatus: Dispatch<SetStateAction<"loading" | "ready" | "error" | "legacy_error">>;
  suppressNextDirtyMarkRef: MutableRefObject<boolean>;
  restoredHarnessLessonsRef: MutableRefObject<boolean>;
  expectedRestoreRepoRef: MutableRefObject<string | undefined>;
  pendingPostSwitchModeRef: MutableRefObject<"new_session" | "project_hub" | null>;
  resetRepoScopedState: () => void;
  retryWorkspaceRestore: () => void;
  resolvePendingLocalWorkspaceState: (
    repoPath: string,
    diskState: Record<string, unknown>,
    hasSavedState: boolean
  ) => Record<string, unknown> | null;
  applyWorkspaceStatePayload: (raw: Record<string, unknown>) => void;
}

export function applyInlineSwitchedWorkspace(
  ctx: WorkspaceSwitchContext,
  opts: {
    info: WorkspaceInfo;
    diskState: Record<string, unknown>;
    hasSavedState: boolean;
    nextProjectsPayload?: ProjectsPayload | undefined;
    expandProjectId?: string | undefined;
    nextMode?: "new_session" | "project_hub" | null | undefined;
  }
): void {
  const { info, diskState, hasSavedState, nextProjectsPayload, expandProjectId, nextMode } = opts;
  ctx.suppressNextDirtyMarkRef.current = true;
  ctx.resetRepoScopedState();
  if (nextProjectsPayload) ctx.setProjectsPayload(nextProjectsPayload);
  if (expandProjectId) ctx.setExpandedProjectIds({ [expandProjectId]: true });
  ctx.setSelectedSessionRepoPath(
    (nextProjectsPayload && activeProjectRepoPaths(nextProjectsPayload).primary) || info.repoPath
  );
  ctx.setWorkspaceInfo({
    userName: info.userName || "Developer",
    repoName: info.repoName || "workspace",
    currentBranch: info.currentBranch || "main",
    repoPath: info.repoPath,
    repositories: [],
    worktrees: [],
  });
  const pendingLocal = ctx.resolvePendingLocalWorkspaceState(info.repoPath, diskState, hasSavedState);
  const restored = pendingLocal ?? diskState;
  ctx.restoredHarnessLessonsRef.current = Array.isArray(restored["harnessLessons"]);
  ctx.applyWorkspaceStatePayload(restored);
  if (nextMode) {
    ctx.setSelectedQuickId(null);
    ctx.setSelectedSubItemId(null);
    ctx.setCenterMode(nextMode);
  }
  ctx.setWorkspaceRestoreStatus("ready");
}

function extractProjectsPayloadFromResponse(data: Record<string, unknown>): ProjectsPayload | undefined {
  if (isProjectsPayload(data["projectsPayload"])) return data["projectsPayload"];
  return isProjectsPayload(data["payload"]) ? data["payload"] : undefined;
}

export function applyProjectOrSpaceSwitchResponse(
  ctx: WorkspaceSwitchContext,
  data: Record<string, unknown>,
  opts: {
    expandProjectId?: string | undefined;
    nextMode?: "new_session" | "project_hub" | undefined;
    shouldSwitchRepo?: boolean | undefined;
  }
): void {
  const info = isWorkspaceInfo(data["info"]) ? data["info"] : undefined;
  const nextPayload = extractProjectsPayloadFromResponse(data);
  if (info && isWorkspaceStatePayload(data["state"], info.repoPath)) {
    applyInlineSwitchedWorkspace(ctx, {
      info,
      diskState: data["state"],
      hasSavedState: data["hasSavedState"] !== false,
      nextProjectsPayload: nextPayload,
      expandProjectId: opts.expandProjectId,
      nextMode: opts.nextMode ?? null,
    });
    return;
  }
  if (nextPayload) {
    ctx.setProjectsPayload(nextPayload);
    if (opts.expandProjectId) ctx.setExpandedProjectIds({ [opts.expandProjectId]: true });
  }
  if (opts.shouldSwitchRepo === false) return;
  if (opts.nextMode) ctx.pendingPostSwitchModeRef.current = opts.nextMode;
  if (typeof info?.repoPath === "string") ctx.expectedRestoreRepoRef.current = info.repoPath;
  ctx.resetRepoScopedState();
  ctx.retryWorkspaceRestore();
}

export async function postProjectMutation(opts: {
  path: string;
  body: Record<string, unknown>;
  fallbackError: string;
  setProjectsPayload: Dispatch<SetStateAction<ProjectsPayload>>;
  setToastMessage: (msg: string | null) => void;
}): Promise<boolean> {
  const { path, body, fallbackError, setProjectsPayload, setToastMessage } = opts;
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const data = await readJsonRecord(res);
    if (!res.ok || data?.["status"] === "error" || !isProjectsPayload(data)) {
      setToastMessage(asString(data?.["error"], fallbackError));
      return false;
    }
    setProjectsPayload(data);
    return true;
  } catch {
    setToastMessage(fallbackError);
    return false;
  }
}

const trimTrailingSlash = (path: string) => (path.length > 1 ? path.replace(/\/+$/, "") : path);

/**
 * 送信・表示に使うリポジトリ。ユーザーが選んだ値がアクティブプロジェクトの primary / linked に含まれる場合だけ採用し、
 * 含まれなければ（プロジェクト切り替え後の古い値など）primary にフォールバックする。アクティブプロジェクトが無いときは空文字。
 */
export function resolveProjectSessionRepoPath(
  project: Pick<ProjectRecord, "primaryRepoPath" | "linkedRepoPaths"> | null,
  selectedRepoPath: string
): string {
  if (!project) return "";
  const primary = project.primaryRepoPath ?? "";
  const selected = trimTrailingSlash(selectedRepoPath);
  const owned = [primary, ...project.linkedRepoPaths].find(
    (path) => path && trimTrailingSlash(path) === selected
  );
  return owned ?? primary;
}
