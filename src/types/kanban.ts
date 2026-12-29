export type AgentKind = "claude_code" | "codex" | "antigravity";

export type ReasoningEffort =
  | "off"
  | "minimal"
  | "dynamic"
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "max"
  | "ultra"
  | "persistent";

export interface ModelEffortOption {
  id: ReasoningEffort;
  label: string;
  shortLabel: string;
  subLabel: string;
  cliFlagPreview: string;
  description: string;
}

export type ModelCatalogSource = "master" | "local" | "custom" | "remote";

export interface AgentModelSpec {
  id: string;
  agent: AgentKind;
  label: string;
  shortLabel: string;
  tier: "flagship" | "balanced" | "lightweight";
  isOrchestrator?: boolean | undefined;
  effortMechanismLabel: string;
  defaultEffort: ReasoningEffort;
  supportedEfforts: ReasoningEffort[];
  effortOptions: ModelEffortOption[];
  description: string;
  /** Other CLI IDs of the same model, so selections saved under them still resolve here. */
  aliases?: string[] | undefined;
  source?: ModelCatalogSource | undefined;
  requiresCliUpdate?: boolean | undefined;
}

export interface ModelEffortConfig {
  agent: AgentKind;
  modelId: string;
  effort: ReasoningEffort;
}

export type ExecutionMode = "standard" | "orchestrator";

export interface OrchestratorExecutionConfig {
  planner: ModelEffortConfig;
}

export interface ExecutionConfig {
  mode: ExecutionMode;
  standard: ModelEffortConfig;
  orchestrator: OrchestratorExecutionConfig;
  subagent: ModelEffortConfig;
}

export interface ComposerExecutionSettings {
  executionConfig: ExecutionConfig;
  executionConfigVersion: number;
  goalMode: boolean;
}

export interface PendingApprovalItem {
  requestId: string;
  commandOrTool: string;
  reason: string;
  resolved?: "approved" | "approved_always" | "denied" | undefined;
}

export type SessionMode =
  | "structured_stream"
  | "pty_terminal"
  | "worktree_mcp_bridge";

export type WorkStage = "todo" | "in_progress" | "in_review" | "done";

export type ItemHealth =
  | "merged_unreleased"
  | "draft_ci_failed"
  | "draft_conflict"
  | "running_in_worktree"
  | "needs_decision"
  | "ready_for_review";

export interface DecisionOption {
  id: string;
  label: string;
  effect: string;
  spawnSeparateSession?: boolean | undefined;
  recommended?: boolean | undefined;
}

export interface PulseDigest {
  conclusionLines: string[]; // ① 今の結論3行
  blockerReason: string; // ② 止まっている理由
  options: DecisionOption[]; // ③ 人間が選ぶべき選択肢ボタン
  summarizedBy?: string | undefined; // 軽量モデルによる要約生成メタデータ (例: "Haiku 4.5 · 低")
}

export type HarnessComponentKind =
  | "system_prompt"
  | "guardrails"
  | "memory"
  | "skills"
  | "tool_guidance"
  | "scripts"
  | "subagents"
  | "plugins"
  | "permissions";

export type WorktreeMode = "worktree" | "current_branch";

export type HarnessMode = "native_first" | "coexist" | "strict";
export type ApprovalMode = "ask_permission" | "auto_approve";
export type WorktreeDepStrategy = "auto" | "skip" | "force";

export interface WorktreeFileStat {
  path: string;
  additions: number;
  deletions: number;
  status: string;
  uncommitted?: boolean | undefined;
  staged?: boolean | undefined;
}

export interface ChatImageAttachment {
  id: string;
  name: string;
  savedPath?: string | undefined;
  dataUrl?: string | undefined;
}

