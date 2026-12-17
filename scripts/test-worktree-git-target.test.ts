import { describe, expect, test } from "bun:test";
import {
  applyMarkPrReadySuccess,
  executeMarkPrReadyRequest,
  findMatchingDraftPr,
  parseMergeCheckResult,
  resolveReadyTargetFromEpics,
  resolveSessionDraftPrNumber,
  validateReadyPrNumberMatch,
  verifyConfirmedMarkPrReady,
} from "../src/lib/worktreeGitTarget";
import type { EpicGroup } from "../src/types/kanban";

describe("parseMergeCheckResult", () => {
  test("accepts valid clean response matching worktree_routes.rs", () => {
    const res = parseMergeCheckResult({
      status: "ok",
      branch: "feat/demo",
      baseBranch: "main",
      has_conflicts: false,
      conflicts: [],
    });
    expect(res).toEqual({ conflicts: [], hasConflicts: false, errorMessage: null });
  });

  test("returns conflicts when valid conflicts are present", () => {
    const res = parseMergeCheckResult({
      status: "ok",
      branch: "feat/demo",
      baseBranch: "main",
      has_conflicts: true,
      conflicts: ["src/a.ts", "src/b.ts"],
    });
    expect(res).toEqual({
      conflicts: ["src/a.ts", "src/b.ts"],
      hasConflicts: true,
      errorMessage: null,
    });
  });

  test("blocks when has_conflicts is true even with empty conflicts", () => {
    const res = parseMergeCheckResult({
      status: "ok",
      has_conflicts: true,
      conflicts: [],
    });
    expect(res.hasConflicts).toBe(true);
    expect(res.errorMessage).toBe("マージコンフリクトが検出されました");
  });

  test("rejects missing has_conflicts or missing conflicts when status is ok", () => {
    for (const payload of [
      { status: "ok" },
      { status: "ok", has_conflicts: false },
      { status: "ok", conflicts: [] },
    ]) {
      const res = parseMergeCheckResult(payload);
      expect(res.hasConflicts).toBe(false);
      expect(res.conflicts).toEqual([]);
      expect(res.errorMessage).toBe("マージコンフリクト確認の応答が不正です");
    }
  });

  test("rejects invalid types for has_conflicts or conflicts", () => {
    for (const payload of [
      { status: "ok", has_conflicts: null, conflicts: [] },
      { status: "ok", has_conflicts: "false", conflicts: [] },
      { status: "ok", has_conflicts: 0, conflicts: [] },
      { status: "ok", has_conflicts: false, conflicts: null },
      { status: "ok", has_conflicts: false, conflicts: "src/a.ts" },
      { status: "ok", has_conflicts: false, conflicts: [123] },
      { status: "ok", has_conflicts: false, conflicts: ["src/a.ts", null] },
    ]) {
      const res = parseMergeCheckResult(payload);
      expect(res.errorMessage).toBe("マージコンフリクト確認の応答が不正です");
    }
  });

  test("rejects HTTP errors, status error, and non-object payloads", () => {
    expect(parseMergeCheckResult(null, false, 500).errorMessage).toBe(
      "マージコンフリクトの確認に失敗しました (HTTP 500)"
    );
    expect(parseMergeCheckResult({ status: "error", error: "git failed" }).errorMessage).toBe(
      "git failed"
    );
    expect(parseMergeCheckResult("bad").errorMessage).toBe(
      "マージコンフリクト確認の応答が不正です"
    );
  });
});

