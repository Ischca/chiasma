import { BRIDGE_BASE_URL, apiFetch } from "./api";
import {
  parseOperationPermissions,
  type ChiaOperationKind,
  type ChiaOperationPermissions,
  type ResidentAttentionItem,
  type ResidentPermission,
  type ResidentStatusResponse,
} from "./residentAgent";
import { isJsonRecord, readJsonRecord } from "./workspaceGuards";

export type ChiaLifecycleState =
  | "disabled"
  | "paused"
  | "idle"
  | "monitoring"
  | "acting"
  | "waiting_human";

export type ChiaActionKind =
  | "auto_fix_pr"
  | "auto_resume"
  | "confirm_near_completion"
  | "escalate_attention"
  | "monitor"
  | "none";

export interface ChiaPriorityFactors {
  progressScore: number;
  stallScore: number;
  dependencyScore: number;
  nearCompletionScore: number;
  totalScore: number;
}

export interface ChiaCandidate {
  projectId: string;
  projectName: string;
  sessionId: string;
  kind: string;
  epicId?: string | undefined;
  epicName?: string | undefined;
  title: string;
  permission: string;
  actionKind: ChiaActionKind;
  executableAutonomously: boolean;
  reason: string;
  factors: ChiaPriorityFactors;
  prNumber?: number | undefined;
  prUrl?: string | undefined;
  stopReason: string;
  waitingMs: number;
  blockedWorkCount: number;
}

export interface ChiaDecision {
  evaluatedAtEpoch: number;
  state: ChiaLifecycleState;
  summary: string;
  topCandidate?: ChiaCandidate | undefined;
  candidateCount: number;
  permittedProjectCount: number;
}

export interface ChiaHistoryEntry {
  id: string;
  timestampEpoch: number;
  lastTimestampEpoch?: number | undefined;
  count?: number | undefined;
  eventType: string;
  projectId?: string | undefined;
  projectName?: string | undefined;
  sessionId?: string | undefined;
  actionKind: string;
  summary: string;
  reason: string;
  outcome: string;
}

export type ChiaBaseShape = "prism" | "sprout" | "cloud" | "star";
export type ChiaBgColor = "indigo" | "mint" | "peach" | "sky" | "lavender" | "amber";
export type ChiaOutfit = "collar" | "hoodie" | "cape" | "vest" | "scarf";
export type ChiaAccessory =
  | "none"
  | "antenna"
  | "glasses"
  | "headphones"
  | "beret"
  | "magnifier"
  | "wrench"
  | "clipboard"
  | "crown";

export interface ChiaAppearanceConfig {
  baseShape: ChiaBaseShape;
  bgColor: ChiaBgColor;
  outfit: ChiaOutfit;
  accessory: ChiaAccessory;
}

export const DEFAULT_CHIA_APPEARANCE: ChiaAppearanceConfig = {
  baseShape: "prism",
  bgColor: "indigo",
  outfit: "collar",
  accessory: "antenna",
};

export type ChiaActivityPhase =
  | "monitoring"
  | "judging"
  | "delegating"
  | "executing"
  | "waiting_human"
  | "completed"
  | "paused"
  | "disabled"
  | "disconnected";

export interface ChiaActiveBotSummary {
  id: string;
  role: string;
  objective: string;
  status: string;
  sessionId: string;
  projectId: string;
}

export interface ChiaLatestOutcome {
  summary: string;
  reason?: string | undefined;
  outcome: string;
  timestampEpoch: number;
  projectName?: string | undefined;
  sessionId?: string | undefined;
  isRecent: boolean;
}

export interface ChiaActiveRunSummary {
  projectId: string;
  projectName: string;
  sessionId: string;
  actionKind: string;
  summary: string;
  status: string;
  startedAtEpoch: number;
}

export interface ChiaLlmErrorInfo {
  code: string;
  kindLabel: string;
  provider: string;
  providerLabel: string;
  accountId: string;
  modelId: string;
  reason: string;
  recoveryAction: string;
  authRequired: boolean;
  occurredAtEpoch: number;
  source?: string | undefined;
  targetProjectId?: string | undefined;
  targetProjectName?: string | undefined;
  targetSessionId?: string | undefined;
  targetTitle?: string | undefined;
}

export interface ChiaApprovalWaitInfo {
  source: "bot" | "run";
  projectId: string;
  projectName?: string | undefined;
  sessionId: string;
  title: string;
  summary: string;
}

export interface ChiaActivityState {
  phase: ChiaActivityPhase;
  label: string;
  isActive: boolean;
  targetProjectId?: string | undefined;
  targetProjectName?: string | undefined;
  targetSessionId?: string | undefined;
  targetTitle?: string | undefined;
  rationale?: string | undefined;
  workSummary: string;
  activeBots: ChiaActiveBotSummary[];
  activeBotCount: number;
  activeRuns?: ChiaActiveRunSummary[] | undefined;
  latestOutcome?: ChiaLatestOutcome | undefined;
  llmError?: ChiaLlmErrorInfo | undefined;
  approvalWait?: ChiaApprovalWaitInfo | undefined;
  updatedAtEpoch: number;
}

export interface ChiaModelSpec {
  agent: string;
  model: string;
  effort: string;
  configuredEffort?: string | undefined;
}

export interface ChiaRuntimeSummary {
  lastPatrolEpoch?: number | undefined;
  nextPatrolEpoch?: number | undefined;
  enabledProjectCount: number;
  totalProjectCount: number;
  watchedPrCount: number;
  watchedIssueCount: number;
  monitoredSessionCount: number;
  pendingApprovalCount: number;
  inactiveReasons: string[];
  inactiveReasonLabels: string[];
}

export interface ChiaStatusResponse {
  status: string;
  name: string;
  builtIn: boolean;
  paused: boolean;
  appearance: ChiaAppearanceConfig;
  decision: ChiaDecision;
  candidates: ChiaCandidate[];
  history: ChiaHistoryEntry[];
  activity?: ChiaActivityState | undefined;
  llmError?: ChiaLlmErrorInfo | undefined;
  modelSpec?: ChiaModelSpec | undefined;
  runtimeSummary?: ChiaRuntimeSummary | undefined;
}

export type KarteCategory =
  | "work_preference"
  | "strength"
  | "growth_area"
  | "decision_tendency"
  | "good_habit"
  | "improvable_habit";

export type KarteSource = "inferred" | "explicit_user";

export interface ChiaKarteEntry {
  id: string;
  category: KarteCategory;
  topic: string;
  observation: string;
  evidenceSummary: string;
  guidanceStrategy: string;
  source: KarteSource;
  confidencePercent: number;
  evidenceCount: number;
  counterEvidenceCount: number;
  lastCounterEvidenceSummary?: string | undefined;
  userCorrected: boolean;
  createdAtEpoch: number;
  updatedAtEpoch: number;
}

export interface ChiaKarteCategoryOption {
  value: KarteCategory;
  label: string;
}

export interface ChiaKarteTraitContract {
  topic: string;
  defaultCategory: KarteCategory;
  allowedObservations: string[];
  allowedGuidanceStrategies: string[];
}

export interface ChiaKarteResponse {
  status: string;
  learningEnabled: boolean;
  updatedAtEpoch: number;
  entries: ChiaKarteEntry[];
  allowedCategories: ChiaKarteCategoryOption[];
  allowedTraits: ChiaKarteTraitContract[];
}

export type ChiaKarteCorrectionResult =
  | { ok: true; entry: ChiaKarteEntry }
  | { ok: false; error: string };

export type ChiaBotRole = "developer" | "qa" | "researcher" | "coordinator";
export type ChiaBotStatus = "idle" | "running" | "paused" | "retired";

export interface ChiaBotInstance {
  id: string;
  role: ChiaBotRole;
  roleLabel: string;
  projectId: string;
  agent: string;
  effectivePermission: string;
  status: ChiaBotStatus;
  depth: number;
  reuseCount: number;
  worktreePath?: string | undefined;
  engineKind: string;
  updatedAtEpoch: number;
}

export interface ChiaBotTask {
  id: string;
  /** 実行中または承認待ちの試行を識別する。再開時は新しいIDに切り替わる。 */
  attemptId?: string | undefined;
  planId?: string | undefined;
  botId: string;
  projectId: string;
  /** 依頼元のセッション。実在しない `chia-chat-<projectId>` や `chia-<projectId>` のこともある。 */
  sessionId: string;
  /** 実際に動いているセッション（`<sessionId>--<id>`）。起動前は undefined。 */
  executionSessionId?: string | undefined;
  role: ChiaBotRole;
  objective: string;
  dependsOn: string[];
  status: string;
  retryCount: number;
  resultSummary?: string | undefined;
  errorMessage?: string | undefined;
  updatedAtEpoch: number;
}

export interface ChiaBotsResponse {
  status: string;
  bots: ChiaBotInstance[];
  tasks: ChiaBotTask[];
}

export interface ChiaOutcomeMetrics {
  avgCompletionSecs: number;
  completionSamples: number;
  humanPromptCount: number;
  stalledCount: number;
  reworkRatePct: number;
  failureRatePct: number;
  qualityScorePct: number;
}

export interface ChiaPolicyAdjustment {
  id: string;
  policyKey: string;
  description: string;
  rationale: string;
  active: boolean;
  rolledBack: boolean;
  rollbackReason?: string | undefined;
  baselineQualityPct: number;
  baselineFailureRatePct: number;
  baselineReworkRatePct: number;
  nearCompletionBoost: number;
  parallelResearchEnabled: boolean;
  createdAtEpoch: number;
  updatedAtEpoch: number;
}

export interface ChiaGrowthResponse {
  status: string;
  activeNearCompletionBoost: number;
  parallelResearchEnabled: boolean;
  metrics: ChiaOutcomeMetrics;
  policies: ChiaPolicyAdjustment[];
}

