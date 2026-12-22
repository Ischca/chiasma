/**
 * PR 自動対応の監視フック。
 *
 * 90 秒ごとに、モードが off 以外で OPEN の PR が紐付いたセッションの snapshot を取り、
 * `planPrAutopilotAction` の判断どおりに実行する。判断そのものは純関数（lib/prAutopilot*）にあり、
 * ここは「取得 → 判断 → 状態を保存 → 実行」の配線だけを持つ。
 * 修正はセッション自身のエージェントの修正ターン（queuedTurn）として積み、既存の drainQueuedTurns が消化する。
 */
import { useEffect, useRef } from "react";
import type { Dispatch, MutableRefObject, SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { postGitHubAction } from "../lib/githubActions";
import { createCoalescedAsyncRunner } from "../lib/githubPullRequests";
import { fetchBaseForConflictFix } from "../lib/prConflictFix";
import {
  applyPrAutopilotPushResult,
  buildPrAutopilotQueuedEntry,
  planPrAutopilotAction,
  type PrAutopilotPlan,
} from "../lib/prAutopilot";
import {
  buildEscalationNotification,
  buildPrAutopilotBusy,
  buildReadyNotification,
  escalationNotifyKey,
  isSamePrAutopilotState,
  isSessionRunningForAutopilot,
  nextPrWatchDelayMs,
  parseSnapshotResponse,
  readyNotifyKey,
  selectPrWatchTargets,
  type PrWatchTarget,
} from "../lib/prAutopilotWatch";
import { getPrAutopilotMode, resolvePrAutopilotEffectiveMode } from "../lib/prAutopilotGuards";
import { findNextQueuedTurnEntry } from "../lib/queuedTurns";
import { withRefreshedLinkedPr } from "../lib/sessionLinks";
import { settleEpicItemOnLinkedWork, settleQuickOnLinkedWork } from "../lib/sessionStatus";
import { readJsonRecord } from "../lib/workspaceGuards";
import type {
  EpicGroup,
  EpicSubItem,
  PrAutopilotState,
  QuickStandaloneSession,
  SessionLogEntry,
} from "../types/kanban";

type AnySession = EpicSubItem | QuickStandaloneSession;
type SessionPatch = <T extends AnySession>(session: T) => T;
interface SessionPostPatch {
  quick: (session: QuickStandaloneSession) => QuickStandaloneSession;
  epic: (session: EpicSubItem) => EpicSubItem;
}

type SimplePlan = Extract<PrAutopilotPlan, { action: "none" | "stop" | "notify_ready" | "escalate" }>;
type BridgePlan = Exclude<PrAutopilotPlan, SimplePlan>;

function isSimplePlan(plan: PrAutopilotPlan): plan is SimplePlan {
  return plan.action === "none" || plan.action === "stop" || plan.action === "notify_ready" || plan.action === "escalate";
}

interface ActionCtx {
  session: AnySession;
  target: PrWatchTarget;
  /** 判断前の state。エスカレーション通知の重複判定に使う。 */
  prev: PrAutopilotState | undefined;
  headSha: string;
}

export interface UsePrAutopilotParams {
  stateLoaded: boolean;
  isSwitchingRepoRef: MutableRefObject<boolean>;
  repoEpochRef: MutableRefObject<number>;
  repoPath: string;
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  setEpics: Dispatch<SetStateAction<EpicGroup[]>>;
  setQuickSessions: Dispatch<SetStateAction<QuickStandaloneSession[]>>;
  managedRunStates: Record<string, string>;
  directTurnsInFlight: MutableRefObject<Map<string, symbol>>;
  activePollingSessionsRef: MutableRefObject<Set<string>>;
  stopRequestedSessionsRef: MutableRefObject<Set<string>>;
  syncSessionPrAndIssueLinks: () => Promise<void>;
  /** プロジェクト常駐エージェントが有効な場合、Rust 側に一元化して二重起動を防ぐ。 */
  residentAgentEnabled?: boolean | undefined;
}

async function postBridge(path: string, payload: Record<string, unknown>): Promise<Record<string, unknown> | null> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    return await readJsonRecord(res);
  } catch {
    return null;
  }
}

function bridgeError(data: Record<string, unknown> | null): string {
  return data && typeof data["error"] === "string" ? data["error"] : "ブリッジの呼び出しに失敗しました";
}

