import type {
  ChangePrItem,
  EpicGroup,
  EpicSubItem,
  GitHubIssueComment,
  GitHubIssueLabelDetail,
  GitHubPrCheck,
  GitHubPrCommit,
  GitHubPrDetail,
  GitHubPrFile,
  GitHubPrReview,
  GitHubPrSummaryItem,
  LinkedIssueInfo,
  LinkedPrInfo,
  QuickStandaloneSession,
  WorktreeMode,
} from "../types/kanban";
import {
  parseGitHubMilestone,
  parseGitHubProjectItems,
  parseImageUrlMap,
  type LinkedIssueLocations,
  type SessionLinkTarget,
} from "./githubIssues";
import type { SyncedIssueItem } from "./harnessHelpers";
import {
  resolveLinkedIssues,
  resolveLinkedPrs,
  withAutoLinkedIssue,
  withAutoLinkedPr,
  withLinkedPr,
  withoutLinkedPr,
  type SessionLinkFields,
} from "./sessionLinks";
import { settleEpicItemOnLinkedWork, settleQuickOnLinkedWork } from "./sessionStatus";
import { asNumber, asString, isJsonRecord } from "./workspaceGuards";

export interface SyncedPrByBranchEntry {
  number: number;
  title: string;
  url: string;
  state: string;
  isDraft: boolean;
  reviewDecision: string;
  closingIssues: number[];
}

export function resolveSessionCurrentBranch(session: {
  liveBranch?: string | undefined;
  worktreeBranch: string;
}): string {
  return (session.liveBranch ?? "").trim() || session.worktreeBranch.trim();
}

export function collectSessionBranches(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[]
): string[] {
  const branches = new Set<string>();
  const addBranch = (b: string | undefined) => {
    const trimmed = (b ?? "").trim();
    if (trimmed && trimmed !== "main" && trimmed !== "master") {
      branches.add(trimmed);
    }
  };
  for (const ep of epics) {
    for (const it of ep.items) addBranch(resolveSessionCurrentBranch(it));
  }
  for (const qs of quickSessions) addBranch(resolveSessionCurrentBranch(qs));
  return [...branches];
}

function parseClosingIssuesArray(raw: unknown): number[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((n): n is number => typeof n === "number" && Number.isFinite(n) && n > 0);
}

export function parsePrByBranchEntry(val: unknown): SyncedPrByBranchEntry | undefined {
  if (!isJsonRecord(val)) return undefined;
  const num = asNumber(val["number"], 0);
  if (!Number.isFinite(num) || num <= 0) return undefined;
  return {
    number: num,
    title: asString(val["title"], ""),
    url: asString(val["url"], ""),
    state: asString(val["state"], "OPEN"),
    isDraft: val["isDraft"] === true,
    reviewDecision: asString(val["reviewDecision"], ""),
    closingIssues: parseClosingIssuesArray(val["closingIssues"]),
  };
}

export function parsePrsByBranchResponse(
  raw: unknown
): Record<string, SyncedPrByBranchEntry> {
  if (!isJsonRecord(raw)) return {};
  const out: Record<string, SyncedPrByBranchEntry> = {};
  for (const [branch, val] of Object.entries(raw)) {
    const entry = parsePrByBranchEntry(val);
    if (entry) out[branch] = entry;
  }
  return out;
}

function toLinkedPrInfo(entry: SyncedPrByBranchEntry): LinkedPrInfo {
  return {
    number: entry.number,
    url: entry.url,
    state: entry.state,
    isDraft: entry.isDraft,
    ...(entry.reviewDecision ? { reviewDecision: entry.reviewDecision } : {}),
  };
}

/** 同期で得た PR 情報。ブランチごとの代表 PR、全 PR、worktree が過去に乗っていたブランチ。 */
export interface PrSyncContext {
  kind: "pr-sync-context";
  prsByBranch: Record<string, SyncedPrByBranchEntry>;
  prsByBranchAll: Record<string, SyncedPrByBranchEntry[]>;
  worktreeBranchHistory: Record<string, string[]>;
}

export type PrSyncInput = PrSyncContext | Record<string, SyncedPrByBranchEntry>;

