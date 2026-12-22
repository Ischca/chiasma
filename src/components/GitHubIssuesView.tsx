import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  formatClosedIssueStateLabel,
  parseGitHubIssueDetailResponse,
  parseGitHubIssuesResponse,
  parseGitHubMetadataResponse,
  type GitHubIssueCounts,
  type SessionLinkTarget,
} from "../lib/githubIssues";
import {
  type GitHubHubUiState,
  GITHUB_DETAIL_STALE_MS,
  GITHUB_LIST_STALE_MS,
  GITHUB_METADATA_STALE_MS,
  buildIssuesListCacheKey,
  getCachedIssueDetail,
  getCachedIssuesList,
  getCachedMetadata,
  getGitHubHubUiState,
  invalidateGitHubIssueCache,
  isCacheFresh,
  patchGitHubHubUiState,
  setCachedIssueDetail,
  setCachedIssuesList,
  setCachedMetadata,
} from "../lib/githubViewCache";
import { isImeComposingEvent } from "../lib/ime";
import type { SendPrConflictFixResult } from "../lib/prConflictFix";
import {
  buildIssueSessionIndex,
  type LinkedSessionRef,
  type LinkedSessionTarget,
} from "../lib/sessionLinkDisplay";
import { readJsonRecord } from "../lib/workspaceGuards";
import type {
  EpicGroup,
  GitHubIssueDetail,
  GitHubMetadataPayload,
  GitHubPrDetail,
  LinkedGitHubIssue,
  QuickStandaloneSession,
} from "../types/kanban";
import { GitHubIssueDetailPane } from "./GitHubIssueDetailPane";
import { GitHubPullRequestsPane } from "./GitHubPullRequestsPane";
import { GitHubRowSessionChips, type SessionNavigationHandlers } from "./GitHubRowSessionChips";
import { IconBranch, IconClose, IconIssue, IconRefresh, IconSearch } from "./Icons";

export type IssueStateFilter = "open" | "closed" | "all";
export type GitHubHubTab = "issues" | "prs";

export interface GitHubIssuesViewProps {
  repoPath: string;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  initialTarget?: { tab: GitHubHubTab; number: number; seq: number } | null | undefined;
  onStartQuickSession: (issue: LinkedGitHubIssue) => void;
  onAssignToEpic: (epicId: string, issue: LinkedGitHubIssue) => void;
  onLinkIssueToSession?: ((target: SessionLinkTarget, issue: LinkedGitHubIssue) => void) | undefined;
  onLinkPrToSession?: ((target: SessionLinkTarget, pr: GitHubPrDetail) => void) | undefined;
  onUnlinkIssueFromSession?: ((target: SessionLinkTarget, issueNumber: number) => void) | undefined;
  onUnlinkPrFromSession?: ((target: SessionLinkTarget, prNumber: number) => void) | undefined;
  onSendPrConflictFix?:
    | ((target: LinkedSessionTarget, pr: GitHubPrDetail) => Promise<SendPrConflictFixResult>)
    | undefined;
  onSyncLinkedIssue?: ((detail: GitHubIssueDetail) => void) | undefined;
  onSyncLinkedPr?: ((detail: GitHubPrDetail) => void) | undefined;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
}

const DEFAULT_ISSUE_LIMIT = 50;
const ISSUE_LIMIT_STEP = 100;
const MAX_ISSUE_LIMIT = 500;

function buildIssuesListUrl(params: {
  repoPath: string;
  stateFilter: IssueStateFilter;
  labelFilter: string;
  searchQuery: string;
  limit: number;
  refresh?: boolean | undefined;
}): string {
  const qs = new URLSearchParams();
  if (params.repoPath) qs.set("repo_path", params.repoPath);
  qs.set("state", params.stateFilter);
  if (params.labelFilter.trim()) qs.set("label", params.labelFilter.trim());
  if (params.searchQuery.trim()) qs.set("search", params.searchQuery.trim());
  qs.set("limit", String(params.limit));
  if (params.refresh) qs.set("refresh", "1");
  return `${BRIDGE_BASE_URL}/api/github/issues?${qs.toString()}`;
}

