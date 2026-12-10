import React, { useState } from "react";
import {
  activateProviderAccount,
  addProviderAccount,
  removeProviderAccount,
  type ProviderAccountMutationResult,
} from "../lib/providerAccountsApi";
import { isWatchingLogin, type LoginTerminalTarget } from "../lib/providerAuth";
import type { ProviderAccountStatus, ProviderAuthQuotaStatus } from "../types/kanban";
import { IconTerminal } from "./Icons";
import type { ProviderAuthActions } from "./ProviderAuthContext";

export interface SettingsProviderAccountListProps {
  provider: ProviderAuthQuotaStatus;
  auth: ProviderAuthActions | null;
  refreshProviderStatuses: (forceRefresh?: boolean) => Promise<void>;
}

const SWITCH_NOTE =
  "切り替えると、次のターンから新しいアカウントで起動します。実行中の処理は元のアカウントのまま最後まで動きます。";
const REMOVE_NOTE =
  "このアカウントからログアウトし、認証情報を消します。共有している設定・スキル・会話履歴は残ります。";

type Mutation = () => Promise<ProviderAccountMutationResult>;

/** 操作中フラグとエラー表示をまとめる。成功したらプロバイダー状態を再取得する。 */
function useAccountMutation(refresh: (forceRefresh?: boolean) => Promise<void>) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (mutation: Mutation): Promise<ProviderAccountMutationResult> => {
    setBusy(true);
    setError(null);
    const result = await mutation();
    setError(result.error);
    if (!result.error) await refresh(true);
    setBusy(false);
    return result;
  };
  return { busy, error, run };
}

function AccountLoginButtons({
  provider,
  account,
  auth,
}: {
  provider: ProviderAuthQuotaStatus;
  account: ProviderAccountStatus;
  auth: ProviderAuthActions;
}) {
  const verb = account.logged_in ? "再ログイン" : "ログイン";
  const launch = (target: LoginTerminalTarget) =>
    auth.launchLogin(provider.id, target, { id: account.id, loginCommand: account.login_command });
  return (
    <>
      <button type="button" className="provider-login-btn" onClick={() => launch("internal")}>
        <IconTerminal /> 内蔵ターミナルで{verb}
      </button>
      <button type="button" className="provider-login-btn" onClick={() => launch("external")}>
        外部ターミナルで開く
      </button>
      {isWatchingLogin(auth.loginWatch, provider.id, account.id) && (
        <span className="provider-login-watch" role="status">
          ログインの完了を確認しています…
        </span>
      )}
    </>
  );
}

function AccountSummary({ account }: { account: ProviderAccountStatus }) {
  return (
    <>
      <div className="provider-account-title">
        <span className={`provider-status-indicator ${account.logged_in ? "ok" : "warn"}`} />
        <span className="provider-account-name">{account.label}</span>
        {account.active && <span className="provider-account-active-badge">使用中</span>}
        {account.plan_label && <span className="provider-plan-chip">{account.plan_label}</span>}
        <span className={`settings-scope-tag ${account.logged_in ? "provider-tag-ok" : "provider-tag-warn"}`}>
          {account.logged_in ? "ログイン済" : "未ログイン"}
        </span>
      </div>
      <div className="provider-status-sub">
        {account.account_email && <span className="provider-account-email">{account.account_email} · </span>}
        <span>{account.usage_summary}</span>
        {typeof account.remaining_percent === "number" && <span> · 残り {account.remaining_percent}%</span>}
      </div>
    </>
  );
}

