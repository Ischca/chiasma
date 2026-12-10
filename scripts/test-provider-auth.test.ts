import { describe, expect, it } from "bun:test";
import { describeExecutionError, findFailureDiagnostic } from "../src/lib/executionError";
import { planExecutionErrorActions, resolveLoginTargetAgent } from "../src/lib/executionErrorActions";
import {
  AUTH_REQUIRED_MANAGED_STATUS,
  AUTH_REQUIRED_SUMMARY,
  LOGIN_WATCH_TIMEOUT_MS,
  evaluateLoginWatch,
  isAuthErrorText,
  isWatchingLogin,
  startLoginWatch,
  resolveLoginCommand,
  resolveManagedRunStatus,
} from "../src/lib/providerAuth";
import {
  resolvePlacementDotClass,
  resolveManagedRunIndicator,
  resolveQuickSessionPlacement,
  resolveSessionBadge,
  resolveSessionStopReasonFor,
  resolveSubItemPlacement,
} from "../src/lib/sessionStatus";
import { classifySupervisorStopReason, planAutoResumeAction } from "../src/lib/sessionSupervisor";
import { queueTerminalInitialInput, takeTerminalInitialInput } from "../src/lib/terminalInitialInput";
import { resolveComposerActivityLabel, resolveQueuedTurnBlocker } from "../src/lib/queuedTurns";
import type {
  EpicSubItem,
  ProviderAccountStatus,
  ProviderAuthQuotaStatus,
  QuickStandaloneSession,
  SessionLogEntry,
} from "../src/types/kanban";

const NOW = 1_800_000_000_000;

function provider(overrides: Partial<ProviderAuthQuotaStatus>): ProviderAuthQuotaStatus {
  return {
    id: "codex",
    display_name: "OpenAI Codex",
    available: true,
    logged_in: true,
    auth_method: "chatgpt",
    usage_summary: "",
    login_command_hint: "codex login",
    ...overrides,
  };
}

const STATUSES: ProviderAuthQuotaStatus[] = [
  provider({ id: "claude_code", display_name: "Claude Code", logged_in: false, login_command_hint: "claude auth login" }),
  provider({ id: "codex" }),
  provider({ id: "antigravity", display_name: "Antigravity", login_command_hint: "agy" }),
];

