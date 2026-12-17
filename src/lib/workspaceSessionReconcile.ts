import { AUTH_REQUIRED_MANAGED_STATUS } from "./providerAuth";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../types/kanban";

/** Orchestrator / Goal statuses that mean the backend still owns the session. */
export const MANAGED_ACTIVE_STATUSES: readonly string[] = [
  "planning", "planning_active", "planning_review", "ready_subtask", "executing_subtask",
  "ready_review", "reviewing", "ready_work", "working", "ready_check", "checking",
  "finishing", "retrying", "queued", "needs_input", "approval_wait", AUTH_REQUIRED_MANAGED_STATUS,
  "failed",
];

export const GHOST_RUNNING_SUMMARY = "前回の実行は終了しています";
const GHOST_RUNNING_BLOCKER = "実行終了";

/**
 * Keeps one entry per id: the highest `updatedAtRank` wins, ties (or missing ranks)
 * keep the first occurrence. The survivor stays at the position of the first occurrence.
 */
export function dedupeSessionsById<T extends { id: string; updatedAtRank?: number | undefined }>(
  sessions: readonly T[]
): T[] {
  const winners = new Map<string, T>();
  for (const session of sessions) {
    const current = winners.get(session.id);
    if (!current || (session.updatedAtRank ?? 0) > (current.updatedAtRank ?? 0)) {
      winners.set(session.id, session);
    }
  }
  if (winners.size === sessions.length) return [...sessions];
  const emitted = new Set<string>();
  const result: T[] = [];
  for (const session of sessions) {
    if (emitted.has(session.id)) continue;
    emitted.add(session.id);
    const winner = winners.get(session.id);
    if (winner) result.push(winner);
  }
  return result;
}

export function dedupeEpicItems<E extends EpicGroup>(epics: readonly E[]): E[] {
  return epics.map((epic) => {
    const items = dedupeSessionsById(epic.items);
    return items.length === epic.items.length ? epic : { ...epic, items };
  });
}

export interface RunningCandidate {
  id: string;
  hasStreamPid: boolean;
}

/** Sessions the restored snapshot claims are running; only these need a backend check. */
export function collectRunningCandidates(
  quickSessions: readonly QuickStandaloneSession[],
  epics: readonly EpicGroup[]
): RunningCandidate[] {
  const candidates: RunningCandidate[] = [];
  for (const session of quickSessions) {
    if (session.status === "running") candidates.push({ id: session.id, hasStreamPid: !!session.streamPid });
  }
  for (const epic of epics) {
    for (const item of epic.items) {
      if (item.health === "running_in_worktree") candidates.push({ id: item.id, hasStreamPid: !!item.streamPid });
    }
  }
  return candidates;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Session ids that an Orchestrator run or Goal still drives. */
export function collectManagedActiveSessionIds(runs: readonly unknown[]): Set<string> {
  const ids = new Set<string>();
  for (const run of runs) {
    if (!isRecord(run)) continue;
    const sid = run["session_id"];
    const status = run["status"];
    if (typeof sid === "string" && typeof status === "string" && MANAGED_ACTIVE_STATUSES.includes(status)) {
      ids.add(sid);
    }
  }
  return ids;
}

/**
 * What the SessionRunner knows about a session:
 * - `absent`: no snapshot (HTTP 404), the process is gone.
 * - `running`: a live process (running or awaiting approval).
 * - `finished`: a snapshot exists but the process ended.
 * - `unknown`: the bridge could not answer; never treat this as absence.
 */
export type DirectProbeResult = "absent" | "running" | "finished" | "unknown";

export function classifyDirectProbe(httpStatus: number, processStatus: unknown): DirectProbeResult {
  if (httpStatus === 404) return "absent";
  if (httpStatus < 200 || httpStatus >= 300 || typeof processStatus !== "string") return "unknown";
  return processStatus === "running" || processStatus === "awaiting_approval" ? "running" : "finished";
}

/**
 * Ids whose running state has no backend behind it. Sessions with a `streamPid` and a
 * remaining snapshot are left to stream recovery, which replays the missed events.
 */
export function selectGhostRunningIds(
  candidates: readonly RunningCandidate[],
  managedActiveIds: ReadonlySet<string>,
  probes: ReadonlyMap<string, DirectProbeResult>
): Set<string> {
  const ghosts = new Set<string>();
  for (const candidate of candidates) {
    if (managedActiveIds.has(candidate.id)) continue;
    const probe = probes.get(candidate.id) ?? "unknown";
    if (probe === "absent" || (probe === "finished" && !candidate.hasStreamPid)) ghosts.add(candidate.id);
  }
  return ghosts;
}

/** Returns `previous` itself when nothing changes so React can skip the update. */
export function demoteGhostQuickSessions(
  previous: QuickStandaloneSession[],
  ghostIds: ReadonlySet<string>
): QuickStandaloneSession[] {
  if (!previous.some((session) => session.status === "running" && ghostIds.has(session.id))) return previous;
  return previous.map((session) =>
    session.status === "running" && ghostIds.has(session.id)
      ? {
          ...session,
          status: "idle",
          streamPid: undefined,
          summary: GHOST_RUNNING_SUMMARY,
          pulseDigest: { ...session.pulseDigest, blockerReason: GHOST_RUNNING_BLOCKER },
        }
      : session
  );
}

function demoteGhostEpicItem(item: EpicSubItem, ghostIds: ReadonlySet<string>): EpicSubItem {
  if (item.health !== "running_in_worktree" || !ghostIds.has(item.id)) return item;
  return {
    ...item,
    health: "ready_for_review",
    streamPid: undefined,
    stateSummary: GHOST_RUNNING_SUMMARY,
    pulseDigest: { ...item.pulseDigest, blockerReason: GHOST_RUNNING_BLOCKER },
  };
}

export function demoteGhostEpicItems(previous: EpicGroup[], ghostIds: ReadonlySet<string>): EpicGroup[] {
  const hasGhost = (epic: EpicGroup) =>
    epic.items.some((item) => item.health === "running_in_worktree" && ghostIds.has(item.id));
  if (!previous.some(hasGhost)) return previous;
  return previous.map((epic) =>
    hasGhost(epic) ? { ...epic, items: epic.items.map((item) => demoteGhostEpicItem(item, ghostIds)) } : epic
  );
}

export interface GhostRunningProbes {
  /** Every Orchestrator run and Goal across sessions; reject when the bridge cannot list them. */
  listManagedRuns: () => Promise<unknown[]>;
  probeDirect: (sessionId: string) => Promise<DirectProbeResult>;
}

/** Rejects (so nothing is demoted) when the managed run lists are unavailable. */
export async function findGhostRunningSessionIds(
  candidates: readonly RunningCandidate[],
  probes: GhostRunningProbes
): Promise<Set<string>> {
  if (candidates.length === 0) return new Set();
  const managedActiveIds = collectManagedActiveSessionIds(await probes.listManagedRuns());
  const toProbe = candidates.filter((candidate) => !managedActiveIds.has(candidate.id));
  const results = new Map<string, DirectProbeResult>();
  await Promise.all(
    toProbe.map(async (candidate) => {
      const result = await probes.probeDirect(candidate.id).catch((): DirectProbeResult => "unknown");
      results.set(candidate.id, result);
    })
  );
  return selectGhostRunningIds(candidates, managedActiveIds, results);
}
