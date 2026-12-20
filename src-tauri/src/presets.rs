use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const PRESETS_DIR: &str = "presets";
pub const DEFAULT_PRESET_SLUG: &str = "default-uk";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[ts(export, export_to = "types.ts")]
pub enum Language {
    #[default]
    #[serde(rename = "en-GB")]
    #[ts(rename = "en-GB")]
    EnGb,
    #[serde(rename = "en-US")]
    #[ts(rename = "en-US")]
    EnUs,
    #[serde(rename = "en-CA")]
    #[ts(rename = "en-CA")]
    EnCa,
    #[serde(rename = "en-AU")]
    #[ts(rename = "en-AU")]
    EnAu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum Formality {
    #[default]
    Standard,
    Formal,
    Informal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum ReadingLevel {
    Std,
    A1,
    A2,
    B1,
    B2,
    C1,
    #[default]
    C2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum WritingStyle {
    #[default]
    General,
    Academic,
    Business,
    Casual,
    Creative,
    Email,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum CorrectionLevel {
    #[default]
    Light,
    Standard,
    Comprehensive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Preset {
    pub name: String,
    pub language: Language,
    pub formality: Formality,
    pub reading_level: ReadingLevel,
    pub writing_style: WritingStyle,
    pub correction_level: CorrectionLevel,
    pub context: String,
    pub enable_harper: bool,
    pub enable_vale: bool,
    pub vale_config: String,
    pub ground_with_linters: bool,
    pub temperature: Option<f64>,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: "Default UK".to_owned(),
            language: Language::EnGb,
            formality: Formality::Standard,
            reading_level: ReadingLevel::C2,
            writing_style: WritingStyle::General,
            correction_level: CorrectionLevel::Light,
            context: "Use Oxford commas".to_owned(),
            enable_harper: true,
            enable_vale: true,
            vale_config: "vale/default-uk.ini".to_owned(),
            ground_with_linters: true,
            temperature: None,
        }
    }
}

/// Preset slugs are file stems under `presets/`; reject path separators and
/// other characters that could escape that directory.
pub fn validate_slug(slug: &str) -> Result<(), String> {
    if slug.is_empty() {
        return Err("preset name is empty".to_owned());
    }
    if !slug
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "invalid preset name {slug:?}: use letters, digits, '-' and '_' only"
        ));
    }
    Ok(())
}

fn preset_path(config_dir: &Path, slug: &str) -> Result<PathBuf, String> {
    validate_slug(slug)?;
    Ok(config_dir
        .join(PRESETS_DIR)
        .join(format!("{slug}.json")))
}

/// Load `presets/<slug>.json` from `config_dir`.
///
/// Missing fields fall back to defaults. A missing file is created with the
/// default preset. Malformed JSON returns an error and is never overwritten.
pub fn load_preset(config_dir: &Path, slug: &str) -> Result<Preset, String> {
    let path = preset_path(config_dir, slug)?;
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("failed to parse {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let preset = Preset::default();
            save_preset(config_dir, slug, &preset)?;
            Ok(preset)
        }
        Err(error) => Err(format!("failed to read {}: {error}", path.display())),
    }
}

pub fn save_preset(config_dir: &Path, slug: &str, preset: &Preset) -> Result<(), String> {
    let path = preset_path(config_dir, slug)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
    }
    let mut json = serde_json::to_string_pretty(preset)
        .map_err(|error| format!("failed to serialise preset: {error}"))?;
    json.push('\n');
    fs::write(&path, json).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// List available preset slugs, sorted alphabetically.
