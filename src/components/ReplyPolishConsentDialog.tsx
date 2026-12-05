import React, { useEffect, useId } from "react";
import { isImeComposingEvent } from "../lib/ime";
import { getModelSpecById } from "../lib/modelCatalog";
import { useDialogFocus } from "../lib/useDialogFocus";
import { IconSparkles } from "./Icons";

export interface ReplyPolishConsentDialogProps {
  open: boolean;
  lightweightModelId: string;
  onAccept: () => void;
  onDecline: () => void;
}

function modelLabel(modelId: string): string {
  const spec = getModelSpecById(modelId);
  return spec.id === modelId ? spec.label : modelId;
}

/**
 * Asked once, when the first session starts: polishing sends reply text to the
 * lightweight model's provider, which a user running a local model may not expect.
 * Closing the dialog counts as "no"; settings can turn it on later.
 */
export const ReplyPolishConsentDialog: React.FC<ReplyPolishConsentDialogProps> = ({
  open,
  lightweightModelId,
  onAccept,
  onDecline,
}) => {
  const titleId = useId();
  useDialogFocus(open, ".reply-polish-consent");

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposingEvent(e) || e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      onDecline();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, onDecline]);

  if (!open) return null;

  return (
    <div className="modal-backdrop chiasma-confirm-backdrop" onClick={onDecline}>
      <div
        className="chiasma-confirm-dialog reply-polish-consent"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="chiasma-confirm-header" id={titleId}>
          <IconSparkles />
          <span>応答を読みやすく整えますか</span>
        </div>
        <div className="reply-polish-consent-body">
          <p className="chiasma-confirm-body">
            指定と違う言語の応答や読みにくい応答を、{modelLabel(lightweightModelId)} で翻訳・書き直しして表示します。そのため、応答の本文がモデルの提供元に送られます。
          </p>
          <p className="chiasma-confirm-body">
            エージェントには原文がそのまま渡ります。設定の「応答の表示」から、いつでもオフにできます。
          </p>
        </div>
        <div className="chiasma-confirm-actions">
          <button type="button" className="btn-secondary-sm" onClick={onDecline} style={{ outline: "none" }}>
            使わない
          </button>
          <button type="button" className="btn-primary-sm" onClick={onAccept} style={{ outline: "none" }}>
            使う
          </button>
        </div>
      </div>
    </div>
  );
};
