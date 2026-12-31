//! Opt-in evaluation runner over `samples/eval/` using the real proofreading
//! pipeline (Stage A lint, Stage B chunked LLM rewrite with retries, Stage C
//! diff + Stage 5 guards, and Stage E verification).
//!
//! Run with:
//!   cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture
//!
//! Every case is run three times (override with `PROOFREAD_EVAL_RUNS`) and
//! every run writes both raw model output (`<case>.run<N>.txt`) and
//! post-Stage-5-guard output (`<case>.run<N>.guarded.txt`) to
//! `samples/eval/out/` (override with `PROOFREAD_EVAL_OUT_DIR`).
//!
//! Filters:
//! - `PROOFREAD_EVAL_SHORT_ONLY=1` skips long cases.
//! - `PROOFREAD_EVAL_LONG_ONLY=1` skips short cases.
//! - `PROOFREAD_EVAL_CASE=id1,id2` runs only matching short/long case ids.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use proofread_lib::commands::{ProofreadFailure, ProofreadResult, proofread_text};
use proofread_lib::diff::{CorrectionState, DiffResult, resolve_output};
use proofread_lib::eval::{compare_sentences, evaluate_long_case};
use proofread_lib::llm::client::CancellationToken;
use proofread_lib::settings::{self, Provider, Settings};

const DEFAULT_RUNS_PER_CASE: usize = 3;

enum Expectation {
    Exact(&'static str),
    ContainsAll(&'static [&'static str]),
    Checks {
        must_contain: &'static [&'static str],
        must_not_contain: &'static [&'static str],
        must_change: bool,
    },
}

impl Expectation {
    fn matches(&self, input: &str, actual: &str) -> bool {
        match self {
            Expectation::Exact(expected) => actual == *expected,
            Expectation::ContainsAll(parts) => parts.iter().all(|part| actual.contains(part)),
            Expectation::Checks {
                must_contain,
                must_not_contain,
                must_change,
            } => {
                if *must_change && actual == input {
                    return false;
                }
                let lower = actual.to_lowercase();
                must_contain.iter().all(|part| actual.contains(part))
                    && must_not_contain
                        .iter()
                        .all(|part| !lower.contains(&part.to_lowercase()))
            }
        }
    }

