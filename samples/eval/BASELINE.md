# Evaluation baseline

Recorded 2026-12-27 with the opt-in `eval_samples` runner over the real pipeline (Stage A lint, Stage B chunked LLM rewrite with retries, Stage C diff, Stage E verification). The optional decision check was not run because it never changes the corrected text.

- Provider: `fastflowlm (fast)` (`gemma4-it:26b-a4b`)
- Context: `Use Oxford commas`
- Linters: Harper on, Vale on; grounding on
- Command: `cargo test --manifest-path src-tauri/Cargo.toml --test eval_samples -- --ignored --nocapture`
- Outputs: every run's text and the full `report.md` were written locally to `samples/eval/out/` (gitignored).

## Short cases

Each case was run three times; expected results are exact unless marked "contains".

| Case | Expected | Run 1 | Run 2 | Run 3 | Passed |
| --- | --- | --- | --- | --- | --- |
| `tiths is a sentence.` | `This is a sentence.` | `Tithes is a sentence.` | `Tithes is a sentence.` | `Tithes is a sentence.` | 0/3 |
| `tiths is a sentince` | `This is a sentence.` | `tithes is a sentence` | `tithes is a sentence` | `Tithes is a sentence.` | 0/3 |
| `big teset i ama curious if this works well or not` | contains `Big test`, `I am` | `Big test, I am curious if this works well or not.` | `Big test, I am curious if this works well or not.` | `Big test, I am curious if this works well or not.` | 3/3 |
| `We will meat at noon tomorrow` | `We will meet at noon tomorrow.` | `We will meet at noon tomorrow.` | `We will meet at noon tomorrow.` | `We will meet at noon tomorrow.` | 3/3 |
| `We bought apples, pears, plums.` | unchanged | `We bought apples, pears, and plums.` | `We bought apples, pears, and plums.` | `We bought apples, pears, and plums.` | 0/3 |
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

- The `tiths` spelling cases still produce `Tithes`/`tithes` rather than `This`; this is the known Stage 2 target.
- `We bought apples, pears, plums.` gains an Oxford comma in the baseline because the configured context says `Use Oxford commas`.
- Every `essay.txt` run loses one paragraph break, joining the source break between `not` and `come back until the next school year.` (a break inside a sentence).
- Stage E verification reported new long-sentence linter warnings on every `essay.txt` run (run 1: three 99-word, two 87-word and two 58-word warnings; run 2: three 99-word, one 87-word, two 58-word and three 48-word warnings; run 3: three 99-word, two 87-word and three 57-word warnings).
