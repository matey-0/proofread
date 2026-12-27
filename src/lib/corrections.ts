import type { Category, Correction, CorrectionSeverity, CorrectionState } from "./types";

export const CATEGORY_LABELS: Record<Category, string> = {
  grammar: "Grammar",
  spelling: "Spelling",
  punctuation: "Punctuation",
  capitalisation: "Capitalisation",
  style: "Style",
};

export const SEVERITY_LABELS: Record<CorrectionSeverity, string> = {
  low: "Low",
  medium: "Medium",
  high: "High",
};

export function correctionState(
  states: Record<string, CorrectionState>,
  id: string,
): CorrectionState {
  return states[id] ?? "pending";
}

/** Initial card states: corrections flagged optional start rejected. */
export function initialCorrectionStates(
  corrections: Correction[],
): Record<string, CorrectionState> {
  const states: Record<string, CorrectionState> = {};
  for (const correction of corrections) {
    states[correction.id] = correction.optional ? "rejected" : "pending";
  }
  return states;
}

/**
 * Merge an optional-correction update from the decision model. Existing user
 * choices are preserved; untouched pending cards flagged optional become
 * rejected.
 */
export function mergeDecisionStates(
  states: Record<string, CorrectionState>,
  corrections: Correction[],
): Record<string, CorrectionState> {
  const next = { ...states };
  for (const correction of corrections) {
    const current = next[correction.id];
    if (current === undefined) {
      next[correction.id] = correction.optional ? "rejected" : "pending";
    } else if (correction.optional && current === "pending") {
      next[correction.id] = "rejected";
    }
  }
  return next;
}

/** Rebuild the output text from the original and the ordered hunk list. */
export function resolveOutput(
  original: string,
  corrections: Correction[],
  states: Record<string, CorrectionState>,
): string {
  let output = "";
  let cursor = 0;

  for (const correction of corrections) {
    const start = Math.max(0, Math.min(correction.origStart, original.length));
    const end = Math.max(0, Math.min(correction.origEnd, original.length));
    if (start < cursor || end < start) {
      continue;
    }
    output += original.slice(cursor, start);
    if (
      correction.needsReview ||
      correctionState(states, correction.id) === "rejected"
    ) {
      output += original.slice(start, end);
    } else {
      output += correction.replacement;
    }
    cursor = end;
  }

  return output + original.slice(cursor);
}

export type DiffSegment =
  | { kind: "equal"; text: string }
  | { kind: "correction"; correction: Correction };

/**
 * Split the original text into unchanged slices and correction hunks.
 * Offsets are UTF-16 code units, matching JS string slicing.
 */
export function splitForDiff(original: string, corrections: Correction[]): DiffSegment[] {
  const segments: DiffSegment[] = [];
  let cursor = 0;

  for (const correction of corrections) {
    const start = Math.max(0, Math.min(correction.origStart, original.length));
    const end = Math.max(0, Math.min(correction.origEnd, original.length));
    if (start < cursor || end < start) {
      continue;
    }
    if (start > cursor) {
      segments.push({ kind: "equal", text: original.slice(cursor, start) });
    }
    segments.push({ kind: "correction", correction });
    cursor = end;
  }

  if (cursor < original.length) {
    segments.push({ kind: "equal", text: original.slice(cursor) });
  }
  return segments;
}

export function formatSummary(count: number, addedWords: number, removedWords: number): string {
  const noun = count === 1 ? "correction" : "corrections";
  return `${count} ${noun} (+${addedWords}/−${removedWords})`;
}
