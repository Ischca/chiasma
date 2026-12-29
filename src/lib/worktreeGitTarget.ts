import type {
  ChangePrItem,
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
  WorkspaceInfo,
} from "../types/kanban";
import { resolveLinkedPrs, withRefreshedLinkedPr, type SessionLinkFields } from "./sessionLinks";

export interface ResolvedGitActionTarget {
  sessionId: string | undefined;
  epicId: string | undefined;
  title: string;
  branch: string;
  worktreePath: string;
  baseBranch: string;
}

export interface MergeCheckParseResult {
  conflicts: string[];
  hasConflicts: boolean;
  errorMessage: string | null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function resolveWorktreeBaseBranch(params: {
  epics: readonly EpicGroup[];
  workspaceInfo: Pick<WorkspaceInfo, "baseBranch" | "currentBranch">;
  epicId?: string | undefined;
  activeEpic?: EpicGroup | null | undefined;
}): string {
  const targetEpic =
    params.activeEpic ??
    (params.epicId ? params.epics.find((ep) => ep.id === params.epicId) : undefined);
  return (
    targetEpic?.epicBranch ||
    params.workspaceInfo.baseBranch ||
    params.workspaceInfo.currentBranch ||
    "main"
  );
}

export function resolveGitActionTarget(params: {
  activeQuickSession: QuickStandaloneSession | null | undefined;
  focusedSubItem: EpicSubItem | null | undefined;
  activeEpic: EpicGroup | null | undefined;
  epics: readonly EpicGroup[];
  workspaceInfo: Pick<WorkspaceInfo, "repoName" | "baseBranch" | "currentBranch">;
  currentWorktreeBranch: string;
  currentWorktreePath: string;
}): ResolvedGitActionTarget {
  const isQuick = Boolean(params.activeQuickSession);
  const effectiveEpic = isQuick ? undefined : (params.activeEpic ?? undefined);
  const sessionId = params.activeQuickSession?.id || params.focusedSubItem?.id;
  const epicId = effectiveEpic?.id;
  const title =
    params.activeQuickSession?.title ||
    params.focusedSubItem?.title ||
    params.workspaceInfo.repoName;
  const baseBranch = resolveWorktreeBaseBranch({
    epics: params.epics,
    workspaceInfo: params.workspaceInfo,
    epicId,
    activeEpic: effectiveEpic,
  });
  return {
    sessionId,
    epicId,
    title,
    branch: params.currentWorktreeBranch,
    worktreePath: params.currentWorktreePath,
    baseBranch,
  };
}

function matchesDraftPrEntry(
  c: ChangePrItem,
  subId: string | undefined,
  linkedPrNumber: number | undefined,
  branch: string
): boolean {
  if (c.readyMarked) return false;
  if (subId && c.sessionId && c.sessionId !== subId) return false;
  const bySession = Boolean(subId && (c.sessionId === subId || c.id === `chg-${subId}`));
  const byPrNumber = Boolean(linkedPrNumber && c.prNumber === linkedPrNumber);
  const byBranch = Boolean(branch && (c.repoAndPr === branch || c.repoAndPr.endsWith(` (${branch})`)));
  return bySession || byPrNumber || byBranch;
}

export function findMatchingDraftPr(params: {
  activeEpic: EpicGroup | null | undefined;
  activeQuickSession: QuickStandaloneSession | null | undefined;
  focusedSubItem: EpicSubItem | null | undefined;
  branch: string;
}): ChangePrItem | undefined {
  if (params.activeQuickSession || !params.activeEpic) return undefined;
  const subId = params.focusedSubItem?.id;
  const linkedPrNumber = params.focusedSubItem?.linkedPr?.number;
  const branch = params.branch.trim();
  return params.activeEpic.changes.find((c) => matchesDraftPrEntry(c, subId, linkedPrNumber, branch));
}

export interface MarkPrReadyTarget {
  changeId: string;
  epicId?: string | undefined;
  sessionId?: string | undefined;
  branch?: string | undefined;
  prNumber?: number | undefined;
  prHeadBranches?: Record<number, string> | undefined;
  latestBranchPrNumber?: number | undefined;
  prFetchError?: string | undefined;
}

export type ReadyTargetResolution =
  | {
      ok: true;
      epicId: string;
      changeId: string;
      sessionId?: string | undefined;
      prNumber: number;
      branch: string;
      title: string;
    }
  | {
      ok: false;
      title: string;
      reason: string;
    };

function findChangeEntryForReady(
  epics: readonly EpicGroup[],
  target: MarkPrReadyTarget
): { epic: EpicGroup; chg: ChangePrItem } | { error: string } {
  const scope = target.epicId ? epics.filter((ep) => ep.id === target.epicId) : epics;
  const matches: Array<{ epic: EpicGroup; chg: ChangePrItem }> = [];
  for (const epic of scope) {
    const chg = epic.changes.find((c) => c.id === target.changeId);
    if (chg) matches.push({ epic, chg });
  }
  const first = matches[0];
  if (!first) {
    return { error: "対象の PR が見つからないため中止しました" };
  }
  if (matches.length > 1) {
    return { error: "対象の PR を一意に特定できないため中止しました" };
  }
  return first;
}

function findMatchedItemForReady(
  epic: EpicGroup,
  chg: ChangePrItem,
  target: MarkPrReadyTarget
): { item?: EpicSubItem | undefined } | { error: string } {
  const expectedSid = target.sessionId ?? chg.sessionId;
  if (target.sessionId && chg.sessionId && target.sessionId !== chg.sessionId) {
    return { error: "対象セッションが一致しないため中止しました" };
  }
  const byId = expectedSid ? epic.items.filter((it) => it.id === expectedSid) : [];
  const byChgId = epic.items.filter((it) => `chg-${it.id}` === chg.id);
  const byPr =
    chg.prNumber !== undefined
      ? epic.items.filter((it) => resolveLinkedPrs(it).some((p) => p.number === chg.prNumber))
      : [];
  const candidates = new Map<string, EpicSubItem>();
  for (const it of [...byId, ...byChgId, ...byPr]) {
    candidates.set(it.id, it);
  }
  if (candidates.size > 1) {
    return { error: "対象セッションを一意に特定できないため中止しました" };
  }
  return { item: candidates.values().next().value };
}

function resolveReadyBranchForTarget(
  chg: ChangePrItem,
  item: EpicSubItem | undefined,
  expectedBranchRaw: string | undefined,
  title: string
): { branch: string } | { reason: string } {
  const branchFromLabel = /\(([^)]+)\)$/.exec(chg.repoAndPr)?.[1]?.trim() ?? "";
  const itemBranch = item ? item.worktreeBranch.trim() : "";
  const expectedBranch = expectedBranchRaw?.trim() ?? "";
  const candidates = [itemBranch, branchFromLabel].filter(Boolean);
  if (expectedBranch && candidates.some((b) => b !== expectedBranch)) {
    return { reason: "確認時と実行時のブランチが一致しないため中止しました" };
  }
  const resolvedBranch = candidates[0] ?? expectedBranch;
  if (!resolvedBranch) {
    return { reason: `Ready にする対象ブランチを特定できませんでした (${title})` };
  }
  return { branch: resolvedBranch };
}

