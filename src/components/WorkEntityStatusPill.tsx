import React, { useMemo } from "react";
import type { ChiaActivityState, ChiaStatusResponse } from "../lib/chia";
import type { WorkEntity } from "../lib/workEntity";
import { fromChiaResident } from "../lib/workEntityAdapters/chiaResident";
import { SessionStatusMark } from "./SessionStatusMark";

/** ヘッダーやポップオーバーに出す、文字付きの状態表示。形は行末と同じ `SessionStatusMark` を使う。 */
export const WorkEntityStatusPill = React.memo<{
  entity: WorkEntity;
  testId?: string | undefined;
}>(({ entity, testId }) => {
  const { status } = entity;
  return (
    <span className={`work-entity-status-pill work-entity-status-pill--${status.tone}`} data-testid={testId}>
      <SessionStatusMark indicator={status} attentionCount={status.attentionCount} decorative />
      <span className="work-entity-status-pill-label">{status.label}</span>
    </span>
  );
});

/** Chia 本体の共通エンティティ。行・ヘッダー・ポップオーバーで同じ状態を出すために使う。 */
export function useChiaResidentEntity(
  activity: ChiaActivityState,
  status: ChiaStatusResponse | null
): WorkEntity {
  return useMemo(() => fromChiaResident({ activity, status, operations: null }), [activity, status]);
}
