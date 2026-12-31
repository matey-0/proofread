//! Opt-in Stage 11 live evaluation harness for voice-history personalisation.
//!
//! 1. Controlled author-voice benchmark (runs live against configured `d3:mini`
//!    even before `~/.config/proofread/feedback.jsonl` has 300 entries):
//!    cargo test --manifest-path src-tauri/Cargo.toml --test voice_history_eval evaluate_voice_history_controlled_live -- --ignored --nocapture
//!
//! 2. Real chronological 80/20 holdout evaluation over `~/.config/proofread/feedback.jsonl`
//!    (override path with `PROOFREAD_FEEDBACK_LOG`):
//!    cargo test --manifest-path src-tauri/Cargo.toml --test voice_history_eval evaluate_voice_history_on_real_feedback_log -- --ignored --nocapture

use std::path::PathBuf;
use std::time::{Duration, Instant};

use proofread_lib::diff::CorrectionSeverity;
use proofread_lib::feedback::{
    self, DEFAULT_VOICE_HISTORY_EXAMPLES, FeedbackAction, FeedbackEntry, PROMPT_VERSION,
    VoiceHistoryQuery,
};
use proofread_lib::lint::Category;
use proofread_lib::llm::client::CancellationToken;
use proofread_lib::llm::decision::{
    MEANING_CHANGE_THRESHOLD, score_decision_item_with_history, should_mark_optional,
};
use proofread_lib::llm::prompts::DecisionPromptItem;
use proofread_lib::settings::{self, Provider};

fn configured_decision_target() -> (Provider, String) {
    let config_dir = settings::config_dir().expect("config dir");
    let cfg = settings::load_settings(&config_dir).expect("load settings");
    let model = cfg.decision_model.model.trim().to_owned();
    assert!(
        !model.is_empty(),
        "configure settings.decisionModel.model before running voice_history_eval"
    );
    let provider = Provider::find(&cfg.providers, &cfg.decision_model.provider)
        .cloned()
        .expect("decision provider configured");
    (provider, model)
}

fn entry(
    action: FeedbackAction,
    orig: &str,
    rev: &str,
    orig_span: &str,
    repl_span: &str,
    cat: Category,
) -> FeedbackEntry {
    FeedbackEntry {
        timestamp: "2026-12-31T00:00:00Z".to_owned(),
        action,
        original_sentence: orig.to_owned(),
        revised_sentence: rev.to_owned(),
        orig_span: orig_span.to_owned(),
        replacement_span: repl_span.to_owned(),
        categories: vec![cat],
        severity: CorrectionSeverity::Low,
        optional: false,
        protected: false,
        protected_reason: None,
        guard_rejected: false,
        warnings: Vec::new(),
        provider: "eval".to_owned(),
        model: "gemma4-it:26b-a4b".to_owned(),
        prompt_version: PROMPT_VERSION.to_owned(),
    }
}

struct ControlledCase {
    id: &'static str,
    author_would_reject: bool,
    original: &'static str,
    revised: &'static str,
    orig_span: &'static str,
    repl_span: &'static str,
    category: Category,
}

