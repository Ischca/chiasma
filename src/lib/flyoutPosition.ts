export interface RectLike {
  left: number;
  right: number;
  top: number;
  bottom: number;
  width: number;
  height: number;
}

export type FlyoutPlacement = "left" | "right";

export interface FlyoutPositionInput {
  popoverRect: RectLike;
  preferredTop: number;
  flyoutWidth: number;
  flyoutHeight: number;
  viewportWidth: number;
  viewportHeight: number;
  gap?: number | undefined;
  margin?: number | undefined;
}

export interface FlyoutPositionResult {
  top: number;
  left: number;
  placement: FlyoutPlacement;
}

const DEFAULT_FLYOUT_GAP = 6;
const DEFAULT_VIEWPORT_MARGIN = 12;

export function computeFlyoutPosition(
  input: FlyoutPositionInput
): FlyoutPositionResult {
  const gap = input.gap ?? DEFAULT_FLYOUT_GAP;
  const margin = input.margin ?? DEFAULT_VIEWPORT_MARGIN;
  const {
    popoverRect,
    preferredTop,
    flyoutWidth,
    flyoutHeight,
    viewportWidth,
    viewportHeight,
  } = input;

  const effectiveWidth = Math.min(
    flyoutWidth,
    Math.max(0, viewportWidth - margin * 2)
  );
  const leftCandidate = popoverRect.left - gap - effectiveWidth;
  const rightCandidate = popoverRect.right + gap;
  const fitsLeft = leftCandidate >= margin;
  const fitsRight = rightCandidate + effectiveWidth <= viewportWidth - margin;

  let placement: FlyoutPlacement = "left";
  let rawLeft = leftCandidate;

  if (!fitsLeft) {
    const spaceLeft = popoverRect.left - margin;
    const spaceRight = viewportWidth - margin - popoverRect.right;
    if (fitsRight || spaceRight > spaceLeft) {
      placement = "right";
      rawLeft = rightCandidate;
    }
  }

  const maxLeft = Math.max(margin, viewportWidth - margin - effectiveWidth);
  const left = Math.round(Math.max(margin, Math.min(rawLeft, maxLeft)));

  const maxTop = Math.max(margin, viewportHeight - margin - flyoutHeight);
  const top = Math.round(Math.max(margin, Math.min(preferredTop, maxTop)));

  return { top, left, placement };
}
