import { describe, expect, it } from "bun:test";
import {
  dequeueTargetTurnForImmediateSend,
  findNextQueuedTurnEntry,
  planImmediateQueuedTurnSend,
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
