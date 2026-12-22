import type {
  AgentKind,
  BrowserHistoryEntry,
  ExecutionConfig,
  ExecutionMode,
  ModelEffortConfig,
  ReasoningEffort,
  WorktreeDepStrategy,
} from "../types/kanban";
import { isReasoningEffort } from "./modelCatalog";
import { parseReplyPolishSettings, type ReplyPolishSettings } from "./replyHooks/settings";

export const LOCAL_STORAGE_GLOBAL_SETTINGS_KEY = "chiasma-global-settings-v1";
export const GLOBAL_SETTINGS_SCHEMA_VERSION = 1;

export interface BrowserSitePermissionEntry {
  id: string;
  site: string;
  permission: string;
  status: "許可" | "ブロック" | "確認";
  isDefault?: boolean | undefined;
}

export interface ComposerGlobalState {
  executionConfig?: ExecutionConfig | undefined;
  executionConfigVersion?: number | undefined;
  selectedAgent?: AgentKind | undefined;
  selectedModelId?: string | undefined;
  selectedEffort?: ReasoningEffort | undefined;
  orchestratorMode?: boolean | undefined;
  orchestratorSubagentModelId?: string | undefined;
  orchestratorSubagentEffort?: ReasoningEffort | undefined;
  goalMode?: boolean | undefined;
  approvalMode?: "auto_approve" | "ask_permission" | "plan_only" | undefined;
  draftWorktreeMode?: "isolated_worktree" | "current_branch" | undefined;
}

export interface LayoutGlobalState {
  isRightSideOpen?: boolean | undefined;
  isSessionMenuOpen?: boolean | undefined;
  isLeftSidebarCollapsed?: boolean | undefined;
}

export interface GlobalSettingsPayload {
  schemaVersion?: number | undefined;
  displayName?: string | undefined;
  defaultWorkerAgent?: AgentKind | undefined;
  defaultWorkerModelId?: string | undefined;
  defaultWorkerEffort?: ReasoningEffort | undefined;
  defaultConductorAgent?: AgentKind | undefined;
  defaultConductorModelId?: string | undefined;
  defaultConductorEffort?: ReasoningEffort | undefined;
  defaultReviewerAgent?: AgentKind | undefined;
  defaultReviewerModelId?: string | undefined;
  defaultReviewerEffort?: ReasoningEffort | undefined;
  lightweightAgent?: AgentKind | undefined;
  lightweightModelId?: string | undefined;
  lightweightEffort?: ReasoningEffort | undefined;
  chiaModelMode?: "follow_conductor" | "custom" | undefined;
  chiaAgent?: AgentKind | undefined;
  chiaModelId?: string | undefined;
  chiaEffort?: ReasoningEffort | undefined;
  autoLightweightSummarize?: boolean | undefined;
  autoResumeEnabled?: boolean | undefined;
  autoResumePaused?: boolean | undefined;
  notifyNeedsDecisionOnly?: boolean | undefined;
  autoSelfHealEnabled?: boolean | undefined;
  autoPushAfterHeal?: boolean | undefined;
  autoCleanMergedWorktree?: boolean | undefined;
  autoSmartArchiveEnabled?: boolean | undefined;
  autoReflectionEnabled?: boolean | undefined;
  shadowReviewEnabled?: boolean | undefined;
  deltaReflectionEnabled?: boolean | undefined;
  worktreeDepStrategy?: WorktreeDepStrategy | undefined;
  browserOpenWebIn?: "in_app" | "external" | undefined;
  browserOpenLocalIn?: "in_app" | "external" | undefined;
  browserShowFullUrl?: boolean | undefined;
  browserSavePasswords?: boolean | undefined;
  browserAutoSignIn?: boolean | undefined;
  computerBackgroundMode?: boolean | undefined;
  computerAutoVerifyShot?: boolean | undefined;
  browserHistoryItems?: BrowserHistoryEntry[] | undefined;
  browserSitePermissions?: BrowserSitePermissionEntry[] | undefined;
  replyPolish?: ReplyPolishSettings | undefined;
  customModelIds?: string[] | undefined;
  composerState?: ComposerGlobalState | undefined;
  layoutState?: LayoutGlobalState | undefined;
}