pub fn list_presets(config_dir: &Path) -> Result<Vec<String>, String> {
    let dir = config_dir.join(PRESETS_DIR);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("failed to read {}: {error}", dir.display())),
    };

    let mut slugs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("failed to read {}: {error}", dir.display()))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(slug) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if validate_slug(slug).is_ok() {
            slugs.push(slug.to_owned());
        }
    }
    slugs.sort();
    Ok(slugs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_temp_dir;

    #[test]
    fn defaults_match_spec() {
        let value = serde_json::to_value(Preset::default()).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "name": "Default UK",
                "language": "en-GB",
                "formality": "standard",
                "readingLevel": "c2",
                "writingStyle": "general",
                "correctionLevel": "light",
                "context": "Use Oxford commas",
                "enableHarper": true,
                "enableVale": true,
                "valeConfig": "vale/default-uk.ini",
                "groundWithLinters": true,
                "temperature": null
            })
        );
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let dir = test_temp_dir("preset-partial");
        fs::create_dir_all(dir.join(PRESETS_DIR)).unwrap();
        fs::write(
            dir.join(PRESETS_DIR).join("old.json"),
            r#"{ "name": "Old preset", "language": "en-US", "readingLevel": "b1" }"#,
        )
        .unwrap();

        let preset = load_preset(&dir, "old").unwrap();
        assert_eq!(preset.name, "Old preset");
        assert_eq!(preset.language, Language::EnUs);
        assert_eq!(preset.reading_level, ReadingLevel::B1);
        assert_eq!(preset.formality, Formality::Standard);
        assert_eq!(preset.writing_style, WritingStyle::General);
        assert_eq!(preset.correction_level, CorrectionLevel::Light);
        assert_eq!(preset.context, "Use Oxford commas");
        assert!(preset.enable_harper);
        assert!(preset.enable_vale);
        assert_eq!(preset.vale_config, "vale/default-uk.ini");
        assert!(preset.ground_with_linters);
        assert_eq!(preset.temperature, None);
    }

    #[test]
    fn missing_preset_is_created_with_defaults() {
        let dir = test_temp_dir("preset-missing");
        let preset = load_preset(&dir, DEFAULT_PRESET_SLUG).unwrap();
        assert_eq!(preset, Preset::default());
        assert!(dir.join(PRESETS_DIR).join("default-uk.json").is_file());
    }

    #[test]
    fn malformed_preset_is_an_error_and_is_left_alone() {
        let dir = test_temp_dir("preset-malformed");
        fs::create_dir_all(dir.join(PRESETS_DIR)).unwrap();
        let path = dir.join(PRESETS_DIR).join("broken.json");
        let original = "[nope";
        fs::write(&path, original).unwrap();

        let error = load_preset(&dir, "broken").unwrap_err();
        assert!(error.contains("failed to parse"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn save_roundtrips_preset() {
        let dir = test_temp_dir("preset-roundtrip");
        let mut preset = Preset::default();
        preset.name = "Custom".to_owned();
        preset.correction_level = CorrectionLevel::Comprehensive;
        preset.temperature = Some(0.4);
        save_preset(&dir, "custom", &preset).unwrap();

        assert_eq!(load_preset(&dir, "custom").unwrap(), preset);
    }

    #[test]
    fn slugs_are_validated() {
        assert!(validate_slug("default-uk").is_ok());
        assert!(validate_slug("My_Preset-2").is_ok());
        assert!(validate_slug("").is_err());
        assert!(validate_slug("../settings").is_err());
        assert!(validate_slug("a/b").is_err());
        assert!(validate_slug("has space").is_err());
        assert!(load_preset(Path::new("/tmp"), "../escape").is_err());
    }

    #[test]
    fn list_presets_returns_sorted_json_slugs() {
        let dir = test_temp_dir("preset-list");
        let presets = dir.join(PRESETS_DIR);
        fs::create_dir_all(&presets).unwrap();
        fs::write(presets.join("zeta.json"), "{}").unwrap();
        fs::write(presets.join("alpha.json"), "{}").unwrap();
        fs::write(presets.join("notes.txt"), "ignore").unwrap();
        fs::write(presets.join("bad name.json"), "{}").unwrap();

        assert_eq!(
            list_presets(&dir).unwrap(),
            vec!["alpha".to_owned(), "zeta".to_owned()]
        );
        assert_eq!(
            list_presets(&test_temp_dir("preset-list-empty")).unwrap(),
            Vec::<String>::new()
        );
    }
}
