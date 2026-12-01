import { describe, expect, it } from "bun:test";
import {
  buildNewSessionIssueFields,
  enrichFirstTurnPromptWithIssue,
  parseGitHubIssuesResponse,
  resolveLinkedIssueNumberForPr,
  resolveSessionFirstTurnIssue,
} from "../src/lib/githubIssues";
import { mergeGitHubItemsIntoEpic } from "../src/lib/harnessHelpers";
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
    const baseEpic: EpicGroup = {
      id: "ep-1",
      name: "Test Epic",
      epicBranch: "main",
      executedCommandsCount: 0,
      lastCommandPreview: "",
      mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
      items: [],
      artifacts: [],
      changes: [],
    };
    const merged = mergeGitHubItemsIntoEpic(baseEpic, {
      syncedPrs: [],
      syncedIssues: [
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
      ],
      repoName: "chiasma",
      defaultWorkerAgent: "claude_code",
      defaultWorkerModelId: "claude-opus-5-5",
      defaultWorkerEffort: "high",
    });
    expect(merged.items).toHaveLength(1);
    const card = merged.items[0];
    expect(card?.health).toBe("ready_for_review");
    expect(card?.stage).toBe("todo");
    expect(card?.issueNumber).toBe(12);
    expect(card?.issueBody).toBe("Full spec");
    expect(card?.worktreeBranch).toBe("feat/issue-12");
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
      issueBody: "Body text",
      issueUrl: "https://github.com/Ischca/chiasma/issues/12",
      issueLabels: ["feat"],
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
    expect(bundled.issueBody).toBe("Body text");

    const firstTurn = resolveSessionFirstTurnIssue(quick, "着手");
    expect(firstTurn.issueNumber).toBe(12);
    expect(firstTurn.backendPrompt).toContain("[GitHub Issue #12:");
  });
});
