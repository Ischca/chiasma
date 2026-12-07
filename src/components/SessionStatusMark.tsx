import React from "react";
import { resolveToneDotClass, type SessionStatusIndicator } from "../lib/sessionStatusIndicator";
import { IconKey } from "./Icons";

/** 行末の状態表示。色だけに頼らず、認証待ちは鍵、要対応は件数か「!」、完了は輪で形を変える。 */
export const SessionStatusMark = React.memo<{
  indicator: SessionStatusIndicator;
  attentionCount?: number | undefined;
}>(({ indicator, attentionCount }) => {
  const { tone, label } = indicator;
  if (tone === "auth") {
    return (
      <span className="attention-dot auth" title={label} aria-label={label}>
        <IconKey />
      </span>
    );
  }
  if (tone === "attention") {
    return (
      <span className="attention-dot" title={label} aria-label={label}>
        {attentionCount && attentionCount > 0 ? attentionCount : "!"}
      </span>
    );
  }
  if (tone === "running") {
    return <span className="mini-status-dot running" title={label} aria-label={label} role="img" />;
  }
  return (
    <span
      className={`mini-health-dot ${resolveToneDotClass(tone, "needs_decision")}`}
      title={label}
      aria-label={label}
      role="img"
    />
  );
});
