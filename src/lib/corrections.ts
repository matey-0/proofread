import type {
  Category,
  Correction,
  CorrectionSeverity,
  CorrectionState,
  SentenceGroup,
} from "./types";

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

const CATEGORY_PRIORITY: Record<Category, number> = {
  grammar: 0,
  spelling: 1,
  punctuation: 2,
  capitalisation: 3,
  style: 4,
};

const SEVERITY_PRIORITY: Record<CorrectionSeverity, number> = {
  high: 0,
  medium: 1,
  low: 2,
};

export function correctionState(
  states: Record<string, CorrectionState>,
  id: string,
): CorrectionState {
  return states[id] ?? "pending";
}

/** True when a correction starts rejected by default (decision check, protected span, or guard). */
export function startsRejected(correction: Correction): boolean {
  return correction.optional || correction.protected || correction.guardRejected;
}

/** Initial card states: optional, protected, and guard-rejected edits start rejected. */
export function initialCorrectionStates(
  corrections: Correction[],
): Record<string, CorrectionState> {
  const states: Record<string, CorrectionState> = {};
  for (const correction of corrections) {
    states[correction.id] = startsRejected(correction) ? "rejected" : "pending";
  }
  return states;
}

/**
 * Merge an optional-correction or progressive-chunk update. Existing user
 * choices are preserved; newly added hunks respect `startsRejected`, and
 * untouched pending cards newly flagged `optional` become rejected.
 */
