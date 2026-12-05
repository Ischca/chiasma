import { describe, expect, it } from "bun:test";
import {
  COMMON_SESSION_UI_KEY,
  MAX_PERSISTED_BROWSER_HISTORY,
  defaultDockState,
  defaultPaneState,
  defaultSnapshot,
  findDockSessionId,
  mergeSessionUiState,
  parseSessionUiState,
  patchSnapshotPanes,
  resolveDockWorkspace,
  pruneSessionUiState,
  serializeSessionUiState,
  tabsForPersistence,
  toSessionUiKey,
  type SessionUiStateMap,
} from "../src/lib/sessionUiState";
import type { RightDockTab } from "../src/types/kanban";

const layout = { isRightSideOpen: true, isSessionMenuOpen: false };

function entry(updatedAt: number, patch: Partial<ReturnType<typeof defaultPaneState>> = {}) {
  const snap = defaultSnapshot(layout, updatedAt);
  return { ...snap, panes: { ...snap.panes, ...patch } };
}

describe("dock defaults and keys", () => {
  it("starts with the changes tab and the given layout flags", () => {
    const dock = defaultDockState({ isRightSideOpen: false, isSessionMenuOpen: true });
    expect(dock.isRightSideOpen).toBe(false);
    expect(dock.isSessionMenuOpen).toBe(true);
    expect(dock.tabs.map((t) => t.kind)).toEqual(["changes"]);
    expect(dock.activeTabId).toBe("rtab-changes");
  });

  it("maps no session to the common slot and strips draft prefixes", () => {
    expect(toSessionUiKey(null)).toBe(COMMON_SESSION_UI_KEY);
    expect(toSessionUiKey("quick:abc")).toBe("abc");
    expect(toSessionUiKey("sub:abc")).toBe("abc");
    expect(toSessionUiKey("abc")).toBe("abc");
  });
});

describe("tabsForPersistence", () => {
  it("trims browser history to the newest entries and shifts the index", () => {
    const history = Array.from({ length: 50 }, (_, i) => `https://example.com/${i}`);
    const tab: RightDockTab = { id: "b", kind: "browser", title: "b", url: history[49], history, historyIndex: 49 };
    const [out] = tabsForPersistence([tab]);
    expect(out?.history?.length).toBe(MAX_PERSISTED_BROWSER_HISTORY);
    expect(out?.history?.at(-1)).toBe("https://example.com/49");
    expect(out?.historyIndex).toBe(MAX_PERSISTED_BROWSER_HISTORY - 1);
    expect(out?.url).toBe("https://example.com/49");
  });

  it("drops page tabs and never returns an empty list", () => {
    const page: RightDockTab = { id: "p", kind: "page", title: "p", pageMarkdown: "x" };
    const term: RightDockTab = { id: "t", kind: "terminal", title: "t" };
    expect(tabsForPersistence([page, term]).map((t) => t.id)).toEqual(["t"]);
    expect(tabsForPersistence([page]).map((t) => t.kind)).toEqual(["changes"]);
  });
});

describe("serialize / parse round trip", () => {
  const withTabs = (id: string, at: number): SessionUiStateMap[string] => ({
    ...entry(at),
    dock: {
      isRightSideOpen: false,
      isSessionMenuOpen: true,
      tabs: [
        { id: "rtab-changes", kind: "changes", title: "変更" },
        { id: "rtab-term", kind: "terminal", title: "ターミナル" },
        { id: "rtab-web", kind: "browser", title: "web", url: "https://a.test", history: ["https://a.test"], historyIndex: 0 },
      ],
      activeTabId: id,
    },
  });

  it("persists the dock only, drops removed sessions and the common slot", () => {
    const map: SessionUiStateMap = {
      a: withTabs("rtab-web", 2),
      gone: withTabs("rtab-term", 3),
      [COMMON_SESSION_UI_KEY]: entry(9),
    };
    const out = serializeSessionUiState(map, new Set(["a"]));
    expect(Object.keys(out)).toEqual(["a"]);
    expect(JSON.stringify(out)).not.toContain("selectedRightFile");
    const parsed = parseSessionUiState(JSON.parse(JSON.stringify(out)), layout);
    expect(parsed["a"]?.dock.activeTabId).toBe("rtab-web");
    expect(parsed["a"]?.dock.isRightSideOpen).toBe(false);
    expect(parsed["a"]?.dock.isSessionMenuOpen).toBe(true);
    expect(parsed["a"]?.dock.tabs.length).toBe(3);
    expect(parsed["a"]?.panes).toEqual(defaultPaneState());
  });

  it("rejects malformed entries and falls back to a valid active tab", () => {
    const parsed = parseSessionUiState(
      {
        bad: { dock: { tabs: [] } },
        junk: "x",
        ok: { dock: { tabs: [{ id: "t", kind: "terminal", title: "t" }, { id: 1 }], activeTabId: "missing" }, updatedAt: 5 },
      },
      layout
    );
    expect(Object.keys(parsed)).toEqual(["ok"]);
    expect(parsed["ok"]?.dock.tabs.length).toBe(1);
    expect(parsed["ok"]?.dock.activeTabId).toBe("t");
    expect(parsed["ok"]?.dock.isRightSideOpen).toBe(true);
    expect(parseSessionUiState(undefined, layout)).toEqual({});
  });
});

