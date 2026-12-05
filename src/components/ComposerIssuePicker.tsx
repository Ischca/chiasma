import React, { useCallback, useEffect, useMemo, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { parseGitHubIssuesResponse } from "../lib/githubIssues";
import { isImeComposingEvent } from "../lib/ime";
import { readJsonRecord } from "../lib/workspaceGuards";
import type {
  CenterMode,
  ComposerMenuKind,
  EpicSubItem,
  LinkedGitHubIssue,
  QuickStandaloneSession,
} from "../types/kanban";
import type { DraftSessionConfigState } from "./ComposerEnvironmentStrip";
import { IconCheck, IconChevronDown, IconCopy, IconIssue, IconRefresh } from "./Icons";

export interface ComposerIssuePickerProps {
  centerMode: CenterMode;
  activeQuickSession: QuickStandaloneSession | null | undefined;
  focusedSubItem: EpicSubItem | null | undefined;
  repoPath: string;
  draftSessionConfig: DraftSessionConfigState;
  setDraftSessionConfig: React.Dispatch<React.SetStateAction<DraftSessionConfigState>>;
  composerMenuOpen: ComposerMenuKind;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
  promptInput: string;
  setPromptInput: React.Dispatch<React.SetStateAction<string>>;
}

interface ActiveLinkedIssueMeta {
  number: number;
  code: string;
  title: string;
  body: string;
  url: string;
  labels: string[];
}

function resolveExistingSessionIssue(
  centerMode: CenterMode,
  activeQuickSession: QuickStandaloneSession | null | undefined,
  focusedSubItem: EpicSubItem | null | undefined
): ActiveLinkedIssueMeta | null {
  const source = activeQuickSession ?? (centerMode === "focus_card" ? focusedSubItem : null);
  if (!source || !source.issueNumber || source.issueNumber <= 0) return null;
  return {
    number: source.issueNumber,
    // prOrIssueCode は Epic の子セッションでは PR 番号などの別物になり得る。表示は主の Issue 番号に揃える
    code: `#${source.issueNumber}`,
    title: source.title,
    body: source.issueBody || "",
    url: source.issueUrl || "",
    labels: source.issueLabels ?? [],
  };
}

function formatIssueTriggerLabel(issue: LinkedGitHubIssue | null | undefined): string {
  if (!issue) return "Issue";
  const maxTitle = 18;
  const shortTitle =
    issue.title.length > maxTitle ? `${issue.title.slice(0, maxTitle - 1)}…` : issue.title;
  return `${issue.code} ${shortTitle}`;
}

const ExistingIssueChipPopover: React.FC<{
  issue: ActiveLinkedIssueMeta;
  isOpen: boolean;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
}> = ({ issue, isOpen, setComposerMenuOpen }) => (
  <div className="codex-inline-popover-anchor">
    <button
      type="button"
      className="codex-strip-trigger codex-issue-trigger-active"
      onClick={() => setComposerMenuOpen((prev) => (prev === "issue" ? null : "issue"))}
      title={issue.title}
    >
      <IconIssue />
      <span>{issue.code}</span>
      <IconChevronDown />
    </button>

    {isOpen && (
      <>
        <div className="popover-click-backdrop" onClick={() => setComposerMenuOpen(null)} />
        <div
          className="codex-inline-popover codex-issue-popover"
          onClick={(e) => e.stopPropagation()}
        >
          <div className="codex-popover-section-label">
            連携中の GitHub Issue ({issue.code})
          </div>
          <div className="codex-issue-detail-title">{issue.title}</div>
          {issue.labels.length > 0 && (
            <div className="codex-issue-label-row">
              {issue.labels.slice(0, 4).map((lbl) => (
                <span key={lbl} className="codex-issue-label-pill">
                  {lbl}
                </span>
              ))}
            </div>
          )}
          <div className="codex-issue-detail-body">{issue.body.trim() || "（本文なし）"}</div>
          <div className="codex-issue-detail-actions">
            <button
              type="button"
              className="codex-popover-option"
              onClick={() => {
                void navigator.clipboard.writeText(issue.code);
                setComposerMenuOpen(null);
              }}
            >
              <span>{issue.code} をコピー</span>
              <span className="codex-check">
                <IconCopy />
              </span>
            </button>
            {issue.url && (
              <a
                className="codex-popover-option codex-issue-external-link"
                href={issue.url}
                target="_blank"
                rel="noopener noreferrer"
                onClick={() => setComposerMenuOpen(null)}
              >
                <span>GitHub で開く</span>
              </a>
            )}
          </div>
        </div>
      </>
    )}
  </div>
);

const IssueListContent: React.FC<{
  loading: boolean;
  ghAvailable: boolean;
  error: string | null;
  issues: LinkedGitHubIssue[];
  linkedIssueNumber: number | undefined;
  linkedIssueNumbers?: readonly number[] | undefined;
  onSelect: (iss: LinkedGitHubIssue) => void;
}> = ({ loading, ghAvailable, error, issues, linkedIssueNumber, linkedIssueNumbers, onSelect }) => {
  if (loading && issues.length === 0) {
    return <div className="codex-issue-empty">読み込み中...</div>;
  }
  if (error) {
    return <div className="codex-issue-empty">{error}</div>;
  }
  if (!ghAvailable) {
    return <div className="codex-issue-empty">gh CLI が利用できないか未認証です</div>;
  }
  if (issues.length === 0) {
    return <div className="codex-issue-empty">該当する Open Issue はありません</div>;
  }
  return (
    <>
      {issues.map((iss) => {
        const isActive =
          linkedIssueNumber === iss.number || Boolean(linkedIssueNumbers?.includes(iss.number));
        return (
          <button
            key={iss.number}
            type="button"
            className={`codex-popover-option codex-issue-option ${isActive ? "active" : ""}`}
            onClick={() => onSelect(iss)}
          >
            <span className="codex-issue-option-main">
              <span className="codex-issue-code-badge">{iss.code}</span>
              <span className="codex-issue-option-title">{iss.title}</span>
            </span>
            {isActive && (
              <span className="codex-check">
                <IconCheck />
              </span>
            )}
          </button>
        );
      })}
    </>
  );
};

const IssuePickerPopoverContent: React.FC<{
  repoPath: string;
  isOpen: boolean;
  onClose: () => void;
  linkedIssueNumber?: number | undefined;
  linkedIssueNumbers?: readonly number[] | undefined;
  onSelectIssue: (iss: LinkedGitHubIssue) => void;
  onClearIssue?: (() => void) | undefined;
  popoverClassName?: string | undefined;
}> = (props) => {
  const [issues, setIssues] = useState<LinkedGitHubIssue[]>([]);
  const [ghAvailable, setGhAvailable] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");

  const fetchIssues = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const endpoint = `${BRIDGE_BASE_URL}/api/github/issues`;
      const url = props.repoPath
        ? `${endpoint}?repo_path=${encodeURIComponent(props.repoPath)}`
        : endpoint;
      const res = await apiFetch(url);
      const data = await readJsonRecord(res);
      const parsed = parseGitHubIssuesResponse(data);
      setGhAvailable(parsed.ghAvailable);
      if (parsed.error) {
        setError(parsed.error);
        setIssues([]);
        return;
      }
      setIssues(parsed.issues);
    } catch {
      setGhAvailable(false);
    } finally {
      setLoading(false);
    }
  }, [props.repoPath]);

  useEffect(() => {
    if (props.isOpen) void fetchIssues();
  }, [props.isOpen, fetchIssues]);

  const filteredIssues = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return issues;
    return issues.filter(
      (iss) =>
        iss.code.toLowerCase().includes(q) ||
        String(iss.number).includes(q) ||
        iss.title.toLowerCase().includes(q)
    );
  }, [issues, query]);

  if (!props.isOpen) return null;

  return (
    <>
      <div className="popover-click-backdrop" onClick={props.onClose} />
      <div
        className={props.popoverClassName ?? "codex-inline-popover codex-issue-popover"}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="codex-issue-search-row">
          <input
            type="text"
            className="codex-issue-search-input"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="番号・タイトルで絞り込み"
            autoFocus
            onKeyDown={(e) => {
              if (isImeComposingEvent(e)) return;
              if (e.key === "Escape") {
                e.preventDefault();
                props.onClose();
              } else if (e.key === "Enter" && filteredIssues[0]) {
                e.preventDefault();
                props.onSelectIssue(filteredIssues[0]);
              }
            }}
          />
          <button
            type="button"
            className="codex-issue-refresh-btn"
            onClick={() => void fetchIssues()}
            disabled={loading}
            title="Issue 一覧を再取得"
          >
            <IconRefresh />
          </button>
        </div>

        {props.onClearIssue && (
          <button
            type="button"
            className="codex-popover-option"
            onClick={props.onClearIssue}
          >
            <span>連携を解除（指定なし）</span>
          </button>
        )}

        <div className="codex-issue-list">
          <IssueListContent
            loading={loading}
            ghAvailable={ghAvailable}
            error={error}
            issues={filteredIssues}
            linkedIssueNumber={props.linkedIssueNumber}
            linkedIssueNumbers={props.linkedIssueNumbers}
            onSelect={props.onSelectIssue}
          />
        </div>
      </div>
    </>
  );
};

