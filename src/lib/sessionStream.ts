import type {
  AgentKind,
  PendingApprovalItem,
  SessionLogEntry,
  WorktreeFileStat,
} from "../types/kanban";

export interface ResumableSessionLike {
  agent?: AgentKind | undefined;
  assignedAgent?: AgentKind | undefined;
  externalSessionId?: string | undefined;
  externalSessionAgent?: AgentKind | undefined;
  externalSessionIds?: Partial<Record<AgentKind, string>> | undefined;
  modifiedFiles?: string[] | undefined;
  sessionLogs?: SessionLogEntry[] | undefined;
}

export interface LeadingModelMentionResult {
  targetAgent?: AgentKind | undefined;
  cleanedPrompt: string;
  mentionTag?: string | undefined;
}

export function parseLeadingModelMention(rawPrompt: string): LeadingModelMentionResult {
  const trimmedStart = rawPrompt.trimStart();
  const match = trimmedStart.match(/^@(codex|claude|gemini|agy)(?=\s|$)[ \t]*/i);
  const rawTag = match?.[1];
  if (!match || !rawTag) {
    return { cleanedPrompt: rawPrompt };
  }
  const tagName = rawTag.toLowerCase();
  const targetAgent: AgentKind =
    tagName === "codex"
      ? "codex"
      : tagName === "claude"
      ? "claude_code"
      : "antigravity";
  return {
    targetAgent,
    cleanedPrompt: trimmedStart.slice(match[0].length).trimStart(),
    mentionTag: `@${tagName}`,
  };
}

function isManagedTurn(entry: SessionLogEntry): boolean {
  return entry.role === "user" && (entry.managedRun === true || /-(?:orch|goal)-\d+$/.test(entry.id));
}

export function isAssistantReplyEntry(entry: SessionLogEntry): boolean {
  return entry.role === "assistant" &&
    (!entry.eventKind || entry.eventKind === "agent_message") &&
    !entry.isError &&
    // Workspace history stores the post-run Harness² verification as assistant text.
    !/-hverify-\d+$/.test(entry.id) &&
    !entry.content.startsWith("[Handoff ");
}

export function isResumeSessionNotFoundText(text?: string): boolean {
  if (!text) return false;
  return /no conversation found with session id|no rollout found for thread id|no session found (?:with|for) (?:session )?id|thread\/resume failed|session not found/i.test(
    text
  );
}

function isResumeNotFoundEntry(entry: SessionLogEntry): boolean {
  const isErr =
    entry.isError ||
    entry.eventKind === "stderr_line" ||
    entry.eventKind === "turn_failed";
  return isErr && isResumeSessionNotFoundText(entry.content);
}

function hasToolCommandBeforeError(
  recent: SessionLogEntry[],
  errIndex: number,
  extId: string
): boolean {
  for (let j = errIndex - 1; j >= 0; j--) {
    const prev = recent[j];
    if (!prev || prev.role === "user") break;
    if (prev.eventKind === "tool_call" && prev.toolCommand?.includes(extId)) {
      return true;
    }
  }
  return false;
}

function hasBrokenResumeError(
  logs: SessionLogEntry[] | undefined,
  extId: string
): boolean {
  if (!logs || logs.length === 0 || !extId) return false;
  const recent = logs.slice(-24);
  for (let i = 0; i < recent.length; i++) {
    const entry = recent[i];
    if (!entry || entry.managedRun || !isResumeNotFoundEntry(entry)) continue;
    if (entry.content.includes(extId) || hasToolCommandBeforeError(recent, i, extId)) {
      return true;
    }
  }
  return false;
}

function findLastUserTurn(logs: SessionLogEntry[]): SessionLogEntry | undefined {
  for (let i = logs.length - 1; i >= 0; i--) {
    const entry = logs[i];
    if (entry?.role === "user") return entry;
  }
  return undefined;
}

function resolveLegacyExternalSessionId(
  session: ResumableSessionLike,
  targetAgent: AgentKind,
  afterManagedTurn: boolean
): string | undefined {
  // There is no way to distinguish a legacy ID from the managed worker's ID.
  if (afterManagedTurn) return undefined;
  const legacyId = session.externalSessionId?.trim();
  const ownerAgent = session.externalSessionAgent ?? session.agent ?? session.assignedAgent;
  if (!legacyId || ownerAgent !== targetAgent) return undefined;
  return hasBrokenResumeError(session.sessionLogs, legacyId) ? undefined : legacyId;
}

export function resolveExternalSessionIdForAgent(
  session: ResumableSessionLike | undefined,
  targetAgent: AgentKind
): string | undefined {
  if (!session) return undefined;
  const lastUserTurn = findLastUserTurn(session.sessionLogs ?? []);
  const afterManagedTurn = Boolean(lastUserTurn && isManagedTurn(lastUserTurn));
  // Older workspace state could have saved the worker ID after this turn.
  if (afterManagedTurn && !lastUserTurn?.managedRun) return undefined;
  const scopedId = session.externalSessionIds?.[targetAgent]?.trim();
  if (scopedId) {
    return hasBrokenResumeError(session.sessionLogs, scopedId) ? undefined : scopedId;
  }
  return resolveLegacyExternalSessionId(session, targetAgent, afterManagedTurn);
}

