import { useEffect, type Dispatch, type MouseEvent, type MutableRefObject, type SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  asNumber,
  asString,
  filterArray,
  isJsonRecord,
  isPrDetailsData,
  isWorktreeFileStat,
  readJsonRecord,
} from "../lib/workspaceGuards";
import type { ConfirmDialogOptions } from "./useProjectsAndSpaces";
import type { SessionPaneState } from "../lib/sessionUiState";
import type {
  PrDetailsState,
  RightChangesDiffState,
  RightDockTab,
  WorkspaceInfo,
} from "../types/kanban";

export interface UseRightWorkspaceDockParams {
  stateLoaded: boolean;
  isSwitchingRepoRef: MutableRefObject<boolean>;
  currentWorktreePath: string;
  currentWorktreeBranch: string;
  workspaceInfo: WorkspaceInfo;
  setRightChangesDiff: Dispatch<SetStateAction<RightChangesDiffState | null>>;
  setRepoFiles: Dispatch<SetStateAction<string[]>>;
  selectedRightFile: string;
  setSelectedRightFile: (val: string) => void;
  selectedRightFileContent: string;
  setSelectedRightFileContent: (val: string) => void;
  highlightedRightFileLine: number | null;
  setHighlightedRightFileLine: (val: number | null) => void;
  rightFileLoading: boolean;
  setRightFileLoading: (val: boolean) => void;
  rightFileDirty: boolean;
  setRightFileDirty: (val: boolean) => void;
  rightFileTruncated: boolean;
  setRightFileTruncated: (val: boolean) => void;
  rightFileEditMode: boolean;
  setRightFileEditMode: (val: boolean) => void;
  highlightedCodeRowRef: MutableRefObject<HTMLDivElement | null>;
  rightFileSearchMode: "files" | "grep";
  rightFileFilter: string;
  setRightGrepMatches: Dispatch<SetStateAction<Array<{ file: string; line: number; text: string }>>>;
  setRightGrepLoading: (val: boolean) => void;
  rightChangesSelectedFile: string;
  setRightChangesSelectedFile: (val: string) => void;
  setPrDetailsOpen: (val: boolean) => void;
  prDetailsState: PrDetailsState | null;
  setPrDetailsState: Dispatch<SetStateAction<PrDetailsState | null>>;
  rightTabs: RightDockTab[];
  setRightTabs: Dispatch<SetStateAction<RightDockTab[]>>;
  activeRightTabId: string;
  setActiveRightTabId: (val: string) => void;
  setConfirmDialogState: (val: ConfirmDialogOptions | null) => void;
  setToastMessage: (msg: string | null) => void;
  /** Slot of the session currently shown in the dock (null before the workspace is loaded). */
  getSessionSlot: () => string | null;
  /** Writes pane state of a session that is no longer shown (async work that finished late). */
  updateSessionPanes: (slot: string, update: (panes: SessionPaneState) => Partial<SessionPaneState>) => void;
}

function buildLoadingChangesDiff(
  prev: RightChangesDiffState | null,
  branch: string,
  worktreePath: string,
  fallbackRepoPath: string
): RightChangesDiffState {
  const base: RightChangesDiffState = prev ?? {
    loading: true,
    branch: branch || "main",
    worktreePath: worktreePath || fallbackRepoPath,
    diffText: "",
    unifiedDiff: "",
    additions: 0,
    deletions: 0,
    modifiedFiles: [],
  };
  return {
    ...base,
    loading: true,
    branch: branch || "main",
    worktreePath: worktreePath || fallbackRepoPath,
  };
}

function extractRawDiffText(data: Record<string, unknown> | null): string {
  if (!data) return "";
  if (typeof data["unified_diff"] === "string") return data["unified_diff"];
  return typeof data["diff"] === "string" ? data["diff"] : "";
}

