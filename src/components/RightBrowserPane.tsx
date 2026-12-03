import React from "react";
import { apiFetch, BRIDGE_BASE_URL, withAuthUrl } from "../lib/api";
import { isImeComposingEvent } from "../lib/ime";
import { isHttpUrl } from "../lib/linkRouting";
import type {
  BrowserHistoryEntry,
  PastedImageAttachment,
  RightDockTab,
  SettingsTabId,
} from "../types/kanban";
import {
  IconArrowLeft,
  IconArrowRight,
  IconChevronRight,
  IconClose,
  IconCornerDownLeft,
  IconCrosshair,
  IconExternalIde,
  IconGlobe,
  IconKey,
  IconMinus,
  IconMoreHorizontal,
  IconPlus,
  IconRefresh,
  IconSearch,
} from "./Icons";

export interface BrowserProfileSummary {
  isolatedProfilePath: string;
  extensionsDir: string;
  cdpEndpoint: string;
  chromePid: number;
  hostIsolated: boolean;
  isolationFlags: string[];
  onePassword: {
    appInstalled: boolean;
    cliInstalled: boolean;
    cliPath: string;
    version: string;
    universalShortcut: string;
  };
  cookies: Array<{
    name: string;
    domain: string;
    path: string;
    secure: boolean;
    httpOnly: boolean;
  }>;
  savedCredentials: Array<{
    id: string;
    origin: string;
    username: string;
    updatedAt: string;
  }>;
  extensions: Array<{
    id: string;
    name: string;
    version: string;
    description: string;
    path: string;
    enabled: boolean;
    source: string;
  }>;
}

export interface RightBrowserNavbarProps {
  activeRightTab: RightDockTab | undefined;
  currentBrowserUrl: string;
  canBrowserGoBack: boolean;
  canBrowserGoForward: boolean;
  handleBrowserHistoryStep: (delta: -1 | 1) => void;
  browserLiveIframeRef: React.MutableRefObject<HTMLIFrameElement | null>;
  postToNativeMultiwebview: (payload: Record<string, unknown>, targetTabId?: string) => void;
  setBrowserReloadTick: React.Dispatch<React.SetStateAction<number>>;
  sendBrowserCdpAction: (
    payload: Record<string, unknown>,
    opts?: { tabId?: string; skipHistoryPush?: boolean }
  ) => Promise<void>;
  setAttachedContextItems: React.Dispatch<React.SetStateAction<string[]>>;
  setPastedImages: React.Dispatch<React.SetStateAction<PastedImageAttachment[]>>;
  setToastMessage: React.Dispatch<React.SetStateAction<string | null>>;
  setSettingsTab: React.Dispatch<React.SetStateAction<SettingsTabId>>;
  rightNavInput: string;
  setRightNavInput: React.Dispatch<React.SetStateAction<string>>;
  rightUrlFocused: boolean;
  setRightUrlFocused: React.Dispatch<React.SetStateAction<boolean>>;
  displayedOmniboxValue: string;
  handleBrowserNavigate: (
    rawUrl: string,
    opts?: { tabId?: string; skipHistoryPush?: boolean; titleHint?: string }
  ) => void | Promise<void>;
  openInDefaultBrowser: (url: string) => void;
  browserHistoryItems: BrowserHistoryEntry[];
  setBrowserHistoryItems: React.Dispatch<React.SetStateAction<BrowserHistoryEntry[]>>;
  extractSearchQueryFromUrl: (rawUrl: string) => string | null;
  extractBrowserDomain: (rawUrl: string) => string;
  browserProfileInfo: BrowserProfileSummary;
  handleAutofillCredential: (id?: string, username?: string) => Promise<void>;
  browserZoom: number;
  setBrowserZoom: React.Dispatch<React.SetStateAction<number>>;
  browserDeviceToolbar: boolean;
  setBrowserDeviceToolbar: React.Dispatch<React.SetStateAction<boolean>>;
  setBrowserFindOpen: React.Dispatch<React.SetStateAction<boolean>>;
  rightMoreMenuOpen: boolean;
  setRightMoreMenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  openOrActivateRightTab: (
    kind: RightDockTab["kind"],
    opts?: { title?: string; url?: string; filePath?: string; forceNew?: boolean }
  ) => void;
  setBrowserExtensionsSubview: React.Dispatch<React.SetStateAction<boolean>>;
  setIsSettingsOpen: React.Dispatch<React.SetStateAction<boolean>>;
  refreshBrowserProfileInfo: () => Promise<void>;
  handleClearIsolatedCookies: (domain?: string) => Promise<void>;
  handleSyncAllWorktreesAndPrs: () => void;
}

