import { decisionStatusLabel, type DecisionStatus } from "./decision.ts";
import type { OutputState } from "./derived.ts";

export interface ActivityState {
  /** True while a proofread stage is still doing work. */
  active: boolean;
  /** Plain-language description of the current stage, or a settled decision outcome. */
  label: string;
  /** True while the label describes work in flight and a spinner should turn. */
  spinner: boolean;
  /** Tooltip with extra detail, such as the server's error message. */
  title: string | null;
}

export function idleActivity(): ActivityState {
  return { active: false, label: "", spinner: false, title: null };
}

/**
 * Derive the single line of progress shown above the output while a proofread
 * run is in flight, and keep the decision check's final outcome visible once
 * it settles (there is no footer status bar).
 */
export function deriveActivity(
  output: OutputState,
  decision: DecisionStatus,
): ActivityState {
  if (output.status === "streaming") {
    if (output.retryNote) {
      return {
        active: true,
        label: `Retrying: ${output.retryNote}`,
        spinner: true,
        title: null,
      };
    }
    if (!output.started) {
      return {
        active: true,
        label: "Checking text with linters…",
        spinner: true,
        title: null,
      };
    }
    if (output.phase === "Checking draft") {
      return {
        active: true,
        label: "Checking draft…",
        spinner: true,
        title: null,
      };
    }
    if (output.phase === "Checking meaning") {
      const label =
        output.chunkTotal !== null && output.chunkTotal > 0
          ? `Checking meaning ${Math.min((output.chunkIndex ?? 0) + 1, output.chunkTotal)} of ${output.chunkTotal}…`
          : "Checking meaning…";
      return {
        active: true,
        label,
        spinner: true,
        title: null,
      };
    }
    if (output.phase === "Pass 2 of 2") {
      const label =
        output.chunkTotal !== null && output.chunkTotal > 0
          ? `Pass 2 of 2 (sentence ${output.chunkIndex ?? 1} of ${output.chunkTotal})…`
          : "Pass 2 of 2…";
      return {
        active: true,
        label,
        spinner: true,
        title: null,
      };
    }
    if (output.text.length === 0) {
      return {
        active: true,
        label:
          output.phase === "Pass 1 of 2"
            ? "Pass 1 of 2 — waiting for the model…"
            : "Waiting for the model…",
        spinner: true,
        title: null,
      };
    }
    if (output.chunkTotal !== null && output.chunkTotal > 1) {
      return {
        active: true,
        label:
          output.phase === "Pass 1 of 2"
            ? `Pass 1 of 2 (chunk ${output.chunkIndex ?? 1} of ${output.chunkTotal})…`
            : `Writing corrected text (chunk ${output.chunkIndex ?? 1} of ${output.chunkTotal})…`,
        spinner: true,
        title: null,
      };
    }
    return {
      active: true,
      label:
        output.phase === "Pass 1 of 2"
          ? "Pass 1 of 2 — writing corrected text…"
          : "Writing corrected text…",
      spinner: true,
      title: null,
    };
  }

  if (output.status === "done") {
    if (output.decisionTotal !== null && output.decisionTotal > 0) {
      const current = Math.min((output.decisionIndex ?? 0) + 1, output.decisionTotal);
      return {
        active: true,
        label: `Checking corrections ${current} of ${output.decisionTotal}…`,
        spinner: true,
        title: null,
      };
    }
    if (decision.state === "running") {
      return {
        active: true,
        label: "Checking corrections…",
        spinner: true,
        title: null,
      };
    }
    if (decision.state === "done") {
      return {
        active: false,
        label: decisionStatusLabel(decision),
        spinner: false,
        title: null,
      };
    }
    if (decision.state === "failed") {
      return {
        active: false,
        label: decisionStatusLabel(decision),
        spinner: false,
        title: decision.detail ? `Server said: ${decision.detail}` : null,
      };
    }
  }

  return idleActivity();
}
