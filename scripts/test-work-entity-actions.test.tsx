import { describe, expect, it } from "bun:test";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { ChiaChatMessage } from "../src/lib/chia";
import { mergeResidentAttentionItems, type ResidentAttentionItem } from "../src/lib/residentAgent";
import type { WorkEntityAction, WorkEntityRef } from "../src/lib/workEntity";
import {
  describeActionConfirmation,
  FAILURE_ACTION_IDS,
  HEADER_ACTION_IDS,
  pickWorkEntityActions,
  POPOVER_ACTION_IDS,
  resolveAttentionItemTarget,
  resolveWorkEntityOpen,
  ROW_ACTION_IDS,
  runWorkEntityAction,
  type WorkEntityActionEffects,
} from "../src/lib/workEntityActions";
import { toActivityItems, toConversationItem } from "../src/lib/workEntityAdapters/chiaHistory";
import { fromChiaBotTask } from "../src/lib/workEntityAdapters/chiaBotTask";
import { fromChiaResident } from "../src/lib/workEntityAdapters/chiaResident";
import { fromEpicSubItem, fromQuickSession } from "../src/lib/workEntityAdapters/session";
import { ActivityList } from "../src/components/ActivityList";
import { ConversationView } from "../src/components/ConversationView";
import { WorkEntityActionBar } from "../src/components/WorkEntityActionBar";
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

const noop = () => {};

function ids(actions: readonly WorkEntityAction[]): string[] {
  return actions.map((a) => a.request.id);
}

function chia(phase: Parameters<typeof makeActivity>[0], overrides: Parameters<typeof makeActivity>[1] = {}) {
  return fromChiaResident({ activity: makeActivity(phase, overrides), status: makeChiaStatus(), operations: null });
}

function recordingEffects(): { calls: string[]; effects: WorkEntityActionEffects } {
  const calls: string[] = [];
  const effects: WorkEntityActionEffects = {
    open: (ref, section) => calls.push(`open:${ref.kind}:${section ?? "-"}`),
    rename: (ref) => calls.push(`rename:${ref.kind}`),
    togglePin: (ref) => calls.push(`pin:${ref.kind}`),
    archive: (ref) => calls.push(`archive:${ref.kind}`),
    stopSession: (ref) => calls.push(`stop:${ref.kind}`),
    setResidentPaused: (paused) => calls.push(`paused:${paused}`),
    retryEvaluate: () => calls.push("retry"),
    cancelEvaluate: () => calls.push("cancel_evaluate"),
    openSettings: () => calls.push("settings"),
    openProviderLogin: () => calls.push("login"),
    controlBot: (botId, action) => calls.push(`bot:${botId}:${action}`),
    interruptBotTask: (taskId, attemptId) => calls.push(`interrupt:${taskId}:${attemptId}`),
  };
  return { calls, effects };
}

describe("Chia で実行できない操作の扱い", () => {
  it("名前変更・ピン留め・アーカイブ・停止は Chia の操作の一覧に無く、行にもヘッダーにも出ない", () => {
    const entity = chia("monitoring");
    for (const id of ["rename", "pin", "archive", "stop_session"]) {
      expect(ids(entity.actions)).not.toContain(id);
    }
    expect(pickWorkEntityActions(entity, ROW_ACTION_IDS)).toHaveLength(0);
    expect(ids(pickWorkEntityActions(entity, HEADER_ACTION_IDS))).toEqual(["pause_resident", "open_settings"]);
  });

  it("セッションには Chia 全体の操作（一時停止・再評価・設定）が無い", () => {
    const entity = fromQuickSession(makeQuick());
    expect(ids(pickWorkEntityActions(entity, HEADER_ACTION_IDS))).toEqual([]);
    expect(ids(pickWorkEntityActions(entity, ROW_ACTION_IDS))).toEqual(["pin", "rename", "archive"]);
  });

  it("接続できない間は、Chia に届く操作を押せない状態で出す", () => {
    const entity = fromChiaResident({
      activity: makeActivity("disconnected", { llmError: makeLlmError({ authRequired: false }) }),
      status: makeChiaStatus(),
      operations: null,
    });
    const header = pickWorkEntityActions(entity, HEADER_ACTION_IDS);
    expect(header.find((a) => a.request.id === "pause_resident")?.disabledReason).toBe("Chia に接続できません");
    expect(header.find((a) => a.request.id === "open_settings")?.disabledReason).toBeUndefined();
  });

  it("停止を要求している間は、停止ボタンを押せない状態で出す", () => {
    const running = makeQuick({ status: "running" });
    const idle = fromQuickSession(running);
    const stopping = fromQuickSession(running, { stoppingSessionId: running.id });
    expect(idle.actions.find((a) => a.request.id === "stop_session")?.disabledReason).toBeUndefined();
    expect(stopping.actions.find((a) => a.request.id === "stop_session")?.disabledReason).toBe("停止しています");
  });

  it("描画では一覧に無い操作を出さず、押せない操作は disabled と理由を出す", () => {
    const entity = fromChiaResident({
      activity: makeActivity("disconnected"),
      status: makeChiaStatus(),
      operations: null,
    });
    const html = renderToStaticMarkup(
      <WorkEntityActionBar entity={entity} ids={[...ROW_ACTION_IDS, ...HEADER_ACTION_IDS]} mode="text" onAction={noop} />
    );
    expect(html).not.toContain('data-action="rename"');
    expect(html).not.toContain('data-action="stop_session"');
    expect(html).toMatch(/<button[^>]*title="Chia に接続できません"[^>]*disabled=""[^>]*data-action="pause_resident"/);
  });
});

