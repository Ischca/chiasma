import { useEffect, useRef, useState } from "react";
import type {
  AgentKind,
  GoalCriterion,
  LimitPolicy,
  ProviderAuthQuotaStatus,
} from "../types/kanban";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { goalRequest, GOAL_UPDATE_REQUIRED } from "../lib/goalClient";
import { UNIFIED_MODEL_CATALOG } from "../lib/modelCatalog";
import { ExecutionError } from "./ExecutionError";
import type { OrchestratorActivity } from "./OrchestratorPanel";

export type ContinuousGoalCriterion = GoalCriterion;

export interface ContinuousGoalPendingRequest {
  request_id: string;
  command_or_tool: string;
  reason: string;
  resolved?: boolean | undefined;
}

export interface ContinuousGoal {
  id: string;
  session_id: string;
  trigger_log_id?: string | undefined;
  title: string;
  objective: string;
  status: string;
  worktree_path: string;
  branch: string;
  agent: AgentKind;
  criteria: ContinuousGoalCriterion[];
  question: string;
  next_action: string;
  last_error: string;
  rounds: number;
  worker_pid: number;
  last_check: number;
  next_check: number;
  interval: number;
  reviewer_session_id: string;
  limit_policy?: LimitPolicy | undefined;
  activity?: OrchestratorActivity[] | undefined;
  pending_requests?: ContinuousGoalPendingRequest[] | undefined;
}

const GOAL_LIMIT_POLICY_OPTIONS: Array<{ id: LimitPolicy; label: string }> = [
  { id: "manual", label: "手動" },
  { id: "auto_failover", label: "自動切替" },
  { id: "wait_for_reset", label: "回復待機" },
];

const LABELS: Record<string, string> = {
  planning: "条件を整理中",
  planning_review: "条件を整理中",
  ready_work: "作業を準備中",
  working: "作業中",
  reviewing: "条件を確認中",
  ready_check: "確認を準備中",
  finishing: "作業を終了中",
  retrying: "再試行待ち",
  needs_input: "判断待ち",
  approval_wait: "承認待ち",
  paused: "自動継続を停止",
  complete: "全条件達成",
};

export interface GoalSessionConfig {
  sessionId: string;
  refreshKey: number;
  onWorker: (goal: ContinuousGoal) => void;
  onState?: (goal: ContinuousGoal | undefined) => void;
  providerStatuses?: ProviderAuthQuotaStatus[] | undefined;
  onSwitchModelAndRetry?: ((agent: AgentKind, modelId: string) => void) | undefined;
}

function isGoalRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

