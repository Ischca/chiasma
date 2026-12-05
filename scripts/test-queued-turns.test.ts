import { describe, expect, it } from "bun:test";
import {
  dequeueTargetTurnForImmediateSend,
  describeQueuedBubble,
  formatRunElapsed,
  reduceTurnDispatch,
  restoreQueuedTurnEntry,
  findNextQueuedTurnEntry,
  planImmediateQueuedTurnSend,
  resolveComposerActivityLabel,
  resolveComposerStatusLabel,
  resolveQueuedTurnBlocker,
  resolveRunActivity,
  resolveTurnDeliveryPhase,
  RUN_QUIET_NOTICE_MS,
  TURN_START_SLOW_MS,
  TURN_START_STALL_MS,
  type ComposerActivityInput,
  type QueuedTurnBlockerInput,
} from "../src/lib/queuedTurns";
import type { SessionLogEntry } from "../src/types/kanban";

function makeQueuedEntry(
  id: string,
  content: string,
  afterOrchestrator?: string
): SessionLogEntry {
  return {
    id,
    role: "user",
    timestamp: "",
    content,
    queuedTurn: {
      agent: "claude_code",
      modelId: "claude-opus-5-5",
      effort: "high",
      approval: "auto_approve",
      subagent: {
        agent: "claude_code",
        modelId: "claude-sonnet-5-5",
        effort: "medium",
      },
      ...(afterOrchestrator ? { afterOrchestrator } : {}),
    },
  };
}

describe("queuedTurns immediate send & queue drain", () => {
  it("plans interrupt_and_run uniformly across all 3 providers while running", () => {
    for (const agent of ["claude_code", "codex", "antigravity"] as const) {
      expect(
        planImmediateQueuedTurnSend({
          agent,
          isRunning: true,
          hasActiveManagedRun: false,
          hasDirectTurnInFlight: false,
          hasActivePoller: false,
        })
      ).toEqual({ mode: "interrupt_and_run", interruptRunningTurn: true });
    }
  });

  it("plans interrupt_and_run when managed run or poller is active", () => {
    expect(
      planImmediateQueuedTurnSend({
        agent: "codex",
        isRunning: false,
        hasActiveManagedRun: true,
        hasDirectTurnInFlight: false,
        hasActivePoller: false,
      })
    ).toEqual({ mode: "interrupt_and_run", interruptRunningTurn: true });

    expect(
      planImmediateQueuedTurnSend({
        agent: "antigravity",
        isRunning: false,
        hasActiveManagedRun: false,
        hasDirectTurnInFlight: false,
        hasActivePoller: true,
      })
    ).toEqual({ mode: "interrupt_and_run", interruptRunningTurn: true });
  });

  it("plans run_immediately when session is idle", () => {
    expect(
      planImmediateQueuedTurnSend({
        agent: "claude_code",
        isRunning: false,
        hasActiveManagedRun: false,
        hasDirectTurnInFlight: false,
        hasActivePoller: false,
      })
    ).toEqual({ mode: "run_immediately", interruptRunningTurn: false });
  });

  it("dequeues only the target turn while preserving order of remaining queued turns", () => {
    const logs: SessionLogEntry[] = [
      { id: "u-0", role: "user", timestamp: "", content: "initial" },
      makeQueuedEntry("q-1", "first queued", "orch-1"),
      makeQueuedEntry("q-2", "second queued", "orch-1"),
      makeQueuedEntry("q-3", "third queued"),
    ];

    const updated = dequeueTargetTurnForImmediateSend(logs, "q-2", {
      interruptedRunningTurn: true,
    });

    expect(updated.map((e) => e.id)).toEqual(["u-0", "q-1", "q-2", "q-3"]);
    expect(updated[2]?.queuedTurn).toBeUndefined();
    expect(updated[1]?.queuedTurn).toBeDefined();
    expect(updated[1]?.queuedTurn?.afterOrchestrator).toBeUndefined();
    expect(updated[3]?.queuedTurn).toBeDefined();

    const nextToDrain = findNextQueuedTurnEntry(updated);
    expect(nextToDrain?.id).toBe("q-1");
  });

  it("also clears queuedTurn matching lastStartedRequest after stop", () => {
    const logs: SessionLogEntry[] = [
      makeQueuedEntry("q-1", "already started on backend"),
      makeQueuedEntry("q-2", "send immediately target"),
      makeQueuedEntry("q-3", "still waiting"),
    ];

    const updated = dequeueTargetTurnForImmediateSend(logs, "q-2", {
      interruptedRunningTurn: true,
      lastStartedRequest: "q-1-fresh",
    });

    expect(updated[0]?.queuedTurn).toBeUndefined();
    expect(updated[1]?.queuedTurn).toBeUndefined();
    expect(updated[2]?.queuedTurn).toBeDefined();
    expect(findNextQueuedTurnEntry(updated)?.id).toBe("q-3");
  });
});

