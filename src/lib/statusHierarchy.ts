export interface HierarchicalStatusInput {
  sessionName: string;
  sessionStatusLabel: string;
  stepName?: string | undefined;
  stepStatusLabel?: string | undefined;
  reason?: string | undefined;
  nextAction?: string | undefined;
}

export interface HierarchicalStatusLines {
  sessionLine: string;
  stepLine?: string | undefined;
  reasonLine?: string | undefined;
  nextActionLine?: string | undefined;
}

/**
 * セッション全体と個別工程の状態を対象名つきで階層化し、
 * 理由と次の行動を並べて返す。
 */
export function formatHierarchicalStatus(
  input: HierarchicalStatusInput
): HierarchicalStatusLines {
  const sessionTarget = input.sessionName.trim() || "現在のセッション";
  const sessionLine = `セッション「${sessionTarget}」: ${input.sessionStatusLabel}`;
  const stepName = input.stepName?.trim();
  const stepStatus = input.stepStatusLabel?.trim();
  const stepLine =
    stepName && stepStatus
      ? `工程「${stepName}」: ${stepStatus}`
      : stepStatus
        ? `工程: ${stepStatus}`
        : undefined;
  const reason = input.reason?.trim();
  const nextAction = input.nextAction?.trim();

  return {
    sessionLine,
    stepLine,
    reasonLine: reason ? `理由: ${reason}` : undefined,
    nextActionLine: nextAction ? `次の行動: ${nextAction}` : undefined,
  };
}
