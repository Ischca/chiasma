import { useCallback, useEffect, useRef, useState, type MutableRefObject, type RefObject } from "react";

const STICK_TO_BOTTOM_THRESHOLD_PX = 64;
const USER_INTERACTION_WINDOW_MS = 400;
const SCROLL_KEYS = new Set([
  "ArrowUp",
  "ArrowDown",
  "PageUp",
  "PageDown",
  "Home",
  "End",
  " ",
]);

export interface UseStickToBottomOptions {
  /** タイムラインのルート要素への ref */
  contentRef: RefObject<HTMLElement | null>;
  /** 祖先のスクロールコンテナを解決する CSS セレクタ */
  containerSelector: string;
  /** 内容や実行状態の変化時に追従をスケジュールする依存値 */
  followDependencies: readonly unknown[];
}

export interface UseStickToBottomResult {
  autoFollow: boolean;
  jumpToBottom: () => void;
  preserveScrollOnPrepend: (applyUpdate: () => void) => void;
}

function getScrollContainer(contentEl: HTMLElement | null, selector: string): HTMLElement | null {
  const matched = contentEl?.closest(selector);
  return matched instanceof HTMLElement ? matched : null;
}

function isContainerNearBottom(container: HTMLElement): boolean {
  return container.scrollHeight - container.scrollTop - container.clientHeight < STICK_TO_BOTTOM_THRESHOLD_PX;
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.tagName === "TEXTAREA" || target.tagName === "INPUT" || target.isContentEditable;
}

interface ScrollAnchorSnapshot {
  element: HTMLElement;
  offsetFromViewportTop: number;
}

function captureTopVisibleAnchor(
  contentEl: HTMLElement,
  container: HTMLElement
): ScrollAnchorSnapshot | null {
  const containerTop = container.getBoundingClientRect().top;
  const streamEl = contentEl.querySelector(".codex-chat-stream") ?? contentEl;
  const children = Array.from(streamEl.children);
  for (const child of children) {
    if (!(child instanceof HTMLElement)) continue;
    const rect = child.getBoundingClientRect();
    if (rect.bottom > containerTop + 4) {
      return {
        element: child,
        offsetFromViewportTop: rect.top - containerTop,
      };
    }
  }
  return null;
}

interface StickToBottomListenerParams {
  contentEl: HTMLElement;
  container: HTMLElement;
  autoFollowRef: RefObject<boolean>;
  programmaticScrollRef: MutableRefObject<boolean>;
  markProgrammaticScroll: () => void;
  setAutoFollow: (next: boolean) => void;
  scheduleScrollToBottom: () => void;
}

function attachStickToBottomListeners({
  contentEl,
  container,
  autoFollowRef,
  programmaticScrollRef,
  markProgrammaticScroll,
  setAutoFollow,
  scheduleScrollToBottom,
}: StickToBottomListenerParams): () => void {
  let userInteractedAt = 0;
  let isPointerDown = false;
  let lastClientWidth = container.clientWidth;
  let readingAnchor: ScrollAnchorSnapshot | null = null;

  const markUserInteraction = () => {
    userInteractedAt = Date.now();
    programmaticScrollRef.current = false;
  };

  const handlePointerDown = () => {
    isPointerDown = true;
    markUserInteraction();
  };

  const handlePointerUp = () => {
    if (!isPointerDown) return;
    isPointerDown = false;
    userInteractedAt = Date.now();
  };

  const handleKeyDown = (event: KeyboardEvent) => {
    if (!isEditableTarget(event.target) && SCROLL_KEYS.has(event.key)) {
      markUserInteraction();
    }
  };

  const handleScroll = () => {
    if (programmaticScrollRef.current) return;
    if (isContainerNearBottom(container)) {
      readingAnchor = null;
      if (!autoFollowRef.current) setAutoFollow(true);
      return;
    }
    const hasRecentInteraction =
      isPointerDown || Date.now() - userInteractedAt < USER_INTERACTION_WINDOW_MS;
    if (hasRecentInteraction && autoFollowRef.current) {
      setAutoFollow(false);
    }
    if (!autoFollowRef.current || hasRecentInteraction) {
      readingAnchor = captureTopVisibleAnchor(contentEl, container);
    }
  };

  container.addEventListener("scroll", handleScroll, { passive: true });
  container.addEventListener("wheel", markUserInteraction, { passive: true });
  container.addEventListener("touchmove", markUserInteraction, { passive: true });
  container.addEventListener("pointerdown", handlePointerDown, { passive: true });
  window.addEventListener("pointerup", handlePointerUp, { passive: true });
  window.addEventListener("pointercancel", handlePointerUp, { passive: true });
  window.addEventListener("keydown", handleKeyDown, { passive: true });

  let resizeObserver: ResizeObserver | null = null;
  if (typeof ResizeObserver !== "undefined") {
    resizeObserver = new ResizeObserver(() => {
      if (autoFollowRef.current) {
        lastClientWidth = container.clientWidth;
        scheduleScrollToBottom();
        return;
      }
      const nextWidth = container.clientWidth;
      if (nextWidth !== lastClientWidth) {
        lastClientWidth = nextWidth;
        if (readingAnchor && readingAnchor.element.isConnected) {
          const containerTop = container.getBoundingClientRect().top;
          const currentTop =
            readingAnchor.element.getBoundingClientRect().top - containerTop;
          const delta = currentTop - readingAnchor.offsetFromViewportTop;
          if (Math.abs(delta) > 1) {
            markProgrammaticScroll();
            container.scrollTop += delta;
          }
        } else {
          markProgrammaticScroll();
        }
      }
    });
    resizeObserver.observe(contentEl);
    resizeObserver.observe(container);
  }

  return () => {
    container.removeEventListener("scroll", handleScroll);
    container.removeEventListener("wheel", markUserInteraction);
    container.removeEventListener("touchmove", markUserInteraction);
    container.removeEventListener("pointerdown", handlePointerDown);
    window.removeEventListener("pointerup", handlePointerUp);
    window.removeEventListener("pointercancel", handlePointerUp);
    window.removeEventListener("keydown", handleKeyDown);
    resizeObserver?.disconnect();
  };
}

