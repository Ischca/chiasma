import type {
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
  SessionStatusIndicator,
} from "../types/kanban";
import { resolveEpicAggregateBadge, resolveQuickSessionPlacement, resolveSubItemPlacement } from "./sessionStatus";
import { resolveEpicStatusIndicator, resolveSessionStatusIndicator } from "./sessionStatusIndicator";

/** アーカイブすると実行中のセッションは止まるので、自走中のままにせず「中断」と表示する。 */
function markInterrupted(indicator: SessionStatusIndicator): SessionStatusIndicator {
  return indicator.tone === "running" ? { tone: "interrupted", label: "中断" } : indicator;
}

export function buildQuickFinalStatus(qs: QuickStandaloneSession): SessionStatusIndicator {
  return markInterrupted(resolveSessionStatusIndicator(resolveQuickSessionPlacement(qs)));
}

export function buildSubItemFinalStatus(sub: EpicSubItem): SessionStatusIndicator {
  return markInterrupted(resolveSessionStatusIndicator(resolveSubItemPlacement(sub)));
}

export function buildEpicFinalStatus(epic: EpicGroup): SessionStatusIndicator {
  return markInterrupted(resolveEpicStatusIndicator(resolveEpicAggregateBadge(epic)));
}

/** カプセルに表示する最終状態。記録がなければ original* から求め、どちらもなければ出さない。 */
export function resolveCapsuleFinalStatus(
  cap: CompressedSessionCapsuleItem
): SessionStatusIndicator | null {
  if (cap.finalStatus) return cap.finalStatus;
  if (cap.originalQuickSession) return buildQuickFinalStatus(cap.originalQuickSession);
  if (cap.originalSubItem) return buildSubItemFinalStatus(cap.originalSubItem);
  if (cap.originalEpic) return buildEpicFinalStatus(cap.originalEpic);
  return null;
}
