import { BRIDGE_BASE_URL, apiFetch } from "./api";

export type LinkOpenTarget = "in_app" | "external";

export interface LinkRoutingPrefs {
  webPref: LinkOpenTarget;
  localPref: LinkOpenTarget;
}

export interface LinkClickModifiers {
  metaKey: boolean;
  ctrlKey: boolean;
  button: number;
}

/**
 * Returns true if the string is a valid http:// or https:// URL.
 */
export function isHttpUrl(url: string): boolean {
  const trimmed = url.trim();
  if (!trimmed) return false;
  try {
    const parsed = new URL(trimmed);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

function isPrivateIpv4(host: string): boolean {
  const match = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  if (!match) return false;
  const a = Number(match[1]);
  const b = Number(match[2]);
  const c = Number(match[3]);
  const d = Number(match[4]);
  if (a > 255 || b > 255 || c > 255 || d > 255) return false;
  if (a === 127 || a === 10) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  return a === 192 && b === 168;
}

/**
 * Returns true if the URL targets localhost, a .local host, or a private/loopback IP.
 */
export function isLocalNetworkUrl(url: string): boolean {
  const trimmed = url.trim();
  if (!trimmed) return false;
  let host: string;
  try {
    host = new URL(trimmed).hostname.toLowerCase().replace(/^\[|\]$/g, "");
  } catch {
    return false;
  }
  if (host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local")) {
    return true;
  }
  if (host === "::1" || host === "0:0:0:0:0:0:0:1") {
    return true;
  }
  return isPrivateIpv4(host);
}

/**
 * Resolves whether a URL should open in the built-in browser or the default external browser.
 */
export function resolveLinkTarget(
  url: string,
  prefs: LinkRoutingPrefs,
  opts?: { invert?: boolean | undefined }
): LinkOpenTarget {
  const base: LinkOpenTarget = isLocalNetworkUrl(url) ? prefs.localPref : prefs.webPref;
  if (!opts?.invert) return base;
  return base === "in_app" ? "external" : "in_app";
}

/**
 * Returns true when Cmd/Ctrl-click or middle-click should invert the configured link target.
 */
export function shouldInvertLinkTarget(event: LinkClickModifiers): boolean {
  return event.metaKey || event.ctrlKey || event.button === 1;
}

function isOkStatusPayload(value: unknown): boolean {
  if (typeof value !== "object" || value === null) return false;
  return "status" in value && value.status === "ok";
}

/**
 * Opens an http/https URL in the OS default browser via the Chiasma bridge.
 */
export async function openUrlInDefaultBrowser(url: string): Promise<boolean> {
  try {
    const res = await apiFetch(`${BRIDGE_BASE_URL}/api/worktree/open`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ app: "external_browser", url }),
    });
    if (!res.ok) return false;
    const data: unknown = await res.json();
    return isOkStatusPayload(data);
  } catch {
    return false;
  }
}
