import React, { useEffect, useMemo, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { postGitHubAction, type BranchDeleteNotice } from "../lib/githubActions";
import {
  extractFileDiffFromUnifiedDiff,
  parseGitHubPrDiffResponse,
} from "../lib/githubPullRequests";
import { readJsonRecord } from "../lib/workspaceGuards";
import type { GitHubPrDetail } from "../types/kanban";
import { GitHubMarkdownComposer } from "./GitHubMarkdownComposer";
import { GitHubPrMergeBox, GitHubPrReviewBox } from "./GitHubPrMergeAndReview";
import { GitHubTitleBodyEditor } from "./GitHubTitleBodyEditor";
import { IconExternalIde } from "./Icons";
import { MarkdownMessage } from "./MarkdownMessage";

export type PrDetailTabId = "conversation" | "commits" | "checks" | "files";

interface PrDiffCacheEntry {
  prNumber: number;
  diff: string;
  truncated: boolean;
  error?: string | undefined;
}

function buildPrDiffUrl(repoPath: string, number: number): string {
  const qs = new URLSearchParams();
  if (repoPath) qs.set("repo_path", repoPath);
  qs.set("number", String(number));
  return `${BRIDGE_BASE_URL}/api/github/pr-diff?${qs.toString()}`;
}

function classifyDiffLineClass(line: string): string {
  if (line.startsWith("+") && !line.startsWith("+++")) return "diff-line add";
  if (line.startsWith("-") && !line.startsWith("---")) return "diff-line del";
  if (line.startsWith("@@")) return "diff-line hunk";
  return "diff-line";
}

const PrCommentSectionComposer: React.FC<{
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
    const res = await postGitHubAction("/api/github/pr/comment", {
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
    <section className="gh-comment-composer-section" aria-label="PR コメント入力">
      {error && (
        <div className="gh-action-error" role="alert">
          {error}
        </div>
      )}
      <GitHubMarkdownComposer
        value={body}
        onChange={setBody}
        placeholder="PR にコメントを入力 (Markdown)"
        submitLabel="コメントを送信"
        busy={busy}
        disabled={!body.trim()}
        rows={3}
        ariaLabel="PR コメント"
        onSubmit={() => void handleSubmit()}
      />
    </section>
  );
};

const PrConversationTab: React.FC<{
  detail: GitHubPrDetail;
  repoPath: string;
  viewerLogin?: string | undefined;
  editing: boolean;
  onCancelEdit: () => void;
  onRefreshAll: () => void | Promise<void>;
  onBranchDeleteNotice: (notice: BranchDeleteNotice | null) => void;
}> = ({
  detail,
  repoPath,
  viewerLogin,
  editing,
  onCancelEdit,
  onRefreshAll,
  onBranchDeleteNotice,
}) => (
  <>
    {editing ? (
      <GitHubTitleBodyEditor
        kind="pr"
        number={detail.number}
        repoPath={repoPath}
        prAuthor={detail.author}
        initialTitle={detail.title}
        initialBody={detail.body}
        onSaved={onRefreshAll}
        onCancel={onCancelEdit}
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
    <GitHubPrMergeBox
      detail={detail}
      repoPath={repoPath}
      onRefreshAll={onRefreshAll}
      onBranchDeleteNotice={onBranchDeleteNotice}
    />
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
                {r.body && (
                  <MarkdownMessage
                    text={r.body}
                    renderImages
                    imageUrlMap={detail.imageUrlMap}
                  />
                )}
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
              <MarkdownMessage
                text={c.body}
                renderImages
                imageUrlMap={detail.imageUrlMap}
              />
            </div>
          ))}
        </div>
      )}
      <GitHubPrReviewBox
        detail={detail}
        repoPath={repoPath}
        viewerLogin={viewerLogin}
        onRefreshAll={onRefreshAll}
      />
      <PrCommentSectionComposer
        number={detail.number}
        repoPath={repoPath}
        onRefreshAll={onRefreshAll}
      />
    </section>
  </>
);

const PrCommitsTab: React.FC<{ detail: GitHubPrDetail }> = ({ detail }) => (
  <section className="gh-pr-tab-panel">
    {detail.commits.length === 0 ? (
      <div className="gh-issue-comments-empty">コミットはありません</div>
    ) : (
      <div className="gh-pr-checks-list">
        {detail.commits.map((c) => (
          <div key={c.oid} className="gh-pr-commit-row">
            <code className="gh-pr-commit-sha">{c.oid.slice(0, 7)}</code>
            <span className="gh-pr-commit-msg">{c.messageHeadline || "（メッセージなし）"}</span>
            <span className="gh-issue-meta-muted">
              {c.author ? `@${c.author}` : ""}
              {c.committedDate ? ` · ${c.committedDate.slice(0, 10)}` : ""}
            </span>
          </div>
        ))}
      </div>
    )}
  </section>
);

const PrChecksTab: React.FC<{ detail: GitHubPrDetail }> = ({ detail }) => (
  <section className="gh-pr-tab-panel">
    {detail.checks.length === 0 ? (
      <div className="gh-issue-comments-empty">チェックはありません</div>
    ) : (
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
    )}
  </section>
);

