import React, { useEffect, useState } from "react";
import { resolveRunTargetRepoPath } from "../lib/sessionRepoTarget";
import { isImeComposingEvent } from "../lib/ime";
import type {
  CenterMode,
  ComposerMenuKind,
  EpicGroup,
  EpicSubItem,
  LinkedGitHubIssue,
  ProjectRecord,
  QuickStandaloneSession,
  WorkStage,
  WorkspaceInfo,
} from "../types/kanban";
import {
  IconBranch,
  IconCheck,
  IconChevronDown,
  IconCopy,
  IconExternalIde,
  IconFile,
  IconFolder,
  IconLaptop,
} from "./Icons";

export interface DraftSessionConfigState {
  targetEpicId: string | null;
  targetStage: WorkStage;
  worktreeMode: "current_branch" | "isolated_worktree";
  linkedIssue?: LinkedGitHubIssue | null | undefined;
}

function formatBranchLabel(rawBranch?: string, fallback?: string): string {
  const b = (rawBranch || fallback || "main").trim();
  return b.length > 26 ? `${b.slice(0, 23)}...` : b;
}

export interface RepoSelectorPopoverProps {
  activeProject: ProjectRecord | null | undefined;
  workspaceInfo: WorkspaceInfo;
  selectedSessionRepoPath: string;
  setSelectedSessionRepoPath: React.Dispatch<React.SetStateAction<string>>;
  customRepoPathInput: string;
  setCustomRepoPathInput: React.Dispatch<React.SetStateAction<string>>;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
  handleSwitchRepository: (repoPath?: string, openPicker?: boolean) => void;
}

const CustomRepoPathRow = React.memo<{
  customRepoPathInput: string;
  setCustomRepoPathInput: React.Dispatch<React.SetStateAction<string>>;
  handleSwitchRepository: (path?: string, openDialog?: boolean) => void;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
}>((props) => {
  const submitCustomPath = () => {
    const trimmed = props.customRepoPathInput.trim();
    if (!trimmed) return;
    props.handleSwitchRepository(trimmed, false);
    props.setComposerMenuOpen(null);
  };
  return (
    <div className="repo-custom-path-row">
      <input
        type="text"
        className="repo-custom-path-input"
        placeholder="リポジトリパスを入力"
        value={props.customRepoPathInput}
        onChange={(e) => props.setCustomRepoPathInput(e.target.value)}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Enter") submitCustomPath();
        }}
      />
      <button type="button" className="header-ghost-icon-btn" onClick={submitCustomPath}>
        切替
      </button>
    </div>
  );
});

const RepoSelectorPopover = React.memo<RepoSelectorPopoverProps>((props) => {
  const projectRepos = props.activeProject
    ? [
        ...(props.activeProject.primaryRepoPath ? [props.activeProject.primaryRepoPath] : []),
        ...props.activeProject.linkedRepoPaths,
      ]
    : [];
  const effectiveRepo =
    props.selectedSessionRepoPath || props.activeProject?.primaryRepoPath || "";

  return (
    <>
      <div
        className="popover-click-backdrop"
        onClick={() => props.setComposerMenuOpen(null)}
      />
      <div
        className="codex-inline-popover"
        style={{ minWidth: 260 }}
        onClick={(e) => e.stopPropagation()}
      >
        {projectRepos.length > 1 && (
          <>
            <div className="codex-popover-section-label">プロジェクト内リポジトリ</div>
            {projectRepos.map((rp) => (
              <button
                key={`proj-repo-${rp}`}
                type="button"
                className={`codex-popover-option ${rp === effectiveRepo ? "active" : ""}`}
                onClick={() => {
                  props.setSelectedSessionRepoPath(rp);
                  props.setComposerMenuOpen(null);
                }}
              >
                <span>{rp.split("/").pop() || rp}</span>
                {rp === effectiveRepo && (
                  <span className="codex-check"><IconCheck /></span>
                )}
              </button>
            ))}
            <div className="codex-menu-divider" />
          </>
        )}
        <div className="codex-popover-section-label">作業リポジトリ</div>
        {(props.workspaceInfo.repositories ?? []).map((repo) => (
          <button
            key={repo.path}
            type="button"
            className={`codex-popover-option ${
              repo.path === props.workspaceInfo.repoPath ? "active" : ""
            }`}
            onClick={() => {
              props.handleSwitchRepository(repo.path, false);
              props.setComposerMenuOpen(null);
            }}
          >
            <span>
              {repo.name}{" "}
              <span className="codex-popover-option-sub">({repo.currentBranch})</span>
            </span>
            {repo.path === props.workspaceInfo.repoPath && (
              <span className="codex-check"><IconCheck /></span>
            )}
          </button>
        ))}
        <div className="codex-menu-divider" />
        <button
          type="button"
          className="codex-popover-option"
          onClick={() => {
            props.setComposerMenuOpen(null);
            props.handleSwitchRepository(undefined, true);
          }}
        >
          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
            <IconFolder /> フォルダを選択...
          </span>
        </button>
        <CustomRepoPathRow
          customRepoPathInput={props.customRepoPathInput}
          setCustomRepoPathInput={props.setCustomRepoPathInput}
          handleSwitchRepository={props.handleSwitchRepository}
          setComposerMenuOpen={props.setComposerMenuOpen}
        />
      </div>
    </>
  );
});

