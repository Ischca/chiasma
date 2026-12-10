import type {
  AgentCapabilityItem,
  AgentKind,
  CenterMode,
  CompressedSessionCapsuleItem,
  ConnectivityReport,
  EpicGroup,
  HarnessComponentItem,
  HarnessLessonItem,
  LinkedIssueInfo,
  LinkedPrInfo,
  PastedImageAttachment,
  PrDetailsData,
  ProjectsPayload,
  ProviderAuthQuotaStatus,
  QuickStandaloneSession,
  ReasoningEffort,
  SessionLogEntry,
  SettingsTabId,
  ToolchainStatus,
  WorkspaceInfo,
  WorktreeFileStat,
  SessionLinkSource,
} from "../types/kanban";
import { normalizeSessionLinks, type SessionLinkFields } from "./sessionLinks";
import type { StreamRawEvent } from "./sessionStream";

export type JsonRecord = Record<string, unknown>;

export function isJsonRecord(value: unknown): value is JsonRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export async function readJsonUnknown(res: Response): Promise<unknown> {
  try {
    const raw: unknown = await res.json();
    return raw;
  } catch {
    return null;
  }
}

export async function readJsonRecord(res: Response): Promise<JsonRecord | null> {
  const raw = await readJsonUnknown(res);
  return isJsonRecord(raw) ? raw : null;
}

export function parseJsonUnknown(raw: string): unknown {
  const parsed: unknown = JSON.parse(raw);
  return parsed;
}

export function parseJsonRecord(raw: string): JsonRecord | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    return isJsonRecord(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

export function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value : fallback;
}

export function asNumber(value: unknown, fallback = 0): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

export function isAgentKind(value: unknown): value is AgentKind {
  return value === "claude_code" || value === "codex" || value === "antigravity";
}

export function isToolchainStatus(value: unknown): value is ToolchainStatus {
  return (
    isJsonRecord(value) &&
    typeof value["id"] === "string" &&
    typeof value["display_name"] === "string" &&
    typeof value["available"] === "boolean"
  );
}

export function isProviderAuthQuotaStatus(value: unknown): value is ProviderAuthQuotaStatus {
  return (
    isJsonRecord(value) &&
    isAgentKind(value["id"]) &&
    typeof value["display_name"] === "string" &&
    typeof value["available"] === "boolean" &&
    typeof value["logged_in"] === "boolean" &&
    typeof value["auth_method"] === "string" &&
    (value["accounts"] === undefined ||
      (Array.isArray(value["accounts"]) && value["accounts"].every(isProviderAccountStatus)))
  );
}

function isProviderAccountStatus(value: unknown): boolean {
  return (
    isJsonRecord(value) &&
    typeof value["id"] === "string" &&
    typeof value["label"] === "string" &&
    typeof value["logged_in"] === "boolean" &&
    typeof value["active"] === "boolean" &&
    typeof value["login_command"] === "string"
  );
}

export function isConnectivityReport(value: unknown): value is ConnectivityReport {
  return (
    isJsonRecord(value) &&
    (value["overall"] === "healthy" || value["overall"] === "degraded" || value["overall"] === "broken") &&
    Array.isArray(value["nodes"]) &&
    Array.isArray(value["edges"])
  );
}

export function isSessionLogEntry(value: unknown): value is SessionLogEntry {
  return (
    isJsonRecord(value) &&
    typeof value["id"] === "string" &&
    (value["role"] === "user" || value["role"] === "assistant" || value["role"] === "tool") &&
    typeof value["content"] === "string"
  );
}

export function filterArray<T>(value: unknown, guard: (item: unknown) => item is T): T[] {
  if (!Array.isArray(value)) return [];
  return value.filter(guard);
}

export function isPrDetailsData(value: unknown): value is PrDetailsData {
  return (
    isJsonRecord(value) &&
    typeof value["number"] === "number" &&
    typeof value["title"] === "string" &&
    typeof value["url"] === "string"
  );
}

export function isAgentCapabilityItem(value: unknown): value is AgentCapabilityItem {
  return (
    isJsonRecord(value) &&
    typeof value["id"] === "string" &&
    typeof value["name"] === "string"
  );
}

export function isWorkspaceInfo(value: unknown): value is WorkspaceInfo {
  return (
    isJsonRecord(value) &&
    typeof value["repoPath"] === "string" &&
    typeof value["repoName"] === "string"
  );
}