const idleBlockerInput: QueuedTurnBlockerInput = {
  isSessionRunning: false,
  hasDirectTurnInFlight: false,
  hasActivePoller: false,
  stopRequested: false,
  hasUnresolvedApproval: false,
};

describe("resolveQueuedTurnBlocker", () => {
  it("returns null when nothing blocks", () => {
    expect(resolveQueuedTurnBlocker(idleBlockerInput)).toBeNull();
    expect(resolveQueuedTurnBlocker({ ...idleBlockerInput, orchestratorStatus: "completed" })).toBeNull();
  });

  it("matches each existing skip condition", () => {
    const cases: Array<[Partial<QueuedTurnBlockerInput>, string]> = [
      [{ isSessionRunning: true }, "running"],
      [{ orchestratorStatus: "working" }, "managed_run"],
      [{ goalStatus: "retrying" }, "managed_run"],
      [{ orchestratorStatus: "needs_input" }, "managed_waiting"],
      [{ goalStatus: "approval_wait" }, "managed_waiting"],
      [{ orchestratorStatus: "queued" }, "managed_waiting"],
      [{ hasDirectTurnInFlight: true }, "turn_in_flight"],
      [{ hasActivePoller: true }, "stream_attached"],
      [{ stopRequested: true }, "stopping"],
      [{ hasUnresolvedApproval: true }, "pending_approval"],
    ];
    for (const [patch, expected] of cases) {
      expect(resolveQueuedTurnBlocker({ ...idleBlockerInput, ...patch })).toBe(expected as never);
    }
  });
});

const T0 = 1_000_000;
const baseActivity: ComposerActivityInput = {
  stopping: false,
  running: false,
  phase: { phase: "none", label: "", canSendNow: false },
  needsDecision: false,
  managedPlanQueued: false,
  pendingTurnCount: 0,
  hasLogs: true,
};

