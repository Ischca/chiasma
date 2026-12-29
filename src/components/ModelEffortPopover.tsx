import React, {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import type {
  AgentKind,
  AgentModelSpec,
  ExecutionConfig,
  ExecutionMode,
  ProviderAuthQuotaStatus,
  ReasoningEffort,
} from "../types/kanban";
import {
  UNIFIED_MODEL_CATALOG,
  getEffortShortLabel,
  getModelSpecById,
  normalizeEffortForSpec,
} from "../lib/modelCatalog";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  computeFlyoutPosition,
  type FlyoutPlacement,
} from "../lib/flyoutPosition";
import { useDismissPopover } from "../lib/useDismissPopover";
import { isImeComposingEvent } from "../lib/ime";
import { IconCheck } from "./Icons";

export type ExecutionRoleTarget = "planner" | "subagent";

type PopoverView =
  | { kind: "root" }
  | { kind: "model_effort"; modelId: string }
  | { kind: "orchestrator" }
  | { kind: "subagent" }
  | { kind: "role_model"; role: ExecutionRoleTarget; returnTo: "orchestrator" | "subagent" };

type FlyoutTargetKey =
  | { kind: "orchestrator" }
  | { kind: "model_effort"; modelId: string }
  | { kind: "usage" };

type FlyoutTarget = FlyoutTargetKey & {
  preferredTop: number;
  top: number;
  left: number;
  placement: FlyoutPlacement;
};

const DEFAULT_FLYOUT_WIDTH: Record<FlyoutTargetKey["kind"], number> = {
  model_effort: 260,
  usage: 288,
  orchestrator: 304,
};

const FLYOUT_OPEN_DELAY_MS = 100;
const FLYOUT_CLOSE_GRACE_MS = 160;

export interface ModelEffortPopoverProps {
  currentModelId: string;
  currentEffort: ReasoningEffort;
  fallbackAgent?: AgentKind | undefined;
  providerStatuses?: ProviderAuthQuotaStatus[] | undefined;
  onSelectModel: (modelId: string, effort?: ReasoningEffort) => void;
  onSelectCustomModelId?: ((modelId: string, agentHint?: AgentKind) => void) | undefined;
  onRequestCliUpdate?: ((agent: AgentKind) => void) | undefined;
  onSelectEffort?: ((effort: ReasoningEffort) => void) | undefined;
  onClose: () => void;
  onOpenUsageSettings?: (() => void) | undefined;
  onRefreshProviders?: (() => Promise<void> | void) | undefined;
  onClearCooldown?: ((agent?: AgentKind, model?: string) => Promise<void> | void) | undefined;
  extraStyle?: React.CSSProperties | undefined;
  executionConfig?: ExecutionConfig | undefined;
  onChangeExecutionMode?: ((mode: ExecutionMode) => void) | undefined;
  onSelectExecutionRoleModel?: ((
    role: ExecutionRoleTarget,
    modelId: string
  ) => void) | undefined;
  onSelectExecutionRoleEffort?: ((
    role: ExecutionRoleTarget,
    effort: ReasoningEffort
  ) => void) | undefined;
}

type ProviderFilter = "all" | AgentKind;

const PROVIDER_TABS: Array<{ id: ProviderFilter; label: string }> = [
  { id: "all", label: "すべて" },
  { id: "codex", label: "OpenAI" },
  { id: "claude_code", label: "Anthropic" },
  { id: "antigravity", label: "Google" },
];

const TIER_RANK: Record<NonNullable<AgentModelSpec["tier"]>, number> = {
  flagship: 0,
  balanced: 1,
  lightweight: 2,
};

const IconChevronRight: React.FC = () => (
  <svg
    width="14"
    height="14"
    viewBox="0 0 20 20"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M7.5 5 12.5 10l-5 5" />
  </svg>
);

const IconChevronLeft: React.FC = () => (
  <svg
    width="14"
    height="14"
    viewBox="0 0 20 20"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M12.5 5 7.5 10l5 5" />
  </svg>
);

const IconSubagentNodes: React.FC = () => (
  <svg
    width="14"
    height="14"
    viewBox="0 0 20 20"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <circle cx="10" cy="4.5" r="2.2" />
    <circle cx="4.5" cy="15" r="2.2" />
    <circle cx="15.5" cy="15" r="2.2" />
    <path d="M8.8 6.4 5.7 13.1M11.2 6.4l3.1 6.7M6.7 15h6.6" />
  </svg>
);

const IconGauge: React.FC = () => (
  <svg
    width="14"
    height="14"
    viewBox="0 0 20 20"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M3.5 13.5a7 7 0 1 1 13 0" />
    <path d="M10 11l3-3.5" />
    <circle cx="10" cy="12" r="1.2" />
  </svg>
);

function sortFlatModels(models: AgentModelSpec[]): AgentModelSpec[] {
  return [...models].sort((a, b) => {
    const aNative = a.isOrchestrator || a.id.includes("orchestrator") ? 1 : 0;
    const bNative = b.isOrchestrator || b.id.includes("orchestrator") ? 1 : 0;
    if (aNative !== bNative) return aNative - bNative;
    const aTier = TIER_RANK[a.tier];
    const bTier = TIER_RANK[b.tier];
    return aTier - bTier;
  });
}

const PROVIDER_FALLBACK_ORDER: Array<{ id: AgentKind; label: string }> = [
  { id: "claude_code", label: "Claude Code" },
  { id: "codex", label: "OpenAI Codex" },
  { id: "antigravity", label: "Google Antigravity" },
];

function formatResetClockJa(epoch?: number | null): string {
  if (!epoch || !Number.isFinite(epoch)) return "";
  const date = new Date(epoch * 1000);
  if (Number.isNaN(date.getTime())) return "";
  return `${date.toLocaleTimeString("ja-JP", { hour: "2-digit", minute: "2-digit" })}回復`;
}

