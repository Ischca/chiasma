import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { isAssistantReplyEntry } from "../lib/sessionStream";
import type { SubagentAttempt, SubagentTask, SubagentTaskSource } from "../lib/subagentTasks";
import type { SessionLogEntry } from "../types/kanban";
import { MarkdownMessage } from "./MarkdownMessage";
import { PolishedMarkdown } from "./PolishedMarkdown";
import {
  getSubagentStatusTone,
  subagentStatusLabel,
  summarizeSubagentProgress,
} from "./SubagentActivityCard";
import { orchestratorRoleLabel } from "./OrchestratorPanel";

const LOG_WINDOW_LIMIT = 80;

const sourceLabels: Record<SubagentTaskSource, string> = {
  orchestrator_plan: "計画",
  orchestrator_review: "レビュー",
  orchestrator_legacy: "オーケストレーター",
  delegation: "委譲",
  user: "ユーザー",
};

export interface SubagentPaneGroup {
  key: string;
  title: string;
  tasks: SubagentTask[];
}

function taskTonePriority(status: string): number {
  const tone = getSubagentStatusTone(status);
  if (tone === "running") return 0;
  if (tone === "failed") return 1;
  if (tone === "idle") return 2;
  return 3;
}

function summarizeTaskRow(task: SubagentTask): { summary: string; timeText: string } {
  const latestAttempt = task.attempts.at(-1);
  return summarizeSubagentProgress({
    logs: latestAttempt?.logs ?? [],
    result: latestAttempt?.result,
    prompt: task.prompt,
  });
}

