import React, { useState } from "react";
import { formatChiaTargetLabel, resolveVisibleChiaLlmError } from "../lib/chiaLabels";
import type { WorkEntity } from "../lib/workEntity";
import { formatHierarchicalStatus } from "../lib/statusHierarchy";
import {
  formatLlmErrorTargetLabel,
  type ChiaActiveBotSummary,
  type ChiaActivityState,
  type ChiaStatusResponse,
} from "../lib/chia";
import {
  ChiaAvatar,
  botTaskStatusToMood,
  deriveBotAvatarConfig,
  toBotRoleSafe,
} from "./ChiaAvatar";
import { formatEpochShort } from "./ChiaActivityPanel";
import type { ChiaWorkspaceTab } from "./ChiaWorkspace";
import { IconClose } from "./Icons";
import { WorkEntityKindIcon, WorkEntityRow } from "./WorkEntityRow";
import { useChiaResidentEntity, WorkEntityStatusPill } from "./WorkEntityStatusPill";

export interface ChiaResidentPresenceProps {
  chiaStatus: ChiaStatusResponse | null;
  chiaActivity: ChiaActivityState;
  onToggleResidentPause: () => void;
  onOpenAttentionQueue: () => void;
  onOpenChiaWorkspace?: ((tab?: ChiaWorkspaceTab) => void) | undefined;
  onOpenChiaSettings?: (() => void) | undefined;
  onOpenProviderLogin?: (() => void) | undefined;
  onRetryChiaEvaluate?: (() => void) | undefined;
  compactHeader?: boolean | undefined;
  /** Chia 画面を開いているとき。固定行を選択中の見た目にする。 */
  selected?: boolean | undefined;
}

const ROLE_LABELS: Record<string, string> = {
  researcher: "調査",
  developer: "開発",
  qa: "検証",
  coordinator: "整理",
};

function ChiaPopoverBotList({ bots }: { bots: readonly ChiaActiveBotSummary[] }) {
  if (bots.length === 0) return null;
  return (
    <div className="chia-popover-bots">
      {bots.slice(0, 4).map((bot) => (
        <div key={bot.id} className="chia-popover-bot-row">
          <ChiaAvatar
            config={deriveBotAvatarConfig(toBotRoleSafe(bot.role))}
            mood={botTaskStatusToMood(bot.status)}
            size={18}
          />
          <span className="chia-popover-bot-role">
            {ROLE_LABELS[bot.role] ?? bot.role}
          </span>
          <span className="chia-popover-bot-obj">{bot.objective}</span>
        </div>
      ))}
    </div>
  );
}

function resolvePopoverRationale(
  chiaActivity: ChiaActivityState,
  chiaStatus: ChiaStatusResponse | null
): string {
  if (chiaActivity.rationale) return chiaActivity.rationale;
  const topCand = chiaStatus?.decision.topCandidate;
  if (!topCand) return chiaActivity.workSummary;
  const matchesProject = !chiaActivity.targetProjectId || topCand.projectId === chiaActivity.targetProjectId;
  const matchesSession = !chiaActivity.targetSessionId || topCand.sessionId === chiaActivity.targetSessionId;
  return matchesProject && matchesSession && topCand.reason ? topCand.reason : chiaActivity.workSummary;
}

function ChiaPopoverLlmError(props: {
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  onClose: () => void;
  onOpenProviderLogin?: (() => void) | undefined;
  onRetryChiaEvaluate?: (() => void) | undefined;
}) {
  const err = resolveVisibleChiaLlmError(props.chiaActivity, props.chiaStatus);
  if (!err) return null;
  const modelSuffix = err.modelId ? ` / ${err.modelId}` : "";
  const errorTargetLabel = formatLlmErrorTargetLabel(err, props.chiaStatus);
  return (
    <div className="chia-llm-error-box" data-testid="chia-popover-llm-error">
      <div className="chia-llm-error-head">
        <span className="chia-llm-error-kind">{err.kindLabel || err.code}</span>
        {err.providerLabel && (
          <span className="chia-llm-error-provider">
            {err.providerLabel}
            {modelSuffix}
          </span>
        )}
      </div>
      {errorTargetLabel && (
        <div className="chia-llm-error-target" data-testid="chia-popover-llm-error-target">
          対象: {errorTargetLabel}
        </div>
      )}
      <div className="chia-llm-error-reason">{err.reason}</div>
      {err.recoveryAction && <div className="chia-llm-error-recovery">{err.recoveryAction}</div>}
      <div className="chia-llm-error-actions">
        {err.authRequired && props.onOpenProviderLogin && (
          <button
            type="button"
            style={{ outline: "none" }}
            className="chia-popover-action-btn is-primary"
            onClick={() => {
              props.onClose();
              props.onOpenProviderLogin?.();
            }}
          >
            認証設定を開く
          </button>
        )}
        {props.onRetryChiaEvaluate && (
          <button
            type="button"
            style={{ outline: "none" }}
            className="chia-popover-action-btn"
            onClick={() => props.onRetryChiaEvaluate?.()}
          >
            再評価
          </button>
        )}
      </div>
    </div>
  );
}

