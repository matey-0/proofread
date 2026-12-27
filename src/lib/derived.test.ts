import test from "node:test";
import assert from "node:assert/strict";
import {
  DerivedStash,
  emptyDerivedState,
  emptyOutput,
  isEmptyInput,
  snapshotDerivedState,
  type DerivedState,
  type OutputState,
} from "./derived.ts";
import type {
  Correction,
  LocalAnalysis,
  Statistics,
} from "./types.ts";

const statistics: Statistics = {
  words: 12,
  uniqueWords: 9,
  characters: 70,
  charactersWithoutSpaces: 58,
  sentences: 2,
  readTimeSeconds: 3,
  readingWpm: 238,
  averageWordsPerSentence: 6,
  shortSentences: 2,
  mediumSentences: 0,
  longSentences: 0,
  fleschKincaidGrade: 7.2,
  fleschReadingEase: 68.5,
  readabilityLabel: "Middle school",
  complexityScore: 32,
  vocabularyDiversityPercent: 75,
  averageCharsPerWordWithSpaces: 4.8,
  averageCharsPerWordWithoutSpaces: 4.1,
  paragraphs: 1,
  wordsPerParagraph: 12,
  sentencesPerParagraph: 2,
};

const corrections: Correction[] = [
  {
    id: "c1",
    origStart: 0,
    origEnd: 3,
    orig: "teh",
    replacement: "the",
    category: "spelling",
    severity: "medium",
    explanation: null,
    suggestions: [],
    needsReview: false,
    optional: false,
    warnings: [],
  },
  {
    id: "c2",
    origStart: 4,
    origEnd: 5,
    orig: "I",
    replacement: "I",
    category: "style",
    severity: "low",
    explanation: null,
    suggestions: [],
    needsReview: false,
    optional: false,
    warnings: [],
  },
];

const analysis: LocalAnalysis = {
  repetition: {
    words: [
      {
        word: "very",
        count: 3,
        occurrences: [{ start: 6, end: 10 }],
        severity: "low",
        verdict: null,
        reason: null,
      },
    ],
    phrases: [],
  },
  statistics,
  voice: {
    activePercent: 80,
    passivePercent: 20,
    activeSentences: 4,
    passiveSentences: 1,
    passiveConstructions: 1,
  },
};

/** A finished proofread plus everything derived from it. */
function doneDerived(sourceText: string): DerivedState {
  const output: OutputState = {
    ...emptyOutput(),
    status: "done",
    text: `${sourceText} (corrected)`,
    sourceText,
    corrections,
    addedWords: 2,
    removedWords: 1,
    correctionStates: { c1: "accepted", c2: "rejected" },
    selectedCorrectionId: "c1",
    runId: 7,
    model: "test-model",
    provider: "test-provider",
    firstTokenMs: 120,
    totalMs: 940,
  };
  return {
    ...emptyDerivedState(),
    output,
    outputView: "clean",
    analysis,
    originalStats: statistics,
    selectedRepetition: { kind: "word", text: "very", variants: ["very"] },
    styleState: {
      status: "done",
      data: {
        tone: { label: "neutral", description: "Neutral tone." },
        voiceNote: "Mostly active.",
      },
      error: null,
      key: "style-key",
    },
    styleAdvice: [
      {
        id: "s1",
        origStart: 0,
        origEnd: 3,
        orig: "teh",
        replacement: "the",
        category: "spelling",
        severity: "medium",
        explanation: "Typo.",
        needsReview: false,
        suggestions: [{ label: "the", replacement: "the" }],
      },
    ],
    readabilityState: {
      status: "done",
      data: { level: "high", score: 55 },
      error: null,
      key: "read-key",
    },
    repetitionState: {
      status: "done",
      data: {
        words: [
          {
            word: "very",
            count: 3,
            occurrences: [{ start: 6, end: 10 }],
            severity: "low",
            verdict: "intentional",
            reason: "Used for emphasis.",
          },
        ],
        phrases: [],
      },
      error: null,
      key: "rep-key",
    },
    explanation: {
      status: "done",
      summary: "Fixed the spelling.",
      reasons: { c1: "Misspelled." },
      error: null,
    },
    lastProofreadText: sourceText,
  };
}

test("isEmptyInput treats blank or whitespace-only input as empty", () => {
  assert.equal(isEmptyInput(""), true);
  assert.equal(isEmptyInput("   "), true);
  assert.equal(isEmptyInput("\n\t \n"), true);
  assert.equal(isEmptyInput("a"), false);
  assert.equal(isEmptyInput("  a  "), false);
});

test("emptyDerivedState clears the output, corrections, analysis and highlights", () => {
  const empty = emptyDerivedState();
  assert.equal(empty.output.status, "idle");
  assert.deepEqual(empty.output.corrections, []);
  assert.deepEqual(empty.output.correctionStates, {});
  assert.equal(empty.output.selectedCorrectionId, null);
  assert.equal(empty.output.decisionIndex, null);
  assert.equal(empty.output.decisionTotal, null);
  assert.equal(empty.output.firstTokenMs, null);
  assert.equal(empty.output.totalMs, null);
  assert.equal(empty.output.error, null);
  assert.equal(empty.output.warning, null);
  assert.equal(empty.outputView, "diff");
  assert.equal(empty.analysis, null);
  assert.equal(empty.originalStats, null);
  assert.equal(empty.analysisError, null);
  assert.equal(empty.selectedRepetition, null);
  assert.deepEqual(empty.styleAdvice, []);
  assert.equal(empty.styleState.status, "idle");
  assert.equal(empty.readabilityState.status, "idle");
  assert.equal(empty.repetitionState.status, "idle");
  assert.equal(empty.explanation.status, "idle");
  assert.equal(empty.lastProofreadText, null);
});

