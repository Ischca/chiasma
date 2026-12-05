import type { EpicGroup, QuickStandaloneSession } from "../types/kanban";
import {
  withLinkedIssue,
  withLinkedPr,
  withoutLinkedIssue,
  withoutLinkedPr,
  type SessionLinkFields,
} from "./sessionLinks";
import {
  asString,
  isJsonRecord,
  parseLinkedIssueInfo,
  parseLinkedPrInfo,
} from "./workspaceGuards";

/**
 * セッションの AI が `chiasma_session_link_add/remove` で変えた紐付け（`session_link` mutation）を
 * 画面の状態へ適用する。Epic の子セッションと単発セッションで同じ関数を通す。
 */
export interface SessionLinkMutation {
  sessionId: string;
  op: "add" | "remove";
  linkKind: "issue" | "pr";
  number: number;
  raw: Record<string, unknown>;
}

export function parseSessionLinkMutation(raw: unknown): SessionLinkMutation | undefined {
  if (!isJsonRecord(raw) || raw["kind"] !== "session_link") return undefined;
  const sessionId = asString(raw["sessionId"]);
  const op = raw["op"];
  const linkKind = raw["linkKind"];
  const number = raw["number"];
  if (!sessionId || (op !== "add" && op !== "remove")) return undefined;
  if (linkKind !== "issue" && linkKind !== "pr") return undefined;
  if (typeof number !== "number" || !Number.isSafeInteger(number) || number <= 0) return undefined;
  return { sessionId, op, linkKind, number, raw };
}

export function applySessionLinkMutation<T extends SessionLinkFields>(
  session: T,
  m: SessionLinkMutation
): T {
  if (m.op === "remove") {
    return m.linkKind === "issue"
      ? withoutLinkedIssue(session, m.number)
      : withoutLinkedPr(session, m.number);
  }
  if (m.linkKind === "issue") {
    const info = parseLinkedIssueInfo(m.raw);
    return info ? withLinkedIssue(session, info, "manual") : session;
  }
  const info = parseLinkedPrInfo(m.raw);
  return info ? withLinkedPr(session, info, "manual") : session;
}

export function extractSessionLinkMutations(mutations: readonly unknown[]): SessionLinkMutation[] {
  return mutations.flatMap((raw) => {
    const parsed = parseSessionLinkMutation(raw);
    return parsed ? [parsed] : [];
  });
}

function applyAllTo<T extends SessionLinkFields & { id: string }>(
  session: T,
  mutations: readonly SessionLinkMutation[]
): T {
  return mutations.reduce(
    (cur, m) => (m.sessionId === session.id ? applySessionLinkMutation(cur, m) : cur),
    session
  );
}

export function applySessionLinkMutationsToEpics(
  epics: EpicGroup[],
  mutations: readonly SessionLinkMutation[]
): EpicGroup[] {
  if (mutations.length === 0) return epics;
  return epics.map((ep) => {
    const items = ep.items.map((item) => applyAllTo(item, mutations));
    return items.some((item, i) => item !== ep.items[i]) ? { ...ep, items } : ep;
  });
}

export function applySessionLinkMutationsToQuickSessions(
  sessions: QuickStandaloneSession[],
  mutations: readonly SessionLinkMutation[]
): QuickStandaloneSession[] {
  if (mutations.length === 0) return sessions;
  const next = sessions.map((q) => applyAllTo(q, mutations));
  return next.some((q, i) => q !== sessions[i]) ? next : sessions;
}
