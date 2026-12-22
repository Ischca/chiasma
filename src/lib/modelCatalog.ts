import type {
  AgentKind,
  AgentModelSpec,
  ExecutionConfig,
  ExecutionMode,
  HarnessComponentItem,
  ModelCatalogSource,
  ModelEffortConfig,
  ModelEffortOption,
  ReasoningEffort,
} from "../types/kanban";

export const LOCAL_STORAGE_STATE_KEY = "chiasma-workspace-state-v1";
export const LEGACY_STORAGE_STATE_KEY = "agent-kanban-workspace-state-v1";

export const DEFAULT_HARNESS_COMPONENTS: HarnessComponentItem[] = [
  {
    kind: "system_prompt",
    displayName: "System Prompt (役割・基本指針)",
    content:
      "1タスク＝1隔離Git Worktreeで作業し、生ログではなく結論3行＋意思決定選択肢(PulseDigest)を出力する。",
    version: 1,
    updatedBy: "Harness² Init",
  },
  {
    kind: "guardrails",
    displayName: "Guardrails (禁止事項・安全性ゲート)",
    content:
      "mainブランチへの直接push禁止。未承認の破壊的git操作禁止。Handoff前に必ずローカル検証を通すこと。",
    version: 1,
    updatedBy: "Harness² Init",
  },
  {
    kind: "memory",
    displayName: "Memory (リポジトリ固有の記憶・規約)",
    content:
      "Rust workspace (`chiasma-core`) + React/TypeScript UI。状態は `.chiasma/` に永続化。",
    version: 1,
    updatedBy: "Harness² Init",
  },
  {
    kind: "skills",
    displayName: "Skills (定型ワークフロー・エージェント能力スキル)",
    content:
      "Browser Use Skill (`/api/browser/navigate`, `/api/browser/action`: DOM検査・UI自律検証) + Computer Use Skill (`/api/computer/state`, `/api/computer/action`: macOS画面認識・GUI制御) + コンフリクト解消時は型定義とテストの整合性を優先して統合する。",
    version: 1,
    updatedBy: "Harness² Init",
  },
  {
    kind: "tool_guidance",
    displayName: "Tool Guidance (コマンド・MCPツール指針)",
    content:
      "ファイル全体読み込みを避け、git diff --numstat とシンボル検索で最小コンテキストを抽出する(Context Rot防止)。UI変更時は Browser Use / Computer Use スキルで実画面検証を行う。",
    version: 1,
    updatedBy: "Harness² Init",
  },
  {
    kind: "scripts",
    displayName: "Scripts (検証・自動テストスクリプト)",
    content: "cargo test --workspace && npx tsc --noEmit",
    version: 1,
    updatedBy: "Harness² Init",
  },
  {
    kind: "subagents",
    displayName: "Subagents (Worker / Reviewer / Healer分担)",
    content:
      "Worker(実装)=Claude Code, Reviewer(敵対的監査)=OpenAI Codex, Conductor(要約)=Claude Code, Healer(CI/競合修復)=Codex",
    version: 1,
    updatedBy: "Harness² Init",
  },
  {
    kind: "plugins",
    displayName: "Plugins (外部Issue・CI・MCP連携)",
    content:
      "Built-in Local MCP (`kanban_get_task`, `kanban_toggle_subtask`, `kanban_move_card`, `skill_browser_use_navigate`, `skill_browser_use_act`, `skill_computer_use_inspect`, `skill_computer_use_act`) + GitHub PR/CI Probe",
    version: 1,
    updatedBy: "Harness² Init",
  },
];

export function buildFiveStepEfforts(
  mechanism: "claude" | "codex",
  defaultId: ReasoningEffort,
  includeUltra = false,
  includePersistent = false
): ModelEffortOption[] {
  const formatFlag = (eff: string) =>
    mechanism === "claude"
      ? `--effort ${eff}`
      : `-c model_reasoning_effort="${eff}"`;
  const steps: Array<{
    id: ReasoningEffort;
    label: string;
    shortLabel?: string | undefined;
    desc: string;
  }> = [
    { id: "low", label: "低", desc: "軽量推論で高速に応答" },
    { id: "medium", label: "中", desc: "速度と推論の深さをバランス" },
    { id: "high", label: "高", desc: "複雑な問題向けの深い推論" },
    { id: "xhigh", label: "極高", desc: "高難度タスク向けの極高推論" },
    { id: "max", label: "最大", desc: "最難関問題向けの最大推論" },
  ];
  if (includeUltra) {
    steps.push({
      id: "ultra",
      label: "超最大",
      shortLabel: "Ultra",
      desc: "最深推論モード (ultra)",
    });
  }
  if (includePersistent) {
    steps.push({
      id: "persistent",
      label: "持続",
      shortLabel: "Persistent",
      desc: "長時間タスク向けの持続モード（最大 24 時間）",
    });
  }
  return steps.map((s) => ({
    id: s.id,
    label: s.label,
    shortLabel: s.shortLabel || s.label,
    subLabel:
      s.id === defaultId ? `${formatFlag(s.id)} (推奨)` : formatFlag(s.id),
    cliFlagPreview: formatFlag(s.id),
    description: s.desc,
  }));
}

