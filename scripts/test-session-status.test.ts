import { describe, expect, it } from "bun:test";
import {
  applyTurnSummaryToSession,
  countEpicAttentionItems,
  computeEpicStageFromItems,
  countEpicPlacements,
  detectNeedsHumanQuestion,
  getEpicStatusCategoryUnified,
  resolveBoardPlacement,
  resolveEffectiveNeedsHuman,
  resolveEpicAggregateBadge,
  resolveEpicOverviewGroup,
  resolveEpicStage,
  resolveManagedRunIndicator,
  resolvePlacementDotClass,
  resolvePostTurnTransition,
  resolveQuickOverviewGroup,
  resolveQuickSessionPlacement,
  resolveQuickSessionStage,
  resolveRunStartStage,
  resolveSessionBadge,
  resolveSubItemPlacement,
  resolveSubItemStage,
} from "../src/lib/sessionStatus";
import { evaluateKanbanDrop } from "../src/lib/epicBoardHelpers";
import { demoteGhostEpicItems, demoteGhostQuickSessions } from "../src/lib/workspaceSessionReconcile";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

function makeSubItem(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "sub-1",
    prOrIssueCode: "#1",
    title: "Test Task",
    repo: "chiasma",
    stateSummary: "",
    nextActionText: "",
    health: "ready_for_review",
    worktreeBranch: "feat/test",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    pulseDigest: {
      conclusionLines: [],
      blockerReason: "",
      options: [],
    },
    ...overrides,
  };
}

function makeQuickSession(
  overrides: Partial<QuickStandaloneSession> = {}
): QuickStandaloneSession {
  return {
    id: "quick-1",
    title: "Quick Task",
    agent: "claude_code",
    status: "idle",
    worktreeBranch: "feat/quick",
    pulseDigest: {
      conclusionLines: [],
      blockerReason: "",
      options: [],
    },
    ...overrides,
  };
}

function makeEpic(items: EpicSubItem[], stage?: EpicGroup["stage"]): EpicGroup {
  return {
    id: "epic-1",
    name: "Test Epic",
    stage,
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: {
      headline: "",
      remainingSummary: "",
      lastUpdated: "",
    },
    items,
    artifacts: [],
    changes: [],
  };
}

