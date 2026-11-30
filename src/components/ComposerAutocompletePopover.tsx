import React, { useEffect, useRef } from "react";
import { IconDiff, IconFile, IconSparkles, IconTerminal } from "./Icons";

export type ComposerAutocompleteKind = "@" | "/";

export interface AutocompleteTrigger {
  kind: ComposerAutocompleteKind;
  query: string;
  startIndex: number;
  endIndex: number;
  atPromptStart: boolean;
}

export interface AutocompleteItem {
  id: string;
  kind: "mention_agent" | "mention_diff" | "mention_file" | "slash_command";
  label: string;
  insertText: string;
  description?: string | undefined;
  badge?: string | undefined;
}

const SLASH_COMMANDS: AutocompleteItem[] = [
  { id: "slash-direct", kind: "slash_command", label: "/direct", insertText: "/direct ", description: "単一エージェントで直接実行", badge: "mode" },
  { id: "slash-orchestrator", kind: "slash_command", label: "/orchestrator", insertText: "/orchestrator ", description: "オーケストレータで分割実行", badge: "mode" },
  { id: "slash-goal", kind: "slash_command", label: "/goal", insertText: "/goal ", description: "連続Goalモードで実行", badge: "mode" },
  { id: "slash-auto", kind: "slash_command", label: "/auto", insertText: "/auto ", description: "自動承認モードに切替", badge: "perm" },
  { id: "slash-ask", kind: "slash_command", label: "/ask", insertText: "/ask ", description: "確認ありモードに切替", badge: "perm" },
  { id: "slash-plan", kind: "slash_command", label: "/plan", insertText: "/plan ", description: "計画のみモードに切替", badge: "perm" },
  { id: "slash-diff", kind: "slash_command", label: "/diff", insertText: "/diff", description: "現在の差分をコンテキストに追加", badge: "ctx" },
  { id: "slash-verify", kind: "slash_command", label: "/verify", insertText: "/verify ", description: "検証・テストを実行", badge: "cmd" },
  { id: "slash-new", kind: "slash_command", label: "/new", insertText: "/new", description: "新しいセッションを作成", badge: "cmd" },
];

const MENTION_AGENTS: AutocompleteItem[] = [
  { id: "mention-claude", kind: "mention_agent", label: "@claude", insertText: "@claude ", description: "Claude Code にメンション", badge: "agent" },
  { id: "mention-codex", kind: "mention_agent", label: "@codex", insertText: "@codex ", description: "Codex にメンション", badge: "agent" },
  { id: "mention-gemini", kind: "mention_agent", label: "@gemini", insertText: "@gemini ", description: "Antigravity / Gemini にメンション", badge: "agent" },
];

const MENTION_DIFF: AutocompleteItem = {
  id: "mention-diff",
  kind: "mention_diff",
  label: "@diff",
  insertText: "@diff ",
  description: "Worktree の差分を参照",
  badge: "diff",
};

export function fuzzyMatchScore(query: string, candidate: string): number {
  const q = query.trim().toLowerCase();
  if (!q) return 1;
  const c = candidate.toLowerCase();
  const subIdx = c.indexOf(q);
  if (subIdx >= 0) {
    const baseName = c.slice(c.lastIndexOf("/") + 1);
    const fileMatchBonus = baseName.startsWith(q) ? 50 : baseName.includes(q) ? 25 : 0;
    return 100 + fileMatchBonus - subIdx;
  }
  let qi = 0;
  let score = 0;
  let consecutive = 0;
  for (let ci = 0; ci < c.length && qi < q.length; ci++) {
    if (c[ci] === q[qi]) {
      qi++;
      consecutive++;
      score += 2 + consecutive;
    } else {
      consecutive = 0;
    }
  }
  return qi === q.length ? score : -1;
}

export function detectComposerAutocompleteTrigger(
  text: string,
  cursorPos: number
): AutocompleteTrigger | null {
  const safeCursor = Math.max(0, Math.min(cursorPos, text.length));
  const before = text.slice(0, safeCursor);

  if (before.startsWith("/") && !/\s/.test(before)) {
    return {
      kind: "/",
      query: before.slice(1),
      startIndex: 0,
      endIndex: safeCursor,
      atPromptStart: true,
    };
  }

  for (let i = safeCursor - 1; i >= 0; i--) {
    const ch = before[i] ?? "";
    if (/\s/.test(ch)) return null;
    if (ch === "@") {
      const prevChar = i > 0 ? (before[i - 1] ?? "") : "";
      if (i > 0 && !/\s/.test(prevChar)) return null;
      const atPromptStart = before.slice(0, i).trim().length === 0;
      return {
        kind: "@",
        query: before.slice(i + 1),
        startIndex: i,
        endIndex: safeCursor,
        atPromptStart,
      };
    }
  }
  return null;
}