export interface SessionLogEntry {
  id: string;
  role: "user" | "assistant" | "tool";
  agent?: AgentKind | undefined;
  author?: string | undefined;
  timestamp: string;
  content: string;
  toolCommand?: string | undefined;
  toolCallId?: string | undefined;
  subagent?: {
    id?: string | undefined;
    callId?: string | undefined;
    status?: string | undefined;
    prompt?: string | undefined;
    result?: string | undefined;
    logs?: SessionLogEntry[] | undefined;
  } | undefined;
  images?: ChatImageAttachment[] | undefined;
  eventKind?:
    | "agent_message"
    | "thinking"
    | "handoff_summary"
    | "tool_call"
    | "tool_result"
    | "subagent_update"
    | "file_diff"
    | "stderr_line"
    | "turn_failed"
    | "turn_completed" | undefined;
  isError?: boolean | undefined;
  managedRun?: boolean | undefined;
  cancelledBeforeStart?: boolean | undefined;
  queuedTurn?: (ModelEffortConfig & {
    afterOrchestrator?: string | undefined;
    approval: "auto_approve" | "ask_permission" | "plan_only";
    subagent: ModelEffortConfig;
  }) | undefined;
  turnId?: string | undefined;
  streamPid?: number | undefined;
  orchestratorWorker?: boolean | undefined;
  unifiedDiff?: string | undefined;
  additions?: number | undefined;
  deletions?: number | undefined;
}

export type EpicBoardSlot = "intent" | "contract" | "decision";

export interface EpicBoardEntry {
  key: string; // Upsert key (e.g. "POST /v2/cancel", "error_handling", "#1")
  slot: EpicBoardSlot; // "intent" | "contract" | "decision"
  summary: string; // Concise specification or rule (upserted in-place, never duplicated)
  scope?: string | undefined; // Optional module/file scope hint
  updatedBy: string; // e.g. "Manual Upsert", "#1 (Human Decision)"
  rev: number; // Monotonic revision when this entry was upserted
  updatedAt?: string | undefined;
}

export interface EpicSharedBoard {
  rev: number; // Current monotonic revision of this Epic's shared board
  intent: string; // Epic-wide goal & completion criteria
  entries: EpicBoardEntry[];
}

export interface GitHubIssueLabelDetail {
  name: string;
  color: string;
}

export interface GitHubIssueComment {
  id: string;
  author: string;
  body: string;
  createdAt: string;
}

export interface GitHubMilestoneSummary {
  number: number;
  title: string;
  state: string;
}

export interface GitHubProjectItemRef {
  itemId: string;
  projectNumber: number;
  projectTitle: string;
}

export interface GitHubLabelOption {
  name: string;
  color: string;
  description: string;
}

export interface GitHubProjectOption {
  number: number;
  title: string;
  id: string;
}

export interface GitHubMetadataPayload {
  ghAvailable: boolean;
  metadataComplete?: boolean | undefined;
  viewerLogin: string;
  owner: string;
  labels: GitHubLabelOption[];
  milestones: GitHubMilestoneSummary[];
  assignees: string[];
  projects: GitHubProjectOption[];
  projectsScopeMissing: boolean;
}

export interface GitHubIssueDetail {
  id: string;
  number: number;
  code: string;
  title: string;
  body: string;
  state: string;
  stateReason?: string | undefined;
  url: string;
  branch: string;
  author: string;
  assignees: string[];
  labels: GitHubIssueLabelDetail[];
  milestone?: GitHubMilestoneSummary | null | undefined;
  projectItems?: GitHubProjectItemRef[] | undefined;
  createdAt: string;
  updatedAt: string;
  comments: GitHubIssueComment[];
  commentsCount: number;
  imageUrlMap?: Record<string, string> | undefined;
}

export interface GitHubPrSummaryItem {
  id: string;
  number: number;
  code: string;
  title: string;
  state: string;
  branch: string;
  headRefName: string;
  baseRefName: string;
  author: string;
  assignees: string[];
  labels: GitHubIssueLabelDetail[];
  isDraft: boolean;
  isCrossRepository?: boolean | undefined;
  reviewDecision: string;
  updatedAt: string;
  url: string;
  additions: number;
  deletions: number;
  closingIssues: number[];
}

export interface GitHubPrReview {
  author: string;
  body: string;
  state: string;
  submittedAt: string;
}

export interface GitHubPrCheck {
  name: string;
  status: string;
  conclusion: string;
  detailsUrl: string;
}

export interface GitHubPrFile {
  path: string;
  additions: number;
  deletions: number;
}

export interface GitHubPrCommit {
  oid: string;
  messageHeadline: string;
  author: string;
  committedDate: string;
}

