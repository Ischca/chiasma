import React, { useEffect, useMemo, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  formatClosedIssueStateLabel,
  parseGitHubIssueDetailResponse,
} from "../lib/githubIssues";
import {
  parseGitHubPrDetailResponse,
  parseGitHubPrListResponse,
} from "../lib/githubPullRequests";
import { isImeComposingEvent } from "../lib/ime";
import { readJsonRecord } from "../lib/workspaceGuards";
import type {
  GitHubIssueDetail,
  GitHubPrCheck,
  GitHubPrDetail,
  GitHubPrSummaryItem,
  LinkedGitHubIssue,
  LinkedPrInfo,
} from "../types/kanban";
import { StandaloneIssuePickerPopover } from "./ComposerIssuePicker";
import {
  IconBranch,
  IconCheck,
  IconChevronDown,
  IconClose,
  IconEpic,
  IconExternalIde,
  IconIssue,
  IconRefresh,
} from "./Icons";

export interface SessionGitHubMenuPaneProps {
  repoPath: string;
  worktreeBranch: string;
  issueNumber?: number | undefined;
  issueUrl?: string | undefined;
  issueLabels?: string[] | undefined;
  issueState?: string | undefined;
  linkedPr?: LinkedPrInfo | undefined;
  activeEpic?: { id: string; name: string } | undefined;
  onClose: () => void;
  onLinkIssue: (issue: LinkedGitHubIssue) => void;
  onUnlinkIssue: () => void;
  onLinkPr: (
    pr: Pick<GitHubPrDetail, "number" | "url" | "state" | "isDraft" | "reviewDecision">
  ) => void;
  onUnlinkPr: () => void;
  onOpenIssueInView: (issueNumber: number) => void;
  onOpenPrInView: (prNumber: number) => void;
  onNavigateToEpic?: ((epicId: string) => void) | undefined;
}

const PASSED_CHECK_CONCLUSIONS = new Set(["SUCCESS", "NEUTRAL", "SKIPPED"]);
const FAILED_CHECK_CONCLUSIONS = new Set(["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED"]);

function summarizePrChecks(checks: GitHubPrCheck[]): string {
  if (checks.length === 0) return "チェックなし";
  let passed = 0;
  let failed = 0;
  let pending = 0;
  for (const c of checks) {
    const conc = (c.conclusion || c.status || "").toUpperCase();
    if (PASSED_CHECK_CONCLUSIONS.has(conc)) passed++;
    else if (FAILED_CHECK_CONCLUSIONS.has(conc)) failed++;
    else pending++;
  }
  const parts: string[] = [];
  if (passed > 0) parts.push(`成功 ${passed}`);
  if (failed > 0) parts.push(`失敗 ${failed}`);
  if (pending > 0) parts.push(`実行中 ${pending}`);
  return parts.join(" · ") || `${checks.length}件`;
}

function formatPrBadge(pr: { state: string; isDraft?: boolean | undefined }): {
  label: string;
  cls: string;
} {
  if (pr.isDraft) return { label: "Draft", cls: "draft" };
  const up = pr.state.toUpperCase();
  if (up === "MERGED") return { label: "Merged", cls: "merged" };
  if (up === "CLOSED") return { label: "Closed", cls: "closed" };
  return { label: "Open", cls: "open" };
}

