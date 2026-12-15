import React, { useEffect, useState } from "react";
import {
  DEFAULT_CHIA_APPEARANCE,
  type ChiaAccessory,
  type ChiaAppearanceConfig,
  type ChiaBaseShape,
  type ChiaBgColor,
  type ChiaKarteResponse,
  type ChiaOutfit,
} from "../lib/chia";
import { isImeComposingEvent } from "../lib/ime";
import type { ResidentPermission, ResidentProjectStatus } from "../lib/residentAgent";
import { ChiaAvatar } from "./ChiaAvatar";
import type {
  ProjectKnowledgeKind,
  ProjectRecord,
  SpaceRecord,
} from "../types/kanban";
import {
  IconArchive,
  IconBoard,
  IconBookOpen,
  IconCheck,
  IconClose,
  IconEdit,
  IconFolder,
  IconPin,
  IconPlus,
  IconProjectRepo,
  IconRestore,
} from "./Icons";

export interface ProjectHubViewProps {
  project: ProjectRecord;
  spaces: SpaceRecord[];
  detectedRepos: Array<{ name: string; path: string; currentBranch: string }>;
  onUpdateProject: (patch: {
    id: string;
    name?: string | undefined;
    spaceId?: string | undefined;
    instructions?: string | undefined;
    pinned?: boolean | undefined;
    primaryRepoPath?: string | null | undefined;
    linkedRepoPaths?: string[] | undefined;
    defaultAgent?: string | undefined;
    defaultApprovalMode?: string | undefined;
    residentAgent?: {
      enabled?: boolean | undefined;
      permission?: ResidentPermission | undefined;
      autoWorktreeReclaim?: boolean | undefined;
    } | undefined;
  }) => Promise<void>;
  residentStatus?: ResidentProjectStatus | undefined;
  residentPaused?: boolean | undefined;
  onToggleResidentPause?: (() => void) | undefined;
  chiaKarte?: ChiaKarteResponse | null | undefined;
  chiaAppearance?: ChiaAppearanceConfig | undefined;
  onUpdateChiaAppearance?:
    | ((patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => void)
    | undefined;
  onToggleChiaKarteLearning?: (() => void) | undefined;
  onCorrectChiaKarteEntry?: ((id: string, observation: string) => void) | undefined;
  onDeleteChiaKarteEntry?: ((id: string) => void) | undefined;
  onUpsertKnowledge: (payload: {
    projectId: string;
    key: string;
    title: string;
    kind: ProjectKnowledgeKind;
    content: string;
  }) => Promise<void>;
  onRemoveKnowledge: (projectId: string, key: string) => Promise<void>;
  onArchiveProject: (projectId: string) => Promise<void>;
  onStartNewSession: () => void;
  onOpenAllEpicsBoard: () => void;
  onOpenProjectArchives: (projectId: string) => void;
  onPickFolderForProject: (projectId: string, mode: "primary" | "linked") => Promise<void>;
}

const KNOWLEDGE_KIND_LABELS: Record<ProjectKnowledgeKind, string> = {
  decision: "決定",
  note: "メモ",
  doc_path: "資料パス",
  url: "URL",
};

export const ProjectHubView: React.FC<ProjectHubViewProps> = ({
  project,
  spaces,
  detectedRepos,
  onUpdateProject,
  onUpsertKnowledge,
  onRemoveKnowledge,
  onArchiveProject,
  onStartNewSession,
  onOpenAllEpicsBoard,
  onOpenProjectArchives,
  onPickFolderForProject,
  residentStatus,
  residentPaused,
  onToggleResidentPause,
  chiaKarte,
  chiaAppearance,
  onUpdateChiaAppearance,
  onToggleChiaKarteLearning,
  onCorrectChiaKarteEntry,
  onDeleteChiaKarteEntry,
// eslint-disable-next-line complexity -- プロジェクトハブ設定・ナレッジ管理の統合ビューのため許容
}) => {
  const [editingName, setEditingName] = useState(false);
  const [nameDraft, setNameDraft] = useState(project.name);
  const [instructionsDraft, setInstructionsDraft] = useState(project.instructions);
  const [instructionsDirty, setInstructionsDirty] = useState(false);
  const [spaceMenuOpen, setSpaceMenuOpen] = useState(false);
  const [repoPopoverOpen, setRepoPopoverOpen] = useState(false);
  const [repoInputDraft, setRepoInputDraft] = useState("");
  const [agentPopoverOpen, setAgentPopoverOpen] = useState(false);
  const [approvalPopoverOpen, setApprovalPopoverOpen] = useState(false);
  const [residentPermPopoverOpen, setResidentPermPopoverOpen] = useState(false);
  const [editingKarteId, setEditingKarteId] = useState<string | null>(null);
  const [editingKarteText, setEditingKarteText] = useState("");

  const residentCfg = project.residentAgent ?? {
    enabled: false,
    permission: "observe" as const,
    autoWorktreeReclaim: false,
  };
  const residentPermLabel =
    residentCfg.permission === "auto_fix"
      ? "CI・レビュー自動修正"
      : residentCfg.permission === "auto_resume"
      ? "中断の自動再開"
      : "監視・提案のみ";

  const [kKind, setKKind] = useState<ProjectKnowledgeKind>("note");
  const [kKey, setKKey] = useState("");
  const [kTitle, setKTitle] = useState("");
  const [kContent, setKContent] = useState("");

  useEffect(() => {
    setNameDraft(project.name);
    setInstructionsDraft(project.instructions);
    setInstructionsDirty(false);
    setEditingName(false);
  }, [project.id, project.name, project.instructions]);

  const currentSpace = spaces.find((s) => s.id === project.spaceId);

  const handleSaveName = async () => {
    setEditingName(false);
    const trimmed = nameDraft.trim();
    if (trimmed && trimmed !== project.name) {
      await onUpdateProject({ id: project.id, name: trimmed });
    } else {
      setNameDraft(project.name);
    }
  };

  const handleSaveInstructions = async () => {
    if (!instructionsDirty) return;
    await onUpdateProject({
      id: project.id,
      instructions: instructionsDraft,
    });
    setInstructionsDirty(false);
  };

  const handleAddKnowledge = async () => {
    const content = kContent.trim();
    if (!content) return;
    const key =
      kKey.trim() ||
      `k-${Date.now().toString(36)}`;
    const title = kTitle.trim() || key;
    await onUpsertKnowledge({
      projectId: project.id,
      key,
      title,
      kind: kKind,
      content,
    });
    setKKey("");
    setKTitle("");
    setKContent("");
  };

  const handleAddLinkedRepo = async (repoPath: string) => {
    const trimmed = repoPath.trim();
    if (!trimmed) return;
    if (!project.primaryRepoPath) {
      await onUpdateProject({ id: project.id, primaryRepoPath: trimmed });
    } else if (
      trimmed !== project.primaryRepoPath &&
      !project.linkedRepoPaths.includes(trimmed)
    ) {
      await onUpdateProject({
        id: project.id,
        linkedRepoPaths: [...project.linkedRepoPaths, trimmed],
      });
    }
    setRepoInputDraft("");
    setRepoPopoverOpen(false);
  };

  const handleRemoveLinkedRepo = async (targetPath: string) => {
    await onUpdateProject({
      id: project.id,
      linkedRepoPaths: project.linkedRepoPaths.filter((p) => p !== targetPath),
    });
  };

  return (
    <div className="project-hub-container scrollable">
      <div className="project-hub-header">
        <div className="project-hub-title-block">
          <span className="project-hub-repo-icon">
            {project.primaryRepoPath ? <IconProjectRepo /> : <IconFolder />}
          </span>
          {editingName ? (
            <input
              type="text"
              className="project-hub-title-input"
              value={nameDraft}
              onChange={(e) => setNameDraft(e.target.value)}
              onBlur={() => void handleSaveName()}
              onKeyDown={(e) => {
                if (isImeComposingEvent(e)) return;
                if (e.key === "Enter") void handleSaveName();
                if (e.key === "Escape") {
                  setNameDraft(project.name);
                  setEditingName(false);
                }
              }}
              style={{ outline: "none" }}
              autoFocus
            />
          ) : (
            <>
              <h1
                className="project-hub-title"
                onClick={() => setEditingName(true)}
                title="クリックしてプロジェクト名を編集"
              >
                {project.name}
              </h1>
              <button
                type="button"
                className="header-ghost-icon-btn project-hub-edit-name-btn"
                style={{ outline: "none" }}
                title="プロジェクト名を変更"
                aria-label="プロジェクト名を変更"
                onClick={() => setEditingName(true)}
              >
                <IconEdit />
              </button>
            </>
          )}

          <div className="project-hub-popover-anchor">
            <button
              type="button"
              className="project-hub-space-pill"
              style={{ outline: "none" }}
              onClick={() => setSpaceMenuOpen((v) => !v)}
            >
              <span>{currentSpace?.name ?? project.spaceId}</span>
            </button>
            {spaceMenuOpen && (
              <>
                <div
                  className="popover-click-backdrop"
                  onClick={() => setSpaceMenuOpen(false)}
                />
                <div
                  className="codex-inline-popover project-hub-dropdown"
                  onClick={(e) => e.stopPropagation()}
                >
                  {spaces.map((sp) => (
                    <button
                      key={sp.id}
                      type="button"
                      className="codex-submenu-item"
                      style={{ outline: "none" }}
                      onClick={() => {
                        setSpaceMenuOpen(false);
                        if (sp.id !== project.spaceId) {
                          void onUpdateProject({ id: project.id, spaceId: sp.id });
                        }
                      }}
                    >
                      <span>{sp.name}</span>
                      {sp.id === project.spaceId && (
                        <span className="codex-check">
                          <IconCheck />
                        </span>
                      )}
                    </button>
                  ))}
                </div>
              </>
            )}
          </div>
        </div>

        <div className="project-hub-header-actions">
          <button
            type="button"
            className="project-hub-primary-btn"
            style={{ outline: "none" }}
            onClick={onStartNewSession}
          >
            <IconPlus />
            <span>新しいセッション</span>
          </button>
          <button
            type="button"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={onOpenAllEpicsBoard}
          >
            <IconBoard />
            <span>全Epicボード</span>
          </button>
          <button
            type="button"
            className="project-hub-ghost-btn"
            style={{ outline: "none" }}
            onClick={() => onOpenProjectArchives(project.id)}
          >
            <IconRestore />
            <span>復元 ({project.archivedItemCount})</span>
          </button>
        </div>
      </div>

      <div className="project-hub-grid">
        <div className="project-hub-main-col">
          <section className="project-hub-card">
            <div className="project-hub-card-header">
              <div className="project-hub-card-title">
                <IconBookOpen />
                <span>プロジェクト指針</span>
              </div>
              <div className="project-hub-card-meta">
                <span className="project-hub-badge">L2 静的プレフィックス</span>
                {instructionsDirty && (
                  <button
                    type="button"
                    className="project-hub-save-btn"
                    style={{ outline: "none" }}
                    onClick={() => void handleSaveInstructions()}
                  >
                    保存
                  </button>
                )}
              </div>
            </div>
            <textarea
              className="project-hub-textarea"
              rows={5}
              placeholder="プロジェクト全体の目的・制約・コーディング規約"
              value={instructionsDraft}
              onChange={(e) => {
                setInstructionsDraft(e.target.value);
                setInstructionsDirty(true);
              }}
              onBlur={() => void handleSaveInstructions()}
              style={{ outline: "none" }}
            />
          </section>

          <section className="project-hub-card">
            <div className="project-hub-card-header">
              <div className="project-hub-card-title">
                <span>Project Knowledge</span>
              </div>
              <span className="project-hub-badge">
                {project.knowledge.length} 件
              </span>
            </div>

            {project.knowledge.length === 0 ? (
              <div className="project-hub-empty">
                登録されたナレッジはまだありません
              </div>
            ) : (
              <div className="project-hub-knowledge-list">
                {project.knowledge.map((item) => (
                  <div key={item.key} className="project-hub-knowledge-row">
                    <div className="project-hub-knowledge-head">
                      <span className="project-hub-k-kind">
                        {KNOWLEDGE_KIND_LABELS[item.kind]}
                      </span>
                      <code className="project-hub-k-key">[{item.key}]</code>
                      <span className="project-hub-k-title">{item.title}</span>
                      <button
                        type="button"
                        className="header-ghost-icon-btn"
                        style={{ outline: "none", marginLeft: "auto" }}
                        aria-label={`${item.key}を削除`}
                        onClick={() => void onRemoveKnowledge(project.id, item.key)}
                      >
                        <IconClose />
                      </button>
                    </div>
                    <div className="project-hub-k-content">{item.content}</div>
                  </div>
                ))}
              </div>
            )}

            <div className="project-hub-k-form">
              <div className="filter-pill-group">
                {(["decision", "note", "doc_path", "url"] as const).map((kind) => (
                  <button
                    key={kind}
                    type="button"
                    className={`filter-pill-btn ${kKind === kind ? "active" : ""}`}
                    style={{ outline: "none" }}
                    onClick={() => setKKind(kind)}
                  >
                    {KNOWLEDGE_KIND_LABELS[kind]}
                  </button>
                ))}
              </div>
              <div className="project-hub-k-inputs">
                <input
                  type="text"
                  className="project-modal-input"
                  placeholder="Key (例: auth-design)"
                  value={kKey}
                  onChange={(e) => setKKey(e.target.value)}
                  style={{ outline: "none", flex: "0 0 150px" }}
                />
                <input
                  type="text"
                  className="project-modal-input"
                  placeholder="タイトル"
                  value={kTitle}
                  onChange={(e) => setKTitle(e.target.value)}
                  style={{ outline: "none", flex: 1 }}
                />
              </div>
              <div className="project-hub-k-inputs">
                <input
                  type="text"
                  className="project-modal-input"
                  placeholder="内容・ファイルパス・URL"
                  value={kContent}
                  onChange={(e) => setKContent(e.target.value)}
                  onKeyDown={(e) => {
                    if (isImeComposingEvent(e)) return;
                    if (e.key === "Enter" && kContent.trim()) {
                      e.preventDefault();
                      void handleAddKnowledge();
                    }
                  }}
                  style={{ outline: "none", flex: 1 }}
                />
                <button
                  type="button"
                  className="project-hub-save-btn"
                  style={{ outline: "none" }}
                  disabled={!kContent.trim()}
                  onClick={() => void handleAddKnowledge()}
                >
                  追加
                </button>
              </div>
            </div>
          </section>
        </div>

        <div className="project-hub-side-col">
          <section className="project-hub-card">
            <div className="project-hub-card-header">
              <div className="project-hub-card-title">
                <IconFolder />
                <span>リポジトリ</span>
              </div>
              <div className="project-hub-popover-anchor">
                <button
                  type="button"
                  className="project-hub-ghost-btn"
                  style={{ outline: "none" }}
                  onClick={() => setRepoPopoverOpen((v) => !v)}
                >
                  <IconPlus />
                  <span>{project.primaryRepoPath ? "追加" : "紐づける"}</span>
                </button>
                {repoPopoverOpen && (
                  <>
                    <div
                      className="popover-click-backdrop"
                      onClick={() => setRepoPopoverOpen(false)}
                    />
                    <div
                      className="codex-inline-popover project-hub-repo-popover"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <button
                        type="button"
                        className="codex-submenu-item"
                        style={{ outline: "none" }}
                        onClick={() => {
                          setRepoPopoverOpen(false);
                          void onPickFolderForProject(
                            project.id,
                            project.primaryRepoPath ? "linked" : "primary"
                          );
                        }}
                      >
                        <span>フォルダを選択...</span>
                      </button>
                      <div className="codex-menu-divider" />
                      {detectedRepos.slice(0, 6).map((r) => (
                        <button
                          key={r.path}
                          type="button"
                          className="codex-submenu-item"
                          style={{ outline: "none" }}
                          onClick={() => void handleAddLinkedRepo(r.path)}
                        >
                          <span>{r.name}</span>
                          <span className="codex-menu-value">{r.currentBranch}</span>
                        </button>
                      ))}
                      <div className="project-hub-repo-input-row">
                        <input
                          type="text"
                          className="project-modal-input"
                          placeholder="/path/to/repo"
                          value={repoInputDraft}
                          onChange={(e) => setRepoInputDraft(e.target.value)}
                          onKeyDown={(e) => {
                            if (isImeComposingEvent(e)) return;
                            if (e.key === "Enter" && repoInputDraft.trim()) {
                              e.preventDefault();
                              void handleAddLinkedRepo(repoInputDraft);
                            }
                          }}
                          style={{ outline: "none" }}
                        />
                      </div>
                    </div>
                  </>
                )}
              </div>
            </div>

            {!project.primaryRepoPath ? (
              <div className="project-hub-empty">フォルダ未指定</div>
            ) : (
              <div className="project-hub-repo-list">
                <div className="project-hub-repo-item">
                  <span className="project-hub-k-kind">主</span>
                  <span className="project-hub-repo-path" title={project.primaryRepoPath}>
                    {project.primaryRepoPath}
                  </span>
                </div>
                {project.linkedRepoPaths.map((rp) => (
                  <div key={rp} className="project-hub-repo-item">
                    <span className="project-hub-k-kind">連携</span>
                    <span className="project-hub-repo-path" title={rp}>
                      {rp}
                    </span>
                    <button
                      type="button"
                      className="header-ghost-icon-btn"
                      style={{ outline: "none" }}
                      aria-label={`${rp}の連携を解除`}
                      onClick={() => void handleRemoveLinkedRepo(rp)}
                    >
                      <IconClose />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </section>

          <section className="project-hub-card">
            <div className="project-hub-card-header">
              <div className="project-hub-card-title">
                <span>既定設定 & 管理</span>
              </div>
            </div>

            <div className="project-hub-setting-row">
              <span>既定エージェント</span>
              <div className="project-hub-popover-anchor">
                <button
                  type="button"
                  className="project-hub-ghost-btn"
                  style={{ outline: "none" }}
                  onClick={() => setAgentPopoverOpen((v) => !v)}
                >
                  <span>{project.defaultAgent || "グローバル設定"}</span>
                </button>
                {agentPopoverOpen && (
                  <>
                    <div
                      className="popover-click-backdrop"
                      onClick={() => setAgentPopoverOpen(false)}
                    />
                    <div
                      className="codex-inline-popover project-hub-dropdown"
                      onClick={(e) => e.stopPropagation()}
                    >
                      {(
                        [
                          { id: "", label: "グローバル設定" },
                          { id: "codex", label: "Codex" },
                          { id: "claude_code", label: "Claude Code" },
                          { id: "antigravity", label: "Antigravity" },
                        ] as const
                      ).map((opt) => (
                        <button
                          key={opt.id || "global"}
                          type="button"
                          className="codex-submenu-item"
                          style={{ outline: "none" }}
                          onClick={() => {
                            setAgentPopoverOpen(false);
                            void onUpdateProject({
                              id: project.id,
                              defaultAgent: opt.id,
                            });
                          }}
                        >
                          <span>{opt.label}</span>
                          {(project.defaultAgent || "") === opt.id && (
                            <span className="codex-check">
                              <IconCheck />
                            </span>
                          )}
                        </button>
                      ))}
                    </div>
                  </>
                )}
              </div>
            </div>

            <div className="project-hub-setting-row">
              <span>既定承認モード</span>
              <div className="project-hub-popover-anchor">
                <button
                  type="button"
                  className="project-hub-ghost-btn"
                  style={{ outline: "none" }}
                  onClick={() => setApprovalPopoverOpen((v) => !v)}
                >
                  <span>
                    {project.defaultApprovalMode === "auto_approve"
                      ? "自動承認"
                      : project.defaultApprovalMode === "ask_permission"
                      ? "毎回確認"
                      : "グローバル設定"}
                  </span>
                </button>
                {approvalPopoverOpen && (
                  <>
                    <div
                      className="popover-click-backdrop"
                      onClick={() => setApprovalPopoverOpen(false)}
                    />
                    <div
                      className="codex-inline-popover project-hub-dropdown"
                      onClick={(e) => e.stopPropagation()}
                    >
                      {(
                        [
                          { id: "", label: "グローバル設定" },
                          { id: "ask_permission", label: "毎回確認" },
                          { id: "auto_approve", label: "自動承認" },
                        ] as const
                      ).map((opt) => (
                        <button
                          key={opt.id || "global"}
                          type="button"
                          className="codex-submenu-item"
                          style={{ outline: "none" }}
                          onClick={() => {
                            setApprovalPopoverOpen(false);
                            void onUpdateProject({
                              id: project.id,
                              defaultApprovalMode: opt.id,
                            });
                          }}
                        >
                          <span>{opt.label}</span>
                          {(project.defaultApprovalMode || "") === opt.id && (
                            <span className="codex-check">
                              <IconCheck />
                            </span>
                          )}
                        </button>
                      ))}
                    </div>
                  </>
                )}
              </div>
            </div>

            <div className="project-hub-setting-row">
              <span>常駐監視</span>
              <button
                type="button"
                data-testid="resident-enabled-toggle"
                className={`project-hub-ghost-btn ${residentCfg.enabled ? "active" : ""}`}
                style={{ outline: "none" }}
                onClick={() =>
                  void onUpdateProject({
                    id: project.id,
                    residentAgent: {
                      enabled: !residentCfg.enabled,
                      permission: residentCfg.permission,
                    },
                  })
                }
              >
                <span>{residentCfg.enabled ? "有効" : "無効"}</span>
              </button>
            </div>

            {residentCfg.enabled && (
              <>
                <div className="project-hub-setting-row">
                  <span>常駐の権限範囲</span>
                  <div className="project-hub-popover-anchor">
                    <button
                      type="button"
                      data-testid="resident-permission-btn"
                      className="project-hub-ghost-btn"
                      style={{ outline: "none" }}
                      onClick={() => setResidentPermPopoverOpen((v) => !v)}
                    >
                      <span>{residentPermLabel}</span>
                    </button>
                    {residentPermPopoverOpen && (
                      <>
                        <div
                          className="popover-click-backdrop"
                          onClick={() => setResidentPermPopoverOpen(false)}
                        />
                        <div
                          className="codex-inline-popover project-hub-dropdown"
                          onClick={(e) => e.stopPropagation()}
                        >
                          {(
                            [
                              { id: "observe", label: "監視・提案のみ" },
                              { id: "auto_resume", label: "中断の自動再開" },
                              { id: "auto_fix", label: "CI・レビュー自動修正" },
                            ] as const
                          ).map((opt) => (
                            <button
                              key={opt.id}
                              type="button"
                              data-testid={`resident-perm-${opt.id}`}
                              className="codex-submenu-item"
                              style={{ outline: "none" }}
                              onClick={() => {
                                setResidentPermPopoverOpen(false);
                                void onUpdateProject({
                                  id: project.id,
                                  residentAgent: {
                                    enabled: true,
                                    permission: opt.id,
                                  },
                                });
                              }}
                            >
                              <span>{opt.label}</span>
                              {residentCfg.permission === opt.id && (
                                <span className="codex-check">
                                  <IconCheck />
                                </span>
                              )}
                            </button>
                          ))}
                        </div>
                      </>
                    )}
                  </div>
                </div>

                <div className="project-hub-setting-row">
                  <span>
                    {residentPaused
                      ? "一時停止中"
                      : residentStatus?.lastActionSummary ||
                        (residentStatus?.watchedPrCount
                          ? `PR ${residentStatus.watchedPrCount}件監視中`
                          : "待機中")}
                  </span>
                  {onToggleResidentPause && (
                    <button
                      type="button"
                      data-testid="resident-pause-toggle"
                      className={`project-hub-ghost-btn ${residentPaused ? "active" : ""}`}
                      style={{ outline: "none" }}
                      onClick={onToggleResidentPause}
                    >
                      <span>{residentPaused ? "再開" : "停止"}</span>
                    </button>
                  )}
                </div>
              </>
            )}

            {residentCfg.enabled && chiaKarte && (
              <div className="project-hub-karte-section" data-testid="chia-karte-section">
                <div className="project-hub-setting-row">
                  <span>
                    Chia カルテ学習{" "}
                    <span data-testid="chia-karte-count">({chiaKarte.entries.length}件)</span>
                  </span>
                  {onToggleChiaKarteLearning && (
                    <button
                      type="button"
                      data-testid="chia-karte-learning-toggle"
                      className={`project-hub-ghost-btn ${chiaKarte.learningEnabled ? "active" : ""}`}
                      style={{ outline: "none" }}
                      onClick={onToggleChiaKarteLearning}
                    >
                      <span>{chiaKarte.learningEnabled ? "有効" : "停止"}</span>
                    </button>
                  )}
                </div>
                {chiaKarte.entries.length > 0 && (
                  <div className="project-hub-karte-list" data-testid="chia-karte-list">
                    {chiaKarte.entries.map((entry) => (
                      <div
                        key={entry.id}
                        className="project-hub-karte-item"
                        data-testid={`chia-karte-item-${entry.id}`}
                      >
                        <div className="project-hub-karte-meta">
                          <span>{entry.source === "explicit_user" ? "本人登録" : "自動推測"}</span>
                          <span>{entry.confidencePercent}%</span>
                        </div>
                        {editingKarteId === entry.id ? (
                          <div className="project-hub-karte-edit-row">
                            <input
                              type="text"
                              data-testid={`chia-karte-edit-input-${entry.id}`}
                              className="project-hub-karte-input"
                              style={{ outline: "none" }}
                              value={editingKarteText}
                              placeholder="内容を訂正"
                              onChange={(e) => setEditingKarteText(e.target.value)}
                              onKeyDown={(e) => {
                                if (isImeComposingEvent(e)) return;
                                if (e.key === "Enter" && editingKarteText.trim() && onCorrectChiaKarteEntry) {
                                  e.preventDefault();
                                  onCorrectChiaKarteEntry(entry.id, editingKarteText.trim());
                                  setEditingKarteId(null);
                                } else if (e.key === "Escape") {
                                  setEditingKarteId(null);
                                }
                              }}
                            />
                            <button
                              type="button"
                              data-testid={`chia-karte-save-${entry.id}`}
                              className="project-hub-ghost-btn active"
                              style={{ outline: "none" }}
                              onClick={() => {
                                if (editingKarteText.trim() && onCorrectChiaKarteEntry) {
                                  onCorrectChiaKarteEntry(entry.id, editingKarteText.trim());
                                  setEditingKarteId(null);
                                }
                              }}
                            >
                              保存
                            </button>
                          </div>
                        ) : (
                          <div className="project-hub-karte-obs">{entry.observation}</div>
                        )}
                        <div className="project-hub-karte-actions">
                          {onCorrectChiaKarteEntry && editingKarteId !== entry.id && (
                            <button
                              type="button"
                              data-testid={`chia-karte-edit-${entry.id}`}
                              className="project-hub-ghost-btn"
                              style={{ outline: "none" }}
                              onClick={() => {
                                setEditingKarteId(entry.id);
                                setEditingKarteText(entry.observation);
                              }}
                            >
                              訂正
                            </button>
                          )}
                          {onDeleteChiaKarteEntry && (
                            <button
                              type="button"
                              data-testid={`chia-karte-delete-${entry.id}`}
                              className="project-hub-ghost-btn"
                              style={{ outline: "none" }}
                              onClick={() => onDeleteChiaKarteEntry(entry.id)}
                            >
                              削除
                            </button>
                          )}
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}

            {residentCfg.enabled && onUpdateChiaAppearance && (
              <ChiaAppearanceEditor
                appearance={chiaAppearance ?? DEFAULT_CHIA_APPEARANCE}
                paused={Boolean(residentPaused)}
                onUpdate={onUpdateChiaAppearance}
              />
            )}

            <div className="project-hub-manage-actions">
              <button
                type="button"
                className={`project-hub-ghost-btn ${project.pinned ? "active" : ""}`}
                style={{ outline: "none" }}
                onClick={() =>
                  void onUpdateProject({
                    id: project.id,
                    pinned: !project.pinned,
                  })
                }
              >
                <IconPin />
                <span>{project.pinned ? "ピン留め解除" : "ピン留め"}</span>
              </button>
              <button
                type="button"
                className="project-hub-danger-btn"
                style={{ outline: "none" }}
                onClick={() => void onArchiveProject(project.id)}
              >
                <IconArchive />
                <span>アーカイブ</span>
              </button>
            </div>
          </section>
        </div>
      </div>
    </div>
  );
};

const BASE_OPTIONS: ChiaBaseShape[] = ["prism", "sprout", "cloud", "star"];
const BG_OPTIONS: ChiaBgColor[] = ["indigo", "mint", "peach", "sky", "lavender", "amber"];
const OUTFIT_OPTIONS: ChiaOutfit[] = ["collar", "hoodie", "cape", "vest", "scarf"];
const ACCESSORY_OPTIONS: ChiaAccessory[] = [
  "antenna",
  "glasses",
  "headphones",
  "beret",
  "magnifier",
  "wrench",
  "clipboard",
  "crown",
  "none",
];

function cycleOption<T>(list: readonly T[], current: T): T {
  const idx = list.indexOf(current);
  return list[(idx + 1) % list.length] ?? current;
}

function ChiaAppearanceEditor(props: {
  appearance: ChiaAppearanceConfig;
  paused: boolean;
  onUpdate: (patch: Partial<ChiaAppearanceConfig> & { reset?: boolean }) => void;
}) {
  const { appearance, paused, onUpdate } = props;
  return (
    <div className="project-hub-karte-section" data-testid="chia-appearance-section">
      <div className="project-hub-setting-row">
        <div className="project-hub-appearance-head">
          <ChiaAvatar
            config={appearance}
            mood={paused ? "paused" : "idle"}
            size={44}
            testId="chia-preview-avatar"
          />
          <span>Chia 外見</span>
        </div>
        <button
          type="button"
          data-testid="chia-appearance-reset"
          className="project-hub-ghost-btn"
          style={{ outline: "none" }}
          onClick={() => onUpdate({ reset: true })}
        >
          初期化
        </button>
      </div>
      <div className="project-hub-appearance-controls">
        <button
          type="button"
          data-testid="chia-appearance-base"
          className="project-hub-ghost-btn"
          style={{ outline: "none" }}
          onClick={() => onUpdate({ baseShape: cycleOption(BASE_OPTIONS, appearance.baseShape) })}
        >
          ベース: {appearance.baseShape}
        </button>
        <button
          type="button"
          data-testid="chia-appearance-bg"
          className="project-hub-ghost-btn"
          style={{ outline: "none" }}
          onClick={() => onUpdate({ bgColor: cycleOption(BG_OPTIONS, appearance.bgColor) })}
        >
          配色: {appearance.bgColor}
        </button>
        <button
          type="button"
          data-testid="chia-appearance-outfit"
          className="project-hub-ghost-btn"
          style={{ outline: "none" }}
          onClick={() => onUpdate({ outfit: cycleOption(OUTFIT_OPTIONS, appearance.outfit) })}
        >
          衣装: {appearance.outfit}
        </button>
        <button
          type="button"
          data-testid="chia-appearance-accessory"
          className="project-hub-ghost-btn"
          style={{ outline: "none" }}
          onClick={() => onUpdate({ accessory: cycleOption(ACCESSORY_OPTIONS, appearance.accessory) })}
        >
          小物: {appearance.accessory}
        </button>
      </div>
    </div>
  );
}
