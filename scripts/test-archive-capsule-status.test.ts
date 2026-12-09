import { describe, expect, it } from "bun:test";
import {
  buildEpicFinalStatus,
  buildQuickFinalStatus,
  resolveCapsuleFinalStatus,
} from "../src/lib/archiveCapsuleStatus";
import type {
  CompressedSessionCapsuleItem,
  EpicGroup,
  EpicSubItem,
  QuickStandaloneSession,
} from "../src/types/kanban";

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

function makeCapsule(
  overrides: Partial<CompressedSessionCapsuleItem> = {}
): CompressedSessionCapsuleItem {
  return {
    sessionId: "q1",
    kind: "session",
    title: "Quick",
    agent: "claude_code",
    worktreeBranch: "feat/q",
    worktreePath: "",
    compressionReason: "r",
    conclusionLines: [],
    compressedAt: "たった今",
    ...overrides,
  };
}

const sub = (overrides: Partial<EpicSubItem> = {}): EpicSubItem =>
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

describe("resolveCapsuleFinalStatus", () => {
  it("finalStatus があればそのまま使い、original* は見ない", () => {
    const cap = makeCapsule({
      finalStatus: { tone: "done", label: "マージ済" },
      originalQuickSession: makeQuick(),
    });
    expect(resolveCapsuleFinalStatus(cap)).toEqual({ tone: "done", label: "マージ済" });
  });

  it("finalStatus がなければ originalQuickSession から求める", () => {
    const cap = makeCapsule({ originalQuickSession: makeQuick({ status: "done" }) });
    expect(resolveCapsuleFinalStatus(cap)).toEqual({ tone: "done", label: "マージ済" });
  });

  it("originalSubItem から求める", () => {
    const cap = makeCapsule({ originalSubItem: sub() });
    expect(resolveCapsuleFinalStatus(cap)?.tone).toBe("review");
  });

  it("実行中だったセッションは自走中ではなく中断", () => {
    const qs = makeQuick({ status: "running" });
    expect(buildQuickFinalStatus(qs)).toEqual({ tone: "interrupted", label: "中断" });
    expect(resolveCapsuleFinalStatus(makeCapsule({ originalQuickSession: qs }))).toEqual({
      tone: "interrupted",
      label: "中断",
    });
  });

  it("finalStatus も original* もなければ表示なし", () => {
    expect(resolveCapsuleFinalStatus(makeCapsule())).toBeNull();
  });

  it("Epic は集計バッジから求め、要対応は件数ラベルを保つ", () => {
    const ep = epic([sub({ health: "draft_conflict" })]);
    const status = buildEpicFinalStatus(ep);
    expect(status.tone).toBe("attention");
    expect(status.label).toContain("要対応");
    expect(resolveCapsuleFinalStatus(makeCapsule({ kind: "epic", originalEpic: ep }))).toEqual(status);
  });

  it("レビュー可の Epic は review", () => {
    expect(buildEpicFinalStatus(epic([sub()])).tone).toBe("review");
  });
});
