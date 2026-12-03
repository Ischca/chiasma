import { useCallback, useEffect, useRef } from "react";
import {
  type LinkOpenTarget,
  isHttpUrl,
  openUrlInDefaultBrowser,
  resolveLinkTarget,
  shouldInvertLinkTarget,
} from "../lib/linkRouting";

export interface UseLinkRoutingOptions {
  browserOpenWebIn: LinkOpenTarget;
  browserOpenLocalIn: LinkOpenTarget;
  openInAppBrowser: (url: string) => void;
  notify: (message: string) => void;
}

export interface OpenLinkOptions {
  target?: LinkOpenTarget | undefined;
  invert?: boolean | undefined;
}

function extractDisplayHost(url: string): string {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

async function openExternalAndNotify(
  url: string,
  notify: (message: string) => void
): Promise<void> {
  const ok = await openUrlInDefaultBrowser(url);
  if (ok) {
    const domain = extractDisplayHost(url);
    notify(`✓ デフォルトの外部ブラウザで ${domain || url} を開きました`);
  } else {
    notify("⚠ 外部ブラウザの起動に失敗しました");
  }
}

/**
 * Routes http/https link clicks across the app according to browserOpenWebIn / browserOpenLocalIn.
 */
export function useLinkRouting(
  options: UseLinkRoutingOptions
): (url: string, opts?: OpenLinkOptions) => void {
  const optionsRef = useRef(options);
  optionsRef.current = options;

  const openLink = useCallback((url: string, opts?: OpenLinkOptions) => {
    if (!isHttpUrl(url)) return;
    const current = optionsRef.current;
    const target: LinkOpenTarget =
      opts?.target ??
      resolveLinkTarget(
        url,
        {
          webPref: current.browserOpenWebIn,
          localPref: current.browserOpenLocalIn,
        },
        { invert: opts?.invert }
      );
    if (target === "in_app") {
      current.openInAppBrowser(url);
      return;
    }
    void openExternalAndNotify(url, current.notify);
  }, []);

  useEffect(() => {
    const handleDocumentClick = (event: MouseEvent) => {
      if (event.defaultPrevented) return;
      if (event.type === "click" && event.button !== 0) return;
      if (event.type === "auxclick" && event.button !== 1) return;
      if (!(event.target instanceof Element)) return;
      const anchor = event.target.closest("a[href]");
      if (!(anchor instanceof HTMLAnchorElement)) return;
      const rawHref = anchor.getAttribute("href");
      if (!rawHref || !isHttpUrl(rawHref)) return;
      event.preventDefault();
      openLink(anchor.href, { invert: shouldInvertLinkTarget(event) });
    };

    document.addEventListener("click", handleDocumentClick, true);
    document.addEventListener("auxclick", handleDocumentClick, true);
    return () => {
      document.removeEventListener("click", handleDocumentClick, true);
      document.removeEventListener("auxclick", handleDocumentClick, true);
    };
  }, [openLink]);

  return openLink;
}
