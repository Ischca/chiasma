/**
 * PR 自動対応の監視フック（`usePrAutopilot`）から切り出した純関数。
 * 対象の選別・間隔の計算・ブリッジ応答の検証・保存データの正規化・通知の重複判定を持つ。
 */
import type {
  EpicGroup,
  EpicSubItem,
  PrAutopilotConfig,
  PrAutopilotEscalation,
  PrAutopilotLastAction,
  PrAutopilotMode,
  PrAutopilotState,
  PrAutopilotTrigger,
  PrWatchMergeMethod,
  PrWatchSnapshot,
  QuickStandaloneSession,
} from "../types/kanban";
import { createInitialPrAutopilotState, type PrAutopilotBusy } from "./prAutopilot";
import {
  getPrAutopilotMode,
  getWatchedOpenPrNumber,
  resolvePrAutopilotEffectiveMode,
} from "./prAutopilotGuards";
import { findNextQueuedTurnEntry } from "./queuedTurns";

export const PR_WATCH_BASE_INTERVAL_MS = 90_000;
export const PR_WATCH_MAX_INTERVAL_MS = 15 * 60_000;

type Session = EpicSubItem | QuickStandaloneSession;

export interface PrWatchTarget {
  sessionId: string;
  epicId?: string | undefined;
  repoPath: string;
  worktreePath: string | undefined;
  prNumber: number;
}

/** off 以外で、OPEN の PR が紐付き、repoPath を決められるセッションだけを監視する。 */
export function selectPrWatchTargets(params: {
  quickSessions: readonly QuickStandaloneSession[];
  epics: readonly EpicGroup[];
  fallbackRepoPath: string;
}): PrWatchTarget[] {
  const targets: PrWatchTarget[] = [];
  const seen = new Set<string>();
  const add = (session: Session, epic?: EpicGroup) => {
    if (seen.has(session.id) || getPrAutopilotMode(session) === "off") return;
    const prNumber = getWatchedOpenPrNumber(session);
    if (prNumber === undefined) return;
    const repoPath = session.repoPath || epic?.repoPath || params.fallbackRepoPath;
    if (!repoPath) return;
    seen.add(session.id);
    targets.push({
      sessionId: session.id,
      epicId: epic?.id,
      repoPath,
      worktreePath: session.worktreePath,
      prNumber,
    });
  };
  for (const epic of params.epics) for (const item of epic.items) add(item, epic);
  for (const qs of params.quickSessions) add(qs, undefined);
  return targets;
}

/** 失敗が続くほど間隔を倍々に延ばす（gh のエラー・レート制限向け）。 */
export function nextPrWatchDelayMs(consecutiveFailures: number): number {
  if (consecutiveFailures <= 0) return PR_WATCH_BASE_INTERVAL_MS;
  const exp = Math.min(consecutiveFailures, 10);
  return Math.min(PR_WATCH_BASE_INTERVAL_MS * 2 ** exp, PR_WATCH_MAX_INTERVAL_MS);
}

/** 自動対応が新しい修正ターンを積んでよい状態か判定するための材料。 */
export function buildPrAutopilotBusy(params: {
  session: Session;
  managedRunStates: Record<string, string>;
  hasDirectTurnInFlight: boolean;
  hasActivePoller: boolean;
  stopRequested: boolean;
  isRunning: boolean;
}): PrAutopilotBusy {
  const { session, managedRunStates } = params;
  const managed = (key: string) => {
    const status = managedRunStates[`${key}:${session.id}`];
    return Boolean(status) && !MANAGED_INACTIVE.has(status ?? "");
  };
  return {
    running: params.isRunning || params.hasDirectTurnInFlight || params.hasActivePoller || params.stopRequested,
    hasQueuedTurn: findNextQueuedTurnEntry(session.sessionLogs) !== undefined,
    hasPendingApproval: Boolean(session.pendingApproval && !session.pendingApproval.resolved),
    managedByOrchestratorOrGoal: managed("orchestrator") || managed("goal"),
  };
}

const MANAGED_INACTIVE: ReadonlySet<string> = new Set([
  "complete",
  "completed",
  "stopped",
  "cancelled",
  "needs_input",
  "failed",
  "error",
]);

