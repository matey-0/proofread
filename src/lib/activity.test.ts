import test from "node:test";
import assert from "node:assert/strict";
import {
  activeLinterNames,
  deriveActivity,
  formatConfiguredStack,
  idleActivity,
} from "./activity.ts";
import { emptyDecisionStatus } from "./decision.ts";
import { emptyOutput } from "./derived.ts";
import type { Settings } from "./types.ts";

const decision = emptyDecisionStatus();

const sampleSettings: Settings = {
  providers: [{ id: "flm", baseUrl: "http://localhost:52626", bearerToken: null }],
  provider: "flm",
  model: "gemma4-it:26b-a4b",
  depth: "thorough",
  decisionModel: {
    enabled: true,
    provider: "flm",
    model: "d3:mini",
    fallbackToMainModel: false,
    adjudicateDisagreements: true,
    useVoiceHistory: false,
  },
  languagetool: {
    enabled: true,
    baseUrl: "http://localhost:8010",
  },
  theme: "dark",
  valePath: null,
  requestTimeoutSec: 120,
  chunkConcurrency: 1,
  context: "Use Oxford commas",
  enableHarper: true,
  enableVale: false,
  groundWithLinters: false,
  protectedSpans: {
    quotes: true,
    numbers: true,
    urlsAndEmails: true,
    code: true,
    properNouns: true,
  },
  feedbackLogEnabled: false,
};

test("streaming before the started event reports the linter check", () => {
  const state = deriveActivity({ ...emptyOutput(), status: "streaming" }, decision);
  assert.deepEqual(state, {
    active: true,
    stage: "Linters",
    detail: "Checking text",
    label: "Checking text with linters…",
    spinner: true,
    title: null,
  });

  const withSettings = deriveActivity(
    { ...emptyOutput(), status: "streaming" },
    decision,
    { settings: sampleSettings },
  );
  assert.equal(withSettings.stage, "Linters");
  assert.equal(withSettings.detail, "Harper, LanguageTool");
});

test("started with no tokens yet reports waiting for the model", () => {
  const state = deriveActivity(
    { ...emptyOutput(), status: "streaming", started: true },
    decision,
  );
  assert.equal(state.label, "Waiting for the model…");
  assert.equal(state.spinner, true);
});

test("tokens arriving report writing, including chunk progress", () => {
  const plain = deriveActivity(
    { ...emptyOutput(), status: "streaming", started: true, text: "Hello" },
    decision,
  );
  assert.equal(plain.label, "Writing corrected text…");
  const chunked = deriveActivity(
    {
      ...emptyOutput(),
      status: "streaming",
      started: true,
      text: "Hello",
      chunkIndex: 2,
      chunkTotal: 3,
    },
    decision,
  );
  assert.equal(chunked.label, "Writing corrected text (chunk 2 of 3)…");
});

test("a retry note takes priority over other streaming labels", () => {
  const state = deriveActivity(
    {
      ...emptyOutput(),
      status: "streaming",
      started: true,
      text: "Hello",
      retryNote: "Output looked too different",
    },
    decision,
  );
  assert.equal(state.label, "Retrying: Output looked too different");
  assert.equal(state.spinner, true);
});

test("decision check progress shows the current item", () => {
  const state = deriveActivity(
    {
      ...emptyOutput(),
      status: "done",
      decisionIndex: 2,
      decisionTotal: 5,
    },
    { ...decision, state: "running", checked: 2, total: 5 },
  );
  assert.equal(state.label, "Checking corrections 3 of 5…");
  assert.equal(state.active, true);
  assert.equal(state.spinner, true);
});

test("a running decision status without progress events still shows activity", () => {
  const state = deriveActivity(
    { ...emptyOutput(), status: "done" },
    { ...decision, state: "running" },
  );
  assert.equal(state.label, "Checking corrections…");
  assert.equal(state.spinner, true);
});

test("settled decision outcomes stay visible without a spinner", () => {
  const done = deriveActivity(
    { ...emptyOutput(), status: "done" },
    { ...decision, state: "done", checked: 3, total: 3 },
  );
  assert.equal(done.label, "Decision: 3 changes checked");
  assert.equal(done.active, false);
  assert.equal(done.spinner, false);

  const failed = deriveActivity(
    { ...emptyOutput(), status: "done" },
    {
      ...decision,
      state: "failed",
      explanation: "No /v1/systemone endpoint",
      detail: "HTTP 404",
    },
  );
  assert.equal(failed.label, "Decision: failed — No /v1/systemone endpoint");
  assert.equal(failed.title, "Server said: HTTP 404");
});