export interface GitHubPrDetail {
  id: string;
  number: number;
  code: string;
  title: string;
  body: string;
  state: string;
  url: string;
  branch: string;
  headRefName: string;
  baseRefName: string;
  author: string;
  assignees: string[];
  labels: GitHubIssueLabelDetail[];
  isDraft: boolean;
  isCrossRepository?: boolean | undefined;
  reviewDecision: string;
  reviewRequests?: string[] | undefined;
  milestone?: GitHubMilestoneSummary | null | undefined;
  projectItems?: GitHubProjectItemRef[] | undefined;
  mergeable: string;
  createdAt: string;
  updatedAt: string;
  mergedAt: string;
  closingIssues: number[];
  checks: GitHubPrCheck[];
  comments: GitHubIssueComment[];
  reviews: GitHubPrReview[];
  files: GitHubPrFile[];
  commits: GitHubPrCommit[];
  imageUrlMap?: Record<string, string> | undefined;
}

export interface LinkedGitHubIssue {
  number: number;
  code: string;
  title: string;
  body: string;
  url: string;
  labels: string[];
  labelDetails?: GitHubIssueLabelDetail[] | undefined;
  state?: string | undefined;
  stateReason?: string | undefined;
  author?: string | undefined;
  assignees?: string[] | undefined;
  updatedAt?: string | undefined;
  commentsCount?: number | undefined;
}

/** 紐付けの出どころ。issue_start は Issue から開始したセッションの主 Issue。 */
export type SessionLinkSource = "manual" | "auto" | "issue_start";

export interface LinkedPrInfo {
  number: number;
  url: string;
  state: string;
  isDraft?: boolean | undefined;
  reviewDecision?: string | undefined;
  linkSource?: SessionLinkSource | undefined;
}

export interface LinkedIssueInfo {
  number: number;
  url: string;
  state: string;
  body?: string | undefined;
  labels?: string[] | undefined;
  linkSource?: SessionLinkSource | undefined;
}

export type SessionProposalStatus = "pending" | "started" | "here" | "dismissed";

/** 別セッションで扱う Issue / PR。番号だけのとき url と title は空になる。 */
export interface SessionProposalLink {
  kind: "issue" | "pr";
  number: number;
  url: string;
  title: string;
  state: string;
}

/**
 * エージェント（chiasma_session_propose）やオーケストレーターのレビュー（separate_sessions）が出した、
 * 別セッションを始める提案。ユーザーが押すまでセッションは始まらない。
 */
export interface SessionProposal {
  id: string;
  title: string;
  /** 新しいセッションへ渡す唯一の指示。元のセッションの文脈は持ち込まない。 */
  prompt: string;
  reason: string;
  worktreeMode: "isolated_worktree" | "current_branch";
  origin: "agent" | "orchestrator";
  runId?: string | undefined;
  /** Epic の子セッションで出た提案のとき、その Epic。 */
  epicId?: string | undefined;
  links: SessionProposalLink[];
  status: SessionProposalStatus;
  createdAt: number;
  startedSessionId?: string | undefined;
}

export interface AutoResumeState {
  dateKey: string;
  countToday: number;
  lastAttemptAt: number;
  consecutiveSameReason: number;
  lastStopReason?: string | undefined;
  escalatedToHuman?: boolean | undefined;
  probeFailures?: number | undefined;
  pendingTurnSeq?: number | undefined;
}

/** PR 自動対応のモード。既定は off。 */
export type PrAutopilotMode = "off" | "watch" | "auto_fix" | "auto_fix_merge";

/** 自動対応が反応する原因。上限・エスカレーションの単位。 */
export type PrAutopilotTrigger = "conflict" | "ci_failure" | "review" | "behind" | "merge";

export type PrAutopilotActionKind =
  | "enqueue_fix"
  | "push"
  | "update_branch"
  | "merge"
  | "notify_ready"
  | "escalate";

export interface PrAutopilotLastAction {
  kind: PrAutopilotActionKind;
  trigger?: PrAutopilotTrigger | undefined;
  /** 行動を決めた時点の PR head SHA。 */
  headSha: string;
  at: number;
  localHeadSha?: string | undefined;
  prNumber?: number | undefined;
  repoPath?: string | undefined;
  turnSeq?: number | undefined;
}

export interface PrAutopilotEscalation {
  trigger: PrAutopilotTrigger;
  reason: string;
  headSha: string;
}

