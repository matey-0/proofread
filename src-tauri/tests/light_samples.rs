//! Opt-in Light-level proofreading check against the configured local model.
//!
//! Run with:
//!   cargo test --manifest-path src-tauri/Cargo.toml --test light_samples -- --ignored --nocapture

use std::time::Duration;

use proofread_lib::llm::client::{self, CancellationToken};
use proofread_lib::llm::prompts;
use proofread_lib::settings::{self, Provider, Settings};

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

fn configured_target(settings: &Settings) -> Result<(Provider, String), String> {
    let model = settings.model.trim();
    if model.is_empty() {
        return Err(
            "no model is configured; set one in ~/.config/proofread/settings.json".to_owned(),
        );
    }
    let provider = Provider::find(&settings.providers, &settings.provider)
        .cloned()
        .ok_or_else(|| {
            format!(
                "provider {:?} is not configured; update ~/.config/proofread/settings.json",
                settings.provider
            )
        })?;
    Ok((provider, model.to_owned()))
}

fn proofread(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    text: &str,
) -> Result<String, String> {
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    let cancel = CancellationToken::new();
    let system_prompt = prompts::build_system_prompt("", false, text, &[]);
    let user_message = prompts::build_user_message(text);
    let outcome = tauri::async_runtime::block_on(client::stream_chat(
        provider,
        model,
        &system_prompt,
        &user_message,
        prompts::PROOFREAD_TEMPERATURE,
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
    let (provider, model) = configured_target(&settings).expect("configured model");

    println!(
        "Light cases using provider {} model {}",
        provider.id, model
    );

    let mut failures = Vec::new();

    for case in TYPO_CASES {
        match proofread(&provider, &model, &settings, case.input) {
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
        match proofread(&provider, &model, &settings, text) {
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