export function parsePrsByBranchAllResponse(
  raw: unknown
): Record<string, SyncedPrByBranchEntry[]> {
  if (!isJsonRecord(raw)) return {};
  const out: Record<string, SyncedPrByBranchEntry[]> = {};
  for (const [branch, list] of Object.entries(raw)) {
    if (!Array.isArray(list)) continue;
    const entries = list.flatMap((v) => parsePrByBranchEntry(v) ?? []);
    if (entries.length > 0) out[branch] = entries;
  }
  return out;
}

export function parseWorktreeBranchHistory(raw: unknown): Record<string, string[]> {
  if (!isJsonRecord(raw)) return {};
  const out: Record<string, string[]> = {};
  for (const [path, list] of Object.entries(raw)) {
    if (!Array.isArray(list)) continue;
    const branches = list.filter((b): b is string => typeof b === "string" && b.trim() !== "");
    if (branches.length > 0) out[path] = branches;
  }
  return out;
}

export function buildPrSyncContext(data: Record<string, unknown>): PrSyncContext {
  return {
    kind: "pr-sync-context",
    prsByBranch: parsePrsByBranchResponse(data["prsByBranch"]),
    prsByBranchAll: parsePrsByBranchAllResponse(data["prsByBranchAll"]),
    worktreeBranchHistory: parseWorktreeBranchHistory(data["worktreeBranchHistory"]),
  };
}

function isPrSyncContext(input: PrSyncInput): input is PrSyncContext {
  return "kind" in input && input.kind === "pr-sync-context";
}

export function toPrSyncContext(input: PrSyncInput): PrSyncContext {
  if (isPrSyncContext(input)) return input;
  return { kind: "pr-sync-context", prsByBranch: input, prsByBranchAll: {}, worktreeBranchHistory: {} };
}

type SyncableSession = SessionLinkFields & {
  liveBranch?: string | undefined;
  worktreeBranch: string;
  worktreePath?: string | undefined;
  worktreeMode?: WorktreeMode | undefined;
};

const DEFAULT_BRANCHES = new Set(["main", "master"]);

function usesDedicatedWorktree(session: SyncableSession): boolean {
  return Boolean(session.worktreePath) && session.worktreeMode !== "current_branch";
}

/** 今のブランチと、専用 worktree が過去に乗っていたブランチ（既定のブランチは除く）。 */
export function resolveSessionSyncBranches(
  session: SyncableSession,
  worktreeBranchHistory: Record<string, string[]> = {}
): string[] {
  const out: string[] = [];
  const add = (b: string | undefined) => {
    const trimmed = (b ?? "").trim();
    if (trimmed && !DEFAULT_BRANCHES.has(trimmed) && !out.includes(trimmed)) out.push(trimmed);
  };
  add(resolveSessionCurrentBranch(session));
  if (usesDedicatedWorktree(session) && session.worktreePath) {
    for (const b of worktreeBranchHistory[session.worktreePath] ?? []) add(b);
  }
  return out;
}

export function collectSessionWorktreePaths(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[]
): string[] {
  const paths = new Set<string>();
  const add = (s: SyncableSession) => {
    if (usesDedicatedWorktree(s) && s.worktreePath) paths.add(s.worktreePath);
  };
  for (const ep of epics) for (const it of ep.items) add(it);
  for (const qs of quickSessions) add(qs);
  return [...paths];
}

function resolveSessionSyncedPrs(
  session: SyncableSession,
  ctx: PrSyncContext
): SyncedPrByBranchEntry[] {
  const byNumber = new Map<number, SyncedPrByBranchEntry>();
  for (const branch of resolveSessionSyncBranches(session, ctx.worktreeBranchHistory)) {
    const all = ctx.prsByBranchAll[branch] ?? [];
    const single = ctx.prsByBranch[branch];
    const entries = all.length > 0 ? all : single ? [single] : [];
    for (const e of entries) byNumber.set(e.number, e);
  }
  return [...byNumber.values()];
}

function closingIssueUrl(prUrl: string, issueNumber: number): string {
  return prUrl.replace(/\/pull\/\d+.*$/, `/issues/${issueNumber}`);
}

