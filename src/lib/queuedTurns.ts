import type { AgentKind, SessionLogEntry } from "../types/kanban";

export interface QueuedTurnDispatchPlan {
  mode: "steer_live" | "interrupt_and_run" | "run_immediately";
  interruptRunningTurn: boolean;
}

/**
 * 指定プロバイダが実行中プロセスへのライブ stdin 割り込み送信（steer）に対応しているかを返す。
 * 現行の Chiasma では claude_code / codex / antigravity ともワンショット起動
 * （keep_stdin_open = false）のため false を返し、全プロバイダで中断→即時開始に統一する。
 */
export function supportsLiveSteer(_agent: AgentKind): boolean {
  return false;
}

/**
 * 「すぐに送信」押下時に、実行中ターンの中断が必要か即時送信できるかを判定する。
 */
export function planImmediateQueuedTurnSend(params: {
  agent: AgentKind;
  isRunning: boolean;
  hasActiveManagedRun: boolean;
  hasDirectTurnInFlight: boolean;
  hasActivePoller: boolean;
}): QueuedTurnDispatchPlan {
  const active =
    params.isRunning ||
    params.hasActiveManagedRun ||
    params.hasDirectTurnInFlight ||
    params.hasActivePoller;
  if (!active) {
    return { mode: "run_immediately", interruptRunningTurn: false };
  }
  if (supportsLiveSteer(params.agent)) {
    return { mode: "steer_live", interruptRunningTurn: false };
  }
  return { mode: "interrupt_and_run", interruptRunningTurn: true };
}

/**
 * セッションログから次に自動排出すべき先頭の送信待ちエントリを取得する。
 */
export function findNextQueuedTurnEntry(
  logs: SessionLogEntry[] | undefined
): SessionLogEntry | undefined {
  return logs?.find((entry) => Boolean(entry.queuedTurn));
}

/**
 * 即時送信対象（targetTurnId）の `queuedTurn` を解除し、残りの送信待ちメッセージの順序を保持する。
 * `interruptedRunningTurn` が true の場合、後続キューが停止済みオーケストレータを待たないよう
 * `afterOrchestrator` をクリアし、停止直前に開始済みだった `lastStartedRequest` も解除する。
 */
export function dequeueTargetTurnForImmediateSend(
  logs: SessionLogEntry[] | undefined,
  targetTurnId: string,
  options?: {
    interruptedRunningTurn?: boolean | undefined;
    lastStartedRequest?: string | undefined;
  }
): SessionLogEntry[] {
  const interrupted = options?.interruptedRunningTurn === true;
  const lastStarted = options?.lastStartedRequest;
  return (logs ?? []).map((entry) => {
    if (!entry.queuedTurn) return entry;
    if (entry.id === targetTurnId) {
      return { ...entry, queuedTurn: undefined };
    }
    if (
      lastStarted &&
      (lastStarted === entry.id || lastStarted === `${entry.id}-fresh`)
    ) {
      return { ...entry, queuedTurn: undefined };
    }
    if (interrupted && entry.queuedTurn.afterOrchestrator) {
      return {
        ...entry,
        queuedTurn: { ...entry.queuedTurn, afterOrchestrator: undefined },
      };
    }
    return entry;
  });
}
