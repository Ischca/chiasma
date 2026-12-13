import { expect, test } from "bun:test";
import { computeFlyoutPosition } from "../src/lib/flyoutPosition";

test("opens on the left when wide viewport has ample room", () => {
  const pos = computeFlyoutPosition({
    popoverRect: { left: 805, right: 1161, top: 268, bottom: 828, width: 356, height: 560 },
    preferredTop: 348,
    flyoutWidth: 260,
    flyoutHeight: 383,
    viewportWidth: 1900,
    viewportHeight: 900,
  });
  expect(pos).toEqual({ top: 348, left: 539, placement: "left" });
});

test("keeps left placement inside viewport at 1360px when viewport has room", () => {
  const pos = computeFlyoutPosition({
    popoverRect: { left: 403, right: 759, top: 268, bottom: 828, width: 356, height: 560 },
    preferredTop: 348,
    flyoutWidth: 260,
    flyoutHeight: 383,
    viewportWidth: 1360,
    viewportHeight: 900,
  });
  expect(pos).toEqual({ top: 348, left: 137, placement: "left" });
});

test("flips to the right when left side lacks room for the flyout", () => {
  const pos = computeFlyoutPosition({
    popoverRect: { left: 220, right: 576, top: 268, bottom: 828, width: 356, height: 560 },
    preferredTop: 348,
    flyoutWidth: 260,
    flyoutHeight: 383,
    viewportWidth: 1024,
    viewportHeight: 900,
  });
  expect(pos).toEqual({ top: 348, left: 582, placement: "right" });
});

test("flips wider orchestrator flyout to the right when left space is insufficient", () => {
  const pos = computeFlyoutPosition({
    popoverRect: { left: 280, right: 636, top: 268, bottom: 828, width: 356, height: 560 },
    preferredTop: 311,
    flyoutWidth: 304,
    flyoutHeight: 326,
    viewportWidth: 1200,
    viewportHeight: 900,
  });
  expect(pos).toEqual({ top: 311, left: 642, placement: "right" });
});

test("clamps inside viewport when neither side has full room", () => {
  const pos = computeFlyoutPosition({
    popoverRect: { left: 120, right: 476, top: 100, bottom: 660, width: 356, height: 560 },
    preferredTop: 550,
    flyoutWidth: 260,
    flyoutHeight: 400,
    viewportWidth: 640,
    viewportHeight: 720,
  });
  expect(pos.placement).toBe("right");
  expect(pos.left).toBe(368);
  expect(pos.left + 260).toBeLessThanOrEqual(640 - 12);
  expect(pos.top).toBe(308);
  expect(pos.top + 400).toBeLessThanOrEqual(720 - 12);
});
