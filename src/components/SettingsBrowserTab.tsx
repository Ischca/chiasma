import React from "react";
import type { SettingsModalProps } from "./SettingsModal";
import {
  IconBolt,
  IconCheck,
  IconChevronDown,
  IconChevronLeft,
  IconChevronRight,
  IconClose,
  IconKey,
  IconPuzzle,
  IconRefresh,
} from "./Icons";

export type SettingsBrowserTabProps = Pick<
  SettingsModalProps,
  | "browserExtensionsSubview"
  | "setBrowserExtensionsSubview"
  | "browserProfileInfo"
  | "refreshBrowserProfileInfo"
  | "customExtPathInput"
  | "setCustomExtPathInput"
  | "handleImportChromeExtension"
  | "browserOpenLocalIn"
  | "setBrowserOpenLocalIn"
  | "browserOpenWebIn"
  | "setBrowserOpenWebIn"
  | "browserAutoSignIn"
  | "setBrowserAutoSignIn"
  | "browserSavePasswords"
  | "setBrowserSavePasswords"
  | "browserShowFullUrl"
  | "setBrowserShowFullUrl"
  | "newCredOrigin"
  | "setNewCredOrigin"
  | "newCredUsername"
  | "setNewCredUsername"
  | "newCredPassword"
  | "setNewCredPassword"
  | "handleSaveIsolatedCredential"
  | "handleDeleteIsolatedCredential"
  | "handleAutofillCredential"
  | "handleClearIsolatedCookies"
  | "browserSitePermissions"
  | "setBrowserSitePermissions"
  | "openSettingsPopover"
  | "setOpenSettingsPopover"
  | "isCapabilityEnabled"
  | "handleToggleCapability"
>;

