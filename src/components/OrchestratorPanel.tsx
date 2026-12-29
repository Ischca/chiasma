import { useEffect, useId, useRef, useState } from "react";
import type {
  AgentKind,
  LimitPolicy,
  ProviderAuthQuotaStatus,
  ReasoningEffort,
} from "../types/kanban";
import { goalRequest, GOAL_UPDATE_REQUIRED } from "../lib/goalClient";
import { resolveManagedPanelStatusLabel } from "../lib/providerAuth";
import type { StreamRawEvent } from "../lib/sessionStream";
import { describeExecutionError, isGenericExitError } from "../lib/executionError";
import { formatHierarchicalStatus } from "../lib/statusHierarchy";
import { shouldPollOrchestratorRun } from "../lib/orchestratorPolling";
import { runAwaitsAnswer } from "../lib/orchestratorTimeline";
import { MASTER_MODEL_CATALOG, UNIFIED_MODEL_CATALOG, getEffortShortLabel, isReasoningEffort } from "../lib/modelCatalog";
import { ExecutionError } from "./ExecutionError";
import { MarkdownMessage } from "./MarkdownMessage";

export interface OrchestratorSubtask {
  id: string;
  title: string;
  role: string;
  prompt: string;
  status: string;
  summary: string;
  source?: "orchestrator_plan" | "orchestrator_review" | null | undefined;
  after?: number[] | null | undefined;
}

export interface OrchestratorActivity {
  phase: "plan" | "worker" | "review";
  task_id: string;
  after_log_id?: string | undefined;
  external_session_id?: string | null | undefined;
  pid: number;
  status: string;
  events: StreamRawEvent[];
}

export interface OrchestratorRun {
  id: string;
  session_id: string;
  trigger_log_id?: string | undefined;
  submissions?: { id: string; reply: string; question?: string | undefined }[] | undefined;
  title: string;
  objective: string;
  worktree_path: string;
  branch: string;
  orchestrator_agent: AgentKind;
  orchestrator_model: string;
  worker_agent: AgentKind;
  worker_model: string;
  status: string;
  managed_by?: string | undefined;
  paused_status?: string | undefined;
  resume_requires_answer?: boolean | undefined;
  waiting_on_direct_turn?: boolean | undefined;
  plan_summary: string;
  subtasks: OrchestratorSubtask[];
  active_subtask_idx: number;
  review_summary: string;
  question: string;
  last_error: string;
  rounds: number;
  worker_pid: number;
  limit_policy?: LimitPolicy | undefined;
  activity?: OrchestratorActivity[] | undefined;
}

const ORCH_STATUS_LABELS: Record<string, string> = {
  queued: "先行作業の完了待ち",
  planning: "計画を作成中",
  planning_active: "計画・分解中",
  ready_subtask: "サブタスク準備中",
  executing_subtask: "サブエージェント実行中",
  ready_review: "レビュー準備中",
  reviewing: "オーケストレーター検証中",
  needs_input: "判断待ち",
  paused: "一時停止",
  complete: "完了",
};

function runStatusLabel(run: OrchestratorRun) {
  return run.waiting_on_direct_turn
    ? "通常会話の終了待ち"
    : resolveManagedPanelStatusLabel(run, ORCH_STATUS_LABELS);
}

const ROLE_LABELS: Record<string, string> = {
  researcher: "調査",
  implementer: "実装",
  verifier: "検証",
};

export const orchestratorRoleLabel = (role: string) => ROLE_LABELS[role] || role;

const ACTIVITY_STATUS_LABELS: Record<string, string> = {
  pending: "未着手",
  running: "実行中",
  awaiting_approval: "承認待ち",
  completed: "完了",
  failed: "失敗",
  interrupted: "中断",
};

export interface OrchestratorSessionConfig {
  sessionId: string;
  refreshKey: number;
  onWorker: (run: OrchestratorRun) => unknown;
  onState?: (run: OrchestratorRun | undefined) => void;
}

