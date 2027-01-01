import test from "node:test";
import assert from "node:assert/strict";
import {
  applyAlternativeReplacement,
  applySelectionReplacement,
  buildSentenceCards,
  dictionaryCandidateFor,
  initialCorrectionStates,
  isFlaggedCard,
  mergeDecisionStates,
  resolveOutput,
  updateCorrectionReplacement,
} from "./corrections.ts";
import type { Correction, CorrectionState, SentenceGroup } from "./types.ts";

function correction(
  id: string,
  origStart: number,
  origEnd: number,
  orig: string,
  replacement: string,
  optional = false,
  extras: Partial<Correction> = {},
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
    protected: false,
    protectedReason: null,
    guardRejected: false,
    warnings: [],
    alternative: null,
    ...extras,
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

test("protected and guard-rejected edits start rejected while informational warnings stay pending", () => {
  const corrections = [
    correction("prot", 0, 5, "color", "colour", false, {
      protected: true,
      protectedReason: "Inside a direct quotation",
    }),
    correction("guard", 6, 12, "simply", ", as", false, {
      guardRejected: true,
      warnings: ["Introduces a repeated word (“as, as”)."],
    }),
    correction("info", 13, 17, "very", "quite", false, {
      guardRejected: false,
      warnings: ["Consider removing 'quite'."],
    }),
  ];

  const states = initialCorrectionStates(corrections);
  assert.deepEqual(states, {
    prot: "rejected",
    guard: "rejected",
    info: "pending",
  });

  // If the user manually undoes a protected or guard-rejected card back to
  // pending, a late decision update must not re-reject it unless optional.
  const afterUndo: Record<string, CorrectionState> = {
    ...states,
    prot: "pending",
    guard: "pending",
  };
  const merged = mergeDecisionStates(afterUndo, [
    corrections[0],
    corrections[1],
    { ...corrections[2], optional: true },
  ]);
  assert.deepEqual(merged, {
    prot: "pending",
    guard: "pending",
    info: "rejected",
  });

  const cards = buildSentenceCards(
    "color simply very",
    corrections,
    [
      {
        id: "sent-1",
        origStart: 0,
        origEnd: 17,
        orig: "color simply very",
        correctionIds: ["prot", "guard", "info"],
      },
    ],
    states,
  );
  assert.equal(cards.length, 1);
  assert.equal(cards[0].protected, true);
  assert.deepEqual(cards[0].protectedReasons, ["Inside a direct quotation"]);
  assert.equal(cards[0].guardRejected, true);
  assert.equal(cards[0].warnings.length, 2);
});

test("dictionaryCandidateFor returns clean single words for spelling and proper-noun cards only", () => {
  assert.equal(
    dictionaryCandidateFor(
      correction("s1", 0, 7, "Obatzda", "cheese", false, {
        category: "spelling",
      }),
    ),
    "Obatzda",
  );
  assert.equal(
    dictionaryCandidateFor(
      correction("p1", 0, 7, "“Grgić,”", "Grgic", false, {
        category: "style",
        protected: true,
        protectedReason: "Touches a proper noun or diacritic",
      }),
    ),
    "Grgić",
  );
  // Multi-word spans and non-spelling/non-proper-noun edits are not dictionary candidates.
  assert.equal(
    dictionaryCandidateFor(
      correction("m1", 0, 10, "two words", "one", false, {
        category: "spelling",
      }),
    ),
    null,
  );
  assert.equal(
    dictionaryCandidateFor(
      correction("st1", 0, 4, "very", "quite", false, {
        category: "style",
      }),
    ),
    null,
  );
});

test("applyAlternativeReplacement swaps competing edits reversibly and keeps missed errors intact", () => {
  const competing = correction("h1", 10, 19, "sentincel", "sentinel", false, {
    category: "spelling",
    alternative: {
      replacement: "sentence",
      source: "Harper",
      reason: "Harper: Did you mean `sentence`?",
    },
  });
  const first = applyAlternativeReplacement([competing], "h1");
  assert.equal(first.applied, true);
  assert.equal(first.rememberedSource, "Harper");
  assert.equal(first.corrections[0].replacement, "sentence");
  assert.equal(first.corrections[0].alternative?.source, "Model");
  assert.equal(first.corrections[0].alternative?.replacement, "sentinel");

  // Flipping back restores the model edit and preserves Harper as the alternative source.
  const back = applyAlternativeReplacement(
    first.corrections,
    "h1",
    first.rememberedSource,
  );
  assert.equal(back.applied, true);
  assert.equal(back.corrections[0].replacement, "sentinel");
  assert.equal(back.corrections[0].alternative?.source, "Harper");
  assert.equal(back.corrections[0].alternative?.replacement, "sentence");

  // Trigger 1 (missed error) keeps replacement identical so accepting applies it cleanly.
  const missed = correction("adj-1", 8, 12, "meat", "meet", true, {
    category: "grammar",
    alternative: {
      replacement: "meet",
      source: "Harper",
      reason: "Harper: Did you mean `meet`?",
    },
  });
  const appliedMissed = applyAlternativeReplacement([missed], "adj-1");
  assert.equal(appliedMissed.applied, true);
  assert.equal(appliedMissed.corrections[0].replacement, "meet");
});

test("isFlaggedCard identifies protected, guard, optional, alternative and warning cards", () => {
  const source = "One two three four five six.";
  const corrections = [
    correction("plain", 0, 3, "One", "1"),
    correction("prot", 4, 7, "two", "2", false, { protected: true, protectedReason: "Inside code" }),
    correction("guard", 8, 13, "three", "3", false, { guardRejected: true }),
    correction("opt", 14, 18, "four", "4", true),
    correction("alt", 19, 23, "five", "5", false, {
      alternative: { replacement: "V", source: "Harper", reason: null },
    }),
    correction("warn", 24, 27, "six", "6", false, { warnings: ["Check meaning."] }),
  ];
  const cards = buildSentenceCards(source, corrections, [], initialCorrectionStates(corrections));
  assert.equal(isFlaggedCard(cards[0]), false);
  assert.equal(isFlaggedCard(cards[1]), true);
  assert.equal(isFlaggedCard(cards[2]), true);
  assert.equal(isFlaggedCard(cards[3]), true);
  assert.equal(isFlaggedCard(cards[4]), true);
  assert.equal(isFlaggedCard(cards[5]), true);
});

test("updateCorrectionReplacement updates suggestion while keeping reject-all byte-exact", () => {
  const original = "She moved later with the room.";
  const hunks = [correction("h1", 10, 20, "later with", "later in")];
  const updated = updateCorrectionReplacement(hunks, "h1", "later into");
  assert.equal(updated.changed, true);
  assert.equal(updated.corrections[0].origStart, 10);
  assert.equal(updated.corrections[0].origEnd, 20);
  assert.equal(
    resolveOutput(original, updated.corrections, { h1: "accepted" }),
    "She moved later into the room.",
  );
  assert.equal(
    resolveOutput(original, updated.corrections, { h1: "rejected" }),
    original,
  );

  // No-op edit leaves array reference untouched.
  const same = updateCorrectionReplacement(updated.corrections, "h1", "later into");
  assert.equal(same.changed, false);
});

test("CorrectionsTab keeps proposed replacement visible on rejected cards", async () => {
  const { readFileSync } = await import("node:fs");
  const source = readFileSync(
    new URL("../components/CorrectionsTab.svelte", import.meta.url),
    "utf8",
  );
  const afterRowMatch = source.match(
    /<p class="sentence-row after-row">[\s\S]*?<\/p>/,
  );
  assert.ok(afterRowMatch, "expected after-row markup in CorrectionsTab.svelte");
  assert.ok(
    afterRowMatch[0].includes("seg.correction.replacement"),
    "after-row must render the proposed replacement",
  );
  assert.ok(
    !afterRowMatch[0].includes("seg.correction.orig"),
    "after-row must not replace rejected suggestions with orig",
  );
});