function ChiaPopoverActionsBar(props: {
  phase: ChiaActivityState["phase"];
  onClose: () => void;
  onToggleResidentPause: () => void;
  onOpenAttentionQueue: () => void;
  onOpenChiaWorkspace?: ((tab?: ChiaWorkspaceTab) => void) | undefined;
  onOpenChiaSettings?: (() => void) | undefined;
}) {
  const { phase, onClose, onToggleResidentPause, onOpenAttentionQueue, onOpenChiaWorkspace, onOpenChiaSettings } = props;
  return (
    <div className="chia-popover-actions">
      {onOpenChiaWorkspace && (
        <button
          type="button"
          style={{ outline: "none" }}
          className="chia-popover-action-btn is-primary"
          data-testid="chia-popover-open-workspace"
          onClick={() => {
            onClose();
            onOpenChiaWorkspace("chat");
          }}
        >
          Chia を開く
        </button>
      )}
      <button
        type="button"
        style={{ outline: "none" }}
        className="chia-popover-action-btn"
        onClick={onToggleResidentPause}
      >
        {phase === "paused" ? "再開" : "一時停止"}
      </button>
      {onOpenChiaSettings && (
        <button
          type="button"
          style={{ outline: "none" }}
          className="chia-popover-action-btn"
          data-testid="chia-popover-settings"
          onClick={() => {
            onClose();
            onOpenChiaSettings();
          }}
        >
          設定
        </button>
      )}
      <button
        type="button"
        style={{ outline: "none" }}
        className="chia-popover-action-btn"
        onClick={() => {
          onClose();
          onOpenAttentionQueue();
        }}
      >
        要対応
      </button>
    </div>
  );
}

function resolvePopoverNextAction(chiaActivity: ChiaActivityState): string | undefined {
  if (chiaActivity.phase === "paused") return "「再開」で巡回を再開します";
  if (chiaActivity.approvalWait) return "承認待ちの項目を確認してください";
  return undefined;
}

function ChiaPopoverHeader(props: {
  entity: WorkEntity;
  targetLabel: string;
  onClose: () => void;
}) {
  const { entity, targetLabel, onClose } = props;
  return (
    <div className="chia-popover-head">
      <div className="chia-popover-title-row">
        <WorkEntityKindIcon entity={entity} size={22} />
        <span className="chia-popover-title">{entity.title}</span>
        <WorkEntityStatusPill entity={entity} />
      </div>
      <div className="chia-popover-head-right">
        {targetLabel && (
          <span className="chia-popover-project" data-testid="chia-popover-target" title={targetLabel}>
            {targetLabel}
          </span>
        )}
        <button
          type="button"
          style={{ outline: "none" }}
          className="chia-popover-close-btn"
          data-testid="chia-popover-close"
          aria-label="閉じる"
          onClick={onClose}
        >
          <IconClose />
        </button>
      </div>
    </div>
  );
}

function ChiaPopoverHierarchy(props: {
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  targetLabel: string;
}) {
  const { chiaActivity, chiaStatus, targetLabel } = props;
  const firstBot = chiaActivity.activeBots[0];
  const hierarchy = formatHierarchicalStatus({
    sessionName: targetLabel || "全体監視",
    sessionStatusLabel: chiaActivity.label,
    stepName: firstBot?.role,
    stepStatusLabel: firstBot?.status,
    reason: resolvePopoverRationale(chiaActivity, chiaStatus),
    nextAction: resolvePopoverNextAction(chiaActivity),
  });
  return (
    <div className="chia-popover-rationale">
      <div className="status-hierarchy-block" data-testid="chia-status-hierarchy">
        <div className="status-hierarchy-session">{hierarchy.sessionLine}</div>
        {hierarchy.stepLine && <div className="status-hierarchy-step">{hierarchy.stepLine}</div>}
        {hierarchy.reasonLine && <div className="status-hierarchy-reason">{hierarchy.reasonLine}</div>}
        {hierarchy.nextActionLine && <div className="status-hierarchy-next">{hierarchy.nextActionLine}</div>}
      </div>
    </div>
  );
}

function ChiaPopoverBodyDetails(props: {
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  targetLabel: string;
}) {
  const { chiaActivity, chiaStatus, targetLabel } = props;
  const summary = chiaStatus?.runtimeSummary;

  return (
    <>
      <div className="chia-popover-metrics" data-testid="chia-popover-metrics">
        <span>最終巡回: {formatEpochShort(summary?.lastPatrolEpoch)}</span>
        <span>次回: {formatEpochShort(summary?.nextPatrolEpoch)}</span>
        <span>有効: {summary?.enabledProjectCount ?? 0}件</span>
      </div>

      {summary && summary.inactiveReasonLabels.length > 0 && (
        <div className="chia-popover-inactive" data-testid="chia-popover-inactive">
          {summary.inactiveReasonLabels[0]}
        </div>
      )}

      <ChiaPopoverHierarchy
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        targetLabel={targetLabel}
      />
    </>
  );
}

