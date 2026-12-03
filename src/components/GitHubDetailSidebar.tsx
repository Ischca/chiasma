import React, { useMemo, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { parseGitHubActionResponse } from "../lib/githubIssues";
import { filterReviewerCandidates } from "../lib/githubPullRequests";
import { isImeComposingEvent } from "../lib/ime";
import { readJsonRecord } from "../lib/workspaceGuards";
import type {
  GitHubIssueLabelDetail,
  GitHubMetadataPayload,
  GitHubMilestoneSummary,
  GitHubProjectItemRef,
} from "../types/kanban";
import { IconCheck, IconClose, IconExternalIde, IconPlus } from "./Icons";

export interface GitHubDetailSidebarProps {
  kind: "issue" | "pr";
  number: number;
  itemUrl: string;
  repoPath: string;
  prAuthor?: string | undefined;
  assignees: string[];
  labels: GitHubIssueLabelDetail[];
  reviewRequests?: string[] | undefined;
  milestone?: GitHubMilestoneSummary | null | undefined;
  projectItems?: GitHubProjectItemRef[] | undefined;
  metadata: GitHubMetadataPayload | null;
  onRefreshDetail: () => void | Promise<void>;
}

interface SidebarOption {
  id: string;
  label: string;
  selected: boolean;
  color?: string | undefined;
}

function normalizeColorHex(color?: string): string | undefined {
  if (!color) return undefined;
  const clean = color.replace(/^#/, "").trim();
  return /^[0-9a-fA-F]{6}$/.test(clean) ? `#${clean}` : undefined;
}

function deriveRepoBaseUrl(itemUrl: string): string {
  const m = itemUrl.match(/^(https:\/\/github\.com\/[^/]+\/[^/]+)/);
  return m?.[1] ?? "";
}

const SidebarSearchPopover: React.FC<{
  title: string;
  options: SidebarOption[];
  emptyText: string;
  emptyActionUrl?: string | undefined;
  emptyActionLabel?: string | undefined;
  busy: boolean;
  onToggleOption: (option: SidebarOption) => void;
}> = ({
  title,
  options,
  emptyText,
  emptyActionUrl,
  emptyActionLabel,
  busy,
  onToggleOption,
}) => {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? options.filter((o) => o.label.toLowerCase().includes(q)) : options;
  }, [options, query]);

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="gh-sidebar-edit-btn"
        disabled={busy}
        onClick={() => setOpen((prev) => !prev)}
        title={`${title}を編集`}
        aria-label={`${title}を編集`}
      >
        <IconPlus />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div
            className="codex-inline-popover gh-sidebar-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="codex-popover-section-label">{title}</div>
            <input
              type="text"
              className="codex-issue-search-input"
              placeholder="絞り込み..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (isImeComposingEvent(e)) return;
                if (e.key === "Escape") {
                  e.stopPropagation();
                  setOpen(false);
                }
              }}
            />
            <div className="codex-issue-list">
              {filtered.length === 0 ? (
                <div className="gh-sidebar-popover-empty">
                  <span>{emptyText}</span>
                  {emptyActionUrl && emptyActionLabel && (
                    <a
                      href={emptyActionUrl}
                      target="_blank"
                      rel="noopener noreferrer"
                      className="gh-sidebar-ext-link"
                    >
                      <IconExternalIde />
                      <span>{emptyActionLabel}</span>
                    </a>
                  )}
                </div>
              ) : (
                filtered.map((opt) => {
                  const hex = normalizeColorHex(opt.color);
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      className={`codex-popover-option ${opt.selected ? "active" : ""}`}
                      disabled={busy}
                      onClick={() => {
                        onToggleOption(opt);
                        setOpen(false);
                      }}
                    >
                      <span className="gh-sidebar-opt-label">
                        {hex && (
                          <span
                            className="gh-issue-label-dot"
                            style={{ backgroundColor: hex }}
                          />
                        )}
                        <span>{opt.label}</span>
                      </span>
                      {opt.selected && (
                        <span className="codex-check">
                          <IconCheck />
                        </span>
                      )}
                    </button>
                  );
                })
              )}
            </div>
          </div>
        </>
      )}
    </div>
  );
};

async function postGitHubAction(
  path: string,
  payload: Record<string, unknown>
): Promise<{ ok: boolean; error?: string | undefined }> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    const data = await readJsonRecord(res);
    return parseGitHubActionResponse(data);
  } catch {
    return { ok: false, error: "API の呼び出しに失敗しました" };
  }
}

