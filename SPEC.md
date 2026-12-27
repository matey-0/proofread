# Local Proofread: Design Spec

A local-first, native Linux desktop clone of Kagi Proofread. It combines deterministic linters (Harper, Vale), a local OpenAI-compatible LLM server (ollama, flm, llama.cpp) and pure-code analytics (repetition, statistics) to reproduce the paste → proofread → review-diff workflow.

This document is the single source of truth for the implementing agent (OpenCode). Where it says MUST, do it; where it says SHOULD, use judgement.

## 1. Goals and non-goals

**Goals**

- Paste text, get a corrected version plus an itemised list of corrections, each individually acceptable or rejectable.
- Fully offline. The only network traffic is to a user-configured localhost (or LAN) LLM endpoint.
- Fast feedback: linter results appear in under 200 ms while typing; the LLM pass streams.
- Mirror Kagi Proofread’s controls: language, formality, reading level, writing style, correction level, free-text context, and the Basic / Standard / Best modes.
- Small, hackable codebase. Config is plain files.

**Non-goals (v1)**

- Text-to-speech, dictation, on-screen keyboard (icons visible in Kagi; skip).
- Cloud providers, accounts, sync, telemetry.
- Languages other than English (design the language field so others can be added later).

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
 ├─ lint::harper      harper-core in-process, dialect from preset language
 ├─ lint::vale        spawn `vale --output=JSON --config=<ini> --ext=.md` via stdin temp file
 ├─ llm::client       OpenAI-compatible /v1/chat/completions, /v1/models, /v1/systemone
 ├─ llm::decision     optional post-diff decision-model check
 ├─ llm::prompts      system/user prompt builders, JSON schemas, decision prompt
 ├─ diff              word-level diff + hunk grouping + offset mapping
 ├─ analysis          repetition, statistics, readability estimate (pure Rust)
 ├─ presets           load/save JSON in ~/.config/proofread/
 └─ settings          endpoints, mode→model mapping, theme
