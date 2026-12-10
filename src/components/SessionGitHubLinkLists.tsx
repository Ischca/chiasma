import React, { useEffect, useMemo, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  formatClosedIssueStateLabel,
  parseGitHubIssueDetailResponse,
} from "../lib/githubIssues";
import {
  parseGitHubPrDetailResponse,
  parseGitHubPrListResponse,
} from "../lib/githubPullRequests";
import { isImeComposingEvent } from "../lib/ime";
import {
  formatLinkSourceLabel,
  issueTone,
  orderLinkedIssues,
  orderLinkedPrs,
} from "../lib/sessionLinkDisplay";
import { pickPrimaryIssue } from "../lib/sessionLinks";
import { readJsonRecord } from "../lib/workspaceGuards";
import type {
  GitHubIssueDetail,
  GitHubPrCheck,
  GitHubPrDetail,
  GitHubPrSummaryItem,
  LinkedGitHubIssue,
  LinkedIssueInfo,
  LinkedPrInfo,
} from "../types/kanban";
import { StandaloneIssuePickerPopover } from "./ComposerIssuePicker";
import { PrAutopilotControl, type PrAutopilotControlProps } from "./PrAutopilotControl";
import {
  IconBranch,
  IconCheck,
  IconChevronDown,
  IconExternalIde,
  IconIssue,
  IconRefresh,
} from "./Icons";

type GitHubJsonData = Parameters<typeof parseGitHubIssueDetailResponse>[0];

/** セッションの PR 自動対応。監視の対象になる PR のカードにだけ出す。 */
export interface SessionPrAutopilotProps extends PrAutopilotControlProps {
  prNumber: number;
}

export type SessionPrLinkInput = Pick<
  GitHubPrDetail,
  "number" | "url" | "state" | "isDraft" | "reviewDecision"
>;

const PASSED_CHECK_CONCLUSIONS = new Set(["SUCCESS", "NEUTRAL", "SKIPPED"]);
const FAILED_CHECK_CONCLUSIONS = new Set(["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED"]);

export function summarizePrChecks(checks: GitHubPrCheck[]): string {
  if (checks.length === 0) return "チェックなし";
  let passed = 0;
  let failed = 0;
  let pending = 0;
  for (const c of checks) {
    const conc = (c.conclusion || c.status || "").toUpperCase();
    if (PASSED_CHECK_CONCLUSIONS.has(conc)) passed++;
    else if (FAILED_CHECK_CONCLUSIONS.has(conc)) failed++;
    else pending++;
  }
  const parts: string[] = [];
  if (passed > 0) parts.push(`成功 ${passed}`);
  if (failed > 0) parts.push(`失敗 ${failed}`);
  if (pending > 0) parts.push(`実行中 ${pending}`);
  return parts.join(" · ") || `${checks.length}件`;
}

export function formatPrBadge(pr: { state: string; isDraft?: boolean | undefined }): {
  label: string;
  cls: string;
} {
  if (pr.isDraft) return { label: "Draft", cls: "draft" };
  const up = pr.state.toUpperCase();
  if (up === "MERGED") return { label: "Merged", cls: "merged" };
  if (up === "CLOSED") return { label: "Closed", cls: "closed" };
  return { label: "Open", cls: "open" };
}

