import type { OrchestratorRun } from "../components/OrchestratorPanel";

type PolledRun = Pick<OrchestratorRun, "status" | "managed_by" | "submissions">;

const SETTLED_STATUSES = new Set(["complete", "paused", "needs_input"]);

/**
 * A question to a paused or completed run is answered by a separate process while the run's
 * own status stays unchanged, so the reply only becomes visible if polling outlives the status.
 * Direct-managed runs are skipped by the backend tick and would never receive the reply.
 */
function awaitsQuestionReply(run: PolledRun): boolean {
  if (run.managed_by === "direct") return false;
  return (run.submissions ?? []).some((entry) => !!entry.question && !entry.reply);
}

export function shouldPollOrchestratorRun(run: PolledRun): boolean {
  return !SETTLED_STATUSES.has(run.status) || awaitsQuestionReply(run);
}
