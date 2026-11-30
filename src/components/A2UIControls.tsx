import React, { useId, useState } from "react";
import { isImeComposingEvent } from "../lib/ime";
import {
  type A2UIComponentNode,
  type A2UIRecord,
  extractBindingPath,
  isRecord,
  readBool,
  readNum,
  readStr,
  resolveA2UIText,
  resolveA2UIValue,
} from "../lib/a2ui";
import { IconCheck, IconChevronDown } from "./Icons";

export interface A2UIDisplayProps {
  node: A2UIComponentNode;
  dataModel: A2UIRecord;
}

export interface A2UIInputProps {
  node: A2UIComponentNode;
  dataModel: A2UIRecord;
  onUpdateData: (path: string, value: unknown) => void;
  onTriggerAction: (node: A2UIComponentNode, label: string) => void;
  disabled: boolean;
  validationTriggered: boolean;
  registerInputRef: (id: string, el: HTMLElement | null) => void;
}

export const A2UITextControl: React.FC<A2UIDisplayProps> = ({ node, dataModel }) => {
  const text = resolveA2UIText(node.props["text"] ?? node.props["value"], dataModel);
  const hint = readStr(node.props["usageHint"]) ?? "body";
  if (hint === "h1") return <h3 className="a2ui-text a2ui-h1">{text}</h3>;
  if (hint === "h2") return <h4 className="a2ui-text a2ui-h2">{text}</h4>;
  if (hint === "h3") return <h5 className="a2ui-text a2ui-h3">{text}</h5>;
  if (hint === "h4") return <h6 className="a2ui-text a2ui-h4">{text}</h6>;
  if (hint === "code") {
    return (
      <pre className="a2ui-text a2ui-code">
        <code>{text}</code>
      </pre>
    );
  }
  return <p className={`a2ui-text a2ui-${hint}`}>{text}</p>;
};

export const A2UIBadgeControl: React.FC<A2UIDisplayProps> = ({ node, dataModel }) => {
  const label = resolveA2UIText(node.props["text"] ?? node.props["label"], dataModel);
  const tone = readStr(node.props["tone"]) ?? "neutral";
  return <span className={`a2ui-badge tone-${tone}`}>{label}</span>;
};

export const A2UIKeyValueControl: React.FC<A2UIDisplayProps> = ({ node, dataModel }) => {
  const label = resolveA2UIText(node.props["label"] ?? node.props["key"], dataModel);
  const value = resolveA2UIText(node.props["value"], dataModel);
  return (
    <div className="a2ui-kv-row">
      <span className="a2ui-kv-label">{label}</span>
      <span className="a2ui-kv-value">{value}</span>
    </div>
  );
};

export const A2UIProgressControl: React.FC<A2UIDisplayProps> = ({ node, dataModel }) => {
  const label = resolveA2UIText(node.props["label"], dataModel);
  const rawVal = readNum(resolveA2UIValue(node.props["value"], dataModel)) ?? 0;
  const max = readNum(node.props["max"]) ?? 100;
  const pct = max > 0 ? Math.min(100, Math.max(0, Math.round((rawVal / max) * 100))) : 0;
  return (
    <div className="a2ui-progress-wrap">
      {label && (
        <div className="a2ui-progress-head">
          <span>{label}</span>
          <span>{pct}%</span>
        </div>
      )}
      <progress className="a2ui-progress" value={rawVal} max={max} />
    </div>
  );
};

interface TextFieldElementProps {
  node: A2UIComponentNode;
  inputId: string;
  multiline: boolean;
  value: string;
  placeholder: string;
  required: boolean;
  disabled: boolean;
  showError: boolean;
  describedBy: string | undefined;
  onChangeValue: (val: string) => void;
  onBlurInput: () => void;
  registerInputRef: (id: string, el: HTMLElement | null) => void;
}

const A2UITextFieldElement: React.FC<TextFieldElementProps> = ({
  node,
  inputId,
  multiline,
  value,
  placeholder,
  required,
  disabled,
  showError,
  describedBy,
  onChangeValue,
  onBlurInput,
  registerInputRef,
}) => {
  const sharedProps = {
    id: inputId,
    name: node.id,
    value,
    placeholder: placeholder || undefined,
    required,
    disabled,
    "aria-invalid": showError ? true : undefined,
    "aria-describedby": describedBy,
    onBlur: onBlurInput,
  };
  if (multiline) {
    return (
      <textarea
        ref={(el) => registerInputRef(node.id, el)}
        className="a2ui-textarea"
        onChange={(e) => onChangeValue(e.target.value)}
        {...sharedProps}
      />
    );
  }
  return (
    <input
      ref={(el) => registerInputRef(node.id, el)}
      type="text"
      className="a2ui-input"
      onChange={(e) => onChangeValue(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter" && isImeComposingEvent(e)) e.stopPropagation();
      }}
      {...sharedProps}
    />
  );
};

