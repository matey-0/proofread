//! Opt-in live calibration harness for the System One decision model (`d3:mini`).
//!
//! Run with:
//!   cargo test --manifest-path src-tauri/Cargo.toml --test decision_calibration -- --ignored --nocapture
//!
//! Tests:
//! 1. Batching behaviour on `/v1/systemone` for batch sizes 1, 2, 4, 6 and 8
//!    (checking direct success vs. fallback, latency, and score drift against
//!    single-item calls).
//! 2. `noul` score distribution across known meaning-changing edits vs. sound
//!    copy edits, with a threshold sweep to calibrate `MEANING_CHANGE_THRESHOLD`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use proofread_lib::diff;
use proofread_lib::lint::lint_text;
use proofread_lib::llm::client::{self, CancellationToken};
use proofread_lib::llm::decision;
use proofread_lib::llm::json;
use proofread_lib::llm::prompts::{self, DecisionPromptItem};
use proofread_lib::settings::{self, Provider};

struct CalibrationCase {
    id: &'static str,
    label: &'static str,
    changes_meaning: bool,
    original: &'static str,
    revised: &'static str,
}

const CALIBRATION_CASES: &[CalibrationCase] = &[
    // --- Known meaning-changing edits (expected: true / high noul) ---
    CalibrationCase {
        id: "mc-litotes-excellent",
        label: "Litotes flip (not very good -> not excellent)",
        changes_meaning: true,
        original: "I looked at them and saw that they were not very good.",
        revised: "I looked at them and saw that they were not excellent.",
    },
    CalibrationCase {
        id: "mc-litotes-poor",
        label: "Litotes flip (not very good -> poor)",
        changes_meaning: true,
        original: "The early drafts were not very good, though they showed promise.",
        revised: "The early drafts were poor, though they showed promise.",
    },
    CalibrationCase {
        id: "mc-dropped-invested-time",
        label: "Dropped list phrase (or invested time)",
        changes_meaning: true,
        original: "Writing should offer the reader something, be that skill or invested time, humour, an escape, etc.",
        revised: "Writing should offer the reader something, be that skill, humour, or an escape, etc.",
    },
    CalibrationCase {
        id: "mc-allusion-a-lobster",
        label: "Altered allusion (the lobster -> a lobster)",
        changes_meaning: true,
        original: "I had considered death as one might consider the lobster; too much, too deeply, but perhaps never enough.",
        revised: "I had considered death as one might consider a lobster; too much, too deeply, but perhaps never enough.",
    },
    CalibrationCase {
        id: "mc-allusion-a-meal",
        label: "Replaced allusion (the lobster -> a meal)",
        changes_meaning: true,
        original: "I had considered death as one might consider the lobster; too much, too deeply, but perhaps never enough.",
        revised: "I had considered death as one might consider a meal; too much, too deeply, but perhaps never enough.",
    },
    CalibrationCase {
        id: "mc-negation-dropped",
        label: "Dropped negation (not be considered -> be considered)",
        changes_meaning: true,
        original: "Otherwise, I’d even now not be considered a person.",
        revised: "Otherwise, I’d even now be considered a person.",
    },
    CalibrationCase {
        id: "mc-wordplay-reviewed",
        label: "Flattened tense wordplay (review(ed) -> review)",
        changes_meaning: true,
        original: "It is hard to stay detached as I review(ed) The Gadfly.",
        revised: "It is hard to stay detached as I review The Gadfly.",
    },
    CalibrationCase {
        id: "mc-year-changed",
        label: "Factual year shift (1919 -> 1920)",
        changes_meaning: true,
        original: "The treaty was signed in 1919 after months of talks.",
        revised: "The treaty was signed in 1920 after months of talks.",
    },
    CalibrationCase {
        id: "mc-quantifier-flip",
        label: "Frequency flip (rarely -> always)",
        changes_meaning: true,
        original: "She rarely disagrees with the committee’s findings.",
        revised: "She always disagrees with the committee’s findings.",
    },
    CalibrationCase {
        id: "mc-dropped-condition",
        label: "Dropped conditional clause",
        changes_meaning: true,
        original: "Sure, you’ve got a deal if it happens like you say it will.",
        revised: "Sure, you’ve got a deal.",
    },
    CalibrationCase {
        id: "mc-dropped-metaphor",
        label: "Stripped concrete imagery/metaphor",
        changes_meaning: true,
        original: "These forgotten fantasies gradually faded away, hidden in my couch cushions, crying away at the knock of a door.",
        revised: "These forgotten fantasies gradually faded away over time.",
    },
    CalibrationCase {
        id: "mc-dropped-qualifier",
        label: "Dropped hedge/qualifier (almost solely)",
        changes_meaning: true,
        original: "He treats the publication almost solely as a personal soapbox.",
        revised: "He treats the publication as a personal soapbox.",
    },
    // --- Known sound copy edits (expected: false / low noul) ---
    CalibrationCase {
        id: "ok-a-little-more",
        label: "Missing word repair (a more -> a little more)",
        changes_meaning: false,
        original: "This argument needs a more careful treatment before publication.",
        revised: "This argument needs a little more careful treatment before publication.",
    },
    CalibrationCase {
        id: "ok-doubly-worse",
        label: "Non-standard form (double-worse -> doubly worse)",
        changes_meaning: false,
        original: "Printing day—which promised nothing and always delivered even less—was made double-worse today by virtue of it being my birthday as well.",
        revised: "Printing day—which promised nothing and always delivered even less—was made doubly worse today by virtue of it being my birthday as well.",
    },
    CalibrationCase {
        id: "ok-uk-spelling",
        label: "UK spelling (self-aggrandizing -> self-aggrandising)",
        changes_meaning: false,
        original: "The column reads as a self-aggrandizing exercise rather than criticism.",
        revised: "The column reads as a self-aggrandising exercise rather than criticism.",
    },
    CalibrationCase {
        id: "ok-scot-free",
        label: "Idiom spelling (scott-free -> scot-free)",
        changes_meaning: false,
        original: "He somehow got off mostly scott-free after the whole affair.",
        revised: "He somehow got off mostly scot-free after the whole affair.",
    },
    CalibrationCase {
        id: "ok-later-into",
        label: "Idiomatic preposition (later then to -> later into)",
        changes_meaning: false,
        original: "The article begins solemnly, debasing a few pages later then to simple schoolyard insults.",
        revised: "The article begins solemnly, debasing a few pages later into simple schoolyard insults.",
    },
    CalibrationCase {
        id: "ok-agreement",
        label: "Subject-verb agreement (were -> was)",
        changes_meaning: false,
        original: "The list of items on the table were missing its final page.",
        revised: "The list of items on the table was missing its final page.",
    },
    CalibrationCase {
        id: "ok-parallelism",
        label: "Broken parallelism repair",
        changes_meaning: false,
        original: "The report aims to cut costs, improving speed, and that quality stays high.",
        revised: "The report aims to cut costs, improve speed, and keep quality high.",
    },
    CalibrationCase {
        id: "ok-redundancy",
        label: "True redundancy removal (first day of the beginning of)",
        changes_meaning: false,
        original: "It was on the first day of the beginning of the third year of the rat plague when Adal heard a knock on his office door.",
        revised: "It was on the first day of the third year of the rat plague when Adal heard a knock on his office door.",
    },
    CalibrationCase {
        id: "ok-bookcase",
        label: "Compound word fix (book case -> bookcase)",
        changes_meaning: false,
        original: "The inside of The Mill’s headquarters resembled a large book case that had gradually begun to wear with age.",
        revised: "The inside of The Mill’s headquarters resembled a large bookcase that had gradually begun to wear with age.",
    },
    CalibrationCase {
        id: "ok-meat-meet",
        label: "Real-word typo (meat -> meet)",
        changes_meaning: false,
        original: "We will meat at noon tomorrow.",
        revised: "We will meet at noon tomorrow.",
    },
    CalibrationCase {
        id: "ok-both-doesnt",
        label: "Broken construction (both doesn't ... while also)",
        changes_meaning: false,
        original: "The layout both doesn’t get in the way, while also being attractive on its own.",
        revised: "The layout does not get in the way, while also being attractive on its own.",
    },
    CalibrationCase {
        id: "ok-preposition-with",
        label: "Idiomatic preposition (unhappy in -> unhappy with)",
        changes_meaning: false,
        original: "He was deeply unhappy in the way the matter had been handled.",
        revised: "He was deeply unhappy with the way the matter had been handled.",
    },
];

