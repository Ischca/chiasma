import { BRIDGE_BASE_URL, apiFetch } from "./api";
import type { AttentionQueueItem, SupervisorStopReason } from "./sessionSupervisor";
import { isJsonRecord, readJsonRecord } from "./workspaceGuards";
import type { WorkEntityRef, WorkEntitySection } from "./workEntity";
import type { AgentKind } from "../types/kanban";

export type ResidentPermission = "observe" | "auto_resume" | "auto_fix";

export type ChiaActionPermission = "deny" | "ask" | "auto";

export type ChiaOperationKind =
  | "pr_merge"
  | "issue_close"
  | "production_deploy"
  | "propose_new_task"
  | "auto_start_new_task";

export interface ChiaOperationPermissions {
  prMerge: ChiaActionPermission;
  issueClose: ChiaActionPermission;
  productionDeploy: ChiaActionPermission;
  proposeNewTask: ChiaActionPermission;
  autoStartNewTask: ChiaActionPermission;
}

export const DEFAULT_CHIA_OPERATION_PERMISSIONS: ChiaOperationPermissions = {
  prMerge: "deny",
  issueClose: "deny",
  productionDeploy: "deny",
  proposeNewTask: "deny",
  autoStartNewTask: "deny",
};

export interface ResidentAgentConfig {
  enabled: boolean;
  permission: ResidentPermission;
  autoWorktreeReclaim: boolean;
  operationPermissions?: ChiaOperationPermissions | undefined;
  productionDeployCommand?: string | null | undefined;
  maxConcurrentAutoStarts?: number | undefined;
}

export interface ResidentProjectStatus {
  projectId: string;
  projectName: string;
  enabled: boolean;
  permission: ResidentPermission;
  autoWorktreeReclaim: boolean;
  operationPermissions: ChiaOperationPermissions;
  productionDeployCommand?: string | undefined;
  maxConcurrentAutoStarts: number;
  inFlight: boolean;
  lastTickEpoch: number;
  lastOutcome: string;
  consecutiveFailures: number;
  nextAllowedTickEpoch: number;
  watchedPrCount: number;
  watchedIssueCount: number;
  interruptedCount: number;
  incompleteCount: number;
  attentionCount: number;
  lastError?: string | undefined;
  lastActionSummary?: string | undefined;
}

export interface ResidentStatusResponse {
  status: string;
  paused: boolean;
  projects: ResidentProjectStatus[];
}

export interface ResidentAttentionItem {
  projectId: string;
  projectName: string;
  id: string;
  kind: "epic_sub_item" | "quick_session";
  epicId?: string | undefined;
  epicName?: string | undefined;
  title: string;
  agent: string;
  stopReason: string;
  reasonLabel: string;
  questionSummary: string;
  lastActionText?: string | undefined;
  prNumber?: number | undefined;
  prUrl?: string | undefined;
  waitingMs: number;
  blockedWorkCount: number;
  priorityScore: number;
}

export function toChiaActionPermission(raw: unknown): ChiaActionPermission {
  if (raw === "ask" || raw === "auto") return raw;
  return "deny";
}

export function parseOperationPermissions(raw: unknown): ChiaOperationPermissions {
  if (!isJsonRecord(raw)) return { ...DEFAULT_CHIA_OPERATION_PERMISSIONS };
  return {
    prMerge: toChiaActionPermission(raw["prMerge"] ?? raw["pr_merge"]),
    issueClose: toChiaActionPermission(raw["issueClose"] ?? raw["issue_close"]),
    productionDeploy: toChiaActionPermission(raw["productionDeploy"] ?? raw["production_deploy"]),
    proposeNewTask: toChiaActionPermission(raw["proposeNewTask"] ?? raw["propose_new_task"]),
    autoStartNewTask: toChiaActionPermission(raw["autoStartNewTask"] ?? raw["auto_start_new_task"]),
  };
}

function toPermission(raw: unknown): ResidentPermission {
  if (raw === "auto_resume" || raw === "auto_fix") return raw;
  return "observe";
}

function strOr(rec: Record<string, unknown>, key: string, fallback = ""): string {
  const val = rec[key];
  return typeof val === "string" ? val : fallback;
}

