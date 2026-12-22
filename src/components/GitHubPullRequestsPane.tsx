import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import type { SessionLinkTarget } from "../lib/githubIssues";
import type { SendPrConflictFixResult } from "../lib/prConflictFix";
import { buildPrSessionIndex, type LinkedSessionRef, type LinkedSessionTarget } from "../lib/sessionLinkDisplay";
import {
  parseGitHubPrDetailResponse,
  parseGitHubPrListResponse,
} from "../lib/githubPullRequests";
import {
  GITHUB_DETAIL_STALE_MS,
  GITHUB_LIST_STALE_MS,
  buildPrsListCacheKey,
  getCachedPrDetail,
  getCachedPrsList,
  getGitHubHubUiState,
  invalidateGitHubPrCache,
  isCacheFresh,
  patchGitHubHubUiState,
  setCachedPrDetail,
  setCachedPrsList,
} from "../lib/githubViewCache";
import { isImeComposingEvent } from "../lib/ime";
import { readJsonRecord } from "../lib/workspaceGuards";
import type {
  EpicGroup,
  GitHubMetadataPayload,
  GitHubPrDetail,
  GitHubPrSummaryItem,
  QuickStandaloneSession,
} from "../types/kanban";
import { GitHubPullRequestDetailPane } from "./GitHubPullRequestDetailPane";
import { GitHubRowSessionChips, type SessionNavigationHandlers } from "./GitHubRowSessionChips";
import { IconBranch, IconRefresh } from "./Icons";

export type PrStateFilter = "open" | "merged" | "closed" | "all";

export interface GitHubPullRequestsPaneProps {
  repoPath: string;
  submittedSearch: string;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  metadata: GitHubMetadataPayload | null;
  hidden?: boolean | undefined;
  initialPrNumber?: { number: number; seq: number } | null | undefined;
  onLinkPrToSession: (target: SessionLinkTarget, pr: GitHubPrDetail) => void;
  onUnlinkPrFromSession?: ((target: SessionLinkTarget, prNumber: number) => void) | undefined;
  onSendPrConflictFix?:
    | ((target: LinkedSessionTarget, pr: GitHubPrDetail) => Promise<SendPrConflictFixResult>)
    | undefined;
  onSyncLinkedPr?: ((detail: GitHubPrDetail) => void) | undefined;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
  onOpenClosingIssue: (issueNumber: number) => void;
}

function buildPrListUrl(params: {
  repoPath: string;
  stateFilter: PrStateFilter;
  labelFilter: string;
  authorFilter: string;
  searchQuery: string;
  refresh?: boolean | undefined;
}): string {
  const qs = new URLSearchParams();
  if (params.repoPath) qs.set("repo_path", params.repoPath);
  qs.set("state", params.stateFilter);
  if (params.labelFilter.trim()) qs.set("label", params.labelFilter.trim());
  if (params.authorFilter.trim()) qs.set("author", params.authorFilter.trim());
  if (params.searchQuery.trim()) qs.set("search", params.searchQuery.trim());
  qs.set("limit", "50");
  if (params.refresh) qs.set("refresh", "1");
  return `${BRIDGE_BASE_URL}/api/github/prs?${qs.toString()}`;
}

function buildPrDetailUrl(repoPath: string, number: number, refresh?: boolean): string {
  const qs = new URLSearchParams();
  if (repoPath) qs.set("repo_path", repoPath);
  qs.set("number", String(number));
  if (refresh) qs.set("refresh", "1");
  return `${BRIDGE_BASE_URL}/api/github/pr?${qs.toString()}`;
}

function resolvePrDotClass(pr: GitHubPrSummaryItem): string {
  if (pr.isDraft) return "draft";
  const up = pr.state.toUpperCase();
  if (up === "MERGED") return "merged";
  if (up === "CLOSED") return "closed";
  return "open";
}

const PrListRow = React.memo<
  {
    pr: GitHubPrSummaryItem;
    selected: boolean;
    onSelect: (num: number) => void;
    sessions: readonly LinkedSessionRef[] | undefined;
  } & SessionNavigationHandlers
