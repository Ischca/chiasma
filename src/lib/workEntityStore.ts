/**
 * セッションと Chia を `WorkEntitySource` の1つの口で取得・購読するストア。
 * 入力（quickSessions / epics / Chia の各 API 応答）は呼び出し側が渡す。ストア自身はポーリングしない。
 * 履歴だけは開いたときに読むので、Chia の会話・活動の取得関数と、セッションの遅延読込の要求を注入できる。
 */
import {
  fetchChiaChatHistory,
  fetchChiaHistory,
  fetchChiaOperations,
  type ChiaActivityState,
  type ChiaBotsResponse,
  type ChiaChatHistoryResponse,
  type ChiaChatMessage,
  type ChiaHistoryEntry,
  type ChiaOperationRecord,
  type ChiaOperationsResponse,
  type ChiaStatusResponse,
} from "./chia";
import type {
  ActivityItem,
  ConversationItem,
  ConversationSource,
  HistorySource,
  WorkEntity,
  WorkEntityHistory,
  WorkEntityRef,
  WorkEntitySnapshot,
  WorkEntitySource,
} from "./workEntity";
import { workEntityKey } from "./workEntity";
import { fromChiaBotTask } from "./workEntityAdapters/chiaBotTask";
import { toActivityItems, toConversationItem } from "./workEntityAdapters/chiaHistory";
import { fromChiaResident } from "./workEntityAdapters/chiaResident";
import {
  buildSessionRefIndex,
  fromEpicSubItem,
  fromQuickSession,
  toSessionConversation,
} from "./workEntityAdapters/session";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../types/kanban";

export interface SessionSnapshotInput {
  projectId?: string | undefined;
  quickSessions: readonly QuickStandaloneSession[];
  epics: readonly EpicGroup[];
  managedRunStates?: Record<string, string> | undefined;
}

export interface ChiaSnapshotInput {
  activity: ChiaActivityState;
  status: ChiaStatusResponse | null;
  bots: ChiaBotsResponse | null;
  operations: ChiaOperationsResponse | null;
}

export interface ChiaHistoryInput {
  messages: readonly ChiaChatMessage[];
  history: readonly ChiaHistoryEntry[];
  records: readonly ChiaOperationRecord[];
}

export interface ChiaHistoryFetchers {
  fetchChat: () => Promise<ChiaChatHistoryResponse | null>;
  fetchHistory: () => Promise<ChiaHistoryEntry[]>;
  fetchOperations: () => Promise<ChiaOperationsResponse | null>;
}

export interface WorkEntityStoreOptions {
  chiaFetchers?: ChiaHistoryFetchers | undefined;
  /**
   * `logsLoaded: false` のセッションの会話を読み込む要求。読み込んだログは呼び出し側が
   * quickSessions / epics に反映し、`updateSessions` で渡し直す。
   */
  requestSessionLogs?: ((ref: WorkEntityRef) => Promise<void>) | undefined;
}

export interface WorkEntityStore extends WorkEntitySource {
  updateSessions: (input: SessionSnapshotInput) => void;
  /** Chia を使えないとき（ブリッジ未接続の初期状態など）は null。 */
  updateChia: (input: ChiaSnapshotInput | null) => void;
  /** Chia 画面が既に取得した会話・活動を渡す。取得し直さずに購読側へ届ける。 */
  updateChiaHistory: (input: ChiaHistoryInput) => void;
}

const DEFAULT_CHIA_FETCHERS: ChiaHistoryFetchers = {
  fetchChat: fetchChiaChatHistory,
  fetchHistory: fetchChiaHistory,
  fetchOperations: fetchChiaOperations,
};

const UNSUPPORTED: { state: "unsupported" } = { state: "unsupported" };

type ChiaHistoryState =
  | { state: "idle" }
  | { state: "loading" }
  | { state: "ready"; conversation: readonly ConversationItem[]; activity: readonly ActivityItem[]; input: ChiaHistoryInput }
  | { state: "error"; message: string };

/**
 * Chia の状態は 15 秒ごとのポーリングで毎回新しいオブジェクトになる。
 * `deriveChiaActivityState` はバックエンドの活動が無いと `updatedAtEpoch` に現在時刻を入れるので、
 * それを除いた内容で変化を判定する。
 */
function chiaFingerprint(input: ChiaSnapshotInput | null): string {
  if (!input) return "null";
  const activity = { ...input.activity, updatedAtEpoch: 0 };
  return JSON.stringify([activity, input.status, input.bots, input.operations]);
}

function sameSessionInput(a: SessionSnapshotInput | null, b: SessionSnapshotInput): boolean {
  return (
    a !== null &&
    a.projectId === b.projectId &&
    a.quickSessions === b.quickSessions &&
    a.epics === b.epics &&
    a.managedRunStates === b.managedRunStates
  );
}