export function isSessionRunningForAutopilot(session: Session): boolean {
  return "health" in session ? session.health === "running_in_worktree" : session.status === "running";
}

export { resolvePrAutopilotEffectiveMode };

// ---------------------------------------------------------------------------
// ブリッジ応答
// ---------------------------------------------------------------------------

export type SnapshotResponse =
  | { ok: true; pr: PrWatchSnapshot }
  | { ok: false; error: string; retryable: boolean };

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

const MERGE_METHODS: readonly PrWatchMergeMethod[] = ["squash", "merge", "rebase"];

/** ブリッジの JSON を検証し、型の保証された snapshot にする。想定外の形は失敗として扱う。 */
export function parseSnapshotResponse(data: unknown): SnapshotResponse {
  if (!isRecord(data)) return { ok: false, error: "snapshot の応答が不正です", retryable: true };
  if (data["status"] !== "ok") {
    return {
      ok: false,
      error: typeof data["error"] === "string" ? data["error"] : "snapshot の取得に失敗しました",
      retryable: data["retryable"] !== false,
    };
  }
  const pr = data["pr"];
  if (!isPrWatchSnapshot(pr)) return { ok: false, error: "snapshot の形が不正です", retryable: false };
  return { ok: true, pr };
}

function isChecksShape(checks: unknown): boolean {
  return isRecord(checks) && typeof checks["state"] === "string" && Array.isArray(checks["failing"]);
}

function isPrWatchSnapshot(v: unknown): v is PrWatchSnapshot {
  if (!isRecord(v)) return false;
  const strings = ["headRefOid", "headRefName", "baseRefName", "mergeStateStatus", "mergeable"];
  const arrays = ["reviewThreads", "changesRequestedReviews", "allowedMergeMethods"];
  return (
    typeof v["number"] === "number" &&
    strings.every((k) => typeof v[k] === "string") &&
    arrays.every((k) => Array.isArray(v[k])) &&
    (v["state"] === "OPEN" || v["state"] === "MERGED" || v["state"] === "CLOSED") &&
    isChecksShape(v["checks"]) &&
    isMergeMethodList(v["allowedMergeMethods"])
  );
}

function isMergeMethodList(v: unknown): boolean {
  return Array.isArray(v) && v.every((m) => MERGE_METHODS.some((x) => x === m));
}

// ---------------------------------------------------------------------------
// 保存データの正規化
// ---------------------------------------------------------------------------

const MODES: readonly PrAutopilotMode[] = ["off", "watch", "auto_fix", "auto_fix_merge"];
const TRIGGERS: readonly PrAutopilotTrigger[] = ["conflict", "ci_failure", "review", "behind", "merge"];
const ACTION_KINDS: readonly PrAutopilotLastAction["kind"][] = [
  "enqueue_fix",
  "push",
  "update_branch",
  "merge",
  "notify_ready",
  "escalate",
];

function parseTrigger(v: unknown): PrAutopilotTrigger | undefined {
  return TRIGGERS.find((t) => t === v);
}

function parseCounts(v: unknown): Partial<Record<PrAutopilotTrigger, number>> {
  const out: Partial<Record<PrAutopilotTrigger, number>> = {};
  if (!isRecord(v)) return out;
  for (const t of TRIGGERS) {
    const n = v[t];
    if (typeof n === "number" && Number.isFinite(n) && n >= 0) out[t] = Math.floor(n);
  }
  return out;
}

function parseAttempts(v: unknown): Record<string, number> {
  const out: Record<string, number> = {};
  if (!isRecord(v)) return out;
  for (const [k, n] of Object.entries(v)) {
    if (typeof n === "number" && Number.isFinite(n) && n >= 0) out[k] = Math.floor(n);
  }
  return out;
}

function parseOptionalNonEmptyString(v: unknown): string | undefined {
  return typeof v === "string" && v.trim().length > 0 ? v : undefined;
}

function parseOptionalSafeNonNegInt(v: unknown): number | undefined {
  return typeof v === "number" && Number.isSafeInteger(v) && v >= 0 ? v : undefined;
}

