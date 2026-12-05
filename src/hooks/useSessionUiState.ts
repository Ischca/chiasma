import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from "react";
import type { SideChatMessage } from "../components/SideChatPane";
import {
  COMMON_SESSION_UI_KEY,
  defaultSnapshot,
  mergeSessionUiState,
  parseSessionUiState,
  patchSnapshotPanes,
  pruneSessionUiState,
  serializeSessionUiState,
  type DockLayoutDefaults,
  type SessionDockState,
  type SessionPaneState,
  type SessionUiSnapshot,
  type SessionUiStateMap,
} from "../lib/sessionUiState";

export interface UseSessionUiStateParams {
  /** False until the workspace is loaded, and while a repository switch is in flight. */
  enabled: boolean;
  /** Plain id of the shown session, or null for the common (no-session) screen. */
  slot: string;
  live: { dock: SessionDockState; panes: SessionPaneState };
  /** Pushes a snapshot into the live React state. Called from a layout effect on switch. */
  apply: (snapshot: SessionUiSnapshot) => void;
  setSideChatMessages: Dispatch<SetStateAction<SideChatMessage[]>>;
  setSideChatLoading: Dispatch<SetStateAction<boolean>>;
  setRightCommitMessage: Dispatch<SetStateAction<string>>;
}

/**
 * Per-session right dock / file pane / side chat state.
 *
 * The live React state keeps driving the UI; on a session switch the outgoing session's live
 * values are stored and the incoming session's are applied before paint. Only the dock layout
 * (flags + tabs) is persisted; panes (open file, unsaved edits, side chat) stay in memory.
 */
