import { BRIDGE_BASE_URL, apiFetch } from "./api";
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

export interface ChiaStatusResponse {
  status: string;
  name: string;
  builtIn: boolean;
  paused: boolean;
  appearance: ChiaAppearanceConfig;
  decision: ChiaDecision;
  candidates: ChiaCandidate[];
  history: ChiaHistoryEntry[];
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
  planId?: string | undefined;
  botId: string;
  projectId: string;
  sessionId: string;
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
  };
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
    planId: typeof raw["planId"] === "string" ? raw["planId"] : undefined,
    botId,
    projectId,
    sessionId,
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
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/chia/bots`);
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

export async function completeChiaBotTask(payload: {
  taskId: string;
  success: boolean;
  summary: string;
}): Promise<{ task: ChiaBotTask; aggregatedSummary: string } | null> {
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