export interface WorktreeModePopoverProps {
  workspaceInfo: WorkspaceInfo;
  draftSessionConfig: DraftSessionConfigState;
  setDraftSessionConfig: React.Dispatch<React.SetStateAction<DraftSessionConfigState>>;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
}

const WorktreeModePopover = React.memo<WorktreeModePopoverProps>((props) => (
  <>
    <div
      className="popover-click-backdrop"
      onClick={() => props.setComposerMenuOpen(null)}
    />
    <div className="codex-inline-popover" onClick={(e) => e.stopPropagation()}>
      <div className="codex-popover-section-label">Git Worktree 分離モード</div>
      <button
        type="button"
        className={`codex-popover-option ${
          props.draftSessionConfig.worktreeMode === "isolated_worktree" ? "active" : ""
        }`}
        onClick={() => {
          props.setDraftSessionConfig((prev) => ({ ...prev, worktreeMode: "isolated_worktree" }));
          props.setComposerMenuOpen(null);
        }}
      >
        <span>
          独立Worktreeを自動作成{" "}
          <span className="codex-popover-option-sub">
            (Base: {props.workspaceInfo.currentBranch})
          </span>
        </span>
        {props.draftSessionConfig.worktreeMode === "isolated_worktree" && (
          <span className="codex-check"><IconCheck /></span>
        )}
      </button>
      <button
        type="button"
        className={`codex-popover-option ${
          props.draftSessionConfig.worktreeMode === "current_branch" ? "active" : ""
        }`}
        onClick={() => {
          props.setDraftSessionConfig((prev) => ({ ...prev, worktreeMode: "current_branch" }));
          props.setComposerMenuOpen(null);
        }}
      >
        <span>
          現在のブランチで実行{" "}
          <span className="codex-popover-option-sub">
            ({props.workspaceInfo.currentBranch})
          </span>
        </span>
        {props.draftSessionConfig.worktreeMode === "current_branch" && (
          <span className="codex-check"><IconCheck /></span>
        )}
      </button>
    </div>
  </>
));

export interface ComposerEnvironmentStripProps
  extends RepoSelectorPopoverProps,
    WorktreeModePopoverProps {
  centerMode: CenterMode;
  activeEpic: EpicGroup | undefined;
  activeQuickSession: QuickStandaloneSession | null | undefined;
  focusedSubItem: EpicSubItem | null | undefined;
  composerMenuOpen: ComposerMenuKind;
  currentWorktreePath?: string | undefined;
  onOpenInFinder?: ((targetPath: string) => void) | undefined;
  onOpenRightFiles?: (() => void) | undefined;
}

function resolveSessionWorktreePath(props: ComposerEnvironmentStripProps): string {
  if (props.activeQuickSession?.worktreePath) {
    return props.activeQuickSession.worktreePath;
  }
  if (props.centerMode === "focus_card" && props.focusedSubItem?.worktreePath) {
    return props.focusedSubItem.worktreePath;
  }
  return props.currentWorktreePath || props.workspaceInfo.repoPath;
}

function resolveSessionBranchName(props: ComposerEnvironmentStripProps): string {
  if (props.activeQuickSession?.worktreeBranch) {
    return props.activeQuickSession.worktreeBranch;
  }
  if (props.centerMode === "focus_card" && props.focusedSubItem?.worktreeBranch) {
    return props.focusedSubItem.worktreeBranch;
  }
  return props.activeEpic?.epicBranch || props.workspaceInfo.currentBranch || "main";
}

function isIsolatedWorktreePath(
  worktreePath: string,
  repoPath: string
): boolean {
  if (!worktreePath) return false;
  if (worktreePath.includes("/.worktrees/") || worktreePath.includes("\\.worktrees\\")) {
    return true;
  }
  return Boolean(repoPath && worktreePath !== repoPath);
}

