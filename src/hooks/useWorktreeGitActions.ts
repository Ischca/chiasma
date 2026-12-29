import type { Dispatch, SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import type { ExternalEditorApp } from "../lib/externalEditors";
import { resolveLinkedIssueNumberForPr } from "../lib/githubIssues";
import { withLinkedPr, type SessionLinkFields } from "../lib/sessionLinks";
import { parseMergeCheckResult, resolveWorktreeBaseBranch } from "../lib/worktreeGitTarget";
import { asNumber, asString, readJsonRecord } from "../lib/workspaceGuards";
import type {
  AgentKind,
  ChangePrItem,
  DiffModalState,
  EpicGroup,
  EpicSubItem,
  LinkedPrInfo,
  QuickStandaloneSession,
  WorkspaceInfo,
} from "../types/kanban";

export interface UseWorktreeGitActionsParams {
  workspaceInfo: WorkspaceInfo;
  epics: EpicGroup[];
  setEpics: Dispatch<SetStateAction<EpicGroup[]>>;
  quickSessions: QuickStandaloneSession[];
  setQuickSessions: Dispatch<SetStateAction<QuickStandaloneSession[]>>;
  activeEpicId: string | undefined;
  selectedAgent: AgentKind;
  autoCleanMergedWorktree: boolean;
  autoSmartArchiveEnabled: boolean;
  setDiffModalState: Dispatch<SetStateAction<DiffModalState | null>>;
  setToastMessage: (msg: string | null) => void;
  setRightCommitMessage: (val: string) => void;
  appendSessionTurn: (
    sessionId: string,
    userPrompt: string,
    agent: AgentKind,
    assistantText: string,
    command?: string
  ) => void;
  handleSyncAllWorktreesAndPrs: () => Promise<void>;
  handleCompressSubItem: (epicId: string, sub: EpicSubItem, reason?: string) => void;
  handleCompressQuickSession: (qs: QuickStandaloneSession, reason?: string) => void;
}

const APP_LABELS: Record<string, string> = {
  antigravity: "Antigravity IDE",
  cursor: "Cursor",
  vscode: "VS Code",
  zed: "Zed",
  windsurf: "Windsurf",
  ghostty: "Ghostty",
  terminal: "ターミナル",
  finder: "Finder",
};

interface CommitInput {
  title: string;
  branch: string;
  worktreePath?: string | undefined;
  sessionId?: string | undefined;
  epicId?: string | undefined;
  message?: string | undefined;
}

interface CreatePrInput {
  title: string;
  branch: string;
  worktreePath?: string | undefined;
  sessionId?: string | undefined;
  epicId?: string | undefined;
  issueNumber?: number | undefined;
}

interface MergeInput {
  title?: string | undefined;
  branch: string;
  sessionId?: string | undefined;
  epicId?: string | undefined;
}

function resolveBaseBranch(epics: EpicGroup[], workspaceInfo: WorkspaceInfo, epicId?: string): string {
  return resolveWorktreeBaseBranch({ epics, workspaceInfo, epicId });
}

function parseLinkedPrFromCreateResponse(
  data: Record<string, unknown>
): LinkedPrInfo | undefined {
  const num = asNumber(data["number"], 0);
  if (!Number.isFinite(num) || num <= 0) return undefined;
  return {
    number: num,
    url: asString(data["url"], ""),
    state: "OPEN",
    isDraft: false,
  };
}

function buildCreatedPrChange(
  repoName: string,
  opts: CreatePrInput,
  mode: unknown,
  linkedPr?: LinkedPrInfo
): ChangePrItem {
  const chgId = opts.sessionId ? `chg-${opts.sessionId}` : `chg-${Date.now()}`;
  return {
    id: chgId,
    title: opts.title,
    repoAndPr: `${repoName} (${opts.branch})`,
    ...(linkedPr ? { prNumber: linkedPr.number, prUrl: linkedPr.url } : {}),
    ...(opts.sessionId ? { sessionId: opts.sessionId } : {}),
    ciStatus: "passed",
    ciStatusLabel: mode === "created" || mode === "gh_pr" ? "PR作成済" : "Ready for Review",
    readyMarked: true,
  };
}

function normalizeCreatePrArgs(
  arg1: CreatePrInput | string | undefined,
  fallbackBranch: string,
  rest: [string | undefined, string | undefined, string | undefined, string | undefined]
): CreatePrInput {
  if (typeof arg1 === "object") return arg1;
  const [branchArg, titleArg, sessionIdArg, epicIdArg] = rest;
  return {
    worktreePath: arg1,
    branch: branchArg || fallbackBranch,
    title: titleArg || branchArg || "Pull Request",
    sessionId: sessionIdArg,
    epicId: epicIdArg,
  };
}

function attachCreatedPr<T extends SessionLinkFields>(session: T, linkedPr?: LinkedPrInfo): T {
  return linkedPr ? withLinkedPr(session, linkedPr, "auto") : session;
}

function applyCreatedPrToEpicsList(
  prev: EpicGroup[],
  targetEpicId: string,
  opts: CreatePrInput,
  newChange: ChangePrItem,
  linkedPr?: LinkedPrInfo
): EpicGroup[] {
  return prev.map((ep) =>
    ep.id === targetEpicId
      ? {
          ...ep,
          items: ep.items.map((it) =>
            it.id === opts.sessionId || it.worktreeBranch === opts.branch
              ? attachCreatedPr(
                  {
                    ...it,
                    stage: "in_review",
                    health: "ready_for_review",
                    stateSummary: "PR作成・レビュー準備完了",
                  },
                  linkedPr
                )
              : it
          ),
          changes: [newChange, ...ep.changes.filter((c) => c.id !== newChange.id)],
        }
      : ep
  );
}

export function useWorktreeGitActions(params: UseWorktreeGitActionsParams) {
  const {
    workspaceInfo,
    epics,
    setEpics,
    quickSessions,
    setQuickSessions,
    selectedAgent,
    autoCleanMergedWorktree,
    autoSmartArchiveEnabled,
    setDiffModalState,
    setToastMessage,
    setRightCommitMessage,
    appendSessionTurn,
    handleSyncAllWorktreesAndPrs,
    handleCompressSubItem,
    handleCompressQuickSession,
  } = params;

  const handleOpenInExternalApp = async (
    app: ExternalEditorApp,
    worktreePath?: string,
    branch?: string
  ) => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/open`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          app,
          worktree_path: worktreePath || workspaceInfo.repoPath,
          branch,
        }),
      });
      const data = await readJsonRecord(res);
      if (res.ok && data?.["status"] === "ok") {
        const label = APP_LABELS[app] || app;
        setToastMessage(`✓ ${label} で Worktree (${asString(data["target_path"])}) を開きました`);
        return;
      }
      setToastMessage(
        `⚠ 外部アプリの起動に失敗しました: ${asString(data?.["error"] ?? data?.["message"], `HTTP ${res.status}`)}`
      );
    } catch (err) {
      setToastMessage(`⚠ 外部アプリの起動に失敗しました: ${err instanceof Error ? err.message : "通信エラー"}`);
    }
  };

  const handleOpenDiffModal = async (title: string, branch: string, worktreePath?: string) => {
    const fallbackPath = worktreePath || workspaceInfo.repoPath;
    setDiffModalState({
      open: true,
      loading: true,
      title,
      branch,
      worktreePath: fallbackPath,
      diffText: "",
      additions: 0,
      deletions: 0,
      modifiedFiles: [],
    });
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/diff`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ worktree_path: worktreePath, branch }),
      });
      const data = await readJsonRecord(res);
      const rawDiff = typeof data?.["diff"] === "string" && data["diff"].trim()
        ? data["diff"]
        : "（差分はありません — Working tree clean）";
      const modifiedFiles = Array.isArray(data?.["modified_files"])
        ? data["modified_files"].filter((f): f is string => typeof f === "string")
        : [];
      setDiffModalState({
        open: true,
        loading: false,
        title,
        branch: asString(data?.["branch"], branch),
        worktreePath: asString(data?.["worktree_path"], fallbackPath),
        diffText: rawDiff,
        additions: asNumber(data?.["additions"], 0),
        deletions: asNumber(data?.["deletions"], 0),
        modifiedFiles,
      });
    } catch {
      setDiffModalState((prev) =>
        prev ? { ...prev, loading: false, diffText: "（差分の取得に失敗しました）" } : null
      );
    }
  };

  const handleCommitWorktree = async (
    arg1: CommitInput | string | undefined,
    branchArg?: string,
    titleArg?: string,
    sessionIdArg?: string,
    epicIdArg?: string,
    messageArg?: string
  ) => {
    const opts: CommitInput =
      typeof arg1 === "object"
        ? arg1
        : {
            worktreePath: arg1,
            branch: branchArg || workspaceInfo.currentBranch || "main",
            title: titleArg || "Worktree changes",
            sessionId: sessionIdArg,
            epicId: epicIdArg,
            message: messageArg,
          };
    const commitMsg = opts.message?.trim() || `feat: ${opts.title}`;
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/commit`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ branch: opts.branch, worktree_path: opts.worktreePath, message: commitMsg }),
      });
      const data = await readJsonRecord(res);
      if (data?.["status"] !== "ok") {
        setToastMessage(`コミット失敗: ${asString(data?.["error"], "変更がありません")}`);
        return;
      }
      const hash = asString(data["commitHash"], "HEAD");
      if (opts.sessionId) {
        appendSessionTurn(
          opts.sessionId,
          "Worktreeの変更をコミット",
          selectedAgent,
          `Worktree (${opts.branch}) の変更をコミットしました (commit: ${hash})。`,
          `git add -A && git commit -m "${commitMsg}"`
        );
      }
      setToastMessage(`✓ Worktree (${opts.branch}) にコミットしました [${hash}]`);
      setRightCommitMessage("");
      void handleSyncAllWorktreesAndPrs();
    } catch {
      setToastMessage("Worktreeコミットに失敗しました");
    }
  };

  const notifyPrCreated = (
    opts: CreatePrInput,
    data: Record<string, unknown>,
    resolvedBaseBranch: string
  ) => {
    if (opts.sessionId) {
      appendSessionTurn(
        opts.sessionId,
        "WorktreeからPRを作成",
        selectedAgent,
        `ブランチ ${opts.branch} から ${resolvedBaseBranch} 向けのPRを準備しました (${asString(data["url"], "Ready")})。`,
        `gh pr create --head ${opts.branch} --base ${resolvedBaseBranch}`
      );
    }
    const suffix = data["mode"] === "created" ? asString(data["url"]) : "Ready for Review";
    setToastMessage(`✓ ブランチ ${opts.branch} のPRを準備しました (${suffix})`);
  };

  const handleCreatePrFromWorktree = async (
    arg1: CreatePrInput | string | undefined,
    branchArg?: string,
    titleArg?: string,
    sessionIdArg?: string,
    epicIdArg?: string
  ) => {
    const opts = normalizeCreatePrArgs(arg1, workspaceInfo.currentBranch || "main", [
      branchArg,
      titleArg,
      sessionIdArg,
      epicIdArg,
    ]);
    const resolvedBaseBranch = resolveBaseBranch(epics, workspaceInfo, opts.epicId);
    const linkedIssueNumber = resolveLinkedIssueNumberForPr({
      explicitIssueNumber: opts.issueNumber,
      sessionId: opts.sessionId,
      branch: opts.branch,
      epics,
      quickSessions,
    });
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/create-pr`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          branch: opts.branch,
          base_branch: resolvedBaseBranch,
          title: opts.title,
          worktree_path: opts.worktreePath,
          issue_number: linkedIssueNumber,
        }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || data?.["status"] !== "ok") {
        setToastMessage(
          `PR作成に失敗しました: ${asString(data?.["error"] ?? data?.["message"], `HTTP ${res.status}`)}`
        );
        return;
      }
      const linkedPr = parseLinkedPrFromCreateResponse(data);
      const targetEpicId = opts.epicId;
      if (targetEpicId) {
        const newChange = buildCreatedPrChange(workspaceInfo.repoName, opts, data["mode"], linkedPr);
        setEpics((prev) =>
          applyCreatedPrToEpicsList(prev, targetEpicId, opts, newChange, linkedPr)
        );
      } else if (linkedPr) {
        setQuickSessions((prev) =>
          prev.map((qs) =>
            qs.id === opts.sessionId || qs.worktreeBranch === opts.branch
              ? withLinkedPr({ ...qs, stage: "in_review" }, linkedPr, "auto")
              : qs
          )
        );
      }
      notifyPrCreated(opts, data, resolvedBaseBranch);
    } catch {
      setToastMessage("⚠ PR作成に失敗しました");
    }
  };

  const markWorktreeMergedInState = (opts: MergeInput, base: string) => {
    if (opts.epicId) {
      const mergedSub = epics.find((e) => e.id === opts.epicId)?.items.find(
        (it) => it.id === opts.sessionId || it.worktreeBranch === opts.branch
      );
      setEpics((prev) =>
        prev.map((ep) =>
          ep.id === opts.epicId
            ? {
                ...ep,
                items: ep.items.map((it) =>
                  it.id === opts.sessionId || it.worktreeBranch === opts.branch
                    ? { ...it, stage: "done", health: "merged_unreleased", stateSummary: `${base} へマージ完了` }
                    : it
                ),
              }
            : ep
        )
      );
      return { mergedSub, mergedQuick: undefined };
    }
    const mergedQuick = opts.sessionId ? quickSessions.find((q) => q.id === opts.sessionId) : undefined;
    if (opts.sessionId) {
      setQuickSessions((prev) =>
        prev.map((qs) =>
          qs.id === opts.sessionId ? { ...qs, stage: "done", status: "done", summary: `${base} へマージ完了` } : qs
        )
      );
    }
    return { mergedSub: undefined, mergedQuick };
  };

  /** マージした Worktree とブランチを消す。消せなかったときは理由を返す。 */
  const removeMergedWorktree = async (
    opts: MergeInput,
    worktreePath: string | undefined
  ): Promise<string | null> => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/remove`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          worktree_path: worktreePath || undefined,
          branch: opts.branch,
          card_id: opts.sessionId,
          delete_branch: true,
        }),
      });
      const data = await readJsonRecord(res);
      if (res.ok && data?.["status"] === "ok") return null;
      return asString(data?.["error"], `HTTP ${res.status}`);
    } catch {
      return "ブリッジに接続できませんでした";
    }
  };

  const applyMergedWorktreeUpdates = async (
    opts: MergeInput,
    base: string
  ): Promise<string | null> => {
    const { mergedSub, mergedQuick } = markWorktreeMergedInState(opts, base);
    // アーカイブも同じ Worktree を片付けに行くので、消し終えてから始める
    const cleanupError = autoCleanMergedWorktree
      ? await removeMergedWorktree(opts, mergedSub?.worktreePath || mergedQuick?.worktreePath)
      : null;
    if (!autoSmartArchiveEnabled) return cleanupError;
    if (opts.epicId && mergedSub) {
      handleCompressSubItem(opts.epicId, { ...mergedSub, stage: "done", health: "merged_unreleased" }, `${base} へマージ完了のため自動スマート圧縮`);
    } else if (mergedQuick) {
      handleCompressQuickSession({ ...mergedQuick, stage: "done", status: "done" }, `${base} へマージ完了のため自動スマート圧縮`);
    }
    return cleanupError;
  };

  const handleMergeWorktreeToBase = async (
    arg1: MergeInput | string,
    sessionIdArg?: string,
    epicIdArg?: string
  ) => {
    const opts: MergeInput =
      typeof arg1 === "object" ? arg1 : { branch: arg1, sessionId: sessionIdArg, epicId: epicIdArg };
    const resolvedBaseBranch = resolveBaseBranch(epics, workspaceInfo, opts.epicId);
    try {
      const checkRes = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/merge-check`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ branch: opts.branch, base_branch: resolvedBaseBranch }),
      });
      const checkData = await readJsonRecord(checkRes);
      const parsedCheck = parseMergeCheckResult(checkData, checkRes.ok, checkRes.status);
      if (parsedCheck.conflicts.length > 0) {
        const preview = parsedCheck.conflicts.slice(0, 3).join(", ");
        const extra =
          parsedCheck.conflicts.length > 3 ? ` ほか${parsedCheck.conflicts.length - 3}件` : "";
        setToastMessage(
          `⚠ マージコンフリクトが検出されました (${parsedCheck.conflicts.length}件): ${preview}${extra}`
        );
        return;
      }
      if (parsedCheck.errorMessage) {
        setToastMessage(`⚠ ${parsedCheck.errorMessage}`);
        return;
      }
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/merge`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ branch: opts.branch, base_branch: resolvedBaseBranch }),
      });
      const data = await readJsonRecord(res);
      if (!res.ok || data?.["status"] !== "ok") {
        setToastMessage(
          `⚠ マージ競合またはエラー: ${asString(data?.["error"], `HTTP ${res.status}`)}`
        );
        return;
      }
      const cleanupError = await applyMergedWorktreeUpdates(opts, resolvedBaseBranch);
      const merged = asString(data["message"], `${opts.branch} をマージしました`);
      if (cleanupError !== null) {
        setToastMessage(`⚠ ${merged}。Worktree の自動クリーンアップに失敗しました: ${cleanupError}`);
        return;
      }
      const cleanNote = autoCleanMergedWorktree ? "（Worktree自動クリーンアップ済）" : "";
      setToastMessage(`✓ ${merged}${cleanNote}`);
    } catch {
      setToastMessage("⚠ ブランチのマージに失敗しました");
    }
  };

  return {
    handleOpenInExternalApp,
    handleOpenDiffModal,
    handleCommitWorktree,
    handleCreatePrFromWorktree,
    handleMergeWorktreeToBase,
  };
}
