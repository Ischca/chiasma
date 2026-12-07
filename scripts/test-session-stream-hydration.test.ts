import { describe, expect, it } from "bun:test";
import { appendStreamLogEntries, mergeHydratedSessionLogs } from "../src/lib/sessionStream";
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
