import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  formatBranchDeleteNotice,
  postGitHubAction,
  type BranchDeleteNotice,
} from "../lib/githubActions";
import type { SessionLinkTarget } from "../lib/githubIssues";
import { findLinkedPrLocations } from "../lib/githubPullRequests";
import type { SendPrConflictFixResult } from "../lib/prConflictFix";
import type { LinkedSessionTarget } from "../lib/sessionLinkDisplay";
import type {
  EpicGroup,
  GitHubMetadataPayload,
  GitHubPrDetail,
  QuickStandaloneSession,
} from "../types/kanban";
import {
  GitHubMoreActionsMenu,
  GitHubUnifiedCommentPanel,
  GitHubUnifiedMergePanel,
  GitHubUnifiedReviewPanel,
  SessionLinkPopover,
  type ActiveActionPanel,
  type MoreMenuItem,
} from "./GitHubActionPanels";
import { GitHubActionErrorMessage, GitHubActionNotice } from "./GitHubActionMessage";
import { GitHubMetadataChipsBar } from "./GitHubMetadataChipsBar";
import {
  GitHubPullRequestDetailTabs,
  type PrDetailTabId,
} from "./GitHubPullRequestDetailTabs";
import { GitHubTitleBodyEditor } from "./GitHubTitleBodyEditor";
import { IconBranch, IconExternalIde } from "./Icons";

export interface GitHubPullRequestDetailPaneProps {
  selectedNumber: number | null;
  detail: GitHubPrDetail | null;
  loading: boolean;
  error: string | null;
  ghAvailable: boolean;
  listLoading?: boolean | undefined;
  listError?: string | null | undefined;
  listEmpty?: boolean | undefined;
  onRetryList?: (() => void) | undefined;
  repoPath: string;
  metadata: GitHubMetadataPayload | null;
  onRefreshDetail: () => void;
  onRefreshAll: () => void | Promise<void>;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  onOpenClosingIssue: (issueNumber: number) => void;
  onLinkPrToSession: (target: SessionLinkTarget, pr: GitHubPrDetail) => void;
  onUnlinkPrFromSession?: ((target: SessionLinkTarget, prNumber: number) => void) | undefined;
  onSendPrConflictFix?:
    | ((target: LinkedSessionTarget, pr: GitHubPrDetail) => Promise<SendPrConflictFixResult>)
    | undefined;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
}

function formatPrStateLabel(state: string, isDraft: boolean): string {
  const up = state.toUpperCase();
  if (up === "MERGED") return "Merged";
  if (up === "CLOSED") return "Closed";
  return isDraft ? "Draft" : "Open";
}

function formatPrStateClass(state: string, isDraft: boolean): string {
  const up = state.toUpperCase();
  if (up === "MERGED") return "merged";
  if (up === "CLOSED") return "closed";
  return isDraft ? "draft" : "open";
}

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
      <span className="gh-linked-session-group" key={`${m.epicId}:${m.itemId}`}>
        <button
          type="button"
          className="gh-issue-linked-chip"
          title={`${m.epicName} / ${m.itemTitle} へ移動`}
          onClick={() => onNavigateToEpicItem(m.epicId, m.itemId)}
        >
          <span>
            {m.linked ? "紐づき中" : "ブランチ一致"}: {m.itemTitle}
          </span>
        </button>
        {m.linked && onUnlinkPrFromSession && (
          <button
            type="button"
            className="gh-action-btn"
            onClick={() =>
              onUnlinkPrFromSession({ kind: "epic_sub_item", epicId: m.epicId, itemId: m.itemId })
            }
          >
            外す
          </button>
        )}
      </span>
    ))}
    {locations.quickMatches.map((q) => (
      <span className="gh-linked-session-group" key={q.quickId}>
        <button
          type="button"
          className="gh-issue-linked-chip"
          title={`Quick / ${q.title} へ移動`}
          onClick={() => onNavigateToQuickSession(q.quickId)}
        >
          <span>
            {q.linked ? "紐づき中" : "ブランチ一致"}: {q.title}
          </span>
        </button>
        {q.linked && onUnlinkPrFromSession && (
          <button
            type="button"
            className="gh-action-btn"
            onClick={() => onUnlinkPrFromSession({ kind: "quick", quickId: q.quickId })}
          >
            外す
          </button>
        )}
      </span>
    ))}
  </>
);

