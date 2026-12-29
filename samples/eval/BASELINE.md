# Evaluation baseline

Recorded with the opt-in `eval_samples` runner over the real pipeline (Stage A lint, Stage B chunked LLM rewrite with retries, Stage C diff, Stage E verification). The optional decision check was not run because it never changes the corrected text. Short cases were recorded 2026-12-28 with an empty context; the long cases are the 2026-12-27 baseline with context `Use Oxford commas`.

- Provider: `fastflowlm (fast)` (`gemma4-it:26b-a4b`)
- Short-case context: (empty)
- Long-case context: `Use Oxford commas`
- Linters: Harper on, Vale on; grounding on
- Command: `cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture` (short cases re-recorded with `PROOFREAD_EVAL_SHORT_ONLY=1`)
- Outputs: every run's text and the full `report.md` were written locally to `samples/eval/out/` (gitignored).

## Short cases

Each case was run three times; expected results are exact unless marked "contains".

| Case | Expected | Run 1 | Run 2 | Run 3 | Passed |
| --- | --- | --- | --- | --- | --- |
| `tiths is a sentence.` | `This is a sentence.` | `tithes is a sentence.` | `tithes is a sentence.` | `tithes is a sentence.` | 0/3 |
| `tiths is a sentince` | `This is a sentence.` | `tithes is a sentence` | `tithes is a sentence` | `tithes is a sentence` | 0/3 |
| `big teset i ama curious if this works well or not` | contains `Big test`, `I am` | `Big test, I am curious if this works well or not.` | `Big test, I am curious if this works well or not.` | `Big test, I am curious if this works well or not.` | 3/3 |
| `We will meat at noon tomorrow` | `We will meet at noon tomorrow.` | `We will meet at noon tomorrow` | `We will meet at noon tomorrow` | `We will meet at noon tomorrow` | 0/3 |
| `We bought apples, pears, plums.` | unchanged | `We bought apples, pears, plums.` | `We bought apples, pears, plums.` | `We bought apples, pears, plums.` | 3/3 |
| `No fuss. No drama. Just the work.` | unchanged | `No fuss. No drama. Just the work.` | `No fuss. No drama. Just the work.` | `No fuss. No drama. Just the work.` | 3/3 |

## Long case: `essay.txt`

Input: 26,714 chars, 4,579 words, 172 sentences, 27 paragraphs. Reference `essay.kagi.txt` is a reference, not an answer key; it changes 130/172 original sentences by the same sentence diff.

| Run | Sentences changed | Overlap with Kagi | Paragraph breaks lost | Corrections | Time |
| --- | --- | --- | --- | --- | --- |
| 1 | 51/172 (corrected: 171 sentences) | 48/130 (36.9% of Kagi, 94.1% of model) | 1 (27 -> 26) | 70 | 490.8 s |
| 2 | 51/172 (corrected: 171 sentences) | 48/130 (36.9% of Kagi, 94.1% of model) | 1 (27 -> 26) | 70 | 434.6 s |
| 3 | 48/172 (corrected: 171 sentences) | 45/130 (34.6% of Kagi, 93.8% of model) | 1 (27 -> 26) | 67 | 430.2 s |
| **Average** | **50.0** (min 48, max 51) | **47.0/130** (36.2% of Kagi, 94.0% of model) | **1** (27 -> 26) | **69.0** | **451.9 s** (min 430.2, max 490.8) |

Metric definitions:

- **Sentences changed**: original sentences replaced or deleted in a Myers diff of the app's sentence splitter output; a pure insertion does not add an original changed index.
- **Overlap with Kagi**: original sentence indices changed by both the model and Kagi, as a share of Kagi's changed sentences and of the model's changed sentences.
- **Paragraph breaks lost**: original blank-line-separated paragraph count minus corrected count.
- **Time**: wall-clock time for the whole pipeline, including lint, model streaming/retries, diff and verification.

## Other discovered long inputs

`samples/eval/*.txt` inputs are discovered automatically and run three times each:

- `gadfly.txt` (128 words, 1 sentence, 1 paragraph, no Kagi reference): 0 sentences changed, 0 paragraph breaks lost, 0 corrections on all 3 runs; 12.2 s average (min 12.1, max 12.4).
- `aif.txt` (local ignored input, 146 words, 8 sentences, 1 paragraph, no Kagi reference): 1/8 sentences changed, 0 paragraph breaks lost, 1 correction on all 3 runs; 19.0 s average (min 18.7, max 19.5).

## Observations

- The `tiths` spelling cases still produce `tithes` rather than `This` with an empty context; this was the Stage 2 target.
- With an empty context `We bought apples, pears, plums.` is unchanged, while `We will meat at noon tomorrow` loses its full stop.
- Every `essay.txt` run loses one paragraph break, joining the source break between `not` and `come back until the next school year.` (a break inside a sentence).
- Stage E verification reported new long-sentence linter warnings on every `essay.txt` run (run 1: three 99-word, two 87-word and two 58-word warnings; run 2: three 99-word, one 87-word, two 58-word and three 48-word warnings; run 3: three 99-word, two 87-word and three 57-word warnings).

