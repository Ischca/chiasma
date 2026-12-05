import type { ProjectsPayload } from "../types/kanban";

const WORKTREE_SEGMENT = "/.worktrees/";

function trimSlash(path: string): string {
  const t = path.trim();
  const stripped = t.replace(/\/+$/, "");
  return stripped || t;
}

export function repoPathFromWorktreePath(worktreePath: string | undefined): string | undefined {
  const t = worktreePath?.trim();
  if (!t) return undefined;
  const idx = t.indexOf(WORKTREE_SEGMENT);
  return idx > 0 ? t.slice(0, idx) : undefined;
}

export function activeProjectRepoPaths(payload: ProjectsPayload): {
  primary: string;
  all: string[];
} {
  const project = payload.projects.find((p) => p.id === payload.activeProjectId);
  const primary = project?.primaryRepoPath?.trim() || "";
  const all = [primary, ...(project?.linkedRepoPaths ?? [])].filter(Boolean);
  return { primary, all };
}

/**
 * Repo to send with a session run. An existing session keeps its own repo (recorded repoPath,
 * else derived from its worktree) so a stale screen-wide selection cannot misroute it.
 * Only new sessions use the selection, falling back to the primary repo when it is foreign.
 */
export function resolveRunTargetRepoPath(opts: {
  sessionRepoPath?: string | undefined;
  sessionWorktreePath?: string | undefined;
  isExistingSession: boolean;
  selectedRepoPath: string;
  projectRepoPaths: string[];
  primaryRepoPath: string;
}): string | undefined {
  if (opts.isExistingSession) {
    const own =
      opts.sessionRepoPath?.trim() || repoPathFromWorktreePath(opts.sessionWorktreePath);
    if (own) return own;
  }
  const selected = opts.selectedRepoPath.trim();
  const known = opts.projectRepoPaths.map(trimSlash);
  if (selected && known.includes(trimSlash(selected))) return selected;
  return opts.primaryRepoPath || undefined;
}
