import { createContext, useContext } from "react";
import type { LoginAccountRef, LoginTerminalTarget, ProviderLoginWatch } from "../lib/providerAuth";
import type { AgentKind } from "../types/kanban";

/**
 * 認証切れからの復旧導線。エラーカードは Direct / Orchestrator / Goal の各所で描かれるため、
 * props で通さずにコンテキストで配る。提供されていない場所ではボタンを出さない。
 */
export interface ProviderAuthActions {
  openAgentSettings: () => void;
  /** `account` 省略時はアクティブなアカウントでログインする。 */
  launchLogin: (agent: AgentKind, target: LoginTerminalTarget, account?: LoginAccountRef) => void;
  loginWatch: ProviderLoginWatch | null;
}

export const ProviderAuthContext = createContext<ProviderAuthActions | null>(null);

export function useProviderAuthActions(): ProviderAuthActions | null {
  return useContext(ProviderAuthContext);
}
