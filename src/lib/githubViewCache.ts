import type { GitHubIssueCounts } from "./githubIssues";
import type {
  GitHubIssueDetail,
  GitHubMetadataPayload,
  GitHubPrDetail,
  GitHubPrSummaryItem,
  LinkedGitHubIssue,
} from "../types/kanban";

export const GITHUB_LIST_STALE_MS = 30_000;
export const GITHUB_DETAIL_STALE_MS = 30_000;
export const GITHUB_METADATA_STALE_MS = 120_000;
export const GITHUB_DIFF_STALE_MS = 60_000;

const MAX_CACHE_ENTRIES = 60;

export interface CachedIssuesListEntry {
  issues: LinkedGitHubIssue[];
  counts: GitHubIssueCounts | null;
  ghAvailable: boolean;
  lastUpdatedAt: string | null;
  fetchedAt: number;
}

export interface CachedPrsListEntry {
  prs: GitHubPrSummaryItem[];
  ghAvailable: boolean;
  lastUpdatedAt: string | null;
  fetchedAt: number;
}

export interface CachedIssueDetailEntry {
  issue: GitHubIssueDetail | null;
  ghAvailable: boolean;
  error: string | null;
  fetchedAt: number;
}

export interface CachedPrDetailEntry {
  pr: GitHubPrDetail | null;
  ghAvailable: boolean;
  error: string | null;
  fetchedAt: number;
}

export interface CachedPrDiffEntry {
  prNumber: number;
  diff: string;
  truncated: boolean;
  error?: string | undefined;
  fetchedAt: number;
}

export interface CachedMetadataEntry {
  metadata: GitHubMetadataPayload;
  fetchedAt: number;
}

export interface GitHubHubUiState {
  activeTab: "issues" | "prs";
  issueStateFilter: "open" | "closed" | "all";
  issueLabelInput: string;
  issueSearchInput: string;
  issueSubmittedSearch: string;
  selectedIssueNumber: number | null;
  prStateFilter: "open" | "merged" | "closed" | "all";
  prLabelInput: string;
  prAuthorInput: string;
  selectedPrNumber: number | null;
}

function setBounded<K, V>(map: Map<K, V>, key: K, value: V): void {
  if (map.has(key)) {
    map.delete(key);
  } else if (map.size >= MAX_CACHE_ENTRIES) {
    const oldest = map.keys().next().value;
    if (oldest !== undefined) map.delete(oldest);
  }
  map.set(key, value);
}

function deleteByRepoPrefix<V>(map: Map<string, V>, repoPath: string): void {
  const prefix = `${repoPath}\0`;
  for (const key of map.keys()) {
    if (key.startsWith(prefix)) {
      map.delete(key);
    }
  }
}

const issuesListCache = new Map<string, CachedIssuesListEntry>();
const prsListCache = new Map<string, CachedPrsListEntry>();
const issueDetailCache = new Map<string, CachedIssueDetailEntry>();
const prDetailCache = new Map<string, CachedPrDetailEntry>();
const prDiffCache = new Map<string, CachedPrDiffEntry>();
const metadataCache = new Map<string, CachedMetadataEntry>();
const uiStateCache = new Map<string, GitHubHubUiState>();

export function buildIssuesListCacheKey(params: {
  repoPath: string;
  stateFilter: string;
  labelFilter: string;
  searchQuery: string;
  limit: number;
}): string {
  return [
    params.repoPath,
    params.stateFilter,
    params.labelFilter.trim(),
    params.searchQuery.trim(),
    String(params.limit),
  ].join("\0");
}

export function buildPrsListCacheKey(params: {
  repoPath: string;
  stateFilter: string;
  labelFilter: string;
  authorFilter: string;
  searchQuery: string;
}): string {
  return [
    params.repoPath,
    params.stateFilter,
    params.labelFilter.trim(),
    params.authorFilter.trim(),
    params.searchQuery.trim(),
  ].join("\0");
}

export function buildDetailCacheKey(repoPath: string, number: number): string {
  return `${repoPath}\0${number}`;
}