const SessionPrPickerPopover: React.FC<{
  repoPath: string;
  worktreeBranch: string;
  linkedPrNumber?: number | undefined;
  label: string;
  onSelectPr: (
    pr: Pick<GitHubPrDetail, "number" | "url" | "state" | "isDraft" | "reviewDecision">
  ) => void;
}> = ({ repoPath, worktreeBranch, linkedPrNumber, label, onSelectPr }) => {
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [prs, setPrs] = useState<GitHubPrSummaryItem[]>([]);
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);

  const loadPrs = async () => {
    setLoading(true);
    setError(null);
    try {
      const qs = new URLSearchParams();
      if (repoPath) qs.set("repo_path", repoPath);
      qs.set("state", "all");
      qs.set("limit", "30");
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/github/prs?${qs.toString()}`);
      const data = await readJsonRecord(res);
      const parsed = parseGitHubPrListResponse(data);
      if (!parsed.ghAvailable) {
        setError("gh CLI が利用できません");
        setPrs([]);
      } else {
        setPrs(parsed.prs);
      }
    } catch {
      setError("PR一覧の取得に失敗しました");
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    if (!open) return;
    void loadPrs();
  }, [open, repoPath]);

  const sortedPrs = useMemo(() => {
    const q = query.trim().toLowerCase();
    const filtered = q
      ? prs.filter(
          (p) =>
            p.title.toLowerCase().includes(q) ||
            `#${p.number}`.includes(q) ||
            p.headRefName.toLowerCase().includes(q)
        )
      : prs;
    return [...filtered].sort((a, b) => {
      const aMatch = Boolean(worktreeBranch && a.headRefName === worktreeBranch);
      const bMatch = Boolean(worktreeBranch && b.headRefName === worktreeBranch);
      return Number(bMatch) - Number(aMatch);
    });
  }, [prs, query, worktreeBranch]);

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="session-gh-menu-btn"
        onClick={() => setOpen((prev) => !prev)}
      >
        <IconBranch />
        <span>{label}</span>
        <IconChevronDown />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div
            className="codex-inline-popover session-gh-pr-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="codex-issue-search-row">
              <input
                type="text"
                className="codex-issue-search-input"
                placeholder="PR番号・タイトルで検索"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposingEvent(e)) return;
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    setOpen(false);
                  }
                }}
              />
              <button
                type="button"
                className="codex-issue-refresh-btn"
                title="PR一覧を再取得"
                onClick={() => void loadPrs()}
              >
                <IconRefresh />
              </button>
            </div>
            <div className="codex-issue-list">
              {loading ? (
                <div className="codex-issue-empty">読み込み中...</div>
              ) : error ? (
                <div className="codex-issue-empty">{error}</div>
              ) : sortedPrs.length === 0 ? (
                <div className="codex-issue-empty">該当する PR はありません</div>
              ) : (
                sortedPrs.map((p) => {
                  const branchMatches = Boolean(
                    worktreeBranch && p.headRefName === worktreeBranch
                  );
                  const isCurrent = linkedPrNumber === p.number;
                  return (
                    <button
                      key={p.number}
                      type="button"
                      className={`codex-popover-option ${isCurrent ? "active" : ""}`}
                      onClick={() => {
                        onSelectPr(p);
                        setOpen(false);
                      }}
                    >
                      <span className="session-gh-pr-option-text">
                        {branchMatches ? "★ " : ""}#{p.number} {p.title}
                      </span>
                      {isCurrent && (
                        <span className="codex-check">
                          <IconCheck />
                        </span>
                      )}
                    </button>
                  );
                })
              )}
            </div>
          </div>
        </>
      )}
    </div>
  );
};

