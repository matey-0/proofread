import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  Correction,
  DecisionTestResult,
  ExplanationResult,
  LintResult,
  LocalAnalysis,
  Provider,
  ReadabilityAssessment,
  RepetitionResult,
  Settings,
  StyleAnalysis,
} from "./types";

export function loadConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("load_config");
}

export function loadSettings(): Promise<Settings> {
  return invoke<Settings>("load_settings");
}

export function saveSettings(settings: Settings): Promise<void> {
  return invoke<void>("save_settings", { settings });
}

export function lint(text: string, settings: Settings): Promise<LintResult> {
  return invoke<LintResult>("lint", { text, settings });
}

export function listModels(provider: Provider, timeoutSec: number): Promise<string[]> {
  return invoke<string[]>("list_models", { provider, timeoutSec });
}

export function testDecisionModel(
  provider: Provider,
  model: string,
  timeoutSec: number,
): Promise<DecisionTestResult> {
  return invoke<DecisionTestResult>("test_decision_model", {
    provider,
    model,
    timeoutSec,
  });
}

export function startProofread(
  runId: number,
  text: string,
  settings: Settings,
): Promise<void> {
  return invoke<void>("start_proofread", { runId, text, settings });
}

export function stopProofread(): Promise<boolean> {
  return invoke<boolean>("stop_proofread");
}

export function analyzeText(text: string, wpm: number): Promise<LocalAnalysis> {
  return invoke<LocalAnalysis>("analyze_text", { text, wpm });
}

export function cancelAnalysis(): Promise<void> {
  return invoke<void>("cancel_analysis");
}

export function runStyleAnalysis(
  text: string,
  settings: Settings,
): Promise<StyleAnalysis> {
  return invoke<StyleAnalysis>("run_style_analysis", {
    text,
    settings,
  });
}

export function runReadabilityAnalysis(
  text: string,
  settings: Settings,
): Promise<ReadabilityAssessment> {
  return invoke<ReadabilityAssessment>("run_readability_analysis", {
    text,
    settings,
  });
}

export function runRepetitionAnalysis(
  text: string,
  settings: Settings,
): Promise<RepetitionResult> {
  return invoke<RepetitionResult>("run_repetition_analysis", {
    text,
    settings,
  });
}

export function runExplanation(
  corrections: Correction[],
  settings: Settings,
  original?: string,
): Promise<ExplanationResult> {
  return invoke<ExplanationResult>("run_explanation", {
    corrections,
    settings,
    original: original ?? null,
  });
}

export function exportText(path: string, contents: string): Promise<void> {
  return invoke<void>("write_export_file", { path, contents });
}