function toClosingLinkedIssue(
  prUrl: string,
  issueNumber: number,
  synced: SyncedIssueItem | undefined
): LinkedIssueInfo {
  return {
    number: issueNumber,
    url: synced?.url || closingIssueUrl(prUrl, issueNumber),
    state: synced?.state ?? "OPEN",
    ...(synced?.body !== undefined ? { body: synced.body } : {}),
    ...(synced?.labels ? { labels: synced.labels } : {}),
  };
}

/** 付け足すだけで、自動では外さない。抑止リストの番号は加えない。紐付け済みの PR は状態を更新する。 */
function applyAutoLinksToSession<T extends SyncableSession>(
  session: T,
  ctx: PrSyncContext,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): T {
  let next = session;
  for (const entry of resolveSessionSyncedPrs(session, ctx)) {
    const before = next;
    next = withAutoLinkedPr(next, toLinkedPrInfo(entry));
    if (next === before) continue;
    for (const issueNumber of entry.closingIssues) {
      next = withAutoLinkedIssue(
        next,
        toClosingLinkedIssue(entry.url, issueNumber, syncedIssuesByNumber.get(issueNumber))
      );
    }
  }
  return next;
}

function hasPrLinkChanged(a: SessionLinkFields, b: SessionLinkFields): boolean {
  return a !== b;
}

export function applyPrSyncToSubItem(
  item: EpicSubItem,
  prSync: PrSyncInput,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): EpicSubItem {
  const patched = applyAutoLinksToSession(item, toPrSyncContext(prSync), syncedIssuesByNumber);
  if (!hasPrLinkChanged(item, patched)) return item;
  return settleEpicItemOnLinkedWork(patched);
}

export function applyPrSyncToQuickSession(
  qs: QuickStandaloneSession,
  prSync: PrSyncInput,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): QuickStandaloneSession {
  const patched = applyAutoLinksToSession(qs, toPrSyncContext(prSync), syncedIssuesByNumber);
  if (!hasPrLinkChanged(qs, patched)) return qs;
  return settleQuickOnLinkedWork(patched);
}

function matchChangePrEntry(
  chg: ChangePrItem,
  items: EpicSubItem[],
  prsByBranch: Record<string, SyncedPrByBranchEntry>
): SyncedPrByBranchEntry | undefined {
  if (chg.sessionId) {
    const linked = items.find((it) => it.id === chg.sessionId);
    const branch = linked ? resolveSessionCurrentBranch(linked) : "";
    if (branch && prsByBranch[branch]) {
      return prsByBranch[branch];
    }
  }
  for (const [branch, entry] of Object.entries(prsByBranch)) {
    if (chg.prNumber === entry.number || chg.repoAndPr.includes(`(${branch})`)) {
      return entry;
    }
  }
  return undefined;
}

export function applyPrSyncToEpic(
  ep: EpicGroup,
  prSync: PrSyncInput,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): EpicGroup {
  const ctx = toPrSyncContext(prSync);
  const prsByBranch = ctx.prsByBranch;
  if (Object.keys(prsByBranch).length === 0 && Object.keys(ctx.prsByBranchAll).length === 0) {
    return ep;
  }
  const items = ep.items.map((it) => applyPrSyncToSubItem(it, ctx, syncedIssuesByNumber));
  const changes = ep.changes.map((chg) => {
    const matched = matchChangePrEntry(chg, items, prsByBranch);
    if (!matched) return chg;
    const isMerged = matched.state.toUpperCase() === "MERGED";
    return {
      ...chg,
      prNumber: matched.number,
      prUrl: matched.url || chg.prUrl,
      ciStatus: matched.isDraft ? ("draft" as const) : chg.ciStatus,
      ciStatusLabel: isMerged ? "マージ済" : matched.isDraft ? "Draft" : chg.ciStatusLabel,
    };
  });
  return { ...ep, items, changes };
}

export interface EpicGitHubSummary {
  totalSessions: number;
  issueCount: number;
  issueOpenCount: number;
  issueClosedCount: number;
  prCount: number;
  prOpenCount: number;
  prMergedCount: number;
  prClosedCount: number;
}

