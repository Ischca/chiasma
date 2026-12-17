import React, { useCallback, useEffect, useState } from "react";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import type { SettingsTabId } from "../types/kanban";

export interface RemoteStatusState {
  mode?: string | undefined;
  webUiRemoteBlocked?: boolean | undefined;
  activeNow: boolean;
  configuredForNextLaunch: boolean;
  bindHost: string;
  port: number;
  tailscaleIp: string | null;
  lanIps: string[];
  endpoints?: string[] | undefined;
  pairingUris: string[];
}

function isRemoteRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

export function parseRemoteStatus(raw: unknown): RemoteStatusState | null {
  if (!isRemoteRecord(raw) || raw["status"] !== "ok") return null;
  return {
    mode: typeof raw["mode"] === "string" ? raw["mode"] : undefined,
    webUiRemoteBlocked:
      typeof raw["webUiRemoteBlocked"] === "boolean" ? raw["webUiRemoteBlocked"] : undefined,
    activeNow: Boolean(raw["activeNow"]),
    configuredForNextLaunch: Boolean(raw["configuredForNextLaunch"]),
    bindHost: typeof raw["bindHost"] === "string" ? raw["bindHost"] : "",
    port: typeof raw["port"] === "number" ? raw["port"] : 0,
    tailscaleIp: typeof raw["tailscaleIp"] === "string" ? raw["tailscaleIp"] : null,
    lanIps: Array.isArray(raw["lanIps"])
      ? raw["lanIps"].filter((v): v is string => typeof v === "string")
      : [],
    endpoints: Array.isArray(raw["endpoints"])
      ? raw["endpoints"].filter((v): v is string => typeof v === "string")
      : undefined,
    pairingUris: Array.isArray(raw["pairingUris"])
      ? raw["pairingUris"].filter((v): v is string => typeof v === "string")
      : [],
  };
}

/**
 * Masks the `token` query parameter (or entire query string) in a pairing URI
 * so secret tokens never appear in the DOM when hidden.
 */
