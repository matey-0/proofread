import {
  deletePreset as deletePresetRequest,
  listPresets,
  loadConfig,
  loadPreset as loadPresetRequest,
  renamePreset as renamePresetRequest,
  savePreset as savePresetRequest,
  savePresetAs as savePresetAsRequest,
  saveSettings,
  startProofread,
  stopProofread,
} from "../api";
import { resolveOutput } from "../corrections";
import {
  type Correction,
  type CorrectionState,
  type LlmEvent,
  type Mode,
  type ModeConfig,
  type Preset,
  type PresetSummary,
  type Settings,
  type Theme,
} from "../types";

const AUTO_PROOFREAD_DEBOUNCE_MS = 800;

export type OutputStatus = "idle" | "streaming" | "done" | "error" | "cancelled";

export interface OutputState {
  status: OutputStatus;
  text: string;
  sourceText: string;
  corrections: Correction[];
  addedWords: number;
  removedWords: number;
  correctionStates: Record<string, CorrectionState>;
  selectedCorrectionId: string | null;
  runId: number | null;
  model: string | null;
  provider: string | null;
  error: string | null;
  warning: string | null;
  retryNote: string | null;
  firstTokenMs: number | null;
  totalMs: number | null;
}

function emptyOutput(): OutputState {
  return {
    status: "idle",
    text: "",
    sourceText: "",
    corrections: [],
    addedWords: 0,
    removedWords: 0,
    correctionStates: {},
    selectedCorrectionId: null,
    runId: null,
    model: null,
    provider: null,
    error: null,
    warning: null,
    retryNote: null,
    firstTokenMs: null,
    totalMs: null,
  };
}