test("thorough phase labels show Pass 1, Checking draft, Checking meaning, and Pass 2", () => {
  const pass1Waiting = deriveActivity(
    { ...emptyOutput(), status: "streaming", started: true, phase: "Pass 1 of 2" },
    decision,
  );
  assert.equal(pass1Waiting.label, "Pass 1 of 2 — waiting for the model…");

  const pass1Chunk = deriveActivity(
    {
      ...emptyOutput(),
      status: "streaming",
      started: true,
      text: "Hello",
      phase: "Pass 1 of 2",
      chunkIndex: 2,
      chunkTotal: 4,
    },
    decision,
  );
  assert.equal(pass1Chunk.label, "Pass 1 of 2 (chunk 2 of 4)…");

  const checkingDraft = deriveActivity(
    { ...emptyOutput(), status: "streaming", started: true, text: "Hello", phase: "Checking draft" },
    decision,
  );
  assert.equal(checkingDraft.label, "Checking draft…");

  const checkingMeaning = deriveActivity(
    {
      ...emptyOutput(),
      status: "streaming",
      started: true,
      text: "Hello",
      phase: "Checking meaning",
      chunkIndex: 1,
      chunkTotal: 3,
    },
    decision,
  );
  assert.equal(checkingMeaning.label, "Checking meaning 2 of 3…");

  const pass2 = deriveActivity(
    {
      ...emptyOutput(),
      status: "streaming",
      started: true,
      text: "Hello",
      phase: "Pass 2 of 2",
      chunkIndex: 2,
      chunkTotal: 3,
    },
    decision,
  );
  assert.equal(pass2.label, "Pass 2 of 2 (sentence 2 of 3)…");
});

test("idle, error and cancelled runs have no activity", () => {
  assert.deepEqual(deriveActivity(emptyOutput(), decision), idleActivity());
  assert.deepEqual(
    deriveActivity({ ...emptyOutput(), status: "error" }, decision),
    idleActivity(),
  );
  assert.deepEqual(
    deriveActivity({ ...emptyOutput(), status: "cancelled" }, decision),
    idleActivity(),
  );
});

test("activity names active engines across linting, Pass 1/2, disagreements, explanations and idle stack", () => {
  assert.deepEqual(activeLinterNames(sampleSettings), ["Harper", "LanguageTool"]);

  const liveLint = deriveActivity(emptyOutput(), decision, {
    settings: sampleSettings,
    isLinting: true,
  });
  assert.equal(liveLint.stage, "Linters");
  assert.equal(liveLint.detail, "Harper, LanguageTool");

  const pass1 = deriveActivity(
    {
      ...emptyOutput(),
      status: "streaming",
      started: true,
      model: "gemma4-it:26b-a4b",
      text: "Hello",
      phase: "Pass 1 of 2",
      chunkIndex: 2,
      chunkTotal: 4,
    },
    decision,
    { settings: sampleSettings },
  );
  assert.equal(pass1.stage, "Pass 1/2");
  assert.equal(pass1.detail, "gemma4-it:26b-a4b · chunk 2/4");

  const pass2Lint = deriveActivity(
    {
      ...emptyOutput(),
      status: "streaming",
      started: true,
      text: "Hello",
      phase: "Checking Pass 2 draft",
    },
    decision,
    { settings: sampleSettings },
  );
  assert.equal(pass2Lint.stage, "Pass 2 lint");
  assert.equal(pass2Lint.detail, "Harper, LanguageTool");

  const disagreements = deriveActivity(
    {
      ...emptyOutput(),
      status: "done",
      phase: "Adjudicating disagreements",
      decisionIndex: 0,
      decisionTotal: 2,
    },
    { ...decision, state: "running", checked: 0, total: 2 },
    { settings: sampleSettings },
  );
  assert.equal(disagreements.stage, "Disagreements");
  assert.equal(disagreements.detail, "d3:mini · 1/2");

  const explaining = deriveActivity(
    { ...emptyOutput(), status: "done", model: "gemma4-it:26b-a4b" },
    decision,
    { settings: sampleSettings, explaining: true },
  );
  assert.equal(explaining.stage, "Explaining");
  assert.equal(explaining.detail, "gemma4-it:26b-a4b");

  const stack = formatConfiguredStack(sampleSettings);
  assert.equal(stack.summary, "gemma4-it:26b-a4b");
  assert.match(stack.tooltip, /Harper, LanguageTool/);
  assert.match(stack.tooltip, /d3:mini/);
});
