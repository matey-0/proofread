//! Opt-in evaluation runner over `samples/eval/` using the real proofreading
//! pipeline (lint, chunked LLM rewrite with retries, diff and verification).
//!
//! Run with:
//!   cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture
//!
//! Every case is run three times and every run's output is written to a file
//! (default `samples/eval/out/`; override with `PROOFREAD_EVAL_OUT_DIR`). The
//! generated `report.md` records short-case pass/fail and long-case metrics:
//! sentences changed, overlap with the optional `.kagi.txt` reference,
//! paragraph breaks lost and wall-clock time. Short cases always run with an
//! empty user context; set `PROOFREAD_EVAL_SHORT_ONLY=1` to skip the long cases.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use proofread_lib::commands::{ProofreadFailure, ProofreadResult, proofread_text};
use proofread_lib::eval::{compare_sentences, evaluate_long_case};
use proofread_lib::llm::client::CancellationToken;
use proofread_lib::settings::{self, Provider, Settings};

const RUNS_PER_CASE: usize = 3;

enum Expectation {
    Exact(&'static str),
    ContainsAll(&'static [&'static str]),
}

impl Expectation {
    fn matches(&self, actual: &str) -> bool {
        match self {
            Expectation::Exact(expected) => actual == *expected,
            Expectation::ContainsAll(parts) => parts.iter().all(|part| actual.contains(part)),
        }
    }

    fn describe(&self) -> String {
        match self {
            Expectation::Exact(expected) => format!("exact {}", md_inline(expected)),
            Expectation::ContainsAll(parts) => {
                let parts: Vec<String> = parts.iter().map(|part| md_inline(part)).collect();
                format!("contains {}", parts.join(", "))
            }
        }
    }
}

struct ShortCase {
    id: &'static str,
    input: &'static str,
    expectation: Expectation,
}

const SHORT_CASES: &[ShortCase] = &[
    ShortCase {
        id: "tiths-sentence",
        input: "tiths is a sentence.",
        expectation: Expectation::Exact("This is a sentence."),
    },
    ShortCase {
        id: "tiths-sentince",
        input: "tiths is a sentince",
        expectation: Expectation::Exact("This is a sentence."),
    },
    ShortCase {
        id: "big-teset",
        input: "big teset i ama curious if this works well or not",
        expectation: Expectation::ContainsAll(&["Big test", "I am"]),
    },
    ShortCase {
        id: "meat-noon",
        input: "We will meat at noon tomorrow",
        expectation: Expectation::Exact("We will meet at noon tomorrow."),
    },
    ShortCase {
        id: "apples-pears-plums",
        input: "We bought apples, pears, plums.",
        expectation: Expectation::Exact("We bought apples, pears, plums."),
    },
    ShortCase {
        id: "no-fuss",
        input: "No fuss. No drama. Just the work.",
        expectation: Expectation::Exact("No fuss. No drama. Just the work."),
    },
];

struct RunRecord {
    run: usize,
    wall_ms: u64,
    result: Result<ProofreadResult, ProofreadFailure>,
    output_file: String,
}

struct LongCase {
    id: String,
    path: PathBuf,
    reference: Option<PathBuf>,
}

struct LongCaseReport {
    case: LongCase,
    original: String,
    reference_text: Option<String>,
    runs: Vec<RunRecord>,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn eval_dir() -> PathBuf {
    repo_root().join("samples").join("eval")
}

fn output_dir() -> PathBuf {
    std::env::var_os("PROOFREAD_EVAL_OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| eval_dir().join("out"))
}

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

fn long_cases(dir: &Path) -> Result<Vec<LongCase>, String> {
    let entries =
        fs::read_dir(dir).map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
    let mut sources: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            name.ends_with(".txt") && !name.contains(".kagi")
        })
        .collect();
    sources.sort();

    Ok(sources
        .into_iter()
        .map(|path| {
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
                .to_owned();
            let kagi2 = dir.join(format!("{id}.kagi2.txt"));
            let kagi1 = dir.join(format!("{id}.kagi.txt"));
            let reference = if kagi2.is_file() {
                Some(kagi2)
            } else if kagi1.is_file() {
                Some(kagi1)
            } else {
                None
            };
            LongCase {
                id,
                path,
                reference,
            }
        })
        .collect())
}

