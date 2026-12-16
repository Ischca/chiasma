import React, { useState } from "react";
import { isImeComposingEvent } from "../lib/ime";
import type {
  ChiaActiveBotSummary,
  ChiaActivityState,
  ChiaAppearanceConfig,
  ChiaLlmErrorInfo,
  ChiaStatusResponse,
} from "../lib/chia";
import {
  ChiaAvatar,
  botTaskStatusToMood,
  chiaActivityPhaseToMood,
  deriveBotAvatarConfig,
  toBotRoleSafe,
} from "./ChiaAvatar";
import { IconClose } from "./Icons";

export interface ChiaResidentPresenceProps {
  chiaStatus: ChiaStatusResponse | null;
  chiaActivity: ChiaActivityState;
  canDelegateToChia: boolean;
  onDelegateToChia: (objective: string) => Promise<boolean>;
  onToggleResidentPause: () => void;
  onOpenAttentionQueue: () => void;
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

function ChiaPopoverRequestForm(props: {
  canDelegateToChia: boolean;
  draft: string;
  setDraft: React.Dispatch<React.SetStateAction<string>>;
  submitting: boolean;
  onSubmit: () => void;
}) {
  const { canDelegateToChia, draft, setDraft, submitting, onSubmit } = props;
  const disabled = !canDelegateToChia || submitting;
  return (
    <div className="chia-popover-input-row">
      <input
        type="text"
        className="chia-popover-input"
        data-testid="chia-dock-request-input"
        placeholder={canDelegateToChia ? "Chia に依頼する" : "常駐有効時に依頼可能"}
        value={draft}
        disabled={disabled}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Enter") {
            e.preventDefault();
            onSubmit();
          }
        }}
      />
      <button
        type="button"
        className="chia-popover-submit"
        data-testid="chia-dock-request-submit"
        disabled={disabled || !draft.trim()}
        onClick={onSubmit}
      >
        {submitting ? "送信中" : "依頼"}
      </button>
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

function formatLlmErrorTargetLabel(
  err: ChiaLlmErrorInfo,
  chiaActivity: ChiaActivityState
): string {
  const fallbackFromActivity = Boolean(chiaActivity.llmError);
  const projectLabel =
    err.targetProjectName ??
    err.targetProjectId ??
    (fallbackFromActivity
      ? chiaActivity.targetProjectName ?? chiaActivity.targetProjectId
      : undefined);
  const sessionLabel =
    err.targetTitle ??
    err.targetSessionId ??
    (fallbackFromActivity
      ? chiaActivity.targetTitle ?? chiaActivity.targetSessionId
      : undefined);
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
  const errorTargetLabel = formatLlmErrorTargetLabel(err, props.chiaActivity);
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
        <div
          className="chia-llm-error-target"
          data-testid="chia-popover-llm-error-target"
          title={errorTargetLabel}
        >
          対象: {errorTargetLabel}
        </div>
      )}
      <div className="chia-llm-error-reason">{err.reason}</div>
      {err.recoveryAction && (
        <div className="chia-llm-error-recovery">復旧手段: {err.recoveryAction}</div>
      )}
      <div className="chia-llm-error-actions">
        {err.authRequired && props.onOpenProviderLogin && (
          <button
            type="button"
            className="chia-popover-action-btn is-primary"
            style={{ outline: "none" }}
            data-testid="chia-popover-open-login"
            onClick={() => {
              props.onClose();
              props.onOpenProviderLogin?.();
            }}
          >
            アカウント別ログインを開く
          </button>
        )}
        {props.onRetryChiaEvaluate && (
          <button
            type="button"
            className="chia-popover-action-btn"
            style={{ outline: "none" }}
            data-testid="chia-popover-retry-eval"
            onClick={() => {
              props.onRetryChiaEvaluate?.();
            }}
          >
            再試行
          </button>
        )}
      </div>
    </div>
  );
}