// eslint-disable-next-line complexity -- 大規模既存ゴールパネルコンポーネントのため段階的に分割予定
export function GoalPanel({
  sessionId,
  refreshKey,
  onWorker,
  onState,
  providerStatuses,
  onSwitchModelAndRetry,
}: GoalSessionConfig) {
  const [goal, setGoal] = useState<ContinuousGoal>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [answer, setAnswer] = useState("");
  const [editing, setEditing] = useState<string>();
  const [editText, setEditText] = useState("");
  const [editCheckCommand, setEditCheckCommand] = useState("");
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null);
  const [limitPolicy, setLimitPolicy] = useState<LimitPolicy>("manual");
  const [pollKick, setPollKick] = useState(0);
  useEffect(() => {
    if (goal?.limit_policy) {
      setLimitPolicy(goal.limit_policy);
    }
  }, [goal?.limit_policy]);
  const workerCallback = useRef(onWorker);
  workerCallback.current = onWorker;
  const stateCallback = useRef(onState);
  stateCallback.current = onState;
  const observedPid = useRef(0);
  const observedSession = useRef("");
  const lastPollSigRef = useRef("");
  const pendingRef = useRef(false);

  useEffect(() => {
    const lifecycle = { cancelled: false };
    let polling = false;
    let timer: number | null = null;

    const stopPolling = () => {
      if (timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
    };

    const handlePollResult = (current: ContinuousGoal | undefined) => {
      const sig = JSON.stringify(current ?? null);
      if (sig !== lastPollSigRef.current) {
        lastPollSigRef.current = sig;
        setGoal(current);
        setError("");
        stateCallback.current?.(current);
      }
      if (
        current?.worker_pid &&
        current.worker_pid !== observedPid.current &&
        ["working", "reviewing", "finishing"].includes(current.status)
      ) {
        observedPid.current = current.worker_pid;
        workerCallback.current(current);
      }
      if (!current || ["paused", "needs_input", "complete"].includes(current.status)) {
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
        const data = await goalRequest<{ goals: ContinuousGoal[] }>(`/api/goals?session_id=${encodeURIComponent(sessionId)}`);
        if (!Array.isArray(data.goals)) {
          throw new Error("ゴールの状態を確認できません");
        }
        if (lifecycle.cancelled) return;
        handlePollResult(data.goals.find((g) => g.session_id === sessionId));
      } catch (err) {
        if (!lifecycle.cancelled) {
          if (err instanceof Error && err.message === GOAL_UPDATE_REQUIRED) {
            setGoal(undefined);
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
      observedPid.current = 0;
      lastPollSigRef.current = "";
      setGoal(undefined);
      setUserExpanded(null);
    }
    void poll();
    return () => {
      lifecycle.cancelled = true;
      stopPolling();
    };
  }, [sessionId, refreshKey, pollKick]);

  const act = async (action: string, fields: Record<string, unknown> = {}) => {
    if (!goal || pendingRef.current) return;
    pendingRef.current = true;
    setBusy(true);
    setError("");
    try {
      const payloadFields =
        action === "resume" || action === "check" || action === "switch_model"
          ? { limit_policy: limitPolicy, ...fields }
          : fields;
      const data = await goalRequest<{ goal: ContinuousGoal }>(
        "/api/goals/action",
        { id: goal.id, action, ...payloadFields }
      );
      setGoal(data.goal);
      stateCallback.current?.(data.goal);
      setEditing(undefined);
      setAnswer("");
      if (!["paused", "needs_input", "complete"].includes(data.goal.status)) {
        setPollKick((k) => k + 1);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "接続を確認してください");
    } finally {
      pendingRef.current = false;
      setBusy(false);
    }
  };

  const respondApproval = async (
    request: ContinuousGoalPendingRequest,
    approved: boolean
  ) => {
    if (!goal || pendingRef.current) return;
    pendingRef.current = true;
    setBusy(true);
    setError("");
    try {
      const response = await apiFetch(`${BRIDGE_BASE_URL}/api/session/approval`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          session_id: goal.reviewer_session_id,
          request_id: request.request_id,
          command_or_tool: request.command_or_tool,
          approved,
        }),
      });
      const raw: unknown = await response.json().catch(() => ({}));
      const data = isGoalRecord(raw) ? raw : {};
      if (!response.ok || data["status"] !== "ok") {
        const msg =
          typeof data["error"] === "string" && data["error"]
            ? data["error"]
            : "回答を送信できませんでした";
        throw new Error(msg);
      }
      setGoal((current) =>
        current
          ? {
              ...current,
              pending_requests: current.pending_requests?.filter(
                (item) => item.request_id !== request.request_id
              ),
            }
          : current
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "接続を確認してください");
    } finally {
      pendingRef.current = false;
      setBusy(false);
    }
  };

  if (!goal) {
    return error ? (
      <p className="goal-connection-error" role="status">
        {error}
      </p>
    ) : null;
  }

  const passed = goal.criteria.filter((c) => c.status === "passed").length;
  const halted = ["paused", "needs_input", "complete"].includes(goal.status);
  const blockedOrPaused =
    halted || goal.status === "retrying" || Boolean(goal.last_error);
  const nowSec = Math.floor(Date.now() / 1000);
  const switchTargets = (providerStatuses ?? [])
    .filter(
      (p) =>
        p.logged_in &&
        p.available &&
        p.id !== goal.agent &&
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

  const handleSwitchGoalModel = (agent: AgentKind, modelId: string) => {
    void act("switch_model", {
      agent,
      model_spec: modelId,
      ...(answer.trim() ? { answer: answer.trim() } : {}),
    });
    onSwitchModelAndRetry?.(agent, modelId);
  };
  const formatTime = (seconds: number) =>
    new Date(seconds * 1000).toLocaleTimeString("ja-JP", {
      hour: "2-digit",
      minute: "2-digit",
    });

  const isDetailsOpen = userExpanded ?? goal.status !== "complete";

  return (
    <section className={`goal-panel goal-${goal.status}`} aria-label="継続ゴール">
      <details
        open={isDetailsOpen}
        onToggle={(event) => {
          if (event.target !== event.currentTarget) return;
          setUserExpanded(event.currentTarget.open);
        }}
      >
        <summary>
          <svg
            width="16"
            height="16"
            viewBox="0 0 20 20"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.4"
          >
            <circle cx="10" cy="10" r="7" />
            <circle cx="10" cy="10" r="3" />
          </svg>
          <strong>継続ゴール</strong>
          <span>
            {goal.criteria.length
              ? `${passed} / ${goal.criteria.length} 達成`
              : "チェックリストを作成しています"}
          </span>
          <span className="goal-state" role="status">
            {LABELS[goal.status] || goal.status}
          </span>
          {goal.status !== "needs_input" && <button
            type="button"
            disabled={busy}
            title={halted ? "自動継続を再開" : "現在の作業を続け、次の自動実行を止める"}
            onClick={(event) => {
              event.preventDefault();
              event.stopPropagation();
              void act(halted ? "resume" : "pause");
            }}
          >
            {halted
              ? "再開"
              : "一時停止"}
          </button>}
        </summary>
        <p className="goal-objective">{goal.objective}</p>
        <ol className="goal-criteria">
          {goal.criteria.map((criterion) => (
            <li
              key={criterion.id}
              className={`goal-criterion-${criterion.status}`}
            >
              <svg
                width="16"
                height="16"
                viewBox="0 0 20 20"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.4"
              >
                <circle cx="10" cy="10" r="7" />
                {criterion.status === "passed" ? (
                  <path d="m6 10 3 3 5-6" />
                ) : criterion.status === "uncertain" ? (
                  <path d="M10 6v5m0 2v1" />
                ) : null}
              </svg>
              <div>
                {editing === criterion.id ? (
                  <form
                    onSubmit={(event) => {
                      event.preventDefault();
                      const trimmedCmd = editCheckCommand.trim();
                      void act("edit", {
                        criterion_id: criterion.id,
                        text: editText,
                        ...(trimmedCmd ? { check_command: trimmedCmd } : {}),
                      });
                    }}
                  >
                    <input
                      aria-label="達成条件"
                      value={editText}
                      onChange={(event) => setEditText(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Escape") {
                          event.preventDefault();
                          event.stopPropagation();
                          setEditing(undefined);
                        }
                      }}
                      autoFocus
                      disabled={busy}
                    />
                    <input
                      aria-label="検証コマンド（任意）"
                      placeholder="検証コマンド（任意）"
                      value={editCheckCommand}
                      onChange={(event) => setEditCheckCommand(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Escape") {
                          event.preventDefault();
                          event.stopPropagation();
                          setEditing(undefined);
                        }
                      }}
                      disabled={busy}
                    />
                    <button type="submit" disabled={busy || !editText.trim()}>
                      保存
                    </button>
                    <button type="button" onClick={() => setEditing(undefined)}>
                      取消
                    </button>
                  </form>
                ) : (
                  <>
                    <button
                      type="button"
                      className="goal-criterion-text"
                      title="条件を編集"
                      onClick={() => {
                        setEditing(criterion.id);
                        setEditText(criterion.text);
                        setEditCheckCommand(criterion.check_command ?? "");
                      }}
                    >
                      {criterion.text}
                    </button>
                    {criterion.check_command && (
                      <div
                        className="goal-criterion-check-command"
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 4,
                          marginTop: 4,
                          padding: "2px 6px",
                          borderRadius: 4,
                          border: "1px solid rgba(255, 255, 255, 0.12)",
                          background: "rgba(255, 255, 255, 0.04)",
                          fontSize: "11px",
                          color: "rgba(244, 244, 246, 0.78)",
                        }}
                      >
                        <span>検証コマンド:</span>
                        <code>{criterion.check_command}</code>
                      </div>
                    )}
                  </>
                )}
                <details className="goal-evidence">
                  <summary>
                    {criterion.evidence ? "確認の根拠" : "確認方法"}
                  </summary>
                  <p>{criterion.evidence || criterion.verification}</p>
                </details>
              </div>
            </li>
          ))}
        </ol>
        {goal.status === "needs_input" && (
          <form
            className="goal-question"
            onSubmit={(event) => {
              event.preventDefault();
              void act("resume", { answer });
            }}
          >
            <p>{goal.question}</p>
            <textarea
              aria-label="ゴールへの回答"
              placeholder="判断や補足を入力"
              value={answer}
              onChange={(event) => setAnswer(event.target.value)}
              disabled={busy}
            />
            <button type="submit" disabled={busy || !answer.trim()}>
              回答して再開
            </button>
          </form>
        )}
        {goal.pending_requests?.map((request) => (
          <div
            key={request.request_id}
            className="goal-question"
            role="region"
            aria-label="確認依頼"
          >
            <p>
              確認依頼: <code>{request.command_or_tool}</code>
              {request.reason ? ` — ${request.reason}` : ""}
            </p>
            <div className="goal-approval-actions">
              <button
                type="button"
                disabled={busy}
                onClick={() => void respondApproval(request, true)}
              >
                許可する
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => void respondApproval(request, false)}
              >
                拒否
              </button>
            </div>
          </div>
        ))}
        {goal.last_error && !(goal.status === "needs_input" && goal.question.includes(goal.last_error)) && (
          <ExecutionError
            error={goal.last_error}
            providerStatuses={providerStatuses}
            currentAgent={goal.agent}
            onSwitchModelAndRetry={handleSwitchGoalModel}
            onRetry={
              goal.status === "paused" || goal.status === "retrying"
                ? () => void act("resume")
                : undefined
            }
          />
        )}
        {blockedOrPaused && goal.status !== "complete" && (
          <div className="limit-policy-bar">
            <span className="limit-policy-label">制限時ポリシー</span>
            <div className="limit-policy-group" role="group" aria-label="制限時ポリシー">
              {GOAL_LIMIT_POLICY_OPTIONS.map((opt) => (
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
        {halted && goal.status !== "complete" && switchTargets.length > 0 && !goal.last_error && (
          <div className="switch-model-resume-row" role="group" aria-label="別モデルで再開">
            <span className="switch-model-resume-label">モデル切替で再開:</span>
            {switchTargets.map(({ provider, spec }) => (
              <button
                key={provider.id}
                type="button"
                className="switch-model-resume-pill"
                disabled={busy}
                onClick={() => handleSwitchGoalModel(provider.id, spec.id)}
              >
                {spec.shortLabel || spec.label}
              </button>
            ))}
          </div>
        )}
        {goal.next_action && !halted && (
          <p className="goal-next-action">{goal.next_action}</p>
        )}
        {error && (
          <p className="goal-error" role="alert">
            {error}
          </p>
        )}
        <footer>
          <span>
            {goal.rounds}回の作業
            {goal.last_check
              ? ` · 前回の確認 ${formatTime(goal.last_check)}`
              : ""}
            {["working", "retrying"].includes(goal.status) && goal.next_check
              ? ` · 次の定期確認 ${formatTime(goal.next_check)}`
              : ""}
          </span>
          <button
            type="button"
            disabled={
              busy ||
              [
                "working",
                "planning_review",
                "reviewing",
                "needs_input",
                "finishing",
                "ready_work",
                "ready_check",
              ].includes(goal.status)
            }
            onClick={() => void act("check")}
          >
            今すぐ確認
          </button>
        </footer>
      </details>
    </section>
  );
}
