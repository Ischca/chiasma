/**
 * 紐付いた PR のマージと Issue のクローズを、画面を見ている間に拾う監視の純関数。
 * gh を呼ぶのは「開いた PR か Issue が紐付いた未完了のセッション」があるときだけにする。
 * PR 自動対応が OPEN の PR を監視しているセッションは usePrAutopilot に任せて除く。
 */
import type {
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  LinkedPrInfo,
  QuickStandaloneSession,
} from "../types/kanban";
import { buildQuickFinalStatus, buildSubItemFinalStatus } from "./archiveCapsuleStatus";
import { parsePrByBranchEntry, type SyncedPrByBranchEntry } from "./githubPullRequests";
import { getWatchedOpenPrNumber, isPrAutopilotEngaged } from "./prAutopilotGuards";
import {
  isPrStateClosed,
  isPrStateMerged,
  resolveLinkedIssues,
  resolveLinkedPrs,
  withRefreshedLinkedPr,
} from "./sessionLinks";
import {
  resolveQuickSessionStage,
  resolveSubItemStage,
  settleEpicItemOnLinkedWork,
  settleQuickOnLinkedWork,
} from "./sessionStatus";
import { isJsonRecord } from "./workspaceGuards";

/** ウィンドウに戻ったとき、前回の監視から空けておく時間。 */
export const LINKED_WORK_FOCUS_MIN_GAP_MS = 60_000;
/** 定期の判定を行う間隔。 */
export const LINKED_WORK_TICK_INTERVAL_MS = 60_000;
/** 定期の同期で、前回の監視から空けておく時間。 */
export const LINKED_WORK_TICK_MIN_GAP_MS = 5 * 60_000;

type WatchableSession = EpicSubItem | QuickStandaloneSession;

export interface LinkedWorkWatchTargets {
  prNumbers: number[];
  issueNumbers: number[];
}

/** `/api/github/sync` に送る、監視用に絞った本文。ブランチを送ると `gh pr view` が走るので空にする。 */
export interface LinkedWorkWatchRequest extends LinkedWorkWatchTargets {
  branches: string[];
  worktreePaths: string[];
}

function isOpenPr(pr: LinkedPrInfo): boolean {
  return !isPrStateMerged(pr.state) && !isPrStateClosed(pr.state);
}

function openPrNumbers(session: WatchableSession): number[] {
  return resolveLinkedPrs(session).filter(isOpenPr).map((p) => p.number);
}

function openIssueNumbers(session: WatchableSession): number[] {
  return resolveLinkedIssues(session)
    .filter((i) => i.state.toLowerCase() !== "closed")
    .map((i) => i.number);
}

/** 監視する対象を決める。開いた PR があればその番号、PR がなければ開いた Issue の番号を返す。 */
function pickSessionTargets(session: WatchableSession, done: boolean): LinkedWorkWatchTargets {
  const none = { prNumbers: [], issueNumbers: [] };
  if (done) return none;
  if (isPrAutopilotEngaged(session) && getWatchedOpenPrNumber(session) !== undefined) return none;
  const prNumbers = openPrNumbers(session);
  if (prNumbers.length > 0) return { prNumbers, issueNumbers: [] };
  if (resolveLinkedPrs(session).length > 0) return none;
  return { prNumbers: [], issueNumbers: openIssueNumbers(session) };
}

export function selectLinkedWorkWatchTargets(
  epics: readonly EpicGroup[],
  quickSessions: readonly QuickStandaloneSession[]
): LinkedWorkWatchTargets {
  const prs = new Set<number>();
  const issues = new Set<number>();
  const add = (t: LinkedWorkWatchTargets) => {
    for (const n of t.prNumbers) prs.add(n);
    for (const n of t.issueNumbers) issues.add(n);
  };
  for (const ep of epics) {
    for (const it of ep.items) add(pickSessionTargets(it, resolveSubItemStage(it) === "done"));
  }
  for (const qs of quickSessions) add(pickSessionTargets(qs, resolveQuickSessionStage(qs) === "done"));
  return { prNumbers: [...prs], issueNumbers: [...issues] };
}

function capsuleOpenPrNumbers(cap: CompressedSessionCapsuleItem): number[] {
  const original = cap.originalQuickSession ?? cap.originalSubItem;
  return original ? openPrNumbers(original) : [];
}

/** アーカイブ済みのカプセルのうち、元のセッションに開いた PR があるものの PR 番号。 */
export function collectCapsuleOpenPrNumbers(
  capsules: readonly CompressedSessionCapsuleItem[]
): number[] {
  return [...new Set(capsules.flatMap(capsuleOpenPrNumbers))];
}

/** 全体同期に載せる、開いた PR の番号。手動で紐付けた別ブランチの PR の状態を番号で引くため。 */
export function collectOpenLinkedPrNumbers(
  epics: readonly EpicGroup[],
  quickSessions: readonly QuickStandaloneSession[],
  capsules: readonly CompressedSessionCapsuleItem[]
): number[] {
  const numbers = new Set<number>(collectCapsuleOpenPrNumbers(capsules));
  for (const ep of epics) for (const it of ep.items) for (const n of openPrNumbers(it)) numbers.add(n);
  for (const qs of quickSessions) for (const n of openPrNumbers(qs)) numbers.add(n);
  return [...numbers];
}

