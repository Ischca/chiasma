import { describe, expect, it } from "bun:test";
import { collectAutoHealTargets, type LiveWorktreeEntry } from "../src/lib/harnessHelpers";
import {
  PR_WATCH_BASE_INTERVAL_MS,
  PR_WATCH_MAX_INTERVAL_MS,
  buildPrAutopilotBusy,
  escalationNotifyKey,
  isSamePrAutopilotState,
  nextPrWatchDelayMs,
  parsePrAutopilotConfig,
  parseSnapshotResponse,
  selectPrWatchTargets,
} from "../src/lib/prAutopilotWatch";
import { createInitialPrAutopilotState } from "../src/lib/prAutopilot";
import { isPrAutopilotAutoFixing, resolvePrAutopilotEffectiveMode } from "../src/lib/prAutopilotGuards";
import { buildAttentionQueueItems } from "../src/lib/sessionSupervisor";
import { buildBundledSubItem } from "../src/lib/epicBoardHelpers";
import type {
  EpicGroup,
  EpicSubItem,
  PrAutopilotConfig,
  PrAutopilotMode,
  QuickStandaloneSession,
} from "../src/types/kanban";

const NOW = 1_800_000_000_000;
const OPEN_PR = { number: 58, url: "https://github.com/o/r/pull/58", state: "OPEN" };

function config(mode: PrAutopilotMode, escalated = false): PrAutopilotConfig {
  const state = createInitialPrAutopilotState(NOW);
  return {
    mode,
    state: escalated
      ? { ...state, escalation: { trigger: "conflict", reason: "同じ原因で上限に達しました", headSha: "abc" } }
      : state,
  };
}

