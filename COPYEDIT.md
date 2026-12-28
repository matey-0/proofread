# Copy-edit mode: repair awkward writing, keep the voice

## Why

On a 4,500-word essay, Kagi changed about 130 of 173 sentences and Proofread about 46, many of them punctuation or spelling only. That is mostly by design: the Light level forbids rephrasing. The single mode should become a **conservative copy edit**.

This replaces the "Light only" behaviour in FOCUS.md. Do FOCUS.md stage 1 first. Where the two files conflict, this one wins.

## Rules

One stage at a time, then report and stop. Never put sample text, or rules aimed at a particular sentence, into a prompt. Don't tune to match Kagi word for word.

## Editing principles (the core of the prompt)

1. Fix errors of spelling, grammar and punctuation.
2. Fix words that don't mean what the author evidently intends, and non-standard word forms.
3. Use idiomatic prepositions and word combinations.
4. Repair sentences that make the reader stumble: broken constructions, lists that aren't parallel, unclear pronouns, agreement and tense slips, misplaced phrases, tangled clause order.
5. Remove words that only repeat what is already said.
6. Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, quotations, titles, names and paragraph breaks.
7. Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. When unsure what the author meant, leave it.
8. UK English. Text inside quotations and titles stays as written.

## Stage 1: Experiment before touching the app

- Put a script in `experiments/` that runs a prompt over `samples/eval/essay.txt` with the configured model (I add the file and `essay.kagi.txt`).
- Compare: (a) the current prompt, whole text; (b) the principles above, whole text; (c) the principles, a few paragraphs at a time (about 400 words), with the neighbouring paragraphs as read-only context; (d) (c) with linter hints off and on.
- For each, report sentences changed, overlap with the sentences Kagi changed, paragraph breaks lost, time taken, and write the full output to a file.
- List changes that look like new errors or changed meaning. Don't score quality by overlap alone. I judge the outputs.
- also test (c) with local hints marking sentences that may be hard to read (very long, many nominalisations, stacked hedges). Tell the model these may be intentional and need no change. Compare against (c) without hints.

## Stage 2: Use the winner

- Make the winning setup the pipeline. Chunk at paragraph boundaries, show progress, keep Stop working and whitespace exact.
- Linter findings are hints without suggested spelling replacements.
- Group changes by sentence: one card per sentence with before and after, accept or reject as a whole, with the individual edits expandable. Hundreds of word-level cards are unusable.

## Stage 3: Adjust the guards

- Remove the 10% over-editing warning.
- Turn the "is this only a preference?" decision check off, since it would reject good copy edits. Try instead "Does the revised sentence change what the author means?" and only flag confident yeses.
- Keep protection for numbers, URLs, code and quotations.

## Stage 4: Optional second pass

- Try a second model pass over the result that only repairs sentences still hard to read. Keep it only if I prefer the output enough to justify the time.
