use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use ts_rs::TS;

use crate::analysis::LocalAnalysis;
use crate::diff::{self, Correction, DiffResult};
use crate::lint::LintResult;
use crate::llm::client::{self, CancellationToken, StreamOutcome};
use crate::llm::json::{self, ExplanationResult, ReadabilityAssessment, StyleAnalysis};
use crate::llm::prompts;
use crate::llm::stream::retry_reason;
use crate::presets::{self, Preset, PresetSummary};
use crate::settings::{self, Mode, Provider, Settings};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct AppConfig {
    pub settings: Settings,
    pub preset: Preset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum LlmEventKind {
    Started,
    Snapshot,
    Retry,
    Done,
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
    pub provider: Option<String>,
    pub model: Option<String>,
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
            provider: None,
            model: None,
            first_token_ms: None,
            total_ms: None,
            warning: None,
            diff: None,
        }
    }

    fn started(run_id: u32, provider: &str, model: &str) -> Self {
        Self {
            provider: Some(provider.to_owned()),
            model: Some(model.to_owned()),
            ..Self::new(run_id, LlmEventKind::Started)
        }
    }

    fn snapshot(run_id: u32, text: &str) -> Self {
        Self {
            text: Some(text.to_owned()),
            ..Self::new(run_id, LlmEventKind::Snapshot)
        }
    }

    fn retry(run_id: u32, reason: &str) -> Self {
        Self {
            message: Some(reason.to_owned()),
            ..Self::new(run_id, LlmEventKind::Retry)
        }
    }

    fn done(
        run_id: u32,
        outcome: &StreamOutcome,
        text: String,
        warning: Option<String>,
        diff: DiffResult,
    ) -> Self {
        Self {
            text: Some(text),
            first_token_ms: Some(outcome.first_token_ms),
            total_ms: Some(outcome.total_ms),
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
}

struct ActiveAnalysis {
    id: u64,
    cancel: CancellationToken,
}

/// Tracks the independent in-flight Style, explanation and readability passes
/// so a new request, a text change or a new proofread can cancel them.
#[derive(Default)]
pub struct AnalysisRuns {
    next_id: AtomicU64,
    style: Mutex<Option<ActiveAnalysis>>,
    explanation: Mutex<Option<ActiveAnalysis>>,
    readability: Mutex<Option<ActiveAnalysis>>,
}

impl AnalysisRuns {
    fn slot(&self, kind: AnalysisKind) -> &Mutex<Option<ActiveAnalysis>> {
        match kind {
            AnalysisKind::Style => &self.style,
            AnalysisKind::Explanation => &self.explanation,
            AnalysisKind::Readability => &self.readability,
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
    }
}

fn mode_target(settings: &Settings, mode: Mode) -> Result<(Provider, String), String> {
    let mode_config = match mode {
        Mode::Basic => {
            return Err(
                "Basic mode only uses the linters; switch to Standard or Best for the LLM."
                    .to_owned(),
            );
        }
        Mode::Standard => &settings.modes.standard,
        Mode::Best => &settings.modes.best,
    };
    let provider = Provider::find(&settings.providers, &mode_config.provider)
        .cloned()
        .ok_or_else(|| {
            format!(
                "Provider “{}” isn't configured. Open settings to add it.",
                mode_config.provider
            )
        })?;
    let model = mode_config.model.trim().to_owned();
    if model.is_empty() {
        return Err(
            "No model is selected for this mode. Open settings and choose a model.".to_owned(),
        );
    }
    Ok((provider, model))
}

#[tauri::command]
pub fn load_config() -> Result<AppConfig, String> {
    let config_dir = settings::config_dir()?;
    let settings = settings::load_settings(&config_dir)?;
    let preset = presets::load_preset(&config_dir, &settings.active_preset)?;
    if let Err(error) = crate::lint::vale::ensure_default_files(&config_dir) {
        eprintln!("[vale] {error}");
    }
    Ok(AppConfig { settings, preset })
}

#[tauri::command]
pub async fn lint(text: String, preset: Preset, settings: Settings) -> Result<LintResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let config_dir = settings::config_dir()?;
        Ok(crate::lint::lint_text(
            &config_dir,
            &text,
            &preset,
            settings.vale_path.as_deref(),
        ))
    })
    .await
    .map_err(|error| format!("lint task failed: {error}"))?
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

#[tauri::command]
pub fn load_preset(slug: String) -> Result<Preset, String> {
    let config_dir = settings::config_dir()?;
    presets::load_preset(&config_dir, &slug)
}

#[tauri::command]
pub fn save_preset(slug: String, preset: Preset) -> Result<(), String> {
    let config_dir = settings::config_dir()?;
    presets::save_preset(&config_dir, &slug, &preset)
}

#[tauri::command]
pub fn list_presets() -> Result<Vec<PresetSummary>, String> {
    let config_dir = settings::config_dir()?;
    presets::list_presets(&config_dir)
}

