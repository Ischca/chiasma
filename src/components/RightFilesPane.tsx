import React, { useEffect, useMemo, useState } from "react";
import { isImeComposingEvent } from "../lib/ime";
import { EXTERNAL_EDITOR_OPTIONS } from "../types/kanban";
import {
  IconAlertTriangle,
  IconChevronDown,
  IconChevronRight,
  IconCopy,
  IconExternalIde,
  IconFile,
  IconFolder,
  IconMoreHorizontal,
  IconPlus,
  IconPlusCircle,
  IconSearch,
  IconTrash,
} from "./Icons";

export interface RightFileGrepMatch {
  file: string;
  line: number;
  text: string;
}

export interface RightFilesPaneProps {
  isWideDock?: boolean | undefined;
  repoName: string;
  worktreePath: string;
  worktreeBranch: string;
  repoFiles: string[];
  modifiedFiles: string[];
  selectedFile: string;
  selectedFileContent: string;
  fileLoading: boolean;
  fileEditMode: boolean;
  fileDirty: boolean;
  fileTruncated: boolean;
  highlightedLine: number | null;
  highlightedCodeRowRef?: React.RefObject<HTMLDivElement> | undefined;
  treeOpen: boolean;
  setTreeOpen: React.Dispatch<React.SetStateAction<boolean>>;
  fileFilter: string;
  setFileFilter: React.Dispatch<React.SetStateAction<string>>;
  fileSearchMode: "files" | "grep";
  setFileSearchMode: React.Dispatch<React.SetStateAction<"files" | "grep">>;
  grepLoading: boolean;
  grepMatches: RightFileGrepMatch[];
  preferredExternalEditor:
    | "antigravity"
    | "cursor"
    | "vscode"
    | "terminal"
    | "finder";
  onSelectFile: (filePath: string, lineNum?: number) => void;
  onClearSelectedFile: () => void;
  onToggleEditMode: () => void;
  onChangeFileContent: (content: string) => void;
  onSaveFile: () => void | Promise<void>;
  onDeleteFile: () => void | Promise<void>;
  onCreateFile: (filePath: string) => unknown;
  onShowChangesForFile: (filePath: string) => void;
  onAttachFileToChat: (filePath: string) => void;
  onQuoteFileLines?: ((
    filePath: string,
    startLine: number,
    endLine: number
  ) => void) | undefined;
  onOpenInExternalApp: (
    app: "antigravity" | "cursor" | "vscode" | "terminal" | "finder",
    fullFilePath: string,
    branch: string
  ) => void;
  onNotifyToast: (message: string) => void;
}

interface FileTreeNode {
  name: string;
  path: string;
  isDir: boolean;
  children: FileTreeNode[];
  hasModified: boolean;
}

function buildFileTree(
  files: string[],
  modifiedSet: Set<string>
): FileTreeNode[] {
  interface MutableDir {
    name: string;
    path: string;
    dirs: Map<string, MutableDir>;
    files: FileTreeNode[];
  }

  const root: MutableDir = {
    name: "",
    path: "",
    dirs: new Map(),
    files: [],
  };

  for (const fp of files) {
    const parts = fp.split("/").filter(Boolean);
    if (parts.length === 0) continue;
    let cursor = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const seg = parts[i];
      if (!seg) continue;
      const dirPath = cursor.path ? `${cursor.path}/${seg}` : seg;
      let nextDir = cursor.dirs.get(seg);
      if (!nextDir) {
        nextDir = {
          name: seg,
          path: dirPath,
          dirs: new Map(),
          files: [],
        };
        cursor.dirs.set(seg, nextDir);
      }
      cursor = nextDir;
    }
    const fileName = parts[parts.length - 1];
    if (!fileName) continue;
    cursor.files.push({
      name: fileName,
      path: fp,
      isDir: false,
      children: [],
      hasModified: modifiedSet.has(fp),
    });
  }

  const finalize = (dir: MutableDir): FileTreeNode[] => {
    const dirNodes: FileTreeNode[] = Array.from(dir.dirs.values())
      .sort((a, b) => a.name.localeCompare(b.name))
      .map((sub) => {
        const children = finalize(sub);
        return {
          name: sub.name,
          path: sub.path,
          isDir: true,
          children,
          hasModified: children.some((c) => c.hasModified),
        };
      });
    const fileNodes = [...dir.files].sort((a, b) =>
      a.name.localeCompare(b.name)
    );
    return [...dirNodes, ...fileNodes];
  };

  return finalize(root);
}

