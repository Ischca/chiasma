import type React from "react";

/**
 * `compositionend` 直後に WKWebView 等が `isComposing = false` かつ通常の `Enter` として
 * 発火する確定キーイベントを誤送信・誤確定とみなさないための猶予時間（ms）。
 */
export const IME_COMPOSITION_END_GRACE_MS = 50;

export type KeyboardLikeEvent =
  | Pick<KeyboardEvent, "isComposing" | "key" | "keyCode">
  | React.KeyboardEvent;

let lastCompositionEndAt = Number.NEGATIVE_INFINITY;
let compositionListenerInstalled = false;

function getNow(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}

/**
 * `compositionend` 発生時刻を記録する。
 * グローバル capture リスナーから自動記録されるほか、単体テストからも明示的に呼び出せる。
 */
export function markImeCompositionEnd(now: number = getNow()): void {
  lastCompositionEndAt = now;
}

/**
 * 単体テスト用に `compositionend` 記録状態を初期化する。
 */
export function resetImeCompositionTracking(): void {
  lastCompositionEndAt = Number.NEGATIVE_INFINITY;
}

/**
 * モジュール読み込み時に `document` へ capture フェーズの `compositionend` リスナーを1度だけ登録し、
 * 個別コンポーネントの実装漏れがあっても直後の `Enter` を確実に検知できるようにする。
 */
export function ensureGlobalImeCompositionListener(): void {
  if (compositionListenerInstalled || typeof document === "undefined") {
    return;
  }
  compositionListenerInstalled = true;
  document.addEventListener(
    "compositionend",
    () => {
      markImeCompositionEnd();
    },
    true
  );
}

ensureGlobalImeCompositionListener();

/**
 * IME 変換中（または WKWebView 等の変換確定直後）のキーボードイベントかどうかを判定する。
 */
export function isImeComposingEvent(
  e: KeyboardLikeEvent,
  now: number = getNow()
): boolean {
  const native = "nativeEvent" in e ? e.nativeEvent : e;
  if (
    native.isComposing ||
    e.key === "Process" ||
    native.key === "Process" ||
    // eslint-disable-next-line @typescript-eslint/no-deprecated -- WKWebView等でIME変換中・確定時にisComposing=falseかつkeyCode=229が届くケースを検知するため必須
    e.keyCode === 229 ||
    // eslint-disable-next-line @typescript-eslint/no-deprecated -- WKWebView等でIME変換中・確定時にisComposing=falseかつkeyCode=229が届くケースを検知するため必須
    native.keyCode === 229
  ) {
    return true;
  }
  if (e.key === "Enter" || native.key === "Enter") {
    const elapsed = now - lastCompositionEndAt;
    if (elapsed >= 0 && elapsed <= IME_COMPOSITION_END_GRACE_MS) {
      return true;
    }
  }
  return false;
}