export function isProjectsPayload(value: unknown): value is ProjectsPayload {
  return (
    isJsonRecord(value) &&
    typeof value["activeSpaceId"] === "string" &&
    typeof value["activeProjectId"] === "string" &&
    Array.isArray(value["spaces"]) &&
    Array.isArray(value["projects"])
  );
}

export function isHarnessLessonItem(value: unknown): value is HarnessLessonItem {
  return (
    isJsonRecord(value) &&
    typeof value["id"] === "string" &&
    typeof value["targetComponent"] === "string" &&
    typeof value["appliedPatch"] === "string"
  );
}

export function isStreamRawEvent(value: unknown): value is StreamRawEvent {
  return isJsonRecord(value);
}

export function isWorktreeFileStat(value: unknown): value is WorktreeFileStat {
  return (
    isJsonRecord(value) &&
    typeof value["path"] === "string" &&
    typeof value["additions"] === "number" &&
    typeof value["deletions"] === "number"
  );
}

export function findLastUserEntry(logs: SessionLogEntry[]): SessionLogEntry | undefined {
  for (let i = logs.length - 1; i >= 0; i--) {
    const entry = logs[i];
    if (entry?.role === "user") return entry;
  }
  return undefined;
}

export function stripSavedImageDataUrls(
  logs?: SessionLogEntry[]
): SessionLogEntry[] | undefined {
  return logs?.map((entry) =>
    entry.images && entry.images.some((img) => img.savedPath && img.dataUrl)
      ? {
          ...entry,
          images: entry.images.map((img) =>
            img.savedPath ? { ...img, dataUrl: undefined } : img
          ),
        }
      : entry
  );
}

function isOptionalList(value: unknown, isEntry: (entry: unknown) => boolean): boolean {
  return value == null || (Array.isArray(value) && value.every(isEntry));
}

function isWorkspaceSession(value: unknown): boolean {
  return (
    isJsonRecord(value) &&
    typeof value["id"] === "string" &&
    isOptionalList(
      value["sessionLogs"],
      (log) =>
        isJsonRecord(log) &&
        typeof log["content"] === "string" &&
        isOptionalList(log["images"], isJsonRecord)
    )
  );
}

function isWorkspaceEpic(value: unknown): boolean {
  return (
    isJsonRecord(value) &&
    typeof value["id"] === "string" &&
    Array.isArray(value["items"]) &&
    value["items"].every(isWorkspaceSession)
  );
}

function isOptionalArrayOf(
  data: JsonRecord,
  key: string,
  guard: (v: unknown) => boolean
): boolean {
  if (!(key in data)) return true;
  const val = data[key];
  return Array.isArray(val) && val.every(guard);
}

function isValidSaveVersion(data: JsonRecord): boolean {
  if (!("workspaceSaveVersion" in data)) return true;
  const ver = data["workspaceSaveVersion"];
  return typeof ver === "number" && Number.isSafeInteger(ver) && ver >= 0;
}

export function isWorkspaceStatePayload(
  data: unknown,
  repoPath: string
): data is JsonRecord {
  if (!isJsonRecord(data) || "error" in data) return false;
  if (!("epics" in data) && !("quickSessions" in data)) return false;
  if (!isOptionalArrayOf(data, "epics", isWorkspaceEpic)) return false;
  if (!isOptionalArrayOf(data, "quickSessions", isWorkspaceSession)) return false;
  if ("workspaceRepository" in data && data["workspaceRepository"] !== repoPath) return false;
  return isValidSaveVersion(data);
}

export interface ReloadComposerState {
  repoPath: string;
  activeEpicId: string;
  selectedQuickId: string | null;
  selectedSubItemId: string | null;
  centerMode: CenterMode;
  promptInput: string;
  pastedImages?: PastedImageAttachment[] | undefined;
  attachedContextItems?: string[] | undefined;
}

export function isReasoningEffort(value: unknown): value is ReasoningEffort {
  return value === "off" || value === "minimal" || value === "dynamic";
}

const SETTINGS_TAB_IDS = new Set<string>([
  "general",
  "agents",
  "browser",
  "computer_use",
  "worktree_pr",
  "smart_archive",
  "harness",
  "mcp",
]);

export function isSettingsTabId(value: unknown): value is SettingsTabId {
  return typeof value === "string" && SETTINGS_TAB_IDS.has(value);
}

export function isEpicGroup(value: unknown): value is EpicGroup {
  return isJsonRecord(value) && typeof value["id"] === "string" && typeof value["name"] === "string";
}

