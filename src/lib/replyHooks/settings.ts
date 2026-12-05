import { isReasoningEffort } from "../modelCatalog";
import type { ReasoningEffort } from "../../types/kanban";
import type { LanguageCode } from "./types";

export type ReplyTargetLanguageSetting = "auto" | LanguageCode;

/** "translate": only fix replies written in the wrong language. "rewrite": also restructure hard-to-read replies. */
export type ReplyRewriteStrength = "translate" | "rewrite";

export interface ReplyPolishSettings {
  /** Deterministic transform hooks (formatting, artifacts, repetition). */
  readonly staticEnabled: boolean;
  readonly targetLanguage: ReplyTargetLanguageSetting;
  /** Sends reply text to the lightweight model. Off until the user consents. */
  readonly llmEnabled: boolean;
  /** The one-time consent dialog has been answered (or the setting was changed by hand). */
  readonly consentAsked: boolean;
  readonly strength: ReplyRewriteStrength;
  /** Hook ids the user switched off. */
  readonly disabledHooks: readonly string[];
  /** Model used for LLM polishing. "" follows the shared lightweight model. */
  readonly modelId: string;
  /** Effort for `modelId`. "" follows the model's default; ignored while `modelId` is "". */
  readonly effort: ReasoningEffort | "";
}

export const DEFAULT_REPLY_POLISH_SETTINGS: ReplyPolishSettings = {
  staticEnabled: true,
  targetLanguage: "auto",
  llmEnabled: false,
  consentAsked: false,
  strength: "rewrite",
  disabledHooks: [],
  modelId: "",
  effort: "",
};

const TARGET_SETTINGS: readonly ReplyTargetLanguageSetting[] = ["auto", "ja", "en", "zh", "ko"];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function pickBoolean(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function pickTarget(value: unknown): ReplyTargetLanguageSetting {
  return TARGET_SETTINGS.find((candidate) => candidate === value) ?? DEFAULT_REPLY_POLISH_SETTINGS.targetLanguage;
}

function pickStrength(value: unknown): ReplyRewriteStrength {
  return value === "translate" || value === "rewrite" ? value : DEFAULT_REPLY_POLISH_SETTINGS.strength;
}

function pickHookIds(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.filter((id): id is string => typeof id === "string" && id.length > 0 && id.length <= 64);
}

function pickModelId(value: unknown): string {
  return typeof value === "string" && value.length <= 128 ? value : "";
}

function pickEffort(value: unknown): ReasoningEffort | "" {
  return isReasoningEffort(value) ? value : "";
}

/** Parses persisted settings, filling unknown or missing fields with defaults. */
export function parseReplyPolishSettings(value: unknown): ReplyPolishSettings | undefined {
  if (!isRecord(value)) return undefined;
  const defaults = DEFAULT_REPLY_POLISH_SETTINGS;
  return {
    staticEnabled: pickBoolean(value["staticEnabled"], defaults.staticEnabled),
    targetLanguage: pickTarget(value["targetLanguage"]),
    llmEnabled: pickBoolean(value["llmEnabled"], defaults.llmEnabled),
    consentAsked: pickBoolean(value["consentAsked"], defaults.consentAsked),
    strength: pickStrength(value["strength"]),
    disabledHooks: pickHookIds(value["disabledHooks"]),
    modelId: pickModelId(value["modelId"]),
    effort: pickEffort(value["effort"]),
  };
}

export function isReplyHookEnabled(settings: ReplyPolishSettings, hookId: string): boolean {
  return !settings.disabledHooks.includes(hookId);
}
