import React from "react";
import type {
  AgentKind,
  CenterMode,
  ComposerMenuKind,
  EpicGroup,
  EpicSubItem,
  ExecutionConfig,
  QuickStandaloneSession,
  ReasoningEffort,
  SettingsTabId,
} from "../types/kanban";
import { getEffortShortLabel, getModelSpecById } from "../lib/modelCatalog";
import {
  IconBolt,
  IconCheck,
  IconChevronDown,
  IconCodeSession,
  IconDiff,
  IconEpic,
  IconSettings,
} from "./Icons";
import type { DraftSessionConfigState } from "./ComposerEnvironmentStrip";
import type { ExecutionRoleTarget } from "./ModelEffortPopover";

export interface TargetEpicTriggerProps {
  centerMode: CenterMode;
  activeQuickSession: QuickStandaloneSession | null | undefined;
  epics: EpicGroup[];
  draftSessionConfig: DraftSessionConfigState;
  setDraftSessionConfig: React.Dispatch<React.SetStateAction<DraftSessionConfigState>>;
  composerMenuOpen: ComposerMenuKind;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
}

export const TargetEpicTrigger = React.memo<TargetEpicTriggerProps>((props) => {
  if (props.centerMode !== "new_session" || props.activeQuickSession) return null;
  const targetLabel = props.draftSessionConfig.targetEpicId
    ? props.epics.find((e) => e.id === props.draftSessionConfig.targetEpicId)?.name ?? "Epic"
    : "単発セッション";

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="codex-strip-trigger"
        onClick={() => props.setComposerMenuOpen((prev) => (prev === "target" ? null : "target"))}
        title="作成先（単発セッション または Epic配下）"
      >
        {props.draftSessionConfig.targetEpicId ? <IconEpic /> : <IconCodeSession />}
        <span>{targetLabel}</span>
        <IconChevronDown />
      </button>

      {props.composerMenuOpen === "target" && (
        <>
          <div className="popover-click-backdrop" onClick={() => props.setComposerMenuOpen(null)} />
          <div className="codex-inline-popover" onClick={(e) => e.stopPropagation()}>
            <div className="codex-popover-section-label">セッションの作成先</div>
            <button
              type="button"
              className={`codex-popover-option ${
                !props.draftSessionConfig.targetEpicId ? "active" : ""
              }`}
              onClick={() => {
                props.setDraftSessionConfig((prev) => ({ ...prev, targetEpicId: null }));
                props.setComposerMenuOpen(null);
              }}
            >
              <span>単発セッション</span>
              {!props.draftSessionConfig.targetEpicId && (
                <span className="codex-check"><IconCheck /></span>
              )}
            </button>
            {props.epics.map((ep) => (
              <button
                key={ep.id}
                type="button"
                className={`codex-popover-option ${
                  props.draftSessionConfig.targetEpicId === ep.id ? "active" : ""
                }`}
                onClick={() => {
                  props.setDraftSessionConfig((prev) => ({ ...prev, targetEpicId: ep.id }));
                  props.setComposerMenuOpen(null);
                }}
              >
                <span>
                  {ep.name} <span className="codex-popover-option-sub">({ep.items.length})</span>
                </span>
                {props.draftSessionConfig.targetEpicId === ep.id && (
                  <span className="codex-check"><IconCheck /></span>
                )}
              </button>
            ))}
          </div>
        </>
      )}
    </div>
  );
});

export interface ComposerRightActionBarProps {
  centerMode: CenterMode;
  activeEpic: EpicGroup | undefined;
  activeQuickSession: QuickStandaloneSession | null | undefined;
  focusedSubItem: EpicSubItem | null | undefined;
  healingTargetId: string | null;
  handleSelfHealPrOrItem: (params: {
    targetId: string;
    title: string;
    branch: string;
    originalWorker: AgentKind;
    hasConflict: boolean;
    ciFailed: boolean;
    epicId?: string | undefined;
  }) => void;
  handleOpenDiffModal: (title: string, branch: string, worktreePath: string) => void;
  setSettingsTab: React.Dispatch<React.SetStateAction<SettingsTabId>>;
  setIsSettingsOpen: React.Dispatch<React.SetStateAction<boolean>>;
}

export const ComposerRightActionBar = React.memo<ComposerRightActionBarProps>((props) => {
  const { focusedSubItem, activeQuickSession } = props;
  const healTarget =
    props.centerMode === "focus_card" &&
    focusedSubItem &&
    (focusedSubItem.health === "draft_ci_failed" || focusedSubItem.health === "draft_conflict")
      ? focusedSubItem
      : null;
  const canDiff =
    Boolean(activeQuickSession) || (props.centerMode === "focus_card" && Boolean(focusedSubItem));

  return (
    <div className="codex-top-strip-right">
      {healTarget && (
        <button
          type="button"
          className="codex-strip-trigger"
          style={{ color: "#fbbf24" }}
          onClick={() =>
            props.handleSelfHealPrOrItem({
              targetId: healTarget.id,
              title: healTarget.title,
              branch: healTarget.worktreeBranch,
              originalWorker: healTarget.assignedAgent,
              hasConflict: healTarget.health === "draft_conflict",
              ciFailed: healTarget.health === "draft_ci_failed",
              epicId: props.activeEpic?.id,
            })
          }
          title="異種エージェントでCI失敗・競合を自動修復 (Self-Healing PR)"
        >
          <IconBolt />
          <span>{props.healingTargetId === healTarget.id ? "修復中..." : "Self-Heal"}</span>
        </button>
      )}
      {canDiff && (
        <button
          type="button"
          className="codex-strip-trigger"
          onClick={() => {
            const target = activeQuickSession || focusedSubItem;
            if (target) {
              props.handleOpenDiffModal(target.title, target.worktreeBranch, target.worktreePath ?? "");
            }
          }}
          title="Unified Diffを確認"
        >
          <IconDiff />
          <span>Diff</span>
        </button>
      )}
      <button
        type="button"
        className="codex-strip-trigger"
        onClick={() => {
          props.setSettingsTab("general");
          props.setIsSettingsOpen(true);
        }}
        title="設定"
      >
        <IconSettings />
      </button>
    </div>
  );
});