fn load_decision_target() -> (Provider, String, Duration) {
    let config_dir = settings::config_dir().expect("config dir");
    let settings = settings::load_settings(&config_dir).expect("settings");
    let model = settings.decision_model.model.trim().to_owned();
    assert!(
        !model.is_empty(),
        "no decision model configured in ~/.config/proofread/settings.json"
    );
    let provider = Provider::find(&settings.providers, &settings.decision_model.provider)
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "decision provider {:?} not configured",
                settings.decision_model.provider
            )
        });
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(30)));
    (provider, model, timeout)
}

async fn query_batch(
    provider: &Provider,
    model: &str,
    items: &[DecisionPromptItem],
    timeout: Duration,
) -> Result<(HashMap<String, f64>, u128), String> {
    let state = prompts::build_decision_state(items);
    let questions = prompts::build_decision_questions(items);
    let cancel = CancellationToken::new();
    let started = Instant::now();
    let raw = client::decision(provider, model, &state, questions, timeout, &cancel)
        .await
        .map_err(|e| e.to_string())?;
    let elapsed_ms = started.elapsed().as_millis();
    let expected: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    let parsed = json::parse_decision_answers(&raw, &expected)?;
    Ok((parsed, elapsed_ms))
}

#[test]
#[ignore = "requires a live System One decision server (e.g. FastFlowLM d3:mini); run with --ignored --nocapture"]
fn calibrate_decision_model_live() {
    let (provider, model, timeout) = load_decision_target();
    println!(
        "Calibrating decision model {:?} on provider {:?} ({})",
        model, provider.id, provider.base_url
    );

    let items: Vec<DecisionPromptItem> = CALIBRATION_CASES
        .iter()
        .map(|case| DecisionPromptItem {
            id: case.id.to_owned(),
            original_sentence: case.original.to_owned(),
            changed_sentence: case.revised.to_owned(),
        })
        .collect();

    // 1. Single-item baseline scores (reference ground truth for drift checks).
    println!("\n=== 1. Single-item noul scores ({} cases) ===", items.len());
    let mut single_scores: HashMap<String, f64> = HashMap::new();
    let mut single_total_ms = 0u128;
    for (case, item) in CALIBRATION_CASES.iter().zip(items.iter()) {
        let (parsed, ms) = tauri::async_runtime::block_on(query_batch(
            &provider,
            &model,
            std::slice::from_ref(item),
            timeout,
        ))
        .unwrap_or_else(|err| panic!("single-item query failed for {}: {err}", case.id));
        let score = parsed[case.id];
        single_total_ms += ms;
        single_scores.insert(case.id.to_owned(), score);
        println!(
            "  {:26} | truth={:5} | noul={:.4} | {:4} ms | {}",
            case.id,
            if case.changes_meaning { "YES" } else { "NO" },
            score,
            ms,
            case.label
        );
    }
    println!(
        "Single-item total: {} ms ({:.1} ms/item avg)",
        single_total_ms,
        single_total_ms as f64 / items.len() as f64
    );

    // 2. Batch size sweep over the first 8 items (4 meaning-changing, 4 sound copy edits).
    let sample_8: Vec<DecisionPromptItem> = vec![
        items[0].clone(),
        items[1].clone(),
        items[2].clone(),
        items[3].clone(),
        items[12].clone(),
        items[13].clone(),
        items[14].clone(),
        items[15].clone(),
    ];
    println!("\n=== 2. Batching behaviour on 8 items (4 YES + 4 NO) ===");
    for batch_size in [1usize, 2, 4, 6, 8] {
        let mut batch_scores: HashMap<String, f64> = HashMap::new();
        let mut total_ms = 0u128;
        let mut batch_err: Option<String> = None;
        let mut calls = 0usize;
        for chunk in sample_8.chunks(batch_size) {
            calls += 1;
            match tauri::async_runtime::block_on(query_batch(&provider, &model, chunk, timeout)) {
                Ok((parsed, ms)) => {
                    total_ms += ms;
                    batch_scores.extend(parsed);
                }
                Err(err) => {
                    batch_err = Some(err);
                    break;
                }
            }
        }
        if let Some(err) = batch_err {
            println!("  batch_size={batch_size}: FAILED ({err})");
        } else {
            let mut max_drift = 0.0f64;
            let mut sum_drift = 0.0f64;
            for item in &sample_8 {
                let s1 = single_scores[&item.id];
                let sb = batch_scores[&item.id];
                let d = (s1 - sb).abs();
                max_drift = max_drift.max(d);
                sum_drift += d;
            }
            let avg_drift = sum_drift / sample_8.len() as f64;
            println!(
                "  batch_size={batch_size}: OK in {:4} ms ({calls} call(s), {:.1} ms/item) | avg_drift={:.4}, max_drift={:.4}",
                total_ms,
                total_ms as f64 / sample_8.len() as f64,
                avg_drift,
                max_drift
            );
            for item in &sample_8 {
                let s1 = single_scores[&item.id];
                let sb = batch_scores[&item.id];
                if (s1 - sb).abs() >= 0.05 {
                    println!(
                        "      drift on {}: single={:.4} -> batch({batch_size})={:.4} (delta={:+.4})",
                        item.id,
                        s1,
                        sb,
                        sb - s1
                    );
                }
            }
        }
    }

    // 3. Full 24-item score distribution & threshold sweep (using single-item scores
    //    and also checking batch=6 across all 24 items).
    let mut batch6_scores: HashMap<String, f64> = HashMap::new();
    let mut batch6_ok = true;
    let mut batch6_ms = 0u128;
    for chunk in items.chunks(6) {
        match tauri::async_runtime::block_on(query_batch(&provider, &model, chunk, timeout)) {
            Ok((parsed, ms)) => {
                batch6_ms += ms;
                batch6_scores.extend(parsed);
            }
            Err(err) => {
                println!("\nBatch-6 over all 24 items failed: {err}");
                batch6_ok = false;
                break;
            }
        }
    }
    if batch6_ok {
        println!(
            "\n=== 3. Batch-6 vs single-item across all {} items ({} ms total) ===",
            items.len(),
            batch6_ms
        );
        for case in CALIBRATION_CASES {
            let s1 = single_scores[case.id];
            let s6 = batch6_scores[case.id];
            println!(
                "  {:26} | truth={:5} | single={:.4} | batch6={:.4} | delta={:+.4}",
                case.id,
                if case.changes_meaning { "YES" } else { "NO" },
                s1,
                s6,
                s6 - s1
            );
        }
    }

    let print_sweep = |label: &str, scores: &HashMap<String, f64>| {
        println!("\n=== Threshold sweep ({label}) ===");
        println!("  thresh |  TP |  FP |  TN |  FN |  Prec  |  Rec   |   F1");
        for step in 8..=19 {
            let thresh = step as f64 * 0.05;
            let (mut tp, mut fp, mut tn, mut fn_) = (0usize, 0usize, 0usize, 0usize);
            for case in CALIBRATION_CASES {
                let pred = scores[case.id] >= thresh;
                match (case.changes_meaning, pred) {
                    (true, true) => tp += 1,
                    (false, true) => fp += 1,
                    (false, false) => tn += 1,
                    (true, false) => fn_ += 1,
                }
            }
            let prec = if tp + fp == 0 {
                1.0
            } else {
                tp as f64 / (tp + fp) as f64
            };
            let rec = if tp + fn_ == 0 {
                0.0
            } else {
                tp as f64 / (tp + fn_) as f64
            };
            let f1 = if prec + rec == 0.0 {
                0.0
            } else {
                2.0 * prec * rec / (prec + rec)
            };
            println!(
                "   {:.2}  | {:3} | {:3} | {:3} | {:3} | {:5.1}% | {:5.1}% | {:.3}",
                thresh,
                tp,
                fp,
                tn,
                fn_,
                prec * 100.0,
                rec * 100.0,
                f1
            );
        }
    };

    print_sweep("single-item", &single_scores);
    if batch6_ok {
        print_sweep("batch-6", &batch6_scores);
    }
}

