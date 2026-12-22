import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  LintResult,
  Mode,
  Preset,
  PresetSummary,
  Provider,
  Settings,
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

export function listModels(provider: Provider, timeoutSec: number): Promise<string[]> {
  return invoke<string[]>("list_models", { provider, timeoutSec });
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
