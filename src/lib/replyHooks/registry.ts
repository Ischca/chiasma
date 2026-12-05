import type {
  LanguageCode,
  ReplyAnalyzerHook,
  ReplyHook,
  ReplyHookDescriptor,
  ReplyTransformHook,
} from "./types";

export interface ReplyHookInfo extends ReplyHookDescriptor {
  readonly point: ReplyHook["point"];
  readonly languages: readonly LanguageCode[] | undefined;
}

/**
 * Holds the hooks that shape replies for display. Built-in hooks register at
 * startup; anything else (a future plugin, a test) registers the same way.
 * Hooks run in `order`, then id, so the result never depends on registration order.
 */
export interface ReplyHookRegistry {
  /** Adds a hook (replacing one with the same id) and returns a function that removes it. */
  register(hook: ReplyHook): () => void;
  transforms(): readonly ReplyTransformHook[];
  analyzers(): readonly ReplyAnalyzerHook[];
  /** Every hook, for listing in settings. */
  describe(): readonly ReplyHookInfo[];
}

function byOrder(a: ReplyHookDescriptor, b: ReplyHookDescriptor): number {
  return a.order - b.order || a.id.localeCompare(b.id);
}

function hookLanguages(hook: ReplyHook): readonly LanguageCode[] | undefined {
  return "languages" in hook ? hook.languages : undefined;
}

export function createReplyHookRegistry(initial: readonly ReplyHook[] = []): ReplyHookRegistry {
  const hooks = new Map<string, ReplyHook>();
  let transformCache: readonly ReplyTransformHook[] | undefined;
  let analyzerCache: readonly ReplyAnalyzerHook[] | undefined;
  const invalidate = () => {
    transformCache = undefined;
    analyzerCache = undefined;
  };

  const registry: ReplyHookRegistry = {
    register(hook) {
      hooks.set(hook.id, hook);
      invalidate();
      return () => {
        if (hooks.get(hook.id) !== hook) return;
        hooks.delete(hook.id);
        invalidate();
      };
    },
    transforms() {
      transformCache ??= [...hooks.values()]
        .filter((hook): hook is ReplyTransformHook => hook.point === "transform")
        .sort(byOrder);
      return transformCache;
    },
    analyzers() {
      analyzerCache ??= [...hooks.values()]
        .filter((hook): hook is ReplyAnalyzerHook => hook.point === "analyze")
        .sort(byOrder);
      return analyzerCache;
    },
    describe() {
      return [...hooks.values()].sort(byOrder).map((hook) => ({
        id: hook.id,
        label: hook.label,
        order: hook.order,
        point: hook.point,
        languages: hookLanguages(hook),
      }));
    },
  };
  for (const hook of initial) registry.register(hook);
  return registry;
}
