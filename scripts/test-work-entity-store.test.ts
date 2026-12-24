import { describe, expect, it } from "bun:test";
import type { ChiaChatHistoryResponse, ChiaHistoryEntry, ChiaOperationsResponse } from "../src/lib/chia";
import type { WorkEntityRef, WorkEntitySource } from "../src/lib/workEntity";
import {
  createWorkEntityStore,
  type ChiaHistoryFetchers,
  type ChiaSnapshotInput,
  type SessionSnapshotInput,
} from "../src/lib/workEntityStore";
import {
  makeActivity,
  makeBot,
  makeBotTask,
  makeChiaStatus,
  makeEpic,
  makeQuick,
  makeSub,
} from "./work-entity-fixtures";

const CHIA: WorkEntityRef = { kind: "chia_resident" };
const QUICK: WorkEntityRef = { kind: "quick_session", sessionId: "q1", projectId: "p1" };
const SUB: WorkEntityRef = { kind: "epic_sub_item", sessionId: "sub1", epicId: "epic1", projectId: "p1" };

const CHAT: ChiaChatHistoryResponse = {
  status: "ok",
  messages: [{ id: "m1", role: "user", content: "状況は？", timestampEpoch: 10, delegatedTasks: [] }],
};
const HISTORY: ChiaHistoryEntry[] = [
  { id: "h1", timestampEpoch: 20, eventType: "patrol", sessionId: "q1", actionKind: "monitor", summary: "巡回", reason: "", outcome: "ok" },
];
const OPERATIONS: ChiaOperationsResponse = { status: "ok", approvals: [], proposals: [], records: [] };

function makeFetchers(overrides: Partial<ChiaHistoryFetchers> = {}): ChiaHistoryFetchers & { calls: number } {
  const fetchers = {
    calls: 0,
    fetchChat: () => {
      fetchers.calls += 1;
      return Promise.resolve(CHAT);
    },
    fetchHistory: () => Promise.resolve(HISTORY),
    fetchOperations: () => Promise.resolve(OPERATIONS),
    ...overrides,
  };
  return fetchers;
}

function sessionInput(overrides: Partial<SessionSnapshotInput> = {}): SessionSnapshotInput {
  const sub = makeSub();
  return {
    projectId: "p1",
    quickSessions: [makeQuick({ sessionLogs: [{ id: "l1", role: "user", timestamp: "t", content: "hi" }] })],
    epics: [makeEpic([sub])],
    ...overrides,
  };
}

function chiaInput(overrides: Partial<ChiaSnapshotInput> = {}): ChiaSnapshotInput {
  return {
    activity: makeActivity("executing"),
    status: makeChiaStatus(),
    bots: { status: "ok", bots: [makeBot()], tasks: [makeBotTask(), makeBotTask({ id: "t2", sessionId: "q1" })] },
    operations: OPERATIONS,
    ...overrides,
  };
}

function countNotifications(source: WorkEntitySource): { count: () => number; stop: () => void } {
  let count = 0;
  const stop = source.subscribe(() => {
    count += 1;
  });
  return { count: () => count, stop };
}