function strOr(rec: Record<string, unknown>, key: string, fallback = ""): string {
  const val = rec[key];
  return typeof val === "string" ? val : fallback;
}

function numOr(rec: Record<string, unknown>, key: string, fallback = 0): number {
  const val = rec[key];
  return typeof val === "number" ? val : fallback;
}

function toLifecycleState(raw: unknown): ChiaLifecycleState {
  switch (raw) {
    case "paused":
    case "idle":
    case "monitoring":
    case "acting":
    case "waiting_human":
      return raw;
    default:
      return "disabled";
  }
}

function toActionKind(raw: unknown): ChiaActionKind {
  switch (raw) {
    case "auto_fix_pr":
    case "auto_resume":
    case "confirm_near_completion":
    case "escalate_attention":
    case "monitor":
      return raw;
    default:
      return "none";
  }
}

function parseFactors(raw: unknown): ChiaPriorityFactors {
  if (!isJsonRecord(raw)) {
    return {
      progressScore: 0,
      stallScore: 0,
      dependencyScore: 0,
      nearCompletionScore: 0,
      totalScore: 0,
    };
  }
  return {
    progressScore: numOr(raw, "progressScore"),
    stallScore: numOr(raw, "stallScore"),
    dependencyScore: numOr(raw, "dependencyScore"),
    nearCompletionScore: numOr(raw, "nearCompletionScore"),
    totalScore: numOr(raw, "totalScore"),
  };
}

function parseCandidate(raw: unknown): ChiaCandidate | null {
  if (!isJsonRecord(raw)) return null;
  const projectId = strOr(raw, "projectId");
  const sessionId = strOr(raw, "sessionId");
  if (!projectId || !sessionId) return null;
  return {
    projectId,
    projectName: strOr(raw, "projectName", projectId),
    sessionId,
    kind: strOr(raw, "kind", "quick_session"),
    epicId: typeof raw["epicId"] === "string" ? raw["epicId"] : undefined,
    epicName: typeof raw["epicName"] === "string" ? raw["epicName"] : undefined,
    title: strOr(raw, "title", sessionId),
    permission: strOr(raw, "permission", "observe"),
    actionKind: toActionKind(raw["actionKind"]),
    executableAutonomously: raw["executableAutonomously"] === true,
    reason: strOr(raw, "reason"),
    factors: parseFactors(raw["factors"]),
    prNumber: typeof raw["prNumber"] === "number" ? raw["prNumber"] : undefined,
    prUrl: typeof raw["prUrl"] === "string" ? raw["prUrl"] : undefined,
    stopReason: strOr(raw, "stopReason"),
    waitingMs: numOr(raw, "waitingMs"),
    blockedWorkCount: numOr(raw, "blockedWorkCount"),
  };
}

function parseDecision(raw: unknown): ChiaDecision {
  if (!isJsonRecord(raw)) {
    return {
      evaluatedAtEpoch: 0,
      state: "disabled",
      summary: "",
      candidateCount: 0,
      permittedProjectCount: 0,
    };
  }
  const top = parseCandidate(raw["topCandidate"]) ?? undefined;
  return {
    evaluatedAtEpoch: numOr(raw, "evaluatedAtEpoch"),
    state: toLifecycleState(raw["state"]),
    summary: strOr(raw, "summary"),
    topCandidate: top,
    candidateCount: numOr(raw, "candidateCount"),
    permittedProjectCount: numOr(raw, "permittedProjectCount"),
  };
}

function parseHistoryEntry(raw: unknown): ChiaHistoryEntry | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  if (!id) return null;
  return {
    id,
    timestampEpoch: numOr(raw, "timestampEpoch"),
    lastTimestampEpoch: typeof raw["lastTimestampEpoch"] === "number" ? raw["lastTimestampEpoch"] : undefined,
    count: typeof raw["count"] === "number" ? raw["count"] : undefined,
    eventType: strOr(raw, "eventType", "decision"),
    projectId: typeof raw["projectId"] === "string" ? raw["projectId"] : undefined,
    projectName: typeof raw["projectName"] === "string" ? raw["projectName"] : undefined,
    sessionId: typeof raw["sessionId"] === "string" ? raw["sessionId"] : undefined,
    actionKind: strOr(raw, "actionKind", "none"),
    summary: strOr(raw, "summary"),
    reason: strOr(raw, "reason"),
    outcome: strOr(raw, "outcome", "ok"),
  };
}

const BASE_SHAPES: readonly ChiaBaseShape[] = ["prism", "sprout", "cloud", "star"];
const BG_COLORS: readonly ChiaBgColor[] = ["indigo", "mint", "peach", "sky", "lavender", "amber"];
const OUTFITS: readonly ChiaOutfit[] = ["collar", "hoodie", "cape", "vest", "scarf"];
const ACCESSORIES: readonly ChiaAccessory[] = [
  "antenna",
  "none",
  "glasses",
  "headphones",
  "beret",
  "magnifier",
  "wrench",
  "clipboard",
  "crown",
];

function pickEnum<T extends string>(raw: unknown, allowed: readonly T[], fallback: T): T {
  if (typeof raw !== "string") return fallback;
  return allowed.find((v) => v === raw) ?? fallback;
}

function parseAppearance(raw: unknown): ChiaAppearanceConfig {
  if (!isJsonRecord(raw)) return DEFAULT_CHIA_APPEARANCE;
  return {
    baseShape: pickEnum(raw["baseShape"], BASE_SHAPES, "prism"),
    bgColor: pickEnum(raw["bgColor"], BG_COLORS, "indigo"),
    outfit: pickEnum(raw["outfit"], OUTFITS, "collar"),
    accessory: pickEnum(raw["accessory"], ACCESSORIES, "antenna"),
  };
}

const ACTIVITY_PHASES: readonly ChiaActivityPhase[] = [
  "monitoring",
  "judging",
  "delegating",
  "executing",
  "waiting_human",
  "completed",
  "paused",
  "disabled",
  "disconnected",
];

const ACTIVITY_LABELS: Record<ChiaActivityPhase, string> = {
  monitoring: "監視中",
  judging: "LLM判断中",
  delegating: "委任中",
  executing: "実行中",
  waiting_human: "判断待ち",
  completed: "完了",
  paused: "一時停止",
  disabled: "無効",
  disconnected: "通信断",
};

const RECENT_COMPLETION_WINDOW_SECS = 120;

function parseActiveBotSummary(raw: unknown): ChiaActiveBotSummary | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  if (!id) return null;
  return {
    id,
    role: strOr(raw, "role", "researcher"),
    objective: strOr(raw, "objective"),
    status: strOr(raw, "status", "running"),
    sessionId: strOr(raw, "sessionId"),
    projectId: strOr(raw, "projectId"),
  };
}

function parseLatestOutcome(raw: unknown): ChiaLatestOutcome | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const summary = strOr(raw, "summary");
  if (!summary) return undefined;
  return {
    summary,
    reason: typeof raw["reason"] === "string" ? raw["reason"] : undefined,
    outcome: strOr(raw, "outcome", "acted"),
    timestampEpoch: numOr(raw, "timestampEpoch"),
    projectName: typeof raw["projectName"] === "string" ? raw["projectName"] : undefined,
    sessionId: typeof raw["sessionId"] === "string" ? raw["sessionId"] : undefined,
    isRecent: raw["isRecent"] === true,
  };
}

function parseActiveRunSummary(raw: unknown): ChiaActiveRunSummary | null {
  if (!isJsonRecord(raw)) return null;
  const sessionId = strOr(raw, "sessionId");
  const projectId = strOr(raw, "projectId");
  if (!sessionId || !projectId) return null;
  return {
    projectId,
    projectName: strOr(raw, "projectName"),
    sessionId,
    actionKind: strOr(raw, "actionKind", "auto_resume"),
    summary: strOr(raw, "summary"),
    status: strOr(raw, "status", "running"),
    startedAtEpoch: numOr(raw, "startedAtEpoch"),
  };
}

function optStr(raw: Record<string, unknown>, key: string): string | undefined {
  const v = raw[key];
  return typeof v === "string" && v.trim() ? v.trim() : undefined;
}

function parseLlmErrorInfo(raw: unknown): ChiaLlmErrorInfo | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const code = strOr(raw, "code");
  if (!code) return undefined;
  return {
    code,
    kindLabel: strOr(raw, "kindLabel"),
    provider: strOr(raw, "provider"),
    providerLabel: strOr(raw, "providerLabel"),
    accountId: strOr(raw, "accountId"),
    modelId: strOr(raw, "modelId"),
    reason: strOr(raw, "reason"),
    recoveryAction: strOr(raw, "recoveryAction"),
    authRequired: raw["authRequired"] === true,
    occurredAtEpoch: numOr(raw, "occurredAtEpoch"),
    source: optStr(raw, "source"),
    targetProjectId: optStr(raw, "targetProjectId"),
    targetProjectName: optStr(raw, "targetProjectName"),
    targetSessionId: optStr(raw, "targetSessionId"),
    targetTitle: optStr(raw, "targetTitle"),
  };
}

function parseApprovalWaitInfo(raw: unknown): ChiaApprovalWaitInfo | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const projectId = strOr(raw, "projectId");
  const sessionId = strOr(raw, "sessionId");
  if (!projectId || !sessionId) return undefined;
  return {
    source: raw["source"] === "bot" ? "bot" : "run",
    projectId,
    projectName: typeof raw["projectName"] === "string" ? raw["projectName"] : undefined,
    sessionId,
    title: strOr(raw, "title"),
    summary: strOr(raw, "summary"),
  };
}

