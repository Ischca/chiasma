import { describe, expect, it } from "bun:test";
import {
  appendStreamLogEntries,
  mergeHydratedSessionLogs,
  processIncomingStreamEvents,
} from "../src/lib/sessionStream";
import type { SessionLogEntry } from "../src/types/kanban";

function logEntry(
  id: string,
  content: string,
  extra: Partial<SessionLogEntry> = {}
): SessionLogEntry {
  return {
    id,
    role: "assistant",
    timestamp: "",
    content,
    eventKind: "agent_message",
    ...extra,
  };
}

describe("mergeHydratedSessionLogs", () => {
  it("deduplicates by id and keeps the in-memory entry when the same id exists in both", () => {
    const hydrated: SessionLogEntry[] = [
      logEntry("old-1", "past user prompt", { role: "user", eventKind: undefined }),
      logEntry("old-2", "past reply"),
      logEntry("bg-1", "saved snapshot"),
    ];
    const inMemory: SessionLogEntry[] = [
      logEntry("bg-1", "newer in-memory content"),
      logEntry("bg-2", "unflushed trailing entry"),
    ];

    const merged = mergeHydratedSessionLogs(hydrated, inMemory);

    expect(merged.map((entry) => [entry.id, entry.content])).toEqual([
      ["old-1", "past user prompt"],
      ["old-2", "past reply"],
      ["bg-1", "newer in-memory content"],
      ["bg-2", "unflushed trailing entry"],
    ]);
  });

  it("prevents Antigravity/ACP -delta- replies from duplicating on hydrate and render normalization", () => {
    const deltaId = "qs-heavy-delta-1700000000-42-10-0-0";
    const hydrated: SessionLogEntry[] = [
      logEntry("old-1", "initial history", { role: "user", eventKind: undefined }),
      logEntry(deltaId, "Antigravity answer part 1", { turnId: "turn-2", streamPid: 42 }),
    ];
    const inMemory: SessionLogEntry[] = [
      logEntry(deltaId, "Antigravity answer part 1 + part 2", { turnId: "turn-2", streamPid: 42 }),
      logEntry("sup-1", "supervisor note", { role: "system", eventKind: undefined }),
    ];

    const merged = mergeHydratedSessionLogs(hydrated, inMemory);
    const normalizedForTimeline = appendStreamLogEntries([], merged);

    expect(merged.map((entry) => entry.id)).toEqual(["old-1", deltaId, "sup-1"]);
    expect(normalizedForTimeline).toHaveLength(3);
    expect(normalizedForTimeline[1]?.id).toBe(deltaId);
    expect(normalizedForTimeline[1]?.content).toBe("Antigravity answer part 1 + part 2");
  });

  it("preserves hydrated logs when in-memory logs are empty or undefined and keeps id-less entries", () => {
    const hydrated: SessionLogEntry[] = [
      logEntry("old-1", "first"),
      logEntry("", "anonymous disk entry"),
    ];

    expect(mergeHydratedSessionLogs(hydrated, undefined)).toEqual(hydrated);
    expect(mergeHydratedSessionLogs(hydrated, [])).toEqual(hydrated);

    const withAnonMemory = mergeHydratedSessionLogs(hydrated, [
      logEntry("", "anonymous memory entry"),
    ]);
    expect(withAnonMemory.map((entry) => entry.content)).toEqual([
      "first",
      "anonymous disk entry",
      "anonymous memory entry",
    ]);
  });
});

