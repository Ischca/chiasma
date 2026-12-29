import type { ChiaActivityState, ChiaLlmErrorInfo, ChiaStatusResponse } from "./chia";

const CHIA_STATUS_LABELS: Record<string, string> = {
  executed: "実行済み",
  failed: "失敗",
  rejected: "却下",
  invalidated: "無効化",
  pending: "承認待ち",
  skipped: "見送り",
  patrol: "巡回",
  paused: "一時停止",
  resumed: "再開",
  proposed: "提案中",
  started: "着手済み",
  dismissed: "見送り",
  running: "実行中",
  queued: "待機中",
  completed: "完了",
  done: "完了",
  cancelled: "中断",
};

export function formatChiaOutcomeLabel(raw: string): string {
  return CHIA_STATUS_LABELS[raw] ?? raw;
}

function joinProjectAndSession(
  projectLabel: string | undefined,
  sessionLabel: string | undefined
): string {
  if (projectLabel && sessionLabel) return `${projectLabel} / ${sessionLabel}`;
  return projectLabel ?? sessionLabel ?? "";
}

export function formatChiaTargetLabel(chiaActivity: ChiaActivityState): string {
  const projectLabel = chiaActivity.targetProjectName ?? chiaActivity.targetProjectId;
  const sessionLabel = chiaActivity.targetTitle ?? chiaActivity.targetSessionId;
  return joinProjectAndSession(projectLabel, sessionLabel);
}

/** 一時停止中・未設定のときは古い LLM エラーを出さない。 */
export function resolveVisibleChiaLlmError(
  chiaActivity: ChiaActivityState,
  chiaStatus: ChiaStatusResponse | null
): ChiaLlmErrorInfo | undefined {
  const pausedOrDisabled = chiaActivity.phase === "paused" || chiaActivity.phase === "disabled";
  return pausedOrDisabled ? undefined : (chiaActivity.llmError ?? chiaStatus?.llmError);
}
