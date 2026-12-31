use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use ts_rs::TS;

use crate::analysis::LocalAnalysis;
use crate::analysis::repetition::RepetitionResult;
use crate::diff::{self, Correction, DiffResult};
use crate::feedback::{self, FeedbackEntryInput, FeedbackLogStatus};
use crate::lint::dictionary;
use crate::lint::languagetool::{self, LanguageToolTestResult};
use crate::lint::vale::{self, ValeStatus, ValeSyncEvent, ValeSyncResult};
use crate::lint::{Diagnostic, LintResult};
use crate::llm::chunk::{self, ChunkCache, ChunkCacheKey};
use crate::llm::client::{self, CancellationToken};
use crate::llm::decision;
use crate::llm::json::{self, ExplanationResult, ReadabilityAssessment, StyleAnalysis};
use crate::llm::pass2;
use crate::llm::prompts;
use crate::llm::stream::retry_reason;
use crate::settings::{self, ProofreadDepth, Provider, Settings};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct AppConfig {
    pub settings: Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub enum LlmEventKind {
    Started,
    Progress,
    Snapshot,
    ChunkDone,
    Retry,
    Done,
    Decisions,
    DecisionStatus,
    Error,
    Cancelled,
}

/// Event sent to the UI on the `llm:event` channel during a proofread run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct LlmEvent {
    pub run_id: u32,
    pub kind: LlmEventKind,
    pub text: Option<String>,
    pub message: Option<String>,
    pub phase: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub chunk_index: Option<u32>,
    pub chunk_total: Option<u32>,
    pub decision_index: Option<u32>,
    pub decision_total: Option<u32>,
    pub decision_count: Option<u32>,
    pub decision_error: Option<String>,
    pub first_token_ms: Option<u32>,
    pub total_ms: Option<u32>,
    pub warning: Option<String>,
    pub diff: Option<DiffResult>,
}

impl LlmEvent {
    fn new(run_id: u32, kind: LlmEventKind) -> Self {
        Self {
            run_id,
            kind,
            text: None,
            message: None,
            phase: None,
            provider: None,
            model: None,
            chunk_index: None,
            chunk_total: None,
            decision_index: None,
            decision_total: None,
            decision_count: None,
            decision_error: None,
            first_token_ms: None,
            total_ms: None,
            warning: None,
            diff: None,
        }
    }

    fn with_chunk(mut self, index: u32, total: u32) -> Self {
        self.chunk_index = Some(index);
        self.chunk_total = Some(total);
        self
    }

    fn started(run_id: u32, provider: &str, model: &str) -> Self {
        Self {
            provider: Some(provider.to_owned()),
            model: Some(model.to_owned()),
            ..Self::new(run_id, LlmEventKind::Started)
        }
    }

    fn progress(run_id: u32, index: u32, total: u32) -> Self {
        Self::new(run_id, LlmEventKind::Progress).with_chunk(index, total)
    }

    fn phase(run_id: u32, label: &str) -> Self {
        Self {
            phase: Some(label.to_owned()),
            ..Self::new(run_id, LlmEventKind::Progress)
        }
    }

    fn phase_progress(run_id: u32, label: &str, index: u32, total: u32) -> Self {
        Self {
            phase: Some(label.to_owned()),
            ..Self::new(run_id, LlmEventKind::Progress).with_chunk(index, total)
        }
    }

    fn decision_phase_progress(
        run_id: u32,
        phase: &str,
        completed: u32,
        total: u32,
    ) -> Self {
        Self {
            phase: Some(phase.to_owned()),
            decision_index: Some(completed),
            decision_total: Some(total),
            ..Self::new(run_id, LlmEventKind::Progress)
        }
    }

    fn decision_progress_end(run_id: u32) -> Self {
        Self {
            decision_index: Some(0),
            decision_total: Some(0),
            ..Self::new(run_id, LlmEventKind::Progress)
        }
    }

    fn snapshot(run_id: u32, text: &str) -> Self {
        Self {
            text: Some(text.to_owned()),
            ..Self::new(run_id, LlmEventKind::Snapshot)
        }
    }

    fn chunk_done(
        run_id: u32,
        index: u32,
        total: u32,
        text: String,
        diff: DiffResult,
    ) -> Self {
        Self {
            text: Some(text),
            diff: Some(diff),
            ..Self::new(run_id, LlmEventKind::ChunkDone).with_chunk(index, total)
        }
    }

    fn retry(run_id: u32, reason: &str, text: &str) -> Self {
        Self {
            text: Some(text.to_owned()),
            message: Some(reason.to_owned()),
            ..Self::new(run_id, LlmEventKind::Retry)
        }
    }

    fn done(
        run_id: u32,
        first_token_ms: u32,
        total_ms: u32,
        text: String,
        warning: Option<String>,
        diff: DiffResult,
    ) -> Self {
        Self {
            text: Some(text),
            first_token_ms: Some(first_token_ms),
            total_ms: Some(total_ms),
            warning,
            diff: Some(diff),
            ..Self::new(run_id, LlmEventKind::Done)
        }
    }

    fn error(run_id: u32, message: String) -> Self {
        Self {
            message: Some(message),
            ..Self::new(run_id, LlmEventKind::Error)
        }
    }

    fn decisions(run_id: u32, diff: DiffResult) -> Self {
        Self {
            diff: Some(diff),
            ..Self::new(run_id, LlmEventKind::Decisions)
        }
    }

    /// Clear the decision check status when the check is off for this run.
    fn decision_status_off(run_id: u32) -> Self {
        Self::new(run_id, LlmEventKind::DecisionStatus)
    }

    /// Report how many changes the optional decision check examined.
    fn decision_status(run_id: u32, checked: u32) -> Self {
        Self {
            decision_count: Some(checked),
            ..Self::new(run_id, LlmEventKind::DecisionStatus)
        }
    }

    /// Report why the optional decision check didn't run or failed, with the
    /// server's own error message kept for the tooltip.
    fn decision_status_failed(run_id: u32, explanation: String, server_message: String) -> Self {
        Self {
            message: Some(explanation),
            decision_error: (!server_message.is_empty()).then_some(server_message),
            ..Self::new(run_id, LlmEventKind::DecisionStatus)
        }
    }

    fn cancelled(run_id: u32) -> Self {
        Self::new(run_id, LlmEventKind::Cancelled)
    }
}

struct ActiveRun {
    id: u32,
    cancel: CancellationToken,
}

/// Tracks the single in-flight LLM run so a new run or the Stop button can
/// cancel it.
#[derive(Default)]
pub struct LlmRuns {
    active: Mutex<Option<ActiveRun>>,
}

impl LlmRuns {
    fn begin(&self, id: u32, cancel: CancellationToken) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(previous) = active.take() {
            previous.cancel.cancel();
        }
        *active = Some(ActiveRun { id, cancel });
    }

    fn cancel_active(&self) -> bool {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match active.take() {
            Some(run) => {
                run.cancel.cancel();
                true
            }
            None => false,
        }
    }

    fn clear(&self, id: u32) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.as_ref().is_some_and(|run| run.id == id) {
            *active = None;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisKind {
    Style,
    Explanation,
    Readability,
    Repetition,
}

struct ActiveAnalysis {
    id: u64,
    cancel: CancellationToken,
}

/// Tracks the independent in-flight Style, explanation, readability and
/// repetition review passes so a new request, a text change or a new proofread
/// can cancel them.
#[derive(Default)]
pub struct AnalysisRuns {
    next_id: AtomicU64,
    style: Mutex<Option<ActiveAnalysis>>,
    explanation: Mutex<Option<ActiveAnalysis>>,
    readability: Mutex<Option<ActiveAnalysis>>,
    repetition: Mutex<Option<ActiveAnalysis>>,
}

impl AnalysisRuns {
    fn slot(&self, kind: AnalysisKind) -> &Mutex<Option<ActiveAnalysis>> {
        match kind {
            AnalysisKind::Style => &self.style,
            AnalysisKind::Explanation => &self.explanation,
            AnalysisKind::Readability => &self.readability,
            AnalysisKind::Repetition => &self.repetition,
        }
    }

    fn begin(&self, kind: AnalysisKind, cancel: CancellationToken) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let mut slot = self
            .slot(kind)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(previous) = slot.take() {
            previous.cancel.cancel();
        }
        *slot = Some(ActiveAnalysis { id, cancel });
        id
    }

    fn clear(&self, kind: AnalysisKind, id: u64) {
        let mut slot = self
            .slot(kind)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.as_ref().is_some_and(|run| run.id == id) {
            *slot = None;
        }
    }

    fn cancel_kind(&self, kind: AnalysisKind) {
        let mut slot = self
            .slot(kind)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(active) = slot.take() {
            active.cancel.cancel();
        }
    }

    pub fn cancel_all(&self) {
        self.cancel_kind(AnalysisKind::Style);
        self.cancel_kind(AnalysisKind::Explanation);
        self.cancel_kind(AnalysisKind::Readability);
        self.cancel_kind(AnalysisKind::Repetition);
    }
}

fn proofread_target(settings: &Settings) -> Result<(Provider, String), String> {
    let provider = Provider::find(&settings.providers, &settings.provider)
        .cloned()
        .ok_or_else(|| {
            format!(
                "Provider “{}” isn't configured. Open settings to add it.",
                settings.provider
            )
        })?;
    let model = settings.model.trim().to_owned();
    if model.is_empty() {
        return Err("No model is selected. Open settings and choose a model.".to_owned());
    }
    Ok((provider, model))
}

/// Why the optional decision check is active, inactive or misconfigured.
#[derive(Debug)]
pub enum DecisionTarget {
    Off,
    Unconfigured(&'static str),
    Ready(Provider, String),
    /// Lightweight main-model JSON critic fallback for large sentence rewrites
    /// when enabled without a System One server.
    MainModelFallback(Provider, String),
}

/// Resolve the optional decision-model configuration. The check only runs
/// when enabled and its provider/model is configured (or when
/// `fallback_to_main_model` is enabled and the proofreading model is set);
/// any failure leaves the proofread's corrections unchanged.
fn decision_target(settings: &Settings) -> DecisionTarget {
    if !settings.decision_model.enabled {
        return DecisionTarget::Off;
    }
    let decision = &settings.decision_model;
    let model = decision.model.trim();
    if let Some(provider) = Provider::find(&settings.providers, &decision.provider).cloned()
        && !model.is_empty()
    {
        return DecisionTarget::Ready(provider, model.to_owned());
    }
    if decision.fallback_to_main_model
        && let Ok((main_provider, main_model)) = proofread_target(settings)
    {
        return DecisionTarget::MainModelFallback(main_provider, main_model);
    }
    if Provider::find(&settings.providers, &decision.provider).is_none() {
        return DecisionTarget::Unconfigured("The decision provider isn't configured.");
    }
    DecisionTarget::Unconfigured("No decision model is selected.")
}

fn load_voice_history(settings: &Settings) -> Vec<feedback::FeedbackEntry> {
    if !settings.decision_model.use_voice_history {
        return Vec::new();
    }
    settings::config_dir()
        .ok()
        .and_then(|dir| feedback::load_entries(&dir).ok())
        .map(|entries| feedback::resolve_final_decisions(&entries))
        .unwrap_or_default()
}

/// Run the optional decision check, reporting how many changes were checked
/// and any plain-language failure reason for the status bar.
#[allow(clippy::too_many_arguments)]
async fn optional_decision_update<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    voice_history: &[feedback::FeedbackEntry],
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<decision::DecisionCheckOutcome, decision::DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    decision::check_optional_corrections_with_history(
        provider,
        model,
        original,
        diff_result,
        diagnostics,
        voice_history,
        timeout,
        cancel,
        on_progress,
    )
    .await
}

#[tauri::command]
pub fn load_config() -> Result<AppConfig, String> {
    let config_dir = settings::config_dir()?;
    let settings = settings::load_settings(&config_dir)?;
    if let Err(error) = crate::lint::vale::ensure_default_files(&config_dir) {
        eprintln!("[vale] {error}");
    }
    Ok(AppConfig { settings })
}

#[tauri::command]
pub async fn lint(text: String, settings: Settings) -> Result<LintResult, String> {
    let config_dir = settings::config_dir()?;
    Ok(crate::lint::lint_text_async(&config_dir, &text, &settings).await)
}

#[tauri::command]
pub fn load_settings() -> Result<Settings, String> {
    let config_dir = settings::config_dir()?;
    settings::load_settings(&config_dir)
}

#[tauri::command]
pub fn save_settings(settings: Settings) -> Result<(), String> {
    let config_dir = settings::config_dir()?;
    settings::save_settings(&config_dir, &settings)
}

/// Write exported corrected text to a path chosen in the native save dialog.
#[tauri::command]
pub fn write_export_file(path: String, contents: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("Choose a file name.".to_owned());
    }
    std::fs::write(&path, contents).map_err(|error| format!("Couldn't write {path}: {error}"))
}

/// Load the user's personal dictionary (`~/.config/proofread/dictionary.txt`).
#[tauri::command]
pub fn load_dictionary() -> Result<Vec<String>, String> {
    let config_dir = settings::config_dir()?;
    dictionary::load_dictionary(&config_dir)
}

/// Add a term to `~/.config/proofread/dictionary.txt` and return the updated
/// term list. Harper merges it on the next lint call immediately.
#[tauri::command]
pub fn add_to_dictionary(term: String) -> Result<Vec<String>, String> {
    let config_dir = settings::config_dir()?;
    dictionary::add_term(&config_dir, &term)
}