function useProgrammaticScrollFlag() {
  const programmaticClearRafRef = useRef<number | null>(null);
  const programmaticScrollRef = useRef(false);

  const cancelClearProgrammaticRaf = useCallback(() => {
    if (programmaticClearRafRef.current !== null) {
      window.cancelAnimationFrame(programmaticClearRafRef.current);
      programmaticClearRafRef.current = null;
    }
  }, []);

  const markProgrammaticScroll = useCallback(() => {
    programmaticScrollRef.current = true;
    cancelClearProgrammaticRaf();
    // ブラウザが非同期に発火する scroll イベントをやり過ごすため2フレーム後に解除する
    programmaticClearRafRef.current = window.requestAnimationFrame(() => {
      programmaticClearRafRef.current = window.requestAnimationFrame(() => {
        programmaticClearRafRef.current = null;
        programmaticScrollRef.current = false;
      });
    });
  }, [cancelClearProgrammaticRaf]);

  return { programmaticScrollRef, markProgrammaticScroll, cancelClearProgrammaticRaf };
}

/**
 * チャットタイムラインの最下部追従を管理するフック。
 * コンテンツやコンテナのリサイズ（画像読込・コンポーザー高さ確定・遅延描画）に追従し、
 * ユーザー操作で上にスクロールしたときだけ追従を解除する。
 */
export function useStickToBottom({
  contentRef,
  containerSelector,
  followDependencies,
}: UseStickToBottomOptions): UseStickToBottomResult {
  const [autoFollow, setAutoFollowState] = useState(true);
  const autoFollowRef = useRef(true);
  const autoScrollRafRef = useRef<number | null>(null);
  const { programmaticScrollRef, markProgrammaticScroll, cancelClearProgrammaticRaf } =
    useProgrammaticScrollFlag();

  const setAutoFollow = useCallback((next: boolean) => {
    autoFollowRef.current = next;
    setAutoFollowState(next);
  }, []);

  const pinToBottomNow = useCallback(
    (container: HTMLElement) => {
      markProgrammaticScroll();
      container.scrollTop = container.scrollHeight;
    },
    [markProgrammaticScroll],
  );

  const scheduleScrollToBottom = useCallback(() => {
    const container = getScrollContainer(contentRef.current, containerSelector);
    if (!autoFollowRef.current || !container || autoScrollRafRef.current !== null) return;
    autoScrollRafRef.current = window.requestAnimationFrame(() => {
      autoScrollRafRef.current = null;
      if (!autoFollowRef.current) return;
      const currentContainer = getScrollContainer(contentRef.current, containerSelector);
      if (currentContainer) pinToBottomNow(currentContainer);
    });
  }, [containerSelector, contentRef, pinToBottomNow]);

  useEffect(() => {
    if (autoFollowRef.current) scheduleScrollToBottom();
  }, [scheduleScrollToBottom, ...followDependencies]);

  useEffect(() => {
    const contentEl = contentRef.current;
    const container = getScrollContainer(contentEl, containerSelector);
    if (!contentEl || !container) return;

    const detach = attachStickToBottomListeners({
      contentEl,
      container,
      autoFollowRef,
      programmaticScrollRef,
      markProgrammaticScroll,
      setAutoFollow,
      scheduleScrollToBottom,
    });

    return () => {
      detach();
      if (autoScrollRafRef.current !== null) {
        window.cancelAnimationFrame(autoScrollRafRef.current);
        autoScrollRafRef.current = null;
      }
      cancelClearProgrammaticRaf();
    };
  }, [cancelClearProgrammaticRaf, containerSelector, contentRef, markProgrammaticScroll, programmaticScrollRef, scheduleScrollToBottom, setAutoFollow]);

  const jumpToBottom = useCallback(() => {
    setAutoFollow(true);
    const container = getScrollContainer(contentRef.current, containerSelector);
    if (container) pinToBottomNow(container);
  }, [containerSelector, contentRef, pinToBottomNow, setAutoFollow]);

  const preserveScrollOnPrepend = useCallback(
    (applyUpdate: () => void) => {
      const container = getScrollContainer(contentRef.current, containerSelector);
      const prevHeight = container?.scrollHeight ?? 0;
      const prevTop = container?.scrollTop ?? 0;
      setAutoFollow(false);
      applyUpdate();
      if (!container) return;
      window.requestAnimationFrame(() => {
        const delta = container.scrollHeight - prevHeight;
        if (delta > 0) {
          markProgrammaticScroll();
          container.scrollTop = prevTop + delta;
        }
      });
    },
    [containerSelector, contentRef, markProgrammaticScroll, setAutoFollow],
  );

  return { autoFollow, jumpToBottom, preserveScrollOnPrepend };
}
