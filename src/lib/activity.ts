import { decisionStatusLabel, type DecisionStatus } from "./decision.ts";
import type { OutputState } from "./derived.ts";
import type { Settings } from "./types.ts";

export type EndpointHealth = "unknown" | "checking" | "ok" | "error";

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
  /** Secondary generic engine/progress detail (e.g. "LLM · chunk 2/4"). */
  detail: string | null;
  /** Plain-language combined description of the current stage or settled outcome. */
  label: string;
  /** True while the label describes work in flight and a spinner should turn. */
  spinner: boolean;
  /** Tooltip with extra detail, such as the server's error message or enabled checks. */
  title: string | null;
}

export interface ConfiguredStack {
  /** True when a proofreading model is configured. */
  configured: boolean;
  /** Short warning label only when unconfigured; empty when configured. */
  summary: string;
  /** Tooltip summary of enabled capabilities without specific model names. */
  tooltip: string;
}

export interface IdleStatus {
  /** Visual state of the status indicator when idle. */
  dot: "unlit" | "checking" | "error";
  /** Text shown beside the indicator only when attention is needed; null at normal idle. */
  label: string | null;
  /** Accessible button label. */
  ariaLabel: string;
  /** Hover tooltip without specific model names. */
  title: string;
  /** Click behaviour: recheck endpoint health, or open Settings when unconfigured. */
  action: "recheck" | "settings";
  /** True when reporting an offline server error. */
  warning: boolean;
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

/** Return whether a decision check is enabled and configured (or using fallback). */
export function isDecisionEnabled(settings?: Settings | null): boolean {
  if (!settings?.decisionModel.enabled) {
    return false;
  }
  return (
    settings.decisionModel.model.trim().length > 0 ||
    Boolean(settings.decisionModel.fallbackToMainModel)
  );
}

function stackLines(settings: Settings, llmStatus: string): string[] {
  const lines = [`LLM: ${llmStatus}`];
  const linters = activeLinterNames(settings);
  lines.push(
    linters.length > 0 ? `Linters: ${linters.join(", ")}` : "Linters: off",
  );
  if (isDecisionEnabled(settings)) {
    lines.push("Decision: on");
  }
  return lines;
}

/** Concise capability summary without specific model names (full list in tooltip). */
export function formatConfiguredStack(
  settings?: Settings | null,
): ConfiguredStack {
  if (!settings) {
    return { configured: false, summary: "", tooltip: "" };
  }
  const configured = settings.model.trim().length > 0;
  return {
    configured,
    summary: configured ? "" : "No model",
    tooltip: stackLines(
      settings,
      configured ? "configured" : "not configured",
    ).join("\n"),
  };
}

/** Derive the minimal top-bar status shown when no pipeline stage is active. */
export function deriveIdleStatus(
  settings?: Settings | null,
  endpointHealth: EndpointHealth = "unknown",
): IdleStatus | null {
  if (!settings) {
    return null;
  }
  const configured = settings.model.trim().length > 0;
  if (!configured) {
    return {
      dot: "unlit",
      label: "No model",
      ariaLabel: "No model configured. Open settings",
      title: [
        ...stackLines(settings, "not configured"),
        "Click to open Settings",
      ].join("\n"),
      action: "settings",
      warning: false,
    };
  }
  if (endpointHealth === "error") {
    return {
      dot: "error",
      label: "Offline",
      ariaLabel: "LLM server offline. Click to recheck",
      title: [
        ...stackLines(settings, "offline"),
        "Click to recheck server status",
      ].join("\n"),
      action: "recheck",
      warning: true,
    };
  }
  if (endpointHealth === "checking") {
    return {
      dot: "checking",
      label: null,
      ariaLabel: "Checking server status",
      title: "Checking server status…",
      action: "recheck",
      warning: false,
    };
  }
  const llmStatus = endpointHealth === "ok" ? "ready" : "configured";
  return {
    dot: "unlit",
    label: null,
    ariaLabel:
      endpointHealth === "ok"
        ? "LLM server ready. Click to recheck"
        : "Check server status",
    title: [
      ...stackLines(settings, llmStatus),
      "Click to recheck server status",
    ].join("\n"),
    action: "recheck",
    warning: false,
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
        detail: progress ? `meaning ${progress}` : "meaning",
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
        detail: joinParts(["LLM", progress]),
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
        detail: "LLM · waiting",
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
        detail: `LLM · chunk ${output.chunkIndex ?? 1}/${output.chunkTotal}`,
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
      detail: "LLM",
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
        detail: isAdjudicating
          ? `Decision · ${current}/${output.decisionTotal}`
          : `${current}/${output.decisionTotal}`,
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
        detail: isAdjudicating ? "Decision" : null,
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
        detail: "LLM",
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
    const stackTooltip = formatConfiguredStack(settings).tooltip;
    const decisionTooltip =
      decision.state === "done" ? decisionStatusLabel(decision) : null;
    const combinedTooltip = [decisionTooltip, stackTooltip]
      .filter((part): part is string => Boolean(part && part.length > 0))
      .join("\n");
    if (duration || decision.state === "done") {
      return {
        active: false,
        stage: "Done",
        detail: duration,
        label: duration ? `Done in ${duration}` : "Done",
        spinner: false,
        title: combinedTooltip || null,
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