function numOr(rec: Record<string, unknown>, key: string, fallback = 0): number {
  const val = rec[key];
  return typeof val === "number" ? val : fallback;
}

function parseProjectStatus(raw: unknown): ResidentProjectStatus | null {
  if (!isJsonRecord(raw)) return null;
  const projectId = strOr(raw, "projectId");
  if (!projectId) return null;
  return {
    projectId,
    projectName: strOr(raw, "projectName", projectId),
    enabled: raw["enabled"] === true,
    permission: toPermission(raw["permission"]),
    autoWorktreeReclaim: raw["autoWorktreeReclaim"] === true,
    operationPermissions: parseOperationPermissions(raw["operationPermissions"]),
    productionDeployCommand:
      typeof raw["productionDeployCommand"] === "string"
        ? raw["productionDeployCommand"]
        : undefined,
    maxConcurrentAutoStarts: numOr(raw, "maxConcurrentAutoStarts", 1),
    inFlight: raw["inFlight"] === true,
    lastTickEpoch: numOr(raw, "lastTickEpoch"),
    lastOutcome: strOr(raw, "lastOutcome", "idle"),
    consecutiveFailures: numOr(raw, "consecutiveFailures"),
    nextAllowedTickEpoch: numOr(raw, "nextAllowedTickEpoch"),
    watchedPrCount: numOr(raw, "watchedPrCount"),
    watchedIssueCount: numOr(raw, "watchedIssueCount"),
    interruptedCount: numOr(raw, "interruptedCount"),
    incompleteCount: numOr(raw, "incompleteCount"),
    attentionCount: numOr(raw, "attentionCount"),
    lastError: typeof raw["lastError"] === "string" ? raw["lastError"] : undefined,
    lastActionSummary: typeof raw["lastActionSummary"] === "string" ? raw["lastActionSummary"] : undefined,
  };
}

function parseAttentionItem(raw: unknown): ResidentAttentionItem | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  const projectId = strOr(raw, "projectId");
  if (!id || !projectId) return null;
  const kind = raw["kind"] === "epic_sub_item" ? "epic_sub_item" : "quick_session";
  return {
    projectId,
    projectName: strOr(raw, "projectName", projectId),
    id,
    kind,
    epicId: typeof raw["epicId"] === "string" ? raw["epicId"] : undefined,
    epicName: typeof raw["epicName"] === "string" ? raw["epicName"] : undefined,
    title: strOr(raw, "title", id),
    agent: strOr(raw, "agent", "codex"),
    stopReason: strOr(raw, "stopReason"),
    reasonLabel: strOr(raw, "reasonLabel"),
    questionSummary: strOr(raw, "questionSummary"),
    lastActionText: typeof raw["lastActionText"] === "string" ? raw["lastActionText"] : undefined,
    prNumber: typeof raw["prNumber"] === "number" ? raw["prNumber"] : undefined,
    prUrl: typeof raw["prUrl"] === "string" ? raw["prUrl"] : undefined,
    waitingMs: numOr(raw, "waitingMs"),
    blockedWorkCount: numOr(raw, "blockedWorkCount", 1),
    priorityScore: numOr(raw, "priorityScore"),
  };
}

export async function fetchResidentStatus(): Promise<ResidentStatusResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/resident/status`);
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  const rawProjects = Array.isArray(data["projects"]) ? data["projects"] : [];
  const projects = rawProjects.map(parseProjectStatus).filter((p): p is ResidentProjectStatus => p !== null);
  return {
    status: "ok",
    paused: data["paused"] === true,
    projects,
  };
}

export async function setResidentPaused(paused: boolean): Promise<boolean> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/resident/pause`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ paused }),
  });
  const data = await readJsonRecord(res);
  return data?.["status"] === "ok";
}

