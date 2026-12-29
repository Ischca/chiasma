/**
 * 共通エンティティの操作を、どこに出すか・押したら何をするかの規則。
 * 操作の一覧そのもの（実体ごとに何ができるか）はアダプタが決める。ここは種別を見ずに、
 * 要求の id だけで振り分ける（設計書 2.5節）。
 */
import type {
  WorkEntity,
  WorkEntityAction,
  WorkEntityActionRequest,
  WorkEntityRef,
  WorkEntitySection,
} from "./workEntity";

export type WorkEntityActionId = WorkEntityActionRequest["id"];

/**
 * 置き場所ごとに出す操作の順。一覧に無い操作（Chia の名前変更など）は出さない。
 * 一時的に押せない操作はアダプタが `disabledReason` を付け、押せない状態で出す。
 */
export const ROW_ACTION_IDS: readonly WorkEntityActionId[] = ["pin", "rename", "archive"];
export const HEADER_ACTION_IDS: readonly WorkEntityActionId[] = [
  "stop_session",
  "cancel_evaluate",
  "pause_resident",
  "resume_resident",
  "open_settings",
];
export const POPOVER_ACTION_IDS: readonly WorkEntityActionId[] = [
  "open",
  "cancel_evaluate",
  "pause_resident",
  "resume_resident",
  "open_settings",
];
export const FAILURE_ACTION_IDS: readonly WorkEntityActionId[] = ["open_provider_login", "retry_evaluate"];

/** `ids` の順に、実体が持つ操作だけを返す。 */
export function pickWorkEntityActions(
  entity: WorkEntity,
  ids: readonly WorkEntityActionId[]
): readonly WorkEntityAction[] {
  const picked: WorkEntityAction[] = [];
  for (const id of ids) {
    const action = entity.actions.find((candidate) => candidate.request.id === id);
    if (action) picked.push(action);
  }
  return picked;
}

export interface WorkEntityActionConfirmation {
  title: string;
  message: string;
  confirmLabel: string;
}

/** 影響が1つの実体にとどまらない操作（`scope: "global"`）は、実行の前に確認を挟む。 */
export function describeActionConfirmation(
  entity: WorkEntity,
  action: WorkEntityAction
): WorkEntityActionConfirmation | undefined {
  if (action.scope !== "global") return undefined;
  if (action.request.id === "pause_resident") {
    return {
      title: `${entity.title} を一時停止しますか`,
      message: "すべてのプロジェクトで巡回が止まり、再開するまで新しい作業に着手しません。",
      confirmLabel: "一時停止する",
    };
  }
  if (action.request.id === "resume_resident") {
    return {
      title: `${entity.title} を再開しますか`,
      message: "有効にしているすべてのプロジェクトで巡回を再開します。",
      confirmLabel: "再開する",
    };
  }
  return {
    title: `${action.label}を実行しますか`,
    message: `この操作は ${entity.title} 全体に影響します。`,
    confirmLabel: action.label,
  };
}

/** 操作を実際に行う処理。App が既存のハンドラを渡す。 */
export interface WorkEntityActionEffects {
  open: (ref: WorkEntityRef, section: WorkEntitySection | undefined) => void;
  rename: (ref: WorkEntityRef) => void;
  togglePin: (ref: WorkEntityRef) => void;
  archive: (ref: WorkEntityRef) => void;
  stopSession: (ref: WorkEntityRef) => void;
  setResidentPaused: (paused: boolean) => void;
  retryEvaluate: () => void;
  cancelEvaluate: () => void;
  openSettings: () => void;
  openProviderLogin: () => void;
  controlBot: (botId: string, action: "pause" | "resume") => void;
  interruptBotTask: (taskId: string, attemptId: string) => void;
}

type ActionRunner = (
  ref: WorkEntityRef,
  request: WorkEntityActionRequest,
  effects: WorkEntityActionEffects
) => void;

/**
 * 要求の id ごとの処理。`Record` なので、要求を足したら型エラーで書き忘れに気づける。
 * 一時停止と再開は今の状態から反転させず、要求の id のとおりに送る
 * （表示と内部の状態がずれていても、押したボタンと逆の結果にならないようにする）。
 */
