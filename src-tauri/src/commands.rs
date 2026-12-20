use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::lint::LintResult;
use crate::presets::{self, Preset};
use crate::settings::{self, Settings};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct AppConfig {
    pub settings: Settings,
    pub preset: Preset,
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
pub fn list_presets() -> Result<Vec<String>, String> {
    let config_dir = settings::config_dir()?;
    presets::list_presets(&config_dir)
}
