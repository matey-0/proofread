import { invoke } from "@tauri-apps/api/core";
import type { AppConfig, LintResult, Preset, Settings } from "./types";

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

export function listPresets(): Promise<string[]> {
  return invoke<string[]>("list_presets");
}

export function lint(text: string, preset: Preset, settings: Settings): Promise<LintResult> {
  return invoke<LintResult>("lint", { text, preset, settings });
}
