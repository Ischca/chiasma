import { describe, expect, it } from "bun:test";
import { applyDirectRunLogEntry } from "../src/lib/directTurnSubmission";
import type { SessionLogEntry } from "../src/types/kanban";

describe("applyDirectRunLogEntry retry failure deduplication", () => {
  const errText = "指定されたリポジトリは現在のプロジェクトに属していません";

  it("replaces repeated turn_failed entries on the same turn instead of stacking them", () => {
    const turnId = "session-1796483189035-u-1796483944898";
    let logs: SessionLogEntry[] = [
      { id: turnId, role: "user", timestamp: "", content: "ブランチが残っているかは関係無かった" },
    ];

    for (let attempt = 1; attempt <= 7; attempt++) {
      logs = applyDirectRunLogEntry(
        logs,
        {
          id: `session-1796483189035-fail-${attempt}`,
          turnId,
          role: "assistant",
          timestamp: "",
          content: errText,
          eventKind: "turn_failed",
          isError: true,
        },
        turnId
      );
    }

    const failures = logs.filter((entry) => entry.eventKind === "turn_failed");
    expect(failures).toHaveLength(1);
    expect(failures[0]?.id).toBe("session-1796483189035-fail-7");
    expect(logs).toHaveLength(2);
  });

  it("clears pre-existing stacked failure entries when a retry succeeds and starts running", () => {
    const turnId = "session-1796483189035-u-1796483944898";
    const logs: SessionLogEntry[] = [
      { id: "older-u", role: "user", timestamp: "", content: "前のターン" },
      {
        id: "older-fail",
        turnId: "older-u",
        role: "assistant",
        timestamp: "",
        content: "前のターンの失敗",
        eventKind: "turn_failed",
        isError: true,
      },
      { id: turnId, role: "user", timestamp: "", content: "再実行対象" },
      { id: "f1", turnId, role: "assistant", timestamp: "", content: errText, eventKind: "turn_failed", isError: true },
      { id: "f2", turnId, role: "assistant", timestamp: "", content: errText, eventKind: "turn_failed", isError: true },
      { id: "f3", turnId, role: "assistant", timestamp: "", content: errText, eventKind: "turn_failed", isError: true },
    ];

    const updated = applyDirectRunLogEntry(
      logs,
      {
        id: "cmd-retry",
        turnId,
        role: "tool",
        timestamp: "",
        toolCommand: "claude -p ...",
        content: "",
        eventKind: "tool_call",
      },
      turnId
    );

    // Earlier turn's failure is preserved; current turn's 3 stacked failures are cleared.
    expect(updated.map((e) => e.id)).toEqual(["older-u", "older-fail", turnId, "cmd-retry"]);
  });

  it("preserves prior tool history on the same turn while replacing only turn_failed", () => {
    const turnId = "u-2";
    const logs: SessionLogEntry[] = [
      {
        id: turnId,
        role: "user",
        timestamp: "",
        content: "修正して",
        queuedTurn: {
          agent: "claude_code",
          modelId: "claude-opus-5-5",
          effort: "high",
          approval: "auto_approve",
          subagent: { agent: "claude_code", modelId: "claude-sonnet-5-5", effort: "medium" },
        },
      },
      { id: "tc-1", turnId, role: "tool", timestamp: "", content: "", eventKind: "tool_call" },
      { id: "fail-1", turnId, role: "assistant", timestamp: "", content: "stream error", eventKind: "turn_failed", isError: true },
    ];

    const updated = applyDirectRunLogEntry(
      logs,
      { id: "fail-2", turnId, role: "assistant", timestamp: "", content: errText, eventKind: "turn_failed", isError: true },
      turnId
    );

    expect(updated.map((e) => e.id)).toEqual([turnId, "tc-1", "fail-2"]);
    expect(updated[0]?.queuedTurn).toBeUndefined();
  });
});
