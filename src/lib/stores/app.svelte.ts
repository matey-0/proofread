import { loadConfig } from "../api";
import type { Preset, Settings, Theme } from "../types";

export class AppStore {
  settings = $state<Settings | null>(null);
  preset = $state<Preset | null>(null);
  error = $state<string | null>(null);
  ready = $state(false);
  harperCount = $state(0);
  valeCount = $state(0);
  valeNotice = $state<string | null>(null);
  private dismissedValeNotice: string | null = null;

  async load(): Promise<void> {
    try {
      const config = await loadConfig();
      this.settings = config.settings;
      this.preset = config.preset;
      this.error = null;
      applyTheme(config.settings.theme);
    } catch (error) {
      this.error = error instanceof Error ? error.message : String(error);
    } finally {
      this.ready = true;
    }
  }

  setLintCounts(harperCount: number, valeCount: number): void {
    this.harperCount = harperCount;
    this.valeCount = valeCount;
  }

  setLintResult(harperCount: number, valeCount: number, valeNotice: string | null): void {
    this.harperCount = harperCount;
    this.valeCount = valeCount;
    if (valeNotice === null) {
      this.valeNotice = null;
      this.dismissedValeNotice = null;
    } else if (valeNotice !== this.dismissedValeNotice) {
      this.valeNotice = valeNotice;
    }
  }

  dismissValeNotice(): void {
    this.dismissedValeNotice = this.valeNotice;
    this.valeNotice = null;
  }
}

export const app = new AppStore();

export function applyTheme(theme: Theme): void {
  let resolved: "dark" | "light";
  if (theme === "system") {
    resolved = window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  } else {
    resolved = theme;
  }
  document.documentElement.dataset.theme = resolved;
}
