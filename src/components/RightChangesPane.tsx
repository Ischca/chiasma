import React, { useEffect, useMemo, useRef, useState } from "react";
import { apiFetch, BRIDGE_BASE_URL } from "../lib/api";
import {
  findMatchingDraftPr,
  type MarkPrReadyTarget,
  parseMergeCheckResult,
  resolveGitActionTarget,
  resolveSessionDraftPrNumber,
  verifyConfirmedMarkPrReady,
} from "../lib/worktreeGitTarget";
import type {
  EpicGroup,
  EpicSubItem,
  PrDetailsState,
  QuickStandaloneSession,
  RightChangesDiffState,
  RightDockTab,
  WorkspaceInfo,
  WorktreeFileStat,
} from "../types/kanban";
import {
  IconAlertTriangle,
  IconArrowRight,
  IconBranch,
  IconCheck,
  IconCheckCircle,
  IconChevronDown,
  IconChevronLeft,
  IconChevronRight,
  IconChevronUp,
  IconClose,
  IconCopy,
  IconDiff,
  IconExpandPanel,
  IconExternalIde,
  IconFile,
  IconFolder,
  IconMerge,
  IconPageNote,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSparkles,
  IconTrash,
  IconXCircle,
} from "./Icons";

export interface RightChangesPaneProps {
  activeTab: RightDockTab;
  activeEpic?: EpicGroup | undefined;
  activeQuickSession: QuickStandaloneSession | null;
  focusedSubItem: EpicSubItem | null;
  currentWorktreeBranch: string;
  currentWorktreePath: string;
  workspaceInfo: WorkspaceInfo;
  rightChangesDiff: RightChangesDiffState | null;
  rightChangesFilter: string;
  rightChangesSelectedFile: string;
  rightCommitMessage: string;
  rightFilesTreeOpen: boolean;
  prDetailsOpen: boolean;
  prDetailsState: PrDetailsState | null;
  promptTextareaRef: React.RefObject<HTMLTextAreaElement | null>;
  setRightTabs: React.Dispatch<React.SetStateAction<RightDockTab[]>>;
  setPromptInput: React.Dispatch<React.SetStateAction<string>>;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
  setRightChangesFilter: React.Dispatch<React.SetStateAction<string>>;
  setRightChangesSelectedFile: React.Dispatch<React.SetStateAction<string>>;
  setRightCommitMessage: React.Dispatch<React.SetStateAction<string>>;
  setRightFilesTreeOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setPrDetailsOpen: React.Dispatch<React.SetStateAction<boolean>>;
  openOrActivateRightTab: (
    kind: RightDockTab["kind"],
    opts?: { title?: string; url?: string; filePath?: string; forceNew?: boolean }
  ) => void;
  handleLoadRightChangesDiff: (worktreePath?: string, branch?: string) => void;
  handleDiscardActiveDiffFile: (
    filePath: string,
    worktreePath: string,
    branch: string
  ) => void;
  handleLoadPrDetails: (branch?: string, worktreePath?: string) => void;
  handleCommitWorktree: (
    arg1:
      | {
          title: string;
          branch: string;
          worktreePath?: string | undefined;
          sessionId?: string | undefined;
          epicId?: string | undefined;
          message?: string | undefined;
        }
      | string
      | undefined,
    branchArg?: string,
    titleArg?: string,
    sessionIdArg?: string,
    epicIdArg?: string,
    messageArg?: string
  ) => void;
  handleCreatePrFromWorktree: (
    arg1:
      | {
          title: string;
          branch: string;
          worktreePath?: string | undefined;
          sessionId?: string | undefined;
          epicId?: string | undefined;
        }
      | string
      | undefined,
    branchArg?: string,
    titleArg?: string,
    sessionIdArg?: string,
    epicIdArg?: string
  ) => void;
  handleMergeWorktreeToBase: (
    arg1:
      | {
          title?: string | undefined;
          branch: string;
          sessionId?: string | undefined;
          epicId?: string | undefined;
        }
      | string,
    sessionIdArg?: string,
    epicIdArg?: string
  ) => void;
  handleVerifyWorktreeWithHarness: (params: {
    worktreePath?: string | undefined;
    branch: string;
    title: string;
    sessionId?: string | undefined;
  }) => void;
  handleOpenDiffModal: (
    title: string,
    branch: string,
    worktreePath?: string
  ) => void;
  handleMarkPrReady: (target: string | MarkPrReadyTarget) => void;
  onQuoteDiffLine?: ((filePath: string, lineNum: number, lineContent: string) => void) | undefined;
  isWideDock?: boolean | undefined;
}

function isChangesRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

type ExtendedFileStat = WorktreeFileStat & {
  uncommitted?: boolean | undefined;
  staged?: boolean | undefined;
};

interface ParsedDiffRow {
  oldNum: string;
  newNum: string;
  kind: "add" | "del" | "ctx" | "hunk";
  text: string;
}

interface SplitDiffRow {
  kind: "hunk" | "pair";
  hunkText?: string | undefined;
  left?: { num: string; kind: "del" | "ctx" | "empty"; text: string } | undefined;
  right?: { num: string; kind: "add" | "ctx" | "empty"; text: string } | undefined;
}

function findExactFileDiffBlock(rawUnified: string, filePath: string): string | undefined {
  if (!rawUnified.trim() || !filePath || filePath === "(変更ファイルなし)") return undefined;
  const exactHeader = `diff --git a/${filePath} b/${filePath}`;
  const exactPlusHeader = `\n+++ b/${filePath}\n`;
  const fileBlocks = rawUnified.split(/(?=^diff --git )/m);
  return fileBlocks.find((blk) => {
    const firstLine = blk.split("\n", 1)[0] ?? "";
    return (
      firstLine === exactHeader ||
      blk.includes(`\n${exactHeader}\n`) ||
      blk.includes(exactPlusHeader)
    );
  });
}

function isChangesDiffHeader(ln: string): boolean {
  return (
    ln.startsWith("diff --git") ||
    ln.startsWith("index ") ||
    ln.startsWith("---") ||
    ln.startsWith("+++")
  );
}

function parseDiffBlockRows(matchedBlock: string): ParsedDiffRow[] {
  const rows: ParsedDiffRow[] = [];
  const lines = matchedBlock.split("\n");
  let oldLn = 1;
  let newLn = 1;
  for (const ln of lines) {
    if (isChangesDiffHeader(ln)) {
      continue;
    }
    if (ln.startsWith("@@")) {
      const m = ln.match(/@@ -(\d+)(?:,\d+)? \+(\d+)/);
      if (m) {
        oldLn = parseInt(m[1] ?? "1", 10);
        newLn = parseInt(m[2] ?? "1", 10);
      }
      rows.push({
        oldNum: "...",
        newNum: "...",
        kind: "hunk",
        text: ln,
      });
      continue;
    }
    if (ln.startsWith("+")) {
      rows.push({
        oldNum: "",
        newNum: String(newLn++),
        kind: "add",
        text: ln.slice(1),
      });
    } else if (ln.startsWith("-")) {
      rows.push({
        oldNum: String(oldLn++),
        newNum: "",
        kind: "del",
        text: ln.slice(1),
      });
    } else {
      rows.push({
        oldNum: String(oldLn++),
        newNum: String(newLn++),
        kind: "ctx",
        text: ln.startsWith(" ") ? ln.slice(1) : ln,
      });
    }
    if (rows.length >= 400) break;
  }
  return rows;
}

