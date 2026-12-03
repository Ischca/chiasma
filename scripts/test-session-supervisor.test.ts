import { describe, expect, it } from "bun:test";
import {
  BASE_BACKOFF_MS,
  IDLE_TIMEOUT_MS,
  MAX_AUTO_RESUMES_PER_DAY,
  MAX_PROBE_FAILURES,
  buildAttentionQueueItems,
  buildAutoResumeQueuedEntry,
  classifyDisconnectedProbeResult,
  classifySupervisorStopReason,
  evaluateSupervisorBatch,
  formatUtcDateKey,
  planAutoResumeAction,
  recordDisconnectedProbeFailure,
  resetAutoResumeProgress,
  shouldSendTurnCompletionNotification,
  shouldUpdateLastAgentEventAt,
} from "../src/lib/sessionSupervisor";
import {
  resolveEpicAggregateBadge,
  resolveQuickSessionPlacement,
  resolveSubItemPlacement,
} from "../src/lib/sessionStatus";
import type {
  EpicGroup,
  EpicSubItem,
  ProviderAuthQuotaStatus,
  QuickStandaloneSession,
} from "../src/types/kanban";

function makeSubItem(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "sub-1",
    prOrIssueCode: "#1",
    title: "Test Task",
    repo: "chiasma",
    stage: "in_progress",
    stateSummary: "",
    nextActionText: "",
    health: "ready_for_review",
    worktreeBranch: "feat/test",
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

function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "quick-1",
    title: "Quick Task",
    agent: "codex",
    stage: "in_progress",
    status: "needs_decision",
    worktreeBranch: "feat/quick",
    pulseDigest: {
      conclusionLines: [],
      blockerReason: "",
      options: [],
    },
    ...overrides,
  };
}

function makeEpic(id: string, name: string, items: EpicSubItem[]): EpicGroup {
  return {
    id,
    name,
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
    items,
    artifacts: [],
    changes: [],
  };
}

const NOW = 1_800_000_000_000;