interface SidebarUserChipSectionProps {
  title: string;
  emptyLabel: string;
  popoverEmptyText: string;
  logins: string[];
  options: SidebarOption[];
  busy: boolean;
  onToggleOption: (opt: SidebarOption) => void;
  onRemoveLogin: (login: string) => void;
  removeAriaSuffix: string;
}

const SidebarUserChipSection: React.FC<SidebarUserChipSectionProps> = (props) => (
  <div className="gh-sidebar-section">
    <div className="gh-sidebar-head">
      <span>{props.title}</span>
      <SidebarSearchPopover
        title={props.title}
        options={props.options}
        emptyText={props.popoverEmptyText}
        busy={props.busy}
        onToggleOption={props.onToggleOption}
      />
    </div>
    <div className="gh-sidebar-values">
      {props.logins.length === 0 ? (
        <span className="gh-sidebar-empty">{props.emptyLabel}</span>
      ) : (
        props.logins.map((login) => (
          <span key={login} className="gh-sidebar-chip">
            <span>@{login}</span>
            <button
              type="button"
              className="gh-sidebar-chip-rm"
              disabled={props.busy}
              onClick={() => props.onRemoveLogin(login)}
              aria-label={`${login} ${props.removeAriaSuffix}`}
            >
              <IconClose />
            </button>
          </span>
        ))
      )}
    </div>
  </div>
);

interface SidebarLabelsSectionProps {
  labels: GitHubIssueLabelDetail[];
  options: SidebarOption[];
  busy: boolean;
  onToggleLabel: (opt: SidebarOption) => void;
  onRemoveLabel: (name: string) => void;
}

const SidebarLabelsSection: React.FC<SidebarLabelsSectionProps> = (props) => (
  <div className="gh-sidebar-section">
    <div className="gh-sidebar-head">
      <span>ラベル</span>
      <SidebarSearchPopover
        title="ラベル"
        options={props.options}
        emptyText="ラベルがありません"
        busy={props.busy}
        onToggleOption={props.onToggleLabel}
      />
    </div>
    <div className="gh-sidebar-values">
      {props.labels.length === 0 ? (
        <span className="gh-sidebar-empty">なし</span>
      ) : (
        props.labels.map((lbl) => {
          const hex = normalizeColorHex(lbl.color);
          return (
            <span
              key={lbl.name}
              className="gh-issue-label-pill compact"
              style={hex ? { borderColor: hex } : undefined}
            >
              {hex && <span className="gh-issue-label-dot" style={{ backgroundColor: hex }} />}
              <span>{lbl.name}</span>
              <button
                type="button"
                className="gh-sidebar-chip-rm"
                disabled={props.busy}
                onClick={() => props.onRemoveLabel(lbl.name)}
                aria-label={`${lbl.name} を削除`}
              >
                <IconClose />
              </button>
            </span>
          );
        })
      )}
    </div>
  </div>
);

interface SidebarProjectsSectionProps {
  projectItems: GitHubProjectItemRef[];
  options: SidebarOption[];
  scopeMissing: boolean;
  createUrl: string;
  busy: boolean;
  onToggleProject: (opt: SidebarOption) => void;
  onRemoveProject: (projectNumber: number, itemId: string) => void;
}