function parseActivityState(raw: unknown): ChiaActivityState | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const phase = pickEnum(raw["phase"], ACTIVITY_PHASES, "monitoring");
  const botsRaw = Array.isArray(raw["activeBots"]) ? raw["activeBots"] : [];
  const activeBots = botsRaw
    .map(parseActiveBotSummary)
    .filter((b): b is ChiaActiveBotSummary => b !== null);
  const runsRaw = Array.isArray(raw["activeRuns"]) ? raw["activeRuns"] : [];
  const activeRuns = runsRaw
    .map(parseActiveRunSummary)
    .filter((r): r is ChiaActiveRunSummary => r !== null);
  return {
    phase,
    label: strOr(raw, "label", ACTIVITY_LABELS[phase]),
    isActive: raw["isActive"] === true,
    targetProjectId: typeof raw["targetProjectId"] === "string" ? raw["targetProjectId"] : undefined,
    targetProjectName: typeof raw["targetProjectName"] === "string" ? raw["targetProjectName"] : undefined,
    targetSessionId: typeof raw["targetSessionId"] === "string" ? raw["targetSessionId"] : undefined,
    targetTitle: typeof raw["targetTitle"] === "string" ? raw["targetTitle"] : undefined,
    rationale: typeof raw["rationale"] === "string" ? raw["rationale"] : undefined,
    workSummary: strOr(raw, "workSummary"),
    activeBots,
    activeBotCount: numOr(raw, "activeBotCount", activeBots.length),
    activeRuns,
    latestOutcome: parseLatestOutcome(raw["latestOutcome"]),
    llmError: parseLlmErrorInfo(raw["llmError"]),
    approvalWait: parseApprovalWaitInfo(raw["approvalWait"]),
    updatedAtEpoch: numOr(raw, "updatedAtEpoch"),
  };
}

function parseModelSpec(raw: unknown): ChiaModelSpec | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const agent = strOr(raw, "agent");
  const model = strOr(raw, "model");
  const effort = strOr(raw, "effort");
  const configuredEffort = strOr(raw, "configuredEffort") || undefined;
  if (!agent || !model) return undefined;
  return configuredEffort
    ? { agent, model, effort, configuredEffort }
    : { agent, model, effort };
}

function parseStatusResponse(data: Record<string, unknown> | null): ChiaStatusResponse | null {
  if (!data || data["status"] !== "ok") return null;
  const candidatesRaw = Array.isArray(data["candidates"]) ? data["candidates"] : [];
  const historyRaw = Array.isArray(data["history"]) ? data["history"] : [];
  return {
    status: "ok",
    name: strOr(data, "name", "Chia"),
    builtIn: data["builtIn"] !== false,
    paused: data["paused"] === true,
    appearance: parseAppearance(data["appearance"]),
    decision: parseDecision(data["decision"]),
    candidates: candidatesRaw
      .map(parseCandidate)
      .filter((c): c is ChiaCandidate => c !== null),
    history: historyRaw
      .map(parseHistoryEntry)
      .filter((h): h is ChiaHistoryEntry => h !== null),
    activity: parseActivityState(data["activity"]),
    llmError: parseLlmErrorInfo(data["llmError"]),
    modelSpec: parseModelSpec(data["modelSpec"]),
    runtimeSummary: parseRuntimeSummary(data["runtimeSummary"]),
  };
}

export function isFailureOutcome(outcome: string | undefined): boolean {
  return outcome === "failed" || outcome === "partial_failure" || outcome === "interrupted";
}

function isCompletionOutcomeHistory(entry: ChiaHistoryEntry): boolean {
  return (
    entry.eventType === "outcome" ||
    entry.eventType === "synthesis" ||
    entry.outcome === "completed" ||
    isFailureOutcome(entry.outcome)
  );
}

function isBotAwaitingApproval(status: string): boolean {
  return status === "awaiting_approval" || status === "approval_wait";
}

function findNameInStatus(
  projectId: string,
  chiaStatus: ChiaStatusResponse
): string | undefined {
  const topCand = chiaStatus.decision.topCandidate;
  if (topCand && topCand.projectId === projectId && topCand.projectName) {
    return topCand.projectName;
  }
  const cand = chiaStatus.candidates.find((c) => c.projectId === projectId && c.projectName);
  if (cand) return cand.projectName;
  return chiaStatus.history.find((h) => h.projectId === projectId && h.projectName)?.projectName;
}

function resolveProjectNameById(
  projectId: string | undefined,
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined
): string | undefined {
  if (!projectId) return undefined;
  const resProj = residentStatus?.projects.find((p) => p.projectId === projectId);
  if (resProj?.projectName) return resProj.projectName;
  if (chiaStatus) {
    const found = findNameInStatus(projectId, chiaStatus);
    if (found) return found;
  }
  return chiaStatus?.activity?.targetProjectId === projectId
    ? latestOutcome?.projectName
    : undefined;
}

function resolveLatestChiaOutcome(
  chiaStatus: ChiaStatusResponse | null,
  nowEpoch: number
): ChiaLatestOutcome | undefined {
  const backendOutcome = chiaStatus?.activity?.latestOutcome;
  if (backendOutcome) {
    const isRecent =
      backendOutcome.timestampEpoch > 0 &&
      nowEpoch - backendOutcome.timestampEpoch <= RECENT_COMPLETION_WINDOW_SECS;
    return { ...backendOutcome, isRecent };
  }
  const h = chiaStatus?.history.find(isCompletionOutcomeHistory);
  if (!h) return undefined;
  return {
    summary: h.summary,
    outcome: h.outcome,
    timestampEpoch: h.timestampEpoch,
    projectName: h.projectName,
    isRecent: h.timestampEpoch > 0 && nowEpoch - h.timestampEpoch <= RECENT_COMPLETION_WINDOW_SECS,
  };
}

function collectLiveChiaBots(
  chiaBots: ChiaBotsResponse | null,
  backendAct: ChiaActivityState | undefined
): ChiaActiveBotSummary[] {
  const liveBots: ChiaActiveBotSummary[] = (chiaBots?.tasks ?? [])
    .filter(
      (t) =>
        t.status === "running" ||
        t.status === "queued" ||
        isBotAwaitingApproval(t.status)
    )
    .map((t) => ({
      id: t.id,
      role: t.role,
      objective: t.objective,
      status: t.status,
      sessionId: t.sessionId,
      projectId: t.projectId,
    }));
  if (chiaBots) return liveBots;
  return backendAct?.activeBots ?? [];
}

function isChiaDisabled(
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null
): boolean {
  const hasEnabled = residentStatus
    ? residentStatus.projects.some((p) => p.enabled)
    : (chiaStatus?.decision.permittedProjectCount ?? 0) > 0;
  return (
    chiaStatus?.decision.state === "disabled" ||
    chiaStatus?.activity?.phase === "disabled" ||
    !hasEnabled
  );
}

function isChiaPaused(
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null
): boolean {
  return (
    chiaStatus?.paused === true ||
    residentStatus?.paused === true ||
    chiaStatus?.decision.state === "paused" ||
    chiaStatus?.activity?.phase === "paused"
  );
}

function isChiaExecuting(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  chiaBots: ChiaBotsResponse | null;
  activeBots: ChiaActiveBotSummary[];
}): boolean {
  const { chiaStatus, residentStatus, chiaBots, activeBots } = params;
  if (residentStatus?.projects.some((p) => p.enabled && p.inFlight)) return true;
  if (activeBots.some((b) => b.status === "running")) return true;
  if (chiaStatus?.activity?.activeRuns?.some((r) => r.status === "running")) return true;
  if (!chiaBots && chiaStatus?.activity?.phase === "executing") return true;
  return false;
}

function isChiaWaitingHuman(params: {
  chiaStatus: ChiaStatusResponse | null;
  activeBots: ChiaActiveBotSummary[];
  attentionItems: readonly ResidentAttentionItem[];
}): boolean {
  const { chiaStatus, activeBots, attentionItems } = params;
  return (
    chiaStatus?.activity?.phase === "waiting_human" ||
    chiaStatus?.decision.state === "waiting_human" ||
    activeBots.some((b) => isBotAwaitingApproval(b.status)) ||
    Boolean(chiaStatus?.activity?.activeRuns?.some((r) => r.status === "awaiting_approval")) ||
    attentionItems.length > 0
  );
}

function firstDefinedString(values: readonly (string | undefined)[]): string | undefined {
  return values.find((v) => typeof v === "string" && v.length > 0);
}

function isWaitingCandidate(c: ChiaCandidate | undefined): boolean {
  return (
    c?.actionKind === "confirm_near_completion" || c?.actionKind === "escalate_attention"
  );
}

interface ResolvedChiaTargetInfo {
  targetProjectId?: string | undefined;
  targetProjectName?: string | undefined;
  targetSessionId?: string | undefined;
  targetTitle?: string | undefined;
  rationale?: string | undefined;
}

function resolveWaitingFailureTarget(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  latestOutcome: ChiaLatestOutcome | undefined;
}): ResolvedChiaTargetInfo | undefined {
  const { chiaStatus, residentStatus, latestOutcome } = params;
  if (!latestOutcome?.isRecent || !isFailureOutcome(latestOutcome.outcome)) return undefined;
  const hist = chiaStatus?.history.find(isCompletionOutcomeHistory);
  const pid = hist?.projectId;
  return {
    targetProjectId: pid,
    targetProjectName:
      latestOutcome.projectName ??
      resolveProjectNameById(pid, chiaStatus, residentStatus, latestOutcome),
    targetSessionId: hist?.sessionId,
    targetTitle: latestOutcome.summary,
    rationale: hist?.reason || latestOutcome.summary,
  };
}

function resolveWaitingCandOrAtt(
  chiaStatus: ChiaStatusResponse | null,
  attentionItems: readonly ResidentAttentionItem[]
): ResolvedChiaTargetInfo | undefined {
  const waitCand = chiaStatus?.candidates.find(isWaitingCandidate);
  if (waitCand) {
    return {
      targetProjectId: waitCand.projectId,
      targetProjectName: waitCand.projectName,
      targetSessionId: waitCand.sessionId,
      targetTitle: waitCand.title,
      rationale: waitCand.reason,
    };
  }
  const firstAtt = attentionItems[0];
  if (!firstAtt) return undefined;
  return {
    targetProjectId: firstAtt.projectId,
    targetProjectName: firstAtt.projectName,
    targetSessionId: firstAtt.id,
    targetTitle: firstAtt.title,
    rationale: firstAtt.questionSummary,
  };
}

