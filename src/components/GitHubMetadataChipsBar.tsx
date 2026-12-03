import React, { useMemo, useState } from "react";
import { postGitHubAction } from "../lib/githubActions";
import { filterReviewerCandidates } from "../lib/githubPullRequests";
import { isImeComposingEvent } from "../lib/ime";
import type {
  GitHubIssueLabelDetail,
  GitHubMetadataPayload,
  GitHubMilestoneSummary,
  GitHubProjectItemRef,
} from "../types/kanban";
import { IconCheck, IconChevronDown, IconExternalIde } from "./Icons";

export interface GitHubMetadataChipsBarProps {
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
  onError?: ((msg: string | null) => void) | undefined;
}

interface ChipOption {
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

const MetadataChipPopover: React.FC<{
  chipLabel: string;
  summaryNode: React.ReactNode;
  hasValue: boolean;
  popoverTitle: string;
  options: ChipOption[];
  emptyText: string;
  emptyActionUrl?: string | undefined;
  emptyActionLabel?: string | undefined;
  busy: boolean;
  onToggleOption: (option: ChipOption) => void;
}> = ({
  chipLabel,
  summaryNode,
  hasValue,
  popoverTitle,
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
        className={`gh-meta-chip-btn ${hasValue ? "has-value" : ""}`}
        disabled={busy}
        onClick={() => setOpen((prev) => !prev)}
        aria-label={`${chipLabel}を編集`}
      >
        <span className="gh-meta-chip-key">{chipLabel}:</span>
        <span className="gh-meta-chip-val">{summaryNode}</span>
        <IconChevronDown />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div
            className="codex-inline-popover drop-down align-left gh-chip-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="codex-popover-section-label">{popoverTitle}</div>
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

function buildChipOptions(props: GitHubMetadataChipsBarProps, reviewerCandidates: string[]) {
  const { metadata } = props;
  const projectItems = props.projectItems ?? [];
  const reviewRequests = props.reviewRequests ?? [];
  return {
    labelOptions: (metadata?.labels ?? []).map((l) => ({
      id: l.name,
      label: l.name,
      color: l.color,
      selected: props.labels.some((cur) => cur.name === l.name),
    })),
    assigneeOptions: (metadata?.assignees ?? []).map((login) => ({
      id: login,
      label: `@${login}`,
      selected: props.assignees.includes(login),
    })),
    milestoneOptions: (metadata?.milestones ?? []).map((m) => ({
      id: m.title,
      label: m.title,
      selected: props.milestone?.title === m.title,
    })),
    projectOptions: (metadata?.projects ?? []).map((p) => ({
      id: String(p.number),
      label: p.title,
      selected: projectItems.some((cur) => cur.projectNumber === p.number),
    })),
    reviewerOptions: reviewerCandidates.map((login) => ({
      id: login,
      label: `@${login}`,
      selected: reviewRequests.includes(login),
    })),
  };
}

function formatUsersSummary(logins: string[], emptyText: string): string {
  if (logins.length === 0) return emptyText;
  if (logins.length <= 2) return logins.map((l) => `@${l}`).join(", ");
  return `@${logins[0]} +${logins.length - 1}`;
}

function formatProjectSummary(
  scopeMissing: boolean,
  projectItems: GitHubProjectItemRef[]
): string {
  if (scopeMissing) return "権限不足";
  if (projectItems.length === 0) return "なし";
  return projectItems.map((p) => p.projectTitle || `#${p.projectNumber}`).join(", ");
}

function renderLabelSummary(labels: GitHubIssueLabelDetail[]): React.ReactNode {
  if (labels.length === 0) return "なし";
  return (
    <span className="gh-meta-chip-labels">
      {labels.slice(0, 3).map((lbl) => {
        const hex = normalizeColorHex(lbl.color);
        return (
          <span key={lbl.name} className="gh-meta-chip-label-item">
            {hex && <span className="gh-issue-label-dot" style={{ backgroundColor: hex }} />}
            <span>{lbl.name}</span>
          </span>
        );
      })}
      {labels.length > 3 && <span>+{labels.length - 3}</span>}
    </span>
  );
}

export const GitHubMetadataChipsBar: React.FC<GitHubMetadataChipsBarProps> = (props) => {
  const [busy, setBusy] = useState(false);
  const { metadata } = props;
  const editPath = props.kind === "pr" ? "/api/github/pr/edit" : "/api/github/issue/edit";
  const projectItems = props.projectItems ?? [];
  const reviewRequests = props.reviewRequests ?? [];

  const runEdit = async (patch: Record<string, unknown>) => {
    setBusy(true);
    props.onError?.(null);
    const res = await postGitHubAction(editPath, {
      number: props.number,
      repo_path: props.repoPath,
      ...(props.prAuthor ? { prAuthor: props.prAuthor } : {}),
      ...patch,
    });
    setBusy(false);
    if (!res.ok) {
      props.onError?.(res.error || "更新に失敗しました");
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
    props.onError?.(null);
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
      props.onError?.(res.error || "Project の更新に失敗しました");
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

  const opts = buildChipOptions(props, reviewerCandidates);
  const { projectsCreateUrl, milestonesCreateUrl } = buildCreateUrls(metadata, props.itemUrl);
  const scopeMissing = Boolean(metadata?.projectsScopeMissing);

  return (
    <div className="gh-meta-chips-bar" aria-label="メタデータ設定">
      <MetadataChipPopover
        chipLabel="ラベル"
        summaryNode={renderLabelSummary(props.labels)}
        hasValue={props.labels.length > 0}
        popoverTitle="ラベル"
        options={opts.labelOptions}
        emptyText="ラベルがありません"
        busy={busy}
        onToggleOption={(opt) =>
          void runEdit(opt.selected ? { removeLabels: [opt.id] } : { addLabels: [opt.id] })
        }
      />

      <MetadataChipPopover
        chipLabel="担当者"
        summaryNode={formatUsersSummary(props.assignees, "未割り当て")}
        hasValue={props.assignees.length > 0}
        popoverTitle="担当者"
        options={opts.assigneeOptions}
        emptyText="候補がありません"
        busy={busy}
        onToggleOption={(opt) =>
          void runEdit(
            opt.selected ? { removeAssignees: [opt.id] } : { addAssignees: [opt.id] }
          )
        }
      />

      {props.kind === "pr" && (
        <MetadataChipPopover
          chipLabel="レビュアー"
          summaryNode={formatUsersSummary(reviewRequests, "なし")}
          hasValue={reviewRequests.length > 0}
          popoverTitle="レビュアー"
          options={opts.reviewerOptions}
          emptyText="依頼可能なレビュアー候補がいません"
          busy={busy}
          onToggleOption={(opt) =>
            void runEdit(
              opt.selected ? { removeReviewers: [opt.id] } : { addReviewers: [opt.id] }
            )
          }
        />
      )}

      <MetadataChipPopover
        chipLabel="マイルストーン"
        summaryNode={props.milestone ? props.milestone.title : "なし"}
        hasValue={Boolean(props.milestone)}
        popoverTitle="マイルストーン"
        options={opts.milestoneOptions}
        emptyText="マイルストーンがありません"
        emptyActionUrl={milestonesCreateUrl}
        emptyActionLabel="GitHub で作成"
        busy={busy}
        onToggleOption={(opt) =>
          void runEdit(opt.selected ? { clearMilestone: true } : { milestone: opt.id })
        }
      />

      <MetadataChipPopover
        chipLabel="Projects"
        summaryNode={formatProjectSummary(scopeMissing, projectItems)}
        hasValue={projectItems.length > 0}
        popoverTitle="Projects"
        options={opts.projectOptions}
        emptyText={
          scopeMissing
            ? "権限不足: gh auth refresh -s project を実行してください"
            : "Project がありません"
        }
        emptyActionUrl={scopeMissing ? undefined : projectsCreateUrl}
        emptyActionLabel="GitHub で作成"
        busy={busy}
        onToggleOption={(opt) => {
          const projNum = Number(opt.id);
          const existing = projectItems.find((p) => p.projectNumber === projNum);
          if (opt.selected && existing?.itemId) {
            void runProjectAction("remove", projNum, existing.itemId);
          } else {
            void runProjectAction("add", projNum);
          }
        }}
      />
    </div>
  );
};
