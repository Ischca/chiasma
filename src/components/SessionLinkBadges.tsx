import React from "react";
import {
  summarizeSessionLinkBadges,
  type SessionLinkBadge,
} from "../lib/sessionLinkDisplay";
import type { SessionLinkFields } from "../lib/sessionLinks";
import { IconBranch, IconIssue } from "./Icons";

export interface SessionLinkOpenHandlers {
  onOpenIssue?: ((issueNumber: number) => void) | undefined;
  onOpenPr?: ((prNumber: number) => void) | undefined;
}

export interface SessionLinkBadgesProps extends SessionLinkOpenHandlers {
  session: SessionLinkFields;
  /** 表示する最大件数。超えた分は「+N」にまとめる。 */
  max: number;
  /** 左の一覧向け。アイコンを省いて幅を抑える。 */
  compact?: boolean;
  className?: string;
}

/**
 * セッションに紐付いた Issue / PR の小さなバッジ。Epic の子セッションと単発セッションで共通。
 * 押すと Chiasma の Issue 画面・PR 画面で開く。
 */
export const SessionLinkBadges: React.FC<SessionLinkBadgesProps> = ({
  session,
  max,
  compact,
  className,
  onOpenIssue,
  onOpenPr,
}) => {
  const { shown, overflow, total } = summarizeSessionLinkBadges(session, max);
  if (total === 0) return null;
  const open = (b: SessionLinkBadge) => (e: React.MouseEvent) => {
    e.stopPropagation();
    if (b.kind === "issue") onOpenIssue?.(b.number);
    else onOpenPr?.(b.number);
  };
  return (
    <span
      className={`session-link-badges ${compact ? "compact" : ""} ${className ?? ""}`} 
      data-testid="session-link-badges"
    >
      {shown.map((b) => (
        <button
          key={`${b.kind}-${b.number}`}
          type="button"
          className={`session-link-badge ${b.kind} ${b.tone} ${b.primary ? "primary" : ""}`}
          title={`${b.title} を Chiasma で開く`}
          onClick={open(b)}
          onDoubleClick={(e) => e.stopPropagation()}
        >
          {b.kind === "issue" ? <IconIssue /> : <IconBranch />}
          <span>{b.kind === "issue" ? `#${b.number}` : `PR${b.number}`}</span>
        </button>
      ))}
      {overflow > 0 && (
        <span className="session-link-badge more" title={`ほか ${overflow} 件の紐付け`}>
          +{overflow}
        </span>
      )}
    </span>
  );
};
