import { LANGUAGE_PROFILES } from "../languages";
import { createReplyHookRegistry, type ReplyHookRegistry } from "../registry";
import type { ReplyHook } from "../types";
import { COMMON_ANALYZER_HOOKS } from "./analyzers";
import { COMMON_TRANSFORM_HOOKS } from "./transforms";

/** Built-in hooks: the common ones plus each language profile's own rules. */
export function builtinReplyHooks(): ReplyHook[] {
  const languageHooks = Object.values(LANGUAGE_PROFILES).flatMap((profile) => [
    ...profile.transforms,
    ...profile.analyzers,
  ]);
  return [...COMMON_TRANSFORM_HOOKS, ...COMMON_ANALYZER_HOOKS, ...languageHooks];
}

export function createDefaultReplyHookRegistry(): ReplyHookRegistry {
  return createReplyHookRegistry(builtinReplyHooks());
}