/// Remove a term from `~/.config/proofread/dictionary.txt` and return the
/// updated term list.
#[tauri::command]
pub fn remove_from_dictionary(term: String) -> Result<Vec<String>, String> {
    let config_dir = settings::config_dir()?;
    dictionary::remove_term(&config_dir, &term)
}

/// Append one accept/reject/undo decision to `~/.config/proofread/feedback.jsonl`
/// when `settings.feedback_log_enabled` is true. Never stores raw full documents.
#[tauri::command]
pub fn log_feedback(entry: FeedbackEntryInput, settings: Settings) -> Result<(), String> {
    if !settings.feedback_log_enabled {
        return Ok(());
    }
    let config_dir = settings::config_dir()?;
    feedback::append_entry(&config_dir, entry)
}

/// Return how many entries are stored in `~/.config/proofread/feedback.jsonl`.
#[tauri::command]
pub fn get_feedback_log_status() -> Result<FeedbackLogStatus, String> {
    let config_dir = settings::config_dir()?;
    feedback::status(&config_dir)
}

/// Delete `~/.config/proofread/feedback.jsonl` cleanly.
#[tauri::command]
pub fn delete_feedback_log() -> Result<(), String> {
    let config_dir = settings::config_dir()?;
    feedback::delete_log(&config_dir)
}

/// Query `GET {base}/v1/models` for a provider (works before settings are
/// saved, so the picker can be filled while editing).
#[tauri::command]
pub async fn list_models(provider: Provider, timeout_sec: u32) -> Result<Vec<String>, String> {
    let timeout = Duration::from_secs(u64::from(timeout_sec.max(1)));
    client::list_models(&provider, timeout)
        .await
        .map_err(|error| error.to_string())
}

/// Test a System One endpoint with one tiny yes/no request using the provider
/// and model currently shown in Settings, saved or not.
#[tauri::command]
pub async fn test_decision_model(
    provider: Provider,
    model: String,
    timeout_sec: u32,
) -> Result<decision::DecisionTestResult, String> {
    let timeout = Duration::from_secs(u64::from(timeout_sec.max(1)));
    Ok(decision::probe_endpoint(&provider, &model, timeout, &CancellationToken::new()).await)
}

/// Maximum size (in bytes) accepted when dropping or opening a `.txt`/`.md`
/// file to paste into the input box.
pub const MAX_DROPPED_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Optional initial text loaded when Proofread is launched with a `.txt`/`.md`
/// file path argument (e.g. via the desktop MIME association `Exec=proofread %f`).
#[derive(Default)]
pub struct InitialFileText(Mutex<Option<String>>);

impl InitialFileText {
    pub fn from_option(text: Option<String>) -> Self {
        Self(Mutex::new(text))
    }

    pub fn take(&self) -> Option<String> {
        self.0.lock().ok().and_then(|mut slot| slot.take())
    }
}

/// Validate and read a dropped or CLI-supplied `.txt` / `.md` file as plain
/// UTF-8 text. Never tracks or writes back to the file.
pub fn read_text_file_for_paste(path: &std::path::Path) -> Result<String, String> {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(ext.as_deref(), Some("txt" | "md")) {
        return Err("Only .txt and .md files can be pasted here.".to_owned());
    }
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("Couldn't read that file: {error}"))?;
    if !metadata.is_file() {
        return Err("Only regular .txt and .md files can be pasted here.".to_owned());
    }
    if metadata.len() > MAX_DROPPED_FILE_BYTES {
        return Err("File is too large to paste (limit 2 MB).".to_owned());
    }
    let bytes = std::fs::read(path)
        .map_err(|error| format!("Couldn't read that file: {error}"))?;
    String::from_utf8(bytes)
        .map_err(|_| "That file isn't plain UTF-8 text.".to_owned())
}

/// Read a dropped `.txt` or `.md` file's UTF-8 text for pasting into the input
/// box (without tracking the path or editing the file in place).
#[tauri::command]
pub fn read_dropped_text_file(path: String) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("No file path was provided.".to_owned());
    }
    read_text_file_for_paste(std::path::Path::new(trimmed))
}

/// Return any initial `.txt`/`.md` text supplied on the command line once.
#[tauri::command]
pub fn take_initial_file_text(state: State<'_, InitialFileText>) -> Option<String> {
    state.take()
}

/// Inspect the local Vale binary, config path, and active styles directory.
#[tauri::command]
pub fn get_vale_status(vale_path: Option<String>) -> Result<ValeStatus, String> {
    let config_dir = settings::config_dir()?;
    Ok(vale::vale_status(&config_dir, vale_path.as_deref()))
}

/// Run `vale sync` against `~/.config/proofread/vale/default-uk.ini`, streaming
/// stdout/stderr lines on the `vale:sync` event channel.
#[tauri::command]
pub async fn run_vale_sync(
    app: AppHandle,
    vale_path: Option<String>,
) -> Result<ValeSyncResult, String> {
    let config_dir = settings::config_dir()?;
    tokio::task::spawn_blocking(move || {
        vale::sync_styles(&config_dir, vale_path.as_deref(), move |stream, line| {
            let _ = app.emit(
                "vale:sync",
                ValeSyncEvent {
                    stream: stream.to_owned(),
                    line: line.to_owned(),
                },
            );
        })
    })
    .await
    .map_err(|error| format!("`vale sync` task failed: {error}"))
}

/// Test a local/LAN LanguageTool server (`/v2/check`, `en-GB`) from Settings.
#[tauri::command]
pub async fn test_languagetool(
    base_url: String,
    timeout_sec: u32,
) -> Result<LanguageToolTestResult, String> {
    let timeout = Duration::from_secs(u64::from(timeout_sec.max(1)).min(15));
    Ok(languagetool::probe_endpoint(&base_url, timeout).await)
}

/// Compute all local analysis (repetition, statistics, readability and voice)
/// without any LLM or network call.
#[tauri::command]
pub fn analyze_text(text: String, wpm: Option<u32>) -> LocalAnalysis {
    crate::analysis::analyze(&text, wpm)
}

/// Cancel any in-flight Style, explanation, readability or repetition LLM
/// request.
#[tauri::command]
pub fn cancel_analysis(state: State<'_, AnalysisRuns>) {
    state.cancel_all();
}

/// Run the on-demand Style tab LLM pass. Returns parsed tone analysis and a
/// prose voice note; local active/passive percentages stay in `analyze_text`.
#[tauri::command]
pub async fn run_style_analysis(
    state: State<'_, AnalysisRuns>,
    text: String,
    settings: Settings,
) -> Result<StyleAnalysis, String> {
    state.cancel_kind(AnalysisKind::Style);
    if text.trim().is_empty() {
        return Err("Add some text to analyse first.".to_owned());
    }
    let (provider, model) = proofread_target(&settings)?;
    let cancel = CancellationToken::new();
    let id = state.begin(AnalysisKind::Style, cancel.clone());
    let result = run_style_analysis_inner(&provider, &model, &text, &settings, &cancel).await;
    state.clear(AnalysisKind::Style, id);
    result
}

const ANALYSIS_TEMPERATURE: f64 = 0.2;

