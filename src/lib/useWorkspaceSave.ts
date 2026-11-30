import { useEffect, useRef, useState } from "react";
import type {
  AgentKind,
  ComposerExecutionSettings,
  ExecutionConfig,
  ExecutionMode,
  ModelEffortConfig,
  ReasoningEffort,
} from "../types/kanban";
import { BRIDGE_BASE_URL, apiFetch } from "./api";

declare global {
  interface Window {
    __flushChiasmaWorkspace?: (() => Promise<boolean>) | undefined;
  }
}

export type SaveStatus = "saved" | "saving" | "error";

export const pendingSaveKey = (repository: string) =>
  `chiasma-pending-save-v1:${repository}`;

const pendingExecutionKey = (repository: string) =>
  `chiasma-pending-execution-v1:${repository}`;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isAgentKind(value: unknown): value is AgentKind {
  return value === "claude_code" || value === "codex" || value === "antigravity";
}

function isReasoningEffort(value: unknown): value is ReasoningEffort {
  switch (value) {
    case "off":
    case "minimal":
    case "dynamic":
    case "low":
    case "medium":
    case "high":
    case "xhigh":
    case "max":
    case "ultra":
      return true;
    default:
      return false;
  }
}

function isExecutionMode(value: unknown): value is ExecutionMode {
  return value === "standard" || value === "orchestrator";
}

function isModelEffortConfig(value: unknown): value is ModelEffortConfig {
  return (
    isRecord(value) &&
    isAgentKind(value["agent"]) &&
    typeof value["modelId"] === "string" &&
    isReasoningEffort(value["effort"])
  );
}

function isExecutionConfig(value: unknown): value is ExecutionConfig {
  return (
    isRecord(value) &&
    isExecutionMode(value["mode"]) &&
    isModelEffortConfig(value["standard"]) &&
    isRecord(value["orchestrator"]) &&
    isModelEffortConfig(value["orchestrator"]["planner"]) &&
    isModelEffortConfig(value["subagent"])
  );
}

export function readPendingExecution(repository: string): ComposerExecutionSettings | undefined {
  if (!repository) return;
  try {
    const pending: unknown = JSON.parse(
      localStorage.getItem(pendingExecutionKey(repository)) ?? "null"
    );
    if (
      isRecord(pending) &&
      typeof pending["executionConfigVersion"] === "number" &&
      Number.isSafeInteger(pending["executionConfigVersion"]) &&
      isExecutionConfig(pending["executionConfig"])
    ) {
      return {
        executionConfig: pending["executionConfig"],
        executionConfigVersion: pending["executionConfigVersion"],
        goalMode: Boolean(pending["goalMode"]),
      };
    }
  } catch {
    // The workspace state remains available.
  }
}

export function recordPendingExecution(
  repository: string,
  settings: ComposerExecutionSettings
) {
  if (!repository) return;
  try {
    localStorage.setItem(pendingExecutionKey(repository), JSON.stringify(settings));
  } catch {
    // The workspace queue still attempts the disk write.
  }
}

function clearPendingExecution(repository: string, version: number) {
  try {
    if (readPendingExecution(repository)?.executionConfigVersion === version) {
      localStorage.removeItem(pendingExecutionKey(repository));
    }
  } catch {
    // The settings are already on disk.
  }
}

interface PendingSaveEntry {
  payload: string;
  repository: string;
  version: number;
  executionVersion: number;
  savedLocally: boolean;
}

class WorkspaceSaveQueue {
  private pending?: PendingSaveEntry | undefined;
  private timer?: number | undefined;
  private inFlight?: Promise<boolean> | undefined;
  private executionInFlight?: Promise<void> | undefined;
  private disposed = false;
  private controller?: AbortController | undefined;
  private beforeFlush?: (() => void) | undefined;

  constructor(private notify: (status: SaveStatus, error?: string) => void) {}

  setBeforeFlush(fn?: () => void) {
    this.beforeFlush = fn;
  }

  enqueue(
    payload: string,
    repository: string,
    version: number,
    executionVersion: number,
    savedLocally: boolean
  ) {
    this.pending = { payload, repository, version, executionVersion, savedLocally };
    this.notify("saving");
    const pendingExecution = readPendingExecution(repository);
    if (pendingExecution && pendingExecution.executionConfigVersion === executionVersion) {
      this.retry();
    } else {
      this.schedule(450);
    }
  }

  saveExecutionSettings(repository: string, settings: ComposerExecutionSettings) {
    if (!repository || this.disposed) return;
    recordPendingExecution(repository, settings);
    const request = apiFetch("/api/workspace/execution-settings", {
      method: "POST",
      body: JSON.stringify({ workspaceRepository: repository, ...settings }),
      keepalive: window.location.protocol !== "chiasma:",
    })
      .then(async (response) => {
        const result: unknown = await response.json().catch(() => null);
        if (response.ok && isRecord(result) && result["status"] === "ok") {
          clearPendingExecution(repository, settings.executionConfigVersion);
        }
      })
      .catch(() => {
        // The workspace save queue also carries these settings and retries on failure.
      })
      .finally(() => {
        if (this.executionInFlight === request) this.executionInFlight = undefined;
      });
    this.executionInFlight = request;
  }