async function fetchBrowserScreenshotDataUrl(): Promise<string | null> {
  const res = await apiFetch(`${BRIDGE_BASE_URL}/api/browser/state`);
  if (!res.ok) return null;
  const raw: unknown = await res.json().catch(() => null);
  if (
    typeof raw === "object" &&
    raw !== null &&
    "screenshotDataUrl" in raw &&
    typeof raw.screenshotDataUrl === "string" &&
    raw.screenshotDataUrl.startsWith("data:image/")
  ) {
    return raw.screenshotDataUrl;
  }
  return null;
}

export const RightBrowserNavbar = React.memo<RightBrowserNavbarProps>((props) => {
  const {
    activeRightTab,
    currentBrowserUrl,
    canBrowserGoBack,
    canBrowserGoForward,
    handleBrowserHistoryStep,
    browserLiveIframeRef,
    postToNativeMultiwebview,
    setBrowserReloadTick,
    sendBrowserCdpAction,
    rightNavInput,
    setRightNavInput,
    rightUrlFocused,
    setRightUrlFocused,
    displayedOmniboxValue,
    handleBrowserNavigate,
    openInDefaultBrowser,
    browserHistoryItems,
    setBrowserHistoryItems,
    extractSearchQueryFromUrl,
    extractBrowserDomain,
    browserProfileInfo,
    handleAutofillCredential,
    browserZoom,
    setBrowserZoom,
    browserDeviceToolbar,
    setBrowserDeviceToolbar,
    setBrowserFindOpen,
    rightMoreMenuOpen,
    setRightMoreMenuOpen,
    openOrActivateRightTab,
    setBrowserExtensionsSubview,
    setIsSettingsOpen,
    refreshBrowserProfileInfo,
    handleClearIsolatedCookies,
    handleSyncAllWorktreesAndPrs,
    setAttachedContextItems,
    setPastedImages,
    setToastMessage,
    setSettingsTab,
  } = props;

  const canOpenExternal = isHttpUrl(currentBrowserUrl);

  return (
              <div className="codex-right-navbar">
                <div className="codex-right-nav-arrows">
                  <button
                    type="button"
                    className="codex-right-nav-btn"
                    title="戻る"
                    disabled={!canBrowserGoBack}
                    onClick={() => handleBrowserHistoryStep(-1)}
                  >
                    <IconArrowLeft />
                  </button>
                  <button
                    type="button"
                    className="codex-right-nav-btn"
                    title="進む"
                    disabled={!canBrowserGoForward}
                    onClick={() => handleBrowserHistoryStep(1)}
                  >
                    <IconArrowRight />
                  </button>
                  <button
                    type="button"
                    className="codex-right-nav-btn"
                    title="このページを再読み込み"
                    onClick={() => {
                      if (activeRightTab?.kind === "browser") {
                        setBrowserReloadTick((t) => t + 1);
                        void handleBrowserNavigate(currentBrowserUrl, {
                          tabId: activeRightTab.id,
                          skipHistoryPush: true,
                        });
                      } else {
                        handleSyncAllWorktreesAndPrs();
                      }
                    }}
                  >
                    <IconRefresh />
                  </button>
                  {activeRightTab?.kind === "browser" && (
                    <button
                      type="button"
                      className="codex-right-nav-btn codex-browser-inspect-btn"
                      title="ページ要素を検査してスクリーンショットをチャットへ添付"
                      onClick={async () => {
                        const ctxLabel = `browser:${currentBrowserUrl}`;
                        setAttachedContextItems((prev) =>
                          prev.includes(ctxLabel) ? prev : [...prev, ctxLabel]
                        );
                        try {
                          const screenshotDataUrl = await fetchBrowserScreenshotDataUrl();
                          if (screenshotDataUrl) {
                            const domain = extractBrowserDomain(currentBrowserUrl);
                            setPastedImages((prev) => [
                              ...prev.slice(0, 3),
                              {
                                id: `shot-${Date.now()}`,
                                name: `${domain}-inspect.png`,
                                dataUrl: screenshotDataUrl,
                              },
                            ]);
                          }
                        } catch {
                          // fallback to context tag only
                        }
                        setToastMessage(
                          `✓ ブラウザページ (${extractBrowserDomain(
                            currentBrowserUrl
                          )}) を検査・添付しました`
                        );
                      }}
                    >
                      <svg
                        width="13"
                        height="13"
                        viewBox="0 0 16 16"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="1.5"
                      >
                        <rect
                          x="2"
                          y="2"
                          width="12"
                          height="12"
                          rx="2.5"
                          strokeDasharray="2.5 2"
                        />
                        <path d="M8 5v6M5 8h6" strokeLinecap="round" />
                      </svg>
                    </button>
                  )}
                </div>

                <div className="codex-right-url-pill-wrap">
                  <form
                    className={`codex-right-url-pill ${
                      rightUrlFocused ? "focused" : ""
                    }`}
                    style={{ position: "relative", zIndex: 225 }}
                    onSubmit={(e) => {
                      e.preventDefault();
                      const q = rightNavInput.trim();
                      if (!q) return;
                      void handleBrowserNavigate(
                        q,
                        activeRightTab ? { tabId: activeRightTab.id } : undefined
                      );
                    }}
                  >
                    <input
                      type="text"
                      className="codex-right-url-input"
                      placeholder="検索または URL を入力"
                      value={displayedOmniboxValue}
                      onFocus={(e) => {
                        if (!rightUrlFocused) {
                          const initialVal =
                            activeRightTab?.kind === "browser"
                              ? extractSearchQueryFromUrl(currentBrowserUrl) ||
                                currentBrowserUrl
                              : rightNavInput;
                          setRightNavInput(initialVal);
                          const inputEl = e.currentTarget;
                          requestAnimationFrame(() => {
                            try {
                              inputEl.select();
                            } catch { /* ignore select failure */ }
                          });
                        }
                        setRightUrlFocused(true);
                      }}
                      onChange={(e) => {
                        setRightUrlFocused(true);
                        setRightNavInput(e.target.value);
                      }}
                      onKeyDown={(e) => {
                        if (isImeComposingEvent(e)) return;
                        if (e.key === "Enter") {
                          e.preventDefault();
                          const q = rightNavInput.trim();
                          if (!q) return;
                          e.currentTarget.blur();
                          void handleBrowserNavigate(
                            q,
                            activeRightTab ? { tabId: activeRightTab.id } : undefined
                          );
                        } else if (e.key === "Escape") {
                          setRightUrlFocused(false);
                          e.currentTarget.blur();
                        }
                      }}
                    />
                    {rightUrlFocused && rightNavInput && (
                      <button
                        type="button"
                        title="入力をクリア"
                        style={{
                          background: "transparent",
                          border: "none",
                          color: "var(--text-muted)",
                          cursor: "pointer",
                          padding: "0 4px",
                          fontSize: 13,
                          lineHeight: 1,
                          flexShrink: 0,
                        }}
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => setRightNavInput("")}
                      >
                        <IconClose />
                      </button>
                    )}
                  </form>

                  {/* Omnibox Autocomplete & History Dropdown (Matches media_1792505910070_aabd696f.png) */}
                  {rightUrlFocused && (
                    <>
                      <div
                        className="popover-click-backdrop"
                        onClick={() => setRightUrlFocused(false)}
                      />
                      <div
                        className="codex-browser-omnibox-dropdown"
                        onClick={(e) => e.stopPropagation()}
                      >
                        {rightNavInput.trim() && (
                          <button
                            type="button"
                            className="codex-omnibox-row active"
                            onClick={() =>
                              handleBrowserNavigate(
                                rightNavInput.trim(),
                                activeRightTab ? { tabId: activeRightTab.id } : undefined
                              )
                            }
                          >
                            <span className="codex-omnibox-icon">
                              <IconSearch />
                            </span>
                            <span className="codex-omnibox-text">
                              <span className="codex-omnibox-title">
                                {rightNavInput.trim()}
                              </span>
                              <span className="codex-omnibox-url">
                                {" "}
                                — URL を開くまたは検索
                              </span>
                            </span>
                          </button>
                        )}
                        {browserHistoryItems
                          .filter((item) => {
                            const q = rightNavInput.trim().toLowerCase();
                            if (!q || q === currentBrowserUrl.toLowerCase()) {
                              return true;
                            }
                            return (
                              item.title.toLowerCase().includes(q) ||
                              item.url.toLowerCase().includes(q)
                            );
                          })
                          .slice(0, 6)
                          .map((item, idx) => (
                            <div
                              key={item.id}
                              className={`codex-omnibox-row ${
                                !rightNavInput.trim() && idx === 0
                                  ? "active"
                                  : ""
                              }`}
                              onClick={() =>
                                handleBrowserNavigate(item.url, {
                                  ...(activeRightTab ? { tabId: activeRightTab.id } : {}),
                                  titleHint: item.title,
                                })
                              }
                            >
                              <span className="codex-omnibox-icon">
                                <IconGlobe />
                              </span>
                              <span className="codex-omnibox-text">
                                <span className="codex-omnibox-title">
                                  {item.title}
                                </span>
                                <span className="codex-omnibox-url">
                                  {" "}
                                  — {item.url}
                                </span>
                              </span>
                              <button
                                type="button"
                                className="codex-omnibox-remove"
                                title="履歴から削除"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  setBrowserHistoryItems((prev) =>
                                    prev.filter((h) => h.id !== item.id)
                                  );
                                }}
                              >
                                <IconClose />
                              </button>
                            </div>
                          ))}
                      </div>
                    </>
                  )}
                </div>

                <div className="codex-right-nav-actions">
                  {activeRightTab?.kind === "browser" && (
                    <div className="codex-browser-pill-group">
                      <button
                        type="button"
                        className="codex-browser-pill-icon is-labeled"
                        title={`1Password (${browserProfileInfo.onePassword.cliPath} v${browserProfileInfo.onePassword.version}) で自動入力 · 入力欄で ${browserProfileInfo.onePassword.universalShortcut} でも Universal Autofill 可能`}
                        onClick={() => void handleAutofillCredential()}
                      >
                        <IconKey />
                        <span>1Password</span>
                      </button>
                      <button
                        type="button"
                        className="codex-browser-pill-icon"
                        title={`サイト権限 (${extractBrowserDomain(
                          currentBrowserUrl
                        )}): 許可済み · クリックでブラウザー設定を開く`}
                        onClick={() => {
                          setBrowserExtensionsSubview(false);
                          setSettingsTab("browser");
                          setIsSettingsOpen(true);
                        }}
                      >
                        <svg
                          width="12"
                          height="12"
                          viewBox="0 0 16 16"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="1.5"
                        >
                          <path
                            d="M8 1.8L2.8 4v4.2c0 3.3 2.2 5.7 5.2 6.6 3-.9 5.2-3.3 5.2-6.6V4L8 1.8z"
                            strokeLinejoin="round"
                          />
                        </svg>
                      </button>
                      <button
                        type="button"
                        className="codex-browser-pill-icon"
                        title="1Password & 拡張機能設定を開く"
                        onClick={() => {
                          setBrowserExtensionsSubview(true);
                          setSettingsTab("browser");
                          setIsSettingsOpen(true);
                        }}
                      >
                        <svg
                          width="12"
                          height="12"
                          viewBox="0 0 16 16"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="1.4"
                        >
                          <path
                            d="M6.5 2.5a1.5 1.5 0 0 1 3 0v1h2a1 1 0 0 1 1 1v2h-1a1.5 1.5 0 0 0 0 3h1v2.5a1 1 0 0 1-1 1h-8a1 1 0 0 1-1-1v-8a1 1 0 0 1 1-1h2v-1z"
                            strokeLinejoin="round"
                          />
                        </svg>
                      </button>
                    </div>
                  )}

                  <button
                    type="button"
                    className="codex-right-agent-btn"
                    title="デフォルトのブラウザで開く"
                    aria-label="デフォルトのブラウザで開く"
                    disabled={!canOpenExternal}
                    onClick={() => openInDefaultBrowser(currentBrowserUrl)}
                  >
                    <IconExternalIde />
                  </button>

                  <div className="codex-browser-more-wrap">
                    <button
                      type="button"
                      className="codex-right-agent-btn"
                      title="ブラウザーメニュー"
                      onClick={() => setRightMoreMenuOpen((v) => !v)}
                    >
                      <IconMoreHorizontal />
                    </button>
                    {rightMoreMenuOpen && (
                      <>
                        <div
                          className="popover-click-backdrop"
                          onClick={() => setRightMoreMenuOpen(false)}
                        />
                        <div
                          className="codex-browser-more-menu"
                          onClick={(e) => e.stopPropagation()}
                        >
                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              if (activeRightTab?.kind !== "browser") {
                                openOrActivateRightTab("browser", {
                                  url: currentBrowserUrl,
                                });
                              }
                              setBrowserFindOpen((v) => !v);
                            }}
                          >
                            <span>ページ内を検索</span>
                            <span className="codex-browser-menu-kbd">⌘F</span>
                          </button>

                          <div className="codex-browser-menu-zoom-row">
                            <span>ズーム</span>
                            <div className="codex-browser-zoom-controls">
                              <button
                                type="button"
                                className="codex-zoom-step-btn"
                                onClick={() =>
                                  setBrowserZoom((z) => {
                                    const next = Math.max(50, z - 10);
                                    try {
                                      browserLiveIframeRef.current?.contentWindow?.postMessage(
                                        { type: "AGENT_KANBAN_ZOOM", zoom: next },
                                        "*"
                                      );
                                    } catch { /* ignore postMessage error */ }
                                    postToNativeMultiwebview({
                                      action: "zoom",
                                      zoom: next,
                                    });
                                    return next;
                                  })
                                }
                              >
                                <IconMinus />
                              </button>
                              <span className="codex-zoom-val">
                                {browserZoom}%
                              </span>
                              <button
                                type="button"
                                className="codex-zoom-step-btn"
                                onClick={() =>
                                  setBrowserZoom((z) => {
                                    const next = Math.min(200, z + 10);
                                    try {
                                      browserLiveIframeRef.current?.contentWindow?.postMessage(
                                        { type: "AGENT_KANBAN_ZOOM", zoom: next },
                                        "*"
                                      );
                                    } catch { /* ignore postMessage error */ }
                                    postToNativeMultiwebview({
                                      action: "zoom",
                                      zoom: next,
                                    });
                                    return next;
                                  })
                                }
                              >
                                <IconPlus />
                              </button>
                              <button
                                type="button"
                                className="codex-zoom-step-btn"
                                title="100% にリセット"
                                onClick={() => {
                                  setBrowserZoom(100);
                                  try {
                                    browserLiveIframeRef.current?.contentWindow?.postMessage(
                                      { type: "AGENT_KANBAN_ZOOM", zoom: 100 },
                                      "*"
                                    );
                                  } catch { /* ignore postMessage error */ }
                                  postToNativeMultiwebview({
                                    action: "zoom",
                                    zoom: 100,
                                  });
                                }}
                              >
                                <IconRefresh />
                              </button>
                            </div>
                          </div>

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              if (activeRightTab?.kind !== "browser") {
                                openOrActivateRightTab("browser", {
                                  url: currentBrowserUrl,
                                });
                              }
                              const nextMobile = !browserDeviceToolbar;
                              setBrowserDeviceToolbar(nextMobile);
                              void sendBrowserCdpAction(
                                {
                                  action: "set_device_mode",
                                  mobile: nextMobile,
                                },
                                { skipHistoryPush: true }
                              );
                            }}
                          >
                            <span>デバイスツールバー</span>
                            <span className="codex-browser-menu-kbd">
                              <IconChevronRight />
                            </span>
                          </button>

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={async () => {
                              setRightMoreMenuOpen(false);
                              const ctxLabel = `browser-screenshot:${currentBrowserUrl}`;
                              setAttachedContextItems((prev) =>
                                prev.includes(ctxLabel)
                                  ? prev
                                  : [...prev, ctxLabel]
                              );
                               try {
                                 const screenshotDataUrl =
                                   await fetchBrowserScreenshotDataUrl();
                                 if (screenshotDataUrl) {
                                   const domain =
                                     extractBrowserDomain(currentBrowserUrl);
                                   setPastedImages((prev) => [
                                     ...prev.slice(0, 3),
                                     {
                                       id: `shot-${Date.now()}`,
                                       name: `${domain}-screenshot.png`,
                                       dataUrl: screenshotDataUrl,
                                     },
                                   ]);
                                 }
                               } catch {
                                 // ignore transient capture error
                               }
                              setToastMessage(
                                `✓ スクリーンショット (${extractBrowserDomain(
                                  currentBrowserUrl
                                )}) をチャットに添付しました`
                              );
                            }}
                          >
                            <span>スクリーンショットを撮る</span>
                          </button>

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            disabled={!canOpenExternal}
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              openInDefaultBrowser(currentBrowserUrl);
                            }}
                          >
                            <span>デフォルトのブラウザで開く</span>
                          </button>

                          <div className="codex-menu-divider" />

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              setBrowserExtensionsSubview(false);
                              setSettingsTab("browser");
                              setIsSettingsOpen(true);
                              void refreshBrowserProfileInfo();
                            }}
                          >
                            <span>隔離プロファイル & Cookie 管理...</span>
                          </button>

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              setBrowserExtensionsSubview(false);
                              setSettingsTab("browser");
                              setIsSettingsOpen(true);
                              void refreshBrowserProfileInfo();
                            }}
                          >
                            <span>パスワードと自動入力</span>
                            <span className="codex-browser-menu-kbd">
                              <IconChevronRight />
                            </span>
                          </button>

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              setRightUrlFocused(true);
                            }}
                          >
                            <span>履歴</span>
                            <span className="codex-browser-menu-kbd">⌘Y</span>
                          </button>

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              void handleClearIsolatedCookies();
                            }}
                          >
                            <span>ウェブ閲覧データを消去...</span>
                            <span className="codex-browser-menu-kbd">⇧⌘⌫</span>
                          </button>

                          <div className="codex-menu-divider" />

                          <button
                            type="button"
                            className="codex-browser-menu-item"
                            onClick={() => {
                              setRightMoreMenuOpen(false);
                              setBrowserExtensionsSubview(false);
                              setSettingsTab("browser");
                              setIsSettingsOpen(true);
                            }}
                          >
                            <span>ブラウザー設定</span>
                          </button>
                        </div>
                      </>
                    )}
                  </div>
                </div>
              </div>
  );
});

