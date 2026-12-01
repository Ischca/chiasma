import React, { useState } from "react";
import { IconCopy } from "./Icons";
import {
  A2UIActionReceiptView,
  A2UISurfaceRenderer,
  type A2UIActionHandler,
} from "./A2UISurfaceRenderer";
import {
  parseBlocks,
  splitCodeFences,
  tokenizeInline,
  type InlineToken,
  type ListItem,
  type MarkdownBlock,
} from "../lib/markdownBlocks";

interface MarkdownMessageProps {
  text: string;
  className?: string | undefined;
  onA2UIAction?: A2UIActionHandler | undefined;
  isActionDisabled?: boolean | undefined;
}

function renderSafeLink(href: string, label: string, key: string): React.ReactNode {
  if (href.startsWith("https://") || href.startsWith("http://")) {
    return (
      <a
        key={key}
        href={href}
        target="_blank"
        rel="noopener noreferrer"
        className="md-link"
      >
        {label}
      </a>
    );
  }
  return <span key={key}>{label}</span>;
}

function renderInlineToken(tok: InlineToken, key: string): React.ReactNode {
  switch (tok.type) {
    case "bold":
      return <strong key={key}>{tok.value}</strong>;
    case "italic":
      return <em key={key}>{tok.value}</em>;
    case "strike":
      return <del key={key} className="md-del">{tok.value}</del>;
    case "code":
      return <code key={key} className="md-inline-code">{tok.value}</code>;
    case "link":
      return renderSafeLink(tok.href, tok.label, key);
    case "autolink":
      return renderSafeLink(tok.href, tok.href, key);
    case "text":
      return tok.value;
  }
}

function renderInline(line: string, keyPrefix: string): React.ReactNode[] {
  return tokenizeInline(line).map((tok, idx) =>
    renderInlineToken(tok, `${keyPrefix}-${idx}`)
  );
}

function renderLinesWithBreaks(lines: string[], keyPrefix: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  lines.forEach((line, idx) => {
    if (idx > 0) {
      nodes.push(<br key={`${keyPrefix}-br-${idx}`} />);
    }
    nodes.push(
      <React.Fragment key={`${keyPrefix}-ln-${idx}`}>
        {renderInline(line, `${keyPrefix}-${idx}`)}
      </React.Fragment>
    );
  });
  return nodes;
}

const TaskCheckboxIcon: React.FC<{ checked: boolean }> = ({ checked }) => (
  <span
    className={`md-task-check ${checked ? "is-checked" : ""}`}
    role="img"
    aria-label={checked ? "完了" : "未完了"}
  >
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <rect
        x="2"
        y="2"
        width="12"
        height="12"
        rx="3"
        stroke="currentColor"
        strokeWidth="1.4"
      />
      {checked && (
        <path
          d="M5 8.2L7.1 10.3L11.2 5.8"
          stroke="currentColor"
          strokeWidth="1.4"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      )}
    </svg>
  </span>
);

function renderListGroup(
  ordered: boolean,
  start: number,
  items: ListItem[],
  keyPrefix: string
): React.ReactNode {
  const Tag = ordered ? "ol" : "ul";
  const startProps = ordered && start !== 1 ? { start } : {};
  return (
    <Tag key={keyPrefix} className="md-list" {...startProps}>
      {items.map((item, idx) => {
        const itemKey = `${keyPrefix}-${idx}`;
        const isTask = item.checked !== undefined;
        return (
          <li key={itemKey} className={isTask ? "md-task-item" : undefined}>
            {isTask ? (
              <span className="md-task-row">
                <TaskCheckboxIcon checked={Boolean(item.checked)} />
                <span className={item.checked ? "md-task-done" : undefined}>
                  {renderInline(item.text, itemKey)}
                </span>
              </span>
            ) : (
              renderInline(item.text, itemKey)
            )}
            {item.children &&
              renderListGroup(
                item.children.ordered,
                item.children.start,
                item.children.items,
                `${itemKey}-sub`
              )}
          </li>
        );
      })}
    </Tag>
  );
}

