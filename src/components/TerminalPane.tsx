import React, { useCallback, useEffect, useRef, useState } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import { apiFetch, subscribePtyStream } from "../lib/api";
import { takeTerminalInitialInput } from "../lib/terminalInitialInput";
import { IconClose, IconRefresh, IconStop, IconTerminal } from "./Icons";

interface TerminalPaneProps {
  cwd: string;
  branch?: string | undefined;
  sessionKey: string;
  visible?: boolean | undefined;
}

interface SingleTerminalSplitPaneProps {
  cwd: string;
  branch?: string | undefined;
  paneSessionKey: string;
  visible: boolean;
  canSplitMore: boolean;
  canClosePane: boolean;
  onSplitHorizontal: () => void;
  onSplitVertical: () => void;
  onClosePane: () => void;
}

const CHIASMA_XTERM_THEME = {
  background: "#0d0d10",
  foreground: "#e4e4e7",
  cursor: "#60a5fa",
  cursorAccent: "#0d0d10",
  selectionBackground: "rgba(96, 165, 250, 0.28)",
  black: "#27272a",
  red: "#f87171",
  green: "#4ade80",
  yellow: "#facc15",
  blue: "#60a5fa",
  magenta: "#c084fc",
  cyan: "#22d3ee",
  white: "#e4e4e7",
  brightBlack: "#71717a",
  brightRed: "#fca5a5",
  brightGreen: "#86efac",
  brightYellow: "#fde047",
  brightBlue: "#93c5fd",
  brightMagenta: "#d8b4fe",
  brightCyan: "#67e8f9",
  brightWhite: "#ffffff",
};

const IconSplitHorizontal: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <rect x="2" y="2.5" width="12" height="11" rx="1.8" />
    <path d="M8 2.5V13.5" />
  </svg>
);

const IconSplitVertical: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <rect x="2" y="2.5" width="12" height="11" rx="1.8" />
    <path d="M2 8H14" />
  </svg>
);

function isTerminalRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function parsePtyCreateResponse(raw: unknown, fallbackCwd: string): {
  ptyId?: string;
  cwd: string;
  error?: string;
} {
  const data = isTerminalRecord(raw) ? raw : null;
  if (data?.["status"] === "ok" && typeof data["ptyId"] === "string" && data["ptyId"]) {
    return {
      ptyId: data["ptyId"],
      cwd: typeof data["cwd"] === "string" && data["cwd"] ? data["cwd"] : fallbackCwd,
    };
  }
  return {
    cwd: fallbackCwd,
    error:
      typeof data?.["error"] === "string" && data["error"]
        ? data["error"]
        : "PTY セッションの起動に失敗しました",
  };
}

function parsePtyPollPayload(raw: unknown): {
  output?: string | undefined;
  nextOffset?: number | undefined;
  alive?: boolean | undefined;
  cwd?: string | undefined;
  pid?: number | undefined;
} | null {
  if (!isTerminalRecord(raw)) return null;
  return {
    output: typeof raw["output"] === "string" ? raw["output"] : undefined,
    nextOffset: typeof raw["nextOffset"] === "number" ? raw["nextOffset"] : undefined,
    alive: typeof raw["alive"] === "boolean" ? raw["alive"] : undefined,
    cwd: typeof raw["cwd"] === "string" ? raw["cwd"] : undefined,
    pid: typeof raw["pid"] === "number" ? raw["pid"] : undefined,
  };
}

const INITIAL_INPUT_DELAY_MS = 400;

const RESERVED_META_KEYS = new Set(["b", "j", "p", "k", ",", "n", "d"]);

function matchesModifierMask(
  ev: KeyboardEvent,
  mask: { meta?: boolean; ctrl?: boolean; alt?: boolean; shift?: boolean }
): boolean {
  return (
    ev.metaKey === Boolean(mask.meta) &&
    ev.ctrlKey === Boolean(mask.ctrl) &&
    ev.altKey === Boolean(mask.alt) &&
    ev.shiftKey === Boolean(mask.shift)
  );
}

function isReservedAppShortcut(ev: KeyboardEvent, key: string): boolean {
  if (matchesModifierMask(ev, { meta: true })) {
    return RESERVED_META_KEYS.has(key) || ev.key === ",";
  }
  if (matchesModifierMask(ev, { meta: true, shift: true })) return key === "m";
  if (ev.metaKey && ev.altKey && !ev.ctrlKey) return key === "s" || ev.code === "KeyS";
  if (matchesModifierMask(ev, { ctrl: true })) return ev.key === "`" || ev.code === "Backquote";
  return matchesModifierMask(ev, { ctrl: true, shift: true }) && key === "g";
}