describe("resolveTurnDeliveryPhase", () => {
  const base = { queuedTurnId: "t1", blocker: null, isSessionRunning: false, now: T0 + 1000 };

  it("none without queued turn", () => {
    expect(resolveTurnDeliveryPhase({ ...base, queuedTurnId: undefined }).phase).toBe("none");
  });

  it("starting while awaiting run response, canSendNow false, slow label past threshold", () => {
    const dispatch = { turnId: "t1", state: "starting" as const, since: T0 };
    const early = resolveTurnDeliveryPhase({ ...base, dispatch });
    expect(early).toMatchObject({ phase: "starting", label: "開始中…", canSendNow: false });
    const slow = resolveTurnDeliveryPhase({ ...base, dispatch, now: T0 + TURN_START_SLOW_MS + 1 });
    expect(slow).toMatchObject({ phase: "starting", label: "開始が遅れています", canSendNow: false });
  });

  it("ignores dispatch for another turn", () => {
    const dispatch = { turnId: "other", state: "starting" as const, since: T0 };
    expect(resolveTurnDeliveryPhase({ ...base, dispatch }).phase).toBe("queued");
  });

  it("busy(process) without client running is blocked then stalled", () => {
    const dispatch = { turnId: "t1", state: "busy" as const, since: T0, reason: "process" as const };
    expect(resolveTurnDeliveryPhase({ ...base, dispatch })).toMatchObject({
      phase: "blocked",
      label: "前の実行がまだ動いています",
    });
    expect(
      resolveTurnDeliveryPhase({ ...base, dispatch, now: T0 + TURN_START_STALL_MS + 1 })
    ).toMatchObject({ phase: "stalled", label: "開始できていません" });
  });

  it("never stalls while waiting for a visibly running turn", () => {
    const dispatch = { turnId: "t1", state: "busy" as const, since: T0, reason: "process" as const };
    const result = resolveTurnDeliveryPhase({
      ...base,
      dispatch,
      isSessionRunning: true,
      blocker: "running",
      now: T0 + TURN_START_STALL_MS * 10,
    });
    expect(result.phase).toBe("blocked");
    const noDispatch = resolveTurnDeliveryPhase({
      ...base,
      isSessionRunning: true,
      blocker: "running",
      waitingSince: T0,
      now: T0 + TURN_START_STALL_MS * 10,
    });
    expect(noDispatch).toMatchObject({ phase: "blocked", label: "前の実行の完了待ち" });
  });

  it("busy without reason uses generic label; orchestrator reason is labelled", () => {
    expect(
      resolveTurnDeliveryPhase({
        ...base,
        isSessionRunning: true,
        blocker: "running",
        dispatch: { turnId: "t1", state: "busy", since: T0 },
      }).label
    ).toBe("実行の完了待ち");
    expect(
      resolveTurnDeliveryPhase({
        ...base,
        isSessionRunning: true,
        blocker: "running",
        dispatch: { turnId: "t1", state: "busy", since: T0, reason: "orchestrator" },
      }).label
    ).toBe("自動実行の完了待ち");
  });

  it("ref-only blocker becomes stalled past threshold", () => {
    const result = resolveTurnDeliveryPhase({
      ...base,
      blocker: "stream_attached",
      waitingSince: T0,
      now: T0 + TURN_START_STALL_MS + 1,
    });
    expect(result.phase).toBe("stalled");
  });
});

describe("resolveComposerActivityLabel", () => {
  const startingPhase = resolveTurnDeliveryPhase({
    queuedTurnId: "t1",
    dispatch: { turnId: "t1", state: "starting", since: T0 },
    blocker: null,
    isSessionRunning: false,
    now: T0,
  });

  it("manually stopped session shows 開始中… right after send, not 停止済み", () => {
    const input = { ...baseActivity, summary: "実行停止: ユーザー操作", phase: startingPhase, pendingTurnCount: 1 };
    expect(resolveComposerActivityLabel(input)).toBe("開始中…");
    expect(resolveComposerStatusLabel(input)).toBe("開始中… · 送信待ち 1件");
  });

  it("needs_decision with new queued turn does not show 確認待ち", () => {
    const queued = resolveTurnDeliveryPhase({
      queuedTurnId: "t1",
      blocker: null,
      isSessionRunning: false,
      now: T0,
    });
    const input = { ...baseActivity, needsDecision: true, phase: queued, pendingTurnCount: 1 };
    expect(resolveComposerActivityLabel(input)).not.toBe("確認待ち");
    expect(resolveComposerStatusLabel(input)).toBe("送信待ち 1件");
  });

  it("keeps priority and fallbacks without queued turns", () => {
    expect(resolveComposerActivityLabel({ ...baseActivity, stopping: true, running: true })).toBe("停止中…");
    expect(resolveComposerActivityLabel({ ...baseActivity, running: true })).toBe("実行中");
    expect(resolveComposerActivityLabel({ ...baseActivity, summary: "実行状態を確認できません" })).toBe("接続確認中");
    expect(resolveComposerActivityLabel({ ...baseActivity, needsDecision: true })).toBe("確認待ち");
    expect(resolveComposerActivityLabel({ ...baseActivity, managedPlanQueued: true })).toBe("計画の順番待ち");
    expect(resolveComposerActivityLabel({ ...baseActivity, summary: "実行停止" })).toBe("停止済み");
    expect(resolveComposerActivityLabel(baseActivity)).toBe("完了");
    expect(resolveComposerActivityLabel({ ...baseActivity, hasLogs: false })).toBe("待機中");
  });
});

