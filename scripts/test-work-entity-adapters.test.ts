import { describe, expect, it, spyOn } from "bun:test";
import { fetchChiaBots, type ChiaActivityPhase, type ChiaApprovalItem } from "../src/lib/chia";
import { describeExecutionError } from "../src/lib/executionError";
import { resolveQuickSessionPlacement } from "../src/lib/sessionStatus";
import { resolveSessionStatusIndicator } from "../src/lib/sessionStatusIndicator";
import {
  workEntityKey,
  type WorkEntityRef,
  type WorkEntityStopReason,
  type WorkEntityTone,
} from "../src/lib/workEntity";
import { fromChiaBotTask } from "../src/lib/workEntityAdapters/chiaBotTask";
import { toActivityItems, toConversationItem } from "../src/lib/workEntityAdapters/chiaHistory";
import { fromChiaResident } from "../src/lib/workEntityAdapters/chiaResident";
import {
  buildSessionRefIndex,
  fromEpicSubItem,
  fromQuickSession,
  toSessionConversation,
} from "../src/lib/workEntityAdapters/session";
import {
  makeActivity,
  makeBot,
  makeBotTask,
  makeChiaStatus,
  makeEpic,
  makeLlmError,
  makeQuick,
  makeSub,
} from "./work-entity-fixtures";

function actionIds(entity: { actions: readonly { request: { id: string } }[] }): string[] {
  return entity.actions.map((action) => action.request.id);
}

describe("workEntityKey", () => {
  it("種別ごとに衝突しないキーを返す", () => {
    const refs: WorkEntityRef[] = [
      { kind: "chia_resident" },
      { kind: "chia_bot_task", taskId: "t1", projectId: "p1", botId: "b1", originSessionId: "s1" },
      { kind: "quick_session", sessionId: "s1", projectId: "p1" },
      { kind: "epic_sub_item", sessionId: "s1", epicId: "e1", projectId: "p1" },
    ];
    expect(refs.map(workEntityKey)).toEqual([
      "chia",
      "chia_bot_task:p1:t1",
      "quick_session:p1:s1",
      "epic_sub_item:p1:s1",
    ]);
    expect(workEntityKey({ kind: "quick_session", sessionId: "s1" })).toBe("quick_session::s1");
  });
});