describe("sessionStatus unified stage, transition, and badge resolution", () => {
  it("moves in_progress -> in_review on clean completion with diff or PR, and never moves left", () => {
    const res = resolvePostTurnTransition({
      stage: "in_progress",
      finalStatus: "completed",
      additions: 12,
      deletions: 3,
      sessionLogs: [
        { id: "u1", role: "user", timestamp: "", content: "fix bug" },
        { id: "a1", role: "assistant", timestamp: "", content: "修正を適用しました。" },
      ],
    });
    expect(res.nextStage).toBe("in_review");
    expect(res.nextHealth).toBe("ready_for_review");
    expect(res.nextQuickStatus).toBe("idle");
    expect(res.stopReason).toBe("none");

    // When already in_review and another turn completes or fails, never move left
    const stayInReview = resolvePostTurnTransition({
      stage: "in_review",
      finalStatus: "failed",
      additions: 5,
      deletions: 0,
    });
    expect(stayInReview.nextStage).toBe("in_review");
    expect(stayInReview.nextHealth).toBe("needs_decision");

    // todo -> in_progress on run start, in_review stays in_review
    expect(resolveRunStartStage("todo")).toBe("in_progress");
    expect(resolveRunStartStage("in_review")).toBe("in_review");
    expect(resolveRunStartStage("done")).toBe("done");
  });

  it("keeps item in in_progress with accurate stop reason badge when blocked", () => {
    // Pending approval
    const approval = resolvePostTurnTransition({
      stage: "in_progress",
      finalStatus: "awaiting_approval",
      additions: 10,
      pendingApproval: {
        id: "ap-1",
        command: "rm -rf tmp",
        riskLevel: "high",
        reason: "destructive",
      },
    });
    expect(approval.nextStage).toBe("in_progress");
    expect(approval.stopReason).toBe("approval_wait");
    expect(
      resolveSessionBadge({
        stage: approval.nextStage,
        health: approval.nextHealth,
        pendingApproval: {
          id: "ap-1",
          command: "rm -rf tmp",
          riskLevel: "high",
          reason: "destructive",
        },
      }).badgeText
    ).toBe("承認待ち");

    // Human question in last assistant reply
    const questionLogs = [
      { id: "u1", role: "user" as const, timestamp: "", content: "実装して" },
      {
        id: "a1",
        role: "assistant" as const,
        timestamp: "",
        content: "認証方式はJWTとセッションのどちらを採用しますか？",
      },
    ];
    const question = resolvePostTurnTransition({
      stage: "in_progress",
      finalStatus: "completed",
      additions: 4,
      sessionLogs: questionLogs,
    });
    expect(question.nextStage).toBe("in_progress");
    expect(question.stopReason).toBe("needs_input");
    expect(
      resolveSessionBadge({
        stage: question.nextStage,
        health: question.nextHealth,
        sessionLogs: questionLogs,
      }).badgeText
    ).toBe("返答待ち");

    // Rate limit error
    const rateLimitLogs = [
      { id: "u1", role: "user" as const, timestamp: "", content: "run" },
      {
        id: "e1",
        role: "tool" as const,
        timestamp: "",
        content: "429 rate_limit_exceeded",
        isError: true,
        eventKind: "turn_failed" as const,
      },
    ];
    const rateLimited = resolvePostTurnTransition({
      stage: "in_progress",
      finalStatus: "failed",
      additions: 2,
      sessionLogs: rateLimitLogs,
    });
    expect(rateLimited.nextStage).toBe("in_progress");
    expect(rateLimited.stopReason).toBe("rate_limit");
    expect(
      resolveSessionBadge({
        stage: rateLimited.nextStage,
        health: rateLimited.nextHealth,
        sessionLogs: rateLimitLogs,
      }).badgeText
    ).toBe("制限待ち");

    // Disconnected
    const disconnected = resolvePostTurnTransition({
      stage: "in_progress",
      finalStatus: "disconnected",
      additions: 2,
    });
    expect(disconnected.nextStage).toBe("in_progress");
    expect(disconnected.stopReason).toBe("disconnected");
    expect(
      resolveSessionBadge({
        stage: disconnected.nextStage,
        health: disconnected.nextHealth,
        stateSummary: disconnected.stateSummary,
      }).badgeText
    ).toBe("接続確認中");
  });

  it("detects needsHuman conservatively (prefers false negatives over false positives)", () => {
    expect(detectNeedsHumanQuestion([], "needs_input")).toBe(true);
    expect(detectNeedsHumanQuestion([], undefined, true)).toBe(true);
    expect(detectNeedsHumanQuestion([], undefined, false)).toBe(false);

    // Code or rhetorical question should not trigger
    expect(
      detectNeedsHumanQuestion([
        { id: "u1", role: "user", timestamp: "", content: "check" },
        {
          id: "a1",
          role: "assistant",
          timestamp: "",
          content: "完了しました。\n```ts\nconst ok = a ? b : c;\n```",
        },
      ])
    ).toBe(false);

    // Explicit question to user should trigger
    expect(
      detectNeedsHumanQuestion([
        { id: "u1", role: "user", timestamp: "", content: "check" },
        {
          id: "a1",
          role: "assistant",
          timestamp: "",
          content: "テスト対象をどれにするか教えてください？",
        },
      ])
    ).toBe(true);
  });

  it("resolves missing stage consistently across subItems, quickSessions, and epics", () => {
    const idleQuickNoHistory = makeQuickSession({ status: "idle" });
    expect(resolveQuickSessionStage(idleQuickNoHistory)).toBe("todo");

    const idleQuickWithTurns = makeQuickSession({
      status: "idle",
      sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: "hello" }],
    });
    expect(resolveQuickSessionStage(idleQuickWithTurns)).toBe("in_review");

    const idleSubNoHistory = makeSubItem({ health: "ready_for_review" });
    expect(resolveSubItemStage(idleSubNoHistory)).toBe("todo");

    const subWithPr = makeSubItem({
      health: "ready_for_review",
      linkedPr: { number: 10, url: "https://example.com/pr/10", state: "OPEN" },
    });
    expect(resolveSubItemStage(subWithPr)).toBe("in_review");

    const mergedSub = makeSubItem({
      stage: "in_review",
      linkedPr: { number: 10, url: "https://example.com/pr/10", state: "MERGED" },
    });
    expect(resolveSubItemStage(mergedSub)).toBe("done");
  });

  it("shows リリース可 only when epic stage is done and items are non-empty", () => {
    const emptyEpic = makeEpic([], "in_progress");
    expect(resolveEpicStage(emptyEpic)).toBe("in_progress");
    expect(resolveEpicAggregateBadge(emptyEpic).badgeText).toBe("待機中");

    const idleInProgressEpic = makeEpic([
      makeSubItem({ stage: "in_progress", health: "ready_for_review" }),
    ]);
    expect(resolveEpicStage(idleInProgressEpic)).toBe("in_progress");
    expect(resolveEpicAggregateBadge(idleInProgressEpic).badgeText).toBe("待機中");
    expect(getEpicStatusCategoryUnified(idleInProgressEpic)).toBe("review_or_todo");

    const todoEpic = makeEpic([makeSubItem({ stage: "todo", health: "ready_for_review" })]);
    expect(resolveEpicStage(todoEpic)).toBe("todo");
    expect(resolveEpicAggregateBadge(todoEpic).badgeText).toBe("未着手");

    const doneEpic = makeEpic([
      makeSubItem({ stage: "done", health: "merged_unreleased" }),
    ]);
    expect(computeEpicStageFromItems(doneEpic.items)).toBe("done");
    expect(resolveEpicAggregateBadge(doneEpic).badgeText).toBe("リリース可");
    expect(getEpicStatusCategoryUnified(doneEpic)).toBe("done");
  });

  it("updates stage on managed run completion when diff exists", () => {
    const res = resolveManagedRunIndicator({
      managedStatus: "completed",
      stage: "in_progress",
      additions: 15,
      deletions: 2,
    });
    expect(res.shouldUpdate).toBe(true);
    expect(res.nextStage).toBe("in_review");
    expect(res.nextHealth).toBe("ready_for_review");
  });

  it("covers all branches of resolveEffectiveNeedsHuman", () => {
    expect(resolveEffectiveNeedsHuman(undefined, 1000, 2000)).toBeUndefined();
    expect(resolveEffectiveNeedsHuman(true, undefined, undefined)).toBe(true);
    expect(resolveEffectiveNeedsHuman(false, undefined, undefined)).toBe(false);
    expect(resolveEffectiveNeedsHuman(true, undefined, 1000)).toBeUndefined();
    expect(resolveEffectiveNeedsHuman(true, 1000, undefined)).toBe(true);
    expect(resolveEffectiveNeedsHuman(true, 1000, 1000)).toBe(true);
    expect(resolveEffectiveNeedsHuman(false, 2000, 1000)).toBe(false);
    expect(resolveEffectiveNeedsHuman(true, 1000, 2000)).toBeUndefined();
  });

  it("clears stale needsHuman across turn boundary and advances to in_review when diff completes", () => {
    const prevTurnItem = makeSubItem({
      stage: "in_progress",
      health: "needs_decision",
      needsHuman: true,
      needsHumanAt: 1000,
      lastAgentEventAt: 1000,
    });

    // Next turn starts: health becomes running_in_worktree and lastAgentEventAt advances
    const runningItem = {
      ...prevTurnItem,
      stage: resolveRunStartStage(prevTurnItem.stage),
      health: "running_in_worktree" as const,
      lastAgentEventAt: 2000,
    };
    const runningBadge = resolveSessionBadge(runningItem);
    expect(runningBadge.badgeText).toBe("自走中");
    expect(runningBadge.isRunning).toBe(true);

    const runningEpic = makeEpic([runningItem]);
    expect(resolveEpicAggregateBadge(runningEpic).badgeText).toBe("自走中 1件");
    expect(getEpicStatusCategoryUnified(runningEpic)).toBe("running");

    // Next turn finishes with diff and no question; finalizeStream omits needsHuman
    const finishedAt = 3000;
    const transition = resolvePostTurnTransition({
      stage: resolveSubItemStage(runningItem),
      finalStatus: "completed",
      additions: 8,
      deletions: 2,
      sessionLogs: [
        { id: "u2", role: "user", timestamp: "", content: "実装を進めて" },
        { id: "a2", role: "assistant", timestamp: "", content: "変更を適用しました。" },
      ],
    });
    expect(transition.nextStage).toBe("in_review");
    expect(transition.nextHealth).toBe("ready_for_review");

    const postTurnItem = {
      ...runningItem,
      additions: 8,
      deletions: 2,
      lastAgentEventAt: finishedAt,
      stage: transition.nextStage,
      health: transition.nextHealth,
    };
    expect(resolveSessionBadge(postTurnItem).badgeText).toBe("レビュー可");
  });

  it("applies turn summary to lower or raise needs_decision without moving stage left", () => {
    // Lowers needs_decision -> ready_for_review and advances stage when diff exists
    const stuckItem = makeSubItem({
      stage: "in_progress",
      health: "needs_decision",
      additions: 10,
      deletions: 1,
      lastAgentEventAt: 1000,
      needsHuman: true,
      needsHumanAt: 1000,
      pulseDigest: { conclusionLines: [], blockerReason: "返答待ち", options: [] },
    });
    const resolvedItem = applyTurnSummaryToSession(stuckItem, {
      summaryLine: "実装を完了しました",
      conclusionLines: ["修正完了"],
      summarizedBy: "軽量LLM",
      needsHuman: false,
      finalStatus: "completed",
      requestedAt: 1100,
      appliedAt: 1200,
    });
    expect(resolvedItem.stage).toBe("in_review");
    expect(resolvedItem.health).toBe("ready_for_review");
    expect(resolvedItem.needsHuman).toBe(false);
    expect(resolvedItem.needsHumanAt).toBe(1200);
    expect(resolveSessionBadge(resolvedItem).badgeText).toBe("レビュー可");

    // Raises ready_for_review -> needs_decision (返答待ち) but never moves in_review left
    const reviewItem = makeSubItem({
      stage: "in_review",
      health: "ready_for_review",
      additions: 10,
      lastAgentEventAt: 1000,
    });
    const questionItem = applyTurnSummaryToSession(reviewItem, {
      summaryLine: "方針確認待ち",
      conclusionLines: ["確認事項あり"],
      summarizedBy: "軽量LLM",
      blockerReason: "返答待ち: どちらにしますか？",
      needsHuman: true,
      finalStatus: "completed",
      requestedAt: 1100,
      appliedAt: 1200,
    });
    expect(questionItem.stage).toBe("in_review");
    expect(questionItem.health).toBe("needs_decision");
    expect(questionItem.needsHuman).toBe(true);
    expect(questionItem.needsHumanAt).toBe(1200);
    expect(resolveSessionBadge(questionItem).badgeText).toBe("返答待ち");

    // Preserves pendingApproval and failed error even when needsHuman=false
    const approvalItem = makeSubItem({
      stage: "in_progress",
      health: "needs_decision",
      additions: 4,
      lastAgentEventAt: 1000,
      pendingApproval: { id: "ap-1", command: "rm -rf dist", riskLevel: "high", reason: "confirm" },
    });
    const afterApprovalSummary = applyTurnSummaryToSession(approvalItem, {
      summaryLine: "コマンド承認待ち",
      conclusionLines: [],
      summarizedBy: "軽量LLM",
      needsHuman: false,
      finalStatus: "awaiting_approval",
      requestedAt: 1100,
      appliedAt: 1200,
    });
    expect(afterApprovalSummary.stage).toBe("in_progress");
    expect(afterApprovalSummary.health).toBe("needs_decision");
    expect(resolveSessionBadge(afterApprovalSummary).badgeText).toBe("承認待ち");

    const failedQuick = makeQuickSession({
      stage: "in_progress",
      status: "needs_decision",
      lastAgentEventAt: 1000,
    });
    const afterFailedSummary = applyTurnSummaryToSession(failedQuick, {
      summaryLine: "実行に失敗しました",
      conclusionLines: [],
      summarizedBy: "軽量LLM",
      needsHuman: false,
      finalStatus: "failed",
      requestedAt: 1100,
      appliedAt: 1200,
    });
    expect(afterFailedSummary.stage).toBe("in_progress");
    expect(afterFailedSummary.status).toBe("needs_decision");

    // Manual re-summary without finalStatus only updates text and needsHuman/needsHumanAt
    const manualResummary = applyTurnSummaryToSession(reviewItem, {
      summaryLine: "手動要約テキスト",
      conclusionLines: ["手動要約"],
      summarizedBy: "軽量LLM",
      needsHuman: true,
      requestedAt: 1100,
      appliedAt: 1300,
    });
    expect(manualResummary.stage).toBe("in_review");
    expect(manualResummary.health).toBe("ready_for_review");
    expect(manualResummary.stateSummary).toBe("手動要約テキスト");
    expect(manualResummary.needsHuman).toBe(true);
    expect(manualResummary.needsHumanAt).toBe(1300);
  });

  it("ignores stale turn summary if session is running or a newer turn started", () => {
    const runningQuick = makeQuickSession({
      stage: "in_progress",
      status: "running",
      summary: "実行中...",
      lastAgentEventAt: 1000,
    });
    const afterRunning = applyTurnSummaryToSession(runningQuick, {
      summaryLine: "古い要約",
      conclusionLines: ["古い"],
      summarizedBy: "軽量LLM",
      needsHuman: true,
      finalStatus: "completed",
      requestedAt: 1100,
      appliedAt: 1200,
    });
    expect(afterRunning).toBe(runningQuick);

    const newerTurnItem = makeSubItem({
      stage: "in_progress",
      health: "ready_for_review",
      stateSummary: "新しいターン完了",
      lastAgentEventAt: 2000,
    });
    const afterStaleSummary = applyTurnSummaryToSession(newerTurnItem, {
      summaryLine: "前のターンの要約",
      conclusionLines: ["古い"],
      summarizedBy: "軽量LLM",
      needsHuman: true,
      finalStatus: "completed",
      requestedAt: 1500,
      appliedAt: 2500,
    });
    expect(afterStaleSummary).toBe(newerTurnItem);
  });

  it("shows 返答待ち for Goal needs_input even when stale needsHuman=false remains", () => {
    const item = makeSubItem({
      stage: "in_progress",
      health: "needs_decision",
      needsHuman: false,
      needsHumanAt: 1000,
      lastAgentEventAt: 2000,
    });
    const badge = resolveSessionBadge({
      ...item,
      managedStatus: "needs_input",
    });
    expect(badge.stopReason).toBe("needs_input");
    expect(badge.badgeText).toBe("返答待ち");
  });

  it("keeps 返答待ち in in_progress when summary needsHuman is undefined, and advances when explicitly false", () => {
    const questionWithDiff = makeSubItem({
      stage: "in_progress",
      health: "needs_decision",
      additions: 12,
      deletions: 2,
      lastAgentEventAt: 1000,
      needsHuman: false,
      needsHumanAt: 900,
      sessionLogs: [
        { id: "u1", role: "user", timestamp: "", content: "実装して" },
        { id: "a1", role: "assistant", timestamp: "", content: "どちらの方式を採用しますか？" },
      ],
    });

    // Undetermined summary (needs_human: null / omitted) clears old needsHuman and falls back to logs
    const afterUndetermined = applyTurnSummaryToSession(questionWithDiff, {
      summaryLine: "実装中 (+12 -2 · 未検証)",
      conclusionLines: ["決定論的要約"],
      summarizedBy: "ローカル",
      needsHuman: undefined,
      finalStatus: "completed",
      requestedAt: 1100,
      appliedAt: 1200,
    });
    expect(afterUndetermined.stage).toBe("in_progress");
    expect(afterUndetermined.health).toBe("needs_decision");
    expect(afterUndetermined.needsHuman).toBeUndefined();
    expect(afterUndetermined.needsHumanAt).toBeUndefined();
    expect(resolveSessionBadge(afterUndetermined).badgeText).toBe("返答待ち");

    // Explicit needsHuman: false overrides log heuristic and advances to in_review + レビュー可
    const afterExplicitFalse = applyTurnSummaryToSession(afterUndetermined, {
      summaryLine: "実装完了",
      conclusionLines: ["質問ではない"],
      summarizedBy: "軽量LLM",
      needsHuman: false,
      finalStatus: "completed",
      requestedAt: 1300,
      appliedAt: 1400,
    });
    expect(afterExplicitFalse.stage).toBe("in_review");
    expect(afterExplicitFalse.health).toBe("ready_for_review");
    expect(afterExplicitFalse.needsHuman).toBe(false);
    expect(afterExplicitFalse.needsHumanAt).toBe(1400);
    expect(resolveSessionBadge(afterExplicitFalse).badgeText).toBe("レビュー可");
  });

  it("places screenshot-style cards into in_review with diff or attention without diff", () => {
    const withDiff = makeSubItem({
      stage: "in_progress",
      health: "ready_for_review",
      stateSummary: "CLI実行完了・差分確認可能",
      additions: 12,
      deletions: 3,
      sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: "fix" }],
    });
    expect(resolveSubItemStage(withDiff)).toBe("in_review");
    const withDiffPlacement = resolveSubItemPlacement(withDiff);
    expect(withDiffPlacement.lane).toBe("in_review");
    expect(withDiffPlacement.badge.badgeText).toBe("レビュー可");

    const withoutDiff = makeSubItem({
      stage: "in_progress",
      health: "ready_for_review",
      stateSummary: "CLI実行完了・差分確認可能",
      additions: 0,
      deletions: 0,
      sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: "check" }],
    });
    expect(resolveSubItemStage(withoutDiff)).toBe("in_progress");
    const withoutDiffPlacement = resolveSubItemPlacement(withoutDiff);
    expect(withoutDiffPlacement.lane).toBe("attention");
    expect(withoutDiffPlacement.badge.badgeText).toBe("確認待ち");
    expect(withoutDiffPlacement.badge.isAttention).toBe(true);
  });

  it("places running, untouched in_progress, and all stopped reasons accurately", () => {
    const running = makeSubItem({ stage: "in_progress", health: "running_in_worktree" });
    expect(resolveSubItemPlacement(running).lane).toBe("in_progress");
    expect(resolveSubItemPlacement(running).badge.badgeText).toBe("自走中");

    const untouched = makeSubItem({
      stage: "in_progress",
      health: "ready_for_review",
      stateSummary: "Worktree準備完了",
      sessionLogs: [],
    });
    expect(resolveSubItemPlacement(untouched).lane).toBe("in_progress");
    expect(resolveSubItemPlacement(untouched).badge.badgeText).toBe("指示待ち");

    const cases: Array<{ item: EpicSubItem; expectedBadge: string }> = [
      {
        item: makeSubItem({ stage: "in_progress", health: "needs_decision", needsHuman: true }),
        expectedBadge: "返答待ち",
      },
      {
        item: makeSubItem({
          stage: "in_progress",
          health: "needs_decision",
          pendingApproval: { id: "ap-1", command: "rm -rf tmp", riskLevel: "high", reason: "danger" },
        }),
        expectedBadge: "承認待ち",
      },
      {
        item: makeSubItem({
          stage: "in_progress",
          health: "needs_decision",
          sessionLogs: [{ id: "e1", role: "tool", timestamp: "", content: "exit 1", isError: true }],
        }),
        expectedBadge: "エラー停止",
      },
      {
        item: makeSubItem({
          stage: "in_progress",
          health: "needs_decision",
          sessionLogs: [{ id: "e1", role: "tool", timestamp: "", content: "429 rate_limit", isError: true }],
        }),
        expectedBadge: "制限待ち",
      },
      {
        item: makeSubItem({
          stage: "in_progress",
          health: "needs_decision",
          stateSummary: "実行状態を確認できません（接続を確認）",
        }),
        expectedBadge: "接続確認中",
      },
      {
        item: makeSubItem({ stage: "in_progress", health: "needs_decision" }),
        expectedBadge: "確認待ち",
      },
    ];

    for (const c of cases) {
      const placement = resolveSubItemPlacement(c.item);
      expect(placement.lane).toBe("attention");
      expect(placement.badge.badgeText).toBe(c.expectedBadge);
      expect(placement.badge.isAttention).toBe(true);
    }
  });

  it("keeps in_review cards in in_review on CI failure or follow-up turn start", () => {
    const ciFailedReview = makeSubItem({
      stage: "in_review",
      health: "draft_ci_failed",
      additions: 10,
    });
    const ciPlacement = resolveSubItemPlacement(ciFailedReview);
    expect(ciPlacement.lane).toBe("in_review");
    expect(ciPlacement.badge.badgeText).toBe("CI失敗");

    const storedInProgressWithDiff = makeSubItem({
      stage: "in_progress",
      health: "ready_for_review",
      additions: 10,
    });
    const nextRunStage = resolveRunStartStage(resolveSubItemStage(storedInProgressWithDiff));
    expect(nextRunStage).toBe("in_review");

    const runningFollowUp = resolveBoardPlacement({
      ...storedInProgressWithDiff,
      stage: nextRunStage,
      health: "running_in_worktree",
    });
    expect(runningFollowUp.lane).toBe("in_review");
    expect(runningFollowUp.badge.badgeText).toBe("自走中");
  });

  it("evaluates kanban drops consistently with board placement", () => {
    const todoItem = makeSubItem({ stage: "todo", health: "ready_for_review", sessionLogs: [] });
    const todoToInProgress = evaluateKanbanDrop({ existing: todoItem, targetLane: "in_progress" });
    expect(todoToInProgress.accepted).toBe(true);
    expect(todoToInProgress.resultingLane).toBe("in_progress");
    expect(todoToInProgress.updatedItem?.stateSummary).toBe("Worktree準備完了");
    if (todoToInProgress.updatedItem) {
      expect(resolveSubItemPlacement(todoToInProgress.updatedItem).badge.badgeText).toBe("指示待ち");
    }

    const directToAttention = evaluateKanbanDrop({ existing: todoItem, targetLane: "attention" });
    expect(directToAttention.accepted).toBe(false);
    expect(directToAttention.resultingLane).toBe("todo");
    expect(directToAttention.toastMessage).toContain("未着手");

    const approvalItem = makeSubItem({
      stage: "in_progress",
      health: "needs_decision",
      pendingApproval: { id: "ap-2", command: "git push", riskLevel: "high", reason: "confirm" },
    });
    const blockedReviewDrop = evaluateKanbanDrop({ existing: approvalItem, targetLane: "in_review" });
    expect(blockedReviewDrop.accepted).toBe(false);
    expect(blockedReviewDrop.resultingLane).toBe("attention");
    expect(blockedReviewDrop.toastMessage).toContain("要対応");

    const questionItem = makeSubItem({
      stage: "in_progress",
      health: "needs_decision",
      needsHuman: true,
      needsHumanAt: 1000,
      additions: 5,
    });
    const resolvedDrop = evaluateKanbanDrop({ existing: questionItem, targetLane: "in_review" });
    expect(resolvedDrop.accepted).toBe(true);
    expect(resolvedDrop.resultingLane).toBe("in_review");
    expect(resolvedDrop.updatedItem?.health).toBe("ready_for_review");
    expect(resolvedDrop.updatedItem?.needsHuman).toBeUndefined();
    expect(resolvedDrop.updatedItem?.needsHumanAt).toBeUndefined();

    const ciItem = makeSubItem({
      stage: "in_review",
      health: "draft_ci_failed",
      additions: 5,
    });
    const ciStayDrop = evaluateKanbanDrop({ existing: ciItem, targetLane: "in_review" });
    expect(ciStayDrop.accepted).toBe(true);
    expect(ciStayDrop.updatedItem?.health).toBe("draft_ci_failed");
  });

  it("classifies epics and quick sessions into overview groups and lane counts consistently", () => {
    // 1. All active sessions stopped -> attention (not in_progress)
    const allStoppedEpic = makeEpic([
      makeSubItem({ id: "s1", stage: "in_progress", health: "needs_decision", needsHuman: true }),
      makeSubItem({
        id: "s2",
        stage: "in_progress",
        health: "ready_for_review",
        stateSummary: "CLI実行完了・差分確認可能",
        additions: 0,
        deletions: 0,
        sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: "check" }],
      }),
    ]);
    expect(resolveEpicOverviewGroup(allStoppedEpic)).toBe("attention");
    expect(countEpicPlacements(allStoppedEpic)).toEqual({
      total: 2,
      todo: 0,
      inProgress: 0,
      attention: 2,
      inReview: 0,
      done: 0,
    });
    expect(resolveEpicAggregateBadge(allStoppedEpic).badgeText).toBe("要対応 2件");
    expect(countEpicAttentionItems(allStoppedEpic)).toBe(2);
    expect(getEpicStatusCategoryUnified(allStoppedEpic)).toBe("attention");

    // 2. Mixed stopped + running -> attention
    const mixedEpic = makeEpic([
      makeSubItem({ id: "s1", stage: "in_progress", health: "running_in_worktree" }),
      makeSubItem({ id: "s2", stage: "in_progress", health: "needs_decision", needsHuman: true }),
    ]);
    expect(resolveEpicOverviewGroup(mixedEpic)).toBe("attention");
    expect(countEpicPlacements(mixedEpic)).toEqual({
      total: 2,
      todo: 0,
      inProgress: 1,
      attention: 1,
      inReview: 0,
      done: 0,
    });

    // 3. Only working sessions (running or untouched in_progress) -> in_progress
    const runningOnlyEpic = makeEpic([
      makeSubItem({ id: "s1", stage: "in_progress", health: "running_in_worktree" }),
      makeSubItem({
        id: "s2",
        stage: "in_progress",
        health: "ready_for_review",
        stateSummary: "Worktree準備完了",
        sessionLogs: [],
      }),
    ]);
    expect(resolveEpicOverviewGroup(runningOnlyEpic)).toBe("in_progress");
    expect(getEpicStatusCategoryUnified(runningOnlyEpic)).toBe("running");

    // 4. Quick sessions follow the exact same rules
    expect(
      resolveQuickOverviewGroup(
        makeQuickSession({ stage: "in_progress", status: "needs_decision", needsHuman: true })
      )
    ).toBe("attention");
    expect(
      resolveQuickOverviewGroup(
        makeQuickSession({ stage: "in_progress", status: "running" })
      )
    ).toBe("in_progress");
    expect(
      resolveQuickOverviewGroup(
        makeQuickSession({ stage: "in_progress", status: "idle", additions: 5 })
      )
    ).toBe("in_review");
    expect(
      resolveQuickOverviewGroup(
        makeQuickSession({ stage: "todo", status: "idle" })
      )
    ).toBe("todo");
    expect(
      resolveQuickOverviewGroup(
        makeQuickSession({ stage: "done", status: "done" })
      )
    ).toBe("done");
  });

  it("places ghost-running demoted sessions into in_review with diff or attention without diff", () => {
    const ghostEpic = makeEpic([
      makeSubItem({
        id: "ghost-diff",
        stage: "in_progress",
        health: "running_in_worktree",
        additions: 12,
        sessionLogs: [{ id: "u1", role: "user", timestamp: "", content: "実装して" }],
      }),
      makeSubItem({
        id: "ghost-nodiff",
        stage: "in_progress",
        health: "running_in_worktree",
        additions: 0,
        deletions: 0,
        sessionLogs: [{ id: "u2", role: "user", timestamp: "", content: "調査して" }],
      }),
    ]);
    const demotedEpics = demoteGhostEpicItems([ghostEpic], new Set(["ghost-diff", "ghost-nodiff"]));
    const [diffItem, noDiffItem] = demotedEpics[0].items;
    expect(resolveSubItemPlacement(diffItem).lane).toBe("in_review");
    const noDiffPlacement = resolveSubItemPlacement(noDiffItem);
    expect(noDiffPlacement.lane).toBe("attention");
    expect(noDiffPlacement.badge.badgeText).toBe("確認待ち");

    const demotedQuicks = demoteGhostQuickSessions(
      [
        makeQuickSession({
          id: "q-diff",
          stage: "in_progress",
          status: "running",
          additions: 5,
          sessionLogs: [{ id: "u3", role: "user", timestamp: "", content: "修正して" }],
        }),
        makeQuickSession({
          id: "q-nodiff",
          stage: "in_progress",
          status: "running",
          additions: 0,
          deletions: 0,
          sessionLogs: [{ id: "u4", role: "user", timestamp: "", content: "確認して" }],
        }),
      ],
      new Set(["q-diff", "q-nodiff"])
    );
    expect(resolveQuickSessionPlacement(demotedQuicks[0]).lane).toBe("in_review");
    const quickNoDiffPlacement = resolveQuickSessionPlacement(demotedQuicks[1]);
    expect(quickNoDiffPlacement.lane).toBe("attention");
    expect(quickNoDiffPlacement.badge.badgeText).toBe("確認待ち");
  });
});