export interface ComposerModelSelectorSlotProps {
  stateLoaded: boolean;
  orchestratorMode: boolean;
  executionConfig: ExecutionConfig;
  subagent: { agent: AgentKind; modelId: string; effort: ReasoningEffort };
  composerMenuOpen: ComposerMenuKind;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
  handleExecutionModeChange: (mode: ExecutionConfig["mode"]) => void;
  updateExecutionRoleSelection: (
    role: ExecutionRoleTarget,
    modelId?: string,
    effort?: ReasoningEffort
  ) => void;
  updateStandardSelection: (modelId: string, effort?: ReasoningEffort) => void;
  selectStandardModelFromComposer: (modelId: string, effort?: ReasoningEffort) => void;
  renderCodexModelEffortPopover: (opts: {
    currentModelId: string;
    currentEffort: ReasoningEffort;
    fallbackAgent: AgentKind;
    executionConfig?: ExecutionConfig | undefined;
    onChangeExecutionMode?: ((mode: ExecutionConfig["mode"]) => void) | undefined;
    onSelectExecutionRoleModel?: ((role: ExecutionRoleTarget, modelId: string) => void) | undefined;
    onSelectExecutionRoleEffort?: ((role: ExecutionRoleTarget, effort: ReasoningEffort) => void) | undefined;
    onSelectModel: (modelId: string, effort?: ReasoningEffort) => void;
    onSelectEffort: (effort: ReasoningEffort) => void;
    onClose: () => void;
  }) => React.ReactNode;
}

export const ComposerModelSelectorSlot = React.memo<ComposerModelSelectorSlotProps>((props) => {
  const stdSpec = getModelSpecById(
    props.executionConfig.standard.modelId,
    props.executionConfig.standard.agent
  );
  const stdEff = getEffortShortLabel(
    props.executionConfig.standard.effort,
    stdSpec.id,
    stdSpec.agent
  );
  const planSpec = getModelSpecById(
    props.executionConfig.orchestrator.planner.modelId,
    props.executionConfig.orchestrator.planner.agent
  );
  const planEff = getEffortShortLabel(
    props.executionConfig.orchestrator.planner.effort,
    planSpec.id,
    planSpec.agent
  );
  const subSpec = getModelSpecById(props.subagent.modelId, props.subagent.agent);
  const subEff = getEffortShortLabel(props.subagent.effort, subSpec.id, subSpec.agent);
  const isOpen = props.composerMenuOpen === "model";

  const triggerFullTitle = props.orchestratorMode
    ? `計画: ${planSpec.label} (${planEff}) / 実行: ${subSpec.label} (${subEff})`
    : `${stdSpec.label} (${stdEff})`;

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        data-testid="composer-model-trigger"
        className={`codex-model-trigger${isOpen ? " open-pill" : ""}${
          props.orchestratorMode ? " is-orchestrator" : ""
        }`}
        onClick={() => props.setComposerMenuOpen((prev) => (prev === "model" ? null : "model"))}
        title={`実行モード・モデル・推論強度を切り替え（現在: ${triggerFullTitle}）`}
        aria-label={`実行設定とモデルを選択（現在: ${triggerFullTitle}）`}
        aria-expanded={isOpen}
        disabled={!props.stateLoaded}
      >
        {props.orchestratorMode ? (
          <span className="codex-trigger-model-badge" data-testid="composer-model-trigger-label">
            <svg
              className="codex-trigger-orch-icon"
              width="14"
              height="14"
              viewBox="0 0 20 20"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <circle cx="10" cy="4.5" r="2.2" />
              <circle cx="4.5" cy="15" r="2.2" />
              <circle cx="15.5" cy="15" r="2.2" />
              <path d="M8.8 6.4 5.7 13.1M11.2 6.4l3.1 6.7M6.7 15h6.6" />
            </svg>
            <span className="codex-trigger-model-name">
              計画 {planSpec.label} {planEff}
            </span>
            <span className="codex-trigger-orch-sep">/</span>
            <span className="codex-trigger-effort-name">
              実行 {subSpec.label} {subEff}
            </span>
          </span>
        ) : (
          <span className="codex-trigger-model-badge" data-testid="composer-model-trigger-label">
            <span className="codex-trigger-model-name">{stdSpec.label}</span>
            <span className="codex-trigger-effort-name">{stdEff}</span>
          </span>
        )}
        <IconChevronDown />
      </button>

      {isOpen &&
        props.renderCodexModelEffortPopover({
          currentModelId: props.executionConfig.standard.modelId,
          currentEffort: props.executionConfig.standard.effort,
          fallbackAgent: props.executionConfig.standard.agent,
          executionConfig: props.executionConfig,
          onChangeExecutionMode: props.handleExecutionModeChange,
          onSelectExecutionRoleModel: (role, modelId) =>
            props.updateExecutionRoleSelection(role, modelId),
          onSelectExecutionRoleEffort: (role, effort) =>
            props.updateExecutionRoleSelection(role, undefined, effort),
          onSelectModel: (modelId, effort) =>
            props.selectStandardModelFromComposer(modelId, effort),
          onSelectEffort: (eff) =>
            props.updateStandardSelection(props.executionConfig.standard.modelId, eff),
          onClose: () => props.setComposerMenuOpen(null),
        })}
    </div>
  );
});
