# Proofread: the plan

**Goal:** one mode that does a conservative copy edit of UK English: fix errors and repair awkward writing without changing the author's voice.

**Done:** the app was cut to a single mode (commit 8961d31), Stage 1 evaluation baseline (commit 539142e), Stage 2 spelling-guess removal (commit 9f79121), Stage 3 copy-edit experiment (commits bb26615, 4928da0), Stage 4 copy-edit integration (commit 783e7d0), Stage 5 copy-editing guards (commit b27783c), and Stage 6 consistency notes, personal dictionary and optional feedback log.

This file replaces FOCUS.md, AFTER-FOCUS.md and COPYEDIT.md.

## Rules for every stage

- Do one stage, run `cargo test`, `pnpm test:unit` and `pnpm check`, commit, report and **stop**.
- Check the code and official docs. Don't assume a feature or API exists.
- Never put sample text into a prompt, or add rules aimed at one failing example.
- Keep UTF-16 offsets, byte-exact reject-all, my manual choices and offline behaviour.
- Update SPEC.md and the other docs to match.

## Editing principles (used from stage 3)

1. Fix errors of spelling, grammar and punctuation.
2. Fix words that don't mean what the author evidently intends, and non-standard word forms.
3. Use idiomatic prepositions and word combinations.
4. Repair sentences that make the reader stumble: broken constructions, non-parallel lists, unclear pronouns, agreement and tense slips, misplaced phrases, tangled clause order.
5. Remove words that only repeat what is already said.
6. Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, lists without a final conjunction, quotations, titles, names and paragraph breaks.
7. Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. If the meaning is unclear, leave it.
8. UK English. Leave text inside quotations and titles as written.

## Stage 1: Evaluation set and baseline (complete)

- An opt-in runner over `samples/eval/` using the real pipeline, 3 runs per case. Write every output to a file.
- Short cases with expected results:
  - `tiths is a sentence.` -> `This is a sentence.`
  - `tiths is a sentince` -> `This is a sentence.`
  - `big teset i ama curious if this works well or not` -> contains `Big test`, `I am`
  - `We will meat at noon tomorrow` -> `We will meet at noon tomorrow.`
  - `We bought apples, pears, plums.` -> unchanged
  - `No fuss. No drama. Just the work.` -> unchanged
- Long case: `essay.txt`, with `essay.kagi.txt` as a reference, not an answer key. Report sentences changed, overlap with Kagi's, paragraph breaks lost and time.
- I will add examples from my own writing. Record the baseline.

## Stage 2: Stop linter guesses steering the model (complete)

- Confirm why `tiths` becomes `Tithes`: log what Harper suggested and what the prompt contained.
- For spelling findings, give the model the flagged word only, with no suggested replacement. Other findings are hints it may ignore.
- Compare with the baseline.

## Stage 3: Copy-edit experiment (complete)

Compare on the whole evaluation set (and test temperature `0.0` vs `0.1` for run-to-run stability):

- a) the current prompt, whole text
- b) the editing principles, whole text
- c) the principles, about 400 words at a time at paragraph boundaries, with capped neighbouring paragraph context (~120 words / 2–3 sentences from `<before>` and `<after>`)
- d) (c) without linter hints (also evaluate **post-edit linter reconciliation**: run ungrounded, then check which high-confidence Harper/Vale errors the model missed)
- e) (c) plus local hints marking possibly hard sentences (very long, many nominalisations, stacked hedges), described as possibly intentional
- f) (c) with **error-only, suggestion-free grounding** (only Spelling/Grammar location hints; no replacement arrows and no Style/WeaselWords/FillerPhrases rules in the rewrite prompt)
- g) (c) with **sentence-indexed sparse edits** (numbered sentences in each chunk, model returns only changed sentences) to test decode speed, truncation safety and untouched-sentence preservation

Expand the short regression cases (never put sample text in prompts) to also cover:
- false-positive linter traps (litotes/understatement like `not very good`, noun `layout`, adverbial `later then`),
- protected spans (direct quote with US spelling inside, URL/email, numbers/dates),
- genuinely broken constructions / non-parallel lists (to test recall, not just restraint).