export function SubagentPane({ groups, selected, onSelect, runControls, renderLogs }: {
  groups: SubagentPaneGroup[];
  selected?: SubagentTask | undefined;
  onSelect: (key: string) => void;
  runControls?: ReactNode;
  renderLogs: (logs: SessionLogEntry[], active: boolean) => ReactNode;
}) {
  const detailId = useId();
  const detailRef = useRef<HTMLElement>(null);
  const autoFollowRef = useRef(true);
  const prevSelectedKeyRef = useRef<string | undefined>(undefined);
  const [showAllLogs, setShowAllLogs] = useState(false);

  const activeStreaming = Boolean(
    selected && ["pending", "pending_init", "launched", "running", "awaiting_approval"].includes(selected.status)
  );
  const streamSignature = selected?.attempts
    .map((attempt) => `${attempt.id}:${attempt.status}:${attempt.logs.length}:${attempt.logs.at(-1)?.content.length ?? 0}`)
    .join("|");

  const sortedGroups = useMemo(
    () =>
      groups
        .filter((group) => group.tasks.length > 0)
        .map((group) => ({
          ...group,
          tasks: [...group.tasks].sort(
            (a, b) => taskTonePriority(a.status) - taskTonePriority(b.status)
          ),
        })),
    [groups]
  );

  useEffect(() => {
    const el = detailRef.current;
    const keyChanged = prevSelectedKeyRef.current !== selected?.key;
    prevSelectedKeyRef.current = selected?.key;
    if (keyChanged) {
      setShowAllLogs(false);
      autoFollowRef.current = true;
      if (el) {
        el.scrollTop = activeStreaming ? el.scrollHeight : 0;
      }
      return;
    }
    if (!el || !activeStreaming || !autoFollowRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [selected?.key, activeStreaming, streamSignature]);

  if (!selected) return <p className="subagent-pane-empty">サブエージェントの実行はありません</p>;
  const { attempts, assignee } = selected;
  const model = [assignee.agent, assignee.model].filter(Boolean).join(" · ");

  const toggleAllDetails = (open: boolean) => {
    const root = detailRef.current;
    if (!root) return;
    root.querySelectorAll("details.chat-turn-history-fold").forEach((el) => {
      if (el instanceof HTMLDetailsElement) el.open = open;
    });
  };

  const jumpToLatest = () => {
    const root = detailRef.current;
    if (!root) return;
    autoFollowRef.current = true;
    root.scrollTop = root.scrollHeight;
  };

  const renderAttempt = ({ id, logs, result, status }: SubagentAttempt) => {
    const active = ["running", "awaiting_approval"].includes(status);
    const reply = active ? undefined : logs.filter(isAssistantReplyEntry).at(-1);
    const workLogs = logs.filter((entry) => entry !== reply && entry.eventKind !== "turn_completed");
    const hiddenCount = !showAllLogs && workLogs.length > LOG_WINDOW_LIMIT
      ? workLogs.length - LOG_WINDOW_LIMIT
      : 0;
    const visibleWorkLogs = hiddenCount > 0 ? workLogs.slice(-LOG_WINDOW_LIMIT) : workLogs;
    const outcome = result || reply?.content;
    return (
      <>
        {hiddenCount > 0 && (
          <button
            type="button"
            className="btn-secondary-sm"
            data-testid="subagent-show-older-logs"
            style={{ outline: "none", marginBottom: 8 }}
            onClick={() => setShowAllLogs(true)}
          >
            過去のログ {hiddenCount}件を表示
          </button>
        )}
        {visibleWorkLogs.length ? renderLogs(visibleWorkLogs, active) : (
          <p className="subagent-pane-empty">{active ? "ログを待っています" : "作業ログの記録なし"}</p>
        )}
        {outcome && (
          <div className="subagent-pane-result">
            <h4>結果</h4>
            <PolishedMarkdown text={outcome} live={active} batchKey={`subagent:${id}`} />
          </div>
        )}
      </>
    );
  };

  return (
    <section className="subagent-pane" aria-label="サブエージェントの実行">
      <div className="subagent-pane-list" data-testid="subagent-pane-list">
        {sortedGroups.map((group) => (
          <div key={group.key}>
            <h3 className="subagent-pane-group" title={group.title}>{group.title}</h3>
            <ul role="list">
              {group.tasks.map((child) => {
                const tone = getSubagentStatusTone(child.status);
                const { summary, timeText } = summarizeTaskRow(child);
                return (
                  <li key={child.key}>
                    <button
                      type="button"
                      className={`subagent-pane-row is-${tone}`}
                      data-child-key={child.key}
                      data-status-tone={tone}
                      aria-pressed={selected.key === child.key}
                      aria-controls={detailId}
                      onClick={() => onSelect(child.key)}
                    >
                      <span className="subagent-pane-row-title" title={child.title}>{child.title}</span>
                      {summary && <span className="subagent-pane-row-summary">{summary}</span>}
                      <span className="subagent-pane-row-foot">
                        {child.assignee.role && (
                          <span className="subagent-pane-meta">{orchestratorRoleLabel(child.assignee.role)}</span>
                        )}
                        {timeText && <span className="subagent-pane-meta">{timeText}</span>}
                        <span className={`subagent-pane-state is-${tone}`}>{subagentStatusLabel(child.status)}</span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        ))}
      </div>
      <section
        id={detailId}
        ref={detailRef}
        className="subagent-pane-detail"
        aria-label="個別ログ"
        onScroll={(event) => {
          const el = event.currentTarget;
          autoFollowRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
        }}
      >
        <div key={selected.key}>
          <div className="subagent-detail-topbar">
            <div>
              <h3>{selected.title}</h3>
              <p className="subagent-pane-meta">{[sourceLabels[selected.source], model].filter(Boolean).join(" · ")}</p>
            </div>
            <div className="subagent-detail-actions" data-testid="subagent-detail-controls">
              <button
                type="button"
                className="btn-secondary-sm"
                data-testid="subagent-expand-all"
                style={{ outline: "none" }}
                onClick={() => toggleAllDetails(true)}
              >
                すべて展開
              </button>
              <button
                type="button"
                className="btn-secondary-sm"
                data-testid="subagent-collapse-all"
                style={{ outline: "none" }}
                onClick={() => toggleAllDetails(false)}
              >
                すべて折りたたむ
              </button>
              <button
                type="button"
                className="btn-secondary-sm"
                data-testid="subagent-jump-latest"
                style={{ outline: "none" }}
                onClick={jumpToLatest}
              >
                最新位置へ
              </button>
            </div>
          </div>
          {runControls}
          {selected.prompt && selected.prompt !== selected.title && (
            <details className="chat-turn-history-fold">
              <summary className="chat-turn-history-toggle">
                <span className="chat-subagent-marker" aria-hidden="true" /> 委譲内容
              </summary>
              <div className="chat-turn-history-body"><MarkdownMessage text={selected.prompt} /></div>
            </details>
          )}
          {attempts.length > 1 ? (
            attempts.map((attempt, index) => (
              <details className="chat-turn-history-fold" key={attempt.id} open={index === attempts.length - 1}>
                <summary className="chat-turn-history-toggle">
                  <span className="chat-subagent-marker" aria-hidden="true" />
                  実行 {index + 1} · {subagentStatusLabel(attempt.status)}
                </summary>
                <div className="chat-turn-history-body">{renderAttempt(attempt)}</div>
              </details>
            ))
          ) : attempts[0] ? renderAttempt(attempts[0]) : (
            <p className="subagent-pane-empty">実行履歴はありません</p>
          )}
        </div>
      </section>
    </section>
  );
}
