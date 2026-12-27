import test from "node:test";
import assert from "node:assert/strict";
import {
  decisionModelSuggestions,
  decisionStatusLabel,
  decisionStatusTitle,
  decisionTestText,
  emptyDecisionStatus,
  formatDecisionDuration,
} from "./decision.ts";

test("decision status reports whether the check ran, its count, or why it failed", () => {
  assert.equal(decisionStatusLabel(emptyDecisionStatus()), "Decision: off");
  assert.equal(
    decisionStatusLabel({ state: "running", checked: 2, total: 5, explanation: null, detail: null }),
    "Decision: checking 2/5",
  );
  assert.equal(
    decisionStatusLabel({ state: "done", checked: 3, total: 3, explanation: null, detail: null }),
    "Decision: 3 changes checked",
  );
  assert.equal(
    decisionStatusLabel({ state: "done", checked: 1, total: 1, explanation: null, detail: null }),
    "Decision: 1 change checked",
  );
  assert.equal(
    decisionStatusLabel({ state: "done", checked: 0, total: 0, explanation: null, detail: null }),
    "Decision: no eligible changes",
  );
  const failed = {
    state: "failed" as const,
    checked: 0,
    total: 0,
    explanation: "This server has no /v1/systemone endpoint.",
    detail: "HTTP 404: Not Found",
  };
  assert.equal(decisionStatusLabel(failed), "Decision: failed — This server has no /v1/systemone endpoint.");
  assert.match(decisionStatusTitle(failed), /Server said: HTTP 404: Not Found/);
});

test("decision model suggestions filter the provider's model list without restricting typed names", () => {
  const models = ["d1:2b", "d3:lite", "nimble", "llama3.2:1b"];
  assert.deepEqual(decisionModelSuggestions(models, ""), models);
  assert.deepEqual(decisionModelSuggestions(models, "D1"), ["d1:2b"]);
  assert.deepEqual(decisionModelSuggestions(models, "custom-model"), []);
});

test("test button shows the returned model and duration or the server's message and explanation", () => {
  assert.equal(formatDecisionDuration(420), "420 ms");
  assert.equal(formatDecisionDuration(2300), "2.3 s");
  assert.deepEqual(
    decisionTestText({ ok: true, model: "served-alias", elapsedMs: 1234, explanation: null, message: null }),
    { ok: true, headline: "Model “served-alias” answered in 1.2 s.", detail: null },
  );
  assert.deepEqual(
    decisionTestText({
      ok: false,
      model: null,
      elapsedMs: 120,
      explanation: "The model is unknown or not a decision model.",
      message: "HTTP 400: model 'llama3' is not a decision model",
    }),
    {
      ok: false,
      headline: "The model is unknown or not a decision model.",
      detail: "HTTP 400: model 'llama3' is not a decision model",
    },
  );
});