function makeSub(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "sub-1",
    prOrIssueCode: "#1",
    title: "Sub",
    repo: "chiasma",
    stage: "in_progress",
    stateSummary: "",
    nextActionText: "",
    health: "draft_conflict",
    worktreeBranch: "feat/sub",
    worktreePath: "/repo/.worktrees/sub",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    linkedPrs: [OPEN_PR],
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "quick-1",
    title: "Quick",
    agent: "codex",
    stage: "in_progress",
    status: "idle",
    worktreeBranch: "feat/quick",
    worktreePath: "/repo/.worktrees/quick",
    linkedPrs: [OPEN_PR],
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

function makeEpic(items: EpicSubItem[]): EpicGroup {
  return {
    id: "epic-1",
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

describe("selectPrWatchTargets", () => {
  it("watches only non-off sessions with an OPEN linked PR", () => {
    const targets = selectPrWatchTargets({
      quickSessions: [
        makeQuick({ id: "q-on", prAutopilot: config("watch"), repoPath: "/repo" }),
        makeQuick({ id: "q-off" }),
        makeQuick({ id: "q-merged", prAutopilot: config("auto_fix"), linkedPrs: [{ ...OPEN_PR, state: "MERGED" }] }),
        makeQuick({ id: "q-nopr", prAutopilot: config("auto_fix"), linkedPrs: [] }),
      ],
      epics: [makeEpic([makeSub({ prAutopilot: config("auto_fix_merge") })])],
      fallbackRepoPath: "/fallback",
    });
    expect(targets.map((t) => [t.sessionId, t.repoPath, t.prNumber])).toEqual([
      ["sub-1", "/fallback", 58],
      ["q-on", "/repo", 58],
    ]);
  });

  it("uses the epic repoPath for items and skips sessions with no repo at all", () => {
    const epic = { ...makeEpic([makeSub({ prAutopilot: config("watch") })]), repoPath: "/epic-repo" };
    expect(
      selectPrWatchTargets({ quickSessions: [], epics: [epic], fallbackRepoPath: "" })[0]?.repoPath,
    ).toBe("/epic-repo");
    expect(
      selectPrWatchTargets({
        quickSessions: [makeQuick({ prAutopilot: config("watch") })],
        epics: [],
        fallbackRepoPath: "",
      }),
    ).toEqual([]);
  });

  it("does not poll the same session twice when it exists in both lists", () => {
    const targets = selectPrWatchTargets({
      quickSessions: [makeQuick({ id: "dup", prAutopilot: config("watch") })],
      epics: [makeEpic([makeSub({ id: "dup", prAutopilot: config("watch") })])],
      fallbackRepoPath: "/r",
    });
    expect(targets).toHaveLength(1);
  });
});

describe("poll interval", () => {
  it("is 90s when healthy and backs off to a cap on repeated failures", () => {
    expect(nextPrWatchDelayMs(0)).toBe(PR_WATCH_BASE_INTERVAL_MS);
    expect(nextPrWatchDelayMs(1)).toBe(PR_WATCH_BASE_INTERVAL_MS * 2);
    expect(nextPrWatchDelayMs(3)).toBe(PR_WATCH_BASE_INTERVAL_MS * 8);
    expect(nextPrWatchDelayMs(50)).toBe(PR_WATCH_MAX_INTERVAL_MS);
  });
});

describe("effective mode", () => {
  it("downgrades current_branch sessions and sessions without a worktree to watch", () => {
    expect(resolvePrAutopilotEffectiveMode(makeQuick({ prAutopilot: config("auto_fix") }))).toBe("auto_fix");
    expect(
      resolvePrAutopilotEffectiveMode(makeQuick({ prAutopilot: config("auto_fix_merge"), worktreeMode: "current_branch" })),
    ).toBe("watch");
    expect(
      resolvePrAutopilotEffectiveMode(makeQuick({ prAutopilot: config("auto_fix"), worktreePath: undefined })),
    ).toBe("watch");
    expect(resolvePrAutopilotEffectiveMode(makeQuick())).toBe("off");
  });
});

describe("busy detection", () => {
  const base = { managedRunStates: {}, hasDirectTurnInFlight: false, hasActivePoller: false, stopRequested: false, isRunning: false };

  it("is idle for a quiet session", () => {
    const busy = buildPrAutopilotBusy({ ...base, session: makeQuick() });
    expect(Object.values(busy).some(Boolean)).toBe(false);
  });

  it("detects running, queued turn, approval and orchestrator/goal management", () => {
    expect(buildPrAutopilotBusy({ ...base, session: makeQuick(), hasActivePoller: true }).running).toBe(true);
    expect(
      buildPrAutopilotBusy({
        ...base,
        session: makeQuick({ sessionLogs: [{ id: "u", role: "user", timestamp: "", content: "x", queuedTurn: { agent: "codex", modelId: "", effort: "medium", approval: "ask_permission" } }] }),
      }).hasQueuedTurn,
    ).toBe(true);
    expect(
      buildPrAutopilotBusy({
        ...base,
        session: makeQuick({ pendingApproval: { requestId: "a", commandOrTool: "rm", reason: "x" } }),
      }).hasPendingApproval,
    ).toBe(true);
    expect(
      buildPrAutopilotBusy({ ...base, session: makeQuick(), managedRunStates: { "orchestrator:quick-1": "running" } })
        .managedByOrchestratorOrGoal,
    ).toBe(true);
    expect(
      buildPrAutopilotBusy({ ...base, session: makeQuick(), managedRunStates: { "goal:quick-1": "completed" } })
        .managedByOrchestratorOrGoal,
    ).toBe(false);
  });
});

describe("bridge snapshot response", () => {
  const pr = {
    number: 58,
    url: "u",
    state: "OPEN",
    isDraft: false,
    isCrossRepository: false,
    headRefName: "b",
    headRefOid: "abc1234",
    baseRefName: "main",
    mergeable: "MERGEABLE",
    mergeStateStatus: "CLEAN",
    reviewDecision: "",
    checks: { state: "success", pendingCount: 0, failing: [] },
    reviewThreads: [],
    changesRequestedReviews: [],
    allowedMergeMethods: ["squash"],
  };

  it("accepts a well-formed snapshot", () => {
    const res = parseSnapshotResponse({ status: "ok", pr });
    expect(res.ok).toBe(true);
  });

  it("turns bridge errors into a failed result that keeps the retryable flag", () => {
    expect(parseSnapshotResponse({ status: "error", error: "rate limit", retryable: true })).toEqual({
      ok: false,
      error: "rate limit",
      retryable: true,
    });
    expect(parseSnapshotResponse({ status: "error", error: "x", retryable: false })).toMatchObject({ retryable: false });
  });

  it("rejects malformed payloads instead of planning on them", () => {
    expect(parseSnapshotResponse(null).ok).toBe(false);
    expect(parseSnapshotResponse({ status: "ok" }).ok).toBe(false);
    expect(parseSnapshotResponse({ status: "ok", pr: { ...pr, checks: null } }).ok).toBe(false);
    expect(parseSnapshotResponse({ status: "ok", pr: { ...pr, allowedMergeMethods: ["octopus"] } }).ok).toBe(false);
    expect(parseSnapshotResponse({ status: "ok", pr: { ...pr, state: "WEIRD" } }).ok).toBe(false);
  });
});

describe("persistence", () => {
  it("round-trips through JSON (workspace-state.json) for quick and epic sessions", () => {
    const cfg: PrAutopilotConfig = {
      mode: "auto_fix_merge",
      state: {
        ...createInitialPrAutopilotState(NOW),
        lastHeadSha: "abc",
        handledCommentIds: ["c1"],
        attemptsByKey: { "ci_failure@abc": 1 },
        streakByTrigger: { ci_failure: 1 },
        dailyCountByTrigger: { ci_failure: 1 },
        lastAction: { kind: "enqueue_fix", trigger: "ci_failure", headSha: "abc", at: NOW },
        escalation: { trigger: "review", reason: "上限", headSha: "abc" },
        notifiedReadySha: "abc",
        status: "CI 失敗を自動修正中",
      },
    };
    const saved = JSON.parse(JSON.stringify({ quickSessions: [makeQuick({ prAutopilot: cfg })], epics: [makeEpic([makeSub({ prAutopilot: cfg })])] }));
    expect(parsePrAutopilotConfig(saved.quickSessions[0].prAutopilot)).toEqual(cfg);
    expect(parsePrAutopilotConfig(saved.epics[0].items[0].prAutopilot)).toEqual(cfg);
  });

  it("drops unknown modes and repairs malformed state fields", () => {
    expect(parsePrAutopilotConfig(undefined)).toBeUndefined();
    expect(parsePrAutopilotConfig({ mode: "yolo", state: {} })).toBeUndefined();
    const repaired = parsePrAutopilotConfig({
      mode: "auto_fix",
      state: { handledCommentIds: [1, "ok"], attemptsByKey: { k: -3, j: 2 }, streakByTrigger: { bogus: 4, review: 2 }, lastAction: { kind: "nope" }, escalation: { trigger: "x" } },
    });
    expect(repaired?.mode).toBe("auto_fix");
    expect(repaired?.state.handledCommentIds).toEqual(["ok"]);
    expect(repaired?.state.attemptsByKey).toEqual({ j: 2 });
    expect(repaired?.state.streakByTrigger).toEqual({ review: 2 });
    expect(repaired?.state.lastAction).toBeUndefined();
    expect(repaired?.state.escalation).toBeUndefined();
  });

  it("keeps the config when a quick session is bundled into an epic", () => {
    const cfg = config("auto_fix");
    const item = buildBundledSubItem(makeQuick({ prAutopilot: cfg }), {
      newCode: "#9",
      repoName: "r",
      resolvedStage: "in_progress",
      nextRev: 1,
    });
    expect(item.prAutopilot).toEqual(cfg);
  });

  it("detects unchanged state so polling does not rewrite the workspace", () => {
    const s = createInitialPrAutopilotState(NOW);
    expect(isSamePrAutopilotState(s, { ...s })).toBe(true);
    expect(isSamePrAutopilotState(s, { ...s, status: "x" })).toBe(false);
  });
});

describe("notification dedupe key", () => {
  it("is stable for the same escalation and differs when trigger, head or reason change", () => {
    const esc = { trigger: "conflict" as const, reason: "r", headSha: "a" };
    expect(escalationNotifyKey("s", esc)).toBe(escalationNotifyKey("s", { ...esc }));
    expect(escalationNotifyKey("s", esc)).not.toBe(escalationNotifyKey("s", { ...esc, headSha: "b" }));
    expect(escalationNotifyKey("s", esc)).not.toBe(escalationNotifyKey("s", { ...esc, reason: "r2" }));
    expect(escalationNotifyKey("s", undefined)).toBeUndefined();
  });
});

describe("Self-Heal collision", () => {
  const live: LiveWorktreeEntry[] = [
    { branch: "feat/sub", path: "/repo/.worktrees/sub", has_conflicts: true } as unknown as LiveWorktreeEntry,
    { branch: "feat/other", path: "/repo/.worktrees/other", has_conflicts: true } as unknown as LiveWorktreeEntry,
  ];

  it("excludes sessions with autopilot on (any non-off mode) and keeps the rest", () => {
    const epics = [
      makeEpic([
        makeSub({ id: "managed", prAutopilot: config("watch") }),
        makeSub({ id: "plain", worktreeBranch: "feat/other", worktreePath: "/repo/.worktrees/other" }),
      ]),
    ];
    const targets = collectAutoHealTargets(epics, live, true);
    expect(targets.map((t) => t.targetId)).toEqual(["plain"]);
    const off = [makeEpic([makeSub({ id: "off", prAutopilot: config("off") })])];
    expect(collectAutoHealTargets(off, live, true).map((t) => t.targetId)).toEqual(["off"]);
  });
});

describe("attention queue", () => {
  const items = (sub: EpicSubItem) =>
    buildAttentionQueueItems({
      epics: [makeEpic([sub])],
      quickSessions: [],
      managedRunStates: {},
      trackers: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });

  it("keeps showing conflicts for off / watch (existing behavior unchanged)", () => {
    expect(items(makeSub()).map((i) => i.stopReason)).toEqual(["ci_or_conflict"]);
    expect(items(makeSub({ prAutopilot: config("watch") })).map((i) => i.stopReason)).toEqual(["ci_or_conflict"]);
  });

  it("hides ci/conflict while auto_fix or higher has not escalated", () => {
    expect(items(makeSub({ prAutopilot: config("auto_fix") }))).toEqual([]);
    expect(items(makeSub({ prAutopilot: config("auto_fix_merge"), health: "draft_ci_failed" }))).toEqual([]);
  });

  it("shows the item with the reason once autopilot has escalated", () => {
    const [item] = items(makeSub({ prAutopilot: config("auto_fix", true) }));
    expect(item?.stopReason).toBe("ci_or_conflict");
    expect(item?.reasonLabel).toContain("同じ原因で上限に達しました");
  });

  it("does not hide the item when autopilot cannot act (current_branch / no worktree)", () => {
    const cb = makeSub({ prAutopilot: config("auto_fix"), worktreeMode: "current_branch" });
    expect(isPrAutopilotAutoFixing(cb)).toBe(false);
    expect(items(cb)).toHaveLength(1);
    expect(items(makeSub({ prAutopilot: config("auto_fix"), worktreePath: undefined }))).toHaveLength(1);
  });

  it("does not hide the item once the PR is no longer open", () => {
    const merged = makeSub({ prAutopilot: config("auto_fix"), linkedPrs: [{ ...OPEN_PR, state: "CLOSED" }] });
    expect(items(merged)).toHaveLength(1);
  });
});
