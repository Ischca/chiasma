declare global {
  interface Window {
    __CHIASMA_BRIDGE_BASE_URL__?: string | undefined;
    __CHIASMA_AUTH_TOKEN__?: string | undefined;
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function getHttpBridgeBaseUrl(): string {
  if (typeof window === "undefined") return "http://127.0.0.1:43110";
  const bridgeUrl = window.__CHIASMA_BRIDGE_BASE_URL__;
  if (typeof bridgeUrl === "string" && bridgeUrl.trim()) {
    return bridgeUrl.trim().replace(/\/+$/, "");
  }
  if (
    (window.location.protocol === "http:" || window.location.protocol === "https:") &&
    window.location.origin
  ) {
    return window.location.origin.replace(/\/+$/, "");
  }
  return "http://127.0.0.1:43110";
}

export const BRIDGE_BASE_URL =
  typeof window !== "undefined" &&
  window.location.protocol === "chiasma:"
    ? "chiasma://app"
    : getHttpBridgeBaseUrl();

export function getAuthToken(): string {
  if (typeof window === "undefined") return "";
  const authToken = window.__CHIASMA_AUTH_TOKEN__;
  if (typeof authToken === "string" && authToken.trim()) {
    return authToken.trim();
  }
  try {
    const q = new URLSearchParams(window.location.search || "").get("token");
    if (q && q.trim()) return q.trim();
  } catch {
    // ignore malformed URLSearchParams
  }
  return "";
}

export function withAuthUrl(pathOrUrl: string): string {
  const token = getAuthToken();
  const base = pathOrUrl.startsWith("http") || pathOrUrl.startsWith("chiasma:")
    ? pathOrUrl
    : `${BRIDGE_BASE_URL}${pathOrUrl.startsWith("/") ? "" : "/"}${pathOrUrl}`;
  if (!token) return base;
  const sep = base.includes("?") ? "&" : "?";
  return `${base}${sep}token=${encodeURIComponent(token)}`;
}

export async function apiFetch(
  pathOrUrl: string,
  init: RequestInit = {}
): Promise<Response> {
  const url =
    pathOrUrl.startsWith("http") || pathOrUrl.startsWith("chiasma:")
      ? pathOrUrl
      : `${BRIDGE_BASE_URL}${pathOrUrl.startsWith("/") ? "" : "/"}${pathOrUrl}`;
  const headers = new Headers(init.headers || {});
  const token = getAuthToken();
  if (token && !headers.has("X-Chiasma-Token")) {
    headers.set("X-Chiasma-Token", token);
  }
  if (
    init.body &&
    typeof init.body === "string" &&
    !headers.has("Content-Type")
  ) {
    headers.set("Content-Type", "application/json");
  }
  return fetch(url, { ...init, headers });
}

export async function apiJson<T = Record<string, unknown>>(
  pathOrUrl: string,
  init: RequestInit = {}
): Promise<T> {
  const res = await apiFetch(pathOrUrl, init);
  const text = await res.text();
  if (!res.ok) {
    let msg = `HTTP ${res.status}`;
    try {
      const errObj: unknown = JSON.parse(text);
      const errVal = isRecord(errObj) ? errObj["error"] : undefined;
      if (typeof errVal === "string" || typeof errVal === "number") {
        msg = String(errVal);
      }
    } catch {
      if (text.trim()) msg = text.slice(0, 180);
    }
    throw new Error(msg);
  }
  try {
    // eslint-disable-next-line @typescript-eslint/consistent-type-assertions -- 呼び出し元が期待するジェネリックJSONレスポンス型へブリッジ境界で返すため
    return JSON.parse(text) as T;
  } catch {
    throw new Error("サーバーから不正な JSON 応答を受信しました");
  }
}

export interface SessionStreamEventPayload {
  kind: string;
  session_id?: string | undefined;
  model?: string | undefined;
  cwd?: string | undefined;
  text?: string | undefined;
  content?: string | undefined;
  id?: string | undefined;
  tool_name?: string | undefined;
  input_summary?: string | undefined;
  tool_use_id?: string | undefined;
  output?: string | undefined;
  is_error?: boolean | undefined;
  file_path?: string | undefined;
  additions?: number | undefined;
  deletions?: number | undefined;
  unified_diff?: string | undefined;
  request_id?: string | undefined;
  command_or_tool?: string | undefined;
  reason?: string | undefined;
  resolved?: boolean | undefined;
  from_agent?: string | undefined;
  to_agent?: string | undefined;
  summary?: string | undefined;
  diff_stat?: string | undefined;
  duration_ms?: number | undefined;
  cost_usd_micros?: number | undefined;
  error?: string | undefined;
}

export interface SessionStatusPayload {
  session_id: string;
  process_status: string;
  pid: number;
  direct?: boolean | undefined;
  orchestratorWorker?: boolean | undefined;
  externalSessionId: string | null;
  rawLineCount?: number | undefined;
}

function isSessionStreamEventPayload(value: unknown): value is SessionStreamEventPayload {
  return isRecord(value) && typeof value["kind"] === "string";
}

function isSessionStatusPayload(value: unknown): value is SessionStatusPayload {
  return (
    isRecord(value) &&
    typeof value["session_id"] === "string" &&
    typeof value["process_status"] === "string" &&
    typeof value["pid"] === "number" &&
    (value["externalSessionId"] === null || typeof value["externalSessionId"] === "string")
  );
}

function isPtyStreamOutputPayload(value: unknown): value is PtyStreamOutputPayload {
  return (
    isRecord(value) &&
    typeof value["output"] === "string" &&
    typeof value["nextOffset"] === "number" &&
    typeof value["alive"] === "boolean" &&
    (value["exitCode"] === null || typeof value["exitCode"] === "number")
  );
}

export function subscribeSessionEvents(
  sessionId: string,
  callbacks: {
    onEvent: (ev: SessionStreamEventPayload, cursorId?: number) => void;
    onStatus: (st: SessionStatusPayload) => void;
    onDone: (finalStatus: string) => void;
    onFallbackError?: (() => void) | undefined;
  },
  sinceCursor?: number
): () => void {
  if (typeof window === "undefined" || typeof EventSource === "undefined") {
    callbacks.onFallbackError?.();
    return () => {};
  }
  const token = getAuthToken();
  const baseHttp = getHttpBridgeBaseUrl();

  let closed = false;
  let reconnectAttempted = false;
  let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  let es: EventSource | null = null;
  let lastSeenCursor =
    typeof sinceCursor === "number" && sinceCursor >= 0 ? sinceCursor : undefined;

  const buildUrl = (cursor?: number): string => {
    const params = new URLSearchParams();
    if (token) params.set("token", token);
    if (typeof cursor === "number" && cursor >= 0) {
      params.set("since", String(cursor));
    }
    const qs = params.toString();
    return `${baseHttp}/api/session/events/${encodeURIComponent(sessionId)}${qs ? `?${qs}` : ""}`;
  };

  const connect = () => {
    if (closed) return;
    const currentEs = new EventSource(buildUrl(lastSeenCursor));
    es = currentEs;

    currentEs.addEventListener("session_event", (msg) => {
      if (closed || !(msg instanceof MessageEvent) || typeof msg.data !== "string") return;
      try {
        const ev: unknown = JSON.parse(msg.data);
        if (!isSessionStreamEventPayload(ev)) return;
        const lastId = Number(msg.lastEventId || 0) || undefined;
        if (typeof lastId === "number") {
          lastSeenCursor = lastId;
        }
        callbacks.onEvent(ev, lastId);
      } catch {
        // ignore malformed event frame
      }
    });

    currentEs.addEventListener("status", (msg) => {
      if (closed || !(msg instanceof MessageEvent) || typeof msg.data !== "string") return;
      try {
        const st: unknown = JSON.parse(msg.data);
        if (!isSessionStatusPayload(st)) return;
        callbacks.onStatus(st);
      } catch {
        // ignore malformed status frame
      }
    });

    currentEs.addEventListener("done", (msg) => {
      if (closed) return;
      closed = true;
      if (reconnectTimer !== null) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      try {
        const raw: unknown =
          msg instanceof MessageEvent && typeof msg.data === "string"
            ? JSON.parse(msg.data)
            : null;
        const status =
          isRecord(raw) && typeof raw["status"] === "string" ? raw["status"] : "completed";
        callbacks.onDone(status || "completed");
      } catch {
        callbacks.onDone("completed");
      }
      currentEs.close();
    });

    currentEs.onerror = () => {
      if (closed) return;
      currentEs.close();
      if (!reconnectAttempted) {
        reconnectAttempted = true;
        reconnectTimer = setTimeout(() => {
          reconnectTimer = null;
          connect();
        }, 300);
        return;
      }
      closed = true;
      callbacks.onFallbackError?.();
    };
  };

  connect();

  return () => {
    closed = true;
    if (reconnectTimer !== null) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
    es?.close();
  };
}

export interface PtyStreamOutputPayload {
  ptyId?: string | undefined;
  output: string;
  nextOffset: number;
  alive: boolean;
  exitCode: number | null;
  cwd?: string | undefined;
  pid?: number | undefined;
}

export function subscribePtyStream(
  ptyId: string,
  initialOffset: number,
  callbacks: {
    onOutput: (payload: PtyStreamOutputPayload) => void;
    onExit: () => void;
    onFallbackError?: (() => void) | undefined;
  }
): () => void {
  if (typeof window === "undefined" || typeof EventSource === "undefined") {
    callbacks.onFallbackError?.();
    return () => {};
  }
  const token = getAuthToken();
  const baseHttp = getHttpBridgeBaseUrl();
  const params = new URLSearchParams();
  params.set("offset", String(Math.max(0, initialOffset)));
  if (token) params.set("token", token);
  const url = `${baseHttp}/api/pty/stream/${encodeURIComponent(ptyId)}?${params.toString()}`;

  let closed = false;
  const es = new EventSource(url);

  es.addEventListener("output", (msg) => {
    if (closed || !(msg instanceof MessageEvent) || typeof msg.data !== "string") return;
    try {
      const payload: unknown = JSON.parse(msg.data);
      if (!isPtyStreamOutputPayload(payload)) return;
      callbacks.onOutput(payload);
    } catch {
      // ignore malformed frame
    }
  });

  es.addEventListener("exit", () => {
    if (closed) return;
    closed = true;
    es.close();
    callbacks.onExit();
  });

  es.onerror = () => {
    if (closed) return;
    closed = true;
    es.close();
    callbacks.onFallbackError?.();
  };

  return () => {
    closed = true;
    es.close();
  };
}
