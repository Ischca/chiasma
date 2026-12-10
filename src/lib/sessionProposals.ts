import type {
  AgentKind,
  EpicGroup,
  EpicSubItem,
  PulseDigest,
  QuickStandaloneSession,
  ReasoningEffort,
  SessionLogEntry,
  SessionProposal,
  SessionProposalLink,
  SessionProposalStatus,
} from "../types/kanban";
import { withLinkedIssue, withLinkedPr, type SessionLinkFields } from "./sessionLinks";
import { asString, isJsonRecord } from "./workspaceGuards";

/**
 * 別セッションの提案（`session_proposal` mutation と、セッションの `sessionProposals`）を扱う。
 * 提案は id で重複を除き、すでにある提案の状態（開始済み・ここでやる・閉じた）は上書きしない。
 * 画面を再読み込みすると mutation が rev 0 から再送されるため、閉じた提案が戻らないようにしている。
 */
export interface SessionProposalMutation {
  sessionId: string;
  proposal: SessionProposal;
}

type ProposalHolder = { id: string; sessionProposals?: SessionProposal[] | undefined };

function parseStatus(value: unknown): SessionProposalStatus {
  return value === "started" || value === "here" || value === "dismissed" ? value : "pending";
}

function parseLink(value: unknown): SessionProposalLink | undefined {
  if (!isJsonRecord(value)) return undefined;
  const kind = value["kind"];
  const num = value["number"];
  if (kind !== "issue" && kind !== "pr") return undefined;
  if (typeof num !== "number" || !Number.isSafeInteger(num) || num <= 0) return undefined;
  return {
    kind,
    number: num,
    url: asString(value["url"]),
    title: asString(value["title"]),
    state: asString(value["state"], "OPEN") || "OPEN",
  };
}

function parseLinks(value: unknown): SessionProposalLink[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((l) => {
    const parsed = parseLink(l);
    return parsed ? [parsed] : [];
  });
}

export function parseSessionProposal(value: unknown): SessionProposal | undefined {
  if (!isJsonRecord(value)) return undefined;
  const id = asString(value["id"]);
  const title = asString(value["title"]).trim();
  const prompt = asString(value["prompt"]).trim();
  if (!id || !title || !prompt) return undefined;
  const links = parseLinks(value["links"]);
  const runId = asString(value["runId"]);
  const epicId = asString(value["epicId"]);
  const startedSessionId = asString(value["startedSessionId"]);
  const createdAt = value["createdAt"];
  return {
    id,
    title,
    prompt,
    reason: asString(value["reason"]),
    worktreeMode: value["worktreeMode"] === "current_branch" ? "current_branch" : "isolated_worktree",
    origin: value["origin"] === "orchestrator" ? "orchestrator" : "agent",
    ...(runId ? { runId } : {}),
    ...(epicId ? { epicId } : {}),
    links,
    status: parseStatus(value["status"]),
    createdAt: typeof createdAt === "number" && Number.isFinite(createdAt) ? createdAt : 0,
    ...(startedSessionId ? { startedSessionId } : {}),
  };
}

/** 保存データから提案の一覧を復元する。不正な要素は捨てる。 */
export function parseSessionProposals(value: unknown): SessionProposal[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out = value.flatMap((v) => {
    const parsed = parseSessionProposal(v);
    return parsed ? [parsed] : [];
  });
  return out.length > 0 ? out : undefined;
}

export function extractSessionProposalMutations(
  mutations: readonly unknown[]
): SessionProposalMutation[] {
  return mutations.flatMap((raw) => {
    if (!isJsonRecord(raw) || raw["kind"] !== "session_proposal") return [];
    const sessionId = asString(raw["sessionId"]);
    const proposal = parseSessionProposal(raw["proposal"]);
    return sessionId && proposal ? [{ sessionId, proposal }] : [];
  });
}