function resolveCooldownEpoch(
  status: ProviderAuthQuotaStatus,
  nowSec: number
): number | undefined {
  if (typeof status.cooldown_until_epoch === "number" && status.cooldown_until_epoch > nowSec) {
    return status.cooldown_until_epoch;
  }
  if (
    typeof status.resets_at_epoch === "number" &&
    status.resets_at_epoch > nowSec &&
    status.remaining_percent === 0
  ) {
    return status.resets_at_epoch;
  }
  return undefined;
}

function getCooldownHealth(
  status: ProviderAuthQuotaStatus,
  modelId: string | undefined,
  nowSec: number
): { state: "cooldown"; label: string } | null {
  const modelExhausted = Boolean(modelId && status.exhausted_models?.includes(modelId));
  const cooldownEpoch = resolveCooldownEpoch(status, nowSec);
  const inCooldown =
    modelExhausted ||
    status.status_level === "cooldown" ||
    Boolean(cooldownEpoch) ||
    status.remaining_percent === 0;
  if (!inCooldown) return null;
  const resetText = formatResetClockJa(cooldownEpoch ?? status.resets_at_epoch);
  return {
    state: "cooldown",
    label: resetText ? `制限中 · ${resetText}` : "制限中",
  };
}

function getProviderHealth(
  status: ProviderAuthQuotaStatus | undefined,
  modelId: string | undefined,
  nowSec: number
): { state: "cooldown" | "low" | "healthy" | "auth_required"; label: string } {
  if (!status) return { state: "healthy", label: "" };
  if (!status.logged_in || status.status_level === "auth_required") {
    return { state: "auth_required", label: "未ログイン" };
  }
  const cooldown = getCooldownHealth(status, modelId, nowSec);
  if (cooldown) return cooldown;
  const pct = typeof status.remaining_percent === "number" ? status.remaining_percent : null;
  if (status.status_level === "low" || (pct !== null && pct <= 15)) {
    return {
      state: "low",
      label: pct !== null ? `残り${pct}%` : "残り少",
    };
  }
  return { state: "healthy", label: "" };
}

function isExecutionRoleTarget(value: string | undefined): value is ExecutionRoleTarget {
  return value === "planner" || value === "subagent";
}

