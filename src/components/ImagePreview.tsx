import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { isImeComposingEvent } from "../lib/ime";

function handlePreviewTabKey(event: KeyboardEvent, container: HTMLElement | null) {
  const buttons = Array.from(
    container?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") || []
  );
  const first = buttons[0];
  const last = buttons[buttons.length - 1];
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last?.focus();
  }
  if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first?.focus();
  }
}

function getZoomKeyTarget(key: string, currentZoom: number): number | null {
  if (key === "0") return 1;
  if (key === "-") return currentZoom * 0.8;
  if (key === "+" || key === "=") return currentZoom * 1.25;
  return null;
}

export function ImagePreview({
  src,
  name,
  onClose,
}: {
  src: string;
  name: string;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLElement>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const drag = useRef<{ x: number; y: number; left: number; top: number }>();
  const imagePointer = useRef(false);
  const [zoom, setZoom] = useState(1);
  const [natural, setNatural] = useState({ width: 0, height: 0 });
  const [bounds, setBounds] = useState({ width: 0, height: 0 });
  const [failed, setFailed] = useState(false);

  const fit =
    natural.width && bounds.width
      ? Math.min(
          1,
          Math.max(1, bounds.width - 48) / natural.width,
          Math.max(1, bounds.height - 48) / natural.height
        )
      : 1;
  const scale = fit * zoom;

  const zoomTo = (next: number) => {
    const value = Math.max(0.25, Math.min(8, next));
    const element = viewport.current;
    const factor = value / zoom;
    const left = element
      ? (element.scrollLeft + element.clientWidth / 2) * factor -
        element.clientWidth / 2
      : 0;
    const top = element
      ? (element.scrollTop + element.clientHeight / 2) * factor -
        element.clientHeight / 2
      : 0;
    setZoom(value);
    requestAnimationFrame(() => {
      if (element) {
        element.scrollLeft = left;
        element.scrollTop = top;
      }
    });
  };
  const zoomRef = useRef(zoomTo);
  zoomRef.current = zoomTo;
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const valueRef = useRef(zoom);
  valueRef.current = zoom;

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    close.current?.focus();
    window.dispatchEvent(
      new CustomEvent("chiasma-image-preview", { detail: { open: true } })
    );
    const keydown = (event: KeyboardEvent) => {
      if (isImeComposingEvent(event)) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        closeRef.current();
        return;
      }
      const nextZoom = getZoomKeyTarget(event.key, valueRef.current);
      if (nextZoom !== null) {
        event.preventDefault();
        event.stopImmediatePropagation();
        zoomRef.current(nextZoom);
        return;
      }
      if (event.key === "Tab") {
        handlePreviewTabKey(event, dialog.current);
      }
    };
    window.addEventListener("keydown", keydown, true);
    const element = viewport.current;
    const observer =
      element && typeof ResizeObserver !== "undefined"
        ? new ResizeObserver(() =>
            setBounds({
              width: element.clientWidth,
              height: element.clientHeight,
            })
          )
        : null;
    if (element && observer) observer.observe(element);
    const wheel = (event: WheelEvent) => {
      if (event.ctrlKey || event.metaKey) {
        event.preventDefault();
        zoomRef.current(valueRef.current * (event.deltaY < 0 ? 1.1 : 0.9));
      }
    };
    element?.addEventListener("wheel", wheel, { passive: false });
    return () => {
      window.removeEventListener("keydown", keydown, true);
      observer?.disconnect();
      element?.removeEventListener("wheel", wheel);
      window.dispatchEvent(
        new CustomEvent("chiasma-image-preview", { detail: { open: false } })
      );
      if (previous?.isConnected) previous.focus();
    };
  }, []);

  return createPortal(
    <section
      className="image-preview"
      ref={dialog}
      role="dialog"
      aria-modal="true"
      aria-label={`${name}のプレビュー`}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <header className="image-preview-toolbar">
        <span className="image-preview-name">{name}</span>
        <div className="image-preview-controls">
          <button
            type="button"
            aria-label="画像を縮小"
            disabled={zoom <= 0.25}
            onClick={() => zoomTo(zoom / 1.25)}
          >
            <svg viewBox="0 0 20 20">
              <path d="M4 10h12" />
            </svg>
          </button>
          <span className="image-preview-scale" aria-live="polite">
            {Math.round(scale * 100)}%
          </span>
          <button
            type="button"
            aria-label="画像を拡大"
            disabled={zoom >= 8}
            onClick={() => zoomTo(zoom * 1.25)}
          >
            <svg viewBox="0 0 20 20">
              <path d="M10 4v12M4 10h12" />
            </svg>
          </button>
          <button type="button" onClick={() => zoomTo(1)}>
            画面に合わせる
          </button>
          <button
            ref={close}
            type="button"
            className="image-preview-close"
            aria-label="画像を閉じる"
            title="閉じる (Esc)"
            onClick={onClose}
          >
            <svg viewBox="0 0 20 20">
              <path d="m5 5 10 10M15 5 5 15" />
            </svg>
          </button>
        </div>
      </header>
      <div
        className="image-preview-viewport"
        ref={viewport}
        onClick={(event) => {
          if (event.target === event.currentTarget && !imagePointer.current) {
            onClose();
          }
        }}
        onPointerDown={(event) => {
          imagePointer.current =
            event.target instanceof Element && event.target.tagName === "IMG";
          if (event.button !== 0 || !imagePointer.current) return;
          event.preventDefault();
          drag.current = {
            x: event.clientX,
            y: event.clientY,
            left: event.currentTarget.scrollLeft,
            top: event.currentTarget.scrollTop,
          };
          event.currentTarget.setPointerCapture(event.pointerId);
        }}
        onPointerMove={(event) => {
          if (drag.current) {
            event.currentTarget.scrollLeft =
              drag.current.left - event.clientX + drag.current.x;
            event.currentTarget.scrollTop =
              drag.current.top - event.clientY + drag.current.y;
          }
        }}
        onPointerUp={(event) => {
          drag.current = undefined;
          if (event.currentTarget.hasPointerCapture(event.pointerId)) {
            event.currentTarget.releasePointerCapture(event.pointerId);
          }
        }}
        onPointerCancel={() => {
          drag.current = undefined;
        }}
      >
        <div
          className="image-preview-canvas"
          style={{
            width: Math.max(bounds.width, natural.width * scale + 48),
            height: Math.max(bounds.height, natural.height * scale + 48),
          }}
          onClick={(event) => {
            if (event.target === event.currentTarget && !imagePointer.current) {
              onClose();
            }
          }}
        >
          {!natural.width && !failed && (
            <span className="image-preview-message" role="status">
              画像を読み込み中…
            </span>
          )}
          {failed ? (
            <p className="image-preview-message" role="alert">
              画像を読み込めませんでした
            </p>
          ) : (
            <img
              src={src}
              alt={name}
              draggable={false}
              style={{
                width: natural.width ? natural.width * scale : undefined,
                height: natural.height ? natural.height * scale : undefined,
              }}
              onLoad={(event) =>
                setNatural({
                  width: event.currentTarget.naturalWidth,
                  height: event.currentTarget.naturalHeight,
                })
              }
              onError={() => setFailed(true)}
              onClick={(event) => event.stopPropagation()}
            />
          )}
        </div>
      </div>
    </section>,
    document.body
  );
}
