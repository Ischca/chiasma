import { describe, expect, it } from "bun:test";
import {
  linkIssueToSession,
  parseGitHubIssuesResponse,
  unlinkIssueFromSession,
} from "../src/lib/githubIssues";
import {
  applyPrSyncToEpic,
  applyPrSyncToQuickSession,
  collectPrLinkCandidates,
  collectSessionBranches,
  findLinkedPrLocations,
  linkPrToSession,
  parseGitHubPrDetailResponse,
  parseGitHubPrListResponse,
  parsePrsByBranchResponse,
  summarizeEpicGitHubLinks,
} from "../src/lib/githubPullRequests";
import { parseLinkedPrInfo } from "../src/lib/workspaceGuards";
import type { EpicGroup, QuickStandaloneSession } from "../src/types/kanban";

function makeBaseEpic(): EpicGroup {
  return {
    id: "ep-1",
    name: "PR Linking Epic",
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
    items: [
      {
        id: "sub-1",
        prOrIssueCode: "#1",
        title: "Implement feature",
        repo: "chiasma",
        stage: "in_progress",
        stateSummary: "",
        nextActionText: "",
        health: "running_in_worktree",
        worktreeBranch: "feat/session-1",
        additions: 0,
        deletions: 0,
        assignedAgent: "claude_code",
        pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
      },
    ],
    artifacts: [],
    changes: [
      {
        id: "chg-sub-1",
        title: "Implement feature",
        repoAndPr: "chiasma (feat/session-1)",
        sessionId: "sub-1",
        ciStatus: "passed",
      },
    ],
  };
}

function makeQuickSession(): QuickStandaloneSession {
  return {
    id: "quick-1",
    title: "Quick fix",
    agent: "codex",
    status: "idle",
    stage: "in_progress",
    worktreeBranch: "fix/quick-1",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
  };
}

