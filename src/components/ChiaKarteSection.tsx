import React, { useState } from "react";
import { IconCheck } from "./Icons";
import { isImeComposingEvent } from "../lib/ime";
import type {
  ChiaKarteCategoryOption,
  ChiaKarteEntry,
  ChiaKarteResponse,
  ChiaKarteTraitContract,
  KarteCategory,
} from "../lib/chia";

export type CorrectChiaKarteHandler = (payload: {
  id: string;
  category?: KarteCategory;
  observation?: string;
  guidanceStrategy?: string;
}) => Promise<{ ok: true } | { ok: false; error: string }>;

interface ChiaKarteSectionProps {
  chiaKarte: ChiaKarteResponse;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  onCorrectChiaKarteEntry?: CorrectChiaKarteHandler | undefined;
  onDeleteChiaKarteEntry?: ((id: string) => void) | undefined;
}

const FALLBACK_CATEGORY_OPTIONS: ChiaKarteCategoryOption[] = [
  { value: "work_preference", label: "作業傾向" },
  { value: "strength", label: "強み" },
  { value: "growth_area", label: "伸ばせる余地" },
  { value: "decision_tendency", label: "判断傾向" },
  { value: "good_habit", label: "良い習慣" },
  { value: "improvable_habit", label: "改善できる習慣" },
];

const FALLBACK_CATEGORY_LABELS: Record<KarteCategory, string> = {
  work_preference: "作業傾向",
  strength: "強み",
  growth_area: "伸ばせる余地",
  decision_tendency: "判断傾向",
  good_habit: "良い習慣",
  improvable_habit: "改善できる習慣",
};

interface KartePopoverSelectProps {
  label: string;
  selectedLabel: string;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  buttonTestId: string;
  options: { value: string; label: string; testId: string }[];
  selectedValue: string;
  onSelect: (value: string) => void;
}

