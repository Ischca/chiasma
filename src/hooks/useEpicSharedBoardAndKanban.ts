import { useEffect, useRef, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import {
  applyBundledSubItemToEpics,
  applyMcpBoardMutations,
  buildBundledSubItem,
  evaluateKanbanDrop,
  mergeBackendBoardIntoEpic,
  parseBackendBoardEntries,
  resolveBundleTargetUi,
} from "../lib/epicBoardHelpers";
import {
  applySessionLinkMutationsToEpics,
  applySessionLinkMutationsToQuickSessions,
  extractSessionLinkMutations,
} from "../lib/sessionLinkMutations";
import { computeEpicStageFromItems, resolveSubItemStage } from "../lib/sessionStatus";
import { AGENT_LABELS } from "../lib/modelCatalog";
import { asString, isJsonRecord, readJsonRecord } from "../lib/workspaceGuards";
import type {
  AgentKind,
  CenterMode,
  DecisionOption,
  EpicBoardEntry,
  EpicBoardSlot,
  EpicGroup,
  EpicSharedBoard,
  EpicSubItem,
  HarnessComponentItem,
  HarnessComponentKind,
  QuickStandaloneSession,
  ReasoningEffort,
  WorkStage,
  WorkspaceInfo,
  WorktreeMode,
} from "../types/kanban";

export interface UseEpicSharedBoardAndKanbanParams {
  stateLoaded: boolean;
  /** Receives every polled board mutation batch (e.g. separate-session proposals). */
  onBoardMutations?: ((mutations: readonly unknown[]) => void) | undefined;
  epics: EpicGroup[];
  setEpics: Dispatch<SetStateAction<EpicGroup[]>>;
  activeEpicId: string;
  setActiveEpicId: (id: string) => void;
  activeEpic: EpicGroup | undefined;
  selectedQuickId: string | null;
  setSelectedQuickId: (id: string | null) => void;
  setSelectedSubItemId: (id: string | null) => void;
  centerMode: CenterMode;
  setCenterMode: Dispatch<SetStateAction<CenterMode>>;
  epicBoardPopoverOpen: boolean;
  workspaceInfo: WorkspaceInfo;
  setQuickSessions: Dispatch<SetStateAction<QuickStandaloneSession[]>>;
  setEpicSubCollapsedMap: Dispatch<SetStateAction<Record<string, boolean>>>;
  setHarnessComponents: Dispatch<SetStateAction<HarnessComponentItem[]>>;
  setToastMessage: (msg: string | null) => void;
  isSwitchingRepoRef: MutableRefObject<boolean>;
  shadowReviewEnabled: boolean;
  autoReflectionEnabled: boolean;
  getEffectiveEpicBoard: (ep: EpicGroup) => EpicSharedBoard;
  getEffectiveAgentForItem: (item: EpicSubItem) => AgentKind;
  spawnSeparateWorktreeSession: (epicId: string, items: EpicSubItem[], agent: AgentKind) => Promise<void>;
  appendSessionTurn: (
    sessionId: string,
    userPrompt: string,
    agent: AgentKind,
    assistantText: string,
    command?: string,
    blockerReason?: string
  ) => string | undefined;
  handleCreatePrFromWorktree: (opts: {
    title: string;
    branch: string;
    worktreePath?: string | undefined;
    sessionId?: string | undefined;
    epicId?: string | undefined;
  }) => Promise<void>;
  runAgentSessionOnBackend: (
    sessionId: string,
    title: string,
    agent: AgentKind,
    prompt: string,
    epicId?: string,
    modelOverride?: { modelId: string; effort: ReasoningEffort },
    opts?: { worktreeMode?: WorktreeMode | undefined; turnId?: string | undefined }
  ) => Promise<void>;
  recordHarnessReflection: (
    target: HarnessComponentKind,
    source: string,
    title: string,
    content: string
  ) => Promise<void>;
  syncWorktreeWithBackend: (
    sessionId: string,
    title: string,
    epicId?: string,
    worktreePath?: string
  ) => Promise<unknown>;
  handleVerifyWorktreeWithHarness: (opts: {
    sessionId?: string | undefined;
    title: string;
    branch: string;
    worktreePath?: string | undefined;
    epicId?: string | undefined;
    silentToast?: boolean | undefined;
  }) => Promise<boolean | undefined>;
}

export function useEpicSharedBoardAndKanban(params: UseEpicSharedBoardAndKanbanParams) {
  const {
    stateLoaded,
    onBoardMutations,
    epics,
    setEpics,
    activeEpicId,
    setActiveEpicId,
    activeEpic,
    selectedQuickId,
    setSelectedQuickId,
    setSelectedSubItemId,
    centerMode,
    setCenterMode,
    epicBoardPopoverOpen,
    workspaceInfo,
    setQuickSessions,
    setEpicSubCollapsedMap,
    setHarnessComponents,
    setToastMessage,
    isSwitchingRepoRef,
    shadowReviewEnabled,
    autoReflectionEnabled,
    getEffectiveEpicBoard,
    getEffectiveAgentForItem,
    spawnSeparateWorktreeSession,
    appendSessionTurn,
    handleCreatePrFromWorktree,
    runAgentSessionOnBackend,
    recordHarnessReflection,
    syncWorktreeWithBackend,
    handleVerifyWorktreeWithHarness,
  } = params;

  const lastBoardMutationRevRef = useRef<number>(0);

  const fetchAndMergeEpicBoardFromBackend = async (epicId: string) => {
    if (!epicId) return;
    try {
      const res = await apiFetch(
        `${BRIDGE_BASE_URL}/api/epic/board?epic_id=${encodeURIComponent(epicId)}`
      );
      if (!res.ok) return;
      const data = await readJsonRecord(res);
      if (!data || data["status"] !== "ok" || !isJsonRecord(data["board"])) return;
      const backendBoard = data["board"];
      const backendRev = typeof backendBoard["rev"] === "number" ? backendBoard["rev"] : 0;
      const backendIntent = typeof backendBoard["intent"] === "string" ? backendBoard["intent"] : "";
      const backendEntries = parseBackendBoardEntries(backendBoard["entries"], backendRev);
      if (backendRev === 0 && !backendIntent && backendEntries.length === 0) return;
      setEpics((prev) =>
        prev.map((ep) =>
          mergeBackendBoardIntoEpic(ep, { epicId, backendRev, backendIntent, backendEntries })
        )
      );
    } catch {
      // Ignore transient network errors during board sync
    }
  };

  useEffect(() => {
    if (!stateLoaded || !activeEpicId || isSwitchingRepoRef.current) return;
    void fetchAndMergeEpicBoardFromBackend(activeEpicId);
  }, [stateLoaded, activeEpicId]);

  useEffect(() => {
    if (!stateLoaded || !epicBoardPopoverOpen || !activeEpicId) return;
    void fetchAndMergeEpicBoardFromBackend(activeEpicId);
  }, [stateLoaded, epicBoardPopoverOpen, activeEpicId]);

  // Real-time MCP board mutation sync (move_card / toggle_subtask / spawned_subagent)
  useEffect(() => {
    if (!stateLoaded) return;
    const pollMutations = async () => {
      if (document.visibilityState !== "visible" || isSwitchingRepoRef.current) return;
      try {
        const res = await apiFetch(
          `${BRIDGE_BASE_URL}/api/board/mutations?since_rev=${lastBoardMutationRevRef.current}`
        );
        if (!res.ok) return;
        const data = await readJsonRecord(res);
        if (!data) return;
        if (typeof data["rev"] === "number") {
          lastBoardMutationRevRef.current = Math.max(lastBoardMutationRevRef.current, data["rev"]);
        }
        const mutations = Array.isArray(data["mutations"]) ? data["mutations"] : [];
        if (mutations.length === 0) return;
        setEpics((prev) =>
          applyMcpBoardMutations(prev, mutations, activeEpicId, workspaceInfo.repoName)
        );
        onBoardMutations?.(mutations);
        const linkMutations = extractSessionLinkMutations(mutations);
        if (linkMutations.length > 0) {
          setEpics((prev) => applySessionLinkMutationsToEpics(prev, linkMutations));
          setQuickSessions((prev) =>
            applySessionLinkMutationsToQuickSessions(prev, linkMutations)
          );
        }
      } catch {
        // Ignore transient polling failures
      }
    };
    const timer = window.setInterval(() => void pollMutations(), 2500);
    return () => window.clearInterval(timer);
  }, [stateLoaded, activeEpicId, workspaceInfo.repoName, setEpics, setQuickSessions, isSwitchingRepoRef, onBoardMutations]);

  const syncEpicBoardEntryToBackend = (opts: {
    epicId: string;
    slot: EpicBoardSlot;
    key: string;
    summary: string;
    updatedBy?: string | undefined;
    intent?: string | undefined;
    epicBranch?: string | undefined;
    scope?: string | undefined;
  }) => {
    const cleanKey = opts.key.trim() || "epic-rule";
    const cleanSummary = opts.summary.trim();
    if (!opts.epicId || !cleanSummary) return;
    void apiFetch(`${BRIDGE_BASE_URL}/api/epic/board/upsert`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        epic_id: opts.epicId,
        slot: opts.slot,
        key: cleanKey,
        summary: cleanSummary,
        scope: opts.scope ?? "",
        updated_by: opts.updatedBy || "user",
        intent: opts.intent ?? "",
        epic_branch: opts.epicBranch ?? "",
      }),
    }).catch(() => undefined);
  };

  const applyGraduatedEntryToHarness = (
    epicId: string,
    entry: EpicBoardEntry,
    target: "guardrails" | "memory",
    verNum: number | undefined
  ) => {
    const line = `- [Epic ${epicId} / ${entry.key}] ${entry.summary}`;
    const targetLabel = target === "memory" ? "Memory" : "Guardrails";
    const verStr = verNum !== undefined ? String(verNum) : "";
    setHarnessComponents((prev) =>
      prev.map((comp) => {
        if (comp.kind !== target || comp.content.includes(line)) return comp;
        const nextContent = comp.content.trim() ? `${comp.content}\n${line}` : line;
        return {
          ...comp,
          content: nextContent,
          version: verNum ?? comp.version + 1,
          updatedBy: `Graduated from Epic ${epicId}`,
        };
      })
    );
    setToastMessage(`✓ 「${entry.key}」を Repoハーネス (${targetLabel} v${verStr}) へ昇格しました`);
  };

  const postBoardGraduate = async (
    epicId: string,
    entry: EpicBoardEntry,
    target: "guardrails" | "memory"
  ): Promise<number | null> => {
    const targetEpic = epics.find((e) => e.id === epicId);
    const intent = targetEpic ? getEffectiveEpicBoard(targetEpic).intent : "";
    await apiFetch(`${BRIDGE_BASE_URL}/api/epic/board/upsert`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        epic_id: epicId,
        slot: entry.slot,
        key: entry.key,
        summary: entry.summary,
        updated_by: entry.updatedBy || "user",
        intent,
        epic_branch: targetEpic?.epicBranch ?? "",
      }),
    });
    const res = await apiFetch(`${BRIDGE_BASE_URL}/api/epic/board/graduate`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ epic_id: epicId, key: entry.key, target, append_agents_md: false }),
    });
    const data = await readJsonRecord(res);
    if (!res.ok || !data || data["status"] !== "ok") {
      setToastMessage(`Repoハーネスへの昇格に失敗しました: ${asString(data?.["error"], `HTTP ${res.status}`)}`);
      return null;
    }
    return typeof data["version"] === "number" ? data["version"] : -1;
  };

  const handleGraduateEpicBoardEntry = async (
    epicId: string,
    entry: EpicBoardEntry,
    target: "guardrails" | "memory" = "guardrails"
  ) => {
    try {
      const ver = await postBoardGraduate(epicId, entry, target);
      if (ver === null) return;
      applyGraduatedEntryToHarness(epicId, entry, target, ver >= 0 ? ver : undefined);
    } catch (err) {
      setToastMessage(`Repoハーネスへの昇格に失敗しました: ${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const upsertEpicBoardEntry = (
    epicId: string,
    opts: {
      slot: EpicBoardSlot;
      key: string;
      summary: string;
      updatedBy: string;
      sourceSubItemId?: string | undefined;
    }
  ) => {
    const cleanKey = opts.key.trim() || "epic-rule";
    const cleanSummary = opts.summary.trim();
    if (!cleanSummary) return;
    const targetEp = epics.find((e) => e.id === epicId);
    syncEpicBoardEntryToBackend({
      epicId,
      slot: opts.slot,
      key: opts.slot === "intent" ? "intent" : cleanKey,
      summary: cleanSummary,
      updatedBy: opts.updatedBy,
      intent: opts.slot === "intent" ? cleanSummary : targetEp ? getEffectiveEpicBoard(targetEp).intent : "",
      epicBranch: targetEp?.epicBranch ?? "",
    });
    setEpics((prev) =>
      prev.map((ep) => {
        if (ep.id !== epicId) return ep;
        const currentBoard = getEffectiveEpicBoard(ep);
        const nextRev = currentBoard.rev + 1;
        let nextEntries = [...currentBoard.entries];
        if (opts.slot !== "intent") {
          const idx = nextEntries.findIndex(
            (e) => e.slot === opts.slot && e.key.toLowerCase() === cleanKey.toLowerCase()
          );
          const upserted: EpicBoardEntry = {
            key: cleanKey,
            slot: opts.slot,
            summary: cleanSummary,
            updatedBy: opts.updatedBy,
            rev: nextRev,
          };
          if (idx >= 0) nextEntries[idx] = upserted;
          else nextEntries = [upserted, ...nextEntries];
        }
        return {
          ...ep,
          updatedAtRank: Date.now(),
          sharedBoard: {
            rev: nextRev,
            intent: opts.slot === "intent" ? cleanSummary : currentBoard.intent,
            entries: nextEntries,
          },
          items: opts.sourceSubItemId
            ? ep.items.map((it) => (it.id === opts.sourceSubItemId ? { ...it, syncedBoardRev: nextRev } : it))
            : ep.items,
        };
      })
    );
  };

  const removeEpicBoardEntry = (epicId: string, slot: EpicBoardSlot, key: string) => {
    void apiFetch(`${BRIDGE_BASE_URL}/api/epic/board/remove`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ epic_id: epicId, slot, key }),
    }).catch(() => undefined);
    setEpics((prev) =>
      prev.map((ep) => {
        if (ep.id !== epicId) return ep;
        const currentBoard = getEffectiveEpicBoard(ep);
        return {
          ...ep,
          sharedBoard: {
            ...currentBoard,
            rev: currentBoard.rev + 1,
            entries: currentBoard.entries.filter((e) => !(e.slot === slot && e.key === key)),
          },
        };
      })
    );
  };

  const handleDecisionOptionClick = (item: EpicSubItem, opt: DecisionOption) => {
    if (!activeEpic) return;
    const chosenAgent = getEffectiveAgentForItem(item);
    if (opt.spawnSeparateSession) {
      void spawnSeparateWorktreeSession(activeEpic.id, [item], chosenAgent);
      return;
    }
    const itemBranch = item.worktreeBranch.trim() || activeEpic.epicBranch || workspaceInfo.currentBranch || "main";
    const turnId = appendSessionTurn(item.id, opt.label, chosenAgent, "", undefined, item.pulseDigest.blockerReason);
    if (opt.effect === "self_healed_push" || opt.id.startsWith("opt-push-heal")) {
      void handleCreatePrFromWorktree({
        title: item.title,
        branch: itemBranch,
        worktreePath: item.worktreePath,
        sessionId: item.id,
        epicId: activeEpic.id,
      });
    } else {
      void runAgentSessionOnBackend(
        item.id,
        item.title,
        chosenAgent,
        `判断方針「${opt.label}」(${opt.effect}) に従ってWorktree (${itemBranch}) の実装・検証を完了してください。`,
        activeEpic.id,
        undefined,
        { worktreeMode: item.worktreeMode, turnId }
      );
    }
    void recordHarnessReflection(
      "skills",
      "human_decision_choice",
      `「${item.title}」での判断選択をハーネスへ還流`,
      `同種タスク（${item.title.slice(0, 20)}）では「${opt.label}」の方針を優先適用する`
    );
    const decisionKey = item.prOrIssueCode || item.id;
    syncEpicBoardEntryToBackend({
      epicId: activeEpic.id,
      slot: "decision",
      key: decisionKey,
      summary: `${item.title}: 「${opt.label}」で確定`,
      updatedBy: `${decisionKey} (Human Decision)`,
      intent: getEffectiveEpicBoard(activeEpic).intent,
      epicBranch: activeEpic.epicBranch,
    });
    setEpics((prev) =>
      prev.map((ep) => {
        if (ep.id !== activeEpic.id) return ep;
        const currentBoard = getEffectiveEpicBoard(ep);
        const nextRev = currentBoard.rev + 1;
        const upsertedDecision: EpicBoardEntry = {
          key: decisionKey,
          slot: "decision",
          summary: `${item.title}: 「${opt.label}」で確定`,
          updatedBy: `${decisionKey} (Human Decision)`,
          rev: nextRev,
        };
        const filtered = currentBoard.entries.filter((e) => !(e.slot === "decision" && e.key === decisionKey));
        return {
          ...ep,
          sharedBoard: { ...currentBoard, rev: nextRev, entries: [upsertedDecision, ...filtered] },
          items: ep.items.map((it) =>
            it.id === item.id
              ? {
                  ...it,
                  assignedAgent: chosenAgent,
                  syncedBoardRev: nextRev,
                  health: "ready_for_review",
                  stateSummary: `判断反映済み (${AGENT_LABELS[chosenAgent].short}): ${opt.label}`,
                  nextActionText: "レビュー・マージ待ち",
                  pulseDigest: {
                    ...it.pulseDigest,
                    blockerReason: `判断反映済み: ${opt.label}`,
                    conclusionLines: [
                      ...it.pulseDigest.conclusionLines.slice(0, 2),
                      `「${opt.label}」の方針で反映を完了（Epic共有ボード rev#${nextRev} & Harness² へ還流済）`,
                    ],
                    options: [],
                  },
                }
              : it
          ),
        };
      })
    );
    setToastMessage(
      `✓ ${item.title}: 「${opt.label}」を反映し、Epic共有ボード（他セッションへは次ステップ境界で自動同期）とHarness²に記録しました`
    );
  };

  const handleBundleQuickSessionIntoEpic = (
    quick: QuickStandaloneSession,
    targetEpicId: string,
    options?: { stayOnOverview?: boolean | undefined; targetStage?: WorkStage | undefined }
  ) => {
    const targetEpic = epics.find((e) => e.id === targetEpicId);
    if (!targetEpic) return;
    const fallbackStage: WorkStage =
      quick.status === "done" ? "done" : quick.status === "idle" ? "todo" : "in_progress";
    const resolvedStage: WorkStage = options?.targetStage ?? quick.stage ?? fallbackStage;
    const currentBoard = getEffectiveEpicBoard(targetEpic);
    const nextRev = currentBoard.rev + 1;
    const maxNum = targetEpic.items.reduce((max, it) => {
      const m = it.prOrIssueCode.match(/^#(\d+)$/);
      return m ? Math.max(max, Number(m[1])) : max;
    }, 0);
    const preservedCode = quick.prOrIssueCode?.trim();
    const newCode = preservedCode || `#${maxNum + 1}`;
    const wasFocused = centerMode === "focus_card" && selectedQuickId === quick.id;
    const newSubItem = buildBundledSubItem(quick, {
      newCode,
      repoName: workspaceInfo.repoName,
      resolvedStage,
      nextRev,
    });
    const bundledContract: EpicBoardEntry = {
      key: newCode,
      slot: "contract",
      summary: [quick.title, quick.pulseDigest.conclusionLines[0] || quick.summary].filter(Boolean).join(": "),
      updatedBy: `${newCode} (単発セッション合流)`,
      rev: nextRev,
    };
    syncEpicBoardEntryToBackend({
      epicId: targetEpicId,
      slot: "contract",
      key: newCode,
      summary: bundledContract.summary,
      updatedBy: bundledContract.updatedBy,
      intent: currentBoard.intent,
      epicBranch: targetEpic.epicBranch,
    });
    setEpics((prev) =>
      applyBundledSubItemToEpics(prev, {
        targetEpicId,
        nextRev,
        newCode,
        quickTitle: quick.title,
        bundledContract,
        newSubItem,
        getEffectiveEpicBoard,
      })
    );
    const targetUi = resolveBundleTargetUi(options, wasFocused, quick.id);
    setQuickSessions((prev) => prev.filter((q) => q.id !== quick.id));
    setEpicSubCollapsedMap((prev) => ({ ...prev, [targetEpicId]: false }));
    setSelectedQuickId(null);
    setSelectedSubItemId(targetUi.subItemId);
    if (!targetUi.stay) {
      setActiveEpicId(targetEpicId);
      setCenterMode(targetUi.mode);
    }
    setToastMessage(`✓ 単発セッション「${quick.title}」を [${targetEpic.name}] Epicへ束ねました`);
  };

  const handleMoveSubItemBetweenEpics = (fromEpicId: string, itemId: string, toEpicId: string) => {
    if (fromEpicId === toEpicId) return;
    const fromEpic = epics.find((e) => e.id === fromEpicId);
    const toEpic = epics.find((e) => e.id === toEpicId);
    const movingItem = fromEpic?.items.find((i) => i.id === itemId);
    if (!fromEpic || !toEpic || !movingItem) return;
    setEpics((prev) =>
      prev.map((ep) => {
        if (ep.id === fromEpicId) return { ...ep, items: ep.items.filter((i) => i.id !== itemId) };
        if (ep.id === toEpicId) return { ...ep, items: [...ep.items, movingItem] };
        return ep;
      })
    );
    setEpicSubCollapsedMap((prev) => ({ ...prev, [toEpicId]: false }));
    setToastMessage(`✓ セッション「${movingItem.title}」を [${fromEpic.name}] から [${toEpic.name}] へ移動しました`);
  };

  const handleReorderEpicTiles = (draggedEpicId: string, targetEpicId: string) => {
    if (draggedEpicId === targetEpicId) return;
    setEpics((prev) => {
      const fromIdx = prev.findIndex((e) => e.id === draggedEpicId);
      const toIdx = prev.findIndex((e) => e.id === targetEpicId);
      if (fromIdx === -1 || toIdx === -1) return prev;
      const next = [...prev];
      const [moved] = next.splice(fromIdx, 1);
      if (!moved) return prev;
      next.splice(toIdx, 0, moved);
      return next;
    });
  };

  const handleMoveSubItemOnKanban = (
    epicId: string,
    itemId: string,
    targetStage: WorkStage,
    beforeItemId?: string
  ) => {
    const triggerKanbanStageSideEffect = (existingItem: EpicSubItem, stageChanged: boolean) => {
      if (!stageChanged) return;
      if (targetStage === "in_progress") {
        void syncWorktreeWithBackend(
          existingItem.id,
          existingItem.title,
          epicId,
          existingItem.worktreePath
        );
      } else if (targetStage === "in_review" && (shadowReviewEnabled || autoReflectionEnabled)) {
        void handleVerifyWorktreeWithHarness({
          sessionId: existingItem.id,
          title: existingItem.title,
          branch: existingItem.worktreeBranch,
          worktreePath: existingItem.worktreePath,
          epicId,
          silentToast: true,
        });
      }
    };
    const existingItem = epics.find((e) => e.id === epicId)?.items.find((i) => i.id === itemId);
    if (!existingItem) return;
    const evaluation = evaluateKanbanDrop({ existing: existingItem, targetLane: targetStage });
    if (!evaluation.accepted || !evaluation.updatedItem) {
      if (evaluation.toastMessage) setToastMessage(evaluation.toastMessage);
      return;
    }
    const updatedItem = evaluation.updatedItem;
    const prevStage: WorkStage = resolveSubItemStage(existingItem);
    const stageChanged = prevStage !== targetStage;
    triggerKanbanStageSideEffect(existingItem, stageChanged);
    setEpics((prev) =>
      prev.map((ep) => {
        if (ep.id !== epicId) return ep;
        if (!ep.items.some((i) => i.id === itemId)) return ep;
        const without = ep.items.filter((i) => i.id !== itemId);
        const insertIdx = beforeItemId && beforeItemId !== itemId
          ? without.findIndex((i) => i.id === beforeItemId)
          : -1;
        if (insertIdx !== -1) without.splice(insertIdx, 0, updatedItem);
        else without.push(updatedItem);
        return {
          ...ep,
          stage: computeEpicStageFromItems(without),
          updatedAtRank: Date.now(),
          items: without,
        };
      })
    );
    if (evaluation.toastMessage) {
      setToastMessage(evaluation.toastMessage);
    }
  };

  const handleMarkPrReady = (changeId: string) => {
    let targetTitle = "PR";
    let targetBranch = "";
    for (const ep of epics) {
      const chg = ep.changes.find((c) => c.id === changeId);
      if (!chg) continue;
      targetTitle = chg.repoAndPr || chg.title;
      const matched = ep.items.find((it) => `chg-${it.id}` === chg.id || it.title === chg.title);
      targetBranch = matched?.worktreeBranch || chg.repoAndPr || chg.id;
      break;
    }
    setEpics((prev) =>
      prev.map((ep) => ({
        ...ep,
        changes: ep.changes.map((c) =>
          c.id === changeId ? { ...c, ciStatus: "passed", ciStatusLabel: "Ready完了", readyMarked: true } : c
        ),
      }))
    );
    if (targetBranch) {
      apiFetch(`${BRIDGE_BASE_URL}/api/worktree/pr-ready`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ branch: targetBranch }),
      }).catch(() => {});
    }
    setToastMessage(`✓ ${targetTitle} をレビュー準備完了 (Ready for Review) に変更しました`);
  };

  return {
    fetchAndMergeEpicBoardFromBackend,
    syncEpicBoardEntryToBackend,
    handleGraduateEpicBoardEntry,
    upsertEpicBoardEntry,
    removeEpicBoardEntry,
    handleDecisionOptionClick,
    handleBundleQuickSessionIntoEpic,
    handleMoveSubItemBetweenEpics,
    handleReorderEpicTiles,
    handleMoveSubItemOnKanban,
    handleMarkPrReady,
  };
}
