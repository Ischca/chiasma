import React, { useEffect, useRef, useState } from "react";
import { apiFetch, BRIDGE_BASE_URL } from "../lib/api";
import { isImeComposingEvent } from "../lib/ime";
import {
  formatModelEffortBadge,
  getEffortShortLabel,
  getModelSpecById,
} from "../lib/modelCatalog";
import type {
  AgentKind,
  ReasoningEffort,
  RightChangesDiffState,
} from "../types/kanban";
import {
  IconChatBubble,
  IconChevronDown,
  IconDiff,
  IconFile,
  IconPlus,
} from "./Icons";
import { PolishedMarkdown } from "./PolishedMarkdown";
import { markReplyBatchLive } from "../lib/replyHooks/runtime";

export interface SideChatMessage {
  id: string;
  role: "user" | "agent";
  agent?: AgentKind | undefined;
  text: string;
  time: string;
}

export interface SideChatPaneProps {
  userName: string;
  selectedAgent: AgentKind;
  sideChatModelId: string;
  sideChatEffort: ReasoningEffort;
  sideChatMessages: SideChatMessage[];
  sideChatInput: string;
  sideChatLoading: boolean;
  sideChatMenuOpen: string | null;
  selectedRightFile?: string | undefined;
  selectedRightFileContent?: string | undefined;
  currentWorktreeBranch: string;
  currentWorktreePath: string;
  rightChangesDiff: RightChangesDiffState | null;
  setSideChatMessages: React.Dispatch<React.SetStateAction<SideChatMessage[]>>;
  setSideChatInput: React.Dispatch<React.SetStateAction<string>>;
  setSideChatLoading: React.Dispatch<React.SetStateAction<boolean>>;
  setSideChatMenuOpen: React.Dispatch<React.SetStateAction<string | null>>;
  renderModelEffortPopover?: (() => React.ReactNode) | undefined;
}

function isSideChatRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function nonEmptyStr(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value : null;
}

function parseSideChatResponse(
  raw: unknown,
  ok: boolean,
  status: number
): { errorMsg?: string; replyText: string; modelBadge: string } {
  const data = isSideChatRecord(raw) ? raw : {};
  if (!ok || data["status"] === "error") {
    const err =
      nonEmptyStr(data["error"]) ??
      nonEmptyStr(data["message"]) ??
      `SideChat リクエストが失敗しました (HTTP ${status})`;
    return { errorMsg: err, replyText: "", modelBadge: "" };
  }
  const answer =
    nonEmptyStr(data["answer"]) ??
    "応答が空でした。設定またはモデル状態を確認してください。";
  const modelBadge = nonEmptyStr(data["modelBadge"]) ?? "直前";
  return { replyText: answer, modelBadge };
}

function questionBefore(messages: readonly SideChatMessage[], index: number): string | undefined {
  for (let i = index - 1; i >= 0; i--) {
    const message = messages[i];
    if (message?.role === "user") return message.text;
  }
  return undefined;
}

const SideChatAnswer: React.FC<{
  message: SideChatMessage;
  question: string | undefined;
  fresh: boolean;
  onA2UIAction: (formatted: string) => void;
  isActionDisabled: boolean;
}> = ({ message, question, fresh, onA2UIAction, isActionDisabled }) => {
  const batchKey = `sidechat:${message.id}`;
  if (fresh) markReplyBatchLive(batchKey);
  return (
    <PolishedMarkdown
      text={message.text}
      live={false}
      batchKey={batchKey}
      userText={question}
      onA2UIAction={onA2UIAction}
      isActionDisabled={isActionDisabled}
    />
  );
};

export const SideChatPane: React.FC<SideChatPaneProps> = ({
  userName,
  selectedAgent,
  sideChatModelId,
  sideChatEffort,
  sideChatMessages,
  sideChatInput,
  sideChatLoading,
  sideChatMenuOpen,
  selectedRightFile,
  selectedRightFileContent,
  currentWorktreeBranch,
  currentWorktreePath,
  rightChangesDiff,
  setSideChatMessages,
  setSideChatInput,
  setSideChatLoading,
  setSideChatMenuOpen,
  renderModelEffortPopover,
// eslint-disable-next-line complexity -- サイドチャットペインのコンテキスト表示・入力制御のため許容
}) => {
  // Answers that arrive while the pane is open may go to the lightweight model; older ones only read the cache.
  const initialMessageIdsRef = useRef<ReadonlySet<string> | null>(null);
  initialMessageIdsRef.current ??= new Set(sideChatMessages.map((msg) => msg.id));
  const initialMessageIds = initialMessageIdsRef.current;
  const [includeActiveFile, setIncludeActiveFile] = useState(true);
  const [includeWorktreeDiff, setIncludeWorktreeDiff] = useState(true);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  const sideChatModelSpec = getModelSpecById(sideChatModelId, selectedAgent);
  const hasActiveFile = Boolean(selectedRightFile);
  const hasDiff = Boolean(
    rightChangesDiff && rightChangesDiff.modifiedFiles.length > 0
  );

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [sideChatInput]);

