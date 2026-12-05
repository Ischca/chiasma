import { describe, expect, it } from "bun:test";
import { applyIssueDetailToSessions, applyPrDetailToSessions } from "../src/lib/githubActions";
import { syncLinkedIssuesInQuickSessions, mergeGitHubItemsIntoEpic } from "../src/lib/harnessHelpers";
import { buildBundledSubItem } from "../src/lib/epicBoardHelpers";
import { buildIssueStartLinkFields, linkIssueToSession, unlinkIssueFromSession } from "../src/lib/githubIssues";
import {
  applyPrSyncToEpic,
  applyPrSyncToQuickSession,
  buildPrSyncContext,
  collectSessionWorktreePaths,
  linkPrToSession,
  resolveSessionSyncBranches,
  unlinkPrFromSession,
} from "../src/lib/githubPullRequests";
import {
  getPrimaryIssue,
  getPrimaryPr,
  isPrLinkCompletion,
  normalizeSessionLinks,
  withAutoLinkedIssue,
  withAutoLinkedPr,
  withLinkedIssue,
  withLinkedPr,
  withoutLinkedIssue,
  withoutLinkedPr,
} from "../src/lib/sessionLinks";
import { resolveQuickSessionStage, resolveSubItemStage } from "../src/lib/sessionStatus";
import { parseSessionLinkFields } from "../src/lib/workspaceGuards";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

