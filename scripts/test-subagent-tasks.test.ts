import { expect, test } from "bun:test";
import type { OrchestratorActivity, OrchestratorRun } from "../src/components/OrchestratorPanel";
import {
  collectDelegatedSubagents,
  isAssistantReplyEntry,
  processIncomingStreamEvents,
  type StreamRawEvent,
} from "../src/lib/sessionStream";
import { collectDelegatedTasks, collectOrchestratorTasks, withDelegatedExecutions } from "../src/lib/subagentTasks";

const replay = (key: string, events: StreamRawEvent[]) =>
  processIncomingStreamEvents({ sessionId: key, batchKey: "fixture", rawEvents: events }).newLogEntries;

test("restores a legacy plan, review follow-up, and worker retry under their saved task IDs", () => {
  const run: OrchestratorRun = {
    id: "orch-legacy", session_id: "parent", title: "", objective: "Verify",
    worktree_path: "", branch: "", orchestrator_agent: "codex", orchestrator_model: "",
    worker_agent: "codex", worker_model: "worker-model", status: "complete", plan_summary: "",
    subtasks: [
      { id: "subtask-1", title: "Plan item", prompt: "First", role: "researcher", status: "completed", summary: "Verified" },
      { id: "subtask-2", title: "Review item", prompt: "Follow up", role: "verifier", status: "pending", summary: "" },
    ],
    rounds: 1, active_subtask_idx: 0, worker_pid: 23, review_summary: "", question: "", last_error: "",
  };
  const activities: OrchestratorActivity[] = [
    { phase: "plan", task_id: "", pid: 12, status: "completed", events: [
      { kind: "agent_message", text: 'Plan\n```json\n{"subtasks":[{"title":"Plan item","prompt":"First"}]}\n```' },
    ] },
    { phase: "worker", task_id: "subtask-1", pid: 23, status: "interrupted", events: [
      { kind: "thinking", text: "Saved first attempt" },
    ] },
    { phase: "worker", task_id: "subtask-1", pid: 23, status: "completed", external_session_id: "provider-thread", events: [] },
  ];
  const phases = activities.map((item, index) => {
    const key = `${run.id}-${index}`;
    return { item, key, entries: replay(key, item.events) };
  });
  const [plan, followUp] = collectOrchestratorTasks(run, phases);
  expect(plan).toMatchObject({
    key: "orch-legacy/subtask-1", id: "subtask-1", parentSessionId: "parent", source: "orchestrator_plan",
    assignee: { agent: "codex", model: "worker-model", role: "researcher" }, prompt: "First", status: "completed",
  });
  expect(plan.attempts.map(({ id, status }) => [id, status])).toEqual([
    ["orch-legacy-1", "interrupted"], ["orch-legacy-2", "completed"],
  ]);
  expect(plan.attempts[0].logs[0].content).toBe("Saved first attempt");
  expect(plan.attempts[1]).toMatchObject({ externalSessionId: "provider-thread", result: "Verified" });
  expect(followUp).toMatchObject({ id: "subtask-2", source: "orchestrator_review", attempts: [] });

  const [summaryOnly] = collectOrchestratorTasks(run, []);
  expect(summaryOnly).toMatchObject({
    source: "orchestrator_legacy", attempts: [{ status: "completed", logs: [], result: "Verified" }],
  });
});

test("replays normal delegation and loads isolated retries by their original execution IDs", () => {
  const spawn = (call: string, execution: string, model: string): StreamRawEvent[] => [
    { kind: "tool_call", id: call, tool_name: "mcp__kanban__kanban_spawn_subagent", input_summary: '{"task":"Check isolated work"}' },
    { kind: "tool_result", tool_use_id: call, output: JSON.stringify({
      status: "ok", session_id: "isolated", execution_id: execution, parent_session_id: "parent",
      title: "Isolated task", agent: "codex", model,
    }) },
  ];
  const entries = replay("parent", [
    { kind: "subagent_update", id: "native-thread", call_id: "native-call", status: "running", prompt: "Check native work" },
    { kind: "subagent_update", id: "native-thread", status: "completed", result: "Native result",
      log: { kind: "thinking", text: "Native log" } },
    ...spawn("call-1", "100-20", "first"),
    ...spawn("call-2", "200-21", "second"),
  ]);
  const [native, isolated] = collectDelegatedTasks("parent", [collectDelegatedSubagents(entries)]);
  expect(native).toMatchObject({
    id: "native-thread", parentSessionId: "parent", source: "delegation", prompt: "Check native work", status: "completed",
    attempts: [{ statusHistory: ["running", "completed"], result: "Native result", logs: [{ content: "Native log" }] }],
  });
  expect(isolated).toMatchObject({
    id: "isolated", parentSessionId: "parent", source: "delegation", prompt: "Check isolated work",
    assignee: { agent: "codex", model: "second" },
  });
  expect(isolated.delegationKeys).toHaveLength(2);
  const restored = withDelegatedExecutions(isolated, {
    "100-20": { status: "failed", logs: replay("100-20", [{ kind: "turn_failed", error: "First failure" }]) },
    "200-21": { status: "completed", logs: replay("200-21", [{ kind: "agent_message", text: "Final result" }]) },
  });
  expect(restored.status).toBe("completed");
  expect(restored.attempts).toMatchObject([
    { id: "100-20", status: "failed", assignee: { model: "first" }, logs: [{ content: "First failure" }] },
    { id: "200-21", status: "completed", assignee: { model: "second" }, logs: [{ content: "Final result" }] },
  ]);
});

test("keeps nested subagent_update outputs out of main assistant replies and groups them under delegated cards", () => {
  const entries = processIncomingStreamEvents({
    sessionId: "orch-parent",
    batchKey: "stream",
    meta: { direct: false, orchestratorWorker: false, streamPid: 99 },
    rawEvents: [
      { kind: "tool_call", id: "call-sub-1", tool_name: "Subagent:researcher", input_summary: "Inspect IME" },
      {
        kind: "subagent_update",
        id: "sub-agent-1",
        call_id: "call-sub-1",
        status: "running",
        log: { kind: "agent_message", text: "Subagent intermediate output" },
      },
      {
        kind: "subagent_update",
        id: "sub-agent-1",
        call_id: "call-sub-1",
        status: "completed",
        result: "Subagent final output",
      },
      { kind: "agent_message", text: "Orchestrator main reply" },
    ],
  }).newLogEntries;

  const mainReplies = entries.filter(isAssistantReplyEntry);
  expect(mainReplies.map((e) => e.content)).toEqual(["Orchestrator main reply"]);

  const grouped = collectDelegatedSubagents(entries);
  expect(grouped.size).toBe(1);
  const firstGroup = Array.from(grouped.values())[0];
  expect(firstGroup?.[0]).toMatchObject({
    id: "sub-agent-1",
    status: "completed",
    result: "Subagent final output",
    logs: [{ content: "Subagent intermediate output" }],
  });
});