function buildIssueDetailUrl(
  repoPath: string,
  number: number,
  refresh?: boolean
): string {
  const qs = new URLSearchParams();
  if (repoPath) qs.set("repo_path", repoPath);
  qs.set("number", String(number));
  if (refresh) qs.set("refresh", "1");
  return `${BRIDGE_BASE_URL}/api/github/issue?${qs.toString()}`;
}

function formatIssueDate(iso: string | undefined): string {
  return iso ? iso.slice(0, 10) : "";
}

function normalizeHex(color: string): string | undefined {
  const clean = color.replace(/^#/, "").trim();
  return /^[0-9a-fA-F]{6}$/.test(clean) ? `#${clean}` : undefined;
}

function formatAssigneeSummary(assignees?: string[]): string {
  return assignees && assignees.length > 0 ? `担当: @${assignees.join(", @")}` : "担当: 未割り当て";
}

function resolveIssueLabelItems(issue: LinkedGitHubIssue) {
  return issue.labelDetails && issue.labelDetails.length > 0
    ? issue.labelDetails
    : issue.labels.map((name) => ({ name, color: "" }));
}

const IssueListRow = React.memo<
  {
    issue: LinkedGitHubIssue;
    selected: boolean;
    onSelect: (num: number) => void;
    sessions: readonly LinkedSessionRef[] | undefined;
  } & SessionNavigationHandlers
>(({ issue, selected, onSelect, sessions, onNavigateToEpicItem, onNavigateToQuickSession }) => {
  const isClosed = issue.state?.toUpperCase() === "CLOSED";
  const labelItems = resolveIssueLabelItems(issue);

  return (
    <button
      type="button"
      className={`gh-issue-list-row ${selected ? "selected" : ""}`}
      onClick={() => onSelect(issue.number)}
    >
      <div className="gh-issue-row-top">
        <span
          className={`gh-issue-state-dot ${isClosed ? "closed" : "open"}`}
          title={formatClosedIssueStateLabel(issue.state, issue.stateReason)}
        />
        <span className="gh-issue-row-code">{issue.code}</span>
        <span className="gh-issue-row-title">{issue.title}</span>
      </div>
      <div className="gh-issue-row-meta">
        {isClosed && <span>{formatClosedIssueStateLabel(issue.state, issue.stateReason)}</span>}
        {issue.updatedAt && <span>{formatIssueDate(issue.updatedAt)}</span>}
        {issue.author && <span>作成: @{issue.author}</span>}
        <span>{formatAssigneeSummary(issue.assignees)}</span>
        {typeof issue.commentsCount === "number" && issue.commentsCount > 0 && (
          <span>{issue.commentsCount}件のコメント</span>
        )}
      </div>
      {labelItems.length > 0 && (
        <div className="gh-issue-row-labels">
          {labelItems.slice(0, 4).map((lbl) => {
            const hex = normalizeHex(lbl.color);
            return (
              <span
                key={lbl.name}
                className="gh-issue-label-pill compact"
                style={hex ? { borderColor: hex } : undefined}
              >
                {hex && <span className="gh-issue-label-dot" style={{ backgroundColor: hex }} />}
                {lbl.name}
              </span>
            );
          })}
        </div>
      )}
      <GitHubRowSessionChips
        sessions={sessions}
        onNavigateToEpicItem={onNavigateToEpicItem}
        onNavigateToQuickSession={onNavigateToQuickSession}
      />
    </button>
  );
});

const IssueListScrollContent: React.FC<
  {
  sessionIndex: Map<number, LinkedSessionRef[]>;
  listLoading: boolean;
  listError: string | null;
  ghAvailable: boolean;
  issues: LinkedGitHubIssue[];
  selectedNumber: number | null;
  limit: number;
  onSelect: (num: number) => void;
  onLoadMore: () => void;
  onRetry: () => void;
  } & SessionNavigationHandlers
> = ({
  sessionIndex,
  onNavigateToEpicItem,
  onNavigateToQuickSession,
  listLoading,
  listError,
  ghAvailable,
  issues,
  selectedNumber,
  limit,
  onSelect,
  onLoadMore,
  onRetry,
}) => {
  if (listLoading && issues.length === 0) {
    return (
      <div className="gh-issues-list-empty" data-testid="gh-issues-list-loading">
        Issue 一覧を読み込み中...
      </div>
    );
  }
  if (listError) {
    return (
      <div className="gh-issues-list-empty" data-testid="gh-issues-list-error">
        <p>{listError}</p>
        <button
          type="button"
          className="btn-secondary-sm"
          data-testid="gh-issues-list-retry"
          style={{ outline: "none", marginTop: 8 }}
          onClick={onRetry}
        >
          再試行
        </button>
      </div>
    );
  }
  if (!ghAvailable) {
    return (
      <div className="gh-issues-list-empty" data-testid="gh-issues-list-unauth">
        <IconIssue />
        <p>gh CLI が利用できないか、GitHub に未認証です</p>
        <button
          type="button"
          className="btn-secondary-sm"
          data-testid="gh-issues-list-retry"
          style={{ outline: "none", marginTop: 8 }}
          onClick={onRetry}
        >
          再試行
        </button>
      </div>
    );
  }
  if (issues.length === 0) {
    return (
      <div className="gh-issues-list-empty" data-testid="gh-issues-list-empty">
        該当する Issue はありません
      </div>
    );
  }
  return (
    <>
      {issues.map((iss) => (
        <IssueListRow
          key={iss.number}
          issue={iss}
          selected={selectedNumber === iss.number}
          onSelect={onSelect}
          sessions={sessionIndex.get(iss.number)}
          onNavigateToEpicItem={onNavigateToEpicItem}
          onNavigateToQuickSession={onNavigateToQuickSession}
        />
      ))}
      {issues.length >= limit && limit < MAX_ISSUE_LIMIT && (
        <button
          type="button"
          className="gh-issues-load-more-btn"
          disabled={listLoading}
          onClick={onLoadMore}
        >
          {listLoading ? "読み込み中..." : `さらに読み込む (現在 ${issues.length} 件)`}
        </button>
      )}
    </>
  );
};

const IssueCountsSummaryBar: React.FC<{
  counts: GitHubIssueCounts | null;
  stateFilter: IssueStateFilter;
  lastUpdatedAt: string | null;
  listLoading: boolean;
  onShowClosed: () => void;
}> = ({ counts, stateFilter, lastUpdatedAt, listLoading, onShowClosed }) => {
  if (!counts && !lastUpdatedAt) return null;
  return (
    <div className="gh-issues-counts-bar" data-testid="gh-issues-counts-bar">
      {counts && (
        <span>
          Open {counts.open} 件 / Closed {counts.closed} 件
        </span>
      )}
      {lastUpdatedAt && (
        <span className="gh-last-updated" data-testid="gh-issues-last-updated">
          {listLoading ? "更新中…" : `最終更新 ${lastUpdatedAt}`}
        </span>
      )}
      {counts && stateFilter === "open" && counts.closed > 0 && (
        <button
          type="button"
          className="gh-issues-counts-hint-btn"
          onClick={onShowClosed}
          title="クローズ済み Issue を表示する"
        >
          Closed {counts.closed} 件は非表示
        </button>
      )}
    </div>
  );
};

function isGitHubListTrulyEmpty(
  loading: boolean,
  error: string | null,
  ghAvailable: boolean,
  count: number
): boolean {
  return !loading && !error && ghAvailable && count === 0;
}

function isGitHubEffectiveAvailable(listGh: boolean, detailGh: boolean): boolean {
  return listGh && detailGh;
}

async function loadIssuesListPayload(url: string) {
  const res = await apiFetch(url);
  const data = await readJsonRecord(res);
  if (!res.ok || !data) {
    return { ok: false as const, error: "GitHub Issue 一覧の取得に失敗しました" };
  }
  const parsed = parseGitHubIssuesResponse(data);
  return { ok: true as const, parsed };
}

function formatNowTimeLabel(): string {
  return new Date().toLocaleTimeString("ja-JP", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

const DEFAULT_ISSUE_UI_STATE: GitHubHubUiState = {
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

function resolveInitialIssueViewState(
  repoPath: string,
  initialTarget: GitHubIssuesViewProps["initialTarget"]
) {
  const base = getGitHubHubUiState(repoPath) ?? DEFAULT_ISSUE_UI_STATE;
  const isIssueTarget = initialTarget?.tab === "issues";
  return {
    activeTab: initialTarget ? initialTarget.tab : base.activeTab,
    stateFilter: isIssueTarget ? ("all" as const) : base.issueStateFilter,
    labelInput: base.issueLabelInput,
    searchInput: base.issueSearchInput,
    submittedSearch: base.issueSubmittedSearch,
    selectedNumber: isIssueTarget ? initialTarget.number : base.selectedIssueNumber,
  };
}

function selectIssueNumber(prev: number | null, items: LinkedGitHubIssue[]): number | null {
  if (prev && items.some((i) => i.number === prev)) return prev;
  return items[0]?.number ?? null;
}

async function fetchIssueDetailPayload(
  repoPath: string,
  selectedNumber: number,
  forceRefresh: boolean,
  signal: AbortSignal
) {
  const res = await apiFetch(
    buildIssueDetailUrl(repoPath, selectedNumber, forceRefresh),
    { signal }
  );
  const data = await readJsonRecord(res);
  const parsed = parseGitHubIssueDetailResponse(data);
  let error: string | null = null;
  if (!parsed.ghAvailable) {
    error = parsed.note || "gh CLI が利用できないか未認証です";
  } else if (!parsed.issue) {
    error = parsed.error || parsed.note || "Issue を取得できませんでした";
  }
  return { ghAvailable: parsed.ghAvailable, issue: parsed.issue, error };
}

const GitHubHubTopBar: React.FC<{
  activeTab: GitHubHubTab;
  onSelectTab: (tab: GitHubHubTab) => void;
  searchInput: string;
  onChangeSearchInput: (val: string) => void;
  onSubmitSearch: (val: string) => void;
}> = ({ activeTab, onSelectTab, searchInput, onChangeSearchInput, onSubmitSearch }) => (
  <div className="gh-hub-topbar">
    <div className="filter-pill-group">
      <button
        type="button"
        className={`filter-pill-btn ${activeTab === "issues" ? "active" : ""}`}
        onClick={() => onSelectTab("issues")}
      >
        <IconIssue />
        <span>Issues</span>
      </button>
      <button
        type="button"
        className={`filter-pill-btn ${activeTab === "prs" ? "active" : ""}`}
        onClick={() => onSelectTab("prs")}
      >
        <IconBranch />
        <span>Pull Requests</span>
      </button>
    </div>

    <div className="board-search-input-wrap gh-hub-cross-search">
      <span className="board-search-icon">
        <IconSearch />
      </span>
      <input
        type="text"
        className="board-search-input"
        placeholder="Issue・PR 横断検索 (Enterで確定)"
        value={searchInput}
        onChange={(e) => onChangeSearchInput(e.target.value)}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Enter") {
            e.preventDefault();
            onSubmitSearch(searchInput);
          }
        }}
      />
      {searchInput && (
        <button
          type="button"
          className="board-search-clear"
          onClick={() => {
            onChangeSearchInput("");
            onSubmitSearch("");
          }}
        >
          <IconClose />
        </button>
      )}
    </div>
  </div>
);

export const GitHubIssuesView: React.FC<GitHubIssuesViewProps> = (props) => {
  const init = resolveInitialIssueViewState(props.repoPath, props.initialTarget);
  const [activeTab, setActiveTab] = useState<GitHubHubTab>(init.activeTab);
  const [hasOpenedPrsTab, setHasOpenedPrsTab] = useState(init.activeTab === "prs");
  const issueSessionIndex = useMemo(
    () => buildIssueSessionIndex(props.epics, props.quickSessions),
    [props.epics, props.quickSessions]
  );
  const [stateFilter, setStateFilter] = useState<IssueStateFilter>(init.stateFilter);
  const [labelInput, setLabelInput] = useState(init.labelInput);
  const [labelFilter, setLabelFilter] = useState(init.labelInput);
  const [searchInput, setSearchInput] = useState(init.searchInput);
  const [submittedSearch, setSubmittedSearch] = useState(init.submittedSearch);
  const [limit, setLimit] = useState<number>(DEFAULT_ISSUE_LIMIT);
  const [counts, setCounts] = useState<GitHubIssueCounts | null>(null);
  const [issues, setIssues] = useState<LinkedGitHubIssue[]>([]);
  const [ghAvailable, setGhAvailable] = useState(true);
  const [listLoading, setListLoading] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const [lastUpdatedAt, setLastUpdatedAt] = useState<string | null>(null);

  const [selectedNumber, setSelectedNumber] = useState<number | null>(init.selectedNumber);
  const [detail, setDetail] = useState<GitHubIssueDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [detailGhAvailable, setDetailGhAvailable] = useState(true);
  const [detailRefreshSeq, setDetailRefreshSeq] = useState(0);
  const [metadata, setMetadata] = useState<GitHubMetadataPayload | null>(
    () => getCachedMetadata(props.repoPath)?.metadata ?? null
  );
  const onSyncLinkedIssueRef = useRef(props.onSyncLinkedIssue);
  onSyncLinkedIssueRef.current = props.onSyncLinkedIssue;
  const onNavigateToEpicItemRef = useRef(props.onNavigateToEpicItem);
  onNavigateToEpicItemRef.current = props.onNavigateToEpicItem;
  const onNavigateToQuickSessionRef = useRef(props.onNavigateToQuickSession);
  onNavigateToQuickSessionRef.current = props.onNavigateToQuickSession;
  const stableNavigateToEpicItem = useCallback((epicId: string, itemId: string) => {
    onNavigateToEpicItemRef.current(epicId, itemId);
  }, []);
  const stableNavigateToQuickSession = useCallback((quickId: string) => {
    onNavigateToQuickSessionRef.current(quickId);
  }, []);
  const forceRefreshIssueNumberRef = useRef<number | null>(null);
  const syncAfterRefreshIssueNumberRef = useRef<number | null>(null);

  const refreshIssueDetail = useCallback(() => {
    if (selectedNumber) {
      forceRefreshIssueNumberRef.current = selectedNumber;
      syncAfterRefreshIssueNumberRef.current = selectedNumber;
    }
    invalidateGitHubIssueCache(props.repoPath, selectedNumber ?? undefined);
    setDetailRefreshSeq((seq) => seq + 1);
  }, [props.repoPath, selectedNumber]);

  useEffect(() => {
    if (activeTab === "prs") setHasOpenedPrsTab(true);
  }, [activeTab]);

  useEffect(() => {
    const timer = window.setTimeout(() => setLabelFilter(labelInput), 250);
    return () => window.clearTimeout(timer);
  }, [labelInput]);

  useEffect(() => {
    patchGitHubHubUiState(props.repoPath, {
      activeTab,
      issueStateFilter: stateFilter,
      issueLabelInput: labelInput,
      issueSearchInput: searchInput,
      issueSubmittedSearch: submittedSearch,
      selectedIssueNumber: selectedNumber,
    });
  }, [
    props.repoPath,
    activeTab,
    stateFilter,
    labelInput,
    searchInput,
    submittedSearch,
    selectedNumber,
  ]);

  useEffect(() => {
    if (!props.initialTarget) return;
    setActiveTab(props.initialTarget.tab);
    if (props.initialTarget.tab === "prs") setHasOpenedPrsTab(true);
    if (props.initialTarget.tab === "issues") {
      setStateFilter("all");
      setSelectedNumber(props.initialTarget.number);
    }
  }, [props.initialTarget]);

  useEffect(() => {
    setLimit(DEFAULT_ISSUE_LIMIT);
  }, [props.repoPath, stateFilter, labelFilter, submittedSearch]);

  const listSeqRef = useRef(0);
  const applyCachedIssuesIfAny = useCallback((cacheKey: string): boolean => {
    const cached = getCachedIssuesList(cacheKey);
    if (!cached) return false;
    setGhAvailable(cached.ghAvailable);
    if (cached.counts) setCounts(cached.counts);
    setDetailGhAvailable(true);
    setIssues(cached.issues);
    setLastUpdatedAt(cached.lastUpdatedAt);
    setListError(null);
    setSelectedNumber((prev) => selectIssueNumber(prev, cached.issues));
    if (isCacheFresh(cached.fetchedAt, GITHUB_LIST_STALE_MS)) {
      setListLoading(false);
      return true;
    }
    return false;
  }, []);

  const applyIssuesFetchResult = useCallback(
    (cacheKey: string, result: Awaited<ReturnType<typeof loadIssuesListPayload>>) => {
      if (!result.ok) {
        setIssues([]);
        setSelectedNumber(null);
        setListError(result.error);
        return;
      }
      const { parsed } = result;
      setGhAvailable(parsed.ghAvailable);
      if (parsed.counts) setCounts(parsed.counts);
      if (!parsed.ghAvailable || parsed.error) {
        setIssues([]);
        setSelectedNumber(null);
        setListError(parsed.error ?? null);
        return;
      }
      const updatedAt = formatNowTimeLabel();
      setDetailGhAvailable(true);
      setIssues(parsed.issues);
      setLastUpdatedAt(updatedAt);
      setCachedIssuesList(cacheKey, {
        issues: parsed.issues,
        counts: parsed.counts ?? null,
        ghAvailable: true,
        lastUpdatedAt: updatedAt,
        fetchedAt: Date.now(),
      });
      setSelectedNumber((prev) => selectIssueNumber(prev, parsed.issues));
    },
    []
  );

  const fetchIssues = useCallback(
    async (opts?: { forceRefresh?: boolean }) => {
      const forceRefresh = opts?.forceRefresh === true;
      const cacheKey = buildIssuesListCacheKey({
        repoPath: props.repoPath,
        stateFilter,
        labelFilter,
        searchQuery: submittedSearch,
        limit,
      });
      if (forceRefresh) {
        invalidateGitHubIssueCache(props.repoPath);
      } else if (applyCachedIssuesIfAny(cacheKey)) {
        ++listSeqRef.current;
        return;
      }

      const seq = ++listSeqRef.current;
      setListLoading(true);
      setListError(null);
      try {
        const result = await loadIssuesListPayload(
          buildIssuesListUrl({
            repoPath: props.repoPath,
            stateFilter,
            labelFilter,
            searchQuery: submittedSearch,
            limit,
            refresh: forceRefresh,
          })
        );
        if (listSeqRef.current !== seq) return;
        applyIssuesFetchResult(cacheKey, result);
      } catch {
        if (listSeqRef.current === seq) {
          setIssues([]);
          setSelectedNumber(null);
          setListError("GitHub Issue 一覧の取得に失敗しました");
        }
      } finally {
        if (listSeqRef.current === seq) setListLoading(false);
      }
    },
    [
      props.repoPath,
      stateFilter,
      labelFilter,
      submittedSearch,
      limit,
      applyCachedIssuesIfAny,
      applyIssuesFetchResult,
    ]
  );

  useEffect(() => {
    const cached = getCachedMetadata(props.repoPath);
    if (cached) {
      setMetadata(cached.metadata);
      if (isCacheFresh(cached.fetchedAt, GITHUB_METADATA_STALE_MS)) return;
    } else {
      setMetadata(null);
    }
    const controller = new AbortController();
    const qs = new URLSearchParams({ repo_path: props.repoPath });
    void (async () => {
      try {
        const res = await apiFetch(`${BRIDGE_BASE_URL}/api/github/metadata?${qs.toString()}`, {
          signal: controller.signal,
        });
        const data = await readJsonRecord(res);
        if (controller.signal.aborted) return;
        const parsed = parseGitHubMetadataResponse(data);
        setMetadata(parsed);
        if (parsed.ghAvailable && parsed.metadataComplete && !parsed.projectsScopeMissing) {
          setCachedMetadata(props.repoPath, { metadata: parsed, fetchedAt: Date.now() });
        }
      } catch {
        // Metadata fetch is non-fatal; sidebar falls back to empty state
      }
    })();
    return () => {
      controller.abort();
    };
  }, [props.repoPath]);

  useEffect(() => {
    void fetchIssues();
  }, [fetchIssues]);

  useEffect(() => {
    if (!selectedNumber) {
      setDetail(null);
      setDetailError(null);
      setDetailGhAvailable(true);
      setDetailLoading(false);
      return;
    }
    const forceRefresh = forceRefreshIssueNumberRef.current === selectedNumber;
    if (forceRefresh) {
      forceRefreshIssueNumberRef.current = null;
    }
    const cached = forceRefresh ? undefined : getCachedIssueDetail(props.repoPath, selectedNumber);
    if (cached) {
      setDetailGhAvailable(cached.ghAvailable);
      setDetail(cached.issue);
      setDetailError(cached.error);
      setDetailLoading(false);
      if (isCacheFresh(cached.fetchedAt, GITHUB_DETAIL_STALE_MS)) return;
    } else {
      setDetail(null);
      setDetailError(null);
      setDetailGhAvailable(true);
      setDetailLoading(true);
    }
    const controller = new AbortController();
    const delayMs = cached || forceRefresh ? 0 : 60;
    const timer = window.setTimeout(() => {
      void (async () => {
        try {
          const res = await fetchIssueDetailPayload(
            props.repoPath,
            selectedNumber,
            forceRefresh,
            controller.signal
          );
          if (controller.signal.aborted) return;
          setDetailGhAvailable(res.ghAvailable);
          setDetail(res.issue);
          setDetailError(res.error);
          if (res.ghAvailable && res.issue) {
            setCachedIssueDetail(props.repoPath, selectedNumber, {
              issue: res.issue,
              ghAvailable: true,
              error: null,
              fetchedAt: Date.now(),
            });
            if (syncAfterRefreshIssueNumberRef.current === selectedNumber) {
              syncAfterRefreshIssueNumberRef.current = null;
              onSyncLinkedIssueRef.current?.(res.issue);
            }
          }
        } catch {
          if (!controller.signal.aborted && !cached) {
            setDetailError("Issue 詳細の取得に失敗しました");
          }
        } finally {
          if (!controller.signal.aborted) setDetailLoading(false);
        }
      })();
    }, delayMs);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [props.repoPath, selectedNumber, detailRefreshSeq]);

  const refreshIssueListAndDetail = useCallback(async () => {
    refreshIssueDetail();
    await fetchIssues({ forceRefresh: true });
  }, [fetchIssues, refreshIssueDetail]);

  const handleListKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (isImeComposingEvent(e) || issues.length === 0) return;
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const curIdx = issues.findIndex((i) => i.number === selectedNumber);
    const nextIdx =
      e.key === "ArrowDown"
        ? Math.min(issues.length - 1, curIdx + 1)
        : Math.max(0, curIdx - 1);
    const target = issues[nextIdx];
    if (target) setSelectedNumber(target.number);
  };

  return (
    <div className="gh-hub-shell">
      <GitHubHubTopBar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        searchInput={searchInput}
        onChangeSearchInput={setSearchInput}
        onSubmitSearch={setSubmittedSearch}
      />

      {hasOpenedPrsTab && (
        <GitHubPullRequestsPane
          repoPath={props.repoPath}
          submittedSearch={submittedSearch}
          epics={props.epics}
          quickSessions={props.quickSessions}
          metadata={metadata}
          hidden={activeTab !== "prs"}
          initialPrNumber={
            props.initialTarget?.tab === "prs" ? props.initialTarget : null
          }
          onLinkPrToSession={(target, pr) => props.onLinkPrToSession?.(target, pr)}
          onUnlinkPrFromSession={(target, prNumber) =>
            props.onUnlinkPrFromSession?.(target, prNumber)
          }
          onSendPrConflictFix={props.onSendPrConflictFix}
          onSyncLinkedPr={props.onSyncLinkedPr}
          onNavigateToEpicItem={stableNavigateToEpicItem}
          onNavigateToQuickSession={stableNavigateToQuickSession}
          onOpenClosingIssue={(issueNum) => {
            setActiveTab("issues");
            setStateFilter("all");
            setSelectedNumber(issueNum);
          }}
        />
      )}
      <div
        className="gh-issues-split-body"
        style={activeTab === "issues" ? undefined : { display: "none" }}
      >
        <aside className="gh-issues-list-pane">
          <div className="gh-issues-filter-panel">
            <div className="gh-issues-state-row">
              <div className="filter-pill-group">
                {(
                  [
                    { id: "open", label: counts ? `Open (${counts.open})` : "Open" },
                    { id: "closed", label: counts ? `Closed (${counts.closed})` : "Closed" },
                    {
                      id: "all",
                      label: counts ? `All (${counts.open + counts.closed})` : "All",
                    },
                  ] as const
                ).map((s) => (
                  <button
                    key={s.id}
                    type="button"
                    className={`filter-pill-btn ${stateFilter === s.id ? "active" : ""}`}
                    onClick={() => setStateFilter(s.id)}
                  >
                    {s.label}
                  </button>
                ))}
              </div>
              <button
                type="button"
                className="codex-issue-refresh-btn"
                onClick={() => void fetchIssues({ forceRefresh: true })}
                disabled={listLoading}
                title="Issue 一覧を再取得"
              >
                <IconRefresh />
              </button>
            </div>

            <IssueCountsSummaryBar
              counts={counts}
              stateFilter={stateFilter}
              lastUpdatedAt={lastUpdatedAt}
              listLoading={listLoading}
              onShowClosed={() => setStateFilter("closed")}
            />

            <input
              type="text"
              className="gh-issues-label-input"
              placeholder="ラベルで絞り込み (例: bug)"
              value={labelInput}
              onChange={(e) => setLabelInput(e.target.value)}
            />
          </div>

          <div className="gh-issues-list-scroll" tabIndex={0} onKeyDown={handleListKeyDown}>
            <IssueListScrollContent
              sessionIndex={issueSessionIndex}
              onNavigateToEpicItem={stableNavigateToEpicItem}
              onNavigateToQuickSession={stableNavigateToQuickSession}
              listLoading={listLoading}
              listError={listError}
              ghAvailable={ghAvailable}
              issues={issues}
              selectedNumber={selectedNumber}
              limit={limit}
              onSelect={setSelectedNumber}
              onLoadMore={() =>
                setLimit((prev) => Math.min(MAX_ISSUE_LIMIT, prev + ISSUE_LIMIT_STEP))
              }
              onRetry={() => void fetchIssues({ forceRefresh: true })}
            />
          </div>
        </aside>

        <main className="gh-issues-detail-container">
          <GitHubIssueDetailPane
            selectedNumber={selectedNumber}
            detail={detail}
            loading={detailLoading}
            error={detailError}
            ghAvailable={isGitHubEffectiveAvailable(ghAvailable, detailGhAvailable)}
            listLoading={listLoading}
            listError={listError}
            listEmpty={isGitHubListTrulyEmpty(listLoading, listError, ghAvailable, issues.length)}
            onRetryList={() => void fetchIssues({ forceRefresh: true })}
            repoPath={props.repoPath}
            metadata={metadata}
            onRefreshDetail={refreshIssueDetail}
            onRefreshAll={refreshIssueListAndDetail}
            epics={props.epics}
            quickSessions={props.quickSessions}
            onStartQuickSession={props.onStartQuickSession}
            onAssignToEpic={props.onAssignToEpic}
            onLinkIssueToSession={props.onLinkIssueToSession}
            onUnlinkIssueFromSession={props.onUnlinkIssueFromSession}
            onNavigateToEpicItem={props.onNavigateToEpicItem}
            onNavigateToQuickSession={props.onNavigateToQuickSession}
          />
        </main>
      </div>
    </div>
  );
};
