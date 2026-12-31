use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::offsets::OffsetIndex;

use super::{Category, Diagnostic, DiagnosticSource, DiagnosticSuggestion, Severity};

/// Summary of the local Vale installation and styles under `~/.config/proofread/vale/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ValeStatus {
    pub binary_path: Option<String>,
    pub config_path: String,
    pub styles_dir: String,
    pub active_styles: Vec<String>,
}

/// Result returned when `vale sync` completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ValeSyncResult {
    pub ok: bool,
    pub message: String,
    pub output: String,
    pub status: ValeStatus,
}

/// Streaming progress event emitted during `run_vale_sync`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ValeSyncEvent {
    pub stream: String,
    pub line: String,
}

const DEFAULT_CONFIG_NAME: &str = "default-uk.ini";
const DEFAULT_CONFIG: &str = include_str!("../../resources/vale/default-uk.ini");
const DEFAULT_STYLE_FILES: &[(&str, &str)] = &[
    (
        "styles/LocalProof/OxfordComma.yml",
        include_str!("../../resources/vale/styles/LocalProof/OxfordComma.yml"),
    ),
    (
        "styles/LocalProof/WeaselWords.yml",
        include_str!("../../resources/vale/styles/LocalProof/WeaselWords.yml"),
    ),
    (
        "styles/LocalProof/WordyPhrases.yml",
        include_str!("../../resources/vale/styles/LocalProof/WordyPhrases.yml"),
    ),
    (
        "styles/LocalProof/FillerPhrases.yml",
        include_str!("../../resources/vale/styles/LocalProof/FillerPhrases.yml"),
    ),
];

/// Materialise the shipped Vale config and LocalProof style under `config_dir`.
///
/// Existing files are never overwritten, so edits to the default config or
/// style rules survive. Returns an error only on filesystem failures.
pub fn ensure_default_files(config_dir: &Path) -> Result<(), String> {
    let vale_dir = config_dir.join("vale");
    let config_path = vale_dir.join(DEFAULT_CONFIG_NAME);
    if !config_path.exists() {
        write_default_file(&config_path, DEFAULT_CONFIG)?;
    }
    for (relative_path, content) in DEFAULT_STYLE_FILES {
        let path = vale_dir.join(relative_path);
        if !path.exists() {
            write_default_file(&path, content)?;
        }
    }
    Ok(())
}

fn write_default_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
    }
    fs::write(path, content).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_in_path(program: &str, path_var: Option<&OsStr>) -> Option<PathBuf> {
    let path_var = path_var?;
    std::env::split_paths(path_var)
        .map(|directory| directory.join(program))
        .find(|candidate| is_executable_file(candidate))
}

/// Locate the Vale executable: an explicit configured path wins, otherwise
/// `vale` is looked up on `PATH`.
pub fn resolve_vale_binary(configured: Option<&str>, path_var: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(candidate) = configured.map(str::trim).filter(|value| !value.is_empty()) {
        let path = PathBuf::from(candidate);
        if path.is_absolute()
            || candidate.contains(std::path::MAIN_SEPARATOR)
            || candidate.contains('/')
        {
            return is_executable_file(&path).then_some(path);
        }
        return find_in_path(candidate, path_var);
    }
    find_in_path("vale", path_var)
}

fn missing_binary_notice(configured: Option<&str>) -> String {
    match configured.map(str::trim).filter(|value| !value.is_empty()) {
        Some(path) => format!("Vale wasn't found at {path}, so only Harper is checking your text."),
        None => "Vale isn't installed, so only Harper is checking your text.".to_owned(),
    }
}

fn log_once(message: &str) {
    static LOGGED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let logged = LOGGED.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut logged) = logged.lock()
        && logged.insert(message.to_owned())
    {
        eprintln!("[vale] {message}");
    }
}

struct TempInputFile {
    path: PathBuf,
}