const MenuIssueCard: React.FC<{
  repoPath: string;
  issueNumber: number;
  issueUrl?: string | undefined;
  issueLabels?: string[] | undefined;
  issueDetail: GitHubIssueDetail | null;
  onLinkIssue: (issue: LinkedGitHubIssue) => void;
  onUnlinkIssue: () => void;
  onOpenIssueInView: (issueNumber: number) => void;
}> = (props) => {
  const [pickerOpen, setPickerOpen] = useState(false);
  const { issueNumber, issueDetail } = props;
  const resolvedUrl = issueDetail?.url ?? props.issueUrl ?? "";
  const labelNames = issueDetail
    ? issueDetail.labels.map((l) => l.name)
    : (props.issueLabels ?? []);
  const assigneeText = !issueDetail
    ? "詳細を取得中..."
    : issueDetail.assignees.length > 0
      ? `担当: @${issueDetail.assignees.join(", @")}`
      : "担当: 未割り当て";

  return (
    <div className="session-gh-menu-card">
      <div className="session-gh-menu-item-title">
        <span className="gh-issue-number-label">#{issueNumber}</span>
        <span>{issueDetail?.title || `Issue #${issueNumber}`}</span>
      </div>
      <div className="session-gh-menu-meta-line">{assigneeText}</div>
      {labelNames.length > 0 && (
        <div className="gh-issue-row-labels">
          {labelNames.slice(0, 6).map((name) => (
            <span key={name} className="gh-issue-label-pill compact">
              {name}
            </span>
          ))}
        </div>
      )}
      <div className="session-gh-menu-actions">
        <button
          type="button"
          className="session-gh-menu-btn"
          onClick={() => props.onOpenIssueInView(issueNumber)}
        >
          Issue画面で開く
        </button>
        {resolvedUrl && (
          <a
            href={resolvedUrl}
            target="_blank"
            rel="noopener noreferrer"
            className="session-gh-menu-btn"
          >
            <IconExternalIde />
            <span>GitHubで開く</span>
          </a>
        )}
        <StandaloneIssuePickerPopover
          repoPath={props.repoPath}
          isOpen={pickerOpen}
          onToggle={() => setPickerOpen((prev) => !prev)}
          onClose={() => setPickerOpen(false)}
          linkedIssueNumber={issueNumber}
          onSelectIssue={props.onLinkIssue}
          label="変更"
          title="紐付ける Issue を変更"
          buttonClassName="session-gh-menu-btn"
          popoverClassName="codex-inline-popover codex-issue-popover drop-down align-right"
        />
        <button
          type="button"
          className="session-gh-menu-btn danger"
          onClick={props.onUnlinkIssue}
        >
          解除
        </button>
      </div>
    </div>
  );
};

const MenuIssueSection: React.FC<{
  repoPath: string;
  issueNumber?: number | undefined;
  issueUrl?: string | undefined;
  issueLabels?: string[] | undefined;
  issueState?: string | undefined;
  issueDetail: GitHubIssueDetail | null;
  onLinkIssue: (issue: LinkedGitHubIssue) => void;
  onUnlinkIssue: () => void;
  onOpenIssueInView: (issueNumber: number) => void;
}> = (props) => {
  const [pickerOpen, setPickerOpen] = useState(false);
  const { issueNumber, issueDetail } = props;
  const resolvedState = issueDetail?.state ?? props.issueState ?? "OPEN";
  const isClosed = resolvedState.toUpperCase() === "CLOSED";

  return (
    <section className="session-gh-menu-section">
      <div className="session-gh-menu-section-head">
        <span className="session-gh-menu-section-title">
          <IconIssue />
          <span>Issue</span>
        </span>
        {issueNumber ? (
          <span className={`gh-issue-state-pill ${isClosed ? "closed" : "open"}`}>
            {formatClosedIssueStateLabel(resolvedState, issueDetail?.stateReason)}
          </span>
        ) : null}
      </div>

      {!issueNumber ? (
        <div className="session-gh-menu-empty-row">
          <span className="gh-issue-meta-muted">未紐付け</span>
          <StandaloneIssuePickerPopover
            repoPath={props.repoPath}
            isOpen={pickerOpen}
            onToggle={() => setPickerOpen((prev) => !prev)}
            onClose={() => setPickerOpen(false)}
            onSelectIssue={props.onLinkIssue}
            label="Issueを紐づけ"
            title="GitHub Issue を紐づけ"
            buttonClassName="session-gh-menu-btn"
            popoverClassName="codex-inline-popover codex-issue-popover drop-down align-right"
          />
        </div>
      ) : (
        <MenuIssueCard
          repoPath={props.repoPath}
          issueNumber={issueNumber}
          issueUrl={props.issueUrl}
          issueLabels={props.issueLabels}
          issueDetail={issueDetail}
          onLinkIssue={props.onLinkIssue}
          onUnlinkIssue={props.onUnlinkIssue}
          onOpenIssueInView={props.onOpenIssueInView}
        />
      )}
    </section>
  );
};

