/**
 * Chia とセッションを、一覧・状態・履歴・操作で同じ形に揃えるための表示用モデル。
 * 保存データの形は変えず、既存の `QuickStandaloneSession` / `EpicSubItem` / Chia の API 応答から
 * `workEntityAdapters/` のアダプタで組み立てる。設計は `docs/CHIA_SESSION_UNIFIED_MODEL.md`。
 */
import type { ChiaActivityPhase, ChiaAppearanceConfig, ChiaApprovalItem, ChiaBotRole } from "./chia";
import type { SessionStopReason } from "./sessionStatus";
import type {
  AgentKind,
  EpicSubItem,
  PendingApprovalItem,
  QuickStandaloneSession,
  SessionIndicatorTone,
  SessionLogEntry,
} from "../types/kanban";

// ---------------------------------------------------------------------------
// 識別子と種別
// ---------------------------------------------------------------------------

/** 一覧・遷移・選択で使う参照。文字列 ID だけで種別を推測しない。 */
export type WorkEntityRef =
  | { kind: "chia_resident" }
  | {
      kind: "chia_bot_task";
      taskId: string;
      projectId: string;
      botId: string;
      /** 依頼元。実在しない `chia-chat-<projectId>` や `chia-<projectId>` のこともある。 */
      originSessionId: string;
      /** 実際に動いているセッション（`<originSessionId>--<taskId>`）。起動前は undefined。 */
      executionSessionId?: string | undefined;
      /** 実行中・承認待ちの試行。中断の要求に要る。 */
      attemptId?: string | undefined;
    }
  | { kind: "quick_session"; sessionId: string; projectId?: string | undefined }
  | { kind: "epic_sub_item"; sessionId: string; epicId: string; projectId?: string | undefined };

export type WorkEntityKind = WorkEntityRef["kind"];

/** React の key・Map のキー・選択状態の比較に使う一意の文字列。 */
export function workEntityKey(ref: WorkEntityRef): string {
  switch (ref.kind) {
    case "chia_resident":
      return "chia";
    case "chia_bot_task":
      return `chia_bot_task:${ref.projectId}:${ref.taskId}`;
    case "quick_session":
    case "epic_sub_item":
      return `${ref.kind}:${ref.projectId ?? ""}:${ref.sessionId}`;
  }
}

// ---------------------------------------------------------------------------
// 状態
// ---------------------------------------------------------------------------

/** 既存の SessionIndicatorTone に、Chia 由来の2値を足したもの。 */
export type WorkEntityTone = SessionIndicatorTone | "paused" | "offline";

export type WorkEntityStopReason =
  | SessionStopReason
  | "chia_approval_wait"
  | "chia_deploy_failed"
  | "chia_paused"
  | "chia_disabled";

export interface WorkEntityFailure {
  kindLabel: string;
  providerLabel: string;
  reason: string;
  recoveryAction: string;
  authRequired: boolean;
  retryable: boolean;
}

export interface WorkEntityStatus {
  tone: WorkEntityTone;
  /** 行末やピルに出す短い文言（既存の badgeText / ChiaActivityState.label をそのまま使う）。 */
  label: string;
  stopReason: WorkEntityStopReason;
  /** 要対応の件数。0 のときは「!」を出す。 */
  attentionCount?: number | undefined;
  /** 作業内容の1行要約（ChiaActivityState.workSummary / EpicSubItem.stateSummary）。 */
  detail?: string | undefined;
  /** LLM・プロバイダーの失敗。表示は共通の失敗バナーで行う。 */
  failure?: WorkEntityFailure | undefined;
  /** epoch 秒。 */
  updatedAtEpoch?: number | undefined;
}

// ---------------------------------------------------------------------------
// 履歴
// ---------------------------------------------------------------------------

/** 遅延読込と全件取得の違いを吸収する。 */
export type HistorySource<T> =
  | { state: "unsupported" }
  | { state: "not_loaded"; load: () => Promise<void> }
  | { state: "loading" }
  | { state: "ready"; items: readonly T[] }
  | { state: "error"; message: string };

/** 会話（人とエージェントのやり取り）。 */
export interface ConversationItem {
  id: string;
  role: "user" | "assistant" | "tool";
  content: string;
  /** epoch 秒。表示の書式は描画側で決める。 */
  timestampEpoch?: number | undefined;
  provider?: string | undefined;
  modelId?: string | undefined;
  failure?: WorkEntityFailure | undefined;
  /** Chia の会話で委任したタスクの要約。セッションでは空。 */
  delegatedTasks: readonly string[];
}

/** 活動（巡回・判断・操作の実行や却下）。会話とは別の一覧で出す。 */
export interface ActivityItem {
  id: string;
  timestampEpoch: number;
  /** 同じ内容が続いたときの最終時刻と回数（ChiaHistoryEntry の集約をそのまま使う）。 */
  lastTimestampEpoch?: number | undefined;
  count?: number | undefined;
  category: "patrol" | "decision" | "operation";
  /** 行の札に出す値。操作の記録は結果（outcome）、巡回・判断は種類（eventType）。既存の活動パネルと同じ。 */
  outcome: string;
  outcomeLabel: string;
  summary: string;
  reason?: string | undefined;
  target?: WorkEntityRef | undefined;
  projectName?: string | undefined;
}

