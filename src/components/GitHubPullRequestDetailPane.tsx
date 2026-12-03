import React, { useEffect, useMemo, useState } from "react";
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
import {
  GitHubPullRequestDetailTabs,
  type PrDetailTabId,
} from "./GitHubPullRequestDetailTabs";
import { IconBranch, IconChevronDown, IconExternalIde } from "./Icons";

export interface GitHubPullRequestDetailPaneProps {
  selectedNumber: number | null;
  detail: GitHubPrDetail | null;
  loading: boolean;
  error: string | null;
  ghAvailable: boolean;
  repoPath: string;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  onLinkPrToSession: (target: SessionLinkTarget, pr: GitHubPrDetail) => void;
  onUnlinkPrFromSession?: ((target: SessionLinkTarget) => void) | undefined;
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
  label: string;
  onSelect: (target: SessionLinkTarget) => void;
}> = ({ epics, quickSessions, headRefName, label, onSelect }) => {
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
        <span>{label}</span>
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

const PrDetailMetaRow: React.FC<{ detail: GitHubPrDetail }> = ({ detail }) => {
  const badge = formatPrStateBadge(detail);
  return (
    <div className="gh-issue-detail-meta-top">
      <span className={`gh-issue-state-pill ${badge.cls}`}>{badge.label}</span>
      <span className="gh-issue-number-label">{detail.code}</span>
      <span className="gh-issue-meta-muted">
        {detail.headRefName} → {detail.baseRefName}
      </span>
      {detail.author && <span className="gh-issue-meta-muted">作成: @{detail.author}</span>}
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
  const [activeTab, setActiveTab] = useState<PrDetailTabId>("conversation");

  useEffect(() => {
    setActiveTab("conversation");
  }, [props.selectedNumber]);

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

        <div className="gh-issue-detail-tags">
          <span className="gh-issue-assignee-pill">
            {detail.assignees.length > 0
              ? `担当: @${detail.assignees.join(", @")}`
              : "担当: 未割り当て"}
          </span>
        </div>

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
          <LinkPrSessionPopover
            epics={epics}
            quickSessions={quickSessions}
            headRefName={detail.headRefName}
            label={hasLinked ? "紐付け先を変更" : "セッションに紐付け"}
            onSelect={(target) => props.onLinkPrToSession(target, detail)}
          />
          {locations.epicMatches.map((m) => (
            <React.Fragment key={`${m.epicId}:${m.itemId}`}>
              <button
                type="button"
                className="gh-issue-linked-chip"
                onClick={() => props.onNavigateToEpicItem(m.epicId, m.itemId)}
              >
                <span>紐づき中: {m.epicName} へ移動</span>
              </button>
              {props.onUnlinkPrFromSession && (
                <button
                  type="button"
                  className="gh-issue-action-btn"
                  onClick={() =>
                    props.onUnlinkPrFromSession?.({
                      kind: "epic_sub_item",
                      epicId: m.epicId,
                      itemId: m.itemId,
                    })
                  }
                >
                  解除
                </button>
              )}
            </React.Fragment>
          ))}
          {locations.quickMatches.map((q) => (
            <React.Fragment key={q.quickId}>
              <button
                type="button"
                className="gh-issue-linked-chip"
                onClick={() => props.onNavigateToQuickSession(q.quickId)}
              >
                <span>Quickセッション「{q.title}」へ移動</span>
              </button>
              {props.onUnlinkPrFromSession && (
                <button
                  type="button"
                  className="gh-issue-action-btn"
                  onClick={() =>
                    props.onUnlinkPrFromSession?.({
                      kind: "quick",
                      quickId: q.quickId,
                    })
                  }
                >
                  解除
                </button>
              )}
            </React.Fragment>
          ))}
        </div>
      </header>

      <GitHubPullRequestDetailTabs
        detail={detail}
        repoPath={props.repoPath}
        activeTab={activeTab}
        onChangeTab={setActiveTab}
      />
    </div>
  );
};
