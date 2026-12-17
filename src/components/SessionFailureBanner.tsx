import React from "react";
import { describeExecutionError } from "../lib/executionError";
import { AGENT_LABELS } from "../lib/modelCatalog";
import type { AgentKind, SessionLogEntry } from "../types/kanban";
import { IconAlertTriangle, IconKey, IconRefresh } from "./Icons";
import { useProviderAuthActions } from "./ProviderAuthContext";

export interface SessionFailureBannerProps {
  sessionId?: string | undefined;
  errorEntry: SessionLogEntry | undefined;
  managedError?: string | undefined;
  managedErrorUpdatedAt?: string | undefined;
  agent: AgentKind;
  isRunning: boolean;
  onRetry?: (() => void) | undefined;
}

function scrollToFailureDetail(sessionId?: string) {
  const scope =
    (sessionId
      ? document.querySelector(`.codex-chat-stage[data-session-id="${CSS.escape(sessionId)}"]`)
      : null) ??
    document.querySelector(".codex-chat-stage") ??
    document;
  const matches = scope.querySelectorAll(
    '[data-testid="chat-execution-error"], .chat-error-card, .chat-log-error'
  );
  const target = matches.length > 0 ? matches[matches.length - 1] : null;
  if (!(target instanceof HTMLElement)) return;
  let parent: HTMLElement | null = target.parentElement;
  while (parent) {
    if (parent instanceof HTMLDetailsElement) {
      parent.open = true;
    }
    parent = parent.parentElement;
  }
  target.scrollIntoView({ behavior: "smooth", block: "center" });
}

function resolveFailureBannerMeta(
  rawContent: string,
  errorEntry: SessionLogEntry | undefined,
  agent: AgentKind,
  managedErrorUpdatedAt?: string
) {
  const desc = describeExecutionError(rawContent);
  return {
    desc,
    isAuthError: desc.kind === "auth",
    agentName: AGENT_LABELS[agent].short || agent,
    updatedAtLabel: managedErrorUpdatedAt || errorEntry?.timestamp.trim() || "直近のターン",
  };
}

function FailureTechnicalDetails({ source, message }: { source: string; message: string }) {
  if (!source || source === message) return null;
  return (
    <details className="chat-error-details">
      <summary>技術詳細（原文）</summary>
      <pre className="chat-error-body">{source}</pre>
    </details>
  );
}

export const SessionFailureBanner: React.FC<SessionFailureBannerProps> = ({
  sessionId,
  errorEntry,
  managedError,
  managedErrorUpdatedAt,
  agent,
  isRunning,
  onRetry,
}) => {
  const auth = useProviderAuthActions();
  const rawContent = managedError || errorEntry?.content || "";
  if (!rawContent || isRunning) return null;

  const { desc, isAuthError, agentName, updatedAtLabel } = resolveFailureBannerMeta(
    rawContent,
    errorEntry,
    agent,
    managedError ? managedErrorUpdatedAt : undefined
  );

  return (
    <section
      className={`session-failure-banner${isAuthError ? " is-auth" : ""}`}
      data-testid="session-failure-banner"
      role="alert"
    >
      <div className="session-failure-banner-head">
        <span className="session-failure-banner-title">
          {isAuthError ? <IconKey /> : <IconAlertTriangle />}
          <span>処理終了（回答失敗）: {desc.title}</span>
        </span>
        <span className="session-failure-banner-time" data-testid="session-failure-time">
          更新: {updatedAtLabel}
        </span>
      </div>
      <p className="session-failure-banner-reason" data-testid="session-failure-reason">
        原因: {desc.message}
      </p>
      <p className="session-failure-banner-impact" data-testid="session-failure-impact">
        影響: {agentName} — {desc.impact}
      </p>
      <p className="session-failure-banner-next" data-testid="session-failure-next">
        次の操作: {desc.nextAction}
      </p>
      <FailureTechnicalDetails source={desc.source} message={desc.message} />
      <div className="session-failure-banner-actions">
        {isAuthError && auth && (
          <button
            type="button"
            className="btn-primary-sm"
            data-testid="session-failure-relogin"
            style={{ outline: "none" }}
            onClick={() => auth.launchLogin(agent, "internal")}
          >
            再ログイン
          </button>
        )}
        {onRetry && (
          <button
            type="button"
            className="btn-secondary-sm"
            data-testid="session-failure-retry"
            style={{ outline: "none", display: "inline-flex", alignItems: "center", gap: 4 }}
            onClick={onRetry}
          >
            <IconRefresh />
            <span>再試行</span>
          </button>
        )}
        <button
          type="button"
          className="btn-secondary-sm"
          data-testid="session-failure-scroll-logs"
          style={{ outline: "none" }}
          onClick={() => scrollToFailureDetail(sessionId)}
        >
          詳細ログを見る
        </button>
      </div>
    </section>
  );
};