>(({ pr, selected, onSelect, sessions, onNavigateToEpicItem, onNavigateToQuickSession }) => (
  <button
    type="button"
    className={`gh-issue-list-row ${selected ? "selected" : ""}`}
    onClick={() => onSelect(pr.number)}
  >
    <div className="gh-issue-row-top">
      <span className={`gh-issue-state-dot ${resolvePrDotClass(pr)}`} />
      <span className="gh-issue-row-code">{pr.code}</span>
      <span className="gh-issue-row-title">{pr.title}</span>
    </div>
    <div className="gh-issue-row-meta">
      {pr.updatedAt && <span>{pr.updatedAt.slice(0, 10)}</span>}
      {pr.author && <span>作成: @{pr.author}</span>}
      <span>
        {pr.assignees.length > 0 ? `担当: @${pr.assignees.join(", @")}` : "担当: 未割り当て"}
      </span>
      {pr.reviewDecision && <span>{pr.reviewDecision}</span>}
      {(pr.additions > 0 || pr.deletions > 0) && (
        <span className="header-diff-stat">
          <span className="diff-plus">+{pr.additions}</span>{" "}
          <span className="diff-minus">-{pr.deletions}</span>
        </span>
      )}
    </div>
    <GitHubRowSessionChips
      sessions={sessions}
      onNavigateToEpicItem={onNavigateToEpicItem}
      onNavigateToQuickSession={onNavigateToQuickSession}
    />
  </button>
));

