import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import type { SessionLinkTarget } from "../lib/githubIssues";
import {
  parseGitHubPrDetailResponse,
  parseGitHubPrListResponse,
} from "../lib/githubPullRequests";
import { isImeComposingEvent } from "../lib/ime";
import { buildPrSessionIndex, type LinkedSessionRef } from "../lib/sessionLinkDisplay";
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
  initialPrNumber?: { number: number; seq: number } | null | undefined;
  onLinkPrToSession: (target: SessionLinkTarget, pr: GitHubPrDetail) => void;
  onUnlinkPrFromSession?: ((target: SessionLinkTarget, prNumber: number) => void) | undefined;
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
}): string {
  const qs = new URLSearchParams();
  if (params.repoPath) qs.set("repo_path", params.repoPath);
  qs.set("state", params.stateFilter);
  if (params.labelFilter.trim()) qs.set("label", params.labelFilter.trim());
  if (params.authorFilter.trim()) qs.set("author", params.authorFilter.trim());
  if (params.searchQuery.trim()) qs.set("search", params.searchQuery.trim());
  qs.set("limit", "50");
  return `${BRIDGE_BASE_URL}/api/github/prs?${qs.toString()}`;
}

function buildPrDetailUrl(repoPath: string, number: number): string {
  const qs = new URLSearchParams();
  if (repoPath) qs.set("repo_path", repoPath);
  qs.set("number", String(number));
  return `${BRIDGE_BASE_URL}/api/github/pr?${qs.toString()}`;
}

function resolvePrDotClass(pr: GitHubPrSummaryItem): string {
  if (pr.isDraft) return "draft";
  const up = pr.state.toUpperCase();
  if (up === "MERGED") return "merged";
  if (up === "CLOSED") return "closed";
  return "open";
}

const PrListRow: React.FC<
  {
    pr: GitHubPrSummaryItem;
    selected: boolean;
    onSelect: (num: number) => void;
    sessions: readonly LinkedSessionRef[] | undefined;
  } & SessionNavigationHandlers
> = ({ pr, selected, onSelect, sessions, onNavigateToEpicItem, onNavigateToQuickSession }) => (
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
);