function matchesPrBranch(
  prNumber: number,
  branch: string | undefined,
  prHeadBranches: Record<number, string> | undefined
): boolean {
  const expectedBranch = branch?.trim();
  if (!expectedBranch || !prHeadBranches) return true;
  const headBranch = prHeadBranches[prNumber]?.trim();
  return !headBranch || headBranch === expectedBranch;
}

function pickUniquePrIfBranchMatches(
  prNumber: number | undefined,
  branch: string | undefined,
  prHeadBranches: Record<number, string> | undefined,
  latestBranchPrNumber?: number
): number | undefined {
  if (prNumber === undefined) return undefined;
  if (latestBranchPrNumber !== undefined && prNumber !== latestBranchPrNumber) return undefined;
  return matchesPrBranch(prNumber, branch, prHeadBranches) ? prNumber : undefined;
}

function isBranchConfirmedForPr(
  prNumber: number,
  branch: string | undefined,
  prHeadBranches: Record<number, string> | undefined,
  latestBranchPrNumber?: number
): boolean {
  if (!branch) return false;
  if (latestBranchPrNumber !== undefined && prNumber === latestBranchPrNumber) {
    return !prHeadBranches?.[prNumber] || prHeadBranches[prNumber].trim() === branch;
  }
  return Boolean(prHeadBranches && prHeadBranches[prNumber]?.trim() === branch);
}

function resolveSessionDraftPrFromLinks(
  session: SessionLinkFields,
  branch: string | undefined,
  prHeadBranches: Record<number, string> | undefined,
  latestBranchPrNumber?: number
): number | undefined {
  const drafts = resolveLinkedPrs(session).filter((p) => p.isDraft);
  if (drafts.length === 1) {
    const num = drafts[0]?.number;
    return num !== undefined && isBranchConfirmedForPr(num, branch, prHeadBranches, latestBranchPrNumber)
      ? num
      : undefined;
  }
  if (drafts.length > 1 && branch && prHeadBranches) {
    const branchMatched = drafts.filter((p) =>
      isBranchConfirmedForPr(p.number, branch, prHeadBranches, latestBranchPrNumber)
    );
    return branchMatched.length === 1 ? branchMatched[0]?.number : undefined;
  }
  return undefined;
}