function collectSplitRun(
  rows: ParsedDiffRow[],
  startIndex: number,
  kind: "del" | "add"
): { collected: ParsedDiffRow[]; nextIndex: number } {
  const collected: ParsedDiffRow[] = [];
  let i = startIndex;
  while (i < rows.length) {
    const cur = rows[i];
    if (!cur || cur.kind !== kind) break;
    collected.push(cur);
    i++;
  }
  return { collected, nextIndex: i };
}

function buildSplitDiffRows(rows: ParsedDiffRow[]): SplitDiffRow[] {
  const out: SplitDiffRow[] = [];
  let i = 0;
  while (i < rows.length) {
    const row = rows[i];
    if (!row) break;
    if (row.kind === "hunk") {
      out.push({ kind: "hunk", hunkText: row.text });
      i++;
      continue;
    }
    if (row.kind === "ctx") {
      out.push({
        kind: "pair",
        left: { num: row.oldNum, kind: "ctx", text: row.text },
        right: { num: row.newNum, kind: "ctx", text: row.text },
      });
      i++;
      continue;
    }
    const delRun = collectSplitRun(rows, i, "del");
    const addRun = collectSplitRun(rows, delRun.nextIndex, "add");
    i = addRun.nextIndex;
    const maxLen = Math.max(delRun.collected.length, addRun.collected.length);
    for (let j = 0; j < maxLen; j++) {
      const d = delRun.collected[j];
      const a = addRun.collected[j];
      out.push({
        kind: "pair",
        left: d
          ? { num: d.oldNum, kind: "del", text: d.text }
          : { num: "", kind: "empty", text: "" },
        right: a
          ? { num: a.newNum, kind: "add", text: a.text }
          : { num: "", kind: "empty", text: "" },
      });
    }
  }
  return out;
}

function parseMergeCheckResponse(
  raw: unknown,
  resOk = true,
  httpStatus?: number
): {
  conflicts: string[];
  errorMessage: string | null;
} {
  const parsed = parseMergeCheckResult(raw, resOk, httpStatus);
  return { conflicts: parsed.conflicts, errorMessage: parsed.errorMessage };
}

const SplitDiffCell: React.FC<{
  side: SplitDiffRow["left"] | SplitDiffRow["right"];
  onQuoteLine: (num: string, text: string) => void;
}> = ({ side, onQuoteLine }) => (
  <div className={`codex-diff-split-cell kind-${side?.kind ?? "empty"}`}>
    <button
      type="button"
      className="codex-diff-ln codex-diff-ln-btn"
      disabled={!side?.num}
      title={side?.num ? `L${side.num} を引用レビュー` : undefined}
      onClick={() => side?.num && onQuoteLine(side.num, side.text)}
    >
      {side?.num ?? ""}
    </button>
    <span className="codex-diff-code">{side?.text || " "}</span>
  </div>
);

const SplitDiffRowItem: React.FC<{
  row: SplitDiffRow;
  onQuoteLine: (num: string, text: string) => void;
}> = ({ row, onQuoteLine }) => {
  if (row.kind === "hunk") {
    return (
      <div className="codex-inline-diff-row kind-hunk codex-diff-split-hunk">
        <span className="codex-diff-code">{row.hunkText}</span>
      </div>
    );
  }
  return (
    <div className="codex-diff-split-row">
      <SplitDiffCell side={row.left} onQuoteLine={onQuoteLine} />
      <SplitDiffCell side={row.right} onQuoteLine={onQuoteLine} />
    </div>
  );
};

const UncommittedTreeRow: React.FC<{
  fp: string;
  isSelected: boolean;
  stat: ExtendedFileStat | undefined;
  isStaging: boolean;
  onSelect: (fp: string) => void;
  onToggleStage: (fp: string, currentlyStaged: boolean) => void;
}> = ({ fp, isSelected, stat, isStaging, onSelect, onToggleStage }) => {
  const { additions: fAdd = 0, deletions: fDel = 0, status: fStatus, staged } = stat ?? {};
  const isStaged = Boolean(staged);
  const stageClass = isStaged ? "staged" : "";
  const stageTitle = isStaged ? "Unstage" : "Stage";
  const stageAriaLabel = isStaged ? `${fp} をアンステージ` : `${fp} をステージ`;
  return (
    <div className={`codex-tree-row ${isSelected ? "selected" : ""}`}>
      <button
        type="button"
        className="codex-tree-row-select"
        onClick={() => onSelect(fp)}
        title={fp}
      >
        <span className="codex-tree-row-left">
          <IconFile />
          <span className="codex-tree-row-name">{fp}</span>
        </span>
        <span className="codex-tree-row-right">
          {fStatus && <span className="codex-file-status-tag">{fStatus}</span>}
          <span className="diff-plus">+{fAdd}</span>
          <span className="diff-minus">-{fDel}</span>
        </span>
      </button>
      <button
        type="button"
        className={`codex-stage-toggle-btn ${stageClass}`}
        disabled={isStaging}
        title={stageTitle}
        aria-label={stageAriaLabel}
        onClick={(e) => {
          e.stopPropagation();
          onToggleStage(fp, isStaged);
        }}
      >
        {isStaged ? <IconCheck /> : <IconPlus />}
      </button>
    </div>
  );
};

