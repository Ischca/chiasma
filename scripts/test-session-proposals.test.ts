import { describe, expect, it } from "bun:test";
import {
  applySessionProposalMutationsToEpics,
  applySessionProposalMutationsToQuickSessions,
  buildEpicSubItemFromProposal,
  buildQuickSessionFromProposal,
  countNewProposals,
  extractSessionProposalMutations,
  findExistingStartedSessionId,
  proposalTitleKey,
  parseSessionProposals,
  pendingProposalCount,
  setProposalStatusInEpics,
  setProposalStatusInQuickSessions,
  visibleSessionProposals,
} from "../src/lib/sessionProposals";
import { getPrimaryIssueNumber, resolveLinkedIssues, resolveLinkedPrs } from "../src/lib/sessionLinks";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

const digest = { conclusionLines: [], blockerReason: "", options: [] };

function quick(id: string, extra: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return { id, title: "q", agent: "claude_code", status: "running", worktreeBranch: "b", pulseDigest: digest, ...extra };
}

function item(id: string, extra: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id,
    prOrIssueCode: "",
    title: "s",
    repo: "chiasma",
    stateSummary: "",
    nextActionText: "",
    health: "running_in_worktree",
    worktreeBranch: "b",
    additions: 0,
    deletions: 0,
    assignedAgent: "codex",
    pulseDigest: digest,
    ...extra,
  };
}

function epic(id: string, items: EpicSubItem[]): EpicGroup {
  return {
    id,
    name: "E",
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
    items,
    artifacts: [],
    changes: [],
  };
}

function mutation(sessionId: string, id: string, extra: Record<string, unknown> = {}) {
  return {
    rev: 1,
    kind: "session_proposal",
    sessionId,
    proposal: {
      id,
      title: "別のバグ",
      prompt: "ログイン画面のバグを直してください",
      reason: "関心が違う",
      worktreeMode: "isolated_worktree",
      origin: "agent",
      links: [
        { kind: "issue", number: 12, url: "https://github.com/o/r/issues/12", title: "Bug", state: "OPEN" },
        { kind: "pr", number: 30, url: "", title: "", state: "OPEN" },
        { kind: "commit", number: 1 },
      ],
      status: "pending",
      createdAt: 5,
      ...extra,
    },
  };
}

describe("session proposal mutations", () => {
  it("parses only session_proposal mutations and drops invalid links", () => {
    const parsed = extractSessionProposalMutations([
      mutation("quick-1", "p-1"),
      { kind: "session_link", sessionId: "quick-1" },
      { kind: "session_proposal", sessionId: "quick-1", proposal: { id: "p-x", title: "", prompt: "p" } },
      { kind: "session_proposal", proposal: { id: "p-y", title: "t", prompt: "p" } },
    ]);
    expect(parsed).toHaveLength(1);
    expect(parsed[0]?.proposal.links.map((l) => l.kind)).toEqual(["issue", "pr"]);
    expect(parsed[0]?.proposal.status).toBe("pending");
  });

  it("adds proposals once per id and keeps a resolved status on replay", () => {
    const muts = extractSessionProposalMutations([mutation("quick-1", "p-1"), mutation("quick-1", "p-1")]);
    const once = applySessionProposalMutationsToQuickSessions([quick("quick-1"), quick("quick-2")], muts);
    expect(once[0]?.sessionProposals).toHaveLength(1);
    expect(once[1]?.sessionProposals).toBeUndefined();

    const dismissed = setProposalStatusInQuickSessions(once, "quick-1", "p-1", { status: "dismissed" });
    // A webview reload replays the in-memory mutation log from rev 0.
    const replayed = applySessionProposalMutationsToQuickSessions(dismissed, muts);
    expect(replayed).toBe(dismissed);
    expect(replayed[0]?.sessionProposals?.[0]?.status).toBe("dismissed");
    expect(visibleSessionProposals(replayed[0]?.sessionProposals)).toHaveLength(0);
    expect(countNewProposals(replayed, [], muts)).toBe(0);
    expect(countNewProposals([quick("quick-1")], [], muts)).toBe(1);
  });

  it("targets an Epic child session", () => {
    const muts = extractSessionProposalMutations([mutation("sub-1", "p-2", { epicId: "ep-1" })]);
    const epics = applySessionProposalMutationsToEpics([epic("ep-1", [item("sub-1"), item("sub-2")])], muts);
    expect(epics[0]?.items[0]?.sessionProposals?.[0]?.epicId).toBe("ep-1");
    expect(epics[0]?.items[1]?.sessionProposals).toBeUndefined();
    const started = setProposalStatusInEpics(epics, "sub-1", "p-2", { status: "started", startedSessionId: "session-9" });
    const p = started[0]?.items[0]?.sessionProposals?.[0];
    expect(p?.status).toBe("started");
    expect(p?.startedSessionId).toBe("session-9");
    expect(visibleSessionProposals([p!])).toHaveLength(1);
    expect(pendingProposalCount([p!])).toBe(0);
  });

  it("restores saved proposals and normalizes unknown values", () => {
    const restored = parseSessionProposals([
      { id: "a", title: "t", prompt: "p", status: "weird", worktreeMode: "elsewhere", origin: "x" },
      { id: "", title: "t", prompt: "p" },
    ]);
    expect(restored).toHaveLength(1);
    expect(restored?.[0]?.status).toBe("pending");
    expect(restored?.[0]?.worktreeMode).toBe("isolated_worktree");
    expect(restored?.[0]?.origin).toBe("agent");
    expect(parseSessionProposals([])).toBeUndefined();
    expect(parseSessionProposals("nope")).toBeUndefined();
  });
});

