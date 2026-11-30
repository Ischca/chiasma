import { describeExecutionError } from "../lib/executionError";
import { UNIFIED_MODEL_CATALOG } from "../lib/modelCatalog";
import type { AgentKind, ProviderAuthQuotaStatus } from "../types/kanban";
import { IconAlertTriangle, IconClock, IconRefresh } from "./Icons";

export interface ExecutionErrorProps {
  error: string;
  diagnostic?: string | undefined;
  onRetry?: (() => void) | undefined;
  onChooseModel?: (() => void) | undefined;
  providerStatuses?: ProviderAuthQuotaStatus[] | undefined;
  currentAgent?: AgentKind | undefined;
  currentModelId?: string | undefined;
  failedAgent?: AgentKind | undefined;
  onSwitchModelAndRetry?: ((agent: AgentKind, modelId: string) => void) | undefined;
}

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
  if (/\b(gemini|antigravity|vertex|neon|argon|carbon)\b/i.test(combined)) {
    return "antigravity";
  }
  return null;
}

function formatResetClock(epoch: number): string {
  const date = new Date(epoch * 1000);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString("ja-JP", { hour: "2-digit", minute: "2-digit" });
}

function isProviderInCooldown(p: ProviderAuthQuotaStatus, nowSec: number): boolean {
  if (p.status_level === "cooldown") return true;
  if (typeof p.cooldown_until_epoch === "number" && p.cooldown_until_epoch > nowSec) {
    return true;
  }
  return p.remaining_percent === 0;
}

function isLimitOrModelKind(kind: string): boolean {
  return (
    kind === "rate_limit" ||
    kind === "quota" ||
    kind === "overloaded" ||
    kind === "model"
  );
}

function computeFailoverTargets(params: {
  isLimitOrModelError: boolean;
  providerStatuses: ProviderAuthQuotaStatus[] | undefined;
  error: string;
  diagnostic: string | undefined;
  currentAgent: AgentKind | undefined;
  currentModelId: string | undefined;
  failedAgent: AgentKind | undefined;
  hasSwitchHandler: boolean;
}) {
  const {
    isLimitOrModelError,
    providerStatuses,
    error,
    diagnostic,
    currentAgent,
    currentModelId,
    failedAgent,
    hasSwitchHandler,
  } = params;
  if (!isLimitOrModelError || !hasSwitchHandler || !providerStatuses?.length) {
    return [];
  }
  const nowSec = Math.floor(Date.now() / 1000);
  const inferredAgent = inferProviderFromErrorText(error, diagnostic);
  const excludedAgents = new Set<AgentKind>();
  if (failedAgent) excludedAgents.add(failedAgent);
  if (inferredAgent) excludedAgents.add(inferredAgent);
  if (currentAgent) excludedAgents.add(currentAgent);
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
      return spec && spec.id !== currentModelId ? { provider: p, spec } : null;
    })
    .filter((item): item is NonNullable<typeof item> => item !== null);
}

function ExecutionErrorActions({
  showChooseModel,
  showRetry,
  onChooseModel,
  onRetry,
}: {
  showChooseModel: boolean;
  showRetry: boolean;
  onChooseModel: (() => void) | undefined;
  onRetry: (() => void) | undefined;
}) {
  if (!showChooseModel && !showRetry) return null;
  return (
    <div className="chat-error-actions">
      {showChooseModel && onChooseModel && (
        <button type="button" className="btn-secondary-sm" onClick={onChooseModel}>
          モデルを選び直す
        </button>
      )}
      {showRetry && onRetry && (
        <button type="button" className="btn-secondary-sm" onClick={onRetry}>
          <IconRefresh /> 再実行
        </button>
      )}
    </div>
  );
}

export function ExecutionError({
  error,
  diagnostic,
  onRetry,
  onChooseModel,
  providerStatuses,
  currentAgent,
  currentModelId,
  failedAgent,
  onSwitchModelAndRetry,
}: ExecutionErrorProps) {
  const description = describeExecutionError(error, diagnostic);
  const hasDetails = !!description.source && description.source !== description.message;
  const isLimitOrModelError = isLimitOrModelKind(description.kind);
  const failoverTargets = computeFailoverTargets({
    isLimitOrModelError,
    providerStatuses,
    error,
    diagnostic,
    currentAgent,
    currentModelId,
    failedAgent,
    hasSwitchHandler: Boolean(onSwitchModelAndRetry),
  });
  const resetTimeText =
    isLimitOrModelError && description.resetsAtEpoch
      ? formatResetClock(description.resetsAtEpoch)
      : "";
  const showChooseModel =
    (description.action === "model" || description.action === "switch_model") &&
    Boolean(onChooseModel);
  const showRetry = description.action !== "model" && Boolean(onRetry);

  return (
    <div className="chat-error-card">
      <div className="chat-error-title">
        <IconAlertTriangle />
        <span>{description.title}</span>
        {resetTimeText && (
          <span className="chat-error-reset-badge">
            <IconClock />
            <span>{resetTimeText} 回復予定</span>
          </span>
        )}
      </div>
      <p className="chat-error-message">{description.message}</p>
      {hasDetails && (
        <details className="chat-error-details">
          <summary>エラーの詳細</summary>
          <pre className="chat-error-body">{description.source}</pre>
        </details>
      )}
      {failoverTargets.length > 0 && (
        <div className="chat-error-failover-row" role="group" aria-label="別モデルで続行">
          {failoverTargets.map(({ provider, spec }) => (
            <button
              key={provider.id}
              type="button"
              className="chat-error-failover-pill"
              onClick={() => onSwitchModelAndRetry?.(provider.id, spec.id)}
            >
              {spec.shortLabel || spec.label} でそのまま続行
            </button>
          ))}
        </div>
      )}
      <ExecutionErrorActions
        showChooseModel={showChooseModel}
        showRetry={showRetry}
        onChooseModel={onChooseModel}
        onRetry={onRetry}
      />
    </div>
  );
}
