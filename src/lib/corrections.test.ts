import test from "node:test";
import assert from "node:assert/strict";
import {
  initialCorrectionStates,
  mergeDecisionStates,
  resolveOutput,
} from "./corrections.ts";
import type { Correction, CorrectionState } from "./types.ts";

function correction(
  id: string,
  origStart: number,
  origEnd: number,
  orig: string,
  replacement: string,
  optional = false,
): Correction {
  return {
    id,
    origStart,
    origEnd,
    orig,
    replacement,
    category: "style",
    severity: "low",
    explanation: null,
    suggestions: [],
    needsReview: false,
    optional,
    warnings: [],
  };
}

test("optional corrections start rejected and others start pending", () => {
  const states = initialCorrectionStates([
    correction("c1", 0, 5, "teh", "the"),
    correction("c2", 6, 11, "very", "", true),
  ]);
  assert.deepEqual(states, { c1: "pending", c2: "rejected" });
});

test("rejected optional corrections keep the original until accepted", () => {
  const original = "It is very good.";
  const corrections = [correction("c1", 6, 11, "very ", "", true)];
  const states = initialCorrectionStates(corrections);
  assert.equal(resolveOutput(original, corrections, states), original);

  states.c1 = "accepted";
  assert.equal(resolveOutput(original, corrections, states), "It is good.");
});

test("decision updates reject pending optional cards but keep user choices", () => {
  const states: Record<string, CorrectionState> = {
    c1: "pending",
    c2: "accepted",
    c3: "pending",
  };
  const merged = mergeDecisionStates(states, [
    correction("c1", 0, 3, "teh", "the", true),
    correction("c2", 4, 7, "bad", "good", true),
    correction("c3", 8, 11, "zip", "zap"),
    correction("c4", 12, 15, "wut", "what", true),
  ]);
  assert.deepEqual(merged, {
    c1: "rejected",
    c2: "accepted",
    c3: "pending",
    c4: "rejected",
  });
});

test("unchecked corrections stay applied after a decision update", () => {
  const original = "teh cat";
  const corrections = [
    correction("checked", 0, 3, "teh", "the"),
    correction("unchecked", 4, 7, "cat", "dog"),
  ];
  const states = initialCorrectionStates(corrections);
  const merged = mergeDecisionStates(states, [
    correction("checked", 0, 3, "teh", "the", true),
    correction("unchecked", 4, 7, "cat", "dog"),
  ]);
  assert.equal(merged.checked, "rejected");
  assert.equal(merged.unchecked, "pending");
  assert.equal(resolveOutput(original, corrections, merged), "teh dog");
});