function resolveRunTargetInfo(params: {
  run: ChiaActiveRunSummary;
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  latestOutcome: ChiaLatestOutcome | undefined;
  summaryPrefix?: string | undefined;
}): ResolvedChiaTargetInfo {
  const { run, chiaStatus, residentStatus, latestOutcome, summaryPrefix } = params;
  const exactCand = chiaStatus?.candidates.find(
    (c) => c.projectId === run.projectId && c.sessionId === run.sessionId
  );
  const fallbackSummary = summaryPrefix ? `${summaryPrefix}${run.summary}` : run.summary;
  return {
    targetProjectId: run.projectId,
    targetProjectName: firstDefinedString([
      run.projectName,
      resolveProjectNameById(run.projectId, chiaStatus, residentStatus, latestOutcome),
    ]),
    targetSessionId: run.sessionId,
    targetTitle: exactCand ? exactCand.title : run.summary,
    rationale: firstDefinedString([exactCand?.reason, fallbackSummary]),
  };
}

function resolveTopFallbackTarget(
  chiaStatus: ChiaStatusResponse | null
): ResolvedChiaTargetInfo {
  const top = chiaStatus?.decision.topCandidate;
  const summary = chiaStatus?.decision.summary;
  if (!top) return { rationale: summary };
  return {
    targetProjectId: top.projectId,
    targetProjectName: top.projectName,
    targetSessionId: top.sessionId,
    targetTitle: top.title,
    rationale: top.reason,
  };
}

function resolveWaitingBotTarget(
  waitBot: ChiaActiveBotSummary,
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined
): ResolvedChiaTargetInfo {
  return {
    targetProjectId: waitBot.projectId,
    targetProjectName: resolveProjectNameById(
      waitBot.projectId,
      chiaStatus,
      residentStatus,
      latestOutcome
    ),
    targetSessionId: waitBot.sessionId,
    targetTitle: waitBot.objective,
    rationale: `承認待ち: ${waitBot.objective} (${waitBot.role})`,
  };
}

function findCandidateByTarget(
  candidates: readonly ChiaCandidate[],
  targetProjectId: string | undefined,
  targetSessionId: string | undefined
): ChiaCandidate | undefined {
  return candidates.find(
    (c) =>
      (!targetProjectId || c.projectId === targetProjectId) &&
      (!targetSessionId || c.sessionId === targetSessionId)
  );
}

function formatLlmErrorRationale(llmError: ChiaLlmErrorInfo): string {
  return llmError.recoveryAction
    ? `${llmError.reason} / 復旧: ${llmError.recoveryAction}`
    : llmError.reason;
}

export function formatLlmErrorTargetLabel(
  err: ChiaLlmErrorInfo,
  chiaStatus?: ChiaStatusResponse | null
): string {
  const projectLabel = err.targetProjectName ?? err.targetProjectId;
  const matchedTitle = err.targetSessionId
    ? findCandidateByTarget(
        chiaStatus?.candidates ?? [],
        err.targetProjectId,
        err.targetSessionId
      )?.title
    : undefined;
  const sessionLabel = err.targetTitle ?? matchedTitle ?? err.targetSessionId;
  if (projectLabel && sessionLabel) return `${projectLabel} / ${sessionLabel}`;
  return projectLabel ?? sessionLabel ?? "";
}

function resolveLlmErrorTitle(
  llmError: ChiaLlmErrorInfo,
  chiaStatus: ChiaStatusResponse | null,
  targetProjectId: string | undefined,
  targetSessionId: string | undefined
): string | undefined {
  const backendTitle = chiaStatus?.activity?.targetTitle;
  const candTitle = targetSessionId
    ? findCandidateByTarget(chiaStatus?.candidates ?? [], targetProjectId, targetSessionId)?.title
    : undefined;
  return firstDefinedString([llmError.targetTitle, backendTitle, candTitle]);
}

function resolveLlmErrorTarget(
  llmError: ChiaLlmErrorInfo,
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined
): ResolvedChiaTargetInfo {
  const backendAct = chiaStatus?.activity;
  const targetProjectId = firstDefinedString([llmError.targetProjectId, backendAct?.targetProjectId]);
  const targetSessionId = firstDefinedString([llmError.targetSessionId, backendAct?.targetSessionId]);
  const targetProjectName = firstDefinedString([
    llmError.targetProjectName,
    backendAct?.targetProjectName,
    resolveProjectNameById(targetProjectId, chiaStatus, residentStatus, latestOutcome),
  ]);
  const targetTitle = resolveLlmErrorTitle(llmError, chiaStatus, targetProjectId, targetSessionId);
  const rationale = firstDefinedString([backendAct?.rationale, formatLlmErrorRationale(llmError)]);
  return {
    targetProjectId,
    targetProjectName,
    targetSessionId,
    targetTitle,
    rationale,
  };
}

function resolveWaitingBotOrRunTarget(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  activeBots: ChiaActiveBotSummary[];
  latestOutcome: ChiaLatestOutcome | undefined;
}): ResolvedChiaTargetInfo | null {
  const { chiaStatus, residentStatus, activeBots, latestOutcome } = params;
  const waitBot = activeBots.find((b) => isBotAwaitingApproval(b.status));
  if (waitBot) {
    return resolveWaitingBotTarget(waitBot, chiaStatus, residentStatus, latestOutcome);
  }
  const waitRun = (chiaStatus?.activity?.activeRuns ?? []).find(
    (r) => r.status === "awaiting_approval"
  );
  if (waitRun) {
    return resolveRunTargetInfo({
      run: waitRun,
      chiaStatus,
      residentStatus,
      latestOutcome,
      summaryPrefix: "承認待ち: ",
    });
  }
  return null;
}

function resolveWaitingHumanTarget(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  activeBots: ChiaActiveBotSummary[];
  attentionItems: readonly ResidentAttentionItem[];
  latestOutcome: ChiaLatestOutcome | undefined;
}): ResolvedChiaTargetInfo {
  const { chiaStatus, residentStatus, attentionItems, latestOutcome } = params;
  const llmError = chiaStatus?.activity?.llmError ?? chiaStatus?.llmError;
  if (llmError) {
    return resolveLlmErrorTarget(llmError, chiaStatus, residentStatus, latestOutcome);
  }
  const botOrRun = resolveWaitingBotOrRunTarget(params);
  if (botOrRun) return botOrRun;
  return (
    resolveWaitingCandOrAtt(chiaStatus, attentionItems) ??
    resolveWaitingFailureTarget(params) ??
    resolveTopFallbackTarget(chiaStatus)
  );
}

function resolveBackendExecutingTarget(
  backendAct: ChiaActivityState,
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined
): ResolvedChiaTargetInfo {
  const candidates = chiaStatus?.candidates ?? [];
  const exactCand = candidates.find(
    (c) =>
      (!backendAct.targetProjectId || c.projectId === backendAct.targetProjectId) &&
      c.sessionId === backendAct.targetSessionId
  );
  return {
    targetProjectId: backendAct.targetProjectId,
    targetProjectName: firstDefinedString([
      backendAct.targetProjectName,
      resolveProjectNameById(
        backendAct.targetProjectId,
        chiaStatus,
        residentStatus,
        latestOutcome
      ),
    ]),
    targetSessionId: backendAct.targetSessionId,
    targetTitle: firstDefinedString([backendAct.targetTitle, exactCand?.title]),
    rationale: firstDefinedString([backendAct.rationale, exactCand?.reason]),
  };
}

function resolveFallbackExecutingTarget(
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined,
  backendAct: ChiaActivityState | undefined
): ResolvedChiaTargetInfo {
  const projects = residentStatus?.projects ?? [];
  const inFlight = projects.find((p) => p.enabled && p.inFlight);
  const pid = inFlight ? inFlight.projectId : backendAct?.targetProjectId;
  const projectName = resolveProjectNameById(pid, chiaStatus, residentStatus, latestOutcome);
  const candidates = chiaStatus?.candidates ?? [];
  const cand = pid
    ? candidates.find((c) => c.projectId === pid && c.executableAutonomously)
    : undefined;
  if (cand) {
    return {
      targetProjectId: pid,
      targetProjectName: projectName,
      targetSessionId: cand.sessionId,
      targetTitle: cand.title,
      rationale: cand.reason,
    };
  }
  return {
    targetProjectId: pid,
    targetProjectName: projectName,
    targetSessionId: backendAct?.targetSessionId,
    targetTitle: backendAct?.targetTitle,
    rationale: backendAct?.rationale,
  };
}

function resolveExecutingTarget(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  activeBots: ChiaActiveBotSummary[];
  latestOutcome: ChiaLatestOutcome | undefined;
}): ResolvedChiaTargetInfo {
  const { chiaStatus, residentStatus, activeBots, latestOutcome } = params;
  const runningBot = activeBots.find((b) => b.status === "running");
  if (runningBot) {
    return {
      targetProjectId: runningBot.projectId,
      targetProjectName: resolveProjectNameById(
        runningBot.projectId,
        chiaStatus,
        residentStatus,
        latestOutcome
      ),
      targetSessionId: runningBot.sessionId,
      targetTitle: runningBot.objective,
      rationale: `${runningBot.objective} (${runningBot.role})`,
    };
  }
  const backendAct = chiaStatus?.activity;
  const runs = backendAct?.activeRuns ?? [];
  const runningRun = runs.find((r) => r.status === "running");
  if (runningRun) {
    return resolveRunTargetInfo({ run: runningRun, chiaStatus, residentStatus, latestOutcome });
  }
  if (backendAct?.phase === "executing" && backendAct.targetSessionId) {
    return resolveBackendExecutingTarget(backendAct, chiaStatus, residentStatus, latestOutcome);
  }
  return resolveFallbackExecutingTarget(chiaStatus, residentStatus, latestOutcome, backendAct);
}