async fn run_style_analysis_inner(
    provider: &Provider,
    model: &str,
    text: &str,
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<StyleAnalysis, String> {
    let voice = crate::analysis::voice::analyze(text);
    let system_prompt = prompts::build_style_system_prompt();
    let user_message = prompts::build_style_user_message(text, &voice);
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let outcome = client::stream_json_chat(
        provider,
        model,
        &system_prompt,
        &user_message,
        ANALYSIS_TEMPERATURE,
        timeout,
        cancel,
        "style_analysis",
        &prompts::style_response_schema(),
        |_| {},
    )
    .await
    .map_err(|error| error.to_string())?;
    json::parse_style(&outcome.cleanup.text)
        .map_err(|error| format!("Couldn't read the style analysis: {error}"))
}

/// Run the on-demand Statistics tab readability assessment. Returns a reading
/// level and complexity score (0-100) from the LLM at temperature 0. On failure
/// the UI keeps the local formula and labels it an estimate.
#[tauri::command]
pub async fn run_readability_analysis(
    state: State<'_, AnalysisRuns>,
    text: String,
    settings: Settings,
) -> Result<ReadabilityAssessment, String> {
    state.cancel_kind(AnalysisKind::Readability);
    if text.trim().is_empty() {
        return Err("Add some text to analyse first.".to_owned());
    }
    let (provider, model) = proofread_target(&settings)?;
    let cancel = CancellationToken::new();
    let id = state.begin(AnalysisKind::Readability, cancel.clone());
    let result = run_readability_analysis_inner(&provider, &model, &text, &settings, &cancel).await;
    state.clear(AnalysisKind::Readability, id);
    result
}

const READABILITY_TEMPERATURE: f64 = 0.0;

async fn run_readability_analysis_inner(
    provider: &Provider,
    model: &str,
    text: &str,
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<ReadabilityAssessment, String> {
    let system_prompt = prompts::build_readability_system_prompt();
    let user_message = prompts::build_user_message(text);
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let outcome = client::stream_json_chat(
        provider,
        model,
        &system_prompt,
        &user_message,
        READABILITY_TEMPERATURE,
        timeout,
        cancel,
        "readability",
        &prompts::readability_response_schema(),
        |_| {},
    )
    .await
    .map_err(|error| error.to_string())?;
    json::parse_readability(&outcome.cleanup.text)
        .map_err(|error| format!("Couldn't read the readability assessment: {error}"))
}

/// Run the on-demand Repetition tab LLM review. All Medium and High local
/// items are sent in one request at temperature 0; intentional items drop one
/// level and every reviewed item gains a verdict and reason. Empty review sets
/// and failures keep the local result.
#[tauri::command]
pub async fn run_repetition_analysis(
    state: State<'_, AnalysisRuns>,
    text: String,
    settings: Settings,
) -> Result<RepetitionResult, String> {
    state.cancel_kind(AnalysisKind::Repetition);
    if text.trim().is_empty() {
        return Err("Add some text to analyse first.".to_owned());
    }
    let local = crate::analysis::repetition::analyze(&text);
    if crate::analysis::repetition::review_prompt_items(&text, &local).is_empty() {
        return Ok(local);
    }
    let (provider, model) = proofread_target(&settings)?;
    let cancel = CancellationToken::new();
    let id = state.begin(AnalysisKind::Repetition, cancel.clone());
    let result = run_repetition_analysis_inner(&provider, &model, &text, &settings, &cancel).await;
    state.clear(AnalysisKind::Repetition, id);
    result
}

const REPETITION_TEMPERATURE: f64 = 0.0;

async fn run_repetition_analysis_inner(
    provider: &Provider,
    model: &str,
    text: &str,
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<RepetitionResult, String> {
    let local = crate::analysis::repetition::analyze(text);
    let items = crate::analysis::repetition::review_prompt_items(text, &local);
    if items.is_empty() {
        return Ok(local);
    }
    let system_prompt = prompts::build_repetition_system_prompt();
    let user_message = prompts::build_repetition_user_message(&items);
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let outcome = client::stream_json_chat(
        provider,
        model,
        &system_prompt,
        &user_message,
        REPETITION_TEMPERATURE,
        timeout,
        cancel,
        "repetition_review",
        &prompts::repetition_response_schema(),
        |_| {},
    )
    .await
    .map_err(|error| error.to_string())?;
    let verdicts = json::parse_repetition_review(&outcome.cleanup.text)
        .map_err(|error| format!("Couldn't read the repetition review: {error}"))?;
    crate::analysis::repetition::apply_review(local, &verdicts)
        .map_err(|error| format!("Couldn't apply the repetition review: {error}"))
}

/// Run the non-blocking Stage D explanation pass for the given correction
/// hunks, supplying the original text so the model receives before/after
/// sentence context.
#[tauri::command]
pub async fn run_explanation(
    state: State<'_, AnalysisRuns>,
    corrections: Vec<Correction>,
    settings: Settings,
    original: Option<String>,
) -> Result<ExplanationResult, String> {
    state.cancel_kind(AnalysisKind::Explanation);
    if corrections.is_empty() {
        return Err("There are no corrections to explain.".to_owned());
    }
    let (provider, model) = proofread_target(&settings)?;
    let cancel = CancellationToken::new();
    let id = state.begin(AnalysisKind::Explanation, cancel.clone());
    let result = run_explanation_inner(
        &provider,
        &model,
        original.as_deref(),
        &corrections,
        &settings,
        &cancel,
    )
    .await;
    state.clear(AnalysisKind::Explanation, id);
    result
}

async fn run_explanation_inner(
    provider: &Provider,
    model: &str,
    original: Option<&str>,
    corrections: &[Correction],
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<ExplanationResult, String> {
    let system_prompt = prompts::build_explanation_system_prompt();
    let user_message = match original {
        Some(text) if !text.trim().is_empty() => {
            prompts::build_explanation_user_message_with_context(text, corrections)
        }
        _ => prompts::build_explanation_user_message(corrections),
    };
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let outcome = client::stream_json_chat(
        provider,
        model,
        &system_prompt,
        &user_message,
        ANALYSIS_TEMPERATURE,
        timeout,
        cancel,
        "explanation",
        &prompts::explanation_response_schema(),
        |_| {},
    )
    .await
    .map_err(|error| error.to_string())?;
    json::parse_explanation(&outcome.cleanup.text)
        .map_err(|error| format!("Couldn't read the explanation: {error}"))
}

/// Cancel whichever proofread run is in flight. Returns whether there was one.
#[tauri::command]
pub fn stop_proofread(state: State<'_, LlmRuns>) -> bool {
    state.cancel_active()
}

/// Start a streaming proofread run. Emits `llm:event` messages tagged with
/// `run_id`. Starting a new run cancels the previous one.
#[tauri::command]
pub async fn start_proofread(
    app: AppHandle,
    state: State<'_, LlmRuns>,
    run_id: u32,
    text: String,
    settings: Settings,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("Add some text to proofread first.".to_owned());
    }

    // Clicking Proofread again replaces the old run even if the new request
    // turns out to be misconfigured. Analysis passes for the previous output
    // are also cancelled when a new proofread starts.
    state.cancel_active();
    app.state::<AnalysisRuns>().cancel_all();

    let (provider, model) = proofread_target(&settings)?;

    let cancel = CancellationToken::new();
    state.begin(run_id, cancel.clone());
    let task_app = app.clone();

    tauri::async_runtime::spawn(async move {
        run_proofread(
            task_app.clone(),
            run_id,
            cancel,
            provider,
            model,
            settings,
            text,
        )
        .await;
        task_app.state::<LlmRuns>().clear(run_id);
    });

    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofreadOutcome {
    pub corrected: String,
    pub first_token_ms: u32,
    pub total_ms: u32,
    pub warning: Option<String>,
}

/// Decision check status captured inside Thorough mode before Pass 2 so we do
/// not re-run meaning-change checks twice when Pass 2 leaves the draft unchanged.
#[derive(Debug, Clone)]
enum PreDecisionState {
    NotRun,
    Checked(u32),
    Failed {
        explanation: String,
        message: String,
    },
}

/// Result of the headless proofreading pipeline (Stages A, B, C, and in
/// Thorough mode Stage E verification and Pass 2 targeted sentence repair).
#[derive(Debug)]
pub struct ProofreadResult {
    pub corrected: String,
    pub diff: DiffResult,
    pub diagnostics: Vec<Diagnostic>,
    pub first_token_ms: u32,
    pub total_ms: u32,
    pub warning: Option<String>,
    pub vale_notice: Option<String>,
    /// True when Pass 2 modified the Pass 1 draft.
    pub pass2_changed: bool,
    /// Pre-Pass-2 meaning-change decision state when already run in Thorough mode.
    pre_decision: PreDecisionState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProofreadFailure {
    Cancelled,
    /// Cancelled after one or more chunks finished; carries the partial
    /// corrected text so the UI can retain completed chunks cleanly.
    CancelledPartial(ProofreadOutcome),
    Error(String),
}

impl std::fmt::Display for ProofreadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProofreadFailure::Cancelled | ProofreadFailure::CancelledPartial(_) => {
                write!(f, "Cancelled.")
            }
            ProofreadFailure::Error(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for ProofreadFailure {}

async fn lint_for_proofread(settings: &Settings, text: &str) -> (Vec<Diagnostic>, Option<String>) {
    let Ok(config_dir) = settings::config_dir() else {
        return (Vec::new(), None);
    };
    // In Fast mode with prompt grounding off, skip the external LanguageTool
    // HTTP call during Stage A so streaming starts immediately. Harper + Vale
    // still run locally in milliseconds for Stage C hunk categorisation.
    let effective;
    let lint_settings = if settings.depth == ProofreadDepth::Fast
        && !settings.ground_with_linters
        && settings.languagetool.enabled
    {
        let mut copy = settings.clone();
        copy.languagetool.enabled = false;
        effective = copy;
        &effective
    } else {
        settings
    };
    let result = crate::lint::lint_text_async_with_timeout(
        &config_dir,
        text,
        lint_settings,
        crate::lint::LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS,
    )
    .await;
    (result.diagnostics, result.vale_notice)
}

fn elapsed_ms(started: Instant) -> u32 {
    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
}

/// Keep only diagnostics that overlap a chunk and move their UTF-16 offsets
/// into chunk-local coordinates for the grounding prompt.
fn localize_diagnostics(
    diagnostics: &[Diagnostic],
    chunk_start: usize,
    chunk_end: usize,
) -> Vec<Diagnostic> {
    diagnostics
        .iter()
        .filter_map(|diagnostic| {
            if diagnostic.end <= chunk_start || diagnostic.start >= chunk_end {
                return None;
            }
            let start = diagnostic.start.max(chunk_start);
            let end = diagnostic.end.min(chunk_end);
            let mut local = diagnostic.clone();
            local.start = start - chunk_start;
            local.end = end - chunk_start;
            Some(local)
        })
        .collect()
}

fn chunk_warning(index: u32, total: u32, reason: &str) -> String {
    if total > 1 {
        format!("Chunk {index} of {total}: the retried reply still had a problem: {reason}.")
    } else {
        format!("The retried reply still had a problem: {reason}.")
    }
}

fn chunk_error(index: u32, total: u32, error: &client::LlmError) -> String {
    if total > 1 {
        format!("Chunk {index} of {total}: {error}")
    } else {
        error.to_string()
    }
}

#[allow(clippy::too_many_arguments)]
async fn proofread_chunks<E>(
    provider: &Provider,
    model: &str,
    text: &str,
    diagnostics: &[Diagnostic],
    settings: &Settings,
    timeout: Duration,
    cancel: &CancellationToken,
    run_id: u32,
    cache: Option<&ChunkCache>,
    emit: &mut E,
) -> Result<ProofreadOutcome, ProofreadFailure>
where
    E: FnMut(LlmEvent) + Send,
{
    let chunked = chunk::split_text(text);
    let total = chunked.chunks.len();
    if total == 0 {
        return Err(ProofreadFailure::Error(
            "Add some text to proofread first.".to_owned(),
        ));
    }
    let concurrency = settings::clamp_chunk_concurrency(settings.chunk_concurrency) as usize;
    if concurrency > 1 && total > 1 {
        return proofread_chunks_concurrent(
            provider,
            model,
            text,
            &chunked,
            diagnostics,
            settings,
            timeout,
            cancel,
            run_id,
            cache,
            concurrency,
            emit,
        )
        .await;
    }
    let total_u32 = total as u32;
    let ranges = chunked.chunk_utf16_ranges();
    let mut corrected: Vec<String> = Vec::with_capacity(total);
    let mut warnings = Vec::new();
    let mut first_token_ms: Option<u32> = None;
    let run_started = Instant::now();

    let cancelled_outcome = |corrected: &[String],
                             warnings: &[String],
                             first_token_ms: Option<u32>|
     -> ProofreadFailure {
        if corrected.is_empty() {
            return ProofreadFailure::Cancelled;
        }
        let partial = chunked.join_completed_partial(corrected);
        let total_ms = elapsed_ms(run_started);
        let first_token_ms = first_token_ms.unwrap_or(total_ms);
        let mut all_warnings = warnings.to_vec();
        all_warnings.push(format!(
            "Stopped after chunk {} of {total_u32}. Completed chunks were kept.",
            corrected.len()
        ));
        ProofreadFailure::CancelledPartial(ProofreadOutcome {
            corrected: partial,
            first_token_ms,
            total_ms,
            warning: Some(all_warnings.join(" ")),
        })
    };

    for (index, chunk) in chunked.chunks.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(cancelled_outcome(&corrected, &warnings, first_token_ms));
        }
        let chunk_number = (index + 1) as u32;
        emit(LlmEvent::progress(run_id, chunk_number, total_u32));
        if cancel.is_cancelled() {
            return Err(cancelled_outcome(&corrected, &warnings, first_token_ms));
        }

        let (range_start, range_end) = ranges.get(index).copied().unwrap_or((0, 0));
        let chunk_diagnostics = localize_diagnostics(diagnostics, range_start, range_end);
        let grounding_sig = prompts::grounding_signature(
            settings.ground_with_linters,
            &chunk.text,
            &chunk_diagnostics,
        );
        let cache_key = ChunkCacheKey {
            provider_id: provider.id.clone(),
            base_url: provider.base_url.clone(),
            model: model.to_owned(),
            context: settings.context.trim().to_owned(),
            ground_with_linters: settings.ground_with_linters,
            text: chunk.text.clone(),
            before: chunk.before.clone(),
            after: chunk.after.clone(),
            grounding_signature: grounding_sig,
        };

        if let Some(cached) = cache.and_then(|c| c.get(&cache_key)) {
            if first_token_ms.is_none() {
                first_token_ms = Some(elapsed_ms(run_started));
            }
            corrected.push(cached);
            let partial_text = chunked.join_completed_partial(&corrected);
            let partial_diff = diff::diff_corrections_with_protected(
                text,
                &partial_text,
                diagnostics,
                settings.protected_spans,
            );
            emit(LlmEvent::chunk_done(
                run_id,
                chunk_number,
                total_u32,
                partial_text,
                partial_diff,
            ));
            continue;
        }

        let has_neighbours = chunk.before.is_some() || chunk.after.is_some();
        let user_message = prompts::build_chunk_user_message(
            &chunk.text,
            chunk.before.as_deref(),
            chunk.after.as_deref(),
        );
        let temperature = prompts::PROOFREAD_TEMPERATURE;
        let mut attempts = 0;

        loop {
            if cancel.is_cancelled() {
                return Err(cancelled_outcome(&corrected, &warnings, first_token_ms));
            }
            attempts += 1;
            let system_prompt = if attempts == 1 {
                prompts::build_chunk_system_prompt(
                    &settings.context,
                    settings.ground_with_linters,
                    &chunk.text,
                    &chunk_diagnostics,
                    has_neighbours,
                )
            } else {
                prompts::build_chunk_retry_system_prompt(
                    &settings.context,
                    settings.ground_with_linters,
                    &chunk.text,
                    &chunk_diagnostics,
                    has_neighbours,
                )
            };
            let result = client::stream_chat(
                provider,
                model,
                &system_prompt,
                &user_message,
                temperature,
                timeout,
                cancel,
                |snapshot| {
                    let combined = chunked.join_so_far(&corrected, snapshot);
                    emit(LlmEvent::snapshot(run_id, &combined).with_chunk(chunk_number, total_u32));
                },
            )
            .await;

            match result {
                Err(client::LlmError::Cancelled) => {
                    return Err(cancelled_outcome(&corrected, &warnings, first_token_ms));
                }
                Err(error) => {
                    return Err(ProofreadFailure::Error(chunk_error(
                        chunk_number,
                        total_u32,
                        &error,
                    )));
                }
                Ok(outcome) => {
                    if attempts == 1
                        && let Some(reason) = retry_reason(&chunk.text, &outcome.cleanup)
                    {
                        let prefix = chunked.join_so_far(&corrected, "");
                        emit(
                            LlmEvent::retry(run_id, &reason, &prefix)
                                .with_chunk(chunk_number, total_u32),
                        );
                        continue;
                    }
                    let mut clean = true;
                    if attempts > 1
                        && let Some(reason) = retry_reason(&chunk.text, &outcome.cleanup)
                    {
                        clean = false;
                        warnings.push(chunk_warning(chunk_number, total_u32, &reason));
                    }
                    if first_token_ms.is_none() {
                        first_token_ms = Some(outcome.first_token_ms);
                    }
                    if clean && let Some(cache) = cache {
                        cache.insert(cache_key.clone(), outcome.cleanup.text.clone());
                    }
                    corrected.push(outcome.cleanup.text);
                    if total > 1 {
                        let partial_text = chunked.join_completed_partial(&corrected);
                        let partial_diff = diff::diff_corrections_with_protected(
                            text,
                            &partial_text,
                            diagnostics,
                            settings.protected_spans,
                        );
                        emit(LlmEvent::chunk_done(
                            run_id,
                            chunk_number,
                            total_u32,
                            partial_text,
                            partial_diff,
                        ));
                    }
                    break;
                }
            }
        }
    }

    let corrected = chunked.join_corrected(&corrected);
    let total_ms = elapsed_ms(run_started);
    let first_token_ms = first_token_ms.unwrap_or(total_ms);
    let warning = if warnings.is_empty() {
        None
    } else {
        Some(warnings.join(" "))
    };
    Ok(ProofreadOutcome {
        corrected,
        first_token_ms,
        total_ms,
        warning,
    })
}

struct ConcurrentChunkResult {
    index: usize,
    cache_key: ChunkCacheKey,
    text: String,
    clean: bool,
    first_token_ms: u32,
    warning: Option<String>,
}

/// Bounded parallel chunk proofreading (`concurrency` in `2..=4`) for
/// multi-slot local servers (llama.cpp / vLLM). Preserves exact chunk order,
/// original whitespace, `ChunkCache` reuse, and partial-cancel retention.
#[allow(clippy::too_many_arguments)]
async fn proofread_chunks_concurrent<E>(
    provider: &Provider,
    model: &str,
    text: &str,
    chunked: &chunk::ChunkedText,
    diagnostics: &[Diagnostic],
    settings: &Settings,
    timeout: Duration,
    cancel: &CancellationToken,
    run_id: u32,
    cache: Option<&ChunkCache>,
    concurrency: usize,
    emit: &mut E,
) -> Result<ProofreadOutcome, ProofreadFailure>
where
    E: FnMut(LlmEvent) + Send,
{
    let total = chunked.chunks.len();
    let total_u32 = total as u32;
    let ranges = chunked.chunk_utf16_ranges();
    let run_started = Instant::now();

    let mut slots: Vec<Option<String>> = vec![None; total];
    let mut warnings: Vec<(usize, String)> = Vec::new();
    let mut first_token_ms: Option<u32> = None;
    let mut completed_count = 0u32;

    let semaphore = Arc::new(Semaphore::new(concurrency));
    let local_cancel = CancellationToken::new();
    let bridge_parent = cancel.clone();
    let bridge_child = local_cancel.clone();
    let cancel_bridge = tokio::spawn(async move {
        bridge_parent.cancelled().await;
        bridge_child.cancel();
    });

    let mut join_set: JoinSet<Result<ConcurrentChunkResult, (usize, client::LlmError)>> =
        JoinSet::new();

    for (index, chunk) in chunked.chunks.iter().enumerate() {
        if cancel.is_cancelled() {
            local_cancel.cancel();
            break;
        }
        let (range_start, range_end) = ranges.get(index).copied().unwrap_or((0, 0));
        let chunk_diagnostics = localize_diagnostics(diagnostics, range_start, range_end);
        let grounding_sig = prompts::grounding_signature(
            settings.ground_with_linters,
            &chunk.text,
            &chunk_diagnostics,
        );
        let cache_key = ChunkCacheKey {
            provider_id: provider.id.clone(),
            base_url: provider.base_url.clone(),
            model: model.to_owned(),
            context: settings.context.trim().to_owned(),
            ground_with_linters: settings.ground_with_linters,
            text: chunk.text.clone(),
            before: chunk.before.clone(),
            after: chunk.after.clone(),
            grounding_signature: grounding_sig,
        };

        if let Some(cached) = cache.and_then(|c| c.get(&cache_key)) {
            if first_token_ms.is_none() {
                first_token_ms = Some(elapsed_ms(run_started));
            }
            slots[index] = Some(cached);
            completed_count += 1;
            let partial_text = chunked.join_completed_sparse(&slots);
            let partial_diff = diff::diff_corrections_with_protected(
                text,
                &partial_text,
                diagnostics,
                settings.protected_spans,
            );
            emit(LlmEvent::progress(run_id, completed_count, total_u32));
            emit(LlmEvent::chunk_done(
                run_id,
                completed_count,
                total_u32,
                partial_text,
                partial_diff,
            ));
            continue;
        }

        let has_neighbours = chunk.before.is_some() || chunk.after.is_some();
        let user_message = prompts::build_chunk_user_message(
            &chunk.text,
            chunk.before.as_deref(),
            chunk.after.as_deref(),
        );
        let system_prompt_1 = prompts::build_chunk_system_prompt(
            &settings.context,
            settings.ground_with_linters,
            &chunk.text,
            &chunk_diagnostics,
            has_neighbours,
        );
        let system_prompt_2 = prompts::build_chunk_retry_system_prompt(
            &settings.context,
            settings.ground_with_linters,
            &chunk.text,
            &chunk_diagnostics,
            has_neighbours,
        );
        let chunk_text = chunk.text.clone();
        let provider_cloned = provider.clone();
        let model_cloned = model.to_owned();
        let sem = Arc::clone(&semaphore);
        let task_cancel = local_cancel.clone();
        let chunk_number = (index + 1) as u32;

        join_set.spawn(async move {
            let _permit = tokio::select! {
                _ = task_cancel.cancelled() => return Err((index, client::LlmError::Cancelled)),
                permit = sem.acquire_owned() => match permit {
                    Ok(p) => p,
                    Err(_) => return Err((index, client::LlmError::Cancelled)),
                }
            };
            let mut attempts = 0;
            loop {
                if task_cancel.is_cancelled() {
                    return Err((index, client::LlmError::Cancelled));
                }
                attempts += 1;
                let sys = if attempts == 1 {
                    &system_prompt_1
                } else {
                    &system_prompt_2
                };
                match client::stream_chat(
                    &provider_cloned,
                    &model_cloned,
                    sys,
                    &user_message,
                    prompts::PROOFREAD_TEMPERATURE,
                    timeout,
                    &task_cancel,
                    |_| {},
                )
                .await
                {
                    Err(error) => return Err((index, error)),
                    Ok(outcome) => {
                        if attempts == 1 && retry_reason(&chunk_text, &outcome.cleanup).is_some() {
                            continue;
                        }
                        let warning = if attempts > 1 {
                            retry_reason(&chunk_text, &outcome.cleanup)
                                .map(|reason| chunk_warning(chunk_number, total_u32, &reason))
                        } else {
                            None
                        };
                        let clean = warning.is_none();
                        return Ok(ConcurrentChunkResult {
                            index,
                            cache_key,
                            text: outcome.cleanup.text,
                            clean,
                            first_token_ms: outcome.first_token_ms,
                            warning,
                        });
                    }
                }
            }
        });
    }

    if !join_set.is_empty() && !cancel.is_cancelled() {
        emit(LlmEvent::progress(
            run_id,
            completed_count.saturating_add(1).min(total_u32),
            total_u32,
        ));
    }

    let mut first_error: Option<String> = None;
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok(Ok(result)) => {
                if first_token_ms.is_none() {
                    first_token_ms = Some(result.first_token_ms);
                }
                if result.clean
                    && let Some(cache) = cache
                {
                    cache.insert(result.cache_key, result.text.clone());
                }
                if let Some(w) = result.warning {
                    warnings.push((result.index, w));
                }
                slots[result.index] = Some(result.text);
                completed_count += 1;
                let partial_text = chunked.join_completed_sparse(&slots);
                let partial_diff = diff::diff_corrections_with_protected(
                    text,
                    &partial_text,
                    diagnostics,
                    settings.protected_spans,
                );
                emit(LlmEvent::progress(run_id, completed_count, total_u32));
                emit(LlmEvent::chunk_done(
                    run_id,
                    completed_count,
                    total_u32,
                    partial_text,
                    partial_diff,
                ));
            }
            Ok(Err((_index, client::LlmError::Cancelled))) => {}
            Ok(Err((index, error))) => {
                if first_error.is_none() {
                    first_error = Some(chunk_error((index + 1) as u32, total_u32, &error));
                }
                local_cancel.cancel();
            }
            Err(join_err) => {
                if first_error.is_none() && !join_err.is_cancelled() {
                    first_error = Some(format!("Chunk worker failed: {join_err}"));
                }
                local_cancel.cancel();
            }
        }
    }

    cancel_bridge.abort();
    warnings.sort_by_key(|(idx, _)| *idx);
    let mut warning_list: Vec<String> = warnings.into_iter().map(|(_, w)| w).collect();

    if cancel.is_cancelled() {
        if completed_count == 0 {
            return Err(ProofreadFailure::Cancelled);
        }
        let partial = chunked.join_completed_sparse(&slots);
        let total_ms = elapsed_ms(run_started);
        let first_token_ms = first_token_ms.unwrap_or(total_ms);
        warning_list.push(format!(
            "Stopped after chunk {completed_count} of {total_u32}. Completed chunks were kept."
        ));
        return Err(ProofreadFailure::CancelledPartial(ProofreadOutcome {
            corrected: partial,
            first_token_ms,
            total_ms,
            warning: Some(warning_list.join(" ")),
        }));
    }

    if let Some(error) = first_error {
        return Err(ProofreadFailure::Error(error));
    }

    let corrected_chunks: Vec<String> = slots
        .into_iter()
        .enumerate()
        .map(|(i, slot)| slot.unwrap_or_else(|| chunked.chunks[i].text.clone()))
        .collect();
    let corrected = chunked.join_corrected(&corrected_chunks);
    let total_ms = elapsed_ms(run_started);
    let first_token_ms = first_token_ms.unwrap_or(total_ms);
    let warning = if warning_list.is_empty() {
        None
    } else {
        Some(warning_list.join(" "))
    };
    Ok(ProofreadOutcome {
        corrected,
        first_token_ms,
        total_ms,
        warning,
    })
}

/// Re-lint the corrected text and attach warnings to the correction that
/// introduced each new diagnostic. Failure to lint never fails the proofread.
async fn verify_corrected_text(
    settings: &Settings,
    original: &str,
    corrected: &str,
    original_diagnostics: &[Diagnostic],
    diff_result: &mut DiffResult,
) {
    let Ok(config_dir) = settings::config_dir() else {
        return;
    };
    let corrected_diagnostics = crate::lint::lint_text_async_with_timeout(
        &config_dir,
        corrected,
        settings,
        crate::lint::LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS,
    )
    .await
    .diagnostics;
    diff::attach_verification_warnings(
        original,
        corrected,
        original_diagnostics,
        &corrected_diagnostics,
        &mut diff_result.corrections,
    );
}

/// Run the real proofreading pipeline without a Tauri app handle: Stage A
/// linting, Stage B chunked LLM rewrite with retries, Stage C diff and
/// Stage E linter verification. The optional decision check is not included
/// because it never changes the corrected text.
#[allow(clippy::too_many_arguments)]
pub async fn proofread_text<E>(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    text: &str,
    run_id: u32,
    cancel: &CancellationToken,
    emit: &mut E,
) -> Result<ProofreadResult, ProofreadFailure>
where
    E: FnMut(LlmEvent) + Send,
{
    proofread_text_with_cache(provider, model, settings, text, run_id, cancel, None, emit).await
}

fn append_warning(existing: Option<String>, extra: String) -> Option<String> {
    match existing {
        Some(prev) if !prev.trim().is_empty() => Some(format!("{prev} {extra}")),
        _ => Some(extra),
    }
}

#[allow(clippy::too_many_arguments)]
async fn proofread_text_with_cache<E>(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    text: &str,
    run_id: u32,
    cancel: &CancellationToken,
    cache: Option<&ChunkCache>,
    emit: &mut E,
) -> Result<ProofreadResult, ProofreadFailure>
where
    E: FnMut(LlmEvent) + Send,
{
    let run_started = Instant::now();
    // Stage A always runs: its diagnostics ground the prompt when enabled
    // and categorise Stage C hunks even when prompt grounding is off.
    let (diagnostics, vale_notice) = lint_for_proofread(settings, text).await;

    if cancel.is_cancelled() {
        return Err(ProofreadFailure::Cancelled);
    }

    emit(LlmEvent::started(run_id, &provider.id, model));
    if settings.depth == ProofreadDepth::Thorough {
        emit(LlmEvent::phase(run_id, "Pass 1 of 2"));
    }

    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let outcome = proofread_chunks(
        provider,
        model,
        text,
        &diagnostics,
        settings,
        timeout,
        cancel,
        run_id,
        cache,
        emit,
    )
    .await?;

    let mut diff_result = diff::diff_corrections_with_protected(
        text,
        &outcome.corrected,
        &diagnostics,
        settings.protected_spans,
    );

    // Fast depth (default): Pass 1 + Stage 5 deterministic guards (< 1 ms) only.
    // Skips Stage E re-linting, d3:mini checks, and Pass 2.
    if settings.depth == ProofreadDepth::Fast {
        return Ok(ProofreadResult {
            corrected: outcome.corrected,
            diff: diff_result,
            diagnostics,
            first_token_ms: outcome.first_token_ms,
            total_ms: outcome.total_ms,
            warning: outcome.warning,
            vale_notice,
            pass2_changed: false,
            pre_decision: PreDecisionState::NotRun,
        });
    }

    // Thorough depth: post-Pass-1 Stage E verification -> optional meaning check
    // -> targeted sentence-scoped Pass 2 -> final Stage E verification.
    // Cancelling after Pass 1 finishes always retains the completed Pass 1 diff.
    let pass1_corrected = outcome.corrected;
    let mut warning = outcome.warning;

    if cancel.is_cancelled() {
        return Ok(ProofreadResult {
            corrected: pass1_corrected,
            diff: diff_result,
            diagnostics,
            first_token_ms: outcome.first_token_ms,
            total_ms: elapsed_ms(run_started),
            warning: append_warning(
                warning,
                "Stopped after Pass 1. Completed Pass 1 corrections were kept.".to_owned(),
            ),
            vale_notice,
            pass2_changed: false,
            pre_decision: PreDecisionState::NotRun,
        });
    }

    emit(LlmEvent::phase(run_id, "Checking draft"));
    verify_corrected_text(
        settings,
        text,
        &pass1_corrected,
        &diagnostics,
        &mut diff_result,
    )
    .await;

    if cancel.is_cancelled() {
        return Ok(ProofreadResult {
            corrected: pass1_corrected,
            diff: diff_result,
            diagnostics,
            first_token_ms: outcome.first_token_ms,
            total_ms: elapsed_ms(run_started),
            warning: append_warning(
                warning,
                "Stopped after Pass 1. Completed Pass 1 corrections were kept.".to_owned(),
            ),
            vale_notice,
            pass2_changed: false,
            pre_decision: PreDecisionState::NotRun,
        });
    }

    // Run optional meaning-change check before Pass 2 so Pass 2 can audit any
    // sentence flagged by the decision model.
    let voice_history = load_voice_history(settings);
    let mut pre_decision = PreDecisionState::NotRun;
    match decision_target(settings) {
        DecisionTarget::Ready(decision_provider, decision_model) => {
            let eligible = decision::select_decision_groups(text, &diff_result, &diagnostics);
            if !eligible.is_empty() {
                emit(LlmEvent::phase(run_id, "Checking meaning"));
            }
            let mut meaning_outcome = optional_decision_update(
                &decision_provider,
                &decision_model,
                text,
                &diff_result,
                &diagnostics,
                &voice_history,
                timeout,
                cancel,
                |completed, total| {
                    if total > 0 {
                        emit(LlmEvent::phase_progress(
                            run_id,
                            "Checking meaning",
                            completed,
                            total,
                        ));
                    }
                },
            )
            .await;
            if let Err(ref failure) = meaning_outcome
                && failure.kind == Some(decision::DecisionFailure::NoEndpoint)
                && settings.decision_model.fallback_to_main_model
                && !cancel.is_cancelled()
            {
                meaning_outcome = decision::check_large_rewrites_with_main_model(
                    provider,
                    model,
                    text,
                    &diff_result,
                    &diagnostics,
                    timeout,
                    cancel,
                    |completed, total| {
                        if total > 0 {
                            emit(LlmEvent::phase_progress(
                                run_id,
                                "Checking meaning",
                                completed,
                                total,
                            ));
                        }
                    },
                )
                .await;
            }
            if !cancel.is_cancelled() {
                match meaning_outcome {
                    Ok(res) => {
                        diff_result = res.updated;
                        pre_decision = PreDecisionState::Checked(res.checked);
                    }
                    Err(failure) => {
                        pre_decision = PreDecisionState::Failed {
                            explanation: failure.explanation,
                            message: failure.message,
                        };
                    }
                }
            }
        }
        DecisionTarget::MainModelFallback(main_provider, main_model) => {
            emit(LlmEvent::phase(run_id, "Checking meaning"));
            let meaning_outcome = decision::check_large_rewrites_with_main_model(
                &main_provider,
                &main_model,
                text,
                &diff_result,
                &diagnostics,
                timeout,
                cancel,
                |completed, total| {
                    if total > 0 {
                        emit(LlmEvent::phase_progress(
                            run_id,
                            "Checking meaning",
                            completed,
                            total,
                        ));
                    }
                },
            )
            .await;
            if !cancel.is_cancelled() {
                match meaning_outcome {
                    Ok(res) => {
                        diff_result = res.updated;
                        pre_decision = PreDecisionState::Checked(res.checked);
                    }
                    Err(failure) => {
                        pre_decision = PreDecisionState::Failed {
                            explanation: failure.explanation,
                            message: failure.message,
                        };
                    }
                }
            }
        }
        DecisionTarget::Off | DecisionTarget::Unconfigured(_) => {}
    }

    if cancel.is_cancelled() {
        return Ok(ProofreadResult {
            corrected: pass1_corrected,
            diff: diff_result,
            diagnostics,
            first_token_ms: outcome.first_token_ms,
            total_ms: elapsed_ms(run_started),
            warning: append_warning(
                warning,
                "Stopped during meaning check. Completed Pass 1 corrections were kept.".to_owned(),
            ),
            vale_notice,
            pass2_changed: false,
            pre_decision,
        });
    }

    let targets = pass2::select_pass2_targets(text, &diff_result);
    let mut final_corrected = pass1_corrected.clone();
    let mut final_diff = diff_result.clone();
    let mut pass2_changed = false;

    if !targets.is_empty() {
        // Show the completed Pass 1 diff in the output pane while Pass 2 audits
        // the flagged sentence(s).
        emit(LlmEvent::chunk_done(
            run_id,
            1,
            2,
            pass1_corrected.clone(),
            diff_result.clone(),
        ));
        emit(LlmEvent::phase_progress(
            run_id,
            "Pass 2 of 2",
            1,
            targets.len() as u32,
        ));
        match pass2::run_pass2_repairs(
            provider,
            model,
            settings,
            text,
            &diff_result,
            &targets,
            timeout,
            cancel,
            |index, total| {
                emit(LlmEvent::phase_progress(run_id, "Pass 2 of 2", index, total));
            },
        )
        .await
        {
            Ok(p2_outcome) => {
                if p2_outcome.corrected != pass1_corrected {
                    pass2_changed = true;
                    final_corrected = p2_outcome.corrected;
                    final_diff = diff::diff_corrections_with_protected(
                        text,
                        &final_corrected,
                        &diagnostics,
                        settings.protected_spans,
                    );
                    if !cancel.is_cancelled() {
                        emit(LlmEvent::phase(run_id, "Checking Pass 2 draft"));
                        verify_corrected_text(
                            settings,
                            text,
                            &final_corrected,
                            &diagnostics,
                            &mut final_diff,
                        )
                        .await;
                    }
                }
            }
            Err(pass2::Pass2Failure::Cancelled) => {
                warning = append_warning(
                    warning,
                    "Stopped during Pass 2. Completed Pass 1 corrections were kept.".to_owned(),
                );
            }
            Err(pass2::Pass2Failure::Error(message)) => {
                warning = append_warning(
                    warning,
                    format!("Pass 2 skipped ({message}). Completed Pass 1 corrections were kept."),
                );
            }
        }
    }

    Ok(ProofreadResult {
        corrected: final_corrected,
        diff: final_diff,
        diagnostics,
        first_token_ms: outcome.first_token_ms,
        total_ms: elapsed_ms(run_started),
        warning,
        vale_notice,
        pass2_changed,
        pre_decision,
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_proofread(
    app: AppHandle,
    run_id: u32,
    cancel: CancellationToken,
    provider: Provider,
    model: String,
    settings: Settings,
    text: String,
) {
    let mut emit = |event: LlmEvent| {
        let _ = app.emit("llm:event", event);
    };
    let cache = app.state::<ChunkCache>();

    match proofread_text_with_cache(
        &provider,
        &model,
        &settings,
        &text,
        run_id,
        &cancel,
        Some(cache.inner()),
        &mut emit,
    )
    .await
    {
        Err(ProofreadFailure::Cancelled) => emit(LlmEvent::cancelled(run_id)),
        Err(ProofreadFailure::CancelledPartial(outcome)) => {
            let (diagnostics, _) = lint_for_proofread(&settings, &text).await;
            let diff_result = diff::diff_corrections_with_protected(
                &text,
                &outcome.corrected,
                &diagnostics,
                settings.protected_spans,
            );
            emit(LlmEvent::decision_status_off(run_id));
            emit(LlmEvent::done(
                run_id,
                outcome.first_token_ms,
                outcome.total_ms,
                outcome.corrected,
                outcome.warning,
                diff_result,
            ));
        }
        Err(ProofreadFailure::Error(message)) => emit(LlmEvent::error(run_id, message)),
        Ok(ProofreadResult {
            corrected,
            diff: diff_result,
            diagnostics,
            first_token_ms,
            total_ms,
            warning,
            vale_notice: _,
            pass2_changed,
            pre_decision,
        }) => {
            emit(LlmEvent::done(
                run_id,
                first_token_ms,
                total_ms,
                corrected,
                warning,
                diff_result.clone(),
            ));

            // Fast depth skips decision checks and disagreement adjudication.
            if settings.depth == ProofreadDepth::Fast {
                emit(LlmEvent::decision_status_off(run_id));
                return;
            }

            let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
            match decision_target(&settings) {
                DecisionTarget::Off => emit(LlmEvent::decision_status_off(run_id)),
                DecisionTarget::Unconfigured(reason) => {
                    emit(LlmEvent::decision_status_failed(
                        run_id,
                        reason.to_owned(),
                        String::new(),
                    ));
                }
                DecisionTarget::Ready(decision_provider, decision_model)
                    if !cancel.is_cancelled() =>
                {
                    let mut progress_started = false;
                    let voice_history = load_voice_history(&settings);
                    let dictionary_terms = if settings.decision_model.adjudicate_disagreements {
                        settings::config_dir()
                            .ok()
                            .and_then(|dir| crate::lint::dictionary::load_dictionary(&dir).ok())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    let disagreement_count = if settings.decision_model.adjudicate_disagreements {
                        decision::select_disagreements_with_protected(
                            &text,
                            &diff_result,
                            &diagnostics,
                            &dictionary_terms,
                            settings.protected_spans,
                        )
                        .len() as u32
                    } else {
                        0
                    };

                    // Reuse pre-Pass-2 meaning-change results when Pass 2 left
                    // the draft unchanged; re-run meaning check only if Pass 2
                    // modified the draft.
                    let mut used_fallback = false;
                    let mut outcome: Result<
                        decision::DecisionCheckOutcome,
                        decision::DecisionCheckFailure,
                    > = if !pass2_changed {
                        match pre_decision {
                            PreDecisionState::Checked(checked) => {
                                Ok(decision::DecisionCheckOutcome {
                                    checked,
                                    updated: diff_result.clone(),
                                })
                            }
                            PreDecisionState::Failed {
                                explanation,
                                message,
                            } => Err(decision::DecisionCheckFailure {
                                kind: None,
                                checked: 0,
                                explanation,
                                message,
                            }),
                            PreDecisionState::NotRun => Ok(decision::DecisionCheckOutcome {
                                checked: 0,
                                updated: diff_result.clone(),
                            }),
                        }
                    } else {
                        let meaning_count = decision::select_decision_groups(
                            &text,
                            &diff_result,
                            &diagnostics,
                        )
                        .len() as u32;
                        let combined_total = meaning_count + disagreement_count;
                        let mut res = optional_decision_update(
                            &decision_provider,
                            &decision_model,
                            &text,
                            &diff_result,
                            &diagnostics,
                            &voice_history,
                            timeout,
                            &cancel,
                            |completed, total| {
                                let target_total = combined_total.max(total);
                                if target_total > 0 {
                                    progress_started = true;
                                    emit(LlmEvent::decision_phase_progress(
                                        run_id,
                                        "Checking meaning",
                                        completed,
                                        target_total,
                                    ));
                                }
                            },
                        )
                        .await;
                        if let Err(ref failure) = res
                            && failure.kind == Some(decision::DecisionFailure::NoEndpoint)
                            && settings.decision_model.fallback_to_main_model
                            && !cancel.is_cancelled()
                        {
                            used_fallback = true;
                            res = decision::check_large_rewrites_with_main_model(
                                &provider,
                                &model,
                                &text,
                                &diff_result,
                                &diagnostics,
                                timeout,
                                &cancel,
                                |completed, total| {
                                    if total > 0 {
                                        progress_started = true;
                                        emit(LlmEvent::decision_phase_progress(
                                            run_id,
                                            "Checking meaning",
                                            completed,
                                            total,
                                        ));
                                    }
                                },
                            )
                            .await;
                        }
                        res
                    };

                    if !used_fallback
                        && settings.decision_model.adjudicate_disagreements
                        && !cancel.is_cancelled()
                        && let Ok(meaning_result) = outcome
                    {
                        let base_checked = meaning_result.checked;
                        let base_updated = meaning_result.updated;
                        match decision::adjudicate_disagreements_with_options(
                            &decision_provider,
                            &decision_model,
                            &text,
                            &base_updated,
                            &diagnostics,
                            &dictionary_terms,
                            &voice_history,
                            settings.protected_spans,
                            timeout,
                            &cancel,
                            |completed, total| {
                                let target_total = disagreement_count.max(total);
                                if target_total > 0 {
                                    progress_started = true;
                                    emit(LlmEvent::decision_phase_progress(
                                        run_id,
                                        "Adjudicating disagreements",
                                        completed,
                                        target_total,
                                    ));
                                }
                            },
                        )
                        .await
                        {
                            Ok(adj_result) => {
                                outcome = Ok(decision::DecisionCheckOutcome {
                                    checked: base_checked + adj_result.checked,
                                    updated: adj_result.updated,
                                });
                            }
                            Err(failure) => {
                                if base_updated != diff_result && !cancel.is_cancelled() {
                                    emit(LlmEvent::decisions(run_id, base_updated));
                                }
                                outcome = Err(failure);
                            }
                        }
                    }
                    if progress_started {
                        emit(LlmEvent::decision_progress_end(run_id));
                    }
                    if !cancel.is_cancelled() {
                        match outcome {
                            Ok(result) => {
                                emit(LlmEvent::decision_status(run_id, result.checked));
                                if result.updated != diff_result {
                                    emit(LlmEvent::decisions(run_id, result.updated));
                                }
                            }
                            Err(failure) => emit(LlmEvent::decision_status_failed(
                                run_id,
                                failure.explanation,
                                failure.message,
                            )),
                        }
                    }
                }
                DecisionTarget::MainModelFallback(main_provider, main_model)
                    if !cancel.is_cancelled() =>
                {
                    if !pass2_changed {
                        match pre_decision {
                            PreDecisionState::Checked(checked) => {
                                emit(LlmEvent::decision_status(run_id, checked));
                            }
                            PreDecisionState::Failed {
                                explanation,
                                message,
                            } => emit(LlmEvent::decision_status_failed(
                                run_id,
                                explanation,
                                message,
                            )),
                            PreDecisionState::NotRun => emit(LlmEvent::decision_status(run_id, 0)),
                        }
                    } else {
                        let mut progress_started = false;
                        let outcome = decision::check_large_rewrites_with_main_model(
                            &main_provider,
                            &main_model,
                            &text,
                            &diff_result,
                            &diagnostics,
                            timeout,
                            &cancel,
                            |completed, total| {
                                if total > 0 {
                                    progress_started = true;
                                    emit(LlmEvent::decision_phase_progress(
                                        run_id,
                                        "Checking meaning",
                                        completed,
                                        total,
                                    ));
                                }
                            },
                        )
                        .await;
                        if progress_started {
                            emit(LlmEvent::decision_progress_end(run_id));
                        }
                        if !cancel.is_cancelled() {
                            match outcome {
                                Ok(result) => {
                                    emit(LlmEvent::decision_status(run_id, result.checked));
                                    if result.updated != diff_result {
                                        emit(LlmEvent::decisions(run_id, result.updated));
                                    }
                                }
                                Err(failure) => emit(LlmEvent::decision_status_failed(
                                    run_id,
                                    failure.explanation,
                                    failure.message,
                                )),
                            }
                        }
                    }
                }
                DecisionTarget::Ready(..) | DecisionTarget::MainModelFallback(..) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starting_a_new_run_cancels_the_previous_one() {
        let runs = LlmRuns::default();
        let first = CancellationToken::new();
        runs.begin(1, first.clone());
        assert!(!first.is_cancelled());

        let second = CancellationToken::new();
        runs.begin(2, second.clone());
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());

        assert!(runs.cancel_active());
        assert!(second.is_cancelled());
        assert!(!runs.cancel_active());
    }

    #[test]
    fn clearing_a_finished_run_only_drops_matching_ids() {
        let runs = LlmRuns::default();
        let first = CancellationToken::new();
        runs.begin(1, first.clone());
        let second = CancellationToken::new();
        runs.begin(2, second.clone());

        runs.clear(1);
        assert!(!second.is_cancelled());
        runs.clear(2);
        assert!(!runs.cancel_active());
        assert!(!second.is_cancelled());
    }

    #[test]
    fn analysis_passes_are_independent_until_cancelled() {
        let runs = AnalysisRuns::default();
        let style = CancellationToken::new();
        let explanation = CancellationToken::new();
        let readability = CancellationToken::new();
        let repetition = CancellationToken::new();
        let style_id = runs.begin(AnalysisKind::Style, style.clone());
        let _explanation_id = runs.begin(AnalysisKind::Explanation, explanation.clone());
        let _readability_id = runs.begin(AnalysisKind::Readability, readability.clone());
        let _repetition_id = runs.begin(AnalysisKind::Repetition, repetition.clone());

        // A new Style request replaces the previous Style token only.
        let new_style = CancellationToken::new();
        let new_style_id = runs.begin(AnalysisKind::Style, new_style.clone());
        assert!(style.is_cancelled());
        assert!(new_style_id > style_id);
        assert!(!explanation.is_cancelled());
        assert!(!repetition.is_cancelled());
        assert!(!new_style.is_cancelled());

        // Clearing an old id does not drop the newer request.
        runs.clear(AnalysisKind::Style, style_id);
        assert!(!new_style.is_cancelled());

        // Clearing a finished pass drops its slot without cancelling the token.
        runs.clear(AnalysisKind::Style, new_style_id);
        assert!(!new_style.is_cancelled());

        // Restore active passes and cancel both kinds.
        let current_style = CancellationToken::new();
        runs.begin(AnalysisKind::Style, current_style.clone());
        let current_explanation = CancellationToken::new();
        runs.begin(AnalysisKind::Explanation, current_explanation.clone());
        let current_readability = CancellationToken::new();
        runs.begin(AnalysisKind::Readability, current_readability.clone());
        let current_repetition = CancellationToken::new();
        runs.begin(AnalysisKind::Repetition, current_repetition.clone());
        runs.cancel_all();
        assert!(current_style.is_cancelled());
        assert!(current_explanation.is_cancelled());
        assert!(current_readability.is_cancelled());
        assert!(current_repetition.is_cancelled());
    }

    #[test]
    fn export_file_writes_utf8_contents() {
        let dir = crate::test_temp_dir("export");
        let path = dir.join("corrected.md");
        write_export_file(
            path.to_string_lossy().into_owned(),
            "Café — corrected.\n".to_owned(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "Café — corrected.\n"
        );
        assert!(write_export_file("  ".to_owned(), "text".to_owned()).is_err());
    }

    #[test]
    fn read_text_file_for_paste_accepts_txt_and_md_and_rejects_other_files() {
        let dir = crate::test_temp_dir("paste-drop");
        let md = dir.join("notes.MD");
        std::fs::write(&md, "Hello, café.\n").unwrap();
        assert_eq!(read_text_file_for_paste(&md).unwrap(), "Hello, café.\n");

        let txt = dir.join("draft.txt");
        std::fs::write(&txt, "Plain text.").unwrap();
        assert_eq!(read_text_file_for_paste(&txt).unwrap(), "Plain text.");

        let pdf = dir.join("doc.pdf");
        std::fs::write(&pdf, b"%PDF-1.4").unwrap();
        assert!(read_text_file_for_paste(&pdf).unwrap_err().contains(".txt and .md"));

        let bin = dir.join("bad.txt");
        std::fs::write(&bin, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_text_file_for_paste(&bin).unwrap_err().contains("UTF-8"));
    }

    #[test]
    fn proofread_target_resolves_configured_provider_and_model() {
        let mut settings = Settings::default();
        settings.model = "fast-model".to_owned();
        let (provider, model) = proofread_target(&settings).unwrap();
        assert_eq!(provider.id, "ollama");
        assert_eq!(model, "fast-model");

        settings.model.clear();
        let empty = proofread_target(&settings).unwrap_err();
        assert!(empty.contains("No model"), "{empty}");

        settings.provider = "missing".to_owned();
        let missing = proofread_target(&settings).unwrap_err();
        assert!(missing.contains("missing"), "{missing}");
    }

    #[test]
    fn decision_target_is_off_by_default_and_requires_provider_and_model() {
        let mut settings = Settings::default();
        assert!(matches!(decision_target(&settings), DecisionTarget::Off));

        settings.decision_model.enabled = true;
        assert!(matches!(
            decision_target(&settings),
            DecisionTarget::Unconfigured("No decision model is selected.")
        ));

        settings.decision_model.provider = "missing".to_owned();
        settings.decision_model.model = "d1".to_owned();
        assert!(matches!(
            decision_target(&settings),
            DecisionTarget::Unconfigured("The decision provider isn't configured.")
        ));

        settings.decision_model.provider = "ollama".to_owned();
        match decision_target(&settings) {
            DecisionTarget::Ready(provider, model) => {
                assert_eq!(provider.id, "ollama");
                assert_eq!(model, "d1");
            }
            other => panic!("expected a ready decision target, got {other:?}"),
        }

        // With fallback_to_main_model enabled and no System One model set,
        // falls back cleanly to the configured proofreading model.
        settings.model = "qwen3".to_owned();
        settings.decision_model.model.clear();
        settings.decision_model.fallback_to_main_model = true;
        match decision_target(&settings) {
            DecisionTarget::MainModelFallback(provider, model) => {
                assert_eq!(provider.id, "ollama");
                assert_eq!(model, "qwen3");
            }
            other => panic!("expected MainModelFallback, got {other:?}"),
        }
    }

    #[test]
    fn optional_decision_failure_leaves_corrections_unchanged() {
        use crate::llm::mock_server::{MockResponse, MockServer};

        let server = MockServer::start(|_| MockResponse::json(422, r#"{"detail":"bad"}"#));
        let provider = Provider {
            id: "decision".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let original = "It is very good.";
        let corrected = "It is good.";
        let diff_result = diff::diff_corrections(original, corrected, &[]);
        let update = tauri::async_runtime::block_on(optional_decision_update(
            &provider,
            "d1",
            original,
            &diff_result,
            &[],
            &[],
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ));
        assert!(update.is_err());
        assert!(
            diff_result
                .corrections
                .iter()
                .all(|correction| !correction.optional)
        );
    }

    fn long_test_text() -> String {
        let paragraph = || {
            let mut words = vec!["word"; 399];
            words.push("teh");
            words.join(" ")
        };
        format!("\n  {}\r\n\r\n  {}\n", paragraph(), paragraph())
    }

    fn extract_text_block(message: &str) -> &str {
        let start = message.find("<text>\n").expect("<text> open") + "<text>\n".len();
        let end = message[start..].find("\n</text>").expect("</text> close") + start;
        &message[start..end]
    }

    #[test]
    fn proofread_chunks_processes_in_order_and_preserves_original_whitespace() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|request| {
            let body = request.json();
            let user = body["messages"][1]["content"].as_str().unwrap();
            let inner = extract_text_block(user);
            let corrected = inner.replace("teh", "the");
            let split = corrected.len() / 2;
            assert!(corrected.is_char_boundary(split));
            MockResponse::Sse {
                chunks: vec![
                    sse_delta(&corrected[..split]),
                    sse_delta(&corrected[split..]),
                    sse_done(),
                ],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let text = long_test_text();
        let settings = Settings::default();
        let cancel = CancellationToken::new();
        let run_id = 7;
        let mut events = Vec::new();
        let outcome = tauri::async_runtime::block_on(proofread_chunks(
            &provider,
            "model",
            &text,
            &[],
            &settings,
            Duration::from_secs(2),
            &cancel,
            run_id,
            None,
            &mut |event| events.push(event),
        ))
        .unwrap();

        assert_eq!(outcome.corrected, text.replace("teh", "the"));
        assert!(outcome.corrected.starts_with("\n  "));
        assert!(outcome.corrected.ends_with("\n"));
        assert!(outcome.corrected.contains("\r\n\r\n  "));
        assert_eq!(outcome.warning, None);
        assert!(outcome.first_token_ms <= outcome.total_ms);

        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        let sent: Vec<String> = requests
            .iter()
            .map(|request| {
                request.json()["messages"][1]["content"]
                    .as_str()
                    .expect("user message")
                    .to_owned()
            })
            .collect();
        // First chunk carries <after> neighbour context, second carries <before>.
        assert!(sent[0].contains("<after>\n"), "{}", sent[0]);
        assert!(!sent[0].contains("<before>\n"), "{}", sent[0]);
        assert!(sent[1].contains("<before>\n"), "{}", sent[1]);
        assert!(!sent[1].contains("<after>\n"), "{}", sent[1]);
        // Outer whitespace is restored locally, not sent to the model.
        assert!(sent.iter().all(|message| !message.contains("\r\n\r\n")));

        let progress: Vec<(u32, u32)> = events
            .iter()
            .filter(|event| event.kind == LlmEventKind::Progress)
            .map(|event| (event.chunk_index.unwrap(), event.chunk_total.unwrap()))
            .collect();
        assert_eq!(progress, vec![(1, 2), (2, 2)]);
        let chunk_dones: Vec<u32> = events
            .iter()
            .filter(|event| event.kind == LlmEventKind::ChunkDone)
            .map(|event| event.chunk_index.unwrap())
            .collect();
        assert_eq!(chunk_dones, vec![1, 2]);
        let snapshots: Vec<&str> = events
            .iter()
            .filter_map(|event| event.text.as_deref())
            .collect();
        assert!(
            snapshots
                .iter()
                .any(|snapshot| snapshot.starts_with("\n  ")),
            "{snapshots:?}"
        );
        assert!(
            events
                .iter()
                .filter(|event| event.kind == LlmEventKind::Snapshot)
                .all(|event| event.run_id == run_id
                    && event.chunk_index.is_some()
                    && event.chunk_total == Some(2)),
            "{events:?}"
        );
    }

    #[test]
    fn chunk_cache_reuses_unaffected_chunks_and_partial_cancel_keeps_completed_chunks() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let p1 = format!("first {}", vec!["alpha"; 399].join(" "));
        let p2 = format!("second {}", vec!["beta"; 399].join(" "));
        let p3 = format!("third {} teh", vec!["gamma"; 398].join(" "));
        let text_v1 = format!("{p1}\n\n{p2}\n\n{p3}");
        let p3_edited = format!("third {} teh edited", vec!["gamma"; 397].join(" "));
        let text_v2 = format!("{p1}\n\n{p2}\n\n{p3_edited}");

        let server = MockServer::start(|request| {
            let body = request.json();
            let user = body["messages"][1]["content"].as_str().unwrap();
            let inner = extract_text_block(user);
            let corrected = inner.replace("teh", "the");
            MockResponse::Sse {
                chunks: vec![sse_delta(&corrected), sse_done()],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let settings = Settings::default();
        let cache = ChunkCache::default();

        // First run: all 3 chunks hit the server.
        let out1 = tauri::async_runtime::block_on(proofread_chunks(
            &provider,
            "model",
            &text_v1,
            &[],
            &settings,
            Duration::from_secs(2),
            &CancellationToken::new(),
            1,
            Some(&cache),
            &mut |_| {},
        ))
        .unwrap();
        assert_eq!(out1.corrected, text_v1.replace("teh", "the"));
        assert_eq!(server.requests().len(), 3);

        // Second run after editing the end of paragraph 3: chunk 1 and chunk 2
        // both hit the cache (chunk 2's capped <after> context only sees the
        // unchanged start of paragraph 3), so only chunk 3 runs (3 + 1 = 4).
        let out2 = tauri::async_runtime::block_on(proofread_chunks(
            &provider,
            "model",
            &text_v2,
            &[],
            &settings,
            Duration::from_secs(2),
            &CancellationToken::new(),
            2,
            Some(&cache),
            &mut |_| {},
        ))
        .unwrap();
        assert_eq!(out2.corrected, text_v2.replace("teh", "the"));
        assert_eq!(server.requests().len(), 4);

        // Partial cancel after chunk 1 completes retains chunk 1's fix and keeps
        // remaining chunks verbatim.
        let cancel = CancellationToken::new();
        let slow_server = MockServer::start(|request| {
            let body = request.json();
            let user = body["messages"][1]["content"].as_str().unwrap();
            let inner = extract_text_block(user);
            if inner.starts_with("first ") {
                MockResponse::Sse {
                    chunks: vec![sse_delta(&inner.replace("first", "FIRST")), sse_done()],
                    delay_ms: 0,
                }
            } else {
                MockResponse::Sse {
                    chunks: vec![sse_delta("slow "), sse_delta("chunk"), sse_done()],
                    delay_ms: 400,
                }
            }
        });
        let slow_provider = Provider {
            id: "slow".to_owned(),
            base_url: slow_server.url(),
            bearer_token: None,
        };
        let cancel_clone = cancel.clone();
        let result = tauri::async_runtime::block_on(proofread_chunks(
            &slow_provider,
            "model",
            &text_v1,
            &[],
            &settings,
            Duration::from_secs(5),
            &cancel,
            3,
            None,
            &mut |event| {
                if event.kind == LlmEventKind::ChunkDone && event.chunk_index == Some(1) {
                    cancel_clone.cancel();
                }
            },
        ));
        match result {
            Err(ProofreadFailure::CancelledPartial(outcome)) => {
                assert!(outcome.corrected.starts_with("FIRST "), "{}", outcome.corrected);
                assert!(outcome.corrected.contains(&p2));
                assert!(outcome.corrected.contains(&p3));
                assert!(
                    outcome
                        .warning
                        .as_deref()
                        .is_some_and(|w| w.contains("Stopped after chunk 1 of 3")),
                    "{:?}",
                    outcome.warning
                );
            }
            other => panic!("expected CancelledPartial, got {other:?}"),
        }
    }

    #[test]
    fn first_word_non_word_fixture_is_grounded_and_fixed_from_context() {
        use crate::lint::Category;
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        const INPUT: &str = "tiths is a typo-ridden sentcince with many errors. Also, did you know tht i have a laptop with a ryzen ai 9 hx 370 chip. it's decently cpool, and thats how this rproofreading software is working!!!!!! Wowee, what'a thing.";
        const CORRECTED: &str = "This is a typo-ridden sentence with many errors. Also, did you know that I have a laptop with a Ryzen AI 9 HX 370 chip? It's decently cool, and that's how this proofreading software is working!!!!!! Wowee, what a thing.";

        let mut settings = Settings::default();
        settings.enable_vale = false;
        settings.ground_with_linters = true;
        let diagnostics = crate::lint::harper::lint(INPUT);
        let first = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.start == 0 && diagnostic.end == 5)
            .expect("expected a diagnostic on the first word");
        assert_eq!(first.category, Category::Spelling);
        assert!(first.suggestions.is_empty());
        assert!(first.message.contains("not a recognised word"));

        // Stage B: grounding reports the spelling error and never suggests
        // capitalising the non-word.
        let system_prompt = prompts::build_system_prompt(
            &settings.context,
            settings.ground_with_linters,
            INPUT,
            &diagnostics,
        );
        assert!(!system_prompt.contains("→ Tiths"), "{system_prompt}");
        assert!(
            system_prompt.contains("- [Spelling] “tiths”\n"),
            "{system_prompt}"
        );
        assert!(!system_prompt.contains("tithes"), "{system_prompt}");

        let server = MockServer::start(|request| {
            let body = request.json();
            let sent_prompt = body["messages"][0]["content"].as_str().unwrap();
            assert!(!sent_prompt.contains("→ Tiths"));
            assert!(!sent_prompt.contains("tithes"));
            assert!(!sent_prompt.contains("[Capitalisation]"));
            assert!(sent_prompt.contains("- [Spelling] “tiths”"));
            MockResponse::Sse {
                chunks: vec![sse_delta(CORRECTED), sse_done()],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let mut events = Vec::new();
        let outcome = tauri::async_runtime::block_on(proofread_chunks(
            &provider,
            "model",
            INPUT,
            &diagnostics,
            &settings,
            Duration::from_secs(2),
            &CancellationToken::new(),
            1,
            None,
            &mut |event| events.push(event),
        ))
        .unwrap();
        assert_eq!(outcome.corrected, CORRECTED);
        assert_eq!(server.requests().len(), 1);

        // Stage C: the hunk is a Medium Spelling fix, and accept/reject
        // roundtrips byte-for-byte.
        let result = diff::diff_corrections(INPUT, &outcome.corrected, &diagnostics);
        let first_hunk = result
            .corrections
            .iter()
            .find(|correction| correction.orig == "tiths")
            .expect("expected a hunk for 'tiths'");
        assert_eq!(first_hunk.replacement, "This");
        assert_eq!(first_hunk.category, Category::Spelling);
        assert_eq!(first_hunk.severity, diff::CorrectionSeverity::Medium);

        let accepted = diff::resolve_output(
            INPUT,
            &result.corrections,
            &vec![diff::CorrectionState::Accepted; result.corrections.len()],
        );
        assert_eq!(accepted, CORRECTED);
        let rejected = diff::resolve_output(
            INPUT,
            &result.corrections,
            &vec![diff::CorrectionState::Rejected; result.corrections.len()],
        );
        assert_eq!(rejected.as_bytes(), INPUT.as_bytes());
    }

    #[test]
    fn verification_flags_new_spelling_from_the_corrected_text() {
        let mut settings = Settings::default();
        settings.enable_vale = false;

        let original = "The colour is nice.";
        let corrected = "The color is nice.";
        let original_diagnostics = crate::lint::harper::lint(original);
        let mut diff_result =
            diff::diff_corrections(original, corrected, &original_diagnostics);
        tauri::async_runtime::block_on(verify_corrected_text(
            &settings,
            original,
            corrected,
            &original_diagnostics,
            &mut diff_result,
        ));
        assert_eq!(diff_result.corrections.len(), 1);
        assert_eq!(diff_result.corrections[0].orig, "colour");
        assert_eq!(diff_result.corrections[0].replacement, "color");
        assert_eq!(diff_result.corrections[0].warnings.len(), 1, "{diff_result:?}");
        assert!(
            diff_result.corrections[0].warnings[0].contains("color"),
            "{:?}",
            diff_result.corrections[0].warnings
        );
    }

    #[test]
    fn truncated_chunk_aborts_the_run_without_partial_output() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done, sse_finish};

        let server = MockServer::start(|request| {
            let body = request.json();
            let user = body["messages"][1]["content"].as_str().unwrap();
            let inner = extract_text_block(user);
            if inner.contains("firstchunk") {
                MockResponse::Sse {
                    chunks: vec![sse_delta(inner), sse_done()],
                    delay_ms: 0,
                }
            } else {
                MockResponse::Sse {
                    chunks: vec![
                        sse_delta("Partial second"),
                        sse_finish("length"),
                        sse_done(),
                    ],
                    delay_ms: 0,
                }
            }
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let first = format!("firstchunk {}", "word ".repeat(399));
        let second = format!("secondchunk {}", "word ".repeat(399));
        let text = format!("{first}\n\n{second}");
        let settings = Settings::default();
        let cancel = CancellationToken::new();
        let mut events = Vec::new();
        let error = tauri::async_runtime::block_on(proofread_chunks(
            &provider,
            "model",
            &text,
            &[],
            &settings,
            Duration::from_secs(2),
            &cancel,
            1,
            None,
            &mut |event| events.push(event),
        ))
        .unwrap_err();

        match error {
            ProofreadFailure::Error(message) => {
                assert!(message.contains("Chunk 2 of 2"), "{message}");
                assert!(message.contains("finish_reason: length"), "{message}");
            }
            other => panic!("expected a truncation error, got {other:?}"),
        }
        assert_eq!(server.requests().len(), 2);
        assert!(
            events
                .iter()
                .filter(|event| event.kind == LlmEventKind::Progress)
                .any(|event| event.chunk_index == Some(2))
        );
        // The partial second chunk never became a retry/result event.
        assert!(
            events
                .iter()
                .all(|event| event.kind != LlmEventKind::Retry && event.kind != LlmEventKind::Done)
        );
    }

    #[test]
    fn stopping_cancels_the_whole_chunked_run() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|_| MockResponse::Sse {
            chunks: vec![sse_delta("first fixed"), sse_delta(" rest"), sse_done()],
            delay_ms: 400,
        });
        let url = server.url();
        let text = long_test_text();
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let (tx, rx) = std::sync::mpsc::channel();

        let task = tauri::async_runtime::spawn(async move {
            let provider = Provider {
                id: "test".to_owned(),
                base_url: url,
                bearer_token: None,
            };
            let settings = Settings::default();
            let mut emit = |event| {
                let _ = tx.send(event);
            };
            proofread_chunks(
                &provider,
                "model",
                &text,
                &[],
                &settings,
                Duration::from_secs(5),
                &task_cancel,
                1,
                None,
                &mut emit,
            )
            .await
        });

        let event = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("a chunk snapshot should arrive");
        let mut saw_snapshot = event.kind == LlmEventKind::Snapshot;
        let mut event = event;
        while !saw_snapshot {
            if event.kind == LlmEventKind::Progress && event.chunk_index == Some(2) {
                panic!("second chunk started before cancellation");
            }
            event = rx
                .recv_timeout(Duration::from_secs(3))
                .expect("snapshot event");
            if event.kind == LlmEventKind::Snapshot {
                saw_snapshot = true;
            }
        }
        cancel.cancel();
        let result = tauri::async_runtime::block_on(task).unwrap();
        assert!(
            matches!(result, Err(ProofreadFailure::Cancelled)),
            "{result:?}"
        );
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn diagnostics_are_localized_and_filtered_per_chunk() {
        let source = "This is teh best. Another error here.";
        let mut settings = Settings::default();
        settings.enable_vale = false;
        let full = crate::lint::lint_text(
            &crate::test_temp_dir("chunk-localize"),
            source,
            &settings,
        )
        .diagnostics;
        assert!(!full.is_empty());
        let typo = full
            .iter()
            .find(|diagnostic| diagnostic.start <= 8 && diagnostic.end >= 11)
            .expect("teh diagnostic");
        let localized = localize_diagnostics(&full, 8, source.len());
        let local_typo = localized.iter().find(|diagnostic| {
            diagnostic.start == typo.start - 8 && diagnostic.end == typo.end - 8
        });
        assert!(local_typo.is_some(), "{localized:?}");
        assert!(localize_diagnostics(&full, 0, 8).is_empty());
    }

    #[test]
    fn readability_analysis_calls_model_at_temperature_zero_and_parses_json() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|request| {
            assert_eq!(request.path, "/v1/chat/completions");
            let body = request.json();
            assert_eq!(body["temperature"], 0.0);
            assert_eq!(
                body["response_format"]["json_schema"]["name"],
                "readability"
            );
            assert_eq!(
                body["messages"][1]["content"],
                "<text>\nPlain text.\n</text>"
            );
            MockResponse::Sse {
                chunks: vec![
                    sse_delta(r#"{"level":"elementary","score":22}"#),
                    sse_done(),
                ],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let settings = Settings::default();
        let result = tauri::async_runtime::block_on(run_readability_analysis_inner(
            &provider,
            "model",
            "Plain text.",
            &settings,
            &CancellationToken::new(),
        ))
        .unwrap();
        assert_eq!(
            result,
            ReadabilityAssessment {
                level: "elementary".to_owned(),
                score: 22,
            }
        );
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn repetition_analysis_sends_all_review_items_and_applies_verdicts() {
        use crate::analysis::repetition::RepetitionVerdict;
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|request| {
            assert_eq!(request.path, "/v1/chat/completions");
            let body = request.json();
            assert_eq!(body["temperature"], 0.0);
            assert_eq!(
                body["response_format"]["json_schema"]["name"],
                "repetition_review"
            );
            let user = body["messages"][1]["content"].as_str().unwrap();
            let parsed: serde_json::Value = serde_json::from_str(user).unwrap();
            let items = parsed["items"].as_array().unwrap();
            let ids: std::collections::HashSet<&str> = items
                .iter()
                .map(|item| item["id"].as_str().unwrap())
                .collect();
            assert_eq!(
                ids,
                std::collections::HashSet::from([
                    "word:echo",
                    "word:bright",
                    "word:lantern",
                    "phrase:echo bright lantern",
                ])
            );
            for item in items {
                assert_eq!(item["severity"], "high");
                assert_eq!(item["count"], 8);
                assert_eq!(item["sentences"].as_array().unwrap().len(), 8);
                assert_eq!(
                    item["sentences"][0],
                    "Echo bright lantern one."
                );
            }
            MockResponse::Sse {
                chunks: vec![
                    sse_delta(
                        r#"{"items":[
                            {"id":"word:echo","verdict":"intentional","reason":"Builds a refrain."},
                            {"id":"word:bright","verdict":"distracting","reason":"Could be varied."},
                            {"id":"word:lantern","verdict":"intentional","reason":"Key image."},
                            {"id":"phrase:echo bright lantern","verdict":"distracting","reason":"Repeated too often."}
                        ]}"#,
                    ),
                    sse_done(),
                ],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let settings = Settings::default();
        let text = "Echo bright lantern one. Echo bright lantern two. \
                    Echo bright lantern three. Echo bright lantern four. \
                    Echo bright lantern five. Echo bright lantern six. \
                    Echo bright lantern seven. Echo bright lantern eight.";
        let result = tauri::async_runtime::block_on(run_repetition_analysis_inner(
            &provider,
            "model",
            text,
            &settings,
            &CancellationToken::new(),
        ))
        .unwrap();
        assert_eq!(server.requests().len(), 1);

        let word = |term: &str| {
            result
                .words
                .iter()
                .find(|item| item.word == term)
                .expect("word item")
        };
        let echo = word("echo");
        assert_eq!(
            echo.severity,
            crate::analysis::repetition::RepetitionSeverity::Medium
        );
        assert_eq!(echo.verdict, Some(RepetitionVerdict::Intentional));
        assert_eq!(echo.reason.as_deref(), Some("Builds a refrain."));

        let bright = word("bright");
        assert_eq!(
            bright.severity,
            crate::analysis::repetition::RepetitionSeverity::High
        );
        assert_eq!(bright.verdict, Some(RepetitionVerdict::Distracting));
        assert_eq!(bright.reason.as_deref(), Some("Could be varied."));

        let lantern = word("lantern");
        assert_eq!(
            lantern.severity,
            crate::analysis::repetition::RepetitionSeverity::Medium
        );
        assert_eq!(lantern.verdict, Some(RepetitionVerdict::Intentional));

        let phrase = result
            .phrases
            .iter()
            .find(|item| item.phrase == "echo bright lantern")
            .expect("phrase item");
        assert_eq!(
            phrase.severity,
            crate::analysis::repetition::RepetitionSeverity::High
        );
        assert_eq!(phrase.verdict, Some(RepetitionVerdict::Distracting));
        assert_eq!(phrase.reason.as_deref(), Some("Repeated too often."));
    }

    #[test]
    fn repetition_analysis_skips_the_model_when_nothing_is_medium_or_high() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|_| MockResponse::Sse {
            chunks: vec![sse_delta("{}"), sse_done()],
            delay_ms: 0,
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let settings = Settings::default();
        let result = tauri::async_runtime::block_on(run_repetition_analysis_inner(
            &provider,
            "model",
            "A single quiet sentence.",
            &settings,
            &CancellationToken::new(),
        ))
        .unwrap();
        assert!(result.words.is_empty());
        assert!(result.phrases.is_empty());
        assert_eq!(server.requests().len(), 0);
    }

    #[test]
    fn repetition_analysis_errors_on_malformed_or_missing_verdicts() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|_| MockResponse::Sse {
            chunks: vec![
                sse_delta(r#"{"items":[{"id":"word:echo","verdict":"intentional"}]}"#),
                sse_done(),
            ],
            delay_ms: 0,
        });
        let provider = Provider {
            id: "test".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let settings = Settings::default();
        let text = "Echo one. Echo two. Echo three. Echo four. Echo five. Echo six.";
        let error = tauri::async_runtime::block_on(run_repetition_analysis_inner(
            &provider,
            "model",
            text,
            &settings,
            &CancellationToken::new(),
        ))
        .unwrap_err();
        assert!(error.contains("Couldn't read the repetition review"), "{error}");
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn test_decision_model_uses_unsaved_values_and_reports_returned_model_and_time() {
        use crate::llm::mock_server::{MockResponse, MockServer};
        use crate::llm::prompts::{PROBE_INSTRUCTIONS, PROBE_QUESTION_ID, PROBE_STATE};

        let server = MockServer::start(|request| match request.path.as_str() {
            "/v1/models" => MockResponse::json(200, r#"{"data":[{"id":"chat-only"}]}"#),
            "/v1/systemone" => {
                let body = request.json();
                assert_eq!(body["model"], "typed-decision-model");
                assert_eq!(body["state"], PROBE_STATE);
                assert_eq!(
                    body["questions"],
                    serde_json::json!({
                        PROBE_QUESTION_ID: { "type": "noul", "instructions": PROBE_INSTRUCTIONS }
                    })
                );
                MockResponse::json(
                    200,
                    r#"{
                        "model":"served-alias",
                        "answers":{"check":{"type":"noul","noul":0.94,"confidence":0.7}},
                        "usage":{"input_tokens":11,"output_tokens":0},
                        "extra":"ignored"
                    }"#,
                )
            }
            other => panic!("unexpected path {other}"),
        });
        let provider = Provider {
            id: "unsaved".to_owned(),
            base_url: server.url(),
            bearer_token: Some("token".to_owned()),
        };
        let models = tauri::async_runtime::block_on(list_models(provider.clone(), 2)).unwrap();
        assert_eq!(models, vec!["chat-only".to_owned()]);

        let result = tauri::async_runtime::block_on(test_decision_model(
            provider,
            "typed-decision-model".to_owned(),
            2,
        ))
        .unwrap();
        assert!(result.ok, "{result:?}");
        assert_eq!(result.model.as_deref(), Some("served-alias"));
        assert!(result.elapsed_ms.is_some());
        assert_eq!(
            server.requests()[1].header("authorization"),
            Some("Bearer token")
        );
    }

    #[test]
    fn optional_decision_update_reports_checked_count_and_failure_explanation() {
        use crate::llm::mock_server::{MockResponse, MockServer};

        let original = "It is very good.";
        let corrected = "It is good.";
        let diff_result = diff::diff_corrections(original, corrected, &[]);
        let server = MockServer::start(|_| {
            MockResponse::json(
                200,
                r#"{"answers":{"sent-1":{"type":"noul","noul":0.85,"confidence":0.8}},"usage":{"input_tokens":9,"output_tokens":0}}"#,
            )
        });
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let outcome = tauri::async_runtime::block_on(optional_decision_update(
            &provider,
            "typed-model",
            original,
            &diff_result,
            &[],
            &[],
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ))
        .unwrap();
        assert_eq!(outcome.checked, 1);
        assert!(outcome.updated.corrections[0].optional);

        let server = MockServer::start(|_| MockResponse::json(404, r#"{"detail":"Not Found"}"#));
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let failure = tauri::async_runtime::block_on(optional_decision_update(
            &provider,
            "typed-model",
            original,
            &diff_result,
            &[],
            &[],
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ))
        .unwrap_err();
        assert_eq!(
            failure.explanation,
            crate::llm::decision::DecisionFailure::NoEndpoint.explanation()
        );
        assert!(failure.message.contains("HTTP 404"), "{}", failure.message);
    }

    #[test]
    fn fast_depth_skips_pass2_and_thorough_upgrade_reuses_pass1_cache() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|request| {
            let body = request.json();
            let user = body["messages"][1]["content"].as_str().unwrap();
            let reply = if user.contains("<original>") {
                // Pass 2 targeted auditor call.
                "You expect skill or invested time, humour, an escape."
            } else {
                // Pass 1 rewrite that accidentally drops "or invested time".
                "First the line.\n\nYou expect skill, humour, or an escape."
            };
            MockResponse::Sse {
                chunks: vec![sse_delta(reply), sse_done()],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "mock".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let original = "First teh line.\n\nYou expect skill or invested time, humor, an escape.";
        let cache = ChunkCache::default();

        // 1. Fast mode: runs Pass 1 only (1 LLM call), skips Pass 2, caches chunk.
        let mut fast_settings = Settings::default();
        fast_settings.depth = ProofreadDepth::Fast;
        fast_settings.enable_vale = false;
        let fast_res = tauri::async_runtime::block_on(proofread_text_with_cache(
            &provider,
            "gemma",
            &fast_settings,
            original,
            1,
            &CancellationToken::new(),
            Some(&cache),
            &mut |_| {},
        ))
        .unwrap();
        assert_eq!(server.requests().len(), 1);
        assert!(!fast_res.pass2_changed);
        assert!(fast_res.corrected.contains("skill, humour, or an escape."));

        // 2. Thorough upgrade on unchanged text: reuses Pass 1 chunk cache
        // (0 Pass 1 LLM calls!) and runs Pass 2 on the flagged sentence (1 Pass 2 LLM call).
        let mut thorough_settings = fast_settings.clone();
        thorough_settings.depth = ProofreadDepth::Thorough;
        let mut events = Vec::new();
        let thorough_res = tauri::async_runtime::block_on(proofread_text_with_cache(
            &provider,
            "gemma",
            &thorough_settings,
            original,
            2,
            &CancellationToken::new(),
            Some(&cache),
            &mut |event| events.push(event),
        ))
        .unwrap();
        // Total requests: 1 from Fast Pass 1 + 1 from Thorough Pass 2 (Pass 1 was a cache hit!).
        assert_eq!(server.requests().len(), 2);
        assert!(thorough_res.pass2_changed);
        assert_eq!(
            thorough_res.corrected,
            "First the line.\n\nYou expect skill or invested time, humour, an escape."
        );
        let phases: Vec<&str> = events
            .iter()
            .filter_map(|e| e.phase.as_deref())
            .collect();
        assert!(phases.contains(&"Pass 1 of 2"), "{phases:?}");
        assert!(phases.contains(&"Checking draft"), "{phases:?}");
        assert!(phases.contains(&"Pass 2 of 2"), "{phases:?}");
    }

    #[test]
    fn cancelling_during_pass2_retains_completed_pass1_diff() {
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let server = MockServer::start(|request| {
            let body = request.json();
            let user = body["messages"][1]["content"].as_str().unwrap();
            if user.contains("<original>") {
                // Slow Pass 2 so cancellation interrupts it.
                MockResponse::Sse {
                    chunks: vec![
                        sse_delta("You expect skill or invested time"),
                        sse_delta(", humour, an escape."),
                        sse_done(),
                    ],
                    delay_ms: 400,
                }
            } else {
                MockResponse::Sse {
                    chunks: vec![
                        sse_delta("You expect skill, humour, or an escape."),
                        sse_done(),
                    ],
                    delay_ms: 0,
                }
            }
        });
        let provider = Provider {
            id: "mock".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let mut settings = Settings::default();
        settings.depth = ProofreadDepth::Thorough;
        settings.enable_vale = false;
        let original = "You expect skill or invested time, humor, an escape.";
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();

        let result = tauri::async_runtime::block_on(proofread_text_with_cache(
            &provider,
            "gemma",
            &settings,
            original,
            3,
            &cancel,
            None,
            &mut |event| {
                if event.phase.as_deref() == Some("Pass 2 of 2") {
                    cancel_clone.cancel();
                }
            },
        ))
        .unwrap();

        assert!(!result.pass2_changed);
        assert_eq!(result.corrected, "You expect skill, humour, or an escape.");
        assert!(
            result
                .warning
                .as_deref()
                .is_some_and(|w| w.contains("Stopped during Pass 2")),
            "{:?}",
            result.warning
        );
    }

    #[test]
    fn concurrent_chunks_preserve_order_whitespace_cache_and_run_in_parallel() {
        use std::sync::atomic::AtomicUsize;
        use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

        let p1 = format!("first {} teh", vec!["alpha"; 398].join(" "));
        let p2 = format!("second {} teh", vec!["beta"; 398].join(" "));
        let p3 = format!("third {} teh", vec!["gamma"; 398].join(" "));
        let text = format!("\n  {p1}\r\n\r\n  {p2}\n\n\n{p3}\n");

        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let in_flight_srv = Arc::clone(&in_flight);
        let max_in_flight_srv = Arc::clone(&max_in_flight);

        let server = MockServer::start_concurrent(move |request| {
            let active = in_flight_srv.fetch_add(1, Ordering::SeqCst) + 1;
            max_in_flight_srv.fetch_max(active, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(80));
            in_flight_srv.fetch_sub(1, Ordering::SeqCst);
            let body = request.json();
            let user = body["messages"][1]["content"].as_str().unwrap();
            let inner = extract_text_block(user);
            let corrected = inner.replace("teh", "the");
            MockResponse::Sse {
                chunks: vec![sse_delta(&corrected), sse_done()],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "multi".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let mut settings = Settings::default();
        settings.chunk_concurrency = 3;
        let cache = ChunkCache::default();
        let mut events = Vec::new();
        let outcome = tauri::async_runtime::block_on(proofread_chunks(
            &provider,
            "model",
            &text,
            &[],
            &settings,
            Duration::from_secs(5),
            &CancellationToken::new(),
            10,
            Some(&cache),
            &mut |event| events.push(event),
        ))
        .unwrap();

        assert_eq!(outcome.corrected, text.replace("teh", "the"));
        assert!(outcome.corrected.starts_with("\n  "));
        assert!(outcome.corrected.contains("\r\n\r\n  "));
        assert!(outcome.corrected.contains("\n\n\n"));
        assert!(outcome.corrected.ends_with('\n'));
        assert_eq!(server.requests().len(), 3);
        assert!(
            max_in_flight.load(Ordering::SeqCst) >= 2,
            "expected concurrent chunk requests, max_in_flight={}",
            max_in_flight.load(Ordering::SeqCst)
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == LlmEventKind::ChunkDone)
                .count(),
            3
        );

        // Second run with the same text hits the ChunkCache for all 3 chunks
        // (0 new server requests).
        let outcome2 = tauri::async_runtime::block_on(proofread_chunks(
            &provider,
            "model",
            &text,
            &[],
            &settings,
            Duration::from_secs(5),
            &CancellationToken::new(),
            11,
            Some(&cache),
            &mut |_| {},
        ))
        .unwrap();
        assert_eq!(outcome2.corrected, outcome.corrected);
        assert_eq!(server.requests().len(), 3);
    }
}
