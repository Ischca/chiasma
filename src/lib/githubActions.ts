import { BRIDGE_BASE_URL, apiFetch } from "./api";
import {
  parseGitHubActionResponse,
  type BranchDeleteStatus,
  type MergeConfirmedBy,
} from "./githubIssues";
import {
  resolveLinkedIssues,
  resolveLinkedPrs,
  withRefreshedLinkedIssue,
  withRefreshedLinkedPr,
  type SessionLinkFields,
} from "./sessionLinks";
import { settleEpicItemOnLinkedWork, settleQuickOnLinkedWork } from "./sessionStatus";
import { parseJsonRecord } from "./workspaceGuards";
import type {
  EpicGroup,
  GitHubIssueDetail,
  GitHubPrDetail,
  QuickStandaloneSession,
} from "../types/kanban";

export interface GitHubActionCallResult {
  ok: boolean;
  error?: string | undefined;
  /** Raw gh / bridge output behind `error`; render it collapsed, never as the headline. */
  errorDetail?: string | undefined;
  /** The bridge reply was empty or unreadable, so the action may or may not have happened. */
  outcomeUnknown?: boolean | undefined;
  branchDeleteStatus?: BranchDeleteStatus | undefined;
  branchDeleteMessage?: string | undefined;
  confirmedBy?: MergeConfirmedBy | undefined;
}

export interface BranchDeleteNotice {
  tone: "info" | "warn" | "error";
  text: string;
  detail?: string | undefined;
}

export function formatBranchDeleteNotice(
  status?: BranchDeleteStatus,
  message?: string
): BranchDeleteNotice | null {
  switch (status) {
    case "deleted":
      return { tone: "info", text: "リモートブランチを削除しました。" };
    case "skipped_fork":
      return {
        tone: "warn",
        text: "フォークからの PR のため、ベースリポジトリ側のブランチ削除をスキップしました。",
      };
    case "already_gone":
      return { tone: "info", text: "リモートブランチはすでに削除されています。" };
    case "failed":
      return {
        tone: "error",
        text: "リモートブランチを削除できませんでした。必要なら GitHub の PR 画面からブランチを削除してください。",
        ...(message ? { detail: message } : {}),
      };
    case "not_requested":
    case undefined:
      return null;
  }
}

const MERGE_CONFIRMED_BY_STATE_TEXT =
  "GitHub からの応答は不完全でしたが、PR がマージされたことを確認しました。";

/** Notice shown after a successful merge: branch deletion result, plus a note when the merge was confirmed indirectly. */
export function formatMergeResultNotice(res: GitHubActionCallResult): BranchDeleteNotice | null {
  const branch = formatBranchDeleteNotice(res.branchDeleteStatus, res.branchDeleteMessage);
  if (res.confirmedBy !== "state_check") return branch;
  if (!branch) return { tone: "info", text: MERGE_CONFIRMED_BY_STATE_TEXT };
  return { ...branch, text: `${MERGE_CONFIRMED_BY_STATE_TEXT}${branch.text}` };
}

const MAX_ERROR_DETAIL_CHARS = 2000;

/**
 * Turns a bridge reply body into a call result without assuming it is JSON.
 * An empty or non-JSON body becomes a human message with the raw text kept as detail.
 */
export function parseGitHubActionReply(httpStatus: number, bodyText: string): GitHubActionCallResult {
  const trimmed = bodyText.trim();
  const statusLabel = `HTTP ${httpStatus}`;
  if (!trimmed) {
    return {
      ok: false,
      outcomeUnknown: true,
      error:
        "Chiasma のブリッジから空の応答が返り、操作の結果を確認できませんでした。一覧を再読み込みして状態を確認してから、必要ならもう一度実行してください。",
      errorDetail: `${statusLabel}（本文なし）`,
    };
  }
  const data = parseJsonRecord(trimmed);
  if (!data) {
    return {
      ok: false,
      outcomeUnknown: true,
      error:
        "Chiasma のブリッジの応答を読み取れず、操作の結果を確認できませんでした。一覧を再読み込みして状態を確認してから、必要ならもう一度実行してください。",
      errorDetail: `${statusLabel}: ${trimmed.slice(0, MAX_ERROR_DETAIL_CHARS)}`,
    };
  }
  const { ghAvailable: _ghAvailable, ...rest } = parseGitHubActionResponse(data);
  return rest;
}