function omitAgentFromMap(
  map: Partial<Record<AgentKind, string>>,
  target: AgentKind
): Partial<Record<AgentKind, string>> {
  const out: Partial<Record<AgentKind, string>> = {};
  if (target !== "claude_code" && map.claude_code !== undefined) out.claude_code = map.claude_code;
  if (target !== "codex" && map.codex !== undefined) out.codex = map.codex;
  if (target !== "antigravity" && map.antigravity !== undefined) out.antigravity = map.antigravity;
  return out;
}

function shouldClearLegacyExternalId(
  currentId: string | undefined,
  ownerPrevId: string | undefined,
  currentAgent: AgentKind | undefined,
  owner: AgentKind,
  newLogEntries: SessionLogEntry[]
): boolean {
  if (!currentId) return false;
  return (
    currentId === ownerPrevId ||
    !currentAgent ||
    currentAgent === owner ||
    newLogEntries.some((e) => e.content.includes(currentId))
  );
}

export function mergeExternalSessionState(params: {
  direct?: boolean | undefined;
  currentExtId?: string | undefined;
  currentExtAgent?: AgentKind | undefined;
  currentExtMap?: Partial<Record<AgentKind, string>> | undefined;
  runAgent?: AgentKind | undefined;
  fallbackAgent: AgentKind;
  detectedExtId?: string | undefined;
  newLogEntries: SessionLogEntry[];
}): {
  externalSessionId?: string | undefined;
  externalSessionAgent?: AgentKind | undefined;
  externalSessionIds?: Partial<Record<AgentKind, string>> | undefined;
} {
  if (!params.direct) {
    return {
      externalSessionId: params.currentExtId,
      externalSessionAgent: params.currentExtAgent,
      externalSessionIds: params.currentExtMap,
    };
  }

  const owner = params.runAgent ?? params.currentExtAgent ?? params.fallbackAgent;
  let nextMap: Partial<Record<AgentKind, string>> = {
    ...(params.currentExtMap ?? {}),
  };
  let nextId = params.currentExtId;
  let nextAgent = params.currentExtAgent;

  const cleanDetectedId = params.detectedExtId?.trim();
  if (cleanDetectedId) {
    nextMap[owner] = cleanDetectedId;
    nextAgent = owner;
    nextId = cleanDetectedId;
  } else if (params.newLogEntries.some(isResumeNotFoundEntry)) {
    const ownerPrevId = nextMap[owner];
    nextMap = omitAgentFromMap(nextMap, owner);
    if (shouldClearLegacyExternalId(nextId, ownerPrevId, nextAgent, owner, params.newLogEntries)) {
      nextId = undefined;
    }
  }

  return {
    externalSessionId: nextId,
    externalSessionAgent: nextAgent,
    externalSessionIds: Object.keys(nextMap).length > 0 ? nextMap : undefined,
  };
}

function inferEntryAgent(entry: SessionLogEntry): AgentKind | undefined {
  if (entry.agent) return entry.agent;
  if (entry.author) {
    const author = entry.author.toLowerCase();
    if (author.includes("claude")) return "claude_code";
    if (author.includes("codex")) return "codex";
    if (author.includes("antigravity") || author.includes("gemini") || author.includes("agy")) {
      return "antigravity";
    }
  }
  if (entry.role === "user") {
    return parseLeadingModelMention(entry.content).targetAgent;
  }
  return undefined;
}

function agentDisplayLabel(agent: AgentKind | undefined, author?: string): string {
  if (agent === "claude_code") return "Claude Code";
  if (agent === "codex") return "Codex";
  if (agent === "antigravity") return "Antigravity";
  return author?.trim() || "前エージェント";
}

function buildEntryAgentMap(logs: SessionLogEntry[]): Map<SessionLogEntry, AgentKind | undefined> {
  const entryAgents = new Map<SessionLogEntry, AgentKind | undefined>();
  let activeTurnAgent: AgentKind | undefined;
  for (const entry of logs) {
    const inferred = inferEntryAgent(entry);
    if (entry.role === "user" || inferred) {
      activeTurnAgent = inferred;
    }
    entryAgents.set(entry, inferred ?? activeTurnAgent);
  }
  return entryAgents;
}

function findLastReplyIndexForAgent(
  logs: SessionLogEntry[],
  entryAgents: Map<SessionLogEntry, AgentKind | undefined>,
  targetAgent: AgentKind
): number {
  for (let i = logs.length - 1; i >= 0; i--) {
    const entry = logs[i];
    if (entry && isAssistantReplyEntry(entry) && entryAgents.get(entry) === targetAgent) {
      return i;
    }
  }
  return -1;
}

