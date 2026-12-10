import React from "react";
import type { LinkedGitHubIssue, LinkedIssueInfo, LinkedPrInfo } from "../types/kanban";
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
  onClose: () => void;
  onLinkIssue: (issue: LinkedGitHubIssue) => void;
  onUnlinkIssue: (issueNumber: number) => void;
  onLinkPr: (pr: SessionPrLinkInput) => void;
  onUnlinkPr: (prNumber: number) => void;
  onOpenIssueInView: (issueNumber: number) => void;
  onOpenPrInView: (prNumber: number) => void;
  onNavigateToEpic?: ((epicId: string) => void) | undefined;
}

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
