import type { AgentKind, SessionLogEntry } from "../types/kanban";
import type { SessionStopReason } from "./sessionStatus";
import { AUTH_REQUIRED_MANAGED_STATUS } from "./providerAuth";
import { MANAGED_ACTIVE_STATUSES } from "./workspaceSessionReconcile";

/** 「開始中…」を「開始が遅れています」に切り替える経過時間。 */
export const TURN_START_SLOW_MS = 20_000;
/** 待つ理由が見えないまま待ちが続いたとき「開始できていません」にする経過時間。 */
export const TURN_START_STALL_MS = 25_000;
/** 実行中に「N秒間更新なし」を出す無更新時間。 */
export const RUN_QUIET_NOTICE_MS = 30_000;

const MANAGED_WAITING_STATUSES: readonly string[] = [
  "needs_input",
  "approval_wait",
  AUTH_REQUIRED_MANAGED_STATUS,
  "failed",
  "queued",
];

export type QueuedTurnBlocker =
  | "running"
  | "managed_run"
  | "managed_waiting"
  | "pending_approval"
  | "stream_attached"
  | "turn_in_flight"
  | "stopping";

export interface QueuedTurnBlockerInput {
  /** quick は `status === running`、epic は `health === running_in_worktree`。 */
  isSessionRunning: boolean;
  orchestratorStatus?: string | undefined;
  goalStatus?: string | undefined;
  hasDirectTurnInFlight: boolean;
  hasActivePoller: boolean;
  stopRequested: boolean;
  hasUnresolvedApproval: boolean;
}

/**
 * `drainQueuedTurns` が送信を見送る理由を返す。送ってよいときは null。
 * 判定の優先順位は表示用であり、見送るか否か（null か否か）は従来の条件と一致する。
 */
export function resolveQueuedTurnBlocker(input: QueuedTurnBlockerInput): QueuedTurnBlocker | null {
  if (input.isSessionRunning) return "running";
  const managed = [input.orchestratorStatus, input.goalStatus].filter(
    (status): status is string => !!status && MANAGED_ACTIVE_STATUSES.includes(status)
  );
  if (managed.length > 0) {
    return managed.some((status) => !MANAGED_WAITING_STATUSES.includes(status))
      ? "managed_run"
      : "managed_waiting";
  }
  if (input.stopRequested) return "stopping";
  if (input.hasDirectTurnInFlight) return "turn_in_flight";
  if (input.hasActivePoller) return "stream_attached";
  if (input.hasUnresolvedApproval) return "pending_approval";
  return null;
}

export type TurnDispatchState = "starting" | "busy" | "running";
export type TurnBusyReason = "starting" | "process" | "orchestrator" | "goal";

export interface TurnDispatch {
  turnId: string;
  state: TurnDispatchState;
  since: number;
  reason?: TurnBusyReason | undefined;
  message?: string | undefined;
}

export type TurnDispatchMap = Readonly<Record<string, TurnDispatch>>;

export type TurnDispatchEvent =
  | { type: "start"; turnId: string; now: number }
  | { type: "busy"; turnId: string; now: number; reason?: TurnBusyReason | undefined; message?: string | undefined }
  | { type: "running"; turnId: string; now: number }
  | { type: "clear" };

export function parseBusyReason(value: unknown): TurnBusyReason | undefined {
  return value === "starting" || value === "process" || value === "orchestrator" || value === "goal" ? value : undefined;
}

function reduceBusy(
  current: TurnDispatch | undefined,
  event: Extract<TurnDispatchEvent, { type: "busy" }>
): TurnDispatch | undefined {
  const heldBusy = current?.turnId === event.turnId && current.state === "busy" ? current : undefined;
  if (heldBusy && heldBusy.reason === event.reason && heldBusy.message === event.message) return undefined;
  return {
    turnId: event.turnId,
    state: "busy",
    since: heldBusy?.since ?? event.now,
    reason: event.reason,
    message: event.message,
  };
}

