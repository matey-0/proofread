use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const PRESETS_DIR: &str = "presets";
pub const DEFAULT_PRESET_SLUG: &str = "default-uk";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS, Default)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct PresetSummary {
    pub slug: String,
    pub name: String,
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
    Ok(config_dir.join(PRESETS_DIR).join(format!("{slug}.json")))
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

/// Turn a display name into a file slug: lowercase ASCII letters/digits with
/// '-' separators. Falls back to "preset" when nothing usable remains.
pub fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if slug.is_empty() {
        "preset".to_owned()
    } else {
        slug
    }
}

fn unique_slug(config_dir: &Path, name: &str) -> String {
    let base = slugify(name);
    let mut candidate = base.clone();
    let mut suffix = 2;
    while preset_path(config_dir, &candidate)
        .map(|path| path.exists())
        .unwrap_or(false)
    {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

/// Save `preset` under a new slug derived from `name`, renaming the preset to
/// the trimmed display name. Returns the new slug.
pub fn create_preset(config_dir: &Path, name: &str, preset: &Preset) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Preset name cannot be empty.".to_owned());
    }
    let slug = unique_slug(config_dir, trimmed);
    let mut stored = preset.clone();
    stored.name = trimmed.to_owned();
    save_preset(config_dir, &slug, &stored)?;
    Ok(slug)
}

/// Rename a preset file from `old_slug` to `new_slug` while writing `preset`.
pub fn rename_preset(
    config_dir: &Path,
    old_slug: &str,
    new_slug: &str,
    preset: &Preset,
) -> Result<(), String> {
    let old_path = preset_path(config_dir, old_slug)?;
    let new_path = preset_path(config_dir, new_slug)?;
    if !old_path.is_file() {
        return Err(format!("Preset “{old_slug}” doesn't exist."));
    }
    if new_slug != old_slug && new_path.exists() {
        return Err(format!("A preset named “{}” already exists.", preset.name));
    }
    save_preset(config_dir, new_slug, preset)?;
    if new_slug != old_slug {
        fs::remove_file(&old_path)
            .map_err(|error| format!("failed to remove {}: {error}", old_path.display()))?;
    }
    Ok(())
}

/// Delete `presets/<slug>.json`. The last remaining preset cannot be deleted.
pub fn delete_preset(config_dir: &Path, slug: &str) -> Result<(), String> {
    let path = preset_path(config_dir, slug)?;
    if !path.is_file() {
        return Err(format!("Preset “{slug}” doesn't exist."));
    }
    if list_presets(config_dir)?.len() <= 1 {
        return Err("Keep at least one preset.".to_owned());
    }
    fs::remove_file(&path).map_err(|error| format!("failed to remove {}: {error}", path.display()))
}

