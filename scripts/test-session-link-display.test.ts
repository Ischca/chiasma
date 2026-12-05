import { describe, expect, it } from "bun:test";
import { mergeGitHubItemsIntoEpic, syncLinkedIssuesInQuickSessions } from "../src/lib/harnessHelpers";
import { findLinkedIssueLocations } from "../src/lib/githubIssues";
import { collectSessionLinkCandidates, findLinkedPrLocations } from "../src/lib/githubPullRequests";
import {
  buildIssueSessionIndex,
  buildPrSessionIndex,
  formatSessionRefLabel,
  listSessionLinkBadges,
  prTone,
  summarizeSessionLinkBadges,
  summarizeSessionRefs,
} from "../src/lib/sessionLinkDisplay";
import { withLinkedIssue, withLinkedPr } from "../src/lib/sessionLinks";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

function makeItem(id: string, overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id,
    prOrIssueCode: "#1",
    title: `Item ${id}`,
    repo: "chiasma",
    stage: "in_progress",
    stateSummary: "",
    nextActionText: "",
    health: "running_in_worktree",
    worktreeBranch: `feat/${id}`,
    worktreePath: `/wt/${id}`,
    worktreeMode: "worktree",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

function makeQuick(id: string, overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id,
    title: `Quick ${id}`,
    agent: "codex",
    status: "idle",
    stage: "in_progress",
    worktreeBranch: `feat/${id}`,
    worktreePath: `/wt/${id}`,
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

const issue = (n: number, state = "OPEN") => ({ number: n, url: `https://x/i/${n}`, state });
const pr = (n: number, state = "OPEN", isDraft = false) => ({
  number: n,
  url: `https://x/p/${n}`,
  state,
  isDraft,
});

function link<T extends Parameters<typeof withLinkedIssue>[0]>(s: T): T {
  return withLinkedPr(
    withLinkedPr(withLinkedIssue(withLinkedIssue(s, issue(1)), issue(2, "CLOSED")), pr(10)),
    pr(11, "MERGED")
  );
}

describe("session link badges", () => {
  it("orders primary issue, primary PR, then the rest; epic child and quick session agree", () => {
    const sub = link(makeItem("s1"));
    const quick = link(makeQuick("q1"));
    const subBadges = listSessionLinkBadges(sub).map((b) => `${b.kind}:${b.number}:${b.tone}`);
    const quickBadges = listSessionLinkBadges(quick).map((b) => `${b.kind}:${b.number}:${b.tone}`);
    expect(subBadges).toEqual(["issue:1:open", "pr:10:open", "issue:2:closed", "pr:11:merged"]);
    expect(quickBadges).toEqual(subBadges);
  });

  it("collapses extra badges into an overflow count without growing", () => {
    const summary = summarizeSessionLinkBadges(link(makeQuick("q1")), 2);
    expect(summary.shown.map((b) => b.label)).toEqual(["#1", "PR #10"]);
    expect(summary.overflow).toBe(2);
    expect(summary.total).toBe(4);
    expect(summarizeSessionLinkBadges(makeQuick("q2"), 2)).toEqual({ shown: [], overflow: 0, total: 0 });
    expect(summarizeSessionLinkBadges(link(makeQuick("q1")), 0).overflow).toBe(4);
  });

  it("marks only the first of each kind as primary", () => {
    const badges = listSessionLinkBadges(link(makeItem("s1")));
    expect(badges.filter((b) => b.primary).map((b) => b.label)).toEqual(["#1", "PR #10"]);
  });

  it("derives PR tone from state and draft", () => {
    expect(prTone({ state: "OPEN", isDraft: true })).toBe("draft");
    expect(prTone({ state: "merged", isDraft: false })).toBe("merged");
    expect(prTone({ state: "CLOSED", isDraft: false })).toBe("closed");
  });
});

describe("session reverse index and locations", () => {
  const sub1 = link(makeItem("s1"));
  const sub2 = withLinkedIssue(makeItem("s2"), issue(1));
  const quick = withLinkedPr(makeQuick("q1"), pr(10));
  const epics = [makeEpic([sub1, sub2])];

  it("indexes epic children and quick sessions together", () => {
    const issues = buildIssueSessionIndex(epics, [quick]);
    expect(issues.get(1)?.map((r) => r.target)).toEqual([
      { kind: "epic_sub_item", epicId: "ep-1", itemId: "s1" },
      { kind: "epic_sub_item", epicId: "ep-1", itemId: "s2" },
    ]);
    const prs = buildPrSessionIndex(epics, [quick]);
    expect(prs.get(10)?.map((r) => r.target)).toEqual([
      { kind: "epic_sub_item", epicId: "ep-1", itemId: "s1" },
      { kind: "quick", quickId: "q1" },
    ]);
    expect(prs.get(999)).toBeUndefined();
  });

  it("summarizes refs and formats labels", () => {
    const refs = buildPrSessionIndex(epics, [quick]).get(10) ?? [];
    expect(summarizeSessionRefs(refs, 1).overflow).toBe(1);
    expect(formatSessionRefLabel(refs[0]!)).toBe("Epic / Item s1");
    expect(formatSessionRefLabel(refs[1]!)).toBe("Quick / Quick q1");
  });

  it("returns every linked session in one epic, not just the first", () => {
    const locs = findLinkedIssueLocations(epics, [], 1);
    expect(locs.epicMatches.map((m) => m.itemId)).toEqual(["s1", "s2"]);
    expect(locs.epicMatches.every((m) => m.linked)).toBe(true);
    const prLocs = findLinkedPrLocations(epics, [quick], 10);
    expect(prLocs.epicMatches.map((m) => m.itemId)).toEqual(["s1"]);
    expect(prLocs.quickMatches).toEqual([{ quickId: "q1", title: "Quick q1", linked: true }]);
  });

  it("flags branch-only PR matches as not linked", () => {
    const locs = findLinkedPrLocations([makeEpic([makeItem("s3")])], [], 50, "feat/s3");
    expect(locs.epicMatches).toEqual([
      { epicId: "ep-1", epicName: "Epic", itemId: "s3", itemTitle: "Item s3", linked: false },
    ]);
  });

  it("marks sessions that already have the issue or PR as already linked", () => {
    const byIssue = collectSessionLinkCandidates(epics, [quick], { issueNumber: 1 });
    expect(byIssue.filter((c) => c.alreadyLinked).map((c) => c.label)).toEqual([
      "Epic / Item s1",
      "Epic / Item s2",
    ]);
    const byPr = collectSessionLinkCandidates(epics, [quick], { prNumber: 10 });
    expect(byPr.filter((c) => c.alreadyLinked).map((c) => c.label)).toEqual([
      "Epic / Item s1",
      "Quick / Quick q1",
    ]);
  });
});

describe("issue sync treats epic children and quick sessions alike", () => {
  const synced = [
    { number: 1, title: "Issue one", state: "OPEN", url: "https://x/i/1" },
    { number: 2, title: "Issue two", state: "CLOSED", url: "https://x/i/2" },
  ];

  it("refreshes every linked issue of a quick session, not just the first match", () => {
    const quick = withLinkedIssue(withLinkedIssue(makeQuick("q1"), issue(1)), issue(2));
    const [out] = syncLinkedIssuesInQuickSessions([quick], synced);
    expect(out?.linkedIssues?.map((i) => `${i.number}:${i.state}`)).toEqual(["1:OPEN", "2:CLOSED"]);
  });

  it("keeps the session title following only its primary issue", () => {
    const quick = withLinkedIssue(withLinkedIssue(makeQuick("q1"), issue(1)), issue(2));
    const [out] = syncLinkedIssuesInQuickSessions([quick], synced);
    expect(out?.title).toBe("Issue one");
    const sub = withLinkedIssue(withLinkedIssue(makeItem("s1"), issue(1)), issue(2));
    const merged = mergeGitHubItemsIntoEpic(makeEpic([sub]), {
      syncedPrs: [],
      syncedIssues: synced,
      repoName: "chiasma",
      defaultWorkerAgent: "claude_code",
      defaultWorkerModelId: "m",
      defaultWorkerEffort: "high",
    });
    expect(merged.items[0]?.title).toBe("Issue one");
    expect(merged.items[0]?.linkedIssues?.map((i) => i.state)).toEqual(["OPEN", "CLOSED"]);
  });
});
