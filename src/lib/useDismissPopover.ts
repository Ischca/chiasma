import { useEffect, useRef } from "react";
import type React from "react";
import { isImeComposingEvent } from "./ime";

/**
 * Dismisses a floating popover when the user presses Escape or clicks/taps
 * outside all registered container refs (unless the target matches `ignoreSelector`).
 */
export function useDismissPopover(
  isOpen: boolean,
  refs: Array<React.RefObject<HTMLElement | null>>,
  onDismiss: () => void,
  ignoreSelector?: string
): void {
  const refsRef = useRef(refs);
  refsRef.current = refs;

  const onDismissRef = useRef(onDismiss);
  onDismissRef.current = onDismiss;

  const ignoreSelectorRef = useRef(ignoreSelector);
  ignoreSelectorRef.current = ignoreSelector;

  useEffect(() => {
    if (!isOpen) return;

    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;

      const selector = ignoreSelectorRef.current;
      if (selector && target instanceof Element && target.closest(selector)) {
        return;
      }

      const isInside = refsRef.current.some((ref) =>
        Boolean(ref.current?.contains(target))
      );
      if (!isInside) {
        onDismissRef.current();
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || isImeComposingEvent(event)) return;
      event.preventDefault();
      event.stopPropagation();
      event.stopImmediatePropagation();
      onDismissRef.current();
    };

    document.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown, true);

    return () => {
      document.removeEventListener("pointerdown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [isOpen]);
}
