import React from "react";
import type { LinkedGitHubIssue, LinkedIssueInfo, LinkedPrInfo } from "../types/kanban";
import type { SessionCompletionControls } from "../hooks/useSessionManualCompletion";
import { IconClose, IconEpic } from "./Icons";
import {
  SessionIssueLinkSection,
  SessionPrLinkSection,
  type SessionPrAutopilotProps,
  type SessionPrLinkInput,
} from "./SessionGitHubLinkLists";

export interface SessionGitHubMenuPaneProps {
  repoPath: string;
  worktreeBranch: string;
  linkedIssues: readonly LinkedIssueInfo[];
  linkedPrs: readonly LinkedPrInfo[];
  prAutopilot?: SessionPrAutopilotProps | undefined;
  activeEpic?: { id: string; name: string } | undefined;
  completion?: SessionCompletionControls | null | undefined;
  onClose: () => void;
  onLinkIssue: (issue: LinkedGitHubIssue) => void;
  onUnlinkIssue: (issueNumber: number) => void;
  onLinkPr: (pr: SessionPrLinkInput) => void;
  onUnlinkPr: (prNumber: number) => void;
  onOpenIssueInView: (issueNumber: number) => void;
  onOpenPrInView: (prNumber: number) => void;
  onNavigateToEpic?: ((epicId: string) => void) | undefined;
}

const SessionCompletionSection: React.FC<{ completion: SessionCompletionControls }> = ({
  completion,
}) => {
  if (!completion.isManuallyCompleted && !completion.waitsForPrMerge && !completion.canComplete) {
    return null;
  }
  return (
    <section className="session-gh-menu-section">
      <div className="session-gh-menu-section-head">
        <span className="session-gh-menu-section-title">
          <span>状態</span>
        </span>
      </div>
      {completion.isManuallyCompleted ? (
        <div className="session-gh-menu-actions">
          <button type="button" className="session-gh-menu-btn" onClick={completion.onUndo}>
            完了を取り消す
          </button>
        </div>
      ) : completion.waitsForPrMerge ? (
        <div className="session-gh-menu-empty-row">
          <span className="gh-issue-meta-muted">PR がマージされると自動で完了になります</span>
        </div>
      ) : (
        <div className="session-gh-menu-actions">
          <button type="button" className="session-gh-menu-btn" onClick={completion.onComplete}>
            完了にする
          </button>
        </div>
      )}
    </section>
  );
};

export const SessionGitHubMenuPane: React.FC<SessionGitHubMenuPaneProps> = (props) => (
  <aside className="session-github-menu-pane" aria-label="セッションGitHub連携メニュー">
    <div className="session-gh-menu-header">
      <span className="session-gh-menu-title">GitHub連携・所属</span>
      <button
        type="button"
        className="header-ghost-icon-btn"
        onClick={props.onClose}
        title="メニューを閉じる"
        aria-label="メニューを閉じる"
      >
        <IconClose />
      </button>
    </div>

    <div className="session-gh-menu-body">
      {props.completion && <SessionCompletionSection completion={props.completion} />}

      <SessionIssueLinkSection
        repoPath={props.repoPath}
        linkedIssues={props.linkedIssues}
        onLinkIssue={props.onLinkIssue}
        onUnlinkIssue={props.onUnlinkIssue}
        onOpenIssueInView={props.onOpenIssueInView}
      />

      <SessionPrLinkSection
        repoPath={props.repoPath}
        worktreeBranch={props.worktreeBranch}
        linkedPrs={props.linkedPrs}
        autopilot={props.prAutopilot}
        onLinkPr={props.onLinkPr}
        onUnlinkPr={props.onUnlinkPr}
        onOpenPrInView={props.onOpenPrInView}
      />

      <section className="session-gh-menu-section">
        <div className="session-gh-menu-section-head">
          <span className="session-gh-menu-section-title">
            <IconEpic />
            <span>所属 Epic</span>
          </span>
        </div>
        {props.activeEpic ? (
          <div className="session-gh-menu-card">
            <div className="session-gh-menu-item-title">{props.activeEpic.name}</div>
            {props.onNavigateToEpic && (
              <div className="session-gh-menu-actions">
                <button
                  type="button"
                  className="session-gh-menu-btn"
                  onClick={() => {
                    if (props.activeEpic) props.onNavigateToEpic?.(props.activeEpic.id);
                  }}
                >
                  Epicボードへ移動
                </button>
              </div>
            )}
          </div>
        ) : (
          <div className="session-gh-menu-empty-row">
            <span className="gh-issue-meta-muted">単発セッション（Epic未所属）</span>
          </div>
        )}
      </section>
    </div>
  </aside>
);