/// List available presets with their display names, sorted by slug.
pub fn list_presets(config_dir: &Path) -> Result<Vec<PresetSummary>, String> {
    let dir = config_dir.join(PRESETS_DIR);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("failed to read {}: {error}", dir.display())),
    };

    let mut presets = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("failed to read {}: {error}", dir.display()))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(slug) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if validate_slug(slug).is_err() {
            continue;
        }
        let name = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Preset>(&text).ok())
            .map(|preset| preset.name)
            .unwrap_or_else(|| slug.to_owned());
        presets.push(PresetSummary {
            slug: slug.to_owned(),
            name,
        });
    }
    presets.sort_by(|a, b| a.slug.cmp(&b.slug));
    Ok(presets)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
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
    fn list_presets_returns_sorted_summaries_with_names() {
        let dir = test_temp_dir("preset-list");
        let presets = dir.join(PRESETS_DIR);
        fs::create_dir_all(&presets).unwrap();
        let mut zeta = Preset::default();
        zeta.name = "Zeta".to_owned();
        save_preset(&dir, "zeta", &zeta).unwrap();
        let mut alpha = Preset::default();
        alpha.name = "Alpha".to_owned();
        save_preset(&dir, "alpha", &alpha).unwrap();
        fs::write(presets.join("notes.txt"), "ignore").unwrap();
        fs::write(presets.join("bad name.json"), "{}").unwrap();
        fs::write(presets.join("broken.json"), "{ not json").unwrap();

        let listed = list_presets(&dir).unwrap();
        assert_eq!(
            listed,
            vec![
                PresetSummary {
                    slug: "alpha".to_owned(),
                    name: "Alpha".to_owned(),
                },
                PresetSummary {
                    slug: "broken".to_owned(),
                    name: "broken".to_owned(),
                },
                PresetSummary {
                    slug: "zeta".to_owned(),
                    name: "Zeta".to_owned(),
                },
            ]
        );
        assert_eq!(
            list_presets(&test_temp_dir("preset-list-empty")).unwrap(),
            Vec::<PresetSummary>::new()
        );
    }

    #[test]
    fn slugify_normalises_names() {
        assert_eq!(slugify("Default UK"), "default-uk");
        assert_eq!(slugify("  My   Preset!! "), "my-preset");
        assert_eq!(slugify("academic_2"), "academic-2");
        assert_eq!(slugify("!!!"), "preset");
        assert_eq!(slugify("Café"), "caf");
    }

    #[test]
    fn create_preset_uses_unique_slug_and_sets_name() {
        let dir = test_temp_dir("preset-create");
        let mut preset = Preset::default();
        preset.correction_level = CorrectionLevel::Comprehensive;

        let first = create_preset(&dir, "Client Work", &preset).unwrap();
        assert_eq!(first, "client-work");
        let loaded = load_preset(&dir, &first).unwrap();
        assert_eq!(loaded.name, "Client Work");
        assert_eq!(loaded.correction_level, CorrectionLevel::Comprehensive);

        let second = create_preset(&dir, "Client Work", &preset).unwrap();
        assert_eq!(second, "client-work-2");
        assert_eq!(load_preset(&dir, &second).unwrap().name, "Client Work");

        assert!(create_preset(&dir, "   ", &preset).is_err());
    }

    #[test]
    fn rename_preset_moves_the_file_and_updates_content() {
        let dir = test_temp_dir("preset-rename");
        let mut preset = Preset::default();
        preset.name = "Old Name".to_owned();
        save_preset(&dir, "old-name", &preset).unwrap();

        let mut renamed = preset.clone();
        renamed.name = "New Name".to_owned();
        renamed.formality = Formality::Formal;
        rename_preset(&dir, "old-name", "new-name", &renamed).unwrap();

        assert!(!dir.join(PRESETS_DIR).join("old-name.json").exists());
        let loaded = load_preset(&dir, "new-name").unwrap();
        assert_eq!(loaded.name, "New Name");
        assert_eq!(loaded.formality, Formality::Formal);

        // Renaming onto another existing preset is rejected.
        save_preset(&dir, "other", &preset).unwrap();
        let mut clash = renamed.clone();
        clash.name = "Other".to_owned();
        let error = rename_preset(&dir, "new-name", "other", &clash).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert!(load_preset(&dir, "new-name").is_ok());
        assert!(rename_preset(&dir, "missing", "whatever", &renamed).is_err());
    }

    #[test]
    fn delete_preset_removes_files_but_keeps_one() {
        let dir = test_temp_dir("preset-delete");
        save_preset(&dir, "first", &Preset::default()).unwrap();
        let error = delete_preset(&dir, "first").unwrap_err();
        assert!(error.contains("at least one"), "{error}");
        assert!(load_preset(&dir, "first").is_ok());

        save_preset(&dir, "second", &Preset::default()).unwrap();
        delete_preset(&dir, "first").unwrap();
        assert!(!dir.join(PRESETS_DIR).join("first.json").exists());
        assert!(load_preset(&dir, "second").is_ok());
        assert!(delete_preset(&dir, "missing").is_err());
    }
}
