import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { parse } from "svelte/compiler";

const source = readFileSync(
  new URL("../components/OptionsPopover.svelte", import.meta.url),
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

test("Context textarea stays one-way bound to settings with a 500-character limit", () => {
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

  const maxlength = attributes.find(
    (attribute) =>
      attribute.type === "Attribute" && attribute.name === "maxlength",
  );
  assert.ok(maxlength, "Context textarea must cap input at 500 characters");
  assert.equal(staticText(maxlength.value), "500");

  const inputHandler = attributes.find(
    (attribute) =>
      attribute.type === "Attribute" &&
      (attribute.name === "oninput" || attribute.name === "on:input"),
  );
  assert.ok(
    inputHandler,
    "Context textarea should have an input handler that updates settings",
  );
});

test("Options popover keeps only context and linter toggles", () => {
  const expected = [
    "Context",
    "Use Harper",
    "Use Vale",
    "Use linter results to guide the rewrite",
  ];
  for (const label of expected) {
    assert.ok(source.includes(label), `expected ${label}`);
  }
  for (const removed of [
    "Formality",
    "Correction Level",
    "Writing Style",
    "Reading Level",
    "Language",
    "Basic",
    "Standard",
    "Best",
    "Presets",
    "Save preset",
    "Delete",
  ]) {
    assert.ok(
      !source.includes(removed),
      `options popover should not contain ${removed}`,
    );
  }
});