function fitTerminalIfVisible(
  fit: FitAddon | null,
  term: Terminal | null,
  el: HTMLDivElement | null
): void {
  if (!fit || !term || !el || el.clientWidth <= 40 || el.clientHeight <= 40) return;
  try {
    fit.fit();
  } catch {
    // ignore fit while container hidden
  }
}

function handleTerminalCustomKeyEvent(ev: KeyboardEvent, term: Terminal): boolean {
  if (ev.type !== "keydown") return true;
  const key = ev.key.toLowerCase();
  if (ev.metaKey && !ev.ctrlKey && !ev.altKey && !ev.shiftKey) {
    if (key === "c" && term.hasSelection()) {
      const sel = term.getSelection();
      if (sel) {
        navigator.clipboard.writeText(sel).catch(() => {});
      }
      return false;
    }
    if (key === "v") {
      navigator.clipboard
        .readText()
        .then((txt) => {
          if (txt) term.paste(txt);
        })
        .catch(() => {});
      return false;
    }
  }
  return !isReservedAppShortcut(ev, key);
}

const SingleTerminalSplitPane = React.memo<SingleTerminalSplitPaneProps>(({
  cwd,
  branch,
  paneSessionKey,
  visible,
  canSplitMore,
  canClosePane,
  onSplitHorizontal,
  onSplitVertical,
  onClosePane,
}) => {
  const [ptyId, setPtyId] = useState<string>("");
  const [alive, setAlive] = useState<boolean>(false);
  const [activeCwd, setActiveCwd] = useState<string>(cwd);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [restartCounter, setRestartCounter] = useState<number>(0);

  const offsetRef = useRef<number>(0);
  const ptyIdRef = useRef<string>("");
  const pendingInputRef = useRef<string>("");
  const writingRef = useRef<boolean>(false);
  const batchTimerRef = useRef<number | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const resizeTimerRef = useRef<number | null>(null);

  const flushPendingInput = useCallback(async () => {
    if (writingRef.current) return;
    writingRef.current = true;
    try {
      while (pendingInputRef.current.length > 0 && ptyIdRef.current) {
        const targetPtyId = ptyIdRef.current;
        const chunk = pendingInputRef.current;
        pendingInputRef.current = "";
        try {
          await apiFetch("/api/pty/write", {
            method: "POST",
            body: JSON.stringify({ pty_id: targetPtyId, data: chunk }),
          });
        } catch {
          // ignore transient write failure
        }
      }
    } finally {
      writingRef.current = false;
    }
  }, []);

  const sendRaw = useCallback(
    (targetPtyId: string, data: string) => {
      if (!targetPtyId || !data) return;
      pendingInputRef.current += data;
      if (batchTimerRef.current !== null) return;
      batchTimerRef.current = window.setTimeout(() => {
        batchTimerRef.current = null;
        void flushPendingInput();
      }, 10);
    },
    [flushPendingInput]
  );

  const closePty = useCallback(async (idToClose: string) => {
    if (!idToClose) return;
    try {
      await apiFetch("/api/pty/close", {
        method: "POST",
        body: JSON.stringify({ pty_id: idToClose }),
      });
    } catch {
      // best effort cleanup
    }
  }, []);

  const sendInitialInput = useCallback(
    (targetPtyId: string) => {
      const input = takeTerminalInitialInput(paneSessionKey);
      if (!input) return;
      // シェルの起動処理が終わってから入力しないと、先行入力を捨てるシェル設定がある
      window.setTimeout(() => sendRaw(targetPtyId, `${input}\r`), INITIAL_INPUT_DELAY_MS);
    },
    [paneSessionKey, sendRaw]
  );

  const createPty = useCallback(async (lifecycle: { cancelled: boolean }) => {
    setErrorMsg(null);
    offsetRef.current = 0;
    try {
      const term = termRef.current;
      fitTerminalIfVisible(fitAddonRef.current, term, containerRef.current);
      const { cols, rows } = ptyCreateSize(term);
      const res = await apiFetch("/api/pty/create", {
        method: "POST",
        body: JSON.stringify({
          worktree_path: cwd || undefined,
          branch: branch || undefined,
          session_key: paneSessionKey,
          cols,
          rows,
        }),
      });
      const raw: unknown = await res.json();
      const parsed = parsePtyCreateResponse(raw, cwd);
      if (lifecycle.cancelled) {
        // Unmounted or re-keyed while the create request was in flight: nobody owns this PTY.
        if (parsed.ptyId) await closePty(parsed.ptyId);
      } else if (parsed.ptyId) {
        ptyIdRef.current = parsed.ptyId;
        setPtyId(parsed.ptyId);
        setActiveCwd(parsed.cwd);
        setAlive(true);
        sendInitialInput(parsed.ptyId);
      } else {
        setErrorMsg(parsed.error ?? "PTY セッションの起動に失敗しました");
        setAlive(false);
      }
    } catch (e) {
      setErrorMsg(e instanceof Error ? e.message : "PTY 接続エラー");
      setAlive(false);
    }
  }, [cwd, branch, paneSessionKey, closePty, sendInitialInput]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const term = new Terminal({
      theme: CHIASMA_XTERM_THEME,
      fontFamily: '"JetBrains Mono", "SF Mono", Menlo, Monaco, Consolas, monospace',
      fontSize: 12.5,
      lineHeight: 1.35,
      cursorBlink: true,
      scrollback: 10000,
      convertEol: false,
      allowProposedApi: false,
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(container);
    let webglAddon: WebglAddon | null = null;
    try {
      webglAddon = new WebglAddon();
      webglAddon.onContextLoss(() => {
        try {
          webglAddon?.dispose();
        } catch { /* ignore webgl dispose error */ }
        webglAddon = null;
      });
      term.loadAddon(webglAddon);
    } catch {
      // Headless or software contexts fall back to default renderer cleanly
      webglAddon = null;
    }
    if (container.clientWidth > 40 && container.clientHeight > 40) {
      try {
        fitAddon.fit();
      } catch {
        // ignore initial hidden fit
      }
    }

    term.attachCustomKeyEventHandler((ev: KeyboardEvent) =>
      handleTerminalCustomKeyEvent(ev, term)
    );

    const dataDisp = term.onData((data: string) => {
      const id = ptyIdRef.current;
      if (id) {
        sendRaw(id, data);
      }
    });

    termRef.current = term;
    fitAddonRef.current = fitAddon;

    const sendResize = () => {
      if (container.clientWidth <= 40 || container.clientHeight <= 40) {
        return;
      }
      try {
        fitAddon.fit();
      } catch {
        return;
      }
      const id = ptyIdRef.current;
      if (!id || term.cols < 20 || term.rows < 5) return;
      apiFetch("/api/pty/resize", {
        method: "POST",
        body: JSON.stringify({
          pty_id: id,
          cols: term.cols,
          rows: term.rows,
        }),
      }).catch(() => {});
    };

    const observer = new ResizeObserver(() => {
      if (resizeTimerRef.current) window.clearTimeout(resizeTimerRef.current);
      resizeTimerRef.current = window.setTimeout(sendResize, 90);
    });
    observer.observe(container);

    return () => {
      observer.disconnect();
      if (resizeTimerRef.current) {
        window.clearTimeout(resizeTimerRef.current);
        resizeTimerRef.current = null;
      }
      if (batchTimerRef.current !== null) {
        window.clearTimeout(batchTimerRef.current);
        batchTimerRef.current = null;
      }
      dataDisp.dispose();
      try {
        webglAddon?.dispose();
      } catch { /* ignore webgl dispose error */ }
      term.dispose();
      if (termRef.current === term) termRef.current = null;
      if (fitAddonRef.current === fitAddon) fitAddonRef.current = null;
    };
  }, [sendRaw]);

  useEffect(() => {
    const lifecycle = { cancelled: false };
    void (async () => {
      const prev = ptyIdRef.current;
      if (prev) {
        ptyIdRef.current = "";
        setPtyId("");
        await closePty(prev);
      }
      if (!lifecycle.cancelled) {
        termRef.current?.reset();
        await createPty(lifecycle);
      }
    })();
    return () => {
      lifecycle.cancelled = true;
      const current = ptyIdRef.current;
      if (current) {
        ptyIdRef.current = "";
        void closePty(current);
      }
    };
  }, [paneSessionKey, restartCounter, createPty, closePty]);

  useEffect(() => {
    if (!visible) return;
    const rafId = window.requestAnimationFrame(() => {
      const el = containerRef.current;
      const fit = fitAddonRef.current;
      const term = termRef.current;
      if (!el || !fit || !term || el.clientWidth <= 40 || el.clientHeight <= 40) {
        return;
      }
      try {
        fit.fit();
        const id = ptyIdRef.current;
        if (id && term.cols >= 20 && term.rows >= 5) {
          apiFetch("/api/pty/resize", {
            method: "POST",
            body: JSON.stringify({ pty_id: id, cols: term.cols, rows: term.rows }),
          }).catch(() => {});
        }
      } catch {
        // ignore fit error
      }
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [visible]);

  useEffect(() => {
    if (!ptyId) return;
    const el = containerRef.current;
    const fit = fitAddonRef.current;
    const term = termRef.current;
    if (el && fit && term && el.clientWidth > 40 && el.clientHeight > 40) {
      try {
        fit.fit();
        apiFetch("/api/pty/resize", {
          method: "POST",
          body: JSON.stringify({ pty_id: ptyId, cols: term.cols, rows: term.rows }),
        }).catch(() => {});
      } catch {
        // ignore
      }
    }
  }, [ptyId]);

  useEffect(() => {
    if (!ptyId) return;
    let active = true;
    let pollTimer: number | null = null;
    let pollInFlight = false;
    let unsubscribeSse: (() => void) | null = null;

    const stopPolling = () => {
      if (pollTimer !== null) {
        window.clearInterval(pollTimer);
        pollTimer = null;
      }
    };

    const applyPayload = (data: {
      output?: string | undefined;
      nextOffset?: number | undefined;
      alive?: boolean | undefined;
      cwd?: string | undefined;
      pid?: number | undefined;
    }) => {
      if (!active) return;
      if (typeof data.nextOffset === "number" && data.nextOffset > offsetRef.current) {
        offsetRef.current = data.nextOffset;
      }
      if (typeof data.output === "string" && data.output.length > 0) {
        termRef.current?.write(data.output);
      }
      if (typeof data.alive === "boolean") {
        setAlive(data.alive);
        if (!data.alive) {
          stopPolling();
        }
      }
      if (data.cwd) {
        setActiveCwd(data.cwd);
      }
    };

    const startPolling = () => {
      if (!active || pollTimer !== null) return;
      const pollOnce = async () => {
        if (!active || !ptyIdRef.current || pollInFlight) return;
        pollInFlight = true;
        try {
          const res = await apiFetch(
            `/api/pty/poll/${encodeURIComponent(ptyId)}?offset=${offsetRef.current}`
          );
          if (!res.ok) return;
          const raw: unknown = await res.json();
          const payload = parsePtyPollPayload(raw);
          if (payload) applyPayload(payload);
        } catch {
          // transient poll error
        } finally {
          pollInFlight = false;
        }
      };
      void pollOnce();
      pollTimer = window.setInterval(() => {
        void pollOnce();
      }, 120);
    };

    unsubscribeSse = subscribePtyStream(ptyId, offsetRef.current, {
      onOutput: applyPayload,
      onExit: () => {
        if (active) setAlive(false);
        stopPolling();
      },
      onFallbackError: () => {
        startPolling();
      },
    });

    return () => {
      active = false;
      unsubscribeSse();
      stopPolling();
    };
  }, [ptyId]);

  return (
    <div className="chiasma-pty-pane">
      <div
        className="chiasma-pty-header"
        style={{ padding: "5px 10px", minHeight: 34, gap: 8 }}
      >
        <div
          className="chiasma-pty-meta"
          style={{ flex: 1, minWidth: 0, overflow: "hidden", gap: 6 }}
        >
          <span style={{ display: "inline-flex", flexShrink: 0 }}>
            <IconTerminal />
          </span>
          <span className={`chiasma-pty-dot ${alive ? "alive" : "dead"}`} />
          <span
            className="chiasma-pty-cwd"
            title={activeCwd}
            style={{ minWidth: 0 }}
          >
            {activeCwd.split("/").slice(-2).join("/") || "."}
          </span>
          {branch && (
            <span
              className="chiasma-pty-branch"
              title={branch}
              style={{
                maxWidth: 120,
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
                fontSize: 10.5,
                lineHeight: "16px",
                padding: "1px 6px",
                borderRadius: 4,
                background: "rgba(255, 255, 255, 0.06)",
                border: "1px solid rgba(255, 255, 255, 0.08)",
                color: "#a1a1aa",
                flexShrink: 1,
              }}
            >
              {branch}
            </span>
          )}
        </div>
        <div
          className="chiasma-pty-actions"
          style={{ flexShrink: 0, gap: 4 }}
        >
          {canSplitMore && (
            <>
              <button
                type="button"
                className="btn-secondary-sm"
                onClick={onSplitHorizontal}
                title="左右に分割"
                aria-label="左右に分割"
                style={{ outline: "none", padding: "3px 6px" }}
              >
                <IconSplitHorizontal />
              </button>
              <button
                type="button"
                className="btn-secondary-sm"
                onClick={onSplitVertical}
                title="上下に分割"
                aria-label="上下に分割"
                style={{ outline: "none", padding: "3px 6px" }}
              >
                <IconSplitVertical />
              </button>
            </>
          )}
          <button
            type="button"
            className="btn-secondary-sm"
            onClick={() => {
              if (ptyIdRef.current) {
                sendRaw(ptyIdRef.current, "\x03");
                termRef.current?.focus();
              }
            }}
            disabled={!alive}
            title="割り込み (Ctrl+C)"
            style={{
              outline: "none",
              padding: "3px 7px",
              fontSize: 11,
              whiteSpace: "nowrap",
            }}
          >
            <IconStop /> Ctrl+C
          </button>
          <button
            type="button"
            className="btn-secondary-sm"
            onClick={() => {
              termRef.current?.clear();
              termRef.current?.focus();
            }}
            style={{
              outline: "none",
              padding: "3px 7px",
              fontSize: 11,
              whiteSpace: "nowrap",
            }}
          >
            クリア
          </button>
          <button
            type="button"
            className="btn-secondary-sm"
            onClick={() => setRestartCounter((c) => c + 1)}
            title="PTY を再起動"
            style={{
              outline: "none",
              padding: "3px 7px",
              fontSize: 11,
              whiteSpace: "nowrap",
            }}
          >
            <IconRefresh /> 再起動
          </button>
          {canClosePane && (
            <button
              type="button"
              className="btn-secondary-sm"
              onClick={onClosePane}
              title="分割ペインを閉じる"
              aria-label="分割ペインを閉じる"
              style={{ outline: "none", padding: "3px 6px" }}
            >
              <IconClose />
            </button>
          )}
        </div>
      </div>

      {errorMsg && (
        <div className="chiasma-pty-error">
          <span>{errorMsg}</span>
        </div>
      )}

      <div
        ref={containerRef}
        className="chiasma-xterm-container"
        onClick={() => termRef.current?.focus()}
      />
    </div>
  );
});

function ptyCreateSize(term: { cols: number; rows: number } | null | undefined): { cols: number; rows: number } {
  return {
    cols: term && term.cols >= 20 ? term.cols : 100,
    rows: term && term.rows >= 5 ? term.rows : 28,
  };
}

export const TerminalPane = React.memo<TerminalPaneProps>(({
  cwd,
  branch,
  sessionKey,
  visible = true,
}) => {
  const [panes, setPanes] = useState<Array<{ id: string }>>(() => [{ id: sessionKey }]);
  const [splitAxis, setSplitAxis] = useState<"row" | "column">("row");
  const nextSplitSeqRef = useRef<number>(1);

  useEffect(() => {
    setPanes([{ id: sessionKey }]);
    nextSplitSeqRef.current = 1;
  }, [sessionKey]);

  const handleSplit = useCallback(
    (axis: "row" | "column") => {
      setSplitAxis(axis);
      setPanes((prev) => {
        if (prev.length >= 4) return prev;
        const idx = nextSplitSeqRef.current++;
        return [...prev, { id: `${sessionKey}-split-${idx}` }];
      });
    },
    [sessionKey]
  );

  const handleSplitHorizontal = useCallback(() => handleSplit("row"), [handleSplit]);
  const handleSplitVertical = useCallback(() => handleSplit("column"), [handleSplit]);
  const handleClosePane = useCallback((targetId: string) => {
    setPanes((prev) => (prev.length > 1 ? prev.filter((p) => p.id !== targetId) : prev));
  }, []);

  return (
    <div className={`chiasma-pty-split-grid axis-${splitAxis}`}>
      {panes.map((pane) => (
        <SingleTerminalSplitPane
          key={pane.id}
          cwd={cwd}
          branch={branch}
          paneSessionKey={pane.id}
          visible={visible}
          canSplitMore={panes.length < 4}
          canClosePane={panes.length > 1}
          onSplitHorizontal={handleSplitHorizontal}
          onSplitVertical={handleSplitVertical}
          onClosePane={() => handleClosePane(pane.id)}
        />
      ))}
    </div>
  );
});