export function isQuickStandaloneSession(value: unknown): value is QuickStandaloneSession {
  return isJsonRecord(value) && typeof value["id"] === "string" && typeof value["title"] === "string";
}

export function isCompressedSessionCapsuleItem(value: unknown): value is CompressedSessionCapsuleItem {
  return isJsonRecord(value) && typeof value["sessionId"] === "string";
}

export function isSignalAborted(signal: AbortSignal): boolean {
  return signal.aborted;
}

export function isHarnessComponentItem(value: unknown): value is HarnessComponentItem {
  return isJsonRecord(value) && typeof value["id"] === "string" && typeof value["kind"] === "string";
}

export function parseLinkedPrInfo(value: unknown): LinkedPrInfo | undefined {
  if (!isJsonRecord(value)) return undefined;
  const num = value["number"];
  if (typeof num !== "number" || !Number.isFinite(num) || num <= 0) return undefined;
  const url = typeof value["url"] === "string" ? value["url"] : "";
  const state = typeof value["state"] === "string" ? value["state"] : "OPEN";
  const result: LinkedPrInfo = { number: num, url, state };
  if (typeof value["isDraft"] === "boolean") result.isDraft = value["isDraft"];
  if (typeof value["reviewDecision"] === "string") result.reviewDecision = value["reviewDecision"];
  const source = parseSessionLinkSource(value["linkSource"]);
  if (source) result.linkSource = source;
  return result;
}

function parseSessionLinkSource(value: unknown): SessionLinkSource | undefined {
  return value === "manual" || value === "auto" || value === "issue_start" ? value : undefined;
}

export function parseLinkedIssueInfo(value: unknown): LinkedIssueInfo | undefined {
  if (!isJsonRecord(value)) return undefined;
  const num = value["number"];
  if (typeof num !== "number" || !Number.isSafeInteger(num) || num <= 0) return undefined;
  const result: LinkedIssueInfo = {
    number: num,
    url: typeof value["url"] === "string" ? value["url"] : "",
    state: typeof value["state"] === "string" ? value["state"] : "OPEN",
  };
  if (typeof value["body"] === "string") result.body = value["body"];
  if (Array.isArray(value["labels"])) {
    result.labels = value["labels"].filter((l): l is string => typeof l === "string");
  }
  const source = parseSessionLinkSource(value["linkSource"]);
  if (source) result.linkSource = source;
  return result;
}

function parseLinkArray<T>(value: unknown, parse: (v: unknown) => T | undefined): T[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out: T[] = [];
  for (const v of value) {
    const parsed = parse(v);
    if (parsed !== undefined) out.push(parsed);
  }
  return out;
}

/**
 * 保存データから Issue / PR 紐付けのフィールドを復元する。配列がなく単一フィールドだけの
 * 古い保存データは配列へ移し、単一フィールドは主の Issue / PR のミラーに揃える。
 */
export function parseSessionLinkFields(raw: SessionLinkFields): SessionLinkFields {
  return normalizeSessionLinks({
    issueNumber: typeof raw.issueNumber === "number" ? raw.issueNumber : undefined,
    issueBody: typeof raw.issueBody === "string" ? raw.issueBody : undefined,
    issueUrl: typeof raw.issueUrl === "string" ? raw.issueUrl : undefined,
    issueLabels: Array.isArray(raw.issueLabels) ? raw.issueLabels : undefined,
    issueState: typeof raw.issueState === "string" ? raw.issueState : undefined,
    linkedPr: parseLinkedPrInfo(raw.linkedPr),
    linkedIssues: parseLinkArray(raw.linkedIssues, parseLinkedIssueInfo),
    linkedPrs: parseLinkArray(raw.linkedPrs, parseLinkedPrInfo),
    suppressedAutoPrNumbers: parsePositiveNumberArray(raw.suppressedAutoPrNumbers),
    suppressedAutoIssueNumbers: parsePositiveNumberArray(raw.suppressedAutoIssueNumbers),
  });
}

export function isLinkedPrInfo(value: unknown): value is LinkedPrInfo {
  return parseLinkedPrInfo(value) !== undefined;
}

export function parsePositiveNumberArray(value: unknown): number[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const unique = new Set<number>();
  for (const item of value) {
    if (typeof item === "number" && Number.isSafeInteger(item) && item > 0) {
      unique.add(item);
    }
  }
  return unique.size > 0 ? [...unique] : undefined;
}
