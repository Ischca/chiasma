import React, { useRef, useState } from "react";
import { AGENT_LABELS } from "../lib/modelCatalog";
import { parseLeadingModelMention } from "../lib/sessionStream";
import type { AgentKind, PastedImageAttachment } from "../types/kanban";
import {
  type AutocompleteItem,
  ComposerAutocompletePopover,
  detectComposerAutocompleteTrigger,
  getComposerAutocompleteItems,
  handleComposerAutocompleteKeyDown,
} from "./ComposerAutocompletePopover";
import { isImeComposingEvent } from "../lib/ime";
import {
  IconApproval,
  IconCheck,
  IconChevronDown,
  IconClose,
  IconDiff,
  IconFile,
  IconImage,
  IconPlus,
  IconSparkles,
  IconStop,
} from "./Icons";

export type ComposerMenuKind = "context" | "approval" | "model" | null;
export type ComposerApprovalMode = "auto_approve" | "ask_permission" | "plan_only";

export interface ComposerStopAndRetryOption {
  providerId: AgentKind;
  modelId: string;
  modelLabel: string;
  agentLabel: string;
}

export interface PromptComposerProps {
  draft: string;
  setDraft: React.Dispatch<React.SetStateAction<string>>;
  textareaRef?: React.RefObject<HTMLTextAreaElement> | undefined;
  onSubmit: (e: React.FormEvent) => void;
  onNavigateHistory: (direction: "up" | "down") => boolean;
  repoFiles: string[];
  activeAgent: AgentKind;
  isRunning: boolean;
  isStopping?: boolean | undefined;
  isSubmitting?: boolean | undefined;
  disabled?: boolean | undefined;
  placeholder?: string | undefined;
  pastedImages: PastedImageAttachment[];
  setPastedImages: React.Dispatch<React.SetStateAction<PastedImageAttachment[]>>;
  onAppendImageFiles: (files: File[]) => void;
  onPreviewImage?: ((image: { src: string; name: string }) => void) | undefined;
  attachedContextItems: string[];
  setAttachedContextItems: React.Dispatch<React.SetStateAction<string[]>>;
  goalMode: boolean;
  orchestratorMode: boolean;
  onToggleGoalMode: () => void;
  approvalMode: ComposerApprovalMode;
  onChangeApprovalMode: (mode: ComposerApprovalMode) => void;
  onCreateNewQuickSession: () => void;
  onNotifyToast?: ((message: string) => void) | undefined;
  statusLabel?: string | undefined;
  showStopGroup?: boolean | undefined;
  canStop?: boolean | undefined;
  onStop?: (() => void) | undefined;
  stopAndRetryOptions?: ComposerStopAndRetryOption[] | undefined;
  onStopAndRetry?: ((providerId: AgentKind, modelId: string) => void | Promise<void>) | undefined;
  composerMenuOpen?: ComposerMenuKind | undefined;
  setComposerMenuOpen?: React.Dispatch<React.SetStateAction<ComposerMenuKind>> | undefined;
  topStrip?: React.ReactNode;
  modelSelectorSlot?: React.ReactNode;
}

function isNativeBrowserBridge(
  value: unknown
): value is { postMessage: (v: unknown) => void } {
  return (
    typeof value === "object" &&
    value !== null &&
    "postMessage" in value &&
    typeof value.postMessage === "function"
  );
}

function triggerNativeClipboardPaste(): void {
  if (!("webkit" in window)) return;
  const webkit: unknown = window.webkit;
  if (typeof webkit !== "object" || webkit === null || !("messageHandlers" in webkit)) return;
  const handlers: unknown = webkit.messageHandlers;
  if (typeof handlers !== "object" || handlers === null || !("agentKanbanNativeBrowser" in handlers)) return;
  const bridge: unknown = handlers.agentKanbanNativeBrowser;
  if (isNativeBrowserBridge(bridge)) {
    bridge.postMessage({ action: "pasteClipboardImages" });
  }
}

function extractClipboardImageFiles(clipboardData: DataTransfer): {
  imgFiles: File[];
  hasAnyFiles: boolean;
} {
  const files = Array.from(clipboardData.files);
  const imgFiles = files.filter((f) => f.type.startsWith("image/"));
  if (imgFiles.length === 0) {
    for (const it of Array.from(clipboardData.items)) {
      if (it.kind !== "file") continue;
      const f = it.getAsFile();
      if (f && (!f.type || f.type.startsWith("image/"))) {
        imgFiles.push(f);
      }
    }
  }
  return { imgFiles, hasAnyFiles: files.length > 0 };
}

