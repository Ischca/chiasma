import { apiFetch, BRIDGE_BASE_URL } from "../../api";
import type { EnhanceMode } from "../types";
import { createLlmEnhancer, type LlmCallResult, type LlmTransport } from "./llmEnhancer";
import type { CachedEnhancement, EnhanceBackend } from "./store";

export interface EnhanceModelConfig {
  /** Empty means the lightweight model from global settings. */
  readonly modelId: string;
  readonly effort: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function asString(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function asMode(value: unknown): EnhanceMode | undefined {
  return value === "translate" || value === "rewrite" ? value : undefined;
}

async function postJson(url: string, body: unknown): Promise<unknown> {
  const response = await apiFetch(url, { method: "POST", body: JSON.stringify(body) });
  return response.json();
}

function parseRunResponse(data: unknown, requestedModel: string): LlmCallResult {
  if (!isRecord(data)) return { ok: false, error: "invalid_response" };
  if (data["status"] !== "ok") return { ok: false, error: asString(data["error"]) || "unknown_error" };
  const text = asString(data["text"]);
  if (!text) return { ok: false, error: "empty_output" };
  return { ok: true, text, model: asString(data["model_id"]) || requestedModel };
}

function parseCachedEntry(value: unknown): CachedEnhancement | undefined {
  if (!isRecord(value)) return undefined;
  const text = asString(value["text"]);
  const mode = asMode(value["mode"]);
  if (!text || !mode) return undefined;
  return { text, mode, lang: asString(value["lang"]), model: asString(value["model_id"]) };
}

/** Talks to the Rust bridge: `/api/reply/polish/*`. */
export function createHttpEnhanceBackend(getModel: () => EnhanceModelConfig): EnhanceBackend {
  const transport: LlmTransport = async ({ systemPrompt, prompt }) => {
    const { modelId, effort } = getModel();
    try {
      const data = await postJson(`${BRIDGE_BASE_URL}/api/reply/polish/run`, {
        system_prompt: systemPrompt,
        prompt,
        model_id: modelId,
        effort,
      });
      return parseRunResponse(data, modelId);
    } catch {
      return { ok: false, error: "bridge_unreachable" };
    }
  };
  return {
    enhancer: createLlmEnhancer(transport),
    async lookup(keys) {
      const found = new Map<string, CachedEnhancement>();
      if (keys.length === 0) return found;
      const data = await postJson(`${BRIDGE_BASE_URL}/api/reply/polish/lookup`, { keys });
      const entries = isRecord(data) && isRecord(data["entries"]) ? data["entries"] : {};
      for (const [key, value] of Object.entries(entries)) {
        const entry = parseCachedEntry(value);
        if (entry) found.set(key, entry);
      }
      return found;
    },
    async save(key, entry) {
      await postJson(`${BRIDGE_BASE_URL}/api/reply/polish/store`, {
        key,
        text: entry.text,
        mode: entry.mode,
        lang: entry.lang,
        model_id: entry.model,
      });
    },
  };
}

/** Deletes every saved result from disk. Returns how many were removed. */
export async function clearSavedEnhancements(): Promise<number> {
  const data = await postJson(`${BRIDGE_BASE_URL}/api/reply/polish/clear`, {});
  return isRecord(data) && typeof data["removed"] === "number" ? data["removed"] : 0;
}
