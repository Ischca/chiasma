import React from "react";
import { IconCopy } from "../Icons";

/**
 * 会話の吹き出しの外枠。セッションの `ChatTimeline` と Chia の `ConversationView` が同じ見た目で描くために共有する。
 * 中身（Markdown の整形、返信の推敲、画像、送信状態）は呼び出し側が渡し、この部品は解釈しない。
 */

type RowTestAttributes = { "data-testid"?: string | undefined };

export function ConversationUserBubble(props: {
  children: React.ReactNode;
  /** 吹き出しの上に出す発言者や時刻。セッションでは出さない。 */
  meta?: React.ReactNode;
  rowProps?: RowTestAttributes | undefined;
}) {
  return (
    <div className="chat-msg-row user" {...props.rowProps}>
      {props.meta === undefined ? (
        <div className="chat-user-bubble">{props.children}</div>
      ) : (
        <div className="conversation-user-stack">
          <div className="conversation-meta conversation-meta--user">{props.meta}</div>
          <div className="chat-user-bubble">{props.children}</div>
        </div>
      )}
    </div>
  );
}

export function ConversationAssistantRow(props: {
  /** 発言者の行。null や undefined なら出さない。 */
  meta?: React.ReactNode;
  body: React.ReactNode;
  /** 本文の下に出す補足（委任したタスク、失敗の表示など）。 */
  footer?: React.ReactNode;
  actions?: React.ReactNode;
  rowProps?: RowTestAttributes | undefined;
}) {
  const { meta, footer, actions } = props;
  return (
    <div className="chat-msg-row assistant" {...props.rowProps}>
      {meta !== undefined && meta !== null && <div className="chat-assistant-meta">{meta}</div>}
      <div className="chat-assistant-body">{props.body}</div>
      {footer}
      {actions !== undefined && actions !== null && <div className="chat-assistant-actions">{actions}</div>}
    </div>
  );
}

export function ConversationCopyButton(props: { onCopy: () => void }) {
  return (
    <button
      type="button"
      className="chat-action-icon-btn"
      onClick={props.onCopy}
      title="コピー"
      aria-label="応答をコピー"
    >
      <IconCopy />
    </button>
  );
}