/** 監視用の同期本文。対象がなければ null（gh を呼ばない）。カプセルだけを理由には同期しない。 */
export function buildLinkedWorkWatchRequest(
  epics: readonly EpicGroup[],
  quickSessions: readonly QuickStandaloneSession[],
  capsules: readonly CompressedSessionCapsuleItem[]
): LinkedWorkWatchRequest | null {
  const targets = selectLinkedWorkWatchTargets(epics, quickSessions);
  if (targets.prNumbers.length === 0 && targets.issueNumbers.length === 0) return null;
  const prNumbers = [...new Set([...targets.prNumbers, ...collectCapsuleOpenPrNumbers(capsules)])];
  return { prNumbers, issueNumbers: targets.issueNumbers, branches: [], worktreePaths: [] };
}

export interface LinkedWorkWatchTiming {
  trigger: "focus" | "tick";
  now: number;
  lastRunAt: number | null;
  visible: boolean;
  focused: boolean;
}

/**
 * 実行してよいか。ウィンドウに戻ったときは 60 秒、定期は 5 分空いていれば実行する。
 * Tauri の macOS では他のアプリの後ろにあるだけでは hidden にならないため、定期はフォーカスも条件にする。
 */
export function shouldRunLinkedWorkWatch(t: LinkedWorkWatchTiming): boolean {
  if (!t.visible) return false;
  const elapsed = t.lastRunAt === null ? Number.POSITIVE_INFINITY : t.now - t.lastRunAt;
  if (t.trigger === "focus") return elapsed >= LINKED_WORK_FOCUS_MIN_GAP_MS;
  return t.focused && elapsed >= LINKED_WORK_TICK_MIN_GAP_MS;
}

/** 応答の `prsByNumber`（番号をキーにした PR の状態）を読む。 */
export function parsePrsByNumberResponse(raw: unknown): Map<number, SyncedPrByBranchEntry> {
  const out = new Map<number, SyncedPrByBranchEntry>();
  if (!isJsonRecord(raw)) return out;
  for (const val of Object.values(raw)) {
    const entry = parsePrByBranchEntry(val);
    if (entry) out.set(entry.number, entry);
  }
  return out;
}

function isPrOutdated(pr: LinkedPrInfo, latest: SyncedPrByBranchEntry): boolean {
  return (
    pr.state.toUpperCase() !== latest.state.toUpperCase() ||
    (pr.isDraft ?? false) !== latest.isDraft ||
    (latest.reviewDecision !== "" && pr.reviewDecision !== latest.reviewDecision)
  );
}

/** 紐付け済みの PR だけを番号で更新する。新しい紐付けは足さない。更新がなければ同じ参照を返す。 */
function refreshLinkedPrs<T extends WatchableSession>(
  session: T,
  prsByNumber: ReadonlyMap<number, SyncedPrByBranchEntry>
): T {
  let next = session;
  for (const pr of resolveLinkedPrs(session)) {
    const latest = prsByNumber.get(pr.number);
    if (!latest || !isPrOutdated(pr, latest)) continue;
    next = withRefreshedLinkedPr(next, {
      number: pr.number,
      url: latest.url,
      state: latest.state,
      isDraft: latest.isDraft,
      ...(latest.reviewDecision ? { reviewDecision: latest.reviewDecision } : {}),
    });
  }
  return next;
}

export function applyPrsByNumberToQuickSession(
  qs: QuickStandaloneSession,
  prsByNumber: ReadonlyMap<number, SyncedPrByBranchEntry>
): QuickStandaloneSession {
  const refreshed = refreshLinkedPrs(qs, prsByNumber);
  return refreshed === qs ? qs : settleQuickOnLinkedWork(refreshed);
}

export function applyPrsByNumberToSubItem(
  item: EpicSubItem,
  prsByNumber: ReadonlyMap<number, SyncedPrByBranchEntry>
): EpicSubItem {
  const refreshed = refreshLinkedPrs(item, prsByNumber);
  return refreshed === item ? item : settleEpicItemOnLinkedWork(refreshed);
}

export function applyPrsByNumberToEpic(
  ep: EpicGroup,
  prsByNumber: ReadonlyMap<number, SyncedPrByBranchEntry>
): EpicGroup {
  const items = ep.items.map((it) => applyPrsByNumberToSubItem(it, prsByNumber));
  return items.every((it, i) => it === ep.items[i]) ? ep : { ...ep, items };
}

export function applyPrsByNumberToCapsule(
  cap: CompressedSessionCapsuleItem,
  prsByNumber: ReadonlyMap<number, SyncedPrByBranchEntry>
): CompressedSessionCapsuleItem {
  if (cap.originalQuickSession) {
    const updated = applyPrsByNumberToQuickSession(cap.originalQuickSession, prsByNumber);
    if (updated === cap.originalQuickSession) return cap;
    return { ...cap, originalQuickSession: updated, finalStatus: buildQuickFinalStatus(updated) };
  }
  if (cap.originalSubItem) {
    const updated = applyPrsByNumberToSubItem(cap.originalSubItem, prsByNumber);
    if (updated === cap.originalSubItem) return cap;
    return { ...cap, originalSubItem: updated, finalStatus: buildSubItemFinalStatus(updated) };
  }
  return cap;
}

/** 変わった要素がなければ元の配列を返す（state の更新で再描画を起こさないため）。 */
export function applyPrsByNumberToList<T>(
  list: T[],
  apply: (x: T) => T
): T[] {
  const next = list.map(apply);
  return next.every((x, i) => x === list[i]) ? list : next;
}