export const GitHubPullRequestsPane: React.FC<GitHubPullRequestsPaneProps> = (props) => {
  const prSessionIndex = useMemo(
    () => buildPrSessionIndex(props.epics, props.quickSessions),
    [props.epics, props.quickSessions]
  );
  const [stateFilter, setStateFilter] = useState<PrStateFilter>("open");
  const [labelFilter, setLabelFilter] = useState("");
  const [authorFilter, setAuthorFilter] = useState("");
  const [prs, setPrs] = useState<GitHubPrSummaryItem[]>([]);
  const [ghAvailable, setGhAvailable] = useState(true);
  const [listLoading, setListLoading] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const [lastUpdatedAt, setLastUpdatedAt] = useState<string | null>(null);

  const [selectedNumber, setSelectedNumber] = useState<number | null>(null);
  const [detail, setDetail] = useState<GitHubPrDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [detailGhAvailable, setDetailGhAvailable] = useState(true);
  const [detailRefreshSeq, setDetailRefreshSeq] = useState(0);
  const listSeqRef = useRef(0);
  const onSyncLinkedPrRef = useRef(props.onSyncLinkedPr);
  onSyncLinkedPrRef.current = props.onSyncLinkedPr;

  const refreshPrDetail = useCallback(() => {
    setDetailRefreshSeq((seq) => seq + 1);
  }, []);

  useEffect(() => {
    if (!props.initialPrNumber) return;
    setStateFilter("all");
    setSelectedNumber(props.initialPrNumber.number);
  }, [props.initialPrNumber]);

  const fetchPrs = useCallback(async () => {
    const seq = ++listSeqRef.current;
    setListLoading(true);
    setListError(null);
    try {
      const url = buildPrListUrl({
        repoPath: props.repoPath,
        stateFilter,
        labelFilter,
        authorFilter,
        searchQuery: props.submittedSearch,
      });
      const res = await apiFetch(url);
      const data = await readJsonRecord(res);
      if (listSeqRef.current !== seq) return;
      if (!res.ok || !data) {
        setPrs([]);
        setSelectedNumber(null);
        setListError("GitHub PR 一覧の取得に失敗しました");
        return;
      }
      const parsed = parseGitHubPrListResponse(data);
      setGhAvailable(parsed.ghAvailable);
      if (!parsed.ghAvailable) {
        setPrs([]);
        setSelectedNumber(null);
        return;
      }
      setDetailGhAvailable(true);
      if (parsed.note && parsed.prs.length === 0) {
        setPrs([]);
        setSelectedNumber(null);
        setListError(parsed.note);
        return;
      }
      setPrs(parsed.prs);
      setLastUpdatedAt(
        new Date().toLocaleTimeString("ja-JP", { hour: "2-digit", minute: "2-digit", second: "2-digit" })
      );
      setSelectedNumber((prev) => {
        if (prev && parsed.prs.some((p) => p.number === prev)) return prev;
        return parsed.prs[0]?.number ?? null;
      });
    } catch {
      if (listSeqRef.current === seq) {
        setPrs([]);
        setSelectedNumber(null);
        setListError("GitHub PR 一覧の取得に失敗しました");
      }
    } finally {
      if (listSeqRef.current === seq) {
        setListLoading(false);
      }
    }
  }, [props.repoPath, stateFilter, labelFilter, authorFilter, props.submittedSearch]);

  useEffect(() => {
    void fetchPrs();
  }, [fetchPrs]);

  useEffect(() => {
    setDetail(null);
    setDetailError(null);
    setDetailGhAvailable(true);
    if (!selectedNumber) {
      setDetailLoading(false);
      return;
    }
    const controller = new AbortController();
    setDetailLoading(true);
    void (async () => {
      try {
        const res = await apiFetch(buildPrDetailUrl(props.repoPath, selectedNumber), {
          signal: controller.signal,
        });
        const data = await readJsonRecord(res);
        if (controller.signal.aborted) return;
        const parsed = parseGitHubPrDetailResponse(data);
        setDetailGhAvailable(parsed.ghAvailable);
        setDetail(parsed.pr);
        if (!parsed.ghAvailable) {
          setDetailError(parsed.note || "gh CLI が利用できないか未認証です");
        } else if (!parsed.pr) {
          setDetailError(parsed.error || parsed.note || "PR を取得できませんでした");
        }
      } catch {
        if (!controller.signal.aborted) setDetailError("PR 詳細の取得に失敗しました");
      } finally {
        if (!controller.signal.aborted) setDetailLoading(false);
      }
    })();
    return () => {
      controller.abort();
    };
  }, [props.repoPath, selectedNumber, detailRefreshSeq]);

  useEffect(() => {
    if (detail && detailRefreshSeq > 0) {
      onSyncLinkedPrRef.current?.(detail);
    }
  }, [detail, detailRefreshSeq]);

  const refreshPrListAndDetail = useCallback(async () => {
    refreshPrDetail();
    await fetchPrs();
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
    <div className="gh-issues-split-body">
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
              onClick={() => void fetchPrs()}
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
            value={labelFilter}
            onChange={(e) => setLabelFilter(e.target.value)}
          />
          <input
            type="text"
            className="gh-issues-label-input"
            placeholder="作成者で絞り込み (例: Ischca)"
            value={authorFilter}
            onChange={(e) => setAuthorFilter(e.target.value)}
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
          {listLoading && prs.length === 0 ? (
            <div className="gh-issues-list-empty" data-testid="gh-prs-list-loading">
              PR 一覧を読み込み中...
            </div>
          ) : listError ? (
            <div className="gh-issues-list-empty" data-testid="gh-prs-list-error">
              <p>{listError}</p>
              <button
                type="button"
                className="btn-secondary-sm"
                data-testid="gh-prs-list-retry"
                style={{ outline: "none", marginTop: 8 }}
                onClick={() => void fetchPrs()}
              >
                再試行
              </button>
            </div>
          ) : !ghAvailable ? (
            <div className="gh-issues-list-empty" data-testid="gh-prs-list-unauth">
              <IconBranch />
              <p>gh CLI が利用できないか、GitHub に未認証です</p>
              <button
                type="button"
                className="btn-secondary-sm"
                data-testid="gh-prs-list-retry"
                style={{ outline: "none", marginTop: 8 }}
                onClick={() => void fetchPrs()}
              >
                再試行
              </button>
            </div>
          ) : prs.length === 0 ? (
            <div className="gh-issues-list-empty" data-testid="gh-prs-list-empty">
              該当する PR はありません
            </div>
          ) : (
            prs.map((pr) => (
              <PrListRow
                key={pr.number}
                pr={pr}
                selected={selectedNumber === pr.number}
                onSelect={setSelectedNumber}
                sessions={prSessionIndex.get(pr.number)}
                onNavigateToEpicItem={props.onNavigateToEpicItem}
                onNavigateToQuickSession={props.onNavigateToQuickSession}
              />
            ))
          )}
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
          onRetryList={() => void fetchPrs()}
          repoPath={props.repoPath}
          metadata={props.metadata}
          onRefreshDetail={refreshPrDetail}
          onRefreshAll={refreshPrListAndDetail}
          epics={props.epics}
          quickSessions={props.quickSessions}
          onLinkPrToSession={props.onLinkPrToSession}
          onUnlinkPrFromSession={props.onUnlinkPrFromSession}
          onNavigateToEpicItem={props.onNavigateToEpicItem}
          onNavigateToQuickSession={props.onNavigateToQuickSession}
          onOpenClosingIssue={props.onOpenClosingIssue}
        />
      </main>
    </div>
  );
};