describe("createWorkEntityStore: 共通インターフェースでの一覧・状態・履歴", () => {
  it("セッションと Chia を同じ一覧で返す（Chia、Bot タスク、単発、Epic の子の順）", () => {
    const store = createWorkEntityStore({ chiaFetchers: makeFetchers() });
    store.updateSessions(sessionInput());
    store.updateChia(chiaInput());
    const { entities } = store.getSnapshot();
    expect(entities.map((e) => e.ref.kind)).toEqual([
      "chia_resident",
      "chia_bot_task",
      "chia_bot_task",
      "quick_session",
      "epic_sub_item",
    ]);
    expect(entities[1]?.parent).toEqual(CHIA);
    expect(entities[2]?.parent).toEqual(QUICK);
  });

  it("どの種別も getEntity で状態を引ける", () => {
    const store = createWorkEntityStore({ chiaFetchers: makeFetchers() });
    store.updateSessions(sessionInput());
    store.updateChia(chiaInput());
    expect(store.getEntity(CHIA)?.status.tone).toBe("running");
    expect(store.getEntity(QUICK)?.status.tone).toBe("review");
    expect(store.getEntity(SUB)?.status.label).toBeTruthy();
    expect(store.getEntity({ kind: "quick_session", sessionId: "missing", projectId: "p1" })).toBeUndefined();
  });

  it("セッションの履歴は保存済みのログをそのまま返す", () => {
    const input = sessionInput();
    const store = createWorkEntityStore();
    store.updateSessions(input);
    const history = store.getHistory(QUICK);
    expect(history.activity).toEqual({ state: "unsupported" });
    expect(history.conversation.kind).toBe("session_logs");
    if (history.conversation.source.state !== "ready") throw new Error("ready のはず");
    expect(history.conversation.source.items).toBe(input.quickSessions[0]?.sessionLogs ?? []);
  });

  it("Chia の履歴は not_loaded → loading → ready と進み、会話と活動を返す", async () => {
    const fetchers = makeFetchers();
    const store = createWorkEntityStore({ chiaFetchers: fetchers });
    store.updateSessions(sessionInput());
    store.updateChia(chiaInput());
    expect(store.getHistory(CHIA).conversation.source.state).toBe("not_loaded");

    const loading = store.loadHistory(CHIA);
    expect(store.getHistory(CHIA).activity.state).toBe("loading");
    await loading;

    const history = store.getHistory(CHIA);
    if (history.conversation.kind !== "items" || history.conversation.source.state !== "ready") {
      throw new Error("ready のはず");
    }
    expect(history.conversation.source.items.map((m) => m.content)).toEqual(["状況は？"]);
    if (history.activity.state !== "ready") throw new Error("ready のはず");
    expect(history.activity.items[0]?.target).toEqual(QUICK);

    await store.loadHistory(CHIA);
    expect(fetchers.calls).toBe(1);
  });

  it("Chia の取得に失敗したら error にし、読み直しで回復する", async () => {
    let fail = true;
    const store = createWorkEntityStore({
      chiaFetchers: makeFetchers({ fetchChat: () => Promise.resolve(fail ? null : CHAT) }),
    });
    await store.loadHistory(CHIA);
    expect(store.getHistory(CHIA).activity).toEqual({ state: "error", message: "Chia の会話を取得できませんでした" });
    fail = false;
    await store.loadHistory(CHIA);
    expect(store.getHistory(CHIA).activity.state).toBe("ready");
  });

  it("Bot タスクの履歴は取得経路が未決なので unsupported", () => {
    const store = createWorkEntityStore({ chiaFetchers: makeFetchers() });
    store.updateChia(chiaInput());
    const ref = store.getSnapshot().entities[1]?.ref;
    if (!ref) throw new Error("Bot タスクがあるはず");
    expect(store.getHistory(ref)).toEqual({
      conversation: { kind: "items", source: { state: "unsupported" } },
      activity: { state: "unsupported" },
    });
  });
});