export const ModelEffortPopover: React.FC<ModelEffortPopoverProps> = ({
  currentModelId,
  currentEffort,
  fallbackAgent,
  providerStatuses,
  onSelectModel,
  onSelectCustomModelId,
  onRequestCliUpdate,
  onClose,
  onOpenUsageSettings,
  onRefreshProviders,
  onClearCooldown,
  extraStyle,
  executionConfig,
  onChangeExecutionMode,
  onSelectExecutionRoleModel,
  onSelectExecutionRoleEffort,
// eslint-disable-next-line complexity -- 大規模既存モデル選択ポップオーバーコンポーネントのため段階的に分割予定
}) => {
  const [view, setView] = useState<PopoverView>({ kind: "root" });
  const [providerFilter, setProviderFilter] = useState<ProviderFilter>("all");
  const [modelSearchQuery, setModelSearchQuery] = useState("");
  const [flyout, setFlyout] = useState<FlyoutTarget | null>(null);
  const [clearingAgent, setClearingAgent] = useState<AgentKind | null>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const flyoutRef = useRef<HTMLDivElement>(null);
  const openTimerRef = useRef<number | null>(null);
  const closeTimerRef = useRef<number | null>(null);

  useDismissPopover(true, [popoverRef, flyoutRef], onClose, {
    preserveNonEmptyInputOnEscape: true,
  });

  const hasExecutionIntegration = Boolean(
    executionConfig && onChangeExecutionMode
  );
  const executionMode: ExecutionMode =
    hasExecutionIntegration && executionConfig?.mode === "orchestrator"
      ? "orchestrator"
      : "standard";

  const clearFlyoutTimers = useCallback(() => {
    if (openTimerRef.current !== null) {
      window.clearTimeout(openTimerRef.current);
      openTimerRef.current = null;
    }
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  }, []);

  useEffect(() => clearFlyoutTimers, [clearFlyoutTimers]);

  useEffect(() => {
    clearFlyoutTimers();
    setFlyout(null);
  }, [view.kind, providerFilter, clearFlyoutTimers]);

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const popover = popoverRef.current;
    popover?.querySelector<HTMLElement>("button")?.focus();
    return () => {
      if (previous?.isConnected) previous.focus();
    };
  }, [view.kind]);

  const buildFlyoutTarget = (
    target: FlyoutTargetKey,
    rowEl: HTMLElement
  ): FlyoutTarget => {
    const rowRect = rowEl.getBoundingClientRect();
    const popoverRect = popoverRef.current?.getBoundingClientRect() ?? rowRect;
    const pos = computeFlyoutPosition({
      popoverRect,
      preferredTop: rowRect.top,
      flyoutWidth: DEFAULT_FLYOUT_WIDTH[target.kind],
      flyoutHeight: 0,
      viewportWidth: window.innerWidth,
      viewportHeight: window.innerHeight,
    });
    return {
      ...target,
      preferredTop: rowRect.top,
      top: pos.top,
      left: pos.left,
      placement: pos.placement,
    };
  };

  useLayoutEffect(() => {
    const flyoutEl = flyoutRef.current;
    const popoverEl = popoverRef.current;
    if (!flyout || !flyoutEl || !popoverEl) return;

    const syncFlyoutPosition = () => {
      const currentFlyout = flyoutRef.current;
      const currentPopover = popoverRef.current;
      if (!currentFlyout || !currentPopover) return;
      const popoverRect = currentPopover.getBoundingClientRect();
      const flyoutRect = currentFlyout.getBoundingClientRect();
      const next = computeFlyoutPosition({
        popoverRect,
        preferredTop: flyout.preferredTop,
        flyoutWidth: flyoutRect.width || DEFAULT_FLYOUT_WIDTH[flyout.kind],
        flyoutHeight: flyoutRect.height,
        viewportWidth: window.innerWidth,
        viewportHeight: window.innerHeight,
      });
      setFlyout((prev) => {
        if (
          !prev ||
          (prev.top === next.top &&
            prev.left === next.left &&
            prev.placement === next.placement)
        ) {
          return prev;
        }
        return {
          ...prev,
          top: next.top,
          left: next.left,
          placement: next.placement,
        };
      });
    };

    syncFlyoutPosition();
    window.addEventListener("resize", syncFlyoutPosition);
    return () => {
      window.removeEventListener("resize", syncFlyoutPosition);
    };
  }, [flyout]);

  const scheduleFlyoutOpen = (
    target: FlyoutTargetKey,
    rowEl: HTMLElement
  ) => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
    if (openTimerRef.current !== null) {
      window.clearTimeout(openTimerRef.current);
      openTimerRef.current = null;
    }

    const isSame =
      flyout !== null &&
      flyout.kind === target.kind &&
      (target.kind === "orchestrator" ||
        target.kind === "usage" ||
        (flyout.kind === "model_effort" && flyout.modelId === target.modelId));
    if (isSame) return;

    openTimerRef.current = window.setTimeout(() => {
      openTimerRef.current = null;
      setFlyout(buildFlyoutTarget(target, rowEl));
    }, FLYOUT_OPEN_DELAY_MS);
  };

  const scheduleFlyoutClose = () => {
    if (openTimerRef.current !== null) {
      window.clearTimeout(openTimerRef.current);
      openTimerRef.current = null;
    }
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
    }
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      setFlyout(null);
    }, FLYOUT_CLOSE_GRACE_MS);
  };

  const cancelFlyoutClose = () => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  };

  const standardSpec = getModelSpecById(
    executionConfig?.standard.modelId ?? currentModelId,
    executionConfig?.standard.agent ?? fallbackAgent
  );
  const standardEffort = normalizeEffortForSpec(
    standardSpec,
    executionConfig?.standard.effort ?? currentEffort
  );

  const plannerSpec = getModelSpecById(
    executionConfig?.orchestrator.planner.modelId ?? currentModelId,
    executionConfig?.orchestrator.planner.agent ?? fallbackAgent
  );
  const plannerEffort = normalizeEffortForSpec(
    plannerSpec,
    executionConfig?.orchestrator.planner.effort
  );
  const plannerEffShort = getEffortShortLabel(
    plannerEffort,
    plannerSpec.id,
    plannerSpec.agent
  );

  const subagentSpec = getModelSpecById(
    executionConfig?.subagent.modelId,
    executionConfig?.subagent.agent ?? "antigravity"
  );
  const subagentEffort = normalizeEffortForSpec(
    subagentSpec,
    executionConfig?.subagent.effort
  );
  const subagentEffShort = getEffortShortLabel(
    subagentEffort,
    subagentSpec.id,
    subagentSpec.agent
  );

  const distinctProviders = new Set(UNIFIED_MODEL_CATALOG.map((m) => m.agent));
  const showProviderFilter = distinctProviders.size > 1;

  const visibleModels = (() => {
    const base =
      providerFilter === "all"
        ? sortFlatModels(UNIFIED_MODEL_CATALOG)
        : UNIFIED_MODEL_CATALOG.filter((m) => m.agent === providerFilter);
    const q = modelSearchQuery.trim().toLowerCase();
    if (!q) return base;
    return base.filter(
      (m) =>
        m.label.toLowerCase().includes(q) ||
        m.shortLabel.toLowerCase().includes(q) ||
        m.id.toLowerCase().includes(q) ||
        m.agent.toLowerCase().includes(q)
    );
  })();

  const getRovingItems = (container: HTMLElement | null): HTMLButtonElement[] => {
    if (!container) return [];
    const selector =
      ".codex-model-row-main, .codex-model-footer-row, .codex-model-flyout-item, .codex-submenu-model-btn, .codex-effort-pill-btn";
    return Array.from(container.querySelectorAll<HTMLButtonElement>(selector)).filter(
      (btn) => {
        if (btn.disabled) return false;
        if (container === popoverRef.current && flyoutRef.current?.contains(btn)) {
          return false;
        }
        return true;
      }
    );
  };

  const focusFlyoutFirstItem = () => {
    window.requestAnimationFrame(() => {
      const first = getRovingItems(flyoutRef.current)[0];
      first?.focus();
    });
  };

  const handleArrowVerticalKey = (
    event: React.KeyboardEvent<HTMLDivElement>,
    activeEl: HTMLElement | null,
    inFlyout: boolean
  ) => {
    const container = inFlyout ? flyoutRef.current : popoverRef.current;
    const items = getRovingItems(container);
    if (items.length === 0) return;
    event.preventDefault();
    const idx = activeEl instanceof HTMLButtonElement ? items.indexOf(activeEl) : -1;
    const delta = event.key === "ArrowDown" ? 1 : -1;
    const nextIdx =
      idx === -1
        ? delta > 0
          ? 0
          : items.length - 1
        : (idx + delta + items.length) % items.length;
    items[nextIdx]?.focus();
  };

  const handleArrowRightKey = (
    event: React.KeyboardEvent<HTMLDivElement>,
    activeEl: HTMLElement | null,
    inFlyout: boolean
  // eslint-disable-next-line complexity -- ルート/フライアウト/サブビュー間のキーボードナビゲーション分岐のため許容
  ) => {
    if (activeEl?.classList.contains("codex-model-filter-pill")) return;
    if (view.kind === "root" && !inFlyout && activeEl) {
      const flyoutKind = activeEl.dataset["flyoutKind"];
      const flyoutModel = activeEl.dataset["flyoutModel"];
      const rowEl = activeEl.closest<HTMLElement>(".codex-model-row");
      if (flyoutKind === "orchestrator" && rowEl) {
        event.preventDefault();
        clearFlyoutTimers();
        setFlyout(buildFlyoutTarget({ kind: "orchestrator" }, rowEl));
        focusFlyoutFirstItem();
        return;
      }
      if (flyoutKind === "usage" && rowEl) {
        event.preventDefault();
        clearFlyoutTimers();
        setFlyout(buildFlyoutTarget({ kind: "usage" }, rowEl));
        focusFlyoutFirstItem();
        return;
      }
      if (flyoutKind === "model_effort" && flyoutModel && rowEl) {
        event.preventDefault();
        clearFlyoutTimers();
        setFlyout(
          buildFlyoutTarget({ kind: "model_effort", modelId: flyoutModel }, rowEl)
        );
        focusFlyoutFirstItem();
        return;
      }
      if (activeEl.dataset["subview"] === "subagent") {
        event.preventDefault();
        setView({ kind: "subagent" });
        return;
      }
    } else if (
      (view.kind === "orchestrator" || view.kind === "subagent") &&
      isExecutionRoleTarget(activeEl?.dataset["role"])
    ) {
      const role = activeEl.dataset["role"];
      if (!isExecutionRoleTarget(role)) return;
      event.preventDefault();
      setView({ kind: "role_model", role, returnTo: view.kind });
    }
  };

  // eslint-disable-next-line complexity -- 上下左右キーのディスパッチ処理のため許容
  const handleKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (isImeComposingEvent(event)) return;
    const activeEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const inFlyout = Boolean(activeEl && flyoutRef.current?.contains(activeEl));

    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      handleArrowVerticalKey(event, activeEl, inFlyout);
      return;
    }

    if (event.key === "ArrowRight") {
      handleArrowRightKey(event, activeEl, inFlyout);
      return;
    }

    if (event.key === "ArrowLeft") {
      if (activeEl?.classList.contains("codex-model-filter-pill")) return;
      if (inFlyout && flyout) {
        event.preventDefault();
        const selector =
          flyout.kind === "orchestrator"
            ? '[data-flyout-kind="orchestrator"]'
            : flyout.kind === "usage"
              ? '[data-flyout-kind="usage"]'
              : `[data-flyout-model="${CSS.escape(flyout.modelId)}"]`;
        clearFlyoutTimers();
        setFlyout(null);
        popoverRef.current?.querySelector<HTMLElement>(selector)?.focus();
        return;
      }
      if (view.kind === "role_model") {
        event.preventDefault();
        setView({ kind: view.returnTo });
      } else if (view.kind !== "root") {
        event.preventDefault();
        setView({ kind: "root" });
      }
    }
  };

  const renderProviderFilterStrip = () => {
    if (!showProviderFilter) return null;
    return (
      <div
        className="codex-model-filter-strip"
        role="group"
        aria-label="プロバイダーで絞り込み"
      >
        {PROVIDER_TABS.filter(
          (t) => t.id === "all" || distinctProviders.has(t.id)
        ).map((tab) => {
          const active = providerFilter === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              aria-pressed={active}
              className={`codex-model-filter-pill${active ? " active" : ""}`}
              onClick={() => setProviderFilter(tab.id)}
            >
              {tab.label}
            </button>
          );
        })}
      </div>
    );
  };

  const renderRoleConfigSection = (
    role: ExecutionRoleTarget,
    roleTitle: string,
    spec: AgentModelSpec,
    effort: ReasoningEffort,
    returnTo: "orchestrator" | "subagent"
  ) => (
    <div className="codex-submenu-section" role="group" aria-label={roleTitle}>
      <div className="codex-submenu-label">{roleTitle}</div>
      <button
        type="button"
        data-role={role}
        className="codex-submenu-model-btn"
        onClick={() => {
          clearFlyoutTimers();
          setFlyout(null);
          setView({ kind: "role_model", role, returnTo });
        }}
      >
        <span className="codex-submenu-model-name">{spec.label}</span>
        <span className="codex-submenu-model-chevron">
          <IconChevronRight />
        </span>
      </button>
      <div
        className="codex-effort-pill-row"
        role="group"
        aria-label={`${roleTitle}の推論強度`}
      >
        {spec.effortOptions.map((opt) => {
          const active = effort === opt.id;
          return (
            <button
              key={opt.id}
              type="button"
              aria-pressed={active}
              title={opt.description}
              className={`codex-effort-pill-btn${active ? " active" : ""}`}
              onClick={() => onSelectExecutionRoleEffort?.(role, opt.id)}
            >
              {opt.shortLabel || opt.label}
            </button>
          );
        })}
      </div>
    </div>
  );

  const handleClearProviderCooldown = async (agent: AgentKind) => {
    if (clearingAgent) return;
    setClearingAgent(agent);
    try {
      if (onClearCooldown) {
        await onClearCooldown(agent);
      } else {
        await apiFetch(`${BRIDGE_BASE_URL}/api/providers/clear-cooldown`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ agent }),
        });
        await onRefreshProviders?.();
      }
    } catch {
      // ignore transient network errors inside popover
    } finally {
      setClearingAgent(null);
    }
  };

  const renderFlyout = () => {
    if (view.kind !== "root" || !flyout) return null;

    const placementClass =
      flyout.placement === "right" ? " is-placement-right" : "";
    const flyoutStyle: React.CSSProperties = {
      top: flyout.top,
      left: flyout.left,
    };
    const renderInPortal = (node: React.ReactElement) =>
      typeof document === "undefined" ? node : createPortal(node, document.body);

    if (flyout.kind === "usage") {
      const nowSec = Math.floor(Date.now() / 1000);
      const rows = PROVIDER_FALLBACK_ORDER.map(({ id, label }) => {
        const status = providerStatuses?.find((p) => p.id === id);
        const health = getProviderHealth(status, undefined, nowSec);
        const pct =
          typeof status?.remaining_percent === "number"
            ? Math.max(0, Math.min(100, status.remaining_percent))
            : status?.logged_in
              ? 100
              : 0;
        const resetLabel = formatResetClockJa(
          status?.cooldown_until_epoch ?? status?.resets_at_epoch
        );
        return { id, label: status?.display_name || label, status, health, pct, resetLabel };
      });
      const readyCount = rows.filter(
        (r) => r.status?.logged_in && r.status.available && r.health.state !== "cooldown"
      ).length;

      return renderInPortal(
        <div
          ref={flyoutRef}
          className={`codex-model-flyout is-usage${placementClass}`}
          data-placement={flyout.placement}
          style={flyoutStyle}
          role="dialog"
          aria-label="プロバイダー利用状況"
          onMouseEnter={cancelFlyoutClose}
          onMouseLeave={scheduleFlyoutClose}
          onClick={(e) => e.stopPropagation()}
        >
          <div className="codex-model-flyout-header">
            <span className="codex-model-flyout-title">プロバイダー利用状況</span>
            <span className="codex-model-flyout-subtitle">フェイルオーバー待機: {readyCount}/3</span>
          </div>
          <div className="codex-usage-flyout-list">
            {rows.map(({ id, label, status, health, pct, resetLabel }) => {
              const badgeText =
                health.state === "cooldown"
                  ? "制限中"
                  : health.state === "low"
                    ? `残り${pct}%`
                    : health.state === "auth_required"
                      ? "未ログイン"
                      : status
                        ? `利用可 · ${pct}%`
                        : "確認中";
              return (
                <div key={id} className={`codex-usage-provider-row is-${health.state}`}>
                  <div className="codex-usage-provider-head">
                    <span className="codex-usage-provider-name">{label}</span>
                    <span className={`codex-usage-status-pill is-${health.state}`}>
                      {badgeText}
                    </span>
                  </div>
                  <div className="codex-usage-bar-track" aria-hidden="true">
                    <div
                      className={`codex-usage-bar-fill is-${health.state}`}
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                  <div className="codex-usage-provider-meta">
                    <span>
                      {resetLabel
                        ? resetLabel
                        : status?.usage_summary || (status?.logged_in ? "制限なし" : "CLIログインが必要")}
                    </span>
                    {health.state === "cooldown" && (
                      <button
                        type="button"
                        className="codex-usage-clear-btn"
                        disabled={clearingAgent === id}
                        onClick={() => void handleClearProviderCooldown(id)}
                      >
                        {clearingAgent === id ? "確認中..." : "再確認"}
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      );
    }

    if (flyout.kind === "model_effort") {
      const spec = getModelSpecById(flyout.modelId, fallbackAgent);
      const isThisModelActive = hasExecutionIntegration
        ? executionMode === "standard" && standardSpec.id === spec.id
        : standardSpec.id === spec.id;

      return renderInPortal(
        <div
          ref={flyoutRef}
          className={`codex-model-flyout${placementClass}`}
          data-placement={flyout.placement}
          style={flyoutStyle}
          role="dialog"
          aria-label={`${spec.label}の推論強度`}
          onMouseEnter={cancelFlyoutClose}
          onMouseLeave={scheduleFlyoutClose}
          onClick={(e) => e.stopPropagation()}
        >
          <div className="codex-model-flyout-header">
            <span className="codex-model-flyout-title">{spec.label}</span>
            <span className="codex-model-flyout-subtitle">推論強度（強: 高精度・低速・高費用 / 弱: 高速・低費用）</span>
          </div>
          <div className="codex-model-flyout-list">
            {spec.effortOptions.map((opt) => {
              const isSelected =
                isThisModelActive && standardEffort === opt.id;
              const isRecommended =
                !isSelected && spec.defaultEffort === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  aria-pressed={isSelected}
                  className={`codex-model-flyout-item${
                    isSelected ? " active" : ""
                  }`}
                  onClick={() => {
                    onSelectModel(spec.id, opt.id);
                    onClose();
                  }}
                >
                  <span className="codex-model-flyout-item-main">
                    <span className="codex-model-flyout-item-label">
                      {opt.label}
                    </span>
                    <span className="codex-model-flyout-item-desc">
                      {opt.description}
                    </span>
                  </span>
                  <span className="codex-model-flyout-item-right">
                    {isRecommended && (
                      <span className="codex-model-row-pill">推奨</span>
                    )}
                    {isSelected && (
                      <span className="codex-model-row-check">
                        <IconCheck />
                      </span>
                    )}
                  </span>
                </button>
              );
            })}
          </div>
        </div>
      );
    }

    return renderInPortal(
      <div
        ref={flyoutRef}
        className={`codex-model-flyout is-orchestrator${placementClass}`}
        data-placement={flyout.placement}
        style={flyoutStyle}
        role="dialog"
        aria-label="オーケストレーター設定"
        onMouseEnter={cancelFlyoutClose}
        onMouseLeave={scheduleFlyoutClose}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="codex-model-flyout-header">
          <span className="codex-model-flyout-title">オーケストレーター設定</span>
        </div>
        <div className="codex-submenu-stack">
          {renderRoleConfigSection(
            "planner",
            "計画・レビュー用",
            plannerSpec,
            plannerEffort,
            "orchestrator"
          )}
          <div className="codex-model-menu-divider" />
          {renderRoleConfigSection(
            "subagent",
            "作業・サブエージェント",
            subagentSpec,
            subagentEffort,
            "orchestrator"
          )}
        </div>
        {executionMode !== "orchestrator" && (
          <>
            <div className="codex-model-menu-divider" />
            <div className="codex-model-menu-footer">
              <button
                type="button"
                className="codex-model-footer-row is-primary"
                onClick={() => {
                  onChangeExecutionMode?.("orchestrator");
                  onClose();
                }}
              >
                <span className="codex-model-footer-left">
                  <IconSubagentNodes />
                  <span className="codex-model-footer-label">
                    オーケストレーターに切替
                  </span>
                </span>
                <span className="codex-model-footer-chevron">
                  <IconChevronRight />
                </span>
              </button>
            </div>
          </>
        )}
      </div>
    );
  };

  const currentSummaryText =
    executionMode === "orchestrator"
      ? `現在（オーケストレーター）: 計画 ${plannerSpec.label} (${plannerEffShort}) / 実行 ${subagentSpec.label} (${subagentEffShort})`
      : `現在（標準）: ${standardSpec.label} · 推論 ${getEffortShortLabel(standardEffort, standardSpec.id, standardSpec.agent)}`;

  const handleSearchKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (isImeComposingEvent(e)) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      e.stopPropagation();
      getRovingItems(popoverRef.current)[0]?.focus();
    } else if (e.key === "Escape" && modelSearchQuery) {
      e.preventDefault();
      e.stopPropagation();
      setModelSearchQuery("");
    }
  };

  const showOrchestratorRow = hasExecutionIntegration && providerFilter === "all";
  const isOrchFlyoutOpen = flyout?.kind === "orchestrator";

  const renderRootView = () => (
    <>
      <div className="codex-model-menu-header">
        <span className="codex-model-menu-title">モデル</span>
        {renderProviderFilterStrip()}
      </div>

      <div
        className="codex-model-current-summary"
        data-testid="model-popover-current-summary"
      >
        {currentSummaryText}
      </div>

      <div className="codex-model-search-row">
        <input
          type="text"
          data-testid="model-popover-search"
          className="codex-model-search-input"
          placeholder="モデル名で絞り込み"
          value={modelSearchQuery}
          onChange={(e) => setModelSearchQuery(e.target.value)}
          onKeyDown={handleSearchKeyDown}
        />
      </div>

      <div className="codex-model-menu-list">
        {showOrchestratorRow && (
          <div
            className={`codex-model-row${
              executionMode === "orchestrator" ? " active" : ""
            }${isOrchFlyoutOpen ? " is-flyout-open" : ""}`}
            onMouseEnter={(e) =>
              scheduleFlyoutOpen({ kind: "orchestrator" }, e.currentTarget)
            }
            onMouseLeave={scheduleFlyoutClose}
          >
            <button
              type="button"
              data-flyout-kind="orchestrator"
              aria-pressed={executionMode === "orchestrator"}
              aria-expanded={isOrchFlyoutOpen}
              className="codex-model-row-main codex-orch-row-main"
              onClick={() => {
                if (executionMode === "orchestrator") {
                  setView({ kind: "orchestrator" });
                  return;
                }
                onChangeExecutionMode?.("orchestrator");
                onClose();
              }}
            >
              <span className="codex-model-row-name">オーケストレーター</span>
              <span
                className="codex-model-row-meta is-interactive"
                onClick={(e) => {
                  e.stopPropagation();
                  setView({ kind: "orchestrator" });
                }}
              >
                計画: {plannerSpec.label} {plannerEffShort} / 実行: {subagentSpec.label}{" "}
                {subagentEffShort}
              </span>
            </button>
            <div className="codex-model-row-actions">
              {executionMode === "orchestrator" && (
                <span className="codex-model-row-check">
                  <IconCheck />
                </span>
              )}
              <button
                type="button"
                className="codex-model-row-chevron"
                aria-label="オーケストレーター設定"
                title="オーケストレーターのモデル・推論量を設定"
                onClick={(e) => {
                  e.stopPropagation();
                  setView({ kind: "orchestrator" });
                }}
              >
                <IconChevronRight />
              </button>
            </div>
          </div>
        )}

        {visibleModels.length === 0 ? (
          modelSearchQuery.trim() ? (
            <div className="codex-model-row">
              <button
                type="button"
                data-testid="model-popover-use-custom-id"
                className="codex-model-row-main"
                onClick={() => {
                  const customId = modelSearchQuery.trim();
                  const hint = providerFilter !== "all" ? providerFilter : undefined;
                  if (onSelectCustomModelId) {
                    onSelectCustomModelId(customId, hint);
                  } else {
                    onSelectModel(customId);
                  }
                  onClose();
                }}
              >
                <span className="codex-model-row-name">この ID を使う</span>
                <span className="codex-model-row-meta">{modelSearchQuery.trim()}</span>
              </button>
            </div>
          ) : (
            <div className="codex-model-list-empty">一致するモデルなし</div>
          )
        ) : (
          (() => {
            const nowSec = Math.floor(Date.now() / 1000);
            // eslint-disable-next-line complexity -- モデル行ごとの選択状態・推論強度・クォータ表示算出のため許容
            return visibleModels.map((m) => {
            const isSelected = hasExecutionIntegration
              ? executionMode === "standard" && standardSpec.id === m.id
              : standardSpec.id === m.id;
            const hasMultipleEfforts = m.effortOptions.length > 1;
            const rowEffort = isSelected ? standardEffort : m.defaultEffort;
            const rowEffShort = getEffortShortLabel(rowEffort, m.id, m.agent);
            const isNativeOrch =
              Boolean(m.isOrchestrator) || m.id.includes("orchestrator");
            const isFlyoutOpen =
              flyout?.kind === "model_effort" && flyout.modelId === m.id;
            const providerStatus = providerStatuses?.find((p) => p.id === m.agent);
            const health = getProviderHealth(providerStatus, m.id, nowSec);
            const showInlineStatus = health.state === "cooldown" || health.state === "low";
            const requiresCliUpdate = m.requiresCliUpdate === true;

            return (
              <div
                key={m.id}
                className={`codex-model-row${isSelected ? " active" : ""}${
                  isFlyoutOpen ? " is-flyout-open" : ""
                }${requiresCliUpdate ? " is-disabled" : ""}`}
                onMouseEnter={
                  hasMultipleEfforts && !requiresCliUpdate
                    ? (e) =>
                        scheduleFlyoutOpen(
                          { kind: "model_effort", modelId: m.id },
                          e.currentTarget
                        )
                    : undefined
                }
                onMouseLeave={
                  hasMultipleEfforts && !requiresCliUpdate ? scheduleFlyoutClose : undefined
                }
              >
                <button
                  type="button"
                  disabled={requiresCliUpdate}
                  aria-disabled={requiresCliUpdate}
                  data-flyout-kind={
                    hasMultipleEfforts && !requiresCliUpdate ? "model_effort" : undefined
                  }
                  data-flyout-model={
                    hasMultipleEfforts && !requiresCliUpdate ? m.id : undefined
                  }
                  aria-pressed={isSelected}
                  aria-expanded={hasMultipleEfforts && !requiresCliUpdate ? isFlyoutOpen : undefined}
                  className="codex-model-row-main"
                  onClick={() => {
                    if (requiresCliUpdate) return;
                    if (isSelected && hasMultipleEfforts) {
                      setView({ kind: "model_effort", modelId: m.id });
                      return;
                    }
                    onSelectModel(m.id, rowEffort);
                    onClose();
                  }}
                >
                  <span className="codex-model-row-name">{m.label}</span>
                  <span
                    className={`codex-model-row-meta${
                      hasMultipleEfforts && !requiresCliUpdate ? " is-interactive" : ""
                    }`}
                    onClick={
                      hasMultipleEfforts && !requiresCliUpdate
                        ? (e) => {
                            e.stopPropagation();
                            setView({ kind: "model_effort", modelId: m.id });
                          }
                        : undefined
                    }
                  >
                    {rowEffShort}
                  </span>
                  {isNativeOrch && (
                    <span className="codex-model-row-pill">Native</span>
                  )}
                  {showInlineStatus && (
                    <span className={`codex-model-row-status is-${health.state}`}>
                      {health.label}
                    </span>
                  )}
                </button>
                <div className="codex-model-row-actions">
                  {requiresCliUpdate && (
                    <button
                      type="button"
                      className="codex-model-row-pill is-warn"
                      data-testid="model-requires-cli-update-badge"
                      style={onRequestCliUpdate ? { cursor: "pointer" } : undefined}
                      onClick={(e) => {
                        e.stopPropagation();
                        if (onRequestCliUpdate) {
                          onRequestCliUpdate(m.agent);
                          onClose();
                        }
                      }}
                    >
                      CLI の更新が必要
                    </button>
                  )}
                  {isSelected && (
                    <span className="codex-model-row-check">
                      <IconCheck />
                    </span>
                  )}
                  {hasMultipleEfforts && !requiresCliUpdate && (
                    <button
                      type="button"
                      className="codex-model-row-chevron"
                      aria-label={`${m.label}の推論強度を設定`}
                      title="推論強度を変更"
                      onClick={(e) => {
                        e.stopPropagation();
                        setView({ kind: "model_effort", modelId: m.id });
                      }}
                    >
                      <IconChevronRight />
                    </button>
                  )}
                </div>
              </div>
            );
          });
          })()
        )}
      </div>

      {(hasExecutionIntegration || onOpenUsageSettings) && (
        <>
          <div className="codex-model-menu-divider" />
          <div className="codex-model-menu-footer">
            {hasExecutionIntegration && (
              <button
                type="button"
                data-subview="subagent"
                className="codex-model-footer-row"
                aria-label="サブエージェント設定"
                onClick={() => setView({ kind: "subagent" })}
              >
                <span className="codex-model-footer-left">
                  <IconSubagentNodes />
                  <span className="codex-model-footer-label">サブエージェント</span>
                  <span className="codex-model-row-meta">
                    {subagentSpec.shortLabel} {subagentEffShort}
                  </span>
                </span>
                <span className="codex-model-footer-chevron">
                  <IconChevronRight />
                </span>
              </button>
            )}
            {onOpenUsageSettings && (() => {
              const nowSec = Math.floor(Date.now() / 1000);
              const providersNeedingLogin =
                providerStatuses?.filter((p) => !p.logged_in) ?? [];
              const limitedCount =
                providerStatuses?.filter(
                  (p) => getProviderHealth(p, undefined, nowSec).state === "cooldown"
                ).length ?? 0;
              return (
                <button
                  type="button"
                  data-flyout-kind="usage"
                  className={`codex-model-footer-row${
                    flyout?.kind === "usage" ? " is-flyout-open" : ""
                  }`}
                  aria-label="利用状況を見る"
                  onMouseEnter={(e) =>
                    scheduleFlyoutOpen({ kind: "usage" }, e.currentTarget)
                  }
                  onMouseLeave={scheduleFlyoutClose}
                  onClick={(e) => {
                    e.stopPropagation();
                    onOpenUsageSettings();
                  }}
                >
                  <span className="codex-model-footer-left">
                    <IconGauge />
                    <span className="codex-model-footer-label">利用状況を見る</span>
                    {limitedCount > 0 ? (
                      <span className="codex-model-row-status is-cooldown">
                        制限中 {limitedCount}
                      </span>
                    ) : (
                      providersNeedingLogin.length > 0 && (
                        <span
                          className="codex-model-row-meta"
                          title={providersNeedingLogin
                            .map((p) => p.display_name || p.id)
                            .join(" / ")}
                        >
                          未ログインあり
                        </span>
                      )
                    )}
                  </span>
                  <span className="codex-model-footer-chevron">
                    <IconChevronRight />
                  </span>
                </button>
              );
            })()}
          </div>
        </>
      )}
    </>
  );

  const renderModelEffortView = (modelId: string) => {
    const spec = getModelSpecById(modelId, fallbackAgent);
    const isThisModelActive = hasExecutionIntegration
      ? executionMode === "standard" && standardSpec.id === spec.id
      : standardSpec.id === spec.id;
    return (
      <>
        <div className="codex-model-list-header-row">
          <button
            type="button"
            className="codex-model-list-back-btn"
            onClick={() => setView({ kind: "root" })}
            aria-label="戻る"
          >
            <IconChevronLeft />
          </button>
          <div className="codex-model-menu-title">{spec.label}</div>
        </div>
        <div className="codex-model-menu-list">
          {spec.effortOptions.map((opt) => {
            const isSelected =
              isThisModelActive && standardEffort === opt.id;
            const isRecommended = !isSelected && spec.defaultEffort === opt.id;
            return (
              <div
                key={opt.id}
                className={`codex-model-row${isSelected ? " active" : ""}`}
              >
                <button
                  type="button"
                  aria-pressed={isSelected}
                  className="codex-model-row-main"
                  onClick={() => {
                    onSelectModel(spec.id, opt.id);
                    onClose();
                  }}
                >
                  <span className="codex-model-row-name">{opt.label}</span>
                  <span className="codex-model-row-meta">{opt.description}</span>
                  {isRecommended && (
                    <span className="codex-model-row-pill">推奨</span>
                  )}
                </button>
                <div className="codex-model-row-actions">
                  {isSelected && (
                    <span className="codex-model-row-check">
                      <IconCheck />
                    </span>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </>
    );
  };

  const renderOrchestratorView = () => (
    <>
      <div className="codex-model-list-header-row">
        <button
          type="button"
          className="codex-model-list-back-btn"
          onClick={() => setView({ kind: "root" })}
          aria-label="戻る"
        >
          <IconChevronLeft />
        </button>
        <div className="codex-model-menu-title">オーケストレーター設定</div>
      </div>

      <div className="codex-submenu-stack">
        {renderRoleConfigSection(
          "planner",
          "計画・レビュー用",
          plannerSpec,
          plannerEffort,
          "orchestrator"
        )}
        <div className="codex-model-menu-divider" />
        {renderRoleConfigSection(
          "subagent",
          "作業・サブエージェント",
          subagentSpec,
          subagentEffort,
          "orchestrator"
        )}
      </div>

      {executionMode !== "orchestrator" && (
        <>
          <div className="codex-model-menu-divider" />
          <div className="codex-model-menu-footer">
            <button
              type="button"
              className="codex-model-footer-row is-primary"
              onClick={() => {
                onChangeExecutionMode?.("orchestrator");
                onClose();
              }}
            >
              <span className="codex-model-footer-left">
                <IconSubagentNodes />
                <span className="codex-model-footer-label">
                  オーケストレーターに切替
                </span>
              </span>
              <span className="codex-model-footer-chevron">
                <IconChevronRight />
              </span>
            </button>
          </div>
        </>
      )}
    </>
  );

  const renderSubagentView = () => (
    <>
      <div className="codex-model-list-header-row">
        <button
          type="button"
          className="codex-model-list-back-btn"
          onClick={() => setView({ kind: "root" })}
          aria-label="戻る"
        >
          <IconChevronLeft />
        </button>
        <div className="codex-model-menu-title">サブエージェント</div>
      </div>

      <div className="codex-submenu-stack">
        {renderRoleConfigSection(
          "subagent",
          "委譲時のモデルと推論強度",
          subagentSpec,
          subagentEffort,
          "subagent"
        )}
      </div>
    </>
  );

  const renderRoleModelView = (
    role: ExecutionRoleTarget,
    returnTo: "orchestrator" | "subagent"
  ) => {
    const activeSpec = role === "subagent" ? subagentSpec : plannerSpec;
    return (
      <>
        <div className="codex-model-list-header-row">
          <button
            type="button"
            className="codex-model-list-back-btn"
            onClick={() => setView({ kind: returnTo })}
            aria-label="戻る"
          >
            <IconChevronLeft />
          </button>
          <div className="codex-model-menu-title">
            {role === "planner"
              ? "計画・レビュー用モデル"
              : "サブエージェント用モデル"}
          </div>
        </div>
        <div className="codex-model-menu-header">
          {renderProviderFilterStrip()}
        </div>
        <div className="codex-model-menu-list">
          {visibleModels.map((m) => {
            const isSelected = activeSpec.id === m.id;
            const isNativeOrch =
              Boolean(m.isOrchestrator) || m.id.includes("orchestrator");
            return (
              <div
                key={m.id}
                className={`codex-model-row${isSelected ? " active" : ""}`}
              >
                <button
                  type="button"
                  aria-pressed={isSelected}
                  className="codex-model-row-main"
                  onClick={() => {
                    onSelectExecutionRoleModel?.(role, m.id);
                    setView({ kind: returnTo });
                  }}
                >
                  <span className="codex-model-row-name">{m.label}</span>
                  {isNativeOrch && (
                    <span className="codex-model-row-pill">Native</span>
                  )}
                </button>
                <div className="codex-model-row-actions">
                  {isSelected && (
                    <span className="codex-model-row-check">
                      <IconCheck />
                    </span>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </>
    );
  };

  return (
    <div
      ref={popoverRef}
      role="dialog"
      aria-label="モデルを選択"
      onKeyDown={handleKeyDown}
      className="codex-inline-popover align-right codex-model-menu-card"
      style={extraStyle}
      onClick={(e) => e.stopPropagation()}
    >
      {view.kind === "root" && renderRootView()}
      {view.kind === "model_effort" && renderModelEffortView(view.modelId)}
      {view.kind === "orchestrator" && renderOrchestratorView()}
      {view.kind === "subagent" && renderSubagentView()}
      {view.kind === "role_model" &&
        renderRoleModelView(view.role, view.returnTo)}
      {renderFlyout()}
    </div>
  );
};