function renderHeadingBlock(
  level: 1 | 2 | 3,
  text: string,
  key: string
): React.ReactNode {
  if (level === 1) {
    return <h2 key={key} className="md-h1">{renderInline(text, key)}</h2>;
  }
  if (level === 2) {
    return <h3 key={key} className="md-h2">{renderInline(text, key)}</h3>;
  }
  return <h4 key={key} className="md-h3">{renderInline(text, key)}</h4>;
}

function renderTableBlock(
  head: string[] | null,
  body: string[][],
  key: string
): React.ReactNode {
  return (
    <div key={key} className="md-table-wrap">
      <table className="md-table">
        {head && (
          <thead>
            <tr>
              {head.map((cell, c) => (
                <th key={c}>{renderInline(cell, `${key}-h${c}`)}</th>
              ))}
            </tr>
          </thead>
        )}
        <tbody>
          {body.map((row, r) => (
            <tr key={r}>
              {row.map((cell, c) => (
                <td key={c}>{renderInline(cell, `${key}-${r}-${c}`)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function renderBlock(block: MarkdownBlock, key: string): React.ReactNode {
  switch (block.type) {
    case "paragraph":
      return (
        <p key={key} className="md-p">
          {renderLinesWithBreaks(block.lines, key)}
        </p>
      );
    case "heading":
      return renderHeadingBlock(block.level, block.text, key);
    case "blockquote":
      return (
        <blockquote key={key} className="md-blockquote">
          {renderLinesWithBreaks(block.lines, key)}
        </blockquote>
      );
    case "hr":
      return <hr key={key} className="md-hr" />;
    case "list":
      return renderListGroup(block.ordered, block.start, block.items, key);
    case "table":
      return renderTableBlock(block.head, block.body, key);
  }
}

const CodeFenceBlock: React.FC<{ lang: string; content: string }> = React.memo(({ lang, content }) => {
  const [copied, setCopied] = useState(false);
  const handleCopy = () => {
    if (typeof navigator.clipboard.writeText === "function") {
      navigator.clipboard.writeText(content).catch(() => {});
    }
    setCopied(true);
    setTimeout(() => setCopied(false), 1400);
  };
  return (
    <div className="md-code-block">
      <div className="md-code-header">
        <span className="md-code-lang">{lang || "code"}</span>
        <button
          type="button"
          className="md-code-copy-btn"
          onClick={handleCopy}
          title="コードをコピー"
        >
          <IconCopy />
          <span>{copied ? "コピー済み" : "コピー"}</span>
        </button>
      </div>
      <pre className="md-code-pre">
        <code>{content}</code>
      </pre>
    </div>
  );
});

export const MarkdownMessage: React.FC<MarkdownMessageProps> = React.memo(({
  text,
  className,
  onA2UIAction,
  isActionDisabled,
}) => {
  const segments = splitCodeFences(text || "");

  return (
    <div className={`md-message ${className || ""}`}>
      {segments.map((seg, sIdx) => {
        if (seg.type === "code") {
          if (seg.lang === "a2ui" || seg.lang === "json a2ui") {
            return (
              <A2UISurfaceRenderer
                key={`a2ui-${sIdx}`}
                rawBlock={seg.content}
                isStreaming={seg.streaming}
                onUserAction={onA2UIAction}
                disabled={isActionDisabled}
              />
            );
          }
          if (seg.lang === "a2ui-action") {
            return <A2UIActionReceiptView key={`a2ui-act-${sIdx}`} rawBlock={seg.content} />;
          }
          return <CodeFenceBlock key={`code-${sIdx}`} lang={seg.lang} content={seg.content} />;
        }
        const blocks = parseBlocks(seg.content);
        return (
          <React.Fragment key={`seg-${sIdx}`}>
            {blocks.map((block, bIdx) => renderBlock(block, `b-${sIdx}-${bIdx}`))}
          </React.Fragment>
        );
      })}
    </div>
  );
});