export function resolveSessionDraftPrNumber(
  chg: Pick<ChangePrItem, "prNumber"> | null | undefined,
  session: SessionLinkFields | null | undefined,
  options?: {
    branch?: string | undefined;
    prHeadBranches?: Record<number, string> | undefined;
    latestBranchPrNumber?: number | undefined;
    prFetchError?: string | undefined;
  }
): number | undefined {
  if (options?.prFetchError) return undefined;
  const branch = options?.branch?.trim();
  const prHeadBranches = options?.prHeadBranches;
  const latestBranchPrNumber = options?.latestBranchPrNumber;
  if (chg?.prNumber !== undefined) {
    return pickUniquePrIfBranchMatches(chg.prNumber, branch, prHeadBranches, latestBranchPrNumber);
  }
  return session
    ? resolveSessionDraftPrFromLinks(session, branch, prHeadBranches, latestBranchPrNumber)
    : undefined;
}

function validateExpectedPrNumber(
  expectedPrNumber: number,
  changePrNumber: number | undefined,
  session: SessionLinkFields | null | undefined,
  sessionPrs: number[]
): { ok: true; prNumber: number } | { ok: false; reason: string } {
  if (changePrNumber !== undefined && changePrNumber !== expectedPrNumber) {
    return { ok: false, reason: "PR 番号が一致しないため中止しました" };
  }
  if (session && !sessionPrs.includes(expectedPrNumber)) {
    return { ok: false, reason: "確認した PR が変更または解除されたため中止しました" };
  }
  if (changePrNumber === undefined && !session) {
    return { ok: false, reason: "PR の対象を一意に特定できないため中止しました" };
  }
  return { ok: true, prNumber: expectedPrNumber };
}

function confirmPrBranchMatch(
  prNumber: number,
  branch: string | undefined,
  prHeadBranches: Record<number, string> | undefined,
  latestBranchPrNumber?: number
): { ok: true; prNumber: number } | { ok: false; reason: string } {
  if (latestBranchPrNumber !== undefined && prNumber !== latestBranchPrNumber) {
    return { ok: false, reason: "対象ブランチの最新取得 PR 番号が確認時と異なるため中止しました" };
  }
  if (!matchesPrBranch(prNumber, branch, prHeadBranches)) {
    return { ok: false, reason: "対象ブランチと PR 番号の対応が一致しないため中止しました" };
  }
  return { ok: true, prNumber };
}

function checkConfirmedPrContext(params: {
  action: MarkPrReadyTarget;
  gitTarget: Pick<ResolvedGitActionTarget, "epicId" | "sessionId" | "branch">;
  matchingDraftPr: Pick<ChangePrItem, "id" | "prNumber"> | undefined;
  focusedSubItem: SessionLinkFields | null | undefined;
  prHeadBranches?: Record<number, string> | undefined;
  latestBranchPrNumber?: number | undefined;
  prFetchError?: string | undefined;
}): string | null {
  const { action, gitTarget, matchingDraftPr, focusedSubItem, prHeadBranches, latestBranchPrNumber, prFetchError } = params;
  if (prFetchError) return "PR の最新状態の取得に失敗したため Ready 操作を中止しました";
  const contextMismatch =
    action.prNumber === undefined ||
    gitTarget.epicId !== action.epicId ||
    gitTarget.sessionId !== action.sessionId ||
    gitTarget.branch !== action.branch ||
    matchingDraftPr?.id !== action.changeId;
  if (contextMismatch) return "確認後に対象が変更されたため Ready 操作を中止しました";
  const resolvedNow = resolveSessionDraftPrNumber(matchingDraftPr, focusedSubItem, {
    branch: gitTarget.branch,
    prHeadBranches,
    latestBranchPrNumber,
    prFetchError,
  });
  if (resolvedNow === undefined) return "確認に必要な PR の対応情報が失われたため Ready 操作を中止しました";
  if (resolvedNow !== action.prNumber) return "確認後に対象 PR が変更されたため Ready 操作を中止しました";
  return null;
}