/** 変化がなければ undefined。 */
function nextTurnDispatch(current: TurnDispatch | undefined, event: Exclude<TurnDispatchEvent, { type: "clear" }>): TurnDispatch | undefined {
  const sameTurn = current?.turnId === event.turnId;
  if (event.type === "busy") return reduceBusy(current, event);
  if (event.type === "start") {
    if (sameTurn && (current.state === "busy" || current.state === "starting")) return undefined;
    return { turnId: event.turnId, state: "starting", since: event.now };
  }
  if (sameTurn && current.state === "running") return undefined;
  return { turnId: event.turnId, state: "running", since: event.now };
}

/** 指定ターンの dispatch を返す。別ターンの状態は無視する。 */
export function findTurnDispatch(map: TurnDispatchMap, sessionId: string, turnId: string): TurnDispatch | undefined {
  const dispatch = map[sessionId];
  return dispatch?.turnId === turnId ? dispatch : undefined;
}

/**
 * セッションごとの dispatch 状態を進める。値が変わらないときは同じ参照を返し、不要な再描画を避ける。
 * 同じ turnId の busy は、drain の再送で starting に戻さず `since` も保つ。
 */
export function reduceTurnDispatch(
  map: TurnDispatchMap,
  sessionId: string,
  event: TurnDispatchEvent
): TurnDispatchMap {
  if (event.type === "clear") {
    if (!map[sessionId]) return map;
    return Object.fromEntries(Object.entries(map).filter(([id]) => id !== sessionId));
  }
  const next = nextTurnDispatch(map[sessionId], event);
  return next ? { ...map, [sessionId]: next } : map;
}

export type TurnDeliveryPhaseKind = "none" | "queued" | "starting" | "blocked" | "stalled";

export interface TurnDeliveryPhase {
  phase: TurnDeliveryPhaseKind;
  turnId?: string | undefined;
  label: string;
  detail?: string | undefined;
  since?: number | undefined;
  canSendNow: boolean;
}

export interface TurnDeliveryPhaseInput {
  queuedTurnId?: string | undefined;
  dispatch?: TurnDispatch | undefined;
  blocker: QueuedTurnBlocker | null;
  isSessionRunning: boolean;
  now: number;
  /** dispatch が無いまま ref だけが残っている場合の待ち開始時刻。 */
  waitingSince?: number | undefined;
}

/** 時刻を除いた表示入力。時刻は表示側の小さなコンポーネントが毎秒与える。 */
export type TurnDeliveryView = Omit<TurnDeliveryPhaseInput, "now">;

export interface RunClock {
  runStartedAt?: number | undefined;
  lastAgentEventAt?: number | undefined;
}

const BLOCKER_LABELS: Record<QueuedTurnBlocker, string> = {
  running: "前の実行の完了待ち",
  managed_run: "自動実行の完了待ち",
  managed_waiting: "自動実行の確認待ち",
  pending_approval: "承認待ち",
  stream_attached: "前の実行の終了待ち",
  turn_in_flight: "開始処理中",
  stopping: "停止処理中",
};

const BUSY_REASON_LABELS: Record<TurnBusyReason, string> = {
  starting: "別のターンを開始中",
  process: "前の実行の完了待ち",
  orchestrator: "自動実行の完了待ち",
  goal: "自動実行の完了待ち",
};

const REF_ONLY_BLOCKERS: readonly QueuedTurnBlocker[] = ["stream_attached", "turn_in_flight"];

function elapsedSince(since: number | undefined, now: number): number {
  return since === undefined ? 0 : Math.max(0, now - since);
}

function stalledPhase(turnId: string, since: number | undefined, detail: string): TurnDeliveryPhase {
  return { phase: "stalled", turnId, label: "開始できていません", detail, since, canSendNow: true };
}

