//! Prompt construction. All model instructions live in this file.
//!
//! `tests` below hold full prompt snapshots; changing any prompt text requires
//! updating those snapshots.

use serde::Serialize;
use serde_json::{Value, json};

use crate::analysis::repetition::RepetitionReviewItem;
use crate::analysis::stats::sentence_spans;
use crate::analysis::voice::VoiceStats;
use crate::diff::{Correction, group_corrections_by_sentence};
use crate::feedback::VoiceHistoryExample;
use crate::lint::{Category, Diagnostic, DiagnosticSource};
use crate::offsets::utf16_to_byte;

/// Fixed copy-editing principles adopted from Stage 3 (variant d): fix errors
/// and repair awkward writing without changing the author's voice.
pub const EDITING_PRINCIPLES: [&str; 8] = [
    "Fix errors of spelling, grammar and punctuation, including missing terminal punctuation on complete sentences.",
    "Fix words that don't mean what the author evidently intends, and non-standard word forms.",
    "Use idiomatic prepositions and word combinations.",
    "Repair sentences that make the reader stumble: broken constructions, non-parallel lists, unclear pronouns, agreement and tense slips, misplaced phrases, tangled clause order.",
    "Remove words that only repeat what is already said.",
    "Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, lists without a final conjunction, quotations, titles, names and paragraph breaks.",
    "Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. If the meaning is unclear, leave it.",
    "UK English. Leave text inside quotations and titles as written.",
];

/// Standalone reminder that preserves asyndetic lists (which Stage 3 showed is
/// ignored if buried only inside a long list of rules).
const ASYNDETIC_LIST_RULE: &str = "Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\".";

/// Temperature used for proofreading requests (0.0 eliminated run-to-run
/// instability in Stage 3).
pub const PROOFREAD_TEMPERATURE: f64 = 0.0;

fn utf16_slice(text: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if start >= end || end > units.len() {
        return String::new();
    }
    String::from_utf16_lossy(&units[start..end])
}

fn category_label(category: Category) -> &'static str {
    match category {
        Category::Grammar => "Grammar",
        Category::Spelling => "Spelling",
        Category::Punctuation => "Punctuation",
        Category::Capitalisation => "Capitalisation",
        Category::Style => "Style",
    }
}

fn format_diagnostic(diagnostic: &Diagnostic, text: &str) -> String {
    let span = utf16_slice(text, diagnostic.start, diagnostic.end);
    let label = category_label(diagnostic.category);
    // Spelling findings only name the flagged word. Showing the linter's
    // guesses (or a message that repeats them) steers the model toward a
    // wrong replacement instead of reading the word in context.
    if diagnostic.category == Category::Spelling {
        return format!("- [{label}] “{span}”");
    }
    let replacements: Vec<&str> = diagnostic
        .suggestions
        .iter()
        .map(|suggestion| suggestion.replacement.as_str())
        .collect();
    if replacements.is_empty() {
        format!("- [{label}] “{span}”: {}", diagnostic.message)
    } else {
        format!(
            "- [{label}] “{span}” → {}: {}",
            replacements.join(" / "),
            diagnostic.message
        )
    }
}

/// Diagnostics allowed to participate in Stage B rewrite grounding.
///
/// Style-only diagnostics (such as Vale `WeaselWords`, `WordyPhrases`,
/// `FillerPhrases` and Harper `Style`/`Enhancement`/`Readability`) stay as UI
/// underlines only so they never steer the rewrite into voice or meaning
/// changes. Capitalisation diagnostics are also excluded: the LLM handles
/// sentence-initial capitals directly, whereas a capitalisation hint on a
/// real-word typo (for example `tithes` intended as `This`) validates the
/// wrong word and prevents contextual recovery. Self-hosted LanguageTool
/// findings are also excluded from rewrite grounding (used only for UI
/// underlines, Stage E verification, and Stage 8 disagreement adjudication).
pub fn grounding_diagnostics(diagnostics: &[Diagnostic]) -> Vec<&Diagnostic> {
    diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.source != DiagnosticSource::LanguageTool
                && !matches!(
                    diagnostic.category,
                    Category::Style | Category::Capitalisation
                )
        })
        .collect()
}

/// Stable text signature of the grounding lines for a chunk, used as part of
/// the in-memory chunk cache key.
pub fn grounding_signature(
    ground_with_linters: bool,
    text: &str,
    diagnostics: &[Diagnostic],
) -> String {
    if !ground_with_linters {
        return String::new();
    }
    let filtered = grounding_diagnostics(diagnostics);
    if filtered.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for diagnostic in filtered {
        out.push_str(&format_diagnostic(diagnostic, text));
        out.push('\n');
    }
    out
}

/// Build the system prompt for a single whole-text request, optionally
/// grounding it with non-style diagnostics from Stage A.
pub fn build_system_prompt(
    context: &str,
    ground_with_linters: bool,
    text: &str,
    diagnostics: &[Diagnostic],
) -> String {
    build_system_prompt_inner(context, ground_with_linters, text, diagnostics, false, false)
}

/// Stricter variant used for the single retry when a model wrapped its answer
/// in fences, added a preamble or changed the length too much.
pub fn build_retry_system_prompt(
    context: &str,
    ground_with_linters: bool,
    text: &str,
    diagnostics: &[Diagnostic],
) -> String {
    build_system_prompt_inner(context, ground_with_linters, text, diagnostics, true, false)
}

/// Build the system prompt for a chunked request (with optional read-only
/// `<before>`/`<after>` neighbouring context).
pub fn build_chunk_system_prompt(
    context: &str,
    ground_with_linters: bool,
    text: &str,
    diagnostics: &[Diagnostic],
    has_neighbours: bool,
) -> String {
    build_system_prompt_inner(
        context,
        ground_with_linters,
        text,
        diagnostics,
        false,
        has_neighbours,
    )
}

/// Stricter retry variant for a chunked request.
pub fn build_chunk_retry_system_prompt(
    context: &str,
    ground_with_linters: bool,
    text: &str,
    diagnostics: &[Diagnostic],
    has_neighbours: bool,
) -> String {
    build_system_prompt_inner(
        context,
        ground_with_linters,
        text,
        diagnostics,
        true,
        has_neighbours,
    )
}

fn build_system_prompt_inner(
    context: &str,
    ground_with_linters: bool,
    text: &str,
    diagnostics: &[Diagnostic],
    strict: bool,
    has_neighbours: bool,
) -> String {
    let mut prompt = String::new();
    prompt
        .push_str("You are a meticulous proofreader and editor. Language/dialect: English (UK).\n");
    if has_neighbours {
        prompt.push_str("Return ONLY the corrected editable text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.\n");
    } else {
        prompt.push_str("Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.\n");
    }
    if strict {
        prompt.push_str("Strict reminder: your previous reply included extra text or a code fence. Reply with the corrected text and nothing else.\n");
    }
    prompt.push_str("Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.\n");
    if has_neighbours {
        prompt.push_str("You are editing one part of a longer text. In the user message, <text> contains the editable section; <before> and <after>, when present, are neighbouring paragraphs supplied only as read-only context. Use them to understand the passage, but do not edit, quote or repeat them in your reply. Return only the corrected contents of <text>.\n");
    }
    prompt.push_str("\nEditing principles:\n");
    for (index, principle) in EDITING_PRINCIPLES.iter().enumerate() {
        prompt.push_str(&format!("{}. {principle}\n", index + 1));
    }
    prompt.push('\n');
    prompt.push_str(ASYNDETIC_LIST_RULE);
    prompt.push('\n');

    let context = context.trim();
    if !context.is_empty() {
        prompt.push_str("\nUser rules (highest priority, follow exactly): ");
        prompt.push_str(context);
        prompt.push('\n');
    }

    let grounding = if ground_with_linters {
        grounding_diagnostics(diagnostics)
    } else {
        Vec::new()
    };
    if !grounding.is_empty() {
        prompt.push_str("\nA rule-based checker found these issues. Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong. The user rules take priority:\n");
        for diagnostic in grounding {
            prompt.push_str(&format_diagnostic(diagnostic, text));
            prompt.push('\n');
        }
    }

    prompt
}