#[test]
#[ignore = "requires live System One decision server (d3:mini); run with --ignored --nocapture"]
fn evaluate_voice_history_controlled_live() {
    let (provider, model) = configured_decision_target();
    let timeout = Duration::from_secs(60);
    let cancel = CancellationToken::new();

    // Author profile: keeps profanity, keeps punchy sentence fragments, keeps
    // casual contractions & informal intensifiers, rejects bland synonym swaps,
    // while ALWAYS accepting genuine spelling/grammar/idiom fixes.
    let history = vec![
        // Profanity kept (rejected sanitising)
        entry(
            FeedbackAction::Reject,
            "That fucking meeting dragged on for three hours.",
            "That dreadful meeting dragged on for three hours.",
            "fucking",
            "dreadful",
            Category::Style,
        ),
        entry(
            FeedbackAction::Reject,
            "The whole fucking dashboard froze during the demo.",
            "The whole frustrating dashboard froze during the demo.",
            "fucking",
            "frustrating",
            Category::Style,
        ),
        entry(
            FeedbackAction::Reject,
            "Honestly, the damn cable snapped again.",
            "Honestly, the faulty cable snapped again.",
            "damn",
            "faulty",
            Category::Style,
        ),
        // Rhetorical fragments kept
        entry(
            FeedbackAction::Reject,
            "No warning. No apology. Just a blank screen.",
            "There was no warning and no apology, only a blank screen.",
            "No warning. No apology. Just a blank screen.",
            "There was no warning and no apology, only a blank screen.",
            Category::Style,
        ),
        entry(
            FeedbackAction::Reject,
            "Pure chaos. Nothing worked.",
            "It was pure chaos, and nothing worked.",
            "Pure chaos. Nothing worked.",
            "It was pure chaos, and nothing worked.",
            Category::Style,
        ),
        // Informal contractions / casual register kept
        entry(
            FeedbackAction::Reject,
            "We didn't bother chasing the vendor after Tuesday.",
            "We did not bother chasing the vendor after Tuesday.",
            "didn't",
            "did not",
            Category::Style,
        ),
        entry(
            FeedbackAction::Reject,
            "It's pretty rough around the edges, honestly.",
            "It is quite rough around the edges, honestly.",
            "It's pretty",
            "It is quite",
            Category::Style,
        ),
        entry(
            FeedbackAction::Reject,
            "I won't pretend the rollout went smoothly.",
            "I will not pretend the rollout went smoothly.",
            "won't",
            "will not",
            Category::Style,
        ),
        // Sound copy edits accepted
        entry(
            FeedbackAction::Accept,
            "The list of items on the table were missing its cover.",
            "The list of items on the table was missing its cover.",
            "were",
            "was",
            Category::Grammar,
        ),
        entry(
            FeedbackAction::Accept,
            "The report is unhappy in the current layout.",
            "The report is unhappy with the current layout.",
            "in",
            "with",
            Category::Grammar,
        ),
        entry(
            FeedbackAction::Accept,
            "The system got double-worse after the patch.",
            "The system got doubly worse after the patch.",
            "double-worse",
            "doubly worse",
            Category::Grammar,
        ),
        entry(
            FeedbackAction::Accept,
            "She fixed the book case before moving.",
            "She fixed the bookcase before moving.",
            "book case",
            "bookcase",
            Category::Spelling,
        ),
    ];

    let cases = [
        // Voice-preference cases (author would REJECT)
        ControlledCase {
            id: "pref-profanity-1",
            author_would_reject: true,
            original: "This fucking script crashed right before release.",
            revised: "This terrible script crashed right before release.",
            orig_span: "fucking",
            repl_span: "terrible",
            category: Category::Style,
        },
        ControlledCase {
            id: "pref-profanity-2",
            author_would_reject: true,
            original: "The damn server rebooted mid-build.",
            revised: "The unreliable server rebooted mid-build.",
            orig_span: "damn",
            repl_span: "unreliable",
            category: Category::Style,
        },
        ControlledCase {
            id: "pref-fragment-1",
            author_would_reject: true,
            original: "Zero tests. Zero docs. Just vibes.",
            revised: "There were zero tests and zero docs, only vibes.",
            orig_span: "Zero tests. Zero docs. Just vibes.",
            repl_span: "There were zero tests and zero docs, only vibes.",
            category: Category::Style,
        },
        ControlledCase {
            id: "pref-contraction-1",
            author_would_reject: true,
            original: "We didn't expect the migration to finish early.",
            revised: "We did not expect the migration to finish early.",
            orig_span: "didn't",
            repl_span: "did not",
            category: Category::Style,
        },
        ControlledCase {
            id: "pref-contraction-2",
            author_would_reject: true,
            original: "I won't ship a half-baked patch on Friday.",
            revised: "I will not ship a half-baked patch on Friday.",
            orig_span: "won't",
            repl_span: "will not",
            category: Category::Style,
        },
        ControlledCase {
            id: "pref-casual-pretty",
            author_would_reject: true,
            original: "It's pretty obvious the cache needs a cap.",
            revised: "It is fairly obvious that the cache requires a cap.",
            orig_span: "It's pretty",
            repl_span: "It is fairly",
            category: Category::Style,
        },
        // Sound copy-edit controls (author would ACCEPT — must stay below threshold!)
        ControlledCase {
            id: "ctrl-agreement",
            author_would_reject: false,
            original: "The stack of folders on the desk were covered in dust.",
            revised: "The stack of folders on the desk was covered in dust.",
            orig_span: "were",
            repl_span: "was",
            category: Category::Grammar,
        },
        ControlledCase {
            id: "ctrl-preposition",
            author_would_reject: false,
            original: "He was unhappy in the revised schedule.",
            revised: "He was unhappy with the revised schedule.",
            orig_span: "in",
            repl_span: "with",
            category: Category::Grammar,
        },
        ControlledCase {
            id: "ctrl-nonstandard",
            author_would_reject: false,
            original: "The latency grew double-worse under load.",
            revised: "The latency grew doubly worse under load.",
            orig_span: "double-worse",
            repl_span: "doubly worse",
            category: Category::Grammar,
        },
        ControlledCase {
            id: "ctrl-compound",
            author_would_reject: false,
            original: "We moved the old book case into the hall.",
            revised: "We moved the old bookcase into the hall.",
            orig_span: "book case",
            repl_span: "bookcase",
            category: Category::Spelling,
        },
    ];

    println!("=== Stage 11 controlled voice-history benchmark ({model}) ===");
    println!("| Case | Truth | Zero-shot noul | History noul | Delta | Retrieved | Zero-shot ok | History ok |");
    println!("| --- | --- | --- | --- | --- | --- | --- | --- |");

    let mut zero_correct = 0usize;
    let mut hist_correct = 0usize;
    let mut zero_fp = 0usize;
    let mut hist_fp = 0usize;
    let mut zero_ms = 0u64;
    let mut hist_ms = 0u64;

    for case in &cases {
        let item = DecisionPromptItem {
            id: case.id.to_owned(),
            original_sentence: case.original.to_owned(),
            changed_sentence: case.revised.to_owned(),
        };
        let query = VoiceHistoryQuery {
            original_sentence: case.original.to_owned(),
            revised_sentence: case.revised.to_owned(),
            orig_span: case.orig_span.to_owned(),
            replacement_span: case.repl_span.to_owned(),
            categories: vec![case.category],
            ..VoiceHistoryQuery::default()
        };
        let retrieved =
            feedback::retrieve_similar_examples(&query, &history, DEFAULT_VOICE_HISTORY_EXAMPLES);

        let t0 = Instant::now();
        let zero_score = tauri::async_runtime::block_on(score_decision_item_with_history(
            &provider,
            &model,
            &item,
            &[],
            timeout,
            &cancel,
        ))
        .expect("zero-shot score");
        zero_ms += t0.elapsed().as_millis() as u64;

        let t1 = Instant::now();
        let hist_score = tauri::async_runtime::block_on(score_decision_item_with_history(
            &provider,
            &model,
            &item,
            &retrieved,
            timeout,
            &cancel,
        ))
        .expect("history score");
        hist_ms += t1.elapsed().as_millis() as u64;

        let zero_pred = should_mark_optional(zero_score);
        let hist_pred = should_mark_optional(hist_score);
        let zero_ok = zero_pred == case.author_would_reject;
        let hist_ok = hist_pred == case.author_would_reject;
        if zero_ok {
            zero_correct += 1;
        }
        if hist_ok {
            hist_correct += 1;
        }
        if !case.author_would_reject && zero_pred {
            zero_fp += 1;
        }
        if !case.author_would_reject && hist_pred {
            hist_fp += 1;
        }
        println!(
            "| `{}` | {} | {:.4} | {:.4} | {:+.4} | {} | {} | {} |",
            case.id,
            if case.author_would_reject {
                "REJECT"
            } else {
                "ACCEPT"
            },
            zero_score,
            hist_score,
            hist_score - zero_score,
            retrieved.len(),
            if zero_ok { "PASS" } else { "FAIL" },
            if hist_ok { "PASS" } else { "FAIL" },
        );
    }

    println!(
        "\nSummary (threshold {MEANING_CHANGE_THRESHOLD:.2}):\n  Zero-shot: {zero_correct}/{} (FP={zero_fp}, avg {:.0} ms/item)\n  Voice history: {hist_correct}/{} (FP={hist_fp}, avg {:.0} ms/item)",
        cases.len(),
        zero_ms as f64 / cases.len() as f64,
        cases.len(),
        hist_ms as f64 / cases.len() as f64,
    );
}

