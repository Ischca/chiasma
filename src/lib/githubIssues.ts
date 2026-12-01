import type { EpicGroup, LinkedGitHubIssue, QuickStandaloneSession } from "../types/kanban";
import { asNumber, asString, isJsonRecord } from "./workspaceGuards";

const MAX_ISSUE_BODY_CHARS = 8000;

export function parseLinkedGitHubIssue(raw: unknown): LinkedGitHubIssue | null {
  if (!isJsonRecord(raw)) return null;
  const num = asNumber(raw["number"], 0);
  if (!Number.isFinite(num) || num <= 0) return null;
  const labelsRaw = Array.isArray(raw["labels"]) ? raw["labels"] : [];
  const labels = labelsRaw.filter((item): item is string => typeof item === "string");
  return {
    number: num,
    code: asString(raw["code"], `#${num}`),
    title: asString(raw["title"], `Issue #${num}`),
    body: asString(raw["body"], ""),
    url: asString(raw["url"], ""),
    labels,
  };
}

export function parseGitHubIssuesResponse(
  data: Record<string, unknown> | null
): { ghAvailable: boolean; issues: LinkedGitHubIssue[] } {
  if (!data) return { ghAvailable: false, issues: [] };
  const ghAvailable = data["ghAvailable"] === true;
  const rawList = Array.isArray(data["issues"]) ? data["issues"] : [];
  const issues: LinkedGitHubIssue[] = [];
  for (const item of rawList) {
    const parsed = parseLinkedGitHubIssue(item);
    if (parsed) issues.push(parsed);
  }
  return { ghAvailable, issues };
}

export function buildIssueContextPrefix(issue: {
  number: number;
  title: string;
  body?: string | undefined;
  url?: string | undefined;
}): string {
  const cleanTitle = issue.title.trim() || `Issue #${issue.number}`;
  const rawBody = (issue.body || "").trim();
  const truncatedBody =
    rawBody.length > MAX_ISSUE_BODY_CHARS
      ? `${rawBody.slice(0, MAX_ISSUE_BODY_CHARS)}\n...(truncated)`
      : rawBody || "（本文なし）";
  const urlLine = issue.url && issue.url.trim() ? `URL: ${issue.url.trim()}\n` : "";
  return `[GitHub Issue #${issue.number}: ${cleanTitle}]\n${urlLine}\n${truncatedBody}\n\n---\n`;
}

export function enrichFirstTurnPromptWithIssue(
  prompt: string,
  issue:
    | {
        number: number;
        title: string;
        body?: string | undefined;
        url?: string | undefined;
      }
    | null
    | undefined,
  alreadyHasLogs: boolean
): string {
  if (!issue || issue.number <= 0 || alreadyHasLogs) return prompt;
  if (prompt.includes(`[GitHub Issue #${issue.number}:`)) return prompt;
  const prefix = buildIssueContextPrefix(issue);
  return `${prefix}ユーザー指示:\n${prompt}`;
}

function extractIssueFromBranch(branch?: string): number | undefined {
  if (!branch) return undefined;
  const match = branch.match(/(?:^|\/)issue-(\d+)(?:\b|-|$)/i);
  if (!match || !match[1]) return undefined;
  const parsed = Number(match[1]);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function extractIssueFromCardId(id?: string): number | undefined {
  if (!id) return undefined;
  const match = id.match(/^gh-issue-(\d+)$/);
  if (!match || !match[1]) return undefined;
  const parsed = Number(match[1]);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function findSessionIssueNumber(
  list: Array<{ id: string; worktreeBranch: string; issueNumber?: number | undefined }>,
  sessionId?: string,
  branch?: string
): number | undefined {
  const matched = list.find(
    (item) => (sessionId && item.id === sessionId) || (branch && item.worktreeBranch === branch)
  );
  if (!matched) return undefined;
  if (matched.issueNumber && matched.issueNumber > 0) return matched.issueNumber;
  return extractIssueFromCardId(matched.id);
}

export function resolveLinkedIssueNumberForPr(opts: {
  explicitIssueNumber?: number | undefined;
  sessionId?: string | undefined;
  branch?: string | undefined;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
}): number | undefined {
  if (opts.explicitIssueNumber && opts.explicitIssueNumber > 0) {
    return opts.explicitIssueNumber;
  }
  const fromEpic = findSessionIssueNumber(
    opts.epics.flatMap((ep) => ep.items),
    opts.sessionId,
    opts.branch
  );
  if (fromEpic) return fromEpic;
  const fromQuick = findSessionIssueNumber(opts.quickSessions, opts.sessionId, opts.branch);
  if (fromQuick) return fromQuick;
  return extractIssueFromBranch(opts.branch);
}

export interface NewSessionIssueFields {
  prOrIssueCode: string;
  title: string;
  worktreeBranch: string;
  issueNumber: number | undefined;
  issueBody: string | undefined;
  issueUrl: string | undefined;
  issueLabels: string[] | undefined;
  backendPrompt: string;
}

export function buildNewSessionIssueFields(
  linkedIssue: LinkedGitHubIssue | null | undefined,
  fallbackCode: string,
  rawText: string,
  worktreeMode: "current_branch" | "isolated_worktree",
  currentBranch: string
): NewSessionIssueFields {
  const defaultTitle =
    rawText.split("\n")[0]?.slice(0, 40) || "新しいタスク";
  if (!linkedIssue || linkedIssue.number <= 0) {
    return {
      prOrIssueCode: fallbackCode,
      title: defaultTitle,
      worktreeBranch: worktreeMode === "current_branch" ? currentBranch : "feat/new-task",
      issueNumber: undefined,
      issueBody: undefined,
      issueUrl: undefined,
      issueLabels: undefined,
      backendPrompt: rawText,
    };
  }
  const combinedTitle = `${linkedIssue.code} ${linkedIssue.title}`.trim();
  const title = combinedTitle.length > 64 ? `${combinedTitle.slice(0, 61)}…` : combinedTitle;
  const worktreeBranch =
    worktreeMode === "current_branch" ? currentBranch : `feat/issue-${linkedIssue.number}`;
  return {
    prOrIssueCode: linkedIssue.code,
    title,
    worktreeBranch,
    issueNumber: linkedIssue.number,
    issueBody: linkedIssue.body,
    issueUrl: linkedIssue.url,
    issueLabels: linkedIssue.labels,
    backendPrompt: enrichFirstTurnPromptWithIssue(rawText, linkedIssue, false),
  };
}

export function resolveSessionFirstTurnIssue(
  session:
    | {
        issueNumber?: number | undefined;
        title: string;
        issueBody?: string | undefined;
        issueUrl?: string | undefined;
        sessionLogs?: unknown[] | undefined;
      }
    | null
    | undefined,
  rawText: string
): { issueNumber: number | undefined; backendPrompt: string } {
  if (!session || !session.issueNumber || session.issueNumber <= 0) {
    return { issueNumber: undefined, backendPrompt: rawText };
  }
  const alreadyHasLogs = Array.isArray(session.sessionLogs) && session.sessionLogs.length > 0;
  return {
    issueNumber: session.issueNumber,
    backendPrompt: enrichFirstTurnPromptWithIssue(
      rawText,
      {
        number: session.issueNumber,
        title: session.title,
        body: session.issueBody,
        url: session.issueUrl,
      },
      alreadyHasLogs
    ),
  };
}
