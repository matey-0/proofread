import test from "node:test";
import assert from "node:assert/strict";
import { deriveActivity, idleActivity } from "./activity.ts";
import { emptyDecisionStatus } from "./decision.ts";
import { emptyOutput } from "./derived.ts";

const decision = emptyDecisionStatus();

test("streaming before the started event reports the linter check", () => {
  const state = deriveActivity({ ...emptyOutput(), status: "streaming" }, decision);
  assert.deepEqual(state, {
    active: true,
    label: "Checking text with linters…",
    spinner: true,
    title: null,
  });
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