function buildSessionEntities(input: SessionSnapshotInput): WorkEntity[] {
  const context = { projectId: input.projectId, managedRunStates: input.managedRunStates };
  const quick = input.quickSessions.map((session) => fromQuickSession(session, context));
  const subs = input.epics.flatMap((epic) =>
    epic.items.map((item) => fromEpicSubItem(item, epic, context))
  );
  return [...quick, ...subs];
}

function buildChiaEntities(
  input: ChiaSnapshotInput | null,
  sessionRefs: ReadonlyMap<string, WorkEntityRef>
): WorkEntity[] {
  if (!input) return [];
  const botsById = new Map((input.bots?.bots ?? []).map((bot) => [bot.id, bot]));
  const tasks = (input.bots?.tasks ?? []).map((task) =>
    fromChiaBotTask(task, botsById.get(task.botId), sessionRefs)
  );
  return [fromChiaResident(input), ...tasks];
}

function toSnapshot(entities: WorkEntity[]): WorkEntitySnapshot {
  return { entities, byKey: new Map(entities.map((entity) => [workEntityKey(entity.ref), entity])) };
}

function toChiaReady(input: ChiaHistoryInput, sessionRefs: ReadonlyMap<string, WorkEntityRef>): ChiaHistoryState {
  return {
    state: "ready",
    input,
    conversation: input.messages.map(toConversationItem),
    activity: toActivityItems(input.history, input.records, sessionRefs),
  };
}

function chiaHistorySources(
  history: ChiaHistoryState,
  load: () => Promise<void>
): { conversation: HistorySource<ConversationItem>; activity: HistorySource<ActivityItem> } {
  switch (history.state) {
    case "idle":
      return { conversation: { state: "not_loaded", load }, activity: { state: "not_loaded", load } };
    case "loading":
      return { conversation: { state: "loading" }, activity: { state: "loading" } };
    case "error":
      return { conversation: history, activity: history };
    case "ready":
      return {
        conversation: { state: "ready", items: history.conversation },
        activity: { state: "ready", items: history.activity },
      };
  }
}

async function fetchChiaHistoryInput(fetchers: ChiaHistoryFetchers): Promise<ChiaHistoryInput> {
  const [chat, history, operations] = await Promise.all([
    fetchers.fetchChat(),
    fetchers.fetchHistory(),
    fetchers.fetchOperations(),
  ]);
  if (!chat) throw new Error("Chia の会話を取得できませんでした");
  if (!operations) throw new Error("Chia の操作の記録を取得できませんでした");
  return { messages: chat.messages, history, records: operations.records };
}

function errorMessageOf(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback;
}

function sessionOf(entity: WorkEntity | undefined): QuickStandaloneSession | EpicSubItem | undefined {
  const ext = entity?.extension;
  if (ext?.kind === "quick_session") return ext.session;
  if (ext?.kind === "epic_sub_item") return ext.item;
  return undefined;
}

const UNSUPPORTED_HISTORY: WorkEntityHistory = {
  conversation: { kind: "items", source: UNSUPPORTED },
  activity: UNSUPPORTED,
};

/**
 * 公開メソッドはアロー関数のプロパティにして、`useSyncExternalStore(store.subscribe, store.getSnapshot)`
 * のように束縛せずに渡せるようにする。
 */
class WorkEntityStoreImpl implements WorkEntityStore {
  private readonly listeners = new Set<() => void>();
  private readonly historyCache = new Map<string, WorkEntityHistory>();
  private readonly sessionLoads = new Map<string, Promise<void>>();
  private readonly sessionLoadErrors = new Map<string, string>();
  private readonly chiaFetchers: ChiaHistoryFetchers;
  private readonly requestSessionLogs: WorkEntityStoreOptions["requestSessionLogs"];
  private sessionInput: SessionSnapshotInput | null = null;
  private sessionEntities: WorkEntity[] = [];
  private sessionRefs: ReadonlyMap<string, WorkEntityRef> = new Map();
  private chiaInput: ChiaSnapshotInput | null = null;
  private chiaKey = chiaFingerprint(null);
  private chiaHistory: ChiaHistoryState = { state: "idle" };
  private chiaLoad: Promise<void> | null = null;
  private snapshot: WorkEntitySnapshot = toSnapshot([]);

  constructor(options: WorkEntityStoreOptions) {
    this.chiaFetchers = options.chiaFetchers ?? DEFAULT_CHIA_FETCHERS;
    this.requestSessionLogs = options.requestSessionLogs;
  }

  getSnapshot = (): WorkEntitySnapshot => this.snapshot;

  getEntity = (ref: WorkEntityRef): WorkEntity | undefined => this.snapshot.byKey.get(workEntityKey(ref));

  getHistory = (ref: WorkEntityRef): WorkEntityHistory => {
    const key = workEntityKey(ref);
    const cached = this.historyCache.get(key);
    if (cached) return cached;
    const history = this.computeHistory(ref);
    this.historyCache.set(key, history);
    return history;
  };