describe("pruneSessionUiState", () => {
  it("keeps the newest entries within the limit but never the unsaved ones or common", () => {
    const map: SessionUiStateMap = {
      [COMMON_SESSION_UI_KEY]: entry(0),
      new1: entry(30),
      new2: entry(20),
      old: entry(1),
      dirty: entry(2, { selectedRightFile: "a.ts", rightFileDirty: true }),
    };
    const out = pruneSessionUiState(map, undefined, 3);
    expect(Object.keys(out).sort()).toEqual([COMMON_SESSION_UI_KEY, "dirty", "new1", "new2"].sort());
    expect(out["old"]).toBeUndefined();
  });

  it("removes sessions that no longer exist", () => {
    const out = pruneSessionUiState({ a: entry(1), b: entry(2), [COMMON_SESSION_UI_KEY]: entry(3) }, new Set(["a"]));
    expect(Object.keys(out).sort()).toEqual([COMMON_SESSION_UI_KEY, "a"].sort());
  });
});

describe("mergeSessionUiState", () => {
  it("prefers the newer entry per session", () => {
    const current: SessionUiStateMap = { a: entry(10), b: entry(1) };
    const incoming: SessionUiStateMap = { a: entry(5), b: entry(7), c: entry(2) };
    const merged = mergeSessionUiState(current, incoming);
    expect(merged["a"]?.updatedAt).toBe(10);
    expect(merged["b"]?.updatedAt).toBe(7);
    expect(merged["c"]?.updatedAt).toBe(2);
  });
});

describe("patchSnapshotPanes", () => {
  it("updates only the target session and creates a default entry when missing", () => {
    const map: SessionUiStateMap = { a: entry(1, { selectedRightFile: "keep.ts" }) };
    const next = patchSnapshotPanes(map, "a", { rightFileDirty: false, rightFileLoading: false }, layout, 5);
    expect(next["a"]?.panes.selectedRightFile).toBe("keep.ts");
    const created = patchSnapshotPanes(map, "b", { rightCommitMessage: "msg" }, layout, 5);
    expect(created["b"]?.panes.rightCommitMessage).toBe("msg");
    expect(created["b"]?.dock.tabs.length).toBe(1);
    expect(map["b"]).toBeUndefined();
    expect(created["a"]).toBe(map["a"]);
  });
});

describe("findDockSessionId", () => {
  const quick = [{ id: "q1" }];
  const epics = [
    { id: "e1", items: [{ id: "s1" }, { id: "s2" }] },
    { id: "e2", items: [{ id: "s3" }] },
  ];
  it("prefers the selected quick session", () => {
    expect(findDockSessionId(quick, epics, "e1", "q1", "s2")).toBe("q1");
  });
  it("uses the selected sub-item of the active epic, else its first item", () => {
    expect(findDockSessionId(quick, epics, "e1", null, "s2")).toBe("s2");
    expect(findDockSessionId(quick, epics, "e2", null, "missing")).toBe("s3");
  });
  it("returns null when nothing is selected", () => {
    expect(findDockSessionId(quick, epics, "e1", null, null)).toBeNull();
    expect(findDockSessionId(quick, epics, "e1", "gone", null)).toBeNull();
  });
});

describe("resolveDockWorkspace", () => {
  const quick = [{ id: "quick:a", worktreePath: "/wt/a", worktreeBranch: "feat/a" }, { id: "quick:n" }];
  const epics = [{ items: [{ id: "sub:b", worktreePath: "/wt/b", worktreeBranch: "feat/b" }] }];
  const resolve = (slot: string) => resolveDockWorkspace(slot, quick, epics, "/repo", "main");

  it("derives path and branch from the slot's session", () => {
    expect(resolve(toSessionUiKey("quick:a"))).toEqual({ path: "/wt/a", branch: "feat/a" });
    expect(resolve(toSessionUiKey("sub:b"))).toEqual({ path: "/wt/b", branch: "feat/b" });
  });

  it("uses the repo for the common slot, unknown slots, and sessions without a worktree", () => {
    const repo = { path: "/repo", branch: "main" };
    expect(resolve(COMMON_SESSION_UI_KEY)).toEqual(repo);
    expect(resolve("missing")).toEqual(repo);
    expect(resolve(toSessionUiKey("quick:n"))).toEqual(repo);
  });
});
