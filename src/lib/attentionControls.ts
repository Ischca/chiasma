export type AttentionControlActionId =
  | "resident_pause"
  | "auto_resume_toggle"
  | "auto_resume_pause";

export interface AttentionControlMeta {
  id: AttentionControlActionId;
  buttonLabel: string;
  target: string;
  currentState: string;
  impact: string;
  targetCount: number;
  requiresConfirm: boolean;
  confirmPrompt: string;
}

export interface BuildAttentionControlsInput {
  queueCount: number;
  activeBotCount: number;
  residentActive: boolean;
  residentPaused: boolean;
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
}

/**
 * 要対応キューの停止・再開操作について、対象・現在状態・影響・件数を統一的に組み立てる。
 */
export function buildAttentionControlsMeta(
  input: BuildAttentionControlsInput
): AttentionControlMeta[] {
  const controls: AttentionControlMeta[] = [];

  if (input.residentActive) {
    const stopping = !input.residentPaused;
    const totalTargets = input.activeBotCount + input.queueCount;
    controls.push({
      id: "resident_pause",
      buttonLabel: input.residentPaused ? "常駐Botを再開" : "常駐Botを停止",
      target: `Chia 常駐監視（稼働Bot ${input.activeBotCount}件）`,
      currentState: input.residentPaused ? "停止中" : "稼働中",
      impact: stopping
        ? "停止すると自動巡回と新規Bot起動を止めます"
        : "再開すると自動巡回と派生Bot起動を再開します",
      targetCount: totalTargets,
      requiresConfirm: stopping,
      confirmPrompt: `常駐監視と稼働Bot（対象 ${totalTargets}件）を停止します。自動巡回と新規Bot起動が止まります。`,
    });
  }

  const disablingAutoResume = input.autoResumeEnabled;
  controls.push({
    id: "auto_resume_toggle",
    buttonLabel: `自動再開: ${input.autoResumeEnabled ? "ON" : "OFF"}`,
    target: `要対応セッション（${input.queueCount}件）`,
    currentState: input.autoResumeEnabled ? "ON" : "OFF",
    impact: disablingAutoResume
      ? "OFFにすると待機中セッションの自動再開を行いません"
      : "ONにすると上限内で停止セッションを自動再開します",
    targetCount: input.queueCount,
    requiresConfirm: disablingAutoResume,
    confirmPrompt: `自動再開を OFF にします（要対応 ${input.queueCount}件）。今後は停止セッションを自動で再開しません。`,
  });

  if (input.autoResumeEnabled) {
    const pausingAll = !input.autoResumePaused;
    controls.push({
      id: "auto_resume_pause",
      buttonLabel: input.autoResumePaused ? "自動再開を再開" : "全自動再開を停止",
      target: `自動再開待ち（${input.queueCount}件）`,
      currentState: input.autoResumePaused ? "全停止中" : "自動再開中",
      impact: pausingAll
        ? "停止すると全セッションの自動再開を一時保留します"
        : "再開すると保留中の自動再開を解除します",
      targetCount: input.queueCount,
      requiresConfirm: pausingAll,
      confirmPrompt: `全セッションの自動再開を一時停止します（対象 ${input.queueCount}件）。手動で再開するまで自動再開されません。`,
    });
  }

  return controls;
}