describe("fromChiaResident: 状態の対応表（設計書 3.1）", () => {
  const rows: [ChiaActivityPhase, WorkEntityTone, WorkEntityStopReason][] = [
    ["monitoring", "idle", "none"],
    ["judging", "running", "none"],
    ["delegating", "running", "none"],
    ["executing", "running", "none"],
    ["waiting_human", "attention", "chia_approval_wait"],
    ["completed", "done", "none"],
    ["paused", "paused", "chia_paused"],
    ["disabled", "paused", "chia_disabled"],
    ["disconnected", "offline", "disconnected"],
  ];
  for (const [phase, tone, stopReason] of rows) {
    it(`${phase} は ${tone} / ${stopReason}`, () => {
      const entity = fromChiaResident({ activity: makeActivity(phase), status: makeChiaStatus(), operations: null });
      expect(entity.status.tone).toBe(tone);
      expect(entity.status.stopReason).toBe(stopReason);
      expect(entity.status.label).toBe(`label:${phase}`);
    });
  }

  it("認証エラーはどの動作中の phase よりも優先する", () => {
    for (const phase of ["monitoring", "executing", "waiting_human", "completed"] as const) {
      const entity = fromChiaResident({
        activity: makeActivity(phase, { llmError: makeLlmError() }),
        status: makeChiaStatus(),
        operations: null,
      });
      expect(entity.status.tone).toBe("auth");
      expect(entity.status.stopReason).toBe("auth_required");
      expect(entity.status.failure?.authRequired).toBe(true);
      expect(actionIds(entity)).toContain("open_provider_login");
    }
  });

  it("一時停止中は、既存の画面と同じく古い LLM エラーを出さない", () => {
    const entity = fromChiaResident({
      activity: makeActivity("paused"),
      status: makeChiaStatus({ paused: true, llmError: makeLlmError() }),
      operations: null,
    });
    expect(entity.status.tone).toBe("paused");
    expect(entity.status.failure).toBeUndefined();
    expect(actionIds(entity)).toEqual(["open", "resume_resident", "open_settings"]);
  });

  it("judging / delegating 中だけ cancel_evaluate を公開する", () => {
    expect(actionIds(fromChiaResident({ activity: makeActivity("judging"), status: makeChiaStatus(), operations: null }))).toContain(
      "cancel_evaluate"
    );
    expect(actionIds(fromChiaResident({ activity: makeActivity("delegating"), status: makeChiaStatus(), operations: null }))).toContain(
      "cancel_evaluate"
    );
    expect(actionIds(fromChiaResident({ activity: makeActivity("monitoring"), status: makeChiaStatus(), operations: null }))).not.toContain(
      "cancel_evaluate"
    );
  });

  it("完了したが結果が失敗なら要対応にする", () => {
    for (const outcome of ["failed", "partial_failure", "interrupted"]) {
      const entity = fromChiaResident({
        activity: makeActivity("completed", {
          latestOutcome: { summary: "s", outcome, timestampEpoch: 1, isRecent: true },
        }),
        status: makeChiaStatus(),
        operations: null,
      });
      expect(entity.status.tone).toBe("attention");
    }
  });

  it("承認待ちの件数・項目・作業内容・操作を組み立てる", () => {
    const approval: ChiaApprovalItem = {
      id: "ap1",
      projectId: "p1",
      projectName: "Project 1",
      operation: "pr_merge",
      operationLabel: "マージ",
      targetId: "#10",
      title: "PR #10",
      summary: "",
      evidence: "",
      snapshotFingerprint: "fp",
      status: "pending",
      createdAtEpoch: 1,
    };
    const entity = fromChiaResident({
      activity: makeActivity("waiting_human", { targetProjectName: "Project 1", targetTitle: "PR #10" }),
      status: makeChiaStatus({
        modelSpec: { agent: "codex", model: "m", effort: "high" },
        runtimeSummary: {
          enabledProjectCount: 1,
          totalProjectCount: 1,
          watchedPrCount: 0,
          watchedIssueCount: 0,
          monitoredSessionCount: 0,
          pendingApprovalCount: 3,
          inactiveReasons: [],
          inactiveReasonLabels: [],
        },
      }),
      operations: {
        status: "ok",
        approvals: [approval, { ...approval, id: "ap2", status: "executed" }],
        proposals: [],
        records: [],
      },
    });
    expect(entity.ref).toEqual({ kind: "chia_resident" });
    expect(entity.title).toBe("Chia");
    expect(entity.agent).toBe("codex");
    expect(entity.status.attentionCount).toBe(3);
    expect(entity.status.detail).toBe("Project 1 / PR #10 · 巡回しています");
    expect(entity.approvals).toEqual([{ kind: "chia_operation", item: approval }]);
    expect(actionIds(entity)).toEqual(["open", "pause_resident", "open_settings"]);
    expect(entity.actions.find((a) => a.request.id === "pause_resident")?.scope).toBe("global");
  });

  it("未知のエージェント名は agent を空にする", () => {
    const entity = fromChiaResident({
      activity: makeActivity("monitoring"),
      status: makeChiaStatus({ modelSpec: { agent: "unknown", model: "m", effort: "e" } }),
      operations: null,
    });
    expect(entity.agent).toBeUndefined();
  });
});

describe("fromChiaBotTask: 状態の対応表（設計書 3.2）", () => {
  const rows: [string, WorkEntityTone, WorkEntityStopReason, string][] = [
    ["queued", "idle", "none", "待機中"],
    ["running", "running", "none", "実行中"],
    ["awaiting_approval", "attention", "chia_approval_wait", "承認待ち"],
    ["approval_wait", "attention", "chia_approval_wait", "承認待ち"],
    ["paused", "paused", "chia_paused", "一時停止"],
    ["completed", "done", "none", "完了"],
    ["failed", "attention", "error", "失敗"],
    ["mystery", "idle", "none", "mystery"],
  ];
  for (const [taskStatus, tone, stopReason, label] of rows) {
    it(`${taskStatus} は ${tone} / ${stopReason}`, () => {
      const entity = fromChiaBotTask(makeBotTask({ status: taskStatus }), makeBot(), new Map());
      expect(entity.status).toMatchObject({ tone, stopReason, label });
    });
  }
});

