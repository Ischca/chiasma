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
import {
  findLatestErrorSinceLastUser,
  hasAssistantReplySinceLastUser,
  resolveSessionStopReasonFor,
} from "../src/lib/sessionStatus";
import { AUTH_REQUIRED_SUMMARY, resolveManagedRunStatus } from "../src/lib/providerAuth";
import { describeExecutionError } from "../src/lib/executionError";
import { buildAttentionQueueItems } from "../src/lib/sessionSupervisor";
import { isAssistantReplyEntry, processIncomingStreamEvents } from "../src/lib/sessionStream";
import type { EpicGroup, QuickStandaloneSession, SessionLogEntry } from "../src/types/kanban";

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

describe("unified failure, waiting, and completion states across modes", () => {
  it("never shows 完了 when latest turn failed (missing workdir, inference error, auth expired, or waiting)", () => {
    expect(
      resolveComposerActivityLabel({ ...baseActivity, stopReason: "error", hasLatestFailure: true })
    ).toBe("エラー停止");
    expect(
      resolveComposerActivityLabel({ ...baseActivity, hasLatestFailure: true })
    ).toBe("エラー停止");
    expect(
      resolveComposerActivityLabel({ ...baseActivity, stopReason: "auth_required" })
    ).toBe("認証待ち");
    expect(
      resolveComposerActivityLabel({ ...baseActivity, stopReason: "needs_input" })
    ).toBe("返答待ち");
    expect(
      resolveComposerActivityLabel({ ...baseActivity, stopReason: "approval_wait" })
    ).toBe("承認待ち");
    expect(
      resolveComposerActivityLabel({ ...baseActivity, stopReason: "none", hasLatestFailure: false })
    ).toBe("完了");
  });

  it("clears stale error once a newer user turn or turn_completed resolves it", () => {
    const failedLogs: SessionLogEntry[] = [
      { id: "u1", role: "user", timestamp: "10:00", content: "run" },
      { id: "e1", role: "assistant", timestamp: "10:01", content: "ENOENT: worktree missing", isError: true, eventKind: "turn_failed" },
    ];
    expect(findLatestErrorSinceLastUser(failedLogs)?.id).toBe("e1");

    const resolvedLogs: SessionLogEntry[] = [
      ...failedLogs,
      { id: "c1", role: "tool", timestamp: "10:02", content: "done", eventKind: "turn_completed" },
    ];
    expect(findLatestErrorSinceLastUser(resolvedLogs)).toBeUndefined();

    const retriedLogs: SessionLogEntry[] = [
      ...failedLogs,
      { id: "u2", role: "user", timestamp: "10:03", content: "retry" },
      { id: "a2", role: "assistant", timestamp: "10:04", content: "ok" },
    ];
    expect(findLatestErrorSinceLastUser(retriedLogs)).toBeUndefined();
  });

  it("keeps Quick Session, Epic, Orchestrator, and Goal consistent with attention queue and auto-resume", () => {
    const qsError: QuickStandaloneSession = {
      id: "qs-err",
      title: "Quick Workdir Missing",
      agent: "claude_code",
      status: "idle",
      summary: "作業ディレクトリが存在しません",
      worktreeBranch: "feat/x",
      worktreePath: "/tmp/missing",
      updatedAtRank: 1000,
      lastAgentEventAt: 1000,
      pulseDigest: { summary: "", blockerReason: "ENOENT: worktree missing", nextStep: "", options: [] },
      sessionLogs: [
        { id: "u1", role: "user", timestamp: "10:00", content: "go" },
        { id: "e1", role: "assistant", timestamp: "10:01", content: "ENOENT: worktree missing", isError: true, eventKind: "turn_failed" },
      ],
    };

    const epicAuth: EpicGroup = {
      id: "ep-1",
      name: "Epic Auth",
      createdAt: "2026-01-01",
      items: [
        {
          id: "sub-auth",
          epicId: "ep-1",
          title: "Sub Auth Expired",
          assignedAgent: "codex",
          stage: "in_progress",
          health: "needs_decision",
          worktreeBranch: "feat/y",
          worktreePath: "/tmp/y",
          stateSummary: "401 Unauthorized: please login",
          nextActionText: "再ログイン",
          updatedAtRank: 2000,
          lastAgentEventAt: 2000,
          pulseDigest: { summary: "", blockerReason: "401 Unauthorized", nextStep: "", options: [] },
          sessionLogs: [
            { id: "u1", role: "user", timestamp: "10:00", content: "go" },
            { id: "e1", role: "assistant", timestamp: "10:01", content: "401 Unauthorized", isError: true, eventKind: "turn_failed" },
          ],
        },
      ],
    };

    const managedRunStates: Record<string, string> = {
      "orchestrator:qs-err": "failed",
      "goal:sub-auth": "auth_required",
    };

    expect(resolveSessionStopReasonFor(qsError, managedRunStates)).toBe("error");
    expect(resolveSessionStopReasonFor(epicAuth.items[0]!, managedRunStates)).toBe("auth_required");

    const attention = buildAttentionQueueItems({
      epics: [epicAuth],
      quickSessions: [qsError],
      managedRunStates,
      trackers: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: true,
      nowMs: 10_000,
    });
    expect(attention.map((a) => [a.id, a.stopReason])).toEqual([
      ["qs-err", "cli_error"],
      ["sub-auth", "auth_required"],
    ]);
  });

  it("processIncomingStreamEvents 経由で途中 tool_result 失敗後の正常終了・ユーザー入力のみ・未解消 turn_failed を区別する", () => {
    const baseInput: ComposerActivityInput = {
      stopping: false,
      running: false,
      phase: { phase: "none" },
      needsDecision: false,
      managedPlanQueued: false,
      pendingTurnCount: 0,
      hasLogs: true,
    };

    const recoveredStream = processIncomingStreamEvents({
      sessionId: "s-recovered",
      rawEvents: [
        { kind: "tool_result", text: "exit status 1", is_error: true },
        { kind: "assistant", text: "別の方法で修正し、テストが通りました。" },
        { kind: "turn_completed", text: "done" },
      ],
    });
    const recoveredLogs: SessionLogEntry[] = [
      { id: "u1", role: "user", timestamp: "10:00", content: "直して" },
      ...recoveredStream.newLogEntries,
    ];
    expect(findLatestErrorSinceLastUser(recoveredLogs)).toBeUndefined();
    const recoveredHasReply = recoveredLogs.some((e) => isAssistantReplyEntry(e) && !e.isError);
    expect(recoveredHasReply).toBe(true);
    expect(
      resolveComposerActivityLabel({
        ...baseInput,
        stopReason: "none",
        hasLatestFailure: false,
        hasAssistantReply: recoveredHasReply,
      })
    ).toBe("完了");

    const userOnlyLogs: SessionLogEntry[] = [
      { id: "u2", role: "user", timestamp: "10:05", content: "確認中" },
    ];
    expect(findLatestErrorSinceLastUser(userOnlyLogs)).toBeUndefined();
    expect(
      resolveComposerActivityLabel({
        ...baseInput,
        stopReason: "none",
        hasLatestFailure: false,
        hasAssistantReply: false,
        isCompleted: false,
      })
    ).toBe("待機中");

    const failedStream = processIncomingStreamEvents({
      sessionId: "s-failed",
      rawEvents: [
        { kind: "tool_result", text: "command failed", is_error: true },
        { kind: "turn_failed", text: "API 500 Internal Server Error", is_error: true },
      ],
    });
    const failedLogs: SessionLogEntry[] = [
      { id: "u3", role: "user", timestamp: "10:10", content: "実行して" },
      ...failedStream.newLogEntries,
    ];
    const latestFail = findLatestErrorSinceLastUser(failedLogs);
    expect(latestFail?.eventKind).toBe("turn_failed");
    expect(
      resolveComposerActivityLabel({
        ...baseInput,
        stopReason: "none",
        hasLatestFailure: Boolean(latestFail),
        hasAssistantReply: false,
      })
    ).toBe("エラー停止");

    const needsInputSession: QuickStandaloneSession = {
      id: "qs-question",
      title: "Question",
      agent: "codex",
      status: "idle",
      worktreeBranch: "feat/q",
      worktreePath: "/tmp/q",
      summary: "どちらにしますか？",
      updatedAtRank: 1000,
      lastAgentEventAt: 1000,
      sessionLogs: [
        { id: "u4", role: "user", timestamp: "10:15", content: "進めて" },
        { id: "a4", role: "assistant", timestamp: "10:16", content: "AとBのどちらにしますか？" },
      ],
    };
    const needsInputStop = resolveSessionStopReasonFor(needsInputSession, {});
    expect(needsInputStop).toBe("needs_input");
    expect(
      resolveComposerActivityLabel({
        ...baseInput,
        stopReason: needsInputStop,
        hasLatestFailure: false,
      })
    ).toBe("返答待ち");
  });

  it("Orchestrator 起動失敗・回答必須・認証切れ・再開成功・複数ターン最新判定を正しく判別する", () => {
    const launchFailStatus = resolveManagedRunStatus({
      status: "needs_input",
      last_error: "codex launch failed: binary missing",
      resume_requires_answer: false,
    });
    expect(launchFailStatus).toBe("failed");

    const answerRequiredStatus = resolveManagedRunStatus({
      status: "needs_input",
      last_error: "",
      resume_requires_answer: true,
    });
    expect(answerRequiredStatus).toBe("needs_input");

    const authExpiredStatus = resolveManagedRunStatus({
      status: "needs_input",
      last_error: "401 Unauthorized",
      resume_requires_answer: false,
    });
    expect(authExpiredStatus).toBe("auth_required");
    expect(describeExecutionError(AUTH_REQUIRED_SUMMARY).kind).toBe("auth");

    expect(resolveManagedRunStatus({ status: "completed", last_error: "", resume_requires_answer: false })).toBe(
      "completed"
    );

    const qsOrch: QuickStandaloneSession = {
      id: "qs-orch-fail",
      title: "Orch Launch Fail",
      agent: "codex",
      status: "idle",
      worktreeBranch: "feat/orch",
      worktreePath: "/tmp/orch",
      summary: "",
      updatedAtRank: 1000,
      lastAgentEventAt: 1000,
      sessionLogs: [{ id: "u1", role: "user", timestamp: "12:00", content: "進めて" }],
    };

    const failStop = resolveSessionStopReasonFor(qsOrch, {
      "orchestrator:qs-orch-fail": launchFailStatus,
    });
    expect(failStop).toBe("error");
    expect(
      resolveComposerActivityLabel({
        stopping: false,
        running: false,
        phase: { phase: "none" },
        needsDecision: false,
        managedPlanQueued: false,
        pendingTurnCount: 0,
        hasLogs: true,
        stopReason: failStop,
      })
    ).toBe("エラー停止");

    const multiTurnLogs: SessionLogEntry[] = [
      { id: "u1", role: "user", timestamp: "12:00", content: "最初" },
      { id: "a1", role: "assistant", timestamp: "12:01", content: "完了しました", eventKind: "agent_message" },
      { id: "u2", role: "user", timestamp: "12:02", content: "追加の依頼" },
    ];
    expect(hasAssistantReplySinceLastUser(multiTurnLogs)).toBe(false);
    expect(
      resolveComposerActivityLabel({
        stopping: false,
        running: false,
        phase: { phase: "none" },
        needsDecision: false,
        managedPlanQueued: false,
        pendingTurnCount: 0,
        hasLogs: true,
        stopReason: "none",
        hasLatestFailure: false,
        hasAssistantReply: hasAssistantReplySinceLastUser(multiTurnLogs),
        isCompleted: false,
      })
    ).toBe("待機中");
  });
});