export interface PrAutopilotState {
  lastHeadSha?: string | undefined;
  /** 修正ターンに渡し済みのコメント／レビュー ID。 */
  handledCommentIds: string[];
  /** `${trigger}@${headSha}` ごとの試行回数。 */
  attemptsByKey: Record<string, number>;
  /** trigger ごとの連続回数。原因が解消したら 0 に戻る。 */
  streakByTrigger: Partial<Record<PrAutopilotTrigger, number>>;
  dailyDateKey: string;
  dailyCountByTrigger: Partial<Record<PrAutopilotTrigger, number>>;
  lastAction?: PrAutopilotLastAction | undefined;
  escalation?: PrAutopilotEscalation | undefined;
  /** 準備完了を通知済みの head SHA。 */
  notifiedReadySha?: string | undefined;
  /** 表示用のステータス。 */
  status: string;
  /** 最後に PR の状態を確かめた時刻（ms）。表示用。 */
  checkedAt?: number | undefined;
}

export interface PrAutopilotConfig {
  mode: PrAutopilotMode;
  state: PrAutopilotState;
}

export type PrWatchMergeMethod = "squash" | "merge" | "rebase";

export interface PrWatchReviewComment {
  id: string;
  author: string;
  authorAssociation: string;
  body: string;
  url: string;
  createdAt: string;
}

export interface PrWatchReviewThread {
  id: string;
  isOutdated: boolean;
  path: string;
  line: number | null;
  comments: PrWatchReviewComment[];
}

export interface PrWatchChangesRequestedReview {
  id: string;
  author: string;
  authorAssociation: string;
  body: string;
  submittedAt: string;
}

export interface PrWatchFailingCheck {
  name: string;
  detailsUrl: string;
  logTail: string;
}

/** POST /api/session/pr-watch/snapshot の成功時 `pr`。ブリッジ側と形を合わせる。 */
export interface PrWatchSnapshot {
  number: number;
  url: string;
  state: "OPEN" | "MERGED" | "CLOSED";
  isDraft: boolean;
  isCrossRepository: boolean;
  headRefName: string;
  headRefOid: string;
  baseRefName: string;
  mergeable: "MERGEABLE" | "CONFLICTING" | "UNKNOWN";
  mergeStateStatus: "CLEAN" | "BEHIND" | "BLOCKED" | "DIRTY" | "DRAFT" | "HAS_HOOKS" | "UNKNOWN" | "UNSTABLE";
  reviewDecision: "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | "";
  checks: {
    state: "success" | "failure" | "pending" | "none";
    pendingCount: number;
    failing: PrWatchFailingCheck[];
  };
  reviewThreads: PrWatchReviewThread[];
  changesRequestedReviews: PrWatchChangesRequestedReview[];
  allowedMergeMethods: PrWatchMergeMethod[];
}

/** 手動で完了にした記録。取り消しと、新しいターンでの再開のために元の値を持つ。 */
export interface ManualCompletionRecord {
  completedAt: number;
  prevStage?: WorkStage | undefined;
  prevStatus?: "idle" | "running" | "needs_decision" | "done" | undefined;
  prevHealth?: ItemHealth | undefined;
}

export interface EpicSubItem {
  id: string;
  prOrIssueCode: string;
  issueNumber?: number | undefined;
  issueBody?: string | undefined;
  issueUrl?: string | undefined;
  issueLabels?: string[] | undefined;
  issueState?: string | undefined;
  /** 紐付け済み Issue / PR の正データ。issueNumber 等の単一フィールドは主の Issue/PR のミラー。 */
  linkedIssues?: LinkedIssueInfo[] | undefined;
  linkedPrs?: LinkedPrInfo[] | undefined;
  linkedPr?: LinkedPrInfo | undefined;
  suppressedAutoPrNumbers?: number[] | undefined;
  suppressedAutoIssueNumbers?: number[] | undefined;
  sessionProposals?: SessionProposal[] | undefined;
  title: string;
  repo: string;
  repoPath?: string | undefined;
  manualCompletion?: ManualCompletionRecord | undefined;
  stage?: WorkStage | undefined; // 左→右へ一方向に進む工程（未着手 / 実装中 / PR・検証中 / 完了）
  stateSummary: string;
  nextActionText: string;
  health: ItemHealth;
  worktreeBranch: string;
  liveBranch?: string | undefined;
  additions: number;
  deletions: number;
  modifiedFiles?: string[] | undefined;
  fileStats?: WorktreeFileStat[] | undefined;
  assignedAgent: AgentKind;
  modelId?: string | undefined;
  effort?: ReasoningEffort | undefined;
  worktreeMode?: WorktreeMode | undefined;
  approvalMode?: ApprovalMode | undefined;
  worktreeDepStrategy?: WorktreeDepStrategy | undefined;
  externalSessionId?: string | undefined;
  externalSessionAgent?: AgentKind | undefined;
  externalSessionIds?: Partial<Record<AgentKind, string>> | undefined;
  pendingApproval?: PendingApprovalItem | undefined;
  worktreePath?: string | undefined;
  linkedSessionId?: string | undefined;
  lastDurationMs?: number | undefined;
  totalCostUsdMicros?: number | undefined;
  syncedBoardRev?: number | undefined; // Last revision of EpicSharedBoard absorbed by this sub-session
  streamCursor?: number | undefined;
  streamPid?: number | undefined;
  lastAgentEventAt?: number | undefined;
  needsHuman?: boolean | undefined;
  needsHumanAt?: number | undefined;
  autoResumeState?: AutoResumeState | undefined;
  prAutopilot?: PrAutopilotConfig | undefined;
  updatedAtRank?: number | undefined; // Larger = more recently updated
  createdAtRank?: number | undefined; // Larger = more recently created
  dateGroup?: "今日" | "昨日" | "今週" | undefined;
  pulseDigest: PulseDigest;
  sessionLogs?: SessionLogEntry[] | undefined;
  externalizedLogCount?: number | undefined;
  logsLoaded?: boolean | undefined;
}