/// Build the user message: the raw text wrapped in a `<text>` element.
pub fn build_user_message(text: &str) -> String {
    format!("<text>\n{text}\n</text>")
}

/// Build the user message for a chunk, wrapping optional capped neighbouring
/// paragraphs in `<before>` and `<after>` read-only context blocks.
pub fn build_chunk_user_message(
    text: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> String {
    let mut message = String::new();
    if let Some(before) = before.filter(|s| !s.trim().is_empty()) {
        message.push_str("<before>\n");
        message.push_str(before);
        message.push_str("\n</before>\n");
    }
    message.push_str("<text>\n");
    message.push_str(text);
    message.push_str("\n</text>");
    if let Some(after) = after.filter(|s| !s.trim().is_empty()) {
        message.push_str("\n<after>\n");
        message.push_str(after);
        message.push_str("\n</after>");
    }
    message
}

/// Build the system prompt for Stage 10 Pass 2 targeted sentence auditing.
///
/// Used only on high-signal flagged sentence groups in Thorough mode (Stage 5
/// guard rejections, substantive multi-word deletion warnings, or decision-model
/// meaning-change flags).
pub fn build_pass2_auditor_system_prompt(context: &str, has_neighbours: bool) -> String {
    let mut prompt = String::from(
        "You are a meticulous UK English copy-editor auditing a first-pass proofread.\n\
         Return ONLY the final corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.\n\
         You receive <original> (the author's text), <draft> (the first-pass proofread), and optional <notes> listing flagged safety or meaning checks.\n\
         Your job is strictly to audit and repair:\n\
         1. Fix clear errors that <draft> still missed (typos, real-word confusables, missing words, agreement or tense slips, or places where a typo was miscorrected into the wrong real word in context).\n\
         2. Revert any edit in <draft> that altered the author's meaning, dropped substantive words, introduced repeated words, broke an intentional fragment or asyndetic list, or altered text inside direct quotations or titles.\n\
         3. Do NOT rephrase, polish, or swap sound words in prose that is already accurate. If <draft> is already accurate, return <draft> unchanged.\n\
         4. Preserve UK English, paragraph breaks, line breaks, em dashes, and quotation style.\n",
    );
    if has_neighbours {
        prompt.push_str(
            "In the user message, <before> and <after>, when present, are read-only neighbouring context. Do not repeat or edit them; return only the audited editable text.\n",
        );
    }
    let context = context.trim();
    if !context.is_empty() {
        prompt.push_str("\nUser rules (highest priority, follow exactly): ");
        prompt.push_str(context);
        prompt.push('\n');
    }
    prompt
}

/// Build the user message for Stage 10 Pass 2 targeted sentence auditing.
pub fn build_pass2_auditor_user_message(
    original: &str,
    draft: &str,
    before: Option<&str>,
    after: Option<&str>,
    notes: &[String],
) -> String {
    let mut message = String::new();
    if let Some(before) = before.filter(|s| !s.trim().is_empty()) {
        message.push_str("<before>\n");
        message.push_str(before);
        message.push_str("\n</before>\n");
    }
    message.push_str("<original>\n");
    message.push_str(original);
    message.push_str("\n</original>\n<draft>\n");
    message.push_str(draft);
    message.push_str("\n</draft>");
    if !notes.is_empty() {
        message.push_str("\n<notes>\n");
        for note in notes {
            message.push_str("- ");
            message.push_str(note);
            message.push('\n');
        }
        message.push_str("</notes>");
    }
    if let Some(after) = after.filter(|s| !s.trim().is_empty()) {
        message.push_str("\n<after>\n");
        message.push_str(after);
        message.push_str("\n</after>");
    }
    message
}

/// System prompt for the on-demand Statistics tab readability assessment.
/// The prompt defines the score bands and asks the model to weigh vocabulary,
/// allusion, syntax and reader demands rather than sentence length alone.
pub const READABILITY_SYSTEM_PROMPT: &str = "\
You are a readability analyst. Assess the reading level and complexity of the text.
Return ONLY a JSON object with this exact shape:
{\"level\":\"elementary|middle|high|college|graduate\",\"score\":0}
level must be exactly one of: elementary, middle, high, college, graduate.
score must be an integer from 0 to 100. Choose the level that matches the score band:
- elementary: 0-29
- middle: 30-44
- high: 45-59
- college: 60-79
- graduate: 80-100
Judge vocabulary, allusion, syntax and the demands on the reader, not just sentence length.
Use the whole scale so texts within a band are ordered by their demands.
Do not rewrite the text. Do not add markdown fences or commentary.";

pub fn build_readability_system_prompt() -> String {
    READABILITY_SYSTEM_PROMPT.to_owned()
}

/// JSON schema for the readability assessment `response_format`.
pub fn readability_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["level", "score"],
        "properties": {
            "level": {
                "type": "string",
                "enum": ["elementary", "middle", "high", "college", "graduate"],
                "description": "The reading level matching the score band."
            },
            "score": {
                "type": "integer",
                "minimum": 0,
                "maximum": 100,
                "description": "Complexity score from 0 to 100."
            }
        }
    })
}

/// System prompt for the on-demand Repetition tab review pass.
pub const REPETITION_SYSTEM_PROMPT: &str = "\
You are a repetition analyst reviewing repeated words and phrases flagged by a rule-based checker.
You receive JSON listing each repeated item with its id, kind, term, count, severity and the sentences where it appears.
Decide for each item whether the repetition is intentional or distracting.
Intentional means the repetition serves rhetoric, rhythm, emphasis or structure, or is a necessary term with no natural substitute.
Distracting means the repetition is accidental, weakens clarity or could easily be varied.
Return ONLY a JSON object with this exact shape:
{\"items\":[{\"id\":\"string\",\"verdict\":\"intentional|distracting\",\"reason\":\"string\"}]}
verdict must be exactly intentional or distracting.
reason is one concise sentence explaining the verdict.
Include exactly one entry for every id supplied by the user, using the exact id strings.
Do not rewrite the text. Do not add markdown fences or commentary.";

pub fn build_repetition_system_prompt() -> String {
    REPETITION_SYSTEM_PROMPT.to_owned()
}

/// User message for the Repetition pass: JSON listing the repeated items and
/// the sentences each appears in.
pub fn build_repetition_user_message(items: &[RepetitionReviewItem]) -> String {
    #[derive(Serialize)]
    struct ReviewRequest<'a> {
        items: &'a [RepetitionReviewItem],
    }
    serde_json::to_string(&ReviewRequest { items })
        .unwrap_or_else(|_| "{\"items\":[]}".to_owned())
}

/// JSON schema for the Repetition review `response_format`.
pub fn repetition_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["items"],
        "properties": {
            "items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["id", "verdict", "reason"],
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "The exact item id supplied by the user."
                        },
                        "verdict": {
                            "type": "string",
                            "enum": ["intentional", "distracting"],
                            "description": "Whether the repetition is intentional or distracting."
                        },
                        "reason": {
                            "type": "string",
                            "description": "One concise sentence explaining the verdict."
                        }
                    }
                }
            }
        }
    })
}