const RepoInfoPopover = React.memo<{
  targetPath: string;
  repoName: string;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
  onOpenInFinder?: ((targetPath: string) => void) | undefined;
  onOpenRightFiles?: (() => void) | undefined;
}>((props) => {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const handleCopyPath = () => {
    if (!props.targetPath) return;
    void navigator.clipboard.writeText(props.targetPath).then(() => {
      setCopied(true);
    });
  };

  return (
    <>
      <div
        className="popover-click-backdrop"
        onClick={() => props.setComposerMenuOpen(null)}
      />
      <div
        className="codex-inline-popover codex-info-popover"
        style={{ minWidth: 280, maxWidth: 360 }}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="codex-popover-section-label">作業フォルダ ({props.repoName})</div>
        <div className="codex-info-popover-path" title={props.targetPath}>
          {props.targetPath || "パス未設定"}
        </div>
        <div className="codex-menu-divider" />
        <button
          type="button"
          className="codex-popover-option"
          disabled={!props.targetPath || !props.onOpenInFinder}
          onClick={() => {
            if (!props.targetPath) return;
            props.onOpenInFinder?.(props.targetPath);
            props.setComposerMenuOpen(null);
          }}
        >
          <span className="codex-info-option-label">
            <IconExternalIde /> Finderで開く
          </span>
        </button>
        <button
          type="button"
          className="codex-popover-option"
          disabled={!props.targetPath}
          onClick={handleCopyPath}
        >
          <span className="codex-info-option-label">
            {copied ? <IconCheck /> : <IconCopy />}
            {copied ? "パスをコピーしました" : "パスをコピー"}
          </span>
        </button>
        <button
          type="button"
          className="codex-popover-option"
          disabled={!props.onOpenRightFiles}
          onClick={() => {
            props.onOpenRightFiles?.();
            props.setComposerMenuOpen(null);
          }}
        >
          <span className="codex-info-option-label">
            <IconFile /> 右ペインのFilesで開く
          </span>
        </button>
        <div className="codex-menu-divider" />
        <div className="codex-info-popover-note">
          セッション作成済みのため、実行中のリポジトリは切り替えられません。
        </div>
      </div>
    </>
  );
});

const WorktreeInfoPopover = React.memo<{
  branchName: string;
  worktreePath: string;
  isIsolated: boolean;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
}>((props) => {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const handleCopyBranch = () => {
    if (!props.branchName) return;
    void navigator.clipboard.writeText(props.branchName).then(() => {
      setCopied(true);
    });
  };

  return (
    <>
      <div
        className="popover-click-backdrop"
        onClick={() => props.setComposerMenuOpen(null)}
      />
      <div
        className="codex-inline-popover codex-info-popover"
        style={{ minWidth: 280, maxWidth: 360 }}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="codex-popover-section-label">ブランチ・Worktree 情報</div>
        <div className="codex-info-popover-row">
          <span className="codex-info-popover-key">実行環境</span>
          <span className="codex-info-popover-badge">
            {props.isIsolated ? "独立 Worktree" : "ローカル（直接実行）"}
          </span>
        </div>
        <div className="codex-info-popover-row">
          <span className="codex-info-popover-key">ブランチ</span>
          <span className="codex-info-popover-code" title={props.branchName}>
            <IconBranch /> {props.branchName}
          </span>
        </div>
        <div className="codex-info-popover-path" title={props.worktreePath}>
          {props.worktreePath || "Worktreeパス未設定"}
        </div>
        <div className="codex-menu-divider" />
        <button
          type="button"
          className="codex-popover-option"
          disabled={!props.branchName}
          onClick={handleCopyBranch}
        >
          <span className="codex-info-option-label">
            {copied ? <IconCheck /> : <IconCopy />}
            {copied ? "ブランチ名をコピーしました" : "ブランチ名をコピー"}
          </span>
        </button>
        <div className="codex-menu-divider" />
        <div className="codex-info-popover-note">
          セッション作成済みのため、実行中のブランチ・Worktreeは切り替えられません。
        </div>
      </div>
    </>
  );
});

function resolveEnvironmentLabel(props: ComposerEnvironmentStripProps): string {
  if (props.activeQuickSession) {
    return `ローカル · ${formatBranchLabel(props.activeQuickSession.worktreeBranch, props.workspaceInfo.currentBranch)}`;
  }
  if (props.centerMode === "focus_card" && props.focusedSubItem) {
    return `ローカル · ${formatBranchLabel(props.focusedSubItem.worktreeBranch, props.activeEpic?.epicBranch || props.workspaceInfo.currentBranch)}`;
  }
  if (props.centerMode === "new_session") {
    return props.draftSessionConfig.worktreeMode === "isolated_worktree"
      ? "独立 Worktree"
      : `ローカル (${formatBranchLabel(props.workspaceInfo.currentBranch)})`;
  }
  return `ローカル · ${formatBranchLabel(props.activeEpic?.epicBranch, props.workspaceInfo.currentBranch)}`;
}