export function summarizeEpicGitHubLinks(epic: EpicGroup): EpicGitHubSummary {
  const summary: EpicGitHubSummary = {
    totalSessions: epic.items.length,
    issueCount: 0,
    issueOpenCount: 0,
    issueClosedCount: 0,
    prCount: 0,
    prOpenCount: 0,
    prMergedCount: 0,
    prClosedCount: 0,
  };
  const seenIssues = new Set<number>();
  const seenPrs = new Set<number>();
  for (const item of epic.items) {
    for (const issue of resolveLinkedIssues(item)) {
      if (seenIssues.has(issue.number)) continue;
      seenIssues.add(issue.number);
      summary.issueCount += 1;
      if (issue.state.toUpperCase() === "CLOSED") {
        summary.issueClosedCount += 1;
      } else {
        summary.issueOpenCount += 1;
      }
    }
    for (const pr of resolveLinkedPrs(item)) {
      if (seenPrs.has(pr.number)) continue;
      seenPrs.add(pr.number);
      summary.prCount += 1;
      const st = pr.state.toUpperCase();
      if (st === "MERGED") {
        summary.prMergedCount += 1;
      } else if (st === "CLOSED") {
        summary.prClosedCount += 1;
      } else {
        summary.prOpenCount += 1;
      }
    }
  }
  return summary;
}

function parsePrLabels(raw: unknown): GitHubIssueLabelDetail[] {
  if (!Array.isArray(raw)) return [];
  const out: GitHubIssueLabelDetail[] = [];
  for (const l of raw) {
    if (isJsonRecord(l) && typeof l["name"] === "string") {
      out.push({ name: l["name"], color: asString(l["color"], "") });
    }
  }
  return out;
}

export function parseGitHubPrListResponse(
  data: Record<string, unknown> | null
): { ghAvailable: boolean; prs: GitHubPrSummaryItem[]; note?: string | undefined } {
  if (!data) return { ghAvailable: false, prs: [] };
  const ghAvailable = data["ghAvailable"] === true;
  const note = typeof data["note"] === "string" ? data["note"] : undefined;
  const rawList = Array.isArray(data["prs"]) ? data["prs"] : [];
  const prs: GitHubPrSummaryItem[] = [];
  for (const item of rawList) {
    if (!isJsonRecord(item)) continue;
    const num = asNumber(item["number"], 0);
    if (!Number.isFinite(num) || num <= 0) continue;
    const head = asString(item["headRefName"], asString(item["branch"], ""));
    prs.push({
      id: asString(item["id"], `gh-pr-${num}`),
      number: num,
      code: asString(item["code"], `#${num}`),
      title: asString(item["title"], `PR #${num}`),
      state: asString(item["state"], "OPEN"),
      branch: head,
      headRefName: head,
      baseRefName: asString(item["baseRefName"], "main"),
      author: asString(item["author"], ""),
      assignees: parseAssigneesList(item["assignees"]),
      labels: parsePrLabels(item["labels"]),
      isDraft: item["isDraft"] === true,
      reviewDecision: asString(item["reviewDecision"], ""),
      updatedAt: asString(item["updatedAt"], ""),
      url: asString(item["url"], ""),
      additions: asNumber(item["additions"], 0),
      deletions: asNumber(item["deletions"], 0),
      closingIssues: parseClosingIssuesArray(item["closingIssues"]),
    });
  }
  return { ghAvailable, prs, note };
}

function parsePrChecksList(raw: unknown): GitHubPrCheck[] {
  if (!Array.isArray(raw)) return [];
  const out: GitHubPrCheck[] = [];
  for (const c of raw) {
    if (!isJsonRecord(c)) continue;
    out.push({
      name: asString(c["name"], "check"),
      status: asString(c["status"], ""),
      conclusion: asString(c["conclusion"], ""),
      detailsUrl: asString(c["detailsUrl"], ""),
    });
  }
  return out;
}

function parsePrCommentsList(raw: unknown): GitHubIssueComment[] {
  if (!Array.isArray(raw)) return [];
  const out: GitHubIssueComment[] = [];
  for (const c of raw) {
    if (!isJsonRecord(c)) continue;
    out.push({
      id: asString(c["id"], `c-${out.length}`),
      author: asString(c["author"], ""),
      body: asString(c["body"], ""),
      createdAt: asString(c["createdAt"], ""),
    });
  }
  return out;
}