fn write_run_output(
    out_dir: &Path,
    case_id: &str,
    run: usize,
    result: &Result<ProofreadResult, ProofreadFailure>,
) -> Result<String, String> {
    let output_name = format!("{case_id}.run{run}.txt");
    let error_name = format!("{case_id}.run{run}.error.txt");
    let output_path = out_dir.join(&output_name);
    let error_path = out_dir.join(&error_name);
    match result {
        Ok(result) => {
            fs::write(&output_path, &result.corrected)
                .map_err(|error| format!("couldn't write {}: {error}", output_path.display()))?;
            if error_path.exists() {
                let _ = fs::remove_file(&error_path);
            }
            Ok(output_name)
        }
        Err(error) => {
            if output_path.exists() {
                let _ = fs::remove_file(&output_path);
            }
            fs::write(&error_path, format!("{error}\n"))
                .map_err(|error| format!("couldn't write {}: {error}", error_path.display()))?;
            Ok(error_name)
        }
    }
}

fn run_case(
    out_dir: &Path,
    case_id: &str,
    provider: &Provider,
    model: &str,
    settings: &Settings,
    input: &str,
) -> Vec<RunRecord> {
    let mut records = Vec::with_capacity(RUNS_PER_CASE);
    for run in 1..=RUNS_PER_CASE {
        print!("  {case_id} run {run}/{RUNS_PER_CASE} ... ");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let cancel = CancellationToken::new();
        let started = Instant::now();
        let result = tauri::async_runtime::block_on(proofread_text(
            provider,
            model,
            settings,
            input,
            run as u32,
            &cancel,
            &mut |_| {},
        ));
        let wall_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let output_file = write_run_output(out_dir, case_id, run, &result)
            .unwrap_or_else(|error| panic!("{error}"));
        match &result {
            Ok(_) => println!("ok in {}", format_seconds(wall_ms)),
            Err(error) => println!("ERROR in {}: {error}", format_seconds(wall_ms)),
        }
        records.push(RunRecord {
            run,
            wall_ms,
            result,
            output_file,
        });
    }
    records
}

fn format_seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

