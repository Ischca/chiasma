import React, { useEffect, useMemo, useState } from "react";
import {
  formatMergeResultNotice,
  isPrConflictResolvable,
  isPrSelfAuthored,
  postGitHubAction,
  summarizePrMergeReadiness,
  type BranchDeleteNotice,
} from "../lib/githubActions";
import type { SessionLinkTarget } from "../lib/githubIssues";
import { collectSessionLinkCandidates } from "../lib/githubPullRequests";
import type { SendPrConflictFixResult } from "../lib/prConflictFix";
import type { LinkedSessionTarget } from "../lib/sessionLinkDisplay";
import type { EpicGroup, GitHubPrDetail, QuickStandaloneSession } from "../types/kanban";
import { GitHubActionErrorMessage } from "./GitHubActionMessage";
import { GitHubMarkdownComposer } from "./GitHubMarkdownComposer";
import {
  PrConflictResolveButton,
  PrConflictResolveNotices,
  usePrConflictResolve,
} from "./PrConflictResolveControl";
import {
  IconBranch,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconMoreHorizontal,
} from "./Icons";

export type ActiveActionPanel = "none" | "comment" | "review" | "merge" | "edit" | "close_confirm";

type MergeMethod = "squash" | "merge" | "rebase";
type ReviewEvent = "comment" | "approve" | "request_changes";

const MERGE_METHODS: ReadonlyArray<{ id: MergeMethod; label: string }> = [
  { id: "squash", label: "スカッシュマージ" },
  { id: "merge", label: "マージコミット" },
  { id: "rebase", label: "リベースマージ" },
];

const REVIEW_EVENTS: ReadonlyArray<{ id: ReviewEvent; label: string }> = [
  { id: "comment", label: "コメント" },
  { id: "approve", label: "承認" },
  { id: "request_changes", label: "修正依頼" },
];

export const GitHubUnifiedCommentPanel: React.FC<{
  kind: "issue" | "pr";
  number: number;
  repoPath: string;
  draft: string;
  onChangeDraft: (val: string) => void;
  onSubmitted: () => void | Promise<void>;
  onClose: () => void;
}> = ({ kind, number, repoPath, draft, onChangeDraft, onSubmitted, onClose }) => {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const path = kind === "pr" ? "/api/github/pr/comment" : "/api/github/issue/comment";

  const handleSubmit = async () => {
    const trimmed = draft.trim();
    if (!trimmed) return;
    setBusy(true);
    setError(null);
    const res = await postGitHubAction(path, {
      number,
      repo_path: repoPath,
      body: trimmed,
    });
    setBusy(false);
    if (!res.ok) {
      setError(res.error || "コメントの送信に失敗しました");
      return;
    }
    onChangeDraft("");
    await onSubmitted();
  };

  return (
    <section className="gh-unified-panel" aria-label="コメント入力">
      <div className="gh-unified-panel-head">
        <span>コメントを追加</span>
        <button type="button" className="gh-action-btn" onClick={onClose} disabled={busy}>
          閉じる
        </button>
      </div>
      {error && (
        <div className="gh-action-error" role="alert">
          {error}
        </div>
      )}
      <GitHubMarkdownComposer
        value={draft}
        onChange={onChangeDraft}
        placeholder="コメントを入力 (Markdown)"
        submitLabel="コメントを送信"
        busy={busy}
        disabled={!draft.trim()}
        rows={3}
        ariaLabel="コメント入力"
        onSubmit={() => void handleSubmit()}
      />
    </section>
  );
};