export async function postGitHubAction(
  path: string,
  payload: Record<string, unknown>
): Promise<GitHubActionCallResult> {
  let res: Response;
  try {
    res = await apiFetch(`${BRIDGE_BASE_URL}${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  } catch (err) {
    return {
      ok: false,
      outcomeUnknown: true,
      error:
        "Chiasma のブリッジに接続できませんでした。アプリが起動しているかを確認し、一覧を再読み込みしてからもう一度実行してください。",
      errorDetail: err instanceof Error ? err.message : String(err),
    };
  }
  const bodyText = await res.text().catch(() => "");
  return parseGitHubActionReply(res.status, bodyText);
}

export function isPrSelfAuthored(
  prAuthor: string | undefined,
  viewerLogin: string | undefined
): boolean {
  const author = (prAuthor ?? "").trim().toLowerCase();
  const viewer = (viewerLogin ?? "").trim().toLowerCase();
  return author.length > 0 && viewer.length > 0 && author === viewer;
}

const PASS_CHECK_STATES = new Set(["SUCCESS", "NEUTRAL", "SKIPPED"]);
const FAIL_CHECK_STATES = new Set(["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED"]);

export interface PrMergeReadiness {
  canMerge: boolean;
  isConflicting: boolean;
  mergeableLabel: string;
  mergeableTone: "ok" | "warn" | "bad";
  checksLabel: string;
  checksTone: "ok" | "warn" | "bad" | "none";
}

function summarizeMergeable(mergeable: string): {
  mergeableLabel: string;
  mergeableTone: "ok" | "warn" | "bad";
  isConflicting: boolean;
} {
  const up = mergeable.toUpperCase();
  if (up === "MERGEABLE") {
    return {
      mergeableLabel: "コンフリクトなし（マージ可能）",
      mergeableTone: "ok",
      isConflicting: false,
    };
  }
  if (up === "CONFLICTING") {
    return {
      mergeableLabel: "コンフリクトあり",
      mergeableTone: "bad",
      isConflicting: true,
    };
  }
  return {
    mergeableLabel: "マージ状態を確認中",
    mergeableTone: "warn",
    isConflicting: false,
  };
}

function summarizeChecks(checks: GitHubPrDetail["checks"]): {
  checksLabel: string;
  checksTone: "ok" | "warn" | "bad" | "none";
} {
  if (checks.length === 0) {
    return { checksLabel: "CI チェックなし", checksTone: "none" };
  }
  let passed = 0;
  let failed = 0;
  let pending = 0;
  for (const c of checks) {
    const val = (c.conclusion || c.status || "").toUpperCase();
    if (PASS_CHECK_STATES.has(val)) passed++;
    else if (FAIL_CHECK_STATES.has(val)) failed++;
    else pending++;
  }
  if (failed > 0) {
    return { checksLabel: `CI 失敗 ${failed}件（成功 ${passed}）`, checksTone: "bad" };
  }
  if (pending > 0) {
    return { checksLabel: `CI 実行中 ${pending}件（成功 ${passed}）`, checksTone: "warn" };
  }
  return { checksLabel: `CI すべて成功 (${passed}件)`, checksTone: "ok" };
}

export function summarizePrMergeReadiness(detail: GitHubPrDetail): PrMergeReadiness {
  const { mergeableLabel, mergeableTone, isConflicting } = summarizeMergeable(
    detail.mergeable || ""
  );
  const { checksLabel, checksTone } = summarizeChecks(detail.checks);
  const canMerge =
    detail.state.toUpperCase() === "OPEN" && !detail.isDraft && !isConflicting;

  return { canMerge, isConflicting, mergeableLabel, mergeableTone, checksLabel, checksTone };
}

export function isPrConflictResolvable(
  detail: Pick<GitHubPrDetail, "state" | "mergeable">
): boolean {
  if (detail.state.toUpperCase() !== "OPEN") return false;
  return summarizeMergeable(detail.mergeable || "").isConflicting;
}

export function applyIssueDetailToSessions(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  detail: GitHubIssueDetail
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[]; changed: boolean } {
  const isLinked = (s: SessionLinkFields) =>
    resolveLinkedIssues(s).some((i) => i.number === detail.number);
  if (!epics.some((ep) => ep.items.some(isLinked)) && !quickSessions.some(isLinked)) {
    return { epics, quickSessions, changed: false };
  }
  const latest = {
    number: detail.number,
    state: detail.state,
    body: detail.body,
    labels: detail.labels.map((l) => l.name),
  };
  return {
    epics: epics.map((ep) =>
      ep.items.some(isLinked)
        ? {
            ...ep,
            items: ep.items.map((it) =>
              isLinked(it) ? settleEpicItemOnLinkedWork(withRefreshedLinkedIssue(it, latest)) : it
            ),
          }
        : ep
    ),
    quickSessions: quickSessions.map((qs) =>
      isLinked(qs) ? settleQuickOnLinkedWork(withRefreshedLinkedIssue(qs, latest)) : qs
    ),
    changed: true,
  };
}

export function applyPrDetailToSessions(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  detail: GitHubPrDetail
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[]; changed: boolean } {
  const isLinked = (s: SessionLinkFields) =>
    resolveLinkedPrs(s).some((p) => p.number === detail.number);
  if (!epics.some((ep) => ep.items.some(isLinked)) && !quickSessions.some(isLinked)) {
    return { epics, quickSessions, changed: false };
  }
  const latest = {
    number: detail.number,
    url: detail.url,
    state: detail.state,
    isDraft: detail.isDraft,
    reviewDecision: detail.reviewDecision,
  };
  return {
    epics: epics.map((ep) =>
      ep.items.some(isLinked)
        ? {
            ...ep,
            items: ep.items.map((it) =>
              isLinked(it) ? settleEpicItemOnLinkedWork(withRefreshedLinkedPr(it, latest)) : it
            ),
          }
        : ep
    ),
    quickSessions: quickSessions.map((qs) =>
      isLinked(qs) ? settleQuickOnLinkedWork(withRefreshedLinkedPr(qs, latest)) : qs
    ),
    changed: true,
  };
}