export function buildGeminiEfforts(
  baseModel: string,
  levels: ReasoningEffort[],
  defaultId: ReasoningEffort,
  hasEffortSuffix: boolean
): ModelEffortOption[] {
  const stepMeta: Record<string, { label: string; desc: string }> = {
    low: { label: "低", desc: "軽量・高速推論" },
    medium: { label: "中", desc: "速度と推論の深さをバランス" },
    high: { label: "高", desc: "複雑な問題向けの深い推論" },
    xhigh: { label: "極高", desc: "高難度タスク向けの極高推論" },
    max: { label: "最大", desc: "最難関問題向けの最大推論" },
  };
  return levels.map((id) => {
    const meta = stepMeta[id] || { label: id, desc: `${id} 推論` };
    const flag = hasEffortSuffix
      ? `--model ${baseModel}-${id} --effort ${id}`
      : `--model ${baseModel} --effort ${id}`;
    const baseSub = hasEffortSuffix ? `${baseModel}-${id}` : `--effort ${id}`;
    return {
      id,
      label: meta.label,
      shortLabel: meta.label,
      subLabel: id === defaultId ? `${baseSub} (推奨)` : baseSub,
      cliFlagPreview: flag,
      description: meta.desc,
    };
  });
}

export const MASTER_MODEL_CATALOG: AgentModelSpec[] = [
  {
    id: "gpt-6.3-astra",
    agent: "codex",
    label: "GPT-6.3 Astra",
    shortLabel: "GPT-6.3 Astra",
    tier: "flagship",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "xhigh",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"],
    effortOptions: buildFiveStepEfforts("codex", "xhigh", true, true),
    description: "Latest frontier intelligence for the most demanding work",
  },
  {
    id: "gpt-6.2-astra",
    agent: "codex",
    label: "GPT-6.2 Astra",
    shortLabel: "GPT-6.2 Astra",
    tier: "flagship",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "xhigh",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
    effortOptions: buildFiveStepEfforts("codex", "xhigh", true),
    description: "Previous generation frontier model for complex coding and professional work",
  },
  {
    id: "gpt-6.2-sol",
    agent: "codex",
    label: "GPT-6.2 Sol",
    shortLabel: "GPT-6.2 Sol",
    tier: "flagship",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
    effortOptions: buildFiveStepEfforts("codex", "high", true),
    description: "Latest workhorse model for coding and everyday work",
  },
  {
    id: "gpt-6.1-sol",
    agent: "codex",
    label: "GPT-6.1 Sol",
    shortLabel: "GPT-6.1 Sol",
    tier: "flagship",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("codex", "high"),
    description: "Latest workhorse model for coding and everyday work (872k max ctx)",
  },
  {
    id: "gpt-6.1-terra",
    agent: "codex",
    label: "GPT-6.1 Terra",
    shortLabel: "GPT-6.1 Terra",
    tier: "balanced",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
    effortOptions: buildFiveStepEfforts("codex", "medium", true),
    description: "Efficient model that excels at visual understanding and computer use",
  },
  {
    id: "gpt-6-astra",
    agent: "codex",
    label: "GPT-6 Astra",
    shortLabel: "GPT-6 Astra",
    tier: "flagship",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "xhigh",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("codex", "xhigh"),
    description: "Frontier intelligence for the most demanding work",
  },
  {
    id: "gpt-6-sol",
    agent: "codex",
    label: "GPT-6 Sol",
    shortLabel: "GPT-6 Sol",
    tier: "balanced",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("codex", "medium"),
    description: "Previous generation workhorse model",
  },
  {
    id: "gpt-6-luna",
    agent: "codex",
    label: "GPT-6 Luna",
    shortLabel: "GPT-6 Luna",
    tier: "lightweight",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("codex", "medium"),
    description: "Fast and affordable model for easier tasks",
  },
  {
    id: "gpt-5.6-sol",
    agent: "codex",
    label: "GPT-5.6 Sol",
    shortLabel: "GPT-5.6 Sol",
    tier: "balanced",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("codex", "medium"),
    description: "Older generation workhorse model",
  },
  {
    id: "gpt-5.6-terra",
    agent: "codex",
    label: "GPT-5.6 Terra",
    shortLabel: "GPT-5.6 Terra",
    tier: "balanced",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("codex", "medium"),
    description: "Older balanced model for straightforward work",
  },
  {
    id: "gpt-5.6-luna",
    agent: "codex",
    label: "GPT-5.6 Luna",
    shortLabel: "GPT-5.6 Luna",
    tier: "lightweight",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "low",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("codex", "low"),
    description: "Older fast and efficient model",
  },
  {
    id: "claude-opus-5-5",
    agent: "claude_code",
    label: "Claude Opus 5.5",
    shortLabel: "Opus 5.5",
    tier: "flagship",
    effortMechanismLabel: "Claude Opus 5.5 Effort (--effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("claude", "high"),
    description: "Anthropic 1M ctx フラッグシップモデル",
  },
  {
    id: "claude-sonnet-5-5",
    agent: "claude_code",
    label: "Claude Sonnet 5.5",
    shortLabel: "Sonnet 5.5",
    tier: "balanced",
    effortMechanismLabel: "Claude Sonnet 5.5 Effort (--effort)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("claude", "medium"),
    description: "Anthropic 1M ctx ワークホースコーディングモデル",
  },
  {
    id: "claude-fable-5-1",
    agent: "claude_code",
    label: "Claude Fable 5.1",
    shortLabel: "Fable 5.1",
    tier: "flagship",
    effortMechanismLabel: "Claude Fable 5.1 Effort (--effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("claude", "high"),
    description: "Anthropic Fable 5.1 1M ctx エージェントモデル",
  },
  {
    id: "claude-haiku-5-5",
    agent: "claude_code",
    label: "Claude Haiku 5.5",
    shortLabel: "Haiku 5.5",
    tier: "lightweight",
    effortMechanismLabel: "Claude Haiku 5.5 Effort (--effort)",
    defaultEffort: "low",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("claude", "low"),
    description: "Anthropic 1M ctx 高速モデル（セッション命名・3行サマリ・圧縮要約）",
  },
  {
    id: "gemini-4-neon",
    agent: "antigravity",
    label: "Gemini 4 Neon",
    shortLabel: "Neon",
    tier: "flagship",
    effortMechanismLabel: "Antigravity Thinking Level (Gemini 4 Neon)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh"],
    effortOptions: buildGeminiEfforts(
      "gemini-4-neon",
      ["low", "medium", "high", "xhigh"],
      "high",
      true
    ),
    description: "Google Antigravity フラッグシップモデル (Gemini 4 Neon)",
  },
  {
    id: "gemini-4-argon",
    agent: "antigravity",
    label: "Gemini 4 Argon",
    shortLabel: "Argon",
    tier: "balanced",
    effortMechanismLabel: "Antigravity Thinking Level (Gemini 4 Argon)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high"],
    effortOptions: buildGeminiEfforts(
      "gemini-4-argon",
      ["low", "medium", "high"],
      "medium",
      true
    ),
    description: "Google Antigravity バランスモデル (Gemini 4 Argon)",
  },
  {
    id: "gemini-4-hydrogen",
    agent: "antigravity",
    label: "Gemini 4 Hydrogen",
    shortLabel: "Hydrogen",
    tier: "balanced",
    effortMechanismLabel: "Antigravity Thinking Level (Gemini 4 Hydrogen)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh"],
    effortOptions: buildGeminiEfforts(
      "gemini-4-hydrogen",
      ["low", "medium", "high", "xhigh"],
      "medium",
      true
    ),
    description: "Google Antigravity 高難度推論モデル (Gemini 4 Hydrogen)",
  },
  {
    id: "gemini-3.8-flash",
    agent: "antigravity",
    label: "Gemini 3.8 Flash",
    shortLabel: "3.8 Flash",
    tier: "lightweight",
    effortMechanismLabel: "Antigravity Thinking Level (Gemini 3.8 Flash)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high"],
    effortOptions: buildGeminiEfforts(
      "gemini-3.8-flash",
      ["low", "medium", "high"],
      "medium",
      true
    ),
    description: "Google Antigravity 高速・低遅延モデル (Gemini 3.8 Flash)",
  },
  {
    id: "gemini-pro-orchestrator-neon",
    agent: "antigravity",
    label: "Orchestrator (Neon)",
    shortLabel: "Orch Neon",
    tier: "flagship",
    isOrchestrator: true,
    effortMechanismLabel: "Antigravity Orchestrator (Neon)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh"],
    effortOptions: buildGeminiEfforts(
      "gemini-pro-orchestrator-neon",
      ["low", "medium", "high", "xhigh"],
      "high",
      false
    ),
    description: "Google Antigravity 自律オーケストレーター (Neon)",
  },
  {
    id: "gemini-pro-orchestrator-g1-pro",
    agent: "antigravity",
    label: "Orchestrator (Argon)",
    shortLabel: "Orch Argon",
    tier: "balanced",
    isOrchestrator: true,
    effortMechanismLabel: "Antigravity Orchestrator (Argon)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high"],
    effortOptions: buildGeminiEfforts(
      "gemini-pro-orchestrator-g1-pro",
      ["low", "medium", "high"],
      "high",
      false
    ),
    description: "Google Antigravity 自律オーケストレーター (Argon)",
  },
  {
    id: "gpt-5.3-codex",
    agent: "codex",
    label: "GPT-5.3 Codex",
    shortLabel: "GPT-5.3 Codex",
    tier: "balanced",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh"],
    effortOptions: buildFiveStepEfforts("codex", "high").filter((e) =>
      ["low", "medium", "high", "xhigh"].includes(e.id)
    ),
    description: "Codex dedicated coding model (gpt-5.3-codex)",
  },
  {
    id: "gpt-5.2-codex",
    agent: "codex",
    label: "GPT-5.2 Codex",
    shortLabel: "GPT-5.2 Codex",
    tier: "balanced",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh"],
    effortOptions: buildFiveStepEfforts("codex", "high").filter((e) =>
      ["low", "medium", "high", "xhigh"].includes(e.id)
    ),
    description: "Codex dedicated coding model (gpt-5.2-codex)",
  },
  {
    id: "gpt-5.1-codex-max",
    agent: "codex",
    label: "GPT-5.1 Codex Max",
    shortLabel: "Codex Max",
    tier: "flagship",
    effortMechanismLabel: "Codex Reasoning Effort (-c model_reasoning_effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh"],
    effortOptions: buildFiveStepEfforts("codex", "high").filter((e) =>
      ["low", "medium", "high", "xhigh"].includes(e.id)
    ),
    description: "Codex high-compute coding model (gpt-5.1-codex-max)",
  },
  {
    id: "claude-opus-4-7",
    agent: "claude_code",
    label: "Claude Opus 4.7",
    shortLabel: "Opus 4.7",
    tier: "flagship",
    effortMechanismLabel: "Claude Opus 4.7 Effort (--effort)",
    defaultEffort: "high",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("claude", "high"),
    description: "Anthropic Claude Opus 4.7",
  },
  {
    id: "claude-sonnet-4-6",
    agent: "claude_code",
    label: "Claude Sonnet 4.6",
    shortLabel: "Sonnet 4.6",
    tier: "balanced",
    effortMechanismLabel: "Claude Sonnet 4.6 Effort (--effort)",
    defaultEffort: "medium",
    supportedEfforts: ["low", "medium", "high", "xhigh", "max"],
    effortOptions: buildFiveStepEfforts("claude", "medium"),
    description: "Anthropic Claude Sonnet 4.6",
  },
  {
    id: "claude-haiku-4-5",
    agent: "claude_code",
    label: "Claude Haiku 4.5",
    shortLabel: "Haiku 4.5",
    tier: "lightweight",
    effortMechanismLabel: "Claude Haiku 4.5 Effort (--effort)",
    defaultEffort: "low",
    supportedEfforts: ["low", "medium", "high"],
    effortOptions: buildFiveStepEfforts("claude", "low").filter((e) =>
      ["low", "medium", "high"].includes(e.id)
    ),
    description: "Anthropic Claude Haiku 4.5",
  },
];

