import { BRIDGE_BASE_URL, apiFetch } from "./api";
import { parseGitHubActionResponse, type BranchDeleteStatus } from "./githubIssues";
import { readJsonRecord } from "./workspaceGuards";
import type {
  EpicGroup,
  GitHubIssueDetail,
  GitHubPrDetail,
  LinkedPrInfo,
  QuickStandaloneSession,
} from "../types/kanban";

export interface GitHubActionCallResult {
  ok: boolean;
  error?: string | undefined;
  branchDeleteStatus?: BranchDeleteStatus | undefined;
  branchDeleteMessage?: string | undefined;
}

export interface BranchDeleteNotice {
  tone: "info" | "warn" | "error";
  text: string;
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
        text: message
          ? `リモートブランチの削除に失敗しました: ${message}`
          : "リモートブランチの削除に失敗しました。",
      };
    case undefined:
      return null;
  }
}

export async function postGitHubAction(
  path: string,
  payload: Record<string, unknown>
): Promise<GitHubActionCallResult> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    const data = await readJsonRecord(res);
    return parseGitHubActionResponse(data);
  } catch {
    return { ok: false, error: "API の呼び出しに失敗しました" };
  }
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

  return { canMerge, mergeableLabel, mergeableTone, checksLabel, checksTone };
}

export function applyIssueDetailToSessions(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  detail: GitHubIssueDetail
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[]; changed: boolean } {
  const hasEpicMatch = epics.some((ep) =>
    ep.items.some((it) => it.issueNumber === detail.number)
  );
  const hasQuickMatch = quickSessions.some((qs) => qs.issueNumber === detail.number);
  if (!hasEpicMatch && !hasQuickMatch) {
    return { epics, quickSessions, changed: false };
  }

  const labels = detail.labels.map((l) => l.name);
  const nextEpics = !hasEpicMatch
    ? epics
    : epics.map((ep) =>
        !ep.items.some((it) => it.issueNumber === detail.number)
          ? ep
          : {
              ...ep,
              items: ep.items.map((it) =>
                it.issueNumber !== detail.number
                  ? it
                  : {
                      ...it,
                      issueState: detail.state,
                      issueBody: detail.body,
                      issueLabels: labels,
                    }
              ),
            }
      );

  const nextQuicks = !hasQuickMatch
    ? quickSessions
    : quickSessions.map((qs) =>
        qs.issueNumber !== detail.number
          ? qs
          : {
              ...qs,
              issueState: detail.state,
              issueBody: detail.body,
              issueLabels: labels,
            }
      );

  return { epics: nextEpics, quickSessions: nextQuicks, changed: true };
}

export function applyPrDetailToSessions(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  detail: GitHubPrDetail
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[]; changed: boolean } {
  const hasEpicMatch = epics.some((ep) =>
    ep.items.some((it) => it.linkedPr?.number === detail.number)
  );
  const hasQuickMatch = quickSessions.some((qs) => qs.linkedPr?.number === detail.number);
  if (!hasEpicMatch && !hasQuickMatch) {
    return { epics, quickSessions, changed: false };
  }

  const isMerged = detail.state.toUpperCase() === "MERGED";
  const nextLinkedPr: LinkedPrInfo = {
    number: detail.number,
    url: detail.url,
    state: detail.state,
    isDraft: detail.isDraft,
    reviewDecision: detail.reviewDecision,
  };

  const nextEpics = !hasEpicMatch
    ? epics
    : epics.map((ep) =>
        !ep.items.some((it) => it.linkedPr?.number === detail.number)
          ? ep
          : {
              ...ep,
              items: ep.items.map((it) =>
                it.linkedPr?.number !== detail.number
                  ? it
                  : {
                      ...it,
                      linkedPr: nextLinkedPr,
                      ...(isMerged
                        ? { stage: "done" as const, health: "merged_unreleased" as const }
                        : {}),
                    }
              ),
            }
      );

  const nextQuicks = !hasQuickMatch
    ? quickSessions
    : quickSessions.map((qs) =>
        qs.linkedPr?.number !== detail.number
          ? qs
          : {
              ...qs,
              linkedPr: nextLinkedPr,
              ...(isMerged
                ? {
                    stage: "done" as const,
                    status: qs.status === "running" ? qs.status : ("done" as const),
                  }
                : {}),
            }
      );

  return { epics: nextEpics, quickSessions: nextQuicks, changed: true };
}