function errorMessage(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

export class AppStore {
  settings = $state<Settings | null>(null);
  preset = $state<Preset | null>(null);
  error = $state<string | null>(null);
  ready = $state(false);
  harperCount = $state(0);
  valeCount = $state(0);
  valeNotice = $state<string | null>(null);
  inputText = $state("");
  output = $state<OutputState>(emptyOutput());
  outputView = $state<"diff" | "clean">("diff");
  settingsOpen = $state(false);
  presetPopoverOpen = $state(false);
  presets = $state<PresetSummary[]>([]);
  presetDirty = $state(false);
  presetError = $state<string | null>(null);
  lintNonce = $state(0);
  private dismissedValeNotice: string | null = null;
  private nextRunId = 1;
  private autoProofreadTimer: ReturnType<typeof setTimeout> | undefined;
  private lastProofreadText: string | null = null;

  async load(): Promise<void> {
    try {
      const config = await loadConfig();
      this.settings = config.settings;
      this.preset = config.preset;
      this.presetDirty = false;
      this.error = null;
      applyTheme(config.settings.theme);
      try {
        this.presets = await listPresets();
      } catch (listError) {
        this.presetError = `Couldn't list presets: ${errorMessage(listError)}`;
      }
    } catch (error) {
      this.error = `Couldn't load settings: ${errorMessage(error)}`;
    } finally {
      this.ready = true;
    }
  }

  get isStreaming(): boolean {
    return this.output.status === "streaming";
  }

  get activePresetSlug(): string {
    return this.settings?.activePreset ?? "default-uk";
  }

  get isDefaultPreset(): boolean {
    return this.activePresetSlug === "default-uk";
  }

  /** True when the input has changed since the run that produced the corrections. */
  get correctionsStale(): boolean {
    return (
      this.output.status === "done" && this.inputText !== this.output.sourceText
    );
  }

  get displayedText(): string {
    const output = this.output;
    if (output.status !== "done") {
      return output.text;
    }
    return resolveOutput(output.sourceText, output.corrections, output.correctionStates);
  }

  correctionState(id: string): CorrectionState {
    return this.output.correctionStates[id] ?? "pending";
  }

  setCorrectionState(id: string, state: CorrectionState): void {
    if (this.correctionsStale) {
      return;
    }
    if (!(id in this.output.correctionStates)) {
      return;
    }
    this.output = {
      ...this.output,
      correctionStates: { ...this.output.correctionStates, [id]: state },
    };
  }

  acceptCorrection(id: string): void {
    this.setCorrectionState(id, "accepted");
  }

  rejectCorrection(id: string): void {
    this.setCorrectionState(id, "rejected");
  }

  undoCorrection(id: string): void {
    this.setCorrectionState(id, "pending");
  }

  acceptAll(): void {
    if (this.correctionsStale) {
      return;
    }
    const correctionStates: Record<string, CorrectionState> = {};
    for (const correction of this.output.corrections) {
      correctionStates[correction.id] = "accepted";
    }
    this.output = { ...this.output, correctionStates };
  }

  rejectAll(): void {
    if (this.correctionsStale) {
      return;
    }
    const correctionStates: Record<string, CorrectionState> = {};
    for (const correction of this.output.corrections) {
      correctionStates[correction.id] = "rejected";
    }
    this.output = { ...this.output, correctionStates };
  }

  selectCorrection(id: string | null): void {
    if (this.output.selectedCorrectionId === id) {
      return;
    }
    this.output = { ...this.output, selectedCorrectionId: id };
  }

  clearSelection(): void {
    if (this.output.selectedCorrectionId === null) {
      return;
    }
    this.output = { ...this.output, selectedCorrectionId: null };
  }

  setOutputView(view: "diff" | "clean"): void {
    this.outputView = view;
  }

  toggleOutputView(): void {
    this.outputView = this.outputView === "diff" ? "clean" : "diff";
  }

  get activeModeConfig(): ModeConfig | null {
    const settings = this.settings;
    if (!settings) {
      return null;
    }
    if (settings.activeMode === "standard") {
      return settings.modes.standard;
    }
    if (settings.activeMode === "best") {
      return settings.modes.best;
    }
    return null;
  }

  async setMode(mode: Mode): Promise<void> {
    const settings = this.settings;
    if (!settings || settings.activeMode === mode) {
      return;
    }
    this.cancelAutoProofread();
    const previous = settings.activeMode;
    const runIdAtStart = this.output.runId;
    settings.activeMode = mode;
    let stopped = false;
    if (this.output.status === "streaming") {
      try {
        await stopProofread();
        stopped = true;
      } catch {
        // The old run is invalidated by switching modes either way.
      }
    }
    try {
      await saveSettings(settings);
    } catch (error) {
      settings.activeMode = previous;
      if (
        stopped &&
        this.output.runId === runIdAtStart &&
        this.output.status === "streaming"
      ) {
        this.output = { ...this.output, status: "cancelled", retryNote: null };
      }
      this.error = `Couldn't save the mode: ${errorMessage(error)}`;
      return;
    }
    this.error = null;
    // If the user started a new run while the save was in flight, keep its
    // output instead of clearing it.
    if (this.output.runId === runIdAtStart) {
      this.output = emptyOutput();
      this.outputView = "diff";
    }
  }

  setInputText(text: string): void {
    if (text === this.inputText) {
      return;
    }
    this.inputText = text;
    this.cancelAutoProofread();
  }

  updatePreset(patch: Partial<Preset>): void {
    const current = this.preset;
    if (!current) {
      return;
    }
    const next: Preset = { ...current, ...patch };
    if (patch.context !== undefined) {
      next.context = patch.context.slice(0, 500);
    }
    const changed = (Object.keys(patch) as (keyof Preset)[]).some(
      (key) => next[key] !== current[key],
    );
    if (!changed) {
      return;
    }
    this.preset = next;
    this.presetDirty = true;
    this.presetError = null;
    this.scheduleAutoProofread();
  }

  requestLint(): void {
    this.lintNonce += 1;
  }

  async runProofread(): Promise<void> {
    const settings = this.settings;
    const preset = this.preset;
    if (!settings || !preset) {
      return;
    }
    const text = this.inputText;
    if (text.trim().length === 0) {
      return;
    }
    this.cancelAutoProofread();
    this.lastProofreadText = text;
    this.requestLint();
    if (settings.activeMode === "basic") {
      return;
    }

    const runId = this.nextRunId++;
    const modeConfig =
      settings.activeMode === "standard" ? settings.modes.standard : settings.modes.best;
    this.output = {
      ...emptyOutput(),
      status: "streaming",
      runId,
      sourceText: text,
      model: modeConfig.model || null,
      provider: modeConfig.provider || null,
    };

    try {
      await startProofread(runId, text, preset, settings, settings.activeMode);
    } catch (error) {
      if (this.output.runId === runId) {
        this.output = {
          ...this.output,
          status: "error",
          error: errorMessage(error),
        };
      }
    }
  }

  async stop(): Promise<void> {
    if (this.output.status !== "streaming") {
      return;
    }
    const runId = this.output.runId;
    try {
      const stopped = await stopProofread();
      if (
        stopped &&
        this.output.status === "streaming" &&
        this.output.runId === runId
      ) {
        this.output = {
          ...this.output,
          status: "cancelled",
          retryNote: null,
        };
      }
    } catch (error) {
      if (this.output.runId === runId) {
        this.output = {
          ...this.output,
          status: "error",
          error: errorMessage(error),
          retryNote: null,
        };
      }
    }
  }

  handleLlmEvent(event: LlmEvent): void {
    const output = this.output;
    if (output.runId !== event.runId) {
      return;
    }
    // After Stop, ignore late progress from the cancelled run but still accept
    // a final done/error if the request had already finished on the backend.
    if (
      output.status === "cancelled" &&
      (event.kind === "started" || event.kind === "snapshot" || event.kind === "retry")
    ) {
      return;
    }
    switch (event.kind) {
      case "started":
        this.output = {
          ...output,
          provider: event.provider ?? output.provider,
          model: event.model ?? output.model,
        };
        break;
      case "snapshot":
        if (event.text !== null) {
          this.output = { ...output, status: "streaming", text: event.text };
        }
        break;
      case "retry":
        this.output = {
          ...output,
          status: "streaming",
          text: "",
          retryNote: event.message ?? "Retrying with a stricter prompt…",
        };
        break;
      case "done": {
        const corrections = event.diff?.corrections ?? [];
        const correctionStates: Record<string, CorrectionState> = {};
        for (const correction of corrections) {
          correctionStates[correction.id] = "pending";
        }
        this.output = {
          ...output,
          status: "done",
          text: event.text ?? output.text,
          corrections,
          addedWords: event.diff?.addedWords ?? 0,
          removedWords: event.diff?.removedWords ?? 0,
          correctionStates,
          selectedCorrectionId: null,
          error: null,
          warning: event.warning,
          retryNote: null,
          firstTokenMs: event.firstTokenMs ?? output.firstTokenMs,
          totalMs: event.totalMs ?? output.totalMs,
        };
        this.outputView = "diff";
        break;
      }
      case "error":
        this.output = {
          ...output,
          status: "error",
          error: event.message ?? "The model request failed.",
          retryNote: null,
        };
        break;
      case "cancelled":
        this.output = { ...output, status: "cancelled", retryNote: null };
        break;
    }
  }

  openSettings(): void {
    this.presetPopoverOpen = false;
    this.settingsOpen = true;
  }

  closeSettings(): void {
    this.settingsOpen = false;
  }

  togglePresetPopover(): void {
    if (this.presetPopoverOpen) {
      this.closePresetPopover();
    } else {
      this.openPresetPopover();
    }
  }

  openPresetPopover(): void {
    if (!this.preset) {
      return;
    }
    this.presetPopoverOpen = true;
    this.presetError = null;
    void this.refreshPresets();
  }

  closePresetPopover(): void {
    this.presetPopoverOpen = false;
  }

  async refreshPresets(): Promise<void> {
    try {
      this.presets = await listPresets();
    } catch (error) {
      this.presetError = `Couldn't list presets: ${errorMessage(error)}`;
    }
  }

  async selectPreset(slug: string): Promise<boolean> {
    const settings = this.settings;
    if (!settings) {
      return false;
    }
    if (settings.activePreset === slug) {
      return true;
    }
    this.presetError = null;
    try {
      const preset = await loadPresetRequest(slug);
      const nextSettings = { ...settings, activePreset: slug };
      await saveSettings(nextSettings);
      this.settings = nextSettings;
      this.preset = preset;
      this.presetDirty = false;
      this.scheduleAutoProofread();
      return true;
    } catch (error) {
      this.presetError = `Couldn't switch preset: ${errorMessage(error)}`;
      return false;
    }
  }

  async savePreset(): Promise<boolean> {
    const settings = this.settings;
    const preset = this.preset;
    if (!settings || !preset) {
      return false;
    }
    this.presetError = null;
    try {
      await savePresetRequest(settings.activePreset, preset);
      this.presetDirty = false;
      await this.refreshPresets();
      return true;
    } catch (error) {
      this.presetError = `Couldn't save preset: ${errorMessage(error)}`;
      return false;
    }
  }

  async savePresetAs(name: string): Promise<boolean> {
    const settings = this.settings;
    const preset = this.preset;
    if (!settings || !preset) {
      return false;
    }
    const trimmed = name.trim();
    if (!trimmed) {
      this.presetError = "Preset name cannot be empty.";
      return false;
    }
    this.presetError = null;
    const updated = { ...preset, name: trimmed };
    try {
      const slug = await savePresetAsRequest(trimmed, updated);
      this.settings = { ...settings, activePreset: slug };
      this.preset = updated;
      this.presetDirty = false;
      await this.refreshPresets();
      return true;
    } catch (error) {
      this.presetError = `Couldn't save preset: ${errorMessage(error)}`;
      return false;
    }
  }

  async renamePreset(newName: string): Promise<boolean> {
    const settings = this.settings;
    const preset = this.preset;
    if (!settings || !preset) {
      return false;
    }
    const trimmed = newName.trim();
    if (!trimmed) {
      this.presetError = "Preset name cannot be empty.";
      return false;
    }
    this.presetError = null;
    const updated = { ...preset, name: trimmed };
    try {
      const newSlug = await renamePresetRequest(
        settings.activePreset,
        trimmed,
        updated,
      );
      this.preset = updated;
      if (newSlug !== settings.activePreset) {
        this.settings = { ...settings, activePreset: newSlug };
      }
      this.presetDirty = false;
      await this.refreshPresets();
      return true;
    } catch (error) {
      this.presetError = `Couldn't rename preset: ${errorMessage(error)}`;
      return false;
    }
  }

  async deletePreset(slug: string): Promise<boolean> {
    const settings = this.settings;
    if (!settings) {
      return false;
    }
    this.presetError = null;
    try {
      const nextActive = await deletePresetRequest(slug);
      if (nextActive !== null) {
        const nextPreset = await loadPresetRequest(nextActive);
        this.settings = { ...settings, activePreset: nextActive };
        this.preset = nextPreset;
        this.presetDirty = false;
      }
      await this.refreshPresets();
      if (nextActive !== null) {
        this.scheduleAutoProofread();
      }
      return true;
    } catch (error) {
      this.presetError = `Couldn't delete preset: ${errorMessage(error)}`;
      return false;
    }
  }

  private shouldAutoProofread(): boolean {
    return Boolean(
      this.settings &&
        this.preset &&
        this.inputText.trim().length > 0 &&
        this.lastProofreadText === this.inputText,
    );
  }

  private scheduleAutoProofread(): void {
    this.cancelAutoProofread();
    if (!this.shouldAutoProofread()) {
      return;
    }
    this.autoProofreadTimer = setTimeout(() => {
      this.autoProofreadTimer = undefined;
      if (this.shouldAutoProofread()) {
        void this.runProofread();
      }
    }, AUTO_PROOFREAD_DEBOUNCE_MS);
  }

  private cancelAutoProofread(): void {
    if (this.autoProofreadTimer !== undefined) {
      clearTimeout(this.autoProofreadTimer);
      this.autoProofreadTimer = undefined;
    }
  }

  async persistSettings(settings: Settings): Promise<void> {
    await saveSettings(settings);
    this.settings = settings;
    this.error = null;
    applyTheme(settings.theme);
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