function sliceContextAfterTargetReply(
  logs: SessionLogEntry[],
  lastTargetReplyIdx: number,
  targetAgent: AgentKind,
  entryAgents: Map<SessionLogEntry, AgentKind | undefined>,
  sessionModifiedFiles: string[] | undefined
): { context: SessionLogEntry[]; deltaModifiedFiles: string[] } | null {
  const afterTarget = logs.slice(lastTargetReplyIdx + 1);
  const hasOtherOrManaged = afterTarget.some((entry) => {
    if (isManagedTurn(entry)) return true;
    const resolved = entryAgents.get(entry);
    if (isAssistantReplyEntry(entry)) return resolved !== targetAgent;
    if (entry.role === "user") return resolved !== undefined && resolved !== targetAgent;
    return false;
  });
  if (!hasOtherOrManaged) return null;
  const diffFiles = afterTarget
    .filter((entry) => entry.eventKind === "file_diff")
    .map((entry) => (entry.toolCommand || entry.content || "").trim())
    .filter((path) => path.length > 0 && path !== "file_diff");
  const deltaModifiedFiles = [
    ...new Set(diffFiles.length > 0 ? diffFiles : sessionModifiedFiles ?? []),
  ].slice(0, 12);
  return { context: afterTarget, deltaModifiedFiles };
}

function sliceContextForNativeResume(
  logs: SessionLogEntry[],
  targetAgent: AgentKind | undefined,
  entryAgents: Map<SessionLogEntry, AgentKind | undefined>,
  sessionModifiedFiles: string[] | undefined
): { context: SessionLogEntry[]; deltaModifiedFiles: string[] } | null {
  if (targetAgent) {
    const lastTargetReplyIdx = findLastReplyIndexForAgent(logs, entryAgents, targetAgent);
    if (lastTargetReplyIdx >= 0) {
      return sliceContextAfterTargetReply(
        logs,
        lastTargetReplyIdx,
        targetAgent,
        entryAgents,
        sessionModifiedFiles
      );
    }
  }
  let lastDirect = logs.length - 1;
  for (; lastDirect >= 0; lastDirect--) {
    const entry = logs[lastDirect];
    if (entry && entry.role === "user" && !isManagedTurn(entry)) break;
  }
  const firstManaged = logs.findIndex(
    (entry, index) => index > lastDirect && isManagedTurn(entry)
  );
  if (firstManaged < 0) return null;
  return { context: logs.slice(firstManaged), deltaModifiedFiles: [] };
}

export function buildAgentHandoffPrefix(
  session: ResumableSessionLike | undefined,
  nativeResume = false,
  currentTurnId?: string,
  targetAgent?: AgentKind
): string {
  const logs = (session?.sessionLogs ?? []).filter(
    (entry) => entry.id !== currentTurnId && !entry.queuedTurn && !entry.cancelledBeforeStart
  );
  const entryAgents = buildEntryAgentMap(logs);
  let context = logs;
  let deltaModifiedFiles: string[] = [];

  if (nativeResume) {
    const sliced = sliceContextForNativeResume(
      logs,
      targetAgent,
      entryAgents,
      session?.modifiedFiles
    );
    if (!sliced) return "";
    context = sliced.context;
    deltaModifiedFiles = sliced.deltaModifiedFiles;
  }

  const hasSavedImage = (entry: SessionLogEntry) =>
    entry.role === "user" && entry.images?.some((image) => image.savedPath);
  const repliesAndInstructions = context.filter((entry) =>
    hasSavedImage(entry) ||
    ((entry.role === "user" || isAssistantReplyEntry(entry)) && entry.content.trim().length > 0)
  );
  const meaningful = repliesAndInstructions.filter((entry, index) => {
    const next = repliesAndInstructions[index + 1];
    return !(entry.role === "assistant" && entry.id.includes("-delta-") && next?.role === "assistant" &&
      !next.id.includes("-delta-") && entry.turnId === next.turnId &&
      next.content.trim().endsWith(entry.content.trim()));
  });
  const recentStart = Math.max(0, meaningful.length - 6);
  const firstInstruction = nativeResume ? undefined : meaningful.find((entry) => entry.role === "user");
  const latestImage = nativeResume ? undefined : meaningful.slice().reverse().find(hasSavedImage);
  const tail = meaningful.filter((entry, index) =>
    index >= recentStart || entry === firstInstruction || entry === latestImage
  );
  if (tail.length === 0 && deltaModifiedFiles.length === 0) return "";

  const lines = tail.map((entry) => {
    const isUser = entry.role === "user";
    const speaker = isUser
      ? "ユーザー"
      : agentDisplayLabel(entryAgents.get(entry), entry.author);
    const limit = isUser ? 1200 : 320;
    const snippet = entry.content.trim();
    const text = snippet.length > limit
      ? `${snippet.slice(0, limit / 2)}…${snippet.slice(-limit / 2)}`
      : snippet;
    const attachments = [...new Set((entry.images ?? []).flatMap((image) =>
      image.savedPath ? [image.savedPath] : []
    ))];
    return [`- ${speaker}: ${text}`, ...attachments.map((path) => `  - 添付画像: ${path}`)].join("\n");
  });
  if (deltaModifiedFiles.length > 0) {
    lines.push(`- 変更ファイル: ${deltaModifiedFiles.join(", ")}`);
  }
  return `[会話の引き継ぎコンテキスト]\n${lines.join("\n")}\n\n`;
}

