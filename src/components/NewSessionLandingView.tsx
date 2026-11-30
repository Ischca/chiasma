import React from "react";
import type {
  CenterMode,
  ComposerMenuKind,
  EpicGroup,
  ProjectRecord,
  QuickStandaloneSession,
  WorkStage,
  WorkspaceInfo,
} from "../types/kanban";
import { IconCheck, IconChevronRight, IconCloudTerminal, IconFolder } from "./Icons";

export interface LandingHeroRepoSelectorProps {
  activeProject: ProjectRecord | null | undefined;
  workspaceInfo: WorkspaceInfo;
  composerMenuOpen: ComposerMenuKind;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
  handleSwitchRepository: (repoPath?: string, openPicker?: boolean) => void;
}

const LandingHeroRepoSelector = React.memo<LandingHeroRepoSelectorProps>(
  ({
    activeProject,
    workspaceInfo,
    composerMenuOpen,
    setComposerMenuOpen,
    handleSwitchRepository,
  }) => (
    <div className="codex-hero-center">
      <span className="codex-hero-cloud-icon">
        <IconCloudTerminal />
      </span>
      <h1 className="codex-hero-heading">
        <span className="codex-hero-repo-wrap">
          <button
            type="button"
            className="codex-hero-repo-btn"
            onClick={() =>
              setComposerMenuOpen((prev) => (prev === "hero_repo" ? null : "hero_repo"))
            }
            title="クリックして対象リポジトリ（フォルダ）を切り替え"
          >
            {activeProject?.name || workspaceInfo.projectName || workspaceInfo.repoName}
          </button>
          {composerMenuOpen === "hero_repo" && (
            <>
              <div
                className="popover-click-backdrop"
                onClick={() => setComposerMenuOpen(null)}
              />
              <div
                className="codex-inline-popover drop-down"
                onClick={(e) => e.stopPropagation()}
              >
                <div className="codex-popover-section-label">作業リポジトリを選択</div>
                {(workspaceInfo.repositories ?? []).map((repo) => (
                  <button
                    key={repo.path}
                    type="button"
                    className={`codex-popover-option ${
                      repo.path === workspaceInfo.repoPath ? "active" : ""
                    }`}
                    onClick={() => {
                      handleSwitchRepository(repo.path, false);
                      setComposerMenuOpen(null);
                    }}
                  >
                    <span>
                      {repo.name}{" "}
                      <span className="codex-popover-option-sub">({repo.currentBranch})</span>
                    </span>
                    {repo.path === workspaceInfo.repoPath && (
                      <span className="codex-check">
                        <IconCheck />
                      </span>
                    )}
                  </button>
                ))}
                <div className="codex-menu-divider" />
                <button
                  type="button"
                  className="codex-popover-option"
                  onClick={() => {
                    setComposerMenuOpen(null);
                    handleSwitchRepository(undefined, true);
                  }}
                >
                  <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                    <IconFolder /> フォルダを選択...
                  </span>
                </button>
              </div>
            </>
          )}
        </span>
        <span>で何を作りますか？</span>
      </h1>
    </div>
  )
);

export interface LandingTriagePillProps {
  epics: EpicGroup[];
  quickSessions: QuickStandaloneSession[];
  setActiveEpicId: React.Dispatch<React.SetStateAction<string>>;
  setSelectedSubItemId: React.Dispatch<React.SetStateAction<string | null>>;
  setSelectedQuickId: React.Dispatch<React.SetStateAction<string | null>>;
  setCenterMode: React.Dispatch<React.SetStateAction<CenterMode>>;
  handleMoveSubItemOnKanban: (
    epicId: string,
    itemId: string,
    targetStage: WorkStage,
    targetItemId?: string
  ) => void;
}

const LandingTriagePill = React.memo<LandingTriagePillProps>(
  ({
    epics,
    quickSessions,
    setActiveEpicId,
    setSelectedSubItemId,
    setSelectedQuickId,
    setCenterMode,
    handleMoveSubItemOnKanban,
  }) => {
    const blockedEpicItems = epics.flatMap((ep) =>
      ep.items
        .filter(
          (i) =>
            i.stage !== "todo" &&
            (i.health === "needs_decision" ||
              i.health === "draft_conflict" ||
              i.health === "draft_ci_failed")
        )
        .map((item) => ({ epicId: ep.id, item }))
    );
    const blockedQuicks = quickSessions.filter((q) => q.status === "needs_decision");
    const totalBlocked = blockedEpicItems.length + blockedQuicks.length;

    if (totalBlocked > 0) {
      return (
        <button
          type="button"
          className="landing-blocked-pill"
          onClick={() => {
            const firstBlockedEpic = blockedEpicItems[0];
            const firstBlockedQuick = blockedQuicks[0];
            if (firstBlockedEpic) {
              setActiveEpicId(firstBlockedEpic.epicId);
              setSelectedSubItemId(firstBlockedEpic.item.id);
              setSelectedQuickId(null);
              setCenterMode("focus_card");
            } else if (firstBlockedQuick) {
              setSelectedQuickId(firstBlockedQuick.id);
              setSelectedSubItemId(null);
              setCenterMode("focus_card");
            }
          }}
        >
          <span>●</span>
          <span>判断待ちのタスクが {totalBlocked} 件あります</span>
          <span style={{ fontWeight: 600, display: "inline-flex", alignItems: "center", gap: 4 }}>
            <span>タスクを表示</span>
            <IconChevronRight />
          </span>
        </button>
      );
    }

    const nextTodo = epics.flatMap((ep) =>
      ep.items.filter((i) => i.stage === "todo").map((item) => ({ epicId: ep.id, item }))
    )[0];
    if (!nextTodo) return null;

    return (
      <button
        type="button"
        className="landing-blocked-pill"
        style={{ borderColor: "rgba(255,255,255,0.09)", color: "#a1a1aa" }}
        onClick={() => {
          handleMoveSubItemOnKanban(nextTodo.epicId, nextTodo.item.id, "in_progress");
          setActiveEpicId(nextTodo.epicId);
          setSelectedSubItemId(nextTodo.item.id);
          setSelectedQuickId(null);
          setCenterMode("focus_card");
        }}
      >
        <span>{nextTodo.item.prOrIssueCode}</span>
        <span>{nextTodo.item.title}</span>
        <span
          style={{
            fontWeight: 600,
            color: "#e4e4e7",
            display: "inline-flex",
            alignItems: "center",
            gap: 4,
          }}
        >
          <span>Worktreeで開始</span>
          <IconChevronRight />
        </span>
      </button>
    );
  }
);

export type NewSessionLandingViewProps = LandingHeroRepoSelectorProps & LandingTriagePillProps;

export const NewSessionLandingView = React.memo<NewSessionLandingViewProps>((props) => (
  <div className="new-session-landing">
    <LandingHeroRepoSelector
      activeProject={props.activeProject}
      workspaceInfo={props.workspaceInfo}
      composerMenuOpen={props.composerMenuOpen}
      setComposerMenuOpen={props.setComposerMenuOpen}
      handleSwitchRepository={props.handleSwitchRepository}
    />
    <LandingTriagePill
      epics={props.epics}
      quickSessions={props.quickSessions}
      setActiveEpicId={props.setActiveEpicId}
      setSelectedSubItemId={props.setSelectedSubItemId}
      setSelectedQuickId={props.setSelectedQuickId}
      setCenterMode={props.setCenterMode}
      handleMoveSubItemOnKanban={props.handleMoveSubItemOnKanban}
    />
  </div>
));