export const PromptComposer = React.memo<PromptComposerProps>(({
  draft,
  setDraft,
  textareaRef,
  onSubmit,
  onNavigateHistory,
  repoFiles,
  activeAgent,
  isRunning,
  isStopping = false,
  isSubmitting = false,
  disabled = false,
  placeholder,
  pastedImages,
  setPastedImages,
  onAppendImageFiles,
  onPreviewImage,
  attachedContextItems,
  setAttachedContextItems,
  goalMode,
  orchestratorMode,
  onToggleGoalMode,
  approvalMode,
  onChangeApprovalMode,
  onCreateNewQuickSession,
  onNotifyToast,
  statusLabel,
  showStopGroup = false,
  onStop,
  stopAndRetryOptions = [],
  onStopAndRetry,
  composerMenuOpen: controlledMenuOpen,
  setComposerMenuOpen: setControlledMenuOpen,
  topStrip,
  modelSelectorSlot,
// eslint-disable-next-line complexity -- 大規模既存プロンプト入力コンポーネントのため段階的に分割予定
}) => {
  // Local cursor & autocomplete state so cursor movement never re-renders App
  const [composerCursorPos, setComposerCursorPos] = useState<number>(0);
  const [autocompleteActiveIndex, setAutocompleteActiveIndex] = useState<number>(0);
  const [autocompleteDismissed, setAutocompleteDismissed] = useState<boolean>(false);
  const [localMenuOpen, setLocalMenuOpen] = useState<ComposerMenuKind>(null);
  const [contextFileQuery, setContextFileQuery] = useState<string>("");
  const [stopAndRetryMenuOpen, setStopAndRetryMenuOpen] = useState<boolean>(false);

  const internalTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const imageUploadInputRef = useRef<HTMLInputElement | null>(null);

  const activeTextareaRef = textareaRef ?? internalTextareaRef;
  const composerMenuOpen =
    controlledMenuOpen !== undefined ? controlledMenuOpen : localMenuOpen;
  const setComposerMenuOpen = setControlledMenuOpen ?? setLocalMenuOpen;

  const composerMention =
    !goalMode && !orchestratorMode ? parseLeadingModelMention(draft) : null;

  const trigger = autocompleteDismissed
    ? null
    : detectComposerAutocompleteTrigger(draft, composerCursorPos);
  const acItems = getComposerAutocompleteItems(trigger, repoFiles);
  const acOpen = Boolean(trigger && acItems.length > 0);

  const handleSelectAc = (item: AutocompleteItem) => {
    if (!trigger) return;
    if (item.label === "/new") {
      setDraft("");
      setAutocompleteDismissed(true);
      onCreateNewQuickSession();
      return;
    }
    if (item.label === "/diff") {
      const nextText = (
        draft.slice(0, trigger.startIndex) + draft.slice(trigger.endIndex)
      ).trimStart();
      setDraft(nextText);
      setAttachedContextItems((prev) =>
        prev.includes("git diff HEAD") ? prev : [...prev, "git diff HEAD"]
      );
      setAutocompleteDismissed(true);
      return;
    }
    const nextText =
      draft.slice(0, trigger.startIndex) +
      item.insertText +
      draft.slice(trigger.endIndex);
    const nextCursor = trigger.startIndex + item.insertText.length;
    setDraft(nextText);
    setComposerCursorPos(nextCursor);
    setAutocompleteActiveIndex(0);
    setAutocompleteDismissed(false);
    if (item.kind === "mention_file") {
      setAttachedContextItems((prev) =>
        prev.includes(item.label) ? prev : [...prev, item.label]
      );
    }
    window.requestAnimationFrame(() => {
      const el = activeTextareaRef.current;
      if (el) {
        el.focus();
        el.setSelectionRange(nextCursor, nextCursor);
      }
    });
  };

  const resolvedPlaceholder =
    placeholder ??
    `${AGENT_LABELS[activeAgent].short} と作業する`;

  return (
    <div className="codex-composer-wrapper">
      {topStrip}

      <form className="codex-prompt-box" onSubmit={onSubmit}>
        <input
          ref={imageUploadInputRef}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          multiple
          style={{ display: "none" }}
          onChange={(e) => {
            const files = e.target.files ? Array.from(e.target.files) : [];
            if (files.length > 0) onAppendImageFiles(files);
            e.target.value = "";
          }}
        />

        {pastedImages.length > 0 && (
          <div className="codex-attached-images-row">
            {pastedImages.map((img) => (
              <div key={img.id} className="codex-image-chip">
                <button
                  type="button"
                  className="chat-image-button"
                  aria-label={`${img.name}を拡大`}
                  onClick={() =>
                    onPreviewImage?.({
                      src: img.dataUrl,
                      name: img.name,
                    })
                  }
                >
                  <img
                    src={img.dataUrl}
                    alt={img.name}
                    className="codex-image-chip-thumb"
                  />
                </button>
                <span className="codex-image-chip-name">{img.name}</span>
                <button
                  type="button"
                  className="codex-context-chip-remove"
                  title="画像を削除"
                  aria-label={`${img.name}を削除`}
                  onClick={() =>
                    setPastedImages((prev) =>
                      prev.filter((item) => item.id !== img.id)
                    )
                  }
                >
                  <IconClose />
                </button>
              </div>
            ))}
          </div>
        )}

        {attachedContextItems.length > 0 && (
          <div className="codex-attached-context-row">
            {attachedContextItems.map((ctx) => (
              <span key={ctx} className="codex-context-chip">
                <IconFile />
                <span>{ctx}</span>
                <button
                  type="button"
                  className="codex-context-chip-remove"
                  aria-label={`${ctx}を添付から外す`}
                  onClick={() =>
                    setAttachedContextItems((prev) =>
                      prev.filter((item) => item !== ctx)
                    )
                  }
                >
                  <IconClose />
                </button>
              </span>
            ))}
          </div>
        )}

        {composerMention?.targetAgent && (
          <div className="composer-mention-cue-row">
            <span className="composer-mention-pill">
              <IconSparkles />
              <span>
                1ターン限定:{" "}
                {AGENT_LABELS[composerMention.targetAgent].short} (
                {composerMention.mentionTag})
              </span>
            </span>
          </div>
        )}

        <ComposerAutocompletePopover
          open={acOpen}
          items={acItems}
          activeIndex={autocompleteActiveIndex}
          onChangeActiveIndex={setAutocompleteActiveIndex}
          onSelect={handleSelectAc}
          onClose={() => setAutocompleteDismissed(true)}
          triggerKind={trigger?.kind}
        />

        <textarea
          ref={activeTextareaRef}
          aria-label="メッセージ"
          readOnly={isSubmitting}
          rows={1}
          className="codex-prompt-input"
          value={draft}
          onPaste={(e) => {
            const { imgFiles, hasAnyFiles } = extractClipboardImageFiles(e.clipboardData);
            if (imgFiles.length > 0) {
              e.preventDefault();
              onAppendImageFiles(imgFiles);
              onNotifyToast?.(`画像 ${imgFiles.length} 件を添付しました`);
            } else if (!hasAnyFiles) {
              triggerNativeClipboardPaste();
            }
          }}
          onClick={(e) => setComposerCursorPos(e.currentTarget.selectionStart)}
          onKeyUp={(e) => setComposerCursorPos(e.currentTarget.selectionStart)}
          onSelect={(e) => setComposerCursorPos(e.currentTarget.selectionStart)}
          onChange={(e) => {
            setDraft(e.target.value);
            setComposerCursorPos(e.currentTarget.selectionStart);
            setAutocompleteActiveIndex(0);
            setAutocompleteDismissed(false);
            const el = e.currentTarget;
            el.style.height = "auto";
            el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
          }}
          // eslint-disable-next-line complexity -- オートコンプリート・履歴ナビゲーション・送信ショートカット分岐のため許容
          onKeyDown={(e) => {
            if (isImeComposingEvent(e)) return;
            if (
              handleComposerAutocompleteKeyDown(e, {
                open: acOpen,
                items: acItems,
                activeIndex: autocompleteActiveIndex,
                onChangeActiveIndex: setAutocompleteActiveIndex,
                onSelect: handleSelectAc,
                onClose: () => setAutocompleteDismissed(true),
              })
            ) {
              return;
            }
            if (
              (e.key === "ArrowUp" || e.key === "ArrowDown") &&
              !e.shiftKey &&
              !e.altKey &&
              !e.metaKey &&
              !e.ctrlKey
            ) {
              const el = e.currentTarget;
              const selStart = el.selectionStart;
              const selEnd = el.selectionEnd;
              if (selStart === selEnd) {
                const before = el.value.slice(0, selStart);
                const after = el.value.slice(selEnd);
                const atEdge =
                  e.key === "ArrowUp"
                    ? !before.includes("\n")
                    : !after.includes("\n");
                if (
                  atEdge &&
                  onNavigateHistory(e.key === "ArrowUp" ? "up" : "down")
                ) {
                  e.preventDefault();
                  return;
                }
              }
            }
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              e.currentTarget.form?.requestSubmit();
            }
          }}
          placeholder={resolvedPlaceholder}
        />

        <div className="codex-prompt-BottomRow">
          <div className="codex-prompt-left-controls">
            {/* Context Attachment Popover (+) */}
            <div className="codex-inline-popover-anchor">
              <button
                type="button"
                className="codex-icon-btn"
                title="ファイルやGit Diffコンテキストを添付"
                onClick={() =>
                  setComposerMenuOpen((prev) =>
                    prev === "context" ? null : "context"
                  )
                }
              >
                <IconPlus />
              </button>

              {composerMenuOpen === "context" && (
                <>
                  <div
                    className="popover-click-backdrop"
                    onClick={() => setComposerMenuOpen(null)}
                  />
                  <div
                    className="codex-inline-popover"
                    style={{ minWidth: 285 }}
                    onClick={(e) => e.stopPropagation()}
                  >
                    <div className="codex-popover-section-label">
                      コンテキストを添付
                    </div>
                    <button
                      type="button"
                      className="codex-popover-option"
                      onClick={() => {
                        setComposerMenuOpen(null);
                        imageUploadInputRef.current?.click();
                      }}
                    >
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 6,
                        }}
                      >
                        <IconImage /> 画像を添付 (Paste ⌘V)
                      </span>
                    </button>
                    <button
                      type="button"
                      className="codex-popover-option"
                      onClick={() => {
                        const tag = "git diff HEAD";
                        setAttachedContextItems((prev) =>
                          prev.includes(tag) ? prev : [...prev, tag]
                        );
                        setComposerMenuOpen(null);
                      }}
                    >
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 6,
                        }}
                      >
                        <IconDiff /> 現在のWorktree差分 (git diff HEAD)
                      </span>
                      {attachedContextItems.includes("git diff HEAD") && (
                        <span className="codex-check">
                          <IconCheck />
                        </span>
                      )}
                    </button>

                    <div className="codex-menu-divider" />
                    <div style={{ padding: "4px 6px" }}>
                      <input
                        type="text"
                        className="repo-custom-path-input"
                        style={{ width: "100%" }}
                        placeholder="ファイル検索"
                        value={contextFileQuery}
                        onChange={(e) => setContextFileQuery(e.target.value)}
                      />
                    </div>
                    <div
                      style={{
                        maxHeight: 165,
                        overflowY: "auto",
                        display: "flex",
                        flexDirection: "column",
                        gap: 1,
                      }}
                    >
                      {repoFiles
                        .filter((f) =>
                          !contextFileQuery.trim()
                            ? true
                            : f
                                .toLowerCase()
                                .includes(contextFileQuery.trim().toLowerCase())
                        )
                        .slice(0, 18)
                        .map((f) => (
                          <button
                            key={f}
                            type="button"
                            className={`codex-popover-option ${
                              attachedContextItems.includes(f) ? "active" : ""
                            }`}
                            onClick={() => {
                              setAttachedContextItems((prev) =>
                                prev.includes(f)
                                  ? prev.filter((x) => x !== f)
                                  : [...prev, f]
                              );
                              setComposerMenuOpen(null);
                            }}
                          >
                            <span
                              style={{
                                overflow: "hidden",
                                textOverflow: "ellipsis",
                                whiteSpace: "nowrap",
                                fontSize: 11.5,
                              }}
                            >
                              {f}
                            </span>
                            {attachedContextItems.includes(f) && (
                              <span className="codex-check">
                                <IconCheck />
                              </span>
                            )}
                          </button>
                        ))}
                    </div>
                  </div>
                </>
              )}
            </div>

            {/* Continuous Goal Toggle */}
            <button
              type="button"
              className={`goal-mode-toggle${goalMode ? " active" : ""}`}
              aria-pressed={goalMode}
              disabled={disabled}
              onClick={onToggleGoalMode}
              title="達成条件を確認し、未達なら作業を続ける"
            >
              <svg
                width="16"
                height="16"
                viewBox="0 0 20 20"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinecap="round"
                strokeLinejoin="round"
              >
                <circle cx="10" cy="10" r="7" />
                <circle cx="10" cy="10" r="3" />
              </svg>
              継続ゴール
            </button>

            {/* Approval Mode Selector Popover */}
            <div className="codex-inline-popover-anchor">
              <button
                type="button"
                className="codex-approval-mode"
                onClick={() =>
                  setComposerMenuOpen((prev) =>
                    prev === "approval" ? null : "approval"
                  )
                }
                title="エージェントの実行権限・承認モードを切り替え"
              >
                <IconApproval />
                <span>
                  {approvalMode === "ask_permission"
                    ? "代わりに承認"
                    : approvalMode === "plan_only"
                    ? "読み取り専用"
                    : "フルオート実行"}
                </span>
                <IconChevronDown />
              </button>

              {composerMenuOpen === "approval" && (
                <>
                  <div
                    className="popover-click-backdrop"
                    onClick={() => setComposerMenuOpen(null)}
                  />
                  <div
                    className="codex-inline-popover"
                    style={{ minWidth: 265 }}
                    onClick={(e) => e.stopPropagation()}
                  >
                    <div className="codex-popover-section-label">
                      承認モード (Execution Policy)
                    </div>
                    {(
                      [
                        {
                          id: "auto_approve" as const,
                          label: "フルオート実行",
                          sub: "作業範囲: 読み書き・コマンド / 要承認: なし / 変更対象: 選択環境",
                        },
                        {
                          id: "ask_permission" as const,
                          label: "代わりに承認 (都度確認)",
                          sub: "作業範囲: 調査＋提案 / 要承認: 変更・コマンド / 変更対象: 承認後のみ",
                        },
                        {
                          id: "plan_only" as const,
                          label: "読み取り専用 (Planのみ)",
                          sub: "作業範囲: 読取・設計のみ / 要承認: 変更不可 / 変更対象: なし",
                        },
                      ]
                    ).map((mode) => (
                      <button
                        key={mode.id}
                        type="button"
                        className={`codex-popover-option ${
                          approvalMode === mode.id ? "active" : ""
                        }`}
                        onClick={() => {
                          onChangeApprovalMode(mode.id);
                          setComposerMenuOpen(null);
                        }}
                      >
                        <span>
                          {mode.label}{" "}
                          <span className="codex-popover-option-sub">
                            ({mode.sub})
                          </span>
                        </span>
                        {approvalMode === mode.id && (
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

          <div className="codex-prompt-right-controls">
            {modelSelectorSlot}

            <span className="composer-run-status" role="status" aria-live="polite">
              {statusLabel}
            </span>

            {showStopGroup && (
              <div className="codex-stop-action-group">
                {isRunning && !isStopping && stopAndRetryOptions.length > 0 && onStopAndRetry && (
                  <div className="codex-inline-popover-anchor">
                    <button
                      type="button"
                      className="composer-stop-switch-btn"
                      onClick={() => setStopAndRetryMenuOpen((v) => !v)}
                      title="現在の実行を停止して別のモデルで再送"
                    >
                      停止して別モデルで再送
                    </button>
                    {stopAndRetryMenuOpen && (
                      <div
                        className="codex-inline-popover composer-stop-switch-popover"
                        style={{
                          bottom: "calc(100% + 8px)",
                          right: 0,
                          minWidth: 210,
                        }}
                      >
                        <div className="codex-popover-section-label">
                          停止して別モデルで再送
                        </div>
                        {stopAndRetryOptions.map((opt) => (
                          <button
                            key={opt.providerId}
                            type="button"
                            className="codex-popover-item"
                            onClick={() => {
                              setStopAndRetryMenuOpen(false);
                              void onStopAndRetry(opt.providerId, opt.modelId);
                            }}
                          >
                            <span>{opt.modelLabel}</span>
                            <span className="codex-popover-item-meta">
                              {opt.agentLabel}
                            </span>
                          </button>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                <button
                  type="button"
                  className="codex-blue-send-circle is-stop"
                  title={isStopping ? "停止を確認しています" : "実行を停止"}
                  aria-label={isStopping ? "停止中" : "実行を停止"}
                  disabled={isStopping}
                  onClick={onStop}
                >
                  <IconStop />
                </button>
              </div>
            )}

            {!isStopping &&
              (!isRunning || draft.trim() || pastedImages.length > 0) && (
                <button
                  type="submit"
                  className="codex-blue-send-circle"
                  title="送信"
                  aria-label="送信"
                  disabled={
                    disabled ||
                    isSubmitting ||
                    (!draft.trim() && pastedImages.length === 0)
                  }
                >
                  <svg
                    width="18"
                    height="18"
                    viewBox="0 0 20 20"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    aria-hidden="true"
                  >
                    <path d="M10 16V4m-5 5 5-5 5 5" />
                  </svg>
                </button>
              )}
          </div>
        </div>
      </form>
    </div>
  );
});
