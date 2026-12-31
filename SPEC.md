# Local Proofread: Design Spec

A local-first, native Linux desktop proofreader. It does one job: light-touch proofreading of UK English with a local LLM, without changing the author's voice. It combines deterministic linters (Harper, Vale), a local OpenAI-compatible LLM server (ollama, flm, llama.cpp) and pure-code analytics (repetition, statistics) to deliver the paste → proofread → review-diff workflow.

This document is the single source of truth for the implementing agent (OpenCode). Where it says MUST, do it; where it says SHOULD, use judgement.

## 1. Goals and non-goals

**Goals**

- Paste text, get a corrected version plus an itemised list of corrections, each individually acceptable or rejectable.
- Fully offline. The only network traffic is to a user-configured localhost (or LAN) LLM endpoint.
- Fast feedback: linter results appear in under 200 ms while typing; the LLM pass streams.
- One fixed proofreading behaviour: UK English (`en-GB`), Light corrections, and one configured proofreading provider and model. Free-text context and linter/grounding toggles are editable from the options popover.
- Small, hackable codebase. Config is plain files.

**Non-goals (v1)**

- Text-to-speech, dictation, on-screen keyboard (icons visible in Kagi; skip).
- Cloud providers, accounts, sync, telemetry.
- Other languages or dialects, modes, presets, formality, reading-level, writing-style or correction-level controls.

## 2. Stack decision

Use **Tauri v2 + Svelte 5 (TypeScript) + CodeMirror 6**, with a Rust backend.

Reasons: Harper is a Rust crate (`harper-core`), so it runs in-process with no subprocess and no IPC cost. CodeMirror 6 gives inline diagnostics, decorations and range replacement for free, which is the hardest UI part. Tauri produces a small binary and works on Wayland and X11 through WebKitGTK.

Fallback if Tauri/WebKitGTK is troublesome on the target machine: PySide6 with `QPlainTextEdit` extra selections. Do not switch unless blocked, and tell the user if you do.

Target platform: Arch Linux (CachyOS repos), Wayland first, X11 must work. Dev commands are written for **fish**.

## 3. High-level architecture

```
Svelte UI (CodeMirror input pane, diff output pane, analysis tabs)
   │  Tauri commands + events (JSON)
Rust core
 ├─ lint::harper      harper-core in-process, fixed British English + personal dictionary
 ├─ lint::vale        spawn `vale --output=JSON --config=vale/default-uk.ini --ext=.md` via stdin temp file
 ├─ llm::client       OpenAI-compatible /v1/chat/completions, /v1/models, /v1/systemone
 ├─ llm::chunk        paragraph-boundary chunking, capped neighbour context, per-chunk cache
 ├─ llm::decision     optional post-diff decision-model check (sentence-level from Stage 5)
 ├─ llm::prompts      system/user prompt builders, JSON schemas, decision prompt
 ├─ diff              word-level diff, sentence-group alignment, guards & offset mapping
 ├─ analysis          repetition, statistics, readability estimate, consistency notes (pure Rust)
 ├─ eval              sentence and paragraph comparison metrics for `samples/eval/`
 └─ settings          providers, single proofreading model, decision model, theme, context, toggles
```

All text offsets crossing the Rust/JS boundary MUST be **UTF-16 code unit offsets** (what CodeMirror and JS use). Convert in one place (`offsets.rs`) and unit-test with emoji and combining characters.

## 4. Pipeline

Triggered by Ctrl+Enter, the Proofread button, or (linters only) a 300 ms debounce while typing.

**Stage A: deterministic lint (parallel, always runs, no LLM)**

1. Harper: lint the text with British English (`en-GB`), merging any terms from `~/.config/proofread/dictionary.txt` (Stage 6). Output `Diagnostic { source: "harper", start, end, category, message, suggestions[] }`.
2. Vale: only if the binary exists and `settings.enableVale` is true. Parse Vale JSON into the same `Diagnostic` shape (`source: "vale"`, rule name, severity). If missing, log once and show a dismissible notice. Never crash.
3. Show these as wavy underlines in the input pane immediately. If no model is configured or the LLM is unreachable, keep the underlines and show a clear error.
4. **UI underlines vs. LLM grounding**: style-only rules (such as Vale `WeaselWords`, `WordyPhrases`, `FillerPhrases` and Harper `Style`/`Enhancement`/`Readability`) remain available as UI diagnostics, but from Stage 4 MUST NOT be injected into the Stage B rewrite prompt so they cannot steer the model into voice or meaning changes.

**Stage B: LLM rewrite**

1. Build the prompt (section 7) from the context and grounding toggle (winning Stage 3 variant applied in Stage 4; also supporting proofreading just the active selection when text is selected in the input editor).
2. Chunk long texts at paragraph boundaries with capped read-only neighbouring paragraph context (~80 words / 2 sentences from `<before>` and `<after>`, calibrated in Stage 12), preserving every byte of original whitespace in separators. Cache completed chunks in memory keyed by `(chunk_text, neighbour_context, settings_hash)` so local edits only re-run affected chunks. Optional `chunkConcurrency` (`1–4`, default `1` for single-slot NPU servers) allows parallel chunk requests on multi-slot local servers.
3. Stream tokens from the endpoint with dynamic `max_tokens` headroom and report truncated replies (`finish_reason: length`) as errors rather than silently applying partial output. Emit completed chunks progressively so the user can begin reviewing earlier chunks while later chunks run; Stop cancels remaining work while keeping already-completed chunks.
4. Temperature is `0.0` (verified in Stage 3 to eliminate run-to-run variance).
5. Safety check on completion: if output length differs from the input by more than 40 % (for full-chunk rewrite; Stage 3 also evaluates sparse sentence-indexed edits and post-edit linter reconciliation), or the model emitted preamble/markdown fences, strip fences and retry once with a stricter prompt; otherwise surface a warning.

**Stage C: diff, sentence grouping and guards**

