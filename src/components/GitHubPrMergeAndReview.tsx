import React, { useEffect, useState } from "react";
import {
  formatBranchDeleteNotice,
  isPrSelfAuthored,
  postGitHubAction,
  summarizePrMergeReadiness,
  type BranchDeleteNotice,
} from "../lib/githubActions";
import type { GitHubPrDetail } from "../types/kanban";
import { GitHubMarkdownComposer } from "./GitHubMarkdownComposer";

type MergeMethod = "squash" | "merge" | "rebase";
type ReviewEvent = "comment" | "approve" | "request_changes";

const MERGE_METHODS: ReadonlyArray<{ id: MergeMethod; label: string }> = [
  { id: "squash", label: "Squash and merge" },
  { id: "merge", label: "Create a merge commit" },
  { id: "rebase", label: "Rebase and merge" },
];

export interface GitHubPrMergeBoxProps {
  detail: GitHubPrDetail;
  repoPath: string;
  onRefreshAll: () => void | Promise<void>;
  onBranchDeleteNotice: (notice: BranchDeleteNotice | null) => void;
}

export const GitHubPrMergeBox: React.FC<GitHubPrMergeBoxProps> = ({
  detail,
  repoPath,
  onRefreshAll,
  onBranchDeleteNotice,
}) => {
  const isFork = detail.isCrossRepository === true;
  const [method, setMethod] = useState<MergeMethod>("squash");
  const [deleteBranch, setDeleteBranch] = useState(!isFork);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setDeleteBranch(!isFork);
  }, [detail.number, isFork]);

  if (detail.state.toUpperCase() !== "OPEN") {
    return null;
  }

  const readiness = summarizePrMergeReadiness(detail);
  const selectedMethodLabel =
    MERGE_METHODS.find((m) => m.id === method)?.label ?? "Squash and merge";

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
    setConfirmOpen(false);
    if (!res.ok) {
      setError(res.error || "PR のマージに失敗しました");
      return;
    }
    onBranchDeleteNotice(
      formatBranchDeleteNotice(res.branchDeleteStatus, res.branchDeleteMessage)
    );
    await onRefreshAll();
  };

  return (
    <section className="gh-pr-merge-box" aria-label="PR マージ操作">
      <div className="gh-pr-merge-status-row">
        <span className={`gh-pr-readiness-pill ${readiness.mergeableTone}`}>
          {readiness.mergeableLabel}
        </span>
        <span className={`gh-pr-readiness-pill ${readiness.checksTone}`}>
          {readiness.checksLabel}
        </span>
        {detail.isDraft && (
          <span className="gh-pr-readiness-pill warn">Draft のためマージ不可</span>
        )}
      </div>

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
            checked={isFork ? false : deleteBranch}
            onChange={(e) => setDeleteBranch(e.target.checked)}
            disabled={busy || isFork}
          />
          <span>マージ後にリモートブランチ ({detail.headRefName}) を削除</span>
        </label>
        {isFork && (
          <span className="gh-fork-branch-note">
            フォークからの PR のため、ベースリポジトリ側のブランチ削除は無効です
          </span>
        )}

        {!confirmOpen ? (
          <button
            type="button"
            className="gh-action-btn primary"
            disabled={busy || !readiness.canMerge}
            onClick={() => setConfirmOpen(true)}
          >
            マージする
          </button>
        ) : (
          <div className="gh-inline-confirm-bar">
            <span>
              「{selectedMethodLabel}」で #{detail.number} をマージしますか？
            </span>
            <button
              type="button"
              className="gh-action-btn primary"
              disabled={busy}
              onClick={() => void handleMerge()}
            >
              マージを実行
            </button>
            <button
              type="button"
              className="gh-action-btn"
              disabled={busy}
              onClick={() => setConfirmOpen(false)}
            >
              キャンセル
            </button>
          </div>
        )}
      </div>

      {error && (
        <div className="gh-action-error" role="alert">
          {error}
        </div>
      )}
    </section>
  );
};

export interface GitHubPrReviewBoxProps {
  detail: GitHubPrDetail;
  repoPath: string;
  viewerLogin?: string | undefined;
  onRefreshAll: () => void | Promise<void>;
}

export const GitHubPrReviewBox: React.FC<GitHubPrReviewBoxProps> = ({
  detail,
  repoPath,
  viewerLogin,
  onRefreshAll,
}) => {
  const selfAuthored = isPrSelfAuthored(detail.author, viewerLogin);
  const [event, setEvent] = useState<ReviewEvent>("comment");
  const [body, setBody] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const effectiveEvent: ReviewEvent =
    selfAuthored && event !== "comment" ? "comment" : event;

  const handleSubmit = async () => {
    const trimmed = body.trim();
    if (effectiveEvent === "request_changes" && !trimmed) {
      setError("変更要求にはコメント本文が必要です");
      return;
    }
    if (effectiveEvent === "comment" && !trimmed) {
      setError("コメントを入力してください");
      return;
    }
    setBusy(true);
    setError(null);
    const res = await postGitHubAction("/api/github/pr/review", {
      number: detail.number,
      repo_path: repoPath,
      event: effectiveEvent,
      body: trimmed,
      prAuthor: detail.author,
    });
    setBusy(false);
    if (!res.ok) {
      setError(res.error || "レビューの送信に失敗しました");
      return;
    }
    setBody("");
    await onRefreshAll();
  };

  return (
    <section className="gh-pr-review-box" aria-label="PR レビュー送信">
      <div className="gh-pr-review-head">
        <span className="gh-pr-review-title">レビューを送信</span>
        <div className="filter-pill-group" role="group" aria-label="レビュー種別">
          <button
            type="button"
            className={`filter-pill-btn ${effectiveEvent === "comment" ? "active" : ""}`}
            disabled={busy}
            onClick={() => setEvent("comment")}
          >
            Comment
          </button>
          <button
            type="button"
            className={`filter-pill-btn ${effectiveEvent === "approve" ? "active" : ""}`}
            disabled={busy || selfAuthored}
            onClick={() => setEvent("approve")}
          >
            Approve
          </button>
          <button
            type="button"
            className={`filter-pill-btn ${effectiveEvent === "request_changes" ? "active" : ""}`}
            disabled={busy || selfAuthored}
            onClick={() => setEvent("request_changes")}
          >
            Request changes
          </button>
        </div>
      </div>

      {selfAuthored && (
        <div className="gh-self-review-notice">
          自分が作成した PR では Approve・Request changes を行えません（GitHub の仕様により制限されています）。Comment のみ送信できます。
        </div>
      )}

      {error && (
        <div className="gh-action-error" role="alert">
          {error}
        </div>
      )}

      <GitHubMarkdownComposer
        value={body}
        onChange={setBody}
        placeholder="レビューコメントを入力 (Markdown)"
        submitLabel="レビューを送信"
        busy={busy}
        disabled={effectiveEvent !== "approve" && !body.trim()}
        rows={3}
        ariaLabel="レビューコメント"
        onSubmit={() => void handleSubmit()}
      />
    </section>
  );
};
