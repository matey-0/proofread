import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  Correction,
  DecisionTestResult,
  ExplanationResult,
  FeedbackEntryInput,
  FeedbackLogStatus,
  LanguageToolTestResult,
  LintResult,
  LocalAnalysis,
  Provider,
  ReadabilityAssessment,
  RepetitionResult,
  Settings,
  StyleAnalysis,
  ValeStatus,
  ValeSyncResult,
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

export function testLanguageTool(
  baseUrl: string,
  timeoutSec: number,
): Promise<LanguageToolTestResult> {
  return invoke<LanguageToolTestResult>("test_languagetool", {
    baseUrl,
    timeoutSec,
  });
}

export function getValeStatus(valePath?: string | null): Promise<ValeStatus> {
  return invoke<ValeStatus>("get_vale_status", {
    valePath: valePath ?? null,
  });
}

export function runValeSync(valePath?: string | null): Promise<ValeSyncResult> {
  return invoke<ValeSyncResult>("run_vale_sync", {
    valePath: valePath ?? null,
  });
}

export function readDroppedTextFile(path: string): Promise<string> {
  return invoke<string>("read_dropped_text_file", { path });
}

export function takeInitialFileText(): Promise<string | null> {
  return invoke<string | null>("take_initial_file_text");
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

export function loadDictionary(): Promise<string[]> {
  return invoke<string[]>("load_dictionary");
}

export function addToDictionary(term: string): Promise<string[]> {
  return invoke<string[]>("add_to_dictionary", { term });
}

export function removeFromDictionary(term: string): Promise<string[]> {
  return invoke<string[]>("remove_from_dictionary", { term });
}

export function logFeedback(
  entry: FeedbackEntryInput,
  settings: Settings,
): Promise<void> {
  return invoke<void>("log_feedback", { entry, settings });
}

export function getFeedbackLogStatus(): Promise<FeedbackLogStatus> {
  return invoke<FeedbackLogStatus>("get_feedback_log_status");
}

export function deleteFeedbackLog(): Promise<void> {
  return invoke<void>("delete_feedback_log");
}