export interface ArtifactItem {
  id: string;
  title: string;
  kind: "artifact" | "file" | "code";
  badge?: string | undefined;
}

export interface ChangePrItem {
  id: string;
  title: string;
  repoAndPr: string;
  prNumber?: number | undefined;
  prUrl?: string | undefined;
  sessionId?: string | undefined;
  worktreePath?: string | undefined;
  additions?: number | undefined;
  deletions?: number | undefined;
  ciStatus: "failed" | "passed" | "draft";
  ciStatusLabel?: string | undefined;
  actionButtonLabel?: string | undefined;
  readyMarked?: boolean | undefined;
}

export interface EpicGroup {
  id: string;
  name: string; // Auto-generated session-style title (editable by user), no fixed prefix
  subtitle?: string | undefined;
  stage?: WorkStage | undefined; // Epic自体の進行ステージ（未着手 / 実装中 / PR・検証中 / 完了）
  epicBranch: string;
  repoPath?: string | undefined;
  executedCommandsCount: number;
  lastCommandPreview: string;
  updatedAtRank?: number | undefined;
  createdAtRank?: number | undefined;
  dateGroup?: "今日" | "昨日" | "今週" | undefined;
  mentalContextSnapshot: {
    headline: string;
    remainingSummary: string;
    lastUpdated: string;
  };
  sharedBoard?: EpicSharedBoard | undefined; // In-memory structured 3-slot Epic Whiteboard with offset rev
  items: EpicSubItem[];
  artifacts: ArtifactItem[];
  changes: ChangePrItem[];
}

export interface QuickStandaloneSession {
  id: string;
  prOrIssueCode?: string | undefined;
  issueNumber?: number | undefined;
  issueBody?: string | undefined;
  issueUrl?: string | undefined;
  issueLabels?: string[] | undefined;
  issueState?: string | undefined;
  /** 紐付け済み Issue / PR の正データ。issueNumber 等の単一フィールドは主の Issue/PR のミラー。 */
  linkedIssues?: LinkedIssueInfo[] | undefined;
  linkedPrs?: LinkedPrInfo[] | undefined;
  linkedPr?: LinkedPrInfo | undefined;
  suppressedAutoPrNumbers?: number[] | undefined;
  suppressedAutoIssueNumbers?: number[] | undefined;
  sessionProposals?: SessionProposal[] | undefined;
  title: string;
  agent: AgentKind;
  modelId?: string | undefined;
  effort?: ReasoningEffort | undefined;
  pendingApproval?: PendingApprovalItem | undefined;
  manualCompletion?: ManualCompletionRecord | undefined;
  stage?: WorkStage | undefined;
  status: "idle" | "running" | "needs_decision" | "done";
  worktreeBranch: string;
  liveBranch?: string | undefined;
  worktreePath?: string | undefined;
  repo?: string | undefined;
  repoPath?: string | undefined;
  additions?: number | undefined;
  deletions?: number | undefined;
  modifiedFiles?: string[] | undefined;
  fileStats?: WorktreeFileStat[] | undefined;
  worktreeMode?: WorktreeMode | undefined;
  approvalMode?: ApprovalMode | undefined;
  worktreeDepStrategy?: WorktreeDepStrategy | undefined;
  externalSessionId?: string | undefined;
  externalSessionAgent?: AgentKind | undefined;
  externalSessionIds?: Partial<Record<AgentKind, string>> | undefined;
  summary?: string | undefined;
  lastDurationMs?: number | undefined;
  totalCostUsdMicros?: number | undefined;
  epicId?: string | undefined; // undefined when standalone; set when bundled into an Epic
  pinned?: boolean | undefined;
  streamCursor?: number | undefined;
  streamPid?: number | undefined;
  lastAgentEventAt?: number | undefined;
  needsHuman?: boolean | undefined;
  needsHumanAt?: number | undefined;
  autoResumeState?: AutoResumeState | undefined;
  prAutopilot?: PrAutopilotConfig | undefined;
  updatedAtRank?: number | undefined;
  createdAtRank?: number | undefined;
  dateGroup?: "今日" | "昨日" | "今週" | undefined;
  pulseDigest: PulseDigest;
  sessionLogs?: SessionLogEntry[] | undefined;
  externalizedLogCount?: number | undefined;
  logsLoaded?: boolean | undefined;
}

