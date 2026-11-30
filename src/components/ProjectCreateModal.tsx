import React, { useEffect, useState } from "react";
import type { SpaceRecord } from "../types/kanban";
import { IconClose, IconFolder, IconFolderPlus } from "./Icons";

export type ProjectCreateSourceKind =
  | "existing_folder"
  | "create_folder"
  | "no_folder";

export interface ProjectCreateSubmitPayload {
  name: string;
  spaceId: string;
  sourceKind: ProjectCreateSourceKind;
  repoPath?: string | undefined;
  parentDir?: string | undefined;
  folderName?: string | undefined;
  initGit?: boolean | undefined;
  instructions?: string | undefined;
  pickNativeDialog?: boolean | undefined;
}

export interface ProjectCreateModalProps {
  open: boolean;
  spaces: SpaceRecord[];
  activeSpaceId: string;
  detectedRepos: Array<{ name: string; path: string; currentBranch: string }>;
  defaultParentDir: string;
  busy?: boolean | undefined;
  onClose: () => void;
  onSubmit: (payload: ProjectCreateSubmitPayload) => Promise<void>;
  onPickNativeFolder: (spaceId: string, name: string) => Promise<void>;
}

export const ProjectCreateModal: React.FC<ProjectCreateModalProps> = ({
  open,
  spaces,
  activeSpaceId,
  detectedRepos,
  defaultParentDir,
  busy,
  onClose,
  onSubmit,
  onPickNativeFolder,
// eslint-disable-next-line complexity -- プロジェクト作成フォームの状態管理のため許容
}) => {
  const [name, setName] = useState("");
  const [spaceId, setSpaceId] = useState(activeSpaceId || "work");
  const [sourceKind, setSourceKind] =
    useState<ProjectCreateSourceKind>("existing_folder");
  const [repoPath, setRepoPath] = useState("");
  const [parentDir, setParentDir] = useState(defaultParentDir);
  const [folderName, setFolderName] = useState("");
  const [initGit, setInitGit] = useState(true);
  const [instructions, setInstructions] = useState("");

  useEffect(() => {
    if (open) {
      setName("");
      setSpaceId(activeSpaceId || spaces[0]?.id || "work");
      setSourceKind("existing_folder");
      setRepoPath("");
      setParentDir(defaultParentDir);
      setFolderName("");
      setInitGit(true);
      setInstructions("");
    }
  }, [open, activeSpaceId, defaultParentDir, spaces]);

  if (!open) return null;

  const canSubmit =
    !busy &&
    (sourceKind === "existing_folder"
      ? repoPath.trim().length > 0
      : sourceKind === "create_folder"
      ? parentDir.trim().length > 0 &&
        (folderName.trim().length > 0 || name.trim().length > 0)
      : name.trim().length > 0);

  const handleCreate = async () => {
    if (!canSubmit) return;
    await onSubmit({
      name: name.trim(),
      spaceId,
      sourceKind,
      repoPath: sourceKind === "existing_folder" ? repoPath.trim() : undefined,
      parentDir: sourceKind === "create_folder" ? parentDir.trim() : undefined,
      folderName:
        sourceKind === "create_folder"
          ? (folderName.trim() || name.trim())
          : undefined,
      initGit: sourceKind === "create_folder" ? initGit : undefined,
      instructions: instructions.trim() || undefined,
    });
  };

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="新しいプロジェクトを作成"
      onClick={onClose}
    >
      <div
        className="project-modal-card"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="project-modal-header">
          <div className="project-modal-title-group">
            <IconFolderPlus />
            <span>新しいプロジェクト</span>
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

        <div className="project-modal-body">
          <div className="project-modal-field">
            <label className="project-modal-label">スペース</label>
            <div className="filter-pill-group">
              {spaces.map((sp) => (
                <button
                  key={sp.id}
                  type="button"
                  className={`filter-pill-btn ${spaceId === sp.id ? "active" : ""}`}
                  style={{ outline: "none" }}
                  onClick={() => setSpaceId(sp.id)}
                >
                  {sp.name}
                </button>
              ))}
            </div>
          </div>

          <div className="project-modal-field">
            <label className="project-modal-label">プロジェクト名</label>
            <input
              type="text"
              className="project-modal-input"
              placeholder="プロジェクト名"
              value={name}
              onChange={(e) => setName(e.target.value)}
              style={{ outline: "none" }}
              autoFocus
            />
          </div>

          <div className="project-modal-field">
            <label className="project-modal-label">作成方法</label>
            <div className="filter-pill-group">
              {(
                [
                  { id: "existing_folder", label: "既存フォルダ" },
                  { id: "create_folder", label: "新規フォルダ作成" },
                  { id: "no_folder", label: "フォルダ未指定" },
                ] as const
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  className={`filter-pill-btn ${sourceKind === opt.id ? "active" : ""}`}
                  style={{ outline: "none" }}
                  onClick={() => setSourceKind(opt.id)}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          </div>

          {sourceKind === "existing_folder" && (
            <div className="project-modal-field">
              <div className="project-modal-row-split">
                <input
                  type="text"
                  className="project-modal-input"
                  placeholder="/path/to/repo"
                  value={repoPath}
                  onChange={(e) => setRepoPath(e.target.value)}
                  style={{ outline: "none" }}
                />
                <button
                  type="button"
                  className="project-modal-secondary-btn"
                  style={{ outline: "none" }}
                  disabled={busy}
                  onClick={() => void onPickNativeFolder(spaceId, name.trim())}
                >
                  <IconFolder />
                  <span>選択...</span>
                </button>
              </div>
              {detectedRepos.length > 0 && (
                <div className="project-modal-repo-chips">
                  {detectedRepos.slice(0, 6).map((repo) => (
                    <button
                      key={repo.path}
                      type="button"
                      className={`project-modal-repo-chip ${
                        repoPath === repo.path ? "active" : ""
                      }`}
                      style={{ outline: "none" }}
                      onClick={() => {
                        setRepoPath(repo.path);
                        if (!name.trim()) setName(repo.name);
                      }}
                    >
                      <span>{repo.name}</span>
                      <span className="project-modal-repo-branch">
                        {repo.currentBranch}
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}

          {sourceKind === "create_folder" && (
            <div className="project-modal-field">
              <label className="project-modal-label">親ディレクトリ</label>
              <input
                type="text"
                className="project-modal-input"
                placeholder="親フォルダのパス"
                value={parentDir}
                onChange={(e) => setParentDir(e.target.value)}
                style={{ outline: "none" }}
              />
              <div className="project-modal-row-split" style={{ marginTop: 8 }}>
                <input
                  type="text"
                  className="project-modal-input"
                  placeholder="フォルダ名"
                  value={folderName}
                  onChange={(e) => setFolderName(e.target.value)}
                  style={{ outline: "none" }}
                />
                <button
                  type="button"
                  className={`filter-pill-btn ${initGit ? "active" : ""}`}
                  style={{ outline: "none", whiteSpace: "nowrap" }}
                  onClick={() => setInitGit((v) => !v)}
                >
                  git init
                </button>
              </div>
            </div>
          )}

          <div className="project-modal-field">
            <label className="project-modal-label">プロジェクト指針（任意）</label>
            <textarea
              className="project-modal-textarea"
              rows={3}
              placeholder="設計方針や前提ルール"
              value={instructions}
              onChange={(e) => setInstructions(e.target.value)}
              style={{ outline: "none" }}
            />
          </div>
        </div>

        <div className="project-modal-footer">
          <button
            type="button"
            className="project-modal-secondary-btn"
            style={{ outline: "none" }}
            onClick={onClose}
          >
            キャンセル
          </button>
          <button
            type="button"
            className="project-modal-primary-btn"
            style={{ outline: "none" }}
            disabled={!canSubmit}
            onClick={() => void handleCreate()}
          >
            {busy ? "作成中..." : "作成して開く"}
          </button>
        </div>
      </div>
    </div>
  );
};
