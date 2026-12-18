import React, { useMemo, useRef, useState } from "react";
import { resolveCapsuleFinalStatus } from "../lib/archiveCapsuleStatus";
import { useDismissPopover } from "../lib/useDismissPopover";
import type { CompressedSessionCapsuleItem, ProjectRecord } from "../types/kanban";
import { SessionStatusMark } from "./SessionStatusMark";
import {
  IconArchive,
  IconCheck,
  IconChevronDown,
  IconClose,
  IconCodeSession,
  IconEpic,
  IconFolder,
  IconProjectRepo,
  IconSearch,
  IconTrash,
} from "./Icons";

export interface ArchiveDrawerProps {
  open: boolean;
  capsules: CompressedSessionCapsuleItem[];
  onClose: () => void;
  onRestore: (capsule: CompressedSessionCapsuleItem, projectId?: string) => void;
  onPermanentDelete: (
    capsule: CompressedSessionCapsuleItem,
    projectId?: string
  ) => void;
  onSweepCompleted: () => void;
  onClearAll: () => void;
  ignoreOutsideClickSelector?: string | undefined;
  projects?: ProjectRecord[] | undefined;
  activeProjectId?: string | undefined;
  targetProjectId?: string | null | undefined;
  onSelectTargetProject?: ((projectId: string) => void) | undefined;
  targetCapsules?: CompressedSessionCapsuleItem[] | undefined;
  loadingTargetArchives?: boolean | undefined;
  archivedProjects?: ProjectRecord[] | undefined;
  onRestoreProject?: ((project: ProjectRecord) => void) | undefined;
  onPermanentDeleteProject?: ((project: ProjectRecord) => void) | undefined;
}

type ArchiveFilterKind = "all" | "project" | "epic" | "session";

function getCapsuleEpochMs(capsule: CompressedSessionCapsuleItem): number {
  if (
    typeof capsule.archivedAtEpoch === "number" &&
    Number.isFinite(capsule.archivedAtEpoch)
  ) {
    return capsule.archivedAtEpoch < 1e12
      ? capsule.archivedAtEpoch * 1000
      : capsule.archivedAtEpoch;
  }
  const parsed = Date.parse(capsule.compressedAt);
  return Number.isFinite(parsed) ? parsed : 0;
}

function formatRelativeTime(epochMs: number): string {
  if (!epochMs) return "";
  const diffMs = Math.max(0, Date.now() - epochMs);
  const mins = Math.floor(diffMs / 60000);
  if (mins < 1) return "たった今";
  if (mins < 60) return `${mins}分前`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}時間前`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days}日前`;
  return new Date(epochMs).toLocaleDateString("ja-JP", {
    month: "numeric",
    day: "numeric",
  });
}

const ArchiveProjectSelector: React.FC<{
  projects: ProjectRecord[];
  effectiveProject: ProjectRecord | undefined;
  effectiveProjectId: string;
  projectMenuOpen: boolean;
  onToggleMenu: () => void;
  onCloseMenu: () => void;
  onSelectProject: (projectId: string) => void;
}> = ({
  projects,
  effectiveProject,
  effectiveProjectId,
  projectMenuOpen,
  onToggleMenu,
  onCloseMenu,
  onSelectProject,
}) => (
  <div className="archive-drawer-project-bar">
    <span className="archive-drawer-project-label">対象:</span>
    <div className="project-hub-popover-anchor" style={{ flex: 1, minWidth: 0 }}>
      <button
        type="button"
        className="archive-drawer-project-btn"
        style={{ outline: "none" }}
        onClick={onToggleMenu}
      >
        <span
          className="project-color-dot"
          style={{
            background: effectiveProject?.accentColor || "#60a5fa",
          }}
        />
        <span className="archive-drawer-project-name">
          {effectiveProject?.name ?? "プロジェクト"}
        </span>
        <IconChevronDown />
      </button>
      {projectMenuOpen && (
        <>
          <div className="popover-click-backdrop" onClick={onCloseMenu} />
          <div
            className="codex-inline-popover archive-drawer-project-menu"
            onClick={(e) => e.stopPropagation()}
          >
            {projects
              .filter((p) => !p.archived && p.repoExists !== false)
              .map((proj) => (
                <button
                  key={proj.id}
                  type="button"
                  className="codex-submenu-item"
                  style={{ outline: "none" }}
                  onClick={() => {
                    onCloseMenu();
                    onSelectProject(proj.id);
                  }}
                >
                  <span>{proj.name}</span>
                  <span className="codex-menu-value">
                    {proj.archivedItemCount > 0 ? `${proj.archivedItemCount}` : ""}
                    {proj.id === effectiveProjectId && (
                      <span className="codex-check">
                        <IconCheck />
                      </span>
                    )}
                  </span>
                </button>
              ))}
          </div>
        </>
      )}
    </div>
  </div>
);