describe("starting a session from a proposal", () => {
  const proposal = extractSessionProposalMutations([mutation("quick-1", "p-1")])[0]!.proposal;
  const opts = {
    id: "quick-777",
    now: 1_796_000_001_234,
    agent: "codex" as const,
    modelId: "gpt-5",
    effort: "medium" as const,
    repoName: "chiasma",
    repoPath: "/repo",
    currentBranch: "main",
  };

  it("starts with only the proposal prompt and links the Issue / PR manually", () => {
    const s = buildQuickSessionFromProposal(proposal, opts);
    expect(s.id).toBe("quick-777");
    expect(s.sessionLogs).toEqual([{ id: "quick-777-u-init", role: "user", timestamp: "", content: proposal.prompt }]);
    expect(s.externalSessionId).toBeUndefined();
    expect(s.worktreeMode).toBe("worktree");
    expect(s.worktreeBranch).toBe("feat/session-1234");
    expect(s.prOrIssueCode).toBe("#12");
    expect(getPrimaryIssueNumber(s)).toBe(12);
    expect(resolveLinkedIssues(s).map((l) => [l.number, l.linkSource])).toEqual([[12, "manual"]]);
    expect(resolveLinkedPrs(s).map((l) => l.number)).toEqual([30]);
    expect(s.sessionProposals).toBeUndefined();
  });

  it("uses the current branch when asked and builds an Epic child", () => {
    const onBranch = { ...proposal, worktreeMode: "current_branch" as const, links: [] };
    const sub = buildEpicSubItemFromProposal(onBranch, { ...opts, id: "session-777" });
    expect(sub.worktreeMode).toBe("current_branch");
    expect(sub.worktreeBranch).toBe("main");
    expect(sub.prOrIssueCode).toBe("");
    expect(sub.assignedAgent).toBe("codex");
    expect(sub.sessionLogs?.[0]?.content).toBe(proposal.prompt);
  });
});

describe("duplicate titles", () => {
  const dup = (id: string, title: string, extra: Record<string, unknown> = {}) =>
    mutation("quick-1", id, { title, ...extra });
  const parse = (...raw: ReturnType<typeof mutation>[]) => extractSessionProposalMutations(raw);

  it("normalizes titles", () => {
    expect(proposalTitleKey("  Fix  X ")).toBe("fixx");
    expect(proposalTitleKey("PR のない\u3000セッション")).toBe("prのないセッション");
    expect(proposalTitleKey("（ＡＢＣ）１２")).toBe("(abc)12");
    expect(proposalTitleKey("Ä")).toBe("Ä");
  });

  it("does not add a proposal whose title matches an existing one of any status", () => {
    const base = applySessionProposalMutationsToQuickSessions([quick("quick-1")], parse(dup("a", "Fix X", { status: "dismissed" })));
    const next = applySessionProposalMutationsToQuickSessions(base, parse(dup("b", "fix　x")));
    expect(next).toBe(base);
    expect(countNewProposals(base, [], parse(dup("b", "fix x")))).toBe(0);
  });

  it("collapses same-title proposals within one batch and across replays from rev 0", () => {
    const batch = parse(dup("a", "Fix X"), dup("b", "fix x"), dup("c", "Other"));
    expect(countNewProposals([quick("quick-1")], [], batch)).toBe(2);
    const once = applySessionProposalMutationsToQuickSessions([quick("quick-1")], batch);
    expect(once[0]?.sessionProposals?.map((p) => p.id)).toEqual(["a", "c"]);
    const replayed = applySessionProposalMutationsToQuickSessions(once, batch);
    expect(replayed).toBe(once);
  });

  it("shows and counts one card per title, preferring started, then the oldest pending", () => {
    const [a, b, c] = parseSessionProposals([
      { ...dup("a", "Fix X").proposal, createdAt: 9 },
      { ...dup("b", "fix x").proposal, createdAt: 3 },
      { ...dup("c", "FIX X").proposal, createdAt: 5, status: "started", startedSessionId: "quick-9" },
    ]) ?? [];
    if (!a || !b || !c) throw new Error("parse failed");
    expect(visibleSessionProposals([a, b]).map((p) => p.id)).toEqual(["b"]);
    expect(pendingProposalCount([a, b])).toBe(1);
    expect(visibleSessionProposals([a, b, c]).map((p) => p.id)).toEqual(["c"]);
    expect(pendingProposalCount([a, b, c])).toBe(0);
    expect(visibleSessionProposals([a, { ...b, status: "dismissed" }])).toEqual([]);
  });

  it("opens the existing started session, or starts anew when it is gone", () => {
    const [started, pending] = parseSessionProposals([
      { ...dup("a", "Fix X").proposal, status: "started", startedSessionId: "quick-9" },
      dup("b", "fix x").proposal,
    ]) ?? [];
    if (!started || !pending) throw new Error("parse failed");
    expect(findExistingStartedSessionId([started, pending], pending, (id) => id === "quick-9")).toBe("quick-9");
    expect(findExistingStartedSessionId([started, pending], pending, () => false)).toBeUndefined();
    expect(findExistingStartedSessionId([pending], pending, () => true)).toBeUndefined();
  });

  it("marks same-title pending proposals as started with the same session", () => {
    const base = applySessionProposalMutationsToQuickSessions([quick("quick-1")], parse(dup("a", "Fix X")));
    const withSaved = base.map((q) => ({
      ...q,
      sessionProposals: [...(q.sessionProposals ?? []), ...(parseSessionProposals([dup("b", "fix x").proposal]) ?? [])],
    }));
    const next = setProposalStatusInQuickSessions(withSaved, "quick-1", "a", { status: "started", startedSessionId: "quick-7" });
    expect(next[0]?.sessionProposals?.map((p) => [p.status, p.startedSessionId])).toEqual([
      ["started", "quick-7"],
      ["started", "quick-7"],
    ]);
  });
});