export interface StreamRawEvent {
  kind?: string | undefined;
  id?: string | undefined;
  session_id?: string | undefined;
  request_id?: string | undefined;
  text?: string | undefined;
  content?: string | undefined;
  summary?: string | undefined;
  tool_name?: string | undefined;
  input_summary?: string | undefined;
  tool_use_id?: string | undefined;
  call_id?: string | undefined;
  status?: string | undefined;
  prompt?: string | undefined;
  result?: string | undefined;
  log?: StreamRawEvent | undefined;
  output?: string | undefined;
  is_error?: boolean | undefined;
  file_path?: string | undefined;
  additions?: number | undefined;
  deletions?: number | undefined;
  unified_diff?: string | undefined;
  command_or_tool?: string | undefined;
  reason?: string | undefined;
  from_agent?: string | undefined;
  to_agent?: string | undefined;
  error?: string | undefined;
  duration_ms?: number | undefined;
  cost_usd_micros?: number | undefined;
}

export interface StreamMetaSnapshot {
  streamCursor?: number | undefined;
  streamPid?: number | undefined;
  externalSessionId?: string | null | undefined;
  direct?: boolean | undefined;
  turnId?: string | undefined;
  orchestratorWorker?: boolean | undefined;
  liveAdd?: number | undefined;
  liveDel?: number | undefined;
  liveFiles?: string[] | undefined;
  fileStats?: WorktreeFileStat[] | undefined;
}

export interface ProcessedStreamBatch {
  newLogEntries: SessionLogEntry[];
  detectedApproval?: PendingApprovalItem | undefined;
  detectedExtId?: string | undefined;
  turnDurationMs?: number | undefined;
  turnCostDeltaMicros: number;
  hasUpdates: boolean;
}

function sameOptionalStreamPid(a: number | undefined, b: number | undefined): boolean {
  return a === undefined || b === undefined || a === b;
}

function sameAssistantReplyScope(a: SessionLogEntry, b: SessionLogEntry): boolean {
  return (
    a.turnId === b.turnId &&
    a.managedRun === b.managedRun &&
    a.orchestratorWorker === b.orchestratorWorker &&
    sameOptionalStreamPid(a.streamPid, b.streamPid)
  );
}

function isAssistantAgentMessage(entry: SessionLogEntry | undefined): entry is SessionLogEntry {
  return Boolean(entry && entry.role === "assistant" && entry.eventKind === "agent_message");
}

function isContinuingAssistantDelta(
  last: SessionLogEntry | undefined,
  entry: SessionLogEntry
): last is SessionLogEntry {
  return (
    isAssistantAgentMessage(last) &&
    last.id.includes("-delta-") &&
    isAssistantAgentMessage(entry) &&
    sameAssistantReplyScope(last, entry)
  );
}

function isDuplicateAssistantMessage(
  existing: SessionLogEntry | undefined,
  entry: SessionLogEntry
): boolean {
  if (!isAssistantAgentMessage(existing) || !isAssistantAgentMessage(entry)) return false;
  if (entry.id.includes("-delta-") || !sameAssistantReplyScope(existing, entry)) return false;
  const incomingText = entry.content.trim();
  if (!incomingText) return false;
  const existingText = existing.content.trim();
  return existing.id.includes("-delta-") ? incomingText.startsWith(existingText) : existingText === incomingText;
}

function findMergeableTurnReplyIndex(
  merged: readonly SessionLogEntry[],
  entry: SessionLogEntry
): number {
  for (let i = merged.length - 1; i >= 0; i--) {
    const cur = merged[i];
    if (!cur) continue;
    if (cur.role === "user" || cur.eventKind === "tool_call" || cur.eventKind === "tool_result") {
      return -1;
    }
    if (isDuplicateAssistantMessage(cur, entry)) return i;
    if (isAssistantAgentMessage(cur) && !cur.id.includes("-delta-")) return -1;
  }
  return -1;
}

function tryAppendSingleDelta(
  existing: SessionLogEntry[],
  entry: SessionLogEntry
): SessionLogEntry[] | null {
  const last = existing[existing.length - 1];
  if (isContinuingAssistantDelta(last, entry) && entry.id.includes("-delta-")) {
    const next = existing.slice();
    next[next.length - 1] = { ...last, content: last.content + entry.content };
    return next;
  }
  if (isDuplicateAssistantMessage(last, entry)) {
    if (!last?.id.includes("-delta-")) return existing;
    const next = existing.slice();
    next[next.length - 1] = entry;
    return next;
  }
  return null;
}

