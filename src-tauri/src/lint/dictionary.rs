//! Plain-text personal dictionary stored at `~/.config/proofread/dictionary.txt`.
//!
//! Format: one term per line (UTF-8). Blank lines and lines starting with `#`
//! are ignored. Terms are merged into Harper's British English dictionary so
//! personal names, coinages and technical words stop triggering spelling
//! warnings immediately.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const DICTIONARY_FILE: &str = "dictionary.txt";

pub fn dictionary_path(config_dir: &Path) -> PathBuf {
    config_dir.join(DICTIONARY_FILE)
}

/// Clean a user-supplied term: trim whitespace and outer punctuation, reject
/// empty or multi-line values.
pub fn normalize_term(raw: &str) -> Option<String> {
    if raw.contains('\n') || raw.contains('\r') {
        return None;
    }
    let trimmed = raw
        .trim()
        .trim_matches(|ch: char| {
            matches!(
                ch,
                '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '“' | '”' | '‘' | '’' | '(' | ')' | '[' | ']' | '{' | '}' | '`'
            )
        })
        .trim();
    if trimmed.is_empty() || !trimmed.chars().any(char::is_alphabetic) {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Parse terms from raw `dictionary.txt` contents, preserving first-seen
/// casing and order while deduplicating case-insensitively.
pub fn parse_dictionary(contents: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(term) = normalize_term(trimmed) else {
            continue;
        };
        let key = term.to_lowercase();
        if seen.insert(key) {
            terms.push(term);
        }
    }
    terms
}

/// Load personal dictionary terms from `config_dir/dictionary.txt`.
/// A missing file is treated as an empty dictionary.
pub fn load_dictionary(config_dir: &Path) -> Result<Vec<String>, String> {
    let path = dictionary_path(config_dir);
    match fs::read_to_string(&path) {
        Ok(contents) => Ok(parse_dictionary(&contents)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("failed to read {}: {error}", path.display())),
    }
}

fn write_dictionary(config_dir: &Path, terms: &[String]) -> Result<(), String> {
    fs::create_dir_all(config_dir)
        .map_err(|error| format!("failed to create {}: {error}", config_dir.display()))?;
    let path = dictionary_path(config_dir);
    let mut out = String::new();
    for term in terms {
        out.push_str(term);
        out.push('\n');
    }
    fs::write(&path, out).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// Add a term to `dictionary.txt` (case-insensitively deduplicated) and return
/// the updated term list.
pub fn add_term(config_dir: &Path, raw: &str) -> Result<Vec<String>, String> {
    let term = normalize_term(raw)
        .ok_or_else(|| "Enter a word to add to the personal dictionary.".to_owned())?;
    let mut terms = load_dictionary(config_dir)?;
    let key = term.to_lowercase();
    if !terms.iter().any(|existing| existing.to_lowercase() == key) {
        terms.push(term);
        write_dictionary(config_dir, &terms)?;
    }
    Ok(terms)
}

/// Remove a term from `dictionary.txt` (matched case-insensitively) and return
/// the updated term list.
pub fn remove_term(config_dir: &Path, raw: &str) -> Result<Vec<String>, String> {
    let key = raw.trim().to_lowercase();
    let mut terms = load_dictionary(config_dir)?;
    let before = terms.len();
    terms.retain(|existing| existing.to_lowercase() != key);
    if terms.len() != before {
        write_dictionary(config_dir, &terms)?;
    }
    Ok(terms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_temp_dir;

    #[test]
    fn missing_dictionary_loads_empty() {
        let dir = test_temp_dir("dict-missing");
        assert!(load_dictionary(&dir).unwrap().is_empty());
    }

    #[test]
    fn add_dedupes_case_insensitively_and_remove_persists() {
        let dir = test_temp_dir("dict-roundtrip");
        let terms = add_term(&dir, " “Grgić,” ").unwrap();
        assert_eq!(terms, vec!["Grgić"]);

        let terms = add_term(&dir, "grgić").unwrap();
        assert_eq!(terms, vec!["Grgić"]);

        let terms = add_term(&dir, "Obatzda").unwrap();
        assert_eq!(terms, vec!["Grgić", "Obatzda"]);

        let file = fs::read_to_string(dictionary_path(&dir)).unwrap();
        assert_eq!(file, "Grgić\nObatzda\n");

        let terms = remove_term(&dir, "grgić").unwrap();
        assert_eq!(terms, vec!["Obatzda"]);
        assert_eq!(load_dictionary(&dir).unwrap(), vec!["Obatzda"]);
    }

    #[test]
    fn ignores_comments_and_blank_lines_and_rejects_invalid_terms() {
        let parsed = parse_dictionary("# Personal words\n\n  Torbay  \nObatzda\ntorbay\n");
        assert_eq!(parsed, vec!["Torbay", "Obatzda"]);
        assert_eq!(normalize_term("   "), None);
        assert_eq!(normalize_term("1234"), None);
        assert_eq!(normalize_term("one\ntwo"), None);
    }
}