1. Tokenise original and corrected text into words, whitespace and punctuation tokens. Run a word-level diff (the `similar` crate, Patience or Myers).
2. Group adjacent changed tokens into **hunks**. Do not merge separate word changes just because only whitespace separates them (e.g. `laptpop anyways` → `laptop anyway` is two corrections). Split per word unless the combined change is one edit: one side is at most a single word/punctuation token (e.g. `I’d` → `I wouldn’t`), or a single linter diagnostic spans the multi-word change (e.g. `ryzen asi` → `Ryzen AI`).
3. Each hunk becomes a `Correction { id, origStart, origEnd, orig, replacement, category, severity, explanation?, optional, protected, protectedReason?, guardRejected, warnings[] }`. `optional` is set only by the optional decision check below; `protected` (with `protectedReason`) marks edits touching protected spans; `guardRejected` marks edits rejected by deterministic sanity guards or substantive Stage E verification errors; `warnings` carries new linter diagnostics from Stage E verification and deterministic sanity guards.
4. **Sentence-group cards (Stage 4)**: group hunks into aligned sentence groups (a contiguous span of 1..N original sentences mapped to 1..M revised sentences so sentence splits and merges stay coherent). Each group renders as one review card with before/after text, accepted or rejected as a whole and expandable to individual hunks, while output reconstruction still operates on the immutable original UTF-16 hunk offsets so reject-all stays byte-exact.
5. **Deterministic guards (Stage 5, zero LLM cost)**:
   - *Protected spans*: edits touching numbers/dates/units, URLs, email addresses, code, proper nouns/diacritics, or text *inside* direct quotations start rejected, tagged “Protected”. Distinguish quotation interior from UK outer quote punctuation, and avoid false triggers on contractions or scare quotes.
   - *Introduced word duplication*: edits that create an immediate repeated word (e.g. `as, as` or `the the`) not present in the original start rejected with a warning.
   - *Internal paragraph-break loss*: edits that drop an internal blank line start rejected with a warning.
   - *Substantive multi-word deletion (Stage 7)*: net-deletion hunks that drop at least two distinct non-stopword content words not retained under a shared stem and not an immediate verbatim duplicate receive an informational warning chip (`Drops substantive words (…) — check meaning.`) without auto-rejecting, and sort with deletion priority in the optional decision check.
6. Categorise: a change that differs only in capitalisation is `Capitalisation` (never `Punctuation`); otherwise if the hunk overlaps a Harper/Vale diagnostic, take its category (Grammar, Spelling, Punctuation, Capitalisation, Style); else classify by heuristic (only punctuation changed → Punctuation); else `Style`.
7. Severity: Spelling/Grammar → Medium, Punctuation/Capitalisation/Style → Low; High only for linter diagnostics flagged as errors. Keep this a small lookup table in one file.
8. Header shows `N corrections (+A/-R)`, where A and R are the added and removed word counts.

**Optional decision check (off by default, non-blocking)**

Controlled by `settings.decisionModel { enabled, provider, model }`; `enabled` is false by default. When enabled and configured it runs after every successful proofread; no mode gate applies.

1. After the Stage C diff is displayed, select all eligible changed sentence groups. The selection is unlimited. Never check changes categorised as `Capitalisation` or `Punctuation`, changes that differ only in whitespace or typography, changes backed by a Harper `Spelling` or `Grammar` diagnostic, single-word typo fixes (a one-word replacement within edit distance `MAX_TYPO_EDIT_DISTANCE = 2`), or edits already rejected by Stage 5 protected-span or sanity/verification guards.
2. Prioritise selected sentence groups: deletions first, then insertions, then longest changed spans; ties keep document order. Unchecked corrections stay applied as normal cards and are never marked optional or rejected by this check.
3. **Stage 5/7 sentence-level meaning-change check**: runs one check **per changed sentence group** via `POST {base}/v1/systemone` (alias `/v1/decisions`; base URLs ending in `/v1` are not doubled). Stage 7 live calibration on FastFlowLM `d3:mini` tuned `DECISION_BATCH_SIZE = 1` (single-item requests are ~2× faster than 6-item batches on NPU and eliminate cross-sentence score drift) while keeping the single-item fallback path intact, and calibrated the confident-yes threshold to `noul >= 0.60` (0% false positives across controlled and real baseline edits). Asks “Does the revised sentence change what the author means?” and marks eligible hunks in that sentence `optional = true` only for confident yeses (`noul >= 0.60`).
4. **Optional main-model JSON critic fallback**: when `decisionModel.fallbackToMainModel` is enabled and no System One model is entered (or `/v1/systemone` returns 404/405/501), runs a lightweight single-schema JSON pass at temperature `0.0` via the configured proofreading model on large/substantive sentence rewrites (`>= 3` changed words or `>= 25%` of words changed), flagging only confident yeses (`changesMeaning: true`, `confidence: "high"`).
5. Parse only the fields defined by the shared System One API: `answers.<id>.noul` (the probability of “yes”) and `error`/`message` on error payloads, plus `model` for display only. Ignore extra fields (`usage`, `confidence`, `probabilities`, `legend`, extra answers, provider-specific metadata). Every requested id must have a finite `noul` from 0 to 1. Never require the returned `model` name to match the typed name exactly (some servers omit `model` or return an alias). Non-2xx HTTP statuses, HTTP 200 error payloads (`{"type":"error","error":"...","message":"..."}`, including per-answer errors), malformed JSON and missing/invalid answers are failures.
6. Non-blocking, progress and cancellation: corrections appear immediately from the normal `done` event. The decision check runs afterwards, emitting progress events (`Checking corrections X of N…`) for each selected item. Stop stays available for the whole check and cancels it between checks or mid-request; manual accept/reject choices made while it runs are preserved. A `decisionStatus` event reports how many changes were checked, or a plain failure reason (unreachable, no `/v1/systemone` endpoint, unknown or non-decision model, timeout, server error) for the status bar. If the check changes any correction, a `decisions` event sends the updated diff; a late result never overrides a manual choice. If the call fails, is cancelled, or its provider/model is not configured, no update is sent and corrections remain unchanged. A new proofread run cancels the previous decision check.

**Stage D: explanation pass (optional, non-blocking)**

When a proofreading model is configured, summarise the corrections and give each changed sentence group / hunk a short reason. From Stage 4, pass each item's before/after sentence context (not bare `orig -> replacement` strings) and support running explanations on demand per card or for the full run. In `Fast` depth (the default), explanations are requested on demand (one-click **Explain** action) so review starts immediately; in `Thorough` depth, explanations run automatically after Pass 2 / verification finishes. Failure never blocks the proofread.

**Stage E: verification & `Fast | Thorough` pipeline depth (Stage 10)**

