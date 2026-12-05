import { useCallback, useRef, useState } from "react";
import {
  mergeSessionComposerSettings,
  migrateRowOverrides,
  parseSessionComposerSettings,
  pruneSessionComposerSettings,
  toSessionSettingsKey,
  upsertSessionComposerSettings,
  type ComposerDefaults,
  type SessionComposerSettings,
  type SessionComposerSettingsMap,
} from "../lib/sessionComposerSettings";

/** Per-session composer settings (model, mode, goal, approval), persisted in uiSessionState. */
export function useSessionComposerSettings() {
  const [settings, setSettings] = useState<SessionComposerSettingsMap>({});
  const settingsRef = useRef(settings);

  const commit = useCallback((next: SessionComposerSettingsMap) => {
    settingsRef.current = next;
    setSettings(next);
  }, []);

  const writeSession = useCallback(
    (sessionId: string, next: ComposerDefaults) => {
      commit(upsertSessionComposerSettings(settingsRef.current, sessionId, next, Date.now()));
    },
    [commit]
  );

  const getEntry = useCallback(
    (sessionId: string): SessionComposerSettings | undefined =>
      settingsRef.current[toSessionSettingsKey(sessionId)],
    []
  );

  const hydrate = useCallback(
    (raw: unknown, legacy?: { rowAgents: unknown; rowModels: unknown; defaults: ComposerDefaults }) => {
      const parsed = parseSessionComposerSettings(raw);
      const merged = legacy
        ? migrateRowOverrides(parsed, legacy.rowAgents, legacy.rowModels, legacy.defaults)
        : parsed;
      commit(mergeSessionComposerSettings(settingsRef.current, merged));
    },
    [commit]
  );

  const serialize = useCallback(
    (existingIds: ReadonlySet<string>): SessionComposerSettingsMap =>
      pruneSessionComposerSettings(settings, existingIds),
    [settings]
  );

  return { settings, getEntry, writeSession, hydrate, serialize };
}