export function usePrAutopilot(params: UsePrAutopilotParams): void {
  const latest = useRef(params);
  latest.current = params;
  const notifiedKeysRef = useRef(new Set<string>());
  const failuresRef = useRef(0);

  useEffect(() => {
    const findSession = (id: string): AnySession | undefined => {
      const p = latest.current;
      return p.quickSessions.find((q) => q.id === id) ?? p.epics.flatMap((e) => e.items).find((i) => i.id === id);
    };

    /** 現在のモードを保ったまま、セッションを書き換える（保存は既存の状態保存に任せる）。 */
    const patchSession = (id: string, patch: SessionPatch, post?: SessionPostPatch) => {
      const p = latest.current;
      p.setQuickSessions((prev) =>
        prev.map((q) => (q.id === id ? (post ? post.quick(patch(q)) : patch(q)) : q)),
      );
      p.setEpics((prev) =>
        prev.map((ep) =>
          ep.items.some((i) => i.id === id)
            ? { ...ep, items: ep.items.map((i) => (i.id === id ? (post ? post.epic(patch(i)) : patch(i)) : i)) }
            : ep,
        ),
      );
    };

    const withState = <T extends AnySession>(s: T, state: PrAutopilotState): T => {
      const cfg = s.prAutopilot;
      if (!cfg || isSamePrAutopilotState(cfg.state, state)) return s;
      return { ...s, prAutopilot: { mode: cfg.mode, state } };
    };

    const commitState = (id: string, state: PrAutopilotState) => patchSession(id, (s) => withState(s, state));

    const commitStateAndEnqueue = (id: string, state: PrAutopilotState, entries: SessionLogEntry[]) =>
      patchSession(id, <T extends AnySession>(s: T): T => {
        const next = withState(s, state);
        // 送信待ちが既にあれば積まない（二重のターンを作らない）。
        if (findNextQueuedTurnEntry(next.sessionLogs)) return next;
        return { ...next, sessionLogs: [...(next.sessionLogs ?? []), ...entries] };
      });

    const notify = (key: string, payload: { title: string; body: string }) => {
      if (notifiedKeysRef.current.has(key)) return;
      notifiedKeysRef.current.add(key);
      void apiFetch(`${BRIDGE_BASE_URL}/api/system/notify`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      }).catch(() => {});
    };

    /** snapshot が MERGED / CLOSED なら紐付けの PR 状態も更新し、完了の扱いへ移す。 */
    const settleLinkedPr = (id: string, prNumber: number, state: "MERGED" | "CLOSED") =>
      patchSession(id, (s) => withRefreshedLinkedPr(s, { number: prNumber, state }), {
        quick: settleQuickOnLinkedWork,
        epic: settleEpicItemOnLinkedWork,
      });

    const isStale = (epoch: number) =>
      latest.current.repoEpochRef.current !== epoch || latest.current.isSwitchingRepoRef.current;

    const runPush = async (target: PrWatchTarget, session: AnySession, state: PrAutopilotState, headSha: string) => {
      const branch = session.worktreeBranch;
      const data = await postBridge("/api/session/pr-watch/push", {
        repo_path: target.repoPath,
        worktree_path: target.worktreePath,
        branch,
        number: target.prNumber,
      });
      if (data?.["status"] === "ok") {
        const outcome = data["pushed"] === true ? "pushed" : "up_to_date";
        // up_to_date のとき、head が変わっていればエージェント自身が push 済み。次の snapshot の head で判定する。
        commitState(target.sessionId, applyPrAutopilotPushResult(state, { outcome, currentHeadSha: headSha }));
        return;
      }
      const rejected = data?.["code"] === "non_fast_forward";
      commitState(
        target.sessionId,
        applyPrAutopilotPushResult(state, { outcome: rejected ? "rejected" : "error", currentHeadSha: headSha }),
      );
    };

    const runMerge = async (target: PrWatchTarget, plan: Extract<PrAutopilotPlan, { action: "merge" }>) => {
      const res = await postGitHubAction("/api/github/pr/merge", {
        number: target.prNumber,
        repo_path: target.repoPath,
        method: plan.method,
        sha: plan.sha,
        deleteBranch: false,
      });
      if (!res.ok) {
        commitState(target.sessionId, {
          ...plan.nextState,
          status: `マージに失敗しました: ${res.error ?? "原因不明"}`,
        });
        return;
      }
      // PR が MERGED になり、セッションが完了の扱いへ移ることを紐付けの同期で反映する。
      await latest.current.syncSessionPrAndIssueLinks();
    };

    const runUpdateBranch = async (target: PrWatchTarget, plan: Extract<PrAutopilotPlan, { action: "update_branch" }>, headSha: string) => {
      const data = await postBridge("/api/session/pr-watch/update-branch", {
        repo_path: target.repoPath,
        number: target.prNumber,
        expected_head_sha: headSha,
      });
      if (data?.["status"] !== "ok") {
        commitState(target.sessionId, { ...plan.nextState, status: `ブランチの更新に失敗しました: ${bridgeError(data)}` });
      }
    };

    const enqueueFix = (
      session: AnySession,
      target: PrWatchTarget,
      plan: Extract<PrAutopilotPlan, { action: "enqueue_fix" | "fetch_base_then_enqueue_fix" }>,
    ) => {
      const entries = buildPrAutopilotQueuedEntry({
        session,
        prompt: plan.prompt,
        auditNote: plan.auditNote,
        nowMs: Date.now(),
      });
      commitStateAndEnqueue(target.sessionId, plan.nextState, entries);
    };

    const runConflictFix = async (
      session: AnySession,
      target: PrWatchTarget,
      plan: Extract<PrAutopilotPlan, { action: "fetch_base_then_enqueue_fix" }>,
    ) => {
      const fetched = await fetchBaseForConflictFix({
        repoPath: target.repoPath,
        worktreePath: target.worktreePath,
        baseBranch: plan.baseRef,
        postBridge,
      });
      if (!fetched.ok) {
        // 試行は数えたまま、修正ターンは積まない。lastAction を残すと次回「修正済み」と誤判定する。
        commitState(target.sessionId, {
          ...plan.nextState,
          lastAction: undefined,
          status: `ベースの取得に失敗しました: ${fetched.error ?? "原因不明"}`,
        });
        return;
      }
      enqueueFix(session, target, plan);
    };

    const executeSimple = (ctx: ActionCtx, plan: SimplePlan) => {
      const { session, target } = ctx;
      commitState(target.sessionId, plan.nextState);
      switch (plan.action) {
        case "none":
          return;
        case "stop":
          settleLinkedPr(target.sessionId, target.prNumber, plan.reason === "merged" ? "MERGED" : "CLOSED");
          return;
        case "notify_ready":
          notify(readyNotifyKey(target.sessionId, ctx.headSha), buildReadyNotification(session.title, target.prNumber));
          return;
        case "escalate": {
          const key = escalationNotifyKey(target.sessionId, plan.nextState.escalation);
          if (key && ctx.prev?.escalation?.reason !== plan.reason) {
            notify(key, buildEscalationNotification(session.title, plan));
          }
          return;
        }
      }
    };

    const executeBridgeAction = async (ctx: ActionCtx, plan: BridgePlan) => {
      const { session, target } = ctx;
      switch (plan.action) {
        case "enqueue_fix":
          enqueueFix(session, target, plan);
          return;
        case "fetch_base_then_enqueue_fix":
          await runConflictFix(session, target, plan);
          return;
        case "push":
          commitState(target.sessionId, plan.nextState);
          await runPush(target, session, plan.nextState, ctx.headSha);
          return;
        case "update_branch":
          commitState(target.sessionId, plan.nextState);
          await runUpdateBranch(target, plan, ctx.headSha);
          return;
        case "merge":
          commitState(target.sessionId, plan.nextState);
          await runMerge(target, plan);
          return;
      }
    };

    const execute = async (ctx: ActionCtx, plan: PrAutopilotPlan) => {
      if (isSimplePlan(plan)) executeSimple(ctx, plan);
      else await executeBridgeAction(ctx, plan);
    };

    /** 戻り値: gh のエラーなどで間隔を延ばすべきなら true。 */
    const pollTarget = async (target: PrWatchTarget, epoch: number): Promise<boolean> => {
      const data = await postBridge("/api/session/pr-watch/snapshot", {
        repo_path: target.repoPath,
        number: target.prNumber,
      });
      if (isStale(epoch)) return false;
      const parsed = parseSnapshotResponse(data);
      if (!parsed.ok) return true;
      // 待っている間にモードや紐付けが変わったセッションは捨てる。
      const session = findSession(target.sessionId);
      if (!session || getPrAutopilotMode(session) === "off") return false;
      const mode = resolvePrAutopilotEffectiveMode(session);
      const p = latest.current;
      const plan = planPrAutopilotAction({
        session,
        snapshot: parsed.pr,
        mode,
        state: session.prAutopilot?.state,
        busy: buildPrAutopilotBusy({
          session,
          managedRunStates: p.managedRunStates,
          hasDirectTurnInFlight: p.directTurnsInFlight.current.has(session.id),
          hasActivePoller: p.activePollingSessionsRef.current.has(session.id),
          stopRequested: p.stopRequestedSessionsRef.current.has(session.id),
          isRunning: isSessionRunningForAutopilot(session),
        }),
        // current_branch は resolvePrAutopilotEffectiveMode で監視のみになるため、ブランチ照合は共通でよい。
        worktreeBranch: session.worktreeBranch,
      });
      const stamped: PrAutopilotPlan = { ...plan, nextState: { ...plan.nextState, checkedAt: Date.now() } };
      await execute({ session, target, prev: session.prAutopilot?.state, headSha: parsed.pr.headRefOid }, stamped);
      return false;
    };

    const tick = async () => {
      const p = latest.current;
      if (!p.stateLoaded || p.isSwitchingRepoRef.current || p.residentAgentEnabled) return;
      const epoch = p.repoEpochRef.current;
      const targets = selectPrWatchTargets({
        quickSessions: p.quickSessions,
        epics: p.epics,
        fallbackRepoPath: p.repoPath,
      });
      let failed = false;
      for (const target of targets) {
        if (isStale(epoch)) return;
        if (await pollTarget(target, epoch)) failed = true;
      }
      failuresRef.current = failed ? failuresRef.current + 1 : 0;
    };

    const runner = createCoalescedAsyncRunner(tick, 0);
    let timer: ReturnType<typeof setTimeout> | undefined;
    let disposed = false;
    const schedule = (delayMs: number = nextPrWatchDelayMs(failuresRef.current)) => {
      timer = setTimeout(() => {
        void runner.trigger().finally(() => {
          if (!disposed) schedule();
        });
      }, delayMs);
    };
    schedule(10_000);
    return () => {
      disposed = true;
      if (timer !== undefined) clearTimeout(timer);
      runner.dispose();
    };
  }, []);
}