Two-state pipeline depth (`depth: "fast" | "thorough"`, defaulting to `"fast"`), keeping the exact same UK English light-touch behaviour and configured model (not an editorial mode or preset):

- **Fast (default)**: Pass 1 chunked rewrite + Stage 5 deterministic guards (`< 1 ms`: protected spans, repeated-word / paragraph-break guards, substantive deletion warnings). Skips Stage E re-linting, skips `d3:mini` meaning-change/disagreement checks, skips Pass 2, and leaves Stage D explanations on demand.
- **Thorough**: Reuses the in-memory Pass 1 `ChunkCache` when upgrading from Fast on unchanged text, then runs post-Pass-1 Stage E re-linting (Harper + Vale + self-hosted LanguageTool if enabled), optional `d3:mini` meaning-change checks, **Pass 2 targeted sentence-scoped repair** (auditing only sentences flagged by Stage 5 guards, substantive deletion warnings, or `d3:mini` meaning-change flags with read-only surrounding context), final Stage E verification, optional Stage 8 `d3:mini` disagreement adjudication, and automatic Stage D explanations. Pressing Stop during Pass 2 retains the completed Pass 1 diff.

In Stage E verification, re-run Harper, Vale and (when enabled) LanguageTool on the corrected text. Flag any new diagnostic that the original did not have (for example Oxford comma lost, US spelling introduced) as a warning chip on the corresponding correction. From Stage 5, a change that introduces a new *substantive* finding (Harper/LanguageTool `Spelling`/`Grammar`/`Agreement`/`WordOrder` or Vale `error`/`warning`) starts rejected with a warning chip, whereas new `Style`/`Suggestion` findings (such as `long-sentence`, `WeaselWords` or unrequested `OxfordComma`) remain informational warning chips without auto-rejecting the edit.

**Analysis (separate, runs after every successful proofread and on demand)**

See section 8. Local analysis is always computed in pure Rust. The Style tab, the Statistics readability assessment and the Repetition review use the configured proofreading model on demand; anything that cannot run falls back to the local result.

## 5. Proofreading behaviour and settings

Proofread always behaves as light-touch UK English proofreading with one configured proofreading provider and model. There is no mode, language, formality, reading-level, writing-style or correction-level choice, and there are no presets. Linters (Harper and optionally Vale), the optional decision check and linter verification always take part as described in section 4.

Settings stores `providers`, the single proofreading `provider` and `model`, `depth` (`"fast"` | `"thorough"`, defaulting to `"fast"`), `decisionModel: { enabled, provider, model, fallbackToMainModel, adjudicateDisagreements, useVoiceHistory }`, `languagetool: { enabled, baseUrl }`, `theme`, `valePath`, `requestTimeoutSec`, `chunkConcurrency` (`1–4`, default `1`), `context`, `enableHarper`, `enableVale`, `groundWithLinters`, `protectedSpans: { quotes, numbers, urlsAndEmails, code, properNouns }` (all `true` by default) and `feedbackLogEnabled`. Do not hardcode model names anywhere except the first-run defaults. First run MUST query `GET {base}/v1/models` and let the user pick from the list. Decision defaults: `enabled` false, `model` empty (no hardcoded decision model), provider default; missing fields fall back to defaults.

The Settings dialog exposes the providers list, the proofreading provider and model selectors, the decision toggle, a provider selector and an **editable Model combo box**: free text with suggestions from `GET {base}/v1/models`, never restricted to the list (some servers, such as FastFlowLM, serve the decision model only on `/v1/systemone/models` and omit it from `/v1/models`). When enabled with no model, say so beside the field. All decision fields and buttons are disabled when the checkbox is off.

A **Test** button sends one tiny yes/no request (`POST {base}/v1/systemone`) using the provider and model currently on screen, saved or not. It shows progress (including elapsed seconds), then the returned model name and time taken, or the server's own error message plus a plain explanation: unreachable, no `/v1/systemone` endpoint, unknown or non-decision model, timeout, or server error. Use at least the configured `requestTimeoutSec` (120 s by default, idle-read timeouts) so a slow first model load is allowed, and never require the returned `model` name to match the typed name exactly.

**Linter grounding** (toggle, default off from Stage 4 after Stage 3 showed ungrounded variant `(d)` delivered the highest accuracy and lowest red-flag rate): when turned on, injects non-style Stage A diagnostics into the prompt as hints, not orders; the model judges each from context, ignores false positives and may choose its own fix when a suggestion is wrong, without breaking user context rules. Spelling findings give only the flagged word with no suggested replacement; Style/WeaselWords/FillerPhrases rules are excluded from rewrite grounding altogether (remaining UI-only diagnostics).

## 6. Settings and data model

Files live in `~/.config/proofread/`:

```
settings.json
window.json             (Stage 13: remembered window size, clamped to monitor bounds)
dictionary.txt          (Stage 6: personal dictionary, one term per line)
feedback.jsonl          (Stage 6: optional off-by-default accept/reject log)
vale/default-uk.ini
vale/styles/            (StylesPath, includes LocalProof/ custom rules)
```

Legacy `presets/<slug>.json` files are left untouched. When an old `settings.json` is loaded, its Best provider/model becomes the single proofreading target and the active preset's `context`, `enableHarper`, `enableVale` and `groundWithLinters` are migrated once into `settings.json`. Old settings files without these fields still load with defaults; a missing settings file is created with defaults, and malformed files are reported and left untouched.

`settings.json`:

```json
{
  "providers": [{ "id": "ollama", "baseUrl": "http://localhost:11434" }],
  "provider": "ollama",
  "model": "",
  "decisionModel": {
    "enabled": false,
    "provider": "ollama",
    "model": ""
  },
  "theme": "system",
  "valePath": null,
  "requestTimeoutSec": 120,
  "context": "Use Oxford commas",
  "enableHarper": true,
  "enableVale": true,
  "groundWithLinters": false,
  "feedbackLogEnabled": false
}
```

`context` is free text, max 500 characters, with a live counter (“17/500”).

## 7. Prompt design

Build prompts in `llm/prompts.rs`; the fixed Light UK English behaviour means there are no per-preset prompt fields. Unit-test the builder with snapshot tests.

**System prompt skeleton**

