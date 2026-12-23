//! Opt-in readability evaluation against the configured local model.
//!
//! Run with:
//!   cargo test --manifest-path src-tauri/Cargo.toml --test readability_samples -- --ignored --nocapture
//!
//! The prompt is tuned only against E1-G3. The other five samples are reported
//! separately and must not be used for prompt tuning.

use std::path::{Path, PathBuf};
use std::time::Duration;

use local_proofread_lib::llm::client::{self, CancellationToken};
use local_proofread_lib::llm::json::{self, ReadabilityAssessment};
use local_proofread_lib::llm::prompts;
use local_proofread_lib::settings::{self, Mode, Provider, Settings};

struct Expected {
    level: String,
    score: i32,
}

fn samples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("samples")
        .join("readability")
}

fn read_expected(dir: &Path) -> Result<Vec<(String, Expected)>, String> {
    let csv = std::fs::read_to_string(dir.join("kagi.csv"))
        .map_err(|error| format!("couldn't read kagi.csv: {error}"))?;
    let mut rows = Vec::new();
    for line in csv.lines().skip(1) {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.split(',');
        let name = parts.next().unwrap_or_default().trim();
        let level = parts.next().unwrap_or_default().trim();
        let score = parts
            .next()
            .unwrap_or_default()
            .trim()
            .parse::<i32>()
            .map_err(|error| format!("bad score in kagi.csv for {name}: {error}"))?;
        if !name.is_empty() {
            rows.push((
                name.to_owned(),
                Expected {
                    level: level.to_owned(),
                    score,
                },
            ));
        }
    }
    Ok(rows)
}

fn target_for_mode(settings: &Settings, mode: Mode) -> Option<(Provider, String, Mode)> {
    let config = match mode {
        Mode::Basic => return None,
        Mode::Standard => &settings.modes.standard,
        Mode::Best => &settings.modes.best,
    };
    let model = config.model.trim();
    if model.is_empty() {
        return None;
    }
    let provider = Provider::find(&settings.providers, &config.provider)?.clone();
    Some((provider, model.to_owned(), mode))
}

fn configured_target(settings: &Settings) -> Result<(Provider, String, Mode), String> {
    for mode in [settings.active_mode, Mode::Best, Mode::Standard] {
        if let Some(target) = target_for_mode(settings, mode) {
            return Ok(target);
        }
    }
    Err(
        "no Standard or Best model is configured; set one in ~/.config/local-proofread/settings.json"
            .to_owned(),
    )
}

fn assess(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    text: &str,
) -> Result<ReadabilityAssessment, String> {
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let cancel = CancellationToken::new();
    let outcome = tauri::async_runtime::block_on(client::stream_json_chat(
        provider,
        model,
        &prompts::build_readability_system_prompt(),
        &prompts::build_user_message(text),
        0.0,
        timeout,
        &cancel,
        "readability",
        &prompts::readability_response_schema(),
        |_| {},
    ))
    .map_err(|error| error.to_string())?;
    json::parse_readability(&outcome.cleanup.text)
        .map_err(|error| format!("couldn't parse readability JSON: {error}"))
}

fn is_tuning_sample(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 2
        && matches!(bytes[0], b'E' | b'M' | b'H' | b'C' | b'G')
        && matches!(bytes[1], b'1' | b'2' | b'3')
}

#[test]
#[ignore = "requires a configured local LLM model; run with --ignored --nocapture"]
fn readability_samples_against_configured_model() {
    let config_dir = settings::config_dir().expect("config dir");
    let settings = settings::load_settings(&config_dir).expect("settings");
    let (provider, model, mode) = configured_target(&settings).expect("configured model");
    let dir = samples_dir();
    let expected_rows = read_expected(&dir).expect("kagi.csv");

    println!(
        "Readability samples using provider {} model {} mode {:?}",
        provider.id, model, mode
    );

    let mut tuning = Vec::new();
    let mut held_out = Vec::new();

    for (name, expected) in &expected_rows {
        let path = dir.join(format!("{name}.txt"));
        let result = match std::fs::read_to_string(&path) {
            Ok(text) => assess(&provider, &model, &settings, &text),
            Err(error) => Err(format!("couldn't read {}: {error}", path.display())),
        };
        let is_tuning = is_tuning_sample(name);
        if is_tuning {
            tuning.push((name.as_str(), expected, result));
        } else {
            held_out.push((name.as_str(), expected, result));
        }
    }

    fn report(label: &str, rows: &[(&str, &Expected, Result<ReadabilityAssessment, String>)]) {
        println!("\n{label} ({} samples)", rows.len());
        let mut level_hits = 0usize;
        let mut score_errors = Vec::new();
        let mut failures = 0usize;
        for (name, expected, result) in rows {
            match result {
                Ok(actual) => {
                    let level_match = actual.level == expected.level;
                    if level_match {
                        level_hits += 1;
                    }
                    let delta = i32::from(actual.score) - expected.score;
                    score_errors.push(delta.abs());
                    println!(
                        "{name:<8} expected {:<10} {:>3} | actual {:<10} {:>3} | level {} | score {:+}",
                        expected.level,
                        expected.score,
                        actual.level,
                        actual.score,
                        if level_match { "ok" } else { "MISS" },
                        delta
                    );
                }
                Err(error) => {
                    failures += 1;
                    println!(
                        "{name:<8} expected {:<10} {:>3} | actual ERROR: {error}",
                        expected.level, expected.score
                    );
                }
            }
        }
        let mean_abs = if score_errors.is_empty() {
            0.0
        } else {
            score_errors.iter().sum::<i32>() as f64 / score_errors.len() as f64
        };
        println!(
            "{label}: level {level_hits}/{} matched, mean absolute score error {:.1}, failures {}",
            rows.len(),
            mean_abs,
            failures
        );
    }

    report("Tuning set (E1-G3)", &tuning);
    report("Held-out set (other five)", &held_out);
}
