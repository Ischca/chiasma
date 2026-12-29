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

export interface ManagedRunFailureInfo {
  kind: "orchestrator" | "goal";
  runId: string;
  rawStatus: string;
  message: string;
  agent?: AgentKind | undefined;
  updatedAtEpochMs?: number | undefined;
  updatedAt?: string | undefined;
}

export interface ManagedRunActivityDescriptor {
  phase: string;
  status: string;
  agent?: string | undefined;
  last_progress_at?: number | undefined;
}

export interface ManagedRunDescriptor {
  id: string;
  session_id: string;
  status: string;
  last_error?: string | undefined;
  resume_requires_answer?: boolean | undefined;
  agent?: AgentKind | undefined;
  orchestrator_agent?: AgentKind | undefined;
  worker_agent?: AgentKind | undefined;
  verifier_agent?: string | undefined;
  subtasks?: Array<{ status: string }> | undefined;
  activity?: ManagedRunActivityDescriptor[] | undefined;
  started_at?: number | undefined;
  updated_at_epoch?: number | undefined;
  last_check?: number | undefined;
}

function normalizeEpochMs(rawEpoch?: number): number | undefined {
  if (typeof rawEpoch !== "number" || !Number.isFinite(rawEpoch) || rawEpoch <= 0) {
    return undefined;
  }
  return rawEpoch < 1_000_000_000_000 ? rawEpoch * 1000 : rawEpoch;
}

function formatManagedEpochMs(ms?: number): string | undefined {
  if (ms === undefined) return undefined;
  return new Date(ms).toLocaleTimeString("ja-JP", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function asAgentKind(value?: string): AgentKind | undefined {
  if (value === "claude_code" || value === "codex" || value === "antigravity") {
    return value;
  }
  return undefined;
}

function resolveAgentForPhase(phase: string, run: ManagedRunDescriptor): AgentKind | undefined {
  if (phase === "worker") return run.worker_agent ?? run.orchestrator_agent;
  if (phase === "review" || phase === "verifier" || phase === "verify") {
    return asAgentKind(run.verifier_agent) ?? run.orchestrator_agent;
  }
  return run.orchestrator_agent ?? run.worker_agent;
}

function resolveLatestFailureActivity(
  activity?: ManagedRunActivityDescriptor[]
): ManagedRunActivityDescriptor | undefined {
  if (!activity || activity.length === 0) return undefined;
  const last = activity[activity.length - 1];
  return last && last.status === "failed" ? last : undefined;
}

const STATUS_PHASE_MAP: Record<string, string> = {
  reviewing: "review",
  ready_review: "review",
  executing_subtask: "worker",
  ready_subtask: "worker",
};

function resolveNextPhaseAfterActivity(
  run: ManagedRunDescriptor
): AgentKind | undefined {
  const statusPhase = STATUS_PHASE_MAP[run.status];
  if (statusPhase) {
    return resolveAgentForPhase(statusPhase, run);
  }
  const lastAct = run.activity?.at(-1);
  if (run.status === "needs_input" && lastAct?.status === "completed") {
    if (lastAct.phase === "plan") return resolveAgentForPhase("worker", run);
    if (lastAct.phase === "worker") return resolveAgentForPhase("review", run);
  }
  return run.orchestrator_agent ?? run.worker_agent;
}

function resolveFailedManagedAgent(
  kind: "orchestrator" | "goal",
  run: ManagedRunDescriptor,
  latestFailedAct?: ManagedRunActivityDescriptor
): AgentKind | undefined {
  if (kind === "goal") {
    return asAgentKind(latestFailedAct?.agent) ?? run.agent;
  }
  if (latestFailedAct) {
    return asAgentKind(latestFailedAct.agent) ?? resolveAgentForPhase(latestFailedAct.phase, run);
  }
  return resolveNextPhaseAfterActivity(run);
}

function resolveFailureEpochMs(
  run: ManagedRunDescriptor,
  latestFailedAct?: ManagedRunActivityDescriptor
): number | undefined {
  const lastAct = run.activity?.at(-1);
  const rawEpoch =
    latestFailedAct?.last_progress_at ||
    lastAct?.last_progress_at ||
    run.last_check ||
    run.started_at ||
    run.updated_at_epoch;
  return normalizeEpochMs(rawEpoch);
}

export function resolveManagedRunFailureInfo(
  kind: "orchestrator" | "goal",
  run: ManagedRunDescriptor,
  resolvedStatus: string
): ManagedRunFailureInfo | null {
  if (resolvedStatus !== "failed" && resolvedStatus !== AUTH_REQUIRED_MANAGED_STATUS) {
    return null;
  }
  const fallbackMsg =
    resolvedStatus === AUTH_REQUIRED_MANAGED_STATUS
      ? "401 Unauthorized: 認証が必要です"
      : "処理が失敗して停止しました";
  const latestFailedAct = resolveLatestFailureActivity(run.activity);
  const updatedAtEpochMs = resolveFailureEpochMs(run, latestFailedAct);
  return {
    kind,
    runId: run.id,
    rawStatus: run.status,
    message: run.last_error?.trim() || fallbackMsg,
    agent: resolveFailedManagedAgent(kind, run, latestFailedAct),
    updatedAtEpochMs,
    updatedAt: formatManagedEpochMs(updatedAtEpochMs),
  };
}

/** 認証エラーや起動失敗で止まった Orchestrator / Goal の状態を `auth_required` / `failed` に読み替える。 */
export function resolveManagedRunStatus(run: {
  status: string;
  last_error?: string | undefined;
  resume_requires_answer?: boolean | undefined;
}): string {
  if (!AUTH_HALT_STATUSES.has(run.status) || run.resume_requires_answer) return run.status;
  if (isAuthErrorText(run.last_error)) return AUTH_REQUIRED_MANAGED_STATUS;
  if (run.status === "needs_input" && Boolean(run.last_error?.trim())) return "failed";
  return run.status;
}

export function resolveManagedPanelStatusLabel(
  run: { status: string; last_error?: string | undefined; resume_requires_answer?: boolean | undefined },
  labels: Record<string, string>
): string {
  const resolved = resolveManagedRunStatus(run);
  if (resolved === AUTH_REQUIRED_MANAGED_STATUS) return "認証待ち";
  if (resolved === "failed") return "エラー停止";
  return labels[resolved] || resolved;
}

export function resolveStageFailureBannerProps(params: {
  managedStatus?: string | undefined;
  managedRunFailure?: ManagedRunFailureInfo | undefined;
  fallbackSummary?: string | undefined;
  defaultAgent: AgentKind;
  onManagedRetry?: (() => void) | undefined;
  onDirectRetry?: (() => void) | undefined;
}) {
  const isManagedFailure =
    params.managedStatus === "failed" ||
    params.managedStatus === AUTH_REQUIRED_MANAGED_STATUS ||
    Boolean(params.managedRunFailure);
  if (!isManagedFailure) {
    return {
      managedError: undefined,
      managedErrorUpdatedAt: undefined,
      agent: params.defaultAgent,
      onRetry: params.onDirectRetry,
    };
  }
  const fallbackMsg =
    params.managedStatus === AUTH_REQUIRED_MANAGED_STATUS
      ? "401 Unauthorized: 認証が必要です"
      : "処理が失敗して停止しました";
  return {
    managedError: params.managedRunFailure?.message || params.fallbackSummary || fallbackMsg,
    managedErrorUpdatedAt: params.managedRunFailure?.updatedAt,
    agent: params.managedRunFailure?.agent ?? params.defaultAgent,
    onRetry: params.onManagedRetry ?? params.onDirectRetry,
  };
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
