/**
 * State derived from the input text: the proofread output, analysis results,
 * repetition highlights and friends.
 *
 * When the input is emptied, everything in this slice is reset so no stale
 * results remain. The slice can be snapshotted just before the reset and
 * restored later if the user undoes back to the exact proofread text.
 *
 * This module is deliberately free of Svelte and Tauri imports so it can be
 * unit-tested with node's built-in test runner (see derived.test.ts).
 */
import type {
  Correction,
  CorrectionState,
  LocalAnalysis,
  ReadabilityAssessment,
  RepetitionResult,
  SentenceGroup,
  Statistics,
  StyleAnalysis,
} from "./types";

export interface SelectionRange {
  from: number;
  to: number;
}

export type OutputStatus = "idle" | "streaming" | "done" | "error" | "cancelled";
export type OutputView = "diff" | "clean";

export interface OutputState {
  status: OutputStatus;
  text: string;
  sourceText: string;
  /** Non-null when this run proofread only a selected range of inputText. */
  selectionRange: SelectionRange | null;
  corrections: Correction[];
  groups: SentenceGroup[];
  addedWords: number;
  removedWords: number;
  correctionStates: Record<string, CorrectionState>;
  selectedCorrectionId: string | null;
  runId: number | null;
  /** True once the backend has emitted `started` (after Stage A linters). */
  started: boolean;
  model: string | null;
  provider: string | null;
  phase: string | null;
  chunkIndex: number | null;
  chunkTotal: number | null;
  decisionIndex: number | null;
  decisionTotal: number | null;
  error: string | null;
  warning: string | null;
  retryNote: string | null;
  firstTokenMs: number | null;
  totalMs: number | null;
}

export function emptyOutput(): OutputState {
  return {
    status: "idle",
    text: "",
    sourceText: "",
    selectionRange: null,
    corrections: [],
    groups: [],
    addedWords: 0,
    removedWords: 0,
    correctionStates: {},
    selectedCorrectionId: null,
    runId: null,
    started: false,
    model: null,
    provider: null,
    phase: null,
    chunkIndex: null,
    chunkTotal: null,
    decisionIndex: null,
    decisionTotal: null,
    error: null,
    warning: null,
    retryNote: null,
    firstTokenMs: null,
    totalMs: null,
  };
}

export interface RepetitionSelection {
  kind: "word" | "phrase" | "consistency";
  text: string;
  /** Surface forms (or phrase) to highlight in the output. */
  variants: string[];
}

export interface StyleAnalysisState {
  status: "idle" | "loading" | "done" | "error";
  data: StyleAnalysis | null;
  error: string | null;
  key: string | null;
}

export interface ReadabilityState {
  status: "idle" | "loading" | "done" | "error";
  data: ReadabilityAssessment | null;
  error: string | null;
  key: string | null;
}

export interface RepetitionAnalysisState {
  status: "idle" | "loading" | "done" | "error";
  data: RepetitionResult | null;
  error: string | null;
  key: string | null;
}

export interface ExplanationState {
  status: "idle" | "loading" | "done" | "error";
  summary: string | null;
  reasons: Record<string, string>;
  error: string | null;
}

export function emptyStyleState(): StyleAnalysisState {
  return { status: "idle", data: null, error: null, key: null };
}

export function emptyReadabilityState(): ReadabilityState {
  return { status: "idle", data: null, error: null, key: null };
}

export function emptyRepetitionState(): RepetitionAnalysisState {
  return { status: "idle", data: null, error: null, key: null };
}

export function emptyExplanationState(): ExplanationState {
  return { status: "idle", summary: null, reasons: {}, error: null };
}

/** Everything derived from the input text, captured as one snapshot. */
export interface DerivedState {
  output: OutputState;
  outputView: OutputView;
  analysis: LocalAnalysis | null;
  originalStats: Statistics | null;
  analysisError: string | null;
  selectedRepetition: RepetitionSelection | null;
  styleState: StyleAnalysisState;
  readabilityState: ReadabilityState;
  repetitionState: RepetitionAnalysisState;
  explanation: ExplanationState;
  lastProofreadText: string | null;
}

export function emptyDerivedState(): DerivedState {
  return {
    output: emptyOutput(),
    outputView: "diff",
    analysis: null,
    originalStats: null,
    analysisError: null,
    selectedRepetition: null,
    styleState: emptyStyleState(),
    readabilityState: emptyReadabilityState(),
    repetitionState: emptyRepetitionState(),
    explanation: emptyExplanationState(),
    lastProofreadText: null,
  };
}

/** True when the input contains nothing worth proofreading or restoring for. */
export function isEmptyInput(text: string): boolean {
  return text.trim().length === 0;
}

function settle<S extends { status: string }>(state: S): S {
  // A request that was in flight when the input was emptied is abandoned;
  // restoring "loading" would show a spinner that never resolves.
  return state.status === "loading" ? { ...state, status: "idle" } : state;
}

/**
 * Snapshot the derived state for a later restore, or return null when it
 * holds nothing worth restoring (no finished proofread). Loading requests
 * are downgraded to idle so a restored snapshot never shows a stuck spinner.
 */
export function snapshotDerivedState(state: DerivedState): DerivedState | null {
  if (state.output.status !== "done") {
    return null;
  }
  return {
    ...state,
    output: {
      ...state.output,
      decisionIndex: null,
      decisionTotal: null,
    },
    styleState: settle(state.styleState),
    readabilityState: settle(state.readabilityState),
    repetitionState: settle(state.repetitionState),
    explanation: settle(state.explanation),
  };
}

/**
 * A small stash of snapshots keyed by the text that was proofread. Restoring
 * is only offered when the input becomes exactly a stashed text again (for
 * example after an undo), so results are always shown against the text they
 * were produced from. At most `limit` snapshots are kept; older ones and
 * non-finished runs are dropped.
 */
export class DerivedStash {
  private snapshots = new Map<string, DerivedState>();
  private readonly limit: number;

  constructor(limit: number = 8) {
    this.limit = limit;
  }

  /** Keep a snapshot unless there is nothing worth restoring. */
  save(state: DerivedState): void {
    const snapshot = snapshotDerivedState(state);
    if (!snapshot) {
      return;
    }
    const key = snapshot.output.sourceText;
    // Refresh the insertion order so the most recently cleared text is kept.
    this.snapshots.delete(key);
    this.snapshots.set(key, snapshot);
    while (this.snapshots.size > this.limit) {
      const oldest = this.snapshots.keys().next().value;
      if (oldest === undefined) {
        break;
      }
      this.snapshots.delete(oldest);
    }
  }

  /**
   * The snapshot taken against exactly `text`, if one was kept. Consumes the
   * entry so a restored run isn't handed out twice.
   */
  take(text: string): DerivedState | null {
    const snapshot = this.snapshots.get(text) ?? null;
    if (snapshot) {
      this.snapshots.delete(text);
    }
    return snapshot;
  }

  clear(): void {
    this.snapshots.clear();
  }

  get size(): number {
    return this.snapshots.size;
  }
}
