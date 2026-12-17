import { useEffect, useRef } from "react";
import type React from "react";
import { isImeComposingEvent } from "./ime";

export interface UseDismissPopoverOptions {
  ignoreSelector?: string | undefined;
  preserveNonEmptyInputOnEscape?: boolean | undefined;
}

/**
 * Dismisses a floating popover when the user presses Escape or clicks/taps
 * outside all registered container refs (unless the target matches `ignoreSelector`).
 */
export function useDismissPopover(
  isOpen: boolean,
  refs: Array<React.RefObject<HTMLElement | null>>,
  onDismiss: () => void,
  ignoreSelectorOrOptions?: string | UseDismissPopoverOptions
): void {
  const refsRef = useRef(refs);
  refsRef.current = refs;

  const onDismissRef = useRef(onDismiss);
  onDismissRef.current = onDismiss;

  const resolvedOptions: UseDismissPopoverOptions =
    typeof ignoreSelectorOrOptions === "string"
      ? { ignoreSelector: ignoreSelectorOrOptions }
      : (ignoreSelectorOrOptions ?? {});

  const ignoreSelectorRef = useRef(resolvedOptions.ignoreSelector);
  ignoreSelectorRef.current = resolvedOptions.ignoreSelector;

  const preserveNonEmptyInputRef = useRef(Boolean(resolvedOptions.preserveNonEmptyInputOnEscape));
  preserveNonEmptyInputRef.current = Boolean(resolvedOptions.preserveNonEmptyInputOnEscape);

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
      const target = event.target;
      if (
        preserveNonEmptyInputRef.current &&
        target instanceof HTMLInputElement &&
        target.value.length > 0 &&
        refsRef.current.some((ref) => Boolean(ref.current?.contains(target)))
      ) {
        return;
      }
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
