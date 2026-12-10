import { useCallback, useRef, type Dispatch, type SetStateAction } from "react";
import {
  applySessionProposalMutationsToEpics,
  applySessionProposalMutationsToQuickSessions,
  buildEpicSubItemFromProposal,
  buildQuickSessionFromProposal,
  extractSessionProposalMutations,
  findExistingStartedSessionId,
  findNewProposalMutations,
  setProposalStatusInEpics,
  setProposalStatusInQuickSessions,
  type ProposalStatusPatch,
} from "../lib/sessionProposals";
import { computeEpicStageFromItems } from "../lib/sessionStatus";
import type {
  AgentKind,
  CenterMode,
  EpicGroup,
  ModelEffortConfig,
  QuickStandaloneSession,
  ReasoningEffort,
  SessionLogEntry,
  SessionProposal,
  WorkspaceInfo,
} from "../types/kanban";

/**
 * 別セッションの提案カードの受け取りと、3つの操作（別セッションで開始・ここでやる・閉じる）。
 * 新しいセッションは提案の最初の指示だけで始め、元のセッションの TurnDigest や外部セッションは
 * 引き継がない。Epic の子セッションで出た提案は、同じ Epic の子セッションとして始める。
 */
export interface UseSessionProposalsParams {
  quickSessions: QuickStandaloneSession[];
  epics: EpicGroup[];
  setQuickSessions: Dispatch<SetStateAction<QuickStandaloneSession[]>>;
  setEpics: Dispatch<SetStateAction<EpicGroup[]>>;
  workspaceInfo: WorkspaceInfo;
  /** 新しいセッションの既定のモデル（新規セッションの既定設定）。 */
  newSessionModel: () => ModelEffortConfig;
  seedSessionComposerSettings: (sessionId: string) => void;
  appendSessionTurn: (
    sessionId: string,
    userText: string,
    agent: AgentKind,
    replyText: string,
    toolCmd?: string,
    quoteContext?: string,
    images?: undefined,
    queuedTurn?: SessionLogEntry["queuedTurn"]
  ) => string;
  standardTurnConfig: () => NonNullable<SessionLogEntry["queuedTurn"]>;
  runAgentSessionOnBackend: (
    sessionId: string,
    title: string,
    agent: AgentKind,
    prompt: string,
    epicId?: string,
    modelOverride?: { modelId: string; effort: ReasoningEffort },
    runOptions?: {
      worktreeMode?: "worktree" | "current_branch" | "isolated_worktree" | undefined;
      turnId?: string | undefined;
    }
  ) => Promise<void>;
  setSelectedQuickId: (id: string | null) => void;
  setSelectedSubItemId: (id: string | null) => void;
  setActiveEpicId: (id: string) => void;
  setCenterMode: Dispatch<SetStateAction<CenterMode>>;
  setToastMessage: (msg: string | null) => void;
  showToastWithAction: (msg: string, action: { label: string; onClick: () => void }) => void;
}

export interface SessionProposalHandlers {
  onStartSeparately: (ownerSessionId: string, proposal: SessionProposal) => void;
  onDoHere: (ownerSessionId: string, proposal: SessionProposal) => void;
  onDismiss: (ownerSessionId: string, proposal: SessionProposal) => void;
  onOpenStarted: (proposal: SessionProposal) => void;
}

function findOwnerEpic(epics: readonly EpicGroup[], ownerSessionId: string): EpicGroup | undefined {
  return epics.find((ep) => ep.items.some((it) => it.id === ownerSessionId));
}

function findOwner(
  quickSessions: readonly QuickStandaloneSession[],
  epics: readonly EpicGroup[],
  ownerSessionId: string
): { sessionProposals?: SessionProposal[] | undefined } | undefined {
  return (
    quickSessions.find((q) => q.id === ownerSessionId) ??
    findOwnerEpic(epics, ownerSessionId)?.items.find((it) => it.id === ownerSessionId)
  );
}

function findProposal(
  quickSessions: readonly QuickStandaloneSession[],
  epics: readonly EpicGroup[],
  ownerSessionId: string,
  proposalId: string
): SessionProposal | undefined {
  return findOwner(quickSessions, epics, ownerSessionId)?.sessionProposals?.find((p) => p.id === proposalId);
}

/** 提案から新しいセッションを作って走らせ、その id を返す。 */
function startProposalSession(
  p: UseSessionProposalsParams,
  ownerSessionId: string,
  proposal: SessionProposal
): string {
  const now = Date.now();
  const model = p.newSessionModel();
  const ownerEpic = proposal.epicId ? findOwnerEpic(p.epics, ownerSessionId) : undefined;
  const newId = ownerEpic ? `session-${now}` : `quick-${now}`;
  const opts = {
    id: newId,
    now,
    agent: model.agent,
    modelId: model.modelId,
    effort: model.effort,
    repoName: p.workspaceInfo.repoName,
    repoPath: p.workspaceInfo.repoPath,
    currentBranch: p.workspaceInfo.currentBranch,
  };
  p.seedSessionComposerSettings(newId);
  if (ownerEpic) {
    const item = buildEpicSubItemFromProposal(proposal, opts);
    p.setEpics((prev) =>
      prev.map((ep) => {
        if (ep.id !== ownerEpic.id) return ep;
        const items = [...ep.items, item];
        return { ...ep, items, stage: computeEpicStageFromItems(items), updatedAtRank: now };
      })
    );
    p.setActiveEpicId(ownerEpic.id);
    p.setSelectedQuickId(null);
    p.setSelectedSubItemId(newId);
  } else {
    const session = buildQuickSessionFromProposal(proposal, opts);
    p.setQuickSessions((prev) => [session, ...prev]);
    p.setSelectedQuickId(newId);
    p.setSelectedSubItemId(null);
  }
  p.setCenterMode("focus_card");
  void p.runAgentSessionOnBackend(
    newId,
    proposal.title,
    model.agent,
    proposal.prompt,
    ownerEpic?.id,
    { modelId: model.modelId, effort: model.effort },
    { worktreeMode: proposal.worktreeMode, turnId: `${newId}-u-init` }
  );
  return newId;
}

