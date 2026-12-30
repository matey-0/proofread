//! Stage 3 experiment driver.
//!
//! Runs prompt and output variants (a)–(g) over the fixed short regression
//! cases and every `samples/eval/*.txt` long input, three runs per case. Each
//! variant writes its outputs into its own folder under `experiments/out/` by
//! default; long inputs also get a unified diff against the original after
//! every run.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use proofread_lib::eval::evaluate_long_case;
use proofread_lib::lint::{Diagnostic, lint_text};
use proofread_lib::llm::client::StreamOutcome;
use proofread_lib::llm::prompts as app_prompts;
use proofread_lib::llm::stream::retry_reason;
use proofread_lib::settings::{self, Provider, Settings};
use serde_json::{Value, json};

use crate::chunking::{DEFAULT_TARGET_WORDS, chunk_for_experiment, split_outer_whitespace};
use crate::hints::detect_hard_sentences;
use crate::llm::{stream_chat, stream_json_chat};
use crate::prompts::{
    Variant, build_chunk_user_message, build_current_whole_prompt, build_principles_system_prompt,
    build_sparse_system_prompt_with_mode,
};
use crate::redflags::{
    MissedLinterError, RedFlags, detect_red_flags, missed_substantive_linter_errors,
    run_instability,
};
use crate::sparse::{IndexedChunk, parse_sparse_edits, sparse_edits_response_schema};

const RUNS_PER_CASE: usize = 3;

#[derive(Debug, Clone)]
struct ShortCase {
    id: &'static str,
    input: &'static str,
    expectation: Expectation,
}

#[derive(Debug, Clone)]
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
            Expectation::Exact(expected) => format!("exact {expected:?}"),
            Expectation::ContainsAll(parts) => format!("contains {parts:?}"),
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
                    parts.push(format!("contains {must_contain:?}"));
                }
                if !must_not_contain.is_empty() {
                    parts.push(format!("forbids {must_not_contain:?}"));
                }
                parts.join("; ")
            }
        }
    }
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
];

#[derive(Debug, Clone)]
struct LongCase {
    id: String,
    path: PathBuf,
    reference: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaseKind {
    Short,
    Long,
}

impl CaseKind {
    fn as_str(self) -> &'static str {
        match self {
            CaseKind::Short => "short",
            CaseKind::Long => "long",
        }
    }
}

struct Cli {
    out_dir: PathBuf,
    variants: Vec<Variant>,
    case_filter: Option<Vec<String>>,
    kind_filter: Option<CaseKind>,
    temperature: f64,
    runs: usize,
    resume: bool,
    summary_only: bool,
}