/// System prompt for the on-demand Style tab tone analysis.
pub fn build_style_system_prompt() -> String {
    "You are a writing-style analyst. Language/dialect: English (UK).
Analyse the tone of the text and the voice statistics supplied by the app. Return ONLY a JSON object with this exact shape:
{\"tone\":{\"label\":\"informal|neutral|formal\",\"description\":\"string\"},\"voiceNote\":\"string\"}
tone.label must be exactly one lowercase word: informal, neutral or formal.
tone.description is one concise sentence explaining the overall tone and citing specific features from the text (for example its words, phrasing, punctuation or sentence structure).
voiceNote is one concise sentence about the active/passive voice mix. Treat the supplied percentages as authoritative and do not invent different numbers.
Do not rewrite the text. Do not add markdown fences or commentary."
        .to_owned()
}

/// User message for the Style pass: the text plus locally computed voice stats.
pub fn build_style_user_message(text: &str, voice: &VoiceStats) -> String {
    format!(
        "{}\nLocal voice statistics from the app: Active {:.1}%, Passive {:.1}%.",
        build_user_message(text),
        voice.active_percent,
        voice.passive_percent
    )
}

/// System prompt for the non-blocking Stage D explanation pass.
pub fn build_explanation_system_prompt() -> String {
    "You are a meticulous editor summarising proofreading changes. Language/dialect: English (UK).
Return ONLY a JSON object with this exact shape:
{\"summary\":\"string\",\"reasons\":[{\"hunkId\":\"string\",\"reason\":\"string\"}]}
summary is one concise sentence describing the overall changes.
reasons lists one short reason for each hunk id explaining what changed and why. Use the exact hunkId strings supplied by the user and omit hunks that need no reason.
Do not rewrite the text. Do not add markdown fences or commentary."
        .to_owned()
}

/// User message for the explanation pass: the ordered list of correction hunks.
pub fn build_explanation_user_message(corrections: &[Correction]) -> String {
    let mut prompt = String::from("Hunks to explain:\n");
    if corrections.is_empty() {
        prompt.push_str("(none)\n");
        return prompt;
    }
    for correction in corrections {
        let orig = serde_json::to_string(&correction.orig)
            .unwrap_or_else(|_| format!("{:?}", correction.orig));
        let replacement = serde_json::to_string(&correction.replacement)
            .unwrap_or_else(|_| format!("{:?}", correction.replacement));
        prompt.push_str(&format!(
            "- hunkId: {} | category: {} | {orig} -> {replacement}\n",
            correction.id,
            category_label(correction.category)
        ));
    }
    prompt
}

/// Sentence-aware user message for the Stage D explanation pass: groups hunks
/// by their aligned sentence group and supplies each sentence's before/after
/// text so the model understands why each edit was made.
pub fn build_explanation_user_message_with_context(
    original: &str,
    corrections: &[Correction],
) -> String {
    if original.trim().is_empty() || corrections.is_empty() {
        return build_explanation_user_message(corrections);
    }
    let groups = group_corrections_by_sentence(original, corrections);
    if groups.is_empty() {
        return build_explanation_user_message(corrections);
    }
    let _ = sentence_spans;
    let by_id: std::collections::HashMap<&str, &Correction> = corrections
        .iter()
        .map(|correction| (correction.id.as_str(), correction))
        .collect();
    let mut prompt = String::from("Changed sentences and hunks to explain:\n");
    for group in &groups {
        let group_start = utf16_to_byte(original, group.orig_start);
        let group_end = utf16_to_byte(original, group.orig_end);
        let mut changed = String::new();
        let mut cursor = group_start;
        for id in &group.correction_ids {
            let Some(correction) = by_id.get(id.as_str()) else {
                continue;
            };
            let start = utf16_to_byte(original, correction.orig_start);
            let end = utf16_to_byte(original, correction.orig_end);
            if start < cursor || end < start || end > group_end {
                continue;
            }
            changed.push_str(&original[cursor..start]);
            changed.push_str(&correction.replacement);
            cursor = end;
        }
        if cursor <= group_end {
            changed.push_str(&original[cursor..group_end]);
        }
        let before_json =
            serde_json::to_string(&group.orig).unwrap_or_else(|_| format!("{:?}", group.orig));
        let after_json =
            serde_json::to_string(&changed).unwrap_or_else(|_| format!("{changed:?}"));
        prompt.push_str(&format!(
            "\nSentence ({}):\n  before: {before_json}\n  after: {after_json}\n",
            group.id
        ));
        for id in &group.correction_ids {
            let Some(correction) = by_id.get(id.as_str()) else {
                continue;
            };
            let orig = serde_json::to_string(&correction.orig)
                .unwrap_or_else(|_| format!("{:?}", correction.orig));
            let replacement = serde_json::to_string(&correction.replacement)
                .unwrap_or_else(|_| format!("{:?}", correction.replacement));
            prompt.push_str(&format!(
                "  - hunkId: {} | category: {} | {orig} -> {replacement}\n",
                correction.id,
                category_label(correction.category)
            ));
        }
    }
    prompt
}

/// Tiny yes/no probe sent by the Settings Test button. Uses only the fields
/// shared by System One servers: `model`, `state` and one `noul` question.
pub const PROBE_STATE: &str = "The sky is blue.";
pub const PROBE_QUESTION_ID: &str = "check";
pub const PROBE_INSTRUCTIONS: &str = "Is the sky blue?";

/// Build the single `noul` question used by the Settings Test button.
pub fn build_probe_questions() -> Value {
    json!({
        PROBE_QUESTION_ID: {
            "type": "noul",
            "instructions": PROBE_INSTRUCTIONS,
        }
    })
}

/// Decision question for Stage 5 copy-editing: flag only edits that
/// change what the author means.
pub const DECISION_QUESTION: &str = "Does the revised sentence change what the author means?";

/// Decision question for Stage 11 voice-history personalisation when read-only
/// similar past choices are supplied in `authorHistory`.
pub const DECISION_QUESTION_WITH_HISTORY: &str = "Does the revised sentence change what the author means, or make an edit this author would reject based on their past choices in authorHistory?";

/// One sentence group's original and revised text for the optional
/// meaning-change check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionPromptItem {
    pub id: String,
    pub original_sentence: String,
    pub changed_sentence: String,
}

/// JSON state sent to the System One decision endpoint for a batch of changed
/// sentence groups.
pub fn build_decision_state(items: &[DecisionPromptItem]) -> String {
    #[derive(Serialize)]
    struct DecisionState<'a> {
        changes: &'a [DecisionPromptItem],
    }
    serde_json::to_string(&DecisionState { changes: items })
        .unwrap_or_else(|_| "{\"changes\":[]}".to_owned())
}

/// JSON state sent to `/v1/systemone` with optional Stage 11 read-only past
/// author decisions (`authorHistory`). Falls back to `build_decision_state`
/// verbatim when `history` is empty.
pub fn build_decision_state_with_history(
    items: &[DecisionPromptItem],
    history: &[VoiceHistoryExample],
) -> String {
    if history.is_empty() {
        return build_decision_state(items);
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct DecisionStateWithHistory<'a> {
        author_history: &'a [VoiceHistoryExample],
        changes: &'a [DecisionPromptItem],
    }
    serde_json::to_string(&DecisionStateWithHistory {
        author_history: history,
        changes: items,
    })
    .unwrap_or_else(|_| "{\"changes\":[]}".to_owned())
}

/// Instructions for one `noul` decision question.
pub fn decision_instructions(id: &str) -> String {
    format!(
        "{DECISION_QUESTION}\n\nJudge change “{id}” using its originalSentence and changedSentence in the state."
    )
}

/// Instructions for one `noul` decision question when Stage 11 voice history
/// examples are present in the state.
pub fn decision_instructions_with_history(id: &str, has_history: bool) -> String {
    if !has_history {
        return decision_instructions(id);
    }
    format!(
        "{DECISION_QUESTION_WITH_HISTORY}\n\nJudge change “{id}” using its originalSentence and changedSentence in the state, treating authorHistory as read-only examples of this author's past choices (rejected = edits the author dislikes; accepted = edits the author approves)."
    )
}

/// Build the `questions` map for the System One decision endpoint.
pub fn build_decision_questions(items: &[DecisionPromptItem]) -> Value {
    build_decision_questions_with_history(items, false)
}

/// Build the `questions` map for `/v1/systemone`, optionally referencing
/// `authorHistory` when Stage 11 retrieved examples are present.
pub fn build_decision_questions_with_history(
    items: &[DecisionPromptItem],
    has_history: bool,
) -> Value {
    let mut questions = serde_json::Map::new();
    for item in items {
        questions.insert(
            item.id.clone(),
            json!({
                "type": "noul",
                "instructions": decision_instructions_with_history(&item.id, has_history),
            }),
        );
    }
    Value::Object(questions)
}

/// Instructions for Stage 8 two-way disagreement adjudication (original vs. linter).
pub const ADJUDICATION_TWO_WAY_INSTRUCTIONS: &str = "Choose the better UK English version of the sentence without changing the author's intended meaning.";