describe("動けない理由の欄から直す操作", () => {
  it("一時停止中でも、今の判断で起きた認証エラーなら再開・再評価・認証設定を出す", () => {
    const entity = fromChiaResident({
      activity: makeActivity("paused", { llmError: makeLlmError() }),
      status: makeChiaStatus({ paused: true }),
      operations: null,
    });
    expect(ids(entity.actions)).toEqual(["open", "resume_resident", "retry_evaluate", "open_settings", "open_provider_login"]);
    expect(ids(pickWorkEntityActions(entity, FAILURE_ACTION_IDS))).toEqual(["open_provider_login", "retry_evaluate"]);
  });

  it("失敗の欄のボタンは既存の test id と見た目の class を保つ", () => {
    const entity = chia("monitoring", { llmError: makeLlmError() });
    const html = renderToStaticMarkup(
      <WorkEntityActionBar
        entity={entity}
        ids={FAILURE_ACTION_IDS}
        mode="text"
        primaryClassName="btn-primary-sm"
        secondaryClassName="btn-secondary-sm"
        testIds={{ open_provider_login: "attention-open-provider-login", retry_evaluate: "attention-retry-chia-eval" }}
        onAction={noop}
      />
    );
    expect(html).toMatch(/class="btn-primary-sm"[^>]*data-testid="attention-open-provider-login"/);
    expect(html).toMatch(/class="btn-secondary-sm"[^>]*data-testid="attention-retry-chia-eval"/);
  });
});

describe("行のボタンは今の見た目と読み上げを保つ", () => {
  it("単発セッションはピン留め・名前変更・アーカイブの順で、既存のクラスと aria-label を出す", () => {
    const entity = fromQuickSession(makeQuick({ title: "作業", pinned: true }));
    const html = renderToStaticMarkup(
      <WorkEntityActionBar entity={entity} ids={ROW_ACTION_IDS} mode="row" onAction={noop} />
    );
    expect(html.indexOf("row-hover-pin-btn pinned")).toBeLessThan(html.indexOf("row-hover-edit-btn"));
    expect(html.indexOf("row-hover-edit-btn")).toBeLessThan(html.indexOf("row-hover-delete-btn"));
    expect(html).toContain('aria-label="作業 のピン留めを解除"');
    expect(html).toContain('aria-label="作業 のタイトルを編集"');
    expect(html).toContain('aria-label="作業 をアーカイブ"');
  });

  it("Epic の子はピン留めを出さない", () => {
    const sub = makeSub();
    const entity = fromEpicSubItem(sub, makeEpic([sub]));
    expect(ids(pickWorkEntityActions(entity, ROW_ACTION_IDS))).toEqual(["rename", "archive"]);
  });
});

describe("確認を挟む操作", () => {
  it("Chia 全体に効く一時停止・再開は確認を挟み、行だけの操作は挟まない", () => {
    const running = chia("monitoring");
    const paused = chia("paused");
    const pause = running.actions.find((a) => a.request.id === "pause_resident");
    const resume = paused.actions.find((a) => a.request.id === "resume_resident");
    const settings = running.actions.find((a) => a.request.id === "open_settings");
    if (!pause || !resume || !settings) throw new Error("Chia の操作が足りない");
    expect(describeActionConfirmation(running, pause)?.confirmLabel).toBe("一時停止する");
    expect(describeActionConfirmation(paused, resume)?.confirmLabel).toBe("再開する");
    expect(describeActionConfirmation(running, settings)).toBeUndefined();
  });
});

