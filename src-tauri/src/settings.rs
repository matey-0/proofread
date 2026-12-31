use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use ts_rs::TS;

pub const APP_DIR_NAME: &str = "proofread";
pub const SETTINGS_FILE: &str = "settings.json";

/// Default provider id shipped on first run.
pub const DEFAULT_PROVIDER_ID: &str = "ollama";
/// Default LLM base URL shipped on first run.
pub const DEFAULT_BASE_URL: &str = "http://localhost:11434";
/// Default self-hosted LanguageTool server URL shipped on first run.
pub const DEFAULT_LANGUAGETOOL_URL: &str = "http://localhost:8010";
/// Default proofreading instructions sent with every request.
pub const DEFAULT_CONTEXT: &str = "Use Oxford commas";
/// Maximum number of characters the context box accepts.
pub const MAX_CONTEXT_CHARS: usize = 500;
/// Default parallel chunk requests (1 is best for single-slot NPU servers such
/// as FastFlowLM; 2–4 speeds up multi-chunk runs on multi-slot llama.cpp/vLLM).
pub const DEFAULT_CHUNK_CONCURRENCY: u8 = 1;
pub const MIN_CHUNK_CONCURRENCY: u8 = 1;
pub const MAX_CHUNK_CONCURRENCY: u8 = 4;

pub fn clamp_chunk_concurrency(value: u8) -> u8 {
    value.clamp(MIN_CHUNK_CONCURRENCY, MAX_CHUNK_CONCURRENCY)
}

const LEGACY_PRESETS_DIR: &str = "presets";
const LEGACY_DEFAULT_PRESET: &str = "default-uk";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// Pipeline verification depth. Controls only how many verification and
/// second-look passes run on the same fixed UK English light-touch behaviour
/// and configured model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum ProofreadDepth {
    #[default]
    Fast,
    Thorough,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub base_url: String,
    // Optional `Authorization: Bearer` token for endpoints that require one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bearer_token: Option<String>,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            id: DEFAULT_PROVIDER_ID.to_owned(),
            base_url: DEFAULT_BASE_URL.to_owned(),
            bearer_token: None,
        }
    }
}

impl Provider {
    /// Look up a provider by its configured id.
    pub fn find<'a>(providers: &'a [Provider], id: &str) -> Option<&'a Provider> {
        providers.iter().find(|provider| provider.id == id)
    }
}

/// Optional decision-model check for LLM corrections. Off by default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct DecisionModelConfig {
    pub enabled: bool,
    pub provider: String,
    pub model: String,
    /// When enabled and no System One endpoint is configured or available,
    /// optionally run a lightweight JSON meaning-change check on large
    /// sentence rewrites using the proofreading model.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fallback_to_main_model: bool,
    /// Optional Stage 8 disagreement adjudication: when a linter and the
    /// proofreading model disagree on an overlapping span (missed substantive
    /// error or competing replacement), ask the System One decision model to
    /// choose among original, model and linter. Off by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjudicate_disagreements: bool,
    /// Optional Stage 11 voice-history personalisation: retrieve top similar
    /// past accept/reject decisions from `~/.config/proofread/feedback.jsonl`
    /// and pass them as read-only examples into `d3:mini` System One state.
    /// Off by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_voice_history: bool,
}

impl Default for DecisionModelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: DEFAULT_PROVIDER_ID.to_owned(),
            model: String::new(),
            fallback_to_main_model: false,
            adjudicate_disagreements: false,
            use_voice_history: false,
        }
    }
}

/// Optional self-hosted LanguageTool configuration (`en-GB`, local/LAN only).
/// Off by default; never injected into the rewrite prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct LanguageToolConfig {
    pub enabled: bool,
    pub base_url: String,
}

impl Default for LanguageToolConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: DEFAULT_LANGUAGETOOL_URL.to_owned(),
        }
    }
}

/// Per-category toggles for Stage 5 protected-span guards. All five start
/// enabled so direct quotations, numbers/dates/units, URLs/emails, code and
/// proper nouns/diacritics are never silently edited by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ProtectedSpansConfig {
    pub quotes: bool,
    pub numbers: bool,
    pub urls_and_emails: bool,
    pub code: bool,
    pub proper_nouns: bool,
}

