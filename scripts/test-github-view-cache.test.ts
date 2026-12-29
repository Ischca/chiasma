import { beforeEach, describe, expect, test } from "bun:test";
import { parseGitHubMetadataResponse } from "../src/lib/githubIssues";
import {
  GITHUB_DETAIL_STALE_MS,
  GITHUB_LIST_STALE_MS,
  buildIssuesListCacheKey,
  buildPrsListCacheKey,
  getCachedIssueDetail,
  getCachedIssuesList,
  getCachedMetadata,
  getCachedPrDetail,
  getCachedPrDiff,
  getCachedPrsList,
  getGitHubHubUiState,
  invalidateAllGitHubViewCachesForTest,
  invalidateGitHubIssueCache,
  invalidateGitHubPrCache,
  isCacheFresh,
  patchGitHubHubUiState,
  setCachedIssueDetail,
  setCachedIssuesList,
  setCachedMetadata,
  setCachedPrDetail,
  setCachedPrDiff,
  setCachedPrsList,
} from "../src/lib/githubViewCache";

describe("githubViewCache", () => {
  beforeEach(() => {
    invalidateAllGitHubViewCachesForTest();
  });

  test("caches and invalidates issues list and detail by repo and number", () => {
    const repoA = "/repo/a";
    const repoB = "/repo/b";
    const keyA = buildIssuesListCacheKey({
      repoPath: repoA,
      stateFilter: "open",
      labelFilter: "bug",
      searchQuery: "",
      limit: 50,
    });
    const keyB = buildIssuesListCacheKey({
      repoPath: repoB,
      stateFilter: "open",
      labelFilter: "",
      searchQuery: "",
      limit: 50,
    });

    setCachedIssuesList(keyA, {
      issues: [],
      counts: { open: 1, closed: 2 },
      ghAvailable: true,
      lastUpdatedAt: "12:00:00",
      fetchedAt: 1000,
    });
    setCachedIssuesList(keyB, {
      issues: [],
      counts: { open: 3, closed: 0 },
      ghAvailable: true,
      lastUpdatedAt: "12:00:00",
      fetchedAt: 1000,
    });
    setCachedIssueDetail(repoA, 42, {
      issue: null,
      ghAvailable: true,
      error: null,
      fetchedAt: 1000,
    });
    setCachedIssueDetail(repoA, 43, {
      issue: null,
      ghAvailable: true,
      error: null,
      fetchedAt: 1000,
    });

    expect(getCachedIssuesList(keyA)?.counts?.open).toBe(1);
    expect(getCachedIssueDetail(repoA, 42)).toBeDefined();

    invalidateGitHubIssueCache(repoA, 42);
    expect(getCachedIssuesList(keyA)).toBeUndefined();
    expect(getCachedIssueDetail(repoA, 42)).toBeUndefined();
    expect(getCachedIssueDetail(repoA, 43)).toBeDefined();
    expect(getCachedIssuesList(keyB)).toBeDefined();
  });

  test("caches and invalidates PR list, detail, and diff", () => {
    const repo = "/repo/pr";
    const key = buildPrsListCacheKey({
      repoPath: repo,
      stateFilter: "open",
      labelFilter: "",
      authorFilter: "Ischca",
      searchQuery: "",
    });
    setCachedPrsList(key, {
      prs: [],
      ghAvailable: true,
      lastUpdatedAt: "12:01:00",
      fetchedAt: 2000,
    });
    setCachedPrDetail(repo, 10, {
      pr: null,
      ghAvailable: true,
      error: null,
      fetchedAt: 2000,
    });
    setCachedPrDiff(repo, 10, {
      prNumber: 10,
      diff: "diff --git a/x b/x",
      truncated: false,
      fetchedAt: 2000,
    });

    expect(getCachedPrsList(key)?.lastUpdatedAt).toBe("12:01:00");
    expect(getCachedPrDetail(repo, 10)).toBeDefined();
    expect(getCachedPrDiff(repo, 10)?.diff).toContain("diff --git");

    invalidateGitHubPrCache(repo, 10);
    expect(getCachedPrsList(key)).toBeUndefined();
    expect(getCachedPrDetail(repo, 10)).toBeUndefined();
    expect(getCachedPrDiff(repo, 10)).toBeUndefined();
  });

  test("persists UI state and checks staleness correctly", () => {
    patchGitHubHubUiState("/repo/ui", {
      activeTab: "prs",
      selectedPrNumber: 99,
    });
    expect(getGitHubHubUiState("/repo/ui")?.activeTab).toBe("prs");
    expect(getGitHubHubUiState("/repo/ui")?.selectedPrNumber).toBe(99);

    setCachedMetadata("/repo/ui", {
      metadata: {
        viewerLogin: "Ischca",
        owner: "Ischca",
        labels: [],
        milestones: [],
        assignees: [],
        projects: [],
        projectsScopeMissing: false,
      },
      fetchedAt: 1000,
    });
    expect(getCachedMetadata("/repo/ui")?.metadata.viewerLogin).toBe("Ischca");

    expect(isCacheFresh(1000, GITHUB_LIST_STALE_MS, 1000 + GITHUB_LIST_STALE_MS - 1)).toBe(true);
    expect(isCacheFresh(1000, GITHUB_DETAIL_STALE_MS, 1000 + GITHUB_DETAIL_STALE_MS)).toBe(false);
  });

  test("marks metadata incomplete when metadataComplete is false or projectsScopeMissing is true", () => {
    const partial = parseGitHubMetadataResponse({
      ghAvailable: true,
      metadataComplete: false,
      viewerLogin: "alice",
      owner: "acme",
      labels: [],
      milestones: [],
      assignees: [],
      projects: [],
      projectsScopeMissing: false,
    });
    expect(partial.metadataComplete).toBe(false);

    const scopeMissing = parseGitHubMetadataResponse({
      ghAvailable: true,
      metadataComplete: true,
      viewerLogin: "alice",
      owner: "acme",
      labels: [],
      milestones: [],
      assignees: [],
      projects: [],
      projectsScopeMissing: true,
    });
    expect(scopeMissing.metadataComplete).toBe(false);

    const complete = parseGitHubMetadataResponse({
      ghAvailable: true,
      metadataComplete: true,
      viewerLogin: "alice",
      owner: "acme",
      labels: [],
      milestones: [],
      assignees: [],
      projects: [],
      projectsScopeMissing: false,
    });
    expect(complete.metadataComplete).toBe(true);
  });
});
