import type {
  LinkedIssueInfo,
  AgentKind,
  EpicGroup,
  EpicSubItem,
  GitHubIssueComment,
  GitHubIssueDetail,
  GitHubIssueLabelDetail,
  GitHubLabelOption,
  GitHubMetadataPayload,
  GitHubMilestoneSummary,
  GitHubProjectItemRef,
  GitHubProjectOption,
  LinkedGitHubIssue,
  QuickStandaloneSession,
  ReasoningEffort,
  WorkStage,
} from "../types/kanban";
import {
  getPrimaryIssueNumber,
  resolveLinkedIssues,
  withLinkedIssue,
  withoutLinkedIssue,
  type SessionLinkFields,
} from "./sessionLinks";
import { asNumber, asString, isJsonRecord } from "./workspaceGuards";

const MAX_ISSUE_BODY_CHARS = 8000;

function parseLabelDetails(raw: unknown): GitHubIssueLabelDetail[] {
  if (!Array.isArray(raw)) return [];
  const details: GitHubIssueLabelDetail[] = [];
  for (const d of raw) {
    if (isJsonRecord(d) && typeof d["name"] === "string") {
      details.push({ name: d["name"], color: asString(d["color"], "") });
    }
  }
  return details;
}

function attachOptionalIssueFields(
  issue: LinkedGitHubIssue,
  raw: Record<string, unknown>
): LinkedGitHubIssue {
  const labelDetails = parseLabelDetails(raw["labelDetails"]);
  const assignees = Array.isArray(raw["assignees"])
    ? raw["assignees"].filter((item): item is string => typeof item === "string")
    : [];
  if (labelDetails.length > 0) issue.labelDetails = labelDetails;
  if (typeof raw["state"] === "string") issue.state = raw["state"];
  if (typeof raw["stateReason"] === "string" && raw["stateReason"]) {
    issue.stateReason = raw["stateReason"];
  }
  if (typeof raw["author"] === "string") issue.author = raw["author"];
  if (assignees.length > 0) issue.assignees = assignees;
  if (typeof raw["updatedAt"] === "string") issue.updatedAt = raw["updatedAt"];
  const cc = raw["commentsCount"];
  if (typeof cc === "number" && Number.isFinite(cc)) issue.commentsCount = cc;
  return issue;
}

export function parseLinkedGitHubIssue(raw: unknown): LinkedGitHubIssue | null {
  if (!isJsonRecord(raw)) return null;
  const num = asNumber(raw["number"], 0);
  if (!Number.isFinite(num) || num <= 0) return null;
  const labels = Array.isArray(raw["labels"])
    ? raw["labels"].filter((item): item is string => typeof item === "string")
    : [];
  return attachOptionalIssueFields(
    {
      number: num,
      code: asString(raw["code"], `#${num}`),
      title: asString(raw["title"], `Issue #${num}`),
      body: asString(raw["body"], ""),
      url: asString(raw["url"], ""),
      labels,
    },
    raw
  );
}

export interface GitHubIssueCounts {
  open: number;
  closed: number;
}

export interface ParsedGitHubIssuesResponse {
  ghAvailable: boolean;
  issues: LinkedGitHubIssue[];
  error?: string | undefined;
  counts?: GitHubIssueCounts | undefined;
}

function parseIssueCounts(raw: unknown): GitHubIssueCounts | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const open = raw["open"];
  const closed = raw["closed"];
  if (
    typeof open === "number" &&
    Number.isFinite(open) &&
    typeof closed === "number" &&
    Number.isFinite(closed)
  ) {
    return { open, closed };
  }
  return undefined;
}

