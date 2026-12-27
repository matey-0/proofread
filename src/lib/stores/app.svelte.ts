import {
  readText as readClipboardText,
  writeText as writeClipboardText,
} from "@tauri-apps/plugin-clipboard-manager";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  analyzeText,
  basicProofread,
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
  runRepetitionAnalysis,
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
import {
  initialCorrectionStates,
  mergeDecisionStates,
  resolveOutput,
} from "../corrections";
import { emptyDecisionStatus, type DecisionStatus } from "../decision";
import {
  DerivedStash,
  emptyDerivedState,
  emptyExplanationState,
  emptyOutput,
  emptyReadabilityState,
  emptyRepetitionState,
  emptyStyleState,
  isEmptyInput,
  type DerivedState,
  type ExplanationState,
  type OutputState,
  type ReadabilityState,
  type RepetitionAnalysisState,
  type RepetitionSelection,
  type StyleAnalysisState,
} from "../derived";
import {
  type BasicProofreadResult,
  type CorrectionState,
  type LintCorrection,
  type LlmEvent,
  type LocalAnalysis,
  type Mode,
  type ModeConfig,
  type Preset,
  type PresetSummary,
  type Provider,
  type ReadabilityAssessment,
  type RepetitionResult,
  type Settings,
  type Statistics,
  type StyleAnalysis,
  type Theme,
} from "../types";

export type {
  DerivedState,
  ExplanationState,
  OutputState,
  OutputStatus,
  OutputView,
  ReadabilityState,
  RepetitionAnalysisState,
  RepetitionSelection,
  StyleAnalysisState,
} from "../derived";

const AUTO_PROOFREAD_DEBOUNCE_MS = 800;

export type AnalysisTab = "corrections" | "style" | "repetition" | "statistics";

export interface DisplayedReadability {
  level: string;
  score: number;
  estimated: boolean;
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
  /** Style advice from the linters in Basic mode (never auto-applied). */
  styleAdvice = $state<LintCorrection[]>([]);
  readabilityState = $state<ReadabilityState>(emptyReadabilityState());
  readabilityCache = $state<Record<string, ReadabilityAssessment>>({});
  repetitionState = $state<RepetitionAnalysisState>(emptyRepetitionState());
  repetitionCache = $state<Record<string, RepetitionResult>>({});
  explanation = $state<ExplanationState>(emptyExplanationState());
  decisionStatus = $state<DecisionStatus>(emptyDecisionStatus());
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
  /** Cleared results kept by source text so an undo can bring them back. */
  private derivedStash = new DerivedStash();
  /** Basic-mode runs paint a provisional output before linters answer. */
  private pendingBasicRunId: number | null = null;
  private analysisRequestId = 0;
  private styleRequestId = 0;
  private readabilityRequestId = 0;
  private repetitionRequestId = 0;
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

