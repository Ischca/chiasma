import { describe, expect, it } from "bun:test";
import {
  canCompleteManually,
  canCompleteManuallyWithManagedStatus,
  completeQuickManually,
  completeSubItemManually,
  parseManualCompletion,
  releaseQuickManualCompletion,
  releaseSubItemManualCompletion,
} from "../src/lib/sessionCompletion";
import {
  resolveQuickSessionStage,
  resolveRunStartStage,
  resolveSessionBadge,
  resolveSubItemStage,
} from "../src/lib/sessionStatus";
import { checkSubItemArchiveEligibility } from "../src/hooks/useSmartArchive";
import type { EpicSubItem, LinkedPrInfo, QuickStandaloneSession } from "../src/types/kanban";

const digest = { conclusionLines: [], blockerReason: "", options: [] };

function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "q1",
    title: "調査",
    agent: "claude_code",
    status: "idle",
    stage: "in_progress",
    worktreeBranch: "feat/q",
    pulseDigest: digest,
    ...overrides,
  };
}

function makeItem(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "s1",
    prOrIssueCode: "#1",
    title: "調査",
    repo: "r",
    stage: "in_progress",
    stateSummary: "",
    nextActionText: "",
    health: "needs_decision",
    worktreeBranch: "feat/s",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    pulseDigest: digest,
    ...overrides,
  };
}

function pr(state: string, number = 1): LinkedPrInfo {
  return { number, url: "u", state, isDraft: false, reviewDecision: "" };
}

describe("canCompleteManually", () => {
  it("PR も実行もない待機中のセッションは完了にできる", () => {
    expect(canCompleteManually(makeQuick())).toBe(true);
    expect(canCompleteManually(makeItem())).toBe(true);
  });

  it("完了済みは対象外", () => {
    expect(canCompleteManually(makeQuick({ stage: "done", status: "done" }))).toBe(false);
    expect(canCompleteManually(makeQuick({ linkedPrs: [pr("MERGED")] }))).toBe(false);
    expect(
      canCompleteManually(
        makeQuick({ linkedIssues: [{ number: 1, url: "u", state: "CLOSED" }] })
      )
    ).toBe(false);
  });

  it("実行中は対象外（Orchestrator・Goal の実行中を含む）", () => {
    expect(canCompleteManually(makeQuick({ status: "running" }))).toBe(false);
    expect(canCompleteManually(makeItem({ health: "running_in_worktree" }))).toBe(false);
    expect(canCompleteManually({ ...makeQuick(), managedStatus: "working" })).toBe(false);
    expect(canCompleteManually(makeQuick({ streamPid: 10 }))).toBe(false);
  });

  it("開いている PR があれば対象外、未マージで Close された PR だけなら対象", () => {
    expect(canCompleteManually(makeQuick({ linkedPrs: [pr("OPEN")] }))).toBe(false);
    expect(canCompleteManually(makeQuick({ linkedPrs: [pr("CLOSED")] }))).toBe(true);
    expect(canCompleteManually(makeQuick({ linkedPrs: [pr("CLOSED", 1), pr("OPEN", 2)] }))).toBe(false);
  });
});

describe("canCompleteManuallyWithManagedStatus", () => {
  it("orchestrator・goal が planning / working のあいだは対象外", () => {
    for (const status of ["planning", "working"]) {
      expect(canCompleteManuallyWithManagedStatus(makeQuick(), { "orchestrator:q1": status })).toBe(false);
      expect(canCompleteManuallyWithManagedStatus(makeItem(), { "goal:s1": status })).toBe(false);
    }
  });

  it("needs_input・completed はほかの条件どおりに判定する", () => {
    for (const status of ["needs_input", "completed"]) {
      expect(canCompleteManuallyWithManagedStatus(makeQuick(), { "orchestrator:q1": status })).toBe(true);
      expect(
        canCompleteManuallyWithManagedStatus(makeQuick({ linkedPrs: [pr("OPEN")] }), { "goal:q1": status })
      ).toBe(false);
    }
  });

  it("別セッションの状態や未登録なら影響しない", () => {
    expect(canCompleteManuallyWithManagedStatus(makeQuick(), { "orchestrator:other": "working" })).toBe(true);
    expect(canCompleteManuallyWithManagedStatus(makeQuick(), undefined)).toBe(true);
  });
});

