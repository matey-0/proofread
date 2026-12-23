/**
 * Minimal ambient declarations for the parts of node:test and node:assert
 * used by derived.test.ts, so svelte-check can type-check the test without
 * pulling in @types/node. If @types/node is ever added as a dev dependency,
 * delete this file.
 */
declare module "node:test" {
  type TestFn = () => void | Promise<void>;
  export default function test(name: string, fn: TestFn): void;
  export function test(name: string, fn: TestFn): void;
  export function describe(name: string, fn: () => void): void;
  export function it(name: string, fn: TestFn): void;
}

declare module "node:fs" {
  export function readFileSync(path: URL | string, encoding: "utf8"): string;
}

declare module "node:assert/strict" {
  interface Assert {
    (value: unknown, message?: string): asserts value;
    ok(value: unknown, message?: string): asserts value;
    equal(actual: unknown, expected: unknown, message?: string): void;
    notEqual(actual: unknown, expected: unknown, message?: string): void;
    deepEqual(actual: unknown, expected: unknown, message?: string): void;
    match(actual: string, regExp: RegExp, message?: string): void;
    throws(fn: () => unknown, message?: string | RegExp): void;
  }
  const assert: Assert;
  export default assert;
}