describe("runWorkEntityAction", () => {
  it("一時停止と再開は今の状態を反転させず、要求のとおりに送る", () => {
    const { calls, effects } = recordingEffects();
    const ref: WorkEntityRef = { kind: "chia_resident" };
    runWorkEntityAction(ref, { id: "pause_resident" }, effects);
    runWorkEntityAction(ref, { id: "resume_resident" }, effects);
    expect(calls).toEqual(["paused:true", "paused:false"]);
  });

  it("派生 Bot の一時停止・再開・中断は、それぞれの API に Bot と試行を渡す", () => {
    const task = makeBotTask({ status: "running", attemptId: "a1" });
    const entity = fromChiaBotTask(task, makeBot(), new Map());
    const { calls, effects } = recordingEffects();
    for (const action of entity.actions) runWorkEntityAction(entity.ref, action.request, effects);
    expect(calls).toEqual(["open:chia_resident:conversation", "bot:bot1:pause", "interrupt:t1:a1"]);
  });

  it("開く操作の target があればそちらを開く", () => {
    const { calls, effects } = recordingEffects();
    runWorkEntityAction(
      { kind: "quick_session", sessionId: "q1" },
      { id: "open", target: { kind: "chia_resident" }, section: "approvals" },
      effects
    );
    expect(calls).toEqual(["open:chia_resident:approvals"]);
  });
});

describe("resolveWorkEntityOpen", () => {
  const context = { activeProjectId: "p1", findEpicIdOfSession: (id: string) => (id === "merged" ? "epic9" : undefined) };

  it("Chia は区画を指定して開き、省略すると会話を開く", () => {
    expect(resolveWorkEntityOpen({ kind: "chia_resident" }, "approvals", context)).toEqual({
      kind: "chia",
      section: "approvals",
    });
    expect(resolveWorkEntityOpen({ kind: "chia_resident" }, undefined, context)).toEqual({
      kind: "chia",
      section: "conversation",
    });
  });

  it("Epic の子は Epic を選んで開く", () => {
    const plan = resolveWorkEntityOpen(
      { kind: "epic_sub_item", sessionId: "s1", epicId: "e1", projectId: "p1" },
      undefined,
      context
    );
    expect(plan).toEqual({ kind: "session", sessionId: "s1", epicId: "e1", switchProjectId: undefined });
  });

  it("単発として渡された ID が今のプロジェクトで Epic に移っていれば、Epic の子として開く", () => {
    const plan = resolveWorkEntityOpen({ kind: "quick_session", sessionId: "merged", projectId: "p1" }, undefined, context);
    expect(plan).toEqual({ kind: "session", sessionId: "merged", epicId: "epic9", switchProjectId: undefined });
  });

  it("別のプロジェクトのセッションは、先にプロジェクトを切り替える", () => {
    const plan = resolveWorkEntityOpen({ kind: "quick_session", sessionId: "merged", projectId: "p2" }, undefined, context);
    expect(plan).toEqual({ kind: "session", sessionId: "merged", epicId: undefined, switchProjectId: "p2" });
  });

  it("派生 Bot タスクは実行セッションを開けないので、Chia の会話を開く", () => {
    const entity = fromChiaBotTask(makeBotTask(), makeBot(), new Map());
    expect(resolveWorkEntityOpen(entity.ref, undefined, context)).toEqual({ kind: "chia", section: "conversation" });
  });
});

function residentItem(overrides: Partial<ResidentAttentionItem>): ResidentAttentionItem {
  return {
    projectId: "p1",
    projectName: "P1",
    id: "x",
    kind: "quick_session",
    title: "t",
    agent: "chia",
    stopReason: "needs_input",
    reasonLabel: "",
    questionSummary: "",
    waitingMs: 0,
    blockedWorkCount: 1,
    priorityScore: 1,
    ...overrides,
  };
}

describe("要対応キューの開く先", () => {
  it("Chia の承認待ちと本番反映の失敗は、丸める前の stopReason から Chia の区画を決める", () => {
    const merged = mergeResidentAttentionItems(
      [],
      [
        residentItem({ id: "approval-1", stopReason: "chia_approval_pr_merge", priorityScore: 3 }),
        residentItem({ id: "chia-deploy-failed:p1:0", stopReason: "chia_production_deploy_failed", priorityScore: 2 }),
        residentItem({ id: "sub1", kind: "epic_sub_item", epicId: "e1", stopReason: "ci_or_conflict", priorityScore: 1 }),
      ]
    );
    expect(merged.map((item) => item.stopReason)).toEqual(["needs_input", "needs_input", "ci_or_conflict"]);
    expect(merged.map(resolveAttentionItemTarget)).toEqual([
      { ref: { kind: "chia_resident" }, section: "approvals" },
      { ref: { kind: "chia_resident" }, section: "activity" },
      { ref: { kind: "epic_sub_item", sessionId: "sub1", epicId: "e1", projectId: "p1" }, section: undefined },
    ]);
  });

  it("手元で作った項目は kind と epicId からセッションを開く", () => {
    expect(resolveAttentionItemTarget({ id: "q1", projectId: "p1" })).toEqual({
      ref: { kind: "quick_session", sessionId: "q1", projectId: "p1" },
      section: undefined,
    });
  });
});