describe("手動完了と取り消し", () => {
  it("単発は stage と status を done にし、取り消しで元に戻る", () => {
    const qs = makeQuick({ status: "needs_decision" });
    const done = completeQuickManually(qs, 100);
    expect(done.stage).toBe("done");
    expect(done.status).toBe("done");
    expect(done.manualCompletion?.completedAt).toBe(100);
    expect(releaseQuickManualCompletion(done)).toEqual(qs);
  });

  it("stage が未設定だった単発も往復で元に戻る", () => {
    const { stage: _stage, ...qs } = makeQuick();
    const back = releaseQuickManualCompletion(completeQuickManually(qs, 1));
    expect(back).toEqual(qs);
    expect("stage" in back).toBe(false);
  });

  it("子セッションは stage を done、health を ready_for_review にし、取り消しで元に戻る", () => {
    const item = makeItem();
    const done = completeSubItemManually(item, 100);
    expect(done.stage).toBe("done");
    expect(done.health).toBe("ready_for_review");
    expect(releaseSubItemManualCompletion(done)).toEqual(item);
  });

  it("needs_decision の子セッションが自動アーカイブの保護から外れる", () => {
    const item = makeItem();
    expect(checkSubItemArchiveEligibility(item).ok).toBe(false);
    expect(checkSubItemArchiveEligibility(completeSubItemManually(item, 1)).ok).toBe(true);
  });

  it("記録がなければ取り消しは何もしない", () => {
    const qs = makeQuick({ stage: "done", status: "done" });
    expect(releaseQuickManualCompletion(qs)).toBe(qs);
  });
});

describe("完了の表示", () => {
  it("手動完了と Issue クローズは「完了」", () => {
    const manual = completeQuickManually(makeQuick(), 1);
    expect(resolveSessionBadge({ ...manual }).badgeText).toBe("完了");
    const closed = makeQuick({
      linkedIssues: [{ number: 1, url: "u", state: "CLOSED" }],
    });
    expect(resolveSessionBadge(closed).badgeText).toBe("完了");
  });

  it("未マージで Close された PR の手動完了も「完了」", () => {
    const manual = completeQuickManually(makeQuick({ linkedPrs: [pr("CLOSED")] }), 1);
    expect(resolveSessionBadge(manual).badgeText).toBe("完了");
  });

  it("PR のマージで完了したときは「マージ済」", () => {
    expect(resolveSessionBadge(makeQuick({ linkedPrs: [pr("MERGED")] })).badgeText).toBe("マージ済");
  });
});

describe("新しいターンでの再開", () => {
  it("手動完了を外してから開始すると in_progress に進む", () => {
    const done = completeQuickManually(makeQuick({ stage: "in_review" }), 1);
    expect(resolveRunStartStage(resolveQuickSessionStage(done))).toBe("done");
    const released = releaseQuickManualCompletion(done);
    expect(resolveRunStartStage(resolveQuickSessionStage(released))).toBe("in_review");
    const todo = releaseQuickManualCompletion(completeQuickManually(makeQuick({ stage: "todo" }), 1));
    expect(resolveRunStartStage(resolveQuickSessionStage(todo))).toBe("in_progress");
  });

  it("子セッションも同じ", () => {
    const done = completeSubItemManually(makeItem({ stage: "todo" }), 1);
    const released = releaseSubItemManualCompletion(done);
    expect(resolveRunStartStage(resolveSubItemStage(released))).toBe("in_progress");
    expect(released.manualCompletion).toBeUndefined();
  });

  it("PR のマージで完了したセッションは記録がないので変わらない", () => {
    const merged = makeQuick({ linkedPrs: [pr("MERGED")], stage: "done", status: "done" });
    expect(releaseQuickManualCompletion(merged)).toBe(merged);
  });
});

describe("parseManualCompletion", () => {
  it("正しい記録を復元し、不正な値は捨てる", () => {
    expect(parseManualCompletion({ completedAt: 5, prevStage: "todo", prevStatus: "idle" })).toEqual({
      completedAt: 5,
      prevStage: "todo",
      prevStatus: "idle",
    });
    expect(parseManualCompletion({ completedAt: 5, prevStage: "bogus" })).toEqual({ completedAt: 5 });
    expect(parseManualCompletion({ completedAt: "x" })).toBeUndefined();
    expect(parseManualCompletion(null)).toBeUndefined();
    expect(parseManualCompletion(undefined)).toBeUndefined();
  });
});
