import React, { useMemo, useState } from "react";
import type { SessionLinkTarget } from "../lib/githubIssues";
import {
  collectPrLinkCandidates,
  findLinkedPrLocations,
} from "../lib/githubPullRequests";
import type {
  EpicGroup,
  GitHubPrDetail,
  QuickStandaloneSession,
} from "../types/kanban";
import { IconBranch, IconChevronDown, IconExternalIde } from "./Icons";
import { MarkdownMessage } from "./MarkdownMessage";

export interface GitHubPullRequestDetailPaneProps {
  selectedNumber: number | null;
  detail: GitHubPrDetail | null;
  loading: boolean;
  error: string | null;
  ghAvailable: boolean;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  onLinkPrToSession: (target: SessionLinkTarget, pr: GitHubPrDetail) => void;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
  onOpenClosingIssue: (issueNumber: number) => void;
}

function formatPrStateBadge(pr: GitHubPrDetail): { label: string; cls: string } {
  if (pr.isDraft) return { label: "Draft", cls: "draft" };
  const up = pr.state.toUpperCase();
  if (up === "MERGED") return { label: "Merged", cls: "merged" };
  if (up === "CLOSED") return { label: "Closed", cls: "closed" };
  return { label: "Open", cls: "open" };
}

const LinkPrSessionPopover: React.FC<{
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  headRefName: string;
  onSelect: (target: SessionLinkTarget) => void;
}> = ({ epics, quickSessions, headRefName, onSelect }) => {
  const [open, setOpen] = useState(false);
  const candidates = useMemo(
    () => collectPrLinkCandidates(epics, quickSessions, headRefName),
    [epics, quickSessions, headRefName]
  );

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="gh-issue-action-btn"
        onClick={() => setOpen((prev) => !prev)}
      >
        <IconBranch />
        <span>セッションに紐付け</span>
        <IconChevronDown />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div
            className="codex-inline-popover gh-issue-epic-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="codex-popover-section-label">紐付け先のセッション</div>
            {candidates.length === 0 ? (
              <div className="codex-issue-empty">セッションがありません</div>
            ) : (
              candidates.slice(0, 20).map((c, idx) => (
                <button
                  key={idx}
                  type="button"
                  className={`codex-popover-option ${c.branchMatches ? "active" : ""}`}
                  onClick={() => {
                    onSelect(c.target);
                    setOpen(false);
                  }}
                >
                  <span>
                    {c.branchMatches ? "★ " : ""}
                    {c.label}
                  </span>
                </button>
              ))
            )}
          </div>
        </>
      )}
    </div>
  );
};

