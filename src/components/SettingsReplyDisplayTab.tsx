import React, { useState } from "react";
import { findCatalogModelSpec, getModelSpecById, normalizeEffortForSpec, UNIFIED_MODEL_CATALOG } from "../lib/modelCatalog";
import type { ResolvedReplyPolishModel } from "../lib/replyHooks/model";
import { clearSavedEnhancements } from "../lib/replyHooks/enhance/httpBackend";
import { LANGUAGE_PROFILES } from "../lib/replyHooks/languages";
import type { ReplyHookInfo } from "../lib/replyHooks/registry";
import { replyEnhanceStore, replyHookRegistry } from "../lib/replyHooks/runtime";
import type {
  ReplyPolishSettings,
  ReplyRewriteStrength,
  ReplyTargetLanguageSetting,
} from "../lib/replyHooks/settings";
import type { LanguageCode } from "../lib/replyHooks/types";
import { IconCheck, IconChevronDown } from "./Icons";

export interface SettingsReplyDisplayTabProps {
  settings: ReplyPolishSettings;
  setSettings: React.Dispatch<React.SetStateAction<ReplyPolishSettings>>;
  lightweightModelId: string;
  replyPolishModel: ResolvedReplyPolishModel;
  openSettingsPopover: string | null;
  setOpenSettingsPopover: React.Dispatch<React.SetStateAction<string | null>>;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
}

const TARGET_OPTIONS: ReadonlyArray<{ id: ReplyTargetLanguageSetting; label: string }> = [
  { id: "auto", label: "自動（あなたの言語に合わせる）" },
  { id: "ja", label: LANGUAGE_PROFILES.ja.nativeName },
  { id: "en", label: LANGUAGE_PROFILES.en.nativeName },
  { id: "zh", label: LANGUAGE_PROFILES.zh.nativeName },
  { id: "ko", label: LANGUAGE_PROFILES.ko.nativeName },
];

const STRENGTH_OPTIONS: ReadonlyArray<{ id: ReplyRewriteStrength; label: string }> = [
  { id: "translate", label: "言語の切り替わりだけ直す" },
  { id: "rewrite", label: "構成まで組み直す" },
];

const LANGUAGE_GROUPS: ReadonlyArray<{ key: LanguageCode | "common"; label: string }> = [
  { key: "common", label: "共通" },
  { key: "ja", label: "日本語" },
  { key: "en", label: "English" },
  { key: "zh", label: "中文" },
  { key: "ko", label: "한국어" },
];

const Toggle: React.FC<{ checked: boolean; label: string; onToggle: () => void; disabled?: boolean | undefined }> = ({
  checked,
  label,
  onToggle,
  disabled,
}) => (
  <button
    type="button"
    role="switch"
    aria-label={label}
    aria-checked={checked}
    disabled={disabled}
    className={`settings-toggle-switch ${checked ? "on" : ""}`}
    onClick={onToggle}
  >
    <span className="settings-toggle-knob" />
  </button>
);

function ChoicePopover<T extends string>(props: {
  id: string;
  value: T;
  options: ReadonlyArray<{ id: T; label: string }>;
  openPopover: string | null;
  setOpenPopover: React.Dispatch<React.SetStateAction<string | null>>;
  onSelect: (value: T) => void;
}) {
  const current = props.options.find((option) => option.id === props.value);
  const open = props.openPopover === props.id;
  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="settings-custom-select-btn"
        aria-expanded={open}
        onClick={() => props.setOpenPopover((prev) => (prev === props.id ? null : props.id))}
      >
        <span>{current?.label ?? props.value}</span>
        <IconChevronDown />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => props.setOpenPopover(null)} />
          <div className="codex-inline-popover" style={{ minWidth: 220, right: 0 }} onClick={(e) => e.stopPropagation()}>
            {props.options.map((option) => (
              <button
                key={option.id}
                type="button"
                className={`codex-popover-option ${option.id === props.value ? "active" : ""}`}
                onClick={() => {
                  props.onSelect(option.id);
                  props.setOpenPopover(null);
                }}
              >
                <span>{option.label}</span>
                {option.id === props.value && (
                  <span className="codex-check">
                    <IconCheck />
                  </span>
                )}
              </button>
            ))}
          </div>
        </>
      )}
    </div>
  );
}

function hooksFor(point: ReplyHookInfo["point"], group: LanguageCode | "common"): ReplyHookInfo[] {
  return replyHookRegistry
    .describe()
    .filter((hook) => hook.point === point)
    .filter((hook) => (group === "common" ? !hook.languages : hook.languages?.includes(group) === true));
}

