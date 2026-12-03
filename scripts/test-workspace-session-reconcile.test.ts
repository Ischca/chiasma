import { describe, expect, it } from "bun:test";
import {
  GHOST_RUNNING_SUMMARY,
  classifyDirectProbe,
  collectRunningCandidates,
  dedupeEpicItems,
  dedupeSessionsById,
  demoteGhostEpicItems,
  demoteGhostQuickSessions,
  findGhostRunningSessionIds,
  type DirectProbeResult,
} from "../src/lib/workspaceSessionReconcile";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

const digest = { conclusionLines: [], blockerReason: "Worktreeで自走中", options: [] };

function quick(id: string, extra: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return { id, title: id, agent: "claude_code", status: "idle", worktreeBranch: "", pulseDigest: digest, ...extra };
}

function item(id: string, extra: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id, prOrIssueCode: "", title: id, repo: "", stateSummary: "自走中", nextActionText: "",
    health: "ready_for_review", worktreeBranch: "", additions: 0, deletions: 0,
    assignedAgent: "codex", pulseDigest: digest, ...extra,
  };
}

function epic(id: string, items: EpicSubItem[]): EpicGroup {
  return {
    id, name: id, epicBranch: "", executedCommandsCount: 0, lastCommandPreview: "",
    mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
    items, artifacts: [], changes: [],
  };
}

function probes(managedRuns: unknown[], direct: Record<string, DirectProbeResult>) {
  return {
    listManagedRuns: () => Promise.resolve(managedRuns),
    probeDirect: (sid: string) => Promise.resolve(direct[sid] ?? "unknown"),
  };
}

describe("dedupeSessionsById", () => {
  it("keeps the entry with the highest updatedAtRank at the first occurrence's position", () => {
    const result = dedupeSessionsById([
      quick("a", { title: "old", updatedAtRank: 1 }),
      quick("b"),
      quick("a", { title: "new", updatedAtRank: 5 }),
    ]);
    expect(result.map((s) => [s.id, s.title])).toEqual([["a", "new"], ["b", "b"]]);
  });

  it("keeps the first occurrence when ranks tie or are missing", () => {
    const result = dedupeSessionsById([quick("a", { title: "first" }), quick("a", { title: "second" })]);
    expect(result.map((s) => s.title)).toEqual(["first"]);
  });

  it("dedupes each epic's items and leaves untouched epics as the same object", () => {
    const clean = epic("e1", [item("x")]);
    const result = dedupeEpicItems([clean, epic("e2", [item("y", { updatedAtRank: 1 }), item("y", { updatedAtRank: 2, title: "latest" })])]);
    expect(result[0]).toBe(clean);
    expect(result[1]?.items.map((i) => i.title)).toEqual(["latest"]);
  });
});

describe("ghost running reconciliation", () => {
  const quickSessions = [
    quick("q-ghost", { status: "running", summary: "エージェントが実行中..." }),
    quick("q-live", { status: "running" }),
    quick("q-idle"),
  ];
  const epics = [
    epic("e", [
      item("i-ghost", { health: "running_in_worktree" }),
      item("i-goal", { health: "running_in_worktree" }),
      item("i-orch-paused", { health: "running_in_worktree" }),
    ]),
  ];

  it("demotes sessions no backend runs, and keeps Direct / Goal / Orchestrator work running", async () => {
    const candidates = collectRunningCandidates(quickSessions, epics);
    expect(candidates.map((c) => c.id)).toEqual(["q-ghost", "q-live", "i-ghost", "i-goal", "i-orch-paused"]);

    const ghosts = await findGhostRunningSessionIds(candidates, probes(
      [
        { session_id: "i-goal", status: "working" },
        { session_id: "i-orch-paused", status: "paused" },
      ],
      { "q-ghost": "absent", "q-live": "running", "i-ghost": "absent", "i-orch-paused": "finished" }
    ));
    expect([...ghosts].sort()).toEqual(["i-ghost", "i-orch-paused", "q-ghost"]);

    const nextQuick = demoteGhostQuickSessions(quickSessions, ghosts);
    expect(nextQuick.map((s) => s.status)).toEqual(["idle", "running", "idle"]);
    expect(nextQuick[0]?.summary).toBe(GHOST_RUNNING_SUMMARY);
    expect(nextQuick[2]).toBe(quickSessions[2]);

    const nextEpicItems = demoteGhostEpicItems(epics, ghosts)[0]?.items ?? [];
    expect(nextEpicItems.map((i) => i.health)).toEqual(["ready_for_review", "running_in_worktree", "ready_for_review"]);
    expect(nextEpicItems[0]?.pulseDigest.blockerReason).not.toContain("自走中");
  });

  it("never demotes when the backend state is unknown", async () => {
    const candidates = collectRunningCandidates(quickSessions, epics);
    const ghosts = await findGhostRunningSessionIds(candidates, {
      listManagedRuns: () => Promise.resolve([]),
      probeDirect: () => Promise.reject(new TypeError("Failed to fetch")),
    });
    expect(ghosts.size).toBe(0);
    await expect(
      findGhostRunningSessionIds(candidates, {
        listManagedRuns: () => Promise.reject(new Error("bridge down")),
        probeDirect: () => Promise.resolve("absent"),
      })
    ).rejects.toThrow("bridge down");
  });

  it("leaves a finished snapshot with a streamPid to stream recovery", async () => {
    const withPid = [quick("q-pid", { status: "running", streamPid: 42 }), quick("q-nopid", { status: "running" })];
    const ghosts = await findGhostRunningSessionIds(
      collectRunningCandidates(withPid, []),
      probes([], { "q-pid": "finished", "q-nopid": "finished" })
    );
    expect([...ghosts]).toEqual(["q-nopid"]);
  });

  it("returns the same arrays when nothing is demoted", () => {
    expect(demoteGhostQuickSessions(quickSessions, new Set(["q-idle"]))).toBe(quickSessions);
    expect(demoteGhostEpicItems(epics, new Set())).toBe(epics);
  });

  it("classifies the session stream response", () => {
    expect(classifyDirectProbe(404, undefined)).toBe("absent");
    expect(classifyDirectProbe(200, "running")).toBe("running");
    expect(classifyDirectProbe(200, "awaiting_approval")).toBe("running");
    expect(classifyDirectProbe(200, "completed")).toBe("finished");
    expect(classifyDirectProbe(500, undefined)).toBe("unknown");
    expect(classifyDirectProbe(200, undefined)).toBe("unknown");
  });
});
