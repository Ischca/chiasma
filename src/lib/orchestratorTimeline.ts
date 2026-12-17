import type { OrchestratorRun } from "../components/OrchestratorPanel";

type OrchestratorSubmission = NonNullable<OrchestratorRun["submissions"]>[number];

/** Session log id under which App stores the orchestrator's immediate reply to a submission. */
export function orchestratorReplyLogId(submissionId: string): string {
  return `${submissionId}-reply`;
}

/**
 * The reply is rendered from the session log when App saved it there; the run's submission
 * is only the fallback, so the same reply never appears twice in one turn.
 */
export function shouldRenderSubmissionReply(
  submission: OrchestratorSubmission,
  activityAfterIds: ReadonlySet<string>,
  logIds: ReadonlySet<string>
): boolean {
  if (!submission.reply.trim()) return false;
  if (!submission.question && activityAfterIds.has(submission.id)) return false;
  return !logIds.has(orchestratorReplyLogId(submission.id));
}

/**
 * When a follow-up instruction resumed the run but the next launch failed before any activity
 * started, the stop reason belongs at the end of that follow-up turn instead of the original one.
 */
export function stopReasonTurnId(
  run: Pick<OrchestratorRun, "status" | "paused_status" | "last_error" | "resume_requires_answer" | "submissions" | "trigger_log_id">,
  activityAfterIds: ReadonlySet<string>,
  visibleTurnIds: ReadonlySet<string>
): string | undefined {
  const waiting = run.status === "needs_input" || (run.status === "paused" && run.paused_status === "needs_input");
  if (!waiting || !run.last_error.trim() || run.resume_requires_answer) return undefined;
  const latest = run.submissions?.filter((submission) => !submission.question).at(-1);
  if (!latest || latest.id === run.trigger_log_id || !visibleTurnIds.has(latest.id)) return undefined;
  return activityAfterIds.has(latest.id) ? undefined : latest.id;
}

type AnswerState = Pick<OrchestratorRun, "status" | "paused_status" | "resume_requires_answer">;

/** The run is stopped on a decision only the user can make, so resuming needs an answer. */
export function runAwaitsAnswer(run: AnswerState): boolean {
  const waiting = run.status === "needs_input" || (run.status === "paused" && run.paused_status === "needs_input");
  return run.resume_requires_answer ?? waiting;
}

/**
 * The visible turn whose rows come last among the run's rows. The pending question goes there,
 * right after the plan or review summary that points to it; the run card stays at the anchor turn,
 * which a long run or a follow-up instruction pushes far above.
 */
export function latestRunTurnId(
  turnIdsWithRows: Iterable<string>,
  visibleTurnOrder: readonly string[],
  anchor: string
): string {
  const used = new Set(turnIdsWithRows);
  for (let i = visibleTurnOrder.length - 1; i >= 0; i--) {
    const id = visibleTurnOrder[i];
    if (id !== undefined && used.has(id)) return id;
  }
  return anchor;
}