function resolveBusyPhase(
  turnId: string,
  dispatch: TurnDispatch,
  input: TurnDeliveryPhaseInput
): TurnDeliveryPhase {
  const { reason } = dispatch;
  const clientVisibleWait = input.isSessionRunning || (input.blocker !== null && !REF_ONLY_BLOCKERS.includes(input.blocker));
  const detail = dispatch.message ?? (reason ? BUSY_REASON_LABELS[reason] : "応答が busy のまま");
  if (reason === "process" && !input.isSessionRunning) {
    if (elapsedSince(dispatch.since, input.now) > TURN_START_STALL_MS) {
      return stalledPhase(turnId, dispatch.since, detail);
    }
    return { phase: "blocked", turnId, label: "前の実行がまだ動いています", detail: dispatch.message, since: dispatch.since, canSendNow: true };
  }
  if (!clientVisibleWait && elapsedSince(dispatch.since, input.now) > TURN_START_STALL_MS) {
    return stalledPhase(turnId, dispatch.since, detail);
  }
  const label = reason ? BUSY_REASON_LABELS[reason] : "実行の完了待ち";
  return { phase: "blocked", turnId, label, detail: dispatch.message, since: dispatch.since, canSendNow: reason !== "starting" };
}

function resolveBlockerPhase(turnId: string, input: TurnDeliveryPhaseInput, blocker: QueuedTurnBlocker): TurnDeliveryPhase {
  const refOnly = REF_ONLY_BLOCKERS.includes(blocker) && !input.isSessionRunning;
  if (refOnly && elapsedSince(input.waitingSince, input.now) > TURN_START_STALL_MS) {
    return stalledPhase(turnId, input.waitingSince, BLOCKER_LABELS[blocker]);
  }
  return {
    phase: "blocked",
    turnId,
    label: BLOCKER_LABELS[blocker],
    since: input.waitingSince,
    canSendNow: blocker !== "stopping" && blocker !== "turn_in_flight",
  };
}

function resolveStartingPhase(turnId: string, dispatch: TurnDispatch, now: number): TurnDeliveryPhase {
  const slow = elapsedSince(dispatch.since, now) > TURN_START_SLOW_MS;
  return {
    phase: "starting",
    turnId,
    label: slow ? "開始が遅れています" : "開始中…",
    since: dispatch.since,
    canSendNow: false,
  };
}

/**
 * 先頭の送信待ちターンを画面でどう見せるかを決める。
 * 起動中（`/api/session/run` の応答待ち）は canSendNow=false。押すと自分のターンを止めてしまうため。
 */
export function resolveTurnDeliveryPhase(input: TurnDeliveryPhaseInput): TurnDeliveryPhase {
  const turnId = input.queuedTurnId;
  if (!turnId) return { phase: "none", label: "", canSendNow: false };
  const dispatch = input.dispatch?.turnId === turnId ? input.dispatch : undefined;
  if (dispatch?.state === "busy") return resolveBusyPhase(turnId, dispatch, input);
  if (dispatch) return resolveStartingPhase(turnId, dispatch, input.now);
  if (input.blocker) return resolveBlockerPhase(turnId, input, input.blocker);
  return { phase: "queued", turnId, label: "送信待ち", canSendNow: true };
}

/** 送信待ちバブルの表示内容。配送状態が無い、または queued のときは通常の「送信待ち」。 */
export function describeQueuedBubble(
  delivery: TurnDeliveryView | undefined,
  now: number
): { kind: Exclude<TurnDeliveryPhaseKind, "none">; label: string; detail?: string | undefined; canSendNow: boolean } {
  const phase = delivery ? resolveTurnDeliveryPhase({ ...delivery, now }) : undefined;
  if (!phase || phase.phase === "none" || phase.phase === "queued") {
    return { kind: "queued", label: "送信待ち", canSendNow: true };
  }
  return { kind: phase.phase, label: phase.label, detail: phase.detail, canSendNow: phase.canSendNow };
}

