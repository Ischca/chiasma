import React, { useMemo, useState } from "react";
import { summarizeEpicGitHubLinks } from "../lib/githubPullRequests";
import type {
  CenterMode,
  ChangePrItem,
  EpicGroup,
  EpicSubItem,
  LinkedPrInfo,
} from "../types/kanban";
import {
  IconChevronDown,
  IconChevronRight,
  IconExternalIde,
  IconIssue,
} from "./Icons";

export interface EpicLinkedGitHubPanelProps {
  activeEpic: EpicGroup;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
}

function formatPrStateLabel(pr: LinkedPrInfo): string {
  if (pr.isDraft) return "Draft";
  const upper = pr.state.toUpperCase();
  if (upper === "MERGED") return "Merged";
  if (upper === "CLOSED") return "Closed";
  return "Open";
}

function resolveCiBadge(
  item: EpicSubItem,
  changes: ChangePrItem[]
): { label: string; tone: "passed" | "failed" | "draft" } | null {
  const matched = changes.find(
    (c) =>
      c.sessionId === item.id ||
      (item.linkedPr?.number && c.prNumber === item.linkedPr.number)
  );
  if (!matched) return null;
  const label =
    matched.ciStatusLabel ||
    (matched.ciStatus === "failed"
      ? "CI失敗"
      : matched.ciStatus === "draft"
      ? "Draft"
      : "CI通過");
  return { label, tone: matched.ciStatus };
}

const IssueCell: React.FC<{
  item: EpicSubItem;
  onOpenViewer: () => void;
}> = ({ item, onOpenViewer }) => {
  if (!item.issueNumber || item.issueNumber <= 0) {
    return <span className="epic-gh-unlinked">未紐付け</span>;
  }
  const isClosed = item.issueState?.toUpperCase() === "CLOSED";
  return (
    <div className="epic-gh-cell-wrap">
      <span className={`epic-gh-pill ${isClosed ? "closed" : "open"}`}>
        {isClosed ? "Closed" : "Open"}
      </span>
      <span className="epic-gh-code">#{item.issueNumber}</span>
      <button
        type="button"
        className="epic-gh-link-btn"
        title="Issue閲覧ビューで開く"
        onClick={onOpenViewer}
      >
        <IconIssue />
        <span>閲覧</span>
      </button>
      {item.issueUrl && (
        <a
          href={item.issueUrl}
          target="_blank"
          rel="noopener noreferrer"
          className="epic-gh-ext-link"
          title="GitHub で Issue を開く"
        >
          <IconExternalIde />
        </a>
      )}
    </div>
  );
};

const PrCell: React.FC<{
  item: EpicSubItem;
  changes: ChangePrItem[];
}> = ({ item, changes }) => {
  const pr = item.linkedPr;
  if (!pr) {
    return <span className="epic-gh-unlinked">未紐付け</span>;
  }
  const ci = resolveCiBadge(item, changes);
  const upperState = pr.state.toUpperCase();
  const stateTone =
    upperState === "MERGED"
      ? "merged"
      : upperState === "CLOSED"
      ? "closed"
      : pr.isDraft
      ? "draft"
      : "open";
  return (
    <div className="epic-gh-cell-wrap">
      <span className={`epic-gh-pill ${stateTone}`}>{formatPrStateLabel(pr)}</span>
      <span className="epic-gh-code">PR #{pr.number}</span>
      {ci && <span className={`epic-gh-ci-pill ${ci.tone}`}>{ci.label}</span>}
      {pr.reviewDecision && (
        <span className="epic-gh-review-tag">{pr.reviewDecision}</span>
      )}
      {pr.url && (
        <a
          href={pr.url}
          target="_blank"
          rel="noopener noreferrer"
          className="epic-gh-ext-link"
          title="GitHub で PR を開く"
        >
          <IconExternalIde />
        </a>
      )}
    </div>
  );
};

export const EpicLinkedGitHubPanel: React.FC<EpicLinkedGitHubPanelProps> = (props) => {
  const { activeEpic, setSelectedSubItemId, setCenterMode } = props;
  const [expanded, setExpanded] = useState(true);

  const summary = useMemo(() => summarizeEpicGitHubLinks(activeEpic), [activeEpic]);

  return (
    <section className="epic-linked-gh-panel">
      <header className="epic-linked-gh-header">
        <button
          type="button"
          className="epic-linked-gh-toggle"
          onClick={() => setExpanded((v) => !v)}
        >
          {expanded ? <IconChevronDown /> : <IconChevronRight />}
          <span className="epic-linked-gh-title">PR・Issue</span>
        </button>
        <div className="epic-linked-gh-summary">
          <span className="epic-gh-summary-chip">
            Issue {summary.issueOpenCount} open / {summary.issueCount}件
          </span>
          <span className="epic-gh-summary-chip">
            PR {summary.prOpenCount} open · {summary.prMergedCount} merged
          </span>
        </div>
      </header>

      {expanded && (
        <div className="epic-linked-gh-table-wrap">
          {activeEpic.items.length === 0 ? (
            <div className="epic-linked-gh-empty">この Epic にセッションがありません</div>
          ) : (
            <table className="epic-linked-gh-table">
              <thead>
                <tr>
                  <th>セッション</th>
                  <th>Issue</th>
                  <th>PR・CI・レビュー</th>
                </tr>
              </thead>
              <tbody>
                {activeEpic.items.map((item) => (
                  <tr key={item.id}>
                    <td>
                      <button
                        type="button"
                        className="epic-gh-session-btn"
                        onClick={() => {
                          setSelectedSubItemId(item.id);
                          setCenterMode("focus_card");
                        }}
                      >
                        <span className="epic-gh-session-title">{item.title}</span>
                      </button>
                    </td>
                    <td>
                      <IssueCell
                        item={item}
                        onOpenViewer={() => setCenterMode("github_issues")}
                      />
                    </td>
                    <td>
                      <PrCell item={item} changes={activeEpic.changes} />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
    </section>
  );
};
