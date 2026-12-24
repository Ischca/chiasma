import React from "react";
import { formatEpochShort } from "../lib/epochFormat";
import type { ConversationItem } from "../lib/workEntity";
import {
  ConversationAssistantRow,
  ConversationCopyButton,
  ConversationUserBubble,
} from "./conversation/ConversationBubbles";
import { MarkdownMessage } from "./MarkdownMessage";

/** 失敗した応答を送り直すときに使う、その応答より前で最後の利用者の発言。 */
export function findPrecedingUserText(items: readonly ConversationItem[], index: number): string | undefined {
  for (let i = index - 1; i >= 0; i -= 1) {
    const candidate = items[i];
    if (candidate && candidate.role === "user" && candidate.content.trim()) return candidate.content;
  }
  return undefined;
}

export interface ConversationViewProps {
  items: readonly ConversationItem[];
  /** 利用者とエージェントの呼び名（吹き出しの上に出す）。 */
  userLabel: string;
  assistantLabel: string;
  /** 行の `data-testid` の接頭辞。`<prefix>-msg-<role>` などを出す。 */
  testIdPrefix: string;
  onCopyText?: ((text: string) => void) | undefined;
  /** 再試行できる失敗の行で押せる。引数は失敗した行の位置。 */
  onRetry?: ((index: number) => void) | undefined;
}

function ItemMeta(props: { label: string; item: ConversationItem }) {
  const { label, item } = props;
  return (
    <>
      <span>{label}</span>
      <span className="conversation-meta-time">{formatEpochShort(item.timestampEpoch)}</span>
      {item.provider && <span className="conversation-meta-provider">{item.provider}</span>}
    </>
  );
}

function ItemFooter(props: {
  item: ConversationItem;
  testIdPrefix: string;
  onRetry?: (() => void) | undefined;
}) {
  const { item, testIdPrefix, onRetry } = props;
  if (item.delegatedTasks.length === 0 && !item.failure) return null;
  return (
    <>
      {item.delegatedTasks.length > 0 && (
        <div className="conversation-delegated">委任タスク: {item.delegatedTasks.join(", ")}</div>
      )}
      {item.failure && (
        <div className="conversation-failure" data-testid={`${testIdPrefix}-llm-error`}>
          <span>
            {item.failure.kindLabel}: {item.failure.reason}
          </span>
          {item.failure.retryable && onRetry && (
            <button
              type="button"
              className="conversation-failure-retry"
              data-testid={`${testIdPrefix}-retry-btn`}
              onClick={onRetry}
            >
              再試行
            </button>
          )}
        </div>
      )}
    </>
  );
}

/**
 * `ConversationItem[]` を、セッションの会話（`ChatTimeline`）と同じ吹き出しで描く。
 * ツール呼び出しやサブエージェントを持たない会話（Chia）のための軽い表示で、ChatTimeline の代わりにはしない。
 */
export const ConversationView = React.memo<ConversationViewProps>((props) => {
  const { items, userLabel, assistantLabel, testIdPrefix, onCopyText, onRetry } = props;
  return (
    <>
      {items.map((item, index) => {
        const rowProps = { "data-testid": `${testIdPrefix}-msg-${item.role}` };
        if (item.role === "user") {
          return (
            <ConversationUserBubble key={item.id} meta={<ItemMeta label={userLabel} item={item} />} rowProps={rowProps}>
              <MarkdownMessage text={item.content} />
            </ConversationUserBubble>
          );
        }
        return (
          <ConversationAssistantRow
            key={item.id}
            rowProps={rowProps}
            meta={
              <span className="conversation-meta">
                <ItemMeta label={assistantLabel} item={item} />
              </span>
            }
            body={<MarkdownMessage text={item.content} />}
            footer={
              <ItemFooter
                item={item}
                testIdPrefix={testIdPrefix}
                onRetry={onRetry ? () => onRetry(index) : undefined}
              />
            }
            actions={onCopyText ? <ConversationCopyButton onCopy={() => onCopyText(item.content)} /> : undefined}
          />
        );
      })}
    </>
  );
});
