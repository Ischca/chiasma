const WORKTREE_SEGMENT = "/.worktrees/";

export function repoPathFromWorktreePath(worktreePath: string | undefined): string | undefined {
  const t = worktreePath?.trim();
  if (!t) return undefined;
  const idx = t.indexOf(WORKTREE_SEGMENT);
  return idx > 0 ? t.slice(0, idx) : undefined;
}

/**
 * Repo to send with a session run. An existing session keeps its own repo (recorded repoPath,
 * else derived from its worktree) so a stale screen-wide selection cannot misroute it.
 * Otherwise use `fallbackRepoPath` (the active project's effective session repo).
 */
export function resolveRunTargetRepoPath(opts: {
  sessionRepoPath?: string | undefined;
  sessionWorktreePath?: string | undefined;
  isExistingSession: boolean;
  fallbackRepoPath: string;
}): string | undefined {
  if (opts.isExistingSession) {
    const own =
      opts.sessionRepoPath?.trim() || repoPathFromWorktreePath(opts.sessionWorktreePath);
    if (own) return own;
  }
  return opts.fallbackRepoPath || undefined;
}
