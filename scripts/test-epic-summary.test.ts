import { describe, expect, it } from "bun:test";
import {
  extractRecentTurnLogs,
  extractSessionSummaryInput,
  summarizeEpicStatuses,
} from "../src/lib/epicSummary";
import type {
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
  SessionLogEntry,
} from "../src/types/kanban";

function makeSubItem(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "sub-1",
    prOrIssueCode: "#1",
    title: "Task",
    repo: "chiasma",
    stateSummary: "",
    nextActionText: "",
    health: "ready_for_review",
    worktreeBranch: "feat/task",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    pulseDigest: {
      conclusionLines: [],
      blockerReason: "",
      options: [],
    },
    ...overrides,
  };
}

function makeEpic(items: EpicSubItem[]): EpicGroup {
  return {
    id: "epic-1",
    name: "Test Epic",
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: {
      headline: "",
      remainingSummary: "",
      lastUpdated: "",
    },
    items,
    artifacts: [],
    changes: [],
  };
}

describe("epicSummary helpers", () => {
  it("extracts only the latest turn logs and enforces maxBytes cap", () => {
    const logs: SessionLogEntry[] = [
      { id: "u1", role: "user", timestamp: "", content: "old turn" },
      { id: "a1", role: "assistant", timestamp: "", content: "old reply" },
      { id: "u2", role: "user", timestamp: "", content: "latest turn" },
      { id: "a2", role: "assistant", timestamp: "", content: "latest reply" },
      {
        id: "u3",
        role: "user",
        timestamp: "",
        content: "queued turn",
        queuedTurn: {
          agent: "claude_code",
          modelId: "claude-sonnet-5-5",
          effort: "medium",
          approval: "auto_approve",
          subagent: { agent: "claude_code", modelId: "claude-sonnet-5-5", effort: "medium" },
        },
      },
    ];
    const extracted = extractRecentTurnLogs(logs);
    expect(extracted).not.toContain("old turn");
    expect(extracted).toContain("latest turn");
    expect(extracted).toContain("latest reply");

    const hugeLogs: SessionLogEntry[] = [
      { id: "u1", role: "user", timestamp: "", content: "x".repeat(12000) },
    ];
    expect(extractRecentTurnLogs(hugeLogs, 8192).length).toBe(8192);
  });

  it("summarizes Epic session counts deterministically with attention items first", () => {
    const epic = makeEpic([
      makeSubItem({
        id: "s-approval",
        stage: "in_progress",
        health: "needs_decision",
        pendingApproval: { id: "ap", command: "rm", riskLevel: "high", reason: "danger" },
      }),
      makeSubItem({
        id: "s-question",
        stage: "in_progress",
        health: "needs_decision",
        sessionLogs: [
          { id: "u1", role: "user", timestamp: "", content: "do" },
          { id: "a1", role: "assistant", timestamp: "", content: "どれを使いますか？" },
        ],
      }),
      makeSubItem({
        id: "s-err",
        stage: "in_progress",
        health: "needs_decision",
        sessionLogs: [
          { id: "u1", role: "user", timestamp: "", content: "do" },
          { id: "e1", role: "tool", timestamp: "", content: "build failed", isError: true },
        ],
      }),
      makeSubItem({ id: "s-run", stage: "in_progress", health: "running_in_worktree" }),
      makeSubItem({ id: "s-rev", stage: "in_review", health: "ready_for_review", additions: 10 }),
      makeSubItem({ id: "s-done", stage: "done", health: "merged_unreleased" }),
      makeSubItem({ id: "s-todo", stage: "todo", health: "ready_for_review" }),
    ]);

    const summary = summarizeEpicStatuses(epic);
    expect(summary.counts).toEqual({
      total: 7,
      running: 1,
      needsInput: 1,
      authRequired: 0,
      approvalWait: 1,
      errorOrBlocked: 1,
      inReview: 1,
      done: 1,
      todo: 1,
    });
    expect(summary.summaryLines.length).toBe(3);
    expect(summary.summaryLines[0]).toBe("要対応: 承認待ち 1件 · 返答待ち 1件 · エラー・停止 1件");
    expect(summary.summaryLines[1]).toBe("進行: 自走中 1件 · レビュー可 1件");
    expect(summary.summaryLines[2]).toBe("完了 1/7件 · 未着手 1件");
  });

  it("handles empty Epic cleanly", () => {
    const summary = summarizeEpicStatuses(makeEpic([]));
    expect(summary.counts.total).toBe(0);
    expect(summary.summaryLines).toEqual(["セッションはまだありません"]);
  });

  it("extracts latest turn user and assistant logs from current epic/quick state without previous turn logs", () => {
    const subLogs: SessionLogEntry[] = [
      { id: "u1", role: "user", timestamp: "", content: "previous turn question" },
      { id: "a1", role: "assistant", timestamp: "", content: "previous turn answer" },
      { id: "u2", role: "user", timestamp: "", content: "current turn prompt" },
      { id: "a2", role: "assistant", timestamp: "", content: "current turn output" },
    ];
    const epic = makeEpic([
      makeSubItem({
        id: "sub-latest",
        title: "Updated Sub Title",
        additions: 14,
        deletions: 3,
        sessionLogs: subLogs,
      }),
    ]);

    const subSnapshot = extractSessionSummaryInput({
      epics: [epic],
      quickSessions: [],
      sessionId: "sub-latest",
      epicId: epic.id,
      fallbackTitle: "Fallback",
    });
    expect(subSnapshot.title).toBe("Updated Sub Title");
    expect(subSnapshot.additions).toBe(14);
    expect(subSnapshot.deletions).toBe(3);
    expect(subSnapshot.recentLogs).toContain("[User] current turn prompt");
    expect(subSnapshot.recentLogs).toContain("[Assistant] current turn output");
    expect(subSnapshot.recentLogs).not.toContain("previous turn question");
    expect(subSnapshot.recentLogs).not.toContain("previous turn answer");

    const quickSession: QuickStandaloneSession = {
      id: "quick-latest",
      title: "Quick Latest",
      agent: "codex",
      status: "idle",
      worktreeBranch: "feat/quick",
      additions: 5,
      deletions: 1,
      sessionLogs: [
        { id: "qu1", role: "user", timestamp: "", content: "older quick prompt" },
        { id: "qa1", role: "assistant", timestamp: "", content: "older quick reply" },
        { id: "qu2", role: "user", timestamp: "", content: "latest quick prompt" },
        { id: "qa2", role: "assistant", timestamp: "", content: "latest quick reply" },
      ],
      pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    };

    const quickSnapshot = extractSessionSummaryInput({
      epics: [],
      quickSessions: [quickSession],
      sessionId: "quick-latest",
      fallbackTitle: "Fallback",
      liveAdd: 9,
    });
    expect(quickSnapshot.title).toBe("Quick Latest");
    expect(quickSnapshot.additions).toBe(9);
    expect(quickSnapshot.deletions).toBe(1);
    expect(quickSnapshot.recentLogs).toContain("[User] latest quick prompt");
    expect(quickSnapshot.recentLogs).toContain("[Assistant] latest quick reply");
    expect(quickSnapshot.recentLogs).not.toContain("older quick prompt");
    expect(quickSnapshot.recentLogs).not.toContain("older quick reply");
  });
});
