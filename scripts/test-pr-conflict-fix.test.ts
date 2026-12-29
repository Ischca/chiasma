import { describe, expect, it } from "bun:test";
import { isPrConflictResolvable, summarizePrMergeReadiness } from "../src/lib/githubActions";
import {
  applyManualConflictFixToSession,
  fetchBaseForConflictFix,
  hasActiveConflictFixForPr,
  isPrConflictFixPrompt,
  resolveConflictFixPushMode,
  resolveTargetSessionInfo,
  validateSessionForPrConflictFix,
} from "../src/lib/prConflictFix";
import { buildConflictPrompt } from "../src/lib/prAutopilot";
import { buildPrSessionIndex } from "../src/lib/sessionLinkDisplay";
import type {
  AgentKind,
  EpicGroup,
  EpicSubItem,
  GitHubPrDetail,
  QuickStandaloneSession,
} from "../src/types/kanban";

const NOW = Date.UTC(2026, 11, 22, 10, 0, 0);

function makePr(overrides: Partial<GitHubPrDetail> = {}): GitHubPrDetail {
  return {
    id: "pr-42",
    number: 42,
    code: "#42",
    title: "Fix conflict",
    body: "",
    state: "OPEN",
    url: "https://github.com/acme/app/pull/42",
    branch: "feat/conflict",
    headRefName: "feat/conflict",
    baseRefName: "main",
    author: "alice",
    assignees: [],
    labels: [],
    isDraft: false,
    isCrossRepository: false,
    reviewDecision: "",
    mergeable: "CONFLICTING",
    createdAt: "2026-12-20T00:00:00Z",
    updatedAt: "2026-12-20T00:00:00Z",
    mergedAt: "",
    closingIssues: [],
    checks: [],
    comments: [],
    reviews: [],
    files: [],
    commits: [{ oid: "deadbeef1234", messageHeadline: "wip", author: "alice", committedDate: "2026-12-20T00:00:00Z" }],
    ...overrides,
  };
}

function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "quick-1",
    title: "Quick Session 1",
    agent: "claude_code",
    modelId: "claude-sonnet-4-6",
    effort: "medium",
    status: "idle",
    repoPath: "/repo",
    worktreePath: "/repo/.worktrees/quick-1",
    worktreeBranch: "feat/conflict",
    worktreeMode: "new_branch",
    linkedPrs: [{ number: 42, url: "https://github.com/acme/app/pull/42", state: "OPEN" }],
    sessionLogs: [],
    ...overrides,
  } as unknown as QuickStandaloneSession;
}

function makeEpic(items: EpicSubItem[]): EpicGroup {
  return {
    id: "epic-1",
    name: "Epic One",
    repoPath: "/repo",
    items,
  } as unknown as EpicGroup;
}

function makeEpicItem(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "item-1",
    title: "Epic Item 1",
    assignedAgent: "codex",
    modelId: "gpt-5.4",
    effort: "medium",
    health: "idle",
    repoPath: "/repo",
    worktreePath: "/repo/.worktrees/item-1",
    worktreeBranch: "feat/conflict",
    worktreeMode: "new_branch",
    linkedPrs: [{ number: 42, url: "https://github.com/acme/app/pull/42", state: "OPEN" }],
    sessionLogs: [],
    ...overrides,
  } as unknown as EpicSubItem;
}

describe("isPrConflictResolvable", () => {
  it("returns true only when PR is OPEN and CONFLICTING", () => {
    expect(isPrConflictResolvable(makePr({ state: "OPEN", mergeable: "CONFLICTING" }))).toBe(true);
    expect(summarizePrMergeReadiness(makePr({ state: "OPEN", mergeable: "CONFLICTING" })).isConflicting).toBe(true);
  });

  it("returns false for MERGEABLE, UNKNOWN, MERGED, and CLOSED", () => {
    expect(isPrConflictResolvable(makePr({ state: "OPEN", mergeable: "MERGEABLE" }))).toBe(false);
    expect(isPrConflictResolvable(makePr({ state: "OPEN", mergeable: "UNKNOWN" }))).toBe(false);
    expect(isPrConflictResolvable(makePr({ state: "MERGED", mergeable: "CONFLICTING" }))).toBe(false);
    expect(isPrConflictResolvable(makePr({ state: "CLOSED", mergeable: "CONFLICTING" }))).toBe(false);
  });
});

describe("buildPrSessionIndex & resolveTargetSessionInfo", () => {
  it("finds 0, 1, or multiple linked sessions across Quick and Epic", () => {
    const emptyIdx = buildPrSessionIndex([], []);
    expect(emptyIdx.get(42) ?? []).toHaveLength(0);

    const quick = makeQuick();
    const item = makeEpicItem();
    const epic = makeEpic([item]);

    const oneIdx = buildPrSessionIndex([], [quick]);
    expect(oneIdx.get(42)).toHaveLength(1);

    const multiIdx = buildPrSessionIndex([epic], [quick]);
    const refs = multiIdx.get(42) ?? [];
    expect(refs).toHaveLength(2);
    expect(refs.map((r) => r.target.kind)).toEqual(["epic_sub_item", "quick"]);

    const resolvedEpic = resolveTargetSessionInfo({
      epics: [epic],
      quickSessions: [quick],
      target: { kind: "epic_sub_item", epicId: "epic-1", itemId: "item-1" },
      fallbackRepoPath: "/fallback",
    });
    expect(resolvedEpic.session?.id).toBe("item-1");
    expect(resolvedEpic.sessionLabel).toBe("Epic One / Epic Item 1");
  });
});

