import React, { useEffect, useId, useRef, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import type { ContinuousGoal, ContinuousGoalPendingRequest } from "./GoalPanel";
import { IconApproval, IconCheck, IconClose } from "./Icons";

export interface GoalApprovalCardsProps {
  goal: ContinuousGoal;
  onRequestResolved?: ((requestId: string) => void) | undefined;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

async function submitGoalApproval(
  reviewerSessionId: string,
  request: ContinuousGoalPendingRequest,
  approved: boolean
): Promise<void> {
  const response = await apiFetch(`${BRIDGE_BASE_URL}/api/session/approval`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      session_id: reviewerSessionId,
      request_id: request.request_id,
      command_or_tool: request.command_or_tool,
      approved,
    }),
  });
  const raw: unknown = await response.json().catch(() => ({}));
  const data = isRecord(raw) ? raw : {};
  if (!response.ok || data["status"] !== "ok") {
    const msg =
      typeof data["error"] === "string" && data["error"]
        ? data["error"]
        : "回答を送信できませんでした";
    throw new Error(msg);
  }
}

interface GoalApprovalCardItemProps {
  request: ContinuousGoalPendingRequest;
  descId: string;
  busy: boolean;
  onRespond: (request: ContinuousGoalPendingRequest, approved: boolean) => void;
}

const GoalApprovalCardItem: React.FC<GoalApprovalCardItemProps> = ({
  request,
  descId,
  busy,
  onRespond,
}) => (
  <div
    className="goal-question goal-approval-card"
    role="region"
    aria-label="確認依頼"
  >
    <div id={descId} className="goal-approval-header">
      <span className="goal-approval-badge">
        <IconApproval /> 確認依頼
      </span>
      <code className="goal-approval-cmd">{request.command_or_tool}</code>
    </div>
    {request.reason && (
      <p className="goal-approval-reason">{request.reason}</p>
    )}
    <div className="goal-approval-actions">
      <button
        type="button"
        className="goal-approval-btn approve"
        disabled={busy}
        aria-describedby={descId}
        onClick={() => onRespond(request, true)}
      >
        <IconCheck />
        <span>許可する</span>
      </button>
      <button
        type="button"
        className="goal-approval-btn reject"
        disabled={busy}
        aria-describedby={descId}
        onClick={() => onRespond(request, false)}
      >
        <IconClose />
        <span>拒否</span>
      </button>
    </div>
  </div>
);

export const GoalApprovalCards = React.memo<GoalApprovalCardsProps>(({
  goal,
  onRequestResolved,
}) => {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [resolvedIds, setResolvedIds] = useState<string[]>([]);
  const pendingRef = useRef(false);
  const idPrefix = useId();

  useEffect(() => {
    setError("");
    setResolvedIds([]);
  }, [goal.id, goal.session_id]);

  const visibleRequests = (goal.pending_requests ?? []).filter(
    (request) => !request.resolved && !resolvedIds.includes(request.request_id)
  );

  const respondApproval = async (
    request: ContinuousGoalPendingRequest,
    approved: boolean
  ) => {
    if (pendingRef.current) return;
    pendingRef.current = true;
    setBusy(true);
    setError("");
    try {
      await submitGoalApproval(goal.reviewer_session_id, request, approved);
      setResolvedIds((prev) =>
        prev.includes(request.request_id) ? prev : [...prev, request.request_id]
      );
      onRequestResolved?.(request.request_id);
    } catch (err) {
      setError(err instanceof Error ? err.message : "接続を確認してください");
    } finally {
      pendingRef.current = false;
      setBusy(false);
    }
  };

  if (visibleRequests.length === 0 && !error) {
    return null;
  }

  return (
    <div className="goal-approval-trailing">
      {visibleRequests.map((request) => (
        <GoalApprovalCardItem
          key={request.request_id}
          request={request}
          descId={`${idPrefix}-${request.request_id}`}
          busy={busy}
          onRespond={(req, approved) => void respondApproval(req, approved)}
        />
      ))}
      {error && (
        <p className="goal-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
});
