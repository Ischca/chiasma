import { describe, expect, it } from "bun:test";
import { shouldPollOrchestratorRun } from "../src/lib/orchestratorPolling";

const question = { id: "q1", question: "これマージしてしまっていいのかな？", reply: "" };
const answered = { ...question, reply: "まだマージしない方がいいです。" };
const followUp = { id: "f1", reply: "" };

describe("shouldPollOrchestratorRun", () => {
  it("polls runs that are still working", () => {
    for (const status of ["planning", "ready_subtask", "executing_subtask", "reviewing", "queued"]) {
      expect(shouldPollOrchestratorRun({ status })).toBe(true);
    }
  });

  it("stops polling settled runs without pending questions", () => {
    for (const status of ["paused", "complete", "needs_input"]) {
      expect(shouldPollOrchestratorRun({ status })).toBe(false);
      expect(shouldPollOrchestratorRun({ status, submissions: [answered, followUp] })).toBe(false);
    }
  });

  it("keeps polling a settled run until its question is answered", () => {
    for (const status of ["paused", "complete", "needs_input"]) {
      expect(shouldPollOrchestratorRun({ status, submissions: [answered, question] })).toBe(true);
    }
  });

  it("does not wait on direct-managed runs that the backend never answers", () => {
    expect(
      shouldPollOrchestratorRun({ status: "complete", managed_by: "direct", submissions: [question] })
    ).toBe(false);
  });
});