Add automated red-flag checks to the summary: introduced word duplicates (`as, as`), protected-span touches, polarity/intensifier shifts, and run-to-run instability across the 3 repeats.

List changes that look like new errors or changed meaning. Don't rank by Kagi overlap. **I pick the winner.**

## Stage 4: Put the winner in the app (complete)

- **Chunking & reliability**: chunk at paragraph boundaries with capped neighbour context, temperature `0.0` (if confirmed in Stage 3), dynamic `max_tokens` headroom, exact whitespace preservation, and truncated replies reported as errors.
- **Linter grounding separation**: separate UI underline lints from LLM grounding lints so Style/WeaselWords/FillerPhrases rules never steer the rewrite; wire in post-edit linter reconciliation if that wins Stage 3.
- **Progressive delivery & partial cancel**: show chunk progress, emit completed chunks into the diff/cards as each finishes, and let Stop cancel remaining work while retaining already-completed chunks.
- **Incremental chunk cache & selection proofreading**: cache completed chunks in memory by `(chunk_text, neighbour_context, settings_hash)` so local edits only re-run affected chunks; when text is selected in the input editor, support proofreading just the selection in place.
- **Sentence-grouped cards & keyboard review**: one card per changed sentence group (handling 1→N sentence splits and N→1 merges as a single aligned group), with before and after, accepted or rejected as a whole, expandable to individual edits, plus keyboard navigation (`Alt+Down`/`Alt+Up` or `j`/`k`, accept, reject, expand).
- **Sentence-aware explanations (Stage D)**: supply before/after sentence context instead of bare hunks, or run explanations on demand per card / for substantive edits only.

## Stage 5: Guards that suit copy editing (complete)

- **Protected spans**: changes to numbers/dates/units, URLs, email addresses, code, proper nouns/diacritics, or text inside direct quotations start rejected, tagged `"protected"`. Distinguish quote interior from UK outer quote punctuation, and avoid false triggers on contractions or scare quotes.
- **Deterministic sanity guards**: edits that introduce an immediate repeated word (`as, as`) or drop an internal paragraph break start rejected with a warning.
- **Substantive verification guard**: a change that introduces a new *substantive* linter error/warning (Harper Spelling/Grammar/Agreement/WordOrder or Vale error/warning) starts rejected with a warning; new Style/Suggestion lints stay informational warning chips so style rules (`long-sentence`, `WeaselWords`, unrequested `OxfordComma`) don't reject valid fixes.
- **Sentence-level decision check**: replace the "only a preference?" decision check with `"Does the revised sentence change what the author means?"`, run per changed sentence group (batched per `/v1/systemone` request where supported), flagging only confident yeses. It stays optional and off by default. Optionally allow a lightweight main-model JSON critic fallback for large sentence rewrites when no System One server is configured.
- No over-editing limit.

## Stage 6: Consistency notes, personal dictionary and feedback log (complete)

- **Consistency notes** (note-only, never auto-changed): flag inconsistent capitalisation or hyphenation of the same term, mixed UK `-ise`/`-ize` spellings, and numeral vs. spelled-out drift (`issue 10` vs `issue ten`).
- **Personal dictionary**: plain one-term-per-line file at `~/.config/proofread/dictionary.txt` merged into Harper's dictionary, with a one-click "Add to dictionary" action in lint tooltips and rejected cards.
- **Feedback log**: optional log, off by default, of accept/reject/undo clicks in `~/.config/proofread/feedback.jsonl` (storing edited sentence pairs, categories, guard flags, action and model/prompt metadata — never raw full documents), with a delete button and an explicit note that it stores my text.

## Later, only if I ask

Each is optional, off by default, and kept only if it beats the baseline.

- **Disagreements:** when Harper and the model propose different words, have the decision model choose among them and "leave as written".
- **LanguageTool:** self-hosted, for real-word mistakes, as hints only.
- **GECToR:** a standalone trial outside the app first.
- **Voice history:** once the log holds 300 decisions, give similar past choices to the decision model and test on held-back ones.