describe("fromChiaBotTask: 親と操作（設計書 4.2）", () => {
  const sessionRef: WorkEntityRef = { kind: "quick_session", sessionId: "q1", projectId: "p1" };
  const refs = new Map<string, WorkEntityRef>([["q1", sessionRef]]);

  it("依頼元が実在するセッションならその子にする", () => {
    const entity = fromChiaBotTask(makeBotTask({ sessionId: "q1" }), makeBot(), refs);
    expect(entity.parent).toEqual(sessionRef);
    expect(entity.actions[0]?.request).toEqual({ id: "open", target: sessionRef, section: undefined });
  });

  it("会話からの依頼など、依頼元が実在しなければ Chia 本体の子にする", () => {
    for (const sessionId of ["chia-chat-p1", "chia-p1"]) {
      const entity = fromChiaBotTask(makeBotTask({ sessionId }), makeBot(), refs);
      expect(entity.parent).toEqual({ kind: "chia_resident" });
      expect(entity.actions[0]?.request).toEqual({
        id: "open",
        target: { kind: "chia_resident" },
        section: "conversation",
      });
    }
  });

  it("参照に実行セッションと試行を持ち、題は目的の1行目にする", () => {
    const entity = fromChiaBotTask(
      makeBotTask({ executionSessionId: "chia-chat-p1--t1", attemptId: "run-1" }),
      makeBot(),
      refs
    );
    expect(entity.ref).toEqual({
      kind: "chia_bot_task",
      taskId: "t1",
      projectId: "p1",
      botId: "bot1",
      originSessionId: "chia-chat-p1",
      executionSessionId: "chia-chat-p1--t1",
      attemptId: "run-1",
    });
    expect(entity.title).toBe("共通モデルを実装する");
    expect(entity.agent).toBe("codex");
    expect(entity.status.updatedAtEpoch).toBe(1200);
  });

  it("中断は実行中か承認待ちで、試行 ID があるときだけ出す", () => {
    expect(actionIds(fromChiaBotTask(makeBotTask({ attemptId: "run-1" }), makeBot(), refs))).toEqual([
      "open",
      "pause_bot",
      "interrupt_bot",
    ]);
    expect(actionIds(fromChiaBotTask(makeBotTask(), makeBot(), refs))).toEqual(["open", "pause_bot"]);
    expect(
      actionIds(fromChiaBotTask(makeBotTask({ status: "completed", attemptId: "run-1" }), makeBot(), refs))
    ).toEqual(["open", "pause_bot"]);
    expect(
      actionIds(fromChiaBotTask(makeBotTask(), makeBot({ status: "paused" }), refs))
    ).toEqual(["open", "resume_bot"]);
    expect(actionIds(fromChiaBotTask(makeBotTask(), undefined, refs))).toEqual(["open"]);
  });

  it("失敗したタスクは詳細にエラーを出す", () => {
    const entity = fromChiaBotTask(
      makeBotTask({ status: "failed", errorMessage: "テストが落ちた", resultSummary: "途中まで" }),
      makeBot(),
      refs
    );
    expect(entity.status.detail).toBe("テストが落ちた");
  });
});

