import React, { useEffect, useRef, useState } from "react";
import { apiFetch, BRIDGE_BASE_URL } from "../lib/api";
import { readJsonRecord } from "../lib/workspaceGuards";

export interface CliUpdateActiveWarning {
  toolchainId: string;
  count: number;
  command: string;
}

export interface CliUpdateState {
  updatingId: string | null;
  logs: string;
  statusMessage: string | null;
  sudoCommand: string | null;
  activeWarning: CliUpdateActiveWarning | null;
  startUpdate: (toolchainId: string, force?: boolean) => Promise<void>;
  dismiss: () => void;
}

function asString(value: unknown): string {
  return typeof value === "string" ? value : "";
}

export function useCliUpdate(onRescanToolchains?: () => Promise<void> | void): CliUpdateState {
  const [updatingId, setUpdatingId] = useState<string | null>(null);
  const [logs, setLogs] = useState("");
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [sudoCommand, setSudoCommand] = useState<string | null>(null);
  const [activeWarning, setActiveWarning] = useState<CliUpdateActiveWarning | null>(null);
  const timerRef = useRef<number | undefined>(undefined);

  useEffect(() => {
    return () => {
      if (timerRef.current !== undefined) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const pollPtyUntilExit = (ptyId: string, toolchainId: string) => {
    let offset = 0;
    const step = async () => {
      try {
        const res = await apiFetch(
          `${BRIDGE_BASE_URL}/api/pty/poll/${encodeURIComponent(ptyId)}?offset=${offset}`
        );
        const data = await readJsonRecord(res);
        if (!data) {
          setUpdatingId(null);
          return;
        }
        const chunk = asString(data["data"]);
        if (chunk) {
          setLogs((prev) => `${prev}${chunk}`);
        }
        if (typeof data["offset"] === "number") {
          offset = data["offset"];
        }
        if (data["alive"] === false) {
          setStatusMessage(`${toolchainId} の更新コマンドが終了しました。再検出中...`);
          await onRescanToolchains?.();
          setUpdatingId(null);
          setStatusMessage(`${toolchainId} の更新と再検出が完了しました`);
          return;
        }
      } catch {
        setUpdatingId(null);
        setStatusMessage("更新ログの取得に失敗しました");
        return;
      }
      timerRef.current = window.setTimeout(() => {
        void step();
      }, 250);
    };
    void step();
  };

  const startUpdate = async (toolchainId: string, force = false) => {
    if (timerRef.current !== undefined) {
      window.clearTimeout(timerRef.current);
    }
    setActiveWarning(null);
    setSudoCommand(null);
    setLogs("");
    setStatusMessage(null);
    setUpdatingId(toolchainId);
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/toolchains/update`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ toolchainId, force }),
      });
      const data = await readJsonRecord(res);
      if (!data) {
        setUpdatingId(null);
        setStatusMessage("更新リクエストに失敗しました");
        return;
      }
      if (data["status"] === "warning") {
        setUpdatingId(null);
        setActiveWarning({
          toolchainId,
          count: typeof data["activeSessionCount"] === "number" ? data["activeSessionCount"] : 1,
          command: asString(data["command"]),
        });
        return;
      }
      if (data["status"] === "requires_sudo") {
        setUpdatingId(null);
        setSudoCommand(asString(data["command"]));
        setStatusMessage("管理者権限（sudo）が必要なため自動実行を停止しました");
        return;
      }
      if (data["status"] === "ok" && typeof data["ptyId"] === "string") {
        setStatusMessage(`実行中: ${asString(data["command"])}`);
        pollPtyUntilExit(data["ptyId"], toolchainId);
        return;
      }
      setUpdatingId(null);
      setStatusMessage(asString(data["error"]) || "更新を開始できませんでした");
    } catch {
      setUpdatingId(null);
      setStatusMessage("更新リクエストの送信に失敗しました");
    }
  };

  const dismiss = () => {
    setActiveWarning(null);
    setSudoCommand(null);
    setStatusMessage(null);
    setLogs("");
  };

  return {
    updatingId,
    logs,
    statusMessage,
    sudoCommand,
    activeWarning,
    startUpdate,
    dismiss,
  };
}

export const CliUpdateStatusPanel: React.FC<{ state: CliUpdateState }> = ({ state }) => {
  const { logs, statusMessage, sudoCommand, activeWarning, startUpdate, dismiss } = state;
  if (!logs && !statusMessage && !sudoCommand && !activeWarning) return null;

  return (
    <div
      className="settings-row"
      data-testid="cli-update-status-panel"
      style={{ flexDirection: "column", alignItems: "stretch", gap: 8 }}
    >
      {activeWarning && (
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
          <span className="settings-row-desc" style={{ color: "#fbbf24" }}>
            {activeWarning.toolchainId} を使用中のセッションが {activeWarning.count} 件実行中です。更新を続行しますか？
          </span>
          <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
            <button
              type="button"
              className="settings-action-outline-btn"
              style={{ outline: "none", whiteSpace: "nowrap" }}
              onClick={() => void startUpdate(activeWarning.toolchainId, true)}
            >
              続行して更新
            </button>
            <button
              type="button"
              className="settings-action-outline-btn"
              style={{ outline: "none", whiteSpace: "nowrap" }}
              onClick={dismiss}
            >
              キャンセル
            </button>
          </div>
        </div>
      )}
      {statusMessage && <div className="settings-row-desc">{statusMessage}</div>}
      {sudoCommand && (
        <div className="settings-row-desc">
          以下のコマンドをターミナルで手動実行してください: <code>{sudoCommand}</code>
        </div>
      )}
      {logs && (
        <pre
          data-testid="cli-update-pty-logs"
          style={{
            margin: 0,
            padding: "8px 10px",
            borderRadius: 6,
            background: "rgba(0, 0, 0, 0.35)",
            fontSize: 11,
            maxHeight: 160,
            overflow: "auto",
            whiteSpace: "pre-wrap",
          }}
        >
          {logs}
        </pre>
      )}
    </div>
  );
};
