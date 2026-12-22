import type {
  ChiaActivityPhase,
  ChiaActivityState,
  ChiaBotInstance,
  ChiaBotTask,
  ChiaLlmErrorInfo,
  ChiaStatusResponse,
} from "../src/lib/chia";
import type { EpicGroup, EpicSubItem, QuickStandaloneSession } from "../src/types/kanban";

export function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "q1",
    title: "単発の作業",
    agent: "claude_code",
    status: "idle",
    worktreeBranch: "feat/q",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

export function makeSub(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "sub1",
    prOrIssueCode: "#1",
    title: "Epic の子",
    repo: "chiasma",
    stateSummary: "",
    nextActionText: "",
    health: "ready_for_review",
    worktreeBranch: "feat/sub",
    additions: 0,
    deletions: 0,
    assignedAgent: "codex",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

export function makeEpic(items: EpicSubItem[], overrides: Partial<EpicGroup> = {}): EpicGroup {
  return {
    id: "epic1",
    name: "Epic",
    epicBranch: "main",
    executedCommandsCount: 0,
    lastCommandPreview: "",
    mentalContextSnapshot: { headline: "", remainingSummary: "", lastUpdated: "" },
    items,
    artifacts: [],
    changes: [],
    ...overrides,
  };
}

export function makeActivity(
  phase: ChiaActivityPhase,
  overrides: Partial<ChiaActivityState> = {}
): ChiaActivityState {
  return {
    phase,
    label: `label:${phase}`,
    isActive: phase !== "paused" && phase !== "disabled" && phase !== "disconnected",
    workSummary: "巡回しています",
    activeBots: [],
    activeBotCount: 0,
    updatedAtEpoch: 1000,
    ...overrides,
  };
}

export function makeChiaStatus(overrides: Partial<ChiaStatusResponse> = {}): ChiaStatusResponse {
  return {
    status: "ok",
    name: "Chia",
    builtIn: true,
    paused: false,
    appearance: { baseShape: "prism", bgColor: "indigo", outfit: "collar", accessory: "antenna" },
    decision: {
      evaluatedAtEpoch: 1000,
      state: "monitoring",
      summary: "監視中",
      candidateCount: 0,
      permittedProjectCount: 1,
    },
    candidates: [],
    history: [],
    ...overrides,
  };
}

export function makeLlmError(overrides: Partial<ChiaLlmErrorInfo> = {}): ChiaLlmErrorInfo {
  return {
    code: "auth_required",
    kindLabel: "認証エラー",
    provider: "claude_code",
    providerLabel: "Claude Code",
    accountId: "a1",
    modelId: "m1",
    reason: "ログインが切れています",
    recoveryAction: "ログインし直してください",
    authRequired: true,
    occurredAtEpoch: 900,
    ...overrides,
  };
}

export function makeBot(overrides: Partial<ChiaBotInstance> = {}): ChiaBotInstance {
  return {
    id: "bot1",
    role: "developer",
    roleLabel: "開発",
    projectId: "p1",
    agent: "codex",
    effectivePermission: "observe",
    status: "running",
    depth: 1,
    reuseCount: 0,
    engineKind: "orchestrator",
    updatedAtEpoch: 1000,
    ...overrides,
  };
}

export function makeBotTask(overrides: Partial<ChiaBotTask> = {}): ChiaBotTask {
  return {
    id: "t1",
    botId: "bot1",
    projectId: "p1",
    sessionId: "chia-chat-p1",
    role: "developer",
    objective: "共通モデルを実装する\n詳細は設計書",
    dependsOn: [],
    status: "running",
    retryCount: 0,
    updatedAtEpoch: 1200,
    ...overrides,
  };
}
