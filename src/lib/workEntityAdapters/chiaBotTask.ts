import type { ChiaBotInstance, ChiaBotTask } from "../chia";
import { formatChiaOutcomeLabel } from "../chiaLabels";
import { isAgentKind } from "../workspaceGuards";
import type {
  WorkEntity,
  WorkEntityAction,
  WorkEntityRef,
  WorkEntityStatus,
  WorkEntityStopReason,
  WorkEntityTone,
} from "../workEntity";

/**
 * 設計書 3.2 の対応表。`botTaskStatusToMood` は失敗を一時停止の見た目に入れているが、
 * 共通モデルでは失敗を要対応として扱う。
 */
function resolveBotTaskTone(status: string): { tone: WorkEntityTone; stopReason: WorkEntityStopReason } {
  switch (status) {
    case "queued":
      return { tone: "idle", stopReason: "none" };
    case "running":
      return { tone: "running", stopReason: "none" };
    case "awaiting_approval":
    case "approval_wait":
      return { tone: "attention", stopReason: "chia_approval_wait" };
    case "paused":
      return { tone: "paused", stopReason: "chia_paused" };
    case "completed":
      return { tone: "done", stopReason: "none" };
    case "failed":
      return { tone: "attention", stopReason: "error" };
    default:
      return { tone: "idle", stopReason: "none" };
  }
}

/** 承認待ちの2値は共有の札の表に無い。表に足すと Chia 画面の委任中の作業の表示が変わるので、ここで持つ。 */
function formatBotTaskStatusLabel(status: string): string {
  if (status === "awaiting_approval" || status === "approval_wait") return "承認待ち";
  return formatChiaOutcomeLabel(status);
}

function isBotTaskInterruptible(status: string): boolean {
  return status === "running" || status === "awaiting_approval" || status === "approval_wait";
}

function resolveBotTaskTitle(task: ChiaBotTask, bot: ChiaBotInstance | undefined): string {
  const firstLine = task.objective.split("\n")[0]?.trim();
  return firstLine || bot?.roleLabel || task.id;
}

function resolveBotTaskDetail(task: ChiaBotTask): string | undefined {
  if (task.status === "failed") return task.errorMessage || task.resultSummary || undefined;
  return task.resultSummary || task.errorMessage || undefined;
}

function buildBotTaskActions(
  task: ChiaBotTask,
  bot: ChiaBotInstance | undefined,
  parent: WorkEntityRef
): readonly WorkEntityAction[] {
  const actions: WorkEntityAction[] = [
    {
      // 実行セッションは quickSessions に入らず開く先がないため、依頼元を開く（設計書 8章の6）。
      request: {
        id: "open",
        target: parent,
        section: parent.kind === "chia_resident" ? "conversation" : undefined,
      },
      label: "依頼元を開く",
      scope: "entity",
    },
  ];
  if (bot && bot.status !== "retired") {
    actions.push(
      bot.status === "paused"
        ? { request: { id: "resume_bot", botId: bot.id }, label: "Bot を再開", scope: "entity" }
        : { request: { id: "pause_bot", botId: bot.id }, label: "Bot を一時停止", scope: "entity" }
    );
  }
  if (task.attemptId && isBotTaskInterruptible(task.status)) {
    actions.push({
      request: { id: "interrupt_bot", taskId: task.id, attemptId: task.attemptId },
      label: "中断",
      scope: "entity",
      tone: "danger",
    });
  }
  return actions;
}

/**
 * 派生 Bot タスク。依頼元（`task.sessionId`）が実在するセッションならその子、
 * 実在しない `chia-chat-<projectId>` などは Chia 本体の子にする（設計書 4.2節）。
 */
export function fromChiaBotTask(
  task: ChiaBotTask,
  bot: ChiaBotInstance | undefined,
  sessionRefs: ReadonlyMap<string, WorkEntityRef>
): WorkEntity {
  const parent: WorkEntityRef = sessionRefs.get(task.sessionId) ?? { kind: "chia_resident" };
  const { tone, stopReason } = resolveBotTaskTone(task.status);
  const status: WorkEntityStatus = {
    tone,
    label: formatBotTaskStatusLabel(task.status),
    stopReason,
    detail: resolveBotTaskDetail(task),
    updatedAtEpoch: task.updatedAtEpoch > 0 ? task.updatedAtEpoch : undefined,
  };
  const agent = bot?.agent;
  return {
    ref: {
      kind: "chia_bot_task",
      taskId: task.id,
      projectId: task.projectId,
      botId: task.botId,
      originSessionId: task.sessionId,
      executionSessionId: task.executionSessionId,
      attemptId: task.attemptId,
    },
    title: resolveBotTaskTitle(task, bot),
    parent,
    agent: isAgentKind(agent) ? agent : undefined,
    status,
    actions: buildBotTaskActions(task, bot, parent),
    approvals: [],
    extension: { kind: "chia_bot_task", role: task.role, objective: task.objective, taskStatus: task.status },
  };
}
