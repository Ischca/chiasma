import { describe, expect, test } from "bun:test";
import {
  deriveChiaActivityState,
  type ChiaBotsResponse,
  type ChiaStatusResponse,
} from "../src/lib/chia";
import type { ResidentStatusResponse } from "../src/lib/residentAgent";

function makeChiaStatus(overrides: Partial<ChiaStatusResponse> = {}): ChiaStatusResponse {
  return {
    status: "ok",
    name: "Chia",
    builtIn: true,
    paused: false,
    appearance: {
      baseShape: "prism",
      bgColor: "indigo",
      outfit: "collar",
      accessory: "antenna",
    },
    decision: {
      evaluatedAtEpoch: 1000,
      state: "monitoring",
      summary: "監視中",
      candidateCount: 0,
      permittedProjectCount: 1,
    },
    candidates: [],
    history: [],
    ...overrides,
  };
}

function makeResidentStatus(enabled = true, paused = false, inFlight = false): ResidentStatusResponse {
  return {
    status: "ok",
    paused,
    projects: [
      {
        projectId: "p1",
        projectName: "Project 1",
        enabled,
        permission: "auto_fix",
        autoWorktreeReclaim: false,
        inFlight,
        lastTickEpoch: 1000,
        lastOutcome: "idle",
        consecutiveFailures: 0,
        nextAllowedTickEpoch: 0,
        watchedPrCount: 0,
        watchedIssueCount: 0,
        interruptedCount: 0,
        incompleteCount: 0,
        attentionCount: 0,
      },
    ],
  };
}

const RUNNING_BOTS: ChiaBotsResponse = {
  status: "ok",
  bots: [],
  tasks: [
    {
      id: "t1",
      planId: "plan1",
      botId: "bot1",
      projectId: "p1",
      sessionId: "s1",
      role: "developer",
      objective: "修正を実行",
      dependsOn: [],
      status: "running",
      retryCount: 0,
      updatedAtEpoch: 1000,
    },
  ],
};

describe("deriveChiaActivityState", () => {
  test("never misreports active when disconnected, paused, or disabled", () => {
    const activeStatus = makeChiaStatus({
      activity: {
        phase: "executing",
        label: "実行中",
        isActive: true,
        targetProjectId: "p1",
        targetProjectName: "Project 1",
        workSummary: "修正を実行",
        activeBots: [],
        activeBotCount: 1,
        updatedAtEpoch: 1000,
      },
    });

    const disconnected = deriveChiaActivityState({
      chiaStatus: activeStatus,
      residentStatus: makeResidentStatus(true, false, true),
      chiaBots: RUNNING_BOTS,
      attentionItems: [],
      connectionLost: true,
      nowEpoch: 1005,
    });
    expect(disconnected.phase).toBe("disconnected");
    expect(disconnected.isActive).toBe(false);
    expect(disconnected.activeBotCount).toBe(0);

    const paused = deriveChiaActivityState({
      chiaStatus: makeChiaStatus({ paused: true }),
      residentStatus: makeResidentStatus(true, true, true),
      chiaBots: RUNNING_BOTS,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1005,
    });
    expect(paused.phase).toBe("paused");
    expect(paused.isActive).toBe(false);
    expect(paused.activeBotCount).toBe(0);

    const disabled = deriveChiaActivityState({
      chiaStatus: makeChiaStatus({
        decision: {
          evaluatedAtEpoch: 1000,
          state: "disabled",
          summary: "無効",
          candidateCount: 0,
          permittedProjectCount: 0,
        },
      }),
      residentStatus: makeResidentStatus(false, false, false),
      chiaBots: RUNNING_BOTS,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1005,
    });
    expect(disabled.phase).toBe("disabled");
    expect(disabled.isActive).toBe(false);
    expect(disabled.activeBotCount).toBe(0);
  });

  test("shows completed only for recent outcomes and settles stale history back to monitoring", () => {
    const withOldOutcome = makeChiaStatus({
      history: [
        {
          id: "h1",
          timestampEpoch: 1000,
          eventType: "outcome",
          projectId: "p1",
          projectName: "Project 1",
          actionKind: "auto_fix_pr",
          summary: "PR修正を完了",
          reason: "CI通過",
          outcome: "acted",
        },
      ],
    });

    const recent = deriveChiaActivityState({
      chiaStatus: withOldOutcome,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: null,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1060,
    });
    expect(recent.phase).toBe("completed");
    expect(recent.latestOutcome?.isRecent).toBe(true);

    const stale = deriveChiaActivityState({
      chiaStatus: withOldOutcome,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: null,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1300,
    });
    expect(stale.phase).toBe("monitoring");
    expect(stale.latestOutcome?.isRecent).toBe(false);
  });
});
