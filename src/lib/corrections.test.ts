import test from "node:test";
import assert from "node:assert/strict";
import {
  applySelectionReplacement,
  buildSentenceCards,
  initialCorrectionStates,
  mergeDecisionStates,
  resolveOutput,
} from "./corrections.ts";
import type { Correction, CorrectionState, SentenceGroup } from "./types.ts";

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

test("buildSentenceCards groups multi-edit sentences and updates live afterText", () => {
  const source = "😀 Tiths is a sentince. Keep this.";
  // 😀 is 2 UTF-16 code units. "Tiths" = [3, 8], "sentince" = [14, 22].
  const corrections: Correction[] = [
    { ...correction("h1", 3, 8, "Tiths", "This"), category: "spelling", severity: "medium" },
    { ...correction("h2", 14, 22, "sentince", "sentence"), category: "spelling", severity: "medium" },
  ];
  const groups: SentenceGroup[] = [
    {
      id: "sent-1",
      origStart: 0,
      origEnd: 23,
      orig: "😀 Tiths is a sentince.",
      correctionIds: ["h1", "h2"],
    },
  ];

  const allPending = buildSentenceCards(source, corrections, groups, {
    h1: "pending",
    h2: "pending",
  });
  assert.equal(allPending.length, 1);
  assert.equal(allPending[0].state, "pending");
  assert.equal(allPending[0].beforeText, "😀 Tiths is a sentince.");
  assert.equal(allPending[0].afterText, "😀 This is a sentence.");

  const mixed = buildSentenceCards(source, corrections, groups, {
    h1: "accepted",
    h2: "rejected",
  });
  assert.equal(mixed[0].state, "mixed");
  assert.equal(mixed[0].afterText, "😀 This is a sentince.");

  // Fallback when groups is empty produces one card per hunk.
  const fallback = buildSentenceCards(source, corrections, [], {
    h1: "pending",
    h2: "pending",
  });
  assert.equal(fallback.length, 2);
});

test("applySelectionReplacement splices corrected selection back cleanly", () => {
  const full = "First para.\n\n😀 Teh middle.\n\nLast para.";
  const from = full.indexOf("😀");
  const to = from + "😀 Teh middle.".length;
  assert.equal(
    applySelectionReplacement(full, from, to, "😀 The middle."),
    "First para.\n\n😀 The middle.\n\nLast para.",
  );
});
