import type { OrchestratorActivity, OrchestratorRun } from "../components/OrchestratorPanel";
import type { SessionLogEntry } from "../types/kanban";
import { activityReply } from "./managedActivityReply";
import { isAssistantReplyEntry, type DelegatedSubagent } from "./sessionStream";

export type SubagentTaskSource =
  | "orchestrator_plan"
  | "orchestrator_review"
  | "orchestrator_legacy"
  | "delegation"
  | "user";

export interface SubagentExecution {
  status: string;
  logs: SessionLogEntry[];
  pid?: number | undefined;
  externalSessionId?: string | undefined;
}

interface SubagentAssignee {
  agent?: string | undefined;
  model?: string | undefined;
  role?: string | undefined;
}

export interface SubagentAttempt extends SubagentExecution {
  id: string;
  executionId?: string | undefined;
  sessionId?: string | undefined;
  assignee?: SubagentAssignee | undefined;
  statusHistory?: string[] | undefined;
  result?: string | undefined;
}

export interface SubagentTask {
  key: string;
  id: string;
  parentSessionId: string;
  source: SubagentTaskSource;
  orchestratorRunId?: string | undefined;
  assignee: SubagentAssignee;
  title: string;
  prompt: string;
  status: string;
  result?: string | undefined;
  attempts: SubagentAttempt[];
  delegationKeys?: string[] | undefined;
}

