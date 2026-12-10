import { describe, expect, test } from "bun:test";
import { createInitialPrAutopilotState } from "../src/lib/prAutopilot";
import { describePrAutopilot, formatCheckedAgo } from "../src/lib/prAutopilotDisplay";
import type { PrAutopilotConfig, PrAutopilotMode } from "../src/types/kanban";

const cfg = (mode: PrAutopilotMode, status = "", extra: Partial<PrAutopilotConfig["state"]> = {}): PrAutopilotConfig => ({
  mode,
  state: { ...createInitialPrAutopilotState(), status, ...extra },
});

describe("describePrAutopilot", () => {
  test("未設定とオフは idle", () => {
    expect(describePrAutopilot({ config: undefined }).label).toBe("オフ");
    expect(describePrAutopilot({ config: cfg("off", "CI 実行待ち") }).tone).toBe("idle");
  });
  test("状態の短い言葉", () => {
    const label = (s: string) => describePrAutopilot({ config: cfg("auto_fix", s) }).label;
    expect(label("")).toBe("監視中");
    expect(label("CI 実行待ち")).toBe("CI 待ち");
    expect(label("CI 失敗を自動修正中")).toBe("修正を依頼中");
    expect(label("push 済み。head の反映待ち")).toBe("push 済み");
    expect(label("マージ可能")).toBe("マージできます");
    expect(label("マージ済み")).toBe("マージ済み");
  });
  test("エスカレーションは要対応と理由", () => {
    const d = describePrAutopilot({
      config: cfg("auto_fix", "要対応: x", { escalation: { trigger: "ci_failure", reason: "同じ失敗が続きました", headSha: "a" } }),
    });
    expect(d).toEqual({ tone: "attention", label: "要対応", detail: "同じ失敗が続きました" });
  });
});

describe("formatCheckedAgo", () => {
  test("相対表記", () => {
    const now = 10_000_000;
    expect(formatCheckedAgo(undefined, now)).toBeUndefined();
    expect(formatCheckedAgo(now - 20_000, now)).toBe("たった今");
    expect(formatCheckedAgo(now - 3 * 60_000, now)).toBe("3分前");
    expect(formatCheckedAgo(now - 2 * 3_600_000, now)).toBe("2時間前");
  });
});