export interface RightBrowserBodyProps {
  activeTab: RightDockTab;
  targetUrl: string;
  activeDomain: string;
  availableCreds: BrowserProfileSummary["savedCredentials"];
  browserFindOpen: boolean;
  setBrowserFindOpen: React.Dispatch<React.SetStateAction<boolean>>;
  browserFindQuery: string;
  setBrowserFindQuery: React.Dispatch<React.SetStateAction<string>>;
  browserLiveIframeRef: React.MutableRefObject<HTMLIFrameElement | null>;
  postToNativeMultiwebview: (payload: Record<string, unknown>, targetTabId?: string) => void;
  browserDeviceToolbar: boolean;
  setBrowserDeviceToolbar: React.Dispatch<React.SetStateAction<boolean>>;
  browserDesignMode: boolean;
  setBrowserDesignMode: React.Dispatch<React.SetStateAction<boolean>>;
  browserProfileInfo: BrowserProfileSummary;
  handleAutofillCredential: (id?: string, username?: string) => Promise<void>;
  browserViewportContainerRef: React.MutableRefObject<HTMLDivElement | null>;
  browserZoom: number;
  browserRunning: boolean;
  setBrowserRunning: React.Dispatch<React.SetStateAction<boolean>>;
  browserReloadTick: number;
  sendBrowserCdpAction: (
    payload: Record<string, unknown>,
    opts?: { tabId?: string; skipHistoryPush?: boolean }
  ) => Promise<void>;
  isNativeMultiwebview: boolean;
}

