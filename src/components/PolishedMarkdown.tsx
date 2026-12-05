import React from "react";
import { useReplyPolish } from "../hooks/useReplyPolish";
import type { A2UIActionHandler } from "./A2UISurfaceRenderer";
import { MarkdownMessage } from "./MarkdownMessage";
import { ReplyPolishBadge } from "./ReplyPolishBadge";

/**
 * Agent reply rendered through the reply hooks. Use this (not MarkdownMessage)
 * wherever an agent's answer is shown to a human; user messages, GitHub bodies
 * and prompts stay on MarkdownMessage.
 */
export const PolishedMarkdown: React.FC<{
  text: string;
  live: boolean;
  batchKey?: string | undefined;
  userText?: string | undefined;
  className?: string | undefined;
  onA2UIAction?: A2UIActionHandler | undefined;
  isActionDisabled?: boolean | undefined;
}> = ({ text, live, batchKey, userText, className, onA2UIAction, isActionDisabled }) => {
  const view = useReplyPolish({ text, live, batchKey, userText });
  return (
    <>
      <MarkdownMessage
        text={view.displayText}
        className={className}
        onA2UIAction={onA2UIAction}
        isActionDisabled={isActionDisabled}
      />
      {view.state !== "plain" && (
        <div className="reply-polish-footer">
          <ReplyPolishBadge view={view} />
        </div>
      )}
    </>
  );
};
