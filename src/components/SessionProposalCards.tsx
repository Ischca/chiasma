import React, { useState } from "react";
import type { SessionProposal } from "../types/kanban";
import type { SessionProposalHandlers } from "../hooks/useSessionProposals";
import { visibleSessionProposals } from "../lib/sessionProposals";
import { IconArrowRight, IconCheck, IconChevronDown, IconChevronRight, IconClose } from "./Icons";
import { IconSubTree } from "./icons/NavigationIcons";

interface CardProps {
  ownerSessionId: string;
  proposal: SessionProposal;
  handlers: SessionProposalHandlers;
}

function linkLabel(link: SessionProposal["links"][number]): string {
  return link.kind === "pr" ? `PR #${link.number}` : `#${link.number}`;
}

const StartedProposalRow = React.memo<CardProps>(({ proposal, handlers }) => (
  <div className="session-proposal-started" data-testid="session-proposal-started">
    <span className="session-proposal-started-icon" aria-hidden="true">
      <IconCheck />
    </span>
    <span className="session-proposal-started-text">
      「{proposal.title}」を別セッションで開始しました
    </span>
    <button
      type="button"
      className="session-proposal-link-btn"
      onClick={() => handlers.onOpenStarted(proposal)}
    >
      開く
      <IconArrowRight />
    </button>
  </div>
));

const PendingProposalCard = React.memo<CardProps>(({ ownerSessionId, proposal, handlers }) => {
  const [promptOpen, setPromptOpen] = useState(false);
  return (
    <section className="session-proposal-card" data-testid="session-proposal-card" aria-label="別セッションの提案">
      <header className="session-proposal-header">
        <span className="session-proposal-badge">
          <IconSubTree />
          別セッションの提案
          <span className="session-proposal-origin">
            {proposal.origin === "orchestrator" ? "全体レビュー" : "エージェント"}
          </span>
        </span>
        <button
          type="button"
          className="session-proposal-dismiss"
          aria-label="提案を閉じる"
          title="閉じる"
          onClick={() => handlers.onDismiss(ownerSessionId, proposal)}
        >
          <IconClose />
        </button>
      </header>
      <h4 className="session-proposal-title">{proposal.title}</h4>
      {proposal.reason && <p className="session-proposal-reason">{proposal.reason}</p>}
      <div className="session-proposal-meta">
        <span className="session-proposal-chip">
          {proposal.worktreeMode === "current_branch" ? "現在のブランチ" : "新しいWorktree"}
        </span>
        {proposal.links.map((link) => (
          <span key={`${link.kind}-${link.number}`} className="session-proposal-chip" title={link.title || undefined}>
            {linkLabel(link)}
          </span>
        ))}
        <button
          type="button"
          className="session-proposal-toggle"
          aria-expanded={promptOpen}
          onClick={() => setPromptOpen((v) => !v)}
        >
          {promptOpen ? <IconChevronDown /> : <IconChevronRight />}
          最初の指示
        </button>
      </div>
      {promptOpen && <pre className="session-proposal-prompt">{proposal.prompt}</pre>}
      <div className="session-proposal-actions">
        <button
          type="button"
          className="session-proposal-btn primary"
          onClick={() => handlers.onStartSeparately(ownerSessionId, proposal)}
        >
          別セッションで開始
        </button>
        <button
          type="button"
          className="session-proposal-btn secondary"
          onClick={() => handlers.onDoHere(ownerSessionId, proposal)}
        >
          ここでやる
        </button>
      </div>
    </section>
  );
});

export interface SessionProposalCardsProps {
  ownerSessionId: string;
  proposals: readonly SessionProposal[] | undefined;
  handlers: SessionProposalHandlers;
}

/** セッションに届いた別セッションの提案。未対応の提案はカード、開始済みは1行で出す。 */
export const SessionProposalCards = React.memo<SessionProposalCardsProps>(
  ({ ownerSessionId, proposals, handlers }) => {
    const visible = visibleSessionProposals(proposals);
    if (visible.length === 0) return null;
    return (
      <div className="session-proposal-list">
        {visible.map((p) =>
          p.status === "started" ? (
            <StartedProposalRow key={p.id} ownerSessionId={ownerSessionId} proposal={p} handlers={handlers} />
          ) : (
            <PendingProposalCard key={p.id} ownerSessionId={ownerSessionId} proposal={p} handlers={handlers} />
          )
        )}
      </div>
    );
  }
);