function countTreeFiles(node: FileTreeNode): number {
  if (!node.isDir) return 1;
  return node.children.reduce((sum, child) => sum + countTreeFiles(child), 0);
}

const COMMENT_PREFIXES = ["//", "/*", "*", "#"];
const KEYWORD_PREFIXES = ["import ", "export ", "use ", "pub "];
const DECL_PREFIXES = ["const ", "let ", "function ", "interface ", "type ", "fn ", "struct "];

function classifyCodeLine(trimmed: string): string {
  if (COMMENT_PREFIXES.some((p) => trimmed.startsWith(p))) return "tok-comment";
  if (KEYWORD_PREFIXES.some((p) => trimmed.startsWith(p))) return "tok-keyword";
  if (DECL_PREFIXES.some((p) => trimmed.startsWith(p))) return "tok-decl";
  return "";
}

function getTreePanelStyle(isWideDock: boolean, hasSelectedFile: boolean): React.CSSProperties {
  if (isWideDock) {
    return {
      borderLeft: "none",
      borderRight: "1px solid rgba(255, 255, 255, 0.07)",
    };
  }
  if (!hasSelectedFile) {
    return {
      width: "100%",
      minWidth: 0,
      flex: 1,
      borderLeft: "none",
    };
  }
  return {
    width: "100%",
    minWidth: 0,
    maxHeight: "44%",
    borderLeft: "none",
    borderBottom: "1px solid rgba(255, 255, 255, 0.07)",
  };
}

