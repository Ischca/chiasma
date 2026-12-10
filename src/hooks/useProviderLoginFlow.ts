import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  LOGIN_WATCH_INTERVAL_MS,
  LOGIN_WATCH_TIMEOUT_MS,
  PROVIDER_LOGIN_LABELS,
  evaluateLoginWatch,
  startLoginWatch,
  resolveLoginCommand,
  type LoginAccountRef,
  type LoginTerminalTarget,
  type ProviderLoginWatch,
} from "../lib/providerAuth";
import { readJsonRecord } from "../lib/workspaceGuards";
import type { ProviderAuthActions } from "../components/ProviderAuthContext";
import type { AgentKind, ProviderAuthQuotaStatus } from "../types/kanban";

export interface UseProviderLoginFlowParams {
  providerStatuses: ProviderAuthQuotaStatus[];
  refreshProviderStatuses: (forceRefresh?: boolean) => Promise<void>;
  /** 内蔵ターミナルの新しいタブでコマンドを実行する。 */
  openLoginTerminal: (command: string, title: string) => void;
  openAgentSettings: () => void;
  notify: (message: string) => void;
}

async function launchExternalLoginTerminal(agent: AgentKind, accountId?: string): Promise<string | null> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}/api/providers/login-terminal`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(accountId ? { agent, account_id: accountId } : { agent }),
    });
    const data = await readJsonRecord(res);
    if (data?.["status"] === "ok") return null;
    const error = data?.["error"];
    return typeof error === "string" && error ? error : "外部ターミナルを起動できませんでした";
  } catch {
    return "外部ターミナルを起動できませんでした";
  }
}

/**
 * 認証切れの CLI にログインし直す流れ。ターミナルでログインを起動したあと、
 * プロバイダー状態を一定間隔とウィンドウ復帰時に再取得し、ログインを確認したら止める。
 */
export function useProviderLoginFlow(params: UseProviderLoginFlowParams): ProviderAuthActions {
  const [loginWatch, setLoginWatch] = useState<ProviderLoginWatch | null>(null);
  const latest = useRef(params);
  latest.current = params;

  const launchLogin = useCallback((agent: AgentKind, target: LoginTerminalTarget, account?: LoginAccountRef) => {
    const { providerStatuses, openLoginTerminal, notify } = latest.current;
    const label = PROVIDER_LOGIN_LABELS[agent];
    const command = account?.loginCommand?.trim() || resolveLoginCommand(agent, providerStatuses, account?.id);
    if (!command) {
      notify(`${label} のログインコマンドが見つかりません`);
      return;
    }
    const start = () => {
      setLoginWatch(startLoginWatch(agent, target, latest.current.providerStatuses, Date.now(), account?.id));
      notify(`${label} のログインを起動しました。完了すると自動で再確認します`);
    };
    if (target === "internal") {
      openLoginTerminal(command, `${label} ログイン`);
      start();
      return;
    }
    void launchExternalLoginTerminal(agent, account?.id).then((error) => {
      if (error) latest.current.notify(error);
      else start();
    });
  }, []);

  useEffect(() => {
    if (!loginWatch) return;
    const refresh = () => {
      // 通信できない間も結果が返らないため、上限を過ぎたらここでも止める
      if (Date.now() - loginWatch.startedAt >= LOGIN_WATCH_TIMEOUT_MS) {
        setLoginWatch(null);
        return;
      }
      void latest.current.refreshProviderStatuses(true);
    };
    const timer = window.setInterval(refresh, LOGIN_WATCH_INTERVAL_MS);
    window.addEventListener("focus", refresh);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [loginWatch]);

  useEffect(() => {
    if (!loginWatch) return;
    const outcome = evaluateLoginWatch(loginWatch, params.providerStatuses, Date.now());
    if (outcome === "continue") return;
    if (outcome === "saw_logged_out") {
      setLoginWatch({ ...loginWatch, sawLoggedOut: true });
      return;
    }
    const label = PROVIDER_LOGIN_LABELS[loginWatch.agent];
    setLoginWatch(null);
    latest.current.notify(
      outcome === "logged_in"
        ? `${label} のログインを確認しました。再実行できます`
        : `${label} のログイン確認を終了しました。設定の「ログイン・残量を更新」で再確認できます`
    );
  }, [loginWatch, params.providerStatuses]);

  const openAgentSettings = useCallback(() => latest.current.openAgentSettings(), []);

  return useMemo(
    () => ({ openAgentSettings, launchLogin, loginWatch }),
    [openAgentSettings, launchLogin, loginWatch]
  );
}
