const DEFAULT_SESSION_TITLES = new Set([
  "新規調査・修正セッション",
  "新規セッション",
  "新規サブセッション",
]);

/** Returns true when the session title is still an auto-created placeholder. */
export function isDefaultSessionTitle(title: string): boolean {
  return DEFAULT_SESSION_TITLES.has(title);
}

/** Returns true when a managed/direct session should trigger initial lightweight title generation. */
export function shouldSummarizeInitSession(params: {
  title: string;
  isNewSession: boolean;
  issueNumber?: number | undefined;
}): boolean {
  if (params.issueNumber) return false;
  return params.isNewSession || isDefaultSessionTitle(params.title);
}

/** Applies an init-mode generated title only if the session was not manually renamed or issue-linked. */
export function resolveLightweightSessionTitle(params: {
  mode: "init" | "turn_complete" | "compress";
  currentTitle: string;
  nextTitle: string;
  provisionalTitle?: string | undefined;
  hasLinkedIssue?: boolean | undefined;
}): string {
  if (params.mode !== "init" || params.hasLinkedIssue) {
    return params.currentTitle;
  }
  if (
    params.provisionalTitle !== undefined &&
    params.currentTitle !== params.provisionalTitle
  ) {
    return params.currentTitle;
  }
  return params.nextTitle || params.currentTitle;
}

/** Applies an init-mode generated title to the parent Epic only if it was not manually renamed. */
export function resolveLightweightEpicName(params: {
  currentName: string;
  nextTitle: string;
  updateEpicTitle?: boolean | undefined;
  provisionalTitle?: string | undefined;
}): string {
  if (!params.updateEpicTitle) {
    return params.currentName;
  }
  if (
    params.provisionalTitle !== undefined &&
    params.currentName !== params.provisionalTitle
  ) {
    return params.currentName;
  }
  return params.nextTitle || params.currentName;
}

/** Returns the title actually held in state after a turn submission. */
export function resolveProvisionalTitle(params: {
  appliedToState: boolean;
  resolvedTitle: string;
  currentTitle: string;
}): string {
  return params.appliedToState ? params.resolvedTitle : params.currentTitle;
}
