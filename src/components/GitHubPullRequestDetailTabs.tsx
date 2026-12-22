import React, { useEffect, useMemo, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  extractFileDiffFromUnifiedDiff,
  parseGitHubPrDiffResponse,
} from "../lib/githubPullRequests";
import {
  GITHUB_DIFF_STALE_MS,
  getCachedPrDiff,
  isCacheFresh,
  setCachedPrDiff,
} from "../lib/githubViewCache";
import { readJsonRecord } from "../lib/workspaceGuards";
import type { GitHubPrDetail } from "../types/kanban";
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

const PrConversationTab: React.FC<{
  detail: GitHubPrDetail;
  commentsRef: React.RefObject<HTMLElement>;
}> = ({ detail, commentsRef }) => (
  <>
    <section className="gh-issue-detail-body-section">
      <MarkdownMessage
        text={detail.body.trim() || "（本文なし）"}
        renderImages
        imageUrlMap={detail.imageUrlMap}
      />
    </section>
    <section ref={commentsRef} className="gh-issue-comments-section">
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
  const diffLines = useMemo(() => (fileDiff ? fileDiff.split("\n") : []), [fileDiff]);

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
          {diffLines.map((line, idx) => (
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

const PrFilesTab: React.FC<{ detail: GitHubPrDetail; repoPath: string }> = ({
  detail,
  repoPath,
}) => {
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);
  const [diffEntry, setDiffEntry] = useState<PrDiffCacheEntry | null>(null);

  useEffect(() => {
    setSelectedFile(null);
    const cached = getCachedPrDiff(repoPath, detail.number);
    setDiffEntry(cached ?? null);
    setDiffLoading(false);
  }, [repoPath, detail.number]);

  const handleSelectFile = async (path: string) => {
    if (selectedFile === path) {
      setSelectedFile(null);
      return;
    }
    setSelectedFile(path);
    const cached = getCachedPrDiff(repoPath, detail.number);
    if (cached && isCacheFresh(cached.fetchedAt, GITHUB_DIFF_STALE_MS)) {
      setDiffEntry(cached);
      return;
    }
    if (diffEntry && diffEntry.prNumber === detail.number && cached && isCacheFresh(cached.fetchedAt, GITHUB_DIFF_STALE_MS)) {
      return;
    }
    setDiffLoading(true);
    try {
      const res = await apiFetch(buildPrDiffUrl(repoPath, detail.number));
      const data = await readJsonRecord(res);
      const parsed = parseGitHubPrDiffResponse(data);
      const nextEntry = {
        prNumber: detail.number,
        diff: parsed.diff,
        truncated: parsed.truncated,
        ...(parsed.error ? { error: parsed.error } : {}),
      };
      setDiffEntry(nextEntry);
      if (!parsed.error) {
        setCachedPrDiff(repoPath, detail.number, {
          ...nextEntry,
          fetchedAt: Date.now(),
        });
      }
    } catch {
      setDiffEntry({
        prNumber: detail.number,
        diff: "",
        truncated: false,
        error: "差分の取得に失敗しました",
      });
    } finally {
      setDiffLoading(false);
    }
  };

  if (detail.files.length === 0) {
    return (
      <section className="gh-pr-tab-panel">
        <div className="gh-issue-comments-empty">変更されたファイルはありません</div>
      </section>
    );
  }

  return (
    <section className="gh-pr-tab-panel">
      <div className="gh-pr-files-list">
        {detail.files.map((f) => {
          const active = selectedFile === f.path;
          return (
            <button
              key={f.path}
              type="button"
              className={`gh-pr-file-row ${active ? "active" : ""}`}
              onClick={() => void handleSelectFile(f.path)}
            >
              <span className="gh-pr-file-path">{f.path}</span>
              <span className="gh-pr-file-stat">
                <span className="add">+{f.additions}</span>
                <span className="del">-{f.deletions}</span>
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
  activeTab: PrDetailTabId;
  onChangeTab: (tab: PrDetailTabId) => void;
  commentsRef: React.RefObject<HTMLElement>;
}> = ({ detail, repoPath, activeTab, onChangeTab, commentsRef }) => {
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
        <PrConversationTab detail={detail} commentsRef={commentsRef} />
      )}
      {activeTab === "commits" && <PrCommitsTab detail={detail} />}
      {activeTab === "checks" && <PrChecksTab detail={detail} />}
      {activeTab === "files" && <PrFilesTab detail={detail} repoPath={repoPath} />}
    </>
  );
};
