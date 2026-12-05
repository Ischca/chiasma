import type { LinkedIssueInfo, LinkedPrInfo, SessionLinkSource } from "../types/kanban";

/**
 * セッション（Epic の子セッションと単発セッション共通）の Issue / PR 紐付けの正データ操作。
 * `linkedIssues` / `linkedPrs` が正で、`issueNumber` 等の単一フィールドと `linkedPr` は
 * 主の Issue・主の PR を写したミラー。単一フィールドだけの古い保存データ（配列が undefined）は
 * normalize で配列へ移す。配列が空配列のときは「意図して空」なので単一フィールドから復活させない。
 */
export interface SessionLinkFields {
  issueNumber?: number | undefined;
  issueBody?: string | undefined;
  issueUrl?: string | undefined;
  issueLabels?: string[] | undefined;
  issueState?: string | undefined;
  linkedPr?: LinkedPrInfo | undefined;
  linkedIssues?: LinkedIssueInfo[] | undefined;
  linkedPrs?: LinkedPrInfo[] | undefined;
  suppressedAutoPrNumbers?: number[] | undefined;
  suppressedAutoIssueNumbers?: number[] | undefined;
}

const SOURCE_RANK: Record<SessionLinkSource, number> = { auto: 1, manual: 2, issue_start: 3 };

function sourceRank(source: SessionLinkSource | undefined): number {
  return source ? SOURCE_RANK[source] : 0;
}

function pickSource(
  a: SessionLinkSource | undefined,
  b: SessionLinkSource | undefined
): SessionLinkSource | undefined {
  return sourceRank(a) >= sourceRank(b) ? (a ?? b) : b;
}

function isValidNumber(n: unknown): n is number {
  return typeof n === "number" && Number.isSafeInteger(n) && n > 0;
}

function legacyIssue(s: SessionLinkFields): LinkedIssueInfo | undefined {
  if (!isValidNumber(s.issueNumber)) return undefined;
  return {
    number: s.issueNumber,
    url: s.issueUrl ?? "",
    state: s.issueState ?? "OPEN",
    ...(s.issueBody !== undefined ? { body: s.issueBody } : {}),
    ...(s.issueLabels ? { labels: s.issueLabels } : {}),
  };
}

function dedupeByNumber<T extends { number: number; linkSource?: SessionLinkSource | undefined }>(
  list: readonly T[]
): T[] {
  const byNumber = new Map<number, T>();
  for (const item of list) {
    if (!isValidNumber(item.number)) continue;
    const prev = byNumber.get(item.number);
    byNumber.set(
      item.number,
      prev ? { ...prev, ...item, linkSource: pickSource(prev.linkSource, item.linkSource) } : item
    );
  }
  return [...byNumber.values()];
}

export function resolveLinkedIssues(s: SessionLinkFields): LinkedIssueInfo[] {
  if (s.linkedIssues !== undefined) return dedupeByNumber(s.linkedIssues);
  const legacy = legacyIssue(s);
  return legacy ? [legacy] : [];
}

export function resolveLinkedPrs(s: SessionLinkFields): LinkedPrInfo[] {
  if (s.linkedPrs !== undefined) return dedupeByNumber(s.linkedPrs);
  return s.linkedPr && isValidNumber(s.linkedPr.number) ? [s.linkedPr] : [];
}

export function isPrStateMerged(state: string | undefined): boolean {
  return (state ?? "").toUpperCase() === "MERGED";
}

export function isPrStateClosed(state: string | undefined): boolean {
  return (state ?? "").toUpperCase() === "CLOSED";
}

/** Issue から開始した Issue を主にし、なければ先頭。 */
export function pickPrimaryIssue(issues: readonly LinkedIssueInfo[]): LinkedIssueInfo | undefined {
  return issues.find((i) => i.linkSource === "issue_start") ?? issues[0];
}