function parsePrReviewsList(raw: unknown): GitHubPrReview[] {
  if (!Array.isArray(raw)) return [];
  const out: GitHubPrReview[] = [];
  for (const r of raw) {
    if (!isJsonRecord(r)) continue;
    out.push({
      author: asString(r["author"], ""),
      body: asString(r["body"], ""),
      state: asString(r["state"], ""),
      submittedAt: asString(r["submittedAt"], ""),
    });
  }
  return out;
}

function parseAssigneesList(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((item): item is string => typeof item === "string" && item.length > 0);
}

function parsePrCommitsList(raw: unknown): GitHubPrCommit[] {
  if (!Array.isArray(raw)) return [];
  const out: GitHubPrCommit[] = [];
  for (const c of raw) {
    if (!isJsonRecord(c)) continue;
    const oid = asString(c["oid"], "");
    if (!oid) continue;
    out.push({
      oid,
      messageHeadline: asString(c["messageHeadline"], ""),
      author: asString(c["author"], ""),
      committedDate: asString(c["committedDate"], ""),
    });
  }
  return out;
}

function parsePrFilesList(raw: unknown): GitHubPrFile[] {
  if (!Array.isArray(raw)) return [];
  const out: GitHubPrFile[] = [];
  for (const f of raw) {
    if (!isJsonRecord(f) || typeof f["path"] !== "string") continue;
    out.push({
      path: f["path"],
      additions: asNumber(f["additions"], 0),
      deletions: asNumber(f["deletions"], 0),
    });
  }
  return out;
}

export function parseGitHubPrDetailResponse(
  data: Record<string, unknown> | null
): {
  ghAvailable: boolean;
  status: string;
  pr: GitHubPrDetail | null;
  note?: string | undefined;
  error?: string | undefined;
} {
  if (!data) return { ghAvailable: false, status: "error", pr: null };
  const ghAvailable = data["ghAvailable"] === true;
  const status = asString(data["status"], "ok");
  const note = typeof data["note"] === "string" ? data["note"] : undefined;
  const error = typeof data["error"] === "string" ? data["error"] : undefined;
  const rawPr = data["pr"];
  if (!isJsonRecord(rawPr)) return { ghAvailable, status, pr: null, note, error };
  const num = asNumber(rawPr["number"], 0);
  if (!Number.isFinite(num) || num <= 0) return { ghAvailable, status, pr: null, note, error };
  const head = asString(rawPr["headRefName"], asString(rawPr["branch"], ""));
  const imageUrlMap = parseImageUrlMap(data["imageUrlMap"] ?? rawPr["imageUrlMap"]);
  return {
    ghAvailable,
    status,
    note,
    error,
    pr: {
      id: asString(rawPr["id"], `gh-pr-${num}`),
      number: num,
      code: asString(rawPr["code"], `#${num}`),
      title: asString(rawPr["title"], `PR #${num}`),
      body: asString(rawPr["body"], ""),
      state: asString(rawPr["state"], "OPEN"),
      url: asString(rawPr["url"], ""),
      branch: head,
      headRefName: head,
      baseRefName: asString(rawPr["baseRefName"], "main"),
      author: asString(rawPr["author"], ""),
      assignees: parseAssigneesList(rawPr["assignees"]),
      labels: parsePrLabels(rawPr["labels"]),
      isDraft: rawPr["isDraft"] === true,
      ...(typeof rawPr["isCrossRepository"] === "boolean"
        ? { isCrossRepository: rawPr["isCrossRepository"] }
        : {}),
      reviewDecision: asString(rawPr["reviewDecision"], ""),
      reviewRequests: parseAssigneesList(rawPr["reviewRequests"]),
      milestone: parseGitHubMilestone(rawPr["milestone"]),
      projectItems: parseGitHubProjectItems(rawPr["projectItems"]),
      mergeable: asString(rawPr["mergeable"], "UNKNOWN"),
      createdAt: asString(rawPr["createdAt"], ""),
      updatedAt: asString(rawPr["updatedAt"], ""),
      mergedAt: asString(rawPr["mergedAt"], ""),
      closingIssues: parseClosingIssuesArray(rawPr["closingIssues"]),
      checks: parsePrChecksList(rawPr["checks"]),
      comments: parsePrCommentsList(rawPr["comments"]),
      reviews: parsePrReviewsList(rawPr["reviews"]),
      files: parsePrFilesList(rawPr["files"]),
      commits: parsePrCommitsList(rawPr["commits"]),
      ...(imageUrlMap ? { imageUrlMap } : {}),
    },
  };
}

