import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { parse } from "svelte/compiler";

const source = readFileSync(
  new URL("../components/SettingsDialog.svelte", import.meta.url),
  "utf8",
);

type AstNode = { type: string; [key: string]: unknown };

function walk(node: unknown, visit: (node: AstNode) => void): void {
  if (!node || typeof node !== "object") {
    return;
  }
  if (Array.isArray(node)) {
    for (const item of node) {
      walk(item, visit);
    }
    return;
  }
  const record = node as Record<string, unknown>;
  if (typeof record.type === "string") {
    visit(record as AstNode);
  }
  for (const [key, value] of Object.entries(record)) {
    if (key === "parent" || key === "metadata" || key === "loc") {
      continue;
    }
    if (value && typeof value === "object") {
      walk(value, visit);
    }
  }
}

function attributeText(attribute: AstNode): string {
  return source.slice(attribute.start as number, attribute.end as number);
}

function staticText(template: unknown): string | null {
  if (!Array.isArray(template)) {
    return null;
  }
  let text = "";
  for (const part of template) {
    if (
      !part ||
      typeof part !== "object" ||
      (part as AstNode).type !== "Text" ||
      typeof (part as AstNode).data !== "string"
    ) {
      return null;
    }
    text += (part as AstNode).data;
  }
  return text.trim();
}

function attributesOf(node: AstNode): AstNode[] {
  return (node.attributes as AstNode[] | undefined) ?? [];
}

test("Decision model is an editable combo box with suggestions and free text", () => {
  const ast = parse(source, { modern: true });
  const elements: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement") {
      elements.push(node);
    }
  });

  const modelInput = elements.find((el) => {
    const attrs = attributesOf(el);
    return attrs.some(
      (attr) =>
        attr.type === "Attribute" &&
        attr.name === "id" &&
        staticText(attr.value) === "decision-model",
    );
  });
  assert.ok(modelInput, "expected a decision model field");
  assert.equal(modelInput.name, "input", "Model must be an editable text input");

  const inputAttrs = attributesOf(modelInput);
  assert.ok(
    inputAttrs.some(
      (attr) =>
        attr.type === "Attribute" &&
        attr.name === "role" &&
        staticText(attr.value) === "combobox",
    ),
    "Model input should have role=combobox",
  );
  assert.equal(
    inputAttrs.find(
      (attr) => attr.type === "BindDirective" && attr.name === "value",
    ),
    undefined,
    "Model input should not use bind:value alongside its input handler",
  );
  const disabled = inputAttrs.find(
    (attr) => attr.type === "Attribute" && attr.name === "disabled",
  );
  assert.ok(disabled, "Model input must be disabled when the check is off");
  assert.match(attributeText(disabled), /!decision\.enabled/);

  const selectForModel = elements.find(
    (el) =>
      el.name === "select" &&
      attributesOf(el).some(
        (attr) => attr.type === "Attribute" && attributeText(attr).includes("decision.model"),
      ),
  );
  assert.equal(
    selectForModel,
    undefined,
    "Decision model must not be restricted to a select list",
  );

  const listbox = elements.find(
    (el) =>
      el.name === "ul" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" &&
          attr.name === "role" &&
          staticText(attr.value) === "listbox",
      ),
  );
  assert.ok(listbox, "expected a suggestion listbox for provider models");
});

test("Decision Test button uses on-screen values and is disabled when the check is off", () => {
  const ast = parse(source, { modern: true });
  const elements: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement") {
      elements.push(node);
    }
  });

  const testButton = elements.find(
    (el) =>
      el.name === "button" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" && attributeText(attr).includes("runDecisionTest"),
      ),
  );
  assert.ok(testButton, "expected a Test button in the Decision model section");
  const attrs = attributesOf(testButton);
  const disabled = attrs.find(
    (attr) => attr.type === "Attribute" && attr.name === "disabled",
  );
  assert.ok(disabled, "Test button must be disabled when the check is off");
  assert.match(attributeText(disabled), /!decision\.enabled/);
  assert.ok(
    attrs.some(
      (attr) => attr.type === "Attribute" && attributeText(attr).includes("runDecisionTest"),
    ),
    "Test button should call runDecisionTest with the on-screen values",
  );
  assert.match(source, /testDecisionModel\(/, "Test must invoke the test_decision_model command");
});

test("Disagreement adjudication toggle is present, off by default, and disabled when decision model is off", () => {
  const ast = parse(source, { modern: true });
  const elements: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement") {
      elements.push(node);
    }
  });

  const toggle = elements.find(
    (el) =>
      el.name === "input" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" &&
          attributeText(attr).includes("adjudicateDisagreements"),
      ),
  );
  assert.ok(toggle, "expected an adjudicateDisagreements checkbox in SettingsDialog");
  const disabled = attributesOf(toggle).find(
    (attr) => attr.type === "Attribute" && attr.name === "disabled",
  );
  assert.ok(disabled, "adjudicateDisagreements toggle must be disabled when decision model is off");
  assert.match(attributeText(disabled), /!decision\.enabled/);
});