describe("fromQuickSession / fromEpicSubItem", () => {
  it("状態は既存の配置判定と同じ tone と label を使う", () => {
    for (const status of ["idle", "running", "needs_decision", "done"] as const) {
      const session = makeQuick({ status });
      const expected = resolveSessionStatusIndicator(resolveQuickSessionPlacement(session));
      const entity = fromQuickSession(session, { projectId: "p1" });
      expect(entity.status.tone).toBe(expected.tone);
      expect(entity.status.label).toBe(expected.label);
    }
  });

  it("参照・題・時刻（ミリ秒を秒に直す）・操作を組み立てる", () => {
    const entity = fromQuickSession(
      makeQuick({ status: "running", streamPid: 1, pinned: true, summary: "実装中", lastAgentEventAt: 1_700_000_000_999 }),
      { projectId: "p1" }
    );
    expect(entity.ref).toEqual({ kind: "quick_session", sessionId: "q1", projectId: "p1" });
    expect(entity.title).toBe("単発の作業");
    expect(entity.agent).toBe("claude_code");
    expect(entity.status.detail).toBe("実装中");
    expect(entity.status.updatedAtEpoch).toBe(1_700_000_000);
    expect(actionIds(entity)).toEqual(["open", "rename", "pin", "archive", "stop_session"]);
    expect(entity.actions.find((a) => a.request.id === "pin")?.label).toBe("ピン留めを解除");
  });

  it("managedRunStates の実行中を反映する", () => {
    const entity = fromQuickSession(makeQuick(), { managedRunStates: { "orchestrator:q1": "working" } });
    expect(entity.status.tone).toBe("running");
    expect(actionIds(entity)).toContain("stop_session");
  });

  it("未解決の承認待ちだけを承認の一覧に入れる", () => {
    const approval = { requestId: "r1", commandOrTool: "rm", reason: "削除" };
    expect(fromQuickSession(makeQuick({ pendingApproval: approval })).approvals).toEqual([
      { kind: "session_tool", sessionId: "q1", approval },
    ]);
    expect(
      fromQuickSession(makeQuick({ pendingApproval: { ...approval, resolved: "approved" } })).approvals
    ).toEqual([]);
  });

  it("最新ターンの失敗を失敗バナーと同じ分類で写す", () => {
    const content = "Error: 429 rate limit exceeded";
    const entity = fromQuickSession(
      makeQuick({
        sessionLogs: [
          { id: "u", role: "user", timestamp: "t", content: "やって" },
          { id: "e", role: "assistant", timestamp: "t", content, eventKind: "turn_failed", isError: true },
        ],
      })
    );
    const desc = describeExecutionError(content);
    expect(entity.status.failure).toEqual({
      kindLabel: desc.title,
      providerLabel: "Claude",
      reason: desc.message,
      recoveryAction: desc.nextAction,
      authRequired: false,
      retryable: desc.action === "retry",
    });
  });

  it("Epic の子は epicId を参照に持ち、ピン留めの操作を出さない", () => {
    const sub = makeSub({ stateSummary: "レビュー待ち" });
    const entity = fromEpicSubItem(sub, makeEpic([sub]), { projectId: "p1" });
    expect(entity.ref).toEqual({ kind: "epic_sub_item", sessionId: "sub1", epicId: "epic1", projectId: "p1" });
    expect(entity.agent).toBe("codex");
    expect(entity.status.detail).toBe("レビュー待ち");
    expect(actionIds(entity)).toEqual(["open", "rename", "archive"]);
    expect(entity.extension).toEqual({ kind: "epic_sub_item", item: sub, epicName: "Epic" });
  });

  it("buildSessionRefIndex はセッションの ID から参照を引ける", () => {
    const sub = makeSub();
    const entities = [fromQuickSession(makeQuick()), fromEpicSubItem(sub, makeEpic([sub]))];
    const index = buildSessionRefIndex(entities);
    expect(index.get("q1")?.kind).toBe("quick_session");
    expect(index.get("sub1")).toEqual({ kind: "epic_sub_item", sessionId: "sub1", epicId: "epic1", projectId: undefined });
  });
});