describe("Session PR & Issue linking helpers", () => {
  it("collects session branches and syncs prsByBranch, merged stage, and closingIssues", () => {
    const epic = makeBaseEpic();
    const quick = makeQuickSession();
    expect(collectSessionBranches([epic], [quick])).toEqual([
      "feat/session-1",
      "fix/quick-1",
    ]);

    const prsByBranch = parsePrsByBranchResponse({
      "feat/session-1": {
        number: 15,
        title: "Implement feature",
        url: "https://github.com/Ischca/chiasma/pull/15",
        state: "MERGED",
        isDraft: false,
        reviewDecision: "APPROVED",
        closingIssues: [42],
      },
      "fix/quick-1": {
        number: 16,
        title: "Quick fix",
        url: "https://github.com/Ischca/chiasma/pull/16",
        state: "OPEN",
        isDraft: true,
        reviewDecision: "",
        closingIssues: [77],
      },
    });

    const syncedIssuesMap = new Map([
      [
        42,
        {
          number: 42,
          code: "#42",
          title: "Spec 42",
          body: "Full body 42",
          url: "https://github.com/Ischca/chiasma/issues/42",
          labels: ["feat"],
          state: "CLOSED",
        },
      ],
    ]);

    const updatedEpic = applyPrSyncToEpic(epic, prsByBranch, syncedIssuesMap);
    const sub = updatedEpic.items[0];
    expect(sub?.linkedPr?.number).toBe(15);
    expect(sub?.linkedPr?.state).toBe("MERGED");
    expect(sub?.stage).toBe("done");
    expect(sub?.health).toBe("merged_unreleased");
    expect(sub?.issueNumber).toBe(42);
    expect(sub?.issueBody).toBe("Full body 42");
    expect(updatedEpic.changes[0]?.prNumber).toBe(15);
    expect(updatedEpic.changes[0]?.prUrl).toBe("https://github.com/Ischca/chiasma/pull/15");

    const updatedQuick = applyPrSyncToQuickSession(quick, prsByBranch, syncedIssuesMap);
    expect(updatedQuick.linkedPr?.number).toBe(16);
    expect(updatedQuick.linkedPr?.isDraft).toBe(true);
    expect(updatedQuick.stage).toBe("in_progress");
    expect(updatedQuick.issueNumber).toBe(77);
  });

  it("links and unlinks issues on sessions and warns on duplicate issue usage", () => {
    const epic = makeBaseEpic();
    const quick = makeQuickSession();
    const issue12 = {
      number: 12,
      code: "#12",
      title: "Issue 12",
      body: "Body 12",
      url: "https://github.com/Ischca/chiasma/issues/12",
      labels: ["bug"],
      state: "OPEN",
    };

    const first = linkIssueToSession(
      [epic],
      [quick],
      { kind: "epic_sub_item", epicId: "ep-1", itemId: "sub-1" },
      issue12
    );
    expect(first.duplicateWarning).toBeUndefined();
    expect(first.epics[0]?.items[0]?.issueNumber).toBe(12);
    expect(first.epics[0]?.items[0]?.prOrIssueCode).toBe("#12");

    const dup = linkIssueToSession(
      first.epics,
      first.quickSessions,
      { kind: "quick", quickId: "quick-1" },
      issue12
    );
    expect(dup.duplicateWarning).toContain("#12");
    expect(dup.quickSessions[0]?.issueNumber).toBe(12);

    const unlinked = unlinkIssueFromSession(dup.epics, dup.quickSessions, {
      kind: "epic_sub_item",
      epicId: "ep-1",
      itemId: "sub-1",
    });
    expect(unlinked.epics[0]?.items[0]?.issueNumber).toBeUndefined();
    expect(unlinked.epics[0]?.items[0]?.issueBody).toBeUndefined();
    expect(unlinked.quickSessions[0]?.issueNumber).toBe(12);
  });

  it("round-trips linkedPr safely through parseLinkedPrInfo", () => {
    const restored = parseLinkedPrInfo({
      number: 15,
      url: "https://github.com/Ischca/chiasma/pull/15",
      state: "MERGED",
      isDraft: false,
      reviewDecision: "APPROVED",
    });
    expect(restored).toEqual({
      number: 15,
      url: "https://github.com/Ischca/chiasma/pull/15",
      state: "MERGED",
      isDraft: false,
      reviewDecision: "APPROVED",
    });
    expect(parseLinkedPrInfo({ number: 0, url: "" })).toBeUndefined();
    expect(parseLinkedPrInfo(null)).toBeUndefined();
  });

  it("summarizes Epic PR and Issue counts across open/merged/closed states", () => {
    const epic = makeBaseEpic();
    epic.items.push({
      id: "sub-2",
      prOrIssueCode: "#20",
      issueNumber: 20,
      issueState: "OPEN",
      linkedPr: { number: 30, url: "https://github.com/Ischca/chiasma/pull/30", state: "OPEN" },
      title: "Second session",
      repo: "chiasma",
      stage: "in_review",
      stateSummary: "",
      nextActionText: "",
      health: "ready_for_review",
      worktreeBranch: "feat/session-2",
      additions: 0,
      deletions: 0,
      assignedAgent: "codex",
      pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    });
    if (epic.items[0]) {
      epic.items[0].issueNumber = 10;
      epic.items[0].issueState = "CLOSED";
      epic.items[0].linkedPr = {
        number: 15,
        url: "https://github.com/Ischca/chiasma/pull/15",
        state: "MERGED",
      };
    }

    const summary = summarizeEpicGitHubLinks(epic);
    expect(summary).toEqual({
      totalSessions: 2,
      issueCount: 2,
      issueOpenCount: 1,
      issueClosedCount: 1,
      prCount: 2,
      prOpenCount: 1,
      prMergedCount: 1,
      prClosedCount: 0,
    });
  });

  it("parses PR list/detail responses, locates linked sessions, and links PR to session", () => {
    const listParsed = parseGitHubPrListResponse({
      status: "ok",
      ghAvailable: true,
      prs: [
        {
          number: 15,
          title: "feat(github): PR viewer",
          state: "OPEN",
          headRefName: "feat/session-1",
          baseRefName: "main",
          author: "Ischca",
          labels: [{ name: "ui", color: "0e8a16" }],
          isDraft: false,
          reviewDecision: "APPROVED",
          updatedAt: "2026-12-01T12:00:00Z",
          url: "https://github.com/Ischca/chiasma/pull/15",
          additions: 120,
          deletions: 10,
          closingIssues: [12],
        },
      ],
    });
    expect(listParsed.ghAvailable).toBe(true);
    expect(listParsed.prs).toHaveLength(1);
    expect(listParsed.prs[0]?.closingIssues).toEqual([12]);

    const detailParsed = parseGitHubPrDetailResponse({
      status: "ok",
      ghAvailable: true,
      pr: {
        number: 15,
        title: "feat(github): PR viewer",
        body: "PR spec",
        state: "OPEN",
        url: "https://github.com/Ischca/chiasma/pull/15",
        headRefName: "feat/session-1",
        baseRefName: "main",
        author: "Ischca",
        labels: [{ name: "ui", color: "0e8a16" }],
        isDraft: false,
        reviewDecision: "APPROVED",
        mergeable: "MERGEABLE",
        createdAt: "2026-12-01T10:00:00Z",
        updatedAt: "2026-12-01T12:00:00Z",
        mergedAt: "",
        closingIssues: [12],
        checks: [{ name: "ci", status: "COMPLETED", conclusion: "SUCCESS", detailsUrl: "" }],
        comments: [{ id: "c1", author: "alice", body: "LGTM", createdAt: "2026-12-01T11:00:00Z" }],
        reviews: [{ author: "bob", body: "ok", state: "APPROVED", submittedAt: "2026-12-01T11:30:00Z" }],
        files: [{ path: "src/App.tsx", additions: 5, deletions: 1 }],
      },
    });
    expect(detailParsed.pr?.files).toHaveLength(1);
    expect(detailParsed.pr?.checks[0]?.conclusion).toBe("SUCCESS");

    const epic = makeBaseEpic();
    const quick = makeQuickSession();
    const locs = findLinkedPrLocations([epic], [quick], 15, "feat/session-1");
    expect(locs.epicMatches).toHaveLength(1);
    expect(locs.epicMatches[0]?.itemId).toBe("sub-1");

    const candidates = collectPrLinkCandidates([epic], [quick], "fix/quick-1");
    expect(candidates[0]?.branchMatches).toBe(true);
    expect(candidates[0]?.target).toEqual({ kind: "quick", quickId: "quick-1" });

    const linked = linkPrToSession(
      [epic],
      [quick],
      { kind: "quick", quickId: "quick-1" },
      detailParsed.pr!
    );
    expect(linked.quickSessions[0]?.linkedPr?.number).toBe(15);
  });

  it("parses GitHub issue counts and error responses", () => {
    const okParsed = parseGitHubIssuesResponse({
      status: "ok",
      ghAvailable: true,
      issues: [{ number: 14, code: "#14", title: "Fix issue list", labels: [] }],
      counts: { open: 1, closed: 6 },
    });
    expect(okParsed.ghAvailable).toBe(true);
    expect(okParsed.error).toBeUndefined();
    expect(okParsed.counts).toEqual({ open: 1, closed: 6 });
    expect(okParsed.issues).toHaveLength(1);

    const errParsed = parseGitHubIssuesResponse({
      status: "error",
      ghAvailable: true,
      issues: [],
      error: "gh issue list の出力が上限 (512KB) を超えて切り詰められました",
    });
    expect(errParsed.ghAvailable).toBe(true);
    expect(errParsed.issues).toHaveLength(0);
    expect(errParsed.error).toContain("512KB");
  });
});
