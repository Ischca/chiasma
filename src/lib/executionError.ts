import { isResumeSessionNotFoundText } from "./sessionStream";
import type { SessionLogEntry } from "../types/kanban";

export type ExecutionErrorKind =
  | "rate_limit"
  | "quota"
  | "overloaded"
  | "model"
  | "auth"
  | "resume"
  | "generic";

export type ExecutionErrorAction = "switch_model" | "model" | "auth" | "retry";

export interface ExecutionErrorDescription {
  kind: ExecutionErrorKind;
  title: string;
  source: string;
  message: string;
  impact: string;
  nextAction: string;
  action: ExecutionErrorAction;
  resetsAtEpoch?: number | undefined;
}

export function isGenericExitError(text: string): boolean {
  return /^(?:ACP )?プロセスが終了コード -?\d+ で終了しました$/.test(text.trim());
}

const AUTH_ERROR_PATTERN =
  /unauthorized|unauthenticated|authentication|not authenticated|not logged in|auth required|invalid[_ ]api[_ ]key|token expired|expired token|login required|please log ?in|re-?authenticate|\b401\b|ログインが必要|認証が必要|認証切れ|再ログイン待ち/i;

/**
 * CLI が「終了コード N」だけを返したとき、同じ実行の stderr から原因の行を探す。
 * エラーカードと状態判定が同じ行を見るように、ここで一本化する。
 */
