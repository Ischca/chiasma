import React, { useMemo, useState } from "react";
import { describeExecutionError } from "../lib/executionError";
import { isImeComposingEvent } from "../lib/ime";
import type {
  ChiaActivityState,
  ChiaBotTask,
  ChiaBotsResponse,
  ChiaGrowthResponse,
  ChiaStatusResponse,
} from "../lib/chia";
import { AGENT_LABELS } from "../lib/modelCatalog";
import type { AttentionQueueItem } from "../lib/sessionSupervisor";
import type { AgentKind, DecisionOption } from "../types/kanban";
import {
  ChiaAvatar,
  botTaskStatusToMood,
  chiaActivityPhaseToMood,
  chiaLifecycleToMood,
  deriveBotAvatarConfig,
} from "./ChiaAvatar";
import { IconCheck, IconChevronRight, IconEpic, IconExternalIde } from "./Icons";
import { useProviderAuthActions } from "./ProviderAuthContext";

export interface AttentionQueuePanelProps {
  items: AttentionQueueItem[];
  autoResumeEnabled: boolean;
  autoResumePaused: boolean;
  residentActive?: boolean | undefined;
  residentPaused?: boolean | undefined;
  chiaActivity?: ChiaActivityState | undefined;
  chiaStatus?: ChiaStatusResponse | null | undefined;
  chiaBots?: ChiaBotsResponse | null | undefined;
  chiaGrowth?: ChiaGrowthResponse | null | undefined;
  chiaAgent?: AgentKind | undefined;
  canDelegateToChia?: boolean | undefined;
  onDelegateToChia?: ((objective: string) => Promise<boolean>) | undefined;
  onToggleAutoResume: () => void;
  onTogglePauseAutoResume: () => void;
  onToggleResidentPause?: (() => void) | undefined;
  onOpenSession: (item: AttentionQueueItem) => void;
  onSelectDecisionOption: (item: AttentionQueueItem, option: DecisionOption) => void;
}