function resolveCompletedTarget(
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined
): ResolvedChiaTargetInfo {
  const hist = chiaStatus?.history.find(isCompletionOutcomeHistory);
  const pid = firstDefinedString([hist?.projectId, chiaStatus?.activity?.targetProjectId]);
  const fallbackName = resolveProjectNameById(pid, chiaStatus, residentStatus, latestOutcome);
  return {
    targetProjectId: pid,
    targetProjectName: firstDefinedString([latestOutcome?.projectName, fallbackName]),
    targetSessionId: hist?.sessionId,
    targetTitle: latestOutcome?.summary,
    rationale: firstDefinedString([hist?.reason, latestOutcome?.summary]),
  };
}

function resolveMonitoringTarget(
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined
): ResolvedChiaTargetInfo {
  const top = chiaStatus?.decision.topCandidate;
  const pid = top?.projectId ?? chiaStatus?.activity?.targetProjectId;
  return {
    targetProjectId: pid,
    targetProjectName: resolveProjectNameById(pid, chiaStatus, residentStatus, latestOutcome),
    targetSessionId: top?.sessionId,
    targetTitle: top?.title,
    rationale: top?.reason ?? chiaStatus?.decision.summary,
  };
}

function resolveDelegatingTarget(
  chiaStatus: ChiaStatusResponse | null,
  residentStatus: ResidentStatusResponse | null,
  latestOutcome: ChiaLatestOutcome | undefined
): ResolvedChiaTargetInfo {
  const backendAct = chiaStatus?.activity;
  const hasBackendTarget =
    backendAct?.phase === "delegating" &&
    Boolean(
      backendAct.targetProjectId ||
        backendAct.targetSessionId ||
        backendAct.targetTitle ||
        backendAct.rationale
    );
  if (backendAct && hasBackendTarget) {
    return resolveBackendExecutingTarget(
      backendAct,
      chiaStatus,
      residentStatus,
      latestOutcome
    );
  }
  return {
    rationale: backendAct?.phase === "delegating" ? backendAct.workSummary : undefined,
  };
}

function resolveChiaTarget(params: {
  phase: ChiaActivityPhase;
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  activeBots: ChiaActiveBotSummary[];
  attentionItems: readonly ResidentAttentionItem[];
  latestOutcome: ChiaLatestOutcome | undefined;
}): ResolvedChiaTargetInfo {
  const { phase, chiaStatus, residentStatus, latestOutcome } = params;
  if (phase === "delegating") {
    return resolveDelegatingTarget(chiaStatus, residentStatus, latestOutcome);
  }
  if (phase === "executing") return resolveExecutingTarget(params);
  if (phase === "waiting_human") return resolveWaitingHumanTarget(params);
  if (phase === "completed") return resolveCompletedTarget(chiaStatus, residentStatus, latestOutcome);
  return resolveMonitoringTarget(chiaStatus, residentStatus, latestOutcome);
}

function readMatchingBackendSummary(
  phase: ChiaActivityPhase,
  target: ResolvedChiaTargetInfo,
  chiaStatus: ChiaStatusResponse | null
): string | undefined {
  const act = chiaStatus?.activity;
  if (!act || act.phase !== phase || !act.workSummary) return undefined;
  const samePid = !target.targetProjectId || act.targetProjectId === target.targetProjectId;
  const sameSid =
    !target.targetSessionId || !act.targetSessionId || act.targetSessionId === target.targetSessionId;
  return samePid && sameSid ? act.workSummary : undefined;
}

function buildChiaWorkSummary(params: {
  phase: ChiaActivityPhase;
  target: ResolvedChiaTargetInfo;
  chiaStatus: ChiaStatusResponse | null;
  activeBots: ChiaActiveBotSummary[];
  latestOutcome: ChiaLatestOutcome | undefined;
}): string {
  const { phase, target, chiaStatus, activeBots, latestOutcome } = params;
  const backendSummary = readMatchingBackendSummary(phase, target, chiaStatus);
  if (backendSummary) return backendSummary;
  const runningBot = activeBots.find((b) => b.status === "running");
  const queuedCount = activeBots.filter((b) => b.status === "queued").length;
  const byPhase: Partial<Record<ChiaActivityPhase, string | undefined>> = {
    delegating: firstDefinedString([target.rationale, "派生 Bot の計画・結果統合を実行中"]),
    executing: runningBot ? `${runningBot.objective} (${runningBot.role})` : "自律実行中",
    waiting_human: firstDefinedString([target.rationale, target.targetTitle, "人間の確認待ちがあります"]),
    completed: latestOutcome?.summary ?? "直近の作業を完了しました",
    monitoring:
      queuedCount > 0 ? `依存待ち・起動待機中の派生 Bot が ${queuedCount} 件あります` : undefined,
  };
  return (
    firstDefinedString([byPhase[phase], chiaStatus?.decision.summary]) ??
    "許可済みプロジェクトを監視中"
  );
}

function buildInactiveChiaActivity(params: {
  phase: "disconnected" | "paused" | "disabled";
  workSummary: string;
  nowEpoch: number;
  latestOutcome: ChiaLatestOutcome | undefined;
  backendAct?: ChiaActivityState | undefined;
}): ChiaActivityState {
  const target =
    params.phase === "paused" && params.backendAct
      ? {
          targetProjectId: params.backendAct.targetProjectId,
          targetProjectName: params.backendAct.targetProjectName,
        }
      : {};
  return {
    phase: params.phase,
    label: ACTIVITY_LABELS[params.phase],
    isActive: false,
    ...target,
    workSummary: params.workSummary,
    activeBots: [],
    activeBotCount: 0,
    latestOutcome: params.latestOutcome,
    updatedAtEpoch: params.nowEpoch,
  };
}

function resolveActiveChiaPhase(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  chiaBots: ChiaBotsResponse | null;
  activeBots: ChiaActiveBotSummary[];
  attentionItems: readonly ResidentAttentionItem[];
  latestOutcome: ChiaLatestOutcome | undefined;
}): ChiaActivityPhase {
  const act = params.chiaStatus ? params.chiaStatus.activity : undefined;
  const backendPhase = act ? act.phase : undefined;
  if (backendPhase === "judging" || backendPhase === "delegating") {
    return backendPhase;
  }
  if (isChiaExecuting(params)) return "executing";
  if (isChiaWaitingHuman(params)) return "waiting_human";
  if (params.latestOutcome && params.latestOutcome.isRecent) {
    return isFailureOutcome(params.latestOutcome.outcome) ? "waiting_human" : "completed";
  }
  return "monitoring";
}

function resolveActivityLabel(
  phase: ChiaActivityPhase,
  llmError: ChiaLlmErrorInfo | undefined
): string {
  return phase === "waiting_human" && llmError?.authRequired
    ? "認証待ち"
    : ACTIVITY_LABELS[phase];
}

function resolveParallelApprovalWait(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  activeBots: ChiaActiveBotSummary[];
  latestOutcome: ChiaLatestOutcome | undefined;
}): ChiaApprovalWaitInfo | undefined {
  const { chiaStatus, residentStatus, activeBots, latestOutcome } = params;
  const backendWait = chiaStatus?.activity?.approvalWait;
  if (backendWait) return backendWait;
  const waitBot = activeBots.find((b) => isBotAwaitingApproval(b.status));
  if (waitBot) {
    return {
      source: "bot",
      projectId: waitBot.projectId,
      projectName: resolveProjectNameById(waitBot.projectId, chiaStatus, residentStatus, latestOutcome),
      sessionId: waitBot.sessionId,
      title: waitBot.objective,
      summary: `承認待ち: ${waitBot.objective} (${waitBot.role})`,
    };
  }
  const waitRun = (chiaStatus?.activity?.activeRuns ?? []).find(
    (r) => r.status === "awaiting_approval"
  );
  if (!waitRun) return undefined;
  return {
    source: "run",
    projectId: waitRun.projectId,
    projectName:
      waitRun.projectName ||
      resolveProjectNameById(waitRun.projectId, chiaStatus, residentStatus, latestOutcome),
    sessionId: waitRun.sessionId,
    title: waitRun.summary,
    summary: `承認待ち: ${waitRun.summary}`,
  };
}

function buildRunningOrIdleActivity(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  chiaBots: ChiaBotsResponse | null;
  attentionItems: readonly ResidentAttentionItem[];
  latestOutcome: ChiaLatestOutcome | undefined;
  nowEpoch: number;
}): ChiaActivityState {
  const { chiaStatus, residentStatus, chiaBots, attentionItems, latestOutcome, nowEpoch } = params;
  const backendAct = chiaStatus ? chiaStatus.activity : undefined;
  const activeBots = collectLiveChiaBots(chiaBots, backendAct);
  const phase = resolveActiveChiaPhase({
    chiaStatus,
    residentStatus,
    chiaBots,
    activeBots,
    attentionItems,
    latestOutcome,
  });
  const target = resolveChiaTarget({
    phase,
    chiaStatus,
    residentStatus,
    activeBots,
    attentionItems,
    latestOutcome,
  });
  const isActive = phase === "judging" || phase === "delegating" || phase === "executing";
  const showBots =
    isActive || phase === "waiting_human" || activeBots.some((b) => b.status === "queued");
  const visibleBots = showBots ? activeBots : [];
  const llmError = backendAct?.llmError ?? chiaStatus?.llmError;
  const approvalWait = resolveParallelApprovalWait({
    chiaStatus,
    residentStatus,
    activeBots,
    latestOutcome,
  });
  return {
    phase,
    label: resolveActivityLabel(phase, llmError),
    isActive,
    ...target,
    workSummary: buildChiaWorkSummary({
      phase,
      target,
      chiaStatus,
      activeBots: visibleBots,
      latestOutcome,
    }),
    activeBots: visibleBots,
    activeBotCount: visibleBots.length,
    latestOutcome,
    llmError,
    approvalWait,
    updatedAtEpoch: backendAct ? backendAct.updatedAtEpoch : nowEpoch,
  };
}