```

All text offsets crossing the Rust/JS boundary MUST be **UTF-16 code unit offsets** (what CodeMirror and JS use). Convert in one place (`offsets.rs`) and unit-test with emoji and combining characters.

## 4. Pipeline

Triggered by Ctrl+Enter, the Proofread button, or (linters only) a 300 ms debounce while typing.

**Stage A: deterministic lint (parallel, always runs, no LLM)**

1. Harper: lint the text with the preset’s dialect (`en-GB` → British). Output `Diagnostic { source: "harper", start, end, category, message, suggestions[] }`.
2. Vale: only if the binary exists and the preset enables it. Parse Vale JSON into the same `Diagnostic` shape (`source: "vale"`, rule name, severity). If missing, log once and show a dismissible notice. Never crash.
3. Show these as wavy underlines in the input pane immediately.

**Stage B: LLM rewrite (skipped in Basic mode)**

1. Build the prompt from the preset (section 7).
2. Stream tokens from the endpoint. The output pane shows the streaming text as plain text until complete.
3. Temperature by correction level: Light 0.1, Standard 0.3, Comprehensive 0.5 (overridable per preset).
4. Safety check on completion: if output length differs from the input by more than 40 % (Light) or 120 % (others), or the model emitted preamble/markdown fences, strip fences and retry once with a stricter prompt; otherwise surface a warning.

**Stage C: diff and corrections**

1. Tokenise original and corrected text into words, whitespace and punctuation tokens. Run a word-level diff (the `similar` crate, Patience or Myers).
2. Group adjacent changed tokens into **hunks**. Do not merge separate word changes just because only whitespace separates them (e.g. `laptpop anyways` → `laptop anyway` is two corrections). Split per word unless the combined change is one edit: one side is at most a single word/punctuation token (e.g. `I’d` → `I wouldn’t`), or a single linter diagnostic spans the multi-word change (e.g. `ryzen asi` → `Ryzen AI`).
3. Each hunk becomes a `Correction { id, origStart, origEnd, orig, replacement, category, severity, explanation?, suggestions[], needsReview, optional }`. `suggestions` carries the linter alternatives behind the hunk (empty for LLM-derived hunks) so a card can offer a different fix; `needsReview` marks cards the linter flagged without an applicable fix; `optional` is set only by the optional decision check below.
4. Categorise: a change that differs only in capitalisation is `Capitalisation` (never `Punctuation`); otherwise if the hunk overlaps a Harper/Vale diagnostic, take its category (Grammar, Spelling, Punctuation, Capitalisation, Style); else classify by heuristic (only punctuation changed → Punctuation); else `Style`.
5. Severity: Spelling/Grammar → Medium, Punctuation/Capitalisation → Low, Style → Low; High only for Harper lints flagged as such or hunks that change meaning words in Comprehensive mode. Keep this a small lookup table in one file.
6. Header shows `N corrections (+A/-R)`, where A and R are the added and removed word counts.

**Optional decision check (Best only, off by default, non-blocking)**

Controlled by `settings.decisionModel { enabled, provider, model }`; `enabled` is false by default. It never runs in Basic or Standard mode.

1. After the Stage C diff is displayed, select all eligible corrections (rules 2–3). The selection is unlimited. Skip `needsReview` cards. Never check changes categorised as `Capitalisation` or `Punctuation`, changes that differ only in whitespace or typography, changes backed by a Harper `Spelling` or `Grammar` diagnostic, or single-word typo fixes (a one-word replacement within edit distance `MAX_TYPO_EDIT_DISTANCE = 2`).
2. Correction-level rules: Light checks all remaining word insertions, deletions and replacements; Standard checks only word deletions and changes spanning 3 or more words; Comprehensive checks only changes spanning 6 or more words. A change's span is the larger of its original and replacement word counts.
3. Prioritise selected changes: deletions first, then insertions, then longest spans; ties keep document order. Unchecked corrections stay applied as normal cards and are never marked optional or rejected by this check.
4. Check each selected correction with a separate `POST {base}/v1/systemone` request (alias `/v1/decisions`; base URLs ending in `/v1` are not doubled), in priority order. Any server implementing the shared System One API works (Ollama 0.35+, llama.cpp, LocalAI, FastFlowLM); never branch on provider name. Request body: `{"model": "<configured model>", "state": "<JSON string>", "questions": { "<hunkId>": { "type": "noul", "instructions": "<question + context instruction>" } }}`. `state` is JSON `{"changes":[{"id","originalSentence","changedSentence"}]}` built from the original text and the sentence with the corrections applied. Prompt/state builders live in `llm/prompts.rs`; use the exact level question:
   - Light: “Would the original be marked as an error by a careful editor who respects the author's style? Answer no if the change is only a preference.”
   - Standard: “Is the proposed version clearly easier to read while keeping the author's meaning and voice?”
   - Comprehensive: “Does the proposed version change what the author means?”
5. Parse only the fields defined by the shared System One API: `answers.<id>.noul` (the probability of “yes”) and `error`/`message` on error payloads, plus `model` for display only. Ignore extra fields (`usage`, `confidence`, `probabilities`, `legend`, extra answers, provider-specific metadata). Every requested id must have a finite `noul` from 0 to 1. Never require the returned `model` name to match the typed name exactly (some servers omit `model` or return an alias). Non-2xx HTTP statuses, HTTP 200 error payloads (`{"type":"error","error":"...","message":"..."}`, including per-answer errors), malformed JSON and missing/invalid answers are failures.
6. Thresholds: Light and Standard set `Correction.optional = true` when the score is below `0.35`; Comprehensive sets it when the score is above `0.65`. Exactly `0.35` and `0.65` are left pending. Optional corrections start `rejected` in the UI and are tagged “Optional”; the original text stays in the output until the user accepts them. Other scored corrections stay pending/applied.
7. Non-blocking, progress and cancellation: corrections appear immediately from the normal `done` event. The decision check runs afterwards, emitting progress events (`Checking corrections X of N…`) for each selected correction. Stop stays available for the whole check and cancels it between checks or mid-request; manual accept/reject choices made while it runs are preserved. A `decisionStatus` event reports how many changes were checked, or a plain failure reason (unreachable, no `/v1/systemone` endpoint, unknown or non-decision model, timeout, server error) for the status bar. If the check changes any correction, a `decisions` event sends the updated diff; a late result never overrides a manual choice. If the call fails, is cancelled, or its provider/model is not configured, no update is sent and corrections remain unchanged. A new proofread run cancels the previous decision check.

**Basic mode (no LLM): lint corrections**

Basic mode never calls the LLM; `build_lint_corrections` (in `diff.rs`) turns the Stage A diagnostics directly into `Correction` objects so the diff view, cards, accept/reject and Copy all behave the same as for LLM output:

1. Diagnostics for spelling, grammar, punctuation and capitalisation with a concrete suggestion auto-apply its top suggestion.
2. Style diagnostics (weak words, long sentences, etc.) are never auto-applied; they are listed in the Style tab with their suggestions.
3. Diagnostics with no suggestion (or a spelling suggestion whose top fix is more than `MAX_SPELLING_EDIT_DISTANCE` characters from the flagged word) become cards marked **needs review** — no change to the text, message shown, still accept/rejectable. Any suggestions the linter did offer stay pickable on the card; picking one turns it into an applicable fix.
4. Overlapping fixes keep one correction per span, preferring Harper over Vale regardless of which starts first; style advice never blocks a concrete fix. The kept corrections cover disjoint spans in document order, so rejecting all of them returns the original text byte-for-byte.

**Stage D: explanation pass (Standard and Best, optional, non-blocking)** Basic mode has no explanation pass; the linter message stands in as the card reason.

**Stage E: verification (Best only)**

Re-run Harper and Vale on the corrected text. Flag any new diagnostic that the original did not have (for example Oxford comma lost, US spelling introduced) as a warning chip on the corresponding correction.

**Analysis (separate, runs after every successful proofread and on demand)**

See section 8. Local analysis is always computed in pure Rust. The Style tab and the Statistics readability assessment are the only parts that use the LLM, on demand.

## 5. Modes

| Mode | Linters | LLM | Post-check | Intended model |
| --- | --- | --- | --- | --- |
| Basic | Harper + Vale, applied as lint corrections | none | no | n/a |
| Standard | Harper + Vale | fast model, grounding on | no | small/fast model |
| Best | Harper + Vale | larger model, grounding on | yes (Stage E) | best installed model |

Basic mode runs `basic_proofread` (Harper + Vale via `lint_text`, then `build_lint_corrections`): it never needs a configured model and works with no LLM server running. Corrections it produces follow the Stage C card/diff semantics, with style advice shown in the Style tab and unsuggested or doubtful diagnostics shown as "needs review" cards. The optional decision-model check runs only in Best mode.

Settings maps each mode to `{ provider, model, temperatureOverride? }`. Do not hardcode model names anywhere except the first-run defaults. First run MUST query `GET {base}/v1/models` and let the user pick from the list. Settings also stores `decisionModel: { enabled, provider, model }` for the optional post-diff check; `enabled` defaults to false, `model` defaults to empty (no hardcoded decision model), and missing fields fall back to defaults.

The Settings dialog exposes the decision toggle, a provider selector and an **editable Model combo box**: free text with suggestions from `GET {base}/v1/models`, never restricted to the list (some servers, such as FastFlowLM, serve the decision model only on `/v1/systemone/models` and omit it from `/v1/models`). When enabled with no model, say so beside the field. All decision fields and buttons are disabled when the checkbox is off.

A **Test** button sends one tiny yes/no request (`POST {base}/v1/systemone`) using the provider and model currently on screen, saved or not. It shows progress (including elapsed seconds), then the returned model name and time taken, or the server's own error message plus a plain explanation: unreachable, no `/v1/systemone` endpoint, unknown or non-decision model, timeout, or server error. Use at least the configured `requestTimeoutSec` (120 s by default, idle-read timeouts) so a slow first model load is allowed, and never require the returned `model` name to match the typed name exactly.

**Linter grounding** (toggle, default on): inject the Stage A diagnostics into the prompt as hints, not orders; the model judges each from context, ignores false positives and may choose its own fix when a suggestion is wrong, without breaking user context rules.

## 6. Presets and data model

Files live in `~/.config/proofread/`:

```
settings.json
presets/<slug>.json
vale/<slug>.ini
vale/styles/            (StylesPath, includes LocalProof/ custom rules)
```

Preset schema (all fields required, with defaults on load so old files still work):

```json
{
  "name": "Default UK",
  "language": "en-GB",
  "formality": "standard",
  "readingLevel": "c2",
  "writingStyle": "general",
  "correctionLevel": "light",
  "context": "Use Oxford commas",
  "enableHarper": true,
  "enableVale": true,
  "valeConfig": "vale/default-uk.ini",
  "groundWithLinters": true,
  "temperature": null
}
```

Enums, matching the Kagi UI:

- `language`: `en-GB`, `en-US`, `en-CA`, `en-AU`. The Harper dialect follows it.
- `formality`: `standard`, `formal`, `informal`.
- `readingLevel`: `std`, `a1`, `a2`, `b1`, `b2`, `c1`, `c2`. Labels: Std, A1, A2, B1, B2, C1, C2 – Mastery. Each level has a one-line description shown under the slider (C2: full range of vocabulary including idioms, nuanced expressions and sophisticated structures).
- `writingStyle`: `general`, `academic`, `business`, `casual`, `creative`, `email`.
- `correctionLevel`:
  - `light`: fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas; never rephrase, change word choice or “complete” intentional stylistic constructions.
  - `standard`: fix errors and improve clarity and readability.
  - `comprehensive`: thorough editing including style and tone improvements.
- `context`: free text, max 500 characters, with a live counter (“17/500”).

`settings.json`:

```json
{
  "providers": [{ "id": "ollama", "baseUrl": "http://localhost:11434" }],
  "modes": {
    "standard": { "provider": "ollama", "model": "" },
    "best": { "provider": "ollama", "model": "" }
  },
  "decisionModel": {
    "enabled": false,
    "provider": "ollama",
    "model": ""
  },
  "activePreset": "default-uk",
  "activeMode": "best",
  "theme": "system",
  "valePath": null,
  "requestTimeoutSec": 120
}
```

## 7. Prompt design

Build prompts in `llm/prompts.rs` from small composable fragments so each preset field maps to one sentence. Unit-test the builder with snapshot tests.

**System prompt skeleton**

```
You are a meticulous proofreader and editor. Language/dialect: {language_name}.
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Correction level: {level_instruction}
Formality: {formality_instruction}
Target reading level: {cefr_instruction}
Writing style: {style_instruction}