function formatWaitingDuration(ms: number): string {
  const sec = Math.floor(ms / 1000);
  if (sec < 60) return `${sec}秒前`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}分待ち`;
  const hrs = Math.floor(min / 60);
  return `${hrs}時間待ち`;
}

function ChiaRequestRow(props: {
  onDelegateToChia: (objective: string) => Promise<boolean>;
}) {
  const { onDelegateToChia } = props;
  const [chiaObjective, setChiaObjective] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const submit = async () => {
    const trimmed = chiaObjective.trim();
    if (!trimmed || submitting) return;
    setSubmitting(true);
    try {
      const result = await onDelegateToChia(trimmed);
      if (result) {
        setChiaObjective("");
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="chia-request-row">
      <input
        type="text"
        data-testid="chia-request-input"
        className="chia-request-input"
        style={{ outline: "none" }}
        value={chiaObjective}
        disabled={submitting}
        placeholder="Chia に目的を伝える"
        onChange={(e) => setChiaObjective(e.target.value)}
        onKeyDown={(e) => {
          if (isImeComposingEvent(e)) return;
          if (e.key === "Enter") {
            e.preventDefault();
            void submit();
          }
        }}
      />
      <button
        type="button"
        data-testid="chia-request-submit"
        className="attention-option-btn recommended"
        style={{ outline: "none" }}
        disabled={!chiaObjective.trim() || submitting}
        onClick={() => void submit()}
      >
        {submitting ? "送信中" : "依頼"}
      </button>
    </div>
  );
}

const BOT_STATUS_LABELS: Record<string, string> = {
  queued: "受付",
  running: "実行中",
  completed: "完了",
  failed: "失敗",
  awaiting_approval: "判断待ち",
};

function botStatusLabel(status: string): string {
  return BOT_STATUS_LABELS[status] ?? status;
}

function resolveBotRoleLabel(task: ChiaBotTask, chiaBots: ChiaBotsResponse): string {
  const bot = chiaBots.bots.find((b) => b.id === task.botId);
  return bot?.roleLabel || task.role;
}

function pickVisibleBotTasks(chiaBots: ChiaBotsResponse | null | undefined): ChiaBotTask[] {
  if (!chiaBots || chiaBots.tasks.length === 0) return [];
  return [...chiaBots.tasks]
    .sort((a, b) => b.updatedAtEpoch - a.updatedAtEpoch)
    .slice(0, 4);
}

function ChiaBotsStrip({ chiaBots }: { chiaBots: ChiaBotsResponse | null | undefined }) {
  const visibleTasks = pickVisibleBotTasks(chiaBots);
  if (!chiaBots || visibleTasks.length === 0) return null;

  return (
    <div className="chia-bots-strip" data-testid="chia-bots-strip">
      <span className="chia-bots-strip-label">派生Bot ({chiaBots.tasks.length}件):</span>
      <div className="chia-bot-task-list">
        {visibleTasks.map((t) => {
          const detail = t.errorMessage || t.resultSummary || t.objective;
          return (
            <div
              key={t.id}
              className={`chia-bot-pill chia-bot-pill--${t.status}`}
              data-testid={`chia-bot-task-${t.id}`}
            >
              <ChiaAvatar
                config={deriveBotAvatarConfig(t.role)}
                mood={botTaskStatusToMood(t.status)}
                size={18}
                testId={`chia-bot-avatar-${t.id}`}
              />
              <span className="chia-bot-role">{resolveBotRoleLabel(t, chiaBots)}</span>
              <span className="chia-bot-status" data-testid={`chia-bot-status-${t.id}`}>
                {botStatusLabel(t.status)}
              </span>
              <span className="chia-bot-session" data-testid={`chia-bot-session-${t.id}`}>
                {t.sessionId}
              </span>
              {detail && (
                <span className="chia-bot-detail" title={detail}>
                  {detail}
                </span>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

function deriveBannerMood(
  chiaStatus: ChiaStatusResponse | null | undefined,
  chiaBots: ChiaBotsResponse | null | undefined
) {
  const tasks = chiaBots?.tasks ?? [];
  if (tasks.some((t) => t.status === "awaiting_approval")) return "waiting_human" as const;
  if (tasks.some((t) => t.status === "running")) return "working" as const;
  if (tasks.some((t) => t.status === "queued")) return "thinking" as const;
  const baseMood = chiaLifecycleToMood(chiaStatus ? chiaStatus.decision.state : undefined);
  if (baseMood === "idle" && tasks.some((t) => t.status === "completed")) {
    return "success" as const;
  }
  return baseMood;
}

function resolveBannerTopTarget(
  chiaActivity: ChiaActivityState | undefined,
  top: ChiaStatusResponse["decision"]["topCandidate"] | undefined,
  topMatchesTarget: boolean
): string {
  const phase = chiaActivity?.phase;
  if (phase === "disconnected" || phase === "disabled") return "";
  if (chiaActivity?.targetProjectName) {
    const fallbackTitle = topMatchesTarget ? top?.title : undefined;
    const title = chiaActivity.targetTitle ?? fallbackTitle;
    return title ? `${chiaActivity.targetProjectName} / ${title}` : chiaActivity.targetProjectName;
  }
  return top && !chiaActivity ? `${top.projectName} / ${top.title}` : "";
}

function isTopMatchingTarget(
  top: ChiaStatusResponse["decision"]["topCandidate"] | undefined,
  targetPid: string | undefined,
  targetSid: string | undefined
): boolean {
  if (!top) return false;
  if (targetPid && top.projectId !== targetPid) return false;
  if (targetSid && top.sessionId !== targetSid) return false;
  return true;
}

function formatBannerOutcome(chiaActivity: ChiaActivityState | undefined): string {
  const outcome = chiaActivity?.latestOutcome;
  return outcome ? `${outcome.summary} (${outcome.outcome})` : "";
}

function resolveBannerMood(
  chiaActivity: ChiaActivityState | undefined,
  chiaStatus: ChiaStatusResponse | null | undefined,
  chiaBots: ChiaBotsResponse | null | undefined
) {
  return chiaActivity
    ? chiaActivityPhaseToMood(chiaActivity.phase)
    : deriveBannerMood(chiaStatus, chiaBots);
}

function resolveBannerSummary(
  chiaActivity: ChiaActivityState | undefined,
  chiaStatus: ChiaStatusResponse | null | undefined
): string {
  if (chiaActivity) return chiaActivity.workSummary;
  return chiaStatus ? chiaStatus.decision.summary : "待機中";
}

function isActivityOnline(phase: ChiaActivityState["phase"] | undefined): boolean {
  return phase !== "disconnected" && phase !== "disabled";
}

function resolveBannerReason(
  chiaActivity: ChiaActivityState | undefined,
  top: ChiaStatusResponse["decision"]["topCandidate"] | undefined,
  topMatches: boolean
): string {
  if (!isActivityOnline(chiaActivity?.phase)) return "";
  if (chiaActivity?.rationale) return chiaActivity.rationale;
  return topMatches && top ? top.reason : "";
}

function readBannerViewModel(
  chiaActivity: ChiaActivityState | undefined,
  chiaStatus: ChiaStatusResponse | null | undefined,
  chiaBots: ChiaBotsResponse | null | undefined
) {
  const top = chiaStatus?.decision.topCandidate;
  const topMatches = isTopMatchingTarget(
    top,
    chiaActivity?.targetProjectId,
    chiaActivity?.targetSessionId
  );
  const phase = chiaActivity?.phase;
  return {
    appearance: chiaStatus?.appearance,
    phase,
    phaseLabel: chiaActivity?.label,
    mood: resolveBannerMood(chiaActivity, chiaStatus, chiaBots),
    summaryText: resolveBannerSummary(chiaActivity, chiaStatus),
    topTarget: resolveBannerTopTarget(chiaActivity, top, topMatches),
    topReason: resolveBannerReason(chiaActivity, top, topMatches),
    latestOutcome: formatBannerOutcome(chiaActivity),
    showBotsStrip: isActivityOnline(phase) && phase !== "paused",
  };
}

function ChiaInsightsRow({ chiaGrowth }: { chiaGrowth: ChiaGrowthResponse | null | undefined }) {
  if (!chiaGrowth) return null;
  const activePolicy = chiaGrowth.policies.find((p) => p.active);
  const { qualityScorePct, completionSamples } = chiaGrowth.metrics;
  if (!activePolicy && completionSamples === 0) return null;

  return (
    <div className="chia-growth-text" data-testid="chia-growth-summary">
      <span>
        学習: 品質 {qualityScorePct}% (完了 {completionSamples}件)
      </span>
      {activePolicy && (
        <span>
          {" "}
          / 改善: {activePolicy.description}（{activePolicy.rationale}）
        </span>
      )}
    </div>
  );
}

function ChiaFailureHeadline(props: {
  isAuthFailure: boolean;
  chiaAgent: AgentKind;
  auth: ReturnType<typeof useProviderAuthActions>;
}) {
  const { isAuthFailure, chiaAgent, auth } = props;
  return (
    <div className="chia-failure-headline" data-testid="chia-failure-headline">
      <div className="chia-failure-next-step">
        必要な操作:{" "}
        {isAuthFailure
          ? `${AGENT_LABELS[chiaAgent].short} の認証が切れています。再ログインして復旧してください。`
          : "処理が停止しています。詳細を確認し、設定確認または再指示を行ってください。"}
      </div>
      {auth && (
        <div className="chia-recovery-actions" data-testid="chia-recovery-actions">
          {isAuthFailure && (
            <button
              type="button"
              data-testid="chia-recovery-relogin"
              data-agent={chiaAgent}
              className="attention-option-btn recommended"
              style={{ outline: "none" }}
              onClick={() => auth.launchLogin(chiaAgent, "internal")}
            >
              {`再ログイン（${AGENT_LABELS[chiaAgent].short}）`}
            </button>
          )}
          <button
            type="button"
            data-testid="chia-recovery-settings"
            className="attention-option-btn"
            style={{ outline: "none" }}
            onClick={() => auth.openAgentSettings()}
          >
            エージェント・認証設定を開く
          </button>
        </div>
      )}
    </div>
  );
}

function ChiaBannerDetails(props: {
  topTarget: string;
  topReason: string;
  latestOutcome: string;
  chiaGrowth: ChiaGrowthResponse | null | undefined;
  isFailure: boolean;
}) {
  const { topTarget, topReason, latestOutcome, chiaGrowth, isFailure } = props;
  if (!topTarget && !topReason && !latestOutcome && !chiaGrowth) return null;

  const content = (
    <>
      {topTarget && (
        <div className="chia-rationale-text" data-testid="chia-top-target">
          対象セッション: {topTarget}
        </div>
      )}
      {topReason && (
        <div className="chia-rationale-text" data-testid="chia-top-rationale">
          判断理由: {topReason}
        </div>
      )}
      {latestOutcome && (
        <div className="chia-rationale-text" data-testid="chia-latest-outcome">
          直近結果: {latestOutcome}
        </div>
      )}
      <ChiaInsightsRow chiaGrowth={chiaGrowth} />
    </>
  );

  if (!isFailure) return content;
  return (
    <details className="chia-tech-details" data-testid="chia-tech-details">
      <summary>技術詳細・判断理由</summary>
      {content}
    </details>
  );
}

const ACTIVE_CHIA_PHASES = new Set(["judging", "delegating", "executing"]);

function isRecentChiaFailureOutcome(chiaActivity: ChiaActivityState | undefined): boolean {
  const latest = chiaActivity?.latestOutcome;
  if (!latest?.isRecent) return false;
  const outcome = latest.outcome.toLowerCase();
  return outcome === "failed" || outcome === "error";
}

function resolveChiaFailureFlags(
  vm: ReturnType<typeof readBannerViewModel>,
  chiaActivity: ChiaActivityState | undefined
): { isFailure: boolean; isAuthFailure: boolean } {
  const isFailure =
    vm.phase === "disconnected" ||
    (!ACTIVE_CHIA_PHASES.has(vm.phase ?? "") &&
      (isRecentChiaFailureOutcome(chiaActivity) || /失敗|エラー|error|failed/i.test(vm.summaryText)));
  if (!isFailure) return { isFailure: false, isAuthFailure: false };
  const text = [vm.summaryText, vm.topReason, vm.latestOutcome].filter(Boolean).join(" ");
  return { isFailure: true, isAuthFailure: describeExecutionError(text).kind === "auth" };
}

function ChiaSummaryBanner(props: {
  chiaActivity: ChiaActivityState | undefined;
  chiaStatus: ChiaStatusResponse | null | undefined;
  chiaBots: ChiaBotsResponse | null | undefined;
  chiaGrowth: ChiaGrowthResponse | null | undefined;
  chiaAgent: AgentKind;
  canDelegateToChia: boolean;
  onDelegateToChia: ((objective: string) => Promise<boolean>) | undefined;
}) {
  const {
    chiaActivity,
    chiaStatus,
    chiaBots,
    chiaGrowth,
    chiaAgent,
    canDelegateToChia,
    onDelegateToChia,
  } = props;
  const auth = useProviderAuthActions();
  if (!chiaActivity && !chiaStatus && !canDelegateToChia) return null;

  const vm = readBannerViewModel(chiaActivity, chiaStatus, chiaBots);
  const { isFailure, isAuthFailure } = resolveChiaFailureFlags(vm, chiaActivity);

  return (
    <section
      className={`chia-summary-card${isFailure ? " is-failure" : ""}`}
      data-testid="chia-summary-card"
    >
      <div className="chia-summary-top">
        <ChiaAvatar
          config={vm.appearance}
          mood={vm.mood}
          size={36}
          testId="chia-banner-avatar"
        />
        <span className="chia-badge">Chia</span>
        {vm.phase && vm.phaseLabel && (
          <span
            className={`chia-phase-pill chia-phase-pill--${vm.phase}`}
            data-testid="chia-banner-phase"
          >
            {vm.phaseLabel}
          </span>
        )}
        <span className="chia-summary-text" data-testid="chia-decision-summary">
          {vm.summaryText}
        </span>
      </div>

      {isFailure && (
        <ChiaFailureHeadline
          isAuthFailure={isAuthFailure}
          chiaAgent={chiaAgent}
          auth={auth}
        />
      )}

      <ChiaBannerDetails
        topTarget={vm.topTarget}
        topReason={vm.topReason}
        latestOutcome={vm.latestOutcome}
        chiaGrowth={chiaGrowth}
        isFailure={isFailure}
      />

      {vm.showBotsStrip && <ChiaBotsStrip chiaBots={chiaBots} />}
      {canDelegateToChia && onDelegateToChia && (
        <div className="chia-free-input-section" data-testid="chia-free-input-section">
          <div className="chia-free-input-label">別の指示を送る（自由入力）</div>
          <ChiaRequestRow onDelegateToChia={onDelegateToChia} />
        </div>
      )}
    </section>
  );
}

type AttentionSortMode = "priority" | "waiting" | "impact";

function sortAttentionItems(
  items: readonly AttentionQueueItem[],
  mode: AttentionSortMode
): AttentionQueueItem[] {
  const copy = [...items];
  if (mode === "waiting") {
    return copy.sort((a, b) => b.waitingMs - a.waitingMs || b.priorityScore - a.priorityScore);
  }
  if (mode === "impact") {
    return copy.sort(
      (a, b) => b.blockedWorkCount - a.blockedWorkCount || b.waitingMs - a.waitingMs
    );
  }
  return copy.sort((a, b) => b.priorityScore - a.priorityScore);
}

export const AttentionQueuePanel = React.memo<AttentionQueuePanelProps>((props) => {
  const {
    items,
    autoResumeEnabled,
    autoResumePaused,
    residentActive,
    residentPaused,
    chiaActivity,
    chiaStatus,
    chiaBots,
    chiaGrowth,
    chiaAgent,
    canDelegateToChia,
    onDelegateToChia,
    onToggleAutoResume,
    onTogglePauseAutoResume,
    onToggleResidentPause,
    onOpenSession,
    onSelectDecisionOption,
  } = props;
  const [sortMode, setSortMode] = useState<AttentionSortMode>("priority");
  const auth = useProviderAuthActions();
  const sortedItems = useMemo(() => sortAttentionItems(items, sortMode), [items, sortMode]);

  return (
    <div className="attention-queue-panel">
      <header className="attention-queue-header">
        <div className="attention-queue-title-wrap">
          <h2 className="attention-queue-title">要対応キュー</h2>
          <span className="attention-queue-count">{items.length}</span>
        </div>
        <div className="attention-queue-controls">
          <div
            className="attention-sort-group"
            role="group"
            aria-label="並び替え"
            data-testid="attention-sort-controls"
          >
            {(
              [
                { id: "priority", label: "優先度順" },
                { id: "waiting", label: "待ち時間順" },
                { id: "impact", label: "影響件数順" },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                type="button"
                data-testid={`attention-sort-${opt.id}`}
                className={`board-sliders-btn ${sortMode === opt.id ? "active" : ""}`}
                style={{ outline: "none" }}
                onClick={() => setSortMode(opt.id)}
              >
                <span>{opt.label}</span>
              </button>
            ))}
          </div>
          {residentActive && onToggleResidentPause && (
            <button
              type="button"
              data-testid="attention-resident-pause-btn"
              className={`board-sliders-btn ${residentPaused ? "is-paused" : "active"}`}
              style={{ outline: "none" }}
              onClick={onToggleResidentPause}
            >
              <span>{residentPaused ? "常駐Botを再開" : "常駐Botを停止"}</span>
            </button>
          )}
          <button
            type="button"
            className={`board-sliders-btn ${autoResumeEnabled ? "active" : ""}`}
            style={{ outline: "none" }}
            onClick={onToggleAutoResume}
          >
            <span>自動再開: {autoResumeEnabled ? "ON" : "OFF"}</span>
          </button>
          {autoResumeEnabled && (
            <button
              type="button"
              className={`board-sliders-btn ${autoResumePaused ? "is-paused" : ""}`}
              style={{ outline: "none" }}
              onClick={onTogglePauseAutoResume}
            >
              <span>{autoResumePaused ? "自動再開を再開" : "全自動再開を停止"}</span>
            </button>
          )}
        </div>
      </header>

      <ChiaSummaryBanner
        chiaActivity={chiaActivity}
        chiaStatus={chiaStatus}
        chiaBots={chiaBots}
        chiaGrowth={chiaGrowth}
        chiaAgent={chiaAgent ?? "claude_code"}
        canDelegateToChia={Boolean(canDelegateToChia)}
        onDelegateToChia={onDelegateToChia}
      />

      {items.length === 0 ? (
        <div className="attention-queue-empty">
          <span className="attention-queue-empty-icon" aria-hidden="true">
            <IconCheck />
          </span>
          <h3>要対応のセッションはありません</h3>
        </div>
      ) : (
        <div className="attention-queue-list" data-testid="attention-queue-list">
          {sortedItems.map((item) => (
            <article
              key={`${item.projectId ?? "active"}:${item.id}:${item.prNumber ?? "none"}:${item.stopReason}`}
              className="attention-queue-card"
            >
              <div className="attention-queue-card-top">
                <div className="attention-queue-meta">
                  {item.projectName && (
                    <span className="attention-queue-project">{item.projectName}</span>
                  )}
                  <span className="attention-queue-epic">
                    <IconEpic />
                    <span>{item.epicName ?? "単発セッション"}</span>
                  </span>
                  <span className="attention-queue-agent">{AGENT_LABELS[item.agent].name}</span>
                  <span className="attention-queue-wait">{formatWaitingDuration(item.waitingMs)}</span>
                </div>
                <span className="mc-status-badge badge-needs_decision">
                  <span className="badge-dot" />
                  {item.reasonLabel}
                </span>
              </div>

              <div className="attention-queue-card-body">
                <div className="attention-queue-session-title">{item.title}</div>
                {item.lastActionText && (
                  <p className="attention-queue-action-done">実施済み: {item.lastActionText}</p>
                )}
                {item.questionSummary && (
                  <p className="attention-queue-summary">次の判断: {item.questionSummary}</p>
                )}
              </div>

              <div className="attention-queue-card-actions">
                <div className="attention-queue-options">
                  {item.stopReason === "auth_required" && auth && (
                    <button
                      type="button"
                      data-testid={`attention-relogin-${item.id}`}
                      className="attention-option-btn recommended"
                      style={{ outline: "none" }}
                      onClick={() => auth.launchLogin(item.agent, "internal")}
                    >
                      再ログイン
                    </button>
                  )}
                  {item.options.slice(0, 3).map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      className={`attention-option-btn ${opt.recommended ? "recommended" : ""}`}
                      style={{ outline: "none" }}
                      onClick={() => onSelectDecisionOption(item, opt)}
                    >
                      {opt.label}
                    </button>
                  ))}
                  {item.prUrl && (
                    <a
                      href={item.prUrl}
                      target="_blank"
                      rel="noreferrer"
                      className="attention-option-btn"
                      style={{ outline: "none" }}
                    >
                      <IconExternalIde />
                      <span>PR #{item.prNumber ?? ""}</span>
                    </a>
                  )}
                </div>
                <button
                  type="button"
                  className="attention-open-btn"
                  style={{ outline: "none" }}
                  onClick={() => onOpenSession(item)}
                >
                  <span>開く</span>
                  <IconChevronRight />
                </button>
              </div>
            </article>
          ))}
        </div>
      )}
    </div>
  );
});
