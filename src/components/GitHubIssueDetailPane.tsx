import React, { useEffect, useMemo, useState } from "react";
import { postGitHubAction } from "../lib/githubActions";
import { findLinkedIssueLocations, formatClosedIssueStateLabel } from "../lib/githubIssues";
import type {
  EpicGroup,
  GitHubIssueDetail,
  GitHubMetadataPayload,
  LinkedGitHubIssue,
  QuickStandaloneSession,
} from "../types/kanban";
import { GitHubDetailSidebar } from "./GitHubDetailSidebar";
import { GitHubMarkdownComposer } from "./GitHubMarkdownComposer";
import { GitHubTitleBodyEditor } from "./GitHubTitleBodyEditor";
import { IconCheck, IconChevronDown, IconEpic, IconExternalIde, IconIssue } from "./Icons";
import { MarkdownMessage } from "./MarkdownMessage";

export interface GitHubIssueDetailPaneProps {
  selectedNumber: number | null;
  detail: GitHubIssueDetail | null;
  loading: boolean;
  error: string | null;
  ghAvailable: boolean;
  repoPath: string;
  metadata: GitHubMetadataPayload | null;
  onRefreshDetail: () => void;
  onRefreshAll: () => void | Promise<void>;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  onStartQuickSession: (issue: LinkedGitHubIssue) => void;
  onAssignToEpic: (epicId: string, issue: LinkedGitHubIssue) => void;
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
  if (!iso) return "";
  return iso.slice(0, 10);
}

function normalizeLabelColor(color: string): string | undefined {
  const clean = color.replace(/^#/, "").trim();
  return /^[0-9a-fA-F]{6}$/.test(clean) ? `#${clean}` : undefined;
}

const EpicAssignPopoverButton: React.FC<{
  epics: EpicGroup[];
  linkedEpicIds: Set<string>;
  onSelectEpic: (epicId: string) => void;
}> = ({ epics, linkedEpicIds, onSelectEpic }) => {
  const [open, setOpen] = useState(false);

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="gh-issue-action-btn"
        onClick={() => setOpen((prev) => !prev)}
      >
        <IconEpic />
        <span>Epicへ追加</span>
        <IconChevronDown />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div className="codex-inline-popover gh-issue-epic-popover" onClick={(e) => e.stopPropagation()}>
            <div className="codex-popover-section-label">追加先の Epic を選択</div>
            {epics.length === 0 ? (
              <div className="codex-issue-empty">Epic がありません</div>
            ) : (
              epics.map((ep) => {
                const already = linkedEpicIds.has(ep.id);
                return (
                  <button
                    key={ep.id}
                    type="button"
                    className={`codex-popover-option ${already ? "active" : ""}`}
                    onClick={() => {
                      onSelectEpic(ep.id);
                      setOpen(false);
                    }}
                  >
                    <span>{ep.name}</span>
                    {already && (
                      <span className="codex-check">
                        <IconCheck />
                      </span>
                    )}
                  </button>
                );
              })
            )}
          </div>
        </>
      )}
    </div>
  );
};

const IssueDetailTags: React.FC<{ detail: GitHubIssueDetail }> = ({ detail }) => (
  <div className="gh-issue-detail-tags">
    {detail.labels.map((lbl) => {
      const hex = normalizeLabelColor(lbl.color);
      return (
        <span
          key={lbl.name}
          className="gh-issue-label-pill"
          style={hex ? { borderColor: hex } : undefined}
        >
          {hex && <span className="gh-issue-label-dot" style={{ backgroundColor: hex }} />}
          {lbl.name}
        </span>
      );
    })}
    <span className="gh-issue-assignee-pill">
      {detail.assignees.length > 0
        ? `担当: @${detail.assignees.join(", @")}`
        : "担当: 未割り当て"}
    </span>
  </div>
);