export function getCachedIssuesList(key: string): CachedIssuesListEntry | undefined {
  return issuesListCache.get(key);
}

export function setCachedIssuesList(key: string, entry: CachedIssuesListEntry): void {
  setBounded(issuesListCache, key, entry);
}

export function getCachedPrsList(key: string): CachedPrsListEntry | undefined {
  return prsListCache.get(key);
}

export function setCachedPrsList(key: string, entry: CachedPrsListEntry): void {
  setBounded(prsListCache, key, entry);
}

export function getCachedIssueDetail(
  repoPath: string,
  number: number
): CachedIssueDetailEntry | undefined {
  return issueDetailCache.get(buildDetailCacheKey(repoPath, number));
}

export function setCachedIssueDetail(
  repoPath: string,
  number: number,
  entry: CachedIssueDetailEntry
): void {
  setBounded(issueDetailCache, buildDetailCacheKey(repoPath, number), entry);
}

export function getCachedPrDetail(
  repoPath: string,
  number: number
): CachedPrDetailEntry | undefined {
  return prDetailCache.get(buildDetailCacheKey(repoPath, number));
}

export function setCachedPrDetail(
  repoPath: string,
  number: number,
  entry: CachedPrDetailEntry
): void {
  setBounded(prDetailCache, buildDetailCacheKey(repoPath, number), entry);
}

export function getCachedPrDiff(
  repoPath: string,
  number: number
): CachedPrDiffEntry | undefined {
  return prDiffCache.get(buildDetailCacheKey(repoPath, number));
}

export function setCachedPrDiff(
  repoPath: string,
  number: number,
  entry: CachedPrDiffEntry
): void {
  setBounded(prDiffCache, buildDetailCacheKey(repoPath, number), entry);
}

export function getCachedMetadata(repoPath: string): CachedMetadataEntry | undefined {
  return metadataCache.get(repoPath);
}

export function setCachedMetadata(repoPath: string, entry: CachedMetadataEntry): void {
  setBounded(metadataCache, repoPath, entry);
}

export function getGitHubHubUiState(repoPath: string): GitHubHubUiState | undefined {
  return uiStateCache.get(repoPath);
}

export function patchGitHubHubUiState(
  repoPath: string,
  patch: Partial<GitHubHubUiState>
): void {
  const prev = uiStateCache.get(repoPath) ?? {
    activeTab: "issues",
    issueStateFilter: "open",
    issueLabelInput: "",
    issueSearchInput: "",
    issueSubmittedSearch: "",
    selectedIssueNumber: null,
    prStateFilter: "open",
    prLabelInput: "",
    prAuthorInput: "",
    selectedPrNumber: null,
  };
  setBounded(uiStateCache, repoPath, { ...prev, ...patch });
}

export function invalidateGitHubIssueCache(repoPath: string, number?: number): void {
  deleteByRepoPrefix(issuesListCache, repoPath);
  if (typeof number === "number") {
    issueDetailCache.delete(buildDetailCacheKey(repoPath, number));
  } else {
    deleteByRepoPrefix(issueDetailCache, repoPath);
  }
}

export function invalidateGitHubPrCache(repoPath: string, number?: number): void {
  deleteByRepoPrefix(prsListCache, repoPath);
  if (typeof number === "number") {
    prDetailCache.delete(buildDetailCacheKey(repoPath, number));
    prDiffCache.delete(buildDetailCacheKey(repoPath, number));
  } else {
    deleteByRepoPrefix(prDetailCache, repoPath);
    deleteByRepoPrefix(prDiffCache, repoPath);
  }
}

export function invalidateAllGitHubViewCachesForTest(): void {
  issuesListCache.clear();
  prsListCache.clear();
  issueDetailCache.clear();
  prDetailCache.clear();
  prDiffCache.clear();
  metadataCache.clear();
  uiStateCache.clear();
}

export function isCacheFresh(fetchedAt: number, staleMs: number, now = Date.now()): boolean {
  return now - fetchedAt < staleMs;
}
