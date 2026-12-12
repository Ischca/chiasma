import { describe, expect, it } from "bun:test";
import {
  WORKTREE_RECLAIM_IDLE_MS,
  buildWorktreeReclaimRequest,
  collectWorktreeReclaimTargets,
  type WorktreeReclaimInput,
} from "../src/lib/worktreeReclaim";
import type {
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  LinkedPrInfo,
  QuickStandaloneSession,
} from "../src/types/kanban";

const NOW = 1_797_000_000_000;
const RECENT = NOW - 60_000;
const LONG_AGO = NOW - WORKTREE_RECLAIM_IDLE_MS - 1;
const wt = (name: string) => `/repo/.worktrees/${name}`;

const pr = (number: number, state: string): LinkedPrInfo => ({
  number,
  url: `https://github.com/o/r/pull/${number}`,
  state,
  isDraft: false,
});
const quick = (id: string, overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession => ({
  id,
  title: id,
  agent: "claude_code",
  status: "idle",
  worktreeBranch: `feat/${id}`,
  worktreePath: wt(id),
  updatedAtRank: RECENT,
  pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
  ...overrides,
});
const sub = (id: string, overrides: Partial<EpicSubItem> = {}): EpicSubItem =>
  ({
    id,
    title: id,
    health: "ready_for_review",
    stage: "in_progress",
    worktreeBranch: `feat/${id}`,
    worktreePath: wt(id),
    updatedAtRank: RECENT,
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  }) as EpicSubItem;
const epic = (items: EpicSubItem[]): EpicGroup =>
  ({ id: "e1", name: "E", epicBranch: "main", items, changes: [] }) as unknown as EpicGroup;
const capsule = (sessionId: string, worktreePath: string): CompressedSessionCapsuleItem => ({
  sessionId,
  kind: "session",
  title: sessionId,
  agent: "claude_code",
  worktreeBranch: `feat/${sessionId}`,
  worktreePath,
  compressionReason: "手動アーカイブ",
  conclusionLines: [],
  compressedAt: "たった今",
});

const collect = (overrides: Partial<WorktreeReclaimInput>) =>
  collectWorktreeReclaimTargets({
    epics: [],
    quickSessions: [],
    capsules: [],
    protectedSessionIds: new Set(),
    now: NOW,
    ...overrides,
  });
const summary = (input: Partial<WorktreeReclaimInput>) =>
  collect(input).map((t) => `${t.sessionId}:${t.reason}`);

describe("collectWorktreeReclaimTargets", () => {
  it("完了したセッションのワークツリーを対象にする", () => {
    expect(
      summary({
        quickSessions: [
          quick("q-done", { status: "done" }),
          quick("q-merged", { linkedPrs: [pr(3, "MERGED")] }),
          quick("q-open-pr", { linkedPrs: [pr(4, "OPEN")] }),
        ],
        epics: [epic([sub("s-done", { stage: "done" }), sub("s-merged", { health: "merged_unreleased" })])],
      })
    ).toEqual(["q-done:done", "q-merged:done", "s-done:done", "s-merged:done"]);
  });

  it("アーカイブ済みのセッションと Epic の各セッションを対象にする", () => {
    const archivedEpic: CompressedSessionCapsuleItem = {
      ...capsule("e-archived", wt("e-first")),
      kind: "epic",
      originalEpic: epic([sub("e-first"), sub("e-second")]),
    };
    expect(summary({ capsules: [capsule("q-archived", wt("q-archived")), archivedEpic] })).toEqual([
      "q-archived:archived",
      "e-first:archived",
      "e-second:archived",
    ]);
  });

  it("完了していなくても、長く更新のないセッションは対象にする", () => {
    expect(
      summary({
        quickSessions: [quick("q-stale", { updatedAtRank: LONG_AGO }), quick("q-recent")],
        epics: [epic([sub("s-stale", { updatedAtRank: undefined, createdAtRank: LONG_AGO })])],
      })
    ).toEqual(["q-stale:idle", "s-stale:idle"]);
  });

  it("実行中・判断待ち・表示中・ピン留めのセッションは対象にしない", () => {
    const stale = { updatedAtRank: LONG_AGO };
    expect(
      summary({
        quickSessions: [
          quick("q-running", { ...stale, status: "running" }),
          quick("q-streaming", { ...stale, streamPid: 42 }),
          quick("q-decision", { ...stale, status: "needs_decision" }),
          quick("q-pinned", { status: "done", pinned: true }),
          quick("q-selected", { status: "done" }),
        ],
        epics: [
          epic([
            sub("s-running", { ...stale, health: "running_in_worktree" }),
            sub("s-conflict", { ...stale, health: "draft_conflict" }),
            sub("s-ci", { ...stale, health: "draft_ci_failed" }),
            sub("s-orchestrating", stale),
          ]),
        ],
        managedRunStates: { "orchestrator:s-orchestrating": "executing_subtask" },
        protectedSessionIds: new Set(["q-selected"]),
      })
    ).toEqual([]);
  });

  it("開いている PR が紐付いたセッションは、長く更新がなくても対象にしない", () => {
    expect(
      summary({
        quickSessions: [
          quick("q-open-pr", { updatedAtRank: LONG_AGO, linkedPrs: [pr(5, "OPEN")] }),
          quick("q-done-open-pr", { status: "done", linkedPrs: [pr(6, "OPEN")] }),
          quick("q-closed-pr", { updatedAtRank: LONG_AGO, linkedPrs: [pr(7, "CLOSED")] }),
        ],
        epics: [epic([sub("s-open-pr", { updatedAtRank: LONG_AGO, linkedPrs: [pr(8, "OPEN")] })])],
      })
    ).toEqual(["q-closed-pr:idle"]);
  });

  it("開いたままのほかのセッションが使うワークツリーは、完了やアーカイブがあっても対象にしない", () => {
    const shared = wt("shared");
    expect(
      summary({
        quickSessions: [quick("q-done", { status: "done", worktreePath: shared }), quick("q-active", { worktreePath: shared })],
        capsules: [capsule("q-archived", shared)],
      })
    ).toEqual([]);
  });

  it("リポジトリ直下で動くセッションや、パスのないセッションは対象にしない", () => {
    expect(
      summary({
        quickSessions: [quick("q-root", { status: "done", worktreePath: "/repo" }), quick("q-none", { status: "done", worktreePath: undefined })],
        capsules: [capsule("q-root-archived", "/repo"), capsule("q-empty", "")],
      })
    ).toEqual([]);
  });

  it("同じワークツリーは一度だけ送る", () => {
    const targets = collect({
      quickSessions: [quick("q-done", { status: "done" })],
      capsules: [capsule("q-old-capsule", `${wt("q-done")}/`)],
    });
    expect(targets).toEqual([{ sessionId: "q-done", worktreePath: wt("q-done"), reason: "done" }]);
  });
});

describe("buildWorktreeReclaimRequest", () => {
  it("ブリッジの形に合わせてセッション ID とパスを送る", () => {
    expect(
      buildWorktreeReclaimRequest([{ sessionId: "q1", worktreePath: wt("q1"), reason: "done" }])
    ).toEqual({ targets: [{ session_id: "q1", worktree_path: wt("q1") }] });
  });
});