impl Cli {
    fn parse() -> Result<Self, String> {
        let default_out = repo_root().join("experiments").join("out");
        let mut out_dir = default_out;
        let mut variants = Vec::new();
        let mut case_filter = Vec::new();
        let mut kind_filter = None;
        let mut temperature = app_prompts::PROOFREAD_TEMPERATURE;
        let mut runs = RUNS_PER_CASE;
        let mut resume = false;
        let mut summary_only = false;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--out" => {
                    out_dir = PathBuf::from(
                        args.next()
                            .ok_or_else(|| "--out needs a directory".to_owned())?,
                    );
                }
                "--variant" => {
                    let value = args
                        .next()
                        .ok_or_else(|| "--variant needs one or more ids".to_owned())?;
                    for id in value.split(',') {
                        let variant = Variant::from_id(id.trim()).ok_or_else(|| {
                            format!("unknown variant {id:?}; expected a, b, c, d, e, f or g")
                        })?;
                        if !variants.contains(&variant) {
                            variants.push(variant);
                        }
                    }
                }
                "--case" => {
                    let value = args
                        .next()
                        .ok_or_else(|| "--case needs one or more case ids".to_owned())?;
                    for id in value.split(',') {
                        case_filter.push(id.trim().to_owned());
                    }
                }
                "--kind" => {
                    kind_filter = match args
                        .next()
                        .ok_or_else(|| "--kind needs short or long".to_owned())?
                        .as_str()
                    {
                        "short" => Some(CaseKind::Short),
                        "long" => Some(CaseKind::Long),
                        other => {
                            return Err(format!(
                                "unknown --kind {other:?}; expected short or long"
                            ));
                        }
                    };
                }
                "--temperature" => {
                    let raw = args
                        .next()
                        .ok_or_else(|| "--temperature needs a number".to_owned())?;
                    temperature = raw.parse::<f64>().map_err(|_| {
                        format!("invalid --temperature {raw:?}; expected a number like 0.0 or 0.1")
                    })?;
                    if !(0.0..=2.0).contains(&temperature) {
                        return Err(format!(
                            "--temperature {temperature} is out of range (expected 0.0..=2.0)"
                        ));
                    }
                }
                "--runs" => {
                    let raw = args
                        .next()
                        .ok_or_else(|| "--runs needs a positive integer".to_owned())?;
                    runs = raw.parse::<usize>().map_err(|_| {
                        format!("invalid --runs {raw:?}; expected a positive integer")
                    })?;
                    if runs == 0 {
                        return Err("--runs must be at least 1".to_owned());
                    }
                }
                "--resume" => resume = true,
                "--summary-only" => summary_only = true,
                "--help" | "-h" => {
                    return Err(
                        "usage: copyedit_experiment [--out DIR] [--variant a..g,app,dg] [--case id,...] [--kind short|long] [--temperature 0.0] [--runs 3] [--resume] [--summary-only]"
                            .to_owned(),
                    );
                }
                other => return Err(format!("unknown argument {other:?}")),
            }
        }
        if variants.is_empty() {
            variants = Variant::ALL.to_vec();
        }
        let case_filter = (!case_filter.is_empty()).then_some(case_filter);
        Ok(Self {
            out_dir,
            variants,
            case_filter,
            kind_filter,
            temperature,
            runs,
            resume,
            summary_only,
        })
    }

    fn wants_case(&self, id: &str, kind: CaseKind) -> bool {
        if self.kind_filter.is_some_and(|filter| filter != kind) {
            return false;
        }
        match &self.case_filter {
            Some(filter) => filter.iter().any(|candidate| candidate == id),
            None => true,
        }
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("experiments is inside the repo")
        .to_path_buf()
}