function resolveRepoDisplayLabel(props: ComposerEnvironmentStripProps): string {
  if (props.activeProject && !props.activeProject.primaryRepoPath) {
    return "フォルダ未指定";
  }
  const activeSession =
    props.activeQuickSession ??
    (props.centerMode === "focus_card" ? props.focusedSubItem : undefined);
  if (activeSession) {
    const sessionRepo = resolveRunTargetRepoPath({
      sessionRepoPath: activeSession.repoPath,
      sessionWorktreePath: activeSession.worktreePath,
      isExistingSession: true,
      fallbackRepoPath: props.selectedSessionRepoPath || props.workspaceInfo.repoPath,
    });
    if (sessionRepo) {
      return sessionRepo.split("/").pop() || props.workspaceInfo.repoName;
    }
    return props.workspaceInfo.repoName;
  }
  if (props.selectedSessionRepoPath) {
    return props.selectedSessionRepoPath.split("/").pop() || props.workspaceInfo.repoName;
  }
  return props.workspaceInfo.repoName;
}

// eslint-disable-next-line complexity -- コンポーザー環境・Worktree設定ストリップの条件分岐のため許容
export const ComposerEnvironmentStrip = React.memo<ComposerEnvironmentStripProps>((props) => {
  const canEdit = props.centerMode === "new_session" && !props.activeQuickSession;
  const envLabel = resolveEnvironmentLabel(props);
  const repoDisplayLabel = resolveRepoDisplayLabel(props);
  const sessionWorktreePath = resolveSessionWorktreePath(props);
  const sessionBranchName = resolveSessionBranchName(props);
  const isIsolated = isIsolatedWorktreePath(
    sessionWorktreePath,
    props.workspaceInfo.repoPath
  );

  return (
    <>
      <div className="codex-inline-popover-anchor">
        <button
          type="button"
          className="codex-strip-trigger"
          onClick={() =>
            props.setComposerMenuOpen((prev) => (prev === "repo" ? null : "repo"))
          }
          title={
            canEdit
              ? "作業リポジトリ（フォルダ）を選択"
              : `対象リポジトリ: ${sessionWorktreePath || props.workspaceInfo.repoName}`
          }
        >
          <IconFolder />
          <span>{repoDisplayLabel}</span>
          <IconChevronDown />
        </button>
        {props.composerMenuOpen === "repo" && canEdit && (
          <RepoSelectorPopover
            activeProject={props.activeProject}
            workspaceInfo={props.workspaceInfo}
            selectedSessionRepoPath={props.selectedSessionRepoPath}
            setSelectedSessionRepoPath={props.setSelectedSessionRepoPath}
            customRepoPathInput={props.customRepoPathInput}
            setCustomRepoPathInput={props.setCustomRepoPathInput}
            setComposerMenuOpen={props.setComposerMenuOpen}
            handleSwitchRepository={props.handleSwitchRepository}
          />
        )}
        {props.composerMenuOpen === "repo" && !canEdit && (
          <RepoInfoPopover
            targetPath={sessionWorktreePath || props.workspaceInfo.repoPath}
            repoName={repoDisplayLabel}
            setComposerMenuOpen={props.setComposerMenuOpen}
            onOpenInFinder={props.onOpenInFinder}
            onOpenRightFiles={props.onOpenRightFiles}
          />
        )}
      </div>

      <div className="codex-inline-popover-anchor">
        <button
          type="button"
          className="codex-strip-trigger"
          onClick={() =>
            props.setComposerMenuOpen((prev) => (prev === "worktree" ? null : "worktree"))
          }
          title={
            canEdit
              ? "実行環境・Git Worktree分離モード"
              : `ブランチ: ${sessionBranchName}`
          }
        >
          <IconLaptop />
          <span>{envLabel}</span>
          <IconChevronDown />
        </button>
        {props.composerMenuOpen === "worktree" && canEdit && (
          <WorktreeModePopover
            workspaceInfo={props.workspaceInfo}
            draftSessionConfig={props.draftSessionConfig}
            setDraftSessionConfig={props.setDraftSessionConfig}
            setComposerMenuOpen={props.setComposerMenuOpen}
          />
        )}
        {props.composerMenuOpen === "worktree" && !canEdit && (
          <WorktreeInfoPopover
            branchName={sessionBranchName}
            worktreePath={sessionWorktreePath}
            isIsolated={isIsolated}
            setComposerMenuOpen={props.setComposerMenuOpen}
          />
        )}
      </div>
      {canEdit && (
        <span
          className="composer-new-session-summary"
          data-testid="composer-new-session-summary"
          title={`作成先: ${repoDisplayLabel} / ブランチ・環境: ${envLabel}${props.draftSessionConfig.linkedIssue ? ` / Issue #${props.draftSessionConfig.linkedIssue.number}` : ""}`}
        >
          作成先: {repoDisplayLabel} · {envLabel}
          {props.draftSessionConfig.linkedIssue
            ? ` · #${props.draftSessionConfig.linkedIssue.number}`
            : " · Issue未指定"}
        </span>
      )}
    </>
  );
});
