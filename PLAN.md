# Proofread: the plan

**Goal:** one mode that does a conservative copy edit of UK English: fix errors and repair awkward writing without changing the author's voice.

**Done:** the app was cut to a single mode (commit 8961d31).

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
6. Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, quotations, titles, names and paragraph breaks.
7. Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. If the meaning is unclear, leave it.
8. UK English. Leave text inside quotations and titles as written.

## Stage 1: Evaluation set and baseline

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

## Stage 2: Stop linter guesses steering the model

- Confirm why `tiths` becomes `Tithes`: log what Harper suggested and what the prompt contained.
- For spelling findings, give the model the flagged word only, with no suggested replacement. Other findings are hints it may ignore.
- Compare with the baseline.

## Stage 3: Copy-edit experiment (script in `experiments/`, app unchanged)

Compare on the whole evaluation set:

- a) the current prompt, whole text
- b) the editing principles, whole text
- c) the principles, about 400 words at a time, with neighbouring paragraphs as read-only context
- d) (c) without linter hints
- e) (c) plus local hints marking possibly hard sentences (very long, many nominalisations, stacked hedges), described as possibly intentional

List changes that look like new errors or changed meaning. Don't rank by Kagi overlap. **I pick the winner.**

## Stage 4: Put the winner in the app

- Chunk at paragraph boundaries. Show progress, make Stop cancel everything, keep whitespace exact, and report truncated replies as errors.
- One card per changed sentence, with before and after, accepted or rejected as a whole, expandable to individual edits.

## Stage 5: Guards that suit copy editing

- Changes to numbers, URLs, email addresses, code or quotations start rejected, tagged "protected".
- A change that introduces a new linter finding starts rejected, with a warning.
- Replace the "only a preference?" decision check with "Does the revised sentence change what the author means?". Flag only confident yeses. It stays optional.
- No over-editing limit.

## Stage 6: Consistency notes and feedback log

- Note inconsistent capitalisation or hyphenation of the same term. Never auto-change.
- Optional log, off by default, of my accept and reject clicks in `~/.config/proofread/feedback.jsonl`, with a delete button. Say that it stores my text.

## Later, only if I ask

Each is optional, off by default, and kept only if it beats the baseline.

- **Disagreements:** when Harper and the model propose different words, have the decision model choose among them and "leave as written".
- **LanguageTool:** self-hosted, for real-word mistakes, as hints only.
- **GECToR:** a standalone trial outside the app first.
- **Voice history:** once the log holds 300 decisions, give similar past choices to the decision model and test on held-back ones.