fn seconds_value(ms: u64) -> f64 {
    ms as f64 / 1000.0
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

fn longest_backtick_run(text: &str) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for ch in text.chars() {
        if ch == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

fn md_inline(text: &str) -> String {
    if text.is_empty() {
        return "(empty)".to_owned();
    }
    let escaped = text
        .replace("\r\n", "\\n")
        .replace('\n', "\\n")
        .replace('|', "\\|");
    let fence = "`".repeat(longest_backtick_run(&escaped) + 1);
    let pad = if escaped.starts_with('`') || escaped.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{escaped}{pad}{fence}")
}

fn percent(part: usize, total: usize) -> String {
    if total == 0 {
        "n/a".to_owned()
    } else {
        format!("{:.1}%", part as f64 * 100.0 / total as f64)
    }
}

fn overlap_cell(overlap: proofread_lib::eval::ReferenceOverlap) -> String {
    let shared = overlap.shared;
    let of_reference = percent(shared, overlap.reference_changed);
    let of_model = percent(shared, overlap.model_changed);
    format!(
        "{}/{} ({of_reference} of Kagi, {of_model} of model)",
        shared, overlap.reference_changed
    )
}

fn average(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

fn short_run_cell(expectation: &Expectation, record: &RunRecord) -> String {
    match &record.result {
        Ok(result) => {
            let verdict = if expectation.matches(&result.corrected) {
                "PASS"
            } else {
                "FAIL"
            };
            format!("{verdict} {}", md_inline(&result.corrected))
        }
        Err(error) => format!("ERROR {}", md_inline(&error.to_string())),
    }
}

fn append_run_notes(report: &mut String, runs: &[RunRecord]) {
    for run in runs {
        let Ok(result) = &run.result else {
            continue;
        };
        let mut notes = Vec::new();
        if let Some(warning) = &result.warning {
            notes.push(format!("pipeline warning {}", md_inline(warning)));
        }
        let new_lint: Vec<String> = result
            .diff
            .corrections
            .iter()
            .flat_map(|correction| correction.warnings.iter().cloned())
            .collect();
        if !new_lint.is_empty() {
            notes.push(format!(
                "new linter warnings {}",
                md_inline(&new_lint.join(" | "))
            ));
        }
        if !notes.is_empty() {
            let _ = writeln!(report, "- Run {}: {}", run.run, notes.join("; "));
        }
    }
}

fn context_label(context: &str) -> String {
    if context.trim().is_empty() {
        "(empty)".to_owned()
    } else {
        md_inline(context)
    }
}

fn build_report(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    short_settings: &Settings,
    short_reports: &[(&ShortCase, Vec<RunRecord>)],
    long_reports: &[LongCaseReport],
) -> String {
    let mut report = String::new();
    let _ = writeln!(report, "# Evaluation report\n");
    let _ = writeln!(report, "- Provider: {}", md_inline(&provider.id));
    let _ = writeln!(report, "- Model: {}", md_inline(model));
    let _ = writeln!(
        report,
        "- Short-case context: {}",
        context_label(&short_settings.context)
    );
    let _ = writeln!(
        report,
        "- Long-case context: {}",
        context_label(&settings.context)
    );
    let _ = writeln!(
        report,
        "- Linters: Harper {}, Vale {}",
        on_off(settings.enable_harper),
        on_off(settings.enable_vale)
    );
    let _ = writeln!(
        report,
        "- Grounding: {}",
        on_off(settings.ground_with_linters)
    );
    let _ = writeln!(
        report,
        "- Optional decision check: not run (it never changes the corrected text)."
    );
    let _ = writeln!(
        report,
        "- Outputs: each run is written beside this report as `<case>.run<N>.txt` (failed runs use `.error.txt`)."
    );
    let _ = writeln!(
        report,
        "- Command: `cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture`\n"
    );

    let _ = writeln!(report, "## Short cases\n");
    let _ = writeln!(
        report,
        "| Case | Input | Expected | Run 1 | Run 2 | Run 3 | Passed |"
    );
    let _ = writeln!(report, "| --- | --- | --- | --- | --- | --- | --- |");
    for (case, runs) in short_reports {
        let passed = runs
            .iter()
            .filter(|record| match &record.result {
                Ok(result) => case.expectation.matches(&result.corrected),
                Err(_) => false,
            })
            .count();
        let cells: Vec<String> = (1..=RUNS_PER_CASE)
            .map(|run_number| {
                runs.iter()
                    .find(|record| record.run == run_number)
                    .map(|record| short_run_cell(&case.expectation, record))
                    .unwrap_or_else(|| "missing".to_owned())
            })
            .collect();
        let _ = writeln!(
            report,
            "| {} | {} | {} | {} | {} | {} | {}/{} |",
            md_inline(case.id),
            md_inline(case.input),
            case.expectation.describe(),
            cells[0],
            cells[1],
            cells[2],
            passed,
            RUNS_PER_CASE
        );
    }
    let _ = writeln!(report);
    for (_, runs) in short_reports {
        append_run_notes(&mut report, runs);
    }

    let _ = writeln!(report, "## Long cases\n");
    for long in long_reports {
        let file_name = long
            .case
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let original_chars = long.original.chars().count();
        let original_words = long.original.split_whitespace().count();
        let base = evaluate_long_case(&long.original, &long.original, None);
        let _ = writeln!(report, "### `{}`\n", file_name);
        let _ = writeln!(
            report,
            "Input: {original_chars} chars, {original_words} words, {} sentences, {} paragraphs.",
            base.sentences.original_sentences, base.paragraphs.original
        );
        let reference_changes = long
            .reference_text
            .as_deref()
            .map(|text| compare_sentences(&long.original, text).changed_count());
        match (&long.case.reference, reference_changes) {
            (Some(path), Some(changed)) => {
                let reference_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                let _ = writeln!(
                    report,
                    "Reference: `{}` (reference only, not an answer key; {}/{} original sentences changed by Kagi).\n",
                    reference_name, changed, base.sentences.original_sentences
                );
            }
            _ => {
                let _ = writeln!(
                    report,
                    "Reference: none (no `{}.kagi.txt` beside the input).\n",
                    long.case.id
                );
            }
        }

        let _ = writeln!(
            report,
            "| Run | Sentences changed | Overlap with Kagi | Paragraph breaks lost | Corrections | Time | Output |"
        );
        let _ = writeln!(report, "| --- | --- | --- | --- | --- | --- | --- |");

        let mut ok_runs = Vec::new();
        for record in &long.runs {
            match &record.result {
                Ok(result) => {
                    let metrics = evaluate_long_case(
                        &long.original,
                        &result.corrected,
                        long.reference_text.as_deref(),
                    );
                    let sentence_cell = if metrics.sentences.candidate_sentences
                        == metrics.sentences.original_sentences
                    {
                        format!(
                            "{}/{}",
                            metrics.sentences.changed_count(),
                            metrics.sentences.original_sentences
                        )
                    } else {
                        format!(
                            "{}/{} (corrected: {} sentences)",
                            metrics.sentences.changed_count(),
                            metrics.sentences.original_sentences,
                            metrics.sentences.candidate_sentences
                        )
                    };
                    let overlap_cell = metrics
                        .reference_overlap()
                        .map(overlap_cell)
                        .unwrap_or_else(|| "n/a".to_owned());
                    let paragraph_cell = format!(
                        "{} ({} -> {} paragraphs)",
                        metrics.paragraphs.lost,
                        metrics.paragraphs.original,
                        metrics.paragraphs.corrected
                    );
                    let _ = writeln!(
                        report,
                        "| {} | {} | {} | {} | {} | {} | {} |",
                        record.run,
                        sentence_cell,
                        overlap_cell,
                        paragraph_cell,
                        result.diff.corrections.len(),
                        format_seconds(record.wall_ms),
                        md_inline(&record.output_file)
                    );
                    ok_runs.push((record, metrics));
                }
                Err(error) => {
                    let _ = writeln!(
                        report,
                        "| {} | ERROR {} | n/a | n/a | n/a | {} | {} |",
                        record.run,
                        md_inline(&error.to_string()),
                        format_seconds(record.wall_ms),
                        md_inline(&record.output_file)
                    );
                }
            }
        }
        let _ = writeln!(report);

        if ok_runs.is_empty() {
            let _ = writeln!(report, "Summary: all {RUNS_PER_CASE} runs failed.");
        } else {
            let changed: Vec<usize> = ok_runs
                .iter()
                .map(|(_, metrics)| metrics.sentences.changed_count())
                .collect();
            let correcteds: Vec<usize> = ok_runs
                .iter()
                .map(|(_, metrics)| metrics.paragraphs.corrected)
                .collect();
            let lost: Vec<usize> = ok_runs
                .iter()
                .map(|(_, metrics)| metrics.paragraphs.lost)
                .collect();
            let wall_seconds: Vec<f64> = ok_runs
                .iter()
                .map(|(record, _)| seconds_value(record.wall_ms))
                .collect();
            let corrections: Vec<usize> = ok_runs
                .iter()
                .map(|(record, _)| match &record.result {
                    Ok(result) => result.diff.corrections.len(),
                    Err(_) => 0,
                })
                .collect();

            let _ = write!(
                report,
                "Summary over {} successful run(s): sentences changed avg {:.1} (min {}, max {}) of {}",
                ok_runs.len(),
                average(
                    &changed
                        .iter()
                        .map(|&value| value as f64)
                        .collect::<Vec<_>>()
                ),
                changed.iter().min().copied().unwrap_or(0),
                changed.iter().max().copied().unwrap_or(0),
                base.sentences.original_sentences
            );
            if let Some(reference_changed) = reference_changes {
                let shared: Vec<usize> = ok_runs
                    .iter()
                    .filter_map(|(_, metrics)| {
                        metrics.reference_overlap().map(|overlap| overlap.shared)
                    })
                    .collect();
                let model_changed: Vec<usize> = ok_runs
                    .iter()
                    .filter_map(|(_, metrics)| {
                        metrics
                            .reference_overlap()
                            .map(|overlap| overlap.model_changed)
                    })
                    .collect();
                let shared_avg =
                    average(&shared.iter().map(|&value| value as f64).collect::<Vec<_>>());
                let model_pct = average(
                    &shared
                        .iter()
                        .zip(model_changed.iter())
                        .filter_map(|(&part, &total)| {
                            (total > 0).then_some(part as f64 * 100.0 / total as f64)
                        })
                        .collect::<Vec<_>>(),
                );
                let reference_pct = if reference_changed == 0 {
                    "n/a".to_owned()
                } else {
                    format!("{:.1}%", shared_avg * 100.0 / reference_changed as f64)
                };
                let _ = write!(
                    report,
                    "; overlap with Kagi avg {shared_avg:.1}/{reference_changed} ({reference_pct} of Kagi"
                );
                if shared
                    .iter()
                    .zip(model_changed.iter())
                    .any(|(_, total)| *total > 0)
                {
                    let _ = write!(report, ", {model_pct:.1}% of model changes");
                }
                let _ = write!(report, ")");
            }
            let _ = write!(
                report,
                "; paragraph breaks lost max {} (corrected paragraphs avg {:.1}); time avg {:.1} s (min {:.1} s, max {:.1} s); corrections avg {:.1}",
                lost.iter().max().copied().unwrap_or(0),
                average(
                    &correcteds
                        .iter()
                        .map(|&value| value as f64)
                        .collect::<Vec<_>>()
                ),
                average(&wall_seconds),
                wall_seconds.iter().copied().fold(f64::INFINITY, f64::min),
                wall_seconds
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max),
                average(
                    &corrections
                        .iter()
                        .map(|&value| value as f64)
                        .collect::<Vec<_>>()
                ),
            );
            let _ = writeln!(report, ".\n");
        }
        append_run_notes(&mut report, &long.runs);
        let _ = writeln!(report);
    }
    report
}

#[test]
#[ignore = "requires a configured local LLM and runs 3 times per case; run with --ignored --nocapture"]
fn eval_samples_through_real_pipeline() {
    let config_dir = settings::config_dir().expect("config dir");
    let settings = settings::load_settings(&config_dir).expect("settings");
    let (provider, model) = configured_target(&settings).expect("configured model");
    let out_dir = output_dir();
    fs::create_dir_all(&out_dir)
        .unwrap_or_else(|error| panic!("couldn't create {}: {error}", out_dir.display()));

    let mut short_settings = settings.clone();
    short_settings.context.clear();
    let short_only = std::env::var_os("PROOFREAD_EVAL_SHORT_ONLY").is_some();

    println!(
        "Eval using provider {:?} model {:?}; short-case context empty, long-case context {:?}; outputs in {}{}",
        provider.id,
        model,
        settings.context,
        out_dir.display(),
        if short_only { " (short cases only)" } else { "" }
    );

    let mut short_reports = Vec::new();
    for case in SHORT_CASES {
        let runs = run_case(
            &out_dir,
            case.id,
            &provider,
            &model,
            &short_settings,
            case.input,
        );
        short_reports.push((case, runs));
    }

    let mut long_reports = Vec::new();
    if !short_only {
        for case in long_cases(&eval_dir()).expect("read samples/eval") {
            let original = fs::read_to_string(&case.path)
                .unwrap_or_else(|error| panic!("couldn't read {}: {error}", case.path.display()));
            let reference_text = case.reference.as_ref().map(|path| {
                fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("couldn't read {}: {error}", path.display()))
            });
            let runs = run_case(&out_dir, &case.id, &provider, &model, &settings, &original);
            long_reports.push(LongCaseReport {
                case,
                original,
                reference_text,
                runs,
            });
        }
    }

    let report = build_report(
        &provider,
        &model,
        &settings,
        &short_settings,
        &short_reports,
        &long_reports,
    );
    let report_path = out_dir.join("report.md");
    fs::write(&report_path, &report)
        .unwrap_or_else(|error| panic!("couldn't write {}: {error}", report_path.display()));
    print!("{report}");

    let mut errors = Vec::new();
    for (case, runs) in &short_reports {
        for run in runs {
            if let Err(error) = &run.result {
                errors.push(format!("short {} run {}: {error}", case.id, run.run));
            }
        }
    }
    for long in &long_reports {
        for run in &long.runs {
            if let Err(error) = &run.result {
                errors.push(format!("long {} run {}: {error}", long.case.id, run.run));
            }
        }
    }
    assert!(
        errors.is_empty(),
        "{} evaluation run(s) failed:\n{}",
        errors.len(),
        errors.join("\n")
    );
}
