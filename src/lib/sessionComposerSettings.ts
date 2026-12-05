import type { AgentKind, ExecutionConfig, ModelEffortConfig, ReasoningEffort } from "../types/kanban";
import { isAgentKind } from "./workspaceGuards";

const REASONING_EFFORTS: ReadonlySet<unknown> = new Set<ReasoningEffort>([
  "off", "minimal", "dynamic", "low", "medium", "high", "xhigh", "max", "ultra",
]);

// workspaceGuards.isReasoningEffort only accepts off/minimal/dynamic, so use the full set here.
function isReasoningEffort(value: unknown): value is ReasoningEffort {
  return REASONING_EFFORTS.has(value);
}

export type SessionApprovalMode = "auto_approve" | "ask_permission" | "plan_only";

export interface SessionComposerSettings {
  executionConfig: ExecutionConfig;
  goalMode: boolean;
  approvalMode: SessionApprovalMode;
  updatedAt: number;
}

export type SessionComposerSettingsMap = Record<string, SessionComposerSettings>;

export interface ComposerDefaults {
  executionConfig: ExecutionConfig;
  goalMode: boolean;
  approvalMode: SessionApprovalMode;
}

export interface SessionModelSnapshot {
  agent?: AgentKind | undefined;
  modelId?: string | undefined;
  effort?: ReasoningEffort | undefined;
}

export const MAX_SESSION_COMPOSER_SETTINGS = 200;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isModelEffort(value: unknown): value is ModelEffortConfig {
  return (
    isRecord(value) &&
    isAgentKind(value["agent"]) &&
    typeof value["modelId"] === "string" &&
    value["modelId"].length > 0 &&
    isReasoningEffort(value["effort"])
  );
}

export function isExecutionConfigShape(value: unknown): value is ExecutionConfig {
  if (!isRecord(value)) return false;
  if (value["mode"] !== "standard" && value["mode"] !== "orchestrator") return false;
  const orchestrator = value["orchestrator"];
  return (
    isModelEffort(value["standard"]) &&
    isModelEffort(value["subagent"]) &&
    isRecord(orchestrator) &&
    isModelEffort(orchestrator["planner"])
  );
}

function isApprovalMode(value: unknown): value is SessionApprovalMode {
  return value === "auto_approve" || value === "ask_permission" || value === "plan_only";
}

/** Strips the `quick:` / `sub:` draft-scope prefix so Quick → Epic promotion keeps the same key. */
export function toSessionSettingsKey(id: string): string {
  return id.replace(/^(?:quick|sub):/, "");
}

/** The session's own model, laid over the global defaults (standard mode; planner/subagent from defaults). */
export function applySessionModel(
  defaults: ComposerDefaults,
  session: SessionModelSnapshot | undefined
): ComposerDefaults {
  if (!session?.modelId) return defaults;
  const current = defaults.executionConfig.standard;
  const standard: ModelEffortConfig = {
    agent: session.agent ?? current.agent,
    modelId: session.modelId,
    effort: session.effort ?? current.effort,
  };
  return {
    ...defaults,
    goalMode: false,
    executionConfig: { ...defaults.executionConfig, mode: "standard", standard },
  };
}

/**
 * Priority: stored entry > session's last-run model > global defaults.
 * Without a stored entry, the mode is standard and goal mode is off.
 */
export function resolveSessionComposerSettings(
  entry: SessionComposerSettings | undefined,
  session: SessionModelSnapshot | undefined,
  defaults: ComposerDefaults
): ComposerDefaults {
  if (entry) {
    return {
      executionConfig: entry.executionConfig,
      goalMode: entry.goalMode,
      approvalMode: entry.approvalMode,
    };
  }
  return applySessionModel(defaults, session);
}

export function pruneSessionComposerSettings(
  map: SessionComposerSettingsMap,
  existingIds?: ReadonlySet<string>,
  limit = MAX_SESSION_COMPOSER_SETTINGS
): SessionComposerSettingsMap {
  const entries = Object.entries(map).filter(([id]) => !existingIds || existingIds.has(id));
  entries.sort((a, b) => b[1].updatedAt - a[1].updatedAt);
  return Object.fromEntries(entries.slice(0, limit));
}