export const SessionPrPickerPopover: React.FC<{
  repoPath: string;
  worktreeBranch: string;
  linkedPrNumbers?: readonly number[] | undefined;
  label: string;
  onSelectPr: (
    pr: Pick<GitHubPrDetail, "number" | "url" | "state" | "isDraft" | "reviewDecision">
  ) => void;
}> = ({ repoPath, worktreeBranch, linkedPrNumbers, label, onSelectPr }) => {
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [prs, setPrs] = useState<GitHubPrSummaryItem[]>([]);
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);

  const loadPrs = async () => {
    setLoading(true);
    setError(null);
    try {
      const qs = new URLSearchParams();
      if (repoPath) qs.set("repo_path", repoPath);
      qs.set("state", "all");
      qs.set("limit", "30");
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/github/prs?${qs.toString()}`);
      const data = await readJsonRecord(res);
      const parsed = parseGitHubPrListResponse(data);
      if (!parsed.ghAvailable) {
        setError("gh CLI が利用できません");
        setPrs([]);
      } else {
        setPrs(parsed.prs);
      }
    } catch {
      setError("PR一覧の取得に失敗しました");
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    if (!open) return;
    void loadPrs();
  }, [open, repoPath]);

  const sortedPrs = useMemo(() => {
    const q = query.trim().toLowerCase();
    const filtered = q
      ? prs.filter(
          (p) =>
            p.title.toLowerCase().includes(q) ||
            `#${p.number}`.includes(q) ||
            p.headRefName.toLowerCase().includes(q)
        )
      : prs;
    return [...filtered].sort((a, b) => {
      const aMatch = Boolean(worktreeBranch && a.headRefName === worktreeBranch);
      const bMatch = Boolean(worktreeBranch && b.headRefName === worktreeBranch);
      return Number(bMatch) - Number(aMatch);
    });
  }, [prs, query, worktreeBranch]);

  return (
    <div className="codex-inline-popover-anchor">
      <button
        type="button"
        className="session-gh-menu-btn"
        onClick={() => setOpen((prev) => !prev)}
      >
        <IconBranch />
        <span>{label}</span>
        <IconChevronDown />
      </button>
      {open && (
        <>
          <div className="popover-click-backdrop" onClick={() => setOpen(false)} />
          <div
            className="codex-inline-popover session-gh-pr-popover"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="codex-issue-search-row">
              <input
                type="text"
                className="codex-issue-search-input"
                placeholder="PR番号・タイトルで検索"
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
              <button
                type="button"
                className="codex-issue-refresh-btn"
                title="PR一覧を再取得"
                onClick={() => void loadPrs()}
              >
                <IconRefresh />
              </button>
            </div>
            <div className="codex-issue-list">
              {loading ? (
                <div className="codex-issue-empty">読み込み中...</div>
              ) : error ? (
                <div className="codex-issue-empty">{error}</div>
              ) : sortedPrs.length === 0 ? (
                <div className="codex-issue-empty">該当する PR はありません</div>
              ) : (
                sortedPrs.map((p) => {
                  const branchMatches = Boolean(
                    worktreeBranch && p.headRefName === worktreeBranch
                  );
                  const isCurrent = Boolean(linkedPrNumbers?.includes(p.number));
                  return (
                    <button
                      key={p.number}
                      type="button"
                      className={`codex-popover-option ${isCurrent ? "active" : ""}`}
                      onClick={() => {
                        onSelectPr(p);
                        setOpen(false);
                      }}
                    >
                      <span className="session-gh-pr-option-text">
                        {branchMatches ? "★ " : ""}#{p.number} {p.title}
                      </span>
                      {isCurrent && (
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


function useGitHubDetail<T>(
  repoPath: string,
  endpoint: "issue" | "pr",
  number: number,
  parse: (data: GitHubJsonData) => T | null,
  refreshKey: string
): T | null {
  const [detail, setDetail] = useState<T | null>(null);
  useEffect(() => {
    let cancelled = false;
    const qs = new URLSearchParams();
    if (repoPath) qs.set("repo_path", repoPath);
    qs.set("number", String(number));
    void apiFetch(
      `${BRIDGE_BASE_URL}${endpoint === "issue" ? "/api/github/issue" : "/api/github/pr"}?${qs.toString()}`
    )
      .then((res) => readJsonRecord(res))
      .then((data) => {
        if (!cancelled) setDetail(parse(data));
      })
      .catch(() => {
        if (!cancelled) setDetail(null);
      });
    return () => {
      cancelled = true;
    };
  }, [repoPath, endpoint, number, refreshKey]);
  return detail;
}

const parseIssueDetail = (data: GitHubJsonData): GitHubIssueDetail | null =>
  parseGitHubIssueDetailResponse(data).issue;
const parsePrDetail = (data: GitHubJsonData): GitHubPrDetail | null =>
  parseGitHubPrDetailResponse(data).pr;

const LinkRowActions: React.FC<{
  viewLabel: string;
  url: string;
  onOpenInView: () => void;
  onUnlink: () => void;
}> = ({ viewLabel, url, onOpenInView, onUnlink }) => (
  <div className="session-gh-menu-actions">
    <button type="button" className="session-gh-menu-btn" onClick={onOpenInView}>
      {viewLabel}
    </button>
    {url && (
      <a href={url} target="_blank" rel="noopener noreferrer" className="session-gh-menu-btn">
        <IconExternalIde />
        <span>GitHubで開く</span>
      </a>
    )}
    <button type="button" className="session-gh-menu-btn danger" onClick={onUnlink}>
      外す
    </button>
  </div>
);

function formatAssigneeText(detail: GitHubIssueDetail | null): string {
  if (!detail) return "詳細を取得中...";
  return detail.assignees.length > 0
    ? `担当: @${detail.assignees.join(", @")}`
    : "担当: 未割り当て";
}

function resolveIssueLabelNames(detail: GitHubIssueDetail | null, issue: LinkedIssueInfo): string[] {
  return detail ? detail.labels.map((l) => l.name) : (issue.labels ?? []);
}

function isOnBranch(worktreeBranch: string, headRefName: string | undefined): boolean {
  return Boolean(worktreeBranch && headRefName && headRefName === worktreeBranch);
}

const LinkRowTags: React.FC<{
  stateClass: string;
  stateLabel: string;
  tags: ReadonlyArray<{ text: string; primary: boolean } | null>;
}> = ({ stateClass, stateLabel, tags }) => (
  <div className="session-gh-menu-tags">
    <span className={`gh-issue-state-pill ${stateClass}`}>{stateLabel}</span>
    {tags.map((t) =>
      t ? (
        <span key={t.text} className={`session-gh-menu-tag ${t.primary ? "primary" : ""}`}>
          {t.text}
        </span>
      ) : null
    )}
  </div>
);

const IssueLinkRow: React.FC<{
  repoPath: string;
  issue: LinkedIssueInfo;
  isPrimary: boolean;
  onOpenIssueInView: (issueNumber: number) => void;
  onUnlinkIssue: (issueNumber: number) => void;
}> = ({ repoPath, issue, isPrimary, onOpenIssueInView, onUnlinkIssue }) => {
  const detail = useGitHubDetail(
    repoPath,
    "issue",
    issue.number,
    parseIssueDetail,
    `${issue.state}|${(issue.labels ?? []).join(",")}`
  );
  const state = detail?.state ?? issue.state;
  const tone = issueTone(state);
  const labelNames = resolveIssueLabelNames(detail, issue);
  const sourceLabel = formatLinkSourceLabel(issue.linkSource);
  return (
    <div className="session-gh-menu-card" data-testid="session-gh-issue-row">
      <div className="session-gh-menu-item-title">
        <span className="gh-issue-number-label">#{issue.number}</span>
        <span>{detail?.title || `Issue #${issue.number}`}</span>
      </div>
      <LinkRowTags
        stateClass={tone}
        stateLabel={formatClosedIssueStateLabel(state, detail?.stateReason)}
        tags={[
          isPrimary ? { text: "主", primary: true } : null,
          sourceLabel ? { text: sourceLabel, primary: false } : null,
        ]}
      />
      <div className="session-gh-menu-meta-line">{formatAssigneeText(detail)}</div>
      {labelNames.length > 0 && (
        <div className="gh-issue-row-labels">
          {labelNames.slice(0, 6).map((name) => (
            <span key={name} className="gh-issue-label-pill compact">
              {name}
            </span>
          ))}
        </div>
      )}
      <LinkRowActions
        viewLabel="Issue画面で開く"
        url={detail?.url ?? issue.url}
        onOpenInView={() => onOpenIssueInView(issue.number)}
        onUnlink={() => onUnlinkIssue(issue.number)}
      />
    </div>
  );
};

export const SessionIssueLinkSection: React.FC<{
  repoPath: string;
  linkedIssues: readonly LinkedIssueInfo[];
  onLinkIssue: (issue: LinkedGitHubIssue) => void;
  onUnlinkIssue: (issueNumber: number) => void;
  onOpenIssueInView: (issueNumber: number) => void;
}> = (props) => {
  const [pickerOpen, setPickerOpen] = useState(false);
  const ordered = orderLinkedIssues(props.linkedIssues);
  const primaryNumber = pickPrimaryIssue(props.linkedIssues)?.number;
  return (
    <section className="session-gh-menu-section" data-testid="session-gh-issue-section">
      <div className="session-gh-menu-section-head">
        <span className="session-gh-menu-section-title">
          <IconIssue />
          <span>Issue{ordered.length > 0 ? `（${ordered.length}）` : ""}</span>
        </span>
        <StandaloneIssuePickerPopover
          repoPath={props.repoPath}
          isOpen={pickerOpen}
          onToggle={() => setPickerOpen((prev) => !prev)}
          onClose={() => setPickerOpen(false)}
          linkedIssueNumbers={ordered.map((i) => i.number)}
          onSelectIssue={props.onLinkIssue}
          label="追加"
          title="紐付ける Issue を追加"
          buttonClassName="session-gh-menu-btn"
          popoverClassName="codex-inline-popover codex-issue-popover drop-down align-right"
        />
      </div>
      {ordered.length === 0 ? (
        <div className="session-gh-menu-empty-row">
          <span className="gh-issue-meta-muted">未紐付け</span>
        </div>
      ) : (
        <div className="session-gh-menu-list">
          {ordered.map((issue) => (
            <IssueLinkRow
              key={issue.number}
              repoPath={props.repoPath}
              issue={issue}
              isPrimary={issue.number === primaryNumber && ordered.length > 1}
              onOpenIssueInView={props.onOpenIssueInView}
              onUnlinkIssue={props.onUnlinkIssue}
            />
          ))}
        </div>
      )}
    </section>
  );
};

function resolvePrRowView(detail: GitHubPrDetail | null, pr: LinkedPrInfo) {
  return {
    title: detail?.title || `PR #${pr.number}`,
    url: detail?.url || pr.url,
    reviewDecision: detail?.reviewDecision || pr.reviewDecision || "",
    badge: formatPrBadge(detail ?? pr),
  };
}

const PrLinkRow: React.FC<{
  repoPath: string;
  worktreeBranch: string;
  pr: LinkedPrInfo;
  isPrimary: boolean;
  autopilot?: PrAutopilotControlProps | undefined;
  onOpenPrInView: (prNumber: number) => void;
  onUnlinkPr: (prNumber: number) => void;
}> = ({ repoPath, worktreeBranch, pr, isPrimary, autopilot, onOpenPrInView, onUnlinkPr }) => {
  const detail = useGitHubDetail(
    repoPath,
    "pr",
    pr.number,
    parsePrDetail,
    `${pr.state}|${String(pr.isDraft)}|${pr.reviewDecision ?? ""}`
  );
  const view = resolvePrRowView(detail, pr);
  const { reviewDecision, badge } = view;
  const onCurrentBranch = isOnBranch(worktreeBranch, detail?.headRefName);
  const sourceLabel = formatLinkSourceLabel(pr.linkSource);
  return (
    <div className="session-gh-menu-card" data-testid="session-gh-pr-row">
      <div className="session-gh-menu-item-title">
        <span className="gh-issue-number-label">#{pr.number}</span>
        <span>{view.title}</span>
      </div>
      <LinkRowTags
        stateClass={badge.cls}
        stateLabel={badge.label}
        tags={[
          onCurrentBranch ? { text: "今のブランチ", primary: true } : null,
          isPrimary ? { text: "主", primary: true } : null,
          sourceLabel ? { text: sourceLabel, primary: false } : null,
        ]}
      />
      <div className="session-gh-menu-meta-line">
        {reviewDecision && <span className="gh-pr-review-pill">{reviewDecision}</span>}
        <span>{detail ? summarizePrChecks(detail.checks) : "チェック確認中..."}</span>
      </div>
      {autopilot && (
        <PrAutopilotControl
          {...autopilot}
          block={autopilot.block ?? (detail && !onCurrentBranch ? "branch_mismatch" : undefined)}
        />
      )}
      <LinkRowActions
        viewLabel="PR画面で開く"
        url={view.url}
        onOpenInView={() => onOpenPrInView(pr.number)}
        onUnlink={() => onUnlinkPr(pr.number)}
      />
    </div>
  );
};

export const SessionPrLinkSection: React.FC<{
  repoPath: string;
  worktreeBranch: string;
  linkedPrs: readonly LinkedPrInfo[];
  onLinkPr: (pr: SessionPrLinkInput) => void;
  onUnlinkPr: (prNumber: number) => void;
  onOpenPrInView: (prNumber: number) => void;
  autopilot?: SessionPrAutopilotProps | undefined;
}> = (props) => {
  const ordered = orderLinkedPrs(props.linkedPrs);
  return (
    <section className="session-gh-menu-section" data-testid="session-gh-pr-section">
      <div className="session-gh-menu-section-head">
        <span className="session-gh-menu-section-title">
          <IconBranch />
          <span>Pull Request{ordered.length > 0 ? `（${ordered.length}）` : ""}</span>
        </span>
        <SessionPrPickerPopover
          repoPath={props.repoPath}
          worktreeBranch={props.worktreeBranch}
          linkedPrNumbers={ordered.map((p) => p.number)}
          label="追加"
          onSelectPr={props.onLinkPr}
        />
      </div>
      {ordered.length === 0 ? (
        <div className="session-gh-menu-empty-row">
          <span className="gh-issue-meta-muted">未紐付け</span>
        </div>
      ) : (
        <div className="session-gh-menu-list">
          {ordered.map((pr, idx) => (
            <PrLinkRow
              key={pr.number}
              repoPath={props.repoPath}
              worktreeBranch={props.worktreeBranch}
              pr={pr}
              isPrimary={idx === 0 && ordered.length > 1}
              autopilot={props.autopilot?.prNumber === pr.number ? props.autopilot : undefined}
              onOpenPrInView={props.onOpenPrInView}
              onUnlinkPr={props.onUnlinkPr}
            />
          ))}
        </div>
      )}
    </section>
  );
};