export function deriveChiaActivityState(params: {
  chiaStatus: ChiaStatusResponse | null;
  residentStatus: ResidentStatusResponse | null;
  chiaBots: ChiaBotsResponse | null;
  attentionItems: readonly ResidentAttentionItem[];
  connectionLost: boolean;
  nowEpoch?: number | undefined;
}): ChiaActivityState {
  const nowEpoch = params.nowEpoch ?? Math.floor(Date.now() / 1000);
  const { chiaStatus, residentStatus, chiaBots, attentionItems, connectionLost } = params;
  const latestOutcome = resolveLatestChiaOutcome(chiaStatus, nowEpoch);

  if (connectionLost) {
    return buildInactiveChiaActivity({
      phase: "disconnected",
      workSummary: "ブリッジとの接続が切断されています",
      nowEpoch,
      latestOutcome: undefined,
    });
  }
  if (isChiaPaused(chiaStatus, residentStatus)) {
    return buildInactiveChiaActivity({
      phase: "paused",
      workSummary: "一時停止中です",
      nowEpoch,
      latestOutcome,
      backendAct: chiaStatus ? chiaStatus.activity : undefined,
    });
  }
  if (isChiaDisabled(chiaStatus, residentStatus)) {
    return buildInactiveChiaActivity({
      phase: "disabled",
      workSummary: "常駐監視が有効なプロジェクトがありません",
      nowEpoch,
      latestOutcome,
    });
  }

  return buildRunningOrIdleActivity({
    chiaStatus,
    residentStatus,
    chiaBots,
    attentionItems,
    latestOutcome,
    nowEpoch,
  });
}

export async function fetchChiaStatus(): Promise<ChiaStatusResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/status`);
  return parseStatusResponse(await readJsonRecord(res));
}

export async function setChiaPaused(paused: boolean): Promise<boolean> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/pause`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ paused }),
  });
  const data = await readJsonRecord(res);
  return data?.["status"] === "ok";
}

export async function fetchChiaHistory(): Promise<ChiaHistoryEntry[]> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/history`);
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok" || !Array.isArray(data["history"])) return [];
  return data["history"]
    .map(parseHistoryEntry)
    .filter((h): h is ChiaHistoryEntry => h !== null);
}

export async function evaluateChiaNow(): Promise<ChiaStatusResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/evaluate`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  });
  return parseStatusResponse(await readJsonRecord(res));
}

export async function cancelChiaEvaluation(): Promise<ChiaStatusResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/cancel`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  });
  return parseStatusResponse(await readJsonRecord(res));
}

function toKarteCategory(raw: unknown): KarteCategory {
  switch (raw) {
    case "work_preference":
    case "strength":
    case "growth_area":
    case "decision_tendency":
    case "good_habit":
    case "improvable_habit":
      return raw;
    default:
      return "work_preference";
  }
}

function parseKarteEntry(raw: unknown): ChiaKarteEntry | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  const topic = strOr(raw, "topic");
  const observation = strOr(raw, "observation");
  if (!id || !topic || !observation) return null;
  return {
    id,
    category: toKarteCategory(raw["category"]),
    topic,
    observation,
    evidenceSummary: strOr(raw, "evidenceSummary"),
    guidanceStrategy: strOr(raw, "guidanceStrategy"),
    source: raw["source"] === "explicit_user" ? "explicit_user" : "inferred",
    confidencePercent: numOr(raw, "confidencePercent", 50),
    evidenceCount: numOr(raw, "evidenceCount", 1),
    counterEvidenceCount: numOr(raw, "counterEvidenceCount"),
    lastCounterEvidenceSummary:
      typeof raw["lastCounterEvidenceSummary"] === "string"
        ? raw["lastCounterEvidenceSummary"]
        : undefined,
    userCorrected: raw["userCorrected"] === true,
    createdAtEpoch: numOr(raw, "createdAtEpoch"),
    updatedAtEpoch: numOr(raw, "updatedAtEpoch"),
  };
}

function parseStringList(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((v): v is string => typeof v === "string" && v.length > 0);
}

function parseKarteCategoryOption(raw: unknown): ChiaKarteCategoryOption | null {
  if (!isJsonRecord(raw)) return null;
  const rawVal = strOr(raw, "value");
  const label = strOr(raw, "label");
  if (!rawVal || !label) return null;
  return { value: toKarteCategory(rawVal), label };
}

function parseKarteTraitContract(raw: unknown): ChiaKarteTraitContract | null {
  if (!isJsonRecord(raw)) return null;
  const topic = strOr(raw, "topic");
  if (!topic) return null;
  return {
    topic,
    defaultCategory: toKarteCategory(raw["defaultCategory"]),
    allowedObservations: parseStringList(raw["allowedObservations"]),
    allowedGuidanceStrategies: parseStringList(raw["allowedGuidanceStrategies"]),
  };
}

export async function fetchChiaKarte(): Promise<ChiaKarteResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/karte`);
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  const rawEntries = Array.isArray(data["entries"]) ? data["entries"] : [];
  const rawCategories = Array.isArray(data["allowedCategories"]) ? data["allowedCategories"] : [];
  const rawTraits = Array.isArray(data["allowedTraits"]) ? data["allowedTraits"] : [];
  return {
    status: "ok",
    learningEnabled: data["learningEnabled"] !== false,
    updatedAtEpoch: numOr(data, "updatedAtEpoch"),
    entries: rawEntries
      .map(parseKarteEntry)
      .filter((e): e is ChiaKarteEntry => e !== null),
    allowedCategories: rawCategories
      .map(parseKarteCategoryOption)
      .filter((c): c is ChiaKarteCategoryOption => c !== null),
    allowedTraits: rawTraits
      .map(parseKarteTraitContract)
      .filter((t): t is ChiaKarteTraitContract => t !== null),
  };
}

export async function upsertChiaKarteEntry(payload: {
  category: KarteCategory;
  topic: string;
  observation: string;
  evidenceSummary?: string;
  guidanceStrategy?: string;
}): Promise<ChiaKarteEntry | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/karte/entry`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  return parseKarteEntry(data["entry"]);
}

export async function correctChiaKarteEntry(payload: {
  id: string;
  category?: KarteCategory;
  observation?: string;
  guidanceStrategy?: string;
  confidencePercent?: number;
}): Promise<ChiaKarteCorrectionResult> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/karte/correct`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    const data = await readJsonRecord(res);
    if (!res.ok || !data || data["status"] !== "ok") {
      const error =
        (data && typeof data["error"] === "string" && data["error"]) ||
        "カルテ項目の訂正に失敗しました";
      return { ok: false, error };
    }
    const entry = parseKarteEntry(data["entry"]);
    if (!entry) {
      return { ok: false, error: "訂正後のカルテ形式が不正です" };
    }
    return { ok: true, entry };
  } catch (err) {
    return {
      ok: false,
      error: err instanceof Error ? err.message : "カルテ項目の訂正に失敗しました",
    };
  }
}

export async function deleteChiaKarteEntry(payload: {
  id?: string;
  clearAll?: boolean;
}): Promise<boolean> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/karte/delete`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await readJsonRecord(res);
  return data?.["status"] === "ok";
}

export async function setChiaKarteLearning(enabled: boolean): Promise<boolean> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/karte/learning`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  const data = await readJsonRecord(res);
  return data?.["status"] === "ok";
}

function toBotRole(raw: unknown): ChiaBotRole {
  switch (raw) {
    case "developer":
    case "qa":
    case "researcher":
    case "coordinator":
      return raw;
    default:
      return "coordinator";
  }
}

function toBotStatus(raw: unknown): ChiaBotStatus {
  switch (raw) {
    case "running":
    case "paused":
    case "retired":
      return raw;
    default:
      return "idle";
  }
}

function parseBotInstance(raw: unknown): ChiaBotInstance | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  const projectId = strOr(raw, "projectId");
  if (!id || !projectId) return null;
  return {
    id,
    role: toBotRole(raw["role"]),
    roleLabel: strOr(raw, "roleLabel"),
    projectId,
    agent: strOr(raw, "agent", "codex"),
    effectivePermission: strOr(raw, "effectivePermission", "observe"),
    status: toBotStatus(raw["status"]),
    depth: numOr(raw, "depth", 1),
    reuseCount: numOr(raw, "reuseCount"),
    worktreePath: typeof raw["worktreePath"] === "string" ? raw["worktreePath"] : undefined,
    engineKind: strOr(raw, "engineKind", "orchestrator"),
    updatedAtEpoch: numOr(raw, "updatedAtEpoch"),
  };
}

function parseBotTask(raw: unknown): ChiaBotTask | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  const botId = strOr(raw, "botId");
  const projectId = strOr(raw, "projectId");
  const sessionId = strOr(raw, "sessionId");
  if (!id || !botId || !projectId || !sessionId) return null;
  const deps = Array.isArray(raw["dependsOn"])
    ? raw["dependsOn"].filter((d): d is string => typeof d === "string")
    : [];
  return {
    id,
    attemptId: typeof raw["attemptId"] === "string" ? raw["attemptId"] : undefined,
    planId: typeof raw["planId"] === "string" ? raw["planId"] : undefined,
    botId,
    projectId,
    sessionId,
    executionSessionId: optStr(raw, "executionSessionId"),
    role: toBotRole(raw["role"]),
    objective: strOr(raw, "objective"),
    dependsOn: deps,
    status: strOr(raw, "status", "queued"),
    retryCount: numOr(raw, "retryCount"),
    resultSummary: typeof raw["resultSummary"] === "string" ? raw["resultSummary"] : undefined,
    errorMessage: typeof raw["errorMessage"] === "string" ? raw["errorMessage"] : undefined,
    updatedAtEpoch: numOr(raw, "updatedAtEpoch"),
  };
}