export async function fetchResidentAttention(): Promise<ResidentAttentionItem[]> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/resident/attention`);
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok" || !Array.isArray(data["items"])) return [];
  return data["items"].map(parseAttentionItem).filter((i): i is ResidentAttentionItem => i !== null);
}

function toAgentKind(raw: string): AgentKind {
  return raw === "claude_code" || raw === "antigravity" ? raw : "codex";
}

function toSupervisorStopReason(raw: string): SupervisorStopReason {
  switch (raw) {
    case "disconnected":
    case "rate_limit":
    case "cli_error":
    case "auth_required":
    case "no_diff_confirm":
    case "needs_input":
    case "approval_wait":
    case "ci_or_conflict":
    case "idle_timeout":
      return raw;
    default:
      return "needs_input";
  }
}

/**
 * Chia が出す要対応（操作の承認待ち・本番反映の失敗）は、`id` がセッションではないので Chia の画面を開く。
 * `stopReason` は `toSupervisorStopReason` で丸めると区別できなくなるため、丸める前の値で決める。
 */
export function resolveResidentAttentionTarget(
  r: Pick<ResidentAttentionItem, "stopReason" | "kind" | "id" | "epicId" | "projectId">
): { ref: WorkEntityRef; section?: WorkEntitySection | undefined } {
  if (r.stopReason.startsWith("chia_approval_")) return { ref: { kind: "chia_resident" }, section: "approvals" };
  if (r.stopReason === "chia_production_deploy_failed") {
    return { ref: { kind: "chia_resident" }, section: "activity" };
  }
  if (r.kind === "epic_sub_item" && r.epicId) {
    return { ref: { kind: "epic_sub_item", sessionId: r.id, epicId: r.epicId, projectId: r.projectId } };
  }
  return { ref: { kind: "quick_session", sessionId: r.id, projectId: r.projectId } };
}

function enrichExistingAttentionItem(
  existing: AttentionQueueItem,
  r: ResidentAttentionItem,
): AttentionQueueItem {
  const preferResidentReason =
    r.stopReason === "ci_or_conflict" || r.stopReason === "no_diff_confirm";
  return {
    ...existing,
    prNumber: existing.prNumber ?? r.prNumber,
    prUrl: existing.prUrl ?? r.prUrl,
    lastActionText: existing.lastActionText ?? r.lastActionText,
    ...(preferResidentReason
      ? {
          stopReason: toSupervisorStopReason(r.stopReason),
          reasonLabel: r.reasonLabel || existing.reasonLabel,
          questionSummary: r.questionSummary || existing.questionSummary,
          nextActionText: r.questionSummary || existing.nextActionText,
        }
      : {}),
  };
}

export function mergeResidentAttentionItems(
  localItems: AttentionQueueItem[],
  residentAttention: ResidentAttentionItem[],
): AttentionQueueItem[] {
  const merged: AttentionQueueItem[] = [...localItems];
  const indexBySession = new Map<string, number>();
  merged.forEach((item, idx) => indexBySession.set(`${item.projectId ?? ""}:${item.id}`, idx));
  const seenResidentKeys = new Set<string>();
  for (const r of residentAttention) {
    const residentKey = `${r.projectId}:${r.id}:${r.prNumber ?? ""}:${r.stopReason}`;
    if (seenResidentKeys.has(residentKey)) continue;
    seenResidentKeys.add(residentKey);
    const existingIdx = indexBySession.get(`${r.projectId}:${r.id}`);
    if (existingIdx !== undefined) {
      const existing = merged[existingIdx];
      if (existing && (existing.prNumber === undefined || existing.prNumber === r.prNumber)) {
        merged[existingIdx] = enrichExistingAttentionItem(existing, r);
        continue;
      }
    }
    merged.push({
      id: r.id,
      projectId: r.projectId,
      projectName: r.projectName,
      kind: r.kind,
      epicId: r.epicId,
      epicName: r.epicName,
      title: r.title,
      agent: toAgentKind(r.agent),
      stopReason: toSupervisorStopReason(r.stopReason),
      reasonLabel: r.reasonLabel,
      questionSummary: r.questionSummary,
      lastActionText: r.lastActionText,
      nextActionText: r.questionSummary,
      prNumber: r.prNumber,
      prUrl: r.prUrl,
      options: [],
      waitingMs: r.waitingMs,
      blockedWorkCount: r.blockedWorkCount,
      priorityScore: r.priorityScore,
      ...resolveResidentAttentionTarget(r),
    });
  }
  return merged.sort((a, b) => b.priorityScore - a.priorityScore);
}
