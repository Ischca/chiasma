import { useCallback, useContext, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import type { EnhanceSnapshot } from "../lib/replyHooks/enhance/store";
import { planEnhanceJob } from "../lib/replyHooks/enhance/plan";
import { detectUserLanguage, requestsSpecificLanguage } from "../lib/replyHooks/languages";
import { assessReply, runTransformHooks } from "../lib/replyHooks/pipeline";
import { ReplyPolishContext, ReplyTurnContext } from "../lib/replyHooks/ReplyPolishContext";
import {
  fallbackTargetLanguage,
  markReplyBatchLive,
  rememberTargetLanguage,
  replyEnhanceStore,
  replyHookRegistry,
} from "../lib/replyHooks/runtime";
import { isReplyHookEnabled, type ReplyPolishSettings } from "../lib/replyHooks/settings";
import type { EnhanceJob, EnhanceMode, LanguageCode } from "../lib/replyHooks/types";

export interface ReplyPolishInput {
  readonly text: string;
  /** The turn or phase is still running: the text may grow and nothing goes to the model yet. */
  readonly live: boolean;
  /** Replies with the same batch key share one model call. Defaults to the enclosing turn. */
  readonly batchKey?: string | undefined;
  /** The message this reply answers, for the "auto" target language. Defaults to the enclosing turn. */
  readonly userText?: string | undefined;
}

/**
 * - plain: shown as statically polished text, nothing more to do
 * - pending: the lightweight model is working on it
 * - polished: the model's version is available
 * - failed: the model's version was rejected or the call failed
 * - available: could be polished on request (a reply from before this app session)
 */
export type ReplyPolishState = "plain" | "pending" | "polished" | "failed" | "available";

export interface ReplyPolishView {
  /** What to render and what the copy button copies. */
  readonly displayText: string;
  readonly state: ReplyPolishState;
  readonly mode: EnhanceMode | undefined;
  readonly model: string | undefined;
  readonly reason: string | undefined;
  readonly showingOriginal: boolean;
  readonly toggleOriginal: () => void;
  /** Starts (or retries) the model call by hand. */
  readonly enhance: (() => void) | undefined;
}

function resolveTarget(settings: ReplyPolishSettings, userText: string | undefined): LanguageCode {
  const detected = userText ? detectUserLanguage(userText) : undefined;
  if (detected) rememberTargetLanguage(detected);
  if (settings.targetLanguage !== "auto") return settings.targetLanguage;
  return detected ?? fallbackTargetLanguage();
}

function stateOf(job: EnhanceJob | undefined, snapshot: EnhanceSnapshot): ReplyPolishState {
  if (!job) return "plain";
  switch (snapshot.status) {
    case "done":
      return "polished";
    case "failed":
      return "failed";
    case "queued":
    case "running":
      return "pending";
    case "idle":
      return replyEnhanceStore.wasLive(job.batchKey) ? "pending" : "available";
  }
}

/**
 * The single entry point every reply surface uses to turn raw agent text into
 * what a human sees: static hooks on every render, then (for finished replies)
 * an optional lightweight-model rewrite, cached by content hash.
 */
export function useReplyPolish(input: ReplyPolishInput): ReplyPolishView {
  const { settings } = useContext(ReplyPolishContext);
  const turn = useContext(ReplyTurnContext);
  const batchKey = input.batchKey ?? turn.turnKey;
  const userText = input.userText ?? turn.userText;
  const phase = input.live ? "streaming" : "final";
  const target = useMemo(() => resolveTarget(settings, userText), [settings, userText]);
  const isEnabled = useCallback((id: string) => isReplyHookEnabled(settings, id), [settings]);

  const polished = useMemo(
    () =>
      settings.staticEnabled
        ? runTransformHooks(replyHookRegistry, input.text, { phase, target }, isEnabled).text
        : input.text,
    [settings.staticEnabled, input.text, phase, target, isEnabled]
  );

  const languageRequested = useMemo(() => (userText ? requestsSpecificLanguage(userText) : false), [userText]);

  const job = useMemo(() => {
    if (input.live || !settings.llmEnabled || !batchKey || languageRequested) return undefined;
    const assessment = assessReply(replyHookRegistry, polished, { phase: "final", target }, isEnabled);
    return planEnhanceJob({ raw: input.text, polished, assessment, strength: settings.strength, target, batchKey });
  }, [input.live, input.text, settings.llmEnabled, settings.strength, batchKey, languageRequested, polished, target, isEnabled]);

  // Idempotent; recorded during render so a reply that finishes before any effect runs still counts.
  if (input.live && batchKey) markReplyBatchLive(batchKey);

  const subscribe = useCallback((listener: () => void) => replyEnhanceStore.subscribe(job?.key, listener), [job?.key]);
  const snapshot = useSyncExternalStore(subscribe, () => replyEnhanceStore.getSnapshot(job?.key));

  useEffect(() => {
    if (!job) return;
    if (replyEnhanceStore.wasLive(job.batchKey)) replyEnhanceStore.request(job);
    else replyEnhanceStore.lookup(job);
  }, [job]);

  const [showingOriginal, setShowingOriginal] = useState(false);
  const toggleOriginal = useCallback(() => setShowingOriginal((prev) => !prev), []);
  const state = stateOf(job, snapshot);
  const enhance = useMemo(
    () => (job && (state === "available" || state === "failed") ? () => replyEnhanceStore.request(job, true) : undefined),
    [job, state]
  );

  const polishedText = state === "polished" && snapshot.text ? snapshot.text : polished;
  return {
    displayText: showingOriginal ? input.text : polishedText,
    state,
    mode: snapshot.mode,
    model: snapshot.model,
    reason: snapshot.reason,
    showingOriginal,
    toggleOriginal,
    enhance,
  };
}
