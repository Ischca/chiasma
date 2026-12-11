import { describe, expect, it } from "bun:test";
import {
  LINKED_WORK_FOCUS_MIN_GAP_MS,
  LINKED_WORK_TICK_MIN_GAP_MS,
  applyPrsByNumberToCapsule,
  applyPrsByNumberToEpic,
  applyPrsByNumberToList,
  applyPrsByNumberToQuickSession,
  buildLinkedWorkWatchRequest,
  collectOpenLinkedPrNumbers,
  parsePrsByNumberResponse,
  selectLinkedWorkWatchTargets,
  shouldRunLinkedWorkWatch,
} from "../src/lib/linkedWorkWatch";
import { resolveCapsuleFinalStatus } from "../src/lib/archiveCapsuleStatus";
import type {
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  LinkedIssueInfo,
  LinkedPrInfo,
  QuickStandaloneSession,
} from "../src/types/kanban";
import type { SyncedPrByBranchEntry } from "../src/lib/githubPullRequests";

const pr = (number: number, state = "OPEN"): LinkedPrInfo => ({
  number,
  url: `https://github.com/o/r/pull/${number}`,
  state,
  isDraft: false,
});
const issue = (number: number, state = "OPEN"): LinkedIssueInfo => ({
  number,
  url: `https://github.com/o/r/issues/${number}`,
  state,
});
const quick = (id: string, overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession => ({
  id,
  title: id,
  agent: "claude_code",
  status: "idle",
  worktreeBranch: `feat/${id}`,
  pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
  ...overrides,
});
const sub = (id: string, overrides: Partial<EpicSubItem> = {}): EpicSubItem =>
  ({
    id,
    title: id,
    agent: "claude_code",
    health: "ready_for_review",
    stage: "in_review",
    worktreeBranch: `feat/${id}`,
    prOrIssueCode: "",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  }) as EpicSubItem;
const epic = (items: EpicSubItem[]): EpicGroup =>
  ({ id: "e1", name: "E", epicBranch: "main", items, changes: [] }) as unknown as EpicGroup;
const entry = (number: number, state: string): SyncedPrByBranchEntry => ({
  number,
  title: "",
  url: `https://github.com/o/r/pull/${number}`,
  state,
  isDraft: false,
  reviewDecision: "",
  closingIssues: [],
});
const byNumber = (...es: SyncedPrByBranchEntry[]) => new Map(es.map((e) => [e.number, e]));

describe("selectLinkedWorkWatchTargets", () => {
  it("開いた PR が紐付いた未完了のセッションを含む", () => {
    const t = selectLinkedWorkWatchTargets([epic([sub("s1", { linkedPrs: [pr(11)] })])], [
      quick("q1", { linkedPrs: [pr(12)] }),
    ]);
    expect(t.prNumbers.sort()).toEqual([11, 12]);
    expect(t.issueNumbers).toEqual([]);
  });

  it("PR がなく開いた Issue だけが紐付いたセッションを含む", () => {
    const t = selectLinkedWorkWatchTargets([], [quick("q1", { linkedIssues: [issue(7), issue(8, "CLOSED")] })]);
    expect(t).toEqual({ prNumbers: [], issueNumbers: [7] });
  });

  it("PR があれば Issue は見ない（PR だけで完了が決まる）", () => {
    const t = selectLinkedWorkWatchTargets([], [
      quick("q1", { linkedPrs: [pr(3)], linkedIssues: [issue(7)] }),
    ]);
    expect(t).toEqual({ prNumbers: [3], issueNumbers: [] });
  });

  it("完了済みのセッションは除く", () => {
    const done = quick("q1", { linkedPrs: [pr(3, "MERGED")] });
    const closedIssue = quick("q2", { linkedIssues: [issue(5, "CLOSED")] });
    expect(selectLinkedWorkWatchTargets([], [done, closedIssue])).toEqual({ prNumbers: [], issueNumbers: [] });
  });

  it("PR 自動対応が OPEN の PR を監視中のセッションは除く", () => {
    const watched = quick("q1", {
      linkedPrs: [pr(3)],
      prAutopilot: { mode: "watch", state: {} },
    } as Partial<QuickStandaloneSession>);
    const off = quick("q2", { linkedPrs: [pr(4)] });
    expect(selectLinkedWorkWatchTargets([], [watched, off]).prNumbers).toEqual([4]);
  });
});

describe("buildLinkedWorkWatchRequest", () => {
  const capsule = (original: QuickStandaloneSession): CompressedSessionCapsuleItem => ({
    sessionId: original.id,
    kind: "session",
    title: original.title,
    agent: "claude_code",
    worktreeBranch: original.worktreeBranch,
    worktreePath: "",
    compressionReason: "r",
    conclusionLines: [],
    compressedAt: "たった今",
    originalQuickSession: original,
  });

  it("対象がなければ null（gh を呼ばない）。カプセルだけでは同期しない", () => {
    const cap = capsule(quick("c1", { linkedPrs: [pr(9)] }));
    expect(buildLinkedWorkWatchRequest([], [], [cap])).toBeNull();
    expect(buildLinkedWorkWatchRequest([], [quick("q1")], [cap])).toBeNull();
  });

  it("branches と worktreePaths は空で、カプセルの開いた PR を番号に足す", () => {
    const cap = capsule(quick("c1", { linkedPrs: [pr(9)] }));
    const req = buildLinkedWorkWatchRequest([], [quick("q1", { linkedPrs: [pr(3)] })], [cap]);
    expect(req?.branches).toEqual([]);
    expect(req?.worktreePaths).toEqual([]);
    expect(req?.prNumbers.sort()).toEqual([3, 9]);
  });

  it("全体同期用の番号は、監視から外れたセッションの開いた PR も含む", () => {
    const merged = quick("q0", { linkedPrs: [pr(1, "MERGED")] });
    const watched = quick("q1", { linkedPrs: [pr(3)], prAutopilot: { mode: "watch", state: {} } } as Partial<QuickStandaloneSession>);
    expect(collectOpenLinkedPrNumbers([], [merged, watched], [])).toEqual([3]);
  });
});

describe("shouldRunLinkedWorkWatch", () => {
  const base = { now: 1_000_000, visible: true, focused: true };
  it("ウィンドウに戻ったとき、前回から 60 秒未満なら実行しない", () => {
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "focus", lastRunAt: base.now - (LINKED_WORK_FOCUS_MIN_GAP_MS - 1) })).toBe(false);
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "focus", lastRunAt: base.now - LINKED_WORK_FOCUS_MIN_GAP_MS })).toBe(true);
  });
  it("一度も実行していなければ実行する", () => {
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "focus", lastRunAt: null })).toBe(true);
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "tick", lastRunAt: null })).toBe(true);
  });
  it("定期は 5 分空いていて、見えていてフォーカスがあるときだけ実行する", () => {
    const last = base.now - LINKED_WORK_TICK_MIN_GAP_MS;
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "tick", lastRunAt: last })).toBe(true);
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "tick", lastRunAt: last + 1 })).toBe(false);
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "tick", lastRunAt: last, focused: false })).toBe(false);
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "tick", lastRunAt: last, visible: false })).toBe(false);
    expect(shouldRunLinkedWorkWatch({ ...base, trigger: "focus", lastRunAt: null, visible: false })).toBe(false);
  });
});