describe("toSessionConversation", () => {
  const load = () => Promise.resolve();

  it("読込済みのログはそのままの配列を返す", () => {
    const logs = [{ id: "1", role: "user" as const, timestamp: "t", content: "hi" }];
    const conversation = toSessionConversation(makeQuick({ sessionLogs: logs }), load, false);
    expect(conversation).toEqual({ kind: "session_logs", sessionId: "q1", source: { state: "ready", items: logs } });
    if (conversation.kind === "session_logs" && conversation.source.state === "ready") {
      expect(conversation.source.items).toBe(logs);
    }
  });

  it("外部化されたログがあるスタブは未読込、読込中は loading", () => {
    const stub = makeQuick({ logsLoaded: false, externalizedLogCount: 120 });
    expect(toSessionConversation(stub, load, false).source).toEqual({ state: "not_loaded", load });
    expect(toSessionConversation(stub, load, true).source).toEqual({ state: "loading" });
    const empty = makeQuick({ logsLoaded: false, externalizedLogCount: 0 });
    expect(toSessionConversation(empty, load, false).source.state).toBe("ready");
  });
});

describe("Chia の履歴アダプタ", () => {
  it("toConversationItem は会話の失敗と委任を写す", () => {
    const item = toConversationItem({
      id: "m1",
      role: "assistant",
      content: "委任しました",
      timestampEpoch: 100,
      delegatedTasks: ["調査"],
      llmError: {
        code: "quota",
        kindLabel: "上限",
        provider: "codex",
        providerLabel: "Codex",
        reason: "上限に達しました",
        recoveryAction: "待ってください",
        authRequired: false,
        retryable: false,
      },
    });
    expect(item).toEqual({
      id: "m1",
      role: "assistant",
      content: "委任しました",
      timestampEpoch: 100,
      provider: undefined,
      modelId: undefined,
      delegatedTasks: ["調査"],
      failure: {
        kindLabel: "上限",
        providerLabel: "Codex",
        reason: "上限に達しました",
        recoveryAction: "待ってください",
        authRequired: false,
        retryable: false,
      },
    });
  });

  it("toActivityItems は履歴と操作の記録を新しい順に並べ、既存パネルと同じ札を付ける", () => {
    const sessionRef: WorkEntityRef = { kind: "quick_session", sessionId: "q1" };
    const items = toActivityItems(
      [
        {
          id: "h1",
          timestampEpoch: 100,
          lastTimestampEpoch: 400,
          count: 3,
          eventType: "patrol",
          actionKind: "monitor",
          summary: "巡回",
          reason: "",
          outcome: "ok",
        },
        {
          id: "h2",
          timestampEpoch: 200,
          eventType: "decision",
          sessionId: "q1",
          projectName: "Project 1",
          actionKind: "auto_resume",
          summary: "再開を判断",
          reason: "停止が長い",
          outcome: "ok",
        },
      ],
      [
        {
          id: "r1",
          timestampEpoch: 300,
          projectId: "p1",
          projectName: "Project 1",
          operation: "pr_merge",
          operationLabel: "マージ",
          targetId: "#10",
          outcome: "executed",
          reason: "承認済み",
        },
      ],
      new Map([["q1", sessionRef]])
    );
    expect(items.map((i) => i.id)).toEqual(["history:h1", "operation:r1", "history:h2"]);
    expect(items.map((i) => i.category)).toEqual(["patrol", "operation", "decision"]);
    expect(items.map((i) => i.outcomeLabel)).toEqual(["巡回", "実行済み", "decision"]);
    expect(items[1]?.summary).toBe("マージ (#10)");
    expect(items[2]?.target).toEqual(sessionRef);
    expect(items[0]?.reason).toBeUndefined();
  });
});

describe("fetchChiaBots", () => {
  it("実行セッションの ID を読む", async () => {
    const request = spyOn(globalThis, "fetch");
    try {
      request.mockResolvedValueOnce(
        Response.json({
          status: "ok",
          bots: [],
          tasks: [
            { ...makeBotTask(), executionSessionId: "chia-chat-p1--t1" },
            { ...makeBotTask({ id: "t2" }), executionSessionId: "" },
          ],
        })
      );
      const tasks = (await fetchChiaBots())?.tasks ?? [];
      expect(tasks.map((t) => t.executionSessionId)).toEqual(["chia-chat-p1--t1", undefined]);
    } finally {
      request.mockRestore();
    }
  });
});