describe("resolvePlacementDotClass", () => {
  it("colors an approval-waiting sub-item as needing attention even when raw health looks reviewable", () => {
    const sub = makeSubItem({
      stage: "in_progress",
      health: "ready_for_review",
      additions: 10,
      modifiedFiles: ["db/m.sql"],
      pendingApproval: { requestId: "r1", commandOrTool: "Bash: migrate", reason: "DB 変更" },
    });
    const placement = resolveSubItemPlacement(sub);
    expect(placement.lane).toBe("attention");
    expect(resolvePlacementDotClass(placement)).toBe("needs_decision");
  });

  it("uses the todo color for the todo lane and the done color after merge", () => {
    expect(resolvePlacementDotClass(resolveSubItemPlacement(makeSubItem({ stage: "todo" })))).toBe("todo");
    expect(
      resolvePlacementDotClass(resolveSubItemPlacement(makeSubItem({ stage: "done", health: "merged_unreleased" })))
    ).toBe("merged_unreleased");
  });

  it("colors a quick session from its placement instead of the raw status field", () => {
    const qs = makeQuickSession({
      stage: "in_progress",
      status: "idle",
      pendingApproval: { requestId: "r2", commandOrTool: "Bash: rm", reason: "削除" },
    });
    expect(resolvePlacementDotClass(resolveQuickSessionPlacement(qs))).toBe("needs_decision");
  });
});
