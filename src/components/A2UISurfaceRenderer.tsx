import React, { useCallback, useId, useMemo, useRef, useState } from "react";
import {
  type A2UIComponentNode,
  type A2UIRecord,
  type A2UISurface,
  type A2UIUserActionPayload,
  formatA2UIUserActionMessage,
  isRecord,
  parseA2UIActionBlock,
  parseA2UIBlock,
  readBool,
  readStr,
  readStringList,
  resolveA2UIText,
  resolveA2UIValue,
  resolveActionContext,
  setA2UIDataPath,
} from "../lib/a2ui";
import {
  A2UIBadgeControl,
  A2UICheckBoxControl,
  A2UIChoicePickerControl,
  type A2UIInputProps,
  A2UIKeyValueControl,
  A2UIProgressControl,
  A2UISliderControl,
  A2UITextControl,
  A2UITextFieldControl,
} from "./A2UIControls";
import { IconCheckCircle } from "./Icons";

export type A2UIActionHandler = (
  formattedMessage: string,
  payload: A2UIUserActionPayload
) => void;

export interface A2UISurfaceRendererProps {
  rawBlock: string;
  isStreaming?: boolean | undefined;
  disabled?: boolean | undefined;
  onUserAction?: A2UIActionHandler | undefined;
}

const MAX_RENDER_DEPTH = 16;

function resolveChildIds(node: A2UIComponentNode): string[] {
  const list = readStringList(node.props["children"]);
  if (list.length > 0) return list;
  const single = readStr(node.props["child"]);
  return single ? [single] : [];
}

function getButtonLabel(node: A2UIComponentNode, surface: A2UISurface, model: A2UIRecord): string {
  const direct = resolveA2UIText(node.props["label"] ?? node.props["text"], model);
  if (direct) return direct;
  const childId = readStr(node.props["child"]);
  if (childId && surface.components[childId]) {
    const childText = resolveA2UIText(surface.components[childId].props["text"], model);
    if (childText) return childText;
  }
  return node.action?.name ?? "実行";
}

interface TabsNodeProps {
  node: A2UIComponentNode;
  surface: A2UISurface;
  dataModel: A2UIRecord;
  renderNode: (id: string, depth: number, seen: Set<string>) => React.ReactNode;
  depth: number;
  seen: Set<string>;
}

const A2UITabsNode: React.FC<TabsNodeProps> = ({
  node,
  dataModel,
  renderNode,
  depth,
  seen,
}) => {
  const baseId = useId();
  const [activeIdx, setActiveIdx] = useState(0);
  const tabsCandidate = node.props["tabs"] ?? node.props["tabItems"];
  const rawTabs = Array.isArray(tabsCandidate) ? tabsCandidate : [];
  const tabs = rawTabs
    .filter(isRecord)
    .map((item, idx) => ({
      title: resolveA2UIText(item["title"] ?? item["label"], dataModel, `Tab ${idx + 1}`),
      childId: readStr(item["child"]) ?? "",
    }))
    .filter((t) => Boolean(t.childId));

  if (tabs.length === 0) return null;
  const safeIdx = Math.min(activeIdx, tabs.length - 1);
  const currentTab = tabs[safeIdx];

  return (
    <div className="a2ui-tabs">
      <div className="a2ui-tablist" role="tablist">
        {tabs.map((tab, idx) => (
          <button
            key={`${tab.childId}-${idx}`}
            id={`${baseId}-tab-${idx}`}
            type="button"
            role="tab"
            aria-selected={idx === safeIdx}
            aria-controls={`${baseId}-panel-${idx}`}
            className={`a2ui-tab-btn ${idx === safeIdx ? "active" : ""}`}
            onClick={() => setActiveIdx(idx)}
            onKeyDown={(e) => {
              if (e.key === "ArrowRight") setActiveIdx((idx + 1) % tabs.length);
              if (e.key === "ArrowLeft") setActiveIdx((idx - 1 + tabs.length) % tabs.length);
            }}
          >
            {tab.title}
          </button>
        ))}
      </div>
      {currentTab && (
        <div
          id={`${baseId}-panel-${safeIdx}`}
          role="tabpanel"
          aria-labelledby={`${baseId}-tab-${safeIdx}`}
          className="a2ui-tabpanel"
        >
          {renderNode(currentTab.childId, depth + 1, seen)}
        </div>
      )}
    </div>
  );
};

