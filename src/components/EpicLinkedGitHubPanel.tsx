import React, { useEffect, useMemo, useState } from "react";
import { isImeComposingEvent } from "../lib/ime";
import { summarizeEpicGitHubLinks } from "../lib/githubPullRequests";
import type {
  CenterMode,
  ChangePrItem,
  EpicGroup,
  EpicSubItem,
  LinkedPrInfo,
} from "../types/kanban";
import {
  formatSessionLinkToneLabel,
  issueTone,
  orderLinkedIssues,
  orderLinkedPrs,
  prTone,
} from "../lib/sessionLinkDisplay";
import { resolveLinkedIssues, resolveLinkedPrs } from "../lib/sessionLinks";
import {
  IconBranch,
  IconChevronDown,
  IconExternalIde,
  IconIssue,
} from "./Icons";

export interface EpicLinkedGitHubPanelProps {
  activeEpic: EpicGroup;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  onOpenIssue?: ((issueNumber: number) => void) | undefined;
  onOpenPr?: ((prNumber: number) => void) | undefined;
}

function resolveCiBadge(
  item: EpicSubItem,
  pr: LinkedPrInfo,
  isPrimary: boolean,
  changes: ChangePrItem[]
): { label: string; tone: "passed" | "failed" | "draft" } | null {
  const matched = changes.find(
    (c) => c.prNumber === pr.number || (isPrimary && c.sessionId === item.id)
  );
  if (!matched) return null;
  const label =
    matched.ciStatusLabel ||
    (matched.ciStatus === "failed" ? "CI失敗" : matched.ciStatus === "draft" ? "Draft" : "CI通過");
  return { label, tone: matched.ciStatus };
}

const IssueCell: React.FC<{
  item: EpicSubItem;
  onOpenIssue: (issueNumber: number) => void;
}> = ({ item, onOpenIssue }) => {
  const issues = orderLinkedIssues(resolveLinkedIssues(item));
  if (issues.length === 0) return <span className="epic-gh-unlinked">未紐付け</span>;
  return (
    <div className="epic-gh-cell-list">
      {issues.map((issue, idx) => {
        const tone = issueTone(issue.state);
        return (
          <div className="epic-gh-cell-wrap" key={issue.number}>
            <span className={`epic-gh-pill ${tone}`}>{formatSessionLinkToneLabel(tone)}</span>
            <span className="epic-gh-code">#{issue.number}</span>
            {idx === 0 && issues.length > 1 && <span className="epic-gh-review-tag">主</span>}
            <button
              type="button"
              className="epic-gh-link-btn"
              title="Chiasma の Issue 画面で開く"
              onClick={() => onOpenIssue(issue.number)}
            >
              <IconIssue />
              <span>閲覧</span>
            </button>
            {issue.url && (
              <a
                href={issue.url}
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
      })}
    </div>
  );
};

const PrCell: React.FC<{
  item: EpicSubItem;
  changes: ChangePrItem[];
  onOpenPr: (prNumber: number) => void;
}> = ({ item, changes, onOpenPr }) => {
  const prs = orderLinkedPrs(resolveLinkedPrs(item));
  if (prs.length === 0) return <span className="epic-gh-unlinked">未紐付け</span>;
  return (
    <div className="epic-gh-cell-list">
      {prs.map((pr, idx) => {
        const tone = prTone(pr);
        const ci = resolveCiBadge(item, pr, idx === 0, changes);
        return (
          <div className="epic-gh-cell-wrap" key={pr.number}>
            <span className={`epic-gh-pill ${tone}`}>{formatSessionLinkToneLabel(tone)}</span>
            <span className="epic-gh-code">PR #{pr.number}</span>
            {idx === 0 && prs.length > 1 && <span className="epic-gh-review-tag">主</span>}
            {ci && <span className={`epic-gh-ci-pill ${ci.tone}`}>{ci.label}</span>}
            {pr.reviewDecision && <span className="epic-gh-review-tag">{pr.reviewDecision}</span>}
            <button
              type="button"
              className="epic-gh-link-btn"
              title="Chiasma の PR 画面で開く"
              onClick={() => onOpenPr(pr.number)}
            >
              <IconBranch />
              <span>閲覧</span>
            </button>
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
      })}
    </div>
  );
};

export const EpicLinkedGitHubPanel: React.FC<EpicLinkedGitHubPanelProps> = (props) => {
  const { activeEpic, setSelectedSubItemId, setCenterMode } = props;
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);
  const openIssue = (n: number) => {
    close();
    if (props.onOpenIssue) props.onOpenIssue(n);
    else setCenterMode("github_issues");
  };
  const openPr = (n: number) => {
    close();
    if (props.onOpenPr) props.onOpenPr(n);
    else setCenterMode("github_issues");
  };

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !isImeComposingEvent(e)) setOpen(false);
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [open]);

  const summary = useMemo(() => summarizeEpicGitHubLinks(activeEpic), [activeEpic]);

  return (
    <div className="board-popover-anchor epic-linked-gh-anchor">
      <button
        type="button"
        className={`epic-linked-gh-trigger ${open ? "active" : ""}`}
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        title="PR・Issue の紐付け一覧"
      >
        <span className="epic-gh-summary-chip">
          Issue {summary.issueOpenCount} open / {summary.issueCount}件
        </span>
        <span className="epic-gh-summary-chip">
          PR {summary.prOpenCount} open · {summary.prMergedCount} merged
        </span>
        <IconChevronDown />
      </button>

      {open && (
        <>
          <div className="popover-click-backdrop" onClick={close} />
          <div
            className="codex-filter-popover epic-linked-gh-popover"
            onClick={(e) => e.stopPropagation()}
          >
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
                              close();
                              setSelectedSubItemId(item.id);
                              setCenterMode("focus_card");
                            }}
                          >
                            <span className="epic-gh-session-title">{item.title}</span>
                          </button>
                        </td>
                        <td>
                          <IssueCell item={item} onOpenIssue={openIssue} />
                        </td>
                        <td>
                          <PrCell item={item} changes={activeEpic.changes} onOpenPr={openPr} />
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          </div>
        </>
      )}
    </div>
  );
};
