import { describe, expect, it } from "bun:test";
import {
  assignIssueToEpic,
  buildNewSessionIssueFields,
  collectLinkedIssueNumbers,
  enrichFirstTurnPromptWithIssue,
  findLinkedIssueLocations,
  parseGitHubIssueDetailResponse,
  parseGitHubIssuesResponse,
  resolveLinkedIssueNumberForPr,
  resolveSessionFirstTurnIssue,
} from "../src/lib/githubIssues";
import {
  buildSyncedIssueSubItem,
  mergeGitHubItemsIntoEpic,
  syncLinkedIssuesInQuickSessions,
} from "../src/lib/harnessHelpers";
import { buildBundledSubItem } from "../src/lib/epicBoardHelpers";
import type { EpicGroup, QuickStandaloneSession } from "../src/types/kanban";

describe("GitHub Issue integration helpers", () => {
  it("parses /api/github/issues payloads safely", () => {
    const parsed = parseGitHubIssuesResponse({
      ghAvailable: true,
      issues: [
        {
          number: 12,
          code: "#12",
          title: "Issue picker",
          body: "Add picker and Fixes #N",
          url: "https://github.com/Ischca/chiasma/issues/12",
          labels: ["enhancement"],
        },
        { number: 0, title: "invalid" },
      ],
    });
    expect(parsed.ghAvailable).toBe(true);
    expect(parsed.issues).toHaveLength(1);
    expect(parsed.issues[0]?.number).toBe(12);
    expect(parsed.issues[0]?.labels).toEqual(["enhancement"]);
  });

  it("enriches only the first turn prompt with Issue context", () => {
    const issue = {
      number: 12,
      title: "Add Issue picker",
      body: "Acceptance criteria here",
      url: "https://github.com/Ischca/chiasma/issues/12",
    };
    const first = enrichFirstTurnPromptWithIssue("実装して", issue, false);
    expect(first).toContain("[GitHub Issue #12: Add Issue picker]");
    expect(first).toContain("Acceptance criteria here");
    expect(first).toContain("ユーザー指示:\n実装して");

    const second = enrichFirstTurnPromptWithIssue("続けて", issue, true);
    expect(second).toBe("続けて");

    const idempotent = enrichFirstTurnPromptWithIssue(first, issue, false);
    expect(idempotent).toBe(first);
  });

  it("initializes synced todo Issue cards as ready_for_review without green running dot", () => {
    const card = buildSyncedIssueSubItem(
      {
        id: "gh-issue-12",
        number: 12,
        code: "#12",
        title: "Issue picker",
        body: "Full spec",
        url: "https://github.com/Ischca/chiasma/issues/12",
        labels: ["enhancement"],
        branch: "feat/issue-12",
      },
      "gh-issue-12",
      12,
      {
        indexFallback: 1,
        repoName: "chiasma",
        defaultWorkerAgent: "claude_code",
        defaultWorkerModelId: "claude-opus-5-5",
        defaultWorkerEffort: "high",
      }
    );
    expect(card.health).toBe("ready_for_review");
    expect(card.stage).toBe("todo");
    expect(card.issueNumber).toBe(12);
    expect(card.issueBody).toBe("Full spec");
    expect(card.worktreeBranch).toBe("feat/issue-12");
  });

  it("assigns issues to an epic without duplicates and updates only linked issues on sync", () => {
    const epicA: EpicGroup = {
      id: "ep-a",
      name: "Epic A",
      epicBranch: "main",
      executedCommandsCount: 0,
      lastCommandPreview: "",
      mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
      items: [],
      artifacts: [],
      changes: [],
    };
    const epicB: EpicGroup = {
      id: "ep-b",
      name: "Epic B",
      epicBranch: "main",
      executedCommandsCount: 0,
      lastCommandPreview: "",
      mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
      items: [],
      artifacts: [],
      changes: [],
    };
    const issue12 = {
      number: 12,
      code: "#12",
      title: "Initial title",
      body: "Initial body",
      url: "https://github.com/Ischca/chiasma/issues/12",
      labels: ["bug"],
    };

    const firstAssign = assignIssueToEpic([epicA, epicB], "ep-a", issue12, {
      repoName: "chiasma",
    });
    expect(firstAssign.alreadyExisted).toBe(false);
    expect(firstAssign.assignedEpicId).toBe("ep-a");
    expect(firstAssign.item.stage).toBe("todo");
    expect(firstAssign.item.worktreeBranch).toBe("feat/issue-12");

    // Duplicate assignment into another epic returns existing location without creating a duplicate
    const dupAssign = assignIssueToEpic(firstAssign.epics, "ep-b", issue12, {
      repoName: "chiasma",
    });
    expect(dupAssign.alreadyExisted).toBe(true);
    expect(dupAssign.assignedEpicId).toBe("ep-a");
    expect(dupAssign.epics[0]?.items).toHaveLength(1);
    expect(dupAssign.epics[1]?.items).toHaveLength(0);

    // Sync updates linked issue metadata & moves closed issue to done, ignoring unlinked issues (#99)
    const syncedEpicA = mergeGitHubItemsIntoEpic(firstAssign.epics[0]!, {
      syncedPrs: [],
      syncedIssues: [
        {
          id: "gh-issue-12",
          number: 12,
          code: "#12",
          title: "Updated title",
          body: "Updated body",
          url: "https://github.com/Ischca/chiasma/issues/12",
          labels: ["bug", "verified"],
          state: "CLOSED",
        },
        {
          id: "gh-issue-99",
          number: 99,
          code: "#99",
          title: "Unlinked open issue",
          body: "Should not be added automatically",
          url: "https://github.com/Ischca/chiasma/issues/99",
          labels: [],
          state: "OPEN",
        },
      ],
      repoName: "chiasma",
      defaultWorkerAgent: "claude_code",
      defaultWorkerModelId: "claude-opus-5-5",
      defaultWorkerEffort: "high",
    });
    expect(syncedEpicA.items).toHaveLength(1);
    expect(syncedEpicA.items[0]?.title).toBe("Updated title");
    expect(syncedEpicA.items[0]?.issueBody).toBe("Updated body");
    expect(syncedEpicA.items[0]?.issueLabels).toEqual(["bug", "verified"]);
    expect(syncedEpicA.items[0]?.stage).toBe("done");

    const quickSessions: QuickStandaloneSession[] = [
      {
        id: "quick-1",
        prOrIssueCode: "#55",
        issueNumber: 55,
        issueBody: "Old",
        title: "Old quick",
        agent: "codex",
        status: "idle",
        stage: "in_progress",
        worktreeBranch: "feat/issue-55",
        pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
      },
    ];
    expect(collectLinkedIssueNumbers([syncedEpicA], quickSessions)).toEqual([12, 55]);
    const syncedQuick = syncLinkedIssuesInQuickSessions(quickSessions, [
      {
        id: "gh-issue-55",
        number: 55,
        code: "#55",
        title: "Closed quick",
        body: "New quick body",
        url: "https://github.com/Ischca/chiasma/issues/55",
        labels: ["done"],
        state: "CLOSED",
      },
    ]);
    expect(syncedQuick[0]?.title).toBe("Closed quick");
    expect(syncedQuick[0]?.stage).toBe("done");
    expect(syncedQuick[0]?.status).toBe("done");
  });

  it("resolves linked issue numbers for PR without false positives on local #1 cards", () => {
    const epics: EpicGroup[] = [
      {
        id: "ep-1",
        name: "Epic",
        epicBranch: "main",
        executedCommandsCount: 0,
        lastCommandPreview: "",
        mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
        items: [
          {
            id: "session-local-1",
            prOrIssueCode: "#1",
            title: "Local card",
            repo: "chiasma",
            stateSummary: "",
            nextActionText: "",
            health: "ready_for_review",
            worktreeBranch: "feat/session-local-1",
            additions: 0,
            deletions: 0,
            assignedAgent: "codex",
            pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
          },
          {
            id: "session-gh-12",
            prOrIssueCode: "#12",
            issueNumber: 12,
            title: "Issue 12",
            repo: "chiasma",
            stateSummary: "",
            nextActionText: "",
            health: "ready_for_review",
            worktreeBranch: "feat/issue-12",
            additions: 0,
            deletions: 0,
            assignedAgent: "codex",
            pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
          },
        ],
        artifacts: [],
        changes: [],
      },
    ];
    expect(
      resolveLinkedIssueNumberForPr({
        sessionId: "session-local-1",
        branch: "feat/session-local-1",
        epics,
        quickSessions: [],
      })
    ).toBeUndefined();
    expect(
      resolveLinkedIssueNumberForPr({
        sessionId: "session-gh-12",
        branch: "feat/custom",
        epics,
        quickSessions: [],
      })
    ).toBe(12);
    expect(
      resolveLinkedIssueNumberForPr({
        branch: "fix/issue-99-crash",
        epics,
        quickSessions: [],
      })
    ).toBe(99);
  });

  it("preserves issue metadata when building new sessions and bundling quick sessions", () => {
    const fields = buildNewSessionIssueFields(
      {
        number: 12,
        code: "#12",
        title: "Issue picker",
        body: "Body text",
        url: "https://github.com/Ischca/chiasma/issues/12",
        labels: ["feat"],
      },
      "#1",
      "実装して",
      "isolated_worktree",
      "main"
    );
    expect(fields.prOrIssueCode).toBe("#12");
    expect(fields.worktreeBranch).toBe("feat/issue-12");
    expect(fields.issueNumber).toBe(12);
    expect(fields.backendPrompt).toContain("Body text");

    const quick: QuickStandaloneSession = {
      id: "quick-1",
      prOrIssueCode: "#12",
      issueNumber: 12,
      issueState: "OPEN",
      issueBody: "Body text",
      issueUrl: "https://github.com/Ischca/chiasma/issues/12",
      issueLabels: ["feat"],
      linkedPr: {
        number: 88,
        title: "feat: issue picker",
        url: "https://github.com/Ischca/chiasma/pull/88",
        state: "OPEN",
        isDraft: false,
        headRefName: "feat/issue-12",
        mergeable: "MERGEABLE",
      },
      lastAgentEventAt: 1733000000000,
      title: "#12 Issue picker",
      agent: "claude_code",
      status: "idle",
      worktreeBranch: "feat/issue-12",
      pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    };
    const bundled = buildBundledSubItem(quick, {
      newCode: "#12",
      repoName: "chiasma",
      resolvedStage: "in_progress",
      nextRev: 2,
    });
    expect(bundled.prOrIssueCode).toBe("#12");
    expect(bundled.issueNumber).toBe(12);
    expect(bundled.issueState).toBe("OPEN");
    expect(bundled.issueBody).toBe("Body text");
    expect(bundled.linkedPr?.number).toBe(88);
    expect(bundled.lastAgentEventAt).toBe(1733000000000);

    const firstTurn = resolveSessionFirstTurnIssue(quick, "着手");
    expect(firstTurn.issueNumber).toBe(12);
    expect(firstTurn.backendPrompt).toContain("[GitHub Issue #12:");
  });

  it("parses /api/github/issue detail payloads and locates linked epic/quick items", () => {
    const unavailable = parseGitHubIssueDetailResponse({
      status: "ok",
      ghAvailable: false,
      issue: null,
      note: "gh CLI unavailable",
    });
    expect(unavailable.ghAvailable).toBe(false);
    expect(unavailable.issue).toBeNull();
    expect(unavailable.note).toBe("gh CLI unavailable");

    const parsed = parseGitHubIssueDetailResponse({
      status: "ok",
      ghAvailable: true,
      issue: {
        id: "gh-issue-42",
        number: 42,
        code: "#42",
        title: "Add Issue Viewer",
        body: "## Spec\nDetails here",
        state: "OPEN",
        url: "https://github.com/Ischca/chiasma/issues/42",
        branch: "feat/issue-42",
        author: "alice",
        assignees: ["bob"],
        labels: [{ name: "enhancement", color: "a2eeef" }],
        createdAt: "2026-11-29T08:00:00Z",
        updatedAt: "2026-11-30T10:00:00Z",
        comments: [
          { id: "c1", author: "bob", body: "Looks good", createdAt: "2026-11-30T09:00:00Z" },
        ],
        commentsCount: 1,
      },
    });
    expect(parsed.ghAvailable).toBe(true);
    expect(parsed.issue?.number).toBe(42);
    expect(parsed.issue?.labels[0]?.color).toBe("a2eeef");
    expect(parsed.issue?.comments).toHaveLength(1);
    expect(parsed.issue?.comments[0]?.body).toBe("Looks good");

    const epics: EpicGroup[] = [
      {
        id: "ep-1",
        name: "Core",
        epicBranch: "main",
        executedCommandsCount: 0,
        lastCommandPreview: "",
        mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
        items: [
          {
            id: "gh-issue-42",
            prOrIssueCode: "#42",
            issueNumber: 42,
            title: "Add Issue Viewer",
            repo: "chiasma",
            stateSummary: "",
            nextActionText: "",
            health: "ready_for_review",
            worktreeBranch: "feat/issue-42",
            additions: 0,
            deletions: 0,
            assignedAgent: "claude_code",
            pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
          },
        ],
        artifacts: [],
        changes: [],
      },
    ];
    const locs = findLinkedIssueLocations(epics, [], 42);
    expect(locs.epicMatches).toHaveLength(1);
    expect(locs.epicMatches[0]?.epicId).toBe("ep-1");
    expect(locs.quickMatches).toHaveLength(0);
  });
});