export function maskPairingUri(uri: string): string {
  const tokenMatch = /^([^?]+\?[^#]*?\btoken=)([^&#]+)(.*)$/i.exec(uri);
  if (tokenMatch) {
    return `${tokenMatch[1]}••••••••${tokenMatch[3]}`;
  }
  const qIdx = uri.indexOf("?");
  if (qIdx !== -1) {
    return `${uri.slice(0, qIdx + 1)}••••••••`;
  }
  return "••••••••";
}

function getRemoteScopeTag(status: RemoteStatusState | null): string {
  if (!status) return "状態確認中";
  if (status.activeNow && status.configuredForNextLaunch) {
    return "API 専用待受中 (0.0.0.0)";
  }
  if (status.activeNow && !status.configuredForNextLaunch) {
    return "待受中 (次回オフ)";
  }
  if (!status.activeNow && status.configuredForNextLaunch) {
    return "ローカル限定 (次回オン)";
  }
  return "ローカル限定 (127.0.0.1)";
}

function getCurrentListeningLabel(status: RemoteStatusState): string {
  const portLabel = status.port > 0 ? `:${status.port}` : "";
  return status.activeNow
    ? `API 専用待受中 (0.0.0.0${portLabel})`
    : `ローカル限定 (127.0.0.1${portLabel})`;
}

function getNextLaunchLabel(status: RemoteStatusState): string {
  if (status.configuredForNextLaunch && !status.activeNow) {
    return "有効（再起動後に待受開始）";
  }
  if (!status.configuredForNextLaunch && status.activeNow) {
    return "無効（再起動でローカル限定に停止）";
  }
  return status.configuredForNextLaunch ? "有効" : "無効（外部公開なし）";
}

function RemoteStatusMeta({ status }: { status: RemoteStatusState }) {
  return (
    <div className="remote-status-meta" data-testid="remote-status-meta">
      <div className="remote-status-meta-row">
        <span className="remote-status-meta-key">現在の待受状態</span>
        <span className="remote-status-meta-val" data-testid="remote-current-state">
          {getCurrentListeningLabel(status)}
        </span>
      </div>
      <div className="remote-status-meta-row">
        <span className="remote-status-meta-key">次回起動時の設定</span>
        <span className="remote-status-meta-val" data-testid="remote-next-launch-state">
          {getNextLaunchLabel(status)}
        </span>
      </div>
    </div>
  );
}

function RemotePairingList(props: {
  pairingUris: readonly string[];
  revealedIndices: Readonly<Record<number, boolean>>;
  onToggleReveal: (idx: number) => void;
  onCopy: (uri: string) => void;
}) {
  const { pairingUris, revealedIndices, onToggleReveal, onCopy } = props;
  if (pairingUris.length === 0) return null;

  return (
    <div
      style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 4 }}
      data-testid="remote-pairing-list"
    >
      {pairingUris.map((uri, idx) => {
        const isRevealed = Boolean(revealedIndices[idx]);
        const displayValue = isRevealed ? uri : maskPairingUri(uri);
        return (
          <div key={`pairing-uri-${idx}`} className="remote-pairing-row">
            <code
              className="remote-pairing-code"
              data-testid={`remote-pairing-value-${idx}`}
              data-revealed={isRevealed ? "true" : "false"}
            >
              {displayValue}
            </code>
            <div className="remote-pairing-actions">
              <button
                type="button"
                className="btn-secondary-sm"
                data-testid={`remote-pairing-reveal-${idx}`}
                aria-pressed={isRevealed}
                aria-label={
                  isRevealed
                    ? `ペアリング URI ${idx + 1} を隠す`
                    : `ペアリング URI ${idx + 1} を表示`
                }
                style={{ outline: "none", fontSize: 11, padding: "2px 8px" }}
                onClick={() => onToggleReveal(idx)}
              >
                {isRevealed ? "隠す" : "表示"}
              </button>
              <button
                type="button"
                className="btn-secondary-sm"
                data-testid={`remote-pairing-copy-${idx}`}
                aria-label={`ペアリング URI ${idx + 1} をコピー`}
                style={{ outline: "none", fontSize: 11, padding: "2px 8px" }}
                onClick={() => onCopy(uri)}
              >
                コピー
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}

function RemoteStatusDetails(props: {
  remoteStatus: RemoteStatusState;
  revealedIndices: Readonly<Record<number, boolean>>;
  onToggleReveal: (idx: number) => void;
  onCopy: (uri: string) => void;
}) {
  const { remoteStatus, revealedIndices, onToggleReveal, onCopy } = props;
  const isConfiguredEnabled = remoteStatus.configuredForNextLaunch;
  const portLabel = remoteStatus.port > 0 ? `:${remoteStatus.port}` : "";

  return (
    <>
      <RemoteStatusMeta status={remoteStatus} />
      {!isConfiguredEnabled ? (
        <div className="settings-row-desc" data-testid="remote-uris-hidden-notice">
          {remoteStatus.activeNow
            ? "リモート API 接続は無効化されました。ペアリング URI は非表示です。現在の待受 (0.0.0.0) を停止するにはアプリを再起動してください。"
            : "リモート API 接続がオフ（公開範囲: ローカル限定 127.0.0.1）のため、ペアリング URI とコピー操作は非表示です。"}
        </div>
      ) : (
        <>
          <div className="settings-row-desc" data-testid="remote-exposure-notice">
            公開範囲: {remoteStatus.activeNow ? "現在" : "次回起動時から"} Tailscale / LAN (0.0.0.0
            {portLabel})。無効化するには上のスイッチをオフにしてアプリを再起動してください。
          </div>
          <RemotePairingList
            pairingUris={remoteStatus.pairingUris}
            revealedIndices={revealedIndices}
            onToggleReveal={onToggleReveal}
            onCopy={onCopy}
          />
        </>
      )}
    </>
  );
}

export interface SettingsRemoteAccessSectionProps {
  settingsTab: SettingsTabId;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
}

export const SettingsRemoteAccessSection: React.FC<SettingsRemoteAccessSectionProps> = ({
  settingsTab,
  setToastMessage,
}) => {
  const [remoteStatus, setRemoteStatus] = useState<RemoteStatusState | null>(null);
  const [remoteBusy, setRemoteBusy] = useState(false);
  const [revealedIndices, setRevealedIndices] = useState<Record<number, boolean>>({});

  const fetchRemoteStatus = useCallback(async () => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/remote/status`);
      if (!res.ok) return;
      const parsed = parseRemoteStatus(await res.json());
      if (parsed) {
        setRemoteStatus(parsed);
        if (!parsed.configuredForNextLaunch) setRevealedIndices({});
      }
    } catch {
      // ignore transient status failure
    }
  }, []);

  useEffect(() => {
    if (settingsTab === "general") {
      void fetchRemoteStatus();
    } else {
      setRevealedIndices({});
    }
  }, [settingsTab, fetchRemoteStatus]);

  const handleToggleRemoteAccess = async () => {
    if (remoteBusy || !remoteStatus) return;
    setRemoteBusy(true);
    try {
      const next = !remoteStatus.configuredForNextLaunch;
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/remote/config`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ remoteAccessEnabled: next }),
      });
      const parsed = parseRemoteStatus(await res.json());
      if (parsed) {
        setRemoteStatus(parsed);
        if (!parsed.configuredForNextLaunch) setRevealedIndices({});
        setToastMessage(
          next
            ? "専用アプリ向けリモート API を有効化しました（次回起動時から 0.0.0.0 で待受）"
            : "専用アプリ向けリモート API を無効化しました（次回起動時からローカル限定）"
        );
      }
    } catch {
      setToastMessage("リモート設定の更新に失敗しました");
    } finally {
      setRemoteBusy(false);
    }
  };

  const handleCopyPairingUri = async (uri: string) => {
    try {
      await navigator.clipboard.writeText(uri);
      setToastMessage("専用アプリ用ペアリング URI をコピーしました");
    } catch {
      setToastMessage("クリップボードへのコピーに失敗しました");
    }
  };

  const isConfiguredEnabled = Boolean(remoteStatus?.configuredForNextLaunch);

  return (
    <div className="settings-section-card" data-testid="remote-access-section">
      <div className="settings-section-heading">
        <span>専用モバイルアプリ連携 (Tailscale / LAN API)</span>
        <span className="settings-scope-tag" data-testid="remote-scope-tag">
          {getRemoteScopeTag(remoteStatus)}
        </span>
      </div>
      <div className="settings-row">
        <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
          <div className="settings-row-label">専用アプリからのリモート API 接続を許可</div>
          <div className="settings-row-desc">
            有効にすると次回起動時から専用モバイルアプリ向けの API のみ待受します（Web
            ブラウザでのリモート閲覧・Cookie 認証は遮断されます）。
          </div>
        </div>
        <button
          type="button"
          role="switch"
          data-testid="remote-access-toggle"
          aria-label="専用アプリからのリモート API 接続を許可"
          aria-checked={isConfiguredEnabled}
          disabled={remoteBusy || !remoteStatus}
          className={`settings-toggle-switch ${isConfiguredEnabled ? "on" : ""}`}
          style={{ outline: "none" }}
          onClick={() => void handleToggleRemoteAccess()}
        >
          <span className="settings-toggle-knob" />
        </button>
      </div>

      {remoteStatus && (
        <RemoteStatusDetails
          remoteStatus={remoteStatus}
          revealedIndices={revealedIndices}
          onToggleReveal={(idx) =>
            setRevealedIndices((prev) => ({ ...prev, [idx]: !prev[idx] }))
          }
          onCopy={(uri) => void handleCopyPairingUri(uri)}
        />
      )}
    </div>
  );
};