export interface ParsedGitHubPrDiffResponse {
  ghAvailable: boolean;
  diff: string;
  truncated: boolean;
  error?: string | undefined;
}

export function parseGitHubPrDiffResponse(
  data: Record<string, unknown> | null
): ParsedGitHubPrDiffResponse {
  if (!data) {
    return { ghAvailable: false, diff: "", truncated: false, error: "PR 差分の取得に失敗しました" };
  }
  const ghAvailable = data["ghAvailable"] === true;
  const diff = typeof data["diff"] === "string" ? data["diff"] : "";
  const truncated = data["truncated"] === true;
  const rawError = typeof data["error"] === "string" ? data["error"].trim() : "";
  const error =
    data["status"] === "error" || rawError.length > 0
      ? rawError || "PR 差分の取得に失敗しました"
      : undefined;
  return { ghAvailable, diff, truncated, error };
}

function matchesDiffSectionPath(section: string, filePath: string): boolean {
  const firstNewline = section.indexOf("\n");
  const header = firstNewline >= 0 ? section.slice(0, firstNewline) : section;
  if (header.endsWith(` b/${filePath}`) || header.endsWith(` b/"${filePath}"`)) {
    return true;
  }
  return (
    section.includes(`\n+++ b/${filePath}\n`) ||
    section.includes(`\n+++ b/"${filePath}"\n`)
  );
}

export function extractFileDiffFromUnifiedDiff(unifiedDiff: string, filePath: string): string {
  if (!unifiedDiff || !filePath) return "";
  const sections = unifiedDiff.split(/(?=^diff --git )/m);
  for (const section of sections) {
    if (!section.startsWith("diff --git ")) continue;
    if (matchesDiffSectionPath(section, filePath)) {
      return section;
    }
  }
  return "";
}

export function filterReviewerCandidates(
  assignees: string[],
  prAuthor?: string,
  viewerLogin?: string
): string[] {
  const authorLower = (prAuthor ?? "").trim().toLowerCase();
  const viewerLower = (viewerLogin ?? "").trim().toLowerCase();
  return assignees.filter((login) => {
    const low = login.toLowerCase();
    return low !== authorLower && low !== viewerLower;
  });
}

export function findLinkedPrLocations(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  prNumber: number,
  headRefName?: string
): LinkedIssueLocations {
  const epicMatches: LinkedIssueLocations["epicMatches"] = epics.flatMap((ep) =>
    ep.items
      .filter(
        (it) =>
          resolveLinkedPrs(it).some((p) => p.number === prNumber) ||
          (headRefName &&
            (resolveSessionCurrentBranch(it) === headRefName || it.worktreeBranch === headRefName))
      )
      .map((it) => ({
        epicId: ep.id,
        epicName: ep.name,
        itemId: it.id,
        itemTitle: it.title,
        linked: resolveLinkedPrs(it).some((p) => p.number === prNumber),
      }))
  );
  const quickMatches = quickSessions
    .filter(
      (qs) =>
        resolveLinkedPrs(qs).some((p) => p.number === prNumber) ||
        (headRefName &&
          (resolveSessionCurrentBranch(qs) === headRefName || qs.worktreeBranch === headRefName))
    )
    .map((qs) => ({
      quickId: qs.id,
      title: qs.title,
      linked: resolveLinkedPrs(qs).some((p) => p.number === prNumber),
    }));
  return { epicMatches, quickMatches };
}

export interface SessionPrLinkCandidate {
  target: SessionLinkTarget;
  label: string;
  branch: string;
  branchMatches: boolean;
  /** すでにこの Issue / PR が紐付いている。追加の対象にはしない。 */
  alreadyLinked: boolean;
}

