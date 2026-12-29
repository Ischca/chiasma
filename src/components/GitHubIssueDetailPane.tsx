import React, { useEffect, useMemo, useRef, useState } from "react";
import { postGitHubAction } from "../lib/githubActions";
import {
  findLinkedIssueLocations,
  formatClosedIssueStateLabel,
  type SessionLinkTarget,
} from "../lib/githubIssues";
import type {
  EpicGroup,
  GitHubIssueDetail,
  GitHubMetadataPayload,
  LinkedGitHubIssue,
  QuickStandaloneSession,
} from "../types/kanban";
import {
  GitHubMoreActionsMenu,
  GitHubUnifiedCommentPanel,
  SessionLinkPopover,
  type ActiveActionPanel,
  type MoreMenuItem,
} from "./GitHubActionPanels";
import { GitHubMetadataChipsBar } from "./GitHubMetadataChipsBar";
import { GitHubTitleBodyEditor } from "./GitHubTitleBodyEditor";
import { IconExternalIde, IconIssue } from "./Icons";
import { MarkdownMessage } from "./MarkdownMessage";

export interface GitHubIssueDetailPaneProps {
  selectedNumber: number | null;
  detail: GitHubIssueDetail | null;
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
  onStartQuickSession: (issue: LinkedGitHubIssue) => void;
  onAssignToEpic: (epicId: string, issue: LinkedGitHubIssue) => void;
  onLinkIssueToSession?: ((target: SessionLinkTarget, issue: LinkedGitHubIssue) => void) | undefined;
  onUnlinkIssueFromSession?: ((target: SessionLinkTarget, issueNumber: number) => void) | undefined;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
}

function toLinkedIssue(detail: GitHubIssueDetail): LinkedGitHubIssue {
  return {
    number: detail.number,
    code: detail.code,
    title: detail.title,
    body: detail.body,
    url: detail.url,
    labels: detail.labels.map((l) => l.name),
    labelDetails: detail.labels,
    state: detail.state,
    author: detail.author,
    assignees: detail.assignees,
    updatedAt: detail.updatedAt,
    commentsCount: detail.commentsCount,
  };
}

function formatIsoShort(iso: string): string {
  return iso ? iso.slice(0, 10) : "";
}

const IssueDetailComments: React.FC<{
  comments: GitHubIssueDetail["comments"];
  imageUrlMap?: Record<string, string> | undefined;
  sectionRef: React.RefObject<HTMLElement>;
}> = ({ comments, imageUrlMap, sectionRef }) => (
  <section ref={sectionRef} className="gh-issue-comments-section">
    <h3 className="gh-issue-comments-heading">コメント ({comments.length})</h3>
    {comments.length === 0 ? (
      <div className="gh-issue-comments-empty">コメントはありません</div>
    ) : (
      <div className="gh-issue-comments-list">
        {comments.map((c) => (
          <div key={c.id} className="gh-issue-comment-card">
            <div className="gh-issue-comment-meta">
              <span className="gh-issue-comment-author">{c.author || "unknown"}</span>
              {c.createdAt && (
                <span className="gh-issue-meta-muted">{formatIsoShort(c.createdAt)}</span>
              )}
            </div>
            <MarkdownMessage text={c.body} renderImages imageUrlMap={imageUrlMap} />
          </div>
        ))}
      </div>
    )}
  </section>
);

