import type { ExecutionErrorDescription, ExecutionErrorKind } from "./executionError";
import { UNIFIED_MODEL_CATALOG } from "./modelCatalog";
import type { AgentKind, AgentModelSpec, ProviderAuthQuotaStatus } from "../types/kanban";

export function inferProviderFromErrorText(
  error: string,
  diagnostic?: string
): AgentKind | null {
  const combined = diagnostic ? `${error}\n${diagnostic}` : error;
  if (/\b(claude|anthropic|sonnet|opus|haiku|fable)\b/i.test(combined)) {
    return "claude_code";
  }
  if (/\b(openai|chatgpt|codex|gpt-\d|astra)\b/i.test(combined)) {
    return "codex";
  }
  if (/\b(gemini|antigravity|agy|vertex|neon|argon|carbon)\b/i.test(combined)) {
    return "antigravity";
  }
  return null;
}

function isProviderInCooldown(p: ProviderAuthQuotaStatus, nowSec: number): boolean {
  if (p.status_level === "cooldown") return true;
  if (typeof p.cooldown_until_epoch === "number" && p.cooldown_until_epoch > nowSec) {
    return true;
  }
  return p.remaining_percent === 0;
}

const FAILOVER_KINDS: ReadonlySet<ExecutionErrorKind> = new Set([
  "rate_limit",
  "quota",
  "overloaded",
  "model",
  "auth",
]);

/** 別のエージェント・モデルに切り替えて続ける導線を出すエラーの種類。 */
export function allowsAgentFailover(kind: ExecutionErrorKind): boolean {
  return FAILOVER_KINDS.has(kind);
}

export interface FailoverTarget {
  provider: ProviderAuthQuotaStatus;
  spec: AgentModelSpec;
}

export function computeFailoverTargets(params: {
  allowFailover: boolean;
  providerStatuses: readonly ProviderAuthQuotaStatus[] | undefined;
  error: string;
  diagnostic: string | undefined;
  currentAgent: AgentKind | undefined;
  currentModelId: string | undefined;
  failedAgent: AgentKind | undefined;
  hasSwitchHandler: boolean;
  nowSec?: number | undefined;
}): FailoverTarget[] {
  const { providerStatuses } = params;
  if (!params.allowFailover || !params.hasSwitchHandler || !providerStatuses?.length) {
    return [];
  }
  const nowSec = params.nowSec ?? Math.floor(Date.now() / 1000);
  const inferredAgent = inferProviderFromErrorText(params.error, params.diagnostic);
  const excludedAgents = new Set<AgentKind>();
  if (params.failedAgent) excludedAgents.add(params.failedAgent);
  if (inferredAgent) excludedAgents.add(inferredAgent);
  if (params.currentAgent) excludedAgents.add(params.currentAgent);
  const allowUnauthenticatedFallback = providerStatuses.every((p) => !p.logged_in);

  return providerStatuses
    .filter(
      (p) =>
        p.available &&
        (allowUnauthenticatedFallback || p.logged_in) &&
        !excludedAgents.has(p.id) &&
        !isProviderInCooldown(p, nowSec)
    )
    .map((p) => {
      const spec =
        UNIFIED_MODEL_CATALOG.find(
          (m) => m.agent === p.id && !m.isOrchestrator && m.tier === "flagship"
        ) ?? UNIFIED_MODEL_CATALOG.find((m) => m.agent === p.id);
      return spec && spec.id !== params.currentModelId ? { provider: p, spec } : null;
    })
    .filter((item): item is FailoverTarget => item !== null);
}

/** 認証エラーで、どの CLI に再ログインすればよいか。失敗したエージェントを最優先にする。 */
export function resolveLoginTargetAgent(params: {
  error: string;
  diagnostic?: string | undefined;
  failedAgent?: AgentKind | undefined;
  currentAgent?: AgentKind | undefined;
}): AgentKind | null {
  return (
    params.failedAgent ??
    inferProviderFromErrorText(params.error, params.diagnostic) ??
    params.currentAgent ??
    null
  );
}

export interface ExecutionErrorActionPlan {
  isAuth: boolean;
  failoverTargets: FailoverTarget[];
  failoverLabelSuffix: string;
  showChooseModel: boolean;
  chooseModelLabel: string;
  showRetry: boolean;
  showOpenSettings: boolean;
  loginAgent: AgentKind | null;
}

/** エラーカードに出すボタンを決める。React に依存しない形にして単体テストで確かめる。 */
export function planExecutionErrorActions(params: {
  description: Pick<ExecutionErrorDescription, "kind" | "action">;
  error: string;
  diagnostic?: string | undefined;
  providerStatuses?: readonly ProviderAuthQuotaStatus[] | undefined;
  currentAgent?: AgentKind | undefined;
  currentModelId?: string | undefined;
  failedAgent?: AgentKind | undefined;
  hasSwitchHandler: boolean;
  hasChooseModelHandler: boolean;
  hasRetryHandler: boolean;
  hasOpenSettingsHandler: boolean;
  hasLoginHandler: boolean;
  nowSec?: number | undefined;
}): ExecutionErrorActionPlan {
  const { description } = params;
  const isAuth = description.kind === "auth";
  const failoverTargets = computeFailoverTargets({
    allowFailover: allowsAgentFailover(description.kind),
    providerStatuses: params.providerStatuses,
    error: params.error,
    diagnostic: params.diagnostic,
    currentAgent: params.currentAgent,
    currentModelId: params.currentModelId,
    failedAgent: params.failedAgent,
    hasSwitchHandler: params.hasSwitchHandler,
    nowSec: params.nowSec,
  });
  const wantsModelChoice = description.action === "model" || description.action === "switch_model";
  const authNeedsManualSwitch = isAuth && failoverTargets.length === 0;
  const loginAgent = isAuth && params.hasLoginHandler ? resolveLoginTargetAgent(params) : null;
  return {
    isAuth,
    failoverTargets,
    failoverLabelSuffix: isAuth ? "に切り替えて再実行" : "でそのまま続行",
    showChooseModel: (wantsModelChoice || authNeedsManualSwitch) && params.hasChooseModelHandler,
    chooseModelLabel: isAuth ? "別のエージェントを選ぶ" : "モデルを選び直す",
    showRetry: description.action !== "model" && params.hasRetryHandler,
    showOpenSettings: isAuth && params.hasOpenSettingsHandler,
    loginAgent,
  };
}