  /** True while the post-diff optional decision check is running. */
  get isDecisionChecking(): boolean {
    return (
      this.output.status === "done" &&
      (this.output.decisionTotal !== null ||
        this.decisionStatus.state === "running")
    );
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

  /** LLM-reviewed repetition in Standard/Best, local rules while waiting or on failure. */
  get displayedRepetition(): RepetitionResult | null {
    const local = this.analysis?.repetition ?? null;
    if (!local) {
      return null;
    }
    const key = hashText(this.output.text);
    const reviewed =
      this.settings?.activeMode !== "basic" &&
      this.repetitionState.status === "done" &&
      this.repetitionState.key === key
        ? this.repetitionState.data
        : null;
    return reviewed ?? local;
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

  /** Copy the given text, surfacing the same "Copied" notice as Copy Output. */
  async copyText(text: string): Promise<void> {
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

  /** Copy the clean corrected text with accepted/rejected state applied. */
  async copyOutput(): Promise<void> {
    if (this.output.status !== "done") {
      return;
    }
    await this.copyText(this.displayedText);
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

  private captureDerivedState(): DerivedState {
    return {
      output: this.output,
      outputView: this.outputView,
      analysis: this.analysis,
      originalStats: this.originalStats,
      analysisError: this.analysisError,
      selectedRepetition: this.selectedRepetition,
      styleState: this.styleState,
      styleAdvice: this.styleAdvice,
      readabilityState: this.readabilityState,
      repetitionState: this.repetitionState,
      explanation: this.explanation,
      lastProofreadText: this.lastProofreadText,
    };
  }

  private applyDerivedState(state: DerivedState): void {
    // Bump every request id first so an in-flight pass can't overwrite this.
    this.analysisRequestId += 1;
    this.styleRequestId += 1;
    this.readabilityRequestId += 1;
    this.repetitionRequestId += 1;
    this.explanationRequestId += 1;
    this.output = state.output;
    this.outputView = state.outputView;
    this.analysis = state.analysis;
    this.originalStats = state.originalStats;
    this.analysisLoading = false;
    this.analysisError = state.analysisError;
    this.selectedRepetition = state.selectedRepetition;
    this.styleState = state.styleState;
    this.styleAdvice = state.styleAdvice;
    this.readabilityState = state.readabilityState;
    this.repetitionState = state.repetitionState;
    this.explanation = state.explanation;
    this.lastProofreadText = state.lastProofreadText;
  }

  /**
   * Empty input resets everything derived from it. Finished results are
   * stashed first so an undo back to the proofread text can restore them;
   * any running proofread or analysis is cancelled so a late response can't
   * bring old results back.
   */
  private resetDerivedForEmptyInput(): void {
    const basicPending =
      this.pendingBasicRunId !== null &&
      this.output.runId === this.pendingBasicRunId;
    if (!basicPending) {
      this.derivedStash.save(this.captureDerivedState());
    }
    if (this.output.status === "streaming" || this.isDecisionChecking) {
      void stopProofread().catch(() => {});
    }
    this.cancelPendingAnalysisPasses();
    this.applyDerivedState(emptyDerivedState());
    this.harperCount = 0;
    this.valeCount = 0;
    this.valeNotice = null;
    this.decisionStatus = emptyDecisionStatus();
    this.error = null;
    this.clearOutputNotice();
  }

  clearAll(): void {
    this.cancelAutoProofread();
    this.inputText = "";
    this.resetDerivedForEmptyInput();
    this.focusInputNonce += 1;
  }

  explanationReason(id: string): string | null {
    const reason = this.explanation.reasons[id];
    return reason ? reason : null;
  }

  /** Apply a Basic-mode linter result: corrections plus style advice. */
  private applyBasicResult(result: BasicProofreadResult): void {
    const corrections = result.corrections;
    const correctionStates = initialCorrectionStates(corrections);
    this.styleAdvice = result.styleAdvice;
    this.valeNotice = result.valeNotice ?? this.valeNotice;
    this.output = {
      ...this.output,
      status: "done",
      corrections,
      correctionStates,
      selectedCorrectionId: null,
      error: null,
      warning: result.valeNotice,
      retryNote: null,
      firstTokenMs: null,
      totalMs: null,
    };
    this.outputView = "diff";
    void this.refreshLocalAnalysis();
  }

  setAnalysisTab(tab: AnalysisTab): void {
    this.analysisTab = tab;
    if (tab === "style") {
      void this.ensureStyleAnalysis();
    } else if (tab === "repetition") {
      void this.ensureRepetitionAnalysis();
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
    this.repetitionRequestId += 1;
    this.explanationRequestId += 1;
    this.analysis = null;
    this.originalStats = null;
    this.analysisLoading = false;
    this.analysisError = null;
    this.selectedRepetition = null;
    this.styleState = emptyStyleState();
    this.styleAdvice = [];
    this.readabilityState = emptyReadabilityState();
    this.repetitionState = emptyRepetitionState();
    this.explanation = emptyExplanationState();
  }

  private cancelPendingAnalysisPasses(): void {
    this.styleRequestId += 1;
    this.readabilityRequestId += 1;
    this.repetitionRequestId += 1;
    this.explanationRequestId += 1;
    const hasPending =
      this.styleState.status === "loading" ||
      this.readabilityState.status === "loading" ||
      this.repetitionState.status === "loading" ||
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
    if (this.repetitionState.status === "loading") {
      this.repetitionState = {
        ...emptyRepetitionState(),
        key: this.repetitionState.key,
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
        status: "idle",
        data: null,
        error: null,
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

  async ensureRepetitionAnalysis(): Promise<void> {
    const output = this.output;
    if (output.status !== "done" || this.correctionsStale) {
      return;
    }
    const settings = this.settings;
    if (!settings || settings.activeMode === "basic") {
      this.repetitionState = emptyRepetitionState();
      return;
    }
    const text = output.text;
    if (text.trim().length === 0) {
      return;
    }
    const key = hashText(text);
    const cached = this.repetitionCache[key];
    if (cached) {
      if (
        this.repetitionState.status !== "done" ||
        this.repetitionState.key !== key
      ) {
        this.repetitionState = {
          status: "done",
          data: cached,
          error: null,
          key,
        };
      }
      return;
    }
    if (
      this.repetitionState.status === "loading" &&
      this.repetitionState.key === key
    ) {
      return;
    }
    const requestId = ++this.repetitionRequestId;
    this.repetitionState = {
      status: "loading",
      data: null,
      error: null,
      key,
    };
    try {
      const data = await runRepetitionAnalysis(
        text,
        settings,
        settings.activeMode,
      );
      if (requestId !== this.repetitionRequestId) {
        return;
      }
      if (
        this.output.status !== "done" ||
        hashText(this.output.text) !== key
      ) {
        return;
      }
      this.repetitionCache = { ...this.repetitionCache, [key]: data };
      this.repetitionState = { status: "done", data, error: null, key };
    } catch (error) {
      if (requestId !== this.repetitionRequestId) {
        return;
      }
      this.repetitionState = {
        status: "error",
        data: null,
        error: errorMessage(error),
        key,
      };
    }
  }

  retryRepetitionAnalysis(): void {
    if (this.output.status !== "done" || this.correctionsStale) {
      return;
    }
    const key = hashText(this.output.text);
    if (this.repetitionCache[key]) {
      const next = { ...this.repetitionCache };
      delete next[key];
      this.repetitionCache = next;
    }
    this.repetitionState = emptyRepetitionState();
    void this.ensureRepetitionAnalysis();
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

  /**
   * Pick a suggestion for a correction. On a needs-review card this turns the
   * card into an applicable fix; otherwise it swaps the card's replacement.
   */
  pickCorrectionSuggestion(id: string, replacement: string): void {
    if (this.correctionsStale) {
      return;
    }
    const corrections = this.output.corrections.map((correction) =>
      correction.id === id
        ? { ...correction, replacement, needsReview: false }
        : correction,
    );
    this.output = { ...this.output, corrections };
    void this.refreshLocalAnalysis();
  }

  /** Accept every visible correction; ids scopes the action to a filtered subset. */
  acceptAll(ids?: string[]): void {
    if (this.correctionsStale) {
      return;
    }
    const target = ids ? new Set(ids) : null;
    const correctionStates: Record<string, CorrectionState> = {
      ...this.output.correctionStates,
    };
    for (const correction of this.output.corrections) {
      if (!target || target.has(correction.id)) {
        correctionStates[correction.id] = "accepted";
      }
    }
    this.output = { ...this.output, correctionStates };
  }

  /** Reject every visible correction; ids scopes the action to a filtered subset. */
  rejectAll(ids?: string[]): void {
    if (this.correctionsStale) {
      return;
    }
    const target = ids ? new Set(ids) : null;
    const correctionStates: Record<string, CorrectionState> = {
      ...this.output.correctionStates,
    };
    for (const correction of this.output.corrections) {
      if (!target || target.has(correction.id)) {
        correctionStates[correction.id] = "rejected";
      }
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
    if (this.output.status === "streaming" || this.isDecisionChecking) {
      try {
        await stopProofread();
        stopped = true;
        if (this.output.runId === runIdAtStart && this.isDecisionChecking) {
          this.output = {
            ...this.output,
            decisionIndex: null,
            decisionTotal: null,
          };
        }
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
        this.output = {
          ...this.output,
          status: "cancelled",
          retryNote: null,
          chunkIndex: null,
          chunkTotal: null,
        };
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
      this.derivedStash.clear();
      this.decisionStatus = emptyDecisionStatus();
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
    this.clearOutputNotice();
    if (isEmptyInput(text)) {
      this.resetDerivedForEmptyInput();
      return;
    }
    // Undoing back to a previously proofread text restores its results, but
    // only into an empty pane; otherwise the stale greying applies as usual.
    if (this.output.status === "idle") {
      const stash = this.derivedStash.take(text);
      if (stash) {
        this.cancelPendingAnalysisPasses();
        this.applyDerivedState(stash);
        return;
      }
    }
    this.cancelPendingAnalysisPasses();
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
      this.decisionStatus = emptyDecisionStatus();
      const basicRunId = this.nextRunId++;
      const basicOutput = {
        ...emptyOutput(),
        status: "done" as const,
        runId: basicRunId,
        sourceText: text,
        text,
      };
      this.output = basicOutput;
      this.outputView = "diff";
      void this.refreshLocalAnalysis();
      if (this.analysisTab === "style") {
        void this.ensureStyleAnalysis();
      } else if (this.analysisTab === "repetition") {
        void this.ensureRepetitionAnalysis();
      } else if (this.analysisTab === "statistics") {
        void this.ensureReadabilityAnalysis();
      }
      this.pendingBasicRunId = basicRunId;
      try {
        const result = await basicProofread(text, preset, settings);
        if (this.pendingBasicRunId === basicRunId) {
          this.pendingBasicRunId = null;
        }
        if (this.output.runId !== basicRunId) {
          return;
        }
        this.applyBasicResult(result);
      } catch (error) {
        if (this.pendingBasicRunId === basicRunId) {
          this.pendingBasicRunId = null;
        }
        if (this.output.runId === basicRunId) {
          this.output = {
            ...this.output,
            status: "error",
            error: errorMessage(error),
          };
        }
      }
      return;
    }

    this.resetAnalysisState();
    this.decisionStatus = emptyDecisionStatus();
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
    const stoppingStream = this.output.status === "streaming";
    if (!stoppingStream && !this.isDecisionChecking) {
      return;
    }
    const runId = this.output.runId;
    this.decisionStatus = emptyDecisionStatus();
    try {
      const stopped = await stopProofread();
      if (stoppingStream && stopped && this.output.status === "streaming" && this.output.runId === runId) {
        this.output = {
          ...this.output,
          status: "cancelled",
          retryNote: null,
          chunkIndex: null,
          chunkTotal: null,
          decisionIndex: null,
          decisionTotal: null,
        };
      } else if (!stoppingStream && this.output.runId === runId) {
        this.output = {
          ...this.output,
          decisionIndex: null,
          decisionTotal: null,
        };
      }
    } catch (error) {
      if (this.output.runId === runId) {
        this.output = {
          ...this.output,
          status: stoppingStream ? "error" : this.output.status,
          error: errorMessage(error),
          retryNote: null,
          decisionIndex: null,
          decisionTotal: null,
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
      (event.kind === "started" ||
        event.kind === "progress" ||
        event.kind === "snapshot" ||
        event.kind === "retry" ||
        event.kind === "decisionStatus")
    ) {
      return;
    }
    switch (event.kind) {
      case "started":
        this.endpointHealth = "ok";
        this.output = {
          ...output,
          started: true,
          provider: event.provider ?? output.provider,
          model: event.model ?? output.model,
        };
        break;
      case "progress":
        if (
          event.decisionIndex !== null ||
          event.decisionTotal !== null
        ) {
          const total = event.decisionTotal ?? 0;
          this.output = total > 0
            ? {
                ...output,
                decisionIndex: event.decisionIndex ?? 0,
                decisionTotal: total,
              }
            : {
                ...output,
                decisionIndex: null,
                decisionTotal: null,
              };
          if (total > 0) {
            this.decisionStatus = {
              state: "running",
              checked: event.decisionIndex ?? 0,
              total,
              explanation: null,
              detail: null,
            };
          }
          break;
        }
        if (event.chunkIndex !== null || event.chunkTotal !== null) {
          this.output = {
            ...output,
            chunkIndex: event.chunkIndex ?? output.chunkIndex,
            chunkTotal: event.chunkTotal ?? output.chunkTotal,
            retryNote: null,
          };
        }
        break;
      case "snapshot":
        if (event.text !== null) {
          this.output = {
            ...output,
            status: "streaming",
            text: event.text,
            chunkIndex: event.chunkIndex ?? output.chunkIndex,
            chunkTotal: event.chunkTotal ?? output.chunkTotal,
          };
        }
        break;
      case "retry":
        this.output = {
          ...output,
          status: "streaming",
          text: event.text ?? "",
          retryNote: event.message ?? "Retrying with a stricter prompt…",
          chunkIndex: event.chunkIndex ?? output.chunkIndex,
          chunkTotal: event.chunkTotal ?? output.chunkTotal,
        };
        break;
      case "done": {
        this.endpointHealth = "ok";
        const corrections = event.diff?.corrections ?? [];
        const correctionStates = initialCorrectionStates(corrections);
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
          chunkIndex: null,
          chunkTotal: null,
          decisionIndex: null,
          decisionTotal: null,
          firstTokenMs: event.firstTokenMs ?? output.firstTokenMs,
          totalMs: event.totalMs ?? output.totalMs,
        };
        this.outputView = "diff";
        this.resetAnalysisState();
        this.decisionStatus =
          this.settings?.activeMode === "best" &&
          this.settings.decisionModel.enabled
            ? { state: "running", checked: 0, total: 0, explanation: null, detail: null }
            : emptyDecisionStatus();
        void this.refreshLocalAnalysis();
        void this.requestExplanation();
        if (this.analysisTab === "style") {
          void this.ensureStyleAnalysis();
        } else if (this.analysisTab === "repetition") {
          void this.ensureRepetitionAnalysis();
        } else if (this.analysisTab === "statistics") {
          void this.ensureReadabilityAnalysis();
        }
        break;
      }
      case "decisions": {
        if (!event.diff || output.status !== "done") {
          break;
        }
        const corrections = event.diff.corrections;
        this.output = {
          ...output,
          corrections,
          addedWords: event.diff.addedWords,
          removedWords: event.diff.removedWords,
          correctionStates: mergeDecisionStates(
            output.correctionStates,
            corrections,
          ),
          decisionIndex: null,
          decisionTotal: null,
        };
        break;
      }
      case "decisionStatus":
        if (event.decisionCount !== null) {
          this.decisionStatus = {
            state: "done",
            checked: event.decisionCount,
            total: event.decisionCount,
            explanation: null,
            detail: null,
          };
        } else if (event.message !== null) {
          this.decisionStatus = {
            state: "failed",
            checked: 0,
            total: 0,
            explanation: event.message,
            detail: event.decisionError,
          };
        } else {
          this.decisionStatus = emptyDecisionStatus();
        }
        break;
      case "error":
        this.decisionStatus = emptyDecisionStatus();
        this.output = {
          ...output,
          status: "error",
          text: "",
          error: event.message ?? "The model request failed.",
          retryNote: null,
          chunkIndex: null,
          chunkTotal: null,
          decisionIndex: null,
          decisionTotal: null,
        };
        void this.checkEndpointHealth();
        break;
      case "cancelled":
        this.decisionStatus = emptyDecisionStatus();
        this.output = {
          ...output,
          status: "cancelled",
          retryNote: null,
          chunkIndex: null,
          chunkTotal: null,
          decisionIndex: null,
          decisionTotal: null,
        };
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
