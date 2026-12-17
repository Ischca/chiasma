import { describe, expect, it } from "bun:test";
import {
  doesEpicMatchOverviewFilter,
  filterVisibleSubItems,
} from "../src/lib/overviewFilter";
import {
  countEpicPlacements,
  getEpicStatusCategoryUnified,
  resolveEpicAggregateBadge,
  resolveEpicOverviewGroup,
} from "../src/lib/sessionStatus";
import type { EpicGroup } from "../src/types/kanban";

describe("Epic parent/child running state and filter parity", () => {
  const epic: EpicGroup = {
    id: "ep-review",
    name: "Review Epic",
    items: [
      {
        id: "sub-review-running",
        prOrIssueCode: "#99",
        title: "Reviewing Item",
        repo: "chiasma",
        stateSummary: "",
        worktreeBranch: "feat/rev",
        worktreePath: "/tmp/rev",
        assignedAgent: "codex",
        stage: "in_review",
        health: "ready_for_review",
        nextActionText: "",
        updatedAtRank: 100,
        pulseDigest: { summary: "", blockerReason: "", nextStep: "", options: [] },
        sessionLogs: [],
      },
      {
        id: "sub-idle",
        prOrIssueCode: "#100",
        title: "Idle Item",
        repo: "chiasma",
        stateSummary: "",
        worktreeBranch: "feat/idle",
        worktreePath: "/tmp/idle",
        assignedAgent: "claude_code",
        stage: "todo",
        health: "clean",
        nextActionText: "",
        updatedAtRank: 90,
        pulseDigest: { summary: "", blockerReason: "", nextStep: "", options: [] },
        sessionLogs: [],
      },
    ],
  };

  it("includes ready_for_review sub-item with executing_subtask in running filter and updates when stopped", () => {
    const runningStates = { "orchestrator:sub-review-running": "executing_subtask" };

    expect(getEpicStatusCategoryUnified(epic, runningStates)).toBe("running");
    expect(resolveEpicOverviewGroup(epic, runningStates)).toBe("in_progress");
    expect(countEpicPlacements(epic, runningStates).inReview).toBe(1);
    expect(resolveEpicAggregateBadge(epic, runningStates).badgeClass).toBe(
      "badge-running_in_worktree"
    );

    const parentMatchesRunning = doesEpicMatchOverviewFilter({
      epic,
      searchQuery: "",
      agentFilter: "all",
      statusFilter: "running",
      getEffectiveAgent: (i) => i.assignedAgent,
      getEpicStatusCategory: (e) => getEpicStatusCategoryUnified(e, runningStates),
    });
    expect(parentMatchesRunning).toBe(true);

    const visibleSubs = filterVisibleSubItems({
      epic,
      searchQuery: "",
      agentFilter: "all",
      statusFilter: "running",
      filterSubOnly: true,
      managedRunStates: runningStates,
    });
    expect(visibleSubs.map((s) => s.id)).toEqual(["sub-review-running"]);

    // Once stopped (managedRunStates cleared), parent & child leave "running"
    const stoppedStates = {};
    expect(getEpicStatusCategoryUnified(epic, stoppedStates)).toBe("review_or_todo");
    expect(countEpicPlacements(epic, stoppedStates).inProgress).toBe(0);
    expect(
      doesEpicMatchOverviewFilter({
        epic,
        searchQuery: "",
        agentFilter: "all",
        statusFilter: "running",
        getEffectiveAgent: (i) => i.assignedAgent,
        getEpicStatusCategory: (e) => getEpicStatusCategoryUnified(e, stoppedStates),
      })
    ).toBe(false);
    expect(
      filterVisibleSubItems({
        epic,
        searchQuery: "",
        agentFilter: "all",
        statusFilter: "running",
        filterSubOnly: true,
        managedRunStates: stoppedStates,
      })
    ).toEqual([]);
  });
});