const DEPRECATED_MODEL_IDS = new Set([
  "gpt-5.3-codex",
  "gpt-5.2-codex",
  "gpt-5.1-codex-max",
  "claude-opus-4-7",
  "claude-sonnet-4-6",
  "claude-haiku-4-5",
]);

function normalizeCatalogModelId(id: string): string {
  let cur = id;
  const visited = new Set<string>();
  while (
    Object.prototype.hasOwnProperty.call(LEGACY_MODEL_ID_MAP, cur) &&
    !visited.has(cur)
  ) {
    visited.add(cur);
    cur = LEGACY_MODEL_ID_MAP[cur] ?? cur;
  }
  return cur;
}

function isExcludedCatalogModelId(id: string): boolean {
  return (
    DEPRECATED_MODEL_IDS.has(id) ||
    Object.prototype.hasOwnProperty.call(LEGACY_MODEL_ID_MAP, id)
  );
}

export const UNIFIED_MODEL_CATALOG: AgentModelSpec[] = [
  ...MASTER_MODEL_CATALOG.filter((m) => !DEPRECATED_MODEL_IDS.has(m.id)).map((m) => ({
    ...m,
    source: "master" as const,
  })),
];

export interface EnvModelInput {
  id?: string;
  label?: string;
  shortLabel?: string;
  agent?: string;
  efforts?: string[];
  defaultEffort?: string;
  supportedInEnv?: boolean;
  resolvedCliModel?: string | undefined;
  aliases?: string[] | undefined;
  detectionSource?: string | undefined;
  source?: string | undefined;
  requiresCliUpdate?: boolean | undefined;
}