export function findFailureDiagnostic(
  entries: readonly SessionLogEntry[],
  failure?: SessionLogEntry
): SessionLogEntry | undefined {
  if (!failure || !isGenericExitError(failure.content)) return undefined;
  const diagnostics = [...entries].reverse().filter((entry) =>
    entry.eventKind === "stderr_line" && entry.managedRun === failure.managedRun
  );
  return diagnostics.find((entry) => isResumeSessionNotFoundText(entry.content)) ??
    diagnostics.find((entry) => AUTH_ERROR_PATTERN.test(entry.content)) ??
    diagnostics.find((entry) => /\b(?:error|fatal)\b/i.test(entry.content));
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function normalizeEpochSeconds(value: number): number | undefined {
  if (!Number.isFinite(value) || value <= 0) return undefined;
  return value > 1_000_000_000_000 ? Math.floor(value / 1000) : Math.floor(value);
}

function parseCandidateEpoch(candidate: unknown): number | undefined {
  if (typeof candidate === "number") {
    return normalizeEpochSeconds(candidate);
  }
  if (typeof candidate !== "string") {
    return undefined;
  }
  const parsedNum = Number(candidate);
  if (Number.isFinite(parsedNum) && parsedNum > 0) {
    const normalized = normalizeEpochSeconds(parsedNum);
    if (normalized) return normalized;
  }
  const parsedDate = Date.parse(candidate);
  return Number.isFinite(parsedDate) ? normalizeEpochSeconds(parsedDate) : undefined;
}

function extractEpochFromPayload(
  payload?: Record<string, unknown>
): number | undefined {
  if (!payload) return undefined;
  const numericFields = [
    payload["resets_at_epoch"],
    payload["resetsAtEpoch"],
    payload["resets_at"],
    payload["reset_at"],
  ];
  for (const candidate of numericFields) {
    const normalized = parseCandidateEpoch(candidate);
    if (normalized) return normalized;
  }

  const retryAfter = payload["retry_after"] ?? payload["retryAfter"];
  if (typeof retryAfter === "number" && Number.isFinite(retryAfter) && retryAfter > 0) {
    return Math.floor(Date.now() / 1000 + retryAfter);
  }
  return undefined;
}

function parseEpochFromMatch(match: RegExpMatchArray | null): number | undefined {
  const raw = match?.[1];
  return raw ? normalizeEpochSeconds(Number(raw)) : undefined;
}

function parseRelativeEpoch(text: string): number | undefined {
  const relativeMatch = text.match(
    /(?:retry\s+after|try\s+again\s+in|resets?\s+in)\s+(\d+)\s*(s|sec|secs|second|seconds|m|min|mins|minute|minutes|h|hr|hrs|hour|hours)\b/i
  );
  const amountRaw = relativeMatch?.[1];
  const unitRaw = relativeMatch?.[2];
  if (!amountRaw || !unitRaw) return undefined;
  const amount = Number(amountRaw);
  if (!Number.isFinite(amount) || amount <= 0) return undefined;
  const unit = unitRaw.toLowerCase();
  const multiplier = unit.startsWith("h") ? 3600 : unit.startsWith("m") ? 60 : 1;
  return Math.floor(Date.now() / 1000 + amount * multiplier);
}

function extractEpochFromText(text: string): number | undefined {
  // Match explicit `|<epoch>` markers emitted by bridge/CLI diagnostics.
  const pipeEpoch = parseEpochFromMatch(text.match(/\|(\d{10,13})(?:\b|$)/));
  if (pipeEpoch) return pipeEpoch;

  const keyEpoch = parseEpochFromMatch(
    text.match(
      /(?:resets?_at(?:_epoch)?|reset(?:s)?\s+(?:at|in)|available\s+at)\s*[:=]?\s*(\d{10,13})\b/i
    )
  );
  if (keyEpoch) return keyEpoch;

  const relativeEpoch = parseRelativeEpoch(text);
  if (relativeEpoch) return relativeEpoch;

  const isoMatch = text.match(/\b(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z)\b/);
  const parsedDate = isoMatch?.[1] ? Date.parse(isoMatch[1]) : Number.NaN;
  return Number.isFinite(parsedDate) ? normalizeEpochSeconds(parsedDate) : undefined;
}

function extractResetEpoch(
  text: string,
  payload?: Record<string, unknown>
): number | undefined {
  return extractEpochFromPayload(payload) ?? extractEpochFromText(text);
}

function formatResetHintJa(resetsAtEpoch?: number): string {
  if (!resetsAtEpoch) return "";
  const date = new Date(resetsAtEpoch * 1000);
  if (Number.isNaN(date.getTime())) return "";
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  const diffMin = Math.max(1, Math.ceil((resetsAtEpoch * 1000 - Date.now()) / 60000));
  return diffMin <= 180
    ? `${hh}:${mm}頃（約${diffMin}分後）にリセット予定です。`
    : `${hh}:${mm}頃にリセット予定です。`;
}

function extractMessageFromJsonRecord(nested: Record<string, unknown>, rawSource: string): string {
  const candidates = [
    nested["message"],
    nested["error_message"],
    nested["reason"],
    nested["detail"],
    nested["summary"],
  ];
  for (const c of candidates) {
    if (typeof c === "string" && c.trim()) return c.trim();
  }
  const errCode = typeof nested["code"] === "string" ? nested["code"].trim() : "";
  return errCode ? `エラーコード: ${errCode}` : rawSource;
}

function parseErrorPayload(rawSource: string): {
  message: string;
  code: string;
  isRawJson: boolean;
  payloadError?: Record<string, unknown>;
} {
  try {
    const payload: unknown = JSON.parse(rawSource);
    if (!isRecord(payload)) {
      return { message: rawSource, code: "", isRawJson: false };
    }
    const nested = isRecord(payload["error"]) ? payload["error"] : payload;
    return {
      message: extractMessageFromJsonRecord(nested, rawSource),
      code: typeof nested["code"] === "string" ? nested["code"] : "",
      isRawJson: true,
      payloadError: nested,
    };
  } catch {
    return { message: rawSource, code: "", isRawJson: false };
  }
}

function sanitizeHumanCause(text: string, isRawJson: boolean): string {
  const trimmed = text.trim();
  if (!trimmed) return "実行中にエラーが発生しました。";
  if (/approval\s+policy\s+is\s+never/i.test(trimmed)) {
    return "実行承認ポリシーが「never」に設定されているため、確認が必要な操作を実行できませんでした。";
  }
  if (/enoent|no such file or directory|作業ディレクトリ.*存在|worktree.*missing|does not exist/i.test(trimmed)) {
    return "作業ディレクトリまたは対象パスが見つからないため、処理を続行できませんでした。";
  }
  if (/\bexit_failure\b/i.test(trimmed) || isGenericExitError(trimmed)) {
    const cleaned = trimmed
      .replace(/\bexit_failure\b\s*[:：-]?\s*/gi, "")
      .replace(/\{[\s\S]*\}/g, "")
      .trim();
    return cleaned || "エージェントの実行プロセスが異常終了しました。";
  }
  if (isRawJson && trimmed.startsWith("{")) {
    return "プロバイダーから構造化エラーが返されました（原文は詳細を参照）。";
  }
  return trimmed;
}

interface ErrorMatchRule {
  kind: ExecutionErrorKind;
  codes: readonly string[];
  pattern: RegExp;
  title: string;
  action: ExecutionErrorAction;
  impact: string;
  nextAction: string;
  buildMessage: (resetHint: string) => string;
}

const ERROR_MATCH_RULES: readonly ErrorMatchRule[] = [
  {
    kind: "auth",
    codes: ["unauthorized", "authentication_error"],
    pattern: AUTH_ERROR_PATTERN,
    title: "ログインを確認してください",
    action: "auth",
    impact: "このエージェントでの処理が停止しています（完了扱いではありません）。",
    nextAction: "再ログインするか、別のエージェントに切り替えて再試行してください。",
    buildMessage: () =>
      "認証が切れているか未ログインです。再ログインするか、別のエージェントに切り替えて続行してください。",
  },
  {
    kind: "quota",
    codes: ["insufficient_quota", "quota_exceeded"],
    pattern:
      /insufficient_quota|quota\s*exceeded|usage\s*limit|billing|credit\s*balance|利用上限|クォータ/i,
    title: "利用上限（クォータ）に達しました",
    action: "switch_model",
    impact: "現在のモデル・プロバイダーでは応答を生成できません。",
    nextAction: "別のモデルまたはプロバイダーに切り替えて再実行してください。",
    buildMessage: (resetHint) =>
      resetHint
        ? `${resetHint}利用上限に達しています。`
        : "利用上限に達しています。",
  },
  {
    kind: "rate_limit",
    codes: ["rate_limit_exceeded"],
    pattern:
      /rate[_ ]?limit|too many requests|\b429\b|requests per minute|tokens per minute|limit_reached|レート制限/i,
    title: "レート制限に達しました",
    action: "switch_model",
    impact: "一時的にリクエストが制限され、応答が中断しています。",
    nextAction: "時間をおいて再実行するか、別のモデルに切り替えてください。",
    buildMessage: (resetHint) =>
      resetHint
        ? `${resetHint}一時的なレート制限に達しました。`
        : "一時的なレート制限に達しました。",
  },
  {
    kind: "overloaded",
    codes: ["overloaded_error"],
    pattern: /overloaded|server is busy|temporarily unavailable|at capacity|\b503\b|\b529\b/i,
    title: "モデルサーバーが混雑しています",
    action: "switch_model",
    impact: "サーバー高負荷のため応答を完了できませんでした。",
    nextAction: "少し待って再実行するか、別のモデルに切り替えてください。",
    buildMessage: () =>
      "サーバーが一時的に高負荷です。",
  },
  {
    kind: "model",
    codes: ["model_not_found"],
    pattern: /model.*(?:not supported|not found|does not exist)|unsupported model/i,
    title: "このモデルは利用できません",
    action: "model",
    impact: "選択中のモデルでは処理を開始できません。",
    nextAction: "別のモデルを選択するか、CLI のバージョン・接続状態を確認してください。",
    buildMessage: () =>
      "指定されたモデルが未対応または見つかりませんでした。",
  },
];

function resolveGenericAdvice(message: string): { impact: string; nextAction: string } {
  if (/approval\s+policy\s+is\s+never/i.test(message)) {
    return {
      impact: "承認が必要なコマンドや変更がブロックされ、処理が停止しています。",
      nextAction: "承認モードを確認・変更してから再試行してください。",
    };
  }
  if (/enoent|no such file or directory|作業ディレクトリ|worktree|does not exist/i.test(message)) {
    return {
      impact: "対象ディレクトリを参照できず、このターンは完了していません。",
      nextAction: "リポジトリ / Worktree のパスを確認し、必要なら再作成して再試行してください。",
    };
  }
  return {
    impact: "この処理は完了していません（完了扱いではありません）。",
    nextAction: "技術詳細を確認のうえ、再試行または設定見直しを行ってください。",
  };
}

export function describeExecutionError(
  raw: string,
  diagnostic?: string
): ExecutionErrorDescription {
  const error = raw.trim();
  const trimmedDiagnostic = diagnostic?.trim();
  const source = (!error || isGenericExitError(error)) && trimmedDiagnostic
    ? trimmedDiagnostic
    : error;
  const { message, code, isRawJson, payloadError } = parseErrorPayload(source);
  const resetsAtEpoch = extractResetEpoch(`${source}\n${message}`, payloadError);
  const resetHint = formatResetHintJa(resetsAtEpoch);

  if (isResumeSessionNotFoundText(message)) {
    return {
      kind: "resume",
      source,
      title: "CLIの会話を再開できませんでした",
      message: sanitizeHumanCause(message, isRawJson),
      impact: "前回の会話コンテキストを引き継げず停止しています。",
      nextAction: "再試行で新しい会話として続行してください。",
      action: "retry",
      resetsAtEpoch,
    };
  }

  const matched = ERROR_MATCH_RULES.find(
    (rule) => rule.codes.includes(code) || rule.pattern.test(message)
  );
  if (matched) {
    return {
      kind: matched.kind,
      source,
      title: matched.title,
      message: matched.buildMessage(resetHint),
      impact: matched.impact,
      nextAction: matched.nextAction,
      action: matched.action,
      resetsAtEpoch,
    };
  }

  const cleanMessage = sanitizeHumanCause(message, isRawJson);
  const advice = resolveGenericAdvice(`${source}\n${message}`);
  return {
    kind: "generic",
    source,
    title: "実行を完了できませんでした",
    message: cleanMessage,
    impact: advice.impact,
    nextAction: advice.nextAction,
    action: "retry",
    resetsAtEpoch,
  };
}
