import { describe, expect, test } from "bun:test";
import { repoPathFromWorktreePath, resolveRunTargetRepoPath } from "../src/lib/sessionRepoTarget";
import { resolveProjectSessionRepoPath } from "../src/lib/projectSwitchHelpers";

describe("resolveRunTargetRepoPath", () => {
  const base = { fallbackRepoPath: "/repo/new" };

  test("既存セッションは自分のリポジトリ（worktree由来）を使う", () => {
    expect(
      resolveRunTargetRepoPath({
        ...base,
        isExistingSession: true,
        sessionWorktreePath: "/repo/old/.worktrees/session-1",
      })
    ).toBe("/repo/old");
  });

  test("記録済み repoPath を優先する", () => {
    expect(
      resolveRunTargetRepoPath({
        ...base,
        isExistingSession: true,
        sessionRepoPath: "/repo/rec",
        sessionWorktreePath: "/repo/old/.worktrees/x",
      })
    ).toBe("/repo/rec");
  });

  test("新規セッションはフォールバック（アクティブプロジェクトの送信先）を使う", () => {
    expect(resolveRunTargetRepoPath({ ...base, isExistingSession: false })).toBe("/repo/new");
  });

  test("パスを導けない既存セッションは新規と同じ扱い", () => {
    expect(resolveRunTargetRepoPath({ ...base, isExistingSession: true })).toBe("/repo/new");
  });

  test("フォールバックも空なら undefined", () => {
    expect(resolveRunTargetRepoPath({ fallbackRepoPath: "", isExistingSession: false })).toBeUndefined();
  });
});

describe("repoPathFromWorktreePath", () => {
  test("worktree でなければ undefined", () => {
    expect(repoPathFromWorktreePath("/repo/a")).toBeUndefined();
    expect(repoPathFromWorktreePath(undefined)).toBeUndefined();
  });
});

describe("プロジェクト切り替えと明示的な選択", () => {
  const a = { primaryRepoPath: "/repo/a", linkedRepoPaths: ["/repo/a-linked"] };
  const b = { primaryRepoPath: "/repo/b", linkedRepoPaths: [] as string[] };

  test("別プロジェクトに切り替えて戻っても、連携リポジトリの明示的な選択が残る", () => {
    const selected = "/repo/a-linked";
    const onB = resolveProjectSessionRepoPath(b, selected);
    expect(onB).toBe("/repo/b");
    const backOnA = resolveProjectSessionRepoPath(a, selected);
    expect(backOnA).toBe("/repo/a-linked");
    expect(resolveRunTargetRepoPath({ fallbackRepoPath: backOnA, isExistingSession: false })).toBe(
      "/repo/a-linked"
    );
  });
});