interface EnvModelStatus {
  supportedInEnv: boolean;
  resolvedCliModel?: string | undefined;
  aliases: string[];
  detectionSource?: string | undefined;
  source?: ModelCatalogSource | undefined;
  requiresCliUpdate?: boolean | undefined;
}

let customCatalogModelIds: string[] = [];

function isAgentKind(value: unknown): value is AgentKind {
  return value === "claude_code" || value === "codex" || value === "antigravity";
}

export function isModelCatalogSource(value: unknown): value is ModelCatalogSource {
  return value === "master" || value === "local" || value === "custom" || value === "remote";
}

export function isReasoningEffort(value: unknown): value is ReasoningEffort {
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
    case "persistent":
      return true;
    default:
      return false;
  }
}

function readAliases(item: EnvModelInput): string[] {
  return Array.isArray(item.aliases)
    ? item.aliases.filter((alias) => typeof alias === "string" && alias !== item.id)
    : [];
}

function buildEnvStatusMap(envModels: EnvModelInput[]): Map<string, EnvModelStatus> {
  const envMap = new Map<string, EnvModelStatus>();
  for (const item of envModels) {
    if (typeof item.id !== "string" || !item.id) continue;
    envMap.set(item.id, {
      supportedInEnv: item.supportedInEnv !== false,
      resolvedCliModel: item.resolvedCliModel,
      aliases: readAliases(item),
      detectionSource: item.detectionSource,
      source: isModelCatalogSource(item.source) ? item.source : undefined,
      requiresCliUpdate: item.requiresCliUpdate === true,
    });
  }
  return envMap;
}

function resolveEffortMechanismLabel(agent: AgentKind, label: string): string {
  if (agent === "antigravity") return `Antigravity Thinking Level (${label})`;
  if (agent === "codex") return "Codex Reasoning Effort (-c model_reasoning_effort)";
  return "Claude Reasoning Effort (--effort)";
}

function titleCaseSegment(segment: string): string {
  if (!segment) return "";
  return `${segment.charAt(0).toUpperCase()}${segment.slice(1)}`;
}

export interface InferredModelSpecFields {
  agent: AgentKind;
  label: string;
  shortLabel: string;
  tier: "flagship" | "balanced" | "lightweight";
  efforts: ReasoningEffort[];
  defaultEffort: ReasoningEffort;
}

function inferClaudeModelSpec(
  id: string,
  agentHint?: AgentKind
): InferredModelSpecFields {
  const rest = id.slice("claude-".length);
  const parts = rest.split("-");
  const family = (parts[0] ?? "model").toLowerCase();
  const version = parts.slice(1).join(".");
  const label = version ? `${titleCaseSegment(family)} ${version}` : titleCaseSegment(family);
  const tier: InferredModelSpecFields["tier"] =
    family === "opus" ? "flagship" : family === "haiku" ? "lightweight" : "balanced";
  return {
    agent: agentHint ?? "claude_code",
    label,
    shortLabel: label,
    tier,
    efforts: ["low", "medium", "high", "xhigh", "max"],
    defaultEffort: tier === "lightweight" ? "medium" : "high",
  };
}

