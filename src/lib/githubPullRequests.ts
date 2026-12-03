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
  LinkedPrInfo,
  QuickStandaloneSession,
} from "../types/kanban";
import {
  parseGitHubMilestone,
  parseGitHubProjectItems,
  parseImageUrlMap,
  type LinkedIssueLocations,
  type SessionLinkTarget,
} from "./githubIssues";
import type { SyncedIssueItem } from "./harnessHelpers";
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
    for (const it of ep.items) addBranch(it.worktreeBranch);
  }
  for (const qs of quickSessions) addBranch(qs.worktreeBranch);
  return [...branches];
}

function parseClosingIssuesArray(raw: unknown): number[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((n): n is number => typeof n === "number" && Number.isFinite(n) && n > 0);
}

export function parsePrsByBranchResponse(
  raw: unknown
): Record<string, SyncedPrByBranchEntry> {
  if (!isJsonRecord(raw)) return {};
  const out: Record<string, SyncedPrByBranchEntry> = {};
  for (const [branch, val] of Object.entries(raw)) {
    if (!isJsonRecord(val)) continue;
    const num = asNumber(val["number"], 0);
    if (!Number.isFinite(num) || num <= 0) continue;
    out[branch] = {
      number: num,
      title: asString(val["title"], ""),
      url: asString(val["url"], ""),
      state: asString(val["state"], "OPEN"),
      isDraft: val["isDraft"] === true,
      reviewDecision: asString(val["reviewDecision"], ""),
      closingIssues: parseClosingIssuesArray(val["closingIssues"]),
    };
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

function resolveClosingIssuePatch(
  existingIssueNumber: number | undefined,
  pr: SyncedPrByBranchEntry,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): {
  issueNumber?: number | undefined;
  issueBody?: string | undefined;
  issueUrl?: string | undefined;
  issueLabels?: string[] | undefined;
  issueState?: string | undefined;
} {
  if (existingIssueNumber && existingIssueNumber > 0) return {};
  const firstNum = pr.closingIssues[0];
  if (!firstNum) return {};
  const synced = syncedIssuesByNumber.get(firstNum);
  return {
    issueNumber: firstNum,
    ...(synced?.body !== undefined ? { issueBody: synced.body } : {}),
    ...(synced?.url ? { issueUrl: synced.url } : {}),
    ...(synced?.labels ? { issueLabels: synced.labels } : {}),
    ...(synced?.state ? { issueState: synced.state } : {}),
  };
}

export function applyPrSyncToSubItem(
  item: EpicSubItem,
  prsByBranch: Record<string, SyncedPrByBranchEntry>,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): EpicSubItem {
  const pr = item.worktreeBranch ? prsByBranch[item.worktreeBranch] : undefined;
  if (!pr) return item;
  if (item.suppressedAutoPrNumbers?.includes(pr.number)) return item;
  if (item.linkedPr && item.linkedPr.number !== pr.number) return item;
  const isMerged = pr.state.toUpperCase() === "MERGED";
  const issuePatch = resolveClosingIssuePatch(item.issueNumber, pr, syncedIssuesByNumber);
  return {
    ...item,
    linkedPr: toLinkedPrInfo(pr),
    ...issuePatch,
    ...(isMerged
      ? {
          stage: "done" as const,
          health: "merged_unreleased" as const,
        }
      : {}),
  };
}

export function applyPrSyncToQuickSession(
  qs: QuickStandaloneSession,
  prsByBranch: Record<string, SyncedPrByBranchEntry>,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): QuickStandaloneSession {
  const pr = qs.worktreeBranch ? prsByBranch[qs.worktreeBranch] : undefined;
  if (!pr) return qs;
  if (qs.suppressedAutoPrNumbers?.includes(pr.number)) return qs;
  if (qs.linkedPr && qs.linkedPr.number !== pr.number) return qs;
  const isMerged = pr.state.toUpperCase() === "MERGED";
  const issuePatch = resolveClosingIssuePatch(qs.issueNumber, pr, syncedIssuesByNumber);
  return {
    ...qs,
    linkedPr: toLinkedPrInfo(pr),
    ...issuePatch,
    ...(isMerged
      ? {
          stage: "done" as const,
          status: qs.status === "running" ? qs.status : ("done" as const),
        }
      : {}),
  };
}

function matchChangePrEntry(
  chg: ChangePrItem,
  items: EpicSubItem[],
  prsByBranch: Record<string, SyncedPrByBranchEntry>
): SyncedPrByBranchEntry | undefined {
  if (chg.sessionId) {
    const linked = items.find((it) => it.id === chg.sessionId);
    if (linked?.worktreeBranch && prsByBranch[linked.worktreeBranch]) {
      return prsByBranch[linked.worktreeBranch];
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
  prsByBranch: Record<string, SyncedPrByBranchEntry>,
  syncedIssuesByNumber: Map<number, SyncedIssueItem>
): EpicGroup {
  if (Object.keys(prsByBranch).length === 0) return ep;
  const items = ep.items.map((it) => applyPrSyncToSubItem(it, prsByBranch, syncedIssuesByNumber));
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
  for (const item of epic.items) {
    if (item.issueNumber && item.issueNumber > 0) {
      summary.issueCount += 1;
      if (item.issueState?.toUpperCase() === "CLOSED") {
        summary.issueClosedCount += 1;
      } else {
        summary.issueOpenCount += 1;
      }
    }
    if (item.linkedPr) {
      summary.prCount += 1;
      const st = item.linkedPr.state.toUpperCase();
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
  const epicMatches: LinkedIssueLocations["epicMatches"] = [];
  for (const ep of epics) {
    const matched = ep.items.find(
      (it) =>
        it.linkedPr?.number === prNumber ||
        (headRefName && it.worktreeBranch === headRefName)
    );
    if (matched) {
      epicMatches.push({
        epicId: ep.id,
        epicName: ep.name,
        itemId: matched.id,
        itemTitle: matched.title,
      });
    }
  }
  const quickMatches = quickSessions
    .filter(
      (qs) =>
        qs.linkedPr?.number === prNumber ||
        (headRefName && qs.worktreeBranch === headRefName)
    )
    .map((qs) => ({ quickId: qs.id, title: qs.title }));
  return { epicMatches, quickMatches };
}

export interface SessionPrLinkCandidate {
  target: SessionLinkTarget;
  label: string;
  branch: string;
  branchMatches: boolean;
}

export function collectPrLinkCandidates(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  headRefName: string
): SessionPrLinkCandidate[] {
  const list: SessionPrLinkCandidate[] = [];
  for (const ep of epics) {
    for (const it of ep.items) {
      list.push({
        target: { kind: "epic_sub_item", epicId: ep.id, itemId: it.id },
        label: `${ep.name} / ${it.title}`,
        branch: it.worktreeBranch,
        branchMatches: Boolean(headRefName && it.worktreeBranch === headRefName),
      });
    }
  }
  for (const qs of quickSessions) {
    list.push({
      target: { kind: "quick", quickId: qs.id },
      label: `Quick / ${qs.title}`,
      branch: qs.worktreeBranch,
      branchMatches: Boolean(headRefName && qs.worktreeBranch === headRefName),
    });
  }
  return list.sort((a, b) => Number(b.branchMatches) - Number(a.branchMatches));
}

function addSuppressedPrNumber(
  existing: number[] | undefined,
  prNumber: number | undefined
): number[] | undefined {
  if (!prNumber || prNumber <= 0) return existing;
  const set = new Set(existing ?? []);
  set.add(prNumber);
  return [...set];
}

function removeSuppressedPrNumber(
  existing: number[] | undefined,
  prNumber: number
): number[] | undefined {
  if (!existing || existing.length === 0) return undefined;
  const next = existing.filter((n) => n !== prNumber);
  return next.length > 0 ? next : undefined;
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
  const isMerged = pr.state.toUpperCase() === "MERGED";
  const nextEpics =
    target.kind === "epic_sub_item"
      ? epics.map((ep) =>
          ep.id !== target.epicId
            ? ep
            : {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === target.itemId
                    ? {
                        ...it,
                        linkedPr,
                        suppressedAutoPrNumbers: removeSuppressedPrNumber(
                          it.suppressedAutoPrNumbers,
                          pr.number
                        ),
                        ...(isMerged ? { stage: "done" as const, health: "merged_unreleased" as const } : {}),
                      }
                    : it
                ),
              }
        )
      : epics;
  const nextQuicks =
    target.kind === "quick"
      ? quickSessions.map((qs) =>
          qs.id === target.quickId
            ? {
                ...qs,
                linkedPr,
                suppressedAutoPrNumbers: removeSuppressedPrNumber(
                  qs.suppressedAutoPrNumbers,
                  pr.number
                ),
                ...(isMerged ? { stage: "done" as const } : {}),
              }
            : qs
        )
      : quickSessions;
  return { epics: nextEpics, quickSessions: nextQuicks };
}

export function unlinkPrFromSession(
  epics: EpicGroup[],
  quickSessions: QuickStandaloneSession[],
  target: SessionLinkTarget
): { epics: EpicGroup[]; quickSessions: QuickStandaloneSession[] } {
  const nextEpics =
    target.kind === "epic_sub_item"
      ? epics.map((ep) =>
          ep.id !== target.epicId
            ? ep
            : {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === target.itemId
                    ? {
                        ...it,
                        linkedPr: undefined,
                        suppressedAutoPrNumbers: addSuppressedPrNumber(
                          it.suppressedAutoPrNumbers,
                          it.linkedPr?.number
                        ),
                      }
                    : it
                ),
              }
        )
      : epics;
  const nextQuicks =
    target.kind === "quick"
      ? quickSessions.map((qs) =>
          qs.id === target.quickId
            ? {
                ...qs,
                linkedPr: undefined,
                suppressedAutoPrNumbers: addSuppressedPrNumber(
                  qs.suppressedAutoPrNumbers,
                  qs.linkedPr?.number
                ),
              }
            : qs
        )
      : quickSessions;
  return { epics: nextEpics, quickSessions: nextQuicks };
}
