import React, { useEffect, useState } from "react";
import {
  PR_AUTOPILOT_MERGE_CONDITIONS,
  PR_AUTOPILOT_MODE_OPTIONS,
  describePrAutopilot,
  describePrAutopilotBlock,
  formatCheckedAgo,
  prAutopilotModeLabel,
  type PrAutopilotBlock,
  type PrAutopilotDisplay,
} from "../lib/prAutopilotDisplay";
import type { PrAutopilotConfig, PrAutopilotMode } from "../types/kanban";
import { ConfirmDialog } from "./ConfirmDialog";
import { IconCheck, IconChevronDown } from "./Icons";

export interface PrAutopilotControlProps {
  config: PrAutopilotConfig | undefined;
  /** 修正・push・マージができない理由。なければ undefined。 */
  block?: PrAutopilotBlock | undefined;
  onChangeMode: (mode: PrAutopilotMode) => void;
}

function useNowMs(intervalMs: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), intervalMs);
    return () => clearInterval(id);
  }, [intervalMs]);
  return now;
}

const ModePopover: React.FC<{
  mode: PrAutopilotMode;
  onClose: () => void;
  onChoose: (mode: PrAutopilotMode) => void;
}> = ({ mode, onClose, onChoose }) => (
  <>
    <div className="popover-click-backdrop" onClick={onClose} />
    <div
      className="codex-inline-popover drop-down align-right pr-autopilot-popover"
      role="listbox"
      onClick={(e) => e.stopPropagation()}
    >
      {PR_AUTOPILOT_MODE_OPTIONS.map((o) => (
        <button
          key={o.mode}
          type="button"
          role="option"
          aria-selected={o.mode === mode}
          className={`codex-popover-option ${o.mode === mode ? "active" : ""}`}
          onClick={() => onChoose(o.mode)}
        >
          <span className="pr-autopilot-option-text">
            <span>{o.label}</span>
            <span className="codex-popover-option-sub">{o.hint}</span>
          </span>
          {o.mode === mode && (
            <span className="codex-check">
              <IconCheck />
            </span>
          )}
        </button>
      ))}
    </div>
  </>
);

const StatusLine: React.FC<{ display: PrAutopilotDisplay; ago: string | undefined }> = ({ display, ago }) => (
  <div className="pr-autopilot-status" data-testid="pr-autopilot-status">
    <span className={`pr-autopilot-dot ${display.tone}`} aria-hidden="true" />
    <span className="pr-autopilot-label">{display.label}</span>
    {display.detail && <span className="pr-autopilot-detail">{display.detail}</span>}
    {ago && <span className="pr-autopilot-ago">{ago}に確認</span>}
  </div>
);

export const PrAutopilotControl: React.FC<PrAutopilotControlProps> = ({ config, block, onChangeMode }) => {
  const [open, setOpen] = useState(false);
  const [confirmMerge, setConfirmMerge] = useState(false);
  const nowMs = useNowMs(30_000);
  const mode = config?.mode ?? "off";
  const display = describePrAutopilot({ config, block });
  const ago = mode === "off" ? undefined : formatCheckedAgo(config?.state.checkedAt, nowMs);
  const blockNote = block && (mode === "auto_fix" || mode === "auto_fix_merge") ? describePrAutopilotBlock(block) : undefined;

  const choose = (next: PrAutopilotMode) => {
    setOpen(false);
    if (next === mode) return;
    if (next === "auto_fix_merge") {
      setConfirmMerge(true);
      return;
    }
    onChangeMode(next);
  };

  return (
    <div className="pr-autopilot" data-testid="pr-autopilot" data-tone={display.tone}>
      <div className="pr-autopilot-row">
        <span className="pr-autopilot-title">PR 自動対応</span>
        <div className="codex-inline-popover-anchor">
          <button
            type="button"
            className="session-gh-menu-btn"
            data-testid="pr-autopilot-mode-trigger"
            aria-haspopup="listbox"
            aria-expanded={open}
            onClick={() => setOpen((prev) => !prev)}
          >
            <span>{prAutopilotModeLabel(mode)}</span>
            <IconChevronDown />
          </button>
          {open && <ModePopover mode={mode} onClose={() => setOpen(false)} onChoose={choose} />}
        </div>
      </div>
      {mode !== "off" && <StatusLine display={display} ago={ago} />}
      {blockNote && (
        <div className="pr-autopilot-note" data-testid="pr-autopilot-block">
          {blockNote}
        </div>
      )}
      <ConfirmDialog
        open={confirmMerge}
        title="自動修正とマージに切り替えますか"
        message="次の条件が揃うと、確認なしでマージします。マージは取り消しにくい操作です。"
        details={PR_AUTOPILOT_MERGE_CONDITIONS}
        confirmLabel="切り替える"
        onCancel={() => setConfirmMerge(false)}
        onConfirm={() => {
          setConfirmMerge(false);
          onChangeMode("auto_fix_merge");
        }}
      />
    </div>
  );
};
