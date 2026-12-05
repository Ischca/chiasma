import { describe, expect, it } from "bun:test";
import {
  applySessionLinkMutationsToEpics,
  applySessionLinkMutationsToQuickSessions,
  extractSessionLinkMutations,
  parseSessionLinkMutation,
} from "../src/lib/sessionLinkMutations";
import { getPrimaryPr, resolveLinkedIssues, resolveLinkedPrs } from "../src/lib/sessionLinks";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

const digest = { conclusionLines: [], blockerReason: "", options: [] };

function item(id: string, extra: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id,
    prOrIssueCode: "#1",
    title: "t",
    repo: "chiasma",
    stage: "in_progress",
    stateSummary: "",
    nextActionText: "",
    health: "running_in_worktree",
    worktreeBranch: "b",
    worktreePath: "/wt",
    worktreeMode: "worktree",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    pulseDigest: digest,
    ...extra,
  };
}

function quick(id: string, extra: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id,
    title: "q",
    agent: "codex",
    status: "idle",
    stage: "in_progress",
    worktreeBranch: "b",
    worktreePath: "/wt",
    worktreeMode: "worktree",
    pulseDigest: digest,
    ...extra,
  };
}

function epic(items: EpicSubItem[]): EpicGroup {
  return {
    id: "e1",
    name: "E",
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
    items,
  } as unknown as EpicGroup;
}

const addPr = {
  kind: "session_link",
  op: "add",
  linkKind: "pr",
  sessionId: "sub-1",
  number: 12,
  url: "https://github.com/o/r/pull/12",
  state: "OPEN",
  isDraft: false,
};

describe("session_link mutations from the session's AI", () => {
  it("rejects malformed mutations", () => {
    expect(parseSessionLinkMutation({ kind: "move_card" })).toBeUndefined();
    expect(parseSessionLinkMutation({ ...addPr, number: 0 })).toBeUndefined();
    expect(parseSessionLinkMutation({ ...addPr, op: "rename" })).toBeUndefined();
    expect(parseSessionLinkMutation({ ...addPr, linkKind: "commit" })).toBeUndefined();
    expect(parseSessionLinkMutation({ ...addPr, sessionId: "" })).toBeUndefined();
    expect(extractSessionLinkMutations([null, 3, addPr])).toHaveLength(1);
  });

  it("adds a PR to an epic child session and leaves other sessions alone", () => {
    const epics = [epic([item("sub-1"), item("sub-2")])];
    const next = applySessionLinkMutationsToEpics(epics, extractSessionLinkMutations([addPr]));
    const [first, second] = next[0]?.items ?? [];
    expect(resolveLinkedPrs(first ?? item("x")).map((p) => p.number)).toEqual([12]);
    expect(getPrimaryPr(first ?? item("x"))?.linkSource).toBe("manual");
    expect(second).toBe(epics[0]?.items[1]);
  });

  it("applies the same change to a standalone session", () => {
    const sessions = [quick("quick-1"), quick("quick-2")];
    const ms = extractSessionLinkMutations([{ ...addPr, sessionId: "quick-2" }]);
    const next = applySessionLinkMutationsToQuickSessions(sessions, ms);
    expect(resolveLinkedPrs(next[1] ?? quick("x")).map((p) => p.number)).toEqual([12]);
    expect(next[0]).toBe(sessions[0]);
  });

  it("removes a link, keeps it removed from auto-link, and supports remove-then-add as an edit", () => {
    const start = [quick("quick-1", { linkedPrs: [{ number: 5, url: "u5", state: "OPEN" }] })];
    const removed = applySessionLinkMutationsToQuickSessions(
      start,
      extractSessionLinkMutations([
        { kind: "session_link", op: "remove", linkKind: "pr", sessionId: "quick-1", number: 5 },
      ])
    );
    expect(resolveLinkedPrs(removed[0] ?? quick("x"))).toEqual([]);
    expect(removed[0]?.suppressedAutoPrNumbers).toEqual([5]);
    const readded = applySessionLinkMutationsToQuickSessions(
      removed,
      extractSessionLinkMutations([{ ...addPr, sessionId: "quick-1", number: 6 }])
    );
    expect(resolveLinkedPrs(readded[0] ?? quick("x")).map((p) => p.number)).toEqual([6]);
  });

  it("adds an issue with body and labels, and ignores unknown sessions", () => {
    const sessions = [quick("quick-1")];
    const issue = {
      kind: "session_link",
      op: "add",
      linkKind: "issue",
      sessionId: "quick-1",
      number: 40,
      url: "u40",
      state: "OPEN",
      body: "details",
      labels: ["bug"],
    };
    const next = applySessionLinkMutationsToQuickSessions(sessions, extractSessionLinkMutations([issue]));
    const issues = resolveLinkedIssues(next[0] ?? quick("x"));
    expect(issues[0]?.labels).toEqual(["bug"]);
    expect(next[0]?.issueNumber).toBe(40);
    const none = applySessionLinkMutationsToQuickSessions(
      sessions,
      extractSessionLinkMutations([{ ...issue, sessionId: "ghost" }])
    );
    expect(none).toBe(sessions);
  });
});
