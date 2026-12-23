import {
  readText as readClipboardText,
  writeText as writeClipboardText,
} from "@tauri-apps/plugin-clipboard-manager";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  analyzeText,
  cancelAnalysis,
  deletePreset as deletePresetRequest,
  exportText,
  listModels,
  listPresets,
  loadConfig,
  loadPreset as loadPresetRequest,
  renamePreset as renamePresetRequest,
  runExplanation,
  runReadabilityAnalysis,
  runStyleAnalysis,
  savePreset as savePresetRequest,
  savePresetAs as savePresetAsRequest,
  saveSettings,
  startProofread,
  stopProofread,
} from "../api";
import {
  clampReadingWpm,
  DEFAULT_READING_WPM,
  hashText,
  readabilityLevelLabel,
} from "../analysis";
import { resolveOutput } from "../corrections";
import {
  type Correction,
  type CorrectionState,
  type LlmEvent,
  type LocalAnalysis,
  type Mode,
  type ModeConfig,
  type Preset,
  type PresetSummary,
  type Provider,
  type ReadabilityAssessment,
  type Settings,
  type Statistics,
  type StyleAnalysis,
  type Theme,
} from "../types";

const AUTO_PROOFREAD_DEBOUNCE_MS = 800;

export type OutputStatus = "idle" | "streaming" | "done" | "error" | "cancelled";
export type AnalysisTab = "corrections" | "style" | "repetition" | "statistics";

export interface RepetitionSelection {
  kind: "word" | "phrase";
  text: string;
  /** Surface forms (or phrase) to highlight in the output. */
  variants: string[];
}

export interface StyleAnalysisState {
  status: "idle" | "loading" | "done" | "error";
  data: StyleAnalysis | null;
  error: string | null;
  key: string | null;
}

export interface ReadabilityState {
  status: "idle" | "loading" | "done" | "error";
  data: ReadabilityAssessment | null;
  error: string | null;
  key: string | null;
}

export interface DisplayedReadability {
  level: string;
  score: number;
  estimated: boolean;
}

export interface ExplanationState {
  status: "idle" | "loading" | "done" | "error";
  summary: string | null;
  reasons: Record<string, string>;
  error: string | null;
}

function emptyStyleState(): StyleAnalysisState {
  return { status: "idle", data: null, error: null, key: null };
}

function emptyReadabilityState(): ReadabilityState {
  return { status: "idle", data: null, error: null, key: null };
}

