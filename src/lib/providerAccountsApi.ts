import { BRIDGE_BASE_URL, apiFetch } from "./api";
import { isJsonRecord, readJsonRecord } from "./workspaceGuards";
import type { AgentKind } from "../types/kanban";

export interface ProviderAccountMutationResult {
  error: string | null;
  /** `add` が成功したときの新アカウント。 */
  account?: { id: string; loginCommand: string } | undefined;
}

const FALLBACK_ERROR = "アカウントの操作に失敗しました";

type AccountAction = "add" | "activate" | "remove";

const ACCOUNT_ENDPOINTS: Record<AccountAction, string> = {
  add: "/api/providers/accounts/add",
  activate: "/api/providers/accounts/activate",
  remove: "/api/providers/accounts/remove",
};

async function postAccountAction(
  path: AccountAction,
  body: Record<string, string>
): Promise<ProviderAccountMutationResult> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}${ACCOUNT_ENDPOINTS[path]}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const data = await readJsonRecord(res);
    if (data?.["status"] !== "ok") {
      const error = data?.["error"];
      return { error: typeof error === "string" && error ? error : FALLBACK_ERROR };
    }
    const account = data["account"];
    if (path === "add" && isJsonRecord(account)) {
      const id = account["id"];
      const command = account["login_command"];
      if (typeof id === "string") {
        return { error: null, account: { id, loginCommand: typeof command === "string" ? command : "" } };
      }
    }
    return { error: null };
  } catch {
    return { error: FALLBACK_ERROR };
  }
}

export const addProviderAccount = (agent: AgentKind, label: string) =>
  postAccountAction("add", { agent, label });

export const activateProviderAccount = (agent: AgentKind, accountId: string) =>
  postAccountAction("activate", { agent, account_id: accountId });

export const removeProviderAccount = (agent: AgentKind, accountId: string) =>
  postAccountAction("remove", { agent, account_id: accountId });