const IssueDetailComments: React.FC<{
  comments: GitHubIssueDetail["comments"];
  imageUrlMap?: Record<string, string> | undefined;
}> = ({ comments, imageUrlMap }) => (
  <section className="gh-issue-comments-section">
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
}> = ({ locations, onNavigateToEpicItem, onNavigateToQuickSession }) => {
  if (locations.epicMatches.length === 0 && locations.quickMatches.length === 0) return null;
  return (
    <div className="gh-issue-linked-bar">
      {locations.epicMatches.map((m) => (
        <button
          key={`${m.epicId}:${m.itemId}`}
          type="button"
          className="gh-issue-linked-chip"
          onClick={() => onNavigateToEpicItem(m.epicId, m.itemId)}
        >
          <span>紐づき中: {m.epicName} へ移動</span>
        </button>
      ))}
      {locations.quickMatches.map((q) => (
        <button
          key={q.quickId}
          type="button"
          className="gh-issue-linked-chip"
          onClick={() => onNavigateToQuickSession(q.quickId)}
        >
          <span>Quickセッション「{q.title}」へ移動</span>
        </button>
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

const IssueStateActionButtons: React.FC<{
  number: number;
  repoPath: string;
  isClosed: boolean;
  editing: boolean;
  onToggleEdit: () => void;
  onRefreshAll: () => void | Promise<void>;
  onError: (msg: string | null) => void;
}> = (props) => {
  const [busy, setBusy] = useState(false);

  const runStateChange = async (action: "close" | "reopen", reason?: "completed" | "not_planned") => {
    setBusy(true);
    props.onError(null);
    const res = await postGitHubAction("/api/github/issue/state", {
      number: props.number,
      repo_path: props.repoPath,
      action,
      ...(reason ? { reason } : {}),
    });
    setBusy(false);
    if (!res.ok) {
      props.onError(res.error || "Issue の状態変更に失敗しました");
      return;
    }
    await props.onRefreshAll();
  };

  return (
    <>
      <button
        type="button"
        className="gh-action-btn"
        disabled={busy}
        onClick={props.onToggleEdit}
      >
        {props.editing ? "編集を閉じる" : "編集"}
      </button>
      {props.isClosed ? (
        <button
          type="button"
          className="gh-action-btn"
          disabled={busy}
          onClick={() => void runStateChange("reopen")}
        >
          Reopen
        </button>
      ) : (
        <>
          <button
            type="button"
            className="gh-action-btn"
            disabled={busy}
            onClick={() => void runStateChange("close", "completed")}
          >
            Close（完了）
          </button>
          <button
            type="button"
            className="gh-action-btn"
            disabled={busy}
            onClick={() => void runStateChange("close", "not_planned")}
          >
            Close（対象外）
          </button>
        </>
      )}
    </>
  );
};

const IssueCommentSectionComposer: React.FC<{
  number: number;
  repoPath: string;
  onRefreshAll: () => void | Promise<void>;
}> = ({ number, repoPath, onRefreshAll }) => {
  const [body, setBody] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleSubmit = async () => {
    const trimmed = body.trim();
    if (!trimmed) return;
    setBusy(true);
    setError(null);
    const res = await postGitHubAction("/api/github/issue/comment", {
      number,
      repo_path: repoPath,
      body: trimmed,
    });
    setBusy(false);
    if (!res.ok) {
      setError(res.error || "コメントの送信に失敗しました");
      return;
    }
    setBody("");
    await onRefreshAll();
  };

  return (
    <section className="gh-comment-composer-section" aria-label="Issue コメント入力">
      {error && (
        <div className="gh-action-error" role="alert">
          {error}
        </div>
      )}
      <GitHubMarkdownComposer
        value={body}
        onChange={setBody}
        placeholder="コメントを入力 (Markdown)"
        submitLabel="コメントを送信"
        busy={busy}
        disabled={!body.trim()}
        rows={4}
        ariaLabel="Issue コメント"
        onSubmit={() => void handleSubmit()}
      />
    </section>
  );
};

export const GitHubIssueDetailPane: React.FC<GitHubIssueDetailPaneProps> = (props) => {
  const { detail, epics, quickSessions } = props;
  const [editing, setEditing] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);

  useEffect(() => {
    setEditing(false);
    setActionError(null);
  }, [props.selectedNumber]);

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

  if (!props.selectedNumber) {
    return (
      <div className="gh-issues-detail-empty">
        <IconIssue />
        <p>左の一覧から Issue を選択してください</p>
      </div>
    );
  }

  if (props.loading) {
    return <div className="gh-issues-detail-empty">Issue #{props.selectedNumber} を読み込み中...</div>;
  }

  if (!props.ghAvailable || props.error || !detail) {
    return (
      <div className="gh-issues-detail-empty">
        <p>{props.error || "Issue の詳細を取得できませんでした"}</p>
      </div>
    );
  }

  const linkedIssue = toLinkedIssue(detail);
  const isClosed = detail.state.toUpperCase() === "CLOSED";

  return (
    <div className="gh-issue-detail-pane">
      <header className="gh-issue-detail-header">
        <IssueDetailMetaRow detail={detail} />
        <h2 className="gh-issue-detail-title">{detail.title}</h2>
        <IssueDetailTags detail={detail} />

        <div className="gh-issue-detail-actions">
          {!isClosed && (
            <button
              type="button"
              className="gh-issue-action-btn primary"
              onClick={() => props.onStartQuickSession(linkedIssue)}
            >
              Quickセッションで開始
            </button>
          )}
          <EpicAssignPopoverButton
            epics={epics}
            linkedEpicIds={linkedEpicIds}
            onSelectEpic={(epicId) => props.onAssignToEpic(epicId, linkedIssue)}
          />
          <IssueStateActionButtons
            number={detail.number}
            repoPath={props.repoPath}
            isClosed={isClosed}
            editing={editing}
            onToggleEdit={() => setEditing((prev) => !prev)}
            onRefreshAll={props.onRefreshAll}
            onError={setActionError}
          />
        </div>

        {actionError && (
          <div className="gh-action-error" role="alert">
            {actionError}
          </div>
        )}

        <IssueDetailLinkedBar
          locations={locations}
          onNavigateToEpicItem={props.onNavigateToEpicItem}
          onNavigateToQuickSession={props.onNavigateToQuickSession}
        />
      </header>

      <div className="gh-detail-with-sidebar">
        <div className="gh-detail-main-col">
          {editing ? (
            <GitHubTitleBodyEditor
              kind="issue"
              number={detail.number}
              repoPath={props.repoPath}
              initialTitle={detail.title}
              initialBody={detail.body}
              onSaved={props.onRefreshAll}
              onCancel={() => setEditing(false)}
            />
          ) : (
            <section className="gh-issue-detail-body-section">
              <MarkdownMessage
                text={detail.body.trim() || "（本文なし）"}
                renderImages
                imageUrlMap={detail.imageUrlMap}
              />
            </section>
          )}

          <IssueDetailComments comments={detail.comments} imageUrlMap={detail.imageUrlMap} />
          <IssueCommentSectionComposer
            number={detail.number}
            repoPath={props.repoPath}
            onRefreshAll={props.onRefreshAll}
          />
        </div>

        <GitHubDetailSidebar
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
        />
      </div>
    </div>
  );
};