function makeQuick(overrides: Partial<QuickStandaloneSession> = {}): QuickStandaloneSession {
  return {
    id: "quick-auth",
    title: "Auth Task",
    agent: "claude_code",
    stage: "in_progress",
    status: "needs_decision",
    worktreeBranch: "feat/quick",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

function makeSubItem(overrides: Partial<EpicSubItem> = {}): EpicSubItem {
  return {
    id: "sub-auth",
    prOrIssueCode: "#24",
    title: "Auth Sub",
    repo: "chiasma",
    stage: "in_progress",
    stateSummary: "",
    nextActionText: "",
    health: "needs_decision",
    worktreeBranch: "feat/test",
    additions: 0,
    deletions: 0,
    assignedAgent: "claude_code",
    pulseDigest: { conclusionLines: [], blockerReason: "", options: [] },
    ...overrides,
  };
}

const directAuthLogs: SessionLogEntry[] = [
  { id: "u1", role: "user", timestamp: "", content: "fix" },
  { id: "e1", role: "tool", timestamp: "", content: "Error: Authentication required. Please run `claude auth login`.", isError: true, eventKind: "turn_failed" },
];

const genericExitAuthLogs: SessionLogEntry[] = [
  { id: "u1", role: "user", timestamp: "", content: "fix" },
  { id: "s1", role: "tool", timestamp: "", content: "Not logged in · Please run /login", eventKind: "stderr_line" },
  { id: "e1", role: "tool", timestamp: "", content: "プロセスが終了コード 1 で終了しました", isError: true, eventKind: "turn_failed" },
];

describe("auth error detection", () => {
  it("classifies the CLI auth messages as auth errors", () => {
    for (const text of [
      "Authentication required",
      "Not logged in · Please run /login",
      "Error: 401 Unauthorized",
      "invalid_api_key",
      "unauthenticated: token expired",
      "ログインが必要です",
    ]) {
      expect(isAuthErrorText(text)).toBe(true);
    }
    expect(isAuthErrorText("rate limit exceeded")).toBe(false);
    expect(isAuthErrorText("")).toBe(false);
  });

  it("prefers an auth stderr line such as Invalid API key behind a generic exit", () => {
    const logs: SessionLogEntry[] = [
      { id: "u1", role: "user", timestamp: "", content: "fix" },
      { id: "s0", role: "tool", timestamp: "", content: "error: failed to write cache", eventKind: "stderr_line" },
      { id: "s1", role: "tool", timestamp: "", content: "Invalid API key · Please run /login", eventKind: "stderr_line" },
      { id: "s2", role: "tool", timestamp: "", content: "warning: retrying request", eventKind: "stderr_line" },
      { id: "e1", role: "tool", timestamp: "", content: "プロセスが終了コード 1 で終了しました", isError: true, eventKind: "turn_failed" },
    ];
    expect(findFailureDiagnostic(logs, logs[4])?.id).toBe("s1");
    expect(resolveSessionBadge({ stage: "in_progress", status: "needs_decision", sessionLogs: logs }).stopReason).toBe(
      "auth_required"
    );
  });

  it("finds the stderr cause behind a generic exit code", () => {
    const failure = genericExitAuthLogs[2];
    const diagnostic = findFailureDiagnostic(genericExitAuthLogs, failure);
    expect(diagnostic?.id).toBe("s1");
    expect(describeExecutionError(failure?.content ?? "", diagnostic?.content).kind).toBe("auth");
  });

  it("rewrites managed runs halted by auth errors to auth_required, but keeps real questions", () => {
    expect(resolveManagedRunStatus({ status: "needs_input", last_error: "Authentication required" })).toBe(
      AUTH_REQUIRED_MANAGED_STATUS
    );
    expect(resolveManagedRunStatus({ status: "failed", last_error: "Not logged in" })).toBe(AUTH_REQUIRED_MANAGED_STATUS);
    expect(
      resolveManagedRunStatus({ status: "needs_input", last_error: "Authentication required", resume_requires_answer: true })
    ).toBe("needs_input");
    expect(resolveManagedRunStatus({ status: "needs_input", last_error: "" })).toBe("needs_input");
    expect(resolveManagedRunStatus({ status: "working", last_error: "Authentication required" })).toBe("working");
  });
});

describe("auth_required status and badges", () => {
  it("shows a dedicated 認証待ち badge for direct sessions with an auth failure", () => {
    for (const logs of [directAuthLogs, genericExitAuthLogs]) {
      const badge = resolveSessionBadge({ stage: "in_progress", status: "needs_decision", sessionLogs: logs });
      expect(badge.stopReason).toBe("auth_required");
      expect(badge.badgeText).toBe("認証待ち");
      expect(badge.badgeClass).toBe("badge-auth_required");
      expect(badge.isAttention).toBe(true);
    }
  });

  it("distinguishes managed auth halts from human-decision waits", () => {
    const quick = makeQuick();
    expect(resolveSessionStopReasonFor(quick, { "orchestrator:quick-auth": "needs_input" })).toBe("needs_input");
    expect(resolveSessionStopReasonFor(quick, { "orchestrator:quick-auth": AUTH_REQUIRED_MANAGED_STATUS })).toBe(
      "auth_required"
    );
  });

  it("keeps 認証待ち on the sidebar and board through the persisted summary", () => {
    const indicator = resolveManagedRunIndicator({ managedStatus: AUTH_REQUIRED_MANAGED_STATUS, currentStage: "in_progress" });
    expect(indicator.nextSummary).toBe(AUTH_REQUIRED_SUMMARY);
    expect(indicator.nextQuickStatus).toBe("needs_decision");
    expect(resolveManagedRunIndicator({ managedStatus: "needs_input" }).nextSummary).toBeUndefined();

    const quickPlacement = resolveQuickSessionPlacement(makeQuick({ summary: AUTH_REQUIRED_SUMMARY }));
    expect(quickPlacement.lane).toBe("attention");
    expect(quickPlacement.badge.stopReason).toBe("auth_required");

    const subPlacement = resolveSubItemPlacement(makeSubItem({ stateSummary: AUTH_REQUIRED_SUMMARY }));
    expect(resolvePlacementDotClass(subPlacement)).toBe("auth_required");
    expect(resolvePlacementDotClass(resolveSubItemPlacement(makeSubItem()))).toBe("needs_decision");
  });

  it("lets the live managed status override a stale auth summary", () => {
    const stale = makeQuick({ summary: AUTH_REQUIRED_SUMMARY });
    expect(resolveSessionStopReasonFor(stale, { "orchestrator:quick-auth": "needs_input" })).toBe("needs_input");
    expect(resolveSessionStopReasonFor(stale, {})).toBe("auth_required");
  });

  it("running sessions are not shown as auth-blocked", () => {
    const badge = resolveSessionBadge({ stage: "in_progress", status: "running", stateSummary: AUTH_REQUIRED_SUMMARY });
    expect(badge.isRunning).toBe(true);
  });
});

describe("composer and queued turns", () => {
  it("labels an auth halt 認証待ち instead of 確認待ち", () => {
    const input = {
      stopping: false,
      running: false,
      phase: { phase: "none" as const },
      needsDecision: true,
      authRequired: true,
      managedPlanQueued: false,
      pendingTurnCount: 0,
      hasLogs: true,
    };
    expect(resolveComposerActivityLabel(input)).toBe("認証待ち");
    expect(resolveComposerActivityLabel({ ...input, authRequired: false })).toBe("確認待ち");
  });

  it("treats a managed auth halt as waiting, not as a running run", () => {
    const blocker = resolveQueuedTurnBlocker({
      isSessionRunning: false,
      orchestratorStatus: AUTH_REQUIRED_MANAGED_STATUS,
      hasDirectTurnInFlight: false,
      hasActivePoller: false,
      stopRequested: false,
      hasUnresolvedApproval: false,
    });
    expect(blocker).toBe("managed_waiting");
  });
});

describe("supervisor never auto-resumes auth failures", () => {
  it("escalates auth_required to a human", () => {
    const session = makeQuick({ sessionLogs: directAuthLogs });
    expect(classifySupervisorStopReason({ session, nowMs: NOW })).toBe("auth_required");
    const plan = planAutoResumeAction({
      session,
      managedRunStates: {},
      providerStatuses: STATUSES,
      autoResumeEnabled: true,
      autoResumePaused: false,
      nowMs: NOW,
    });
    expect(plan.action).toBe("escalate_human");
  });
});

describe("error card actions", () => {
  const base = {
    providerStatuses: STATUSES,
    hasSwitchHandler: true,
    hasChooseModelHandler: true,
    hasRetryHandler: true,
    hasOpenSettingsHandler: true,
    hasLoginHandler: true,
    nowSec: NOW / 1000,
  };

  it("offers switch-agent, settings, and login for auth errors, excluding the failed agent", () => {
    const error = "Authentication required";
    const plan = planExecutionErrorActions({
      ...base,
      description: describeExecutionError(error),
      error,
      failedAgent: "claude_code",
      currentAgent: "claude_code",
    });
    expect(plan.isAuth).toBe(true);
    expect(plan.showOpenSettings).toBe(true);
    expect(plan.loginAgent).toBe("claude_code");
    expect(plan.failoverTargets.map((t) => t.provider.id).sort()).toEqual(["antigravity", "codex"]);
    expect(plan.failoverLabelSuffix).toBe("に切り替えて再実行");
    expect(plan.showChooseModel).toBe(false);
  });

  it("falls back to choosing another agent when no failover target is logged in", () => {
    const error = "Authentication required";
    const plan = planExecutionErrorActions({
      ...base,
      providerStatuses: [provider({ id: "claude_code", logged_in: true })],
      description: describeExecutionError(error),
      error,
      failedAgent: "claude_code",
    });
    expect(plan.failoverTargets).toEqual([]);
    expect(plan.showChooseModel).toBe(true);
    expect(plan.chooseModelLabel).toBe("別のエージェントを選ぶ");
  });

  it("hides login and settings when no auth actions are provided", () => {
    const error = "Authentication required";
    const plan = planExecutionErrorActions({
      ...base,
      hasOpenSettingsHandler: false,
      hasLoginHandler: false,
      description: describeExecutionError(error),
      error,
    });
    expect(plan.showOpenSettings).toBe(false);
    expect(plan.loginAgent).toBeNull();
  });

  it("keeps the quota failover behavior unchanged", () => {
    const error = "insufficient_quota: usage limit reached";
    const plan = planExecutionErrorActions({
      ...base,
      description: describeExecutionError(error),
      error,
      currentAgent: "codex",
    });
    expect(plan.isAuth).toBe(false);
    expect(plan.showOpenSettings).toBe(false);
    expect(plan.loginAgent).toBeNull();
    expect(plan.failoverLabelSuffix).toBe("でそのまま続行");
    expect(plan.failoverTargets.map((t) => t.provider.id)).toEqual(["antigravity"]);
  });

  it("resolves the login target from the failed agent, then the error text, then the current agent", () => {
    expect(resolveLoginTargetAgent({ error: "Authentication required", failedAgent: "codex", currentAgent: "claude_code" })).toBe("codex");
    expect(resolveLoginTargetAgent({ error: "Gemini: not logged in", currentAgent: "claude_code" })).toBe("antigravity");
    expect(resolveLoginTargetAgent({ error: "Authentication required", currentAgent: "claude_code" })).toBe("claude_code");
  });
});

describe("login launch and re-detection", () => {
  it("uses the backend login command, with a fallback before statuses load", () => {
    expect(resolveLoginCommand("claude_code", STATUSES)).toBe("claude auth login");
    expect(resolveLoginCommand("antigravity", [])).toBe("agy");
  });

  it("stops watching once the provider reports logged in, or after the timeout", () => {
    const watch = startLoginWatch("claude_code", "internal", STATUSES, NOW);
    expect(watch.sawLoggedOut).toBe(true);
    expect(evaluateLoginWatch(watch, STATUSES, NOW + 1000)).toBe("continue");
    const loggedIn = STATUSES.map((p) => (p.id === "claude_code" ? { ...p, logged_in: true } : p));
    expect(evaluateLoginWatch(watch, loggedIn, NOW + 1000)).toBe("logged_in");
    expect(evaluateLoginWatch(watch, STATUSES, NOW + LOGIN_WATCH_TIMEOUT_MS)).toBe("timeout");
  });

  it("does not confirm a re-login while the cached status never left logged in", () => {
    const watch = startLoginWatch("codex", "internal", STATUSES, NOW);
    expect(watch.sawLoggedOut).toBe(false);
    expect(evaluateLoginWatch(watch, STATUSES, NOW + 6000)).toBe("continue");
    const loggedOut = STATUSES.map((p) => (p.id === "codex" ? { ...p, logged_in: false } : p));
    expect(evaluateLoginWatch(watch, loggedOut, NOW + 12_000)).toBe("saw_logged_out");
    expect(evaluateLoginWatch({ ...watch, sawLoggedOut: true }, STATUSES, NOW + 18_000)).toBe("logged_in");
    expect(evaluateLoginWatch(watch, STATUSES, NOW + LOGIN_WATCH_TIMEOUT_MS)).toBe("timeout");
  });

  it("hands the login command to the terminal tab exactly once", () => {
    queueTerminalInitialInput("rtab-login-1", "claude auth login");
    expect(takeTerminalInitialInput("rtab-login-1")).toBe("claude auth login");
    expect(takeTerminalInitialInput("rtab-login-1")).toBeUndefined();
  });
});

describe("per-account login watch", () => {
  function account(id: string, overrides: Partial<ProviderAccountStatus> = {}): ProviderAccountStatus {
    return {
      id,
      label: id,
      kind: id === "default" ? "default" : "managed",
      active: false,
      logged_in: true,
      usage_summary: "",
      login_command: `CLAUDE_CONFIG_DIR='/x/${id}' claude auth login`,
      removable: id !== "default",
      ...overrides,
    };
  }

  function multi(work: Partial<ProviderAccountStatus> = {}, def: Partial<ProviderAccountStatus> = {}): ProviderAuthQuotaStatus[] {
    return [
      provider({
        id: "claude_code",
        logged_in: true,
        login_command_hint: "claude auth login",
        active_account_id: "default",
        multi_account_supported: true,
        accounts: [account("default", { active: true, ...def }), account("work", work)],
      }),
    ];
  }

  it("uses the target account's own login command, not the active one's", () => {
    const statuses = multi();
    expect(resolveLoginCommand("claude_code", statuses, "work")).toBe("CLAUDE_CONFIG_DIR='/x/work' claude auth login");
    expect(resolveLoginCommand("claude_code", statuses)).toBe("CLAUDE_CONFIG_DIR='/x/default' claude auth login");
    expect(resolveLoginCommand("claude_code", statuses, "ghost")).toBe("");
  });

  it("judges completion by that account's logged_in, ignoring other accounts", () => {
    const watch = startLoginWatch("claude_code", "internal", multi({ logged_in: false }), NOW, "work");
    expect(watch.accountId).toBe("work");
    expect(watch.sawLoggedOut).toBe(true);
    // 既定アカウントがログイン済みでも、work が未ログインの間は完了にしない
    expect(evaluateLoginWatch(watch, multi({ logged_in: false }), NOW + 1000)).toBe("continue");
    expect(evaluateLoginWatch(watch, multi({ logged_in: true }), NOW + 1000)).toBe("logged_in");
  });

  it("does not confirm on another account's login", () => {
    const watch = startLoginWatch("claude_code", "internal", multi({ logged_in: false }, { logged_in: false }), NOW, "work");
    expect(evaluateLoginWatch(watch, multi({ logged_in: false }, { logged_in: true }), NOW + 1000)).toBe("continue");
  });

  it("waits for an account that is not listed yet (just added)", () => {
    const only = multi().map((p) => ({ ...p, accounts: (p.accounts ?? []).filter((a) => a.id !== "work") }));
    const watch = startLoginWatch("claude_code", "internal", only, NOW, "work");
    expect(watch.sawLoggedOut).toBe(true);
    expect(evaluateLoginWatch(watch, only, NOW + 1000)).toBe("continue");
    expect(evaluateLoginWatch(watch, multi(), NOW + 2000)).toBe("logged_in");
  });

  it("pins the watch to the account that was active at launch", () => {
    const watch = startLoginWatch("claude_code", "external", multi({ logged_in: false }, { logged_in: false }), NOW);
    expect(watch.accountId).toBe("default");
    expect(isWatchingLogin(watch, "claude_code", "default")).toBe(true);
    expect(isWatchingLogin(watch, "claude_code", "work")).toBe(false);
    expect(isWatchingLogin(watch, "claude_code")).toBe(true);
    expect(isWatchingLogin(watch, "codex")).toBe(false);
    expect(isWatchingLogin(null, "claude_code")).toBe(false);
  });
});