describe("validateSessionForPrConflictFix & duplication prevention", () => {
  it("rejects when worktreePath is missing", () => {
    const session = makeQuick({ worktreePath: "" });
    const res = validateSessionForPrConflictFix({ session, pr: makePr(), isRunning: false });
    expect(res.ok).toBe(false);
    if (!res.ok) expect(res.error).toContain("worktree");
  });

  it("rejects when worktreeBranch does not match headRefName", () => {
    const session = makeQuick({ worktreeBranch: "feat/other" });
    const res = validateSessionForPrConflictFix({ session, pr: makePr(), isRunning: false });
    expect(res.ok).toBe(false);
    if (!res.ok) expect(res.error).toContain("一致しない");
  });

  it("rejects when conflict fix for same PR is already queued", () => {
    const pr = makePr();
    const prompt = buildConflictPrompt(pr, { pushMode: "agent", headRefName: pr.headRefName });
    const session = makeQuick({
      sessionLogs: [
        {
          id: "u1",
          role: "user",
          timestamp: "",
          content: prompt,
          queuedTurn: {
            agent: "claude_code",
            modelId: "claude-sonnet-4-6",
            effort: "medium",
            approval: "ask_permission",
          },
        },
      ],
    });
    expect(hasActiveConflictFixForPr(session, 42, false)).toBe(true);
    const res = validateSessionForPrConflictFix({ session, pr, isRunning: false });
    expect(res.ok).toBe(false);
  });

  it("rejects when conflict fix for same PR is currently running", () => {
    const pr = makePr();
    const prompt = buildConflictPrompt(pr, { pushMode: "chiasma" });
    expect(isPrConflictFixPrompt(prompt, 42)).toBe(true);
    const session = makeQuick({
      status: "running",
      sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: prompt }],
    });
    expect(hasActiveConflictFixForPr(session, 42, true)).toBe(true);
    const res = validateSessionForPrConflictFix({ session, pr, isRunning: true });
    expect(res.ok).toBe(false);
  });

  it("allows queueing behind an unrelated running task", () => {
    const pr = makePr();
    const session = makeQuick({
      status: "running",
      sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: "別の作業を実行してください" }],
    });
    expect(hasActiveConflictFixForPr(session, 42, true)).toBe(false);
    const res = validateSessionForPrConflictFix({ session, pr, isRunning: true });
    expect(res.ok).toBe(true);

    const updated = applyManualConflictFixToSession({ session, pr, isRunning: true, nowMs: NOW });
    expect(updated.sessionLogs).toHaveLength(3);
    expect(updated.sessionLogs[2]?.queuedTurn).toBeDefined();
  });
});

describe("fetchBaseForConflictFix", () => {
  it("returns error without throwing when bridge fetch-base fails", async () => {
    const res = await fetchBaseForConflictFix({
      repoPath: "/repo",
      worktreePath: "/repo/.worktrees/quick-1",
      baseBranch: "main",
      postBridge: async () => ({ status: "error", error: "network failed" }),
    });
    expect(res.ok).toBe(false);
    expect(res.error).toBe("network failed");
  });
});

describe("PR autopilot off vs enabled & provider parity", () => {
  it("keeps autopilot off and instructs agent to run tests and regular push without force push or merge", () => {
    const pr = makePr();
    const session = makeQuick({ prAutopilot: undefined });
    expect(resolveConflictFixPushMode(session)).toBe("agent");

    const updated = applyManualConflictFixToSession({ session, pr, isRunning: false, nowMs: NOW });
    expect(updated.prAutopilot).toBeUndefined();
    const userEntry = updated.sessionLogs.find((e) => e.role === "user");
    expect(userEntry?.content).toContain("通常の git push");
    expect(userEntry?.content).toContain("feat/conflict");
    expect(userEntry?.content).toContain("force push");
    expect(userEntry?.content).toContain("PR のマージは禁止");
  });

  it("instructs Chiasma-managed push and records lastAction without incrementing attempts when autopilot is enabled", () => {
    const pr = makePr();
    const session = makeQuick({
      prAutopilot: {
        mode: "auto_fix",
        state: {
          handledCommentIds: [],
          attemptsByKey: { "conflict@old": 1 },
          streakByTrigger: { conflict: 1 },
          dailyDateKey: "2026-12-22",
          dailyCountByTrigger: { conflict: 1 },
          status: "",
        },
      },
    });
    expect(resolveConflictFixPushMode(session)).toBe("chiasma");

    const updated = applyManualConflictFixToSession({ session, pr, isRunning: false, nowMs: NOW });
    const userEntry = updated.sessionLogs.find((e) => e.role === "user");
    expect(userEntry?.content).toContain("git push はしないでください（Chiasma が push します）");
    expect(updated.prAutopilot?.mode).toBe("auto_fix");
    expect(updated.prAutopilot?.state.attemptsByKey).toEqual({ "conflict@old": 1 });
    expect(updated.prAutopilot?.state.lastAction?.kind).toBe("enqueue_fix");
    expect(updated.prAutopilot?.state.lastAction?.trigger).toBe("conflict");
  });

  it("queues identically across claude_code, codex, and antigravity", () => {
    const pr = makePr();
    const agents: AgentKind[] = ["claude_code", "codex", "antigravity"];
    for (const agent of agents) {
      const session = makeQuick({ agent });
      const updated = applyManualConflictFixToSession({ session, pr, isRunning: false, nowMs: NOW });
      const queued = updated.sessionLogs.find((e) => Boolean(e.queuedTurn));
      expect(queued?.queuedTurn?.agent).toBe(agent);
    }
  });
});