function makeItem(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "sub-1",
    prOrIssueCode: "#1",
    title: "Implement feature",
    repo: "chiasma",
    stage: "in_progress",
    stateSummary: "",
    nextActionText: "",
    health: "running_in_worktree",
    worktreeBranch: "feat/current",
    worktreePath: "/wt/sub-1",
    worktreeMode: "worktree",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "quick-1",
    title: "Quick",
    agent: "codex",
    status: "idle",
    stage: "in_progress",
    worktreeBranch: "feat/current",
    worktreePath: "/wt/quick-1",
    worktreeMode: "worktree",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

function makeEpic(items: EpicSubItem[]): EpicGroup {
  return {
    id: "ep-1",
    name: "Epic",
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
    items,
    artifacts: [],
    changes: [],
  };
}

const issue = (number: number, state = "OPEN") => ({
  number,
  url: `https://github.com/o/r/issues/${number}`,
  state,
});
const pr = (number: number, state = "OPEN") => ({
  number,
  url: `https://github.com/o/r/pull/${number}`,
  state,
});
const syncedPr = (number: number, state: string, closingIssues: number[] = []) => ({
  number,
  title: `PR ${number}`,
  url: `https://github.com/o/r/pull/${number}`,
  state,
  isDraft: false,
  reviewDecision: "",
  closingIssues,
});

describe("session link arrays", () => {
  it("migrates legacy single fields into arrays and keeps the mirror idempotent", () => {
    const legacy = makeItem({
      issueNumber: 7,
      issueUrl: "https://github.com/o/r/issues/7",
      issueBody: "body",
      issueLabels: ["bug"],
      issueState: "OPEN",
      linkedPr: { ...pr(9), linkSource: "manual" },
    });
    const migrated = normalizeSessionLinks(legacy);
    expect(migrated.linkedIssues).toEqual([
      { number: 7, url: "https://github.com/o/r/issues/7", state: "OPEN", body: "body", labels: ["bug"] },
    ]);
    expect(migrated.linkedPrs?.map((p) => p.number)).toEqual([9]);
    expect(migrated.linkedPrs?.[0]?.linkSource).toBe("manual");
    expect(migrated.issueNumber).toBe(7);
    expect(migrated.linkedPr?.number).toBe(9);
    expect(normalizeSessionLinks(migrated)).toEqual(migrated);
  });

  it("keeps several issues and PRs and picks the issue-start issue as primary", () => {
    let s = makeQuick();
    s = withLinkedIssue(s, issue(3), "manual");
    s = withLinkedIssue(s, issue(5), "issue_start");
    s = withLinkedIssue(s, issue(8), "manual");
    expect(s.linkedIssues?.map((i) => i.number)).toEqual([3, 5, 8]);
    expect(getPrimaryIssue(s)?.number).toBe(5);
    expect(s.issueNumber).toBe(5);
    s = withLinkedPr(s, pr(20, "MERGED"), "manual");
    s = withLinkedPr(s, pr(21), "manual");
    expect(s.linkedPrs?.map((p) => p.number)).toEqual([20, 21]);
    expect(getPrimaryPr(s)?.number).toBe(21);
    expect(s.linkedPr?.number).toBe(21);
  });

  it("never downgrades the link source when an auto link re-adds the same number", () => {
    let s = withLinkedIssue(makeItem(), issue(5), "issue_start");
    s = withAutoLinkedIssue(s, issue(5, "CLOSED"));
    expect(s.linkedIssues?.[0]?.linkSource).toBe("issue_start");
    expect(s.linkedIssues?.[0]?.state).toBe("CLOSED");
  });

  it("remembers manually removed numbers and skips them for auto links until relinked", () => {
    let s = withLinkedIssue(makeQuick(), issue(4), "manual");
    s = withLinkedPr(s, pr(40), "manual");
    s = withoutLinkedIssue(s, 4);
    s = withoutLinkedPr(s, 40);
    expect(s.linkedIssues).toBeUndefined();
    expect(s.issueNumber).toBeUndefined();
    expect(s.linkedPr).toBeUndefined();
    expect(s.suppressedAutoIssueNumbers).toEqual([4]);
    expect(s.suppressedAutoPrNumbers).toEqual([40]);
    expect(withAutoLinkedIssue(s, issue(4)).linkedIssues).toBeUndefined();
    expect(withAutoLinkedPr(s, pr(40)).linkedPrs).toBeUndefined();
    const relinked = withLinkedIssue(s, issue(4), "manual");
    expect(relinked.suppressedAutoIssueNumbers).toBeUndefined();
    expect(relinked.linkedIssues?.map((i) => i.number)).toEqual([4]);
  });

  it("links and unlinks by number through the issue/PR helpers for epic items and quick sessions alike", () => {
    const epic = makeEpic([makeItem()]);
    const quick = makeQuick();
    const withIssues = linkIssueToSession([epic], [quick], { kind: "quick", quickId: "quick-1" }, {
      id: "gh-issue-1",
      number: 1,
      code: "#1",
      title: "A",
      url: "u1",
      state: "OPEN",
    });
    const twice = linkIssueToSession(
      withIssues.epics,
      withIssues.quickSessions,
      { kind: "epic_sub_item", epicId: "ep-1", itemId: "sub-1" },
      { id: "gh-issue-2", number: 2, code: "#2", title: "B", url: "u2", state: "OPEN" }
    );
    const both = linkIssueToSession(twice.epics, twice.quickSessions, { kind: "quick", quickId: "quick-1" }, {
      id: "gh-issue-2",
      number: 2,
      code: "#2",
      title: "B",
      url: "u2",
      state: "OPEN",
    });
    expect(both.quickSessions[0]?.linkedIssues?.map((i) => i.number)).toEqual([1, 2]);
    expect(both.epics[0]?.items[0]?.linkedIssues?.map((i) => i.number)).toEqual([2]);
    const removed = unlinkIssueFromSession(both.epics, both.quickSessions, { kind: "quick", quickId: "quick-1" }, 1);
    expect(removed.quickSessions[0]?.linkedIssues?.map((i) => i.number)).toEqual([2]);
    expect(removed.quickSessions[0]?.issueNumber).toBe(2);

    const prLinked = linkPrToSession(removed.epics, removed.quickSessions, { kind: "quick", quickId: "quick-1" }, {
      ...pr(50),
      isDraft: false,
      reviewDecision: "",
    });
    const prUnlinked = unlinkPrFromSession(prLinked.epics, prLinked.quickSessions, { kind: "quick", quickId: "quick-1" }, 50);
    expect(prUnlinked.quickSessions[0]?.linkedPrs).toBeUndefined();
    expect(prUnlinked.quickSessions[0]?.suppressedAutoPrNumbers).toEqual([50]);
  });

  it("keeps an issue-start issue as the primary issue", () => {
    const fields = buildIssueStartLinkFields({
      issueNumber: 12,
      issueBody: "body",
      issueUrl: "https://github.com/o/r/issues/12",
      issueLabels: ["x"],
    });
    expect(fields.linkedIssues?.[0]?.linkSource).toBe("issue_start");
    expect(fields.issueNumber).toBe(12);
    expect(buildIssueStartLinkFields({ issueNumber: undefined, issueBody: undefined, issueUrl: undefined, issueLabels: undefined })).toEqual({});
  });
});

describe("save and restore", () => {
  it("restores arrays after a JSON round trip and migrates old single-field data", () => {
    let s = makeItem();
    s = withLinkedIssue(s, issue(5), "issue_start");
    s = withLinkedIssue(s, issue(6), "manual");
    s = withLinkedPr(s, pr(30, "MERGED"), "manual");
    s = withLinkedPr(s, pr(31), "auto");
    s = withoutLinkedIssue(s, 6);
    const saved = JSON.parse(JSON.stringify(s)) as EpicSubItem;
    const restored = parseSessionLinkFields(saved);
    expect(restored.linkedIssues?.map((i) => i.number)).toEqual([5]);
    expect(restored.linkedPrs?.map((p) => p.number)).toEqual([30, 31]);
    expect(restored.suppressedAutoIssueNumbers).toEqual([6]);
    expect(restored.issueNumber).toBe(5);
    expect(restored.linkedPr?.number).toBe(31);

    const oldSaved = JSON.parse(
      JSON.stringify({ issueNumber: 3, issueUrl: "u", issueState: "CLOSED", linkedPr: pr(8, "MERGED") })
    ) as EpicSubItem;
    const migrated = parseSessionLinkFields(oldSaved);
    expect(migrated.linkedIssues?.map((i) => i.number)).toEqual([3]);
    expect(migrated.linkedIssues?.[0]?.state).toBe("CLOSED");
    expect(migrated.linkedPrs?.map((p) => p.number)).toEqual([8]);
    expect(migrated.issueNumber).toBe(3);
    expect(migrated.linkedPr?.number).toBe(8);
  });

  it("drops invalid entries while restoring", () => {
    const restored = parseSessionLinkFields({
      linkedIssues: [issue(2), { number: -1 }, "x"] as never,
      linkedPrs: [{ number: "9" }, pr(4)] as never,
    });
    expect(restored.linkedIssues?.map((i) => i.number)).toEqual([2]);
    expect(restored.linkedPrs?.map((p) => p.number)).toEqual([4]);
  });

  it("carries the arrays when a quick session is bundled into an Epic", () => {
    let quick = makeQuick();
    quick = withLinkedIssue(quick, issue(5), "issue_start");
    quick = withLinkedPr(quick, pr(30), "manual");
    quick = withoutLinkedPr(withLinkedPr(quick, pr(31), "manual"), 31);
    const sub = buildBundledSubItem(quick, { newCode: "#9", repoName: "r", resolvedStage: "in_progress", nextRev: 1 });
    expect(sub.linkedIssues?.map((i) => i.number)).toEqual([5]);
    expect(sub.linkedPrs?.map((p) => p.number)).toEqual([30]);
    expect(sub.suppressedAutoPrNumbers).toEqual([31]);
  });
});

describe("additive sync", () => {
  const ctx = buildPrSyncContext({
    prsByBranch: {
      "feat/current": syncedPr(12, "OPEN", [100]),
      "feat/old": syncedPr(10, "MERGED", [100, 101]),
    },
    prsByBranchAll: {
      "feat/current": [syncedPr(12, "OPEN", [100])],
      "feat/old": [syncedPr(10, "MERGED", [100, 101]), syncedPr(11, "CLOSED")],
    },
    worktreeBranchHistory: { "/wt/sub-1": ["feat/old"], "/wt/quick-1": ["feat/old"] },
  });

  it("links PRs of past worktree branches and every closing issue, for epic items and quick sessions alike", () => {
    const epic = applyPrSyncToEpic(makeEpic([makeItem()]), ctx, new Map());
    const item = epic.items[0];
    const quick = applyPrSyncToQuickSession(makeQuick(), ctx, new Map());
    for (const s of [item, quick]) {
      expect(s?.linkedPrs?.map((p) => p.number).sort()).toEqual([10, 11, 12]);
      expect(s?.linkedIssues?.map((i) => i.number).sort()).toEqual([100, 101]);
      expect(s?.linkedIssues?.[0]?.url).toBe("https://github.com/o/r/issues/100");
      expect(s?.linkedPr?.number).toBe(12);
    }
  });

  it("does not use branch history for sessions on the current branch or without a dedicated worktree", () => {
    const current = makeQuick({ worktreeMode: "current_branch" });
    expect(resolveSessionSyncBranches(current, { "/wt/quick-1": ["feat/old"] })).toEqual(["feat/current"]);
    const noPath = makeQuick({ worktreePath: undefined });
    expect(resolveSessionSyncBranches(noPath, { "/wt/quick-1": ["feat/old"] })).toEqual(["feat/current"]);
    expect(collectSessionWorktreePaths([makeEpic([makeItem()])], [current, noPath])).toEqual(["/wt/sub-1"]);
    expect(
      resolveSessionSyncBranches(makeQuick({ liveBranch: "main" }), { "/wt/quick-1": ["master", "feat/old"] })
    ).toEqual(["feat/old"]);
  });

  it("never removes existing links and skips suppressed numbers", () => {
    let quick = makeQuick();
    quick = withLinkedPr(quick, pr(99, "OPEN"), "manual");
    quick = withLinkedIssue(quick, issue(77), "manual");
    quick = withoutLinkedPr(withLinkedPr(quick, pr(11), "manual"), 11);
    quick = withoutLinkedIssue(withLinkedIssue(quick, issue(101), "manual"), 101);
    const synced = applyPrSyncToQuickSession(quick, ctx, new Map());
    expect(synced.linkedPrs?.map((p) => p.number).sort()).toEqual([10, 12, 99]);
    expect(synced.linkedIssues?.map((i) => i.number).sort()).toEqual([100, 77]);
    expect(synced.linkedPrs?.find((p) => p.number === 99)?.linkSource).toBe("manual");
  });

  it("refreshes the state of an already linked PR without changing its source", () => {
    const quick = withLinkedPr(makeQuick(), pr(12, "OPEN"), "manual");
    const merged = buildPrSyncContext({
      prsByBranch: { "feat/current": syncedPr(12, "MERGED") },
    });
    const synced = applyPrSyncToQuickSession(quick, merged, new Map());
    expect(synced.linkedPrs?.[0]?.state).toBe("MERGED");
    expect(synced.linkedPrs?.[0]?.linkSource).toBe("manual");
  });
});

describe("completion from linked PRs", () => {
  it("completes only when all PRs are merged or closed and at least one is merged", () => {
    expect(isPrLinkCompletion([pr(1, "MERGED")])).toBe(true);
    expect(isPrLinkCompletion([pr(1, "MERGED"), pr(2, "CLOSED")])).toBe(true);
    expect(isPrLinkCompletion([pr(1, "MERGED"), pr(2, "OPEN")])).toBe(false);
    expect(isPrLinkCompletion([pr(1, "CLOSED")])).toBe(false);
    expect(isPrLinkCompletion([])).toBe(false);
  });

  it("resolves the stage through the status logic for epic items and quick sessions", () => {
    const open = withLinkedPr(withLinkedPr(makeItem(), pr(1, "MERGED")), pr(2, "OPEN"));
    expect(resolveSubItemStage(open)).not.toBe("done");
    const settled = withLinkedPr(open, pr(2, "CLOSED"));
    expect(resolveSubItemStage(settled)).toBe("done");
    const quickSettled = withLinkedPr(withLinkedPr(makeQuick(), pr(1, "MERGED")), pr(2, "CLOSED"));
    expect(resolveQuickSessionStage(quickSettled)).toBe("done");
    expect(resolveQuickSessionStage(withLinkedPr(makeQuick(), pr(3, "CLOSED")))).not.toBe("done");
  });

  it("moves the session to done when sync sees every linked PR settled", () => {
    const epic = applyPrSyncToEpic(
      makeEpic([withLinkedPr(makeItem(), pr(11, "OPEN"), "manual")]),
      buildPrSyncContext({
        prsByBranch: { "feat/current": syncedPr(12, "MERGED") },
        prsByBranchAll: { "feat/current": [syncedPr(12, "MERGED"), syncedPr(11, "CLOSED")] },
      }),
      new Map()
    );
    expect(epic.items[0]?.stage).toBe("done");
    const stillOpen = applyPrSyncToQuickSession(
      withLinkedPr(makeQuick(), pr(11, "OPEN"), "manual"),
      buildPrSyncContext({ prsByBranch: { "feat/current": syncedPr(12, "MERGED") } }),
      new Map()
    );
    expect(stillOpen.stage).not.toBe("done");
    expect(stillOpen.status).not.toBe("done");
  });
});

describe("detail and issue sync keep the arrays as the source of truth", () => {
  const prDetail = (number: number, state: string) => ({
    number,
    url: `https://github.com/o/r/pull/${number}`,
    state,
    isDraft: false,
    reviewDecision: "APPROVED",
  });

  it("applies a merged PR detail to only that PR and settles through the status logic", () => {
    const item = withLinkedPr(withLinkedPr(makeItem(), pr(1, "OPEN"), "manual"), pr(2, "OPEN"), "manual");
    const quick = withLinkedPr(withLinkedPr(makeQuick(), pr(1, "OPEN"), "manual"), pr(2, "OPEN"), "manual");
    const first = applyPrDetailToSessions([makeEpic([item])], [quick], {
      ...prDetail(1, "MERGED"),
    } as never);
    const firstItem = first.epics[0]?.items[0];
    expect(firstItem?.linkedPrs?.map((p) => `${p.number}:${p.state}`)).toEqual(["1:MERGED", "2:OPEN"]);
    expect(firstItem?.linkedPrs?.[0]?.linkSource).toBe("manual");
    expect(firstItem?.linkedPrs?.[0]?.reviewDecision).toBe("APPROVED");
    expect(resolveSubItemStage(firstItem!)).not.toBe("done");
    expect(first.quickSessions[0]?.status).not.toBe("done");

    const second = applyPrDetailToSessions(first.epics, first.quickSessions, { ...prDetail(2, "CLOSED") } as never);
    expect(second.epics[0]?.items[0]?.linkedPrs?.map((p) => p.state)).toEqual(["MERGED", "CLOSED"]);
    expect(second.epics[0]?.items[0]?.linkedPr?.state).toBe("MERGED");
    expect(second.epics[0]?.items[0]?.stage).toBe("done");
    expect(second.epics[0]?.items[0]?.health).toBe("merged_unreleased");
    expect(second.quickSessions[0]?.stage).toBe("done");
    expect(second.quickSessions[0]?.status).toBe("done");
  });

  it("applies an issue detail to the matching linked issue only", () => {
    const quick = withLinkedIssue(withLinkedIssue(makeQuick(), issue(1), "issue_start"), issue(2), "manual");
    const res = applyIssueDetailToSessions([], [quick], {
      number: 2,
      state: "CLOSED",
      body: "new body",
      labels: [{ name: "bug", color: "" }],
    } as never);
    const updated = res.quickSessions[0];
    expect(updated?.linkedIssues?.map((i) => `${i.number}:${i.state}`)).toEqual(["1:OPEN", "2:CLOSED"]);
    expect(updated?.linkedIssues?.[1]?.labels).toEqual(["bug"]);
    expect(updated?.stage).not.toBe("done");
  });

  it("does not finish a session when only one of several linked issues closes in sync", () => {
    const quick = withLinkedIssue(withLinkedIssue(makeQuick(), issue(1), "issue_start"), issue(2), "manual");
    const closeTwo = syncLinkedIssuesInQuickSessions([quick], [
      { number: 2, id: "gh-issue-2", code: "#2", state: "CLOSED", title: "two" },
    ]);
    expect(closeTwo[0]?.linkedIssues?.map((i) => `${i.number}:${i.state}`)).toEqual(["1:OPEN", "2:CLOSED"]);
    expect(closeTwo[0]?.stage).not.toBe("done");
    expect(closeTwo[0]?.status).not.toBe("done");
    const closeBoth = syncLinkedIssuesInQuickSessions(closeTwo, [
      { number: 1, id: "gh-issue-1", code: "#1", state: "CLOSED", title: "one" },
    ]);
    expect(closeBoth[0]?.stage).toBe("done");
    expect(closeBoth[0]?.status).toBe("done");
  });

  it("lets linked PRs decide completion when present, falling back to issues only without a PR", () => {
    const withOpenPr = withLinkedPr(withLinkedIssue(makeQuick(), issue(1, "CLOSED"), "manual"), pr(5, "OPEN"));
    expect(resolveQuickSessionStage(withOpenPr)).not.toBe("done");
    const issueOnly = withLinkedIssue(makeQuick(), issue(1, "CLOSED"), "manual");
    expect(resolveQuickSessionStage(issueOnly)).toBe("done");
    const epicWithOne = mergeGitHubItemsIntoEpic(
      makeEpic([withLinkedIssue(makeItem({ id: "gh-issue-2" }), issue(2), "issue_start")]),
      {
        syncedPrs: [],
        syncedIssues: [{ number: 2, id: "gh-issue-2", code: "#2", state: "CLOSED", title: "two" }],
        repoName: "r",
        defaultWorkerAgent: "claude_code",
        defaultWorkerModelId: "m",
        defaultWorkerEffort: "medium",
      }
    );
    expect(epicWithOne.items[0]?.linkedIssues?.[0]?.state).toBe("CLOSED");
    expect(epicWithOne.items[0]?.stage).toBe("done");
  });
});