export function getComposerAutocompleteItems(
  trigger: AutocompleteTrigger | null,
  repoFiles: string[]
): AutocompleteItem[] {
  if (!trigger) return [];
  const q = trigger.query.trim().toLowerCase();

  if (trigger.kind === "/") {
    return SLASH_COMMANDS.filter(
      (cmd) =>
        !q ||
        cmd.label.toLowerCase().includes(q) ||
        (cmd.description?.toLowerCase().includes(q) ?? false)
    );
  }

  const items: AutocompleteItem[] = [];
  if (trigger.atPromptStart) {
    for (const ag of MENTION_AGENTS) {
      if (!q || ag.label.toLowerCase().includes(q)) {
        items.push(ag);
      }
    }
  }
  if (!q || MENTION_DIFF.label.toLowerCase().includes(q)) {
    items.push(MENTION_DIFF);
  }

  const scoredFiles = repoFiles
    .map((path) => ({ path, score: fuzzyMatchScore(q, path) }))
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score || a.path.length - b.path.length || a.path.localeCompare(b.path))
    .slice(0, 12);

  for (const { path } of scoredFiles) {
    items.push({
      id: `file-${path}`,
      kind: "mention_file",
      label: path,
      insertText: `@${path} `,
      badge: "file",
    });
  }

  return items;
}

export function isImeComposingEvent(
  e: Pick<KeyboardEvent, "isComposing" | "key"> | React.KeyboardEvent
): boolean {
  const native = "nativeEvent" in e ? e.nativeEvent : e;
  return native.isComposing || e.key === "Process";
}

export function handleComposerAutocompleteKeyDown(
  e: React.KeyboardEvent,
  opts: {
    open: boolean;
    items: AutocompleteItem[];
    activeIndex: number;
    onChangeActiveIndex: (index: number) => void;
    onSelect: (item: AutocompleteItem) => void;
    onClose: () => void;
  }
): boolean {
  if (!opts.open || opts.items.length === 0) return false;
  if (isImeComposingEvent(e)) return false;

  const safeIdx = Math.max(0, Math.min(opts.activeIndex, opts.items.length - 1));

  if (e.key === "ArrowDown") {
    e.preventDefault();
    e.stopPropagation();
    opts.onChangeActiveIndex((safeIdx + 1) % opts.items.length);
    return true;
  }
  if (e.key === "ArrowUp") {
    e.preventDefault();
    e.stopPropagation();
    opts.onChangeActiveIndex((safeIdx - 1 + opts.items.length) % opts.items.length);
    return true;
  }
  if (e.key === "Tab" || e.key === "Enter") {
    const selected = opts.items[safeIdx];
    if (selected) {
      e.preventDefault();
      e.stopPropagation();
      opts.onSelect(selected);
      return true;
    }
  }
  if (e.key === "Escape") {
    e.preventDefault();
    e.stopPropagation();
    opts.onClose();
    return true;
  }
  return false;
}

export interface ComposerAutocompletePopoverProps {
  open: boolean;
  items: AutocompleteItem[];
  activeIndex: number;
  onChangeActiveIndex: (index: number) => void;
  onSelect: (item: AutocompleteItem) => void;
  onClose: () => void;
  triggerKind?: ComposerAutocompleteKind | undefined;
}

export const ComposerAutocompletePopover: React.FC<
  ComposerAutocompletePopoverProps
> = ({
  open,
  items,
  activeIndex,
  onChangeActiveIndex,
  onSelect,
  triggerKind,
}) => {
  const activeOptionRef = useRef<HTMLButtonElement | null>(null);
  const safeActiveIdx =
    items.length > 0 ? Math.max(0, Math.min(activeIndex, items.length - 1)) : 0;

  useEffect(() => {
    if (!open || items.length === 0) return;
    activeOptionRef.current?.scrollIntoView({ block: "nearest" });
  }, [open, safeActiveIdx, items.length]);

  if (!open || items.length === 0) return null;

  const renderIcon = (item: AutocompleteItem) => {
    switch (item.kind) {
      case "mention_agent":
        return <IconSparkles />;
      case "mention_diff":
        return <IconDiff />;
      case "slash_command":
        return <IconTerminal />;
      case "mention_file":
        return <IconFile />;
    }
  };

  return (
    <div
      className="codex-inline-popover"
      role="listbox"
      aria-label={triggerKind === "/" ? "スラッシュコマンド" : "メンション・ファイル候補"}
      style={{
        left: 0,
        bottom: "calc(100% + 8px)",
        width: "min(420px, 92vw)",
        maxHeight: 260,
        overflowY: "auto",
      }}
      onMouseDown={(e) => e.preventDefault()}
    >
      <div className="codex-popover-section-label">
        {triggerKind === "/" ? "コマンド" : "メンション / ファイル"}
      </div>
      {items.map((item, idx) => {
        const isActive = idx === safeActiveIdx;
        return (
          <button
            key={item.id}
            ref={isActive ? activeOptionRef : undefined}
            type="button"
            role="option"
            aria-selected={isActive}
            className={`codex-popover-option ${isActive ? "active" : ""}`}
            style={{ outline: "none" }}
            onMouseEnter={() => onChangeActiveIndex(idx)}
            onClick={() => onSelect(item)}
          >
            <span
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 8,
                minWidth: 0,
                flex: 1,
              }}
            >
              <span style={{ flexShrink: 0, display: "inline-flex", opacity: 0.8 }}>
                {renderIcon(item)}
              </span>
              <span
                style={{
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                }}
              >
                {item.label}
              </span>
            </span>
            {(item.description || item.badge) && (
              <span
                className="codex-popover-option-sub"
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 6,
                  flexShrink: 0,
                }}
              >
                {item.description && <span>{item.description}</span>}
                {item.badge && <kbd className="command-palette-kbd">{item.badge}</kbd>}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
};
