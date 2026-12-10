import { BRIDGE_BASE_URL, apiFetch } from "./api";
import { settleEpicItemOnLinkedWork, settleQuickOnLinkedWork } from "./sessionStatus";
import { syncEnvironmentModelCatalog, type EnvModelInput } from "./modelCatalog";
import {
  getPrimaryIssueNumber,
  resolveLinkedIssues,
  withLinkedIssue,
  withRefreshedLinkedIssue,
  type SessionLinkFields,
} from "./sessionLinks";
import {
  asNumber,
  asString,
  filterArray,
  isHarnessLessonItem,
  isJsonRecord,
  readJsonRecord,
} from "./workspaceGuards";
import type {
  LinkedIssueInfo,
  AgentKind,
  ChangePrItem,
  DecisionOption,
  EpicGroup,
  EpicSubItem,
  HarnessComponentItem,
  HarnessPpcRunResult,
  QuickStandaloneSession,
  ReasoningEffort,
  SessionLogEntry,
  WorktreeFileStat,
} from "../types/kanban";
import { isPrAutopilotEngaged } from "./prAutopilotGuards";

export interface SyncedPrItem {
  id?: string | undefined;
  code?: string | undefined;
  title?: string | undefined;
  branch?: string | undefined;
  hasConflicts?: boolean | undefined;
}

export interface SyncedIssueItem {
  id?: string | undefined;
  number?: number | undefined;
  code?: string | undefined;
  title?: string | undefined;
  body?: string | undefined;
  url?: string | undefined;
  labels?: string[] | undefined;
  state?: string | undefined;
  branch?: string | undefined;
}

export interface LiveWorktreeEntry {
  path: string;
  branch: string;
  additions: number;
  deletions: number;
  modified_files: string[];
  file_stats?: WorktreeFileStat[] | undefined;
  has_conflicts: boolean;
}

export function isSyncedPrItem(value: unknown): value is SyncedPrItem {
  return isJsonRecord(value);
}

export function isSyncedIssueItem(value: unknown): value is SyncedIssueItem {
  return isJsonRecord(value);
}

export function isLiveWorktreeEntry(value: unknown): value is LiveWorktreeEntry {
  return (
    isJsonRecord(value) &&
    typeof value["path"] === "string" &&
    typeof value["branch"] === "string"
  );
}

function mergePrsIntoChanges(
  existing: ChangePrItem[],
  syncedPrs: SyncedPrItem[],
  repoName: string
): ChangePrItem[] {
  const next = [...existing];
  for (const pr of syncedPrs) {
    const cid = pr.id || `chg-gh-${pr.code || pr.branch}`;
    const exists = next.some((c) => c.id === cid || (pr.branch && c.repoAndPr.includes(pr.branch)));
    if (exists) continue;
    next.push({
      id: cid,
      title: pr.title || pr.branch || "Pull Request",
      repoAndPr: `${repoName} (${pr.branch || pr.code || "main"})`,
      ciStatus: pr.hasConflicts ? "failed" : "passed",
      ciStatusLabel: pr.hasConflicts ? "コンフリクトあり" : "GitHub PR同期済",
      readyMarked: !pr.hasConflicts,
    });
  }
  return next;
}