export async function fetchChiaBots(): Promise<ChiaBotsResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/bots?read_only=1`);
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  const botsRaw = Array.isArray(data["bots"]) ? data["bots"] : [];
  const tasksRaw = Array.isArray(data["tasks"]) ? data["tasks"] : [];
  return {
    status: "ok",
    bots: botsRaw
      .map(parseBotInstance)
      .filter((b): b is ChiaBotInstance => b !== null),
    tasks: tasksRaw
      .map(parseBotTask)
      .filter((t): t is ChiaBotTask => t !== null),
  };
}

export type DelegateChiaResult =
  | { ok: true; tasks: ChiaBotTask[] }
  | { ok: false; error: string };

export async function delegateChiaBots(payload: {
  projectId: string;
  sessionId: string;
  objective: string;
  /** false の場合は個別に再開するまで担当を起動しない。 */
  autoExecute?: boolean;
  engineKind?: string;
  agent?: string;
  worktreePath?: string;
}): Promise<DelegateChiaResult> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/bots/delegate`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    const data = await readJsonRecord(res);
    if (!res.ok || !data || data["status"] !== "ok" || !Array.isArray(data["tasks"])) {
      const message =
        (data && typeof data["error"] === "string" && data["error"]) ||
        (res.status ? `HTTP ${res.status}` : "依頼の送信に失敗しました");
      return { ok: false, error: message };
    }
    return {
      ok: true,
      tasks: data["tasks"]
        .map(parseBotTask)
        .filter((t): t is ChiaBotTask => t !== null),
    };
  } catch (err) {
    return {
      ok: false,
      error: err instanceof Error ? err.message : "通信エラーが発生しました",
    };
  }
}

type BotCompletion = { taskId: string; summary: string } & (
  | { success: true; attemptId?: string | undefined }
  | { success: false; attemptId: string }
);

export async function completeChiaBotTask(
  payload: BotCompletion
): Promise<{ task: ChiaBotTask; aggregatedSummary: string } | null> {
  // 一覧を取り直して中断対象をすり替えない。操作時に表示していた試行だけを渡す。
  if (!payload.success && !strOr(payload, "attemptId").trim()) return null;
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/bots/complete`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  const task = parseBotTask(data["task"]);
  if (!task) return null;
  return {
    task,
    aggregatedSummary: strOr(data, "aggregatedSummary"),
  };
}

export async function controlChiaBot(
  botId: string,
  action: "pause" | "resume" | "retire"
): Promise<ChiaBotInstance | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/bots/control`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ botId, action }),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  return parseBotInstance(data["bot"]);
}

function parseGrowthResponse(data: Record<string, unknown> | null): ChiaGrowthResponse | null {
  if (!data || data["status"] !== "ok") return null;
  const mRaw = isJsonRecord(data["metrics"]) ? data["metrics"] : {};
  const policiesRaw = Array.isArray(data["policies"]) ? data["policies"] : [];
  const policies: ChiaPolicyAdjustment[] = policiesRaw
    .filter(isJsonRecord)
    .map((p) => ({
      id: strOr(p, "id"),
      policyKey: strOr(p, "policyKey"),
      description: strOr(p, "description"),
      rationale: strOr(p, "rationale"),
      active: p["active"] === true,
      rolledBack: p["rolledBack"] === true,
      rollbackReason: typeof p["rollbackReason"] === "string" ? p["rollbackReason"] : undefined,
      baselineQualityPct: numOr(p, "baselineQualityPct", 100),
      baselineFailureRatePct: numOr(p, "baselineFailureRatePct"),
      baselineReworkRatePct: numOr(p, "baselineReworkRatePct"),
      nearCompletionBoost: numOr(p, "nearCompletionBoost"),
      parallelResearchEnabled: p["parallelResearchEnabled"] === true,
      createdAtEpoch: numOr(p, "createdAtEpoch"),
      updatedAtEpoch: numOr(p, "updatedAtEpoch"),
    }))
    .filter((p) => p.id.length > 0 && p.policyKey.length > 0);
  return {
    status: "ok",
    activeNearCompletionBoost: numOr(data, "activeNearCompletionBoost"),
    parallelResearchEnabled: data["parallelResearchEnabled"] === true,
    metrics: {
      avgCompletionSecs: numOr(mRaw, "avgCompletionSecs"),
      completionSamples: numOr(mRaw, "completionSamples"),
      humanPromptCount: numOr(mRaw, "humanPromptCount"),
      stalledCount: numOr(mRaw, "stalledCount"),
      reworkRatePct: numOr(mRaw, "reworkRatePct"),
      failureRatePct: numOr(mRaw, "failureRatePct"),
      qualityScorePct: numOr(mRaw, "qualityScorePct", 100),
    },
    policies,
  };
}

export async function fetchChiaGrowth(): Promise<ChiaGrowthResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/growth`);
  return parseGrowthResponse(await readJsonRecord(res));
}

export async function rollbackChiaPolicy(
  policyId: string,
  reason: string
): Promise<ChiaGrowthResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/growth/rollback`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ policyId, reason }),
  });
  return parseGrowthResponse(await readJsonRecord(res));
}

export async function updateChiaAppearance(
  patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }
): Promise<ChiaAppearanceConfig | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/appearance`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(patch),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  return parseAppearance(data["appearance"]);
}

export type ChiaApprovalStatus = "pending" | "executed" | "rejected" | "invalidated" | "failed";

export interface ChiaApprovalItem {
  id: string;
  projectId: string;
  projectName: string;
  operation: ChiaOperationKind;
  operationLabel: string;
  targetId: string;
  title: string;
  summary: string;
  evidence: string;
  snapshotFingerprint: string;
  prNumber?: number | undefined;
  issueNumber?: number | undefined;
  sessionId?: string | undefined;
  deployCommand?: string | undefined;
  status: ChiaApprovalStatus;
  createdAtEpoch: number;
  resolvedAtEpoch?: number | undefined;
  resolutionReason?: string | undefined;
}

export interface ChiaTaskProposal {
  id: string;
  projectId: string;
  projectName: string;
  issueNumber?: number | undefined;
  title: string;
  evidence: string;
  dedupKey: string;
  status: string;
  sessionId?: string | undefined;
  createdAtEpoch: number;
}

export interface ChiaOperationRecord {
  id: string;
  timestampEpoch: number;
  projectId: string;
  projectName: string;
  operation: ChiaOperationKind;
  operationLabel: string;
  targetId: string;
  outcome: string;
  reason: string;
  detail?: string | undefined;
}

export interface ChiaOperationsResponse {
  status: string;
  approvals: ChiaApprovalItem[];
  proposals: ChiaTaskProposal[];
  records: ChiaOperationRecord[];
}

export interface ChiaProjectOperationSettingsResponse {
  status: string;
  projectId: string;
  projectName: string;
  enabled: boolean;
  permission: ResidentPermission;
  autoWorktreeReclaim: boolean;
  operationPermissions: ChiaOperationPermissions;
  productionDeployCommand?: string | undefined;
  maxConcurrentAutoStarts: number;
}

export interface ChiaOperationSettingsPatch {
  projectId: string;
  enabled?: boolean | undefined;
  permission?: ResidentPermission | undefined;
  autoWorktreeReclaim?: boolean | undefined;
  operationPermissions?: Partial<ChiaOperationPermissions> | undefined;
  productionDeployCommand?: string | null | undefined;
  maxConcurrentAutoStarts?: number | undefined;
}

function toOperationKind(raw: unknown): ChiaOperationKind {
  switch (raw) {
    case "pr_merge":
    case "issue_close":
    case "production_deploy":
    case "propose_new_task":
    case "auto_start_new_task":
      return raw;
    default:
      return "pr_merge";
  }
}

function toApprovalStatus(raw: unknown): ChiaApprovalStatus {
  switch (raw) {
    case "executed":
    case "rejected":
    case "invalidated":
    case "failed":
      return raw;
    default:
      return "pending";
  }
}

function parseApprovalItem(raw: unknown): ChiaApprovalItem | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  const projectId = strOr(raw, "projectId");
  if (!id || !projectId) return null;
  return {
    id,
    projectId,
    projectName: strOr(raw, "projectName", projectId),
    operation: toOperationKind(raw["operation"]),
    operationLabel: strOr(raw, "operationLabel"),
    targetId: strOr(raw, "targetId"),
    title: strOr(raw, "title"),
    summary: strOr(raw, "summary"),
    evidence: strOr(raw, "evidence"),
    snapshotFingerprint: strOr(raw, "snapshotFingerprint"),
    prNumber: typeof raw["prNumber"] === "number" ? raw["prNumber"] : undefined,
    issueNumber: typeof raw["issueNumber"] === "number" ? raw["issueNumber"] : undefined,
    sessionId: typeof raw["sessionId"] === "string" ? raw["sessionId"] : undefined,
    deployCommand: typeof raw["deployCommand"] === "string" ? raw["deployCommand"] : undefined,
    status: toApprovalStatus(raw["status"]),
    createdAtEpoch: numOr(raw, "createdAtEpoch"),
    resolvedAtEpoch: typeof raw["resolvedAtEpoch"] === "number" ? raw["resolvedAtEpoch"] : undefined,
    resolutionReason: typeof raw["resolutionReason"] === "string" ? raw["resolutionReason"] : undefined,
  };
}

function parseTaskProposal(raw: unknown): ChiaTaskProposal | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  const projectId = strOr(raw, "projectId");
  if (!id || !projectId) return null;
  return {
    id,
    projectId,
    projectName: strOr(raw, "projectName", projectId),
    issueNumber: typeof raw["issueNumber"] === "number" ? raw["issueNumber"] : undefined,
    title: strOr(raw, "title"),
    evidence: strOr(raw, "evidence"),
    dedupKey: strOr(raw, "dedupKey"),
    status: strOr(raw, "status", "proposed"),
    sessionId: typeof raw["sessionId"] === "string" ? raw["sessionId"] : undefined,
    createdAtEpoch: numOr(raw, "createdAtEpoch"),
  };
}

function parseOperationRecord(raw: unknown): ChiaOperationRecord | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  const projectId = strOr(raw, "projectId");
  if (!id || !projectId) return null;
  return {
    id,
    timestampEpoch: numOr(raw, "timestampEpoch"),
    projectId,
    projectName: strOr(raw, "projectName", projectId),
    operation: toOperationKind(raw["operation"]),
    operationLabel: strOr(raw, "operationLabel"),
    targetId: strOr(raw, "targetId"),
    outcome: strOr(raw, "outcome"),
    reason: strOr(raw, "reason"),
    detail: typeof raw["detail"] === "string" ? raw["detail"] : undefined,
  };
}

function parseOperationSettings(data: Record<string, unknown> | null): ChiaProjectOperationSettingsResponse | null {
  if (!data || data["status"] !== "ok") return null;
  const projectId = strOr(data, "projectId");
  if (!projectId) return null;
  const permRaw = data["permission"];
  const permission: ResidentPermission =
    permRaw === "auto_resume" || permRaw === "auto_fix" ? permRaw : "observe";
  return {
    status: "ok",
    projectId,
    projectName: strOr(data, "projectName", projectId),
    enabled: data["enabled"] === true,
    permission,
    autoWorktreeReclaim: data["autoWorktreeReclaim"] === true,
    operationPermissions: parseOperationPermissions(data["operationPermissions"]),
    productionDeployCommand:
      typeof data["productionDeployCommand"] === "string"
        ? data["productionDeployCommand"]
        : undefined,
    maxConcurrentAutoStarts: numOr(data, "maxConcurrentAutoStarts", 1),
  };
}

export async function fetchChiaOperations(): Promise<ChiaOperationsResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/operations`);
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  const approvals = Array.isArray(data["approvals"])
    ? data["approvals"].map(parseApprovalItem).filter((x): x is ChiaApprovalItem => x !== null)
    : [];
  const proposals = Array.isArray(data["proposals"])
    ? data["proposals"].map(parseTaskProposal).filter((x): x is ChiaTaskProposal => x !== null)
    : [];
  const records = Array.isArray(data["records"])
    ? data["records"].map(parseOperationRecord).filter((x): x is ChiaOperationRecord => x !== null)
    : [];
  return { status: "ok", approvals, proposals, records };
}