interface RecordedPhase {
  item: OrchestratorActivity;
  key: string;
  entries: SessionLogEntry[];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function matchesLegacySubtasks(
  planned: unknown[],
  subtasks: OrchestratorRun["subtasks"]
): boolean {
  return planned.every((task, taskIdx) => {
    const subtask = subtasks[taskIdx];
    if (!subtask || !isRecord(task)) return false;
    return (
      typeof task["title"] === "string" &&
      typeof task["prompt"] === "string" &&
      task["title"].trim() === subtask.title &&
      task["prompt"].trim() === subtask.prompt
    );
  });
}

function findMatchingPlanSizeInEntries(
  entries: SessionLogEntry[],
  subtasks: OrchestratorRun["subtasks"]
): number | undefined {
  for (let entryIndex = entries.length - 1; entryIndex >= 0; entryIndex--) {
    const entry = entries[entryIndex];
    if (!entry || !isAssistantReplyEntry(entry)) continue;
    const reply = activityReply(entry.content, "subtasks", false);
    const control = "control" in reply ? reply.control : undefined;
    const planned = control ? control["subtasks"] : undefined;
    if (
      Array.isArray(planned) &&
      planned.length > 0 &&
      planned.length < subtasks.length &&
      matchesLegacySubtasks(planned, subtasks)
    ) {
      return planned.length;
    }
  }
  return undefined;
}

function legacyPlanSize(run: OrchestratorRun, phases: RecordedPhase[]) {
  if (run.rounds === 0) return run.subtasks.length;
  for (let index = phases.length - 1; index >= 0; index--) {
    const phase = phases[index];
    if (!phase) continue;
    const { item, entries } = phase;
    if (item.phase !== "plan" || item.status !== "completed") continue;
    const matched = findMatchingPlanSizeInEntries(entries, run.subtasks);
    if (matched !== undefined) return matched;
  }
  // Some older runs retain summaries but have no recorded planning response.
  return undefined;
}

function resolveOrchestratorTaskSource(
  task: OrchestratorRun["subtasks"][number],
  index: number,
  planSize: number | undefined
): SubagentTaskSource {
  if (task.source) return task.source;
  if (planSize === undefined) return "orchestrator_legacy";
  return index < planSize ? "orchestrator_plan" : "orchestrator_review";
}

function toOrchestratorSubagentTask(
  run: OrchestratorRun,
  task: OrchestratorRun["subtasks"][number],
  index: number,
  attempts: SubagentAttempt[],
  planSize: number | undefined
): SubagentTask {
  const key = `${run.id}/${task.id}`;
  const last = attempts.at(-1);
  if (last && task.summary && !last.logs.some(isAssistantReplyEntry)) {
    last.result = task.summary;
  }
  // Older runs stored only the worker outcome on the subtask.
  if (!last && ["running", "completed", "failed"].includes(task.status)) {
    attempts.push({
      id: key,
      sessionId: run.session_id,
      status: task.status,
      logs: [],
      result: task.summary,
    });
  }
  const status = task.status === "running" ? last?.status ?? task.status : task.status;
  return {
    key,
    id: task.id,
    parentSessionId: run.session_id,
    source: resolveOrchestratorTaskSource(task, index, planSize),
    orchestratorRunId: run.id,
    assignee: { agent: run.worker_agent, model: run.worker_model, role: task.role },
    title: task.title,
    prompt: task.prompt,
    status,
    result: task.summary,
    attempts,
  };
}

export function collectOrchestratorTasks(run: OrchestratorRun, phases: RecordedPhase[]): SubagentTask[] {
  const attemptsByTask = new Map<string, SubagentAttempt[]>();
  for (const { item, key, entries } of phases) {
    if (item.phase !== "worker") continue;
    const attempts = attemptsByTask.get(item.task_id) ?? [];
    attempts.push({
      id: key,
      sessionId: run.session_id,
      pid: item.pid || undefined,
      externalSessionId: item.external_session_id || undefined,
      status: item.status,
      logs: entries,
    });
    attemptsByTask.set(item.task_id, attempts);
  }

  const planSize = run.subtasks.some((task) => !task.source) ? legacyPlanSize(run, phases) : undefined;
  return run.subtasks.map((task, index) =>
    toOrchestratorSubagentTask(run, task, index, attemptsByTask.get(task.id) ?? [], planSize)
  );
}

export function collectDelegatedTasks(
  parentSessionId: string,
  maps: Map<SessionLogEntry, DelegatedSubagent[]>[],
): SubagentTask[] {
  const tasks: SubagentTask[] = [];
  const isolatedTasks = new Map<string, SubagentTask>();
  for (const map of maps) {
    for (const [entry, children] of map) {
      children.forEach((child, index) => {
        const key = `${entry.id}-child-${index}`;
        const parent = child.parentSessionId ?? parentSessionId;
        // Only isolated launches carry a reusable local task/session ID.
        const isolatedKey = child.isolated && child.id ? JSON.stringify([parent, child.id]) : undefined;
        const existing = isolatedKey ? isolatedTasks.get(isolatedKey) : undefined;
        const assignee = { agent: child.agent, model: child.model, role: child.role };
        const attempt: SubagentAttempt = {
          id: child.executionId ?? key,
          executionId: child.executionId,
          sessionId: child.id,
          pid: child.pid,
          assignee,
          status: child.status,
          statusHistory: child.statusHistory,
          result: child.result,
          logs: child.logs,
        };
        if (existing) {
          existing.delegationKeys?.push(key);
          if (!existing.attempts.some((record) => record.id === attempt.id)) {
            existing.attempts.push(attempt);
            existing.status = child.status;
            existing.assignee = assignee;
          }
          return;
        }
        const task: SubagentTask = {
          key,
          id: child.id ?? key,
          parentSessionId: parent,
          source: "delegation",
          assignee,
          title: child.title,
          prompt: child.prompt,
          status: child.status,
          attempts: [attempt],
          delegationKeys: [key],
        };
        tasks.push(task);
        if (isolatedKey) isolatedTasks.set(isolatedKey, task);
      });
    }
  }
  return tasks;
}

export function withDelegatedExecutions(task: SubagentTask, records: Record<string, SubagentExecution>): SubagentTask {
  const attempts = task.attempts.map((attempt) => {
    const record = attempt.executionId && records[attempt.executionId];
    return record ? { ...attempt, ...record } : attempt;
  });
  const latest = attempts.at(-1);
  return {
    ...task,
    attempts,
    status: latest?.executionId && records[latest.executionId] ? latest.status : task.status,
  };
}