const PrSelectedFileDiffView: React.FC<{
  detail: GitHubPrDetail;
  selectedFile: string;
  loading: boolean;
  diffEntry: PrDiffCacheEntry | null;
}> = ({ detail, selectedFile, loading, diffEntry }) => {
  const fileDiff = useMemo(
    () => (diffEntry?.diff ? extractFileDiffFromUnifiedDiff(diffEntry.diff, selectedFile) : ""),
    [diffEntry, selectedFile]
  );

  if (loading) {
    return <div className="gh-issue-comments-empty">差分を読み込み中...</div>;
  }
  if (diffEntry?.error) {
    return <div className="gh-issue-comments-empty">{diffEntry.error}</div>;
  }
  const githubFilesUrl = detail.url ? `${detail.url}/files` : "";

  return (
    <div className="gh-pr-diff-panel">
      {diffEntry?.truncated && (
        <div className="gh-pr-diff-truncated-banner">
          <span>差分が出力上限を超えたため、一部が切り詰められました。</span>
          {githubFilesUrl && (
            <a
              href={githubFilesUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="gh-issue-github-btn"
            >
              <IconExternalIde />
              <span>GitHubで全差分を見る</span>
            </a>
          )}
        </div>
      )}
      {fileDiff ? (
        <pre className="diff-code-pre">
          {fileDiff.split("\n").map((line, idx) => (
            <div key={idx} className={classifyDiffLineClass(line)}>
              {line}
            </div>
          ))}
        </pre>
      ) : (
        <div className="gh-issue-comments-empty">
          {diffEntry?.truncated
            ? "このファイルの差分は出力上限を超えたため表示できません。GitHubで確認してください。"
            : "（このファイルの差分は表示できません）"}
        </div>
      )}
    </div>
  );
};

const PrFilesTab: React.FC<{
  detail: GitHubPrDetail;
  repoPath: string;
}> = ({ detail, repoPath }) => {
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [diffEntry, setDiffEntry] = useState<PrDiffCacheEntry | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);

  useEffect(() => {
    setSelectedFile(null);
    setDiffEntry(null);
    setDiffLoading(false);
  }, [detail.number]);

  const handleSelectFile = async (path: string) => {
    setSelectedFile((prev) => (prev === path ? null : path));
    if (diffEntry?.prNumber === detail.number || diffLoading) return;
    setDiffLoading(true);
    try {
      const res = await apiFetch(buildPrDiffUrl(repoPath, detail.number));
      const data = await readJsonRecord(res);
      const parsed = parseGitHubPrDiffResponse(data);
      setDiffEntry({
        prNumber: detail.number,
        diff: parsed.diff,
        truncated: parsed.truncated,
        error: parsed.error,
      });
    } catch {
      setDiffEntry({
        prNumber: detail.number,
        diff: "",
        truncated: false,
        error: "PR 差分の取得に失敗しました",
      });
    } finally {
      setDiffLoading(false);
    }
  };

  if (detail.files.length === 0) {
    return (
      <section className="gh-pr-tab-panel">
        <div className="gh-issue-comments-empty">変更ファイルはありません</div>
      </section>
    );
  }

  return (
    <section className="gh-pr-tab-panel">
      <div className="gh-pr-files-list">
        {detail.files.map((f) => {
          const isSelected = selectedFile === f.path;
          return (
            <button
              key={f.path}
              type="button"
              className={`gh-pr-file-row clickable ${isSelected ? "selected" : ""}`}
              onClick={() => void handleSelectFile(f.path)}
            >
              <span className="gh-pr-file-path">{f.path}</span>
              <span className="header-diff-stat">
                <span className="diff-plus">+{f.additions}</span>{" "}
                <span className="diff-minus">-{f.deletions}</span>
              </span>
            </button>
          );
        })}
      </div>
      {selectedFile && (
        <PrSelectedFileDiffView
          detail={detail}
          selectedFile={selectedFile}
          loading={diffLoading}
          diffEntry={diffEntry}
        />
      )}
    </section>
  );
};

export const GitHubPullRequestDetailTabs: React.FC<{
  detail: GitHubPrDetail;
  repoPath: string;
  viewerLogin?: string | undefined;
  activeTab: PrDetailTabId;
  editing: boolean;
  onCancelEdit: () => void;
  onChangeTab: (tab: PrDetailTabId) => void;
  onRefreshAll: () => void | Promise<void>;
  onBranchDeleteNotice: (notice: BranchDeleteNotice | null) => void;
}> = ({
  detail,
  repoPath,
  viewerLogin,
  activeTab,
  editing,
  onCancelEdit,
  onChangeTab,
  onRefreshAll,
  onBranchDeleteNotice,
}) => {
  const tabs: Array<{ id: PrDetailTabId; label: string; count: number }> = [
    {
      id: "conversation",
      label: "会話",
      count: detail.reviews.length + detail.comments.length,
    },
    { id: "commits", label: "コミット", count: detail.commits.length },
    { id: "checks", label: "チェック", count: detail.checks.length },
    { id: "files", label: "ファイル変更", count: detail.files.length },
  ];

  return (
    <>
      <nav className="gh-pr-tabs-bar" aria-label="PR詳細タブ">
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            className={`gh-pr-tab-btn ${activeTab === tab.id ? "active" : ""}`}
            onClick={() => onChangeTab(tab.id)}
          >
            <span>{tab.label}</span>
            <span className="gh-pr-tab-count">{tab.count}</span>
          </button>
        ))}
      </nav>
      {activeTab === "conversation" && (
        <PrConversationTab
          detail={detail}
          repoPath={repoPath}
          viewerLogin={viewerLogin}
          editing={editing}
          onCancelEdit={onCancelEdit}
          onRefreshAll={onRefreshAll}
          onBranchDeleteNotice={onBranchDeleteNotice}
        />
      )}
      {activeTab === "commits" && <PrCommitsTab detail={detail} />}
      {activeTab === "checks" && <PrChecksTab detail={detail} />}
      {activeTab === "files" && <PrFilesTab detail={detail} repoPath={repoPath} />}
    </>
  );
};
