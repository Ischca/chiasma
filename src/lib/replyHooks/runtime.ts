import { createDefaultReplyHookRegistry } from "./builtin";
import { createHttpEnhanceBackend, type EnhanceModelConfig } from "./enhance/httpBackend";
import { ReplyEnhanceStore } from "./enhance/store";
import { languageFromLocale } from "./languages";
import type { LanguageCode } from "./types";

/** The app-wide hook registry. Register extra hooks here; every reply surface reads from it. */
export const replyHookRegistry = createDefaultReplyHookRegistry();

let enhanceModel: EnhanceModelConfig = { modelId: "", effort: "" };

export function configureReplyEnhanceModel(config: EnhanceModelConfig): void {
  enhanceModel = config;
}

export const replyEnhanceStore = new ReplyEnhanceStore(createHttpEnhanceBackend(() => enhanceModel));

let lastConfidentTarget: LanguageCode | undefined;

/** Remembers the last language the user clearly wrote in, for short messages like "ok". */
export function rememberTargetLanguage(lang: LanguageCode): void {
  lastConfidentTarget = lang;
}

export function fallbackTargetLanguage(): LanguageCode {
  if (lastConfidentTarget) return lastConfidentTarget;
  return languageFromLocale(typeof navigator === "undefined" ? undefined : navigator.language);
}

/** Marks a turn or phase as seen running, so its replies may be enhanced when it ends. */
export function markReplyBatchLive(batchKey: string): void {
  replyEnhanceStore.markLive(batchKey);
}