function makeSameTitleEpics(): EpicGroup[] {
  return [
    {
      id: "ep-1",
      name: "Epic 1",
      stage: "in_review",
      epicBranch: "main",
      executedCommandsCount: 0,
      lastCommandPreview: "",
      updatedAtRank: 1,
      createdAtRank: 1,
      mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
      artifacts: [],
      changes: [
        {
          id: "chg-sub-a",
          title: "Same Title",
          repoAndPr: "repo (feat/session-a)",
          sessionId: "sub-a",
          prNumber: 101,
          ciStatus: "draft",
          ciStatusLabel: "Draft",
          readyMarked: false,
        },
        {
          id: "chg-sub-b",
          title: "Same Title",
          repoAndPr: "repo (feat/session-b)",
          sessionId: "sub-b",
          prNumber: 102,
          ciStatus: "draft",
          ciStatusLabel: "Draft",
          readyMarked: false,
        },
      ],
      items: [
        {
          id: "sub-a",
          prOrIssueCode: "",
          title: "Same Title",
          repo: "repo",
          assignedAgent: "claude_code",
          stage: "in_review",
          stateSummary: "",
          nextActionText: "",
          health: "healthy",
          worktreeBranch: "feat/session-a",
          worktreePath: "/tmp/a",
          additions: 0,
          deletions: 0,
          updatedAtRank: 1,
          linkedPr: { number: 101, url: "https://example/101", state: "OPEN", isDraft: true },
        },
        {
          id: "sub-b",
          prOrIssueCode: "",
          title: "Same Title",
          repo: "repo",
          assignedAgent: "claude_code",
          stage: "in_review",
          stateSummary: "",
          nextActionText: "",
          health: "healthy",
          worktreeBranch: "feat/session-b",
          worktreePath: "/tmp/b",
          additions: 0,
          deletions: 0,
          updatedAtRank: 2,
          linkedPr: { number: 102, url: "https://example/102", state: "OPEN", isDraft: true },
        },
      ],
    },
  ];
}