export const RightFilesPane = React.memo<RightFilesPaneProps>(({
  isWideDock = false,
  repoName,
  worktreePath,
  worktreeBranch,
  repoFiles,
  modifiedFiles,
  selectedFile,
  selectedFileContent,
  fileLoading,
  fileEditMode,
  fileDirty,
  fileTruncated,
  highlightedLine,
  highlightedCodeRowRef,
  treeOpen,
  setTreeOpen,
  fileFilter,
  setFileFilter,
  fileSearchMode,
  setFileSearchMode,
  grepLoading,
  grepMatches,
  preferredExternalEditor,
  onSelectFile,
  onClearSelectedFile,
  onToggleEditMode,
  onChangeFileContent,
  onSaveFile,
  onDeleteFile,
  onCreateFile,
  onShowChangesForFile,
  onAttachFileToChat,
  onQuoteFileLines,
  onOpenInExternalApp,
  onNotifyToast,
// eslint-disable-next-line complexity -- 大規模既存ファイルペインコンポーネントのため段階的に分割予定
}) => {
  const [newFilePopoverOpen, setNewFilePopoverOpen] = useState(false);
  const [newFileNameInput, setNewFileNameInput] = useState("");
  const [filesOpenMenuOpen, setFilesOpenMenuOpen] = useState(false);
  const [showModifiedOnly, setShowModifiedOnly] = useState(false);
  const [collapsedFolders, setCollapsedFolders] = useState<
    Record<string, boolean>
  >({});
  const [quoteAnchorLine, setQuoteAnchorLine] = useState<number | null>(null);
  const [selectedLineRange, setSelectedLineRange] = useState<{
    start: number;
    end: number;
  } | null>(null);

  useEffect(() => {
    setQuoteAnchorLine(null);
    setSelectedLineRange(null);
  }, [selectedFile]);

  const filterQ = fileFilter.trim().toLowerCase();
  const filteredFiles = useMemo(
    () =>
      repoFiles.filter((f) =>
        filterQ ? f.toLowerCase().includes(filterQ) : true
      ),
    [repoFiles, filterQ]
  );

  const modifiedSet = useMemo(() => new Set(modifiedFiles), [modifiedFiles]);
  const modifiedList = useMemo(
    () =>
      Array.from(modifiedSet).filter((f) =>
        filterQ ? f.toLowerCase().includes(filterQ) : true
      ),
    [modifiedSet, filterQ]
  );

  const treeNodes = useMemo(
    () => buildFileTree(filteredFiles, modifiedSet),
    [filteredFiles, modifiedSet]
  );

  const codeLines = useMemo(
    () => (selectedFileContent ? selectedFileContent.split("\n") : []),
    [selectedFileContent]
  );

  const resolveAbsolutePath = (relPath: string) =>
    worktreePath
      ? `${worktreePath.replace(/\/$/, "")}/${relPath}`
      : relPath;

  const copyTextToClipboard = (text: string, label: string) => {
    void navigator.clipboard
      .writeText(text)
      .then(() => onNotifyToast(`${label}: ${text}`))
      .catch(() => onNotifyToast("パスのコピーに失敗しました"));
  };

  const handlePickFile = (filePath: string, lineNum?: number) => {
    onSelectFile(filePath, lineNum);
    if (!isWideDock) {
      setTreeOpen(false);
    }
  };

  const handleCreateNewFileSubmit = async () => {
    const trimmed = newFileNameInput.trim();
    if (!trimmed) return;
    const res = await onCreateFile(trimmed);
    if (res !== false) {
      setNewFilePopoverOpen(false);
      setNewFileNameInput("");
    }
  };

  const handleLineClick = (
    e: React.MouseEvent<HTMLElement>,
    lineNum: number
  ) => {
    if (!selectedFile) return;
    if (e.shiftKey && quoteAnchorLine !== null) {
      const start = Math.min(quoteAnchorLine, lineNum);
      const end = Math.max(quoteAnchorLine, lineNum);
      setSelectedLineRange({ start, end });
      onQuoteFileLines?.(selectedFile, start, end);
    } else {
      setQuoteAnchorLine(lineNum);
      setSelectedLineRange({ start: lineNum, end: lineNum });
      onQuoteFileLines?.(selectedFile, lineNum, lineNum);
    }
  };

  const renderTreeNodes = (nodes: FileTreeNode[], depth: number): React.ReactNode =>
    nodes.map((node) => {
      if (node.isDir) {
        const isCollapsed = filterQ ? false : !!collapsedFolders[node.path];
        const fileCount = countTreeFiles(node);
        return (
          <div key={`dir-${node.path}`} className="codex-tree-folder-group">
            <button
              type="button"
              className="codex-tree-row folder-row"
              style={{ paddingLeft: 10 + depth * 12 }}
              onClick={() =>
                setCollapsedFolders((prev) => ({
                  ...prev,
                  [node.path]: !prev[node.path],
                }))
              }
              title={node.path}
            >
              <span className="codex-tree-row-left">
                <span className="codex-tree-chevron">
                  {isCollapsed ? <IconChevronRight /> : <IconChevronDown />}
                </span>
                <IconFolder />
                <span className="codex-tree-row-name">{node.name}</span>
              </span>
              <span className="codex-tree-row-right">
                <span style={{ fontSize: 10, color: "#71717a" }}>
                  {fileCount}
                </span>
                {node.hasModified && (
                  <span
                    className="codex-tree-mod-dot ui-status-dot"
                    aria-hidden="true"
                  />
                )}
              </span>
            </button>
            {!isCollapsed && renderTreeNodes(node.children, depth + 1)}
          </div>
        );
      }

      const isSel = selectedFile === node.path;
      return (
        <button
          key={`file-${node.path}`}
          type="button"
          className={`codex-tree-row ${depth > 0 ? "nested-row" : ""} ${
            isSel ? "selected" : ""
          }`}
          style={{ paddingLeft: 10 + depth * 12 }}
          onClick={() => handlePickFile(node.path)}
          title={node.path}
        >
          <span className="codex-tree-row-left">
            <IconFile />
            <span className="codex-tree-row-name">{node.name}</span>
          </span>
          <span className="codex-tree-row-right">
            {node.hasModified && (
              <span
                className="codex-tree-mod-dot ui-status-dot"
                aria-hidden="true"
              />
            )}
          </span>
        </button>
      );
    });

  const preferredEditorLabel =
    EXTERNAL_EDITOR_OPTIONS.find((o) => o.id === preferredExternalEditor)
      ?.label ?? preferredExternalEditor;

  const showTree = isWideDock ? treeOpen : !selectedFile || treeOpen;
  const showMain = isWideDock ? true : Boolean(selectedFile);
  const workspaceClassName = [
    "codex-split-workspace",
    isWideDock && treeOpen ? "is-tree-left" : "",
    !isWideDock && selectedFile && treeOpen ? "is-top-stacked" : "",
  ]
    .filter(Boolean)
    .join(" ");

  const mainPanel = showMain ? (
    <div className="codex-split-main">
      {selectedFile && (
        <div className="codex-files-active-path-bar" data-testid="files-active-path-bar">
          <span className="codex-files-active-path-text" title={selectedFile}>
            {selectedFile}
          </span>
          <button
            type="button"
            className="codex-subtoolbar-icon-btn"
            data-testid="files-copy-path-bar-btn"
            style={{ outline: "none", flexShrink: 0, width: 22, height: 22 }}
            title="相対パスをコピー"
            aria-label="相対パスをコピー"
            onClick={() => copyTextToClipboard(selectedFile, "相対パスをコピー")}
          >
            <IconCopy />
          </button>
        </div>
      )}
      {!selectedFile ? (
        <div className="codex-empty-center">
          <div className="codex-empty-large-icon">
            <IconFolder />
          </div>
          <div className="codex-empty-title">ファイルを開く</div>
          <div className="codex-empty-sub">
            ワークスペースツリーからファイルを選択します
          </div>
        </div>
      ) : fileLoading ? (
        <div className="codex-empty-center">
          <div className="codex-empty-sub">
            {selectedFile} を読み込み中...
          </div>
        </div>
      ) : fileEditMode ? (
        <div
          className="codex-code-viewer"
          style={{
            display: "flex",
            flexDirection: "column",
            height: "100%",
          }}
        >
          <textarea
            className="codex-code-editor-textarea"
            value={selectedFileContent}
            onChange={(e) => onChangeFileContent(e.target.value)}
            onKeyDown={(e) => {
              if (
                (e.metaKey || e.ctrlKey) &&
                e.key.toLowerCase() === "s"
              ) {
                e.preventDefault();
                void onSaveFile();
              }
            }}
            spellCheck={false}
          />
        </div>
      ) : (
        <div className="codex-code-viewer">
          {fileTruncated && (
            <div className="codex-file-truncated-banner">
              <IconAlertTriangle />
              <span>
                ファイルサイズ上限のため先頭のみ表示しています（読み取り専用）
              </span>
            </div>
          )}
          <div className="codex-code-lines">
            {codeLines.map((line, idx) => {
              const lineNum = idx + 1;
              const tokenClass = classifyCodeLine(line.trim());
              const isRangeSelected =
                selectedLineRange !== null &&
                lineNum >= selectedLineRange.start &&
                lineNum <= selectedLineRange.end;
              const isHighlightedLine =
                highlightedLine === lineNum || isRangeSelected;
              return (
                <div
                  key={idx}
                  ref={
                    highlightedLine === lineNum
                      ? highlightedCodeRowRef
                      : undefined
                  }
                  className={`codex-code-line-row ${
                    isHighlightedLine ? "is-highlighted" : ""
                  }`}
                  onClick={(e) => handleLineClick(e, lineNum)}
                  title="クリックで行を引用 / Shift+クリックで範囲引用"
                >
                  <span className="codex-code-gutter">{lineNum}</span>
                  <span className={`codex-code-content ${tokenClass}`}>
                    {line || " "}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      )}
    </div>
  ) : null;

  const treeStyle = getTreePanelStyle(isWideDock, Boolean(selectedFile));

  const treePanel = showTree ? (
    <div className="codex-split-tree" style={treeStyle}>
      <div className="codex-grep-mode-bar">
        <button
          type="button"
          data-testid="files-mode-tree"
          className={`codex-grep-mode-pill ${
            fileSearchMode === "files" && !showModifiedOnly ? "active" : ""
          }`}
          style={{ outline: "none" }}
          onClick={() => {
            setFileSearchMode("files");
            setShowModifiedOnly(false);
          }}
        >
          ファイル
        </button>
        <button
          type="button"
          data-testid="files-mode-modified"
          className={`codex-grep-mode-pill ${
            fileSearchMode === "files" && showModifiedOnly ? "active" : ""
          }`}
          style={{ outline: "none" }}
          onClick={() => {
            setFileSearchMode("files");
            setShowModifiedOnly(true);
          }}
        >
          変更 ({modifiedList.length})
        </button>
        <button
          type="button"
          data-testid="files-mode-grep"
          className={`codex-grep-mode-pill ${
            fileSearchMode === "grep" ? "active" : ""
          }`}
          style={{ outline: "none" }}
          onClick={() => {
            setFileSearchMode("grep");
            setShowModifiedOnly(false);
          }}
        >
          全文検索
        </button>
      </div>
      <div className="codex-tree-search-box">
        <IconSearch />
        <input
          type="text"
          className="codex-tree-search-input"
          placeholder={
            fileSearchMode === "grep" ? "コードを検索" : "ファイル検索"
          }
          value={fileFilter}
          onChange={(e) => setFileFilter(e.target.value)}
        />
      </div>

      {fileSearchMode === "grep" ? (
        <div className="codex-tree-scroll">
          {!fileFilter.trim() ? (
            <div className="codex-grep-empty">
              検索語を入力すると全文検索します
            </div>
          ) : grepLoading ? (
            <div className="codex-grep-empty">検索中...</div>
          ) : grepMatches.length === 0 ? (
            <div className="codex-grep-empty">
              一致する行が見つかりません
            </div>
          ) : (
            grepMatches.map((m, idx) => (
              <button
                key={`${m.file}-${m.line}-${idx}`}
                type="button"
                className="codex-grep-match-row"
                onClick={() => handlePickFile(m.file, m.line)}
                title={`${m.file}:${m.line}`}
              >
                <div className="codex-grep-match-hdr">
                  <span className="codex-grep-match-file">{m.file}</span>
                  <span className="codex-grep-match-ln">:{m.line}</span>
                </div>
                <div className="codex-grep-match-text">{m.text}</div>
              </button>
            ))
          )}
        </div>
      ) : showModifiedOnly ? (
        <div className="codex-tree-scroll" data-testid="files-modified-list">
          {modifiedList.length === 0 ? (
            <div className="codex-grep-empty">変更されたファイルはありません</div>
          ) : (
            modifiedList.map((fp) => {
              const base = fp.split("/").pop() || fp;
              const isSel = selectedFile === fp;
              return (
                <button
                  key={`mod-${fp}`}
                  type="button"
                  className={`codex-tree-row ${isSel ? "selected" : ""}`}
                  onClick={() => handlePickFile(fp)}
                  title={fp}
                >
                  <span className="codex-tree-row-left">
                    <IconFile />
                    <span className="codex-tree-row-name">{base}</span>
                  </span>
                  <span className="codex-tree-row-right">
                    <span
                      className="codex-tree-mod-dot ui-status-dot"
                      aria-hidden="true"
                    />
                  </span>
                </button>
              );
            })
          )}
        </div>
      ) : (
        <div className="codex-tree-scroll" data-testid="files-tree-list">
          {renderTreeNodes(treeNodes, 0)}
        </div>
      )}
    </div>
  ) : null;

  return (
    <div className="codex-files-panel">
      {/* Top Sub-Header Bar */}
      <div
        className="codex-subtoolbar"
        style={{ height: 34, minHeight: 34, padding: "0 8px", gap: 6 }}
      >
        <div className="codex-subtoolbar-left" style={{ flex: 1, minWidth: 0 }}>
          <button
            type="button"
            className="codex-subtoolbar-pill"
            style={{
              outline: "none",
              flexShrink: 0,
              ...(treeOpen
                ? {
                    background: "rgba(59, 130, 246, 0.18)",
                    borderColor: "rgba(59, 130, 246, 0.42)",
                    color: "#60a5fa",
                  }
                : undefined),
            }}
            title="ワークスペースツリーの表示切替"
            onClick={() => setTreeOpen((v) => !v)}
          >
            <IconFolder />
            <span>ツリー</span>
          </button>

          {!selectedFile ? (
            <span className="codex-breadcrumb-dir" style={{ fontSize: 11.5 }}>
              {repoName}
            </span>
          ) : (
            <>
              <div className="codex-file-breadcrumbs" style={{ minWidth: 0 }}>
                <button
                  type="button"
                  className="codex-breadcrumb-root"
                  style={{ outline: "none", flexShrink: 0 }}
                  onClick={() => {
                    onClearSelectedFile();
                    setTreeOpen(true);
                  }}
                  title="ファイルツリーへ戻る"
                >
                  {repoName}
                </button>
                {selectedFile.split("/").map((seg, idx, arr) => (
                  <React.Fragment key={`${seg}-${idx}`}>
                    <span className="codex-breadcrumb-sep">
                      <IconChevronRight />
                    </span>
                    <span
                      className={
                        idx === arr.length - 1
                          ? "codex-breadcrumb-current"
                          : "codex-breadcrumb-dir"
                      }
                    >
                      {seg}
                    </span>
                  </React.Fragment>
                ))}
              </div>
              <button
                type="button"
                className="codex-subtoolbar-icon-btn"
                style={{ outline: "none", flexShrink: 0, width: 24, height: 24 }}
                title="相対パスをコピー"
                onClick={() =>
                  copyTextToClipboard(selectedFile, "相対パスをコピー")
                }
              >
                <IconCopy />
              </button>
            </>
          )}
        </div>

        <div className="codex-subtoolbar-right" style={{ flexShrink: 0 }}>
          {selectedFile && (
            <>
              <button
                type="button"
                className="codex-subtoolbar-pill"
                style={{ outline: "none" }}
                onClick={() => onAttachFileToChat(selectedFile)}
                title="チャットに添付"
              >
                <IconPlusCircle />
                <span>チャットに添付</span>
              </button>
              <button
                type="button"
                className={`codex-subtoolbar-pill ${
                  fileEditMode ? "active-blue" : ""
                }`}
                disabled={fileTruncated}
                style={{
                  outline: "none",
                  opacity: fileTruncated ? 0.45 : 1,
                  cursor: fileTruncated ? "not-allowed" : "pointer",
                  ...(fileEditMode
                    ? {
                        background: "rgba(59, 130, 246, 0.18)",
                        borderColor: "rgba(59, 130, 246, 0.42)",
                        color: "#60a5fa",
                      }
                    : undefined),
                }}
                onClick={() => !fileTruncated && onToggleEditMode()}
                title={
                  fileTruncated
                    ? "ファイルサイズ上限により読み取り専用です"
                    : "編集モードと閲覧モードを切り替え"
                }
              >
                {fileEditMode ? "閲覧に戻る" : "編集"}
              </button>
              {(fileDirty || fileEditMode) && !fileTruncated && (
                <button
                  type="button"
                  className="codex-subtoolbar-pill save-dirty"
                  style={{ outline: "none" }}
                  onClick={() => void onSaveFile()}
                  title="ファイルを保存 (⌘S)"
                >
                  <span className="ui-status-dot" aria-hidden="true" />
                  <span>保存</span>
                </button>
              )}
            </>
          )}

          <div className="codex-inline-popover-anchor">
            <button
              type="button"
              className="codex-subtoolbar-icon-btn"
              style={{ outline: "none" }}
              onClick={() => {
                setNewFilePopoverOpen(false);
                setFilesOpenMenuOpen((v) => !v);
              }}
              aria-expanded={filesOpenMenuOpen}
              title="その他の操作"
            >
              <IconMoreHorizontal />
            </button>
            {filesOpenMenuOpen && (
              <>
                <div
                  className="popover-click-backdrop"
                  onClick={() => setFilesOpenMenuOpen(false)}
                />
                <div
                  className="codex-inline-popover top-right"
                  style={{ minWidth: 224 }}
                  onClick={(e) => e.stopPropagation()}
                >
                  <button
                    type="button"
                    className="codex-popover-option"
                    style={{ justifyContent: "flex-start", gap: 8, outline: "none" }}
                    onClick={() => {
                      setFilesOpenMenuOpen(false);
                      setNewFilePopoverOpen(true);
                    }}
                  >
                    <IconPlus />
                    <span>新規ファイル作成</span>
                  </button>
                  {selectedFile && (
                    <>
                      <button
                        type="button"
                        className="codex-popover-option"
                        style={{
                          justifyContent: "flex-start",
                          gap: 8,
                          outline: "none",
                        }}
                        onClick={() => {
                          setFilesOpenMenuOpen(false);
                          onShowChangesForFile(selectedFile);
                        }}
                      >
                        <IconSearch />
                        <span>変更差分を表示</span>
                      </button>
                      <button
                        type="button"
                        className="codex-popover-option"
                        style={{
                          justifyContent: "flex-start",
                          gap: 8,
                          outline: "none",
                        }}
                        onClick={() => {
                          setFilesOpenMenuOpen(false);
                          onOpenInExternalApp(
                            preferredExternalEditor,
                            resolveAbsolutePath(selectedFile),
                            worktreeBranch
                          );
                        }}
                      >
                        <IconExternalIde />
                        <span>
                          外部エディタで開く ({preferredEditorLabel})
                        </span>
                      </button>
                      <button
                        type="button"
                        className="codex-popover-option"
                        style={{
                          justifyContent: "flex-start",
                          gap: 8,
                          outline: "none",
                        }}
                        onClick={() => {
                          setFilesOpenMenuOpen(false);
                          copyTextToClipboard(
                            resolveAbsolutePath(selectedFile),
                            "Worktree絶対パスをコピー"
                          );
                        }}
                      >
                        <IconCopy />
                        <span>Worktree絶対パスをコピー</span>
                      </button>
                      <div
                        style={{
                          height: 1,
                          background: "rgba(255, 255, 255, 0.08)",
                          margin: "4px 2px",
                        }}
                      />
                      <button
                        type="button"
                        className="codex-popover-option"
                        style={{
                          justifyContent: "flex-start",
                          gap: 8,
                          color: "#f87171",
                          outline: "none",
                        }}
                        onClick={() => {
                          setFilesOpenMenuOpen(false);
                          void onDeleteFile();
                        }}
                      >
                        <IconTrash />
                        <span>ファイルを削除</span>
                      </button>
                    </>
                  )}
                </div>
              </>
            )}

            {newFilePopoverOpen && (
              <>
                <div
                  className="popover-click-backdrop"
                  onClick={() => setNewFilePopoverOpen(false)}
                />
                <div
                  className="codex-inline-popover top-right"
                  style={{ minWidth: 250, padding: "8px 10px" }}
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="codex-popover-section-label">
                    新規ファイルパス
                  </div>
                  <input
                    type="text"
                    className="repo-custom-path-input"
                    style={{ width: "100%", marginBottom: 6 }}
                    placeholder="src/newFile.ts"
                    autoFocus
                    value={newFileNameInput}
                    onChange={(e) => setNewFileNameInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (isImeComposingEvent(e)) return;
                      if (e.key === "Enter") {
                        e.preventDefault();
                        void handleCreateNewFileSubmit();
                      } else if (e.key === "Escape") {
                        setNewFilePopoverOpen(false);
                      }
                    }}
                  />
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "flex-end",
                      gap: 6,
                    }}
                  >
                    <button
                      type="button"
                      className="btn-secondary-sm"
                      onClick={() => setNewFilePopoverOpen(false)}
                    >
                      キャンセル
                    </button>
                    <button
                      type="button"
                      className="btn-primary-sm"
                      onClick={() => void handleCreateNewFileSubmit()}
                    >
                      作成
                    </button>
                  </div>
                </div>
              </>
            )}
          </div>
        </div>
      </div>

      {/* Responsive Split / Stacked Body */}
      <div
        className={workspaceClassName}
        style={
          !isWideDock && selectedFile && treeOpen
            ? { flexDirection: "column" }
            : undefined
        }
      >
        {isWideDock ? (
          <>
            {treePanel}
            {mainPanel}
          </>
        ) : (
          <>
            {treePanel}
            {mainPanel}
          </>
        )}
      </div>
    </div>
  );
});
