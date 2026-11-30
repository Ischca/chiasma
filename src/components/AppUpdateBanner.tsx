import { useEffect, useRef, useState } from "react";
import { IconRefresh } from "./Icons";

type UpdateStatus = {
  state: "current" | "ready" | "busy" | "unavailable" | "restarting";
  version?: string | undefined;
};

type UpdateBridge = {
  postMessage(request: { action: "check" | "restart"; draft?: object | undefined }): Promise<UpdateStatus>;
};

function isUpdateBridge(value: unknown): value is UpdateBridge {
  return (
    typeof value === "object" &&
    value !== null &&
    "postMessage" in value &&
    typeof value.postMessage === "function"
  );
}

function getUpdateBridge(): UpdateBridge | undefined {
  if (!("webkit" in window)) return undefined;
  const webkit: unknown = window.webkit;
  if (typeof webkit !== "object" || webkit === null || !("messageHandlers" in webkit)) {
    return undefined;
  }
  const handlers: unknown = webkit.messageHandlers;
  if (typeof handlers !== "object" || handlers === null || !("chiasmaUpdate" in handlers)) {
    return undefined;
  }
  return isUpdateBridge(handlers.chiasmaUpdate) ? handlers.chiasmaUpdate : undefined;
}

const bridge = getUpdateBridge();

export function AppUpdateBanner({ prepareRestart }: { prepareRestart: () => Promise<object> }) {
  const [status, setStatus] = useState<UpdateStatus>({ state: "current" });
  const [restarting, setRestarting] = useState(false);
  const [error, setError] = useState("");
  const restartPending = useRef(false);

  useEffect(() => {
    if (!bridge) return;
    const lifecycle = { disposed: false };
    let checking = false;
    const isEffectInactive = () => lifecycle.disposed || restartPending.current;
    const check = async () => {
      if (document.hidden || checking || restartPending.current) return;
      checking = true;
      try {
        const result = await bridge.postMessage({ action: "check" });
        if (!isEffectInactive()) setStatus(result);
      } catch {
        if (!isEffectInactive()) {
          setStatus((prev) => prev.state === "current" ? prev : { ...prev, state: "unavailable" });
        }
      } finally {
        checking = false;
      }
    };
    const triggerCheck = () => {
      void check();
    };
    triggerCheck();
    const timer = window.setInterval(triggerCheck, 5000);
    document.addEventListener("visibilitychange", triggerCheck);
    return () => {
      lifecycle.disposed = true;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", triggerCheck);
    };
  }, []);

  if (!bridge || status.state === "current") return null;
  const restart = async () => {
    if (restartPending.current || status.state !== "ready") return;
    restartPending.current = true;
    setRestarting(true);
    setError("");
    try {
      const draft = await prepareRestart();
      const result = await bridge.postMessage({ action: "restart", draft });
      if (result.state === "restarting") return;
      setStatus(result);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "再起動できませんでした。もう一度お試しください。");
    }
    restartPending.current = false;
    setRestarting(false);
  };
  const message = status.state === "busy" ? "タスクが完了すると更新版に再起動できます" :
    status.state === "unavailable" ? "更新があります。実行状態を確認しています" :
    error || (status.version ? `Chiasma ${status.version} に更新できます` : "更新版を使うには再起動してください");
  return (
    <div className="app-update-banner">
      <IconRefresh />
      <span role="status">{message}</span>
      <button type="button" className="btn-secondary-sm" onClick={restart}
        disabled={restarting || status.state !== "ready"}>
        {restarting ? "再起動中…" : "再起動"}
      </button>
    </div>
  );
}