const MenuPrCard: React.FC<{
  repoPath: string;
  worktreeBranch: string;
  linkedPr: LinkedPrInfo;
  prDetail: GitHubPrDetail | null;
  onLinkPr: SessionGitHubMenuPaneProps["onLinkPr"];
  onUnlinkPr: () => void;
  onOpenPrInView: (prNumber: number) => void;
}> = ({ repoPath, worktreeBranch, linkedPr, prDetail, onLinkPr, onUnlinkPr, onOpenPrInView }) => {
  const reviewDecision = prDetail?.reviewDecision || linkedPr.reviewDecision || "";
  const resolvedUrl = prDetail?.url || linkedPr.url || "";
  return (
    <div className="session-gh-menu-card">
      <div className="session-gh-menu-item-title">
        <span className="gh-issue-number-label">#{linkedPr.number}</span>
        <span>{prDetail?.title || `PR #${linkedPr.number}`}</span>
      </div>
      <div className="session-gh-menu-meta-line">
        {reviewDecision && <span className="gh-pr-review-pill">{reviewDecision}</span>}
        <span>{prDetail ? summarizePrChecks(prDetail.checks) : "チェック確認中..."}</span>
      </div>
      <div className="session-gh-menu-actions">
        <button
          type="button"
          className="session-gh-menu-btn"
          onClick={() => onOpenPrInView(linkedPr.number)}
        >
          PR画面で開く
        </button>
        {resolvedUrl && (
          <a
            href={resolvedUrl}
            target="_blank"
            rel="noopener noreferrer"
            className="session-gh-menu-btn"
          >
            <IconExternalIde />
            <span>GitHubで開く</span>
          </a>
        )}
        <SessionPrPickerPopover
          repoPath={repoPath}
          worktreeBranch={worktreeBranch}
          linkedPrNumber={linkedPr.number}
          label="付け替え"
          onSelectPr={onLinkPr}
        />
        <button type="button" className="session-gh-menu-btn danger" onClick={onUnlinkPr}>
          解除
        </button>
      </div>
    </div>
  );
};

const MenuPrSection: React.FC<{
  repoPath: string;
  worktreeBranch: string;
  linkedPr?: LinkedPrInfo | undefined;
  prDetail: GitHubPrDetail | null;
  onLinkPr: SessionGitHubMenuPaneProps["onLinkPr"];
  onUnlinkPr: () => void;
  onOpenPrInView: (prNumber: number) => void;
}> = (props) => {
  const { linkedPr, prDetail } = props;
  const badge = linkedPr ? formatPrBadge(prDetail ?? linkedPr) : null;

  return (
    <section className="session-gh-menu-section">
      <div className="session-gh-menu-section-head">
        <span className="session-gh-menu-section-title">
          <IconBranch />
          <span>Pull Request</span>
        </span>
        {badge && <span className={`gh-issue-state-pill ${badge.cls}`}>{badge.label}</span>}
      </div>

      {!linkedPr ? (
        <div className="session-gh-menu-empty-row">
          <span className="gh-issue-meta-muted">未紐付け</span>
          <SessionPrPickerPopover
            repoPath={props.repoPath}
            worktreeBranch={props.worktreeBranch}
            label="紐付け"
            onSelectPr={props.onLinkPr}
          />
        </div>
      ) : (
        <MenuPrCard
          repoPath={props.repoPath}
          worktreeBranch={props.worktreeBranch}
          linkedPr={linkedPr}
          prDetail={prDetail}
          onLinkPr={props.onLinkPr}
          onUnlinkPr={props.onUnlinkPr}
          onOpenPrInView={props.onOpenPrInView}
        />
      )}
    </section>
  );
};