```
You are a meticulous proofreader and editor. Language/dialect: English (UK).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

{light_correction_instruction}

User rules (highest priority, follow exactly): {context}

{if grounding}
A rule-based checker found these issues. Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong. The user rules take priority:
{diagnostics_as_list}
{/if}
```

Fragments:

- Fixed Light correction rule (current baseline): “Fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas. Do not add, remove or replace words except to fix a clear error. Do not rephrase, reorder or change word choice otherwise, and do not "complete" intentional stylistic constructions. If the text is already correct, return it unchanged. Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have "and" or "or". Do not simplify the text; only correct errors.” Keep these rules general; never mention sample text.
- Stage 3–4 copy-edit principles (evaluated in `experiments/` before replacing the baseline in Stage 4): the 8 editing principles in `PLAN.md`, explicitly preserving lists without a final conjunction, fragments used for effect, deliberate repetition, quotations, titles, names and paragraph breaks. Stage 3 also tests a sparse sentence-indexed output format (numbered sentences, returning only changed sentences) alongside full-chunk rewrites.
- Linter grounding MUST present findings as hints, not orders: the model must judge each from context, ignore false positives and choose its own fix when a suggestion is wrong.
- Spelling findings in the grounding list MUST show only the flagged word, with no suggested replacement or replacement-bearing message. Other categories keep their hint message and suggestions, except a naive capitalisation suggestion on a word that also has a substantive finding. From Stage 4, Style/WeaselWords/FillerPhrases findings are omitted from rewrite grounding; Stage 3 also evaluates suggestion-free Grammar hints and ungrounded post-edit reconciliation.

**User message**: the raw text, wrapped in `<text>...</text>` (with optional capped `<before>...</before>` and `<after>...</after>` read-only neighbouring paragraph context when chunking); strip the tags from the response if the model echoes them.

**Decision check prompt**: uses the Stage 5/7 per-sentence meaning-change question (“Does the revised sentence change what the author means?”) over changed sentence groups (`originalSentence` and `changedSentence`), flagging confident yeses (`noul >= 0.60`, calibrated in Stage 7); the optional main-model JSON critic fallback uses a closed JSON schema (`items[{ id, changesMeaning, confidence }]`) at temperature `0.0` for large rewrites. It must contain no sample text. Prompt/state builders in `llm/prompts.rs` have snapshot tests.

**Explanation pass** uses `response_format: json_schema` when the server supports it, otherwise instructs “return JSON only” and parses defensively (strip fences, extract the first `{...}`). From Stage 4, supply each item's before/after sentence context (not bare hunks) so explanations are accurate. Schema:

```json
{ "summary": "string", "reasons": [{ "hunkId": "string", "reason": "string" }] }
```

**Readability assessment pass** (on demand when the Statistics tab is opened, cached by text hash, temperature 0):

It runs without blocking the local statistics, which render immediately. Schema:

```json
{ "level": "elementary|middle|high|college|graduate", "score": 0 }
```

`level` MUST be one of `elementary`, `middle`, `high`, `college`, `graduate`; `score` MUST be an integer from 0 to 100. The prompt defines the bands: elementary 0–29, middle 30–44, high 45–59, college 60–79, graduate 80–100. It MUST instruct the model to judge vocabulary, allusion, syntax and the demands on the reader, not just sentence length, and MUST NOT include any sample text (no example passages). When the pass cannot run or fails, keep the local formula result and label it “estimate”.

**Style analysis pass** (on demand when the Style tab is opened, cached per text hash):

```json
{
  "tone": { "label": "informal|neutral|formal", "description": "string" },
  "voiceNote": "string"
}
```

`tone.label` MUST be one of `informal`, `neutral`, `formal`. `tone.description` MUST be one sentence explaining the tone and citing specific features from the text (words, phrasing, punctuation or sentence structure) as evidence. Active/passive percentages are computed locally (see below); the LLM only supplies the prose note.

**Repetition review pass** (on demand when the Repetition tab is opened, cached by text hash, temperature 0): sends all Medium/High repeated items with their sentences and returns strict JSON `{"items":[{"id":"string","verdict":"intentional|distracting","reason":"string"}]}`. The prompt defines intentional (serves rhetoric, rhythm, emphasis or structure, or is a necessary term with no natural substitute) and distracting (accidental, weakens clarity or could easily be varied), requires one entry per id, and must not contain sample text.

## 8. Analysis

**Repetition tab**

Local rules (always run):

- Repeated words: lowercase, normalise curly apostrophes (`’`, `‘`) to `'`, strip stopwords (including common contractions such as `it’s`, `I’m`, `don’t`, `she’s` and generic filler words such as `something`, `anything`, `thing`, `very`, `just`), lemma-lite (strip common suffixes), and flag words used 3+ times. Severity thresholds live in one place: Medium requires at least 5 uses **and** at least 1.0 use per 100 words; High requires at least 8 uses **and** at least 2.0 uses per 100 words; everything else is Low. Scaling by occurrences per 100 words keeps a few uses in a long text Low.
- Proper names and titles (people, publications, places, etc.) are always Low regardless of count or rate. Detect them by consistent capitalisation away from sentence starts, ignoring sentence-initial capitals; case-insensitive grouping treats leading “The” as part of the name rather than a separate repeated word or phrase.
- Repeated phrases: general n-grams of 3–6 words repeated twice or more, longest-match wins (e.g. “when I was little”), ordinary pairs like “of the” are not flagged. Proper names/titles of 2–6 words repeated twice or more are also reported and always Low; a leading “The” is stripped so “The Gadfly” and “Gadfly” merge into one canonical name and “The <name>” is never reported as a separate repeated phrase. A single-word proper phrase already covered by the repeated-word list is not duplicated.

On-demand LLM review (when a proofreading model is configured):

- When the Repetition tab opens, send all Medium and High items (words and phrases) in one request at temperature 0, with the sentences each appears in. Low items and proper names/titles are never sent. The prompt must not include any sample text from `/samples`.
- Request items carry `id` (`word:<term>` or `phrase:<term>`), `kind`, `term`, `count`, `severity` and `sentences`; the response must be strict JSON `{"items":[{"id":"string","verdict":"intentional|distracting","reason":"string"}]}`, one entry per supplied id. Intentional means the repetition serves rhetoric, rhythm, emphasis or structure, or is a necessary term with no natural substitute; distracting means it is accidental, weakens clarity or could easily be varied.
- Intentional items drop one severity level (High → Medium, Medium → Low) and show an intentional tag plus the one-line reason. Distracting items keep their level and show the reason. Neither is hidden.
- The tab badge counts only Medium/High items after adjustment.
- The local list renders immediately and is never blocked by the review; the request is cached by text hash, cancelled when the input text changes (stale responses ignored), and any failure keeps the original local levels with a retry action.
- One JSON parse/validation failure or missing/duplicate/unknown id rejects the whole response so no partial verdicts are applied.

