import { describe, expect, test } from "bun:test";
import {
  activeProjectRepoPaths,
  repoPathFromWorktreePath,
  resolveRunTargetRepoPath,
} from "../src/lib/sessionRepoTarget";
import { applyInlineSwitchedWorkspace } from "../src/lib/projectSwitchHelpers";
import type { ProjectsPayload } from "../src/types/kanban";

const payloadFor = (primary: string): ProjectsPayload =>
  ({
    activeSpaceId: "s",
    activeProjectId: "p",
    spaces: [],
    projects: [{ id: "p", primaryRepoPath: primary, linkedRepoPaths: ["/repo/linked/"] }],
  }) as unknown as ProjectsPayload;

describe("resolveRunTargetRepoPath", () => {
  const base = {
    selectedRepoPath: "/repo/old",
    projectRepoPaths: ["/repo/new", "/repo/linked/"],
    primaryRepoPath: "/repo/new",
  };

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

  test("新規セッションは、選択がプロジェクト外ならプライマリへ戻す", () => {
    expect(resolveRunTargetRepoPath({ ...base, isExistingSession: false })).toBe("/repo/new");
  });

  test("新規セッションで選択がリンク済みリポジトリ（末尾スラッシュ差）なら尊重する", () => {
    expect(
      resolveRunTargetRepoPath({
        ...base,
        isExistingSession: false,
        selectedRepoPath: "/repo/linked",
      })
    ).toBe("/repo/linked");
  });

  test("パスを導けない既存セッションは新規と同じ扱い", () => {
    expect(resolveRunTargetRepoPath({ ...base, isExistingSession: true })).toBe("/repo/new");
  });
});

describe("repoPathFromWorktreePath / activeProjectRepoPaths", () => {
  test("worktree でなければ undefined", () => {
    expect(repoPathFromWorktreePath("/repo/a")).toBeUndefined();
    expect(repoPathFromWorktreePath(undefined)).toBeUndefined();
  });
  test("プライマリとリンクを返す", () => {
    expect(activeProjectRepoPaths(payloadFor("/repo/new"))).toEqual({
      primary: "/repo/new",
      all: ["/repo/new", "/repo/linked/"],
    });
  });
});

describe("プロジェクト切り替え", () => {
  test("その場で差し替えたあと selectedSessionRepoPath が新プロジェクトのプライマリになる", () => {
    let selected = "/repo/old";
    const noop = () => undefined;
    const ref = <T,>(current: T) => ({ current });
    const ctx = {
      setProjectsPayload: noop,
      setExpandedProjectIds: noop,
      setWorkspaceInfo: noop,
      setSelectedSessionRepoPath: (p: string) => {
        selected = p;
      },
      setSelectedQuickId: noop,
      setSelectedSubItemId: noop,
      setCenterMode: noop,
      setWorkspaceRestoreStatus: noop,
      suppressNextDirtyMarkRef: ref(false),
      restoredHarnessLessonsRef: ref(false),
      expectedRestoreRepoRef: ref<string | undefined>(undefined),
      pendingPostSwitchModeRef: ref<"new_session" | "project_hub" | null>(null),
      resetRepoScopedState: noop,
      retryWorkspaceRestore: noop,
      resolvePendingLocalWorkspaceState: () => null,
      applyWorkspaceStatePayload: noop,
    };
    applyInlineSwitchedWorkspace(ctx as never, {
      info: { userName: "u", repoName: "new", currentBranch: "main", repoPath: "/repo/new" } as never,
      diskState: {},
      hasSavedState: true,
      nextProjectsPayload: payloadFor("/repo/new"),
    });
    expect(selected).toBe("/repo/new");
  });
});