/** 開始済みの提案から、そのセッションを開く。 */
function openStartedSession(p: UseSessionProposalsParams, proposal: SessionProposal): void {
  if (proposal.startedSessionId) openSession(p, proposal.startedSessionId);
}

/** 単発セッションか Epic の子セッションを開く。 */
function openSession(p: UseSessionProposalsParams, target: string): void {
  const epic = findOwnerEpic(p.epics, target);
  if (epic) {
    p.setActiveEpicId(epic.id);
    p.setSelectedQuickId(null);
    p.setSelectedSubItemId(target);
  } else if (p.quickSessions.some((q) => q.id === target)) {
    p.setSelectedQuickId(target);
    p.setSelectedSubItemId(null);
  } else {
    p.setToastMessage("開始したセッションが見つかりません（削除またはアーカイブ済み）");
    return;
  }
  p.setCenterMode("focus_card");
}

export function useSessionProposals(params: UseSessionProposalsParams) {
  // Handlers are used from memoized cards and the mutation poll; read the latest values via a ref.
  const latest = useRef(params);
  latest.current = params;
  const inFlight = useRef<Set<string>>(new Set());

  const setStatus = useCallback((ownerSessionId: string, proposalId: string, patch: ProposalStatusPatch) => {
    const p = latest.current;
    p.setQuickSessions((prev) => setProposalStatusInQuickSessions(prev, ownerSessionId, proposalId, patch));
    p.setEpics((prev) => setProposalStatusInEpics(prev, ownerSessionId, proposalId, patch));
  }, []);

  /** `/api/board/mutations` の差分から提案を取り込み、新しく届いたものを通知する。 */
  const ingestBoardMutations = useCallback((mutations: readonly unknown[]) => {
    const proposals = extractSessionProposalMutations(mutations);
    if (proposals.length === 0) return;
    const p = latest.current;
    const fresh = findNewProposalMutations(p.quickSessions, p.epics, proposals);
    p.setQuickSessions((prev) => applySessionProposalMutationsToQuickSessions(prev, proposals));
    p.setEpics((prev) => applySessionProposalMutationsToEpics(prev, proposals));
    const first = fresh[0];
    if (first) {
      const more = fresh.length > 1 ? ` ほか${fresh.length - 1}件` : "";
      p.showToastWithAction(`別セッションの提案「${first.proposal.title}」${more}が届きました`, {
        label: "開く",
        onClick: () => openSession(latest.current, first.sessionId),
      });
    }
  }, []);

  const onStartSeparately = (ownerSessionId: string, proposal: SessionProposal) => {
    const p = latest.current;
    const current = findProposal(p.quickSessions, p.epics, ownerSessionId, proposal.id);
    if (!current || current.status !== "pending" || inFlight.current.has(proposal.id)) return;
    const existingId = findExistingStartedSessionId(
      findOwner(p.quickSessions, p.epics, ownerSessionId)?.sessionProposals,
      current,
      (id) => !!findOwnerEpic(p.epics, id) || p.quickSessions.some((q) => q.id === id)
    );
    if (existingId) {
      openSession(p, existingId);
      p.setToastMessage("同じ提案から開始したセッションを開きました");
      return;
    }
    inFlight.current.add(proposal.id);
    const newId = startProposalSession(p, ownerSessionId, current);
    setStatus(ownerSessionId, proposal.id, { status: "started", startedSessionId: newId });
    p.setToastMessage(`✓ 別セッション「${current.title}」を開始しました`);
  };

  const onDoHere = (ownerSessionId: string, proposal: SessionProposal) => {
    const p = latest.current;
    const current = findProposal(p.quickSessions, p.epics, ownerSessionId, proposal.id);
    if (!current || current.status !== "pending" || inFlight.current.has(proposal.id)) return;
    inFlight.current.add(proposal.id);
    const config = p.standardTurnConfig();
    // Queued like a composer message: it starts when the session's current turn finishes.
    p.appendSessionTurn(ownerSessionId, current.prompt, config.agent, "", undefined, undefined, undefined, config);
    setStatus(ownerSessionId, proposal.id, { status: "here" });
    p.setToastMessage(`✓ 「${current.title}」をこのセッションの指示として送りました`);
  };

  const onDismiss = (ownerSessionId: string, proposal: SessionProposal) => {
    setStatus(ownerSessionId, proposal.id, { status: "dismissed" });
  };

  const onOpenStarted = (proposal: SessionProposal) => openStartedSession(latest.current, proposal);

  const handlersRef = useRef<SessionProposalHandlers>({ onStartSeparately, onDoHere, onDismiss, onOpenStarted });
  handlersRef.current = { onStartSeparately, onDoHere, onDismiss, onOpenStarted };
  // Stable identities so memoized session stages do not re-render on every App render.
  const stableHandlers = useRef<SessionProposalHandlers>({
    onStartSeparately: (o, pr) => handlersRef.current.onStartSeparately(o, pr),
    onDoHere: (o, pr) => handlersRef.current.onDoHere(o, pr),
    onDismiss: (o, pr) => handlersRef.current.onDismiss(o, pr),
    onOpenStarted: (pr) => handlersRef.current.onOpenStarted(pr),
  });

  return { ingestBoardMutations, proposalHandlers: stableHandlers.current };
}