impl Default for ProtectedSpansConfig {
    fn default() -> Self {
        Self {
            quotes: true,
            numbers: true,
            urls_and_emails: true,
            code: true,
            proper_nouns: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Settings {
    pub providers: Vec<Provider>,
    pub provider: String,
    pub model: String,
    pub depth: ProofreadDepth,
    pub decision_model: DecisionModelConfig,
    pub languagetool: LanguageToolConfig,
    pub theme: Theme,
    pub vale_path: Option<String>,
    pub request_timeout_sec: u32,
    /// Number of chunks to proofread in parallel (`1..=4`, default `1`).
    pub chunk_concurrency: u8,
    pub context: String,
    pub enable_harper: bool,
    pub enable_vale: bool,
    pub ground_with_linters: bool,
    pub protected_spans: ProtectedSpansConfig,
    /// Optional local accept/reject/undo feedback log (`~/.config/proofread/feedback.jsonl`).
    /// Off by default; stores edited sentence pairs and metadata locally (never full documents).
    pub feedback_log_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            providers: vec![Provider::default()],
            provider: DEFAULT_PROVIDER_ID.to_owned(),
            model: String::new(),
            depth: ProofreadDepth::default(),
            decision_model: DecisionModelConfig::default(),
            languagetool: LanguageToolConfig::default(),
            theme: Theme::System,
            vale_path: None,
            request_timeout_sec: 120,
            chunk_concurrency: DEFAULT_CHUNK_CONCURRENCY,
            context: DEFAULT_CONTEXT.to_owned(),
            enable_harper: true,
            enable_vale: true,
            ground_with_linters: false,
            protected_spans: ProtectedSpansConfig::default(),
            feedback_log_enabled: false,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LegacyModeConfig {
    provider: Option<String>,
    model: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LegacyModes {
    standard: Option<LegacyModeConfig>,
    best: Option<LegacyModeConfig>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SettingsWire {
    providers: Option<Vec<Provider>>,
    provider: Option<String>,
    model: Option<String>,
    depth: Option<ProofreadDepth>,
    decision_model: Option<DecisionModelConfig>,
    languagetool: Option<LanguageToolConfig>,
    theme: Option<Theme>,
    vale_path: Option<String>,
    request_timeout_sec: Option<u32>,
    chunk_concurrency: Option<u8>,
    context: Option<String>,
    enable_harper: Option<bool>,
    enable_vale: Option<bool>,
    ground_with_linters: Option<bool>,
    protected_spans: Option<ProtectedSpansConfig>,
    feedback_log_enabled: Option<bool>,
    modes: Option<LegacyModes>,
}

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = SettingsWire::deserialize(deserializer)?;
        let defaults = Settings::default();
        let legacy_best = wire.modes.as_ref().and_then(|modes| modes.best.as_ref());
        let provider = wire
            .provider
            .or_else(|| legacy_best.and_then(|best| best.provider.clone()))
            .unwrap_or(defaults.provider);
        let model = wire
            .model
            .or_else(|| legacy_best.and_then(|best| best.model.clone()))
            .unwrap_or(defaults.model);
        Ok(Self {
            providers: wire.providers.unwrap_or(defaults.providers),
            provider,
            model,
            depth: wire.depth.unwrap_or(defaults.depth),
            decision_model: wire.decision_model.unwrap_or(defaults.decision_model),
            languagetool: wire.languagetool.unwrap_or(defaults.languagetool),
            theme: wire.theme.unwrap_or(defaults.theme),
            vale_path: wire.vale_path,
            request_timeout_sec: wire
                .request_timeout_sec
                .unwrap_or(defaults.request_timeout_sec),
            chunk_concurrency: clamp_chunk_concurrency(
                wire.chunk_concurrency.unwrap_or(defaults.chunk_concurrency),
            ),
            context: wire.context.unwrap_or(defaults.context),
            enable_harper: wire.enable_harper.unwrap_or(defaults.enable_harper),
            enable_vale: wire.enable_vale.unwrap_or(defaults.enable_vale),
            ground_with_linters: wire
                .ground_with_linters
                .unwrap_or(defaults.ground_with_linters),
            protected_spans: wire.protected_spans.unwrap_or(defaults.protected_spans),
            feedback_log_enabled: wire
                .feedback_log_enabled
                .unwrap_or(defaults.feedback_log_enabled),
        })
    }
}

/// Resolve the config directory from XDG environment values.
pub fn resolve_config_dir(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, String> {
    if let Some(xdg) = xdg_config_home.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(xdg).join(APP_DIR_NAME));
    }
    match home.filter(|value| !value.is_empty()) {
        Some(home) => Ok(PathBuf::from(home).join(".config").join(APP_DIR_NAME)),
        None => Err(
            "could not determine config directory: neither XDG_CONFIG_HOME nor HOME is set"
                .to_owned(),
        ),
    }
}

/// Config root on this machine: `$XDG_CONFIG_HOME/proofread` or
/// `$HOME/.config/proofread`.
pub fn config_dir() -> Result<PathBuf, String> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    resolve_config_dir(xdg.as_deref(), home.as_deref())
}

fn is_legacy_settings(value: &serde_json::Value) -> bool {
    ["modes", "activeMode", "activePreset"]
        .iter()
        .any(|key| value.get(*key).is_some())
}

fn valid_legacy_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// Copy the active preset's context and linter/grounding toggles into settings
/// when migrating an old `settings.json`. Explicit new-format fields win.
fn migrate_active_preset(
    config_dir: &Path,
    value: &serde_json::Value,
    settings: &mut Settings,
) {
    let slug = value
        .get("activePreset")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(LEGACY_DEFAULT_PRESET);
    if !valid_legacy_slug(slug) {
        return;
    }
    let path = config_dir
        .join(LEGACY_PRESETS_DIR)
        .join(format!("{slug}.json"));
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    let Ok(preset) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let absent = |key: &str| value.get(key).is_none();
    if absent("context")
        && let Some(context) = preset.get("context").and_then(serde_json::Value::as_str)
    {
        settings.context = context.to_owned();
    }
    if absent("enableHarper")
        && let Some(enabled) = preset
            .get("enableHarper")
            .and_then(serde_json::Value::as_bool)
    {
        settings.enable_harper = enabled;
    }
    if absent("enableVale")
        && let Some(enabled) = preset
            .get("enableVale")
            .and_then(serde_json::Value::as_bool)
    {
        settings.enable_vale = enabled;
    }
    if absent("groundWithLinters")
        && let Some(grounded) = preset
            .get("groundWithLinters")
            .and_then(serde_json::Value::as_bool)
    {
        settings.ground_with_linters = grounded;
    }
}

/// Load `settings.json` from `config_dir`.
///
/// Missing fields fall back to defaults. Old files that still contain modes or
/// an active preset are migrated: the Best provider/model becomes the single
/// proofreading target and the active preset's context and linter toggles move
/// into settings. A missing file is created with the default settings.
/// Malformed JSON returns an error and is never overwritten.
pub fn load_settings(config_dir: &Path) -> Result<Settings, String> {
    let path = config_dir.join(SETTINGS_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => {
            let value: serde_json::Value = serde_json::from_str(&text)
                .map_err(|error| format!("failed to parse {}: {error}", path.display()))?;
            let legacy = is_legacy_settings(&value);
            let mut settings: Settings = serde_json::from_value(value.clone())
                .map_err(|error| format!("failed to parse {}: {error}", path.display()))?;
            if legacy {
                migrate_active_preset(config_dir, &value, &mut settings);
                save_settings(config_dir, &settings)?;
            }
            Ok(settings)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let settings = Settings::default();
            save_settings(config_dir, &settings)?;
            Ok(settings)
        }
        Err(error) => Err(format!("failed to read {}: {error}", path.display())),
    }
}

pub fn save_settings(config_dir: &Path, settings: &Settings) -> Result<(), String> {
    fs::create_dir_all(config_dir)
        .map_err(|error| format!("failed to create {}: {error}", config_dir.display()))?;
    let path = config_dir.join(SETTINGS_FILE);
    let mut json = serde_json::to_string_pretty(settings)
        .map_err(|error| format!("failed to serialise settings: {error}"))?;
    json.push('\n');
    fs::write(&path, json).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::test_temp_dir;

    #[test]
    fn defaults_match_spec() {
        let value = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "providers": [{ "id": "ollama", "baseUrl": "http://localhost:11434" }],
                "provider": "ollama",
                "model": "",
                "depth": "fast",
                "decisionModel": {
                    "enabled": false,
                    "provider": "ollama",
                    "model": ""
                },
                "languagetool": {
                    "enabled": false,
                    "baseUrl": "http://localhost:8010"
                },
                "theme": "system",
                "valePath": null,
                "requestTimeoutSec": 120,
                "chunkConcurrency": 1,
                "context": "Use Oxford commas",
                "enableHarper": true,
                "enableVale": true,
                "groundWithLinters": false,
                "protectedSpans": {
                    "quotes": true,
                    "numbers": true,
                    "urlsAndEmails": true,
                    "code": true,
                    "properNouns": true
                },
                "feedbackLogEnabled": false
            })
        );
    }

    #[test]
    fn missing_file_is_created_with_defaults() {
        let dir = test_temp_dir("settings-missing");
        let settings = load_settings(&dir).unwrap();
        assert_eq!(settings, Settings::default());

        let written: Settings =
            serde_json::from_str(&fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(written, settings);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let dir = test_temp_dir("settings-partial");
        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{
                "providers": [{ "id": "local", "baseUrl": "http://127.0.0.1:8080" }],
                "provider": "local",
                "model": "qwen",
                "theme": "dark",
                "requestTimeoutSec": 45
            }"#,
        )
        .unwrap();

        let settings = load_settings(&dir).unwrap();
        assert_eq!(
            settings.providers,
            vec![Provider {
                id: "local".to_owned(),
                base_url: "http://127.0.0.1:8080".to_owned(),
                bearer_token: None,
            }]
        );
        assert_eq!(settings.provider, "local");
        assert_eq!(settings.model, "qwen");
        assert_eq!(settings.depth, ProofreadDepth::Fast);
        assert_eq!(settings.decision_model, DecisionModelConfig::default());
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.request_timeout_sec, 45);
        assert_eq!(settings.chunk_concurrency, 1);
        assert_eq!(settings.vale_path, None);
        assert_eq!(settings.context, DEFAULT_CONTEXT);
        assert!(settings.enable_harper);
        assert!(settings.enable_vale);
        assert!(!settings.ground_with_linters);
    }

    #[test]
    fn old_settings_migrate_best_target_and_active_preset_context_and_toggles() {
        let dir = test_temp_dir("settings-legacy");
        fs::create_dir_all(dir.join(LEGACY_PRESETS_DIR)).unwrap();
        fs::write(
            dir.join(LEGACY_PRESETS_DIR).join("custom-work.json"),
            r#"{
                "name": "Custom Work",
                "language": "en-US",
                "formality": "formal",
                "readingLevel": "b1",
                "writingStyle": "academic",
                "correctionLevel": "standard",
                "context": "Avoid contractions",
                "enableHarper": false,
                "enableVale": false,
                "valeConfig": "vale/other.ini",
                "groundWithLinters": false,
                "temperature": 0.4
            }"#,
        )
        .unwrap();
        let original = r#"{
            "providers": [{ "id": "local", "baseUrl": "http://127.0.0.1:8080" }],
            "modes": {
                "standard": { "provider": "local", "model": "fast" },
                "best": { "provider": "local", "model": "best-model" }
            },
            "decisionModel": {
                "enabled": true,
                "provider": "local",
                "model": "d1"
            },
            "activePreset": "custom-work",
            "activeMode": "standard",
            "theme": "dark",
            "valePath": "/opt/vale",
            "requestTimeoutSec": 45
        }"#;
        fs::write(dir.join(SETTINGS_FILE), original).unwrap();

        let settings = load_settings(&dir).unwrap();
        assert_eq!(settings.provider, "local");
        assert_eq!(settings.model, "best-model");
        assert_eq!(settings.context, "Avoid contractions");
        assert!(!settings.enable_harper);
        assert!(!settings.enable_vale);
        assert!(!settings.ground_with_linters);
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.vale_path.as_deref(), Some("/opt/vale"));
        assert_eq!(settings.request_timeout_sec, 45);
        assert_eq!(settings.decision_model.model, "d1");
        assert!(settings.decision_model.enabled);

        // Migration is persisted so old preset files are not read again.
        let saved = fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap();
        assert!(!saved.contains("\"modes\""), "{saved}");
        assert!(!saved.contains("activePreset"), "{saved}");
        let reloaded = load_settings(&dir).unwrap();
        assert_eq!(reloaded, settings);
    }

    #[test]
    fn old_settings_without_preset_file_still_load_with_defaults() {
        let dir = test_temp_dir("settings-legacy-missing-preset");
        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{
                "modes": { "best": { "provider": "ollama", "model": "old-best" } },
                "activePreset": "missing",
                "activeMode": "best"
            }"#,
        )
        .unwrap();
        let settings = load_settings(&dir).unwrap();
        assert_eq!(settings.model, "old-best");
        assert_eq!(settings.context, DEFAULT_CONTEXT);
        assert!(settings.enable_harper);
        assert!(settings.enable_vale);
        assert!(!settings.ground_with_linters);
    }

    #[test]
    fn malformed_file_is_an_error_and_is_left_alone() {
        let dir = test_temp_dir("settings-malformed");
        let original = "{ not json";
        fs::write(dir.join(SETTINGS_FILE), original).unwrap();

        let error = load_settings(&dir).unwrap_err();
        assert!(error.contains("failed to parse"), "{error}");
        assert_eq!(
            fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap(),
            original
        );
    }

    #[test]
    fn save_roundtrips_settings() {
        let dir = test_temp_dir("settings-roundtrip");
        let mut settings = Settings::default();
        settings.theme = Theme::Light;
        settings.provider = "custom".to_owned();
        settings.model = "qwen".to_owned();
        settings.depth = ProofreadDepth::Thorough;
        settings.chunk_concurrency = 3;
        settings.context = "Use serial commas".to_owned();
        settings.enable_vale = false;
        settings.decision_model = DecisionModelConfig {
            enabled: true,
            provider: "custom".to_owned(),
            model: "d1".to_owned(),
            fallback_to_main_model: false,
            adjudicate_disagreements: false,
            use_voice_history: false,
        };
        save_settings(&dir, &settings).unwrap();

        assert_eq!(load_settings(&dir).unwrap(), settings);

        // fallback_to_main_model, adjudicate_disagreements, use_voice_history, and languagetool roundtrip when enabled.
        settings.decision_model.fallback_to_main_model = true;
        settings.decision_model.adjudicate_disagreements = true;
        settings.decision_model.use_voice_history = true;
        settings.languagetool = LanguageToolConfig {
            enabled: true,
            base_url: "http://127.0.0.1:8010".to_owned(),
        };
        save_settings(&dir, &settings).unwrap();
        assert_eq!(load_settings(&dir).unwrap(), settings);
    }

    #[test]
    fn decision_model_partial_object_falls_back_to_defaults() {
        let settings: Settings =
            serde_json::from_str(r#"{"decisionModel":{"enabled":true,"model":"d1"}}"#).unwrap();
        assert!(settings.decision_model.enabled);
        assert_eq!(settings.decision_model.provider, DEFAULT_PROVIDER_ID);
        assert_eq!(settings.decision_model.model, "d1");
        assert!(!settings.decision_model.fallback_to_main_model);
        assert!(!settings.decision_model.adjudicate_disagreements);
        assert!(!settings.decision_model.use_voice_history);
    }

    #[test]
    fn chunk_concurrency_is_clamped_between_one_and_four() {
        let low: Settings = serde_json::from_str(r#"{"chunkConcurrency":0}"#).unwrap();
        assert_eq!(low.chunk_concurrency, 1);
        let high: Settings = serde_json::from_str(r#"{"chunkConcurrency":99}"#).unwrap();
        assert_eq!(high.chunk_concurrency, 4);
        let valid: Settings = serde_json::from_str(r#"{"chunkConcurrency":3}"#).unwrap();
        assert_eq!(valid.chunk_concurrency, 3);
    }

    #[test]
    fn protected_spans_partial_object_defaults_missing_fields_to_true() {
        let settings: Settings =
            serde_json::from_str(r#"{"protectedSpans":{"quotes":false}}"#).unwrap();
        assert!(!settings.protected_spans.quotes);
        assert!(settings.protected_spans.numbers);
        assert!(settings.protected_spans.urls_and_emails);
        assert!(settings.protected_spans.code);
        assert!(settings.protected_spans.proper_nouns);
    }

    #[test]
    fn config_dir_prefers_xdg_then_home() {
        assert_eq!(
            resolve_config_dir(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u"))).unwrap(),
            PathBuf::from("/xdg/proofread")
        );
        assert_eq!(
            resolve_config_dir(None, Some(OsStr::new("/home/u"))).unwrap(),
            PathBuf::from("/home/u/.config/proofread")
        );
        assert_eq!(
            resolve_config_dir(Some(OsStr::new("")), Some(OsStr::new("/home/u"))).unwrap(),
            PathBuf::from("/home/u/.config/proofread")
        );
        assert!(resolve_config_dir(None, None).is_err());
    }
}
