import { loadConfig } from "../api";
import type { Preset, Settings, Theme } from "../types";

export class AppStore {
  settings = $state<Settings | null>(null);
  preset = $state<Preset | null>(null);
  error = $state<string | null>(null);
  ready = $state(false);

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