Other Repetition tab behaviour:

- Clicking an item highlights all occurrences in the output pane.
- A summary sentence at the top is optional; a static template is fine (“N repeated words and M repeated phrases found.”).

**Statistics tab** (all values computed from the *corrected* text, toggleable to original)

- Cards: Words, Characters (abbreviate as 1.1k), Sentences, Read time (default 238 wpm, configurable via the gear icon).
- Readability: Flesch–Kincaid grade and Flesch reading ease computed locally.
- Reading level (Elementary, Middle school, High school, College, Graduate) and a 0–100 **Complexity Score**: these come from the on-demand LLM readability pass in section 7 when a proofreading model is configured, requested when the Statistics tab is opened and cached by text hash. When the pass cannot run or fails, use the local formula and label the reading level and score **estimate**:
  - Local reading level from Flesch–Kincaid grade: Elementary < 6, Middle school 6–<9 (grades 6–8), High school 9–<13 (grades 9–12), College 13–<17, Graduate 17+. Decimal grades stay in their band (8.9 Middle school, 9.0 High school).
  - Local Complexity Score: `100 * (0.45 * clamp(avg_sentence_words / 30) + 0.35 * clamp(avg_syllables_per_word / 3) + 0.20 * clamp(rare_word_ratio / 0.25))`, where rare words have three or more syllables and each component is clamped to 0..1. Document the formula in code.
- Sentence analysis: average words per sentence; histogram of Short (1–10), Medium (11–20), Long (21+) with the legend text shown under it.
- Vocabulary diversity: unique words ÷ total words, as a percentage.
- Average characters per word, with and without spaces.
- Document structure: paragraph count, words per paragraph, sentences per paragraph.
- Sentence splitting must handle abbreviations (Mr., e.g.), decimals, ellipses and quoted speech. Use the `unicode-segmentation` sentence boundaries as a baseline and add a small exception list.

**Style tab, local part**

- Voice consistency: detect passive voice with a regex/POS heuristic (a form of *be* + past participle). Show Active % and Passive %.

**Consistency notes (Stage 6, pure Rust, note-only)**

- Flag inconsistent capitalisation or hyphenation of the same term across the document (e.g. `self-critique` vs `self critique`).
- Flag mixed UK `-ise`/`-ize` spellings (e.g. `organised` vs `aggrandized`) and numeral vs. spelled-out drift for the same pattern (e.g. `issue 10` vs `issue ten`).
- Consistency notes NEVER auto-change the text; clicking a note highlights its occurrences in the output pane.

## 9. UI specification

Dark theme by default, follow system theme. Native window decorations are disabled (`decorations: false`). Layout is a two-pane split with a draggable divider and a circular collapse button on the divider. The vertical divider runs the full height of the window. Each pane has its own header with the same background as the pane and no divider line underneath. Empty header space drags the window and double-clicking it maximises it (`data-tauri-drag-region`); buttons remain clickable. Window resizing and all keyboard shortcuts keep working, and headers wrap cleanly in a narrow window.

**Left pane header**

- Proofread button (and Stop while streaming, during Pass 2, or while the optional decision check runs).
- Compact 2-state **Fast | Thorough** segmented control next to Proofread (matching **Diff | Clean** in the right header), controlling pipeline depth (`depth: "fast" | "thorough"`, defaulting to `fast`).
- Icon buttons: Clear (✕, appears when text exists), Paste from clipboard, then a divider, then the Options button (sliders icon) which opens the proofreading options popover.
- Omit TTS, dictation and keyboard icons in v1.

**Right pane header**

- Top row: the Settings button and a Close button at the far right.
- Second row, visible only when there is a result: the corrections summary with a pencil icon: “4 corrections (+4/−4)” on the left, and the **Diff | Clean** toggle on the right.

**Proofreading options popover** (anchored under the sliders button, scrollable)

1. Context textarea with a counter (max 500).
2. Toggles for “Use Harper”, “Use Vale”, “Use linter results to guide the rewrite”.

Changes apply to settings immediately and persist. Re-run proofread automatically only if the user has pressed Proofread at least once for the current text, and debounce it by 800 ms.

**Left pane: input**

- CodeMirror 6, placeholder “Start typing some text…”, large readable font (18–20 px, 1.6 line height), no line numbers, soft wrap.
- Harper/Vale diagnostics as wavy underlines (colour by source or category). Hover shows a tooltip with the message, suggestion buttons (clicking a suggestion applies it to the input), and in Stage 6 an “Add to dictionary” button for unrecognised words.
- Selection-only proofreading (Stage 4): when text is selected in the input pane, allow proofreading just the selected span in place without re-running the whole document.
- The empty state shows a centred magnifier-and-checkmark icon on the right pane.

**Right pane: output**

- Shows the corrected text with the diff inline: removed text in red with strikethrough, added text in green. The Diff / Clean toggle lives in the right pane header's second row.
- Streaming & progressive state: shows plain streaming text for the active chunk alongside chunk progress (`Chunk X of N…`); from Stage 4, completed chunks render progressively into the diff/cards while later chunks run, and Stop cancels remaining work while keeping already-completed chunks.
- While the optional decision check runs after the diff appears, the output shows `Checking corrections X of N…` without blocking accept/reject or Copy; Stop cancels the check.
- Bottom toolbar in its own row below the scrollable output (never overlapping the output text): **Copy** (copies the clean corrected text, with accepted/rejected state applied), **Export** (save as .txt or .md), and — for selection-only runs — a quiet **Apply to input** button to splice the reviewed passage back into the input editor as a single undoable transaction. No TTS.
- When a Consistency or Repetition note is active, a compact highlight bar above the output scrolls to the first match and offers `1 / N` Prev/Next stepping and Clear.
- Clicking a hunk in the output selects the matching correction card, and vice versa. Each hunk shows an accept/reject popover.

