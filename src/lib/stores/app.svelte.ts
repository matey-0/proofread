import {
  readText as readClipboardText,
  writeText as writeClipboardText,
} from "@tauri-apps/plugin-clipboard-manager";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  addToDictionary as addDictionaryTerm,
  analyzeText,
  cancelAnalysis,
  exportText,
  listModels,
  loadConfig,
  loadDictionary,
  logFeedback,
  readDroppedTextFile,
  removeFromDictionary as removeDictionaryTerm,
  runExplanation,
  runReadabilityAnalysis,
  runRepetitionAnalysis,
  runStyleAnalysis,
  saveSettings,
  startProofread,
  stopProofread,
  takeInitialFileText,
} from "../api";
import {
  clampReadingWpm,
  DEFAULT_READING_WPM,
  hashText,
  readabilityLevelLabel,
} from "../analysis";
import {
  applyAlternativeReplacement,
  applySelectionReplacement,
  buildSentenceCards,
  initialCorrectionStates,
  mergeDecisionStates,
  resolveOutput,
  updateCorrectionReplacement,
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
  type SelectionRange,
  type StyleAnalysisState,
} from "../derived";
import {
  type Correction,
  type CorrectionState,
  type FeedbackAction,
  type LlmEvent,
  type LocalAnalysis,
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

export type AnalysisTab =
  | "corrections"
  | "style"
  | "repetition"
  | "consistency"
  | "statistics";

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
  dictionary = $state<string[]>([]);
  error = $state<string | null>(null);
  ready = $state(false);
  harperCount = $state(0);
  valeCount = $state(0);
  languagetoolCount = $state(0);
  isLinting = $state(false);
  valeNotice = $state<string | null>(null);
  inputText = $state("");
  inputSelection = $state<SelectionRange | null>(null);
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
  repetitionState = $state<RepetitionAnalysisState>(emptyRepetitionState());
  repetitionCache = $state<Record<string, RepetitionResult>>({});
  explanation = $state<ExplanationState>(emptyExplanationState());
  explainingGroupId = $state<string | null>(null);
  decisionStatus = $state<DecisionStatus>(emptyDecisionStatus());
  endpointHealth = $state<"unknown" | "checking" | "ok" | "error">("unknown");
  outputNotice = $state<string | null>(null);
  focusInputNonce = $state(0);
  settingsOpen = $state(false);
  optionsPopoverOpen = $state(false);
  lintNonce = $state(0);
  private dismissedValeNotice: string | null = null;
  private nextRunId = 1;
  private autoProofreadTimer: ReturnType<typeof setTimeout> | undefined;
  private lastProofreadText: string | null = null;
  /** Cleared results kept by source text so an undo can bring them back. */
  private derivedStash = new DerivedStash();
  private settingsSaveChain: Promise<void> = Promise.resolve();
  private analysisRequestId = 0;
  private styleRequestId = 0;
  private readabilityRequestId = 0;
  private repetitionRequestId = 0;
  private explanationRequestId = 0;
  private endpointHealthRequestId = 0;
  private outputNoticeTimer: ReturnType<typeof setTimeout> | undefined;
  private alternativeSources: Record<string, string> = {};
  private runStartedAtMs: number | null = null;
  private runStartedId: number | null = null;

  private measureRunTotalMs(runId: number | null, fallbackMs: number | null): number | null {
    if (
      runId !== null &&
      this.runStartedId === runId &&
      this.runStartedAtMs !== null
    ) {
      return Math.max(fallbackMs ?? 0, Date.now() - this.runStartedAtMs);
    }
    return fallbackMs;
  }

  async load(): Promise<void> {
    try {
      const config = await loadConfig();
      this.settings = config.settings;
      this.error = null;
      applyTheme(config.settings.theme);
      void loadDictionary()
        .then((terms) => {
          this.dictionary = terms;
        })
        .catch(() => {});
      void takeInitialFileText()
        .then((initialText) => {
          if (initialText !== null && this.inputText.length === 0) {
            this.setInputText(initialText);
            this.focusInputNonce += 1;
          }
        })
        .catch(() => {});
      void this.checkEndpointHealth();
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
    return (
      settings.providers.find((provider) => provider.id === settings.provider) ??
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

  get hasSelection(): boolean {
    return this.inputSelection !== null;
  }

  /** True when the input has changed since the run that produced the corrections. */
  get correctionsStale(): boolean {
    if (this.output.status !== "done") {
      return false;
    }
    if (this.output.selectionRange) {
      const { from, to } = this.output.selectionRange;
      return this.inputText.slice(from, to) !== this.output.sourceText;
    }
    return this.inputText !== this.output.sourceText;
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

  /** LLM readability when available; local formula labelled estimate otherwise. */
  get displayedReadability(): DisplayedReadability | null {
    const stats = this.displayedStatistics;
    if (!stats) {
      return null;
    }
    const key = hashText(this.statsText);
    const assessment =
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

  /** LLM-reviewed repetition when available, local rules while waiting or on failure. */
  get displayedRepetition(): RepetitionResult | null {
    const local = this.analysis?.repetition ?? null;
    if (!local) {
      return null;
    }
    const key = hashText(this.output.text);
    const reviewed =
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
    this.readabilityState = state.readabilityState;
    this.repetitionState = state.repetitionState;
    this.explanation = state.explanation;
    this.explainingGroupId = null;
    this.lastProofreadText = state.lastProofreadText;
  }

  /**
   * Empty input resets everything derived from it. Finished results are
   * stashed first so an undo back to the proofread text can restore them;
   * any running proofread or analysis is cancelled so a late response can't
   * bring old results back.
   */
  private resetDerivedForEmptyInput(): void {
    this.derivedStash.save(this.captureDerivedState());
    if (this.output.status === "streaming" || this.isDecisionChecking) {
      void stopProofread().catch(() => {});
    }
    this.cancelPendingAnalysisPasses();
    this.applyDerivedState(emptyDerivedState());
    this.harperCount = 0;
    this.valeCount = 0;
    this.languagetoolCount = 0;
    this.isLinting = false;
    this.valeNotice = null;
    this.decisionStatus = emptyDecisionStatus();
    this.error = null;
    this.clearOutputNotice();
  }

  clearAll(): void {
    this.cancelAutoProofread();
    this.inputText = "";
    this.inputSelection = null;
    this.resetDerivedForEmptyInput();
    this.focusInputNonce += 1;
  }

  setInputSelection(from: number, to: number): void {
    const start = Math.max(0, Math.min(from, this.inputText.length));
    const end = Math.max(start, Math.min(to, this.inputText.length));
    if (start >= end || this.inputText.slice(start, end).trim().length === 0) {
      if (this.inputSelection !== null) {
        this.inputSelection = null;
      }
      return;
    }
    if (
      this.inputSelection &&
      this.inputSelection.from === start &&
      this.inputSelection.to === end
    ) {
      return;
    }
    this.inputSelection = { from: start, to: end };
  }

  /** Splice the resolved selection proofread back into the input editor. */
  applySelectionToInput(): void {
    if (
      this.output.status !== "done" ||
      !this.output.selectionRange ||
      this.correctionsStale
    ) {
      return;
    }
    const { from, to } = this.output.selectionRange;
    const replacement = this.displayedText;
    const updated = applySelectionReplacement(
      this.inputText,
      from,
      to,
      replacement,
    );
    this.inputSelection = null;
    this.setInputText(updated);
    this.focusInputNonce += 1;
    this.showOutputNotice("Applied to input");
  }

  /**
   * Push the reviewed output (with accepted/rejected choices applied) back
   * into the input box as a single undoable editor transaction. Works for both
   * selection-only and whole-document runs.
   */
  applyOutputToInput(): void {
    if (this.output.status !== "done" || this.correctionsStale) {
      return;
    }
    if (this.output.selectionRange) {
      this.applySelectionToInput();
      return;
    }
    const updated = this.displayedText;
    if (updated === this.inputText) {
      this.showOutputNotice("No changes to apply");
      return;
    }
    this.inputSelection = null;
    this.setInputText(updated);
    this.focusInputNonce += 1;
    this.showOutputNotice("Applied to input");
  }

  /** Load a dropped `.txt` or `.md` file into the input box as a plain paste. */
  async pasteFromDroppedFile(path: string): Promise<void> {
    try {
      const text = await readDroppedTextFile(path);
      this.error = null;
      this.inputSelection = null;
      this.setInputText(text);
      this.focusInputNonce += 1;
    } catch (error) {
      this.error = errorMessage(error);
    }
  }

  /** Load text read from a browser DataTransfer `.txt`/`.md` drop into the input box. */
  pasteDroppedText(text: string): void {
    this.error = null;
    this.inputSelection = null;
    this.setInputText(text);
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

  selectConsistency(noteId: string, variants: string[]): void {
    const current = this.selectedRepetition;
    if (
      current &&
      current.kind === "consistency" &&
      current.text === noteId
    ) {
      this.selectedRepetition = null;
      return;
    }
    this.selectedRepetition = { kind: "consistency", text: noteId, variants };
  }

  dictionaryHas(term: string): boolean {
    const key = term.trim().toLowerCase();
    if (!key) {
      return false;
    }
    return this.dictionary.some((item) => item.toLowerCase() === key);
  }

  async addToDictionary(term: string): Promise<void> {
    const cleaned = term.trim();
    if (!cleaned) {
      return;
    }
    try {
      const updated = await addDictionaryTerm(cleaned);
      this.dictionary = updated;
      this.error = null;
      this.requestLint();
      this.showOutputNotice(`Added “${cleaned}” to dictionary`);
    } catch (error) {
      this.error = `Couldn't add to dictionary: ${errorMessage(error)}`;
    }
  }

  async removeFromDictionary(term: string): Promise<void> {
    const cleaned = term.trim();
    if (!cleaned) {
      return;
    }
    try {
      const updated = await removeDictionaryTerm(cleaned);
      this.dictionary = updated;
      this.error = null;
      this.requestLint();
    } catch (error) {
      this.error = `Couldn't update dictionary: ${errorMessage(error)}`;
    }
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
    this.readabilityState = emptyReadabilityState();
    this.repetitionState = emptyRepetitionState();
    this.explanation = emptyExplanationState();
    this.explainingGroupId = null;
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
    if (this.explanation.status === "loading" || this.explainingGroupId !== null) {
      this.explanation = emptyExplanationState();
      this.explainingGroupId = null;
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
    if (!settings) {
      this.styleState = {
        status: "error",
        data: null,
        error: "Settings aren't loaded yet.",
        key,
      };
      return;
    }
    const requestId = ++this.styleRequestId;
    this.styleState = { status: "loading", data: null, error: null, key };
    try {
      const data = await runStyleAnalysis(text, settings);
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
    if (!settings) {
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
      const data = await runReadabilityAnalysis(text, settings);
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
    if (!settings) {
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
      const data = await runRepetitionAnalysis(text, settings);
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
    if (!settings) {
      this.explanation = emptyExplanationState();
      return;
    }
    const requestId = ++this.explanationRequestId;
    const runId = output.runId;
    this.explainingGroupId = null;
    this.explanation = {
      status: "loading",
      summary: null,
      reasons: {},
      error: null,
    };
    try {
      const result = await runExplanation(
        output.corrections,
        settings,
        output.sourceText,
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
      this.output = {
        ...this.output,
        totalMs: this.measureRunTotalMs(runId, this.output.totalMs),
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

  /**
   * On-demand explanation for a single sentence card (used primarily in Fast
   * mode so users can inspect one edit without waiting for a full-document
   * explanation pass).
   */
  async explainCard(groupId: string, corrections: Correction[]): Promise<void> {
    const output = this.output;
    const settings = this.settings;
    if (
      output.status !== "done" ||
      this.correctionsStale ||
      !settings ||
      corrections.length === 0
    ) {
      return;
    }
    const requestId = ++this.explanationRequestId;
    const runId = output.runId;
    this.explainingGroupId = groupId;
    try {
      const result = await runExplanation(
        corrections,
        settings,
        output.sourceText,
      );
      if (
        requestId !== this.explanationRequestId ||
        this.output.status !== "done" ||
        this.output.runId !== runId
      ) {
        return;
      }
      const nextReasons: Record<string, string> = { ...this.explanation.reasons };
      for (const item of result.reasons) {
        nextReasons[item.hunkId] = item.reason;
      }
      if (result.reasons.length === 0 && result.summary) {
        nextReasons[corrections[0].id] = result.summary;
      }
      this.explanation = {
        ...this.explanation,
        reasons: nextReasons,
        error: null,
      };
    } catch (error) {
      if (requestId !== this.explanationRequestId) {
        return;
      }
      this.explanation = {
        ...this.explanation,
        status: this.explanation.summary ? this.explanation.status : "error",
        error: errorMessage(error),
      };
    } finally {
      if (this.explainingGroupId === groupId) {
        this.explainingGroupId = null;
      }
    }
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

  private recordFeedback(action: FeedbackAction, ids: string[]): void {
    const settings = this.settings;
    const output = this.output;
    if (
      !settings?.feedbackLogEnabled ||
      output.status !== "done" ||
      this.correctionsStale ||
      ids.length === 0
    ) {
      return;
    }
    const targetSet = new Set(ids);
    const allAcceptedStates: Record<string, CorrectionState> = {};
    for (const c of output.corrections) {
      allAcceptedStates[c.id] = "accepted";
    }
    const cards = buildSentenceCards(
      output.sourceText,
      output.corrections,
      output.groups,
      allAcceptedStates,
    );
    const provider = output.provider ?? settings.provider;
    const model = output.model ?? settings.model;

    for (const card of cards) {
      const matched = card.corrections.filter((c) => targetSet.has(c.id));
      if (matched.length === 0) {
        continue;
      }
      const first = matched[0];
      const origSpan =
        matched.length === 1
          ? first.orig
          : matched.map((c) => c.orig).join(" | ");
      const replacementSpan =
        matched.length === 1
          ? first.replacement
          : matched.map((c) => c.replacement).join(" | ");
      const warnings: string[] = [];
      for (const c of matched) {
        for (const w of c.warnings) {
          if (!warnings.includes(w)) {
            warnings.push(w);
          }
        }
      }
      void logFeedback(
        {
          action,
          originalSentence: card.beforeText,
          revisedSentence: card.afterText,
          origSpan,
          replacementSpan,
          categories: Array.from(new Set(matched.map((c) => c.category))),
          severity: card.severity,
          optional: matched.some((c) => c.optional),
          protected: matched.some((c) => c.protected),
          protectedReason:
            matched.find((c) => c.protectedReason)?.protectedReason ?? null,
          guardRejected: matched.some((c) => c.guardRejected),
          warnings,
          provider,
          model,
        },
        settings,
      ).catch(() => {});
    }
  }

  acceptCorrection(id: string): void {
    this.setCorrectionState(id, "accepted");
    this.recordFeedback("accept", [id]);
  }

  applyCorrectionAlternative(id: string): void {
    if (this.correctionsStale || this.output.status !== "done") {
      return;
    }
    const result = applyAlternativeReplacement(
      this.output.corrections,
      id,
      this.alternativeSources[id],
    );
    if (!result.applied) {
      return;
    }
    if (result.rememberedSource) {
      this.alternativeSources[id] = result.rememberedSource;
    }
    this.output = {
      ...this.output,
      corrections: result.corrections,
      correctionStates: { ...this.output.correctionStates, [id]: "accepted" },
    };
    this.recordFeedback("accept", [id]);
  }

  /** Edit a single hunk's suggested replacement inline and accept it. */
  editCorrectionReplacement(id: string, replacement: string): void {
    if (this.correctionsStale || this.output.status !== "done") {
      return;
    }
    const result = updateCorrectionReplacement(
      this.output.corrections,
      id,
      replacement,
    );
    const nextStates = {
      ...this.output.correctionStates,
      [id]: "accepted" as CorrectionState,
    };
    this.output = {
      ...this.output,
      corrections: result.corrections,
      correctionStates: nextStates,
    };
    this.recordFeedback("accept", [id]);
  }

  rejectCorrection(id: string): void {
    this.setCorrectionState(id, "rejected");
    this.recordFeedback("reject", [id]);
  }

  undoCorrection(id: string): void {
    this.setCorrectionState(id, "pending");
    this.recordFeedback("undo", [id]);
  }

  acceptGroup(ids: string[]): void {
    this.acceptAll(ids);
    this.recordFeedback("accept", ids);
  }

  rejectGroup(ids: string[]): void {
    this.rejectAll(ids);
    this.recordFeedback("reject", ids);
  }

  undoGroup(ids: string[]): void {
    if (this.correctionsStale || ids.length === 0) {
      return;
    }
    const target = new Set(ids);
    const correctionStates: Record<string, CorrectionState> = {
      ...this.output.correctionStates,
    };
    for (const correction of this.output.corrections) {
      if (target.has(correction.id)) {
        correctionStates[correction.id] = "pending";
      }
    }
    this.output = { ...this.output, correctionStates };
    this.recordFeedback("undo", ids);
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

  /**
   * Update a proofreading setting from the options popover. Changes apply
   * immediately, persist in the background in order, and re-run proofread
   * when the current text was already proofread.
   */
  updateSettings(patch: Partial<Settings>): void {
    const current = this.settings;
    if (!current) {
      return;
    }
    const next: Settings = { ...current, ...patch };
    if (patch.context !== undefined) {
      next.context = patch.context.slice(0, 500);
    }
    const changed = (Object.keys(patch) as (keyof Settings)[]).some(
      (key) => next[key] !== current[key],
    );
    if (!changed) {
      return;
    }
    this.settings = next;
    this.error = null;
    const snapshot = next;
    this.settingsSaveChain = this.settingsSaveChain.then(async () => {
      try {
        await saveSettings(snapshot);
      } catch (error) {
        this.error = `Couldn't save the settings: ${errorMessage(error)}`;
      }
    });
    this.scheduleAutoProofread();
  }

  requestLint(): void {
    this.lintNonce += 1;
  }

  async runProofread(): Promise<void> {
    const settings = this.settings;
    if (!settings) {
      return;
    }
    const selection = this.inputSelection;
    const selectionRange = selection ? { ...selection } : null;
    const text = selectionRange
      ? this.inputText.slice(selectionRange.from, selectionRange.to)
      : this.inputText;
    if (text.trim().length === 0) {
      return;
    }
    this.cancelAutoProofread();
    this.cancelPendingAnalysisPasses();
    this.clearOutputNotice();
    this.lastProofreadText = selectionRange ? null : text;
    this.requestLint();
    this.resetAnalysisState();
    this.decisionStatus = emptyDecisionStatus();
    const runId = this.nextRunId++;
    this.runStartedId = runId;
    this.runStartedAtMs = Date.now();
    this.output = {
      ...emptyOutput(),
      status: "streaming",
      runId,
      sourceText: text,
      selectionRange,
      model: settings.model.trim() || null,
      provider: settings.provider || null,
    };

    try {
      await startProofread(runId, text, settings);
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
    const hasCompletedPass1 =
      stoppingStream &&
      (this.output.phase === "Checking draft" ||
        this.output.phase === "Checking meaning" ||
        this.output.phase === "Pass 2 of 2");
    const hasCompletedChunks =
      stoppingStream &&
      (hasCompletedPass1 ||
        (this.output.chunkTotal !== null &&
          this.output.chunkTotal > 1 &&
          (this.output.corrections.length > 0 || (this.output.chunkIndex ?? 1) > 1)));
    this.decisionStatus = emptyDecisionStatus();
    try {
      const stopped = await stopProofread();
      if (
        stoppingStream &&
        stopped &&
        !hasCompletedChunks &&
        this.output.status === "streaming" &&
        this.output.runId === runId
      ) {
        this.output = {
          ...this.output,
          status: "cancelled",
          phase: null,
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
                phase: event.phase ?? output.phase,
                decisionIndex: event.decisionIndex ?? 0,
                decisionTotal: total,
              }
            : {
                ...output,
                phase: null,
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
        if (
          event.phase !== null ||
          event.chunkIndex !== null ||
          event.chunkTotal !== null
        ) {
          const phaseChanged =
            event.phase !== null && event.phase !== output.phase;
          this.output = {
            ...output,
            phase: event.phase ?? output.phase,
            chunkIndex: phaseChanged
              ? event.chunkIndex
              : (event.chunkIndex ?? output.chunkIndex),
            chunkTotal: phaseChanged
              ? event.chunkTotal
              : (event.chunkTotal ?? output.chunkTotal),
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
      case "chunkDone": {
        const corrections = event.diff?.corrections ?? output.corrections;
        const groups = event.diff?.groups ?? output.groups;
        const correctionStates = mergeDecisionStates(
          output.correctionStates,
          corrections,
        );
        this.output = {
          ...output,
          status: "streaming",
          text: event.text ?? output.text,
          corrections,
          groups,
          addedWords: event.diff?.addedWords ?? output.addedWords,
          removedWords: event.diff?.removedWords ?? output.removedWords,
          correctionStates,
          chunkIndex: event.chunkIndex ?? output.chunkIndex,
          chunkTotal: event.chunkTotal ?? output.chunkTotal,
        };
        break;
      }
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
        this.alternativeSources = {};
        const corrections = event.diff?.corrections ?? [];
        const groups = event.diff?.groups ?? [];
        const hadProgressive =
          output.status === "streaming" &&
          Object.keys(output.correctionStates).length > 0;
        const correctionStates = hadProgressive
          ? mergeDecisionStates(output.correctionStates, corrections)
          : initialCorrectionStates(corrections);
        const partialStop =
          event.warning !== null &&
          (event.warning.includes("Stopped after chunk") ||
            event.warning.includes("Stopped during Pass 2") ||
            event.warning.includes("Stopped after Pass 1") ||
            event.warning.includes("Stopped during meaning check"));
        this.output = {
          ...output,
          status: "done",
          text: event.text ?? output.text,
          corrections,
          groups,
          addedWords: event.diff?.addedWords ?? 0,
          removedWords: event.diff?.removedWords ?? 0,
          correctionStates,
          selectedCorrectionId: null,
          phase: null,
          error: null,
          warning: event.warning,
          retryNote: null,
          chunkIndex: null,
          chunkTotal: null,
          decisionIndex: null,
          decisionTotal: null,
          firstTokenMs: event.firstTokenMs ?? output.firstTokenMs,
          totalMs: this.measureRunTotalMs(
            output.runId,
            event.totalMs ?? output.totalMs,
          ),
        };
        this.outputView = "diff";
        this.resetAnalysisState();
        this.decisionStatus =
          !partialStop && this.settings?.decisionModel.enabled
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
          groups: event.diff.groups,
          addedWords: event.diff.addedWords,
          removedWords: event.diff.removedWords,
          correctionStates: mergeDecisionStates(
            output.correctionStates,
            corrections,
          ),
          phase: null,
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
          this.output = {
            ...this.output,
            phase: null,
            totalMs: this.measureRunTotalMs(output.runId, this.output.totalMs),
          };
        } else if (event.message !== null) {
          this.decisionStatus = {
            state: "failed",
            checked: 0,
            total: 0,
            explanation: event.message,
            detail: event.decisionError,
          };
          this.output = {
            ...this.output,
            phase: null,
            totalMs: this.measureRunTotalMs(output.runId, this.output.totalMs),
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
          phase: null,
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
          phase: null,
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
    this.optionsPopoverOpen = false;
    this.settingsOpen = true;
  }

  closeSettings(): void {
    this.settingsOpen = false;
  }

  toggleOptionsPopover(): void {
    if (this.optionsPopoverOpen) {
      this.closeOptionsPopover();
    } else {
      this.openOptionsPopover();
    }
  }

  openOptionsPopover(): void {
    if (!this.settings) {
      return;
    }
    this.optionsPopoverOpen = true;
  }

  closeOptionsPopover(): void {
    this.optionsPopoverOpen = false;
  }

  private shouldAutoProofread(): boolean {
    return Boolean(
      this.settings &&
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
    await this.settingsSaveChain;
    await saveSettings(settings);
    this.settings = settings;
    this.error = null;
    applyTheme(settings.theme);
    void this.checkEndpointHealth();
  }

  setLinting(active: boolean): void {
    this.isLinting = active;
  }

  setLintCounts(
    harperCount: number,
    valeCount: number,
    languagetoolCount = 0,
  ): void {
    this.harperCount = harperCount;
    this.valeCount = valeCount;
    this.languagetoolCount = languagetoolCount;
  }

  setLintResult(
    harperCount: number,
    valeCount: number,
    valeNotice: string | null,
    languagetoolCount = 0,
    languagetoolNotice: string | null = null,
  ): void {
    this.harperCount = harperCount;
    this.valeCount = valeCount;
    this.languagetoolCount = languagetoolCount;
    const notice = [valeNotice, languagetoolNotice]
      .filter((item): item is string => Boolean(item && item.trim().length > 0))
      .join(" ");
    const combined = notice.length > 0 ? notice : null;
    if (combined === null) {
      this.valeNotice = null;
      this.dismissedValeNotice = null;
    } else if (combined !== this.dismissedValeNotice) {
      this.valeNotice = combined;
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
