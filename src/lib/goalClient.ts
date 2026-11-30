import { BRIDGE_BASE_URL, apiFetch } from "./api";

export const GOAL_UPDATE_REQUIRED =
  "ゴール機能は更新待ちです。入力を残したまま、更新後に再送信できます。";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateGoalResponse(res: Response, raw: unknown): void {
  const record = isRecord(raw) ? raw : {};
  const str = (key: string): string | undefined =>
    typeof record[key] === "string" ? record[key] : undefined;
  const status = str("status");
  const error = str("error");
  if (res.status === 404 || error === "not_found") {
    throw new Error(GOAL_UPDATE_REQUIRED);
  }
  if (!res.ok || status === "error" || (status !== undefined && status !== "ok")) {
    throw new Error(
      str("message") || error || `HTTP ${res.status} ゴールを送信できませんでした`
    );
  }
}

export async function goalRequest<T>(
  path: string,
  body?: Record<string, unknown>
): Promise<T> {
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), 15000);
  try {
    const init: RequestInit = {
      method: body ? "POST" : "GET",
      signal: controller.signal,
      ...(body
        ? {
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify(body),
          }
        : {}),
    };
    const res = await apiFetch(`${BRIDGE_BASE_URL}${path}`, init);
    const raw: unknown = await res.json().catch(() => ({}));
    validateGoalResponse(res, raw);
    // eslint-disable-next-line @typescript-eslint/consistent-type-assertions -- 呼び出し元が期待するジェネリックJSONレスポンス型へブリッジ境界で返すため
    return raw as T;
  } catch (err) {
    if (err instanceof Error && err.name === "AbortError") {
      throw new Error(
        "接続がタイムアウトしました。入力は残っています。もう一度送信してください。",
        { cause: err }
      );
    }
    if (err instanceof TypeError) {
      throw new Error(
        "接続できません。入力は残っています。接続後にもう一度送信してください。",
        { cause: err }
      );
    }
    throw err;
  } finally {
    window.clearTimeout(timeout);
  }
}
