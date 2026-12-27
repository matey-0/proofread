use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const APP_DIR_NAME: &str = "proofread";
pub const SETTINGS_FILE: &str = "settings.json";

/// Default provider id shipped on first run.
pub const DEFAULT_PROVIDER_ID: &str = "ollama";
/// Default LLM base URL shipped on first run.
pub const DEFAULT_BASE_URL: &str = "http://localhost:11434";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum Mode {
    Basic,
    Standard,
    #[default]
    Best,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ModeConfig {
    pub provider: String,
    pub model: String,
}

impl Default for ModeConfig {
    fn default() -> Self {
        Self {
            provider: DEFAULT_PROVIDER_ID.to_owned(),
            model: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(default)]
#[ts(export, export_to = "types.ts")]
pub struct Modes {
    pub standard: ModeConfig,
    pub best: ModeConfig,
}

/// Optional decision-model check for LLM corrections. Off by default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct DecisionModelConfig {
    pub enabled: bool,
    pub provider: String,
    pub model: String,
}

impl Default for DecisionModelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: DEFAULT_PROVIDER_ID.to_owned(),
            model: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Settings {
    pub providers: Vec<Provider>,
    pub modes: Modes,
    pub decision_model: DecisionModelConfig,
    pub active_preset: String,
    pub active_mode: Mode,
    pub theme: Theme,
    pub vale_path: Option<String>,
    pub request_timeout_sec: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            providers: vec![Provider::default()],
            modes: Modes::default(),
            decision_model: DecisionModelConfig::default(),
            active_preset: "default-uk".to_owned(),
            active_mode: Mode::Best,
            theme: Theme::System,
            vale_path: None,
            request_timeout_sec: 120,
        }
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

/// Load `settings.json` from `config_dir`.
///
/// Missing fields fall back to defaults. A missing file is created with the
/// default settings. Malformed JSON returns an error and is never overwritten.
pub fn load_settings(config_dir: &Path) -> Result<Settings, String> {
    let path = config_dir.join(SETTINGS_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("failed to parse {}: {error}", path.display())),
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
                "modes": {
                    "standard": { "provider": "ollama", "model": "" },
                    "best": { "provider": "ollama", "model": "" }
                },
                "decisionModel": {
                    "enabled": false,
                    "provider": "ollama",
                    "model": ""
                },
                "activePreset": "default-uk",
                "activeMode": "best",
                "theme": "system",
                "valePath": null,
                "requestTimeoutSec": 120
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
                "modes": { "standard": { "provider": "local" } },
                "activeMode": "standard",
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
        assert_eq!(settings.modes.standard.provider, "local");
        assert_eq!(settings.modes.standard.model, "");
        assert_eq!(settings.modes.best, ModeConfig::default());
        assert_eq!(settings.decision_model, DecisionModelConfig::default());
        assert_eq!(settings.active_mode, Mode::Standard);
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.request_timeout_sec, 45);
        assert_eq!(settings.active_preset, "default-uk");
        assert_eq!(settings.vale_path, None);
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
        settings.modes.best.provider = "custom".to_owned();
        settings.decision_model = DecisionModelConfig {
            enabled: true,
            provider: "custom".to_owned(),
            model: "d1".to_owned(),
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
