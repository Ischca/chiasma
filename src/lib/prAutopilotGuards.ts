/**
 * PR 自動対応の「このセッションは自動対応中か」を判定する小さな述語。
 * Self-Heal・要対応キュー・監視フックが同じ定義を使うため、型以外に依存しない葉モジュールにしてある
 * （sessionSupervisor / prAutopilot と循環させない）。
 */
import type { EpicSubItem, PrAutopilotMode, QuickStandaloneSession } from "../types/kanban";
import { pickPrimaryPr, resolveLinkedPrs, isPrStateClosed, isPrStateMerged } from "./sessionLinks";

type AutopilotSession = EpicSubItem | QuickStandaloneSession;

export function getPrAutopilotMode(session: Pick<AutopilotSession, "prAutopilot">): PrAutopilotMode {
  return session.prAutopilot?.mode ?? "off";
}

/** モードが off 以外。Self-Heal の対象から外す条件。 */
export function isPrAutopilotEngaged(session: Pick<AutopilotSession, "prAutopilot">): boolean {
  return getPrAutopilotMode(session) !== "off";
}

/** 紐付いた PR のうち、監視の対象にする OPEN の PR 番号。 */
export function getWatchedOpenPrNumber(session: AutopilotSession): number | undefined {
  const pr = pickPrimaryPr(resolveLinkedPrs(session));
  if (!pr || isPrStateMerged(pr.state) || isPrStateClosed(pr.state)) return undefined;
  return pr.number;
}

/**
 * 実際に修正・push・マージまで動けるモード。
 * current_branch のセッションはユーザーのチェックアウトを直接動かすため監視だけにする。
 * worktree のパスがなければ fetch / push ができないので、同じく監視だけにする。
 */
export function resolvePrAutopilotEffectiveMode(session: AutopilotSession): PrAutopilotMode {
  const mode = getPrAutopilotMode(session);
  if (mode === "off" || mode === "watch") return mode;
  if (session.worktreeMode === "current_branch") return "watch";
  if (!session.worktreePath) return "watch";
  return mode;
}

/** 自動修正が実際に働く状態か。 */
export function isPrAutopilotAutoFixing(session: AutopilotSession): boolean {
  const mode = resolvePrAutopilotEffectiveMode(session);
  return (mode === "auto_fix" || mode === "auto_fix_merge") && getWatchedOpenPrNumber(session) !== undefined;
}

/** エスカレーション理由。エスカレーションしていなければ undefined。 */
export function getPrAutopilotEscalationReason(session: AutopilotSession): string | undefined {
  if (!isPrAutopilotAutoFixing(session)) return undefined;
  return session.prAutopilot?.state.escalation?.reason;
}

/**
 * CI 失敗・コンフリクトを要対応に出さず、自動対応に任せている間は true。
 * エスカレーション済みなら false（理由を付けて人に回す）。
 */
export function shouldHoldCiConflictAttention(session: AutopilotSession): boolean {
  return isPrAutopilotAutoFixing(session) && session.prAutopilot?.state.escalation === undefined;
}