export const StandaloneIssuePickerPopover: React.FC<{
  repoPath: string;
  isOpen: boolean;
  onToggle: () => void;
  onClose: () => void;
  onSelectIssue: (iss: LinkedGitHubIssue) => void;
  linkedIssueNumber?: number | undefined;
  linkedIssueNumbers?: readonly number[] | undefined;
  onClearIssue?: (() => void) | undefined;
  label?: string | undefined;
  title?: string | undefined;
  buttonClassName?: string | undefined;
  popoverClassName?: string | undefined;
}> = (props) => (
  <div className="codex-inline-popover-anchor">
    <button
      type="button"
      className={props.buttonClassName ?? "lane-add-btn"}
      title={props.title ?? "Issueを追加"}
      aria-label={props.title ?? "Issueを追加"}
      onClick={(e) => {
        e.stopPropagation();
        props.onToggle();
      }}
    >
      <IconIssue />
      {props.label && <span>{props.label}</span>}
    </button>
    <IssuePickerPopoverContent
      repoPath={props.repoPath}
      isOpen={props.isOpen}
      onClose={props.onClose}
      linkedIssueNumber={props.linkedIssueNumber}
      linkedIssueNumbers={props.linkedIssueNumbers}
      onSelectIssue={(iss) => {
        props.onSelectIssue(iss);
        props.onClose();
      }}
      onClearIssue={
        props.onClearIssue
          ? () => {
              props.onClearIssue?.();
              props.onClose();
            }
          : undefined
      }
      popoverClassName={props.popoverClassName}
    />
  </div>
);