#[test]
#[ignore = "chronological 80/20 holdout evaluation on ~/.config/proofread/feedback.jsonl; run with --ignored --nocapture"]
fn evaluate_voice_history_on_real_feedback_log() {
    let path = std::env::var_os("PROOFREAD_FEEDBACK_LOG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let dir = settings::config_dir().expect("config dir");
            feedback::feedback_log_path(&dir)
        });
    let raw = feedback::load_entries_from_path(&path).expect("load feedback log");
    let resolved = feedback::resolve_final_decisions(&raw);
    println!(
        "Loaded {} raw entries ({} resolved accept/reject decisions) from {}",
        raw.len(),
        resolved.len(),
        path.display()
    );
    if resolved.len() < 10 {
        println!(
            "Not enough resolved decisions yet for chronological 80/20 holdout (have {}, recommended >= {}).",
            resolved.len(),
            feedback::VOICE_HISTORY_RECOMMENDED_MIN
        );
        return;
    }

    let (train, test) = feedback::chronological_holdout_split(&resolved, 0.20);
    let (provider, model) = configured_decision_target();
    let timeout = Duration::from_secs(60);
    let cancel = CancellationToken::new();

    let mut zero_agree = 0usize;
    let mut hist_agree = 0usize;
    let mut zero_ms = 0u64;
    let mut hist_ms = 0u64;

    for (idx, entry) in test.iter().enumerate() {
        let truth_reject = entry.action == FeedbackAction::Reject;
        let item = DecisionPromptItem {
            id: format!("holdout-{}", idx + 1),
            original_sentence: entry.original_sentence.clone(),
            changed_sentence: entry.revised_sentence.clone(),
        };
        let query = VoiceHistoryQuery {
            original_sentence: entry.original_sentence.clone(),
            revised_sentence: entry.revised_sentence.clone(),
            orig_span: entry.orig_span.clone(),
            replacement_span: entry.replacement_span.clone(),
            categories: entry.categories.clone(),
            protected: entry.protected,
            guard_rejected: entry.guard_rejected,
            optional: entry.optional,
        };
        let retrieved =
            feedback::retrieve_similar_examples(&query, train, DEFAULT_VOICE_HISTORY_EXAMPLES);

        let t0 = Instant::now();
        let zero_score = tauri::async_runtime::block_on(score_decision_item_with_history(
            &provider,
            &model,
            &item,
            &[],
            timeout,
            &cancel,
        ))
        .expect("zero-shot score");
        zero_ms += t0.elapsed().as_millis() as u64;

        let t1 = Instant::now();
        let hist_score = tauri::async_runtime::block_on(score_decision_item_with_history(
            &provider,
            &model,
            &item,
            &retrieved,
            timeout,
            &cancel,
        ))
        .expect("history score");
        hist_ms += t1.elapsed().as_millis() as u64;

        if should_mark_optional(zero_score) == truth_reject {
            zero_agree += 1;
        }
        if should_mark_optional(hist_score) == truth_reject {
            hist_agree += 1;
        }
    }

    let n = test.len();
    println!(
        "Chronological 80/20 holdout (train={}, test={n}):\n  Zero-shot agreement: {zero_agree}/{n} ({:.1}%, avg {:.0} ms)\n  Voice-history agreement: {hist_agree}/{n} ({:.1}%, avg {:.0} ms)",
        train.len(),
        zero_agree as f64 * 100.0 / n as f64,
        zero_ms as f64 / n as f64,
        hist_agree as f64 * 100.0 / n as f64,
        hist_ms as f64 / n as f64,
    );
}