describe("履歴の共通部品", () => {
  const messages: ChiaChatMessage[] = [
    { id: "m1", role: "user", content: "今何をしている？", timestampEpoch: 100, delegatedTasks: [] },
    {
      id: "m2",
      role: "assistant",
      content: "巡回中です\n次の行",
      timestampEpoch: 110,
      provider: "codex",
      delegatedTasks: ["調査"],
      llmError: {
        code: "rate_limit",
        kindLabel: "利用上限",
        providerLabel: "Codex",
        reason: "上限に達しました",
        recoveryAction: "待ってから再試行",
        authRequired: false,
        retryable: true,
      },
    },
  ];

  it("会話はセッションと同じ吹き出しで描き、Chia の data-testid を保つ", () => {
    const html = renderToStaticMarkup(
      <ConversationView
        items={messages.map(toConversationItem)}
        userLabel="あなた"
        assistantLabel="Chia"
        testIdPrefix="chia-chat"
        onRetry={noop}
      />
    );
    expect(html).toContain('class="chat-msg-row user" data-testid="chia-chat-msg-user"');
    expect(html).toContain('class="chat-msg-row assistant" data-testid="chia-chat-msg-assistant"');
    expect(html).toContain('class="chat-user-bubble"');
    expect(html).toContain('data-testid="chia-chat-llm-error"');
    expect(html).toContain('data-testid="chia-chat-retry-btn"');
    expect(html).toContain("委任タスク: 調査");
    expect(html).toContain("<br/>");
  });

  it("活動は操作の記録だけ結果の色を付け、空なら既存の空表示を出す", () => {
    const items = toActivityItems(
      [{ id: "h1", timestampEpoch: 100, eventType: "patrol", summary: "巡回", reason: "", projectName: "P1" }],
      [
        {
          id: "r1",
          timestampEpoch: 200,
          operation: "pr_merge",
          operationLabel: "PR のマージ",
          targetId: "#1",
          outcome: "executed",
          reason: "承認済み",
          projectName: "P1",
        },
      ]
    );
    const html = renderToStaticMarkup(
      <ActivityList items={items} emptyText="なし" testId="chia-history-panel" emptyTestId="chia-history-empty" />
    );
    expect(html).toContain('data-testid="chia-history-panel"');
    expect(html).toContain("chia-badge chia-badge--executed");
    expect(html.indexOf("PR のマージ")).toBeLessThan(html.indexOf("巡回"));
    expect(
      renderToStaticMarkup(<ActivityList items={[]} emptyText="なし" emptyTestId="chia-history-empty" />)
    ).toContain('data-testid="chia-history-empty"');
  });
});

describe("置き場所ごとの操作の一覧", () => {
  it("ポップオーバーと失敗表示は Chia の操作だけを出す", () => {
    const entity = fromChiaResident({
      activity: makeActivity("monitoring", { llmError: makeLlmError() }),
      status: makeChiaStatus(),
      operations: null,
    });
    expect(ids(pickWorkEntityActions(entity, POPOVER_ACTION_IDS))).toEqual(["open", "pause_resident", "open_settings"]);
    expect(ids(pickWorkEntityActions(entity, FAILURE_ACTION_IDS))).toEqual(["open_provider_login", "retry_evaluate"]);
  });

  it("judging / delegating 中はヘッダーとポップオーバーに確認なしの「判断を中断」を出し、実行で cancelEvaluate を呼ぶ", () => {
    for (const phase of ["judging", "delegating"] as const) {
      const entity = chia(phase);
      const cancelAction = entity.actions.find((a) => a.request.id === "cancel_evaluate");
      expect(cancelAction).toMatchObject({
        label: "判断を中断",
        scope: "entity",
      });
      expect(describeActionConfirmation(entity, cancelAction!)).toBeUndefined();
      expect(ids(pickWorkEntityActions(entity, HEADER_ACTION_IDS))).toEqual([
        "cancel_evaluate",
        "pause_resident",
        "open_settings",
      ]);
      expect(ids(pickWorkEntityActions(entity, POPOVER_ACTION_IDS))).toEqual([
        "open",
        "cancel_evaluate",
        "pause_resident",
        "open_settings",
      ]);

      const { calls, effects } = recordingEffects();
      runWorkEntityAction(entity.ref, { id: "cancel_evaluate" }, effects);
      expect(calls).toEqual(["cancel_evaluate"]);
    }

    for (const phase of ["monitoring", "paused", "completed"] as const) {
      expect(ids(chia(phase).actions)).not.toContain("cancel_evaluate");
    }
  });
});
