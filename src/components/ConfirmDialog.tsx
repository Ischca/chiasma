import React, { useEffect, useId } from "react";
import { isImeComposingEvent } from "../lib/ime";
import { useDialogFocus } from "../lib/useDialogFocus";
import { IconAlertTriangle } from "./Icons";

export interface ConfirmDialogProps {
  open: boolean;
  title: string;
  message: string;
  /** 本文の下に箇条書きで出す補足。 */
  details?: readonly string[] | undefined;
  confirmLabel?: string | undefined;
  cancelLabel?: string | undefined;
  destructive?: boolean | undefined;
  onConfirm: () => void;
  onCancel: () => void;
}

export const ConfirmDialog: React.FC<ConfirmDialogProps> = ({
  open,
  title,
  message,
  details,
  confirmLabel = "実行する",
  cancelLabel = "キャンセル",
  destructive = false,
  onConfirm,
  onCancel,
}) => {
  const titleId = useId();
  useDialogFocus(open, ".chiasma-confirm-dialog");

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (isImeComposingEvent(e)) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, onCancel]);

  if (!open) return null;

  return (
    <div className="modal-backdrop chiasma-confirm-backdrop" onClick={onCancel}>
      <div
        className="chiasma-confirm-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="chiasma-confirm-header" id={titleId}>
          <IconAlertTriangle />
          <span>{title}</span>
        </div>
        <p className="chiasma-confirm-body">{message}</p>
        {details && details.length > 0 && (
          <ul className="chiasma-confirm-list">
            {details.map((d) => (
              <li key={d}>{d}</li>
            ))}
          </ul>
        )}
        <div className="chiasma-confirm-actions">
          <button
            type="button"
            className="btn-secondary-sm"
            onClick={onCancel}
            style={{ outline: "none" }}
          >
            {cancelLabel}
          </button>
          <button
            type="button"
            className={destructive ? "btn-danger-sm" : "btn-primary-sm"}
            onClick={onConfirm}
            style={{ outline: "none" }}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
};
