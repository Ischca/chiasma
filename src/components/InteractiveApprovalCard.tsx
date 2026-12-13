import React from "react";
import type { PendingApprovalItem } from "../types/kanban";
import { IconApproval, IconCheck, IconClose, IconPlusCircle } from "./Icons";

export interface InteractiveApprovalResponse {
  sessionId: string;
  requestId: string;
  commandOrTool: string;
  approved: boolean;
  persistRuleToHarness?: boolean | undefined;
}

export interface InteractiveApprovalCardProps {
  sessionId: string;
  approval: PendingApprovalItem;
  onRespond: (params: InteractiveApprovalResponse) => void;
}

/**
 * ask_permission の承認待ちカード。
 * 会話の末尾（ChatTimeline の extraTrailingContent）に置き、最下部追従の対象にする。
 */
export const InteractiveApprovalCard = React.memo<InteractiveApprovalCardProps>(
  ({ sessionId, approval, onRespond }) => {
    const respond = (approved: boolean, persistRuleToHarness?: boolean) =>
      onRespond({
        sessionId,
        requestId: approval.requestId,
        commandOrTool: approval.commandOrTool,
        approved,
        ...(persistRuleToHarness === undefined ? {} : { persistRuleToHarness }),
      });
    return (
      <div className="interactive-approval-card" role="group" aria-label="実行承認リクエスト">
        <div className="interactive-approval-header">
          <span className="interactive-approval-badge">
            <IconApproval /> 実行承認リクエスト (ask_permission)
          </span>
          <code className="interactive-approval-cmd">{approval.commandOrTool}</code>
        </div>
        <p className="interactive-approval-reason">{approval.reason}</p>
        <div className="interactive-approval-actions">
          <button
            type="button"
            className="interactive-approval-btn approve"
            onClick={() => respond(true, false)}
          >
            <IconCheck />
            <span>承認して実行</span>
          </button>
          <button
            type="button"
            className="interactive-approval-btn persist"
            onClick={() => respond(true, true)}
          >
            <IconPlusCircle />
            <span>承認＋Harness² Permissions恒久登録</span>
          </button>
          <button
            type="button"
            className="interactive-approval-btn reject"
            onClick={() => respond(false)}
          >
            <IconClose />
            <span>拒否</span>
          </button>
        </div>
      </div>
    );
  }
);

/**
 * 未解決の承認待ちがあるときだけカードを返す。
 * 呼び出し側のハンドラが毎回作り直されても ChatTimeline のメモ化を崩さないよう、参照を固定する。
 */
export function usePendingApprovalSlot(
  sessionId: string,
  approval: PendingApprovalItem | undefined,
  onRespond: InteractiveApprovalCardProps["onRespond"]
): React.ReactNode {
  const onRespondRef = React.useRef(onRespond);
  onRespondRef.current = onRespond;
  const respond = React.useCallback<InteractiveApprovalCardProps["onRespond"]>(
    (params) => onRespondRef.current(params),
    []
  );
  return React.useMemo(
    () =>
      approval && !approval.resolved ? (
        <InteractiveApprovalCard sessionId={sessionId} approval={approval} onRespond={respond} />
      ) : undefined,
    [sessionId, approval, respond]
  );
}
