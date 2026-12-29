import React from "react";
import { resolveToneDotClass } from "../lib/sessionStatusIndicator";
import type { WorkEntityTone } from "../lib/workEntity";
import { IconKey, IconPause } from "./Icons";

export interface StatusMarkIndicator {
  tone: WorkEntityTone;
  label: string;
}

/**
 * 行末の状態表示。色だけに頼らず、認証待ちは鍵、要対応は件数か「!」、完了は輪、
 * 一時停止は2本線の輪、未接続は破線の輪で形を変える。セッションと Chia で共有する。
 * `decorative` は文言を隣に出す呼び出し側（`WorkEntityStatusPill`）が読み上げの重複を避けるために使う。
 */
export const SessionStatusMark = React.memo<{
  indicator: StatusMarkIndicator;
  attentionCount?: number | undefined;
  decorative?: boolean | undefined;
}>(({ indicator, attentionCount, decorative }) => {
  const { tone, label } = indicator;
  const a11y = decorative
    ? { "aria-hidden": true }
    : { title: label, "aria-label": label };
  if (tone === "auth") {
    return (
      <span className="attention-dot auth" {...a11y}>
        <IconKey />
      </span>
    );
  }
  if (tone === "attention") {
    return (
      <span className="attention-dot" {...a11y}>
        {attentionCount && attentionCount > 0 ? attentionCount : "!"}
      </span>
    );
  }
  const role = decorative ? undefined : "img";
  if (tone === "running") {
    return <span className="mini-status-dot running" {...a11y} role={role} />;
  }
  if (tone === "paused") {
    return (
      <span className="status-mark-paused" {...a11y} role={role}>
        <IconPause />
      </span>
    );
  }
  if (tone === "offline") {
    return <span className="mini-health-dot offline" {...a11y} role={role} />;
  }
  return (
    <span
      className={`mini-health-dot ${resolveToneDotClass(tone, "needs_decision")}`}
      {...a11y}
      role={role}
    />
  );
});