function formatNowTimeLabel(): string {
  return new Date().toLocaleTimeString("ja-JP", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function resolveInitialPrViewState(
  repoPath: string,
  initialPrNumber: GitHubPullRequestsPaneProps["initialPrNumber"]
) {
  const savedUi = getGitHubHubUiState(repoPath);
  return {
    stateFilter: initialPrNumber ? ("all" as const) : (savedUi?.prStateFilter ?? "open"),
    labelInput: savedUi?.prLabelInput ?? "",
    authorInput: savedUi?.prAuthorInput ?? "",
    selectedNumber: initialPrNumber?.number ?? savedUi?.selectedPrNumber ?? null,
  };
}

function selectPrNumber(prev: number | null, items: GitHubPrSummaryItem[]): number | null {
  if (prev && items.some((p) => p.number === prev)) return prev;
  return items[0]?.number ?? null;
}

type FetchPrListResult =
  | { ok: false; error: string }
  | { ok: true; ghAvailable: boolean; prs: GitHubPrSummaryItem[]; error: string | null };

async function fetchPrListPayload(url: string): Promise<FetchPrListResult> {
  const res = await apiFetch(url);
  const data = await readJsonRecord(res);
  if (!res.ok || !data) {
    return { ok: false, error: "GitHub PR 一覧の取得に失敗しました" };
  }
  const parsed = parseGitHubPrListResponse(data);
  if (!parsed.ghAvailable) {
    return { ok: true, ghAvailable: false, prs: [], error: null };
  }
  if (parsed.note && parsed.prs.length === 0) {
    return { ok: true, ghAvailable: true, prs: [], error: parsed.note };
  }
  return { ok: true, ghAvailable: true, prs: parsed.prs, error: null };
}

async function fetchPrDetailPayload(
  repoPath: string,
  selectedNumber: number,
  forceRefresh: boolean,
  signal: AbortSignal
) {
  const res = await apiFetch(buildPrDetailUrl(repoPath, selectedNumber, forceRefresh), { signal });
  const data = await readJsonRecord(res);
  const parsed = parseGitHubPrDetailResponse(data);
  let error: string | null = null;
  if (!parsed.ghAvailable) {
    error = parsed.note || "gh CLI が利用できないか未認証です";
  } else if (!parsed.pr) {
    error = parsed.error || parsed.note || "PR を取得できませんでした";
  }
  return { ghAvailable: parsed.ghAvailable, pr: parsed.pr, error };
}

const PrListScrollContent: React.FC<
  {
    sessionIndex: Map<number, LinkedSessionRef[]>;
    listLoading: boolean;
    listError: string | null;
    ghAvailable: boolean;
    prs: GitHubPrSummaryItem[];
    selectedNumber: number | null;
    onSelect: (num: number) => void;
    onRetry: () => void;
  } & SessionNavigationHandlers
> = ({
  sessionIndex,
  listLoading,
  listError,
  ghAvailable,
  prs,
  selectedNumber,
  onSelect,
  onRetry,
  onNavigateToEpicItem,
  onNavigateToQuickSession,
}) => {
  if (listLoading && prs.length === 0) {
    return (
      <div className="gh-issues-list-empty" data-testid="gh-prs-list-loading">
        PR 一覧を読み込み中...
      </div>
    );
  }
  if (listError) {
    return (
      <div className="gh-issues-list-empty" data-testid="gh-prs-list-error">
        <p>{listError}</p>
        <button
          type="button"
          className="btn-secondary-sm"
          data-testid="gh-prs-list-retry"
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
      <div className="gh-issues-list-empty" data-testid="gh-prs-list-unauth">
        <IconBranch />
        <p>gh CLI が利用できないか、GitHub に未認証です</p>
        <button
          type="button"
          className="btn-secondary-sm"
          data-testid="gh-prs-list-retry"
          style={{ outline: "none", marginTop: 8 }}
          onClick={onRetry}
        >
          再試行
        </button>
      </div>
    );
  }
  if (prs.length === 0) {
    return (
      <div className="gh-issues-list-empty" data-testid="gh-prs-list-empty">
        該当する PR はありません
      </div>
    );
  }
  return (
    <>
      {prs.map((pr) => (
        <PrListRow
          key={pr.number}
          pr={pr}
          selected={selectedNumber === pr.number}
          onSelect={onSelect}
          sessions={sessionIndex.get(pr.number)}
          onNavigateToEpicItem={onNavigateToEpicItem}
          onNavigateToQuickSession={onNavigateToQuickSession}
        />
      ))}
    </>
  );
};

export const GitHubPullRequestsPane: React.FC<GitHubPullRequestsPaneProps> = (props) => {
  const init = resolveInitialPrViewState(props.repoPath, props.initialPrNumber);
  const prSessionIndex = useMemo(
    () => buildPrSessionIndex(props.epics, props.quickSessions),
    [props.epics, props.quickSessions]
  );
  const [stateFilter, setStateFilter] = useState<PrStateFilter>(init.stateFilter);
  const [labelInput, setLabelInput] = useState(init.labelInput);
  const [labelFilter, setLabelFilter] = useState(init.labelInput);
  const [authorInput, setAuthorInput] = useState(init.authorInput);
  const [authorFilter, setAuthorFilter] = useState(init.authorInput);
  const [prs, setPrs] = useState<GitHubPrSummaryItem[]>([]);
  const [ghAvailable, setGhAvailable] = useState(true);
  const [listLoading, setListLoading] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const [lastUpdatedAt, setLastUpdatedAt] = useState<string | null>(null);

  const [selectedNumber, setSelectedNumber] = useState<number | null>(init.selectedNumber);
  const [detail, setDetail] = useState<GitHubPrDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [detailGhAvailable, setDetailGhAvailable] = useState(true);
  const [detailRefreshSeq, setDetailRefreshSeq] = useState(0);
  const listSeqRef = useRef(0);
  const onSyncLinkedPrRef = useRef(props.onSyncLinkedPr);
  onSyncLinkedPrRef.current = props.onSyncLinkedPr;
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
  const forceRefreshPrNumberRef = useRef<number | null>(null);
  const syncAfterRefreshPrNumberRef = useRef<number | null>(null);

  const refreshPrDetail = useCallback(() => {
    if (selectedNumber) {
      forceRefreshPrNumberRef.current = selectedNumber;
      syncAfterRefreshPrNumberRef.current = selectedNumber;
    }
    invalidateGitHubPrCache(props.repoPath, selectedNumber ?? undefined);
    setDetailRefreshSeq((seq) => seq + 1);
  }, [props.repoPath, selectedNumber]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setLabelFilter(labelInput);
      setAuthorFilter(authorInput);
    }, 250);
    return () => window.clearTimeout(timer);
  }, [labelInput, authorInput]);

  useEffect(() => {
    patchGitHubHubUiState(props.repoPath, {
      prStateFilter: stateFilter,
      prLabelInput: labelInput,
      prAuthorInput: authorInput,
      selectedPrNumber: selectedNumber,
    });
  }, [props.repoPath, stateFilter, labelInput, authorInput, selectedNumber]);

  useEffect(() => {
    if (!props.initialPrNumber) return;
    setStateFilter("all");
    setSelectedNumber(props.initialPrNumber.number);
  }, [props.initialPrNumber]);

  const applyCachedPrsIfAny = useCallback((cacheKey: string): boolean => {
    const cached = getCachedPrsList(cacheKey);
    if (!cached) return false;
    setGhAvailable(cached.ghAvailable);
    setDetailGhAvailable(true);
    setPrs(cached.prs);
    setLastUpdatedAt(cached.lastUpdatedAt);
    setListError(null);
    setSelectedNumber((prev) => selectPrNumber(prev, cached.prs));
    if (isCacheFresh(cached.fetchedAt, GITHUB_LIST_STALE_MS)) {
      setListLoading(false);
      return true;
    }
    return false;
  }, []);

  const fetchPrs = useCallback(
    async (opts?: { forceRefresh?: boolean }) => {
      const forceRefresh = opts?.forceRefresh === true;
      const cacheKey = buildPrsListCacheKey({
        repoPath: props.repoPath,
        stateFilter,
        labelFilter,
        authorFilter,
        searchQuery: props.submittedSearch,
      });
      if (forceRefresh) {
        invalidateGitHubPrCache(props.repoPath);
      } else if (applyCachedPrsIfAny(cacheKey)) {
        ++listSeqRef.current;
        return;
      }

      const seq = ++listSeqRef.current;
      setListLoading(true);
      setListError(null);
      try {
        const result = await fetchPrListPayload(
          buildPrListUrl({
            repoPath: props.repoPath,
            stateFilter,
            labelFilter,
            authorFilter,
            searchQuery: props.submittedSearch,
            refresh: forceRefresh,
          })
        );
        if (listSeqRef.current !== seq) return;
        if (!result.ok || !result.ghAvailable || result.error) {
          setGhAvailable(result.ok ? result.ghAvailable : true);
          setPrs([]);
          setSelectedNumber(null);
          setListError(result.error);
          return;
        }
        const updatedAt = formatNowTimeLabel();
        setGhAvailable(true);
        setDetailGhAvailable(true);
        setPrs(result.prs);
        setLastUpdatedAt(updatedAt);
        setCachedPrsList(cacheKey, {
          prs: result.prs,
          ghAvailable: true,
          lastUpdatedAt: updatedAt,
          fetchedAt: Date.now(),
        });
        setSelectedNumber((prev) => selectPrNumber(prev, result.prs));
      } catch {
        if (listSeqRef.current === seq) {
          setPrs([]);
          setSelectedNumber(null);
          setListError("GitHub PR 一覧の取得に失敗しました");
        }
      } finally {
        if (listSeqRef.current === seq) setListLoading(false);
      }
    },
    [props.repoPath, stateFilter, labelFilter, authorFilter, props.submittedSearch, applyCachedPrsIfAny]
  );

  useEffect(() => {
    void fetchPrs();
  }, [fetchPrs]);

  useEffect(() => {
    if (!selectedNumber) {
      setDetail(null);
      setDetailError(null);
      setDetailGhAvailable(true);
      setDetailLoading(false);
      return;
    }
    const forceRefresh = forceRefreshPrNumberRef.current === selectedNumber;
    if (forceRefresh) {
      forceRefreshPrNumberRef.current = null;
    }
    const cached = forceRefresh ? undefined : getCachedPrDetail(props.repoPath, selectedNumber);
    if (cached) {
      setDetailGhAvailable(cached.ghAvailable);
      setDetail(cached.pr);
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
          const res = await fetchPrDetailPayload(
            props.repoPath,
            selectedNumber,
            forceRefresh,
            controller.signal
          );
          if (controller.signal.aborted) return;
          setDetailGhAvailable(res.ghAvailable);
          setDetail(res.pr);
          setDetailError(res.error);
          if (res.ghAvailable && res.pr) {
            setCachedPrDetail(props.repoPath, selectedNumber, {
              pr: res.pr,
              ghAvailable: true,
              error: null,
              fetchedAt: Date.now(),
            });
            if (syncAfterRefreshPrNumberRef.current === selectedNumber) {
              syncAfterRefreshPrNumberRef.current = null;
              onSyncLinkedPrRef.current?.(res.pr);
            }
          }
        } catch {
          if (!controller.signal.aborted && !cached) {
            setDetailError("PR 詳細の取得に失敗しました");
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

  const refreshPrListAndDetail = useCallback(async () => {
    refreshPrDetail();
    await fetchPrs({ forceRefresh: true });
  }, [fetchPrs, refreshPrDetail]);

  const handleListKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (isImeComposingEvent(e) || prs.length === 0) return;
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const curIdx = prs.findIndex((p) => p.number === selectedNumber);
    const nextIdx =
      e.key === "ArrowDown"
        ? Math.min(prs.length - 1, curIdx + 1)
        : Math.max(0, curIdx - 1);
    const target = prs[nextIdx];
    if (target) setSelectedNumber(target.number);
  };

  return (
    <div
      className="gh-issues-split-body"
      style={props.hidden ? { display: "none" } : undefined}
    >
      <aside className="gh-issues-list-pane">
        <div className="gh-issues-filter-panel">
          <div className="gh-issues-state-row">
            <div className="filter-pill-group">
              {(
                [
                  { id: "open", label: "Open" },
                  { id: "merged", label: "Merged" },
                  { id: "closed", label: "Closed" },
                  { id: "all", label: "All" },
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
              onClick={() => void fetchPrs({ forceRefresh: true })}
              disabled={listLoading}
              title="PR 一覧を再取得"
            >
              <IconRefresh />
            </button>
          </div>

          <input
            type="text"
            className="gh-issues-label-input"
            placeholder="ラベルで絞り込み"
            value={labelInput}
            onChange={(e) => setLabelInput(e.target.value)}
          />
          <input
            type="text"
            className="gh-issues-label-input"
            placeholder="作成者で絞り込み (例: Ischca)"
            value={authorInput}
            onChange={(e) => setAuthorInput(e.target.value)}
          />
          {lastUpdatedAt && (
            <div className="gh-issues-counts-bar" data-testid="gh-prs-last-updated">
              <span>{prs.length} 件表示</span>
              <span className="gh-last-updated">
                {listLoading ? "更新中…" : `最終更新 ${lastUpdatedAt}`}
              </span>
            </div>
          )}
        </div>

        <div className="gh-issues-list-scroll" tabIndex={0} onKeyDown={handleListKeyDown}>
          <PrListScrollContent
            sessionIndex={prSessionIndex}
            listLoading={listLoading}
            listError={listError}
            ghAvailable={ghAvailable}
            prs={prs}
            selectedNumber={selectedNumber}
            onSelect={setSelectedNumber}
            onRetry={() => void fetchPrs({ forceRefresh: true })}
            onNavigateToEpicItem={stableNavigateToEpicItem}
            onNavigateToQuickSession={stableNavigateToQuickSession}
          />
        </div>
      </aside>

      <main className="gh-issues-detail-container">
        <GitHubPullRequestDetailPane
          selectedNumber={selectedNumber}
          detail={detail}
          loading={detailLoading}
          error={detailError}
          ghAvailable={ghAvailable && detailGhAvailable}
          listLoading={listLoading}
          listError={listError}
          listEmpty={!listLoading && !listError && ghAvailable && prs.length === 0}
          onRetryList={() => void fetchPrs({ forceRefresh: true })}
          repoPath={props.repoPath}
          metadata={props.metadata}
          onRefreshDetail={refreshPrDetail}
          onRefreshAll={refreshPrListAndDetail}
          epics={props.epics}
          quickSessions={props.quickSessions}
          onLinkPrToSession={props.onLinkPrToSession}
          onUnlinkPrFromSession={props.onUnlinkPrFromSession}
          onSendPrConflictFix={props.onSendPrConflictFix}
          onNavigateToEpicItem={props.onNavigateToEpicItem}
          onNavigateToQuickSession={props.onNavigateToQuickSession}
          onOpenClosingIssue={props.onOpenClosingIssue}
        />
      </main>
    </div>
  );
};
