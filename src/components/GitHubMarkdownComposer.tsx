import React from "react";
import { isImeComposingEvent } from "../lib/ime";

export interface GitHubMarkdownComposerProps {
  value: string;
  onChange: (next: string) => void;
  placeholder: string;
  submitLabel: string;
  busy: boolean;
  disabled?: boolean | undefined;
  rows?: number | undefined;
  ariaLabel?: string | undefined;
  onSubmit: () => void;
  onCancel?: (() => void) | undefined;
  leadingControls?: React.ReactNode | undefined;
}

export const GitHubMarkdownComposer: React.FC<GitHubMarkdownComposerProps> = (props) => {
  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (isImeComposingEvent(e)) return;
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      if (!props.busy && !props.disabled) {
        props.onSubmit();
      }
    }
  };

  return (
    <div className="gh-markdown-composer">
      <textarea
        className="gh-markdown-textarea"
        rows={props.rows ?? 4}
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder={props.placeholder}
        aria-label={props.ariaLabel ?? props.placeholder}
        disabled={props.busy}
      />
      <div className="gh-markdown-composer-footer">
        <div className="gh-markdown-composer-leading">{props.leadingControls}</div>
        <div className="gh-markdown-composer-actions">
          <span className="gh-composer-shortcut-hint">⌘Enter で送信</span>
          {props.onCancel && (
            <button
              type="button"
              className="gh-action-btn"
              disabled={props.busy}
              onClick={props.onCancel}
            >
              キャンセル
            </button>
          )}
          <button
            type="button"
            className="gh-action-btn primary"
            disabled={props.busy || props.disabled}
            onClick={props.onSubmit}
          >
            {props.submitLabel}
          </button>
        </div>
      </div>
    </div>
  );
};