User rules (highest priority, follow exactly): {context}

{if grounding}
A rule-based checker found these issues. Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong. The user rules take priority:
{diagnostics_as_list}
{/if}
```

Fragments:

- `light`: “Fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas. Do not add, remove or replace words except to fix a clear error. Do not rephrase, reorder or change word choice otherwise, and do not "complete" intentional stylistic constructions. If the text is already correct, return it unchanged. Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have "and" or "or".” Keep these rules general; never mention sample text.
- `standard`: “Fix all errors and make small changes that improve clarity and readability. Keep sentence structure where it works.”
- `comprehensive`: “Edit thoroughly, including style, tone, flow and concision, while keeping the author’s meaning.”
- Reading level: for `c2`, “Do not simplify vocabulary or sentence structure.” For lower levels, “Prefer vocabulary and structures appropriate to CEFR {level}.” `std` adds no instruction.
- Light level MUST also say “Do not simplify the text even when a reading level is set; only correct errors.” so low reading levels do not rewrite in Light mode.
- Linter grounding MUST present findings as hints, not orders: the model must judge each from context, ignore false positives and choose its own fix when a suggestion is wrong.

**User message**: the raw text, wrapped in `<text>...</text>`; strip the tags from the response if the model echoes them.

**Decision check prompt**: each correction level has its own exact `noul` question (Light: “Would the original be marked as an error by a careful editor who respects the author's style? Answer no if the change is only a preference.”; Standard: “Is the proposed version clearly easier to read while keeping the author's meaning and voice?”; Comprehensive: “Does the proposed version change what the author means?”). The request state supplies each hunk's `originalSentence` and `changedSentence`; each `noul` question's instructions repeat the level's exact question and tell the model to judge that change from the state. It must contain no sample text. Prompt/state builders in `llm/prompts.rs` have snapshot tests for all three levels.

**Explanation pass** uses `response_format: json_schema` when the server supports it, otherwise instructs “return JSON only” and parses defensively (strip fences, extract the first `{...}`). Schema:

```json
{ "summary": "string", "reasons": [{ "hunkId": "string", "reason": "string" }] }
```

**Readability assessment pass** (Standard and Best only, on demand when the Statistics tab is opened, cached by text hash, temperature 0):

It runs without blocking the local statistics, which render immediately. Schema:

```json
{ "level": "elementary|middle|high|college|graduate", "score": 0 }
```

`level` MUST be one of `elementary`, `middle`, `high`, `college`, `graduate`; `score` MUST be an integer from 0 to 100. The prompt defines the bands: elementary 0–29, middle 30–44, high 45–59, college 60–79, graduate 80–100. It MUST instruct the model to judge vocabulary, allusion, syntax and the demands on the reader, not just sentence length, and MUST NOT include any sample text (no example passages). In Basic mode and when the pass fails, keep the local formula result and label it “estimate”.

**Style analysis pass** (on demand when the Style tab is opened, cached per text hash):

```json
{
  "tone": { "label": "informal|neutral|formal", "description": "string" },
  "voiceNote": "string"
}
```

`tone.label` MUST be one of `informal`, `neutral`, `formal`. `tone.description` MUST be one sentence explaining the tone and citing specific features from the text (words, phrasing, punctuation or sentence structure) as evidence. Active/passive percentages are computed locally (see below); the LLM only supplies the prose note.

**Repetition review pass** (Standard and Best only, on demand when the Repetition tab is opened, cached by text hash, temperature 0): sends all Medium/High repeated items with their sentences and returns strict JSON `{"items":[{"id":"string","verdict":"intentional|distracting","reason":"string"}]}`. The prompt defines intentional (serves rhetoric, rhythm, emphasis or structure, or is a necessary term with no natural substitute) and distracting (accidental, weakens clarity or could easily be varied), requires one entry per id, and must not contain sample text.

## 8. Analysis

**Repetition tab**

Local rules (always run, Basic mode uses only these):

- Repeated words: lowercase, normalise curly apostrophes (`’`, `‘`) to `'`, strip stopwords (including common contractions such as `it’s`, `I’m`, `don’t`, `she’s` and generic filler words such as `something`, `anything`, `thing`, `very`, `just`), lemma-lite (strip common suffixes), and flag words used 3+ times. Severity thresholds live in one place: Medium requires at least 5 uses **and** at least 1.0 use per 100 words; High requires at least 8 uses **and** at least 2.0 uses per 100 words; everything else is Low. Scaling by occurrences per 100 words keeps a few uses in a long text Low.
- Proper names and titles (people, publications, places, etc.) are always Low regardless of count or rate. Detect them by consistent capitalisation away from sentence starts, ignoring sentence-initial capitals; case-insensitive grouping treats leading “The” as part of the name rather than a separate repeated word or phrase.
- Repeated phrases: general n-grams of 3–6 words repeated twice or more, longest-match wins (e.g. “when I was little”), ordinary pairs like “of the” are not flagged. Proper names/titles of 2–6 words repeated twice or more are also reported and always Low; a leading “The” is stripped so “The Gadfly” and “Gadfly” merge into one canonical name and “The <name>” is never reported as a separate repeated phrase. A single-word proper phrase already covered by the repeated-word list is not duplicated.

