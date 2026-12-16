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

  test("distinguishes queued/unstarted candidates from running and handles awaiting_approval", () => {
    const queuedBots: ChiaBotsResponse = {
      status: "ok",
      bots: [],
      tasks: [
        {
          id: "t-q",
          planId: "plan1",
          botId: "b1",
          projectId: "p1",
          sessionId: "s1",
          role: "developer",
          objective: "依存待ちタスク",
          dependsOn: ["t-0"],
          status: "queued",
          retryCount: 0,
          updatedAtEpoch: 1000,
        },
      ],
    };
    const withAutonomousCand = makeChiaStatus({
      candidates: [
        {
          projectId: "p1",
          projectName: "Project 1",
          sessionId: "s1",
          title: "未起動候補",
          stopReason: "disconnected",
          score: 50,
          actionKind: "auto_resume",
          reason: "再開候補",
          executableAutonomously: true,
        },
      ],
    });
    const queuedState = deriveChiaActivityState({
      chiaStatus: withAutonomousCand,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: queuedBots,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1005,
    });
    expect(queuedState.phase).toBe("monitoring");
    expect(queuedState.isActive).toBe(false);
    expect(queuedState.activeBotCount).toBe(1);

    const approvalBots: ChiaBotsResponse = {
      status: "ok",
      bots: [],
      tasks: [
        ...queuedBots.tasks,
        {
          id: "t-wait",
          planId: "plan1",
          botId: "b2",
          projectId: "p1",
          sessionId: "s1",
          role: "developer",
          objective: "承認待ちタスク",
          dependsOn: [],
          status: "awaiting_approval",
          retryCount: 0,
          updatedAtEpoch: 1001,
        },
      ],
    };
    const waitState = deriveChiaActivityState({
      chiaStatus: makeChiaStatus(),
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: approvalBots,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1005,
    });
    expect(waitState.phase).toBe("waiting_human");
    expect(waitState.isActive).toBe(false);
    expect(waitState.workSummary).toContain("承認待ちタスク");
  });

  test("ignores delegation plan & launch history and resolves multi-project target consistently", () => {
    const withDelegatedAndLaunch = makeChiaStatus({
      history: [
        {
          id: "h-del",
          timestampEpoch: 1002,
          eventType: "bot_delegated",
          projectId: "p1",
          projectName: "Project 1",
          actionKind: "delegate_bots",
          summary: "Chia が 2 件の派生Botタスクを計画しました",
          reason: "計画",
          outcome: "acted",
        },
        {
          id: "h-launch",
          timestampEpoch: 1001,
          eventType: "action_executed",
          projectId: "p1",
          projectName: "Project 1",
          actionKind: "resident_tick",
          summary: "自動実行を起動",
          reason: "起動",
          outcome: "acted",
        },
      ],
      decision: {
        evaluatedAtEpoch: 1000,
        state: "monitoring",
        summary: "監視中",
        candidateCount: 1,
        permittedProjectCount: 2,
        topCandidate: {
          projectId: "p1",
          projectName: "Project 1",
          sessionId: "s1",
          title: "P1候補",
          stopReason: "needs_input",
          score: 10,
          actionKind: "monitor",
          reason: "監視中",
          executableAutonomously: false,
        },
      },
    });
    const multiResident: ResidentStatusResponse = {
      status: "ok",
      paused: false,
      projects: [
        ...makeResidentStatus(true, false, false).projects,
        {
          ...makeResidentStatus(true, false, false).projects[0]!,
          projectId: "p2",
          projectName: "Project 2",
        },
      ],
    };
    const p2RunningBots: ChiaBotsResponse = {
      status: "ok",
      bots: [],
      tasks: [
        {
          id: "t-p2",
          planId: "plan-p2",
          botId: "b-p2",
          projectId: "p2",
          sessionId: "s2",
          role: "developer",
          objective: "P2のバグ修正",
          dependsOn: [],
          status: "running",
          retryCount: 0,
          updatedAtEpoch: 1003,
        },
      ],
    };
    const multiState = deriveChiaActivityState({
      chiaStatus: withDelegatedAndLaunch,
      residentStatus: multiResident,
      chiaBots: p2RunningBots,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1005,
    });
    expect(multiState.phase).toBe("executing");
    expect(multiState.latestOutcome).toBeUndefined();
    expect(multiState.targetProjectId).toBe("p2");
    expect(multiState.targetProjectName).toBe("Project 2");
    expect(multiState.workSummary).toBe("P2のバグ修正 (developer)");

    const withSynthesis = makeChiaStatus({
      history: [
        {
          id: "h-syn",
          timestampEpoch: 1004,
          eventType: "synthesis",
          projectId: "p2",
          projectName: "Project 2",
          actionKind: "synthesize_bots",
          summary: "P2の統合結果を完了",
          reason: "統合完了",
          outcome: "ok",
        },
      ],
    });
    const synState = deriveChiaActivityState({
      chiaStatus: withSynthesis,
      residentStatus: multiResident,
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1010,
    });
    expect(synState.phase).toBe("completed");
    expect(synState.targetProjectId).toBe("p2");
    expect(synState.targetProjectName).toBe("Project 2");
    expect(synState.latestOutcome?.summary).toBe("P2の統合結果を完了");
  });
});
