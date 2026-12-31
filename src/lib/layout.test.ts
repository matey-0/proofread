import test from "node:test";
import assert from "node:assert/strict";
import { stepHighlightIndex } from "./analysis.ts";
import {
  isAllowedTextFileName,
  MAX_DROPPED_FILE_BYTES,
  validateDroppedFile,
} from "./file-drop.ts";
import {
  clampAnalysisHeightPct,
  DEFAULT_DESK_LAYOUT,
  DESK_LAYOUT_STORAGE_KEY,
  loadDeskLayout,
  MAX_ANALYSIS_HEIGHT_PCT,
  MIN_ANALYSIS_HEIGHT_PCT,
  saveDeskLayout,
  type StorageLike,
} from "./layout.ts";

function memoryStorage(initial: Record<string, string> = {}): StorageLike {
  const map = new Map(Object.entries(initial));
  return {
    getItem(key) {
      return map.get(key) ?? null;
    },
    setItem(key, value) {
      map.set(key, value);
    },
  };
}

test("desk layout clamps split and analysis height and roundtrips through storage", () => {
  const storage = memoryStorage();
  assert.deepEqual(loadDeskLayout(storage), DEFAULT_DESK_LAYOUT);

  saveDeskLayout(
    { split: 62, analysisHeightPct: 55, analysisCollapsed: true },
    storage,
  );
  assert.deepEqual(loadDeskLayout(storage), {
    split: 62,
    analysisHeightPct: 55,
    analysisCollapsed: true,
  });

  // Out-of-range values are clamped safely.
  storage.setItem(
    DESK_LAYOUT_STORAGE_KEY,
    JSON.stringify({ split: 99, analysisHeightPct: 5, analysisCollapsed: false }),
  );
  assert.deepEqual(loadDeskLayout(storage), {
    split: 75,
    analysisHeightPct: MIN_ANALYSIS_HEIGHT_PCT,
    analysisCollapsed: false,
  });

  assert.equal(clampAnalysisHeightPct(95), MAX_ANALYSIS_HEIGHT_PCT);
  assert.equal(clampAnalysisHeightPct(Number.NaN), DEFAULT_DESK_LAYOUT.analysisHeightPct);

  // Corrupt JSON falls back cleanly to defaults.
  storage.setItem(DESK_LAYOUT_STORAGE_KEY, "{not json");
  assert.deepEqual(loadDeskLayout(storage), DEFAULT_DESK_LAYOUT);
});

test("stepHighlightIndex wraps forwards and backwards cleanly", () => {
  assert.equal(stepHighlightIndex(0, 1, 0), 0);
  assert.equal(stepHighlightIndex(0, 1, 3), 1);
  assert.equal(stepHighlightIndex(2, 1, 3), 0);
  assert.equal(stepHighlightIndex(0, -1, 3), 2);
  assert.equal(stepHighlightIndex(1, -1, 3), 0);
});

test("dropped file validator allows only .txt and .md within 2 MB", () => {
  assert.equal(isAllowedTextFileName("essay.txt"), true);
  assert.equal(isAllowedTextFileName("NOTES.MD"), true);
  assert.equal(isAllowedTextFileName("doc.pdf"), false);
  assert.equal(validateDroppedFile("essay.txt", 1024), null);
  assert.equal(validateDroppedFile("notes.md", MAX_DROPPED_FILE_BYTES), null);
  assert.match(
    validateDroppedFile("notes.md", MAX_DROPPED_FILE_BYTES + 1) ?? "",
    /too large/,
  );
  assert.match(validateDroppedFile("image.png", 500) ?? "", /\.txt and \.md/);
});
