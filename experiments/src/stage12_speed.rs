//! Stage 12 speed benchmarks (without giving up Gemma 4 26B quality):
//!
//! 1. Prompt-only sparse JSON (`dg_prompt_only`, NO `response_format: json_schema`)
//!    vs full-chunk `app` baseline across all 13 Stage 7 short cases and long samples.
//! 2. Leaner `<before>`/`<after>` neighbour context:
//!    120 words / 3 sentences (current) vs 80 words / 2 sentences vs 60 words / 2 sentences.
//!
//! Run from repo root:
//!   cargo run --manifest-path experiments/Cargo.toml --release --bin stage12_speed -- --sparse
//!   cargo run --manifest-path experiments/Cargo.toml --release --bin stage12_speed -- --context

#[allow(dead_code)]
mod chunking;
#[allow(dead_code)]
mod sparse;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use proofread_lib::diff::{CorrectionState, DiffResult, diff_corrections, resolve_output};
use proofread_lib::eval::{compare_sentences, evaluate_long_case};
use proofread_lib::llm::chunk::{self, Chunk, ChunkedText};
use proofread_lib::llm::client::{self, CancellationToken};
use proofread_lib::llm::prompts::{self, EDITING_PRINCIPLES, PROOFREAD_TEMPERATURE};
use proofread_lib::settings::{self, Provider};

use crate::sparse::{IndexedChunk, parse_sparse_edits};

const ASYNDETIC_LIST_RULE: &str = "Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\".";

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

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn post_guard_output(original: &str, diff: &DiffResult) -> String {
    let states: Vec<CorrectionState> = diff
        .corrections
        .iter()
        .map(|c| {
            if c.protected || c.guard_rejected || c.optional {
                CorrectionState::Rejected
            } else {
                CorrectionState::Pending
            }
        })
        .collect();
    resolve_output(original, &diff.corrections, &states)
}

fn build_prompt_only_sparse_system_prompt(context: &str, strict: bool) -> String {
    let mut prompt = String::new();
    prompt.push_str("You are a meticulous proofreader and editor. Language/dialect: English (UK).\n");
    prompt.push_str("In the user message, <text> contains numbered sentences like [1] ..., [2] .... <before> and <after>, when present, are neighbouring paragraphs supplied only as read-only context; never edit, quote or return them.\n");
    prompt.push_str("Return ONLY a JSON object with this exact shape: {\"edits\":[{\"id\":1,\"text\":\"...\"}]}\n");
    prompt.push_str("Include ONLY sentences from <text> that actually need a change under the editing principles. Omit unchanged sentences. If no sentences need changes, return {\"edits\":[]}.\n");
    prompt.push_str("Each edit's \"id\" is the 1-based sentence number from <text>, and \"text\" is the full corrected sentence WITHOUT the [id] prefix. No preamble, no explanations, no markdown fences.\n");
    if strict {
        prompt.push_str("Strict reminder: your previous reply was not valid JSON or referenced an invalid sentence id. Reply with ONLY valid JSON matching {\"edits\":[{\"id\":1,\"text\":\"...\"}]} and valid ids from <text>.\n");
    }
    prompt.push_str("Preserve the author's meaning, voice, em dashes and quotation style. Do not translate.\n\nEditing principles:\n");
    for (idx, p) in EDITING_PRINCIPLES.iter().enumerate() {
        prompt.push_str(&format!("{}. {p}\n", idx + 1));
    }
    prompt.push('\n');
    prompt.push_str(ASYNDETIC_LIST_RULE);
    prompt.push('\n');
    let ctx = context.trim();
    if !ctx.is_empty() {
        prompt.push_str("\nUser rules (highest priority, follow exactly): ");
        prompt.push_str(ctx);
        prompt.push('\n');
    }
    prompt
}

async fn run_prompt_only_sparse(
    provider: &Provider,
    model: &str,
    context: &str,
    text: &str,
    timeout: Duration,
) -> Result<(String, u64, usize), String> {
    let chunked = chunk::split_text(text);
    let cancel = CancellationToken::new();
    let started = Instant::now();
    let mut corrected_chunks = Vec::with_capacity(chunked.chunks.len());
    let mut retries = 0usize;

    for ch in &chunked.chunks {
        let indexed = IndexedChunk::from_chunk(&ch.text);
        let numbered = indexed.render_numbered();
        let user_msg =
            prompts::build_chunk_user_message(&numbered, ch.before.as_deref(), ch.after.as_deref());
        let mut attempts = 0;
        loop {
            attempts += 1;
            let sys = build_prompt_only_sparse_system_prompt(context, attempts > 1);
            // Prompt-only JSON: uses plain `stream_chat` WITHOUT `response_format: json_schema`.
            let outcome = client::stream_chat(
                provider,
                model,
                &sys,
                &user_msg,
                PROOFREAD_TEMPERATURE,
                timeout,
                &cancel,
                |_| {},
            )
            .await
            .map_err(|e| e.to_string())?;

            match parse_sparse_edits(&outcome.raw, indexed.sentences.len()) {
                Ok(edits) => {
                    let rebuilt = indexed.apply_edits(&edits)?;
                    corrected_chunks.push(rebuilt);
                    break;
                }
                Err(err) if attempts == 1 => {
                    retries += 1;
                    eprintln!("    [sparse retry: {err}]");
                }
                Err(err) => {
                    return Err(format!("sparse parse failed after retry: {err}"));
                }
            }
        }
    }
    Ok((
        chunked.join_corrected(&corrected_chunks),
        started.elapsed().as_millis() as u64,
        retries,
    ))
}