export interface ToolchainStatus {
  id: string;
  display_name: string;
  binary_path: string | null;
  version: string | null;
  available: boolean;
  latestVersion?: string | null | undefined;
  updateAvailable?: boolean | undefined;
  installMethod?: "native" | "homebrew" | "npm" | "manual" | undefined;
  updateCommand?: string | undefined;
  requiresSudo?: boolean | undefined;
}

export type LimitPolicy = "manual" | "auto_failover" | "wait_for_reset";

export interface GoalCriterion {
  id: string;
  text: string;
  verification: string;
  check_command?: string | undefined;
  status: "pending" | "passed" | "uncertain";
  evidence: string;
}

export type ConnectivityNodeStatus = "connected" | "degraded" | "disconnected";

export interface ConnectivityNode {
  id: string;
  title: string;
  layer: string;
  status: ConnectivityNodeStatus;
  summary: string;
  detail?: string | undefined;
  fixTarget?: string | undefined;
}

export interface ConnectivityEdge {
  from: string;
  to: string;
  label: string;
  status: ConnectivityNodeStatus;
}

export interface ConnectivityReport {
  overall: "healthy" | "degraded" | "broken";
  nodes: ConnectivityNode[];
  edges: ConnectivityEdge[];
}

/** 1 プロバイダー配下のログイン済みアカウント（`default` は普段の CLI、`managed` は Chiasma が持つ独立した設定ディレクトリ）。 */
export interface ProviderAccountStatus {
  id: string;
  label: string;
  kind: "default" | "managed";
  active: boolean;
  logged_in: boolean;
  account_email?: string | null | undefined;
  plan_label?: string | null | undefined;
  remaining_percent?: number | null | undefined;
  usage_summary: string;
  /** このアカウントでログインするコマンド。環境変数付きで、そのまま端末に入力できる。 */
  login_command: string;
  removable: boolean;
}

export interface ProviderAuthQuotaStatus {
  id: AgentKind;
  display_name: string;
  available: boolean;
  logged_in: boolean;
  auth_method: string;
  account_email?: string | null | undefined;
  plan_label?: string | null | undefined;
  remaining_percent?: number | null | undefined;
  used_percent?: number | null | undefined;
  quota_window_label?: string | null | undefined;
  resets_at_epoch?: number | null | undefined;
  secondary_remaining_percent?: number | null | undefined;
  secondary_window_label?: string | null | undefined;
  usage_summary: string;
  login_command_hint: string;
  cooldown_until_epoch?: number | null | undefined;
  cooldown_reason?: string | null | undefined;
  exhausted_models?: string[] | undefined;
  status_level?: "healthy" | "low" | "cooldown" | "auth_required" | undefined;
  /** 以降はアカウント切り替え対応。既存フィールドはアクティブなアカウントの値。 */
  active_account_id?: string | undefined;
  multi_account_supported?: boolean | undefined;
  multi_account_unsupported_reason?: string | null | undefined;
  accounts?: ProviderAccountStatus[] | undefined;
}