export function upsertSessionComposerSettings(
  map: SessionComposerSettingsMap,
  id: string,
  next: ComposerDefaults,
  now: number
): SessionComposerSettingsMap {
  const key = toSessionSettingsKey(id);
  const prev = map[key];
  if (
    prev &&
    prev.executionConfig === next.executionConfig &&
    prev.goalMode === next.goalMode &&
    prev.approvalMode === next.approvalMode
  ) {
    return map;
  }
  return pruneSessionComposerSettings({
    ...map,
    [key]: {
      executionConfig: next.executionConfig,
      goalMode: next.goalMode,
      approvalMode: next.approvalMode,
      updatedAt: now,
    },
  });
}

export function parseSessionComposerSettings(raw: unknown): SessionComposerSettingsMap {
  if (!isRecord(raw)) return {};
  const parsed: SessionComposerSettingsMap = {};
  for (const [id, value] of Object.entries(raw)) {
    if (!id || !isRecord(value) || !isExecutionConfigShape(value["executionConfig"])) continue;
    parsed[id] = {
      executionConfig: value["executionConfig"],
      goalMode: value["goalMode"] === true && value["executionConfig"].mode === "standard",
      approvalMode: isApprovalMode(value["approvalMode"]) ? value["approvalMode"] : "auto_approve",
      updatedAt: typeof value["updatedAt"] === "number" ? value["updatedAt"] : 0,
    };
  }
  return pruneSessionComposerSettings(parsed);
}

function legacyOverrideToEntry(
  agent: unknown,
  model: unknown,
  defaults: ComposerDefaults
): SessionComposerSettings | undefined {
  const modelRecord = isRecord(model) ? model : {};
  const modelId = typeof modelRecord["modelId"] === "string" ? modelRecord["modelId"] : undefined;
  if (!isAgentKind(agent) && !modelId) return undefined;
  const current = defaults.executionConfig.standard;
  const standard: ModelEffortConfig = {
    agent: isAgentKind(agent) ? agent : current.agent,
    modelId: modelId ?? current.modelId,
    effort: isReasoningEffort(modelRecord["effort"]) ? modelRecord["effort"] : current.effort,
  };
  return {
    executionConfig: { ...defaults.executionConfig, mode: "standard", standard },
    goalMode: false,
    approvalMode: defaults.approvalMode,
    updatedAt: 0,
  };
}

/**
 * Folds the legacy never-written `rowAgentOverrides` / `rowModelOverrides` maps into the
 * new map. Existing entries win; overrides apply only to standard mode on top of defaults.
 */
export function migrateRowOverrides(
  map: SessionComposerSettingsMap,
  rowAgents: unknown,
  rowModels: unknown,
  defaults: ComposerDefaults
): SessionComposerSettingsMap {
  const agents = isRecord(rowAgents) ? rowAgents : {};
  const models = isRecord(rowModels) ? rowModels : {};
  const next: SessionComposerSettingsMap = { ...map };
  for (const id of new Set([...Object.keys(agents), ...Object.keys(models)])) {
    if (next[id]) continue;
    const entry = legacyOverrideToEntry(agents[id], models[id], defaults);
    if (entry) next[id] = entry;
  }
  return pruneSessionComposerSettings(next);
}

export function withStandardSelection(base: ComposerDefaults, standard: ModelEffortConfig): ComposerDefaults {
  return {
    ...base,
    executionConfig: { ...base.executionConfig, mode: "standard", standard },
  };
}

interface QuickLike extends SessionModelSnapshot {
  id: string;
}
interface EpicLike {
  items: { id: string; assignedAgent?: AgentKind | undefined; modelId?: string | undefined; effort?: ReasoningEffort | undefined }[];
}

/** Last-run model recorded on a Quick session or Epic sub-item. */
export function findSessionModelSnapshot(
  quickSessions: readonly QuickLike[],
  epics: readonly EpicLike[],
  id: string
): SessionModelSnapshot | undefined {
  const quick = quickSessions.find((q) => q.id === id);
  if (quick) return { agent: quick.agent, modelId: quick.modelId, effort: quick.effort };
  for (const epic of epics) {
    const item = epic.items.find((i) => i.id === id);
    if (item) return { agent: item.assignedAgent, modelId: item.modelId, effort: item.effort };
  }
  return undefined;
}

/** Merges restored entries into current ones; the newer `updatedAt` wins. */
export function mergeSessionComposerSettings(
  current: SessionComposerSettingsMap,
  incoming: SessionComposerSettingsMap
): SessionComposerSettingsMap {
  const merged: SessionComposerSettingsMap = { ...incoming };
  for (const [id, entry] of Object.entries(current)) {
    const other = merged[id];
    if (!other || entry.updatedAt >= other.updatedAt) merged[id] = entry;
  }
  return pruneSessionComposerSettings(merged);
}