const NewSessionIssuePickerPopover: React.FC<{
  repoPath: string;
  isOpen: boolean;
  draftSessionConfig: DraftSessionConfigState;
  setDraftSessionConfig: React.Dispatch<React.SetStateAction<DraftSessionConfigState>>;
  setComposerMenuOpen: React.Dispatch<React.SetStateAction<ComposerMenuKind>>;
  promptInput: string;
  setPromptInput: React.Dispatch<React.SetStateAction<string>>;
}> = (props) => {
  const selectIssue = (iss: LinkedGitHubIssue) => {
    props.setDraftSessionConfig((prev) => ({
      ...prev,
      linkedIssue: iss,
      worktreeMode: "isolated_worktree",
    }));
    props.setComposerMenuOpen(null);
    if (!props.promptInput.trim()) {
      props.setPromptInput(`#${iss.number} の要件を実装して検証してください`);
    }
  };

  const linkedIssue = props.draftSessionConfig.linkedIssue;

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className={`codex-strip-trigger ${linkedIssue ? "codex-issue-trigger-active" : ""}`}
        onClick={() =>
          props.setComposerMenuOpen((prev) => (prev === "issue" ? null : "issue"))
        }
        title={linkedIssue ? `${linkedIssue.code}: ${linkedIssue.title}` : "GitHub Issue を連携"}
      >
        <IconIssue />
        <span>{formatIssueTriggerLabel(linkedIssue)}</span>
        <IconChevronDown />
      </button>

      <IssuePickerPopoverContent
        repoPath={props.repoPath}
        isOpen={props.isOpen}
        onClose={() => props.setComposerMenuOpen(null)}
        linkedIssueNumber={linkedIssue?.number}
        onSelectIssue={selectIssue}
        onClearIssue={
          linkedIssue
            ? () => {
                props.setDraftSessionConfig((prev) => ({ ...prev, linkedIssue: null }));
                props.setComposerMenuOpen(null);
              }
            : undefined
        }
      />
    </div>
  );
};

export const ComposerIssuePicker = React.memo<ComposerIssuePickerProps>((props) => {
  const isNewSession = props.centerMode === "new_session" && !props.activeQuickSession;
  const existingIssue = useMemo(
    () =>
      resolveExistingSessionIssue(
        props.centerMode,
        props.activeQuickSession,
        props.focusedSubItem
      ),
    [props.centerMode, props.activeQuickSession, props.focusedSubItem]
  );

  if (isNewSession) {
    return (
      <NewSessionIssuePickerPopover
        repoPath={props.repoPath}
        isOpen={props.composerMenuOpen === "issue"}
        draftSessionConfig={props.draftSessionConfig}
        setDraftSessionConfig={props.setDraftSessionConfig}
        setComposerMenuOpen={props.setComposerMenuOpen}
        promptInput={props.promptInput}
        setPromptInput={props.setPromptInput}
      />
    );
  }
  if (!existingIssue) return null;
  return (
    <ExistingIssueChipPopover
      issue={existingIssue}
      isOpen={props.composerMenuOpen === "issue"}
      setComposerMenuOpen={props.setComposerMenuOpen}
    />
  );
});