impl TempInputFile {
    fn create(text: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temp_dir = std::env::temp_dir();
        for _ in 0..16 {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = temp_dir.join(format!(
                "proofread-vale-{}-{sequence}.md",
                std::process::id()
            ));

            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }

            match options.open(&path) {
                Ok(mut file) => {
                    file.write_all(text.as_bytes()).map_err(|error| {
                        format!("could not write temporary file {}: {error}", path.display())
                    })?;
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "could not create temporary file {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        Err("could not create a unique temporary file for Vale".to_owned())
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempInputFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Debug, Deserialize)]
struct ValeAlert {
    #[serde(rename = "Line")]
    line: usize,
    #[serde(rename = "Span")]
    span: [usize; 2],
    #[serde(rename = "Check")]
    check: String,
    #[serde(rename = "Message", default)]
    message: String,
    #[serde(rename = "Severity", default)]
    severity: String,
    #[serde(rename = "Suggestions", default)]
    suggestions: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct ValeErrorOutput {
    #[serde(rename = "Text")]
    text: Option<String>,
}

fn severity_from_vale(value: &str) -> Severity {
    match value.to_ascii_lowercase().as_str() {
        "error" => Severity::Error,
        "warning" => Severity::Warning,
        _ => Severity::Suggestion,
    }
}

fn category_for_check(check: &str) -> Category {
    let lower = check.to_ascii_lowercase();
    let rule = lower.rsplit('.').next().unwrap_or(&lower);
    if rule.contains("capital") || rule.contains("titlecase") || rule.contains("case") {
        Category::Capitalisation
    } else if rule.contains("comma")
        || rule.contains("punct")
        || rule.contains("quote")
        || rule.contains("apostroph")
        || rule.contains("hyphen")
        || rule.contains("dash")
    {
        Category::Punctuation
    } else if rule.contains("spell") {
        Category::Spelling
    } else if rule.contains("grammar") || rule.contains("agreement") || rule.contains("tense") {
        Category::Grammar
    } else {
        Category::Style
    }
}

/// Parse Vale's `--output=JSON` payload into diagnostics with UTF-16 offsets.
pub fn parse_vale_output(output: &str, source_text: &str) -> Result<Vec<Diagnostic>, String> {
    let parsed: HashMap<String, Vec<ValeAlert>> = serde_json::from_str(output)
        .map_err(|error| format!("could not parse Vale output: {error}"))?;
    let offsets = OffsetIndex::new(source_text);
    let mut diagnostics = Vec::new();

    for alerts in parsed.into_values() {
        for alert in alerts {
            let Some((start, end)) =
                offsets.utf16_range_from_line_span(alert.line, alert.span[0], alert.span[1])
            else {
                continue;
            };

            let mut suggestions: Vec<DiagnosticSuggestion> = Vec::new();
            for suggestion in alert.suggestions.unwrap_or_default() {
                if suggestions
                    .iter()
                    .any(|existing| existing.replacement == suggestion)
                {
                    continue;
                }
                let label = if suggestion.is_empty() {
                    "Remove".to_owned()
                } else {
                    suggestion.clone()
                };
                suggestions.push(DiagnosticSuggestion {
                    label,
                    replacement: suggestion,
                });
            }

            diagnostics.push(Diagnostic {
                source: DiagnosticSource::Vale,
                start,
                end,
                category: category_for_check(&alert.check),
                message: alert.message,
                suggestions,
                severity: severity_from_vale(&alert.severity),
                rule: Some(alert.check),
            });
        }
    }

    diagnostics.sort_by(|a, b| {
        (a.start, a.end)
            .cmp(&(b.start, b.end))
            .then_with(|| a.rule.cmp(&b.rule))
    });
    Ok(diagnostics)
}

fn describe_vale_failure(stdout: &[u8], stderr: &[u8]) -> String {
    if let Ok(error) = serde_json::from_slice::<ValeErrorOutput>(stdout)
        && let Some(text) = error.text.filter(|text| !text.trim().is_empty())
    {
        return text.trim().to_owned();
    }
    for bytes in [stderr, stdout] {
        let text = String::from_utf8_lossy(bytes);
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            return collapsed;
        }
    }
    "Vale exited with an error.".to_owned()
}

fn run_vale(
    binary: &Path,
    config_path: &Path,
    working_dir: &Path,
    text: &str,
) -> Result<Vec<Diagnostic>, String> {
    if !config_path.is_file() {
        return Err(format!("config file not found: {}", config_path.display()));
    }

    let temp = TempInputFile::create(text)?;
    let output = Command::new(binary)
        .arg("--output=JSON")
        .arg(format!("--config={}", config_path.display()))
        .arg("--ext=.md")
        .arg(temp.path())
        .current_dir(working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("could not start Vale: {error}"))?;

    if !output.status.success() {
        return Err(describe_vale_failure(&output.stdout, &output.stderr));
    }

    let stdout = String::from_utf8(output.stdout)
        .map_err(|_| "Vale output was not valid UTF-8".to_owned())?;
    parse_vale_output(&stdout, text)
}

/// Run Vale on `text` with the configured `.ini` file.
///
/// `Err` carries a short user-facing notice explaining why Vale did not run.
/// Missing binaries and runtime failures are logged once and never panic.
pub fn lint(
    config_dir: &Path,
    text: &str,
    config: &str,
    configured_binary: Option<&str>,
) -> Result<Vec<Diagnostic>, String> {
    if let Err(error) = ensure_default_files(config_dir) {
        let notice = format!("Vale's configuration couldn't be prepared: {error}");
        log_once(&notice);
        return Err(notice);
    }

    let path_var = std::env::var_os("PATH");
    let Some(binary) = resolve_vale_binary(configured_binary, path_var.as_deref()) else {
        let notice = missing_binary_notice(configured_binary);
        log_once(&notice);
        return Err(notice);
    };

    let config_path = config_dir.join(config);
    run_vale(&binary, &config_path, config_dir, text).map_err(|error| {
        let notice = format!("Vale couldn't check your text: {error}");
        log_once(&notice);
        notice
    })
}

/// List style directories under `<config_dir>/vale/styles/` (sorted alphabetically).
pub fn list_active_styles(config_dir: &Path) -> Vec<String> {
    let styles_dir = config_dir.join("vale").join("styles");
    let Ok(entries) = fs::read_dir(&styles_dir) else {
        return Vec::new();
    };
    let mut styles = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && let Some(name) = entry.file_name().to_str()
            && !name.starts_with('.')
        {
            styles.push(name.to_owned());
        }
    }
    styles.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    styles
}

/// Inspect the local Vale binary, config path and installed styles.
pub fn vale_status(config_dir: &Path, configured_binary: Option<&str>) -> ValeStatus {
    let _ = ensure_default_files(config_dir);
    let path_var = std::env::var_os("PATH");
    let binary_path = resolve_vale_binary(configured_binary, path_var.as_deref())
        .map(|path| path.display().to_string());
    let vale_dir = config_dir.join("vale");
    ValeStatus {
        binary_path,
        config_path: vale_dir.join(DEFAULT_CONFIG_NAME).display().to_string(),
        styles_dir: vale_dir.join("styles").display().to_string(),
        active_styles: list_active_styles(config_dir),
    }
}

/// Run `vale sync` against `~/.config/proofread/vale/default-uk.ini`, streaming
/// each stdout/stderr line via `on_line` and returning the updated style list.
pub fn sync_styles<F>(
    config_dir: &Path,
    configured_binary: Option<&str>,
    on_line: F,
) -> ValeSyncResult
where
    F: Fn(&str, &str) + Send + Sync + 'static,
{
    if let Err(error) = ensure_default_files(config_dir) {
        return ValeSyncResult {
            ok: false,
            message: format!("Vale's configuration couldn't be prepared: {error}"),
            output: String::new(),
            status: vale_status(config_dir, configured_binary),
        };
    }

    let path_var = std::env::var_os("PATH");
    let Some(binary) = resolve_vale_binary(configured_binary, path_var.as_deref()) else {
        return ValeSyncResult {
            ok: false,
            message: missing_binary_notice(configured_binary),
            output: String::new(),
            status: vale_status(config_dir, configured_binary),
        };
    };

    let vale_dir = config_dir.join("vale");
    let config_path = vale_dir.join(DEFAULT_CONFIG_NAME);
    let mut child = match Command::new(&binary)
        .arg("sync")
        .arg(format!("--config={}", config_path.display()))
        .current_dir(&vale_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return ValeSyncResult {
                ok: false,
                message: format!("Couldn't start Vale: {error}"),
                output: String::new(),
                status: vale_status(config_dir, configured_binary),
            };
        }
    };

