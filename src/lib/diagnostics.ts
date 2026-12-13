import type { SessionLogEntry } from "../types/kanban";

export type DiagnosticSeverity = "info" | "warning" | "error";

export type DiagnosticCategory =
  | "stdin_info"
  | "mcp_wait"
  | "approval_warning"
  | "config_warning"
  | "mcp_auth_or_startup"
  | "turn_failure"
  | "cli_diagnostic";

export interface ClassifiedDiagnostic {
  severity: DiagnosticSeverity;
  category: DiagnosticCategory;
  label: string;
  serviceName?: string | undefined;
  recoveryHint?: string | undefined;
}

export interface AggregatedDiagnosticItem {
  key: string;
  representative: SessionLogEntry;
  classification: ClassifiedDiagnostic;
  count: number;
  details: string[];
  summary: string;
}

const STDIN_INFO_RE =
  /reading\s+(?:additional\s+)?(?:prompt|input)\s+from\s+stdin|標準入力からプロンプト/i;
const APPROVAL_WARNING_RE =
  /approval[_ -]?policy|approvals[_ -]?reviewer|ask_permission|--approve-for-me|execpolicy|承認モード|承認ポリシー|approval\s+(?:warning|conflict|disabled|skipped)/i;
const CONFIG_WARNING_RE =
  /config\.toml|invalid optional setting|unrecognized|deprecated|deprecation|unknown\s+(?:key|field)|configwarning|model_reasoning_effort/i;
const MCP_WAIT_RE =
  /starting\s+mcp|waiting\s+for\s+mcp|connecting\s+to\s+mcp|initializing\s+mcp|reconnecting|startup\s+still\s+pending|omitted\s+from\s+this\s+turn|起動待ち|接続待機/i;
const MCP_CONTEXT_RE = /\bmcp\b|mcp_servers|mcpServer|oauth|elicitation/i;
const MCP_FAIL_RE =
  /fail|error|timeout|timed\s*out|broken\s*pipe|401|unauthorized|unauthenticated|authrequired|auth|token|handshake|closed|refused|unavailable|起動失敗|認証/i;

const SERVICE_STOPWORDS = new Set([
  "unavailable",
  "failed",
  "error",
  "startup",
  "auth",
  "not",
  "client",
  "for",
  "is",
  "status",
  "server",
]);