function tryMergeFinalAgentMessage(
  merged: SessionLogEntry[],
  seenIds: Set<string>,
  entry: SessionLogEntry
): boolean {
  if (!isAssistantAgentMessage(entry) || entry.id.includes("-delta-")) return false;
  const matchIdx = findMergeableTurnReplyIndex(merged, entry);
  if (matchIdx === -1) return false;
  if (merged[matchIdx]?.id.includes("-delta-")) {
    merged[matchIdx] = entry;
    if (entry.id) seenIds.add(entry.id);
  }
  return true;
}

function pushOrMergeEntry(
  merged: SessionLogEntry[],
  seenIds: Set<string>,
  entry: SessionLogEntry
): void {
  if (entry.id && !entry.id.includes("-delta-") && seenIds.has(entry.id)) {
    return;
  }
  const last = merged[merged.length - 1];
  if (isContinuingAssistantDelta(last, entry) && entry.id.includes("-delta-")) {
    merged[merged.length - 1] = { ...last, content: last.content + entry.content };
    return;
  }
  if (tryMergeFinalAgentMessage(merged, seenIds, entry)) return;
  merged.push(entry);
  if (entry.id && !entry.id.includes("-delta-")) {
    seenIds.add(entry.id);
  }
}

export function appendStreamLogEntries(
  existing: SessionLogEntry[],
  incoming: SessionLogEntry[]
): SessionLogEntry[] {
  if (incoming.length === 0) return existing;
  if (incoming.length === 1 && existing.length > 0 && incoming[0]) {
    const singleResult = tryAppendSingleDelta(existing, incoming[0]);
    if (singleResult) return singleResult;
  }
  const merged = [...existing];
  const seenIds = new Set<string>();
  for (const entry of existing) {
    if (entry.id && !entry.id.includes("-delta-")) {
      seenIds.add(entry.id);
    }
  }
  for (const entry of incoming) {
    pushOrMergeEntry(merged, seenIds, entry);
  }
  return merged;
}

export function mergeHydratedSessionLogs(
  hydratedLogs: readonly SessionLogEntry[],
  inMemoryLogs?: readonly SessionLogEntry[]
): SessionLogEntry[] {
  const merged: SessionLogEntry[] = [];
  const idIndex = new Map<string, number>();
  const appendOrReplace = (entry: SessionLogEntry): void => {
    if (entry.id) {
      const existingIdx = idIndex.get(entry.id);
      if (existingIdx !== undefined) {
        merged[existingIdx] = entry;
        return;
      }
      idIndex.set(entry.id, merged.length);
    }
    merged.push(entry);
  };
  for (const entry of hydratedLogs) {
    appendOrReplace(entry);
  }
  if (inMemoryLogs) {
    for (const entry of inMemoryLogs) {
      appendOrReplace(entry);
    }
  }
  return merged;
}

// Callers provide one timeline turn or one managed activity at a time.
export function matchToolResults(entries: SessionLogEntry[]): Map<SessionLogEntry, SessionLogEntry> {
  const pending = new Map<string, SessionLogEntry>();
  const results = new Map<SessionLogEntry, SessionLogEntry>();
  for (const entry of entries) {
    if (!entry.toolCallId || (entry.eventKind !== "tool_call" && entry.eventKind !== "tool_result")) {
      continue;
    }
    const key = `${entry.turnId ?? ""}\0${entry.streamPid ?? ""}\0${entry.managedRun ? 1 : 0}\0${entry.orchestratorWorker ? 1 : 0}\0${entry.toolCallId}`;
    if (entry.eventKind === "tool_call") {
      pending.set(key, entry);
      continue;
    }
    const call = pending.get(key);
    if (call) {
      results.set(call, entry);
      pending.delete(key);
    }
  }
  return results;
}