function inferCodexTier(lower: string): InferredModelSpecFields["tier"] {
  if (lower.includes("mini") || lower.includes("nano") || lower.includes("luna")) {
    return "lightweight";
  }
  if (lower.includes("astra") || lower.includes("pro") || lower.includes("max")) {
    return "flagship";
  }
  return "balanced";
}

function inferCodexModelSpec(
  id: string,
  lower: string,
  agentHint?: AgentKind
): InferredModelSpecFields {
  const rest = id.slice("gpt-".length);
  const [version = "", ...suffix] = rest.split("-");
  const label =
    suffix.length > 0
      ? `GPT-${version} ${suffix.map(titleCaseSegment).join(" ")}`
      : `GPT-${version}`;
  const tier = inferCodexTier(lower);
  return {
    agent: agentHint ?? "codex",
    label,
    shortLabel: label,
    tier,
    efforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
    defaultEffort: tier === "flagship" ? "xhigh" : "high",
  };
}

function inferGeminiTier(lower: string): InferredModelSpecFields["tier"] {
  if (lower.includes("lite") || lower.includes("flash")) return "lightweight";
  if (lower.includes("pro") || lower.includes("ultra")) return "flagship";
  return "balanced";
}

function inferGeminiModelSpec(
  id: string,
  lower: string,
  agentHint?: AgentKind
): InferredModelSpecFields {
  const label = id.split("-").map(titleCaseSegment).join(" ");
  const tier = inferGeminiTier(lower);
  return {
    agent: agentHint ?? "antigravity",
    label,
    shortLabel: label,
    tier,
    efforts: tier === "flagship" ? ["low", "medium", "high", "xhigh"] : ["low", "medium", "high"],
    defaultEffort: tier === "lightweight" ? "medium" : "high",
  };
}

function defaultEffortsForAgent(agent: AgentKind): ReasoningEffort[] {
  if (agent === "codex") return ["low", "medium", "high", "xhigh", "max", "ultra"];
  if (agent === "claude_code") return ["low", "medium", "high", "xhigh", "max"];
  return ["low", "medium", "high"];
}

export function inferModelSpecFromId(
  rawId: string,
  agentHint?: AgentKind
): InferredModelSpecFields {
  const id = rawId.trim();
  const lower = id.toLowerCase();
  if (lower.startsWith("claude-")) return inferClaudeModelSpec(id, agentHint);
  if (lower.startsWith("gpt-")) return inferCodexModelSpec(id, lower, agentHint);
  if (lower.startsWith("gemini-") || lower.startsWith("agy-")) {
    return inferGeminiModelSpec(id, lower, agentHint);
  }
  const fallbackAgent = agentHint ?? "claude_code";
  return {
    agent: fallbackAgent,
    label: id,
    shortLabel: id,
    tier: "balanced",
    efforts: defaultEffortsForAgent(fallbackAgent),
    defaultEffort: "high",
  };
}

function pickNonEmptyString(value: unknown, fallback: string): string {
  return typeof value === "string" && value.trim() ? value : fallback;
}

function buildDynamicEffortOptions(
  agent: AgentKind,
  normalizedId: string,
  efforts: ReasoningEffort[],
  defEff: ReasoningEffort
) {
  const baseId = normalizedId.replace(/-(low|medium|high|xhigh)$/, "");
  const options =
    agent === "antigravity"
      ? buildGeminiEfforts(baseId, efforts, defEff, baseId !== normalizedId)
      : buildFiveStepEfforts(
          agent === "codex" ? "codex" : "claude",
          defEff,
          efforts.includes("ultra"),
          efforts.includes("persistent")
        ).filter((opt) => efforts.includes(opt.id));
  return options.length > 0
    ? options
    : buildGeminiEfforts(normalizedId, efforts, defEff, false);
}

export function toDynamicModelSpec(
  item: EnvModelInput,
  normalizedId: string
): AgentModelSpec | undefined {
  if (item.supportedInEnv === false || !normalizedId.trim()) {
    return undefined;
  }
  const agentHint = isAgentKind(item.agent) ? item.agent : undefined;
  const inferred = inferModelSpecFromId(normalizedId, agentHint);
  const agent = agentHint ?? inferred.agent;
  const label = pickNonEmptyString(item.label, inferred.label);
  const shortLabel = pickNonEmptyString(item.shortLabel, label);
  const parsedEfforts = Array.isArray(item.efforts)
    ? item.efforts.filter(isReasoningEffort)
    : [];
  const efforts = parsedEfforts.length > 0 ? parsedEfforts : inferred.efforts;
  const defEff = isReasoningEffort(item.defaultEffort)
    ? item.defaultEffort
    : inferred.defaultEffort;
  const source: ModelCatalogSource = isModelCatalogSource(item.source)
    ? item.source
    : "local";
  return {
    id: normalizedId,
    agent,
    label,
    shortLabel,
    tier: inferred.tier,
    isOrchestrator: normalizedId.includes("orchestrator"),
    effortMechanismLabel: resolveEffortMechanismLabel(agent, label),
    defaultEffort: defEff,
    supportedEfforts: efforts,
    effortOptions: buildDynamicEffortOptions(agent, normalizedId, efforts, defEff),
    description: item.resolvedCliModel
      ? `${label} [CLI: ${item.resolvedCliModel}]`
      : label,
    aliases: readAliases(item),
    source,
    ...(item.requiresCliUpdate === true ? { requiresCliUpdate: true } : {}),
  };
}

