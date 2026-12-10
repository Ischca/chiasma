import { describeExecutionError } from "./executionError";
import type { AgentKind, ProviderAccountStatus, ProviderAuthQuotaStatus } from "../types/kanban";

/**
 * Orchestrator / Goal が認証エラーで止まったとき、`managedRunStates` に入れる表示用の状態。
 * バックエンドは `needs_input` のまま止めるため、人間の判断待ちと区別するにはフロントで読み替える。
 */
export const AUTH_REQUIRED_MANAGED_STATUS = "auth_required";

/** 認証切れで止まったセッションの要約。状態判定はこの文言で認証待ちを復元する。 */
export const AUTH_REQUIRED_SUMMARY = "認証切れ（CLI の再ログイン待ち）";

export type LoginTerminalTarget = "internal" | "external";

/** ログイン対象のアカウント。追加直後は状態一覧にまだ載らないため、コマンドを直接渡せる。 */
export interface LoginAccountRef {
  id: string;
  loginCommand?: string | undefined;
}

const AUTH_HALT_STATUSES = new Set(["needs_input", "failed"]);

export function isAuthErrorText(text?: string): boolean {
  const trimmed = text?.trim();
  return Boolean(trimmed) && describeExecutionError(trimmed ?? "").kind === "auth";
}

export function isAuthRequiredSummary(summary?: string): boolean {
  return summary === AUTH_REQUIRED_SUMMARY;
}

/** 認証エラーで止まった Orchestrator / Goal の状態を `auth_required` に読み替える。 */
export function resolveManagedRunStatus(run: {
  status: string;
  last_error?: string | undefined;
  resume_requires_answer?: boolean | undefined;
}): string {
  if (!AUTH_HALT_STATUSES.has(run.status) || run.resume_requires_answer) return run.status;
  return isAuthErrorText(run.last_error) ? AUTH_REQUIRED_MANAGED_STATUS : run.status;
}

/** プロバイダー状態をまだ取得できていないときの表示用。ログインコマンドはバックエンドと同じ値。 */
export const FALLBACK_PROVIDER_STATUSES: readonly ProviderAuthQuotaStatus[] = [
  {
    id: "codex",
    display_name: "OpenAI Codex",
    available: false,
    logged_in: false,
    auth_method: "none",
    usage_summary: "取得中…",
    login_command_hint: "codex login",
  },
  {
    id: "claude_code",
    display_name: "Anthropic Claude Code",
    available: false,
    logged_in: false,
    auth_method: "none",
    usage_summary: "取得中…",
    login_command_hint: "claude auth login",
  },
  {
    id: "antigravity",
    display_name: "Google Antigravity",
    available: false,
    logged_in: false,
    auth_method: "none",
    usage_summary: "取得中…",
    login_command_hint: "agy",
  },
];

export function findProviderStatus(
  agent: AgentKind,
  statuses: readonly ProviderAuthQuotaStatus[]
): ProviderAuthQuotaStatus | undefined {
  return statuses.find((p) => p.id === agent) ?? FALLBACK_PROVIDER_STATUSES.find((p) => p.id === agent);
}

/**
 * 指定アカウントの状態。`accountId` 省略時はアクティブなアカウント。
 * 旧形式（accounts なし）や未登録の ID では `undefined` を返す。
 */
export function findAccountStatus(
  provider: ProviderAuthQuotaStatus | undefined,
  accountId?: string
): ProviderAccountStatus | undefined {
  const id = accountId ?? provider?.active_account_id;
  const accounts = provider?.accounts;
  if (!accounts) return undefined;
  return id ? accounts.find((a) => a.id === id) : accounts.find((a) => a.active);
}

/** アカウント単位のログイン状態。アカウント情報がなければプロバイダー全体の値で代用する。 */
function accountLoggedIn(
  provider: ProviderAuthQuotaStatus | undefined,
  accountId: string | undefined
): boolean | undefined {
  const account = findAccountStatus(provider, accountId);
  if (account) return account.logged_in;
  // 指定された別アカウントがまだ一覧にない（追加直後など）ときは、アクティブの値で代用しない
  if (accountId && accountId !== provider?.active_account_id) return undefined;
  return provider?.logged_in;
}

export function resolveLoginCommand(
  agent: AgentKind,
  statuses: readonly ProviderAuthQuotaStatus[],
  accountId?: string
): string {
  const provider = findProviderStatus(agent, statuses);
  const account = findAccountStatus(provider, accountId);
  // 別アカウントを指定したのに一覧にないときに、アクティブ側のコマンドで代用してはいけない
  if (!account && accountId && provider?.accounts && accountId !== provider.active_account_id) return "";
  return (account?.login_command ?? provider?.login_command_hint)?.trim() ?? "";
}

export const PROVIDER_LOGIN_LABELS: Record<AgentKind, string> = {
  claude_code: "Claude Code",
  codex: "Codex",
  antigravity: "Antigravity",
};

/** ログインを起動してから、完了を自動で再確認し続ける上限。 */
export const LOGIN_WATCH_TIMEOUT_MS = 5 * 60_000;
/** `/api/providers/refresh` は CLI の再検出も伴うため、間隔を空けて呼ぶ。 */
export const LOGIN_WATCH_INTERVAL_MS = 6_000;

export interface ProviderLoginWatch {
  agent: AgentKind;
  /** 監視対象のアカウント。開始時点のアクティブなアカウントに固定する（途中で切り替わっても追従しない）。 */
  accountId: string | undefined;
  target: LoginTerminalTarget;
  startedAt: number;
  /**
   * 起動後に一度でも未ログインを観測したか。トークン切れではキャッシュ上はログイン済みのことがあり、
   * 未ログインを経ずに「ログイン済み」と出ても、ログインが完了した証拠にはならない。
   */
  sawLoggedOut: boolean;
}

export function startLoginWatch(
  agent: AgentKind,
  target: LoginTerminalTarget,
  statuses: readonly ProviderAuthQuotaStatus[],
  nowMs: number,
  accountId?: string
): ProviderLoginWatch {
  const provider = statuses.find((p) => p.id === agent);
  const id = accountId ?? provider?.active_account_id;
  return { agent, accountId: id, target, startedAt: nowMs, sawLoggedOut: !accountLoggedIn(provider, id) };
}

/** 監視がこの (agent, account) を指しているか。`accountId` 省略時はプロバイダー単位で見る。 */
export function isWatchingLogin(
  watch: ProviderLoginWatch | null,
  agent: AgentKind,
  accountId?: string
): boolean {
  if (!watch || watch.agent !== agent) return false;
  return accountId === undefined || watch.accountId === undefined || watch.accountId === accountId;
}

export type LoginWatchOutcome = "logged_in" | "saw_logged_out" | "timeout" | "continue";

export function evaluateLoginWatch(
  watch: ProviderLoginWatch,
  statuses: readonly ProviderAuthQuotaStatus[],
  nowMs: number
): LoginWatchOutcome {
  const loggedIn = accountLoggedIn(statuses.find((p) => p.id === watch.agent), watch.accountId);
  if (loggedIn === false && !watch.sawLoggedOut) return "saw_logged_out";
  if (loggedIn === true && watch.sawLoggedOut) return "logged_in";
  return nowMs - watch.startedAt >= LOGIN_WATCH_TIMEOUT_MS ? "timeout" : "continue";
}
