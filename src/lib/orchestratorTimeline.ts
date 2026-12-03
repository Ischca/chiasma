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