const ArchiveProjectItem: React.FC<{
  proj: ProjectRecord;
  onRestoreProject?: ((project: ProjectRecord) => void) | undefined;
  onPermanentDeleteProject?: ((project: ProjectRecord) => void) | undefined;
}> = ({ proj, onRestoreProject, onPermanentDeleteProject }) => {
  const epochMs = proj.archivedAtEpoch ? proj.archivedAtEpoch * 1000 : 0;
  const relTime = formatRelativeTime(epochMs);
  return (
    <div className="archive-drawer-item">
      <div className="archive-drawer-item-head">
        <span className="archive-drawer-item-kind">
          {proj.primaryRepoPath ? <IconProjectRepo /> : <IconFolder />}
        </span>
        <span className="archive-drawer-item-title" title={proj.name}>
          {proj.name}
        </span>
        {relTime && <span className="archive-drawer-item-time">{relTime}</span>}
      </div>
      <div className="archive-drawer-item-meta">
        <span className="archive-drawer-item-kind-label">種類: プロジェクト</span>
        <span className="archive-drawer-item-summary">
          {proj.primaryRepoPath ?? "フォルダ未指定"}
        </span>
      </div>
      <div className="archive-drawer-item-actions is-separated">
        {onRestoreProject && (
          <button
            type="button"
            className="btn-secondary-sm"
            style={{ outline: "none" }}
            onClick={() => onRestoreProject(proj)}
          >
            復元
          </button>
        )}
        {onPermanentDeleteProject && (
          <button
            type="button"
            className="btn-danger-sm"
            style={{ outline: "none" }}
            aria-label={`${proj.name}を完全に削除`}
            onClick={() => onPermanentDeleteProject(proj)}
          >
            <IconTrash />
            <span>完全削除</span>
          </button>
        )}
      </div>
    </div>
  );
};

const ArchiveCapsuleItem: React.FC<{
  cap: CompressedSessionCapsuleItem;
  effectiveProjectId: string;
  onRestore: (capsule: CompressedSessionCapsuleItem, projectId?: string) => void;
  onPermanentDelete: (capsule: CompressedSessionCapsuleItem, projectId?: string) => void;
}> = ({ cap, effectiveProjectId, onRestore, onPermanentDelete }) => {
  const isEpic = cap.kind === "epic";
  const relTime = formatRelativeTime(getCapsuleEpochMs(cap));
  const summaryLine = cap.conclusionLines[0] ?? cap.compressionReason;
  const finalStatus = resolveCapsuleFinalStatus(cap);
  return (
    <div className="archive-drawer-item">
      <div className="archive-drawer-item-head">
        <span className="archive-drawer-item-kind">
          {isEpic ? (
            <>
              <IconEpic />
              {typeof cap.subItemCount === "number" && (
                <span className="archive-drawer-subcount">{cap.subItemCount}件</span>
              )}
            </>
          ) : (
            <IconCodeSession />
          )}
        </span>
        <span className="archive-drawer-item-title" title={cap.title}>
          {cap.title}
        </span>
        {finalStatus && (
          <span className="archive-drawer-item-status">
            <SessionStatusMark indicator={finalStatus} />
            <span className="archive-drawer-item-status-label">{finalStatus.label}</span>
          </span>
        )}
        {relTime && <span className="archive-drawer-item-time">{relTime}</span>}
      </div>
      <div className="archive-drawer-item-meta">
        <span className="archive-drawer-item-kind-label">
          種類: {isEpic ? "Epic" : "単発セッション"}
        </span>
        {cap.worktreeBranch && (
          <code className="archive-drawer-item-branch">{cap.worktreeBranch}</code>
        )}
        {summaryLine && (
          <span className="archive-drawer-item-summary" title={summaryLine}>
            {summaryLine}
          </span>
        )}
      </div>
      <div className="archive-drawer-item-actions is-separated">
        <button
          type="button"
          className="btn-secondary-sm"
          style={{ outline: "none" }}
          onClick={() => onRestore(cap, effectiveProjectId || undefined)}
        >
          復元
        </button>
        <button
          type="button"
          className="btn-danger-sm"
          style={{ outline: "none" }}
          aria-label={`${cap.title}を完全に削除`}
          onClick={() => onPermanentDelete(cap, effectiveProjectId || undefined)}
        >
          <IconTrash />
          <span>完全削除</span>
        </button>
      </div>
    </div>
  );
};

