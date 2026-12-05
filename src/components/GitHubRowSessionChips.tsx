import React from "react";
import { isImeComposingEvent } from "../lib/ime";
import {
  formatSessionRefLabel,
  summarizeSessionRefs,
  type LinkedSessionRef,
} from "../lib/sessionLinkDisplay";

export interface SessionNavigationHandlers {
  onNavigateToEpicItem: (epicId: string, itemId: string) => void;
  onNavigateToQuickSession: (quickId: string) => void;
}

export function navigateToLinkedSession(
  ref: LinkedSessionRef,
  handlers: SessionNavigationHandlers
): void {
  if (ref.target.kind === "quick") handlers.onNavigateToQuickSession(ref.target.quickId);
  else handlers.onNavigateToEpicItem(ref.target.epicId, ref.target.itemId);
}

/**
 * Issue / PR 一覧の各行に出す「紐付いているセッション」。Epic の子セッションと単発セッションは区別しない。
 * 行全体が button のため、入れ子の button を避けて role="button" の span にしている。
 */
export const GitHubRowSessionChips: React.FC<
  { sessions: readonly LinkedSessionRef[] | undefined; max?: number } & SessionNavigationHandlers
> = ({ sessions, max = 2, onNavigateToEpicItem, onNavigateToQuickSession }) => {
  if (!sessions || sessions.length === 0) return null;
  const { shown, overflow } = summarizeSessionRefs(sessions, max);
  const go = (ref: LinkedSessionRef) =>
    navigateToLinkedSession(ref, { onNavigateToEpicItem, onNavigateToQuickSession });
  return (
    <div className="gh-row-session-chips" data-testid="gh-row-session-chips">
      {shown.map((ref) => {
        const label = formatSessionRefLabel(ref);
        const key = ref.target.kind === "quick" ? ref.target.quickId : ref.target.itemId;
        return (
          <span
            key={key}
            role="button"
            tabIndex={0}
            className="gh-row-session-chip"
            title={`セッション「${label}」へ移動`}
            onClick={(e) => {
              e.stopPropagation();
              go(ref);
            }}
            onKeyDown={(e) => {
              if (isImeComposingEvent(e)) return;
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                e.stopPropagation();
                go(ref);
              }
            }}
          >
            {ref.title}
          </span>
        );
      })}
      {overflow > 0 && (
        <span className="gh-row-session-chip more" title={`ほか ${overflow} 件のセッション`}>
          +{overflow}
        </span>
      )}
    </div>
  );
};