On-demand LLM review (Standard and Best only):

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
- Reading level (Elementary, Middle school, High school, College, Graduate) and a 0–100 **Complexity Score**: in Standard and Best modes these come from the on-demand LLM readability pass in section 7, requested when the Statistics tab is opened and cached by text hash. In Basic mode and on failure, use the local formula and label the reading level and score **estimate**:
  - Local reading level from Flesch–Kincaid grade: Elementary < 6, Middle school 6–<9 (grades 6–8), High school 9–<13 (grades 9–12), College 13–<17, Graduate 17+. Decimal grades stay in their band (8.9 Middle school, 9.0 High school).
  - Local Complexity Score: `100 * (0.45 * clamp(avg_sentence_words / 30) + 0.35 * clamp(avg_syllables_per_word / 3) + 0.20 * clamp(rare_word_ratio / 0.25))`, where rare words have three or more syllables and each component is clamped to 0..1. Document the formula in code.
- Sentence analysis: average words per sentence; histogram of Short (1–10), Medium (11–20), Long (21+) with the legend text shown under it.
- Vocabulary diversity: unique words ÷ total words, as a percentage.
- Average characters per word, with and without spaces.
- Document structure: paragraph count, words per paragraph, sentences per paragraph.
- Sentence splitting must handle abbreviations (Mr., e.g.), decimals, ellipses and quoted speech. Use the `unicode-segmentation` sentence boundaries as a baseline and add a small exception list.

