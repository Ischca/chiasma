import { createContext, useContext } from "react";
import type { LoginTerminalTarget, ProviderLoginWatch } from "../lib/providerAuth";
import type { AgentKind } from "../types/kanban";

/**
 * 認証切れからの復旧導線。エラーカードは Direct / Orchestrator / Goal の各所で描かれるため、
 * props で通さずにコンテキストで配る。提供されていない場所ではボタンを出さない。
 */
export interface ProviderAuthActions {
  openAgentSettings: () => void;
  launchLogin: (agent: AgentKind, target: LoginTerminalTarget) => void;
  loginWatch: ProviderLoginWatch | null;
}

export const ProviderAuthContext = createContext<ProviderAuthActions | null>(null);

export function useProviderAuthActions(): ProviderAuthActions | null {
  return useContext(ProviderAuthContext);
}