const PrChecksAndFilesSection: React.FC<{ detail: GitHubPrDetail }> = ({ detail }) => (
  <>
    {detail.checks.length > 0 && (
      <section className="gh-pr-section">
        <h3 className="gh-issue-comments-heading">チェック ({detail.checks.length})</h3>
        <div className="gh-pr-checks-list">
          {detail.checks.map((chk, idx) => (
            <div key={`${chk.name}-${idx}`} className="gh-pr-check-row">
              <span className="gh-pr-check-name">{chk.name}</span>
              <span className="gh-pr-check-status">
                {chk.conclusion || chk.status || "PENDING"}
              </span>
              {chk.detailsUrl && (
                <a
                  href={chk.detailsUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="epic-gh-ext-link"
                >
                  <IconExternalIde />
                </a>
              )}
            </div>
          ))}
        </div>
      </section>
    )}

    {detail.files.length > 0 && (
      <section className="gh-pr-section">
        <h3 className="gh-issue-comments-heading">変更ファイル ({detail.files.length})</h3>
        <div className="gh-pr-files-list">
          {detail.files.map((f) => (
            <div key={f.path} className="gh-pr-file-row">
              <span className="gh-pr-file-path">{f.path}</span>
              <span className="header-diff-stat">
                <span className="diff-plus">+{f.additions}</span>{" "}
                <span className="diff-minus">-{f.deletions}</span>
              </span>
            </div>
          ))}
        </div>
      </section>
    )}
  </>
);

const PrReviewsAndCommentsSection: React.FC<{ detail: GitHubPrDetail }> = ({ detail }) => (
  <section className="gh-issue-comments-section">
    {detail.reviews.length > 0 && (
      <>
        <h3 className="gh-issue-comments-heading">レビュー ({detail.reviews.length})</h3>
        <div className="gh-issue-comments-list">
          {detail.reviews.map((r, idx) => (
            <div key={`${r.author}-${idx}`} className="gh-issue-comment-card">
              <div className="gh-issue-comment-meta">
                <span className="gh-issue-comment-author">{r.author || "reviewer"}</span>
                <span className="gh-pr-review-pill">{r.state}</span>
                {r.submittedAt && (
                  <span className="gh-issue-meta-muted">{r.submittedAt.slice(0, 10)}</span>
                )}
              </div>
              {r.body && <MarkdownMessage text={r.body} />}
            </div>
          ))}
        </div>
      </>
    )}

    <h3 className="gh-issue-comments-heading">コメント ({detail.comments.length})</h3>
    {detail.comments.length === 0 ? (
      <div className="gh-issue-comments-empty">コメントはありません</div>
    ) : (
      <div className="gh-issue-comments-list">
        {detail.comments.map((c) => (
          <div key={c.id} className="gh-issue-comment-card">
            <div className="gh-issue-comment-meta">
              <span className="gh-issue-comment-author">{c.author || "unknown"}</span>
              {c.createdAt && (
                <span className="gh-issue-meta-muted">{c.createdAt.slice(0, 10)}</span>
              )}
            </div>
            <MarkdownMessage text={c.body} />
          </div>
        ))}
      </div>
    )}
  </section>
);

const PrDetailMetaRow: React.FC<{ detail: GitHubPrDetail }> = ({ detail }) => {
  const badge = formatPrStateBadge(detail);
  return (
    <div className="gh-issue-detail-meta-top">
      <span className={`gh-issue-state-pill ${badge.cls}`}>{badge.label}</span>
      <span className="gh-issue-number-label">{detail.code}</span>
      <span className="gh-issue-meta-muted">
        {detail.headRefName} → {detail.baseRefName}
      </span>
      {detail.author && <span className="gh-issue-meta-muted">by {detail.author}</span>}
      {detail.reviewDecision && (
        <span className="gh-pr-review-pill">{detail.reviewDecision}</span>
      )}
      {detail.url && (
        <a
          href={detail.url}
          target="_blank"
          rel="noopener noreferrer"
          className="gh-issue-github-btn"
        >
          <IconExternalIde />
          <span>GitHubで開く</span>
        </a>
      )}
    </div>
  );
};

export const GitHubPullRequestDetailPane: React.FC<GitHubPullRequestDetailPaneProps> = (
  props
) => {
  const { detail, epics, quickSessions } = props;

  const locations = useMemo(
    () =>
      detail
        ? findLinkedPrLocations(epics, quickSessions, detail.number, detail.headRefName)
        : { epicMatches: [], quickMatches: [] },
    [detail, epics, quickSessions]
  );

  if (!props.selectedNumber) {
    return (
      <div className="gh-issues-detail-empty">
        <IconBranch />
        <p>左の一覧から PR を選択してください</p>
      </div>
    );
  }
  if (props.loading) {
    return <div className="gh-issues-detail-empty">PR #{props.selectedNumber} を読み込み中...</div>;
  }
  if (!props.ghAvailable || props.error || !detail) {
    return (
      <div className="gh-issues-detail-empty">
        <p>{props.error || "PR の詳細を取得できませんでした"}</p>
      </div>
    );
  }

  const hasLinked = locations.epicMatches.length > 0 || locations.quickMatches.length > 0;

  return (
    <div className="gh-issue-detail-pane">
      <header className="gh-issue-detail-header">
        <PrDetailMetaRow detail={detail} />

        <h2 className="gh-issue-detail-title">{detail.title}</h2>

        {detail.closingIssues.length > 0 && (
          <div className="gh-issue-linked-bar">
            {detail.closingIssues.map((num) => (
              <button
                key={num}
                type="button"
                className="gh-issue-linked-chip"
                onClick={() => props.onOpenClosingIssue(num)}
              >
                <span>Fixes #{num}（Issueを開く）</span>
              </button>
            ))}
          </div>
        )}

        <div className="gh-issue-detail-actions">
          {!hasLinked && (
            <LinkPrSessionPopover
              epics={epics}
              quickSessions={quickSessions}
              headRefName={detail.headRefName}
              onSelect={(target) => props.onLinkPrToSession(target, detail)}
            />
          )}
          {locations.epicMatches.map((m) => (
            <button
              key={`${m.epicId}:${m.itemId}`}
              type="button"
              className="gh-issue-linked-chip"
              onClick={() => props.onNavigateToEpicItem(m.epicId, m.itemId)}
            >
              <span>紐づき中: {m.epicName} へ移動</span>
            </button>
          ))}
          {locations.quickMatches.map((q) => (
            <button
              key={q.quickId}
              type="button"
              className="gh-issue-linked-chip"
              onClick={() => props.onNavigateToQuickSession(q.quickId)}
            >
              <span>Quickセッション「{q.title}」へ移動</span>
            </button>
          ))}
        </div>
      </header>

      <section className="gh-issue-detail-body-section">
        <MarkdownMessage text={detail.body.trim() || "（本文なし）"} />
      </section>

      <PrChecksAndFilesSection detail={detail} />
      <PrReviewsAndCommentsSection detail={detail} />
    </div>
  );
};
