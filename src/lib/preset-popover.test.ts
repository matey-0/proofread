import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { parse } from "svelte/compiler";

const source = readFileSync(
  new URL("../components/PresetPopover.svelte", import.meta.url),
  "utf8",
);

const CONTEXT_PLACEHOLDER = "Add rules or context for the proofreader";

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

function staticText(template: unknown): string | null {
  if (!Array.isArray(template)) {
    return null;
  }
  let text = "";
  for (const part of template) {
    if (
      !part ||
      typeof part !== "object" ||
      (part as Record<string, unknown>).type !== "Text" ||
      typeof (part as Record<string, unknown>).data !== "string"
    ) {
      return null;
    }
    text += (part as Record<string, unknown>).data;
  }
  return text;
}

// The Context textarea is backed by app.preset.context. Combining
// bind:value with an oninput handler that updates the store creates two
// sources of truth: Svelte's bind_value writes the stale bound value back
// into the textarea after each keystroke, so typed text disappears.
test("Context textarea stays one-way bound to the preset store", () => {
  const ast = parse(source, { modern: true });
  const textareas: AstNode[] = [];
  walk(ast, (node) => {
    if (node.type === "RegularElement" && node.name === "textarea") {
      textareas.push(node);
    }
  });

  const context = textareas.find((textarea) => {
    const attributes = textarea.attributes as AstNode[];
    return attributes.some(
      (attribute) =>
        attribute.type === "Attribute" &&
        attribute.name === "placeholder" &&
        staticText(attribute.value) === CONTEXT_PLACEHOLDER,
    );
  });
  assert.ok(context, "expected a Context textarea");
  const attributes = context.attributes as AstNode[];

  const bindValue = attributes.find(
    (attribute) =>
      attribute.type === "BindDirective" && attribute.name === "value",
  );
  assert.equal(
    bindValue,
    undefined,
    "Context textarea must not use bind:value alongside its store update",
  );

  const valueAttribute = attributes.find(
    (attribute) => attribute.type === "Attribute" && attribute.name === "value",
  );
  assert.ok(valueAttribute, "Context textarea should have a one-way value attribute");
  assert.equal(
    (valueAttribute.value as AstNode).type,
    "ExpressionTag",
    "Context textarea value should be a reactive expression",
  );

  const inputHandler = attributes.find(
    (attribute) =>
      attribute.type === "Attribute" &&
      (attribute.name === "oninput" || attribute.name === "on:input"),
  );
  assert.ok(
    inputHandler,
    "Context textarea should have an input handler that updates the preset store",
  );
});

test("Preset popover omits Writing Style and Reading Level controls", () => {
  for (const removed of [
    "Writing Style",
    "Reading Level",
    'type="range"',
    "readingLevel",
    "writingStyle",
  ]) {
    assert.ok(!source.includes(removed), `preset popover should not contain ${removed}`);
  }
  for (const kept of ["Formality", "Correction Level", "Context"]) {
    assert.ok(source.includes(`<h3>${kept}</h3>`), `expected ${kept} section`);
  }
});
