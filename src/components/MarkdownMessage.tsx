import React, { useState } from "react";
import { IconCopy } from "./Icons";
import {
  A2UIActionReceiptView,
  A2UISurfaceRenderer,
  type A2UIActionHandler,
} from "./A2UISurfaceRenderer";

interface MarkdownMessageProps {
  text: string;
  className?: string | undefined;
  onA2UIAction?: A2UIActionHandler | undefined;
  isActionDisabled?: boolean | undefined;
}

type Segment =
  | { type: "text"; content: string }
  | { type: "code"; lang: string; content: string; streaming?: boolean | undefined };

function splitCodeFences(input: string): Segment[] {
  const segments: Segment[] = [];
  const fenceRe = /```([^\n`]*)\n?([\s\S]*?)```/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = fenceRe.exec(input)) !== null) {
    if (match.index > lastIndex) {
      segments.push({ type: "text", content: input.slice(lastIndex, match.index) });
    }
    segments.push({
      type: "code",
      lang: (match[1] ?? "").trim().toLowerCase(),
      content: (match[2] ?? "").replace(/\n$/, ""),
    });
    lastIndex = match.index + match[0].length;
  }
  if (lastIndex < input.length) {
    const tail = input.slice(lastIndex);
    const openMatch = /```(a2ui|json\s+a2ui)\n([\s\S]*)$/i.exec(tail);
    if (openMatch) {
      if (openMatch.index > 0) {
        segments.push({ type: "text", content: tail.slice(0, openMatch.index) });
      }
      segments.push({
        type: "code",
        lang: "a2ui",
        content: openMatch[2] ?? "",
        streaming: true,
      });
    } else {
      segments.push({ type: "text", content: tail });
    }
  }
  return segments;
}

function renderMarkdownLink(tok: string, key: string): React.ReactNode {
  const lm = tok.match(/^\[([^\]]+)\]\(([^)]+)\)$/);
  if (!lm) return tok;
  const label = lm[1] ?? "";
  const href = (lm[2] ?? "").trim();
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

function renderInlineToken(tok: string, k: string): React.ReactNode {
  if (tok.startsWith("**") && tok.endsWith("**")) {
    return <strong key={k}>{tok.slice(2, -2)}</strong>;
  }
  if (tok.startsWith("*") && tok.endsWith("*")) {
    return <em key={k}>{tok.slice(1, -1)}</em>;
  }
  if (tok.startsWith("`") && tok.endsWith("`")) {
    return (
      <code key={k} className="md-inline-code">
        {tok.slice(1, -1)}
      </code>
    );
  }
  if (tok.startsWith("[")) {
    return renderMarkdownLink(tok, k);
  }
  return tok;
}