/**
 * 会話の出どころ。セッションは `SessionLogEntry[]` をそのまま返し、`ChatTimeline` が読む
 * （ツール呼び出しやサブエージェントの情報を落とさないため、`ConversationItem` に変換しない）。
 */
export type ConversationSource =
  | { kind: "session_logs"; sessionId: string; source: HistorySource<SessionLogEntry> }
  | { kind: "items"; source: HistorySource<ConversationItem> };

export interface WorkEntityHistory {
  conversation: ConversationSource;
  activity: HistorySource<ActivityItem>;
}

// ---------------------------------------------------------------------------
// 操作
// ---------------------------------------------------------------------------

/** 中央画面で開く区画。Chia では ChiaWorkspaceTab に対応する。 */
export type WorkEntitySection =
  | "conversation"
  | "activity"
  | "proposals"
  | "approvals"
  | "permissions"
  | "karte";

/** 操作の要求。操作ごとに要る値を持たせ、ハンドラ側で推測しない。 */
export type WorkEntityActionRequest =
  | { id: "open"; target?: WorkEntityRef | undefined; section?: WorkEntitySection | undefined }
  | { id: "rename" }
  | { id: "pin" }
  | { id: "archive" }
  | { id: "stop_session" }
  | { id: "pause_resident" }
  | { id: "resume_resident" }
  | { id: "retry_evaluate" }
  | { id: "cancel_evaluate" }
  | { id: "open_settings" }
  | { id: "open_provider_login" }
  | { id: "pause_bot"; botId: string }
  | { id: "resume_bot"; botId: string }
  | { id: "interrupt_bot"; taskId: string; attemptId: string };

export interface WorkEntityAction {
  request: WorkEntityActionRequest;
  label: string;
  /** 読み上げ用の名前。対象の名前を含めたいときに使い、省略すると label を読む。 */
  ariaLabel?: string | undefined;
  /** 切り替え操作が今オンか（ピン留め済みなど）。 */
  active?: boolean | undefined;
  /**
   * 一時的に押せない場合の理由。undefined なら押せる。
   * その実体にそもそも無い操作（Chia の名前変更など）は一覧に入れず、ここは使わない。
   */
  disabledReason?: string | undefined;
  /** 影響が個別の行にとどまらない操作（Chia 全体の一時停止など）。確認を挟む。 */
  scope: "entity" | "global";
  tone?: "default" | "primary" | "danger" | undefined;
}

/** 承認は操作の一覧に入れず、承認待ちの項目ごとに扱う。Chia は複数件を同時に持てる。 */
export type WorkEntityApproval =
  | { kind: "session_tool"; sessionId: string; approval: PendingApprovalItem }
  | { kind: "chia_operation"; item: ChiaApprovalItem };

// ---------------------------------------------------------------------------
// 共通エンティティ本体
// ---------------------------------------------------------------------------

export type WorkEntityExtension =
  | {
      kind: "chia_resident";
      appearance: ChiaAppearanceConfig | undefined;
      activeBotCount: number;
      /** アバターの表情を決める。状態の tone より細かい（判断中と実行中で顔が違う）。 */
      phase: ChiaActivityPhase;
    }
  | { kind: "chia_bot_task"; role: ChiaBotRole; objective: string; taskStatus: string }
  | { kind: "quick_session"; session: QuickStandaloneSession; pinned: boolean }
  | { kind: "epic_sub_item"; item: EpicSubItem; epicName: string };

export interface WorkEntity {
  ref: WorkEntityRef;
  title: string;
  /** 一覧で親として表示する実体（Bot タスクの依頼元など）。 */
  parent?: WorkEntityRef | undefined;
  agent?: AgentKind | undefined;
  status: WorkEntityStatus;
  actions: readonly WorkEntityAction[];
  /** 承認待ちの項目。セッションは0〜1件、Chia 本体は複数件になりうる。 */
  approvals: readonly WorkEntityApproval[];
  /** 種別固有の表示を差し込む場所。共通部品はこの中身を解釈しない。 */
  extension: WorkEntityExtension;
}

// ---------------------------------------------------------------------------
// 取得と購読の共通インターフェース
// ---------------------------------------------------------------------------

export interface WorkEntitySnapshot {
  /** Chia 本体、派生 Bot タスク、単発セッション、Epic の子の順。 */
  entities: readonly WorkEntity[];
  byKey: ReadonlyMap<string, WorkEntity>;
}

/**
 * セッションと Chia を同じ口で取得・購読する。React の `useSyncExternalStore` にそのまま渡せるよう、
 * `getSnapshot` / `getHistory` は内容が変わらない限り同じ参照を返し、変化がなければ通知しない。
 */
export interface WorkEntitySource {
  getSnapshot: () => WorkEntitySnapshot;
  getEntity: (ref: WorkEntityRef) => WorkEntity | undefined;
  /** 一覧の描画では呼ばない。中央画面で開いたときだけ読む。 */
  getHistory: (ref: WorkEntityRef) => WorkEntityHistory;
  /** 履歴がまだ読まれていなければ読み込む。読み込み中や読込済みなら何もしない。 */
  loadHistory: (ref: WorkEntityRef) => Promise<void>;
  subscribe: (listener: () => void) => () => void;
}