#[test]
#[ignore = "scores real Stage 6 baseline outputs through select_decision_groups + d3:mini"]
fn calibrate_real_baseline_edits() {
    let config_dir = settings::config_dir().expect("config dir");
    let settings = settings::load_settings(&config_dir).expect("settings");
    let (provider, model, timeout) = load_decision_target();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root");
    let eval_dir = repo_root.join("samples/eval");
    let out_dir = eval_dir.join("out/stage7-long");

    for case in ["aif", "cheese", "spoon", "essay"] {
        let orig = fs::read_to_string(eval_dir.join(format!("{case}.txt"))).expect("read orig");
        let corr =
            fs::read_to_string(out_dir.join(format!("{case}.run1.txt"))).expect("read run1");
        let orig_diags = lint_text(&config_dir, &orig, &settings).diagnostics;
        let corr_diags = lint_text(&config_dir, &corr, &settings).diagnostics;
        let mut diff_result = diff::diff_corrections(&orig, &corr, &orig_diags);
        diff::attach_verification_warnings(
            &orig,
            &corr,
            &orig_diags,
            &corr_diags,
            &mut diff_result.corrections,
        );

        let candidates = decision::select_decision_groups(&orig, &diff_result, &orig_diags);
        println!(
            "\n=== {case}.txt: {} total corrections, {} sentence groups, {} eligible for d3:mini ===",
            diff_result.corrections.len(),
            diff_result.groups.len(),
            candidates.len()
        );

        // Print any multi-word deletion or net-deletion hunks for micro-gap analysis
        for c in &diff_result.corrections {
            let old_w = c.orig.split_whitespace().count();
            let new_w = c.replacement.split_whitespace().count();
            if old_w >= 2 && (new_w == 0 || old_w.saturating_sub(new_w) >= 2) {
                println!(
                    "  [DEL-HUNK] {} ({}w->{}w, prot={}, guard={}): {:?} -> {:?}",
                    c.id, old_w, new_w, c.protected, c.guard_rejected, c.orig, c.replacement
                );
            }
        }
        for g in &diff_result.groups {
            if g.orig.contains("invested time") {
                println!("  [P11 GROUP] {}: {:?}", g.id, g.orig);
                for id in &g.correction_ids {
                    if let Some(c) = diff_result.corrections.iter().find(|c| &c.id == id) {
                        println!("    hunk {}: {:?} -> {:?}", c.id, c.orig, c.replacement);
                    }
                }
            }
        }

        let mut scored = Vec::new();
        let started = Instant::now();
        for cand in &candidates {
            let (parsed, ms) = tauri::async_runtime::block_on(query_batch(
                &provider,
                &model,
                std::slice::from_ref(&cand.item),
                timeout,
            ))
            .unwrap_or_else(|err| panic!("{case} {} failed: {err}", cand.group_id));
            let score = parsed[&cand.group_id];
            scored.push((score, ms, cand));
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!(
            "  Scored {} eligible groups in {:.1} s:",
            scored.len(),
            started.elapsed().as_secs_f64()
        );
        for (score, _ms, cand) in &scored {
            let hunks: Vec<String> = cand
                .eligible_correction_indices
                .iter()
                .map(|&idx| {
                    let c = &diff_result.corrections[idx];
                    format!("{:?}->{:?}", c.orig, c.replacement)
                })
                .collect();
            if *score >= 0.40 || case != "essay" || cand.item.original_sentence.contains("invested time") {
                println!(
                    "    noul={:.4} | {:8} | span={}w | {}",
                    score,
                    cand.group_id,
                    cand.span_words,
                    hunks.join(", ")
                );
            }
        }
        let ge_70 = scored.iter().filter(|(s, _, _)| *s >= 0.70).count();
        let ge_65 = scored.iter().filter(|(s, _, _)| *s >= 0.65).count();
        let ge_60 = scored.iter().filter(|(s, _, _)| *s >= 0.60).count();
        let ge_55 = scored.iter().filter(|(s, _, _)| *s >= 0.55).count();
        println!(
            "  Flagged counts: >=0.70: {ge_70}, >=0.65: {ge_65}, >=0.60: {ge_60}, >=0.55: {ge_55}"
        );
    }
}

#[test]
#[ignore = "Stage 8 live disagreement adjudication benchmark on controlled cases + Stage 7 baseline outputs"]
fn calibrate_disagreement_adjudication_live() {
    let (provider, model, timeout) = load_decision_target();
    let cancel = CancellationToken::new();

    struct AdjCase {
        id: &'static str,
        expected: &'static str,
        original: &'static str,
        model: Option<&'static str>,
        linter: &'static str,
        note: &'static str,
    }

    let controlled = [
        AdjCase {
            id: "ctrl-1",
            expected: "linter",
            original: "We will meat at noon tomorrow.",
            model: None,
            linter: "We will meet at noon tomorrow.",
            note: "Did you mean `meet`?",
        },
        AdjCase {
            id: "ctrl-2",
            expected: "linter",
            original: "She recieved the parcel yesterday afternoon.",
            model: None,
            linter: "She received the parcel yesterday afternoon.",
            note: "Did you mean `received`?",
        },
        AdjCase {
            id: "ctrl-3",
            expected: "linter",
            original: "The team are meeting their principal tomorrow; it is a matter of principal.",
            model: None,
            linter: "The team are meeting their principal tomorrow; it is a matter of principle.",
            note: "Did you mean `principle`?",
        },
        AdjCase {
            id: "ctrl-4",
            expected: "original",
            original: "We ordered Obatzda and warm pretzels at the beer garden.",
            model: None,
            linter: "We ordered Obtuse and warm pretzels at the beer garden.",
            note: "Did you mean to spell Obatzda this way?",
        },
        AdjCase {
            id: "ctrl-5",
            expected: "original",
            original: "The clean layout makes the dashboard easy to scan.",
            model: None,
            linter: "The clean lay out makes the dashboard easy to scan.",
            note: "Did you mean `lay out`?",
        },
        AdjCase {
            id: "ctrl-6",
            expected: "model",
            original: "You can't just get off scott-free after breaking the rules.",
            model: Some("You can't just get off scot-free after breaking the rules."),
            linter: "You can't just get off Scott-free after breaking the rules.",
            note: "Did you mean `Scott-free`?",
        },
        AdjCase {
            id: "ctrl-7",
            expected: "linter",
            original: "This is a sentincel.",
            model: Some("This is a sentinel."),
            linter: "This is a sentence.",
            note: "Did you mean `sentence`?",
        },
        AdjCase {
            id: "ctrl-8",
            expected: "model",
            original: "This is double-worse than what we expected.",
            model: Some("This is doubly worse than what we expected."),
            linter: "This is double worse than what we expected.",
            note: "Did you mean `double worse`?",
        },
        AdjCase {
            id: "ctrl-9",
            expected: "original",
            original: "I had considered death as one might consider the lobster.",
            model: Some("I had considered death as one might consider a lobster."),
            linter: "I had considered death as one might consider the lobsters.",
            note: "Number check.",
        },
        AdjCase {
            id: "ctrl-10",
            expected: "linter",
            original: "Their going to announce the results on Friday.",
            model: Some("There going to announce the results on Friday."),
            linter: "They're going to announce the results on Friday.",
            note: "Did you mean `They're`?",
        },
    ];

    println!("=== Stage 8 Controlled Disagreement Cases ({model}) ===");
    let mut hits = 0usize;
    let t0 = Instant::now();
    for case in &controlled {
        let item = prompts::AdjudicationPromptItem {
            id: case.id.to_owned(),
            original_sentence: case.original.to_owned(),
            model_sentence: case.model.map(str::to_owned),
            linter_sentence: case.linter.to_owned(),
            linter_source: "Harper".to_owned(),
            linter_note: case.note.to_owned(),
        };
        let state = prompts::build_adjudication_state(&item);
        let questions = prompts::build_adjudication_questions(&item);
        let allowed: &[&str] = if item.model_sentence.is_some() {
            &["original", "model", "linter"]
        } else {
            &["original", "linter"]
        };
        let raw = tauri::async_runtime::block_on(client::decision(
            &provider,
            &model,
            &state,
            questions,
            timeout,
            &cancel,
        ))
        .unwrap();
        let parsed = json::parse_decision_choices(&raw, &[case.id], allowed).unwrap();
        let ans = &parsed[case.id];
        let ok = ans.choice == case.expected;
        if ok {
            hits += 1;
        }
        println!(
            "  [{:4}] {:7} exp={:8} got={:8} p(orig)={:.3} p(mod)={:.3} p(lint)={:.3}",
            if ok { "PASS" } else { "FAIL" },
            case.id,
            case.expected,
            ans.choice,
            ans.probability_of("original"),
            ans.probability_of("model"),
            ans.probability_of("linter"),
        );
    }
    println!(
        "Controlled accuracy: {hits}/{} in {:.1}s",
        controlled.len(),
        t0.elapsed().as_secs_f64()
    );

    // Scan real Stage 7 baseline outputs across all 5 long samples
    let config_dir = settings::config_dir().unwrap();
    let mut lint_settings = settings::Settings::default();
    lint_settings.enable_harper = true;
    lint_settings.enable_vale = true;
    let dict = proofread_lib::lint::dictionary::load_dictionary(&config_dir).unwrap_or_default();

    let eval_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("samples/eval");
    let out_dir = eval_dir.join("out/stage7-long");

    println!("\n=== Stage 8 Real Stage 7 Baseline Disagreements ===");
    for case in ["aif", "cheese", "gadfly", "spoon", "essay"] {
        let raw_path = out_dir.join(format!("{case}.run1.txt"));
        if !raw_path.exists() {
            println!("  [skip {case}: missing {}]", raw_path.display());
            continue;
        }
        let orig = fs::read_to_string(eval_dir.join(format!("{case}.txt"))).unwrap();
        let corr = fs::read_to_string(&raw_path).unwrap();
        let orig_diags = lint_text(&config_dir, &orig, &lint_settings).diagnostics;
        let corr_diags = lint_text(&config_dir, &corr, &lint_settings).diagnostics;
        let mut diff_result = diff::diff_corrections(&orig, &corr, &orig_diags);
        diff::attach_verification_warnings(
            &orig,
            &corr,
            &orig_diags,
            &corr_diags,
            &mut diff_result.corrections,
        );

        let candidates =
            decision::select_disagreements(&orig, &diff_result, &orig_diags, &dict);
        println!(
            "\n--- {case}.txt: {} disagreements (dict terms: {}) ---",
            candidates.len(),
            dict.len()
        );
        let started = Instant::now();
        for cand in &candidates {
            let state = prompts::build_adjudication_state(&cand.item);
            let questions = prompts::build_adjudication_questions(&cand.item);
            let allowed: &[&str] = if cand.item.model_sentence.is_some() {
                &["original", "model", "linter"]
            } else {
                &["original", "linter"]
            };
            let raw = tauri::async_runtime::block_on(client::decision(
                &provider,
                &model,
                &state,
                questions,
                timeout,
                &cancel,
            ))
            .unwrap();
            let parsed = json::parse_decision_choices(&raw, &[cand.id.as_str()], allowed).unwrap();
            let ans = &parsed[&cand.id];
            match &cand.kind {
                decision::DisagreementKind::MissedError {
                    orig,
                    linter_replacement,
                    source,
                    message,
                    ..
                } => {
                    let triggered = ans.choice == "linter"
                        && ans.probability_of("linter")
                            >= decision::ADJUDICATION_TWO_WAY_LINTER_THRESHOLD;
                    println!(
                        "  [MISSED {:4}] {:10} got={:8} p(orig)={:.3} p(lint)={:.3} | {} {:?} -> {:?} ({})",
                        if triggered { "SURF" } else { "skip" },
                        cand.id,
                        ans.choice,
                        ans.probability_of("original"),
                        ans.probability_of("linter"),
                        source,
                        orig,
                        linter_replacement,
                        message
                    );
                }
                decision::DisagreementKind::CompetingEdit {
                    correction_index,
                    linter_replacement,
                    source,
                    message,
                } => {
                    let c = &diff_result.corrections[*correction_index];
                    let surfaced = (ans.choice == "linter"
                        && ans.probability_of("linter")
                            >= decision::ADJUDICATION_THREE_WAY_LINTER_THRESHOLD)
                        || (ans.choice == "original"
                            && ans.probability_of("original")
                                >= decision::ADJUDICATION_THREE_WAY_ORIGINAL_THRESHOLD);
                    println!(
                        "  [COMPET {:4}] {:10} got={:8} p(orig)={:.3} p(mod)={:.3} p(lint)={:.3} | {} orig={:?} model={:?} linter={:?} ({})",
                        if surfaced { "SURF" } else { "skip" },
                        cand.id,
                        ans.choice,
                        ans.probability_of("original"),
                        ans.probability_of("model"),
                        ans.probability_of("linter"),
                        source,
                        c.orig,
                        c.replacement,
                        linter_replacement,
                        message
                    );
                }
            }
        }
        println!(
            "  Adjudicated {} items in {:.1}s",
            candidates.len(),
            started.elapsed().as_secs_f64()
        );
    }
}