**Analysis panel (below the output, collapsible)**

Tabs with count badges: **Corrections (n)**, **Style (n)**, **Repetition (n)**, **Consistency (n)**, **Statistics (n)**. When tabs overflow, the tab strip scrolls horizontally and a chevron opens an overflow menu.

- *Corrections*: summary box (info icon plus the Stage D sentence), then a toolbar with Accept all (green circle ✓), Reject all (red circle ✕), a quick **Flagged (N)** triage toggle (filtering to Protected, Guard, Optional, Alternative and Verify cards), and a gear (settings: which categories to show) and a chevron (sort/filter). From Stage 4, cards group edits into **one card per changed sentence group** (before and after, accepted or rejected as a whole, expandable to individual hunks) with keyboard review shortcuts (`Alt+Down`/`Alt+Up` or `j`/`k`, accept, reject, expand) and inline **Edit** on any hunk to adjust a suggestion before accepting while keeping Reject-all byte-exact. Cards show category pill (Grammar / Spelling / Punctuation / Style), severity pill (Low / Medium / High), an Optional tag when flagged by the decision check, a Protected tag when Stage 5's protected-span guard matches, a green ✓ button to accept and a ✕ to reject. Accepted cards dim and show an undo. Low-confidence optional cards, protected-span cards, and cards rejected by Stage 5's substantive-warning / duplication / paragraph-break guards start rejected, remain visible under All and Rejected, and can be accepted or undone like any other correction. New-linter warning chips appear on cards that introduce a diagnostic in verification; Stage 6 adds an “Add to dictionary” action on rejected spelling/proper-noun cards.
- *Style*: Tone Analysis card (overall tone label plus description) and Voice Consistency card (Active %, Passive %, note).
- *Repetition*: Repeated Words and Repeated Phrases lists with severity pills; reviewed items also show an intentional/distracting tag and reason. The tab badge counts only Medium/High items after adjustment.
- *Consistency*: pure-Rust, note-only list of document-wide consistency findings (inconsistent mid-sentence capitalisation, inconsistent compound hyphenation, mixed UK `-ise`/`-ize` spellings, and numeral vs. spelled-out drift). Clicking a note highlights its occurrences in the output pane; notes never auto-modify text.
- *Statistics*: cards as in section 8. Reading level and Complexity Score show the LLM assessment with a subtle loading indicator, or the local formula tagged “estimate” when the pass cannot run or fails (with a retry on failure).