export interface WorkspaceWorktreeEntry {
  path: string;
  branch: string;
  additions?: number | undefined;
  deletions?: number | undefined;
  modified_files?: string[] | undefined;
  file_stats?: WorktreeFileStat[] | undefined;
  is_clean?: boolean | undefined;
  has_conflicts?: boolean | undefined;
}

export interface RepositoryEntry {
  name: string;
  path: string;
  currentBranch: string;
}

export interface WorkspaceInfo {
  userName: string;
  repoName: string;
  currentBranch: string;
  baseBranch?: string | undefined;
  repoPath: string;
  packageManager?: string | undefined;
  activeProjectId?: string | undefined;
  activeSpaceId?: string | undefined;
  projectName?: string | undefined;
  worktrees: WorkspaceWorktreeEntry[];
  repositories?: RepositoryEntry[] | undefined;
}

export interface HarnessComponentItem {
  kind: string;
  displayName: string;
  content: string;
  version: number;
  updatedBy: string;
}

export interface HarnessLessonItem {
  id: string;
  targetComponent: string;
  triggerSource: string;
  summary: string;
  appliedPatch: string;
  createdAt: string;
}

export interface HarnessProbeCandidateItem {
  candidateId: string;
  label: string;
  agent: string;
  mutatedComponent: string;
  proposedMutation: string;
  worktreeBranch: string;
  worktreePath: string;
  additions: number;
  deletions: number;
  verificationPassed: boolean;
  behavioralContrastNote: string;
  score: number;
}

export interface HarnessPpcRunResult {
  runId: string;
  taskTitle: string;
  winningCandidateId: string;
  composedSummary: string;
  candidates: HarnessProbeCandidateItem[];
  conclusionLines: string[];
  lesson: HarnessLessonItem;
}

/** 一覧の行末に出す状態表示の種別。ボードの配置判定から決める。interrupted はアーカイブで止まったセッション。 */
export type SessionIndicatorTone =
  | "idle"
  | "running"
  | "attention"
  | "auth"
  | "review"
  | "done"
  | "interrupted";

export interface SessionStatusIndicator {
  tone: SessionIndicatorTone;
  label: string;
}

export interface CompressedSessionCapsuleItem {
  sessionId: string;
  kind?: "session" | "epic" | undefined;
  title: string;
  epicId?: string | null | undefined;
  epicName?: string | null | undefined;
  agent: AgentKind;
  worktreeBranch: string;
  worktreePath: string;
  additions?: number | undefined;
  deletions?: number | undefined;
  compressionReason: string;
  conclusionLines: string[];
  compressedAt: string;
  archivedAtEpoch?: number | undefined;
  subItemCount?: number | undefined;
  originalSubItem?: EpicSubItem | undefined;
  originalQuickSession?: QuickStandaloneSession | undefined;
  originalEpic?: EpicGroup | undefined;
  /** アーカイブした時点の状態。以後は更新しないが、紐付いた PR のマージだけは反映する。 */
  finalStatus?: SessionStatusIndicator | undefined;
}

export type AutoArchiveIdleHours = 0 | 12 | 24 | 168;

export interface PastedImageAttachment {
  id: string;
  name: string;
  dataUrl: string;
  savedPath?: string | undefined;
  relPath?: string | undefined;
}

export interface PrCheckItem {
  name: string;
  status: string;
  conclusion: string;
  detailsUrl?: string | undefined;
}

export interface PrCommentItem {
  author: string;
  body: string;
  createdAt: string;
  state?: string | undefined;
}

export interface PrDetailsData {
  number: number;
  title: string;
  url: string;
  state: string;
  isDraft: boolean;
  mergeable: string;
  reviewDecision: string;
  checks: PrCheckItem[];
  comments: PrCommentItem[];
}

export interface DiffModalState {
  open: boolean;
  loading: boolean;
  title: string;
  branch: string;
  worktreePath: string;
  diffText: string;
  additions: number;
  deletions: number;
  modifiedFiles: string[];
}

export interface RightDockTab {
  id: string;
  kind:
    | "new_tab"
    | "browser"
    | "changes"
    | "terminal"
    | "files"
    | "side_chat"
    | "subagents"
    | "page";
  title: string;
  url?: string | undefined;
  history?: string[] | undefined;
  historyIndex?: number | undefined;
  filePath?: string | undefined;
  pageMarkdown?: string | undefined;
}

export interface BrowserHistoryEntry {
  id: string;
  title: string;
  url: string;
  domain: string;
  visitedAt: string;
}

