import { describe, expect, it } from "bun:test";
import type { OrchestratorRun } from "../src/components/OrchestratorPanel";
import { describeExecutionError } from "../src/lib/executionError";
import {
  latestRunTurnId,
  orchestratorReplyLogId,
  runAwaitsAnswer,
  shouldRenderSubmissionReply,
  stopReasonTurnId,
} from "../src/lib/orchestratorTimeline";

type StopRun = Parameters<typeof stopReasonTurnId>[0];

const resumeReply = "前回は「Authentication required」で停止しました。元の計画から再開します。";

function stoppedRun(overrides: Partial<OrchestratorRun> = {}): StopRun {
  return {
    status: "needs_input",
    last_error: "Authentication required",
    resume_requires_answer: false,
    trigger_log_id: "start",
    submissions: [{ id: "resume", reply: resumeReply }],
    ...overrides,
  };
}

const visible = new Set(["start", "resume"]);

describe("shouldRenderSubmissionReply", () => {
  it("skips the submission reply when App already saved it as a session log", () => {
    const submission = { id: "resume", reply: resumeReply };
    expect(shouldRenderSubmissionReply(submission, new Set(), new Set([orchestratorReplyLogId("resume")]))).toBe(false);
  });

  it("renders the submission reply when no session log holds it", () => {
    const submission = { id: "resume", reply: resumeReply };
    expect(shouldRenderSubmissionReply(submission, new Set(), new Set(["resume"]))).toBe(true);
  });

  it("keeps hiding instruction replies that a later activity already answers", () => {
    const submission = { id: "resume", reply: resumeReply };
    expect(shouldRenderSubmissionReply(submission, new Set(["resume"]), new Set())).toBe(false);
  });

  it("still renders answers to questions even when an activity follows them", () => {
    const submission = { id: "ask", reply: "進捗です", question: "どこまで進んだ？" };
    expect(shouldRenderSubmissionReply(submission, new Set(["ask"]), new Set())).toBe(true);
  });

  it("ignores empty replies", () => {
    expect(shouldRenderSubmissionReply({ id: "resume", reply: "  " }, new Set(), new Set())).toBe(false);
  });
});

describe("stopReasonTurnId", () => {
  it("places the latest stop reason on the follow-up turn when the relaunch failed before any activity", () => {
    expect(stopReasonTurnId(stoppedRun(), new Set(["start"]), visible)).toBe("resume");
  });

  it("supports runs paused while waiting for input", () => {
    const run = stoppedRun({ status: "paused", paused_status: "needs_input" });
    expect(stopReasonTurnId(run, new Set(), visible)).toBe("resume");
  });

  it("leaves the error to the activity that started after the follow-up", () => {
    expect(stopReasonTurnId(stoppedRun(), new Set(["resume"]), visible)).toBeUndefined();
  });

  it("does nothing while the run is still working or has no error", () => {
    expect(stopReasonTurnId(stoppedRun({ status: "executing_subtask" }), new Set(), visible)).toBeUndefined();
    expect(stopReasonTurnId(stoppedRun({ last_error: "" }), new Set(), visible)).toBeUndefined();
  });

  it("does nothing when the run waits for a user decision rather than an error", () => {
    expect(stopReasonTurnId(stoppedRun({ resume_requires_answer: true }), new Set(), visible)).toBeUndefined();
  });

  it("leaves the original turn to the run card and ignores question-only submissions", () => {
    const onlyTrigger = stoppedRun({ submissions: [{ id: "start", reply: "" }] });
    expect(stopReasonTurnId(onlyTrigger, new Set(), visible)).toBeUndefined();
    const withQuestion = stoppedRun({
      submissions: [
        { id: "resume", reply: resumeReply },
        { id: "ask", reply: "止まっています", question: "どうなった？" },
      ],
    });
    expect(stopReasonTurnId(withQuestion, new Set(), new Set([...visible, "ask"]))).toBe("resume");
  });

  it("skips turns that are not rendered", () => {
    expect(stopReasonTurnId(stoppedRun(), new Set(), new Set(["start"]))).toBeUndefined();
  });
});

describe("auth error guidance", () => {
  it("tells the user to re-authenticate or switch agents", () => {
    const description = describeExecutionError("Authentication required");
    expect(description.kind).toBe("auth");
    expect(description.message).toContain("再ログイン");
    expect(description.message).toContain("別のエージェントに切り替え");
  });
});

describe("runAwaitsAnswer", () => {
  it("waits for an answer when a needs_input verdict asked a question", () => {
    expect(runAwaitsAnswer({ status: "needs_input", paused_status: "", resume_requires_answer: true })).toBe(true);
  });

  it("keeps waiting after the user paused the question", () => {
    expect(runAwaitsAnswer({ status: "paused", paused_status: "needs_input", resume_requires_answer: true })).toBe(true);
  });

  it("does not ask for an answer when a stop only needs a retry", () => {
    expect(runAwaitsAnswer({ status: "needs_input", paused_status: "", resume_requires_answer: false })).toBe(false);
  });

  it("falls back to the status for runs saved before the flag existed", () => {
    expect(runAwaitsAnswer({ status: "needs_input", paused_status: "" })).toBe(true);
    expect(runAwaitsAnswer({ status: "running", paused_status: "" })).toBe(false);
  });
});

describe("latestRunTurnId", () => {
  const order = ["start", "follow-up", "later"];

  it("puts the question in the latest turn holding the run's rows, below the summary", () => {
    expect(latestRunTurnId(["start", "follow-up"], order, "start")).toBe("follow-up");
  });

  it("ignores the order the rows were created in", () => {
    expect(latestRunTurnId(["follow-up", "start"], order, "start")).toBe("follow-up");
  });

  it("stays at the anchor when only the anchor turn has rows", () => {
    expect(latestRunTurnId(["start"], order, "start")).toBe("start");
  });

  it("falls back to the anchor for a run without a visible turn", () => {
    expect(latestRunTurnId(["orch-1"], order, "orch-1")).toBe("orch-1");
  });
});
