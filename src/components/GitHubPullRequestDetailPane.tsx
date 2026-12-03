import React, { useEffect, useMemo, useState } from "react";
import {
  formatBranchDeleteNotice,
  postGitHubAction,
  type BranchDeleteNotice,
} from "../lib/githubActions";
import type { SessionLinkTarget } from "../lib/githubIssues";
import {
  collectPrLinkCandidates,
  findLinkedPrLocations,
} from "../lib/githubPullRequests";
import type {
  EpicGroup,
  GitHubMetadataPayload,
  GitHubPrDetail,
  QuickStandaloneSession,
} from "../types/kanban";
import { GitHubDetailSidebar } from "./GitHubDetailSidebar";
import { GitHubPrMergeBox } from "./GitHubPrMergeAndReview";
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
  metadata: GitHubMetadataPayload | null;
  onRefreshDetail: () => void;
  onRefreshAll: () => void | Promise<void>;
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

const PrStateActionButtons: React.FC<{
  detail: GitHubPrDetail;
  repoPath: string;
  editing: boolean;
  onToggleEdit: () => void;
  onRefreshAll: () => void | Promise<void>;
  onError: (msg: string | null) => void;
  onBranchDeleteNotice: (notice: BranchDeleteNotice | null) => void;
}> = ({
  detail,
  repoPath,
  editing,
  onToggleEdit,
  onRefreshAll,
  onError,
  onBranchDeleteNotice,
}) => {
  const isFork = detail.isCrossRepository === true;
  const [busy, setBusy] = useState(false);
  const [confirmClose, setConfirmClose] = useState(false);
  const [deleteBranchOnClose, setDeleteBranchOnClose] = useState(false);

  const upperState = detail.state.toUpperCase();
  const isOpen = upperState === "OPEN";
  const isClosed = upperState === "CLOSED";

  const runAction = async (path: string, payload: Record<string, unknown>, fallbackMsg: string) => {
    setBusy(true);
    onError(null);
    onBranchDeleteNotice(null);
    const res = await postGitHubAction(path, payload);
    setBusy(false);
    setConfirmClose(false);
    if (!res.ok) {
      onError(res.error || fallbackMsg);
      return;
    }
    onBranchDeleteNotice(
      formatBranchDeleteNotice(res.branchDeleteStatus, res.branchDeleteMessage)
    );
    await onRefreshAll();
  };

  return (
    <>
      <button type="button" className="gh-action-btn" disabled={busy} onClick={onToggleEdit}>
        {editing ? "編集を閉じる" : "編集"}
      </button>
      {isOpen && (
        <>
          <button
            type="button"
            className="gh-action-btn"
            disabled={busy}
            onClick={() =>
              void runAction(
                "/api/github/pr/ready",
                { number: detail.number, repo_path: repoPath, draft: !detail.isDraft },
                "Draft 切り替えに失敗しました"
              )
            }
          >
            {detail.isDraft ? "Ready for review" : "Draft に戻す"}
          </button>
          {!confirmClose ? (
            <button
              type="button"
              className="gh-action-btn danger"
              disabled={busy}
              onClick={() => setConfirmClose(true)}
            >
              Close
            </button>
          ) : (
            <div className="gh-inline-confirm-bar">
              <label className="gh-pr-delete-branch-label">
                <input
                  type="checkbox"
                  checked={isFork ? false : deleteBranchOnClose}
                  onChange={(e) => setDeleteBranchOnClose(e.target.checked)}
                  disabled={busy || isFork}
                />
                <span>ブランチも削除</span>
              </label>
              {isFork && (
                <span className="gh-fork-branch-note">フォーク PR のため削除不可</span>
              )}
              <button
                type="button"
                className="gh-action-btn danger"
                disabled={busy}
                onClick={() =>
                  void runAction(
                    "/api/github/pr/state",
                    {
                      number: detail.number,
                      repo_path: repoPath,
                      action: "close",
                      deleteBranch: isFork ? false : deleteBranchOnClose,
                    },
                    "PR のクローズに失敗しました"
                  )
                }
              >
                Close を実行
              </button>
              <button
                type="button"
                className="gh-action-btn"
                disabled={busy}
                onClick={() => setConfirmClose(false)}
              >
                キャンセル
              </button>
            </div>
          )}
        </>
      )}
      {isClosed && (
        <button
          type="button"
          className="gh-action-btn"
          disabled={busy}
          onClick={() =>
            void runAction(
              "/api/github/pr/state",
              { number: detail.number, repo_path: repoPath, action: "reopen" },
              "PR の再オープンに失敗しました"
            )
          }
        >
          Reopen
        </button>
      )}
    </>
  );
};

