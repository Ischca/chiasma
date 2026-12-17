import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  DEFAULT_CHIA_APPEARANCE,
  type ChiaAccessory,
  type ChiaAppearanceConfig,
  type ChiaBaseShape,
  type ChiaBgColor,
  type ChiaKarteResponse,
  type ChiaOutfit,
} from "../lib/chia";
import {
  UNIFIED_MODEL_CATALOG,
  boundEffortForShortTurn,
  getEffortShortLabel,
  getModelSpecById,
  normalizeEffortForSpec,
} from "../lib/modelCatalog";
import type { ResidentPermission, ResidentStatusResponse } from "../lib/residentAgent";
import type { AgentKind, ReasoningEffort } from "../types/kanban";
import { ChiaAvatar } from "./ChiaAvatar";
import { ChiaKarteSection, type CorrectChiaKarteHandler } from "./ChiaKarteSection";

export interface ChiaProjectSettingItem {
  id: string;
  name: string;
  archived?: boolean | undefined;
  residentAgent?:
    | {
        enabled: boolean;
        permission: ResidentPermission;
        autoWorktreeReclaim?: boolean | undefined;
      }
    | undefined;
}

export interface SettingsChiaTabProps {
  chiaModelMode: "follow_conductor" | "custom";
  setChiaModelMode: React.Dispatch<React.SetStateAction<"follow_conductor" | "custom">>;
  chiaAgent: AgentKind;
  setChiaAgent: React.Dispatch<React.SetStateAction<AgentKind>>;
  chiaModelId: string;
  setChiaModelId: React.Dispatch<React.SetStateAction<string>>;
  chiaEffort: ReasoningEffort;
  setChiaEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
  defaultConductorAgent: AgentKind;
  defaultConductorModelId: string;
  defaultConductorEffort: ReasoningEffort;
  chiaKarte?: ChiaKarteResponse | null | undefined;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  onCorrectChiaKarteEntry?: CorrectChiaKarteHandler | undefined;
  onDeleteChiaKarteEntry?: ((id: string) => void) | undefined;
  chiaAppearance?: ChiaAppearanceConfig | undefined;
  globalSettingsSaveState?: ChiaAutosaveState | undefined;
  onUpdateChiaAppearance?:
    | ((patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => Promise<boolean>)
    | undefined;
  projects?: readonly ChiaProjectSettingItem[] | undefined;
  residentStatus?: ResidentStatusResponse | null | undefined;
  residentPaused?: boolean | undefined;
  onToggleResidentPause?: (() => void) | undefined;
  onUpdateProjectResident?:
    | ((
        projectId: string,
        residentAgent: { enabled: boolean; permission: ResidentPermission }
      ) => Promise<boolean>)
    | undefined;
}

const CHIA_PROVIDER_LABELS: Record<AgentKind, string> = {
  claude_code: "Claude Code",
  codex: "OpenAI Codex",
  antigravity: "Antigravity",
};

const BASE_OPTIONS: ChiaBaseShape[] = ["prism", "sprout", "cloud", "star"];
const BG_OPTIONS: ChiaBgColor[] = ["indigo", "mint", "peach", "sky", "lavender", "amber"];
const OUTFIT_OPTIONS: ChiaOutfit[] = ["collar", "hoodie", "cape", "vest", "scarf"];
const ACCESSORY_OPTIONS: ChiaAccessory[] = [
  "antenna",
  "glasses",
  "headphones",
  "beret",
  "magnifier",
  "wrench",
  "clipboard",
  "crown",
  "none",
];

const PERMISSION_OPTIONS: readonly { id: ResidentPermission; label: string }[] = [
  { id: "observe", label: "監視のみ" },
  { id: "auto_resume", label: "自動再開" },
  { id: "auto_fix", label: "CI・レビュー自動修正" },
];

function cycleOption<T>(list: readonly T[], current: T): T {
  const idx = list.indexOf(current);
  return list[(idx + 1) % list.length] ?? current;
}

function ChiaCustomModelPicker(props: {
  chiaAgent: AgentKind;
  chiaModelId: string;
  chiaEffort: ReasoningEffort;
  setChiaAgent: React.Dispatch<React.SetStateAction<AgentKind>>;
  setChiaModelId: React.Dispatch<React.SetStateAction<string>>;
  setChiaEffort: React.Dispatch<React.SetStateAction<ReasoningEffort>>;
}) {
  const {
    chiaAgent,
    chiaModelId,
    chiaEffort,
    setChiaAgent,
    setChiaModelId,
    setChiaEffort,
  } = props;
  const customSpec = getModelSpecById(chiaModelId, chiaAgent);

  return (
    <div className="settings-role-model-block">
      <div className="settings-role-controls-row">
        <div className="settings-agent-pill-group">
          {UNIFIED_MODEL_CATALOG.map((m) => (
            <button
              key={m.id}
              type="button"
              data-testid={`chia-custom-model-${m.id}`}
              className={`settings-agent-pill-btn ${chiaModelId === m.id ? "active" : ""}`}
              style={{ outline: "none" }}
              onClick={() => {
                const nextEff = m.supportedEfforts.includes(chiaEffort)
                  ? chiaEffort
                  : m.defaultEffort;
                setChiaModelId(m.id);
                setChiaAgent(m.agent);
                setChiaEffort(nextEff);
              }}
            >
              <span>{m.label}</span>
            </button>
          ))}
        </div>
      </div>
      <div className="settings-role-controls-row">
        <div className="unified-effort-seg">
          {customSpec.effortOptions.map((eff) => (
            <button
              key={eff.id}
              type="button"
              data-testid={`chia-custom-effort-${eff.id}`}
              className={`unified-effort-seg-btn ${chiaEffort === eff.id ? "active" : ""}`}
              style={{ outline: "none" }}
              onClick={() => setChiaEffort(eff.id)}
            >
              <span className="unified-effort-seg-main">{eff.label}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

function ChiaModelCard(props: SettingsChiaTabProps) {
  const {
    chiaModelMode,
    setChiaModelMode,
    chiaAgent,
    setChiaAgent,
    chiaModelId,
    setChiaModelId,
    chiaEffort,
    setChiaEffort,
    defaultConductorAgent,
    defaultConductorModelId,
    defaultConductorEffort,
  } = props;

  const isFollow = chiaModelMode === "follow_conductor";
  const rawAgent = isFollow ? defaultConductorAgent : chiaAgent;
  const rawModelId = isFollow ? defaultConductorModelId : chiaModelId;
  const rawEffort = isFollow ? defaultConductorEffort : chiaEffort;
  const effectiveSpec = getModelSpecById(rawModelId, rawAgent);
  const effectiveAgent = effectiveSpec.agent;
  const configuredEffort = normalizeEffortForSpec(effectiveSpec, rawEffort);
  const effectiveEffort = boundEffortForShortTurn(configuredEffort, false);
  const isShortTurnBounded = effectiveEffort !== configuredEffort;
  const effectiveEffortLabel = getEffortShortLabel(
    effectiveEffort,
    effectiveSpec.id,
    effectiveAgent
  );
  const configuredEffortLabel = getEffortShortLabel(
    configuredEffort,
    effectiveSpec.id,
    effectiveAgent
  );
  const providerLabel = CHIA_PROVIDER_LABELS[effectiveAgent];

  return (
    <div className="settings-card">
      <div className="settings-role-model-header">
        <div>
          <div className="settings-row-label">使用モデル（全プロジェクト共通）</div>
          <div className="settings-row-desc">
            既定では「統括 (Conductor)」設定を動的に継承します。必要な場合のみ個別指定できます。
          </div>
          {isShortTurnBounded && (
            <div
              className="settings-row-desc"
              data-testid="chia-short-turn-effort-note"
            >
              ※ {effectiveSpec.label} の {configuredEffortLabel} 指定時、Chia の短時間推論では実効{" "}
              {effectiveEffortLabel}（{effectiveEffort}）で実行されます。
            </div>
          )}
        </div>
        <span
          className="settings-role-model-badge"
          data-testid="chia-effective-model-summary"
          data-agent={effectiveAgent}
          data-model={effectiveSpec.id}
          data-effort={effectiveEffort}
          data-configured-effort={configuredEffort}
        >
          現在: プロバイダー {providerLabel} / モデル {effectiveSpec.label} / 推論{" "}
          {effectiveEffortLabel}
          {isShortTurnBounded ? `（指定: ${configuredEffortLabel}）` : ""}
        </span>
      </div>

      <div className="settings-role-controls-row">
        <div className="settings-agent-pill-group">
          <button
            type="button"
            data-testid="chia-model-mode-follow"
            className={`settings-agent-pill-btn ${isFollow ? "active" : ""}`}
            style={{ outline: "none" }}
            onClick={() => {
              setChiaModelMode("follow_conductor");
              setChiaAgent(defaultConductorAgent);
              setChiaModelId(defaultConductorModelId);
              setChiaEffort(defaultConductorEffort);
            }}
          >
            統括モデルに合わせる
          </button>
          <button
            type="button"
            data-testid="chia-model-mode-custom"
            className={`settings-agent-pill-btn ${!isFollow ? "active" : ""}`}
            style={{ outline: "none" }}
            onClick={() => setChiaModelMode("custom")}
          >
            個別に指定する
          </button>
        </div>
        {!isFollow && (
          <button
            type="button"
            data-testid="chia-model-reset"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={() => {
              setChiaModelMode("follow_conductor");
              setChiaAgent(defaultConductorAgent);
              setChiaModelId(defaultConductorModelId);
              setChiaEffort(defaultConductorEffort);
            }}
          >
            統括設定に戻す
          </button>
        )}
      </div>

      {!isFollow && (
        <ChiaCustomModelPicker
          chiaAgent={chiaAgent}
          chiaModelId={chiaModelId}
          chiaEffort={chiaEffort}
          setChiaAgent={setChiaAgent}
          setChiaModelId={setChiaModelId}
          setChiaEffort={setChiaEffort}
        />
      )}
    </div>
  );
}

function ChiaAppearanceCard(props: {
  appearance: ChiaAppearanceConfig;
  paused: boolean;
  onUpdate?: ((patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => void) | undefined;
}) {
  const { appearance, paused, onUpdate } = props;
  return (
    <div className="settings-card" data-testid="chia-appearance-section">
      <div className="settings-row">
        <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
          <ChiaAvatar
            config={appearance}
            mood={paused ? "paused" : "idle"}
            size={44}
            testId="chia-preview-avatar"
          />
          <div>
            <div className="settings-row-label">外見・着せ替え（全プロジェクト共通）</div>
            <div className="settings-row-desc">
              ベース・配色・衣装・小物を組み合わせて Chia の見た目を調整できます。
            </div>
          </div>
        </div>
        {onUpdate && (
          <button
            type="button"
            data-testid="chia-appearance-reset"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={() => onUpdate({ reset: true })}
          >
            外見を初期化
          </button>
        )}
      </div>

      {onUpdate && (
        <div className="project-hub-appearance-controls">
          <button
            type="button"
            data-testid="chia-appearance-base"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={() => onUpdate({ baseShape: cycleOption(BASE_OPTIONS, appearance.baseShape) })}
          >
            ベース: {appearance.baseShape}
          </button>
          <button
            type="button"
            data-testid="chia-appearance-bg"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={() => onUpdate({ bgColor: cycleOption(BG_OPTIONS, appearance.bgColor) })}
          >
            配色: {appearance.bgColor}
          </button>
          <button
            type="button"
            data-testid="chia-appearance-outfit"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={() => onUpdate({ outfit: cycleOption(OUTFIT_OPTIONS, appearance.outfit) })}
          >
            衣装: {appearance.outfit}
          </button>
          <button
            type="button"
            data-testid="chia-appearance-accessory"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={() =>
              onUpdate({ accessory: cycleOption(ACCESSORY_OPTIONS, appearance.accessory) })
            }
          >
            小物: {appearance.accessory}
          </button>
        </div>
      )}
    </div>
  );
}

const DEFAULT_RESIDENT_CFG: { enabled: boolean; permission: ResidentPermission } = {
  enabled: false,
  permission: "observe",
};

function ChiaProjectResidentRow(props: {
  proj: ChiaProjectSettingItem;
  statusText: string;
  onUpdateProjectResident?:
    | ((
        projectId: string,
        residentAgent: { enabled: boolean; permission: ResidentPermission }
      ) => Promise<void> | void)
    | undefined;
}) {
  const { proj, statusText, onUpdateProjectResident } = props;
  const cfg = proj.residentAgent ?? DEFAULT_RESIDENT_CFG;

  return (
    <div
      className="settings-row"
      data-testid={`settings-chia-project-row-${proj.id}`}
      style={{ alignItems: "flex-start", gap: "12px", flexWrap: "wrap" }}
    >
      <div style={{ minWidth: "160px", flex: "1 1 180px" }}>
        <div className="settings-row-label">{proj.name}</div>
        <div className="settings-row-desc">{statusText}</div>
      </div>
      <div style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}>
        <button
          type="button"
          data-testid={`settings-chia-project-toggle-${proj.id}`}
          className={`project-hub-ghost-btn ${cfg.enabled ? "active" : ""}`}
          style={{ outline: "none" }}
          onClick={() =>
            void onUpdateProjectResident?.(proj.id, {
              enabled: !cfg.enabled,
              permission: cfg.permission,
            })
          }
        >
          {cfg.enabled ? "常駐: 有効" : "常駐: 無効"}
        </button>
        {cfg.enabled && (
          <div className="settings-agent-pill-group">
            {PERMISSION_OPTIONS.map((opt) => (
              <button
                key={opt.id}
                type="button"
                data-testid={`settings-chia-project-perm-${proj.id}-${opt.id}`}
                className={`settings-agent-pill-btn ${cfg.permission === opt.id ? "active" : ""}`}
                style={{ outline: "none" }}
                onClick={() =>
                  void onUpdateProjectResident?.(proj.id, {
                    enabled: true,
                    permission: opt.id,
                  })
                }
              >
                {opt.label}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function ChiaProjectsResidentCard(props: {
  projects: readonly ChiaProjectSettingItem[];
  residentStatus?: ResidentStatusResponse | null | undefined;
  residentPaused?: boolean | undefined;
  onUpdateProjectResident?:
    | ((
        projectId: string,
        residentAgent: { enabled: boolean; permission: ResidentPermission }
      ) => Promise<void> | void)
    | undefined;
}) {
  const { projects, residentStatus, residentPaused, onUpdateProjectResident } = props;
  const activeProjects = projects.filter((p) => !p.archived);

  return (
    <div className="settings-card" data-testid="settings-chia-projects-section">
      <div className="settings-role-model-header">
        <div>
          <div className="settings-row-label">プロジェクト別の常駐監視設定</div>
          <div className="settings-row-desc">
            常駐監視の有効化と権限範囲のみプロジェクト別に適用されます。
          </div>
        </div>
      </div>

      {activeProjects.length === 0 ? (
        <div className="settings-row-desc">登録済みのプロジェクトはありません。</div>
      ) : (
        activeProjects.map((proj) => {
          const cfg = proj.residentAgent ?? DEFAULT_RESIDENT_CFG;
          const status = residentStatus?.projects.find((s) => s.projectId === proj.id);
          const statusText = !cfg.enabled
            ? "無効"
            : residentPaused
              ? "全体一時停止中"
              : status?.lastActionSummary ||
                (status?.watchedPrCount
                  ? `PR ${status.watchedPrCount}件監視中`
                  : "監視待機中");
          return (
            <ChiaProjectResidentRow
              key={proj.id}
              proj={proj}
              statusText={statusText}
              onUpdateProjectResident={onUpdateProjectResident}
            />
          );
        })
      )}
    </div>
  );
}

export type ChiaAutosaveState = "idle" | "saving" | "saved" | "error";
type AutosaveState = ChiaAutosaveState;

function mergeAutosaveStates(a: AutosaveState, b: AutosaveState): AutosaveState {
  if (a === "error" || b === "error") return "error";
  if (a === "saving" || b === "saving") return "saving";
  if (a === "saved" || b === "saved") return "saved";
  return "idle";
}

function getAutosaveText(state: AutosaveState, idleLabel: string): string {
  if (state === "saving") return "自動保存中...";
  if (state === "saved") return "自動保存しました";
  if (state === "error") return "自動保存に失敗しました";
  return idleLabel;
}

export const SettingsChiaTab = React.memo<SettingsChiaTabProps>((props) => {
  const [appearanceSaveState, setAppearanceSaveState] = useState<AutosaveState>("idle");
  const [projectSaveState, setProjectSaveState] = useState<AutosaveState>("idle");
  const appearanceTimerRef = useRef<number | null>(null);
  const projectTimerRef = useRef<number | null>(null);
  const appearanceSeqRef = useRef<number>(0);
  const projectSeqRef = useRef<number>(0);

  useEffect(() => {
    return () => {
      if (appearanceTimerRef.current !== null) window.clearTimeout(appearanceTimerRef.current);
      if (projectTimerRef.current !== null) window.clearTimeout(projectTimerRef.current);
    };
  }, []);

  const globalSaveState = mergeAutosaveStates(
    props.globalSettingsSaveState ?? "idle",
    appearanceSaveState
  );

  const handleUpdateAppearance = useCallback(
    async (patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => {
      if (!props.onUpdateChiaAppearance) return;
      const seq = ++appearanceSeqRef.current;
      if (appearanceTimerRef.current !== null) {
        window.clearTimeout(appearanceTimerRef.current);
        appearanceTimerRef.current = null;
      }
      setAppearanceSaveState("saving");
      try {
        const ok = await props.onUpdateChiaAppearance(patch);
        if (appearanceSeqRef.current !== seq) return;
        if (!ok) {
          setAppearanceSaveState("error");
          return;
        }
        setAppearanceSaveState("saved");
        appearanceTimerRef.current = window.setTimeout(() => {
          if (appearanceSeqRef.current === seq) {
            setAppearanceSaveState("idle");
          }
        }, 2400);
      } catch {
        if (appearanceSeqRef.current === seq) {
          setAppearanceSaveState("error");
        }
      }
    },
    [props]
  );

  const handleUpdateProjectResident = useCallback(
    async (projectId: string, residentAgent: { enabled: boolean; permission: ResidentPermission }) => {
      if (!props.onUpdateProjectResident) return;
      const seq = ++projectSeqRef.current;
      if (projectTimerRef.current !== null) {
        window.clearTimeout(projectTimerRef.current);
        projectTimerRef.current = null;
      }
      setProjectSaveState("saving");
      try {
        const ok = await props.onUpdateProjectResident(projectId, residentAgent);
        if (projectSeqRef.current !== seq) return;
        if (!ok) {
          setProjectSaveState("error");
          return;
        }
        setProjectSaveState("saved");
        projectTimerRef.current = window.setTimeout(() => {
          if (projectSeqRef.current === seq) {
            setProjectSaveState("idle");
          }
        }, 2400);
      } catch {
        if (projectSeqRef.current === seq) {
          setProjectSaveState("error");
        }
      }
    },
    [props]
  );

  const paused = Boolean(props.residentPaused);

  return (
    <div className="settings-section-stack" data-testid="settings-chia-tab">
      <section className="settings-scope-group" data-testid="settings-chia-global-group">
        <div className="settings-scope-header">
          <div className="settings-scope-title-wrap">
            <span className="settings-scope-title">全プロジェクト共通の設定</span>
            <span className="settings-scope-tag">アプリ全体</span>
          </div>
          <span
            className={`settings-autosave-status ${globalSaveState}`}
            data-testid="settings-chia-global-autosave"
          >
            {getAutosaveText(globalSaveState, "変更は自動保存されます")}
          </span>
        </div>
        <ChiaModelCard {...props} />
        <ChiaAppearanceCard
          appearance={props.chiaAppearance ?? DEFAULT_CHIA_APPEARANCE}
          paused={paused}
          onUpdate={props.onUpdateChiaAppearance ? (patch) => void handleUpdateAppearance(patch) : undefined}
        />
        {props.chiaKarte && (
          <div className="settings-card">
            <ChiaKarteSection
              chiaKarte={props.chiaKarte}
              onToggleChiaKarteLearning={props.onToggleChiaKarteLearning}
              onCorrectChiaKarteEntry={props.onCorrectChiaKarteEntry}
              onDeleteChiaKarteEntry={props.onDeleteChiaKarteEntry}
            />
          </div>
        )}
      </section>

      <section className="settings-scope-group" data-testid="settings-chia-project-group">
        <div className="settings-scope-header">
          <div className="settings-scope-title-wrap">
            <span className="settings-scope-title">プロジェクト別の設定</span>
            <span className="settings-scope-tag">プロジェクト別</span>
          </div>
          <span
            className={`settings-autosave-status ${projectSaveState}`}
            data-testid="settings-chia-project-autosave"
          >
            {getAutosaveText(projectSaveState, "変更はプロジェクト単位で自動保存されます")}
          </span>
        </div>
        <ChiaProjectsResidentCard
          projects={props.projects ?? []}
          residentStatus={props.residentStatus}
          residentPaused={props.residentPaused}
          onUpdateProjectResident={props.onUpdateProjectResident ? handleUpdateProjectResident : undefined}
        />
      </section>

      {props.onToggleResidentPause && (
        <section className="settings-scope-group" data-testid="settings-chia-control-group">
          <div className="settings-scope-header">
            <div className="settings-scope-title-wrap">
              <span className="settings-scope-title">緊急停止・全体制御</span>
              <span className="settings-scope-tag">全プロジェクトに影響</span>
            </div>
          </div>
          <div
            className={`settings-danger-card ${paused ? "is-paused" : ""}`}
            data-testid="settings-chia-pause-card"
          >
            <div style={{ minWidth: 0, flex: 1 }}>
              <div className="settings-row-label">全プロジェクトの常駐監視を一時停止</div>
              <div className="settings-row-desc">
                {paused
                  ? "現在、全プロジェクトの常駐監視が一時停止中です。再開すると各プロジェクトの設定に従って監視を再開します。"
                  : "すべてのプロジェクトで Chia の自動監視・再開・修復を一時停止します。個別のプロジェクト設定は保持されます。"}
              </div>
            </div>
            <button
              type="button"
              data-testid="settings-chia-resident-pause"
              className={`project-hub-ghost-btn ${paused ? "active" : ""}`}
              style={{ outline: "none", flexShrink: 0 }}
              onClick={props.onToggleResidentPause}
            >
              {paused ? "全体監視を再開" : "全体監視を一時停止"}
            </button>
          </div>
        </section>
      )}
    </div>
  );
});