function ChiaPopoverContent(props: {
  chiaActivity: ChiaActivityState;
  chiaStatus: ChiaStatusResponse | null;
  canDelegateToChia: boolean;
  draft: string;
  setDraft: React.Dispatch<React.SetStateAction<string>>;
  submitting: boolean;
  onSubmit: () => void;
  onClose: () => void;
  onToggleResidentPause: () => void;
  onOpenAttentionQueue: () => void;
  onOpenChiaSettings?: (() => void) | undefined;
  onOpenProviderLogin?: (() => void) | undefined;
  onRetryChiaEvaluate?: (() => void) | undefined;
}) {
  const {
    chiaActivity,
    chiaStatus,
    onClose,
    onToggleResidentPause,
    onOpenAttentionQueue,
    onOpenChiaSettings,
  } = props;
  const rationale = resolvePopoverRationale(chiaActivity, chiaStatus);

  return (
    <div
      className="codex-inline-popover chia-resident-popover"
      data-testid="chia-resident-popover"
      role="dialog"
      aria-label="Chia ステータスと依頼"
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (isImeComposingEvent(e)) return;
        if (e.key === "Escape") {
          e.preventDefault();
          onClose();
        }
      }}
    >
      <div className="chia-popover-head">
        <span className={`chia-phase-pill chia-phase-pill--${chiaActivity.phase}`}>
          {chiaActivity.label}
        </span>
        <div className="chia-popover-head-right">
          {formatChiaTargetLabel(chiaActivity) && (
            <span
              className="chia-popover-project"
              data-testid="chia-popover-target"
              title={formatChiaTargetLabel(chiaActivity)}
            >
              {formatChiaTargetLabel(chiaActivity)}
            </span>
          )}
          <button
            type="button"
            className="chia-popover-close-btn"
            data-testid="chia-popover-close"
            aria-label="閉じる"
            onClick={onClose}
          >
            <IconClose />
          </button>
        </div>
      </div>
      <div className="chia-popover-rationale">{rationale}</div>
      <ChiaPopoverLlmError
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        onClose={onClose}
        onOpenProviderLogin={props.onOpenProviderLogin}
        onRetryChiaEvaluate={props.onRetryChiaEvaluate}
      />
      {chiaActivity.approvalWait && (chiaActivity.llmError || chiaStatus?.llmError) && (
        <div className="chia-popover-outcome" data-testid="chia-popover-approval-wait">
          承認待ち: {chiaActivity.approvalWait.projectName ?? chiaActivity.approvalWait.projectId} /{" "}
          {chiaActivity.approvalWait.title || chiaActivity.approvalWait.sessionId}
        </div>
      )}
      <ChiaPopoverBotList bots={chiaActivity.activeBots} />
      {chiaActivity.latestOutcome && (
        <div className="chia-popover-outcome">
          直近成果: {chiaActivity.latestOutcome.summary}
        </div>
      )}
      <ChiaPopoverRequestForm
        canDelegateToChia={props.canDelegateToChia}
        draft={props.draft}
        setDraft={props.setDraft}
        submitting={props.submitting}
        onSubmit={props.onSubmit}
      />
      <div className="chia-popover-actions">
        <button type="button" className="chia-popover-action-btn" onClick={onToggleResidentPause}>
          {chiaActivity.phase === "paused" ? "再開" : "一時停止"}
        </button>
        {onOpenChiaSettings && (
          <button
            type="button"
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
          className="chia-popover-action-btn"
          onClick={() => {
            onClose();
            onOpenAttentionQueue();
          }}
        >
          要対応を開く
        </button>
      </div>
    </div>
  );
}

function ChiaDockCard(props: {
  appearance: ChiaAppearanceConfig | undefined;
  chiaActivity: ChiaActivityState;
  open: boolean;
  onToggleOpen: () => void;
}) {
  const { appearance, chiaActivity, open, onToggleOpen } = props;
  const mood = chiaActivityPhaseToMood(chiaActivity.phase);
  return (
    <button
      type="button"
      className={`chia-resident-dock chia-resident-dock--${chiaActivity.phase}`}
      data-testid="chia-resident-dock"
      aria-expanded={open}
      onClick={onToggleOpen}
    >
      <div className="chia-resident-hero">
        <ChiaAvatar config={appearance} mood={mood} size={76} testId="chia-dock-avatar" />
      </div>
      <div className="chia-resident-meta">
        <div className="chia-resident-head">
          <span className="chia-resident-name">Chia</span>
          <span
            className={`chia-phase-pill chia-phase-pill--${chiaActivity.phase}`}
            data-testid="chia-dock-phase"
          >
            {chiaActivity.label}
          </span>
        </div>
        {formatChiaTargetLabel(chiaActivity) && (
          <div
            className="chia-resident-target"
            data-testid="chia-dock-target"
            title={formatChiaTargetLabel(chiaActivity)}
          >
            {formatChiaTargetLabel(chiaActivity)}
          </div>
        )}
        <div className="chia-resident-work" data-testid="chia-dock-work" title={chiaActivity.workSummary}>
          {chiaActivity.workSummary}
        </div>
        {chiaActivity.activeBots.length > 0 && (
          <div className="chia-resident-bots" data-testid="chia-dock-bots">
            {chiaActivity.activeBots.slice(0, 4).map((bot) => (
              <span
                key={bot.id}
                className="chia-resident-bot-chip"
                title={`${ROLE_LABELS[bot.role] ?? bot.role}: ${bot.objective}`}
              >
                <ChiaAvatar
                  config={deriveBotAvatarConfig(toBotRoleSafe(bot.role))}
                  mood={botTaskStatusToMood(bot.status)}
                  size={18}
                />
              </span>
            ))}
            {chiaActivity.activeBots.length > 4 && (
              <span className="chia-resident-bot-more">
                +{chiaActivity.activeBots.length - 4}
              </span>
            )}
          </div>
        )}
        {chiaActivity.latestOutcome && (
          <div
            className="chia-resident-outcome"
            data-testid="chia-dock-outcome"
            title={chiaActivity.latestOutcome.summary}
          >
            直近: {chiaActivity.latestOutcome.summary}
          </div>
        )}
      </div>
    </button>
  );
}

export const ChiaResidentPresence = React.memo<ChiaResidentPresenceProps>((props) => {
  const { chiaStatus, chiaActivity, canDelegateToChia, onDelegateToChia } = props;
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const appearance = chiaStatus?.appearance;
  const mood = chiaActivityPhaseToMood(chiaActivity.phase);

  const handleSubmit = () => {
    const text = draft.trim();
    if (!text || submitting || !canDelegateToChia) return;
    setSubmitting(true);
    void onDelegateToChia(text).then((ok) => {
      setSubmitting(false);
      if (ok) {
        setDraft("");
        setOpen(false);
      }
    });
  };

  const popover = open && (
    <>
      <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
      <ChiaPopoverContent
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        canDelegateToChia={canDelegateToChia}
        draft={draft}
        setDraft={setDraft}
        submitting={submitting}
        onSubmit={handleSubmit}
        onClose={() => setOpen(false)}
        onToggleResidentPause={props.onToggleResidentPause}
        onOpenAttentionQueue={props.onOpenAttentionQueue}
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
        open={open}
        onToggleOpen={() => setOpen((v) => !v)}
      />
      {popover}
    </div>
  );
});
