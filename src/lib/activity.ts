import { decisionStatusLabel, type DecisionStatus } from "./decision.ts";
import type { OutputState } from "./derived.ts";
import type { Settings } from "./types.ts";

export interface ActivityContext {
  settings?: Settings | null;
  isLinting?: boolean;
  explaining?: boolean;
}

export interface ActivityState {
  /** True while a proofread or lint stage is currently doing work. */
  active: boolean;
  /** Short stage badge shown in the top bar (e.g. "Pass 1/2", "Decision", "Linters"). */
  stage: string | null;
  /** Secondary engine/progress detail (e.g. "gemma4-it:26b-a4b · chunk 2/4"). */
  detail: string | null;
  /** Plain-language combined description of the current stage or settled outcome. */
  label: string;
  /** True while the label describes work in flight and a spinner should turn. */
  spinner: boolean;
  /** Tooltip with extra detail, such as the server's error message or active stack. */
  title: string | null;
}

export function idleActivity(): ActivityState {
  return {
    active: false,
    stage: null,
    detail: null,
    label: "",
    spinner: false,
    title: null,
  };
}

/** Return the names of enabled local linters/language servers in display order. */
export function activeLinterNames(settings?: Settings | null): string[] {
  if (!settings) {
    return [];
  }
  const names: string[] = [];
  if (settings.enableHarper) {
    names.push("Harper");
  }
  if (settings.enableVale) {
    names.push("Vale");
  }
  if (settings.languagetool?.enabled) {
    names.push("LanguageTool");
  }
  return names;
}

/** Return the configured decision model label, or fallback description when active. */
export function activeDecisionName(settings?: Settings | null): string | null {
  if (!settings?.decisionModel.enabled) {
    return null;
  }
  const model = settings.decisionModel.model.trim();
  if (model.length > 0) {
    return model;
  }
  if (settings.decisionModel.fallbackToMainModel) {
    const main = settings.model.trim();
    return main ? `${main} fallback` : "fallback";
  }
  return null;
}

/** Concise summary of the configured pipeline stack shown when idle. */
export function formatConfiguredStack(settings?: Settings | null): {
  summary: string;
  tooltip: string;
} {
  if (!settings) {
    return { summary: "", tooltip: "" };
  }
  const parts: string[] = [];
  const lines: string[] = [];
  const model = settings.model.trim();
  if (model) {
    parts.push(model);
    lines.push(`Proofread model: ${model} (${settings.depth})`);
  } else {
    parts.push("No model selected");
    lines.push("Proofread model: not configured");
  }
  const linters = activeLinterNames(settings);
  if (linters.length > 0) {
    parts.push(...linters);
    lines.push(`Linters: ${linters.join(", ")}`);
  } else {
    lines.push("Linters: off");
  }
  const decisionName = activeDecisionName(settings);
  if (decisionName) {
    parts.push(decisionName);
    lines.push(
      `Decision model: ${decisionName}${settings.depth === "fast" ? " (runs in Thorough mode)" : ""}`,
    );
  }
  return {
    summary: parts.join(" · "),
    tooltip: lines.join("\n"),
  };
}

function formatTotalDuration(totalMs: number | null): string | null {
  if (totalMs === null || totalMs <= 0) {
    return null;
  }
  if (totalMs < 1000) {
    return `${totalMs} ms`;
  }
  return `${(totalMs / 1000).toFixed(1)} s`;
}

function joinParts(parts: (string | null | undefined)[]): string | null {
  const filtered = parts.filter(
    (part): part is string => typeof part === "string" && part.length > 0,
  );
  return filtered.length > 0 ? filtered.join(" · ") : null;
}

/**
 * Derive the pipeline stage shown in the top-right header while linting,
 * proofreading, verifying, or adjudicating, and keep the settled summary
 * visible once a run finishes.
 */
