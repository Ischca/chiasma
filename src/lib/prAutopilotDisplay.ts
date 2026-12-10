/**
 * PR 自動対応の表示用の判断。モード名、状態の短い言葉、最終確認時刻の文言を作る純関数。
 * 判断（planner）が持つ status 文言を、画面向けの短い言葉に写すだけで、行動の決定には関わらない。
 */
import type { EpicSubItem, PrAutopilotConfig, PrAutopilotMode, QuickStandaloneSession } from "../types/kanban";
import { getWatchedOpenPrNumber } from "./prAutopilotGuards";

export interface PrAutopilotModeOption {
  mode: PrAutopilotMode;
  label: string;
  hint: string;
}

export const PR_AUTOPILOT_MODE_OPTIONS: readonly PrAutopilotModeOption[] = [
  { mode: "off", label: "オフ", hint: "何もしない" },
  { mode: "watch", label: "監視のみ", hint: "状態を見て知らせる" },
  { mode: "auto_fix", label: "自動修正", hint: "競合・CI・レビュー指摘を直す" },
  { mode: "auto_fix_merge", label: "自動修正とマージ", hint: "条件が揃ったらマージする" },
];

export const PR_AUTOPILOT_MERGE_CONDITIONS: readonly string[] = [
  "チェックがすべて成功している",
  "未解決のレビュースレッドがない",
  "変更要求がない",
  "ドラフトではない",
  "ブランチ保護を満たしている",
];

export function prAutopilotModeLabel(mode: PrAutopilotMode): string {
  return PR_AUTOPILOT_MODE_OPTIONS.find((o) => o.mode === mode)?.label ?? "オフ";
}

export type PrAutopilotTone = "idle" | "watching" | "working" | "ready" | "done" | "attention";

export interface PrAutopilotDisplay {
  tone: PrAutopilotTone;
  label: string;
  /** 要対応の理由など、ラベルに続けて出す補足。 */
  detail?: string | undefined;
}

/** 修正・push・マージができない理由。モードが auto_fix 以上のときだけ意味を持つ。 */
export type PrAutopilotBlock = "branch_mismatch" | "current_branch" | "no_worktree";

const BLOCK_REASON: Record<PrAutopilotBlock, string> = {
  branch_mismatch: "ブランチが違うため修正しません",
  current_branch: "作業ブランチを直接使っているため修正しません",
  no_worktree: "worktree がないため修正しません",
};

export function describePrAutopilotBlock(block: PrAutopilotBlock): string {
  return `監視のみ（${BLOCK_REASON[block]}）`;
}

type StatusRule = readonly [test: (s: string) => boolean, tone: PrAutopilotTone, label: string, keepDetail?: boolean];

const STATUS_RULES: readonly StatusRule[] = [
  [(s) => s === "マージ済み", "done", "マージ済み"],
  [(s) => s === "クローズ済み", "done", "クローズ済み"],
  [(s) => s.startsWith("マージ可能"), "ready", "マージできます"],
  [(s) => s === "マージ中", "working", "マージ中"],
  [(s) => s.includes("失敗しました"), "attention", "要対応", true],
  [(s) => s.startsWith("push 済み") || s === "エージェントが push 済み", "working", "push 済み"],
  [(s) => s.includes("push しています"), "working", "push 中"],
  [(s) => s.includes("自動修正中"), "working", "修正を依頼中"],
  [(s) => s.includes("取り込み中"), "working", "ブランチを更新中"],
  [(s) => s === "CI 実行待ち", "watching", "CI 待ち"],
  [(s) => s.includes("作業中のため待機"), "watching", "作業中のため待機"],
  [(s) => s === "待機中", "watching", "監視中"],
];

function describeFromStatus(status: string): PrAutopilotDisplay {
  const s = status.trim();
  if (s === "") return { tone: "watching", label: "監視中" };
  if (s.startsWith("要対応")) return { tone: "attention", label: "要対応", detail: s.replace(/^要対応[:：]\s*/, "") };
  const rule = STATUS_RULES.find(([test]) => test(s));
  if (!rule) return { tone: "watching", label: s };
  return { tone: rule[1], label: rule[2], ...(rule[3] ? { detail: s } : {}) };
}

/** 監視のみで止まっている指摘（「CI 失敗（監視のみ）」など）は、そのまま状況として見せる。 */
export function describePrAutopilot(params: {
  config: PrAutopilotConfig | undefined;
  block?: PrAutopilotBlock | undefined;
}): PrAutopilotDisplay {
  const mode = params.config?.mode ?? "off";
  if (mode === "off") return { tone: "idle", label: "オフ" };
  const state = params.config?.state;
  const escalation = mode === "watch" || params.block ? undefined : state?.escalation;
  if (escalation) return { tone: "attention", label: "要対応", detail: escalation.reason };
  return describeFromStatus(state?.status ?? "");
}

/** 「たった今」「3分前」のような相対表記。未確認なら undefined。 */
export function formatCheckedAgo(checkedAt: number | undefined, nowMs: number): string | undefined {
  if (checkedAt === undefined) return undefined;
  const sec = Math.max(0, Math.floor((nowMs - checkedAt) / 1000));
  if (sec < 60) return "たった今";
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}分前`;
  const hour = Math.floor(min / 60);
  if (hour < 24) return `${hour}時間前`;
  return `${Math.floor(hour / 24)}日前`;
}

export interface SessionPrAutopilotView {
  prNumber: number;
  config: PrAutopilotConfig | undefined;
  block: PrAutopilotBlock | undefined;
  onChangeMode: (mode: PrAutopilotMode) => void;
}

/**
 * セッションの PR カードに出す自動対応の入力。監視の対象になる OPEN の PR がなければ undefined。
 * ブランチの食い違いは PR の headRefName が要るため、カード側で補う。
 */
export function buildSessionPrAutopilotProps(
  session: EpicSubItem | QuickStandaloneSession | null | undefined,
  onChangeMode: (mode: PrAutopilotMode) => void,
): SessionPrAutopilotView | undefined {
  if (!session) return undefined;
  const prNumber = getWatchedOpenPrNumber(session);
  if (prNumber === undefined) return undefined;
  const block: PrAutopilotBlock | undefined =
    session.worktreeMode === "current_branch" ? "current_branch" : !session.worktreePath ? "no_worktree" : undefined;
  return { prNumber, config: session.prAutopilot, block, onChangeMode };
}