fn eval_dir() -> PathBuf {
    repo_root().join("samples").join("eval")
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

fn localize_diagnostics(
    diagnostics: &[Diagnostic],
    chunk_start: usize,
    chunk_end: usize,
) -> Vec<Diagnostic> {
    diagnostics
        .iter()
        .filter_map(|diagnostic| {
            if diagnostic.end <= chunk_start || diagnostic.start >= chunk_end {
                return None;
            }
            let start = diagnostic.start.max(chunk_start);
            let end = diagnostic.end.min(chunk_end);
            let mut local = diagnostic.clone();
            local.start = start - chunk_start;
            local.end = end - chunk_start;
            Some(local)
        })
        .collect()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

async fn stream_once(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
) -> Result<StreamOutcome, String> {
    stream_chat(
        provider,
        model,
        system_prompt,
        user_message,
        temperature,
        timeout,
    )
    .await
    .map_err(|error| error.to_string())
}

/// Rewrite one editable unit for variant (g)/(dg) via sentence-indexed sparse
/// JSON edits, with one strict retry on invalid JSON or out-of-range sentence
/// ids.
#[allow(clippy::too_many_arguments)]
async fn rewrite_sparse_unit(
    provider: &Provider,
    model: &str,
    variant: Variant,
    context: &str,
    text: &str,
    diagnostics: &[Diagnostic],
    before: Option<&str>,
    after: Option<&str>,
    temperature: f64,
    timeout: Duration,
) -> Result<(String, Option<String>), String> {
    let indexed = IndexedChunk::from_chunk(text);
    if indexed.sentences.is_empty() {
        return Ok((text.to_owned(), None));
    }
    let numbered = indexed.render_numbered();
    let user_message = build_chunk_user_message(&numbered, before, after);
    let schema = sparse_edits_response_schema();
    let include_asyndetic_rule = variant == Variant::Dg;

    let mut attempts = 1;
    loop {
        let strict = attempts > 1;
        let system_prompt = build_sparse_system_prompt_with_mode(
            variant.grounding_mode(),
            include_asyndetic_rule,
            context,
            text,
            diagnostics,
            strict,
        );
        let outcome = stream_json_chat(
            provider,
            model,
            &system_prompt,
            &user_message,
            temperature,
            timeout,
            "sparse_edits",
            &schema,
        )
        .await
        .map_err(|error| error.to_string())?;
        match parse_sparse_edits(&outcome.raw, indexed.sentences.len()) {
            Ok(edits) => {
                let rebuilt = indexed.apply_edits(&edits)?;
                return Ok((rebuilt, None));
            }
            Err(error) if attempts == 1 => {
                let _ = error;
                attempts = 2;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Rewrite one editable unit (whole core text for a/b, one chunk for c–g/app/dg),
/// using one strict retry when the reply has a preamble, fence, suspicious
/// length or invalid sparse JSON.
#[allow(clippy::too_many_arguments)]
async fn rewrite_unit(
    provider: &Provider,
    model: &str,
    context: &str,
    variant: Variant,
    text: &str,
    diagnostics: &[Diagnostic],
    before: Option<&str>,
    after: Option<&str>,
    temperature: f64,
    timeout: Duration,
) -> Result<(String, Option<String>), String> {
    if variant.uses_sparse_edits() {
        return rewrite_sparse_unit(
            provider,
            model,
            variant,
            context,
            text,
            diagnostics,
            before,
            after,
            temperature,
            timeout,
        )
        .await;
    }

    let hints = if variant == Variant::E {
        detect_hard_sentences(text)
    } else {
        Vec::new()
    };
    let user_message = if variant.uses_chunking() {
        build_chunk_user_message(text, before, after)
    } else {
        app_prompts::build_user_message(text)
    };
    let has_neighbours = before.is_some() || after.is_some();

    let mut attempts = 1;
    loop {
        let strict = attempts > 1;
        let system_prompt = match variant {
            Variant::A => build_current_whole_prompt(context, text, diagnostics, strict).0,
            Variant::App => {
                if strict {
                    app_prompts::build_chunk_retry_system_prompt(
                        context,
                        false,
                        text,
                        diagnostics,
                        has_neighbours,
                    )
                } else {
                    app_prompts::build_chunk_system_prompt(
                        context,
                        false,
                        text,
                        diagnostics,
                        has_neighbours,
                    )
                }
            }
            Variant::B | Variant::C | Variant::D | Variant::E | Variant::F => {
                build_principles_system_prompt(variant, context, text, diagnostics, &hints, strict)
            }
            Variant::G | Variant::Dg => unreachable!("handled by rewrite_sparse_unit"),
        };
        let outcome = stream_once(
            provider,
            model,
            &system_prompt,
            &user_message,
            temperature,
            timeout,
        )
        .await?;
        if attempts == 1 {
            if retry_reason(text, &outcome.cleanup).is_some() {
                attempts = 2;
                continue;
            }
            return Ok((outcome.cleanup.text, None));
        }
        let warning = retry_reason(text, &outcome.cleanup);
        return Ok((outcome.cleanup.text, warning));
    }
}

fn chunk_warning(index: usize, total: usize, reason: &str) -> String {
    if total > 1 {
        format!("Chunk {index} of {total}: the retried reply still had a problem: {reason}.")
    } else {
        format!("The retried reply still had a problem: {reason}.")
    }
}

#[allow(clippy::too_many_arguments)]
async fn rewrite_text(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    context: &str,
    variant: Variant,
    text: &str,
    diagnostics: &[Diagnostic],
    temperature: f64,
) -> Result<(String, Option<String>, usize), String> {
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(1)));
    if !variant.uses_chunking() {
        let (leading, core, trailing) = split_outer_whitespace(text);
        if core.is_empty() {
            return Ok((text.to_owned(), None, 0));
        }
        let start = utf16_len(leading);
        let end = start + utf16_len(core);
        let core_diagnostics = localize_diagnostics(diagnostics, start, end);
        let (corrected_core, warning) = rewrite_unit(
            provider,
            model,
            context,
            variant,
            core,
            &core_diagnostics,
            None,
            None,
            temperature,
            timeout,
        )
        .await?;
        let corrected = format!("{leading}{corrected_core}{trailing}");
        let warning = warning.map(|reason| chunk_warning(1, 1, &reason));
        return Ok((corrected, warning, 1));
    }

    let chunked = chunk_for_experiment(text, DEFAULT_TARGET_WORDS);
    let total = chunked.chunks.len();
    if total == 0 {
        return Ok((text.to_owned(), None, 0));
    }
    let mut corrected_chunks = Vec::with_capacity(total);
    let mut warnings = Vec::new();
    for (index, chunk) in chunked.chunks.iter().enumerate() {
        let (start, end) = chunk.utf16_range;
        let chunk_diagnostics = localize_diagnostics(diagnostics, start, end);
        let (corrected_chunk, warning) = rewrite_unit(
            provider,
            model,
            context,
            variant,
            &chunk.text,
            &chunk_diagnostics,
            chunk.before.as_deref(),
            chunk.after.as_deref(),
            temperature,
            timeout,
        )
        .await?;
        if let Some(reason) = warning {
            warnings.push(chunk_warning(index + 1, total, &reason));
        }
        corrected_chunks.push(corrected_chunk);
    }
    let corrected = chunked.reconstitute(&corrected_chunks);
    let warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    Ok((corrected, warning, total))
}

struct RunSuccess {
    corrected: String,
    corrections: usize,
    added_words: usize,
    removed_words: usize,
    original_diagnostics: usize,
    new_linter_warnings: Vec<String>,
    red_flags: RedFlags,
    missed_substantive_lints: Vec<MissedLinterError>,
    warning: Option<String>,
    chunks: usize,
}

#[allow(clippy::too_many_arguments)]
async fn run_once(
    config_dir: &Path,
    provider: &Provider,
    model: &str,
    settings: &Settings,
    context: &str,
    variant: Variant,
    original: &str,
    temperature: f64,
) -> Result<RunSuccess, String> {
    let original_lint = lint_text(config_dir, original, settings);
    let diagnostics = original_lint.diagnostics;
    let (corrected, warning, chunks) = rewrite_text(
        provider,
        model,
        settings,
        context,
        variant,
        original,
        &diagnostics,
        temperature,
    )
    .await?;
    let mut diff_result = proofread_lib::diff::diff_corrections(original, &corrected, &diagnostics);
    let corrected_lint = lint_text(config_dir, &corrected, settings);
    proofread_lib::diff::attach_verification_warnings(
        original,
        &corrected,
        &diagnostics,
        &corrected_lint.diagnostics,
        &mut diff_result.corrections,
    );
    let new_linter_warnings: Vec<String> = diff_result
        .corrections
        .iter()
        .flat_map(|correction| correction.warnings.iter().cloned())
        .collect();
    let red_flags = detect_red_flags(original, &corrected, &diff_result.corrections);
    let missed_substantive_lints = missed_substantive_linter_errors(
        original,
        &corrected,
        &diagnostics,
        &corrected_lint.diagnostics,
    );
    Ok(RunSuccess {
        corrected,
        corrections: diff_result.corrections.len(),
        added_words: diff_result.added_words,
        removed_words: diff_result.removed_words,
        original_diagnostics: diagnostics.len(),
        new_linter_warnings,
        red_flags,
        missed_substantive_lints,
        warning,
        chunks,
    })
}

fn unified_diff(
    original: &str,
    corrected: &str,
    original_label: &str,
    corrected_label: &str,
) -> String {
    similar::TextDiff::from_lines(original, corrected)
        .unified_diff()
        .context_radius(3)
        .header(original_label, corrected_label)
        .to_string()
}

fn format_seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

#[allow(clippy::too_many_arguments)]
fn write_result(
    variant_dir: &Path,
    case_id: &str,
    kind: CaseKind,
    run: usize,
    wall_ms: u64,
    temperature: f64,
    original: &str,
    variant: Variant,
    result: &Result<RunSuccess, String>,
    short_expectation: Option<&Expectation>,
) -> Result<(), String> {
    let txt_path = variant_dir.join(format!("{case_id}.run{run}.txt"));
    let diff_path = variant_dir.join(format!("{case_id}.run{run}.diff"));
    let error_path = variant_dir.join(format!("{case_id}.run{run}.error.txt"));
    let meta_path = variant_dir.join(format!("{case_id}.run{run}.json"));

    match result {
        Ok(success) => {
            fs::write(&txt_path, &success.corrected)
                .map_err(|error| format!("couldn't write {}: {error}", txt_path.display()))?;
            if kind == CaseKind::Long {
                let diff = unified_diff(
                    original,
                    &success.corrected,
                    &format!("samples/eval/{case_id}.txt"),
                    &format!("{}/{case_id}.run{run}.txt", variant.folder()),
                );
                fs::write(&diff_path, diff)
                    .map_err(|error| format!("couldn't write {}: {error}", diff_path.display()))?;
            } else if diff_path.exists() {
                let _ = fs::remove_file(&diff_path);
            }
            if error_path.exists() {
                let _ = fs::remove_file(&error_path);
            }

            let mut metadata = json!({
                "variant": variant.id(),
                "variantFolder": variant.folder(),
                "case": case_id,
                "kind": kind.as_str(),
                "run": run,
                "temperature": temperature,
                "ok": true,
                "wallMs": wall_ms,
                "corrections": success.corrections,
                "addedWords": success.added_words,
                "removedWords": success.removed_words,
                "originalDiagnostics": success.original_diagnostics,
                "newLinterWarnings": success.new_linter_warnings,
                "redFlags": success.red_flags,
                "redFlagCount": success.red_flags.total(),
                "missedSubstantiveLints": success.missed_substantive_lints,
                "missedSubstantiveLintCount": success.missed_substantive_lints.len(),
                "warning": success.warning,
                "chunks": success.chunks,
            });
            if let Some(expectation) = short_expectation {
                metadata["passed"] = json!(expectation.matches(original, &success.corrected));
                metadata["expected"] = json!(expectation.describe());
            }
            if kind == CaseKind::Long {
                let metrics = evaluate_long_case(original, &success.corrected, None);
                metadata["sentencesChanged"] = json!(metrics.sentences.changed_count());
                metadata["originalSentences"] = json!(metrics.sentences.original_sentences);
                metadata["correctedSentences"] = json!(metrics.sentences.candidate_sentences);
                metadata["paragraphBreaksLost"] = json!(metrics.paragraphs.lost);
                metadata["originalParagraphs"] = json!(metrics.paragraphs.original);
                metadata["correctedParagraphs"] = json!(metrics.paragraphs.corrected);
            }
            fs::write(
                &meta_path,
                serde_json::to_string_pretty(&metadata).unwrap_or_else(|_| metadata.to_string()),
            )
            .map_err(|error| format!("couldn't write {}: {error}", meta_path.display()))?;
        }
        Err(error) => {
            if txt_path.exists() {
                let _ = fs::remove_file(&txt_path);
            }
            if diff_path.exists() {
                let _ = fs::remove_file(&diff_path);
            }
            fs::write(&error_path, format!("{error}\n"))
                .map_err(|error| format!("couldn't write {}: {error}", error_path.display()))?;
            let metadata = json!({
                "variant": variant.id(),
                "variantFolder": variant.folder(),
                "case": case_id,
                "kind": kind.as_str(),
                "run": run,
                "temperature": temperature,
                "ok": false,
                "wallMs": wall_ms,
                "error": error,
            });
            fs::write(
                &meta_path,
                serde_json::to_string_pretty(&metadata).unwrap_or_else(|_| metadata.to_string()),
            )
            .map_err(|error| format!("couldn't write {}: {error}", meta_path.display()))?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_case_runs(
    config_dir: &Path,
    provider: &Provider,
    model: &str,
    long_settings: &Settings,
    short_settings: &Settings,
    variant: Variant,
    case_id: &str,
    kind: CaseKind,
    original: &str,
    out_dir: &Path,
    temperature: f64,
    runs: usize,
    resume: bool,
    short_expectation: Option<&Expectation>,
) -> Result<usize, String> {
    let variant_dir = out_dir.join(variant.folder());
    fs::create_dir_all(&variant_dir)
        .map_err(|error| format!("couldn't create {}: {error}", variant_dir.display()))?;
    let context = if kind == CaseKind::Short {
        short_settings.context.as_str()
    } else {
        long_settings.context.as_str()
    };
    let mut failures = 0usize;
    for run in 1..=runs {
        let txt_path = variant_dir.join(format!("{case_id}.run{run}.txt"));
        if resume && txt_path.is_file() {
            println!("  skip {case_id} run {run}/{runs} (existing)");
            continue;
        }
        print!(
            "[{}] {case_id} run {run}/{runs} ... ",
            variant.id()
        );
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let started = Instant::now();
        let result = run_once(
            config_dir,
            provider,
            model,
            long_settings,
            context,
            variant,
            original,
            temperature,
        )
        .await;
        let wall_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        write_result(
            &variant_dir,
            case_id,
            kind,
            run,
            wall_ms,
            temperature,
            original,
            variant,
            &result,
            short_expectation,
        )?;
        match &result {
            Ok(success) => {
                let pass_note = short_expectation
                    .map(|expectation| {
                        if expectation.matches(original, &success.corrected) {
                            " PASS"
                        } else {
                            " FAIL"
                        }
                    })
                    .unwrap_or("");
                println!(
                    "ok in {} (chunks {}, corrections {}, flags {}, missed {}){pass_note}",
                    format_seconds(wall_ms),
                    success.chunks,
                    success.corrections,
                    success.red_flags.total(),
                    success.missed_substantive_lints.len()
                );
            }
            Err(error) => {
                failures += 1;
                println!("ERROR in {}: {error}", format_seconds(wall_ms));
            }
        }
    }
    Ok(failures)
}

fn read_metadata(variant_dir: &Path) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(variant_dir) else {
        return Vec::new();
    };
    let mut metadatas: Vec<Value> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .filter_map(|path| fs::read_to_string(path).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .collect();
    metadatas.sort_by(|a, b| {
        let key = |value: &Value| {
            (
                value["case"].as_str().unwrap_or_default().to_owned(),
                value["run"].as_u64().unwrap_or(0),
            )
        };
        key(a).cmp(&key(b))
    });
    metadatas
}

fn read_case_outputs(variant_dir: &Path, case_id: &str) -> Vec<String> {
    (1..=RUNS_PER_CASE)
        .filter_map(|run| {
            fs::read_to_string(variant_dir.join(format!("{case_id}.run{run}.txt"))).ok()
        })
        .collect()
}

fn write_summary(
    out_dir: &Path,
    provider: &Provider,
    model: &str,
    settings: &Settings,
    temperature: f64,
) -> Result<(), String> {
    let mut summary = String::new();
    let _ = writeln!(summary, "# Stage 3 experiment summary\n");
    let _ = writeln!(summary, "- Provider: `{}`", provider.id);
    let _ = writeln!(summary, "- Model: `{model}`");
    let _ = writeln!(summary, "- Temperature: `{temperature}`");
    let _ = writeln!(summary, "- Long-case context: `{}`", settings.context);
    let _ = writeln!(summary, "- Short-case context: (empty)");
    let _ = writeln!(
        summary,
        "- Each run is three repeats per case; outputs are in `experiments/out/<variant>/`.\n"
    );

    let _ = writeln!(summary, "## Short cases\n");
    for variant in Variant::ALL {
        let variant_dir = out_dir.join(variant.folder());
        let metadata = read_metadata(&variant_dir);
        if metadata.is_empty() {
            continue;
        }
        let _ = writeln!(
            summary,
            "### ({}) {} — `{}`\n",
            variant.id(),
            variant.description(),
            variant.folder()
        );
        let _ = writeln!(
            summary,
            "| Case | Expected | Run 1 | Run 2 | Run 3 | Passed | Unique outputs |"
        );
        let _ = writeln!(summary, "| --- | --- | --- | --- | --- | --- | --- |");
        for case in SHORT_CASES {
            let mut cells = Vec::new();
            let mut outputs = Vec::new();
            let mut passed = 0usize;
            for run in 1..=RUNS_PER_CASE {
                let path = variant_dir.join(format!("{}.run{run}.txt", case.id));
                if let Ok(output) = fs::read_to_string(&path) {
                    if case.expectation.matches(case.input, &output) {
                        passed += 1;
                    }
                    cells.push(format!(
                        "`{}`",
                        output.replace('\n', "\\n").replace('|', "\\|")
                    ));
                    outputs.push(output);
                } else if variant_dir
                    .join(format!("{}.run{run}.error.txt", case.id))
                    .is_file()
                {
                    cells.push("ERROR".to_owned());
                } else {
                    cells.push("missing".to_owned());
                }
            }
            let (unique, _) = run_instability(&outputs);
            let unique_cell = if outputs.is_empty() {
                "n/a".to_owned()
            } else {
                format!("{unique}/{}", outputs.len())
            };
            let _ = writeln!(
                summary,
                "| `{}` | {} | {} | {} | {} | {passed}/{RUNS_PER_CASE} | {unique_cell} |",
                case.id,
                case.expectation.describe(),
                cells[0],
                cells[1],
                cells[2]
            );
        }
        let _ = writeln!(summary);
    }

    let _ = writeln!(summary, "## Long cases\n");
    for variant in Variant::ALL {
        let variant_dir = out_dir.join(variant.folder());
        let metadata = read_metadata(&variant_dir);
        let long: Vec<&Value> = metadata
            .iter()
            .filter(|value| value["kind"].as_str() == Some("long"))
            .collect();
        if long.is_empty() {
            continue;
        }
        let _ = writeln!(
            summary,
            "### ({}) {} — `{}`\n",
            variant.id(),
            variant.description(),
            variant.folder()
        );
        let _ = writeln!(
            summary,
            "| Case | Run | OK | Time | Chunks | Corrections | Sentences changed | Paragraph breaks lost | New linter warnings | Red flags | Missed lints |"
        );
        let _ = writeln!(
            summary,
            "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
        );
        let mut seen_cases: Vec<String> = Vec::new();
        for value in &long {
            let case = value["case"].as_str().unwrap_or_default();
            if !seen_cases.iter().any(|existing| existing == case) {
                seen_cases.push(case.to_owned());
            }
            let run = value["run"].as_u64().unwrap_or(0);
            let ok = value["ok"].as_bool().unwrap_or(false);
            let wall_ms = value["wallMs"].as_u64().unwrap_or(0);
            if ok {
                let red_flags = value["redFlagCount"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "n/a".to_owned());
                let missed = value["missedSubstantiveLintCount"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "n/a".to_owned());
                let _ = writeln!(
                    summary,
                    "| `{case}` | {run} | yes | {} | {} | {} | {}/{} | {} | {} | {red_flags} | {missed} |",
                    format_seconds(wall_ms),
                    value["chunks"],
                    value["corrections"],
                    value["sentencesChanged"],
                    value["originalSentences"],
                    value["paragraphBreaksLost"],
                    value["newLinterWarnings"].as_array().map_or(0, Vec::len),
                );
            } else {
                let error = value["error"].as_str().unwrap_or("error");
                let _ = writeln!(
                    summary,
                    "| `{case}` | {run} | no: `{}` | {} | n/a | n/a | n/a | n/a | n/a | n/a | n/a |",
                    error.replace('|', "\\|"),
                    format_seconds(wall_ms)
                );
            }
        }
        let _ = writeln!(summary);

        // Run-to-run instability summary per long case
        for case in &seen_cases {
            let outputs = read_case_outputs(&variant_dir, case);
            if outputs.len() >= 2 {
                let (unique, unstable) = run_instability(&outputs);
                let _ = writeln!(
                    summary,
                    "- `{case}` stability across {} runs: {unique} unique output(s), {unstable} unstable sentence(s).",
                    outputs.len()
                );
            }
        }
        let _ = writeln!(summary);
    }

    let summary_path = out_dir.join("summary.md");
    fs::write(&summary_path, summary)
        .map_err(|error| format!("couldn't write {}: {error}", summary_path.display()))
}

pub async fn run() -> Result<(), String> {
    let cli = Cli::parse()?;
    let config_dir = settings::config_dir()?;
    let settings = settings::load_settings(&config_dir)?;
    let (provider, model) = configured_target(&settings)?;
    let mut short_settings = settings.clone();
    short_settings.context.clear();
    fs::create_dir_all(&cli.out_dir)
        .map_err(|error| format!("couldn't create {}: {error}", cli.out_dir.display()))?;

    if cli.summary_only {
        write_summary(&cli.out_dir, &provider, &model, &settings, cli.temperature)?;
        println!(
            "Wrote summary to {}",
            cli.out_dir.join("summary.md").display()
        );
        return Ok(());
    }

    println!(
        "Stage 3 experiment with provider {:?}, model {:?}, temp {}, long-case context {:?}, short-case context empty; outputs in {}",
        provider.id,
        model,
        cli.temperature,
        settings.context,
        cli.out_dir.display()
    );

    let shorts: Vec<ShortCase> = SHORT_CASES
        .iter()
        .filter(|case| cli.wants_case(case.id, CaseKind::Short))
        .cloned()
        .collect();
    let longs: Vec<LongCase> = long_cases(&eval_dir())?
        .into_iter()
        .filter(|case| cli.wants_case(&case.id, CaseKind::Long))
        .collect();

    let mut failures = 0usize;
    for variant in &cli.variants {
        println!("\nVariant ({}) {}", variant.id(), variant.description());
        for case in &shorts {
            failures += run_case_runs(
                &config_dir,
                &provider,
                &model,
                &settings,
                &short_settings,
                *variant,
                case.id,
                CaseKind::Short,
                case.input,
                &cli.out_dir,
                cli.temperature,
                cli.runs,
                cli.resume,
                Some(&case.expectation),
            )
            .await?;
        }
        for case in &longs {
            let original = fs::read_to_string(&case.path)
                .map_err(|error| format!("couldn't read {}: {error}", case.path.display()))?;
            let _ = &case.reference;
            failures += run_case_runs(
                &config_dir,
                &provider,
                &model,
                &settings,
                &short_settings,
                *variant,
                &case.id,
                CaseKind::Long,
                &original,
                &cli.out_dir,
                cli.temperature,
                cli.runs,
                cli.resume,
                None,
            )
            .await?;
        }
        write_summary(&cli.out_dir, &provider, &model, &settings, cli.temperature)?;
    }

    write_summary(&cli.out_dir, &provider, &model, &settings, cli.temperature)?;
    if failures > 0 {
        return Err(format!("{failures} run(s) failed; see .error.txt files"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_case_expectations_match_the_plan() {
        for case in SHORT_CASES {
            let expected_ok = match case.id {
                "tiths-sentence" | "tiths-sentince" => "This is a sentence.",
                "big-teset" => "Big test. I am curious if this works well or not.",
                "meat-noon" => "We will meet at noon tomorrow.",
                "apples-pears-plums" => "We bought apples, pears, plums.",
                "no-fuss" => "No fuss. No drama. Just the work.",
                "trap-not-very-good" => {
                    "The early drafts were not very good, though they showed promise."
                }
                "trap-noun-layout" => "She designs the layout from scratch every month.",
                "trap-later-then" => {
                    "The meeting adjourned, and a few hours later then moved online."
                }
                "protected-quote-us" => {
                    "The reviewer wrote, \"The color palette feels bold,\" before moving on."
                }
                "protected-url-number" => {
                    "See https://example.org/v2/guide and pay £12.50 by 21 May 2026."
                }
                "repair-broken-parallel" => {
                    "The report aims to cut costs, improve speed, and keep quality high."
                }
                "repair-agreement" => {
                    "The list of items on the table was missing its final page."
                }
                other => panic!("unhandled short case {other}"),
            };
            assert!(
                case.expectation.matches(case.input, expected_ok),
                "{}",
                case.id
            );
        }
    }

    #[test]
    fn all_backends_find_the_samples_and_ignore_kagi() {
        let cases = long_cases(&eval_dir()).unwrap();
        let ids: Vec<&str> = cases.iter().map(|case| case.id.as_str()).collect();
        assert!(ids.contains(&"essay"));
        assert!(!ids.iter().any(|id| id.contains(".kagi")));
    }
}