test("finished-run snapshots clear in-flight decision progress", () => {
  const state = doneDerived("hello");
  state.output.decisionIndex = 2;
  state.output.decisionTotal = 5;
  const snapshot = snapshotDerivedState(state);
  assert.equal(snapshot?.output.decisionIndex, null);
  assert.equal(snapshot?.output.decisionTotal, null);
  assert.equal(state.output.decisionIndex, 2);
});

test("only finished runs are snapshotted", () => {
  for (const status of ["idle", "streaming", "error", "cancelled"] as const) {
    const state = {
      ...doneDerived("hello world"),
      output: { ...emptyOutput(), status },
    };
    assert.equal(snapshotDerivedState(state), null, status);

    const stash = new DerivedStash();
    stash.save(state);
    assert.equal(stash.size, 0, status);
    assert.equal(stash.take("hello world"), null, status);
  }
});

test("emptying and restoring returns the finished results in full", () => {
  const text = "teh cat sat";
  const original = doneDerived(text);
  const stash = new DerivedStash();

  // Input is emptied: the results are stashed, then everything derived is reset.
  stash.save(original);
  const cleared = emptyDerivedState();
  assert.equal(cleared.output.status, "idle");
  assert.equal(cleared.output.corrections.length, 0);
  assert.equal(cleared.analysis, null);
  assert.equal(cleared.selectedRepetition, null);
  assert.equal(cleared.styleAdvice.length, 0);
  assert.equal(cleared.lastProofreadText, null);

  // Undo brings the proofread text back exactly, so the snapshot is restored.
  const restored = stash.take(text);
  assert.notEqual(restored, null);
  assert.deepEqual(restored, snapshotDerivedState(original));

  const state = restored as DerivedState;
  // Correction states (including user accept/reject choices) survive.
  assert.deepEqual(state.output.correctionStates, {
    c1: "accepted",
    c2: "rejected",
  });
  // Analysis, highlights and latency come back with the output.
  assert.deepEqual(state.analysis, analysis);
  assert.deepEqual(state.selectedRepetition, {
    kind: "word",
    text: "very",
    variants: ["very"],
  });
  assert.equal(state.output.firstTokenMs, 120);
  assert.equal(state.output.totalMs, 940);
  assert.deepEqual(state.styleAdvice, original.styleAdvice);
  assert.equal(state.styleState.status, "done");
  assert.equal(state.readabilityState.status, "done");
  assert.equal(state.repetitionState.status, "done");
  assert.equal(
    state.repetitionState.data?.words[0]?.reason,
    "Used for emphasis.",
  );
  assert.equal(state.explanation.summary, "Fixed the spelling.");
  assert.equal(state.outputView, "clean");
  assert.equal(state.lastProofreadText, text);
});

test("a stash only matches the exact text it was produced from", () => {
  const stash = new DerivedStash();
  stash.save(doneDerived("Hello world"));

  assert.equal(stash.take("Hello world "), null);
  assert.equal(stash.take("Hello"), null);
  assert.equal(stash.size, 1);

  const restored = stash.take("Hello world");
  assert.notEqual(restored, null);
  // Restoring consumes the snapshot.
  assert.equal(stash.take("Hello world"), null);
  assert.equal(stash.size, 0);
});

test("requests that were still loading are not restored as spinners", () => {
  const state = doneDerived("pending work");
  state.styleState = {
    status: "loading",
    data: null,
    error: null,
    key: "style-key",
  };
  state.readabilityState = {
    status: "loading",
    data: null,
    error: null,
    key: "read-key",
  };
  state.repetitionState = {
    status: "loading",
    data: null,
    error: null,
    key: "rep-key",
  };
  state.explanation = { status: "loading", summary: null, reasons: {}, error: null };

  const snapshot = snapshotDerivedState(state);
  assert.notEqual(snapshot, null);
  assert.equal(snapshot?.styleState.status, "idle");
  assert.equal(snapshot?.readabilityState.status, "idle");
  assert.equal(snapshot?.repetitionState.status, "idle");
  assert.equal(snapshot?.explanation.status, "idle");
  // Finished results are kept untouched.
  assert.equal(snapshot?.output.status, "done");
});

test("the stash keeps the most recent source texts and evicts the oldest", () => {
  const stash = new DerivedStash(2);
  stash.save(doneDerived("one"));
  stash.save(doneDerived("two"));
  stash.save(doneDerived("three"));

  assert.equal(stash.size, 2);
  assert.equal(stash.take("one"), null);
  assert.notEqual(stash.take("two"), null);
  assert.notEqual(stash.take("three"), null);
});

test("re-saving a text refreshes it instead of counting as oldest", () => {
  const stash = new DerivedStash(2);
  stash.save(doneDerived("one"));
  stash.save(doneDerived("two"));
  stash.save(doneDerived("one"));
  stash.save(doneDerived("three"));

  assert.equal(stash.size, 2);
  assert.equal(stash.take("two"), null);
  assert.notEqual(stash.take("one"), null);
  assert.notEqual(stash.take("three"), null);
});

test("clear drops every stashed result", () => {
  const stash = new DerivedStash();
  stash.save(doneDerived("one"));
  stash.clear();
  assert.equal(stash.size, 0);
  assert.equal(stash.take("one"), null);
});
