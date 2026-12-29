import { describe, expect, it } from "bun:test";
import { describeExecutionError } from "../src/lib/executionError";
import { formatHierarchicalStatus } from "../src/lib/statusHierarchy";
import { buildAttentionControlsMeta } from "../src/lib/attentionControls";

describe("describeExecutionError structured summary", () => {
  it("translates approval policy is never into human summary and preserves raw source", () => {
    const raw = JSON.stringify({ error: { message: "approval policy is never" } });
    const desc = describeExecutionError(raw);
    expect(desc.message).toContain("承認ポリシー");
    expect(desc.message).not.toContain("{");
    expect(desc.impact).toContain("ブロック");
    expect(desc.nextAction).toContain("承認モード");
    expect(desc.source).toBe(raw);
  });

  it("hides raw exit_failure from message while preserving it in source", () => {
    const raw = "exit_failure: model failed";
    const desc = describeExecutionError(raw);
    expect(desc.message).not.toContain("exit_failure");
    expect(desc.source).toBe(raw);
    expect(desc.impact.length).toBeGreaterThan(0);
    expect(desc.nextAction.length).toBeGreaterThan(0);
  });

  it("summarizes missing workdir errors with impact and nextAction", () => {
    const desc = describeExecutionError("ENOENT: no such file or directory, chdir '/tmp/missing'");
    expect(desc.message).toContain("作業ディレクトリ");
    expect(desc.impact).toContain("完了していません");
    expect(desc.nextAction).toContain("Worktree");
  });

  it("never exposes raw JSON without message field in primary message", () => {
    const raw = JSON.stringify({ error: { type: "server_error", code: "internal_failure" } });
    const desc = describeExecutionError(raw);
    expect(desc.message).not.toContain("{");
    expect(desc.source).toBe(raw);
  });
});

describe("formatHierarchicalStatus", () => {
  it("formats session target, step target, reason, and next action hierarchically", () => {
    const result = formatHierarchicalStatus({
      sessionName: "Issue #38 修正",
      sessionStatusLabel: "一時停止",
      stepName: "テスト検証",
      stepStatusLabel: "承認待ち",
      reason: "外部コマンドの実行承認が必要です",
      nextAction: "承認すると次の工程へ進みます",
    });
    expect(result.sessionLine).toBe("セッション「Issue #38 修正」: 一時停止");
    expect(result.stepLine).toBe("工程「テスト検証」: 承認待ち");
    expect(result.reasonLine).toBe("理由: 外部コマンドの実行承認が必要です");
    expect(result.nextActionLine).toBe("次の行動: 承認すると次の工程へ進みます");
  });
});

describe("buildAttentionControlsMeta", () => {
  it("provides target, state, impact, count, and confirmation requirement for queue controls", () => {
    const controls = buildAttentionControlsMeta({
      queueCount: 4,
      activeBotCount: 2,
      residentActive: true,
      residentPaused: false,
      autoResumeEnabled: true,
      autoResumePaused: false,
    });
    expect(controls).toHaveLength(3);
    const resident = controls.find((c) => c.id === "resident_pause");
    expect(resident?.currentState).toBe("稼働中");
    expect(resident?.targetCount).toBe(6);
    expect(resident?.requiresConfirm).toBe(true);
    expect(resident?.confirmPrompt).toContain("6件");

    const autoResume = controls.find((c) => c.id === "auto_resume_toggle");
    expect(autoResume?.currentState).toBe("ON");
    expect(autoResume?.targetCount).toBe(4);
    expect(autoResume?.requiresConfirm).toBe(true);

    const pauseAll = controls.find((c) => c.id === "auto_resume_pause");
    expect(pauseAll?.currentState).toBe("自動再開中");
    expect(pauseAll?.targetCount).toBe(4);
    expect(pauseAll?.requiresConfirm).toBe(true);
  });
});