describe("sessionSupervisor classification, guardrails, and attention queue", () => {
  it("classifies stop reasons accurately including needsHuman, idle_timeout, and no_diff_confirm", () => {
    expect(
      classifySupervisorStopReason({
        session: makeSubItem({
          pendingApproval: { requestId: "ap-1", commandOrTool: "rm", reason: "danger" },
        }),
        nowMs: NOW,
      })
    ).toBe("approval_wait");

    expect(
      classifySupervisorStopReason({
        session: makeSubItem({ health: "draft_ci_failed" }),
        nowMs: NOW,
      })
    ).toBe("ci_or_conflict");

    expect(
      classifySupervisorStopReason({
        session: makeSubItem({ health: "needs_decision", stateSummary: "接続を確認" }),
        nowMs: NOW,
      })
    ).toBe("disconnected");

    expect(
      classifySupervisorStopReason({
        session: makeSubItem({
          health: "needs_decision",
          sessionLogs: [
            { id: "u1", role: "user", timestamp: "", content: "go" },
            { id: "e1", role: "tool", timestamp: "", content: "429 rate_limit", isError: true },
          ],
        }),
        nowMs: NOW,
      })
    ).toBe("rate_limit");

    // Summary needsHuman=true triggers needs_input even without trailing '?'
    expect(
      classifySupervisorStopReason({
        session: makeSubItem({
          health: "needs_decision",
          needsHuman: true,
          sessionLogs: [
            { id: "u1", role: "user", timestamp: "", content: "go" },
            { id: "a1", role: "assistant", timestamp: "", content: "設計方針を教えてください。" },
          ],
        }),
        nowMs: NOW,
      })
    ).toBe("needs_input");

    // Bare needs_decision without concrete disconnect/rate_limit -> no_diff_confirm (not auto-resumed)
    expect(
      classifySupervisorStopReason({
        session: makeSubItem({ health: "needs_decision" }),
        nowMs: NOW,
      })
    ).toBe("no_diff_confirm");

    expect(
      classifySupervisorStopReason({
        session: makeSubItem({
          health: "running_in_worktree",
          lastAgentEventAt: NOW - IDLE_TIMEOUT_MS - 1000,
        }),
        nowMs: NOW,
      })
    ).toBe("idle_timeout");
  });

  it("escalates no_diff_confirm, needs_human, and running idle_timeout without enqueuing turns", () => {
    const noDiff = planAutoResumeAction({
      session: makeSubItem({ health: "needs_decision" }),
      managedRunStates: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(noDiff.action).toBe("escalate_human");

    const needsHuman = planAutoResumeAction({
      session: makeSubItem({ health: "needs_decision", needsHuman: true }),
      managedRunStates: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(needsHuman.action).toBe("escalate_human");

    const idleRunning = planAutoResumeAction({
      session: makeSubItem({
        health: "running_in_worktree",
        lastAgentEventAt: NOW - IDLE_TIMEOUT_MS - 5000,
      }),
      managedRunStates: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(idleRunning.action).toBe("escalate_human");
  });

  it("stays disabled by default and respects pause switch", () => {
    const sub = makeSubItem({ health: "needs_decision", stateSummary: "接続を確認" });
    expect(
      planAutoResumeAction({
        session: sub,
        managedRunStates: {},
        providerStatuses: [],
        autoResumeEnabled: false,
        autoResumePaused: false,
        nowMs: NOW,
      }).action
    ).toBe("none");

    expect(
      planAutoResumeAction({
        session: sub,
        managedRunStates: {},
        providerStatuses: [],
        autoResumeEnabled: true,
        autoResumePaused: true,
        nowMs: NOW,
      }).action
    ).toBe("none");
  });

  it("never auto-approves approval_wait, skips active managed runs, and surfaces managed needs_input", () => {
    const approvalSub = makeSubItem({
      pendingApproval: { requestId: "ap-2", commandOrTool: "git push", reason: "push" },
    });
    expect(
      planAutoResumeAction({
        session: approvalSub,
        managedRunStates: {},
        providerStatuses: [],
        autoResumeEnabled: true,
        autoResumePaused: false,
        nowMs: NOW,
      }).action
    ).toBe("escalate_human");

    const activeManaged = makeSubItem({ id: "managed-1", health: "needs_decision" });
    expect(
      planAutoResumeAction({
        session: activeManaged,
        managedRunStates: { "orchestrator:managed-1": "executing_subtask" },
        providerStatuses: [],
        autoResumeEnabled: true,
        autoResumePaused: false,
        nowMs: NOW,
      }).action
    ).toBe("skip_managed");

    // Managed session in needs_input MUST appear in Attention Queue even when autoResumeEnabled=true
    const waitingManaged = makeSubItem({ id: "managed-wait", health: "needs_decision" });
    const epic = makeEpic("ep-m", "Managed Epic", [waitingManaged]);
    const queueOn = buildAttentionQueueItems({
      epics: [epic],
      quickSessions: [],
      managedRunStates: { "goal:managed-wait": "needs_input" },
      trackers: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(queueOn.length).toBe(1);
    expect(queueOn[0]?.stopReason).toBe("needs_input");
    expect(queueOn[0]?.reasonLabel).toBe("返答待ち");
  });

  it("enforces daily cap, exponential backoff, consecutive escalation, and persisted autoResumeState", () => {
    const sub = makeSubItem({ health: "needs_decision", stateSummary: "接続を確認" });
    const dateKey = formatUtcDateKey(NOW);

    const first = planAutoResumeAction({
      session: sub,
      managedRunStates: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(first.action).toBe("enqueue_resume");

    if (first.action === "enqueue_resume") {
      // Same stop reason 2nd time -> escalate
      const second = planAutoResumeAction({
        session: sub,
        managedRunStates: {},
        providerStatuses: [],
        tracker: first.nextTracker,
        autoResumeEnabled: true,
        autoResumePaused: false,
        nowMs: NOW + BASE_BACKOFF_MS + 1000,
      });
      expect(second.action).toBe("escalate_human");
    }

    // Simulated restart: trackers map is empty {}, but session.autoResumeState is persisted!
    const persistedSub = makeSubItem({
      health: "needs_decision",
      stateSummary: "接続を確認",
      autoResumeState: {
        dateKey,
        countToday: MAX_AUTO_RESUMES_PER_DAY,
        lastAttemptAt: NOW - 1_000_000,
        consecutiveSameReason: 0,
      },
    });
    const afterRestart = planAutoResumeAction({
      session: persistedSub,
      managedRunStates: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(afterRestart.action).toBe("escalate_human");
  });

  it("waits during rate-limit cooldown and resumes after cooldown expires", () => {
    const sub = makeSubItem({
      assignedAgent: "codex",
      health: "needs_decision",
      sessionLogs: [
        { id: "u1", role: "user", timestamp: "", content: "go" },
        { id: "e1", role: "tool", timestamp: "", content: "429 rate_limit", isError: true },
      ],
    });
    const nowSec = Math.floor(NOW / 1000);
    const activeCooldown: ProviderAuthQuotaStatus[] = [
      { id: "codex", label: "Codex", available: true, logged_in: true, status_level: "cooldown", cooldown_until_epoch: nowSec + 60 },
    ];
    expect(
      planAutoResumeAction({
        session: sub,
        managedRunStates: {},
        providerStatuses: activeCooldown,
        autoResumeEnabled: true,
        autoResumePaused: false,
        nowMs: NOW,
      }).action
    ).toBe("wait_cooldown");

    const expiredCooldown: ProviderAuthQuotaStatus[] = [
      { id: "codex", label: "Codex", available: true, logged_in: true, status_level: "ok", cooldown_until_epoch: nowSec - 10 },
    ];
    const resumed = planAutoResumeAction({
      session: sub,
      managedRunStates: {},
      providerStatuses: expiredCooldown,
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(resumed.action).toBe("enqueue_resume");
    if (resumed.action === "enqueue_resume") {
      const entries = buildAutoResumeQueuedEntry({
        session: sub,
        prompt: resumed.prompt,
        auditNote: resumed.auditNote,
        nowMs: NOW,
      });
      expect(entries.length).toBe(2);
      expect(entries[0]?.content).toContain("[自動再開]");
      expect(entries[1]?.queuedTurn?.agent).toBe("codex");
    }
  });

  it("updates lastAgentEventAt only when newLogEntries is non-empty and skips busy polling sessions", () => {
    expect(shouldUpdateLastAgentEventAt([])).toBe(false);
    expect(
      shouldUpdateLastAgentEventAt([{ id: "a1", role: "assistant", timestamp: "", content: "ok" }])
    ).toBe(true);

    const sub = makeSubItem({ id: "busy-1", health: "needs_decision", stateSummary: "接続を確認" });
    const batch = evaluateSupervisorBatch({
      epics: [makeEpic("ep-b", "Busy", [sub])],
      quickSessions: [],
      managedRunStates: {},
      providerStatuses: [],
      trackers: {},
      autoResumeEnabled: true,
      autoResumePaused: false,
      isSessionBusy: (sid) => sid === "busy-1",
      nowMs: NOW,
    });
    expect(batch.disconnectedChecks.length).toBe(0);
    expect(batch.trackerChanged).toBe(false);
  });

  it("builds and sorts attention queue by blocked work count and waiting time", () => {
    const q1 = makeQuick({
      id: "q-old",
      lastAgentEventAt: NOW - 600_000,
      pendingApproval: { requestId: "ap1", commandOrTool: "rm", reason: "danger" },
    });
    const eSub = makeSubItem({
      id: "e-sub",
      lastAgentEventAt: NOW - 120_000,
      health: "draft_ci_failed",
    });
    const epic = makeEpic("ep-1", "Big Epic", [
      eSub,
      makeSubItem({ id: "e-2", stage: "todo" }),
      makeSubItem({ id: "e-3", stage: "in_progress" }),
    ]);

    const items = buildAttentionQueueItems({
      epics: [epic],
      quickSessions: [q1],
      managedRunStates: {},
      trackers: {},
      providerStatuses: [],
      autoResumeEnabled: false,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(items.length).toBe(2);
    expect(items[0]?.id).toBe("e-sub");
    expect(items[1]?.id).toBe("q-old");
  });

  it("classifies all disconnected probe outcomes and escalates repeated probe failures", () => {
    expect(
      classifyDisconnectedProbeResult({
        ok: true,
        httpStatus: 200,
        data: { process_status: "running" },
      })
    ).toEqual({ action: "resume_polling", processStatus: "running" });

    expect(
      classifyDisconnectedProbeResult({
        ok: true,
        httpStatus: 200,
        data: { process_status: "awaiting_approval" },
      })
    ).toEqual({ action: "resume_polling", processStatus: "awaiting_approval" });

    expect(
      classifyDisconnectedProbeResult({
        ok: true,
        httpStatus: 200,
        data: { process_status: "completed" },
      })
    ).toEqual({ action: "enqueue_resume", reason: "completed" });

    expect(
      classifyDisconnectedProbeResult({
        ok: true,
        httpStatus: 200,
        data: { process_status: "failed" },
      })
    ).toEqual({ action: "enqueue_resume", reason: "failed" });

    expect(
      classifyDisconnectedProbeResult({
        ok: true,
        httpStatus: 200,
        data: { process_status: "idle" },
      })
    ).toEqual({ action: "enqueue_resume", reason: "idle" });

    expect(
      classifyDisconnectedProbeResult({
        ok: false,
        httpStatus: 404,
        data: null,
      })
    ).toEqual({ action: "enqueue_resume", reason: "not_found" });

    expect(
      classifyDisconnectedProbeResult({
        ok: false,
        httpStatus: 0,
        data: null,
        fetchFailed: true,
      })
    ).toEqual({ action: "probe_failed", reason: "fetch_error" });

    expect(
      classifyDisconnectedProbeResult({
        ok: false,
        httpStatus: 503,
        data: null,
      })
    ).toEqual({ action: "probe_failed", reason: "http_503" });

    expect(
      classifyDisconnectedProbeResult({
        ok: true,
        httpStatus: 200,
        data: null,
      })
    ).toEqual({ action: "probe_failed", reason: "http_200" });

    expect(
      classifyDisconnectedProbeResult({
        ok: true,
        httpStatus: 200,
        data: { process_status: "unknown" },
      })
    ).toEqual({ action: "probe_failed", reason: "unreadable_status" });

    // Escalates after MAX_PROBE_FAILURES consecutive failures
    let tracker = recordDisconnectedProbeFailure(undefined, NOW);
    expect(tracker.escalatedToHuman).toBe(false);
    for (let i = 1; i < MAX_PROBE_FAILURES; i++) {
      tracker = recordDisconnectedProbeFailure(tracker, NOW + i * 5000);
    }
    expect(tracker.probeFailures).toBe(MAX_PROBE_FAILURES);
    expect(tracker.escalatedToHuman).toBe(true);

    const sub = makeSubItem({ health: "needs_decision", stateSummary: "接続を確認" });
    const afterProbeEscalate = planAutoResumeAction({
      session: sub,
      managedRunStates: {},
      providerStatuses: [],
      tracker,
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW + 60_000,
    });
    expect(afterProbeEscalate.action).toBe("escalate_human");
  });

  it("does not schedule a second disconnected check while verification is in flight", () => {
    const disconnectedSub = makeSubItem({
      id: "sub-disc",
      health: "needs_decision",
      stateSummary: "接続を確認",
    });
    const epic = makeEpic("ep-disc", "Disc Epic", [disconnectedSub]);

    const verifyingSet = new Set<string>(["sub-disc"]);
    const batchWhileVerifying = evaluateSupervisorBatch({
      epics: [epic],
      quickSessions: [],
      managedRunStates: {},
      providerStatuses: [],
      trackers: {},
      autoResumeEnabled: true,
      autoResumePaused: false,
      isSessionBusy: (sid) => verifyingSet.has(sid),
      nowMs: NOW,
    });
    expect(batchWhileVerifying.disconnectedChecks.length).toBe(0);

    verifyingSet.delete("sub-disc");
    const batchAfterVerify = evaluateSupervisorBatch({
      epics: [epic],
      quickSessions: [],
      managedRunStates: {},
      providerStatuses: [],
      trackers: {},
      autoResumeEnabled: true,
      autoResumePaused: false,
      isSessionBusy: (sid) => verifyingSet.has(sid),
      nowMs: NOW,
    });
    expect(batchAfterVerify.disconnectedChecks.length).toBe(1);
  });

  it("resets consecutive failure and escalation on progress while preserving daily cap", () => {
    const sub = makeSubItem({ health: "needs_decision", stateSummary: "接続を確認" });
    const first = planAutoResumeAction({
      session: sub,
      managedRunStates: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(first.action).toBe("enqueue_resume");
    if (first.action !== "enqueue_resume") return;

    // Successful turn / human reply resets consecutiveSameReason & escalatedToHuman, keeps countToday
    const resetTracker = resetAutoResumeProgress(
      { ...first.nextTracker, escalatedToHuman: true },
      NOW + 1000
    );
    expect(resetTracker?.consecutiveSameReason).toBe(0);
    expect(resetTracker?.escalatedToHuman).toBe(false);
    expect(resetTracker?.countToday).toBe(1);

    // Same stop reason after a successful turn is NOT treated as consecutive
    const secondAfterSuccess = planAutoResumeAction({
      session: sub,
      managedRunStates: {},
      providerStatuses: [],
      tracker: resetTracker,
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW + BASE_BACKOFF_MS * 2 + 1000,
    });
    expect(secondAfterSuccess.action).toBe("enqueue_resume");

    // Daily cap is still enforced even after resetAutoResumeProgress
    const cappedAfterReset = resetAutoResumeProgress(
      {
        dateKey: formatUtcDateKey(NOW),
        countToday: MAX_AUTO_RESUMES_PER_DAY,
        lastAttemptAt: NOW - 1000,
        consecutiveSameReason: 1,
        lastStopReason: "disconnected",
        escalatedToHuman: true,
      },
      NOW
    );
    const blockedByCap = planAutoResumeAction({
      session: sub,
      managedRunStates: {},
      providerStatuses: [],
      tracker: cappedAfterReset,
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW + 1_000_000,
    });
    expect(blockedByCap.action).toBe("escalate_human");
  });

  it("suppresses completion notification when turn enters attention state", () => {
    expect(
      shouldSendTurnCompletionNotification({
        isManagedWorker: false,
        notifyNeedsDecisionOnly: false,
        finalStatus: "completed",
        stopReason: "none",
      })
    ).toBe(true);

    expect(
      shouldSendTurnCompletionNotification({
        isManagedWorker: false,
        notifyNeedsDecisionOnly: false,
        finalStatus: "completed",
        stopReason: "needs_input",
      })
    ).toBe(false);

    expect(
      shouldSendTurnCompletionNotification({
        isManagedWorker: false,
        notifyNeedsDecisionOnly: false,
        finalStatus: "completed",
        stopReason: "no_diff",
      })
    ).toBe(false);

    expect(
      shouldSendTurnCompletionNotification({
        isManagedWorker: false,
        notifyNeedsDecisionOnly: false,
        finalStatus: "failed",
        stopReason: "error",
      })
    ).toBe(false);

    expect(
      shouldSendTurnCompletionNotification({
        isManagedWorker: true,
        notifyNeedsDecisionOnly: false,
        finalStatus: "completed",
        stopReason: "none",
      })
    ).toBe(false);
  });

  it("surfaces legacy ready_for_review executed card without diff in both attention lane and queue without auto-resume", () => {
    const legacyNoDiff = makeSubItem({
      id: "legacy-no-diff",
      stage: "in_progress",
      health: "ready_for_review",
      stateSummary: "CLI実行完了・差分確認可能",
      additions: 0,
      deletions: 0,
      sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: "確認して" }],
    });
    expect(resolveSubItemPlacement(legacyNoDiff).lane).toBe("attention");
    expect(classifySupervisorStopReason({ session: legacyNoDiff, nowMs: NOW })).toBe("no_diff_confirm");

    const plan = planAutoResumeAction({
      session: legacyNoDiff,
      managedRunStates: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(plan.action).toBe("escalate_human");

    const queue = buildAttentionQueueItems({
      epics: [makeEpic("ep-legacy", "Legacy Epic", [legacyNoDiff])],
      quickSessions: [],
      managedRunStates: {},
      trackers: {},
      providerStatuses: [],
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(queue.map((q) => q.id)).toEqual(["legacy-no-diff"]);
  });

  it("includes every sub-item and quick-session placed in attention lane in the attention queue", () => {
    const subItems: EpicSubItem[] = [
      makeSubItem({ id: "att-question", stage: "in_progress", health: "needs_decision", needsHuman: true }),
      makeSubItem({
        id: "att-approval",
        stage: "in_progress",
        health: "needs_decision",
        pendingApproval: { requestId: "ap-1", commandOrTool: "rm -rf tmp", reason: "danger" },
      }),
      makeSubItem({
        id: "att-error",
        stage: "in_progress",
        health: "needs_decision",
        sessionLogs: [{ id: "e1", role: "tool", timestamp: "", content: "exit 1", isError: true }],
      }),
      makeSubItem({
        id: "att-rate",
        stage: "in_progress",
        health: "needs_decision",
        sessionLogs: [{ id: "e2", role: "tool", timestamp: "", content: "429 rate_limit", isError: true }],
      }),
      makeSubItem({
        id: "att-disc",
        stage: "in_progress",
        health: "needs_decision",
        stateSummary: "実行状態を確認できません（接続を確認）",
      }),
      makeSubItem({
        id: "att-nodiff",
        stage: "in_progress",
        health: "ready_for_review",
        stateSummary: "CLI実行完了・差分確認可能",
        sessionLogs: [{ id: "u2", role: "user", timestamp: "", content: "run" }],
      }),
      makeSubItem({ id: "ok-review", stage: "in_progress", health: "ready_for_review", additions: 5 }),
    ];
    const quick = makeQuick({
      id: "att-quick-nodiff",
      stage: "in_progress",
      status: "idle",
      summary: "CLI実行完了・差分確認可能",
      sessionLogs: [{ id: "qu1", role: "user", timestamp: "", content: "run" }],
    });

    const epic = makeEpic("ep-all", "All Cases", subItems);
    const expectedIds = [
      ...subItems.filter((i) => resolveSubItemPlacement(i).lane === "attention").map((i) => i.id),
      ...(resolveQuickSessionPlacement(quick).lane === "attention" ? [quick.id] : []),
    ].sort();

    const queue = buildAttentionQueueItems({
      epics: [epic],
      quickSessions: [quick],
      managedRunStates: {},
      trackers: {},
      providerStatuses: [],
      autoResumeEnabled: false,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(queue.map((q) => q.id).sort()).toEqual(expectedIds);
    expect(resolveEpicAggregateBadge(epic).badgeText).toBe("要対応 6件");
  });
});
