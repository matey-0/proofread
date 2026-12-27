export const MIN_SPLIT = 25;
export const MAX_SPLIT = 75;

/** Split position the divider snaps to. */
export const SNAP_SPLIT = 50;

/** How far from the snap point (in percent) the divider magnetically snaps. */
export const SNAP_RADIUS = 3;

export function clampSplit(value: number): number {
  return Math.min(MAX_SPLIT, Math.max(MIN_SPLIT, value));
}

/**
 * Snaps a split percentage to 50 when within SNAP_RADIUS of the halfway
 * point, otherwise clamps it to [MIN_SPLIT, MAX_SPLIT].
 */
export function snapSplit(value: number): number {
  const clamped = clampSplit(value);
  return Math.abs(clamped - SNAP_SPLIT) <= SNAP_RADIUS
    ? SNAP_SPLIT
    : clamped;
}