**Style tab, local part**

- Voice consistency: detect passive voice with a regex/POS heuristic (a form of *be* + past participle). Show Active % and Passive %.

## 9. UI specification

Dark theme by default, follow system theme. Native window decorations are disabled (`decorations: false`). Layout is a two-pane split with a draggable divider and a circular collapse button on the divider. The vertical divider runs the full height of the window. Each pane has its own header with the same background as the pane and no divider line underneath. Empty header space drags the window and double-clicking it maximises it (`data-tauri-drag-region`); buttons remain clickable. Window resizing and all keyboard shortcuts keep working, and headers wrap cleanly in a narrow window.

**Left pane header**

- Proofread button (and Stop while streaming or while the optional decision check runs).
- Language selector (“English (UK)” with up/down chevron).
- Icon buttons: Clear (✕, appears when text exists), Paste from clipboard, then a divider, then the Preset button (sliders icon with a star). The preset button shows a small dot or ✕ badge when a non-default preset is active.
- Omit TTS, dictation and keyboard icons in v1.

**Right pane header**

- Top row: the segmented control **Basic | Standard | Best**, active segment highlighted, the Settings button, and a Close button at the far right.
- Second row, visible only when there is a result: the corrections summary with a pencil icon: “4 corrections (+4/−4)” on the left, and the **Diff | Clean** toggle on the right.

