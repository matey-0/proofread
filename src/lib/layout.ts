import { clampSplit, SNAP_SPLIT } from "./split.ts";

export const DESK_LAYOUT_STORAGE_KEY = "proofread.deskLayout.v1";

export const MIN_ANALYSIS_HEIGHT_PCT = 20;
export const MAX_ANALYSIS_HEIGHT_PCT = 70;
export const DEFAULT_ANALYSIS_HEIGHT_PCT = 44;

export interface DeskLayout {
  split: number;
  analysisHeightPct: number;
  analysisCollapsed: boolean;
}

export const DEFAULT_DESK_LAYOUT: DeskLayout = {
  split: SNAP_SPLIT,
  analysisHeightPct: DEFAULT_ANALYSIS_HEIGHT_PCT,
  analysisCollapsed: false,
};

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export function clampAnalysisHeightPct(value: number): number {
  if (!Number.isFinite(value)) {
    return DEFAULT_ANALYSIS_HEIGHT_PCT;
  }
  return Math.round(
    Math.min(MAX_ANALYSIS_HEIGHT_PCT, Math.max(MIN_ANALYSIS_HEIGHT_PCT, value)),
  );
}

export function sanitizeDeskLayout(raw: unknown): DeskLayout {
  if (!raw || typeof raw !== "object") {
    return { ...DEFAULT_DESK_LAYOUT };
  }
  const record = raw as Record<string, unknown>;
  const split =
    typeof record.split === "number" && Number.isFinite(record.split)
      ? clampSplit(record.split)
      : DEFAULT_DESK_LAYOUT.split;
  const analysisHeightPct =
    typeof record.analysisHeightPct === "number"
      ? clampAnalysisHeightPct(record.analysisHeightPct)
      : DEFAULT_DESK_LAYOUT.analysisHeightPct;
  const analysisCollapsed =
    typeof record.analysisCollapsed === "boolean"
      ? record.analysisCollapsed
      : DEFAULT_DESK_LAYOUT.analysisCollapsed;
  return { split, analysisHeightPct, analysisCollapsed };
}

function defaultStorage(): StorageLike | null {
  try {
    if (typeof globalThis !== "undefined" && "localStorage" in globalThis) {
      return globalThis.localStorage;
    }
  } catch {
    return null;
  }
  return null;
}

export function loadDeskLayout(
  storage: StorageLike | null = defaultStorage(),
): DeskLayout {
  if (!storage) {
    return { ...DEFAULT_DESK_LAYOUT };
  }
  try {
    const raw = storage.getItem(DESK_LAYOUT_STORAGE_KEY);
    if (!raw) {
      return { ...DEFAULT_DESK_LAYOUT };
    }
    return sanitizeDeskLayout(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_DESK_LAYOUT };
  }
}

export function saveDeskLayout(
  layout: DeskLayout,
  storage: StorageLike | null = defaultStorage(),
): void {
  if (!storage) {
    return;
  }
  try {
    storage.setItem(
      DESK_LAYOUT_STORAGE_KEY,
      JSON.stringify(sanitizeDeskLayout(layout)),
    );
  } catch {
    // Ignore quota or privacy-mode storage errors cleanly.
  }
}
