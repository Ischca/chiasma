import { describe, expect, it } from "bun:test";
import {
  resolveDigestStatusBadge,
  resolveEpicStatusIndicator,
  resolveQuickStatusCategory,
  resolveSessionStatusIndicator,
  resolveToneDotClass,
} from "../src/lib/sessionStatusIndicator";
import {
  resolveEpicAggregateBadge,
  resolvePlacementDotClass,
  resolveQuickSessionPlacement,
  resolveSubItemPlacement,
} from "../src/lib/sessionStatus";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "q1",
    title: "Quick",
    agent: "claude_code",
    status: "idle",
    worktreeBranch: "feat/q",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

function indicatorOf(qs: QuickStandaloneSession, managedStatus?: string) {
  return resolveSessionStatusIndicator(resolveQuickSessionPlacement(qs, managedStatus));
}

describe("resolveSessionStatusIndicator", () => {
  it("未着手は idle で badgeText を label に使う", () => {
    expect(indicatorOf(makeQuick())).toEqual({ tone: "idle", label: "未着手" });
  });

  it("PR 無しの完了は done、label は 完了", () => {
    expect(indicatorOf(makeQuick({ status: "done" }))).toEqual({ tone: "done", label: "完了" });
  });

  it("紐付いた PR のマージで完了したときだけ label は マージ済", () => {
    const pr = { number: 1, url: "u", state: "MERGED", isDraft: false, reviewDecision: "" };
    expect(indicatorOf(makeQuick({ status: "done", linkedPrs: [pr] }))).toEqual({
      tone: "done",
      label: "マージ済",
    });
  });

  it("実行中は running", () => {
    expect(indicatorOf(makeQuick({ status: "running" })).tone).toBe("running");
  });

  it("managedStatus が working なら idle の単発も running になる", () => {
    expect(indicatorOf(makeQuick()).tone).not.toBe("running");
    expect(indicatorOf(makeQuick(), "working").tone).toBe("running");
  });

  it("要判断は attention", () => {
    expect(indicatorOf(makeQuick({ status: "needs_decision" })).tone).toBe("attention");
  });

  it("認証待ちは attention と区別して auth", () => {
    const qs = makeQuick({ status: "needs_decision", summary: "認証が切れています" });
    const placement = resolveQuickSessionPlacement(qs, "auth_required");
    expect(resolveSessionStatusIndicator(placement).tone).toBe("auth");
  });

  it("tone と label は配置結果の badge と一致する", () => {
    for (const status of ["idle", "running", "done", "needs_decision"] as const) {
      const placement = resolveQuickSessionPlacement(makeQuick({ status }));
      expect(resolveSessionStatusIndicator(placement).label).toBe(placement.badge.badgeText);
    }
  });
});

describe("resolveQuickStatusCategory", () => {
  const cat = (qs: QuickStandaloneSession, managed?: string) =>
    resolveQuickStatusCategory(resolveQuickSessionPlacement(qs, managed));

  it("状態ごとに 4 区分へ振り分ける", () => {
    expect(cat(makeQuick({ status: "needs_decision" }))).toBe("attention");
    expect(cat(makeQuick({ status: "running" }))).toBe("running");
    expect(cat(makeQuick({ status: "done" }))).toBe("done");
    expect(cat(makeQuick({ status: "idle" }))).toBe("review_or_todo");
  });

  it("managedStatus がある場合は自走中に入る", () => {
    expect(cat(makeQuick(), "working")).toBe("running");
  });

  it("認証待ちは要対応に入る", () => {
    const qs = makeQuick({ status: "needs_decision", summary: "認証が切れています" });
    expect(cat(qs, "auth_required")).toBe("attention");
  });
});

describe("resolveEpicStatusIndicator", () => {
  const item = (overrides: Partial<EpicSubItem> = {}): EpicSubItem =>
    ({
      id: "s1",
      title: "sub",
      agent: "claude_code",
      health: "ready_for_review",
      stage: "in_review",
      worktreeBranch: "feat/s",
      prOrIssueCode: "",
      pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
      ...overrides,
    }) as EpicSubItem;
  const epic = (items: EpicSubItem[]): EpicGroup =>
    ({ id: "e1", name: "E", epicBranch: "main", items }) as EpicGroup;

  it("レビュー中の子だけなら review", () => {
    const ind = resolveEpicStatusIndicator(resolveEpicAggregateBadge(epic([item()])));
    expect(ind.tone).toBe("review");
  });

  it("conflict の子があれば attention で件数ラベル", () => {
    const ind = resolveEpicStatusIndicator(
      resolveEpicAggregateBadge(epic([item({ health: "draft_conflict" })]))
    );
    expect(ind.tone).toBe("attention");
    expect(ind.label).toContain("要対応");
  });
});