function resolveSyncedIssueNumber(iss: SyncedIssueItem, fallbackId: string): number | undefined {
  if (typeof iss.number === "number" && Number.isSafeInteger(iss.number) && iss.number > 0) {
    return iss.number;
  }
  const codeMatch = iss.code?.match(/^#(\d+)$/) ?? fallbackId.match(/^gh-issue-(\d+)$/);
  if (!codeMatch || !codeMatch[1]) return undefined;
  const parsed = Number(codeMatch[1]);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function syncedIssueLatest(iss: SyncedIssueItem) {
  return {
    ...(iss.url ? { url: iss.url } : {}),
    ...(iss.state ? { state: iss.state } : {}),
    ...(iss.body !== undefined ? { body: iss.body } : {}),
    ...(iss.labels ? { labels: iss.labels } : {}),
  };
}

function toSyncedLinkedIssue(iss: SyncedIssueItem, number: number): LinkedIssueInfo {
  return { number, url: iss.url ?? "", state: iss.state ?? "OPEN", ...syncedIssueLatest(iss) };
}

/**
 * 同期で得た Issue の最新の状態を、紐付け済みの Issue に反映する。id / コードだけで対応づいた
 * Issue 起点のカードで紐付けがまだなければ（adopt が true のとき）主の Issue として持たせる。
 */
function adoptAndRefreshSyncedIssue<T extends SessionLinkFields>(
  session: T,
  iss: SyncedIssueItem,
  issueNumber: number | undefined,
  adopt = true
): T {
  if (issueNumber === undefined) return session;
  const adopted =
    adopt && resolveLinkedIssues(session).length === 0
      ? withLinkedIssue(session, toSyncedLinkedIssue(iss, issueNumber), "issue_start")
      : session;
  return withRefreshedLinkedIssue(adopted, { number: issueNumber, ...syncedIssueLatest(iss) });
}

/** セッション名は主の Issue のタイトルにだけ追従する。複数紐付けのとき、他の Issue の同期で名前が入れ替わらないようにする。 */
function titleFor(
  session: SessionLinkFields & { title: string },
  iss: SyncedIssueItem,
  issueNumber: number | undefined
): string {
  const primary = getPrimaryIssueNumber(session);
  const followsIssue = issueNumber === undefined || primary === undefined || primary === issueNumber;
  return followsIssue && iss.title?.trim() ? iss.title : session.title;
}

function isSyncedIssueClosed(iss: SyncedIssueItem): boolean {
  return iss.state?.toUpperCase() === "CLOSED";
}

export function buildSyncedIssueSubItem(
  iss: SyncedIssueItem,
  iid: string,
  issueNumber: number | undefined,
  opts: {
    indexFallback: number;
    repoName: string;
    defaultWorkerAgent: AgentKind;
    defaultWorkerModelId: string;
    defaultWorkerEffort: ReasoningEffort;
  }
): EpicSubItem {
  const code = iss.code || `#${opts.indexFallback}`;
  const title = iss.title || "GitHub Issue";
  const isClosed = isSyncedIssueClosed(iss);
  const branch = iss.branch || (issueNumber ? `feat/issue-${issueNumber}` : `feat/${iid}`);
  return {
    id: iid,
    prOrIssueCode: code,
    ...(issueNumber ? withLinkedIssue({}, toSyncedLinkedIssue(iss, issueNumber), "issue_start") : {}),
    title,
    repo: opts.repoName || "workspace",
    stage: isClosed ? "done" : "todo",
    stateSummary: isClosed ? "GitHub Issue クローズ済" : "GitHub Issue 未着手",
    nextActionText: "Worktreeを起動して着手",
    health: "ready_for_review",
    worktreeBranch: branch,
    additions: 0,
    deletions: 0,
    assignedAgent: opts.defaultWorkerAgent,
    modelId: opts.defaultWorkerModelId,
    effort: opts.defaultWorkerEffort,
    updatedAtRank: Date.now(),
    createdAtRank: Date.now(),
    dateGroup: "今日",
    pulseDigest: {
      conclusionLines: [`GitHub Issue (${code}): ${iss.title || ""}`],
      blockerReason: isClosed ? "クローズ済" : "未着手",
      options: [],
    },
  };
}

function findMatchingSubItemIndex(
  items: EpicSubItem[],
  iss: SyncedIssueItem,
  iid: string,
  issueNumber: number | undefined
): number {
  return items.findIndex(
    (it) =>
      (issueNumber !== undefined && resolveLinkedIssues(it).some((i) => i.number === issueNumber)) ||
      it.id === iid ||
      (iss.code && it.prOrIssueCode === iss.code)
  );
}

function applySyncedIssueToSubItem(
  cur: EpicSubItem,
  iss: SyncedIssueItem,
  issueNumber: number | undefined
): EpicSubItem {
  const refreshed = adoptAndRefreshSyncedIssue(cur, iss, issueNumber);
  const settled = settleEpicItemOnLinkedWork({
    ...refreshed,
    title: titleFor(refreshed, iss, issueNumber),
  });
  return settled.stage === "done" && settled.stateSummary === "GitHub Issue 未着手"
    ? { ...settled, stateSummary: "GitHub Issue クローズ済" }
    : settled;
}

function mergeIssuesIntoItems(
  existing: EpicSubItem[],
  syncedIssues: SyncedIssueItem[]
): EpicSubItem[] {
  const next = [...existing];
  for (const iss of syncedIssues) {
    const iid = iss.id || `iss-${iss.code || Date.now()}`;
    const issueNumber = resolveSyncedIssueNumber(iss, iid);
    const idx = findMatchingSubItemIndex(next, iss, iid, issueNumber);
    const cur = idx >= 0 ? next[idx] : undefined;
    if (cur) {
      next[idx] = applySyncedIssueToSubItem(cur, iss, issueNumber);
    }
  }
  return next;
}

function matchesSyncedIssue(qs: QuickStandaloneSession, iss: SyncedIssueItem): boolean {
  const iid = iss.id || "";
  const num = resolveSyncedIssueNumber(iss, iid);
  return (
    (num !== undefined && resolveLinkedIssues(qs).some((i) => i.number === num)) ||
    Boolean(iid && qs.id === iid) ||
    Boolean(iss.code && qs.prOrIssueCode === iss.code)
  );
}

/** 紐付いた Issue すべてを更新する。Epic の子セッションと同じく、一致した同期結果を順にすべて適用する。 */
export function syncLinkedIssuesInQuickSessions(
  quickSessions: QuickStandaloneSession[],
  syncedIssues: SyncedIssueItem[]
): QuickStandaloneSession[] {
  if (syncedIssues.length === 0) return quickSessions;
  return quickSessions.map((qs) => {
    const matches = syncedIssues.filter((iss) => matchesSyncedIssue(qs, iss));
    if (matches.length === 0) return qs;
    return matches.reduce((cur, iss) => {
      const num = resolveSyncedIssueNumber(iss, iss.id || "");
      const refreshed = adoptAndRefreshSyncedIssue(cur, iss, num, false);
      return settleQuickOnLinkedWork({ ...refreshed, title: titleFor(refreshed, iss, num) });
    }, qs);
  });
}

export function mergeGitHubItemsIntoEpic(
  ep: EpicGroup,
  opts: {
    syncedPrs: SyncedPrItem[];
    syncedIssues: SyncedIssueItem[];
    repoName: string;
    defaultWorkerAgent: AgentKind;
    defaultWorkerModelId: string;
    defaultWorkerEffort: ReasoningEffort;
  }
): EpicGroup {
  return {
    ...ep,
    changes: mergePrsIntoChanges(ep.changes, opts.syncedPrs, opts.repoName),
    items: mergeIssuesIntoItems(ep.items, opts.syncedIssues),
  };
}

export function collectAutoHealTargets(
  epics: EpicGroup[],
  liveWorktrees: LiveWorktreeEntry[],
  autoSelfHealEnabled: boolean
): Array<{
  targetId: string;
  title: string;
  branch: string;
  originalWorker: AgentKind;
  epicId: string;
}> {
  if (!autoSelfHealEnabled) return [];
  const targets: Array<{
    targetId: string;
    title: string;
    branch: string;
    originalWorker: AgentKind;
    epicId: string;
  }> = [];
  for (const ep of epics) {
    for (const it of ep.items) {
      const matched = liveWorktrees.find(
        (wt) => wt.branch === it.worktreeBranch || (it.worktreePath && wt.path === it.worktreePath)
      );
      // PR 自動対応中のセッションは、そのセッション自身のエージェントが直すので別の修復セッションを起動しない。
      if (matched?.has_conflicts && !isPrAutopilotEngaged(it)) {
        targets.push({
          targetId: it.id,
          title: it.title,
          branch: matched.branch,
          originalWorker: it.assignedAgent,
          epicId: ep.id,
        });
      }
    }
  }
  return targets;
}

export function applyVerifyDataToSubItem(
  it: EpicSubItem,
  data: Record<string, unknown>,
  opts: {
    findings: string[];
    passed: boolean;
    shadowLabel: string;
    shadowFixOption: DecisionOption | null;
    verifyEntry: SessionLogEntry;
  }
): EpicSubItem {
  const modifiedFiles = Array.isArray(data["modifiedFiles"])
    ? data["modifiedFiles"].filter((f): f is string => typeof f === "string")
    : it.modifiedFiles;
  const nextHealth = data["hasConflicts"]
    ? "draft_conflict"
    : opts.passed
      ? "ready_for_review"
      : it.health;
  const nextOptions = opts.shadowFixOption
    ? [opts.shadowFixOption, ...it.pulseDigest.options.filter((o) => !o.id.startsWith("opt-shadow-fix-"))]
    : it.pulseDigest.options;
  return {
    ...it,
    additions: typeof data["additions"] === "number" ? data["additions"] : it.additions,
    deletions: typeof data["deletions"] === "number" ? data["deletions"] : it.deletions,
    modifiedFiles,
    health: nextHealth,
    pulseDigest: {
      ...it.pulseDigest,
      conclusionLines: opts.findings.length > 0 ? opts.findings : it.pulseDigest.conclusionLines,
      blockerReason: opts.passed
        ? "Harness² 検証通過・レビュー可能"
        : `Harness² / ${opts.shadowLabel}監査で要確認項目あり`,
      options: nextOptions,
    },
    sessionLogs: [...(it.sessionLogs ?? []), opts.verifyEntry],
  };
}

export function applyVerifyDataToQuickSession(
  qs: QuickStandaloneSession,
  data: Record<string, unknown>,
  opts: {
    findings: string[];
    passed: boolean;
    shadowLabel: string;
    shadowFixOption: DecisionOption | null;
    verifyEntry: SessionLogEntry;
  }
): QuickStandaloneSession {
  const modifiedFiles = Array.isArray(data["modifiedFiles"])
    ? data["modifiedFiles"].filter((f): f is string => typeof f === "string")
    : qs.modifiedFiles;
  const nextOptions = opts.shadowFixOption
    ? [opts.shadowFixOption, ...qs.pulseDigest.options.filter((o) => !o.id.startsWith("opt-shadow-fix-"))]
    : qs.pulseDigest.options;
  const summary = opts.passed
    ? `Harness² 検証PASS (+${asNumber(data["additions"], 0)} -${asNumber(data["deletions"], 0)})`
    : "Harness² 検証で競合・差分警告を検出";
  return {
    ...qs,
    status: opts.passed ? "idle" : "needs_decision",
    additions: typeof data["additions"] === "number" ? data["additions"] : qs.additions,
    deletions: typeof data["deletions"] === "number" ? data["deletions"] : qs.deletions,
    modifiedFiles,
    summary,
    pulseDigest: {
      ...qs.pulseDigest,
      conclusionLines: opts.findings.length > 0 ? opts.findings : qs.pulseDigest.conclusionLines,
      blockerReason: opts.passed ? "Harness² 検証通過" : `Harness² / ${opts.shadowLabel}監査で要確認項目あり`,
      options: nextOptions,
    },
    sessionLogs: [...(qs.sessionLogs ?? []), opts.verifyEntry],
  };
}

export function applySelfHealToEpics(
  prev: EpicGroup[],
  opts: {
    targetEpicId: string;
    targetId: string;
    changeId?: string | undefined;
    branch: string;
    autoPushAfterHeal: boolean;
    healerShort: string;
    conclusionLines: string[];
    fixedSummary: string;
  }
): EpicGroup[] {
  return prev.map((ep) => {
    if (ep.id !== opts.targetEpicId) return ep;
    return {
      ...ep,
      updatedAtRank: Date.now(),
      items: ep.items.map((it) => {
        const matches =
          it.id === opts.targetId || `chg-${it.id}` === opts.changeId || it.worktreeBranch === opts.branch;
        if (!matches) return it;
        return {
          ...it,
          health: opts.autoPushAfterHeal ? "ready_for_review" : "needs_decision",
          stateSummary: opts.autoPushAfterHeal
            ? `Self-Heal & 自動Push完了 (${opts.healerShort})`
            : `Self-Heal完了 (${opts.healerShort}) — Push承認待ち`,
          nextActionText: opts.autoPushAfterHeal ? "レビュー・マージ待ち" : "修復Diffを承認してPush",
          pulseDigest: {
            conclusionLines: opts.conclusionLines,
            blockerReason: opts.autoPushAfterHeal
              ? "自動修復パッチのリモートPR反映（自動Push）完了"
              : "自動修復パッチのリモートPR反映（Push）承認待ち",
            options: opts.autoPushAfterHeal
              ? []
              : [
                  { id: `opt-push-heal-${Date.now()}`, label: "修復Diffを承認してPRを更新 (Ready)", effect: "self_healed_push", recommended: true },
                  { id: `opt-retry-heal-${Date.now()}`, label: "別アプローチで再修復させる", effect: "retry_heal" },
                ],
          },
          sessionLogs: [
            ...(it.sessionLogs ?? []),
            { id: `${it.id}-heal-${Date.now()}`, role: "assistant", timestamp: "Self-Healing PR", content: opts.fixedSummary },
          ],
        };
      }),
      changes: ep.changes.map((c) =>
        c.id === opts.changeId || c.id === `chg-${opts.targetId}`
          ? { ...c, ciStatus: "passed", ciStatusLabel: `Self-Healed (${opts.healerShort})` }
          : c
      ),
    };
  });
}

async function pollSessionUntilDone(sessionId: string, maxWaitMs: number): Promise<void> {
  const deadline = Date.now() + maxWaitMs;
  while (Date.now() < deadline) {
    try {
      const res = await apiFetch(
        `${BRIDGE_BASE_URL}/api/session/stream/${encodeURIComponent(sessionId)}?since=0&include_git=0`
      );
      const data = await readJsonRecord(res);
      const st = data?.["status"];
      if (st === "completed" || st === "failed" || st === "idle") return;
    } catch {
      return;
    }
    await new Promise((r) => window.setTimeout(r, 1200));
  }
}

function buildPpcRunResult(
  evalData: Record<string, unknown>,
  runId: string,
  taskTitle: string
): HarnessPpcRunResult {
  const lesson = isHarnessLessonItem(evalData["lesson"]) ? evalData["lesson"] : undefined;
  return {
    runId: asString(evalData["runId"], runId),
    taskTitle: asString(evalData["taskTitle"], taskTitle),
    winningCandidateId: asString(evalData["winningCandidateId"]),
    composedSummary: asString(evalData["composedSummary"]),
    candidates: filterArray(
      evalData["candidates"],
      (c): c is HarnessPpcRunResult["candidates"][number] =>
        isJsonRecord(c) && (typeof c["id"] === "string" || typeof c["candidateId"] === "string")
    ),
    conclusionLines: Array.isArray(evalData["conclusionLines"])
      ? evalData["conclusionLines"].filter((l): l is string => typeof l === "string")
      : [],
    lesson: lesson ?? {
      id: `ppc-${Date.now()}`,
      targetComponent: "skills",
      triggerSource: "ppc",
      summary: asString(evalData["composedSummary"]),
      appliedPatch: `「${taskTitle}」ではProbe A最小差分＋Probe B境界値検証を合成適用`,
      createdAt: "",
    },
  };
}

export async function runTwoPhasePpc(opts: {
  taskId: string;
  taskTitle: string;
  baseBranch: string;
}): Promise<{ ok: true; result: HarnessPpcRunResult } | { ok: false; error: string }> {
  const startRes = await apiFetch(`${BRIDGE_BASE_URL}/api/harness/ppc-start`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ task_id: opts.taskId, task_title: opts.taskTitle, base_branch: opts.baseBranch }),
  });
  const startData = await readJsonRecord(startRes);
  if (!startRes.ok || !startData || startData["status"] !== "ok") {
    return { ok: false, error: asString(startData?.["error"], `HTTP ${startRes.status}`) };
  }
  const runId = asString(startData["runId"], `ppc-${Date.now()}`);
  const rawCands = Array.isArray(startData["candidates"]) ? startData["candidates"].filter(isJsonRecord) : [];
  const candidateSessionIds = await Promise.all(
    rawCands.map(async (cand, idx) => {
      const cid = asString(cand["candidateId"] ?? cand["id"], `probe-${idx + 1}`);
      const sid = `${runId}-${cid}`;
      await apiFetch(`${BRIDGE_BASE_URL}/api/session/run`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          session_id: sid,
          agent: asString(cand["agent"], "claude_code"),
          prompt: asString(cand["prompt"], opts.taskTitle),
          worktree_path: asString(cand["worktreePath"]),
          branch: asString(cand["worktreeBranch"]),
        }),
      }).catch(() => undefined);
      return sid;
    })
  );
  if (candidateSessionIds.length > 0) {
    await Promise.all(candidateSessionIds.map((sid) => pollSessionUntilDone(sid, 25000)));
  }
  const evalRes = await apiFetch(`${BRIDGE_BASE_URL}/api/harness/ppc-evaluate`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ run_id: runId, task_title: opts.taskTitle, cleanup_loser: true, candidates: rawCands }),
  });
  const evalData = await readJsonRecord(evalRes);
  if (!evalRes.ok || !evalData || evalData["status"] !== "ok") {
    return { ok: false, error: asString(evalData?.["error"], `HTTP ${evalRes.status}`) };
  }
  return { ok: true, result: buildPpcRunResult(evalData, runId, opts.taskTitle) };
}