fn split_with_context_cap(text: &str, max_words: usize, max_sentences: usize) -> ChunkedText {
    let base = chunk::split_text(text);
    let chunks: Vec<Chunk> = base
        .chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let before = (i > 0)
                .then(|| chunk::cap_before_context(&base.chunks[i - 1].text, max_words, max_sentences))
                .filter(|s| !s.is_empty());
            let after = (i + 1 < base.chunks.len())
                .then(|| chunk::cap_after_context(&base.chunks[i + 1].text, max_words, max_sentences))
                .filter(|s| !s.is_empty());
            Chunk {
                text: c.text.clone(),
                separator_after: c.separator_after.clone(),
                before,
                after,
            }
        })
        .collect();
    ChunkedText {
        leading: base.leading,
        chunks,
    }
}

async fn run_full_with_context_cap(
    provider: &Provider,
    model: &str,
    context: &str,
    text: &str,
    max_words: usize,
    max_sentences: usize,
    timeout: Duration,
) -> Result<(String, u64, usize), String> {
    let chunked = split_with_context_cap(text, max_words, max_sentences);
    let cancel = CancellationToken::new();
    let started = Instant::now();
    let mut corrected = Vec::with_capacity(chunked.chunks.len());
    let mut context_words_total = 0usize;

    for ch in &chunked.chunks {
        context_words_total += ch
            .before
            .as_deref()
            .map_or(0, |s| s.split_whitespace().count())
            + ch.after
                .as_deref()
                .map_or(0, |s| s.split_whitespace().count());
        let has_nb = ch.before.is_some() || ch.after.is_some();
        let sys = prompts::build_chunk_system_prompt(context, false, &ch.text, &[], has_nb);
        let usr = prompts::build_chunk_user_message(&ch.text, ch.before.as_deref(), ch.after.as_deref());
        let out = client::stream_chat(
            provider,
            model,
            &sys,
            &usr,
            PROOFREAD_TEMPERATURE,
            timeout,
            &cancel,
            |_| {},
        )
        .await
        .map_err(|e| e.to_string())?;
        corrected.push(out.cleanup.text);
    }
    Ok((
        chunked.join_corrected(&corrected),
        started.elapsed().as_millis() as u64,
        context_words_total,
    ))
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run_sparse = args.is_empty() || args.iter().any(|a| a == "--sparse");
    let run_context = args.is_empty() || args.iter().any(|a| a == "--context");
    let include_essay = args.iter().any(|a| a == "--essay");

    let config_dir = settings::config_dir().expect("config dir");
    let cfg = settings::load_settings(&config_dir).expect("load settings");
    let provider = Provider::find(&cfg.providers, &cfg.provider)
        .cloned()
        .expect("configured provider");
    let model = cfg.model.trim().to_owned();
    let timeout = Duration::from_secs(u64::from(cfg.request_timeout_sec.max(120)));

    if run_sparse {
        println!("=== Stage 12 Exp 1: Prompt-only sparse JSON (NO json_schema) on {model} ===");
        let mut raw_pass = 0usize;
        let mut guard_pass = 0usize;
        let mut total_ms = 0u64;
        let mut total_retries = 0usize;

        for case in SHORT_CASES {
            print!("  [{}] ... ", case.id);
            match run_prompt_only_sparse(&provider, &model, "", case.input, timeout).await {
                Ok((out, ms, retries)) => {
                    let diff = diff_corrections(case.input, &out, &[]);
                    let guarded = post_guard_output(case.input, &diff);
                    let r_ok = case.expectation.matches(case.input, &out);
                    let g_ok = case.expectation.matches(case.input, &guarded);
                    if r_ok {
                        raw_pass += 1;
                    }
                    if g_ok {
                        guard_pass += 1;
                    }
                    total_ms += ms;
                    total_retries += retries;
                    println!(
                        "raw={} guard={} ({:.1}s, retries={}) -> {:?}",
                        if r_ok { "PASS" } else { "FAIL" },
                        if g_ok { "PASS" } else { "FAIL" },
                        ms as f64 / 1000.0,
                        retries,
                        guarded
                    );
                }
                Err(err) => println!("ERROR: {err}"),
            }
        }
        println!(
            "Short totals (prompt-only sparse): raw {raw_pass}/13, post-guard {guard_pass}/13, total {:.1}s, retries={total_retries}\n",
            total_ms as f64 / 1000.0
        );

        let eval_dir = repo_root().join("samples/eval");
        let long_ids: Vec<&str> = if include_essay {
            vec!["aif", "gadfly", "cheese", "spoon", "essay"]
        } else {
            vec!["aif", "gadfly", "cheese", "spoon"]
        };
        for id in long_ids {
            let orig = fs::read_to_string(eval_dir.join(format!("{id}.txt"))).expect("read sample");
            let reference = fs::read_to_string(eval_dir.join(format!("{id}.kagi2.txt"))).ok();
            let p1_cached = fs::read_to_string(
                eval_dir.join(format!("out/stage7-p1-long/{id}.run1.guarded.txt")),
            )
            .or_else(|_| {
                fs::read_to_string(eval_dir.join(format!("out/stage7-long/{id}.run1.guarded.txt")))
            })
            .ok();

            print!("  [{id}.txt] sparse prompt-only ... ");
            match run_prompt_only_sparse(&provider, &model, &cfg.context, &orig, timeout).await {
                Ok((out, ms, retries)) => {
                    let diff = diff_corrections(&orig, &out, &[]);
                    let guarded = post_guard_output(&orig, &diff);
                    let eval = evaluate_long_case(&orig, &guarded, reference.as_deref());
                    let delta_p1 = p1_cached
                        .as_deref()
                        .map(|p1| compare_sentences(p1, &guarded).changed_count())
                        .unwrap_or(0);
                    let overlap = eval
                        .reference_overlap()
                        .map(|o| format!("{}/{}", o.shared, o.reference_changed))
                        .unwrap_or_else(|| "n/a".to_owned());
                    let guard_rej = diff.corrections.iter().filter(|c| c.guard_rejected).count();
                    let prot = diff.corrections.iter().filter(|c| c.protected).count();
                    println!(
                        "{:.1}s (retries={}) | sent {}/{} | overlap {overlap} | para_lost {} | corr {} (prot={prot}, guard={guard_rej}) | delta_vs_p1={delta_p1} sent",
                        ms as f64 / 1000.0,
                        retries,
                        eval.sentences.changed_count(),
                        eval.sentences.original_sentences,
                        eval.paragraphs.lost,
                        diff.corrections.len()
                    );
                }
                Err(err) => println!("ERROR: {err}"),
            }
        }
    }

    if run_context {
        println!("\n=== Stage 12 Exp 2: Leaner <before>/<after> neighbour context on {model} ===");
        let eval_dir = repo_root().join("samples/eval");
        let long_ids: Vec<&str> = if include_essay {
            vec!["cheese", "spoon", "essay"]
        } else {
            vec!["cheese", "spoon"]
        };
        let caps = [(120usize, 3usize), (80, 2), (60, 2)];

        for id in long_ids {
            let orig = fs::read_to_string(eval_dir.join(format!("{id}.txt"))).expect("read sample");
            let p1_cached = fs::read_to_string(
                eval_dir.join(format!("out/stage7-p1-long/{id}.run1.guarded.txt")),
            )
            .or_else(|_| {
                fs::read_to_string(eval_dir.join(format!("out/stage7-long/{id}.run1.guarded.txt")))
            })
            .ok();
            println!("\n--- {id}.txt ---");
            for (max_w, max_s) in caps {
                print!("  cap {max_w}w/{max_s}s ... ");
                match run_full_with_context_cap(
                    &provider,
                    &model,
                    &cfg.context,
                    &orig,
                    max_w,
                    max_s,
                    timeout,
                )
                .await
                {
                    Ok((out, ms, ctx_words)) => {
                        let diff = diff_corrections(&orig, &out, &[]);
                        let guarded = post_guard_output(&orig, &diff);
                        let eval = evaluate_long_case(&orig, &guarded, None);
                        let delta_p1 = p1_cached
                            .as_deref()
                            .map(|p1| compare_sentences(p1, &guarded).changed_count())
                            .unwrap_or(0);
                        println!(
                            "{:.1}s | ctx_words={ctx_words} | sent {}/{} | corr {} | delta_vs_stage7={delta_p1} sent",
                            ms as f64 / 1000.0,
                            eval.sentences.changed_count(),
                            eval.sentences.original_sentences,
                            diff.corrections.len(),
                        );
                    }
                    Err(err) => println!("ERROR: {err}"),
                }
            }
        }
    }
}