function appendCustomModelsToList(list: AgentModelSpec[]): void {
  const seen = new Set(list.map((m) => m.id));
  for (const rawId of customCatalogModelIds) {
    const id = rawId.trim();
    if (!id || seen.has(id)) continue;
    const spec = toDynamicModelSpec(
      { id, source: "custom", supportedInEnv: true },
      id
    );
    if (spec) {
      seen.add(id);
      list.push(spec);
    }
  }
}

export function setCustomModelIdsForCatalog(ids: string[]): void {
  const normalized: string[] = [];
  const seen = new Set<string>();
  for (const raw of ids) {
    const trimmed = raw.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    normalized.push(trimmed);
  }
  customCatalogModelIds = normalized;
  appendCustomModelsToList(UNIFIED_MODEL_CATALOG);
}

export function registerCustomModelId(
  modelId: string,
  agentHint?: AgentKind
): AgentModelSpec | undefined {
  const id = modelId.trim();
  if (!id) return undefined;
  const existing = UNIFIED_MODEL_CATALOG.find((m) => m.id === id);
  if (existing) return existing;
  if (!customCatalogModelIds.includes(id)) {
    customCatalogModelIds = [...customCatalogModelIds, id];
  }
  const spec = toDynamicModelSpec(
    {
      id,
      ...(agentHint ? { agent: agentHint } : {}),
      source: "custom",
      supportedInEnv: true,
    },
    id
  );
  if (spec) {
    UNIFIED_MODEL_CATALOG.push(spec);
  }
  return spec;
}

export function syncEnvironmentModelCatalog(
  envModels?: EnvModelInput[]
): number {
  if (!Array.isArray(envModels) || envModels.length === 0) {
    appendCustomModelsToList(UNIFIED_MODEL_CATALOG);
    return UNIFIED_MODEL_CATALOG.length;
  }
  const envMap = buildEnvStatusMap(envModels);
  const masterIds = new Set(MASTER_MODEL_CATALOG.map((m) => m.id));
  // Intersect Chiasma's Master Catalog (excluding deprecated/legacy IDs) with the user's
  // installed CLI environment, and dynamically adopt unknown supported models.
  const filtered: AgentModelSpec[] = MASTER_MODEL_CATALOG.filter((m) => {
    if (isExcludedCatalogModelId(m.id)) return false;
    return envMap.get(m.id)?.supportedInEnv === true;
  }).map((m) => {
    const status = envMap.get(m.id);
    const source: ModelCatalogSource = status?.source ?? "master";
    const requiresCliUpdate = status?.requiresCliUpdate === true;
    const aliases = status?.aliases ?? [];
    if (status?.resolvedCliModel && status.resolvedCliModel !== m.id) {
      return {
        ...m,
        description: `${m.description} [CLI: ${status.resolvedCliModel}]`,
        aliases,
        source,
        ...(requiresCliUpdate ? { requiresCliUpdate: true } : {}),
      };
    }
    return {
      ...m,
      aliases,
      source,
      ...(requiresCliUpdate ? { requiresCliUpdate: true } : {}),
    };
  });

  const seenIds = new Set(filtered.map((m) => m.id));
  for (const item of envModels) {
    if (typeof item.id !== "string" || !item.id) continue;
    const rawId = item.id;
    if (
      isExcludedCatalogModelId(rawId) ||
      masterIds.has(rawId) ||
      seenIds.has(rawId)
    ) {
      continue;
    }
    const spec = toDynamicModelSpec(item, rawId);
    if (!spec) continue;
    seenIds.add(rawId);
    filtered.push(spec);
  }

  appendCustomModelsToList(filtered);

  if (filtered.length > 0) {
    UNIFIED_MODEL_CATALOG.splice(0, UNIFIED_MODEL_CATALOG.length, ...filtered);
  }
  return UNIFIED_MODEL_CATALOG.length;
}

export const LEGACY_MODEL_ID_MAP: Record<string, string> = {
  "claude-opus-4-7": "claude-opus-5-5",
  "claude-opus-4-6": "claude-opus-5-5",
  "claude-opus-4-5": "claude-opus-5-5",
  "claude-opus-4-1": "claude-opus-5-5",
  "claude-opus-4-0": "claude-opus-5-5",
  "claude-opus-4": "claude-opus-5-5",
  "claude-sonnet-4-6": "claude-sonnet-5-5",
  "claude-sonnet-4-5": "claude-sonnet-5-5",
  "claude-sonnet-4-0": "claude-sonnet-5-5",
  "claude-sonnet-4": "claude-sonnet-5-5",
  "claude-sonnet-3-7": "claude-sonnet-5-5",
  "claude-haiku-4-5": "claude-haiku-5-5",
  "claude-haiku-3-55": "claude-haiku-5-5",
  "claude-haiku-3-5": "claude-haiku-5-5",
  "gpt-5.4": "gpt-6.2-sol",
  "gpt-5.4-codex": "gpt-6.2-astra",
  "gpt-5.3-codex": "gpt-6.2-astra",
  "gpt-5.2-codex": "gpt-6.2-astra",
  "gpt-5.1-codex-max": "gpt-6.2-astra",
  "gpt-5.4-mini": "gpt-6-luna",
  "o4-mini": "gpt-6-luna",
  "gemini-2.5-pro": "gemini-4-argon",
  "gemini-3.1-pro": "gemini-4-argon",
  "gemini-2.5-flash": "gemini-3.8-flash",
  "gemini-3.6-flash": "gemini-3.8-flash",
  "gemini-3.1-flash-lite": "gemini-3.8-flash",
};