export const SettingsBrowserTab = React.memo<SettingsBrowserTabProps>(
  ({
    browserExtensionsSubview,
    setBrowserExtensionsSubview,
    browserProfileInfo,
    refreshBrowserProfileInfo,
    customExtPathInput,
    setCustomExtPathInput,
    handleImportChromeExtension,
    browserOpenLocalIn,
    setBrowserOpenLocalIn,
    browserOpenWebIn,
    setBrowserOpenWebIn,
    browserAutoSignIn,
    setBrowserAutoSignIn,
    browserSavePasswords,
    setBrowserSavePasswords,
    browserShowFullUrl,
    setBrowserShowFullUrl,
    newCredOrigin,
    setNewCredOrigin,
    newCredUsername,
    setNewCredUsername,
    newCredPassword,
    setNewCredPassword,
    handleSaveIsolatedCredential,
    handleDeleteIsolatedCredential,
    handleAutofillCredential,
    handleClearIsolatedCookies,
    browserSitePermissions,
    setBrowserSitePermissions,
    openSettingsPopover,
    setOpenSettingsPopover,
    isCapabilityEnabled,
    handleToggleCapability,
  // eslint-disable-next-line complexity -- ブラウザ設定と拡張機能サブビュー切り替えのため許容
  }) => {
    return (
      <>
                    {browserExtensionsSubview ? (
                      <div className="browser-extensions-subview">
                        <div className="browser-extensions-subview-nav">
                          <button
                            type="button"
                            className="browser-extensions-back-btn"
                            onClick={() => setBrowserExtensionsSubview(false)}
                          >
                            <IconChevronLeft />
                            <span>ブラウザー</span>
                          </button>
                        </div>
                        <div className="browser-extensions-subview-header">
                          <div>
                            <h3 className="browser-extensions-subview-title">
                              拡張機能 (隔離プロファイル管理)
                            </h3>
                            <div
                              style={{
                                fontSize: 11,
                                color: "var(--text-muted)",
                                marginTop: 2,
                              }}
                            >
                              格納先:{" "}
                              <code>{browserProfileInfo.extensionsDir}</code>{" "}
                              （ホスト側の Chrome 拡張機能には一切干渉しません）
                            </div>
                          </div>
                          <button
                            type="button"
                            className="browser-extensions-install-btn"
                            onClick={() => void refreshBrowserProfileInfo()}
                          >
                            <IconRefresh />
                            <span>再スキャン</span>
                          </button>
                        </div>

                        {/* Unpacked Extension Directory Import Form */}
                        <div
                          className="settings-section-card"
                          style={{ marginBottom: 14, padding: 12 }}
                        >
                          <div
                            className="settings-row-label"
                            style={{ marginBottom: 4 }}
                          >
                            アンパック拡張機能ディレクトリを隔離プロファイルへ読み込む
                          </div>
                          <div
                            className="settings-row-desc"
                            style={{ marginBottom: 8 }}
                          >
                            <code>manifest.json</code> を含むローカルフォルダを指定すると{" "}
                            <code>.chiasma/browser-profile/extensions/</code>{" "}
                            へ1方向コピーして適用します。
                          </div>
                          <form
                            style={{ display: "flex", gap: 8 }}
                            onSubmit={(e) => {
                              e.preventDefault();
                              void handleImportChromeExtension(
                                customExtPathInput
                              );
                            }}
                          >
                            <input
                              type="text"
                              className="settings-select-input"
                              style={{ flex: 1, minWidth: 0 }}
                              placeholder="拡張機能フォルダパス"
                              value={customExtPathInput}
                              onChange={(e) =>
                                setCustomExtPathInput(e.target.value)
                              }
                            />
                            <button
                              type="submit"
                              className="settings-action-outline-btn"
                            >
                              + インポートして有効化
                            </button>
                          </form>
                        </div>

                        {browserProfileInfo.extensions.length === 0 ? (
                          <div className="settings-section-card browser-extensions-empty-card">
                            <div className="browser-extensions-empty-icon">
                              <IconPuzzle />
                            </div>
                            <div className="browser-extensions-empty-title">
                              拡張機能が検出されませんでした
                            </div>
                            <div className="browser-extensions-empty-desc">
                              上部のフォームから拡張機能フォルダを指定して隔離プロファイルへインポートしてください
                            </div>
                          </div>
                        ) : (
                          <div className="settings-section-card">
                            {browserProfileInfo.extensions.map((ext) => (
                              <div key={ext.id} className="settings-row">
                                <div
                                  style={{
                                    flex: 1,
                                    minWidth: 0,
                                    paddingRight: 16,
                                  }}
                                >
                                  <div
                                    style={{
                                      display: "flex",
                                      alignItems: "center",
                                      gap: 8,
                                      flexWrap: "wrap",
                                    }}
                                  >
                                    <span className="settings-row-label">
                                      {ext.name}
                                    </span>
                                    <span
                                      className="settings-scope-tag"
                                      style={{
                                        color: ext.enabled
                                          ? "#6ee7b7"
                                          : "#cbd5e1",
                                        background: ext.enabled
                                          ? "rgba(16, 185, 129, 0.16)"
                                          : "rgba(148, 163, 184, 0.14)",
                                      }}
                                    >
                                      v{ext.version} ·{" "}
                                      {ext.enabled
                                        ? "有効 (隔離プロファイル内)"
                                        : "ホスト側で検出 (未インポート)"}
                                    </span>
                                  </div>
                                  <div className="settings-row-desc">
                                    {ext.description}
                                  </div>
                                  <div
                                    className="settings-row-desc"
                                    style={{ fontSize: 10, marginTop: 2 }}
                                  >
                                    <code>{ext.path}</code>
                                  </div>
                                </div>
                                {ext.enabled ? (
                                  <span
                                    className="settings-scope-tag"
                                    style={{
                                      color: "#6ee7b7",
                                      background: "rgba(16, 185, 129, 0.14)",
                                      flexShrink: 0,
                                      display: "inline-flex",
                                      alignItems: "center",
                                      gap: 4,
                                    }}
                                  >
                                    <IconCheck />
                                    <span>Loaded</span>
                                  </span>
                                ) : (
                                  <button
                                    type="button"
                                    className="settings-action-outline-btn"
                                    style={{ flexShrink: 0 }}
                                    onClick={() =>
                                      void handleImportChromeExtension(
                                        ext.path,
                                        ext.name
                                      )
                                    }
                                  >
                                    隔離プロファイルへ1方向コピー
                                  </button>
                                )}
                              </div>
                            ))}
                          </div>
                        )}
                      </div>
                    ) : (
                      <>
                        {/* Isolated Native WebView + 1Password CLI / Universal Autofill Banner */}
                        <div
                          className="settings-section-card"
                          style={{
                            border: "1px solid rgba(16, 185, 129, 0.3)",
                            background: "rgba(16, 185, 129, 0.05)",
                          }}
                        >
                          <div className="settings-row">
                            <div
                              style={{ flex: 1, minWidth: 0, paddingRight: 16 }}
                            >
                              <div
                                style={{
                                  display: "flex",
                                  alignItems: "center",
                                  gap: 8,
                                  flexWrap: "wrap",
                                }}
                              >
                                <span className="settings-row-label" style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                                  <IconBolt /> Native Multiwebview (120fps) + <IconKey /> 1Password 連携
                                </span>
                                <span
                                  className="settings-scope-tag"
                                  style={{
                                    color: "#6ee7b7",
                                    background: "rgba(16, 185, 129, 0.18)",
                                  }}
                                >
                                  ホスト Chrome / Safari 非干渉
                                </span>
                                <span
                                  className="settings-scope-tag"
                                  style={{
                                    color: "#93c5fd",
                                    background: "rgba(59, 130, 246, 0.18)",
                                  }}
                                >
                                  1Password CLI v{browserProfileInfo.onePassword.version} 検出済
                                </span>
                              </div>
                              <div
                                className="settings-row-desc"
                                style={{ marginTop: 4 }}
                              >
                                隔離データストア:{" "}
                                <code>
                                  {browserProfileInfo.isolatedProfilePath}
                                </code>{" "}
                                · 1Password CLI:{" "}
                                <code>{browserProfileInfo.onePassword.cliPath}</code>{" "}
                                · Universal Autofill:{" "}
                                <code>{browserProfileInfo.onePassword.universalShortcut}</code>
                              </div>
                              <div
                                style={{
                                  display: "flex",
                                  gap: 6,
                                  flexWrap: "wrap",
                                  marginTop: 6,
                                }}
                              >
                                {browserProfileInfo.isolationFlags.map(
                                  (flag) => (
                                    <code
                                      key={flag}
                                      style={{
                                        fontSize: 10,
                                        padding: "2px 6px",
                                        borderRadius: 4,
                                        background: "rgba(15, 23, 42, 0.65)",
                                        color: "#a7f3d0",
                                        border:
                                          "1px solid rgba(16, 185, 129, 0.25)",
                                      }}
                                    >
                                      {flag}
                                    </code>
                                  )
                                )}
                              </div>
                            </div>
                            <button
                              type="button"
                              className="settings-action-outline-btn"
                              style={{ flexShrink: 0, display: "inline-flex", alignItems: "center", gap: 6 }}
                              onClick={() => void handleAutofillCredential()}
                            >
                              <IconKey />
                              <span>1Password 自動入力テスト</span>
                            </button>
                          </div>
                        </div>

                        <div className="settings-section-card">
                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                              <div className="settings-row-label">
                                エージェントに組み込みブラウザーの操作を許可します
                              </div>
                              <div className="settings-row-desc">
                                エージェントは、開いているページとコンソールの出力を読み取り、組み込みブラウザーで操作を実行できます
                              </div>
                            </div>
                            <button
                              type="button"
                              role="switch"
                              aria-checked={isCapabilityEnabled("browser_use")}
                              className={`settings-toggle-switch ${
                                isCapabilityEnabled("browser_use") ? "on" : ""
                              }`}
                              onClick={() =>
                                void handleToggleCapability("browser_use")
                              }
                            >
                              <span className="settings-toggle-knob" />
                            </button>
                          </div>

                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                              <div className="settings-row-label">
                                ウェブ URL とリンクの開き先
                              </div>
                              <div className="settings-row-desc">
                                チャットや GitHub などのリンクを開く場所を選びます（⌘クリックで逆の開き先）
                              </div>
                            </div>
                            <div className="codex-inline-popover-anchor">
                              <button
                                type="button"
                                className="settings-custom-select-btn"
                                onClick={() =>
                                  setOpenSettingsPopover((p) =>
                                    p === "browser_open_web_in"
                                      ? null
                                      : "browser_open_web_in"
                                  )
                                }
                              >
                                <span>
                                  {browserOpenWebIn === "in_app"
                                    ? "組み込みブラウザ"
                                    : "デフォルトのブラウザ"}
                                </span>
                                <IconChevronDown />
                              </button>
                              {openSettingsPopover === "browser_open_web_in" && (
                                <>
                                  <div
                                    className="popover-click-backdrop"
                                    onClick={() => setOpenSettingsPopover(null)}
                                  />
                                  <div
                                    className="codex-inline-popover"
                                    style={{ minWidth: 200, right: 0 }}
                                    onClick={(e) => e.stopPropagation()}
                                  >
                                    {(
                                      [
                                        { id: "in_app", label: "組み込みブラウザ" },
                                        { id: "external", label: "デフォルトのブラウザ" },
                                      ] as const
                                    ).map((opt) => (
                                      <button
                                        key={opt.id}
                                        type="button"
                                        className={`codex-popover-option ${
                                          browserOpenWebIn === opt.id ? "active" : ""
                                        }`}
                                        onClick={() => {
                                          setBrowserOpenWebIn(opt.id);
                                          setOpenSettingsPopover(null);
                                        }}
                                      >
                                        <span>{opt.label}</span>
                                        {browserOpenWebIn === opt.id && (
                                          <span className="codex-check"><IconCheck /></span>
                                        )}
                                      </button>
                                    ))}
                                  </div>
                                </>
                              )}
                            </div>
                          </div>

                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                              <div className="settings-row-label">
                                ローカル URL の開き先
                              </div>
                              <div className="settings-row-desc">
                                localhost、127.0.0.1、.local、プライベート IP を開く場所を選びます（⌘クリックで逆の開き先）
                              </div>
                            </div>
                            <div className="codex-inline-popover-anchor">
                              <button
                                type="button"
                                className="settings-custom-select-btn"
                                onClick={() =>
                                  setOpenSettingsPopover((p) =>
                                    p === "browser_open_local_in"
                                      ? null
                                      : "browser_open_local_in"
                                  )
                                }
                              >
                                <span>
                                  {browserOpenLocalIn === "in_app"
                                    ? "組み込みブラウザ"
                                    : "デフォルトのブラウザ"}
                                </span>
                                <IconChevronDown />
                              </button>
                              {openSettingsPopover === "browser_open_local_in" && (
                                <>
                                  <div
                                    className="popover-click-backdrop"
                                    onClick={() => setOpenSettingsPopover(null)}
                                  />
                                  <div
                                    className="codex-inline-popover"
                                    style={{ minWidth: 200, right: 0 }}
                                    onClick={(e) => e.stopPropagation()}
                                  >
                                    {(
                                      [
                                        { id: "in_app", label: "組み込みブラウザ" },
                                        { id: "external", label: "デフォルトのブラウザ" },
                                      ] as const
                                    ).map((opt) => (
                                      <button
                                        key={opt.id}
                                        type="button"
                                        className={`codex-popover-option ${
                                          browserOpenLocalIn === opt.id ? "active" : ""
                                        }`}
                                        onClick={() => {
                                          setBrowserOpenLocalIn(opt.id);
                                          setOpenSettingsPopover(null);
                                        }}
                                      >
                                        <span>{opt.label}</span>
                                        {browserOpenLocalIn === opt.id && (
                                          <span className="codex-check"><IconCheck /></span>
                                        )}
                                      </button>
                                    ))}
                                  </div>
                                </>
                              )}
                            </div>
                          </div>

                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                              <div className="settings-row-label">
                                URL 全体を表示
                              </div>
                              <div className="settings-row-desc">
                                ドメインだけでなく、アドレスバーに URL 全体を表示します
                              </div>
                            </div>
                            <button
                              type="button"
                              role="switch"
                              aria-checked={browserShowFullUrl}
                              className={`settings-toggle-switch ${
                                browserShowFullUrl ? "on" : ""
                              }`}
                              onClick={() => setBrowserShowFullUrl((v) => !v)}
                            >
                              <span className="settings-toggle-knob" />
                            </button>
                          </div>
                        </div>

                        <div className="browser-settings-group-title">
                          閲覧データと隔離 Cookie 管理 (
                          {browserProfileInfo.cookies.length} 件)
                        </div>
                        <div className="settings-section-card">
                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                              <div className="settings-row-label">
                                ウェブ閲覧データ・隔離 Cookie を消去
                              </div>
                              <div className="settings-row-desc">
                                <code>.chiasma/browser-profile</code>{" "}
                                内のキャッシュ、Cookie、ストレージのみを消去します（ホスト側の Chrome / Safari には影響しません）
                              </div>
                              {browserProfileInfo.cookies.length > 0 && (
                                <div
                                  style={{
                                    display: "flex",
                                    gap: 6,
                                    flexWrap: "wrap",
                                    marginTop: 8,
                                  }}
                                >
                                  {browserProfileInfo.cookies
                                    .slice(0, 12)
                                    .map((c, idx) => (
                                      <span
                                        key={`${c.domain}-${c.name}-${idx}`}
                                        style={{
                                          fontSize: 10,
                                          padding: "2px 7px",
                                          borderRadius: 999,
                                          background:
                                            "rgba(255, 255, 255, 0.05)",
                                          border:
                                            "1px solid rgba(255, 255, 255, 0.1)",
                                          color: "#cbd5e1",
                                          display: "inline-flex",
                                          alignItems: "center",
                                          gap: 5,
                                        }}
                                      >
                                        <span>
                                          {c.domain}: <code>{c.name}</code>
                                        </span>
                                        <button
                                          type="button"
                                          style={{
                                            background: "transparent",
                                            border: "none",
                                            color: "#94a3b8",
                                            cursor: "pointer",
                                            padding: 0,
                                            fontSize: 11,
                                          }}
                                          title={`${c.domain} の Cookie を削除`}
                                          onClick={() =>
                                            void handleClearIsolatedCookies(
                                              c.domain
                                            )
                                          }
                                        >
                                          <IconClose />
                                        </button>
                                      </span>
                                    ))}
                                </div>
                              )}
                            </div>
                            <button
                              type="button"
                              className="settings-action-outline-btn"
                              onClick={() => void handleClearIsolatedCookies()}
                            >
                              データを消去
                            </button>
                          </div>
                        </div>

                        <div className="browser-settings-group-title">
                          自動入力とパスワード (隔離 Vault:{" "}
                          {browserProfileInfo.savedCredentials.length} 件)
                        </div>
                        <div className="settings-section-card">
                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                              <div className="settings-row-label">
                                パスワードの保存を提案
                              </div>
                              <div className="settings-row-desc">
                                サインイン時に隔離 Vault (
                                <code>.chiasma/browser-profile/vault.json</code>
                                ) へ保存します（macOS Keychain 非干渉）
                              </div>
                            </div>
                            <button
                              type="button"
                              role="switch"
                              aria-checked={browserSavePasswords}
                              className={`settings-toggle-switch ${
                                browserSavePasswords ? "on" : ""
                              }`}
                              onClick={() => setBrowserSavePasswords((v) => !v)}
                            >
                              <span className="settings-toggle-knob" />
                            </button>
                          </div>

                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0, paddingRight: 16 }}>
                              <div className="settings-row-label">
                                自動サインイン
                              </div>
                              <div className="settings-row-desc">
                                保存された認証情報を使用してウェブサイトに自動的にサインインします
                              </div>
                            </div>
                            <button
                              type="button"
                              role="switch"
                              aria-checked={browserAutoSignIn}
                              className={`settings-toggle-switch ${
                                browserAutoSignIn ? "on" : ""
                              }`}
                              onClick={() => setBrowserAutoSignIn((v) => !v)}
                            >
                              <span className="settings-toggle-knob" />
                            </button>
                          </div>

                          {/* Add New Isolated Credential Form */}
                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0 }}>
                              <div
                                className="settings-row-label"
                                style={{ marginBottom: 6 }}
                              >
                                隔離 Vault に新しい認証情報を登録
                              </div>
                              <form
                                style={{
                                  display: "flex",
                                  gap: 8,
                                  flexWrap: "wrap",
                                }}
                                onSubmit={(e) => {
                                  e.preventDefault();
                                  void handleSaveIsolatedCredential();
                                }}
                              >
                                <input
                                  type="text"
                                  className="settings-select-input"
                                  style={{ flex: "1 1 160px" }}
                                  placeholder="対象ドメイン"
                                  value={newCredOrigin}
                                  onChange={(e) =>
                                    setNewCredOrigin(e.target.value)
                                  }
                                />
                                <input
                                  type="text"
                                  className="settings-select-input"
                                  style={{ flex: "1 1 160px" }}
                                  placeholder="ユーザー名 / Email"
                                  value={newCredUsername}
                                  onChange={(e) =>
                                    setNewCredUsername(e.target.value)
                                  }
                                />
                                <input
                                  type="password"
                                  className="settings-select-input"
                                  style={{ flex: "1 1 140px" }}
                                  placeholder="パスワード"
                                  value={newCredPassword}
                                  onChange={(e) =>
                                    setNewCredPassword(e.target.value)
                                  }
                                />
                                <button
                                  type="submit"
                                  className="settings-action-outline-btn"
                                >
                                  + Vault に保存
                                </button>
                              </form>
                            </div>
                          </div>

                          <div className="settings-row">
                            <div style={{ flex: 1, minWidth: 0 }}>
                              <div className="settings-row-label">
                                保存されたパスワード
                              </div>
                              {browserProfileInfo.savedCredentials.length ===
                              0 ? (
                                <div className="settings-row-desc">なし</div>
                              ) : (
                                <div
                                  style={{
                                    display: "flex",
                                    flexDirection: "column",
                                    gap: 6,
                                    marginTop: 8,
                                  }}
                                >
                                  {browserProfileInfo.savedCredentials.map(
                                    (cred) => (
                                      <div
                                        key={cred.id}
                                        style={{
                                          display: "flex",
                                          alignItems: "center",
                                          justifyContent: "space-between",
                                          padding: "6px 10px",
                                          borderRadius: 6,
                                          background:
                                            "rgba(255, 255, 255, 0.03)",
                                          border:
                                            "1px solid rgba(255, 255, 255, 0.07)",
                                        }}
                                      >
                                        <div>
                                          <div
                                            style={{
                                              fontSize: 12,
                                              fontWeight: 600,
                                            }}
                                          >
                                            {cred.origin} ·{" "}
                                            <code>{cred.username}</code>
                                          </div>
                                          <div
                                            style={{
                                              fontSize: 10,
                                              color: "var(--text-muted)",
                                            }}
                                          >
                                            •••••••• · {cred.updatedAt}
                                          </div>
                                        </div>
                                        <div
                                          style={{
                                            display: "inline-flex",
                                            gap: 6,
                                          }}
                                        >
                                          <button
                                            type="button"
                                            className="settings-agent-pill-btn"
                                            style={{ display: "inline-flex", alignItems: "center", gap: 4 }}
                                            onClick={() =>
                                              void handleAutofillCredential(
                                                cred.id,
                                                cred.username
                                              )
                                            }
                                          >
                                            <IconKey />
                                            <span>自動入力</span>
                                          </button>
                                          <button
                                            type="button"
                                            className="settings-agent-pill-btn"
                                            style={{ color: "#fca5a5" }}
                                            onClick={() =>
                                              void handleDeleteIsolatedCredential(
                                                cred.id
                                              )
                                            }
                                          >
                                            削除
                                          </button>
                                        </div>
                                      </div>
                                    )
                                  )}
                                </div>
                              )}
                            </div>
                          </div>
                        </div>

                        <div className="browser-settings-group-title">
                          拡張機能 ({browserProfileInfo.extensions.length} 件検出)
                        </div>
                        <div className="settings-section-card">
                          <button
                            type="button"
                            className="settings-row browser-extension-manager-row"
                            onClick={() => {
                              setBrowserExtensionsSubview(true);
                              void refreshBrowserProfileInfo();
                            }}
                          >
                            <div
                              style={{
                                display: "flex",
                                alignItems: "center",
                                gap: 12,
                                flex: 1,
                                minWidth: 0,
                                textAlign: "left",
                              }}
                            >
                              <span className="browser-extension-row-icon">
                                <IconPuzzle />
                              </span>
                              <div style={{ minWidth: 0 }}>
                                <div className="settings-row-label">
                                  拡張機能マネージャー
                                </div>
                                <div className="settings-row-desc">
                                  ブラウザの拡張機能をインストールして管理します
                                </div>
                              </div>
                            </div>
                            <span className="browser-extension-row-chevron">
                              <IconChevronRight />
                            </span>
                          </button>
                        </div>

                        <div className="browser-settings-group-title">
                          ウェブサイトの権限
                        </div>
                        <div className="browser-settings-group-subtitle">
                          ウェブサイトに付与された権限を管理します。新しい権限リクエストにはプロンプトが表示されます。
                        </div>
                        <div className="settings-section-card browser-permissions-table-card">
                          <div className="browser-permissions-table-header">
                            <span>ウェブサイト</span>
                            <span>権限</span>
                            <span>ステータス</span>
                            <span />
                          </div>
                          {browserSitePermissions.length === 0 ? (
                            <div className="browser-permissions-empty">
                              登録されているウェブサイトの権限はありません
                            </div>
                          ) : (
                            browserSitePermissions.map((item) => (
                              <div
                                key={item.id}
                                className="browser-permissions-table-row"
                              >
                                <span className="browser-perm-site">
                                  {item.site}
                                </span>
                                <span className="browser-perm-label">
                                  {item.permission}
                                </span>
                                <div className="codex-inline-popover-anchor">
                                  <button
                                    type="button"
                                    className="settings-custom-select-btn"
                                    onClick={() =>
                                      setOpenSettingsPopover((p) =>
                                        p === `perm_${item.id}`
                                          ? null
                                          : `perm_${item.id}`
                                      )
                                    }
                                  >
                                    <span>{item.status}</span>
                                    <IconChevronDown />
                                  </button>
                                  {openSettingsPopover === `perm_${item.id}` && (
                                    <>
                                      <div
                                        className="popover-click-backdrop"
                                        onClick={() => setOpenSettingsPopover(null)}
                                      />
                                      <div
                                        className="codex-inline-popover"
                                        style={{ minWidth: 130, right: 0 }}
                                        onClick={(e) => e.stopPropagation()}
                                      >
                                        {(["許可", "ブロック", "確認"] as const).map(
                                          (val) => (
                                            <button
                                              key={val}
                                              type="button"
                                              className={`codex-popover-option ${
                                                item.status === val ? "active" : ""
                                              }`}
                                              onClick={() => {
                                                setBrowserSitePermissions((prev) =>
                                                  prev.map((p) =>
                                                    p.id === item.id
                                                      ? { ...p, status: val }
                                                      : p
                                                  )
                                                );
                                                setOpenSettingsPopover(null);
                                              }}
                                            >
                                              <span>{val}</span>
                                              {item.status === val && (
                                                <span className="codex-check"><IconCheck /></span>
                                              )}
                                            </button>
                                          )
                                        )}
                                      </div>
                                    </>
                                  )}
                                </div>
                                <button
                                  type="button"
                                  className="browser-perm-remove-btn"
                                  title="権限設定を削除"
                                  onClick={() =>
                                    setBrowserSitePermissions((prev) =>
                                      prev.filter((p) => p.id !== item.id)
                                    )
                                  }
                                >
                                  <IconClose />
                                </button>
                              </div>
                            ))
                          )}
                        </div>
                      </>
                    )}
      </>
    );
  }
);
