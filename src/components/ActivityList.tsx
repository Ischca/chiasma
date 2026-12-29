import React from "react";
import { formatEpochShort } from "../lib/epochFormat";
import type { ActivityItem } from "../lib/workEntity";

/**
 * 活動（巡回・判断・操作の実行や却下）の時系列。会話とは別の一覧として描く（設計書 2.4節）。
 * 並び順はアダプタ（`toActivityItems`）が決め、この部品は並べ替えない。
 */
export const ActivityList = React.memo<{
  items: readonly ActivityItem[];
  emptyText: string;
  testId?: string | undefined;
  emptyTestId?: string | undefined;
}>(({ items, emptyText, testId, emptyTestId }) => {
  if (items.length === 0) {
    return (
      <div className="chia-empty-state" data-testid={emptyTestId}>
        {emptyText}
      </div>
    );
  }
  return (
    <div className="activity-list" data-testid={testId}>
      {items.map((item) => (
        <div key={item.id} className="activity-row" data-category={item.category}>
          <span className="activity-time">{formatEpochShort(item.lastTimestampEpoch ?? item.timestampEpoch)}</span>
          {/* 操作の記録だけは結果ごとに色を分ける（既存の活動パネルと同じ）。 */}
          <span className={item.category === "operation" ? `chia-badge chia-badge--${item.outcome}` : "chia-badge"}>
            {item.outcomeLabel}
          </span>
          <div className="activity-body">
            <div className="activity-summary">
              {item.projectName ? `${item.projectName} · ` : ""}
              {item.summary}
              {item.count && item.count > 1 ? ` (×${item.count})` : ""}
            </div>
            {item.reason && <div className="activity-reason">理由: {item.reason}</div>}
          </div>
        </div>
      ))}
    </div>
  );
});