/// Instructions for Stage 8 three-way disagreement adjudication (original vs. model vs. linter).
pub const ADJUDICATION_THREE_WAY_INSTRUCTIONS: &str = "Choose the best UK English version of the sentence without changing the author's intended meaning.";

/// Suffix appended to Stage 8 adjudication instructions when Stage 11 read-only
/// `authorHistory` examples are present in the state.
pub const ADJUDICATION_HISTORY_SUFFIX: &str = " Respect the author's preferences shown in the read-only past choices in authorHistory (rejected = edits the author dislikes; accepted = edits the author approves).";

/// One Stage 8 disagreement between the proofreading model and a rule-based
/// linter, sent to System One `/v1/systemone` as a single `choice` question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdjudicationPromptItem {
    pub id: String,
    pub original_sentence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_sentence: Option<String>,
    pub linter_sentence: String,
    pub linter_source: String,
    pub linter_note: String,
}

/// JSON state sent to `/v1/systemone` for one disagreement adjudication item.
pub fn build_adjudication_state(item: &AdjudicationPromptItem) -> String {
    serde_json::to_string(item).unwrap_or_else(|_| "{}".to_owned())
}

/// JSON state sent to `/v1/systemone` for one disagreement adjudication item
/// with optional Stage 11 read-only `authorHistory` examples.
pub fn build_adjudication_state_with_history(
    item: &AdjudicationPromptItem,
    history: &[VoiceHistoryExample],
) -> String {
    if history.is_empty() {
        return build_adjudication_state(item);
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct AdjudicationStateWithHistory<'a> {
        author_history: &'a [VoiceHistoryExample],
        #[serde(flatten)]
        item: &'a AdjudicationPromptItem,
    }
    serde_json::to_string(&AdjudicationStateWithHistory {
        author_history: history,
        item,
    })
    .unwrap_or_else(|_| "{}".to_owned())
}

/// Build the System One `choice` question map for one disagreement item.
/// Uses 2 choices (`original`, `linter`) when the model left the span unchanged,
/// and 3 choices (`original`, `model`, `linter`) when both proposed different edits.
pub fn build_adjudication_questions(item: &AdjudicationPromptItem) -> Value {
    build_adjudication_questions_with_history(item, false)
}

/// Build the System One `choice` question map for one disagreement item,
/// optionally instructing the model to respect `authorHistory`.
pub fn build_adjudication_questions_with_history(
    item: &AdjudicationPromptItem,
    has_history: bool,
) -> Value {
    let mut questions = serde_json::Map::new();
    let base_instructions = if item.model_sentence.is_some() {
        ADJUDICATION_THREE_WAY_INSTRUCTIONS
    } else {
        ADJUDICATION_TWO_WAY_INSTRUCTIONS
    };
    let instructions = if has_history {
        format!("{base_instructions}{ADJUDICATION_HISTORY_SUFFIX}")
    } else {
        base_instructions.to_owned()
    };
    let question = if item.model_sentence.is_some() {
        json!({
            "type": "choice",
            "instructions": instructions,
            "criteria": {
                "original": "Keep the author's original sentence as written.",
                "model": "Use the proofreader's edit (modelSentence).",
                "linter": "Use the rule-based checker's suggested fix (linterSentence)."
            }
        })
    } else {
        json!({
            "type": "choice",
            "instructions": instructions,
            "criteria": {
                "original": "Keep the author's original sentence as written.",
                "linter": "Use the rule-based checker's suggested fix (linterSentence)."
            }
        })
    };
    questions.insert(item.id.clone(), question);
    Value::Object(questions)
}

/// System prompt for the optional lightweight main-model JSON critic fallback
/// used on large sentence rewrites when no System One server is configured.
pub const MEANING_CRITIC_SYSTEM_PROMPT: &str = "\
You are a careful copy-editing reviewer checking whether revised sentences alter the author's meaning.
You receive JSON listing changed sentence groups, each with an id, originalSentence and changedSentence.
For each item, answer: Does the revised sentence change what the author means?
Ignore pure fixes of spelling, grammar, punctuation or awkward phrasing that preserve the author's claim, stance and tone.
Set changesMeaning to true only when the revision alters a factual detail, claim, negation, emphasis or intended meaning.
Set confidence to high only when you are clearly confident of a meaning change; otherwise use medium or low.
Return ONLY a JSON object with this exact shape:
{\"items\":[{\"id\":\"string\",\"changesMeaning\":false,\"confidence\":\"low|medium|high\"}]}
Include exactly one entry for every id supplied by the user, using the exact id strings.
Do not rewrite the text. Do not add markdown fences or commentary.";

pub fn build_meaning_critic_system_prompt() -> String {
    MEANING_CRITIC_SYSTEM_PROMPT.to_owned()
}

pub fn build_meaning_critic_user_message(items: &[DecisionPromptItem]) -> String {
    build_decision_state(items)
}

pub fn meaning_critic_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["items"],
        "properties": {
            "items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["id", "changesMeaning", "confidence"],
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "The exact sentence group id supplied by the user."
                        },
                        "changesMeaning": {
                            "type": "boolean",
                            "description": "True only if the revised sentence changes what the author means."
                        },
                        "confidence": {
                            "type": "string",
                            "enum": ["low", "medium", "high"],
                            "description": "Confidence level in the judgement."
                        }
                    }
                }
            }
        }
    })
}

/// JSON schema for the Style pass `response_format`.
pub fn style_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["tone", "voiceNote"],
        "properties": {
            "tone": {
                "type": "object",
                "additionalProperties": false,
                "required": ["label", "description"],
                "properties": {
                    "label": {
                        "type": "string",
                        "enum": ["informal", "neutral", "formal"],
                        "description": "One lowercase word naming the overall tone: informal, neutral or formal."
                    },
                    "description": {
                        "type": "string",
                        "description": "One concise sentence explaining the overall tone and citing specific features from the text."
                    }
                }
            },
            "voiceNote": {
                "type": "string",
                "description": "One concise sentence about the active/passive voice mix."
            }
        }
    })
}