function withAddedProposals<T extends ProposalHolder>(
  session: T,
  mutations: readonly SessionProposalMutation[]
): T {
  const existing = session.sessionProposals ?? [];
  const added = mutations
    .filter((m) => m.sessionId === session.id)
    .map((m) => m.proposal)
    .filter((p, i, list) => !existing.some((e) => e.id === p.id) && list.findIndex((q) => q.id === p.id) === i);
  return added.length > 0 ? { ...session, sessionProposals: [...existing, ...added] } : session;
}

export function applySessionProposalMutationsToQuickSessions(
  sessions: QuickStandaloneSession[],
  mutations: readonly SessionProposalMutation[]
): QuickStandaloneSession[] {
  if (mutations.length === 0) return sessions;
  const next = sessions.map((q) => withAddedProposals(q, mutations));
  return next.some((q, i) => q !== sessions[i]) ? next : sessions;
}

export function applySessionProposalMutationsToEpics(
  epics: EpicGroup[],
  mutations: readonly SessionProposalMutation[]
): EpicGroup[] {
  if (mutations.length === 0) return epics;
  return epics.map((ep) => {
    const items = ep.items.map((item) => withAddedProposals(item, mutations));
    return items.some((item, i) => item !== ep.items[i]) ? { ...ep, items } : ep;
  });
}

/** 届いた提案のうち、まだ画面にないものの件数（通知用）。 */
export function countNewProposals(
  quickSessions: readonly QuickStandaloneSession[],
  epics: readonly EpicGroup[],
  mutations: readonly SessionProposalMutation[]
): number {
  const known = new Set<string>();
  for (const q of quickSessions) for (const p of q.sessionProposals ?? []) known.add(p.id);
  for (const ep of epics) {
    for (const it of ep.items) for (const p of it.sessionProposals ?? []) known.add(p.id);
  }
  return new Set(mutations.map((m) => m.proposal.id).filter((id) => !known.has(id))).size;
}

export interface ProposalStatusPatch {
  status: SessionProposalStatus;
  startedSessionId?: string | undefined;
}

function withProposalStatus<T extends ProposalHolder>(
  session: T,
  proposalId: string,
  patch: ProposalStatusPatch
): T {
  const list = session.sessionProposals;
  if (!list?.some((p) => p.id === proposalId)) return session;
  return {
    ...session,
    sessionProposals: list.map((p) =>
      p.id === proposalId
        ? {
            ...p,
            status: patch.status,
            ...(patch.startedSessionId ? { startedSessionId: patch.startedSessionId } : {}),
          }
        : p
    ),
  };
}

export function setProposalStatusInQuickSessions(
  sessions: QuickStandaloneSession[],
  sessionId: string,
  proposalId: string,
  patch: ProposalStatusPatch
): QuickStandaloneSession[] {
  return sessions.map((q) => (q.id === sessionId ? withProposalStatus(q, proposalId, patch) : q));
}

export function setProposalStatusInEpics(
  epics: EpicGroup[],
  sessionId: string,
  proposalId: string,
  patch: ProposalStatusPatch
): EpicGroup[] {
  return epics.map((ep) =>
    ep.items.some((it) => it.id === sessionId)
      ? {
          ...ep,
          items: ep.items.map((it) =>
            it.id === sessionId ? withProposalStatus(it, proposalId, patch) : it
          ),
        }
      : ep
  );
}

/** カードに出す提案：未対応のものと、別セッションで開始したもの（開くため）。 */
export function visibleSessionProposals(
  proposals: readonly SessionProposal[] | undefined
): SessionProposal[] {
  return (proposals ?? []).filter((p) => p.status === "pending" || p.status === "started");
}

export function pendingProposalCount(proposals: readonly SessionProposal[] | undefined): number {
  return (proposals ?? []).filter((p) => p.status === "pending").length;
}