function parseChangesDiffResponse(
  data: Record<string, unknown> | null,
  branch: string,
  worktreePath: string,
  fallbackRepoPath: string
): RightChangesDiffState {
  const rawDiff = extractRawDiffText(data);
  const rawModified = data?.["modified_files"];
  const modifiedFiles = Array.isArray(rawModified)
    ? rawModified.filter((f): f is string => typeof f === "string")
    : [];
  return {
    loading: false,
    branch: asString(data?.["branch"], branch || "main"),
    worktreePath: asString(data?.["worktree_path"], worktreePath || fallbackRepoPath),
    diffText: rawDiff || "(変更差分なし — Clean Working Tree)",
    unifiedDiff: rawDiff,
    additions: asNumber(data?.["additions"], 0),
    deletions: asNumber(data?.["deletions"], 0),
    modifiedFiles,
    fileStats: filterArray(data?.["file_stats"], isWorktreeFileStat),
  };
}

function isFileWriteSuccess(data: Record<string, unknown> | null): boolean {
  if (!data) return false;
  return data["status"] === "ok" || data["status"] === "saved" || data["saved"] === true;
}

export function useRightWorkspaceDock(params: UseRightWorkspaceDockParams) {
  const {
    stateLoaded,
    isSwitchingRepoRef,
    currentWorktreePath,
    currentWorktreeBranch,
    workspaceInfo,
    setRightChangesDiff,
    setRepoFiles,
    selectedRightFile,
    setSelectedRightFile,
    selectedRightFileContent,
    setSelectedRightFileContent,
    highlightedRightFileLine,
    setHighlightedRightFileLine,
    rightFileLoading,
    setRightFileLoading,
    rightFileDirty,
    setRightFileDirty,
    rightFileTruncated,
    setRightFileTruncated,
    rightFileEditMode,
    setRightFileEditMode,
    highlightedCodeRowRef,
    rightFileSearchMode,
    rightFileFilter,
    setRightGrepMatches,
    setRightGrepLoading,
    rightChangesSelectedFile,
    setRightChangesSelectedFile,
    setPrDetailsOpen,
    prDetailsState,
    setPrDetailsState,
    rightTabs,
    setRightTabs,
    activeRightTabId,
    setActiveRightTabId,
    setConfirmDialogState,
    setToastMessage,
    getSessionSlot,
    updateSessionPanes,
  } = params;

  type FilePanePatch = Partial<
    Pick<
      SessionPaneState,
      | "selectedRightFile"
      | "selectedRightFileContent"
      | "rightFileDirty"
      | "rightFileTruncated"
      | "rightFileEditMode"
      | "rightFileLoading"
    >
  >;
  // Async file work must land in the session that started it, not in whichever is shown now.
  const commitFilePane = (slot: string | null, patch: FilePanePatch) => {
    if (slot !== null && getSessionSlot() !== slot) {
      updateSessionPanes(slot, () => patch);
      return;
    }
    if (patch.selectedRightFile !== undefined) setSelectedRightFile(patch.selectedRightFile);
    if (patch.selectedRightFileContent !== undefined) setSelectedRightFileContent(patch.selectedRightFileContent);
    if (patch.rightFileDirty !== undefined) setRightFileDirty(patch.rightFileDirty);
    if (patch.rightFileTruncated !== undefined) setRightFileTruncated(patch.rightFileTruncated);
    if (patch.rightFileEditMode !== undefined) setRightFileEditMode(patch.rightFileEditMode);
    if (patch.rightFileLoading !== undefined) setRightFileLoading(patch.rightFileLoading);
  };

  const handleLoadRightChangesDiff = async (
    worktreePath = currentWorktreePath,
    branch = currentWorktreeBranch
  ) => {
    const slot = getSessionSlot();
    setRightChangesDiff((prev) =>
      buildLoadingChangesDiff(prev, branch, worktreePath, workspaceInfo.repoPath)
    );
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/git/worktree-diff`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ worktree_path: worktreePath || undefined, branch: branch || undefined }),
      });
      const data = await readJsonRecord(res);
      if (getSessionSlot() !== slot) return;
      setRightChangesDiff(
        parseChangesDiffResponse(data, branch, worktreePath, workspaceInfo.repoPath)
      );
    } catch {
      if (getSessionSlot() !== slot) return;
      setRightChangesDiff({
        loading: false,
        branch: branch || "main",
        worktreePath: worktreePath || workspaceInfo.repoPath,
        diffText: "ブリッジサーバーから git diff を取得できませんでした。",
        unifiedDiff: "",
        additions: 0,
        deletions: 0,
        modifiedFiles: [],
        fileStats: [],
      });
    }
  };

  const refreshWorkspaceFiles = async (targetPath = currentWorktreePath) => {
    const slot = getSessionSlot();
    try {
      const filesUrl = targetPath
        ? `${BRIDGE_BASE_URL}/api/workspace/files?worktree_path=${encodeURIComponent(targetPath)}`
        : `${BRIDGE_BASE_URL}/api/workspace/files`;
      const res = await apiFetch(filesUrl);
      const fData = await readJsonRecord(res);
      if (getSessionSlot() !== slot) return;
      if (fData && Array.isArray(fData["files"])) {
        setRepoFiles(fData["files"].filter((f): f is string => typeof f === "string"));
      }
    } catch {
      // ignore transient files refresh error
    }
  };

  useEffect(() => {
    if (!stateLoaded || isSwitchingRepoRef.current) return;
    void refreshWorkspaceFiles(currentWorktreePath);
  }, [stateLoaded, currentWorktreePath]);

  const loadRightFileImmediate = async (filePath: string, highlightLine?: number | null) => {
    const slot = getSessionSlot();
    const worktreePath = currentWorktreePath;
    setSelectedRightFile(filePath);
    setHighlightedRightFileLine(typeof highlightLine === "number" && highlightLine > 0 ? highlightLine : null);
    setRightFileLoading(true);
    setRightFileDirty(false);
    setRightFileTruncated(false);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/workspace/file-read`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ worktree_path: worktreePath || undefined, file_path: filePath }),
      });
      const data = await readJsonRecord(res);
      const isTrunc = Boolean(data?.["truncated"]);
      commitFilePane(slot, {
        rightFileTruncated: isTrunc,
        selectedRightFileContent: typeof data?.["content"] === "string" ? data["content"] : "",
        rightFileLoading: false,
        ...(isTrunc ? { rightFileEditMode: false } : {}),
      });
    } catch {
      commitFilePane(slot, {
        selectedRightFileContent: "// ファイルの読み込みに失敗しました",
        rightFileLoading: false,
      });
    }
  };

  const handleLoadRightFile = (filePath: string, highlightLine?: number | null) => {
    if (!filePath) return;
    if (rightFileDirty && selectedRightFile && selectedRightFile !== filePath) {
      setConfirmDialogState({
        open: true,
        title: "未保存の変更を破棄しますか？",
        message: `「${selectedRightFile}」に未保存の変更があります。破棄して「${filePath}」を開きますか？`,
        confirmLabel: "破棄して開く",
        destructive: true,
        onConfirm: () => {
          setConfirmDialogState(null);
          void loadRightFileImmediate(filePath, highlightLine);
        },
      });
      return;
    }
    void loadRightFileImmediate(filePath, highlightLine);
  };

  useEffect(() => {
    if (!rightFileLoading && !rightFileEditMode && highlightedRightFileLine && highlightedCodeRowRef.current) {
      highlightedCodeRowRef.current.scrollIntoView({ block: "center", behavior: "smooth" });
    }
  }, [highlightedRightFileLine, selectedRightFile, rightFileLoading, rightFileEditMode, highlightedCodeRowRef]);

  useEffect(() => {
    if (rightFileSearchMode !== "grep") {
      setRightGrepLoading(false);
      return;
    }
    const q = rightFileFilter.trim();
    if (!q) {
      setRightGrepMatches([]);
      setRightGrepLoading(false);
      return;
    }
    let cancelled = false;
    setRightGrepLoading(true);
    const timer = window.setTimeout(async () => {
      try {
        const res = await apiFetch(`${BRIDGE_BASE_URL}/api/workspace/search`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ query: q, worktree_path: currentWorktreePath || undefined, max_results: 80 }),
        });
        const data = await readJsonRecord(res);
        if (cancelled) return;
        const matches = data?.["status"] === "ok" && Array.isArray(data["matches"])
          ? filterArray(
              data["matches"],
              (m): m is { file: string; line: number; text: string } =>
                isJsonRecord(m) && typeof m["file"] === "string" && typeof m["line"] === "number" && typeof m["text"] === "string"
            )
          : [];
        setRightGrepMatches(matches);
      } catch {
        if (!cancelled) setRightGrepMatches([]);
      } finally {
        if (!cancelled) setRightGrepLoading(false);
      }
    }, 280);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [rightFileSearchMode, rightFileFilter, currentWorktreePath]);

  const handleSaveRightFile = async () => {
    if (!selectedRightFile) return;
    if (rightFileTruncated) {
      setToastMessage("ファイルサイズ上限により読み取り専用のため保存できません");
      return;
    }
    const slot = getSessionSlot();
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/workspace/file-write`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          worktree_path: currentWorktreePath || undefined,
          file_path: selectedRightFile,
          content: selectedRightFileContent,
        }),
      });
      const data = await readJsonRecord(res);
      if (isFileWriteSuccess(data) && data) {
        commitFilePane(slot, { rightFileDirty: false });
        const bytes = asNumber(data["bytes_written"] ?? data["byteSize"], 0);
        setToastMessage(`✓ 保存完了: ${selectedRightFile} (${bytes} bytes)`);
      } else {
        setToastMessage(`保存失敗: ${asString(data?.["message"] || data?.["error"], "エラー")}`);
      }
    } catch {
      setToastMessage("ファイル保存リクエストに失敗しました");
    }
  };

  const handleCreateNewRightFile = async (filePath: string): Promise<boolean> => {
    const clean = filePath.trim();
    if (!clean) return false;
    const slot = getSessionSlot();
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/workspace/file-write`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ worktree_path: currentWorktreePath || undefined, file_path: clean, content: "" }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || data?.["status"] !== "ok") {
        setToastMessage(`ファイル作成失敗: ${asString(data?.["error"], "エラー")}`);
        return false;
      }
      await refreshWorkspaceFiles();
      if (getSessionSlot() !== slot) {
        setToastMessage(`✓ ファイルを作成しました: ${clean}`);
        return true;
      }
      await loadRightFileImmediate(clean);
      commitFilePane(slot, { rightFileEditMode: true });
      setToastMessage(`✓ ファイルを作成しました: ${clean}`);
      return true;
    } catch {
      setToastMessage("ファイル作成リクエストに失敗しました");
      return false;
    }
  };

  const handleDeleteSelectedRightFile = () => {
    if (!selectedRightFile) return;
    const target = selectedRightFile;
    const slot = getSessionSlot();
    setConfirmDialogState({
      open: true,
      title: "ファイルを削除しますか？",
      message: `「${target}」をワークスペースから削除します。この操作は元に戻せません。`,
      confirmLabel: "削除",
      destructive: true,
      onConfirm: () => {
        setConfirmDialogState(null);
        void (async () => {
          try {
            const res = await apiFetch(`${BRIDGE_BASE_URL}/api/workspace/file-delete`, {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify({ worktree_path: currentWorktreePath || undefined, file_path: target }),
            });
            const data = await readJsonRecord(res);
            if (!res.ok || data?.["status"] !== "ok") {
              setToastMessage(`削除失敗: ${asString(data?.["error"], "エラー")}`);
              return;
            }
            commitFilePane(slot, {
              selectedRightFile: "",
              selectedRightFileContent: "",
              rightFileDirty: false,
              rightFileEditMode: false,
            });
            await refreshWorkspaceFiles();
            setToastMessage(`✓ 削除しました: ${target}`);
          } catch {
            setToastMessage("ファイル削除リクエストに失敗しました");
          }
        })();
      },
    });
  };

  const handleDiscardActiveDiffFile = (filePath: string, worktreePath: string, branch: string) => {
    if (!filePath) return;
    const slot = getSessionSlot();
    setConfirmDialogState({
      open: true,
      title: "変更を破棄しますか？",
      message: `「${filePath}」の未コミットの変更（未追跡ファイルの場合はファイル自体）を破棄して元に戻します。`,
      confirmLabel: "変更を破棄",
      destructive: true,
      onConfirm: () => {
        setConfirmDialogState(null);
        void (async () => {
          try {
            const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/discard-file`, {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify({ worktree_path: worktreePath || undefined, branch: branch || undefined, file_path: filePath }),
            });
            const data = await readJsonRecord(res);
            if (!res.ok || data?.["status"] !== "ok") {
              setToastMessage(`変更破棄失敗: ${asString(data?.["error"], "エラー")}`);
              return;
            }
            if (getSessionSlot() === slot && rightChangesSelectedFile === filePath) {
              const remaining = Array.isArray(data["modified_files"])
                ? data["modified_files"].filter((f): f is string => typeof f === "string")
                : [];
              setRightChangesSelectedFile(remaining[0] || "");
            }
            await handleLoadRightChangesDiff(worktreePath, branch);
            setToastMessage(`✓ 変更を破棄しました: ${filePath}`);
          } catch {
            setToastMessage("変更破棄リクエストに失敗しました");
          }
        })();
      },
    });
  };

  const handleLoadPrDetails = async (branch = currentWorktreeBranch, worktreePath = currentWorktreePath) => {
    if (!branch) return;
    setPrDetailsOpen(true);
    setPrDetailsState({
      loading: true,
      branch,
      data: prDetailsState?.branch === branch ? prDetailsState.data : null,
      error: null,
    });
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/pr-details`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ branch, worktree_path: worktreePath || undefined }),
      });
      const json = await readJsonRecord(res);
      if (json?.["status"] === "ok" && isPrDetailsData(json["pr"])) {
        setPrDetailsState({ loading: false, branch, data: json["pr"], error: null });
      } else {
        setPrDetailsState({
          loading: false,
          branch,
          data: null,
          error: asString(json?.["error"], `ブランチ ${branch} の PR はまだありません`),
        });
      }
    } catch {
      setPrDetailsState({ loading: false, branch, data: null, error: "PR情報の取得に失敗しました" });
    }
  };

  const handleCloseRightTab = (tabId: string, e?: MouseEvent) => {
    if (e) e.stopPropagation();
    if (rightTabs.length <= 1) {
      setRightTabs([{ id: "rtab-changes", kind: "changes", title: "変更" }]);
      setActiveRightTabId("rtab-changes");
      return;
    }
    const idx = rightTabs.findIndex((t) => t.id === tabId);
    const nextTabs = rightTabs.filter((t) => t.id !== tabId);
    setRightTabs(nextTabs);
    if (activeRightTabId === tabId) {
      const fallback = nextTabs[Math.max(0, idx - 1)] || nextTabs[0];
      if (fallback) setActiveRightTabId(fallback.id);
    }
  };

  return {
    handleLoadRightChangesDiff,
    refreshWorkspaceFiles,
    handleLoadRightFile,
    handleSaveRightFile,
    handleCreateNewRightFile,
    handleDeleteSelectedRightFile,
    handleDiscardActiveDiffFile,
    handleLoadPrDetails,
    handleCloseRightTab,
  };
}