function AccountRow({
  provider,
  account,
  auth,
  refreshProviderStatuses,
}: SettingsProviderAccountListProps & { account: ProviderAccountStatus }) {
  const { busy, error, run } = useAccountMutation(refreshProviderStatuses);
  const [confirmingRemove, setConfirmingRemove] = useState(false);
  return (
    <li className={`provider-account-row${account.active ? " is-active" : ""}`}>
      <AccountSummary account={account} />
      <div className="provider-login-actions" role="group" aria-label={`${account.label} の操作`}>
        {!account.active && (
          <button
            type="button"
            className="provider-login-btn"
            disabled={busy}
            onClick={() => void run(() => activateProviderAccount(provider.id, account.id))}
          >
            このアカウントに切り替え
          </button>
        )}
        {auth && <AccountLoginButtons provider={provider} account={account} auth={auth} />}
        {account.removable && !confirmingRemove && (
          <button type="button" className="provider-login-btn is-danger" onClick={() => setConfirmingRemove(true)}>
            削除
          </button>
        )}
      </div>
      {confirmingRemove && (
        <div className="provider-account-confirm" role="alertdialog" aria-label={`${account.label} を削除`}>
          <span>{REMOVE_NOTE}</span>
          <button
            type="button"
            className="provider-login-btn is-danger"
            disabled={busy}
            onClick={() => void run(() => removeProviderAccount(provider.id, account.id))}
          >
            削除する
          </button>
          <button type="button" className="provider-login-btn" onClick={() => setConfirmingRemove(false)}>
            キャンセル
          </button>
        </div>
      )}
      {error && <div className="provider-account-error" role="alert">{error}</div>}
    </li>
  );
}

function AddAccountForm({ provider, auth, refreshProviderStatuses }: SettingsProviderAccountListProps) {
  const [label, setLabel] = useState("");
  const { busy, error, run } = useAccountMutation(refreshProviderStatuses);
  const add = async (target: LoginTerminalTarget) => {
    const result = await run(() => addProviderAccount(provider.id, label.trim()));
    if (result.error || !result.account) return;
    setLabel("");
    auth?.launchLogin(provider.id, target, { id: result.account.id, loginCommand: result.account.loginCommand });
  };
  const disabled = busy || !label.trim() || !auth;
  return (
    <div className="provider-account-add" role="group" aria-label={`${provider.display_name} にアカウントを追加`}>
      <input
        className="provider-account-input"
        type="text"
        value={label}
        maxLength={40}
        placeholder="表示名（例: 個人用）"
        aria-label="追加するアカウントの表示名"
        onChange={(e) => setLabel(e.target.value)}
      />
      <button type="button" className="provider-login-btn" disabled={disabled} onClick={() => void add("internal")}>
        <IconTerminal /> アカウントを追加して内蔵ターミナルでログイン
      </button>
      <button type="button" className="provider-login-btn" disabled={disabled} onClick={() => void add("external")}>
        外部ターミナルでログイン
      </button>
      {error && <div className="provider-account-error" role="alert">{error}</div>}
    </div>
  );
}

/** 1 プロバイダー配下のアカウント一覧と、追加・切り替え・削除。アカウント情報のない旧形式の応答では何も出さない。 */
export const SettingsProviderAccountList = React.memo<SettingsProviderAccountListProps>((props) => {
  const { provider } = props;
  const accounts = provider.accounts ?? [];
  if (accounts.length === 0 && provider.multi_account_supported === undefined) return null;
  const supported = provider.multi_account_supported !== false;
  return (
    <div className="provider-account-list">
      {accounts.length > 0 && (
        <ul className="provider-account-rows" aria-label={`${provider.display_name} のアカウント`}>
          {accounts.map((account) => (
            <AccountRow key={account.id} {...props} account={account} />
          ))}
        </ul>
      )}
      {accounts.length > 1 && <p className="provider-account-note">{SWITCH_NOTE}</p>}
      {supported && provider.available && <AddAccountForm {...props} />}
      {!supported && (
        <p className="provider-account-note">
          複数アカウントは使えません
          {provider.multi_account_unsupported_reason ? `: ${provider.multi_account_unsupported_reason}` : ""}
        </p>
      )}
    </div>
  );
});
SettingsProviderAccountList.displayName = "SettingsProviderAccountList";
