import type { Dispatch, MutableRefObject, SetStateAction } from "react";
import type { SettingsModalProps } from "../components/SettingsModal";
import { BRIDGE_BASE_URL, apiFetch } from "../lib/api";
import { asString, filterArray, isJsonRecord, readJsonRecord } from "../lib/workspaceGuards";

type BrowserProfileState = SettingsModalProps["browserProfileInfo"];

export interface UseBrowserVaultActionsParams {
  browserSavePasswords: boolean;
  browserActiveUrl: string;
  newCredOrigin: string;
  setNewCredOrigin: (val: string) => void;
  newCredUsername: string;
  setNewCredUsername: (val: string) => void;
  newCredPassword: string;
  setNewCredPassword: (val: string) => void;
  setBrowserProfileInfo: Dispatch<SetStateAction<BrowserProfileState>>;
  browserLiveIframeRef: MutableRefObject<HTMLIFrameElement | null>;
  extractBrowserDomain: (url: string) => string;
  postToNativeMultiwebview: (msg: Record<string, unknown>) => void;
  setToastMessage: (msg: string | null) => void;
}

function isSavedCredential(
  c: unknown
): c is BrowserProfileState["savedCredentials"][number] {
  return (
    isJsonRecord(c) &&
    typeof c["id"] === "string" &&
    typeof c["origin"] === "string" &&
    typeof c["username"] === "string" &&
    typeof c["updatedAt"] === "string"
  );
}

function parseSavedCredentials(raw: unknown): BrowserProfileState["savedCredentials"] | null {
  if (!Array.isArray(raw)) return null;
  return filterArray(raw, isSavedCredential);
}

function dispatchAutofillToFrames(
  iframeRef: MutableRefObject<HTMLIFrameElement | null>,
  postToNative: (msg: Record<string, unknown>) => void,
  creds: { username: string; password: string; otp: string }
): void {
  if (!creds.username && !creds.password && !creds.otp) return;
  try {
    iframeRef.current?.contentWindow?.postMessage(
      { type: "AGENT_KANBAN_AUTOFILL", ...creds },
      "*"
    );
  } catch {
    // ignore
  }
  postToNative({ action: "autofill", ...creds });
}

export function useBrowserVaultActions(params: UseBrowserVaultActionsParams) {
  const {
    browserSavePasswords,
    browserActiveUrl,
    newCredOrigin,
    setNewCredOrigin,
    newCredUsername,
    setNewCredUsername,
    newCredPassword,
    setNewCredPassword,
    setBrowserProfileInfo,
    browserLiveIframeRef,
    extractBrowserDomain,
    postToNativeMultiwebview,
    setToastMessage,
  } = params;

  const handleSaveIsolatedCredential = async () => {
    if (!browserSavePasswords) {
      setToastMessage("⚠ ブラウザ設定の「パスワードの保存を確認する」がOFFのため保存をスキップしました");
      return;
    }
    const origin = (newCredOrigin.trim() || extractBrowserDomain(browserActiveUrl)).trim();
    const username = newCredUsername.trim();
    const password = newCredPassword;
    if (!origin || !username || !password) return;
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/browser/passwords/save`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ origin, username, password }),
      });
      const data = await readJsonRecord(res);
      const nextCreds = parseSavedCredentials(data?.["savedCredentials"]);
      if (nextCreds) {
        setBrowserProfileInfo((prev) => ({ ...prev, savedCredentials: nextCreds }));
      }
      setNewCredOrigin("");
      setNewCredUsername("");
      setNewCredPassword("");
      setToastMessage(
        `✓ 認証情報 (${username} @ ${origin}) を隔離 Vault (.chiasma/browser-profile/vault.json) に保存しました（macOS Keychain 非干渉）`
      );
    } catch {
      // ignore
    }
  };

  const handleDeleteIsolatedCredential = async (credId: string) => {
    try {
      const res = await apiFetch(`${BRIDGE_BASE_URL}/api/browser/passwords/delete`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id: credId }),
      });
      const data = await readJsonRecord(res);
      const nextCreds = parseSavedCredentials(data?.["savedCredentials"]);
      if (nextCreds) {
        setBrowserProfileInfo((prev) => ({ ...prev, savedCredentials: nextCreds }));
      }
      setToastMessage("✓ 隔離 Vault から認証情報を削除しました");
    } catch {
      // ignore
    }
  };

  const notifyAutofillResult = (data: Record<string, unknown> | null, usernameLabel?: string) => {
    const msg = data?.["message"];
    if (typeof msg === "string" && msg) {
      setToastMessage(msg);
      return;
    }
    setToastMessage(
      usernameLabel
        ? `✓ ${usernameLabel} の認証情報をページへ自動入力しました`
        : "1Password 自動入力を実行しました（入力欄で ⌘ \\ でも Universal Autofill が使えます）"
    );
  };

  const handleAutofillCredential = async (credId?: string, usernameLabel?: string) => {
    try {
      const useVault = Boolean(credId?.trim());
      const fallbackToast = `1Password CLI (op) で ${extractBrowserDomain(browserActiveUrl)} の認証情報を照合中...`;
      setToastMessage(useVault ? `${usernameLabel || "Vault"} の認証情報を自動入力中...` : fallbackToast);
      const endpoint = useVault
        ? `${BRIDGE_BASE_URL}/api/browser/passwords/autofill`
        : `${BRIDGE_BASE_URL}/api/browser/1password/autofill`;
      const res = await apiFetch(endpoint, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(useVault ? { id: credId } : { id: "", url: browserActiveUrl }),
      });
      const data = await readJsonRecord(res);
      dispatchAutofillToFrames(browserLiveIframeRef, postToNativeMultiwebview, {
        username: asString(data?.["username"]),
        password: asString(data?.["password"]),
        otp: asString(data?.["otp"]),
      });
      notifyAutofillResult(data, usernameLabel);
    } catch {
      setToastMessage("入力欄をクリックして ⌘ \\ を押すと 1Password Universal Autofill で自動入力できます");
    }
  };

  return {
    handleSaveIsolatedCredential,
    handleDeleteIsolatedCredential,
    handleAutofillCredential,
  };
}