const HookRuleList: React.FC<{
  point: ReplyHookInfo["point"];
  settings: ReplyPolishSettings;
  onToggle: (hookId: string) => void;
}> = ({ point, settings, onToggle }) => (
  <div className="reply-hook-groups">
    {LANGUAGE_GROUPS.map((group) => {
      const hooks = hooksFor(point, group.key);
      if (hooks.length === 0) return null;
      return (
        <div key={group.key} className="reply-hook-group">
          <div className="reply-hook-group-label">{group.label}</div>
          {hooks.map((hook) => {
            const enabled = !settings.disabledHooks.includes(hook.id);
            return (
              <div key={hook.id} className="reply-hook-row">
                <span className={enabled ? "" : "reply-hook-off"}>{hook.label}</span>
                <Toggle checked={enabled} label={hook.label} onToggle={() => onToggle(hook.id)} />
              </div>
            );
          })}
        </div>
      );
    })}
  </div>
);

function modelLabel(modelId: string): string {
  const spec = getModelSpecById(modelId);
  return spec.id === modelId ? spec.label : modelId;
}

interface SectionProps {
  settings: ReplyPolishSettings;
  update: (patch: Partial<ReplyPolishSettings>) => void;
  openSettingsPopover: string | null;
  setOpenSettingsPopover: React.Dispatch<React.SetStateAction<string | null>>;
}

const RowText: React.FC<{ label: string; desc: string }> = ({ label, desc }) => (
  <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
    <div className="settings-row-label">{label}</div>
    <div className="settings-row-desc">{desc}</div>
  </div>
);

const DisplaySection: React.FC<SectionProps> = ({ settings, update, openSettingsPopover, setOpenSettingsPopover }) => (
  <div className="settings-section-card">
    <div className="settings-section-heading">
      <span>応答の表示</span>
      <span className="settings-scope-tag">アプリ全体</span>
    </div>
    <div className="settings-row">
      <RowText label="体裁を整える" desc="崩れた Markdown、漏れ出た推論タグ、同じ文の繰り返しなどを、決まった規則で直して表示します" />
      <Toggle checked={settings.staticEnabled} label="体裁を整える" onToggle={() => update({ staticEnabled: !settings.staticEnabled })} />
    </div>
    <div className="settings-row">
      <RowText label="表示する言語" desc="自動にすると、あなたが書いた言語にそろえます" />
      <ChoicePopover
        id="reply_target_language"
        value={settings.targetLanguage}
        options={TARGET_OPTIONS}
        openPopover={openSettingsPopover}
        setOpenPopover={setOpenSettingsPopover}
        onSelect={(targetLanguage) => update({ targetLanguage })}
      />
    </div>
  </div>
);

const FOLLOW_LIGHTWEIGHT = "";

const PolishModelRows: React.FC<SectionProps & { lightweightModelId: string; resolved: ResolvedReplyPolishModel }> = ({
  settings,
  update,
  openSettingsPopover,
  setOpenSettingsPopover,
  lightweightModelId,
  resolved,
}) => {
  const chosen = settings.modelId ? findCatalogModelSpec(settings.modelId) : undefined;
  const modelOptions: Array<{ id: string; label: string }> = [
    { id: FOLLOW_LIGHTWEIGHT, label: `軽量モデルに合わせる（現在: ${modelLabel(lightweightModelId)}）` },
    ...UNIFIED_MODEL_CATALOG.map((m) => ({ id: m.id, label: m.shortLabel })),
  ];
  if (settings.modelId && !chosen) {
    modelOptions.push({ id: settings.modelId, label: `${settings.modelId}（この環境にありません）` });
  }
  const desc = resolved.unavailableModelId
    ? `選んだ ${resolved.unavailableModelId} が今の環境にないため、代わりに軽量モデルの ${modelLabel(resolved.modelId)} を使っています。応答の本文は使うモデルの提供元に送られます`
    : "応答の本文は、ここで使うモデルの提供元に送られます。「エージェント & CLI」の軽量モデルとは別に選べます";
  return (
    <>
      <div className="settings-row">
        <RowText label="使うモデル" desc={desc} />
        <ChoicePopover
          id="reply_polish_model"
          value={settings.modelId}
          options={modelOptions}
          openPopover={openSettingsPopover}
          setOpenPopover={setOpenSettingsPopover}
          onSelect={(modelId) => {
            const spec = modelId ? findCatalogModelSpec(modelId) : undefined;
            update({ modelId, effort: spec ? normalizeEffortForSpec(spec, settings.effort) : "" });
          }}
        />
      </div>
      {chosen && (
        <div className="settings-row">
          <RowText label="考える深さ" desc="浅いほど速く、深いほど丁寧に直します" />
          <ChoicePopover
            id="reply_polish_effort"
            value={normalizeEffortForSpec(chosen, settings.effort)}
            options={chosen.effortOptions.map((eff) => ({ id: eff.id, label: eff.label }))}
            openPopover={openSettingsPopover}
            setOpenPopover={setOpenSettingsPopover}
            onSelect={(effort) => update({ effort })}
          />
        </div>
      )}
    </>
  );
};

