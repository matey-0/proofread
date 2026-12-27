import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  BasicProofreadResult,
  Correction,
  DecisionTestResult,
  ExplanationResult,
  LintResult,
  LocalAnalysis,
  Mode,
  Preset,
  PresetSummary,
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

export function loadPreset(slug: string): Promise<Preset> {
  return invoke<Preset>("load_preset", { slug });
}

export function savePreset(slug: string, preset: Preset): Promise<void> {
  return invoke<void>("save_preset", { slug, preset });
}

export function listPresets(): Promise<PresetSummary[]> {
  return invoke<PresetSummary[]>("list_presets");
}

export function savePresetAs(name: string, preset: Preset): Promise<string> {
  return invoke<string>("save_preset_as", { name, preset });
}

export function renamePreset(
  oldSlug: string,
  newName: string,
  preset: Preset,
): Promise<string> {
  return invoke<string>("rename_preset", { oldSlug, newName, preset });
}

export function deletePreset(slug: string): Promise<string | null> {
  return invoke<string | null>("delete_preset", { slug });
}

export function lint(text: string, preset: Preset, settings: Settings): Promise<LintResult> {
  return invoke<LintResult>("lint", { text, preset, settings });
}

export function basicProofread(
  text: string,
  preset: Preset,
  settings: Settings,
): Promise<BasicProofreadResult> {
  return invoke<BasicProofreadResult>("basic_proofread", { text, preset, settings });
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
  preset: Preset,
  settings: Settings,
  mode: Mode,
): Promise<void> {
  return invoke<void>("start_proofread", { runId, text, preset, settings, mode });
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
  preset: Preset,
  settings: Settings,
  mode: Mode,
): Promise<StyleAnalysis> {
  return invoke<StyleAnalysis>("run_style_analysis", {
    text,
    preset,
    settings,
    mode,
  });
}

export function runReadabilityAnalysis(
  text: string,
  settings: Settings,
  mode: Mode,
): Promise<ReadabilityAssessment> {
  return invoke<ReadabilityAssessment>("run_readability_analysis", {
    text,
    settings,
    mode,
  });
}

export function runRepetitionAnalysis(
  text: string,
  settings: Settings,
  mode: Mode,
): Promise<RepetitionResult> {
  return invoke<RepetitionResult>("run_repetition_analysis", {
    text,
    settings,
    mode,
  });
}

export function runExplanation(
  corrections: Correction[],
  preset: Preset,
  settings: Settings,
  mode: Mode,
): Promise<ExplanationResult> {
  return invoke<ExplanationResult>("run_explanation", {
    corrections,
    preset,
    settings,
    mode,
  });
}

export function exportText(path: string, contents: string): Promise<void> {
  return invoke<void>("write_export_file", { path, contents });
}