describe("backend busy immediate send & run activity", () => {
  it("plans interrupt_and_run when backend reports busy", () => {
    expect(
      planImmediateQueuedTurnSend({
        agent: "claude_code",
        isRunning: false,
        hasActiveManagedRun: false,
        hasDirectTurnInFlight: false,
        hasActivePoller: false,
        backendBusy: true,
      })
    ).toEqual({ mode: "interrupt_and_run", interruptRunningTurn: true });
  });

  it("reports elapsed and quiet notice", () => {
    expect(resolveRunActivity({ now: T0 }).quietNotice).toBeUndefined();
    const quiet = resolveRunActivity({
      runStartedAt: T0,
      lastAgentEventAt: T0 + 10_000,
      now: T0 + 10_000 + RUN_QUIET_NOTICE_MS,
    });
    expect(quiet.elapsedMs).toBe(10_000 + RUN_QUIET_NOTICE_MS);
    expect(quiet.quietNotice).toBe("30秒間更新なし");
    expect(resolveRunActivity({ runStartedAt: T0, lastAgentEventAt: T0 + 1000, now: T0 + 2000 }).quietNotice).toBeUndefined();
  });
});

describe("turn dispatch wiring helpers", () => {
  it("keeps the busy state and since across the drain re-sends, without changing the reference", () => {
    const busy = reduceTurnDispatch({}, "s", { type: "busy", turnId: "t", now: 100, reason: "process" });
    const restarted = reduceTurnDispatch(busy, "s", { type: "start", turnId: "t", now: 1100 });
    expect(restarted).toBe(busy);
    const again = reduceTurnDispatch(restarted, "s", { type: "busy", turnId: "t", now: 2100, reason: "process" });
    expect(again).toBe(busy);
    const changed = reduceTurnDispatch(again, "s", { type: "busy", turnId: "t", now: 3100, reason: "goal" });
    expect(changed["s"]?.since).toBe(100);
    expect(changed["s"]?.reason).toBe("goal");
  });

  it("starts, runs and clears per session", () => {
    const starting = reduceTurnDispatch({}, "s", { type: "start", turnId: "t", now: 1 });
    expect(starting["s"]?.state).toBe("starting");
    const running = reduceTurnDispatch(starting, "s", { type: "running", turnId: "t", now: 2 });
    expect(running["s"]).toEqual({ turnId: "t", state: "running", since: 2 });
    expect(reduceTurnDispatch(running, "s", { type: "clear" })).toEqual({});
    expect(reduceTurnDispatch({}, "s", { type: "clear" })).toEqual({});
  });

  it("describes the queued bubble per phase and hides send-now while starting", () => {
    const base = { blocker: null, isSessionRunning: false, queuedTurnId: "t" } as const;
    expect(describeQueuedBubble(undefined, 0)).toMatchObject({ kind: "queued", label: "送信待ち", canSendNow: true });
    const starting = describeQueuedBubble({ ...base, dispatch: { turnId: "t", state: "starting", since: 0 } }, 1000);
    expect(starting).toMatchObject({ kind: "starting", label: "開始中…", canSendNow: false });
    const other = describeQueuedBubble({ ...base, queuedTurnId: "t", dispatch: { turnId: "x", state: "starting", since: 0 } }, 1000);
    expect(other.kind).toBe("queued");
  });

  it("restores queuedTurn only on the dequeued target", () => {
    const entry = makeQueuedEntry("t", "hi");
    const queuedTurn = entry.queuedTurn;
    if (!queuedTurn) throw new Error("fixture");
    const dequeued = dequeueTargetTurnForImmediateSend([entry], "t");
    expect(dequeued[0]?.queuedTurn).toBeUndefined();
    expect(restoreQueuedTurnEntry(dequeued, "t", queuedTurn)[0]?.queuedTurn).toBe(queuedTurn);
  });

  it("formats elapsed time", () => {
    expect(formatRunElapsed(5_000)).toBe("5秒");
    expect(formatRunElapsed(72_000)).toBe("1分12秒");
  });
});