**Preset popover** (anchored under the sliders button, scrollable)

1. Preset picker at the top: select, save, save as, rename, delete.
2. Formality: vertical list (Standard / Formal / Informal) with a check on the selection.
3. Reading Level: label of the current level, a 7-stop slider (Std, A1, A2, B1, B2, C1, C2) with tick marks and the level description below.
4. Two columns: Writing Style list (left) and Correction Level cards with descriptions (right). The selected one has an accent outline and check.
5. Context textarea with a counter (max 500).
6. Below the fold: toggles for “Use Harper”, “Use Vale”, “Ground LLM with linter results”. Keep Kagi’s look for the top part.

Changes apply to the active preset immediately and mark it dirty. Re-run proofread automatically only if the user has pressed Proofread at least once for the current text, and debounce it by 800 ms.

**Left pane: input**

- CodeMirror 6, placeholder “Start typing some text…”, large readable font (18–20 px, 1.6 line height), no line numbers, soft wrap.
- Harper/Vale diagnostics as wavy underlines (colour by source or category). Hover shows a tooltip with the message and suggestion buttons; clicking a suggestion applies it to the input.
- The empty state shows a centred magnifier-and-checkmark icon on the right pane.

**Right pane: output**

- Shows the corrected text with the diff inline: removed text in red with strikethrough, added text in green. The Diff / Clean toggle lives in the right pane header's second row.
- Streaming state: plain text with a subtle cursor, then it swaps to the diff view when Stage C completes.
- While the optional decision check runs after the diff appears, the output shows `Checking corrections X of N…` without blocking accept/reject or Copy; Stop cancels the check.
- Bottom toolbar in its own row below the scrollable output (never overlapping the output text): Copy (copies the clean corrected text, with accepted/rejected state applied), and Export (save as .txt or .md). No TTS.
- Clicking a hunk in the output selects the matching correction card, and vice versa. Each hunk shows an accept/reject popover.

**Analysis panel (below the output, collapsible)**

Tabs with count badges: **Corrections (n)**, **Style (n)**, **Repetition (n)**, **Statistics (n)**. When tabs overflow, the tab strip scrolls horizontally and a chevron opens an overflow menu.

- *Corrections*: summary box (info icon plus the Stage D sentence), then a toolbar with Accept all (green circle ✓), Reject all (red circle ✕), and a gear (settings: which categories to show) and a chevron (sort/filter). Then cards: category pill (Grammar / Spelling / Punctuation / Style), severity pill (Low / Medium / High), an Optional tag when the decision check marked the change optional, the change as `~~I'd~~ → I wouldn't`, a green ✓ button to accept and a ✕ to reject. Accepted cards dim and show an undo. Low-confidence optional cards start rejected, remain visible under All and Rejected, and can be accepted or undone like any other correction.
- *Style*: Tone Analysis card (overall tone label plus description) and Voice Consistency card (Active %, Passive %, note).
- *Repetition*: Repeated Words and Repeated Phrases lists with severity pills; reviewed items also show an intentional/distracting tag and reason. The tab badge counts only Medium/High items after adjustment.
- *Statistics*: cards as in section 8. Reading level and Complexity Score show the LLM assessment with a subtle loading indicator, or the local formula tagged “estimate” in Basic mode and on failure (with a retry on failure).