/** Open の PR（手動で選んだものを優先）、なければマージ済み、なければ先頭。 */
export function pickPrimaryPr(prs: readonly LinkedPrInfo[]): LinkedPrInfo | undefined {
  const open = prs.filter((p) => !isPrStateMerged(p.state) && !isPrStateClosed(p.state));
  return (
    open.find((p) => p.linkSource === "manual") ??
    open[0] ??
    prs.find((p) => isPrStateMerged(p.state)) ??
    prs[0]
  );
}

export function getPrimaryIssue(s: SessionLinkFields): LinkedIssueInfo | undefined {
  return pickPrimaryIssue(resolveLinkedIssues(s));
}

export function getPrimaryPr(s: SessionLinkFields): LinkedPrInfo | undefined {
  return pickPrimaryPr(resolveLinkedPrs(s));
}

export function getPrimaryIssueNumber(s: SessionLinkFields): number | undefined {
  return getPrimaryIssue(s)?.number;
}

/** 紐付いた PR がすべてマージか Close で、少なくとも 1 件がマージされている。 */
export function isPrLinkCompletion(prs: readonly LinkedPrInfo[]): boolean {
  if (prs.length === 0) return false;
  const allSettled = prs.every((p) => isPrStateMerged(p.state) || isPrStateClosed(p.state));
  return allSettled && prs.some((p) => isPrStateMerged(p.state));
}

export function areAllIssuesClosed(issues: readonly LinkedIssueInfo[]): boolean {
  return issues.length > 0 && issues.every((i) => i.state.toLowerCase() === "closed");
}

/** 配列を正として整え、単一フィールドを主の Issue / PR のミラーに揃える。冪等。 */
export function normalizeSessionLinks<T extends SessionLinkFields>(s: T): T {
  const issues = resolveLinkedIssues(s);
  const prs = resolveLinkedPrs(s);
  const primaryIssue = pickPrimaryIssue(issues);
  const primaryPr = pickPrimaryPr(prs);
  return {
    ...s,
    linkedIssues: issues.length > 0 ? issues : undefined,
    linkedPrs: prs.length > 0 ? prs : undefined,
    issueNumber: primaryIssue?.number,
    issueUrl: primaryIssue ? primaryIssue.url || undefined : undefined,
    issueState: primaryIssue?.state,
    issueBody: primaryIssue?.body,
    issueLabels: primaryIssue?.labels,
    linkedPr: primaryPr,
  };
}

function withSuppressed(existing: number[] | undefined, n: number): number[] {
  return existing?.includes(n) ? existing : [...(existing ?? []), n];
}

function withoutSuppressed(existing: number[] | undefined, n: number): number[] | undefined {
  const next = (existing ?? []).filter((x) => x !== n);
  return next.length > 0 ? next : undefined;
}

function upsertByNumber<T extends { number: number; linkSource?: SessionLinkSource | undefined }>(
  list: readonly T[],
  item: T
): T[] {
  const prev = list.find((x) => x.number === item.number);
  if (!prev) return [...list, item];
  const merged = { ...prev, ...item, linkSource: pickSource(prev.linkSource, item.linkSource) };
  return list.map((x) => (x.number === item.number ? merged : x));
}

/** 手動・Issue 開始の紐付け。抑止リストからは外す。 */
export function withLinkedIssue<T extends SessionLinkFields>(
  s: T,
  issue: LinkedIssueInfo,
  source: SessionLinkSource = "manual"
): T {
  const next: LinkedIssueInfo = { ...issue, linkSource: source };
  return normalizeSessionLinks({
    ...s,
    linkedIssues: upsertByNumber(resolveLinkedIssues(s), next),
    suppressedAutoIssueNumbers: withoutSuppressed(s.suppressedAutoIssueNumbers, issue.number),
  });
}

