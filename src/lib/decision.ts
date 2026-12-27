import type { DecisionTestResult } from "./types";

export interface DecisionStatus {
  state: "off" | "running" | "done" | "failed";
  checked: number;
  total: number;
  explanation: string | null;
  detail: string | null;
}

export function emptyDecisionStatus(): DecisionStatus {
  return { state: "off", checked: 0, total: 0, explanation: null, detail: null };
}

export function formatDecisionDuration(ms: number): string {
  return ms >= 1000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.round(ms)} ms`;
}

export function decisionStatusLabel(status: DecisionStatus): string {
  switch (status.state) {
    case "off":
      return "Decision: off";
    case "running":
      return status.total > 0
        ? `Decision: checking ${status.checked}/${status.total}`
        : "Decision: checking";
    case "done":
      return status.checked === 0
        ? "Decision: no eligible changes"
        : `Decision: ${status.checked} ${status.checked === 1 ? "change" : "changes"} checked`;
    case "failed":
      return `Decision: failed — ${status.explanation ?? "unknown reason"}`;
  }
}

export function decisionStatusTitle(status: DecisionStatus): string {
  const label = decisionStatusLabel(status);
  if (status.state === "failed" && status.detail) {
    return `${label}\nServer said: ${status.detail}`;
  }
  return label;
}

/** Suggestions from the provider's model list, filtered by the typed text. */
export function decisionModelSuggestions(models: string[], typed: string): string[] {
  const query = typed.trim().toLowerCase();
  if (!query) {
    return models;
  }
  return models.filter((model) => model.toLowerCase().includes(query));
}

export function decisionTestText(result: DecisionTestResult): {
  ok: boolean;
  headline: string;
  detail: string | null;
} {
  if (result.ok) {
    return {
      ok: true,
      headline: `Model “${result.model ?? "unknown"}” answered in ${formatDecisionDuration(result.elapsedMs ?? 0)}.`,
      detail: null,
    };
  }
  return {
    ok: false,
    headline: result.explanation ?? "The decision check failed.",
    detail: result.message && result.message.trim().length > 0 ? result.message : null,
  };
}
