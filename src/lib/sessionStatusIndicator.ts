import type { SessionIndicatorTone, SessionStatusIndicator } from "../types/kanban";
import type { BoardPlacementResult, EpicAggregateBadge } from "./sessionStatus";

export type { SessionIndicatorTone, SessionStatusIndicator };

export type QuickStatusCategory = "attention" | "running" | "review_or_todo" | "done";

/** 配置結果から行末の状態表示を決める。label は既存のバッジ文言をそのまま使う。 */
export function resolveSessionStatusIndicator(
  placement: BoardPlacementResult
): SessionStatusIndicator {
  const { lane, badge } = placement;
  const label = badge.badgeText;
  if (lane === "done" || badge.health === "merged_unreleased") return { tone: "done", label };
  if (badge.stopReason === "auth_required") return { tone: "auth", label };
  if (lane === "attention" || badge.isAttention) return { tone: "attention", label };
  if (badge.isRunning) return { tone: "running", label };
  if (badge.badgeClass === "badge-idle") return { tone: "idle", label };
  return { tone: "review", label };
}

export type StatusDotClass =
  | "todo"
  | "running_in_worktree"
  | "ready_for_review"
  | "merged_unreleased"
  | "auth_required";

/**
 * `mini-health-dot` の色クラスを tone から決める唯一の規則。サイドバーとボードで共有する。
 * 要対応は理由ごとに色が違う（amber / 赤）ため、呼び出し側が `attentionClass` で渡す。
 */
export function resolveToneDotClass<T extends string>(
  tone: SessionIndicatorTone,
  attentionClass: T
): StatusDotClass | T {
  switch (tone) {
    case "attention":
      return attentionClass;
    case "auth":
      return "auth_required";
    case "running":
      return "running_in_worktree";
    case "review":
      return "ready_for_review";
    case "done":
      return "merged_unreleased";
    case "idle":
    case "interrupted":
      return "todo";
  }
}

/** Epic の集計バッジから行末の状態表示を決める。 */
export function resolveEpicStatusIndicator(badge: EpicAggregateBadge): SessionStatusIndicator {
  const label = badge.badgeText;
  switch (badge.badgeClass) {
    case "badge-draft_conflict":
    case "badge-needs_decision":
      return { tone: "attention", label };
    case "badge-running_in_worktree":
      return { tone: "running", label };
    case "badge-merged_unreleased":
      return { tone: "done", label };
    case "badge-ready_for_review":
      return { tone: "review", label };
    default:
      return { tone: "idle", label };
  }
}

/** 単発セッションの「ステータスでグループ化」「表示」フィルタ用の分類。Epic 側の分類と同じ 4 区分。 */
export function resolveQuickStatusCategory(placement: BoardPlacementResult): QuickStatusCategory {
  const { tone } = resolveSessionStatusIndicator(placement);
  if (tone === "done") return "done";
  if (tone === "attention" || tone === "auth") return "attention";
  if (tone === "running") return "running";
  return "review_or_todo";
}

export interface DigestStatusBadge {
  badgeClass: string;
  badgeText: string;
  cardClass: string;
}

/**
 * サマリーカードのバッジと枠色を配置判定のバッジから決める。
 * 進行中レーンでは配置判定がバッジを差し替えるため、必ず配置結果から取る。
 */
export function resolveDigestStatusBadge(placement: BoardPlacementResult): DigestStatusBadge {
  const { badgeClass, badgeText } = placement.badge;
  return { badgeClass, badgeText, cardClass: badgeClass.replace(/^badge-/, "digest-") };
}