interface SurfaceViewProps {
  surface: A2UISurface;
  disabled: boolean;
  onUserAction?: ((formattedMessage: string, payload: A2UIUserActionPayload) => void) | undefined;
}

function findFirstInvalidRequiredId(surface: A2UISurface, model: A2UIRecord): string | undefined {
  for (const node of Object.values(surface.components)) {
    if (node.kind !== "TextField") continue;
    if (!(readBool(node.props["required"]) ?? false)) continue;
    const rawVal = resolveA2UIValue(node.props["value"] ?? node.props["text"], model);
    const valStr = typeof rawVal === "string" || typeof rawVal === "number" ? String(rawVal) : "";
    if (!valStr.trim()) return node.id;
  }
  return undefined;
}

const A2UISurfaceView: React.FC<SurfaceViewProps> = ({ surface, disabled, onUserAction }) => {
  const [dataModel, setDataModel] = useState<A2UIRecord>(() => surface.dataModel);
  const [submittedLabel, setSubmittedLabel] = useState<string | null>(null);
  const [validationTriggered, setValidationTriggered] = useState(false);
  const inputRefs = useRef<Map<string, HTMLElement>>(new Map());
  const surfaceModelKey = useMemo(() => JSON.stringify(surface.dataModel), [surface.dataModel]);
  const prevKeyRef = useRef(surfaceModelKey);
  if (prevKeyRef.current !== surfaceModelKey) {
    prevKeyRef.current = surfaceModelKey;
    setDataModel(surface.dataModel);
  }

  const registerInputRef = useCallback((id: string, el: HTMLElement | null) => {
    if (el) inputRefs.current.set(id, el);
    else inputRefs.current.delete(id);
  }, []);

  const handleUpdateData = useCallback((path: string, value: unknown) => {
    setDataModel((prev) => setA2UIDataPath(prev, path, value));
  }, []);

  const handleTriggerAction = useCallback(
    (node: A2UIComponentNode, label: string) => {
      if (disabled || !onUserAction) return;
      const invalidId = findFirstInvalidRequiredId(surface, dataModel);
      if (invalidId) {
        setValidationTriggered(true);
        inputRefs.current.get(invalidId)?.focus();
        return;
      }
      const actionSpec = node.action ?? { name: node.id, context: {} };
      const payload: A2UIUserActionPayload = {
        name: actionSpec.name,
        surfaceId: surface.surfaceId,
        sourceComponentId: node.id,
        timestamp: new Date().toISOString(),
        context: resolveActionContext(actionSpec.context, dataModel),
        dataModel,
      };
      const displayLabel = actionSpec.userMessage?.trim() || label;
      setSubmittedLabel(displayLabel);
      onUserAction(formatA2UIUserActionMessage(displayLabel, payload), payload);
    },
    [dataModel, disabled, onUserAction, surface]
  );

  const renderNode = (id: string, depth: number, seen: Set<string>): React.ReactNode => {
    if (depth > MAX_RENDER_DEPTH || seen.has(id)) return null;
    const node = surface.components[id];
    if (!node) return null;
    const nextSeen = new Set(seen);
    nextSeen.add(id);
    const children = resolveChildIds(node).map((cid) => (
      <React.Fragment key={cid}>{renderNode(cid, depth + 1, nextSeen)}</React.Fragment>
    ));
    if (node.kind === "Tabs") {
      return (
        <A2UITabsNode
          node={node}
          surface={surface}
          dataModel={dataModel}
          renderNode={renderNode}
          depth={depth}
          seen={nextSeen}
        />
      );
    }
    const shared: A2UIInputProps = {
      node,
      dataModel,
      onUpdateData: handleUpdateData,
      onTriggerAction: handleTriggerAction,
      disabled,
      validationTriggered,
      registerInputRef,
    };
    return renderLeafOrContainerNode(node, surface, children, shared, Boolean(onUserAction));
  };

  return (
    <form
      className="a2ui-surface"
      data-surface-id={surface.surfaceId}
      onSubmit={(e) => e.preventDefault()}
    >
      {renderNode(surface.root, 0, new Set())}
      {submittedLabel && (
        <div className="a2ui-submitted-status" role="status">
          <IconCheckCircle />
          <span>送信済み: {submittedLabel}</span>
        </div>
      )}
    </form>
  );
};