  retry() {
    window.clearTimeout(this.timer);
    this.timer = undefined;
    this.schedule(0);
  }

  connect() {
    this.disposed = false;
    this.schedule(450);
  }

  flushOnUnload() {
    this.runBeforeFlush();
    if (this.disposed || this.inFlight || !this.pending) return;
    window.clearTimeout(this.timer);
    this.timer = undefined;
    void this.flush(
      window.location.protocol !== "chiasma:" &&
      new Blob([this.pending.payload]).size < 60_000
    );
  }

  async flushNow() {
    this.runBeforeFlush();
    await Promise.all([this.executionInFlight, this.inFlight]);
    this.runBeforeFlush();
    while (!this.disposed && (this.inFlight || this.pending)) {
      window.clearTimeout(this.timer);
      this.timer = undefined;
      if (!(await (this.inFlight ?? this.flush()))) return false;
      this.runBeforeFlush();
    }
    return !this.disposed;
  }

  private runBeforeFlush() {
    if (!this.disposed) {
      this.beforeFlush?.();
    }
  }

  private schedule(delay: number) {
    if (this.disposed || this.inFlight || this.timer !== undefined || !this.pending) {
      return;
    }
    this.timer = window.setTimeout(() => {
      this.timer = undefined;
      void this.flush();
    }, delay);
  }

  private flush(keepalive = false) {
    const entry = this.pending;
    if (!entry || this.disposed) return Promise.resolve(true);
    this.pending = undefined;
    this.inFlight = this.save(entry, keepalive).then((saved) => {
      this.inFlight = undefined;
      const nextDelay = this.pending?.executionVersion === entry.executionVersion ? 300 : 0;
      this.schedule(saved ? nextDelay : 5000);
      return saved;
    });
    return this.inFlight;
  }

  private clearLocalPendingSave(entry: PendingSaveEntry) {
    if (!entry.repository) return;
    if (entry.savedLocally) {
      try {
        const key = pendingSaveKey(entry.repository);
        if (localStorage.getItem(key) === String(entry.version)) {
          localStorage.removeItem(key);
        }
      } catch {
        // ignore
      }
    }
    clearPendingExecution(entry.repository, entry.executionVersion);
  }

  private handleSaveError(entry: PendingSaveEntry, error: unknown): false {
    if (!this.pending) {
      this.pending = entry;
    }
    if (!this.disposed) {
      const message = error instanceof Error ? error.message : String(error);
      this.notify("error", message);
      window.dispatchEvent(new ErrorEvent("error", {
        message: `Workspace save failed (${new Blob([entry.payload]).size} bytes): ${message}`,
      }));
    }
    return false;
  }

  private async save(entry: PendingSaveEntry, keepalive: boolean) {
    this.controller = new AbortController();
    const timeout = window.setTimeout(() => this.controller?.abort(), 15000);
    try {
      const response = await apiFetch(`${BRIDGE_BASE_URL}/api/workspace/state`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: entry.payload,
        keepalive,
        signal: this.controller.signal,
      });
      const result: unknown = await response.json().catch(() => null);
      if (!response.ok || !isRecord(result) || result["status"] !== "ok") {
        const errorMsg =
          isRecord(result) && typeof result["error"] === "string"
            ? result["error"]
            : "workspace state save failed";
        throw new Error(errorMsg);
      }
      if (result["workspaceSaved"] === false) {
        throw new Error("ディスクに新しいワークスペース状態があります");
      }
      this.clearLocalPendingSave(entry);
      if (!this.disposed) {
        this.notify(this.pending ? "saving" : "saved");
      }
      return true;
    } catch (error) {
      return this.handleSaveError(entry, error);
    } finally {
      window.clearTimeout(timeout);
      this.controller = undefined;
    }
  }

  dispose() {
    this.disposed = true;
    window.clearTimeout(this.timer);
    this.timer = undefined;
    this.controller?.abort();
  }
}

export function useWorkspaceSave() {
  const [status, setStatus] = useState<SaveStatus>("saved");
  const [error, setError] = useState<string>();
  const queue = useRef<WorkspaceSaveQueue | undefined>(undefined);
  if (!queue.current) {
    queue.current = new WorkspaceSaveQueue((nextStatus, nextError) => {
      setStatus(nextStatus);
      setError(nextError);
    });
  }
  const activeQueue = queue.current;
  useEffect(() => {
    activeQueue.connect();
    window.__flushChiasmaWorkspace = () => activeQueue.flushNow();
    const handleFlush = () => {
      activeQueue.flushOnUnload();
    };
    const handleVisibilityChange = () => {
      if (document.visibilityState === "hidden") {
        activeQueue.flushOnUnload();
      }
    };
    window.addEventListener("pagehide", handleFlush);
    window.addEventListener("beforeunload", handleFlush);
    document.addEventListener("visibilitychange", handleVisibilityChange);
    return () => {
      window.removeEventListener("pagehide", handleFlush);
      window.removeEventListener("beforeunload", handleFlush);
      document.removeEventListener("visibilitychange", handleVisibilityChange);
      delete window.__flushChiasmaWorkspace;
      activeQueue.dispose();
    };
  }, [activeQueue]);
  return { status, error, queue: activeQueue };
}