function readTextFieldMeta(node: A2UIComponentNode, dataModel: A2UIRecord) {
  return {
    label: resolveA2UIText(node.props["label"], dataModel, node.id),
    helpText: resolveA2UIText(node.props["helperText"] ?? node.props["description"], dataModel),
    placeholder: resolveA2UIText(node.props["placeholder"], dataModel),
    required: readBool(node.props["required"]) ?? false,
    multiline: readBool(node.props["multiline"]) ?? false,
    bindPath: extractBindingPath(node.props["value"] ?? node.props["text"]) ?? `/${node.id}`,
    currentVal: resolveA2UIText(node.props["value"] ?? node.props["text"], dataModel),
  };
}

export const A2UITextFieldControl: React.FC<A2UIInputProps> = ({
  node,
  dataModel,
  onUpdateData,
  disabled,
  validationTriggered,
  registerInputRef,
}) => {
  const inputId = useId();
  const helpId = useId();
  const errId = useId();
  const [touched, setTouched] = useState(false);
  const [edited, setEdited] = useState(false);

  const meta = readTextFieldMeta(node, dataModel);
  const showError = meta.required && !meta.currentVal.trim() && (validationTriggered || (touched && edited));
  const describedBy = [meta.helpText ? helpId : "", showError ? errId : ""].filter(Boolean).join(" ") || undefined;

  return (
    <div className="a2ui-field">
      <label htmlFor={inputId} className="a2ui-field-label">
        {meta.label}
        {meta.required && <span className="a2ui-required-mark" aria-hidden="true">*</span>}
      </label>
      {meta.helpText && <span id={helpId} className="a2ui-field-help">{meta.helpText}</span>}
      <A2UITextFieldElement
        node={node}
        inputId={inputId}
        multiline={meta.multiline}
        value={meta.currentVal}
        placeholder={meta.placeholder}
        required={meta.required}
        disabled={disabled}
        showError={showError}
        describedBy={describedBy}
        onChangeValue={(val) => {
          setEdited(true);
          onUpdateData(meta.bindPath, val);
        }}
        onBlurInput={() => setTouched(true)}
        registerInputRef={registerInputRef}
      />
      {showError && <span id={errId} className="a2ui-field-error" role="alert">この項目は必須です</span>}
    </div>
  );
};

export const A2UICheckBoxControl: React.FC<A2UIInputProps> = ({
  node,
  dataModel,
  onUpdateData,
  disabled,
}) => {
  const inputId = useId();
  const label = resolveA2UIText(node.props["label"], dataModel, node.id);
  const rawBinding = node.props["value"] ?? node.props["checked"];
  const bindPath = extractBindingPath(rawBinding) ?? `/${node.id}`;
  const checked = readBool(resolveA2UIValue(rawBinding, dataModel)) ?? false;

  return (
    <div className="a2ui-checkbox-row">
      <input
        id={inputId}
        name={node.id}
        type="checkbox"
        className="a2ui-checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onUpdateData(bindPath, e.target.checked)}
      />
      <label htmlFor={inputId} className="a2ui-checkbox-label">
        {label}
      </label>
    </div>
  );
};

interface ChoiceOption {
  label: string;
  value: string;
}

function parseChoiceOptions(raw: unknown, dataModel: A2UIRecord): ChoiceOption[] {
  if (!Array.isArray(raw)) return [];
  const out: ChoiceOption[] = [];
  for (const item of raw) {
    if (typeof item === "string") {
      out.push({ label: item, value: item });
    } else if (isRecord(item)) {
      const val = readStr(item["value"]) ?? resolveA2UIText(item["label"], dataModel);
      const lbl = resolveA2UIText(item["label"] ?? item["text"], dataModel, val);
      if (val) out.push({ label: lbl || val, value: val });
    }
  }
  return out;
}