export function deriveActivity(
  output: OutputState,
  decision: DecisionStatus,
  context: ActivityContext = {},
): ActivityState {
  const settings = context.settings ?? null;
  const linters = activeLinterNames(settings);
  const linterList = linters.length > 0 ? linters.join(", ") : null;
  const modelName = output.model?.trim() || settings?.model.trim() || null;
  const decisionName = activeDecisionName(settings);

  if (output.status === "streaming") {
    if (output.retryNote) {
      return {
        active: true,
        stage: "Retrying",
        detail: output.retryNote,
        label: `Retrying: ${output.retryNote}`,
        spinner: true,
        title: null,
      };
    }
    if (!output.started) {
      return {
        active: true,
        stage: "Linters",
        detail: linterList ?? "Checking text",
        label: linterList
          ? `Checking text with ${linterList}…`
          : "Checking text with linters…",
        spinner: true,
        title: null,
      };
    }
    if (output.phase === "Checking draft") {
      return {
        active: true,
        stage: "Draft lint",
        detail: linterList ?? "Verifying draft",
        label: linterList
          ? `Checking draft with ${linterList}…`
          : "Checking draft…",
        spinner: true,
        title: null,
      };
    }
    if (output.phase === "Checking Pass 2 draft") {
      return {
        active: true,
        stage: "Pass 2 lint",
        detail: linterList ?? "Verifying draft",
        label: linterList
          ? `Checking Pass 2 draft with ${linterList}…`
          : "Checking Pass 2 draft…",
        spinner: true,
        title: null,
      };
    }
    if (output.phase === "Checking meaning") {
      const progress =
        output.chunkTotal !== null && output.chunkTotal > 0
          ? `${Math.min((output.chunkIndex ?? 0) + 1, output.chunkTotal)}/${output.chunkTotal}`
          : null;
      const label =
        output.chunkTotal !== null && output.chunkTotal > 0
          ? `Checking meaning ${Math.min((output.chunkIndex ?? 0) + 1, output.chunkTotal)} of ${output.chunkTotal}…`
          : "Checking meaning…";
      return {
        active: true,
        stage: "Decision",
        detail: joinParts([decisionName, progress ? `meaning ${progress}` : "meaning"]),
        label,
        spinner: true,
        title: null,
      };
    }
    if (output.phase === "Pass 2 of 2") {
      const progress =
        output.chunkTotal !== null && output.chunkTotal > 0
          ? `sentence ${output.chunkIndex ?? 1}/${output.chunkTotal}`
          : null;
      const label =
        output.chunkTotal !== null && output.chunkTotal > 0
          ? `Pass 2 of 2 (sentence ${output.chunkIndex ?? 1} of ${output.chunkTotal})…`
          : "Pass 2 of 2…";
      return {
        active: true,
        stage: "Pass 2/2",
        detail: joinParts([modelName, progress]),
        label,
        spinner: true,
        title: null,
      };
    }
    const isPass1Of2 = output.phase === "Pass 1 of 2";
    const stage = isPass1Of2 ? "Pass 1/2" : "Proofread";
    if (output.text.length === 0) {
      return {
        active: true,
        stage,
        detail: joinParts([modelName, "waiting"]),
        label: isPass1Of2
          ? "Pass 1 of 2 — waiting for the model…"
          : "Waiting for the model…",
        spinner: true,
        title: null,
      };
    }
    if (output.chunkTotal !== null && output.chunkTotal > 1) {
      return {
        active: true,
        stage,
        detail: joinParts([
          modelName,
          `chunk ${output.chunkIndex ?? 1}/${output.chunkTotal}`,
        ]),
        label: isPass1Of2
          ? `Pass 1 of 2 (chunk ${output.chunkIndex ?? 1} of ${output.chunkTotal})…`
          : `Writing corrected text (chunk ${output.chunkIndex ?? 1} of ${output.chunkTotal})…`,
        spinner: true,
        title: null,
      };
    }
    return {
      active: true,
      stage,
      detail: modelName,
      label: isPass1Of2
        ? "Pass 1 of 2 — writing corrected text…"
        : "Writing corrected text…",
      spinner: true,
      title: null,
    };
  }

  if (output.status === "done") {
    const isAdjudicating = output.phase === "Adjudicating disagreements";
    if (output.decisionTotal !== null && output.decisionTotal > 0) {
      const current = Math.min((output.decisionIndex ?? 0) + 1, output.decisionTotal);
      return {
        active: true,
        stage: isAdjudicating ? "Disagreements" : "Decision",
        detail: joinParts([
          decisionName,
          `${current}/${output.decisionTotal}`,
        ]),
        label: isAdjudicating
          ? `Adjudicating disagreements ${current} of ${output.decisionTotal}…`
          : `Checking corrections ${current} of ${output.decisionTotal}…`,
        spinner: true,
        title: null,
      };
    }
    if (decision.state === "running") {
      return {
        active: true,
        stage: isAdjudicating ? "Disagreements" : "Decision",
        detail: decisionName,
        label: isAdjudicating
          ? "Adjudicating disagreements…"
          : "Checking corrections…",
        spinner: true,
        title: null,
      };
    }
    if (context.explaining) {
      return {
        active: true,
        stage: "Explaining",
        detail: modelName,
        label: "Summarising corrections…",
        spinner: true,
        title: null,
      };
    }
    if (context.isLinting) {
      return {
        active: true,
        stage: "Linters",
        detail: linterList ?? "Checking text",
        label: linterList
          ? `Linting with ${linterList}…`
          : "Checking text with linters…",
        spinner: true,
        title: null,
      };
    }
    const duration = formatTotalDuration(output.totalMs);
    if (decision.state === "done") {
      const settled = decisionStatusLabel(decision);
      return {
        active: false,
        stage: "Done",
        detail: joinParts([duration, settled]),
        label: settled,
        spinner: false,
        title: formatConfiguredStack(settings).tooltip || null,
      };
    }
    if (decision.state === "failed") {
      const settled = decisionStatusLabel(decision);
      return {
        active: false,
        stage: "Decision",
        detail: settled.replace(/^Decision:\s*/i, ""),
        label: settled,
        spinner: false,
        title: decision.detail ? `Server said: ${decision.detail}` : null,
      };
    }
    if (duration) {
      return {
        active: false,
        stage: "Done",
        detail: joinParts([duration, modelName]),
        label: `Done in ${duration}`,
        spinner: false,
        title: formatConfiguredStack(settings).tooltip || null,
      };
    }
  }

  if (context.isLinting) {
    return {
      active: true,
      stage: "Linters",
      detail: linterList ?? "Checking text",
      label: linterList
        ? `Linting with ${linterList}…`
        : "Checking text with linters…",
      spinner: true,
      title: null,
    };
  }

  return idleActivity();
}
