import React, { createContext, useEffect, useMemo } from "react";
import { configureReplyEnhanceModel } from "./runtime";
import { DEFAULT_REPLY_POLISH_SETTINGS, type ReplyPolishSettings } from "./settings";

export interface ReplyPolishContextValue {
  readonly settings: ReplyPolishSettings;
}

export const ReplyPolishContext = createContext<ReplyPolishContextValue>({
  settings: DEFAULT_REPLY_POLISH_SETTINGS,
});

/** The turn (or phase) a reply belongs to, so rows can batch, mark liveness and read the user's language. */
export interface ReplyTurnContextValue {
  readonly turnKey: string | undefined;
  readonly userText: string | undefined;
}

export const ReplyTurnContext = createContext<ReplyTurnContextValue>({ turnKey: undefined, userText: undefined });

export const ReplyTurnProvider: React.FC<{
  turnKey: string;
  userText: string | undefined;
  children: React.ReactNode;
}> = ({ turnKey, userText, children }) => {
  const value = useMemo(() => ({ turnKey, userText }), [turnKey, userText]);
  return <ReplyTurnContext.Provider value={value}>{children}</ReplyTurnContext.Provider>;
};

export const ReplyPolishProvider: React.FC<{
  settings: ReplyPolishSettings;
  /** Lightweight model used for translating and rewriting. */
  modelId: string;
  effort: string;
  children: React.ReactNode;
}> = ({ settings, modelId, effort, children }) => {
  useEffect(() => {
    configureReplyEnhanceModel({ modelId, effort });
  }, [modelId, effort]);
  const value = useMemo(() => ({ settings }), [settings]);
  return <ReplyPolishContext.Provider value={value}>{children}</ReplyPolishContext.Provider>;
};
