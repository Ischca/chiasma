import { type SetStateAction, useCallback, useRef, useState } from "react";
import type { PastedImageAttachment } from "../types/kanban";

export type ComposerDraftScope =
  | { kind: "quick"; id: string }
  | { kind: "sub"; id: string }
  | { kind: "new"; epicId?: string | null | undefined }
  | { kind: "epic"; epicId: string };

export interface ComposerDraftState {
  promptInput: string;
  attachedContextItems: string[];
  pastedImages: PastedImageAttachment[];
  historyCursor: number | null;
  unsentDraft: string;
}

export interface SerializedComposerDraft {
  key: string;
  promptInput: string;
  attachedContextItems: string[];
  updatedAt: number;
}

const MAX_PERSISTED_SCOPES = 25;

const EMPTY_DRAFT: ComposerDraftState = {
  promptInput: "",
  attachedContextItems: [],
  pastedImages: [],
  historyCursor: null,
  unsentDraft: "",
};

export function getComposerDraftKey(scope: ComposerDraftScope): string {
  switch (scope.kind) {
    case "quick":
      return `quick:${scope.id}`;
    case "sub":
      return `sub:${scope.id}`;
    case "new":
      return `new:${scope.epicId ?? "root"}`;
    case "epic":
      return `epic:${scope.epicId}`;
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function resolveAction<T extends string | unknown[]>(prev: T, next: SetStateAction<T>): T {
  return typeof next === "function" ? next(prev) : next;
}

function parseHydratedDraft(
  item: unknown
): { key: string; draft: ComposerDraftState; updatedAt: number } | undefined {
  if (!isRecord(item)) return undefined;
  const key = item["key"];
  if (typeof key !== "string" || !key) return undefined;
  const promptInput = typeof item["promptInput"] === "string" ? item["promptInput"] : "";
  const rawAttached = item["attachedContextItems"];
  const attachedContextItems = Array.isArray(rawAttached)
    ? rawAttached.filter((v): v is string => typeof v === "string")
    : [];
  if (promptInput.trim().length === 0 && attachedContextItems.length === 0) {
    return undefined;
  }
  const updatedAt = item["updatedAt"];
  return {
    key,
    draft: {
      promptInput,
      attachedContextItems,
      pastedImages: [],
      historyCursor: null,
      unsentDraft: "",
    },
    updatedAt: typeof updatedAt === "number" ? updatedAt : Date.now(),
  };
}

function omitDraftKey(
  record: Record<string, ComposerDraftState>,
  targetKey: string
): Record<string, ComposerDraftState> {
  const next: Record<string, ComposerDraftState> = {};
  for (const [k, v] of Object.entries(record)) {
    if (k !== targetKey) {
      next[k] = v;
    }
  }
  return next;
}

export function useComposerDrafts(activeKey: string) {
  const [drafts, setDrafts] = useState<Record<string, ComposerDraftState>>({});
  const touchedAtRef = useRef<Map<string, number>>(new Map());
  const localHistoryRef = useRef<Record<string, string[]>>({});
  const activeKeyRef = useRef(activeKey);
  activeKeyRef.current = activeKey;

  const current = drafts[activeKey] ?? EMPTY_DRAFT;

  const updateDraftForKey = useCallback(
    (
      key: string,
      updater: (prev: ComposerDraftState) => ComposerDraftState
    ) => {
      touchedAtRef.current.set(key, Date.now());
      setDrafts((prev) => {
        const cur = prev[key] ?? EMPTY_DRAFT;
        const next = updater(cur);
        if (
          next.promptInput === "" &&
          next.attachedContextItems.length === 0 &&
          next.pastedImages.length === 0 &&
          next.historyCursor === null &&
          next.unsentDraft === ""
        ) {
          if (!(key in prev)) return prev;
          return omitDraftKey(prev, key);
        }
        return { ...prev, [key]: next };
      });
    },
    []
  );

  const setPromptInput = useCallback(
    (next: SetStateAction<string>, scopeKey?: string) => {
      const key = scopeKey ?? activeKeyRef.current;
      updateDraftForKey(key, (cur) => ({
        ...cur,
        promptInput: resolveAction(cur.promptInput, next),
        historyCursor: null,
        unsentDraft: "",
      }));
    },
    [updateDraftForKey]
  );

  const setAttachedContextItems = useCallback(
    (next: SetStateAction<string[]>, scopeKey?: string) => {
      const key = scopeKey ?? activeKeyRef.current;
      updateDraftForKey(key, (cur) => ({
        ...cur,
        attachedContextItems: resolveAction(cur.attachedContextItems, next),
      }));
    },
    [updateDraftForKey]
  );

  const setPastedImages = useCallback(
    (next: SetStateAction<PastedImageAttachment[]>, scopeKey?: string) => {
      const key = scopeKey ?? activeKeyRef.current;
      updateDraftForKey(key, (cur) => ({
        ...cur,
        pastedImages: resolveAction(cur.pastedImages, next),
      }));
    },
    [updateDraftForKey]
  );

  const clearDraft = useCallback(
    (scopeKey?: string) => {
      const key = scopeKey ?? activeKeyRef.current;
      touchedAtRef.current.delete(key);
      setDrafts((prev) => {
        if (!(key in prev)) return prev;
        return omitDraftKey(prev, key);
      });
    },
    []
  );

  const pushHistory = useCallback(
    (prompt: string, sessionPromptHistory?: string[], scopeKey?: string): string[] => {
      const key = scopeKey ?? activeKeyRef.current;
      const trimmed = prompt.trim();
      const base = sessionPromptHistory ?? localHistoryRef.current[key] ?? [];
      let nextHistory = base;
      if (trimmed.length > 0 && base[base.length - 1] !== trimmed) {
        nextHistory = [...base, trimmed].slice(-100);
      }
      localHistoryRef.current[key] = nextHistory;
      updateDraftForKey(key, (cur) => ({
        ...cur,
        historyCursor: null,
        unsentDraft: "",
      }));
      return nextHistory;
    },
    [updateDraftForKey]
  );

  const navigateHistory = useCallback(
    (
      direction: "up" | "down",
      sessionPromptHistory?: string[],
      scopeKey?: string
    ): boolean => {
      const key = scopeKey ?? activeKeyRef.current;
      const history =
        sessionPromptHistory && sessionPromptHistory.length > 0
          ? sessionPromptHistory
          : localHistoryRef.current[key] ?? [];
      if (direction === "up" && history.length === 0) {
        return false;
      }

      let handled = false;
      updateDraftForKey(key, (cur) => {
        if (direction === "up") {
          if (cur.historyCursor === null) {
            handled = true;
            return {
              ...cur,
              unsentDraft: cur.promptInput,
              historyCursor: history.length - 1,
              promptInput: history[history.length - 1] ?? "",
            };
          }
          if (cur.historyCursor > 0) {
            const nextIdx = cur.historyCursor - 1;
            handled = true;
            return {
              ...cur,
              historyCursor: nextIdx,
              promptInput: history[nextIdx] ?? "",
            };
          }
          handled = true;
          return cur;
        }

        // direction === "down"
        if (cur.historyCursor === null) {
          return cur;
        }
        handled = true;
        if (cur.historyCursor < history.length - 1) {
          const nextIdx = cur.historyCursor + 1;
          return {
            ...cur,
            historyCursor: nextIdx,
            promptInput: history[nextIdx] ?? "",
          };
        }
        return {
          ...cur,
          historyCursor: null,
          promptInput: cur.unsentDraft,
          unsentDraft: "",
        };
      });
      return handled;
    },
    [updateDraftForKey]
  );

  const serializeDrafts = useCallback((): SerializedComposerDraft[] => {
    const entries: SerializedComposerDraft[] = [];
    for (const [key, draft] of Object.entries(drafts)) {
      const hasText = draft.promptInput.trim().length > 0;
      const hasContext = draft.attachedContextItems.length > 0;
      if (!hasText && !hasContext) continue;
      entries.push({
        key,
        promptInput: draft.promptInput,
        attachedContextItems: [...draft.attachedContextItems],
        updatedAt: touchedAtRef.current.get(key) ?? 0,
      });
    }
    entries.sort((a, b) => b.updatedAt - a.updatedAt);
    return entries.slice(0, MAX_PERSISTED_SCOPES);
  }, [drafts]);

  const hydrateDrafts = useCallback((raw: unknown) => {
    if (!Array.isArray(raw)) return;
    const restored: Record<string, ComposerDraftState> = {};
    const restoredTimes = new Map<string, number>();
    for (const item of raw.slice(0, MAX_PERSISTED_SCOPES)) {
      const parsed = parseHydratedDraft(item);
      if (!parsed) continue;
      restored[parsed.key] = parsed.draft;
      restoredTimes.set(parsed.key, parsed.updatedAt);
    }
    for (const [k, v] of restoredTimes) {
      if (!touchedAtRef.current.has(k)) {
        touchedAtRef.current.set(k, v);
      }
    }
    setDrafts((prev) => ({ ...restored, ...prev }));
  }, []);

  return {
    activeKey,
    drafts,
    promptInput: current.promptInput,
    attachedContextItems: current.attachedContextItems,
    pastedImages: current.pastedImages,
    historyCursor: current.historyCursor,
    unsentDraft: current.unsentDraft,
    setPromptInput,
    setAttachedContextItems,
    setPastedImages,
    clearDraft,
    pushHistory,
    navigateHistory,
    serializeDrafts,
    hydrateDrafts,
  };
}