export const GitHubUnifiedReviewPanel: React.FC<{
  detail: GitHubPrDetail;
  repoPath: string;
  viewerLogin?: string | undefined;
  draft: string;
  onChangeDraft: (val: string) => void;
  onSubmitted: () => void | Promise<void>;
  onClose: () => void;
}> = ({ detail, repoPath, viewerLogin, draft, onChangeDraft, onSubmitted, onClose }) => {
  const selfPr = isPrSelfAuthored(detail.author, viewerLogin);
  const [event, setEvent] = useState<ReviewEvent>("comment");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const effectiveEvent: ReviewEvent = selfPr && event !== "comment" ? "comment" : event;
  const requiresBody = effectiveEvent === "comment" || effectiveEvent === "request_changes";
  const canSubmit = !busy && (!requiresBody || Boolean(draft.trim()));

  const handleSubmit = async () => {
    if (!canSubmit) return;
    setBusy(true);
    setError(null);
    const res = await postGitHubAction("/api/github/pr/review", {
      number: detail.number,
      repo_path: repoPath,
      event: effectiveEvent,
      body: draft.trim(),
      prAuthor: detail.author,
    });
    setBusy(false);
    if (!res.ok) {
      setError(res.error || "レビューの送信に失敗しました");
      return;
    }
    onChangeDraft("");
    await onSubmitted();
  };

  return (
    <section className="gh-unified-panel" aria-label="レビュー送信">
      <div className="gh-unified-panel-head">
        <span>レビューを送信</span>
        <div className="filter-pill-group" role="group" aria-label="レビュー種別">
          {REVIEW_EVENTS.map((opt) => {
            const disabled = busy || (selfPr && opt.id !== "comment");
            return (
              <button
                key={opt.id}
                type="button"
                className={`filter-pill-btn ${effectiveEvent === opt.id ? "active" : ""}`}
                disabled={disabled}
                onClick={() => setEvent(opt.id)}
              >
                {opt.label}
              </button>
            );
          })}
        </div>
        <button type="button" className="gh-action-btn" onClick={onClose} disabled={busy}>
          閉じる
        </button>
      </div>
      {selfPr && (
        <div className="gh-pr-self-note">
          自分が作成した PR では承認・修正依頼を行えません（コメントのみ送信できます）。
        </div>
      )}
      {error && (
        <div className="gh-action-error" role="alert">
          {error}
        </div>
      )}
      <GitHubMarkdownComposer
        value={draft}
        onChange={onChangeDraft}
        placeholder="レビューコメントを入力 (Markdown)"
        submitLabel="レビューを送信"
        busy={busy}
        disabled={!canSubmit}
        rows={3}
        ariaLabel="レビューコメント"
        onSubmit={() => void handleSubmit()}
      />
    </section>
  );
};

export const GitHubUnifiedMergePanel: React.FC<{
  detail: GitHubPrDetail;
  repoPath: string;
  epics?: EpicGroup[] | undefined;
  quickSessions?: QuickStandaloneSession[] | undefined;
  onSendPrConflictFix?:
    | ((target: LinkedSessionTarget, pr: GitHubPrDetail) => Promise<SendPrConflictFixResult>)
    | undefined;
  onNavigateToEpicItem?: ((epicId: string, itemId: string) => void) | undefined;
  onNavigateToQuickSession?: ((quickId: string) => void) | undefined;
  onRefreshAll: () => void | Promise<void>;
  onBranchDeleteNotice: (notice: BranchDeleteNotice | null) => void;
  onClose: () => void;
}> = ({
  detail,
  repoPath,
  epics = [],
  quickSessions = [],
  onSendPrConflictFix,
  onNavigateToEpicItem,
  onNavigateToQuickSession,
  onRefreshAll,
  onBranchDeleteNotice,
  onClose,
}) => {
  const isFork = detail.isCrossRepository === true;
  const [method, setMethod] = useState<MergeMethod>("squash");
  const [deleteBranch, setDeleteBranch] = useState(!isFork);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ message: string; detail?: string | undefined } | null>(
    null
  );
  const conflictResolve = usePrConflictResolve({
    detail,
    epics,
    quickSessions,
    disabled: busy,
    onSendPrConflictFix,
  });

  useEffect(() => {
    setDeleteBranch(!isFork);
  }, [detail.number, isFork]);

  if (detail.state.toUpperCase() !== "OPEN") {
    return null;
  }

  const readiness = summarizePrMergeReadiness(detail);
  const showConflictResolve = isPrConflictResolvable(detail);

  const handleMerge = async () => {
    setBusy(true);
    setError(null);
    onBranchDeleteNotice(null);
    const res = await postGitHubAction("/api/github/pr/merge", {
      number: detail.number,
      repo_path: repoPath,
      method,
      deleteBranch: isFork ? false : deleteBranch,
    });
    setBusy(false);
    if (!res.ok) {
      setError({ message: res.error || "PR のマージに失敗しました", detail: res.errorDetail });
      // The bridge reply was lost, so only a fresh PR state tells whether the merge landed.
      if (res.outcomeUnknown) void onRefreshAll();
      return;
    }
    onBranchDeleteNotice(formatMergeResultNotice(res));
    onClose();
    await onRefreshAll();
  };

  return (
    <section className="gh-unified-panel gh-pr-merge-box" aria-label="PR マージ確認">
      <div className="gh-pr-merge-status-row">
        <span className={`gh-pr-readiness-pill ${readiness.mergeableTone}`}>
          {readiness.mergeableLabel}
        </span>
        <PrConflictResolveButton show={showConflictResolve} state={conflictResolve} disabled={busy} />
        <span className={`gh-pr-readiness-pill ${readiness.checksTone}`}>
          {readiness.checksLabel}
        </span>
        {detail.isDraft && (
          <span className="gh-pr-readiness-pill warn">Draft のためマージ不可</span>
        )}
      </div>

      <PrConflictResolveNotices
        show={showConflictResolve}
        state={conflictResolve}
        onNavigateToEpicItem={onNavigateToEpicItem}
        onNavigateToQuickSession={onNavigateToQuickSession}
      />

      <div className="gh-pr-merge-controls">
        <div className="filter-pill-group" role="group" aria-label="マージ方式">
          {MERGE_METHODS.map((opt) => (
            <button
              key={opt.id}
              type="button"
              className={`filter-pill-btn ${method === opt.id ? "active" : ""}`}
              disabled={busy}
              onClick={() => setMethod(opt.id)}
            >
              {opt.label}
            </button>
          ))}
        </div>

        <label className="gh-pr-delete-branch-label">
          <input
            type="checkbox"
            checked={!isFork && deleteBranch}
            onChange={(e) => setDeleteBranch(e.target.checked)}
            disabled={busy || isFork}
          />
          <span>ブランチ ({detail.headRefName}) を削除</span>
        </label>
        {isFork && (
          <span className="gh-fork-branch-note">
            フォークからの PR のため、ベースリポジトリ側のブランチ削除は無効です
          </span>
        )}

        <button
          type="button"
          className="gh-action-btn primary"
          disabled={busy || !readiness.canMerge}
          onClick={() => void handleMerge()}
        >
          {busy ? "マージ中..." : "マージを実行"}
        </button>
        <button type="button" className="gh-action-btn" disabled={busy} onClick={onClose}>
          キャンセル
        </button>
      </div>

      {error && <GitHubActionErrorMessage message={error.message} detail={error.detail} />}
    </section>
  );
};