const IssueDetailLinkedBar: React.FC<{
  locations: ReturnType<typeof findLinkedIssueLocations>;
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
  onUnlinkIssueFromSession?: ((target: SessionLinkTarget) => void) | undefined;
}> = ({ locations, onNavigateToEpicItem, onNavigateToQuickSession, onUnlinkIssueFromSession }) => {
  if (locations.epicMatches.length === 0 && locations.quickMatches.length === 0) return null;
  return (
    <div className="gh-issue-linked-bar" data-testid="gh-issue-linked-sessions">
      {locations.epicMatches.map((m) => (
        <span className="gh-linked-session-group" key={`${m.epicId}:${m.itemId}`}>
          <button
            type="button"
            className="gh-issue-linked-chip"
            title={`${m.epicName} / ${m.itemTitle} へ移動`}
            onClick={() => onNavigateToEpicItem(m.epicId, m.itemId)}
          >
            <span>
              {m.linked ? "紐づき中" : "関連"}: {m.itemTitle}
            </span>
          </button>
          {m.linked && onUnlinkIssueFromSession && (
            <button
              type="button"
              className="gh-action-btn"
              onClick={() =>
                onUnlinkIssueFromSession({ kind: "epic_sub_item", epicId: m.epicId, itemId: m.itemId })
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
              {q.linked ? "紐づき中" : "関連"}: {q.title}
            </span>
          </button>
          {q.linked && onUnlinkIssueFromSession && (
            <button
              type="button"
              className="gh-action-btn"
              onClick={() => onUnlinkIssueFromSession({ kind: "quick", quickId: q.quickId })}
            >
              外す
            </button>
          )}
        </span>
      ))}
    </div>
  );
};

const IssueDetailMetaRow: React.FC<{ detail: GitHubIssueDetail }> = ({ detail }) => {
  const isClosed = detail.state.toUpperCase() === "CLOSED";
  return (
    <div className="gh-issue-detail-meta-top">
      <span className={`gh-issue-state-pill ${isClosed ? "closed" : "open"}`}>
        {formatClosedIssueStateLabel(detail.state, detail.stateReason)}
      </span>
      <span className="gh-issue-number-label">{detail.code}</span>
      {detail.author && <span className="gh-issue-meta-muted">作成: @{detail.author}</span>}
      {detail.updatedAt && (
        <span className="gh-issue-meta-muted">更新: {formatIsoShort(detail.updatedAt)}</span>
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

const IssueUnifiedControls: React.FC<{
  detail: GitHubIssueDetail;
  repoPath: string;
  metadata: GitHubMetadataPayload | null;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  hasLinked: boolean;
  linkedEpicIds: Set<string>;
  onStartQuickSession: (issue: LinkedGitHubIssue) => void;
  onAssignToEpic: (epicId: string, issue: LinkedGitHubIssue) => void;
  onLinkIssueToSession?: ((target: SessionLinkTarget, issue: LinkedGitHubIssue) => void) | undefined;
  onRefreshDetail: () => void;
  onRefreshAll: () => void | Promise<void>;
  onScrollToComments: () => void;
}> = (props) => {
  const { detail } = props;
  const [activePanel, setActivePanel] = useState<ActiveActionPanel>("none");
  const [pendingCloseReason, setPendingCloseReason] = useState<"completed" | "not_planned">(
    "completed"
  );
  const [commentDraft, setCommentDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [postNotice, setPostNotice] = useState<string | null>(null);

  useEffect(() => {
    setActivePanel("none");
    setCommentDraft("");
    setActionError(null);
    setPostNotice(null);
  }, [detail.number]);

  const isClosed = detail.state.toUpperCase() === "CLOSED";
  const linkedIssue = toLinkedIssue(detail);

  const runStateChange = async (
    action: "close" | "reopen",
    reason?: "completed" | "not_planned"
  ) => {
    setBusy(true);
    setActionError(null);
    const res = await postGitHubAction("/api/github/issue/state", {
      number: detail.number,
      repo_path: props.repoPath,
      action,
      ...(reason ? { reason } : {}),
    });
    setBusy(false);
    setActivePanel("none");
    if (!res.ok) {
      setActionError(res.error || "Issue の状態変更に失敗しました");
      return;
    }
    await props.onRefreshAll();
  };

  const moreItems: MoreMenuItem[] = isClosed
    ? [{ id: "reopen", label: "再開する", onClick: () => void runStateChange("reopen") }]
    : [
        {
          id: "close-completed",
          label: "完了として閉じる",
          danger: true,
          onClick: () => {
            setPendingCloseReason("completed");
            setActivePanel("close_confirm");
          },
        },
        {
          id: "close-not-planned",
          label: "対象外として閉じる",
          danger: true,
          onClick: () => {
            setPendingCloseReason("not_planned");
            setActivePanel("close_confirm");
          },
        },
      ];

  const togglePanel = (target: ActiveActionPanel) => {
    setActionError(null);
    setPostNotice(null);
    setActivePanel((prev) => (prev === target ? "none" : target));
  };

  return (
    <div className="gh-unified-controls">
      <div className="gh-unified-action-row">
        {!isClosed && (
          <button
            type="button"
            className="gh-action-btn primary"
            onClick={() => props.onStartQuickSession(linkedIssue)}
          >
            Quickセッションで開始
          </button>
        )}
        <button
          type="button"
          className={`gh-action-btn ${activePanel === "comment" ? "active" : ""}`}
          onClick={() => togglePanel("comment")}
        >
          コメント
        </button>
        <button
          type="button"
          className={`gh-action-btn ${activePanel === "edit" ? "active" : ""}`}
          onClick={() => togglePanel("edit")}
        >
          編集
        </button>
        {props.onLinkIssueToSession && (
          <SessionLinkPopover
            epics={props.epics}
            quickSessions={props.quickSessions}
            issueNumber={detail.number}
            label="セッションに紐付け"
            onSelect={(target) => props.onLinkIssueToSession?.(target, linkedIssue)}
          />
        )}
        <GitHubMoreActionsMenu
          disabled={busy}
          items={moreItems}
          epics={props.epics}
          linkedEpicIds={props.linkedEpicIds}
          onSelectEpic={(epicId) => props.onAssignToEpic(epicId, linkedIssue)}
        />
      </div>

      <GitHubMetadataChipsBar
        kind="issue"
        number={detail.number}
        itemUrl={detail.url}
        repoPath={props.repoPath}
        assignees={detail.assignees}
        labels={detail.labels}
        milestone={detail.milestone}
        projectItems={detail.projectItems}
        metadata={props.metadata}
        onRefreshDetail={props.onRefreshDetail}
        onError={setActionError}
      />

      {actionError && (
        <div className="gh-action-error" role="alert">
          {actionError}
        </div>
      )}

      {postNotice && (
        <div className="gh-branch-delete-notice info gh-post-notice-bar" role="status">
          <span>{postNotice}</span>
          <button type="button" className="gh-action-btn" onClick={props.onScrollToComments}>
            コメントへ移動
          </button>
        </div>
      )}

      {activePanel !== "none" && (
        <IssueActivePanelBody
          activePanel={activePanel}
          detail={detail}
          repoPath={props.repoPath}
          busy={busy}
          pendingCloseReason={pendingCloseReason}
          commentDraft={commentDraft}
          onChangeCommentDraft={setCommentDraft}
          onCloseConfirm={() => void runStateChange("close", pendingCloseReason)}
          onClose={() => setActivePanel("none")}
          onCommentSubmitted={async () => {
            setActivePanel("none");
            setPostNotice("コメントを投稿しました");
            await props.onRefreshAll();
          }}
          onEditSaved={async () => {
            setActivePanel("none");
            await props.onRefreshAll();
          }}
        />
      )}
    </div>
  );
};

const IssueActivePanelBody: React.FC<{
  activePanel: ActiveActionPanel;
  detail: GitHubIssueDetail;
  repoPath: string;
  busy: boolean;
  pendingCloseReason: "completed" | "not_planned";
  commentDraft: string;
  onChangeCommentDraft: (val: string) => void;
  onCloseConfirm: () => void;
  onClose: () => void;
  onCommentSubmitted: () => Promise<void>;
  onEditSaved: () => Promise<void>;
}> = (props) => {
  const { activePanel, detail, busy, pendingCloseReason } = props;
  if (activePanel === "close_confirm") {
    return (
      <div className="gh-inline-confirm-bar">
        <span>
          {pendingCloseReason === "completed" ? "完了" : "対象外"}として #{detail.number}{" "}
          を閉じますか？
        </span>
        <button
          type="button"
          className="gh-action-btn danger"
          disabled={busy}
          onClick={props.onCloseConfirm}
        >
          {busy ? "処理中..." : "閉じるを実行"}
        </button>
        <button type="button" className="gh-action-btn" disabled={busy} onClick={props.onClose}>
          キャンセル
        </button>
      </div>
    );
  }
  if (activePanel === "comment") {
    return (
      <GitHubUnifiedCommentPanel
        kind="issue"
        number={detail.number}
        repoPath={props.repoPath}
        draft={props.commentDraft}
        onChangeDraft={props.onChangeCommentDraft}
        onSubmitted={props.onCommentSubmitted}
        onClose={props.onClose}
      />
    );
  }
  if (activePanel === "edit") {
    return (
      <GitHubTitleBodyEditor
        kind="issue"
        number={detail.number}
        repoPath={props.repoPath}
        initialTitle={detail.title}
        initialBody={detail.body}
        onSaved={props.onEditSaved}
        onCancel={props.onClose}
      />
    );
  }
  return null;
};

function renderIssueEmptySelectionState(props: GitHubIssueDetailPaneProps) {
  if (props.listEmpty) {
    return (
      <div className="gh-issues-detail-empty" data-testid="gh-issue-detail-empty-list">
        <IconIssue />
        <p>表示できる Issue がありません</p>
      </div>
    );
  }
  return (
    <div className="gh-issues-detail-empty">
      <IconIssue />
      <p>左の一覧から Issue を選択してください</p>
    </div>
  );
}

function renderIssueRetryState(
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

function renderIssueSelectedDetailUnavailable(props: GitHubIssueDetailPaneProps) {
  const matchedDetail =
    props.detail && props.detail.number === props.selectedNumber ? props.detail : null;
  if ((props.loading || (!props.error && props.ghAvailable)) && !matchedDetail) {
    return (
      <div className="gh-issues-detail-empty" data-testid="gh-issue-detail-loading">
        Issue #{props.selectedNumber} を読み込み中...
      </div>
    );
  }
  if (props.error || !matchedDetail) {
    return renderIssueRetryState(
      "gh-issue-detail-error",
      props.error || "Issue の詳細を取得できませんでした",
      props.onRefreshDetail
    );
  }
  return null;
}

function renderIssueUnavailableState(props: GitHubIssueDetailPaneProps) {
  if (!props.selectedNumber && props.listLoading) {
    return (
      <div className="gh-issues-detail-empty" data-testid="gh-issue-detail-sync-loading">
        Issue 一覧を読み込み中… 完了すると先頭の Issue を表示します
      </div>
    );
  }
  if (props.listError) {
    return renderIssueRetryState("gh-issue-detail-sync-error", props.listError, props.onRetryList);
  }
  if (!props.ghAvailable) {
    const retryHandler = props.selectedNumber ? props.onRefreshDetail : props.onRetryList;
    return renderIssueRetryState(
      "gh-issue-detail-error",
      props.error || "gh CLI が利用できないか、GitHub に未認証です",
      retryHandler
    );
  }
  if (!props.selectedNumber) return renderIssueEmptySelectionState(props);
  return renderIssueSelectedDetailUnavailable(props);
}

export const GitHubIssueDetailPane: React.FC<GitHubIssueDetailPaneProps> = (props) => {
  const { epics, quickSessions } = props;
  const detail =
    props.detail && props.detail.number === props.selectedNumber ? props.detail : null;
  const commentsRef = useRef<HTMLElement>(null);

  const locations = useMemo(
    () =>
      detail
        ? findLinkedIssueLocations(epics, quickSessions, detail.number)
        : { epicMatches: [], quickMatches: [] },
    [detail, epics, quickSessions]
  );

  const linkedEpicIds = useMemo(
    () => new Set(locations.epicMatches.map((m) => m.epicId)),
    [locations.epicMatches]
  );

  const unavailable = renderIssueUnavailableState(props);
  if (unavailable || !detail) return unavailable;

  return (
    <div className="gh-issue-detail-pane">
      <header className="gh-issue-detail-header">
        <IssueDetailMetaRow detail={detail} />
        <h2 className="gh-issue-detail-title">{detail.title}</h2>
        <IssueDetailLinkedBar
          locations={locations}
          onNavigateToEpicItem={props.onNavigateToEpicItem}
          onNavigateToQuickSession={props.onNavigateToQuickSession}
          onUnlinkIssueFromSession={
            props.onUnlinkIssueFromSession
              ? (target) => props.onUnlinkIssueFromSession?.(target, detail.number)
              : undefined
          }
        />
      </header>

      <IssueUnifiedControls
        detail={detail}
        repoPath={props.repoPath}
        metadata={props.metadata}
        epics={epics}
        quickSessions={quickSessions}
        hasLinked={locations.epicMatches.length > 0 || locations.quickMatches.length > 0}
        linkedEpicIds={linkedEpicIds}
        onStartQuickSession={props.onStartQuickSession}
        onAssignToEpic={props.onAssignToEpic}
        onLinkIssueToSession={props.onLinkIssueToSession}
        onRefreshDetail={props.onRefreshDetail}
        onRefreshAll={props.onRefreshAll}
        onScrollToComments={() => commentsRef.current?.scrollIntoView({ behavior: "smooth" })}
      />

      <div className="gh-detail-content-full">
        <section className="gh-issue-detail-body-section">
          <MarkdownMessage
            text={detail.body.trim() || "（本文なし）"}
            renderImages
            imageUrlMap={detail.imageUrlMap}
          />
        </section>
        <IssueDetailComments
          comments={detail.comments}
          imageUrlMap={detail.imageUrlMap}
          sectionRef={commentsRef}
        />
      </div>
    </div>
  );
};