export const RightChangesPane = React.memo<RightChangesPaneProps>(({
  activeTab,
  activeEpic,
  activeQuickSession,
  focusedSubItem,
  currentWorktreeBranch,
  currentWorktreePath,
  workspaceInfo,
  rightChangesDiff,
  rightChangesFilter,
  rightChangesSelectedFile,
  rightCommitMessage,
  rightFilesTreeOpen,
  prDetailsOpen,
  prDetailsState,
  promptTextareaRef,
  setRightTabs,
  setPromptInput,
  setToastMessage,
  setRightChangesFilter,
  setRightChangesSelectedFile,
  setRightCommitMessage,
  setRightFilesTreeOpen,
  setPrDetailsOpen,
  openOrActivateRightTab,
  handleLoadRightChangesDiff,
  handleDiscardActiveDiffFile,
  handleLoadPrDetails,
  handleCommitWorktree,
  handleCreatePrFromWorktree,
  handleMergeWorktreeToBase,
  handleOpenDiffModal,
  handleMarkPrReady,
  onQuoteDiffLine,
  isWideDock = false,
// eslint-disable-next-line complexity -- 大規模既存変更ペインコンポーネントのため段階的に分割予定
}) => {
  const treeSearchInputRef = useRef<HTMLInputElement | null>(null);
  const diffMainRef = useRef<HTMLDivElement | null>(null);
  const [diffViewMode, setDiffViewMode] = useState<"unified" | "split">("unified");
  const [diffContainerWidth, setDiffContainerWidth] = useState<number>(0);
  const [perFileDiffs, setPerFileDiffs] = useState<Record<string, string>>({});
  const [perFileLoading, setPerFileLoading] = useState<boolean>(false);
  const [stagingFile, setStagingFile] = useState<string | null>(null);
  const [generatingCommitMsg, setGeneratingCommitMsg] = useState<boolean>(false);
  const [mergeChecking, setMergeChecking] = useState<boolean>(false);
  const [mergeConflictFiles, setMergeConflictFiles] = useState<string[]>([]);
  const [mergeCheckError, setMergeCheckError] = useState<string | null>(null);
  const [pendingGitAction, setPendingGitAction] = useState<
    | "create_pr"
    | "merge_base"
    | (MarkPrReadyTarget & { kind: "mark_pr_ready"; targetLabel: string })
    | null
  >(null);

  useEffect(() => {
    const el = diffMainRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const updateWidth = () => {
      const next = Math.round(el.getBoundingClientRect().width);
      setDiffContainerWidth(next);
    };
    updateWidth();
    const ro = new ResizeObserver(updateWidth);
    ro.observe(el);
    return () => ro.disconnect();
  }, [rightChangesDiff, activeTab.kind]);

  const gitTarget = resolveGitActionTarget({
    activeQuickSession,
    focusedSubItem,
    activeEpic,
    epics: activeEpic ? [activeEpic] : [],
    workspaceInfo,
    currentWorktreeBranch,
    currentWorktreePath,
  });
  const resolvedBaseBranch = gitTarget.baseBranch;
  const matchingDraftPr = findMatchingDraftPr({
    activeEpic,
    activeQuickSession,
    focusedSubItem,
    branch: gitTarget.branch,
  });
  const mergeTargetKey = `${gitTarget.sessionId || ""}::${gitTarget.epicId || ""}::${gitTarget.worktreePath}::${gitTarget.branch}::${resolvedBaseBranch}`;
  const mergeCheckTargetRef = useRef<string>(mergeTargetKey);
  mergeCheckTargetRef.current = mergeTargetKey;
  const mergeCheckSeqRef = useRef<number>(0);

  useEffect(() => {
    mergeCheckSeqRef.current += 1;
    setMergeChecking(false);
    setMergeConflictFiles([]);
    setMergeCheckError(null);
    setPendingGitAction(null);
  }, [mergeTargetKey]);

  const handleGenerateCommitMessage = async () => {
    if (generatingCommitMsg || !currentWorktreePath) return;
    setGeneratingCommitMsg(true);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/commit-message`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          worktree_path: currentWorktreePath,
          base_branch: resolvedBaseBranch,
        }),
      });
      const raw: unknown = await res.json();
      const data = isChangesRecord(raw) ? raw : null;
      if (data?.["status"] === "ok" && typeof data["message"] === "string" && data["message"].trim()) {
        setRightCommitMessage(data["message"].trim());
      } else {
        setToastMessage(
          typeof data?.["error"] === "string" && data["error"]
            ? data["error"]
            : "コミットメッセージの生成に失敗しました"
        );
      }
    } catch {
      setToastMessage("コミットメッセージの生成に失敗しました");
    } finally {
      setGeneratingCommitMsg(false);
    }
  };

  const extractPrBranchContext = (
    details: PrDetailsState | null | undefined,
    branch: string
  ) => {
    if (!details || details.branch !== branch) {
      return { prHeadBranches: undefined, latestBranchPrNumber: undefined, prFetchError: undefined };
    }
    const num = details.data?.number;
    return {
      prHeadBranches: num ? { [num]: details.branch } : undefined,
      latestBranchPrNumber: num,
      prFetchError: details.error || undefined,
    };
  };

  const handleMergeWithConflictCheck = async () => {
    if (mergeChecking || !currentWorktreeBranch) return;
    const requestTargetKey = mergeTargetKey;
    const requestSeq = ++mergeCheckSeqRef.current;
    const isStale = () =>
      mergeCheckSeqRef.current !== requestSeq || mergeCheckTargetRef.current !== requestTargetKey;
    setMergeChecking(true);
    setMergeConflictFiles([]);
    setMergeCheckError(null);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/merge-check`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          branch: currentWorktreeBranch,
          base_branch: resolvedBaseBranch,
        }),
      });
      const raw: unknown = await res.json().catch(() => null);
      if (isStale()) return;
      const parsed = parseMergeCheckResponse(raw, res.ok, res.status);
      if (parsed.conflicts.length > 0) {
        setMergeConflictFiles(parsed.conflicts);
        return;
      }
      if (parsed.errorMessage) {
        setMergeCheckError(parsed.errorMessage);
        return;
      }
      setPendingGitAction("merge_base");
    } catch {
      if (isStale()) return;
      setMergeCheckError("マージコンフリクトの確認に失敗しました");
    } finally {
      if (!isStale()) {
        setMergeChecking(false);
      }
    }
  };

  const modFiles = rightChangesDiff?.modifiedFiles ?? [];
  const filterQ = rightChangesFilter.trim().toLowerCase();
  const visibleModFiles = useMemo(
    () => modFiles.filter((f) => (filterQ ? f.toLowerCase().includes(filterQ) : true)),
    [modFiles, filterQ]
  );
  const activeDiffFile =
    rightChangesSelectedFile && modFiles.includes(rightChangesSelectedFile)
      ? rightChangesSelectedFile
      : visibleModFiles[0] || modFiles[0] || "(変更ファイルなし)";

  const rawUnified =
    rightChangesDiff?.unifiedDiff || rightChangesDiff?.diffText || "";
  const validAggregateDiff =
    rawUnified.trim() &&
    !rawUnified.includes("Working Tree") &&
    !rawUnified.includes("取得できませんでした")
      ? rawUnified
      : "";
  const matchedAggregateBlock = useMemo(
    () => findExactFileDiffBlock(validAggregateDiff, activeDiffFile),
    [validAggregateDiff, activeDiffFile]
  );

  const perFileCacheKey = `${currentWorktreePath}::${currentWorktreeBranch}::${activeDiffFile}`;

  useEffect(() => {
    setPerFileDiffs({});
  }, [rightChangesDiff]);

  useEffect(() => {
    if (
      activeTab.kind === "page" ||
      !activeDiffFile ||
      activeDiffFile === "(変更ファイルなし)" ||
      matchedAggregateBlock ||
      perFileDiffs[perFileCacheKey] !== undefined ||
      (!currentWorktreePath && !currentWorktreeBranch)
    ) {
      return;
    }
    let cancelled = false;
    setPerFileLoading(true);
    apiFetch(`${BRIDGE_BASE_URL}/api/worktree/diff`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        worktree_path: currentWorktreePath,
        branch: currentWorktreeBranch,
        file_path: activeDiffFile,
      }),
    })
      .then((res): Promise<unknown> => res.json())
      .then((raw) => {
        if (cancelled) return;
        const data = isChangesRecord(raw) ? raw : {};
        const fetched =
          typeof data["unified_diff"] === "string"
            ? data["unified_diff"]
            : typeof data["diff"] === "string"
            ? data["diff"]
            : "";
        const exact = findExactFileDiffBlock(fetched, activeDiffFile) ?? "";
        setPerFileDiffs((prev) => ({ ...prev, [perFileCacheKey]: exact }));
      })
      .catch(() => {
        if (!cancelled) {
          setPerFileDiffs((prev) => ({ ...prev, [perFileCacheKey]: "" }));
        }
      })
      .finally(() => {
        if (!cancelled) setPerFileLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [
    activeTab.kind,
    activeDiffFile,
    matchedAggregateBlock,
    perFileCacheKey,
    perFileDiffs,
    currentWorktreePath,
    currentWorktreeBranch,
  ]);

  const handleToggleStageFile = async (filePath: string, currentlyStaged: boolean) => {
    if (stagingFile) return;
    setStagingFile(filePath);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/stage`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          worktree_path: currentWorktreePath,
          branch: currentWorktreeBranch,
          file_path: filePath,
          staged: !currentlyStaged,
        }),
      });
      const raw: unknown = await res.json().catch(() => null);
      const data = isChangesRecord(raw) ? raw : null;
      if (!res.ok || data?.["status"] === "error") {
        setToastMessage(
          typeof data?.["error"] === "string" && data["error"]
            ? data["error"]
            : "ステージ状態の変更に失敗しました"
        );
        return;
      }
      handleLoadRightChangesDiff(currentWorktreePath, currentWorktreeBranch);
    } catch {
      setToastMessage("ステージ状態の変更に失敗しました");
    } finally {
      setStagingFile(null);
    }
  };

  const handleQuoteLine = (lineNumStr: string, lineText: string) => {
    const lineNum = parseInt(lineNumStr, 10);
    if (!Number.isFinite(lineNum) || lineNum <= 0) return;
    if (onQuoteDiffLine) {
      onQuoteDiffLine(activeDiffFile, lineNum, lineText);
      return;
    }
    const snippet = `\`${activeDiffFile}#L${lineNum}\`:\n\`\`\`\n${lineText}\n\`\`\``;
    setPromptInput((prev) => (prev ? `${prev}\n\n${snippet}` : snippet));
    setToastMessage(`✓ ${activeDiffFile}#L${lineNum} を入力欄へ引用しました`);
    promptTextareaRef.current?.focus();
  };

  const isNarrowDiffWidth = diffContainerWidth > 0 && diffContainerWidth < 520;
  const effectiveDiffViewMode: "unified" | "split" = isNarrowDiffWidth
    ? "unified"
    : diffViewMode;

  const resolvedFileBlock =
    matchedAggregateBlock || perFileDiffs[perFileCacheKey] || "";
  const parsedDiffRows = useMemo(
    () => (resolvedFileBlock ? parseDiffBlockRows(resolvedFileBlock) : []),
    [resolvedFileBlock]
  );
  const splitDiffRows = useMemo(
    () =>
      effectiveDiffViewMode === "split" ? buildSplitDiffRows(parsedDiffRows) : [],
    [effectiveDiffViewMode, parsedDiffRows]
  );
  const totalAdditions = useMemo(
    () => (rightChangesDiff?.fileStats ?? []).reduce((acc, s) => acc + s.additions, 0),
    [rightChangesDiff?.fileStats]
  );
  const totalDeletions = useMemo(
    () => (rightChangesDiff?.fileStats ?? []).reduce((acc, s) => acc + s.deletions, 0),
    [rightChangesDiff?.fileStats]
  );
  const statByPath = useMemo(() => {
    const map = new Map<string, ExtendedFileStat>();
    for (const s of rightChangesDiff?.fileStats ?? []) {
      map.set(s.path, s);
    }
    return map;
  }, [rightChangesDiff?.fileStats]);

  return (
    <>
      {/* eslint-disable-next-line complexity -- 大規模既存変更ペインコンポーネントのため段階的に分割予定 */}
      {(() => {
                if (activeTab.kind === "page") {
                  return (
                    <div className="codex-use-surface">
                      <div className="codex-use-card">
                        <div className="codex-use-header">
                          <span className="codex-use-title">
                            <IconPageNote />
                            <span>作業ノート・設計ページ</span>
                          </span>
                          <button
                            type="button"
                            className="header-ghost-icon-btn"
                            style={{ fontSize: 10.5, padding: "2px 8px" }}
                            onClick={() => {
                              setPromptInput((prev) =>
                                prev
                                  ? `${prev}\n\n${activeTab.pageMarkdown || ""}`
                                  : activeTab.pageMarkdown || ""
                              );
                              setToastMessage(
                                "✓ ページ内容をメインチャット入力欄へ挿入しました"
                              );
                            }}
                          >
                            チャットへ挿入
                          </button>
                        </div>
                        <textarea
                          value={activeTab.pageMarkdown || ""}
                          onChange={(e) => {
                            const val = e.target.value;
                            setRightTabs((prev) =>
                              prev.map((t) =>
                                t.id === activeTab.id
                                  ? { ...t, pageMarkdown: val }
                                  : t
                              )
                            );
                          }}
                          style={{
                            width: "100%",
                            minHeight: 320,
                            background: "#090a0d",
                            color: "#e4e4e7",
                            border: "1px solid rgba(255,255,255,0.08)",
                            borderRadius: 8,
                            padding: 10,
                            fontSize: 12,
                            lineHeight: 1.5,
                            resize: "vertical",
                          }}
                        />
                      </div>
                    </div>
                  );
                }

                /* ==================== TAB 8: CHANGES (Per-File Filtered Unified/Split Diff & File Tree) ==================== */
                const activeFileIdx =
                  modFiles.length > 0
                    ? Math.max(0, modFiles.indexOf(activeDiffFile))
                    : 0;

                const uncommittedModFiles = modFiles.filter(
                  (fp) => statByPath.get(fp)?.uncommitted !== false
                );
                const visibleUncommittedFiles = visibleModFiles.filter(
                  (fp) => statByPath.get(fp)?.uncommitted !== false
                );
                const visibleCommittedFiles = visibleModFiles.filter(
                  (fp) => statByPath.get(fp)?.uncommitted === false
                );
                const isActiveFileUncommitted =
                  statByPath.get(activeDiffFile)?.uncommitted !== false;
                const hasUncommittedChanges = uncommittedModFiles.length > 0;

                const totalAdds = rightChangesDiff?.additions ?? 0;
                const totalDels = rightChangesDiff?.deletions ?? 0;
                const activeFileAdds = parsedDiffRows.filter(
                  (r) => r.kind === "add"
                ).length;
                const activeFileDels = parsedDiffRows.filter(
                  (r) => r.kind === "del"
                ).length;

                return (
                  <div className="codex-changes-panel">
                    {/* 1. Top Sub-Header Bar */}
                    <div className="codex-subtoolbar">
                      <div className="codex-subtoolbar-left">
                        <button
                          type="button"
                          className="codex-subtoolbar-icon-btn"
                          title="変更差分を再読み込み"
                          aria-label="変更差分を再読み込み"
                          onClick={() => handleLoadRightChangesDiff()}
                        >
                          <IconRefresh />
                        </button>
                        <button
                          type="button"
                          className="codex-subtoolbar-pill branch-route-pill"
                          onClick={() =>
                            handleOpenDiffModal(
                              activeQuickSession?.title ||
                                focusedSubItem?.title ||
                                workspaceInfo.repoName,
                              currentWorktreeBranch,
                              currentWorktreePath
                            )
                          }
                          title="全画面Unified Diffモーダルを開く"
                        >
                          <IconBranch />
                          <span>{currentWorktreeBranch}</span>
                          <IconArrowRight />
                          <span>origin/{resolvedBaseBranch}</span>
                        </button>
                        <span className="codex-changes-top-stats">
                          <span className="diff-plus">+{totalAdds}</span>{" "}
                          <span className="diff-minus">-{totalDels}</span>
                        </span>
                      </div>

                      <div className="codex-subtoolbar-right">
                        <button
                          type="button"
                          className="codex-subtoolbar-icon-btn"
                          title="全画面Diff"
                          aria-label="全画面Diff"
                          onClick={() =>
                            handleOpenDiffModal(
                              activeQuickSession?.title ||
                                focusedSubItem?.title ||
                                workspaceInfo.repoName,
                              currentWorktreeBranch,
                              currentWorktreePath
                            )
                          }
                        >
                          <IconExpandPanel />
                        </button>
                        <button
                          type="button"
                          className={`codex-subtoolbar-icon-btn ${
                            rightFilesTreeOpen ? "active-blue" : ""
                          }`}
                          title="ファイル一覧"
                          aria-label="ファイル一覧"
                          aria-expanded={rightFilesTreeOpen}
                          onClick={() => setRightFilesTreeOpen((v) => !v)}
                        >
                          <IconFolder />
                        </button>
                      </div>
                    </div>

                    {/* 2. Tracked Changes Notice & Commit Card (only when changes exist) */}
                    {modFiles.length === 0 ? (
                      <div className="codex-changes-clean-state">
                        <span className="codex-changes-clean-title">
                          変更差分はありません
                        </span>
                        <span className="codex-changes-clean-branch">
                          {currentWorktreeBranch}
                        </span>
                      </div>
                    ) : (
                      <div className="codex-changes-notice-card">
                        <div className="codex-changes-commit-row">
                          <input
                            type="text"
                            className="codex-changes-commit-input"
                            value={rightCommitMessage}
                            onChange={(e) =>
                              setRightCommitMessage(e.target.value)
                            }
                            placeholder="コミットメッセージ"
                          />
                          <button
                            type="button"
                            className="codex-changes-notice-btn ai-commit-btn"
                            disabled={generatingCommitMsg || !currentWorktreePath}
                            onClick={() => void handleGenerateCommitMessage()}
                            title="AIでコミットメッセージを生成"
                          >
                            <IconSparkles />
                            <span>{generatingCommitMsg ? "生成中..." : "AI生成"}</span>
                          </button>
                        </div>
                        <div
                          className="changes-git-summary-strip"
                          data-testid="changes-git-target-summary"
                        >
                          <span
                            className="changes-git-summary-branch"
                            title={`${currentWorktreeBranch} → ${resolvedBaseBranch}`}
                          >
                            対象: {currentWorktreeBranch} → {resolvedBaseBranch}
                          </span>
                          <span className="changes-git-summary-stats">
                            <span>{modFiles.length}ファイル</span>
                            <span className="diff-plus">+{totalAdditions}</span>
                            <span className="diff-minus">-{totalDeletions}</span>
                          </span>
                        </div>
                        <div className="changes-action-groups">
                          <div className="changes-action-group-publish">
                            <button
                              type="button"
                              className="codex-changes-notice-btn"
                              disabled={!hasUncommittedChanges}
                              title={
                                hasUncommittedChanges
                                  ? "未コミットの変更をコミット"
                                  : "未コミットの変更はありません"
                              }
                              onClick={() =>
                                handleCommitWorktree({
                                  worktreePath: currentWorktreePath,
                                  branch: currentWorktreeBranch,
                                  title:
                                    activeQuickSession?.title ||
                                    focusedSubItem?.title ||
                                    workspaceInfo.repoName,
                                  sessionId:
                                    activeQuickSession?.id || focusedSubItem?.id,
                                  epicId: activeEpic?.id,
                                  message: rightCommitMessage,
                                })
                              }
                            >
                              コミット ({uncommittedModFiles.length})
                            </button>
                            <button
                              type="button"
                              data-testid="changes-create-pr-btn"
                              className="codex-changes-notice-btn is-impactful"
                              onClick={() => setPendingGitAction("create_pr")}
                            >
                              PR作成
                            </button>
                            <button
                              type="button"
                              data-testid="changes-merge-base-btn"
                              className="codex-changes-notice-btn is-impactful"
                              disabled={mergeChecking}
                              onClick={() => void handleMergeWithConflictCheck()}
                            >
                              {mergeChecking ? "確認中..." : "baseへマージ"}
                            </button>
                            {matchingDraftPr && (
                              <button
                                type="button"
                                data-testid="changes-mark-ready-btn"
                                className="codex-changes-notice-btn"
                                onClick={() => {
                                  const { prHeadBranches, latestBranchPrNumber, prFetchError } =
                                    extractPrBranchContext(prDetailsState, gitTarget.branch);
                                  if (prFetchError) {
                                    setPendingGitAction(null);
                                    setMergeCheckError(
                                      "PR の最新状態の取得に失敗したため Ready 操作を中止しました"
                                    );
                                    return;
                                  }
                                  const resolvedPrNumber = resolveSessionDraftPrNumber(
                                    matchingDraftPr,
                                    focusedSubItem,
                                    {
                                      branch: gitTarget.branch,
                                      prHeadBranches,
                                      latestBranchPrNumber,
                                      prFetchError,
                                    }
                                  );
                                  if (resolvedPrNumber === undefined) {
                                    setPendingGitAction(null);
                                    setMergeCheckError(
                                      matchingDraftPr.prNumber === undefined && !prHeadBranches
                                        ? "対象ブランチの Draft PR 番号を一意に特定できないため Ready 操作を中止しました。「PR確認」で対象 PR を取得してください"
                                        : "対象ブランチの Draft PR 番号を一意に特定できないため Ready 操作を中止しました"
                                    );
                                    return;
                                  }
                                  setPendingGitAction({
                                    kind: "mark_pr_ready",
                                    changeId: matchingDraftPr.id,
                                    epicId: gitTarget.epicId,
                                    sessionId: gitTarget.sessionId,
                                    branch: gitTarget.branch,
                                    prNumber: resolvedPrNumber,
                                    targetLabel:
                                      matchingDraftPr.repoAndPr || matchingDraftPr.title,
                                  });
                                }}
                              >
                                Ready にする
                              </button>
                            )}
                          </div>
                          <div className="changes-action-group-inspect">
                            <button
                              type="button"
                              className="codex-changes-notice-btn"
                              aria-expanded={prDetailsOpen}
                              onClick={() => {
                                if (!prDetailsOpen) {
                                  setPrDetailsOpen(true);
                                  if (
                                    !prDetailsState ||
                                    prDetailsState.branch !== currentWorktreeBranch
                                  ) {
                                    handleLoadPrDetails(
                                      currentWorktreeBranch,
                                      currentWorktreePath
                                    );
                                  }
                                } else {
                                  setPrDetailsOpen(false);
                                }
                              }}
                            >
                              PR確認
                            </button>
                          </div>
                        </div>
                        {pendingGitAction && (
                          <div
                            className="changes-confirm-bar"
                            data-testid="changes-action-confirm"
                            role="region"
                            aria-label="Git 操作の確認"
                          >
                            <div className="changes-confirm-title">
                              {pendingGitAction === "merge_base"
                                ? "base へマージを実行しますか？（コンフリクトなし）"
                                : pendingGitAction === "create_pr"
                                  ? "PR 作成を実行しますか？"
                                  : "PR を Ready for Review に変更しますか？"}
                            </div>
                            <div className="changes-confirm-detail">
                              {typeof pendingGitAction === "object"
                                ? `対象: #${pendingGitAction.prNumber ?? "?"} · ${pendingGitAction.targetLabel}（ブランチ: ${pendingGitAction.branch ?? gitTarget.branch}）`
                                : `対象: ${currentWorktreeBranch} → ${resolvedBaseBranch}（${modFiles.length}ファイル / +${totalAdditions} -${totalDeletions}）`}
                            </div>
                            <div className="changes-confirm-actions">
                              <button
                                type="button"
                                className="btn-secondary-sm"
                                data-testid="changes-confirm-cancel"
                                onClick={() => setPendingGitAction(null)}
                              >
                                キャンセル
                              </button>
                              <button
                                type="button"
                                className="btn-primary-sm"
                                data-testid="changes-confirm-execute"
                                onClick={() => {
                                  const action = pendingGitAction;
                                  setPendingGitAction(null);
                                  if (action === "merge_base") {
                                    handleMergeWorktreeToBase(
                                      gitTarget.branch,
                                      gitTarget.sessionId,
                                      gitTarget.epicId
                                    );
                                    return;
                                  }
                                  if (typeof action === "object") {
                                    const { prHeadBranches, latestBranchPrNumber, prFetchError } =
                                      extractPrBranchContext(prDetailsState, gitTarget.branch);
                                    const verified = verifyConfirmedMarkPrReady({
                                      action,
                                      gitTarget,
                                      matchingDraftPr,
                                      focusedSubItem,
                                      prHeadBranches,
                                      latestBranchPrNumber,
                                      prFetchError,
                                    });
                                    if (!verified.ok) {
                                      setMergeCheckError(verified.reason);
                                      return;
                                    }
                                    handleMarkPrReady(verified.target);
                                    return;
                                  }
                                  handleCreatePrFromWorktree(
                                    gitTarget.worktreePath,
                                    gitTarget.branch,
                                    gitTarget.title,
                                    gitTarget.sessionId,
                                    gitTarget.epicId
                                  );
                                }}
                              >
                                実行する
                              </button>
                            </div>
                          </div>
                        )}
                      </div>
                    )}

                    {(mergeConflictFiles.length > 0 || mergeCheckError) && (
                      <div
                        role="alert"
                        style={{
                          margin: "0 12px 8px",
                          padding: "8px 10px",
                          borderRadius: 8,
                          border: "1px solid rgba(248, 113, 113, 0.35)",
                          background: "rgba(248, 113, 113, 0.08)",
                          color: "#fca5a5",
                          fontSize: 11.5,
                        }}
                      >
                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                          <span style={{ display: "inline-flex", alignItems: "center", gap: 6, fontWeight: 600 }}>
                            <IconAlertTriangle />
                            {mergeCheckError
                              ? mergeCheckError
                              : `マージコンフリクトが検出されました (${mergeConflictFiles.length}件)`}
                          </span>
                          <button
                            type="button"
                            className="codex-context-chip-remove"
                            aria-label="コンフリクト警告を閉じる"
                            onClick={() => {
                              setMergeConflictFiles([]);
                              setMergeCheckError(null);
                            }}
                          >
                            <IconClose />
                          </button>
                        </div>
                        {mergeConflictFiles.length > 0 && (
                          <ul style={{ margin: "6px 0 0", paddingLeft: 18, color: "#fecaca" }}>
                            {mergeConflictFiles.map((f) => (
                              <li key={f}>{f}</li>
                            ))}
                          </ul>
                        )}
                      </div>
                    )}

                    {/* PR Checks & Review Comments Panel (hidden by default) */}
                    {(prDetailsOpen || Boolean(prDetailsState?.data)) && (
                      <div className="codex-pr-details-card">
                      <div className="codex-pr-details-header">
                        <button
                          type="button"
                          className="codex-pr-details-toggle"
                          onClick={() => {
                            if (!prDetailsOpen && (!prDetailsState || prDetailsState.branch !== currentWorktreeBranch)) {
                              handleLoadPrDetails(currentWorktreeBranch, currentWorktreePath);
                            } else {
                              setPrDetailsOpen((v) => !v);
                            }
                          }}
                        >
                          <IconBranch />
                          <span>PR チェック・レビュー</span>
                          {prDetailsState?.data && (
                            <span className="codex-pr-badge">
                              #{prDetailsState.data.number}{" "}
                              {prDetailsState.data.isDraft
                                ? "Draft"
                                : prDetailsState.data.state}
                            </span>
                          )}
                        </button>
                        <button
                          type="button"
                          className="codex-changes-notice-btn"
                          onClick={() => {
                            handleLoadPrDetails(
                              currentWorktreeBranch,
                              currentWorktreePath
                            );
                          }}
                        >
                          {prDetailsState?.loading ? "取得中..." : "PR状況を取得"}
                        </button>
                      </div>
                      {prDetailsOpen && (
                        <div className="codex-pr-details-body">
                          {prDetailsState?.loading ? (
                            <div className="codex-pr-muted">
                              GitHub から PR チェック・レビューを読み込み中...
                            </div>
                          ) : prDetailsState?.error ? (
                            <div className="codex-pr-muted">
                              {prDetailsState.error}
                            </div>
                          ) : prDetailsState?.data ? (
                            <>
                              <div className="codex-pr-meta-row">
                                <a
                                  href={prDetailsState.data.url}
                                  target="_blank"
                                  rel="noreferrer"
                                  className="codex-pr-title-link"
                                >
                                  #{prDetailsState.data.number}{" "}
                                  {prDetailsState.data.title}
                                </a>
                                {prDetailsState.data.reviewDecision && (
                                  <span className="codex-pr-badge">
                                    {prDetailsState.data.reviewDecision}
                                  </span>
                                )}
                              </div>
                              {prDetailsState.data.checks.length > 0 && (
                                <div className="codex-pr-checks-row">
                                  {prDetailsState.data.checks.map((chk, idx) => {
                                    const conc = (
                                      chk.conclusion ||
                                      chk.status ||
                                      ""
                                    ).toUpperCase();
                                    const isFail = [
                                      "FAILURE",
                                      "TIMED_OUT",
                                      "CANCELLED",
                                      "ERROR",
                                    ].includes(conc);
                                    const isPass = conc === "SUCCESS";
                                    return (
                                      <span
                                        key={`${chk.name}-${idx}`}
                                        className={`codex-pr-check-pill ${
                                          isFail
                                            ? "fail"
                                            : isPass
                                            ? "pass"
                                            : "pending"
                                        }`}
                                        title={chk.detailsUrl || conc}
                                      >
                                        {isFail ? (
                                          <IconXCircle />
                                        ) : (
                                          <IconCheckCircle />
                                        )}
                                        <span>{chk.name}</span>
                                      </span>
                                    );
                                  })}
                                  {prDetailsState.data.checks.some((chk) =>
                                    [
                                      "FAILURE",
                                      "TIMED_OUT",
                                      "CANCELLED",
                                      "ERROR",
                                    ].includes(
                                      (
                                        chk.conclusion ||
                                        chk.status ||
                                        ""
                                      ).toUpperCase()
                                    )
                                  ) && (
                                    <button
                                      type="button"
                                      className="codex-changes-notice-btn"
                                      onClick={() => {
                                        const prData = prDetailsState.data;
                                        if (!prData) return;
                                        const failed = prData.checks
                                          .filter((chk) =>
                                            [
                                              "FAILURE",
                                              "TIMED_OUT",
                                              "CANCELLED",
                                              "ERROR",
                                            ].includes(
                                              (
                                                chk.conclusion ||
                                                chk.status ||
                                                ""
                                              ).toUpperCase()
                                            )
                                          )
                                          .map(
                                            (c) =>
                                              `${c.name}${
                                                c.detailsUrl
                                                  ? ` (${c.detailsUrl})`
                                                  : ""
                                              }`
                                          )
                                          .join(", ");
                                        setPromptInput(
                                          `PR #${prData.number} の失敗したCIチェックを調査して修正してください: ${failed}`
                                        );
                                        promptTextareaRef.current?.focus();
                                      }}
                                    >
                                      失敗CIを修正
                                    </button>
                                  )}
                                </div>
                              )}
                              {prDetailsState.data.comments.length > 0 && (
                                <div className="codex-pr-comments-list">
                                  {prDetailsState.data.comments
                                    .slice(-4)
                                    .map((c, idx) => (
                                      <div
                                        key={idx}
                                        className="codex-pr-comment-item"
                                      >
                                        <span className="codex-pr-comment-author">
                                          @{c.author}
                                          {c.state ? ` (${c.state})` : ""}
                                        </span>
                                        <span className="codex-pr-comment-body">
                                          {c.body}
                                        </span>
                                      </div>
                                    ))}
                                </div>
                              )}
                            </>
                          ) : (
                            <div className="codex-pr-muted">
                              PR状況を取得して表示
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                    )}

                    {/* 3. Responsive Split Area: Stacked Top Tree (narrow/split) or Left Tree (wide+unified) + Diff Viewer */}
                    {/* eslint-disable-next-line complexity -- 大規模既存変更ペインのツリースプリット領域のため許容 */}
                    {(modFiles.length > 0 || parsedDiffRows.length > 0) && (() => {
                      const isStackedLayout = !isWideDock || diffViewMode === "split";
                      return (
                    <div
                      className={`codex-split-workspace ${
                        isStackedLayout ? "is-stacked" : "is-tree-left"
                      }`}
                    >
                      {rightFilesTreeOpen && (
                        <div
                          className={`codex-split-tree ${
                            isStackedLayout ? "is-top-stacked" : ""
                          }`.trim()}
                        >
                          <div className="codex-tree-search-box">
                            <IconSearch />
                            <input
                              ref={treeSearchInputRef}
                              type="text"
                              className="codex-tree-search-input"
                              placeholder="ファイル検索"
                              value={rightChangesFilter}
                              onChange={(e) =>
                                setRightChangesFilter(e.target.value)
                              }
                            />
                          </div>

                          <div className="codex-tree-scroll">
                            <div className="codex-tree-section-hdr">
                              <span>未コミット変更 ({visibleUncommittedFiles.length})</span>
                            </div>
                            {visibleUncommittedFiles.map((fp) => (
                              <UncommittedTreeRow
                                key={fp}
                                fp={fp}
                                isSelected={fp === activeDiffFile}
                                stat={statByPath.get(fp)}
                                isStaging={stagingFile === fp}
                                onSelect={setRightChangesSelectedFile}
                                onToggleStage={(filePath, staged) => {
                                  void handleToggleStageFile(filePath, staged);
                                }}
                              />
                            ))}

                            {visibleCommittedFiles.length > 0 && (
                              <>
                                <div className="codex-tree-divider" />
                                <div className="codex-tree-section-hdr">
                                  <span>ブランチコミット済 ({visibleCommittedFiles.length})</span>
                                </div>
                                {visibleCommittedFiles.map((fp) => {
                                  const isSel = fp === activeDiffFile;
                                  const stat = statByPath.get(fp);
                                  const fAdd = stat?.additions ?? 0;
                                  const fDel = stat?.deletions ?? 0;
                                  const fStatus = stat?.status;
                                  return (
                                    <button
                                      key={fp}
                                      type="button"
                                      className={`codex-tree-row ${
                                        isSel ? "selected" : ""
                                      }`}
                                      onClick={() =>
                                        setRightChangesSelectedFile(fp)
                                      }
                                      title={fp}
                                    >
                                      <span className="codex-tree-row-left">
                                        <IconFile />
                                        <span className="codex-tree-row-name">
                                          {fp}
                                        </span>
                                      </span>
                                      <span className="codex-tree-row-right">
                                        {fStatus && (
                                          <span className="codex-file-status-tag">
                                            {fStatus}
                                          </span>
                                        )}
                                        <span className="diff-plus">+{fAdd}</span>
                                        <span className="diff-minus">-{fDel}</span>
                                      </span>
                                    </button>
                                  );
                                })}
                              </>
                            )}

                            {/* Compact Epic / Session PR & Merge Controls inside the tree footer */}
                            <div className="codex-tree-divider" />
                            <div className="codex-tree-section-hdr">
                              <IconChevronDown />
                              <span>Worktree & PR 操作</span>
                            </div>
                            <button
                              type="button"
                              className="codex-tree-row"
                              disabled={mergeChecking}
                              onClick={() => void handleMergeWithConflictCheck()}
                            >
                              <span className="codex-tree-row-left">
                                <IconMerge />
                                <span className="codex-tree-row-name">
                                  {mergeChecking ? "コンフリクト確認中..." : "baseへマージ"}
                                </span>
                              </span>
                            </button>
                            <button
                              type="button"
                              className="codex-tree-row"
                              onClick={() =>
                                handleOpenDiffModal(
                                  activeQuickSession?.title ||
                                    focusedSubItem?.title ||
                                    workspaceInfo.repoName,
                                  currentWorktreeBranch,
                                  currentWorktreePath
                                )
                              }
                            >
                              <span className="codex-tree-row-left">
                                <IconDiff />
                                <span className="codex-tree-row-name">
                                  全画面Diffで比較
                                </span>
                              </span>
                            </button>
                          </div>
                        </div>
                      )}

                      <div className="codex-split-main" ref={diffMainRef}>
                        {/* File Diff Header */}
                        <div className="codex-diff-file-header">
                          <div className="codex-diff-file-left">
                            <IconFile />
                            <span className="codex-diff-file-name">
                              {activeDiffFile}
                            </span>
                            <span className="diff-plus">
                              +{activeFileAdds}
                            </span>
                            <span className="diff-minus">
                              -{activeFileDels}
                            </span>
                          </div>
                          <div className="codex-diff-file-actions">
                            {modFiles.length > 1 && (
                              <div className="codex-changes-stepper-arrows">
                                <button
                                  type="button"
                                  className="codex-stepper-btn"
                                  aria-label="前のファイル"
                                  disabled={activeFileIdx <= 0}
                                  onClick={() => {
                                    const prevFile = modFiles[Math.max(0, activeFileIdx - 1)];
                                    if (prevFile) setRightChangesSelectedFile(prevFile);
                                  }}
                                >
                                  <IconChevronLeft />
                                </button>
                                <span className="codex-changes-stepper-count">
                                  {activeFileIdx + 1}/{modFiles.length}
                                </span>
                                <button
                                  type="button"
                                  className="codex-stepper-btn"
                                  aria-label="次のファイル"
                                  disabled={activeFileIdx >= modFiles.length - 1}
                                  onClick={() => {
                                    const nextFile =
                                      modFiles[Math.min(modFiles.length - 1, activeFileIdx + 1)];
                                    if (nextFile) setRightChangesSelectedFile(nextFile);
                                  }}
                                >
                                  <IconChevronRight />
                                </button>
                              </div>
                            )}
                            <div className="codex-diff-mode-toggle" role="group" aria-label="差分表示形式">
                              <button
                                type="button"
                                data-testid="diff-mode-unified-btn"
                                className={`codex-diff-mini-btn ${effectiveDiffViewMode === "unified" ? "active" : ""}`}
                                onClick={() => setDiffViewMode("unified")}
                                title="Unified 表示"
                              >
                                Unified
                              </button>
                              <button
                                type="button"
                                data-testid="diff-mode-split-btn"
                                className={`codex-diff-mini-btn ${effectiveDiffViewMode === "split" ? "active" : ""}`}
                                onClick={() => setDiffViewMode("split")}
                                title={
                                  isNarrowDiffWidth
                                    ? "幅が狭いため Unified を優先表示中（広げると Split に切り替わります）"
                                    : "Split 表示"
                                }
                              >
                                Split
                              </button>
                            </div>
                            {isNarrowDiffWidth && diffViewMode === "split" && (
                              <span
                                className="codex-diff-auto-unified-hint"
                                data-testid="diff-auto-unified-hint"
                              >
                                狭幅のため Unified 表示中
                              </span>
                            )}
                            {modFiles.includes(activeDiffFile) && (
                              <button
                                type="button"
                                className="codex-diff-mini-btn"
                                title="ファイルパスをコピー"
                                aria-label="ファイルパスをコピー"
                                onClick={() => {
                                  navigator.clipboard.writeText(activeDiffFile).catch(() => {});
                                  setToastMessage(`✓ パスをコピーしました: ${activeDiffFile}`);
                                }}
                              >
                                <IconCopy />
                              </button>
                            )}
                            {modFiles.includes(activeDiffFile) && (
                              <button
                                type="button"
                                className="codex-diff-mini-btn"
                                disabled={!hasUncommittedChanges || !isActiveFileUncommitted}
                                title={
                                  !hasUncommittedChanges || !isActiveFileUncommitted
                                    ? "未コミットの変更のみ破棄できます"
                                    : "このファイルの変更を破棄"
                                }
                                onClick={() =>
                                  handleDiscardActiveDiffFile(
                                    activeDiffFile,
                                    currentWorktreePath,
                                    currentWorktreeBranch
                                  )
                                }
                              >
                                <IconTrash />
                              </button>
                            )}
                            <button
                              type="button"
                              className="codex-diff-mini-btn"
                              title="ファイルタブでこのファイルを開く"
                              onClick={() =>
                                openOrActivateRightTab("files", {
                                  title: "ファイル",
                                  filePath: activeDiffFile,
                                })
                              }
                            >
                              <IconExternalIde />
                            </button>
                          </div>
                        </div>

                        {/* Unmodified lines bar */}
                        {parsedDiffRows.length > 0 && (
                          <div className="codex-diff-expand-bar">
                            <IconChevronUp />
                            <span>変更されていない行 · {currentWorktreeBranch}</span>
                          </div>
                        )}

                        {/* Dual-Line-Number Highlighted Diff Rows */}
                        <div className="codex-inline-diff-list" style={{ overflowX: "auto" }}>
                          {perFileLoading && parsedDiffRows.length === 0 ? (
                            <div className="codex-diff-empty-state">
                              差分を読み込み中...
                            </div>
                          ) : parsedDiffRows.length === 0 ? (
                            <div className="codex-diff-empty-state">
                              変更差分はありません
                            </div>
                          ) : effectiveDiffViewMode === "split" ? (
                            <div className="codex-diff-split-grid">
                              {splitDiffRows.map((row, rIdx) => (
                                <SplitDiffRowItem
                                  key={rIdx}
                                  row={row}
                                  onQuoteLine={handleQuoteLine}
                                />
                              ))}
                            </div>
                          ) : (
                            parsedDiffRows.map((row, rIdx) => {
                              const quoteNum = row.newNum || row.oldNum;
                              const canQuote = row.kind !== "hunk" && Boolean(quoteNum);
                              return (
                                <div
                                  key={rIdx}
                                  className={`codex-inline-diff-row kind-${row.kind}`}
                                >
                                  {canQuote ? (
                                    <button
                                      type="button"
                                      className="codex-diff-ln codex-diff-ln-btn"
                                      title={`L${quoteNum} を引用レビュー`}
                                      onClick={() => handleQuoteLine(quoteNum, row.text)}
                                    >
                                      {row.oldNum}
                                    </button>
                                  ) : (
                                    <span className="codex-diff-ln">{row.oldNum}</span>
                                  )}
                                  {canQuote ? (
                                    <button
                                      type="button"
                                      className="codex-diff-ln codex-diff-ln-btn"
                                      title={`L${quoteNum} を引用レビュー`}
                                      onClick={() => handleQuoteLine(quoteNum, row.text)}
                                    >
                                      {row.newNum}
                                    </button>
                                  ) : (
                                    <span className="codex-diff-ln">{row.newNum}</span>
                                  )}
                                  <span className="codex-diff-code">
                                    {row.text || " "}
                                  </span>
                                </div>
                              );
                            })
                          )}
                        </div>
                      </div>
                    </div>
                      );
                    })()}
                  </div>
                );
      })()}
    </>
  );
});
