import React from "react";
import type { ReplyPolishView } from "../hooks/useReplyPolish";
import { getModelSpecById } from "../lib/modelCatalog";

function modelLabel(modelId: string | undefined): string {
  if (!modelId) return "軽量モデル";
  const spec = getModelSpecById(modelId);
  return spec.id === modelId ? spec.label : modelId;
}

function polishedLabel(view: ReplyPolishView): string {
  if (view.showingOriginal) return "原文";
  return view.mode === "translate" ? "翻訳済み" : "書き直し済み";
}

/** Quiet status line for a reply's display copy: what changed, by which model, and a way back to the original. */
export const ReplyPolishBadge: React.FC<{ view: ReplyPolishView }> = ({ view }) => {
  switch (view.state) {
    case "plain":
      return null;
    case "pending":
      return (
        <span className="reply-polish-meta" aria-live="polite">
          <span className="reply-polish-dot" aria-hidden="true" />
          <span className="reply-polish-label">整えています</span>
        </span>
      );
    case "available":
      return (
        <span className="reply-polish-meta">
          <button type="button" className="reply-polish-action" onClick={view.enhance}>
            読みやすく整える
          </button>
        </span>
      );
    case "failed":
      return (
        <span className="reply-polish-meta">
          <span className="reply-polish-label" title={view.reason}>
            整えられませんでした
          </span>
          <button type="button" className="reply-polish-action" onClick={view.enhance}>
            再試行
          </button>
        </span>
      );
    case "polished":
      return (
        <span className="reply-polish-meta">
          <span className="reply-polish-label" title={`${modelLabel(view.model)} で整えた表示です。エージェントには原文が渡ります。`}>
            {polishedLabel(view)} · {modelLabel(view.model)}
          </span>
          <button type="button" className="reply-polish-action" onClick={view.toggleOriginal} aria-pressed={view.showingOriginal}>
            {view.showingOriginal ? "整えた文を表示" : "原文を表示"}
          </button>
        </span>
      );
  }
};