export function verifyConfirmedMarkPrReady(params: {
  action: MarkPrReadyTarget;
  gitTarget: Pick<ResolvedGitActionTarget, "epicId" | "sessionId" | "branch">;
  matchingDraftPr: Pick<ChangePrItem, "id" | "prNumber"> | undefined;
  focusedSubItem: SessionLinkFields | null | undefined;
  prHeadBranches?: Record<number, string> | undefined;
  latestBranchPrNumber?: number | undefined;
  prFetchError?: string | undefined;
}): { ok: true; target: MarkPrReadyTarget } | { ok: false; reason: string } {
  const { action, gitTarget, matchingDraftPr, focusedSubItem, prHeadBranches, latestBranchPrNumber, prFetchError } = params;
  const prCheck = validateReadyPrNumberMatch({
    expectedPrNumber: action.prNumber,
    changePrNumber: matchingDraftPr?.prNumber,
    session: focusedSubItem,
    branch: gitTarget.branch,
    prHeadBranches,
    latestBranchPrNumber,
    prFetchError,
  });
  if (!prCheck.ok) return prCheck;
  const err = checkConfirmedPrContext(params);
  if (err) return { ok: false, reason: err };
  return {
    ok: true,
    target: {
      changeId: action.changeId,
      epicId: action.epicId,
      sessionId: action.sessionId,
      branch: action.branch,
      prNumber: prCheck.prNumber,
      prHeadBranches,
      latestBranchPrNumber,
      prFetchError,
    },
  };
}

export function validateReadyPrNumberMatch(params: {
  expectedPrNumber: number | undefined;
  changePrNumber: number | undefined;
  session: SessionLinkFields | null | undefined;
  branch?: string | undefined;
  prHeadBranches?: Record<number, string> | undefined;
  latestBranchPrNumber?: number | undefined;
  prFetchError?: string | undefined;
}): { ok: true; prNumber: number } | { ok: false; reason: string } {
  const { expectedPrNumber, changePrNumber, session, branch, prHeadBranches, latestBranchPrNumber, prFetchError } = params;
  if (prFetchError) {
    return { ok: false, reason: "PR の最新状態の取得に失敗したため Ready 操作を中止しました" };
  }
  const sessionPrs = session ? resolveLinkedPrs(session).map((p) => p.number) : [];
  if (expectedPrNumber !== undefined) {
    const expectedRes = validateExpectedPrNumber(expectedPrNumber, changePrNumber, session, sessionPrs);
    return expectedRes.ok
      ? confirmPrBranchMatch(expectedRes.prNumber, branch, prHeadBranches, latestBranchPrNumber)
      : expectedRes;
  }
  if (changePrNumber !== undefined) {
    if (session && sessionPrs.length > 0 && !sessionPrs.includes(changePrNumber)) {
      return { ok: false, reason: "PR 番号がセッションと一致しないため中止しました" };
    }
    return confirmPrBranchMatch(changePrNumber, branch, prHeadBranches, latestBranchPrNumber);
  }
  if (
    sessionPrs.length === 1 &&
    sessionPrs[0] !== undefined &&
    isBranchConfirmedForPr(sessionPrs[0], branch, prHeadBranches, latestBranchPrNumber)
  ) {
    return { ok: true, prNumber: sessionPrs[0] };
  }
  return { ok: false, reason: "Ready にする PR 番号を一意に特定できないため中止しました" };
}

function validateReadyPrEntry(chg: ChangePrItem, title: string): string | null {
  if (chg.readyMarked) return "すでに Ready です";
  if (title === "") return "PR を特定できませんでした";
  return null;
}

export function resolveReadyTargetFromEpics(
  epics: readonly EpicGroup[],
  arg: string | MarkPrReadyTarget
): ReadyTargetResolution {
  const target: MarkPrReadyTarget = typeof arg === "string" ? { changeId: arg } : arg;
  const found = findChangeEntryForReady(epics, target);
  if ("error" in found) {
    return { ok: false, title: "PR", reason: found.error };
  }
  const { epic, chg } = found;
  const title = chg.repoAndPr || chg.title;
  const entryErr = validateReadyPrEntry(chg, title);
  if (entryErr) {
    return { ok: false, title, reason: entryErr };
  }
  const matched = findMatchedItemForReady(epic, chg, target);
  if ("error" in matched) {
    return { ok: false, title, reason: matched.error };
  }
  const branchRes = resolveReadyBranchForTarget(chg, matched.item, target.branch, title);
  if ("reason" in branchRes) {
    return { ok: false, title, reason: branchRes.reason };
  }
  const prCheck = validateReadyPrNumberMatch({
    expectedPrNumber: target.prNumber,
    changePrNumber: chg.prNumber,
    session: matched.item,
    branch: branchRes.branch,
    prHeadBranches: target.prHeadBranches,
    latestBranchPrNumber: target.latestBranchPrNumber,
    prFetchError: target.prFetchError,
  });
  if (!prCheck.ok) {
    return { ok: false, title, reason: prCheck.reason };
  }
  return {
    ok: true,
    epicId: epic.id,
    changeId: chg.id,
    sessionId: matched.item?.id ?? target.sessionId ?? chg.sessionId,
    prNumber: prCheck.prNumber,
    branch: branchRes.branch,
    title,
  };
}