/// Save the current preset under a new name/slug and make it active.
#[tauri::command]
pub fn save_preset_as(name: String, preset: Preset) -> Result<String, String> {
    let config_dir = settings::config_dir()?;
    let slug = presets::create_preset(&config_dir, &name, &preset)?;
    let mut settings = settings::load_settings(&config_dir)?;
    settings.active_preset = slug.clone();
    settings::save_settings(&config_dir, &settings)?;
    Ok(slug)
}

/// Rename a preset to a new display name (and derived slug), saving `preset`
/// under the new slug. Updates `settings.activePreset` when it was active.
#[tauri::command]
pub fn rename_preset(
    old_slug: String,
    new_name: String,
    mut preset: Preset,
) -> Result<String, String> {
    let config_dir = settings::config_dir()?;
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("Preset name cannot be empty.".to_owned());
    }
    let new_slug = presets::slugify(trimmed);
    preset.name = trimmed.to_owned();
    presets::rename_preset(&config_dir, &old_slug, &new_slug, &preset)?;
    let mut settings = settings::load_settings(&config_dir)?;
    if settings.active_preset == old_slug {
        settings.active_preset = new_slug.clone();
        settings::save_settings(&config_dir, &settings)?;
    }
    Ok(new_slug)
}

/// Delete a preset. When the active preset is deleted, switch to the default
/// preset if present, otherwise the first remaining one, and return its slug.
#[tauri::command]
pub fn delete_preset(slug: String) -> Result<Option<String>, String> {
    let config_dir = settings::config_dir()?;
    let mut settings = settings::load_settings(&config_dir)?;
    presets::delete_preset(&config_dir, &slug)?;
    if settings.active_preset != slug {
        return Ok(None);
    }
    let remaining = presets::list_presets(&config_dir)?;
    let next = remaining
        .iter()
        .find(|preset| preset.slug == presets::DEFAULT_PRESET_SLUG)
        .or_else(|| remaining.first())
        .map(|preset| preset.slug.clone())
        .ok_or_else(|| "Keep at least one preset.".to_owned())?;
    settings.active_preset = next.clone();
    settings::save_settings(&config_dir, &settings)?;
    Ok(Some(next))
}

/// Write exported corrected text to a path chosen in the native save dialog.
#[tauri::command]
pub fn write_export_file(path: String, contents: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("Choose a file name.".to_owned());
    }
    std::fs::write(&path, contents).map_err(|error| format!("Couldn't write {path}: {error}"))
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

/// Compute all local analysis (repetition, statistics, readability and voice)
/// without any LLM or network call.
#[tauri::command]
pub fn analyze_text(text: String, wpm: Option<u32>) -> LocalAnalysis {
    crate::analysis::analyze(&text, wpm)
}

/// Cancel any in-flight Style, explanation or readability LLM request.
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
    preset: Preset,
    settings: Settings,
    mode: Mode,
) -> Result<StyleAnalysis, String> {
    state.cancel_kind(AnalysisKind::Style);
    if text.trim().is_empty() {
        return Err("Add some text to analyse first.".to_owned());
    }
    let (provider, model) = mode_target(&settings, mode)?;
    let cancel = CancellationToken::new();
    let id = state.begin(AnalysisKind::Style, cancel.clone());
    let result =
        run_style_analysis_inner(&provider, &model, &text, &preset, &settings, &cancel).await;
    state.clear(AnalysisKind::Style, id);
    result
}

const ANALYSIS_TEMPERATURE: f64 = 0.2;