function renderInline(line: string, keyPrefix: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRe = /(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\([^)]+\)|\*[^*]+\*)/g;
  let cursor = 0;
  let idx = 0;
  let m: RegExpExecArray | null;

  while ((m = tokenRe.exec(line)) !== null) {
    if (m.index > cursor) {
      nodes.push(line.slice(cursor, m.index));
    }
    const tok = m[0];
    nodes.push(renderInlineToken(tok, `${keyPrefix}-${idx++}`));
    cursor = m.index + tok.length;
  }
  if (cursor < line.length) {
    nodes.push(line.slice(cursor));
  }
  return nodes;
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
        const lines = seg.content.split("\n");
        const blocks: React.ReactNode[] = [];
        let listItems: { ordered: boolean; text: string }[] = [];
        let tableRows: string[][] = [];
        let tableHasHeader = false;

        const splitRow = (row: string) =>
          row
            .replace(/^\|/, "")
            .replace(/\|$/, "")
            .split("|")
            .map((cell) => cell.trim());

        const flushTable = (keySuffix: string) => {
          if (tableRows.length === 0) return;
          const head = tableHasHeader ? tableRows[0] : null;
          const body = tableHasHeader ? tableRows.slice(1) : tableRows;
          const k = `table-${sIdx}-${keySuffix}`;
          blocks.push(
            <div key={k} className="md-table-wrap">
              <table className="md-table">
                {head && (
                  <thead>
                    <tr>
                      {head.map((cell, c) => (
                        <th key={c}>{renderInline(cell, `${k}-h${c}`)}</th>
                      ))}
                    </tr>
                  </thead>
                )}
                <tbody>
                  {body.map((row, r) => (
                    <tr key={r}>
                      {row.map((cell, c) => (
                        <td key={c}>{renderInline(cell, `${k}-${r}-${c}`)}</td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          );
          tableRows = [];
          tableHasHeader = false;
        };

        const flushList = (keySuffix: string) => {
          const firstItem = listItems[0];
          if (!firstItem) return;
          const ordered = firstItem.ordered;
          const Tag = ordered ? "ol" : "ul";
          blocks.push(
            <Tag key={`list-${sIdx}-${keySuffix}`} className="md-list">
              {listItems.map((li, i) => (
                <li key={i}>{renderInline(li.text, `li-${sIdx}-${keySuffix}-${i}`)}</li>
              ))}
            </Tag>
          );
          listItems = [];
        };

        const appendHeadingOrParagraph = (line: string, trimmed: string, lIdx: number) => {
          if (trimmed === "") return;
          if (trimmed.startsWith("### ")) {
            blocks.push(
              <h4 key={`h3-${sIdx}-${lIdx}`} className="md-h3">
                {renderInline(trimmed.slice(4), `h3-${lIdx}`)}
              </h4>
            );
            return;
          }
          if (trimmed.startsWith("## ")) {
            blocks.push(
              <h3 key={`h2-${sIdx}-${lIdx}`} className="md-h2">
                {renderInline(trimmed.slice(3), `h2-${lIdx}`)}
              </h3>
            );
            return;
          }
          if (trimmed.startsWith("# ")) {
            blocks.push(
              <h2 key={`h1-${sIdx}-${lIdx}`} className="md-h1">
                {renderInline(trimmed.slice(2), `h1-${lIdx}`)}
              </h2>
            );
            return;
          }
          if (trimmed.startsWith("> ")) {
            blocks.push(
              <blockquote key={`bq-${sIdx}-${lIdx}`} className="md-blockquote">
                {renderInline(trimmed.slice(2), `bq-${lIdx}`)}
              </blockquote>
            );
            return;
          }
          blocks.push(
            <p key={`p-${sIdx}-${lIdx}`} className="md-p">
              {renderInline(line, `p-${lIdx}`)}
            </p>
          );
        };

        lines.forEach((line, lIdx) => {
          const trimmed = line.trim();
          if (/^\|.*\|$/.test(trimmed)) {
            flushList(`t-${lIdx}`);
            if (/^\|(\s*:?-+:?\s*\|)+$/.test(trimmed)) {
              if (tableRows.length === 1) tableHasHeader = true;
              return;
            }
            tableRows.push(splitRow(trimmed));
            return;
          }
          flushTable(`f-${lIdx}`);
          const ulMatch = trimmed.match(/^[-*]\s+(.*)$/);
          const olMatch = trimmed.match(/^\d+\.\s+(.*)$/);
          if (ulMatch) {
            if (listItems[0]?.ordered) flushList(`m-${lIdx}`);
            listItems.push({ ordered: false, text: ulMatch[1] ?? "" });
            return;
          }
          if (olMatch) {
            if (listItems[0] && !listItems[0].ordered) flushList(`m-${lIdx}`);
            listItems.push({ ordered: true, text: olMatch[1] ?? "" });
            return;
          }
          flushList(`f-${lIdx}`);
          appendHeadingOrParagraph(line, trimmed, lIdx);
        });
        flushList("end");
        flushTable("end");
        return <React.Fragment key={`seg-${sIdx}`}>{blocks}</React.Fragment>;
      })}
    </div>
  );
});