/// JSON schema for the Stage D explanation pass `response_format`.
pub fn explanation_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["summary", "reasons"],
        "properties": {
            "summary": {
                "type": "string",
                "description": "One concise sentence describing the overall changes."
            },
            "reasons": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["hunkId", "reason"],
                    "properties": {
                        "hunkId": {
                            "type": "string",
                            "description": "The exact hunk id from the input list."
                        },
                        "reason": {
                            "type": "string",
                            "description": "One short reason explaining the change."
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::diff::{Correction, CorrectionSeverity};
    use crate::lint::{DiagnosticSource, DiagnosticSuggestion, Severity};

    fn sample_diagnostic() -> Diagnostic {
        Diagnostic {
            source: DiagnosticSource::Harper,
            start: 8,
            end: 11,
            category: Category::Spelling,
            message: "‘teh’ is a common misspelling of ‘the’.".to_owned(),
            suggestions: vec![DiagnosticSuggestion {
                label: "the".to_owned(),
                replacement: "the".to_owned(),
            }],
            severity: Severity::Warning,
            rule: None,
        }
    }

    #[test]
    fn system_prompt_snapshot_with_grounding() {
        let prompt = build_system_prompt(
            "Use Oxford commas",
            true,
            "This is teh best.",
            &[sample_diagnostic()],
        );
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (UK).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Editing principles:
1. Fix errors of spelling, grammar and punctuation, including missing terminal punctuation on complete sentences.
2. Fix words that don't mean what the author evidently intends, and non-standard word forms.
3. Use idiomatic prepositions and word combinations.
4. Repair sentences that make the reader stumble: broken constructions, non-parallel lists, unclear pronouns, agreement and tense slips, misplaced phrases, tangled clause order.
5. Remove words that only repeat what is already said.
6. Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, lists without a final conjunction, quotations, titles, names and paragraph breaks.
7. Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. If the meaning is unclear, leave it.
8. UK English. Leave text inside quotations and titles as written.

Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\".

User rules (highest priority, follow exactly): Use Oxford commas

A rule-based checker found these issues. Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong. The user rules take priority:
- [Spelling] “teh”
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn system_prompt_snapshot_grounding_off_omits_diagnostics() {
        let prompt = build_system_prompt(
            "Use Oxford commas",
            false,
            "This is teh best.",
            &[sample_diagnostic()],
        );
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (UK).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Editing principles:
1. Fix errors of spelling, grammar and punctuation, including missing terminal punctuation on complete sentences.
2. Fix words that don't mean what the author evidently intends, and non-standard word forms.
3. Use idiomatic prepositions and word combinations.
4. Repair sentences that make the reader stumble: broken constructions, non-parallel lists, unclear pronouns, agreement and tense slips, misplaced phrases, tangled clause order.
5. Remove words that only repeat what is already said.
6. Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, lists without a final conjunction, quotations, titles, names and paragraph breaks.
7. Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. If the meaning is unclear, leave it.
8. UK English. Leave text inside quotations and titles as written.

Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\".

User rules (highest priority, follow exactly): Use Oxford commas
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn system_prompt_snapshot_retry_variant() {
        let prompt = build_retry_system_prompt("", false, "Hello.", &[]);
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (UK).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Strict reminder: your previous reply included extra text or a code fence. Reply with the corrected text and nothing else.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Editing principles:
1. Fix errors of spelling, grammar and punctuation, including missing terminal punctuation on complete sentences.
2. Fix words that don't mean what the author evidently intends, and non-standard word forms.
3. Use idiomatic prepositions and word combinations.
4. Repair sentences that make the reader stumble: broken constructions, non-parallel lists, unclear pronouns, agreement and tense slips, misplaced phrases, tangled clause order.
5. Remove words that only repeat what is already said.
6. Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, lists without a final conjunction, quotations, titles, names and paragraph breaks.
7. Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. If the meaning is unclear, leave it.
8. UK English. Leave text inside quotations and titles as written.

Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\".
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn editing_principles_preserve_voice_and_exclude_sample_text() {
        let prompt = build_system_prompt("", false, "Text.", &[]);
        for principle in EDITING_PRINCIPLES {
            assert!(prompt.contains(principle), "{prompt}");
        }
        assert!(prompt.contains("Lists without a final conjunction are intentional."));
        assert!(
            prompt.contains("The Oxford comma rule applies only to lists that already have \"and\" or \"or\".")
        );
        for sample_text in ["The Mill", "The Gadfly", "when I was little", "Spoon", "tiths", "layout"] {
            assert!(!prompt.contains(sample_text), "{prompt}");
        }
    }

    #[test]
    fn grounding_excludes_style_rules_from_rewrite_prompt() {
        let text = "This is very teh best.";
        let style_diag = Diagnostic {
            source: DiagnosticSource::Vale,
            start: 8,
            end: 12,
            category: Category::Style,
            message: "Consider removing 'very'.".to_owned(),
            suggestions: Vec::new(),
            severity: Severity::Suggestion,
            rule: Some("LocalProof.WeaselWords".to_owned()),
        };
        let prompt = build_system_prompt("", true, text, &[style_diag.clone()]);
        assert!(!prompt.contains("A rule-based checker found these issues."));
        assert!(!prompt.contains("Consider removing"));

        let spelling = Diagnostic {
            start: 13,
            end: 16,
            ..sample_diagnostic()
        };
        let mixed = build_system_prompt("", true, text, &[style_diag, spelling]);
        assert!(mixed.contains("- [Spelling] “teh”\n"), "{mixed}");
        assert!(!mixed.contains("Consider removing"), "{mixed}");
    }

    #[test]
    fn chunk_prompt_and_user_message_include_read_only_neighbours() {
        let prompt = build_chunk_system_prompt("", false, "Body.", &[], true);
        assert!(prompt.contains("Return ONLY the corrected editable text."));
        assert!(prompt.contains("<before> and <after>, when present, are neighbouring paragraphs supplied only as read-only context."));
        assert_eq!(
            build_chunk_user_message("Body.", Some("Prev."), Some("Next.")),
            "<before>\nPrev.\n</before>\n<text>\nBody.\n</text>\n<after>\nNext.\n</after>"
        );
        assert_eq!(
            build_chunk_user_message("Body.", None, None),
            "<text>\nBody.\n</text>"
        );
    }

    #[test]
    fn prompt_has_no_removed_option_fragments() {
        let prompt = build_system_prompt("", false, "Text.", &[]);
        for removed in [
            "Correction level:",
            "Formality:",
            "Target reading level:",
            "Writing style:",
        ] {
            assert!(!prompt.contains(removed), "{prompt}");
        }
        assert!(prompt.starts_with(
            "You are a meticulous proofreader and editor. Language/dialect: English (UK)."
        ));
    }

    #[test]
    fn grounding_presents_linter_findings_as_hints() {
        let prompt = build_system_prompt(
            "Use Oxford commas",
            true,
            "This is teh best.",
            &[sample_diagnostic()],
        );
        assert!(prompt.contains(
            "Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong."
        ));
    }

    #[test]
    fn grounding_excludes_capitalisation_hints() {
        let diagnostics = vec![
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 0,
                end: 6,
                category: Category::Capitalisation,
                message: "This sentence does not start with a capital letter".to_owned(),
                suggestions: vec![DiagnosticSuggestion {
                    label: "Tithes".to_owned(),
                    replacement: "Tithes".to_owned(),
                }],
                severity: Severity::Suggestion,
                rule: None,
            },
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 12,
                end: 21,
                category: Category::Spelling,
                message: "Not a recognised word".to_owned(),
                suggestions: Vec::new(),
                severity: Severity::Warning,
                rule: None,
            },
        ];
        let prompt = build_system_prompt(
            "Use Oxford commas",
            true,
            "tithes is a sentincel.",
            &diagnostics,
        );
        assert!(
            !prompt.contains("[Capitalisation]"),
            "capitalisation hints must be excluded from grounding:\n{prompt}"
        );
        assert!(
            !prompt.contains("Tithes"),
            "a blind uppercase must never be shown as the fix:\n{prompt}"
        );
        assert!(prompt.contains("- [Spelling] “sentincel”\n"), "{prompt}");
        assert!(!prompt.contains("Not a recognised word"), "{prompt}");

        // A document with ONLY a capitalisation diagnostic produces no grounding block.
        let cap_only = build_system_prompt("", true, "tithes is a sentence.", &diagnostics[..1]);
        assert!(!cap_only.contains("A rule-based checker found these issues."));

        // Self-hosted LanguageTool diagnostics never enter rewrite grounding.
        let lt_only = vec![Diagnostic {
            source: DiagnosticSource::LanguageTool,
            start: 0,
            end: 4,
            category: Category::Grammar,
            message: "Did you mean 'meet'?".to_owned(),
            suggestions: vec![DiagnosticSuggestion {
                label: "meet".to_owned(),
                replacement: "meet".to_owned(),
            }],
            severity: Severity::Warning,
            rule: Some("CONFUSION_RULE".to_owned()),
        }];
        let lt_prompt = build_system_prompt("", true, "meat at noon.", &lt_only);
        assert!(!lt_prompt.contains("A rule-based checker found these issues."));
    }

    #[test]
    fn real_harper_diagnostics_ground_the_first_word_as_a_spelling_error() {
        let text = "tiths is a typo-ridden sentcince with many errors.";
        let diagnostics = crate::lint::harper::lint(text);
        let prompt = build_system_prompt("Use Oxford commas", true, text, &diagnostics);
        assert!(!prompt.contains("→ Tiths"), "{prompt}");
        assert!(prompt.contains("- [Spelling] “tiths”\n"), "{prompt}");
        assert!(!prompt.contains("not a recognised word"), "{prompt}");
    }

    #[test]
    fn spelling_findings_show_only_the_flagged_word_without_suggestions() {
        let text = "tiths is a sentence.";
        let diagnostics = crate::lint::harper::lint(text);
        let prompt = build_system_prompt("", true, text, &diagnostics);
        assert!(prompt.contains("- [Spelling] “tiths”\n"), "{prompt}");
        for suggestion in ["tithes", "tithe", "tit's", "Did you mean"] {
            assert!(!prompt.contains(suggestion), "{prompt}");
        }
    }

    #[test]
    fn non_spelling_findings_keep_their_hint_messages_and_suggestions() {
        let text = "hello world";
        let diagnostics = vec![
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 0,
                end: 5,
                category: Category::Capitalisation,
                message: "This sentence does not start with a capital letter".to_owned(),
                suggestions: vec![DiagnosticSuggestion {
                    label: "Hello".to_owned(),
                    replacement: "Hello".to_owned(),
                }],
                severity: Severity::Suggestion,
                rule: None,
            },
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 6,
                end: 11,
                category: Category::Grammar,
                message: "Did you mean `word`?".to_owned(),
                suggestions: vec![DiagnosticSuggestion {
                    label: "word".to_owned(),
                    replacement: "word".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 5,
                end: 6,
                category: Category::Punctuation,
                message: "Unusual spacing.".to_owned(),
                suggestions: Vec::new(),
                severity: Severity::Suggestion,
                rule: None,
            },
        ];
        let prompt = build_system_prompt("", true, text, &diagnostics);
        assert!(
            !prompt.contains("[Capitalisation]"),
            "capitalisation hints stay out of grounding:\n{prompt}"
        );
        assert!(
            prompt.contains("- [Grammar] “world” → word: Did you mean `word`?"),
            "{prompt}"
        );
        assert!(
            prompt.contains("- [Punctuation] “ ”: Unusual spacing."),
            "{prompt}"
        );
    }

    #[test]
    fn context_and_grounding_change_the_prompt() {
        let base_prompt = build_system_prompt(
            "Use Oxford commas",
            true,
            "This is teh best.",
            &[sample_diagnostic()],
        );

        let without_rules =
            build_system_prompt("", true, "This is teh best.", &[sample_diagnostic()]);
        assert_ne!(without_rules, base_prompt);
        assert!(!without_rules.contains("User rules"));

        let with_other_rules = build_system_prompt(
            "Avoid contractions",
            true,
            "This is teh best.",
            &[sample_diagnostic()],
        );
        assert_ne!(with_other_rules, base_prompt);
        assert!(
            with_other_rules
                .contains("User rules (highest priority, follow exactly): Avoid contractions")
        );

        let ungrounded = build_system_prompt(
            "Use Oxford commas",
            false,
            "This is teh best.",
            &[sample_diagnostic()],
        );
        assert_ne!(ungrounded, base_prompt);
        assert!(!ungrounded.contains("A rule-based checker found these issues."));
        assert!(base_prompt.contains("A rule-based checker found these issues."));
    }

    #[test]
    fn linter_toggles_change_the_grounded_prompt() {
        let dir = crate::test_temp_dir("prompt-linter-toggle");
        let text = "This is teh best.";
        let mut settings = crate::settings::Settings::default();
        settings.enable_vale = false;
        settings.ground_with_linters = true;
        settings.context = String::new();

        let harper_on = crate::lint::lint_text(&dir, text, &settings);
        assert!(!harper_on.diagnostics.is_empty());
        let grounded_on = build_system_prompt(
            &settings.context,
            settings.ground_with_linters,
            text,
            &harper_on.diagnostics,
        );
        assert!(
            grounded_on.contains("A rule-based checker found these issues."),
            "{grounded_on}"
        );
        assert!(grounded_on.contains("[Spelling] “teh”"), "{grounded_on}");

        let mut harper_off = settings.clone();
        harper_off.enable_harper = false;
        let without_linters = crate::lint::lint_text(&dir, text, &harper_off);
        assert!(without_linters.diagnostics.is_empty());
        let grounded_off = build_system_prompt(
            &harper_off.context,
            harper_off.ground_with_linters,
            text,
            &without_linters.diagnostics,
        );
        assert!(!grounded_off.contains("A rule-based checker found these issues."));
        assert_ne!(grounded_on, grounded_off);
    }

    #[test]
    fn user_message_wraps_text() {
        assert_eq!(
            build_user_message("Hello\nworld."),
            "<text>\nHello\nworld.\n</text>"
        );
    }

    #[test]
    fn proofread_temperature_is_deterministic_zero() {
        assert_eq!(PROOFREAD_TEMPERATURE, 0.0);
    }

    #[test]
    fn readability_prompt_snapshot_defines_bands_and_criteria() {
        let prompt = build_readability_system_prompt();
        let expected = "\
You are a readability analyst. Assess the reading level and complexity of the text.
Return ONLY a JSON object with this exact shape:
{\"level\":\"elementary|middle|high|college|graduate\",\"score\":0}
level must be exactly one of: elementary, middle, high, college, graduate.
score must be an integer from 0 to 100. Choose the level that matches the score band:
- elementary: 0-29
- middle: 30-44
- high: 45-59
- college: 60-79
- graduate: 80-100
Judge vocabulary, allusion, syntax and the demands on the reader, not just sentence length.
Use the whole scale so texts within a band are ordered by their demands.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn readability_prompt_contains_no_sample_text() {
        let prompt = build_readability_system_prompt();
        for sample_text in [
            "My dog is called Pip",
            "Rain fell all day",
            "Bees are busy insects",
            "riverrun",
            "Lolita",
            "The Gadfly",
            "When I was a child",
        ] {
            assert!(!prompt.contains(sample_text), "{prompt}");
        }
    }

    #[test]
    fn readability_schema_matches_allowed_levels_and_score_range() {
        let schema = readability_response_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], json!(["level", "score"]));
        assert_eq!(
            schema["properties"]["level"]["enum"],
            json!(["elementary", "middle", "high", "college", "graduate"])
        );
        assert_eq!(schema["properties"]["score"]["type"], "integer");
        assert_eq!(schema["properties"]["score"]["minimum"], 0);
        assert_eq!(schema["properties"]["score"]["maximum"], 100);
    }

    #[test]
    fn style_prompt_snapshot() {
        let prompt = build_style_system_prompt();
        let expected = "\
You are a writing-style analyst. Language/dialect: English (UK).
Analyse the tone of the text and the voice statistics supplied by the app. Return ONLY a JSON object with this exact shape:
{\"tone\":{\"label\":\"informal|neutral|formal\",\"description\":\"string\"},\"voiceNote\":\"string\"}
tone.label must be exactly one lowercase word: informal, neutral or formal.
tone.description is one concise sentence explaining the overall tone and citing specific features from the text (for example its words, phrasing, punctuation or sentence structure).
voiceNote is one concise sentence about the active/passive voice mix. Treat the supplied percentages as authoritative and do not invent different numbers.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn style_user_message_snapshot_includes_text_and_voice_stats() {
        let voice = VoiceStats {
            active_percent: 75.0,
            passive_percent: 25.0,
            active_sentences: 3,
            passive_sentences: 1,
            passive_constructions: 1,
        };
        assert_eq!(
            build_style_user_message("Hello world.", &voice),
            "<text>\nHello world.\n</text>\nLocal voice statistics from the app: Active 75.0%, Passive 25.0%."
        );
    }

    #[test]
    fn explanation_prompt_snapshot() {
        let prompt = build_explanation_system_prompt();
        let expected = "\
You are a meticulous editor summarising proofreading changes. Language/dialect: English (UK).
Return ONLY a JSON object with this exact shape:
{\"summary\":\"string\",\"reasons\":[{\"hunkId\":\"string\",\"reason\":\"string\"}]}
summary is one concise sentence describing the overall changes.
reasons lists one short reason for each hunk id explaining what changed and why. Use the exact hunkId strings supplied by the user and omit hunks that need no reason.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn explanation_user_message_snapshot_lists_hunks() {
        let corrections = vec![
            Correction {
                id: "c1".to_owned(),
                orig_start: 0,
                orig_end: 3,
                orig: "I’d".to_owned(),
                replacement: "I wouldn’t".to_owned(),
                category: Category::Grammar,
                severity: CorrectionSeverity::Medium,
                explanation: None,
                optional: false,
                protected: false,
                protected_reason: None,
                guard_rejected: false,
                warnings: Vec::new(),
                alternative: None,
            },
            Correction {
                id: "c2".to_owned(),
                orig_start: 10,
                orig_end: 22,
                orig: "personality,".to_owned(),
                replacement: "personality;".to_owned(),
                category: Category::Punctuation,
                severity: CorrectionSeverity::Low,
                explanation: None,
                optional: false,
                protected: false,
                protected_reason: None,
                guard_rejected: false,
                warnings: Vec::new(),
                alternative: None,
            },
        ];
        let expected = "\
Hunks to explain:
- hunkId: c1 | category: Grammar | \"I’d\" -> \"I wouldn’t\"
- hunkId: c2 | category: Punctuation | \"personality,\" -> \"personality;\"
";
        assert_eq!(build_explanation_user_message(&corrections), expected);
        assert_eq!(
            build_explanation_user_message(&[]),
            "Hunks to explain:\n(none)\n"
        );

        let sentence_orig = "This is teh best.";
        let sentence_corr = vec![Correction {
            id: "hunk-1".to_owned(),
            orig_start: 8,
            orig_end: 11,
            orig: "teh".to_owned(),
            replacement: "the".to_owned(),
            category: Category::Spelling,
            severity: CorrectionSeverity::Medium,
            explanation: None,
            optional: false,
            protected: false,
            protected_reason: None,
            guard_rejected: false,
            warnings: Vec::new(),
            alternative: None,
        }];
        let with_ctx = build_explanation_user_message_with_context(sentence_orig, &sentence_corr);
        assert!(with_ctx.contains("before: \"This is teh best.\""), "{with_ctx}");
        assert!(with_ctx.contains("after: \"This is the best.\""), "{with_ctx}");
        assert!(with_ctx.contains("- hunkId: hunk-1 | category: Spelling | \"teh\" -> \"the\""), "{with_ctx}");
    }

    #[test]
    fn decision_prompt_snapshot_uses_meaning_change_question_and_sentence_context() {
        assert_eq!(
            DECISION_QUESTION,
            "Does the revised sentence change what the author means?"
        );
        let items = vec![DecisionPromptItem {
            id: "sent-1".to_owned(),
            original_sentence: "This is teh best.".to_owned(),
            changed_sentence: "This is the best.".to_owned(),
        }];
        assert_eq!(
            build_decision_state(&items),
            r#"{"changes":[{"id":"sent-1","originalSentence":"This is teh best.","changedSentence":"This is the best."}]}"#
        );
        assert_eq!(
            decision_instructions("sent-1"),
            "Does the revised sentence change what the author means?\n\nJudge change “sent-1” using its originalSentence and changedSentence in the state."
        );
        assert_eq!(PROBE_STATE, "The sky is blue.");
        assert_eq!(PROBE_QUESTION_ID, "check");
        assert_eq!(PROBE_INSTRUCTIONS, "Is the sky blue?");
        assert_eq!(
            build_probe_questions(),
            json!({
                "check": {
                    "type": "noul",
                    "instructions": "Is the sky blue?"
                }
            })
        );
        assert_eq!(
            build_decision_questions(&items),
            json!({
                "sent-1": {
                    "type": "noul",
                    "instructions": "Does the revised sentence change what the author means?\n\nJudge change “sent-1” using its originalSentence and changedSentence in the state."
                }
            })
        );

        let critic_prompt = build_meaning_critic_system_prompt();
        assert_eq!(critic_prompt, MEANING_CRITIC_SYSTEM_PROMPT);
        let critic_schema = meaning_critic_response_schema();
        assert_eq!(critic_schema["required"], json!(["items"]));
        assert_eq!(
            critic_schema["properties"]["items"]["items"]["required"],
            json!(["id", "changesMeaning", "confidence"])
        );
    }

    #[test]
    fn decision_prompt_contains_no_sample_text() {
        assert_eq!(build_decision_questions(&[]), json!({}));
        for sample_text in [
            "The Gadfly",
            "When I was little",
            "My dog is called Pip",
            "Torbay",
            "Obatzda",
            "The Mill",
        ] {
            assert!(!DECISION_QUESTION.contains(sample_text));
            assert!(!MEANING_CRITIC_SYSTEM_PROMPT.contains(sample_text));
            assert!(!ADJUDICATION_TWO_WAY_INSTRUCTIONS.contains(sample_text));
            assert!(!ADJUDICATION_THREE_WAY_INSTRUCTIONS.contains(sample_text));
        }
    }

    #[test]
    fn adjudication_prompt_snapshot_covers_two_way_and_three_way_choices() {
        let two_way = AdjudicationPromptItem {
            id: "adj-1".to_owned(),
            original_sentence: "We will meat at noon tomorrow.".to_owned(),
            model_sentence: None,
            linter_sentence: "We will meet at noon tomorrow.".to_owned(),
            linter_source: "Harper".to_owned(),
            linter_note: "Did you mean `meet`?".to_owned(),
        };
        assert_eq!(
            build_adjudication_state(&two_way),
            r#"{"id":"adj-1","originalSentence":"We will meat at noon tomorrow.","linterSentence":"We will meet at noon tomorrow.","linterSource":"Harper","linterNote":"Did you mean `meet`?"}"#
        );
        assert_eq!(
            build_adjudication_questions(&two_way),
            json!({
                "adj-1": {
                    "type": "choice",
                    "instructions": "Choose the better UK English version of the sentence without changing the author's intended meaning.",
                    "criteria": {
                        "original": "Keep the author's original sentence as written.",
                        "linter": "Use the rule-based checker's suggested fix (linterSentence)."
                    }
                }
            })
        );

        let three_way = AdjudicationPromptItem {
            id: "adj-2".to_owned(),
            original_sentence: "This is a sentincel.".to_owned(),
            model_sentence: Some("This is a sentinel.".to_owned()),
            linter_sentence: "This is a sentence.".to_owned(),
            linter_source: "Harper".to_owned(),
            linter_note: "Did you mean `sentence`?".to_owned(),
        };
        assert_eq!(
            build_adjudication_state(&three_way),
            r#"{"id":"adj-2","originalSentence":"This is a sentincel.","modelSentence":"This is a sentinel.","linterSentence":"This is a sentence.","linterSource":"Harper","linterNote":"Did you mean `sentence`?"}"#
        );
        assert_eq!(
            build_adjudication_questions(&three_way),
            json!({
                "adj-2": {
                    "type": "choice",
                    "instructions": "Choose the best UK English version of the sentence without changing the author's intended meaning.",
                    "criteria": {
                        "original": "Keep the author's original sentence as written.",
                        "model": "Use the proofreader's edit (modelSentence).",
                        "linter": "Use the rule-based checker's suggested fix (linterSentence)."
                    }
                }
            })
        );
    }

    #[test]
    fn repetition_prompt_snapshot_defines_verdicts_and_criteria() {
        let prompt = build_repetition_system_prompt();
        let expected = "\
You are a repetition analyst reviewing repeated words and phrases flagged by a rule-based checker.
You receive JSON listing each repeated item with its id, kind, term, count, severity and the sentences where it appears.
Decide for each item whether the repetition is intentional or distracting.
Intentional means the repetition serves rhetoric, rhythm, emphasis or structure, or is a necessary term with no natural substitute.
Distracting means the repetition is accidental, weakens clarity or could easily be varied.
Return ONLY a JSON object with this exact shape:
{\"items\":[{\"id\":\"string\",\"verdict\":\"intentional|distracting\",\"reason\":\"string\"}]}
verdict must be exactly intentional or distracting.
reason is one concise sentence explaining the verdict.
Include exactly one entry for every id supplied by the user, using the exact id strings.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn repetition_prompt_contains_no_sample_text() {
        let prompt = build_repetition_system_prompt();
        for sample_text in [
            "My dog is called Pip",
            "Rain fell all day",
            "Bees are busy insects",
            "riverrun",
            "Lolita",
            "The Gadfly",
            "When I was a child",
            "when I was little",
            "The Spoon Murders",
        ] {
            assert!(!prompt.contains(sample_text), "{prompt}");
        }
    }

    #[test]
    fn repetition_user_message_is_json_with_items_and_sentences() {
        let items = vec![
            RepetitionReviewItem {
                id: "word:echo".to_owned(),
                kind: "word".to_owned(),
                term: "echo".to_owned(),
                count: 8,
                severity: crate::analysis::repetition::RepetitionSeverity::High,
                sentences: vec!["Echo one.".to_owned(), "Echo two.".to_owned()],
            },
            RepetitionReviewItem {
                id: "phrase:quiet river".to_owned(),
                kind: "phrase".to_owned(),
                term: "quiet river".to_owned(),
                count: 6,
                severity: crate::analysis::repetition::RepetitionSeverity::Medium,
                sentences: vec!["The quiet river runs.".to_owned()],
            },
        ];
        let message = build_repetition_user_message(&items);
        let expected = concat!(
            "{\"items\":[",
            "{\"id\":\"word:echo\",\"kind\":\"word\",\"term\":\"echo\",\"count\":8,\"severity\":\"high\",\"sentences\":[\"Echo one.\",\"Echo two.\"]},",
            "{\"id\":\"phrase:quiet river\",\"kind\":\"phrase\",\"term\":\"quiet river\",\"count\":6,\"severity\":\"medium\",\"sentences\":[\"The quiet river runs.\"]}",
            "]}"
        );
        assert_eq!(message, expected);
        assert_eq!(build_repetition_user_message(&[]), "{\"items\":[]}");
    }

    #[test]
    fn repetition_schema_is_closed_and_requires_every_item_field() {
        let schema = repetition_response_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], json!(["items"]));
        let item = &schema["properties"]["items"]["items"];
        assert_eq!(item["type"], "object");
        assert_eq!(item["additionalProperties"], false);
        assert_eq!(item["required"], json!(["id", "verdict", "reason"]));
        assert_eq!(
            item["properties"]["verdict"]["enum"],
            json!(["intentional", "distracting"])
        );
        assert_eq!(item["properties"]["id"]["type"], "string");
        assert_eq!(item["properties"]["reason"]["type"], "string");
    }

    #[test]
    fn analysis_response_schemas_are_closed_and_required() {
        let style = style_response_schema();
        assert_eq!(style["type"], "object");
        assert_eq!(style["additionalProperties"], false);
        assert_eq!(style["required"], json!(["tone", "voiceNote"]));
        assert_eq!(
            style["properties"]["tone"]["required"],
            json!(["label", "description"])
        );
        assert_eq!(style["properties"]["tone"]["additionalProperties"], false);
        assert_eq!(
            style["properties"]["tone"]["properties"]["label"]["enum"],
            json!(["informal", "neutral", "formal"])
        );
        assert!(
            style["properties"]["tone"]["properties"]["description"]["description"]
                .as_str()
                .unwrap()
                .contains("features from the text")
        );
        assert_eq!(style["properties"]["voiceNote"]["type"], "string");

        let explanation = explanation_response_schema();
        assert_eq!(explanation["type"], "object");
        assert_eq!(explanation["additionalProperties"], false);
        assert_eq!(explanation["required"], json!(["summary", "reasons"]));
        let item = &explanation["properties"]["reasons"]["items"];
        assert_eq!(item["required"], json!(["hunkId", "reason"]));
        assert_eq!(item["additionalProperties"], false);
    }

    #[test]
    fn pass2_auditor_system_prompt_snapshot() {
        let prompt = build_pass2_auditor_system_prompt("Use Oxford commas", true);
        let expected = "\
You are a meticulous UK English copy-editor auditing a first-pass proofread.
Return ONLY the final corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
You receive <original> (the author's text), <draft> (the first-pass proofread), and optional <notes> listing flagged safety or meaning checks.
Your job is strictly to audit and repair:
1. Fix clear errors that <draft> still missed (typos, real-word confusables, missing words, agreement or tense slips, or places where a typo was miscorrected into the wrong real word in context).
2. Revert any edit in <draft> that altered the author's meaning, dropped substantive words, introduced repeated words, broke an intentional fragment or asyndetic list, or altered text inside direct quotations or titles.
3. Do NOT rephrase, polish, or swap sound words in prose that is already accurate. If <draft> is already accurate, return <draft> unchanged.
4. Preserve UK English, paragraph breaks, line breaks, em dashes, and quotation style.
In the user message, <before> and <after>, when present, are read-only neighbouring context. Do not repeat or edit them; return only the audited editable text.

User rules (highest priority, follow exactly): Use Oxford commas
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn pass2_auditor_user_message_snapshot() {
        let msg = build_pass2_auditor_user_message(
            "He wrote a quick draft.",
            "He wrote a draft.",
            Some("Earlier sentence."),
            Some("Later sentence."),
            &["Dropped qualifier.".to_owned()],
        );
        let expected = "\
<before>
Earlier sentence.
</before>
<original>
He wrote a quick draft.
</original>
<draft>
He wrote a draft.
</draft>
<notes>
- Dropped qualifier.
</notes>
<after>
Later sentence.
</after>";
        assert_eq!(msg, expected);
    }

    #[test]
    fn voice_history_decision_and_adjudication_prompt_snapshots() {
        let history = vec![VoiceHistoryExample {
            author_choice: "rejected".to_owned(),
            original_sentence: "That fucking meeting dragged on.".to_owned(),
            revised_sentence: "That dreadful meeting dragged on.".to_owned(),
            orig_span: "fucking".to_owned(),
            replacement_span: "dreadful".to_owned(),
            categories: vec![Category::Style],
        }];
        let items = vec![DecisionPromptItem {
            id: "sent-1".to_owned(),
            original_sentence: "This fucking build broke.".to_owned(),
            changed_sentence: "This awful build broke.".to_owned(),
        }];
        assert_eq!(
            build_decision_state_with_history(&items, &[]),
            build_decision_state(&items)
        );
        let state = build_decision_state_with_history(&items, &history);
        let expected_state = concat!(
            "{\"authorHistory\":[{\"authorChoice\":\"rejected\",",
            "\"originalSentence\":\"That fucking meeting dragged on.\",",
            "\"revisedSentence\":\"That dreadful meeting dragged on.\",",
            "\"origSpan\":\"fucking\",\"replacementSpan\":\"dreadful\",",
            "\"categories\":[\"style\"]}],",
            "\"changes\":[{\"id\":\"sent-1\",",
            "\"originalSentence\":\"This fucking build broke.\",",
            "\"changedSentence\":\"This awful build broke.\"}]}"
        );
        assert_eq!(state, expected_state);

        let questions = build_decision_questions_with_history(&items, true);
        assert_eq!(
            questions["sent-1"]["instructions"],
            "Does the revised sentence change what the author means, or make an edit this author would reject based on their past choices in authorHistory?\n\nJudge change “sent-1” using its originalSentence and changedSentence in the state, treating authorHistory as read-only examples of this author's past choices (rejected = edits the author dislikes; accepted = edits the author approves)."
        );

        let adj = AdjudicationPromptItem {
            id: "disagree-1".to_owned(),
            original_sentence: "This fucking build broke.".to_owned(),
            model_sentence: None,
            linter_sentence: "This awful build broke.".to_owned(),
            linter_source: "LanguageTool".to_owned(),
            linter_note: "Offensive word.".to_owned(),
        };
        assert_eq!(
            build_adjudication_state_with_history(&adj, &[]),
            build_adjudication_state(&adj)
        );
        let adj_state = build_adjudication_state_with_history(&adj, &history);
        assert!(adj_state.contains("\"authorHistory\":[{\"authorChoice\":\"rejected\""));
        assert!(adj_state.contains("\"linterSource\":\"LanguageTool\""));
        let adj_q = build_adjudication_questions_with_history(&adj, true);
        assert_eq!(
            adj_q["disagree-1"]["instructions"],
            format!("{ADJUDICATION_TWO_WAY_INSTRUCTIONS}{ADJUDICATION_HISTORY_SUFFIX}")
        );
    }
}