/** 提案の Issue / PR を、新しいセッションの手動の紐付けにする。 */
export function buildProposalLinkFields(links: readonly SessionProposalLink[]): SessionLinkFields {
  return links.reduce<SessionLinkFields>(
    (acc, link) =>
      link.kind === "issue"
        ? withLinkedIssue(acc, { number: link.number, url: link.url, state: link.state }, "manual")
        : withLinkedPr(acc, { number: link.number, url: link.url, state: link.state }, "manual"),
    {}
  );
}

export interface ProposalSessionOptions {
  id: string;
  now: number;
  agent: AgentKind;
  modelId: string;
  effort: ReasoningEffort;
  repoName: string;
  repoPath: string;
  currentBranch: string;
}

export function proposalWorktreeBranch(proposal: SessionProposal, opts: ProposalSessionOptions): string {
  return proposal.worktreeMode === "current_branch"
    ? opts.currentBranch || "main"
    : `feat/session-${opts.now.toString().slice(-4)}`;
}

function proposalDigest(proposal: SessionProposal, branch: string): PulseDigest {
  return {
    conclusionLines: [`目的: ${proposal.title}`, `分けた理由: ${proposal.reason || "別の関心事"}`, `実行環境: ${branch}`],
    blockerReason: "自走中",
    options: [],
  };
}

function proposalInitLog(proposal: SessionProposal, id: string): SessionLogEntry[] {
  return [{ id: `${id}-u-init`, role: "user", timestamp: "", content: proposal.prompt }];
}

function primaryCode(links: readonly SessionProposalLink[]): string {
  const issue = links.find((l) => l.kind === "issue");
  return issue ? `#${issue.number}` : "";
}

/** 提案から単発セッションを作る。最初の指示だけを持ち、元のセッションの記録は引き継がない。 */
export function buildQuickSessionFromProposal(
  proposal: SessionProposal,
  opts: ProposalSessionOptions
): QuickStandaloneSession {
  const branch = proposalWorktreeBranch(proposal, opts);
  const code = primaryCode(proposal.links);
  return {
    id: opts.id,
    ...(code ? { prOrIssueCode: code } : {}),
    ...buildProposalLinkFields(proposal.links),
    title: proposal.title,
    agent: opts.agent,
    modelId: opts.modelId,
    effort: opts.effort,
    worktreeMode: proposal.worktreeMode === "current_branch" ? "current_branch" : "worktree",
    stage: "in_progress",
    status: "running",
    worktreeBranch: branch,
    worktreePath: opts.repoPath,
    repo: opts.repoName || "workspace",
    repoPath: opts.repoPath || undefined,
    updatedAtRank: opts.now,
    createdAtRank: opts.now,
    dateGroup: "今日",
    pulseDigest: proposalDigest(proposal, branch),
    sessionLogs: proposalInitLog(proposal, opts.id),
  };
}

/** Epic の中の提案から、同じ Epic の子セッションを作る。共有ボードは通常の Epic の経路で届く。 */
export function buildEpicSubItemFromProposal(
  proposal: SessionProposal,
  opts: ProposalSessionOptions
): EpicSubItem {
  const branch = proposalWorktreeBranch(proposal, opts);
  return {
    id: opts.id,
    prOrIssueCode: primaryCode(proposal.links),
    ...buildProposalLinkFields(proposal.links),
    title: proposal.title,
    repo: opts.repoName || "workspace",
    repoPath: opts.repoPath || undefined,
    stage: "in_progress",
    stateSummary: "提案から開始",
    nextActionText: "Worktreeでの実行完了待ち",
    health: "running_in_worktree",
    worktreeBranch: branch,
    worktreePath: opts.repoPath,
    additions: 0,
    deletions: 0,
    assignedAgent: opts.agent,
    modelId: opts.modelId,
    effort: opts.effort,
    worktreeMode: proposal.worktreeMode === "current_branch" ? "current_branch" : "worktree",
    updatedAtRank: opts.now,
    createdAtRank: opts.now,
    dateGroup: "今日",
    pulseDigest: proposalDigest(proposal, branch),
    sessionLogs: proposalInitLog(proposal, opts.id),
  };
}