export interface DelegatedSubagent {
  id?: string | undefined;
  executionId?: string | undefined;
  isolated?: boolean | undefined;
  parentSessionId?: string | undefined;
  agent?: string | undefined;
  model?: string | undefined;
  role?: string | undefined;
  pid?: number | undefined;
  title: string;
  prompt: string;
  status: string;
  result?: string | undefined;
  logs: SessionLogEntry[];
  statusHistory?: string[] | undefined;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function extractTextFromMcpContent(content: unknown): string | undefined {
  if (!Array.isArray(content)) return undefined;
  for (const item of content) {
    if (isRecord(item) && item["type"] === "text" && typeof item["text"] === "string") {
      return item["text"];
    }
  }
  return undefined;
}

function isolatedSubagentResult(output: string) {
  try {
    const outer: unknown = JSON.parse(output);
    const content = Array.isArray(outer)
      ? outer
      : isRecord(outer)
      ? outer["content"]
      : undefined;
    const text = extractTextFromMcpContent(content);
    const result: unknown = typeof text === "string" ? JSON.parse(text) : outer;
    if (!isRecord(result) || result["status"] !== "ok") return undefined;
    const sessionId = result["session_id"];
    const title = result["title"];
    if (typeof sessionId !== "string" || typeof title !== "string") return undefined;
    const field = (key: string): string | undefined => {
      const val = result[key];
      return typeof val === "string" ? val || undefined : undefined;
    };
    const pid = result["pid"];
    return {
      sessionId,
      executionId: field("execution_id"),
      parentSessionId: field("parent_session_id"),
      title,
      agent: field("agent"),
      model: field("model"),
      role: field("subagent_name"),
      pid: typeof pid === "number" && pid > 0 ? pid : undefined,
    };
  } catch {
    return undefined;
  }
}

function parseMcpPrompt(rawArgs: string | undefined): string {
  try {
    const input: unknown = JSON.parse(rawArgs ?? "{}");
    if (!isRecord(input)) return "";
    const instruction = input["prompt"] ?? input["task"];
    return typeof instruction === "string" ? instruction : "";
  } catch {
    // Old records may only have the tool name.
    return "";
  }
}

function findMatchingInvocation(
  byCall: Map<string, DelegatedSubagent>,
  callKey: string | undefined,
  updateId: string | undefined,
  callId: string | undefined
): DelegatedSubagent | undefined {
  const byInvocation = callKey ? byCall.get(callKey) : undefined;
  if (!byInvocation) return undefined;
  const idMatches =
    !updateId ||
    !byInvocation.id ||
    byInvocation.id === callId ||
    byInvocation.id === updateId;
  return idMatches ? byInvocation : undefined;
}

function hasSubagentUpdatePayload(
  update: NonNullable<SessionLogEntry["subagent"]>
): boolean {
  return [
    update.prompt,
    update.status,
    update.result,
    update.logs?.length ? "logs" : undefined,
  ].some(Boolean);
}

function resolveChildFromUpdate(
  entry: SessionLogEntry,
  byEntry: Map<SessionLogEntry, DelegatedSubagent[]>,
  byId: Map<string, DelegatedSubagent>,
  byCall: Map<string, DelegatedSubagent>
): DelegatedSubagent | undefined {
  const update = entry.subagent;
  if (!update) return undefined;
  const callKey = update.callId ? `${entry.streamPid ?? ""}:${update.callId}` : undefined;
  const existing =
    (update.id ? byId.get(update.id) : undefined) ??
    findMatchingInvocation(byCall, callKey, update.id, update.callId);
  if (existing) return existing;
  if ((!callKey && !update.id) || !hasSubagentUpdatePayload(update)) return undefined;
  const created: DelegatedSubagent = {
    title: "サブエージェント",
    prompt: "",
    status: "running",
    logs: [],
  };
  if (callKey) byCall.set(callKey, created);
  byEntry.set(entry, [...(byEntry.get(entry) ?? []), created]);
  return created;
}

function updateChildStatus(child: DelegatedSubagent, nextStatus: string | undefined): void {
  if (!nextStatus) return;
  const hasOutcome = ["completed", "failed", "errored", "interrupted"].includes(child.status);
  if (hasOutcome && ["shutdown", "not_found"].includes(nextStatus)) return;
  const history = (child.statusHistory ??= []);
  if (history.at(-1) !== nextStatus) history.push(nextStatus);
  child.status = nextStatus;
}

function applySubagentUpdate(
  entry: SessionLogEntry,
  child: DelegatedSubagent,
  byId: Map<string, DelegatedSubagent>
): void {
  const update = entry.subagent;
  if (!update) return;
  if (update.id) {
    child.id = update.id;
    byId.set(update.id, child);
  }
  if (update.prompt) {
    child.prompt = update.prompt;
    child.title = update.prompt.trim().split("\n", 1)[0]?.slice(0, 60) || child.title;
  }
  updateChildStatus(child, update.status);
  if (update.result) child.result = update.result;
  if (update.logs) child.logs.push(...update.logs);
}

function createMcpSubagent(
  entry: SessionLogEntry,
  rawArgs: string | undefined,
  toolResults: Map<SessionLogEntry, SessionLogEntry>
): DelegatedSubagent {
  const result = toolResults.get(entry);
  const child = result && isolatedSubagentResult(result.content);
  const status = result
    ? child?.executionId
      ? "running"
      : child
      ? "launched"
      : "failed"
    : "pending_init";
  return {
    ...child,
    id: child?.sessionId,
    isolated: true,
    title: child?.title ?? "サブエージェント",
    prompt: parseMcpPrompt(rawArgs),
    status,
    result: result && !child ? result.content : undefined,
    logs: [],
  };
}

function createNativeSubagent(
  entry: SessionLogEntry,
  nativeCall: RegExpMatchArray,
  toolResults: Map<SessionLogEntry, SessionLogEntry>
): DelegatedSubagent {
  const result = toolResults.get(entry);
  const title = nativeCall[1] ?? "Subagent";
  return {
    id: entry.toolCallId,
    title,
    role: title,
    prompt: nativeCall[2] ?? "",
    status: result ? (result.isError ? "failed" : "completed") : "running",
    result: result?.content,
    logs: [],
  };
}

export function collectDelegatedSubagents(entries: SessionLogEntry[], toolResults = matchToolResults(entries)) {
  const byEntry = new Map<SessionLogEntry, DelegatedSubagent[]>();
  const byId = new Map<string, DelegatedSubagent>();
  const byCall = new Map<string, DelegatedSubagent>();
  for (const entry of entries) {
    const mcpCall = entry.eventKind === "tool_call" &&
      entry.toolCommand?.match(/^(?:MCP:\S+:|mcp__\S+__)kanban_spawn_subagent(?:\s+(.*))?$/s);
    if (mcpCall) {
      byEntry.set(entry, [createMcpSubagent(entry, mcpCall[1], toolResults)]);
      continue;
    }
    const nativeCall = entry.eventKind === "tool_call" && entry.toolCommand?.match(/^Subagent:(\S+)\s*(.*)/s);
    if (nativeCall && entry.toolCallId) {
      const child = createNativeSubagent(entry, nativeCall, toolResults);
      byCall.set(`${entry.streamPid ?? ""}:${entry.toolCallId}`, child);
      byEntry.set(entry, [child]);
      continue;
    }
    const child = resolveChildFromUpdate(entry, byEntry, byId, byCall);
    if (child) applySubagentUpdate(entry, child, byId);
  }
  return byEntry;
}

interface StreamEntryBuildContext {
  sessionId: string;
  batchId: string;
  idx: number;
  nextLength: number;
}

type StreamEntryBuilder = (
  ev: StreamRawEvent,
  ctx: StreamEntryBuildContext
) => SessionLogEntry | null;

const STREAM_ENTRY_BUILDERS: Record<string, StreamEntryBuilder> = {
  thinking: (ev, ctx) => {
    const t = ev.text || ev.content || "";
    return t
      ? { id: `${ctx.sessionId}-thk-${ctx.batchId}-${ctx.idx}`, role: "assistant", timestamp: "", content: t, eventKind: "thinking" }
      : null;
  },
  tool_call: (ev, ctx) =>
    ev.tool_name
      ? {
          id: `${ctx.sessionId}-tc-${ctx.batchId}-${ctx.idx}`,
          role: "tool",
          timestamp: "",
          toolCommand: `${ev.tool_name} ${ev.input_summary || ""}`.trim(),
          toolCallId: ev.id || undefined,
          content: "",
          eventKind: "tool_call",
        }
      : null,
  tool_result: (ev, ctx) => ({
    id: `${ctx.sessionId}-tr-${ctx.batchId}-${ctx.idx}`,
    role: "tool",
    timestamp: "",
    toolCommand: ev.tool_use_id ? `result (${ev.tool_use_id})` : "tool_result",
    toolCallId: ev.tool_use_id || undefined,
    content: ev.output || "",
    eventKind: "tool_result",
    isError: Boolean(ev.is_error),
  }),
  subagent_update: (ev, ctx) => {
    const id = `${ctx.sessionId}-child-${ctx.batchId}-${ctx.idx}`;
    return {
      id,
      role: "tool",
      timestamp: "",
      content: "",
      eventKind: "subagent_update",
      subagent: {
        id: ev.id,
        callId: ev.call_id,
        status: ev.status,
        prompt: ev.prompt,
        result: ev.result,
        logs: ev.log
          ? processIncomingStreamEvents({ sessionId: id, batchKey: "log", rawEvents: [ev.log] }).newLogEntries
          : undefined,
      },
    };
  },
  file_diff: (ev, ctx) => ({
    id: `${ctx.sessionId}-diff-${ctx.batchId}-${ctx.idx}`,
    role: "tool",
    timestamp: "",
    toolCommand: ev.file_path || "file_diff",
    content: ev.file_path || "",
    eventKind: "file_diff",
    unifiedDiff: ev.unified_diff || "",
    additions: ev.additions,
    deletions: ev.deletions,
  }),
  stderr_line: (ev, ctx) =>
    ev.text
      ? { id: `${ctx.sessionId}-err-${ctx.batchId}-${ctx.idx}`, role: "tool", timestamp: "", content: ev.text, eventKind: "stderr_line", isError: false }
      : null,
  turn_failed: (ev, ctx) => ({
    id: `${ctx.sessionId}-tf-${ctx.batchId}-${ctx.idx}`,
    role: "assistant",
    timestamp: "",
    content: ev.error || ev.text || "Agent turn failed",
    eventKind: "turn_failed",
    isError: true,
  }),
};

function buildDefaultStreamEntry(
  ev: StreamRawEvent,
  ctx: StreamEntryBuildContext
): SessionLogEntry | null {
  const handoff = ev.kind === "handoff_summary";
  const txt = handoff
    ? `[Handoff ${ev.from_agent || ""} → ${ev.to_agent || ""}] ${ev.summary || ""}`.trim()
    : ev.text || ev.content || ev.summary || "";
  if (!txt) return null;
  return {
    id: `${ctx.sessionId}-stream-${ctx.batchId}-${ctx.idx}-${ctx.nextLength}`,
    role: handoff ? "tool" : "assistant",
    timestamp: "",
    content: txt,
    eventKind: handoff ? "handoff_summary" : "agent_message",
  };
}

function buildStreamEntryFromEvent(
  ev: StreamRawEvent,
  ctx: StreamEntryBuildContext
): SessionLogEntry | null {
  const builder = ev.kind ? STREAM_ENTRY_BUILDERS[ev.kind] : undefined;
  return builder ? builder(ev, ctx) : buildDefaultStreamEntry(ev, ctx);
}

interface StreamBatchMutableState {
  deltaBuffer: string;
  detectedApproval?: PendingApprovalItem | undefined;
  detectedExtId?: string | undefined;
  turnDurationMs?: number | undefined;
  turnCostDeltaMicros: number;
}

function applyTurnCompletedMeta(ev: StreamRawEvent, state: StreamBatchMutableState): void {
  if (typeof ev.duration_ms === "number" && ev.duration_ms > 0) {
    state.turnDurationMs = ev.duration_ms;
  }
  if (typeof ev.cost_usd_micros === "number" && ev.cost_usd_micros > 0) {
    state.turnCostDeltaMicros += ev.cost_usd_micros;
  }
}

function applyAgentDeltaMeta(ev: StreamRawEvent, state: StreamBatchMutableState): void {
  const delta = typeof ev.text === "string" ? ev.text : ev.content;
  if (typeof delta === "string" && delta.length > 0) {
    state.deltaBuffer += delta;
  }
}

function handleMetaStreamEvent(
  ev: StreamRawEvent,
  batchId: string,
  state: StreamBatchMutableState
): boolean {
  switch (ev.kind ?? "") {
    case "system_init":
      if (ev.session_id) state.detectedExtId = ev.session_id;
      return true;
    case "turn_completed":
      applyTurnCompletedMeta(ev, state);
      return true;
    case "agent_delta":
      applyAgentDeltaMeta(ev, state);
      return true;
    case "approval_request":
      state.detectedApproval = {
        requestId: ev.request_id || `req-${batchId}`,
        commandOrTool: ev.command_or_tool || "Worktree command",
        reason: ev.reason || "Worktree内操作の承認確認",
      };
      return true;
    default:
      return false;
  }
}

function hasAnyBatchUpdates(
  newLogEntries: SessionLogEntry[],
  meta: StreamMetaSnapshot | undefined,
  state: StreamBatchMutableState
): boolean {
  return [
    newLogEntries.length > 0,
    meta?.streamCursor !== undefined,
    meta?.liveAdd !== undefined,
    meta?.liveDel !== undefined,
    Boolean(meta?.liveFiles),
    Boolean(meta?.fileStats),
    Boolean(state.detectedApproval),
    Boolean(state.detectedExtId),
    state.turnDurationMs !== undefined,
    state.turnCostDeltaMicros !== 0,
  ].some(Boolean);
}

export function processIncomingStreamEvents(params: {
  sessionId: string;
  rawEvents: StreamRawEvent[];
  meta?: StreamMetaSnapshot | undefined;
  batchKey?: string | undefined;
}): ProcessedStreamBatch {
  const { sessionId, rawEvents, meta } = params;
  const newLogEntries: SessionLogEntry[] = [];
  const state: StreamBatchMutableState = {
    deltaBuffer: "",
    detectedExtId: meta?.externalSessionId || undefined,
    turnCostDeltaMicros: 0,
  };
  const batchId = params.batchKey ?? `${Date.now()}-${meta?.streamPid ?? 0}-${meta?.streamCursor ?? 0}`;

  const flushDeltas = (idxKey: number) => {
    if (state.deltaBuffer.length === 0) return;
    newLogEntries.push({
      id: `${sessionId}-delta-${batchId}-${idxKey}-${newLogEntries.length}`,
      role: "assistant",
      timestamp: "",
      content: state.deltaBuffer,
      eventKind: "agent_message",
    });
    state.deltaBuffer = "";
  };

  rawEvents.forEach((ev, idx) => {
    if (handleMetaStreamEvent(ev, batchId, state)) return;
    flushDeltas(idx);
    const built = buildStreamEntryFromEvent(ev, {
      sessionId,
      batchId,
      idx,
      nextLength: newLogEntries.length,
    });
    if (built) newLogEntries.push(built);
  });
  flushDeltas(rawEvents.length);

  return {
    newLogEntries: appendStreamLogEntries([], newLogEntries.map((entry) => ({
      ...entry,
      turnId: meta?.turnId,
      streamPid: meta?.streamPid,
      managedRun: meta?.direct === false || undefined,
      orchestratorWorker: meta?.orchestratorWorker || undefined,
    }))),
    detectedApproval: state.detectedApproval,
    detectedExtId: state.detectedExtId,
    turnDurationMs: state.turnDurationMs,
    turnCostDeltaMicros: state.turnCostDeltaMicros,
    hasUpdates: hasAnyBatchUpdates(newLogEntries, meta, state),
  };
}