function findSpecByCanonicalIdOrAlias(modelId: string): AgentModelSpec | undefined {
  const normalizedId = normalizeCatalogModelId(modelId);
  return (
    UNIFIED_MODEL_CATALOG.find((m) => m.id === normalizedId) ??
    UNIFIED_MODEL_CATALOG.find((m) => m.aliases?.includes(modelId))
  );
}

export function getModelSpecById(
  modelId?: string,
  fallbackAgent: AgentKind = "claude_code"
): AgentModelSpec {
  if (modelId) {
    const directFound = UNIFIED_MODEL_CATALOG.find((m) => m.id === modelId);
    if (directFound) return directFound;
    const found = findSpecByCanonicalIdOrAlias(modelId);
    if (found) return found;
  }
  const fallback =
    UNIFIED_MODEL_CATALOG.find((m) => m.agent === fallbackAgent) ??
    UNIFIED_MODEL_CATALOG[0] ??
    MASTER_MODEL_CATALOG[0];
  if (!fallback) {
    throw new Error("Model catalog is empty");
  }
  return fallback;
}

/** Spec for an ID in the current catalog (legacy IDs and aliases are mapped forward), or undefined. Unlike getModelSpecById, never substitutes another model. */
export function findCatalogModelSpec(modelId: string): AgentModelSpec | undefined {
  return findSpecByCanonicalIdOrAlias(modelId);
}

export function getEffortShortLabel(
  effort?: ReasoningEffort,
  modelId?: string,
  fallbackAgent: AgentKind = "claude_code"
): string {
  const spec = getModelSpecById(modelId, fallbackAgent);
  const targetEffort =
    effort && spec.supportedEfforts.includes(effort)
      ? effort
      : spec.defaultEffort;
  return (
    spec.effortOptions.find((e) => e.id === targetEffort)?.shortLabel ||
    targetEffort
  );
}

export function formatModelEffortBadge(
  modelId?: string,
  effort?: ReasoningEffort,
  fallbackAgent: AgentKind = "claude_code"
): string {
  const spec = getModelSpecById(modelId, fallbackAgent);
  const eff = getEffortShortLabel(effort, spec.id, fallbackAgent);
  return `${spec.label} ${eff}`;
}

export function normalizeEffortForSpec(
  spec: AgentModelSpec,
  effort?: string | null
): ReasoningEffort {
  if (isReasoningEffort(effort) && spec.supportedEfforts.includes(effort)) {
    return effort;
  }
  return spec.defaultEffort;
}

export function boundEffortForShortTurn(
  effort: ReasoningEffort,
  lightweight = false
): ReasoningEffort {
  if (effort !== "persistent") return effort;
  return lightweight ? "low" : "xhigh";
}

function pickSelectionModelId(
  selection: Partial<ModelEffortConfig> | null | undefined,
  usesFallbackProvider: boolean,
  fallback: Partial<ModelEffortConfig> | undefined
): string | undefined {
  if (typeof selection?.modelId === "string" && selection.modelId) {
    return selection.modelId;
  }
  if (usesFallbackProvider && typeof fallback?.modelId === "string" && fallback.modelId) {
    return fallback.modelId;
  }
  return undefined;
}

export function normalizeModelSelection(
  selection?: Partial<ModelEffortConfig> | null,
  fallback?: Partial<ModelEffortConfig>
): ModelEffortConfig {
  const explicitAgent = isAgentKind(selection?.agent) ? selection.agent : undefined;
  const fallbackAgent = explicitAgent ?? fallback?.agent ?? "claude_code";
  const usesFallbackProvider = !explicitAgent || explicitAgent === fallback?.agent;
  const rawModelId = pickSelectionModelId(selection, usesFallbackProvider, fallback);
  const spec = getModelSpecById(rawModelId, fallbackAgent);
  const rawEffort = selection?.effort ?? (usesFallbackProvider ? fallback?.effort : undefined);
  return {
    agent: spec.agent,
    modelId: spec.id,
    effort: normalizeEffortForSpec(spec, rawEffort),
  };
}

export function createDefaultExecutionConfig(overrides?: {
  mode?: ExecutionMode | undefined;
  standard?: Partial<ModelEffortConfig> | undefined;
  planner?: Partial<ModelEffortConfig> | undefined;
  subagent?: Partial<ModelEffortConfig> | undefined;
}): ExecutionConfig {
  return {
    mode: overrides?.mode === "orchestrator" ? "orchestrator" : "standard",
    standard: normalizeModelSelection(overrides?.standard, {
      agent: "claude_code",
      modelId: "claude-opus-5-5",
      effort: "high",
    }),
    orchestrator: {
      planner: normalizeModelSelection(overrides?.planner, {
        agent: "claude_code",
        modelId: "claude-opus-5-5",
        effort: "high",
      }),
    },
    subagent: normalizeModelSelection(overrides?.subagent, {
      agent: "antigravity",
      modelId: "gemini-3.8-flash",
      effort: "medium",
    }),
  };
}

