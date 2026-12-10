import React from "react";
import { summarizeEpicStatuses } from "../lib/epicSummary";
import type { EpicGroup } from "../types/kanban";
import {
  EpicLinkedGitHubPanel,
  type EpicLinkedGitHubPanelProps,
} from "./EpicLinkedGitHubPanel";

const ATTENTION_PREFIX = "要対応:";
const SUMMARY_SEPARATOR = "  /  ";

export type EpicStatusInfoRowProps = EpicLinkedGitHubPanelProps & { activeEpic: EpicGroup };

/** Epic の状況サマリー（1 行）と PR・Issue のポップオーバーを同じ行に並べる。 */
export const EpicStatusInfoRow: React.FC<EpicStatusInfoRowProps> = (props) => {
  const { summaryLines } = summarizeEpicStatuses(props.activeEpic);
  const hasAttention = summaryLines[0]?.startsWith(ATTENTION_PREFIX) === true;
  const attentionLine = hasAttention ? summaryLines[0] : undefined;
  const restLines = hasAttention ? summaryLines.slice(1) : summaryLines;
  const fullText = summaryLines.join(SUMMARY_SEPARATOR);

  return (
    <div className="epic-status-info-row">
      <div className="epic-status-summary-bar" aria-label="Epic 状況サマリー" title={fullText}>
        {attentionLine && (
          <span className="epic-status-summary-line is-attention">{attentionLine}</span>
        )}
        {restLines.length > 0 && (
          <span className="epic-status-summary-line">
            {attentionLine ? SUMMARY_SEPARATOR : ""}
            {restLines.join(SUMMARY_SEPARATOR)}
          </span>
        )}
      </div>
      <EpicLinkedGitHubPanel {...props} />
    </div>
  );
};