function emptyExplanationState(): ExplanationState {
  return { status: "idle", summary: null, reasons: {}, error: null };
}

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
  analysisTab = $state<AnalysisTab>("corrections");
  analysis = $state<LocalAnalysis | null>(null);
  originalStats = $state<Statistics | null>(null);
  analysisLoading = $state(false);
  analysisError = $state<string | null>(null);
  analysisWpm = $state(DEFAULT_READING_WPM);
  statsUseOriginal = $state(false);
  selectedRepetition = $state<RepetitionSelection | null>(null);
  styleState = $state<StyleAnalysisState>(emptyStyleState());
  styleCache = $state<Record<string, StyleAnalysis>>({});
  readabilityState = $state<ReadabilityState>(emptyReadabilityState());
  readabilityCache = $state<Record<string, ReadabilityAssessment>>({});
  explanation = $state<ExplanationState>(emptyExplanationState());
  endpointHealth = $state<"unknown" | "checking" | "ok" | "error">("unknown");
  outputNotice = $state<string | null>(null);
  focusInputNonce = $state(0);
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
  private analysisRequestId = 0;
  private styleRequestId = 0;
  private readabilityRequestId = 0;
  private explanationRequestId = 0;
  private endpointHealthRequestId = 0;
  private outputNoticeTimer: ReturnType<typeof setTimeout> | undefined;

  async load(): Promise<void> {
    try {
      const config = await loadConfig();
      this.settings = config.settings;
      this.preset = config.preset;
      this.presetDirty = false;
      this.error = null;
      applyTheme(config.settings.theme);
      void this.checkEndpointHealth();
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

  get activeProvider(): Provider | null {
    const settings = this.settings;
    if (!settings) {
      return null;
    }
    const config =
      settings.activeMode === "standard"
        ? settings.modes.standard
        : settings.activeMode === "best"
          ? settings.modes.best
          : null;
    if (!config) {
      return null;
    }
    return (
      settings.providers.find((provider) => provider.id === config.provider) ??
      null
    );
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

  get displayedStatistics(): Statistics | null {
    if (!this.analysis) {
      return null;
    }
    if (this.statsUseOriginal && this.originalStats) {
      return this.originalStats;
    }
    return this.analysis.statistics;
  }

  private get statsText(): string {
    const output = this.output;
    if (this.statsUseOriginal && output.sourceText.length > 0) {
      return output.sourceText;
    }
    return output.text;
  }

  /** LLM readability in Standard/Best; local formula labelled estimate otherwise. */
  get displayedReadability(): DisplayedReadability | null {
    const stats = this.displayedStatistics;
    if (!stats) {
      return null;
    }
    const key = hashText(this.statsText);
    const assessment =
      this.settings?.activeMode !== "basic" &&
      this.readabilityState.status === "done" &&
      this.readabilityState.key === key
        ? this.readabilityState.data
        : null;
    if (assessment) {
      return {
        level: readabilityLevelLabel(assessment.level),
        score: assessment.score,
        estimated: false,
      };
    }
    return {
      level: stats.readabilityLabel,
      score: stats.complexityScore,
      estimated: true,
    };
  }

  async checkEndpointHealth(): Promise<void> {
    const provider = this.activeProvider;
    if (!provider || provider.baseUrl.trim().length === 0) {
      this.endpointHealthRequestId += 1;
      this.endpointHealth = "unknown";
      return;
    }
    const requestId = ++this.endpointHealthRequestId;
    const timeout = Math.max(
      1,
      Math.min(this.settings?.requestTimeoutSec ?? 5, 5),
    );
    this.endpointHealth = "checking";
    try {
      await listModels(provider, timeout);
      if (requestId !== this.endpointHealthRequestId) {
        return;
      }
      this.endpointHealth = "ok";
    } catch {
      if (requestId !== this.endpointHealthRequestId) {
        return;
      }
      this.endpointHealth = "error";
    }
  }

  clearOutputNotice(): void {
    if (this.outputNoticeTimer !== undefined) {
      clearTimeout(this.outputNoticeTimer);
      this.outputNoticeTimer = undefined;
    }
    this.outputNotice = null;
  }

  dismissError(): void {
    this.error = null;
  }

  showOutputNotice(message: string): void {
    this.clearOutputNotice();
    this.outputNotice = message;
    this.outputNoticeTimer = setTimeout(() => {
      this.outputNotice = null;
      this.outputNoticeTimer = undefined;
    }, 1800);
  }

  /** Copy the clean corrected text with accepted/rejected state applied. */
  async copyOutput(): Promise<void> {
    const text = this.output.status === "done" ? this.displayedText : "";
    if (text.length === 0) {
      return;
    }
    try {
      await writeClipboardText(text);
      this.error = null;
      this.showOutputNotice("Copied");
    } catch (error) {
      this.error = `Couldn't copy the text: ${errorMessage(error)}`;
    }
  }

  private async readClipboard(): Promise<string | null> {
    try {
      return await readClipboardText();
    } catch (error) {
      this.error = `Couldn't read the clipboard: ${errorMessage(error)}`;
      return null;
    }
  }

  async pasteFromClipboard(): Promise<void> {
    const text = await this.readClipboard();
    if (text === null) {
      return;
    }
    if (text.trim().length === 0) {
      this.error = "The clipboard has no text to paste.";
      return;
    }
    this.error = null;
    this.setInputText(text);
    this.focusInputNonce += 1;
  }

  async pasteAndProofread(): Promise<void> {
    const text = await this.readClipboard();
    if (text === null) {
      return;
    }
    if (text.trim().length === 0) {
      this.error = "The clipboard has no text to proofread.";
      return;
    }
    this.error = null;
    this.setInputText(text);
    this.focusInputNonce += 1;
    await this.runProofread();
  }

  async exportOutput(extension: "txt" | "md"): Promise<void> {
    if (this.output.status !== "done") {
      return;
    }
    const contents = this.displayedText;
    try {
      const path = await saveDialog({
        title: "Export corrected text",
        defaultPath: `corrected.${extension}`,
        filters: [
          {
            name: extension === "md" ? "Markdown" : "Text",
            extensions: [extension],
          },
        ],
      });
      if (typeof path !== "string" || path.length === 0) {
        return;
      }
      const target = /\.[^./\\]+$/.test(path)
        ? path
        : `${path}.${extension}`;
      await exportText(target, contents);
      this.error = null;
      this.showOutputNotice("Exported");
    } catch (error) {
      this.error = `Couldn't export the text: ${errorMessage(error)}`;
    }
  }

  clearAll(): void {
    this.cancelAutoProofread();
    if (this.output.status === "streaming") {
      void stopProofread().catch(() => {});
    }
    this.cancelPendingAnalysisPasses();
    this.resetAnalysisState();
    this.lastProofreadText = null;
    this.setInputText("");
    this.output = emptyOutput();
    this.outputView = "diff";
    this.clearOutputNotice();
    this.error = null;
    this.focusInputNonce += 1;
  }

  explanationReason(id: string): string | null {
    const reason = this.explanation.reasons[id];
    return reason ? reason : null;
  }

  setAnalysisTab(tab: AnalysisTab): void {
    this.analysisTab = tab;
    if (tab === "style") {
      void this.ensureStyleAnalysis();
    } else if (tab === "statistics") {
      void this.ensureReadabilityAnalysis();
    }
  }

  selectRepetition(
    kind: "word" | "phrase",
    text: string,
    variants: string[] = [text],
  ): void {
    const current = this.selectedRepetition;
    if (current && current.kind === kind && current.text === text) {
      this.selectedRepetition = null;
      return;
    }
    this.selectedRepetition = { kind, text, variants };
  }

  clearRepetitionSelection(): void {
    if (this.selectedRepetition !== null) {
      this.selectedRepetition = null;
    }
  }

  setStatsUseOriginal(useOriginal: boolean): void {
    if (this.statsUseOriginal === useOriginal) {
      return;
    }
    this.statsUseOriginal = useOriginal;
    if (this.analysisTab === "statistics") {
      void this.ensureReadabilityAnalysis();
    }
  }

  setAnalysisWpm(wpm: number): void {
    const next = clampReadingWpm(wpm);
    if (next === this.analysisWpm) {
      return;
    }
    this.analysisWpm = next;
    if (this.output.status === "done") {
      void this.refreshLocalAnalysis();
    }
  }

  async refreshLocalAnalysis(): Promise<void> {
    const output = this.output;
    if (output.status !== "done") {
      this.analysis = null;
      this.originalStats = null;
      this.analysisLoading = false;
      return;
    }
    const requestId = ++this.analysisRequestId;
    const correctedText = output.text;
    const sourceText = output.sourceText;
    const runId = output.runId;
    const wpm = this.analysisWpm;
    this.analysisLoading = true;
    this.analysisError = null;
    try {
      const correctedPromise = analyzeText(correctedText, wpm);
      const originalPromise =
        sourceText !== correctedText
          ? analyzeText(sourceText, wpm).catch(() => null)
          : Promise.resolve(null);
      const [corrected, original] = await Promise.all([
        correctedPromise,
        originalPromise,
      ]);
      if (
        requestId !== this.analysisRequestId ||
        this.output.status !== "done" ||
        this.output.runId !== runId ||
        this.output.text !== correctedText
      ) {
        return;
      }
      this.analysis = corrected;
      this.originalStats = original
        ? original.statistics
        : corrected.statistics;
      this.analysisError = null;
    } catch (error) {
      if (requestId !== this.analysisRequestId) {
        return;
      }
      this.analysis = null;
      this.originalStats = null;
      this.analysisError = `Couldn't analyse the text: ${errorMessage(error)}`;
    } finally {
      if (requestId === this.analysisRequestId) {
        this.analysisLoading = false;
      }
    }
  }

  private resetAnalysisState(): void {
    this.analysisRequestId += 1;
    this.styleRequestId += 1;
    this.readabilityRequestId += 1;
    this.explanationRequestId += 1;
    this.analysis = null;
    this.originalStats = null;
    this.analysisLoading = false;
    this.analysisError = null;
    this.selectedRepetition = null;
    this.styleState = emptyStyleState();
    this.readabilityState = emptyReadabilityState();
    this.explanation = emptyExplanationState();
  }

  private cancelPendingAnalysisPasses(): void {
    this.styleRequestId += 1;
    this.readabilityRequestId += 1;
    this.explanationRequestId += 1;
    const hasPending =
      this.styleState.status === "loading" ||
      this.readabilityState.status === "loading" ||
      this.explanation.status === "loading";
    if (this.styleState.status === "loading") {
      this.styleState = { ...emptyStyleState(), key: this.styleState.key };
    }
    if (this.readabilityState.status === "loading") {
      this.readabilityState = {
        ...emptyReadabilityState(),
        key: this.readabilityState.key,
      };
    }
    if (this.explanation.status === "loading") {
      this.explanation = emptyExplanationState();
    }
    if (hasPending) {
      void cancelAnalysis().catch(() => {});
    }
  }

  async ensureStyleAnalysis(): Promise<void> {
    const output = this.output;
    if (output.status !== "done" || this.correctionsStale) {
      return;
    }
    const text = output.text;
    if (text.trim().length === 0) {
      return;
    }
    const key = hashText(text);
    const cached = this.styleCache[key];
    if (cached) {
      if (this.styleState.status !== "done" || this.styleState.key !== key) {
        this.styleState = { status: "done", data: cached, error: null, key };
      }
      return;
    }
    if (this.styleState.status === "loading" && this.styleState.key === key) {
      return;
    }
    const settings = this.settings;
    const preset = this.preset;
    if (!settings || !preset) {
      this.styleState = {
        status: "error",
        data: null,
        error: "Settings aren't loaded yet.",
        key,
      };
      return;
    }
    if (settings.activeMode === "basic") {
      this.styleState = {
        status: "error",
        data: null,
        error: "Tone analysis needs Standard or Best with a model.",
        key,
      };
      return;
    }
    const requestId = ++this.styleRequestId;
    this.styleState = { status: "loading", data: null, error: null, key };
    try {
      const data = await runStyleAnalysis(
        text,
        preset,
        settings,
        settings.activeMode,
      );
      if (requestId !== this.styleRequestId) {
        return;
      }
      if (
        this.output.status !== "done" ||
        hashText(this.output.text) !== key
      ) {
        return;
      }
      this.styleCache = { ...this.styleCache, [key]: data };
      this.styleState = { status: "done", data, error: null, key };
    } catch (error) {
      if (requestId !== this.styleRequestId) {
        return;
      }
      this.styleState = {
        status: "error",
        data: null,
        error: errorMessage(error),
        key,
      };
    }
  }

  async ensureReadabilityAnalysis(): Promise<void> {
    const output = this.output;
    if (output.status !== "done" || this.correctionsStale) {
      return;
    }
    const settings = this.settings;
    if (!settings || settings.activeMode === "basic") {
      this.readabilityState = emptyReadabilityState();
      return;
    }
    const text = this.statsText;
    if (text.trim().length === 0) {
      return;
    }
    const key = hashText(text);
    const cached = this.readabilityCache[key];
    if (cached) {
      if (this.readabilityState.status !== "done" || this.readabilityState.key !== key) {
        this.readabilityState = { status: "done", data: cached, error: null, key };
      }
      return;
    }
    if (this.readabilityState.status === "loading" && this.readabilityState.key === key) {
      return;
    }
    const requestId = ++this.readabilityRequestId;
    this.readabilityState = { status: "loading", data: null, error: null, key };
    try {
      const data = await runReadabilityAnalysis(
        text,
        settings,
        settings.activeMode,
      );
      if (requestId !== this.readabilityRequestId) {
        return;
      }
      if (
        this.output.status !== "done" ||
        hashText(this.statsText) !== key
      ) {
        return;
      }
      this.readabilityCache = { ...this.readabilityCache, [key]: data };
      this.readabilityState = { status: "done", data, error: null, key };
    } catch (error) {
      if (requestId !== this.readabilityRequestId) {
        return;
      }
      this.readabilityState = {
        status: "error",
        data: null,
        error: errorMessage(error),
        key,
      };
    }
  }

  retryReadabilityAnalysis(): void {
    if (this.output.status !== "done" || this.correctionsStale) {
      return;
    }
    const key = hashText(this.statsText);
    if (this.readabilityCache[key]) {
      const next = { ...this.readabilityCache };
      delete next[key];
      this.readabilityCache = next;
    }
    this.readabilityState = emptyReadabilityState();
    void this.ensureReadabilityAnalysis();
  }

  retryStyleAnalysis(): void {
    if (this.output.status !== "done" || this.correctionsStale) {
      return;
    }
    const key = hashText(this.output.text);
    if (this.styleCache[key]) {
      const next = { ...this.styleCache };
      delete next[key];
      this.styleCache = next;
    }
    this.styleState = emptyStyleState();
    void this.ensureStyleAnalysis();
  }

  async requestExplanation(): Promise<void> {
    const output = this.output;
    if (
      output.status !== "done" ||
      this.correctionsStale ||
      output.corrections.length === 0
    ) {
      this.explanation = emptyExplanationState();
      return;
    }
    const settings = this.settings;
    const preset = this.preset;
    if (!settings || !preset || settings.activeMode === "basic") {
      this.explanation = emptyExplanationState();
      return;
    }
    const requestId = ++this.explanationRequestId;
    const runId = output.runId;
    this.explanation = {
      status: "loading",
      summary: null,
      reasons: {},
      error: null,
    };
    try {
      const result = await runExplanation(
        output.corrections,
        preset,
        settings,
        settings.activeMode,
      );
      if (
        requestId !== this.explanationRequestId ||
        this.output.status !== "done" ||
        this.output.runId !== runId
      ) {
        return;
      }
      const reasons: Record<string, string> = {};
      for (const item of result.reasons) {
        reasons[item.hunkId] = item.reason;
      }
      this.explanation = {
        status: "done",
        summary: result.summary,
        reasons,
        error: null,
      };
    } catch (error) {
      if (requestId !== this.explanationRequestId) {
        return;
      }
      this.explanation = {
        status: "error",
        summary: null,
        reasons: {},
        error: errorMessage(error),
      };
    }
  }

  retryExplanation(): void {
    if (this.output.status !== "done" || this.correctionsStale) {
      return;
    }
    void this.requestExplanation();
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
    void this.checkEndpointHealth();
    // If the user started a new run while the save was in flight, keep its
    // output instead of clearing it.
    if (this.output.runId === runIdAtStart) {
      this.cancelPendingAnalysisPasses();
      this.resetAnalysisState();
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
    this.cancelPendingAnalysisPasses();
    this.clearOutputNotice();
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
    this.cancelPendingAnalysisPasses();
    this.clearOutputNotice();
    this.lastProofreadText = text;
    this.requestLint();
    if (settings.activeMode === "basic") {
      this.resetAnalysisState();
      const basicRunId = this.nextRunId++;
      this.output = {
        ...emptyOutput(),
        status: "done",
        runId: basicRunId,
        sourceText: text,
        text,
      };
      this.outputView = "diff";
      void this.refreshLocalAnalysis();
      if (this.analysisTab === "style") {
        void this.ensureStyleAnalysis();
      } else if (this.analysisTab === "statistics") {
        void this.ensureReadabilityAnalysis();
      }
      return;
    }

    this.resetAnalysisState();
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
      void this.checkEndpointHealth();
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
        this.endpointHealth = "ok";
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
        this.endpointHealth = "ok";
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
        this.resetAnalysisState();
        void this.refreshLocalAnalysis();
        void this.requestExplanation();
        if (this.analysisTab === "style") {
          void this.ensureStyleAnalysis();
        } else if (this.analysisTab === "statistics") {
          void this.ensureReadabilityAnalysis();
        }
        break;
      }
      case "error":
        this.output = {
          ...output,
          status: "error",
          error: event.message ?? "The model request failed.",
          retryNote: null,
        };
        void this.checkEndpointHealth();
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
    void this.checkEndpointHealth();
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