describe("parsePrsByNumberResponse", () => {
  it("番号をキーにした PR の状態を読む", () => {
    const m = parsePrsByNumberResponse({ "5": { number: 5, state: "MERGED", url: "u" }, bad: "x" });
    expect(m.get(5)?.state).toBe("MERGED");
    expect(m.size).toBe(1);
    expect(parsePrsByNumberResponse(undefined).size).toBe(0);
  });
});

describe("applyPrsByNumber", () => {
  it("紐付いた PR がマージされたらセッションが完了になる", () => {
    const qs = quick("q1", { linkedPrs: [pr(5)] });
    const next = applyPrsByNumberToQuickSession(qs, byNumber(entry(5, "MERGED")));
    expect(next.stage).toBe("done");
    expect(next.status).toBe("done");
    expect(next.linkedPrs?.[0]?.state).toBe("MERGED");
  });

  it("マージされずに Close されただけでは完了にしない", () => {
    const qs = quick("q1", { linkedPrs: [pr(5)] });
    const next = applyPrsByNumberToQuickSession(qs, byNumber(entry(5, "CLOSED")));
    expect(next.stage).not.toBe("done");
    expect(next.linkedPrs?.[0]?.state).toBe("CLOSED");
  });

  it("紐付いていない番号は無視し、新しい紐付けは足さない", () => {
    const qs = quick("q1", { linkedPrs: [pr(5)] });
    expect(applyPrsByNumberToQuickSession(qs, byNumber(entry(99, "MERGED")))).toBe(qs);
    const none = quick("q2");
    expect(applyPrsByNumberToQuickSession(none, byNumber(entry(5, "MERGED")))).toBe(none);
  });

  it("状態が同じなら同じ参照を返し、再描画を起こさない", () => {
    const list = [quick("q1", { linkedPrs: [pr(5)] })];
    expect(applyPrsByNumberToList(list, (q) => applyPrsByNumberToQuickSession(q, byNumber(entry(5, "OPEN"))))).toBe(list);
  });

  it("Epic の子セッションも番号で更新する", () => {
    const ep = epic([sub("s1", { linkedPrs: [pr(8)] })]);
    const next = applyPrsByNumberToEpic(ep, byNumber(entry(8, "MERGED")));
    expect(next.items[0]?.stage).toBe("done");
    expect(applyPrsByNumberToEpic(ep, byNumber(entry(1, "MERGED")))).toBe(ep);
  });

  it("アーカイブ済みのカプセルは元のセッションを更新し、finalStatus を作り直す", () => {
    const original = quick("q1", { linkedPrs: [pr(5)] });
    const cap: CompressedSessionCapsuleItem = {
      sessionId: "q1",
      kind: "session",
      title: "q1",
      agent: "claude_code",
      worktreeBranch: "feat/q1",
      worktreePath: "",
      compressionReason: "r",
      conclusionLines: [],
      compressedAt: "たった今",
      originalQuickSession: original,
      finalStatus: { tone: "review", label: "レビュー可" } as CompressedSessionCapsuleItem["finalStatus"],
    };
    const next = applyPrsByNumberToCapsule(cap, byNumber(entry(5, "MERGED")));
    expect(next.originalQuickSession?.stage).toBe("done");
    expect(next.finalStatus?.tone).toBe("done");
    expect(resolveCapsuleFinalStatus(next)?.tone).toBe("done");
    expect(applyPrsByNumberToCapsule(cap, byNumber(entry(5, "OPEN")))).toBe(cap);
  });
});