export interface ComposerActivityInput {
  stopping: boolean;
  running: boolean;
  summary?: string | undefined;
  phase: TurnDeliveryPhase;
  needsDecision: boolean;
  /** 認証切れで止まっている。人間の判断待ち（確認待ち）と区別して表示する。 */
  authRequired?: boolean | undefined;
  /** 共通判定 (`resolveSessionStopReasonFor`) による停止理由。 */
  stopReason?: SessionStopReason | undefined;
  /** 直近のユーザー入力以降に未解消の失敗ログがあるか。 */
  hasLatestFailure?: boolean | undefined;
  /** アシスタントの正常な応答が存在するか（ユーザー入力のみのセッションを「完了」扱いしない）。 */
  hasAssistantReply?: boolean | undefined;
  /** ボード・リンク作業ベースで完了済みか。 */
  isCompleted?: boolean | undefined;
  managedPlanQueued: boolean;
  pendingTurnCount: number;
  hasLogs: boolean;
}

const STOP_REASON_COMPOSER_LABELS: Partial<Record<SessionStopReason, string>> = {
  auth_required: "認証待ち",
  approval_wait: "承認待ち",
  needs_input: "返答待ち",
  error: "エラー停止",
  disconnected: "接続確認中",
  conflict: "コンフリクト",
  ci_failed: "CI失敗",
  rate_limit: "制限待ち",
  quota: "制限待ち",
  overloaded: "制限待ち",
  no_diff: "確認待ち",
};

/** 入力欄の状態表示の優先順位。末尾の「送信待ち N件」は含まない。 */
export function resolveComposerActivityLabel(input: ComposerActivityInput): string {
  if (input.stopping) return "停止中…";
  if (input.running) return "実行中";
  if (input.summary?.startsWith("実行状態を確認できません")) return "接続確認中";
  if (input.phase.phase === "queued") return "";
  if (input.phase.phase !== "none") return input.phase.label;
  return resolveIdleActivityLabel(input);
}

function resolveIdleBlockerLabel(input: ComposerActivityInput): string | undefined {
  if (input.authRequired) return "認証待ち";
  const stopLabel = input.stopReason ? STOP_REASON_COMPOSER_LABELS[input.stopReason] : undefined;
  if (stopLabel) return stopLabel;
  if (input.hasLatestFailure) return "エラー停止";
  if (input.needsDecision) return "確認待ち";
  if (input.managedPlanQueued) return "計画の順番待ち";
  return undefined;
}

function resolveIdleActivityLabel(input: ComposerActivityInput): string {
  const blocker = resolveIdleBlockerLabel(input);
  if (blocker) return blocker;
  if (input.summary?.startsWith("実行停止")) return "停止済み";
  if (input.pendingTurnCount > 0) return "";
  if (input.isCompleted || (input.hasAssistantReply !== false && input.hasLogs)) {
    return "完了";
  }
  return "待機中";
}

/** 活動ラベルと「送信待ち N件」を連結した入力欄の状態表示。 */
export function resolveComposerStatusLabel(input: ComposerActivityInput): string {
  return [
    resolveComposerActivityLabel(input),
    input.pendingTurnCount > 0 && `送信待ち ${input.pendingTurnCount}件`,
  ]
    .filter(Boolean)
    .join(" · ");
}

export interface RunActivity {
  elapsedMs?: number | undefined;
  quietMs?: number | undefined;
  quietNotice?: string | undefined;
}

/** 実行中の補足表示用。経過時間と、更新が止まっている時間を返す。 */
export function resolveRunActivity(input: {
  runStartedAt?: number | undefined;
  lastAgentEventAt?: number | undefined;
  now: number;
}): RunActivity {
  const elapsedMs = input.runStartedAt === undefined ? undefined : elapsedSince(input.runStartedAt, input.now);
  const reference = input.lastAgentEventAt ?? input.runStartedAt;
  const quietMs = reference === undefined ? undefined : elapsedSince(reference, input.now);
  const quietNotice =
    quietMs !== undefined && quietMs >= RUN_QUIET_NOTICE_MS
      ? `${Math.floor(quietMs / 1000)}秒間更新なし`
      : undefined;
  return { elapsedMs, quietMs, quietNotice };
}

