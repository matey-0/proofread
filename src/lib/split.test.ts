import test from "node:test";
import assert from "node:assert/strict";
import {
  MAX_SPLIT,
  MIN_SPLIT,
  SNAP_RADIUS,
  SNAP_SPLIT,
  clampSplit,
  snapSplit,
} from "./split.ts";

test("clampSplit bounds values to [MIN_SPLIT, MAX_SPLIT]", () => {
  assert.equal(clampSplit(50), 50);
  assert.equal(clampSplit(10), MIN_SPLIT);
  assert.equal(clampSplit(99), MAX_SPLIT);
});

test("snapSplit snaps values near the halfway point to 50", () => {
  assert.equal(snapSplit(47.4), SNAP_SPLIT);
  assert.equal(snapSplit(50), SNAP_SPLIT);
  assert.equal(snapSplit(52.6), SNAP_SPLIT);
  assert.equal(snapSplit(50 - SNAP_RADIUS), SNAP_SPLIT);
  assert.equal(snapSplit(50 + SNAP_RADIUS), SNAP_SPLIT);
});

test("snapSplit leaves values outside the snap radius unchanged", () => {
  assert.equal(snapSplit(30), 30);
  assert.equal(snapSplit(70), 70);
  assert.equal(snapSplit(50 - SNAP_RADIUS - 0.1), 46.9);
  assert.equal(snapSplit(50 + SNAP_RADIUS + 0.1), 53.1);
});

test("snapSplit clamps out-of-range values", () => {
  assert.equal(snapSplit(5), MIN_SPLIT);
  assert.equal(snapSplit(120), MAX_SPLIT);
});