function selectPrimaryRun(matched: OrchestratorRun[]): OrchestratorRun | undefined {
  const latestFirst = [...matched].reverse();
  return (
    latestFirst.find((r) => !["complete", "paused", "needs_input", "queued"].includes(r.status)) ??
    latestFirst.find((r) => r.status === "needs_input") ??
    latestFirst.find((r) => r.status === "queued") ??
    latestFirst[0]
  );
}

export function useSessionOrchestratorRuns(
  config?: OrchestratorSessionConfig
): {
  runs: OrchestratorRun[];
  error: string;
  updateRun: (updated: OrchestratorRun) => void;
} {
  const [runs, setRuns] = useState<OrchestratorRun[]>([]);
  const runsRef = useRef<OrchestratorRun[]>([]);
  const [error, setError] = useState("");
  const [pollKick, setPollKick] = useState(0);
  const workerCallback = useRef(config?.onWorker);
  workerCallback.current = config?.onWorker;
  const stateCallback = useRef(config?.onState);
  stateCallback.current = config?.onState;
  const observedPids = useRef(new Map<string, number>());
  const observedSession = useRef("");
  const lastPollSigRef = useRef("");

  const sessionId = config?.sessionId ?? "";
  const refreshKey = config?.refreshKey ?? 0;

  useEffect(() => {
    if (!sessionId) {
      lastPollSigRef.current = "";
      runsRef.current = [];
      setRuns([]);
      setError("");
      return;
    }
    const lifecycle = { cancelled: false };
    let polling = false;
    let timer: number | null = null;

    const stopPolling = () => {
      if (timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
    };

    const handlePollResult = (matched: OrchestratorRun[]) => {
      const sig = JSON.stringify(matched);
      if (sig !== lastPollSigRef.current) {
        lastPollSigRef.current = sig;
        runsRef.current = matched;
        setRuns(matched);
        setError("");
        stateCallback.current?.(selectPrimaryRun(matched));
      }
      for (const r of matched) {
        const shouldNotify =
          Boolean(r.worker_pid) &&
          r.worker_pid !== observedPids.current.get(r.id) &&
          r.status === "executing_subtask";
        if (shouldNotify && workerCallback.current?.(r) !== false) {
          observedPids.current.set(r.id, r.worker_pid);
        }
      }
      if (!matched.some(shouldPollOrchestratorRun)) {
        stopPolling();
      } else if (timer === null) {
        timer = window.setInterval(() => {
          void poll();
        }, 3000);
      }
    };

    const poll = async () => {
      if (polling) return;
      polling = true;
      try {
        const data = await goalRequest<{ runs: OrchestratorRun[] }>(
          `/api/orchestrator?session_id=${encodeURIComponent(sessionId)}`
        );
        if (!Array.isArray(data.runs) || lifecycle.cancelled) return;
        handlePollResult(data.runs.filter((r) => r.session_id === sessionId));
      } catch (err) {
        if (!lifecycle.cancelled) {
          if (err instanceof Error && err.message === GOAL_UPDATE_REQUIRED) {
            runsRef.current = [];
            setRuns([]);
            stateCallback.current?.(undefined);
            setError("");
            stopPolling();
          } else {
            setError(
              err instanceof Error ? err.message : "接続を確認してください"
            );
          }
        }
      } finally {
        polling = false;
      }
    };
    if (observedSession.current !== sessionId) {
      observedSession.current = sessionId;
      observedPids.current.clear();
      lastPollSigRef.current = "";
      runsRef.current = [];
      setRuns([]);
    }
    void poll();
    return () => {
      lifecycle.cancelled = true;
      stopPolling();
    };
  }, [sessionId, refreshKey, pollKick]);

  const updateRun = (updated: OrchestratorRun) => {
    const next = runsRef.current.map((item) => (item.id === updated.id ? updated : item));
    runsRef.current = next;
    setRuns(next);
    stateCallback.current?.(selectPrimaryRun(next));
    if (shouldPollOrchestratorRun(updated)) {
      setPollKick((k) => k + 1);
    }
  };

  return { runs, error, updateRun };
}

const LIMIT_POLICY_OPTIONS: Array<{ id: LimitPolicy; label: string }> = [
  { id: "manual", label: "手動" },
  { id: "auto_failover", label: "自動切替" },
  { id: "wait_for_reset", label: "回復待機" },
];

type RunControlProps = {
  run: OrchestratorRun;
  onRunUpdated?: ((run: OrchestratorRun) => void) | undefined;
  providerStatuses?: ProviderAuthQuotaStatus[] | undefined;
  onSwitchModelAndRetry?: ((agent: AgentKind, modelId: string) => void) | undefined;
};

// eslint-disable-next-line complexity -- 大規模既存オーケストレータ制御コンポーネントのため段階的に分割予定
export function OrchestratorRunControls({
  run,
  onRunUpdated,
  providerStatuses,
  onSwitchModelAndRetry,
  inPane = false,
}: RunControlProps & { inPane?: boolean | undefined }) {
  const [error, setError] = useState("");
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [answer, setAnswer] = useState("");
  const [limitPolicy, setLimitPolicy] = useState<LimitPolicy>(
    run.limit_policy ?? "manual"
  );
  useEffect(() => {
    if (run.limit_policy) {
      setLimitPolicy(run.limit_policy);
    }
  }, [run.limit_policy]);
  const questionId = useId();
  const needsAnswer = runAwaitsAnswer(run);
  const canResume = run.status === "paused" || run.status === "needs_input";
  const canHandoffToOrchestrator =
    run.managed_by === "direct" &&
    run.status !== "complete" &&
    run.subtasks.some((task) => task.status === "pending");
  const act = async (
    action: "pause" | "resume" | "handoff" | "switch_model",
    extraFields: Record<string, unknown> = {}
  ) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError("");
    try {
      const data = await goalRequest<{ run: OrchestratorRun }>("/api/orchestrator/action", {
        id: run.id,
        action,
        limit_policy: limitPolicy,
        ...(needsAnswer && (action === "resume" || action === "switch_model") && answer.trim()
          ? { answer: answer.trim() }
          : {}),
        ...extraFields,
      });
      onRunUpdated?.(data.run);
      setAnswer("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "接続を確認してください");
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  const latestActivity = run.activity?.at(-1);
  const activityError = run.last_error && latestActivity?.status === "failed"
    ? latestActivity.events.reduceRight<string>((reason, event) => {
        if (reason || event.kind !== "turn_failed") return reason;
        const message = (event.error || event.text)?.trim();
        return message && !isGenericExitError(message) ? message : "";
      }, "")
    : "";
  const failureReason = activityError || run.last_error;
  const question = needsAnswer ? run.question : "";
  const questionIncludesError = !!run.last_error && question.includes(run.last_error);
  const questionText = questionIncludesError ? question.replace(run.last_error, () => failureReason) : question;

  const nowSec = Math.floor(Date.now() / 1000);
  const switchTargets = (providerStatuses ?? [])
    .filter(
      (p) =>
        p.logged_in &&
        p.available &&
        p.id !== run.worker_agent &&
        p.status_level !== "cooldown" &&
        !(typeof p.cooldown_until_epoch === "number" && p.cooldown_until_epoch > nowSec) &&
        p.remaining_percent !== 0
    )
    .map((p) => {
      const spec =
        UNIFIED_MODEL_CATALOG.find(
          (m) => m.agent === p.id && !m.isOrchestrator && m.tier === "flagship"
        ) ?? UNIFIED_MODEL_CATALOG.find((m) => m.agent === p.id);
      return spec ? { provider: p, spec } : null;
    })
    .filter((item): item is NonNullable<typeof item> => item !== null);

  const handleSwitchWorker = (agent: AgentKind, modelId: string) => {
    void act("switch_model", { agent, model_spec: modelId });
    onSwitchModelAndRetry?.(agent, modelId);
  };

  if (inPane && (run.status === "queued" || run.waiting_on_direct_turn)) {
    return <p className="goal-next-action" role="status">{runStatusLabel(run)}</p>;
  }
  if (inPane && !canResume) return null;
  return (
    <>
      {needsAnswer && (
        <form className="goal-question" onSubmit={(event) => {
          event.preventDefault();
          if (answer.trim()) void act("resume");
          else setError("判断や補足を入力してください");
        }}>
          <div id={questionId} role="status" className="goal-question-text">
            <MarkdownMessage text={questionText || "続行に必要な判断を入力してください。"} />
          </div>
          <textarea
            aria-label="オーケストレーターへの回答"
            aria-describedby={questionId}
            placeholder="判断や補足を入力"
            value={answer}
            onChange={(event) => {
              setAnswer(event.target.value);
              if (error) setError("");
            }}
            disabled={busy}
          />
          <div className="goal-question-actions">
            <button type="submit" disabled={busy}>回答して再開</button>
            <button type="button" disabled={busy} onClick={() => void act("pause")}>停止</button>
          </div>
        </form>
      )}
      {failureReason && !questionIncludesError && (
        <ExecutionError
          error={failureReason}
          providerStatuses={providerStatuses}
          currentAgent={run.worker_agent}
          onSwitchModelAndRetry={handleSwitchWorker}
          onRetry={canResume ? () => void act("resume") : undefined}
        />
      )}
      {(canResume || !!failureReason) && (
        <div className="limit-policy-bar">
          <span className="limit-policy-label">制限時ポリシー</span>
          <div className="limit-policy-group" role="group" aria-label="制限時ポリシー">
            {LIMIT_POLICY_OPTIONS.map((opt) => (
              <button
                key={opt.id}
                type="button"
                aria-pressed={limitPolicy === opt.id}
                className={`limit-policy-pill${limitPolicy === opt.id ? " active" : ""}`}
                disabled={busy}
                onClick={() => setLimitPolicy(opt.id)}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>
      )}
      {canResume && switchTargets.length > 0 && !failureReason && (
        <div className="switch-model-resume-row" role="group" aria-label="別モデルで再開">
          <span className="switch-model-resume-label">モデル切替で再開:</span>
          {switchTargets.map(({ provider, spec }) => (
            <button
              key={provider.id}
              type="button"
              className="switch-model-resume-pill"
              disabled={busy}
              onClick={() => handleSwitchWorker(provider.id, spec.id)}
            >
              {spec.shortLabel || spec.label}
            </button>
          ))}
        </div>
      )}
      {!needsAnswer && run.status !== "complete" && (
        <footer>
          {canHandoffToOrchestrator ? (
            <button type="button" disabled={busy} onClick={() => void act("handoff")}>
              オーケストレーターで実行
            </button>
          ) : (
            <>
              <button type="button" disabled={busy} onClick={() => void act(canResume ? "resume" : "pause")}>
                {canResume ? "計画を再開" : "一時停止"}
              </button>
              {run.status === "needs_input" && (
                <button type="button" disabled={busy} onClick={() => void act("pause")}>
                  停止
                </button>
              )}
            </>
          )}
        </footer>
      )}
      {error && <p className="goal-error" role="alert">{error}</p>}
    </>
  );
}

function toReasoningEffort(raw: string): ReasoningEffort | undefined {
  return isReasoningEffort(raw) ? raw : undefined;
}

function formatRunModelLabel(rawModel: string, agent: AgentKind): string {
  const [modelId = "", effortRaw = ""] = rawModel.split("@");
  const models = [...UNIFIED_MODEL_CATALOG, ...MASTER_MODEL_CATALOG];
  const base = models.find((model) => model.id === modelId)?.shortLabel || modelId;
  const parsedEffort = toReasoningEffort(effortRaw);
  const eff = parsedEffort ? ` ${getEffortShortLabel(parsedEffort, modelId, agent)}` : "";
  return `${base}${eff}`.trim();
}

function resolveRunHierarchyReason(run: OrchestratorRun): string | undefined {
  if (run.last_error) return describeExecutionError(run.last_error).message;
  if (run.status === "paused") return "一時停止中です";
  if (run.status === "needs_input") return run.question || "確認・回答待ちです";
  return undefined;
}

function resolveRunHierarchyNextAction(
  run: OrchestratorRun,
  activeStep: OrchestratorSubtask | undefined
): string | undefined {
  if (run.status === "paused") return "「計画を再開」で次の工程へ進みます";
  if (run.status === "needs_input") return "質問に回答すると実行を再開します";
  if (activeStep?.status === "running") return `「${activeStep.title}」の完了を待っています`;
  return undefined;
}

function buildRunStatusHierarchy(run: OrchestratorRun) {
  const activeStep =
    run.subtasks.find((s) => s.status === "running") ??
    run.subtasks.find((s) => s.status === "failed") ??
    run.subtasks.find((s) => s.status === "pending");
  return formatHierarchicalStatus({
    sessionName: run.objective || "現在のセッション",
    sessionStatusLabel: runStatusLabel(run),
    stepName: activeStep?.title,
    stepStatusLabel: activeStep ? (ACTIVITY_STATUS_LABELS[activeStep.status] ?? activeStep.status) : undefined,
    reason: resolveRunHierarchyReason(run),
    nextAction: resolveRunHierarchyNextAction(run, activeStep),
  });
}

// eslint-disable-next-line complexity -- オーケストレータカードの状態表示分岐のため許容
export function OrchestratorRunCard({
  run,
  onRunUpdated,
  providerStatuses,
  onSwitchModelAndRetry,
  answerRenderedElsewhere = false,
}: RunControlProps & {
  /** The timeline shows the pending question after the latest summary (see OrchestratorQuestionPanel). */
  answerRenderedElsewhere?: boolean | undefined;
}) {
  const isDirectPlan = run.managed_by === "direct";
  const controlsHere = !(answerRenderedElsewhere && runAwaitsAnswer(run));
  const showControlsOutside =
    (run.status !== "complete" && !isDirectPlan) ||
    run.status === "needs_input" ||
    !!run.last_error ||
    run.paused_status === "needs_input";
  const completed = run.subtasks.filter((s) => s.status === "completed").length;
  const failedCount = run.subtasks.filter((task) => task.status === "failed").length;
  const orchLabel = formatRunModelLabel(run.orchestrator_model, run.orchestrator_agent);
  const workerLabel = formatRunModelLabel(run.worker_model, run.worker_agent);
  const isDirectAnswer = !isDirectPlan && run.status === "complete" && run.subtasks.length === 0;
  const activity = (run.activity ?? []).map((item, index) => ({ item, index }));
  const statusHierarchy = buildRunStatusHierarchy(run);
  if (isDirectAnswer) {
    return (
      <section
        className="goal-panel orchestrator-panel goal-complete orchestrator-direct-answer"
        aria-label="オーケストレーター"
        data-orch-run-id={run.id}
      >
        <div className="orch-direct-answer-row">
          <strong>オーケストレーター · 直接回答</strong>
          <span className="goal-state" role="status">{orchLabel || "完了"}</span>
        </div>
      </section>
    );
  }
  return (
    <section
      className={`goal-panel orchestrator-panel goal-${run.status}`}
      aria-label={isDirectPlan ? "タスク計画" : "オーケストレーター"}
      data-orch-run-id={run.id}
    >
      <details>
        <summary>
          <svg
            width="16"
            height="16"
            viewBox="0 0 20 20"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.4"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <circle cx="10" cy="4.5" r="2.2" />
            <circle cx="4.5" cy="15" r="2.2" />
            <circle cx="15.5" cy="15" r="2.2" />
            <path d="M8.8 6.4 5.7 13.1M11.2 6.4l3.1 6.7M6.7 15h6.6" />
          </svg>
          <strong>{isDirectPlan ? "タスク計画" : "オーケストレーター"}</strong>
          {run.subtasks.length > 0 && <span>{completed} / {run.subtasks.length}</span>}
          {failedCount > 0 && (
            <span className="orch-failure-count">失敗 {failedCount}</span>
          )}
          <span className="goal-state" role="status">
            {runStatusLabel(run)}
          </span>
        </summary>
        {run.status !== "complete" && (
          <div className="status-hierarchy-block" data-testid="orch-status-hierarchy">
            <div className="status-hierarchy-session">{statusHierarchy.sessionLine}</div>
            {statusHierarchy.stepLine && (
              <div className="status-hierarchy-step">{statusHierarchy.stepLine}</div>
            )}
            {statusHierarchy.reasonLine && (
              <div className="status-hierarchy-reason">{statusHierarchy.reasonLine}</div>
            )}
            {statusHierarchy.nextActionLine && (
              <div className="status-hierarchy-next">{statusHierarchy.nextActionLine}</div>
            )}
          </div>
        )}
        <p className="goal-next-action">
          計画・レビュー {orchLabel} · 作業 {workerLabel}
        </p>
        <ol className="goal-criteria">
          {/* eslint-disable-next-line complexity -- サブタスク状態・依存参照・成果サマリー描画のため許容 */}
          {run.subtasks.map((sub, index) => {
            const attempts = activity.filter(({ item }) => item.task_id === sub.id);
            const lastAttempt = attempts[attempts.length - 1]?.item;
            const status = sub.status === "running" ? lastAttempt?.status || sub.status : sub.status;
            const references = sub.after?.map((number) =>
              `${number}. ${run.subtasks[number - 1]?.title || "タスク名不明"}`
            );
            return (
              <li key={sub.id} className={`goal-criterion-${sub.status === "completed" ? "passed" : sub.status === "failed" ? "uncertain" : "pending"}`}>
                <svg
                  aria-hidden="true"
                  width="16"
                  height="16"
                  viewBox="0 0 20 20"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.4"
                >
                  <circle cx="10" cy="10" r="7" />
                  {sub.status === "completed" ? (
                    <path d="m6 10 3 3 5-6" />
                  ) : sub.status === "running" ? (
                    <circle cx="10" cy="10" r="2.5" fill="currentColor" />
                  ) : sub.status === "failed" ? (
                    <path d="M10 6v5m0 2v1" />
                  ) : null}
                </svg>
                <div>
                  <div className="orch-subtask-row">
                    <span className="orch-role-pill">
                      {orchestratorRoleLabel(sub.role)}
                    </span>
                    <span className="orch-subtask-title">{index + 1}. {sub.title}</span>
                    <span className="orch-subtask-state">
                      {ACTIVITY_STATUS_LABELS[status] || status}
                    </span>
                  </div>
                  <details className="goal-evidence">
                    <summary aria-label={`${sub.title}の指示内容`}>指示内容</summary>
                    <p>{sub.prompt || "指示内容の記録なし"}</p>
                    <p>参照元: {references ? references.join("、") || "独立" : "不明"}</p>
                  </details>
                </div>
              </li>
            );
          })}
        </ol>
        {controlsHere && !showControlsOutside && (
          <OrchestratorRunControls
            run={run}
            onRunUpdated={onRunUpdated}
            providerStatuses={providerStatuses}
            onSwitchModelAndRetry={onSwitchModelAndRetry}
          />
        )}
      </details>
      {controlsHere && showControlsOutside && (
        <OrchestratorRunControls
          run={run}
          onRunUpdated={onRunUpdated}
          providerStatuses={providerStatuses}
          onSwitchModelAndRetry={onSwitchModelAndRetry}
        />
      )}
    </section>
  );
}

/**
 * The answer form for a run waiting on the user's decision, placed by the timeline right after the
 * summary that asks for it. The run card keeps the status; this keeps the question in view.
 */
export function OrchestratorQuestionPanel(props: RunControlProps) {
  return (
    <section
      className="goal-panel orchestrator-panel orchestrator-question-panel"
      aria-label="オーケストレーターからの確認"
      data-orch-run-id={props.run.id}
    >
      <OrchestratorRunControls {...props} />
    </section>
  );
}