export async function rescanToolchainsAndCatalog(): Promise<boolean> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/toolchains/rescan`, { method: "POST" });
  const data = await readJsonRecord(res);
  if (!res.ok || !data) return false;
  const models = filterArray(
    data["models"],
    (m): m is EnvModelInput => isJsonRecord(m) && typeof m["id"] === "string"
  );
  syncEnvironmentModelCatalog(models);
  return true;
}

export function resolvePpcTargetTask(opts: {
  centerMode: import("../types/kanban").CenterMode;
  focusedSubItem: EpicSubItem | null;
  activeEpic: EpicGroup | undefined;
  activeQuickSession: QuickStandaloneSession | null;
}): { taskId: string; taskTitle: string } {
  const target = opts.centerMode === "focus_card" ? opts.focusedSubItem : undefined;
  const firstItem = opts.activeEpic?.items[0];
  const candidate = target ?? firstItem;
  if (candidate) return { taskId: candidate.id, taskTitle: candidate.title };
  if (opts.activeQuickSession) {
    return { taskId: opts.activeQuickSession.id, taskTitle: opts.activeQuickSession.title };
  }
  return {
    taskId: opts.activeEpic?.id ?? "task-ppc",
    taskTitle: opts.activeEpic?.name ?? "並列Worktree最適化タスク",
  };
}

function buildShadowVerifyText(
  rawSummary: unknown,
  shadowReviewEnabled: boolean,
  shadowLabel: string,
  cleanPass: boolean
): string {
  if (typeof rawSummary === "string" && rawSummary) return `\n• ${rawSummary}`;
  if (!shadowReviewEnabled) return "";
  const statusText = cleanPass
    ? "Guardrails・境界条件のサイレント監査PASS"
    : "境界条件・差分の要確認箇所を検出し1クリック修正候補を追加";
  return `\n• [Shadow Review: ${shadowLabel}] ${statusText}`;
}

function buildShadowFixOption(
  rawFix: unknown,
  shadowLabel: string,
  needsFix: boolean
): DecisionOption | null {
  if (!needsFix) return null;
  const fixEffect = typeof rawFix === "string" && rawFix ? rawFix : "shadow_review_autofix";
  return {
    id: `opt-shadow-fix-${Date.now()}`,
    label: `${shadowLabel}監査指摘を自動修正して適用`,
    effect: fixEffect,
    recommended: true,
  };
}

export function buildVerifyArtifacts(
  data: Record<string, unknown>,
  opts: {
    sessionId?: string | undefined;
    shadowReviewEnabled: boolean;
    shadowLabel: string;
  }
): {
  findings: string[];
  passed: boolean;
  lesson: import("../types/kanban").HarnessLessonItem | undefined;
  verifyEntry: SessionLogEntry;
  shadowFixOption: DecisionOption | null;
} {
  const findings = Array.isArray(data["findings"])
    ? data["findings"].filter((f): f is string => typeof f === "string")
    : [];
  const shadowPassed =
    typeof data["shadowReviewPassed"] === "boolean" ? data["shadowReviewPassed"] : true;
  const passed = Boolean(data["passed"]) && shadowPassed;
  const hasConflicts = Boolean(data["hasConflicts"]);
  const lesson = isHarnessLessonItem(data["lesson"]) ? data["lesson"] : undefined;
  const shadowText = buildShadowVerifyText(
    data["shadowReviewSummary"],
    opts.shadowReviewEnabled,
    opts.shadowLabel,
    passed && !hasConflicts
  );
  const lessonNote = lesson
    ? `\n• [${lesson.targetComponent}] へ学習ルールを自動還流: ${lesson.appliedPatch}`
    : "";
  const verifyEntry: SessionLogEntry = {
    id: `${opts.sessionId}-hverify-${Date.now()}`,
    role: "assistant",
    timestamp: "",
    content: `Harness² Worktree検証 (${passed ? "PASS" : "要確認"}):\n• ${findings.join("\n• ")}${shadowText}${lessonNote}`,
  };
  const shadowFixOption = buildShadowFixOption(
    data["shadowReviewFixPrompt"],
    opts.shadowLabel,
    opts.shadowReviewEnabled && (!passed || hasConflicts)
  );
  return { findings, passed, lesson, verifyEntry, shadowFixOption };
}

export function appendPpcLessonToHarness(
  prev: HarnessComponentItem[],
  patchText: string
): HarnessComponentItem[] {
  return prev.map((c) =>
    c.kind === "skills"
      ? {
          ...c,
          content: `${c.content.trimEnd()}\n• ${patchText}`,
          version: c.version + 1,
          updatedBy: "Harness² Propose-Probe-Compose",
        }
      : c
  );
}
