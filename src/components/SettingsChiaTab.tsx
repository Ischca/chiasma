import React from "react";
import type {
  ChiaAppearanceConfig,
  ChiaKarteResponse,
} from "../lib/chia";
import {
  AGENT_LABELS,
  UNIFIED_MODEL_CATALOG,
  formatModelEffortBadge,
  getModelSpecById,
} from "../lib/modelCatalog";
import type { AgentKind, ReasoningEffort } from "../types/kanban";
import { ChiaAvatar } from "./ChiaAvatar";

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
  chiaAppearance?: ChiaAppearanceConfig | undefined;
  onUpdateChiaAppearance?: ((patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => void) | undefined;
  onOpenProjectHubFromSettings?: (() => void) | undefined;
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
  const effectiveAgent = isFollow ? defaultConductorAgent : chiaAgent;
  const effectiveModelId = isFollow ? defaultConductorModelId : chiaModelId;
  const effectiveEffort = isFollow ? defaultConductorEffort : chiaEffort;

  return (
    <div className="settings-card">
      <div className="settings-role-model-header">
        <div>
          <div className="settings-row-label">使用モデル</div>
          <div className="settings-row-desc">
            既定では「統括 (Conductor)」設定を動的に継承します。必要な場合のみ個別指定できます。
          </div>
        </div>
        <span className="settings-role-model-badge" data-testid="chia-effective-model-summary">
          現在: {AGENT_LABELS[effectiveAgent].name} /{" "}
          {formatModelEffortBadge(effectiveModelId, effectiveEffort, effectiveAgent)}
        </span>
      </div>

      <div className="settings-role-controls-row">
        <div className="settings-agent-pill-group">
          <button
            type="button"
            data-testid="chia-model-mode-follow"
            className={`settings-agent-pill-btn ${isFollow ? "active" : ""}`}
            style={{ outline: "none" }}
            onClick={() => setChiaModelMode("follow_conductor")}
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
            onClick={() => setChiaModelMode("follow_conductor")}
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

function ChiaProfileCard(props: {
  chiaKarte?: ChiaKarteResponse | null | undefined;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  chiaAppearance?: ChiaAppearanceConfig | undefined;
  onUpdateChiaAppearance?: ((patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => void) | undefined;
  onOpenProjectHubFromSettings?: (() => void) | undefined;
}) {
  const {
    chiaKarte,
    onToggleChiaKarteLearning,
    chiaAppearance,
    onUpdateChiaAppearance,
    onOpenProjectHubFromSettings,
  } = props;
  const learningEnabled = chiaKarte ? chiaKarte.learningEnabled : true;
  const entryCount = chiaKarte ? chiaKarte.entries.length : 0;

  return (
    <div className="settings-card">
      <div className="settings-row">
        <div>
          <div className="settings-row-label">カルテ学習</div>
          <div className="settings-row-desc">
            作業傾向・得意不得意の学習（個人情報非保存、登録中 {entryCount} 件）
          </div>
        </div>
        {onToggleChiaKarteLearning && (
          <button
            type="button"
            data-testid="settings-chia-karte-toggle"
            className={`project-hub-ghost-btn ${learningEnabled ? "active" : ""}`}
            style={{ outline: "none" }}
            onClick={onToggleChiaKarteLearning}
          >
            {learningEnabled ? "有効" : "停止"}
          </button>
        )}
      </div>

      <div className="settings-row">
        <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
          <ChiaAvatar
            config={chiaAppearance}
            mood="idle"
            size={36}
            testId="settings-chia-avatar"
          />
          <div>
            <div className="settings-row-label">外見・詳細設定</div>
            <div className="settings-row-desc">
              Bot 作成や役割設定は不要です。着せ替えやカルテ訂正は「概要・ナレッジ」で行えます。
            </div>
          </div>
        </div>
        <div style={{ display: "flex", gap: "6px" }}>
          {onUpdateChiaAppearance && (
            <button
              type="button"
              data-testid="settings-chia-appearance-reset"
              className="project-hub-ghost-btn"
              style={{ outline: "none" }}
              onClick={() => onUpdateChiaAppearance({ reset: true })}
            >
              外見を初期化
            </button>
          )}
          {onOpenProjectHubFromSettings && (
            <button
              type="button"
              data-testid="settings-chia-open-hub"
              className="project-hub-ghost-btn"
              style={{ outline: "none" }}
              onClick={onOpenProjectHubFromSettings}
            >
              概要・ナレッジへ
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

export const SettingsChiaTab = React.memo<SettingsChiaTabProps>((props) => (
  <div className="settings-section-stack" data-testid="settings-chia-tab">
    <ChiaModelCard {...props} />
    <ChiaProfileCard
      chiaKarte={props.chiaKarte}
      onToggleChiaKarteLearning={props.onToggleChiaKarteLearning}
      chiaAppearance={props.chiaAppearance}
      onUpdateChiaAppearance={props.onUpdateChiaAppearance}
      onOpenProjectHubFromSettings={props.onOpenProjectHubFromSettings}
    />
  </div>
));