describe("findMatchingDraftPr and resolveReadyTargetFromEpics", () => {
  test("selects session B's draft PR and branch when A and B share the exact same title", () => {
    const epics = makeSameTitleEpics();
    const subB = epics[0]!.items[1]!;
    const draft = findMatchingDraftPr({
      activeEpic: epics[0],
      activeQuickSession: null,
      focusedSubItem: subB,
      branch: "feat/session-b",
    });
    expect(draft?.id).toBe("chg-sub-b");

    const resolved = resolveReadyTargetFromEpics(epics, {
      changeId: draft!.id,
      epicId: "ep-1",
      sessionId: "sub-b",
      branch: "feat/session-b",
      prNumber: 102,
    });
    expect(resolved).toEqual({
      ok: true,
      epicId: "ep-1",
      changeId: "chg-sub-b",
      sessionId: "sub-b",
      prNumber: 102,
      branch: "feat/session-b",
      title: "repo (feat/session-b)",
    });
  });

  test("aborts when target mismatches or cannot be uniquely resolved", () => {
    const epics = makeSameTitleEpics();
    const branchMismatch = resolveReadyTargetFromEpics(epics, {
      changeId: "chg-sub-b",
      epicId: "ep-1",
      sessionId: "sub-b",
      branch: "feat/session-a",
    });
    expect(branchMismatch.ok).toBe(false);

    const sessionMismatch = resolveReadyTargetFromEpics(epics, {
      changeId: "chg-sub-b",
      epicId: "ep-1",
      sessionId: "sub-a",
      branch: "feat/session-b",
    });
    expect(sessionMismatch.ok).toBe(false);

    const prMismatch = resolveReadyTargetFromEpics(epics, {
      changeId: "chg-sub-b",
      epicId: "ep-1",
      sessionId: "sub-b",
      branch: "feat/session-b",
      prNumber: 101,
    });
    expect(prMismatch.ok).toBe(false);
  });

  test("normal success updates linkedPr and linkedPrs consistently via withRefreshedLinkedPr", async () => {
    const epics = makeSameTitleEpics();
    epics[0]!.changes[1]!.prNumber = 202;
    epics[0]!.items[1]!.linkedPr = {
      number: 202,
      url: "https://github.com/Ischca/chiasma/pull/202",
      state: "OPEN",
      isDraft: true,
    };
    epics[0]!.items[1]!.linkedPrs = [epics[0]!.items[1]!.linkedPr];

    const calls: string[] = [];
    const result = await executeMarkPrReadyRequest({
      epics,
      target: {
        changeId: "chg-sub-b",
        epicId: "ep-1",
        sessionId: "sub-b",
        branch: "feat/session-b",
        prNumber: 202,
      },
      postPrReady: async (branch) => {
        calls.push(branch);
        return { ok: true, data: { status: "ok", ghExecuted: true } };
      },
    });

    expect(result.ok).toBe(true);
    expect(calls).toEqual(["feat/session-b"]);
    if (!result.ok) throw new Error("unreachable");

    const next = applyMarkPrReadySuccess(epics, result.resolved);
    const chgA = next[0]!.changes[0]!;
    const chgB = next[0]!.changes[1]!;
    const subA = next[0]!.items[0]!;
    const subB = next[0]!.items[1]!;
    expect(chgA.readyMarked).toBe(false);
    expect(subA.linkedPr?.isDraft).toBe(true);
    expect(chgB.readyMarked).toBe(true);
    expect(chgB.ciStatusLabel).toBe("Ready完了");
    expect(subB.linkedPr?.isDraft).toBe(false);
    expect(subB.linkedPrs?.[0]?.isDraft).toBe(false);
  });

  test("aborts when confirmed PR #202 is swapped to #303, unlinked, or ambiguous without change prNumber", () => {
    const epics = makeSameTitleEpics();
    // 変更エントリに prNumber がなく、セッションが #202 -> #303 に差し替えられた場合
    delete epics[0]!.changes[1]!.prNumber;
    epics[0]!.items[1]!.linkedPr = {
      number: 303,
      url: "https://github.com/Ischca/chiasma/pull/303",
      state: "OPEN",
      isDraft: true,
    };
    epics[0]!.items[1]!.linkedPrs = [epics[0]!.items[1]!.linkedPr];

    const swapped = resolveReadyTargetFromEpics(epics, {
      changeId: "chg-sub-b",
      epicId: "ep-1",
      sessionId: "sub-b",
      branch: "feat/session-b",
      prNumber: 202,
    });
    expect(swapped.ok).toBe(false);

    // 確認した PR がセッションから解除された場合
    epics[0]!.items[1]!.linkedPr = undefined;
    epics[0]!.items[1]!.linkedPrs = [];
    const unlinked = resolveReadyTargetFromEpics(epics, {
      changeId: "chg-sub-b",
      epicId: "ep-1",
      sessionId: "sub-b",
      branch: "feat/session-b",
      prNumber: 202,
    });
    expect(unlinked.ok).toBe(false);

    // 確認時も変更エントリもセッションも PR 番号不明の場合
    const unknown = validateReadyPrNumberMatch({
      expectedPrNumber: undefined,
      changePrNumber: undefined,
      session: epics[0]!.items[1]!,
    });
    expect(unknown.ok).toBe(false);
  });

  test("multiple PRs without change prNumber: refuses primary fallback when ambiguous, and updates only branch-matched PR #202 when uniquely resolved", async () => {
    const epics = makeSameTitleEpics();
    delete epics[0]!.changes[1]!.prNumber;
    const primaryPr = {
      number: 101,
      url: "https://github.com/Ischca/chiasma/pull/101",
      state: "OPEN",
      isDraft: true,
    };
    const secondaryPr = {
      number: 202,
      url: "https://github.com/Ischca/chiasma/pull/202",
      state: "OPEN",
      isDraft: true,
    };
    epics[0]!.items[1]!.linkedPr = primaryPr;
    epics[0]!.items[1]!.linkedPrs = [primaryPr, secondaryPr];

    // 1. 複数 Draft かつブランチ対応不明時は主 PR (#101) へフォールバックせず undefined を返し、実行も中止する
    const ambiguousPr = resolveSessionDraftPrNumber(epics[0]!.changes[1]!, epics[0]!.items[1]!);
    expect(ambiguousPr).toBeUndefined();

    let postCalls = 0;
    const aborted = await executeMarkPrReadyRequest({
      epics,
      target: {
        changeId: "chg-sub-b",
        epicId: "ep-1",
        sessionId: "sub-b",
        branch: "feat/session-b",
        prNumber: ambiguousPr,
      },
      postPrReady: async () => {
        postCalls += 1;
        return { ok: true, data: { status: "ok", ghExecuted: true } };
      },
    });
    expect(aborted.ok).toBe(false);
    expect(postCalls).toBe(0);

    // 2. ブランチ対応で一意に #202 と確定できる場合は、確認時の解決結果をそのまま実行に渡し、実行先と linkedPrs 更新先が一致する
    const prHeadBranches = { 101: "feat/session-a", 202: "feat/session-b" };
    const resolvedPr = resolveSessionDraftPrNumber(epics[0]!.changes[1]!, epics[0]!.items[1]!, {
      branch: "feat/session-b",
      prHeadBranches,
    });
    expect(resolvedPr).toBe(202);

    const executedTargets: Array<{ branch: string; prNumber: number }> = [];
    const result = await executeMarkPrReadyRequest({
      epics,
      target: {
        changeId: "chg-sub-b",
        epicId: "ep-1",
        sessionId: "sub-b",
        branch: "feat/session-b",
        prNumber: resolvedPr,
        prHeadBranches,
      },
      postPrReady: async (branch, prNumber) => {
        executedTargets.push({ branch, prNumber });
        return { ok: true, data: { status: "ok", ghExecuted: true } };
      },
    });
    expect(result.ok).toBe(true);
    expect(executedTargets).toEqual([{ branch: "feat/session-b", prNumber: 202 }]);
    if (!result.ok) throw new Error("unreachable");

    const next = applyMarkPrReadySuccess(epics, result.resolved);
    const subB = next[0]!.items[1]!;
    expect(subB.linkedPr?.number).toBe(101);
    expect(subB.linkedPr?.isDraft).toBe(true);
    expect(subB.linkedPrs?.find((p) => p.number === 101)?.isDraft).toBe(true);
    expect(subB.linkedPrs?.find((p) => p.number === 202)?.isDraft).toBe(false);
  });

  test("API failure or ghExecuted=false leaves epics, changes, linkedPr, and linkedPrs unchanged", async () => {
    const epics = makeSameTitleEpics();
    epics[0]!.changes[1]!.prNumber = 202;
    epics[0]!.items[1]!.linkedPr = {
      number: 202,
      url: "https://github.com/Ischca/chiasma/pull/202",
      state: "OPEN",
      isDraft: true,
    };
    epics[0]!.items[1]!.linkedPrs = [epics[0]!.items[1]!.linkedPr];

    const notExecuted = await executeMarkPrReadyRequest({
      epics,
      target: {
        changeId: "chg-sub-b",
        epicId: "ep-1",
        sessionId: "sub-b",
        branch: "feat/session-b",
        prNumber: 202,
      },
      postPrReady: async () => ({ ok: true, data: { status: "ok", ghExecuted: false } }),
    });
    expect(notExecuted.ok).toBe(false);

    const httpErr = await executeMarkPrReadyRequest({
      epics,
      target: {
        changeId: "chg-sub-b",
        epicId: "ep-1",
        sessionId: "sub-b",
        branch: "feat/session-b",
        prNumber: 202,
      },
      postPrReady: async () => ({ ok: false, statusCode: 500, data: { status: "error", error: "gh failed" } }),
    });
    expect(httpErr.ok).toBe(false);
    expect(epics[0]!.changes[1]!.readyMarked).toBe(false);
    expect(epics[0]!.items[1]!.linkedPr?.isDraft).toBe(true);
    expect(epics[0]!.items[1]!.linkedPrs?.[0]?.isDraft).toBe(true);
  });

  test("aborts when latest branch PR changes, correspondence info is lost, target PR is unlinked leaving other-branch Draft, or PR fetch fails", async () => {
    const epics = makeSameTitleEpics();
    delete epics[0]!.changes[1]!.prNumber;
    const primaryOtherBranchDraft = {
      number: 102,
      url: "https://github.com/Ischca/chiasma/pull/102",
      state: "OPEN",
      isDraft: true,
    };
    const targetDraft = {
      number: 202,
      url: "https://github.com/Ischca/chiasma/pull/202",
      state: "OPEN",
      isDraft: true,
    };
    const subB = epics[0]!.items[1]!;
    subB.linkedPr = primaryOtherBranchDraft;
    subB.linkedPrs = [primaryOtherBranchDraft, targetDraft];

    const confirmedAction = {
      changeId: "chg-sub-b",
      epicId: "ep-1",
      sessionId: "sub-b",
      branch: "feat/session-b",
      prNumber: 202,
    };
    const gitTarget = {
      epicId: "ep-1",
      sessionId: "sub-b",
      branch: "feat/session-b",
    };

    // 1. 対象ブランチの最新取得結果 (#303) が確認済み PR (#202) と異なる場合は中止
    const latestMismatch = verifyConfirmedMarkPrReady({
      action: confirmedAction,
      gitTarget,
      matchingDraftPr: epics[0]!.changes[1]!,
      focusedSubItem: subB,
      prHeadBranches: { 303: "feat/session-b" },
      latestBranchPrNumber: 303,
    });
    expect(latestMismatch.ok).toBe(false);

    // 2. 確認に必要だった対応情報 (prHeadBranches) が失われた場合は中止
    const lostMapping = verifyConfirmedMarkPrReady({
      action: confirmedAction,
      gitTarget,
      matchingDraftPr: epics[0]!.changes[1]!,
      focusedSubItem: subB,
      prHeadBranches: undefined,
    });
    expect(lostMapping.ok).toBe(false);

    // 3. 対象 PR (#202) が解除され別ブランチの Draft (#102) だけが残った場合は中止
    subB.linkedPrs = [primaryOtherBranchDraft];
    const onlyOtherDraftLeft = verifyConfirmedMarkPrReady({
      action: confirmedAction,
      gitTarget,
      matchingDraftPr: epics[0]!.changes[1]!,
      focusedSubItem: subB,
      prHeadBranches: { 102: "feat/session-b-primary" },
    });
    expect(onlyOtherDraftLeft.ok).toBe(false);

    // 3b. 確認前に #202 を解除し #102 だけが残り、prHeadBranches・latestBranchPrNumber とも未設定の場合も誤選択せず中止
    const resolvedWithoutMapping = resolveSessionDraftPrNumber(epics[0]!.changes[1]!, subB, {
      branch: "feat/session-b",
    });
    expect(resolvedWithoutMapping).toBeUndefined();
    let callsWithoutMapping = 0;
    const abortedWithoutMapping = await executeMarkPrReadyRequest({
      epics,
      target: {
        changeId: "chg-sub-b",
        epicId: "ep-1",
        sessionId: "sub-b",
        branch: "feat/session-b",
        prNumber: resolvedWithoutMapping,
      },
      postPrReady: async () => {
        callsWithoutMapping += 1;
        return { ok: true, data: { status: "ok", ghExecuted: true } };
      },
    });
    expect(abortedWithoutMapping.ok).toBe(false);
    expect(callsWithoutMapping).toBe(0);

    // 4. 対象ブランチの PR 取得失敗時は番号有無にかかわらず中止
    epics[0]!.changes[1]!.prNumber = 202;
    subB.linkedPrs = [primaryOtherBranchDraft, targetDraft];
    const fetchFailed = verifyConfirmedMarkPrReady({
      action: confirmedAction,
      gitTarget,
      matchingDraftPr: epics[0]!.changes[1]!,
      focusedSubItem: subB,
      prHeadBranches: { 202: "feat/session-b" },
      latestBranchPrNumber: 202,
      prFetchError: "gh pr view failed",
    });
    expect(fetchFailed.ok).toBe(false);
  });
});