    let callback = Arc::new(on_line);
    let combined = Arc::new(Mutex::new(Vec::<String>::new()));

    let stdout_handle = child.stdout.take().map(|stdout| {
        let cb = Arc::clone(&callback);
        let out = Arc::clone(&combined);
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                cb("stdout", &line);
                if let Ok(mut buf) = out.lock() {
                    buf.push(line);
                }
            }
        })
    });

    let stderr_handle = child.stderr.take().map(|stderr| {
        let cb = Arc::clone(&callback);
        let out = Arc::clone(&combined);
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                cb("stderr", &line);
                if let Ok(mut buf) = out.lock() {
                    buf.push(line);
                }
            }
        })
    });

    let exit = child.wait();
    if let Some(handle) = stdout_handle {
        let _ = handle.join();
    }
    if let Some(handle) = stderr_handle {
        let _ = handle.join();
    }

    let output = combined
        .lock()
        .map(|lines| lines.join("\n"))
        .unwrap_or_default();
    let status = vale_status(config_dir, configured_binary);

    match exit {
        Ok(code) if code.success() => ValeSyncResult {
            ok: true,
            message: format!(
                "Vale sync completed ({} active {}).",
                status.active_styles.len(),
                if status.active_styles.len() == 1 {
                    "style"
                } else {
                    "styles"
                }
            ),
            output,
            status,
        },
        Ok(code) => ValeSyncResult {
            ok: false,
            message: match code.code() {
                Some(n) => format!("`vale sync` exited with status {n}."),
                None => "`vale sync` was terminated.".to_owned(),
            },
            output,
            status,
        },
        Err(error) => ValeSyncResult {
            ok: false,
            message: format!("Failed while waiting for `vale sync`: {error}"),
            output,
            status,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_temp_dir;

    fn make_executable(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(path).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(path, permissions).unwrap();
        }
        #[cfg(not(unix))]
        {
            let _ = path;
        }
    }

    #[test]
    fn default_files_are_materialised_and_not_overwritten() {
        let dir = test_temp_dir("vale-defaults");
        ensure_default_files(&dir).unwrap();

        let vale_dir = dir.join("vale");
        let config = fs::read_to_string(vale_dir.join("default-uk.ini")).unwrap();
        assert!(config.contains("StylesPath = styles"));
        assert!(config.contains("MinAlertLevel = suggestion"));
        for (relative, _) in DEFAULT_STYLE_FILES {
            assert!(vale_dir.join(relative).is_file(), "missing {relative}");
        }
        let oxford =
            fs::read_to_string(vale_dir.join("styles/LocalProof/OxfordComma.yml")).unwrap();
        assert!(oxford.contains("extends: substitution"));

        fs::write(vale_dir.join("default-uk.ini"), "StylesPath = custom\n").unwrap();
        ensure_default_files(&dir).unwrap();
        assert_eq!(
            fs::read_to_string(vale_dir.join("default-uk.ini")).unwrap(),
            "StylesPath = custom\n"
        );
    }

    #[test]
    fn binary_resolution_checks_configured_path_and_path_entries() {
        let dir = test_temp_dir("vale-resolve");
        let bin = dir.join("vale");
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        make_executable(&bin);

        let path_var = std::ffi::OsString::from(dir.as_os_str());
        assert_eq!(
            find_in_path("vale", Some(path_var.as_os_str())),
            Some(bin.clone())
        );
        assert_eq!(
            resolve_vale_binary(None, Some(path_var.as_os_str())),
            Some(bin.clone())
        );
        assert_eq!(
            resolve_vale_binary(Some(bin.to_str().unwrap()), Some(OsStr::new(""))),
            Some(bin.clone())
        );
        assert_eq!(
            resolve_vale_binary(Some("/does/not/exist/vale"), Some(path_var.as_os_str())),
            None
        );
        assert_eq!(find_in_path("vale", None), None);

        let plain = dir.join("not-executable");
        fs::write(&plain, "nope").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&plain).unwrap().permissions();
            permissions.set_mode(0o644);
            fs::set_permissions(&plain, permissions).unwrap();
        }
        assert_eq!(
            resolve_vale_binary(Some(plain.to_str().unwrap()), None),
            None
        );
    }

    #[test]
    fn parses_vale_json_with_utf16_offsets() {
        let text = "😀😀 apples, pears and bananas.\nThe very good thing.";
        let output = r#"{
            "draft.md": [
                {
                    "Action": { "Name": "replace", "Params": ["apples, pears, and bananas"] },
                    "Suggestions": ["apples, pears, and bananas"],
                    "Span": [4, 28],
                    "Check": "LocalProof.OxfordComma",
                    "Description": "",
                    "Link": "",
                    "Message": "Use the Oxford comma: 'apples, pears, and bananas' instead of 'apples, pears and bananas'.",
                    "Severity": "suggestion",
                    "Match": "apples, pears and bananas",
                    "Line": 1
                },
                {
                    "Action": { "Name": "", "Params": null },
                    "Suggestions": [],
                    "Span": [5, 8],
                    "Check": "LocalProof.WeaselWords",
                    "Description": "",
                    "Link": "",
                    "Message": "Consider removing 'very'.",
                    "Severity": "warning",
                    "Match": "very",
                    "Line": 2
                }
            ]
        }"#;

        let diagnostics = parse_vale_output(output, text).unwrap();
        assert_eq!(diagnostics.len(), 2);

        let oxford = &diagnostics[0];
        assert_eq!(oxford.source, DiagnosticSource::Vale);
        assert_eq!((oxford.start, oxford.end), (5, 30));
        assert_eq!(oxford.category, Category::Punctuation);
        assert_eq!(oxford.severity, Severity::Suggestion);
        assert_eq!(oxford.rule.as_deref(), Some("LocalProof.OxfordComma"));
        assert_eq!(oxford.suggestions.len(), 1);
        assert_eq!(oxford.suggestions[0].label, "apples, pears, and bananas");
        assert_eq!(
            oxford.suggestions[0].replacement,
            "apples, pears, and bananas"
        );

        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&units[oxford.start..oxford.end]).unwrap(),
            "apples, pears and bananas"
        );

        let weasel = &diagnostics[1];
        assert_eq!((weasel.start, weasel.end), (36, 40));
        assert_eq!(weasel.category, Category::Style);
        assert_eq!(weasel.severity, Severity::Warning);
        assert!(weasel.suggestions.is_empty());
        assert_eq!(
            String::from_utf16(&units[weasel.start..weasel.end]).unwrap(),
            "very"
        );
    }

    #[test]
    fn empty_vale_output_is_no_diagnostics() {
        let diagnostics = parse_vale_output("{}", "Nothing here.").unwrap();
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn malformed_vale_output_is_an_error() {
        let error = parse_vale_output("not json", "text").unwrap_err();
        assert!(error.contains("could not parse Vale output"), "{error}");
    }

    #[test]
    fn vale_error_payload_is_extracted() {
        let stdout = br#"{"Line":0,"Path":"","Text":"path '/tmp/x.ini' does not exist","Code":"E100","Span":0}"#;
        let message = describe_vale_failure(stdout, b"");
        assert_eq!(message, "path '/tmp/x.ini' does not exist");
        assert_eq!(
            describe_vale_failure(b"", b"some failure\nsecond line"),
            "some failure second line"
        );
        assert_eq!(
            describe_vale_failure(b"", b""),
            "Vale exited with an error."
        );
    }

    #[test]
    fn category_guesses_from_check_name() {
        assert_eq!(
            category_for_check("LocalProof.OxfordComma"),
            Category::Punctuation
        );
        assert_eq!(
            category_for_check("LocalProof.WeaselWords"),
            Category::Style
        );
        assert_eq!(category_for_check("Vale.Spelling"), Category::Spelling);
        assert_eq!(category_for_check("LocalProof.Grammar"), Category::Grammar);
        assert_eq!(
            category_for_check("Microsoft.Capitalization"),
            Category::Capitalisation
        );
        assert_eq!(
            category_for_check("Vale.TitleCase"),
            Category::Capitalisation
        );
    }

    #[test]
    fn missing_binary_returns_notice_without_panicking() {
        let dir = test_temp_dir("vale-missing");
        let notice = lint(
            &dir,
            "apples, pears and bananas",
            "vale/default-uk.ini",
            Some("/definitely/not/a/real/vale-binary"),
        )
        .unwrap_err();
        assert!(notice.contains("Vale"), "{notice}");
    }

    #[test]
    fn real_vale_reports_oxford_comma_when_available() {
        let Some(binary) = resolve_vale_binary(None, std::env::var_os("PATH").as_deref()) else {
            return;
        };
        let dir = test_temp_dir("vale-integration");
        ensure_default_files(&dir).unwrap();

        let text = "😀 I like apples, pears and bananas.";
        let diagnostics = lint(&dir, text, "vale/default-uk.ini", binary.to_str()).unwrap();
        let oxford = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.rule.as_deref() == Some("LocalProof.OxfordComma"))
            .expect("expected LocalProof.OxfordComma diagnostic");

        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&units[oxford.start..oxford.end]).unwrap(),
            "apples, pears and bananas"
        );
        assert_eq!(oxford.start, 10);
        assert_eq!(oxford.end, 35);
        assert!(
            oxford
                .suggestions
                .iter()
                .any(|suggestion| suggestion.replacement == "apples, pears, and bananas")
        );
        assert_eq!(oxford.source, DiagnosticSource::Vale);
        assert_eq!(oxford.category, Category::Punctuation);
    }

    #[test]
    fn list_active_styles_finds_localproof_and_extra_styles() {
        let dir = test_temp_dir("vale-styles");
        ensure_default_files(&dir).unwrap();
        fs::create_dir_all(dir.join("vale/styles/Google")).unwrap();
        fs::create_dir_all(dir.join("vale/styles/.hidden")).unwrap();

        assert_eq!(list_active_styles(&dir), vec!["Google", "LocalProof"]);
    }

    #[test]
    fn sync_styles_streams_output_and_refreshes_active_styles() {
        let dir = test_temp_dir("vale-sync");
        ensure_default_files(&dir).unwrap();
        let mock_bin = dir.join("mock-vale");
        fs::write(
            &mock_bin,
            "#!/bin/sh\necho 'Syncing packages...'\necho 'Installed Google' >&2\nmkdir -p styles/Google\n",
        )
        .unwrap();
        make_executable(&mock_bin);

        let streamed = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let sink = Arc::clone(&streamed);
        let result = sync_styles(&dir, mock_bin.to_str(), move |stream, line| {
            sink.lock()
                .unwrap()
                .push((stream.to_owned(), line.to_owned()));
        });

        assert!(result.ok, "{result:?}");
        assert_eq!(result.status.active_styles, vec!["Google", "LocalProof"]);
        let lines = streamed.lock().unwrap();
        assert!(lines.iter().any(|(s, l)| s == "stdout" && l == "Syncing packages..."));
        assert!(lines.iter().any(|(s, l)| s == "stderr" && l == "Installed Google"));
    }
}