export interface MoreMenuItem {
  id: string;
  label: string;
  danger?: boolean | undefined;
  onClick: () => void;
}

export const GitHubMoreActionsMenu: React.FC<{
  disabled?: boolean | undefined;
  items: MoreMenuItem[];
  epics?: EpicGroup[] | undefined;
  linkedEpicIds?: Set<string> | undefined;
  onSelectEpic?: ((epicId: string) => void) | undefined;
}> = ({ disabled, items, epics, linkedEpicIds, onSelectEpic }) => {
  const [open, setOpen] = useState(false);
  const [epicSubOpen, setEpicSubOpen] = useState(false);

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="gh-action-btn gh-more-btn"
        disabled={disabled}
        onClick={() => {
          setOpen((prev) => !prev);
          setEpicSubOpen(false);
        }}
        aria-label="その他の操作"
        title="その他の操作"
      >
        <IconMoreHorizontal />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div
            className="codex-inline-popover drop-down align-right gh-more-actions-popover"
            onClick={(e) => e.stopPropagation()}
          >
            {epics && onSelectEpic && (
              <>
                <button
                  type="button"
                  className="codex-popover-option"
                  onClick={() => setEpicSubOpen((prev) => !prev)}
                >
                  <span>Epicへ追加</span>
                  <IconChevronRight />
                </button>
                {epicSubOpen && (
                  <div className="gh-more-sublist">
                    {epics.length === 0 ? (
                      <div className="codex-issue-empty">Epic がありません</div>
                    ) : (
                      epics.map((ep) => {
                        const already = linkedEpicIds?.has(ep.id) ?? false;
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
                )}
              </>
            )}
            {items.map((item) => (
              <button
                key={item.id}
                type="button"
                className={`codex-popover-option ${item.danger ? "danger" : ""}`}
                onClick={() => {
                  setOpen(false);
                  item.onClick();
                }}
              >
                <span>{item.label}</span>
              </button>
            ))}
          </div>
        </>
      )}
    </div>
  );
};

export const SessionLinkPopover: React.FC<{
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  headRefName?: string | undefined;
  issueNumber?: number | undefined;
  prNumber?: number | undefined;
  label: string;
  onSelect: (target: SessionLinkTarget) => void;
}> = ({ epics, quickSessions, headRefName, issueNumber, prNumber, label, onSelect }) => {
  const [open, setOpen] = useState(false);
  const candidates = useMemo(
    () => collectSessionLinkCandidates(epics, quickSessions, { headRefName, issueNumber, prNumber }),
    [epics, quickSessions, headRefName, issueNumber, prNumber]
  );

  return (
    <div className="codex-inline-popover-anchor">
      <button type="button" className="gh-action-btn" onClick={() => setOpen((prev) => !prev)}>
        <IconBranch />
        <span>{label}</span>
        <IconChevronDown />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div
            className="codex-inline-popover drop-down align-right gh-issue-epic-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="codex-popover-section-label">紐付けを追加するセッションを選択</div>
            {candidates.length === 0 ? (
              <div className="codex-issue-empty">選択できるセッションがありません</div>
            ) : (
              candidates.slice(0, 20).map((c, idx) => (
                <button
                  key={idx}
                  type="button"
                  disabled={c.alreadyLinked}
                  className={`codex-popover-option ${c.branchMatches ? "active" : ""}`}
                  onClick={() => {
                    onSelect(c.target);
                    setOpen(false);
                  }}
                >
                  <span>
                    {c.branchMatches ? "★ " : ""}
                    {c.label}
                    {c.alreadyLinked ? "（紐付け済み）" : ""}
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