const PrLinkedSessionChips: React.FC<{
  locations: ReturnType<typeof findLinkedPrLocations>;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
  onUnlinkPrFromSession?: ((target: SessionLinkTarget) => void) | undefined;
}> = ({
  locations,
  onNavigateToEpicItem,
  onNavigateToQuickSession,
  onUnlinkPrFromSession,
}) => (
  <>
    {locations.epicMatches.map((m) => (
      <React.Fragment key={`${m.epicId}:${m.itemId}`}>
        <button
          type="button"
          className="gh-issue-linked-chip"
          onClick={() => onNavigateToEpicItem(m.epicId, m.itemId)}
        >
          <span>紐づき中: {m.epicName} へ移動</span>
        </button>
        {onUnlinkPrFromSession && (
          <button
            type="button"
            className="gh-issue-action-btn"
            onClick={() =>
              onUnlinkPrFromSession({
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
          onClick={() => onNavigateToQuickSession(q.quickId)}
        >
          <span>Quickセッション「{q.title}」へ移動</span>
        </button>
        {onUnlinkPrFromSession && (
          <button
            type="button"
            className="gh-issue-action-btn"
            onClick={() =>
              onUnlinkPrFromSession({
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
  </>
);

function renderPrUnavailableState(
  props: GitHubPullRequestDetailPaneProps
): React.ReactElement | null {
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
  if (!props.ghAvailable || props.error || !props.detail) {
    return (
      <div className="gh-issues-detail-empty">
        <p>{props.error || "PR の詳細を取得できませんでした"}</p>
      </div>
    );
  }
  return null;
}

const PrFeedbackBanners: React.FC<{
  actionError: string | null;
  branchDeleteNotice: BranchDeleteNotice | null;
}> = ({ actionError, branchDeleteNotice }) => (
  <>
    {actionError && (
      <div className="gh-action-error" role="alert">
        {actionError}
      </div>
    )}
    {branchDeleteNotice && (
      <div className={`gh-branch-delete-notice ${branchDeleteNotice.tone}`} role="status">
        {branchDeleteNotice.text}
      </div>
    )}
  </>
);

export const GitHubPullRequestDetailPane: React.FC<GitHubPullRequestDetailPaneProps> = (
  props
) => {
  const { detail, epics, quickSessions } = props;
  const [activeTab, setActiveTab] = useState<PrDetailTabId>("conversation");
  const [editing, setEditing] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [branchDeleteNotice, setBranchDeleteNotice] = useState<BranchDeleteNotice | null>(null);

  useEffect(() => {
    setActiveTab("conversation");
    setEditing(false);
    setActionError(null);
    setBranchDeleteNotice(null);
  }, [props.selectedNumber]);

  const locations = useMemo(
    () =>
      detail
        ? findLinkedPrLocations(epics, quickSessions, detail.number, detail.headRefName)
        : { epicMatches: [], quickMatches: [] },
    [detail, epics, quickSessions]
  );

  const unavailable = renderPrUnavailableState(props);
  if (unavailable || !detail) {
    return unavailable;
  }

  const hasLinked = locations.epicMatches.length > 0 || locations.quickMatches.length > 0;
  const assigneeSummary =
    detail.assignees.length > 0 ? `担当: @${detail.assignees.join(", @")}` : "担当: 未割り当て";

  return (
    <div className="gh-issue-detail-pane">
      <header className="gh-issue-detail-header">
        <PrDetailMetaRow detail={detail} />

        <h2 className="gh-issue-detail-title">{detail.title}</h2>

        <div className="gh-issue-detail-tags">
          <span className="gh-issue-assignee-pill">{assigneeSummary}</span>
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
          <PrStateActionButtons
            detail={detail}
            repoPath={props.repoPath}
            editing={editing}
            onToggleEdit={() => {
              setEditing((prev) => {
                if (!prev) setActiveTab("conversation");
                return !prev;
              });
            }}
            onRefreshAll={props.onRefreshAll}
            onError={setActionError}
            onBranchDeleteNotice={setBranchDeleteNotice}
          />
          <LinkPrSessionPopover
            epics={epics}
            quickSessions={quickSessions}
            headRefName={detail.headRefName}
            label={hasLinked ? "紐付け先を変更" : "セッションに紐付け"}
            onSelect={(target) => props.onLinkPrToSession(target, detail)}
          />
          <PrLinkedSessionChips
            locations={locations}
            onNavigateToEpicItem={props.onNavigateToEpicItem}
            onNavigateToQuickSession={props.onNavigateToQuickSession}
            onUnlinkPrFromSession={props.onUnlinkPrFromSession}
          />
        </div>

        <PrFeedbackBanners
          actionError={actionError}
          branchDeleteNotice={branchDeleteNotice}
        />
      </header>

      <GitHubPrMergeBox
        detail={detail}
        repoPath={props.repoPath}
        onRefreshAll={props.onRefreshAll}
        onBranchDeleteNotice={setBranchDeleteNotice}
      />

      <div className="gh-detail-with-sidebar">
        <div className="gh-detail-main-col">
          <GitHubPullRequestDetailTabs
            detail={detail}
            repoPath={props.repoPath}
            viewerLogin={props.metadata?.viewerLogin}
            activeTab={activeTab}
            editing={editing}
            onCancelEdit={() => setEditing(false)}
            onChangeTab={setActiveTab}
            onRefreshAll={props.onRefreshAll}
          />
        </div>

        <GitHubDetailSidebar
          kind="pr"
          number={detail.number}
          itemUrl={detail.url}
          repoPath={props.repoPath}
          prAuthor={detail.author}
          assignees={detail.assignees}
          labels={detail.labels}
          reviewRequests={detail.reviewRequests}
          milestone={detail.milestone}
          projectItems={detail.projectItems}
          metadata={props.metadata}
          onRefreshDetail={props.onRefreshDetail}
        />
      </div>
    </div>
  );
};