const TOP_LEVEL_SCALAR_GLOBAL_KEYS = [
  "schemaVersion",
  "displayName",
  "defaultWorkerAgent",
  "defaultWorkerModelId",
  "defaultWorkerEffort",
  "defaultConductorAgent",
  "defaultConductorModelId",
  "defaultConductorEffort",
  "defaultReviewerAgent",
  "defaultReviewerModelId",
  "defaultReviewerEffort",
  "lightweightAgent",
  "lightweightModelId",
  "lightweightEffort",
  "chiaModelMode",
  "chiaAgent",
  "chiaModelId",
  "chiaEffort",
  "autoLightweightSummarize",
  "autoResumeEnabled",
  "autoResumePaused",
  "notifyNeedsDecisionOnly",
  "autoSelfHealEnabled",
  "autoPushAfterHeal",
  "autoCleanMergedWorktree",
  "autoSmartArchiveEnabled",
  "autoReflectionEnabled",
  "shadowReviewEnabled",
  "deltaReflectionEnabled",
  "worktreeDepStrategy",
  "browserOpenWebIn",
  "browserOpenLocalIn",
  "browserShowFullUrl",
  "browserSavePasswords",
  "browserAutoSignIn",
  "computerBackgroundMode",
  "computerAutoVerifyShot",
  "browserHistoryItems",
  "browserSitePermissions",
  "replyPolish",
  "customModelIds",
] as const;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function asString(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

function asStringArray(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const items = value.filter((item): item is string => typeof item === "string" && item.trim().length > 0);
  return items;
}

function asBoolean(value: unknown): boolean | undefined {
  return typeof value === "boolean" ? value : undefined;
}

function asNumber(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

function asAgentKind(value: unknown): AgentKind | undefined {
  return value === "claude_code" || value === "codex" || value === "antigravity"
    ? value
    : undefined;
}

function asReasoningEffort(value: unknown): ReasoningEffort | undefined {
  return isReasoningEffort(value) ? value : undefined;
}

function asWorktreeDepStrategy(value: unknown): WorktreeDepStrategy | undefined {
  return value === "auto" || value === "skip" || value === "force"
    ? value
    : undefined;
}

function asOpenTarget(value: unknown): "in_app" | "external" | undefined {
  return value === "in_app" || value === "external" ? value : undefined;
}

function asApprovalMode(
  value: unknown
): "auto_approve" | "ask_permission" | "plan_only" | undefined {
  return value === "auto_approve" ||
    value === "ask_permission" ||
    value === "plan_only"
    ? value
    : undefined;
}

function asChiaModelMode(value: unknown): "follow_conductor" | "custom" | undefined {
  return value === "follow_conductor" || value === "custom" ? value : undefined;
}

function asDraftWorktreeMode(
  value: unknown
): "isolated_worktree" | "current_branch" | undefined {
  return value === "isolated_worktree" || value === "current_branch"
    ? value
    : undefined;
}

function asExecutionMode(value: unknown): ExecutionMode | undefined {
  return value === "standard" || value === "orchestrator" ? value : undefined;
}

function asModelEffortConfig(value: unknown): ModelEffortConfig | undefined {
  if (!isPlainObject(value)) return undefined;
  const agent = asAgentKind(value["agent"]);
  const modelId = asString(value["modelId"]);
  const effort = asReasoningEffort(value["effort"]);
  if (!agent || modelId === undefined || !effort) return undefined;
  return { agent, modelId, effort };
}

function readLegacyOrchModels(orch: unknown): {
  planner: ModelEffortConfig | undefined;
  worker: ModelEffortConfig | undefined;
} {
  if (!isPlainObject(orch)) return { planner: undefined, worker: undefined };
  return {
    planner: asModelEffortConfig(orch["planner"]),
    worker: asModelEffortConfig(orch["worker"]),
  };
}

function asExecutionConfig(value: unknown): ExecutionConfig | undefined {
  if (!isPlainObject(value)) return undefined;
  const mode = asExecutionMode(value["mode"]);
  const standard = asModelEffortConfig(value["standard"]);
  const orch = readLegacyOrchModels(value["orchestrator"]);
  const subagent = asModelEffortConfig(value["subagent"]) ?? orch.worker;
  if (!mode || !standard || !orch.planner || !subagent) return undefined;
  return {
    mode,
    standard,
    orchestrator: { planner: orch.planner },
    subagent,
  };
}

function asBrowserHistoryItems(value: unknown): BrowserHistoryEntry[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out: BrowserHistoryEntry[] = [];
  for (const item of value) {
    if (!isPlainObject(item)) continue;
    const id = asString(item["id"]);
    const title = asString(item["title"]);
    const url = asString(item["url"]);
    const domain = asString(item["domain"]);
    const visitedAt = asString(item["visitedAt"]);
    if (id !== undefined && title !== undefined && url !== undefined && domain !== undefined && visitedAt !== undefined) {
      out.push({ id, title, url, domain, visitedAt });
    }
  }
  return out;
}

function asBrowserSitePermissionStatus(
  value: unknown
): BrowserSitePermissionEntry["status"] | undefined {
  return value === "許可" || value === "ブロック" || value === "確認"
    ? value
    : undefined;
}

function asBrowserSitePermissions(
  value: unknown
): BrowserSitePermissionEntry[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out: BrowserSitePermissionEntry[] = [];
  for (const item of value) {
    if (!isPlainObject(item)) continue;
    const id = asString(item["id"]);
    const site = asString(item["site"]);
    const permission = asString(item["permission"]);
    const status = asBrowserSitePermissionStatus(item["status"]);
    if (id !== undefined && site !== undefined && permission !== undefined && status !== undefined) {
      const isDefault = asBoolean(item["isDefault"]);
      out.push(isDefault !== undefined ? { id, site, permission, status, isDefault } : { id, site, permission, status });
    }
  }
  return out;
}

function assignIfDefined<T extends object, K extends keyof T>(
  target: T,
  key: K,
  value: T[K] | undefined
): void {
  if (value !== undefined) {
    target[key] = value;
  }
}

function pickTopLevelGlobalSettings(source: Record<string, unknown>): GlobalSettingsPayload {
  const out: GlobalSettingsPayload = {};
  assignIfDefined(out, "schemaVersion", asNumber(source["schemaVersion"]));
  assignIfDefined(out, "displayName", asString(source["displayName"]));
  assignIfDefined(out, "defaultWorkerAgent", asAgentKind(source["defaultWorkerAgent"]));
  assignIfDefined(out, "defaultWorkerModelId", asString(source["defaultWorkerModelId"]));
  assignIfDefined(out, "defaultWorkerEffort", asReasoningEffort(source["defaultWorkerEffort"]));
  assignIfDefined(out, "defaultConductorAgent", asAgentKind(source["defaultConductorAgent"]));
  assignIfDefined(out, "defaultConductorModelId", asString(source["defaultConductorModelId"]));
  assignIfDefined(out, "defaultConductorEffort", asReasoningEffort(source["defaultConductorEffort"]));
  assignIfDefined(out, "defaultReviewerAgent", asAgentKind(source["defaultReviewerAgent"]));
  assignIfDefined(out, "defaultReviewerModelId", asString(source["defaultReviewerModelId"]));
  assignIfDefined(out, "defaultReviewerEffort", asReasoningEffort(source["defaultReviewerEffort"]));
  assignIfDefined(out, "lightweightAgent", asAgentKind(source["lightweightAgent"]));
  assignIfDefined(out, "lightweightModelId", asString(source["lightweightModelId"]));
  assignIfDefined(out, "lightweightEffort", asReasoningEffort(source["lightweightEffort"]));
  assignIfDefined(out, "chiaModelMode", asChiaModelMode(source["chiaModelMode"]));
  assignIfDefined(out, "chiaAgent", asAgentKind(source["chiaAgent"]));
  assignIfDefined(out, "chiaModelId", asString(source["chiaModelId"]));
  assignIfDefined(out, "chiaEffort", asReasoningEffort(source["chiaEffort"]));
  assignIfDefined(out, "autoLightweightSummarize", asBoolean(source["autoLightweightSummarize"]));
  assignIfDefined(out, "autoResumeEnabled", asBoolean(source["autoResumeEnabled"]));
  assignIfDefined(out, "autoResumePaused", asBoolean(source["autoResumePaused"]));
  assignIfDefined(out, "notifyNeedsDecisionOnly", asBoolean(source["notifyNeedsDecisionOnly"]));
  assignIfDefined(out, "autoSelfHealEnabled", asBoolean(source["autoSelfHealEnabled"]));
  assignIfDefined(out, "autoPushAfterHeal", asBoolean(source["autoPushAfterHeal"]));
  assignIfDefined(out, "autoCleanMergedWorktree", asBoolean(source["autoCleanMergedWorktree"]));
  assignIfDefined(out, "autoSmartArchiveEnabled", asBoolean(source["autoSmartArchiveEnabled"]));
  assignIfDefined(out, "autoReflectionEnabled", asBoolean(source["autoReflectionEnabled"]));
  assignIfDefined(out, "shadowReviewEnabled", asBoolean(source["shadowReviewEnabled"]));
  assignIfDefined(out, "deltaReflectionEnabled", asBoolean(source["deltaReflectionEnabled"]));
  assignIfDefined(out, "worktreeDepStrategy", asWorktreeDepStrategy(source["worktreeDepStrategy"]));
  assignIfDefined(out, "browserOpenWebIn", asOpenTarget(source["browserOpenWebIn"]));
  assignIfDefined(out, "browserOpenLocalIn", asOpenTarget(source["browserOpenLocalIn"]));
  assignIfDefined(out, "browserShowFullUrl", asBoolean(source["browserShowFullUrl"]));
  assignIfDefined(out, "browserSavePasswords", asBoolean(source["browserSavePasswords"]));
  assignIfDefined(out, "browserAutoSignIn", asBoolean(source["browserAutoSignIn"]));
  assignIfDefined(out, "computerBackgroundMode", asBoolean(source["computerBackgroundMode"]));
  assignIfDefined(out, "computerAutoVerifyShot", asBoolean(source["computerAutoVerifyShot"]));
  assignIfDefined(out, "browserHistoryItems", asBrowserHistoryItems(source["browserHistoryItems"]));
  assignIfDefined(out, "browserSitePermissions", asBrowserSitePermissions(source["browserSitePermissions"]));
  assignIfDefined(out, "replyPolish", parseReplyPolishSettings(source["replyPolish"]));
  assignIfDefined(out, "customModelIds", asStringArray(source["customModelIds"]));
  return out;
}

function pickComposerGlobalState(source: Record<string, unknown>): ComposerGlobalState {
  const out: ComposerGlobalState = {};
  assignIfDefined(out, "executionConfig", asExecutionConfig(source["executionConfig"]));
  assignIfDefined(out, "executionConfigVersion", asNumber(source["executionConfigVersion"]));
  assignIfDefined(out, "selectedAgent", asAgentKind(source["selectedAgent"]));
  assignIfDefined(out, "selectedModelId", asString(source["selectedModelId"]));
  assignIfDefined(out, "selectedEffort", asReasoningEffort(source["selectedEffort"]));
  assignIfDefined(out, "orchestratorMode", asBoolean(source["orchestratorMode"]));
  assignIfDefined(out, "orchestratorSubagentModelId", asString(source["orchestratorSubagentModelId"]));
  assignIfDefined(out, "orchestratorSubagentEffort", asReasoningEffort(source["orchestratorSubagentEffort"]));
  assignIfDefined(out, "goalMode", asBoolean(source["goalMode"]));
  assignIfDefined(out, "approvalMode", asApprovalMode(source["approvalMode"]));
  assignIfDefined(out, "draftWorktreeMode", asDraftWorktreeMode(source["draftWorktreeMode"]));
  return out;
}

function pickLayoutGlobalState(source: Record<string, unknown>): LayoutGlobalState {
  const out: LayoutGlobalState = {};
  assignIfDefined(out, "isRightSideOpen", asBoolean(source["isRightSideOpen"]));
  assignIfDefined(out, "isSessionMenuOpen", asBoolean(source["isSessionMenuOpen"]));
  assignIfDefined(out, "isLeftSidebarCollapsed", asBoolean(source["isLeftSidebarCollapsed"]));
  return out;
}

/**
 * Returns `true` when `raw` holds at least one persisted global setting entry
 * (distinguishing real saved global configs from an uninitialized `{}`).
 */
export function hasPersistedGlobalSettings(raw: unknown): boolean {
  if (!isPlainObject(raw)) return false;
  for (const key of TOP_LEVEL_SCALAR_GLOBAL_KEYS) {
    if (raw[key] !== undefined) return true;
  }
  if (isPlainObject(raw["composerState"]) && Object.keys(raw["composerState"]).length > 0) {
    return true;
  }
  if (isPlainObject(raw["layoutState"]) && Object.keys(raw["layoutState"]).length > 0) {
    return true;
  }
  return false;
}

/**
 * Extracts Tier 1 (user/PC global) settings from a legacy `workspace-state.json`
 * object for zero-loss migration when `~/.chiasma/config.json` does not exist yet.
 */
export function extractLegacyGlobalSettingsFromWorkspace(
  workspaceData: Record<string, unknown> | null
): GlobalSettingsPayload {
  if (!isPlainObject(workspaceData)) return {};
  const extracted = pickTopLevelGlobalSettings(workspaceData);

  const uiSession = isPlainObject(workspaceData["uiSessionState"])
    ? workspaceData["uiSessionState"]
    : null;
  const directComposer = isPlainObject(workspaceData["composerState"])
    ? workspaceData["composerState"]
    : null;
  const composerMerged: ComposerGlobalState = {
    ...(uiSession ? pickComposerGlobalState(uiSession) : {}),
    ...(directComposer ? pickComposerGlobalState(directComposer) : {}),
  };
  if (Object.keys(composerMerged).length > 0) {
    extracted.composerState = composerMerged;
  }

  const directLayout = isPlainObject(workspaceData["layoutState"])
    ? workspaceData["layoutState"]
    : null;
  const layoutMerged: LayoutGlobalState = {
    ...(uiSession ? pickLayoutGlobalState(uiSession) : {}),
    ...(directLayout ? pickLayoutGlobalState(directLayout) : {}),
  };
  if (Object.keys(layoutMerged).length > 0) {
    extracted.layoutState = layoutMerged;
  }

  return extracted;
}

export interface RoleEfforts {
  worker?: ReasoningEffort;
  conductor?: ReasoningEffort;
  reviewer?: ReasoningEffort;
  lightweight?: ReasoningEffort;
}

/** Picks the valid per-role efforts from a settings payload; invalid or missing roles are omitted. */
export function extractRoleEfforts(data: Partial<Record<keyof GlobalSettingsPayload, unknown>>): RoleEfforts {
  const out: RoleEfforts = {};
  const worker = asReasoningEffort(data.defaultWorkerEffort);
  if (worker !== undefined) out.worker = worker;
  const conductor = asReasoningEffort(data.defaultConductorEffort);
  if (conductor !== undefined) out.conductor = conductor;
  const reviewer = asReasoningEffort(data.defaultReviewerEffort);
  if (reviewer !== undefined) out.reviewer = reviewer;
  const lightweight = asReasoningEffort(data.lightweightEffort);
  if (lightweight !== undefined) out.lightweight = lightweight;
  return out;
}

/**
 * Overlays `primary` global settings on top of any legacy settings extracted from
 * `fallbackLegacy`, merging nested `composerState` and `layoutState` objects.
 */
export function mergeGlobalSettings(
  primary: Record<string, unknown> | null,
  fallbackLegacy: Record<string, unknown> | null
): GlobalSettingsPayload {
  const base = extractLegacyGlobalSettingsFromWorkspace(fallbackLegacy);
  if (!isPlainObject(primary)) return base;

  const primaryScalar = pickTopLevelGlobalSettings(primary);
  const primaryComposer = isPlainObject(primary["composerState"])
    ? pickComposerGlobalState(primary["composerState"])
    : undefined;
  const primaryLayout = isPlainObject(primary["layoutState"])
    ? pickLayoutGlobalState(primary["layoutState"])
    : undefined;

  const merged: GlobalSettingsPayload = {
    ...base,
    ...primaryScalar,
  };

  const mergedComposer = {
    ...(base.composerState ?? {}),
    ...(primaryComposer ?? {}),
  };
  if (Object.keys(mergedComposer).length > 0) {
    merged.composerState = mergedComposer;
  }

  const mergedLayout = {
    ...(base.layoutState ?? {}),
    ...(primaryLayout ?? {}),
  };
  if (Object.keys(mergedLayout).length > 0) {
    merged.layoutState = mergedLayout;
  }

  return merged;
}