const PrDetailMetaRow: React.FC<{ detail: GitHubPrDetail }> = ({ detail }) => (
  <div className="gh-issue-detail-meta-top">
    <span className={`gh-issue-state-pill ${formatPrStateClass(detail.state, detail.isDraft)}`}>
      {formatPrStateLabel(detail.state, detail.isDraft)}
    </span>
    <span className="gh-issue-number-label">#{detail.number}</span>
    <span className="gh-issue-meta-muted">
      {detail.headRefName} → {detail.baseRefName}
    </span>
    {detail.author && <span className="gh-issue-meta-muted">作成: @{detail.author}</span>}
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

function buildPrMoreMenuItems(
  detail: GitHubPrDetail,
  onToggleDraft: () => void,
  onOpenClose: () => void,
  onReopen: () => void
): MoreMenuItem[] {
  const up = detail.state.toUpperCase();
  if (up === "OPEN") {
    return [
      {
        id: "toggle-draft",
        label: detail.isDraft ? "Ready にする" : "Draft に戻す",
        onClick: onToggleDraft,
      },
      { id: "close-pr", label: "PR を閉じる", danger: true, onClick: onOpenClose },
    ];
  }
  if (up === "CLOSED") {
    return [{ id: "reopen-pr", label: "PR を再開する", onClick: onReopen }];
  }
  return [];
}

const PrUnifiedPanelSlot: React.FC<{
  activePanel: ActiveActionPanel;
  detail: GitHubPrDetail;
  repoPath: string;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  viewerLogin?: string | undefined;
  commentDraft: string;
  reviewDraft: string;
  deleteBranchOnClose: boolean;
  busy: boolean;
  onChangeCommentDraft: (v: string) => void;
  onChangeReviewDraft: (v: string) => void;
  onChangeDeleteBranch: (v: boolean) => void;
  onClosePanel: () => void;
  onRefreshAll: () => void | Promise<void>;
  onBranchDeleteNotice: (n: BranchDeleteNotice | null) => void;
  onRunClose: () => void;
  onPostNotice: (msg: string) => void;
  onSendPrConflictFix?:
    | ((target: LinkedSessionTarget, pr: GitHubPrDetail) => Promise<SendPrConflictFixResult>)
    | undefined;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
}> = (p) => {
  const isFork = p.detail.isCrossRepository === true;
  if (p.activePanel === "close_confirm") {
    return (
      <div className="gh-inline-confirm-bar">
        <label className="gh-pr-delete-branch-label">
          <input
            type="checkbox"
            checked={isFork ? false : p.deleteBranchOnClose}
            onChange={(e) => p.onChangeDeleteBranch(e.target.checked)}
            disabled={p.busy || isFork}
          />
          <span>ブランチも削除</span>
        </label>
        {isFork && <span className="gh-fork-branch-note">フォーク PR のため削除不可</span>}
        <button type="button" className="gh-action-btn danger" disabled={p.busy} onClick={p.onRunClose}>
          {p.busy ? "処理中..." : "閉じるを実行"}
        </button>
        <button type="button" className="gh-action-btn" disabled={p.busy} onClick={p.onClosePanel}>
          キャンセル
        </button>
      </div>
    );
  }
  if (p.activePanel === "merge") {
    return (
      <GitHubUnifiedMergePanel
        detail={p.detail}
        repoPath={p.repoPath}
        epics={p.epics}
        quickSessions={p.quickSessions}
        onSendPrConflictFix={p.onSendPrConflictFix}
        onNavigateToEpicItem={p.onNavigateToEpicItem}
        onNavigateToQuickSession={p.onNavigateToQuickSession}
        onRefreshAll={p.onRefreshAll}
        onBranchDeleteNotice={p.onBranchDeleteNotice}
        onClose={p.onClosePanel}
      />
    );
  }
  if (p.activePanel === "comment") {
    return (
      <GitHubUnifiedCommentPanel
        kind="pr"
        number={p.detail.number}
        repoPath={p.repoPath}
        draft={p.commentDraft}
        onChangeDraft={p.onChangeCommentDraft}
        onSubmitted={async () => {
          p.onClosePanel();
          p.onPostNotice("コメントを投稿しました");
          await p.onRefreshAll();
        }}
        onClose={p.onClosePanel}
      />
    );
  }
  if (p.activePanel === "review") {
    return (
      <GitHubUnifiedReviewPanel
        detail={p.detail}
        repoPath={p.repoPath}
        viewerLogin={p.viewerLogin}
        draft={p.reviewDraft}
        onChangeDraft={p.onChangeReviewDraft}
        onSubmitted={async () => {
          p.onClosePanel();
          p.onPostNotice("レビューを投稿しました");
          await p.onRefreshAll();
        }}
        onClose={p.onClosePanel}
      />
    );
  }
  if (p.activePanel === "edit") {
    return (
      <GitHubTitleBodyEditor
        kind="pr"
        number={p.detail.number}
        repoPath={p.repoPath}
        prAuthor={p.detail.author}
        initialTitle={p.detail.title}
        initialBody={p.detail.body}
        onSaved={async () => {
          p.onClosePanel();
          await p.onRefreshAll();
        }}
        onCancel={p.onClosePanel}
      />
    );
  }
  return null;
};

const PrUnifiedControls: React.FC<{
  detail: GitHubPrDetail;
  repoPath: string;
  metadata: GitHubMetadataPayload | null;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  hasLinked: boolean;
  onLinkPrToSession: (target: SessionLinkTarget, pr: GitHubPrDetail) => void;
  onSendPrConflictFix?:
    | ((target: LinkedSessionTarget, pr: GitHubPrDetail) => Promise<SendPrConflictFixResult>)
    | undefined;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
  onRefreshDetail: () => void;
  onRefreshAll: () => void | Promise<void>;
  onScrollToComments: () => void;
}> = (props) => {
  const { detail } = props;
  const [activePanel, setActivePanel] = useState<ActiveActionPanel>("none");
  const [commentDraft, setCommentDraft] = useState("");
  const [reviewDraft, setReviewDraft] = useState("");
  const [deleteBranchOnClose, setDeleteBranchOnClose] = useState(false);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [branchDeleteNotice, setBranchDeleteNotice] = useState<BranchDeleteNotice | null>(null);
  const [postNotice, setPostNotice] = useState<string | null>(null);

  useEffect(() => {
    setActivePanel("none");
    setCommentDraft("");
    setReviewDraft("");
    setDeleteBranchOnClose(false);
    setActionError(null);
    setBranchDeleteNotice(null);
    setPostNotice(null);
  }, [detail.number]);

  const isOpen = detail.state.toUpperCase() === "OPEN";
  const isFork = detail.isCrossRepository === true;

  const runPrAction = async (
    path: string,
    payload: Record<string, unknown>,
    fallbackMsg: string
  ) => {
    setBusy(true);
    setActionError(null);
    setBranchDeleteNotice(null);
    const res = await postGitHubAction(path, payload);
    setBusy(false);
    setActivePanel("none");
    if (!res.ok) {
      setActionError(res.error || fallbackMsg);
      return;
    }
    setBranchDeleteNotice(
      formatBranchDeleteNotice(res.branchDeleteStatus, res.branchDeleteMessage)
    );
    await props.onRefreshAll();
  };

  const moreItems = buildPrMoreMenuItems(
    detail,
    () =>
      void runPrAction(
        "/api/github/pr/ready",
        { number: detail.number, repo_path: props.repoPath, draft: !detail.isDraft },
        "Draft 切り替えに失敗しました"
      ),
    () => setActivePanel("close_confirm"),
    () =>
      void runPrAction(
        "/api/github/pr/state",
        { number: detail.number, repo_path: props.repoPath, action: "reopen" },
        "PR の再オープンに失敗しました"
      )
  );

  const togglePanel = (target: ActiveActionPanel) => {
    setActionError(null);
    setPostNotice(null);
    setActivePanel((prev) => (prev === target ? "none" : target));
  };

  return (
    <div className="gh-unified-controls">
      <div className="gh-unified-action-row">
        {isOpen && (
          <button
            type="button"
            className={`gh-action-btn primary ${activePanel === "merge" ? "active" : ""}`}
            disabled={busy}
            onClick={() => togglePanel("merge")}
          >
            マージ
          </button>
        )}
        <button
          type="button"
          className={`gh-action-btn ${activePanel === "comment" ? "active" : ""}`}
          disabled={busy}
          onClick={() => togglePanel("comment")}
        >
          コメント
        </button>
        <button
          type="button"
          className={`gh-action-btn ${activePanel === "review" ? "active" : ""}`}
          disabled={busy}
          onClick={() => togglePanel("review")}
        >
          レビュー
        </button>
        <button
          type="button"
          className={`gh-action-btn ${activePanel === "edit" ? "active" : ""}`}
          disabled={busy}
          onClick={() => togglePanel("edit")}
        >
          編集
        </button>
        <SessionLinkPopover
          epics={props.epics}
          quickSessions={props.quickSessions}
          headRefName={detail.headRefName}
          prNumber={detail.number}
          label="セッションに紐付け"
          onSelect={(target) => props.onLinkPrToSession(target, detail)}
        />
        {moreItems.length > 0 && <GitHubMoreActionsMenu disabled={busy} items={moreItems} />}
      </div>

      <GitHubMetadataChipsBar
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
        onError={setActionError}
      />

      {actionError && <GitHubActionErrorMessage message={actionError} />}

      {branchDeleteNotice && <GitHubActionNotice notice={branchDeleteNotice} />}

      {postNotice && (
        <div className="gh-branch-delete-notice info gh-post-notice-bar" role="status">
          <span>{postNotice}</span>
          <button type="button" className="gh-action-btn" onClick={props.onScrollToComments}>
            コメントへ移動
          </button>
        </div>
      )}

      <PrUnifiedPanelSlot
        activePanel={activePanel}
        detail={detail}
        repoPath={props.repoPath}
        epics={props.epics}
        quickSessions={props.quickSessions}
        viewerLogin={props.metadata?.viewerLogin}
        commentDraft={commentDraft}
        reviewDraft={reviewDraft}
        deleteBranchOnClose={deleteBranchOnClose}
        busy={busy}
        onChangeCommentDraft={setCommentDraft}
        onChangeReviewDraft={setReviewDraft}
        onChangeDeleteBranch={setDeleteBranchOnClose}
        onClosePanel={() => setActivePanel("none")}
        onRefreshAll={props.onRefreshAll}
        onBranchDeleteNotice={setBranchDeleteNotice}
        onPostNotice={setPostNotice}
        onSendPrConflictFix={props.onSendPrConflictFix}
        onNavigateToEpicItem={props.onNavigateToEpicItem}
        onNavigateToQuickSession={props.onNavigateToQuickSession}
        onRunClose={() =>
          void runPrAction(
            "/api/github/pr/state",
            {
              number: detail.number,
              repo_path: props.repoPath,
              action: "close",
              deleteBranch: isFork ? false : deleteBranchOnClose,
            },
            "PR のクローズに失敗しました"
          )
        }
      />
    </div>
  );
};

function renderPrEmptySelectionState(props: GitHubPullRequestDetailPaneProps) {
  if (props.listEmpty) {
    return (
      <div className="gh-issues-detail-empty" data-testid="gh-pr-detail-empty-list">
        <IconBranch />
        <p>表示できる Pull Request がありません</p>
      </div>
    );
  }
  return (
    <div className="gh-issues-detail-empty">
      <IconBranch />
      <p>左の一覧から Pull Request を選択してください</p>
    </div>
  );
}

function renderPrRetryState(
  testId: string,
  message: string,
  onRetry?: () => void
) {
  return (
    <div className="gh-issues-detail-empty" data-testid={testId}>
      <p>{message}</p>
      {onRetry && (
        <button
          type="button"
          className="btn-secondary-sm"
          style={{ outline: "none", marginTop: 8 }}
          onClick={onRetry}
        >
          再試行
        </button>
      )}
    </div>
  );
}

function renderPrSelectedDetailUnavailable(props: GitHubPullRequestDetailPaneProps) {
  const matchedDetail =
    props.detail && props.detail.number === props.selectedNumber ? props.detail : null;
  if ((props.loading || (!props.error && props.ghAvailable)) && !matchedDetail) {
    return (
      <div className="gh-issues-detail-empty" data-testid="gh-pr-detail-loading">
        PR #{props.selectedNumber} を読み込み中...
      </div>
    );
  }
  if (props.error || !matchedDetail) {
    return renderPrRetryState(
      "gh-pr-detail-error",
      props.error || "Pull Request の詳細を取得できませんでした",
      props.onRefreshDetail
    );
  }
  return null;
}

function renderPrUnavailableState(props: GitHubPullRequestDetailPaneProps) {
  if (!props.selectedNumber && props.listLoading) {
    return (
      <div className="gh-issues-detail-empty" data-testid="gh-pr-detail-sync-loading">
        PR 一覧を読み込み中… 完了すると先頭の Pull Request を表示します
      </div>
    );
  }
  if (props.listError) {
    return renderPrRetryState("gh-pr-detail-sync-error", props.listError, props.onRetryList);
  }
  if (!props.ghAvailable) {
    const retryHandler = props.selectedNumber ? props.onRefreshDetail : props.onRetryList;
    return renderPrRetryState(
      "gh-pr-detail-error",
      props.error || "gh CLI が利用できないか、GitHub に未認証です",
      retryHandler
    );
  }
  if (!props.selectedNumber) return renderPrEmptySelectionState(props);
  return renderPrSelectedDetailUnavailable(props);
}

export const GitHubPullRequestDetailPane: React.FC<GitHubPullRequestDetailPaneProps> = (
  props
) => {
  const { epics, quickSessions } = props;
  const detail =
    props.detail && props.detail.number === props.selectedNumber ? props.detail : null;
  const [activeTab, setActiveTab] = useState<PrDetailTabId>("conversation");
  const commentsRef = useRef<HTMLElement>(null);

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

  const unavailable = renderPrUnavailableState(props);
  if (unavailable || !detail) {
    return unavailable;
  }

  const hasLinked = locations.epicMatches.length > 0 || locations.quickMatches.length > 0;

  return (
    <div className="gh-issue-detail-pane">
      <header className="gh-issue-detail-header">
        <PrDetailMetaRow detail={detail} />
        <h2 className="gh-issue-detail-title">{detail.title}</h2>

        {(detail.closingIssues.length > 0 || hasLinked) && (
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
            <PrLinkedSessionChips
              locations={locations}
              onNavigateToEpicItem={props.onNavigateToEpicItem}
              onNavigateToQuickSession={props.onNavigateToQuickSession}
              onUnlinkPrFromSession={
                props.onUnlinkPrFromSession
                  ? (target) => props.onUnlinkPrFromSession?.(target, detail.number)
                  : undefined
              }
            />
          </div>
        )}
      </header>

      <PrUnifiedControls
        detail={detail}
        repoPath={props.repoPath}
        metadata={props.metadata}
        epics={epics}
        quickSessions={quickSessions}
        hasLinked={hasLinked}
        onLinkPrToSession={props.onLinkPrToSession}
        onSendPrConflictFix={props.onSendPrConflictFix}
        onNavigateToEpicItem={props.onNavigateToEpicItem}
        onNavigateToQuickSession={props.onNavigateToQuickSession}
        onRefreshDetail={props.onRefreshDetail}
        onRefreshAll={props.onRefreshAll}
        onScrollToComments={() => {
          setActiveTab("conversation");
          setTimeout(() => commentsRef.current?.scrollIntoView({ behavior: "smooth" }), 40);
        }}
      />

      <div className="gh-detail-content-full">
        <GitHubPullRequestDetailTabs
          detail={detail}
          repoPath={props.repoPath}
          activeTab={activeTab}
          onChangeTab={setActiveTab}
          commentsRef={commentsRef}
        />
      </div>
    </div>
  );
};