const A2UIChoiceDropdown: React.FC<{
  label: string;
  options: ChoiceOption[];
  selectedList: string[];
  disabled: boolean;
  onSelect: (val: string) => void;
}> = ({ label, options, selectedList, disabled, onSelect }) => {
  const [popoverOpen, setPopoverOpen] = useState(false);
  const activeOpt = options.find((o) => o.value === selectedList[0]);
  return (
    <div className="a2ui-field">
      {label && <span className="a2ui-field-label">{label}</span>}
      <div className="a2ui-select-anchor">
        <button
          type="button"
          className="a2ui-select-trigger"
          disabled={disabled}
          aria-expanded={popoverOpen}
          onClick={() => setPopoverOpen((v) => !v)}
        >
          <span>{activeOpt?.label ?? "選択してください"}</span>
          <IconChevronDown />
        </button>
        {popoverOpen && (
          <>
            <div className="popover-click-backdrop" onClick={() => setPopoverOpen(false)} />
            <div className="codex-inline-popover a2ui-select-popover" role="listbox">
              {options.map((opt) => {
                const active = selectedList.includes(opt.value);
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="option"
                    aria-selected={active}
                    className={`codex-popover-option ${active ? "active" : ""}`}
                    onClick={() => {
                      onSelect(opt.value);
                      setPopoverOpen(false);
                    }}
                  >
                    <span>{opt.label}</span>
                    {active && <span className="codex-check"><IconCheck /></span>}
                  </button>
                );
              })}
            </div>
          </>
        )}
      </div>
    </div>
  );
};

export const A2UIChoicePickerControl: React.FC<A2UIInputProps> = ({
  node,
  dataModel,
  onUpdateData,
  disabled,
}) => {
  const groupId = useId();
  const label = resolveA2UIText(node.props["label"], dataModel);
  const options = parseChoiceOptions(node.props["options"] ?? node.props["choices"], dataModel);
  const multiple = readBool(node.props["multiple"]) ?? readStr(node.props["selectionMode"]) === "multiple";
  const rawBinding = node.props["value"] ?? node.props["selections"];
  const bindPath = extractBindingPath(rawBinding) ?? `/${node.id}`;
  const resolved = resolveA2UIValue(rawBinding, dataModel);
  const selectedList = Array.isArray(resolved)
    ? resolved.filter((x): x is string => typeof x === "string")
    : typeof resolved === "string" && resolved
      ? [resolved]
      : [];

  const toggleOption = (val: string) => {
    if (!multiple) {
      onUpdateData(bindPath, val);
      return;
    }
    const next = selectedList.includes(val) ? selectedList.filter((v) => v !== val) : [...selectedList, val];
    onUpdateData(bindPath, next);
  };

  if (!multiple && options.length >= 6) {
    return (
      <A2UIChoiceDropdown
        label={label}
        options={options}
        selectedList={selectedList}
        disabled={disabled}
        onSelect={toggleOption}
      />
    );
  }

  return (
    <fieldset className="a2ui-fieldset">
      {label && <legend className="a2ui-field-label">{label}</legend>}
      <div className="a2ui-choice-pills">
        {options.map((opt, idx) => {
          const optId = `${groupId}-${idx}`;
          const checked = selectedList.includes(opt.value);
          return (
            <label key={opt.value} htmlFor={optId} className={`a2ui-choice-pill ${checked ? "selected" : ""}`}>
              <input
                id={optId}
                name={groupId}
                type={multiple ? "checkbox" : "radio"}
                checked={checked}
                disabled={disabled}
                onChange={() => toggleOption(opt.value)}
              />
              <span>{opt.label}</span>
            </label>
          );
        })}
      </div>
    </fieldset>
  );
};

export const A2UISliderControl: React.FC<A2UIInputProps> = ({
  node,
  dataModel,
  onUpdateData,
  disabled,
}) => {
  const inputId = useId();
  const label = resolveA2UIText(node.props["label"], dataModel, node.id);
  const min = readNum(node.props["min"]) ?? 0;
  const max = readNum(node.props["max"]) ?? 100;
  const step = readNum(node.props["step"]) ?? 1;
  const rawBinding = node.props["value"];
  const bindPath = extractBindingPath(rawBinding) ?? `/${node.id}`;
  const val = readNum(resolveA2UIValue(rawBinding, dataModel)) ?? min;

  return (
    <div className="a2ui-field">
      <div className="a2ui-slider-head">
        <label htmlFor={inputId} className="a2ui-field-label">
          {label}
        </label>
        <span className="a2ui-slider-val">{val}</span>
      </div>
      <input
        id={inputId}
        name={node.id}
        type="range"
        className="a2ui-slider"
        min={min}
        max={max}
        step={step}
        value={val}
        disabled={disabled}
        onChange={(e) => onUpdateData(bindPath, Number(e.target.value))}
      />
    </div>
  );
};