**Footer/status bar**: Harper count, Vale count, active model, last latency (ms to first token and total), decision check status (off, checking progress, number of changes checked, or a plain failure reason with the server's message in the tooltip), endpoint health dot.

**Keyboard shortcuts**: Ctrl+Enter proofread (or proofread selection when text is selected, Stage 4), Ctrl+Shift+V paste and proofread, Ctrl+Shift+C copy output, Ctrl+, settings, Esc closes popover; in Corrections review (Stage 4), `Alt+Down`/`Alt+Up` (or `j`/`k` when focus is in the cards list) to navigate cards, plus shortcuts to accept, reject and expand.

## 10. Accept / reject semantics

- Each `Correction` has a state: `pending`, `accepted`, `rejected`.
- A correction marked `optional` by the decision check starts `rejected` and shows an “Optional” tag. It behaves like any other card afterwards: accepting applies it, rejecting keeps the original, and undo returns it to pending. Unchecked corrections keep their normal applied/pending state. A late decision result never overrides a choice the user already made while it was in flight.
- The displayed output is computed as: original text with every `accepted` hunk replaced and every `pending` hunk replaced as well (the output shows the full corrected text), while `rejected` hunks keep the original. Reject all yields the original text; Accept all is the default.
- Because all hunks reference offsets in the *original* text, never mutate offsets; rebuild the output string from the ordered hunk list on each state change. Add property tests: any combination of states yields valid text, and all-rejected equals the original.
- Editing the input invalidates the corrections (grey them out, show “Text changed: re-run”) rather than trying to remap. This stale behaviour applies to ordinary edits that leave some text in the input.
- When the input is emptied — via the Clear button, select-all and Delete, or cut (whitespace-only counts as empty) — everything derived from it is reset: the output (corrections and their states, latency, warnings/errors), all analysis results and tab badges, repetition highlights, lint counts and notices, and error banners; the right pane returns to its empty state. Any running proofread or analysis is cancelled, and a late response is ignored so old results cannot reappear.
- The reset keeps a small per-text stash of finished results. If an undo (or any edit) brings the input back to exactly the text a cleared run was produced from while the right pane is empty, that snapshot is restored in full — output, correction states, analysis, repetition highlights and latency. Restoring only fills an empty pane; otherwise the usual stale greying applies. Requests that were still in flight when the input was emptied are not restored (they show as idle so the user can retry). Covered by `src/lib/derived.test.ts` (`pnpm test:unit`).

## 11. LLM client requirements

- Endpoint: any OpenAI-compatible server (`/v1/chat/completions`, `/v1/models`). Defaults: ollama `http://localhost:11434`, llama.cpp `http://localhost:8080`. Allow custom base URL, optional bearer token, and several providers (the user has more than one local server). FastFlowLM's decision server defaults to `http://localhost:52625`; add it as a provider to use the optional check.
- Optional decision check (`/v1/systemone`, off by default): `POST` `model`, `state` plus `questions` (each `{ "type": "noul", "instructions": "..." }`), progress/cancellation support, defensive parsing of `answers.<id>.noul`, and non-2xx responses or HTTP 200 error payloads treated as failures that leave corrections unchanged. Currently sent one request per selected correction with the Light question and 0.35 threshold; from Stage 5, sent per changed sentence group with the meaning-change question and batched per request where the server supports multiple questions (falling back to single-item calls if rejected).
- The shared System One request uses only `model` (string), `state` (non-empty string or JSON text) and `questions`. Responses are parsed only for `answers.<id>.noul` (number `0..=1`), `error`/`message` on error payloads and `model` for display. Documented server differences that the client tolerates without branching on provider name:
  - Ollama 0.35+ requires `model`, returns `model`, `answers` and `usage`, and reports errors as `{"error":"..."}` (404 for missing model, 400 for unsupported model or runner).
  - FastFlowLM accepts and ignores `model`, may omit `model` in the reply (d1), adds extra fields (`usage`, `confidence`, `probabilities`, `legend`, extra answers and question types), lists decision models on `GET /v1/systemone/models` rather than `/v1/models`, and reports validation errors as `{"detail":...}` (422) or HTTP 200 error answers (`{"type":"error","error":"max_length_exceeded","message":"..."}`).
  - Therefore typed model names are always allowed, extra fields and extra answers are ignored, returned `model` names are never compared to the typed name, and HTTP status plus error text (not provider identity) determine the plain explanation shown for failures.
- Settings Test button: `test_decision_model` sends one tiny yes/no System One request with the unsaved on-screen provider and model, returns `ok`, the returned model name (or typed fallback), elapsed time in ms, and on failure a plain explanation plus the server's own message.
- Stream with SSE with dynamic `max_tokens` headroom (Stage 4) so chunks are neither cut off by low server defaults nor allowed to loop indefinitely; treat `finish_reason: length` as a truncation error rather than applying a partial reply; support cancellation (Stop cancels remaining work while retaining completed chunks in Stage 4; starting a new run cancels the old one).
- Disable thinking/reasoning output where the model supports it, and always strip `<think>...</think>` blocks from the response before diffing.
- Timeouts and clear errors in the UI: endpoint unreachable, model not found, empty output, malformed JSON.
- No request logging of text content by default; a debug flag may log to the console only.

## 12. Vale integration

- Detect with `which vale` or the configured path. Write the input to a temp file (or use stdin with `--ext=.txt`), run with the fixed `vale/default-uk.ini`, parse the JSON object keyed by file.
- Ship defaults: `default-uk.ini` with `StylesPath = styles`, `MinAlertLevel = suggestion`, a custom style `LocalProof` containing an **Oxford comma** rule (only for lists that already contain “and” or “or”) and a few plain-style rules (the agent should check the current Vale docs for rule syntax and for which packages, such as Google or write-good, are available via `vale sync` before relying on them).
- Style-only Vale rules (`WeaselWords`, `WordyPhrases`, `FillerPhrases`, and other `suggestion`-level style checks) are for UI underlines only: from Stage 4 they MUST NOT be injected into Stage B rewrite grounding, and from Stage 5 they MUST NOT auto-reject edits in Stage E verification.
- Spelling for en-GB is covered by Harper’s British dialect; do not depend on Vale dictionaries unless the user adds them.
- Prefer a settings screen button “Run `vale sync`” that shells out and streams the output.

## 13. Project layout

```
proofread/
  AGENTS.md
  README.md
  flake.nix                 (optional dev shell: rust, node, pnpm, vale)
  src-tauri/
    Cargo.toml  tauri.conf.json
    src/{main.rs, commands.rs, offsets.rs, settings.rs, eval.rs,
         lint/{mod.rs,harper.rs,vale.rs}, llm/{client.rs,decision.rs,prompts.rs,stream.rs},
         diff.rs, analysis/{repetition.rs,stats.rs,readability.rs,voice.rs}}
    tests/{light_samples.rs, readability_samples.rs, eval_samples.rs}
  src/
    lib/{stores, api.ts, types.ts}
    components/{LeftHeader, RightHeader, OptionsPopover, InputPane, OutputPane,
                CorrectionsTab, StyleTab, RepetitionTab, StatsTab, ActivityIndicator}.svelte
  samples/
  tests/  fixtures/
```

Shared TypeScript types MUST be generated from Rust (`ts-rs` or `specta`) to avoid drift.

## 14. Dev environment (fish)

```fish
# Arch packages
sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl librsvg rustup nodejs pnpm vale
rustup default stable
pnpm create tauri-app proofread   # Svelte + TypeScript
cd proofread; pnpm install; pnpm tauri dev
```

If `vale` is not in the official repos on this machine, install it from the AUR or the release binary. Do not require it for the app to start.

## 15. Milestones for the agent

Work one stage at a time as defined in `PLAN.md`; after each stage run `cargo test`, `pnpm test:unit` and `pnpm check`, commit, report and stop. (The earlier app cutover to one fixed UK English Light behaviour is done.)

1. **Stage 1: Evaluation set and baseline (complete)**: opt-in `eval_samples` runner over `samples/eval/` uses the real pipeline (lint, chunked rewrite with retries, diff and verification), runs every case three times, writes every output to `samples/eval/out/` and records the baseline in `samples/eval/BASELINE.md`. Short cases run with an empty context and are checked against expected results (`PROOFREAD_EVAL_SHORT_ONLY=1` skips long inputs); `essay.txt` is compared with `essay.kagi.txt` as a reference, not an answer key, reporting sentences changed, overlap with Kagi's changes, paragraph breaks lost and time. The optional decision check is not run because it never changes the corrected text.
2. **Stage 2: Stop linter guesses steering the model (complete)**: confirmed from prompt logs that Harper suggested `tithes`, `tithe` and `tit's` for `tiths`, and the grounding list showed them as replacement arrows. Spelling findings now give the model only the flagged word with no suggested replacement or message, while other findings stay hints with their suggestions (except naive capitalisation on a substantive match); compared against the baseline.
3. **Stage 3: Copy-edit experiment (complete)**: standalone harness in `experiments/` compared variants `(a)`–`(g)` (including capped neighbour context, error-only grounding, post-edit reconciliation, sparse JSON edits, and temperature `0.0` vs `0.1`) with expanded regression cases and automated red-flag checks; findings recorded in `experiments/REPORT.md`.
4. **Stage 4: Put the winner in the app (complete)**: adopted variant `(d)` (8 copy-edit principles + standalone asyndetic-list line, ~400-word paragraph-boundary chunks with capped ~120-word / 3-sentence `<before>`/`<after>` context, temperature `0.0`, `groundWithLinters` off by default with Style diagnostics excluded from grounding when enabled), dynamic `max_tokens` headroom, per-chunk in-memory cache, progressive `ChunkDone` diff delivery with partial-cancel retention on Stop, selection-only proofreading with Apply-to-input, aligned sentence-group cards with before/after view, expandable individual edits and keyboard review, and sentence-context Stage D explanations.
5. **Stage 5: Guards that suit copy editing (complete)**: start changes to numbers/dates/units, URLs, email addresses, code, proper nouns/diacritics or text inside direct quotations rejected as protected (distinguishing quote interior from UK outer quote punctuation and avoiding false triggers on contractions or scare quotes); start edits that introduce an immediate repeated word or drop an internal paragraph break rejected with a warning; start changes that introduce a new *substantive* linter finding (Harper Spelling/Grammar or non-style Vale error/warning) rejected with a warning while keeping Style/Suggestion findings informational; replaced the optional decision check with per-sentence-group “Does the revised sentence change what the author means?” (`noul >= 0.70`, batched up to 6 per `/v1/systemone` request with single-item fallback, plus optional main-model JSON critic fallback on large rewrites); no over-editing limit.
6. **Stage 6: Consistency notes, personal dictionary and feedback log (complete)**: added pure-Rust note-only consistency checks (`analysis/consistency.rs`, surfaced in the Consistency tab with click-to-highlight in the output pane) covering inconsistent mid-sentence capitalisation, hyphenation drift, mixed UK `-ise`/`-ize` spellings and numeral vs. spelled-out drift; added a plain one-term-per-line personal dictionary (`~/.config/proofread/dictionary.txt`) merged live into Harper with one-click “Add to dictionary” actions in CodeMirror lint tooltips, rejected spelling/proper-noun cards and Settings; added an optional off-by-default local feedback log (`~/.config/proofread/feedback.jsonl`, storing only edited sentence pairs, categories, guard flags, action and model/prompt metadata — never full documents) with an explicit text-storage notice and a Delete button in Settings.
7. **Stage 7: Live calibration & baseline refresh (complete)**: extended `eval_samples` to all 13 short cases and post-Stage-5-guard logging/metrics and recorded the full `gemma4-it:26b-a4b` + `d3:mini` baseline in `samples/eval/BASELINE-V2.md`; calibrated `d3:mini` live via `decision_calibration` (setting `DECISION_BATCH_SIZE = 1` to avoid the 6-item NPU latency cliff and cross-sentence drift, and lowering `MEANING_CHANGE_THRESHOLD` from `0.70` to `0.60` with 0% false positives across controlled and real baseline edits); added missing-terminal-punctuation guidance to Principle 1 (recovering `meat-noon` 3/3 for 13/13 post-guard short cases without breaking fragments); and added a pure-Rust informational warning chip and deletion-priority boost for substantive multi-word deletions (`apply_substantive_deletion_warnings`).

Optional later ideas (disagreements between linters and the model, LanguageTool, GECToR, voice history) remain off by default and are only considered if they beat the baseline. See `PLAN.md` and `PLAN-V2.md` for full requirements.

## 16. Acceptance criteria

Use the following sample paragraph as a fixture (the Kagi screenshot text). With the fixed UK English Light behaviour, context “Use Oxford commas” and a configured model:

- Input contains “otherwise, I’d even now not be considered a person”. Expected corrections include “I’d” → “I wouldn’t” and removal of “not”, “returned to the size he once was” gaining a comma before “having reached”, and “personality,” → “personality;” style punctuation changes. Exact model wording will differ; the test asserts the pipeline (hunks, categories, accept/reject, counts), not exact model output.
- Reject all returns the original byte-for-byte. Accept all returns the model output.
- With no model configured or the LLM unreachable, linter underlines remain and a clear error is shown.
- Killing the LLM server mid-stream yields a clear error and leaves the input intact.
- Statistics for the fixture are close to Kagi’s: about 191 words, 7 sentences, about 27 words per sentence, 3 long / 2 medium / 2 short sentences, average characters per word about 4.6.
- Opening the Statistics tab requests the LLM readability JSON at temperature 0 without blocking the other statistics; when the pass cannot run or fails, the formula result stays labelled “estimate”.
- The optional decision check is off by default. When enabled, it checks every eligible changed sentence group (calibrated to single-item requests on `/v1/systemone` in Stage 7, keeping single-item fallback plumbing intact) with the meaning-change question (“Does the revised sentence change what the author means?”) and `0.60` confident-yes threshold, never checks capitalisation, punctuation, whitespace/typography-only changes, Harper-backed spelling/grammar fixes, small single-word typo fixes or guard-rejected edits, prioritises deletions (including substantive multi-word net deletions) then insertions then longest changes, shows progress with Stop cancellation, leaves unchecked cards applied, preserves manual accept/reject choices, and leaves corrections unchanged when the decision call fails (or optionally falls back to a lightweight main-model JSON critic on large rewrites when enabled). The status bar shows whether it ran, how many changes it checked, or why it failed.
- The Decision model field in Settings accepts free text with suggestions from `/v1/models`, works when the decision model is absent from that list, disables all decision fields when the checkbox is off, and shows a note beside the field when enabled with no model. The Test button sends one tiny yes/no request using the unsaved on-screen values and shows the returned model name and time taken, or the server's own error message plus a plain explanation, tolerating slow first loads, extra response fields and returned model names that differ from the typed name.
- Linter underlines appear within 200 ms of a 10,000-character paste.
- UTF-16 offset tests pass with emoji, accented letters and curly quotes/dashes (the fixture uses ’ and —).
- (Stage 4+) Editing a single paragraph of a multi-chunk document reuses cached unaffected chunks; clicking Stop mid-run retains already-completed chunks cleanly; aligned sentence-group cards handle 1→N splits and N→1 merges while keeping reject-all byte-exact.
- (Stage 5+) Protected-span edits (numbers, URLs, emails, code, proper nouns/diacritics, quote interiors), introduced word duplicates, dropped internal blank lines and substantive new linter warnings start rejected; Style/Suggestion verification findings stay informational without auto-rejecting.
- (Stage 6+) Terms added to `~/.config/proofread/dictionary.txt` stop triggering Harper spelling warnings immediately; consistency notes never auto-modify text; feedback logging stays off by default, never logs raw full documents, and clears cleanly via the delete button.

## 17. Notes for AGENTS.md

- Never send user text anywhere except the configured LLM endpoint.
- Do not hardcode model names or ports outside defaults.
- Keep prompt text in one file; any prompt change needs a snapshot test update.
- Prefer small pure functions in `diff.rs` and `analysis/*` with unit tests; these are the highest-risk logic.
- Ask before adding dependencies larger than \~5 MB or any that need network at runtime.