export const RightBrowserBody = React.memo<RightBrowserBodyProps>((props) => {
  const {
    activeTab,
    targetUrl,
    activeDomain,
    availableCreds,
    browserFindOpen,
    setBrowserFindOpen,
    browserFindQuery,
    setBrowserFindQuery,
    browserLiveIframeRef,
    postToNativeMultiwebview,
    browserDeviceToolbar,
    setBrowserDeviceToolbar,
    browserDesignMode,
    setBrowserDesignMode,
    browserProfileInfo,
    handleAutofillCredential,
    browserViewportContainerRef,
    browserZoom,
    browserRunning,
    setBrowserRunning,
    browserReloadTick,
    sendBrowserCdpAction,
    isNativeMultiwebview,
  } = props;

  return (
                    <div className="codex-inapp-browser-shell">
                      {browserFindOpen && (
                        <form
                          className="codex-browser-find-bar"
                          onSubmit={(e) => {
                            e.preventDefault();
                            const q = browserFindQuery.trim();
                            if (q) {
                              try {
                                browserLiveIframeRef.current?.contentWindow?.postMessage(
                                  { type: "AGENT_KANBAN_FIND", query: q },
                                  "*"
                                );
                              } catch { /* ignore postMessage error */ }
                              postToNativeMultiwebview({
                                action: "find",
                                query: q,
                              });
                            }
                          }}
                        >
                          <IconSearch />
                          <input
                            type="text"
                            className="codex-browser-find-input"
                            placeholder="ページ内検索"
                            autoFocus
                            value={browserFindQuery}
                            onChange={(e) => {
                              const val = e.target.value;
                              setBrowserFindQuery(val);
                              if (val.trim()) {
                                try {
                                  browserLiveIframeRef.current?.contentWindow?.postMessage(
                                    {
                                      type: "AGENT_KANBAN_FIND",
                                      query: val.trim(),
                                    },
                                    "*"
                                  );
                                } catch { /* ignore postMessage error */ }
                                postToNativeMultiwebview({
                                  action: "find",
                                  query: val.trim(),
                                });
                              }
                            }}
                          />
                          <button
                            type="submit"
                            className="codex-zoom-step-btn"
                            title="次を検索"
                          >
                            <IconCornerDownLeft />
                          </button>
                          <button
                            type="button"
                            className="codex-zoom-step-btn"
                            onClick={() => {
                              setBrowserFindOpen(false);
                              setBrowserFindQuery("");
                            }}
                          >
                            <IconClose />
                          </button>
                        </form>
                      )}

                      {browserDeviceToolbar && (
                        <div className="codex-browser-device-bar">
                          <span>Responsive Viewport (Native DOM)</span>
                          <span>390 × 844 (Mobile) / {browserZoom}%</span>
                          <button
                            type="button"
                            className="codex-zoom-step-btn"
                            onClick={() => {
                              setBrowserDeviceToolbar(false);
                              void sendBrowserCdpAction(
                                { action: "set_device_mode", mobile: false },
                                { skipHistoryPush: true }
                              );
                            }}
                          >
                            デスクトップ表示に戻す
                          </button>
                        </div>
                      )}

                      {/* 1Password Native Autofill & Isolated WebView Quick Bar */}
                      <div
                        className="codex-browser-find-bar"
                        style={{
                          gap: 8,
                          padding: "5px 10px",
                          borderBottom: "1px solid rgba(59, 130, 246, 0.25)",
                          background: "rgba(15, 23, 42, 0.94)",
                          justifyContent: "space-between",
                          flexWrap: "wrap",
                        }}
                      >
                        <div
                          style={{
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 6,
                            flexWrap: "wrap",
                          }}
                        >
                          <button
                            type="button"
                            className="codex-zoom-step-btn"
                            title="要素を選択して HTML・計算済み CSS・画像をチャットへ引用 (Design Mode)"
                            aria-label="要素を選択"
                            aria-pressed={browserDesignMode}
                            onClick={() => setBrowserDesignMode((v) => !v)}
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 5,
                              padding: "3px 10px",
                              width: "auto",
                              fontSize: 11,
                              fontWeight: 600,
                              background: browserDesignMode
                                ? "rgba(96, 165, 250, 0.25)"
                                : "rgba(255, 255, 255, 0.06)",
                              color: browserDesignMode ? "#e0f2fe" : "#e4e4e7",
                              border: browserDesignMode
                                ? "1px solid rgba(96, 165, 250, 0.6)"
                                : "1px solid rgba(255, 255, 255, 0.14)",
                            }}
                          >
                            <IconCrosshair />
                            <span>{browserDesignMode ? "選択中..." : "要素を選択"}</span>
                          </button>
                          <button
                            type="button"
                            className="codex-zoom-step-btn"
                            title={`1Password CLI (${browserProfileInfo.onePassword.cliPath} v${browserProfileInfo.onePassword.version}) で ${activeDomain} の Username / Password / 2FA OTP を自動入力`}
                            onClick={() => void handleAutofillCredential()}
                            style={{ display: "inline-flex", alignItems: "center", gap: 6, padding: "3px 10px", width: "auto", fontSize: 11, fontWeight: 600, background: "rgba(37, 99, 235, 0.25)", color: "#bfdbfe", border: "1px solid rgba(59, 130, 246, 0.45)" }}
                          >
                            <IconKey /> 1Password 自動入力 (Touch ID / OTP)
                          </button>

                          {availableCreds.slice(0, 2).map((cred) => (
                            <button
                              key={cred.id}
                              type="button"
                              className="codex-zoom-step-btn"
                              style={{
                                padding: "3px 8px",
                                width: "auto",
                                fontSize: 11,
                                background: "rgba(16, 185, 129, 0.16)",
                                color: "#6ee7b7",
                                border: "1px solid rgba(16, 185, 129, 0.35)",
                              }}
                              title={`隔離 Vault (${cred.origin}) から自動入力`}
                              onClick={() =>
                                void handleAutofillCredential(
                                  cred.id,
                                  cred.username
                                )
                              }
                            >
                              Vault: {cred.username}
                            </button>
                          ))}
                        </div>

                        <div
                          style={{
                            display: "inline-flex",
                            alignItems: "center",
                            gap: 8,
                            fontSize: 10.5,
                            color: "#94a3b8",
                          }}
                        >
                          <span>
                            入力欄で{" "}
                            <kbd
                              style={{
                                padding: "1px 5px",
                                borderRadius: 4,
                                background: "rgba(255,255,255,0.08)",
                                border: "1px solid rgba(255,255,255,0.16)",
                                color: "#e2e8f0",
                                fontSize: 10,
                              }}
                            >
                              ⌘ \
                            </kbd>{" "}
                            で 1Password Universal Autofill
                          </span>
                        </div>
                      </div>

                      <div
                        ref={browserViewportContainerRef}
                        className={`codex-inapp-browser-viewport ${
                          browserDeviceToolbar ? "device-framed" : ""
                        }`}
                        style={{
                          position: "relative",
                          outline: "none",
                          overflow: "hidden",
                          background: "#ffffff",
                          display: "flex",
                          flexDirection: "column",
                          alignItems: "center",
                          justifyContent: "flex-start",
                          flex: 1,
                        }}
                      >
                        {browserRunning && (
                          <div
                            style={{
                              position: "absolute",
                              top: 0,
                              left: 0,
                              right: 0,
                              height: 3,
                              background:
                                "linear-gradient(90deg, #3b82f6, #10b981, #3b82f6)",
                              zIndex: 20,
                            }}
                          />
                        )}

                        {!isNativeMultiwebview ? (
                          <iframe
                            ref={browserLiveIframeRef}
                            key={`${activeTab.id}-${browserReloadTick}`}
                            title={activeTab.title || targetUrl}
                            src={withAuthUrl(
                              `/api/browser/live-dom?url=${encodeURIComponent(
                                targetUrl
                              )}`
                            )}
                            style={{
                              width: browserDeviceToolbar ? 390 : "100%",
                              height: "100%",
                              border: "none",
                              flex: 1,
                              background: "#ffffff",
                              display: "block",
                            }}
                            onLoad={() => {
                              setBrowserRunning(false);
                              if (browserDesignMode) {
                                try {
                                  browserLiveIframeRef.current?.contentWindow?.postMessage(
                                    { type: "CHIASMA_SET_DESIGN_MODE", enabled: true },
                                    "*"
                                  );
                                } catch { /* ignore postMessage error */ }
                              }
                            }}
                          />
                        ) : (
                          <div
                            style={{
                              flex: 1,
                              width: "100%",
                              height: "100%",
                              background: "transparent",
                            }}
                          />
                        )}

                      </div>
                    </div>
  );
});