async fn run_style_analysis_inner(
    provider: &Provider,
    model: &str,
    text: &str,
    preset: &Preset,
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<StyleAnalysis, String> {
    let voice = crate::analysis::voice::analyze(text);
    let system_prompt = prompts::build_style_system_prompt(preset);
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
/// level and complexity score (0-100) from the LLM at temperature 0. In Basic
/// mode and on failure the UI keeps the local formula and labels it an estimate.
#[tauri::command]
pub async fn run_readability_analysis(
    state: State<'_, AnalysisRuns>,
    text: String,
    settings: Settings,
    mode: Mode,
) -> Result<ReadabilityAssessment, String> {
    state.cancel_kind(AnalysisKind::Readability);
    if text.trim().is_empty() {
        return Err("Add some text to analyse first.".to_owned());
    }
    let (provider, model) = mode_target(&settings, mode)?;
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

/// Run the non-blocking Stage D explanation pass for the given correction
/// hunks. It returns a one-sentence summary and optional per-hunk reasons.
#[tauri::command]
pub async fn run_explanation(
    state: State<'_, AnalysisRuns>,
    corrections: Vec<Correction>,
    preset: Preset,
    settings: Settings,
    mode: Mode,
) -> Result<ExplanationResult, String> {
    state.cancel_kind(AnalysisKind::Explanation);
    if corrections.is_empty() {
        return Err("There are no corrections to explain.".to_owned());
    }
    let (provider, model) = mode_target(&settings, mode)?;
    let cancel = CancellationToken::new();
    let id = state.begin(AnalysisKind::Explanation, cancel.clone());
    let result =
        run_explanation_inner(&provider, &model, &corrections, &preset, &settings, &cancel).await;
    state.clear(AnalysisKind::Explanation, id);
    result
}

async fn run_explanation_inner(
    provider: &Provider,
    model: &str,
    corrections: &[Correction],
    preset: &Preset,
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<ExplanationResult, String> {
    let system_prompt = prompts::build_explanation_system_prompt(preset);
    let user_message = prompts::build_explanation_user_message(corrections);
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
    preset: Preset,
    settings: Settings,
    mode: Mode,
) -> Result<(), String> {
    if mode == Mode::Basic {
        return Err(
            "Basic mode only uses the linters; switch to Standard or Best for the LLM.".to_owned(),
        );
    }
    if text.trim().is_empty() {
        return Err("Add some text to proofread first.".to_owned());
    }

    // Clicking Proofread again replaces the old run even if the new request
    // turns out to be misconfigured. Analysis passes for the previous output
    // are also cancelled when a new proofread starts.
    state.cancel_active();
    app.state::<AnalysisRuns>().cancel_all();

    let (provider, model) = mode_target(&settings, mode)?;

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
            preset,
            settings,
            text,
        )
        .await;
        task_app.state::<LlmRuns>().clear(run_id);
    });

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_proofread(
    app: AppHandle,
    run_id: u32,
    cancel: CancellationToken,
    provider: Provider,
    model: String,
    preset: Preset,
    settings: Settings,
    text: String,
) {
    let emit = |event: LlmEvent| {
        let _ = app.emit("llm:event", event);
    };

    // Stage A always runs: its diagnostics ground the prompt when enabled
    // and categorise Stage C hunks even when prompt grounding is off.
    let diagnostics = {
        let ground_preset = preset.clone();
        let ground_text = text.clone();
        let vale_path = settings.vale_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let config_dir = settings::config_dir().ok()?;
            Some(
                crate::lint::lint_text(
                    &config_dir,
                    &ground_text,
                    &ground_preset,
                    vale_path.as_deref(),
                )
                .diagnostics,
            )
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
    };

    if cancel.is_cancelled() {
        emit(LlmEvent::cancelled(run_id));
        return;
    }

    emit(LlmEvent::started(run_id, &provider.id, &model));

    let user_message = prompts::build_user_message(&text);
    let mut system_prompt = prompts::build_system_prompt(&preset, &text, &diagnostics);
    let temperature = prompts::temperature_for(&preset);
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let mut attempts = 0;

    loop {
        attempts += 1;
        let result = client::stream_chat(
            &provider,
            &model,
            &system_prompt,
            &user_message,
            temperature,
            timeout,
            &cancel,
            |snapshot| emit(LlmEvent::snapshot(run_id, snapshot)),
        )
        .await;

        match result {
            Err(client::LlmError::Cancelled) => {
                emit(LlmEvent::cancelled(run_id));
                return;
            }
            Err(error) => {
                emit(LlmEvent::error(run_id, error.to_string()));
                return;
            }
            Ok(outcome) => {
                if attempts == 1
                    && let Some(reason) =
                        retry_reason(&text, &outcome.cleanup, preset.correction_level)
                {
                    emit(LlmEvent::retry(run_id, &reason));
                    system_prompt =
                        prompts::build_retry_system_prompt(&preset, &text, &diagnostics);
                    continue;
                }
                let warning = if attempts > 1 {
                    retry_reason(&text, &outcome.cleanup, preset.correction_level)
                        .map(|reason| format!("The retried reply still had a problem: {reason}."))
                } else {
                    None
                };
                let corrected = outcome.cleanup.text.clone();
                let diff = diff::diff_corrections(
                    &text,
                    &corrected,
                    &diagnostics,
                    preset.correction_level,
                );
                emit(LlmEvent::done(run_id, &outcome, corrected, warning, diff));
                return;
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
        let style_id = runs.begin(AnalysisKind::Style, style.clone());
        let _explanation_id = runs.begin(AnalysisKind::Explanation, explanation.clone());
        let _readability_id = runs.begin(AnalysisKind::Readability, readability.clone());

        // A new Style request replaces the previous Style token only.
        let new_style = CancellationToken::new();
        let new_style_id = runs.begin(AnalysisKind::Style, new_style.clone());
        assert!(style.is_cancelled());
        assert!(new_style_id > style_id);
        assert!(!explanation.is_cancelled());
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
        runs.cancel_all();
        assert!(current_style.is_cancelled());
        assert!(current_explanation.is_cancelled());
        assert!(current_readability.is_cancelled());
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
    fn mode_target_resolves_configured_mode_and_rejects_basic() {
        let mut settings = Settings::default();
        settings.modes.standard.model = "fast-model".to_owned();
        let (provider, model) = mode_target(&settings, Mode::Standard).unwrap();
        assert_eq!(provider.id, "ollama");
        assert_eq!(model, "fast-model");
        let basic = mode_target(&settings, Mode::Basic).unwrap_err();
        assert!(basic.contains("Basic mode"), "{basic}");
        settings.modes.standard.model.clear();
        let empty = mode_target(&settings, Mode::Standard).unwrap_err();
        assert!(empty.contains("No model"), "{empty}");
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
}
