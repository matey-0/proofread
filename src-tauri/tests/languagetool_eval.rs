//! Opt-in live evaluation harness for a self-hosted LanguageTool server
//! (default `http://localhost:8010`, `language=en-GB`).
//!
//! Run with a local LanguageTool server running (e.g.
//! `podman run --rm -p 8010:8010 erikvl87/languagetool`):
//!   cargo test --manifest-path src-tauri/Cargo.toml --test languagetool_eval -- --ignored --nocapture
//!
//! Override URL via `LANGUAGETOOL_URL` (public cloud hosts are blocked).

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use proofread_lib::diff;
use proofread_lib::lint::languagetool;
use proofread_lib::lint::{Category, DiagnosticSource, lint_text};
use proofread_lib::llm::decision;
use proofread_lib::settings::{self, Settings};

#[test]
#[ignore = "requires a running local LanguageTool server (default http://localhost:8010)"]
fn evaluate_local_languagetool_on_confusables_and_eval_samples() {
    let base_url = std::env::var("LANGUAGETOOL_URL")
        .unwrap_or_else(|_| languagetool::DEFAULT_LANGUAGETOOL_URL.to_owned());
    let timeout = Duration::from_secs(15);

    let probe = tauri::async_runtime::block_on(languagetool::probe_endpoint(&base_url, timeout));
    assert!(
        probe.ok,
        "LanguageTool probe failed at {base_url}: {:?}",
        probe.explanation
    );
    println!(
        "Connected to {} (ngrams_active={:?}) in {} ms",
        probe.software.as_deref().unwrap_or("LanguageTool"),
        probe.ngrams_active,
        probe.elapsed_ms.unwrap_or(0)
    );

    // 1. Targeted real-word confusables and grammar gaps that Harper misses.
    let confusables = [
        ("meat-meet", "We will meat at noon tomorrow.", "meet"),
        (
            "brakes-breaks",
            "Don't forget to put on the breaks before the corner.",
            "brakes",
        ),
        (
            "principle-principal",
            "It is a matter of principal that we tell the truth.",
            "principle",
        ),
        (
            "complement-compliment",
            "That dry white wine is a lovely compliment to the fish.",
            "complement",
        ),
        (
            "it-ve",
            "I think it’ve been waiting there for hours.",
            "it's",
        ),
        (
            "missing-word",
            "She went to shop buy some bread.",
            "to",
        ),
    ];

    println!("\n=== Confusables & grammar gaps ===");
    let mut caught = 0usize;
    for (id, text, expected_hint) in confusables {
        let diags = tauri::async_runtime::block_on(languagetool::lint(
            &base_url,
            text,
            &[],
            timeout,
        ))
        .unwrap();
        let substantive: Vec<_> = diags
            .iter()
            .filter(|d| matches!(d.category, Category::Spelling | Category::Grammar))
            .collect();
        let hit = !substantive.is_empty();
        if hit {
            caught += 1;
        }
        println!(
            "  [{:4}] {:22} ({} substantive, expected~{:?}): {:?}",
            if hit { "HIT" } else { "MISS" },
            id,
            substantive.len(),
            expected_hint,
            substantive
                .iter()
                .map(|d| (
                    d.rule.as_deref().unwrap_or(""),
                    d.suggestions
                        .first()
                        .map(|s| s.replacement.as_str())
                        .unwrap_or(""),
                    d.message.as_str()
                ))
                .collect::<Vec<_>>()
        );
    }
    println!("Confusables caught: {caught}/{}", confusables.len());

    // 2. Compare Harper-only vs Harper+LanguageTool disagreements on Stage 7 baseline long samples.
    let config_dir = settings::config_dir().unwrap();
    let dict = proofread_lib::lint::dictionary::load_dictionary(&config_dir).unwrap_or_default();
    let mut harper_only_settings = Settings::default();
    harper_only_settings.enable_harper = true;
    harper_only_settings.enable_vale = false;

    let eval_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("samples/eval");
    let out_dir = eval_dir.join("out/stage7-long");

    println!("\n=== Stage 7 long samples: LanguageTool substantive findings & disagreements ===");
    for case in ["aif", "cheese", "gadfly", "spoon", "essay"] {
        let orig = fs::read_to_string(eval_dir.join(format!("{case}.txt"))).unwrap();
        let t0 = Instant::now();
        let lt_diags = tauri::async_runtime::block_on(languagetool::lint(
            &base_url,
            &orig,
            &dict,
            timeout,
        ))
        .unwrap();
        let elapsed_ms = t0.elapsed().as_millis();
        let substantive_lt = lt_diags
            .iter()
            .filter(|d| matches!(d.category, Category::Spelling | Category::Grammar))
            .count();

        let raw_path = out_dir.join(format!("{case}.run1.txt"));
        if !raw_path.exists() {
            println!(
                "  {case}.txt: {} total LT ({substantive_lt} substantive) in {elapsed_ms} ms [no Stage 7 output]",
                lt_diags.len()
            );
            continue;
        }
        let corr = fs::read_to_string(&raw_path).unwrap();
        let mut combined_diags = lint_text(&config_dir, &orig, &harper_only_settings).diagnostics;
        combined_diags.extend(lt_diags.clone());
        combined_diags.sort_by_key(|d| (d.start, d.end));

        let diff_result = diff::diff_corrections(&orig, &corr, &combined_diags);
        let disagreements =
            decision::select_disagreements(&orig, &diff_result, &combined_diags, &dict);
        let lt_disagreements = disagreements
            .iter()
            .filter(|d| d.item.linter_source == "LanguageTool")
            .count();
        println!(
            "  {case}.txt: {} total LT ({substantive_lt} substantive) in {elapsed_ms} ms | {} total disagreements ({lt_disagreements} from LanguageTool)",
            lt_diags.len(),
            disagreements.len()
        );
        for d in disagreements
            .iter()
            .filter(|d| d.item.linter_source == "LanguageTool")
            .take(10)
        {
            println!(
                "    [LT] {} ({:?}) -> {:?}",
                d.id, d.item.linter_note, d.item.linter_sentence
            );
        }
        assert!(
            lt_diags
                .iter()
                .all(|d| d.source == DiagnosticSource::LanguageTool)
        );
    }
}