export const SessionGitHubMenuPane: React.FC<SessionGitHubMenuPaneProps> = (props) => {
  const [issueDetail, setIssueDetail] = useState<GitHubIssueDetail | null>(null);
  const [prDetail, setPrDetail] = useState<GitHubPrDetail | null>(null);

  useEffect(() => {
    if (!props.issueNumber) {
      setIssueDetail(null);
      return;
    }
    let cancelled = false;
    const qs = new URLSearchParams();
    if (props.repoPath) qs.set("repo_path", props.repoPath);
    qs.set("number", String(props.issueNumber));
    void apiFetch(`${BRIDGE_BASE_URL}/api/github/issue?${qs.toString()}`)
      .then((res) => readJsonRecord(res))
      .then((data) => {
        if (cancelled) return;
        const parsed = parseGitHubIssueDetailResponse(data);
        setIssueDetail(parsed.issue);
      })
      .catch(() => {
        if (!cancelled) setIssueDetail(null);
      });
    return () => {
      cancelled = true;
    };
  }, [props.repoPath, props.issueNumber, props.issueState, props.issueLabels]);

  useEffect(() => {
    if (!props.linkedPr?.number) {
      setPrDetail(null);
      return;
    }
    let cancelled = false;
    const qs = new URLSearchParams();
    if (props.repoPath) qs.set("repo_path", props.repoPath);
    qs.set("number", String(props.linkedPr.number));
    void apiFetch(`${BRIDGE_BASE_URL}/api/github/pr?${qs.toString()}`)
      .then((res) => readJsonRecord(res))
      .then((data) => {
        if (cancelled) return;
        const parsed = parseGitHubPrDetailResponse(data);
        setPrDetail(parsed.pr);
      })
      .catch(() => {
        if (!cancelled) setPrDetail(null);
      });
    return () => {
      cancelled = true;
    };
  }, [
    props.repoPath,
    props.linkedPr?.number,
    props.linkedPr?.state,
    props.linkedPr?.isDraft,
    props.linkedPr?.reviewDecision,
  ]);

  return (
    <aside className="session-github-menu-pane" aria-label="セッションGitHub連携メニュー">
      <div className="session-gh-menu-header">
        <span className="session-gh-menu-title">GitHub連携・所属</span>
        <button
          type="button"
          className="header-ghost-icon-btn"
          onClick={props.onClose}
          title="メニューを閉じる"
          aria-label="メニューを閉じる"
        >
          <IconClose />
        </button>
      </div>

      <div className="session-gh-menu-body">
        <MenuIssueSection
          repoPath={props.repoPath}
          issueNumber={props.issueNumber}
          issueUrl={props.issueUrl}
          issueLabels={props.issueLabels}
          issueState={props.issueState}
          issueDetail={issueDetail}
          onLinkIssue={props.onLinkIssue}
          onUnlinkIssue={props.onUnlinkIssue}
          onOpenIssueInView={props.onOpenIssueInView}
        />

        <MenuPrSection
          repoPath={props.repoPath}
          worktreeBranch={props.worktreeBranch}
          linkedPr={props.linkedPr}
          prDetail={prDetail}
          onLinkPr={props.onLinkPr}
          onUnlinkPr={props.onUnlinkPr}
          onOpenPrInView={props.onOpenPrInView}
        />

        <section className="session-gh-menu-section">
          <div className="session-gh-menu-section-head">
            <span className="session-gh-menu-section-title">
              <IconEpic />
              <span>所属 Epic</span>
            </span>
          </div>
          {props.activeEpic ? (
            <div className="session-gh-menu-card">
              <div className="session-gh-menu-item-title">{props.activeEpic.name}</div>
              {props.onNavigateToEpic && (
                <div className="session-gh-menu-actions">
                  <button
                    type="button"
                    className="session-gh-menu-btn"
                    onClick={() => {
                      if (props.activeEpic) props.onNavigateToEpic?.(props.activeEpic.id);
                    }}
                  >
                    Epicボードへ移動
                  </button>
                </div>
              )}
            </div>
          ) : (
            <div className="session-gh-menu-empty-row">
              <span className="gh-issue-meta-muted">単発セッション（Epic未所属）</span>
            </div>
          )}
        </section>
      </div>
    </aside>
  );
};