export function collectSessionLinkCandidates(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  opts?: {
    headRefName?: string | undefined;
    issueNumber?: number | undefined;
    prNumber?: number | undefined;
  }
): SessionPrLinkCandidate[] {
  const headRefName = opts?.headRefName;
  const issueNumber = opts?.issueNumber;
  const prNumber = opts?.prNumber;
  const isLinked = (s: SessionLinkFields): boolean =>
    Boolean(
      (issueNumber && resolveLinkedIssues(s).some((i) => i.number === issueNumber)) ||
        (prNumber && resolveLinkedPrs(s).some((p) => p.number === prNumber))
    );
  const isMatch = (branch: string, s: SessionLinkFields): boolean => {
    if (headRefName && branch === headRefName) return true;
    if (
      issueNumber &&
      (resolveLinkedIssues(s).some((i) => i.number === issueNumber) ||
        branch === `feat/issue-${issueNumber}`)
    ) {
      return true;
    }
    return false;
  };
  const list: SessionPrLinkCandidate[] = [];
  for (const ep of epics) {
    for (const it of ep.items) {
      const branch = resolveSessionCurrentBranch(it);
      list.push({
        target: { kind: "epic_sub_item", epicId: ep.id, itemId: it.id },
        label: `${ep.name} / ${it.title}`,
        branch,
        branchMatches: isMatch(branch, it),
        alreadyLinked: isLinked(it),
      });
    }
  }
  for (const qs of quickSessions) {
    const branch = resolveSessionCurrentBranch(qs);
    list.push({
      target: { kind: "quick", quickId: qs.id },
      label: `Quick / ${qs.title}`,
      branch,
      branchMatches: isMatch(branch, qs),
      alreadyLinked: isLinked(qs),
    });
  }
  return list.sort((a, b) => Number(b.branchMatches) - Number(a.branchMatches));
}

export function collectPrLinkCandidates(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  headRefName: string
): SessionPrLinkCandidate[] {
  return collectSessionLinkCandidates(epics, quickSessions, { headRefName });
}

export function linkPrToSession(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  target: SessionLinkTarget,
  pr: Pick<GitHubPrDetail, "number" | "url" | "state" | "isDraft" | "reviewDecision">
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[] } {
  const linkedPr: LinkedPrInfo = {
    number: pr.number,
    url: pr.url,
    state: pr.state,
    isDraft: pr.isDraft,
    ...(pr.reviewDecision ? { reviewDecision: pr.reviewDecision } : {}),
  };
  return mapTargetSession(epics, quickSessions, target, {
    epicItem: (it) => settleEpicItemOnLinkedWork(withLinkedPr(it, linkedPr, "manual")),
    quick: (qs) => settleQuickOnLinkedWork(withLinkedPr(qs, linkedPr, "manual")),
  });
}

/** 手で外す。番号を省略すると主の PR を外す。外した番号は自動紐付けの抑止リストに残る。 */
export function unlinkPrFromSession(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  target: SessionLinkTarget,
  prNumber?: number
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[] } {
  return mapTargetSession(epics, quickSessions, target, {
    epicItem: (it) => withoutLinkedPr(it, prNumber),
    quick: (qs) => withoutLinkedPr(qs, prNumber),
  });
}

function mapTargetSession(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  target: SessionLinkTarget,
  fn: {
    epicItem: (it: EpicSubItem) => EpicSubItem;
    quick: (qs: QuickStandaloneSession) => QuickStandaloneSession;
  }
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[] } {
  const nextEpics =
    target.kind === "epic_sub_item"
      ? epics.map((ep) =>
          ep.id !== target.epicId
            ? ep
            : { ...ep, items: ep.items.map((it) => (it.id === target.itemId ? fn.epicItem(it) : it)) }
        )
      : epics;
  const nextQuicks =
    target.kind === "quick"
      ? quickSessions.map((qs) => (qs.id === target.quickId ? fn.quick(qs) : qs))
      : quickSessions;
  return { epics: nextEpics, quickSessions: nextQuicks };
}

export interface LiveWorktreeEntryLike {
  branch: string;
  path: string;
  additions: number;
  deletions: number;
  modified_files: string[];
  file_stats?: EpicSubItem["fileStats"] | undefined;
  has_conflicts?: boolean | undefined;
}