export interface PrDetailsState {
  loading: boolean;
  branch: string;
  data: PrDetailsData | null;
  error: string | null;
}

export interface RightChangesDiffState {
  loading: boolean;
  branch: string;
  worktreePath: string;
  diffText: string;
  unifiedDiff?: string | undefined;
  additions: number;
  deletions: number;
  modifiedFiles: string[];
  fileStats?: WorktreeFileStat[] | undefined;
}

export interface AgentCapabilityItem {
  id: string;
  name: string;
  category: "builtin_tool" | "mcp_server" | "agent_skill" | "subagent";
  description: string;
  enabled: boolean;
  defaultEnabled: boolean;
  source: string;
  tools: string[];
  mcpServerKey?: string | undefined;
  mcpCommand?: string | undefined;
  mcpArgs?: string[] | undefined;
  skillPath?: string | undefined;
  settingsTab?: string | undefined;
  removable?: boolean | undefined;
}

export type SettingsTabId =
  | "general"
  | "reply_display"
  | "agents"
  | "chia"
  | "browser"
  | "computer_use"
  | "worktree_pr"
  | "smart_archive"
  | "harness"
  | "mcp";

export type ExternalEditorId =
  | "cursor"
  | "vscode"
  | "zed"
  | "antigravity"
  | "windsurf"
  | "ghostty"
  | "terminal"
  | "finder";

export const EXTERNAL_EDITOR_OPTIONS: Array<{
  id: ExternalEditorId;
  label: string;
}> = [
  { id: "cursor", label: "Cursor" },
  { id: "vscode", label: "VS Code" },
  { id: "zed", label: "Zed" },
  { id: "antigravity", label: "Antigravity" },
  { id: "windsurf", label: "Windsurf" },
  { id: "ghostty", label: "Ghostty" },
  { id: "terminal", label: "Terminal" },
  { id: "finder", label: "Finder" },
];

export interface SpaceRecord {
  id: string;
  name: string;
  icon: string;
  accentColor: string;
  sortOrder: number;
  runningCount?: number | undefined;
  awaitingApprovalCount?: number | undefined;
  residentAgent?: {
    enabled: boolean;
    permission: "observe" | "auto_resume" | "auto_fix";
    autoWorktreeReclaim: boolean;
  } | undefined;
}

export type ProjectKnowledgeKind = "note" | "doc_path" | "decision" | "url";

export interface ProjectKnowledgeItem {
  id: string;
  key: string;
  title: string;
  kind: ProjectKnowledgeKind;
  content: string;
  sourceEpicId?: string | undefined;
  updatedAtEpoch: number;
}

export interface ProjectRecord {
  id: string;
  spaceId: string;
  name: string;
  accentColor: string;
  primaryRepoPath: string | null;
  linkedRepoPaths: string[];
  instructions: string;
  knowledge: ProjectKnowledgeItem[];
  defaultAgent?: AgentKind | (string & {}) | undefined;
  defaultModel?: string | undefined;
  defaultApprovalMode?: ApprovalMode | (string & {}) | undefined;
  pinned: boolean;
  archived: boolean;
  archivedAtEpoch?: number | undefined;
  lastOpenedAtEpoch: number;
  activeEpicCount: number;
  activeSessionCount: number;
  archivedItemCount: number;
  storageRoot?: string | undefined;
  repoExists?: boolean | undefined;
  runningCount?: number | undefined;
  awaitingApprovalCount?: number | undefined;
  residentAgent?: {
    enabled: boolean;
    permission: "observe" | "auto_resume" | "auto_fix";
    autoWorktreeReclaim: boolean;
  } | undefined;
}

export interface ProjectActivityEntry {
  projectId: string;
  spaceId: string;
  runningCount: number;
  awaitingApprovalCount: number;
  runningSessionIds: string[];
}

export interface ProjectsPayload {
  status?: string | undefined;
  activeSpaceId: string;
  activeProjectId: string;
  spaces: SpaceRecord[];
  projects: ProjectRecord[];
}

export type CenterMode =
  | "all_epics"
  | "table"
  | "focus_card"
  | "new_session"
  | "project_hub"
  | "github_issues"
  | "attention_queue"
  | "chia";

export type ComposerMenuKind =
  | "worktree"
  | "model"
  | "target"
  | "issue"
  | "context"
  | "approval"
  | "hero_repo"
  | "repo"
  | null;
