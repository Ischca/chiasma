import type { SideChatMessage } from "../components/SideChatPane";
import type { ReasoningEffort, RightDockTab } from "../types/kanban";
import { toSessionSettingsKey } from "./sessionComposerSettings";

/** Slot used when no session is shown. Its dock flags mirror the global `layoutState`. */
export const COMMON_SESSION_UI_KEY = "__common__";
export const MAX_SESSION_UI_STATES = 200;
export const MAX_PERSISTED_BROWSER_HISTORY = 20;

export const DEFAULT_SIDE_CHAT_MODEL_ID = "claude-opus-5-5";
export const DEFAULT_SIDE_CHAT_EFFORT: ReasoningEffort = "high";

const DEFAULT_TAB: RightDockTab = { id: "rtab-changes", kind: "changes", title: "変更" };
const TAB_KINDS: readonly RightDockTab["kind"][] = [
  "new_tab", "browser", "changes", "terminal", "files", "side_chat", "subagents", "page",
];

function isTabKind(value: unknown): value is RightDockTab["kind"] {
  return TAB_KINDS.some((k) => k === value);
}

/** Dock layout of one session; persisted in `uiSessionState.sessionUiState`. */
export interface SessionDockState {
  isRightSideOpen: boolean;
  isSessionMenuOpen: boolean;
  tabs: RightDockTab[];
  activeTabId: string;
}

/** In-memory pane state of one session (never written to workspace-state.json). */
export interface SessionPaneState {
  selectedRightFile: string;
  selectedRightFileContent: string;
  rightFileDirty: boolean;
  rightFileTruncated: boolean;
  rightFileEditMode: boolean;
  rightFileLoading: boolean;
  rightFileFilter: string;
  rightFileSearchMode: "files" | "grep";
  rightChangesSelectedFile: string;
  rightChangesFilter: string;
  rightCommitMessage: string;
  sideChatMessages: SideChatMessage[];
  sideChatInput: string;
  sideChatModelId: string;
  sideChatEffort: ReasoningEffort;
  sideChatLoading: boolean;
}

export interface SessionUiSnapshot {
  dock: SessionDockState;
  panes: SessionPaneState;
  updatedAt: number;
}

export type SessionUiStateMap = Record<string, SessionUiSnapshot>;