/** 実行経過の表示用。60秒未満は「N秒」、以上は「N分M秒」。 */
export function formatRunElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  if (total < 60) return `${total}秒`;
  return `${Math.floor(total / 60)}分${total % 60}秒`;
}

export interface QueuedTurnDispatchPlan {
  mode: "steer_live" | "interrupt_and_run" | "run_immediately";
  interruptRunningTurn: boolean;
}

/**
 * 指定プロバイダが実行中プロセスへのライブ stdin 割り込み送信（steer）に対応しているかを返す。
 * 現行の Chiasma では claude_code / codex / antigravity ともワンショット起動
 * （keep_stdin_open = false）のため false を返し、全プロバイダで中断→即時開始に統一する。
 */
export function supportsLiveSteer(_agent: AgentKind): boolean {
  return false;
}

/**
 * 「すぐに送信」押下時に、実行中ターンの中断が必要か即時送信できるかを判定する。
 */
export function planImmediateQueuedTurnSend(params: {
  agent: AgentKind;
  isRunning: boolean;
  hasActiveManagedRun: boolean;
  hasDirectTurnInFlight: boolean;
  hasActivePoller: boolean;
  /** バックエンドが直近の送信に busy を返している。画面上は止まって見えても先行処理が生きている。 */
  backendBusy?: boolean | undefined;
}): QueuedTurnDispatchPlan {
  const active =
    params.backendBusy === true ||
    params.isRunning ||
    params.hasActiveManagedRun ||
    params.hasDirectTurnInFlight ||
    params.hasActivePoller;
  if (!active) {
    return { mode: "run_immediately", interruptRunningTurn: false };
  }
  if (supportsLiveSteer(params.agent)) {
    return { mode: "steer_live", interruptRunningTurn: false };
  }
  return { mode: "interrupt_and_run", interruptRunningTurn: true };
}

/**
 * セッションログから次に自動排出すべき先頭の送信待ちエントリを取得する。
 */
export function findNextQueuedTurnEntry(
  logs: SessionLogEntry[] | undefined
): SessionLogEntry | undefined {
  return logs?.find((entry) => Boolean(entry.queuedTurn));
}

/**
 * 即時送信対象（targetTurnId）の `queuedTurn` を解除し、残りの送信待ちメッセージの順序を保持する。
 * `interruptedRunningTurn` が true の場合、後続キューが停止済みオーケストレータを待たないよう
 * `afterOrchestrator` をクリアし、停止直前に開始済みだった `lastStartedRequest` も解除する。
 */
export function dequeueTargetTurnForImmediateSend(
  logs: SessionLogEntry[] | undefined,
  targetTurnId: string,
  options?: {
    interruptedRunningTurn?: boolean | undefined;
    lastStartedRequest?: string | undefined;
  }
): SessionLogEntry[] {
  const interrupted = options?.interruptedRunningTurn === true;
  const lastStarted = options?.lastStartedRequest;
  return (logs ?? []).map((entry) => {
    if (!entry.queuedTurn) return entry;
    if (entry.id === targetTurnId) {
      return { ...entry, queuedTurn: undefined };
    }
    if (
      lastStarted &&
      (lastStarted === entry.id || lastStarted === `${entry.id}-fresh`)
    ) {
      return { ...entry, queuedTurn: undefined };
    }
    if (interrupted && entry.queuedTurn.afterOrchestrator) {
      return {
        ...entry,
        queuedTurn: { ...entry.queuedTurn, afterOrchestrator: undefined },
      };
    }
    return entry;
  });
}

/**
 * 即時送信が busy で終わったとき、解除済みの `queuedTurn` を戻して送信待ちに復帰させる。
 */
export function restoreQueuedTurnEntry(
  logs: SessionLogEntry[] | undefined,
  turnId: string,
  queuedTurn: NonNullable<SessionLogEntry["queuedTurn"]>
): SessionLogEntry[] {
  return (logs ?? []).map((entry) =>
    entry.id === turnId && !entry.queuedTurn ? { ...entry, queuedTurn } : entry
  );
}
