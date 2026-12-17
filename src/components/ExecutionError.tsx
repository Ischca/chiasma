import { describeExecutionError, type ExecutionErrorKind } from "../lib/executionError";
import {
  allowsAgentFailover,
  planExecutionErrorActions,
  type ExecutionErrorActionPlan,
  type FailoverTarget,
} from "../lib/executionErrorActions";
import { PROVIDER_LOGIN_LABELS } from "../lib/providerAuth";
import type { AgentKind, ProviderAuthQuotaStatus } from "../types/kanban";
import { IconAlertTriangle, IconClock, IconKey, IconRefresh, IconSettings, IconTerminal } from "./Icons";
import { useProviderAuthActions, type ProviderAuthActions } from "./ProviderAuthContext";

export { inferProviderFromErrorText } from "../lib/executionErrorActions";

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

function formatResetClock(epoch: number): string {
  const date = new Date(epoch * 1000);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString("ja-JP", { hour: "2-digit", minute: "2-digit" });
}

function resolveResetTimeText(
  description: { kind: ExecutionErrorKind; resetsAtEpoch?: number | undefined },
  isAuth: boolean
): string {
  if (isAuth || !allowsAgentFailover(description.kind) || !description.resetsAtEpoch) return "";
  return formatResetClock(description.resetsAtEpoch);
}

function ExecutionErrorActions({
  plan,
  onChooseModel,
  onRetry,
  onOpenSettings,
}: {
  plan: ExecutionErrorActionPlan;
  onChooseModel: (() => void) | undefined;
  onRetry: (() => void) | undefined;
  onOpenSettings: (() => void) | undefined;
}) {
  const showChooseModel = plan.showChooseModel && onChooseModel;
  const showRetry = plan.showRetry && onRetry;
  const showSettings = plan.showOpenSettings && onOpenSettings;
  if (!showChooseModel && !showRetry && !showSettings) return null;
  return (
    <div className="chat-error-actions">
      {showSettings && (
        <button type="button" className="btn-secondary-sm" onClick={onOpenSettings}>
          <IconSettings /> 設定（エージェント & CLI）を開く
        </button>
      )}
      {showChooseModel && (
        <button type="button" className="btn-secondary-sm" onClick={onChooseModel}>
          {plan.chooseModelLabel}
        </button>
      )}
      {showRetry && (
        <button type="button" className="btn-secondary-sm" onClick={onRetry}>
          <IconRefresh /> 再実行
        </button>
      )}
    </div>
  );
}

function FailoverRow({
  targets,
  labelSuffix,
  isAuth,
  onSwitch,
}: {
  targets: FailoverTarget[];
  labelSuffix: string;
  isAuth: boolean;
  onSwitch: ((agent: AgentKind, modelId: string) => void) | undefined;
}) {
  if (targets.length === 0) return null;
  return (
    <div
      className="chat-error-failover-row"
      role="group"
      aria-label={isAuth ? "別エージェントへ切り替えて再実行" : "別モデルで続行"}
    >
      {isAuth && <span className="chat-error-row-label">別エージェントへ切り替えて再実行</span>}
      {targets.map(({ provider, spec }) => (
        <button
          key={provider.id}
          type="button"
          className="chat-error-failover-pill"
          onClick={() => onSwitch?.(provider.id, spec.id)}
        >
          {spec.shortLabel || spec.label} {labelSuffix}
        </button>
      ))}
    </div>
  );
}

function LoginRow({ agent, auth }: { agent: AgentKind; auth: ProviderAuthActions }) {
  const label = PROVIDER_LOGIN_LABELS[agent];
  const watching = auth.loginWatch?.agent === agent;
  return (
    <div className="chat-error-login-row" role="group" aria-label={`${label} に再ログイン`}>
      <span className="chat-error-row-label">
        <IconKey /> {label} に再ログイン
      </span>
      <button
        type="button"
        className="chat-error-failover-pill"
        onClick={() => auth.launchLogin(agent, "internal")}
      >
        <IconTerminal /> 内蔵ターミナルでログイン
      </button>
      <button
        type="button"
        className="chat-error-failover-pill"
        onClick={() => auth.launchLogin(agent, "external")}
      >
        外部ターミナルで開く
      </button>
      {watching && (
        <span className="chat-error-login-watch" role="status">
          ログインの完了を確認しています…
        </span>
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
  const auth = useProviderAuthActions();
  const description = describeExecutionError(error, diagnostic);
  const hasDetails = !!description.source && description.source !== description.message;
  const plan = planExecutionErrorActions({
    description,
    error,
    diagnostic,
    providerStatuses,
    currentAgent,
    currentModelId,
    failedAgent,
    hasSwitchHandler: Boolean(onSwitchModelAndRetry),
    hasChooseModelHandler: Boolean(onChooseModel),
    hasRetryHandler: Boolean(onRetry),
    hasOpenSettingsHandler: Boolean(auth),
    hasLoginHandler: Boolean(auth),
  });
  const resetTimeText = resolveResetTimeText(description, plan.isAuth);

  return (
    <div className={`chat-error-card${plan.isAuth ? " is-auth" : ""}`}>
      <div className="chat-error-title">
        {plan.isAuth ? <IconKey /> : <IconAlertTriangle />}
        <span>{description.title}</span>
        {plan.isAuth && <span className="chat-error-auth-badge">認証待ち</span>}
        {resetTimeText && (
          <span className="chat-error-reset-badge">
            <IconClock />
            <span>{resetTimeText} 回復予定</span>
          </span>
        )}
      </div>
      <div className="chat-error-summary-grid">
        <p className="chat-error-message">
          <span className="chat-error-field-label">原因:</span> {description.message}
        </p>
        <p className="chat-error-impact">
          <span className="chat-error-field-label">影響:</span> {description.impact}
        </p>
        <p className="chat-error-next">
          <span className="chat-error-field-label">対応先:</span> {description.nextAction}
        </p>
      </div>
      {hasDetails && (
        <details className="chat-error-details">
          <summary>技術詳細（原文）</summary>
          <pre className="chat-error-body">{description.source}</pre>
        </details>
      )}
      {plan.loginAgent && auth && <LoginRow agent={plan.loginAgent} auth={auth} />}
      <FailoverRow
        targets={plan.failoverTargets}
        labelSuffix={plan.failoverLabelSuffix}
        isAuth={plan.isAuth}
        onSwitch={onSwitchModelAndRetry}
      />
      <ExecutionErrorActions
        plan={plan}
        onChooseModel={onChooseModel}
        onRetry={onRetry}
        onOpenSettings={auth?.openAgentSettings}
      />
    </div>
  );
}