const ArchiveDrawerList: React.FC<{
  loadingTargetArchives: boolean;
  sortedAndFiltered: CompressedSessionCapsuleItem[];
  filteredArchivedProjects: ProjectRecord[];
  effectiveProjectId: string;
  onRestore: (capsule: CompressedSessionCapsuleItem, projectId?: string) => void;
  onPermanentDelete: (capsule: CompressedSessionCapsuleItem, projectId?: string) => void;
  onRestoreProject?: ((project: ProjectRecord) => void) | undefined;
  onPermanentDeleteProject?: ((project: ProjectRecord) => void) | undefined;
}> = ({
  loadingTargetArchives,
  sortedAndFiltered,
  filteredArchivedProjects,
  effectiveProjectId,
  onRestore,
  onPermanentDelete,
  onRestoreProject,
  onPermanentDeleteProject,
}) => {
  if (loadingTargetArchives) {
    return (
      <div className="archive-drawer-list">
        <div className="archive-drawer-empty">
          <span>読み込み中...</span>
        </div>
      </div>
    );
  }
  if (sortedAndFiltered.length === 0 && filteredArchivedProjects.length === 0) {
    return (
      <div className="archive-drawer-list">
        <div className="archive-drawer-empty">
          <IconArchive />
          <span>アーカイブは空です</span>
        </div>
      </div>
    );
  }
  return (
    <div className="archive-drawer-list">
      {filteredArchivedProjects.map((proj) => (
        <ArchiveProjectItem
          key={`proj-${proj.id}`}
          proj={proj}
          onRestoreProject={onRestoreProject}
          onPermanentDeleteProject={onPermanentDeleteProject}
        />
      ))}
      {sortedAndFiltered.map((cap) => (
        <ArchiveCapsuleItem
          key={cap.sessionId}
          cap={cap}
          effectiveProjectId={effectiveProjectId}
          onRestore={onRestore}
          onPermanentDelete={onPermanentDelete}
        />
      ))}
    </div>
  );
};

const ArchiveDrawerFooter: React.FC<{
  isViewingOtherProject: boolean;
  hasItems: boolean;
  onSweepCompleted: () => void;
  onClearAll: () => void;
}> = ({ isViewingOtherProject, hasItems, onSweepCompleted, onClearAll }) => (
  <div className="archive-drawer-footer">
    <button
      type="button"
      className="archive-drawer-footer-btn"
      style={{ outline: "none" }}
      disabled={isViewingOtherProject}
      onClick={onSweepCompleted}
    >
      完了を整理
    </button>
    <button
      type="button"
      className="archive-drawer-footer-btn danger"
      style={{ outline: "none" }}
      disabled={!hasItems || isViewingOtherProject}
      onClick={onClearAll}
    >
      すべて空にする
    </button>
  </div>
);