export function applyMarkPrReadySuccess(
  epics: readonly EpicGroup[],
  resolved: Extract<ReadyTargetResolution, { ok: true }>
): EpicGroup[] {
  return epics.map((ep) =>
    ep.id === resolved.epicId
      ? {
          ...ep,
          changes: ep.changes.map((c) =>
            c.id === resolved.changeId
              ? { ...c, ciStatus: "passed", ciStatusLabel: "Ready完了", readyMarked: true }
              : c
          ),
          items: ep.items.map((it) =>
            resolved.sessionId && it.id === resolved.sessionId
              ? withRefreshedLinkedPr(it, { number: resolved.prNumber, isDraft: false })
              : it
          ),
        }
      : ep
  );
}

function extractServerError(raw: unknown, fallback: string): string {
  if (!isRecord(raw)) return fallback;
  const err = raw["error"];
  return typeof err === "string" && err.trim() ? err.trim() : fallback;
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((c): c is string => typeof c === "string");
}

function invalidMergeCheckResult(errorMessage: string): MergeCheckParseResult {
  return { conflicts: [], hasConflicts: false, errorMessage };
}

export function parseMergeCheckResult(
  raw: unknown,
  resOk = true,
  httpStatus?: number
): MergeCheckParseResult {
  const fallbackErr =
    httpStatus !== undefined
      ? `マージコンフリクトの確認に失敗しました (HTTP ${httpStatus})`
      : "マージコンフリクトの確認に失敗しました";
  if (!resOk) {
    return invalidMergeCheckResult(extractServerError(raw, fallbackErr));
  }
  if (!isRecord(raw)) {
    return invalidMergeCheckResult("マージコンフリクト確認の応答が不正です");
  }
  if (raw["status"] === "error") {
    return invalidMergeCheckResult(extractServerError(raw, "マージコンフリクトの確認に失敗しました"));
  }
  if (raw["status"] !== "ok") {
    return invalidMergeCheckResult("マージコンフリクト確認の応答が不正です");
  }
  const conflictsRaw = raw["conflicts"];
  const hasValidConflicts = isStringArray(conflictsRaw);
  const validConflicts: string[] = hasValidConflicts ? conflictsRaw : [];
  if (validConflicts.length > 0) {
    return { conflicts: validConflicts, hasConflicts: true, errorMessage: null };
  }
  if (raw["has_conflicts"] === true) {
    return { conflicts: [], hasConflicts: true, errorMessage: "マージコンフリクトが検出されました" };
  }
  if (typeof raw["has_conflicts"] !== "boolean" || !hasValidConflicts) {
    return invalidMergeCheckResult("マージコンフリクト確認の応答が不正です");
  }
  return { conflicts: [], hasConflicts: false, errorMessage: null };
}

export interface MarkPrReadyApiResponse {
  ok: boolean;
  statusCode?: number;
  data: Record<string, unknown> | null;
}

export async function executeMarkPrReadyRequest(params: {
  epics: readonly EpicGroup[];
  target: string | MarkPrReadyTarget;
  postPrReady: (branch: string, prNumber: number) => Promise<MarkPrReadyApiResponse>;
}): Promise<
  | { ok: true; resolved: Extract<ReadyTargetResolution, { ok: true }> }
  | { ok: false; toastMessage: string }
> {
  const resolved = resolveReadyTargetFromEpics(params.epics, params.target);
  if (!resolved.ok) {
    return { ok: false, toastMessage: `⚠ ${resolved.reason}` };
  }
  try {
    const { ok, statusCode, data } = await params.postPrReady(resolved.branch, resolved.prNumber);
    if (!ok || data?.["status"] !== "ok" || data["ghExecuted"] !== true) {
      const fallback = !ok ? `HTTP ${statusCode ?? 500}` : "gh pr ready が実行されませんでした";
      const reason = extractServerError(data, fallback);
      return { ok: false, toastMessage: `⚠ Ready への変更に失敗しました: ${reason}` };
    }
    return { ok: true, resolved };
  } catch (err) {
    return {
      ok: false,
      toastMessage: `⚠ Ready への変更に失敗しました: ${err instanceof Error ? err.message : String(err)}`,
    };
  }
}