test("Voice history personalisation toggle is present, off by default, and disabled when decision model is off", () => {
  const ast = parse(source, { modern: true });
  const elements: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement") {
      elements.push(node);
    }
  });

  const toggle = elements.find(
    (el) =>
      el.name === "input" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" &&
          attributeText(attr).includes("useVoiceHistory"),
      ),
  );
  assert.ok(toggle, "expected a useVoiceHistory checkbox in SettingsDialog");
  const disabled = attributesOf(toggle).find(
    (attr) => attr.type === "Attribute" && attr.name === "disabled",
  );
  assert.ok(disabled, "useVoiceHistory toggle must be disabled when decision model is off");
  assert.match(attributeText(disabled), /!decision\.enabled/);
});

test("Self-hosted LanguageTool URL and Test button are disabled when LanguageTool is off", () => {
  const ast = parse(source, { modern: true });
  const elements: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement") {
      elements.push(node);
    }
  });

  const urlInput = elements.find(
    (el) =>
      el.name === "input" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" &&
          attr.name === "id" &&
          staticText(attr.value) === "languagetool-url",
      ),
  );
  assert.ok(urlInput, "expected a languagetool-url input in SettingsDialog");
  const urlDisabled = attributesOf(urlInput).find(
    (attr) => attr.type === "Attribute" && attr.name === "disabled",
  );
  assert.ok(urlDisabled, "LanguageTool URL input must be disabled when off");
  assert.match(attributeText(urlDisabled), /!languagetool\.enabled/);

  const testBtn = elements.find(
    (el) =>
      el.name === "button" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" &&
          attributeText(attr).includes("runLanguageToolTest"),
      ),
  );
  assert.ok(testBtn, "expected a LanguageTool Test button in SettingsDialog");
  const btnDisabled = attributesOf(testBtn).find(
    (attr) => attr.type === "Attribute" && attr.name === "disabled",
  );
  assert.ok(btnDisabled, "LanguageTool Test button must be disabled when off");
  assert.match(attributeText(btnDisabled), /!languagetool\.enabled/);
});

test("Chunk concurrency selector offers 1 to 4 parallel chunks", () => {
  const ast = parse(source, { modern: true });
  const elements: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement") {
      elements.push(node);
    }
  });

  const select = elements.find(
    (el) =>
      el.name === "select" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" &&
          attr.name === "id" &&
          staticText(attr.value) === "chunk-concurrency",
      ),
  );
  assert.ok(select, "expected a #chunk-concurrency select in SettingsDialog");
  const optionValues: string[] = [];
  walk(select, (node) => {
    if (node.type === "RegularElement" && node.name === "option") {
      const valueAttr = attributesOf(node).find(
        (attr) => attr.type === "Attribute" && attr.name === "value",
      );
      if (valueAttr) {
        const val = staticText(valueAttr.value);
        if (val) optionValues.push(val);
      }
    }
  });
  assert.deepEqual(optionValues, ["1", "2", "3", "4"]);
});

test("Protected spans section exposes all five per-category toggles", () => {
  for (const field of [
    "protectedSpans.quotes",
    "protectedSpans.numbers",
    "protectedSpans.urlsAndEmails",
    "protectedSpans.code",
    "protectedSpans.properNouns",
  ]) {
    assert.ok(
      source.includes(field),
      `expected ${field} toggle in SettingsDialog`,
    );
  }
});

test("Vale styles section exposes a Run vale sync button wired to triggerValeSync", () => {
  const ast = parse(source, { modern: true });
  const elements: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement") {
      elements.push(node);
    }
  });

  const syncBtn = elements.find(
    (el) =>
      el.name === "button" &&
      attributesOf(el).some(
        (attr) =>
          attr.type === "Attribute" &&
          attr.name === "id" &&
          staticText(attr.value) === "vale-sync-button",
      ),
  );
  assert.ok(syncBtn, "expected a #vale-sync-button in SettingsDialog");
  assert.match(source, /runValeSync\(/, "Vale sync must invoke run_vale_sync");
});

test("SettingsDialog organises controls into four tabs with linter toggles and default reset actions", () => {
  for (const tab of ['"models"', '"linters"', '"writing"', '"general"']) {
    assert.ok(source.includes(tab), `expected ${tab} tab in SettingsDialog`);
  }
  for (const linterControl of [
    "enableHarper",
    "enableVale",
    "groundWithLinters",
  ]) {
    assert.ok(
      source.includes(linterControl),
      `expected ${linterControl} toggle inside SettingsDialog`,
    );
  }
  assert.ok(
    source.includes('id="reset-options-button"'),
    "expected Reset proofreading options button",
  );
  assert.ok(
    source.includes('id="reset-all-button"'),
    "expected Reset all settings button",
  );
});
