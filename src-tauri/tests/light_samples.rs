//! Opt-in Light-level proofreading check against the configured local model.
//!
//! Run with:
//!   cargo test --manifest-path src-tauri/Cargo.toml --test light_samples -- --ignored --nocapture

use std::time::Duration;

use proofread_lib::llm::client::{self, CancellationToken};
use proofread_lib::llm::prompts;
use proofread_lib::presets::{CorrectionLevel, Preset};
use proofread_lib::settings::{self, Mode, Provider, Settings};

struct TypoCase {
    input: &'static str,
    expected: &'static str,
}

const TYPO_CASES: &[TypoCase] = &[
    TypoCase {
        input: "teh quick brown fox jumped over the lazy dog",
        expected: "The quick brown fox jumped over the lazy dog.",
    },
    TypoCase {
        input: "I recieve a letter yesterday and forgot to reply",
        expected: "I received a letter yesterday and forgot to reply.",
    },
    TypoCase {
        input: "We will meat at noon to discuss the budget",
        expected: "We will meet at noon to discuss the budget.",
    },
    TypoCase {
        input: "After the meeting we went home",
        expected: "After the meeting, we went home.",
    },
    TypoCase {
        input: "the river flows south through the valley.",
        expected: "The river flows south through the valley.",
    },
];

const STYLISH_CASES: &[&str] = &[
    "A city at night. Neon, rain, and the low hum of traffic.",
    "She packed books, papers, photographs, spare socks.",
    "She wanted one thing—silence.",
    "Every day, the same bench. The same river. The same silence.",
];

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
        "no Standard or Best model is configured; set one in ~/.config/proofread/settings.json"
            .to_owned(),
    )
}

fn light_preset() -> Preset {
    let mut preset = Preset::default();
    preset.correction_level = CorrectionLevel::Light;
    preset.context.clear();
    preset.ground_with_linters = false;
    preset
}

fn proofread(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    preset: &Preset,
    text: &str,
) -> Result<String, String> {
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let cancel = CancellationToken::new();
    let system_prompt = prompts::build_system_prompt(preset, text, &[]);
    let user_message = prompts::build_user_message(text);
    let outcome = tauri::async_runtime::block_on(client::stream_chat(
        provider,
        model,
        &system_prompt,
        &user_message,
        prompts::temperature_for(preset),
        timeout,
        &cancel,
        |_| {},
    ))
    .map_err(|error| error.to_string())?;
    Ok(outcome.cleanup.text.trim().to_owned())
}

#[test]
#[ignore = "requires a configured local LLM model; run with --ignored --nocapture"]
fn light_fixes_typos_and_leaves_stylish_text_unchanged() {
    let config_dir = settings::config_dir().expect("config dir");
    let settings = settings::load_settings(&config_dir).expect("settings");
    let (provider, model, mode) = configured_target(&settings).expect("configured model");
    let preset = light_preset();

    println!(
        "Light cases using provider {} model {} mode {:?}",
        provider.id, model, mode
    );

    let mut failures = Vec::new();

    for case in TYPO_CASES {
        match proofread(&provider, &model, &settings, &preset, case.input) {
            Ok(actual) if actual == case.expected => {
                println!("ok typo     | {:?}", case.input);
            }
            Ok(actual) => {
                let message = format!(
                    "typo case failed\n  input:    {:?}\n  expected: {:?}\n  actual:   {:?}",
                    case.input, case.expected, actual
                );
                println!("FAIL typo   | {message}");
                failures.push(message);
            }
            Err(error) => {
                let message = format!(
                    "typo case errored\n  input:  {:?}\n  error:  {error}",
                    case.input
                );
                println!("FAIL typo   | {message}");
                failures.push(message);
            }
        }
    }

    for &text in STYLISH_CASES {
        match proofread(&provider, &model, &settings, &preset, text) {
            Ok(actual) if actual == text => {
                println!("ok stylish  | {text:?}");
            }
            Ok(actual) => {
                let message =
                    format!("stylish case changed\n  input:  {text:?}\n  actual: {actual:?}");
                println!("FAIL stylish| {message}");
                failures.push(message);
            }
            Err(error) => {
                let message = format!("stylish case errored\n  input: {text:?}\n  error: {error}");
                println!("FAIL stylish| {message}");
                failures.push(message);
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{} Light case(s) failed:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}