const SERVICE_PATTERNS: RegExp[] = [
  /\bserver_name=["'`]([A-Za-z0-9._-]+)["'`]/i,
  /\bserver=["'`]([A-Za-z0-9._-]+)["'`]/i,
  /\bMCP\s+client\s+for\s+["'`]([A-Za-z0-9._-]+)["'`]/i,
  /\bMCP:([A-Za-z0-9._-]+)/,
  /mcp_servers\.([A-Za-z0-9._-]+)/,
  /\[([A-Za-z0-9._-]+)\]\s*(?:MCP|auth|oauth|startup)/i,
  /\bMCP\s+server\s+["'`]([A-Za-z0-9._-]+)["'`]/i,
  /\bMCP\s+server\s+([A-Za-z0-9._-]+)/i,
];

function extractServiceName(text: string): string | undefined {
  for (const re of SERVICE_PATTERNS) {
    const match = text.match(re);
    const name = match?.[1]?.trim();
    if (name && !SERVICE_STOPWORDS.has(name.toLowerCase())) {
      return name;
    }
  }
  return undefined;
}

function buildRecoveryHint(
  category: DiagnosticCategory,
  text: string,
  serviceName?: string
): string | undefined {
  if (category === "mcp_auth_or_startup") {
    const isAuth = /authrequired|401|unauthorized|unauthenticated|auth|oauth|token|login|認証/i.test(text);
    if (isAuth) {
      return serviceName
        ? `codex mcp list で ${serviceName} の登録を確認し、登録済みなら codex mcp login ${serviceName}（未登録の自動検出MCPは codex mcp add ${serviceName} --url <URL> 後に login、不要なら設定で無効化）`
        : "codex mcp list で対象 MCP サーバーの登録・認証状態を確認し、登録済みなら codex mcp login <name>（未登録の自動検出MCPは codex mcp add 後に login、不要なら設定で無効化）";
    }
    return serviceName
      ? `${serviceName} の起動・接続を確認してください（不要な場合は設定で無効化）`
      : "MCP サーバーの起動・接続を確認してください（不要な場合は設定で無効化）";
  }
  if (category === "config_warning") {
    if (/network_access/i.test(text)) {
      return "config.toml の無効なトップレベル network_access は削除してください（通信を明示的に許可したい場合のみ [sandbox_workspace_write] 配下へ移動）";
    }
    if (/chronicle|under development/i.test(text)) {
      return "開発中フラグ (codex features list) の警告です。不要なら [features] から削除してください";
    }
  }
  return undefined;
}

/**
 * Classifies a CLI diagnostic (`stderr_line`) or failure entry into `info`, `warning`, or `error`
 * so harmless notices and non-fatal warnings are never presented as execution failures.
 */
export function classifyDiagnostic(text: string, isFailure = false): ClassifiedDiagnostic {
  if (isFailure) {
    return { severity: "error", category: "turn_failure", label: "実行失敗" };
  }
  const serviceName = extractServiceName(text);
  if (STDIN_INFO_RE.test(text)) {
    return { severity: "info", category: "stdin_info", label: "標準入力", serviceName };
  }
  if (MCP_WAIT_RE.test(text)) {
    return { severity: "info", category: "mcp_wait", label: "起動待ち", serviceName };
  }
  if (APPROVAL_WARNING_RE.test(text)) {
    return { severity: "warning", category: "approval_warning", label: "承認警告", serviceName };
  }
  if (CONFIG_WARNING_RE.test(text) || /\bnetwork_access\b|\bchronicle\b/i.test(text)) {
    return {
      severity: "warning",
      category: "config_warning",
      label: "設定警告",
      serviceName,
      recoveryHint: buildRecoveryHint("config_warning", text, serviceName),
    };
  }
  if (MCP_CONTEXT_RE.test(text) && MCP_FAIL_RE.test(text)) {
    return {
      severity: "warning",
      category: "mcp_auth_or_startup",
      label: "MCP認証・起動",
      serviceName,
      recoveryHint: buildRecoveryHint("mcp_auth_or_startup", text, serviceName),
    };
  }
  return { severity: "warning", category: "cli_diagnostic", label: "CLI警告", serviceName };
}

/**
 * Normalizes volatile timestamps, PIDs, UUIDs, and durations in a diagnostic message
 * while preserving service names and core text for safe per-turn deduplication.
 */
export function normalizeDiagnosticKey(
  text: string,
  classification: ClassifiedDiagnostic
): string {
  const normalized = text
    .replace(/\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2})?/g, "<ts>")
    .replace(/\b\d{2}:\d{2}:\d{2}(?:\.\d+)?\b/g, "<time>")
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, "<uuid>")
    .replace(/\b(?:pid|port|emittedAtMs|req|requestId|id)=\S+/gi, "<id>")
    .replace(/\b\d+(?:\.\d+)?\s*(?:ms|s)\b/gi, "<dur>")
    .replace(/\b\d{10,13}\b/g, "<epoch>")
    .replace(/\s+/g, " ")
    .trim();
  return `${classification.category}:${classification.serviceName ?? ""}:${normalized}`;
}

function isContinuationLine(text: string, prevText?: string): boolean {
  if (/^(?:[ \t]{2,}|\||at\s+|Caused by:|Note:|Help:|-->|-\s+)/i.test(text)) {
    return true;
  }
  if (prevText && CONFIG_WARNING_RE.test(prevText)) {
    const trimmed = text.trim();
    if (
      /^[A-Za-z0-9_.-]+\s*=\s*\S+/.test(trimmed) ||
      /^\[[A-Za-z0-9_.-]+\]$/.test(trimmed) ||
      /^`?[A-Za-z0-9_.-]+`?$/.test(trimmed) ||
      /^user\s+\([^)]*config\.toml\):/i.test(trimmed) ||
      /^\d+\s*\|/.test(trimmed)
    ) {
      return true;
    }
  }
  return false;
}

function summarizeDiagnostic(text: string): string {
  const firstLine = text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find((line) => line.length > 0) ?? text.trim();
  return firstLine.length > 140 ? `${firstLine.slice(0, 137)}...` : firstLine;
}

/**
 * Coalesces multi-line continuation `stderr_line` entries and deduplicates repeated diagnostics
 * within a single turn's folded work-log block.
 */
export function aggregateDiagnosticEntries(
  entries: readonly SessionLogEntry[]
): AggregatedDiagnosticItem[] {
  const blocks: { entry: SessionLogEntry; text: string }[] = [];
  for (const entry of entries) {
    const raw = entry.content;
    if (!raw.trim()) continue;
    const prev = blocks[blocks.length - 1];
    if (prev && isContinuationLine(raw, prev.text)) {
      prev.text = `${prev.text}\n${raw}`;
    } else {
      blocks.push({ entry, text: raw });
    }
  }

  const items: AggregatedDiagnosticItem[] = [];
  const byKey = new Map<string, AggregatedDiagnosticItem>();
  for (const block of blocks) {
    const classification = classifyDiagnostic(block.text, false);
    const key = normalizeDiagnosticKey(block.text, classification);
    const existing = byKey.get(key);
    if (existing) {
      existing.count += 1;
      if (!existing.details.includes(block.text)) {
        existing.details.push(block.text);
      }
      continue;
    }
    const item: AggregatedDiagnosticItem = {
      key,
      representative: block.entry,
      classification,
      count: 1,
      details: [block.text],
      summary: summarizeDiagnostic(block.text),
    };
    byKey.set(key, item);
    items.push(item);
  }
  return items;
}