const SidebarProjectsSection: React.FC<SidebarProjectsSectionProps> = (props) => (
  <div className="gh-sidebar-section">
    <div className="gh-sidebar-head">
      <span>Projects</span>
      <SidebarSearchPopover
        title="Projects"
        options={props.options}
        emptyText={
          props.scopeMissing
            ? "権限不足: gh auth refresh -s project を実行してください"
            : "Project がありません"
        }
        emptyActionUrl={props.scopeMissing ? undefined : props.createUrl}
        emptyActionLabel="GitHub で作成"
        busy={props.busy}
        onToggleOption={props.onToggleProject}
      />
    </div>
    <div className="gh-sidebar-values">
      {props.scopeMissing ? (
        <span className="gh-sidebar-empty">
          権限不足（<code>gh auth refresh -s project</code>）
        </span>
      ) : props.projectItems.length === 0 ? (
        <div className="gh-sidebar-empty-row">
          <span className="gh-sidebar-empty">なし</span>
          {props.createUrl && (
            <a
              href={props.createUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="gh-sidebar-ext-link"
            >
              <IconExternalIde />
              <span>作成</span>
            </a>
          )}
        </div>
      ) : (
        props.projectItems.map((p) => (
          <span key={`${p.projectNumber}-${p.itemId}`} className="gh-sidebar-chip">
            <span>{p.projectTitle || `Project #${p.projectNumber}`}</span>
            {p.itemId && (
              <button
                type="button"
                className="gh-sidebar-chip-rm"
                disabled={props.busy}
                onClick={() => props.onRemoveProject(p.projectNumber, p.itemId)}
                aria-label={`${p.projectTitle} から削除`}
              >
                <IconClose />
              </button>
            )}
          </span>
        ))
      )}
    </div>
  </div>
);

interface SidebarMilestoneSectionProps {
  milestone: GitHubMilestoneSummary | null | undefined;
  options: SidebarOption[];
  createUrl: string;
  busy: boolean;
  onToggleMilestone: (opt: SidebarOption) => void;
  onClearMilestone: () => void;
}

const SidebarMilestoneSection: React.FC<SidebarMilestoneSectionProps> = (props) => (
  <div className="gh-sidebar-section">
    <div className="gh-sidebar-head">
      <span>マイルストーン</span>
      <SidebarSearchPopover
        title="マイルストーン"
        options={props.options}
        emptyText="マイルストーンがありません"
        emptyActionUrl={props.createUrl}
        emptyActionLabel="GitHub で作成"
        busy={props.busy}
        onToggleOption={props.onToggleMilestone}
      />
    </div>
    <div className="gh-sidebar-values">
      {!props.milestone ? (
        <div className="gh-sidebar-empty-row">
          <span className="gh-sidebar-empty">なし</span>
          {props.createUrl && (
            <a
              href={props.createUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="gh-sidebar-ext-link"
            >
              <IconExternalIde />
              <span>作成</span>
            </a>
          )}
        </div>
      ) : (
        <span className="gh-sidebar-chip">
          <span>{props.milestone.title}</span>
          <button
            type="button"
            className="gh-sidebar-chip-rm"
            disabled={props.busy}
            onClick={props.onClearMilestone}
            aria-label="マイルストーンを解除"
          >
            <IconClose />
          </button>
        </span>
      )}
    </div>
  </div>
);

function buildCreateUrls(metadata: GitHubMetadataPayload | null, itemUrl: string) {
  const repoBaseUrl = deriveRepoBaseUrl(itemUrl);
  const projectsCreateUrl = metadata?.owner
    ? `https://github.com/users/${metadata.owner}/projects`
    : repoBaseUrl
      ? `${repoBaseUrl}/projects`
      : "";
  const milestonesCreateUrl = repoBaseUrl ? `${repoBaseUrl}/milestones/new` : "";
  return { projectsCreateUrl, milestonesCreateUrl };
}

function buildSidebarOptions(
  props: GitHubDetailSidebarProps,
  reviewerCandidates: string[]
) {
  const { metadata } = props;
  const projectItems = props.projectItems ?? [];
  const reviewRequests = props.reviewRequests ?? [];
  return {
    reviewerOptions: reviewerCandidates.map((login) => ({
      id: login,
      label: `@${login}`,
      selected: reviewRequests.includes(login),
    })),
    assigneeOptions: (metadata?.assignees ?? []).map((login) => ({
      id: login,
      label: `@${login}`,
      selected: props.assignees.includes(login),
    })),
    labelOptions: (metadata?.labels ?? []).map((l) => ({
      id: l.name,
      label: l.name,
      color: l.color,
      selected: props.labels.some((cur) => cur.name === l.name),
    })),
    projectOptions: (metadata?.projects ?? []).map((p) => ({
      id: String(p.number),
      label: p.title,
      selected: projectItems.some((cur) => cur.projectNumber === p.number),
    })),
    milestoneOptions: (metadata?.milestones ?? []).map((m) => ({
      id: m.title,
      label: m.title,
      selected: props.milestone?.title === m.title,
    })),
  };
}

export const GitHubDetailSidebar: React.FC<GitHubDetailSidebarProps> = (props) => {
  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const { metadata } = props;
  const editPath = props.kind === "pr" ? "/api/github/pr/edit" : "/api/github/issue/edit";
  const projectItems = props.projectItems ?? [];
  const reviewRequests = props.reviewRequests ?? [];

  const runEdit = async (patch: Record<string, unknown>) => {
    setBusy(true);
    setErrorMsg(null);
    const res = await postGitHubAction(editPath, {
      number: props.number,
      repo_path: props.repoPath,
      ...(props.prAuthor ? { prAuthor: props.prAuthor } : {}),
      ...patch,
    });
    setBusy(false);
    if (!res.ok) {
      setErrorMsg(res.error || "更新に失敗しました");
      return;
    }
    await props.onRefreshDetail();
  };

  const runProjectAction = async (
    action: "add" | "remove",
    projectNumber: number,
    itemId?: string
  ) => {
    setBusy(true);
    setErrorMsg(null);
    const res = await postGitHubAction("/api/github/project-item", {
      action,
      projectNumber,
      owner: metadata?.owner ?? "",
      url: props.itemUrl,
      ...(itemId ? { itemId } : {}),
      repo_path: props.repoPath,
    });
    setBusy(false);
    if (!res.ok) {
      setErrorMsg(res.error || "Project の更新に失敗しました");
      return;
    }
    await props.onRefreshDetail();
  };

  const reviewerCandidates = useMemo(
    () =>
      filterReviewerCandidates(
        metadata?.assignees ?? [],
        props.prAuthor,
        metadata?.viewerLogin
      ),
    [metadata?.assignees, props.prAuthor, metadata?.viewerLogin]
  );

  const options = buildSidebarOptions(props, reviewerCandidates);
  const { projectsCreateUrl, milestonesCreateUrl } = buildCreateUrls(metadata, props.itemUrl);

  return (
    <aside className="gh-detail-sidebar" aria-label="GitHub メタデータ操作">
      {errorMsg && (
        <div className="gh-sidebar-error" role="alert">
          {errorMsg}
        </div>
      )}

      {props.kind === "pr" && (
        <SidebarUserChipSection
          title="レビュアー"
          emptyLabel="なし"
          popoverEmptyText="依頼可能なレビュアー候補がいません"
          logins={reviewRequests}
          options={options.reviewerOptions}
          busy={busy}
          onToggleOption={(opt) =>
            void runEdit(
              opt.selected ? { removeReviewers: [opt.id] } : { addReviewers: [opt.id] }
            )
          }
          onRemoveLogin={(login) => void runEdit({ removeReviewers: [login] })}
          removeAriaSuffix="のレビュー依頼を解除"
        />
      )}

      <SidebarUserChipSection
        title="担当者"
        emptyLabel="未割り当て"
        popoverEmptyText="候補がありません"
        logins={props.assignees}
        options={options.assigneeOptions}
        busy={busy}
        onToggleOption={(opt) =>
          void runEdit(
            opt.selected ? { removeAssignees: [opt.id] } : { addAssignees: [opt.id] }
          )
        }
        onRemoveLogin={(login) => void runEdit({ removeAssignees: [login] })}
        removeAriaSuffix="の担当を解除"
      />

      <SidebarLabelsSection
        labels={props.labels}
        options={options.labelOptions}
        busy={busy}
        onToggleLabel={(opt) =>
          void runEdit(opt.selected ? { removeLabels: [opt.id] } : { addLabels: [opt.id] })
        }
        onRemoveLabel={(name) => void runEdit({ removeLabels: [name] })}
      />

      <SidebarProjectsSection
        projectItems={projectItems}
        options={options.projectOptions}
        scopeMissing={Boolean(metadata?.projectsScopeMissing)}
        createUrl={projectsCreateUrl}
        busy={busy}
        onToggleProject={(opt) => {
          const projNum = Number(opt.id);
          const existing = projectItems.find((p) => p.projectNumber === projNum);
          if (opt.selected && existing?.itemId) {
            void runProjectAction("remove", projNum, existing.itemId);
          } else {
            void runProjectAction("add", projNum);
          }
        }}
        onRemoveProject={(projectNumber, itemId) =>
          void runProjectAction("remove", projectNumber, itemId)
        }
      />

      <SidebarMilestoneSection
        milestone={props.milestone}
        options={options.milestoneOptions}
        createUrl={milestonesCreateUrl}
        busy={busy}
        onToggleMilestone={(opt) =>
          void runEdit(opt.selected ? { clearMilestone: true } : { milestone: opt.id })
        }
        onClearMilestone={() => void runEdit({ clearMilestone: true })}
      />
    </aside>
  );
};
