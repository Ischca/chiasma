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

function parseErrorPayload(rawSource: string): {
  message: string;
  code: string;
  payloadError?: Record<string, unknown>;
} {
  try {
    const payload: unknown = JSON.parse(rawSource);
    if (!isRecord(payload)) {
      return { message: rawSource, code: "" };
    }
    const nested = isRecord(payload["error"]) ? payload["error"] : payload;
    return {
      message: typeof nested["message"] === "string" ? nested["message"] : rawSource,
      code: typeof nested["code"] === "string" ? nested["code"] : "",
      payloadError: nested,
    };
  } catch {
    return { message: rawSource, code: "" };
  }
}

interface ErrorMatchRule {
  kind: ExecutionErrorKind;
  codes: readonly string[];
  pattern: RegExp;
  title: string;
  action: ExecutionErrorAction;
  buildMessage: (resetHint: string) => string;
}

const ERROR_MATCH_RULES: readonly ErrorMatchRule[] = [
  {
    kind: "auth",
    codes: ["unauthorized", "authentication_error"],
    pattern: AUTH_ERROR_PATTERN,
    title: "ログインを確認してください",
    action: "auth",
    buildMessage: () =>
      "設定の「エージェント & CLI」で接続状態を確認し、再ログイン後に再実行してください。すぐに続けたい場合は、別のエージェントに切り替えて再実行できます。",
  },
  {
    kind: "quota",
    codes: ["insufficient_quota", "quota_exceeded"],
    pattern:
      /insufficient_quota|quota\s*exceeded|usage\s*limit|billing|credit\s*balance|利用上限|クォータ/i,
    title: "利用上限（クォータ）に達しました",
    action: "switch_model",
    buildMessage: (resetHint) =>
      resetHint
        ? `${resetHint}別のモデルやプロバイダーに切り替えて続行できます。`
        : "利用上限に達しています。別のモデルやプロバイダーに切り替えるか、プラン状態を確認してください。",
  },
  {
    kind: "rate_limit",
    codes: ["rate_limit_exceeded"],
    pattern:
      /rate[_ ]?limit|too many requests|\b429\b|requests per minute|tokens per minute|limit_reached|レート制限/i,
    title: "レート制限に達しました",
    action: "switch_model",
    buildMessage: (resetHint) =>
      resetHint
        ? `${resetHint}待ってから再実行するか、別のモデルに切り替えてください。`
        : "一時的なレート制限に達しました。少し待って再実行するか、別のモデルに切り替えてください。",
  },
  {
    kind: "overloaded",
    codes: ["overloaded_error"],
    pattern: /overloaded|server is busy|temporarily unavailable|at capacity|\b503\b|\b529\b/i,
    title: "モデルサーバーが混雑しています",
    action: "switch_model",
    buildMessage: () =>
      "サーバーが一時的に高負荷です。少し待って再実行するか、別のモデルに切り替えてください。",
  },
  {
    kind: "model",
    codes: ["model_not_found"],
    pattern: /model.*(?:not supported|not found|does not exist)|unsupported model/i,
    title: "このモデルは利用できません",
    action: "model",
    buildMessage: () =>
      "CLIのバージョン・接続状態を確認して再試行するか、別のモデルを選択してください。",
  },
];

export function describeExecutionError(
  raw: string,
  diagnostic?: string
): ExecutionErrorDescription {
  const error = raw.trim();
  const trimmedDiagnostic = diagnostic?.trim();
  const source = (!error || isGenericExitError(error)) && trimmedDiagnostic
    ? trimmedDiagnostic
    : error;
  const { message, code, payloadError } = parseErrorPayload(source);
  const resetsAtEpoch = extractResetEpoch(`${source}\n${message}`, payloadError);
  const resetHint = formatResetHintJa(resetsAtEpoch);

  if (isResumeSessionNotFoundText(message)) {
    return {
      kind: "resume",
      source,
      title: "CLIの会話を再開できませんでした",
      message,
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
      action: matched.action,
      resetsAtEpoch,
    };
  }

  return {
    kind: "generic",
    source,
    title: "実行を完了できませんでした",
    message: message || "時間をおいて再実行してください。",
    action: "retry",
    resetsAtEpoch,
  };
}