function renderLeafOrContainerNode(
  node: A2UIComponentNode,
  surface: A2UISurface,
  children: React.ReactNode,
  shared: A2UIInputProps,
  canTrigger: boolean
): React.ReactNode {
  const { dataModel } = shared;
  if (node.kind === "Column") return <div className="a2ui-col">{children}</div>;
  if (node.kind === "Row") return <div className="a2ui-row">{children}</div>;
  if (node.kind === "List") return <div className="a2ui-list">{children}</div>;
  if (node.kind === "Divider") return <hr className="a2ui-divider" />;
  if (node.kind === "Card") {
    const title = resolveA2UIText(node.props["title"], dataModel);
    return (
      <section className="a2ui-card">
        {title && <div className="a2ui-card-title">{title}</div>}
        <div className="a2ui-card-body">{children}</div>
      </section>
    );
  }
  if (node.kind === "Button") {
    const label = getButtonLabel(node, surface, dataModel);
    const variant = readStr(node.props["variant"]) ?? "secondary";
    return (
      <button
        type="button"
        className={`a2ui-btn variant-${variant}`}
        disabled={shared.disabled || !canTrigger}
        onClick={() => shared.onTriggerAction(node, label)}
      >
        {label}
      </button>
    );
  }
  return renderDisplayOrInputNode(shared);
}

function renderDisplayOrInputNode(shared: A2UIInputProps): React.ReactNode {
  const { node, dataModel } = shared;
  if (node.kind === "Text") return <A2UITextControl node={node} dataModel={dataModel} />;
  if (node.kind === "Badge") return <A2UIBadgeControl node={node} dataModel={dataModel} />;
  if (node.kind === "KeyValue") return <A2UIKeyValueControl node={node} dataModel={dataModel} />;
  if (node.kind === "ProgressBar") return <A2UIProgressControl node={node} dataModel={dataModel} />;
  if (node.kind === "TextField") return <A2UITextFieldControl {...shared} />;
  if (node.kind === "CheckBox") return <A2UICheckBoxControl {...shared} />;
  if (node.kind === "ChoicePicker") return <A2UIChoicePickerControl {...shared} />;
  if (node.kind === "Slider") return <A2UISliderControl {...shared} />;
  return null;
}

export const A2UISurfaceRenderer: React.FC<A2UISurfaceRendererProps> = React.memo(
  ({ rawBlock, isStreaming, disabled, onUserAction }) => {
    const parsed = useMemo(() => parseA2UIBlock(rawBlock), [rawBlock]);
    if (parsed.surfaces.length === 0) {
      if (isStreaming) {
        return <div className="a2ui-streaming-skeleton">UI を構築中...</div>;
      }
      return (
        <pre className="md-code-pre">
          <code>{rawBlock}</code>
        </pre>
      );
    }
    return (
      <div className="a2ui-surface-stack">
        {parsed.surfaces.map((surface) => (
          <A2UISurfaceView
            key={surface.surfaceId}
            surface={surface}
            disabled={Boolean(disabled || isStreaming)}
            onUserAction={onUserAction}
          />
        ))}
      </div>
    );
  }
);

export const A2UIActionReceiptView: React.FC<{ rawBlock: string }> = React.memo(({ rawBlock }) => {
  const receipt = useMemo(() => parseA2UIActionBlock(rawBlock), [rawBlock]);
  if (!receipt) return null;
  const ctxEntries = Object.entries(receipt.payload.context).slice(0, 4);
  return (
    <div className="a2ui-action-receipt">
      <IconCheckCircle />
      <span className="a2ui-action-receipt-name">{receipt.label}</span>
      {ctxEntries.length > 0 && (
        <span className="a2ui-action-receipt-meta">
          {ctxEntries.map(([k, v]) => `${k}: ${String(v)}`).join(" · ")}
        </span>
      )}
    </div>
  );
});