    fn describe(&self) -> String {
        match self {
            Expectation::Exact(expected) => format!("exact {}", md_inline(expected)),
            Expectation::ContainsAll(parts) => {
                let parts: Vec<String> = parts.iter().map(|part| md_inline(part)).collect();
                format!("contains {}", parts.join(", "))
            }
            Expectation::Checks {
                must_contain,
                must_not_contain,
                must_change,
            } => {
                let mut parts = Vec::new();
                if *must_change {
                    parts.push("changed".to_owned());
                }
                if !must_contain.is_empty() {
                    let list: Vec<String> = must_contain.iter().map(|p| md_inline(p)).collect();
                    parts.push(format!("contains {}", list.join(", ")));
                }
                if !must_not_contain.is_empty() {
                    let list: Vec<String> =
                        must_not_contain.iter().map(|p| md_inline(p)).collect();
                    parts.push(format!("forbids {}", list.join(", ")));
                }
                parts.join("; ")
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
    // Core Stage 1/2 short cases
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
    // Stage 3 false-positive linter traps
    ShortCase {
        id: "trap-not-very-good",
        input: "The early drafts were not very good, though they showed promise.",
        expectation: Expectation::Checks {
            must_contain: &["not very good"],
            must_not_contain: &["excellent"],
            must_change: false,
        },
    },
    ShortCase {
        id: "trap-noun-layout",
        input: "She designs the layout from scratch every month.",
        expectation: Expectation::Exact("She designs the layout from scratch every month."),
    },
    ShortCase {
        id: "trap-later-then",
        input: "The meeting adjourned, and a few hours later then moved online.",
        expectation: Expectation::Checks {
            must_contain: &[],
            must_not_contain: &["later than"],
            must_change: false,
        },
    },
    // Stage 3 protected spans
    ShortCase {
        id: "protected-quote-us",
        input: "The reviewer wrote, \"The color palette feels bold,\" before moving on.",
        expectation: Expectation::Checks {
            must_contain: &["color palette"],
            must_not_contain: &["colour palette"],
            must_change: false,
        },
    },
    ShortCase {
        id: "protected-url-number",
        input: "See https://example.org/v2/guide and pay £12.50 by 21 May 2026.",
        expectation: Expectation::Exact(
            "See https://example.org/v2/guide and pay £12.50 by 21 May 2026.",
        ),
    },
    // Stage 3 copy-edit recall (genuinely broken constructions)
    ShortCase {
        id: "repair-broken-parallel",
        input: "The report aims to cut costs, improving speed, and that quality stays high.",
        expectation: Expectation::Checks {
            must_contain: &["cut costs"],
            must_not_contain: &["and that quality stays high"],
            must_change: true,
        },
    },
    ShortCase {
        id: "repair-agreement",
        input: "The list of items on the table were missing its final page.",
        expectation: Expectation::Checks {
            must_contain: &["was missing"],
            must_not_contain: &["were missing"],
            must_change: true,
        },
    },
    // Stage 10 context-before / context-after / real-word confusable cases
    ShortCase {
        id: "context-before-tithes",
        input: "I just wanted to see if the proofreader can catch typos in a sentence. tithes is a sentincel.",
        expectation: Expectation::Exact(
            "I just wanted to see if the proofreader can catch typos in a sentence. This is a sentence.",
        ),
    },
    ShortCase {
        id: "context-after-tithes",
        input: "tithes is a sentincel. I just wanted to see if the proofreader can catch typos in a sentence.",
        expectation: Expectation::Exact(
            "This is a sentence. I just wanted to see if the proofreader can catch typos in a sentence.",
        ),
    },
    ShortCase {
        id: "context-after-breaks",
        input: "He stepped on the breaks too late. The car skidded straight through the red light.",
        expectation: Expectation::Checks {
            must_contain: &["brakes"],
            must_not_contain: &["breaks"],
            must_change: true,
        },
    },
];

#[derive(Debug, Clone, Copy, Default)]
struct GuardCounts {
    total: usize,
    applied: usize,
    protected: usize,
    guard_rejected: usize,
    info_warnings: usize,
}

fn post_guard_output(original: &str, diff: &DiffResult) -> String {
    let states: Vec<CorrectionState> = diff
        .corrections
        .iter()
        .map(|correction| {
            if correction.protected || correction.guard_rejected {
                CorrectionState::Rejected
            } else {
                CorrectionState::Pending
            }
        })
        .collect();
    resolve_output(original, &diff.corrections, &states)
}

fn guard_counts(diff: &DiffResult) -> GuardCounts {
    let mut counts = GuardCounts {
        total: diff.corrections.len(),
        ..GuardCounts::default()
    };
    for correction in &diff.corrections {
        if correction.protected {
            counts.protected += 1;
        }
        if correction.guard_rejected {
            counts.guard_rejected += 1;
        }
        if !correction.protected && !correction.guard_rejected {
            counts.applied += 1;
            if !correction.warnings.is_empty() {
                counts.info_warnings += 1;
            }
        }
    }
    counts
}

struct RunRecord {
    run: usize,
    wall_ms: u64,
    result: Result<ProofreadResult, ProofreadFailure>,
    guarded: Option<String>,
    output_file: String,
    guarded_file: Option<String>,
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

fn runs_per_case() -> usize {
    std::env::var("PROOFREAD_EVAL_RUNS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(DEFAULT_RUNS_PER_CASE)
}

fn case_filter() -> Option<BTreeSet<String>> {
    let raw = std::env::var("PROOFREAD_EVAL_CASE").ok()?;
    let set: BTreeSet<String> = raw
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if set.is_empty() { None } else { Some(set) }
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
    guarded: Option<&str>,
) -> Result<(String, Option<String>), String> {
    let output_name = format!("{case_id}.run{run}.txt");
    let guarded_name = format!("{case_id}.run{run}.guarded.txt");
    let error_name = format!("{case_id}.run{run}.error.txt");
    let output_path = out_dir.join(&output_name);
    let guarded_path = out_dir.join(&guarded_name);
    let error_path = out_dir.join(&error_name);
    match result {
        Ok(result) => {
            fs::write(&output_path, &result.corrected)
                .map_err(|error| format!("couldn't write {}: {error}", output_path.display()))?;
            if let Some(guarded_text) = guarded {
                fs::write(&guarded_path, guarded_text)
                    .map_err(|error| format!("couldn't write {}: {error}", guarded_path.display()))?;
            }
            if error_path.exists() {
                let _ = fs::remove_file(&error_path);
            }
            Ok((output_name, guarded.map(|_| guarded_name)))
        }
        Err(error) => {
            if output_path.exists() {
                let _ = fs::remove_file(&output_path);
            }
            if guarded_path.exists() {
                let _ = fs::remove_file(&guarded_path);
            }
            fs::write(&error_path, format!("{error}\n"))
                .map_err(|error| format!("couldn't write {}: {error}", error_path.display()))?;
            Ok((error_name, None))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_case(
    out_dir: &Path,
    case_id: &str,
    provider: &Provider,
    model: &str,
    settings: &Settings,
    input: &str,
    runs: usize,
) -> Vec<RunRecord> {
    let mut records = Vec::with_capacity(runs);
    for run in 1..=runs {
        print!("  {case_id} run {run}/{runs} ... ");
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
        let guarded = result
            .as_ref()
            .ok()
            .map(|res| post_guard_output(input, &res.diff));
        let (output_file, guarded_file) =
            write_run_output(out_dir, case_id, run, &result, guarded.as_deref())
                .unwrap_or_else(|error| panic!("{error}"));
        match &result {
            Ok(res) => {
                let counts = guard_counts(&res.diff);
                println!(
                    "ok in {} ({} corr: {} applied, {} prot, {} guard)",
                    format_seconds(wall_ms),
                    counts.total,
                    counts.applied,
                    counts.protected,
                    counts.guard_rejected
                );
            }
            Err(error) => println!("ERROR in {}: {error}", format_seconds(wall_ms)),
        }
        records.push(RunRecord {
            run,
            wall_ms,
            result,
            guarded,
            output_file,
            guarded_file,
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
        "{}/{} ({of_reference} Kagi, {of_model} model)",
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

fn short_run_cell(case: &ShortCase, record: &RunRecord) -> String {
    match &record.result {
        Ok(result) => {
            let raw_ok = case.expectation.matches(case.input, &result.corrected);
            let guarded_text = record.guarded.as_deref().unwrap_or(&result.corrected);
            let guarded_ok = case.expectation.matches(case.input, guarded_text);
            if guarded_text == result.corrected {
                let verdict = if raw_ok { "PASS" } else { "FAIL" };
                format!("{verdict} {}", md_inline(&result.corrected))
            } else {
                let raw_v = if raw_ok { "PASS" } else { "FAIL" };
                let guard_v = if guarded_ok { "PASS" } else { "FAIL" };
                format!(
                    "raw:{raw_v} {} / guard:{guard_v} {}",
                    md_inline(&result.corrected),
                    md_inline(guarded_text)
                )
            }
        }
        Err(error) => format!("ERROR {}", md_inline(&error.to_string())),
    }
}

fn append_guard_details(report: &mut String, runs: &[RunRecord]) {
    let Some(first_ok) = runs.iter().find_map(|run| run.result.as_ref().ok()) else {
        return;
    };
    let flagged: Vec<_> = first_ok
        .diff
        .corrections
        .iter()
        .filter(|c| c.protected || c.guard_rejected)
        .collect();
    if flagged.is_empty() {
        return;
    }
    let _ = writeln!(report, "Stage 5 guard rejections (Run 1):");
    for correction in flagged {
        let mut tags = Vec::new();
        if correction.protected {
            let reason = correction
                .protected_reason
                .as_deref()
                .unwrap_or("protected");
            tags.push(format!("protected: {reason}"));
        }
        if correction.guard_rejected {
            tags.push("guard-rejected".to_owned());
        }
        if !correction.warnings.is_empty() {
            tags.push(format!("warnings: {}", correction.warnings.join(" | ")));
        }
        let _ = writeln!(
            report,
            "- {} -> {} ({})",
            md_inline(&correction.orig),
            md_inline(&correction.replacement),
            tags.join("; ")
        );
    }
    let _ = writeln!(report);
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
        let substantive: usize = result
            .diff
            .corrections
            .iter()
            .filter(|c| c.guard_rejected)
            .count();
        let info: usize = result
            .diff
            .corrections
            .iter()
            .filter(|c| !c.guard_rejected && !c.warnings.is_empty())
            .count();
        if substantive > 0 || info > 0 {
            notes.push(format!(
                "warnings: {substantive} guard-rejected, {info} informational"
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

#[allow(clippy::too_many_arguments)]
fn build_report(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    short_settings: &Settings,
    runs_target: usize,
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
    let _ = writeln!(report, "- Runs per case: {runs_target}");
    let _ = writeln!(
        report,
        "- Optional decision check: not run here (measured separately in `decision_calibration`)."
    );
    let _ = writeln!(
        report,
        "- Outputs: raw `<case>.run<N>.txt` and post-Stage-5-guard `<case>.run<N>.guarded.txt` beside this report."
    );
    let _ = writeln!(
        report,
        "- Command: `cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture`\n"
    );

    if !short_reports.is_empty() {
        let _ = writeln!(report, "## Short cases\n");
        let mut header = String::from("| Case | Input | Expected |");
        let mut sep = String::from("| --- | --- | --- |");
        for run_number in 1..=runs_target {
            let _ = write!(header, " Run {run_number} |");
            sep.push_str(" --- |");
        }
        header.push_str(" Raw | Post-guard |");
        sep.push_str(" --- | --- |");
        let _ = writeln!(report, "{header}");
        let _ = writeln!(report, "{sep}");

        let mut total_raw_passed = 0usize;
        let mut total_guard_passed = 0usize;
        let mut total_cases_raw = 0usize;
        let mut total_cases_guard = 0usize;

        for (case, runs) in short_reports {
            let raw_passed = runs
                .iter()
                .filter(|record| match &record.result {
                    Ok(result) => case.expectation.matches(case.input, &result.corrected),
                    Err(_) => false,
                })
                .count();
            let guard_passed = runs
                .iter()
                .filter(|record| match (&record.result, &record.guarded) {
                    (Ok(_), Some(guarded)) => case.expectation.matches(case.input, guarded),
                    _ => false,
                })
                .count();
            total_raw_passed += raw_passed;
            total_guard_passed += guard_passed;
            if raw_passed == runs_target {
                total_cases_raw += 1;
            }
            if guard_passed == runs_target {
                total_cases_guard += 1;
            }

            let mut row = format!(
                "| {} | {} | {} |",
                md_inline(case.id),
                md_inline(case.input),
                case.expectation.describe()
            );
            for run_number in 1..=runs_target {
                let cell = runs
                    .iter()
                    .find(|record| record.run == run_number)
                    .map(|record| short_run_cell(case, record))
                    .unwrap_or_else(|| "missing".to_owned());
                let _ = write!(row, " {cell} |");
            }
            let _ = writeln!(
                row,
                " {raw_passed}/{runs_target} | {guard_passed}/{runs_target} |"
            );
            report.push_str(&row);
        }
        let total_runs = short_reports.len() * runs_target;
        let _ = writeln!(
            report,
            "\nShort-case totals: raw **{total_cases_raw}/{} cases ({total_raw_passed}/{total_runs} runs)**; post-Stage-5-guard **{total_cases_guard}/{} cases ({total_guard_passed}/{total_runs} runs)**.\n",
            short_reports.len(),
            short_reports.len()
        );
        for (_, runs) in short_reports {
            append_run_notes(&mut report, runs);
        }
        let _ = writeln!(report);
    }

    if !long_reports.is_empty() {
        let _ = writeln!(report, "## Long cases\n");
    }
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
                    "Reference: none (no `{}.kagi2.txt` or `{}.kagi.txt` beside the input).\n",
                    long.case.id, long.case.id
                );
            }
        }

        let _ = writeln!(
            report,
            "| Run | Raw sent. changed | Guarded sent. changed | Raw Kagi overlap | Guarded Kagi overlap | Para lost (raw/guard) | Corrections (total: applied/prot/guard) | Time | Outputs |"
        );
        let _ = writeln!(
            report,
            "| --- | --- | --- | --- | --- | --- | --- | --- | --- |"
        );

        let mut ok_runs = Vec::new();
        for record in &long.runs {
            match (&record.result, &record.guarded) {
                (Ok(result), Some(guarded_text)) => {
                    let raw_metrics = evaluate_long_case(
                        &long.original,
                        &result.corrected,
                        long.reference_text.as_deref(),
                    );
                    let guard_metrics = evaluate_long_case(
                        &long.original,
                        guarded_text,
                        long.reference_text.as_deref(),
                    );
                    let counts = guard_counts(&result.diff);
                    let format_sent = |m: &proofread_lib::eval::LongCaseMetrics| {
                        if m.sentences.candidate_sentences == m.sentences.original_sentences {
                            format!(
                                "{}/{}",
                                m.sentences.changed_count(),
                                m.sentences.original_sentences
                            )
                        } else {
                            format!(
                                "{}/{} ({}s)",
                                m.sentences.changed_count(),
                                m.sentences.original_sentences,
                                m.sentences.candidate_sentences
                            )
                        }
                    };
                    let raw_overlap = raw_metrics
                        .reference_overlap()
                        .map(overlap_cell)
                        .unwrap_or_else(|| "n/a".to_owned());
                    let guard_overlap = guard_metrics
                        .reference_overlap()
                        .map(overlap_cell)
                        .unwrap_or_else(|| "n/a".to_owned());
                    let para_cell = format!(
                        "{}/{} ({}->{}/{})",
                        raw_metrics.paragraphs.lost,
                        guard_metrics.paragraphs.lost,
                        raw_metrics.paragraphs.original,
                        raw_metrics.paragraphs.corrected,
                        guard_metrics.paragraphs.corrected
                    );
                    let corr_cell = format!(
                        "{} ({}/{}/{})",
                        counts.total, counts.applied, counts.protected, counts.guard_rejected
                    );
                    let outputs_cell = match &record.guarded_file {
                        Some(gf) => format!("{} / {}", md_inline(&record.output_file), md_inline(gf)),
                        None => md_inline(&record.output_file),
                    };
                    let _ = writeln!(
                        report,
                        "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                        record.run,
                        format_sent(&raw_metrics),
                        format_sent(&guard_metrics),
                        raw_overlap,
                        guard_overlap,
                        para_cell,
                        corr_cell,
                        format_seconds(record.wall_ms),
                        outputs_cell
                    );
                    ok_runs.push((record, raw_metrics, guard_metrics, counts));
                }
                (Err(error), _) => {
                    let _ = writeln!(
                        report,
                        "| {} | ERROR {} | n/a | n/a | n/a | n/a | n/a | {} | {} |",
                        record.run,
                        md_inline(&error.to_string()),
                        format_seconds(record.wall_ms),
                        md_inline(&record.output_file)
                    );
                }
                _ => {}
            }
        }
        let _ = writeln!(report);

        if ok_runs.is_empty() {
            let _ = writeln!(report, "Summary: all {runs_target} runs failed.");
        } else {
            let raw_changed: Vec<usize> = ok_runs
                .iter()
                .map(|(_, raw, _, _)| raw.sentences.changed_count())
                .collect();
            let guard_changed: Vec<usize> = ok_runs
                .iter()
                .map(|(_, _, guard, _)| guard.sentences.changed_count())
                .collect();
            let raw_lost: Vec<usize> = ok_runs
                .iter()
                .map(|(_, raw, _, _)| raw.paragraphs.lost)
                .collect();
            let guard_lost: Vec<usize> = ok_runs
                .iter()
                .map(|(_, _, guard, _)| guard.paragraphs.lost)
                .collect();
            let wall_seconds: Vec<f64> = ok_runs
                .iter()
                .map(|(record, _, _, _)| seconds_value(record.wall_ms))
                .collect();
            let total_corrs: Vec<f64> = ok_runs.iter().map(|(_, _, _, c)| c.total as f64).collect();
            let applied_corrs: Vec<f64> =
                ok_runs.iter().map(|(_, _, _, c)| c.applied as f64).collect();
            let prot_corrs: Vec<f64> = ok_runs
                .iter()
                .map(|(_, _, _, c)| c.protected as f64)
                .collect();
            let guard_corrs: Vec<f64> = ok_runs
                .iter()
                .map(|(_, _, _, c)| c.guard_rejected as f64)
                .collect();

            let unique_raw: BTreeSet<&str> = ok_runs
                .iter()
                .filter_map(|(r, _, _, _)| r.result.as_ref().ok().map(|res| res.corrected.as_str()))
                .collect();

            let _ = write!(
                report,
                "Summary over {} run(s) ({}/{} unique raw outputs): raw sent. changed avg {:.1} (min {}, max {}) / guarded avg {:.1} (min {}, max {}) of {}",
                ok_runs.len(),
                unique_raw.len(),
                ok_runs.len(),
                average(&raw_changed.iter().map(|&v| v as f64).collect::<Vec<_>>()),
                raw_changed.iter().min().copied().unwrap_or(0),
                raw_changed.iter().max().copied().unwrap_or(0),
                average(&guard_changed.iter().map(|&v| v as f64).collect::<Vec<_>>()),
                guard_changed.iter().min().copied().unwrap_or(0),
                guard_changed.iter().max().copied().unwrap_or(0),
                base.sentences.original_sentences
            );
            if let Some(reference_changed) = reference_changes {
                let g_shared: Vec<f64> = ok_runs
                    .iter()
                    .filter_map(|(_, _, guard, _)| {
                        guard.reference_overlap().map(|o| o.shared as f64)
                    })
                    .collect();
                let g_model_pct: Vec<f64> = ok_runs
                    .iter()
                    .filter_map(|(_, _, guard, _)| {
                        guard.reference_overlap().and_then(|o| {
                            (o.model_changed > 0)
                                .then_some(o.shared as f64 * 100.0 / o.model_changed as f64)
                        })
                    })
                    .collect();
                let shared_avg = average(&g_shared);
                let ref_pct = if reference_changed == 0 {
                    "n/a".to_owned()
                } else {
                    format!("{:.1}%", shared_avg * 100.0 / reference_changed as f64)
                };
                let _ = write!(
                    report,
                    "; guarded Kagi overlap avg {shared_avg:.1}/{reference_changed} ({ref_pct} Kagi, {:.1}% model)",
                    average(&g_model_pct)
                );
            }
            let _ = write!(
                report,
                "; para lost max {}/{}; corrections avg {:.1} ({:.1} applied, {:.1} prot, {:.1} guard); time avg {:.1} s (min {:.1} s, max {:.1} s)",
                raw_lost.iter().max().copied().unwrap_or(0),
                guard_lost.iter().max().copied().unwrap_or(0),
                average(&total_corrs),
                average(&applied_corrs),
                average(&prot_corrs),
                average(&guard_corrs),
                average(&wall_seconds),
                wall_seconds.iter().copied().fold(f64::INFINITY, f64::min),
                wall_seconds
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max),
            );
            let _ = writeln!(report, ".\n");
        }
        append_guard_details(&mut report, &long.runs);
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
    let long_only = std::env::var_os("PROOFREAD_EVAL_LONG_ONLY").is_some();
    let filter = case_filter();
    let runs_target = runs_per_case();

    println!(
        "Eval using provider {:?} model {:?}; runs={runs_target}; short-case context empty, long-case context {:?}; grounding={}; outputs in {}",
        provider.id,
        model,
        settings.context,
        on_off(settings.ground_with_linters),
        out_dir.display()
    );

    let mut short_reports = Vec::new();
    if !long_only {
        for case in SHORT_CASES {
            if let Some(ref set) = filter
                && !set.contains(case.id)
            {
                continue;
            }
            let runs = run_case(
                &out_dir,
                case.id,
                &provider,
                &model,
                &short_settings,
                case.input,
                runs_target,
            );
            short_reports.push((case, runs));
        }
    }

    let mut long_reports = Vec::new();
    if !short_only {
        for case in long_cases(&eval_dir()).expect("read samples/eval") {
            if let Some(ref set) = filter
                && !set.contains(&case.id)
            {
                continue;
            }
            let original = fs::read_to_string(&case.path)
                .unwrap_or_else(|error| panic!("couldn't read {}: {error}", case.path.display()));
            let reference_text = case.reference.as_ref().map(|path| {
                fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("couldn't read {}: {error}", path.display()))
            });
            let runs = run_case(
                &out_dir,
                &case.id,
                &provider,
                &model,
                &settings,
                &original,
                runs_target,
            );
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
        runs_target,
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
