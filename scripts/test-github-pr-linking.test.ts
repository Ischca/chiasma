import { describe, expect, it } from "bun:test";
import {
  applyIssueDetailToSessions,
  applyPrDetailToSessions,
  formatBranchDeleteNotice,
  isPrSelfAuthored,
  summarizePrMergeReadiness,
} from "../src/lib/githubActions";
import {
  formatClosedIssueStateLabel,
  linkIssueToSession,
  parseGitHubActionResponse,
  parseGitHubIssueDetailResponse,
  parseGitHubIssuesResponse,
  parseGitHubMetadataResponse,
  unlinkIssueFromSession,
} from "../src/lib/githubIssues";
import {
  applyLiveWorktreesToEpics,
  applyLiveWorktreesToQuickSessions,
  applyPrSyncToEpic,
  applyPrSyncToQuickSession,
  collectPrLinkCandidates,
  collectSessionBranches,
  collectSessionLinkCandidates,
  createCoalescedAsyncRunner,
  extractFileDiffFromUnifiedDiff,
  filterReviewerCandidates,
  findLinkedPrLocations,
  linkPrToSession,
  parseGitHubPrDetailResponse,
  parseGitHubPrDiffResponse,
  parseGitHubPrListResponse,
  parsePrsByBranchResponse,
  resolveSessionCurrentBranch,
  summarizeEpicGitHubLinks,
  unlinkPrFromSession,
} from "../src/lib/githubPullRequests";
import { parseLinkedPrInfo, parsePositiveNumberArray } from "../src/lib/workspaceGuards";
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

  it("parses issue stateReason, PR assignees/commits, and PR diff responses", () => {
    expect(formatClosedIssueStateLabel("OPEN", "")).toBe("Open");
    expect(formatClosedIssueStateLabel("CLOSED", "COMPLETED")).toBe("Closed（完了）");
    expect(formatClosedIssueStateLabel("CLOSED", "NOT_PLANNED")).toBe("Closed（対象外）");
    expect(formatClosedIssueStateLabel("CLOSED", "DUPLICATE")).toBe("Closed（重複）");
    expect(formatClosedIssueStateLabel("CLOSED", "")).toBe("Closed");

    const issueDetail = parseGitHubIssueDetailResponse({
      status: "ok",
      ghAvailable: true,
      issue: {
        number: 21,
        title: "Closed issue",
        body: "Done",
        state: "CLOSED",
        stateReason: "NOT_PLANNED",
        author: "Ischca",
        assignees: ["alice"],
        labels: [],
        comments: [],
      },
    });
    expect(issueDetail.issue?.stateReason).toBe("NOT_PLANNED");

    const prList = parseGitHubPrListResponse({
      status: "ok",
      ghAvailable: true,
      prs: [
        {
          number: 25,
          title: "PR with assignees",
          state: "OPEN",
          headRefName: "feat/x",
          baseRefName: "main",
          author: "Ischca",
          assignees: ["alice", "bob"],
          labels: [],
          isDraft: false,
          reviewDecision: "",
          updatedAt: "",
          url: "",
          additions: 1,
          deletions: 0,
          closingIssues: [],
        },
      ],
    });
    expect(prList.prs[0]?.assignees).toEqual(["alice", "bob"]);

    const prDetail = parseGitHubPrDetailResponse({
      status: "ok",
      ghAvailable: true,
      pr: {
        number: 25,
        title: "PR with commits",
        body: "",
        state: "OPEN",
        url: "https://github.com/Ischca/chiasma/pull/25",
        headRefName: "feat/x",
        baseRefName: "main",
        author: "Ischca",
        assignees: ["alice"],
        labels: [],
        isDraft: false,
        reviewDecision: "",
        mergeable: "MERGEABLE",
        createdAt: "",
        updatedAt: "",
        mergedAt: "",
        closingIssues: [],
        checks: [],
        comments: [],
        reviews: [],
        files: [{ path: "src/App.tsx", additions: 1, deletions: 0 }],
        commits: [
          {
            oid: "1234567890abcdef",
            messageHeadline: "feat: tab view",
            author: "Ischca",
            committedDate: "2026-12-03T01:00:00Z",
          },
        ],
      },
    });
    expect(prDetail.pr?.assignees).toEqual(["alice"]);
    expect(prDetail.pr?.commits).toHaveLength(1);
    expect(prDetail.pr?.commits[0]?.oid).toBe("1234567890abcdef");

    const diffResp = parseGitHubPrDiffResponse({
      status: "ok",
      ghAvailable: true,
      diff: [
        "diff --git a/src/a.ts b/src/a.ts",
        "--- a/src/a.ts",
        "+++ b/src/a.ts",
        "@@ -1,1 +1,1 @@",
        "-old",
        "+new",
        "diff --git a/src/b.ts b/src/b.ts",
        "--- a/src/b.ts",
        "+++ b/src/b.ts",
        "+added",
      ].join("\n"),
      truncated: true,
    });
    expect(diffResp.truncated).toBe(true);
    expect(extractFileDiffFromUnifiedDiff(diffResp.diff, "src/b.ts")).toContain("+added");
    expect(extractFileDiffFromUnifiedDiff(diffResp.diff, "src/a.ts")).not.toContain("+added");
    expect(extractFileDiffFromUnifiedDiff(diffResp.diff, "src/missing.ts")).toBe("");
  });

  it("parses private-repo imageUrlMap for issue and PR detail responses", () => {
    const orig = "https://github.com/user-attachments/assets/abc-123";
    const signed = "https://private-user-images.githubusercontent.com/1/abc-123.png?jwt=tok";

    const issueParsed = parseGitHubIssueDetailResponse({
      status: "ok",
      ghAvailable: true,
      issue: {
        number: 99,
        title: "Private repo issue",
        body: `![img](${orig})`,
        state: "OPEN",
        author: "Ischca",
        assignees: [],
        labels: [],
        comments: [],
      },
      imageUrlMap: { [orig]: signed },
    });
    expect(issueParsed.issue?.imageUrlMap).toEqual({ [orig]: signed });

    const prParsed = parseGitHubPrDetailResponse({
      status: "ok",
      ghAvailable: true,
      pr: {
        number: 99,
        title: "Private repo PR",
        body: `![img](${orig})`,
        state: "OPEN",
        url: "https://github.com/org/private-repo/pull/99",
        headRefName: "feat/x",
        baseRefName: "main",
        author: "Ischca",
        assignees: [],
        labels: [],
        isDraft: false,
        reviewDecision: "",
        mergeable: "MERGEABLE",
        createdAt: "",
        updatedAt: "",
        mergedAt: "",
        closingIssues: [],
        checks: [],
        comments: [],
        reviews: [],
        files: [],
        commits: [],
      },
      imageUrlMap: { [orig]: signed },
    });
    expect(prParsed.pr?.imageUrlMap).toEqual({ [orig]: signed });
  });

  it("unlinks PR from session, suppresses auto re-link on sync, and clears suppression on manual link", () => {
    const epic = makeBaseEpic();
    const quick = makeQuickSession();
    const prsByBranch = parsePrsByBranchResponse({
      "feat/session-1": {
        number: 15,
        title: "feat: PR",
        url: "https://github.com/Ischca/chiasma/pull/15",
        state: "OPEN",
        isDraft: false,
        reviewDecision: "",
        closingIssues: [],
      },
      "fix/quick-1": {
        number: 22,
        title: "fix: quick PR",
        url: "https://github.com/Ischca/chiasma/pull/22",
        state: "OPEN",
        isDraft: false,
        reviewDecision: "",
        closingIssues: [],
      },
    });

    // Initial sync links both
    const syncedEpic = applyPrSyncToEpic(epic, prsByBranch, new Map());
    const syncedQuick = applyPrSyncToQuickSession(quick, prsByBranch, new Map());
    expect(syncedEpic.items[0]?.linkedPr?.number).toBe(15);
    expect(syncedQuick.linkedPr?.number).toBe(22);

    // Unlink both -> records suppressedAutoPrNumbers
    const unlinked = unlinkPrFromSession(
      [syncedEpic],
      [syncedQuick],
      { kind: "epic_sub_item", epicId: "ep-1", itemId: "sub-1" }
    );
    const unlinkedBoth = unlinkPrFromSession(
      unlinked.epics,
      unlinked.quickSessions,
      { kind: "quick", quickId: "quick-1" }
    );
    expect(unlinkedBoth.epics[0]?.items[0]?.linkedPr).toBeUndefined();
    expect(unlinkedBoth.epics[0]?.items[0]?.suppressedAutoPrNumbers).toEqual([15]);
    expect(unlinkedBoth.quickSessions[0]?.linkedPr).toBeUndefined();
    expect(unlinkedBoth.quickSessions[0]?.suppressedAutoPrNumbers).toEqual([22]);

    // Persistence round-trip helper preserves suppressed numbers
    expect(parsePositiveNumberArray([15, 15, -1, "bad"])).toEqual([15]);
    expect(parsePositiveNumberArray([])).toBeUndefined();

    // Next sync must NOT re-link suppressed PRs
    const resyncedEpic = applyPrSyncToEpic(unlinkedBoth.epics[0]!, prsByBranch, new Map());
    const resyncedQuick = applyPrSyncToQuickSession(
      unlinkedBoth.quickSessions[0]!,
      prsByBranch,
      new Map()
    );
    expect(resyncedEpic.items[0]?.linkedPr).toBeUndefined();
    expect(resyncedQuick.linkedPr).toBeUndefined();

    // Manual re-link clears suppression
    const relinked = linkPrToSession([resyncedEpic], [resyncedQuick], {
      kind: "quick",
      quickId: "quick-1",
    }, {
      number: 22,
      url: "https://github.com/Ischca/chiasma/pull/22",
      state: "OPEN",
      isDraft: false,
      reviewDecision: "",
    });
    expect(relinked.quickSessions[0]?.linkedPr?.number).toBe(22);
    expect(relinked.quickSessions[0]?.suppressedAutoPrNumbers).toBeUndefined();
  });

  it("parses metadata, action results, sidebar fields, and filters reviewer candidates", () => {
    const metaRes = parseGitHubMetadataResponse({
      status: "ok",
      ghAvailable: true,
      owner: "Ischca",
      viewerLogin: "alice",
      assignees: ["alice", "bob", "carol"],
      labels: [{ name: "bug", color: "d73a4a", description: "Bug report" }],
      milestones: [{ number: 1, title: "v1.0", state: "open" }],
      projects: [{ id: "PVT_1", title: "Roadmap", number: 2 }],
      projectsScopeMissing: false,
    });
    expect(metaRes.viewerLogin).toBe("alice");
    expect(metaRes.labels[0]?.name).toBe("bug");
    expect(metaRes.milestones[0]?.title).toBe("v1.0");
    expect(metaRes.projects[0]?.id).toBe("PVT_1");

    const scopeMetaRes = parseGitHubMetadataResponse({
      status: "ok",
      ghAvailable: true,
      viewerLogin: "alice",
      assignees: ["alice"],
      labels: [],
      milestones: [],
      projects: [],
      projectsScopeMissing: true,
    });
    expect(scopeMetaRes.projectsScopeMissing).toBe(true);

    expect(parseGitHubActionResponse({ status: "ok" })).toEqual({ ok: true, ghAvailable: true });
    expect(parseGitHubActionResponse({ status: "error", error: "Permission denied" })).toEqual({
      ok: false,
      ghAvailable: true,
      error: "Permission denied",
    });

    expect(filterReviewerCandidates(["Alice", "bob", "Carol"], "alice", "CAROL")).toEqual(["bob"]);
    expect(filterReviewerCandidates(["alice", "bob"], undefined, "alice")).toEqual(["bob"]);

    const issueDetail = parseGitHubIssueDetailResponse({
      status: "ok",
      ghAvailable: true,
      issue: {
        number: 7,
        title: "Sidebar issue",
        body: "",
        state: "OPEN",
        stateReason: "",
        url: "https://github.com/Ischca/chiasma/issues/7",
        author: "alice",
        assignees: ["bob"],
        labels: [],
        milestone: { number: 1, title: "v1.0", state: "open" },
        projectItems: [{ itemId: "PVTI_1", projectId: "PVT_1", projectTitle: "Roadmap", projectNumber: 2 }],
        createdAt: "",
        updatedAt: "",
        comments: [],
      },
    });
    expect(issueDetail.issue?.milestone?.title).toBe("v1.0");
    expect(issueDetail.issue?.projectItems?.[0]?.itemId).toBe("PVTI_1");

    const prDetail = parseGitHubPrDetailResponse({
      status: "ok",
      ghAvailable: true,
      pr: {
        number: 18,
        title: "Sidebar PR",
        body: "",
        state: "OPEN",
        url: "https://github.com/Ischca/chiasma/pull/18",
        headRefName: "feat/x",
        baseRefName: "main",
        author: "alice",
        assignees: [],
        labels: [],
        reviewRequests: ["bob"],
        milestone: { number: 1, title: "v1.0", state: "open" },
        projectItems: [{ itemId: "PVTI_2", projectId: "PVT_1", projectTitle: "Roadmap", projectNumber: 2 }],
        isDraft: false,
        reviewDecision: "",
        mergeable: "MERGEABLE",
        createdAt: "",
        updatedAt: "",
        mergedAt: "",
        closingIssues: [],
        checks: [],
        comments: [],
        reviews: [],
        files: [],
        commits: [],
      },
    });
    expect(prDetail.pr?.reviewRequests).toEqual(["bob"]);
    expect(prDetail.pr?.milestone?.number).toBe(1);
    expect(prDetail.pr?.projectItems?.[0]?.projectTitle).toBe("Roadmap");
  });

  it("evaluates PR self-authorship, merge readiness, and syncs Issue/PR mutations to linked sessions", () => {
    expect(isPrSelfAuthored("Alice", "alice")).toBe(true);
    expect(isPrSelfAuthored("alice", "bob")).toBe(false);
    expect(isPrSelfAuthored(undefined, "alice")).toBe(false);

    const ready = summarizePrMergeReadiness({
      number: 10,
      title: "Ready PR",
      body: "",
      state: "OPEN",
      url: "",
      headRefName: "feat/a",
      baseRefName: "main",
      author: "alice",
      assignees: [],
      labels: [],
      isDraft: false,
      reviewDecision: "APPROVED",
      mergeable: "MERGEABLE",
      createdAt: "",
      updatedAt: "",
      mergedAt: "",
      closingIssues: [],
      checks: [{ name: "ci", status: "COMPLETED", conclusion: "SUCCESS", detailsUrl: "" }],
      comments: [],
      reviews: [],
      files: [],
      commits: [],
    });
    expect(ready.canMerge).toBe(true);
    expect(ready.mergeableTone).toBe("ok");
    expect(ready.checksTone).toBe("ok");

    const conflicting = summarizePrMergeReadiness({
      ...({
        number: 11,
        title: "Conflict PR",
        body: "",
        state: "OPEN",
        url: "",
        headRefName: "feat/b",
        baseRefName: "main",
        author: "alice",
        assignees: [],
        labels: [],
        isDraft: true,
        reviewDecision: "",
        mergeable: "CONFLICTING",
        createdAt: "",
        updatedAt: "",
        mergedAt: "",
        closingIssues: [],
        checks: [{ name: "ci", status: "COMPLETED", conclusion: "FAILURE", detailsUrl: "" }],
        comments: [],
        reviews: [],
        files: [],
        commits: [],
      }),
    });
    expect(conflicting.canMerge).toBe(false);
    expect(conflicting.mergeableTone).toBe("bad");
    expect(conflicting.checksTone).toBe("bad");

    const epic = makeBaseEpic();
    epic.items[0]!.issueNumber = 42;
    epic.items[0]!.linkedPr = {
      number: 10,
      url: "https://github.com/Ischca/chiasma/pull/10",
      state: "OPEN",
      isDraft: true,
      reviewDecision: "",
    };
    const quick: QuickStandaloneSession = {
      id: "quick-1",
      title: "Quick",
      worktreeBranch: "feat/a",
      worktreePath: "/tmp/wt",
      status: "done",
      stage: "in_review",
      provider: "codex",
      issueNumber: 42,
      linkedPr: {
        number: 10,
        url: "https://github.com/Ischca/chiasma/pull/10",
        state: "OPEN",
        isDraft: true,
        reviewDecision: "",
      },
    };

    const afterIssue = applyIssueDetailToSessions([epic], [quick], {
      number: 42,
      title: "Updated issue",
      body: "Updated body",
      state: "CLOSED",
      stateReason: "COMPLETED",
      url: "https://github.com/Ischca/chiasma/issues/42",
      author: "alice",
      assignees: [],
      labels: [{ name: "done", color: "0e8a16", description: "" }],
      createdAt: "",
      updatedAt: "",
      comments: [],
    });
    expect(afterIssue.changed).toBe(true);
    expect(afterIssue.epics[0]?.items[0]?.issueState).toBe("CLOSED");
    expect(afterIssue.quickSessions[0]?.issueState).toBe("CLOSED");
    expect(afterIssue.epics[0]?.items[0]?.issueLabels).toEqual(["done"]);

    const afterPr = applyPrDetailToSessions(afterIssue.epics, afterIssue.quickSessions, {
      number: 10,
      title: "Merged PR",
      body: "",
      state: "MERGED",
      url: "https://github.com/Ischca/chiasma/pull/10",
      headRefName: "feat/a",
      baseRefName: "main",
      author: "alice",
      assignees: [],
      labels: [],
      isDraft: false,
      reviewDecision: "APPROVED",
      mergeable: "MERGEABLE",
      createdAt: "",
      updatedAt: "",
      mergedAt: "2026-12-03T00:00:00Z",
      closingIssues: [],
      checks: [],
      comments: [],
      reviews: [],
      files: [],
      commits: [],
    });
    expect(afterPr.changed).toBe(true);
    expect(afterPr.epics[0]?.items[0]?.linkedPr?.state).toBe("MERGED");
    expect(afterPr.epics[0]?.items[0]?.stage).toBe("done");
    expect(afterPr.epics[0]?.items[0]?.health).toBe("merged_unreleased");
    expect(afterPr.quickSessions[0]?.linkedPr?.state).toBe("MERGED");
    expect(afterPr.quickSessions[0]?.stage).toBe("done");
  });

  it("parses isCrossRepository and branchDeleteStatus/Message and formats notices", () => {
    const forkPr = parseGitHubPrDetailResponse({
      status: "ok",
      ghAvailable: true,
      pr: {
        number: 55,
        title: "Fork PR",
        body: "",
        state: "OPEN",
        url: "https://github.com/Ischca/chiasma/pull/55",
        headRefName: "main",
        baseRefName: "main",
        author: "contributor",
        assignees: [],
        labels: [],
        isDraft: false,
        isCrossRepository: true,
        reviewDecision: "",
        mergeable: "MERGEABLE",
        createdAt: "",
        updatedAt: "",
        mergedAt: "",
        closingIssues: [],
        checks: [],
        comments: [],
        reviews: [],
        files: [],
        commits: [],
      },
    });
    expect(forkPr.pr?.isCrossRepository).toBe(true);

    const skippedRes = parseGitHubActionResponse({
      status: "ok",
      ghAvailable: true,
      branchDeleteStatus: "skipped_fork",
    });
    expect(skippedRes.branchDeleteStatus).toBe("skipped_fork");
    expect(formatBranchDeleteNotice(skippedRes.branchDeleteStatus)?.tone).toBe("warn");

    const failedRes = parseGitHubActionResponse({
      status: "ok",
      ghAvailable: true,
      branchDeleteStatus: "failed",
      branchDeleteMessage: "HTTP 403",
    });
    expect(failedRes.branchDeleteStatus).toBe("failed");
    expect(failedRes.branchDeleteMessage).toBe("HTTP 403");
    const failedNotice = formatBranchDeleteNotice(
      failedRes.branchDeleteStatus,
      failedRes.branchDeleteMessage
    );
    expect(failedNotice?.tone).toBe("error");
    expect(failedNotice?.text).not.toContain("HTTP 403");
    expect(failedNotice?.detail).toBe("HTTP 403");

    expect(formatBranchDeleteNotice("deleted")?.tone).toBe("info");
    expect(formatBranchDeleteNotice("already_gone")?.tone).toBe("info");
    expect(formatBranchDeleteNotice(undefined)).toBeNull();
  });

  it("tracks liveBranch without mutating worktreeBranch and respects manual vs auto linkSource", () => {
    const epic = makeBaseEpic();
    const quick: QuickStandaloneSession = {
      ...makeQuickSession(),
      worktreePath: "/tmp/wt-quick-1",
      worktreeBranch: "feat/initial-branch",
    };

    const liveWorktrees = [
      {
        branch: "feat/switched-branch",
        path: "/tmp/wt-quick-1",
        additions: 12,
        deletions: 3,
        modified_files: ["src/a.ts"],
      },
    ];
    const updatedQuicks = applyLiveWorktreesToQuickSessions([quick], liveWorktrees);
    expect(updatedQuicks[0]?.worktreeBranch).toBe("feat/initial-branch");
    expect(updatedQuicks[0]?.liveBranch).toBe("feat/switched-branch");
    expect(resolveSessionCurrentBranch(updatedQuicks[0]!)).toBe("feat/switched-branch");
    expect(collectSessionBranches([epic], updatedQuicks)).toEqual([
      "feat/session-1",
      "feat/switched-branch",
    ]);

    const prsByBranch = parsePrsByBranchResponse({
      "feat/switched-branch": {
        number: 201,
        title: "Switched PR",
        url: "https://github.com/Ischca/chiasma/pull/201",
        state: "OPEN",
        isDraft: false,
        reviewDecision: "",
        closingIssues: [99],
      },
      "feat/another-branch": {
        number: 202,
        title: "Another PR",
        url: "https://github.com/Ischca/chiasma/pull/202",
        state: "OPEN",
        isDraft: false,
        reviewDecision: "",
        closingIssues: [],
      },
    });

    // Auto-links to PR #201 on liveBranch
    const autoLinked = applyPrSyncToQuickSession(updatedQuicks[0]!, prsByBranch, new Map());
    expect(autoLinked.linkedPr?.number).toBe(201);
    expect(autoLinked.linkedPr?.linkSource).toBe("auto");
    expect(autoLinked.issueNumber).toBe(99);

    // Switching branch again adds the new branch's PR; the earlier auto link is never dropped
    const switchedAgain: QuickStandaloneSession = {
      ...autoLinked,
      liveBranch: "feat/another-branch",
    };
    const autoReplaced = applyPrSyncToQuickSession(switchedAgain, prsByBranch, new Map());
    expect(autoReplaced.linkedPrs?.map((p) => p.number)).toEqual([201, 202]);
    expect(autoReplaced.linkedPr?.number).toBe(201);
    expect(autoReplaced.linkedPrs?.every((p) => p.linkSource === "auto")).toBe(true);

    // Manual link is preserved even if liveBranch points to a different PR
    const manualRes = linkPrToSession([epic], [switchedAgain], { kind: "quick", quickId: "quick-1" }, {
      number: 300,
      url: "https://github.com/Ischca/chiasma/pull/300",
      state: "OPEN",
      isDraft: false,
      reviewDecision: "",
    });
    expect(manualRes.quickSessions[0]?.linkedPr?.linkSource).toBe("manual");
    const afterAutoSync = applyPrSyncToQuickSession(
      manualRes.quickSessions[0]!,
      prsByBranch,
      new Map()
    );
    expect(afterAutoSync.linkedPr?.number).toBe(300);
    expect(afterAutoSync.linkedPr?.linkSource).toBe("manual");

    // Unlinked (suppressed) PR is not re-linked by auto-sync
    const unlinkedRes = unlinkPrFromSession(
      manualRes.epics,
      manualRes.quickSessions,
      { kind: "quick", quickId: "quick-1" }
    );
    const afterUnlinkSync = applyPrSyncToQuickSession(
      { ...unlinkedRes.quickSessions[0]!, liveBranch: "feat/switched-branch" },
      {
        "feat/switched-branch": {
          number: 300,
          title: "Manual PR",
          url: "https://github.com/Ischca/chiasma/pull/300",
          state: "OPEN",
          isDraft: false,
          reviewDecision: "",
          closingIssues: [],
        },
      },
      new Map()
    );
    // Unlinking without a number removes the primary PR (#300); the suppressed number stays out
    expect(afterUnlinkSync.linkedPrs?.some((p) => p.number === 300)).toBe(false);
    expect(afterUnlinkSync.suppressedAutoPrNumbers).toEqual([300]);

    // Epic worktree matching by path also preserves worktreeBranch and sets liveBranch
    const epicWithPath: EpicGroup = {
      ...epic,
      items: [{ ...epic.items[0]!, worktreePath: "/tmp/wt-sub-1" }],
    };
    const syncedEpics = applyLiveWorktreesToEpics([epicWithPath], [
      {
        branch: "feat/sub-switched",
        path: "/tmp/wt-sub-1",
        additions: 1,
        deletions: 0,
        modified_files: [],
      },
    ]);
    expect(syncedEpics[0]?.items[0]?.worktreeBranch).toBe("feat/session-1");
    expect(syncedEpics[0]?.items[0]?.liveBranch).toBe("feat/sub-switched");
  });

  it("preserves linkSource in parseLinkedPrInfo and highlights issue candidates", () => {
    const parsedManual = parseLinkedPrInfo({
      number: 42,
      url: "https://github.com/Ischca/chiasma/pull/42",
      state: "OPEN",
      linkSource: "manual",
    });
    expect(parsedManual?.linkSource).toBe("manual");

    const parsedAuto = parseLinkedPrInfo({
      number: 43,
      url: "https://github.com/Ischca/chiasma/pull/43",
      state: "MERGED",
      linkSource: "auto",
    });
    expect(parsedAuto?.linkSource).toBe("auto");

    const parsedInvalid = parseLinkedPrInfo({
      number: 44,
      url: "https://github.com/Ischca/chiasma/pull/44",
      state: "OPEN",
      linkSource: "unknown",
    });
    expect(parsedInvalid?.linkSource).toBeUndefined();

    const epic = makeBaseEpic();
    const quick: QuickStandaloneSession = {
      ...makeQuickSession(),
      issueNumber: 55,
    };
    const candidates = collectSessionLinkCandidates([epic], [quick], { issueNumber: 55 });
    expect(candidates[0]?.target).toEqual({ kind: "quick", quickId: "quick-1" });
    expect(candidates[0]?.branchMatches).toBe(true);
  });

  it("coalesces rapid sync triggers and avoids overlapping executions", async () => {
    let activeCount = 0;
    let maxConcurrent = 0;
    let runCount = 0;
    let releaseFirst: (() => void) | undefined;

    const runner = createCoalescedAsyncRunner(async () => {
      runCount += 1;
      activeCount += 1;
      maxConcurrent = Math.max(maxConcurrent, activeCount);
      if (runCount === 1) {
        await new Promise<void>((resolve) => {
          releaseFirst = resolve;
        });
      }
      activeCount -= 1;
    }, 20);

    // Burst of 3 triggers coalesces into 1 run
    const p1 = runner.trigger();
    const p2 = runner.trigger();
    const p3 = runner.trigger();
    await new Promise((r) => setTimeout(r, 40));
    expect(runCount).toBe(1);
    expect(maxConcurrent).toBe(1);

    // Triggering while in-flight queues exactly 1 follow-up run
    const p4 = runner.trigger();
    const p5 = runner.trigger();
    releaseFirst?.();
    await Promise.all([p1, p2, p3, p4, p5]);

    expect(runCount).toBe(2);
    expect(maxConcurrent).toBe(1);
    runner.dispose();
  });
});