export function useSessionUiState(params: UseSessionUiStateParams) {
  const { enabled, slot, live, apply, setSideChatMessages, setSideChatLoading, setRightCommitMessage } = params;
  const storeRef = useRef<SessionUiStateMap>({});
  const appliedSlotRef = useRef<string | null>(null);
  const liveRef = useRef(live);
  liveRef.current = live;
  const applyRef = useRef(apply);
  applyRef.current = apply;
  const [appliedSlot, setAppliedSlot] = useState<string>(COMMON_SESSION_UI_KEY);
  const [swapCount, setSwapCount] = useState(0);
  const [storeVersion, setStoreVersion] = useState(0);
  const liveChangedAtRef = useRef(Date.now());

  const layoutOf = (dock: SessionDockState): DockLayoutDefaults => ({
    isRightSideOpen: dock.isRightSideOpen,
    isSessionMenuOpen: dock.isSessionMenuOpen,
  });

  // No dependency array on purpose: it must read the last committed live values on every render.
  useLayoutEffect(() => {
    if (!enabled || appliedSlotRef.current === slot) return;
    const prev = appliedSlotRef.current;
    const store = { ...storeRef.current };
    const now = Date.now();
    if (prev !== null) {
      store[prev] = { dock: liveRef.current.dock, panes: liveRef.current.panes, updatedAt: now };
    } else if (!store[COMMON_SESSION_UI_KEY]) {
      store[COMMON_SESSION_UI_KEY] = defaultSnapshot(layoutOf(liveRef.current.dock), now);
    }
    // A fresh session starts from the common dock flags (the global layout defaults).
    const common = store[COMMON_SESSION_UI_KEY];
    const commonLayout = prev === null || !common ? layoutOf(liveRef.current.dock) : layoutOf(common.dock);
    const next = store[slot] ?? defaultSnapshot(commonLayout, now);
    if (prev !== null || store[slot]) applyRef.current(next);
    appliedSlotRef.current = slot;
    // The shown session lives in the React state, not in the store.
    storeRef.current = pruneSessionUiState(Object.fromEntries(Object.entries(store).filter(([id]) => id !== slot)));
    setAppliedSlot(slot);
    setSwapCount((n) => n + 1);
    setStoreVersion((n) => n + 1);
  });

  const { dock } = live;
  useEffect(() => {
    liveChangedAtRef.current = Date.now();
  }, [dock.isRightSideOpen, dock.isSessionMenuOpen, dock.tabs, dock.activeTabId]);

  const isCurrentSlot = useCallback((target: string) => appliedSlotRef.current === target, []);
  const getSlot = useCallback(() => appliedSlotRef.current, []);

  /** Updates a (possibly not shown) session's pane state without touching the live state. */
  const updatePanes = useCallback(
    (target: string, update: (panes: SessionPaneState) => Partial<SessionPaneState>) => {
      const base = storeRef.current[target];
      const layout = layoutOf(liveRef.current.dock);
      const current = base?.panes ?? defaultSnapshot(layout, Date.now()).panes;
      storeRef.current = patchSnapshotPanes(storeRef.current, target, update(current), layout, Date.now());
    },
    []
  );

  const bound = useMemo(
    () => ({
      setSideChatMessages: (updater: SetStateAction<SideChatMessage[]>) => {
        if (isCurrentSlot(appliedSlot)) {
          setSideChatMessages(updater);
          return;
        }
        updatePanes(appliedSlot, (p) => ({
          sideChatMessages: typeof updater === "function" ? updater(p.sideChatMessages) : updater,
        }));
      },
      setSideChatLoading: (updater: SetStateAction<boolean>) => {
        if (isCurrentSlot(appliedSlot)) {
          setSideChatLoading(updater);
          return;
        }
        updatePanes(appliedSlot, (p) => ({
          sideChatLoading: typeof updater === "function" ? updater(p.sideChatLoading) : updater,
        }));
      },
      setRightCommitMessage: (updater: SetStateAction<string>) => {
        if (isCurrentSlot(appliedSlot)) {
          setRightCommitMessage(updater);
          return;
        }
        updatePanes(appliedSlot, (p) => ({
          rightCommitMessage: typeof updater === "function" ? updater(p.rightCommitMessage) : updater,
        }));
      },
    }),
    [appliedSlot, isCurrentSlot, setSideChatMessages, setSideChatLoading, setRightCommitMessage, updatePanes]
  );

  const hydrate = useCallback((raw: unknown, layout: DockLayoutDefaults) => {
    storeRef.current = mergeSessionUiState(storeRef.current, parseSessionUiState(raw, layout));
    setStoreVersion((n) => n + 1);
  }, []);

  /** Repository switch: forget every session and start over from the common state. */
  const reset = useCallback(() => {
    storeRef.current = {};
    appliedSlotRef.current = null;
    setStoreVersion((n) => n + 1);
  }, []);

  const serialize = (existingIds: ReadonlySet<string>) => {
    const current = appliedSlotRef.current;
    const snapshot: SessionUiStateMap = { ...storeRef.current };
    if (current && current !== COMMON_SESSION_UI_KEY) {
      snapshot[current] = {
        dock: live.dock,
        panes: live.panes,
        updatedAt: liveChangedAtRef.current,
      };
    }
    storeRef.current = pruneSessionUiState(
      Object.fromEntries(Object.entries(storeRef.current).filter(([id]) => id !== current)),
      existingIds
    );
    return serializeSessionUiState(snapshot, existingIds);
  };

  /** The common screen's dock flags: the persisted `layoutState` and the default for new sessions. */
  const commonLayout: DockLayoutDefaults = (() => {
    const current = appliedSlotRef.current;
    const stored = storeRef.current[COMMON_SESSION_UI_KEY];
    if (current === COMMON_SESSION_UI_KEY || !stored) return layoutOf(live.dock);
    return layoutOf(stored.dock);
  })();

  const persistToken = useMemo(
    () => ({}),
    [storeVersion, dock.isRightSideOpen, dock.isSessionMenuOpen, dock.tabs, dock.activeTabId]
  );

  return {
    slot: appliedSlot,
    swapCount,
    isCurrentSlot,
    getSlot,
    updatePanes,
    bound,
    hydrate,
    reset,
    serialize,
    commonLayout,
    persistToken,
  };
}
