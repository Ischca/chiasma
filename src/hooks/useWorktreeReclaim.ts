import { useEffect, useRef, type MutableRefObject } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  WORKTREE_RECLAIM_INTERVAL_MS,
  WORKTREE_RECLAIM_STARTUP_DELAY_MS,
  buildWorktreeReclaimRequest,
  collectWorktreeReclaimTargets,
} from "../lib/worktreeReclaim";
import type { CompressedSessionCapsuleItem, EpicGroup, QuickStandaloneSession } from "../types/kanban";

interface UseWorktreeReclaimParams {
  stateLoaded: boolean;
  isSwitchingRepoRef: MutableRefObject<boolean>;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  compressedCapsules: CompressedSessionCapsuleItem[];
  managedRunStates: Record<string, string>;
  selectedQuickId: string | null;
  selectedSubItemId: string | null;
  activePollingSessionsRef: MutableRefObject<Set<string>>;
}

/**
 * アーカイブ済み・完了・長く使われていないセッションのワークツリーを、起動後と一定間隔で片付ける。
 * ブランチは残るので、同じセッションに送信すると同じ場所に作り直される。
 */
export function useWorktreeReclaim(params: UseWorktreeReclaimParams): void {
  const latest = useRef(params);
  latest.current = params;
  const inFlightRef = useRef(false);

  useEffect(() => {
    if (!params.stateLoaded) return;
    const sweep = () => {
      const p = latest.current;
      if (inFlightRef.current || p.isSwitchingRepoRef.current) return;
      const protectedSessionIds = new Set(p.activePollingSessionsRef.current);
      if (p.selectedQuickId) protectedSessionIds.add(p.selectedQuickId);
      if (p.selectedSubItemId) protectedSessionIds.add(p.selectedSubItemId);
      const targets = collectWorktreeReclaimTargets({
        epics: p.epics,
        quickSessions: p.quickSessions,
        capsules: p.compressedCapsules,
        managedRunStates: p.managedRunStates,
        protectedSessionIds,
        now: Date.now(),
      });
      if (targets.length === 0) return;
      inFlightRef.current = true;
      void apiFetch(`${BRIDGE_BASE_URL}/api/worktree/reclaim`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(buildWorktreeReclaimRequest(targets)),
      })
        .catch(() => undefined)
        .finally(() => {
          inFlightRef.current = false;
        });
    };
    const startup = window.setTimeout(sweep, WORKTREE_RECLAIM_STARTUP_DELAY_MS);
    const timer = window.setInterval(sweep, WORKTREE_RECLAIM_INTERVAL_MS);
    return () => {
      window.clearTimeout(startup);
      window.clearInterval(timer);
    };
  }, [params.stateLoaded]);
}