describe("createWorkEntityStore: 購読", () => {
  it("更新で通知し、解除後は通知しない", () => {
    const store = createWorkEntityStore();
    const listener = countNotifications(store);
    store.updateSessions(sessionInput());
    expect(listener.count()).toBe(1);
    listener.stop();
    store.updateSessions(sessionInput());
    expect(listener.count()).toBe(1);
  });

  it("同じ入力では通知せず、スナップショットと履歴の参照も変えない", () => {
    const store = createWorkEntityStore({ chiaFetchers: makeFetchers() });
    const input = sessionInput();
    store.updateSessions(input);
    store.updateChia(chiaInput());
    const snapshot = store.getSnapshot();
    const history = store.getHistory(QUICK);
    const listener = countNotifications(store);

    store.updateSessions({ ...input });
    // ポーリングのたびに新しいオブジェクトになり、activity.updatedAtEpoch だけ現在時刻に変わる。
    store.updateChia(chiaInput({ activity: makeActivity("executing", { updatedAtEpoch: 9999 }) }));

    expect(listener.count()).toBe(0);
    expect(store.getSnapshot()).toBe(snapshot);
    expect(store.getHistory(QUICK)).toBe(history);
  });

  it("Chia の内容が変われば通知し、スナップショットを差し替える", () => {
    const store = createWorkEntityStore({ chiaFetchers: makeFetchers() });
    store.updateChia(chiaInput());
    const before = store.getSnapshot();
    const listener = countNotifications(store);
    store.updateChia(chiaInput({ activity: makeActivity("waiting_human") }));
    expect(listener.count()).toBe(1);
    expect(store.getSnapshot()).not.toBe(before);
    expect(store.getEntity(CHIA)?.status.tone).toBe("attention");
  });

  it("Chia を使えなくなったら一覧から外す", () => {
    const store = createWorkEntityStore();
    store.updateSessions(sessionInput());
    store.updateChia(chiaInput());
    store.updateChia(null);
    expect(store.getSnapshot().entities.map((e) => e.ref.kind)).toEqual(["quick_session", "epic_sub_item"]);
  });

  it("updateChiaHistory で渡した履歴を取得し直さずに届ける", () => {
    const fetchers = makeFetchers();
    const store = createWorkEntityStore({ chiaFetchers: fetchers });
    const listener = countNotifications(store);
    const input = { messages: CHAT.messages, history: HISTORY, records: [] };
    store.updateChiaHistory(input);
    store.updateChiaHistory({ ...input });
    expect(listener.count()).toBe(1);
    expect(store.getHistory(CHIA).activity.state).toBe("ready");
    expect(fetchers.calls).toBe(0);
  });
});

it("取得中に updateChiaHistory で届いた履歴を、古い取得結果で上書きしない", async () => {
  let resolveChat = (_value: ChiaChatHistoryResponse) => {};
  const store = createWorkEntityStore({
    chiaFetchers: makeFetchers({
      fetchChat: () =>
        new Promise<ChiaChatHistoryResponse>((resolve) => {
          resolveChat = resolve;
        }),
    }),
  });
  const loading = store.loadHistory(CHIA);
  const fresh = { id: "m2", role: "assistant" as const, content: "新しい", timestampEpoch: 30, delegatedTasks: [] };
  store.updateChiaHistory({ messages: [fresh], history: [], records: [] });
  resolveChat(CHAT);
  await loading;
  const source = store.getHistory(CHIA).conversation.source;
  if (source.state !== "ready") throw new Error("ready のはず");
  expect(source.items.map((m) => m.content)).toEqual(["新しい"]);
});

describe("createWorkEntityStore: セッションの遅延読込", () => {
  const stub = makeQuick({ logsLoaded: false, externalizedLogCount: 200 });

  it("要求を1回だけ出し、呼び出し側がログを反映すると ready になる", async () => {
    const requested: WorkEntityRef[] = [];
    let resolveRequest = () => {};
    const store = createWorkEntityStore({
      requestSessionLogs: (ref) => {
        requested.push(ref);
        return new Promise<void>((resolve) => {
          resolveRequest = resolve;
        });
      },
    });
    store.updateSessions(sessionInput({ quickSessions: [stub] }));
    expect(store.getHistory(QUICK).conversation.source.state).toBe("not_loaded");

    const first = store.loadHistory(QUICK);
    const second = store.loadHistory(QUICK);
    expect(store.getHistory(QUICK).conversation.source.state).toBe("loading");
    expect(requested).toEqual([QUICK]);

    const logs = [{ id: "l1", role: "assistant" as const, timestamp: "t", content: "done" }];
    store.updateSessions(sessionInput({ quickSessions: [{ ...stub, logsLoaded: true, sessionLogs: logs }] }));
    resolveRequest();
    await Promise.all([first, second]);
    const source = store.getHistory(QUICK).conversation.source;
    if (source.state !== "ready") throw new Error("ready のはず");
    expect(source.items).toBe(logs);
  });

  it("要求が失敗したら error を返す", async () => {
    const store = createWorkEntityStore({
      requestSessionLogs: () => Promise.reject(new Error("ログの読み込みに失敗")),
    });
    store.updateSessions(sessionInput({ quickSessions: [stub] }));
    await store.loadHistory(QUICK);
    expect(store.getHistory(QUICK).conversation.source).toEqual({ state: "error", message: "ログの読み込みに失敗" });
  });
});