export function mergeDecisionStates(
  states: Record<string, CorrectionState>,
  corrections: Correction[],
): Record<string, CorrectionState> {
  const next = { ...states };
  for (const correction of corrections) {
    const current = next[correction.id];
    if (current === undefined) {
      next[correction.id] = startsRejected(correction) ? "rejected" : "pending";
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
    if (correctionState(states, correction.id) === "rejected") {
      output += original.slice(start, end);
    } else {
      output += correction.replacement;
    }
    cursor = end;
  }

  return output + original.slice(cursor);
}

/** Splice a proofread selection back into the full input text using UTF-16 offsets. */
export function applySelectionReplacement(
  fullText: string,
  from: number,
  to: number,
  replacement: string,
): string {
  const start = Math.max(0, Math.min(from, fullText.length));
  const end = Math.max(start, Math.min(to, fullText.length));
  return fullText.slice(0, start) + replacement + fullText.slice(end);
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

export type SentenceGroupState = CorrectionState | "mixed";

export type SentenceSegment =
  | { kind: "equal"; text: string }
  | { kind: "edit"; correction: Correction; state: CorrectionState };

export interface SentenceCardData {
  group: SentenceGroup;
  corrections: Correction[];
  state: SentenceGroupState;
  categories: Category[];
  primaryCategory: Category;
  severity: CorrectionSeverity;
  optional: boolean;
  protected: boolean;
  protectedReasons: string[];
  guardRejected: boolean;
  hasAlternative: boolean;
  warnings: string[];
  segments: SentenceSegment[];
  beforeText: string;
  afterText: string;
}

export function groupStateFor(
  corrections: Correction[],
  states: Record<string, CorrectionState>,
): SentenceGroupState {
  if (corrections.length === 0) {
    return "pending";
  }
  const first = correctionState(states, corrections[0].id);
  for (let i = 1; i < corrections.length; i += 1) {
    if (correctionState(states, corrections[i].id) !== first) {
      return "mixed";
    }
  }
  return first;
}

/**
 * Build sentence-grouped review cards from the aligned `SentenceGroup` list
 * and ordered `Correction` hunks. Falls back to one group per correction if
 * `groups` is empty.
 */
export function buildSentenceCards(
  sourceText: string,
  corrections: Correction[],
  groups: SentenceGroup[],
  states: Record<string, CorrectionState>,
): SentenceCardData[] {
  if (corrections.length === 0) {
    return [];
  }
  const byId = new Map<string, Correction>();
  for (const correction of corrections) {
    byId.set(correction.id, correction);
  }
  const effectiveGroups: SentenceGroup[] =
    groups.length > 0
      ? groups
      : corrections.map((correction, index) => ({
          id: `sent-${index + 1}`,
          origStart: correction.origStart,
          origEnd: correction.origEnd,
          orig: correction.orig,
          correctionIds: [correction.id],
        }));

  const cards: SentenceCardData[] = [];
  for (const group of effectiveGroups) {
    const groupCorrections = group.correctionIds
      .map((id) => byId.get(id))
      .filter((item): item is Correction => item !== undefined);
    if (groupCorrections.length === 0) {
      continue;
    }

    const gStart = Math.max(0, Math.min(group.origStart, sourceText.length));
    const gEnd = Math.max(gStart, Math.min(group.origEnd, sourceText.length));
    const beforeText =
      group.orig.length > 0 ? group.orig : sourceText.slice(gStart, gEnd);

    const segments: SentenceSegment[] = [];
    let cursor = gStart;
    let afterText = "";

    for (const correction of groupCorrections) {
      const cStart = Math.max(gStart, Math.min(correction.origStart, gEnd));
      const cEnd = Math.max(cStart, Math.min(correction.origEnd, gEnd));
      if (cStart < cursor) {
        continue;
      }
      if (cStart > cursor) {
        const equal = sourceText.slice(cursor, cStart);
        segments.push({ kind: "equal", text: equal });
        afterText += equal;
      }
      const state = correctionState(states, correction.id);
      segments.push({ kind: "edit", correction, state });
      afterText += state === "rejected" ? sourceText.slice(cStart, cEnd) : correction.replacement;
      cursor = cEnd;
    }
    if (cursor < gEnd) {
      const tail = sourceText.slice(cursor, gEnd);
      segments.push({ kind: "equal", text: tail });
      afterText += tail;
    }

    const categorySet = new Set<Category>();
    let severity: CorrectionSeverity = "low";
    let optional = false;
    let isProtected = false;
    const protectedReasons: string[] = [];
    let guardRejected = false;
    let hasAlternative = false;
    const warnings: string[] = [];
    for (const correction of groupCorrections) {
      categorySet.add(correction.category);
      if (SEVERITY_PRIORITY[correction.severity] < SEVERITY_PRIORITY[severity]) {
        severity = correction.severity;
      }
      if (correction.optional) {
        optional = true;
      }
      if (correction.protected) {
        isProtected = true;
        if (
          correction.protectedReason &&
          !protectedReasons.includes(correction.protectedReason)
        ) {
          protectedReasons.push(correction.protectedReason);
        }
      }
      if (correction.guardRejected) {
        guardRejected = true;
      }
      if (correction.alternative !== null) {
        hasAlternative = true;
      }
      for (const warning of correction.warnings) {
        if (!warnings.includes(warning)) {
          warnings.push(warning);
        }
      }
    }
    const categories = Array.from(categorySet).sort(
      (a, b) => CATEGORY_PRIORITY[a] - CATEGORY_PRIORITY[b],
    );
    cards.push({
      group,
      corrections: groupCorrections,
      state: groupStateFor(groupCorrections, states),
      categories,
      primaryCategory: categories[0] ?? "style",
      severity,
      optional,
      protected: isProtected,
      protectedReasons,
      guardRejected,
      hasAlternative,
      warnings,
      segments,
      beforeText,
      afterText,
    });
  }
  return cards;
}

/**
 * Extract a clean single-word personal-dictionary candidate from a spelling or
 * proper-noun correction, or null when the hunk is not a single word.
 */
export function dictionaryCandidateFor(correction: Correction): string | null {
  const isEligible =
    correction.category === "spelling" ||
    correction.protectedReason === "Touches a proper noun or diacritic";
  if (!isEligible) {
    return null;
  }
  const cleaned = correction.orig
    .trim()
    .replace(/^[\s.,;:!?"'“”‘’()[\]{}`]+|[\s.,;:!?"'“”‘’()[\]{}`]+$/g, "");
  if (
    cleaned.length < 2 ||
    /\s/.test(cleaned) ||
    !/\p{L}/u.test(cleaned)
  ) {
    return null;
  }
  return cleaned;
}

/**
 * Apply a correction's Stage 8 alternative replacement.
 * - For competing edits (`alternative.replacement !== correction.replacement`),
 *   swaps the replacement and stores the previous edit back in `alternative`
 *   so the user can flip back in one click.
 * - For missed-error linter suggestions (`alternative.replacement === correction.replacement`),
 *   keeps the replacement as-is (the caller marks the card accepted).
 */
export function applyAlternativeReplacement(
  corrections: Correction[],
  id: string,
  previousLinterSource?: string,
): { corrections: Correction[]; applied: boolean; rememberedSource?: string } {
  let applied = false;
  let rememberedSource: string | undefined;
  const next = corrections.map((correction) => {
    if (correction.id !== id || !correction.alternative) {
      return correction;
    }
    applied = true;
    const alt = correction.alternative;
    if (alt.replacement === correction.replacement) {
      return correction;
    }
    const switchingBackToModel = alt.source === "Model";
    if (!switchingBackToModel) {
      rememberedSource = alt.source;
    }
    return {
      ...correction,
      replacement: alt.replacement,
      alternative: {
        replacement: correction.replacement,
        source: switchingBackToModel
          ? (previousLinterSource ?? "Linter")
          : "Model",
        reason: switchingBackToModel
          ? alt.reason
          : "Proofreading model suggestion.",
      },
    };
  });
  return { corrections: applied ? next : corrections, applied, rememberedSource };
}

export function formatSummary(count: number, addedWords: number, removedWords: number): string {
  const noun = count === 1 ? "correction" : "corrections";
  return `${count} ${noun} (+${addedWords}/−${removedWords})`;
}

/**
 * True when a sentence card carries any triage flag (Protected, Guard,
 * Optional, Alternative, or verification warning) so risky edits on long
 * essays can be reviewed first in seconds.
 */
export function isFlaggedCard(card: SentenceCardData): boolean {
  return (
    card.protected ||
    card.guardRejected ||
    card.optional ||
    card.hasAlternative ||
    card.warnings.length > 0
  );
}

/**
 * Replace a single correction's suggested replacement inline while keeping
 * its immutable original UTF-16 offsets untouched so Reject-all stays exact.
 */
export function updateCorrectionReplacement(
  corrections: Correction[],
  id: string,
  replacement: string,
): { corrections: Correction[]; changed: boolean } {
  let changed = false;
  const next = corrections.map((correction) => {
    if (correction.id !== id || correction.replacement === replacement) {
      return correction;
    }
    changed = true;
    return {
      ...correction,
      replacement,
    };
  });
  return { corrections: changed ? next : corrections, changed };
}
