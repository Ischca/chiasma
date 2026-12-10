import React from "react";
import { FALLBACK_PROVIDER_STATUSES, isWatchingLogin } from "../lib/providerAuth";
import type { ProviderAuthQuotaStatus } from "../types/kanban";
import { IconTerminal } from "./Icons";
import { SettingsProviderAccountList } from "./SettingsProviderAccountList";
import { useProviderAuthActions, type ProviderAuthActions } from "./ProviderAuthContext";

export interface SettingsProviderStatusCardProps {
  providerStatuses: ProviderAuthQuotaStatus[];
  providerRefreshing: boolean;
  refreshProviderStatuses: (forceRefresh?: boolean) => Promise<void>;
}

function formatProviderResetTime(epoch: number | null | undefined): string | null {
  if (typeof epoch !== "number" || epoch <= 0) return null;
  return new Date(epoch * 1000).toLocaleString("ja-JP", {
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function providerTagText(p: ProviderAuthQuotaStatus): string {
  if (!p.available) return "CLI未検出";
  return p.logged_in ? "ログイン済" : "未ログイン";
}

function ProviderLoginActions({
  provider,
  auth,
}: {
  provider: ProviderAuthQuotaStatus;
  auth: ProviderAuthActions;
}) {
  const verb = provider.logged_in ? "再ログイン" : "ログイン";
  const watching = isWatchingLogin(auth.loginWatch, provider.id);
  return (
    <div
      className={`provider-login-actions${provider.logged_in ? " is-muted" : ""}`}
      role="group"
      aria-label={`${provider.display_name} に${verb}`}
    >
      <code className="provider-login-command">{provider.login_command_hint}</code>
      <button
        type="button"
        className="provider-login-btn"
        onClick={() => auth.launchLogin(provider.id, "internal")}
      >
        <IconTerminal /> 内蔵ターミナルで{verb}
      </button>
      <button
        type="button"
        className="provider-login-btn"
        onClick={() => auth.launchLogin(provider.id, "external")}
      >
        外部ターミナルで開く
      </button>
      {watching && (
        <span className="provider-login-watch" role="status">
          ログインの完了を確認しています…
        </span>
      )}
    </div>
  );
}

function ProviderQuotaBar({ remaining }: { remaining: number }) {
  return (
    <div className="provider-quota-bar-wrap">
      <div className="provider-quota-bar-track">
        <div className="provider-quota-bar-fill" style={{ width: `${remaining}%` }} />
      </div>
      <span className="provider-quota-pct">残り {remaining}%</span>
    </div>
  );
}

function ProviderStatusRow({
  provider: p,
  auth,
  refreshProviderStatuses,
}: {
  provider: ProviderAuthQuotaStatus;
  auth: ProviderAuthActions | null;
  refreshProviderStatuses: (forceRefresh?: boolean) => Promise<void>;
}) {
  // アカウント一覧がある行は、ログイン操作を各アカウントに持たせる
  const hasAccountList = (p.accounts?.length ?? 0) > 0;
  const resetStr = formatProviderResetTime(p.resets_at_epoch);
  return (
    <div className="provider-status-row">
      <div className="provider-status-main">
        <div className="provider-status-title-row">
          <span className={`provider-status-indicator ${p.logged_in ? "ok" : "warn"}`} />
          <span className="settings-row-label">{p.display_name}</span>
          {p.plan_label && <span className="provider-plan-chip">{p.plan_label}</span>}
          <span className={`settings-scope-tag ${p.logged_in ? "provider-tag-ok" : "provider-tag-warn"}`}>
            {providerTagText(p)}
          </span>
        </div>
        <div className="provider-status-sub">
          {p.account_email && <span className="provider-account-email">{p.account_email} · </span>}
          <span>{p.usage_summary}</span>
          {resetStr && <span> · リセット {resetStr}</span>}
        </div>
        {typeof p.remaining_percent === "number" && <ProviderQuotaBar remaining={p.remaining_percent} />}
        {p.available && auth && !hasAccountList && <ProviderLoginActions provider={p} auth={auth} />}
        <SettingsProviderAccountList provider={p} auth={auth} refreshProviderStatuses={refreshProviderStatuses} />
      </div>
    </div>
  );
}

/** 各 CLI のログイン状態と残量。未ログインならここからログインを起動し、完了を自動で再確認する。 */
export const SettingsProviderStatusCard = React.memo<SettingsProviderStatusCardProps>(
  ({ providerStatuses, providerRefreshing, refreshProviderStatuses }) => {
    const auth = useProviderAuthActions();
    const rows = providerStatuses.length > 0 ? providerStatuses : FALLBACK_PROVIDER_STATUSES;
    return (
      <div className="settings-section-card provider-quota-card">
        <div className="settings-section-heading">
          <span>各プロバイダーのログイン状態と利用量・クォータ残量</span>
          <button
            type="button"
            className="settings-action-outline-btn"
            disabled={providerRefreshing}
            onClick={() => void refreshProviderStatuses(true)}
          >
            {providerRefreshing ? "確認中…" : "ログイン・残量を更新"}
          </button>
        </div>
        {rows.map((p) => (
          <ProviderStatusRow key={p.id} provider={p} auth={auth} refreshProviderStatuses={refreshProviderStatuses} />
        ))}
      </div>
    );
  }
);
SettingsProviderStatusCard.displayName = "SettingsProviderStatusCard";