function findMatchingLiveWorktree<T extends LiveWorktreeEntryLike>(
  liveWorktrees: T[],
  session: { worktreePath?: string | undefined; liveBranch?: string | undefined; worktreeBranch: string }
): T | undefined {
  if (session.worktreePath) {
    const byPath = liveWorktrees.find((w) => w.path === session.worktreePath);
    if (byPath) return byPath;
  }
  const branch = resolveSessionCurrentBranch(session);
  return branch ? liveWorktrees.find((w) => w.branch === branch) : undefined;
}

export function applyLiveWorktreesToQuickSessions(
  quickSessions: QuickStandaloneSession[],
  liveWorktrees: LiveWorktreeEntryLike[]
): QuickStandaloneSession[] {
  return quickSessions.map((qs) => {
    const wt = findMatchingLiveWorktree(liveWorktrees, qs);
    if (!wt) return qs;
    return {
      ...qs,
      liveBranch: wt.branch,
      worktreePath: wt.path,
      additions: wt.additions,
      deletions: wt.deletions,
      modifiedFiles: wt.modified_files,
      fileStats: wt.file_stats ?? qs.fileStats,
    };
  });
}

export function applyLiveWorktreesToEpics(
  epics: EpicGroup[],
  liveWorktrees: LiveWorktreeEntryLike[],
  opts?: { updateConflictHealth?: boolean | undefined }
): EpicGroup[] {
  return epics.map((ep) => ({
    ...ep,
    items: ep.items.map((it) => {
      const wt = findMatchingLiveWorktree(liveWorktrees, it);
      if (!wt) return it;
      return {
        ...it,
        liveBranch: wt.branch,
        worktreePath: wt.path,
        additions: wt.additions,
        deletions: wt.deletions,
        modifiedFiles: wt.modified_files,
        fileStats: wt.file_stats ?? it.fileStats,
        ...(opts?.updateConflictHealth && wt.has_conflicts
          ? { health: "draft_conflict" as const }
          : {}),
      };
    }),
  }));
}

export interface CoalescedAsyncRunner {
  trigger: () => Promise<void>;
  dispose: () => void;
}

export function createCoalescedAsyncRunner(
  fn: () => Promise<void>,
  debounceMs = 120
): CoalescedAsyncRunner {
  const runnerState: {
    timer: ReturnType<typeof setTimeout> | undefined;
    inFlight: Promise<void> | undefined;
    rerunRequested: boolean;
    disposed: boolean;
    pendingWaiters: Array<() => void>;
  } = {
    timer: undefined,
    inFlight: undefined,
    rerunRequested: false,
    disposed: false,
    pendingWaiters: [],
  };

  const isDisposed = () => runnerState.disposed;
  const shouldRerun = () => runnerState.rerunRequested && !runnerState.disposed;

  const flushWaiters = () => {
    const waiters = runnerState.pendingWaiters;
    runnerState.pendingWaiters = [];
    for (const resolve of waiters) resolve();
  };

  const execute = async () => {
    if (isDisposed()) {
      flushWaiters();
      return;
    }
    do {
      runnerState.rerunRequested = false;
      try {
        await fn();
      } catch {
        // Callers handle errors inside fn
      }
    } while (shouldRerun());
    runnerState.inFlight = undefined;
    flushWaiters();
  };

  const trigger = () => {
    if (isDisposed()) return Promise.resolve();
    return new Promise<void>((resolve) => {
      runnerState.pendingWaiters.push(resolve);
      if (runnerState.inFlight) {
        runnerState.rerunRequested = true;
        return;
      }
      if (runnerState.timer !== undefined) {
        clearTimeout(runnerState.timer);
      }
      runnerState.timer = setTimeout(() => {
        runnerState.timer = undefined;
        if (isDisposed()) {
          flushWaiters();
          return;
        }
        runnerState.inFlight = execute();
      }, debounceMs);
    });
  };

  const dispose = () => {
    runnerState.disposed = true;
    if (runnerState.timer !== undefined) {
      clearTimeout(runnerState.timer);
      runnerState.timer = undefined;
    }
    flushWaiters();
  };

  return { trigger, dispose };
}
