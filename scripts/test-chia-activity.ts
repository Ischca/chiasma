import { describe, expect, spyOn, test } from "bun:test";
import { chiaActivityPhaseToMood } from "../src/components/ChiaAvatar";
import {
  completeChiaBotTask,
  deriveChiaActivityState,
  fetchChiaBots,
  formatLlmErrorTargetLabel,
  type ChiaBotsResponse,
  type ChiaStatusResponse,
} from "../src/lib/chia";
import {
  boundEffortForShortTurn,
  getEffortShortLabel,
  getModelSpecById,
  normalizeEffortForSpec,
} from "../src/lib/modelCatalog";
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

test("中断対象は表示した試行に固定し、試行IDがなければ送信しない", async () => {
  const task = { ...RUNNING_BOTS.tasks[0], attemptId: "run-1" };
  const request = spyOn(globalThis, "fetch");
  try {
    request.mockResolvedValueOnce(Response.json({ ...RUNNING_BOTS, tasks: [task] }));
    request.mockResolvedValueOnce(Response.json({ status: "ok", task }));
    const displayed = (await fetchChiaBots())?.tasks[0];
    if (!displayed?.attemptId) throw new Error("試行IDを取得できませんでした");
    const payload: Parameters<typeof completeChiaBotTask>[0] = {
      taskId: displayed.id,
      attemptId: displayed.attemptId,
      success: false,
      summary: "中断",
    };
    expect((await completeChiaBotTask(payload))?.task.attemptId).toBe("run-1");
    expect(request.mock.calls[1]?.[1]?.body).toBe(JSON.stringify(payload));
    expect(await completeChiaBotTask({ ...payload, attemptId: "" })).toBeNull();
    expect(request.mock.calls).toHaveLength(2);
  } finally {
    request.mockRestore();
  }
});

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
    expect(chiaActivityPhaseToMood(synState.phase, synState.latestOutcome?.outcome)).toBe("success");

    const partialFailStatus = makeChiaStatus({
      history: [
        {
          id: "h-pf",
          timestampEpoch: 1005,
          eventType: "synthesis",
          projectId: "p2",
          projectName: "Project 2",
          actionKind: "synthesize_bots",
          summary: "派生Bot 1/2件が失敗",
          reason: "一部失敗",
          outcome: "partial_failure",
        },
      ],
    });
    const partialState = deriveChiaActivityState({
      chiaStatus: partialFailStatus,
      residentStatus: multiResident,
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1010,
    });
    expect(partialState.phase).toBe("waiting_human");
    expect(chiaActivityPhaseToMood(partialState.phase, partialState.latestOutcome?.outcome)).toBe(
      "waiting_human"
    );
    expect(chiaActivityPhaseToMood("completed", "failed")).toBe("waiting_human");
  });

  test("uses waiting project B instead of monitoring topCandidate A and clears stale bots on disconnect/recovery", () => {
    const statusWithTopA = makeChiaStatus({
      decision: {
        evaluatedAtEpoch: 1000,
        state: "monitoring",
        summary: "Project A を監視中",
        candidateCount: 1,
        permittedProjectCount: 2,
        topCandidate: {
          projectId: "p1",
          projectName: "Project A",
          sessionId: "s-a",
          title: "Aの監視タスク",
          stopReason: "needs_input",
          score: 10,
          actionKind: "monitor",
          reason: "Aの監視理由",
          executableAutonomously: false,
        },
      },
      activity: {
        phase: "monitoring",
        label: "監視中",
        isActive: false,
        targetProjectId: "p1",
        targetProjectName: "Project A",
        workSummary: "Project A を監視中",
        activeBots: [],
        activeBotCount: 0,
        updatedAtEpoch: 1000,
      },
    });
    const multiResident: ResidentStatusResponse = {
      status: "ok",
      paused: false,
      projects: [
        { ...makeResidentStatus(true, false, false).projects[0]!, projectId: "p1", projectName: "Project A" },
        { ...makeResidentStatus(true, false, false).projects[0]!, projectId: "p2", projectName: "Project B" },
      ],
    };
    const waitingB = deriveChiaActivityState({
      chiaStatus: statusWithTopA,
      residentStatus: multiResident,
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [
        {
          projectId: "p2",
          projectName: "Project B",
          id: "s-b",
          kind: "quick_session",
          title: "Bの承認待ち作業",
          agent: "claude",
          stopReason: "approval_wait",
          reasonLabel: "承認待ち",
          questionSummary: "Bの判断待ち理由",
          waitingMs: 5000,
        },
      ],
      connectionLost: false,
      nowEpoch: 1005,
    });
    expect(waitingB.phase).toBe("waiting_human");
    expect(waitingB.targetProjectId).toBe("p2");
    expect(waitingB.targetProjectName).toBe("Project B");
    expect(waitingB.targetSessionId).toBe("s-b");
    expect(waitingB.targetTitle).toBe("Bの承認待ち作業");
    expect(waitingB.rationale).toBe("Bの判断待ち理由");
    expect(waitingB.workSummary).toBe("Bの判断待ち理由");

    const disconnected = deriveChiaActivityState({
      chiaStatus: makeChiaStatus({
        history: [
          {
            id: "h1",
            timestampEpoch: 1000,
            eventType: "outcome",
            projectId: "p1",
            projectName: "Project A",
            actionKind: "auto_fix_pr",
            summary: "古い完了",
            reason: "完了",
            outcome: "completed",
          },
        ],
      }),
      residentStatus: multiResident,
      chiaBots: RUNNING_BOTS,
      attentionItems: [],
      connectionLost: true,
      nowEpoch: 1005,
    });
    expect(disconnected.phase).toBe("disconnected");
    expect(disconnected.isActive).toBe(false);
    expect(disconnected.activeBots.length).toBe(0);
    expect(disconnected.latestOutcome).toBeUndefined();
    expect(disconnected.targetProjectId).toBeUndefined();

    const recovered = deriveChiaActivityState({
      chiaStatus: makeChiaStatus(),
      residentStatus: multiResident,
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1020,
    });
    expect(recovered.phase).toBe("monitoring");
    expect(recovered.activeBotCount).toBe(0);
  });

  test("resolves actual activeRun over monitoring topCandidate in same project and handles partial parallel completion", () => {
    const statusSameProj = makeChiaStatus({
      decision: {
        evaluatedAtEpoch: 1000,
        state: "monitoring",
        summary: "監視中",
        candidateCount: 2,
        permittedProjectCount: 1,
        topCandidate: {
          projectId: "p1",
          projectName: "Project 1",
          sessionId: "sess-a",
          title: "セッションA (監視のみ)",
          stopReason: "needs_input",
          score: 50,
          actionKind: "monitor",
          reason: "セッションAは監視のみ",
          executableAutonomously: false,
        },
      },
      candidates: [
        {
          projectId: "p1",
          projectName: "Project 1",
          sessionId: "sess-a",
          title: "セッションA (監視のみ)",
          stopReason: "needs_input",
          score: 50,
          actionKind: "monitor",
          reason: "セッションAは監視のみ",
          executableAutonomously: false,
        },
        {
          projectId: "p1",
          projectName: "Project 1",
          sessionId: "sess-b",
          title: "セッションB (自動再開)",
          stopReason: "disconnected",
          score: 40,
          actionKind: "auto_resume",
          reason: "切断されたセッションBを再開",
          executableAutonomously: true,
        },
      ],
      activity: {
        phase: "executing",
        label: "実行中",
        isActive: true,
        targetProjectId: "p1",
        targetProjectName: "Project 1",
        targetSessionId: "sess-b",
        targetTitle: "セッションB (自動再開)",
        rationale: "切断されたセッションBを再開",
        workSummary: "自動再開: セッションB",
        activeBots: [],
        activeBotCount: 0,
        activeRuns: [
          {
            projectId: "p1",
            projectName: "Project 1",
            sessionId: "sess-b",
            actionKind: "auto_resume",
            summary: "自動再開: セッションB",
            status: "running",
            startedAtEpoch: 1001,
          },
        ],
        updatedAtEpoch: 1002,
      },
    });

    const runningState = deriveChiaActivityState({
      chiaStatus: statusSameProj,
      residentStatus: makeResidentStatus(true, false, true),
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1005,
    });
    expect(runningState.phase).toBe("executing");
    expect(runningState.targetSessionId).toBe("sess-b");
    expect(runningState.targetTitle).toBe("セッションB (自動再開)");
    expect(runningState.rationale).toBe("切断されたセッションBを再開");
    expect(runningState.workSummary).toBe("自動再開: セッションB");

    // Partial parallel completion: sess-b1 completed (recent history) while sess-b2 is awaiting approval
    const partialParallel = makeChiaStatus({
      ...statusSameProj,
      history: [
        {
          id: "h-b1",
          timestampEpoch: 1008,
          eventType: "outcome",
          projectId: "p1",
          projectName: "Project 1",
          sessionId: "sess-b1",
          actionKind: "auto_resume",
          summary: "B1 完了",
          reason: "実ターンの実行結果",
          outcome: "completed",
        },
      ],
      activity: {
        phase: "waiting_human",
        label: "判断待ち",
        isActive: false,
        targetProjectId: "p1",
        targetProjectName: "Project 1",
        targetSessionId: "sess-b2",
        targetTitle: "セッションB2",
        rationale: "承認待ち: 自動再開: セッションB2",
        workSummary: "承認待ち: 自動再開: セッションB2",
        activeBots: [],
        activeBotCount: 0,
        activeRuns: [
          {
            projectId: "p1",
            projectName: "Project 1",
            sessionId: "sess-b2",
            actionKind: "auto_resume",
            summary: "自動再開: セッションB2",
            status: "awaiting_approval",
            startedAtEpoch: 1003,
          },
        ],
        updatedAtEpoch: 1010,
      },
    });
    const waitingState = deriveChiaActivityState({
      chiaStatus: partialParallel,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1012,
    });
    expect(waitingState.phase).toBe("waiting_human");
    expect(waitingState.targetSessionId).toBe("sess-b2");
    expect(waitingState.workSummary).toBe("承認待ち: 自動再開: セッションB2");
  });

  test("delegating phase targets actual delegation request and never falls back to unrelated topCandidate", () => {
    const topCand = {
      projectId: "p1",
      projectName: "Project 1",
      sessionId: "sess-top",
      kind: "quick",
      title: "無関係な最優先候補",
      permission: "auto_fix",
      actionKind: "monitor",
      executableAutonomously: false,
      reason: "最優先候補の理由",
      stopReason: "needs_input",
      waitingMs: 0,
      blockedWorkCount: 0,
      factors: {},
    };

    // 1) Same project, different session
    const sameProjectStatus = makeChiaStatus({
      decision: {
        state: "monitoring",
        permittedProjectCount: 2,
        summary: "無関係な全体サマリー",
        topCandidate: topCand,
        evaluatedAtEpoch: 1000,
        lastError: "",
      },
      candidates: [topCand],
      activity: {
        phase: "delegating",
        label: "委任中",
        isActive: true,
        targetProjectId: "p1",
        targetProjectName: "Project 1",
        targetSessionId: "sess-other",
        targetTitle: "別セッションへの委任依頼",
        rationale: "委任計画を作成中: 別セッションへの委任依頼",
        workSummary: "別セッションへの委任依頼 の委任計画を作成中",
        activeBots: [],
        activeBotCount: 0,
        updatedAtEpoch: 1005,
      },
    });
    const actSameProj = deriveChiaActivityState({
      chiaStatus: sameProjectStatus,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1006,
    });
    expect(actSameProj.phase).toBe("delegating");
    expect(actSameProj.targetProjectId).toBe("p1");
    expect(actSameProj.targetProjectName).toBe("Project 1");
    expect(actSameProj.targetSessionId).toBe("sess-other");
    expect(actSameProj.targetTitle).toBe("別セッションへの委任依頼");
    expect(actSameProj.rationale).toBe("委任計画を作成中: 別セッションへの委任依頼");
    expect(actSameProj.workSummary).toBe("別セッションへの委任依頼 の委任計画を作成中");

    // 2) Different project
    const crossProjectStatus = makeChiaStatus({
      decision: {
        state: "monitoring",
        permittedProjectCount: 2,
        summary: "無関係な全体サマリー",
        topCandidate: topCand,
        evaluatedAtEpoch: 1000,
        lastError: "",
      },
      candidates: [topCand],
      activity: {
        phase: "delegating",
        label: "委任中",
        isActive: true,
        targetProjectId: "p2",
        targetProjectName: "Project 2",
        targetSessionId: "sess-p2",
        targetTitle: "別プロジェクトの成果統合",
        rationale: "派生 Bot 3 件の実行結果を統合中",
        workSummary: "派生 Bot の実行結果を統合中 (3件)",
        activeBots: [],
        activeBotCount: 0,
        updatedAtEpoch: 1007,
      },
    });
    const actCrossProj = deriveChiaActivityState({
      chiaStatus: crossProjectStatus,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1008,
    });
    expect(actCrossProj.phase).toBe("delegating");
    expect(actCrossProj.targetProjectId).toBe("p2");
    expect(actCrossProj.targetProjectName).toBe("Project 2");
    expect(actCrossProj.targetSessionId).toBe("sess-p2");
    expect(actCrossProj.targetTitle).toBe("別プロジェクトの成果統合");
    expect(actCrossProj.rationale).toBe("派生 Bot 3 件の実行結果を統合中");
    expect(actCrossProj.workSummary).toBe("派生 Bot の実行結果を統合中 (3件)");

    // 3) Backend delegating without target info must never leak topCandidate
    const noTargetStatus = makeChiaStatus({
      decision: {
        state: "monitoring",
        permittedProjectCount: 2,
        summary: "無関係な全体サマリー",
        topCandidate: topCand,
        evaluatedAtEpoch: 1000,
        lastError: "",
      },
      candidates: [topCand],
      activity: {
        phase: "delegating",
        label: "委任中",
        isActive: true,
        workSummary: "派生 Bot の計画・結果統合を実行中",
        activeBots: [],
        activeBotCount: 0,
        updatedAtEpoch: 1009,
      },
    });
    const actNoTarget = deriveChiaActivityState({
      chiaStatus: noTargetStatus,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 1010,
    });
    expect(actNoTarget.phase).toBe("delegating");
    expect(actNoTarget.targetProjectId).toBeUndefined();
    expect(actNoTarget.targetSessionId).toBeUndefined();
    expect(actNoTarget.targetTitle).toBeUndefined();
    expect(actNoTarget.workSummary).toBe("派生 Bot の計画・結果統合を実行中");
  });

  test("boundEffortForShortTurn bounds persistent to xhigh for Chia display while preserving other efforts", () => {
    const astra = getModelSpecById("gpt-6.3-astra", "codex");
    const configured = normalizeEffortForSpec(astra, "persistent");
    const effective = boundEffortForShortTurn(configured, false);
    expect(configured).toBe("persistent");
    expect(effective).toBe("xhigh");
    expect(getEffortShortLabel(effective, astra.id, astra.agent)).toBe("極高");
    expect(getEffortShortLabel(configured, astra.id, astra.agent)).toBe("Persistent");
    expect(boundEffortForShortTurn("high", false)).toBe("high");
    expect(boundEffortForShortTurn("persistent", true)).toBe("low");
  });

  test("keeps auth failure target separate from parallel awaiting_approval and switches cleanly after recovery", () => {
    const authErr = {
      code: "oauth_expired",
      kindLabel: "OAuth 期限切れ",
      provider: "claude_code",
      providerLabel: "Claude Code",
      accountId: "default",
      modelId: "claude-opus-5.5",
      reason: "OAuth トークンが期限切れです",
      recoveryAction: "再ログインしてください",
      authRequired: true,
      occurredAtEpoch: 2000,
      source: "delegation" as const,
      targetProjectId: "proj-b",
      targetProjectName: "ProjB",
      targetSessionId: "s-b1",
      targetTitle: "Beta Auth Target",
    };
    const approvalRun = {
      projectId: "proj-a",
      projectName: "ProjA",
      sessionId: "s-a1",
      kind: "quick_session",
      status: "awaiting_approval",
      summary: "Alpha 承認待ち",
    };
    const statusDuringAuthWait = makeChiaStatus({
      decision: {
        state: "waiting_human",
        permittedProjectCount: 2,
        summary: "Claude Code の認証待ち",
        evaluatedAtEpoch: 2000,
        lastError: "",
      },
      llmError: authErr,
      activity: {
        phase: "waiting_human",
        label: "認証待ち",
        isActive: false,
        targetProjectId: "proj-b",
        targetProjectName: "ProjB",
        targetSessionId: "s-b1",
        targetTitle: "Beta Auth Target",
        workSummary: "Claude Code の認証待ち (OAuth 期限切れ)",
        activeBots: [],
        activeBotCount: 0,
        activeRuns: [approvalRun],
        llmError: authErr,
        approvalWait: {
          source: "run",
          projectId: "proj-a",
          projectName: "ProjA",
          sessionId: "s-a1",
          title: "Alpha 承認待ち",
          summary: "承認待ち: Alpha 承認待ち",
        },
        updatedAtEpoch: 2005,
      },
    });
    const actDuringWait = deriveChiaActivityState({
      chiaStatus: statusDuringAuthWait,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 2005,
    });
    expect(actDuringWait.phase).toBe("waiting_human");
    expect(actDuringWait.label).toBe("認証待ち");
    expect(actDuringWait.targetProjectId).toBe("proj-b");
    expect(actDuringWait.targetSessionId).toBe("s-b1");
    expect(actDuringWait.workSummary).toContain("認証待ち");
    expect(actDuringWait.approvalWait?.sessionId).toBe("s-a1");

    const statusAfterRecovery = makeChiaStatus({
      decision: {
        state: "waiting_human",
        permittedProjectCount: 2,
        summary: "承認待ち",
        evaluatedAtEpoch: 2010,
        lastError: "",
      },
      activity: {
        phase: "waiting_human",
        label: "判断待ち",
        isActive: false,
        targetProjectId: "proj-a",
        targetProjectName: "ProjA",
        targetSessionId: "s-a1",
        targetTitle: "Alpha 承認待ち",
        workSummary: "承認待ち: Alpha 承認待ち",
        activeBots: [],
        activeBotCount: 0,
        activeRuns: [approvalRun],
        approvalWait: {
          source: "run",
          projectId: "proj-a",
          projectName: "ProjA",
          sessionId: "s-a1",
          title: "Alpha 承認待ち",
          summary: "承認待ち: Alpha 承認待ち",
        },
        updatedAtEpoch: 2015,
      },
    });
    const actAfterRecovery = deriveChiaActivityState({
      chiaStatus: statusAfterRecovery,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: { status: "ok", bots: [], tasks: [] },
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 2015,
    });
    expect(actAfterRecovery.phase).toBe("waiting_human");
    expect(actAfterRecovery.label).toBe("判断待ち");
    expect(actAfterRecovery.targetProjectId).toBe("proj-a");
    expect(actAfterRecovery.targetSessionId).toBe("s-a1");
  });

  test("separates running bot target A from auth failure B and hides error target when unknown", () => {
    const runningBot = {
      id: "bot-a1",
      role: "developer",
      objective: "Alpha 実行中タスク",
      status: "running",
      sessionId: "s-a1",
      projectId: "proj-a",
    };
    const knownAuthErr = {
      code: "oauth_expired",
      kindLabel: "OAuth 期限切れ",
      provider: "claude_code",
      providerLabel: "Claude Code",
      accountId: "default",
      modelId: "claude-opus-5.5",
      reason: "OAuth トークンが期限切れです",
      recoveryAction: "再ログインしてください",
      authRequired: true,
      occurredAtEpoch: 3000,
      source: "delegation" as const,
      targetProjectId: "proj-b",
      targetProjectName: "ProjB",
      targetSessionId: "s-b1",
      targetTitle: "Beta Auth Target",
    };
    const statusKnown = makeChiaStatus({
      decision: {
        state: "acting",
        permittedProjectCount: 2,
        summary: "実行中",
        evaluatedAtEpoch: 3000,
        lastError: "",
      },
      llmError: knownAuthErr,
      activity: {
        phase: "executing",
        label: "実行中",
        isActive: true,
        targetProjectId: "proj-a",
        targetProjectName: "ProjA",
        targetSessionId: "s-a1",
        targetTitle: "Alpha 実行中タスク",
        workSummary: "Alpha 実行中タスク (developer)",
        activeBots: [runningBot],
        activeBotCount: 1,
        activeRuns: [
          {
            projectId: "proj-a",
            projectName: "ProjA",
            sessionId: "s-a1",
            status: "running",
            summary: "Alpha 実行中タスク",
          },
        ],
        llmError: knownAuthErr,
        updatedAtEpoch: 3005,
      },
    });
    const actKnown = deriveChiaActivityState({
      chiaStatus: statusKnown,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: null,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 3005,
    });
    expect(actKnown.phase).toBe("executing");
    expect(actKnown.targetProjectId).toBe("proj-a");
    expect(actKnown.targetSessionId).toBe("s-a1");
    expect(formatLlmErrorTargetLabel(actKnown.llmError!, statusKnown)).toBe(
      "ProjB / Beta Auth Target"
    );

    const unknownAuthErr = {
      code: "oauth_expired",
      kindLabel: "OAuth 期限切れ",
      provider: "claude_code",
      providerLabel: "Claude Code",
      accountId: "default",
      modelId: "claude-opus-5.5",
      reason: "OAuth トークンが期限切れです",
      recoveryAction: "再ログインしてください",
      authRequired: true,
      occurredAtEpoch: 3010,
      source: "evaluation" as const,
    };
    const statusUnknown = makeChiaStatus({
      ...statusKnown,
      llmError: unknownAuthErr,
      activity: {
        ...statusKnown.activity!,
        llmError: unknownAuthErr,
        updatedAtEpoch: 3010,
      },
    });
    const actUnknown = deriveChiaActivityState({
      chiaStatus: statusUnknown,
      residentStatus: makeResidentStatus(true, false, false),
      chiaBots: null,
      attentionItems: [],
      connectionLost: false,
      nowEpoch: 3010,
    });
    expect(actUnknown.phase).toBe("executing");
    expect(actUnknown.targetProjectId).toBe("proj-a");
    expect(actUnknown.targetSessionId).toBe("s-a1");
    expect(formatLlmErrorTargetLabel(actUnknown.llmError!, statusUnknown)).toBe("");
  });
});