export function normalizeExecutionConfig(
  config: Partial<ExecutionConfig> | null | undefined,
  fallback?: ExecutionConfig
): ExecutionConfig {
  const base = fallback ?? createDefaultExecutionConfig();
  return {
    mode:
      config?.mode === "orchestrator" || config?.mode === "standard"
        ? config.mode
        : base.mode,
    standard: normalizeModelSelection(config?.standard, base.standard),
    orchestrator: {
      planner: normalizeModelSelection(
        config?.orchestrator?.planner,
        base.orchestrator.planner
      ),
    },
    subagent: normalizeModelSelection(config?.subagent, base.subagent),
  };
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function toPartialModelEffort(
  agentValue: unknown,
  modelIdValue: unknown,
  effortValue: unknown
): Partial<ModelEffortConfig> {
  const out: Partial<ModelEffortConfig> = {};
  if (isAgentKind(agentValue)) out.agent = agentValue;
  if (typeof modelIdValue === "string") out.modelId = modelIdValue;
  if (isReasoningEffort(effortValue)) out.effort = effortValue;
  return out;
}

function resolveLegacyExecutionFallback(
  data: Record<string, unknown>,
  ui: Record<string, unknown>
): ExecutionConfig {
  const workerDefault = normalizeModelSelection(
    toPartialModelEffort(
      isAgentKind(data["defaultWorkerAgent"]) ? data["defaultWorkerAgent"] : "claude_code",
      data["defaultWorkerModelId"],
      data["defaultWorkerEffort"]
    )
  );
  const conductorDefault = normalizeModelSelection(
    toPartialModelEffort(
      isAgentKind(data["defaultConductorAgent"]) ? data["defaultConductorAgent"] : "claude_code",
      data["defaultConductorModelId"],
      data["defaultConductorEffort"]
    ),
    workerDefault
  );
  const subagentModelId =
    typeof ui["orchestratorSubagentModelId"] === "string"
      ? ui["orchestratorSubagentModelId"]
      : undefined;
  const subagentAgent = subagentModelId ? getModelSpecById(subagentModelId).agent : undefined;

  return {
    mode: ui["orchestratorMode"] === true ? "orchestrator" : "standard",
    standard: normalizeModelSelection(
      toPartialModelEffort(ui["selectedAgent"], ui["selectedModelId"], ui["selectedEffort"]),
      workerDefault
    ),
    orchestrator: {
      planner: normalizeModelSelection(
        toPartialModelEffort(ui["selectedAgent"], ui["selectedModelId"], ui["selectedEffort"]),
        conductorDefault
      ),
    },
    subagent: normalizeModelSelection(
      toPartialModelEffort(subagentAgent, subagentModelId, ui["orchestratorSubagentEffort"]),
      {
        agent: "antigravity",
        modelId: "gemini-3.8-flash",
        effort: "medium",
      }
    ),
  };
}

function restoreSelectionFromRecord(
  raw: unknown,
  fallback: ModelEffortConfig
): ModelEffortConfig {
  if (!isPlainRecord(raw)) return fallback;
  return {
    agent: isAgentKind(raw["agent"]) ? raw["agent"] : fallback.agent,
    modelId:
      typeof raw["modelId"] === "string" && raw["modelId"]
        ? raw["modelId"]
        : fallback.modelId,
    effort: isReasoningEffort(raw["effort"]) ? raw["effort"] : fallback.effort,
  };
}

export function resolveExecutionConfigFromWorkspaceState(
  data: Record<string, unknown>,
  ui: Record<string, unknown> | null
): ExecutionConfig {
  const uiObj = ui ?? {};
  const legacyFallback = resolveLegacyExecutionFallback(data, uiObj);
  const savedExec = isPlainRecord(uiObj["executionConfig"]) ? uiObj["executionConfig"] : null;
  if (!savedExec) return legacyFallback;

  // Keep saved IDs and efforts even if the runtime catalog temporarily filters them out.
  // The picker and requests normalize the active selection against the current catalog.
  const savedOrch = isPlainRecord(savedExec["orchestrator"])
    ? savedExec["orchestrator"]
    : undefined;
  const legacyWorkerFallback = restoreSelectionFromRecord(
    savedOrch?.["worker"],
    legacyFallback.subagent
  );

  return {
    mode:
      savedExec["mode"] === "standard" || savedExec["mode"] === "orchestrator"
        ? savedExec["mode"]
        : legacyFallback.mode,
    standard: restoreSelectionFromRecord(savedExec["standard"], legacyFallback.standard),
    orchestrator: {
      planner: restoreSelectionFromRecord(
        savedOrch?.["planner"],
        legacyFallback.orchestrator.planner
      ),
    },
    subagent: restoreSelectionFromRecord(savedExec["subagent"], legacyWorkerFallback),
  };
}

export const AGENT_LABELS: Record<
  AgentKind,
  { name: string; short: string; modelTag: string; badgeClass: string }
> = {
  claude_code: {
    name: "Claude Opus 4.6",
    short: "Claude",
    modelTag: "Opus 4.6 · medium",
    badgeClass: "agent-claude",
  },
  codex: {
    name: "OpenAI Codex",
    short: "Codex",
    modelTag: "GPT-5.4 · high",
    badgeClass: "agent-codex",
  },
  antigravity: {
    name: "Antigravity",
    short: "Antigravity",
    modelTag: "Gemini 4 Neon · High",
    badgeClass: "agent-antigravity",
  },
};
