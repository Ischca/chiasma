import { beforeEach, describe, expect, it } from "bun:test";
import {
  IME_COMPOSITION_END_GRACE_MS,
  isImeComposingEvent,
  markImeCompositionEnd,
  resetImeCompositionTracking,
} from "../src/lib/ime";

describe("isImeComposingEvent", () => {
  beforeEach(() => {
    resetImeCompositionTracking();
  });

  it("returns true when isComposing is true", () => {
    expect(
      isImeComposingEvent({
        isComposing: true,
        key: "Enter",
        keyCode: 13,
      })
    ).toBe(true);
  });

  it("returns true when keyCode is 229 (WKWebView/IME composing keyCode)", () => {
    expect(
      isImeComposingEvent({
        isComposing: false,
        key: "Enter",
        keyCode: 229,
      })
    ).toBe(true);
  });

  it("returns true when key is Process", () => {
    expect(
      isImeComposingEvent({
        isComposing: false,
        key: "Process",
        keyCode: 229,
      })
    ).toBe(true);
  });

  it("returns true for Enter immediately after compositionend within grace window", () => {
    markImeCompositionEnd(1000);
    expect(
      isImeComposingEvent(
        {
          isComposing: false,
          key: "Enter",
          keyCode: 13,
        },
        1000
      )
    ).toBe(true);
    expect(
      isImeComposingEvent(
        {
          isComposing: false,
          key: "Enter",
          keyCode: 13,
        },
        1000 + IME_COMPOSITION_END_GRACE_MS
      )
    ).toBe(true);
  });

  it("returns false for normal Enter when not composing and outside grace window", () => {
    markImeCompositionEnd(1000);
    expect(
      isImeComposingEvent(
        {
          isComposing: false,
          key: "Enter",
          keyCode: 13,
        },
        1000 + IME_COMPOSITION_END_GRACE_MS + 1
      )
    ).toBe(false);

    resetImeCompositionTracking();
    expect(
      isImeComposingEvent({
        isComposing: false,
        key: "Enter",
        keyCode: 13,
      })
    ).toBe(false);
  });
});