export async function approveChiaOperation(
  approvalId: string
): Promise<{ ok: boolean; approval?: ChiaApprovalItem | undefined; error?: string | undefined }> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/operations/approve`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ approvalId }),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") {
    return { ok: false, error: typeof data?.["error"] === "string" ? data["error"] : "承認の実行に失敗しました" };
  }
  return { ok: true, approval: parseApprovalItem(data["approval"]) ?? undefined };
}

export async function rejectChiaOperation(
  approvalId: string,
  reason?: string
): Promise<{ ok: boolean; approval?: ChiaApprovalItem | undefined; error?: string | undefined }> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/operations/reject`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ approvalId, reason }),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") {
    return { ok: false, error: typeof data?.["error"] === "string" ? data["error"] : "却下に失敗しました" };
  }
  return { ok: true, approval: parseApprovalItem(data["approval"]) ?? undefined };
}

export async function startChiaProposal(
  proposalId: string
): Promise<{ ok: boolean; proposal?: ChiaTaskProposal | undefined; error?: string | undefined }> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/proposals/start`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ proposalId }),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") {
    return { ok: false, error: typeof data?.["error"] === "string" ? data["error"] : "提案タスクの着手に失敗しました" };
  }
  return { ok: true, proposal: parseTaskProposal(data["proposal"]) ?? undefined };
}

export async function dismissChiaProposal(
  proposalId: string,
  reason?: string
): Promise<{ ok: boolean; proposal?: ChiaTaskProposal | undefined; error?: string | undefined }> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/proposals/dismiss`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ proposalId, reason }),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") {
    return { ok: false, error: typeof data?.["error"] === "string" ? data["error"] : "提案の見送りに失敗しました" };
  }
  return { ok: true, proposal: parseTaskProposal(data["proposal"]) ?? undefined };
}

export async function fetchChiaOperationSettings(
  projectId: string
): Promise<ChiaProjectOperationSettingsResponse | null> {
  const res = await apiFetch(
    `${BRIDGE_BASE_URL}/api/chia/operations/settings?projectId=${encodeURIComponent(projectId)}`
  );
  return parseOperationSettings(await readJsonRecord(res));
}

export async function updateChiaOperationSettings(
  patch: ChiaOperationSettingsPatch
): Promise<ChiaProjectOperationSettingsResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/operations/settings`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(patch),
  });
  return parseOperationSettings(await readJsonRecord(res));
}

export type ChiaChatRole = "user" | "assistant";

export interface ChiaChatLlmError {
  code: string;
  kindLabel: string;
  provider: string;
  providerLabel: string;
  reason: string;
  recoveryAction: string;
  authRequired: boolean;
  retryable: boolean;
}

export interface ChiaChatMessage {
  id: string;
  role: ChiaChatRole;
  content: string;
  timestampEpoch: number;
  provider?: string | undefined;
  modelId?: string | undefined;
  delegatedTasks: string[];
  llmError?: ChiaChatLlmError | undefined;
}

export interface ChiaChatHistoryResponse {
  status: string;
  messages: ChiaChatMessage[];
  runtimeSummary?: ChiaRuntimeSummary | undefined;
}

export interface ChiaChatSendResponse {
  status: string;
  message?: ChiaChatMessage | undefined;
  messages: ChiaChatMessage[];
  runtimeSummary?: ChiaRuntimeSummary | undefined;
  error?: string | undefined;
}

function parseRuntimeSummary(raw: unknown): ChiaRuntimeSummary | undefined {
  if (!isJsonRecord(raw)) return undefined;
  return {
    lastPatrolEpoch: typeof raw["lastPatrolEpoch"] === "number" ? raw["lastPatrolEpoch"] : undefined,
    nextPatrolEpoch: typeof raw["nextPatrolEpoch"] === "number" ? raw["nextPatrolEpoch"] : undefined,
    enabledProjectCount: numOr(raw, "enabledProjectCount"),
    totalProjectCount: numOr(raw, "totalProjectCount"),
    watchedPrCount: numOr(raw, "watchedPrCount"),
    watchedIssueCount: numOr(raw, "watchedIssueCount"),
    monitoredSessionCount: numOr(raw, "monitoredSessionCount"),
    pendingApprovalCount: numOr(raw, "pendingApprovalCount"),
    inactiveReasons: parseStringList(raw["inactiveReasons"]),
    inactiveReasonLabels: parseStringList(raw["inactiveReasonLabels"]),
  };
}

function parseChatLlmError(raw: unknown): ChiaChatLlmError | undefined {
  if (!isJsonRecord(raw)) return undefined;
  const code = strOr(raw, "code");
  if (!code) return undefined;
  return {
    code,
    kindLabel: strOr(raw, "kindLabel"),
    provider: strOr(raw, "provider"),
    providerLabel: strOr(raw, "providerLabel"),
    reason: strOr(raw, "reason"),
    recoveryAction: strOr(raw, "recoveryAction"),
    authRequired: raw["authRequired"] === true,
    retryable: raw["retryable"] !== false,
  };
}

function parseChatMessage(raw: unknown): ChiaChatMessage | null {
  if (!isJsonRecord(raw)) return null;
  const id = strOr(raw, "id");
  if (!id) return null;
  const role: ChiaChatRole = raw["role"] === "user" ? "user" : "assistant";
  return {
    id,
    role,
    content: strOr(raw, "content"),
    timestampEpoch: numOr(raw, "timestampEpoch"),
    provider: typeof raw["provider"] === "string" ? raw["provider"] : undefined,
    modelId: typeof raw["modelId"] === "string" ? raw["modelId"] : undefined,
    delegatedTasks: parseStringList(raw["delegatedTasks"]),
    llmError: parseChatLlmError(raw["llmError"]),
  };
}

export async function fetchChiaChatHistory(): Promise<ChiaChatHistoryResponse | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/chat`);
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") return null;
  const messages = Array.isArray(data["messages"])
    ? data["messages"].map(parseChatMessage).filter((m): m is ChiaChatMessage => m !== null)
    : [];
  return {
    status: "ok",
    messages,
    runtimeSummary: parseRuntimeSummary(data["runtimeSummary"]),
  };
}

export async function sendChiaChatMessage(
  message: string,
  projectId?: string
): Promise<ChiaChatSendResponse> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/chat`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ message, projectId }),
  });
  const data = await readJsonRecord(res);
  if (!data || data["status"] !== "ok") {
    return {
      status: "error",
      messages: [],
      error: typeof data?.["error"] === "string" ? data["error"] : "会話の送信に失敗しました",
    };
  }
  const messages = Array.isArray(data["messages"])
    ? data["messages"].map(parseChatMessage).filter((m): m is ChiaChatMessage => m !== null)
    : [];
  return {
    status: "ok",
    message: parseChatMessage(data["message"]) ?? undefined,
    messages,
    runtimeSummary: parseRuntimeSummary(data["runtimeSummary"]),
  };
}

export async function clearChiaChatHistory(): Promise<boolean> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/chat/clear`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  });
  const data = await readJsonRecord(res);
  return data?.["status"] === "ok";
}