**Footer/status bar**: Harper count, Vale count, active model, last latency (ms to first token and total), decision check status (off, checking progress, number of changes checked, or a plain failure reason with the server's message in the tooltip), endpoint health dot.

**Keyboard shortcuts**: Ctrl+Enter proofread, Ctrl+Shift+V paste and proofread, Ctrl+Shift+C copy output, Ctrl+, settings, Alt+1/2/3 mode Basic/Standard/Best, Esc closes popover.

## 10. Accept / reject semantics

- Each `Correction` has a state: `pending`, `accepted`, `rejected`.
- A correction marked `optional` by the decision check starts `rejected` and shows an “Optional” tag. It behaves like any other card afterwards: accepting applies it, rejecting keeps the original, and undo returns it to pending. Unchecked corrections keep their normal applied/pending state. A late decision result never overrides a choice the user already made while it was in flight.
- The displayed output is computed as: original text with every `accepted` hunk replaced and every `pending` hunk replaced as well (matching Kagi, where the output shows the full corrected text), while `rejected` hunks keep the original. Reject all yields the original text; Accept all is the default.
- Because all hunks reference offsets in the *original* text, never mutate offsets; rebuild the output string from the ordered hunk list on each state change. Add property tests: any combination of states yields valid text, and all-rejected equals the original.
- Editing the input invalidates the corrections (grey them out, show “Text changed: re-run”) rather than trying to remap. This stale behaviour applies to ordinary edits that leave some text in the input.
- When the input is emptied — via the Clear button, select-all and Delete, or cut (whitespace-only counts as empty) — everything derived from it is reset: the output (corrections and their states, latency, warnings/errors), all analysis results and tab badges, repetition highlights, lint counts and notices, and error banners; the right pane returns to its empty state. Any running proofread or analysis is cancelled, and a late response is ignored so old results cannot reappear.
- The reset keeps a small per-text stash of finished results. If an undo (or any edit) brings the input back to exactly the text a cleared run was produced from while the right pane is empty, that snapshot is restored in full — output, correction states, analysis, repetition highlights and latency. Restoring only fills an empty pane; otherwise the usual stale greying applies. Requests that were still in flight when the input was emptied are not restored (they show as idle so the user can retry), and switching modes drops the stash. Covered by `src/lib/derived.test.ts` (`pnpm test:unit`).

## 11. LLM client requirements

- Endpoint: any OpenAI-compatible server (`/v1/chat/completions`, `/v1/models`). Defaults: ollama `http://localhost:11434`, llama.cpp `http://localhost:8080`. Allow custom base URL, optional bearer token, and several providers (the user has more than one local server). FastFlowLM's decision server defaults to `http://localhost:52625`; add it as a provider to use the optional check.
- Optional decision check (`/v1/systemone`, off by default, Best only): one request per selected correction with `POST` `model`, `state` plus `questions` (each `{ "type": "noul", "instructions": "..." }`), a level-specific question and threshold, progress/cancellation support, defensive parsing of `answers.<id>.noul`, and non-2xx responses or HTTP 200 error payloads treated as failures that leave corrections unchanged.
- The shared System One request uses only `model` (string), `state` (non-empty string or JSON text) and `questions`. Responses are parsed only for `answers.<id>.noul` (number `0..=1`), `error`/`message` on error payloads and `model` for display. Documented server differences that the client tolerates without branching on provider name:
  - Ollama 0.35+ requires `model`, returns `model`, `answers` and `usage`, and reports errors as `{"error":"..."}` (404 for missing model, 400 for unsupported model or runner).
  - FastFlowLM accepts and ignores `model`, may omit `model` in the reply (d1), adds extra fields (`usage`, `confidence`, `probabilities`, `legend`, extra answers and question types), lists decision models on `GET /v1/systemone/models` rather than `/v1/models`, and reports validation errors as `{"detail":...}` (422) or HTTP 200 error answers (`{"type":"error","error":"max_length_exceeded","message":"..."}`).
  - Therefore typed model names are always allowed, extra fields and extra answers are ignored, returned `model` names are never compared to the typed name, and HTTP status plus error text (not provider identity) determine the plain explanation shown for failures.
- Settings Test button: `test_decision_model` sends one tiny yes/no System One request with the unsaved on-screen provider and model, returns `ok`, the returned model name (or typed fallback), elapsed time in ms, and on failure a plain explanation plus the server's own message.
- Stream with SSE; support cancellation (a Stop button and starting a new run cancels the old one).
- Disable thinking/reasoning output where the model supports it, and always strip `<think>...</think>` blocks from the response before diffing.
- Timeouts and clear errors in the UI: endpoint unreachable, model not found, empty output, malformed JSON.
- No request logging of text content by default; a debug flag may log to the console only.

## 12. Vale integration

- Detect with `which vale` or the configured path. Write the input to a temp file (or use stdin with `--ext=.txt`), run with the preset’s `.ini`, parse the JSON object keyed by file.
- Ship defaults: `default-uk.ini` with `StylesPath = styles`, `MinAlertLevel = suggestion`, a custom style `LocalProof` containing an **Oxford comma** rule (only for lists that already contain “and” or “or”) and a few plain-style rules (the agent should check the current Vale docs for rule syntax and for which packages, such as Google or write-good, are available via `vale sync` before relying on them).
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
    src/{main.rs, commands.rs, offsets.rs, presets.rs, settings.rs,
         lint/{mod.rs,harper.rs,vale.rs}, llm/{client.rs,decision.rs,prompts.rs,stream.rs},
         diff.rs, analysis/{repetition.rs,stats.rs,readability.rs,voice.rs}}
  src/
    lib/{stores, api.ts, types.ts}
    components/{LeftHeader, RightHeader, PresetPopover, InputPane, OutputPane,
                DiffView, CorrectionsTab, StyleTab, RepetitionTab, StatsTab,
                StatusBar}.svelte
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

Work in this order; after each, run the tests and make the app launch before continuing.

1. **Scaffold**: Tauri v2 + Svelte + CodeMirror, empty two-pane layout, settings and preset loader with defaults, ts-rs types.
2. **Linters**: Harper in-process with offset conversion and tests, Vale wrapper with graceful absence, wavy underlines and hover fixes in the input pane, status bar counts. This is the Basic mode, fully working.
3. **LLM**: provider settings, model list fetch, streaming client, prompt builder with snapshot tests, Standard and Best modes producing the output text.
4. **Diff and corrections**: tokeniser, hunk grouping, categories and severities, output diff view, correction cards, accept/reject with the state model and property tests.
5. **Preset popover**: full Kagi-style popover with all fields, preset save/load, Light/Standard/Comprehensive behaviour verified against fixtures.
6. **Analysis tabs**: Repetition, Statistics, local voice stats, then the LLM-based readability, Style and explanation passes.
7. **Polish**: shortcuts, clipboard paste button (Wayland: use the Tauri clipboard plugin; do not shell out to wl-paste unless needed), export, error states, empty states, theme, packaging (AppImage and a PKGBUILD).

## 16. Acceptance criteria

Use the following sample paragraph as a fixture (the Kagi screenshot text). With en-GB, Light, C2, context “Use Oxford commas”, Best mode:

- Input contains “otherwise, I’d even now not be considered a person”. Expected corrections include “I’d” → “I wouldn’t” and removal of “not”, “returned to the size he once was” gaining a comma before “having reached”, and “personality,” → “personality;” style punctuation changes. Exact model wording will differ; the test asserts the pipeline (hunks, categories, accept/reject, counts), not exact model output.
- Reject all returns the original byte-for-byte. Accept all returns the model output.
- Basic mode works with no LLM server running.
- Killing the LLM server mid-stream yields a clear error and leaves the input intact.
- Statistics for the fixture are close to Kagi’s: about 191 words, 7 sentences, about 27 words per sentence, 3 long / 2 medium / 2 short sentences, average characters per word about 4.6.
- Opening the Statistics tab in Standard or Best requests the LLM readability JSON at temperature 0 without blocking the other statistics; Basic mode and failed assessments keep the formula result labelled “estimate”.
- The optional decision check is off by default and only runs in Best mode. When enabled, it checks every eligible correction one at a time with per-level questions and thresholds (Light/Standard reject below 0.35; Comprehensive reject above 0.65), never checks capitalisation, punctuation, whitespace/typography-only changes, Harper-backed spelling/grammar fixes or small single-word typo fixes, prioritises deletions then insertions then longest changes, shows progress with Stop cancellation, leaves unchecked cards applied, preserves manual accept/reject choices, and leaves corrections unchanged when the decision call fails. The status bar shows whether it ran, how many changes it checked, or why it failed.
- The Decision model field in Settings accepts free text with suggestions from `/v1/models`, works when the decision model is absent from that list, disables all decision fields when the checkbox is off, and shows a note beside the field when enabled with no model. The Test button sends one tiny yes/no request using the unsaved on-screen values and shows the returned model name and time taken, or the server's own error message plus a plain explanation, tolerating slow first loads, extra response fields and returned model names that differ from the typed name.
- Linter underlines appear within 200 ms of a 10,000-character paste.
- UTF-16 offset tests pass with emoji, accented letters and curly quotes/dashes (the fixture uses ’ and —).

## 17. Notes for AGENTS.md

- Never send user text anywhere except the configured LLM endpoint.
- Do not hardcode model names or ports outside defaults.
- Keep prompt text in one file; any prompt change needs a snapshot test update.
- Prefer small pure functions in `diff.rs` and `analysis/*` with unit tests; these are the highest-risk logic.
- Ask before adding dependencies larger than \~5 MB or any that need network at runtime.
