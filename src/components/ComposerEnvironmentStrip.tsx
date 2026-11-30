import React from "react";
import type {
  CenterMode,
  ComposerMenuKind,
  EpicGroup,
  EpicSubItem,
  ProjectRecord,
  QuickStandaloneSession,
  WorkStage,
  WorkspaceInfo,
} from "../types/kanban";
import { IconCheck, IconChevronDown, IconFolder, IconLaptop } from "./Icons";

export interface DraftSessionConfigState {
  targetEpicId: string | null;
  targetStage: WorkStage;
  worktreeMode: "current_branch" | "isolated_worktree";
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
}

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

// eslint-disable-next-line complexity -- コンポーザー環境・Worktree設定ストリップの条件分岐のため許容
export const ComposerEnvironmentStrip = React.memo<ComposerEnvironmentStripProps>((props) => {
  const canEdit = props.centerMode === "new_session" && !props.activeQuickSession;
  const Trigger = canEdit ? "button" : "span";
  const envLabel = resolveEnvironmentLabel(props);

  return (
    <>
      <div className="codex-inline-popover-anchor">
        <Trigger
          type={canEdit ? "button" : undefined}
          className={`codex-strip-trigger${canEdit ? "" : " is-static"}`}
          style={{ cursor: canEdit ? "pointer" : "default" }}
          onClick={
            canEdit
              ? () => props.setComposerMenuOpen((prev) => (prev === "repo" ? null : "repo"))
              : undefined
          }
          title={
            canEdit
              ? "作業リポジトリ（フォルダ）を選択"
              : `対象リポジトリ: ${props.workspaceInfo.repoPath || props.workspaceInfo.repoName}`
          }
        >
          <IconFolder />
          <span>
            {props.activeProject && !props.activeProject.primaryRepoPath
              ? "フォルダ未指定"
              : props.selectedSessionRepoPath
              ? props.selectedSessionRepoPath.split("/").pop() || props.workspaceInfo.repoName
              : props.workspaceInfo.repoName}
          </span>
          {canEdit && <IconChevronDown />}
        </Trigger>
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
      </div>

      <div className="codex-inline-popover-anchor">
        <Trigger
          type={canEdit ? "button" : undefined}
          className={`codex-strip-trigger${canEdit ? "" : " is-static"}`}
          onClick={
            canEdit
              ? () => props.setComposerMenuOpen((prev) => (prev === "worktree" ? null : "worktree"))
              : undefined
          }
          title="実行環境・Git Worktree分離モード"
        >
          <IconLaptop />
          <span>{envLabel}</span>
          {canEdit && <IconChevronDown />}
        </Trigger>
        {props.composerMenuOpen === "worktree" && (
          <WorktreeModePopover
            workspaceInfo={props.workspaceInfo}
            draftSessionConfig={props.draftSessionConfig}
            setDraftSessionConfig={props.setDraftSessionConfig}
            setComposerMenuOpen={props.setComposerMenuOpen}
          />
        )}
      </div>
    </>
  );
});