const ACTION_RUNNERS: Record<WorkEntityActionId, ActionRunner> = {
  open: (ref, request, effects) => {
    if (request.id === "open") effects.open(request.target ?? ref, request.section);
  },
  rename: (ref, _request, effects) => effects.rename(ref),
  pin: (ref, _request, effects) => effects.togglePin(ref),
  archive: (ref, _request, effects) => effects.archive(ref),
  stop_session: (ref, _request, effects) => effects.stopSession(ref),
  pause_resident: (_ref, _request, effects) => effects.setResidentPaused(true),
  resume_resident: (_ref, _request, effects) => effects.setResidentPaused(false),
  retry_evaluate: (_ref, _request, effects) => effects.retryEvaluate(),
  cancel_evaluate: (_ref, _request, effects) => effects.cancelEvaluate(),
  open_settings: (_ref, _request, effects) => effects.openSettings(),
  open_provider_login: (_ref, _request, effects) => effects.openProviderLogin(),
  pause_bot: (_ref, request, effects) => {
    if (request.id === "pause_bot") effects.controlBot(request.botId, "pause");
  },
  resume_bot: (_ref, request, effects) => {
    if (request.id === "resume_bot") effects.controlBot(request.botId, "resume");
  },
  interrupt_bot: (_ref, request, effects) => {
    if (request.id === "interrupt_bot") effects.interruptBotTask(request.taskId, request.attemptId);
  },
};

/** 要求を処理に振り分ける。 */
export function runWorkEntityAction(
  ref: WorkEntityRef,
  request: WorkEntityActionRequest,
  effects: WorkEntityActionEffects
): void {
  ACTION_RUNNERS[request.id](ref, request, effects);
}

// ---------------------------------------------------------------------------
// 開く（一覧・要対応キュー・Chia の画面からの遷移を1か所にまとめる）
// ---------------------------------------------------------------------------

export type WorkEntityOpenPlan =
  | { kind: "chia"; section: WorkEntitySection }
  | {
      kind: "session";
      sessionId: string;
      /** Epic の子として開く場合の Epic。単発セッションなら undefined。 */
      epicId: string | undefined;
      /** 別のプロジェクトのセッションなら、先に切り替えるプロジェクト。 */
      switchProjectId: string | undefined;
    };

export interface WorkEntityOpenContext {
  activeProjectId: string | undefined;
  /** 今のプロジェクトで、そのセッションが入っている Epic を引く。 */
  findEpicIdOfSession: (sessionId: string) => string | undefined;
}

/**
 * 開く先を決める。単発セッションとして渡された ID でも、今のプロジェクトで Epic に合流していれば
 * Epic の子として開く（Chia の提案から作ったセッションが後で Epic に移った場合など）。
 * 別のプロジェクトの Epic は切り替えるまで引けないので、参照の種別のとおりに開く。
 */
export function resolveWorkEntityOpen(
  ref: WorkEntityRef,
  section: WorkEntitySection | undefined,
  context: WorkEntityOpenContext
): WorkEntityOpenPlan {
  switch (ref.kind) {
    case "chia_resident":
      return { kind: "chia", section: section ?? "conversation" };
    case "chia_bot_task":
      // 実行セッションは quickSessions に入らず開く先がない（設計書 8章の6）。委任した会話を開く。
      return { kind: "chia", section: "conversation" };
    case "quick_session":
    case "epic_sub_item": {
      const switchProjectId =
        ref.projectId && ref.projectId !== context.activeProjectId ? ref.projectId : undefined;
      const epicId =
        ref.kind === "epic_sub_item"
          ? ref.epicId
          : switchProjectId
            ? undefined
            : context.findEpicIdOfSession(ref.sessionId);
      return { kind: "session", sessionId: ref.sessionId, epicId, switchProjectId };
    }
  }
}

/** 要対応キューの項目の開く先。読み込み時に決めた `ref` があればそれを使う。 */
export function resolveAttentionItemTarget(item: {
  id: string;
  projectId?: string | undefined;
  epicId?: string | undefined;
  ref?: WorkEntityRef | undefined;
  section?: WorkEntitySection | undefined;
}): { ref: WorkEntityRef; section: WorkEntitySection | undefined } {
  if (item.ref) return { ref: item.ref, section: item.section };
  const ref: WorkEntityRef = item.epicId
    ? { kind: "epic_sub_item", sessionId: item.id, epicId: item.epicId, projectId: item.projectId }
    : { kind: "quick_session", sessionId: item.id, projectId: item.projectId };
  return { ref, section: undefined };
}