const KartePopoverSelect: React.FC<KartePopoverSelectProps> = ({
  label,
  selectedLabel,
  open,
  onToggle,
  onClose,
  buttonTestId,
  options,
  selectedValue,
  onSelect,
}) => (
  <div className="project-hub-karte-field">
    <span className="project-hub-karte-field-label">{label}</span>
    <div className="project-hub-popover-anchor">
      <button
        type="button"
        data-testid={buttonTestId}
        className="project-hub-ghost-btn project-hub-karte-select-btn"
        style={{ outline: "none" }}
        onClick={onToggle}
      >
        <span className="project-hub-karte-select-text">{selectedLabel}</span>
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={onClose} />
          <div
            className="codex-inline-popover project-hub-dropdown project-hub-karte-popover"
            onClick={(e) => e.stopPropagation()}
          >
            {options.map((opt) => (
              <button
                key={opt.value}
                type="button"
                data-testid={opt.testId}
                className="codex-submenu-item"
                style={{ outline: "none" }}
                onClick={() => {
                  onSelect(opt.value);
                  onClose();
                }}
              >
                <span>{opt.label}</span>
                {selectedValue === opt.value && (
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
  </div>
);

interface KarteStructuredFieldsProps {
  entryId: string;
  categoryOptions: ChiaKarteCategoryOption[];
  obsList: string[];
  guideList: string[];
  editCategory: KarteCategory;
  editObservation: string;
  editGuidance: string;
  onChangeCategory: (cat: KarteCategory) => void;
  onChangeObservation: (obs: string) => void;
  onChangeGuidance: (guide: string) => void;
}

const KarteStructuredFields: React.FC<KarteStructuredFieldsProps> = ({
  entryId,
  categoryOptions,
  obsList,
  guideList,
  editCategory,
  editObservation,
  editGuidance,
  onChangeCategory,
  onChangeObservation,
  onChangeGuidance,
}) => {
  const [openField, setOpenField] = useState<"cat" | "obs" | "guide" | null>(null);
  const catLabel =
    categoryOptions.find((c) => c.value === editCategory)?.label ??
    FALLBACK_CATEGORY_LABELS[editCategory];
  const toggleField = (field: "cat" | "obs" | "guide") =>
    setOpenField((prev) => (prev === field ? null : field));

  return (
    <>
      <KartePopoverSelect
        label="特性"
        selectedLabel={catLabel}
        open={openField === "cat"}
        onToggle={() => toggleField("cat")}
        onClose={() => setOpenField(null)}
        buttonTestId={`chia-karte-edit-category-${entryId}`}
        options={categoryOptions.map((c) => ({
          value: c.value,
          label: c.label,
          testId: `chia-karte-cat-opt-${c.value}`,
        }))}
        selectedValue={editCategory}
        onSelect={(val) => {
          const matched = categoryOptions.find((c) => c.value === val);
          if (matched) onChangeCategory(matched.value);
        }}
      />
      <KartePopoverSelect
        label="観察"
        selectedLabel={editObservation}
        open={openField === "obs"}
        onToggle={() => toggleField("obs")}
        onClose={() => setOpenField(null)}
        buttonTestId={`chia-karte-edit-obs-${entryId}`}
        options={obsList.map((obs, idx) => ({
          value: obs,
          label: obs,
          testId: `chia-karte-obs-opt-${idx}`,
        }))}
        selectedValue={editObservation}
        onSelect={onChangeObservation}
      />
      <KartePopoverSelect
        label="支援方針"
        selectedLabel={editGuidance}
        open={openField === "guide"}
        onToggle={() => toggleField("guide")}
        onClose={() => setOpenField(null)}
        buttonTestId={`chia-karte-edit-guide-${entryId}`}
        options={guideList.map((guide, idx) => ({
          value: guide,
          label: guide,
          testId: `chia-karte-guide-opt-${idx}`,
        }))}
        selectedValue={editGuidance}
        onSelect={onChangeGuidance}
      />
    </>
  );
};

interface KarteEditFormProps {
  entry: ChiaKarteEntry;
  categoryOptions: ChiaKarteCategoryOption[];
  traitContract: ChiaKarteTraitContract | undefined;
  editCategory: KarteCategory;
  editObservation: string;
  editGuidance: string;
  saving: boolean;
  errorMsg: string | null;
  onChangeCategory: (cat: KarteCategory) => void;
  onChangeObservation: (obs: string) => void;
  onChangeGuidance: (guide: string) => void;
  onSave: () => void;
  onCancel: () => void;
}

const KarteEditForm: React.FC<KarteEditFormProps> = ({
  entry,
  categoryOptions,
  traitContract,
  editCategory,
  editObservation,
  editGuidance,
  saving,
  errorMsg,
  onChangeCategory,
  onChangeObservation,
  onChangeGuidance,
  onSave,
  onCancel,
}) => {
  const obsList = traitContract?.allowedObservations ?? [];
  const guideList = traitContract?.allowedGuidanceStrategies ?? [];
  const canEditStructured = Boolean(traitContract && obsList.length > 0 && guideList.length > 0);

  return (
    <div
      className="project-hub-karte-edit-form"
      data-testid={`chia-karte-edit-form-${entry.id}`}
      onKeyDown={(e) => {
        if (isImeComposingEvent(e)) return;
        if (e.key === "Escape") {
          e.stopPropagation();
          onCancel();
        }
      }}
    >
      {canEditStructured ? (
        <KarteStructuredFields
          entryId={entry.id}
          categoryOptions={categoryOptions}
          obsList={obsList}
          guideList={guideList}
          editCategory={editCategory}
          editObservation={editObservation}
          editGuidance={editGuidance}
          onChangeCategory={onChangeCategory}
          onChangeObservation={onChangeObservation}
          onChangeGuidance={onChangeGuidance}
        />
      ) : (
        <div
          className="project-hub-karte-error"
          data-testid={`chia-karte-edit-unavailable-${entry.id}`}
        >
          この項目は許可契約外のため内容を訂正できません。削除してやり直してください。
        </div>
      )}
      {errorMsg && (
        <div className="project-hub-karte-error" data-testid={`chia-karte-edit-error-${entry.id}`}>
          {errorMsg}
        </div>
      )}
      <div className="project-hub-karte-actions">
        <button
          type="button"
          data-testid={`chia-karte-cancel-${entry.id}`}
          className="project-hub-ghost-btn"
          style={{ outline: "none" }}
          disabled={saving}
          onClick={onCancel}
        >
          キャンセル
        </button>
        {canEditStructured && (
          <button
            type="button"
            data-testid={`chia-karte-save-${entry.id}`}
            className="project-hub-ghost-btn active"
            style={{ outline: "none" }}
            disabled={saving}
            onClick={onSave}
          >
            {saving ? "保存中..." : "保存"}
          </button>
        )}
      </div>
    </div>
  );
};

export const ChiaKarteSection: React.FC<ChiaKarteSectionProps> = ({
  chiaKarte,
  onToggleChiaKarteLearning,
  onCorrectChiaKarteEntry,
  onDeleteChiaKarteEntry,
}) => {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editCategory, setEditCategory] = useState<KarteCategory>("work_preference");
  const [editObservation, setEditObservation] = useState("");
  const [editGuidance, setEditGuidance] = useState("");
  const [saving, setSaving] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const categoryOptions: ChiaKarteCategoryOption[] =
    chiaKarte.allowedCategories.length > 0
      ? chiaKarte.allowedCategories
      : FALLBACK_CATEGORY_OPTIONS;

  const startEdit = (entry: ChiaKarteEntry) => {
    const trait = chiaKarte.allowedTraits.find((t) => t.topic === entry.topic);
    setEditingId(entry.id);
    setEditCategory(entry.category);
    setEditObservation(entry.observation || trait?.allowedObservations[0] || "");
    setEditGuidance(entry.guidanceStrategy || trait?.allowedGuidanceStrategies[0] || "");
    setErrorMsg(null);
  };

  const handleSave = async (entryId: string) => {
    if (!onCorrectChiaKarteEntry || saving) return;
    setSaving(true);
    const res = await onCorrectChiaKarteEntry({
      id: entryId,
      category: editCategory,
      observation: editObservation,
      guidanceStrategy: editGuidance,
    });
    setSaving(false);
    if (res.ok) {
      setEditingId(null);
      setErrorMsg(null);
    } else {
      setErrorMsg(res.error);
    }
  };

  return (
    <div className="project-hub-karte-section" data-testid="chia-karte-section">
      <div className="project-hub-setting-row">
        <span>
          Chia カルテ学習 <span data-testid="chia-karte-count">({chiaKarte.entries.length}件)</span>
        </span>
        {onToggleChiaKarteLearning && (
          <button
            type="button"
            data-testid="chia-karte-learning-toggle"
            className={`project-hub-ghost-btn ${chiaKarte.learningEnabled ? "active" : ""}`}
            style={{ outline: "none" }}
            onClick={onToggleChiaKarteLearning}
          >
            <span>{chiaKarte.learningEnabled ? "有効" : "停止"}</span>
          </button>
        )}
      </div>
      {chiaKarte.entries.length > 0 && (
        <div className="project-hub-karte-list" data-testid="chia-karte-list">
          {chiaKarte.entries.map((entry) => {
            const catLabel =
              categoryOptions.find((c) => c.value === entry.category)?.label ??
              FALLBACK_CATEGORY_LABELS[entry.category];
            const traitContract = chiaKarte.allowedTraits.find((t) => t.topic === entry.topic);
            return (
              <div
                key={entry.id}
                className="project-hub-karte-item"
                data-testid={`chia-karte-item-${entry.id}`}
              >
                <div className="project-hub-karte-meta">
                  <span>
                    {entry.source === "explicit_user" ? "本人登録" : "自動推測"} · {catLabel}
                  </span>
                  <span>{entry.confidencePercent}%</span>
                </div>
                {editingId === entry.id ? (
                  <KarteEditForm
                    entry={entry}
                    categoryOptions={categoryOptions}
                    traitContract={traitContract}
                    editCategory={editCategory}
                    editObservation={editObservation}
                    editGuidance={editGuidance}
                    saving={saving}
                    errorMsg={errorMsg}
                    onChangeCategory={setEditCategory}
                    onChangeObservation={setEditObservation}
                    onChangeGuidance={setEditGuidance}
                    onSave={() => void handleSave(entry.id)}
                    onCancel={() => {
                      setEditingId(null);
                      setErrorMsg(null);
                    }}
                  />
                ) : (
                  <>
                    <div className="project-hub-karte-obs">{entry.observation}</div>
                    {entry.guidanceStrategy && (
                      <div className="project-hub-karte-guide">
                        支援方針: {entry.guidanceStrategy}
                      </div>
                    )}
                    <div className="project-hub-karte-actions">
                      {onCorrectChiaKarteEntry && (
                        <button
                          type="button"
                          data-testid={`chia-karte-edit-${entry.id}`}
                          className="project-hub-ghost-btn"
                          style={{ outline: "none" }}
                          onClick={() => startEdit(entry)}
                        >
                          訂正
                        </button>
                      )}
                      {onDeleteChiaKarteEntry && (
                        <button
                          type="button"
                          data-testid={`chia-karte-delete-${entry.id}`}
                          className="project-hub-ghost-btn"
                          style={{ outline: "none" }}
                          onClick={() => onDeleteChiaKarteEntry(entry.id)}
                        >
                          削除
                        </button>
                      )}
                    </div>
                  </>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