export function parseGitHubIssuesResponse(
  data: Record<string, unknown> | null
): ParsedGitHubIssuesResponse {
  if (!data) return { ghAvailable: false, issues: [] };
  const ghAvailable = data["ghAvailable"] === true;
  const rawError = typeof data["error"] === "string" ? data["error"].trim() : "";
  const error =
    data["status"] === "error" || rawError.length > 0
      ? rawError || "GitHub Issue 一覧の取得に失敗しました"
      : undefined;
  const counts = parseIssueCounts(data["counts"]);
  const rawList = Array.isArray(data["issues"]) ? data["issues"] : [];
  const issues: LinkedGitHubIssue[] = [];
  for (const item of rawList) {
    const parsed = parseLinkedGitHubIssue(item);
    if (parsed) issues.push(parsed);
  }
  return { ghAvailable, issues, error, counts };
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
  list: Array<{ id: string; worktreeBranch: string } & SessionLinkFields>,
  sessionId?: string,
  branch?: string
): number | undefined {
  const matched = list.find(
    (item) => (sessionId && item.id === sessionId) || (branch && item.worktreeBranch === branch)
  );
  if (!matched) return undefined;
  return getPrimaryIssueNumber(matched) ?? extractIssueFromCardId(matched.id);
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

/** Issue から開始する新規セッションに持たせる紐付けフィールド（主の Issue として残す）。 */
export function buildIssueStartLinkFields(
  fields: Pick<NewSessionIssueFields, "issueNumber" | "issueBody" | "issueUrl" | "issueLabels"> & {
    issueState?: string | undefined;
  }
): SessionLinkFields {
  if (!fields.issueNumber || fields.issueNumber <= 0) return {};
  return withLinkedIssue(
    {},
    {
      number: fields.issueNumber,
      url: fields.issueUrl ?? "",
      state: fields.issueState ?? "OPEN",
      ...(fields.issueBody !== undefined ? { body: fields.issueBody } : {}),
      ...(fields.issueLabels ? { labels: fields.issueLabels } : {}),
    },
    "issue_start"
  );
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

export interface AssignIssueToEpicOptions {
  targetStage?: WorkStage | undefined;
  repoName?: string | undefined;
  defaultWorkerAgent?: AgentKind | undefined;
  defaultWorkerModelId?: string | undefined;
  defaultWorkerEffort?: ReasoningEffort | undefined;
}

export interface AssignIssueToEpicResult {
  epics: EpicGroup[];
  assignedEpicId: string;
  item: EpicSubItem;
  alreadyExisted: boolean;
}

function findExistingIssueInEpics(
  epics: EpicGroup[],
  issueNumber: number,
  issueId: string,
  issueCode: string
): { epicId: string; item: EpicSubItem } | null {
  for (const ep of epics) {
    const existing = ep.items.find(
      (it) =>
        resolveLinkedIssues(it).some((i) => i.number === issueNumber) ||
        it.id === issueId ||
        it.prOrIssueCode === issueCode
    );
    if (existing) return { epicId: ep.id, item: existing };
  }
  return null;
}

function toLinkedIssueInfo(issue: LinkedGitHubIssue): LinkedIssueInfo {
  return {
    number: issue.number,
    url: issue.url,
    state: issue.state ?? "OPEN",
    body: issue.body,
    labels: issue.labels,
  };
}

function buildAssignedIssueSubItem(
  issue: LinkedGitHubIssue,
  issueId: string,
  issueCode: string,
  opts?: AssignIssueToEpicOptions
): EpicSubItem {
  const now = Date.now();
  const title = issue.title.trim() || `Issue #${issue.number}`;
  return {
    id: issueId,
    prOrIssueCode: issueCode,
    ...withLinkedIssue({}, toLinkedIssueInfo(issue), "issue_start"),
    title,
    repo: opts?.repoName || "workspace",
    stage: opts?.targetStage ?? "todo",
    stateSummary: "GitHub Issue 未着手",
    nextActionText: "Worktreeを起動して着手",
    health: "ready_for_review",
    worktreeBranch: `feat/issue-${issue.number}`,
    additions: 0,
    deletions: 0,
    assignedAgent: opts?.defaultWorkerAgent ?? "claude_code",
    modelId: opts?.defaultWorkerModelId,
    effort: opts?.defaultWorkerEffort,
    updatedAtRank: now,
    createdAtRank: now,
    dateGroup: "今日",
    pulseDigest: {
      conclusionLines: [`GitHub Issue (${issueCode}): ${title}`],
      blockerReason: "未着手",
      options: [],
    },
  };
}

export function assignIssueToEpic(
  epics: EpicGroup[],
  epicId: string,
  issue: LinkedGitHubIssue,
  opts?: AssignIssueToEpicOptions
): AssignIssueToEpicResult {
  const issueCode = issue.code || `#${issue.number}`;
  const issueId = `gh-issue-${issue.number}`;
  const existing = findExistingIssueInEpics(epics, issue.number, issueId, issueCode);
  if (existing) {
    return {
      epics,
      assignedEpicId: existing.epicId,
      item: existing.item,
      alreadyExisted: true,
    };
  }
  const newItem = buildAssignedIssueSubItem(issue, issueId, issueCode, opts);
  const nextEpics = epics.map((ep) =>
    ep.id === epicId ? { ...ep, items: [...ep.items, newItem] } : ep
  );
  return {
    epics: nextEpics,
    assignedEpicId: epicId,
    item: newItem,
    alreadyExisted: false,
  };
}

export function collectLinkedIssueNumbers(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[]
): number[] {
  const numbers = new Set<number>();
  for (const ep of epics) {
    for (const it of ep.items) {
      for (const linked of resolveLinkedIssues(it)) numbers.add(linked.number);
      const n = extractIssueFromCardId(it.id);
      if (n && n > 0) numbers.add(n);
    }
  }
  for (const qs of quickSessions) {
    for (const linked of resolveLinkedIssues(qs)) numbers.add(linked.number);
    const n = extractIssueFromCardId(qs.id);
    if (n && n > 0) numbers.add(n);
  }
  return [...numbers];
}

function parseIssueComments(raw: unknown): GitHubIssueComment[] {
  if (!Array.isArray(raw)) return [];
  const comments: GitHubIssueComment[] = [];
  for (const c of raw) {
    if (!isJsonRecord(c)) continue;
    comments.push({
      id: asString(c["id"], `c-${comments.length}`),
      author: asString(c["author"], ""),
      body: asString(c["body"], ""),
      createdAt: asString(c["createdAt"], ""),
    });
  }
  return comments;
}

export interface ParsedIssueDetailResponse {
  ghAvailable: boolean;
  status: string;
  issue: GitHubIssueDetail | null;
  note?: string | undefined;
  error?: string | undefined;
}

export function parseGitHubMilestone(raw: unknown): GitHubMilestoneSummary | null {
  if (!isJsonRecord(raw)) return null;
  const title = asString(raw["title"], "");
  if (!title) return null;
  return {
    number: asNumber(raw["number"], 0),
    title,
    state: asString(raw["state"], "open"),
  };
}

export function parseGitHubProjectItems(raw: unknown): GitHubProjectItemRef[] {
  if (!Array.isArray(raw)) return [];
  const out: GitHubProjectItemRef[] = [];
  for (const item of raw) {
    if (!isJsonRecord(item)) continue;
    const itemId = asString(item["itemId"], "");
    const projectNumber = asNumber(item["projectNumber"], 0);
    const projectTitle = asString(item["projectTitle"], "");
    if (!itemId && !projectTitle) continue;
    out.push({ itemId, projectNumber, projectTitle });
  }
  return out;
}

export function parseGitHubMetadataResponse(
  data: Record<string, unknown> | null
): GitHubMetadataPayload {
  if (!data) {
    return {
      ghAvailable: false,
      metadataComplete: false,
      viewerLogin: "",
      owner: "",
      labels: [],
      milestones: [],
      assignees: [],
      projects: [],
      projectsScopeMissing: false,
    };
  }
  const labels: GitHubLabelOption[] = Array.isArray(data["labels"])
    ? data["labels"]
        .filter(isJsonRecord)
        .filter((l) => typeof l["name"] === "string")
        .map((l) => ({
          name: asString(l["name"], ""),
          color: asString(l["color"], ""),
          description: asString(l["description"], ""),
        }))
    : [];
  const milestones: GitHubMilestoneSummary[] = Array.isArray(data["milestones"])
    ? data["milestones"].map(parseGitHubMilestone).filter((m): m is GitHubMilestoneSummary => m !== null)
    : [];
  const assignees = Array.isArray(data["assignees"])
    ? data["assignees"].filter((a): a is string => typeof a === "string" && a.length > 0)
    : [];
  const projects: GitHubProjectOption[] = Array.isArray(data["projects"])
    ? data["projects"]
        .filter(isJsonRecord)
        .filter((p) => typeof p["title"] === "string" && typeof p["number"] === "number")
        .map((p) => ({
          number: asNumber(p["number"], 0),
          title: asString(p["title"], ""),
          id: asString(p["id"], ""),
        }))
    : [];
  const projectsScopeMissing = data["projectsScopeMissing"] === true;
  const metadataComplete =
    data["metadataComplete"] === undefined
      ? data["ghAvailable"] === true && !projectsScopeMissing
      : data["metadataComplete"] === true && !projectsScopeMissing;
  return {
    ghAvailable: data["ghAvailable"] === true,
    metadataComplete,
    viewerLogin: asString(data["viewerLogin"], ""),
    owner: asString(data["owner"], ""),
    labels,
    milestones,
    assignees,
    projects,
    projectsScopeMissing,
  };
}

export type BranchDeleteStatus =
  | "deleted"
  | "skipped_fork"
  | "already_gone"
  | "failed"
  | "not_requested";

const BRANCH_DELETE_STATUSES: readonly BranchDeleteStatus[] = [
  "deleted",
  "skipped_fork",
  "already_gone",
  "failed",
  "not_requested",
];

function parseBranchDeleteStatus(raw: unknown): BranchDeleteStatus | undefined {
  return BRANCH_DELETE_STATUSES.find((status) => status === raw);
}

function trimmedString(raw: unknown): string | undefined {
  return typeof raw === "string" && raw.trim() ? raw.trim() : undefined;
}

/** How the bridge confirmed a merge: the merge API itself, or a PR state re-read after an unclear reply. */
export type MergeConfirmedBy = "api" | "state_check";

export interface GitHubActionResponse {
  ok: boolean;
  ghAvailable: boolean;
  error?: string | undefined;
  /** Raw gh output behind `error`, shown collapsed under the human-readable message. */
  errorDetail?: string | undefined;
  branchDeleteStatus?: BranchDeleteStatus | undefined;
  branchDeleteMessage?: string | undefined;
  confirmedBy?: MergeConfirmedBy | undefined;
}

export function parseGitHubActionResponse(data: Record<string, unknown> | null): GitHubActionResponse {
  if (!data) return { ok: false, ghAvailable: false, error: "通信に失敗しました" };
  const ghAvailable = data["ghAvailable"] !== false;
  if (data["status"] === "ok") {
    const branchDeleteStatus = parseBranchDeleteStatus(data["branchDeleteStatus"]);
    const branchDeleteMessage = trimmedString(data["branchDeleteMessage"]);
    const confirmedBy =
      data["confirmedBy"] === "api" || data["confirmedBy"] === "state_check"
        ? data["confirmedBy"]
        : undefined;
    return {
      ok: true,
      ghAvailable,
      ...(branchDeleteStatus ? { branchDeleteStatus } : {}),
      ...(branchDeleteMessage ? { branchDeleteMessage } : {}),
      ...(confirmedBy ? { confirmedBy } : {}),
    };
  }
  const err = trimmedString(data["error"]) ?? "操作に失敗しました";
  const errorDetail = trimmedString(data["errorDetail"]);
  return { ok: false, ghAvailable, error: err, ...(errorDetail ? { errorDetail } : {}) };
}

export function parseImageUrlMap(raw: unknown): Record<string, string> | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const out: Record<string, string> = {};
  let count = 0;
  for (const [k, v] of Object.entries(raw)) {
    if (typeof v === "string" && (v.startsWith("https://") || v.startsWith("http://"))) {
      out[k] = v;
      count++;
    }
  }
  return count > 0 ? out : undefined;
}

export function parseGitHubIssueDetailResponse(
  data: Record<string, unknown> | null
): ParsedIssueDetailResponse {
  if (!data) return { ghAvailable: false, status: "error", issue: null };
  const ghAvailable = data["ghAvailable"] === true;
  const status = asString(data["status"], "ok");
  const note = typeof data["note"] === "string" ? data["note"] : undefined;
  const error = typeof data["error"] === "string" ? data["error"] : undefined;
  const rawIssue = data["issue"];
  if (!isJsonRecord(rawIssue)) {
    return { ghAvailable, status, issue: null, note, error };
  }
  const num = asNumber(rawIssue["number"], 0);
  if (!Number.isFinite(num) || num <= 0) {
    return { ghAvailable, status, issue: null, note, error };
  }
  const assignees = Array.isArray(rawIssue["assignees"])
    ? rawIssue["assignees"].filter((item): item is string => typeof item === "string")
    : [];
  const comments = parseIssueComments(rawIssue["comments"]);
  const imageUrlMap = parseImageUrlMap(data["imageUrlMap"] ?? rawIssue["imageUrlMap"]);
  const issue: GitHubIssueDetail = {
    id: asString(rawIssue["id"], `gh-issue-${num}`),
    number: num,
    code: asString(rawIssue["code"], `#${num}`),
    title: asString(rawIssue["title"], `Issue #${num}`),
    body: asString(rawIssue["body"], ""),
    state: asString(rawIssue["state"], "OPEN"),
    ...(typeof rawIssue["stateReason"] === "string" && rawIssue["stateReason"]
      ? { stateReason: rawIssue["stateReason"] }
      : {}),
    url: asString(rawIssue["url"], ""),
    branch: asString(rawIssue["branch"], `feat/issue-${num}`),
    author: asString(rawIssue["author"], ""),
    assignees,
    labels: parseLabelDetails(rawIssue["labels"]),
    milestone: parseGitHubMilestone(rawIssue["milestone"]),
    projectItems: parseGitHubProjectItems(rawIssue["projectItems"]),
    createdAt: asString(rawIssue["createdAt"], ""),
    updatedAt: asString(rawIssue["updatedAt"], ""),
    comments,
    commentsCount: asNumber(rawIssue["commentsCount"], comments.length),
    ...(imageUrlMap ? { imageUrlMap } : {}),
  };
  return { ghAvailable, status, issue, note, error };
}

export function formatClosedIssueStateLabel(state?: string, stateReason?: string): string {
  if ((state ?? "").toUpperCase() !== "CLOSED") return "Open";
  switch ((stateReason ?? "").toUpperCase()) {
    case "COMPLETED":
      return "Closed（完了）";
    case "NOT_PLANNED":
      return "Closed（対象外）";
    case "DUPLICATE":
      return "Closed（重複）";
    default:
      return "Closed";
  }
}

export interface LinkedIssueLocations {
  /** `linked` は Issue / PR の番号で実際に紐付いているもの。false はブランチやコードの一致だけ。 */
  epicMatches: Array<{
    epicId: string;
    epicName: string;
    itemId: string;
    itemTitle: string;
    linked: boolean;
  }>;
  quickMatches: Array<{ quickId: string; title: string; linked: boolean }>;
}

export function findLinkedIssueLocations(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  issueNumber: number
): LinkedIssueLocations {
  if (!Number.isFinite(issueNumber) || issueNumber <= 0) {
    return { epicMatches: [], quickMatches: [] };
  }
  const targetId = `gh-issue-${issueNumber}`;
  const targetCode = `#${issueNumber}`;
  const epicMatches: LinkedIssueLocations["epicMatches"] = epics.flatMap((ep) =>
    ep.items
      .filter(
        (it) =>
          resolveLinkedIssues(it).some((i) => i.number === issueNumber) ||
          it.id === targetId ||
          it.prOrIssueCode === targetCode
      )
      .map((it) => ({
        epicId: ep.id,
        epicName: ep.name,
        itemId: it.id,
        itemTitle: it.title,
        linked: resolveLinkedIssues(it).some((i) => i.number === issueNumber),
      }))
  );
  const quickMatches = quickSessions
    .filter(
      (qs) => resolveLinkedIssues(qs).some((i) => i.number === issueNumber) || qs.id === targetId
    )
    .map((qs) => ({
      quickId: qs.id,
      title: qs.title,
      linked: resolveLinkedIssues(qs).some((i) => i.number === issueNumber),
    }));
  return { epicMatches, quickMatches };
}

export type SessionLinkTarget =
  | { kind: "epic_sub_item"; epicId: string; itemId: string }
  | { kind: "quick"; quickId: string };

export interface LinkIssueToSessionResult {
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  duplicateWarning?: string | undefined;
}

function hasOtherSessionUsingIssue(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  target: SessionLinkTarget,
  issueNumber: number
): boolean {
  const locs = findLinkedIssueLocations(epics, quickSessions, issueNumber);
  const otherEpic = locs.epicMatches.some(
    (m) => target.kind !== "epic_sub_item" || m.itemId !== target.itemId
  );
  const otherQuick = locs.quickMatches.some(
    (q) => target.kind !== "quick" || q.quickId !== target.quickId
  );
  return otherEpic || otherQuick;
}

function applyIssueLink<T extends SessionLinkFields & { prOrIssueCode?: string | undefined }>(
  session: T,
  issue: LinkedGitHubIssue
): T {
  const hadIssue = resolveLinkedIssues(session).length > 0;
  const linked = withLinkedIssue(session, toLinkedIssueInfo(issue));
  return hadIssue ? linked : { ...linked, prOrIssueCode: issue.code || `#${issue.number}` };
}

export function linkIssueToSession(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  target: SessionLinkTarget,
  issue: LinkedGitHubIssue
): LinkIssueToSessionResult {
  const duplicate = hasOtherSessionUsingIssue(epics, quickSessions, target, issue.number);
  const nextEpics =
    target.kind === "epic_sub_item"
      ? epics.map((ep) =>
          ep.id !== target.epicId
            ? ep
            : {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === target.itemId ? applyIssueLink(it, issue) : it
                ),
              }
        )
      : epics;
  const nextQuicks =
    target.kind === "quick"
      ? quickSessions.map((qs) => (qs.id === target.quickId ? applyIssueLink(qs, issue) : qs))
      : quickSessions;
  return {
    epics: nextEpics,
    quickSessions: nextQuicks,
    ...(duplicate
      ? { duplicateWarning: `Issue #${issue.number} はすでに他のセッションに紐づいています` }
      : {}),
  };
}

export function unlinkIssueFromSession(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  target: SessionLinkTarget,
  issueNumber?: number
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[] } {
  const nextEpics =
    target.kind === "epic_sub_item"
      ? epics.map((ep) =>
          ep.id !== target.epicId
            ? ep
            : {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === target.itemId ? withoutLinkedIssue(it, issueNumber) : it
                ),
              }
        )
      : epics;
  const nextQuicks =
    target.kind === "quick"
      ? quickSessions.map((qs) =>
          qs.id === target.quickId ? withoutLinkedIssue(qs, issueNumber) : qs
        )
      : quickSessions;
  return { epics: nextEpics, quickSessions: nextQuicks };
}