describe("ボードの点とサイドバーの点の色クラス", () => {
  const sidebarClass = (qs: QuickStandaloneSession) =>
    resolveToneDotClass(indicatorOf(qs).tone, "needs_decision");
  const boardClass = (qs: QuickStandaloneSession) =>
    resolvePlacementDotClass(resolveQuickSessionPlacement(qs));

  const cases: Array<[string, Partial<QuickStandaloneSession>, string]> = [
    ["未着手", {}, "todo"],
    ["指示待ち", { stage: "in_progress" }, "todo"],
    ["レビュー可", { stage: "in_review", additions: 5, modifiedFiles: ["a.ts"] }, "ready_for_review"],
    ["todo レーンのレビュー可", { stage: "todo", additions: 5, modifiedFiles: ["a.ts"], summary: "CLI実行完了" }, "ready_for_review"],
    ["自走中", { stage: "in_progress", status: "running" }, "running_in_worktree"],
    ["完了", { stage: "done" }, "merged_unreleased"],
  ];
  for (const [name, overrides, expected] of cases) {
    it(`${name}は同じクラスになる`, () => {
      const qs = makeQuick(overrides);
      expect(boardClass(qs)).toBe(sidebarClass(qs));
      expect(boardClass(qs)).toBe(expected);
    });
  }
});

describe("resolveDigestStatusBadge", () => {
  function makeSub(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
    return {
      id: "sub-1",
      prOrIssueCode: "#1",
      title: "Sub",
      repo: "chiasma",
      stateSummary: "",
      nextActionText: "",
      health: "ready_for_review",
      worktreeBranch: "feat/sub",
      additions: 0,
      deletions: 0,
      assignedAgent: "claude_code",
      pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
      ...overrides,
    };
  }

  it("配置判定のバッジと一致する", () => {
    const placements = [
      resolveQuickSessionPlacement(makeQuick()),
      resolveQuickSessionPlacement(makeQuick({ status: "done" })),
      resolveQuickSessionPlacement(makeQuick({ status: "running" })),
      resolveQuickSessionPlacement(makeQuick({ status: "needs_decision" })),
      resolveQuickSessionPlacement(makeQuick(), "auth_required"),
      resolveSubItemPlacement(makeSub()),
      resolveSubItemPlacement(makeSub({ health: "merged_unreleased" })),
      resolveSubItemPlacement(makeSub({ health: "running_in_worktree" })),
    ];
    for (const placement of placements) {
      const badge = resolveDigestStatusBadge(placement);
      expect(badge.badgeText).toBe(placement.badge.badgeText);
      expect(badge.badgeClass).toBe(placement.badge.badgeClass);
      expect(badge.cardClass).toBe(placement.badge.badgeClass.replace(/^badge-/, "digest-"));
    }
  });

  it("未着手の単発は「完了」にならない", () => {
    const badge = resolveDigestStatusBadge(resolveQuickSessionPlacement(makeQuick()));
    expect(badge.badgeText).toBe("未着手");
    expect(badge.badgeClass).toBe("badge-idle");
  });

  it("未着手の Epic 子は「レビュー準備完了」ではなく「未着手」になる", () => {
    const badge = resolveDigestStatusBadge(resolveSubItemPlacement(makeSub()));
    expect(badge.badgeText).toBe("未着手");
    expect(badge.badgeClass).toBe("badge-idle");
    expect(badge.cardClass).toBe("digest-idle");
  });

  it("PR 無しで完了した単発はボードと同じ「完了」", () => {
    const badge = resolveDigestStatusBadge(resolveQuickSessionPlacement(makeQuick({ status: "done" })));
    expect(badge.badgeText).toBe("完了");
  });

  it("Epic の子はボードと同じ文言になる", () => {
    const review = resolveDigestStatusBadge(
      resolveSubItemPlacement(
        makeSub({
          health: "ready_for_review",
          linkedPr: { number: 10, url: "https://example.com/pr/10", state: "OPEN" },
        })
      )
    );
    expect(review.badgeText).toBe("レビュー可");
    const merged = resolveDigestStatusBadge(
      resolveSubItemPlacement(
        makeSub({
          health: "merged_unreleased",
          linkedPr: { number: 10, url: "https://example.com/pr/10", state: "MERGED" },
        })
      )
    );
    expect(merged.badgeText).toBe("マージ済");
  });

  it("managedStatus で認証待ち・自走中になる", () => {
    const auth = resolveDigestStatusBadge(resolveQuickSessionPlacement(makeQuick(), "auth_required"));
    expect(auth.badgeText).toBe("認証待ち");
    expect(auth.badgeClass).toBe("badge-auth_required");
    const working = resolveDigestStatusBadge(resolveQuickSessionPlacement(makeQuick(), "working"));
    expect(working.badgeText).toBe("自走中");
  });
});