## Stage 2: linter spelling guesses removed

Recorded 2026-12-28 with the same provider/model, empty context for short cases and `Use Oxford commas` for long cases.

### What the logs showed

For `tiths is a sentence.` before the change, Vale reported nothing and Harper reported one `Spelling` finding on `tiths`:

- message: `Did you mean to spell \`tiths\` this way?`
- suggestions: `tithes`, `tithe`, `tit's`

The system prompt contained:

`- [Spelling] “tiths” → tithes / tithe / tit's: Did you mean to spell \`tiths\` this way?`

After the change, the same finding is rendered in the prompt as:

`- [Spelling] “tiths”`

For the three `essay.txt` edits seen in the baseline outputs:

- `later then` → `later than`: Harper gave a `Grammar` hint on `then` (`Did you mean \`than\`?`, suggestion `than`).
- `layout` → `lay out`: Harper gave a `Grammar` hint on the line-27 occurrence of `layout` (`This word should be a phrasal verb, not a compound noun.`, suggestion `lay out`); the other four occurrences had no diagnostic.
- `scott-free` → `Scott-free`: Harper gave a `Spelling` hint on `scott` with suggestions `scout`, `Scott`, `scoot`. Under Stage 2 it shows only the flagged word `scott` with no suggestions.

All three edits still appeared in all three post-change runs. The two grammar hints remain; the spelling hint for `scott` no longer offers `Scott`, yet the model still produced `Scott-free`.

### Short cases after Stage 2 (empty context)

| Case | Expected | Run 1 | Run 2 | Run 3 | Passed |
| --- | --- | --- | --- | --- | --- |
| `tiths is a sentence.` | `This is a sentence.` | `tithes is a sentence.` | `tithes is a sentence.` | `tithes is a sentence.` | 0/3 |
| `tiths is a sentince` | `This is a sentence.` | `tithes is a sentence` | `tithes is a sentence` | `tithes is a sentence` | 0/3 |
| `big teset i ama curious if this works well or not` | contains `Big test`, `I am` | `Big test. I am curious if this works well or not.` | `Big test. I am curious if this works well or not.` | `Big test. I am curious if this works well or not.` | 3/3 |
| `We will meat at noon tomorrow` | `We will meet at noon tomorrow.` | `We will meet at noon tomorrow` | `We will meet at noon tomorrow` | `We will meet at noon tomorrow` | 0/3 |
| `We bought apples, pears, plums.` | unchanged | `We bought apples, pears, plums.` | `We bought apples, pears, plums.` | `We bought apples, pears, plums.` | 3/3 |
| `No fuss. No drama. Just the work.` | unchanged | `No fuss. No drama. Just the work.` | `No fuss. No drama. Just the work.` | `No fuss. No drama. Just the work.` | 3/3 |

The `tiths` outputs and pass counts are unchanged from the baseline. `big-teset` changed its comma to a full stop in all three runs but still passes the contains check.

### Long case after Stage 2 (`essay.txt`, context `Use Oxford commas`)

| Run | Sentences changed | Overlap with Kagi | Paragraph breaks lost | Corrections | Time |
| --- | --- | --- | --- | --- | --- |
| 1 | 47/172 (corrected: 171 sentences) | 44/130 (33.8% of Kagi, 93.6% of model) | 1 (27 -> 26) | 66 | 524.9 s |
| 2 | 47/172 (corrected: 171 sentences) | 44/130 (33.8% of Kagi, 93.6% of model) | 1 (27 -> 26) | 66 | 452.1 s |
| 3 | 48/172 (corrected: 171 sentences) | 45/130 (34.6% of Kagi, 93.8% of model) | 1 (27 -> 26) | 67 | 453.0 s |
| **Average** | **47.3** (min 47, max 48) | **44.3/130** (34.1% of Kagi, 93.7% of model) | **1** (27 -> 26) | **66.3** | **476.7 s** (min 452.1, max 524.9) |

Compared with the baseline, average sentences changed fell from 50.0 to 47.3, Kagi overlap from 47.0 to 44.3/130, and corrections from 69.0 to 66.3; paragraph breaks lost stayed at 1. `gadfly.txt` and `aif.txt` outputs were byte-identical to the baseline on all three runs (0 sentences changed for `gadfly.txt`; 1/8 changed and 1 correction for `aif.txt`). Post-change average times were 24.0 s for `aif.txt`, 13.5 s for `gadfly.txt` and 476.7 s for `essay.txt`.

Stage E reported the same new long-sentence warnings on all three post-change runs: three 99-word, one 87-word, two 58-word and one 55-word warnings.