export const ArchiveDrawer: React.FC<ArchiveDrawerProps> = ({
  open,
  capsules,
  onClose,
  onRestore,
  onPermanentDelete,
  onSweepCompleted,
  onClearAll,
  ignoreOutsideClickSelector,
  projects = [],
  activeProjectId,
  targetProjectId,
  onSelectTargetProject,
  targetCapsules,
  loadingTargetArchives = false,
  archivedProjects = [],
  onRestoreProject,
  onPermanentDeleteProject,
}) => {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  const [filterKind, setFilterKind] = useState<ArchiveFilterKind>("all");
  const [projectMenuOpen, setProjectMenuOpen] = useState(false);

  useDismissPopover(open, [panelRef], onClose, ignoreOutsideClickSelector);

  const effectiveProjectId = targetProjectId || activeProjectId || "";
  const isViewingOtherProject =
    Boolean(effectiveProjectId) && effectiveProjectId !== activeProjectId;
  const activeList = isViewingOtherProject
    ? targetCapsules ?? []
    : capsules;
  const effectiveProject = projects.find((p) => p.id === effectiveProjectId);

  const sortedAndFiltered = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return [...activeList]
      .sort((a, b) => getCapsuleEpochMs(b) - getCapsuleEpochMs(a))
      .filter((cap) => {
        if (filterKind === "project") return false;
        const isEpic = cap.kind === "epic";
        if (filterKind === "epic" && !isEpic) return false;
        if (filterKind === "session" && isEpic) return false;
        if (!q) return true;
        return (
          cap.title.toLowerCase().includes(q) ||
          cap.worktreeBranch.toLowerCase().includes(q) ||
          (cap.epicName ? cap.epicName.toLowerCase().includes(q) : false) ||
          cap.conclusionLines.some((line) => line.toLowerCase().includes(q))
        );
      });
  }, [activeList, filterKind, searchQuery]);

  const filteredArchivedProjects = useMemo(() => {
    if (filterKind !== "all" && filterKind !== "project") return [];
    const q = searchQuery.trim().toLowerCase();
    return [...archivedProjects]
      .sort((a, b) => (b.archivedAtEpoch ?? 0) - (a.archivedAtEpoch ?? 0))
      .filter((proj) => {
        if (!q) return true;
        return (
          proj.name.toLowerCase().includes(q) ||
          (proj.primaryRepoPath?.toLowerCase().includes(q) ?? false)
        );
      });
  }, [archivedProjects, filterKind, searchQuery]);

  if (!open) return null;

  const totalCount = activeList.length + archivedProjects.length;

  return (
    <div
      ref={panelRef}
      className="archive-drawer-panel codex-inline-popover"
      role="dialog"
      aria-label="アーカイブ"
    >
      <div className="archive-drawer-header">
        <div className="archive-drawer-title-group">
          <IconArchive />
          <span className="archive-drawer-title">アーカイブ</span>
          <span className="archive-drawer-count">{totalCount}</span>
        </div>
        <button
          type="button"
          className="header-ghost-icon-btn"
          style={{ outline: "none" }}
          aria-label="アーカイブを閉じる"
          onClick={onClose}
        >
          <IconClose />
        </button>
      </div>

      {projects.length > 0 && onSelectTargetProject && (
        <ArchiveProjectSelector
          projects={projects}
          effectiveProject={effectiveProject}
          effectiveProjectId={effectiveProjectId}
          projectMenuOpen={projectMenuOpen}
          onToggleMenu={() => setProjectMenuOpen((v) => !v)}
          onCloseMenu={() => setProjectMenuOpen(false)}
          onSelectProject={onSelectTargetProject}
        />
      )}

      <div className="archive-drawer-controls">
        <div className="archive-drawer-search-wrap">
          <IconSearch />
          <input
            type="text"
            className="archive-drawer-search-input"
            placeholder="アーカイブを検索"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            style={{ outline: "none" }}
          />
        </div>
        <div className="filter-pill-group archive-drawer-filter-pills">
          {(
            [
              { id: "all", label: "すべて" },
              { id: "project", label: "プロジェクト" },
              { id: "epic", label: "Epic" },
              { id: "session", label: "セッション" },
            ] as const
          ).map((pill) => (
            <button
              key={pill.id}
              type="button"
              className={`filter-pill-btn ${
                filterKind === pill.id ? "active" : ""
              }`}
              style={{ outline: "none" }}
              onClick={() => setFilterKind(pill.id)}
            >
              {pill.label}
            </button>
          ))}
        </div>
      </div>

      <ArchiveDrawerList
        loadingTargetArchives={loadingTargetArchives}
        sortedAndFiltered={sortedAndFiltered}
        filteredArchivedProjects={filteredArchivedProjects}
        effectiveProjectId={effectiveProjectId}
        onRestore={onRestore}
        onPermanentDelete={onPermanentDelete}
        onRestoreProject={onRestoreProject}
        onPermanentDeleteProject={onPermanentDeleteProject}
      />

      <ArchiveDrawerFooter
        isViewingOtherProject={isViewingOtherProject}
        hasItems={activeList.length > 0}
        onSweepCompleted={onSweepCompleted}
        onClearAll={onClearAll}
      />
    </div>
  );
};
