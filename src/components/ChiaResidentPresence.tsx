import React, { useState } from "react";
import { formatHierarchicalStatus } from "../lib/statusHierarchy";
import {
  formatLlmErrorTargetLabel,
  type ChiaActiveBotSummary,
  type ChiaActivityState,
  type ChiaAppearanceConfig,
  type ChiaStatusResponse,
} from "../lib/chia";
import {
  ChiaAvatar,
  botTaskStatusToMood,
  chiaActivityPhaseToMood,
  deriveBotAvatarConfig,
  toBotRoleSafe,
} from "./ChiaAvatar";
import { formatEpochShort } from "./ChiaActivityPanel";
import type { ChiaWorkspaceTab } from "./ChiaWorkspace";
import { IconClose } from "./Icons";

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

function resolvePopoverLlmError(
  chiaActivity: ChiaActivityState,
  chiaStatus: ChiaStatusResponse | null
) {
  const pausedOrDisabled = chiaActivity.phase === "paused" || chiaActivity.phase === "disabled";
  return pausedOrDisabled ? undefined : (chiaActivity.llmError ?? chiaStatus?.llmError);
}

function joinProjectAndSession(
  projectLabel: string | undefined,
  sessionLabel: string | undefined
): string {
  if (projectLabel && sessionLabel) return `${projectLabel} / ${sessionLabel}`;
  return projectLabel ?? sessionLabel ?? "";
}

function formatChiaTargetLabel(chiaActivity: ChiaActivityState): string {
  const projectLabel = chiaActivity.targetProjectName ?? chiaActivity.targetProjectId;
  const sessionLabel = chiaActivity.targetTitle ?? chiaActivity.targetSessionId;
  return joinProjectAndSession(projectLabel, sessionLabel);
}

function ChiaPopoverLlmError(props: {
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  onClose: () => void;
  onOpenProviderLogin?: (() => void) | undefined;
  onRetryChiaEvaluate?: (() => void) | undefined;
}) {
  const err = resolvePopoverLlmError(props.chiaActivity, props.chiaStatus);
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
  appearance: ChiaAppearanceConfig | undefined;
  chiaActivity: ChiaActivityState;
  targetLabel: string;
  onClose: () => void;
}) {
  const { appearance, chiaActivity, targetLabel, onClose } = props;
  return (
    <div className="chia-popover-head">
      <div className="chia-popover-title-row">
        <ChiaAvatar config={appearance} mood={chiaActivityPhaseToMood(chiaActivity.phase)} size={22} />
        <span className="chia-popover-title">Chia</span>
        <span className={`chia-phase-pill chia-phase-pill--${chiaActivity.phase}`}>
          {chiaActivity.label}
        </span>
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
        appearance={chiaStatus?.appearance}
        chiaActivity={chiaActivity}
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

function ChiaDockCard(props: {
  appearance: ChiaAppearanceConfig | undefined;
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  open: boolean;
  onToggleOpen: () => void;
}) {
  const { appearance, chiaActivity, chiaStatus, open, onToggleOpen } = props;
  const mood = chiaActivityPhaseToMood(chiaActivity.phase);
  const targetLabel = formatChiaTargetLabel(chiaActivity);
  const summary = chiaStatus?.runtimeSummary;
  const lastPatrol = summary?.lastPatrolEpoch ? ` · ${formatEpochShort(summary.lastPatrolEpoch)}` : "";
  const workText = targetLabel ? `${targetLabel} · ${chiaActivity.workSummary}` : chiaActivity.workSummary;

  return (
    <button
      type="button"
      style={{ outline: "none" }}
      className={`chia-resident-dock chia-resident-dock--${chiaActivity.phase} is-compact`}
      data-testid="chia-resident-dock"
      aria-expanded={open}
      onClick={onToggleOpen}
    >
      <div className="chia-resident-hero is-compact">
        <ChiaAvatar config={appearance} mood={mood} size={28} testId="chia-dock-avatar" />
      </div>
      <div className="chia-resident-meta">
        <div className="chia-resident-head">
          <span className="chia-resident-name">Chia</span>
          <span className={`chia-phase-pill chia-phase-pill--${chiaActivity.phase}`} data-testid="chia-dock-phase">
            {chiaActivity.label}
          </span>
        </div>
        <div className="chia-resident-work" data-testid="chia-dock-work" title={workText}>
          {workText}{lastPatrol}
        </div>
      </div>
    </button>
  );
}

export const ChiaResidentPresence = React.memo<ChiaResidentPresenceProps>((props) => {
  const { chiaStatus, chiaActivity } = props;
  const [open, setOpen] = useState(false);

  const appearance = chiaStatus?.appearance;
  const mood = chiaActivityPhaseToMood(chiaActivity.phase);

  const popover = open && (
    <>
      <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
      <ChiaPopoverContent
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
          style={{ outline: "none" }}
          className={`chia-header-pill chia-header-pill--${chiaActivity.phase}`}
          data-testid="chia-header-pill"
          aria-expanded={open}
          title={headerTitle}
          onClick={() => setOpen((v) => !v)}
        >
          <ChiaAvatar config={appearance} mood={mood} size={20} testId="chia-header-avatar" />
          <span className="chia-header-pill-name">Chia</span>
          <span className={`chia-phase-pill chia-phase-pill--${chiaActivity.phase}`}>
            {chiaActivity.label}
          </span>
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
      <ChiaDockCard
        appearance={appearance}
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        open={open}
        onToggleOpen={() => setOpen((v) => !v)}
      />
      {popover}
    </div>
  );
});