describe("appendStreamLogEntries duplicate assistant response prevention", () => {
  it("replaces -delta- with final agent_message even when streamPid was initially undefined or separated by stderr/thinking", () => {
    const deltaBatch = processIncomingStreamEvents({
      sessionId: "sess-1",
      batchKey: "b1",
      rawEvents: [
        { kind: "agent_delta", text: "Final " },
        { kind: "agent_delta", text: "answer" },
      ],
      meta: { turnId: "turn-1", direct: true },
    });
    const stderrBatch = processIncomingStreamEvents({
      sessionId: "sess-1",
      batchKey: "b2",
      rawEvents: [{ kind: "stderr_line", text: "debug note" }],
      meta: { turnId: "turn-1", direct: true, streamPid: 42 },
    });
    const finalBatch = processIncomingStreamEvents({
      sessionId: "sess-1",
      batchKey: "b3",
      rawEvents: [{ kind: "agent_message", text: "Final answer" }],
      meta: { turnId: "turn-1", direct: true, streamPid: 42 },
    });

    let logs = appendStreamLogEntries([], deltaBatch.newLogEntries);
    logs = appendStreamLogEntries(logs, stderrBatch.newLogEntries);
    logs = appendStreamLogEntries(logs, finalBatch.newLogEntries);

    const replies = logs.filter((entry) => entry.role === "assistant" && entry.eventKind === "agent_message");
    expect(replies.map((entry) => entry.content)).toEqual(["Final answer"]);
  });

  it("deduplicates identical agent_message entries across batches in the same turn while preserving tool-separated replies", () => {
    const first = processIncomingStreamEvents({
      sessionId: "sess-2",
      batchKey: "b1",
      rawEvents: [{ kind: "agent_message", text: "Done." }],
      meta: { turnId: "turn-1", direct: true, streamPid: 77 },
    });
    const duplicate = processIncomingStreamEvents({
      sessionId: "sess-2",
      batchKey: "b2",
      rawEvents: [{ kind: "agent_message", text: "Done." }],
      meta: { turnId: "turn-1", direct: true, streamPid: 77 },
    });
    const toolAndReply = processIncomingStreamEvents({
      sessionId: "sess-2",
      batchKey: "b3",
      rawEvents: [
        { kind: "tool_call", id: "tc-1", tool_name: "bash", input_summary: "ls" },
        { kind: "agent_message", text: "Done." },
      ],
      meta: { turnId: "turn-1", direct: true, streamPid: 77 },
    });

    let logs = appendStreamLogEntries([], first.newLogEntries);
    logs = appendStreamLogEntries(logs, duplicate.newLogEntries);
    expect(logs.filter((entry) => entry.eventKind === "agent_message")).toHaveLength(1);

    logs = appendStreamLogEntries(logs, toolAndReply.newLogEntries);
    expect(logs.filter((entry) => entry.eventKind === "agent_message")).toHaveLength(2);
  });

  it("preserves identical assistant replies across separate user turns", () => {
    const turn1Reply = processIncomingStreamEvents({
      sessionId: "sess-3",
      batchKey: "b1",
      rawEvents: [{ kind: "agent_message", text: "Yes, confirmed." }],
      meta: { turnId: "turn-1", direct: true, streamPid: 10 },
    });
    const turn2Reply = processIncomingStreamEvents({
      sessionId: "sess-3",
      batchKey: "b2",
      rawEvents: [{ kind: "agent_message", text: "Yes, confirmed." }],
      meta: { turnId: "turn-2", direct: true, streamPid: 11 },
    });
    const userTurn1 = logEntry("turn-1", "Confirm?", { role: "user", eventKind: undefined });
    const userTurn2 = logEntry("turn-2", "Confirm?", { role: "user", eventKind: undefined });

    let logs = appendStreamLogEntries([], [userTurn1]);
    logs = appendStreamLogEntries(logs, turn1Reply.newLogEntries);
    logs = appendStreamLogEntries(logs, [userTurn2]);
    logs = appendStreamLogEntries(logs, turn2Reply.newLogEntries);

    const replies = logs.filter((entry) => entry.role === "assistant" && entry.eventKind === "agent_message");
    expect(replies.map((entry) => entry.content)).toEqual(["Yes, confirmed.", "Yes, confirmed."]);

    // Also verify when turnId is undefined on both (e.g. legacy logs separated by a user turn)
    const legacyLogs: SessionLogEntry[] = [
      logEntry("u1", "Same question", { role: "user", eventKind: undefined }),
      logEntry("a1", "Same answer"),
      logEntry("u2", "Same question", { role: "user", eventKind: undefined }),
      logEntry("a2", "Same answer"),
    ];
    const normalized = appendStreamLogEntries([], legacyLogs);
    expect(normalized.filter((entry) => entry.role === "assistant").map((entry) => entry.content)).toEqual([
      "Same answer",
      "Same answer",
    ]);
  });
});
