import React, { useEffect, useMemo, useRef, useState } from "react";
import { isImeComposingEvent } from "../lib/ime";
import type { ProjectRecord, SpaceRecord } from "../types/kanban";
import { IconClose, IconFolder, IconFolderPlus, IconPin, IconProjectRepo, IconSearch } from "./Icons";

export interface ProjectQuickJumpModalProps {
  open: boolean;
  projects: ProjectRecord[];
  spaces: SpaceRecord[];
  activeProjectId: string;
  activeSpaceId: string;
  onClose: () => void;
  onSelectProject: (projectId: string) => void;
  onOpenCreateProject: () => void;
}

export const ProjectQuickJumpModal: React.FC<ProjectQuickJumpModalProps> = ({
  open,
  projects,
  spaces,
  activeProjectId,
  activeSpaceId,
  onClose,
  onSelectProject,
  onOpenCreateProject,
}) => {
  const [query, setQuery] = useState("");
  const [scope, setScope] = useState<"space" | "all">("all");
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      setScope("all");
      setSelectedIndex(0);
      setTimeout(() => inputRef.current?.focus(), 20);
    }
  }, [open]);

  const spaceNameMap = useMemo(() => {
    const map = new Map<string, SpaceRecord>();
    spaces.forEach((s) => map.set(s.id, s));
    return map;
  }, [spaces]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return projects
      .filter((p) => !p.archived && p.repoExists !== false)
      .filter((p) => (scope === "space" ? p.spaceId === activeSpaceId : true))
      .filter((p) => {
        if (!q) return true;
        return (
          p.name.toLowerCase().includes(q) ||
          (p.primaryRepoPath?.toLowerCase().includes(q) ?? false) ||
          p.linkedRepoPaths.some((r) => r.toLowerCase().includes(q))
        );
      })
      .sort((a, b) => {
        const aBusy = (a.awaitingApprovalCount ?? 0) + (a.runningCount ?? 0);
        const bBusy = (b.awaitingApprovalCount ?? 0) + (b.runningCount ?? 0);
        if (aBusy !== bBusy) return bBusy - aBusy;
        if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
        return b.lastOpenedAtEpoch - a.lastOpenedAtEpoch;
      });
  }, [projects, scope, activeSpaceId, query]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [query, scope]);

  if (!open) return null;

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="プロジェクトを切り替え"
      onClick={onClose}
    >
      <div
        className="project-quick-jump-card"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Escape") {
            e.preventDefault();
            onClose();
          } else if (e.key === "ArrowDown") {
            e.preventDefault();
            setSelectedIndex((idx) =>
              filtered.length === 0 ? 0 : (idx + 1) % filtered.length
            );
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            setSelectedIndex((idx) =>
              filtered.length === 0
                ? 0
                : (idx - 1 + filtered.length) % filtered.length
            );
          } else if (e.key === "Enter" && filtered[selectedIndex]) {
            e.preventDefault();
            onSelectProject(filtered[selectedIndex].id);
            onClose();
          }
        }}
      >
        <div className="project-qj-search-row">
          <IconSearch />
          <input
            ref={inputRef}
            type="text"
            className="project-qj-input"
            placeholder="プロジェクトを検索"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            style={{ outline: "none" }}
          />
          <div className="filter-pill-group">
            <button
              type="button"
              className={`filter-pill-btn ${scope === "all" ? "active" : ""}`}
              style={{ outline: "none" }}
              onClick={() => setScope("all")}
            >
              すべて
            </button>
            <button
              type="button"
              className={`filter-pill-btn ${scope === "space" ? "active" : ""}`}
              style={{ outline: "none" }}
              onClick={() => setScope("space")}
            >
              現在のスペース
            </button>
          </div>
          <button
            type="button"
            className="header-ghost-icon-btn"
            style={{ outline: "none" }}
            aria-label="閉じる"
            onClick={onClose}
          >
            <IconClose />
          </button>
        </div>

        <div className="project-qj-list scrollable">
          {filtered.length === 0 ? (
            <div className="project-qj-empty">一致するプロジェクトはありません</div>
          ) : (
            filtered.map((proj, idx) => {
              const sp = spaceNameMap.get(proj.spaceId);
              const isSelected = idx === selectedIndex;
              const isActive = proj.id === activeProjectId;
              const running = proj.runningCount ?? 0;
              const awaiting = proj.awaitingApprovalCount ?? 0;
              return (
                <button
                  key={proj.id}
                  type="button"
                  className={`project-qj-row ${isSelected ? "selected" : ""} ${
                    isActive ? "active" : ""
                  }`}
                  style={{ outline: "none" }}
                  onMouseEnter={() => setSelectedIndex(idx)}
                  onClick={() => {
                    onSelectProject(proj.id);
                    onClose();
                  }}
                >
                  <span className="sidebar-project-icon">
                    {proj.primaryRepoPath ? <IconProjectRepo /> : <IconFolder />}
                  </span>
                  <span className="project-qj-name">{proj.name}</span>
                  {proj.pinned && (
                    <span className="project-qj-pin">
                      <IconPin />
                    </span>
                  )}
                  {sp && <span className="project-qj-space">{sp.name}</span>}
                  {awaiting > 0 && (
                    <span className="project-status-badge attention">
                      要判断 {awaiting}
                    </span>
                  )}
                  {running > 0 && (
                    <span className="project-status-badge running">
                      自走 {running}
                    </span>
                  )}
                  <span className="project-qj-path">
                    {proj.primaryRepoPath ?? "フォルダ未指定"}
                  </span>
                </button>
              );
            })
          )}
        </div>

        <div className="project-qj-footer">
          <button
            type="button"
            className="project-qj-create-btn"
            style={{ outline: "none" }}
            onClick={() => {
              onClose();
              onOpenCreateProject();
            }}
          >
            <IconFolderPlus />
            <span>新しいプロジェクトを作成</span>
          </button>
          <span className="project-qj-hint">↑↓ 選択 · Enter 開く</span>
        </div>
      </div>
    </div>
  );
};