export function withLinkedPr<T extends SessionLinkFields>(
  s: T,
  pr: LinkedPrInfo,
  source: SessionLinkSource = "manual"
): T {
  const next: LinkedPrInfo = { ...pr, linkSource: source };
  return normalizeSessionLinks({
    ...s,
    linkedPrs: upsertByNumber(resolveLinkedPrs(s), next),
    suppressedAutoPrNumbers: withoutSuppressed(s.suppressedAutoPrNumbers, pr.number),
  });
}

/** 付け足すだけの自動紐付け。抑止リストにある番号は加えず、既存の出どころは弱めない。 */
export function withAutoLinkedIssue<T extends SessionLinkFields>(s: T, issue: LinkedIssueInfo): T {
  if (s.suppressedAutoIssueNumbers?.includes(issue.number)) return s;
  return normalizeSessionLinks({
    ...s,
    linkedIssues: upsertByNumber(resolveLinkedIssues(s), { ...issue, linkSource: "auto" }),
  });
}

export function withAutoLinkedPr<T extends SessionLinkFields>(s: T, pr: LinkedPrInfo): T {
  if (s.suppressedAutoPrNumbers?.includes(pr.number)) return s;
  return normalizeSessionLinks({
    ...s,
    linkedPrs: upsertByNumber(resolveLinkedPrs(s), { ...pr, linkSource: "auto" }),
  });
}

/** 手で外す。番号を省略すると主の Issue を外す。外した番号は自動紐付けの抑止リストに残す。 */
export function withoutLinkedIssue<T extends SessionLinkFields>(s: T, issueNumber?: number): T {
  const issues = resolveLinkedIssues(s);
  const target = issueNumber ?? pickPrimaryIssue(issues)?.number;
  if (target === undefined) return normalizeSessionLinks(s);
  return normalizeSessionLinks({
    ...s,
    linkedIssues: issues.filter((i) => i.number !== target),
    suppressedAutoIssueNumbers: withSuppressed(s.suppressedAutoIssueNumbers, target),
  });
}

export function withoutLinkedPr<T extends SessionLinkFields>(s: T, prNumber?: number): T {
  const prs = resolveLinkedPrs(s);
  const target = prNumber ?? pickPrimaryPr(prs)?.number;
  if (target === undefined) return normalizeSessionLinks(s);
  return normalizeSessionLinks({
    ...s,
    linkedPrs: prs.filter((p) => p.number !== target),
    suppressedAutoPrNumbers: withSuppressed(s.suppressedAutoPrNumbers, target),
  });
}

/** 紐付け済みの Issue だけ、同期で得た最新の状態・本文・ラベルへ更新する（新規には付けない）。 */
export function withRefreshedLinkedIssue<T extends SessionLinkFields>(
  s: T,
  latest: Partial<Omit<LinkedIssueInfo, "number" | "linkSource">> & { number: number }
): T {
  const issues = resolveLinkedIssues(s);
  if (!issues.some((i) => i.number === latest.number)) return s;
  return normalizeSessionLinks({
    ...s,
    linkedIssues: issues.map((i) =>
      i.number !== latest.number
        ? i
        : {
            ...i,
            url: latest.url || i.url,
            state: latest.state ?? i.state,
            body: latest.body !== undefined ? latest.body : i.body,
            labels: latest.labels ?? i.labels,
          }
    ),
  });
}

/** 紐付け済みの PR だけ、最新の状態へ更新する。出どころと抑止リストは変えない。 */
export function withRefreshedLinkedPr<T extends SessionLinkFields>(
  s: T,
  latest: Partial<Omit<LinkedPrInfo, "number" | "linkSource">> & { number: number }
): T {
  const prs = resolveLinkedPrs(s);
  if (!prs.some((p) => p.number === latest.number)) return s;
  return normalizeSessionLinks({
    ...s,
    linkedPrs: prs.map((p) =>
      p.number !== latest.number
        ? p
        : {
            ...p,
            url: latest.url || p.url,
            state: latest.state ?? p.state,
            isDraft: latest.isDraft ?? p.isDraft,
            reviewDecision: latest.reviewDecision ?? p.reviewDecision,
          }
    ),
  });
}