  loadHistory = (ref: WorkEntityRef): Promise<void> => {
    switch (ref.kind) {
      case "chia_resident":
        return this.loadChia();
      case "chia_bot_task":
        return Promise.resolve();
      case "quick_session":
      case "epic_sub_item":
        return this.loadSession(ref);
    }
  };

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  updateSessions = (input: SessionSnapshotInput): void => {
    if (sameSessionInput(this.sessionInput, input)) return;
    this.sessionInput = input;
    this.sessionEntities = buildSessionEntities(input);
    this.sessionRefs = buildSessionRefIndex(this.sessionEntities);
    // 活動の対象や Bot タスクの親は、実在するセッションの索引で決まるので組み直す。
    if (this.chiaHistory.state === "ready") {
      this.chiaHistory = toChiaReady(this.chiaHistory.input, this.sessionRefs);
    }
    this.rebuild();
  };

  updateChia = (input: ChiaSnapshotInput | null): void => {
    const nextKey = chiaFingerprint(input);
    if (nextKey === this.chiaKey) return;
    this.chiaKey = nextKey;
    this.chiaInput = input;
    this.rebuild();
  };

  updateChiaHistory = (input: ChiaHistoryInput): void => {
    const current = this.chiaHistory;
    if (current.state === "ready" && JSON.stringify(current.input) === JSON.stringify(input)) return;
    this.chiaHistory = toChiaReady(input, this.sessionRefs);
    this.notify();
  };

  private notify(): void {
    this.historyCache.clear();
    for (const listener of [...this.listeners]) listener();
  }

  private rebuild(): void {
    const chia = buildChiaEntities(this.chiaInput, this.sessionRefs);
    this.snapshot = toSnapshot([...chia, ...this.sessionEntities]);
    this.notify();
  }

  private computeHistory(ref: WorkEntityRef): WorkEntityHistory {
    switch (ref.kind) {
      case "chia_resident": {
        const sources = chiaHistorySources(this.chiaHistory, this.loadChia);
        return { conversation: { kind: "items", source: sources.conversation }, activity: sources.activity };
      }
      case "chia_bot_task":
        // 実行セッションの会話をどの API で読むかは未決（設計書 8章の6）。
        return UNSUPPORTED_HISTORY;
      case "quick_session":
      case "epic_sub_item":
        return this.sessionHistory(ref);
    }
  }

  private sessionHistory(ref: WorkEntityRef): WorkEntityHistory {
    const session = sessionOf(this.getEntity(ref));
    if (!session) return UNSUPPORTED_HISTORY;
    const loadError = this.sessionLoadErrors.get(session.id);
    const conversation: ConversationSource =
      loadError && session.logsLoaded === false
        ? { kind: "session_logs", sessionId: session.id, source: { state: "error", message: loadError } }
        : toSessionConversation(session, () => this.loadSession(ref), this.sessionLoads.has(session.id));
    return { conversation, activity: UNSUPPORTED };
  }

  private loadChia = (): Promise<void> => {
    if (this.chiaLoad) return this.chiaLoad;
    if (this.chiaHistory.state === "ready") return Promise.resolve();
    this.chiaHistory = { state: "loading" };
    this.notify();
    // 取得中に updateChiaHistory で新しい履歴が届いていたら、古い取得結果で上書きしない。
    this.chiaLoad = fetchChiaHistoryInput(this.chiaFetchers)
      .then((input) => {
        if (this.chiaHistory.state === "loading") this.chiaHistory = toChiaReady(input, this.sessionRefs);
      })
      .catch((error: unknown) => {
        if (this.chiaHistory.state !== "loading") return;
        this.chiaHistory = { state: "error", message: errorMessageOf(error, "Chia の履歴を取得できませんでした") };
      })
      .finally(() => {
        this.chiaLoad = null;
        this.notify();
      });
    return this.chiaLoad;
  };

  private loadSession(ref: WorkEntityRef): Promise<void> {
    const session = sessionOf(this.getEntity(ref));
    const request = this.requestSessionLogs;
    if (!session || !request) return Promise.resolve();
    const pending = this.sessionLoads.get(session.id);
    if (pending) return pending;
    if (this.sessionHistory(ref).conversation.source.state === "ready") return Promise.resolve();
    const sessionId = session.id;
    this.sessionLoadErrors.delete(sessionId);
    const promise = request(ref)
      .catch((error: unknown) => {
        this.sessionLoadErrors.set(sessionId, errorMessageOf(error, "会話を読み込めませんでした"));
      })
      .finally(() => {
        this.sessionLoads.delete(sessionId);
        this.notify();
      });
    this.sessionLoads.set(sessionId, promise);
    this.notify();
    return promise;
  }
}

export function createWorkEntityStore(options: WorkEntityStoreOptions = {}): WorkEntityStore {
  return new WorkEntityStoreImpl(options);
}