export interface DockLayoutDefaults {
  isRightSideOpen: boolean;
  isSessionMenuOpen: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function toSessionUiKey(id: string | null | undefined): string {
  return id ? toSessionSettingsKey(id) : COMMON_SESSION_UI_KEY;
}

export function defaultDockState(layout: DockLayoutDefaults): SessionDockState {
  return {
    isRightSideOpen: layout.isRightSideOpen,
    isSessionMenuOpen: layout.isSessionMenuOpen,
    tabs: [DEFAULT_TAB],
    activeTabId: DEFAULT_TAB.id,
  };
}

export function defaultPaneState(): SessionPaneState {
  return {
    selectedRightFile: "",
    selectedRightFileContent: "",
    rightFileDirty: false,
    rightFileTruncated: false,
    rightFileEditMode: false,
    rightFileLoading: false,
    rightFileFilter: "",
    rightFileSearchMode: "files",
    rightChangesSelectedFile: "",
    rightChangesFilter: "",
    rightCommitMessage: "",
    sideChatMessages: [],
    sideChatInput: "",
    sideChatModelId: DEFAULT_SIDE_CHAT_MODEL_ID,
    sideChatEffort: DEFAULT_SIDE_CHAT_EFFORT,
    sideChatLoading: false,
  };
}

export function defaultSnapshot(layout: DockLayoutDefaults, now: number): SessionUiSnapshot {
  return { dock: defaultDockState(layout), panes: defaultPaneState(), updatedAt: now };
}

function trimBrowserHistory(tab: RightDockTab): RightDockTab {
  const history = tab.history;
  if (!history || history.length <= MAX_PERSISTED_BROWSER_HISTORY) return tab;
  const dropped = history.length - MAX_PERSISTED_BROWSER_HISTORY;
  const index = typeof tab.historyIndex === "number" ? tab.historyIndex - dropped : undefined;
  const trimmed: RightDockTab = { ...tab, history: history.slice(dropped) };
  if (index !== undefined) trimmed.historyIndex = Math.max(0, index);
  return trimmed;
}

/** Tabs worth persisting: page tabs hold ad-hoc markdown, so they stay in memory only. */
export function tabsForPersistence(tabs: readonly RightDockTab[]): RightDockTab[] {
  const kept = tabs.filter((t) => t.kind !== "page").map(trimBrowserHistory);
  return kept.length > 0 ? kept : [DEFAULT_TAB];
}

export function dockForPersistence(dock: SessionDockState): SessionDockState {
  const tabs = tabsForPersistence(dock.tabs);
  const activeTabId = tabs.some((t) => t.id === dock.activeTabId) ? dock.activeTabId : (tabs[0]?.id ?? DEFAULT_TAB.id);
  return { ...dock, tabs, activeTabId };
}

function parseTab(raw: unknown): RightDockTab | null {
  if (!isRecord(raw)) return null;
  const { id, kind, title } = raw;
  if (typeof id !== "string" || !id || !isTabKind(kind) || typeof title !== "string") return null;
  if (kind === "page") return null;
  const tab: RightDockTab = { id, kind, title };
  if (typeof raw["url"] === "string") tab.url = raw["url"];
  if (Array.isArray(raw["history"])) {
    tab.history = raw["history"].filter((h): h is string => typeof h === "string");
  }
  if (typeof raw["historyIndex"] === "number") tab.historyIndex = raw["historyIndex"];
  if (typeof raw["filePath"] === "string") tab.filePath = raw["filePath"];
  return trimBrowserHistory(tab);
}

export function parseDockState(raw: unknown, layout: DockLayoutDefaults): SessionDockState | null {
  if (!isRecord(raw) || !Array.isArray(raw["tabs"])) return null;
  const tabs = raw["tabs"].map(parseTab).filter((t): t is RightDockTab => t !== null);
  if (tabs.length === 0) return null;
  const activeRaw = raw["activeTabId"];
  return {
    isRightSideOpen: typeof raw["isRightSideOpen"] === "boolean" ? raw["isRightSideOpen"] : layout.isRightSideOpen,
    isSessionMenuOpen:
      typeof raw["isSessionMenuOpen"] === "boolean" ? raw["isSessionMenuOpen"] : layout.isSessionMenuOpen,
    tabs,
    activeTabId: typeof activeRaw === "string" && tabs.some((t) => t.id === activeRaw) ? activeRaw : (tabs[0]?.id ?? ""),
  };
}

/** Entries holding unsaved file edits or in-flight work must survive pruning. */
export function hasUnsavedPaneState(panes: SessionPaneState): boolean {
  return (
    (panes.rightFileDirty && panes.selectedRightFile.length > 0) ||
    panes.sideChatInput.length > 0 ||
    panes.rightCommitMessage.length > 0
  );
}

export function pruneSessionUiState(
  map: SessionUiStateMap,
  existingIds?: ReadonlySet<string>,
  limit = MAX_SESSION_UI_STATES
): SessionUiStateMap {
  const entries = Object.entries(map).filter(
    ([id]) => id === COMMON_SESSION_UI_KEY || !existingIds || existingIds.has(id)
  );
  const common = entries.filter(([id]) => id === COMMON_SESSION_UI_KEY);
  const rest = entries.filter(([id]) => id !== COMMON_SESSION_UI_KEY);
  rest.sort((a, b) => b[1].updatedAt - a[1].updatedAt);
  const protectedEntries = rest.filter(([, s]) => hasUnsavedPaneState(s.panes));
  const others = rest.filter(([, s]) => !hasUnsavedPaneState(s.panes));
  const room = Math.max(0, limit - protectedEntries.length);
  return Object.fromEntries([...common, ...protectedEntries, ...others.slice(0, room)]);
}

/** Persisted shape: dock only, keyed by the plain session id. The common slot is excluded. */
export interface PersistedSessionUiEntry {
  dock: SessionDockState;
  updatedAt: number;
}

export function serializeSessionUiState(
  map: SessionUiStateMap,
  existingIds: ReadonlySet<string>,
  limit = MAX_SESSION_UI_STATES
): Record<string, PersistedSessionUiEntry> {
  const pruned = pruneSessionUiState(map, existingIds, Number.MAX_SAFE_INTEGER);
  const entries = Object.entries(pruned)
    .filter(([id]) => id !== COMMON_SESSION_UI_KEY)
    .sort((a, b) => b[1].updatedAt - a[1].updatedAt)
    .slice(0, limit)
    .map(([id, s]): [string, PersistedSessionUiEntry] => [id, { dock: dockForPersistence(s.dock), updatedAt: s.updatedAt }]);
  return Object.fromEntries(entries);
}

export function parseSessionUiState(raw: unknown, layout: DockLayoutDefaults): SessionUiStateMap {
  if (!isRecord(raw)) return {};
  const parsed: SessionUiStateMap = {};
  for (const [id, value] of Object.entries(raw)) {
    if (!id || id === COMMON_SESSION_UI_KEY || !isRecord(value)) continue;
    const dock = parseDockState(value["dock"], layout);
    if (!dock) continue;
    parsed[id] = {
      dock,
      panes: defaultPaneState(),
      updatedAt: typeof value["updatedAt"] === "number" ? value["updatedAt"] : 0,
    };
  }
  return pruneSessionUiState(parsed);
}

/** Restored dock layouts never replace in-memory entries that are newer (or hold pane state). */
export function mergeSessionUiState(current: SessionUiStateMap, incoming: SessionUiStateMap): SessionUiStateMap {
  const merged: SessionUiStateMap = { ...incoming };
  for (const [id, entry] of Object.entries(current)) {
    const other = merged[id];
    if (!other || entry.updatedAt >= other.updatedAt) merged[id] = entry;
  }
  return pruneSessionUiState(merged);
}

export function patchSnapshotPanes(
  map: SessionUiStateMap,
  slot: string,
  partial: Partial<SessionPaneState>,
  layout: DockLayoutDefaults,
  now: number
): SessionUiStateMap {
  const base = map[slot] ?? defaultSnapshot(layout, now);
  return { ...map, [slot]: { ...base, panes: { ...base.panes, ...partial } } };
}

interface SessionRef {
  id: string;
}
interface EpicRef {
  id: string;
  items: SessionRef[];
}

/**
 * The session whose worktree the right dock operates on. Mirrors how the current worktree path
 * is chosen: the selected Quick session, else the selected Epic sub-item (falling back to the
 * first item of the active epic), else none.
 */
export function findDockSessionId(
  quickSessions: readonly SessionRef[],
  epics: readonly EpicRef[],
  activeEpicId: string,
  selectedQuickId: string | null,
  selectedSubItemId: string | null
): string | null {
  const quick = selectedQuickId ? quickSessions.find((q) => q.id === selectedQuickId) : undefined;
  if (quick) return quick.id;
  if (!selectedSubItemId) return null;
  const epic = epics.find((e) => e.id === activeEpicId) ?? epics[0];
  const item = epic?.items.find((i) => i.id === selectedSubItemId) ?? epic?.items[0];
  return item?.id ?? null;
}

interface WorktreeRef extends SessionRef {
  worktreePath?: string | undefined;
  worktreeBranch?: string | undefined;
}
interface WorktreeEpicRef {
  items: WorktreeRef[];
}

/**
 * cwd and branch the right dock uses, derived from the applied slot instead of the current
 * selection. Tabs swap with the slot, so deriving both from it keeps them in the same render
 * (a terminal never spawns a PTY in another session's worktree). The common slot uses the repo.
 */
export function resolveDockWorkspace(
  slot: string,
  quickSessions: readonly WorktreeRef[],
  epics: readonly WorktreeEpicRef[],
  repoPath: string,
  repoBranch: string
): { path: string; branch: string } {
  const session =
    slot === COMMON_SESSION_UI_KEY
      ? undefined
      : (quickSessions.find((q) => toSessionUiKey(q.id) === slot) ??
        epics.flatMap((e) => e.items).find((i) => toSessionUiKey(i.id) === slot));
  return {
    path: session?.worktreePath || repoPath,
    branch: session?.worktreeBranch || repoBranch,
  };
}