const ModelSection: React.FC<SectionProps & {
  lightweightModelId: string;
  resolved: ResolvedReplyPolishModel;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
}> = ({ settings, update, openSettingsPopover, setOpenSettingsPopover, lightweightModelId, resolved, setToastMessage }) => {
  const [clearing, setClearing] = useState(false);
  const clearSaved = async () => {
    setClearing(true);
    try {
      const removed = await clearSavedEnhancements();
      replyEnhanceStore.reset();
      setToastMessage(`保存した整形結果を${removed}件削除しました`);
    } catch {
      setToastMessage("保存した整形結果を削除できませんでした");
    } finally {
      setClearing(false);
    }
  };
  return (
    <div className="settings-section-card">
      <div className="settings-section-heading">
        <span>モデルで整える</span>
        <span className="settings-scope-tag">{modelLabel(resolved.modelId)}</span>
      </div>
      <div className="settings-row">
        <RowText
          label="翻訳・書き直しを使う"
          desc="指定と違う言語の応答や読みにくい応答を、モデルで直して表示します。エージェントには原文が渡ります"
        />
        <Toggle
          checked={settings.llmEnabled}
          label="翻訳・書き直しを使う"
          onToggle={() => update({ llmEnabled: !settings.llmEnabled, consentAsked: true })}
        />
      </div>
      <PolishModelRows
        settings={settings}
        update={update}
        openSettingsPopover={openSettingsPopover}
        setOpenSettingsPopover={setOpenSettingsPopover}
        lightweightModelId={lightweightModelId}
        resolved={resolved}
      />
      <div className="settings-row">
        <RowText label="直す範囲" desc="構成まで組み直すと、結論を先に置き、長い段落を分け、列挙を箇条書きにします" />
        <ChoicePopover
          id="reply_rewrite_strength"
          value={settings.strength}
          options={STRENGTH_OPTIONS}
          openPopover={openSettingsPopover}
          setOpenPopover={setOpenSettingsPopover}
          onSelect={(strength) => update({ strength })}
        />
      </div>
      <div className="settings-row">
        <RowText label="保存した整形結果" desc="整えた文はこの Mac に保存し、次に開いたときも同じ表示にします" />
        <button type="button" className="btn-secondary-sm" disabled={clearing} onClick={() => void clearSaved()}>
          削除
        </button>
      </div>
    </div>
  );
};

export const SettingsReplyDisplayTab: React.FC<SettingsReplyDisplayTabProps> = ({
  settings,
  setSettings,
  lightweightModelId,
  replyPolishModel,
  openSettingsPopover,
  setOpenSettingsPopover,
  setToastMessage,
}) => {
  const update = (patch: Partial<ReplyPolishSettings>) => setSettings((prev) => ({ ...prev, ...patch }));
  const toggleHook = (hookId: string) =>
    setSettings((prev) => ({
      ...prev,
      disabledHooks: prev.disabledHooks.includes(hookId)
        ? prev.disabledHooks.filter((id) => id !== hookId)
        : [...prev.disabledHooks, hookId],
    }));
  const sectionProps = { settings, update, openSettingsPopover, setOpenSettingsPopover };
  return (
    <>
      <DisplaySection {...sectionProps} />
      <ModelSection {...sectionProps} lightweightModelId={lightweightModelId} resolved={replyPolishModel} setToastMessage={setToastMessage} />
      <div className="settings-section-card">
        <div className="settings-section-heading">
          <span>整える規則</span>
          <span className="settings-scope-tag">言語ごと</span>
        </div>
        <HookRuleList point="transform" settings={settings} onToggle={toggleHook} />
      </div>
      <div className="settings-section-card">
        <div className="settings-section-heading">
          <span>モデルに送る条件</span>
          <span className="settings-scope-tag">言語ごと</span>
        </div>
        <HookRuleList point="analyze" settings={settings} onToggle={toggleHook} />
      </div>
    </>
  );
};