function parseLastAction(v: unknown): PrAutopilotLastAction | undefined {
  if (!isRecord(v)) return undefined;
  const kind = ACTION_KINDS.find((k) => k === v["kind"]);
  if (!kind || typeof v["headSha"] !== "string" || typeof v["at"] !== "number") return undefined;
  const localHeadSha = parseOptionalNonEmptyString(v["localHeadSha"]);
  const prNumber = parseOptionalSafeNonNegInt(v["prNumber"]);
  const repoPath = parseOptionalNonEmptyString(v["repoPath"]);
  const turnSeq = parseOptionalSafeNonNegInt(v["turnSeq"]);
  return {
    kind,
    trigger: parseTrigger(v["trigger"]),
    headSha: v["headSha"],
    at: v["at"],
    ...(localHeadSha !== undefined ? { localHeadSha } : {}),
    ...(prNumber !== undefined ? { prNumber } : {}),
    ...(repoPath !== undefined ? { repoPath } : {}),
    ...(turnSeq !== undefined ? { turnSeq } : {}),
  };
}

function parseEscalation(v: unknown): PrAutopilotEscalation | undefined {
  if (!isRecord(v)) return undefined;
  const trigger = parseTrigger(v["trigger"]);
  if (!trigger || typeof v["reason"] !== "string" || typeof v["headSha"] !== "string") return undefined;
  return { trigger, reason: v["reason"], headSha: v["headSha"] };
}

function parseState(v: unknown): PrAutopilotState {
  const base = createInitialPrAutopilotState();
  if (!isRecord(v)) return base;
  return {
    ...(typeof v["lastHeadSha"] === "string" ? { lastHeadSha: v["lastHeadSha"] } : {}),
    handledCommentIds: Array.isArray(v["handledCommentIds"])
      ? v["handledCommentIds"].filter((id): id is string => typeof id === "string")
      : [],
    attemptsByKey: parseAttempts(v["attemptsByKey"]),
    streakByTrigger: parseCounts(v["streakByTrigger"]),
    dailyDateKey: typeof v["dailyDateKey"] === "string" ? v["dailyDateKey"] : base.dailyDateKey,
    dailyCountByTrigger: parseCounts(v["dailyCountByTrigger"]),
    ...(parseLastAction(v["lastAction"]) ? { lastAction: parseLastAction(v["lastAction"]) } : {}),
    ...(parseEscalation(v["escalation"]) ? { escalation: parseEscalation(v["escalation"]) } : {}),
    ...(typeof v["notifiedReadySha"] === "string" ? { notifiedReadySha: v["notifiedReadySha"] } : {}),
    status: typeof v["status"] === "string" ? v["status"] : "",
    ...(typeof v["checkedAt"] === "number" && Number.isFinite(v["checkedAt"]) ? { checkedAt: v["checkedAt"] } : {}),
  };
}

/** workspace-state.json から読んだ値を型の保証された設定にする。未設定・不正なら undefined（オフ扱い）。 */
export function parsePrAutopilotConfig(raw: unknown): PrAutopilotConfig | undefined {
  if (!isRecord(raw)) return undefined;
  const mode = MODES.find((m) => m === raw["mode"]);
  if (!mode) return undefined;
  return { mode, state: parseState(raw["state"]) };
}

// ---------------------------------------------------------------------------
// 状態の比較・通知
// ---------------------------------------------------------------------------

/** 同じ内容なら state を差し替えず、保存の書き込みを増やさない。 */
export function isSamePrAutopilotState(a: PrAutopilotState, b: PrAutopilotState): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** 同じ (trigger, headSha, 理由) のエスカレーションを繰り返し通知しないためのキー。 */
export function escalationNotifyKey(sessionId: string, esc: PrAutopilotEscalation | undefined): string | undefined {
  return esc ? `${sessionId}|escalate|${esc.trigger}|${esc.headSha}|${esc.reason}` : undefined;
}

export function readyNotifyKey(sessionId: string, headSha: string): string {
  return `${sessionId}|ready|${headSha}`;
}

export function buildEscalationNotification(title: string, esc: { reason: string }): { title: string; body: string } {
  return { title: `Chiasma: PR 自動対応が要対応 (${title})`, body: esc.reason };
}

export function buildReadyNotification(title: string, prNumber: number): { title: string; body: string } {
  return {
    title: `Chiasma: PR がマージ可能 (${title})`,
    body: `#${prNumber} はチェックが通り、マージできる状態です。`,
  };
}