function ChiaPopoverContent(props: {
  entity: WorkEntity;
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  onClose: () => void;
  onToggleResidentPause: () => void;
  onOpenAttentionQueue: () => void;
  onOpenChiaWorkspace?: ((tab?: ChiaWorkspaceTab) => void) | undefined;
  onOpenChiaSettings?: (() => void) | undefined;
  onOpenProviderLogin?: (() => void) | undefined;
  onRetryChiaEvaluate?: (() => void) | undefined;
}) {
  const { chiaActivity, chiaStatus, onClose } = props;
  const targetLabel = formatChiaTargetLabel(chiaActivity);

  return (
    <div
      className="codex-inline-popover chia-resident-popover chia-popover"
      data-testid="chia-resident-popover"
      onClick={(e) => e.stopPropagation()}
    >
      <ChiaPopoverHeader
        entity={props.entity}
        targetLabel={targetLabel}
        onClose={onClose}
      />

      <ChiaPopoverBodyDetails
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        targetLabel={targetLabel}
      />

      <ChiaPopoverLlmError
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        onClose={onClose}
        onOpenProviderLogin={props.onOpenProviderLogin}
        onRetryChiaEvaluate={props.onRetryChiaEvaluate}
      />

      <ChiaPopoverBotList bots={chiaActivity.activeBots} />

      <ChiaPopoverActionsBar
        phase={chiaActivity.phase}
        onClose={onClose}
        onToggleResidentPause={props.onToggleResidentPause}
        onOpenAttentionQueue={props.onOpenAttentionQueue}
        onOpenChiaWorkspace={props.onOpenChiaWorkspace}
        onOpenChiaSettings={props.onOpenChiaSettings}
      />
    </div>
  );
}

/** サイドバー上部に固定する Chia の行。セッションの行と同じ `WorkEntityRow` で描く。 */
function ChiaPinnedRow(props: {
  entity: WorkEntity;
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  selected: boolean;
  open: boolean;
  onToggleOpen: () => void;
}) {
  const { entity, chiaActivity, chiaStatus, open, onToggleOpen } = props;
  const summary = chiaStatus?.runtimeSummary;
  const lastPatrol = summary?.lastPatrolEpoch ? ` · ${formatEpochShort(summary.lastPatrolEpoch)}` : "";
  const workText = entity.status.detail ?? chiaActivity.workSummary;

  return (
    <WorkEntityRow
      entity={entity}
      variant="pinned"
      selected={props.selected}
      icon={<WorkEntityKindIcon entity={entity} size={28} testId="chia-dock-avatar" />}
      detail={
        <>
          <span className="work-entity-row-status-label" data-testid="chia-dock-phase">
            {entity.status.label}
          </span>
          <span data-testid="chia-dock-work" title={workText}>
            {workText}
            {lastPatrol}
          </span>
        </>
      }
      triggerProps={{ "data-testid": "chia-resident-dock", "aria-expanded": open, onClick: onToggleOpen }}
    />
  );
}

export const ChiaResidentPresence = React.memo<ChiaResidentPresenceProps>((props) => {
  const { chiaStatus, chiaActivity } = props;
  const [open, setOpen] = useState(false);
  const entity = useChiaResidentEntity(chiaActivity, chiaStatus);

  const popover = open && (
    <>
      <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
      <ChiaPopoverContent
        entity={entity}
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        onClose={() => setOpen(false)}
        onToggleResidentPause={props.onToggleResidentPause}
        onOpenAttentionQueue={props.onOpenAttentionQueue}
        onOpenChiaWorkspace={props.onOpenChiaWorkspace}
        onOpenChiaSettings={props.onOpenChiaSettings}
        onOpenProviderLogin={props.onOpenProviderLogin}
        onRetryChiaEvaluate={props.onRetryChiaEvaluate}
      />
    </>
  );

  if (props.compactHeader) {
    const headerTargetLabel = formatChiaTargetLabel(chiaActivity);
    const headerTitle = headerTargetLabel
      ? `Chia (${chiaActivity.label} / ${headerTargetLabel}): ${chiaActivity.workSummary}`
      : `Chia (${chiaActivity.label}): ${chiaActivity.workSummary}`;
    return (
      <div className="chia-header-wrap">
        <button
          type="button"
          className="chia-header-pill"
          data-testid="chia-header-pill"
          aria-expanded={open}
          title={headerTitle}
          onClick={() => setOpen((v) => !v)}
        >
          <WorkEntityKindIcon entity={entity} size={20} testId="chia-header-avatar" />
          <span className="chia-header-pill-name">{entity.title}</span>
          <WorkEntityStatusPill entity={entity} />
          {chiaActivity.activeBotCount > 0 && (
            <span className="chia-header-bot-count">+{chiaActivity.activeBotCount}</span>
          )}
        </button>
        {popover}
      </div>
    );
  }

  return (
    <div className="chia-resident-dock-wrap" data-testid="chia-resident-dock-wrap">
      <ChiaPinnedRow
        entity={entity}
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        selected={Boolean(props.selected)}
        open={open}
        onToggleOpen={() => setOpen((v) => !v)}
      />
      {popover}
    </div>
  );
});
