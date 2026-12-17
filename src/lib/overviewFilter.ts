import {
  resolveEpicStage,
  resolveManagedStatusForSession,
  resolveSubItemPlacement,
} from "./sessionStatus";
import type { AgentKind, EpicGroup, EpicSubItem, QuickStandaloneSession } from "../types/kanban";

export type OverviewStatusFilter =
  | "all"
  | "attention"
  | "running"
  | "in_review"
  | "todo"
  | "hide_done";

export interface OverviewSubFilterParams {
  sub: EpicSubItem;
  searchQuery: string;
  agentFilter: "all" | AgentKind;
  statusFilter: OverviewStatusFilter;
  getEffectiveAgent?: ((item: EpicSubItem) => AgentKind) | undefined;
  managedRunStates?: Record<string, string> | undefined;
}

export function doesSubItemMatchSearch(sub: EpicSubItem, rawQuery: string): boolean {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return true;
  const issueNumbers = [
    sub.issueNumber,
    sub.linkedPr?.number,
    ...(sub.linkedIssues?.map((i) => i.number) ?? []),
    ...(sub.linkedPrs?.map((p) => p.number) ?? []),
  ].filter((n): n is number => n !== undefined);
  if (
    sub.title.toLowerCase().includes(q) ||
    sub.prOrIssueCode.toLowerCase().includes(q) ||
    sub.worktreeBranch.toLowerCase().includes(q)
  ) {
    return true;
  }
  return issueNumbers.some((n) => String(n).includes(q) || `#${n}`.includes(q));
}

export function doesSubItemMatchStatusFilter(
  sub: EpicSubItem,
  statusFilter: OverviewStatusFilter,
  managedRunStates?: Record<string, string>
): boolean {
  if (statusFilter === "all") return true;
  const managedStatus = resolveManagedStatusForSession(sub.id, managedRunStates);
  const placement = resolveSubItemPlacement(sub, managedStatus);
  if (statusFilter === "attention") {
    return placement.lane === "attention" || placement.badge.isAttention;
  }
  if (statusFilter === "running") return placement.badge.isRunning;
  if (statusFilter === "in_review") return placement.stage === "in_review";
  if (statusFilter === "todo") return placement.stage === "todo";
  return placement.stage !== "done";
}

export function doesSubItemMatchOverviewFilter(params: OverviewSubFilterParams): boolean {
  const { sub, searchQuery, agentFilter, statusFilter, getEffectiveAgent, managedRunStates } =
    params;
  if (!doesSubItemMatchSearch(sub, searchQuery)) return false;
  const effectiveAgent = getEffectiveAgent ? getEffectiveAgent(sub) : sub.assignedAgent;
  if (agentFilter !== "all" && effectiveAgent !== agentFilter) return false;
  return doesSubItemMatchStatusFilter(sub, statusFilter, managedRunStates);
}

export function doesEpicMatchOverviewFilter(params: {
  epic: EpicGroup;
  searchQuery: string;
  agentFilter: "all" | AgentKind;
  statusFilter: OverviewStatusFilter;
  getEffectiveAgent: (item: EpicSubItem) => AgentKind;
  getEpicStatusCategory: (ep: EpicGroup) => string;
}): boolean {
  const {
    epic,
    searchQuery,
    agentFilter,
    statusFilter,
    getEffectiveAgent,
    getEpicStatusCategory,
  } = params;
  const q = searchQuery.trim().toLowerCase();
  const epicNameMatches = q ? epic.name.toLowerCase().includes(q) : true;
  if (q && !epicNameMatches && !epic.items.some((i) => doesSubItemMatchSearch(i, q))) {
    return false;
  }
  if (agentFilter !== "all") {
    const hasAgent = epic.items.some((i) => getEffectiveAgent(i) === agentFilter);
    if (!hasAgent) return false;
  }
  if (statusFilter === "all") return true;
  const epStage = resolveEpicStage(epic);
  const cat = getEpicStatusCategory(epic);
  if (statusFilter === "attention") return cat === "attention";
  if (statusFilter === "running") return cat === "running";
  if (statusFilter === "in_review") return epStage === "in_review";
  if (statusFilter === "todo") return epStage === "todo";
  return epStage !== "done";
}

export function filterVisibleSubItems(params: {
  epic: EpicGroup;
  searchQuery: string;
  agentFilter: "all" | AgentKind;
  statusFilter: OverviewStatusFilter;
  filterSubOnly: boolean;
  getEffectiveAgent?: ((item: EpicSubItem) => AgentKind) | undefined;
  managedRunStates?: Record<string, string> | undefined;
}): EpicSubItem[] {
  const {
    epic,
    searchQuery,
    agentFilter,
    statusFilter,
    filterSubOnly,
    getEffectiveAgent,
    managedRunStates,
  } = params;
  if (!filterSubOnly) return epic.items;
  const q = searchQuery.trim().toLowerCase();
  const epicNameMatches = q.length > 0 && epic.name.toLowerCase().includes(q);
  return epic.items.filter((sub) =>
    doesSubItemMatchOverviewFilter({
      sub,
      searchQuery: epicNameMatches ? "" : searchQuery,
      agentFilter,
      statusFilter,
      getEffectiveAgent,
      managedRunStates,
    })
  );
}

export function countOverviewFilteredSessions(params: {
  filteredEpics: readonly EpicGroup[];
  filteredQuicks: readonly QuickStandaloneSession[];
  searchQuery: string;
  agentFilter: "all" | AgentKind;
  statusFilter: OverviewStatusFilter;
  filterSubOnly: boolean;
  getEffectiveAgent?: ((item: EpicSubItem) => AgentKind) | undefined;
  managedRunStates?: Record<string, string> | undefined;
}): number {
  const {
    filteredEpics,
    filteredQuicks,
    searchQuery,
    agentFilter,
    statusFilter,
    filterSubOnly,
    getEffectiveAgent,
    managedRunStates,
  } = params;
  const epicSubCount = filteredEpics.reduce(
    (sum, epic) =>
      sum +
      filterVisibleSubItems({
        epic,
        searchQuery,
        agentFilter,
        statusFilter,
        filterSubOnly,
        getEffectiveAgent,
        managedRunStates,
      }).length,
    0
  );
  return epicSubCount + filteredQuicks.length;
}
