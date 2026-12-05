import type {
  EpicGroup,
  LinkedIssueInfo,
  LinkedPrInfo,
  QuickStandaloneSession,
  SessionLinkSource,
} from "../types/kanban";
import {
  isPrStateClosed,
  isPrStateMerged,
  pickPrimaryIssue,
  pickPrimaryPr,
  resolveLinkedIssues,
  resolveLinkedPrs,
  type SessionLinkFields,
} from "./sessionLinks";

/**
 * セッションの Issue / PR 紐付けを画面に出すための純粋関数。
 * Epic の子セッションと単発セッションは区別せず、同じ入力（SessionLinkFields）から同じ表示を作る。
 */
export type SessionLinkTone = "open" | "closed" | "merged" | "draft";

export interface SessionLinkBadge {
  kind: "issue" | "pr";
  number: number;
  tone: SessionLinkTone;
  label: string;
  title: string;
  url: string;
  /** 主の Issue・主の PR。 */
  primary: boolean;
}

export interface SessionLinkBadgeSummary {
  shown: SessionLinkBadge[];
  overflow: number;
  total: number;
}

export function issueTone(state: string | undefined): SessionLinkTone {
  return (state ?? "").toUpperCase() === "CLOSED" ? "closed" : "open";
}

export function prTone(pr: Pick<LinkedPrInfo, "state" | "isDraft">): SessionLinkTone {
  if (isPrStateMerged(pr.state)) return "merged";
  if (isPrStateClosed(pr.state)) return "closed";
  return pr.isDraft ? "draft" : "open";
}

const TONE_LABEL: Record<SessionLinkTone, string> = {
  open: "Open",
  closed: "Closed",
  merged: "Merged",
  draft: "Draft",
};

export function formatSessionLinkToneLabel(tone: SessionLinkTone): string {
  return TONE_LABEL[tone];
}

const SOURCE_LABEL: Record<SessionLinkSource, string> = {
  manual: "手動",
  auto: "自動",
  issue_start: "Issueから開始",
};

export function formatLinkSourceLabel(source: SessionLinkSource | undefined): string {
  return source ? SOURCE_LABEL[source] : "";
}

/** 主を先頭にし、残りは元の順。 */
export function orderLinkedIssues(issues: readonly LinkedIssueInfo[]): LinkedIssueInfo[] {
  const primary = pickPrimaryIssue(issues);
  return primary ? [primary, ...issues.filter((i) => i.number !== primary.number)] : [];
}

export function orderLinkedPrs(prs: readonly LinkedPrInfo[]): LinkedPrInfo[] {
  const primary = pickPrimaryPr(prs);
  return primary ? [primary, ...prs.filter((p) => p.number !== primary.number)] : [];
}

/** 並び: 主の Issue → 主の PR → 残りの Issue → 残りの PR。 */
export function listSessionLinkBadges(s: SessionLinkFields): SessionLinkBadge[] {
  const issues = orderLinkedIssues(resolveLinkedIssues(s));
  const prs = orderLinkedPrs(resolveLinkedPrs(s));
  const toIssue = (i: LinkedIssueInfo, idx: number): SessionLinkBadge => ({
    kind: "issue",
    number: i.number,
    tone: issueTone(i.state),
    label: `#${i.number}`,
    title: `Issue #${i.number}（${TONE_LABEL[issueTone(i.state)]}）`,
    url: i.url,
    primary: idx === 0,
  });
  const toPr = (p: LinkedPrInfo, idx: number): SessionLinkBadge => ({
    kind: "pr",
    number: p.number,
    tone: prTone(p),
    label: `PR #${p.number}`,
    title: `PR #${p.number}（${TONE_LABEL[prTone(p)]}）`,
    url: p.url,
    primary: idx === 0,
  });
  const issueBadges = issues.map(toIssue);
  const prBadges = prs.map(toPr);
  return [
    ...issueBadges.slice(0, 1),
    ...prBadges.slice(0, 1),
    ...issueBadges.slice(1),
    ...prBadges.slice(1),
  ];
}

/** 行の高さを増やさないため、主なものを `max` 件だけ出し、残りは件数にまとめる。 */
export function summarizeSessionLinkBadges(
  s: SessionLinkFields,
  max: number
): SessionLinkBadgeSummary {
  const all = listSessionLinkBadges(s);
  const limit = Math.max(0, max);
  return { shown: all.slice(0, limit), overflow: Math.max(0, all.length - limit), total: all.length };
}

/** 紐付いたセッションへの参照。Epic の子セッションと単発セッションを同じ形で扱う。 */
export type LinkedSessionTarget =
  | { kind: "epic_sub_item"; epicId: string; itemId: string }
  | { kind: "quick"; quickId: string };

export interface LinkedSessionRef {
  target: LinkedSessionTarget;
  title: string;
  epicName?: string | undefined;
}

function pushRef(map: Map<number, LinkedSessionRef[]>, n: number, ref: LinkedSessionRef): void {
  const list = map.get(n);
  if (list) list.push(ref);
  else map.set(n, [ref]);
}

function buildIndex(
  epics: readonly EpicGroup[],
  quickSessions: readonly QuickStandaloneSession[],
  pick: (s: SessionLinkFields) => ReadonlyArray<{ number: number }>
): Map<number, LinkedSessionRef[]> {
  const index = new Map<number, LinkedSessionRef[]>();
  for (const ep of epics) {
    for (const it of ep.items) {
      for (const link of pick(it)) {
        pushRef(index, link.number, {
          target: { kind: "epic_sub_item", epicId: ep.id, itemId: it.id },
          title: it.title,
          epicName: ep.name,
        });
      }
    }
  }
  for (const qs of quickSessions) {
    for (const link of pick(qs)) {
      pushRef(index, link.number, { target: { kind: "quick", quickId: qs.id }, title: qs.title });
    }
  }
  return index;
}

/** Issue 番号 → 紐付いているセッション。一覧の各行から O(1) で引く。 */
export function buildIssueSessionIndex(
  epics: readonly EpicGroup[],
  quickSessions: readonly QuickStandaloneSession[]
): Map<number, LinkedSessionRef[]> {
  return buildIndex(epics, quickSessions, resolveLinkedIssues);
}

export function buildPrSessionIndex(
  epics: readonly EpicGroup[],
  quickSessions: readonly QuickStandaloneSession[]
): Map<number, LinkedSessionRef[]> {
  return buildIndex(epics, quickSessions, resolveLinkedPrs);
}

export function summarizeSessionRefs(
  refs: readonly LinkedSessionRef[],
  max: number
): { shown: LinkedSessionRef[]; overflow: number } {
  const limit = Math.max(0, max);
  return { shown: refs.slice(0, limit), overflow: Math.max(0, refs.length - limit) };
}

export function formatSessionRefLabel(ref: LinkedSessionRef): string {
  return ref.epicName ? `${ref.epicName} / ${ref.title}` : `Quick / ${ref.title}`;
}