function buildSideChatAskBody(params: {
  question: string;
  modelId: string;
  effort: ReasoningEffort;
  worktreePath: string;
  worktreeBranch: string;
  includeActiveFile: boolean;
  selectedRightFile: string | undefined;
  selectedRightFileContent: string | undefined;
  includeWorktreeDiff: boolean;
  rightChangesDiff: RightChangesDiffState | null;
}): string {
  return JSON.stringify({
    question: params.question,
    model_id: params.modelId,
    effort: params.effort,
    worktree_path: params.worktreePath || undefined,
    worktree_branch: params.worktreeBranch,
    active_file:
      params.includeActiveFile && params.selectedRightFile ? params.selectedRightFile : undefined,
    active_file_snippet:
      params.includeActiveFile && params.selectedRightFileContent
        ? params.selectedRightFileContent.slice(0, 1400)
        : undefined,
    diff_summary:
      params.includeWorktreeDiff && params.rightChangesDiff
        ? `+${params.rightChangesDiff.additions} -${params.rightChangesDiff.deletions} (${params.rightChangesDiff.modifiedFiles.join(", ")})`
        : undefined,
  });
}

  const submitQuestion = async (overrideQuestion?: string) => {
    const q = (overrideQuestion ?? sideChatInput).trim();
    if (!q || sideChatLoading) return;
    if (overrideQuestion === undefined) setSideChatInput("");
    const userMsgId = `sc-u-${Date.now()}`;
    setSideChatMessages((prev) => [
      ...prev,
      {
        id: userMsgId,
        role: "user",
        text: q,
        time: "直前",
      },
    ]);
    setSideChatLoading(true);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/sidechat/ask`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: buildSideChatAskBody({
          question: q,
          modelId: sideChatModelId,
          effort: sideChatEffort,
          worktreePath: currentWorktreePath,
          worktreeBranch: currentWorktreeBranch,
          includeActiveFile,
          selectedRightFile,
          selectedRightFileContent,
          includeWorktreeDiff,
          rightChangesDiff,
        }),
      });
      const raw: unknown = await res.json().catch(() => null);
      const parsed = parseSideChatResponse(raw, res.ok, res.status);
      if (parsed.errorMsg) {
        setSideChatMessages((prev) => [
          ...prev,
          {
            id: `sc-a-${Date.now()}`,
            role: "agent",
            agent: sideChatModelSpec.agent,
            text: `**エラー:** ${parsed.errorMsg}`,
            time: "エラー",
          },
        ]);
        return;
      }
      setSideChatMessages((prev) => [
        ...prev,
        {
          id: `sc-a-${Date.now()}`,
          role: "agent",
          agent: sideChatModelSpec.agent,
          text: parsed.replyText,
          time: parsed.modelBadge,
        },
      ]);
    } catch (err) {
      setSideChatMessages((prev) => [
        ...prev,
        {
          id: `sc-a-${Date.now()}`,
          role: "agent",
          agent: sideChatModelSpec.agent,
          text: `**接続エラー:** ${
            err instanceof Error
              ? err.message
              : "ブリッジサーバーに接続できませんでした"
          }`,
          time: "エラー",
        },
      ]);
    } finally {
      setSideChatLoading(false);
    }
  };

  return (
    <div className="codex-sidechat-container">
      <div className="codex-sidechat-body">
        {sideChatMessages.length === 0 ? (
          <div className="codex-empty-center">
            <div className="codex-empty-large-icon">
              <IconChatBubble />
            </div>
            <div className="codex-empty-title">サイドチャット</div>
            <div className="codex-empty-sub">
              メインセッションの文脈を汚さず、開いているファイルやWorktree差分について{" "}
              {formatModelEffortBadge(
                sideChatModelId,
                sideChatEffort,
                sideChatModelSpec.agent
              )}{" "}
              に素早く質問できます。
            </div>
          </div>
        ) : (
          <div className="codex-sidechat-messages">
            {sideChatMessages.map((msg, index) => (
              <div
                key={msg.id}
                className={`codex-sidechat-bubble ${msg.role}`}
              >
                <div className="codex-sidechat-bubble-meta">
                  <strong>
                    {msg.role === "user"
                      ? userName
                      : formatModelEffortBadge(
                          sideChatModelId,
                          sideChatEffort,
                          msg.agent || sideChatModelSpec.agent
                        )}
                  </strong>
                  <span>{msg.time}</span>
                </div>
                <div className="codex-sidechat-bubble-text">
                  {msg.role === "agent" ? (
                    <SideChatAnswer
                      message={msg}
                      question={questionBefore(sideChatMessages, index)}
                      fresh={!initialMessageIds.has(msg.id)}
                      onA2UIAction={(formatted) => void submitQuestion(formatted)}
                      isActionDisabled={sideChatLoading}
                    />
                  ) : (
                    <span className="codex-sidechat-user-text">{msg.text}</span>
                  )}
                </div>
              </div>
            ))}
            {sideChatLoading && (
              <div className="codex-sidechat-bubble agent">
                <div className="codex-sidechat-bubble-meta">
                  <strong>
                    {formatModelEffortBadge(
                      sideChatModelId,
                      sideChatEffort,
                      sideChatModelSpec.agent
                    )}
                  </strong>
                  <span>推論中...</span>
                </div>
                <div className="codex-sidechat-bubble-text">
                  Worktree ({currentWorktreeBranch}) とファイル文脈を解析しています...
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      <form
        className="codex-sidechat-composer"
        onSubmit={(e) => {
          e.preventDefault();
          void submitQuestion();
        }}
      >
        {(hasActiveFile || hasDiff) && (
          <div className="codex-sidechat-context-chips">
            {hasActiveFile && (
              <button
                type="button"
                className={`codex-sidechat-context-chip ${
                  includeActiveFile ? "active" : ""
                }`}
                aria-pressed={includeActiveFile}
                onClick={() => setIncludeActiveFile((v) => !v)}
                title={selectedRightFile}
              >
                <IconFile />
                <span>{selectedRightFile?.split("/").pop()}</span>
              </button>
            )}
            {hasDiff && (
              <button
                type="button"
                className={`codex-sidechat-context-chip ${
                  includeWorktreeDiff ? "active" : ""
                }`}
                aria-pressed={includeWorktreeDiff}
                onClick={() => setIncludeWorktreeDiff((v) => !v)}
                title="Worktree 差分サマリーを添付"
              >
                <IconDiff />
                <span>差分 ({rightChangesDiff?.modifiedFiles.length ?? 0})</span>
              </button>
            )}
          </div>
        )}

        <textarea
          ref={textareaRef}
          rows={1}
          className="codex-sidechat-input codex-sidechat-textarea"
          placeholder="ファイルや差分を質問"
          value={sideChatInput}
          onChange={(e) => setSideChatInput(e.target.value)}
          onKeyDown={(e) => {
            if (isImeComposingEvent(e)) return;
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              void submitQuestion();
            }
          }}
        />

        <div className="codex-sidechat-composer-footer">
          <div className="codex-sidechat-footer-left">
            <button
              type="button"
              className="codex-sidechat-plus-btn"
              title="現在のファイルまたはWorktree文脈を挿入"
              aria-label="現在のファイルまたはWorktree文脈を挿入"
              onClick={() => {
                const ctx =
                  selectedRightFile || `worktree:${currentWorktreeBranch}`;
                setSideChatInput((prev) =>
                  prev ? `${prev} @${ctx}` : `@${ctx} `
                );
                textareaRef.current?.focus();
              }}
            >
              <IconPlus />
            </button>
          </div>

          <div className="codex-sidechat-footer-right">
            <button
              type="button"
              className={`codex-sidechat-pill ${
                sideChatMenuOpen === "model" ? "open-pill" : ""
              }`}
              onClick={() => {
                setSideChatMenuOpen((prev) =>
                  prev === "model" ? null : "model"
                );
              }}
              title="サイドチャットで使用するモデルと推論エフォートを選択"
            >
              <span className="codex-trigger-model-badge">
                <span className="codex-trigger-model-name">
                  {sideChatModelSpec.label}
                </span>
                <span className="codex-trigger-effort-name">
                  {getEffortShortLabel(
                    sideChatEffort,
                    sideChatModelSpec.id,
                    sideChatModelSpec.agent
                  )}
                </span>
              </span>
              <IconChevronDown />
            </button>

            {sideChatMenuOpen === "model" && renderModelEffortPopover?.()}

            <button
              type="submit"
              className="codex-blue-send-circle"
              disabled={sideChatLoading || !sideChatInput.trim()}
              title="送信"
              aria-label="送信"
            >
              <svg
                width="13"
                height="13"
                viewBox="0 0 16 16"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.6"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <path d="M8 13V3" />
                <path d="M3.5 7.5L8 3L12.5 7.5" />
              </svg>
            </button>
          </div>
        </div>
      </form>
    </div>
  );
};
